//! The black box ("caixa-preta") on the program side: the shared state the
//! worker feeds, the files of the automatic recordings and their commands.
//!
//! The logic (which minutes to keep, which codes are new) lives in
//! `obd_core::blackbox`; here the clips become JSON files in the
//! [`DIR`] folder of the program's data folder, the same format as a
//! recording saved by hand, so the replay, the charts and the report open
//! them as they are.
//!
//! Only the newest [`KEEP_FILES`] files (and at most [`KEEP_BYTES`]) are
//! kept; the oldest go first. Files the user pinned are kept apart from
//! that count and never deleted by it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use obd_core::blackbox::{BlackBox, Clip};
use obd_core::session::{Event, Session, Summary};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{AppState, CmdError, CmdResult};

/// Folder of the automatic recordings, inside the program's data folder.
pub const DIR: &str = "gravacoes-automaticas";
/// List of pinned files (never deleted by the limit), inside [`DIR`].
const PINNED_FILE: &str = "fixadas.json";
static RETENTION: Mutex<()> = Mutex::new(());
static PENDING_WRITES: Mutex<usize> = Mutex::new(0);
static WRITES_FINISHED: Condvar = Condvar::new();
pub const KEEP_FILES: usize = 30;
pub const KEEP_BYTES: u64 = 200 * 1024 * 1024;

/// Shared between the worker (feeds frames and faults) and the commands.
pub struct BlackBoxState {
    pub data: BlackBox,
    /// Clock of the frames: the worker's start (reset at each connection).
    pub clock: Instant,
    /// On only after the window confirmed a real vehicle profile.
    pub enabled: bool,
    /// Language of the code descriptions saved with a clip.
    pub lang: String,
    /// Where the files go; `None` = nowhere to save (folder missing).
    pub dir: Option<PathBuf>,
    /// Vehicle profile the clips belong to (set by the window with the car
    /// it saves); kept in the file name, and each car keeps its own files.
    pub owner: Option<String>,
}

impl Default for BlackBoxState {
    fn default() -> Self {
        Self {
            data: BlackBox::new(),
            clock: Instant::now(),
            enabled: false,
            lang: "pt-BR".into(),
            dir: None,
            owner: None,
        }
    }
}

impl BlackBoxState {
    /// Milliseconds on the clock of the frames.
    pub fn now_ms(&self) -> u64 {
        self.clock.elapsed().as_millis() as u64
    }

    /// Forgets everything kept (new connection), with a new clock.
    pub fn restart(&mut self, clock: Instant) {
        self.data = BlackBox::new();
        self.clock = clock;
    }
}

/// News for the UI (`blackbox` event).
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BlackBoxNews {
    /// `fault` (collecting the minutes after it), `saved`, `save_failed` or
    /// `demo` (virtual car: nothing was saved).
    pub state: &'static str,
    pub events: Vec<Event>,
    /// True when the faults were also marked in the user's own recording.
    pub in_recording: bool,
    /// File name, once saved.
    pub name: Option<String>,
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Turns a finished clip into a file, off the calling thread, and tells the UI.
pub fn save_clip(
    app: &AppHandle,
    clip: Clip,
    now_ms: u64,
    dir: Option<PathBuf>,
    owner: Option<String>,
) {
    let app = app.clone();
    let mut template = crate::session_template(&app.state::<AppState>());
    template.started_at_unix_ms = unix_ms().saturating_sub(now_ms.saturating_sub(clip.start_ms));
    let events = clip.events.clone();
    let session = clip.into_session(template);
    let ai_dir = app.state::<AppState>().ai_dir.lock().unwrap().clone();
    let consent = crate::ai::consent_generation();
    // Demo mode: the black box notices faults but keeps no file, so the virtual
    // car never fills the 30-file list or pushes out a real car's recordings.
    if crate::history::is_demo_session(&session) {
        let _ = app.emit(
            "blackbox",
            BlackBoxNews {
                state: "demo",
                events,
                in_recording: false,
                name: None,
            },
        );
        return;
    }
    let Some(owner) = owner.filter(|owner| owner_component(owner).is_some()) else {
        return;
    };
    *PENDING_WRITES.lock().unwrap() += 1;
    let pending = PendingWrite;
    let _ = std::thread::Builder::new()
        .name("blackbox-save".into())
        .spawn(move || {
            let _pending = pending;
            let saved = dir
                .ok_or_else(|| std::io::Error::other("no data folder"))
                .and_then(|d| save(&d, &session, Some(&owner)).inspect(|_| prune(&d)));
            let news = match saved {
                Ok(path) => {
                    let _ = crate::ai::copy_automatic(ai_dir, &session, &owner, &path, consent);
                    crate::debug::saved("blackbox", &path);
                    BlackBoxNews {
                        state: "saved",
                        events,
                        in_recording: false,
                        name: path.file_name().map(|n| n.to_string_lossy().into_owned()),
                    }
                }
                Err(_) => BlackBoxNews {
                    state: "save_failed",
                    events,
                    in_recording: false,
                    name: None,
                },
            };
            let _ = app.emit("blackbox", news);
        });
}

struct PendingWrite;

impl Drop for PendingWrite {
    fn drop(&mut self) {
        let mut pending = PENDING_WRITES.lock().unwrap();
        *pending -= 1;
        WRITES_FINISHED.notify_all();
    }
}

/// File name: start time and the first reason (`falha-1764355200000-P0301.json`).
/// Encodes a profile id without collisions or reserved file-name characters.
fn owner_component(owner: &str) -> Option<String> {
    if owner.is_empty() || owner == "standard" {
        return None;
    }
    let mut encoded = String::new();
    for byte in owner.bytes() {
        if byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' {
            encoded.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(encoded, "%{byte:02x}");
        }
        if encoded.len() > 180 {
            return None;
        }
    }
    Some(encoded)
}

/// The profile a file belongs to (`falha-…~<profile>.json`), if any.
pub(crate) fn owner_of(name: &str) -> Option<String> {
    let mut encoded = name
        .strip_suffix(".json")?
        .rsplit_once('~')
        .map(|(_, owner)| owner.as_bytes().iter().copied())?;
    let mut owner = Vec::new();
    while let Some(byte) = encoded.next() {
        if byte == b'%' {
            let pair = [encoded.next()?, encoded.next()?];
            owner.push(u8::from_str_radix(std::str::from_utf8(&pair).ok()?, 16).ok()?);
        } else {
            owner.push(byte);
        }
    }
    String::from_utf8(owner)
        .ok()
        .filter(|id| !id.is_empty() && id != "standard")
}

fn file_name(s: &Session, owner: Option<&str>) -> String {
    let reason = s
        .events
        .first()
        .map(|e| {
            if e.code.is_empty() {
                e.kind.as_str()
            } else {
                e.code.as_str()
            }
        })
        .unwrap_or("auto");
    let reason: String = reason
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    match owner.and_then(owner_component) {
        Some(owner) => format!("falha-{}-{reason}~{owner}.json", s.started_at_unix_ms),
        None => format!("falha-{}-{reason}.json", s.started_at_unix_ms),
    }
}

pub fn save(dir: &Path, s: &Session, owner: Option<&str>) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(file_name(s, owner));
    let json = s.try_to_json().map_err(std::io::Error::other)?;
    // Written beside it first, so a crash never leaves half a file.
    crate::files::write_atomic(&path, json.as_bytes())?;
    Ok(path)
}

/// The pinned names; `None` when the list exists but cannot be read (locked
/// by an antivirus): then nothing may be deleted, it could be pinned. A list
/// whose text is damaged is set aside (`.danificado`) and replaced by one
/// that pins every recording present now, so nothing is lost and the folder
/// can be pruned and edited again from then on.
fn read_pinned(dir: &Path) -> Option<BTreeSet<String>> {
    // Callers hold RETENTION because a read may repair the index.
    let path = dir.join(PINNED_FILE);
    let backup = path.with_extension("danificado");
    match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(names) => Some(names),
            Err(_) => {
                // Keep the damaged index in place until its replacement is ready.
                crate::files::write_atomic(&backup, &bytes).ok()?;
                repair_pinned(dir)
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match backup.try_exists() {
            // Older versions moved the index aside before writing its replacement.
            Ok(true) => repair_pinned(dir),
            Ok(false) => Some(BTreeSet::new()),
            Err(_) => None,
        },
        Err(_) => None,
    }
}

fn repair_pinned(dir: &Path) -> Option<BTreeSet<String>> {
    let mut all = BTreeSet::new();
    for entry in std::fs::read_dir(dir).ok()? {
        if let Some(name) = recording_name(&entry.ok()?) {
            all.insert(name);
        }
    }
    save_pinned(dir, &all).ok()?;
    Some(all)
}

fn save_pinned(dir: &Path, names: &BTreeSet<String>) -> std::io::Result<()> {
    // Written beside it first, so a crash never leaves half a list.
    let json = serde_json::to_string(names).map_err(std::io::Error::other)?;
    crate::files::write_atomic(&dir.join(PINNED_FILE), json.as_bytes())
}

fn recording_name(entry: &std::fs::DirEntry) -> Option<String> {
    let name = entry.file_name().to_string_lossy().into_owned();
    (name.starts_with("falha-") && name.ends_with(".json")).then_some(name)
}

/// The recording files, newest first, with their size.
fn files(dir: &Path) -> Vec<(String, u64)> {
    let mut out: Vec<(String, u64)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| recording_name(&e).map(|name| (name, e.metadata().map_or(0, |m| m.len()))))
        .collect();
    // The name holds the start time: a longer number is a later time.
    out.sort_by(|a, b| {
        let t = |n: &str| {
            n.trim_start_matches("falha-")
                .split('-')
                .next()
                .and_then(|t| t.parse::<u64>().ok())
                .unwrap_or(0)
        };
        t(&b.0).cmp(&t(&a.0)).then(b.0.cmp(&a.0))
    });
    out
}

/// Deletes the oldest files past the limits. Pinned files are never
/// deleted and do not count.
pub fn prune(dir: &Path) {
    let _retention = RETENTION.lock().unwrap_or_else(|e| e.into_inner());
    crate::files::sweep_temp(dir, 0);
    let Some(keep) = read_pinned(dir) else {
        return;
    };
    // Limits per car: one car's faults never push out another car's files.
    let mut used: std::collections::HashMap<String, (usize, u64)> =
        std::collections::HashMap::new();
    for (name, size) in files(dir) {
        if keep.contains(&name) {
            continue;
        }
        let (count, bytes) = used.entry(owner_of(&name).unwrap_or_default()).or_default();
        *count += 1;
        *bytes += size;
        if *count > KEEP_FILES || *bytes > KEEP_BYTES {
            let _ = std::fs::remove_file(dir.join(&name));
        }
    }
}

/// One automatic recording, for the list on the Recordings screen.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoRecording {
    pub name: String,
    pub path: String,
    pub started_at_unix_ms: u64,
    pub duration_s: f64,
    pub events: Vec<Event>,
    pub vin: Option<String>,
    /// Vehicle profile the file belongs to (none in files saved before profiles were kept).
    pub owner: Option<String>,
    pub pinned: bool,
    pub bytes: u64,
}

pub fn list(dir: &Path) -> Vec<AutoRecording> {
    let (keep, entries) = {
        let _retention = RETENTION.lock().unwrap_or_else(|e| e.into_inner());
        (read_pinned(dir).unwrap_or_default(), files(dir))
    };
    entries
        .into_iter()
        .filter_map(|(name, bytes)| read_entry(dir, name, bytes, &keep).ok())
        .collect()
}

fn read_entry(
    dir: &Path,
    name: String,
    bytes: u64,
    keep: &BTreeSet<String>,
) -> CmdResult<AutoRecording> {
    let path = dir.join(&name);
    crate::files::verify_target(&path, false)?;
    // Only the header and frame times are read.
    let json = std::fs::read_to_string(&path).map_err(|e| CmdError::other("file", e))?;
    let s = Summary::from_json(&json).map_err(|e| CmdError::other("file", e))?;
    Ok(AutoRecording {
        pinned: keep.contains(&name),
        path: path.to_string_lossy().into_owned(),
        started_at_unix_ms: s.started_at_unix_ms,
        duration_s: s.duration_s(),
        vin: s.vehicle.vin,
        owner: owner_of(&name),
        events: s.events,
        name,
        bytes,
    })
}

fn list_strict(dir: &Path) -> CmdResult<Vec<AutoRecording>> {
    // A disconnect may have just queued the final clip. Include it when
    // inventorying a car for deletion.
    let pending = PENDING_WRITES.lock().unwrap();
    let _pending = WRITES_FINISHED
        .wait_while(pending, |pending| *pending != 0)
        .unwrap();
    let _retention = RETENTION.lock().unwrap_or_else(|e| e.into_inner());
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(CmdError::other("file", error)),
    };
    let keep = read_pinned(dir)
        .ok_or_else(|| CmdError::other("file", "unreadable pinned recordings index"))?;
    let mut recordings = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| CmdError::other("file", e))?;
        if let Some(name) = recording_name(&entry) {
            let bytes = entry
                .metadata()
                .map_err(|e| CmdError::other("file", e))?
                .len();
            recordings.push(read_entry(dir, name, bytes, &keep)?);
        }
    }
    Ok(recordings)
}

/// A file of the folder, refusing anything that is not one of its recordings.
fn file_in(dir: &Path, name: &str) -> CmdResult<PathBuf> {
    if !files(dir).iter().any(|(n, _)| n == name) {
        return Err(CmdError::other("not_found", name));
    }
    Ok(dir.join(name))
}

fn dir_of(state: &State<'_, AppState>) -> CmdResult<PathBuf> {
    state
        .blackbox
        .lock()
        .unwrap()
        .dir
        .clone()
        .ok_or_else(|| CmdError::other("file", "no data folder"))
}

/// Turns the black box on or off and sets the language of the saved codes.
/// Turning it off saves what was being collected and forgets the rest.
#[tauri::command]
pub fn set_blackbox(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
    lang: String,
    owner: Option<String>,
    connection_id: u64,
    link_revision: u64,
) -> CmdResult<()> {
    let worker = state.worker.lock().unwrap();
    if worker
        .as_ref()
        .is_none_or(|worker| worker.connection_id != connection_id)
        || state
            .link_revision
            .load(std::sync::atomic::Ordering::Relaxed)
            != link_revision
    {
        return Ok(());
    }
    drop(worker);
    let real = state
        .adapter
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|a| !a.transport.starts_with("Demo"));
    let owner = owner.filter(|owner| owner_component(owner).is_some() && real && enabled);
    let enabled = owner.is_some();
    let mut b = state.blackbox.lock().unwrap();
    if state
        .link_revision
        .load(std::sync::atomic::Ordering::Relaxed)
        != link_revision
    {
        return Ok(());
    }
    b.lang = lang;
    if b.enabled && b.owner != owner {
        let now = b.now_ms();
        let dir = b.dir.clone();
        let clip = b.data.finish();
        let clock = b.clock;
        b.restart(clock);
        if !enabled && let Some(clip) = clip {
            save_clip(&app, clip, now, dir, b.owner.clone());
        }
    }
    b.enabled = enabled;
    b.owner = owner;
    Ok(())
}

/// Flushes only the old car's frames and refuses new frames until the next
/// owner is confirmed. Call before replacing its adapter or identity.
pub(crate) fn suspend_vehicle_capture(app: &AppHandle, state: &AppState) {
    suspend_vehicle_capture_scoped(app, state, None);
}

pub(crate) fn suspend_vehicle_capture_scoped(
    app: &AppHandle,
    state: &AppState,
    revision: Option<u64>,
) {
    let mut b = state.blackbox.lock().unwrap();
    if revision.is_some_and(|rev| {
        state
            .link_revision
            .load(std::sync::atomic::Ordering::Relaxed)
            != rev
    }) {
        return;
    }
    let now = b.now_ms();
    let clip = b.data.finish();
    let clock = b.clock;
    b.restart(clock);
    b.enabled = false;
    let owner = b.owner.take();
    if let Some(clip) = clip {
        save_clip(app, clip, now, b.dir.clone(), owner);
    }
}

/// "Save the last 60 seconds": `saved`, `added` if a fault is being recorded,
/// or `demo` when the virtual car's readings cannot be saved.
#[tauri::command]
pub fn blackbox_save_now(app: AppHandle, state: State<'_, AppState>) -> CmdResult<&'static str> {
    let mut b = state.blackbox.lock().unwrap();
    if !b.enabled {
        return Err(CmdError::other("blackbox_off", "black box turned off"));
    }
    if state
        .adapter
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|adapter| adapter.transport.starts_with("Demo"))
    {
        return Ok("demo");
    }
    let now = b.now_ms();
    if b.data.is_capturing() {
        b.data.trigger(now, "manual", "");
        return Ok("added");
    }
    let clip = b
        .data
        .save_now(now)
        .ok_or_else(|| CmdError::other("blackbox_empty", "nothing read yet"))?;
    save_clip(&app, clip, now, b.dir.clone(), b.owner.clone());
    Ok("saved")
}

/// A value left the limits set by the user (alerts used as a trigger).
/// Also marked in the user's recording. False when nothing was kept.
#[tauri::command]
pub fn blackbox_alert(state: State<'_, AppState>, key: String) -> bool {
    let started = {
        let mut b = state.blackbox.lock().unwrap();
        if !b.enabled || state.worker.lock().unwrap().is_none() {
            return false;
        }
        let now = b.now_ms();
        b.data.trigger(now, "alert", &key);
        true
    };
    state.recorder.lock().unwrap().event("alert", &key);
    started
}

#[tauri::command]
pub async fn list_auto_recordings(
    state: State<'_, AppState>,
    strict: Option<bool>,
) -> CmdResult<Vec<AutoRecording>> {
    if state
        .adapter
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|a| a.transport.starts_with("Demo"))
    {
        return Ok(Vec::new());
    }
    let dir = dir_of(&state)?;
    crate::blocking(move || {
        if strict.unwrap_or(false) {
            list_strict(&dir)
        } else {
            Ok(list(&dir))
        }
    })
    .await
}

#[tauri::command]
pub fn pin_auto_recording(state: State<'_, AppState>, name: String, pinned: bool) -> CmdResult<()> {
    let dir = dir_of(&state)?;
    update_pin(&dir, name, pinned)
}

fn update_pin(dir: &Path, name: String, pinned: bool) -> CmdResult<()> {
    let _retention = RETENTION.lock().unwrap_or_else(|e| e.into_inner());
    file_in(dir, &name)?;
    let mut names = read_pinned(dir)
        .ok_or_else(|| CmdError::other("file", "unreadable pinned recordings index"))?;
    if pinned {
        names.insert(name);
    } else {
        names.remove(&name);
    }
    save_pinned(dir, &names).map_err(|e| CmdError::other("file", e))
}

#[tauri::command]
pub fn delete_auto_recording(state: State<'_, AppState>, name: String) -> CmdResult<()> {
    let dir = dir_of(&state)?;
    let _retention = RETENTION.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::remove_file(file_in(&dir, &name)?).map_err(|e| CmdError::other("file", e))?;
    if let Some(mut names) = read_pinned(&dir)
        && names.remove(&name)
    {
        let _ = save_pinned(&dir, &names);
    }
    Ok(())
}

pub(crate) fn owns_recording(dir: &Path, path: &Path) -> bool {
    path.parent() == Some(dir)
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name.starts_with("falha-") && name.ends_with(".json"))
}

/// The folder, created if needed, to show it in the file manager.
#[tauri::command]
pub fn auto_recordings_dir(state: State<'_, AppState>) -> CmdResult<String> {
    let dir = dir_of(&state)?;
    std::fs::create_dir_all(&dir).map_err(|e| CmdError::other("file", e))?;
    Ok(dir.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("obd2-bb-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn session(t: u64, code: &str) -> Session {
        Session {
            started_at_unix_ms: t,
            events: vec![Event {
                t_ms: 1000,
                kind: "dtc_stored".into(),
                code: code.into(),
                performance: None,
            }],
            automatic: true,
            ..Session::default()
        }
    }

    #[test]
    fn saves_lists_and_keeps_the_newest_and_the_pinned() {
        let dir = folder("keep");
        for i in 0..KEEP_FILES as u64 + 5 {
            save(&dir, &session(1_000 + i, "P0301"), None).unwrap();
        }
        // The oldest one is pinned: it survives the limit.
        let oldest = file_name(&session(1_000, "P0301"), None);
        save_pinned(&dir, &BTreeSet::from([oldest.clone()])).unwrap();
        prune(&dir);
        let l = list(&dir);
        assert_eq!(l.len(), KEEP_FILES + 1);
        assert_eq!(l[0].started_at_unix_ms, 1_000 + KEEP_FILES as u64 + 4);
        assert_eq!(l[0].events[0].code, "P0301");
        assert!(l.iter().any(|r| r.name == oldest && r.pinned));
        assert!(!l.iter().any(|r| r.started_at_unix_ms == 1_001));
        // Only files of the folder can be touched.
        assert!(file_in(&dir, "../outro.json").is_err());
        assert!(file_in(&dir, &oldest).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn damaged_pin_list_deletes_nothing_and_is_repaired() {
        let dir = folder("damaged-pins");
        for i in 0..KEEP_FILES as u64 + 3 {
            save(&dir, &session(1_000 + i, "P0301"), None).unwrap();
        }
        // Half-written list (power lost while saving it).
        let damaged = b"[\"falha-10\xFF";
        std::fs::write(dir.join(PINNED_FILE), damaged).unwrap();
        assert!(list(&dir).iter().all(|r| r.pinned));
        prune(&dir);
        assert_eq!(files(&dir).len(), KEEP_FILES + 3);
        // The damaged list is kept aside and a usable one replaces it: the
        // recordings of that moment stay pinned, pinning works again and
        // later recordings follow the normal limit.
        assert_eq!(
            std::fs::read(dir.join("fixadas.danificado")).unwrap(),
            damaged
        );
        let oldest = file_name(&session(1_000, "P0301"), None);
        update_pin(&dir, oldest.clone(), false).unwrap();
        for i in 0..KEEP_FILES as u64 + 3 {
            save(&dir, &session(5_000 + i, "P0301"), None).unwrap();
        }
        prune(&dir);
        // 32 still pinned + the 30 newest of the unpinned ones.
        assert_eq!(files(&dir).len(), KEEP_FILES + 2 + KEEP_FILES);
        assert!(files(&dir).iter().all(|(n, _)| n != &oldest));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn interrupted_pin_repair_protects_every_existing_recording() {
        let dir = folder("interrupted-pin-repair");
        for i in 0..KEEP_FILES as u64 + 1 {
            save(&dir, &session(1_000 + i, "P0301"), None).unwrap();
        }
        std::fs::write(dir.join("fixadas.danificado"), b"[").unwrap();

        prune(&dir);
        let recordings = list(&dir);
        assert_eq!(recordings.len(), KEEP_FILES + 1);
        assert!(recordings.iter().all(|r| r.pinned));
        assert!(dir.join(PINNED_FILE).is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_pin_repair_leaves_the_index_and_recordings_in_place() {
        let dir = folder("failed-pin-repair");
        for i in 0..KEEP_FILES as u64 + 1 {
            save(&dir, &session(1_000 + i, "P0301"), None).unwrap();
        }
        let index = dir.join(PINNED_FILE);
        std::fs::write(&index, b"[").unwrap();
        std::fs::create_dir(dir.join("fixadas.danificado")).unwrap();

        prune(&dir);
        assert_eq!(std::fs::read(index).unwrap(), b"[");
        assert_eq!(files(&dir).len(), KEEP_FILES + 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn each_car_keeps_its_own_files() {
        let dir = folder("owners");
        for i in 0..KEEP_FILES as u64 {
            save(&dir, &session(1_000 + i, "P0301"), Some("onix")).unwrap();
        }
        // Many faults of another car do not push out the Onix's files.
        for i in 0..KEEP_FILES as u64 + 5 {
            save(&dir, &session(9_000 + i, "P0420"), Some("compass")).unwrap();
        }
        prune(&dir);
        let l = list(&dir);
        let of = |owner: &str| {
            l.iter()
                .filter(|r| r.owner.as_deref() == Some(owner))
                .count()
        };
        assert_eq!(of("onix"), KEEP_FILES);
        assert_eq!(of("compass"), KEEP_FILES);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_name_is_safe() {
        let mut s = session(5, "../P0301");
        assert_eq!(file_name(&s, None), "falha-5-P0301.json");
        assert_eq!(
            file_name(&s, Some("../a b")),
            "falha-5-P0301~%2e%2e%2fa%20b.json"
        );
        assert_eq!(owner_of("falha-5-P0301~ab.json").as_deref(), Some("ab"));
        assert_eq!(owner_of("falha-5-P0301.json"), None);
        s.events[0].code.clear();
        s.events[0].kind = "mil".into();
        assert_eq!(file_name(&s, None), "falha-5-mil.json");
    }

    #[test]
    fn restored_profile_ids_round_trip_without_collisions() {
        let session = session(5, "P0301");
        let restored = "copy:2026-12-03T23:15:00.000Z:carro-É";
        let other = "copy-2026-12-03T23-15-00-000Z-carro-É";
        let name = file_name(&session, Some(restored));
        assert!(!name.contains(':'));
        assert_eq!(owner_of(&name).as_deref(), Some(restored));
        assert_ne!(name, file_name(&session, Some(other)));
    }
}
