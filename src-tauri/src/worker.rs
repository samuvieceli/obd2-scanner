//! The connection worker: one thread owns the adapter.
//!
//! Serial ports and sockets must not be used from two places at once, so a
//! single background thread owns the [`Elm327`] driver. UI commands are sent
//! to it as closures through a channel and run between live-data reads, so
//! the screen stays responsive while data is being polled.
//!
//! The worker also keeps the link alive (see `obd_core::health`):
//! * a frozen or rebooted adapter is reset and reconfigured (`recover`);
//! * a lost link (Bluetooth out of range, cable pulled) is reopened with
//!   growing pauses, for up to 3 minutes, when automatic reconnection is on;
//! * while idle, a quiet `ATRV` every 10 s notices a dropped link early.
//!
//! Every change is announced to the UI with a `link-status` event.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use obd_core::ObdError;
use obd_core::blackbox::FaultWatch;
use obd_core::elm327::{AdapterInfo, Elm327};
use obd_core::health::{self, Action, LinkHealth, Outcome, VehicleHealth};
use obd_core::interpret::Interpreter;
use obd_core::maker;
use obd_core::optimize;
use obd_core::pid::{self, BATTERY_VOLTAGE_KEY};
use obd_core::session::{Frame, LinkStats, Snapshot, Values};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::CmdError;
use crate::recorder::Recorder;

/// Opens the same adapter again (same port, same settings).
pub type Reopen =
    Box<dyn FnMut(Instant, Arc<AtomicBool>, &AdapterInfo) -> Result<Elm327, CmdError> + Send>;

type Job = Box<dyn FnOnce(&mut Elm327) + Send>;

enum Msg {
    Run { job: Job, interrupts_live: bool },
    SetLive(Vec<String>, bool, PollingMode),
    Stop,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PollingMode {
    #[default]
    Normal,
    Guided,
    Performance,
    Precise,
}

pub struct Worker {
    pub connection_id: u64,
    cancelled: Arc<AtomicBool>,
    recording_gate: Arc<Mutex<RecordingGate>>,
    tx: Sender<Msg>,
    handle: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct RecordingGate {
    revision: u64,
    suspended: bool,
}

/// Event sent to the UI after every polling cycle.
#[derive(Serialize, Clone)]
pub struct LiveFrame {
    pub connection_id: u64,
    pub t_ms: u64,
    pub values: HashMap<String, f64>,
    pub speed_age_ms: Option<u64>,
    pub precise: bool,
    pub sources: HashMap<String, u32>,
    /// Selected parameters without a valid sample in this cycle.
    pub missing: Vec<String>,
    /// Parameters that reached the failure limit in this cycle.
    pub deferred: Vec<String>,
    /// Polling cycles per second.
    pub rate_hz: f64,
    /// Valid parameter samples per second, including multiple samples in one cycle.
    pub samples_per_s: f64,
}

/// Event sent to the UI when the state of the link changes.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LinkStatus {
    pub connection_id: u64,
    pub link_revision: u64,
    /// `recovering`, `recovered`, `vehicle_silent`, `reconnecting` or `reconnected`.
    pub state: &'static str,
    /// Reconnection attempt number (1-based), 0 otherwise.
    pub attempt: u32,
    /// Seconds until the next reconnection attempt.
    pub next_in_s: u64,
    pub adapter: Option<AdapterInfo>,
    pub error: Option<CmdError>,
}

/// Connection profile in use, sent to the screen as `link-optimization`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptimizationEvent {
    pub connection_id: u64,
    pub link_revision: u64,
    pub update: u64,
    #[serde(flatten)]
    pub status: optimize::OptimizationStatus,
}

pub(crate) fn optimization_update(
    app: &AppHandle,
    connection_id: u64,
    link_revision: u64,
    status: optimize::OptimizationStatus,
) -> OptimizationEvent {
    let update = app
        .state::<crate::AppState>()
        .optimization_update
        .fetch_add(1, Ordering::Relaxed)
        + 1;
    OptimizationEvent {
        connection_id,
        link_revision,
        update,
        status,
    }
}

/// Writes the connection profile state in the debug diary (never for the
/// demo, rule P18) and tells the screen.
pub(crate) fn report_optimization(
    app: &AppHandle,
    connection_id: u64,
    link_revision: u64,
    elm: &Elm327,
    status: &optimize::OptimizationStatus,
) {
    if !elm.info.transport.starts_with("Demo") {
        crate::debug::link("connection profile", serde_json::to_value(status).ok());
    }
    let _ = app.emit(
        "link-optimization",
        optimization_update(app, connection_id, link_revision, status.clone()),
    );
}

const MAX_FAILURES: u32 = 3;
const RETRY_INTERVAL: Duration = Duration::from_secs(10);
const RETRY_SPACING: Duration = Duration::from_secs(2);
/// Idle "are you there?" interval.
const PING_EVERY: Duration = Duration::from_secs(10);
/// Pause after the car stopped answering (ignition off), before trying again.
const VEHICLE_SILENT_PAUSE: Duration = Duration::from_secs(5);
/// The car did not answer when the connection opened: the worker keeps
/// looking for it this long, even with no live reading, so it connects on its
/// own once the ignition is turned on. Not forever: an adapter left in the
/// car would keep calling it. "Try again" still works after that.
const AUTO_RETRY_FOR: Duration = Duration::from_secs(120);

impl Worker {
    /// `reopen` enables automatic reconnection.
    pub fn spawn(
        mut elm: Elm327,
        vehicle_ready: bool,
        app: AppHandle,
        recorder: Arc<Mutex<Recorder>>,
        reopen: Option<Reopen>,
        cancelled: Arc<AtomicBool>,
        connection_id: u64,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<Msg>();
        let stop = cancelled.clone();
        let revision = app
            .state::<crate::AppState>()
            .link_revision
            .load(Ordering::Acquire);
        let recording_gate = Arc::new(Mutex::new(RecordingGate {
            revision,
            suspended: false,
        }));
        let capture_gate = recording_gate.clone();
        elm.set_cancellation(stop.clone());
        let mut vehicle = VehicleHealth::default();
        vehicle.record_cycle(vehicle_ready, vehicle_ready, Instant::now());
        let handle = std::thread::Builder::new()
            .name("obd-worker".into())
            .spawn(move || {
                let mut link = Link {
                    elm,
                    app,
                    reopen,
                    health: LinkHealth::new(),
                    vehicle,
                    first_sample_after_recovery: None,
                    waiting: (!vehicle_ready)
                        .then(|| VehicleWait::after_open("recovered", Instant::now())),
                    cancelled: stop,
                    recording_gate: capture_gate,
                    paused_until: None,
                    generation: 0,
                    connection_id,
                    stats: LinkStatsTracker::new(Instant::now()),
                };
                run_loop(&mut link, &rx, &recorder);
                link.elm.finish_live_reading();
                // Connection closed: the minutes after a fault collected so
                // far are better than nothing.
                finish_blackbox(&link.app);
            })
            .expect("spawn worker thread");
        Self {
            connection_id,
            cancelled,
            recording_gate,
            tx,
            handle: Some(handle),
        }
    }

    /// Queues `f` to run on the worker thread (between live-data reads).
    pub fn call_async<F>(&self, interrupts_live: bool, f: F) -> Result<(), ObdError>
    where
        F: FnOnce(&mut Elm327) + Send + 'static,
    {
        self.tx
            .send(Msg::Run {
                job: Box::new(f),
                interrupts_live,
            })
            .map_err(|_| ObdError::NotConnected)
    }

    pub fn set_live(&self, keys: Vec<String>, on: bool, mode: PollingMode) -> Result<(), ObdError> {
        self.tx
            .send(Msg::SetLive(keys, on, mode))
            .map_err(|_| ObdError::NotConnected)
    }

    pub(crate) fn recording_suspended(&self) -> bool {
        self.recording_gate.lock().unwrap().suspended
    }

    pub(crate) fn set_recording_suspended(&self, suspended: bool, revision: u64) -> bool {
        let mut gate = self.recording_gate.lock().unwrap();
        if gate.revision != revision {
            return false;
        }
        gate.suspended = suspended;
        true
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Msg::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn is_fatal(e: &ObdError) -> bool {
    matches!(
        e,
        ObdError::Io(_) | ObdError::Connection(_) | ObdError::Port(..) | ObdError::NotConnected
    )
}

/// The adapter plus everything needed to keep it reachable.
struct Link {
    elm: Elm327,
    app: AppHandle,
    reopen: Option<Reopen>,
    health: LinkHealth,
    vehicle: VehicleHealth,
    first_sample_after_recovery: Option<(Instant, Option<Duration>)>,
    waiting: Option<VehicleWait>,
    cancelled: Arc<AtomicBool>,
    recording_gate: Arc<Mutex<RecordingGate>>,
    /// No polling until then (the car stopped answering).
    paused_until: Option<Instant>,
    /// Counts recoveries and reconnections, so a polling cycle can tell
    /// that the adapter was reset under it.
    generation: u64,
    connection_id: u64,
    stats: LinkStatsTracker,
}

const MAX_LATENCY_SAMPLES: usize = 4096;

struct LinkStatsTracker {
    recording_id: Option<String>,
    started_at: Instant,
    ok_cycles: u64,
    retries: u64,
    timeouts: u64,
    recoveries: u64,
    ecu_latencies_ms: BTreeMap<String, Vec<f64>>,
}

impl LinkStatsTracker {
    fn new(now: Instant) -> Self {
        Self {
            recording_id: None,
            started_at: now,
            ok_cycles: 0,
            retries: 0,
            timeouts: 0,
            recoveries: 0,
            ecu_latencies_ms: BTreeMap::new(),
        }
    }

    fn sync_recording(&mut self, active_id: Option<&str>, now: Instant) {
        if self.recording_id.as_deref() != active_id {
            self.recording_id = active_id.map(str::to_owned);
            self.started_at = now;
            self.ok_cycles = 0;
            self.retries = 0;
            self.timeouts = 0;
            self.recoveries = 0;
            self.ecu_latencies_ms.clear();
        }
    }

    fn record_request(
        &mut self,
        result: &Result<GroupReadings, ObdError>,
        elapsed: Duration,
        split: bool,
    ) {
        if matches!(result, Err(ObdError::Timeout)) {
            self.timeouts += 1;
        }
        if split || matches!(result, Err(ObdError::Bus(_) | ObdError::Parse(_))) {
            self.retries += 1;
        }
        if let Ok(got) = result {
            let ms = elapsed.as_secs_f64() * 1000.0;
            if ms.is_finite() {
                let mut seen_ecus = HashSet::new();
                for (_, _, sender) in got {
                    if let Some(ecu) = sender
                        && seen_ecus.insert(*ecu)
                    {
                        let buf = self
                            .ecu_latencies_ms
                            .entry(format!("{ecu:03X}"))
                            .or_default();
                        if buf.len() >= MAX_LATENCY_SAMPLES {
                            // Keep a representative half when full.
                            let mut kept = Vec::with_capacity(MAX_LATENCY_SAMPLES / 2);
                            for (i, &val) in buf.iter().enumerate() {
                                if i % 2 == 0 {
                                    kept.push(val);
                                }
                            }
                            *buf = kept;
                        }
                        buf.push(ms);
                    }
                }
            }
        }
    }

    fn record_ok_cycle(&mut self) {
        self.ok_cycles += 1;
    }

    fn record_recovery(&mut self) {
        self.recoveries += 1;
    }

    fn snapshot(&self, now: Instant) -> LinkStats {
        let elapsed_s = now.saturating_duration_since(self.started_at).as_secs_f64();
        let rate_hz = if elapsed_s > 0.0 && self.ok_cycles > 0 {
            ((self.ok_cycles as f64 / elapsed_s) * 100.0).round() / 100.0
        } else {
            0.0
        };
        let mut ecu_p50_ms = BTreeMap::new();
        let mut ecu_p95_ms = BTreeMap::new();
        for (ecu, samples) in &self.ecu_latencies_ms {
            if samples.is_empty() {
                continue;
            }
            let mut sorted = samples.clone();
            sorted.sort_unstable_by(f64::total_cmp);
            let pct = |p: f64| {
                let pos = p * (sorted.len() - 1) as f64;
                let lo = pos.floor() as usize;
                let hi = pos.ceil() as usize;
                let v = sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo as f64);
                (v * 100.0).round() / 100.0
            };
            ecu_p50_ms.insert(ecu.clone(), pct(0.50));
            ecu_p95_ms.insert(ecu.clone(), pct(0.95));
        }
        LinkStats {
            rate_hz,
            ok_cycles: self.ok_cycles,
            retries: self.retries,
            timeouts: self.timeouts,
            recoveries: self.recoveries,
            ecu_p50_ms,
            ecu_p95_ms,
        }
    }
}

#[derive(Clone, Copy)]
struct VehicleWait {
    started: Instant,
    next: Instant,
    recovered_state: &'static str,
    /// Until then the car is looked for even with no live reading (the car
    /// did not answer when the connection opened).
    look_until: Option<Instant>,
}

impl VehicleWait {
    fn new(recovered_state: &'static str, now: Instant) -> Self {
        Self {
            started: now,
            next: now + VEHICLE_SILENT_PAUSE,
            recovered_state,
            look_until: None,
        }
    }

    /// The adapter opened or reopened, but the car has yet to answer.
    fn after_open(recovered_state: &'static str, now: Instant) -> Self {
        Self {
            look_until: Some(now + AUTO_RETRY_FOR),
            ..Self::new(recovered_state, now)
        }
    }

    fn after_check(previous: Option<Self>, now: Instant) -> Self {
        let mut wait = previous.unwrap_or_else(|| Self::new("recovered", now));
        wait.next = now + VEHICLE_SILENT_PAUSE;
        wait
    }

    /// Time for the next look: always while reading live data, and for a
    /// while after a connection opened with the car silent.
    fn due(&self, polling: bool, now: Instant) -> bool {
        now >= self.next && (polling || self.look_until.is_some_and(|until| now < until))
    }
}

/// The car found after a reconnection, compared by VIN.
#[derive(Debug, PartialEq, Eq)]
enum VehicleAfterReconnect {
    Same,
    Other,
    /// The car gives no VIN now: it cannot be told from another one, so the
    /// recording remains suspended until the person confirms.
    Unconfirmed,
}

fn vehicle_after_reconnect(previous: Option<&str>, current: Option<&str>) -> VehicleAfterReconnect {
    match (previous, current) {
        (_, None) => VehicleAfterReconnect::Unconfirmed,
        (Some(before), Some(now)) if before.eq_ignore_ascii_case(now) => {
            VehicleAfterReconnect::Same
        }
        _ => VehicleAfterReconnect::Other,
    }
}

fn reconcile_identity_after_reconnect(
    identity: &mut obd_core::elm327::VehicleIdentity,
    current_vin: Option<String>,
) -> VehicleAfterReconnect {
    let vehicle = vehicle_after_reconnect(identity.vin.as_deref(), current_vin.as_deref());
    if vehicle == VehicleAfterReconnect::Other {
        *identity = obd_core::elm327::VehicleIdentity {
            vin: current_vin,
            ..Default::default()
        };
    }
    vehicle
}

fn classify_outcome<T>(link_lost: bool, r: &Result<T, ObdError>) -> Outcome {
    if link_lost {
        Outcome::LinkLost
    } else {
        Outcome::of(r)
    }
}

/// Answer of [`Link::act`]: keep going or stop the worker.
enum Flow {
    Go,
    Stop,
}

impl Link {
    fn status(&self, state: &'static str) -> LinkStatus {
        LinkStatus {
            connection_id: self.connection_id,
            link_revision: self
                .app
                .state::<crate::AppState>()
                .link_revision
                .load(Ordering::Relaxed),
            state,
            attempt: 0,
            next_in_s: 0,
            adapter: None,
            error: None,
        }
    }

    /// Tells the screen (and the debug diary) which connection profile is
    /// in use now, after a check or a fallback to the standard mode.
    fn optimization_changed(&self, status: optimize::OptimizationStatus) {
        let revision = self
            .app
            .state::<crate::AppState>()
            .link_revision
            .load(Ordering::Relaxed);
        report_optimization(&self.app, self.connection_id, revision, &self.elm, &status);
    }

    fn clear_optimization(&mut self) {
        if !self.elm.wanted_optimization().is_standard() {
            optimize::apply(&mut self.elm, optimize::LinkOptimization::STANDARD);
        }
    }

    fn emit(&self, s: LinkStatus) {
        if !self.elm.info.transport.starts_with("Demo") {
            note_link(&s);
        }
        let _ = self.app.emit("link-status", s);
    }

    fn emit_loss(&self, error: CmdError) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.app
            .state::<crate::AppState>()
            .stop_active_recording(&self.app);
        let _ = self.app.emit(
            "connection-lost",
            serde_json::json!({
                "connectionId": self.connection_id, "error": error,
            }),
        );
    }

    /// New adapter details for later commands (reports, recordings).
    fn publish_adapter(&self) {
        let state = self.app.state::<crate::AppState>();
        *state.adapter.lock().unwrap() = Some(self.elm.info.clone());
    }

    fn wait_for_vehicle(&mut self, error: ObdError, wait: VehicleWait) {
        self.app
            .state::<crate::AppState>()
            .link_revision
            .fetch_add(1, Ordering::Relaxed);
        self.suspend_capture();
        self.clear_optimization();
        self.generation += 1;
        self.paused_until = None;
        let now = Instant::now();
        if crate::debug::on() {
            crate::debug::perf(
                "vehicle stopped responding",
                serde_json::json!({
                    "since_last_reply_ms": self.vehicle.since_reply(now).map(|d| d.as_millis()),
                    "reason": error.code(),
                }),
            );
        }
        self.waiting = Some(wait);
        self.emit(LinkStatus {
            next_in_s: VEHICLE_SILENT_PAUSE.as_secs(),
            error: Some(error.into()),
            ..self.status("vehicle_silent")
        });
    }

    /// Resume in Standard while the window confirms the vehicle's identity.
    fn vehicle_back(&mut self, ctx: &mut Ctx, state: &'static str, attempt: u32) {
        if self.verify_vehicle() {
            ctx.reset_fault_checks = true;
        }
        let now = Instant::now();
        if let Some(wait) = self.waiting.take()
            && crate::debug::on()
        {
            crate::debug::perf(
                "vehicle answered again",
                serde_json::json!({
                    "wait_ms": now.saturating_duration_since(wait.started).as_millis(),
                }),
            );
        }
        self.generation += 1;
        self.paused_until = None;
        self.health.reset();
        self.first_sample_after_recovery = Some((now, self.vehicle.since_reply(now)));
        self.vehicle.record_cycle(true, true, now);
        ctx.failures.clear();
        ctx.next_sample.clear();
        ctx.empty_cycles = 0;
        self.publish_adapter();
        self.emit(LinkStatus {
            attempt,
            adapter: Some(self.elm.info.clone()),
            ..self.status(state)
        });
    }

    fn verify_vehicle(&mut self) -> bool {
        let state = self.app.state::<crate::AppState>();
        if self.elm.info.transport.starts_with("Demo") {
            return false;
        }
        let previous_vin = state.identity.lock().unwrap().vin.clone();
        let current_vin = self.elm.read_vin();
        let vehicle = vehicle_after_reconnect(previous_vin.as_deref(), current_vin.as_deref());
        if vehicle == VehicleAfterReconnect::Same {
            return false;
        }
        self.suspend_capture();
        if vehicle == VehicleAfterReconnect::Other {
            state.stop_active_recording(&self.app);
        }
        reconcile_identity_after_reconnect(&mut state.identity.lock().unwrap(), current_vin);
        true
    }

    fn suspend_capture(&self) {
        if self.elm.info.transport.starts_with("Demo") {
            return;
        }
        let state = self.app.state::<crate::AppState>();
        let revision = state.link_revision.load(Ordering::Acquire);
        *self.recording_gate.lock().unwrap() = RecordingGate {
            revision,
            suspended: true,
        };
        crate::blackbox::suspend_vehicle_capture(&self.app, &state);
        crate::debug::suspend_vehicle_capture(&state);
    }

    /// Records transport health. ECU silence is tracked separately by cycle.
    fn observe<T>(&mut self, r: &Result<T, ObdError>, rx: &Receiver<Msg>, ctx: &mut Ctx) -> Flow {
        if self.cancelled.load(Ordering::Relaxed) {
            return Flow::Stop;
        }
        let outcome = classify_outcome(self.elm.link_lost(), r);
        match self.health.record(outcome) {
            Action::Continue => Flow::Go,
            Action::Recover => self.recover(rx, ctx, outcome == Outcome::AdapterReset),
            Action::Reconnect => self.reconnect(rx, ctx, None),
        }
    }

    fn recover(&mut self, rx: &Receiver<Msg>, ctx: &mut Ctx, adapter_restarted: bool) -> Flow {
        self.stats.record_recovery();
        self.app
            .state::<crate::AppState>()
            .link_revision
            .fetch_add(1, Ordering::Relaxed);
        self.suspend_capture();
        self.clear_optimization();
        self.generation += 1;
        self.emit(self.status("recovering"));
        if let Err(error) = self.elm.verify_adapter() {
            return self.reconnect(rx, ctx, Some(error.into()));
        }
        // A live adapter can report a quiet bus. Reset only if it rebooted
        // or a known read times out despite the adapter answering ATI.
        let contact = if adapter_restarted {
            Err(ObdError::AdapterReset)
        } else {
            self.elm.reconnect_vehicle().map(|_| ())
        };
        let result = match contact {
            Err(ObdError::Timeout | ObdError::AdapterReset) => {
                self.elm.reset_adapter().and_then(|_| {
                    self.app
                        .state::<crate::AppState>()
                        .terminal_changed_setup
                        .store(false, Ordering::Relaxed);
                    self.elm.reconnect_vehicle().map(|_| ())
                })
            }
            other => other,
        };
        self.health.reset();
        let wait = VehicleWait::after_check(self.waiting, Instant::now());
        match result {
            Ok(()) => self.vehicle_back(ctx, wait.recovered_state, 0),
            Err(error) if is_fatal(&error) || self.elm.link_lost() => {
                return self.reconnect(rx, ctx, Some(error.into()));
            }
            Err(error) => self.wait_for_vehicle(error, wait),
        }
        Flow::Go
    }

    fn probe_waiting_vehicle(&mut self, rx: &Receiver<Msg>, ctx: &mut Ctx) -> Flow {
        let Some(wait) = &mut self.waiting else {
            return Flow::Go;
        };
        wait.next = Instant::now() + VEHICLE_SILENT_PAUSE;
        let state = wait.recovered_state;
        // The car never answered on this connection: no protocol to check
        // yet, so search for it (without trying each protocol one by one).
        let found = if self.elm.info.known_protocol().is_none() {
            self.elm.find_vehicle().map(|_| ())
        } else {
            self.elm.reconnect_vehicle().map(|_| ())
        };
        match found {
            Ok(()) => self.vehicle_back(ctx, state, 0),
            Err(error) if is_fatal(&error) || self.elm.link_lost() => {
                return self.reconnect(rx, ctx, Some(error.into()));
            }
            Err(error) => {
                if let Flow::Stop = self.observe(&Err::<(), _>(error), rx, ctx) {
                    return Flow::Stop;
                }
            }
        }
        if let Some(wait) = &mut self.waiting {
            wait.next = Instant::now() + VEHICLE_SILENT_PAUSE;
        }
        Flow::Go
    }

    /// Closes the port and opens it again, with growing pauses, until it
    /// works, the user disconnects or [`health::RECONNECT_GIVE_UP`] passes.
    fn reconnect(&mut self, rx: &Receiver<Msg>, ctx: &mut Ctx, cause: Option<CmdError>) -> Flow {
        if self.cancelled.load(Ordering::Relaxed) {
            return Flow::Stop;
        }
        self.app
            .state::<crate::AppState>()
            .link_revision
            .fetch_add(1, Ordering::Relaxed);
        self.suspend_capture();
        let deadline = Instant::now() + health::RECONNECT_GIVE_UP;
        let mut last =
            cause.unwrap_or_else(|| CmdError::from(ObdError::Connection("link lost".into())));
        self.generation += 1;
        self.elm.close();
        if self.reopen.is_none() {
            crate::debug::error("connection lost", serde_json::to_value(&last).ok());
            self.emit_loss(last);
            return Flow::Stop;
        }
        let previous = self.elm.info.clone();
        let mut attempt = 0;
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            attempt += 1;
            let wait = health::reconnect_delay(attempt).min(remaining);
            self.emit(LinkStatus {
                attempt,
                next_in_s: wait.as_secs(),
                error: Some(last.clone()),
                ..self.status("reconnecting")
            });
            let until = Instant::now() + wait;
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                match rx.recv_timeout(left) {
                    Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return Flow::Stop,
                    Ok(Msg::Run { .. }) => {}
                    Ok(Msg::SetLive(keys, on, mode)) => ctx.configure(keys, on, mode),
                    Err(RecvTimeoutError::Timeout) => break,
                }
            }
            if self.cancelled.load(Ordering::Relaxed) {
                return Flow::Stop;
            }
            if Instant::now() >= deadline {
                break;
            }
            let mut elm =
                match self.reopen.as_mut().unwrap()(deadline, self.cancelled.clone(), &previous) {
                    Ok(elm) => elm,
                    Err(error) => {
                        last = error;
                        continue;
                    }
                };
            let result = elm.reconnect_vehicle().map(|_| ());
            if self.cancelled.load(Ordering::Relaxed) {
                return Flow::Stop;
            }
            if Instant::now() >= deadline {
                break;
            }
            match result {
                Err(error)
                    if is_fatal(&error)
                        || elm.link_lost()
                        || matches!(error, ObdError::AdapterReset) =>
                {
                    last = error.into();
                    continue;
                }
                Err(ObdError::Timeout) => {
                    if let Err(error) = elm.verify_adapter() {
                        last = error.into();
                        continue;
                    }
                }
                _ => {}
            }
            if Instant::now() >= deadline {
                break;
            }
            elm.set_deadline(None);
            self.elm = elm;
            self.app
                .state::<crate::AppState>()
                .terminal_changed_setup
                .store(false, Ordering::Relaxed);
            self.health.reset();
            ctx.observed.clear();
            ctx.smaller_groups.clear();
            match result {
                Ok(()) => self.vehicle_back(ctx, "reconnected", attempt),
                Err(error) => {
                    self.publish_adapter();
                    self.wait_for_vehicle(
                        error,
                        VehicleWait::after_open("reconnected", Instant::now()),
                    );
                }
            }
            self.stats.record_recovery();
            return Flow::Go;
        }
        if self.cancelled.load(Ordering::Relaxed) {
            return Flow::Stop;
        }
        crate::debug::error(
            "connection lost, gave up reconnecting",
            serde_json::to_value(&last).ok(),
        );
        self.emit_loss(last);
        Flow::Stop
    }
}

/// Shortest polling cycle when nothing answers (no busy loop on a quiet car).
const EMPTY_CYCLE_MS: u64 = 200;
/// Quiet cycles in a row before the pause between them grows.
const EMPTY_CYCLES_BEFORE_BACKOFF: u32 = 3;
/// Longest pause between cycles while nothing answers.
const EMPTY_BACKOFF_MAX: Duration = Duration::from_secs(5);

/// Polling settings changed by UI messages.
struct Ctx {
    live: Vec<String>,
    polling: bool,
    live_revision: u64,
    mode: PollingMode,
    precise_until: Option<Instant>,
    last_attempt: HashMap<String, Instant>,
    failures: HashMap<String, ReadFailures>,
    observed: HashSet<String>,
    next_sample: HashMap<String, Instant>,
    next_probe: Instant,
    smaller_groups: HashSet<Vec<u8>>,
    /// Connection profile in use: requests that fit one CAN frame.
    short_groups: bool,
    /// Polling cycles in a row where nothing answered.
    empty_cycles: u32,
    reset_fault_checks: bool,
}

#[derive(Default)]
struct ReadFailures {
    count: u32,
    retry_at: Option<Instant>,
}

impl ReadFailures {
    fn record(&mut self, confirmed: bool, now: Instant) -> bool {
        self.count = self.count.saturating_add(1);
        if self.count >= MAX_FAILURES {
            self.retry_at = confirmed.then_some(now + RETRY_INTERVAL);
        }
        self.count == MAX_FAILURES
    }
}

impl Ctx {
    fn new(now: Instant) -> Self {
        Self {
            live: Vec::new(),
            polling: false,
            live_revision: 0,
            mode: PollingMode::Normal,
            precise_until: None,
            last_attempt: HashMap::new(),
            failures: HashMap::new(),
            observed: HashSet::new(),
            next_sample: HashMap::new(),
            next_probe: now,
            smaller_groups: HashSet::new(),
            short_groups: false,
            empty_cycles: 0,
            reset_fault_checks: false,
        }
    }

    fn set_live(&mut self, keys: Vec<String>) {
        if keys == self.live {
            return;
        }
        self.live_revision += 1;
        self.failures.retain(|key, _| keys.contains(key));
        self.next_sample.retain(|key, _| keys.contains(key));
        self.smaller_groups.clear();
        self.live = keys;
    }

    fn set_polling(&mut self, on: bool) {
        if on != self.polling {
            self.live_revision += 1;
        }
        if on && !self.polling {
            self.failures.clear();
            self.next_sample.clear();
        }
        self.polling = on;
    }

    fn configure(&mut self, keys: Vec<String>, on: bool, mode: PollingMode) {
        self.set_live(keys);
        self.set_polling(on);
        self.set_mode(mode, Instant::now());
    }

    fn set_mode(&mut self, mode: PollingMode, now: Instant) {
        if mode == self.mode {
            return;
        }
        self.mode = mode;
        self.live_revision += 1;
        self.precise_until = (mode == PollingMode::Precise).then(|| now + Duration::from_secs(120));
        self.last_attempt.clear();
        self.next_sample.clear();
    }

    fn expire_precision(&mut self, now: Instant) {
        if self.precise_until.is_some_and(|until| now >= until) {
            self.set_mode(PollingMode::Performance, now);
        }
    }

    fn finish_group(
        &mut self,
        group: &Group,
        result: &Result<GroupReadings, ObdError>,
        now: Instant,
    ) -> bool {
        let split = should_split_group(group, result);
        if split {
            self.smaller_groups.insert(group.pids.clone());
        } else {
            self.schedule_next(group, now);
        }
        split
    }

    fn record_missing(
        &mut self,
        info: &AdapterInfo,
        key: &str,
        answered: bool,
        now: Instant,
    ) -> bool {
        let support = key_support(info, key);
        let observed = self.observed.contains(key);
        let confirmed = support == Some(true) || observed;
        // If nothing answered, leave established OBD parameters to the
        // quiet-vehicle backoff. Already deferred probes still move their deadline.
        let failures = self.failures.entry(key.to_owned()).or_default();
        (answered || support.is_none() || observed || failures.count >= MAX_FAILURES)
            && failures.record(confirmed, now)
    }

    fn schedule_next(&mut self, group: &Group, now: Instant) {
        for key in &group.keys {
            // Each guided test selects the signals it needs at full rate.
            // Ethanol content only needs occasional sampling.
            if self.mode == PollingMode::Guided && key != "ethanol_percent" {
                continue;
            }
            let interval = match key.as_str() {
                BATTERY_VOLTAGE_KEY => Duration::from_millis(250),
                "coolant_temp"
                | "intake_temp"
                | "ambient_temp"
                | "fuel_level"
                | "oil_temp"
                | "mfr_onix_oil_temp"
                | "odometer"
                | "run_time"
                | "baro_pressure"
                | "distance_mil"
                | "distance_since_clear"
                | "warmups_since_clear"
                | "coolant_temp_1"
                | "coolant_temp_2"
                | "intake_temp_b1s1"
                | "intake_temp_b1s2"
                | "intake_temp_b1s3"
                | "intake_temp_b2s1"
                | "intake_temp_b2s2"
                | "intake_temp_b2s3" => Duration::from_secs(1),
                "ethanol_percent" => Duration::from_secs(5),
                _ => continue,
            };
            self.next_sample.insert(key.clone(), now + interval);
        }
    }
}

fn key_support(info: &AdapterInfo, key: &str) -> Option<bool> {
    if key == BATTERY_VOLTAGE_KEY {
        None
    } else if maker::request_of(key).is_some() {
        if info.is_can() { None } else { Some(false) }
    } else {
        pid::find_by_key(key).map_or(Some(false), |def| info.pid_support(def.pid, key))
    }
}

/// One request of a polling cycle: the PIDs asked (empty = adapter battery
/// voltage), or a manufacturer request, and the live keys it answers.
struct Group {
    pids: Vec<u8>,
    maker: Option<maker::RequestId>,
    keys: Vec<String>,
}

type GroupReadings = optimize::LinkTestReadings;

fn read_group(elm: &mut Elm327, group: &Group) -> Result<GroupReadings, ObdError> {
    match (group.maker, group.pids.as_slice()) {
        (Some(id), _) => maker::read(elm, id, &group.keys).map(|values| {
            let sender = maker::sender_of(id);
            values
                .into_iter()
                .map(|(key, value)| (key, value, sender))
                .collect()
        }),
        (None, []) => elm
            .battery_voltage()
            .map(|value| vec![(BATTERY_VOLTAGE_KEY.to_owned(), value, None)]),
        (None, pids) => elm.read_live_pids(pids),
    }
}

/// Splits the live keys into requests. Keys sharing a PID (or a
/// manufacturer request) are read together; unknown keys are skipped.
/// Manufacturer requests come last, so the adapter switches its addressing
/// to single control units once per cycle.
fn request_groups(
    live: &[String],
    multi: bool,
    short: bool,
    smaller: &HashSet<Vec<u8>>,
) -> Vec<Group> {
    request_groups_sized(live, if multi { 6 } else { 1 }, short, smaller)
}

/// `short`: connection profile with groups whose answer fits one CAN frame
/// (see `obd_core::optimize`), instead of `capacity` PIDs per request.
fn request_groups_sized(
    live: &[String],
    capacity: usize,
    short: bool,
    smaller: &HashSet<Vec<u8>>,
) -> Vec<Group> {
    let mut groups = Vec::new();
    let mut voltage = None;
    let mut per_pid: Vec<(u8, Vec<String>)> = Vec::new();
    let mut per_request: Vec<Group> = Vec::new();
    for key in live {
        if key == BATTERY_VOLTAGE_KEY {
            voltage = Some(Group {
                pids: vec![],
                maker: None,
                keys: vec![key.clone()],
            });
        } else if let Some(id) = maker::request_of(key) {
            match per_request.iter_mut().find(|g| g.maker == Some(id)) {
                Some(g) => g.keys.push(key.clone()),
                None => per_request.push(Group {
                    pids: vec![],
                    maker: Some(id),
                    keys: vec![key.clone()],
                }),
            }
        } else if let Some(def) = pid::find_by_key(key) {
            match per_pid.iter_mut().find(|(p, _)| *p == def.pid) {
                Some((_, keys)) => keys.push(key.clone()),
                None => per_pid.push((def.pid, vec![key.clone()])),
            }
        }
    }
    per_pid.sort_by_key(
        |(pid, _)| !matches!(pid, 0x0C | 0x0D | 0x11 | 0x14..=0x1B | 0x24..=0x2B | 0x34..=0x3B),
    );
    if short && capacity > 1 {
        let pids: Vec<u8> = per_pid.iter().map(|(pid, _)| *pid).collect();
        let mut start = 0;
        for group in optimize::single_frame_groups(&pids) {
            push_pid_group(&per_pid[start..start + group.len()], smaller, &mut groups);
            start += group.len();
        }
    } else {
        for chunk in per_pid.chunks(capacity) {
            push_pid_group(chunk, smaller, &mut groups);
        }
    }
    groups.extend(voltage);
    groups.extend(per_request);
    groups
}

fn push_pid_group(
    chunk: &[(u8, Vec<String>)],
    smaller: &HashSet<Vec<u8>>,
    groups: &mut Vec<Group>,
) {
    let pids: Vec<_> = chunk.iter().map(|(pid, _)| *pid).collect();
    if pids.len() > 1 && smaller.contains(&pids) {
        let (left, right) = chunk.split_at(chunk.len().div_ceil(2));
        push_pid_group(left, smaller, groups);
        push_pid_group(right, smaller, groups);
        return;
    }
    groups.push(Group {
        pids,
        maker: None,
        keys: chunk
            .iter()
            .flat_map(|(_, keys)| keys.iter().cloned())
            .collect(),
    });
}

/// Ordinary reads stay grouped. An overdue probe runs separately, so a
/// missing PID in a grouped response gets another chance on its own.
fn polling_groups(ctx: &mut Ctx, keys: &[String], multi: bool, now: Instant) -> Vec<Group> {
    let mut normal = Vec::new();
    let mut overdue = Vec::new();
    let mut waiting = Vec::new();
    for key in keys {
        match ctx.failures.get(key) {
            Some(f) if f.count >= MAX_FAILURES => {
                if let Some(at) = f.retry_at.filter(|at| *at <= now) {
                    overdue.push((at, key));
                }
            }
            _ if ctx.next_sample.get(key).is_none_or(|&at| at <= now) => normal.push(key.clone()),
            _ => waiting.push(key),
        }
    }
    let mut groups = if ctx.mode == PollingMode::Performance {
        performance_groups(ctx, normal, multi)
    } else {
        request_groups(&normal, multi, ctx.short_groups, &ctx.smaller_groups)
    };
    if now >= ctx.next_probe {
        overdue.sort_by_key(|(at, _)| *at);
        let keys: Vec<_> = overdue.into_iter().map(|(_, key)| key.clone()).collect();
        let mut probes = request_groups(&keys, false, false, &ctx.smaller_groups);
        // Use the request containing the oldest due key, regardless of order.
        if let Some(first) = keys.first()
            && let Some(i) = probes.iter().position(|g| g.keys.contains(first))
        {
            let probe = probes.swap_remove(i);
            for key in &probe.keys {
                if let Some(failures) = ctx.failures.get_mut(key) {
                    failures.retry_at = Some(now + RETRY_INTERVAL);
                }
            }
            groups.push(probe);
            ctx.next_probe = now + RETRY_SPACING;
        }
    }
    // A physical request can already return another selected field whose
    // regular deadline has not arrived. Take it without sending a new request.
    for key in waiting {
        let maker_request = maker::request_of(key);
        let pid = pid::find_by_key(key).map(|def| def.pid);
        if let Some(group) = groups.iter_mut().find(|group| {
            maker_request.is_some_and(|request| group.maker == Some(request))
                || pid.is_some_and(|pid| group.pids.contains(&pid))
        }) {
            group.keys.push(key.clone());
        }
    }
    groups
}

/// Uses the same grouping, intervals and failure state as the dashboard, but
/// keeps benchmark rounds away from the live frame and recording state.
pub(crate) struct LiveLinkTestSchedule {
    ctx: Ctx,
    multi: bool,
    groups: Vec<Group>,
    missing: Vec<String>,
    answered: bool,
}

impl Default for LiveLinkTestSchedule {
    fn default() -> Self {
        Self {
            ctx: Ctx::new(Instant::now()),
            multi: false,
            groups: Vec::new(),
            missing: Vec::new(),
            answered: false,
        }
    }
}

impl optimize::LinkTestSchedule for LiveLinkTestSchedule {
    fn reset(&mut self, pids: &[u8], mode: optimize::LinkOptimization, multi: bool) {
        *self = Self::default();
        self.multi = multi;
        self.ctx.short_groups = multi && mode.short_groups;
        self.ctx.set_live(
            pids.iter()
                .filter_map(|&pid| pid::find(pid).map(|def| def.key.to_owned()))
                .collect(),
        );
    }

    fn next_groups(&mut self, elm: &Elm327, now: Instant) -> Vec<Vec<u8>> {
        for key in self.missing.drain(..) {
            self.ctx.record_missing(&elm.info, &key, self.answered, now);
        }
        self.answered = false;
        let keys = self.ctx.live.clone();
        self.groups = polling_groups(&mut self.ctx, &keys, self.multi, now);
        self.groups.iter().map(|group| group.pids.clone()).collect()
    }

    fn observe(&mut self, pids: &[u8], result: &Result<GroupReadings, ObdError>, started: Instant) {
        let Some(group) = self.groups.iter().find(|group| group.pids == pids) else {
            return;
        };
        let split = self.ctx.finish_group(group, result, started);
        for key in &group.keys {
            if result.as_ref().is_ok_and(|got| {
                got.iter()
                    .any(|(k, value, _)| k == key && value.is_finite())
            }) {
                self.answered = true;
                self.ctx.observed.insert(key.clone());
                self.ctx.failures.remove(key);
            } else if !split
                && (result.is_ok()
                    || result.as_ref().is_err_and(|error| {
                        if matches!(error, ObdError::UnableToConnect) {
                            return false;
                        }
                        matches!(
                            Outcome::of_error(error),
                            Outcome::Answered | Outcome::Suspicious
                        )
                    }))
            {
                self.missing.push(key.clone());
            }
        }
    }
}

/// Always schedule speed; spend the rest of this cycle on the least
/// recently attempted group. On CAN a known-good group can share the speed
/// request, which leaves more bus time for the next cycle.
fn performance_groups(ctx: &Ctx, mut keys: Vec<String>, multi: bool) -> Vec<Group> {
    let speed = keys
        .iter()
        .position(|key| key == "speed")
        .map(|ix| keys.remove(ix));
    let capacity = if multi && speed.is_some() {
        5
    } else if multi {
        6
    } else {
        1
    };
    let other = request_groups_sized(&keys, capacity, ctx.short_groups, &ctx.smaller_groups)
        .into_iter()
        .min_by_key(|group| {
            group
                .keys
                .iter()
                .map(|key| ctx.last_attempt.get(key).copied())
                .min()
        });
    let Some(speed) = speed else {
        return other.into_iter().collect();
    };
    let mut request = Group {
        pids: vec![0x0D],
        maker: None,
        keys: vec![speed],
    };
    if let Some(other) = other {
        if multi && !other.pids.is_empty() {
            let merged: Vec<_> = request.pids.iter().chain(&other.pids).copied().collect();
            if !ctx.smaller_groups.contains(&merged)
                && (!ctx.short_groups || optimize::fits_single_frame(&merged))
            {
                request.pids = merged;
                request.keys.extend(other.keys);
                return vec![request];
            }
        }
        vec![request, other]
    } else {
        vec![request]
    }
}

/// Applies one message; returns false when the worker must stop.
fn apply(msg: Msg, link: &mut Link, rx: &Receiver<Msg>, ctx: &mut Ctx) -> bool {
    if link.cancelled.load(Ordering::Relaxed) {
        return false;
    }
    match msg {
        Msg::Run {
            job,
            interrupts_live,
        } => {
            let contacts = link.elm.vehicle_contacts();
            job(&mut link.elm);
            if interrupts_live {
                // Throw away a partially sampled frame interrupted by the test.
                ctx.live_revision += 1;
            }
            if link.cancelled.load(Ordering::Relaxed) {
                return false;
            }
            // A command from a screen may be the first to notice a lost link.
            if link.elm.link_lost() {
                return matches!(link.reconnect(rx, ctx, None), Flow::Go);
            }
            if link.elm.vehicle_contacts() != contacts
                && let Some(wait) = &link.waiting
            {
                link.vehicle_back(ctx, wait.recovered_state, 0);
            }
        }
        Msg::SetLive(keys, on, mode) => {
            if !on {
                link.elm.finish_live_reading();
            }
            ctx.configure(keys, on, mode);
        }
        Msg::Stop => return false,
    }
    true
}

struct SampleRate {
    start: Instant,
    samples: usize,
    latest: f64,
}

impl SampleRate {
    fn new(start: Instant) -> Self {
        Self {
            start,
            samples: 0,
            latest: 0.0,
        }
    }

    fn record(&mut self, now: Instant, count: usize) -> f64 {
        self.samples += count;
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed >= Duration::from_secs(1) {
            self.latest = (self.samples as f64 / elapsed.as_secs_f64() * 10.0).round() / 10.0;
            self.samples = 0;
            self.start = now;
        }
        self.latest
    }
}

fn should_split_group(group: &Group, result: &Result<GroupReadings, ObdError>) -> bool {
    if group.pids.len() < 2 {
        return false;
    }
    match result {
        Ok(got) => group.pids.iter().any(|pid| {
            !got.iter().any(|(key, value, _)| {
                value.is_finite() && pid::find_by_key(key).is_some_and(|def| def.pid == *pid)
            })
        }),
        Err(
            ObdError::NoData
            | ObdError::UnknownCommand
            | ObdError::NegativeResponse(_)
            | ObdError::Timeout
            | ObdError::Parse(_)
            | ObdError::Bus(_),
        ) => true,
        Err(_) => false,
    }
}

fn run_loop(link: &mut Link, rx: &Receiver<Msg>, recorder: &Arc<Mutex<Recorder>>) {
    let start = Instant::now();
    link.app
        .state::<crate::AppState>()
        .blackbox
        .lock()
        .unwrap()
        .restart(start);
    let mut checks = FaultChecks::new();
    let mut ctx = Ctx::new(start);
    let mut interpreter = Interpreter::new();
    let mut last_findings = Instant::now() - Duration::from_secs(10);
    let mut last_cycle = Instant::now();
    let mut rate = SampleRate::new(start);
    let mut rate_revision = ctx.live_revision;
    // Debug mode: speed of the readings, every 10 s.
    let mut last_perf = Instant::now();
    let mut perf_cycles: u32 = 0;
    let mut perf_samples = HashMap::<String, u64>::new();
    let mut perf_requests = 0u64;
    let mut perf_timeouts = 0u64;
    let mut perf_total_wait = Duration::ZERO;
    let mut perf_slowest = Duration::ZERO;
    let mut last_traffic = Instant::now();
    let mut next_poll = None;
    let mut interpreter_generation = link.generation;
    let app = link.app.clone();
    let state = app.state::<crate::AppState>();

    'cycles: loop {
        if link.cancelled.load(Ordering::Relaxed) {
            return;
        }
        if interpreter_generation != link.generation {
            interpreter = Interpreter::new();
            interpreter_generation = link.generation;
            rate = SampleRate::new(Instant::now());
        }
        ctx.expire_precision(Instant::now());
        if rate_revision != ctx.live_revision {
            rate_revision = ctx.live_revision;
            rate = SampleRate::new(Instant::now());
            last_cycle = Instant::now();
            last_perf = Instant::now();
            perf_cycles = 0;
            perf_samples.clear();
            perf_requests = 0;
            perf_timeouts = 0;
            perf_total_wait = Duration::ZERO;
            perf_slowest = Duration::ZERO;
            if crate::debug::on() {
                crate::debug::perf(
                    "polling configuration",
                    serde_json::json!({
                        "mode": format!("{:?}", ctx.mode),
                        "keys": ctx.live,
                    }),
                );
            }
        }
        let now = Instant::now();
        let wake_at = next_poll.max(link.paused_until).filter(|&t| t > now);
        // A terminal command changed the adapter's setup (header, filter,
        // protocol): values read now could come from the wrong unit, so
        // live reading waits until leaving the terminal puts it back.
        let terminal_setup = state.terminal_changed_setup.load(Ordering::Relaxed);
        let active = ctx.polling
            && !ctx.live.is_empty()
            && wake_at.is_none()
            && !terminal_setup
            && link.waiting.is_none();
        let probe_due = !terminal_setup
            && link
                .waiting
                .as_ref()
                .is_some_and(|wait| wait.due(ctx.polling, Instant::now()));
        // Wait for work when idle, only peek while polling.
        let first = if active || probe_due {
            match rx.try_recv() {
                Ok(m) => Some(m),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        } else {
            let idle = Duration::from_millis(250);
            let wait = wake_at.map_or(idle, |at| (at - now).min(idle));
            match rx.recv_timeout(wait) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
        if let Some(m) = first {
            next_poll = None;
            last_traffic = Instant::now();
            if !apply(m, link, rx, &mut ctx) {
                return;
            }
            continue;
        }
        if probe_due {
            next_poll = None;
            last_traffic = Instant::now();
            if let Flow::Stop = link.probe_waiting_vehicle(rx, &mut ctx) {
                return;
            }
            continue;
        }
        if !active {
            tick_blackbox(&link.app);
            if last_traffic.elapsed() >= PING_EVERY {
                last_traffic = Instant::now();
                let r = link.elm.ping();
                if let Flow::Stop = link.observe(&r, rx, &mut ctx) {
                    return;
                }
            }
            continue;
        }
        let keys: Vec<_> = ctx
            .live
            .iter()
            .filter(|key| ctx.mode != PollingMode::Precise || key.as_str() == "speed")
            .filter(|key| key_support(&link.elm.info, key) != Some(false))
            .cloned()
            .collect();
        let multi = link.elm.config.multi_pid && link.elm.info.is_can();
        ctx.short_groups = multi && link.elm.optimization().short_groups;
        let now = Instant::now();
        let groups = polling_groups(&mut ctx, &keys, multi, now);
        if groups.is_empty() {
            // Wake for the next scheduled sample, while still checking probes and UI jobs.
            next_poll = keys
                .iter()
                .filter_map(|key| ctx.next_sample.get(key).copied())
                .filter(|&at| at > now)
                .chain([now + Duration::from_millis(250)])
                .min();
            continue;
        }
        next_poll = None;
        last_traffic = Instant::now();

        let active_id = recorder
            .lock()
            .ok()
            .and_then(|r| r.active_id().map(str::to_owned));
        link.stats.sync_recording(active_id.as_deref(), now);

        let mut values = HashMap::new();
        let mut sources = HashMap::new();
        let mut received_at = HashMap::new();
        let mut deferred = Vec::new();
        let mut refused = Vec::new();
        let mut attempted = Vec::new();
        let mut vehicle_attempted = false;
        let mut vehicle_answered = false;
        let mut will_split_group = false;
        let cycle_generation = link.generation;
        let live_revision = ctx.live_revision;
        for group in &groups {
            // Serve pending UI requests between reads.
            while let Ok(m) = rx.try_recv() {
                if !apply(m, link, rx, &mut ctx) {
                    return;
                }
            }
            if link.generation != cycle_generation
                || ctx.live_revision != live_revision
                || state.terminal_changed_setup.load(Ordering::Relaxed)
            {
                continue 'cycles;
            }
            let request_started = Instant::now();
            let result = read_group(&mut link.elm, group);
            let answered_at = Instant::now();
            if let Some(why) = link.elm.take_optimization_event() {
                link.optimization_changed(optimize::OptimizationStatus {
                    wanted: link.elm.wanted_optimization(),
                    active: link.elm.optimization(),
                    reason: Some(why),
                });
            }
            if ctx.mode == PollingMode::Performance {
                for key in &group.keys {
                    ctx.last_attempt.insert(key.clone(), request_started);
                }
            }
            if crate::debug::on() {
                let elapsed = request_started.elapsed();
                perf_requests += 1;
                perf_timeouts += u64::from(matches!(result, Err(ObdError::Timeout)));
                perf_total_wait += elapsed;
                perf_slowest = perf_slowest.max(elapsed);
            }
            let split = ctx.finish_group(group, &result, request_started);
            link.stats.record_request(
                &result,
                answered_at.saturating_duration_since(request_started),
                split,
            );
            will_split_group |= split;
            attempted.extend(group.keys.iter().cloned());
            vehicle_attempted |= !group.pids.is_empty()
                || (group.maker.is_some()
                    && group.keys.iter().any(|key| ctx.observed.contains(key)));
            // A manufacturer request to a unit this car does not have (wrong
            // model chosen) goes unanswered: that is the parameter's
            // failure, not a sign of a frozen adapter.
            let maker_silent = group.maker.is_some()
                && matches!(&result, Err(e) if Outcome::of_error(e) == Outcome::Suspicious);
            if (!maker_silent || link.elm.link_lost())
                && let Flow::Stop = link.observe(&result, rx, &mut ctx)
            {
                return;
            }
            // After a recovery or a reconnection, start a fresh cycle.
            if link.generation != cycle_generation {
                continue 'cycles;
            }
            match result {
                Ok(got) => {
                    for key in &group.keys {
                        // A value that is not a number (a garbled answer
                        // decoded as NaN) counts as a failed read.
                        if let Some((_, v, source)) =
                            got.iter().find(|(k, v, _)| k == key && v.is_finite())
                        {
                            if let Some(source) = source {
                                sources.insert(key.clone(), *source);
                            }
                            received_at.insert(key.as_str(), answered_at);
                            vehicle_answered |= key != BATTERY_VOLTAGE_KEY;
                            ctx.failures.remove(key);
                            if !ctx.observed.contains(key) {
                                ctx.observed.insert(key.clone());
                            }
                            values.insert(key.clone(), *v);
                        } else if !split {
                            refused.push(key.clone());
                        }
                    }
                }
                // "UNABLE TO CONNECT" is about the whole vehicle. Other
                // failures count only under the conditions below, after the
                // link health check has had a chance to handle them.
                Err(ObdError::UnableToConnect) => {}
                Err(e)
                    if !split
                        && matches!(
                            Outcome::of_error(&e),
                            Outcome::Answered | Outcome::Suspicious
                        ) =>
                {
                    refused.extend(group.keys.iter().cloned());
                }
                Err(_) => {}
            }
        }
        let now = Instant::now();
        if link.vehicle.record_cycle(
            vehicle_attempted && !will_split_group,
            vehicle_answered,
            now,
        ) && !will_split_group
        {
            link.wait_for_vehicle(
                ObdError::UnableToConnect,
                VehicleWait::new("recovered", now),
            );
            continue;
        }
        if vehicle_answered
            && let Some((confirmed, gap)) = link.first_sample_after_recovery.take()
            && crate::debug::on()
        {
            let elapsed = now.saturating_duration_since(confirmed);
            crate::debug::perf(
                "first live vehicle sample after recovery",
                serde_json::json!({
                    "elapsed_ms": elapsed.as_millis(),
                    "sample_gap_ms": gap.map(|duration| (duration + elapsed).as_millis()),
                }),
            );
        }
        for key in refused {
            if ctx.record_missing(&link.elm.info, &key, !values.is_empty(), now) {
                deferred.push(key);
            }
        }
        let missing: Vec<_> = attempted
            .into_iter()
            .filter(|key| !values.contains_key(key))
            .collect();
        if values.is_empty() {
            // Nothing answered (car asleep, ignition off): don't hammer the
            // adapter with back-to-back requests that return at once.
            // After a few such cycles, wait longer and longer (up to 5 s)
            // so a parked car's network can go back to sleep.
            ctx.empty_cycles = ctx.empty_cycles.saturating_add(1);
            let wait = if ctx.empty_cycles > EMPTY_CYCLES_BEFORE_BACKOFF {
                Duration::from_millis((ctx.empty_cycles - EMPTY_CYCLES_BEFORE_BACKOFF) as u64 * 500)
                    .min(EMPTY_BACKOFF_MAX)
            } else {
                Duration::from_millis(EMPTY_CYCLE_MS).saturating_sub(last_cycle.elapsed())
            };
            link.paused_until = Some(Instant::now() + wait);
        } else {
            ctx.empty_cycles = 0;
            link.stats.record_ok_cycle();
        }
        let captured_at = Instant::now();
        let t_ms = captured_at.duration_since(start).as_millis() as u64;
        let reply_age = |&at| captured_at.duration_since(at).as_millis() as u64;
        let speed_age_ms = received_at.get("speed").map(reply_age);
        let t_s = t_ms as f64 / 1000.0;
        interpreter.mark_missing(t_s, &missing);
        for (k, v) in &values {
            interpreter.push(k, t_s, *v);
        }
        let rate_hz = 1.0 / last_cycle.elapsed().as_secs_f64().max(0.001);
        let samples_per_s = rate.record(now, values.len());
        last_cycle = Instant::now();
        let link_stats = link.stats.snapshot(captured_at);
        let watching = if values.is_empty() {
            if let Ok(mut rec) = recorder.lock()
                && !link.recording_gate.lock().unwrap().suspended
            {
                rec.set_link_stats(link.stats.recording_id.as_deref(), link_stats);
            }
            tick_blackbox(&link.app);
            false
        } else {
            let frame_values: Values = values.iter().map(|(key, &v)| (key.as_str(), v)).collect();
            let sample_ages_ms = frame_values
                .keys()
                .map(|key| reply_age(&received_at[key]))
                .collect();
            let frame = Frame {
                t_ms,
                values: frame_values,
                sources: sources
                    .iter()
                    .map(|(key, sender)| (key.clone(), f64::from(*sender)))
                    .collect(),
                speed_age_ms,
                sample_ages_ms,
                precise: ctx.mode == PollingMode::Precise,
                missing: missing.clone().into_boxed_slice(),
            };
            feed_recording(
                recorder,
                &link.recording_gate,
                &frame,
                captured_at,
                Some(link_stats),
            );
            !link.recording_gate.lock().unwrap().suspended && feed_blackbox(&link.app, frame)
        };
        if crate::debug::on() {
            perf_cycles += 1;
            for key in values.keys() {
                *perf_samples.entry(key.clone()).or_default() += 1;
            }
            if !deferred.is_empty() {
                crate::debug::perf(
                    "parameters reached the live reading failure limit",
                    serde_json::json!({ "deferred": deferred }),
                );
            }
            if last_perf.elapsed() >= Duration::from_secs(10) {
                let secs = last_perf.elapsed().as_secs_f64();
                let rates: HashMap<_, _> = perf_samples
                    .drain()
                    .map(|(key, count)| (key, (count as f64 / secs * 10.0).round() / 10.0))
                    .collect();
                crate::debug::perf(
                    "polling",
                    serde_json::json!({
                        "cycles_per_s": (f64::from(perf_cycles) / secs * 10.0).round() / 10.0,
                        "parameters": ctx.live.len(),
                        "samples_per_s": samples_per_s,
                        "samples_per_parameter_s": rates,
                        "requests": perf_requests,
                        "timeouts": perf_timeouts,
                        "mean_request_ms": perf_total_wait.as_secs_f64() * 1000.0 / perf_requests.max(1) as f64,
                        "slowest_request_ms": perf_slowest.as_millis(),
                        "split_groups": ctx.smaller_groups.len(),
                    }),
                );
                last_perf = Instant::now();
                perf_cycles = 0;
                perf_requests = 0;
                perf_timeouts = 0;
                perf_total_wait = Duration::ZERO;
                perf_slowest = Duration::ZERO;
            }
        }
        let _ = link.app.emit(
            "live-frame",
            LiveFrame {
                connection_id: link.connection_id,
                t_ms,
                values,
                sources,
                speed_age_ms,
                precise: ctx.mode == PollingMode::Precise,
                missing,
                deferred,
                rate_hz: (rate_hz * 10.0).round() / 10.0,
                samples_per_s,
            },
        );
        if last_findings.elapsed() >= Duration::from_secs(1) {
            last_findings = Instant::now();
            let _ = link.app.emit(
                "findings",
                serde_json::json!({
                    "connectionId": link.connection_id, "list": interpreter.evaluate(),
                }),
            );
        }
        if watching
            && ctx.mode != PollingMode::Precise
            && let Flow::Stop = checks.run(link, rx, &mut ctx, recorder)
        {
            return;
        }
    }
}

/// Notes a change of the link in the debug diary.
fn note_link(s: &LinkStatus) {
    if crate::debug::on() {
        crate::debug::link(&format!("link {}", s.state), serde_json::to_value(s).ok());
    }
}

fn feed_recording(
    recorder: &Mutex<Recorder>,
    gate: &Mutex<RecordingGate>,
    frame: &Frame,
    captured_at: Instant,
    link_stats: Option<LinkStats>,
) {
    if let Ok(mut recorder) = recorder.lock()
        && !gate.lock().unwrap().suspended
    {
        recorder.push(frame.clone(), captured_at);
        if let Some(stats) = link_stats {
            recorder.set_link_stats(None, stats);
        }
    }
}

/// Gives a frame to the black box (when it is on) and saves the clip it
/// completes. Returns whether the black box is on.
fn feed_blackbox(app: &AppHandle, frame: Frame) -> bool {
    let state = app.state::<crate::AppState>();
    let mut b = state.blackbox.lock().unwrap();
    if !b.enabled {
        return false;
    }
    let now = frame.t_ms;
    if let Some(clip) = b.data.push(frame) {
        crate::blackbox::save_clip(app, clip, now, b.dir.clone(), b.owner.clone());
    }
    true
}

/// Ends a clip whose time is over while no frames come (reading paused).
fn tick_blackbox(app: &AppHandle) {
    let state = app.state::<crate::AppState>();
    let mut b = state.blackbox.lock().unwrap();
    let now = b.now_ms();
    if let Some(clip) = b.data.tick(now) {
        crate::blackbox::save_clip(app, clip, now, b.dir.clone(), b.owner.clone());
    }
}

fn finish_blackbox(app: &AppHandle) {
    let state = app.state::<crate::AppState>();
    let mut b = state.blackbox.lock().unwrap();
    let now = b.now_ms();
    if let Some(clip) = b.data.finish() {
        crate::blackbox::save_clip(app, clip, now, b.dir.clone(), b.owner.clone());
    }
}

/// Quick "check-engine light on? how many codes?" question (mode 01 PID 01).
const STATUS_EVERY: Duration = Duration::from_secs(5);
/// Pending codes (mode 07), which often show up before the light.
const PENDING_EVERY: Duration = Duration::from_secs(30);
/// Pending codes again after the car did not answer them.
const PENDING_SLOW: Duration = Duration::from_secs(60);
/// Refusals in a row before a question is not asked again (car without it).
const CHECK_GIVE_UP: u32 = 3;

/// Looks for new faults between polling cycles, for the black box. Reads
/// only (modes 01, 02, 03, 07, 0A): nothing is written to the car.
struct FaultChecks {
    watch: FaultWatch,
    next_status: Instant,
    next_pending: Instant,
    status_refused: u32,
    pending_refused: u32,
}

/// Result of one question: the answer, or `None` (refused, or the link is
/// being checked). `Err` = stop the worker.
type Asked<T> = Result<Option<T>, ()>;

impl FaultChecks {
    fn new() -> Self {
        Self {
            watch: FaultWatch::new(),
            next_status: Instant::now(),
            next_pending: Instant::now() + PENDING_EVERY,
            status_refused: 0,
            pending_refused: 0,
        }
    }

    /// Asks the car through the health check, so a lost link is still noticed.
    fn ask<T>(
        link: &mut Link,
        rx: &Receiver<Msg>,
        ctx: &mut Ctx,
        refused: &mut u32,
        f: impl FnOnce(&mut obd_core::elm327::Elm327) -> Result<T, ObdError>,
    ) -> Asked<T> {
        let generation = link.generation;
        let r = f(&mut link.elm);
        if let Flow::Stop = link.observe(&r, rx, ctx) {
            return Err(());
        }
        if link.generation != generation {
            return Ok(None);
        }
        match r {
            Ok(v) => {
                *refused = 0;
                Ok(Some(v))
            }
            Err(e) => {
                if Outcome::of_error(&e) == Outcome::Answered {
                    *refused += 1;
                }
                Ok(None)
            }
        }
    }

    fn run(
        &mut self,
        link: &mut Link,
        rx: &Receiver<Msg>,
        ctx: &mut Ctx,
        recorder: &Arc<Mutex<Recorder>>,
    ) -> Flow {
        if std::mem::take(&mut ctx.reset_fault_checks) {
            *self = Self::new();
        }
        let now = Instant::now();
        let generation = link.generation;
        let mut read_lists = false;
        if self.status_refused < CHECK_GIVE_UP && now >= self.next_status {
            self.next_status = now + STATUS_EVERY;
            match Self::ask(link, rx, ctx, &mut self.status_refused, |e| {
                e.read_readiness()
            }) {
                Err(()) => return Flow::Stop,
                Ok(Some(r)) => read_lists |= self.watch.status(r.mil_on, r.dtc_count),
                Ok(None) => {}
            }
        }
        // Without the quick question, the lists themselves are the check.
        let no_status = self.status_refused >= CHECK_GIVE_UP;
        if no_status && now >= self.next_pending {
            read_lists = true;
        }
        let codes =
            |list: &[obd_core::dtc::Dtc]| list.iter().map(|d| d.0.clone()).collect::<Vec<_>>();
        let mut pending = None;
        let mut pending_codes = None;
        if (read_lists || now >= self.next_pending) && self.pending_refused < CHECK_GIVE_UP {
            self.next_pending = now + PENDING_EVERY;
            match Self::ask(link, rx, ctx, &mut self.pending_refused, |e| {
                e.read_pending_dtcs_checked()?.ok_or(ObdError::NoData)
            }) {
                Err(()) => return Flow::Stop,
                Ok(Some(list)) => {
                    let detected_codes = codes(&list);
                    read_lists |= self.watch.pending_changed(&detected_codes);
                    pending_codes = Some(detected_codes);
                    pending = Some(list);
                }
                Ok(None) => self.next_pending = now + PENDING_SLOW,
            }
        } else if read_lists {
            self.next_pending = now + PENDING_EVERY;
        }
        if link.generation != generation {
            return Flow::Go;
        }
        let stored = if read_lists {
            match Self::ask(link, rx, ctx, &mut 0, |e| {
                e.read_stored_dtcs_checked()?.ok_or(ObdError::NoData)
            }) {
                Err(()) => return Flow::Stop,
                Ok(list) => list,
            }
        } else {
            None
        };
        if link.generation != generation {
            return Flow::Go;
        }
        let stored_codes = stored.as_deref().map(codes);
        let faults = self
            .watch
            .update_codes(stored_codes.as_deref(), pending_codes.as_deref());
        if faults.is_empty() {
            return Flow::Go;
        }

        // Mark the detection before the optional diagnostic queries, which
        // can take several seconds on a slow adapter.
        let detected = Instant::now();
        let app = link.app.clone();
        let state = app.state::<crate::AppState>();
        let (now, lang, events) = {
            let mut b = state.blackbox.lock().unwrap();
            if !b.enabled {
                return Flow::Go;
            }
            let now = detected.saturating_duration_since(b.clock).as_millis() as u64;
            let events = faults
                .iter()
                .map(|f| {
                    b.data.trigger(now, f.kind, &f.code);
                    obd_core::session::Event {
                        t_ms: now,
                        kind: f.kind.into(),
                        code: f.code.clone(),
                        ..Default::default()
                    }
                })
                .collect();
            (now, b.lang.clone(), events)
        };
        let recording = {
            let mut r = recorder.lock().unwrap();
            let mut recording = None;
            for f in &faults {
                recording = r.event_at(detected, f.kind, &f.code);
            }
            recording
        };
        let _ = app.emit(
            "blackbox",
            crate::blackbox::BlackBoxNews {
                state: "fault",
                events,
                in_recording: recording.is_some(),
                name: None,
            },
        );

        let brand = crate::brand_of(state.identity.lock().unwrap().vin.as_deref());
        let permanent = link.elm.read_permanent_dtcs_checked().ok().flatten();
        let confirmed = faults
            .iter()
            .any(|f| f.kind != "dtc_pending" && !f.code.is_empty());
        let freeze = if confirmed {
            crate::freeze_frame(&mut link.elm, &lang, brand)
                .ok()
                .filter(|snapshot| {
                    snapshot.dtc.as_ref().is_some_and(|dtc| {
                        faults
                            .iter()
                            .any(|f| f.kind != "dtc_pending" && f.code == dtc.code)
                    })
                })
        } else {
            None
        };
        let snap = Snapshot {
            dtcs: serde_json::to_value(crate::describe_codes(
                stored.as_deref(),
                pending.as_deref(),
                permanent.as_deref(),
                &lang,
                brand,
            ))
            .ok(),
            freeze: freeze.and_then(|f| serde_json::to_value(f).ok()),
            ..Snapshot::default()
        };
        let first = &faults[0];
        state.blackbox.lock().unwrap().data.attach_to_fault(
            now,
            first.kind,
            &first.code,
            snap.clone(),
        );
        if let Some((id, t_ms)) = recording {
            let mut snap = snap;
            snap.t_ms = t_ms;
            let active = {
                let mut recorder = recorder.lock().unwrap();
                let active = recorder.active_id() == Some(id.as_str());
                recorder.attach_at(&id, Some(t_ms), &mut snap);
                active
            };
            if !active {
                tauri::async_runtime::spawn_blocking(move || {
                    let state = app.state::<crate::AppState>();
                    let _archive = state.history_io.lock().unwrap();
                    let archived = crate::history::append_diagnostics(&state, &id, snap, true);
                    drop(_archive);
                    if archived.is_ok_and(|stored| stored) {
                        crate::ai::schedule_saved_sync(app.clone());
                    }
                });
            }
        }
        Flow::Go
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_car_silent_at_connection_is_looked_for_for_a_while_without_live_reading() {
        let now = Instant::now();
        let wait = VehicleWait::after_open("recovered", now);
        assert!(!wait.due(false, now), "waits the pause first");
        assert!(wait.due(false, now + VEHICLE_SILENT_PAUSE));
        assert!(!wait.due(false, now + AUTO_RETRY_FOR), "not forever");
        assert!(
            wait.due(true, now + AUTO_RETRY_FOR),
            "live reading keeps looking"
        );
        let reopened = VehicleWait::after_open("reconnected", now);
        assert!(reopened.due(false, now + VEHICLE_SILENT_PAUSE));
        assert!(!reopened.due(false, now + AUTO_RETRY_FOR));
        let checked = VehicleWait::after_check(Some(reopened), now + Duration::from_secs(20));
        assert_eq!(checked.recovered_state, "reconnected");
        assert!(checked.due(false, now + Duration::from_secs(20) + VEHICLE_SILENT_PAUSE));
        assert!(!checked.due(false, now + AUTO_RETRY_FOR));
        // With an open adapter, a later silence is probed only while reading.
        let later = VehicleWait::new("recovered", now);
        assert!(!later.due(false, now + VEHICLE_SILENT_PAUSE));
        assert!(later.due(true, now + VEHICLE_SILENT_PAUSE));
    }

    #[test]
    fn a_car_without_vin_after_a_reconnection_is_asked_about_not_dropped() {
        use VehicleAfterReconnect::*;
        let vin = "9BWAB45UXRT000123";
        assert_eq!(
            vehicle_after_reconnect(Some(vin), Some(&vin.to_lowercase())),
            Same
        );
        assert_eq!(
            vehicle_after_reconnect(Some(vin), Some("9BWAB45UXRT000124")),
            Other
        );
        // A VIN where there was none: maybe another car, as before.
        assert_eq!(vehicle_after_reconnect(None, Some(vin)), Other);
        // No VIN now: the screen must confirm before the recording resumes.
        assert_eq!(vehicle_after_reconnect(None, None), Unconfirmed);
        assert_eq!(vehicle_after_reconnect(Some(vin), None), Unconfirmed);

        let mut identity = obd_core::elm327::VehicleIdentity {
            vin: Some(vin.into()),
            calibration_id: Some("CAL123".into()),
            ecu_name: Some("ECM".into()),
            ..Default::default()
        };
        assert_eq!(
            reconcile_identity_after_reconnect(&mut identity, None),
            Unconfirmed
        );
        assert_eq!(identity.vin.as_deref(), Some(vin));
        assert_eq!(identity.calibration_id.as_deref(), Some("CAL123"));
        assert_eq!(identity.ecu_name.as_deref(), Some("ECM"));

        let new_vin = "9BWAB45UXRT000124";
        assert_eq!(
            reconcile_identity_after_reconnect(&mut identity, Some(new_vin.into())),
            Other
        );
        assert_eq!(identity.vin.as_deref(), Some(new_vin));
        assert!(identity.calibration_id.is_none());
    }

    #[test]
    fn bus_and_parse_errors_remain_suspicious_and_trigger_recovery() {
        let mut health = LinkHealth::new();
        for err in [
            ObdError::Bus("STOPPED".into()),
            ObdError::Bus("BUFFER FULL".into()),
            ObdError::Parse("garbled".into()),
        ] {
            let outcome = classify_outcome(false, &Err::<(), _>(err));
            assert_eq!(outcome, Outcome::Suspicious);
            let action = health.record(outcome);
            if matches!(action, Action::Recover) {
                return;
            }
        }
        panic!("three suspicious Bus/Parse outcomes must trigger recovery");
    }

    #[test]
    fn recording_skips_samples_while_identity_is_unconfirmed() {
        let (tx, _) = std::sync::mpsc::channel();
        let worker = Worker {
            connection_id: 1,
            cancelled: Arc::new(AtomicBool::new(false)),
            recording_gate: Arc::new(Mutex::new(RecordingGate::default())),
            tx,
            handle: None,
        };
        let recorder = Mutex::new(Recorder::default());
        recorder.lock().unwrap().start(
            obd_core::session::Session::default(),
            crate::history::HistoryVehicle::default(),
        );
        let sample = |rpm| Frame {
            values: [("rpm", rpm)].into(),
            ..Default::default()
        };
        feed_recording(
            &recorder,
            &worker.recording_gate,
            &sample(700.0),
            Instant::now(),
            None,
        );
        assert!(worker.set_recording_suspended(true, 0));
        assert!(worker.recording_suspended());
        worker.recording_gate.lock().unwrap().revision += 1;
        assert!(!worker.set_recording_suspended(false, 0));
        feed_recording(
            &recorder,
            &worker.recording_gate,
            &sample(1400.0),
            Instant::now(),
            None,
        );
        assert!(worker.set_recording_suspended(false, 1));
        feed_recording(
            &recorder,
            &worker.recording_gate,
            &sample(900.0),
            Instant::now(),
            None,
        );

        let mut recorder = recorder.lock().unwrap();
        let frames = &recorder.stop().unwrap().frames;
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].values.get("rpm"), Some(&700.0));
        assert_eq!(frames[1].values.get("rpm"), Some(&900.0));
    }

    #[test]
    fn live_configuration_is_queued_together_and_rejects_a_stopped_worker() {
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = Worker {
            connection_id: 1,
            cancelled: Arc::new(AtomicBool::new(false)),
            recording_gate: Arc::new(Mutex::new(RecordingGate::default())),
            tx,
            handle: None,
        };
        worker
            .set_live(vec!["speed".into()], true, PollingMode::Normal)
            .unwrap();
        assert!(
            matches!(rx.try_recv(), Ok(Msg::SetLive(keys, true, PollingMode::Normal)) if keys == ["speed"])
        );
        drop(rx);
        assert!(matches!(
            worker.set_live(vec![], false, PollingMode::Normal),
            Err(ObdError::NotConnected)
        ));
    }

    #[test]
    fn deferred_requests_are_probed_individually_and_take_turns() {
        let now = Instant::now();
        let mut ctx = Ctx::new(now);
        let keys = vec![
            "rpm".into(),
            "speed".into(),
            "coolant_temp".into(),
            "throttle".into(),
        ];
        ctx.set_live(keys.clone());
        for key in &keys[1..3] {
            let state = ctx.failures.entry(key.clone()).or_default();
            assert!(!state.record(true, now));
            assert!(!state.record(true, now));
            assert!(state.record(true, now));
        }
        let normal = polling_groups(&mut ctx, &keys, true, now);
        assert_eq!(normal.len(), 1);
        assert_eq!(normal[0].pids, [0x0C, 0x11]);

        let retry = now + RETRY_INTERVAL;
        let first = polling_groups(&mut ctx, &keys, true, retry);
        assert_eq!(first.len(), 2);
        assert_eq!(first[1].pids, [0x0D]);
        assert_eq!(polling_groups(&mut ctx, &keys, true, retry).len(), 1);

        // A valid response removes the failed-read state.
        ctx.failures.remove("speed");
        let second = polling_groups(&mut ctx, &keys, true, retry + RETRY_SPACING);
        assert_eq!(second.len(), 2);
        assert_eq!(second[0].pids, [0x0C, 0x0D, 0x11]);
        assert_eq!(second[1].pids, [0x05]);
    }

    #[test]
    fn unconfirmed_requests_stop_until_an_explicit_retry() {
        let now = Instant::now();
        let mut ctx = Ctx::new(now);
        let keys = vec!["speed".to_owned()];
        ctx.set_live(keys.clone());
        ctx.set_polling(true);
        let state = ctx.failures.entry("speed".into()).or_default();
        for _ in 0..MAX_FAILURES {
            state.record(false, now);
        }
        ctx.set_live(keys.clone());
        let later = now + RETRY_INTERVAL;
        assert!(polling_groups(&mut ctx, &keys, false, later).is_empty());

        ctx.set_polling(false);
        ctx.set_polling(true);
        assert_eq!(
            polling_groups(&mut ctx, &keys, false, later)[0].pids,
            [0x0D]
        );
    }

    #[test]
    fn failed_can_group_splits_without_disabling_the_next_group() {
        let now = Instant::now();
        let mut ctx = Ctx::new(now);
        let keys = [
            "rpm",
            "speed",
            "o2_b1s1",
            "maf",
            "throttle",
            "intake_map",
            "stft_b1",
            "ltft_b1",
        ]
        .map(str::to_owned)
        .to_vec();
        ctx.configure(keys.clone(), true, PollingMode::Normal);
        let full = polling_groups(&mut ctx, &keys, true, now);
        assert_eq!(full.len(), 2);
        assert!(should_split_group(
            &full[0],
            &Ok(vec![("rpm".into(), 1000.0, None)])
        ));
        assert!(!should_split_group(
            &full[0],
            &Err(ObdError::UnableToConnect)
        ));
        ctx.smaller_groups.insert(full[0].pids.clone());
        let smaller = polling_groups(&mut ctx, &keys, true, now);
        assert_eq!(
            smaller.iter().map(|g| g.pids.len()).collect::<Vec<_>>(),
            [3, 3, 2]
        );
        assert_eq!(smaller[2].pids, full[1].pids);
    }

    #[test]
    fn benchmark_uses_the_dashboard_cadence_and_splits_failed_groups() {
        use optimize::LinkTestSchedule;
        let mut elm = Elm327::new(
            Box::new(obd_core::simulator::Simulator::new(Default::default())),
            Default::default(),
        );
        elm.initialize().unwrap();
        let now = Instant::now();
        let mut schedule = LiveLinkTestSchedule::default();
        schedule.reset(
            &[0x0C, 0x0D, 0x05, 0x04, 0x11],
            optimize::LinkOptimization::STANDARD,
            true,
        );
        let [group]: [Vec<u8>; 1] = schedule.next_groups(&elm, now).try_into().unwrap();
        schedule.observe(&group, &Err(ObdError::NoData), now);
        let split = schedule.next_groups(&elm, now);
        assert_eq!(split.len(), 2);
        assert_eq!(split.concat(), group);
        for request in &split {
            let result = elm.read_live_pids(request);
            assert!(result.is_ok());
            schedule.observe(request, &result, now);
        }
        assert!(!schedule.next_groups(&elm, now).concat().contains(&0x05));
        assert!(
            schedule
                .next_groups(&elm, now + Duration::from_secs(1))
                .concat()
                .contains(&0x05)
        );
    }

    #[test]
    fn connection_profile_asks_groups_that_fit_one_can_frame() {
        let now = Instant::now();
        let mut ctx = Ctx::new(now);
        let keys = [
            "rpm",
            "speed",
            "coolant_temp",
            "engine_load",
            "throttle",
            "intake_map",
            "intake_temp",
        ]
        .map(str::to_owned)
        .to_vec();
        let standard = polling_groups(&mut ctx, &keys, true, now);
        assert_eq!(standard[0].pids.len(), 6);
        ctx.short_groups = true;
        let short = polling_groups(&mut ctx, &keys, true, now);
        assert!(short.len() > standard.len());
        assert!(short.iter().all(|g| optimize::fits_single_frame(&g.pids)));
        let asked: Vec<u8> = short.iter().flat_map(|g| g.pids.clone()).collect();
        let before: Vec<u8> = standard.iter().flat_map(|g| g.pids.clone()).collect();
        assert_eq!(asked, before);

        // Speed shares a request only while the answer still fits one frame.
        ctx.set_mode(PollingMode::Performance, now);
        let shared = performance_groups(&ctx, ["speed", "rpm"].map(str::to_owned).to_vec(), true);
        assert_eq!(shared.len(), 1);
        let apart = performance_groups(
            &ctx,
            ["speed", "rpm", "maf"].map(str::to_owned).to_vec(),
            true,
        );
        assert!(apart.iter().all(|g| optimize::fits_single_frame(&g.pids)));
    }

    #[test]
    fn performance_shares_the_speed_request_until_a_can_group_fails() {
        let now = Instant::now();
        let mut ctx = Ctx::new(now);
        let keys = ["speed", "rpm", "maf"].map(str::to_owned).to_vec();
        ctx.set_mode(PollingMode::Performance, now);
        let first = performance_groups(&ctx, keys.clone(), true);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].pids, [0x0D, 0x0C, 0x10]);
        ctx.smaller_groups.insert(first[0].pids.clone());
        let separated = performance_groups(&ctx, keys, true);
        assert_eq!(separated[0].pids, [0x0D]);
        assert_eq!(separated[1].pids, [0x0C, 0x10]);
    }

    #[test]
    fn performance_rotates_other_requests_and_precision_expires() {
        let now = Instant::now();
        let mut ctx = Ctx::new(now);
        let keys = ["rpm", "speed", "coolant_temp", "maf", "battery_voltage"].map(str::to_owned);
        ctx.set_mode(PollingMode::Performance, now);
        let mut seen = HashSet::new();
        for i in 0..4 {
            let tick = now + Duration::from_millis(i * 80);
            let groups = polling_groups(&mut ctx, &keys, false, tick);
            assert_eq!(groups.len(), 2);
            assert_eq!(groups[0].pids, [0x0D]);
            for key in &groups[1].keys {
                ctx.last_attempt.insert(key.clone(), tick);
                seen.insert(key.clone());
            }
        }
        assert_eq!(seen.len(), 4);
        ctx.set_mode(PollingMode::Precise, now);
        ctx.expire_precision(now + Duration::from_secs(119));
        assert_eq!(ctx.mode, PollingMode::Precise);
        ctx.expire_precision(now + Duration::from_secs(120));
        assert_eq!(ctx.mode, PollingMode::Performance);
    }

    #[test]
    fn wide_dashboard_keeps_fast_signals_and_reads_slow_ones_when_due() {
        let now = Instant::now();
        let mut ctx = Ctx::new(now);
        let keys = [
            "rpm",
            "speed",
            "engine_load",
            "coolant_temp",
            BATTERY_VOLTAGE_KEY,
        ]
        .map(str::to_owned)
        .to_vec();
        ctx.configure(keys.clone(), true, PollingMode::Normal);
        for group in polling_groups(&mut ctx, &keys, true, now) {
            ctx.schedule_next(&group, now);
        }
        let next = polling_groups(&mut ctx, &keys, true, now + Duration::from_millis(100));
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].keys, ["rpm", "speed", "engine_load"]);
        let due = polling_groups(&mut ctx, &keys, true, now + Duration::from_secs(1));
        assert_eq!(due[0].keys, keys[..4]);
        assert_eq!(due[1].keys, [BATTERY_VOLTAGE_KEY]);

        let guided = vec![BATTERY_VOLTAGE_KEY.to_owned(), "rpm".to_owned()];
        ctx.configure(guided.clone(), true, PollingMode::Guided);
        for group in polling_groups(&mut ctx, &guided, true, now) {
            ctx.schedule_next(&group, now);
        }
        assert_eq!(polling_groups(&mut ctx, &guided, true, now).len(), 2);
    }

    #[test]
    fn adding_a_parameter_keeps_the_deadlines_of_the_existing_selection() {
        let now = Instant::now();
        let short = ["rpm", "speed", "coolant_temp", BATTERY_VOLTAGE_KEY].map(str::to_owned);
        let mut ctx = Ctx::new(now);
        ctx.configure(short.to_vec(), true, PollingMode::Normal);
        for group in polling_groups(&mut ctx, &short, true, now) {
            ctx.schedule_next(&group, now);
        }
        let mut wide = short.to_vec();
        wide.push("engine_load".into());
        ctx.configure(wide.clone(), true, PollingMode::Normal);
        let next = polling_groups(&mut ctx, &wide, true, now + Duration::from_millis(100));
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].keys, ["rpm", "speed", "engine_load"]);
    }

    #[test]
    fn a_shared_request_keeps_all_selected_fields_without_another_pid() {
        let now = Instant::now();
        let keys = ["coolant_temp_1", "coolant_temp_2"].map(str::to_owned);
        let mut ctx = Ctx::new(now);
        ctx.configure(keys.to_vec(), true, PollingMode::Normal);
        ctx.next_sample
            .insert(keys[0].clone(), now + Duration::from_secs(1));
        let groups = polling_groups(&mut ctx, &keys, true, now);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].pids, [0x67]);
        assert_eq!(groups[0].keys, ["coolant_temp_2", "coolant_temp_1"]);
        ctx.schedule_next(&groups[0], now);
        assert!(polling_groups(&mut ctx, &keys, true, now + Duration::from_millis(100)).is_empty());
        assert_eq!(
            polling_groups(&mut ctx, &keys[1..], true, now + Duration::from_secs(1))[0].keys,
            ["coolant_temp_2"]
        );
    }

    #[test]
    fn onix_oil_temperature_uses_the_same_deadline_as_standard_oil_temperature() {
        let now = Instant::now();
        let keys = ["oil_temp", "mfr_onix_oil_temp"].map(str::to_owned);
        let mut ctx = Ctx::new(now);
        ctx.configure(keys.to_vec(), true, PollingMode::Normal);
        let groups = polling_groups(&mut ctx, &keys, true, now);
        assert_eq!(groups.len(), 2);
        for group in &groups {
            ctx.schedule_next(group, now);
        }
        assert!(polling_groups(&mut ctx, &keys, true, now + Duration::from_millis(100)).is_empty());
        assert_eq!(
            polling_groups(&mut ctx, &keys, true, now + Duration::from_secs(1)).len(),
            2
        );
    }

    #[test]
    fn economy_keeps_speed_and_flow_fast_even_with_slow_ethanol_sampling() {
        let now = Instant::now();
        let mut ctx = Ctx::new(now);
        let keys = ["speed", "maf", "ethanol_percent"]
            .map(str::to_owned)
            .to_vec();
        ctx.configure(keys.clone(), true, PollingMode::Normal);
        for group in polling_groups(&mut ctx, &keys, true, now) {
            ctx.schedule_next(&group, now);
        }
        let between = polling_groups(&mut ctx, &keys, true, now + Duration::from_secs(4));
        assert_eq!(between[0].keys, keys[..2]);
        let due = polling_groups(&mut ctx, &keys, true, now + Duration::from_secs(5));
        assert_eq!(due[0].keys, keys);
    }

    #[test]
    fn sample_rate_counts_values_instead_of_cycles() {
        let now = Instant::now();
        let mut rate = SampleRate::new(now);
        assert_eq!(rate.record(now + Duration::from_millis(250), 6), 0.0);
        assert_eq!(rate.record(now + Duration::from_secs(1), 4), 10.0);
        assert_eq!(rate.record(now + Duration::from_secs(2), 0), 0.0);
    }

    #[test]
    fn simulator_dashboard_gets_more_rpm_and_speed_samples() {
        use obd_core::elm327::ElmConfig;
        use obd_core::simulator::{Simulator, SimulatorOptions};

        let keys = [
            "rpm",
            "speed",
            "coolant_temp",
            "engine_load",
            "throttle",
            "stft_b1",
            "ltft_b1",
            "maf",
            "intake_temp",
            "o2_b1s1",
            "o2_b1s2",
            BATTERY_VOLTAGE_KEY,
        ]
        .map(str::to_owned)
        .to_vec();
        let measure = |schedule| {
            let sim = Simulator::new(SimulatorOptions::default());
            let mut elm = Elm327::new(Box::new(sim), ElmConfig::default());
            elm.initialize().unwrap();
            let start = Instant::now();
            let mut now = start;
            let end = start + Duration::from_secs(2);
            let mut ctx = Ctx::new(start);
            ctx.configure(keys.clone(), true, PollingMode::Normal);
            let mut counts = HashMap::<String, usize>::new();
            while now < end {
                let groups = polling_groups(&mut ctx, &keys, true, now);
                assert!(!groups.is_empty());
                for group in groups {
                    if schedule {
                        ctx.schedule_next(&group, now);
                    }
                    // Fixed command latency makes the comparison independent of the host.
                    now += Duration::from_millis(25);
                    if now > end {
                        break;
                    }
                    for (key, value, _) in read_group(&mut elm, &group).unwrap() {
                        if value.is_finite() && group.keys.contains(&key) {
                            *counts.entry(key).or_default() += 1;
                        }
                    }
                }
            }
            counts
        };
        let before = measure(false);
        let after = measure(true);
        for key in ["rpm", "speed"] {
            assert!(
                after[key] > before[key],
                "{key}: {} -> {}",
                before[key],
                after[key]
            );
        }
        assert_eq!(after["coolant_temp"], 2);
        eprintln!(
            "2 simulated seconds: RPM {} -> {}, speed {} -> {}, total {} -> {}",
            before["rpm"],
            after["rpm"],
            before["speed"],
            after["speed"],
            before.values().sum::<usize>(),
            after.values().sum::<usize>()
        );
    }

    #[test]
    fn link_stats_tracker_computes_cycles_percentiles_and_attaches_on_stop() {
        let start = Instant::now();
        let mut tracker = LinkStatsTracker::new(start);
        tracker.sync_recording(Some("rec-1"), start);

        let ok_readings = Ok(vec![("rpm".into(), 850.0, Some(0x7E8))]);
        for ms in [10u64, 20, 30, 40, 100] {
            tracker.record_request(&ok_readings, Duration::from_millis(ms), false);
            tracker.record_ok_cycle();
        }
        tracker.record_request(&Err(ObdError::Timeout), Duration::from_millis(500), false);
        tracker.record_request(&Err(ObdError::Bus("STOPPED".into())), Duration::from_millis(50), true);
        tracker.record_recovery();

        let snap = tracker.snapshot(start + Duration::from_secs(2));
        assert_eq!(snap.ok_cycles, 5);
        assert_eq!(snap.timeouts, 1);
        assert_eq!(snap.retries, 1);
        assert_eq!(snap.recoveries, 1);
        assert_eq!(snap.rate_hz, 2.5);
        assert_eq!(snap.ecu_p50_ms.get("7E8").copied(), Some(30.0));
        assert!(snap.ecu_p95_ms.get("7E8").copied().unwrap() >= 88.0);

        let mut recorder = Recorder::default();
        recorder.start(
            obd_core::session::Session::default(),
            crate::history::HistoryVehicle::default(),
        );
        let id = recorder.active_id().unwrap().to_owned();
        recorder.push(
            Frame {
                values: [("rpm", 850.0)].into(),
                ..Default::default()
            },
            Instant::now(),
        );
        recorder.set_link_stats(Some(&id), snap.clone());
        let saved = recorder.stop().unwrap();
        assert_eq!(saved.diagnostics.len(), 1);
        assert_eq!(
            saved.diagnostics[0].moment,
            Some(obd_core::session::DiagnosticMoment::End)
        );
        assert_eq!(saved.diagnostics[0].link_stats.as_ref(), Some(&snap));
    }
}
