//! Unified local history archive (`historico/<uuid>/`).
//!
//! Each trip stores `session.json`, optional `debug.jsonl`, and `meta.json`
//! immediately in Passo 1, then derives `report.json`, `COMPLETO_DIRETO.md` and
//! `COMPLETO_CODIGO.md` asynchronously in Passo 2. Retention keeps unpinned
//! items for up to 30 days and 1 GiB total archive size.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use obd_ai::debug::collector::SessionDebugCollector;
use obd_ai::debug::{self, read};
use obd_ai::Privacy;
use obd_core::report::RecordingReport;
use obd_core::session::{Session, Snapshot};
use obd_core::vin::normalize_vehicle_vin as vin;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::analysis_export::{AnalysisFormat, Export};
use crate::{AppState, CmdError, CmdResult, blocking, files};

pub const DIR: &str = "historico";
pub const META_FILE: &str = "meta.json";
pub const SESSION_FILE: &str = "session.json";
pub const DEBUG_JSONL_FILE: &str = "debug.jsonl";
pub const REPORT_FILE: &str = "report.json";
pub const DIRECT_MD_FILE: &str = "COMPLETO_DIRETO.md";
pub const CODE_MD_FILE: &str = "COMPLETO_CODIGO.md";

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
    pub code: u64,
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
    pub derived_revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub privacy_rendered: Option<Privacy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub portuguese_rendered: Option<bool>,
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
            derived_revision: 0,
            privacy_rendered: None,
            portuguese_rendered: None,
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

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AnalysisFormatArg {
    Direct,
    Code,
}

impl From<AnalysisFormatArg> for AnalysisFormat {
    fn from(value: AnalysisFormatArg) -> Self {
        match value {
            AnalysisFormatArg::Direct => Self::Direct,
            AnalysisFormatArg::Code => Self::Code,
        }
    }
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
    if !path.exists() {
        return Ok(None);
    }
    match read_json(path) {
        Ok(value) => Ok(Some(value)),
        Err(_) => {
            let _ = fs::rename(path, path.with_extension("danificado"));
            Ok(None)
        }
    }
}

fn write_json(path: &Path, data: &impl Serialize) -> CmdResult<()> {
    files::verify_target(path, true)?;
    let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut writer = BufWriter::new(File::create(&temp).map_err(io_error)?);
        serde_json::to_writer(&mut writer, data).map_err(io_error)?;
        writer.flush().map_err(io_error)?;
        writer.get_ref().sync_all().map_err(io_error)?;
        drop(writer);
        fs::rename(&temp, path).map_err(io_error)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn entry(root: &Path, id: &str) -> CmdResult<HistoryEntry> {
    let (kind, source) = parts(id)?;
    let entry: HistoryEntry = read_json(&root.join(source).join(kind.metadata()))?;
    if entry.id != id || entry.kind != kind || entry.vehicle.demo {
        return Err(not_found());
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

pub(crate) fn prune(state: &AppState, root: &Path) -> CmdResult<()> {
    prune_with_protected(state, root, None)
}

pub(crate) fn prune_with_protected(
    state: &AppState,
    root: &Path,
    protected_source_id: Option<&str>,
) -> CmdResult<()> {
    files::sweep_temp(root, 2);
    let active_rec = state
        .recorder
        .lock()
        .ok()
        .and_then(|r| r.active_id().map(str::to_owned));
    let active_proc = state.postprocess.active_id();

    let mut items: Vec<(HistoryEntry, u64, bool)> = Vec::new();
    let mut total_bytes = 0u64;
    for item in list(root)? {
        let Ok((_, source)) = item.parts() else {
            continue;
        };
        let bytes = dir_bytes(&root.join(source));
        total_bytes = total_bytes.saturating_add(bytes);
        let protected = item.saved
            || protected_source_id == Some(source)
            || active_rec.as_deref() == Some(source)
            || active_proc.as_deref() == Some(source);
        items.push((item, bytes, protected));
    }

    let cutoff = now_ms().saturating_sub(RETENTION_MAX_AGE_MS);
    let mut survivors = Vec::with_capacity(items.len());
    for (item, bytes, protected) in items {
        let ts = item.archived_at_unix_ms.max(item.ended_at_unix_ms);
        if !protected && ts < cutoff {
            if item.kind != Kind::Debug || remove_original_debug(state, &item).is_ok() {
                if remove_item(root, &item).is_ok() {
                    total_bytes = total_bytes.saturating_sub(bytes);
                    continue;
                }
            }
        }
        survivors.push((item, bytes, protected));
    }

    if total_bytes > RETENTION_MAX_BYTES {
        let mut removable: Vec<_> = survivors
            .into_iter()
            .filter(|(_, _, protected)| !*protected)
            .collect();
        removable.sort_by_key(|(item, _, _)| item.archived_at_unix_ms.max(item.ended_at_unix_ms));
        for (item, bytes, _) in removable {
            if total_bytes <= RETENTION_MAX_BYTES {
                break;
            }
            if item.kind != Kind::Debug || remove_original_debug(state, &item).is_ok() {
                if remove_item(root, &item).is_ok() {
                    total_bytes = total_bytes.saturating_sub(bytes);
                }
            }
        }
    }
    Ok(())
}

/// Passo 1: atomic write of raw session, optional debug.jsonl, and `meta.json` (`derivedReady = false`).
#[cfg(test)]
pub(crate) fn archive_session_raw(
    state: &AppState,
    capture: &Capture,
    ended_at_unix_ms: u64,
    duration_ms: u64,
    session: &Session,
    debug_col: Option<&SessionDebugCollector>,
) -> CmdResult<()> {
    let archive = state.history_io.lock().unwrap();
    archive_session_raw_locked(
        state,
        &archive,
        capture,
        ended_at_unix_ms,
        duration_ms,
        session,
        debug_col,
    )
}

/// Variant of [`archive_session_raw`] when the caller already holds `state.history_io`.
pub(crate) fn archive_session_raw_locked(
    state: &AppState,
    _archive: &std::sync::MutexGuard<'_, ()>,
    capture: &Capture,
    ended_at_unix_ms: u64,
    duration_ms: u64,
    session: &Session,
    debug_col: Option<&SessionDebugCollector>,
) -> CmdResult<()> {
    if is_demo_session(session) || !capture.vehicle.can_archive() || session.frames.is_empty() {
        return Ok(());
    }
    let root = root(state)?;
    let folder = root.join(&capture.id);
    fs::create_dir_all(&folder).map_err(io_error)?;

    let session_path = folder.join(SESSION_FILE);
    if !session_path.exists() {
        write_json(&session_path, &session.file())?;
        crate::debug::saved("history_recording", &session_path);
    }
    let mut session_bytes = fs::metadata(&session_path).map_or(0, |m| m.len());

    if let Some(col) = debug_col {
        let debug_path = folder.join(DEBUG_JSONL_FILE);
        files::write_atomic_with(&debug_path, |out| {
            col.write_jsonl(out).map_err(std::io::Error::other)
        })
        .map_err(io_error)?;
        session_bytes = session_bytes.saturating_add(fs::metadata(&debug_path).map_or(0, |m| m.len()));
    }

    let mut item = HistoryEntry::new(Kind::Session, capture, ended_at_unix_ms, duration_ms);
    if let Ok(prev) = entry(&root, &item.id) {
        item.saved = prev.saved;
        item.revision = prev.revision;
        item.annotations = prev.annotations;
    }
    item.derived_ready = false;
    item.derived_revision = 0;
    item.session_bytes = session_bytes;
    item.event_summary = Some(EventSummary::from_session(session, None));
    write_json(&folder.join(META_FILE), &item)?;
    prune_with_protected(state, &root, Some(&capture.id))
}

/// Lists sessions in `historico/` whose Passo 2 artifacts are not up to date yet.
pub(crate) fn incomplete_sessions(state: &AppState) -> CmdResult<Vec<String>> {
    let root = root(state)?;
    let _archive = state.history_io.lock().unwrap();
    Ok(list(&root)?
        .into_iter()
        .filter(|e| e.kind == Kind::Session && !e.derived_ready)
        .filter_map(|e| e.parts().ok().map(|(_, s)| s.to_owned()))
        .collect())
}

/// Passo 2: builds `report.json`, `COMPLETO_DIRETO.md`, `COMPLETO_CODIGO.md`, baseline, and updates `meta.json`.
pub(crate) fn build_derived_artifacts(
    state: &AppState,
    source_id: &str,
    in_mem_session: Option<&Session>,
    privacy: Privacy,
    portuguese: bool,
    mut on_step: impl FnMut(u8),
) -> CmdResult<()> {
    if !valid_uuid(source_id) {
        return Err(not_found());
    }
    let root = root(state)?;
    let session_id = format!("session:{source_id}");
    let meta;
    let session_owned;
    let cached_report;
    let folder = root.join(source_id);
    let report_path = folder.join(REPORT_FILE);
    {
        let _archive = state.history_io.lock().unwrap();
        meta = entry(&root, &session_id)?;
        let report_fresh = meta.report_diagnostics_revision == Some(meta.diagnostics_revision)
            && report_path.exists();
        cached_report = if report_fresh {
            read_optional_json::<RecordingReport>(&report_path)?
        } else {
            None
        };
        let has_extra_diag = folder.join("diagnostics.json").exists();
        if let Some(mem) = in_mem_session {
            if !has_extra_diag {
                let report_cached = cached_report.is_some();
                let report = match cached_report {
                    Some(r) => r,
                    None => RecordingReport::from_session(mem),
                };
                drop(_archive);
                return write_derived_with_session(
                    state,
                    &root,
                    source_id,
                    &meta,
                    mem,
                    &report,
                    report_cached,
                    privacy,
                    portuguese,
                    &mut on_step,
                );
            }
            let extra_snapshots =
                read_optional_json::<Vec<Snapshot>>(&folder.join("diagnostics.json"))?;
            let mut overlay = mem.clone();
            if let Some(snaps) = extra_snapshots {
                for snap in snaps {
                    crate::recorder::merge_diagnostic_snapshot(&mut overlay.diagnostics, snap);
                }
            }
            if let Some(vin) = &meta.vehicle.vin {
                overlay.vehicle.vin = Some(vin.clone());
            }
            session_owned = Some(overlay);
        } else {
            session_owned = Some(load_from(&root, &session_id)?);
        }
    }
    let session = session_owned.as_ref().unwrap();
    let report_cached = cached_report.is_some();
    let report = match cached_report {
        Some(r) => r,
        None => RecordingReport::from_session(session),
    };
    write_derived_with_session(
        state,
        &root,
        source_id,
        &meta,
        session,
        &report,
        report_cached,
        privacy,
        portuguese,
        &mut on_step,
    )
}

#[allow(clippy::too_many_arguments)]
fn write_derived_with_session(
    state: &AppState,
    root: &Path,
    source_id: &str,
    meta_snapshot: &HistoryEntry,
    session: &Session,
    report: &RecordingReport,
    report_cached: bool,
    privacy: Privacy,
    portuguese: bool,
    on_step: &mut impl FnMut(u8),
) -> CmdResult<()> {
    if is_demo_session(session) || !meta_snapshot.vehicle.can_archive() {
        return Err(not_found());
    }
    let folder = root.join(source_id);
    if !report_cached {
        write_json(&folder.join(REPORT_FILE), report)?;
    }

    let debug_jsonl_path = folder.join(DEBUG_JSONL_FILE);
    let debug_jsonl = debug_jsonl_path.exists().then_some(debug_jsonl_path.as_path());
    let export = Export {
        vehicle: &meta_snapshot.vehicle,
        session: Some(session),
        report: Some(report),
        annotations: &meta_snapshot.annotations,
        debug: None,
        debug_jsonl,
        privacy,
        portuguese,
    };
    let summary = export.summary()?;

    on_step(3);
    let (direct_bytes, code_bytes) = write_both_md_files(
        &folder.join(DIRECT_MD_FILE),
        &folder.join(CODE_MD_FILE),
        |direct_out, code_out| {
            let res = export.write_both(&summary, direct_out, code_out);
            on_step(4);
            res
        },
    )?;

    let baseline = SessionBaseline::from_session_report(session, report);
    let event_summary = EventSummary::from_session(session, Some(report));
    let session_bytes = fs::metadata(folder.join(SESSION_FILE)).map_or(0, |m| m.len())
        + debug_jsonl.map_or(0, |p| fs::metadata(p).map_or(0, |m| m.len()));

    let _archive = state.history_io.lock().unwrap();
    let session_id = format!("session:{source_id}");
    if let Ok(mut current) = entry(root, &session_id) {
        current.derived_ready = true;
        current.derived_revision = meta_snapshot.revision;
        current.report_diagnostics_revision = Some(meta_snapshot.diagnostics_revision);
        current.privacy_rendered = Some(privacy);
        current.portuguese_rendered = Some(portuguese);
        current.session_bytes = session_bytes;
        current.markdown_sizes = Some(MarkdownSizes {
            direct: direct_bytes,
            code: code_bytes,
        });
        current.baseline = Some(baseline);
        current.event_summary = Some(event_summary);
        write_json(&folder.join(META_FILE), &current)?;
    }
    prune_with_protected(state, root, Some(source_id))
}

fn write_both_md_files(
    direct_path: &Path,
    code_path: &Path,
    write_fn: impl FnOnce(&mut BufWriter<File>, &mut BufWriter<File>) -> CmdResult<()>,
) -> CmdResult<(u64, u64)> {
    files::verify_target(direct_path, true)?;
    files::verify_target(code_path, true)?;
    let direct_tmp = direct_path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let code_tmp = code_path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let res = (|| {
        let mut direct_out = BufWriter::new(File::create(&direct_tmp).map_err(io_error)?);
        let mut code_out = BufWriter::new(File::create(&code_tmp).map_err(io_error)?);
        write_fn(&mut direct_out, &mut code_out)?;
        direct_out.flush().map_err(io_error)?;
        direct_out.get_ref().sync_all().map_err(io_error)?;
        let direct_len = direct_out.get_ref().metadata().map_err(io_error)?.len();
        drop(direct_out);
        code_out.flush().map_err(io_error)?;
        code_out.get_ref().sync_all().map_err(io_error)?;
        let code_len = code_out.get_ref().metadata().map_err(io_error)?.len();
        drop(code_out);
        fs::rename(&direct_tmp, direct_path).map_err(io_error)?;
        fs::rename(&code_tmp, code_path).map_err(io_error)?;
        Ok((direct_len, code_len))
    })();
    if res.is_err() {
        let _ = fs::remove_file(&direct_tmp);
        let _ = fs::remove_file(&code_tmp);
    }
    res
}

/// Ensures `COMPLETO_DIRETO.md` / `COMPLETO_CODIGO.md` match current revision, privacy, and language.
fn ensure_fresh_analysis(
    state: &AppState,
    id: &str,
    format: AnalysisFormat,
    portuguese: bool,
) -> CmdResult<PathBuf> {
    let privacy = state.privacy();
    let root = root(state)?;
    let (_, source_id) = parts(id)?;
    let folder = root.join(source_id);
    let target_name = match format {
        AnalysisFormat::Direct => DIRECT_MD_FILE,
        AnalysisFormat::Code => CODE_MD_FILE,
    };
    let file_path = folder.join(target_name);
    let needs_rebuild = {
        let _archive = state.history_io.lock().unwrap();
        let meta = entry(&root, id)?;
        !meta.derived_ready
            || meta.derived_revision != meta.revision
            || meta.privacy_rendered != Some(privacy)
            || meta.portuguese_rendered != Some(portuguese)
            || !file_path.exists()
    };
    if needs_rebuild {
        build_derived_artifacts(state, source_id, None, privacy, portuguese, |_| {})?;
    }
    Ok(file_path)
}

/// Store diagnostics received after recording closed, increment revision, and mark derived stale.
#[cfg(test)]
pub(crate) fn append_diagnostics(
    state: &AppState,
    id: &str,
    snap: Snapshot,
    attached: bool,
) -> CmdResult<bool> {
    let archive = state.history_io.lock().unwrap();
    append_diagnostics_locked(state, &archive, id, snap, attached)
}

/// Variant of [`append_diagnostics`] when the caller already holds `state.history_io`.
pub(crate) fn append_diagnostics_locked(
    state: &AppState,
    _archive: &std::sync::MutexGuard<'_, ()>,
    id: &str,
    mut snap: Snapshot,
    attached: bool,
) -> CmdResult<bool> {
    if !valid_uuid(id) {
        return Ok(false);
    }
    let root = root(state)?;
    let folder = root.join(id);
    if !folder.join(SESSION_FILE).is_file() {
        return Ok(false);
    }
    let path = folder.join("diagnostics.json");
    let mut snapshots: Vec<Snapshot> = read_optional_json(&path)?.unwrap_or_default();
    let vk = crate::recorder::snapshot_vin(&snap).map(str::to_owned);
    let Ok(mut item) = entry(&root, &format!("session:{id}")) else {
        return Ok(false);
    };
    if !item.vehicle.accepts_observed_vin(vk.as_deref()) {
        return Ok(false);
    }
    if !attached {
        snap.t_ms = item.duration_ms;
    }
    if let Some(vin) = &vk {
        item.vehicle.observed_vin(Some(vin));
    }
    item.revision = item.revision.saturating_add(1);
    item.diagnostics_revision = item.diagnostics_revision.saturating_add(1);
    item.derived_ready = false;
    crate::recorder::merge_diagnostic_snapshot(&mut snapshots, snap);
    write_json(&path, &snapshots)?;
    write_json(&folder.join(META_FILE), &item)?;
    if vk.is_some() {
        prune_with_protected(state, &root, Some(id))?;
    }
    Ok(true)
}

pub(crate) fn rename_profile(state: &AppState, profile: &HistoryVehicle) -> CmdResult<Vec<String>> {
    let root = root(state)?;
    let mut ids = Vec::new();
    for mut item in list(&root)?
        .into_iter()
        .filter(|item| item.vehicle.belongs_to(profile))
    {
        if item.vehicle.rename_if_owned(profile) {
            let (kind, source) = item.parts()?;
            write_json(&root.join(source).join(kind.metadata()), &item)?;
        }
        ids.push(item.id);
    }
    Ok(ids)
}

#[tauri::command]
pub(crate) async fn history_rename_profile(
    app: AppHandle,
    vehicle: HistoryVehicle,
) -> CmdResult<()> {
    let vehicle = vehicle.normalized();
    let name = vehicle
        .profile_name
        .as_deref()
        .filter(|name| !name.is_empty() && name.chars().count() <= 40)
        .ok_or_else(|| CmdError::other("file", "missing profile name"))?;
    let _ = name;
    if vehicle.identified_profile_id().is_none() || vehicle.demo {
        return Err(CmdError::other("file", "missing vehicle profile"));
    }
    blocking(move || {
        let state = app.state::<AppState>();
        if state.is_demo() {
            return Err(CmdError::other(
                "demo_artifact",
                "cannot rename a profile during a demo",
            ));
        }
        {
            let _archive = state.history_io.lock().unwrap();
            let _ = rename_profile(&state, &vehicle)?;
            state.recorder.lock().unwrap().rename_profile(&vehicle);
        }
        crate::debug::rename_active_vehicle(&state, &vehicle)?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_remove_profile_data(
    app: AppHandle,
    vehicle: HistoryVehicle,
) -> CmdResult<()> {
    let vehicle = vehicle.normalized();
    if vehicle.identified_profile_id().is_none() || vehicle.demo {
        return Err(CmdError::other("file", "missing vehicle profile"));
    }
    blocking(move || {
        let state = app.state::<AppState>();
        let _archive = state.history_io.lock().unwrap();
        state
            .recorder
            .lock()
            .unwrap()
            .remove_profile_data(&vehicle)?;
        let root = root(&state)?;
        for item in list(&root)?
            .into_iter()
            .filter(|item| item.vehicle.belongs_to(&vehicle))
        {
            remove_original_debug(&state, &item)?;
            remove_item(&root, &item)?;
        }
        if let Some(debug_root) = state.debug_dir.lock().unwrap().as_ref()
            && let Ok(entries) = fs::read_dir(debug_root)
        {
            let active = crate::debug::DIARY.status().session;
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(id) = name.to_str().filter(|id| debug::valid_session(id)) else {
                    continue;
                };
                if active.as_deref() == Some(id) {
                    continue;
                }
                let owner_path = entry.path().join(obd_ai::debug::writer::Recorder::OWNER_FILE);
                let Ok(bytes) = fs::read(&owner_path) else {
                    continue;
                };
                let Ok(owner) = serde_json::from_slice::<HistoryVehicle>(&bytes) else {
                    continue;
                };
                if owner.belongs_to(&vehicle) {
                    let _ = read::delete(debug_root, id);
                }
            }
        }
        Ok(())
    })
    .await
}

pub(crate) fn load_recording(state: &AppState, id: &str) -> CmdResult<Session> {
    let _archive = state.history_io.lock().unwrap();
    load_from(&root(state)?, id)
}

fn load_from(root: &Path, id: &str) -> CmdResult<Session> {
    let entry = entry(root, id)?;
    let (kind, source) = entry.parts()?;
    if kind != Kind::Session {
        return Err(not_found());
    }
    let folder = root.join(source);
    let mut session = crate::read_session(&folder.join(SESSION_FILE))?;
    let path = folder.join("diagnostics.json");
    if let Some(snapshots) = read_optional_json::<Vec<Snapshot>>(&path)? {
        for snap in snapshots {
            crate::recorder::merge_diagnostic_snapshot(&mut session.diagnostics, snap);
        }
    }
    if let Some(vin) = entry.vehicle.vin {
        session.vehicle.vin = Some(vin);
    }
    Ok(session)
}

pub(crate) fn archive_debug(
    state: &AppState,
    id: &str,
    vehicle: HistoryVehicle,
    ended_at_unix_ms: u64,
) -> CmdResult<()> {
    if !vehicle.can_archive() || !debug::valid_session(id) {
        return Ok(());
    }
    let source = state
        .debug_dir
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| io_error("no debug folder"))?;
    let source_dir = read::session_dir(&source, id).map_err(io_error)?;
    let info = read::info(&source, id).map_err(io_error)?;
    let started_at_unix_ms = info["started_at_unix_ms"]
        .as_u64()
        .unwrap_or(ended_at_unix_ms);
    let capture = Capture {
        id: id.to_owned(),
        vehicle: vehicle.normalized(),
        started_at_unix_ms,
    };
    let item = HistoryEntry::new(
        Kind::Debug,
        &capture,
        ended_at_unix_ms,
        ended_at_unix_ms.saturating_sub(started_at_unix_ms),
    );
    let _archive = state.history_io.lock().unwrap();
    let root = root(state)?;
    let group = root.join(id);
    let dest = group.join(id);
    fs::create_dir_all(&dest).map_err(io_error)?;
    for file in
        std::iter::once(source_dir.join(debug::INFO_FILE)).chain(read::event_files(&source_dir))
    {
        files::verify_target(&file, false)?;
        let name = file.file_name().ok_or_else(not_found)?;
        let target = dest.join(name);
        files::verify_target(&target, true)?;
        if fs::rename(&file, &target).is_err() {
            fs::copy(&file, &target).map_err(io_error)?;
            let _ = fs::remove_file(&file);
        }
    }
    let _ = fs::remove_file(source_dir.join(obd_ai::debug::writer::Recorder::OWNER_FILE));
    let _ = fs::remove_dir(&source_dir);
    let mut item = item;
    item.saved = entry(&root, &item.id).is_ok_and(|e| e.saved);
    write_json(&group.join(Kind::Debug.metadata()), &item)?;
    prune(state, &root)
}

pub(crate) fn has_debug_archive(state: &AppState, id: &str) -> CmdResult<bool> {
    if !debug::valid_session(id) {
        return Ok(false);
    }
    let root = root(state)?;
    let _archive = state.history_io.lock().unwrap();
    root.join(id)
        .join(Kind::Debug.metadata())
        .try_exists()
        .map_err(io_error)
}

pub(crate) fn debug_session_root(state: &AppState, id: &str) -> Option<PathBuf> {
    if !debug::valid_session(id) {
        return None;
    }
    let root = root(state).ok()?;
    let _archive = state.history_io.lock().unwrap();
    let group = root.join(id);
    (group.join(Kind::Debug.metadata()).is_file() && group.join(id).is_dir()).then_some(group)
}

pub(crate) fn debug_entries(state: &AppState) -> Vec<read::SessionEntry> {
    let Ok(root) = root(state) else {
        return Vec::new();
    };
    let _archive = state.history_io.lock().unwrap();
    let Ok(entries) = list(&root) else {
        return Vec::new();
    };
    entries
        .into_iter()
        .filter_map(|item| {
            let (kind, source) = item.parts().ok()?;
            if kind != Kind::Debug {
                return None;
            }
            let session_dir = root.join(source).join(source);
            if !session_dir.is_dir() {
                return None;
            }
            let info = read::info(&root.join(source), source).unwrap_or_default();
            Some(read::SessionEntry {
                id: source.to_owned(),
                started_at_unix_ms: info["started_at_unix_ms"]
                    .as_u64()
                    .unwrap_or(item.started_at_unix_ms),
                app_version: info["app_version"].as_str().unwrap_or("").to_owned(),
                bytes: dir_bytes(&session_dir),
            })
        })
        .collect()
}

fn set_saved(root: &Path, id: &str, saved: bool) -> CmdResult<HistoryEntry> {
    let mut item = entry(root, id)?;
    if item.saved != saved {
        let (kind, source) = item.parts()?;
        let path = root.join(source).join(kind.metadata());
        item.saved = saved;
        write_json(&path, &item)?;
    }
    Ok(item)
}

fn remove_item(root: &Path, item: &HistoryEntry) -> CmdResult<()> {
    let (_, id) = item.parts()?;
    fs::remove_dir_all(root.join(id)).map_err(io_error)
}

fn remove_original_debug(state: &AppState, item: &HistoryEntry) -> CmdResult<()> {
    let (kind, id) = item.parts()?;
    if kind != Kind::Debug {
        return Ok(());
    }
    if crate::debug::DIARY.status().session.as_deref() == Some(id) {
        return Err(CmdError::other("debug_in_use", "session being written"));
    }
    if let Some(root) = state.debug_dir.lock().unwrap().as_ref() {
        let dir = root.join(id);
        if dir.try_exists().map_err(io_error)? {
            files::verify_target(&dir.join(debug::INFO_FILE), false)?;
            read::delete(root, id).map_err(io_error)?;
        }
    }
    Ok(())
}

pub(crate) fn keep_exported_recording(state: &AppState, id: &str) -> CmdResult<()> {
    if !valid_uuid(id) {
        return Ok(());
    }
    let _archive = state.history_io.lock().unwrap();
    let root = root(state)?;
    let sid = format!("session:{id}");
    if entry(&root, &sid).is_ok() {
        let _ = set_saved(&root, &sid, true)?;
    }
    Ok(())
}

pub(crate) fn remove_debug_archives(
    state: &AppState,
    only: Option<&str>,
    keep: Option<&str>,
) -> CmdResult<()> {
    let _archive = state.history_io.lock().unwrap();
    let root = root(state)?;
    for item in list(&root)? {
        let (kind, id) = item.parts()?;
        if kind == Kind::Debug && only.is_none_or(|wanted| wanted == id) && Some(id) != keep {
            remove_item(&root, &item)?;
        }
    }
    Ok(())
}

    pub(crate) fn mark_debug_saved(state: &AppState, id: &str) -> CmdResult<()> {
    if !debug::valid_session(id) {
        return Ok(());
    }
    let _archive = state.history_io.lock().unwrap();
    let root = root(state)?;
    let id = format!("debug:{id}");
    if entry(&root, &id).is_ok() {
        let _ = set_saved(&root, &id, true)?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn history_list(
    app: AppHandle,
    strict: Option<bool>,
) -> CmdResult<Vec<HistoryEntry>> {
    let strict = strict.unwrap_or(false);
    blocking(move || {
        let state = app.state::<AppState>();
        if state.is_demo() {
            return Ok(Vec::new());
        }
        let _archive = state.history_io.lock().unwrap();
        let root = root(&state)?;
        list_with_mode(&root, strict)
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_quota(app: AppHandle) -> CmdResult<HistoryQuota> {
    blocking(move || {
        let state = app.state::<AppState>();
        if state.is_demo() {
            return Ok(HistoryQuota {
                total_bytes: 0,
                pinned_bytes: 0,
                quota_bytes: RETENTION_MAX_BYTES,
                session_count: 0,
                pinned_count: 0,
            });
        }
        let _archive = state.history_io.lock().unwrap();
        let root = root(&state)?;
        let entries = list(&root)?;
        let mut total_bytes = 0u64;
        let mut pinned_bytes = 0u64;
        let mut pinned_count = 0usize;
        for item in &entries {
            if let Ok((_, source)) = item.parts() {
                let bytes = dir_bytes(&root.join(source));
                total_bytes = total_bytes.saturating_add(bytes);
                if item.saved {
                    pinned_bytes = pinned_bytes.saturating_add(bytes);
                    pinned_count += 1;
                }
            }
        }
        Ok(HistoryQuota {
            total_bytes,
            pinned_bytes,
            quota_bytes: RETENTION_MAX_BYTES,
            session_count: entries.len(),
            pinned_count,
        })
    })
    .await
}

fn reveal_path(root: &Path, id: &str) -> CmdResult<String> {
    let (kind, source) = parts(id)?;
    let path = root.join(source).join(kind.metadata());
    let _ = entry(root, id)?;
    files::verify_target(&path, false)?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub(crate) async fn history_reveal_path(app: AppHandle, id: String) -> CmdResult<String> {
    blocking(move || {
        let state = app.state::<AppState>();
        if state.is_demo() {
            return Err(not_found());
        }
        let _archive = state.history_io.lock().unwrap();
        reveal_path(&root(&state)?, &id)
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_read_analysis(
    app: AppHandle,
    id: String,
    format: AnalysisFormatArg,
    portuguese: Option<bool>,
) -> CmdResult<String> {
    blocking(move || {
        let state = app.state::<AppState>();
        if state.is_demo() {
            return Err(not_found());
        }
        let portuguese = portuguese.unwrap_or_else(|| state.portuguese());
        let path = ensure_fresh_analysis(&state, &id, format.into(), portuguese)?;
        files::verify_target(&path, false)?;
        fs::read_to_string(path).map_err(io_error)
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_export_analysis(
    app: AppHandle,
    id: String,
    format: AnalysisFormatArg,
    path: String,
    portuguese: Option<bool>,
) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let dest = files::write_grant(&state, &path, &["md"])?;
    blocking(move || {
        let state = app.state::<AppState>();
        if state.is_demo() {
            return Err(not_found());
        }
        let portuguese = portuguese.unwrap_or_else(|| state.portuguese());
        let src = ensure_fresh_analysis(&state, &id, format.into(), portuguese)?;
        let _archive = state.history_io.lock().unwrap();
        let root = root(&state)?;
        files::verify_target(&src, false)?;
        files::copy_atomic(&src, &dest).map_err(io_error)?;
        set_saved(&root, &id, true)?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_delete(app: AppHandle, id: String) -> CmdResult<()> {
    blocking(move || {
        let state = app.state::<AppState>();
        let _archive = state.history_io.lock().unwrap();
        let root = root(&state)?;
        let item = entry(&root, &id)?;
        remove_original_debug(&state, &item)?;
        remove_item(&root, &item)
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_save(app: AppHandle, id: String) -> CmdResult<HistoryEntry> {
    blocking(move || {
        let state = app.state::<AppState>();
        let _archive = state.history_io.lock().unwrap();
        set_saved(&root(&state)?, &id, true)
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_unsave(app: AppHandle, id: String) -> CmdResult<HistoryEntry> {
    blocking(move || {
        let state = app.state::<AppState>();
        let _archive = state.history_io.lock().unwrap();
        let root = root(&state)?;
        let item = set_saved(&root, &id, false)?;
        prune(&state, &root)?;
        Ok(item)
    })
    .await
}

fn add_annotation(
    root: &Path,
    id: &str,
    mut annotation: RecordingAnnotation,
) -> CmdResult<Vec<RecordingAnnotation>> {
    let mut item = entry(root, id)?;
    let (kind, source) = parts(id)?;
    if kind != Kind::Session || !item.vehicle.can_archive() {
        return Err(not_found());
    }
    let valid = match &mut annotation {
        RecordingAnnotation::Marker { time_ms, name } => {
            *name = name.trim().chars().take(120).collect();
            *time_ms <= item.duration_ms
        }
        RecordingAnnotation::Excerpt { start_ms, end_ms } => {
            *start_ms < *end_ms && *end_ms <= item.duration_ms
        }
    };
    if !valid {
        return Err(CmdError::other("file", "annotation outside the recording"));
    }
    if !item.annotations.contains(&annotation) {
        item.annotations.push(annotation);
        item.saved = true;
        item.revision = item.revision.saturating_add(1);
        item.derived_ready = false;
        write_json(&root.join(source).join(kind.metadata()), &item)?;
    }
    Ok(item.annotations)
}

#[tauri::command]
pub(crate) async fn history_add_annotation(
    app: AppHandle,
    id: String,
    annotation: RecordingAnnotation,
) -> CmdResult<Vec<RecordingAnnotation>> {
    blocking(move || {
        let state = app.state::<AppState>();
        if state.is_demo() {
            return Err(not_found());
        }
        let source = {
            let _archive = state.history_io.lock().unwrap();
            let anns = add_annotation(&root(&state)?, &id, annotation)?;
            let (_, src) = parts(&id)?;
            (anns, src.to_owned())
        };
        state.postprocess.enqueue(source.1, None);
        Ok(source.0)
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_load_recording(
    app: AppHandle,
    id: String,
) -> CmdResult<files::SessionLoad> {
    blocking(move || {
        let state = app.state::<AppState>();
        files::load_for_window(&state, || load_recording(&state, &id))
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_read_report(
    app: AppHandle,
    id: String,
) -> CmdResult<RecordingReport> {
    blocking(move || {
        let state = app.state::<AppState>();
        let root = root(&state)?;
        let (kind, source) = parts(&id)?;
        if kind != Kind::Session {
            return Err(not_found());
        }
        let report_path = root.join(source).join(REPORT_FILE);
        let cached: Option<RecordingReport> = {
            let _archive = state.history_io.lock().unwrap();
            let meta = entry(&root, &id)?;
            if meta.report_diagnostics_revision == Some(meta.diagnostics_revision)
                && report_path.exists()
            {
                read_optional_json(&report_path)?
            } else {
                None
            }
        };
        if let Some(r) = cached {
            return Ok(r);
        }
        let session = load_recording(&state, &id)?;
        let report = RecordingReport::from_session(&session);
        let _ = write_json(&report_path, &report);
        Ok(report)
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_export(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    format: String,
    path: String,
) -> CmdResult<()> {
    crate::check_not_demo_export(&state)?;
    let (kind, _) = parts(&id)?;
    let extensions: &[&str] = match (kind, format.as_str()) {
        (Kind::Session, "csv" | "csv_br") => &["csv"],
        (Kind::Session, "json") => &["json"],
        (Kind::Debug, "md") => &["md"],
        _ => return Err(CmdError::other("format", "unknown export format")),
    };
    let path = files::write_grant(&state, &path, extensions)?;
    let privacy = state.privacy();
    let portuguese = state.portuguese();
    blocking(move || {
        let state = app.state::<AppState>();
        crate::check_not_demo_export(&state)?;
        let _archive = state.history_io.lock().unwrap();
        let root = root(&state)?;
        let item = entry(&root, &id)?;
        let (_, source) = item.parts()?;
        if kind == Kind::Debug {
            let debug_dir = root.join(source);
            let export = Export {
                vehicle: &item.vehicle,
                session: None,
                report: None,
                annotations: &[],
                debug: Some((&debug_dir, source)),
                debug_jsonl: None,
                privacy,
                portuguese,
            };
            let summary = export.summary()?;
            files::write_atomic_with(&path, |out| {
                export
                    .write(out, &summary, AnalysisFormat::Direct)
                    .map_err(|e| std::io::Error::other(e.message))
            })
            .map_err(io_error)?;
        } else {
            crate::write_recording(&load_from(&root, &id)?, &format, &path)?;
        }
        crate::debug::saved(
            match kind {
                Kind::Debug => "debug_export",
                _ => "recording_export",
            },
            &path,
        );
        set_saved(&root, &id, true)?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_export_excerpt(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    format: String,
    path: String,
    start_ms: u64,
    end_ms: u64,
    preserve_clock: bool,
) -> CmdResult<()> {
    crate::check_not_demo_export(&state)?;
    let (kind, _) = parts(&id)?;
    if kind != Kind::Session {
        return Err(not_found());
    }
    if start_ms > end_ms {
        return Err(CmdError::other("format", "invalid excerpt range"));
    }
    let extensions = crate::excerpt_extensions(&format)?;
    let dest = files::write_grant(&state, &path, extensions)?;
    let privacy = state.privacy();
    let portuguese = state.portuguese();
    blocking(move || {
        let state = app.state::<AppState>();
        crate::check_not_demo_export(&state)?;
        let root = root(&state)?;
        let _archive = state.history_io.lock().unwrap();
        let item = entry(&root, &id)?;
        let session = load_from(&root, &id)?;
        if is_demo_session(&session) {
            return Err(CmdError::other(
                "demo_artifact",
                "exports unavailable in demo mode",
            ));
        }
        let sliced = session.slice(start_ms, end_ms, preserve_clock);
        crate::write_excerpt(&sliced, &item.vehicle, &format, &dest, privacy, portuguese)?;
        crate::debug::saved("recording_excerpt_export", &dest);
        set_saved(&root, &id, true)?;
        Ok(())
    })
    .await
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
    fn passo1_then_passo2_creates_unified_meta_report_and_both_markdown_files() {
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
        assert!(sizes.direct > 0 && sizes.code > 0);
        assert!(root.join(&id).join(REPORT_FILE).is_file());
        assert!(root.join(&id).join(DIRECT_MD_FILE).is_file());
        assert!(root.join(&id).join(CODE_MD_FILE).is_file());

        // Flipping privacy to Full regenerates on demand
        let path = ensure_fresh_analysis(&state, &format!("session:{id}"), AnalysisFormat::Direct, true).unwrap();
        assert!(path.is_file());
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
        assert!(root.join(&id).join(CODE_MD_FILE).is_file());

        // Connection with saving disabled (`demo: true` in HistoryVehicle): must NOT enter History.
        let unsaved = HistoryVehicle {
            demo: true,
            ..Default::default()
        };
        let unsaved_capture = Capture::new(unsaved, now - 2_000);
        archive_session_raw(&state, &unsaved_capture, now - 1_000, 1_000, &session(now - 2_000), None).unwrap();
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

        build_derived_artifacts(&state, &id, Some(&mem_session), Privacy::Private, true, |_| {}).unwrap();
        let code_md = fs::read_to_string(root.join(&id).join(CODE_MD_FILE)).unwrap();
        assert_eq!(code_md.matches(r#""moment":"end""#).count(), 2); // once in summary diagnostic_snapshots, once in context diagnostics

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
}
