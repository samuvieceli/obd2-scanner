//! History commands called by the screen: list, quota, open, save, delete, export.

use super::*;

fn check_not_demo_history(state: &AppState) -> CmdResult<()> {
    if state.is_demo() {
        return Err(CmdError::other(
            "demo_artifact",
            "history unavailable in demo mode",
        ));
    }
    Ok(())
}

pub(super) fn rename_profile_and_enqueue(
    state: &AppState,
    vehicle: &HistoryVehicle,
) -> CmdResult<()> {
    if state.is_demo() {
        return Err(CmdError::other(
            "demo_artifact",
            "cannot rename a profile during a demo",
        ));
    }
    {
        let _archive = lock_or_err(&state.history_io, "history_io")?;
        let ids = rename_profile(state, vehicle)?;
        lock_or_err(&state.recorder, "recorder")?.rename_profile(vehicle);
        for id in ids {
            if let Ok((Kind::Session, source)) = parts(&id) {
                state
                    .postprocess
                    .enqueue(&state.protected_sources, source.to_owned(), None);
            }
        }
    }
    crate::debug::rename_active_vehicle(state, vehicle).map_err(|err| {
        CmdError::other(
            "debug_folder",
            format!(
                "history renamed but diary update failed; retry profile rename: {}",
                err.message
            ),
        )
    })?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn history_rename_profile(
    app: AppHandle,
    vehicle: HistoryVehicle,
) -> CmdResult<()> {
    let vehicle = vehicle.normalized();
    if !vehicle
        .profile_name
        .as_deref()
        .is_some_and(|name| !name.is_empty() && name.chars().count() <= 40)
    {
        return Err(CmdError::other("file", "missing profile name"));
    }
    if vehicle.identified_profile_id().is_none() || vehicle.demo {
        return Err(CmdError::other("file", "missing vehicle profile"));
    }
    blocking(move || rename_profile_and_enqueue(&app.state::<AppState>(), &vehicle)).await
}

pub(super) fn remove_profile_data_inner(
    state: &AppState,
    vehicle: &HistoryVehicle,
) -> CmdResult<()> {
    check_not_demo_history(state)?;
    if vehicle.identified_profile_id().is_none() || vehicle.demo {
        return Err(io_error("missing vehicle profile"));
    }
    crate::debug::with_stable_diary(vehicle, |active| {
        // Diary lifecycle -> derived -> history -> recorder. The recorder stays
        // locked across deletion so a new capture cannot start after validation.
        let _build = lock_or_err(&state.derived_io, "derived_io")?;
        let _archive = lock_or_err(&state.history_io, "history_io")?;
        let root = root(state)?;
        let mut targets = Vec::new();
        if root.try_exists().map_err(io_error)? {
            for folder in fs::read_dir(&root).map_err(io_error)? {
                let folder = folder.map_err(io_error)?;
                let name = folder.file_name();
                let Some(id) = name.to_str() else { continue };
                let kind = if valid_uuid(id) {
                    Kind::Session
                } else if debug::valid_session(id) {
                    Kind::Debug
                } else {
                    continue;
                };
                let dir = folder.path();
                let meta = dir.join(kind.metadata());
                // A previous deletion or interrupted write may have left an empty
                // directory or only partial temporary files without metadata.
                if !path_exists_no_follow(&meta)? && is_orphan_partial_dir(&dir)? {
                    continue;
                }
                let item: HistoryEntry = read_json(&meta)?;
                if item.id != format!("{}:{id}", kind.tag())
                    || item.kind != kind
                    || item.vehicle.demo
                {
                    return Err(io_error("invalid history owner"));
                }
                if item.vehicle.belongs_to(vehicle) {
                    if active == Some(id) {
                        return Err(CmdError::other("debug_in_use", "profile diary active"));
                    }
                    targets.push((dir, kind.metadata()));
                }
            }
        }
        let debug_root = lock_or_err(&state.debug_dir, "debug_dir")?.clone();
        if let Some(debug_root) = debug_root {
            targets.extend(profile_diaries(&debug_root, vehicle, active)?);
        }
        let mut recorder = lock_or_err(&state.recorder, "recorder")?;
        recorder.check_profile_removal(vehicle)?;
        for (dir, owner) in targets {
            remove_owned_dir(&dir, owner)
                .map_err(|e| CmdError::other("history_partial", e.message))?;
        }
        recorder.remove_profile_data(vehicle)
    })
}

#[tauri::command]
pub(crate) async fn history_remove_profile_data(
    app: AppHandle,
    vehicle: HistoryVehicle,
) -> CmdResult<()> {
    let vehicle = vehicle.normalized();
    if vehicle.identified_profile_id().is_none() || vehicle.demo {
        return Err(CmdError::other("file", "missing vehicle profile"));
    }
    blocking(move || remove_profile_data_inner(&app.state::<AppState>(), &vehicle)).await
}

fn profile_diaries(
    root: &Path,
    vehicle: &HistoryVehicle,
    active: Option<&str>,
) -> CmdResult<Vec<(PathBuf, &'static str)>> {
    let mut targets = Vec::new();
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(targets),
        Err(error) => return Err(io_error(error)),
    };
    let owner_file = obd_ai::debug::writer::Recorder::OWNER_FILE;
    for entry in entries {
        let entry = entry.map_err(io_error)?;
        let name = entry.file_name();
        let Some(id) = name.to_str().filter(|id| debug::valid_session(id)) else {
            continue;
        };
        let path = entry.path();
        let owner_path = path.join(owner_file);
        files::verify_target(&owner_path, true)?;
        if !path_exists_no_follow(&owner_path)? {
            continue;
        }
        let owner: HistoryVehicle = read_json(&owner_path)?;
        if owner.identified_profile_id().is_none() || owner.demo {
            return Err(io_error("invalid diary owner"));
        }
        if !owner.belongs_to(vehicle) {
            continue;
        }
        if active == Some(id) {
            return Err(CmdError::other(
                "debug_in_use",
                "the profile's diary is still active",
            ));
        }
        targets.push((path, owner_file));
    }
    Ok(targets)
}

fn remove_owned_dir(path: &Path, owner_file: &str) -> CmdResult<()> {
    let owner_path = path.join(owner_file);
    files::verify_target(&owner_path, false)?;
    // Retain ownership until after the capture files are gone. A partial
    // deletion can then be retried without losing the profile association.
    for child in fs::read_dir(path).map_err(io_error)? {
        let child = child.map_err(io_error)?;
        if child.file_name() == owner_file {
            continue;
        }
        if child.file_type().map_err(io_error)?.is_dir() {
            fs::remove_dir_all(child.path()).map_err(io_error)?;
        } else {
            fs::remove_file(child.path()).map_err(io_error)?;
        }
    }
    fs::remove_file(owner_path).map_err(io_error)?;
    fs::remove_dir(path).map_err(io_error)?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn history_list(
    app: AppHandle,
    strict: Option<bool>,
) -> CmdResult<Vec<HistoryEntry>> {
    let strict = strict.unwrap_or(false);
    blocking(move || {
        let state = app.state::<AppState>();
        if state.is_demo() {
            return Ok(Vec::new());
        }
        let _archive = lock_or_err(&state.history_io, "history_io")?;
        let root = root(&state)?;
        visible_entries(&state, &root, strict)
    })
    .await
}

fn visible_entries(state: &AppState, root: &Path, strict: bool) -> CmdResult<Vec<HistoryEntry>> {
    let mut items = list_with_mode(root, strict)?;
    for item in &mut items {
        state.postprocess.show_failure(item);
    }
    Ok(items)
}

#[derive(Serialize)]
pub(crate) struct HistoryOverview {
    items: Vec<HistoryEntry>,
    quota: HistoryQuota,
}

fn quota_for(root: &Path, entries: &[HistoryEntry]) -> HistoryQuota {
    let mut total_bytes = 0u64;
    let mut pinned_bytes = 0u64;
    let mut pinned_count = 0usize;
    for item in entries {
        if let Ok((_, source)) = item.parts() {
            let bytes = dir_bytes(&root.join(source));
            total_bytes = total_bytes.saturating_add(bytes);
            if item.saved {
                pinned_bytes = pinned_bytes.saturating_add(bytes);
                pinned_count += 1;
            }
        }
    }
    HistoryQuota {
        total_bytes,
        pinned_bytes,
        quota_bytes: RETENTION_MAX_BYTES,
        session_count: entries.len(),
        pinned_count,
    }
}

#[tauri::command]
pub(crate) async fn history_overview(app: AppHandle) -> CmdResult<HistoryOverview> {
    blocking(move || {
        let state = app.state::<AppState>();
        if state.is_demo() {
            return Ok(HistoryOverview {
                items: Vec::new(),
                quota: quota_for(Path::new(""), &[]),
            });
        }
        let _archive = lock_or_err(&state.history_io, "history_io")?;
        let root = root(&state)?;
        let items = visible_entries(&state, &root, false)?;
        let quota = quota_for(&root, &items);
        Ok(HistoryOverview { items, quota })
    })
    .await
}

pub(super) fn reveal_path(root: &Path, id: &str) -> CmdResult<String> {
    let (kind, source) = parts(id)?;
    let path = root.join(source).join(kind.metadata());
    let _ = entry(root, id)?;
    files::verify_target(&path, false)?;
    Ok(path.to_string_lossy().into_owned())
}

pub(super) fn reveal_history_path(state: &AppState, id: &str) -> CmdResult<String> {
    check_not_demo_history(state)?;
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    reveal_path(&root(state)?, id)
}

#[tauri::command]
pub(crate) async fn history_reveal_path(app: AppHandle, id: String) -> CmdResult<String> {
    blocking(move || reveal_history_path(&app.state::<AppState>(), &id)).await
}

pub(super) fn read_history_analysis(
    state: &AppState,
    id: &str,
    portuguese: Option<bool>,
) -> CmdResult<String> {
    check_not_demo_history(state)?;
    let portuguese = portuguese.unwrap_or_else(|| state.portuguese());
    with_fresh_analysis(state, id, portuguese, |_, path, _| {
        fs::read_to_string(path).map_err(io_error)
    })
}

#[tauri::command]
pub(crate) async fn history_read_analysis(
    app: AppHandle,
    id: String,
    portuguese: Option<bool>,
) -> CmdResult<String> {
    blocking(move || read_history_analysis(&app.state::<AppState>(), &id, portuguese)).await
}

pub(super) fn export_analysis_with_writer(
    state: &AppState,
    id: &str,
    portuguese: bool,
    write_dest: impl FnOnce(Privacy, &[u8]) -> CmdResult<()>,
) -> CmdResult<()> {
    crate::check_not_demo_export(state)?;
    // Read the validated analysis under the locks, then release them before
    // writing to potentially slow external storage (USB drive) while `_pin`
    // keeps retention pruning from removing the source before `keep_after_export`.
    let ((root, content, privacy), _pin) =
        with_fresh_analysis_pinned(state, id, portuguese, |root, path, privacy| {
            let content = fs::read(path).map_err(io_error)?;
            Ok((root.to_path_buf(), content, privacy))
        })?;
    write_dest(privacy, &content)?;
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    keep_after_export(&root, id)
}

#[tauri::command]
pub(crate) async fn history_export_analysis(
    app: AppHandle,
    id: String,
    path: String,
    portuguese: Option<bool>,
) -> CmdResult<()> {
    let state = app.state::<AppState>();
    // Check Demo mode BEFORE consuming the one-shot write grant (P18).
    crate::check_not_demo_export(&state)?;
    let policy = files::ExportPolicy::capture(&state)?;
    let dest = files::write_grant(&state, &path, &["md"])?;
    blocking(move || {
        let state = app.state::<AppState>();
        let portuguese = portuguese.unwrap_or_else(|| state.portuguese());
        export_analysis_with_writer(&state, &id, portuguese, |privacy, content| {
            if privacy != policy.expected_privacy {
                return Err(io_error("export settings changed"));
            }
            policy
                .write(&state, &dest, |out| std::io::Write::write_all(out, content))
                .map_err(io_error)?;
            crate::debug::saved("analysis_export", &dest);
            Ok(())
        })
    })
    .await
}

pub(super) fn delete_history_item(state: &AppState, id: &str) -> CmdResult<()> {
    check_not_demo_history(state)?;
    // Canonical lock order: derived_io -> history_io (prevents racing with postprocess-worker).
    let _build = lock_or_err(&state.derived_io, "derived_io")?;
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    let root = root(state)?;
    let item = entry(&root, id)?;
    remove_original_debug(state, &item, false)?;
    remove_item(&root, &item)?;
    let mut recorder = lock_or_err(&state.recorder, "recorder")?;
    if recorder.pending_save.is_none()
        && recorder
            .last_capture
            .as_ref()
            .is_some_and(|(capture, _, _)| id.strip_prefix("session:") == Some(capture.id.as_str()))
    {
        recorder.last = None;
        recorder.last_capture = None;
    }
    state.postprocess.clear_failure(id);
    Ok(())
}

#[tauri::command]
pub(crate) async fn history_delete(app: AppHandle, id: String) -> CmdResult<()> {
    blocking(move || delete_history_item(&app.state::<AppState>(), &id)).await
}

pub(super) fn save_history_item(state: &AppState, id: &str) -> CmdResult<HistoryEntry> {
    check_not_demo_history(state)?;
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    set_saved(&root(state)?, id, true)
}

#[tauri::command]
pub(crate) async fn history_save(app: AppHandle, id: String) -> CmdResult<HistoryEntry> {
    blocking(move || save_history_item(&app.state::<AppState>(), &id)).await
}

pub(super) fn unsave_history_item(state: &AppState, id: &str) -> CmdResult<HistoryEntry> {
    check_not_demo_history(state)?;
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    let root = root(state)?;
    // Returns the unpinned entry metadata even if `prune()` immediately removes
    // it under the 30-day / 1 GiB retention policy.
    let item = set_saved(&root, id, false)?;
    prune(state, &root)?;
    Ok(item)
}

#[tauri::command]
pub(crate) async fn history_unsave(app: AppHandle, id: String) -> CmdResult<HistoryEntry> {
    blocking(move || unsave_history_item(&app.state::<AppState>(), &id)).await
}

pub(super) const MAX_ANNOTATIONS: usize = 500;

pub(super) fn add_annotation(
    root: &Path,
    id: &str,
    mut annotation: RecordingAnnotation,
) -> CmdResult<Vec<RecordingAnnotation>> {
    let mut item = entry(root, id)?;
    let (kind, source) = parts(id)?;
    if kind != Kind::Session || !item.vehicle.can_archive() {
        return Err(not_found());
    }
    let valid = match &mut annotation {
        RecordingAnnotation::Marker { time_ms, name } => {
            *name = name.trim().chars().take(120).collect();
            *time_ms <= item.duration_ms
        }
        RecordingAnnotation::Excerpt { start_ms, end_ms } => {
            *start_ms < *end_ms && *end_ms <= item.duration_ms
        }
    };
    if !valid {
        return Err(CmdError::other("file", "annotation outside the recording"));
    }
    if !item.annotations.contains(&annotation) {
        if item.annotations.len() >= MAX_ANNOTATIONS {
            return Err(io_error("annotation limit reached"));
        }
        item.annotations.push(annotation);
        item.saved = true;
        item.revision = item.revision.saturating_add(1);
        item.derived_ready = false;
        item.derived_failure = None;
        if serde_json::to_vec(&item).map_err(io_error)?.len() as u64 > MAX_METADATA_JSON_BYTES {
            return Err(io_error("metadata too large"));
        }
        write_json(&root.join(source).join(kind.metadata()), &item)?;
    }
    Ok(item.annotations)
}

pub(super) fn add_history_annotation(
    state: &AppState,
    id: &str,
    annotation: RecordingAnnotation,
) -> CmdResult<Vec<RecordingAnnotation>> {
    check_not_demo_history(state)?;
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    let anns = add_annotation(&root(state)?, id, annotation)?;
    let (_, src) = parts(id)?;
    state
        .postprocess
        .enqueue(&state.protected_sources, src.to_owned(), None);
    Ok(anns)
}

#[tauri::command]
pub(crate) async fn history_add_annotation(
    app: AppHandle,
    id: String,
    annotation: RecordingAnnotation,
) -> CmdResult<Vec<RecordingAnnotation>> {
    blocking(move || add_history_annotation(&app.state::<AppState>(), &id, annotation)).await
}

pub(super) fn load_history_recording_for_window(
    state: &AppState,
    id: &str,
) -> CmdResult<files::SessionLoad> {
    check_not_demo_history(state)?;
    files::load_for_window(state, || load_recording(state, id))
}

#[tauri::command]
pub(crate) async fn history_load_recording(
    app: AppHandle,
    id: String,
) -> CmdResult<files::SessionLoad> {
    blocking(move || load_history_recording_for_window(&app.state::<AppState>(), &id)).await
}

pub(super) fn retry_history_processing(state: &AppState, id: &str) -> CmdResult<()> {
    check_not_demo_history(state)?;
    let (kind, source) = parts(id)?;
    if kind != Kind::Session {
        return Err(not_found());
    }
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    let root = root(state)?;
    let mut item = entry(&root, id)?;
    if item.derived_failure.take().is_some() {
        write_json(&root.join(source).join(META_FILE), &item)?;
    }
    state.postprocess.clear_failure(id);
    state
        .postprocess
        .enqueue(&state.protected_sources, source.to_owned(), None);
    Ok(())
}

#[tauri::command]
pub(crate) async fn history_retry_processing(app: AppHandle, id: String) -> CmdResult<()> {
    blocking(move || retry_history_processing(&app.state::<AppState>(), &id)).await
}

pub(super) fn read_history_report(state: &AppState, id: &str) -> CmdResult<RecordingReport> {
    check_not_demo_history(state)?;
    let root = root(state)?;
    let (kind, source) = parts(id)?;
    if kind != Kind::Session {
        return Err(not_found());
    }
    let report_path = root.join(source).join(REPORT_FILE);
    let cached: Option<RecordingReport> = {
        let _archive = lock_or_err(&state.history_io, "history_io")?;
        let meta = entry(&root, id)?;
        if report_is_current(&meta) && report_path.exists() {
            read_optional_json(&report_path)?
        } else {
            None
        }
    };
    if let Some(r) = cached {
        return Ok(r);
    }
    let session = load_recording(state, id)?;
    Ok(RecordingReport::from_session(&session))
}

#[tauri::command]
pub(crate) async fn history_read_report(app: AppHandle, id: String) -> CmdResult<RecordingReport> {
    blocking(move || read_history_report(&app.state::<AppState>(), &id)).await
}

pub(super) fn export_history_with_writer(
    state: &AppState,
    id: &str,
    write_session: impl FnOnce(&Session, &HistoryVehicle) -> CmdResult<()>,
    write_debug: impl FnOnce(&Path, &str, &HistoryVehicle, read::DebugCapture) -> CmdResult<()>,
) -> CmdResult<()> {
    crate::check_not_demo_export(state)?;
    let (kind, _) = parts(id)?;
    let root = root(state)?;
    let (item, source_owned, _pin, session_data, debug_data) = {
        let _archive = lock_or_err(&state.history_io, "history_io")?;
        let item = entry(&root, id)?;
        let (_, source) = item.parts()?;
        let source_owned = source.to_owned();
        let pin = state.protected_sources.hold_owned(source);
        if kind == Kind::Debug {
            let debug_dir = root.join(source);
            let captured = read::DebugCapture::read(&debug_dir, source).map_err(io_error)?;
            (item, source_owned, pin, None, Some((debug_dir, captured)))
        } else {
            let session = load_from(&root, id)?;
            (item, source_owned, pin, Some(session), None)
        }
    };
    // External storage I/O runs without holding `history_io`, while `_pin`
    // protects the source folder until `keep_after_export` marks it saved.
    if let Some((debug_dir, captured)) = debug_data {
        write_debug(&debug_dir, &source_owned, &item.vehicle, captured)?;
    } else if let Some(session) = session_data {
        write_session(&session, &item.vehicle)?;
    }
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    keep_after_export(&root, id)
}

#[tauri::command]
pub(crate) async fn history_export(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    format: String,
    path: String,
) -> CmdResult<()> {
    crate::check_not_demo_export(&state)?;
    let policy = files::ExportPolicy::capture(&state)?;
    let (kind, _) = parts(&id)?;
    let extensions: &[&str] = match (kind, format.as_str()) {
        (Kind::Session, "csv" | "csv_br") => &["csv"],
        (Kind::Session, "json") => &["json"],
        (Kind::Debug, "md") => &["md"],
        _ => return Err(CmdError::other("format", "unknown export format")),
    };
    let path = files::write_grant(&state, &path, extensions)?;
    let privacy = policy.expected_privacy;
    let portuguese = state.portuguese();
    blocking(move || {
        let state = app.state::<AppState>();
        export_history_with_writer(
            &state,
            &id,
            |session, vehicle| {
                crate::write_recording(
                    &state, session, &format, &path, vehicle, policy, portuguese,
                )?;
                crate::debug::saved("recording_export", &path);
                Ok(())
            },
            |debug_dir, source, vehicle, captured| {
                let export = Export {
                    vehicle,
                    session: None,
                    report: None,
                    annotations: &[],
                    debug: Some((debug_dir, source)),
                    debug_jsonl: None,
                    privacy,
                    portuguese,
                };
                policy
                    .write(&state, &path, |out| {
                        export
                            .write_captured(out, Some(captured))
                            .map_err(|e| std::io::Error::other(e.message))
                    })
                    .map_err(io_error)?;
                crate::debug::saved("debug_export", &path);
                Ok(())
            },
        )
    })
    .await
}

pub(super) fn export_excerpt_with_writer(
    state: &AppState,
    id: &str,
    start_ms: u64,
    end_ms: u64,
    preserve_clock: bool,
    write_sliced: impl FnOnce(&Session, &HistoryVehicle) -> CmdResult<()>,
) -> CmdResult<()> {
    crate::check_not_demo_export(state)?;
    let (kind, source) = parts(id)?;
    if kind != Kind::Session {
        return Err(not_found());
    }
    if start_ms > end_ms {
        return Err(CmdError::other("format", "invalid excerpt range"));
    }
    let root = root(state)?;
    let (item, session, _pin) = {
        let _archive = lock_or_err(&state.history_io, "history_io")?;
        let item = entry(&root, id)?;
        let session = load_from(&root, id)?;
        let pin = state.protected_sources.hold_owned(source);
        (item, session, pin)
    };
    if is_demo_session(&session) {
        return Err(CmdError::other(
            "demo_artifact",
            "exports unavailable in demo mode",
        ));
    }
    let sliced = session.slice(start_ms, end_ms, preserve_clock);
    write_sliced(&sliced, &item.vehicle)?;
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    keep_after_export(&root, id)
}

#[tauri::command]
pub(crate) async fn history_export_excerpt(
    app: AppHandle,
    id: String,
    format: String,
    path: String,
    start_ms: u64,
    end_ms: u64,
    preserve_clock: bool,
) -> CmdResult<()> {
    let state = app.state::<AppState>();
    crate::check_not_demo_export(&state)?;
    let policy = files::ExportPolicy::capture(&state)?;
    let (kind, _) = parts(&id)?;
    if kind != Kind::Session {
        return Err(not_found());
    }
    if start_ms > end_ms {
        return Err(CmdError::other("format", "invalid excerpt range"));
    }
    let extensions = crate::excerpt_extensions(&format)?;
    let dest = files::write_grant(&state, &path, extensions)?;
    let portuguese = state.portuguese();
    blocking(move || {
        let state = app.state::<AppState>();
        export_excerpt_with_writer(
            &state,
            &id,
            start_ms,
            end_ms,
            preserve_clock,
            |sliced, vehicle| {
                crate::write_excerpt(&state, sliced, vehicle, &format, &dest, policy, portuguese)?;
                crate::debug::saved("recording_excerpt_export", &dest);
                Ok(())
            },
        )
    })
    .await
}

#[cfg(all(test, windows))]
mod profile_deletion_tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn locked_diary_keeps_its_owner_for_retry() {
        let root =
            std::env::temp_dir().join(format!("obd-profile-diaries-{}", uuid::Uuid::new_v4()));
        let user_dir = root.join("2026-01-01_00-00-00");
        let other_dir = root.join("2026-01-02_00-00-00");
        let unowned_dir = root.join("2026-01-03_00-00-00");
        let owner_file = obd_ai::debug::writer::Recorder::OWNER_FILE;
        let target = HistoryVehicle {
            profile_id: Some("fixture-a".into()),
            ..Default::default()
        };
        let other = HistoryVehicle {
            profile_id: Some("fixture-b".into()),
            ..Default::default()
        };
        for dir in [&user_dir, &other_dir, &unowned_dir] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(
            user_dir.join(owner_file),
            serde_json::to_vec(&target).unwrap(),
        )
        .unwrap();
        fs::write(
            other_dir.join(owner_file),
            serde_json::to_vec(&other).unwrap(),
        )
        .unwrap();
        let diary = user_dir.join("eventos-001.jsonl");
        fs::write(&diary, b"fixture").unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&diary)
            .unwrap();

        let later = root.join("2026-01-04_00-00-00");
        fs::create_dir(&later).unwrap();
        write_json(&later.join(owner_file), &target).unwrap();
        assert!(profile_diaries(&root, &target, Some("2026-01-04_00-00-00")).is_err());
        assert!(user_dir.join(owner_file).exists() && later.join(owner_file).exists());
        let remove = || -> CmdResult<()> {
            for (dir, owner) in profile_diaries(&root, &target, None)? {
                remove_owned_dir(&dir, owner)?;
            }
            Ok(())
        };
        assert!(remove().is_err());
        assert!(user_dir.join(owner_file).exists());
        drop(lock);
        remove().unwrap();
        assert!(!user_dir.exists());
        assert!(other_dir.join(owner_file).exists());
        assert!(unowned_dir.exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
