//! Writing to the archive: retention, raw sessions, derived files (report and Markdown), diagnostics, debug archives and removal.

use super::*;

pub(crate) fn prune(state: &AppState, root: &Path) -> CmdResult<()> {
    prune_with_protected(state, root, None)
}

pub(crate) fn prune_with_protected(
    state: &AppState,
    root: &Path,
    protected_source_id: Option<&str>,
) -> CmdResult<()> {
    files::sweep_temp(root, 2);
    let active_rec = state
        .recorder
        .lock()
        .ok()
        .and_then(|r| r.active_id().map(str::to_owned));
    let active_proc = state.postprocess.active_id();

    let mut items: Vec<(HistoryEntry, u64, bool)> = Vec::new();
    let mut total_bytes = 0u64;
    for item in list(root)? {
        let Ok((_, source)) = item.parts() else {
            continue;
        };
        let bytes = dir_bytes(&root.join(source));
        total_bytes = total_bytes.saturating_add(bytes);
        let protected = item.saved
            || protected_source_id == Some(source)
            || active_rec.as_deref() == Some(source)
            || active_proc.as_deref() == Some(source);
        items.push((item, bytes, protected));
    }

    let cutoff = now_ms().saturating_sub(RETENTION_MAX_AGE_MS);
    let mut survivors = Vec::with_capacity(items.len());
    for (item, bytes, protected) in items {
        let ts = item.archived_at_unix_ms.max(item.ended_at_unix_ms);
        if !protected && ts < cutoff {
            if item.kind != Kind::Debug || remove_original_debug(state, &item).is_ok() {
                if remove_item(root, &item).is_ok() {
                    total_bytes = total_bytes.saturating_sub(bytes);
                    continue;
                }
            }
        }
        survivors.push((item, bytes, protected));
    }

    if total_bytes > RETENTION_MAX_BYTES {
        let mut removable: Vec<_> = survivors
            .into_iter()
            .filter(|(_, _, protected)| !*protected)
            .collect();
        removable.sort_by_key(|(item, _, _)| item.archived_at_unix_ms.max(item.ended_at_unix_ms));
        for (item, bytes, _) in removable {
            if total_bytes <= RETENTION_MAX_BYTES {
                break;
            }
            if item.kind != Kind::Debug || remove_original_debug(state, &item).is_ok() {
                if remove_item(root, &item).is_ok() {
                    total_bytes = total_bytes.saturating_sub(bytes);
                }
            }
        }
    }
    Ok(())
}

/// Passo 1: atomic write of raw session, optional debug.jsonl, and `meta.json` (`derivedReady = false`).
#[cfg(test)]
pub(crate) fn archive_session_raw(
    state: &AppState,
    capture: &Capture,
    ended_at_unix_ms: u64,
    duration_ms: u64,
    session: &Session,
    debug_col: Option<&SessionDebugCollector>,
) -> CmdResult<()> {
    let archive = state.history_io.lock().unwrap();
    archive_session_raw_locked(
        state,
        &archive,
        capture,
        ended_at_unix_ms,
        duration_ms,
        session,
        debug_col,
    )
}

/// Variant of [`archive_session_raw`] when the caller already holds `state.history_io`.
pub(crate) fn archive_session_raw_locked(
    state: &AppState,
    _archive: &std::sync::MutexGuard<'_, ()>,
    capture: &Capture,
    ended_at_unix_ms: u64,
    duration_ms: u64,
    session: &Session,
    debug_col: Option<&SessionDebugCollector>,
) -> CmdResult<()> {
    if is_demo_session(session) || !capture.vehicle.can_archive() || session.frames.is_empty() {
        return Ok(());
    }
    let root = root(state)?;
    let folder = root.join(&capture.id);
    fs::create_dir_all(&folder).map_err(io_error)?;

    let session_path = folder.join(SESSION_FILE);
    if !session_path.exists() {
        write_json(&session_path, &session.file())?;
        crate::debug::saved("history_recording", &session_path);
    }
    let mut session_bytes = fs::metadata(&session_path).map_or(0, |m| m.len());

    if let Some(col) = debug_col {
        let debug_path = folder.join(DEBUG_JSONL_FILE);
        files::write_atomic_with(&debug_path, |out| {
            col.write_jsonl(out).map_err(std::io::Error::other)
        })
        .map_err(io_error)?;
        session_bytes = session_bytes.saturating_add(fs::metadata(&debug_path).map_or(0, |m| m.len()));
    }

    let mut item = HistoryEntry::new(Kind::Session, capture, ended_at_unix_ms, duration_ms);
    if let Ok(prev) = entry(&root, &item.id) {
        item.saved = prev.saved;
        item.revision = prev.revision;
        item.annotations = prev.annotations;
    }
    item.derived_ready = false;
    item.derived_revision = 0;
    item.session_bytes = session_bytes;
    item.event_summary = Some(EventSummary::from_session(session, None));
    write_json(&folder.join(META_FILE), &item)?;
    prune_with_protected(state, &root, Some(&capture.id))
}

/// Lists sessions in `historico/` whose Passo 2 artifacts are not up to date yet.
pub(crate) fn incomplete_sessions(state: &AppState) -> CmdResult<Vec<String>> {
    let root = root(state)?;
    let _archive = state.history_io.lock().unwrap();
    Ok(list(&root)?
        .into_iter()
        .filter(|e| e.kind == Kind::Session && !e.derived_ready)
        .filter_map(|e| e.parts().ok().map(|(_, s)| s.to_owned()))
        .collect())
}

/// Passo 2: builds `report.json`, `COMPLETO_DIRETO.md`, baseline, and updates `meta.json`.
pub(crate) fn build_derived_artifacts(
    state: &AppState,
    source_id: &str,
    in_mem_session: Option<&Session>,
    privacy: Privacy,
    portuguese: bool,
    mut on_step: impl FnMut(u8),
) -> CmdResult<()> {
    if !valid_uuid(source_id) {
        return Err(not_found());
    }
    let root = root(state)?;
    let session_id = format!("session:{source_id}");
    let meta;
    let session_owned;
    let cached_report;
    let folder = root.join(source_id);
    let report_path = folder.join(REPORT_FILE);
    {
        let _archive = state.history_io.lock().unwrap();
        meta = entry(&root, &session_id)?;
        let report_fresh = meta.report_diagnostics_revision == Some(meta.diagnostics_revision)
            && report_path.exists();
        cached_report = if report_fresh {
            read_optional_json::<RecordingReport>(&report_path)?
        } else {
            None
        };
        let has_extra_diag = folder.join("diagnostics.json").exists();
        if let Some(mem) = in_mem_session {
            if !has_extra_diag {
                let report_cached = cached_report.is_some();
                let report = match cached_report {
                    Some(r) => r,
                    None => RecordingReport::from_session(mem),
                };
                drop(_archive);
                return write_derived_with_session(
                    state,
                    &root,
                    source_id,
                    &meta,
                    mem,
                    &report,
                    report_cached,
                    privacy,
                    portuguese,
                    &mut on_step,
                );
            }
            let extra_snapshots =
                read_optional_json::<Vec<Snapshot>>(&folder.join("diagnostics.json"))?;
            let mut overlay = mem.clone();
            if let Some(snaps) = extra_snapshots {
                for snap in snaps {
                    crate::recorder::merge_diagnostic_snapshot(&mut overlay.diagnostics, snap);
                }
            }
            if let Some(vin) = &meta.vehicle.vin {
                overlay.vehicle.vin = Some(vin.clone());
            }
            session_owned = Some(overlay);
        } else {
            session_owned = Some(load_from(&root, &session_id)?);
        }
    }
    let session = session_owned.as_ref().unwrap();
    let report_cached = cached_report.is_some();
    let report = match cached_report {
        Some(r) => r,
        None => RecordingReport::from_session(session),
    };
    write_derived_with_session(
        state,
        &root,
        source_id,
        &meta,
        session,
        &report,
        report_cached,
        privacy,
        portuguese,
        &mut on_step,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn write_derived_with_session(
    state: &AppState,
    root: &Path,
    source_id: &str,
    meta_snapshot: &HistoryEntry,
    session: &Session,
    report: &RecordingReport,
    report_cached: bool,
    privacy: Privacy,
    portuguese: bool,
    on_step: &mut impl FnMut(u8),
) -> CmdResult<()> {
    if is_demo_session(session) || !meta_snapshot.vehicle.can_archive() {
        return Err(not_found());
    }
    let folder = root.join(source_id);
    if !report_cached {
        write_json(&folder.join(REPORT_FILE), report)?;
    }

    let debug_jsonl_path = folder.join(DEBUG_JSONL_FILE);
    let debug_jsonl = debug_jsonl_path.exists().then_some(debug_jsonl_path.as_path());
    let export = Export {
        vehicle: &meta_snapshot.vehicle,
        session: Some(session),
        report: Some(report),
        annotations: &meta_snapshot.annotations,
        debug: None,
        debug_jsonl,
        privacy,
        portuguese,
    };
    let summary = export.summary()?;

    on_step(3);
    let direct_bytes = write_md_file(&folder.join(DIRECT_MD_FILE), |out| {
        let res = export.write(out, &summary);
        on_step(4);
        res
    })?;

    let baseline = SessionBaseline::from_session_report(session, report);
    let event_summary = EventSummary::from_session(session, Some(report));
    let session_bytes = fs::metadata(folder.join(SESSION_FILE)).map_or(0, |m| m.len())
        + debug_jsonl.map_or(0, |p| fs::metadata(p).map_or(0, |m| m.len()));

    let _archive = state.history_io.lock().unwrap();
    let session_id = format!("session:{source_id}");
    if let Ok(mut current) = entry(root, &session_id) {
        current.derived_ready = true;
        current.derived_revision = meta_snapshot.revision;
        current.report_diagnostics_revision = Some(meta_snapshot.diagnostics_revision);
        current.privacy_rendered = Some(privacy);
        current.portuguese_rendered = Some(portuguese);
        current.session_bytes = session_bytes;
        current.markdown_sizes = Some(MarkdownSizes { direct: direct_bytes });
        current.baseline = Some(baseline);
        current.event_summary = Some(event_summary);
        write_json(&folder.join(META_FILE), &current)?;
    }
    prune_with_protected(state, root, Some(source_id))
}

pub(super) fn write_md_file(
    path: &Path,
    write_fn: impl FnOnce(&mut BufWriter<File>) -> CmdResult<()>,
) -> CmdResult<u64> {
    files::verify_target(path, true)?;
    // Keeps the exporter's own error (with its code) instead of a generic one.
    let mut failed = None;
    let written = files::write_atomic_with(path, |out| {
        write_fn(out).map_err(|e| {
            let message = e.message.clone();
            failed = Some(e);
            std::io::Error::other(message)
        })
    });
    if let Some(e) = failed {
        return Err(e);
    }
    written.map_err(io_error)?;
    Ok(fs::metadata(path).map_err(io_error)?.len())
}

/// Ensures `COMPLETO_DIRETO.md` matches current revision, privacy, and language.
pub(super) fn ensure_fresh_analysis(
    state: &AppState,
    id: &str,
    portuguese: bool,
) -> CmdResult<PathBuf> {
    let privacy = state.privacy();
    let root = root(state)?;
    let (_, source_id) = parts(id)?;
    let folder = root.join(source_id);
    let file_path = folder.join(DIRECT_MD_FILE);
    let needs_rebuild = {
        let _archive = state.history_io.lock().unwrap();
        let meta = entry(&root, id)?;
        !meta.derived_ready
            || meta.derived_revision != meta.revision
            || meta.privacy_rendered != Some(privacy)
            || meta.portuguese_rendered != Some(portuguese)
            || !file_path.exists()
    };
    if needs_rebuild {
        build_derived_artifacts(state, source_id, None, privacy, portuguese, |_| {})?;
    }
    Ok(file_path)
}

/// Store diagnostics received after recording closed, increment revision, and mark derived stale.
#[cfg(test)]
pub(crate) fn append_diagnostics(
    state: &AppState,
    id: &str,
    snap: Snapshot,
    attached: bool,
) -> CmdResult<bool> {
    let archive = state.history_io.lock().unwrap();
    append_diagnostics_locked(state, &archive, id, snap, attached)
}

/// Variant of [`append_diagnostics`] when the caller already holds `state.history_io`.
pub(crate) fn append_diagnostics_locked(
    state: &AppState,
    _archive: &std::sync::MutexGuard<'_, ()>,
    id: &str,
    mut snap: Snapshot,
    attached: bool,
) -> CmdResult<bool> {
    if !valid_uuid(id) {
        return Ok(false);
    }
    let root = root(state)?;
    let folder = root.join(id);
    if !folder.join(SESSION_FILE).is_file() {
        return Ok(false);
    }
    let path = folder.join("diagnostics.json");
    let mut snapshots: Vec<Snapshot> = read_optional_json(&path)?.unwrap_or_default();
    let vk = crate::recorder::snapshot_vin(&snap).map(str::to_owned);
    let Ok(mut item) = entry(&root, &format!("session:{id}")) else {
        return Ok(false);
    };
    if !item.vehicle.accepts_observed_vin(vk.as_deref()) {
        return Ok(false);
    }
    if !attached {
        snap.t_ms = item.duration_ms;
    }
    if let Some(vin) = &vk {
        item.vehicle.observed_vin(Some(vin));
    }
    item.revision = item.revision.saturating_add(1);
    item.diagnostics_revision = item.diagnostics_revision.saturating_add(1);
    item.derived_ready = false;
    crate::recorder::merge_diagnostic_snapshot(&mut snapshots, snap);
    write_json(&path, &snapshots)?;
    write_json(&folder.join(META_FILE), &item)?;
    if vk.is_some() {
        prune_with_protected(state, &root, Some(id))?;
    }
    Ok(true)
}

pub(crate) fn rename_profile(state: &AppState, profile: &HistoryVehicle) -> CmdResult<Vec<String>> {
    let root = root(state)?;
    let mut ids = Vec::new();
    for mut item in list(&root)?
        .into_iter()
        .filter(|item| item.vehicle.belongs_to(profile))
    {
        if item.vehicle.rename_if_owned(profile) {
            let (kind, source) = item.parts()?;
            write_json(&root.join(source).join(kind.metadata()), &item)?;
        }
        ids.push(item.id);
    }
    Ok(ids)
}

pub(crate) fn load_recording(state: &AppState, id: &str) -> CmdResult<Session> {
    let _archive = state.history_io.lock().unwrap();
    load_from(&root(state)?, id)
}

pub(super) fn load_from(root: &Path, id: &str) -> CmdResult<Session> {
    let entry = entry(root, id)?;
    let (kind, source) = entry.parts()?;
    if kind != Kind::Session {
        return Err(not_found());
    }
    let folder = root.join(source);
    let mut session = crate::read_session(&folder.join(SESSION_FILE))?;
    let path = folder.join("diagnostics.json");
    if let Some(snapshots) = read_optional_json::<Vec<Snapshot>>(&path)? {
        for snap in snapshots {
            crate::recorder::merge_diagnostic_snapshot(&mut session.diagnostics, snap);
        }
    }
    if let Some(vin) = entry.vehicle.vin {
        session.vehicle.vin = Some(vin);
    }
    Ok(session)
}

pub(crate) fn archive_debug(
    state: &AppState,
    id: &str,
    vehicle: HistoryVehicle,
    ended_at_unix_ms: u64,
) -> CmdResult<()> {
    if !vehicle.can_archive() || !debug::valid_session(id) {
        return Ok(());
    }
    let source = state
        .debug_dir
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| io_error("no debug folder"))?;
    let source_dir = read::session_dir(&source, id).map_err(io_error)?;
    let info = read::info(&source, id).map_err(io_error)?;
    let started_at_unix_ms = info["started_at_unix_ms"]
        .as_u64()
        .unwrap_or(ended_at_unix_ms);
    let capture = Capture {
        id: id.to_owned(),
        vehicle: vehicle.normalized(),
        started_at_unix_ms,
    };
    let item = HistoryEntry::new(
        Kind::Debug,
        &capture,
        ended_at_unix_ms,
        ended_at_unix_ms.saturating_sub(started_at_unix_ms),
    );
    let _archive = state.history_io.lock().unwrap();
    let root = root(state)?;
    let group = root.join(id);
    let dest = group.join(id);
    fs::create_dir_all(&dest).map_err(io_error)?;
    for file in
        std::iter::once(source_dir.join(debug::INFO_FILE)).chain(read::event_files(&source_dir))
    {
        files::verify_target(&file, false)?;
        let name = file.file_name().ok_or_else(not_found)?;
        let target = dest.join(name);
        files::verify_target(&target, true)?;
        if fs::rename(&file, &target).is_err() {
            fs::copy(&file, &target).map_err(io_error)?;
            let _ = fs::remove_file(&file);
        }
    }
    let _ = fs::remove_file(source_dir.join(obd_ai::debug::writer::Recorder::OWNER_FILE));
    let _ = fs::remove_dir(&source_dir);
    let mut item = item;
    item.saved = entry(&root, &item.id).is_ok_and(|e| e.saved);
    write_json(&group.join(Kind::Debug.metadata()), &item)?;
    prune(state, &root)
}

pub(crate) fn has_debug_archive(state: &AppState, id: &str) -> CmdResult<bool> {
    if !debug::valid_session(id) {
        return Ok(false);
    }
    let root = root(state)?;
    let _archive = state.history_io.lock().unwrap();
    root.join(id)
        .join(Kind::Debug.metadata())
        .try_exists()
        .map_err(io_error)
}

pub(crate) fn debug_session_root(state: &AppState, id: &str) -> Option<PathBuf> {
    if !debug::valid_session(id) {
        return None;
    }
    let root = root(state).ok()?;
    let _archive = state.history_io.lock().unwrap();
    let group = root.join(id);
    (group.join(Kind::Debug.metadata()).is_file() && group.join(id).is_dir()).then_some(group)
}

pub(crate) fn debug_entries(state: &AppState) -> Vec<read::SessionEntry> {
    let Ok(root) = root(state) else {
        return Vec::new();
    };
    let _archive = state.history_io.lock().unwrap();
    let Ok(entries) = list(&root) else {
        return Vec::new();
    };
    entries
        .into_iter()
        .filter_map(|item| {
            let (kind, source) = item.parts().ok()?;
            if kind != Kind::Debug {
                return None;
            }
            let session_dir = root.join(source).join(source);
            if !session_dir.is_dir() {
                return None;
            }
            let info = read::info(&root.join(source), source).unwrap_or_default();
            Some(read::SessionEntry {
                id: source.to_owned(),
                started_at_unix_ms: info["started_at_unix_ms"]
                    .as_u64()
                    .unwrap_or(item.started_at_unix_ms),
                app_version: info["app_version"].as_str().unwrap_or("").to_owned(),
                bytes: dir_bytes(&session_dir),
            })
        })
        .collect()
}

pub(super) fn set_saved(root: &Path, id: &str, saved: bool) -> CmdResult<HistoryEntry> {
    let mut item = entry(root, id)?;
    if item.saved != saved {
        let (kind, source) = item.parts()?;
        let path = root.join(source).join(kind.metadata());
        item.saved = saved;
        write_json(&path, &item)?;
    }
    Ok(item)
}

pub(super) fn remove_item(root: &Path, item: &HistoryEntry) -> CmdResult<()> {
    let (_, id) = item.parts()?;
    fs::remove_dir_all(root.join(id)).map_err(io_error)
}

pub(super) fn remove_original_debug(state: &AppState, item: &HistoryEntry) -> CmdResult<()> {
    let (kind, id) = item.parts()?;
    if kind != Kind::Debug {
        return Ok(());
    }
    if crate::debug::DIARY.status().session.as_deref() == Some(id) {
        return Err(CmdError::other("debug_in_use", "session being written"));
    }
    if let Some(root) = state.debug_dir.lock().unwrap().as_ref() {
        let dir = root.join(id);
        if dir.try_exists().map_err(io_error)? {
            files::verify_target(&dir.join(debug::INFO_FILE), false)?;
            read::delete(root, id).map_err(io_error)?;
        }
    }
    Ok(())
}

pub(crate) fn keep_exported_recording(state: &AppState, id: &str) -> CmdResult<()> {
    if !valid_uuid(id) {
        return Ok(());
    }
    let _archive = state.history_io.lock().unwrap();
    let root = root(state)?;
    let sid = format!("session:{id}");
    if entry(&root, &sid).is_ok() {
        let _ = set_saved(&root, &sid, true)?;
    }
    Ok(())
}

pub(crate) fn remove_debug_archives(
    state: &AppState,
    only: Option<&str>,
    keep: Option<&str>,
) -> CmdResult<()> {
    let _archive = state.history_io.lock().unwrap();
    let root = root(state)?;
    for item in list(&root)? {
        let (kind, id) = item.parts()?;
        if kind == Kind::Debug && only.is_none_or(|wanted| wanted == id) && Some(id) != keep {
            remove_item(&root, &item)?;
        }
    }
    Ok(())
}

    pub(crate) fn mark_debug_saved(state: &AppState, id: &str) -> CmdResult<()> {
    if !debug::valid_session(id) {
        return Ok(());
    }
    let _archive = state.history_io.lock().unwrap();
    let root = root(state)?;
    let id = format!("debug:{id}");
    if entry(&root, &id).is_ok() {
        let _ = set_saved(&root, &id, true)?;
    }
    Ok(())
}
