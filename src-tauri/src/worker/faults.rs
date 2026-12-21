//! Fault checks between live reads: check-engine light, pending and stored codes.

use super::*;

/// Quick "check-engine light on? how many codes?" question (mode 01 PID 01).
pub(super) const STATUS_EVERY: Duration = Duration::from_secs(5);
/// Pending codes (mode 07), which often show up before the light.
pub(super) const PENDING_EVERY: Duration = Duration::from_secs(30);
/// Pending codes again after the car did not answer them.
pub(super) const PENDING_SLOW: Duration = Duration::from_secs(60);
/// Refusals in a row before a question is not asked again (car without it).
pub(super) const CHECK_GIVE_UP: u32 = 3;

/// Looks for new faults between polling cycles while recording. Reads
/// only (modes 01, 02, 03, 07, 0A): nothing is written to the car.
pub(super) struct FaultChecks {
    pub(super) watch: FaultWatch,
    pub(super) next_status: Instant,
    pub(super) next_pending: Instant,
    pub(super) status_refused: u32,
    pub(super) pending_refused: u32,
}

/// Result of one question: the answer, or `None` (refused, or the link is
/// being checked). `Err` = stop the worker.
pub(super) type Asked<T> = Result<Option<T>, ()>;

impl FaultChecks {
    pub(super) fn new() -> Self {
        Self {
            watch: FaultWatch::new(),
            next_status: Instant::now(),
            next_pending: Instant::now() + PENDING_EVERY,
            status_refused: 0,
            pending_refused: 0,
        }
    }

    /// Asks the car through the health check, so a lost link is still noticed.
    pub(super) fn ask<T>(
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

    pub(super) fn run(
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
        let expected_revision = {
            let Ok(gate) = link.recording_gate.lock() else {
                return Flow::Go;
            };
            if gate.suspended {
                return Flow::Go;
            }
            gate.revision
        };
        let Some(expected_id) = recorder
            .lock()
            .ok()
            .and_then(|r| r.active_id().map(str::to_owned))
        else {
            return Flow::Go;
        };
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
                e.read_dtc_service(7)
            }) {
                Err(()) => return Flow::Stop,
                Ok(Some(list)) => {
                    if list.complete() {
                        let detected_codes = codes(&list.codes);
                        read_lists |= self.watch.pending_changed(&detected_codes);
                        pending_codes = Some(detected_codes);
                    } else {
                        self.next_pending = now + PENDING_SLOW;
                    }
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
            match Self::ask(link, rx, ctx, &mut 0, |e| e.read_dtc_service(3)) {
                Err(()) => return Flow::Stop,
                Ok(list) => list,
            }
        } else {
            None
        };
        if link.generation != generation
            || link
                .recording_gate
                .lock()
                .ok()
                .is_none_or(|gate| !gate.allows_recording(Some(expected_revision)))
        {
            return Flow::Go;
        }
        let stored_codes = stored
            .as_ref()
            .filter(|r| r.complete())
            .map(|r| codes(&r.codes));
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
        let lang = state
            .lang
            .0
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
        let Some((id, t_ms, status)) = record_detected_faults(
            recorder,
            &link.recording_gate,
            expected_revision,
            &expected_id,
            detected,
            &faults,
        ) else {
            return Flow::Go;
        };
        let _ = app.emit("recording-status", status);

        let brand = state
            .identity
            .lock()
            .ok()
            .and_then(|id| crate::brand_of(id.vin.as_deref()));
        let mut ignored_refused = 0;
        let Ok(permanent) = Self::ask(link, rx, ctx, &mut ignored_refused, |elm| {
            elm.read_dtc_service(10)
        }) else {
            return Flow::Stop;
        };
        if link.generation != generation {
            return Flow::Go;
        }

        let confirmed = faults
            .iter()
            .any(|f| f.kind != "dtc_pending" && !f.code.is_empty());
        let freeze = if confirmed {
            let Ok(freeze) = Self::ask(link, rx, ctx, &mut ignored_refused, |elm| {
                crate::freeze_frame(elm, &lang, brand)
            }) else {
                return Flow::Stop;
            };
            if link.generation != generation {
                return Flow::Go;
            }
            freeze.filter(|snapshot| {
                snapshot.dtc.as_ref().is_some_and(|dtc| {
                    faults
                        .iter()
                        .any(|f| f.kind != "dtc_pending" && f.code == dtc.code)
                })
            })
        } else {
            None
        };
        let mut snap = Snapshot {
            t_ms,
            dtcs: serde_json::to_value(crate::describe_codes(
                stored.as_ref(),
                pending.as_ref(),
                permanent.as_ref(),
                &lang,
                brand,
            ))
            .ok(),
            freeze: freeze.and_then(|f| serde_json::to_value(f).ok()),
            ..Snapshot::default()
        };
        let attach = attach_fault_snapshot(
            recorder,
            &link.recording_gate,
            expected_revision,
            &id,
            t_ms,
            &mut snap,
        );
        if attach == FaultAttach::Archived {
            let gate = Arc::clone(&link.recording_gate);
            tauri::async_runtime::spawn_blocking(move || {
                let state = app.state::<crate::AppState>();
                let valid = || {
                    gate.lock()
                        .ok()
                        .is_some_and(|g| g.allows_recording(Some(expected_revision)))
                        && state.link_revision.load(Ordering::Acquire) == expected_revision
                };
                if !valid() {
                    return;
                }
                let Ok(archive) = state.history_io.lock() else {
                    return;
                };
                if valid() {
                    match crate::history::append_diagnostics_locked(
                        &state, &archive, &id, snap, true,
                    ) {
                        Ok(true) => {
                            state
                                .postprocess
                                .enqueue(&state.protected_sources, id, None);
                        }
                        Ok(false) => {}
                        Err(err) => {
                            if crate::debug::on() {
                                crate::debug::link(
                                    "failed to attach diagnostics to archived recording",
                                    Some(serde_json::json!({ "id": id, "error": err })),
                                );
                            }
                            eprintln!(
                                "history: failed to attach diagnostics to {id}: {}",
                                err.message
                            );
                        }
                    }
                }
            });
        }
        Flow::Go
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FaultAttach {
    Active,
    Archived,
    Rejected,
}

/// Inserts newly detected fault events while preserving `recorder -> recording_gate`.
pub(super) fn record_detected_faults(
    recorder: &Mutex<Recorder>,
    gate: &Mutex<RecordingGate>,
    expected_revision: u64,
    expected_id: &str,
    detected: Instant,
    faults: &[obd_core::fault_watch::Fault],
) -> Option<(String, u64, crate::RecordingStatus)> {
    let Ok(mut r) = recorder.lock() else {
        return None;
    };
    let Ok(gate) = gate.lock() else {
        return None;
    };
    if !gate.allows_recording(Some(expected_revision))
        || r.active_id() != Some(expected_id)
        || r.active_is_demo()
    {
        return None;
    }
    let recording = faults
        .iter()
        .fold(None, |_, f| r.event_at(detected, f.kind, &f.code));
    let (id, t_ms) = recording?;
    Some((id, t_ms, crate::recording_status(&r)))
}

/// Attaches the follow-up DTC / freeze-frame snapshot while preserving `recorder -> recording_gate`.
pub(super) fn attach_fault_snapshot(
    recorder: &Mutex<Recorder>,
    gate: &Mutex<RecordingGate>,
    expected_revision: u64,
    id: &str,
    t_ms: u64,
    snap: &mut Snapshot,
) -> FaultAttach {
    let Ok(mut r) = recorder.lock() else {
        return FaultAttach::Rejected;
    };
    let Ok(gate) = gate.lock() else {
        return FaultAttach::Rejected;
    };
    let active = r.active_id() == Some(id);
    let real = if active {
        !r.active_is_demo()
    } else {
        r.last_capture
            .as_ref()
            .is_some_and(|(capture, _, _)| capture.id == id && !capture.vehicle.demo)
    };
    if !gate.allows_recording(Some(expected_revision)) || !real {
        return FaultAttach::Rejected;
    }
    let attached = r.attach_at(id, Some(t_ms), snap);
    if active && attached {
        FaultAttach::Active
    } else if attached {
        FaultAttach::Archived
    } else {
        FaultAttach::Rejected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use obd_core::fault_watch::Fault;

    fn start_real(recorder: &Mutex<Recorder>, profile: &str) -> String {
        let mut r = recorder.lock().unwrap();
        let _ = r.stop();
        r.start(
            obd_core::session::Session {
                adapter: "ELM327 (USB)".into(),
                ..Default::default()
            },
            crate::history::HistoryVehicle {
                profile_id: Some(profile.into()),
                profile_name: Some(profile.into()),
                ..Default::default()
            },
        );
        r.active_id().unwrap().to_owned()
    }

    #[test]
    fn m8_fault_insertion_and_snapshot_respect_suspension_revision_and_recording_id() {
        let recorder = Mutex::new(Recorder::default());
        let gate = Mutex::new(RecordingGate {
            revision: 3,
            suspended: false,
        });
        let id_a = start_real(&recorder, "car-a");
        let fault = [Fault {
            kind: "dtc_stored",
            code: "P0300".into(),
        }];

        gate.lock().unwrap().suspended = true;
        assert!(
            record_detected_faults(&recorder, &gate, 3, &id_a, Instant::now(), &fault).is_none()
        );
        assert!(recorder.lock().unwrap().events().is_empty());

        {
            let mut g = gate.lock().unwrap();
            g.revision = 4;
            g.suspended = false;
        }
        assert!(
            record_detected_faults(&recorder, &gate, 3, &id_a, Instant::now(), &fault).is_none()
        );
        let (rec_id, t_ms, _) =
            record_detected_faults(&recorder, &gate, 4, &id_a, Instant::now(), &fault)
                .expect("confirmed revision");
        assert_eq!(rec_id, id_a);
        assert_eq!(recorder.lock().unwrap().events().len(), 1);

        gate.lock().unwrap().suspended = true;
        let mut snap = Snapshot {
            dtcs: Some(serde_json::json!({"stored": ["P0300"]})),
            ..Snapshot::default()
        };
        assert_eq!(
            attach_fault_snapshot(&recorder, &gate, 4, &id_a, t_ms, &mut snap),
            FaultAttach::Rejected
        );

        gate.lock().unwrap().suspended = false;
        recorder.lock().unwrap().stop();
        assert_eq!(
            attach_fault_snapshot(&recorder, &gate, 4, &id_a, t_ms, &mut snap),
            FaultAttach::Archived
        );
        recorder
            .lock()
            .unwrap()
            .last_capture
            .as_mut()
            .unwrap()
            .0
            .vehicle
            .demo = true;
        assert_eq!(
            attach_fault_snapshot(&recorder, &gate, 4, &id_a, t_ms, &mut snap),
            FaultAttach::Rejected
        );
        let id_b = start_real(&recorder, "car-b");
        assert_ne!(id_a, id_b);
        assert!(
            record_detected_faults(&recorder, &gate, 4, &id_a, Instant::now(), &fault).is_none()
        );
        assert!(recorder.lock().unwrap().events().is_empty());
    }
}
