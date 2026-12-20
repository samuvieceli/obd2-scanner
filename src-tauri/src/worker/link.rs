//! The adapter link: health tracking, recovery, reconnection and waiting for the car.

use super::*;

pub(super) fn is_fatal(e: &ObdError) -> bool {
    matches!(
        e,
        ObdError::Io(_) | ObdError::Connection(_) | ObdError::Port(..) | ObdError::NotConnected
    )
}

/// The adapter plus everything needed to keep it reachable.
pub(super) struct Link {
    pub(super) elm: Elm327,
    pub(super) app: AppHandle,
    pub(super) reopen: Option<Reopen>,
    pub(super) health: LinkHealth,
    pub(super) vehicle: VehicleHealth,
    pub(super) first_sample_after_recovery: Option<(Instant, Option<Duration>)>,
    pub(super) waiting: Option<VehicleWait>,
    pub(super) cancelled: Arc<AtomicBool>,
    pub(super) reconnecting: Arc<AtomicBool>,
    pub(super) recording_gate: Arc<Mutex<RecordingGate>>,
    /// No polling until then (the car stopped answering).
    pub(super) paused_until: Option<Instant>,
    /// Counts recoveries and reconnections, so a polling cycle can tell
    /// that the adapter was reset under it.
    pub(super) generation: u64,
    pub(super) connection_id: u64,
    pub(super) stats: LinkStatsTracker,
}

pub(super) const MAX_LATENCY_SAMPLES: usize = 4096;

pub(super) struct LinkStatsTracker {
    pub(super) recording_id: Option<String>,
    pub(super) started_at: Instant,
    pub(super) ok_cycles: u64,
    pub(super) retries: u64,
    pub(super) timeouts: u64,
    pub(super) recoveries: u64,
    pub(super) ecu_latencies_ms: BTreeMap<String, Vec<f64>>,
}

impl LinkStatsTracker {
    pub(super) fn new(now: Instant) -> Self {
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

    pub(super) fn sync_recording(&mut self, active_id: Option<&str>, now: Instant) {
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

    pub(super) fn record_request(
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

    pub(super) fn record_ok_cycle(&mut self) {
        self.ok_cycles += 1;
    }

    pub(super) fn record_recovery(&mut self) {
        self.recoveries += 1;
    }

    pub(super) fn snapshot(&self, now: Instant) -> LinkStats {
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
pub(super) struct VehicleWait {
    pub(super) started: Instant,
    pub(super) next: Instant,
    pub(super) recovered_state: &'static str,
    /// Until then the car is looked for even with no live reading (the car
    /// did not answer when the connection opened).
    pub(super) look_until: Option<Instant>,
}

impl VehicleWait {
    pub(super) fn new(recovered_state: &'static str, now: Instant) -> Self {
        Self {
            started: now,
            next: now + VEHICLE_SILENT_PAUSE,
            recovered_state,
            look_until: None,
        }
    }

    /// The adapter opened or reopened, but the car has yet to answer.
    pub(super) fn after_open(recovered_state: &'static str, now: Instant) -> Self {
        Self {
            look_until: Some(now + AUTO_RETRY_FOR),
            ..Self::new(recovered_state, now)
        }
    }

    pub(super) fn after_check(previous: Option<Self>, now: Instant) -> Self {
        let mut wait = previous.unwrap_or_else(|| Self::new("recovered", now));
        wait.next = now + VEHICLE_SILENT_PAUSE;
        wait
    }

    /// Time for the next look: always while reading live data, and for a
    /// while after a connection opened with the car silent.
    pub(super) fn due(&self, polling: bool, now: Instant) -> bool {
        now >= self.next && (polling || self.look_until.is_some_and(|until| now < until))
    }
}

/// The car found after a reconnection, compared by VIN.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum VehicleAfterReconnect {
    Same,
    Other,
    /// The car gives no VIN now: it cannot be told from another one, so the
    /// recording remains suspended until the person confirms.
    Unconfirmed,
}

pub(super) fn vehicle_after_reconnect(
    previous: Option<&str>,
    current: Option<&str>,
) -> VehicleAfterReconnect {
    match (previous, current) {
        (_, None) => VehicleAfterReconnect::Unconfirmed,
        (Some(before), Some(now)) if before.eq_ignore_ascii_case(now) => {
            VehicleAfterReconnect::Same
        }
        _ => VehicleAfterReconnect::Other,
    }
}

pub(super) fn reconcile_identity_after_reconnect(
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

pub(super) fn classify_outcome<T>(link_lost: bool, r: &Result<T, ObdError>) -> Outcome {
    if link_lost {
        Outcome::LinkLost
    } else {
        Outcome::of(r)
    }
}

/// Answer of [`Link::act`]: keep going or stop the worker.
pub(super) enum Flow {
    Go,
    Stop,
}

impl Link {
    pub(super) fn status(&self, state: &'static str) -> LinkStatus {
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
    pub(super) fn optimization_changed(&self, status: optimize::OptimizationStatus) {
        let revision = self
            .app
            .state::<crate::AppState>()
            .link_revision
            .load(Ordering::Relaxed);
        report_optimization(&self.app, self.connection_id, revision, &self.elm, &status);
    }

    pub(super) fn clear_optimization(&mut self) {
        if !self.elm.optimization().is_standard() {
            let wanted = self.elm.wanted_optimization();
            self.elm.drop_optimization_to_standard();
            self.optimization_changed(optimize::OptimizationStatus {
                wanted,
                active: optimize::LinkOptimization::STANDARD,
                reason: None,
            });
        }
    }

    pub(super) fn emit(&self, s: LinkStatus) {
        if !self.elm.info.transport.starts_with("Demo") {
            note_link(&s);
        }
        let _ = self.app.emit("link-status", s);
    }

    pub(super) fn emit_loss(&self, error: CmdError) {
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
    pub(super) fn publish_adapter(&self) {
        let state = self.app.state::<crate::AppState>();
        if let Ok(mut adapter) = state.adapter.lock() {
            *adapter = Some(self.elm.info.clone());
        }
    }

    pub(super) fn wait_for_vehicle(&mut self, error: ObdError, wait: VehicleWait) {
        self.app
            .state::<crate::AppState>()
            .link_revision
            .fetch_add(1, Ordering::Relaxed);
        self.suspend_capture();
        self.clear_optimization();
        self.generation += 1;
        self.paused_until = None;
        let now = Instant::now();
        if (crate::debug::on() || crate::debug::collector_active())
            && !self.elm.info.transport.starts_with("Demo")
        {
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
    pub(super) fn vehicle_back(&mut self, ctx: &mut Ctx, state: &'static str, attempt: u32) {
        if self.verify_vehicle() {
            ctx.reset_fault_checks = true;
            self.elm.set_live_route(None);
            ctx.observed.clear();
            ctx.smaller_groups.clear();
            ctx.last_attempt.clear();
        }
        let now = Instant::now();
        if let Some(wait) = self.waiting.take()
            && !self.elm.info.transport.starts_with("Demo")
            && (crate::debug::on() || crate::debug::collector_active())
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

    pub(super) fn verify_vehicle(&mut self) -> bool {
        let state = self.app.state::<crate::AppState>();
        if self.elm.info.transport.starts_with("Demo") {
            return false;
        }
        let Ok(previous_vin) = state.identity.lock().map(|id| id.vin.clone()) else {
            self.suspend_capture();
            return true;
        };
        let current_vin = self.elm.read_vin();
        let vehicle = vehicle_after_reconnect(previous_vin.as_deref(), current_vin.as_deref());
        if vehicle == VehicleAfterReconnect::Same {
            return false;
        }
        self.suspend_capture();
        if vehicle == VehicleAfterReconnect::Other {
            state.stop_active_recording(&self.app);
        }
        if let Ok(mut identity) = state.identity.lock() {
            reconcile_identity_after_reconnect(&mut identity, current_vin);
        }
        true
    }

    pub(super) fn suspend_capture(&self) {
        if self.elm.info.transport.starts_with("Demo") {
            return;
        }
        let state = self.app.state::<crate::AppState>();
        let revision = state.link_revision.load(Ordering::Acquire);
        *crate::lock_for_teardown(&self.recording_gate) = RecordingGate {
            revision,
            suspended: true,
        };
        crate::debug::suspend_vehicle_capture(&state);
    }

    /// Records transport health. ECU silence is tracked separately by cycle.
    pub(super) fn observe<T>(
        &mut self,
        r: &Result<T, ObdError>,
        rx: &Receiver<Msg>,
        ctx: &mut Ctx,
    ) -> Flow {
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

    pub(super) fn recover(
        &mut self,
        rx: &Receiver<Msg>,
        ctx: &mut Ctx,
        adapter_restarted: bool,
    ) -> Flow {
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

    pub(super) fn probe_waiting_vehicle(&mut self, rx: &Receiver<Msg>, ctx: &mut Ctx) -> Flow {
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
    pub(super) fn reconnect(
        &mut self,
        rx: &Receiver<Msg>,
        ctx: &mut Ctx,
        cause: Option<CmdError>,
    ) -> Flow {
        struct ReconnectingGuard(Arc<AtomicBool>);
        impl Drop for ReconnectingGuard {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        if self.cancelled.load(Ordering::Relaxed) {
            return Flow::Stop;
        }
        self.reconnecting.store(true, Ordering::Release);
        let _reconnecting_guard = ReconnectingGuard(Arc::clone(&self.reconnecting));
        self.app
            .state::<crate::AppState>()
            .link_revision
            .fetch_add(1, Ordering::Relaxed);
        self.suspend_capture();
        self.clear_optimization();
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
                    Ok(Msg::SetLive(keys, on, mode, revision)) => {
                        if self
                            .app
                            .state::<crate::AppState>()
                            .link_revision
                            .load(Ordering::Acquire)
                            == revision
                        {
                            ctx.configure(keys, on, mode);
                        }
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
