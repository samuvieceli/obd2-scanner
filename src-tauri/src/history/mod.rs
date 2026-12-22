//! Unified local history archive (`historico/<uuid>/`).
//!
//! Each recording publishes `session.json` after `meta.json` in Passo 1,
//! then derives `report.json` and `COMPLETO_DIRETO.md`
//! asynchronously in Passo 2. Retention keeps unpinned
//! items for up to 30 days and 1 GiB total archive size.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use obd_ai::Privacy;
use obd_ai::debug::collector::SessionDebugCollector;
use obd_ai::debug::{self, read};
use obd_core::interpret::Severity;
use obd_core::report::RecordingReport;
use obd_core::session::{Session, Snapshot};
use obd_core::vin::normalize_vehicle_vin as vin;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::analysis_export::Export;
use crate::{AppState, CmdError, CmdResult, blocking, files, lock_or_err};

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

/// Reference-counted retention holds keyed by history source folder ID.
///
/// Strict leaf lock: never acquires another lock or performs I/O while held,
/// so both `history_io` and `postprocess.queue` can consult or register holds
/// without risk of circular lock acquisition.
#[derive(Default)]
pub(crate) struct ProtectedSources {
    counts: Mutex<HashMap<String, usize>>,
}

pub(crate) struct OwnedSourceGuard {
    pins: Arc<ProtectedSources>,
    source_id: String,
}

impl ProtectedSources {
    pub(crate) fn hold_owned(self: &Arc<Self>, source_id: &str) -> OwnedSourceGuard {
        let mut counts = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        *counts.entry(source_id.to_owned()).or_insert(0) += 1;
        OwnedSourceGuard {
            pins: Arc::clone(self),
            source_id: source_id.to_owned(),
        }
    }

    pub(crate) fn snapshot(&self) -> HashSet<String> {
        self.counts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn is_protected(&self, source_id: &str) -> bool {
        self.counts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(source_id)
    }
}

impl Drop for OwnedSourceGuard {
    fn drop(&mut self) {
        let mut counts = self.pins.counts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = counts.get_mut(&self.source_id) {
            if *n <= 1 {
                counts.remove(&self.source_id);
            } else {
                *n -= 1;
            }
        }
    }
}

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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previous_profile_names: Vec<String>,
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
            const MAX_PREVIOUS_NAMES: usize = 20;
            if let Some(old) = self.profile_name.take()
                && !old.trim().is_empty()
                && !self.previous_profile_names.iter().any(|n| n == &old)
            {
                if self.previous_profile_names.len() >= MAX_PREVIOUS_NAMES {
                    self.previous_profile_names.remove(0);
                }
                self.previous_profile_names.push(old);
            }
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
        let mut alert_count = 0usize;
        let mut codes = std::collections::BTreeSet::new();
        for ev in &session.events {
            if ev.performance.is_some() {
                continue;
            }
            if ev.kind == "alert" {
                alert_count += 1;
            } else if ev.kind.starts_with("dtc") && !ev.code.is_empty() {
                codes.insert(ev.code.clone());
            }
        }
        Self {
            // Each code once, even when it went from pending to confirmed.
            dtc_count: codes.len(),
            alert_count,
            mark_count: crate::recorder::person_marks(session),
            finding_count: report.map_or(0, |r| {
                r.findings
                    .iter()
                    .filter(|f| f.severity >= Severity::Warning)
                    .count()
            }),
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
    #[serde(default)]
    pub(crate) report_calc_version: u32,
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
            report_calc_version: 0,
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

/// Pins an item after it was exported. Explicit deletion meanwhile (while
/// locks were released for external I/O) is not an error: the destination
/// file was saved and the removed source must not be recreated. Real I/O or
/// permission failures return `history_keep_failed` so callers distinguish a
/// completed destination file from a failed preservation update.
fn keep_after_export(root: &Path, id: &str) -> CmdResult<()> {
    match set_saved(root, id, true) {
        Ok(_) => Ok(()),
        Err(e) if e.code == not_found().code => Ok(()),
        Err(e) => Err(keep_failed(e)),
    }
}

fn keep_failed(error: CmdError) -> CmdError {
    CmdError::other("history_keep_failed", error.message)
}

fn not_found() -> CmdError {
    CmdError::other("history_not_found", "history item was not found")
}

fn io_error(error: impl ToString) -> CmdError {
    CmdError::other("history_io", error)
}

/// Only the failed save explicitly discarded by the user may lose its metadata.
pub(crate) fn discard_incomplete(state: &AppState, id: &str) -> CmdResult<()> {
    if !valid_uuid(id) {
        return Ok(());
    }
    let _io = lock_or_err(&state.history_io, "history_io")?;
    let folder = root(state)?.join(id);
    let meta = folder.join(META_FILE);
    if path_exists_no_follow(&meta)? && !path_exists_no_follow(&folder.join(SESSION_FILE))? {
        files::verify_target(&meta, false)?;
        fs::remove_file(meta).map_err(io_error)?;
        let _ = fs::remove_dir(folder);
    }
    Ok(())
}

fn root(state: &AppState) -> CmdResult<PathBuf> {
    state
        .history_dir
        .get()
        .cloned()
        .ok_or_else(|| io_error("no data folder"))
}

// Separate JSON read limits: small metadata vs. larger reports/diagnostics.
const MAX_METADATA_JSON_BYTES: u64 = 4 * 1024 * 1024;
const MAX_OPTIONAL_JSON_BYTES: u64 = 32 * 1024 * 1024;

pub(super) fn path_exists_no_follow(path: &Path) -> CmdResult<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_error(e)),
    }
}

/// True when a folder is empty or contains only incomplete temporary files
/// (no real session, diary, or report artifact).
fn is_orphan_partial_dir(dir: &Path) -> CmdResult<bool> {
    let entries = fs::read_dir(dir).map_err(io_error)?;
    for item in entries {
        let item = item.map_err(io_error)?;
        let file_type = item.file_type().map_err(io_error)?;
        if !file_type.is_file() {
            return Ok(false);
        }
        let name = item.file_name();
        let Some(name) = name.to_str() else {
            return Ok(false);
        };
        if !(name.contains(".tmp") || name.ends_with(".copy") || name.ends_with(".part")) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Removes stale orphan partial session/debug directories older than `max_age_hours`.
fn sweep_orphan_partial_dirs(root: &Path, max_age_hours: u64) {
    let max_age = std::time::Duration::from_secs(max_age_hours.saturating_mul(3600));
    let Ok(folders) = fs::read_dir(root) else {
        return;
    };
    for folder in folders.flatten() {
        let Ok(file_type) = folder.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let name = folder.file_name();
        let Some(id) = name.to_str() else {
            continue;
        };
        let kind = if valid_uuid(id) {
            Kind::Session
        } else if debug::valid_session(id) {
            Kind::Debug
        } else {
            continue;
        };
        let dir = folder.path();
        if path_exists_no_follow(&dir.join(kind.metadata())).unwrap_or(true) {
            continue;
        }
        let old = fs::symlink_metadata(&dir)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|mtime| mtime.elapsed().ok())
            .is_some_and(|age| age >= max_age);
        if old && is_orphan_partial_dir(&dir).unwrap_or(false) {
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

fn read_limited_file_json<T: serde::de::DeserializeOwned>(
    file: File,
    max_bytes: u64,
) -> Result<T, serde_json::Error> {
    use std::io::Read;
    let len = file.metadata().map_err(serde_json::Error::io)?.len();
    if len > max_bytes {
        return Err(serde_json::Error::io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "json file exceeds size limit",
        )));
    }
    serde_json::from_reader(BufReader::new(file.take(max_bytes)))
}

pub(super) fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> CmdResult<T> {
    files::verify_target(path, false)?;
    let file = File::open(path).map_err(io_error)?;
    read_limited_file_json(file, MAX_METADATA_JSON_BYTES).map_err(io_error)
}

fn check_existing_path(path: &Path) -> CmdResult<()> {
    if path_exists_no_follow(path)? {
        Ok(())
    } else {
        Err(not_found())
    }
}

fn read_entry_json<T: serde::de::DeserializeOwned>(path: &Path) -> CmdResult<T> {
    check_existing_path(path)?;
    files::verify_target(path, false)?;
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(not_found()),
        Err(e) => return Err(io_error(e)),
    };
    read_limited_file_json(file, MAX_METADATA_JSON_BYTES).map_err(io_error)
}

fn read_optional_json<T: serde::de::DeserializeOwned>(path: &Path) -> CmdResult<Option<T>> {
    if !path_exists_no_follow(path)? {
        return Ok(None);
    }
    files::verify_target(path, false)?;
    let file = File::open(path).map_err(io_error)?;
    match read_limited_file_json(file, MAX_OPTIONAL_JSON_BYTES) {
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
// 3: invalidate private Markdown generated before the identifier filter fixes.
const REDACTION_REVISION: u32 = 3;
/// Calculation revision for `RecordingReport`, baseline, and derived Markdown.
/// Legacy metadata defaults to zero so pre-fix cached reports recalculate.
/// 2: economy statistics in L/100 km worked out per reading (`reciprocal`).
/// 3: order samples by actual reading time, including engine transitions.
/// 4: evaluate the final frame and reject stale or implausible readings.
pub(super) const REPORT_CALC_VERSION: u32 = 4;

pub(super) fn report_is_current(meta: &HistoryEntry) -> bool {
    meta.report_calc_version == REPORT_CALC_VERSION
        && meta.report_diagnostics_revision == Some(meta.diagnostics_revision)
}

fn entry(root: &Path, id: &str) -> CmdResult<HistoryEntry> {
    let (kind, source) = parts(id)?;
    let folder = root.join(source);
    check_existing_path(&folder)?;
    let meta_path = folder.join(kind.metadata());
    let mut entry: HistoryEntry = read_entry_json(&meta_path)?;
    if entry.id != id || entry.kind != kind || entry.vehicle.demo {
        return Err(not_found());
    }
    if kind == Kind::Session {
        if entry.redaction_revision != REDACTION_REVISION || !report_is_current(&entry) {
            entry.derived_ready = false;
            entry.markdown_sizes = None;
        }
        let raw = folder.join(SESSION_FILE);
        check_existing_path(&raw)?;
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
                && path_exists_no_follow(&folder.path().join(kind.metadata()))?
                && (kind != Kind::Session
                    || path_exists_no_follow(&folder.path().join(SESSION_FILE))?)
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
    fn event_summary_counts_codes_marks_and_findings_once() {
        let event = |t_ms, kind: &str, code: &str| obd_core::session::Event {
            t_ms,
            kind: kind.into(),
            code: code.into(),
            performance: None,
        };
        let session = Session {
            events: vec![
                event(10, "dtc_pending", "P0301"),
                event(20, "dtc_stored", "P0301"),
                event(30, "alert", "coolant_temp"),
            ],
            // The recorder marks each event; only the last one is of the person.
            marks: vec![10, 20, 30, 40],
            ..Session::default()
        };
        let summary = EventSummary::from_session(&session, None);
        assert_eq!(summary.dtc_count, 1);
        assert_eq!(summary.alert_count, 1);
        assert_eq!(summary.mark_count, 1);
        assert_eq!(summary.finding_count, 0);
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
        assert_eq!(add_annotation(&root, &id, marker.clone()).unwrap().len(), 1);
        let item = entry(&root, &id).unwrap();
        assert!(item.saved);
        assert_eq!(item.revision, 2);
        assert!(!item.derived_ready);
        let mut capped = item;
        capped.annotations.resize(commands::MAX_ANNOTATIONS, marker);
        write_json(&root.join(&source).join(META_FILE), &capped).unwrap();
        assert!(
            add_annotation(
                &root,
                &id,
                RecordingAnnotation::Marker {
                    time_ms: 100,
                    name: "extra".into()
                }
            )
            .is_err()
        );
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
            ..Default::default()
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
        end_snap.dtcs = Some(serde_json::json!({"stored":["P0420"]}));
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
        assert!(direct_md.contains("P0420"));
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
            reveal_history_path(&app, &sid).unwrap_err().code,
            "demo_artifact"
        );
        assert_eq!(
            read_history_analysis(&app, &sid, Some(true))
                .unwrap_err()
                .code,
            "demo_artifact"
        );
        assert_eq!(
            add_history_annotation(
                &app,
                &sid,
                RecordingAnnotation::Marker {
                    time_ms: 0,
                    name: "m".into(),
                }
            )
            .unwrap_err()
            .code,
            "demo_artifact"
        );
        assert_eq!(
            retry_history_processing(&app, &sid).unwrap_err().code,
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

        // Real mode: missing item returns history_not_found (distinct from demo_artifact).
        *app.adapter.lock().unwrap() = None;
        let missing_id = "session:00000000-0000-4000-8000-000000000000";
        assert_eq!(
            reveal_history_path(&app, missing_id).unwrap_err().code,
            "history_not_found"
        );
        assert_eq!(
            retry_history_processing(&app, missing_id).unwrap_err().code,
            "history_not_found"
        );
        assert!(save_history_item(&app, &sid).unwrap().saved);
        assert!(!unsave_history_item(&app, &sid).unwrap().saved);
        assert_eq!(read_history_report(&app, &sid).unwrap().frames, 1);
        delete_history_item(&app, &sid).unwrap();
        assert!(entry(&root, &sid).is_err());

        fs::remove_dir_all(root).unwrap();
    }

    fn age_entry(root: &Path, id: &str, old_ms: u64) {
        let (kind, source) = parts(id).unwrap();
        let mut m = entry(root, id).unwrap();
        m.archived_at_unix_ms = old_ms;
        m.ended_at_unix_ms = old_ms;
        write_json(&root.join(source).join(kind.metadata()), &m).unwrap();
    }

    fn seed_debug_diary(dir: &Path, id: &str, vehicle: &HistoryVehicle, started_ms: u64) {
        let session_dir = dir.join(id);
        fs::create_dir_all(&session_dir).unwrap();
        write_json(
            &session_dir.join(obd_ai::debug::writer::Recorder::OWNER_FILE),
            vehicle,
        )
        .unwrap();
        fs::write(
            session_dir.join(debug::INFO_FILE),
            serde_json::json!({
                "session_id": id,
                "started_at_unix_ms": started_ms,
                "app_version": "0.9.0-beta"
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            session_dir.join("eventos-001.jsonl"),
            "{\"t\":\"10:00:00.000\",\"ms\":0,\"cat\":\"config\",\"text\":\"f9-test\"}\n",
        )
        .unwrap();
    }

    #[test]
    fn f9_rebuild_protected_across_barriers_against_age_and_quota_prune() {
        use std::sync::{Arc, Barrier};
        let app = Arc::new(state());
        let root = root(&app).unwrap();
        let old = now_ms() - RETENTION_MAX_AGE_MS - 10_000;
        let target = record(&app, old, profile_without_vin());
        let sibling_age = record(&app, old, profile_without_vin());
        let sibling_quota = record(&app, now_ms() - 1_000, profile_without_vin());
        age_entry(&root, &format!("session:{target}"), old);
        age_entry(&root, &format!("session:{sibling_age}"), old);

        // Two barrier pairs: Step 3 (between read and Markdown write) and Step 4 (after write, before meta/consume).
        let step3_enter = Arc::new(Barrier::new(2));
        let step3_done = Arc::new(Barrier::new(2));
        let step4_enter = Arc::new(Barrier::new(2));
        let step4_done = Arc::new(Barrier::new(2));

        let (app_bg, root_bg) = (Arc::clone(&app), root.clone());
        let (s3e, s3d) = (Arc::clone(&step3_enter), Arc::clone(&step3_done));
        let (s4e, s4d) = (Arc::clone(&step4_enter), Arc::clone(&step4_done));
        let pruner = std::thread::spawn(move || {
            s3e.wait();
            {
                let _archive = app_bg.history_io.lock().unwrap();
                prune(&app_bg, &root_bg).unwrap();
            }
            s3d.wait();

            s4e.wait();
            {
                let _archive = app_bg.history_io.lock().unwrap();
                // Force quota prune (max_bytes = 1): protected target must survive, sibling_quota must go.
                prune_with_limits(&app_bg, &root_bg, None, RETENTION_MAX_AGE_MS, 1).unwrap();
            }
            s4d.wait();
        });

        let sid = format!("session:{target}");
        let (md, _pin) = with_fresh_analysis_pinned_with_step(
            &app,
            &sid,
            true,
            |step| {
                if step == 3 {
                    step3_enter.wait();
                    step3_done.wait();
                } else if step == 4 {
                    step4_enter.wait();
                    step4_done.wait();
                }
            },
            |_, path, _| {
                assert!(app.protected_sources.is_protected(&target));
                fs::read_to_string(path).map_err(io_error)
            },
        )
        .unwrap();
        pruner.join().unwrap();

        assert!(md.contains("COMPLETO"));
        assert!(entry(&root, &sid).is_ok());
        assert!(entry(&root, &format!("session:{sibling_age}")).is_err());
        assert!(entry(&root, &format!("session:{sibling_quota}")).is_err());
        drop(_pin);
        assert!(!app.protected_sources.is_protected(&target));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn f9_queue_transition_overlapping_clients_and_error_release() {
        let app = state();
        let root = root(&app).unwrap();
        let old = now_ms() - RETENTION_MAX_AGE_MS - 10_000;
        let target = record(&app, old, profile_without_vin());
        let sibling = record(&app, old, profile_without_vin());
        age_entry(&root, &format!("session:{target}"), old);
        age_entry(&root, &format!("session:{sibling}"), old);

        // 1. Item sitting in postprocess queue survives both age and quota pruning.
        app.postprocess
            .enqueue(&app.protected_sources, target.clone(), None);
        assert!(app.protected_sources.is_protected(&target));
        {
            let _archive = app.history_io.lock().unwrap();
            prune_with_limits(&app, &root, None, RETENTION_MAX_AGE_MS, 1).unwrap();
        }
        assert!(entry(&root, &format!("session:{target}")).is_ok());
        assert!(entry(&root, &format!("session:{sibling}")).is_err());

        // 2. Transition from queue to active execution preserves protection with zero gap.
        let (popped, job_pin) = app.postprocess.pop_for_test().unwrap();
        assert_eq!(popped, target);
        assert!(app.protected_sources.is_protected(&target));

        // 3. Overlapping clients: releasing the first client keeps protection until the second drops.
        let client2 = app.protected_sources.hold_owned(&target);
        drop(job_pin);
        app.postprocess.finish_for_test();
        assert!(app.protected_sources.is_protected(&target));
        {
            let _archive = app.history_io.lock().unwrap();
            prune(&app, &root).unwrap();
        }
        assert!(entry(&root, &format!("session:{target}")).is_ok());
        drop(client2);
        assert!(!app.protected_sources.is_protected(&target));

        // 4. Error/early return inside with_fresh_analysis releases protection automatically.
        let sid = format!("session:{target}");
        let err = with_fresh_analysis(&app, &sid, true, |_, _, _| -> CmdResult<()> {
            Err(io_error("simulated consumer error"))
        })
        .unwrap_err();
        assert_eq!(err.code, "history_io");
        assert!(!app.protected_sources.is_protected(&target));

        // Now unprotected, eligible item is pruned normally.
        {
            let _archive = app.history_io.lock().unwrap();
            prune(&app, &root).unwrap();
        }
        assert!(entry(&root, &sid).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn f9_slow_external_exports_release_history_io_and_protect_until_keep() {
        use std::sync::{Arc, Barrier};
        let app = Arc::new(state());
        let root = root(&app).unwrap();
        let old = now_ms() - RETENTION_MAX_AGE_MS - 10_000;

        // Test all three session export routes: analysis, full recording, excerpt.
        for route in ["analysis", "recording", "excerpt"] {
            let target = record(&app, old, profile_without_vin());
            let sibling = record(&app, old, profile_without_vin());
            age_entry(&root, &format!("session:{target}"), old);
            age_entry(&root, &format!("session:{sibling}"), old);
            let sid = format!("session:{target}");

            let in_write = Arc::new(Barrier::new(2));
            let done_prune = Arc::new(Barrier::new(2));
            let (app_bg, root_bg) = (Arc::clone(&app), root.clone());
            let (iw, dp) = (Arc::clone(&in_write), Arc::clone(&done_prune));
            let pruner = std::thread::spawn(move || {
                iw.wait();
                // External write MUST NOT hold history_io.
                let archive = app_bg
                    .history_io
                    .try_lock()
                    .expect("external export must release history_io");
                prune_with_limits(&app_bg, &root_bg, None, RETENTION_MAX_AGE_MS, 1).unwrap();
                drop(archive);
                dp.wait();
            });

            match route {
                "analysis" => export_analysis_with_writer(&app, &sid, true, |_, content| {
                    assert!(!content.is_empty());
                    in_write.wait();
                    done_prune.wait();
                    Ok(())
                })
                .unwrap(),
                "recording" => export_history_with_writer(
                    &app,
                    &sid,
                    |session, _| {
                        assert!(!session.frames.is_empty());
                        in_write.wait();
                        done_prune.wait();
                        Ok(())
                    },
                    |_, _, _, _| unreachable!(),
                )
                .unwrap(),
                "excerpt" => export_excerpt_with_writer(&app, &sid, 0, 1_500, true, |sliced, _| {
                    assert!(!sliced.frames.is_empty());
                    in_write.wait();
                    done_prune.wait();
                    Ok(())
                })
                .unwrap(),
                _ => unreachable!(),
            }
            pruner.join().unwrap();

            assert!(!app.protected_sources.is_protected(&target));
            let saved_item = entry(&root, &sid).unwrap();
            assert!(saved_item.saved, "route {route} must pin item");
            assert!(entry(&root, &format!("session:{sibling}")).is_err());
            // Survives subsequent pruning after pin is released because saved == true.
            {
                let _archive = app.history_io.lock().unwrap();
                prune_with_limits(&app, &root, None, RETENTION_MAX_AGE_MS, 1).unwrap();
            }
            assert!(entry(&root, &sid).is_ok());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn f9_explicit_delete_during_export_and_permission_error_distinguished() {
        use std::sync::{Arc, Barrier};
        let app = Arc::new(state());
        let root = root(&app).unwrap();
        let out_dir = std::env::temp_dir().join(format!("obd-f9-out-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&out_dir).unwrap();

        // 1. Explicit deletion during slow external write: destination succeeds,
        //    keep_after_export returns Ok(()) and NEVER recreates the deleted folder.
        let id = record(&app, now_ms() - 2_000, profile_without_vin());
        let sid = format!("session:{id}");
        let dest = out_dir.join("deleted-during-export.json");
        let in_write = Arc::new(Barrier::new(2));
        let deleted = Arc::new(Barrier::new(2));
        let (app_bg, sid_bg) = (Arc::clone(&app), sid.clone());
        let (iw, del) = (Arc::clone(&in_write), Arc::clone(&deleted));
        let deleter = std::thread::spawn(move || {
            iw.wait();
            delete_history_item(&app_bg, &sid_bg).unwrap();
            del.wait();
        });
        export_history_with_writer(
            &app,
            &sid,
            |session, _| {
                in_write.wait();
                deleted.wait();
                fs::write(&dest, session.try_to_json().unwrap()).map_err(io_error)
            },
            |_, _, _, _| unreachable!(),
        )
        .unwrap();
        deleter.join().unwrap();
        assert!(dest.is_file());
        assert!(!root.join(&id).exists());

        // 2. Permission/lock failure on meta.json during preservation:
        //    destination file is preserved intact, while error code is `history_keep_failed`.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let locked_id = record(&app, now_ms() - 2_000, profile_without_vin());
            let locked_sid = format!("session:{locked_id}");
            let locked_dest = out_dir.join("locked-meta.json");
            let meta_path = root.join(&locked_id).join(META_FILE);
            let mut lock_guard: Option<File> = None;

            let err = export_history_with_writer(
                &app,
                &locked_sid,
                |session, _| {
                    fs::write(&locked_dest, session.try_to_json().unwrap()).map_err(io_error)?;
                    lock_guard = Some(
                        fs::OpenOptions::new()
                            .read(true)
                            .share_mode(0)
                            .open(&meta_path)
                            .unwrap(),
                    );
                    Ok(())
                },
                |_, _, _, _| unreachable!(),
            )
            .unwrap_err();
            assert_eq!(err.code, "history_keep_failed");
            assert!(locked_dest.is_file());
            drop(lock_guard);
            // After restart/unlock, item remains intact and readable in History.
            let after = entry(&root, &locked_sid).unwrap();
            assert!(!after.saved);
        }

        fs::remove_dir_all(out_dir).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn f9_active_vs_archived_debug_diary_export_and_marking_failure() {
        use std::sync::{Arc, Barrier};
        let app = Arc::new(state());
        let root = root(&app).unwrap();
        let debug_dir = std::env::temp_dir().join(format!("obd-f9-dbg-{}", uuid::Uuid::new_v4()));
        let out_dir = std::env::temp_dir().join(format!("obd-f9-dbgout-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&debug_dir).unwrap();
        fs::create_dir_all(&out_dir).unwrap();
        *app.debug_dir.lock().unwrap() = Some(debug_dir.clone());
        let vehicle = HistoryVehicle {
            profile_id: Some("car-f9".into()),
            profile_name: Some("Carro F9".into()),
            ..Default::default()
        };

        // 1. Active diary without history entry exports cleanly and creates no history folder.
        let active_id = "2026-12-14_10-00-00";
        seed_debug_diary(&debug_dir, active_id, &vehicle, now_ms() - 5_000);
        let active_dest = out_dir.join("active-diary.md");
        let n = crate::debug::export_debug_with_writer(
            &app,
            &debug_dir,
            active_id,
            true,
            |_, _, cap| {
                assert_eq!(cap.events.len(), 1);
                fs::write(&active_dest, "active-ok").map_err(io_error)?;
                Ok(9)
            },
        )
        .unwrap();
        assert_eq!(n, 9);
        assert!(active_dest.is_file());
        assert!(!root.join(active_id).exists());

        // 2. Archived diary via History export AND debug_export: releases history_io,
        //    survives concurrent age+quota prune, and persists saved = true.
        let old = now_ms() - RETENTION_MAX_AGE_MS - 10_000;
        let archived_id = "2026-11-01_09-00-00";
        seed_debug_diary(&debug_dir, archived_id, &vehicle, old);
        crate::debug::with_diary_lifecycle(|| {
            archive_debug(&app, archived_id, vehicle.clone(), old + 1_000).unwrap();
            let item = entry(&root, &format!("debug:{archived_id}")).unwrap();
            fs::create_dir(debug_dir.join(archived_id)).unwrap();
            assert_eq!(
                remove_original_debug(&app, &item, false).unwrap_err().code,
                "debug_in_use"
            );
            fs::remove_dir(debug_dir.join(archived_id)).unwrap();
            remove_original_debug(&app, &item, true).unwrap();
        });
        let sibling_id = "2026-11-01_08-00-00";
        seed_debug_diary(&debug_dir, sibling_id, &vehicle, old);
        archive_debug(&app, sibling_id, vehicle.clone(), old + 1_000).unwrap();
        age_entry(&root, &format!("debug:{archived_id}"), old);
        age_entry(&root, &format!("debug:{sibling_id}"), old);

        let in_write = Arc::new(Barrier::new(2));
        let done_prune = Arc::new(Barrier::new(2));
        let (app_bg, root_bg) = (Arc::clone(&app), root.clone());
        let (iw, dp) = (Arc::clone(&in_write), Arc::clone(&done_prune));
        let pruner = std::thread::spawn(move || {
            iw.wait();
            let archive = app_bg
                .history_io
                .try_lock()
                .expect("history debug export must release history_io");
            prune_with_limits(&app_bg, &root_bg, None, RETENTION_MAX_AGE_MS, 1).unwrap();
            drop(archive);
            dp.wait();
        });
        export_history_with_writer(
            &app,
            &format!("debug:{archived_id}"),
            |_, _| unreachable!(),
            |_, _, _, cap| {
                assert_eq!(cap.events.len(), 1);
                in_write.wait();
                done_prune.wait();
                Ok(())
            },
        )
        .unwrap();
        pruner.join().unwrap();
        assert!(entry(&root, &format!("debug:{archived_id}")).unwrap().saved);
        assert!(entry(&root, &format!("debug:{sibling_id}")).is_err());

        // 3. Archived diary marking failure in debug_export reports `history_keep_failed`
        //    while keeping destination intact and leaving history intact after restart.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let locked_id = "2026-11-02_09-00-00";
            seed_debug_diary(&debug_dir, locked_id, &vehicle, now_ms() - 3_000);
            archive_debug(&app, locked_id, vehicle.clone(), now_ms() - 2_000).unwrap();
            let dest = out_dir.join("archived-locked.md");
            let meta_path = root.join(locked_id).join(Kind::Debug.metadata());
            let mut lock_guard: Option<File> = None;

            let err = crate::debug::export_debug_with_writer(
                &app,
                &debug_dir,
                locked_id,
                true,
                |_, _, cap| {
                    assert_eq!(cap.events.len(), 1);
                    fs::write(&dest, "archived-ok").map_err(io_error)?;
                    lock_guard = Some(
                        fs::OpenOptions::new()
                            .read(true)
                            .share_mode(0)
                            .open(&meta_path)
                            .unwrap(),
                    );
                    Ok(11)
                },
            )
            .unwrap_err();
            assert_eq!(err.code, "history_keep_failed");
            assert!(dest.is_file());
            drop(lock_guard);
            let reopened = entry(&root, &format!("debug:{locked_id}")).unwrap();
            assert!(!reopened.saved);
        }

        fs::remove_dir_all(out_dir).unwrap();
        fs::remove_dir_all(debug_dir).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn f10_stale_report_calc_version_recalculates_on_direct_read_analysis_and_restart() {
        let app = state();
        let root = root(&app).unwrap();
        let start = now_ms() - 5_000;
        let capture = Capture::new(profile_without_vin(), start);
        let source_id = capture.id.clone();
        let full_id = format!("session:{source_id}");
        let mut session = Session {
            started_at_unix_ms: start,
            ..Default::default()
        };
        session.frames = (0..=60u64)
            .map(|s| Frame {
                t_ms: s * 1000,
                values: [("rpm", 900.0), ("coolant_temp", 118.0), ("speed", 0.0)].into(),
                ..Frame::default()
            })
            .collect();
        session.frames.push(Frame {
            t_ms: 180_000,
            values: [("rpm", 900.0), ("coolant_temp", 118.0), ("speed", 0.0)].into(),
            ..Frame::default()
        });
        archive_session_raw(&app, &capture, start + 180_000, 180_000, &session, None).unwrap();
        let folder = root.join(&source_id);
        build_derived_artifacts(
            &app,
            &source_id,
            Some(&session),
            Privacy::Private,
            true,
            |_| {},
        )
        .unwrap();

        // Simulate a pre-fix cached report (previous calculation version, same diagnostics_revision)
        // with an inflated 176 s duration in report.json.
        let report_path = folder.join(REPORT_FILE);
        let mut stale_report: RecordingReport = read_optional_json(&report_path).unwrap().unwrap();
        let real_seconds = stale_report
            .findings
            .iter()
            .find(|f| f.id == "coolant_overheat")
            .unwrap()
            .seconds;
        assert!(
            real_seconds < 70,
            "expected real duration without 120s gap, got {real_seconds}"
        );
        stale_report
            .findings
            .iter_mut()
            .find(|f| f.id == "coolant_overheat")
            .unwrap()
            .seconds = 176;
        write_json(&report_path, &stale_report).unwrap();

        let meta_path = folder.join(META_FILE);
        let mut stale_meta: HistoryEntry = read_entry_json(&meta_path).unwrap();
        stale_meta.report_calc_version = REPORT_CALC_VERSION - 1;
        write_json(&meta_path, &stale_meta).unwrap();

        // 1. Restart detection marks the stale entry as pending.
        assert_eq!(
            incomplete_sessions(&app).unwrap(),
            vec![source_id.to_owned()]
        );

        // 2. Direct report read ignores stale report.json and recalculates.
        let direct = read_history_report(&app, &full_id).unwrap();
        assert_eq!(
            direct
                .findings
                .iter()
                .find(|f| f.id == "coolant_overheat")
                .unwrap()
                .seconds,
            real_seconds
        );

        // 3. Reading analysis before report recalculates report.json + Markdown + version.
        with_fresh_analysis(&app, &full_id, true, |_, md, _| {
            assert!(md.is_file());
            Ok(())
        })
        .unwrap();
        let refreshed_meta = entry(&root, &full_id).unwrap();
        assert!(refreshed_meta.derived_ready);
        assert_eq!(refreshed_meta.report_calc_version, REPORT_CALC_VERSION);
        assert!(incomplete_sessions(&app).unwrap().is_empty());

        // 4. Once at REPORT_CALC_VERSION, direct read reuses cached report.json.
        let mut sentinel: RecordingReport = read_optional_json(&report_path).unwrap().unwrap();
        sentinel.frames = 9999;
        write_json(&report_path, &sentinel).unwrap();
        assert_eq!(read_history_report(&app, &full_id).unwrap().frames, 9999);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rename_if_owned_tracks_previous_names_deduped_and_capped() {
        let mut v = HistoryVehicle {
            profile_id: Some("p1".into()),
            profile_name: Some("Nome 0".into()),
            ..Default::default()
        };
        let target = |name: &str| HistoryVehicle {
            profile_id: Some("p1".into()),
            profile_name: Some(name.into()),
            ..Default::default()
        };

        assert!(v.rename_if_owned(&target("Nome 1")));
        assert_eq!(v.previous_profile_names, vec!["Nome 0"]);

        // Renaming back to an already-recorded name must not duplicate it.
        assert!(v.rename_if_owned(&target("Nome 0")));
        assert!(v.rename_if_owned(&target("Nome 2")));
        assert_eq!(v.previous_profile_names, vec!["Nome 0", "Nome 1"]);

        // Same name is a no-op.
        assert!(!v.rename_if_owned(&target("Nome 2")));

        // Cap at 20 previous names, dropping oldest first.
        for i in 3..=25 {
            assert!(v.rename_if_owned(&target(&format!("Nome {i}"))));
        }
        assert_eq!(v.previous_profile_names.len(), 20);
        assert_eq!(v.previous_profile_names.first().unwrap(), "Nome 5");
        assert_eq!(v.previous_profile_names.last().unwrap(), "Nome 24");
    }

    #[test]
    fn orphan_partial_dir_and_stale_diagnostics_revision_checks() {
        let state = state();
        let root = root(&state).unwrap();

        // Empty or temp-only directory counts as orphan partial; real file does not.
        let orphan = root.join("orphan-dir");
        fs::create_dir_all(&orphan).unwrap();
        assert!(is_orphan_partial_dir(&orphan).unwrap());
        fs::write(orphan.join("meta.json.tmp"), b"{}").unwrap();
        fs::write(orphan.join("session.json.copy"), b"{}").unwrap();
        assert!(is_orphan_partial_dir(&orphan).unwrap());
        fs::write(orphan.join(SESSION_FILE), b"{}").unwrap();
        assert!(!is_orphan_partial_dir(&orphan).unwrap());

        // Oversized optional JSON fails as IO error without renaming to .danificado.
        let huge = root.join("huge.json");
        let f = File::create(&huge).unwrap();
        f.set_len(MAX_OPTIONAL_JSON_BYTES + 1).unwrap();
        drop(f);
        assert!(read_optional_json::<serde_json::Value>(&huge).is_err());
        assert!(huge.exists());
        assert!(!huge.with_extension("danificado").exists());

        // Stale report_diagnostics_revision invalidates derived_ready on read.
        let now = now_ms();
        let id = record(
            &state,
            now - 5_000,
            HistoryVehicle {
                vin: Some(VIN_A.into()),
                profile_id: Some("p1".into()),
                ..Default::default()
            },
        );
        build_derived_artifacts(&state, &id, None, Privacy::Private, true, |_| {}).unwrap();
        let full_id = format!("session:{id}");
        let meta_path = root.join(&id).join(META_FILE);
        let mut meta: HistoryEntry = read_entry_json(&meta_path).unwrap();
        assert!(meta.derived_ready);
        meta.report_diagnostics_revision = None;
        write_json(&meta_path, &meta).unwrap();
        assert!(!entry(&root, &full_id).unwrap().derived_ready);

        fs::remove_dir_all(root).unwrap();
    }
}
