//! Commands for the recording: start, marks, diagnostics, stop, report and privacy.

use crate::*;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecordingStatus {
    pub(crate) recording: bool,
    pub(crate) frames: usize,
    /// Events marked in the recording in progress.
    pub(crate) marks: usize,
    pub(crate) last_frames: usize,
    pub(crate) last_duration_s: f64,
    /// Identifies the recording in progress (or the last one) when saving
    /// diagnostic reads with it.
    pub(crate) started_at_unix_ms: Option<u64>,
    pub(crate) active_id: Option<String>,
    pub(crate) last_id: Option<String>,
    pub(crate) last_history_vehicle: Option<history::HistoryVehicle>,
    pub(crate) last_started_at_unix_ms: Option<u64>,
    pub(crate) last_ended_at_unix_ms: Option<u64>,
    pub(crate) last_capture_duration_ms: Option<u64>,
    pub(crate) history_error: Option<CmdError>,
    /// Faults and alerts noticed during the recording in progress (or the
    /// last one): shown when it stops.
    pub(crate) events: Vec<obd_core::session::Event>,
    /// The recording reached the size a file can be reopened with and adds
    /// no more readings: stop and export.
    pub(crate) full: bool,
}

pub(crate) fn recording_status(r: &Recorder) -> RecordingStatus {
    RecordingStatus {
        recording: r.is_recording(),
        frames: r.frame_count(),
        marks: r.mark_count(),
        last_frames: r.last.as_ref().map(|s| s.frames.len()).unwrap_or(0),
        last_duration_s: r.last.as_ref().map(|s| s.duration_s()).unwrap_or(0.0),
        started_at_unix_ms: r.started_at(),
        active_id: r.active_id().map(str::to_owned),
        last_id: r
            .last_capture
            .as_ref()
            .map(|(capture, _, _)| capture.id.clone()),
        last_history_vehicle: r
            .last_capture
            .as_ref()
            .map(|(capture, _, _)| capture.vehicle.clone()),
        last_started_at_unix_ms: r
            .last_capture
            .as_ref()
            .map(|(capture, _, _)| capture.started_at_unix_ms),
        last_ended_at_unix_ms: r.last_capture.as_ref().map(|(_, end, _)| *end),
        last_capture_duration_ms: r.last_capture.as_ref().map(|(_, _, duration)| *duration),
        history_error: r
            .pending_save
            .as_ref()
            .and_then(|pending| pending.error.clone()),
        events: r
            .events()
            .iter()
            .filter(|event| event.performance.is_none())
            .cloned()
            .collect(),
        full: r.is_full(),
    }
}

/// A new recording of the connected adapter and car (no frames yet).
pub(crate) fn session_template(state: &AppState) -> Session {
    let adapter = state.adapter.lock().unwrap().clone().unwrap_or_default();
    Session {
        format_version: obd_core::session::FORMAT_VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        adapter: format!("{} ({})", adapter.version, adapter.transport),
        protocol: adapter.protocol,
        vehicle: state.identity.lock().unwrap().clone(),
        pids: pid::catalog(),
        ..Default::default()
    }
}

// The recording commands are async so they never run on the window's own
// thread: the recorder may be busy saving to disk (slow drive, antivirus).
#[tauri::command]
pub(crate) async fn start_recording(
    app: AppHandle,
    state: State<'_, AppState>,
    connection_id: u64,
    vehicle: Option<history::HistoryVehicle>,
    fuel_snapshot: Option<obd_core::session::FuelSnapshot>,
    lang: Option<String>,
) -> CmdResult<RecordingStatus> {
    if let Some(lang) = lang.filter(|l| !l.trim().is_empty()) {
        *state.lang.0.lock().unwrap() = lang;
    }
    let attempt = state.connection_attempt.lock().unwrap().clone();
    blocking(move || {
        let state = app.state::<AppState>();
        let _io = state.connection_io.lock().unwrap();
        check_connection_attempt(&attempt)?;
        let pending_id = {
            let recorder = state.recorder.lock().unwrap();
            recorder
                .pending_save
                .as_ref()
                .and(recorder.last_capture.as_ref())
                .map(|(capture, _, _)| capture.id.clone())
        };
        if let Some(id) = pending_id
            && let Some(status) = state.finish_recording(Some(&id))
        {
            if let Some(error) = status.history_error {
                return Err(error);
            }
            state.enqueue_recording(id);
            let _ = app.emit("history", ());
        }
        let suspended = {
            let worker = state.worker.lock().unwrap();
            worker
                .as_ref()
                .filter(|worker| worker.connection_id == connection_id)
                .ok_or(ObdError::NotConnected)?
                .recording_suspended()
        };
        let mut vehicle = vehicle.unwrap_or_default().normalized();
        vehicle.demo |= suspended || vehicle.identified_profile_id().is_none();
        let mut template = session_template(&state);
        if history::is_demo_session(&template) {
            return Err(CmdError::other(
                "demo_artifact",
                "recording unavailable in demo mode",
            ));
        }
        template.fuel_snapshot = fuel_snapshot;
        start_recording_locked(&state, template, vehicle, attempt)
    })
    .await
}

fn start_recording_locked(
    state: &AppState,
    template: Session,
    vehicle: history::HistoryVehicle,
    attempt: Arc<AtomicBool>,
) -> CmdResult<RecordingStatus> {
    let mut r = state.recorder.lock().unwrap();
    if state.postprocess.is_closing() || r.pending_save.is_some() {
        return Err(CmdError::other("history_io", "recording is being saved"));
    }
    let started = r.start(template, vehicle);
    if let Some(id) = r.active_id().map(str::to_owned) {
        if started
            && !r.active_is_demo()
            && let Some(started_ms) = r.started_at()
        {
            debug::begin_recording(&id, started_ms);
        }
        let mut scopes = state.recording_scope.lock().unwrap();
        if !scopes.iter().any(|(known, _)| *known == id) {
            scopes.retain(|(_, attempt)| !attempt.load(Ordering::Relaxed));
            if scopes.len() >= 32 {
                scopes.pop_front();
            }
            scopes.push_back((id.to_owned(), attempt));
        }
    }
    Ok(recording_status(&r))
}

/// Pauses recording when the active link's vehicle is temporarily uncertain.
#[tauri::command]
pub(crate) async fn set_recording_suspended(
    app: AppHandle,
    connection_id: u64,
    link_revision: u64,
    suspended: bool,
) -> CmdResult<()> {
    blocking(move || {
        let state = app.state::<AppState>();
        {
            let worker = state.worker.lock().unwrap();
            let worker = worker
                .as_ref()
                .filter(|worker| worker.connection_id == connection_id)
                .ok_or(ObdError::NotConnected)?;
            if state.link_revision.load(Ordering::Relaxed) != link_revision {
                return Err(ObdError::NotConnected.into());
            }
            if !worker.set_recording_suspended(suspended, link_revision) {
                return Err(ObdError::NotConnected.into());
            }
        }
        if suspended {
            debug::suspend_vehicle_capture_scoped(&state, Some(link_revision));
        }
        Ok(())
    })
    .await
}

/// Records an alert threshold event into the active recording (ignoring Demo).
#[tauri::command]
pub(crate) fn record_alert_event(state: State<'_, AppState>, key: String) -> bool {
    if state.is_demo() || state.worker.lock().unwrap().is_none() {
        return false;
    }
    state.recorder.lock().unwrap().event("alert", &key)
}

/// Marks this moment of the recording (the driver felt a problem).
#[tauri::command]
pub(crate) async fn add_mark(state: State<'_, AppState>) -> CmdResult<RecordingStatus> {
    if state
        .worker
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(Worker::recording_suspended)
    {
        return Err(ObdError::NotConnected.into());
    }
    let mut r = state.recorder.lock().unwrap();
    r.mark()
        .ok_or_else(|| CmdError::other("not_recording", "no recording in progress"))?;
    Ok(recording_status(&r))
}

#[tauri::command]
pub(crate) async fn stop_recording(
    app: AppHandle,
    recording_id: Option<String>,
) -> CmdResult<RecordingStatus> {
    blocking(move || {
        let state = app.state::<AppState>();
        Ok(state
            .finish_recording(recording_id.as_deref())
            .unwrap_or_else(|| recording_status(&state.recorder.lock().unwrap())))
    })
    .await
}

/// Saves diagnostic reads (vehicle, codes, readiness, Mode 06) with the
/// recording identified by `id`. False when it no longer exists.
#[tauri::command]
pub(crate) async fn add_recording_diagnostics(
    app: AppHandle,
    id: String,
    link_revision: u64,
    mut snapshot: obd_core::session::Snapshot,
) -> CmdResult<bool> {
    blocking(move || {
        let state = app.state::<AppState>();
        if state.link_revision.load(Ordering::Relaxed) != link_revision
            || state
                .worker
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(Worker::recording_suspended)
            || !state
                .recording_scope
                .lock()
                .unwrap()
                .iter()
                .any(|(known, attempt)| *known == id && !attempt.load(Ordering::Relaxed))
        {
            return Ok(false);
        }
        let archive = state.history_io.lock().unwrap();
        let (attached, is_active, demo) = {
            let mut r = state.recorder.lock().unwrap();
            let is_active = r.active_id() == Some(id.as_str());
            let attached = r.attach(&id, &mut snapshot);
            let demo = r.last.as_ref().is_some_and(|s| s.is_demo())
                || r.last_capture
                    .as_ref()
                    .is_some_and(|(capture, _, _)| capture.id == id && capture.vehicle.demo);
            (attached, is_active, demo)
        };
        if is_active || (attached && demo) {
            return Ok(attached);
        }
        let archived =
            history::append_diagnostics_locked(&state, &archive, &id, snapshot, attached)?;
        drop(archive);
        Ok(archived || attached)
    })
    .await
}

#[tauri::command]
pub(crate) async fn finish_recording_diagnostics(
    app: AppHandle,
    recording_id: String,
) -> CmdResult<()> {
    blocking(move || {
        app.state::<AppState>().enqueue_recording(recording_id);
        Ok(())
    })
    .await
}

/// Summary for the diagnostic report: of the recording saved at `path`, or
/// of the last recording when `path` is empty.
#[tauri::command]
pub(crate) async fn recording_report(
    app: AppHandle,
    state: State<'_, AppState>,
    path: Option<String>,
    recording_id: Option<String>,
) -> CmdResult<obd_core::report::RecordingReport> {
    let path = path
        .as_deref()
        .map(|p| files::read_grant(&state, p))
        .transpose()?;
    blocking(move || {
        let state = app.state::<AppState>();
        let session = if let Some(path) = path {
            Arc::new(read_session(&path)?)
        } else {
            last_recording(&state, recording_id.as_deref()).or_else(|error| match recording_id {
                Some(id) => history::load_recording(&state, &format!("session:{id}")).map(Arc::new),
                None => Err(error),
            })?
        };
        if state.is_demo() || history::is_demo_session(&session) {
            return Err(CmdError::other(
                "demo_artifact",
                "reports unavailable in demo mode",
            ));
        }
        Ok(obd_core::report::RecordingReport::from_session(&session))
    })
    .await
}

/// The last recording (shared, not copied).
pub(crate) fn last_recording(state: &AppState, expected: Option<&str>) -> CmdResult<Arc<Session>> {
    let recorder = state.recorder.lock().unwrap();
    if expected.is_some_and(|id| {
        recorder
            .last_capture
            .as_ref()
            .is_none_or(|(capture, _, _)| capture.id != id)
    }) {
        return Err(CmdError::other("no_recording", "recording changed"));
    }
    recorder
        .last
        .clone()
        .ok_or_else(|| CmdError::other("no_recording", "nothing recorded yet"))
}

#[tauri::command]
pub(crate) async fn get_recording_status(state: State<'_, AppState>) -> CmdResult<RecordingStatus> {
    Ok(recording_status(&state.recorder.lock().unwrap()))
}

#[tauri::command]
pub(crate) fn get_privacy(state: State<'_, AppState>) -> obd_ai::Privacy {
    state.privacy()
}

#[tauri::command]
pub(crate) async fn set_privacy(
    app: AppHandle,
    state: State<'_, AppState>,
    privacy: obd_ai::Privacy,
) -> CmdResult<()> {
    let dir = state.data_dir.lock().unwrap().clone();
    blocking(move || {
        let state = app.state::<AppState>();
        if let Some(dir) = dir {
            let mut cfg = AppConfig::load(&dir);
            cfg.privacy = privacy;
            cfg.save(&dir).map_err(|e| CmdError::other("file", e))?;
        }
        *state.privacy.lock().unwrap() = privacy;
        debug::privacy_changed(privacy);
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_recording_start_keeps_id_clock_and_debug_events() {
        let state = AppState::default();
        debug::set_demo_capture(false);
        let vehicle = history::HistoryVehicle {
            profile_id: Some("car-m7".into()),
            profile_name: Some("Carro M7".into()),
            ..Default::default()
        };
        let t1 = Session {
            adapter: "ELM327 (USB)".into(),
            ..Default::default()
        };
        let attempt = Arc::new(AtomicBool::new(false));
        let status1 =
            start_recording_locked(&state, t1.clone(), vehicle.clone(), Arc::clone(&attempt))
                .unwrap();
        let id1 = status1.active_id.clone().unwrap();
        let started1 = status1.started_at_unix_ms.unwrap();
        debug::link("m7-first-event", None);

        // Repeat start_recording_locked AND direct begin_recording on the same ID.
        let status_repeat =
            start_recording_locked(&state, t1.clone(), vehicle.clone(), Arc::clone(&attempt))
                .unwrap();
        assert_eq!(status_repeat.active_id.as_deref(), Some(id1.as_str()));
        assert_eq!(status_repeat.started_at_unix_ms, Some(started1));
        debug::begin_recording(&id1, started1 + 5_000);
        debug::link("m7-second-event", None);

        let col1 = debug::finish_recording(&id1).expect("collector must exist");
        let _ = state.recorder.lock().unwrap().stop();
        let mut buf1 = Vec::new();
        col1.write_jsonl(&mut buf1).unwrap();
        let jsonl1 = String::from_utf8(buf1).unwrap();
        assert!(jsonl1.contains("m7-first-event"));
        assert!(jsonl1.contains("m7-second-event"));
        assert!(jsonl1.contains(&format!("\"started_at_unix_ms\":{started1}")));

        // Next recording must get a new ID and an independent collector.
        let status2 = start_recording_locked(&state, t1, vehicle, attempt).unwrap();
        let id2 = status2.active_id.unwrap();
        assert_ne!(id2, id1);
        debug::link("m7-next-session-event", None);
        let col2 = debug::finish_recording(&id2).expect("next collector must exist");
        let _ = state.recorder.lock().unwrap().stop();
        let mut buf2 = Vec::new();
        col2.write_jsonl(&mut buf2).unwrap();
        let jsonl2 = String::from_utf8(buf2).unwrap();
        assert!(!jsonl2.contains("m7-first-event"));
        assert!(!jsonl2.contains("m7-second-event"));
        assert!(jsonl2.contains("m7-next-session-event"));
    }
}
