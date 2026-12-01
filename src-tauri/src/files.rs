//! File access granted by a native dialog and consumed by one operation.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use obd_core::session::{Frame, Session};
use serde::Serialize;
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::{AppState, CmdError, CmdResult, blocking};

const GRANT_TTL: Duration = Duration::from_secs(120);
const OUTPUT_TYPES: &[&str] = &["csv", "json", "html", "pdf", "png", "zip"];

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

pub fn read_grant(state: &AppState, path: &str, allow_blackbox: bool) -> CmdResult<PathBuf> {
    let p = local_file(path, &["json"])?;
    let granted = state.file_grants.lock().unwrap().consume(&p, false);
    if granted
        || (allow_blackbox
            && state
                .blackbox
                .lock()
                .unwrap()
                .dir
                .as_deref()
                .is_some_and(|dir| crate::blackbox::owns_recording(dir, &p)))
    {
        Ok(p)
    } else {
        Err(CmdError::other("file", "select a recording to open"))
    }
}

pub fn write_grant(state: &AppState, path: &str, extensions: &[&str]) -> CmdResult<PathBuf> {
    let p = local_file(path, extensions)?;
    if state.file_grants.lock().unwrap().consume(&p, true) {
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

#[tauri::command]
pub async fn pick_export(
    app: AppHandle,
    window: WebviewWindow,
    name: String,
) -> CmdResult<Option<String>> {
    let path = Path::new(&name);
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| OUTPUT_TYPES.contains(e))
        .ok_or_else(|| CmdError::other("file_type", "invalid export extension"))?
        .to_owned();
    if path.components().count() != 1 || path.file_name().is_none() || name.contains(':') {
        return Err(CmdError::other("file_type", "invalid export name"));
    }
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
    app.state::<AppState>()
        .file_grants
        .lock()
        .unwrap()
        .add(p, write);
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
    let path = read_grant(&state, &path, true)?;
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
    let _load = state.session_load_io.lock().unwrap();
    {
        let mut transfers = state.transfers.lock().unwrap();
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
        let mut transfers = state.transfers.lock().unwrap();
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
    let mut transfers = state.transfers.lock().unwrap();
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
        samples += frame.values.len();
        page.push(frame);
    }
    if frames.len() == 0 {
        transfers.pending.remove(&id);
    }
    Ok(page)
}

#[tauri::command]
pub fn cancel_session_load(state: State<'_, AppState>, id: u64) {
    state.transfers.lock().unwrap().pending.remove(&id);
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
    fn a_pdf_destination_accepts_only_pdf_files() {
        let file = std::env::temp_dir().join("report.pdf");
        let path = file.to_str().unwrap();
        assert!(local_file(path, &["pdf"]).is_ok());
        assert!(local_file(path, &["html", "csv"]).is_err());
        assert!(local_file(&path.replace(".pdf", ".exe"), &["pdf"]).is_err());
        assert!(OUTPUT_TYPES.contains(&"pdf"));
    }
}
