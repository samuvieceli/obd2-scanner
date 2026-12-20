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
use obd_core::elm327::{AdapterInfo, Elm327};
use obd_core::fault_watch::FaultWatch;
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

mod faults;
mod link;
mod polling;

use faults::*;
use link::*;
use polling::*;

pub(crate) use polling::LiveLinkTestSchedule;

/// Opens the same adapter again (same port, same settings).
pub type Reopen =
    Box<dyn FnMut(Instant, Arc<AtomicBool>, &AdapterInfo) -> Result<Elm327, CmdError> + Send>;

type Job = Box<dyn FnOnce(&mut Elm327) + Send>;

enum Msg {
    Run { job: Job, interrupts_live: bool },
    SetLive(Vec<String>, bool, Option<PollingMode>, u64),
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
    reconnecting: Arc<AtomicBool>,
    recording_gate: Arc<Mutex<RecordingGate>>,
    tx: Sender<Msg>,
    handle: Option<JoinHandle<()>>,
}

#[derive(Default)]
pub(crate) struct RecordingGate {
    pub(crate) revision: u64,
    pub(crate) suspended: bool,
}

impl RecordingGate {
    pub(crate) fn allows_recording(&self, expected_revision: Option<u64>) -> bool {
        !self.suspended && expected_revision.is_none_or(|rev| self.revision == rev)
    }
}

/// Event sent to the UI after every polling cycle.
#[derive(Serialize, Clone)]
pub struct LiveFrame {
    pub connection_id: u64,
    pub t_ms: u64,
    pub values: HashMap<String, f64>,
    pub speed_age_ms: Option<u64>,
    pub sample_ages_ms: Box<[u64]>,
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
        let reconnecting = Arc::new(AtomicBool::new(false));
        let link_reconnecting = reconnecting.clone();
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
                    reconnecting: link_reconnecting,
                    recording_gate: capture_gate,
                    paused_until: None,
                    generation: 0,
                    connection_id,
                    stats: LinkStatsTracker::new(Instant::now()),
                };
                run_loop(&mut link, &rx, &recorder);
                if let Some(id) = link.stats.recording_id.as_deref()
                    && let Ok(mut rec) = recorder.lock()
                    && link
                        .recording_gate
                        .lock()
                        .ok()
                        .is_some_and(|g| !g.suspended)
                {
                    rec.set_link_stats(Some(id), link.stats.snapshot(Instant::now()));
                }
                link.elm.finish_live_reading();
            })
            .expect("spawn worker thread");
        Self {
            connection_id,
            cancelled,
            reconnecting,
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
        if self.reconnecting.load(Ordering::Acquire) {
            return Err(ObdError::Connection("reconnecting".into()));
        }
        self.tx
            .send(Msg::Run {
                job: Box::new(f),
                interrupts_live,
            })
            .map_err(|_| ObdError::NotConnected)
    }

    pub fn set_live(
        &self,
        keys: Vec<String>,
        on: bool,
        mode: Option<PollingMode>,
        revision: u64,
    ) -> Result<(), ObdError> {
        self.tx
            .send(Msg::SetLive(keys, on, mode, revision))
            .map_err(|_| ObdError::NotConnected)
    }

    pub(crate) fn recording_gate(&self) -> Arc<Mutex<RecordingGate>> {
        Arc::clone(&self.recording_gate)
    }

    pub(crate) fn cancelled(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancelled)
    }

    pub(crate) fn recording_suspended(&self) -> bool {
        self.recording_gate.lock().ok().is_none_or(|g| g.suspended)
    }

    pub(crate) fn set_recording_suspended(&self, suspended: bool, revision: u64) -> bool {
        let Ok(mut gate) = self.recording_gate.lock() else {
            return false;
        };
        if gate.revision != revision {
            return false;
        }
        gate.suspended = suspended;
        true
    }

    #[cfg(test)]
    pub(crate) fn test_stub(connection_id: u64, revision: u64) -> Self {
        let (tx, _rx) = mpsc::channel();
        Self {
            connection_id,
            cancelled: Arc::new(AtomicBool::new(false)),
            reconnecting: Arc::new(AtomicBool::new(false)),
            recording_gate: Arc::new(Mutex::new(RecordingGate {
                revision,
                suspended: false,
            })),
            tx,
            handle: None,
        }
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
        Msg::SetLive(keys, on, mode, revision) => {
            if link
                .app
                .state::<crate::AppState>()
                .link_revision
                .load(Ordering::Acquire)
                != revision
            {
                return true;
            }
            let prev_revision = ctx.live_revision;
            if !on {
                link.elm.finish_live_reading();
            }
            ctx.configure(keys, on, mode);
            if !on || ctx.live_revision != prev_revision {
                link.paused_until = None;
                ctx.empty_cycles = 0;
            }
        }
        Msg::Stop => return false,
    }
    true
}

fn run_loop(link: &mut Link, rx: &Receiver<Msg>, recorder: &Arc<Mutex<Recorder>>) {
    let start = Instant::now();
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
    let mut last_stats_snapshot: Option<Instant> = None;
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
            if !link.elm.info.transport.starts_with("Demo")
                && (crate::debug::on() || crate::debug::collector_active())
            {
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
        // Engine route (car test of the 2022 Onix): live readings through
        // the engine's address when the car's data names one (the core
        // ignores a route that does not fit the car's CAN identifiers).
        link.elm.set_live_route(obd_core::maker::live_route(&keys));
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
        if link.stats.recording_id.as_deref() != active_id.as_deref() {
            last_stats_snapshot = None;
        }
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
            if group.is_probe {
                mark_probe_dispatched(&mut ctx, group, request_started);
            }
            let result = {
                let _live = crate::debug::live_poll_guard();
                read_group(&mut link.elm, group)
            };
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
            let collect_perf = !link.elm.info.transport.starts_with("Demo")
                && (crate::debug::on() || crate::debug::collector_active());
            if collect_perf {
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
            && !link.elm.info.transport.starts_with("Demo")
            && (crate::debug::on() || crate::debug::collector_active())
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
            if ctx.record_missing(
                &link.elm.info,
                &key,
                if key == BATTERY_VOLTAGE_KEY {
                    !values.is_empty()
                } else {
                    vehicle_answered
                },
                now,
            ) {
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
        interpreter.push_frame(&frame);
        let rate_hz = 1.0 / last_cycle.elapsed().as_secs_f64().max(0.001);
        let samples_per_s = rate.record(now, values.len());
        last_cycle = Instant::now();
        let link_stats =
            if should_snapshot_stats(active_id.is_some(), last_stats_snapshot, captured_at) {
                last_stats_snapshot = Some(captured_at);
                Some(link.stats.snapshot(captured_at))
            } else {
                None
            };
        let watching = if !recordable_cycle(&frame) {
            if let Some(stats) = link_stats
                && let Ok(mut rec) = recorder.lock()
                && link
                    .recording_gate
                    .lock()
                    .ok()
                    .is_some_and(|g| !g.suspended)
            {
                rec.set_link_stats(link.stats.recording_id.as_deref(), stats);
            }
            false
        } else {
            let watching = feed_recording(
                recorder,
                &link.recording_gate,
                link.stats.recording_id.as_deref(),
                &frame,
                captured_at,
                link_stats,
                link.elm.info.transport.starts_with("Demo"),
            );
            watching && !values.is_empty()
        };
        let collect_perf = !link.elm.info.transport.starts_with("Demo")
            && (crate::debug::on() || crate::debug::collector_active());
        if collect_perf {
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
            if last_perf.elapsed() >= Duration::from_secs(5) {
                let secs = last_perf.elapsed().as_secs_f64();
                let rates: HashMap<_, _> = perf_samples
                    .drain()
                    .map(|(key, count)| (key, (count as f64 / secs * 10.0).round() / 10.0))
                    .collect();
                let snap = link.stats.snapshot(Instant::now());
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
                        "ok_cycles": snap.ok_cycles,
                        "retries": snap.retries,
                        "recoveries": snap.recoveries,
                        "ecu_p50_ms": snap.ecu_p50_ms,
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
        if !values.is_empty() || !missing.is_empty() || !deferred.is_empty() {
            let _ = link.app.emit(
                "live-frame",
                LiveFrame {
                    connection_id: link.connection_id,
                    t_ms,
                    values,
                    sources,
                    speed_age_ms,
                    sample_ages_ms: frame.sample_ages_ms,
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
        }
        if watching
            && ctx.mode != PollingMode::Precise
            && let Flow::Stop = checks.run(link, rx, &mut ctx, recorder)
        {
            return;
        }
    }
}

const STATS_SNAPSHOT_EVERY: Duration = Duration::from_secs(1);

fn should_snapshot_stats(recording_active: bool, last: Option<Instant>, now: Instant) -> bool {
    recording_active
        && last.is_none_or(|at| now.saturating_duration_since(at) >= STATS_SNAPSHOT_EVERY)
}

/// Notes a change of the link in the debug diary.
fn note_link(s: &LinkStatus) {
    if crate::debug::on() {
        crate::debug::link(&format!("link {}", s.state), serde_json::to_value(s).ok());
    }
}

fn recordable_cycle(frame: &Frame) -> bool {
    !frame.values.is_empty() || !frame.missing.is_empty()
}

fn feed_recording(
    recorder: &Mutex<Recorder>,
    gate: &Mutex<RecordingGate>,
    expected_recording_id: Option<&str>,
    frame: &Frame,
    captured_at: Instant,
    link_stats: Option<LinkStats>,
    demo: bool,
) -> bool {
    let Ok(mut recorder) = recorder.lock() else {
        return false;
    };
    if gate.lock().ok().is_none_or(|g| g.suspended) {
        return false;
    }
    if recorder.active_id() != expected_recording_id {
        return false;
    }
    recorder.push(frame.clone(), captured_at);
    if let Some(stats) = link_stats {
        recorder.set_link_stats(expected_recording_id, stats);
    }
    !demo && recorder.is_recording()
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
    fn a_failed_poll_survives_recording_but_a_pause_does_not() {
        assert!(!recordable_cycle(&Frame::default()));
        let recorder = Mutex::new(Recorder::default());
        recorder.lock().unwrap().start(
            obd_core::session::Session::default(),
            crate::history::HistoryVehicle::default(),
        );
        let rec_id = recorder.lock().unwrap().active_id().map(str::to_owned);
        let gate = Mutex::new(RecordingGate::default());
        let frame = Frame {
            missing: ["rpm".into()].into(),
            ..Default::default()
        };
        assert!(recordable_cycle(&frame));
        feed_recording(
            &recorder,
            &gate,
            rec_id.as_deref(),
            &frame,
            Instant::now(),
            None,
            false,
        );
        let mut r = recorder.lock().unwrap();
        let saved = r.stop().unwrap();
        assert_eq!(saved.frames[0].missing, frame.missing);
    }

    #[test]
    fn recording_skips_samples_while_identity_is_unconfirmed() {
        let (tx, _) = std::sync::mpsc::channel();
        let worker = Worker {
            connection_id: 1,
            cancelled: Arc::new(AtomicBool::new(false)),
            reconnecting: Arc::new(AtomicBool::new(false)),
            recording_gate: Arc::new(Mutex::new(RecordingGate::default())),
            tx,
            handle: None,
        };
        let recorder = Mutex::new(Recorder::default());
        recorder.lock().unwrap().start(
            obd_core::session::Session::default(),
            crate::history::HistoryVehicle::default(),
        );
        let rec_id = recorder.lock().unwrap().active_id().map(str::to_owned);
        let sample = |rpm| Frame {
            values: [("rpm", rpm)].into(),
            ..Default::default()
        };
        feed_recording(
            &recorder,
            &worker.recording_gate,
            rec_id.as_deref(),
            &sample(700.0),
            Instant::now(),
            None,
            false,
        );
        assert!(worker.set_recording_suspended(true, 0));
        assert!(worker.recording_suspended());
        worker.recording_gate.lock().unwrap().revision += 1;
        assert!(!worker.set_recording_suspended(false, 0));
        feed_recording(
            &recorder,
            &worker.recording_gate,
            rec_id.as_deref(),
            &sample(1400.0),
            Instant::now(),
            None,
            false,
        );
        assert!(worker.set_recording_suspended(false, 1));
        feed_recording(
            &recorder,
            &worker.recording_gate,
            rec_id.as_deref(),
            &sample(900.0),
            Instant::now(),
            None,
            false,
        );
        // A frame collected for a different (stale or pre-start) recording is dropped.
        assert!(!feed_recording(
            &recorder,
            &worker.recording_gate,
            Some("stale-recording-id"),
            &sample(2500.0),
            Instant::now(),
            None,
            false,
        ));
        assert!(!feed_recording(
            &recorder,
            &worker.recording_gate,
            None,
            &sample(2600.0),
            Instant::now(),
            None,
            false,
        ));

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
            reconnecting: Arc::new(AtomicBool::new(false)),
            recording_gate: Arc::new(Mutex::new(RecordingGate::default())),
            tx,
            handle: None,
        };
        worker
            .set_live(vec!["speed".into()], true, Some(PollingMode::Normal), 7)
            .unwrap();
        assert!(
            matches!(rx.try_recv(), Ok(Msg::SetLive(keys, true, Some(PollingMode::Normal), 7)) if keys == ["speed"])
        );
        worker.set_live(vec!["rpm".into()], true, None, 7).unwrap();
        assert!(matches!(rx.try_recv(), Ok(Msg::SetLive(keys, true, None, 7)) if keys == ["rpm"]));
        drop(rx);
        assert!(matches!(
            worker.set_live(vec![], false, Some(PollingMode::Normal), 7),
            Err(ObdError::NotConnected)
        ));
    }

    #[test]
    fn background_updates_keep_test_inputs_and_precision_deadline() {
        let mut ctx = Ctx::new(Instant::now());
        ctx.configure(vec!["rpm".into()], true, Some(PollingMode::Guided));
        ctx.configure(vec!["coolant_temp".into()], true, None);
        assert_eq!(ctx.mode, PollingMode::Guided);
        assert_eq!(ctx.live, ["rpm"]);

        ctx.configure(vec!["speed".into()], true, Some(PollingMode::Precise));
        let deadline = ctx.precise_until.unwrap();
        ctx.configure(vec!["rpm".into()], true, None);
        assert_eq!(ctx.mode, PollingMode::Precise);
        assert_eq!(ctx.live, ["speed", "rpm"]);
        assert_eq!(ctx.precise_until, Some(deadline));
        ctx.expire_precision(deadline);
        ctx.configure(vec!["speed".into(), "coolant_temp".into()], true, None);
        assert_eq!(ctx.mode, PollingMode::Performance);
        assert_eq!(ctx.live, ["speed", "coolant_temp"]);

        ctx.configure(vec!["rpm".into()], false, Some(PollingMode::Normal));
        assert_eq!(ctx.mode, PollingMode::Normal);
        assert!(!ctx.polling);
        assert_eq!(ctx.live, ["rpm"]);
        ctx.configure(vec!["coolant_temp".into()], true, None);
        assert_eq!(ctx.live, ["coolant_temp"]);
        assert!(ctx.polling);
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
        assert!(first[1].is_probe);
        // Planning alone must not advance next_probe / retry_at before dispatch.
        assert_eq!(polling_groups(&mut ctx, &keys, true, retry).len(), 2);

        mark_probe_dispatched(&mut ctx, &first[1], retry);
        assert_eq!(polling_groups(&mut ctx, &keys, true, retry).len(), 1);

        // A valid response removes the failed-read state.
        ctx.failures.remove("speed");
        let second = polling_groups(&mut ctx, &keys, true, retry + RETRY_SPACING);
        assert_eq!(second.len(), 2);
        assert_eq!(second[0].pids, [0x0C, 0x0D, 0x11]);
        assert_eq!(second[1].pids, [0x05]);
        assert!(second[1].is_probe);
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
        ctx.configure(keys.clone(), true, Some(PollingMode::Normal));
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
        // Speed and rpm stay together (both critical); maf goes apart.
        let separated = performance_groups(&ctx, keys, true);
        assert_eq!(separated[0].pids, [0x0D, 0x0C]);
        assert_eq!(separated[1].pids, [0x10]);
    }

    #[test]
    fn performance_rotates_other_requests_and_precision_expires() {
        let now = Instant::now();
        let mut ctx = Ctx::new(now);
        let keys = ["rpm", "speed", "coolant_temp", "maf", "battery_voltage"].map(str::to_owned);
        ctx.set_mode(PollingMode::Performance, now);
        let mut seen = HashSet::new();
        for i in 0..3 {
            let tick = now + Duration::from_millis(i * 80);
            let groups = polling_groups(&mut ctx, &keys, false, tick);
            // One PID per request: speed and rpm every cycle, one other.
            assert_eq!(groups.len(), 3);
            assert_eq!(groups[0].pids, [0x0D]);
            assert_eq!(groups[1].pids, [0x0C]);
            for key in &groups[2].keys {
                ctx.last_attempt.insert(key.clone(), tick);
                seen.insert(key.clone());
            }
        }
        assert_eq!(seen.len(), 3);
        ctx.set_mode(PollingMode::Precise, now);
        ctx.expire_precision(now + Duration::from_secs(119));
        assert_eq!(ctx.mode, PollingMode::Precise);
        ctx.expire_precision(now + Duration::from_secs(120));
        assert_eq!(ctx.mode, PollingMode::Performance);
    }

    #[test]
    fn performance_reads_critical_signals_every_cycle() {
        // Owner's rule (09/12/2026): rpm, throttle, manifold pressure and
        // load are never left to the rotation, even with a wide panel.
        let now = Instant::now();
        let mut ctx = Ctx::new(now);
        let keys = [
            "coolant_temp",
            "maf",
            "speed",
            "timing_advance",
            "rpm",
            "throttle",
            "intake_map",
            "engine_load",
            "stft_b1",
            "intake_temp",
        ]
        .map(str::to_owned);
        ctx.set_mode(PollingMode::Performance, now);
        for short in [false, true] {
            ctx.short_groups = short;
            for i in 0..5 {
                let tick = now + Duration::from_millis(i * 80);
                let groups = polling_groups(&mut ctx, &keys, true, tick);
                assert_eq!(groups[0].pids[0], 0x0D, "speed leads");
                let asked: Vec<&String> = groups.iter().flat_map(|g| &g.keys).collect();
                for key in ["speed", "rpm", "throttle", "intake_map", "engine_load"] {
                    assert!(asked.iter().any(|k| *k == key), "{key} in cycle {i}");
                }
                assert!(
                    !short || groups.iter().all(|g| optimize::fits_single_frame(&g.pids)),
                    "short groups in cycle {i}"
                );
                for key in asked {
                    ctx.last_attempt.insert(key.clone(), tick);
                }
            }
        }
    }

    #[test]
    fn performance_never_repeats_a_pid_of_the_fixed_requests() {
        let now = Instant::now();
        let mut ctx = Ctx::new(now);
        // Measured and commanded boost share PID 0x70; no speed selected.
        let keys = ["boost_pressure_cmd_a", "rpm", "boost_pressure_a", "maf"].map(str::to_owned);
        ctx.set_mode(PollingMode::Performance, now);
        for short in [false, true] {
            ctx.short_groups = short;
            let groups = polling_groups(&mut ctx, &keys, true, now);
            assert_eq!(groups[0].pids[0], 0x0C, "rpm leads without speed");
            let pids: Vec<u8> = groups.iter().flat_map(|g| g.pids.clone()).collect();
            assert_eq!(pids.iter().filter(|&&p| p == 0x70).count(), 1, "{pids:?}");
            let asked: Vec<&String> = groups.iter().flat_map(|g| &g.keys).collect();
            assert!(asked.iter().any(|k| *k == "boost_pressure_cmd_a"));
        }
    }

    #[test]
    fn performance_reads_the_maker_turbo_every_cycle() {
        // Owner, 09/12/2026: with the engine route the Onix turbo readings
        // join speed in every cycle of performance mode.
        let now = Instant::now();
        let mut ctx = Ctx::new(now);
        let keys = [
            "speed",
            "rpm",
            "maf",
            "coolant_temp",
            "mfr_onix_oil_temp",
            "mfr_onix_boost",
            "mfr_onix_intake_pressure_desired",
        ]
        .map(str::to_owned);
        ctx.set_mode(PollingMode::Performance, now);
        for i in 0..4 {
            let tick = now + Duration::from_millis(i * 80);
            let groups = polling_groups(&mut ctx, &keys, true, tick);
            assert_eq!(groups[0].pids[0], 0x0D);
            let asked: Vec<&String> = groups.iter().flat_map(|g| &g.keys).collect();
            for key in ["mfr_onix_boost", "mfr_onix_intake_pressure_desired"] {
                assert_eq!(
                    asked.iter().filter(|k| **k == key).count(),
                    1,
                    "{key} in cycle {i}"
                );
            }
            for key in asked {
                ctx.last_attempt.insert(key.clone(), tick);
            }
        }
        // Without multi-PID requests only speed and rpm stay fixed.
        let groups = performance_groups(&ctx, keys.to_vec(), false);
        assert_eq!(groups.len(), 3);
    }

    #[test]
    fn bands_follow_the_owner_rule() {
        let now = Instant::now();
        let mut ctx = Ctx::new(now);
        let group = |keys: &[&str]| Group {
            pids: vec![],
            maker: None,
            keys: keys.iter().map(|k| (*k).to_owned()).collect(),
            is_probe: false,
        };
        ctx.schedule_next(
            &group(&[
                "rpm",
                "mfr_onix_boost",
                "evap_purge",
                "coolant_temp",
                "mfr_onix_fan",
                "catalyst_temp_b1s1",
                "odometer",
                "unknown_key",
            ]),
            now,
        );
        let after = |key: &str| ctx.next_sample.get(key).map(|at| *at - now);
        assert_eq!(after("rpm"), None);
        assert_eq!(after("mfr_onix_boost"), None);
        assert_eq!(after("unknown_key"), None);
        assert_eq!(after("evap_purge"), Some(Duration::from_millis(500)));
        assert_eq!(after("mfr_onix_fan"), Some(Duration::from_millis(500)));
        assert_eq!(after("coolant_temp"), Some(Duration::from_secs(1)));
        assert_eq!(after("catalyst_temp_b1s1"), Some(Duration::from_secs(1)));
        assert_eq!(after("odometer"), Some(Duration::from_secs(30)));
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
        ctx.configure(keys.clone(), true, Some(PollingMode::Normal));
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
        ctx.configure(guided.clone(), true, Some(PollingMode::Guided));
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
        ctx.configure(short.to_vec(), true, Some(PollingMode::Normal));
        for group in polling_groups(&mut ctx, &short, true, now) {
            ctx.schedule_next(&group, now);
        }
        let mut wide = short.to_vec();
        wide.push("engine_load".into());
        ctx.configure(wide.clone(), true, Some(PollingMode::Normal));
        let next = polling_groups(&mut ctx, &wide, true, now + Duration::from_millis(100));
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].keys, ["rpm", "speed", "engine_load"]);
    }

    #[test]
    fn a_shared_request_keeps_all_selected_fields_without_another_pid() {
        let now = Instant::now();
        let keys = ["coolant_temp_1", "coolant_temp_2"].map(str::to_owned);
        let mut ctx = Ctx::new(now);
        ctx.configure(keys.to_vec(), true, Some(PollingMode::Normal));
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
        ctx.configure(keys.to_vec(), true, Some(PollingMode::Normal));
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
        ctx.configure(keys.clone(), true, Some(PollingMode::Normal));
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
            ctx.configure(keys.clone(), true, Some(PollingMode::Normal));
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
        tracker.record_request(
            &Err(ObdError::Bus("STOPPED".into())),
            Duration::from_millis(50),
            true,
        );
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

    #[test]
    fn link_stats_snapshot_is_throttled_to_once_per_second_and_only_while_recording() {
        let t0 = Instant::now();
        // Never snapshot when not recording.
        assert!(!should_snapshot_stats(false, None, t0));
        assert!(!should_snapshot_stats(
            false,
            Some(t0),
            t0 + Duration::from_secs(5)
        ));
        // First snapshot while recording runs immediately.
        assert!(should_snapshot_stats(true, None, t0));
        // Subsequent snapshots within < 1s are skipped (avoids 30 Hz sort/clone).
        assert!(!should_snapshot_stats(
            true,
            Some(t0),
            t0 + Duration::from_millis(33)
        ));
        assert!(!should_snapshot_stats(
            true,
            Some(t0),
            t0 + Duration::from_millis(999)
        ));
        // At >= 1s, snapshot runs again.
        assert!(should_snapshot_stats(
            true,
            Some(t0),
            t0 + Duration::from_secs(1)
        ));
    }
}
