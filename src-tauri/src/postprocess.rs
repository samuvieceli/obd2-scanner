//! Background post-processing queue (Passo 2) and graceful shutdown
//! coordinator for unified trip sessions.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use obd_core::session::Session;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::{AppState, CmdError, CmdResult, history, lock_for_teardown, lock_or_err};
use history::DerivedFailure;

const SHUTDOWN_WATCHDOG: Duration = Duration::from_secs(30);
const OPEN: u8 = 0;
const SAVING: u8 = 1;
const SAVE_FAILED: u8 = 2;
const RAW_SAVED: u8 = 3;
const EXITING: u8 = 4;

struct PendingJob {
    id: String,
    session: Option<Arc<Session>>,
    _pin: history::OwnedSourceGuard,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct SessionProcessingEvent {
    id: String,
    step: u8,
    total: u8,
    ready: bool,
    failed: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct CloseProgressEvent {
    step: u8,
    total: u8,
    can_skip: bool,
    error: Option<CmdError>,
}

pub(crate) struct PostprocessState {
    queue: Mutex<VecDeque<PendingJob>>,
    cv: Condvar,
    active_id: Mutex<Option<String>>,
    failures: Mutex<HashMap<String, (u64, DerivedFailure)>>,
    step: AtomicU8,
    close_state: AtomicU8,
    force_exit: AtomicBool,
}

impl Default for PostprocessState {
    fn default() -> Self {
        Self {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            active_id: Mutex::new(None),
            failures: Mutex::new(HashMap::new()),
            step: AtomicU8::new(0),
            close_state: AtomicU8::new(OPEN),
            force_exit: AtomicBool::new(false),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseDecision {
    AlreadyClosing,
    FastExit,
    StartShutdown,
}

impl PostprocessState {
    pub(crate) fn try_begin_close(&self, needs_save: bool) -> CloseDecision {
        let target = if needs_save { SAVING } else { EXITING };
        if self
            .close_state
            .compare_exchange(OPEN, target, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return CloseDecision::AlreadyClosing;
        }
        if needs_save {
            CloseDecision::StartShutdown
        } else {
            CloseDecision::FastExit
        }
    }

    pub(crate) fn try_resolve_close(&self, action: &CloseAction) -> CmdResult<()> {
        let (expected, next) = match action {
            CloseAction::Exit => (RAW_SAVED, EXITING),
            CloseAction::Retry => (SAVE_FAILED, SAVING),
            CloseAction::KeepOpen => (SAVE_FAILED, OPEN),
            CloseAction::Discard => (SAVE_FAILED, EXITING),
        };
        self.close_state
            .compare_exchange(expected, next, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| {
                CmdError::other("history_io", "the close action is no longer available")
            })?;
        Ok(())
    }

    pub(crate) fn mark_exiting(&self) {
        self.close_state.store(EXITING, Ordering::SeqCst);
    }

    pub fn is_busy(&self) -> bool {
        let Ok(queue) = self.queue.lock() else {
            return true;
        };
        !queue.is_empty() || self.active_id.lock().ok().is_none_or(|id| id.is_some())
    }

    pub fn enqueue(
        &self,
        pins: &Arc<history::ProtectedSources>,
        id: String,
        session: Option<Arc<Session>>,
    ) {
        let pin = pins.hold_owned(&id);
        let Ok(mut q) = self.queue.lock() else {
            return;
        };
        if let Some(existing) = q.iter_mut().find(|j| j.id == id) {
            if session.is_some() {
                existing.session = session;
            }
        } else {
            q.push_back(PendingJob {
                id,
                session,
                _pin: pin,
            });
        }
        self.cv.notify_all();
    }

    #[cfg(test)]
    pub(crate) fn pop_for_test(&self) -> Option<(String, history::OwnedSourceGuard)> {
        let Ok(mut q) = self.queue.lock() else {
            return None;
        };
        let job = q.pop_front()?;
        *self.active_id.lock().unwrap() = Some(job.id.clone());
        Some((job.id, job._pin))
    }

    #[cfg(test)]
    pub(crate) fn finish_for_test(&self) {
        *self.active_id.lock().unwrap() = None;
        self.cv.notify_all();
    }

    pub fn is_closing(&self) -> bool {
        self.close_state.load(Ordering::SeqCst) != OPEN
    }

    pub fn remember_failure(&self, id: &str, revision: u64, failure: DerivedFailure) {
        if let Ok(mut failures) = self.failures.lock() {
            failures.insert(id.to_owned(), (revision, failure));
        }
    }

    pub fn clear_failure(&self, id: &str) {
        if let Ok(mut failures) = self.failures.lock() {
            failures.remove(id);
        }
    }

    pub fn show_failure(&self, entry: &mut history::HistoryEntry) {
        if let Ok(failures) = self.failures.lock()
            && let Some(&(revision, failure)) = failures.get(&entry.id)
            && entry.revision == revision
        {
            entry.derived_ready = false;
            entry.derived_failure = Some(failure);
        }
    }
}

pub(crate) fn start(app: &AppHandle) -> std::io::Result<()> {
    let app = app.clone();
    std::thread::Builder::new()
        .name("postprocess-worker".into())
        .spawn(move || worker_loop(app))
        .map(|_| ())
}

struct ActiveJobGuard<'a>(&'a PostprocessState);

impl Drop for ActiveJobGuard<'_> {
    fn drop(&mut self) {
        // Hold queue while clearing active_id so waiters cannot miss the wakeup.
        let _queue = self.0.queue.lock().unwrap_or_else(|e| e.into_inner());
        *self.0.active_id.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.0.step.store(0, Ordering::Relaxed);
        self.0.cv.notify_all();
    }
}

fn worker_loop(app: AppHandle) {
    let state = app.state::<AppState>();
    if let Ok(items) = history::incomplete_sessions(&state) {
        for id in items {
            state
                .postprocess
                .enqueue(&state.protected_sources, id, None);
        }
    }
    loop {
        let job = {
            let Ok(mut q) = state.postprocess.queue.lock() else {
                return;
            };
            loop {
                if let Some(job) = q.pop_front() {
                    let Ok(mut active) = state.postprocess.active_id.lock() else {
                        return;
                    };
                    *active = Some(job.id.clone());
                    break job;
                }
                q = match state.postprocess.cv.wait(q) {
                    Ok(guard) => guard,
                    Err(_) => return,
                };
            }
        };
        let _active_guard = ActiveJobGuard(&state.postprocess);
        run_job(&app, &state, job);
    }
}

fn close_progress(app: &AppHandle, step: u8, can_skip: bool, error: Option<CmdError>) {
    let _ = app.emit(
        "close-progress",
        CloseProgressEvent {
            step,
            total: 4,
            can_skip,
            error,
        },
    );
}

fn emit_step(app: &AppHandle, state: &AppState, step: u8) {
    state.postprocess.step.store(step, Ordering::Relaxed);
    if state.postprocess.close_state.load(Ordering::SeqCst) == RAW_SAVED {
        close_progress(app, step, true, None);
    }
}

fn run_job(app: &AppHandle, state: &AppState, job: PendingJob) {
    emit_step(app, state, 2);
    let privacy = state.privacy();
    let portuguese = state.portuguese();
    let result = history::build_derived_artifacts(
        state,
        &job.id,
        job.session.as_deref(),
        privacy,
        portuguese,
        |step| emit_step(app, state, step),
    );
    let _ = app.emit(
        "session-processing",
        SessionProcessingEvent {
            id: job.id.clone(),
            step: 0,
            total: 4,
            ready: matches!(result, Ok(true)),
            failed: result.is_err(),
        },
    );
    if matches!(result, Ok(false)) {
        state
            .postprocess
            .enqueue(&state.protected_sources, job.id.clone(), None);
    }
}

/// Called once the window has paused and drained its debug events.
#[tauri::command]
pub(crate) fn request_close(app: AppHandle) {
    let state = app.state::<AppState>();
    match state.begin_close_transition() {
        CloseDecision::AlreadyClosing => {}
        CloseDecision::FastExit => {
            std::thread::spawn(move || {
                let state = app.state::<AppState>();
                state.close_connection(&app);
                let _ = crate::debug::stop(&state);
                app.exit(0);
            });
        }
        CloseDecision::StartShutdown => start_shutdown(app),
    }
}

fn start_shutdown(app: AppHandle) {
    let handle = app.clone();
    if let Err(error) = std::thread::Builder::new()
        .name("shutdown-coordinator".into())
        .spawn(move || shutdown_coordinator(app))
    {
        handle
            .state::<AppState>()
            .postprocess
            .close_state
            .store(SAVE_FAILED, Ordering::SeqCst);
        close_progress(&handle, 1, false, Some(CmdError::other("file", error)));
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum CloseAction {
    Exit,
    Retry,
    KeepOpen,
    Discard,
}

#[tauri::command]
pub(crate) fn resolve_close(app: AppHandle, action: CloseAction) -> CmdResult<()> {
    let state = app.state::<AppState>();
    {
        let current = lock_or_err(&state.connection_attempt, "connection_attempt")?;
        state.postprocess.try_resolve_close(&action)?;
        if !matches!(action, CloseAction::KeepOpen) {
            current.store(true, Ordering::Release);
        }
    }
    match action {
        CloseAction::Exit => {
            state.postprocess.force_exit.store(true, Ordering::SeqCst);
            state.postprocess.cv.notify_all();
        }
        CloseAction::Retry => start_shutdown(app.clone()),
        CloseAction::KeepOpen => (),
        CloseAction::Discard => {
            std::thread::spawn(move || {
                let state = app.state::<AppState>();
                let discarded = state.recorder.lock().ok().and_then(|mut recorder| {
                    recorder.pending_save.take()?;
                    Some(recorder.last_capture.as_ref()?.0.id.clone())
                });
                if let Some(id) = discarded {
                    let _ = crate::history::discard_incomplete(&state, &id);
                }
                state.close_connection(&app);
                let _ = crate::debug::stop(&state);
                app.exit(0);
            });
        }
    }
    Ok(())
}

fn shutdown_coordinator(app: AppHandle) {
    let state = app.state::<AppState>();
    close_progress(&app, 1, false, None);
    lock_for_teardown(&state.recording_scope).clear();
    if let Some((status, archived_id)) = state.finish_recording_outcome(None) {
        let _ = app.emit("recording-status", &status);
        if let Some(error) = status.history_error {
            state
                .postprocess
                .close_state
                .store(SAVE_FAILED, Ordering::SeqCst);
            close_progress(&app, 1, false, Some(error));
            return;
        }
        if let Some(id) = archived_id {
            state.enqueue_recording(id);
        }
    }
    // Stop live polling and release COM/BLE adapter before waiting on post-processing.
    state.close_connection(&app);

    state
        .postprocess
        .close_state
        .store(RAW_SAVED, Ordering::SeqCst);
    let step = state.postprocess.step.load(Ordering::Relaxed).max(2);
    close_progress(&app, step, true, None);

    let deadline = Instant::now() + SHUTDOWN_WATCHDOG;
    let mut q = lock_for_teardown(&state.postprocess.queue);
    while !state.postprocess.force_exit.load(Ordering::SeqCst)
        && (!q.is_empty() || lock_for_teardown(&state.postprocess.active_id).is_some())
    {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        let wait = remaining.min(Duration::from_millis(250));
        (q, _) = state
            .postprocess
            .cv
            .wait_timeout(q, wait)
            .unwrap_or_else(|e| e.into_inner());
    }
    drop(q);

    let _ = crate::debug::stop(&state);
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn f7_close_cancels_pending_open_before_and_after_discovery_and_blocks_late_publish() {
        for stop_after_discovery in [false, true] {
            let state = Arc::new(AppState::default());
            let open_cancelled = state.begin_connection_change_if_open().unwrap();
            let entered_io = Arc::new(Barrier::new(2));
            let release_open = Arc::new(Barrier::new(2));

            let s = Arc::clone(&state);
            let c = Arc::clone(&open_cancelled);
            let b_in = Arc::clone(&entered_io);
            let b_out = Arc::clone(&release_open);
            let opener = std::thread::spawn(move || {
                let _io = s.connection_io.lock().unwrap();
                b_in.wait();
                // Simulate waiting on port/BLE open (before discovery) or find_vehicle (after discovery).
                b_out.wait();
                if !stop_after_discovery && crate::check_connection_attempt(&c).is_err() {
                    return Err("cancelled_before_discovery");
                }
                // Even if discovery finished and tried to publish late, publish_connection MUST refuse.
                s.publish_connection(
                    &c,
                    obd_core::elm327::AdapterInfo {
                        transport: "Serial COM3".into(),
                        ..Default::default()
                    },
                    || Ok(crate::Worker::test_stub(99, 1)),
                )
                .map_err(|_| "blocked_at_publish")
            });

            entered_io.wait();
            // Window close transition must return immediately without waiting on connection_io.
            let t0 = Instant::now();
            assert_eq!(state.begin_close_transition(), CloseDecision::FastExit);
            assert!(t0.elapsed() < Duration::from_millis(50));
            assert!(open_cancelled.load(Ordering::Acquire));
            assert!(state.begin_connection_change_if_open().is_err());

            release_open.wait();
            assert!(opener.join().unwrap().is_err());
            assert!(
                state.worker.lock().unwrap().is_none(),
                "no late worker may appear after close"
            );
        }

        // RunEvent::Exit cleanup also blocks any late publication.
        let state = AppState::default();
        let open_cancelled = state.begin_connection_change_if_open().unwrap();
        state.begin_exit_cleanup();
        assert!(open_cancelled.load(Ordering::Acquire));
        assert!(
            state
                .publish_connection(
                    &open_cancelled,
                    obd_core::elm327::AdapterInfo::default(),
                    || Ok(crate::Worker::test_stub(100, 1)),
                )
                .is_err()
        );
        assert!(state.worker.lock().unwrap().is_none());
    }

    #[test]
    fn failed_worker_spawn_does_not_publish_an_adapter() {
        let state = AppState::default();
        let attempt = state.begin_connection_change_if_open().unwrap();
        assert!(
            state
                .publish_connection(&attempt, Default::default(), || Err(std::io::Error::other(
                    "no thread"
                )))
                .is_err()
        );
        assert!(state.worker.lock().unwrap().is_none());
        assert!(state.adapter.lock().unwrap().is_none());
    }

    #[test]
    fn f7_save_failure_actions_keep_open_retry_discard_and_exit() {
        let state = AppState::default();
        let open_cancelled = state.begin_connection_change_if_open().unwrap();
        let worker = crate::Worker::test_stub(42, 1);
        let worker_cancelled = worker.cancelled();
        state
            .publish_connection(
                &open_cancelled,
                obd_core::elm327::AdapterInfo {
                    transport: "Serial COM3".into(),
                    ..Default::default()
                },
                || Ok(worker),
            )
            .unwrap();
        state.recorder.lock().unwrap().start(
            Session {
                adapter: "ELM327 (USB)".into(),
                ..Default::default()
            },
            history::HistoryVehicle {
                profile_id: Some("car-f7".into()),
                ..Default::default()
            },
        );

        // 1. Close while recording -> SAVING. Active worker stays alive; new opens are blocked.
        assert_eq!(state.begin_close_transition(), CloseDecision::StartShutdown);
        assert_eq!(
            state.begin_close_transition(),
            CloseDecision::AlreadyClosing
        );
        assert!(!worker_cancelled.load(Ordering::Acquire));
        assert!(state.begin_connection_change_if_open().is_err());

        // 2. Save fails -> KeepOpen restores OPEN, preserves active worker, and allows new connections.
        state
            .postprocess
            .close_state
            .store(SAVE_FAILED, Ordering::SeqCst);
        state
            .postprocess
            .try_resolve_close(&CloseAction::KeepOpen)
            .unwrap();
        assert!(!state.postprocess.is_closing());
        assert!(!worker_cancelled.load(Ordering::Acquire));
        let reopened = state.begin_connection_change_if_open().unwrap();
        assert!(!reopened.load(Ordering::Acquire));

        // 3. Close again -> SAVE_FAILED -> Retry -> RAW_SAVED -> Exit.
        assert_eq!(state.begin_close_transition(), CloseDecision::StartShutdown);
        assert!(reopened.load(Ordering::Acquire));
        state
            .postprocess
            .close_state
            .store(SAVE_FAILED, Ordering::SeqCst);
        state
            .postprocess
            .try_resolve_close(&CloseAction::Retry)
            .unwrap();
        assert_eq!(state.postprocess.close_state.load(Ordering::SeqCst), SAVING);
        state
            .postprocess
            .close_state
            .store(RAW_SAVED, Ordering::SeqCst);
        state
            .postprocess
            .try_resolve_close(&CloseAction::Exit)
            .unwrap();
        assert_eq!(
            state.postprocess.close_state.load(Ordering::SeqCst),
            EXITING
        );
        assert!(state.begin_connection_change_if_open().is_err());

        // 4. Discard from SAVE_FAILED transitions directly to EXITING and blocks new opens.
        state
            .postprocess
            .close_state
            .store(SAVE_FAILED, Ordering::SeqCst);
        state
            .postprocess
            .try_resolve_close(&CloseAction::Discard)
            .unwrap();
        assert_eq!(
            state.postprocess.close_state.load(Ordering::SeqCst),
            EXITING
        );
        assert!(state.begin_connection_change_if_open().is_err());
        let _ = state.recorder.lock().unwrap().stop();
    }

    #[test]
    fn m11_m12_active_job_guard_clears_on_unwind_and_restart_recovers_incomplete_session() {
        let state = AppState::default();
        let dir = std::env::temp_dir().join(format!("obd-m11-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = state.history_dir.set(dir.clone());

        // ActiveJobGuard clears active_id/step and wakes waiters on early return or unwind.
        *state.postprocess.active_id.lock().unwrap() = Some("job-1".into());
        state.postprocess.step.store(3, Ordering::Relaxed);
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = ActiveJobGuard(&state.postprocess);
            panic!("simulated job failure");
        }));
        assert!(unwound.is_err());
        assert!(!state.postprocess.is_busy());
        assert_eq!(state.postprocess.step.load(Ordering::Relaxed), 0);

        // Simulated restart with raw session archived (Passo 1) but derived artifacts interrupted:
        let vehicle = history::HistoryVehicle {
            profile_id: Some("car-m12".into()),
            profile_name: Some("Carro M12".into()),
            ..Default::default()
        };
        let mut session = Session {
            adapter: "ELM327 (USB)".into(),
            ..Default::default()
        };
        session.frames.push(obd_core::session::Frame {
            t_ms: 0,
            values: [("rpm", 900.0)].into(),
            ..Default::default()
        });
        let capture = history::Capture {
            id: uuid::Uuid::new_v4().to_string(),
            vehicle,
            started_at_unix_ms: 1_764_000_000_000,
        };
        {
            let archive = state.history_io.lock().unwrap();
            history::archive_session_raw_locked(
                &state,
                &archive,
                &capture,
                1_764_000_010_000,
                10_000,
                &session,
                None,
            )
            .unwrap();
        }
        // Fresh restart discovers the raw incomplete session without depending on catch_unwind.
        let incomplete = history::incomplete_sessions(&state).unwrap();
        assert_eq!(incomplete, vec![capture.id]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
