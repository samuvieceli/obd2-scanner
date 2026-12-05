//! Access for an AI assistant (Claude Desktop), on the program side.
//!
//! Claude Desktop starts this same program as
//! `"OBD2 Scanner.exe" --mcp --dir "<AI folder>"`: then no window opens and
//! the program only answers the AI's questions through its input and output
//! (see `obd_ai::mcp`), reading the encrypted copy of the recordings. No
//! network port, no connection to the car.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use obd_ai::crypto::SystemProtector;
use obd_ai::log::Access;
use obd_ai::mcp::Server;
use obd_ai::store::Source;
use obd_ai::{Config, Entry, Error, Privacy, Scope, Store, saved};
use obd_core::report::RecordingReport;
use obd_core::session::Session;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager, State};

use crate::{AppState, CmdError, CmdResult, blocking};

/// When the program was started by the AI (`--mcp --dir <folder>`), answers
/// it until it closes and returns the exit code; `None` for a normal start.
pub fn server_mode() -> Option<i32> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // Started by the uninstaller just before it deletes the program.
    if args.len() == 1 && args[0] == "--remove-claude" {
        remove_from_all_claude();
        return Some(0);
    }
    if args.first().is_none_or(|a| a != "--mcp") {
        return None;
    }
    let Some(dir) = folder_arg(&args[1..]) else {
        eprintln!("usage: --mcp --dir <AI folder>");
        return Some(2);
    };
    let stdin = std::io::stdin().lock();
    let stdout = std::io::stdout().lock();
    Some(
        match Server::new(&dir, &SystemProtector).serve(stdin, stdout) {
            Ok(()) => 0,
            Err(_) => 1,
        },
    )
}

/// The folder after `--dir`: only a full local path (no `\\server\share`).
fn folder_arg(rest: &[OsString]) -> Option<PathBuf> {
    match rest {
        [flag, dir] if flag == "--dir" => {
            let p = PathBuf::from(dir);
            let text = p.to_string_lossy();
            let network = text.starts_with("\\\\") || text.starts_with("//");
            (p.is_absolute() && !network).then_some(p)
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Program side: the settings screen and the copies of the recordings.
// ---------------------------------------------------------------------------

static CONSENT_GENERATION: AtomicU64 = AtomicU64::new(0);
static REMOVAL_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Name of the entry in Claude Desktop's settings.
const SERVER_NAME: &str = "obd2-scanner";

fn store_error(e: Error) -> CmdError {
    let code = match e {
        Error::KeyUnreadable => "ai_key",
        Error::NotFound => "ai_not_found",
        Error::Damaged => "ai_damaged",
        _ => "ai_folder",
    };
    CmdError::other(code, e)
}

/// The AI folder, or an error when the program has no data folder.
fn folder(state: &AppState) -> CmdResult<PathBuf> {
    state
        .ai_dir
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| CmdError::other("ai_folder", "no data folder"))
}

fn access_lock(dir: &Path, create_folder: bool) -> CmdResult<std::fs::File> {
    if create_folder {
        std::fs::create_dir_all(dir).map_err(|e| store_error(e.into()))?;
    }
    Store::lock(dir).map_err(store_error)
}

fn saved_item(entry: crate::history::HistoryEntry) -> Option<saved::LocalItem> {
    use crate::history::Kind;
    Some(saved::LocalItem {
        local_id: entry.id,
        kind: match entry.kind {
            Kind::Recording => saved::Kind::Recording,
            Kind::Report => saved::Kind::Report,
            Kind::Debug => saved::Kind::Debug,
            Kind::Analysis => return None,
        },
        revision: entry.revision,
        started_at_unix_ms: entry.started_at_unix_ms,
        duration_ms: entry.duration_ms,
        frames: 0,
        profile_name: entry.vehicle.profile_name.unwrap_or_default(),
        vin: entry.vehicle.vin,
    })
}

/// Prepares encrypted payloads for saved items whose revision is newer than
/// what is in `store`. Can run without holding `access_lock`.
fn prepare_saved(
    state: &AppState,
    store: &Store,
    config: &Config,
    consent: Option<(&Path, u64)>,
) -> CmdResult<Vec<saved::Prepared>> {
    if !config.enabled || config.scope != Scope::Saved {
        return Ok(Vec::new());
    }
    let mut prepared = Vec::new();
    for mut item in crate::history::saved_items(state)?
        .into_iter()
        .filter_map(saved_item)
    {
        if let Some((dir, generation)) = consent {
            check_consent(dir, generation)?;
        }
        if item.kind == saved::Kind::Debug && !config.debug_sessions {
            continue;
        }
        if saved::has_revision(store, &item).map_err(store_error)? {
            continue;
        }
        let content = match item.kind {
            saved::Kind::Recording => {
                let session = crate::history::load_recording(state, &item.local_id)?;
                item.frames = session.frames.len();
                saved::Content::Recording(session)
            }
            saved::Kind::Report => {
                let session = crate::history::load_recording(state, &item.local_id)?;
                if session.is_demo() {
                    continue;
                }
                saved::Content::Report(
                    serde_json::to_value(RecordingReport::from_session(&session))
                        .map_err(|error| store_error(error.into()))?,
                )
            }
            saved::Kind::Debug => {
                let (root, id) = crate::history::saved_debug_source(state, &item.local_id)?;
                saved::Content::Debug(
                    obd_ai::debug::read::DebugCapture::read(&root, &id).map_err(store_error)?,
                )
            }
        };
        if let Some(entry) = saved::prepare(store, item, content).map_err(store_error)? {
            prepared.push(entry);
        }
    }
    Ok(prepared)
}

/// Called with the writer lock held. The MCP process never opens the
/// original history or the live debug journal in the saved-items scope.
fn sync_saved(state: &AppState, store: &Store, config: &Config) -> CmdResult<()> {
    let prepared = prepare_saved(state, store, config, None)?;
    saved::commit_all(store, prepared).map_err(store_error)
}

pub(crate) fn schedule_saved_sync(app: AppHandle) {
    let generation = consent_generation();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let Ok(dir) = folder(&state) else { return };
        if check_consent(&dir, generation).is_err() {
            return;
        }
        let result = (|| {
            let config = Config::load(&dir);
            if !config.enabled || config.scope != Scope::Saved {
                return Ok(());
            }
            let removal_gen = REMOVAL_GENERATION.load(Ordering::Acquire);
            let store = Store::open_existing(&dir, &SystemProtector).map_err(store_error)?;
            let mut prepared = prepare_saved(&state, &store, &config, Some((&dir, generation)))?;
            if prepared.is_empty() {
                return Ok(());
            }
            let _writer = access_lock(&dir, false)?;
            check_consent(&dir, generation)?;
            let config = Config::load(&dir);
            if !config.enabled || config.scope != Scope::Saved {
                return Ok(());
            }
            if removal_gen != REMOVAL_GENERATION.load(Ordering::Acquire) {
                let current: Vec<_> = crate::history::saved_items(&state)?
                    .into_iter()
                    .filter_map(saved_item)
                    .collect();
                prepared.retain(|p| {
                    current
                        .iter()
                        .any(|i| i.local_id == p.local.local_id && i.kind == p.local.kind)
                });
            }
            if !config.debug_sessions {
                prepared.retain(|p| p.local.kind != saved::Kind::Debug);
            }
            let store = Store::open_existing(&dir, &SystemProtector).map_err(store_error)?;
            saved::commit_all(&store, prepared).map_err(store_error)
        })();
        if let Err(error) = result {
            crate::debug::error(
                "saved AI items could not be synchronized",
                Some(json!({"code": error.code})),
            );
        }
    });
}

/// Serialize revocation and removal of the history entry against saved-item sync.
pub(crate) fn with_saved_removal<T>(
    state: &AppState,
    remove: impl FnOnce(&dyn Fn(&str) -> CmdResult<()>) -> CmdResult<T>,
) -> CmdResult<T> {
    let Ok(dir) = folder(state) else {
        return remove(&|_| Ok(()));
    };
    let _writer = access_lock(&dir, true)?;
    let result = remove(&|id| withdraw_saved(state, id));
    REMOVAL_GENERATION.fetch_add(1, Ordering::Release);
    result
}

fn withdraw_saved(state: &AppState, id: &str) -> CmdResult<()> {
    let Ok(dir) = folder(state) else {
        return Ok(());
    };
    match Store::open_existing(&dir, &SystemProtector) {
        Ok(store) => saved::remove_local(&store, id).map_err(store_error),
        Err(Error::Disabled) => Ok(()),
        Err(error) => Err(store_error(error)),
    }
}

pub fn consent_generation() -> u64 {
    CONSENT_GENERATION.load(Ordering::Acquire)
}

/// The same, on the calling thread (already a background one). Access is
/// checked again under the lock, so a copy waiting while the user pressed
/// "Apagar tudo da IA" is not written afterwards; and only an existing
/// folder is used, never a new key.
pub fn copy_automatic(
    dir: Option<PathBuf>,
    session: &Session,
    owner: &str,
    path: &Path,
    generation: u64,
) -> CmdResult<()> {
    let Some(dir) = dir else { return Ok(()) };
    // Never hand the AI the virtual car's data as if it were a real car's.
    if session.frames.is_empty() || crate::history::is_demo_session(session) {
        return Ok(());
    }
    check_consent(&dir, generation)?;
    let _writer = access_lock(&dir, false)?;
    check_consent(&dir, generation)?;
    if path.is_file() {
        let store = Store::open_existing(&dir, &SystemProtector).map_err(store_error)?;
        store
            .add_for_profile(session, "", Source::Automatic, false, Some(owner))
            .map_err(store_error)?;
    }
    Ok(())
}

/// What the settings screen shows.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AiStatus {
    config: Config,
    recordings: Vec<Entry>,
    /// The key of the folder cannot be opened on this Windows account.
    key_lost: bool,
    /// The list of copies cannot be read (damaged file). Turning access off
    /// and deleting everything still work.
    index_damaged: bool,
    /// A previous cleanup removed the key but left files to remove.
    cleanup_pending: bool,
    /// Copies of saved items (recordings, reports, debug sessions) kept for
    /// the "saved items" scope; they are not in `recordings`.
    saved_copies: usize,
    folder: String,
    /// Text to paste in Claude Desktop's settings.
    claude_snippet: String,
    /// Claude Desktop settings files that already list this program.
    claude_configured: bool,
}

fn status(dir: &Path) -> CmdResult<AiStatus> {
    let config = Config::load(dir);
    // A list that cannot be read must never hide the switch and the delete
    // button (P19): the screen then shows a warning and keeps them.
    let has_key = Store::has_key(dir);
    let (recordings, key_lost, index_damaged, saved_copies) = if has_key {
        match Store::open_existing(dir, &SystemProtector) {
            Ok(store) => {
                let saved = saved::count(&store);
                match store.list() {
                    Ok(list) => (list, false, saved.is_none(), saved.unwrap_or(0)),
                    Err(Error::KeyUnreadable) => (Vec::new(), true, false, 0),
                    Err(_) => (Vec::new(), false, true, saved.unwrap_or(0)),
                }
            }
            Err(Error::KeyUnreadable) => (Vec::new(), true, false, 0),
            Err(_) => (Vec::new(), false, true, 0),
        }
    } else {
        (Vec::new(), false, false, 0)
    };
    let entry = server_entry(dir)?;
    let claude_configured = claude_settings_files()
        .iter()
        .any(|p| read_json(p).is_some_and(|v| v["mcpServers"][SERVER_NAME] == entry));
    Ok(AiStatus {
        config,
        recordings: recordings.into_iter().rev().collect(),
        key_lost,
        index_damaged,
        cleanup_pending: !has_key && Store::has_reset_artifacts(dir),
        saved_copies,
        folder: dir.display().to_string(),
        claude_snippet: serde_json::to_string_pretty(&json!({"mcpServers": {SERVER_NAME: entry}}))
            .unwrap_or_default(),
        claude_configured,
    })
}

/// How Claude Desktop starts the query server: this program with `--mcp`.
fn server_entry(dir: &Path) -> CmdResult<Value> {
    let exe = std::env::current_exe().map_err(|e| CmdError::other("ai_folder", e))?;
    Ok(json!({
        "command": exe.display().to_string(),
        "args": ["--mcp", "--dir", dir.display().to_string()],
    }))
}

#[tauri::command]
pub(crate) async fn ai_status(state: State<'_, AppState>) -> CmdResult<AiStatus> {
    let dir = folder(&state)?;
    blocking(move || status(&dir)).await
}

/// One user action, applied to the current settings under the access lock.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ConfigChange {
    Enabled {
        enabled: bool,
        #[serde(default)]
        warning_accepted: bool,
    },
    Scope {
        scope: Scope,
    },
    Privacy {
        privacy: Privacy,
    },
}

impl ConfigChange {
    fn apply(self, config: &mut Config) -> CmdResult<()> {
        match self {
            Self::Enabled {
                enabled,
                warning_accepted,
            } => {
                if enabled && !warning_accepted {
                    return Err(CmdError::other("ai_warning", "warning not accepted"));
                }
                config.enabled = enabled;
                config.warning_accepted = enabled && warning_accepted;
            }
            Self::Scope { scope } => config.scope = scope,
            Self::Privacy { privacy } => config.privacy = privacy,
        }
        Ok(())
    }
}

/// Saves the settings. Turning access on needs the warning accepted and
/// creates the folder and its key.
#[tauri::command]
pub(crate) async fn ai_set_config(
    app: AppHandle,
    state: State<'_, AppState>,
    change: ConfigChange,
) -> CmdResult<AiStatus> {
    let dir = folder(&state)?;
    blocking(move || {
        let _writer = access_lock(&dir, true)?;
        let previous = Config::load(&dir);
        let mut config = previous.clone();
        change.apply(&mut config)?;
        if config.enabled && !previous.enabled {
            if !Store::has_key(&dir) && Store::has_reset_artifacts(&dir) {
                return Err(CmdError::other(
                    "ai_folder",
                    "complete the cleanup before enabling AI access",
                ));
            }
            Store::open(&dir, &SystemProtector).map_err(store_error)?;
        }
        if config.enabled
            && config.scope == Scope::Saved
            && (!previous.enabled || previous.scope != Scope::Saved)
        {
            let store = Store::open_existing(&dir, &SystemProtector).map_err(store_error)?;
            sync_saved(&app.state::<AppState>(), &store, &config)?;
        }
        config.save(&dir).map_err(store_error)?;
        if config.enabled != previous.enabled {
            CONSENT_GENERATION.fetch_add(1, Ordering::Release);
        }
        if config.privacy != previous.privacy {
            crate::debug::privacy_changed(config.privacy);
        }
        status(&dir)
    })
    .await
}

/// Lets the AI also read the debug mode sessions (Settings → Debug mode).
#[tauri::command]
pub(crate) async fn ai_set_debug_sessions(
    app: AppHandle,
    state: State<'_, AppState>,
    on: bool,
) -> CmdResult<()> {
    let dir = folder(&state)?;
    blocking(move || {
        let _writer = access_lock(&dir, true)?;
        let mut config = Config::load(&dir);
        config.debug_sessions = on;
        if on && config.enabled && config.scope == Scope::Saved {
            let store = Store::open_existing(&dir, &SystemProtector).map_err(store_error)?;
            sync_saved(&app.state::<AppState>(), &store, &config)?;
        }
        config.save(&dir).map_err(store_error)
    })
    .await
}

/// Adding recordings by hand only while access is on.
fn enabled(dir: &Path) -> CmdResult<()> {
    if Config::load(dir).enabled {
        Ok(())
    } else {
        Err(CmdError::other("ai_off", "AI access is off"))
    }
}

fn with_store<T>(dir: &Path, f: impl FnOnce(&Store) -> obd_ai::Result<T>) -> CmdResult<T> {
    let _writer = access_lock(dir, false)?;
    let store = Store::open_existing(dir, &SystemProtector).map_err(store_error)?;
    f(&store).map_err(store_error)
}

fn check_consent(dir: &Path, generation: u64) -> CmdResult<()> {
    if generation != consent_generation() {
        return Err(CmdError::other("ai_off", "AI access changed"));
    }
    enabled(dir)
}

fn copy_import(
    dir: &Path,
    generation: u64,
    session: &Session,
    label: &str,
    owner: &crate::history::HistoryVehicle,
) -> CmdResult<()> {
    let _writer = access_lock(dir, false)?;
    check_consent(dir, generation)?;
    let store = Store::open_existing(dir, &SystemProtector).map_err(store_error)?;
    if crate::history::is_demo_session(session) {
        return Err(CmdError::other(
            "ai_demo",
            "demo recordings stay out of the AI folder",
        ));
    }
    if !owner.owns_import(session) {
        return Err(CmdError::other("file", "recording has no matching owner"));
    }
    store
        .add_for_profile(
            session,
            label,
            Source::Imported,
            true,
            owner.identified_profile_id(),
        )
        .map_err(store_error)?;
    Ok(())
}

/// Adds a recording file (JSON) the user picked, marked for the AI.
#[tauri::command]
pub(crate) async fn ai_add_file(
    state: State<'_, AppState>,
    path: String,
    vehicle: crate::history::HistoryVehicle,
) -> CmdResult<AiStatus> {
    if state
        .adapter
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|adapter| adapter.transport.starts_with("Demo"))
    {
        return Err(CmdError::other(
            "ai_demo",
            "recordings cannot be copied during a demo",
        ));
    }
    let dir = folder(&state)?;
    let path = crate::files::read_grant(&state, &path, false)?;
    let generation = consent_generation();
    blocking(move || {
        check_consent(&dir, generation)?;
        let session = crate::read_session(&path)?;
        let label = path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        copy_import(&dir, generation, &session, &label, &vehicle)?;
        status(&dir)
    })
    .await
}

/// Copies the black box recordings into the folder (not marked). Returns
/// how many were new.
#[tauri::command]
pub(crate) async fn ai_import_automatic(state: State<'_, AppState>) -> CmdResult<usize> {
    if state
        .adapter
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|adapter| adapter.transport.starts_with("Demo"))
    {
        return Err(CmdError::other(
            "ai_demo",
            "recordings cannot be copied during a demo",
        ));
    }
    let dir = folder(&state)?;
    let generation = consent_generation();
    let auto_dir = state.blackbox.lock().unwrap().dir.clone();
    blocking(move || {
        let Some(auto_dir) = auto_dir else {
            return Ok(0);
        };
        let files: Vec<PathBuf> = std::fs::read_dir(&auto_dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.extension().is_some_and(|x| x == "json")
                            && p.file_name()
                                .is_some_and(|n| n.to_string_lossy().starts_with("falha-"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        check_consent(&dir, generation)?;
        let before = with_store(&dir, |s| s.list())?.len();
        let mut failed = None;
        for p in files {
            if let Some(owner) = p
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(crate::blackbox::owner_of)
                && let Ok(session) = crate::read_session(&p)
                && let Err(error) =
                    copy_automatic(Some(dir.clone()), &session, &owner, &p, generation)
            {
                failed = Some(error);
            }
        }
        check_consent(&dir, generation)?;
        let after = with_store(&dir, |s| s.list())?.len();
        match failed {
            Some(error) if after == before => Err(error),
            _ => Ok(after.saturating_sub(before)),
        }
    })
    .await
}

#[tauri::command]
pub(crate) async fn ai_remove_profile_data(
    app: AppHandle,
    state: State<'_, AppState>,
    vehicle: crate::history::HistoryVehicle,
) -> CmdResult<()> {
    let owner = vehicle
        .identified_profile_id()
        .ok_or_else(|| CmdError::other("file", "missing vehicle profile"))?
        .to_owned();
    let dir = folder(&state).ok();
    blocking(move || {
        let state = app.state::<AppState>();
        {
            let _archive = state.history_io.lock().unwrap();
            state
                .recorder
                .lock()
                .unwrap()
                .remove_profile_backups(&vehicle)?;
        }
        let Some(dir) = dir else { return Ok(()) };
        let _writer = access_lock(&dir, true)?;
        match Store::open_existing(&dir, &SystemProtector) {
            Ok(store) => store
                .remove_profile(&owner, vehicle.vin.as_deref())
                .map_err(store_error),
            Err(Error::Disabled) => Ok(()),
            Err(error) => Err(store_error(error)),
        }
    })
    .await
}

#[tauri::command]
pub(crate) async fn ai_rename_profile(
    app: AppHandle,
    vehicle: crate::history::HistoryVehicle,
) -> CmdResult<()> {
    let vehicle = vehicle.normalized();
    let name = vehicle
        .profile_name
        .as_deref()
        .filter(|name| !name.is_empty() && name.chars().count() <= 40)
        .ok_or_else(|| CmdError::other("file", "missing profile name"))?;
    if vehicle.identified_profile_id().is_none() || vehicle.demo {
        return Err(CmdError::other("file", "missing vehicle profile"));
    }
    let name = name.to_owned();
    blocking(move || {
        let state = app.state::<AppState>();
        if state
            .adapter
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|adapter| adapter.transport.starts_with("Demo"))
        {
            return Err(CmdError::other(
                "ai_demo",
                "cannot rename a profile during a demo",
            ));
        }
        let dir = folder(&state).ok();
        let _writer = dir
            .as_deref()
            .map(|dir| access_lock(dir, true))
            .transpose()?;
        let ids = {
            let _archive = state.history_io.lock().unwrap();
            let ids = crate::history::rename_profile(&state, &vehicle)?;
            state.recorder.lock().unwrap().rename_profile(&vehicle);
            ids
        };
        crate::debug::rename_active_vehicle(&state, &vehicle)?;
        if let Some(dir) = dir {
            match Store::open_existing(&dir, &SystemProtector) {
                Ok(store) => saved::rename_profile(&store, &ids, &name).map_err(store_error)?,
                Err(Error::Disabled) => {}
                Err(error) => return Err(store_error(error)),
            }
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn ai_set_marked(
    state: State<'_, AppState>,
    id: String,
    marked: bool,
) -> CmdResult<AiStatus> {
    let dir = folder(&state)?;
    blocking(move || {
        with_store(&dir, |s| s.set_marked(&id, marked))?;
        status(&dir)
    })
    .await
}

/// Removes one copy (the original recording stays where it was).
#[tauri::command]
pub(crate) async fn ai_remove(state: State<'_, AppState>, id: String) -> CmdResult<AiStatus> {
    let dir = folder(&state)?;
    blocking(move || {
        with_store(&dir, |s| s.remove(&id))?;
        status(&dir)
    })
    .await
}

/// Turns access off and deletes every copy and the key (also the way out
/// when the key belongs to another Windows account).
#[tauri::command]
pub(crate) async fn ai_reset(state: State<'_, AppState>) -> CmdResult<AiStatus> {
    let dir = folder(&state)?;
    blocking(move || {
        let _writer = access_lock(&dir, true)?;
        // "Delete everything" (P19): back to the defaults (off, marked,
        // private, no debug sessions), so turning access on again asks every
        // confirmation again, and the access log goes too.
        let config = Config::default();
        config.save(&dir).map_err(store_error)?;
        CONSENT_GENERATION.fetch_add(1, Ordering::Release);
        crate::debug::privacy_changed(config.privacy);
        let copies = Store::reset(&dir);
        let log = obd_ai::log::clear(&dir);
        copies.and(log).map_err(store_error)?;
        status(&dir)
    })
    .await
}

#[tauri::command]
pub(crate) async fn ai_log(state: State<'_, AppState>) -> CmdResult<Vec<Access>> {
    let dir = folder(&state)?;
    blocking(move || Ok(obd_ai::log::read(&dir, 200))).await
}

#[tauri::command]
pub(crate) async fn ai_clear_log(state: State<'_, AppState>) -> CmdResult<()> {
    let dir = folder(&state)?;
    blocking(move || {
        let _writer = access_lock(&dir, true)?;
        obd_ai::log::clear(&dir).map_err(store_error)
    })
    .await
}

/// Where Claude Desktop keeps its settings on Windows, as `(current, old)`
/// folders that exist. Newer packaged versions (Microsoft Store or MSIX
/// installer) read `%LOCALAPPDATA%\Claude-Data\<package>`; the old places
/// are the classic install (`%APPDATA%\Claude`) and the package's own
/// `LocalCache\Roaming\Claude`, which the new versions ignore.
fn claude_settings_dirs(
    appdata: Option<PathBuf>,
    local: Option<PathBuf>,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let packages = |root: PathBuf| -> Vec<PathBuf> {
        std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| is_claude_package(&e.file_name().to_string_lossy()))
            .map(|e| e.path())
            .collect()
    };
    let mut current = Vec::new();
    let mut old = Vec::new();
    if let Some(appdata) = appdata {
        old.push(appdata.join("Claude"));
    }
    if let Some(local) = local {
        current.extend(packages(local.join("Claude-Data")));
        for p in packages(local.join("Packages")) {
            old.push(p.join("LocalCache").join("Roaming").join("Claude"));
        }
    }
    let only_existing =
        |v: Vec<PathBuf>| -> Vec<PathBuf> { v.into_iter().filter(|d| d.is_dir()).collect() };
    (only_existing(current), only_existing(old))
}

/// The settings files Claude Desktop reads now: the new location when it
/// exists, otherwise the old ones.
fn claude_settings_files() -> Vec<PathBuf> {
    let (current, old) = claude_settings_dirs(
        std::env::var_os("APPDATA").map(PathBuf::from),
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
    );
    let dirs = if current.is_empty() { old } else { current };
    dirs.into_iter()
        .map(|d| d.join("claude_desktop_config.json"))
        .collect()
}

/// Every place the entry may have been written (uninstall clean-up).
fn all_claude_settings_files() -> Vec<PathBuf> {
    let (current, old) = claude_settings_dirs(
        std::env::var_os("APPDATA").map(PathBuf::from),
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
    );
    current
        .into_iter()
        .chain(old)
        .map(|d| d.join("claude_desktop_config.json"))
        .collect()
}

/// A Windows package folder of Claude Desktop: `<publisher>.Claude_<id>`
/// (today `AnthropicPBC.Claude_fnn82j28hfe8t`) or `Claude_<id>`. The name
/// before `_` must be exactly `Claude` after the publisher, so other apps
/// with "Claude" in the name (e.g. `Foo.ClaudeHelper_…`) do not count.
fn is_claude_package(folder: &str) -> bool {
    let Some((name, id)) = folder.split_once('_') else {
        return false;
    };
    let app = name.rsplit('.').next().unwrap_or(name);
    !id.is_empty() && app.eq_ignore_ascii_case("Claude")
}

fn read_json(path: &Path) -> Option<Value> {
    parse_settings(&std::fs::read(path).ok()?).ok()
}

/// Claude Desktop's settings as JSON. A file saved by Notepad may start
/// with a byte-order mark, and an empty file means no settings yet.
fn parse_settings(bytes: &[u8]) -> serde_json::Result<Value> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(json!({}));
    }
    serde_json::from_slice(bytes)
}

/// Adds this program to Claude Desktop's settings (only when the user
/// presses the button). The other entries are kept; the old file is kept
/// as `.bak`. A file that is not valid JSON is not touched.
fn add_to_claude(file: &Path, entry: &Value) -> CmdResult<()> {
    let mut v = if file.exists() {
        let text = std::fs::read(file).map_err(|e| CmdError::other("ai_claude", e))?;
        let v = parse_settings(&text).map_err(|e| CmdError::other("ai_claude_damaged", e))?;
        // The backup keeps the file as it was before the first change:
        // pressing the button again does not overwrite it.
        let backup = file.with_extension("json.bak");
        if !backup.exists() {
            std::fs::write(&backup, &text).map_err(|e| CmdError::other("ai_claude", e))?;
        }
        v
    } else {
        json!({})
    };
    let Some(root) = v.as_object_mut() else {
        return Err(CmdError::other("ai_claude_damaged", "not an object"));
    };
    let servers = root.entry("mcpServers").or_insert_with(|| json!({}));
    let Some(servers) = servers.as_object_mut() else {
        return Err(CmdError::other(
            "ai_claude_damaged",
            "mcpServers is not an object",
        ));
    };
    servers.insert(SERVER_NAME.into(), entry.clone());
    let text = serde_json::to_vec_pretty(&v).map_err(|e| CmdError::other("ai_claude", e))?;
    // Whole file or nothing: Claude Desktop never reads half a file.
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, file))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            CmdError::other("ai_claude", e)
        })
}

/// The same path written two ways (`C:/x.exe`, `c:\\X.EXE`) is the same file
/// on Windows.
fn same_path(a: &str, b: &str) -> bool {
    let norm = |p: &str| p.replace('/', "\\").to_lowercase();
    norm(a) == norm(b)
}

/// Takes this program's entry out of Claude Desktop's settings, only when it
/// points to `exe` (an entry of another copy of the program stays). The other
/// entries are kept. Returns whether the file changed; a file that cannot be
/// read as JSON is not touched.
fn remove_from_claude(file: &Path, exe: &str) -> bool {
    let Ok(bytes) = std::fs::read(file) else {
        return false;
    };
    let Ok(mut v) = parse_settings(&bytes) else {
        return false;
    };
    let Some(servers) = v.get_mut("mcpServers").and_then(Value::as_object_mut) else {
        return false;
    };
    let ours = servers
        .get(SERVER_NAME)
        .and_then(|e| e["command"].as_str())
        .is_some_and(|c| same_path(c, exe));
    if !ours {
        return false;
    }
    servers.remove(SERVER_NAME);
    let Ok(text) = serde_json::to_vec_pretty(&v) else {
        return false;
    };
    // Whole file or nothing, like when adding.
    let tmp = file.with_extension("json.tmp");
    let done = std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, file))
        .is_ok();
    if !done {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Uninstall clean-up (`--remove-claude`): so Claude Desktop does not keep
/// pointing to a program that no longer exists. Never fails loudly.
fn remove_from_all_claude() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe = exe.display().to_string();
    for f in all_claude_settings_files() {
        remove_from_claude(&f, &exe);
    }
}

/// Writes the entry in every Claude Desktop settings file found. Error
/// `ai_claude_missing` when Claude Desktop does not seem installed.
#[tauri::command]
pub(crate) async fn ai_setup_claude(state: State<'_, AppState>) -> CmdResult<AiStatus> {
    let dir = folder(&state)?;
    blocking(move || {
        let files = claude_settings_files();
        if files.is_empty() {
            return Err(CmdError::other(
                "ai_claude_missing",
                "Claude Desktop not found",
            ));
        }
        let entry = server_entry(&dir)?;
        for f in &files {
            add_to_claude(f, &entry)?;
        }
        status(&dir)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn a_scope_change_preserves_revocation_and_private_mode() {
        let mut config = Config {
            debug_sessions: true,
            ..Config::default()
        };
        let change: ConfigChange = serde_json::from_value(json!({
            "type": "scope", "scope": "saved", "enabled": true, "privacy": "full"
        }))
        .unwrap();
        change.apply(&mut config).unwrap();
        assert!(!config.enabled);
        assert_eq!(config.privacy, Privacy::Private);
        assert!(config.debug_sessions);
        assert_eq!(config.scope, Scope::Saved);

        let enable: ConfigChange =
            serde_json::from_value(json!({ "type": "enabled", "enabled": true })).unwrap();
        assert!(enable.apply(&mut config).is_err());
        assert!(!config.enabled);
    }

    #[test]
    fn a_damaged_list_still_lets_the_screen_turn_off_and_delete() {
        let d = std::env::temp_dir().join(format!("obd-ai-status-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        Store::open(&d, &SystemProtector).unwrap();
        std::fs::write(d.join("indice.bin"), b"not a sealed list").unwrap();
        let st = status(&d).unwrap();
        assert!(st.index_damaged && !st.key_lost);
        // Turning off only writes the settings; deleting everything works.
        Config::default().save(&d).unwrap();
        Store::reset(&d).unwrap();
        let st = status(&d).unwrap();
        assert!(!st.index_damaged && st.recordings.is_empty());
    }

    #[test]
    fn folder_must_be_a_full_local_path() {
        let full = std::env::temp_dir().join("ia");
        let full = full.to_str().unwrap();
        assert_eq!(
            folder_arg(&args(&["--dir", full])),
            Some(PathBuf::from(full))
        );
        assert_eq!(folder_arg(&args(&["--dir", "ia"])), None);
        assert_eq!(folder_arg(&args(&["--dir", r"\\servidor\ia"])), None);
        assert_eq!(folder_arg(&args(&["--dir"])), None);
        assert_eq!(folder_arg(&args(&["--dir", full, "--extra"])), None);
    }

    #[test]
    fn removing_the_claude_entry_keeps_the_rest() {
        let d = std::env::temp_dir().join(format!("obd-ai-remove-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("claude_desktop_config.json");
        let exe = r"C:\Users\a\AppData\Local\OBD2 Scanner\obd2-scanner.exe";
        let write = |cmd: &str| {
            let text = json!({"theme":"dark","mcpServers":{
                "other":{"command":"o"},
                SERVER_NAME:{"command":cmd,"args":["--mcp"]}}});
            std::fs::write(&f, text.to_string()).unwrap();
        };
        // An entry of another copy of the program stays.
        write(r"D:\portable\OBD2-Scanner.exe");
        assert!(!remove_from_claude(&f, exe));
        assert!(read_json(&f).unwrap()["mcpServers"][SERVER_NAME].is_object());
        // Our entry goes (slashes and letter case do not matter); the rest stays.
        write("c:/users/a/appdata/local/obd2 scanner/OBD2-SCANNER.exe");
        assert!(remove_from_claude(&f, exe));
        let v = read_json(&f).unwrap();
        assert!(v["mcpServers"][SERVER_NAME].is_null());
        assert_eq!(v["mcpServers"]["other"]["command"], "o");
        assert_eq!(v["theme"], "dark");
        // Nothing left to remove, damaged or missing files: no change, no error.
        assert!(!remove_from_claude(&f, exe));
        std::fs::write(&f, "not json").unwrap();
        assert!(!remove_from_claude(&f, exe));
        assert!(!remove_from_claude(&d.join("missing.json"), exe));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn finds_claude_desktop_package_folders() {
        // Real folder names of Claude Desktop installed as a package.
        assert!(is_claude_package("AnthropicPBC.Claude_fnn82j28hfe8t"));
        assert!(is_claude_package("Anthropic.Claude_abc123"));
        assert!(is_claude_package("Claude_pzs8sxrjxfjjc"));
        assert!(is_claude_package("anthropicpbc.claude_fnn82j28hfe8t"));
        // Other apps are left alone.
        assert!(!is_claude_package("OpenAI.Codex_2p2nqsd0c76g0"));
        assert!(!is_claude_package("Foo.ClaudeHelper_123"));
        assert!(!is_claude_package("Foo.MyClaude_123"));
        assert!(!is_claude_package("Claude"));
        assert!(!is_claude_package("Claude_"));
    }

    #[test]
    fn new_claude_data_folder_wins_over_the_old_places() {
        let d = std::env::temp_dir().join(format!("obd-ai-claude-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (appdata, local) = (d.join("Roaming"), d.join("Local"));
        let pkg = "AnthropicPBC.Claude_abc";
        let old = local
            .join("Packages")
            .join(pkg)
            .join("LocalCache")
            .join("Roaming")
            .join("Claude");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(local.join("Packages").join("Foo.ClaudeHelper_1")).unwrap();
        // Only the old place: it is used.
        let (cur, olds) = claude_settings_dirs(Some(appdata.clone()), Some(local.clone()));
        assert!(cur.is_empty());
        assert_eq!(olds, vec![old.clone()]);
        // The new folder exists: it is the current one.
        let new = local.join("Claude-Data").join("anthropicpbc.claude_abc");
        std::fs::create_dir_all(&new).unwrap();
        std::fs::create_dir_all(local.join("Claude-Data").join("other")).unwrap();
        let (cur, olds) = claude_settings_dirs(Some(appdata), Some(local));
        assert_eq!(cur, vec![new]);
        assert_eq!(olds, vec![old]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn claude_settings_keep_other_entries() {
        let d = std::env::temp_dir().join(format!("obd-ai-claude-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("claude_desktop_config.json");
        let entry = json!({"command": "C:/x.exe", "args": ["--mcp"]});
        // No file yet.
        add_to_claude(&f, &entry).unwrap();
        assert_eq!(read_json(&f).unwrap()["mcpServers"][SERVER_NAME], entry);
        // Other servers and settings stay; a backup is kept.
        std::fs::write(
            &f,
            r#"{"theme":"dark","mcpServers":{"other":{"command":"o"}}}"#,
        )
        .unwrap();
        add_to_claude(&f, &entry).unwrap();
        let v = read_json(&f).unwrap();
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["mcpServers"]["other"]["command"], "o");
        assert_eq!(v["mcpServers"][SERVER_NAME], entry);
        assert!(f.with_extension("json.bak").exists());
        // Pressing again keeps the first backup.
        add_to_claude(&f, &entry).unwrap();
        let bak = std::fs::read_to_string(f.with_extension("json.bak")).unwrap();
        assert!(!bak.contains(SERVER_NAME), "{bak}");
        // Notepad's byte-order mark and an empty file are fine.
        std::fs::write(&f, b"\xEF\xBB\xBF{\"theme\":\"light\"}").unwrap();
        add_to_claude(&f, &entry).unwrap();
        assert_eq!(read_json(&f).unwrap()["theme"], "light");
        std::fs::write(&f, b"  ").unwrap();
        add_to_claude(&f, &entry).unwrap();
        assert_eq!(read_json(&f).unwrap()["mcpServers"][SERVER_NAME], entry);
        // A damaged file is not touched.
        std::fs::write(&f, "{oops").unwrap();
        assert!(add_to_claude(&f, &entry).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{oops");
    }
}
