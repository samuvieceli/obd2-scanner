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
        let lang = state.lang.0.lock().unwrap().clone();
        let (recording, status) = {
            let mut r = recorder.lock().unwrap();
            let mut recording = None;
            for f in &faults {
                recording = r.event_at(detected, f.kind, &f.code);
            }
            (recording, crate::recording_status(&r))
        };
        let Some((id, t_ms)) = recording else {
            return Flow::Go;
        };
        let _ = app.emit("recording-status", status);

        let brand = crate::brand_of(state.identity.lock().unwrap().vin.as_deref());
        let mut ignored_refused = 0;
        let Ok(permanent) = Self::ask(link, rx, ctx, &mut ignored_refused, |elm| {
            elm.read_permanent_dtcs_checked()
        }) else {
            return Flow::Stop;
        };
        if link.generation != generation {
            return Flow::Go;
        }
        let permanent = permanent.flatten();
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
        let active = {
            let mut recorder = recorder.lock().unwrap();
            let active = recorder.active_id() == Some(id.as_str());
            recorder.attach_at(&id, Some(t_ms), &mut snap);
            active
        };
        if !active {
            tauri::async_runtime::spawn_blocking(move || {
                let state = app.state::<crate::AppState>();
                let archive = state.history_io.lock().unwrap();
                if crate::history::append_diagnostics_locked(&state, &archive, &id, snap, true)
                    .unwrap_or(false)
                {
                    state
                        .postprocess
                        .enqueue(&state.protected_sources, id, None);
                }
            });
        }
        Flow::Go
    }
}
