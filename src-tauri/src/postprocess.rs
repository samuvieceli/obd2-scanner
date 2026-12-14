//! Background post-processing queue (Passo 2) and graceful shutdown
//! coordinator for unified trip sessions.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use obd_core::session::Session;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::{AppState, CmdError, CmdResult, history};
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

impl PostprocessState {
    pub fn is_busy(&self) -> bool {
        let queue = self.queue.lock().unwrap();
        !queue.is_empty() || self.active_id.lock().unwrap().is_some()
    }

    pub fn enqueue(
        &self,
        pins: &Arc<history::ProtectedSources>,
        id: String,
        session: Option<Arc<Session>>,
    ) {
        let pin = pins.hold_owned(&id);
        let mut q = self.queue.lock().unwrap();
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
        let mut q = self.queue.lock().unwrap();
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
        self.failures
            .lock()
            .unwrap()
            .insert(id.to_owned(), (revision, failure));
    }

    pub fn clear_failure(&self, id: &str) {
        self.failures.lock().unwrap().remove(id);
    }

    pub fn show_failure(&self, entry: &mut history::HistoryEntry) {
        if let Some(&(revision, failure)) = self.failures.lock().unwrap().get(&entry.id)
            && entry.revision == revision
        {
            entry.derived_ready = false;
            entry.derived_failure = Some(failure);
        }
    }
}

pub(crate) fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::Builder::new()
        .name("postprocess-worker".into())
        .spawn(move || worker_loop(app))
        .expect("spawn postprocess worker");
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
            let mut q = state.postprocess.queue.lock().unwrap();
            loop {
                if let Some(job) = q.pop_front() {
                    *state.postprocess.active_id.lock().unwrap() = Some(job.id.clone());
                    break job;
                }
                q = state.postprocess.cv.wait(q).unwrap();
            }
        };
        run_job(&app, &state, job);
        *state.postprocess.active_id.lock().unwrap() = None;
        state.postprocess.step.store(0, Ordering::Relaxed);
        state.postprocess.cv.notify_all();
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
    let recorder = state.recorder.lock().unwrap();
    if state.postprocess.is_closing() {
        return;
    }
    if !recorder.is_recording() && recorder.pending_save.is_none() && !state.postprocess.is_busy() {
        state
            .postprocess
            .close_state
            .store(EXITING, Ordering::SeqCst);
        drop(recorder);
        std::thread::spawn(move || {
            let state = app.state::<AppState>();
            state.close_connection(&app);
            let _ = crate::debug::stop(&state);
            app.exit(0);
        });
        return;
    }
    state
        .postprocess
        .close_state
        .store(SAVING, Ordering::SeqCst);
    drop(recorder);
    start_shutdown(app);
}

fn start_shutdown(app: AppHandle) {
    std::thread::Builder::new()
        .name("shutdown-coordinator".into())
        .spawn(move || shutdown_coordinator(app))
        .expect("spawn shutdown coordinator");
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
    let (expected, next) = match action {
        CloseAction::Exit => (RAW_SAVED, EXITING),
        CloseAction::Retry => (SAVE_FAILED, SAVING),
        CloseAction::KeepOpen => (SAVE_FAILED, OPEN),
        CloseAction::Discard => (SAVE_FAILED, EXITING),
    };
    state
        .postprocess
        .close_state
        .compare_exchange(expected, next, Ordering::SeqCst, Ordering::SeqCst)
        .map_err(|_| CmdError::other("history_io", "the close action is no longer available"))?;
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
                state.recorder.lock().unwrap().pending_save = None;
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
    state.recording_scope.lock().unwrap().clear();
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
    let mut q = state.postprocess.queue.lock().unwrap();
    while !state.postprocess.force_exit.load(Ordering::SeqCst)
        && (!q.is_empty() || state.postprocess.active_id.lock().unwrap().is_some())
    {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        let wait = remaining.min(Duration::from_millis(250));
        (q, _) = state.postprocess.cv.wait_timeout(q, wait).unwrap();
    }
    drop(q);

    let _ = crate::debug::stop(&state);
    app.exit(0);
}
