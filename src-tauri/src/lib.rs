//! Tauri application: exposes the obd-core features to the user interface.
//!
//! Every `#[tauri::command]` below can be called from TypeScript with
//! `invoke("name", {...})` (see `src/api.ts`). Long operations run on a
//! blocking thread so the window never freezes.

mod analysis_export;
mod debug;
mod files;
mod history;
mod pdf;
mod portable;
mod postprocess;
mod recorder;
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

use recorder::Recorder;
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
    link_revision: AtomicU64,
    optimization_update: AtomicU64,
    file_grants: Mutex<files::FileGrants>,
    session_load_io: Mutex<()>,
    transfers: Mutex<files::Transfers>,
    recorder: Arc<Mutex<Recorder>>,
    recording_scope: Mutex<std::collections::VecDeque<(String, Arc<AtomicBool>)>>,
    history_dir: OnceLock<std::path::PathBuf>,
    history_io: Mutex<()>,
    adapter: Mutex<Option<AdapterInfo>>,
    identity: Mutex<VehicleIdentity>,
    /// Language of the UI, used when describing newly detected faults/freeze frames.
    lang: AppLang,
    /// The AT terminal sent a command that may have changed the adapter's
    /// setup (headers, protocol, reset...): set it up again on leaving.
    terminal_changed_setup: AtomicBool,
    /// Set by the person to stop "Test my connection" (see optimize.rs).
    link_test_cancel: AtomicBool,
    link_test_running: AtomicBool,
    /// Root app data directory (`config.json` lives here); `None` in headless tests.
    data_dir: Mutex<Option<std::path::PathBuf>>,
    /// Global privacy preference persisted in `<data_dir>/config.json`.
    privacy: Mutex<obd_ai::Privacy>,
    /// Folder of the debug mode diary (see debug.rs); `None` = no data folder.
    debug_dir: Mutex<Option<std::path::PathBuf>>,
    /// Background post-processing queue and graceful shutdown coordinator.
    postprocess: postprocess::PostprocessState,
}

impl AppState {
    pub(crate) fn privacy(&self) -> obd_ai::Privacy {
        *self.privacy.lock().unwrap()
    }

    pub(crate) fn portuguese(&self) -> bool {
        self.lang.0.lock().unwrap().starts_with("pt")
    }

    fn begin_connection_change(&self) -> Arc<AtomicBool> {
        let mut current = self.connection_attempt.lock().unwrap();
        current.store(true, Ordering::Relaxed);
        let next = Arc::new(AtomicBool::new(false));
        *current = next.clone();
        next
    }

    fn close_connection(&self, app: &AppHandle) {
        let old = self.worker.lock().unwrap().take();
        debug::suspend_vehicle_capture(self);
        drop(old);
        self.stop_active_recording(app);
        *self.adapter.lock().unwrap() = None;
        *self.identity.lock().unwrap() = VehicleIdentity::default();
        self.terminal_changed_setup.store(false, Ordering::Relaxed);
    }

    fn is_demo(&self) -> bool {
        self.adapter
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|adapter| adapter.transport.starts_with("Demo"))
    }

    fn finish_recording(&self, expected: Option<&str>) -> Option<RecordingStatus> {
        // Order the initial archive and any late diagnostics, but release the
        // live recorder before streaming large sessions to disk.
        let archive = self.history_io.lock().unwrap();
        let (mut status, finished, debug_col) = {
            let mut recorder = self.recorder.lock().unwrap();
            let id = recorder.active_id()?.to_owned();
            if expected.is_some_and(|expected| expected != id) {
                return None;
            }
            recorder.stop();
            let debug_col = debug::finish_recording(&id);
            let status = recording_status(&recorder);
            let finished = recorder
                .last_capture
                .as_ref()
                .filter(|(capture, _, _)| capture.id == id)
                .and_then(|meta| recorder.last.clone().map(|session| (meta.clone(), session)));
            (status, finished, debug_col)
        };
        if let Some(((capture, end, duration), session)) = finished {
            if let Err(error) = history::archive_session_raw_locked(
                self,
                &archive,
                &capture,
                end,
                duration,
                &session,
                debug_col.as_deref(),
            ) {
                status.history_error = Some(error);
            }
        }
        Some(status)
    }

    fn stop_active_recording(&self, app: &AppHandle) {
        // A changed link can point to a different vehicle. Only a voluntary
        // stop can accept outstanding diagnostic reads on the same link.
        self.recording_scope.lock().unwrap().clear();
        if let Some(status) = self.finish_recording(None) {
            if let Some(id) = status.last_id.clone() {
                let session = self.recorder.lock().ok().and_then(|r| r.last.clone());
                self.postprocess.enqueue(id, session);
            }
            let _ = app.emit("recording-status", status);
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

/// Runs `f` on the connection worker.
async fn on_worker<T, F>(state: &State<'_, AppState>, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut Elm327) -> Result<T, ObdError> + Send + 'static,
{
    on_worker_for(state, None, f).await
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
        let guard = state.worker.lock().unwrap();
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
            debug::link("ports found", serde_json::to_value(&ports).ok());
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
                    serde_json::to_value(list).ok(),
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
    let vin = state.identity.lock().unwrap().vin.clone();
    describe_for(&code, &lang, brand_of(vin.as_deref()))
}

/// Brand table for manufacturer-specific codes, found through the VIN.
pub(crate) fn brand_of(vin: Option<&str>) -> Option<&'static str> {
    let info = decode_vin(vin?, current_year());
    brand_from_manufacturer(info.manufacturer.as_deref()?)
}

/// VIN known from an earlier read, or read now (cheap, once per connection).
fn ensure_vin(elm: &mut Elm327, known: Option<String>) -> Option<String> {
    let vin = known.or_else(|| elm.read_vin());
    if let Some(v) = &vin
        && !elm.info.transport.starts_with("Demo")
    {
        debug::DIARY.add_vin(v);
    }
    vin
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ConnectRequest {
    target: ConnectionTarget,
    connection_id: u64,
    #[serde(default)]
    config: ElmConfig,
    /// Demo only: imitate a quirky clone adapter.
    #[serde(default)]
    demo_quirky: bool,
    /// Reopen the connection by itself when it drops.
    #[serde(default)]
    auto_reconnect: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConnectResult {
    adapter: AdapterInfo,
    link_revision: u64,
    /// The adapter answered but the car did not (ignition off, wrong protocol...).
    vehicle_error: Option<CmdError>,
    /// Automatic reconnection was asked for but this serial port cannot be
    /// found again by itself: `usb_no_serial` (USB cable without a serial
    /// number, common on clones) or `not_identifiable`.
    reconnect_off: Option<&'static str>,
}

/// Step of a connection attempt, for the screen: `vehicle` means the
/// adapter answered and the program is now looking for the car.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ConnectStage {
    connection_id: u64,
    stage: &'static str,
}

/// Why automatic reconnection is off for a serial port without a stable
/// identity. Reopening a COM number that now belongs to another device
/// would read the wrong one, so the program does not guess.
fn reconnect_off_reason(port: &str) -> &'static str {
    match obd_core::transport::serial::usb_identity(port) {
        Some(id) if id.serial_number.is_none() => "usb_no_serial",
        _ => "not_identifiable",
    }
}

#[derive(Serialize, Clone)]
struct LogEvent {
    dir: LogDirection,
    text: String,
}

fn make_logger(app: &AppHandle, record_wire: bool) -> obd_core::elm327::Logger {
    let app = app.clone();
    Box::new(move |dir, text| {
        if record_wire {
            debug::elm(dir, text);
        }
        let _ = app.emit(
            "elm-log",
            LogEvent {
                dir,
                text: text.to_string(),
            },
        );
    })
}

/// Opens the transport and configures the adapter (trying several baud rates
/// on serial ports when `baud_rate` is 0).
fn open_adapter(
    req: &ConnectRequest,
    app: &AppHandle,
    deadline: Instant,
    cancelled: &Arc<AtomicBool>,
) -> CmdResult<Elm327> {
    let remaining = |max: Duration| -> Result<Duration, ObdError> {
        check_connection_attempt(cancelled)?;
        deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .map(|left| left.min(max))
            .ok_or(ObdError::Timeout)
    };
    debug::set_demo_capture(matches!(req.target, ConnectionTarget::Demo));
    if !matches!(req.target, ConnectionTarget::Demo) {
        debug::link(
            "opening adapter",
            Some(
                serde_json::json!({ "target": req.target, "config": req.config, "auto_reconnect": req.auto_reconnect }),
            ),
        );
    }
    let setup = |t: Box<dyn Transport>| -> Result<Elm327, ObdError> {
        let mut elm = Elm327::new(t, req.config.clone());
        elm.set_logger(make_logger(
            app,
            !matches!(req.target, ConnectionTarget::Demo),
        ));
        elm.set_deadline(Some(deadline));
        elm.set_cancellation(cancelled.clone());
        elm.setup_adapter()?;
        remaining(Duration::MAX)?;
        Ok(elm)
    };
    match &req.target {
        ConnectionTarget::Demo => {
            let sim = Simulator::new(SimulatorOptions {
                latency_ms: 25,
                quirky: req.demo_quirky,
                time_scale: 1.0,
                refuse_response_count: false,
            });
            Ok(setup(Box::new(sim))?)
        }
        ConnectionTarget::Tcp { host, port } => {
            let t = TcpTransport::connect(host, *port, remaining(Duration::from_secs(5))?)?;
            Ok(setup(Box::new(t))?)
        }
        ConnectionTarget::Ble { id, name } => {
            let t = obd_core::transport::ble::BleTransport::open_with_timeout(
                id,
                name,
                remaining(Duration::from_secs(15))?,
                Some(cancelled.as_ref()),
            )?;
            Ok(setup(Box::new(t))?)
        }
        ConnectionTarget::Serial { port, baud_rate } => {
            let log = |rate: u32| {
                debug::link(&format!("serial {port} @ {rate} baud"), None);
                let _ = app.emit(
                    "elm-log",
                    LogEvent {
                        dir: LogDirection::Info,
                        text: format!("{port} @ {rate}"),
                    },
                );
            };
            let retryable = |e: &ObdError| {
                matches!(
                    e,
                    ObdError::Timeout | ObdError::UnknownCommand | ObdError::Parse(_)
                )
            };
            remaining(Duration::MAX)?;
            let fixed_baud = if *baud_rate != 0 {
                Some(*baud_rate)
            } else if obd_core::transport::serial::is_bluetooth(port) {
                // On Bluetooth the COM baud rate does not matter, so probing 5
                // speeds only wastes seconds and can confuse clone radios.
                Some(COMMON_BAUD_RATES[0])
            } else {
                None
            };
            if let Some(rate) = fixed_baud {
                log(rate);
                let t = obd_core::transport::serial::SerialTransport::open(port, rate)?;
                return Ok(setup(Box::new(t))?);
            }
            // One opening: the quick speed probe runs on the same port.
            let (t, found) = obd_core::transport::serial::open_auto(port, &COMMON_BAUD_RATES)?;
            log(found.unwrap_or(COMMON_BAUD_RATES[0]));
            let mut last = match setup(Box::new(t)) {
                Ok(elm) => return Ok(elm),
                Err(e) if retryable(&e) => e,
                Err(e) => return Err(e.into()),
            };
            // No quick answer: a full ATZ at every other speed, only on a cable.
            if found.is_some() {
                return Err(last.into());
            }
            for &rate in &COMMON_BAUD_RATES[1..] {
                remaining(Duration::MAX)?;
                log(rate);
                let t = obd_core::transport::serial::SerialTransport::open(port, rate)?;
                match setup(Box::new(t)) {
                    Ok(elm) => return Ok(elm),
                    Err(e) if retryable(&e) => last = e,
                    Err(e) => return Err(e.into()),
                }
            }
            Err(last.into())
        }
    }
}

#[tauri::command]
async fn connect(
    app: AppHandle,
    state: State<'_, AppState>,
    request: ConnectRequest,
) -> CmdResult<ConnectResult> {
    request.config.validate()?;
    let cancelled = state.begin_connection_change();
    let opened = blocking(move || {
        let state = app.state::<AppState>();
        let _io = state.connection_io.lock().unwrap();
        check_connection_attempt(&cancelled)?;
        state.close_connection(&app);
        check_connection_attempt(&cancelled)?;
        let deadline = Instant::now() + Duration::from_secs(120);
        let serial = match &request.target {
            ConnectionTarget::Serial { port, .. } if request.auto_reconnect => {
                SerialIdentity::of_port(port)
            }
            _ => None,
        };
        let mut elm = open_adapter(&request, &app, deadline, &cancelled)?;
        let _ = app.emit(
            "connect-stage",
            ConnectStage {
                connection_id: request.connection_id,
                stage: "vehicle",
            },
        );
        // Quick search: a silent car is almost always the ignition still
        // off. The worker then retries on its own for a while, and "Try
        // again" (ignition on) also tries each protocol one by one.
        let vehicle_error = elm.find_vehicle().err().map(CmdError::from);
        if elm.link_lost() {
            return Err(vehicle_error.unwrap_or_else(|| CmdError::from(ObdError::NotConnected)));
        }
        let _current = state.connection_attempt.lock().unwrap();
        check_connection_attempt(&cancelled)?;
        elm.set_deadline(None);
        let adapter = elm.info.clone();
        if !matches!(request.target, ConnectionTarget::Demo) {
            debug::link(
                "connected",
                Some(serde_json::json!({ "adapter": adapter, "vehicle_error": vehicle_error })),
            );
        }
        let connection_id = request.connection_id;
        let reconnect_off = match &request.target {
            ConnectionTarget::Serial { port, .. } if request.auto_reconnect && serial.is_none() => {
                Some(reconnect_off_reason(port))
            }
            _ => None,
        };
        let reopen = (request.auto_reconnect
            && (serial.is_some() || !matches!(request.target, ConnectionTarget::Serial { .. })))
        .then(|| reopener(request, &adapter, app.clone(), serial));
        *state.adapter.lock().unwrap() = Some(adapter.clone());
        let link_revision = state.link_revision.fetch_add(1, Ordering::Relaxed) + 1;
        *state.worker.lock().unwrap() = Some(Worker::spawn(
            elm,
            vehicle_error.is_none(),
            app.clone(),
            state.recorder.clone(),
            reopen,
            cancelled,
            connection_id,
        ));
        Ok(ConnectResult {
            adapter,
            link_revision,
            vehicle_error,
            reconnect_off,
        })
    })
    .await;
    if let Err(e) = &opened
        && e.code != "not_connected"
    {
        debug::error("connection failed", serde_json::to_value(e).ok());
    }
    opened
}

/// Opens the same adapter again for automatic reconnection. A serial port
/// found by trying several speeds is reopened directly at the speed that
/// worked, and the protocol found is reused (no slow search).
fn reopener(
    mut req: ConnectRequest,
    found: &AdapterInfo,
    app: AppHandle,
    serial: Option<SerialIdentity>,
) -> worker::Reopen {
    if let ConnectionTarget::Serial { baud_rate, .. } = &mut req.target
        && *baud_rate == 0
        && let Some(rate) = found
            .transport
            .rsplit_once('@')
            .and_then(|(_, r)| r.trim().parse().ok())
    {
        *baud_rate = rate;
    }
    if let Some(known) = found.known_protocol() {
        req.config.protocol = known.to_string();
    }
    Box::new(move |deadline, cancelled, previous| {
        check_connection_attempt(&cancelled)?;
        if let Some(last_protocol) = previous.known_protocol() {
            req.config.protocol = last_protocol.to_owned();
        }
        if let (Some(identity), ConnectionTarget::Serial { port, .. }) = (&serial, &mut req.target)
        {
            *port = identity
                .find_port()
                .ok_or_else(|| ObdError::Port("port_missing", port.clone()))?;
        }
        open_adapter(&req, &app, deadline, &cancelled)
    })
}

/// Tries to reach the vehicle again (e.g. after turning the ignition on).
#[tauri::command]
async fn retry_vehicle(app: AppHandle, state: State<'_, AppState>) -> CmdResult<AdapterInfo> {
    on_worker(&state, move |elm| {
        let state = app.state::<AppState>();
        // The setup may still need restoring when the previous attempt was
        // made with the ignition off.
        if state.terminal_changed_setup.load(Ordering::Relaxed) {
            elm.reconfigure()?;
            state.terminal_changed_setup.store(false, Ordering::Relaxed);
        }
        let info = elm.connect_vehicle()?.clone();
        *state.adapter.lock().unwrap() = Some(info.clone());
        Ok(info)
    })
    .await
}

#[tauri::command]
async fn disconnect(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let cancelled = state.begin_connection_change();
    blocking(move || {
        let state = app.state::<AppState>();
        let _io = state.connection_io.lock().unwrap();
        if !cancelled.load(Ordering::Relaxed) {
            state.close_connection(&app);
        }
        Ok(())
    })
    .await
}

#[tauri::command]
fn set_live(
    state: State<'_, AppState>,
    keys: Vec<String>,
    polling: bool,
    mode: Option<worker::PollingMode>,
    connection_id: Option<u64>,
) -> CmdResult<()> {
    let guard = state.worker.lock().unwrap();
    let w = guard
        .as_ref()
        .filter(|w| connection_id.is_none_or(|id| w.connection_id == id))
        .ok_or(ObdError::NotConnected)?;
    w.set_live(keys, polling, mode.unwrap_or_default())?;
    Ok(())
}

#[tauri::command]
fn performance_event(
    state: State<'_, AppState>,
    connection_id: u64,
    recording_id: Option<String>,
    test: String,
    precise: bool,
    performance: obd_core::session::PerformanceEvent,
) {
    if !matches!(test.as_str(), "0-100" | "100-0" | "40-80" | "80-120") {
        return;
    }
    let guard = state.worker.lock().unwrap();
    if guard
        .as_ref()
        .is_none_or(|w| w.connection_id != connection_id)
    {
        return;
    }
    debug::perf(
        "performance test",
        serde_json::json!({
            "test": test,
            "precise": precise,
            "event": performance,
        }),
    );
    let mut recorder = state.recorder.lock().unwrap();
    if recording_id.is_some() && recorder.active_id() == recording_id.as_deref() {
        recorder.push_event(obd_core::session::Event {
            kind: if precise {
                "performance_precise"
            } else {
                "performance"
            }
            .into(),
            code: test,
            performance: Some(performance),
            ..Default::default()
        });
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DtcReport {
    stored: Vec<DtcInfo>,
    pending: Vec<DtcInfo>,
    permanent: Vec<DtcInfo>,
    /// False when the car does not answer mode 0A: "no permanent codes"
    /// then means "not checked", not "none".
    permanent_supported: bool,
    stored_available: bool,
    pending_available: bool,
}

/// The code lists described in the user's language.
pub(crate) fn describe_codes(
    stored: Option<&[obd_core::dtc::Dtc]>,
    pending: Option<&[obd_core::dtc::Dtc]>,
    permanent: Option<&[obd_core::dtc::Dtc]>,
    lang: &str,
    brand: Option<&'static str>,
) -> DtcReport {
    let d = |list: &[obd_core::dtc::Dtc]| {
        list.iter()
            .map(|c| describe_for(&c.0, lang, brand))
            .collect::<Vec<_>>()
    };
    DtcReport {
        stored: d(stored.unwrap_or_default()),
        pending: d(pending.unwrap_or_default()),
        permanent: d(permanent.unwrap_or_default()),
        permanent_supported: permanent.is_some(),
        stored_available: stored.is_some(),
        pending_available: pending.is_some(),
    }
}

#[tauri::command]
async fn read_dtcs(state: State<'_, AppState>, lang: String) -> CmdResult<DtcReport> {
    let known_vin = state.identity.lock().unwrap().vin.clone();
    on_worker(&state, move |elm| {
        let vin = ensure_vin(elm, known_vin);
        let brand = brand_of(vin.as_deref());
        Ok(describe_codes(
            elm.read_stored_dtcs_checked()?.as_deref(),
            elm.read_pending_dtcs_checked()?.as_deref(),
            elm.read_permanent_dtcs_checked()?.as_deref(),
            &lang,
            brand,
        ))
    })
    .await
}

#[tauri::command]
async fn clear_dtcs(
    app: AppHandle,
    state: State<'_, AppState>,
    connection_id: u64,
    link_revision: u64,
) -> CmdResult<()> {
    on_worker_for(&state, Some(connection_id), move |elm| {
        let state = app.state::<AppState>();
        if state.link_revision.load(Ordering::Relaxed) != link_revision {
            return Err(ObdError::NotConnected);
        }
        if state.terminal_changed_setup.load(Ordering::Relaxed) {
            return Err(ObdError::Refused("engine_unknown"));
        }
        elm.clear_dtcs()
    })
    .await
}

#[derive(Serialize)]
struct FreezeValue {
    key: String,
    value: f64,
}

#[derive(Serialize)]
pub(crate) struct FreezeFrame {
    dtc: Option<DtcInfo>,
    values: Vec<FreezeValue>,
}

const FREEZE_PIDS: [u8; 12] = [
    0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F, 0x11,
];

/// The "photo" of the sensors the car took when it confirmed a code (mode 02).
pub(crate) fn freeze_frame(
    elm: &mut Elm327,
    lang: &str,
    brand: Option<&'static str>,
) -> Result<FreezeFrame, ObdError> {
    let dtc = match elm.read_freeze_frame_dtc() {
        Ok(d) => d.map(|d| describe_for(&d.0, lang, brand)),
        Err(ObdError::NoData) => None,
        Err(e) => return Err(e),
    };
    let mut values = Vec::new();
    if dtc.is_some() {
        for p in FREEZE_PIDS {
            if let (Ok(v), Some(def)) = (elm.read_freeze_frame_pid(p), pid::find(p)) {
                values.push(FreezeValue {
                    key: def.key.into(),
                    value: v.value,
                });
            }
        }
    }
    Ok(FreezeFrame { dtc, values })
}

#[tauri::command]
async fn read_freeze_frame(state: State<'_, AppState>, lang: String) -> CmdResult<FreezeFrame> {
    let known_vin = state.identity.lock().unwrap().vin.clone();
    on_worker(&state, move |elm| {
        let brand = brand_of(ensure_vin(elm, known_vin).as_deref());
        freeze_frame(elm, &lang, brand)
    })
    .await
}

/// A manual catalogue read uses the frame's own support bitmap. Background
/// captures keep the small list so they can resume live polling promptly.
#[tauri::command]
async fn read_freeze_parameters(
    state: State<'_, AppState>,
    lang: String,
    connection_id: u64,
) -> CmdResult<FreezeFrame> {
    let known_vin = state.identity.lock().unwrap().vin.clone();
    on_worker_for(&state, Some(connection_id), move |elm| {
        let brand = brand_of(known_vin.as_deref());
        let dtc = match elm.read_freeze_frame_dtc() {
            Ok(dtc) => dtc.map(|dtc| describe_for(&dtc.0, &lang, brand)),
            Err(ObdError::NoData) => None,
            Err(err) => return Err(err),
        };
        let values = if dtc.is_some() {
            elm.read_freeze_frame_values(&FREEZE_PIDS)?
                .into_iter()
                .map(|(key, value)| FreezeValue { key, value })
                .collect()
        } else {
            Vec::new()
        };
        Ok(FreezeFrame { dtc, values })
    })
    .await
}

#[tauri::command]
async fn read_readiness(state: State<'_, AppState>) -> CmdResult<Readiness> {
    on_worker(&state, |elm| elm.read_readiness()).await
}

/// Reads the given parameters once (mode 01), outside the live reading:
/// counters such as distance since codes were cleared, or the odometer.
/// Parameters the car does not support, or does not answer, are left out.
#[tauri::command]
async fn read_pids(
    state: State<'_, AppState>,
    keys: Vec<String>,
) -> CmdResult<std::collections::BTreeMap<String, f64>> {
    on_worker(&state, move |elm| {
        let mut pids: Vec<u8> = keys
            .iter()
            .filter_map(|k| pid::find_by_key(k))
            .map(|d| d.pid)
            .filter(|p| elm.info.supported_pids.contains(p))
            .collect();
        pids.sort_unstable();
        pids.dedup();
        let mut out = std::collections::BTreeMap::new();
        for p in pids {
            match elm.read_pid_values(p) {
                Ok(values) => out.extend(values.into_iter().filter(|(k, _)| keys.contains(k))),
                Err(e @ (ObdError::Io(_) | ObdError::Connection(_) | ObdError::Port(..))) => {
                    return Err(e);
                }
                Err(_) => {}
            }
        }
        Ok(out)
    })
    .await
}

/// Mode 06 on-board test results.
#[tauri::command]
async fn read_mode06(
    state: State<'_, AppState>,
    connection_id: Option<u64>,
) -> CmdResult<Vec<obd_core::mode06::TestResult>> {
    on_worker_for(&state, connection_id, Elm327::read_mode06).await
}

#[tauri::command]
async fn read_vehicle_parameters(
    state: State<'_, AppState>,
    connection_id: u64,
) -> CmdResult<Vec<(u8, String)>> {
    on_worker_for(&state, Some(connection_id), Elm327::read_vehicle_items).await
}

/// One known request at a time, so the worker can service live readings
/// between probes. No caller-supplied address, mode or identifier is accepted.
#[tauri::command]
async fn check_maker_parameters(
    state: State<'_, AppState>,
    connection_id: u64,
    keys: Vec<String>,
) -> CmdResult<Vec<String>> {
    use obd_core::maker;
    let Some(request) = keys.first().and_then(|key| maker::request_of(key)) else {
        return Err(ObdError::NoData.into());
    };
    if keys
        .iter()
        .any(|key| maker::request_of(key) != Some(request))
    {
        return Err(ObdError::Refused("blocked_write").into());
    }
    on_worker_for(&state, Some(connection_id), move |elm| {
        let result = maker::read(elm, request, &keys);
        elm.standard_addressing()?;
        match result {
            Ok(values) => Ok(values.into_iter().map(|(key, _)| key).collect()),
            Err(ObdError::NoData | ObdError::NegativeResponse(_) | ObdError::UnknownCommand) => {
                Ok(Vec::new())
            }
            Err(err) => Err(err),
        }
    })
    .await
}

/// Checks a connection profile (faster live readings) on this adapter and
/// car and turns on what passed; the standard profile turns it off. Only
/// reads, see `obd_core::optimize`.
#[tauri::command]
async fn set_link_optimization(
    app: AppHandle,
    state: State<'_, AppState>,
    connection_id: u64,
    link_revision: u64,
    wanted: obd_core::optimize::LinkOptimization,
) -> CmdResult<worker::OptimizationEvent> {
    on_worker_job(&state, Some(connection_id), true, move |elm| {
        let state = app.state::<AppState>();
        if state.link_revision.load(Ordering::Relaxed) != link_revision {
            return Err(ObdError::NotConnected);
        }
        let status = obd_core::optimize::apply(elm, wanted);
        Ok(worker::optimization_update(
            &app,
            connection_id,
            link_revision,
            status,
        ))
    })
    .await
}

/// Measures connection profiles using only read requests.
#[tauri::command]
async fn test_link_speed(
    app: AppHandle,
    state: State<'_, AppState>,
    connection_id: u64,
    link_revision: u64,
    mode: obd_core::optimize::LinkTestMode,
) -> CmdResult<obd_core::optimize::LinkTestReport> {
    use obd_core::optimize::LinkTestMode;
    if state.link_test_running.swap(true, Ordering::AcqRel) {
        return Err(ObdError::Refused("link_test_running").into());
    }
    state.link_test_cancel.store(false, Ordering::Relaxed);
    let result = on_worker_job(&state, Some(connection_id), true, move |elm| {
        let app_state = app.state::<AppState>();
        if app_state.link_revision.load(Ordering::Relaxed) != link_revision {
            return Err(ObdError::NotConnected);
        }
        let budget = match mode {
            LinkTestMode::Basic => 24,
            LinkTestMode::Complete => 72,
        };
        let report = obd_core::optimize::run_link_test_with_schedule(
            elm,
            mode,
            Duration::from_secs(budget),
            &app_state.link_test_cancel,
            &mut worker::LiveLinkTestSchedule::default(),
        );
        if let Ok(report) = &report
            && !elm.info.transport.starts_with("Demo")
        {
            debug::link("connection test", serde_json::to_value(report).ok());
        }
        let status = obd_core::optimize::OptimizationStatus {
            wanted: elm.wanted_optimization(),
            active: elm.optimization(),
            reason: None,
        };
        worker::report_optimization(&app, connection_id, link_revision, elm, &status);
        report
    })
    .await;
    state.link_test_running.store(false, Ordering::Release);
    result
}

/// Stops "Test my connection" at its next request.
#[tauri::command]
fn cancel_link_test(state: State<'_, AppState>) {
    state.link_test_cancel.store(true, Ordering::Relaxed);
}

/// Tries AT commands of each ELM327 version to find the adapter's real level.
#[tauri::command]
async fn test_adapter(
    state: State<'_, AppState>,
) -> CmdResult<obd_core::adapter_test::AdapterReport> {
    let report = on_worker(&state, obd_core::adapter_test::test_adapter).await?;
    Ok(report)
}

/// Lists the control units that answer OBD requests, with their identity.
#[tauri::command]
async fn scan_ecus(state: State<'_, AppState>) -> CmdResult<Vec<obd_core::ecu_scan::EcuInfo>> {
    on_worker(&state, obd_core::ecu_scan::scan_ecus).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct VehicleInfo {
    adapter: AdapterInfo,
    identity: VehicleIdentity,
    vin_info: Option<VinInfo>,
    battery_voltage: Option<f64>,
}

fn current_year() -> u16 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (1970 + secs / 31_556_952) as u16
}

#[tauri::command]
async fn read_vehicle_info(app: AppHandle, state: State<'_, AppState>) -> CmdResult<VehicleInfo> {
    let (adapter, identity, voltage) = on_worker(&state, move |elm| {
        let identity = elm.read_vehicle_identity();
        let state = app.state::<AppState>();
        let previous = state.identity.lock().unwrap().vin.clone();
        if previous
            .as_ref()
            .zip(identity.vin.as_ref())
            .is_some_and(|(old, new)| !old.eq_ignore_ascii_case(new))
        {
            state.stop_active_recording(&app);
        }
        if let Some(v) = &identity.vin {
            debug::DIARY.add_vin(v);
        }
        *state.identity.lock().unwrap() = identity.clone();
        Ok((elm.info.clone(), identity, elm.battery_voltage().ok()))
    })
    .await?;
    let vin_info = identity
        .vin
        .as_deref()
        .map(|v| decode_vin(v, current_year()));
    Ok(VehicleInfo {
        adapter,
        identity,
        vin_info,
        battery_voltage: voltage,
    })
}

/// AT terminal: sends any text and returns the raw answer.
#[tauri::command]
async fn send_raw(
    app: AppHandle,
    state: State<'_, AppState>,
    command: String,
    timeout_ms: Option<u64>,
) -> CmdResult<String> {
    // Read-only: commands that would write to the car or the adapter never
    // leave the program (see obd_core::safety).
    obd_core::safety::check_terminal_command(&command)
        .map_err(|b| CmdError::other(b.code(), command.trim()))?;
    let changes_setup = obd_core::safety::changes_adapter_setup(&command);
    let command = obd_core::safety::normalize(&command);
    let t = Duration::from_millis(timeout_ms.unwrap_or(5_000).clamp(100, 60_000));
    on_worker(&state, move |elm| {
        let app_state = app.state::<AppState>();
        let terminal = &app_state.terminal_changed_setup;
        if !terminal.load(Ordering::Relaxed) {
            elm.standard_addressing()?;
        }
        if changes_setup {
            terminal.store(true, Ordering::Relaxed);
        }
        elm.raw_command(&command, t)
    })
    .await
    .map(|raw| {
        raw.replace('\0', "")
            .replace('\r', "\n")
            .trim_end_matches(['>', '\n'])
            .trim()
            .to_string()
    })
}

/// Leaving the AT terminal: if a command there may have changed the
/// adapter's setup, set it up again the way the program expects (same
/// protocol, no slow search). Returns whether anything was done.
#[tauri::command]
async fn restore_adapter(app: AppHandle, state: State<'_, AppState>) -> CmdResult<bool> {
    on_worker(&state, move |elm| {
        let state = app.state::<AppState>();
        if !state.terminal_changed_setup.load(Ordering::Relaxed) {
            return Ok(false);
        }
        elm.reconfigure()?;
        state.terminal_changed_setup.store(false, Ordering::Relaxed);
        Ok(true)
    })
    .await
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecordingStatus {
    recording: bool,
    frames: usize,
    /// Events marked in the recording in progress.
    marks: usize,
    last_frames: usize,
    last_duration_s: f64,
    /// Identifies the recording in progress (or the last one) when saving
    /// diagnostic reads with it.
    started_at_unix_ms: Option<u64>,
    active_id: Option<String>,
    last_id: Option<String>,
    last_history_vehicle: Option<history::HistoryVehicle>,
    last_started_at_unix_ms: Option<u64>,
    last_ended_at_unix_ms: Option<u64>,
    last_capture_duration_ms: Option<u64>,
    history_error: Option<CmdError>,
    /// Faults and alerts noticed during the recording in progress (or the
    /// last one): shown when it stops.
    events: Vec<obd_core::session::Event>,
    /// The recording reached the size a file can be reopened with and adds
    /// no more readings: stop and export.
    full: bool,
}

pub(crate) fn recording_status(r: &Recorder) -> RecordingStatus {
    RecordingStatus {
        recording: r.is_recording(),
        frames: r.frame_count(),
        marks: r.mark_count(),
        last_frames: r.last.as_ref().map(|s| s.frames.len()).unwrap_or(0),
        last_duration_s: r.last.as_ref().map(|s| s.duration_s()).unwrap_or(0.0),
        started_at_unix_ms: r.started_at(),
        active_id: r.active_id().map(str::to_owned),
        last_id: r
            .last_capture
            .as_ref()
            .map(|(capture, _, _)| capture.id.clone()),
        last_history_vehicle: r
            .last_capture
            .as_ref()
            .map(|(capture, _, _)| capture.vehicle.clone()),
        last_started_at_unix_ms: r
            .last_capture
            .as_ref()
            .map(|(capture, _, _)| capture.started_at_unix_ms),
        last_ended_at_unix_ms: r.last_capture.as_ref().map(|(_, end, _)| *end),
        last_capture_duration_ms: r.last_capture.as_ref().map(|(_, _, duration)| *duration),
        history_error: None,
        events: r
            .events()
            .iter()
            .filter(|event| event.performance.is_none())
            .cloned()
            .collect(),
        full: r.is_full(),
    }
}

/// A new recording of the connected adapter and car (no frames yet).
fn session_template(state: &AppState) -> Session {
    let adapter = state.adapter.lock().unwrap().clone().unwrap_or_default();
    Session {
        format_version: obd_core::session::FORMAT_VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        adapter: format!("{} ({})", adapter.version, adapter.transport),
        protocol: adapter.protocol,
        vehicle: state.identity.lock().unwrap().clone(),
        pids: pid::catalog(),
        ..Default::default()
    }
}

// The recording commands are async so they never run on the window's own
// thread: the recorder may be busy saving to disk (slow drive, antivirus).
#[tauri::command]
async fn start_recording(
    app: AppHandle,
    state: State<'_, AppState>,
    connection_id: u64,
    vehicle: Option<history::HistoryVehicle>,
    fuel_snapshot: Option<obd_core::session::FuelSnapshot>,
    lang: Option<String>,
) -> CmdResult<RecordingStatus> {
    if let Some(lang) = lang.filter(|l| !l.trim().is_empty()) {
        *state.lang.0.lock().unwrap() = lang;
    }
    let attempt = state.connection_attempt.lock().unwrap().clone();
    blocking(move || {
        let state = app.state::<AppState>();
        let _io = state.connection_io.lock().unwrap();
        check_connection_attempt(&attempt)?;
        let suspended = {
            let worker = state.worker.lock().unwrap();
            worker
                .as_ref()
                .filter(|worker| worker.connection_id == connection_id)
                .ok_or(ObdError::NotConnected)?
                .recording_suspended()
        };
        let mut vehicle = vehicle.unwrap_or_default().normalized();
        vehicle.demo |= suspended || vehicle.identified_profile_id().is_none();
        let mut template = session_template(&state);
        if history::is_demo_session(&template) {
            return Err(CmdError::other(
                "demo_artifact",
                "recording unavailable in demo mode",
            ));
        }
        template.fuel_snapshot = fuel_snapshot;
        let mut r = state.recorder.lock().unwrap();
        r.start(template, vehicle);
        if let Some(id) = r.active_id().map(str::to_owned) {
            if !r.active_is_demo()
                && let Some(started_ms) = r.started_at()
            {
                debug::begin_recording(&id, started_ms);
            }
            let mut scopes = state.recording_scope.lock().unwrap();
            if !scopes.iter().any(|(known, _)| *known == id) {
                scopes.retain(|(_, attempt)| !attempt.load(Ordering::Relaxed));
                if scopes.len() >= 32 {
                    scopes.pop_front();
                }
                scopes.push_back((id.to_owned(), attempt));
            }
        }
        Ok(recording_status(&r))
    })
    .await
}

/// Pauses recording when the active link's vehicle is temporarily uncertain.
#[tauri::command]
fn set_recording_suspended(
    _app: AppHandle,
    state: State<'_, AppState>,
    connection_id: u64,
    link_revision: u64,
    suspended: bool,
) -> CmdResult<()> {
    {
        let worker = state.worker.lock().unwrap();
        let worker = worker
            .as_ref()
            .filter(|worker| worker.connection_id == connection_id)
            .ok_or(ObdError::NotConnected)?;
        if state.link_revision.load(Ordering::Relaxed) != link_revision {
            return Err(ObdError::NotConnected.into());
        }
        if !worker.set_recording_suspended(suspended, link_revision) {
            return Err(ObdError::NotConnected.into());
        }
    }
    if suspended {
        debug::suspend_vehicle_capture_scoped(&state, Some(link_revision));
    }
    Ok(())
}

/// Records an alert threshold event into the active recording (ignoring Demo).
#[tauri::command]
fn record_alert_event(state: State<'_, AppState>, key: String) -> bool {
    if state.is_demo() || state.worker.lock().unwrap().is_none() {
        return false;
    }
    state.recorder.lock().unwrap().event("alert", &key)
}

/// Marks this moment of the recording (the driver felt a problem).
#[tauri::command]
async fn add_mark(state: State<'_, AppState>) -> CmdResult<RecordingStatus> {
    if state
        .worker
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(Worker::recording_suspended)
    {
        return Err(ObdError::NotConnected.into());
    }
    let mut r = state.recorder.lock().unwrap();
    r.mark()
        .ok_or_else(|| CmdError::other("not_recording", "no recording in progress"))?;
    Ok(recording_status(&r))
}

#[tauri::command]
async fn stop_recording(
    app: AppHandle,
    recording_id: Option<String>,
) -> CmdResult<RecordingStatus> {
    blocking(move || {
        let state = app.state::<AppState>();
        Ok(state
            .finish_recording(recording_id.as_deref())
            .unwrap_or_else(|| recording_status(&state.recorder.lock().unwrap())))
    })
    .await
}

/// Saves diagnostic reads (vehicle, codes, readiness, Mode 06) with the
/// recording identified by `id`. False when it no longer exists.
#[tauri::command]
async fn add_recording_diagnostics(
    app: AppHandle,
    id: String,
    link_revision: u64,
    mut snapshot: obd_core::session::Snapshot,
) -> CmdResult<bool> {
    blocking(move || {
        let state = app.state::<AppState>();
        if state.link_revision.load(Ordering::Relaxed) != link_revision
            || state
                .worker
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(Worker::recording_suspended)
            || !state
                .recording_scope
                .lock()
                .unwrap()
                .iter()
                .any(|(known, attempt)| *known == id && !attempt.load(Ordering::Relaxed))
        {
            return Ok(false);
        }
        let archive = state.history_io.lock().unwrap();
        let (attached, is_active, demo) = {
            let mut r = state.recorder.lock().unwrap();
            let is_active = r.active_id() == Some(id.as_str());
            let attached = r.attach(&id, &mut snapshot);
            let demo = r.last.as_ref().is_some_and(|s| s.is_demo())
                || r.last_capture
                    .as_ref()
                    .is_some_and(|(capture, _, _)| capture.id == id && capture.vehicle.demo);
            (attached, is_active, demo)
        };
        if is_active || (attached && demo) {
            return Ok(attached);
        }
        let archived = history::append_diagnostics_locked(&state, &archive, &id, snapshot, attached)?;
        drop(archive);
        Ok(archived || attached)
    })
    .await
}

#[tauri::command]
fn finish_recording_diagnostics(state: State<'_, AppState>, recording_id: String) {
    let session = {
        let r = state.recorder.lock().unwrap();
        r.last_capture
            .as_ref()
            .filter(|(c, _, _)| c.id == recording_id)
            .and_then(|_| r.last.clone())
    };
    state.postprocess.enqueue(recording_id, session);
}

#[tauri::command]
fn exit_after_raw_saved(state: State<'_, AppState>) {
    state.postprocess.request_force_exit();
}

/// Summary for the diagnostic report: of the recording saved at `path`, or
/// of the last recording when `path` is empty.
#[tauri::command]
async fn recording_report(
    app: AppHandle,
    state: State<'_, AppState>,
    path: Option<String>,
    recording_id: Option<String>,
) -> CmdResult<obd_core::report::RecordingReport> {
    let path = path
        .as_deref()
        .map(|p| files::read_grant(&state, p))
        .transpose()?;
    blocking(move || {
        let state = app.state::<AppState>();
        let session = if let Some(path) = path {
            Arc::new(read_session(&path)?)
        } else {
            last_recording(&state, recording_id.as_deref()).or_else(|error| match recording_id {
                Some(id) => {
                    history::load_recording(&state, &format!("session:{id}")).map(Arc::new)
                }
                None => Err(error),
            })?
        };
        if state.is_demo() || history::is_demo_session(&session) {
            return Err(CmdError::other(
                "demo_artifact",
                "reports unavailable in demo mode",
            ));
        }
        Ok(obd_core::report::RecordingReport::from_session(&session))
    })
    .await
}

/// The last recording (shared, not copied).
fn last_recording(state: &AppState, expected: Option<&str>) -> CmdResult<Arc<Session>> {
    let recorder = state.recorder.lock().unwrap();
    if expected.is_some_and(|id| {
        recorder
            .last_capture
            .as_ref()
            .is_none_or(|(capture, _, _)| capture.id != id)
    }) {
        return Err(CmdError::other("no_recording", "recording changed"));
    }
    recorder
        .last
        .clone()
        .ok_or_else(|| CmdError::other("no_recording", "nothing recorded yet"))
}

#[tauri::command]
async fn get_recording_status(state: State<'_, AppState>) -> CmdResult<RecordingStatus> {
    Ok(recording_status(&state.recorder.lock().unwrap()))
}

#[tauri::command]
fn get_privacy(state: State<'_, AppState>) -> obd_ai::Privacy {
    state.privacy()
}

#[tauri::command]
async fn set_privacy(
    app: AppHandle,
    state: State<'_, AppState>,
    privacy: obd_ai::Privacy,
) -> CmdResult<()> {
    let dir = state.data_dir.lock().unwrap().clone();
    blocking(move || {
        let state = app.state::<AppState>();
        if let Some(dir) = dir {
            let mut cfg = AppConfig::load(&dir);
            cfg.privacy = privacy;
            cfg.save(&dir).map_err(|e| CmdError::other("file", e))?;
        }
        *state.privacy.lock().unwrap() = privacy;
        debug::privacy_changed(privacy);
        Ok(())
    })
    .await
}

/// Saves the last recording. `format`: `csv`, `csv_br` or `json`.
pub(crate) fn check_not_demo_export(state: &AppState) -> CmdResult<()> {
    if state.is_demo() {
        return Err(CmdError::other(
            "demo_artifact",
            "exports unavailable in demo mode",
        ));
    }
    Ok(())
}

pub(crate) fn excerpt_extensions(format: &str) -> CmdResult<&'static [&'static str]> {
    match format {
        "csv" | "csv_br" => Ok(&["csv"]),
        "json" => Ok(&["json"]),
        "md" => Ok(&["md"]),
        _ => Err(CmdError::other("format", "unknown export format")),
    }
}

fn last_recording_for_export(
    state: &AppState,
    recording_id: Option<&str>,
) -> CmdResult<(Option<String>, Arc<Session>, history::HistoryVehicle, bool)> {
    let r = state.recorder.lock().unwrap();
    let id = r
        .last_capture
        .as_ref()
        .map(|(capture, _, _)| capture.id.clone());
    let vehicle = r
        .last_capture
        .as_ref()
        .map(|(capture, _, _)| capture.vehicle.clone())
        .unwrap_or_default();
    let unsaved = r
        .last_capture
        .as_ref()
        .is_some_and(|(capture, _, _)| capture.vehicle.demo);
    if recording_id.is_some_and(|expected| id.as_deref() != Some(expected)) {
        return Err(CmdError::other("no_recording", "recording changed"));
    }
    let session = r
        .last
        .clone()
        .ok_or_else(|| CmdError::other("no_recording", "nothing recorded yet"))?;
    Ok((id, session, vehicle, unsaved))
}

#[tauri::command]
async fn export_last_excerpt(
    app: AppHandle,
    state: State<'_, AppState>,
    format: String,
    path: String,
    start_ms: u64,
    end_ms: u64,
    preserve_clock: bool,
) -> CmdResult<()> {
    check_not_demo_export(&state)?;
    if start_ms > end_ms {
        return Err(CmdError::other("format", "invalid excerpt range"));
    }
    let extensions = excerpt_extensions(&format)?;
    let (id, session, vehicle, unsaved) = last_recording_for_export(&state, None)?;
    if unsaved || history::is_demo_session(&session) {
        return Err(CmdError::other("file", "this recording is memory-only"));
    }
    let path = files::write_grant(&state, &path, extensions)?;
    let privacy = state.privacy();
    blocking(move || {
        let sliced = session.slice(start_ms, end_ms, preserve_clock);
        write_excerpt(&sliced, &vehicle, &format, &path, privacy, true)?;
        debug::saved("recording_excerpt_export", &path);
        if let Some(id) = id {
            let _ = history::keep_exported_recording(&app.state::<AppState>(), &id);
        }
        Ok(())
    })
    .await
}

/// A recording file (`.json`) under the privacy switch (P19), with the same
/// filter as the Markdown: in Private the chassis number (VIN) and the profile
/// name go, wherever they are. The program's own names (parameters and their
/// lists) are not searched, so the file still opens; without a VIN the
/// program asks which car it belongs to when it is opened again.
fn recording_json(
    session: &Session,
    vehicle: &history::HistoryVehicle,
    privacy: obd_ai::Privacy,
    portuguese: bool,
) -> serde_json::Result<serde_json::Value> {
    let mut value = serde_json::to_value(session.file())?;
    if privacy == obd_ai::Privacy::Full {
        return Ok(value);
    }
    let mut filter =
        obd_ai::privacy::Filter::new(privacy, vehicle.profile_name.as_deref().into_iter())
            .in_language(portuguese);
    if let Some(vin) = &vehicle.vin {
        filter.add_vin(vin);
    }
    filter.learn(&value);
    let kept: Vec<(&str, serde_json::Value)> = ["pids", "schemas", "missing_keys"]
        .into_iter()
        .filter_map(|k| value.as_object_mut()?.remove(k).map(|v| (k, v)))
        .collect();
    filter.apply(&mut value);
    if let Some(map) = value.as_object_mut() {
        for (k, v) in kept {
            map.insert(k.to_owned(), v);
        }
    }
    Ok(value)
}

fn write_recording(
    session: &Session,
    format: &str,
    path: &std::path::Path,
    vehicle: &history::HistoryVehicle,
    privacy: obd_ai::Privacy,
    portuguese: bool,
) -> CmdResult<()> {
    match format {
        "csv" => files::write_atomic_with(path, |out| {
            session.write_csv(CsvStyle::Standard, true, out)
        })
        .map_err(|e| CmdError::other("file", e)),
        "csv_br" => files::write_atomic_with(path, |out| {
            session.write_csv(CsvStyle::ExcelBr, true, out)
        })
        .map_err(|e| CmdError::other("file", e)),
        "json" if privacy == obd_ai::Privacy::Full => files::write_atomic_with(path, |out| {
            serde_json::to_writer(&mut *out, &session.file()).map_err(std::io::Error::other)
        })
        .map_err(|e| CmdError::other("file", e)),
        "json" => {
            let value =
                recording_json(session, vehicle, privacy, portuguese).map_err(|e| CmdError::other("file", e))?;
            files::write_atomic_with(path, |out| {
                serde_json::to_writer(&mut *out, &value).map_err(std::io::Error::other)
            })
        }
        .map_err(|e| CmdError::other("file", e)),
        other => Err(CmdError::other("format", format!("unknown format {other}"))),
    }
}

pub(crate) fn write_excerpt(
    session: &Session,
    vehicle: &history::HistoryVehicle,
    format: &str,
    path: &std::path::Path,
    privacy: obd_ai::Privacy,
    portuguese: bool,
) -> CmdResult<()> {
    if format == "md" {
        let export = analysis_export::Export {
            vehicle,
            session: Some(session),
            report: None,
            annotations: &[],
            debug: None,
            debug_jsonl: None,
            privacy,
            portuguese,
        };
        let summary = export.summary()?;
        return files::write_atomic_with(path, |out| {
            export
                .write(out, &summary)
                .map_err(|e| std::io::Error::other(e.message))
        })
        .map_err(|e| CmdError::other("file", e));
    }
    write_recording(session, format, path, vehicle, privacy, portuguese)
}

/// Biggest recording file opened (about 20 h of a busy recording): a bigger
/// one would freeze the window and use gigabytes of memory.
const MAX_RECORDING_BYTES: u64 = 500 * 1024 * 1024;

/// A file written by a newer version may carry things this one would drop
/// silently: refuse it with a clear reason instead.
fn check_format_version(session: &Session) -> CmdResult<()> {
    if session.format_version > obd_core::session::FORMAT_VERSION {
        return Err(CmdError::other(
            "file_damaged",
            format!(
                "created by a newer version of the program (file format {})",
                session.format_version
            ),
        ));
    }
    Ok(())
}

#[tauri::command]
async fn recording_file_identity(
    state: State<'_, AppState>,
    path: String,
) -> CmdResult<RecordingFileIdentity> {
    let path = files::inspect_recording_grant(&state, &path)?;
    blocking(move || {
        #[derive(Deserialize)]
        struct Header {
            adapter: String,
            #[serde(default)]
            vehicle: VehicleIdentity,
        }
        let header: Header = read_recording_json(&path)?;
        Ok(RecordingFileIdentity {
            adapter: header.adapter,
            vin: header.vehicle.vin,
        })
    })
    .await
}

#[derive(Serialize)]
struct RecordingFileIdentity {
    adapter: String,
    vin: Option<String>,
}

fn read_recording_json<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> CmdResult<T> {
    use std::io::Read;
    let text = path
        .to_str()
        .ok_or_else(|| CmdError::other("file_type", "unreadable file name"))?;
    let path = files::local_file(text, &["json"])?;
    files::verify_target(&path, false)?;
    let file = std::fs::File::open(path).map_err(|e| CmdError::other("file", e))?;
    let metadata = file.metadata().map_err(|e| CmdError::other("file", e))?;
    if !metadata.is_file() {
        return Err(CmdError::other(
            "file_type",
            "recording must be a regular file",
        ));
    }
    let size = metadata.len();
    if size > MAX_RECORDING_BYTES {
        return Err(CmdError::other(
            "file",
            format!("{} MB (limit 500 MB)", size / 1024 / 1024),
        ));
    }
    let mut reader = std::io::BufReader::new(file.take(MAX_RECORDING_BYTES + 1));
    let result =
        serde_json::from_reader(&mut reader).map_err(|e| CmdError::other("file_damaged", e))?;
    if reader.get_ref().limit() == 0 {
        return Err(CmdError::other("file", "recording exceeds 500 MB"));
    }
    Ok(result)
}

pub(crate) fn read_session(path: &std::path::Path) -> CmdResult<Session> {
    let session = read_recording_json(path)?;
    check_format_version(&session)?;
    Ok(session)
}

/// Interprets a window of recorded frames (used while replaying a recording,
/// when there is no live worker computing findings).
#[tauri::command]
async fn interpret_frames(
    frames: Vec<obd_core::session::Frame>,
) -> CmdResult<Vec<obd_core::interpret::Finding>> {
    if frames.len() > 4096 || frames.iter().map(|f| f.values.len()).sum::<usize>() > 65_536 {
        return Err(CmdError::other(
            "file",
            "too many readings in the interpretation window",
        ));
    }
    blocking(move || {
        let mut interpreter = obd_core::interpret::Interpreter::new();
        for f in &frames {
            let t = f.t_ms as f64 / 1000.0;
            interpreter.mark_missing(t, &f.missing);
            for (k, v) in &f.values {
                interpreter.push(k, t, *v);
            }
        }
        Ok(interpreter.evaluate())
    })
    .await
}

fn prepare_save(
    state: &AppState,
    path: &str,
    extensions: &[&str],
) -> CmdResult<std::path::PathBuf> {
    check_not_demo_export(state)?;
    files::write_grant(state, path, extensions)
}

/// Saves bytes produced by the UI (PNG charts and images of the screens).
#[tauri::command]
async fn save_file(state: State<'_, AppState>, path: String, data: Vec<u8>) -> CmdResult<()> {
    let path = prepare_save(&state, &path, &["png"])?;
    blocking(move || {
        files::write_atomic(&path, &data).map_err(|e| CmdError::other("file", e))?;
        debug::saved("image", &path);
        Ok(())
    })
    .await
}

/// Saves text produced by the UI (HTML report, trip CSV).
#[tauri::command]
async fn save_text(state: State<'_, AppState>, path: String, text: String) -> CmdResult<()> {
    let path = prepare_save(&state, &path, &["html", "csv", "json"])?;
    blocking(move || {
        files::write_atomic(&path, text.as_bytes()).map_err(|e| CmdError::other("file", e))?;
        debug::saved("text", &path);
        Ok(())
    })
    .await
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
            // A report page left by a crash while saving a PDF holds the chassis.
            pdf::clean_leftovers();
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
            if let Some(dir) = data_dir {
                let state = app.state::<AppState>();
                let cfg = AppConfig::load(&dir);
                *state.privacy.lock().unwrap() = cfg.privacy;
                *state.data_dir.lock().unwrap() = Some(dir.clone());
                let debug_dir = dir.join(obd_ai::debug::DIR);
                // Temporary files a crash left in the debug folder (history has its own sweep).
                files::sweep_temp(&debug_dir, 2);
                *state.debug_dir.lock().unwrap() = Some(debug_dir);
                let _ = state.history_dir.set(dir.join(history::DIR));
            }
            debug::start_if_on(app.handle());
            postprocess::start(app.handle());
            postprocess::enqueue_incomplete(app.handle());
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
            exit_after_raw_saved,
            recording_report,
            recording_file_identity,
            get_recording_status,
            get_privacy,
            set_privacy,
            history::history_list,
            history::history_quota,
            history::history_delete,
            history::history_reveal_path,
            history::history_save,
            history::history_unsave,
            history::history_add_annotation,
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
        .on_window_event(|window, event| {
            if window.label() == "main"
                && let tauri::WindowEvent::CloseRequested { api, .. } = event
                && postprocess::handle_close_request(window.app_handle())
            {
                api.prevent_close();
            }
        })
        .build(tauri::generate_context!())
        .expect("error while running the application")
        .run(|app, event| {
            // Closing: the debug diary is written to the end.
            if let tauri::RunEvent::Exit = event {
                let _ = debug::stop(&app.state::<AppState>());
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
        write_recording(&session, "json", &json_path, &Default::default(), obd_ai::Privacy::Full, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&json_path).unwrap(),
            session.try_to_json().unwrap()
        );

        let csv_path = dir.join("out.csv");
        write_recording(&session, "csv", &csv_path, &Default::default(), obd_ai::Privacy::Private, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&csv_path).unwrap(),
            format!("\u{FEFF}{}", session.to_csv(CsvStyle::Standard))
        );

        let csv_br_path = dir.join("out-br.csv");
        write_recording(&session, "csv_br", &csv_br_path, &Default::default(), obd_ai::Privacy::Private, true).unwrap();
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
            &rebased,
            &vehicle,
            "json",
            &json_path,
            obd_ai::Privacy::Private,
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
            &preserved,
            &vehicle,
            "csv_br",
            &csv_path,
            obd_ai::Privacy::Private,
            true,
        )
        .unwrap();
        let csv = std::fs::read_to_string(&csv_path).unwrap();
        assert!(csv.contains("1;1000;"));
        assert!(csv.contains("2;1500"));

        let md_path = dir.join("excerpt.md");
        write_excerpt(
            &rebased,
            &vehicle,
            "md",
            &md_path,
            obd_ai::Privacy::Private,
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
        assert_eq!(check_not_demo_export(&demo_state).unwrap_err().code, "demo_artifact");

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
                    values: [("rpm", 820.0), ("coolant_temp", 88.0), ("battery_voltage", 14.1)].into(),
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
        history::build_derived_artifacts(&state, &id, Some(&session), obd_ai::Privacy::Private, true, |_| {})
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
}
