//! Commands for the adapter link: connect, reconnect, live reading, connection profile tests, unit scan, vehicle info and the AT terminal.

use crate::*;

/// VIN known from an earlier read, or read now (cheap, once per connection).
pub(crate) fn ensure_vin(elm: &mut Elm327, known: Option<String>) -> Option<String> {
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
pub(crate) struct ConnectRequest {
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
pub(crate) struct ConnectResult {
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
pub(crate) struct ConnectStage {
    connection_id: u64,
    stage: &'static str,
}

/// Why automatic reconnection is off for a serial port without a stable
/// identity. Reopening a COM number that now belongs to another device
/// would read the wrong one, so the program does not guess.
pub(crate) fn reconnect_off_reason(port: &str) -> &'static str {
    match obd_core::transport::serial::usb_identity(port) {
        Some(id) if id.serial_number.is_none() => "usb_no_serial",
        _ => "not_identifiable",
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LogEvent {
    connection_id: u64,
    link_revision: u64,
    dir: LogDirection,
    text: String,
}

pub(crate) fn make_logger(
    app: &AppHandle,
    connection_id: u64,
    record_wire: bool,
) -> obd_core::elm327::Logger {
    let app = app.clone();
    Box::new(move |dir, text| {
        let link_revision = app
            .state::<AppState>()
            .link_revision
            .load(Ordering::Acquire);
        if record_wire {
            debug::elm(connection_id, link_revision, dir, text);
        }
        let _ = app.emit(
            "elm-log",
            LogEvent {
                connection_id,
                link_revision,
                dir,
                text: text.to_string(),
            },
        );
    })
}

/// Ties `debug::set_demo_capture(true)` to a single connection attempt so a
/// cancelled or failed Demo open/discovery never leaves real sessions muted.
struct DemoCaptureGuard {
    active: bool,
}

impl DemoCaptureGuard {
    fn enter(demo: bool) -> Self {
        debug::set_demo_capture(demo);
        Self { active: true }
    }

    fn commit(mut self) {
        self.active = false;
    }
}

impl Drop for DemoCaptureGuard {
    fn drop(&mut self) {
        if self.active {
            debug::cancel_attempt();
            debug::set_demo_capture(false);
        }
    }
}

/// Opens the transport and configures the adapter (trying several baud rates
/// on serial ports when `baud_rate` is 0).
pub(crate) fn open_adapter(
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
    if !matches!(req.target, ConnectionTarget::Demo) {
        debug::set_demo_capture(false);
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
            req.connection_id,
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
                        connection_id: req.connection_id,
                        link_revision: app
                            .state::<AppState>()
                            .link_revision
                            .load(Ordering::Acquire),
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
pub(crate) async fn connect(
    app: AppHandle,
    state: State<'_, AppState>,
    request: ConnectRequest,
) -> CmdResult<ConnectResult> {
    request.config.validate()?;
    let cancelled = state.begin_connection_change_if_open()?;
    blocking(move || {
        let state = app.state::<AppState>();
        let _io = lock_or_err(&state.connection_io, "connection_io")?;
        check_connection_attempt(&cancelled)?;
        state.close_connection(&app);
        check_connection_attempt(&cancelled)?;
        let deadline = Instant::now() + Duration::from_secs(120);
        let demo_guard = DemoCaptureGuard::enter(matches!(request.target, ConnectionTarget::Demo));
        if !matches!(request.target, ConnectionTarget::Demo) {
            debug::open_attempt(
                request.connection_id,
                state.link_revision.load(Ordering::Acquire) + 1,
            );
        }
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
        let vehicle_error = match elm.find_vehicle() {
            Err(ObdError::AdapterReset) => {
                check_connection_attempt(&cancelled)?;
                elm.reset_adapter().map_err(CmdError::from)?;
                elm.find_vehicle().err()
            }
            other => other.err(),
        }
        .map(CmdError::from);
        if elm.link_lost() {
            return Err(vehicle_error.unwrap_or_else(|| CmdError::from(ObdError::NotConnected)));
        }
        check_connection_attempt(&cancelled)?;
        elm.set_deadline(None);
        let adapter = elm.info.clone();
        let is_demo = matches!(request.target, ConnectionTarget::Demo);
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
        let worker_cancelled = Arc::new(AtomicBool::new(false));
        let vehicle_ready = vehicle_error.is_none();
        let worker_app = app.clone();
        let worker_recorder = state.recorder.clone();
        let link_revision = state.publish_connection(&cancelled, adapter.clone(), move || {
            Worker::spawn(
                elm,
                vehicle_ready,
                worker_app,
                worker_recorder,
                reopen,
                worker_cancelled,
                connection_id,
            )
        })?;
        demo_guard.commit();
        if !is_demo {
            debug::link(
                "connected",
                Some(serde_json::json!({ "adapter": adapter, "vehicle_error": vehicle_error })),
            );
        }
        Ok(ConnectResult {
            adapter,
            link_revision,
            vehicle_error,
            reconnect_off,
        })
    })
    .await
}

/// Opens the same adapter again for automatic reconnection. A serial port
/// found by trying several speeds is reopened directly at the speed that
/// worked, and the protocol found is reused (no slow search).
pub(crate) fn reopener(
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
pub(crate) async fn retry_vehicle(
    connection_id: u64,
    link_revision: u64,
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<AdapterInfo> {
    on_current_link(&state, connection_id, link_revision, move |elm| {
        let state = app.state::<AppState>();
        // The setup may still need restoring when the previous attempt was
        // made with the ignition off.
        if state.terminal_changed_setup.load(Ordering::Relaxed) {
            elm.reconfigure()?;
            state.terminal_changed_setup.store(false, Ordering::Relaxed);
        }
        let info = elm.connect_vehicle()?.clone();
        *state
            .adapter
            .lock()
            .map_err(|_| ObdError::Connection("internal state poisoned: adapter".into()))? =
            Some(info.clone());
        Ok(info)
    })
    .await
}

#[tauri::command]
pub(crate) async fn disconnect(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let cancelled = state.begin_connection_change();
    blocking(move || {
        let state = app.state::<AppState>();
        let _io = lock_or_err(&state.connection_io, "connection_io")?;
        if !cancelled.load(Ordering::Relaxed) {
            state.close_connection(&app);
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) fn set_live(
    state: State<'_, AppState>,
    keys: Vec<String>,
    polling: bool,
    mode: Option<worker::PollingMode>,
    connection_id: u64,
    link_revision: u64,
) -> CmdResult<()> {
    let guard = lock_or_err(&state.worker, "worker")?;
    let w = guard
        .as_ref()
        .filter(|w| w.connection_id == connection_id)
        .ok_or(ObdError::NotConnected)?;
    with_link_revision(&state.link_revision, link_revision, || {
        w.set_live(keys, polling, mode, link_revision)
    })?;
    Ok(())
}

pub(crate) fn performance_event_inner(
    state: &AppState,
    connection_id: u64,
    link_revision: Option<u64>,
    recording_id: Option<&str>,
    test: &str,
    precise: bool,
    performance: obd_core::session::PerformanceEvent,
) -> bool {
    if !matches!(test, "0-100" | "100-0" | "40-80" | "80-120") || state.is_demo() {
        return false;
    }
    let recorded = state
        .with_recording_gate(Some(connection_id), link_revision, |r| {
            let Some(expected_id) = recording_id else {
                return true;
            };
            if r.active_id() != Some(expected_id) || r.active_is_demo() {
                return false;
            }
            r.push_event(obd_core::session::Event {
                kind: if precise {
                    "performance_precise"
                } else {
                    "performance"
                }
                .into(),
                code: test.into(),
                performance: Some(performance.clone()),
                ..Default::default()
            })
        })
        .unwrap_or(false);
    if recorded {
        debug::perf(
            "performance test",
            serde_json::json!({ "test": test, "precise": precise, "event": performance }),
        );
    }
    recorded
}

#[tauri::command]
pub(crate) fn performance_event(
    state: State<'_, AppState>,
    connection_id: u64,
    link_revision: u64,
    recording_id: String,
    test: String,
    precise: bool,
    performance: obd_core::session::PerformanceEvent,
) -> bool {
    performance_event_inner(
        &state,
        connection_id,
        Some(link_revision),
        Some(&recording_id),
        &test,
        precise,
        performance,
    )
}

/// Checks a connection profile (faster live readings) on this adapter and
/// car and turns on what passed; the standard profile turns it off. Only
/// reads, see `obd_core::optimize`.
#[tauri::command]
pub(crate) async fn set_link_optimization(
    app: AppHandle,
    state: State<'_, AppState>,
    connection_id: u64,
    link_revision: u64,
    wanted: obd_core::optimize::LinkOptimization,
) -> CmdResult<worker::OptimizationEvent> {
    on_worker_job(&state, Some(connection_id), true, move |elm| {
        let state = app.state::<AppState>();
        with_link_revision(&state.link_revision, link_revision, || Ok(()))?;
        let status = obd_core::optimize::apply(elm, wanted)?;
        Ok(worker::optimization_update(
            &app,
            connection_id,
            link_revision,
            status,
        ))
    })
    .await
}

struct LinkTestGuard<'a>(&'a Mutex<Option<Arc<AtomicBool>>>);

impl<'a> LinkTestGuard<'a> {
    fn start(slot: &'a Mutex<Option<Arc<AtomicBool>>>) -> CmdResult<(Self, Arc<AtomicBool>)> {
        let mut current = lock_or_err(slot, "link_test_cancel")?;
        if current.is_some() {
            return Err(ObdError::Refused("link_test_running").into());
        }
        let token = Arc::new(AtomicBool::new(false));
        *current = Some(Arc::clone(&token));
        Ok((Self(slot), token))
    }
}

impl Drop for LinkTestGuard<'_> {
    fn drop(&mut self) {
        lock_for_teardown(self.0).take();
    }
}

/// Measures connection profiles using only read requests.
#[tauri::command]
pub(crate) async fn test_link_speed(
    app: AppHandle,
    state: State<'_, AppState>,
    connection_id: u64,
    link_revision: u64,
    mode: obd_core::optimize::LinkTestMode,
) -> CmdResult<obd_core::optimize::LinkTestReport> {
    use obd_core::optimize::LinkTestMode;
    let (_running_guard, token) = LinkTestGuard::start(&state.link_test_cancel)?;
    on_worker_job(&state, Some(connection_id), true, move |elm| {
        let app_state = app.state::<AppState>();
        with_link_revision(&app_state.link_revision, link_revision, || Ok(()))?;
        let budget = match mode {
            LinkTestMode::Basic => 24,
            LinkTestMode::Complete => 72,
        };
        let report = obd_core::optimize::run_link_test_with_schedule(
            elm,
            mode,
            Duration::from_secs(budget),
            &token,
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
    .await
}

/// Stops "Test my connection" at its next request.
#[tauri::command]
pub(crate) fn cancel_link_test(state: State<'_, AppState>) {
    if let Some(token) = lock_for_teardown(&state.link_test_cancel).as_ref() {
        token.store(true, Ordering::Release);
    }
}

/// Tries AT commands of each ELM327 version to find the adapter's real level.
#[tauri::command]
pub(crate) async fn test_adapter(
    connection_id: u64,
    link_revision: u64,
    state: State<'_, AppState>,
) -> CmdResult<obd_core::adapter_test::AdapterReport> {
    let report = on_current_link(
        &state,
        connection_id,
        link_revision,
        obd_core::adapter_test::test_adapter,
    )
    .await?;
    Ok(report)
}

/// Lists the control units that answer OBD requests, with their identity.
#[tauri::command]
pub(crate) async fn scan_ecus(
    connection_id: u64,
    link_revision: u64,
    state: State<'_, AppState>,
) -> CmdResult<Vec<obd_core::ecu_scan::EcuInfo>> {
    on_current_link(
        &state,
        connection_id,
        link_revision,
        obd_core::ecu_scan::scan_ecus,
    )
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VehicleInfo {
    adapter: AdapterInfo,
    identity: VehicleIdentity,
    vin_info: Option<VinInfo>,
    battery_voltage: Option<f64>,
}

pub(crate) fn current_year() -> u16 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (1970 + secs / 31_556_952) as u16
}

fn refresh_vehicle_info_on_elm(
    elm: &mut Elm327,
    stored_identity: &Mutex<obd_core::elm327::VehicleIdentity>,
    mut on_vin_changed: impl FnMut(),
    mut on_real_vin: impl FnMut(&str),
) -> obd_core::Result<(AdapterInfo, obd_core::elm327::VehicleIdentity, Option<f64>)> {
    let identity = elm.try_read_vehicle_identity()?;
    let is_demo = elm.info.transport.starts_with("Demo");
    let previous = stored_identity
        .lock()
        .map_err(|_| ObdError::Connection("internal state poisoned: identity".into()))?
        .vin
        .clone();
    if previous
        .as_ref()
        .zip(identity.vin.as_ref())
        .is_some_and(|(old, new)| !old.eq_ignore_ascii_case(new))
    {
        on_vin_changed();
    }
    if let Some(v) = &identity.vin
        && !is_demo
    {
        on_real_vin(v);
    }
    *stored_identity
        .lock()
        .map_err(|_| ObdError::Connection("internal state poisoned: identity".into()))? =
        identity.clone();
    Ok((elm.info.clone(), identity, elm.battery_voltage().ok()))
}

#[tauri::command]
pub(crate) async fn read_vehicle_info(
    connection_id: u64,
    link_revision: u64,
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<VehicleInfo> {
    let (adapter, identity, voltage) =
        on_current_link(&state, connection_id, link_revision, move |elm| {
            let state = app.state::<AppState>();
            refresh_vehicle_info_on_elm(
                elm,
                &state.identity,
                || {
                    debug::suspend_vehicle_capture(&state);
                    state.stop_active_recording(&app);
                },
                |v| debug::DIARY.add_vin(v),
            )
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
pub(crate) async fn send_raw(
    connection_id: u64,
    link_revision: u64,
    app: AppHandle,
    state: State<'_, AppState>,
    command: String,
    timeout_ms: Option<u64>,
) -> CmdResult<String> {
    // Read-only: commands that would write to the car or the adapter never
    // leave the program (see obd_core::safety). Demo-only ATSIM... commands
    // are accepted only for the virtual car and re-checked inside send_checked.
    let checked = if state.is_demo() {
        obd_core::safety::CheckedCommand::new_for_demo(&command)
    } else {
        obd_core::safety::CheckedCommand::new(&command)
    }
    .map_err(|b| CmdError::other(b.code(), command.trim()))?;
    let changes_setup = obd_core::safety::changes_adapter_setup(&command);
    let t = Duration::from_millis(timeout_ms.unwrap_or(5_000).clamp(100, 60_000));
    on_current_link(&state, connection_id, link_revision, move |elm| {
        let app_state = app.state::<AppState>();
        let terminal = &app_state.terminal_changed_setup;
        if !terminal.load(Ordering::Relaxed) {
            elm.standard_addressing()?;
        }
        if changes_setup {
            terminal.store(true, Ordering::Relaxed);
        }
        elm.send_checked(&checked, t)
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
pub(crate) async fn restore_adapter(
    connection_id: u64,
    link_revision: u64,
    app: AppHandle,
    state: State<'_, AppState>,
) -> CmdResult<bool> {
    on_current_link(&state, connection_id, link_revision, move |elm| {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_test_guard_resets_flag_on_normal_drop_and_unwind() {
        let slot = Mutex::new(None);
        let (first, old_token) = LinkTestGuard::start(&slot).unwrap();
        assert!(LinkTestGuard::start(&slot).is_err());
        drop(first);
        assert!(slot.lock().unwrap().is_none());
        let result = std::panic::catch_unwind(|| {
            let (_second, token) = LinkTestGuard::start(&slot).unwrap();
            old_token.store(true, Ordering::Release);
            assert!(!token.load(Ordering::Acquire));
            panic!("simulated cancellation/panic");
        });
        assert!(result.is_err());
        assert!(slot.lock().unwrap().is_none());
    }

    #[test]
    fn b4_demo_capture_guard_clears_on_abort_and_keeps_on_commit() {
        let _serial = debug::DEMO_CAPTURE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        debug::set_demo_capture(false);

        // Cancelled before publishing (either before open_adapter or during discovery): resets to false.
        {
            let _guard = DemoCaptureGuard::enter(true);
            assert!(debug::demo_capture_active());
        }
        assert!(!debug::demo_capture_active());

        // Subsequent real attempt keeps demo capture off.
        {
            let guard = DemoCaptureGuard::enter(false);
            assert!(!debug::demo_capture_active());
            guard.commit();
        }
        assert!(!debug::demo_capture_active());

        // Successful Demo commits and stays active until close_connection clears it.
        {
            let guard = DemoCaptureGuard::enter(true);
            assert!(debug::demo_capture_active());
            guard.commit();
        }
        assert!(debug::demo_capture_active());
        debug::set_demo_capture(false);
    }

    #[test]
    fn m2_read_vehicle_info_propagates_reset_preserves_identity_and_skips_atrv() {
        use obd_core::elm327::{ElmConfig, VehicleIdentity};
        use obd_core::transport::Transport;
        use obd_core::transport::scripted::ScriptedTransport;

        struct RecordingTransport {
            inner: ScriptedTransport,
            sent: Arc<Mutex<Vec<String>>>,
        }

        impl Transport for RecordingTransport {
            fn write_all(&mut self, data: &[u8]) -> obd_core::Result<()> {
                self.sent
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(data).trim().to_string());
                self.inner.write_all(data)
            }
            fn read(&mut self, buf: &mut [u8], timeout: Duration) -> obd_core::Result<usize> {
                self.inner.read(buf, timeout)
            }
            fn describe(&self) -> String {
                "recording".into()
            }
        }

        let sent = Arc::new(Mutex::new(Vec::new()));
        let t = ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("090A", "STN2120 v5.6.5\r>")
            .expect("ATH0", "OK\r>")
            .expect("ATRV", "12.6V\r>");
        let mut elm = Elm327::new(
            Box::new(RecordingTransport {
                inner: t,
                sent: sent.clone(),
            }),
            ElmConfig {
                command_timeout_ms: 100,
                ..Default::default()
            },
        );
        elm.info.protocol_number = "6".into();

        let previous = VehicleIdentity {
            vin: Some("1HGCM82633A004352".into()),
            ecu_name: Some("ECM".into()),
            ..Default::default()
        };
        let stored = Mutex::new(previous.clone());
        let mut vin_changed = false;
        let mut recorded_vin = false;

        let err = refresh_vehicle_info_on_elm(
            &mut elm,
            &stored,
            || vin_changed = true,
            |_| recorded_vin = true,
        )
        .unwrap_err();
        assert!(matches!(err, ObdError::AdapterReset), "got {err:?}");
        assert_eq!(
            stored.lock().unwrap().vin,
            previous.vin,
            "previous identity must be preserved on fatal identity error"
        );
        assert_eq!(stored.lock().unwrap().ecu_name, previous.ecu_name);
        assert!(!vin_changed);
        assert!(!recorded_vin);
        let cmds = sent.lock().unwrap().clone();
        assert!(
            !cmds.iter().any(|c| c.eq_ignore_ascii_case("ATRV")),
            "ATRV must not run after fatal identity error; sent={cmds:?}"
        );
    }
}
