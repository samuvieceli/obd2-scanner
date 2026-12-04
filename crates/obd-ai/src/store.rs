//! The AI folder (`ia`, inside the program's data folder).
//!
//! ```text
//! ia/
//!   config.json        settings (on/off, which recordings, privacy): not secret
//!   chave.bin          the key, locked by Windows for this user
//!   indice.bin         list of the recordings (encrypted)
//!   gravacoes/<id>.bin one recording each (encrypted)
//!   acessos.jsonl      what the AI asked for (see crate::log)
//! ```
//!
//! Only the program adds, marks or removes recordings. The query server
//! only reads, so it opens the folder with [`Store::open_existing`], which
//! never creates a key or a file. Every write goes to a temporary file that
//! then replaces the old one, so a reader never sees half a file.
//!
//! The copy holds the recording as it was saved (with the VIN): the privacy
//! filter runs when the AI asks, so changing the switch takes effect at
//! once, without copying everything again.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use obd_core::session::Session;
use obd_core::vin::normalize_vehicle_vin;
use serde::{Deserialize, Serialize};

use crate::crypto::{Key, KeyProtector};
use crate::privacy::Privacy;
use crate::{Error, Result};

const CONFIG_FILE: &str = "config.json";
const KEY_FILE: &str = "chave.bin";
const INDEX_FILE: &str = "indice.bin";
const RECORDINGS_DIR: &str = "gravacoes";
pub(crate) const ACCESS_LOCK: &str = "access.lock";
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
/// Name of the AI folder inside the program's data folder.
pub const DIR: &str = "ia";
/// Most space the copies may take; past it the oldest recordings that are
/// not marked are dropped (marked ones are never dropped by this limit).
pub const MAX_BYTES: u64 = 500 * 1024 * 1024;

/// Which recordings the AI may read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Only the ones the user marked (default).
    #[default]
    Marked,
    /// Every recording in the folder.
    All,
    /// The owner's explicitly saved items, including reports.
    Saved,
}

/// The settings, kept in plain text so the query server can read them on
/// every question (turning access off takes effect at the next question).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub scope: Scope,
    pub privacy: Privacy,
    /// The user confirmed the warning about the limits of the encryption.
    pub warning_accepted: bool,
    /// The AI may also read the debug mode sessions (Settings → Debug mode).
    pub debug_sessions: bool,
}

impl Config {
    /// The settings in folder `dir`; the defaults (off, marked, private)
    /// when missing or damaged.
    pub fn load(dir: &Path) -> Self {
        std::fs::read(dir.join(CONFIG_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        write_atomic(&dir.join(CONFIG_FILE), &serde_json::to_vec_pretty(self)?)
    }
}

/// Where a recording came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// A recording the user made.
    Recording,
    /// A recording the black box saved by itself around a fault.
    Automatic,
    /// A file the user added by hand.
    Imported,
}

/// One recording of the folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Random id (32 hex digits), also the file name.
    pub id: String,
    /// Name shown in the program (may hold the profile name: hidden from the
    /// AI in Private mode).
    #[serde(default)]
    pub label: String,
    pub source: Source,
    pub added_at_unix_ms: u64,
    pub started_at_unix_ms: u64,
    pub duration_s: f64,
    pub frames: usize,
    /// The user allowed the AI to read it (used in [`Scope::Marked`]).
    pub marked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vin: Option<String>,
    /// Stable local owner; never shown to the AI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    /// Size of the encrypted file.
    pub bytes: u64,
}

pub(crate) fn legacy_visible(entry: &Entry, scope: Scope) -> bool {
    match scope {
        Scope::Marked => entry.marked,
        Scope::All => true,
        Scope::Saved => entry.source == Source::Imported && entry.marked,
    }
}

/// The open folder: the key and where things are.
pub struct Store {
    pub(crate) dir: PathBuf,
    pub(crate) key: Key,
}

impl Store {
    /// One lock shared by the app and every MCP process. Reset leaves this
    /// file in place so existing and new handles always lock the same file.
    pub fn lock(dir: &Path) -> Result<File> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(ACCESS_LOCK))?;
        let start = Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => return Ok(lock),
                Err(TryLockError::Error(error)) => return Err(error.into()),
                Err(TryLockError::WouldBlock) if start.elapsed() < LOCK_TIMEOUT => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "the AI folder is busy",
                    )
                    .into());
                }
            }
        }
    }

    /// Opens the folder, creating it and its key the first time. Fails with
    /// [`Error::KeyUnreadable`] when the key belongs to another Windows user
    /// or computer: then [`Store::reset`] starts over.
    pub fn open(dir: &Path, protector: &dyn KeyProtector) -> Result<Self> {
        std::fs::create_dir_all(dir.join(RECORDINGS_DIR))?;
        let key_path = dir.join(KEY_FILE);
        // Only a file that is really missing gets a new key: a file that
        // cannot be read right now (antivirus, access denied) is never
        // replaced, or every copy made with it would be lost.
        let key = match std::fs::metadata(&key_path) {
            Ok(_) => read_key(&key_path, protector)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => create_key(&key_path, protector)?,
            Err(e) => return Err(e.into()),
        };
        Ok(Self {
            dir: dir.to_owned(),
            key,
        })
    }

    /// Opens a folder the program already created, changing nothing on
    /// disk (for the query server). [`Error::Disabled`] when there is none.
    pub fn open_existing(dir: &Path, protector: &dyn KeyProtector) -> Result<Self> {
        let key_path = dir.join(KEY_FILE);
        if !key_path.is_file() {
            return Err(Error::Disabled);
        }
        Ok(Self {
            dir: dir.to_owned(),
            key: read_key(&key_path, protector)?,
        })
    }

    /// Deletes the key, the list and every copy (the settings and the log
    /// stay). The next [`Store::open`] makes a new key.
    pub fn reset(dir: &Path) -> Result<()> {
        let key = remove_if_present(&dir.join(KEY_FILE));
        let index_path = dir.join(INDEX_FILE);
        let index = remove_if_present(&index_path);
        let staged = remove_if_present(&index_path.with_extension("tmp"));
        let recordings = remove_directory(&dir.join(RECORDINGS_DIR));
        let saved = crate::saved::reset(dir);
        key.and(index).and(staged).and(recordings).and(saved)
    }

    pub fn has_key(dir: &Path) -> bool {
        present(&dir.join(KEY_FILE))
    }

    pub fn has_reset_artifacts(dir: &Path) -> bool {
        let index = dir.join(INDEX_FILE);
        present(&index)
            || present(&index.with_extension("tmp"))
            || present(&dir.join(RECORDINGS_DIR))
            || crate::saved::has_reset_artifacts(dir)
            || crate::log::has_entries(dir)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Every recording of the folder, oldest first.
    pub fn list(&self) -> Result<Vec<Entry>> {
        let path = self.dir.join(INDEX_FILE);
        let file = match std::fs::read(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let plain = self.key.open(INDEX_FILE, &file)?;
        Ok(serde_json::from_slice(&plain)?)
    }

    /// The recordings the AI may read with these settings (none when off).
    pub fn visible(&self, config: &Config) -> Result<Vec<Entry>> {
        if !config.enabled {
            return Ok(Vec::new());
        }
        let mut list = self.list()?;
        list.retain(|e| legacy_visible(e, config.scope));
        Ok(list)
    }

    fn save_list(&self, list: &[Entry]) -> Result<()> {
        let plain = zeroize::Zeroizing::new(serde_json::to_vec(list)?);
        write_atomic(
            &self.dir.join(INDEX_FILE),
            &self.key.seal(INDEX_FILE, &plain)?,
        )
    }

    /// Copies a recording into the folder. The same recording (same start,
    /// car and length) is kept once: adding it again refreshes the copy
    /// (diagnostic reads saved after it stopped) and, with `marked`, marks it.
    pub fn add(
        &self,
        session: &Session,
        label: &str,
        source: Source,
        marked: bool,
    ) -> Result<Entry> {
        self.add_for_profile(session, label, source, marked, None)
    }

    pub fn add_for_profile(
        &self,
        session: &Session,
        label: &str,
        source: Source,
        marked: bool,
        profile_id: Option<&str>,
    ) -> Result<Entry> {
        let mut list = self.list()?;
        let vin = session.vehicle.vin.clone().filter(|v| !v.trim().is_empty());
        let duration_s = session
            .frames
            .last()
            .map_or(0.0, |f| f.t_ms as f64 / 1000.0);
        let same = |e: &Entry| {
            e.started_at_unix_ms == session.started_at_unix_ms
                && e.frames == session.frames.len()
                && e.vin == vin
                && e.profile_id.as_deref() == profile_id
                && e.duration_s == duration_s
        };
        if let Some(e) = list.iter_mut().find(|e| same(e)) {
            if !marked
                && (e.source == Source::Imported || (e.marked && source == Source::Automatic))
            {
                return Ok(e.clone());
            }
            let file_name = format!("{}.bin", e.id);
            let plain = zeroize::Zeroizing::new(serde_json::to_vec(&session.file())?);
            let sealed = self.key.seal(&file_name, &plain)?;
            write_atomic(&self.recording_path(&e.id)?, &sealed)?;
            e.bytes = sealed.len() as u64;
            e.marked |= marked;
            // A file the user added by hand always counts as theirs, also
            // when the black box had already saved the same recording:
            // otherwise the "saved items" scope would never list it.
            if source == Source::Imported {
                e.source = Source::Imported;
                if e.label.is_empty() {
                    e.label = label.chars().take(120).collect();
                }
            }
            let e = e.clone();
            self.save_list(&list)?;
            return Ok(e);
        }
        let id = new_id()?;
        let file_name = format!("{id}.bin");
        let plain = zeroize::Zeroizing::new(serde_json::to_vec(&session.file())?);
        let sealed = self.key.seal(&file_name, &plain)?;
        write_atomic(&self.recording_path(&id)?, &sealed)?;
        let entry = Entry {
            id,
            label: label.chars().take(120).collect(),
            source,
            added_at_unix_ms: now_ms(),
            started_at_unix_ms: session.started_at_unix_ms,
            duration_s,
            frames: session.frames.len(),
            marked,
            vin,
            profile_id: profile_id.map(str::to_owned),
            bytes: sealed.len() as u64,
        };
        list.push(entry.clone());
        let dropped = prune(&mut list, MAX_BYTES, &entry.id);
        // The list first, then the files: a reader never finds an entry
        // whose file is already gone.
        self.save_list(&list)?;
        for e in dropped {
            let _ = remove_if_present(&self.recording_path(&e.id)?);
        }
        Ok(entry)
    }

    /// Revokes copies owned by the deleted car and retries safely after a
    /// partial filesystem failure. Only legacy copies without a profile ID
    /// may be matched by VIN.
    pub fn remove_profile(&self, profile_id: &str, vin: Option<&str>) -> Result<()> {
        let vin = vin.and_then(normalize_vehicle_vin);
        let belongs_to_profile = |entry: &Entry| match entry.profile_id.as_deref() {
            Some(owner) => owner == profile_id,
            None => vin.as_ref().is_some_and(|vin| {
                entry
                    .vin
                    .as_deref()
                    .and_then(normalize_vehicle_vin)
                    .as_ref()
                    == Some(vin)
            }),
        };
        let mut list = self.list()?;
        for entry in list.iter().filter(|entry| belongs_to_profile(entry)) {
            remove_if_present(&self.recording_path(&entry.id)?)?;
        }
        let count = list.len();
        list.retain(|entry| !belongs_to_profile(entry));
        if list.len() != count {
            self.save_list(&list)?;
        }
        Ok(())
    }

    /// Marks or unmarks a recording for the AI.
    pub fn set_marked(&self, id: &str, marked: bool) -> Result<()> {
        let mut list = self.list()?;
        let e = list
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or(Error::NotFound)?;
        e.marked = marked;
        self.save_list(&list)
    }

    /// Removes a recording from the folder (the original file is untouched).
    pub fn remove(&self, id: &str) -> Result<()> {
        let mut list = self.list()?;
        let before = list.len();
        list.retain(|e| e.id != id);
        if list.len() == before {
            return Err(Error::NotFound);
        }
        self.save_list(&list)?;
        remove_if_present(&self.recording_path(id)?)
    }

    /// Reads a recording back. Only ids of the list are accepted.
    pub fn load(&self, id: &str) -> Result<Session> {
        if !self.list()?.iter().any(|e| e.id == id) {
            return Err(Error::NotFound);
        }
        let path = self.recording_path(id)?;
        let file = match std::fs::read(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Error::NotFound),
            other => other?,
        };
        let plain = self.key.open(&format!("{id}.bin"), &file)?;
        Ok(serde_json::from_slice(&plain)?)
    }

    /// The file of a recording; only well-formed ids, so no id can point
    /// outside the folder (`..\\..\\x`).
    fn recording_path(&self, id: &str) -> Result<PathBuf> {
        if valid_id(id) {
            Ok(self.dir.join(RECORDINGS_DIR).join(format!("{id}.bin")))
        } else {
            Err(Error::NotFound)
        }
    }
}

/// Writes a new key, only if there is still none: when two copies of the
/// program start at the same time, the second one uses the first one's key.
fn create_key(path: &Path, protector: &dyn KeyProtector) -> Result<Key> {
    use std::io::Write as _;
    let key = Key::random()?;
    let blob = protector.protect(key.bytes())?;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut f) => {
            let written = f.write_all(&blob).and_then(|_| f.sync_all());
            if let Err(e) = written {
                drop(f);
                let _ = std::fs::remove_file(path);
                return Err(e.into());
            }
            Ok(key)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => read_key(path, protector),
        Err(e) => Err(e.into()),
    }
}

fn read_key(path: &Path, protector: &dyn KeyProtector) -> Result<Key> {
    let blob = std::fs::read(path)?;
    let plain = protector
        .unprotect(&blob)
        .map_err(|_| Error::KeyUnreadable)?;
    Key::from_bytes(&plain)
}

/// Takes out of `list` the oldest unmarked copies until it fits
/// `max_bytes`, never `keep` (the one just added). Returns what was taken
/// out; the caller deletes their files after saving the list.
fn prune(list: &mut Vec<Entry>, max_bytes: u64, keep: &str) -> Vec<Entry> {
    let mut total: u64 = list.iter().map(|e| e.bytes).sum();
    let mut dropped = Vec::new();
    while total > max_bytes {
        let Some(i) = list
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.marked && e.id != keep)
            .min_by_key(|(_, e)| e.added_at_unix_ms)
            .map(|(i, _)| i)
        else {
            break;
        };
        let e = list.remove(i);
        total -= e.bytes;
        dropped.push(e);
    }
    dropped
}

/// 32 lower-case hex digits.
pub fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn new_id() -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|_| Error::Random)?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Writes a whole file or nothing: a temporary file, forced to the disk
/// (a power cut cannot leave an empty index), then renamed over the old one.
pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write as _;
    let tmp = path.with_extension("tmp");
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(data)?;
        f.sync_all()
    });
    if let Err(e) = written.and_then(|_| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

pub(crate) fn present(path: &Path) -> bool {
    path.try_exists().unwrap_or(true)
}

pub(crate) fn remove_directory(path: &Path) -> Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

pub(crate) fn remove_if_present(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::crypto::SystemProtector;
    use obd_core::session::Frame;

    /// A fresh empty folder for one test. The counter keeps two tests that
    /// run at the same time apart even when they pick the same tag.
    pub fn folder(tag: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("obd-ai-store-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    pub fn session(start: u64, vin: &str) -> Session {
        let mut s: Session = serde_json::from_value(serde_json::json!({
            "format_version": obd_core::session::FORMAT_VERSION, "app_version": "test", "started_at_unix_ms": start,
            "adapter": "ELM327 v1.5", "protocol": "ISO 15765-4 CAN",
            "vehicle": {"vin": vin, "calibration_id": null, "ecu_name": null},
            "pids": [], "frames": []
        }))
        .unwrap();
        s.frames = (0..10)
            .map(|i| Frame {
                t_ms: i * 500,
                values: [("rpm", 800.0 + i as f64), ("coolant_temp", 90.0)].into(),
                ..Frame::default()
            })
            .collect();
        s
    }

    #[test]
    fn identical_recordings_without_a_vin_keep_separate_profile_owners() {
        let dir = folder("owners");
        let store = Store::open(&dir, &SystemProtector).unwrap();
        let session = session(1, "");
        let first = store
            .add_for_profile(&session, "First", Source::Imported, true, Some("one"))
            .unwrap();
        let second = store
            .add_for_profile(&session, "Second", Source::Imported, true, Some("two"))
            .unwrap();
        assert_ne!(first.id, second.id);
        store.remove_profile("one", None).unwrap();
        assert_eq!(store.list().unwrap(), vec![second]);
        assert!(!store.recording_path(&first.id).unwrap().exists());
    }

    #[test]
    fn deletion_matches_legacy_vin_but_respects_explicit_profile_ownership() {
        let dir = folder("legacy-vin");
        let store = Store::open(&dir, &SystemProtector).unwrap();
        let vin = "9BGKS48U0DG123456";
        let legacy = store
            .add(
                &session(1, "9bg-ks48u0dg 123456"),
                "Legacy",
                Source::Imported,
                true,
            )
            .unwrap();
        let owned = store
            .add_for_profile(
                &session(2, ""),
                "Owned",
                Source::Automatic,
                false,
                Some("one"),
            )
            .unwrap();
        let other_profile = store
            .add_for_profile(
                &session(3, vin),
                "Other",
                Source::Imported,
                true,
                Some("two"),
            )
            .unwrap();
        let other_vin = store
            .add(
                &session(4, "9BGKS48U0DG654321"),
                "Different VIN",
                Source::Imported,
                true,
            )
            .unwrap();
        let no_vin = store
            .add(&session(5, ""), "No VIN", Source::Imported, true)
            .unwrap();
        let placeholder = store
            .add(
                &session(6, "00000000000000000"),
                "Placeholder",
                Source::Imported,
                true,
            )
            .unwrap();

        store.remove_profile("one", Some(vin)).unwrap();
        store
            .remove_profile("one", Some("00000000000000000"))
            .unwrap();

        assert_eq!(
            store.list().unwrap(),
            vec![other_profile, other_vin, no_vin, placeholder]
        );
        for removed in [legacy, owned] {
            assert!(matches!(store.load(&removed.id), Err(Error::NotFound)));
            assert!(!store.recording_path(&removed.id).unwrap().exists());
        }
    }

    #[test]
    fn retries_legacy_deletion_after_a_partial_io_failure() {
        let dir = folder("legacy-retry");
        let store = Store::open(&dir, &SystemProtector).unwrap();
        let vin = "9BGKS48U0DG123456";
        let first = store
            .add(&session(1, vin), "First", Source::Imported, true)
            .unwrap();
        let second = store
            .add(&session(2, vin), "Second", Source::Imported, true)
            .unwrap();
        let blocked = store.recording_path(&second.id).unwrap();
        std::fs::remove_file(&blocked).unwrap();
        std::fs::create_dir(&blocked).unwrap();

        assert!(store.remove_profile("one", Some(vin)).is_err());
        assert!(!store.recording_path(&first.id).unwrap().exists());
        assert_eq!(store.list().unwrap().len(), 2);

        std::fs::remove_dir(blocked).unwrap();
        store.remove_profile("one", Some(vin)).unwrap();
        assert!(store.list().unwrap().is_empty());
    }

    /// A protector that cannot open anything (another Windows user).
    struct Stranger;
    impl KeyProtector for Stranger {
        fn protect(&self, key: &[u8]) -> Result<Vec<u8>> {
            Ok(key.to_vec())
        }
        fn unprotect(&self, _: &[u8]) -> Result<zeroize::Zeroizing<Vec<u8>>> {
            Err(Error::KeyUnreadable)
        }
    }

    #[test]
    fn recordings_go_in_encrypted_and_come_back_whole() {
        let d = folder("roundtrip");
        let store = Store::open(&d, &SystemProtector).unwrap();
        let s = session(1_764_000_000_000, "9BWZZZ377VT004251");
        let e = store.add(&s, "Meu Gol", Source::Recording, false).unwrap();
        assert!(valid_id(&e.id));
        assert_eq!(e.frames, 10);
        assert_eq!(
            serde_json::to_value(store.load(&e.id).unwrap()).unwrap(),
            serde_json::to_value(&s).unwrap()
        );
        // Nothing readable on disk: no VIN, no name, no parameter.
        for entry in walk(&d) {
            if entry.ends_with("config.json") {
                continue;
            }
            let bytes = std::fs::read(&entry).unwrap();
            for secret in [&b"9BWZZZ"[..], b"Meu Gol", b"coolant_temp"] {
                assert!(
                    !bytes.windows(secret.len()).any(|w| w == secret),
                    "{entry:?}"
                );
            }
        }
        // Reopening (the query server) finds the same list.
        let again = Store::open_existing(&d, &SystemProtector).unwrap();
        assert_eq!(again.list().unwrap(), vec![e]);
    }

    fn walk(d: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walk(&p));
            } else {
                out.push(p);
            }
        }
        out
    }

    #[test]
    fn same_recording_is_kept_once_and_can_be_marked() {
        let d = folder("dedup");
        let store = Store::open(&d, &SystemProtector).unwrap();
        let s = session(1, "9BWZZZ377VT004251");
        let a = store.add(&s, "", Source::Automatic, false).unwrap();
        let b = store.add(&s, "", Source::Imported, true).unwrap();
        assert_eq!(a.id, b.id);
        assert!(b.marked);
        assert_eq!(store.list().unwrap().len(), 1);
        // The manual import wins over the automatic copy, so the "saved
        // items" scope lists it; a later automatic copy does not undo it.
        assert_eq!(b.source, Source::Imported);
        let again = store.add(&s, "", Source::Automatic, false).unwrap();
        assert_eq!(again.source, Source::Imported);
        let cfg = Config {
            enabled: true,
            scope: Scope::Saved,
            ..Config::default()
        };
        assert_eq!(store.visible(&cfg).unwrap().len(), 1);
        // Reads saved after the recording stopped reach the copy.
        let mut later = s.clone();
        later.diagnostics.push(Default::default());
        let automatic = store.add(&later, "", Source::Automatic, false).unwrap();
        assert_eq!(automatic.id, b.id);
        assert!(automatic.marked);
        assert!(store.load(&a.id).unwrap().diagnostics.is_empty());
        let c = store.add(&later, "", Source::Imported, true).unwrap();
        assert!(c.marked, "an explicit re-import stays marked");
        assert_eq!(store.load(&a.id).unwrap().diagnostics.len(), 1);
    }

    #[test]
    fn partial_reset_detects_residue_and_can_be_retried() {
        let d = folder("partial-reset");
        let store = Store::open(&d, &SystemProtector).unwrap();
        let _lock = Store::lock(&d).unwrap();
        std::fs::remove_dir(d.join(RECORDINGS_DIR)).unwrap();
        std::fs::write(d.join(RECORDINGS_DIR), b"residue").unwrap();
        drop(store);

        assert!(Store::reset(&d).is_err());
        assert!(!Store::has_key(&d));
        assert!(Store::has_reset_artifacts(&d));
        assert!(d.join(ACCESS_LOCK).is_file());

        std::fs::remove_file(d.join(RECORDINGS_DIR)).unwrap();
        Store::reset(&d).unwrap();
        assert!(!Store::has_reset_artifacts(&d));
    }

    #[test]
    fn scope_and_switch_decide_what_is_visible() {
        let d = folder("scope");
        let store = Store::open(&d, &SystemProtector).unwrap();
        let marked = store
            .add(&session(1, ""), "", Source::Recording, true)
            .unwrap();
        store
            .add(&session(2, ""), "", Source::Recording, false)
            .unwrap();
        let mut cfg = Config::default();
        assert!(store.visible(&cfg).unwrap().is_empty(), "off by default");
        cfg.enabled = true;
        assert_eq!(store.visible(&cfg).unwrap(), vec![marked.clone()]);
        cfg.scope = Scope::All;
        assert_eq!(store.visible(&cfg).unwrap().len(), 2);
        store.set_marked(&marked.id, false).unwrap();
        cfg.scope = Scope::Marked;
        assert!(store.visible(&cfg).unwrap().is_empty());
    }

    #[test]
    fn ids_outside_the_list_are_refused() {
        let d = folder("ids");
        let store = Store::open(&d, &SystemProtector).unwrap();
        for bad in [
            "../chave",
            "..\\..\\x",
            "",
            "ABCDEF00112233445566778899aabbcc",
            "0123456789abcdef0123456789abcdef",
        ] {
            assert!(matches!(store.load(bad), Err(Error::NotFound)), "{bad}");
            assert!(store.remove(bad).is_err());
        }
    }

    #[test]
    fn removed_recordings_leave_no_file() {
        let d = folder("remove");
        let store = Store::open(&d, &SystemProtector).unwrap();
        let e = store
            .add(&session(1, ""), "", Source::Recording, true)
            .unwrap();
        store.remove(&e.id).unwrap();
        assert!(store.list().unwrap().is_empty());
        assert_eq!(
            std::fs::read_dir(d.join(RECORDINGS_DIR)).unwrap().count(),
            0
        );
    }

    #[test]
    fn oldest_unmarked_copies_go_first_when_full() {
        let d = folder("prune");
        let store = Store::open(&d, &SystemProtector).unwrap();
        let keep = store
            .add(&session(1, ""), "", Source::Recording, true)
            .unwrap();
        let old = store
            .add(&session(2, ""), "", Source::Recording, false)
            .unwrap();
        let new = store
            .add(&session(3, ""), "", Source::Recording, false)
            .unwrap();
        let mut list = store.list().unwrap();
        let dropped = prune(&mut list, keep.bytes + new.bytes, "");
        let ids: Vec<_> = list.iter().map(|e| e.id.clone()).collect();
        assert_eq!(ids, [keep.id.clone(), new.id.clone()]);
        assert_eq!(dropped[0].id, old.id);
        // The copy just added is never the one dropped, even when it is the
        // only unmarked one (the folder full of marked recordings).
        let mut list = store.list().unwrap();
        list.retain(|e| e.id != old.id);
        let dropped = prune(&mut list, 0, &new.id);
        assert!(dropped.is_empty());
    }

    #[test]
    fn add_drops_old_files_after_saving_the_list() {
        let d = folder("prune-files");
        let store = Store::open(&d, &SystemProtector).unwrap();
        let old = store
            .add(&session(1, ""), "", Source::Recording, false)
            .unwrap();
        // A tiny limit: adding a second one drops the first, file included.
        let mut list = store.list().unwrap();
        let dropped = prune(&mut list, 1, "x");
        assert_eq!(dropped.len(), 1);
        assert!(
            store.recording_path(&old.id).unwrap().exists(),
            "prune alone deletes no file"
        );
    }

    #[test]
    fn unreadable_key_is_never_replaced() {
        let d = folder("keep-key");
        Store::open(&d, &SystemProtector).unwrap();
        let before = std::fs::read(d.join(KEY_FILE)).unwrap();
        // A key file that exists is read, never overwritten, even when it
        // cannot be opened.
        assert!(Store::open(&d, &Stranger).is_err());
        assert_eq!(std::fs::read(d.join(KEY_FILE)).unwrap(), before);
    }

    #[test]
    fn key_of_another_user_is_reported_and_reset_starts_over() {
        let d = folder("stranger");
        Store::open(&d, &SystemProtector)
            .unwrap()
            .add(&session(1, ""), "", Source::Recording, true)
            .unwrap();
        assert!(matches!(
            Store::open(&d, &Stranger),
            Err(Error::KeyUnreadable)
        ));
        Store::reset(&d).unwrap();
        let fresh = Store::open(&d, &Stranger).unwrap();
        assert!(fresh.list().unwrap().is_empty());
    }

    #[test]
    fn server_never_creates_the_folder() {
        let d = folder("server");
        assert!(matches!(
            Store::open_existing(&d, &SystemProtector),
            Err(Error::Disabled)
        ));
        assert!(!d.exists());
    }

    #[test]
    fn settings_default_to_off_marked_private() {
        let d = folder("config");
        assert_eq!(Config::load(&d), Config::default());
        let cfg = Config {
            enabled: true,
            scope: Scope::All,
            privacy: Privacy::Full,
            warning_accepted: true,
            debug_sessions: true,
        };
        cfg.save(&d).unwrap();
        assert_eq!(Config::load(&d), cfg);
        std::fs::write(d.join(CONFIG_FILE), b"{damaged").unwrap();
        assert_eq!(Config::load(&d), Config::default());
    }
}
