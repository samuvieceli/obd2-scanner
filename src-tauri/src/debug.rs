//! Debug mode, on the program side (see `obd_ai::debug` for the diary).
//!
//! When the user turns it on, the program notes in the diary [`DIARY`]:
//! the conversation with the adapter (from the ELM327 logger), opening the
//! adapter and the state of the link (`worker.rs`), the speed of the
//! readings, crashes (panic hook), and what the screens send through
//! [`debug_events`] (screens, buttons, errors). Nothing extra is asked of
//! the car or the adapter.
//!
//! It stays on across restarts (to catch problems at start-up) and turns
//! itself off after `obd_ai::debug::AUTO_OFF_DAYS` days.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use obd_ai::Privacy;
use obd_ai::debug::collector::{
    CapturedEvent, PreConnectRing, SessionDebugCollector, is_elm_anomaly,
};
use obd_ai::debug::read::{self, SessionEntry};
use obd_ai::debug::writer::{Recorder, Status};
use obd_ai::debug::{self, Cat, DebugConfig, Dir};
use obd_core::elm327::LogDirection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::history::{self, HistoryEntry, HistoryVehicle, now_ms};
use crate::{AppState, CmdError, CmdResult, PortableData, blocking};

/// The diary of this run of the program.
pub static DIARY: Recorder = Recorder::new();
static CAPTURE: Mutex<Option<HistoryVehicle>> = Mutex::new(None);
// Serialize configuration and the lifetime of the writer. The monitor waits
// for either the current deadline or a change to the setting.
static DEADLINE: Mutex<Option<u64>> = Mutex::new(None);
pub(crate) fn try_diary_lifecycle() -> CmdResult<std::sync::MutexGuard<'static, Option<u64>>> {
    DEADLINE
        .try_lock()
        .map_err(|_| CmdError::other("debug_in_use", "diary busy"))
}

static DEADLINE_CHANGED: Condvar = Condvar::new();

/// Serialize profile deletion with start, stop, rename and crash recovery.
/// Never carry the capture or writer mutex into history I/O.
pub(crate) fn with_stable_diary<T>(
    vehicle: &HistoryVehicle,
    action: impl FnOnce(Option<&str>) -> CmdResult<T>,
) -> CmdResult<T> {
    let _lifecycle = crate::lock_or_err(&DEADLINE, "DEADLINE")?;
    if crate::lock_or_err(&CAPTURE, "capture")?
        .as_ref()
        .is_some_and(|owner| owner.belongs_to(vehicle))
    {
        return Err(CmdError::other("debug_in_use", "profile diary active"));
    }
    let active = DIARY.status().session;
    action(active.as_deref())
}

/// Closes the previous vehicle's diary before the link can take new readings.
pub(crate) fn suspend_vehicle_capture(state: &AppState) {
    suspend_vehicle_capture_scoped(state, None);
}

pub(crate) fn suspend_vehicle_capture_scoped(state: &AppState, revision: Option<u64>) {
    let _deadline = crate::lock_for_teardown(&DEADLINE);
    if revision.is_none_or(|revision| state.link_revision.load(Ordering::Acquire) == revision) {
        cancel_attempt();
        let _ = stop_session(state, now_ms());
    }
}

fn debug_vehicle(
    app: &AppHandle,
    state: &AppState,
    end: Option<u64>,
    vehicle: HistoryVehicle,
) -> CmdResult<()> {
    let vehicle = vehicle.normalized();
    let connected = crate::lock_or_err(&state.worker, "state.worker")?.is_some();
    let real_car = connected
        && crate::lock_or_err(&state.adapter, "adapter")?
            .as_ref()
            .is_some_and(|adapter| !adapter.transport.starts_with("Demo"));
    let owner = real_car && !vehicle.demo && vehicle.identified_profile_id().is_some();
    if !owner {
        return stop_session(state, now_ms());
    }
    let Some(end) = end.filter(|end| *end > now_ms()) else {
        return Ok(());
    };
    {
        let mut capture = crate::lock_or_err(&CAPTURE, "CAPTURE")?;
        if DIARY.is_on()
            && capture
                .as_ref()
                .is_some_and(|old| old.profile_id == vehicle.profile_id && old.vin == vehicle.vin)
        {
            if let Some(old) = capture.as_mut() {
                let mut merged = old.clone();
                if vehicle.profile_name.is_some() && merged.rename_if_owned(&vehicle) {
                    DIARY.add_names(
                        merged
                            .previous_profile_names
                            .iter()
                            .chain(&merged.profile_name)
                            .cloned()
                            .collect(),
                    );
                    if let Some(session) = DIARY.status().session {
                        let path = folder(state)?.join(session).join(Recorder::OWNER_FILE);
                        let content = serde_json::to_vec(&merged)
                            .map_err(|e| CmdError::other("debug_folder", e))?;
                        crate::files::write_atomic(&path, &content)
                            .map_err(|e| CmdError::other("debug_folder", e))?;
                    }
                    *old = merged;
                }
            }
            return Ok(());
        }
    }
    stop_session(state, now_ms())?;
    let root = folder(state)?;
    let mut capture = crate::lock_or_err(&CAPTURE, "CAPTURE")?;
    let owner =
        serde_json::to_vec(&vehicle).map_err(|error| CmdError::other("debug_folder", error))?;
    let mut secrets: Vec<String> = ["USERNAME", "USER"]
        .iter()
        .filter_map(|var| std::env::var(var).ok())
        .collect();
    if let Some(name) = &vehicle.profile_name {
        secrets.push(name.clone());
    }
    secrets.extend(vehicle.previous_profile_names.iter().cloned());
    let secret_refs: Vec<&str> = secrets.iter().map(String::as_str).collect();
    let privacy = state.privacy();
    DIARY
        .start_owned_until_with_secrets(
            &root,
            privacy,
            session_info(app, privacy),
            end,
            &owner,
            &secret_refs,
            vehicle.vin.as_deref(),
            state.history_dir.get().map(|path| path.as_path()),
        )
        .map_err(io_error)?;
    *capture = Some(vehicle);
    note_existing_connection(state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn debug_history_vehicle(
    app: AppHandle,
    vehicle: HistoryVehicle,
    connection_id: u64,
    link_revision: u64,
) -> CmdResult<()> {
    blocking(move || {
        let deadline = crate::lock_or_err(&DEADLINE, "DEADLINE")?;
        let state = app.state::<AppState>();
        if !current_link(&state, connection_id, link_revision) {
            return Ok(());
        }
        authorize_attempt(connection_id, link_revision, &vehicle);
        debug_vehicle(&app, &state, *deadline, vehicle)
    })
    .await
}

fn current_link(state: &AppState, connection_id: u64, link_revision: u64) -> bool {
    let Ok(worker) = state.worker.lock() else {
        return false;
    };
    state.link_revision.load(Ordering::Acquire) == link_revision
        && worker
            .as_ref()
            .is_some_and(|worker| worker.connection_id == connection_id)
}

/// Debug mode was found past its time and turned off: the
/// settings screen tells the user once.
static AUTO_TURNED_OFF: AtomicBool = AtomicBool::new(false);

/// True only while the worker is executing a routine live-polling `read_group`.
static IN_LIVE_POLL: AtomicBool = AtomicBool::new(false);

pub(crate) struct LivePollGuard(());

impl Drop for LivePollGuard {
    fn drop(&mut self) {
        IN_LIVE_POLL.store(false, Ordering::Relaxed);
    }
}

pub(crate) fn live_poll_guard() -> LivePollGuard {
    IN_LIVE_POLL.store(true, Ordering::Relaxed);
    LivePollGuard(())
}

struct SessionDebugHub {
    demo: bool,
    scope: Option<(u64, u64)>,
    owner: Option<String>,
    recording_owner: Option<String>,
    ring: PreConnectRing,
    active: Option<(String, SessionDebugCollector)>,
}

impl SessionDebugHub {
    const fn new() -> Self {
        Self {
            demo: false,
            scope: None,
            owner: None,
            recording_owner: None,
            ring: PreConnectRing::new(),
            active: None,
        }
    }

    fn suspend(&mut self) {
        self.ring.clear();
        self.scope = None;
        self.owner = None;
    }

    fn open(&mut self, connection_id: u64, revision: u64) {
        self.suspend();
        self.scope = Some((connection_id, revision));
    }

    fn authorize(&mut self, scope: (u64, u64), owner: Option<&str>) {
        if self.demo
            || owner.is_none()
            || self.scope != Some(scope)
            || self.owner.as_deref().is_some_and(|old| Some(old) != owner)
        {
            self.suspend();
        }
        if !self.demo && owner.is_some() {
            self.scope = Some(scope);
            self.owner = owner.map(str::to_owned);
        }
    }

    fn accepts(&self, (id, revision): (u64, u64)) -> bool {
        // Before publishing the worker, discovery runs one revision earlier.
        !self.demo
            && self.scope.is_some_and(|(expected, rev)| {
                id == expected
                    && (revision == rev
                        || (self.owner.is_none() && revision.checked_add(1) == Some(rev)))
            })
            && (self.active.is_none() || self.recording_owner == self.owner)
    }

    fn begin_recording(&mut self, id: &str, started_at_unix_ms: u64) -> bool {
        if self.demo {
            return false;
        }
        if self.active.as_ref().is_some_and(|(cur, _)| cur == id) {
            return false;
        }
        self.recording_owner.clone_from(&self.owner);
        let col = SessionDebugCollector::start(started_at_unix_ms, &mut self.ring);
        self.active = Some((id.to_owned(), col));
        true
    }

    fn finish_recording(&mut self, id: &str) -> Option<Arc<SessionDebugCollector>> {
        if self.demo {
            self.active = None;
            return None;
        }
        if self.active.as_ref().is_some_and(|(cur, _)| cur == id) {
            self.recording_owner = None;
            let (_, col) = self.active.take().unwrap();
            return Some(Arc::new(col));
        }
        None
    }
}

static SESSION_DEBUG: Mutex<SessionDebugHub> = Mutex::new(SessionDebugHub::new());
static DEMO_CAPTURE: AtomicBool = AtomicBool::new(false);

pub(crate) fn open_attempt(connection_id: u64, revision: u64) {
    if let Ok(mut hub) = SESSION_DEBUG.lock() {
        hub.open(connection_id, revision);
    }
}

pub(crate) fn cancel_attempt() {
    crate::lock_for_teardown(&SESSION_DEBUG).suspend();
}

pub(crate) fn authorize_attempt(connection_id: u64, revision: u64, vehicle: &HistoryVehicle) {
    let owner = if vehicle.demo {
        None
    } else {
        vehicle.identified_profile_id()
    };
    let Ok(mut hub) = SESSION_DEBUG.lock() else {
        return;
    };
    hub.authorize((connection_id, revision), owner);
}

pub(crate) fn set_demo_capture(demo: bool) {
    DEMO_CAPTURE.store(demo, Ordering::Release);
    if let Ok(mut hub) = SESSION_DEBUG.lock() {
        hub.demo = demo;
        if demo {
            hub.suspend();
            hub.active = None;
        }
    }
}

#[cfg(test)]
pub(crate) static DEMO_CAPTURE_TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(crate) fn demo_capture_active() -> bool {
    DEMO_CAPTURE.load(Ordering::Acquire)
}

pub(crate) fn begin_recording(id: &str, started_at_unix_ms: u64, owner: Option<&str>) {
    if let Ok(mut hub) = SESSION_DEBUG.lock() {
        if owner.is_none() || hub.owner.as_deref() != owner {
            hub.ring.clear();
        }
        if hub.begin_recording(id, started_at_unix_ms) {
            hub.recording_owner = owner.map(str::to_owned);
        }
    }
}

pub(crate) fn finish_recording(id: &str) -> Option<Arc<SessionDebugCollector>> {
    let mut hub = SESSION_DEBUG.lock().ok()?;
    hub.finish_recording(id)
}

pub(crate) fn collector_active() -> bool {
    SESSION_DEBUG
        .lock()
        .ok()
        .is_some_and(|hub| !hub.demo && hub.active.is_some())
}

fn record_ram(
    scope: Option<(u64, u64)>,
    cat: Cat,
    dir: Option<Dir>,
    text: &str,
    data: Option<Value>,
    bypass_live_check: bool,
) {
    let Ok(mut hub) = SESSION_DEBUG.lock() else {
        return;
    };
    let Some(origin) = scope.or(hub.scope) else {
        return;
    };
    if !hub.accepts(origin) {
        return;
    }
    if hub.owner.is_some() {
        DIARY.record(cat, dir, text, data.clone());
    }
    let live = IN_LIVE_POLL.load(Ordering::Relaxed);
    if let Some((_, col)) = hub.active.as_mut() {
        if !live || bypass_live_check {
            col.push(CapturedEvent::new(now_ms(), cat, dir, None, text, data));
        }
    } else if matches!(cat, Cat::Link | Cat::Error)
        || (cat == Cat::Elm && (!live || bypass_live_check))
    {
        hub.ring
            .push(CapturedEvent::new(now_ms(), cat, dir, None, text, data));
    }
}

/// A line of the conversation with the adapter.
pub fn elm(connection_id: u64, revision: u64, dir: LogDirection, text: &str) {
    if DEMO_CAPTURE.load(Ordering::Relaxed) {
        return;
    }
    let dir = match dir {
        LogDirection::Tx => Dir::Tx,
        LogDirection::Rx => Dir::Rx,
        LogDirection::Info => Dir::Info,
    };
    let anomaly = is_elm_anomaly(Some(dir), text);
    record_ram(
        Some((connection_id, revision)),
        Cat::Elm,
        Some(dir),
        text,
        None,
        anomaly,
    );
}

/// Opening the adapter, state of the link.
pub fn link(text: &str, data: Option<Value>) {
    if DEMO_CAPTURE.load(Ordering::Relaxed) {
        return;
    }
    record_ram(None, Cat::Link, None, text, data, true);
}

/// An error worth looking at.
pub fn error(text: &str, data: Option<Value>) {
    if DEMO_CAPTURE.load(Ordering::Relaxed) {
        return;
    }
    record_ram(None, Cat::Error, None, text, data, true);
}

/// A file the program wrote. The diary keeps the type and hides the path in
/// Private mode. File contents are not included.
pub fn saved(kind: &str, path: &Path) {
    if !DIARY.is_on() {
        return;
    }
    DIARY.record(
        Cat::System,
        None,
        "file saved",
        Some(json!({"kind": kind, "path": path.display().to_string()})),
    );
}

/// Speed of the readings.
pub fn perf(text: &str, data: Value) {
    if DEMO_CAPTURE.load(Ordering::Relaxed) {
        return;
    }
    record_ram(None, Cat::Perf, None, text, Some(data), true);
}

/// Whether the diary is being written (to skip building costly details).
/// False while the virtual car is connected.
pub fn on() -> bool {
    DIARY.is_on()
}

/// Settings, diary start and stop must see one consistent policy.
pub(crate) fn with_diary_lifecycle<T>(change: impl FnOnce() -> T) -> T {
    let _deadline = crate::lock_for_teardown(&DEADLINE);
    change()
}

/// Versions and system, for `sessao.json`.
/// In Private mode, local paths (`data_folder`, `program`) are omitted so
/// custom or portable folders outside `\Users\`/`/home/` never leak.
fn session_info(app: &AppHandle, privacy: obd_ai::Privacy) -> Value {
    let portable = app.state::<PortableData>().0.clone();
    let is_private = privacy == obd_ai::Privacy::Private;
    let data_folder = (!is_private)
        .then(|| {
            portable
                .or_else(|| app.path().app_local_data_dir().ok())
                .map(|p| p.display().to_string())
        })
        .flatten();
    let program = (!is_private)
        .then(|| {
            std::env::current_exe()
                .ok()
                .map(|p| p.display().to_string())
        })
        .flatten();
    json!({
        "app_version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "windows": windows_version(),
        "webview2": tauri::webview_version().ok(),
        "portable": app.state::<PortableData>().0.is_some(),
        "data_folder": data_folder,
        "program": program,
    })
}

/// Windows edition, version and build, read from the registry.
#[cfg(windows)]
fn windows_version() -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let key: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\0"
        .encode_utf16()
        .collect();
    let get = |name: &str| -> Option<String> {
        let name: Vec<u16> = format!("{name}\0").encode_utf16().collect();
        let mut buf = [0u16; 128];
        let mut bytes = (buf.len() * 2) as u32;
        // SAFETY: all pointers point to live buffers of the given sizes.
        let r = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        let chars = (bytes as usize / 2).min(buf.len());
        (r == 0).then(|| {
            String::from_utf16_lossy(&buf[..chars])
                .trim_end_matches('\0')
                .to_owned()
        })
    };
    let parts: Vec<String> = ["ProductName", "DisplayVersion", "CurrentBuild"]
        .iter()
        .filter_map(|n| get(n))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" / "))
}

#[cfg(not(windows))]
fn windows_version() -> Option<String> {
    None
}

/// Notes crashes, with where they happened, before the program ends.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if DIARY.try_is_on() {
            let trace = std::backtrace::Backtrace::force_capture().to_string();
            let thread = std::thread::current().name().unwrap_or("?").to_owned();
            DIARY.try_record(
                Cat::Error,
                None,
                &format!("crash: {info}"),
                Some(json!({ "thread": thread, "backtrace": trace })),
            );
            let _ = DIARY.flush(Duration::from_secs(1));
        }
        previous(info);
    }));
}

/// At start-up: restores the preference and deadline. Writing waits until a
/// real vehicle profile is identified.
pub fn start_if_on(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Some(root) = crate::lock_for_teardown(&state.debug_dir).clone() else {
        return;
    };
    if let Err(error) = recover_vehicle_captures(&state) {
        *crate::lock_for_teardown(&state.diary_recovery_error) = Some(error);
    }
    {
        let mut deadline = crate::lock_for_teardown(&DEADLINE);
        let cfg = DebugConfig::load(&root);
        if cfg.enabled {
            *deadline = Some(cfg.auto_off_at());
            if !cfg.active(now_ms()) {
                let _ = expire_if_due(app, &root, &mut deadline, now_ms());
            }
        }
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let mut deadline = crate::lock_for_teardown(&DEADLINE);
        loop {
            let Some(end) = *deadline else {
                deadline = DEADLINE_CHANGED
                    .wait(deadline)
                    .unwrap_or_else(|e| e.into_inner());
                continue;
            };
            let now = now_ms();
            if now >= end {
                let _ = expire_if_due(&app, &root, &mut deadline, now);
            } else {
                // Recheck the wall clock after suspension or a clock change.
                let wait = Duration::from_millis((end - now).min(30_000));
                (deadline, _) = DEADLINE_CHANGED
                    .wait_timeout(deadline, wait)
                    .unwrap_or_else(|e| e.into_inner());
            }
        }
    });
}

/// End of the program: everything written, files closed.
pub(crate) fn stop(state: &AppState) -> CmdResult<()> {
    let mut deadline = crate::lock_for_teardown(&DEADLINE);
    *deadline = None;
    DEADLINE_CHANGED.notify_one();
    stop_session(state, now_ms())
}

fn expire_if_due(
    app: &AppHandle,
    root: &Path,
    deadline: &mut Option<u64>,
    now: u64,
) -> CmdResult<()> {
    let Some(end) = deadline.filter(|&end| now >= end) else {
        return Ok(());
    };
    *deadline = None;
    AUTO_TURNED_OFF.store(true, Ordering::Relaxed);
    if let Some(session) = DIARY.status().session {
        let _ = app.emit("debug-auto-off", session);
    }
    let closed = stop_session(&app.state::<AppState>(), end);
    let mut cfg = DebugConfig::load(root);
    cfg.enabled = false;
    cfg.save(root).map_err(io_error).and(closed)
}

fn stop_session(state: &AppState, ended_at: u64) -> CmdResult<()> {
    let (id, vehicle) = {
        let mut capture = crate::lock_for_teardown(&CAPTURE);
        let id = DIARY.status().session;
        DIARY.stop();
        (id, capture.take())
    };
    if let (Some(id), Some(vehicle)) = (id, vehicle) {
        history::archive_debug(state, &id, vehicle, ended_at)?;
    }
    Ok(())
}

/// After an interrupted process, index diaries by the owner written before
/// their first event. Older unowned sessions are outside per-vehicle data.
fn last_event_ms(root: &Path, id: &str) -> u64 {
    use std::io::{Read, Seek, SeekFrom};

    #[derive(Deserialize)]
    struct EventMs {
        ms: u64,
    }

    let Ok(dir) = read::session_dir(root, id) else {
        return 0;
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let mut files: Vec<(u32, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_file() {
                return None;
            }
            let n = entry
                .file_name()
                .to_str()
                .and_then(|s| s.strip_prefix("eventos-"))
                .and_then(|s| s.strip_suffix(".jsonl"))
                .and_then(|s| s.parse::<u32>().ok())?;
            Some((n, entry.path()))
        })
        .collect();
    files.sort_by_key(|a| std::cmp::Reverse(a.0));

    const CHUNK: u64 = 64 * 1024;
    const MAX_LINE_BYTES: usize = 1024 * 1024;
    for (_, path) in files {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.file_type().is_symlink() {
            continue;
        }
        let Ok(mut file) = std::fs::File::open(&path) else {
            continue;
        };
        let Ok(mut pos) = file.metadata().map(|m| m.len()) else {
            continue;
        };
        let mut tail = Vec::new();
        while pos > 0 {
            let start = pos.saturating_sub(CHUNK);
            let to_read = (pos - start) as usize;
            if file.seek(SeekFrom::Start(start)).is_err() {
                break;
            }
            let mut buf = vec![0u8; to_read];
            if file.read_exact(&mut buf).is_err() {
                break;
            }
            pos = start;
            let mut combined = buf;
            combined.extend_from_slice(&tail);
            // Skip the potentially truncated first line unless we are at BOF.
            let scan_from = if pos > 0 {
                match combined.iter().position(|&b| b == b'\n') {
                    Some(i) => {
                        tail = combined[..i].to_vec();
                        if tail.len() > MAX_LINE_BYTES {
                            tail.clear();
                        }
                        i + 1
                    }
                    None => {
                        if combined.len() <= MAX_LINE_BYTES {
                            tail = combined;
                        } else {
                            tail.clear();
                        }
                        continue;
                    }
                }
            } else {
                tail.clear();
                0
            };
            for raw in combined[scan_from..].split(|b| *b == b'\n').rev() {
                if let Ok(line) = std::str::from_utf8(raw) {
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }
                    if let Ok(ev) = serde_json::from_str::<EventMs>(line) {
                        return ev.ms;
                    }
                }
            }
        }
    }
    0
}

pub(crate) fn recover_vehicle_captures(state: &AppState) -> CmdResult<()> {
    let _deadline = crate::lock_or_err(&DEADLINE, "DEADLINE")?;
    let root = folder(state)?;
    let entries = match std::fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(CmdError::other("debug_folder", error)),
    };
    let active = DIARY.status().session;
    let mut failure = None;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                failure.get_or_insert_with(|| CmdError::other("debug_folder", error));
                continue;
            }
        };
        let name = entry.file_name();
        let Some(id) = name.to_str().filter(|id| debug::valid_session(id)) else {
            continue;
        };
        if active.as_deref() == Some(id) {
            continue;
        }
        let path = entry.path().join(Recorder::OWNER_FILE);
        let owner = || -> CmdResult<Option<HistoryVehicle>> {
            if !path
                .try_exists()
                .map_err(|e| CmdError::other("debug_folder", e))?
            {
                return Ok(None);
            }
            crate::files::verify_target(&path, false)?;
            let file =
                std::fs::File::open(&path).map_err(|e| CmdError::other("debug_folder", e))?;
            serde_json::from_reader(file)
                .map(Some)
                .map_err(|e| CmdError::other("debug_folder", e))
        };
        let vehicle = match owner() {
            Ok(None) => continue,
            Ok(Some(vehicle)) if vehicle.can_archive() => vehicle,
            Ok(Some(_)) => continue,
            Err(error) => {
                failure.get_or_insert(error);
                continue;
            }
        };
        let end = read::info(&root, id).ok().map_or(0, |info| {
            let start = info["started_at_unix_ms"].as_u64().unwrap_or(0);
            start.saturating_add(last_event_ms(&root, id))
        });
        if let Err(error) = history::archive_debug(state, id, vehicle, end) {
            failure.get_or_insert(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

pub(crate) fn rename_active_vehicle(state: &AppState, profile: &HistoryVehicle) -> CmdResult<()> {
    let _deadline = crate::lock_or_err(&DEADLINE, "DEADLINE")?;
    let mut capture = crate::lock_or_err(&CAPTURE, "CAPTURE")?;
    if let (Some(owner), Some(session)) = (capture.as_mut(), DIARY.status().session) {
        let mut renamed = owner.clone();
        if renamed.rename_if_owned(profile) {
            let path = folder(state)?.join(session).join(Recorder::OWNER_FILE);
            let content = serde_json::to_vec(&renamed)
                .map_err(|error| CmdError::other("debug_folder", error))?;
            crate::files::write_atomic(&path, &content)
                .map_err(|error| CmdError::other("debug_folder", error))?;
            if let Some(name) = &renamed.profile_name {
                DIARY.add_names(vec![name.clone()]);
            }
            *owner = renamed;
        }
    }
    Ok(())
}

fn folder(state: &AppState) -> CmdResult<PathBuf> {
    crate::lock_or_err(&state.debug_dir, "debug_dir")?
        .clone()
        .ok_or_else(|| CmdError::other("debug_folder", "no data folder"))
}

fn io_error(e: obd_ai::Error) -> CmdError {
    match e {
        obd_ai::Error::NotFound => CmdError::other("debug_not_found", e),
        e => CmdError::other("debug_folder", e),
    }
}

/// What the settings screen shows.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DebugStatus {
    enabled: bool,
    since_unix_ms: u64,
    auto_off_unix_ms: u64,
    /// Turned off by itself (shown once).
    auto_turned_off: bool,
    writer: Status,
    sessions: Vec<SessionEntry>,
    total_bytes: u64,
    folder: String,
    /// Privacy switch in force (from Settings).
    privacy: Privacy,
    history_error: Option<CmdError>,
}

fn status(state: &AppState, root: &Path, privacy: Privacy) -> DebugStatus {
    let cfg = DebugConfig::load(root);
    let mut sessions = read::list(root);
    let mut seen: std::collections::HashSet<String> =
        sessions.iter().map(|s| s.id.clone()).collect();
    for entry in history::debug_entries(state) {
        if seen.insert(entry.id.clone()) {
            sessions.push(entry);
        }
    }
    sessions.sort_by(|a, b| b.id.cmp(&a.id));
    DebugStatus {
        enabled: cfg.active(now_ms()),
        since_unix_ms: cfg.since_unix_ms,
        auto_off_unix_ms: cfg.auto_off_at(),
        auto_turned_off: AUTO_TURNED_OFF.swap(false, Ordering::Relaxed),
        writer: DIARY.status(),
        total_bytes: sessions.iter().map(|s| s.bytes).sum(),
        sessions,
        folder: root.display().to_string(),
        privacy,
        history_error: None,
    }
}

#[tauri::command]
pub(crate) async fn debug_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<DebugStatus> {
    let root = folder(&state)?;
    let privacy = state.privacy();
    blocking(move || {
        let state = app.state::<AppState>();
        let mut deadline = crate::lock_or_err(&DEADLINE, "DEADLINE")?;
        let history_error = expire_if_due(&app, &root, &mut deadline, now_ms())
            .err()
            .or_else(|| crate::lock_for_teardown(&state.diary_recovery_error).take());
        Ok(DebugStatus {
            history_error,
            ..status(&state, &root, privacy)
        })
    })
    .await
}

/// Turns debug mode on (a session starts at once) or off (the session ends;
/// the files stay until deleted).
#[tauri::command]
pub(crate) async fn debug_set(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
    vehicle: Option<HistoryVehicle>,
) -> CmdResult<DebugStatus> {
    let root = folder(&state)?;
    let privacy = state.privacy();
    blocking(move || {
        let state = app.state::<AppState>();
        let mut deadline = crate::lock_or_err(&DEADLINE, "DEADLINE")?;
        if state.is_demo() {
            return Err(CmdError::other(
                "demo_artifact",
                "debug settings cannot change during a demo",
            ));
        }
        let now = now_ms();
        let expiry_error = expire_if_due(&app, &root, &mut deadline, now).err();
        let cfg = DebugConfig {
            enabled,
            since_unix_ms: if enabled { now } else { 0 },
        };
        cfg.save(&root).map_err(io_error)?;
        *deadline = enabled.then(|| cfg.auto_off_at());
        DEADLINE_CHANGED.notify_one();
        let history_error = if enabled {
            debug_vehicle(&app, &state, *deadline, vehicle.unwrap_or_default()).err()
        } else {
            stop_session(&state, now).err()
        };
        Ok(DebugStatus {
            history_error: expiry_error.or(history_error),
            ..status(&state, &root, privacy)
        })
    })
    .await
}

/// Debug mode was turned on while the adapter was already open: the diary
/// never saw the connection, so it notes what the program knows about it.
/// Nothing is asked of the adapter. The demo has no real adapter to note.
fn note_existing_connection(state: &AppState) {
    let Some(adapter) = state.adapter.lock().ok().map(|v| v.clone()) else {
        return;
    };
    if let Some(adapter) = adapter.filter(|a| !a.transport.starts_with("Demo")) {
        link(
            "already connected when debug mode was turned on",
            Some(json!({ "adapter": adapter })),
        );
    }
}

/// An event from the screens.
#[derive(Deserialize)]
pub(crate) struct UiEvent {
    /// `ui`, `error`, `config` or `perf`.
    cat: String,
    text: String,
    #[serde(default)]
    data: Option<Value>,
}

/// Most events taken from one call of the screens.
const MAX_UI_BATCH: usize = 500;

/// Screens opened, buttons pressed, errors of the screens. Sent in groups
/// about once a second, only while debug mode is on.
#[tauri::command]
pub(crate) async fn debug_events(
    app: AppHandle,
    events: Vec<UiEvent>,
    connection_id: u64,
    link_revision: u64,
) -> CmdResult<()> {
    blocking(move || {
        let state = app.state::<AppState>();
        let _deadline = crate::lock_or_err(&DEADLINE, "DEADLINE")?;
        if !current_link(&state, connection_id, link_revision) || !on() {
            return Ok(());
        }
        for e in events.into_iter().take(MAX_UI_BATCH) {
            let cat = match e.cat.as_str() {
                "error" => Cat::Error,
                "config" => Cat::Config,
                "perf" => Cat::Perf,
                _ => Cat::Ui,
            };
            DIARY.record(cat, None, &e.text, e.data);
        }
        Ok(())
    })
    .await
}

/// Settings of the screens (language, units, theme...) and the names to
/// hide (profile names, plates). Sent at start and when they change.
#[tauri::command]
pub(crate) async fn debug_context(
    app: AppHandle,
    settings: Value,
    secrets: Vec<String>,
    connection_id: u64,
    link_revision: u64,
) -> CmdResult<()> {
    blocking(move || {
        let state = app.state::<AppState>();
        let _deadline = crate::lock_or_err(&DEADLINE, "DEADLINE")?;
        if !current_link(&state, connection_id, link_revision) || !on() {
            return Ok(());
        }
        const MAX_SECRET_BYTES: usize = 256;
        const MAX_SETTINGS_BYTES: usize = 16 * 1024;
        let secrets: Vec<String> = secrets
            .into_iter()
            .take(100)
            .map(|mut s| {
                if s.len() > MAX_SECRET_BYTES {
                    let mut cut = MAX_SECRET_BYTES;
                    while !s.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    s.truncate(cut);
                }
                s
            })
            .collect();
        let settings = if serde_json::to_vec(&settings).map_or(0, |b| b.len()) > MAX_SETTINGS_BYTES
        {
            json!({ "truncated": true })
        } else {
            settings
        };
        DIARY.add_names(secrets);
        DIARY.learn(settings.clone());
        DIARY.record(Cat::Config, None, "settings", Some(settings));
        Ok(())
    })
    .await
}

fn read_export_vehicle(export_root: &Path, id: &str) -> CmdResult<HistoryVehicle> {
    let owner = export_root.join(id).join(Recorder::OWNER_FILE);
    if history::path_exists_no_follow(&owner)? {
        return history::read_json(&owner);
    }
    let meta = export_root.join("debug.json");
    if history::path_exists_no_follow(&meta)? {
        return Ok(history::read_json::<HistoryEntry>(&meta)?.vehicle);
    }
    Ok(HistoryVehicle::default())
}

pub(crate) fn export_debug_with_writer(
    state: &AppState,
    root: &Path,
    id: &str,
    wait_for_deadline: bool,
    write_dest: impl FnOnce(&Path, &history::HistoryVehicle, read::DebugCapture) -> CmdResult<u64>,
) -> CmdResult<u64> {
    if state.is_demo() {
        return Err(CmdError::other(
            "demo_artifact",
            "cannot export from a demo",
        ));
    }
    // Stop moves the session out of Recorder before the writer joins.
    // Keep the lifecycle stable until we own a copy, never during external I/O.
    let lifecycle = if wait_for_deadline {
        crate::lock_or_err(&DEADLINE, "deadline")?
    } else {
        DEADLINE
            .try_lock()
            .map_err(|_| CmdError::other("debug_folder", "diary busy"))?
    };
    if !DIARY.flush_for_export(id, Duration::from_secs(3)) {
        return Err(CmdError::other("debug_folder", "diary flush not confirmed"));
    }
    let (export_root, from_archive, _pin) = if read::session_dir(root, id).is_ok() {
        (root.to_path_buf(), false, None)
    } else {
        let (group, pin) = history::debug_session_root_pinned(state, id)
            .ok_or_else(|| io_error(obd_ai::Error::NotFound))?;
        (group, true, Some(pin))
    };
    let vehicle = match read_export_vehicle(&export_root, id) {
        Ok(v) => v,
        Err(_) if state.privacy() == Privacy::Full => HistoryVehicle::default(),
        Err(e) => return Err(e),
    };
    let captured = read::DebugCapture::read(&export_root, id).map_err(io_error)?;
    drop(lifecycle);
    let n = write_dest(&export_root, &vehicle, captured)?;
    history::mark_debug_saved(state, id, from_archive)?;
    Ok(n)
}

fn export_session_id(ids: Vec<String>) -> CmdResult<String> {
    let [id]: [String; 1] = ids
        .try_into()
        .map_err(|_| CmdError::other("debug_folder", "select exactly one session"))?;
    if !obd_ai::debug::valid_session(&id) {
        return Err(io_error(obd_ai::Error::NotFound));
    }
    Ok(id)
}

/// Writes the chosen session as Markdown for inspection/AI; returns its size.
#[tauri::command]
pub(crate) async fn debug_export(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<String>,
    path: String,
    portuguese: Option<bool>,
) -> CmdResult<u64> {
    if state.is_demo() {
        return Err(CmdError::other(
            "demo_artifact",
            "cannot export from a demo",
        ));
    }
    let id = export_session_id(ids)?;
    let root = folder(&state)?;
    let policy = crate::files::ExportPolicy::capture(&state)?;
    let privacy = policy.expected_privacy;
    let dest = crate::files::write_grant(&state, &path, &["md"])?;
    let portuguese = portuguese.unwrap_or_else(|| state.portuguese());
    blocking(move || {
        let state = app.state::<AppState>();
        export_debug_with_writer(
            &state,
            &root,
            &id,
            false,
            |export_root, vehicle, captured| {
                let export = crate::analysis_export::Export {
                    vehicle,
                    session: None,
                    report: None,
                    annotations: &[],
                    debug: Some((export_root, &id)),
                    debug_jsonl: None,
                    privacy,
                    portuguese,
                };
                policy
                    .write(&state, &dest, |out| {
                        export
                            .write_captured(out, Some(captured))
                            .map_err(|e| std::io::Error::other(e.message))
                    })
                    .map_err(|e| CmdError::other("debug_folder", e))?;
                let n = std::fs::metadata(&dest)
                    .map_err(|e| CmdError::other("debug_folder", e))?
                    .len();
                saved("debug_export", &dest);
                Ok(n)
            },
        )
    })
    .await
}

fn delete_debug_sessions(state: &AppState, id: Option<String>) -> CmdResult<DebugStatus> {
    if state.is_demo() {
        return Err(CmdError::other(
            "demo_artifact",
            "cannot delete debug sessions during a demo",
        ));
    }
    let root = folder(state)?;
    let privacy = state.privacy();
    let _lifecycle = crate::lock_or_err(&DEADLINE, "DEADLINE")?;
    let current = DIARY.status().session;
    if id.is_some() && id == current {
        return Err(CmdError::other("debug_in_use", "session being written"));
    }
    if id
        .as_deref()
        .is_some_and(|id| !obd_ai::debug::valid_session(id))
    {
        return Err(io_error(obd_ai::Error::NotFound));
    }
    let archived_existed = id
        .as_deref()
        .is_some_and(|sid| history::has_debug_archive(state, sid).unwrap_or(false));
    history::remove_debug_archives(state, id.as_deref(), current.as_deref())?;
    match id {
        Some(id) => match read::delete(&root, &id) {
            Ok(()) => {}
            Err(obd_ai::Error::NotFound) if archived_existed => {}
            Err(error) => return Err(io_error(error)),
        },
        None => read::delete_all(&root, current.as_deref()).map_err(io_error)?,
    }
    Ok(status(state, &root, privacy))
}

/// Deletes one session, or every one but the session being written.
#[tauri::command]
pub(crate) async fn debug_delete(app: AppHandle, id: Option<String>) -> CmdResult<DebugStatus> {
    blocking(move || delete_debug_sessions(&app.state::<AppState>(), id)).await
}

#[cfg(test)]
mod demo_tests {
    use super::*;

    #[test]
    fn the_virtual_car_does_not_write_in_the_diary() {
        assert!(!on());
        link("demo link", None);
        error("demo error", None);
        perf("demo perf", serde_json::json!({}));
    }

    #[test]
    fn a_refused_or_approved_connection_cannot_feed_the_next_recording() {
        for approved in [false, true] {
            let mut hub = SessionDebugHub::new();
            hub.open(1, 1);
            hub.ring.push(CapturedEvent::new(
                100,
                Cat::Elm,
                Some(Dir::Rx),
                None,
                "old-41 42",
                None,
            ));
            hub.authorize((1, 1), approved.then_some("car-a"));
            hub.suspend();
            hub.open(2, 2);
            assert!(!hub.accepts((1, 1)));
            hub.ring.push(CapturedEvent::new(
                101,
                Cat::Elm,
                Some(Dir::Rx),
                None,
                "new-43 44",
                None,
            ));
            hub.authorize((2, 2), Some("car-b"));
            assert!(hub.begin_recording("rec-b", 102));
            assert!(hub.accepts((2, 2)));
            hub.suspend();
            assert!(!hub.accepts((2, 2)));
            hub.authorize((2, 3), Some("car-b"));
            assert!(!hub.accepts((2, 2)));
            assert!(hub.accepts((2, 3)));
            let mut out = Vec::new();
            hub.finish_recording("rec-b")
                .unwrap()
                .write_jsonl(&mut out)
                .unwrap();
            let out = String::from_utf8(out).unwrap();
            assert!(!out.contains("old-41 42"));
            assert!(out.contains("new-43 44"));
        }
    }

    #[test]
    fn session_debug_hub_starts_once_per_id_and_isolates_next_session() {
        let mut hub = SessionDebugHub::new();
        assert!(hub.begin_recording("rec-1", 10_000));
        if let Some((_, col)) = &mut hub.active {
            col.push(CapturedEvent::new(
                now_ms(),
                Cat::Link,
                None,
                None,
                "ev-1",
                None,
            ));
        }
        // Repeated start for the same ID must be a no-op preserving accumulated events and clock.
        assert!(!hub.begin_recording("rec-1", 20_000));
        let col1 = hub.finish_recording("rec-1").unwrap();
        let mut b1 = Vec::new();
        col1.write_jsonl(&mut b1).unwrap();
        let s1 = String::from_utf8(b1).unwrap();
        assert!(s1.contains("ev-1"));
        assert!(s1.contains("\"started_at_unix_ms\":10000"));

        // Different ID gets an independent collector.
        assert!(hub.begin_recording("rec-2", 30_000));
        if let Some((_, col)) = &mut hub.active {
            col.push(CapturedEvent::new(
                now_ms(),
                Cat::Link,
                None,
                None,
                "ev-2",
                None,
            ));
        }
        let col2 = hub.finish_recording("rec-2").unwrap();
        let mut b2 = Vec::new();
        col2.write_jsonl(&mut b2).unwrap();
        let s2 = String::from_utf8(b2).unwrap();
        assert!(!s2.contains("ev-1"));
        assert!(s2.contains("ev-2"));
        assert!(s2.contains("\"started_at_unix_ms\":30000"));

        // Demo mode never starts a collector.
        hub.demo = true;
        assert!(!hub.begin_recording("rec-demo", 40_000));
        assert!(hub.finish_recording("rec-demo").is_none());
    }

    #[test]
    fn debug_delete_is_blocked_in_demo_mode() {
        let dir = std::env::temp_dir().join(format!("obd2-dbg-demo-del-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = AppState::default();
        *state.debug_dir.lock().unwrap() = Some(dir.clone());
        let _ = state.history_dir.set(dir.join("historico"));
        *state.adapter.lock().unwrap() = Some(obd_core::elm327::AdapterInfo {
            transport: "Demo".into(),
            ..Default::default()
        });

        let err = delete_debug_sessions(&state, None).err().unwrap();
        assert_eq!(err.code, "demo_artifact");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn read_export_vehicle_falls_back_to_archived_debug_json_and_respects_privacy() {
        let dir =
            std::env::temp_dir().join(format!("obd2-dbg-export-veh-{}", uuid::Uuid::new_v4()));
        let session_id = "2026-04-10_12-00-00";
        let group = dir.join(session_id);
        let nested = group.join(session_id);
        std::fs::create_dir_all(&nested).unwrap();

        let vin = "9BWAB45UXRT000789";
        let profile_name = "Onix do Teste";
        let vehicle = HistoryVehicle {
            vin: Some(vin.into()),
            profile_id: Some("prof-1".into()),
            profile_name: Some(profile_name.into()),
            ..Default::default()
        };
        let meta = HistoryEntry {
            id: format!("debug:{session_id}"),
            kind: history::Kind::Debug,
            vehicle: vehicle.clone(),
            ..Default::default()
        };
        std::fs::write(group.join("debug.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
        std::fs::write(
            nested.join(debug::INFO_FILE),
            serde_json::to_vec(&json!({
                "started_at_unix_ms": 1_700_000_000_000u64,
                "app_version": "1.0.0",
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            nested.join("eventos-001.jsonl"),
            format!(
                "{}\n",
                json!({"ms": 10, "cat": "link", "text": format!("Perfil {profile_name} chassi {vin}")})
            ),
        )
        .unwrap();

        // No vehicle-owner.json present (archived layout): must recover vehicle from debug.json.
        let loaded = read_export_vehicle(&group, session_id).unwrap();
        assert_eq!(loaded.profile_name.as_deref(), Some(profile_name));
        assert_eq!(loaded.vin.as_deref(), Some(vin));

        // Private export must redact both profile_name and VIN.
        let mut private_buf = Vec::new();
        let private_export = crate::analysis_export::Export {
            vehicle: &loaded,
            session: None,
            report: None,
            annotations: &[],
            debug: Some((&group, session_id)),
            debug_jsonl: None,
            privacy: Privacy::Private,
            portuguese: true,
        };
        private_export.write(&mut private_buf).unwrap();
        let private_md = String::from_utf8(private_buf).unwrap();
        assert!(!private_md.contains(vin));
        assert!(!private_md.contains(profile_name));

        // Full export preserves both.
        let mut full_buf = Vec::new();
        let full_export = crate::analysis_export::Export {
            vehicle: &loaded,
            session: None,
            report: None,
            annotations: &[],
            debug: Some((&group, session_id)),
            debug_jsonl: None,
            privacy: Privacy::Full,
            portuguese: true,
        };
        full_export.write(&mut full_buf).unwrap();
        let full_md = String::from_utf8(full_buf).unwrap();
        assert!(full_md.contains(vin));
        assert!(full_md.contains(profile_name));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recovery_checks_staged_and_published_bytes_before_cleanup() {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("obd-recover-{}", uuid::Uuid::new_v4()));
        let source = dir.join("debug");
        let archive = dir.join("history");
        let state = AppState::default();
        *state.debug_dir.lock().unwrap() = Some(source.clone());
        state.history_dir.set(archive.clone()).unwrap();
        let id = "2026-01-02_00-00-00";
        let pending = source.join(id);
        let group = archive.join(id);
        let stage = group.join(".copy");
        let event = "eventos-001.jsonl";
        let owner = br#"{"profileId":"fixture"}"#;
        let info = br#"{"started_at_unix_ms":100}"#;
        let original = || {
            fs::create_dir_all(&pending).unwrap();
            fs::write(pending.join(Recorder::OWNER_FILE), owner).unwrap();
            fs::write(pending.join(debug::INFO_FILE), info).unwrap();
            fs::write(pending.join(event), b"abcdef").unwrap();
        };
        original();
        fs::create_dir_all(&stage).unwrap();
        fs::write(pending.join(debug::INFO_FILE), b"{}").unwrap();
        assert!(recover_vehicle_captures(&state).is_err());
        assert!(!group.join("debug.json").exists());
        original();
        fs::write(stage.join(event), b"other").unwrap();
        assert!(delete_debug_sessions(&state, Some(id.into())).is_err());
        assert!(delete_debug_sessions(&state, None).is_err());
        assert!(pending.join(Recorder::OWNER_FILE).exists());
        assert!(recover_vehicle_captures(&state).is_err());
        assert_eq!(fs::read(stage.join(event)).unwrap(), b"other");
        assert_eq!(fs::read(pending.join(event)).unwrap(), b"abcdef");
        // Interrupted copy, then a failed publication of the metadata.
        fs::write(stage.join(event), b"abc").unwrap();
        fs::create_dir(group.join("debug.json")).unwrap();
        assert!(recover_vehicle_captures(&state).is_err());
        assert_eq!(fs::read(pending.join(Recorder::OWNER_FILE)).unwrap(), owner);
        fs::remove_dir(group.join("debug.json")).unwrap();
        recover_vehicle_captures(&state).unwrap();
        assert!(!pending.exists());
        let meta = fs::read(group.join("debug.json")).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&meta).unwrap()["vehicle"]["profileId"],
            "fixture"
        );
        // Simulate a restart between the directory rename and metadata write.
        original();
        fs::remove_file(group.join("debug.json")).unwrap();
        recover_vehicle_captures(&state).unwrap();
        let published = fs::read(group.join("debug.json")).unwrap();
        original();
        fs::write(
            pending.join(Recorder::OWNER_FILE),
            br#"{"profileId":"second"}"#,
        )
        .unwrap();
        assert!(delete_debug_sessions(&state, Some(id.into())).is_err());
        assert!(recover_vehicle_captures(&state).is_err());
        assert!(pending.join(event).exists() && group.join(id).join(event).exists());
        original();
        fs::write(pending.join(event), b"changed").unwrap();
        assert!(recover_vehicle_captures(&state).is_err());
        assert_eq!(fs::read(pending.join(event)).unwrap(), b"changed");
        assert_eq!(fs::read(group.join(id).join(event)).unwrap(), b"abcdef");
        original();
        recover_vehicle_captures(&state).unwrap();
        fs::create_dir(&pending).unwrap();
        fs::write(pending.join(Recorder::OWNER_FILE), owner).unwrap();
        recover_vehicle_captures(&state).unwrap();
        recover_vehicle_captures(&state).unwrap();
        assert!(!pending.exists());
        assert_eq!(fs::read(group.join("debug.json")).unwrap(), published);
        assert_eq!(history::debug_entries(&state).len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recover_vehicle_captures_isolates_corrupt_entries_and_recovers_valid_ones() {
        let dir = std::env::temp_dir().join(format!("obd2-dbg-recover-{}", uuid::Uuid::new_v4()));
        let debug_root = dir.join("debug");
        let history_root = dir.join("historico");
        let bad_id = "2026-01-01_00-00-00";
        let good_id = "2026-01-02_00-00-00";
        std::fs::create_dir_all(debug_root.join(bad_id)).unwrap();
        std::fs::create_dir_all(debug_root.join(good_id)).unwrap();

        // Corrupt owner file in bad_id must NOT abort recovery of good_id.
        std::fs::write(
            debug_root.join(bad_id).join(Recorder::OWNER_FILE),
            b"{not json",
        )
        .unwrap();

        let owner = HistoryVehicle {
            profile_id: Some("car-1".into()),
            profile_name: Some("Carro Valido".into()),
            ..Default::default()
        };
        std::fs::write(
            debug_root.join(good_id).join(Recorder::OWNER_FILE),
            serde_json::to_vec(&owner).unwrap(),
        )
        .unwrap();
        std::fs::write(
            debug_root.join(good_id).join(debug::INFO_FILE),
            serde_json::to_vec(&json!({
                "started_at_unix_ms": 1_700_000_000_000u64,
                "app_version": "1.0.0",
            }))
            .unwrap(),
        )
        .unwrap();

        let state = AppState::default();
        *state.debug_dir.lock().unwrap() = Some(debug_root.clone());
        let _ = state.history_dir.set(history_root.clone());

        assert!(recover_vehicle_captures(&state).is_err());
        assert!(history::has_debug_archive(&state, good_id).unwrap());
        assert!(!history::has_debug_archive(&state, bad_id).unwrap());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn debug_export_requires_one_valid_session() {
        let id = "2026-12-20_10-00-00".to_string();
        assert_eq!(export_session_id(vec![id.clone()]).unwrap(), id);
        assert!(export_session_id(vec![]).is_err());
        assert!(export_session_id(vec!["invalid".into()]).is_err());
        assert!(export_session_id(vec![id.clone(), id]).is_err());
    }

    #[test]
    fn demo_debug_export_uses_demo_artifact_not_debug_folder() {
        let dir = std::env::temp_dir().join(format!("obd-demo-code-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = AppState::default();
        *state.adapter.lock().unwrap() = Some(obd_core::elm327::AdapterInfo {
            transport: "Demo".into(),
            ..Default::default()
        });
        let err =
            export_debug_with_writer(&state, &dir, "2026-12-01_12-00-00", true, |_, _, _| Ok(0))
                .unwrap_err();
        assert_eq!(err.code, "demo_artifact");

        // Real mode missing session distinguishes debug_not_found from demo_artifact.
        *state.adapter.lock().unwrap() = None;
        let missing =
            export_debug_with_writer(&state, &dir, "2026-12-01_12-00-00", true, |_, _, _| Ok(0))
                .unwrap_err();
        assert_eq!(missing.code, "debug_not_found");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn last_event_ms_reads_last_valid_line_from_latest_event_file() {
        let dir = std::env::temp_dir().join(format!("obd2-last-ms-{}", uuid::Uuid::new_v4()));
        let id = "2026-12-20_12-00-00";
        let sdir = dir.join(id);
        std::fs::create_dir_all(&sdir).unwrap();
        std::fs::write(
            sdir.join("eventos-001.jsonl"),
            "{\"ms\":10}\n{\"ms\":999}\n",
        )
        .unwrap();
        std::fs::write(
            sdir.join("eventos-002.jsonl"),
            b"{\"ms\":120}\n{\"ms\":250}\n{broken-tail\xc3",
        )
        .unwrap();
        assert!(read_export_vehicle(&dir, id).is_ok());
        for path in [dir.join("debug.json"), sdir.join(Recorder::OWNER_FILE)] {
            std::fs::write(&path, b"{").unwrap();
            assert!(read_export_vehicle(&dir, id).is_err());
            std::fs::remove_file(path).unwrap();
        }
        assert_eq!(last_event_ms(&dir, id), 250);
        assert_eq!(last_event_ms(&dir, "missing"), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
