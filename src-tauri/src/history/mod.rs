//! Unified local history archive (`historico/<uuid>/`).
//!
//! Each recording publishes `session.json` after `meta.json` in Passo 1,
//! then derives `report.json` and `COMPLETO_DIRETO.md`
//! asynchronously in Passo 2. Retention keeps unpinned
//! items for up to 30 days and 1 GiB total archive size.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use obd_ai::Privacy;
use obd_ai::debug::collector::SessionDebugCollector;
use obd_ai::debug::{self, read};
use obd_core::report::RecordingReport;
use obd_core::session::{Session, Snapshot};
use obd_core::vin::normalize_vehicle_vin as vin;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::analysis_export::Export;
use crate::{AppState, CmdError, CmdResult, blocking, files};

mod archive;
mod commands;

pub(crate) use archive::*;
pub(crate) use commands::*;

pub const DIR: &str = "historico";
pub const META_FILE: &str = "meta.json";
pub const SESSION_FILE: &str = "session.json";
pub const DEBUG_JSONL_FILE: &str = "debug.jsonl";
pub const REPORT_FILE: &str = "report.json";
pub const DIRECT_MD_FILE: &str = "COMPLETO_DIRETO.md";

pub const RETENTION_MAX_AGE_MS: u64 = 30 * 24 * 60 * 60 * 1000;
pub const RETENTION_MAX_BYTES: u64 = 1024 * 1024 * 1024;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct HistoryVehicle {
    pub vin: Option<String>,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    pub time_zone: Option<String>,
    pub demo: bool,
}

impl HistoryVehicle {
    pub(crate) fn identified_profile_id(&self) -> Option<&str> {
        self.profile_id
            .as_deref()
            .filter(|id| !id.is_empty() && *id != "standard")
    }

    pub(crate) fn normalized(mut self) -> Self {
        self.vin = self.vin.as_deref().and_then(vin);
        if self.identified_profile_id().is_none() {
            self.profile_id = None;
            self.profile_name = None;
        }
        self
    }

    pub(crate) fn observed_vin(&mut self, observed: Option<&str>) {
        if self.vin.is_none()
            && let Some(observed) = observed.and_then(vin)
        {
            self.vin = Some(observed);
        }
    }

    pub(crate) fn accepts_observed_vin(&self, observed: Option<&str>) -> bool {
        observed.and_then(vin).is_none_or(|observed| {
            self.vin.as_deref().and_then(vin).as_ref() == Some(&observed)
                || (self.vin.is_none() && self.identified_profile_id().is_none())
        })
    }

    pub(crate) fn can_archive(&self) -> bool {
        !self.demo
    }

    pub(crate) fn belongs_to(&self, profile: &Self) -> bool {
        if let Some(id) = self.identified_profile_id() {
            return profile.identified_profile_id() == Some(id);
        }
        self.vin.as_deref().and_then(vin).is_some_and(|observed| {
            profile.vin.as_deref().and_then(vin).as_ref() == Some(&observed)
        })
    }

    pub(crate) fn rename_if_owned(&mut self, profile: &Self) -> bool {
        if self.identified_profile_id().is_some()
            && self.belongs_to(profile)
            && self.profile_name != profile.profile_name
        {
            self.profile_name.clone_from(&profile.profile_name);
            return true;
        }
        false
    }
}

pub(crate) fn is_demo_session(session: &Session) -> bool {
    session.is_demo() || session.adapter == "Demo"
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Capture {
    pub id: String,
    pub vehicle: HistoryVehicle,
    pub started_at_unix_ms: u64,
}

impl Capture {
    pub fn new(vehicle: HistoryVehicle, started_at_unix_ms: u64) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            vehicle: vehicle.normalized(),
            started_at_unix_ms,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Session,
    Debug,
}

impl Kind {
    fn tag(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Debug => "debug",
        }
    }

    fn metadata(self) -> &'static str {
        match self {
            Self::Session => META_FILE,
            Self::Debug => "debug.json",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct MarkdownSizes {
    pub direct: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct SessionBaseline {
    pub avg_rpm: Option<f64>,
    pub avg_coolant_c: Option<f64>,
    pub avg_stft_b1: Option<f64>,
    pub avg_ltft_b1: Option<f64>,
    pub avg_battery_v: Option<f64>,
    pub avg_speed_kmh: Option<f64>,
    pub fuel_type: Option<String>,
    pub ethanol_percent: Option<f64>,
    pub dtc_count: usize,
}

impl SessionBaseline {
    pub fn from_session_report(session: &Session, report: &RecordingReport) -> Self {
        let stat_avg = |key: &str| {
            report
                .stats
                .iter()
                .find(|s| s.key == key)
                .map(|s| s.time_avg.unwrap_or(s.avg))
        };
        let dtc_count = session
            .diagnostics
            .iter()
            .filter_map(|d| d.dtcs.as_ref())
            .flat_map(|v| {
                ["stored", "pending"]
                    .into_iter()
                    .filter_map(|k| v[k].as_array())
                    .flatten()
                    .filter_map(|c| c["code"].as_str().map(str::to_owned))
            })
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        Self {
            avg_rpm: stat_avg("rpm"),
            avg_coolant_c: stat_avg("coolant_temp"),
            avg_stft_b1: stat_avg("stft_b1"),
            avg_ltft_b1: stat_avg("ltft_b1"),
            avg_battery_v: stat_avg("battery_voltage"),
            avg_speed_kmh: stat_avg("speed"),
            fuel_type: session.fuel_snapshot.as_ref().map(|f| f.fuel.clone()),
            ethanol_percent: stat_avg("ethanol_percent"),
            dtc_count,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct EventSummary {
    pub dtc_count: usize,
    pub alert_count: usize,
    pub mark_count: usize,
    pub finding_count: usize,
    pub codes: Vec<String>,
}

impl EventSummary {
    fn from_session(session: &Session, report: Option<&RecordingReport>) -> Self {
        let mut dtc_count = 0usize;
        let mut alert_count = 0usize;
        let mut codes = std::collections::BTreeSet::new();
        for ev in &session.events {
            if ev.performance.is_some() {
                continue;
            }
            if ev.kind == "alert" {
                alert_count += 1;
            } else if ev.kind.starts_with("dtc") {
                dtc_count += 1;
                if !ev.code.is_empty() {
                    codes.insert(ev.code.clone());
                }
            }
        }
        Self {
            dtc_count,
            alert_count,
            mark_count: session.marks.len(),
            finding_count: report.map_or(0, |r| r.findings.len()),
            codes: codes.into_iter().take(12).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum DerivedFailure {
    Report,
    Markdown,
    Metadata,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct HistoryEntry {
    pub id: String,
    pub kind: Kind,
    pub vehicle: HistoryVehicle,
    pub started_at_unix_ms: u64,
    pub ended_at_unix_ms: u64,
    pub duration_ms: u64,
    pub saved: bool,
    pub archived_at_unix_ms: u64,
    pub revision: u64,
    #[serde(default)]
    pub diagnostics_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_diagnostics_revision: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<RecordingAnnotation>,
    pub derived_ready: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub derived_failure: Option<DerivedFailure>,
    pub derived_revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub privacy_rendered: Option<Privacy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub portuguese_rendered: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub markdown_schema_version: Option<String>,
    #[serde(default)]
    pub(crate) redaction_revision: u32,
    pub session_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub markdown_sizes: Option<MarkdownSizes>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline: Option<SessionBaseline>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_summary: Option<EventSummary>,
}

impl Default for HistoryEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: Kind::Session,
            vehicle: HistoryVehicle::default(),
            started_at_unix_ms: 0,
            ended_at_unix_ms: 0,
            duration_ms: 0,
            saved: false,
            archived_at_unix_ms: 0,
            revision: 1,
            diagnostics_revision: 1,
            report_diagnostics_revision: None,
            annotations: Vec::new(),
            derived_ready: false,
            derived_failure: None,
            derived_revision: 0,
            privacy_rendered: None,
            portuguese_rendered: None,
            markdown_schema_version: None,
            redaction_revision: 0,
            session_bytes: 0,
            markdown_sizes: None,
            baseline: None,
            event_summary: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum RecordingAnnotation {
    Marker { time_ms: u64, name: String },
    Excerpt { start_ms: u64, end_ms: u64 },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HistoryQuota {
    pub total_bytes: u64,
    pub pinned_bytes: u64,
    pub quota_bytes: u64,
    pub session_count: usize,
    pub pinned_count: usize,
}

impl HistoryEntry {
    fn new(kind: Kind, capture: &Capture, ended_at_unix_ms: u64, duration_ms: u64) -> Self {
        Self {
            id: format!("{}:{}", kind.tag(), capture.id),
            kind,
            vehicle: capture.vehicle.clone(),
            started_at_unix_ms: capture.started_at_unix_ms,
            ended_at_unix_ms,
            duration_ms,
            archived_at_unix_ms: now_ms(),
            revision: 1,
            diagnostics_revision: 1,
            ..Default::default()
        }
    }

    fn parts(&self) -> CmdResult<(Kind, &str)> {
        let (kind, source) = parts(&self.id)?;
        if kind != self.kind {
            return Err(not_found());
        }
        Ok((kind, source))
    }
}

pub(crate) fn parts(id: &str) -> CmdResult<(Kind, &str)> {
    match id.split_once(':') {
        Some(("session", id)) if valid_uuid(id) => Ok((Kind::Session, id)),
        Some(("debug", id)) if debug::valid_session(id) => Ok((Kind::Debug, id)),
        _ => Err(not_found()),
    }
}

fn valid_uuid(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
}

/// Pins an item after it was exported. Deleted meanwhile (the lock was let
/// go during the export) is not an error: the file was saved.
fn keep_after_export(root: &Path, id: &str) -> CmdResult<()> {
    match set_saved(root, id, true) {
        Err(e) if e.code == not_found().code => Ok(()),
        other => other.map(|_| ()),
    }
}

fn not_found() -> CmdError {
    CmdError::other("history_not_found", "history item was not found")
}

fn io_error(error: impl ToString) -> CmdError {
    CmdError::other("history_io", error)
}

fn root(state: &AppState) -> CmdResult<PathBuf> {
    state
        .history_dir
        .get()
        .cloned()
        .ok_or_else(|| io_error("no data folder"))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> CmdResult<T> {
    files::verify_target(path, false)?;
    serde_json::from_reader(BufReader::new(File::open(path).map_err(io_error)?)).map_err(io_error)
}

fn read_optional_json<T: serde::de::DeserializeOwned>(path: &Path) -> CmdResult<Option<T>> {
    if !path.try_exists().map_err(io_error)? {
        return Ok(None);
    }
    files::verify_target(path, false)?;
    let file = File::open(path).map_err(io_error)?;
    match serde_json::from_reader(BufReader::new(file)) {
        Ok(value) => Ok(Some(value)),
        Err(err) if err.is_io() => Err(io_error(err)),
        Err(_) => {
            let _ = fs::rename(path, path.with_extension("danificado"));
            Ok(None)
        }
    }
}

fn write_json(path: &Path, data: &impl Serialize) -> CmdResult<()> {
    files::verify_target(path, true)?;
    files::write_atomic_with(path, |out| Ok(serde_json::to_writer(out, data)?)).map_err(io_error)
}

// Independent of the public Markdown schema. Legacy metadata defaults to zero.
const REDACTION_REVISION: u32 = 1;

fn entry(root: &Path, id: &str) -> CmdResult<HistoryEntry> {
    let (kind, source) = parts(id)?;
    let folder = root.join(source);
    let mut entry: HistoryEntry = read_json(&folder.join(kind.metadata()))?;
    if entry.id != id || entry.kind != kind || entry.vehicle.demo {
        return Err(not_found());
    }
    if kind == Kind::Session {
        if entry.redaction_revision != REDACTION_REVISION {
            entry.derived_ready = false;
            entry.markdown_sizes = None;
        }
        let raw = folder.join(SESSION_FILE);
        files::verify_target(&raw, false)?;
        if entry.session_bytes == 0 {
            entry.session_bytes = session_bytes(&folder);
        }
    }
    Ok(entry)
}

fn list(root: &Path) -> CmdResult<Vec<HistoryEntry>> {
    list_with_mode(root, false)
}

fn list_with_mode(root: &Path, strict: bool) -> CmdResult<Vec<HistoryEntry>> {
    let folders = match fs::read_dir(root) {
        Ok(folders) => folders,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_error(e)),
    };
    let mut entries = Vec::new();
    for folder in folders {
        let folder = match folder {
            Ok(folder) => folder,
            Err(error) if strict => return Err(io_error(error)),
            Err(_) => continue,
        };
        let file_type = match folder.file_type() {
            Ok(file_type) => file_type,
            Err(error) if strict => return Err(io_error(error)),
            Err(_) => continue,
        };
        if !file_type.is_dir() {
            continue;
        }
        let source = folder.file_name();
        let Some(source) = source.to_str() else {
            continue;
        };
        for kind in [Kind::Session, Kind::Debug] {
            let id = format!("{}:{source}", kind.tag());
            if strict
                && parts(&id).is_ok()
                && folder
                    .path()
                    .join(kind.metadata())
                    .try_exists()
                    .map_err(io_error)?
                && (kind != Kind::Session
                    || folder
                        .path()
                        .join(SESSION_FILE)
                        .try_exists()
                        .map_err(io_error)?)
            {
                entries.push(entry(root, &id)?);
            } else if let Ok(item) = entry(root, &id) {
                entries.push(item);
            }
        }
    }
    entries.sort_by(|a, b| (b.ended_at_unix_ms, &b.id).cmp(&(a.ended_at_unix_ms, &a.id)));
    Ok(entries)
}

fn dir_bytes(path: &Path) -> u64 {
    let Ok(rd) = fs::read_dir(path) else {
        return 0;
    };
    let mut sum = 0u64;
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(ft) = entry.file_type() {
            if ft.is_dir() {
                sum = sum.saturating_add(dir_bytes(&p));
            } else if ft.is_file() {
                sum = sum.saturating_add(entry.metadata().map_or(0, |m| m.len()));
            }
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;
    use obd_core::session::Frame;

    const VIN_A: &str = "9BWAB45UXRT000123";
    const VIN_B: &str = "9BWAB45UXRT000124";

    fn state() -> AppState {
        let state = AppState::default();
        state
            .history_dir
            .set(std::env::temp_dir().join(format!("obd-history-{}", uuid::Uuid::new_v4())))
            .unwrap();
        state
    }

    fn session(started_at_unix_ms: u64) -> Session {
        Session {
            started_at_unix_ms,
            frames: vec![Frame {
                t_ms: 1_000,
                values: [("rpm", 800.0)].into(),
                ..Frame::default()
            }],
            ..Default::default()
        }
    }

    fn record(state: &AppState, start: u64, vehicle: HistoryVehicle) -> String {
        let capture = Capture::new(vehicle, start);
        archive_session_raw(state, &capture, start + 1_000, 1_000, &session(start), None).unwrap();
        capture.id
    }

    fn profile_without_vin() -> HistoryVehicle {
        HistoryVehicle {
            profile_id: Some("default".into()),
            ..Default::default()
        }
    }

    #[test]
    fn profile_preflight_preserves_recordings_until_all_owners_are_known() {
        let app = state();
        let root = root(&app).unwrap();
        let target = profile_without_vin();
        let other = HistoryVehicle {
            profile_id: Some("other".into()),
            ..Default::default()
        };
        let a = root.join(record(&app, now_ms(), target.clone()));
        let b = root.join(record(&app, now_ms(), other));
        let diaries = root.join("diaries");
        *app.debug_dir.lock().unwrap() = Some(diaries.clone());
        let owner = diaries
            .join("2026-01-02_00-00-00")
            .join(obd_ai::debug::writer::Recorder::OWNER_FILE);
        fs::create_dir_all(owner.parent().unwrap()).unwrap();
        fs::write(&owner, b"{").unwrap();
        {
            let mut r = app.recorder.lock().unwrap();
            r.start(Session::default(), target.clone());
            r.push(Frame::default(), std::time::Instant::now());
            r.stop();
        }
        let blocked = || {
            assert!(remove_profile_data_inner(&app, &target).is_err());
            assert!(a.join(SESSION_FILE).exists() && b.join(SESSION_FILE).exists());
            assert!(app.recorder.lock().unwrap().last.is_some());
            assert!(owner.exists());
        };
        blocked();
        fs::write(&owner, b"{}").unwrap();
        blocked();
        write_json(&owner, &target).unwrap();
        let meta = b.join(META_FILE);
        let original = fs::read(&meta).unwrap();
        fs::write(&meta, b"broken").unwrap();
        blocked();
        fs::write(&meta, original).unwrap();
        app.recorder.lock().unwrap().pending_save = Some(crate::recorder::PendingSave {
            debug: None,
            error: None,
        });
        blocked();
        app.recorder.lock().unwrap().pending_save = None;
        app.recorder
            .lock()
            .unwrap()
            .start(Session::default(), target.clone());
        blocked();
        app.recorder.lock().unwrap().stop();
        remove_profile_data_inner(&app, &target).unwrap();
        assert!(!a.exists() && !owner.exists());
        assert!(b.join(SESSION_FILE).exists());
        assert!(app.recorder.lock().unwrap().last.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn passo1_then_passo2_creates_unified_meta_report_and_markdown() {
        let state = state();
        let root = root(&state).unwrap();
        let id = record(&state, now_ms() - 5_000, profile_without_vin());
        let meta = entry(&root, &format!("session:{id}")).unwrap();
        assert!(!meta.derived_ready);
        assert!(meta.session_bytes > 0);
        assert_eq!(incomplete_sessions(&state).unwrap(), vec![id.clone()]);

        build_derived_artifacts(&state, &id, None, Privacy::Private, true, |_| {}).unwrap();
        let updated = entry(&root, &format!("session:{id}")).unwrap();
        assert!(updated.derived_ready);
        assert_eq!(updated.derived_revision, 1);
        assert_eq!(updated.privacy_rendered, Some(Privacy::Private));
        assert_eq!(updated.portuguese_rendered, Some(true));
        let sizes = updated.markdown_sizes.unwrap();
        assert!(sizes.direct > 0);
        assert!(root.join(&id).join(REPORT_FILE).is_file());
        assert!(root.join(&id).join(DIRECT_MD_FILE).is_file());

        with_fresh_analysis(&state, &format!("session:{id}"), true, |_, path, _| {
            assert!(path.is_file());
            Ok(())
        })
        .unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reading_and_saving_analysis_validates_policy_language_and_schema_under_the_writer_lock() {
        use obd_ai::debug::{
            Cat,
            collector::{CapturedEvent, PreConnectRing},
        };
        use obd_ai::markdown::SCHEMA_VERSION;

        let state = state();
        let root = root(&state).unwrap();
        let now = now_ms();
        let profile = "Perfil Simulado";
        let plate = "ZZZ0Z99";
        let system_user = "usuario-sintetico";
        let capture = Capture::new(
            HistoryVehicle {
                vin: Some(VIN_A.into()),
                profile_id: Some("perfil-sintetico".into()),
                profile_name: Some(profile.into()),
                ..Default::default()
            },
            now,
        );
        let mut debug = SessionDebugCollector::start(now, &mut PreConnectRing::default());
        debug.push(CapturedEvent::new(
            now + 5,
            Cat::System,
            None,
            None,
            format!("C:/Users/{system_user}/saida.md"),
            Some(serde_json::json!({ "plate": plate })),
        ));
        archive_session_raw(
            &state,
            &capture,
            now + 1_000,
            1_000,
            &session(now),
            Some(&debug),
        )
        .unwrap();
        let id = format!("session:{}", capture.id);
        let folder = root.join(&capture.id);
        let meta_path = folder.join(META_FILE);
        let analysis_path = folder.join(DIRECT_MD_FILE);

        build_derived_artifacts(&state, &capture.id, None, Privacy::Private, true, |_| {}).unwrap();
        // Simulate a queued job whose privacy snapshot came from the previous setting.
        build_derived_artifacts(&state, &capture.id, None, Privacy::Full, true, |step| {
            if step == 4 {
                let pending = entry(&root, &id).unwrap();
                assert!(!pending.derived_ready);
                assert!(incomplete_sessions(&state).unwrap().contains(&capture.id));
            }
        })
        .unwrap();
        let full = fs::read_to_string(&analysis_path).unwrap();
        assert!(full.contains("\n**Privacidade aplicada:** Tudo liberado\n"));
        for sensitive in [VIN_A, profile, plate, system_user] {
            assert!(
                full.contains(sensitive),
                "synthetic fixture is missing {sensitive}"
            );
        }

        let read_copy = || {
            with_fresh_analysis(&state, &id, false, |_, path, _| {
                assert!(state.derived_io.try_lock().is_err());
                assert!(state.history_io.try_lock().is_err());
                fs::read_to_string(path).map_err(io_error)
            })
            .unwrap()
        };
        let private = read_copy();
        assert!(private.contains("\n**Privacy applied:** Private\n"));
        for sensitive in [VIN_A, profile, plate, system_user] {
            assert!(
                !private.contains(sensitive),
                "Private retained synthetic {sensitive}"
            );
        }
        assert!(private.starts_with("# OBD2 Scanner · COMPLETE"));
        let summary = private
            .split_once("```json\n")
            .unwrap()
            .1
            .split_once("\n```")
            .unwrap()
            .0;
        let summary: serde_json::Value = serde_json::from_str(summary).unwrap();
        assert_eq!(summary["md_schema_version"], SCHEMA_VERSION);

        let destination = root.join("export.md");
        // An old file may already have the current interchange schema.
        let mut legacy = serde_json::to_value(entry(&root, &id).unwrap()).unwrap();
        legacy.as_object_mut().unwrap().remove("redactionRevision");
        write_json(&meta_path, &legacy).unwrap();
        fs::write(&analysis_path, "PerfilAzul").unwrap();
        assert!(!entry(&root, &id).unwrap().derived_ready);
        let debug_path = folder.join(DEBUG_JSONL_FILE);
        let original = fs::read(&debug_path).unwrap();
        fs::write(&debug_path, b"{}\n[0,").unwrap();
        assert!(
            with_fresh_analysis(&state, &id, false, |_, _, _| -> CmdResult<()> {
                panic!("must not consume stale Markdown")
            })
            .is_err()
        );
        assert!(folder.join(SESSION_FILE).is_file());
        assert!(!entry(&root, &id).unwrap().derived_ready);
        fs::write(&debug_path, original).unwrap();
        with_fresh_analysis(&state, &id, false, |_, path, _| {
            files::copy_atomic(path, &destination).map_err(io_error)
        })
        .unwrap();
        assert_eq!(fs::read_to_string(&destination).unwrap(), private);
        for stale_version in [None, Some("3.0.0".to_owned())] {
            let mut old = entry(&root, &id).unwrap();
            old.markdown_schema_version = stale_version;
            write_json(&meta_path, &old).unwrap();
            fs::write(&analysis_path, "Markdown de uma versão anterior").unwrap();
            with_fresh_analysis(&state, &id, false, |_, path, _| {
                files::copy_atomic(path, &destination).map_err(io_error)
            })
            .unwrap();
            assert_eq!(fs::read_to_string(&destination).unwrap(), private);
            let meta = entry(&root, &id).unwrap();
            assert_eq!(
                meta.markdown_schema_version.as_deref(),
                Some(SCHEMA_VERSION)
            );
        }
        let mut renamed = capture.vehicle.clone();
        renamed.profile_name = Some("Perfil renomeado".into());
        rename_profile(&state, &renamed).unwrap();
        assert!(!entry(&root, &id).unwrap().derived_ready);
        *state.privacy.lock().unwrap() = Privacy::Full;
        let full_after_rename = read_copy();
        assert!(full_after_rename.contains("Perfil renomeado"));
        assert!(!full_after_rename.contains(profile));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_raw_write_keeps_samples_for_retry_and_leaves_one_pending_entry_on_restart() {
        let app = state();
        let root = root(&app).unwrap();
        let id = {
            let mut recorder = app.recorder.lock().unwrap();
            recorder.start(session(now_ms()), profile_without_vin());
            recorder.active_id().unwrap().to_owned()
        };
        let folder = root.join(&id);
        let blocked = folder.join(SESSION_FILE);
        fs::create_dir_all(&blocked).unwrap();

        let failed = app.finish_recording(None).unwrap();
        assert!(failed.history_error.unwrap().message.contains(SESSION_FILE));
        assert_eq!(failed.last_id.as_deref(), Some(id.as_str()));
        assert_eq!(failed.last_frames, 1);
        assert!(app.recorder.lock().unwrap().pending_save.is_some());
        assert!(folder.join(META_FILE).is_file());
        assert!(list(&root).unwrap().is_empty());

        fs::remove_dir(blocked).unwrap();
        assert!(list_with_mode(&root, true).unwrap().is_empty());
        assert!(app.finish_recording(None).unwrap().history_error.is_none());
        assert!(app.recorder.lock().unwrap().pending_save.is_none());
        assert!(app.finish_recording(None).is_none());

        let restarted = AppState::default();
        restarted.history_dir.set(root.clone()).unwrap();
        assert_eq!(incomplete_sessions(&restarted).unwrap(), vec![id.clone()]);
        build_derived_artifacts(&restarted, &id, None, Privacy::Private, true, |_| {}).unwrap();
        let entries = list(&root).unwrap();
        assert_eq!(entries.len(), 1);
        let item = &entries[0];
        assert_eq!(item.id, format!("session:{id}"));
        assert_eq!(item.vehicle.profile_id.as_deref(), Some("default"));
        assert!(item.derived_ready);
        let recovered = load_recording(&restarted, &item.id).unwrap();
        assert_eq!(recovered.frames.len(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn blocked_optional_debug_file_keeps_raw_session_and_derived_artifacts_available() {
        use obd_ai::debug::collector::PreConnectRing;

        let app = state();
        let root = root(&app).unwrap();
        let now = now_ms();
        let capture = Capture::new(profile_without_vin(), now);
        let blocked = root.join(&capture.id).join(DEBUG_JSONL_FILE);
        fs::create_dir_all(&blocked).unwrap();
        let collector = SessionDebugCollector::start(now, &mut PreConnectRing::default());
        archive_session_raw(
            &app,
            &capture,
            now + 1_000,
            1_000,
            &session(now),
            Some(&collector),
        )
        .unwrap();
        assert_eq!(incomplete_sessions(&app).unwrap(), vec![capture.id.clone()]);
        assert!(
            build_derived_artifacts(&app, &capture.id, None, Privacy::Private, true, |_| {})
                .unwrap()
        );
        assert_eq!(list(&root).unwrap().len(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restart_recovers_legacy_raw_file_without_metadata_once() {
        let app = state();
        let root = root(&app).unwrap();
        let now = now_ms();
        let id = uuid::Uuid::new_v4().to_string();
        let folder = root.join(&id);
        fs::create_dir_all(&folder).unwrap();
        let mut recorded = session(now);
        recorded.vehicle.vin = Some(VIN_A.into());
        write_json(&folder.join(SESSION_FILE), &recorded.file()).unwrap();
        assert!(list(&root).unwrap().is_empty());

        assert_eq!(incomplete_sessions(&app).unwrap(), vec![id.clone()]);
        assert_eq!(incomplete_sessions(&app).unwrap(), vec![id.clone()]);
        let items = list(&root).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].vehicle.vin.as_deref(), Some(VIN_A));
        assert_eq!(items[0].duration_ms, 1_000);
        assert!(!items[0].derived_ready);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn report_and_markdown_failures_keep_raw_access_and_allow_retry() {
        let app = state();
        let root = root(&app).unwrap();
        let id = record(&app, now_ms(), profile_without_vin());
        let session_id = format!("session:{id}");
        let process = || build_derived_artifacts(&app, &id, None, Privacy::Private, true, |_| {});
        for (artifact, failure) in [
            (REPORT_FILE, DerivedFailure::Report),
            (DIRECT_MD_FILE, DerivedFailure::Markdown),
        ] {
            let blocked = root.join(&id).join(artifact);
            fs::create_dir(&blocked).unwrap();
            assert!(process().is_err());
            let item = entry(&root, &session_id).unwrap();
            assert_eq!(item.derived_failure, Some(failure));
            assert!(!item.derived_ready);
            assert!(incomplete_sessions(&app).unwrap().is_empty());
            assert_eq!(load_recording(&app, &session_id).unwrap().frames.len(), 1);
            fs::remove_dir(blocked).unwrap();
        }
        assert!(process().unwrap());
        let item = entry(&root, &session_id).unwrap();
        assert!(item.derived_ready);
        assert!(item.derived_failure.is_none());
        assert!(root.join(&id).join(REPORT_FILE).is_file());
        assert!(root.join(&id).join(DIRECT_MD_FILE).is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn retention_prunes_sessions_older_than_30_days_while_sparing_pinned_and_protected() {
        let state = state();
        let root = root(&state).unwrap();
        let now = now_ms();
        let old = now - RETENTION_MAX_AGE_MS - 10_000;
        let pinned = record(&state, old, profile_without_vin());
        set_saved(&root, &format!("session:{pinned}"), true).unwrap();
        let expired = record(&state, old, profile_without_vin());
        let fresh = record(&state, now - 1_000, profile_without_vin());

        // Simulate timestamp in past so age prune deletes `expired`
        for sid in [&pinned, &expired] {
            let mut m = entry(&root, &format!("session:{sid}")).unwrap();
            m.archived_at_unix_ms = old;
            m.ended_at_unix_ms = old;
            write_json(&root.join(sid).join(META_FILE), &m).unwrap();
        }
        prune(&state, &root).unwrap();
        assert!(entry(&root, &format!("session:{pinned}")).is_ok());
        assert!(entry(&root, &format!("session:{expired}")).is_err());
        assert!(entry(&root, &format!("session:{fresh}")).is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn session_annotations_keep_the_source_and_mark_derived_stale() {
        let state = state();
        let root = root(&state).unwrap();
        let source = record(&state, now_ms() - 5_000, profile_without_vin());
        let id = format!("session:{source}");
        build_derived_artifacts(&state, &source, None, Privacy::Private, true, |_| {}).unwrap();
        assert!(entry(&root, &id).unwrap().derived_ready);

        let marker = RecordingAnnotation::Marker {
            time_ms: 200,
            name: " Retomada ".into(),
        };
        assert_eq!(add_annotation(&root, &id, marker).unwrap().len(), 1);
        let item = entry(&root, &id).unwrap();
        assert!(item.saved);
        assert_eq!(item.revision, 2);
        assert!(!item.derived_ready);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn late_diagnostics_keep_their_id_and_reject_another_vin() {
        let state = state();
        let root = root(&state).unwrap();
        let vehicle = HistoryVehicle {
            vin: Some(VIN_A.into()),
            ..profile_without_vin()
        };
        let now = now_ms();
        let id = record(&state, now - 5_000, vehicle);
        let snap = Snapshot {
            vehicle: Some(serde_json::json!({ "identity": { "vin": VIN_A } })),
            dtcs: Some(serde_json::json!({ "stored": [] })),
            ..Default::default()
        };
        let different_car = Snapshot {
            vehicle: Some(serde_json::json!({ "identity": { "vin": VIN_B } })),
            ..Default::default()
        };
        assert!(!append_diagnostics(&state, &id, different_car, false).unwrap());
        assert!(append_diagnostics(&state, &id, snap, false).unwrap());
        let sid = format!("session:{id}");
        let recovered = load_recording(&state, &sid).unwrap();
        assert_eq!(recovered.vehicle.vin.as_deref(), Some(VIN_A));
        assert_eq!(recovered.diagnostics.len(), 1);
        assert_eq!(entry(&root, &sid).unwrap().revision, 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unidentified_real_car_enters_history_while_unsaved_or_demo_does_not() {
        let state = state();
        let root = root(&state).unwrap();
        let now = now_ms();

        // Real car with no VIN and no profile_id: must enter History ("Sem identificação") and build derived files.
        let unidentified = HistoryVehicle {
            demo: false,
            vin: None,
            profile_id: None,
            profile_name: None,
            time_zone: None,
        };
        let id = record(&state, now - 5_000, unidentified);
        build_derived_artifacts(&state, &id, None, Privacy::Private, true, |_| {}).unwrap();
        let item = entry(&root, &format!("session:{id}")).unwrap();
        assert!(item.derived_ready);
        assert!(root.join(&id).join(REPORT_FILE).is_file());
        assert!(root.join(&id).join(DIRECT_MD_FILE).is_file());

        // Connection with saving disabled (`demo: true` in HistoryVehicle): must NOT enter History.
        let unsaved = HistoryVehicle {
            demo: true,
            ..Default::default()
        };
        let unsaved_capture = Capture::new(unsaved, now - 2_000);
        archive_session_raw(
            &state,
            &unsaved_capture,
            now - 1_000,
            1_000,
            &session(now - 2_000),
            None,
        )
        .unwrap();
        assert!(entry(&root, &format!("session:{}", unsaved_capture.id)).is_err());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn demo_cannot_enter_history() {
        let state = state();
        let root = root(&state).unwrap();
        let mut demo = session(1);
        demo.adapter = "ELM327 (Demo (clone))".into();
        let capture = Capture::new(HistoryVehicle::default(), 1);
        archive_session_raw(&state, &capture, 2, 1, &demo, None).unwrap();
        assert!(list(&root).unwrap().is_empty());
        assert!(!root.exists());
        assert!(parts("session:../../somewhere").is_err());
        assert!(parts("debug:../somewhere").is_err());
    }

    #[test]
    fn end_diagnostics_are_merged_and_not_duplicated_across_memory_and_disk() {
        let state = state();
        let root = root(&state).unwrap();
        let now = now_ms();
        let vehicle = HistoryVehicle {
            vin: Some(VIN_A.into()),
            ..Default::default()
        };

        let mut s = session(now - 5_000);
        s.diagnostics = vec![
            Snapshot {
                t_ms: 500,
                moment: Some(obd_core::session::DiagnosticMoment::Start),
                dtcs: Some(serde_json::json!({"stored": []})),
                ..Default::default()
            },
            Snapshot {
                t_ms: 4_000,
                moment: Some(obd_core::session::DiagnosticMoment::End),
                link_stats: Some(obd_core::session::LinkStats {
                    ok_cycles: 100,
                    rate_hz: 5.9,
                    ..Default::default()
                }),
                ..Default::default()
            },
        ];
        let capture = Capture::new(vehicle, now - 5_000);
        let id = capture.id.clone();
        archive_session_raw(&state, &capture, now, 4_000, &s, None).unwrap();

        // Simulate `add_recording_diagnostics`: attaches to in-memory session AND appends to diagnostics.json.
        let mut mem_session = s.clone();
        let mut end_snap = Snapshot {
            t_ms: 4_000,
            moment: Some(obd_core::session::DiagnosticMoment::End),
            dtcs: Some(serde_json::json!({"stored": [], "pending": [], "permanent": []})),
            readiness: Some(serde_json::json!({"mil_on": false})),
            ..Default::default()
        };
        crate::recorder::merge_diagnostic_snapshot(&mut mem_session.diagnostics, end_snap.clone());
        end_snap.t_ms = 4_000;
        assert!(append_diagnostics(&state, &id, end_snap, true).unwrap());

        build_derived_artifacts(
            &state,
            &id,
            Some(&mem_session),
            Privacy::Private,
            true,
            |_| {},
        )
        .unwrap();
        let direct_md = fs::read_to_string(root.join(&id).join(DIRECT_MD_FILE)).unwrap();
        assert_eq!(direct_md.matches(r#""moment":"end""#).count(), 2); // once in summary diagnostic_snapshots, once in context diagnostics

        let loaded = load_from(&root, &format!("session:{id}")).unwrap();
        assert_eq!(loaded.diagnostics.len(), 2);
        let loaded_end = &loaded.diagnostics[1];
        assert_eq!(
            loaded_end.moment,
            Some(obd_core::session::DiagnosticMoment::End)
        );
        assert_eq!(
            loaded_end.link_stats.as_ref().map(|l| l.ok_cycles),
            Some(100)
        );
        assert!(loaded_end.dtcs.is_some());
        assert!(loaded_end.readiness.is_some());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn with_fresh_analysis_releases_privacy_lock_before_consume() {
        let state = state();
        let root = root(&state).unwrap();
        let id = record(&state, now_ms() - 2_000, profile_without_vin());
        let sid = format!("session:{id}");

        with_fresh_analysis(&state, &sid, true, |_, path, _| {
            // Privacy lock MUST be free so set_privacy / get_privacy never block on I/O.
            assert!(state.privacy.try_lock().is_ok());
            assert!(path.is_file());
            Ok(())
        })
        .unwrap();

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn read_optional_json_renames_corrupt_json_and_preserves_valid_files_on_io_error() {
        let dir = std::env::temp_dir().join(format!("obd-opt-json-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        // Missing file -> Ok(None).
        let missing = dir.join("missing.json");
        assert!(
            read_optional_json::<serde_json::Value>(&missing)
                .unwrap()
                .is_none()
        );

        // Valid JSON -> Ok(Some).
        let valid = dir.join("valid.json");
        fs::write(&valid, r#"{"ok":true}"#).unwrap();
        let parsed: serde_json::Value = read_optional_json(&valid).unwrap().unwrap();
        assert_eq!(parsed["ok"], true);

        // Corrupt JSON -> renamed to .danificado and returns Ok(None).
        let corrupt = dir.join("corrupt.json");
        fs::write(&corrupt, b"{broken json").unwrap();
        assert!(
            read_optional_json::<serde_json::Value>(&corrupt)
                .unwrap()
                .is_none()
        );
        assert!(!corrupt.exists());
        assert!(corrupt.with_extension("danificado").is_file());

        // Transient I/O error (locked file on Windows) -> returns Err and MUST NOT rename.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let locked_path = dir.join("locked.json");
            fs::write(&locked_path, r#"{"keep":1}"#).unwrap();
            let _lock = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&locked_path)
                .unwrap();
            assert!(read_optional_json::<serde_json::Value>(&locked_path).is_err());
            assert!(locked_path.is_file());
            assert!(!locked_path.with_extension("danificado").exists());
        }

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn history_commands_block_demo_mode_and_rename_enqueues_postprocess() {
        let app = state();
        let root = root(&app).unwrap();
        let vehicle = HistoryVehicle {
            profile_id: Some("car-demo-check".into()),
            profile_name: Some("Nome Antigo".into()),
            ..Default::default()
        };
        let id = record(&app, now_ms() - 2_000, vehicle.clone());
        let sid = format!("session:{id}");

        // Rename in real mode enqueues the session source UUID into postprocess.
        let renamed = HistoryVehicle {
            profile_name: Some("Nome Novo".into()),
            ..vehicle.clone()
        };
        assert!(!app.postprocess.is_busy());
        rename_profile_and_enqueue(&app, &renamed).unwrap();
        assert!(app.postprocess.is_busy());

        // Demo mode blocks all mutating/reading history operations (P18).
        *app.adapter.lock().unwrap() = Some(obd_core::elm327::AdapterInfo {
            transport: "Demo".into(),
            ..Default::default()
        });
        assert_eq!(
            delete_history_item(&app, &sid).unwrap_err().code,
            "demo_artifact"
        );
        assert_eq!(
            save_history_item(&app, &sid).unwrap_err().code,
            "demo_artifact"
        );
        assert_eq!(
            unsave_history_item(&app, &sid).unwrap_err().code,
            "demo_artifact"
        );
        assert_eq!(
            load_history_recording_for_window(&app, &sid)
                .err()
                .unwrap()
                .code,
            "demo_artifact"
        );
        assert_eq!(
            read_history_report(&app, &sid).unwrap_err().code,
            "demo_artifact"
        );
        assert_eq!(
            remove_profile_data_inner(&app, &renamed).unwrap_err().code,
            "demo_artifact"
        );
        assert_eq!(
            rename_profile_and_enqueue(&app, &renamed).unwrap_err().code,
            "demo_artifact"
        );
        // Entry must remain intact on disk.
        assert!(entry(&root, &sid).is_ok());

        // Real mode allows save/unsave/read_report/delete again.
        *app.adapter.lock().unwrap() = None;
        assert!(save_history_item(&app, &sid).unwrap().saved);
        assert!(!unsave_history_item(&app, &sid).unwrap().saved);
        assert_eq!(read_history_report(&app, &sid).unwrap().frames, 1);
        delete_history_item(&app, &sid).unwrap();
        assert!(entry(&root, &sid).is_err());

        fs::remove_dir_all(root).unwrap();
    }
}
