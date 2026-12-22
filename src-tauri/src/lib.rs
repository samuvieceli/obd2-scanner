//! Tauri application: exposes the obd-core features to the user interface.
//!
//! Every `#[tauri::command]` below can be called from TypeScript with
//! `invoke("name", {...})` (see `src/api.ts`). Long operations run on a
//! blocking thread so the window never freezes.

mod analysis_export;
mod connection;
mod debug;
mod diagnosis;
mod example;
mod export;
mod files;
mod history;
mod pdf;
mod portable;
mod postprocess;
mod recorder;
mod recording;
mod worker;

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use obd_core::ObdError;
use obd_core::dtc::{self, DtcInfo, DtcStats, brand_from_manufacturer, describe_for};
use obd_core::elm327::{AdapterInfo, Elm327, ElmConfig, LogDirection, VehicleIdentity};
use obd_core::pid::{self, PidMeta};
use obd_core::readiness::Readiness;
use obd_core::session::{CsvStyle, Session};
use obd_core::simulator::{Simulator, SimulatorOptions};
use obd_core::transport::serial::SerialIdentity;
use obd_core::transport::tcp::TcpTransport;
use obd_core::transport::{COMMON_BAUD_RATES, ConnectionTarget, PortInfo, Transport};
use obd_core::vin::{self, VinInfo, decode_vin};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use connection::*;
use diagnosis::*;
use export::*;
use recorder::Recorder;
use recording::*;
use worker::Worker;

/// Error sent to the UI: a stable `code` (translated there) plus details.
#[derive(Debug, Serialize, Clone)]
pub struct CmdError {
    pub code: String,
    pub message: String,
}

impl From<ObdError> for CmdError {
    fn from(e: ObdError) -> Self {
        Self {
            code: e.code().into(),
            message: e.to_string(),
        }
    }
}

impl CmdError {
    fn other(code: &str, message: impl ToString) -> Self {
        Self {
            code: code.into(),
            message: message.to_string(),
        }
    }
}

/// Locks a mutex holding critical state, returning a structured error if a prior panic poisoned it.
pub(crate) fn lock_or_err<'a, T>(
    mutex: &'a Mutex<T>,
    name: &str,
) -> CmdResult<std::sync::MutexGuard<'a, T>> {
    mutex
        .lock()
        .map_err(|_| CmdError::other("state", format!("internal state poisoned: {name}")))
}

/// Locks a mutex only during shutdown/teardown or Drop, where returning an error is impossible.
pub(crate) fn lock_for_teardown<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

type CmdResult<T> = Result<T, CmdError>;

const CONFIG_FILE: &str = "config.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct AppConfig {
    pub privacy: obd_ai::Privacy,
}

impl AppConfig {
    pub(crate) fn load(dir: &std::path::Path) -> Self {
        std::fs::read(dir.join(CONFIG_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub(crate) fn save(&self, dir: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        files::write_atomic(&dir.join(CONFIG_FILE), &bytes)
    }
}

struct AppLang(Mutex<String>);

impl Default for AppLang {
    fn default() -> Self {
        Self(Mutex::new("pt-BR".into()))
    }
}

#[derive(Default)]
struct AppState {
    worker: Mutex<Option<Worker>>,
    connection_attempt: Mutex<Arc<AtomicBool>>,
    connection_io: Mutex<()>,
    tearing_down: Mutex<bool>,
    teardown_done: std::sync::Condvar,
    link_revision: Arc<AtomicU64>,
    optimization_update: AtomicU64,
    file_grants: Mutex<files::FileGrants>,
    session_load_io: Mutex<()>,
    transfers: Mutex<files::Transfers>,
    recorder: Arc<Mutex<Recorder>>,
    recording_scope: Mutex<std::collections::VecDeque<(String, Arc<AtomicBool>)>>,
    history_dir: OnceLock<std::path::PathBuf>,
    history_io: Mutex<()>,
    derived_io: Mutex<()>,
    protected_sources: Arc<history::ProtectedSources>,
    adapter: Mutex<Option<AdapterInfo>>,
    identity: Mutex<VehicleIdentity>,
    /// Language of the UI, used when describing newly detected faults/freeze frames.
    lang: AppLang,
    /// The AT terminal sent a command that may have changed the adapter's
    /// setup (headers, protocol, reset...): set it up again on leaving.
    terminal_changed_setup: AtomicBool,
    /// Set by the person to stop "Test my connection" (see optimize.rs).
    link_test_cancel: Mutex<Option<Arc<AtomicBool>>>,
    /// Root app data directory (`config.json` lives here); `None` in headless tests.
    data_dir: Mutex<Option<std::path::PathBuf>>,
    /// Global privacy preference persisted in `<data_dir>/config.json`.
    privacy: Mutex<obd_ai::Privacy>,
    privacy_pending: Mutex<Option<PrivacyStatus>>,
    privacy_revision: AtomicU64,
    /// Folder of the debug mode diary (see debug.rs); `None` = no data folder.
    debug_dir: Mutex<Option<std::path::PathBuf>>,
    diary_recovery_error: Mutex<Option<CmdError>>,
    /// Background post-processing queue and graceful shutdown coordinator.
    postprocess: postprocess::PostprocessState,
}

impl AppState {
    pub(crate) fn privacy(&self) -> obd_ai::Privacy {
        // Fail closed to Private if the privacy mutex was poisoned.
        self.privacy
            .lock()
            .map(|g| *g)
            .unwrap_or(obd_ai::Privacy::Private)
    }

    pub(crate) fn portuguese(&self) -> bool {
        lock_for_teardown(&self.lang.0).starts_with("pt")
    }

    /// Clones the active worker's recording gate and immediately releases
    /// `self.worker` so callers can acquire `recorder -> recording_gate`
    /// without nesting `worker` with `recorder`.
    pub(crate) fn active_recording_gate(
        &self,
        expected_connection_id: Option<u64>,
    ) -> Option<Arc<Mutex<worker::RecordingGate>>> {
        self.worker
            .lock()
            .ok()?
            .as_ref()
            .filter(|w| expected_connection_id.is_none_or(|id| w.connection_id == id))
            .map(Worker::recording_gate)
    }

    /// Runs `f` on the active recorder only when the link is active, not
    /// suspended, and matches the expected `connection_id` and `link_revision`
    /// while preserving lock order `recorder -> recording_gate`.
    pub(crate) fn with_recording_gate<T>(
        &self,
        connection_id: Option<u64>,
        link_revision: Option<u64>,
        f: impl FnOnce(&mut Recorder) -> T,
    ) -> Result<T, ObdError> {
        let gate = self
            .active_recording_gate(connection_id)
            .ok_or(ObdError::NotConnected)?;
        let mut recorder = self.recorder.lock().map_err(|_| ObdError::NotConnected)?;
        let g = gate.lock().map_err(|_| ObdError::NotConnected)?;
        if !g.allows_recording(link_revision)
            || link_revision.is_some_and(|rev| self.link_revision.load(Ordering::Acquire) != rev)
        {
            return Err(ObdError::NotConnected);
        }
        Ok(f(&mut recorder))
    }

    fn begin_connection_change(&self) -> Arc<AtomicBool> {
        let mut current = lock_for_teardown(&self.connection_attempt);
        current.store(true, Ordering::Release);
        let next = Arc::new(AtomicBool::new(false));
        *current = next.clone();
        next
    }

    /// Starts a new connection attempt unless shutdown has already started.
    /// Serialized with `begin_close_transition` / `begin_exit_cleanup` under
    /// `connection_attempt` so no open can slip past closing.
    pub(crate) fn begin_connection_change_if_open(&self) -> CmdResult<Arc<AtomicBool>> {
        let mut current = lock_or_err(&self.connection_attempt, "connection_attempt")?;
        if self.postprocess.is_closing() {
            return Err(ObdError::NotConnected.into());
        }
        current.store(true, Ordering::Release);
        let next = Arc::new(AtomicBool::new(false));
        *current = next.clone();
        Ok(next)
    }

    /// Publishes an opened adapter and worker inside a short critical section
    /// guarded by `connection_attempt`, rejecting cancelled opens or shutdown.
    pub(crate) fn publish_connection(
        &self,
        open_cancelled: &Arc<AtomicBool>,
        adapter: AdapterInfo,
        build_worker: impl FnOnce() -> std::io::Result<Worker>,
    ) -> CmdResult<u64> {
        let _current = lock_or_err(&self.connection_attempt, "connection_attempt")?;
        if self.postprocess.is_closing() {
            return Err(ObdError::NotConnected.into());
        }
        check_connection_attempt(open_cancelled)?;
        let link_revision = self.link_revision.fetch_add(1, Ordering::AcqRel) + 1;
        let worker = build_worker().map_err(|e| CmdError::other("connection", e))?;
        let mut worker_slot = lock_or_err(&self.worker, "worker")?;
        *lock_or_err(&self.adapter, "adapter")? = Some(adapter);
        *worker_slot = Some(worker);
        Ok(link_revision)
    }

    /// Non-blocking close entry for the UI thread: decides fast-exit vs
    /// shutdown-saving and atomically cancels pending opens under
    /// `connection_attempt` without waiting on `connection_io` or worker join.
    pub(crate) fn begin_close_transition(&self) -> postprocess::CloseDecision {
        // Canonical lock order: connection_attempt -> recorder.
        let current = lock_for_teardown(&self.connection_attempt);
        let needs_save = {
            let recorder = lock_for_teardown(&self.recorder);
            recorder.is_recording() || recorder.pending_save.is_some() || self.postprocess.is_busy()
        };
        let decision = self.postprocess.try_begin_close(needs_save);
        if decision != postprocess::CloseDecision::AlreadyClosing {
            current.store(true, Ordering::Release);
        }
        decision
    }

    /// Marks runtime exit under `connection_attempt` so late opens can never
    /// publish a worker after `RunEvent::Exit` begins cleanup.
    pub(crate) fn begin_exit_cleanup(&self) {
        let current = lock_for_teardown(&self.connection_attempt);
        self.postprocess.mark_exiting();
        current.store(true, Ordering::Release);
    }

    fn close_connection(&self, app: &AppHandle) {
        let mut closing = lock_for_teardown(&self.tearing_down);
        if *closing {
            // A concurrent exit must not wait indefinitely on the UI thread.
            drop(self.teardown_done.wait_timeout_while(
                closing,
                std::time::Duration::from_secs(3),
                |busy| *busy,
            ));
            return;
        }
        *closing = true;
        drop(closing);
        let old = {
            let mut slot = lock_for_teardown(&self.worker);
            let old = slot.take();
            if let Some(worker) = &old {
                lock_for_teardown(&worker.recording_gate()).suspended = true;
                self.link_revision.fetch_add(1, Ordering::AcqRel);
            }
            old
        };
        debug::suspend_vehicle_capture(self);
        drop(old);
        self.stop_active_recording(app);
        *lock_for_teardown(&self.adapter) = None;
        *lock_for_teardown(&self.identity) = VehicleIdentity::default();
        self.terminal_changed_setup.store(false, Ordering::Relaxed);
        debug::set_demo_capture(false);
        *lock_for_teardown(&self.tearing_down) = false;
        self.teardown_done.notify_all();
    }

    fn is_demo(&self) -> bool {
        // Fail closed as demo if the adapter mutex was poisoned (blocks exports/writes).
        let Ok(guard) = self.adapter.lock() else {
            return true;
        };
        guard
            .as_ref()
            .is_some_and(|adapter| adapter.transport.starts_with("Demo"))
    }

    fn finish_recording(&self, expected: Option<&str>) -> Option<RecordingStatus> {
        self.finish_recording_outcome(expected)
            .map(|(status, _)| status)
    }

    /// Stops the active recording (or retries a pending raw save) and returns
    /// the updated status plus the recording ID ONLY when a new non-empty
    /// non-demo recording was actually archived to disk.
    fn finish_recording_outcome(
        &self,
        expected: Option<&str>,
    ) -> Option<(RecordingStatus, Option<String>)> {
        // Order the initial archive and any late diagnostics, but release the
        // live recorder before streaming large sessions to disk.
        let archive = self.history_io.lock().ok()?;
        let (status, finished, debug_col) = {
            let mut recorder = self.recorder.lock().ok()?;
            let (id, debug_col) = if let Some(id) = recorder.active_id().map(str::to_owned) {
                if expected.is_some_and(|expected| expected != id) {
                    return None;
                }
                recorder.stop();
                let debug_col = debug::finish_recording(&id);
                (id, debug_col)
            } else {
                let (capture, _, _) = recorder.last_capture.as_ref()?;
                if expected.is_some_and(|expected| expected != capture.id) {
                    return None;
                }
                (
                    capture.id.clone(),
                    recorder.pending_save.as_ref()?.debug.clone(),
                )
            };
            let finished = recorder
                .last_capture
                .clone()
                .filter(|(capture, _, _)| capture.id == id)
                .zip(recorder.last.clone());
            if finished.as_ref().is_some_and(|((capture, _, _), session)| {
                capture.vehicle.can_archive()
                    && !history::is_demo_session(session)
                    && !session.frames.is_empty()
            }) {
                recorder.pending_save = Some(recorder::PendingSave {
                    debug: debug_col.clone(),
                    error: None,
                });
            }
            (recording_status(&recorder), finished, debug_col)
        };
        let mut status = status;
        let mut archived_id = None;
        if let Some(((capture, end, duration), session)) = finished {
            let will_archive = capture.vehicle.can_archive()
                && !history::is_demo_session(&session)
                && !session.frames.is_empty();
            let result = history::archive_session_raw_locked(
                self,
                &archive,
                &capture,
                end,
                duration,
                &session,
                debug_col.as_deref(),
            );
            let mut recorder = self.recorder.lock().ok()?;
            match result {
                Ok(()) => {
                    recorder.pending_save = None;
                    if will_archive {
                        archived_id = Some(capture.id);
                    }
                }
                Err(error) => {
                    if let Some(pending) = &mut recorder.pending_save {
                        pending.error = Some(error.clone());
                    }
                    status.history_error = Some(error);
                }
            }
        }
        Some((status, archived_id))
    }

    fn stop_active_recording(&self, app: &AppHandle) {
        // A changed link can point to a different vehicle. Only a voluntary
        // stop can accept outstanding diagnostic reads on the same link.
        if let Ok(mut scope) = self.recording_scope.lock() {
            scope.clear();
        }
        if let Some((status, archived_id)) = self.finish_recording_outcome(None) {
            if status.history_error.is_none()
                && let Some(id) = archived_id
            {
                self.enqueue_recording(id);
            }
            let _ = app.emit("recording-status", status);
        }
    }

    fn enqueue_recording(&self, recording_id: String) {
        let Ok(_archive) = self.history_io.lock() else {
            return;
        };
        if history::has_raw_recording(self, &recording_id) {
            let Ok(recorder) = self.recorder.lock() else {
                return;
            };
            let session = recorder
                .last_capture
                .as_ref()
                .filter(|(capture, _, _)| capture.id == recording_id)
                .and_then(|_| recorder.last.clone());
            self.postprocess
                .enqueue(&self.protected_sources, recording_id, session);
        }
    }
}

fn check_connection_attempt(cancelled: &AtomicBool) -> Result<(), ObdError> {
    if cancelled.load(Ordering::Relaxed) {
        Err(ObdError::NotConnected)
    } else {
        Ok(())
    }
}

/// Runs blocking work off the async runtime.
pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> CmdResult<T> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| CmdError::other("internal", e))?
}

/// Check the connection when selecting the worker, and the physical link
/// when the job actually runs. A reconnect can reuse the same worker.
async fn on_current_link<T, F>(
    state: &State<'_, AppState>,
    connection_id: u64,
    link_revision: u64,
    f: F,
) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut Elm327) -> Result<T, ObdError> + Send + 'static,
{
    let revision = Arc::clone(&state.link_revision);
    on_worker_for(state, Some(connection_id), move |elm| {
        with_link_revision(&revision, link_revision, || f(elm))
    })
    .await
}

fn with_link_revision<T>(
    revision: &AtomicU64,
    expected: u64,
    run: impl FnOnce() -> Result<T, ObdError>,
) -> Result<T, ObdError> {
    if revision.load(Ordering::Acquire) != expected {
        return Err(ObdError::NotConnected);
    }
    run()
}

async fn on_worker_for<T, F>(
    state: &State<'_, AppState>,
    connection_id: Option<u64>,
    f: F,
) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut Elm327) -> Result<T, ObdError> + Send + 'static,
{
    on_worker_job(state, connection_id, false, f).await
}

async fn on_worker_job<T, F>(
    state: &State<'_, AppState>,
    connection_id: Option<u64>,
    interrupts_live: bool,
    f: F,
) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut Elm327) -> Result<T, ObdError> + Send + 'static,
{
    const QUEUED: u8 = 0;
    const RUNNING: u8 = 1;
    const EXPIRED: u8 = 2;
    let deadline = Instant::now() + Duration::from_secs(90);
    let phase = Arc::new(AtomicU8::new(QUEUED));
    let rx = {
        let guard = lock_or_err(&state.worker, "worker")?;
        let w = guard
            .as_ref()
            .filter(|worker| connection_id.is_none_or(|id| worker.connection_id == id))
            .ok_or(ObdError::NotConnected)?;
        // Hand the job over now; wait for the answer without holding the lock.
        let (tx, rx) = std::sync::mpsc::channel();
        let job_phase = phase.clone();
        w.call_async(interrupts_live, move |elm| {
            struct DeadlineGuard<'a>(&'a mut Elm327);
            impl Drop for DeadlineGuard<'_> {
                fn drop(&mut self) {
                    self.0.set_deadline(None);
                }
            }
            if Instant::now() >= deadline
                || job_phase
                    .compare_exchange(QUEUED, RUNNING, Ordering::Relaxed, Ordering::Relaxed)
                    .is_err()
            {
                let _ = tx.send(Err(ObdError::Timeout));
                return;
            }
            elm.set_deadline(Some(deadline));
            let guard = DeadlineGuard(elm);
            let _ = tx.send(f(guard.0));
        })?;
        rx
    };
    blocking(move || {
        use std::sync::mpsc::RecvTimeoutError;
        let result = match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(result) => result,
            Err(RecvTimeoutError::Disconnected) => Err(ObdError::NotConnected),
            Err(RecvTimeoutError::Timeout) => {
                match phase.compare_exchange(QUEUED, EXPIRED, Ordering::Relaxed, Ordering::Relaxed)
                {
                    Ok(_) => Err(ObdError::Timeout),
                    // An operation already on the wire can still succeed. Wait
                    // for its actual result, especially when clearing codes.
                    Err(_) => rx.recv().unwrap_or(Err(ObdError::NotConnected)),
                }
            }
        };
        result.map_err(CmdError::from)
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    version: String,
    /// Folder beside the program holding the data (portable version).
    portable_data: Option<String>,
}

/// Data folder of the portable version, decided once at start-up.
struct PortableData(Option<std::path::PathBuf>);

#[tauri::command]
fn app_info(portable: State<'_, PortableData>) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION").into(),
        portable_data: portable.0.as_ref().map(|p| p.display().to_string()),
    }
}

/// Keeps the screen on while reading, recording or showing the HUD. A sync
/// command runs on the main thread, which lives as long as the program: the
/// Windows request is tied to the thread that makes it.
#[tauri::command]
fn keep_awake(on: bool) {
    portable::keep_awake(on);
}

/// Async (off the window's thread): listing ports reads the registry and
/// can take a while on a PC with many Bluetooth or virtual ports.
#[tauri::command]
async fn list_ports() -> CmdResult<Vec<PortInfo>> {
    blocking(|| {
        let ports = obd_core::transport::serial::list_ports();
        if debug::on() {
            debug::link(
                "ports found",
                Some(serde_json::json!({"count": ports.len()})),
            );
        }
        Ok(ports)
    })
    .await
}

/// Scans for Bluetooth LE devices for a few seconds.
#[tauri::command]
async fn scan_ble(seconds: Option<u64>) -> CmdResult<Vec<obd_core::transport::ble::BleDevice>> {
    let secs = seconds.unwrap_or(5).clamp(2, 20);
    blocking(move || {
        let found = obd_core::transport::ble::scan(Duration::from_secs(secs));
        if debug::on() {
            match &found {
                Ok(list) => debug::link(
                    "Bluetooth LE devices found",
                    Some(serde_json::json!({"count": list.len()})),
                ),
                Err(e) => debug::error(&format!("Bluetooth LE scan failed: {e}"), None),
            }
        }
        Ok(found?)
    })
    .await
}

#[tauri::command]
fn pid_catalog() -> Vec<PidMeta> {
    pid::catalog()
}

/// Car models with manufacturer parameters (OBDb data, see obd_core::maker).
#[tauri::command]
fn maker_models() -> Vec<obd_core::maker::ModelInfo> {
    obd_core::maker::models()
}

/// Manufacturer parameters of a model, for its model year when known.
#[tauri::command]
fn maker_params(
    model: String,
    year: Option<u16>,
    lang: String,
) -> Vec<obd_core::maker::MakerParam> {
    obd_core::maker::params(&model, year, &lang)
}

/// Size of the bundled databases, for the Documentation screen.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DataInfo {
    dtc: DtcStats,
    wmis: usize,
}

#[tauri::command]
fn data_info() -> DataInfo {
    DataInfo {
        dtc: dtc::stats(),
        wmis: vin::wmi_count(),
    }
}

#[tauri::command]
fn describe_dtc(state: State<'_, AppState>, code: String, lang: String) -> DtcInfo {
    let vin = state.identity.lock().ok().and_then(|id| id.vin.clone());
    describe_for(&code, &lang, brand_of(vin.as_deref()))
}

/// Brand table for manufacturer-specific codes, found through the VIN.
pub(crate) fn brand_of(vin: Option<&str>) -> Option<&'static str> {
    let info = decode_vin(vin?, current_year());
    brand_from_manufacturer(info.manufacturer.as_deref()?)
}

/// The default size (1280×820) is taller than the work area of a 1366×768
/// notebook at 100% or a Full HD one at 150% (1280×688 after the taskbar).
/// There the window opens maximized instead of going past the taskbar.
fn fit_to_work_area(window: &tauri::WebviewWindow) {
    let (Ok(Some(monitor)), Ok(outer)) = (window.current_monitor(), window.outer_size()) else {
        return;
    };
    let area = monitor.work_area().size;
    if outer.width > area.width || outer.height > area.height {
        let _ = window.maximize();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if portable::webview_missing() {
        portable::alert("OBD2 Scanner", portable::WEBVIEW_MISSING);
        return;
    }
    let portable_data = portable::data_dir();
    debug::install_panic_hook();
    let builder = tauri::Builder::default();
    // A second copy of the program would fight over the adapter and the
    // history folder: opening it again only brings the first window to the
    // front. Must be the first plugin.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        if let Some(window) = app
            .webview_windows()
            .values()
            .find(|w| w.is_visible().unwrap_or(false) && !w.label().starts_with("pdf-"))
        {
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }));
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState::default())
        .manage(PortableData(portable_data.clone()))
        // The main window is created here rather than from tauri.conf.json
        // ("create": false) so the portable version can keep its data beside
        // the program.
        .setup(move |app| {
            let config = app
                .config()
                .app
                .windows
                .first()
                .cloned()
                .ok_or("no window in tauri.conf.json")?;
            // Safety copy of recordings: in the portable folder or the
            // program's data folder in the user's Windows profile.
            let data_dir = match &portable_data {
                Some(dir) => Some(dir.clone()),
                None => app.path().app_local_data_dir().ok(),
            };
            pdf::clean_leftovers(data_dir.as_deref(), &std::env::temp_dir());
            if let Some(dir) = data_dir {
                let state = app.state::<AppState>();
                let cfg = AppConfig::load(&dir);
                *lock_for_teardown(&state.privacy) = cfg.privacy;
                *lock_for_teardown(&state.data_dir) = Some(dir.clone());
                let debug_dir = dir.join(obd_ai::debug::DIR);
                // Temporary files a crash left in the debug folder (history has its own sweep).
                files::sweep_temp(&debug_dir, 2);
                *lock_for_teardown(&state.debug_dir) = Some(debug_dir);
                let _ = state.history_dir.set(dir.join(history::DIR));
            }
            debug::start_if_on(app.handle());
            postprocess::start(app.handle())?;
            let mut window = tauri::WebviewWindowBuilder::from_config(app.handle(), &config)?;
            if let Some(dir) = portable_data {
                window = window.data_directory(dir);
            }
            fit_to_work_area(&window.build()?);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_info,
            keep_awake,
            list_ports,
            scan_ble,
            pid_catalog,
            maker_models,
            maker_params,
            data_info,
            describe_dtc,
            connect,
            retry_vehicle,
            disconnect,
            set_live,
            performance_event,
            read_dtcs,
            clear_dtcs,
            read_freeze_frame,
            read_freeze_parameters,
            read_readiness,
            read_mode06,
            read_vehicle_parameters,
            check_maker_parameters,
            read_pids,
            test_adapter,
            set_link_optimization,
            test_link_speed,
            cancel_link_test,
            scan_ecus,
            read_vehicle_info,
            send_raw,
            restore_adapter,
            start_recording,
            set_recording_suspended,
            stop_recording,
            add_mark,
            record_alert_event,
            add_recording_diagnostics,
            finish_recording_diagnostics,
            postprocess::request_close,
            postprocess::resolve_close,
            recording_report,
            recording_file_identity,
            get_recording_status,
            get_privacy,
            set_privacy,
            history::history_list,
            history::history_overview,
            history::history_delete,
            history::history_reveal_path,
            history::history_save,
            history::history_unsave,
            history::history_add_annotation,
            history::history_retry_processing,
            history::history_read_analysis,
            history::history_export_analysis,
            history::history_load_recording,
            history::history_read_report,
            history::history_export,
            history::history_export_excerpt,
            history::history_rename_profile,
            history::history_remove_profile_data,
            export_last_excerpt,
            files::pick_recording,
            files::pick_export,
            files::load_session,
            files::session_page,
            files::cancel_session_load,
            interpret_frames,
            example::example_recording,
            example::example_report,
            save_file,
            save_text,
            pdf::save_report_pdf,
            debug::debug_status,
            debug::debug_history_vehicle,
            debug::debug_set,
            debug::debug_events,
            debug::debug_context,
            debug::debug_export,
            debug::debug_delete,
        ])
        .build(tauri::generate_context!())
        .expect("error while running the application")
        .run(|app, event| {
            // Closing: stop polling/adapter cleanly and flush the debug diary.
            if let tauri::RunEvent::Exit = event {
                let state = app.state::<AppState>();
                state.begin_exit_cleanup();
                state.close_connection(app);
                let _ = debug::stop(&state);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_connection_change_invalidates_the_previous_attempt() {
        let state = AppState::default();
        let opening = state.begin_connection_change();
        assert!(check_connection_attempt(&opening).is_ok());
        let disconnecting = state.begin_connection_change();
        let opening_again = state.begin_connection_change();
        assert!(matches!(
            check_connection_attempt(&opening),
            Err(ObdError::NotConnected)
        ));
        assert!(matches!(
            check_connection_attempt(&disconnecting),
            Err(ObdError::NotConnected)
        ));
        assert!(check_connection_attempt(&opening_again).is_ok());
    }

    #[test]
    fn window_writes_only_the_file_types_it_saves() {
        let dir = std::env::temp_dir();
        let ok = |name: &str, ext: &[&str]| {
            files::local_file(&dir.join(name).to_string_lossy(), ext).is_ok()
        };
        assert!(ok("relatorio.html", &["html"]));
        assert!(ok("GRAFICO.PNG", &["png"]));
        // Programs, scripts, settings and names without a type are refused.
        for bad in ["virus.exe", "start.bat", "x.ps1", "prefs", "a.csv.lnk"] {
            assert!(!ok(bad, &["csv", "html", "png"]), "{bad}");
        }
        // Only a full path, as the save window gives.
        assert!(files::local_file("relatorio.html", &["html"]).is_err());
        assert!(files::local_file(r"\\servidor\pasta\x.html", &["html"]).is_err());
        assert!(!ok("portable.txt", &["txt"]));
    }

    #[test]
    fn a_recording_from_a_newer_format_is_refused_with_a_reason() {
        let mut session = Session::default();
        session.format_version = obd_core::session::FORMAT_VERSION;
        assert!(check_format_version(&session).is_ok());
        session.format_version += 1;
        let error = check_format_version(&session).unwrap_err();
        assert_eq!(error.code, "file_damaged");
        assert!(error.message.contains("newer version"));
    }

    #[test]
    fn a_report_for_a_specific_recording_never_takes_a_newer_recording() {
        let state = AppState::default();
        let record = |adapter: &str| {
            let mut recorder = state.recorder.lock().unwrap();
            recorder.start(
                Session {
                    adapter: adapter.into(),
                    ..Default::default()
                },
                history::HistoryVehicle::default(),
            );
            let id = recorder.active_id().unwrap().to_owned();
            recorder.push(
                obd_core::session::Frame {
                    values: [("rpm", 1000.0)].into(),
                    ..Default::default()
                },
                std::time::Instant::now(),
            );
            recorder.stop();
            id
        };

        let test_drive = record("Test drive");
        assert_eq!(
            last_recording(&state, Some(&test_drive)).unwrap().adapter,
            "Test drive"
        );
        let newer = record("Newer recording");
        assert!(last_recording(&state, Some(&test_drive)).is_err());
        assert_eq!(
            last_recording(&state, Some(&newer)).unwrap().adapter,
            "Newer recording"
        );
        assert_eq!(
            last_recording(&state, None).unwrap().adapter,
            "Newer recording"
        );
    }

    #[test]
    fn write_recording_streams_json_and_csv_matching_in_memory_output() {
        let dir = std::env::temp_dir().join(format!("obd2-stream-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let session = Session {
            pids: vec![PidMeta {
                key: "coolant_temp".into(),
                pid: 0x05,
                unit: "°C".into(),
                min: -40.0,
                max: 215.0,
                category: obd_core::pid::PidCategory::Engine,
            }],
            marks: vec![400],
            frames: vec![
                obd_core::session::Frame {
                    t_ms: 0,
                    values: [("coolant_temp", 82.5)].into(),
                    ..Default::default()
                },
                obd_core::session::Frame {
                    t_ms: 500,
                    values: [("coolant_temp", 83.25), ("custom", 1.5)].into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let json_path = dir.join("out.json");
        write_recording(
            &AppState {
                privacy: std::sync::Mutex::new(obd_ai::Privacy::Full),
                ..Default::default()
            },
            &session,
            "json",
            &json_path,
            &Default::default(),
            crate::files::ExportPolicy::initial(obd_ai::Privacy::Full),
            true,
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&json_path).unwrap(),
            session.try_to_json().unwrap()
        );

        let csv_path = dir.join("out.csv");
        write_recording(
            &AppState::default(),
            &session,
            "csv",
            &csv_path,
            &Default::default(),
            crate::files::ExportPolicy::initial(obd_ai::Privacy::Private),
            true,
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&csv_path).unwrap(),
            format!("\u{FEFF}{}", session.to_csv(CsvStyle::Standard))
        );

        let csv_br_path = dir.join("out-br.csv");
        write_recording(
            &AppState::default(),
            &session,
            "csv_br",
            &csv_br_path,
            &Default::default(),
            crate::files::ExportPolicy::initial(obd_ai::Privacy::Private),
            true,
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&csv_br_path).unwrap(),
            format!("\u{FEFF}{}", session.to_csv(CsvStyle::ExcelBr))
        );

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn private_recording_json_hides_the_vin_and_still_opens() {
        let vin = "9BGKS48U0NG123456";
        let session = Session {
            adapter: "Carro do Samuel".into(),
            vehicle: obd_core::elm327::VehicleIdentity {
                vin: Some(vin.into()),
                calibration_id: Some("12345678".into()),
                ..Default::default()
            },
            pids: vec![PidMeta {
                key: "coolant_temp".into(),
                pid: 0x05,
                unit: "°C".into(),
                min: -40.0,
                max: 215.0,
                category: obd_core::pid::PidCategory::Engine,
            }],
            frames: vec![obd_core::session::Frame {
                t_ms: 0,
                values: [("coolant_temp", 82.5)].into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let vehicle = history::HistoryVehicle {
            vin: Some(vin.into()),
            profile_name: Some("Carro do Samuel".into()),
            ..Default::default()
        };
        let private = recording_json(&session, &vehicle, obd_ai::Privacy::Private, true)
            .unwrap()
            .to_string();
        assert!(!private.contains(vin) && !private.contains("NG123456"));
        assert!(!private.contains("Samuel"));
        let opened = Session::from_json(&private).unwrap();
        assert_eq!(opened.frames, session.frames);
        assert_eq!(opened.vehicle.vin, None);
        assert_eq!(opened.pids.len(), 1);
        let full = recording_json(&session, &vehicle, obd_ai::Privacy::Full, true)
            .unwrap()
            .to_string();
        assert!(full.contains(vin));
    }

    #[test]
    fn save_file_and_save_text_are_blocked_in_demo_mode() {
        let state = AppState::default();
        *state.adapter.lock().unwrap() = Some(AdapterInfo {
            transport: "Demo".into(),
            ..Default::default()
        });
        let png = std::env::temp_dir()
            .join("demo-chart.png")
            .to_string_lossy()
            .into_owned();
        let html = std::env::temp_dir()
            .join("demo-report.html")
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            prepare_save(&state, &png, &["png"]).unwrap_err().code,
            "demo_artifact"
        );
        assert_eq!(
            prepare_save(&state, &html, &["html", "csv", "json"])
                .unwrap_err()
                .code,
            "demo_artifact"
        );
    }

    #[test]
    fn excerpt_export_slices_formats_losslessly_and_blocks_demo() {
        let dir = std::env::temp_dir().join(format!("obd2-excerpt-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let session = Session {
            format_version: obd_core::session::FORMAT_VERSION,
            started_at_unix_ms: 10_000,
            adapter: "ELM327 (USB)".into(),
            pids: vec![PidMeta {
                key: "rpm".into(),
                pid: 0x0C,
                unit: "rpm".into(),
                min: 0.0,
                max: 8000.0,
                category: obd_core::pid::PidCategory::Engine,
            }],
            marks: vec![1_500],
            frames: vec![
                obd_core::session::Frame {
                    t_ms: 500,
                    values: [("rpm", 700.0)].into(),
                    ..Default::default()
                },
                obd_core::session::Frame {
                    t_ms: 1_000,
                    values: [("rpm", 1000.0)].into(),
                    sources: [("rpm", 2024.0)].into(),
                    ..Default::default()
                },
                obd_core::session::Frame {
                    t_ms: 2_000,
                    values: [("rpm", 1500.0)].into(),
                    sources: [("rpm", 2024.0)].into(),
                    ..Default::default()
                },
                obd_core::session::Frame {
                    t_ms: 3_000,
                    values: [("rpm", 2000.0)].into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let vehicle = history::HistoryVehicle::default();

        let rebased = session.slice(1_000, 2_000, false);
        let json_path = dir.join("excerpt.json");
        write_excerpt(
            &AppState::default(),
            &rebased,
            &vehicle,
            "json",
            &json_path,
            crate::files::ExportPolicy::initial(obd_ai::Privacy::Private),
            true,
        )
        .unwrap();
        let opened = read_session(&json_path).unwrap();
        assert_eq!(opened.started_at_unix_ms, 11_000);
        assert_eq!(opened.frames.len(), 2);
        assert_eq!(opened.frames[0].t_ms, 0);
        assert_eq!(opened.frames[0].sources["rpm"], 2024.0);
        assert_eq!(opened.frames[1].t_ms, 1_000);
        assert_eq!(opened.marks, vec![500]);

        let preserved = session.slice(1_000, 2_000, true);
        let csv_path = dir.join("excerpt.csv");
        write_excerpt(
            &AppState::default(),
            &preserved,
            &vehicle,
            "csv_br",
            &csv_path,
            crate::files::ExportPolicy::initial(obd_ai::Privacy::Private),
            true,
        )
        .unwrap();
        let csv = std::fs::read_to_string(&csv_path).unwrap();
        assert!(csv.contains("1;1000;"));
        assert!(csv.contains("2;1500"));

        let md_path = dir.join("excerpt.md");
        write_excerpt(
            &AppState::default(),
            &rebased,
            &vehicle,
            "md",
            &md_path,
            crate::files::ExportPolicy::initial(obd_ai::Privacy::Private),
            true,
        )
        .unwrap();
        let md = std::fs::read_to_string(&md_path).unwrap();
        assert!(md.contains("COMPLETO"));
        assert!(md.contains("B000"));

        // P18: demo state is blocked from exporting.
        let demo_state = AppState::default();
        *demo_state.adapter.lock().unwrap() = Some(AdapterInfo {
            transport: "Demo".into(),
            ..Default::default()
        });
        assert_eq!(
            check_not_demo_export(&demo_state).unwrap_err().code,
            "demo_artifact"
        );

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn app_config_defaults_to_private_and_persists_changes() {
        let dir = std::env::temp_dir().join(format!("obd2-cfg-{}", uuid::Uuid::new_v4()));
        assert_eq!(AppConfig::load(&dir), AppConfig::default());
        assert_eq!(AppConfig::load(&dir).privacy, obd_ai::Privacy::Private);
        let cfg = AppConfig {
            privacy: obd_ai::Privacy::Full,
        };
        cfg.save(&dir).unwrap();
        assert_eq!(AppConfig::load(&dir), cfg);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn finish_recording_synthetic_real_car_flow_archives_passo1_and_passo2_without_deadlocking() {
        let dir = std::env::temp_dir().join(format!("obd2-stop-flow-{}", uuid::Uuid::new_v4()));
        let history_root = dir.join(history::DIR);
        let state = AppState::default();
        *state.data_dir.lock().unwrap() = Some(dir.clone());
        let _ = state.history_dir.set(history_root.clone());
        *state.adapter.lock().unwrap() = Some(AdapterInfo {
            version: "ELM327 v1.5".into(),
            protocol: "ISO 15765-4 (CAN 11/500)".into(),
            transport: "USB (COM4)".into(),
            ..Default::default()
        });
        let vin = "9BWAB45UXRT000123".to_owned();
        *state.identity.lock().unwrap() = VehicleIdentity {
            vin: Some(vin.clone()),
            ..Default::default()
        };

        let vehicle = history::HistoryVehicle {
            vin: Some(vin.clone()),
            profile_id: Some("onix-2022".into()),
            profile_name: Some("Meu Onix".into()),
            time_zone: Some("America/Sao_Paulo".into()),
            demo: false,
            ..Default::default()
        };
        let id = {
            let mut recorder = state.recorder.lock().unwrap();
            let mut template = session_template(&state);
            template.pids = vec![PidMeta {
                key: "rpm".into(),
                pid: 0x0C,
                unit: "rpm".into(),
                min: 0.0,
                max: 8000.0,
                category: obd_core::pid::PidCategory::Engine,
            }];
            recorder.start(template, vehicle);
            let id = recorder.active_id().unwrap().to_owned();
            let t0 = std::time::Instant::now();
            recorder.push(
                obd_core::session::Frame {
                    values: [
                        ("rpm", 820.0),
                        ("coolant_temp", 88.0),
                        ("battery_voltage", 14.1),
                    ]
                    .into(),
                    ..Default::default()
                },
                t0,
            );
            recorder.push(
                obd_core::session::Frame {
                    values: [("rpm", 2150.0), ("coolant_temp", 89.0), ("speed", 42.0)].into(),
                    ..Default::default()
                },
                t0,
            );
            recorder.mark();
            recorder.event("alert", "coolant_temp");
            id
        };

        // Regression check for the history_io self-deadlock on real-car stop.
        let status = state
            .finish_recording(Some(&id))
            .expect("finish_recording must return status for matching active recording");
        assert!(!status.recording);
        assert_eq!(status.last_id.as_deref(), Some(id.as_str()));
        assert_eq!(status.last_frames, 2);
        assert!(status.history_error.is_none(), "{:?}", status.history_error);

        let session_dir = history_root.join(&id);
        assert!(session_dir.join(history::SESSION_FILE).is_file());
        assert!(session_dir.join(history::META_FILE).is_file());

        // Simulate end diagnostics arriving right after stop.
        let end_snap = obd_core::session::Snapshot {
            moment: Some(obd_core::session::DiagnosticMoment::End),
            dtcs: Some(serde_json::json!({ "stored": [], "pending": [], "permanent": [] })),
            ..Default::default()
        };
        assert!(history::append_diagnostics(&state, &id, end_snap, false).unwrap());

        // Run Passo 2 derived build in Private mode (default).
        let session = state.recorder.lock().unwrap().last.clone().unwrap();
        history::build_derived_artifacts(
            &state,
            &id,
            Some(&session),
            obd_ai::Privacy::Private,
            true,
            |_| {},
        )
        .unwrap();
        assert!(session_dir.join(history::REPORT_FILE).is_file());
        let direct_md = std::fs::read_to_string(session_dir.join(history::DIRECT_MD_FILE)).unwrap();
        assert!(!direct_md.contains(&vin));
        assert!(!direct_md.contains("Meu Onix"));
        assert!(!direct_md.contains("def decode_"));
        assert!(!session_dir.join("COMPLETO_CODIGO.md").exists());

        // P18: Demo capture must leave zero artifacts on disk even through finish_recording.
        *state.adapter.lock().unwrap() = Some(AdapterInfo {
            transport: "Demo".into(),
            ..Default::default()
        });
        let demo_id = {
            let mut recorder = state.recorder.lock().unwrap();
            let mut demo_tpl = session_template(&state);
            demo_tpl.adapter = "ELM327 (Demo)".into();
            recorder.start(
                demo_tpl,
                history::HistoryVehicle {
                    profile_id: Some("onix-2022".into()),
                    demo: true,
                    ..Default::default()
                },
            );
            let did = recorder.active_id().unwrap().to_owned();
            recorder.push(
                obd_core::session::Frame {
                    values: [("rpm", 900.0)].into(),
                    ..Default::default()
                },
                std::time::Instant::now(),
            );
            did
        };
        let demo_status = state.finish_recording(Some(&demo_id)).unwrap();
        assert!(demo_status.history_error.is_none());
        assert!(!history_root.join(&demo_id).exists());

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stopping_zero_frame_recording_does_not_re_enqueue_previous_recording() {
        let dir = std::env::temp_dir().join(format!("obd2-zero-frame-{}", uuid::Uuid::new_v4()));
        let history_root = dir.join(history::DIR);
        let state = AppState::default();
        let _ = state.history_dir.set(history_root.clone());
        *state.adapter.lock().unwrap() = Some(AdapterInfo {
            version: "ELM327 v1.5".into(),
            transport: "USB (COM4)".into(),
            ..Default::default()
        });
        let vehicle = history::HistoryVehicle {
            profile_id: Some("car-1".into()),
            demo: false,
            ..Default::default()
        };

        // First recording with 1 frame -> archived_id is Some(first_id).
        let first_id = {
            let mut r = state.recorder.lock().unwrap();
            r.start(session_template(&state), vehicle.clone());
            let id = r.active_id().unwrap().to_owned();
            r.push(
                obd_core::session::Frame {
                    values: [("rpm", 900.0)].into(),
                    ..Default::default()
                },
                std::time::Instant::now(),
            );
            id
        };
        let (status1, archived1) = state.finish_recording_outcome(None).unwrap();
        assert_eq!(status1.last_id.as_deref(), Some(first_id.as_str()));
        assert_eq!(archived1.as_deref(), Some(first_id.as_str()));

        // Second recording with 0 frames -> keeps previous last_id, but archived_id MUST be None!
        {
            let mut r = state.recorder.lock().unwrap();
            r.start(session_template(&state), vehicle);
        }
        let (status2, archived2) = state.finish_recording_outcome(None).unwrap();
        assert_eq!(status2.last_id.as_deref(), Some(first_id.as_str()));
        assert_eq!(archived2, None);

        std::fs::remove_dir_all(dir).unwrap();
    }

    fn poison<T: Send + 'static>(mutex: Arc<Mutex<T>>) {
        let _ = std::thread::spawn(move || {
            let _guard = mutex.lock().unwrap();
            panic!("intentional poison for test");
        })
        .join();
    }

    #[test]
    fn queued_command_checks_revision_before_touching_the_adapter() {
        let state = AppState::default();
        let queued = Arc::clone(&state.link_revision);
        assert_eq!(with_link_revision(&queued, 0, || Ok(42)).unwrap(), 42);
        state.link_revision.fetch_add(1, Ordering::AcqRel);
        assert!(matches!(
            with_link_revision::<()>(&queued, 0, || panic!("stale command executed")),
            Err(ObdError::NotConnected)
        ));
    }

    #[test]
    fn lock_or_err_returns_state_error_when_poisoned() {
        let m = Arc::new(Mutex::new(42u32));
        assert_eq!(*lock_or_err(&m, "counter").unwrap(), 42);
        poison(m.clone());
        let err = lock_or_err(&m, "counter").unwrap_err();
        assert_eq!(err.code, "state");
        assert!(err.message.contains("counter"));
    }

    #[test]
    fn poisoned_app_state_fails_closed_for_privacy_demo_and_worker() {
        fn poison_in_place<T>(m: &Mutex<T>) {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _g = m.lock().unwrap();
                panic!("intentional poison for test");
            }));
        }
        let state = AppState::default();
        *state.privacy.lock().unwrap() = obd_ai::Privacy::Full;
        poison_in_place(&state.privacy);
        poison_in_place(&state.adapter);
        poison_in_place(&state.worker);
        poison_in_place(&state.connection_attempt);

        assert_eq!(state.privacy(), obd_ai::Privacy::Private);
        assert!(state.is_demo());
        assert!(state.active_recording_gate(None).is_none());
        assert!(state.begin_connection_change_if_open().is_err());
    }
}
