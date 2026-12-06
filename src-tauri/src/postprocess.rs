//! Background post-processing queue (Passo 2) and graceful shutdown
//! coordinator for unified trip sessions.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use obd_core::session::Session;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::{AppState, history};

const SHUTDOWN_WATCHDOG: Duration = Duration::from_secs(30);

struct PendingJob {
    id: String,
    session: Option<Arc<Session>>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct SessionProcessingEvent {
    id: String,
    step: u8,
    total: u8,
    ready: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct CloseProgressEvent {
    step: u8,
    total: u8,
    can_skip: bool,
}

pub(crate) struct PostprocessState {
    queue: Mutex<VecDeque<PendingJob>>,
    cv: Condvar,
    active_id: Mutex<Option<String>>,
    step: AtomicU8,
    shutting_down: AtomicBool,
    force_exit: AtomicBool,
}

impl Default for PostprocessState {
    fn default() -> Self {
        Self {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            active_id: Mutex::new(None),
            step: AtomicU8::new(0),
            shutting_down: AtomicBool::new(false),
            force_exit: AtomicBool::new(false),
        }
    }
}

impl PostprocessState {
    pub fn is_busy(&self) -> bool {
        self.active_id.lock().unwrap().is_some() || !self.queue.lock().unwrap().is_empty()
    }

    pub fn active_id(&self) -> Option<String> {
        self.active_id.lock().unwrap().clone()
    }

    pub fn enqueue(&self, id: String, session: Option<Arc<Session>>) {
        let mut q = self.queue.lock().unwrap();
        if let Some(existing) = q.iter_mut().find(|j| j.id == id) {
            if session.is_some() {
                existing.session = session;
            }
        } else {
            q.push_back(PendingJob { id, session });
        }
        self.cv.notify_all();
    }

    pub fn request_force_exit(&self) {
        self.force_exit.store(true, Ordering::SeqCst);
        self.cv.notify_all();
    }
}

pub(crate) fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::Builder::new()
        .name("postprocess-worker".into())
        .spawn(move || worker_loop(app))
        .expect("spawn postprocess worker");
}

pub(crate) fn enqueue_incomplete(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Ok(items) = history::incomplete_sessions(&state) else {
        return;
    };
    for id in items {
        state.postprocess.enqueue(id, None);
    }
}

fn worker_loop(app: AppHandle) {
    let state = app.state::<AppState>();
    loop {
        let job = {
            let mut q = state.postprocess.queue.lock().unwrap();
            loop {
                if let Some(job) = q.pop_front() {
                    break job;
                }
                q = state.postprocess.cv.wait(q).unwrap();
            }
        };
        *state.postprocess.active_id.lock().unwrap() = Some(job.id.clone());
        let _ = run_job(&app, &state, job);
        *state.postprocess.active_id.lock().unwrap() = None;
        state.postprocess.step.store(0, Ordering::Relaxed);
        state.postprocess.cv.notify_all();
    }
}

fn emit_step(app: &AppHandle, state: &AppState, id: &str, step: u8, ready: bool) {
    state.postprocess.step.store(step, Ordering::Relaxed);
    let _ = app.emit(
        "session-processing",
        SessionProcessingEvent {
            id: id.to_owned(),
            step,
            total: 4,
            ready,
        },
    );
    if state.postprocess.shutting_down.load(Ordering::Relaxed) && !ready {
        let _ = app.emit(
            "close-progress",
            CloseProgressEvent {
                step,
                total: 4,
                can_skip: true,
            },
        );
    }
}

fn run_job(app: &AppHandle, state: &AppState, job: PendingJob) -> crate::CmdResult<()> {
    emit_step(app, state, &job.id, 2, false);
    let privacy = state.privacy();
    let portuguese = state.portuguese();
    let result = history::build_derived_artifacts(
        state,
        &job.id,
        job.session.as_deref(),
        privacy,
        portuguese,
        |step| emit_step(app, state, &job.id, step, false),
    );
    emit_step(app, state, &job.id, 0, true);
    let _ = app.emit("history", ());
    result
}

/// Returns `true` if close should be prevented while finalization runs.
pub(crate) fn handle_close_request(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    let recording = state.recorder.lock().unwrap().is_recording();
    let busy = state.postprocess.is_busy();
    if !recording && !busy {
        let _ = crate::debug::stop(&state);
        return false;
    }
    if state
        .postprocess
        .shutting_down
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        let app = app.clone();
        std::thread::Builder::new()
            .name("shutdown-coordinator".into())
            .spawn(move || shutdown_coordinator(app))
            .expect("spawn shutdown coordinator");
    }
    true
}

fn shutdown_coordinator(app: AppHandle) {
    let state = app.state::<AppState>();
    let _ = app.emit(
        "close-progress",
        CloseProgressEvent {
            step: 1,
            total: 4,
            can_skip: false,
        },
    );
    state.recording_scope.lock().unwrap().clear();
    let _ = state.finish_recording(None);

    // Passo 1 is durably written to disk; allow immediate "Sair agora".
    let step = state.postprocess.step.load(Ordering::Relaxed).max(2);
    let _ = app.emit(
        "close-progress",
        CloseProgressEvent {
            step,
            total: 4,
            can_skip: true,
        },
    );

    let deadline = Instant::now() + SHUTDOWN_WATCHDOG;
    let mut q = state.postprocess.queue.lock().unwrap();
    while !state.postprocess.force_exit.load(Ordering::SeqCst)
        && ( !q.is_empty() || state.postprocess.active_id.lock().unwrap().is_some() )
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
