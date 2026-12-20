//! File access granted by a native dialog and consumed by one operation.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use obd_core::session::{Frame, Session};
use serde::Serialize;
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::{AppState, CmdError, CmdResult, blocking, lock_or_err};

const GRANT_TTL: Duration = Duration::from_secs(120);
const OUTPUT_TYPES: &[&str] = &["csv", "json", "html", "md", "pdf", "png"];

#[derive(Default)]
pub struct FileGrants(VecDeque<(PathBuf, bool, Instant)>);

impl FileGrants {
    fn add(&mut self, path: PathBuf, write: bool) {
        self.0
            .retain(|(old, kind, at)| at.elapsed() < GRANT_TTL && (old != &path || *kind != write));
        if self.0.len() >= 16 {
            self.0.pop_front();
        }
        self.0.push_back((path, write, Instant::now()));
    }

    fn consume(&mut self, path: &Path, write: bool) -> bool {
        self.0.retain(|(_, _, at)| at.elapsed() < GRANT_TTL);
        self.0
            .iter()
            .position(|(p, kind, _)| p == path && *kind == write)
            .and_then(|i| self.0.remove(i))
            .is_some()
    }

    fn contains(&self, path: &Path, write: bool) -> bool {
        self.0
            .iter()
            .any(|(p, kind, at)| p == path && *kind == write && at.elapsed() < GRANT_TTL)
    }
}

/// Refuse UNC, device paths and mapped network drives before any file I/O.
pub fn local_file(path: &str, extensions: &[&str]) -> CmdResult<PathBuf> {
    let p = Path::new(path);
    let ext = p.extension().and_then(|e| e.to_str());
    if !p.is_absolute()
        || !is_local_drive(p)
        || p.components().any(|c| matches!(c, Component::ParentDir))
        || p.file_name().is_none()
        || !ext.is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
        || p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(crate::portable::MARKER))
    {
        return Err(CmdError::other(
            "file_type",
            "invalid local file type or location",
        ));
    }
    Ok(p.to_owned())
}

/// Inspect ancestors from the drive outward so a redirect is rejected
/// before touching a child of that redirect.
pub fn verify_target(path: &Path, allow_missing_file: bool) -> CmdResult<()> {
    let mut ancestors: Vec<_> = path.ancestors().filter(|p| p.is_absolute()).collect();
    ancestors.reverse();
    for ancestor in ancestors {
        let metadata = match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) => metadata,
            Err(e)
                if allow_missing_file
                    && ancestor == path
                    && e.kind() == std::io::ErrorKind::NotFound =>
            {
                continue;
            }
            Err(e) => return Err(CmdError::other("file", e)),
        };
        #[cfg(windows)]
        let reparse_link = {
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                && std::fs::read_link(ancestor).is_ok()
        };
        #[cfg(not(windows))]
        let reparse_link = false;
        if metadata.file_type().is_symlink()
            || reparse_link
            || (ancestor == path && !metadata.is_file())
        {
            return Err(CmdError::other(
                "file_type",
                "select a local file outside linked folders",
            ));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn is_local_drive(path: &Path) -> bool {
    use std::path::Prefix;
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows_sys::Win32::System::WindowsProgramming::DRIVE_REMOTE;

    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // The drive root is a NUL-terminated UTF-16 string.
    let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
    kind > 1
        && kind != DRIVE_REMOTE
        && path
            .components()
            .skip(1)
            .all(|part| !part.as_os_str().to_string_lossy().contains(':'))
}

#[cfg(not(windows))]
fn is_local_drive(_: &Path) -> bool {
    true
}

/// Writes a file so that a failure halfway never destroys what was there:
/// the data goes to an exclusive temporary file beside it, is flushed to the
/// disk and only then replaces the destination with bounded transient retry.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    replace_with(path, |mut file| {
        std::io::Write::write_all(&mut file, data)?;
        file.sync_all()
    })
}

/// Streams into a buffered exclusive temporary file, flushes/syncs it, and
/// atomically replaces `path`.
pub fn write_atomic_with(
    path: &Path,
    write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    write_checked(path, write, || Ok(()))
}

/// Stream without holding the policy lock. Hold it only from the final
/// validation through the atomic rename, including Windows sharing retries.
#[cfg(test)]
pub fn write_export(
    state: &AppState,
    privacy: obd_ai::Privacy,
    path: &Path,
    write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    ExportPolicy {
        expected_privacy: privacy,
        privacy_revision: state
            .privacy_revision
            .load(std::sync::atomic::Ordering::Acquire),
    }
    .write(state, path, write)
}

/// Snapshot from when the UI prepared the bytes, before any picker or rendering.
#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportPolicy {
    pub(crate) expected_privacy: obd_ai::Privacy,
    privacy_revision: u64,
}

impl ExportPolicy {
    pub(crate) fn capture(state: &AppState) -> CmdResult<Self> {
        let privacy = crate::lock_or_err(&state.privacy, "privacy")?;
        Ok(Self {
            expected_privacy: *privacy,
            privacy_revision: state
                .privacy_revision
                .load(std::sync::atomic::Ordering::Acquire),
        })
    }
    #[cfg(test)]
    pub(crate) fn initial(expected_privacy: obd_ai::Privacy) -> Self {
        Self {
            expected_privacy,
            privacy_revision: 0,
        }
    }
    fn lock(self, state: &AppState) -> std::io::Result<std::sync::MutexGuard<'_, obd_ai::Privacy>> {
        let changed = || std::io::Error::other("export settings changed");
        let pending = state.privacy_pending.lock().map_err(|_| changed())?;
        let policy = state.privacy.lock().map_err(|_| changed())?;
        if pending.is_some()
            || *policy != self.expected_privacy
            || self.privacy_revision
                != state
                    .privacy_revision
                    .load(std::sync::atomic::Ordering::Acquire)
            || state.is_demo()
        {
            return Err(changed());
        }
        Ok(policy)
    }

    pub(crate) fn validate(self, state: &AppState) -> std::io::Result<()> {
        self.lock(state).map(drop)
    }

    pub(crate) fn write(
        self,
        state: &AppState,
        path: &Path,
        write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.validate(state)?;
        let mut publication = None;
        write_checked(path, write, || {
            publication = Some(self.lock(state)?);
            Ok(())
        })
    }
}

fn write_checked(
    path: &Path,
    write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> std::io::Result<()>,
    check: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<()> {
    replace_with(path, |file| {
        let mut writer = std::io::BufWriter::new(file);
        write(&mut writer)?;
        std::io::Write::flush(&mut writer)?;
        writer.get_ref().sync_all()?;
        check()
    })
}

/// Same as [`write_atomic`] for a file that already exists elsewhere (copied).
#[cfg(test)]
pub fn copy_atomic(from: &Path, path: &Path) -> std::io::Result<()> {
    let mut source = std::fs::File::open(from)?;
    replace_with(path, |mut file| {
        std::io::copy(&mut source, &mut file)?;
        file.sync_all()
    })
}

fn replace_with(
    path: &Path,
    fill: impl FnOnce(std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    obd_ai::replace_file_with(path, fill)
}

/// Removes temporary files (`*.tmp`) left beside the real ones when the
/// program was closed in the middle of a save. Only files untouched for an
/// hour go, so a save in progress is never hit; looks `depth` folders down.
pub fn sweep_temp(dir: &Path, depth: u8) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if depth > 0 {
                sweep_temp(&path, depth - 1);
            }
        } else if kind.is_file()
            && path.extension().is_some_and(|e| e == "tmp")
            && entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(3600))
        {
            let _ = std::fs::remove_file(&path);
        }
    }
}

pub fn read_grant(state: &AppState, path: &str) -> CmdResult<PathBuf> {
    let p = local_file(path, &["json"])?;
    let granted = lock_or_err(&state.file_grants, "file_grants")?.consume(&p, false);
    check_recording_grant(p, granted)
}

/// Inspect the selected file's identity before asking who owns it. The final
/// action still consumes the original grant and validates the file again.
pub fn inspect_recording_grant(state: &AppState, path: &str) -> CmdResult<PathBuf> {
    let p = local_file(path, &["json"])?;
    let granted = lock_or_err(&state.file_grants, "file_grants")?.contains(&p, false);
    check_recording_grant(p, granted)
}

fn check_recording_grant(p: PathBuf, granted: bool) -> CmdResult<PathBuf> {
    if granted {
        Ok(p)
    } else {
        Err(CmdError::other("file", "select a recording to open"))
    }
}

pub fn write_grant(state: &AppState, path: &str, extensions: &[&str]) -> CmdResult<PathBuf> {
    let p = local_file(path, extensions)?;
    if lock_or_err(&state.file_grants, "file_grants")?.consume(&p, true) {
        verify_target(&p, true)?;
        Ok(p)
    } else {
        Err(CmdError::other("file", "select a destination to save"))
    }
}

#[tauri::command]
pub async fn pick_recording(app: AppHandle, window: WebviewWindow) -> CmdResult<Option<String>> {
    blocking(move || {
        let selection = app
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter("JSON", &["json"])
            .blocking_pick_file();
        grant_selection(&app, selection, false, &["json"])
    })
    .await
}

fn allowed_export_extension(name: &str) -> CmdResult<String> {
    let path = Path::new(name);
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|e| OUTPUT_TYPES.contains(&e.as_str()))
        .ok_or_else(|| CmdError::other("file_type", "invalid export extension"))?;
    if path.components().count() != 1 || path.file_name().is_none() || name.contains(':') {
        return Err(CmdError::other("file_type", "invalid export name"));
    }
    Ok(extension)
}

#[tauri::command]
pub async fn pick_export(
    app: AppHandle,
    window: WebviewWindow,
    name: String,
) -> CmdResult<Option<String>> {
    let extension = allowed_export_extension(&name)?;
    blocking(move || {
        let selection = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_file_name(name)
            .add_filter(extension.to_ascii_uppercase(), &[extension.as_str()])
            .blocking_save_file();
        grant_selection(&app, selection, true, &[extension.as_str()])
    })
    .await
}

fn grant_selection(
    app: &AppHandle,
    selected: Option<tauri_plugin_dialog::FilePath>,
    write: bool,
    extensions: &[&str],
) -> CmdResult<Option<String>> {
    let Some(selected) = selected else {
        return Ok(None);
    };
    let path = selected
        .into_path()
        .map_err(|e| CmdError::other("file", e))?;
    let path = path
        .to_str()
        .ok_or_else(|| CmdError::other("file_type", "unreadable file name"))?;
    let p = local_file(path, extensions)?;
    lock_or_err(&app.state::<AppState>().file_grants, "file_grants")?.add(p, write);
    Ok(Some(path.into()))
}

#[derive(Default)]
pub struct Transfers {
    next: u64,
    pending: BTreeMap<u64, (Instant, std::vec::IntoIter<Frame>)>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionLoad {
    id: Option<u64>,
    frame_count: usize,
    frame_keys: Vec<String>,
    session: Session,
}

/// Parse in Rust and transfer frames in bounded pages. The renderer can yield
/// between pages. Keep at most two active transfers, expiring abandoned ones.
#[tauri::command]
pub async fn load_session(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> CmdResult<SessionLoad> {
    let path = read_grant(&state, &path)?;
    blocking(move || {
        let state = app.state::<AppState>();
        load_for_window(&state, || crate::read_session(&path))
    })
    .await
}

pub(crate) fn load_for_window(
    state: &AppState,
    load: impl FnOnce() -> CmdResult<Session>,
) -> CmdResult<SessionLoad> {
    let _load = lock_or_err(&state.session_load_io, "session_load_io")?;
    {
        let mut transfers = lock_or_err(&state.transfers, "transfers")?;
        transfers
            .pending
            .retain(|_, (at, _)| at.elapsed() < GRANT_TTL);
        if transfers.pending.len() >= 2 {
            return Err(CmdError::other(
                "file",
                "other recordings are still loading",
            ));
        }
    }
    let mut session = load()?;
    let frame_keys = session
        .reading_keys()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let frames = std::mem::take(&mut session.frames);
    let frame_count = frames.len();
    let id = if frames.is_empty() {
        None
    } else {
        let mut transfers = lock_or_err(&state.transfers, "transfers")?;
        transfers.next += 1;
        let id = transfers.next;
        transfers
            .pending
            .insert(id, (Instant::now(), frames.into_iter()));
        Some(id)
    };
    Ok(SessionLoad {
        id,
        frame_count,
        frame_keys,
        session,
    })
}

#[tauri::command]
pub fn session_page(state: State<'_, AppState>, id: u64) -> CmdResult<Vec<Frame>> {
    let mut transfers = lock_or_err(&state.transfers, "transfers")?;
    transfers
        .pending
        .retain(|_, (at, _)| at.elapsed() < GRANT_TTL);
    let (last_used, frames) = transfers
        .pending
        .get_mut(&id)
        .ok_or_else(|| CmdError::other("file", "recording transfer expired"))?;
    *last_used = Instant::now();
    let mut samples = 0;
    let mut page = Vec::new();
    while page.len() < 2048 && samples < 8192 {
        let Some(frame) = frames.next() else { break };
        samples += frame.sample_count().max(1);
        page.push(frame);
    }
    if frames.len() == 0 {
        transfers.pending.remove(&id);
    }
    Ok(page)
}

#[tauri::command]
pub fn cancel_session_load(state: State<'_, AppState>, id: u64) {
    if let Ok(mut transfers) = state.transfers.lock() {
        transfers.pending.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grant_is_tied_to_its_path_and_operation_and_used_once() {
        let mut grants = FileGrants::default();
        let file = std::env::temp_dir().join("recording.json");
        grants.add(file.clone(), false);
        assert!(!grants.consume(&file, true));
        assert!(!grants.consume(&file.with_extension("csv"), false));
        assert!(grants.consume(&file, false));
        assert!(!grants.consume(&file, false));
    }

    #[test]
    fn atomic_write_replaces_the_file_and_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("obd2-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("gravacao.json");
        write_atomic(&file, b"old").unwrap();
        write_atomic(&file, b"new").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        let source = dir.join("source.bin");
        std::fs::write(&source, b"copied").unwrap();
        copy_atomic(&source, &file).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"copied");
        // A failure keeps the old file and removes the temporary one.
        assert!(copy_atomic(&dir.join("missing"), &file).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"copied");
        let state = AppState::default();
        *state.privacy.lock().unwrap() = obd_ai::Privacy::Full;
        let result = write_export(&state, obd_ai::Privacy::Full, &file, |out| {
            std::io::Write::write_all(out, b"private data")?;
            *state.privacy.lock().unwrap() = obd_ai::Privacy::Private;
            Ok(())
        });
        assert!(result.is_err());
        let policy = ExportPolicy {
            expected_privacy: obd_ai::Privacy::Private,
            privacy_revision: 0,
        };
        let bytes = b"\x89PNG\x00\xff";
        policy
            .write(&state, &file, |out| std::io::Write::write_all(out, bytes))
            .unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        write_atomic(&file, b"copied").unwrap();
        let prepared = ExportPolicy::capture(&state).unwrap();
        state
            .privacy_revision
            .fetch_add(2, std::sync::atomic::Ordering::AcqRel);
        assert!(prepared.write(&state, &file, |_| Ok(())).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"copied");
        for ext in ["csv", "json", "md", "pdf", "png", "html"] {
            let dest = dir.join(format!("interrompido.{ext}"));
            std::fs::write(&dest, b"previous").unwrap();
            let result = write_export(&state, obd_ai::Privacy::Private, &dest, |out| {
                std::io::Write::write_all(out, b"partial")?;
                state
                    .privacy_revision
                    .fetch_add(2, std::sync::atomic::Ordering::AcqRel);
                Ok(())
            });
            assert!(result.is_err());
            // Even a return to the same mode while the picker was open invalidates the UI bytes.
            assert!(
                policy
                    .write(&state, &dest, |_| panic!("stale export"))
                    .is_err()
            );
            assert_eq!(std::fs::read(&dest).unwrap(), b"previous");
            std::fs::remove_file(dest).unwrap();
        }
        assert_eq!(std::fs::read(&file).unwrap(), b"copied");
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(names.len(), 2, "no temporary file left: {names:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn atomic_write_recovers_from_transient_lock_and_preserves_original_on_stream_error() {
        let dir = std::env::temp_dir().join(format!("obd2-m6-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("estado.json");
        write_atomic(&file, b"original").unwrap();

        // Mid-stream write failure keeps original readable and leaves no `.tmp`.
        let err = write_atomic_with(&file, |out| {
            std::io::Write::write_all(out, b"partial")?;
            Err(std::io::Error::other("disk full"))
        })
        .unwrap_err();
        assert!(err.to_string().contains("disk full"));
        assert_eq!(std::fs::read(&file).unwrap(), b"original");

        // Destination as directory fails permanently without leaving `.tmp`.
        let subdir = dir.join("pasta");
        std::fs::create_dir(&subdir).unwrap();
        assert!(write_atomic(&subdir, b"nope").is_err());

        // Transient Windows sharing lock released shortly after allows replacement.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use std::sync::{Arc, Barrier};
            let locked = Arc::new(Barrier::new(2));
            let locked_bg = Arc::clone(&locked);
            let file_bg = file.clone();
            let holder = std::thread::spawn(move || {
                let guard = std::fs::OpenOptions::new()
                    .read(true)
                    .share_mode(0)
                    .open(&file_bg)
                    .unwrap();
                locked_bg.wait();
                std::thread::sleep(Duration::from_millis(30));
                drop(guard);
            });
            locked.wait();
            write_atomic(&file, b"updated").unwrap();
            holder.join().unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), b"updated");
        }

        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|ext| ext == "tmp"))
            .collect();
        assert!(leftovers.is_empty(), "leftover temps: {leftovers:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_temporary_files_are_swept_and_recent_or_real_ones_are_kept() {
        let dir = std::env::temp_dir().join(format!("obd2-sweep-{}", uuid::Uuid::new_v4()));
        let inner = dir.join("pasta");
        std::fs::create_dir_all(&inner).unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(2 * 3600);
        let make = |path: &Path, aged: bool| {
            let file = std::fs::File::create(path).unwrap();
            if aged {
                file.set_modified(old).unwrap();
            }
        };
        make(&dir.join("velho.json.abc.tmp"), true);
        make(&inner.join("velho.abc.tmp"), true);
        make(&dir.join("recente.json.abc.tmp"), false);
        make(&dir.join("gravacao.json"), true);
        sweep_temp(&dir, 1);
        assert!(!dir.join("velho.json.abc.tmp").exists());
        assert!(!inner.join("velho.abc.tmp").exists());
        assert!(dir.join("recente.json.abc.tmp").exists());
        assert!(dir.join("gravacao.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_pdf_destination_accepts_only_pdf_files() {
        let file = std::env::temp_dir().join("report.pdf");
        let path = file.to_str().unwrap();
        assert!(local_file(path, &["pdf"]).is_ok());
        assert!(local_file(path, &["html", "csv"]).is_err());
        assert!(local_file(&path.replace(".pdf", ".exe"), &["pdf"]).is_err());
        assert!(OUTPUT_TYPES.contains(&"pdf"));
    }

    #[test]
    fn a_long_recording_exports_and_reopens_with_its_readings() {
        let dir = std::env::temp_dir().join(format!("obd2-roundtrip-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let session = Session {
            frames: (0..=2700)
                .map(|i| Frame {
                    t_ms: i * 1000 / 3,
                    values: [("rpm", 812.5), ("speed", 36.0)].into(),
                    ..Frame::default()
                })
                .collect(),
            ..Session::default()
        };
        let state = AppState::default();
        for (format, name, first_row) in [
            ("json", "gravacao.json", ""),
            ("csv", "gravacao.csv", "0,812.5,36"),
            ("csv_br", "gravacao-br.csv", "0;812,5;36"),
        ] {
            let path = dir.join(name);
            let text = path.to_str().unwrap();
            let extension = path.extension().unwrap().to_str().unwrap();
            state.file_grants.lock().unwrap().add(path.clone(), true);
            let target = write_grant(&state, text, &[extension]).unwrap();
            crate::write_recording(
                &AppState::default(),
                &session,
                format,
                &target,
                &Default::default(),
                crate::files::ExportPolicy::initial(obd_ai::Privacy::Private),
                true,
            )
            .unwrap();
            if format == "json" {
                state.file_grants.lock().unwrap().add(path.clone(), false);
                let source = read_grant(&state, text).unwrap();
                let opened = crate::read_session(&source).unwrap();
                assert_eq!(opened.frames, session.frames);
                assert_eq!(
                    obd_core::report::RecordingReport::from_session(&opened).duration_s,
                    900.0
                );
                let transfer = load_for_window(&state, || Ok(opened)).unwrap();
                assert!(transfer.id.is_some());
                assert_eq!(transfer.frame_count, 2701);
                assert_eq!(transfer.frame_keys, ["rpm", "speed"]);
            } else {
                let csv = std::fs::read_to_string(target).unwrap();
                assert!(csv.starts_with('\u{feff}'));
                assert_eq!(csv.lines().nth(1), Some(first_row));
                assert_eq!(csv.lines().count(), 2702);
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn allowed_export_extension_is_case_insensitive_and_rejects_invalid_names() {
        assert_eq!(allowed_export_extension("relatorio.CSV").unwrap(), "csv");
        assert_eq!(allowed_export_extension("Export.Pdf").unwrap(), "pdf");
        assert_eq!(allowed_export_extension("sessao.Json").unwrap(), "json");
        assert!(allowed_export_extension("script.exe").is_err());
        assert!(allowed_export_extension("sem_extensao").is_err());
        assert!(allowed_export_extension("../escape.csv").is_err());
    }
}
