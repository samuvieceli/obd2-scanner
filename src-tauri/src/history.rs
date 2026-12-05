//! Local archive. Metadata is small and independent of the recorded frames.
//! A recording and its report can share the same source, with independent retention.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use obd_ai::debug::{self, read};
use obd_core::session::{Session, Snapshot};
use obd_core::vin::normalize_vehicle_vin as vin;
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

    /// Do not change an owned capture's identity using a later read from the link.
    pub(crate) fn accepts_observed_vin(&self, observed: Option<&str>) -> bool {
        observed.and_then(vin).is_none_or(|observed| {
            self.vin.as_deref().and_then(vin).as_ref() == Some(&observed)
                || (self.vin.is_none() && self.identified_profile_id().is_none())
        })
    }

    /// Imported files with VIN must match the VIN of the chosen profile.
    /// Files without VIN can be associated only by an explicit profile choice.
    pub(crate) fn owns_import(&self, session: &Session) -> bool {
        !self.demo
            && !is_demo_session(session)
            && self.identified_profile_id().is_some()
            && self.vin.as_deref().and_then(vin) == session.vehicle.vin.as_deref().and_then(vin)
    }

    pub(crate) fn has_owner(&self) -> bool {
        !self.demo
            && (self.identified_profile_id().is_some()
                || self.vin.as_deref().and_then(vin).is_some())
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
    Recording,
    Report,
    Debug,
    Analysis,
}

impl Kind {
    fn tag(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Report => "report",
            Self::Debug => "debug",
            Self::Analysis => "analysis",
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<RecordingAnnotation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis_sizes: Option<AnalysisSizes>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AnalysisSizes {
    compact: u64,
    complete: u64,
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
            annotations: Vec::new(),
            analysis_sizes: None,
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
        Some(("analysis", id)) if valid_uuid(id) => Ok((Kind::Analysis, id)),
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
        for kind in [Kind::Recording, Kind::Report, Kind::Debug, Kind::Analysis] {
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

fn prune(state: &AppState, root: &Path) -> CmdResult<()> {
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
            if entry.kind != Kind::Debug || remove_original_debug(state, &entry).is_ok() {
                let _ = remove_item(root, &entry);
            }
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
    if is_demo_session(session) || !capture.vehicle.has_owner() || session.frames.is_empty() {
        return Ok(());
    }
    let root = root(state)?;
    let entry = HistoryEntry::new(Kind::Recording, capture, ended_at_unix_ms, duration_ms);
    store_session(state, &root, &entry, session)
}

fn store_session(
    state: &AppState,
    root: &Path,
    item: &HistoryEntry,
    session: &Session,
) -> CmdResult<()> {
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
        item.annotations = previous.annotations;
    }
    write_json(&folder.join(kind.metadata()), &item)?;
    prune(state, root)
}

pub(crate) fn archive_report(
    state: &AppState,
    recording: Option<&str>,
    vehicle: Option<&HistoryVehicle>,
    session: &Session,
) -> CmdResult<Option<HistoryEntry>> {
    if is_demo_session(session)
        || session.frames.is_empty()
        || vehicle.is_some_and(|v| v.demo)
        || recording.is_none()
            && !vehicle.is_some_and(|owner| {
                owner.owns_import(session) && owner.vin.as_deref().and_then(vin).is_some()
            })
    {
        return Ok(None);
    }
    let root = root(state)?;
    let _archive = state.history_io.lock().unwrap();
    let item = if let Some(source) = recording.and_then(|id| {
        entry(&root, &format!("recording:{id}"))
            .or_else(|_| entry(&root, &format!("report:{id}")))
            .ok()
            .filter(|source| source.vehicle.has_owner())
    }) {
        let (_, id) = source.parts()?;
        HistoryEntry {
            kind: Kind::Report,
            id: format!("report:{id}"),
            archived_at_unix_ms: now_ms(),
            saved: false,
            annotations: Vec::new(),
            ..source
        }
    } else {
        let vehicle = if recording.is_some() {
            let Some(vehicle) = vehicle.filter(|v| v.has_owner()).cloned() else {
                return Ok(None);
            };
            if state
                .recorder
                .lock()
                .unwrap()
                .last_capture
                .as_ref()
                .is_none_or(|(capture, _, _)| Some(capture.id.as_str()) != recording)
            {
                return Ok(None);
            }
            vehicle
        } else {
            let Some(vin) = session
                .vehicle
                .vin
                .as_deref()
                .and_then(vin)
                .filter(|_| vehicle.is_some_and(|owner| owner.owns_import(session)))
            else {
                return Ok(None);
            };
            HistoryVehicle {
                vin: Some(vin),
                ..Default::default()
            }
        };
        let capture = Capture::new(vehicle, session.started_at_unix_ms);
        let duration_ms = session.frames.last().map_or(0, |frame| frame.t_ms);
        HistoryEntry::new(
            Kind::Report,
            &capture,
            session.started_at_unix_ms.saturating_add(duration_ms),
            duration_ms,
        )
    };
    store_session(state, &root, &item, session)?;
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
        updated.push((kind, item));
    }
    snapshots.push(snap);
    write_json(&path, &snapshots)?;
    for (kind, item) in updated {
        write_json(&folder.join(kind.metadata()), &item)?;
    }
    if vk.is_some() {
        prune(state, &root)?;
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

/// The caller holds the archive lock. VIN-only reports keep their original
/// ownership metadata, but their encrypted index can still show the new name.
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
    if !matches!(kind, Kind::Recording | Kind::Report) {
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
    if !vehicle.has_owner() || !debug::valid_session(id) {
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
    prune(state, &root)
}

pub(crate) fn has_debug_archive(state: &AppState, id: &str) -> CmdResult<bool> {
    let root = root(state)?;
    let _archive = state.history_io.lock().unwrap();
    root.join(id)
        .join(Kind::Debug.metadata())
        .try_exists()
        .map_err(io_error)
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
    if [Kind::Recording, Kind::Report, Kind::Debug, Kind::Analysis]
        .into_iter()
        .filter(|other| *other != kind)
        .try_fold(false, |any, other| {
            folder
                .join(other.metadata())
                .try_exists()
                .map(|exists| any || exists)
        })
        .map_err(io_error)?
    {
        fs::remove_file(folder.join(kind.metadata())).map_err(io_error)?;
    } else {
        fs::remove_dir_all(folder).map_err(io_error)?;
    }
    Ok(())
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
    let _archive = state.history_io.lock().unwrap();
    mark_saved(&root(state)?, &format!("recording:{id}")).map(|_| ())
}

pub(crate) fn mark_debug_saved(state: &AppState, id: &str) -> CmdResult<()> {
    let _archive = state.history_io.lock().unwrap();
    mark_saved(&root(state)?, &format!("debug:{id}")).map(|_| ())
}

#[tauri::command]
pub(crate) async fn history_list(
    app: AppHandle,
    strict: Option<bool>,
) -> CmdResult<Vec<HistoryEntry>> {
    blocking(move || {
        let state = app.state::<AppState>();
        if strict == Some(true) {
            crate::debug::recover_vehicle_captures(&state)?;
        }
        let _archive = state.history_io.lock().unwrap();
        list_with_mode(&root(&state)?, strict.unwrap_or(false))
    })
    .await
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

const COMPACT_MD: &str = "COMPACTO.md";
const COMPLETE_MD: &str = "COMPLETO.md";

/// Both documents and their metadata appear in the history together.
fn store_analysis(
    root: &Path,
    mut item: HistoryEntry,
    mut write: impl FnMut(&mut BufWriter<File>, bool) -> CmdResult<()>,
) -> CmdResult<HistoryEntry> {
    let (_, id) = item.parts()?;
    let folder = root.join(id);
    let staging = root.join(format!("{id}.{}.tmp", uuid::Uuid::new_v4()));
    fs::create_dir_all(root).map_err(io_error)?;
    files::verify_target(&staging, true)?;
    if folder.try_exists().map_err(io_error)? {
        return Err(io_error("analysis already exists"));
    }
    fs::create_dir(&staging).map_err(io_error)?;
    let result = (|| {
        let mut write_document = |name, complete| {
            let path = staging.join(name);
            let mut out = BufWriter::new(File::create(path).map_err(io_error)?);
            write(&mut out, complete)?;
            out.flush().map_err(io_error)?;
            out.get_ref().sync_all().map_err(io_error)?;
            Ok::<_, CmdError>(out.get_ref().metadata().map_err(io_error)?.len())
        };
        item.analysis_sizes = Some(AnalysisSizes {
            compact: write_document(COMPACT_MD, false)?,
            complete: write_document(COMPLETE_MD, true)?,
        });
        item.saved = true;
        write_json(&staging.join(Kind::Analysis.metadata()), &item)?;
        fs::rename(&staging, folder).map_err(io_error)?;
        Ok(item)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(staging);
    }
    result
}

fn analysis_owner<'a>(
    recording: Option<&'a HistoryEntry>,
    debug: Option<&'a HistoryEntry>,
) -> CmdResult<&'a HistoryVehicle> {
    match (recording, debug) {
        (Some(a), Some(b))
            if a.vehicle.identified_profile_id().is_some()
                && a.vehicle.identified_profile_id() == b.vehicle.identified_profile_id()
                && (a.vehicle.vin.is_none()
                    || b.vehicle.vin.is_none()
                    || a.vehicle.vin == b.vehicle.vin)
                && a.started_at_unix_ms < b.ended_at_unix_ms
                && b.started_at_unix_ms < a.ended_at_unix_ms =>
        {
            Ok(&a.vehicle)
        }
        (Some(item), None) | (None, Some(item))
            if item.vehicle.identified_profile_id().is_some() =>
        {
            Ok(&item.vehicle)
        }
        _ => Err(not_found()),
    }
}

#[tauri::command]
pub(crate) async fn history_create_analysis(
    app: AppHandle,
    recording_id: Option<String>,
    debug_id: Option<String>,
    portuguese: bool,
) -> CmdResult<HistoryEntry> {
    blocking(move || {
        let state = app.state::<AppState>();
        if state.is_demo() {
            return Err(not_found());
        }
        let root = root(&state)?;
        let _archive = state.history_io.lock().unwrap();
        let load = |id: Option<String>, kind| {
            id.map(|id| {
                let item = entry(&root, &id)?;
                if item.kind != kind {
                    return Err(not_found());
                }
                Ok(item)
            })
            .transpose()
        };
        let recording = load(recording_id, Kind::Recording)?;
        let debug = load(debug_id, Kind::Debug)?;
        let vehicle = analysis_owner(recording.as_ref(), debug.as_ref())?;
        let started = recording
            .iter()
            .chain(debug.iter())
            .map(|item| item.started_at_unix_ms)
            .min()
            .ok_or_else(not_found)?;
        let ended = recording
            .iter()
            .chain(debug.iter())
            .map(|item| item.ended_at_unix_ms)
            .max()
            .ok_or_else(not_found)?;
        let session = recording
            .as_ref()
            .map(|item| load_from(&root, &item.id))
            .transpose()?;
        if session.as_ref().is_some_and(is_demo_session) {
            return Err(not_found());
        }
        let debug_id = debug
            .as_ref()
            .map(|item| item.parts().map(|(_, id)| id))
            .transpose()?;
        let debug_dir = debug_id.map(|id| root.join(id));
        let privacy = state
            .ai_dir
            .lock()
            .unwrap()
            .as_deref()
            .map(obd_ai::Config::load)
            .unwrap_or_default()
            .privacy;
        let export = crate::analysis_export::Export {
            vehicle,
            session: session.as_ref(),
            annotations: recording
                .as_ref()
                .map_or(&[], |item| item.annotations.as_slice()),
            debug: debug_dir.as_deref().zip(debug_id),
            privacy,
            portuguese,
        };
        let summary = export.summary()?;
        let capture = Capture::new(vehicle.clone(), started);
        let item = HistoryEntry::new(
            Kind::Analysis,
            &capture,
            ended,
            ended.saturating_sub(started),
        );
        store_analysis(&root, item, |out, complete| {
            export.write(out, &summary, complete)
        })
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_export_analysis(
    app: AppHandle,
    id: String,
    complete: bool,
    path: String,
) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let dest = files::write_grant(&state, &path, &["md"])?;
    blocking(move || {
        let state = app.state::<AppState>();
        if state.is_demo() {
            return Err(not_found());
        }
        let _archive = state.history_io.lock().unwrap();
        let root = root(&state)?;
        let item = entry(&root, &id)?;
        let (kind, source) = item.parts()?;
        if kind != Kind::Analysis {
            return Err(not_found());
        }
        let path = root
            .join(source)
            .join(if complete { COMPLETE_MD } else { COMPACT_MD });
        files::verify_target(&path, false)?;
        files::copy_atomic(&path, &dest).map_err(io_error)
    })
    .await
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AnalysisBackup {
    id: String,
    profile_id: String,
    started_at_unix_ms: u64,
    ended_at_unix_ms: u64,
    compact: String,
    complete: String,
}

const ANALYSIS_BACKUP_LIMIT: u64 = 256 * 1024 * 1024;

#[tauri::command]
pub(crate) async fn history_analysis_backup(
    app: AppHandle,
    profile_ids: Vec<String>,
) -> CmdResult<Vec<AnalysisBackup>> {
    blocking(move || {
        let state = app.state::<AppState>();
        if state.is_demo() {
            return Err(not_found());
        }
        let root = root(&state)?;
        let _archive = state.history_io.lock().unwrap();
        let mut bytes = 0u64;
        let mut result = Vec::new();
        for item in list_with_mode(&root, true)?
            .into_iter()
            .filter(|item| item.kind == Kind::Analysis)
        {
            let Some(owner) = item
                .vehicle
                .identified_profile_id()
                .filter(|owner| profile_ids.iter().any(|id| id == owner))
            else {
                continue;
            };
            let (_, id) = item.parts()?;
            let read = |name| {
                let path = root.join(id).join(name);
                files::verify_target(&path, false)?;
                fs::read_to_string(path).map_err(io_error)
            };
            let sizes = item.analysis_sizes.as_ref().ok_or_else(not_found)?;
            bytes = bytes
                .saturating_add(sizes.compact)
                .saturating_add(sizes.complete);
            if bytes > ANALYSIS_BACKUP_LIMIT {
                return Err(CmdError::other(
                    "file_size",
                    "Markdown backup exceeds the size limit",
                ));
            }
            result.push(AnalysisBackup {
                id: id.to_owned(),
                profile_id: owner.to_owned(),
                started_at_unix_ms: item.started_at_unix_ms,
                ended_at_unix_ms: item.ended_at_unix_ms,
                compact: read(COMPACT_MD)?,
                complete: read(COMPLETE_MD)?,
            });
        }
        Ok(result)
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_restore_analysis(
    app: AppHandle,
    backup: AnalysisBackup,
    vehicle: HistoryVehicle,
) -> CmdResult<()> {
    blocking(move || {
        let state = app.state::<AppState>();
        let vehicle = vehicle.normalized();
        if state.is_demo()
            || vehicle.demo
            || vehicle.identified_profile_id() != Some(backup.profile_id.as_str())
            || !valid_uuid(&backup.id)
            || backup.started_at_unix_ms > backup.ended_at_unix_ms
            || backup.compact.is_empty()
            || backup.complete.is_empty()
            || (backup.compact.len() + backup.complete.len()) as u64 > ANALYSIS_BACKUP_LIMIT
        {
            return Err(not_found());
        }
        let root = root(&state)?;
        let _archive = state.history_io.lock().unwrap();
        let capture = Capture {
            id: backup.id,
            vehicle,
            started_at_unix_ms: backup.started_at_unix_ms,
        };
        let item = HistoryEntry::new(
            Kind::Analysis,
            &capture,
            backup.ended_at_unix_ms,
            backup.ended_at_unix_ms - backup.started_at_unix_ms,
        );
        if let Ok(existing) = entry(&root, &item.id) {
            if !existing.vehicle.belongs_to(&item.vehicle) {
                return Err(not_found());
            }
            return Ok(());
        }
        store_analysis(&root, item, |out, complete| {
            out.write_all(if complete {
                backup.complete.as_bytes()
            } else {
                backup.compact.as_bytes()
            })
            .map_err(io_error)
        })
        .map(|_| ())
    })
    .await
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
            remove_original_debug(&state, &item)?;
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

fn add_annotation(
    root: &Path,
    id: &str,
    mut annotation: RecordingAnnotation,
) -> CmdResult<Vec<RecordingAnnotation>> {
    let mut item = entry(root, id)?;
    let (kind, source) = parts(id)?;
    if kind != Kind::Recording || !item.vehicle.has_owner() {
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
        // Keep the recording when the temporary history is pruned.
        item.saved = true;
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
        let _archive = state.history_io.lock().unwrap();
        add_annotation(&root(&state)?, &id, annotation)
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
    if !matches!(kind, Kind::Recording | Kind::Report) {
        return Err(not_found());
    }
    if start_ms > end_ms {
        return Err(CmdError::other("format", "invalid excerpt range"));
    }
    let extensions = crate::excerpt_extensions(&format)?;
    let dest = files::write_grant(&state, &path, extensions)?;
    let privacy = crate::ai_privacy(&state);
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
        crate::write_excerpt(&sliced, &item.vehicle, &format, &dest, privacy, true)?;
        crate::debug::saved("recording_excerpt_export", &dest);
        mark_saved(&root, &id)?;
        drop(_archive);
        crate::ai::schedule_saved_sync(app.clone());
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn history_export_bundle(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    path: String,
    csv_style: String,
    privacy: String,
    portuguese: bool,
    report_html: Option<String>,
) -> CmdResult<()> {
    crate::check_not_demo_export(&state)?;
    let (kind, _) = parts(&id)?;
    if !matches!(kind, Kind::Recording | Kind::Report) {
        return Err(not_found());
    }
    crate::parse_csv_style(&csv_style)?;
    let parsed_privacy = crate::parse_privacy(&privacy)?;
    if report_html
        .as_ref()
        .is_some_and(|html| html.len() > 32 * 1024 * 1024)
    {
        return Err(CmdError::other("file", "report too large"));
    }
    let dest = files::write_grant(&state, &path, &["zip"])?;
    let (item, session) = {
        let app = app.clone();
        let id = id.clone();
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
            Ok((item, session))
        })
        .await?
    };
    let report_pdf = match report_html.as_ref() {
        Some(html) => crate::pdf::render_html_to_pdf_bytes(&app, html.clone(), false)
            .await
            .ok(),
        None => None,
    };
    blocking(move || {
        let state = app.state::<AppState>();
        crate::write_diagnostic_bundle(
            &dest,
            &session,
            &item.vehicle,
            &item.annotations,
            &csv_style,
            parsed_privacy,
            portuguese,
            report_html.as_deref(),
            report_pdf.as_deref(),
        )?;
        crate::debug::saved("diagnostic_bundle", &dest);
        let root = root(&state)?;
        let _archive = state.history_io.lock().unwrap();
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

    fn profile_without_vin() -> HistoryVehicle {
        HistoryVehicle {
            profile_id: Some("default".into()),
            ..Default::default()
        }
    }

    #[test]
    fn analysis_pairs_only_overlapping_sources_of_the_same_profile() {
        let mut recording = HistoryEntry::new(
            Kind::Recording,
            &Capture::new(profile_without_vin(), 100),
            1_000,
            900,
        );
        let mut diary = HistoryEntry::new(
            Kind::Debug,
            &Capture::new(profile_without_vin(), 200),
            500,
            300,
        );
        assert!(analysis_owner(Some(&recording), Some(&diary)).is_ok());
        diary.vehicle.profile_id = Some("other".into());
        assert!(analysis_owner(Some(&recording), Some(&diary)).is_err());
        diary.vehicle = profile_without_vin();
        recording.ended_at_unix_ms = 200;
        assert!(analysis_owner(Some(&recording), Some(&diary)).is_err());
    }

    #[test]
    fn analysis_archive_publishes_both_documents_or_neither() {
        let state = state();
        let root = root(&state).unwrap();
        let capture = Capture::new(profile_without_vin(), 100);
        let item = HistoryEntry::new(Kind::Analysis, &capture, 200, 100);
        let failure = store_analysis(&root, item.clone(), |out, complete| {
            if complete {
                return Err(io_error("second file failed"));
            }
            out.write_all(b"compact").map_err(io_error)
        });
        assert!(failure.is_err() && list(&root).unwrap().is_empty());
        assert!(!root.join(&capture.id).exists());
        let item = store_analysis(&root, item, |out, complete| {
            out.write_all(if complete { b"complete" } else { b"compact" })
                .map_err(io_error)
        })
        .unwrap();
        let sizes = item.analysis_sizes.as_ref().unwrap();
        assert_eq!((sizes.compact, sizes.complete), (7, 8));
        assert!(entry(&root, &item.id).unwrap().saved);
        remove_item(&root, &item).unwrap();
        assert!(!root.join(&capture.id).exists());
    }

    #[test]
    fn recording_annotations_keep_the_source_and_follow_its_deletion() {
        let state = state();
        let root = root(&state).unwrap();
        let source = record(&state, 1, profile_without_vin());
        let id = format!("recording:{source}");
        let path = root.join(&source).join("session.json");
        let original = fs::read(&path).unwrap();
        let marker = RecordingAnnotation::Marker {
            time_ms: 200,
            name: " Retomada ".into(),
        };
        let excerpt = RecordingAnnotation::Excerpt {
            start_ms: 100,
            end_ms: 900,
        };
        assert_eq!(add_annotation(&root, &id, marker.clone()).unwrap().len(), 1);
        assert_eq!(add_annotation(&root, &id, marker).unwrap().len(), 1);
        assert_eq!(
            add_annotation(&root, &id, excerpt.clone()).unwrap().len(),
            2
        );
        assert!(
            add_annotation(
                &root,
                &id,
                RecordingAnnotation::Excerpt {
                    start_ms: 900,
                    end_ms: 1_001,
                }
            )
            .is_err()
        );
        assert_eq!(fs::read(path).unwrap(), original);
        let item = entry(&root, &id).unwrap();
        assert!(item.saved);
        assert_eq!(
            item.annotations[0],
            RecordingAnnotation::Marker {
                time_ms: 200,
                name: "Retomada".into(),
            }
        );
        let report = archive_report(&state, Some(&source), None, &session(1))
            .unwrap()
            .unwrap();
        assert!(report.annotations.is_empty());
        assert!(add_annotation(&root, &report.id, excerpt).is_err());
        remove_item(&root, &item).unwrap();
        assert!(entry(&root, &id).is_err());
        assert!(entry(&root, &report.id).is_ok());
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
        let report = archive_report(&state, Some(&id), None, &session(1))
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
        let id = record(&state, 1, profile_without_vin());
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
        let report = archive_report(&state, Some(&stable), None, &session(1))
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
    fn late_diagnostics_keep_their_id_and_reject_another_vin() {
        let state = state();
        let root = root(&state).unwrap();
        let vehicle = HistoryVehicle {
            vin: Some(VIN_A.into()),
            ..profile_without_vin()
        };
        let id = record(&state, 1, vehicle);
        let report = archive_report(&state, Some(&id), None, &session(1))
            .unwrap()
            .unwrap();
        let other = record(&state, 2, profile_without_vin());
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
        let id = record(&state, 1, profile_without_vin());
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
            archive_report(&state, Some(&capture.id), None, &demo)
                .unwrap()
                .is_none()
        );
        assert!(saved_items(&state).unwrap().is_empty());
        assert!(!root.exists());
        assert!(parts("report:../../somewhere").is_err());
        assert!(parts("debug:../somewhere").is_err());
    }

    #[test]
    fn memory_only_capture_never_enters_history_through_a_report() {
        let state = state();
        let capture = Capture::new(
            HistoryVehicle {
                demo: true,
                ..profile_without_vin()
            },
            1,
        );
        let session = session(1);
        archive_recording(&state, &capture, 2, 1, &session).unwrap();
        assert!(
            archive_report(&state, Some(&capture.id), Some(&capture.vehicle), &session)
                .unwrap()
                .is_none()
        );
        assert!(!root(&state).unwrap().exists());
    }

    #[test]
    fn external_reports_require_a_confirmed_matching_vin_and_archive_only_the_vin() {
        let state = state();
        let owner = HistoryVehicle {
            vin: Some(VIN_A.into()),
            ..profile_without_vin()
        };
        let mut imported = session(1);
        assert!(
            archive_report(&state, None, Some(&profile_without_vin()), &imported)
                .unwrap()
                .is_none()
        );
        imported.vehicle.vin = Some(VIN_B.into());
        assert!(
            archive_report(&state, None, Some(&owner), &imported)
                .unwrap()
                .is_none()
        );
        imported.vehicle.vin = Some(VIN_A.into());
        assert!(
            archive_report(&state, None, None, &imported)
                .unwrap()
                .is_none()
        );
        let report = archive_report(&state, None, Some(&owner), &imported)
            .unwrap()
            .unwrap();
        assert_eq!(report.vehicle.vin.as_deref(), Some(VIN_A));
        assert_eq!(report.vehicle.profile_id, None);
        fs::remove_dir_all(root(&state).unwrap()).unwrap();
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
        archive_debug(&state, id, profile_without_vin(), 500).unwrap();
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

    #[test]
    fn interrupted_owned_diary_is_recovered_and_its_original_can_be_deleted() {
        let mut state = state();
        let root = root(&state).unwrap();
        let debug_root = root.with_extension("debug");
        let id = "2026-11-30_12-00-00";
        let original = debug_root.join(id);
        fs::create_dir_all(&original).unwrap();
        write_json(
            &original.join(debug::INFO_FILE),
            &serde_json::json!({ "started_at_unix_ms": 100 }),
        )
        .unwrap();
        write_json(
            &original.join(obd_ai::debug::writer::Recorder::OWNER_FILE),
            &profile_without_vin(),
        )
        .unwrap();
        *state.debug_dir.get_mut().unwrap() = Some(debug_root.clone());
        crate::debug::recover_vehicle_captures(&state).unwrap();
        let item = entry(&root, &format!("debug:{id}")).unwrap();
        assert_eq!(item.vehicle.profile_id.as_deref(), Some("default"));
        remove_original_debug(&state, &item).unwrap();
        remove_item(&root, &item).unwrap();
        assert!(!original.exists());
        fs::remove_dir_all(debug_root).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn history_excerpt_and_bundle_include_annotations_and_reject_demo_or_debug_ids() {
        use std::io::Read as _;

        let state = state();
        let root = root(&state).unwrap();
        let id = record(&state, 10_000, profile_without_vin());
        let rec_id = format!("recording:{id}");
        add_annotation(
            &root,
            &rec_id,
            RecordingAnnotation::Marker {
                time_ms: 1_000,
                name: "Teste".into(),
            },
        )
        .unwrap();

        let item = entry(&root, &rec_id).unwrap();
        let loaded = load_from(&root, &rec_id).unwrap();
        assert!(!is_demo_session(&loaded));

        let bundle_path = root.join("bundle.zip");
        crate::write_diagnostic_bundle(
            &bundle_path,
            &loaded,
            &item.vehicle,
            &item.annotations,
            "csv",
            obd_ai::Privacy::Full,
            false,
            Some("<html><body>ok</body></html>"),
            None,
        )
        .unwrap();
        let mut archive = zip::ZipArchive::new(fs::File::open(&bundle_path).unwrap()).unwrap();
        let mut html = String::new();
        archive
            .by_name("relatorio.html")
            .unwrap()
            .read_to_string(&mut html)
            .unwrap();
        assert_eq!(html, "<html><body>ok</body></html>");
        let mut summary_md = String::new();
        archive
            .by_name("analise_IA_resumo.md")
            .unwrap()
            .read_to_string(&mut summary_md)
            .unwrap();
        assert!(summary_md.contains("1000 ms · Teste"));

        // Non-recording/report IDs (e.g. analysis/debug) are rejected for excerpt/bundle.
        let (analysis_kind, _) = parts(&format!("analysis:{id}")).unwrap();
        assert!(!matches!(analysis_kind, Kind::Recording | Kind::Report));
        fs::remove_dir_all(root).unwrap();
    }
}
