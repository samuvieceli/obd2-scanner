//! Local archive. Metadata is small and independent of the recorded frames.
//! A recording and its report can share the same source, with independent retention.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use obd_ai::debug::{self, read};
use obd_core::session::{Session, Snapshot};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::{AppState, CmdError, CmdResult, blocking, files};

pub const DIR: &str = "historico";
const RETAIN_RECENT: usize = 3;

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
    // Set by the debug UI when the vehicle at capture was the simulator.
    pub demo: bool,
}

fn vin(value: &str) -> Option<String> {
    let value = value.trim().to_ascii_uppercase();
    obd_core::vin::decode_vin(&value, 2100)
        .valid_format
        .then_some(value)
}

impl HistoryVehicle {
    fn identified_profile_id(&self) -> Option<&str> {
        self.profile_id
            .as_deref()
            .filter(|id| !id.is_empty() && *id != "standard")
    }

    fn normalized(mut self) -> Self {
        self.vin = self.vin.as_deref().and_then(vin);
        if self.identified_profile_id().is_none() {
            self.profile_id = None;
            self.profile_name = None;
        }
        self
    }

    pub(crate) fn observed_vin(&mut self, observed: Option<&str>) {
        if let Some(observed) = observed.and_then(vin) {
            if self.vin.as_deref() != Some(observed.as_str()) {
                self.profile_id = None;
                self.profile_name = None;
            }
            self.vin = Some(observed);
        }
    }

    fn key(&self) -> String {
        if let Some(vin) = self.vin.as_deref().and_then(vin) {
            format!("vin:{vin}")
        } else if let Some(id) = self.identified_profile_id() {
            format!("profile:{id}")
        } else {
            "unidentified".into()
        }
    }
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
    Recording,
    Report,
    Debug,
}

impl Kind {
    fn tag(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Report => "report",
            Self::Debug => "debug",
        }
    }

    fn metadata(self) -> String {
        format!("{}.json", self.tag())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HistoryEntry {
    pub id: String,
    pub kind: Kind,
    pub vehicle: HistoryVehicle,
    pub started_at_unix_ms: u64,
    pub ended_at_unix_ms: u64,
    pub duration_ms: u64,
    pub saved: bool,
    #[serde(default)]
    archived_at_unix_ms: u64,
    #[serde(default)]
    pub revision: u64,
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
            saved: false,
            archived_at_unix_ms: now_ms(),
            revision: 1,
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

fn parts(id: &str) -> CmdResult<(Kind, &str)> {
    match id.split_once(':') {
        Some(("recording", id)) if valid_uuid(id) => Ok((Kind::Recording, id)),
        Some(("report", id)) if valid_uuid(id) => Ok((Kind::Report, id)),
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

/// Optional file beside a recording: a damaged one is set aside (kept for
/// inspection) and treated as absent, so it never blocks the recording itself.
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
    let folders = match fs::read_dir(root) {
        Ok(folders) => folders,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_error(e)),
    };
    let mut entries = Vec::new();
    for folder in folders.filter_map(Result::ok) {
        if !folder.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let source = folder.file_name();
        let Some(source) = source.to_str() else {
            continue;
        };
        for kind in [Kind::Recording, Kind::Report, Kind::Debug] {
            if let Ok(item) = entry(root, &format!("{}:{source}", kind.tag())) {
                entries.push(item);
            }
        }
    }
    let timestamp = |entry: &HistoryEntry| {
        if entry.kind == Kind::Report {
            entry.archived_at_unix_ms
        } else {
            entry.ended_at_unix_ms
        }
    };
    entries.sort_by(|a, b| (timestamp(b), &b.id).cmp(&(timestamp(a), &a.id)));
    Ok(entries)
}

fn prune(root: &Path) -> CmdResult<()> {
    files::sweep_temp(root, 2);
    let mut retained = HashMap::new();
    for entry in list(root)?.into_iter().filter(|entry| !entry.saved) {
        let count = retained
            .entry((entry.vehicle.key(), entry.kind))
            .or_insert(0);
        *count += 1;
        // One entry Windows keeps locked (antivirus, open file) must not
        // stop the others from being pruned; it is tried again next time.
        if *count > RETAIN_RECENT {
            let _ = remove_item(root, &entry);
        }
    }
    Ok(())
}

pub(crate) fn archive_recording(
    state: &AppState,
    capture: &Capture,
    ended_at_unix_ms: u64,
    duration_ms: u64,
    session: &Session,
) -> CmdResult<()> {
    if session.is_demo() || capture.vehicle.demo || session.frames.is_empty() {
        return Ok(());
    }
    let root = root(state)?;
    let entry = HistoryEntry::new(Kind::Recording, capture, ended_at_unix_ms, duration_ms);
    store_session(&root, &entry, session)
}

fn store_session(root: &Path, item: &HistoryEntry, session: &Session) -> CmdResult<()> {
    let (kind, id) = item.parts()?;
    let folder = root.join(id);
    fs::create_dir_all(&folder).map_err(io_error)?;
    let source = folder.join("session.json");
    if !source.exists() {
        write_json(&source, &session.file())?;
        crate::debug::saved("history_recording", &source);
    }
    let mut item = item.clone();
    if let Ok(previous) = entry(root, &item.id) {
        item.saved = previous.saved;
        item.revision = previous.revision;
    }
    write_json(&folder.join(kind.metadata()), &item)?;
    prune(root)
}

pub(crate) fn archive_report(
    state: &AppState,
    recording: Option<&str>,
    session: &Session,
) -> CmdResult<Option<HistoryEntry>> {
    if session.is_demo() || session.frames.is_empty() {
        return Ok(None);
    }
    let root = root(state)?;
    let _archive = state.history_io.lock().unwrap();
    let item = if let Some(source) = recording.and_then(|id| {
        entry(&root, &format!("recording:{id}"))
            .or_else(|_| entry(&root, &format!("report:{id}")))
            .ok()
    }) {
        let (_, id) = source.parts()?;
        HistoryEntry {
            kind: Kind::Report,
            id: format!("report:{id}"),
            archived_at_unix_ms: now_ms(),
            saved: false,
            ..source
        }
    } else {
        let mut vehicle = HistoryVehicle::default();
        vehicle.observed_vin(session.vehicle.vin.as_deref());
        let capture = Capture::new(vehicle, session.started_at_unix_ms);
        let duration_ms = session.frames.last().map_or(0, |frame| frame.t_ms);
        HistoryEntry::new(
            Kind::Report,
            &capture,
            session.started_at_unix_ms.saturating_add(duration_ms),
            duration_ms,
        )
    };
    store_session(&root, &item, session)?;
    Ok(Some(entry(&root, &item.id).unwrap_or(item)))
}

/// Store diagnostics received after the recording closed without rewriting all its frames.
pub(crate) fn append_diagnostics(
    state: &AppState,
    id: &str,
    mut snap: Snapshot,
    attached: bool,
) -> CmdResult<bool> {
    if !valid_uuid(id) {
        return Ok(false);
    }
    let root = root(state)?;
    let folder = root.join(id);
    if !folder.join("session.json").is_file() {
        return Ok(false);
    }
    let path = folder.join("diagnostics.json");
    let mut snapshots: Vec<Snapshot> = read_optional_json(&path)?.unwrap_or_default();
    let vk = crate::recorder::snapshot_vin(&snap).map(str::to_owned);
    let mut updated = Vec::new();
    for kind in [Kind::Recording, Kind::Report] {
        let Ok(mut item) = entry(&root, &format!("{}:{id}", kind.tag())) else {
            continue;
        };
        if !attached {
            snap.t_ms = item.duration_ms;
        }
        if let Some(vin) = &vk {
            item.vehicle.observed_vin(Some(vin));
        }
        item.revision = item.revision.saturating_add(1);
        updated.push((kind, item));
    }
    snapshots.push(snap);
    write_json(&path, &snapshots)?;
    for (kind, item) in updated {
        write_json(&folder.join(kind.metadata()), &item)?;
    }
    if vk.is_some() {
        prune(&root)?;
    }
    Ok(true)
}

pub(crate) fn saved_items(state: &AppState) -> CmdResult<Vec<HistoryEntry>> {
    let _archive = state.history_io.lock().unwrap();
    Ok(list(&root(state)?)?
        .into_iter()
        .filter(|entry| entry.saved)
        .collect())
}

pub(crate) fn load_recording(state: &AppState, id: &str) -> CmdResult<Session> {
    let _archive = state.history_io.lock().unwrap();
    load_from(&root(state)?, id)
}

pub(crate) fn saved_debug_source(state: &AppState, id: &str) -> CmdResult<(PathBuf, String)> {
    let _archive = state.history_io.lock().unwrap();
    let root = root(state)?;
    let item = entry(&root, id)?;
    let (kind, source) = item.parts()?;
    if !item.saved || kind != Kind::Debug {
        return Err(not_found());
    }
    Ok((root.join(source), source.to_owned()))
}

fn load_from(root: &Path, id: &str) -> CmdResult<Session> {
    let entry = entry(root, id)?;
    let (kind, source) = entry.parts()?;
    if kind == Kind::Debug {
        return Err(not_found());
    }
    let folder = root.join(source);
    let mut session = crate::read_session(&folder.join("session.json"))?;
    let path = folder.join("diagnostics.json");
    if let Some(snapshots) = read_optional_json::<Vec<Snapshot>>(&path)? {
        session.diagnostics.extend(snapshots);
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
    if vehicle.demo || !debug::valid_session(id) {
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
        fs::copy(&file, target).map_err(io_error)?;
    }
    let mut item = item;
    item.saved = entry(&root, &item.id).is_ok_and(|e| e.saved);
    write_json(&group.join(Kind::Debug.metadata()), &item)?;
    prune(&root)
}

fn mark_saved(root: &Path, id: &str) -> CmdResult<HistoryEntry> {
    let mut item = entry(root, id)?;
    if !item.saved {
        let (kind, source) = item.parts()?;
        let path = root.join(source).join(kind.metadata());
        item.saved = true;
        write_json(&path, &item)?;
    }
    Ok(item)
}

fn remove_item(root: &Path, item: &HistoryEntry) -> CmdResult<()> {
    let (kind, id) = item.parts()?;
    let folder = root.join(id);
    fs::remove_file(folder.join(kind.metadata())).map_err(io_error)?;
    if !folder.join(Kind::Recording.metadata()).exists()
        && !folder.join(Kind::Report.metadata()).exists()
        && !folder.join(Kind::Debug.metadata()).exists()
    {
        fs::remove_dir_all(folder).map_err(io_error)?;
    }
    Ok(())
}

pub(crate) fn keep_exported_recording(state: &AppState, id: &str) -> CmdResult<()> {
    let _archive = state.history_io.lock().unwrap();
    mark_saved(&root(state)?, &format!("recording:{id}")).map(|_| ())
}

pub(crate) fn mark_debug_saved(state: &AppState, id: &str) -> CmdResult<()> {
    let _archive = state.history_io.lock().unwrap();
    mark_saved(&root(state)?, &format!("debug:{id}")).map(|_| ())
}

#[tauri::command]
pub(crate) async fn history_list(state: State<'_, AppState>) -> CmdResult<Vec<HistoryEntry>> {
    let root = root(&state)?;
    blocking(move || list(&root)).await
}

/// A file inside the folder of a history item, for "show in folder": the
/// file manager opens the folder with that file selected. The folder
/// has a code as its name and sits in a hidden system folder, so people
/// could not find it by hand.
#[tauri::command]
pub(crate) async fn history_reveal_path(
    state: State<'_, AppState>,
    id: String,
) -> CmdResult<String> {
    let root = root(&state)?;
    blocking(move || reveal_path(&root, &id)).await
}

fn reveal_path(root: &Path, id: &str) -> CmdResult<String> {
    let item = entry(root, id)?;
    let (kind, source) = item.parts()?;
    Ok(root
        .join(source)
        .join(kind.metadata())
        .display()
        .to_string())
}

#[tauri::command]
pub(crate) async fn history_delete(app: AppHandle, id: String) -> CmdResult<()> {
    blocking(move || {
        let state = app.state::<AppState>();
        crate::ai::with_saved_removal(&state, |revoke| {
            let _archive = state.history_io.lock().unwrap();
            let root = root(&state)?;
            let item = entry(&root, &id)?;
            if item.saved {
                revoke(&id)?;
            }
            remove_item(&root, &item)
        })
    })
    .await
}

pub(crate) fn remove_debug_archives(
    state: &AppState,
    only: Option<&str>,
    keep: Option<&str>,
    revoke: &dyn Fn(&str) -> CmdResult<()>,
) -> CmdResult<()> {
    let _archive = state.history_io.lock().unwrap();
    let root = root(state)?;
    for item in list(&root)? {
        let (kind, id) = item.parts()?;
        if kind == Kind::Debug && only.is_none_or(|wanted| wanted == id) && Some(id) != keep {
            if item.saved {
                revoke(&item.id)?;
            }
            remove_item(&root, &item)?;
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn history_save(app: AppHandle, id: String) -> CmdResult<HistoryEntry> {
    blocking(move || {
        let state = app.state::<AppState>();
        let item = {
            let _archive = state.history_io.lock().unwrap();
            mark_saved(&root(&state)?, &id)?
        };
        crate::ai::schedule_saved_sync(app.clone());
        Ok(item)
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
) -> CmdResult<obd_core::report::RecordingReport> {
    blocking(move || {
        let state = app.state::<AppState>();
        let session = load_recording(&state, &id)?;
        Ok(obd_core::report::RecordingReport::from_session(&session))
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_export(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    path: String,
    format: String,
) -> CmdResult<()> {
    let (kind, _) = parts(&id)?;
    let extensions: &[&str] = match (kind, format.as_str()) {
        (Kind::Recording, "json") => &["json"],
        (Kind::Recording, "csv" | "csv_br") => &["csv"],
        (Kind::Debug, "zip") => &["zip"],
        _ => return Err(CmdError::other("format", "unknown export format")),
    };
    let path = files::write_grant(&state, &path, extensions)?;
    blocking(move || {
        let state = app.state::<AppState>();
        let root = root(&state)?;
        let _archive = state.history_io.lock().unwrap();
        let item = entry(&root, &id)?;
        let (_, source) = item.parts()?;
        if kind == Kind::Debug {
            let privacy = state
                .ai_dir
                .lock()
                .unwrap()
                .as_deref()
                .map(obd_ai::Config::load)
                .unwrap_or_default()
                .privacy;
            debug::export::export_zip(&root.join(source), &[source.to_owned()], privacy, &path)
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
        mark_saved(&root, &id)?;
        drop(_archive);
        crate::ai::schedule_saved_sync(app.clone());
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
        archive_recording(state, &capture, start + 1_000, 1_000, &session(start)).unwrap();
        capture.id
    }

    #[test]
    fn recording_and_report_keep_the_first_profile_under_its_vin() {
        let state = state();
        let root = root(&state).unwrap();
        let id = record(
            &state,
            1,
            HistoryVehicle {
                vin: Some(VIN_A.into()),
                profile_id: Some("default".into()),
                profile_name: Some("Meu Onix".into()),
                ..Default::default()
            },
        );
        let report = archive_report(&state, Some(&id), &session(1))
            .unwrap()
            .unwrap();
        for item in [entry(&root, &format!("recording:{id}")).unwrap(), report] {
            assert_eq!(item.vehicle.profile_id.as_deref(), Some("default"));
            assert_eq!(item.vehicle.profile_name.as_deref(), Some("Meu Onix"));
            assert_eq!(item.vehicle.key(), format!("vin:{VIN_A}"));
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reveal_path_points_into_the_item_folder_and_refuses_unknown_ids() {
        let state = state();
        let root = root(&state).unwrap();
        let id = record(&state, 1, HistoryVehicle::default());
        let path = reveal_path(&root, &format!("recording:{id}")).unwrap();
        let path = Path::new(&path);
        assert!(path.is_file());
        assert_eq!(path.parent().unwrap(), root.join(&id));
        // A made-up id, or one that tries to leave the folder, is refused.
        let missing = uuid::Uuid::new_v4();
        assert!(reveal_path(&root, &format!("recording:{missing}")).is_err());
        assert!(reveal_path(&root, "recording:../../x").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn groups_by_profile_without_vin_except_for_standard() {
        let mut vehicle = HistoryVehicle {
            profile_id: Some("default".into()),
            profile_name: Some("Meu Onix".into()),
            ..Default::default()
        }
        .normalized();
        assert_eq!(vehicle.key(), "profile:default");
        vehicle.profile_id = Some("standard".into());
        assert_eq!(vehicle.key(), "unidentified");
        let mut vehicle = vehicle.normalized();
        assert!(vehicle.profile_id.is_none());
        assert!(vehicle.profile_name.is_none());
        vehicle.observed_vin(Some(VIN_B));
        assert_eq!(vehicle.key(), format!("vin:{VIN_B}"));
    }

    #[test]
    fn retention_is_per_kind_and_vehicle_and_spares_explicit_saves() {
        let state = state();
        let root = root(&state).unwrap();
        let a = HistoryVehicle {
            vin: Some(VIN_A.into()),
            ..Default::default()
        };
        let b = HistoryVehicle {
            vin: Some(VIN_B.into()),
            ..Default::default()
        };
        let stable = record(&state, 1, a.clone());
        let saved_id = format!("recording:{stable}");
        mark_saved(&root, &saved_id).unwrap();
        let report = archive_report(&state, Some(&stable), &session(1))
            .unwrap()
            .unwrap();
        for i in 2..=6 {
            record(&state, i, a.clone());
            record(&state, i, b.clone());
        }
        let entries = list(&root).unwrap();
        assert_eq!(
            entries
                .iter()
                .filter(|item| item.kind == Kind::Recording
                    && item.vehicle.vin.as_deref() == Some(VIN_A))
                .count(),
            4
        );
        assert_eq!(
            entries
                .iter()
                .filter(|item| item.kind == Kind::Recording
                    && item.vehicle.vin.as_deref() == Some(VIN_B))
                .count(),
            3
        );
        assert_eq!(
            saved_items(&state)
                .unwrap()
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            vec![saved_id.as_str()]
        );
        remove_item(&root, &entry(&root, &saved_id).unwrap()).unwrap();
        assert_eq!(load_recording(&state, &report.id).unwrap().frames.len(), 1);
        remove_item(&root, &entry(&root, &report.id).unwrap()).unwrap();
        assert!(!root.join(stable).exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn late_diagnostics_keep_their_id_and_move_to_the_observed_vin() {
        let state = state();
        let root = root(&state).unwrap();
        let id = record(&state, 1, HistoryVehicle::default());
        let report = archive_report(&state, Some(&id), &session(1))
            .unwrap()
            .unwrap();
        let other = record(&state, 2, HistoryVehicle::default());
        let snap = Snapshot {
            vehicle: Some(serde_json::json!({ "identity": { "vin": VIN_A } })),
            dtcs: Some(serde_json::json!({ "stored": [] })),
            ..Default::default()
        };
        assert!(append_diagnostics(&state, &id, snap, false).unwrap());
        for entry_id in [format!("recording:{id}"), report.id] {
            let recovered = load_recording(&state, &entry_id).unwrap();
            assert_eq!(recovered.vehicle.vin.as_deref(), Some(VIN_A));
            assert_eq!(recovered.diagnostics.len(), 1);
            assert_eq!(recovered.diagnostics[0].t_ms, 1_000);
            assert_eq!(entry(&root, &entry_id).unwrap().revision, 2);
        }
        assert!(
            load_recording(&state, &format!("recording:{other}"))
                .unwrap()
                .diagnostics
                .is_empty()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_damaged_diagnostics_file_does_not_block_the_recording() {
        let state = state();
        let root = root(&state).unwrap();
        let id = record(&state, 1, HistoryVehicle::default());
        let file = root.join(&id).join("diagnostics.json");
        fs::write(&file, "[{\"t_ms\": 1").unwrap();
        let opened = load_recording(&state, &format!("recording:{id}")).unwrap();
        assert!(opened.diagnostics.is_empty());
        assert!(!file.exists() && file.with_extension("danificado").exists());
        // New diagnostics can be stored again after the damaged file was set aside.
        fs::write(&file, "not json").unwrap();
        let snap = Snapshot::default();
        assert!(append_diagnostics(&state, &id, snap, false).unwrap());
        let reopened = load_recording(&state, &format!("recording:{id}")).unwrap();
        assert_eq!(reopened.diagnostics.len(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn demo_cannot_enter_history_and_ids_keep_paths_inside_the_archive() {
        let state = state();
        let root = root(&state).unwrap();
        let mut demo = session(1);
        demo.adapter = "ELM327 (Demo (clone))".into();
        let capture = Capture::new(HistoryVehicle::default(), 1);
        archive_recording(&state, &capture, 2, 1, &demo).unwrap();
        assert!(
            archive_report(&state, Some(&capture.id), &demo)
                .unwrap()
                .is_none()
        );
        assert!(saved_items(&state).unwrap().is_empty());
        assert!(!root.exists());
        assert!(parts("report:../../somewhere").is_err());
        assert!(parts("debug:../somewhere").is_err());
    }

    #[test]
    fn debug_survives_original_retention_and_can_be_saved_for_sharing() {
        let mut state = state();
        let root = root(&state).unwrap();
        let debug_root = root.with_extension("debug");
        let id = "2026-11-30_12-00-00";
        fs::create_dir_all(debug_root.join(id)).unwrap();
        write_json(
            &debug_root.join(id).join(debug::INFO_FILE),
            &serde_json::json!({ "started_at_unix_ms": 100 }),
        )
        .unwrap();
        fs::write(debug_root.join(id).join("eventos-001.jsonl"), "").unwrap();
        *state.debug_dir.get_mut().unwrap() = Some(debug_root.clone());
        archive_debug(&state, id, HistoryVehicle::default(), 500).unwrap();
        fs::remove_dir_all(debug_root).unwrap();
        let item = entry(&root, &format!("debug:{id}")).unwrap();
        assert_eq!(item.duration_ms, 400);
        assert!(saved_debug_source(&state, &item.id).is_err());
        mark_debug_saved(&state, id).unwrap();
        let (source, session) = saved_debug_source(&state, &item.id).unwrap();
        assert_eq!(
            read::info(&source, &session).unwrap()["started_at_unix_ms"],
            100
        );
        fs::remove_dir_all(root).unwrap();
    }
}
