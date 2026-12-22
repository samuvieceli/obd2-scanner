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
    let adapter = state
        .adapter
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_default();
    let vehicle = state
        .identity
        .lock()
        .ok()
        .map(|g| g.clone())
        .unwrap_or_default();
    Session {
        format_version: obd_core::session::FORMAT_VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        adapter: format!("{} ({})", adapter.version, adapter.transport),
        protocol: adapter.protocol,
        vehicle,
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
        *lock_or_err(&state.lang.0, "lang")? = lang;
    }
    blocking(move || {
        let state = app.state::<AppState>();
        let _io = lock_or_err(&state.connection_io, "connection_io")?;
        if state.postprocess.is_closing() {
            return Err(ObdError::NotConnected.into());
        }
        let pending_id = {
            let recorder = lock_or_err(&state.recorder, "recorder")?;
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
        let (suspended, worker_cancelled) = {
            let worker = lock_or_err(&state.worker, "worker")?;
            let worker = worker
                .as_ref()
                .filter(|worker| worker.connection_id == connection_id)
                .ok_or(ObdError::NotConnected)?;
            (worker.recording_suspended(), worker.cancelled())
        };
        check_connection_attempt(&worker_cancelled)?;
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
        start_recording_locked(&state, template, vehicle, worker_cancelled)
    })
    .await
}

fn start_recording_locked(
    state: &AppState,
    template: Session,
    vehicle: history::HistoryVehicle,
    attempt: Arc<AtomicBool>,
) -> CmdResult<RecordingStatus> {
    let mut r = lock_or_err(&state.recorder, "recorder")?;
    if state.postprocess.is_closing() || r.pending_save.is_some() {
        return Err(CmdError::other("history_io", "recording is being saved"));
    }
    let owner = vehicle.identified_profile_id().map(str::to_owned);
    let started = r.start(template, vehicle);
    if let Some(id) = r.active_id().map(str::to_owned) {
        if started
            && !r.active_is_demo()
            && let Some(started_ms) = r.started_at()
        {
            debug::begin_recording(&id, started_ms, owner.as_deref());
        }
        let mut scopes = lock_or_err(&state.recording_scope, "recording_scope")?;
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
            let worker = lock_or_err(&state.worker, "worker")?;
            let worker = worker
                .as_ref()
                .filter(|worker| worker.connection_id == connection_id)
                .ok_or(ObdError::NotConnected)?;
            if state.link_revision.load(Ordering::Acquire) != link_revision {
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

pub(crate) fn record_alert_event_inner(
    state: &AppState,
    key: &str,
    connection_id: Option<u64>,
    link_revision: Option<u64>,
    recording_id: Option<&str>,
) -> bool {
    if state.is_demo() {
        return false;
    }
    state
        .with_recording_gate(connection_id, link_revision, |r| {
            if recording_id.is_some_and(|id| r.active_id() != Some(id)) || r.active_is_demo() {
                false
            } else {
                r.event("alert", key)
            }
        })
        .unwrap_or(false)
}

/// Records an alert threshold event into the active recording (ignoring Demo).
#[tauri::command]
pub(crate) fn record_alert_event(
    state: State<'_, AppState>,
    key: String,
    connection_id: u64,
    link_revision: u64,
    recording_id: String,
) -> bool {
    record_alert_event_inner(
        &state,
        &key,
        Some(connection_id),
        Some(link_revision),
        Some(&recording_id),
    )
}

pub(crate) fn add_mark_inner(
    state: &AppState,
    connection_id: Option<u64>,
    link_revision: Option<u64>,
    recording_id: Option<&str>,
) -> CmdResult<RecordingStatus> {
    if state.is_demo() {
        return Err(CmdError::other(
            "demo_artifact",
            "marks unavailable in demo mode",
        ));
    }
    state.with_recording_gate(connection_id, link_revision, |r| {
        if recording_id.is_some_and(|id| r.active_id() != Some(id)) || r.active_is_demo() {
            return Err(CmdError::other("not_recording", "no recording in progress"));
        }
        r.mark()
            .ok_or_else(|| CmdError::other("not_recording", "no recording in progress"))?;
        Ok(recording_status(r))
    })?
}

/// Marks this moment of the recording (the driver felt a problem).
#[tauri::command]
pub(crate) async fn add_mark(
    state: State<'_, AppState>,
    connection_id: u64,
    link_revision: u64,
    recording_id: String,
) -> CmdResult<RecordingStatus> {
    add_mark_inner(
        &state,
        Some(connection_id),
        Some(link_revision),
        Some(&recording_id),
    )
}

#[tauri::command]
pub(crate) async fn stop_recording(
    app: AppHandle,
    recording_id: Option<String>,
) -> CmdResult<RecordingStatus> {
    blocking(move || {
        let state = app.state::<AppState>();
        let status = match state.finish_recording(recording_id.as_deref()) {
            Some(status) => status,
            None => recording_status(&*lock_or_err(&state.recorder, "recorder")?),
        };
        Ok(status)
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
        let Some(gate) = state.active_recording_gate(None) else {
            return Ok(false);
        };
        if state.link_revision.load(Ordering::Acquire) != link_revision
            || gate
                .lock()
                .ok()
                .is_none_or(|guard| !guard.allows_recording(Some(link_revision)))
            || !lock_or_err(&state.recording_scope, "recording_scope")?
                .iter()
                .any(|(known, attempt)| *known == id && !attempt.load(Ordering::Relaxed))
        {
            return Ok(false);
        }
        let archive = lock_or_err(&state.history_io, "history_io")?;
        let (attached, is_active, demo) = {
            let mut r = lock_or_err(&state.recorder, "recorder")?;
            if state.link_revision.load(Ordering::Acquire) != link_revision
                || gate
                    .lock()
                    .ok()
                    .is_none_or(|guard| !guard.allows_recording(Some(link_revision)))
            {
                return Ok(false);
            }
            if !lock_or_err(&state.recording_scope, "recording_scope")?
                .iter()
                .any(|(known, attempt)| *known == id && !attempt.load(Ordering::Acquire))
            {
                return Ok(false);
            }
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
    let recorder = lock_or_err(&state.recorder, "recorder")?;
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
    Ok(recording_status(&*lock_or_err(
        &state.recorder,
        "recorder",
    )?))
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PrivacyStatus {
    privacy_revision: u64,
    effective: obd_ai::Privacy,
    persisted: Option<obd_ai::Privacy>,
    diary_confirmed: bool,
    pending: bool,
}

#[tauri::command]
pub(crate) fn get_privacy(state: State<'_, AppState>) -> PrivacyStatus {
    let Ok(pending) = state.privacy_pending.lock() else {
        return PrivacyStatus {
            privacy_revision: state.privacy_revision.load(Ordering::Acquire),
            effective: obd_ai::Privacy::Private,
            persisted: None,
            diary_confirmed: false,
            pending: true,
        };
    };
    let effective = state.privacy();
    pending.unwrap_or(PrivacyStatus {
        privacy_revision: state.privacy_revision.load(Ordering::Acquire),
        effective,
        persisted: Some(effective),
        diary_confirmed: true,
        pending: false,
    })
}

fn change_privacy(
    state: &AppState,
    requested: obd_ai::Privacy,
    diary: &obd_ai::debug::writer::Recorder,
) -> PrivacyStatus {
    use obd_ai::Privacy::Private;
    let Ok(mut pending) = state.privacy_pending.lock() else {
        return PrivacyStatus {
            privacy_revision: state.privacy_revision.load(Ordering::Acquire),
            effective: Private,
            persisted: None,
            diary_confirmed: false,
            pending: true,
        };
    };
    // Pending changes are reconciled in Private before Full can be chosen again.
    if let Some(previous) = *pending
        && requested != Private
    {
        return previous;
    }
    let privacy_locked = if let Ok(mut p) = state.privacy.lock() {
        *p = Private;
        true
    } else {
        false
    };
    state.privacy_revision.fetch_add(1, Ordering::AcqRel);
    let dir = state.data_dir.lock().ok().and_then(|g| g.clone());
    let save = |privacy| {
        dir.as_ref()
            .is_some_and(|dir| AppConfig { privacy }.save(dir).is_ok())
    };
    let mut diary_confirmed = false;
    let confirmed = diary.confirm_privacy_then(requested, Duration::from_secs(2), || {
        diary_confirmed = true;
        save(requested)
    });
    let effective = if confirmed { requested } else { Private };
    let mut rolled_back = false;
    let persisted = if confirmed {
        Some(effective)
    } else if requested == obd_ai::Privacy::Full && diary_confirmed {
        // Reconcile the diary writer back to Private when persisting Full failed.
        let ok = diary.confirm_privacy_then(Private, Duration::from_secs(2), || {
            rolled_back = true;
            save(Private)
        });
        if ok {
            Some(Private)
        } else {
            dir.and_then(|dir| std::fs::read(dir.join(CONFIG_FILE)).ok())
                .and_then(|bytes| serde_json::from_slice::<AppConfig>(&bytes).ok())
                .map(|cfg| cfg.privacy)
        }
    } else if save(Private) {
        Some(Private)
    } else {
        dir.and_then(|dir| std::fs::read(dir.join(CONFIG_FILE)).ok())
            .and_then(|bytes| serde_json::from_slice::<AppConfig>(&bytes).ok())
            .map(|cfg| cfg.privacy)
    };
    if requested == obd_ai::Privacy::Full && diary_confirmed && !confirmed && !rolled_back {
        diary_confirmed = false;
    }
    let (effective, is_pending) = if privacy_locked {
        if let Ok(mut p) = state.privacy.lock() {
            if *p != effective {
                *p = effective;
                state.privacy_revision.fetch_add(1, Ordering::AcqRel);
            }
            (effective, !confirmed)
        } else {
            (Private, true)
        }
    } else {
        (Private, true)
    };
    let status = PrivacyStatus {
        privacy_revision: state.privacy_revision.load(Ordering::Acquire),
        effective,
        persisted,
        diary_confirmed,
        pending: is_pending,
    };
    *pending = is_pending.then_some(status);
    status
}

#[tauri::command]
pub(crate) async fn set_privacy(
    app: AppHandle,
    privacy: obd_ai::Privacy,
) -> CmdResult<PrivacyStatus> {
    blocking(move || {
        let state = app.state::<AppState>();
        Ok(debug::with_diary_lifecycle(|| {
            change_privacy(&state, privacy, &debug::DIARY)
        }))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_fails_closed_and_retries_without_restoring_full() {
        use obd_ai::Privacy::{Full, Private};
        let state = AppState::default();
        let diary = obd_ai::debug::writer::Recorder::new();
        let dir = std::env::temp_dir().join(format!("obd-privacy-{}", uuid::Uuid::new_v4()));
        *state.data_dir.lock().unwrap() = Some(dir.clone());
        assert_eq!(change_privacy(&state, Full, &diary).effective, Full);
        assert_eq!(AppConfig::load(&dir).privacy, Full);
        *state.data_dir.lock().unwrap() = Some(dir.join(CONFIG_FILE));
        let failed = change_privacy(&state, Private, &diary);
        assert_eq!(failed.effective, Private);
        assert_eq!(failed.persisted, None);
        assert_eq!(change_privacy(&state, Full, &diary).effective, Private);
        *state.data_dir.lock().unwrap() = Some(dir.clone());
        assert_eq!(
            change_privacy(&state, Private, &diary).persisted,
            Some(Private)
        );
        assert_eq!(AppConfig::load(&dir).privacy, Private);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn repeated_recording_start_keeps_id_clock_and_debug_events() {
        let _serial = debug::DEMO_CAPTURE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let state = AppState::default();
        debug::set_demo_capture(false);
        let vehicle = history::HistoryVehicle {
            profile_id: Some("car-m7".into()),
            profile_name: Some("Carro M7".into()),
            ..Default::default()
        };
        debug::authorize_attempt(7, 1, &vehicle);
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
        debug::begin_recording(&id1, started1 + 5_000, Some("car-m7"));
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
        debug::cancel_attempt();
    }

    #[test]
    fn m8_alert_mark_and_performance_respect_suspension_revision_and_car_switch() {
        let _serial = debug::DEMO_CAPTURE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let state = AppState::default();
        debug::set_demo_capture(false);
        state.link_revision.store(1, Ordering::Release);
        *state.worker.lock().unwrap() = Some(Worker::test_stub(10, 1));
        let template = Session {
            adapter: "ELM327 (USB)".into(),
            ..Default::default()
        };
        let car = |id: &str| history::HistoryVehicle {
            profile_id: Some(id.into()),
            profile_name: Some(id.into()),
            ..Default::default()
        };
        let id_a = start_recording_locked(
            &state,
            template.clone(),
            car("car-a"),
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap()
        .active_id
        .unwrap();
        let perf = obd_core::session::PerformanceEvent::Finished {
            time_ms: 9_800,
            distance_dm: 1_850,
            rate_deci_hz: 120,
        };

        // 1. Suspended before insertion: alert, mark and performance are rejected.
        assert!(
            state
                .worker
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .set_recording_suspended(true, 1)
        );
        assert!(!record_alert_event_inner(
            &state,
            "coolant_temp",
            Some(10),
            Some(1),
            Some(&id_a)
        ));
        assert!(add_mark_inner(&state, Some(10), Some(1), Some(&id_a)).is_err());
        assert!(!connection::performance_event_inner(
            &state,
            10,
            Some(1),
            Some(&id_a),
            "0-100",
            true,
            perf.clone()
        ));
        assert!(state.recorder.lock().unwrap().events().is_empty());

        // 2. Confirmed same car on revision 2: stale revision 1 rejected, current revision 2 accepted.
        state.link_revision.store(2, Ordering::Release);
        {
            let gate = state.active_recording_gate(Some(10)).unwrap();
            let mut g = gate.lock().unwrap();
            g.revision = 2;
            g.suspended = false;
        }
        assert!(!record_alert_event_inner(
            &state,
            "coolant_temp",
            Some(10),
            Some(1),
            Some(&id_a)
        ));
        assert!(!connection::performance_event_inner(
            &state,
            10,
            Some(1),
            Some(&id_a),
            "0-100",
            true,
            perf.clone()
        ));
        assert!(record_alert_event_inner(
            &state,
            "coolant_temp",
            Some(10),
            Some(2),
            Some(&id_a)
        ));
        assert!(add_mark_inner(&state, Some(10), Some(2), Some(&id_a)).is_ok());
        assert!(connection::performance_event_inner(
            &state,
            10,
            Some(2),
            Some(&id_a),
            "0-100",
            true,
            perf.clone()
        ));
        assert_eq!(state.recorder.lock().unwrap().events().len(), 2);
        // The alert keeps its own mark, not counted as one of the person.
        assert_eq!(state.recorder.lock().unwrap().mark_count(), 1);

        // 3. Reopened with another car (conn 11, rev 3, recording B): stale car-A events rejected.
        let _ = state.recorder.lock().unwrap().stop();
        state.link_revision.store(3, Ordering::Release);
        *state.worker.lock().unwrap() = Some(Worker::test_stub(11, 3));
        let id_b = start_recording_locked(
            &state,
            template,
            car("car-b"),
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap()
        .active_id
        .unwrap();
        assert_ne!(id_a, id_b);
        assert!(!record_alert_event_inner(
            &state,
            "rpm",
            Some(10),
            Some(2),
            Some(&id_a)
        ));
        assert!(!record_alert_event_inner(
            &state,
            "rpm",
            Some(11),
            Some(3),
            Some(&id_a)
        ));
        assert!(add_mark_inner(&state, Some(11), Some(3), Some(&id_a)).is_err());
        assert!(!connection::performance_event_inner(
            &state,
            11,
            Some(3),
            Some(&id_a),
            "0-100",
            true,
            perf
        ));
        assert!(state.recorder.lock().unwrap().events().is_empty());
        assert_eq!(state.recorder.lock().unwrap().mark_count(), 0);
        let _ = debug::finish_recording(&id_a);
        let _ = debug::finish_recording(&id_b);
        let _ = state.recorder.lock().unwrap().stop();
    }

    #[test]
    fn poisoned_privacy_mutexes_fail_closed_to_private_pending() {
        let state = AppState::default();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = state.privacy_pending.lock().unwrap();
            panic!("poison privacy_pending");
        }));
        let diary = obd_ai::debug::writer::Recorder::new();
        let status = change_privacy(&state, obd_ai::Privacy::Full, &diary);
        assert_eq!(status.effective, obd_ai::Privacy::Private);
        assert!(status.pending);
        assert!(!status.diary_confirmed);
    }
}
