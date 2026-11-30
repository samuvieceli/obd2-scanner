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

use std::collections::{HashMap, HashSet};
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
use obd_core::pid::{self, BATTERY_VOLTAGE_KEY};
use obd_core::session::{Frame, Snapshot};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::CmdError;
use crate::recorder::Recorder;

/// Opens the same adapter again (same port, same settings).
pub type Reopen =
    Box<dyn FnMut(Instant, Arc<AtomicBool>, &AdapterInfo) -> Result<Elm327, CmdError> + Send>;

type Job = Box<dyn FnOnce(&mut Elm327) + Send>;

enum Msg {
    Run(Job),
    SetLive(Vec<String>, bool),
    Stop,
}

pub struct Worker {
    cancelled: Arc<AtomicBool>,
    tx: Sender<Msg>,
    handle: Option<JoinHandle<()>>,
}

/// Event sent to the UI after every polling cycle.
#[derive(Serialize, Clone)]
pub struct LiveFrame {
    pub t_ms: u64,
    pub values: HashMap<String, f64>,
    /// Selected parameters without a valid sample in this cycle.
    pub missing: Vec<String>,
    /// Parameters that reached the failure limit in this cycle.
    pub deferred: Vec<String>,
    /// Polling cycles per second.
    pub rate_hz: f64,
}

/// Event sent to the UI when the state of the link changes.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LinkStatus {
    /// `recovering`, `recovered`, `vehicle_silent`, `reconnecting` or `reconnected`.
    pub state: &'static str,
    /// Reconnection attempt number (1-based), 0 otherwise.
    pub attempt: u32,
    /// Seconds until the next reconnection attempt.
    pub next_in_s: u64,
    pub adapter: Option<AdapterInfo>,
    pub error: Option<CmdError>,
}

const MAX_FAILURES: u32 = 3;
const RETRY_INTERVAL: Duration = Duration::from_secs(10);
const RETRY_SPACING: Duration = Duration::from_secs(2);
/// Idle "are you there?" interval.
const PING_EVERY: Duration = Duration::from_secs(10);
/// Pause after the car stopped answering (ignition off), before trying again.
const VEHICLE_SILENT_PAUSE: Duration = Duration::from_secs(5);

impl Worker {
    /// `reopen` enables automatic reconnection.
    pub fn spawn(
        mut elm: Elm327,
        vehicle_ready: bool,
        app: AppHandle,
        recorder: Arc<Mutex<Recorder>>,
        reopen: Option<Reopen>,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<Msg>();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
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
                        .then(|| VehicleWait::new("recovered", Instant::now())),
                    cancelled: stop,
                    paused_until: None,
                    generation: 0,
                };
                run_loop(&mut link, &rx, &recorder);
                // Connection closed: the minutes after a fault collected so
                // far are better than nothing.
                finish_blackbox(&link.app);
            })
            .expect("spawn worker thread");
        Self {
            cancelled,
            tx,
            handle: Some(handle),
        }
    }

    /// Queues `f` to run on the worker thread (between live-data reads).
    pub fn call_async<F>(&self, f: F) -> Result<(), ObdError>
    where
        F: FnOnce(&mut Elm327) + Send + 'static,
    {
        self.tx
            .send(Msg::Run(Box::new(f)))
            .map_err(|_| ObdError::NotConnected)
    }

    pub fn set_live(&self, keys: Vec<String>, polling: bool) -> Result<(), ObdError> {
        self.tx
            .send(Msg::SetLive(keys, polling))
            .map_err(|_| ObdError::NotConnected)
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
    first_sample_after_recovery: Option<Instant>,
    waiting: Option<VehicleWait>,
    cancelled: Arc<AtomicBool>,
    /// No polling until then (the car stopped answering).
    paused_until: Option<Instant>,
    /// Counts recoveries and reconnections, so a polling cycle can tell
    /// that the adapter was reset under it.
    generation: u64,
}

struct VehicleWait {
    started: Instant,
    next: Instant,
    recovered_state: &'static str,
}

impl VehicleWait {
    fn new(recovered_state: &'static str, now: Instant) -> Self {
        Self {
            started: now,
            next: now + VEHICLE_SILENT_PAUSE,
            recovered_state,
        }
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
            state,
            attempt: 0,
            next_in_s: 0,
            adapter: None,
            error: None,
        }
    }

    fn emit(&self, s: LinkStatus) {
        note_link(&s);
        let _ = self.app.emit("link-status", s);
    }

    /// New adapter details for later commands (reports, recordings).
    fn publish_adapter(&self) {
        let state = self.app.state::<crate::AppState>();
        *state.adapter.lock().unwrap() = Some(self.elm.info.clone());
    }

    fn wait_for_vehicle(&mut self, error: ObdError, recovered_state: &'static str) {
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
        self.waiting = Some(VehicleWait::new(recovered_state, now));
        self.emit(LinkStatus {
            next_in_s: VEHICLE_SILENT_PAUSE.as_secs(),
            error: Some(error.into()),
            ..self.status("vehicle_silent")
        });
    }

    fn vehicle_back(&mut self, ctx: &mut Ctx, state: &'static str, attempt: u32) {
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
        self.vehicle.record_cycle(true, true, now);
        self.first_sample_after_recovery = Some(now);
        ctx.failures.clear();
        ctx.empty_cycles = 0;
        self.publish_adapter();
        self.emit(LinkStatus {
            attempt,
            adapter: Some(self.elm.info.clone()),
            ..self.status(state)
        });
    }

    /// Records transport health. ECU silence is tracked separately by cycle.
    fn observe<T>(&mut self, r: &Result<T, ObdError>, rx: &Receiver<Msg>, ctx: &mut Ctx) -> Flow {
        if self.cancelled.load(Ordering::Relaxed) {
            return Flow::Stop;
        }
        let outcome = if self.elm.link_lost() {
            Outcome::LinkLost
        } else if matches!(r, Err(ObdError::Bus(_) | ObdError::Parse(_))) {
            // A reported bus error or malformed payload is still traffic
            // from the adapter, even when no ECU sample can be used.
            Outcome::Answered
        } else {
            Outcome::of(r)
        };
        match self.health.record(outcome) {
            Action::Continue => Flow::Go,
            Action::Recover => self.recover(rx, ctx, outcome == Outcome::AdapterReset),
            Action::Reconnect => self.reconnect(rx, ctx, None),
        }
    }

    fn recover(&mut self, rx: &Receiver<Msg>, ctx: &mut Ctx, adapter_restarted: bool) -> Flow {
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
        match result {
            Ok(()) => self.vehicle_back(ctx, "recovered", 0),
            Err(error) if is_fatal(&error) || self.elm.link_lost() => {
                return self.reconnect(rx, ctx, Some(error.into()));
            }
            Err(error) => self.wait_for_vehicle(error, "recovered"),
        }
        Flow::Go
    }

    fn probe_waiting_vehicle(&mut self, rx: &Receiver<Msg>, ctx: &mut Ctx) -> Flow {
        let Some(wait) = &mut self.waiting else {
            return Flow::Go;
        };
        wait.next = Instant::now() + VEHICLE_SILENT_PAUSE;
        let state = wait.recovered_state;
        match self.elm.reconnect_vehicle().map(|_| ()) {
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
        let deadline = Instant::now() + health::RECONNECT_GIVE_UP;
        let mut last =
            cause.unwrap_or_else(|| CmdError::from(ObdError::Connection("link lost".into())));
        self.generation += 1;
        self.elm.close();
        if self.reopen.is_none() {
            crate::debug::error("connection lost", serde_json::to_value(&last).ok());
            let _ = self.app.emit("connection-lost", last);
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
                    Ok(Msg::Run(job)) => drop(job),
                    Ok(Msg::SetLive(keys, on)) => {
                        ctx.set_live(keys);
                        ctx.set_polling(on);
                    }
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
            match result {
                Ok(()) => self.vehicle_back(ctx, "reconnected", attempt),
                Err(error) => {
                    self.publish_adapter();
                    self.wait_for_vehicle(error, "reconnected");
                }
            }
            return Flow::Go;
        }
        if self.cancelled.load(Ordering::Relaxed) {
            return Flow::Stop;
        }
        crate::debug::error(
            "connection lost, gave up reconnecting",
            serde_json::to_value(&last).ok(),
        );
        let _ = self.app.emit("connection-lost", last);
        Flow::Stop
    }
}

/// Grouped requests without an answer, in a row, before falling back to one
/// PID per request.
const MULTI_SILENT_LIMIT: u32 = 3;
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
    failures: HashMap<String, ReadFailures>,
    observed: HashSet<String>,
    next_probe: Instant,
    multi_ok: bool,
    /// Polling cycles in a row where nothing answered.
    empty_cycles: u32,
    /// Grouped requests that got no answer in a row; one silence can be a
    /// glitch, so grouping is turned off only after a few.
    multi_silent: u32,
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
            failures: HashMap::new(),
            observed: HashSet::new(),
            next_probe: now,
            multi_ok: true,
            multi_silent: 0,
            empty_cycles: 0,
        }
    }

    fn set_live(&mut self, keys: Vec<String>) {
        self.failures.retain(|key, _| keys.contains(key));
        self.live = keys;
    }

    fn set_polling(&mut self, on: bool) {
        if on && !self.polling {
            self.failures.clear();
        }
        self.polling = on;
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

/// Splits the live keys into requests. Keys sharing a PID (or a
/// manufacturer request) are read together; unknown keys are skipped.
/// Manufacturer requests come last, so the adapter switches its addressing
/// to single control units once per cycle.
fn request_groups(live: &[String], multi: bool) -> Vec<Group> {
    let mut groups = Vec::new();
    let mut per_pid: Vec<(u8, Vec<String>)> = Vec::new();
    let mut per_request: Vec<Group> = Vec::new();
    for key in live {
        if key == BATTERY_VOLTAGE_KEY {
            groups.push(Group {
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
    let size = if multi { 6 } else { 1 };
    for chunk in per_pid.chunks(size) {
        groups.push(Group {
            pids: chunk.iter().map(|(p, _)| *p).collect(),
            maker: None,
            keys: chunk.iter().flat_map(|(_, k)| k.clone()).collect(),
        });
    }
    groups.extend(per_request);
    groups
}

/// Ordinary reads stay grouped. An overdue probe runs separately, so a
/// missing PID in a grouped response gets another chance on its own.
fn polling_groups(ctx: &mut Ctx, keys: &[String], multi: bool, now: Instant) -> Vec<Group> {
    let mut normal = Vec::new();
    let mut overdue = Vec::new();
    for key in keys {
        match ctx.failures.get(key) {
            Some(f) if f.count >= MAX_FAILURES => {
                if let Some(at) = f.retry_at.filter(|at| *at <= now) {
                    overdue.push((at, key));
                }
            }
            _ => normal.push(key.clone()),
        }
    }
    let mut groups = request_groups(&normal, multi);
    if now >= ctx.next_probe {
        overdue.sort_by_key(|(at, _)| *at);
        let keys: Vec<_> = overdue.into_iter().map(|(_, key)| key.clone()).collect();
        let mut probes = request_groups(&keys, false);
        // Grouping orders battery/OBD/manufacturer reads, so explicitly take
        // the request containing the oldest due key.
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
    groups
}

/// Applies one message; returns false when the worker must stop.
fn apply(msg: Msg, link: &mut Link, rx: &Receiver<Msg>, ctx: &mut Ctx) -> bool {
    match msg {
        Msg::Run(job) => {
            let contacts = link.elm.vehicle_contacts();
            job(&mut link.elm);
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
        Msg::SetLive(keys, on) => {
            ctx.set_live(keys);
            ctx.set_polling(on);
        }
        Msg::Stop => return false,
    }
    true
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
    // Debug mode: speed of the readings, every 10 s.
    let mut last_perf = Instant::now();
    let mut perf_cycles: u32 = 0;
    let mut last_traffic = Instant::now();
    let mut interpreter_generation = link.generation;

    'cycles: loop {
        if link.cancelled.load(Ordering::Relaxed) {
            return;
        }
        if interpreter_generation != link.generation {
            interpreter = Interpreter::new();
            interpreter_generation = link.generation;
        }
        let paused = link.paused_until.is_some_and(|t| Instant::now() < t);
        // A terminal command changed the adapter's setup (header, filter,
        // protocol): values read now could come from the wrong unit, so
        // live reading waits until leaving the terminal puts it back.
        let terminal_setup = link
            .app
            .state::<crate::AppState>()
            .terminal_changed_setup
            .load(Ordering::Relaxed);
        let active = ctx.polling
            && !ctx.live.is_empty()
            && !paused
            && !terminal_setup
            && link.waiting.is_none();
        let probe_due = !terminal_setup
            && ctx.polling
            && link
                .waiting
                .as_ref()
                .is_some_and(|wait| Instant::now() >= wait.next);
        // Wait for work when idle, only peek while polling.
        let first = if active || probe_due {
            match rx.try_recv() {
                Ok(m) => Some(m),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        } else {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
        if let Some(m) = first {
            last_traffic = Instant::now();
            if !apply(m, link, rx, &mut ctx) {
                return;
            }
            continue;
        }
        if probe_due {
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
            .filter(|key| key_support(&link.elm.info, key) != Some(false))
            .cloned()
            .collect();
        let multi = ctx.multi_ok && link.elm.config.multi_pid && link.elm.info.is_can();
        let groups = polling_groups(&mut ctx, &keys, multi, Instant::now());
        if groups.is_empty() {
            // Wait for the next deferred probe while servicing UI jobs and
            // the same heartbeat used when regular polling is idle.
            link.paused_until = Some(Instant::now() + Duration::from_millis(250));
            continue;
        }
        last_traffic = Instant::now();

        let mut values = HashMap::new();
        let mut deferred = Vec::new();
        let mut refused = Vec::new();
        let mut vehicle_attempted = false;
        let mut vehicle_answered = false;
        let mut attempted_grouped = false;
        let cycle_generation = link.generation;
        for group in groups {
            // Serve pending UI requests between reads.
            while let Ok(m) = rx.try_recv() {
                if !apply(m, link, rx, &mut ctx) {
                    return;
                }
            }
            if !ctx.polling || link.generation != cycle_generation {
                continue 'cycles;
            }
            // A queued change may have removed keys while this batch waited.
            if !group.keys.iter().all(|key| ctx.live.contains(key)) {
                continue;
            }
            attempted_grouped |= group.pids.len() > 1;
            let elm = &mut link.elm;
            let result: Result<Vec<(String, f64)>, ObdError> = match (group.maker, &group.pids[..])
            {
                (Some(id), _) => maker::read(elm, id, &group.keys),
                (None, []) => elm
                    .battery_voltage()
                    .map(|v| vec![(BATTERY_VOLTAGE_KEY.to_string(), v)]),
                (None, [one]) => elm.read_pid_values(*one),
                (None, many) => match elm.read_pids_multi(many) {
                    // Car or adapter does not cope with grouped requests
                    // (refusal, silence or garbage): one PID per request for
                    // the rest of this session. Silence still counts for the
                    // health check below. "NO DATA" or "UNABLE TO CONNECT"
                    // is no refusal of grouping (none of the group's PIDs
                    // answered, or the ignition is off): keep grouping.
                    Err(e) if matches!(e, ObdError::NoData | ObdError::UnableToConnect) => Err(e),
                    Err(e) if Outcome::of_error(&e) != Outcome::LinkLost => {
                        if Outcome::of_error(&e) == Outcome::Answered {
                            ctx.multi_ok = false;
                            continue;
                        }
                        ctx.multi_silent += 1;
                        if ctx.multi_silent >= MULTI_SILENT_LIMIT {
                            ctx.multi_ok = false;
                        }
                        Err(e)
                    }
                    r => {
                        if r.is_ok() {
                            ctx.multi_silent = 0;
                        }
                        r
                    }
                },
            };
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
                        if let Some((_, v)) = got.iter().find(|(k, v)| k == key && v.is_finite()) {
                            vehicle_answered |= key != BATTERY_VOLTAGE_KEY;
                            ctx.failures.remove(key);
                            if !ctx.observed.contains(key) {
                                ctx.observed.insert(key.clone());
                            }
                            values.insert(key.clone(), *v);
                        } else {
                            refused.push(key.clone());
                        }
                    }
                }
                // "UNABLE TO CONNECT" is about the whole vehicle. Other
                // failures count only under the conditions below, after the
                // link health check has had a chance to handle them.
                Err(ObdError::UnableToConnect) => {}
                Err(e)
                    if matches!(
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
        if link
            .vehicle
            .record_cycle(vehicle_attempted, vehicle_answered, now)
        {
            if attempted_grouped && ctx.multi_ok {
                // A clone can refuse the whole batch with NO DATA while
                // the same PIDs work individually.
                ctx.multi_ok = false;
                continue;
            }
            link.wait_for_vehicle(ObdError::UnableToConnect, "recovered");
            continue;
        }
        if vehicle_answered
            && let Some(confirmed) = link.first_sample_after_recovery.take()
            && crate::debug::on()
        {
            crate::debug::perf(
                "first live vehicle sample after recovery",
                serde_json::json!({
                    "elapsed_ms": now.saturating_duration_since(confirmed).as_millis(),
                }),
            );
        }
        values.retain(|key, _| ctx.live.contains(key));
        for key in refused {
            if !ctx.live.contains(&key) {
                continue;
            }
            let support = key_support(&link.elm.info, &key);
            let observed = ctx.observed.contains(&key);
            let confirmed = support == Some(true) || observed;
            // If nothing answered, leave established OBD parameters to the
            // usual quiet-vehicle backoff. A probe that already runs slowly
            // must move its deadline even if it was the only request.
            let failures = ctx.failures.entry(key.clone()).or_default();
            if (!values.is_empty()
                || support.is_none()
                || observed
                || failures.count >= MAX_FAILURES)
                && failures.record(confirmed, now)
            {
                deferred.push(key);
            }
        }
        let missing: Vec<_> = keys
            .into_iter()
            .filter(|key| ctx.live.contains(key) && !values.contains_key(key))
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
        }
        let t_ms = start.elapsed().as_millis() as u64;
        let t_s = t_ms as f64 / 1000.0;
        interpreter.mark_missing(t_s, &missing);
        for (k, v) in &values {
            interpreter.push(k, t_s, *v);
        }
        let rate_hz = 1.0 / last_cycle.elapsed().as_secs_f64().max(0.001);
        last_cycle = Instant::now();
        let watching = if values.is_empty() {
            tick_blackbox(&link.app);
            false
        } else {
            let frame = Frame {
                t_ms,
                values: values.clone().into_iter().collect(),
            };
            if let Ok(mut r) = recorder.lock() {
                r.push(frame.clone());
            }
            feed_blackbox(&link.app, frame)
        };
        if crate::debug::on() {
            perf_cycles += 1;
            if !deferred.is_empty() {
                crate::debug::perf(
                    "parameters reached the live reading failure limit",
                    serde_json::json!({ "deferred": deferred }),
                );
            }
            if last_perf.elapsed() >= Duration::from_secs(10) {
                let secs = last_perf.elapsed().as_secs_f64();
                crate::debug::perf(
                    "polling",
                    serde_json::json!({
                        "cycles_per_s": (f64::from(perf_cycles) / secs * 10.0).round() / 10.0,
                        "parameters": ctx.live.len(),
                        "answered": values.len(),
                        "multi_pid": ctx.multi_ok,
                    }),
                );
                last_perf = Instant::now();
                perf_cycles = 0;
            }
        }
        let _ = link.app.emit(
            "live-frame",
            LiveFrame {
                t_ms,
                values,
                missing,
                deferred,
                rate_hz: (rate_hz * 10.0).round() / 10.0,
            },
        );
        if last_findings.elapsed() >= Duration::from_secs(1) {
            last_findings = Instant::now();
            let _ = link.app.emit("findings", interpreter.evaluate());
        }
        if watching && let Flow::Stop = checks.run(link, rx, &mut ctx, recorder) {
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
        crate::blackbox::save_clip(app, clip, now, b.dir.clone());
    }
    true
}

/// Ends a clip whose time is over while no frames come (reading paused).
fn tick_blackbox(app: &AppHandle) {
    let state = app.state::<crate::AppState>();
    let mut b = state.blackbox.lock().unwrap();
    let now = b.now_ms();
    if let Some(clip) = b.data.tick(now) {
        crate::blackbox::save_clip(app, clip, now, b.dir.clone());
    }
}

fn finish_blackbox(app: &AppHandle) {
    let state = app.state::<crate::AppState>();
    let mut b = state.blackbox.lock().unwrap();
    let now = b.now_ms();
    if let Some(clip) = b.data.finish() {
        crate::blackbox::save_clip(app, clip, now, b.dir.clone());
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
        let now = Instant::now();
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
        if self.watch.needs_baseline() && no_status {
            read_lists = true;
        }
        if !read_lists
            && !self.watch.needs_baseline()
            && self.pending_refused < CHECK_GIVE_UP
            && now >= self.next_pending
        {
            self.next_pending = now + PENDING_EVERY;
            match Self::ask(link, rx, ctx, &mut self.pending_refused, |e| {
                e.read_pending_dtcs()
            }) {
                Err(()) => return Flow::Stop,
                Ok(Some(list)) => {
                    let codes: Vec<String> = list.into_iter().map(|d| d.0).collect();
                    read_lists = self.watch.pending_changed(&codes) || no_status;
                }
                Ok(None) => self.next_pending = now + PENDING_SLOW,
            }
        }
        if !read_lists {
            return Flow::Go;
        }
        let mut refused = 0;
        let stored = match Self::ask(link, rx, ctx, &mut refused, |e| e.read_stored_dtcs()) {
            Err(()) => return Flow::Stop,
            Ok(Some(l)) => l,
            Ok(None) => return Flow::Go,
        };
        let pending = if self.pending_refused >= CHECK_GIVE_UP {
            Vec::new()
        } else {
            match Self::ask(link, rx, ctx, &mut self.pending_refused, |e| {
                e.read_pending_dtcs()
            }) {
                Err(()) => return Flow::Stop,
                Ok(Some(l)) => l,
                Ok(None) => return Flow::Go,
            }
        };
        let codes = |l: &[obd_core::dtc::Dtc]| l.iter().map(|d| d.0.clone()).collect::<Vec<_>>();
        let faults = self.watch.codes(&codes(&stored), &codes(&pending));
        if faults.is_empty() {
            return Flow::Go;
        }

        // A fault: keep the codes (with their descriptions) and the car's
        // own freeze frame with the minutes around it.
        let app = link.app.clone();
        let state = app.state::<crate::AppState>();
        let lang = state.blackbox.lock().unwrap().lang.clone();
        let brand = crate::brand_of(state.identity.lock().unwrap().vin.as_deref());
        let permanent = link.elm.read_permanent_dtcs_checked().ok().flatten();
        let confirmed = faults.iter().any(|f| f.kind != "dtc_pending");
        let freeze = if confirmed {
            crate::freeze_frame(&mut link.elm, &lang, brand).ok()
        } else {
            None
        };
        let snap = Snapshot {
            dtcs: serde_json::to_value(crate::describe_codes(
                &stored,
                &pending,
                permanent.as_deref(),
                &lang,
                brand,
            ))
            .ok(),
            freeze: freeze.and_then(|f| serde_json::to_value(f).ok()),
            ..Snapshot::default()
        };
        let events = {
            let mut b = state.blackbox.lock().unwrap();
            let now = b.now_ms();
            for f in &faults {
                b.data.trigger(now, f.kind, &f.code);
            }
            b.data.attach(now, snap.clone());
            faults
                .iter()
                .map(|f| obd_core::session::Event {
                    t_ms: now,
                    kind: f.kind.into(),
                    code: f.code.clone(),
                })
                .collect()
        };
        let in_recording = {
            let mut r = recorder.lock().unwrap();
            let marked = faults.iter().all(|f| r.event(f.kind, &f.code));
            if marked && let Some(started) = r.started_at() {
                r.attach(started, snap);
            }
            marked
        };
        let _ = app.emit(
            "blackbox",
            crate::blackbox::BlackBoxNews {
                state: "fault",
                events,
                in_recording,
                name: None,
            },
        );
        Flow::Go
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_configuration_is_queued_together_and_rejects_a_stopped_worker() {
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = Worker {
            cancelled: Arc::new(AtomicBool::new(false)),
            tx,
            handle: None,
        };
        worker.set_live(vec!["speed".into()], true).unwrap();
        assert!(matches!(rx.try_recv(), Ok(Msg::SetLive(keys, true)) if keys == ["speed"]));
        drop(rx);
        assert!(matches!(
            worker.set_live(vec![], false),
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
}
