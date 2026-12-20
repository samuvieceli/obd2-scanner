//! Writing to the archive: retention, raw sessions, derived files (report and Markdown), diagnostics, debug archives and removal.

use super::*;
use obd_ai::markdown::SCHEMA_VERSION;
use std::borrow::Cow;

pub(crate) fn prune(state: &AppState, root: &Path) -> CmdResult<()> {
    prune_with_protected(state, root, None)
}

pub(crate) fn prune_with_protected(
    state: &AppState,
    root: &Path,
    protected_source_id: Option<&str>,
) -> CmdResult<()> {
    prune_with_limits(
        state,
        root,
        protected_source_id,
        RETENTION_MAX_AGE_MS,
        RETENTION_MAX_BYTES,
    )
}

pub(super) fn prune_with_limits(
    state: &AppState,
    root: &Path,
    protected_source_id: Option<&str>,
    max_age_ms: u64,
    max_bytes: u64,
) -> CmdResult<()> {
    prune_locked(
        state,
        root,
        protected_source_id,
        max_age_ms,
        max_bytes,
        false,
    )
}

fn prune_locked(
    state: &AppState,
    root: &Path,
    protected_source_id: Option<&str>,
    max_age_ms: u64,
    max_bytes: u64,
    lifecycle_held: bool,
) -> CmdResult<()> {
    files::sweep_temp(root, 2);
    sweep_orphan_partial_dirs(root, 2);
    let active_rec = state
        .recorder
        .lock()
        .ok()
        .and_then(|r| r.active_id().map(str::to_owned));
    let held_sources = state.protected_sources.snapshot();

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
            || held_sources.contains(source);
        items.push((item, bytes, protected));
    }

    let cutoff = now_ms().saturating_sub(max_age_ms);
    let mut survivors = Vec::with_capacity(items.len());
    for (item, bytes, protected) in items {
        let ts = item.archived_at_unix_ms.max(item.ended_at_unix_ms);
        if !protected
            && ts < cutoff
            && (item.kind != Kind::Debug
                || remove_original_debug(state, &item, lifecycle_held).is_ok())
            && remove_item(root, &item).is_ok()
        {
            total_bytes = total_bytes.saturating_sub(bytes);
            continue;
        }
        survivors.push((item, bytes, protected));
    }

    if total_bytes > max_bytes {
        let mut removable: Vec<_> = survivors
            .into_iter()
            .filter(|(_, _, protected)| !*protected)
            .collect();
        removable.sort_by_key(|(item, _, _)| item.archived_at_unix_ms.max(item.ended_at_unix_ms));
        for (item, bytes, _) in removable {
            if total_bytes <= max_bytes {
                break;
            }
            if (item.kind != Kind::Debug
                || remove_original_debug(state, &item, lifecycle_held).is_ok())
                && remove_item(root, &item).is_ok()
            {
                total_bytes = total_bytes.saturating_sub(bytes);
            }
        }
    }
    Ok(())
}

/// Passo 1: publish a session once both its metadata and raw recording exist.
#[cfg(test)]
pub(crate) fn archive_session_raw(
    state: &AppState,
    capture: &Capture,
    ended_at_unix_ms: u64,
    duration_ms: u64,
    session: &Session,
    debug_col: Option<&SessionDebugCollector>,
) -> CmdResult<()> {
    let archive = lock_or_err(&state.history_io, "history_io")?;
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
    let mut item = HistoryEntry::new(Kind::Session, capture, ended_at_unix_ms, duration_ms);
    if entry(&root, &item.id).is_ok() {
        return Ok(());
    }
    // The raw file is the commit point. A restart before it exists leaves
    // no visible entry; a restart after it exists has the original owner.
    item.event_summary = Some(EventSummary::from_session(session, None));
    write_json(&folder.join(META_FILE), &item)
        .map_err(|err| io_error(format!("{META_FILE}: {}", err.message)))?;
    write_json(&session_path, &session.file())
        .map_err(|err| io_error(format!("{SESSION_FILE}: {}", err.message)))?;
    crate::debug::saved("history_recording", &session_path);

    if let Some(col) = debug_col {
        let debug_path = folder.join(DEBUG_JSONL_FILE);
        match files::verify_target(&debug_path, true) {
            Ok(()) => {
                if let Err(err) = files::write_atomic_with(&debug_path, |out| {
                    col.write_jsonl(out).map_err(std::io::Error::other)
                }) {
                    eprintln!("history: failed to write {DEBUG_JSONL_FILE}: {err}");
                    if crate::debug::on() {
                        crate::debug::link(
                            "history debug diary write failed",
                            Some(serde_json::json!({ "id": capture.id, "error": err.to_string() })),
                        );
                    }
                }
            }
            Err(err) => {
                eprintln!(
                    "history: refused {DEBUG_JSONL_FILE} target: {}",
                    err.message
                );
            }
        }
    }

    let _ = prune_with_protected(state, &root, Some(&capture.id));
    Ok(())
}

pub(super) fn session_bytes(folder: &Path) -> u64 {
    [SESSION_FILE, DEBUG_JSONL_FILE]
        .iter()
        .filter_map(|name| fs::symlink_metadata(folder.join(name)).ok())
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len())
        .sum()
}

// Older builds wrote the raw file before metadata. Recover only what can
// be inferred from a valid recording in a UUID folder in the local archive.
fn recover_legacy_raw(root: &Path) {
    let Ok(folders) = fs::read_dir(root) else {
        return;
    };
    for folder in folders.flatten() {
        if !folder.file_type().is_ok_and(|ty| ty.is_dir()) {
            continue;
        }
        let name = folder.file_name();
        let Some(source) = name.to_str().filter(|name| valid_uuid(name)) else {
            continue;
        };
        let folder = folder.path();
        let meta = folder.join(META_FILE);
        if !matches!(fs::symlink_metadata(&meta), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        {
            continue;
        }
        let raw = folder.join(SESSION_FILE);
        if files::verify_target(&raw, false).is_err() {
            continue;
        }
        let Ok(session) = crate::read_session(&raw) else {
            continue;
        };
        if is_demo_session(&session) || session.frames.is_empty() {
            continue;
        }
        let capture = Capture {
            id: source.to_owned(),
            vehicle: HistoryVehicle {
                vin: session.vehicle.vin.as_deref().and_then(vin),
                ..HistoryVehicle::default()
            },
            started_at_unix_ms: session.started_at_unix_ms,
        };
        let duration = session.frames.last().map_or(0, |frame| frame.t_ms);
        let mut item = HistoryEntry::new(
            Kind::Session,
            &capture,
            capture.started_at_unix_ms.saturating_add(duration),
            duration,
        );
        item.session_bytes = session_bytes(&folder);
        item.event_summary = Some(EventSummary::from_session(&session, None));
        let _ = write_json(&meta, &item);
    }
}

pub(crate) fn has_raw_recording(state: &AppState, source: &str) -> bool {
    root(state).is_ok_and(|root| entry(&root, &format!("session:{source}")).is_ok())
}

/// Lists sessions in `historico/` whose Passo 2 artifacts are not up to date yet.
pub(crate) fn incomplete_sessions(state: &AppState) -> CmdResult<Vec<String>> {
    let root = root(state)?;
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    recover_legacy_raw(&root);
    Ok(list(&root)?
        .into_iter()
        .filter(|e| e.kind == Kind::Session && !e.derived_ready && e.derived_failure.is_none())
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
    on_step: impl FnMut(u8),
) -> CmdResult<bool> {
    let build = lock_or_err(&state.derived_io, "derived_io")?;
    build_derived_artifacts_locked(
        state,
        &build,
        source_id,
        in_mem_session,
        privacy,
        portuguese,
        on_step,
    )
}

fn build_derived_artifacts_locked(
    state: &AppState,
    _build: &std::sync::MutexGuard<'_, ()>,
    source_id: &str,
    in_mem_session: Option<&Session>,
    privacy: Privacy,
    portuguese: bool,
    mut on_step: impl FnMut(u8),
) -> CmdResult<bool> {
    let root = root(state)?;
    let session_id = format!("session:{source_id}");
    // Hold retention protection under `history_io` before releasing the lock for
    // report/Markdown generation so concurrent age or quota pruning spares this folder.
    let (meta, _pin) = {
        let _archive = lock_or_err(&state.history_io, "history_io")?;
        let meta = entry(&root, &session_id)?;
        let pin = state.protected_sources.hold_owned(source_id);
        (meta, pin)
    };
    let mut failure = DerivedFailure::Report;
    let result = generate_derived(
        state,
        &root,
        source_id,
        &meta,
        in_mem_session,
        privacy,
        portuguese,
        |step| {
            failure = match step {
                3 => DerivedFailure::Markdown,
                4 => DerivedFailure::Metadata,
                _ => failure,
            };
            on_step(step);
        },
    );
    if result.is_err() {
        let _archive = lock_or_err(&state.history_io, "history_io")?;
        if let Ok(mut current) = entry(&root, &session_id)
            && current.revision == meta.revision
        {
            current.derived_ready = false;
            current.derived_failure = Some(failure);
            if write_json(&root.join(source_id).join(META_FILE), &current).is_err() {
                state
                    .postprocess
                    .remember_failure(&session_id, current.revision, failure);
            }
        }
    } else {
        state.postprocess.clear_failure(&session_id);
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn generate_derived(
    state: &AppState,
    root: &Path,
    source_id: &str,
    meta: &HistoryEntry,
    in_mem_session: Option<&Session>,
    privacy: Privacy,
    portuguese: bool,
    mut on_step: impl FnMut(u8),
) -> CmdResult<bool> {
    let folder = root.join(source_id);
    let report_path = folder.join(REPORT_FILE);
    let (session, cached_report, late) = {
        let _archive = lock_or_err(&state.history_io, "history_io")?;
        if entry(root, &meta.id)?.revision != meta.revision {
            return Ok(false);
        }
        let report_fresh = report_is_current(meta) && report_path.exists();
        let cached_report = if report_fresh {
            read_optional_json::<RecordingReport>(&report_path)?
        } else {
            None
        };
        // Keep frames borrowed even when diagnostics arrived after recording.
        let (session, late) = match in_mem_session {
            Some(session) => {
                let late = if cached_report.is_none() {
                    read_optional_json::<Vec<Snapshot>>(&folder.join("diagnostics.json"))?
                } else {
                    None
                };
                (Cow::Borrowed(session), late)
            }
            None => (Cow::Owned(load_from(root, &meta.id)?), None),
        };
        (session, cached_report, late)
    };
    let report_cached = cached_report.is_some();
    let mut report = cached_report.unwrap_or_else(|| RecordingReport::from_session(&session));
    if let Some(snapshots) = late {
        for snap in snapshots {
            crate::recorder::merge_diagnostic_snapshot(&mut report.diagnostics, snap);
        }
    }
    if meta.vehicle.vin.is_some() {
        report.vehicle.vin.clone_from(&meta.vehicle.vin);
    }
    write_derived_with_session(
        state,
        root,
        source_id,
        meta,
        &session,
        &report,
        report_cached,
        privacy,
        portuguese,
        &mut on_step,
    )
}

#[allow(clippy::too_many_arguments)]
fn write_derived_with_session(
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
) -> CmdResult<bool> {
    if is_demo_session(session) || !meta_snapshot.vehicle.can_archive() {
        return Err(not_found());
    }
    let folder = root.join(source_id);
    if !report_cached {
        write_json(&folder.join(REPORT_FILE), report)?;
    }

    let debug_jsonl_path = folder.join(DEBUG_JSONL_FILE);
    let debug_jsonl = files::verify_target(&debug_jsonl_path, false)
        .is_ok()
        .then_some(debug_jsonl_path.as_path());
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
    on_step(3);
    // The existing Markdown stops being eligible before the shared file changes.
    // A crash before publishing the new metadata leaves a pending recording.
    let meta_path = folder.join(META_FILE);
    {
        let _archive = lock_or_err(&state.history_io, "history_io")?;
        let mut current = entry(root, &meta_snapshot.id)?;
        if current.revision != meta_snapshot.revision {
            return Ok(false);
        }
        if current.derived_ready || current.derived_failure.is_some() {
            current.derived_ready = false;
            current.derived_failure = None;
            write_json(&meta_path, &current)?;
        }
    }
    let direct_bytes = write_md_file(&folder.join(DIRECT_MD_FILE), |out| export.write(out))?;
    on_step(4);

    let baseline = SessionBaseline::from_session_report(session, report);
    let event_summary = EventSummary::from_session(session, Some(report));
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    let mut current = entry(root, &meta_snapshot.id)?;
    if current.revision != meta_snapshot.revision {
        return Ok(false);
    }
    current.derived_ready = true;
    current.derived_failure = None;
    current.derived_revision = meta_snapshot.revision;
    current.report_diagnostics_revision = Some(meta_snapshot.diagnostics_revision);
    current.report_calc_version = REPORT_CALC_VERSION;
    current.privacy_rendered = Some(privacy);
    current.portuguese_rendered = Some(portuguese);
    current.markdown_schema_version = Some(SCHEMA_VERSION.to_owned());
    current.redaction_revision = REDACTION_REVISION;
    current.session_bytes = session_bytes(&folder);
    current.markdown_sizes = Some(MarkdownSizes {
        direct: direct_bytes,
    });
    current.baseline = Some(baseline);
    current.event_summary = Some(event_summary);
    write_json(&meta_path, &current)?;
    let _ = prune_with_protected(state, root, Some(source_id));
    Ok(true)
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

fn analysis_is_current(meta: &HistoryEntry, privacy: Privacy, portuguese: bool) -> bool {
    meta.derived_ready
        && meta.redaction_revision == REDACTION_REVISION
        && report_is_current(meta)
        && meta.derived_revision == meta.revision
        && meta.privacy_rendered == Some(privacy)
        && meta.portuguese_rendered == Some(portuguese)
        && meta.markdown_schema_version.as_deref() == Some(SCHEMA_VERSION)
}

/// Resolves the current analysis and consumes it before another writer or
/// change to the recording can replace the validated contents.
pub(super) fn with_fresh_analysis<T>(
    state: &AppState,
    id: &str,
    portuguese: bool,
    consume: impl FnOnce(&Path, &Path, Privacy) -> CmdResult<T>,
) -> CmdResult<T> {
    with_fresh_analysis_pinned(state, id, portuguese, consume).map(|(value, _pin)| value)
}

/// Like [`with_fresh_analysis`], returning the retention hold so external
/// exports can keep the source protected after releasing `history_io` until
/// `keep_after_export` runs.
pub(super) fn with_fresh_analysis_pinned<T>(
    state: &AppState,
    id: &str,
    portuguese: bool,
    consume: impl FnOnce(&Path, &Path, Privacy) -> CmdResult<T>,
) -> CmdResult<(T, OwnedSourceGuard)> {
    with_fresh_analysis_pinned_with_step(state, id, portuguese, |_| {}, consume)
}

pub(super) fn with_fresh_analysis_pinned_with_step<T>(
    state: &AppState,
    id: &str,
    portuguese: bool,
    on_step: impl FnMut(u8),
    consume: impl FnOnce(&Path, &Path, Privacy) -> CmdResult<T>,
) -> CmdResult<(T, OwnedSourceGuard)> {
    let build = lock_or_err(&state.derived_io, "derived_io")?;
    let privacy = state.privacy();
    let root = root(state)?;
    let (kind, source_id) = parts(id)?;
    if kind != Kind::Session {
        return Err(not_found());
    }
    let path = root.join(source_id).join(DIRECT_MD_FILE);
    let mut archive = lock_or_err(&state.history_io, "history_io")?;
    let mut meta = entry(&root, id)?;
    let pin = state.protected_sources.hold_owned(source_id);
    if !analysis_is_current(&meta, privacy, portuguese) || !path.exists() {
        drop(archive);
        if !build_derived_artifacts_locked(
            state, &build, source_id, None, privacy, portuguese, on_step,
        )? {
            return Err(io_error("recording changed during processing"));
        }
        archive = lock_or_err(&state.history_io, "history_io")?;
        meta = entry(&root, id)?;
    }
    let active_privacy = state.privacy();
    if active_privacy != privacy || !analysis_is_current(&meta, privacy, portuguese) {
        return Err(io_error("recording changed during processing"));
    }
    files::verify_target(&path, false)?;
    let result = consume(&root, &path, privacy)?;
    drop(archive);
    if state.privacy() != privacy {
        return Err(io_error("privacy changed while reading"));
    }
    Ok((result, pin))
}

/// Store diagnostics received after recording closed, increment revision, and mark derived stale.
#[cfg(test)]
pub(crate) fn append_diagnostics(
    state: &AppState,
    id: &str,
    snap: Snapshot,
    attached: bool,
) -> CmdResult<bool> {
    let archive = lock_or_err(&state.history_io, "history_io")?;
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
    item.derived_failure = None;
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
            if item.kind == Kind::Session {
                item.revision = item.revision.saturating_add(1);
                item.derived_ready = false;
                item.derived_failure = None;
            }
            let (kind, source) = item.parts()?;
            write_json(&root.join(source).join(kind.metadata()), &item)?;
        }
        ids.push(item.id);
    }
    Ok(ids)
}

pub(crate) fn load_recording(state: &AppState, id: &str) -> CmdResult<Session> {
    let _archive = lock_or_err(&state.history_io, "history_io")?;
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
    overlay_diagnostics(&mut session, &folder.join("diagnostics.json"), &entry)?;
    Ok(session)
}

fn overlay_diagnostics(session: &mut Session, path: &Path, entry: &HistoryEntry) -> CmdResult<()> {
    if let Some(snapshots) = read_optional_json::<Vec<Snapshot>>(path)? {
        for snap in snapshots {
            crate::recorder::merge_diagnostic_snapshot(&mut session.diagnostics, snap);
        }
    }
    if entry.vehicle.vin.is_some() {
        session.vehicle.vin.clone_from(&entry.vehicle.vin);
    }
    Ok(())
}

/// Check a staged prefix after a crash, or the entire file before publication
/// and before deleting a duplicate. Memory use is independent of diary size.
fn verify_copy(original: &Path, copy: &Path, partial: bool) -> CmdResult<()> {
    use std::io::Read;
    files::verify_target(original, false)?;
    files::verify_target(copy, false)?;
    let mut a = File::open(original).map_err(io_error)?;
    let mut b = File::open(copy).map_err(io_error)?;
    let mut x = [0; 16384];
    let mut y = [0; 16384];
    loop {
        let n = b.read(&mut y).map_err(io_error)?;
        if n == 0 && (partial || a.read(&mut x).map_err(io_error)? == 0) {
            return Ok(());
        }
        if n == 0 || a.read_exact(&mut x[..n]).is_err() || x[..n] != y[..n] {
            return Err(io_error("diary copies differ"));
        }
    }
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
    let source = lock_or_err(&state.debug_dir, "debug_dir")?
        .clone()
        .ok_or_else(|| io_error("no debug folder"))?;
    let source_dir = read::session_dir(&source, id).map_err(io_error)?;
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    let root = root(state)?;
    let group = root.join(id);
    let dest = group.join(id);
    let owner_file = source_dir.join(obd_ai::debug::writer::Recorder::OWNER_FILE);
    let owner: HistoryVehicle = read_json(&owner_file)?;
    let vehicle = vehicle.normalized();
    if owner.demo
        || owner.identified_profile_id().is_none()
        || !owner.belongs_to(&vehicle)
        || owner.normalized().vin != vehicle.vin
    {
        return Err(io_error("diary owner mismatch"));
    }
    let mut sources = read::checked_event_files(&source_dir).map_err(io_error)?;
    let info_path = source_dir.join(debug::INFO_FILE);
    if info_path.try_exists().map_err(io_error)? {
        sources.push(info_path.clone());
    }
    if fs::read_dir(&source_dir)
        .map_err(io_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(io_error)?
        .len()
        != sources.len() + 1
    {
        return Err(io_error("unexpected diary files"));
    }
    let meta = group.join(Kind::Debug.metadata());
    let published = meta.try_exists().map_err(io_error)?;
    let start = |path: &Path| -> CmdResult<u64> {
        read_json::<serde_json::Value>(path)?["started_at_unix_ms"]
            .as_u64()
            .ok_or_else(|| io_error("invalid diary start time"))
    };
    let started_at_unix_ms = if published {
        let existing = entry(&root, &format!("debug:{id}"))?;
        if !existing.vehicle.belongs_to(&vehicle) || existing.vehicle.vin != vehicle.vin {
            return Err(io_error("archived diary owner mismatch"));
        }
        let archived_start = start(&dest.join(debug::INFO_FILE))?;
        if archived_start != existing.started_at_unix_ms {
            return Err(io_error("archived diary date mismatch"));
        }
        archived_start
    } else {
        start(&info_path)?
    };

    if !published && !dest.try_exists().map_err(io_error)? {
        fs::create_dir_all(&group).map_err(io_error)?;
        files::verify_target(&meta, true)?;
        let stage = group.join(".copy");
        if stage.try_exists().map_err(io_error)? {
            // Reuse only proven prefixes of the intact source, never discard
            // unknown or divergent files from an earlier attempt.
            for file in fs::read_dir(&stage).map_err(io_error)? {
                let file = file.map_err(io_error)?;
                let original = source_dir.join(file.file_name());
                if !sources.contains(&original) {
                    return Err(io_error("unknown staged diary file"));
                }
                verify_copy(&original, &file.path(), true)?;
                fs::remove_file(file.path()).map_err(io_error)?;
            }
            fs::remove_dir(&stage).map_err(io_error)?;
        }
        fs::create_dir(&stage).map_err(io_error)?;
        for file in &sources {
            files::verify_target(file, false)?;
            let target = stage.join(file.file_name().ok_or_else(not_found)?);
            let mut out = File::create_new(&target).map_err(io_error)?;
            std::io::copy(&mut File::open(file).map_err(io_error)?, &mut out).map_err(io_error)?;
            out.sync_all().map_err(io_error)?;
            drop(out);
            verify_copy(file, &target, false)?;
        }
        fs::rename(&stage, &dest).map_err(io_error)?;
    }
    for file in &sources {
        verify_copy(
            file,
            &dest.join(file.file_name().ok_or_else(not_found)?),
            false,
        )?;
    }
    if !published {
        let count = fs::read_dir(&dest)
            .map_err(io_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(io_error)?
            .len();
        if count != sources.len() {
            return Err(io_error("incomplete diary source"));
        }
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
        write_json(&meta, &item)?;
    }
    // Keep the owner until the last data file has gone. A retry after
    // publication checks all remaining bytes and preserves pins and metadata.
    for file in sources {
        fs::remove_file(file).map_err(io_error)?;
    }
    fs::remove_file(owner_file).map_err(io_error)?;
    fs::remove_dir(&source_dir).map_err(io_error)?;
    // Both stop_session and crash recovery hold DEADLINE before history_io.
    prune_locked(
        state,
        &root,
        Some(id),
        RETENTION_MAX_AGE_MS,
        RETENTION_MAX_BYTES,
        true,
    )
}

pub(crate) fn has_debug_archive(state: &AppState, id: &str) -> CmdResult<bool> {
    if !debug::valid_session(id) {
        return Ok(false);
    }
    let root = root(state)?;
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    root.join(id)
        .join(Kind::Debug.metadata())
        .try_exists()
        .map_err(io_error)
}

pub(crate) fn debug_session_root_pinned(
    state: &AppState,
    id: &str,
) -> Option<(PathBuf, OwnedSourceGuard)> {
    if !debug::valid_session(id) {
        return None;
    }
    let root = root(state).ok()?;
    let _archive = lock_or_err(&state.history_io, "history_io").ok()?;
    let group = root.join(id);
    if group.join(Kind::Debug.metadata()).is_file() && group.join(id).is_dir() {
        let pin = state.protected_sources.hold_owned(id);
        Some((group, pin))
    } else {
        None
    }
}

pub(crate) fn debug_entries(state: &AppState) -> Vec<read::SessionEntry> {
    let Ok(root) = root(state) else {
        return Vec::new();
    };
    let Ok(_archive) = state.history_io.lock() else {
        return Vec::new();
    };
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

pub(super) fn remove_original_debug(
    state: &AppState,
    item: &HistoryEntry,
    lifecycle_held: bool,
) -> CmdResult<()> {
    let (kind, id) = item.parts()?;
    if kind != Kind::Debug {
        return Ok(());
    }
    let root = lock_or_err(&state.debug_dir, "debug_dir")?.clone();
    if let Some(root) = root.as_ref() {
        let dir = root.join(id);
        if dir.try_exists().map_err(io_error)? {
            // Only deletion of an existing original needs the writer lock.
            // Never block in the reverse order history_io -> DEADLINE.
            let _guard = if lifecycle_held {
                None
            } else {
                Some(crate::debug::try_diary_lifecycle()?)
            };
            if crate::debug::DIARY.status().session.as_deref() == Some(id) {
                return Err(CmdError::other("debug_in_use", "session being written"));
            }
            if dir
                .join(obd_ai::debug::writer::Recorder::OWNER_FILE)
                .try_exists()
                .map_err(io_error)?
            {
                return Err(io_error("diary recovery pending"));
            }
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
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    let root = root(state).map_err(keep_failed)?;
    let sid = format!("session:{id}");
    keep_after_export(&root, &sid)
}

pub(crate) fn remove_debug_archives(
    state: &AppState,
    only: Option<&str>,
    keep: Option<&str>,
) -> CmdResult<()> {
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    let root = root(state)?;
    if !root.try_exists().map_err(io_error)? {
        return Ok(());
    }
    let source = lock_or_err(&state.debug_dir, "debug_dir")?.clone();
    let mut selected = Vec::new();
    for group in fs::read_dir(&root).map_err(io_error)? {
        let group = group.map_err(io_error)?;
        let name = group.file_name();
        let Some(id) = name.to_str().filter(|id| debug::valid_session(id)) else {
            continue;
        };
        if only.is_some_and(|wanted| wanted != id) || Some(id) == keep {
            continue;
        }
        // A staged group or a duplicate may be the only copy with an owner.
        // Never let delete-all erase its source while recovery is unresolved.
        if let Some(root) = &source
            && root.join(id).try_exists().map_err(io_error)?
        {
            return Err(io_error("diary recovery pending"));
        }
        selected.push(entry(&root, &format!("debug:{id}"))?);
    }
    for item in selected {
        remove_item(&root, &item)?;
    }
    Ok(())
}

pub(crate) fn mark_debug_saved(state: &AppState, id: &str, from_archive: bool) -> CmdResult<()> {
    if !debug::valid_session(id) {
        return Ok(());
    }
    let _archive = lock_or_err(&state.history_io, "history_io")?;
    let root = match root(state) {
        Ok(root) => root,
        Err(_) if !from_archive => return Ok(()),
        Err(err) => return Err(keep_failed(err)),
    };
    let hid = format!("debug:{id}");
    keep_after_export(&root, &hid)
}
