//! Session recording shared between the worker (writer) and commands (reader).
//!
//! The recording lives in memory (fast to export and replay) and, as a safety
//! copy, is also written as it goes to a file of its own per recording
//! (`gravacao-em-andamento-<id>.jsonl`, see [`backup_path`]) in the program's
//! data folder: one JSON line with the session details, then one line per frame
//! (a `{"mark":t_ms}` line per event the driver marks, an `{"event":{...}}`
//! line per fault the black box noticed, and a
//! `{"diagnostics":{...}}` line per diagnostic read saved with it), and an
//! `{"end":true}` line when it stops. Lines are buffered and written to
//! disk at least every [`FLUSH_EVERY`]. If the program or the computer stops
//! in the middle, the next start finds a file without the end line and
//! offers that recording again ([`Recorder::recover_from`]). A copy is removed
//! only once its recording reached the history, so a recording whose archiving
//! failed stays recoverable even after another one starts. Copies made by
//! older versions ([`BACKUP_FILE`], one file for all) are still read.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use obd_core::session::{
    DiagnosticMoment, Event, Frame, LinkStats, MAX_SESSION_FRAMES, MAX_SESSION_VALUES, Session,
    Snapshot, Values, is_param_name,
};

use crate::history::{Capture, HistoryVehicle, now_ms};

/// Adds the unit and range of the manufacturer parameters the recording
/// holds: they are not in the standard catalog copied at the start.
fn describe_maker_keys(s: &mut Session) {
    // A set, not a list of every frame's keys: hours of recording would
    // otherwise build and sort millions of entries while the recorder is
    // locked.
    let keys: std::collections::BTreeSet<&str> = s
        .frames
        .iter()
        .flat_map(|f| f.values.keys())
        .filter(|k| k.starts_with(obd_core::maker::KEY_PREFIX))
        .collect();
    let metas: Vec<_> = keys
        .into_iter()
        .filter(|k| !s.pids.iter().any(|p| p.key == *k))
        .filter_map(obd_core::maker::meta)
        .collect();
    s.pids.extend(metas);
}

/// Safety copy written by older versions (a single file for every
/// recording). Still read at start-up, never written.
pub const BACKUP_FILE: &str = "gravacao-em-andamento.jsonl";
const BACKUP_PREFIX: &str = "gravacao-em-andamento-";

/// Safety copy of the recording `id`: one file per recording, so starting a
/// new one never overwrites a copy that is still waiting for the history.
fn backup_path(dir: &Path, id: &str) -> Option<PathBuf> {
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .then(|| dir.join(format!("{BACKUP_PREFIX}{id}.jsonl")))
}

fn is_backup_name(name: &str) -> bool {
    name == BACKUP_FILE || (name.starts_with(BACKUP_PREFIX) && name.ends_with(".jsonl"))
}
/// Longest time frames stay only in memory.
pub const FLUSH_EVERY: Duration = Duration::from_secs(60);
const END_LINE: &str = r#"{"end":true}"#;
const BACKUP_QUEUE: usize = 2048;

struct Backup {
    path: PathBuf,
    tx: Option<SyncSender<BackupEntry>>,
    writer: Option<JoinHandle<()>>,
    /// Set when the copy stopped before the recording did (writer error or
    /// a queue that did not drain), so the screen can warn about it.
    failed: Arc<AtomicBool>,
}

enum BackupEntry {
    Frame(Frame),
    Mark(u64),
    Event(Event),
    Diagnostics(Snapshot),
}

impl Backup {
    fn enqueue(&mut self, entry: impl FnOnce() -> BackupEntry) {
        if let Some(tx) = &self.tx
            && tx.try_send(entry()).is_err()
        {
            // Keep the on-disk prefix recoverable and never block acquisition.
            self.tx.take();
            self.failed.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for Backup {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

#[derive(Default)]
pub struct Recorder {
    active: Option<(Instant, Session)>,
    /// Readings in the recording in progress, counted like a file reader does.
    samples: usize,
    /// The recording reached the size a file can be reopened with: it keeps
    /// running but adds no more frames.
    full: bool,
    /// Frame and reading limits (the file reader's, lowered only in tests).
    limits: Option<(usize, usize)>,
    active_capture: Option<Capture>,
    pub last_capture: Option<(Capture, u64, u64)>,
    /// Last finished (or recovered) recording, kept for export. Shared
    /// (`Arc`) so exporting or reporting a long recording hands out the same
    /// copy instead of duplicating hundreds of megabytes while the live
    /// reading waits for this recorder.
    pub last: Option<Arc<Session>>,
    /// Folder of the safety copy; `None` = no copy (tests, folder missing).
    backup_dir: Option<PathBuf>,
    backup: Option<Backup>,
    /// File the recording in `last` was recovered from (removed with
    /// [`Recorder::clear_backup`]; may be an older version's single file).
    recovered_from: Option<PathBuf>,
    /// Live link statistics collected while this recording was active.
    link_stats: Option<LinkStats>,
}

impl Recorder {
    /// Recorder with a safety copy in `dir` (created if needed).
    pub fn with_backup(dir: PathBuf) -> Self {
        Self {
            backup_dir: std::fs::create_dir_all(&dir).ok().map(|_| dir),
            ..Self::default()
        }
    }

    pub fn start(&mut self, template: Session, mut vehicle: HistoryVehicle) {
        // Already recording (double click, two windows): keep that recording
        // and its safety copy instead of starting over.
        if self.active.is_some() {
            return;
        }
        let mut s = template;
        s.started_at_unix_ms = now_ms();
        // The window marks a car it does not save (profile not settled, "do
        // not save") like the demo; the virtual car itself is always caught.
        vehicle.demo |= s.is_demo();
        vehicle.demo |= !vehicle.accepts_observed_vin(s.vehicle.vin.as_deref());
        if !vehicle.demo {
            vehicle.observed_vin(s.vehicle.vin.as_deref());
        }
        let capture = Capture::new(vehicle, s.started_at_unix_ms);
        if !capture.vehicle.demo {
            self.backup = self
                .backup_dir
                .as_deref()
                .and_then(|dir| backup_path(dir, &capture.id))
                .and_then(|path| open_backup(path, &s, &capture));
        }
        self.active_capture = Some(capture);
        self.samples = 0;
        self.full = false;
        self.link_stats = None;
        self.active = Some((Instant::now(), s));
    }

    /// The safety copy of the recording in progress stopped working.
    pub fn backup_failed(&self) -> bool {
        self.active.is_some()
            && self
                .backup
                .as_ref()
                .is_some_and(|b| b.failed.load(Ordering::Relaxed))
    }

    pub fn is_recording(&self) -> bool {
        self.active.is_some()
    }

    /// Use the instant that closed the frame to re-base its clock on the recording start.
    pub fn push(&mut self, mut frame: Frame, captured_at: Instant) {
        let Some((start, s)) = self.active.as_mut() else {
            return;
        };
        let Some(elapsed) = captured_at.checked_duration_since(*start) else {
            return;
        };
        frame.t_ms = elapsed.as_millis() as u64;
        let (max_frames, max_samples) = self
            .limits
            .unwrap_or((MAX_SESSION_FRAMES, MAX_SESSION_VALUES));
        let samples = frame.sample_count();
        if s.frames.len() >= max_frames || self.samples + samples > max_samples {
            self.full = true;
            return;
        }
        self.samples += samples;
        if let Some(b) = self.backup.as_mut() {
            b.enqueue(|| BackupEntry::Frame(frame.clone()));
        }
        s.frames.push(frame);
    }

    /// Marks this moment of the recording; returns the number of marks.
    pub fn mark(&mut self) -> Option<usize> {
        let (start, s) = self.active.as_mut()?;
        let t_ms = start.elapsed().as_millis() as u64;
        s.marks.push(t_ms);
        if let Some(b) = self.backup.as_mut() {
            b.enqueue(|| BackupEntry::Mark(t_ms));
        }
        Some(s.marks.len())
    }

    /// Marks a fault the program noticed by itself (a new trouble code, the
    /// check-engine light...) in the recording in progress. False when there
    /// is none.
    pub fn event(&mut self, kind: &str, code: &str) -> bool {
        self.event_at(Instant::now(), kind, code).is_some()
    }

    pub fn push_event(&mut self, event: Event) -> bool {
        self.push_event_at(Instant::now(), event).is_some()
    }

    /// Returns the recording and relative time to use for the fault reads.
    pub fn event_at(&mut self, detected: Instant, kind: &str, code: &str) -> Option<(String, u64)> {
        self.push_event_at(
            detected,
            Event {
                kind: kind.into(),
                code: code.into(),
                ..Event::default()
            },
        )
    }

    fn push_event_at(&mut self, detected: Instant, mut event: Event) -> Option<(String, u64)> {
        let capture = self.active_capture.as_ref()?;
        let (start, s) = self.active.as_mut()?;
        let t_ms = detected.checked_duration_since(*start)?.as_millis() as u64;
        event.t_ms = t_ms;
        if let Some(b) = self.backup.as_mut() {
            b.enqueue(|| BackupEntry::Event(event.clone()));
        }
        if event.performance.is_none() {
            s.marks.push(t_ms);
        }
        s.events.push(event);
        Some((capture.id.clone(), t_ms))
    }

    /// Faults noticed in the recording in progress, or else in the last one.
    pub fn events(&self) -> &[Event] {
        self.active
            .as_ref()
            .map(|(_, s)| s)
            .or(self.last.as_deref())
            .map(|s| s.events.as_slice())
            .unwrap_or_default()
    }

    /// Saves diagnostic reads with the recording identified by
    /// `id`: the one in progress or, when the reads finished
    /// after it stopped, the last one. Returns false if that recording is
    /// gone (a newer one replaced it).
    pub fn attach(&mut self, id: &str, snap: &mut Snapshot) -> bool {
        self.attach_at(id, None, snap)
    }

    pub fn attach_at(&mut self, id: &str, t_ms: Option<u64>, snap: &mut Snapshot) -> bool {
        if let Some((start, s)) = self.active.as_mut()
            && let Some(capture) = self.active_capture.as_mut()
            && capture.id == id
        {
            if !capture.vehicle.accepts_observed_vin(snapshot_vin(snap)) {
                return false;
            }
            snap.t_ms = t_ms.unwrap_or_else(|| start.elapsed().as_millis() as u64);
            if let Some(vin) = snapshot_vin(snap) {
                capture.vehicle.observed_vin(Some(vin));
                s.vehicle.vin = capture.vehicle.vin.clone();
            }
            if let Some(b) = self.backup.as_mut() {
                b.enqueue(|| BackupEntry::Diagnostics(snap.clone()));
            }
            s.diagnostics.push(snap.clone());
            return true;
        }
        match (self.last.as_mut(), self.last_capture.as_mut()) {
            (Some(s), Some((capture, _, duration))) if capture.id == id => {
                if !capture.vehicle.accepts_observed_vin(snapshot_vin(snap)) {
                    return false;
                }
                // Copied only if an export is reading it right now.
                let s = Arc::make_mut(s);
                snap.t_ms = t_ms.unwrap_or(*duration);
                if let Some(vin) = snapshot_vin(snap) {
                    capture.vehicle.observed_vin(Some(vin));
                    s.vehicle.vin = capture.vehicle.vin.clone();
                }
                s.diagnostics.push(snap.clone());
                true
            }
            _ => false,
        }
    }

    pub fn active_id(&self) -> Option<&str> {
        self.active_capture
            .as_ref()
            .map(|capture| capture.id.as_str())
    }

    /// Start time of the recording in progress, or else of the last one.
    pub fn started_at(&self) -> Option<u64> {
        self.active
            .as_ref()
            .map(|(_, s)| s)
            .or(self.last.as_deref())
            .map(|s| s.started_at_unix_ms)
    }

    pub fn mark_count(&self) -> usize {
        self.active
            .as_ref()
            .map(|(_, s)| s.marks.len())
            .unwrap_or(0)
    }

    pub fn set_link_stats(&mut self, id: Option<&str>, stats: LinkStats) {
        if self
            .active_capture
            .as_ref()
            .is_some_and(|c| id.is_none_or(|wanted| wanted == c.id))
        {
            self.link_stats = Some(stats);
        }
    }

    pub fn stop(&mut self) -> Option<&Session> {
        if let Some((start, mut s)) = self.active.take() {
            let capture = self
                .active_capture
                .take()
                .expect("active recording has a capture");
            let duration = start.elapsed().as_millis() as u64;
            let end = now_ms();
            let link_stats = self.link_stats.take();
            if let Some(stats) = link_stats
                && !s.frames.is_empty()
            {
                if let Some(existing) = s
                    .diagnostics
                    .iter_mut()
                    .rev()
                    .find(|snap| snap.moment == Some(DiagnosticMoment::End))
                {
                    existing.link_stats.get_or_insert(stats);
                } else {
                    let snap = Snapshot {
                        t_ms: duration,
                        moment: Some(DiagnosticMoment::End),
                        link_stats: Some(stats),
                        ..Default::default()
                    };
                    if let Some(b) = self.backup.as_mut() {
                        b.enqueue(|| BackupEntry::Diagnostics(snap.clone()));
                    }
                    s.diagnostics.push(snap);
                }
            }
            describe_maker_keys(&mut s);
            if let Some(backup) = self.backup.take() {
                let path = backup.path.clone();
                drop(backup);
                // Nothing recorded, nothing to keep (and no stray files).
                if s.frames.is_empty() {
                    let _ = std::fs::remove_file(path);
                }
            }
            // An empty recording (stopped at once, link lost) must not
            // replace the previous one, which may not be exported yet.
            if !s.frames.is_empty() || self.last.is_none() {
                self.last = Some(Arc::new(s));
                self.last_capture = Some((capture, end, duration));
            }
        }
        self.last.as_deref()
    }

    /// The recording in progress is as big as a file can be reopened with and
    /// no longer adds frames.
    pub fn is_full(&self) -> bool {
        self.active.is_some() && self.full
    }

    pub fn frame_count(&self) -> usize {
        self.active
            .as_ref()
            .map(|(_, s)| s.frames.len())
            .unwrap_or(0)
    }

    /// The history is durable: remove the safety copy of recording `id`.
    /// Other recordings' copies (one that started meanwhile, or one whose
    /// archiving failed earlier) are never touched.
    pub fn clear_backup(&mut self, id: &str) {
        let Some(dir) = &self.backup_dir else { return };
        if let Some(path) = backup_path(dir, id) {
            let _ = std::fs::remove_file(path);
        }
        if self
            .last_capture
            .as_ref()
            .is_some_and(|(c, _, _)| c.id == id)
            && let Some(path) = self.recovered_from.take()
        {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Safety copies waiting in the data folder, oldest first: those of
    /// recordings that were interrupted or never reached the history. The
    /// copy of the recording in progress is not among them.
    pub fn pending_backups(&self) -> Vec<PathBuf> {
        let Some(dir) = &self.backup_dir else {
            return Vec::new();
        };
        let active = self.backup.as_ref().map(|b| &b.path);
        let mut found: Vec<_> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_str().is_some_and(is_backup_name))
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter(|e| Some(&e.path()) != active)
            .map(|e| {
                let modified = e.metadata().and_then(|m| m.modified()).ok();
                (modified, e.path())
            })
            .collect();
        found.sort();
        found.into_iter().map(|(_, path)| path).collect()
    }

    /// Deletes safety copies and the in-memory source of reports for one car.
    /// Hold the archive lock while calling this so crash recovery cannot
    /// recreate history for the profile being removed.
    pub(crate) fn remove_profile_backups(
        &mut self,
        vehicle: &HistoryVehicle,
    ) -> crate::CmdResult<()> {
        if self
            .active_capture
            .as_ref()
            .is_some_and(|capture| capture.vehicle.belongs_to(vehicle))
        {
            return Err(crate::CmdError::other(
                "file",
                "recording still in progress",
            ));
        }
        let io_error = |error| crate::CmdError::other("file", error);
        if let Some(dir) = &self.backup_dir {
            for entry in std::fs::read_dir(dir).map_err(io_error)? {
                let entry = entry.map_err(io_error)?;
                if !entry.file_name().to_str().is_some_and(is_backup_name) {
                    continue;
                }
                let path = entry.path();
                if self
                    .backup
                    .as_ref()
                    .is_some_and(|backup| backup.path == path)
                {
                    continue;
                }
                crate::files::verify_target(&path, false)?;
                let mut line = String::new();
                BufReader::new(File::open(&path).map_err(io_error)?)
                    .take(4 * 1024 * 1024)
                    .read_line(&mut line)
                    .map_err(io_error)?;
                let header: BackupHeader = serde_json::from_str(&line)
                    .map_err(|error| crate::CmdError::other("file", error))?;
                let owner = header
                    .capture
                    .map(|capture| capture.vehicle)
                    .unwrap_or_else(|| HistoryVehicle {
                        vin: header.session.vehicle.vin,
                        ..Default::default()
                    });
                if owner.belongs_to(vehicle) {
                    std::fs::remove_file(&path).map_err(io_error)?;
                }
            }
        }
        if self
            .last_capture
            .as_ref()
            .is_some_and(|(capture, _, _)| capture.vehicle.belongs_to(vehicle))
        {
            self.last_capture = None;
            self.last = None;
            self.recovered_from = None;
        }
        Ok(())
    }

    pub(crate) fn rename_profile(&mut self, profile: &HistoryVehicle) {
        for capture in self
            .active_capture
            .iter_mut()
            .chain(self.last_capture.as_mut().map(|(capture, _, _)| capture))
        {
            capture.vehicle.rename_if_owned(profile);
        }
    }

    /// Loads an unfinished safety copy (see [`Recorder::pending_backups`])
    /// into `last`. Returns its number of frames, or `None` when there is
    /// nothing to recover in it.
    pub fn recover_from(&mut self, path: &Path) -> Option<usize> {
        let (mut session, capture) = read_interrupted(path)?;
        let mut capture = capture
            .unwrap_or_else(|| Capture::new(HistoryVehicle::default(), session.started_at_unix_ms));
        capture.vehicle.observed_vin(session.vehicle.vin.as_deref());
        for snap in &session.diagnostics {
            capture.vehicle.observed_vin(snapshot_vin(snap));
        }
        session.vehicle.vin = capture.vehicle.vin.clone();
        // Same as `stop`: without it a recovered recording loses the unit
        // and range of its manufacturer parameters.
        describe_maker_keys(&mut session);
        let duration = session.frames.last().map_or(0, |frame| frame.t_ms);
        self.last_capture = Some((
            capture,
            session.started_at_unix_ms.saturating_add(duration),
            duration,
        ));
        let frames = session.frames.len();
        self.last = Some(Arc::new(session));
        self.recovered_from = Some(path.to_owned());
        Some(frames)
    }
}

pub(crate) fn snapshot_vin(snapshot: &Snapshot) -> Option<&str> {
    snapshot
        .vehicle
        .as_ref()?
        .get("identity")?
        .get("vin")?
        .as_str()
}

#[derive(serde::Serialize, serde::Deserialize)]
struct BackupHeader {
    #[serde(flatten)]
    session: Session,
    #[serde(default)]
    capture: Option<Capture>,
}

fn open_backup(path: PathBuf, session: &Session, capture: &Capture) -> Option<Backup> {
    let header = BackupHeader {
        session: session.clone(),
        capture: Some(capture.clone()),
    };
    let (tx, rx) = mpsc::sync_channel(BACKUP_QUEUE);
    let failed = Arc::new(AtomicBool::new(false));
    let writer_failed = failed.clone();
    let file = path.clone();
    let writer = std::thread::Builder::new()
        .name("recording-backup".into())
        .spawn(move || {
            if write_backup(&file, &header, rx).is_err() {
                writer_failed.store(true, Ordering::Relaxed);
            }
        })
        .ok()?;
    Some(Backup {
        path,
        tx: Some(tx),
        writer: Some(writer),
        failed,
    })
}

fn write_backup(
    path: &Path,
    header: &BackupHeader,
    rx: mpsc::Receiver<BackupEntry>,
) -> std::io::Result<()> {
    let mut file = BufWriter::new(File::create(path)?);
    write_json_line(&mut file, header)?;
    flush(&mut file)?;
    // Only now is there a file on disk to tell the diary about.
    crate::debug::saved("recording_backup", path);
    let mut flushed = Instant::now() - FLUSH_EVERY;
    let mut schemas: HashMap<Vec<String>, u32> = HashMap::new();
    let mut next_schema_id = 0u32;
    let mut prev_t_ms = 0u64;
    let mut last_sources: HashMap<String, f64> = HashMap::new();
    loop {
        let force = match rx.recv_timeout(FLUSH_EVERY.saturating_sub(flushed.elapsed())) {
            Ok(BackupEntry::Frame(frame)) => {
                let keys: Vec<String> = frame.values.keys().map(str::to_owned).collect();
                let schema_id = if let Some(&id) = schemas.get(&keys) {
                    id
                } else {
                    let id = next_schema_id;
                    next_schema_id = next_schema_id.saturating_add(1);
                    write_json_line(&mut file, &SchemaLine { schema: id, keys: &keys })?;
                    schemas.insert(keys, id);
                    id
                };
                let dt = i64::try_from(frame.t_ms as i128 - prev_t_ms as i128).unwrap_or(0);
                prev_t_ms = frame.t_ms;
                let values: Vec<f64> = frame.values.iter().map(|(_, &v)| v).collect();
                let mut sources_delta = BTreeMap::new();
                for key in frame.values.keys() {
                    let now = frame.sources.get(key).copied();
                    let before = last_sources.get(key).copied();
                    if now != before {
                        sources_delta.insert(key.to_owned(), now);
                        match now {
                            Some(src) => {
                                last_sources.insert(key.to_owned(), src);
                            }
                            None => {
                                last_sources.remove(key);
                            }
                        }
                    }
                }
                write_json_line(
                    &mut file,
                    &CompactFrameOut {
                        dt,
                        s: schema_id,
                        v: values,
                        missing: &frame.missing,
                        speed_age_ms: frame.speed_age_ms,
                        sample_ages_ms: &frame.sample_ages_ms,
                        precise: frame.precise,
                        sources: sources_delta,
                    },
                )?;
                false
            }
            Ok(BackupEntry::Mark(mark)) => {
                writeln!(file, r#"{{"mark":{mark}}}"#)?;
                true
            }
            Ok(BackupEntry::Event(event)) => {
                write_json_line(&mut file, &EventLine { event: &event })?;
                true
            }
            Ok(BackupEntry::Diagnostics(diagnostics)) => {
                write_json_line(
                    &mut file,
                    &DiagnosticsLine {
                        diagnostics: &diagnostics,
                    },
                )?;
                true
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => true,
        };
        if force || flushed.elapsed() >= FLUSH_EVERY {
            flush(&mut file)?;
            flushed = Instant::now();
        }
    }
    flush(&mut file)
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(serde::Serialize)]
struct SchemaLine<'a> {
    schema: u32,
    keys: &'a [String],
}

#[derive(serde::Deserialize)]
struct SchemaLineIn {
    schema: u32,
    keys: Vec<String>,
}

#[derive(serde::Serialize)]
struct CompactFrameOut<'a> {
    dt: i64,
    s: u32,
    v: Vec<f64>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    missing: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    speed_age_ms: Option<u64>,
    #[serde(skip_serializing_if = "<[u64]>::is_empty")]
    sample_ages_ms: &'a [u64],
    #[serde(skip_serializing_if = "is_false")]
    precise: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    sources: BTreeMap<String, Option<f64>>,
}

#[derive(serde::Deserialize)]
struct CompactFrameIn {
    dt: i64,
    s: u32,
    v: Vec<f64>,
    #[serde(default)]
    missing: Vec<String>,
    #[serde(default)]
    speed_age_ms: Option<u64>,
    #[serde(default)]
    sample_ages_ms: Vec<u64>,
    #[serde(default)]
    precise: bool,
    #[serde(default)]
    sources: BTreeMap<String, Option<f64>>,
}

fn write_json_line(out: &mut impl Write, value: &impl serde::Serialize) -> std::io::Result<()> {
    serde_json::to_writer(&mut *out, value)?;
    out.write_all(b"\n")
}

fn flush(file: &mut BufWriter<File>) -> std::io::Result<()> {
    file.flush()?;
    file.get_ref().sync_data()
}

#[derive(serde::Deserialize)]
struct MarkLine {
    mark: u64,
}

#[derive(serde::Serialize)]
struct DiagnosticsLine<'a> {
    diagnostics: &'a Snapshot,
}

#[derive(serde::Serialize)]
struct EventLine<'a> {
    event: &'a Event,
}

#[derive(serde::Deserialize)]
struct EventLineIn {
    event: Event,
}

#[derive(serde::Deserialize)]
struct DiagnosticsLineIn {
    diagnostics: Snapshot,
}

/// The session in a safety copy without its end line and with at least one
/// frame. A last line cut in half by the crash is skipped; if the file is
/// damaged further on (unreadable text), everything before that is kept.
fn read_interrupted(path: &Path) -> Option<(Session, Option<Capture>)> {
    let mut lines = BufReader::new(File::open(path).ok()?).lines();
    let BackupHeader {
        mut session,
        capture,
    } = serde_json::from_str(&lines.next()?.ok()?).ok()?;
    // Older versions wrote even their demo safety copies to disk.
    if session.is_demo()
        || session.adapter == "Demo"
        || capture.as_ref().is_some_and(|c| c.vehicle.demo)
    {
        drop(lines);
        let _ = std::fs::remove_file(path);
        return None;
    }
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(4096))).ok()?;
    let mut tail = Vec::new();
    file.take(4096).read_to_end(&mut tail).ok()?;
    if String::from_utf8_lossy(&tail)
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        == Some(END_LINE)
    {
        return None;
    }
    session.frames.clear();
    let mut schemas: HashMap<u32, Vec<String>> = HashMap::new();
    let mut prev_t_ms = 0u64;
    let mut last_sources: HashMap<String, f64> = HashMap::new();
    for line in lines {
        let Ok(line) = line else { break };
        if line.trim() == END_LINE {
            return None;
        }
        if let Ok(schema) = serde_json::from_str::<SchemaLineIn>(&line) {
            schemas.insert(schema.schema, schema.keys);
        } else if let Ok(cf) = serde_json::from_str::<CompactFrameIn>(&line) {
            let Some(keys) = schemas.get(&cf.s) else {
                continue;
            };
            if cf.v.len() != keys.len()
                || (!cf.sample_ages_ms.is_empty() && cf.sample_ages_ms.len() != keys.len())
                || !cf.v.iter().all(|v| v.is_finite())
                || !keys.iter().all(|k| is_param_name(k))
            {
                continue;
            }
            let t_ms = (prev_t_ms as i128 + cf.dt as i128).max(0) as u64;
            prev_t_ms = t_ms;
            let (values, sample_ages_ms): (Values, Box<[u64]>) =
                if keys.windows(2).all(|w| w[0] < w[1]) {
                    let values = keys
                        .iter()
                        .zip(cf.v.iter())
                        .map(|(k, &v)| (k.as_str(), v))
                        .collect();
                    (values, cf.sample_ages_ms.into_boxed_slice())
                } else {
                    let mut map: BTreeMap<&str, (f64, Option<u64>)> = BTreeMap::new();
                    for (i, (k, &v)) in keys.iter().zip(cf.v.iter()).enumerate() {
                        let age = cf.sample_ages_ms.get(i).copied();
                        map.insert(k.as_str(), (v, age));
                    }
                    let values: Values = map.iter().map(|(&k, &(v, _))| (k, v)).collect();
                    let ages: Vec<u64> = if cf.sample_ages_ms.is_empty() {
                        Vec::new()
                    } else {
                        map.values().filter_map(|&(_, age)| age).collect()
                    };
                    (values, ages.into_boxed_slice())
                };
            for (k, v) in cf.sources {
                match v {
                    Some(src) => {
                        last_sources.insert(k, src);
                    }
                    None => {
                        last_sources.remove(&k);
                    }
                }
            }
            let sources: Values = values
                .keys()
                .filter_map(|k| last_sources.get(k).map(|&src| (k, src)))
                .collect();
            session.frames.push(Frame {
                t_ms,
                values,
                missing: cf.missing.into_boxed_slice(),
                speed_age_ms: cf.speed_age_ms,
                sample_ages_ms,
                precise: cf.precise,
                sources,
            });
        } else if let Ok(frame) = serde_json::from_str::<Frame>(&line) {
            prev_t_ms = frame.t_ms;
            for key in frame.values.keys() {
                match frame.sources.get(key) {
                    Some(&src) => {
                        last_sources.insert(key.to_owned(), src);
                    }
                    None => {
                        last_sources.remove(key);
                    }
                }
            }
            session.frames.push(frame);
        } else if let Ok(m) = serde_json::from_str::<MarkLine>(&line) {
            session.marks.push(m.mark);
        } else if let Ok(d) = serde_json::from_str::<DiagnosticsLineIn>(&line) {
            session.diagnostics.push(d.diagnostics);
        } else if let Ok(e) = serde_json::from_str::<EventLineIn>(&line) {
            if e.event.performance.is_none() {
                session.marks.push(e.event.t_ms);
            }
            session.events.push(e.event);
        }
    }
    if session.frames.is_empty() {
        // Only the header: nothing to bring back, and no reason to keep it.
        let _ = std::fs::remove_file(path);
        return None;
    }
    Some((session, capture))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("obd2-rec-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn frame(v: f64) -> Frame {
        Frame {
            t_ms: 0,
            values: [("rpm", v)].into(),
            ..Frame::default()
        }
    }

    #[test]
    fn recording_rebases_the_frame_at_its_capture_time_and_keeps_reply_ages() {
        let mut recorder = Recorder::default();
        let before_start = Instant::now();
        recorder.start(Session::default(), HistoryVehicle::default());
        let started = recorder.active.as_ref().unwrap().0;
        recorder.push(frame(600.0), before_start - Duration::from_millis(1));
        let mut sample = frame(800.0);
        sample.sample_ages_ms = [35].into();
        recorder.push(sample, started + Duration::from_millis(250));
        let saved = recorder.stop().unwrap();
        assert_eq!(saved.frames.len(), 1);
        assert_eq!(saved.frames[0].t_ms, 250);
        assert_eq!(saved.frames[0].sample_ages_ms.as_ref(), [35]);
    }

    #[test]
    fn interrupted_recording_is_recovered() {
        let dir = folder("crash");
        let mut r = Recorder::with_backup(dir.clone());
        r.start(
            Session {
                adapter: "ELM327 (USB)".into(),
                ..Default::default()
            },
            HistoryVehicle::default(),
        );
        r.push(frame(800.0), Instant::now());
        assert_eq!(r.mark(), Some(1));
        assert!(r.event("dtc_stored", "P0301"));
        let started = r.active_id().unwrap().to_owned();
        assert!(r.attach(
            &started,
            &mut Snapshot {
                dtcs: Some(serde_json::json!({"stored": []})),
                ..Default::default()
            }
        ));
        r.push(frame(900.0), Instant::now());
        // Crash: the buffer reaches the disk only when dropped here, which
        // stands for the periodic flush.
        drop(r);
        // A half-written last line is skipped.
        let mut next = Recorder::with_backup(dir.clone());
        let path = next.pending_backups().remove(0);
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(b"{\"t_ms\":12,\"val").unwrap();
        assert_eq!(next.recover_from(&path), Some(2));
        let s = next.last.as_ref().unwrap();
        assert_eq!(s.adapter, "ELM327 (USB)");
        assert_eq!(next.last_capture.as_ref().unwrap().0.id, started);
        assert_eq!(s.frames[1].values["rpm"], 900.0);
        assert_eq!(s.marks.len(), 2);
        assert_eq!(s.events[0].code, "P0301");
        assert_eq!(s.diagnostics.len(), 1);
        assert!(s.diagnostics[0].dtcs.is_some());
        next.clear_backup(&started);
        // Offered only once.
        assert!(
            Recorder::with_backup(dir.clone())
                .pending_backups()
                .is_empty()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fault_snapshot_uses_the_detection_time_even_after_stop() {
        let mut r = Recorder::default();
        r.start(Session::default(), HistoryVehicle::default());
        r.push(frame(800.0), Instant::now());
        let start = r.active.as_ref().unwrap().0;
        assert!(
            r.event_at(start - Duration::from_millis(1), "mil", "")
                .is_none()
        );
        let (id, at) = r
            .event_at(start + Duration::from_millis(17), "dtc_stored", "P0301")
            .unwrap();
        assert_eq!(at, 17);
        r.stop();

        assert!(r.attach_at(&id, Some(at), &mut Snapshot::default()));
        let last = r.last.as_ref().unwrap();
        assert_eq!(last.events[0].t_ms, 17);
        assert_eq!(last.diagnostics[0].t_ms, 17);
    }

    #[test]
    fn empty_recording_keeps_the_previous_one() {
        let mut r = Recorder::default();
        r.start(Session::default(), HistoryVehicle::default());
        r.push(frame(800.0), Instant::now());
        r.push(frame(900.0), Instant::now());
        r.stop();
        // Started again and stopped at once (or the link dropped).
        r.start(Session::default(), HistoryVehicle::default());
        r.start(Session::default(), HistoryVehicle::default()); // a second start keeps the first
        r.push(frame(1000.0), Instant::now());
        r.start(Session::default(), HistoryVehicle::default());
        assert_eq!(r.frame_count(), 1);
        r.stop();
        assert_eq!(r.last.as_ref().unwrap().frames.len(), 1);
        r.start(Session::default(), HistoryVehicle::default());
        r.stop();
        assert_eq!(r.last.as_ref().unwrap().frames.len(), 1);
    }

    #[test]
    fn damaged_copy_keeps_what_came_before() {
        let dir = folder("damaged");
        let mut r = Recorder::with_backup(dir.clone());
        r.start(Session::default(), HistoryVehicle::default());
        r.push(frame(800.0), Instant::now());
        drop(r);
        // Bytes that are not text (a disk that lost power mid-write).
        let mut next = Recorder::with_backup(dir.clone());
        let path = next.pending_backups().remove(0);
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(&[0xFF, 0xFE, b'\n']).unwrap();
        f.write_all(b"{\"t_ms\":5,\"values\":{\"rpm\":900}}\n")
            .unwrap();
        assert_eq!(next.recover_from(&path), Some(1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn finished_recording_is_not_offered_again() {
        let dir = folder("done");
        let mut r = Recorder::with_backup(dir.clone());
        r.start(Session::default(), HistoryVehicle::default());
        r.push(frame(800.0), Instant::now());
        assert!(r.event("mil", ""));
        let started = r.active_id().unwrap().to_owned();
        r.stop();
        r.clear_backup(&started);
        assert_eq!(r.events().len(), 1);
        assert!(!r.event("mil", ""));
        assert!(
            Recorder::with_backup(dir.clone())
                .pending_backups()
                .is_empty()
        );
        // Reads that finish after the stop still join that recording...
        assert!(r.attach(&started, &mut Snapshot::default()));
        assert_eq!(r.last.as_ref().unwrap().diagnostics.len(), 1);
        // ...but never another one.
        assert!(!r.attach("another recording", &mut Snapshot::default()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn slow_backup_does_not_stop_the_in_memory_recording() {
        let (tx, _rx) = mpsc::sync_channel(1);
        let mut r = Recorder::default();
        r.start(Session::default(), HistoryVehicle::default());
        r.backup = Some(Backup {
            path: PathBuf::new(),
            tx: Some(tx),
            writer: None,
            failed: Arc::new(AtomicBool::new(false)),
        });
        assert!(!r.backup_failed());
        for value in [800.0, 850.0, 900.0] {
            r.push(frame(value), Instant::now());
        }
        assert_eq!(r.frame_count(), 3);
        // The screen is told that the safety copy stopped.
        assert!(r.backup_failed());
        assert!(r.backup.as_ref().unwrap().tx.is_none());
        assert_eq!(r.stop().unwrap().frames.len(), 3);
    }

    #[test]
    fn a_recording_stops_adding_frames_where_a_file_can_still_be_reopened() {
        let mut r = Recorder::default();
        r.limits = Some((3, 100));
        r.start(Session::default(), HistoryVehicle::default());
        for value in [800.0, 850.0, 900.0] {
            r.push(frame(value), Instant::now());
        }
        assert!(!r.is_full());
        r.push(frame(950.0), Instant::now());
        assert!(r.is_full());
        assert_eq!(r.frame_count(), 3);
        let saved = r.stop().unwrap().clone();
        let back = Session::from_json(&saved.to_json()).unwrap();
        assert_eq!(back.frames.len(), 3);
        assert!(!r.is_full());
    }

    #[test]
    fn demo_uses_memory_only_and_preserves_any_real_backup() {
        let dir = folder("demo");
        let path = dir.join(BACKUP_FILE);
        std::fs::create_dir_all(&dir).unwrap();
        let mut r = Recorder::with_backup(dir.clone());
        let demo = Session {
            adapter: "ELM327 (Demo)".into(),
            ..Default::default()
        };
        r.start(demo.clone(), HistoryVehicle::default());
        r.push(frame(800.0), Instant::now());
        assert!(r.stop().unwrap().is_demo());
        assert!(!path.exists());
        assert!(r.pending_backups().is_empty());
        std::fs::write(&path, "real backup").unwrap();
        r.start(demo, HistoryVehicle::default());
        r.push(frame(800.0), Instant::now());
        drop(r);
        assert_eq!(std::fs::read_to_string(path).unwrap(), "real backup");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn record(r: &mut Recorder, rpm: f64) -> String {
        r.start(
            Session {
                adapter: "ELM327 (USB)".into(),
                ..Default::default()
            },
            HistoryVehicle::default(),
        );
        r.push(frame(rpm), Instant::now());
        r.active_id().unwrap().to_owned()
    }

    #[test]
    fn a_recording_that_failed_to_archive_survives_the_next_one() {
        let dir = folder("two");
        let mut r = Recorder::with_backup(dir.clone());
        let first = record(&mut r, 800.0);
        r.stop();
        // The history failed: nobody calls `clear_backup(first)`. Another
        // recording starts and finishes normally.
        let second = record(&mut r, 900.0);
        assert_eq!(
            r.pending_backups().len(),
            1,
            "the one in progress is not pending"
        );
        r.stop();
        r.clear_backup(&second);
        // Restart: the first one is still there and is recovered once.
        drop(r);
        let mut next = Recorder::with_backup(dir.clone());
        let pending = next.pending_backups();
        assert_eq!(pending.len(), 1);
        assert_eq!(next.recover_from(&pending[0]), Some(1));
        assert_eq!(next.last_capture.as_ref().unwrap().0.id, first);
        assert_eq!(next.last.as_ref().unwrap().frames[0].values["rpm"], 800.0);
        next.clear_backup(&first);
        assert!(next.pending_backups().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn profile_removal_clears_its_pending_backup_and_last_recording_only() {
        let dir = folder("remove-profile");
        let mut recorder = Recorder::with_backup(dir.clone());
        let other = HistoryVehicle {
            profile_id: Some("other".into()),
            ..Default::default()
        };
        let removed = HistoryVehicle {
            profile_id: Some("removed".into()),
            ..Default::default()
        };
        recorder.start(Session::default(), other.clone());
        recorder.push(frame(800.0), Instant::now());
        recorder.stop();
        recorder.start(Session::default(), removed.clone());
        recorder.push(frame(900.0), Instant::now());
        recorder.stop();
        assert_eq!(recorder.pending_backups().len(), 2);
        recorder.remove_profile_backups(&removed).unwrap();
        assert!(recorder.last.is_none() && recorder.last_capture.is_none());
        let pending = recorder.pending_backups();
        assert_eq!(pending.len(), 1);
        assert_eq!(recorder.recover_from(&pending[0]), Some(1));
        assert_eq!(
            recorder.last_capture.as_ref().unwrap().0.vehicle.profile_id,
            other.profile_id
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pending_copies_come_oldest_first_and_reprocessing_keeps_the_same_id() {
        let dir = folder("order");
        let mut r = Recorder::with_backup(dir.clone());
        let first = record(&mut r, 800.0);
        r.stop();
        std::thread::sleep(Duration::from_millis(30));
        let second = record(&mut r, 900.0);
        r.stop();
        drop(r);
        for _ in 0..2 {
            // Archiving failed again at the last start: same ids both times,
            // so the history (keyed by id) never gets a duplicate.
            let mut next = Recorder::with_backup(dir.clone());
            let ids: Vec<_> = next
                .pending_backups()
                .iter()
                .map(|p| {
                    next.recover_from(p).unwrap();
                    next.last_capture.as_ref().unwrap().0.id.clone()
                })
                .collect();
            assert_eq!(ids, [first.clone(), second.clone()]);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn copy_of_an_older_version_is_still_recovered_and_removed() {
        let dir = folder("legacy");
        let mut r = Recorder::with_backup(dir.clone());
        let id = record(&mut r, 800.0);
        r.stop();
        drop(r);
        // Older versions used one fixed name.
        let mut next = Recorder::with_backup(dir.clone());
        let new_name = next.pending_backups().remove(0);
        let legacy = dir.join(BACKUP_FILE);
        std::fs::rename(&new_name, &legacy).unwrap();
        assert_eq!(next.pending_backups(), [legacy.clone()]);
        assert_eq!(next.recover_from(&legacy), Some(1));
        next.clear_backup(&id);
        assert!(!legacy.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recording_without_readings_leaves_no_copy_behind() {
        let dir = folder("empty");
        let mut r = Recorder::with_backup(dir.clone());
        r.start(Session::default(), HistoryVehicle::default());
        r.stop();
        assert!(r.pending_backups().is_empty());
        // Crash right after the start: only the header is on disk.
        r.start(Session::default(), HistoryVehicle::default());
        drop(r);
        let mut next = Recorder::with_backup(dir.clone());
        let pending = next.pending_backups();
        assert_eq!(pending.len(), 1);
        assert_eq!(next.recover_from(&pending[0]), None);
        assert!(next.pending_backups().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn schema_compact_backup_recovers_transitions_and_all_frame_fields_losslessly() {
        let dir = folder("schema-compact");
        let mut r = Recorder::with_backup(dir.clone());
        r.start(
            Session {
                adapter: "ELM327 (USB)".into(),
                ..Default::default()
            },
            HistoryVehicle::default(),
        );
        let started = r.active.as_ref().unwrap().0;
        let id = r.active_id().unwrap().to_owned();
        let f1 = Frame {
            t_ms: 0,
            values: [("rpm", 800.0)].into(),
            missing: ["speed".into()].into(),
            speed_age_ms: None,
            sample_ages_ms: [12].into(),
            precise: false,
            sources: [("rpm", 2024.0)].into(),
        };
        let f2 = Frame {
            t_ms: 0,
            values: [("rpm", 950.0), ("speed", 25.0)].into(),
            missing: [].into(),
            speed_age_ms: Some(4),
            sample_ages_ms: [15, 4].into(),
            precise: true,
            sources: [("rpm", 2024.0), ("speed", 2025.0)].into(),
        };
        let f3 = Frame {
            t_ms: 0,
            values: [("rpm", 1000.0)].into(),
            missing: ["coolant_temp".into()].into(),
            speed_age_ms: None,
            sample_ages_ms: [8].into(),
            precise: false,
            sources: Default::default(), // rpm source dropped -> delta reset to unknown
        };
        r.push(f1, started + Duration::from_millis(100));
        r.push(f2, started + Duration::from_millis(250));
        r.push(f3, started + Duration::from_millis(400));
        drop(r);

        let mut next = Recorder::with_backup(dir.clone());
        let path = next.pending_backups().remove(0);
        let text = std::fs::read_to_string(&path).unwrap();
        let schema_lines: Vec<_> = text
            .lines()
            .filter(|l| l.contains(r#""schema":"#))
            .collect();
        assert_eq!(schema_lines.len(), 2, "schema 0 reused for f3: {text}");
        assert!(text.contains(r#""dt":100"#));
        assert!(text.contains(r#""dt":150"#));

        assert_eq!(next.recover_from(&path), Some(3));
        let recovered = next.last.as_ref().unwrap();
        assert_eq!(recovered.frames[0].t_ms, 100);
        assert_eq!(recovered.frames[0].values["rpm"], 800.0);
        assert_eq!(recovered.frames[0].missing.as_ref(), ["speed"]);
        assert_eq!(recovered.frames[0].sample_ages_ms.as_ref(), [12]);
        assert_eq!(recovered.frames[0].sources["rpm"], 2024.0);

        assert_eq!(recovered.frames[1].t_ms, 250);
        assert_eq!(recovered.frames[1].values["speed"], 25.0);
        assert_eq!(recovered.frames[1].speed_age_ms, Some(4));
        assert_eq!(recovered.frames[1].sample_ages_ms.as_ref(), [15, 4]);
        assert!(recovered.frames[1].precise);
        assert_eq!(recovered.frames[1].sources["rpm"], 2024.0);
        assert_eq!(recovered.frames[1].sources["speed"], 2025.0);

        assert_eq!(recovered.frames[2].t_ms, 400);
        assert_eq!(recovered.frames[2].values["rpm"], 1000.0);
        assert_eq!(recovered.frames[2].missing.as_ref(), ["coolant_temp"]);
        assert_eq!(recovered.frames[2].sample_ages_ms.as_ref(), [8]);
        assert!(!recovered.frames[2].precise);
        assert!(recovered.frames[2].sources.is_empty());

        next.clear_backup(&id);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mixed_legacy_and_compact_lines_with_truncated_tail_recover_losslessly() {
        let dir = folder("mixed-trunc");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gravacao-em-andamento-test.jsonl");
        let header = BackupHeader {
            session: Session {
                adapter: "ELM327 (USB)".into(),
                ..Default::default()
            },
            capture: None,
        };
        let mut content = serde_json::to_string(&header).unwrap();
        content.push('\n');
        // Legacy frame at t_ms = 500
        content.push_str(
            r#"{"t_ms":500,"values":{"rpm":800.0},"sources":{"rpm":2024.0}}"#,
        );
        content.push('\n');
        // New schema + compact frame at dt = +250 (t_ms = 750)
        content.push_str(r#"{"schema":0,"keys":["rpm","speed"]}"#);
        content.push('\n');
        content.push_str(
            r#"{"dt":250,"s":0,"v":[900.0,30.0],"speed_age_ms":5,"sample_ages_ms":[10,5],"precise":true,"sources":{"speed":2025.0}}"#,
        );
        content.push('\n');
        // Truncated final compact line (must be ignored safely)
        content.push_str(r#"{"dt":100,"s":0,"v":[950"#);
        std::fs::write(&path, content).unwrap();

        let mut r = Recorder::with_backup(dir.clone());
        assert_eq!(r.recover_from(&path), Some(2));
        let s = r.last.as_ref().unwrap();
        assert_eq!(s.frames[0].t_ms, 500);
        assert_eq!(s.frames[0].sources["rpm"], 2024.0);
        assert_eq!(s.frames[1].t_ms, 750);
        assert_eq!(s.frames[1].values["rpm"], 900.0);
        assert_eq!(s.frames[1].values["speed"], 30.0);
        assert_eq!(s.frames[1].sources["rpm"], 2024.0);
        assert_eq!(s.frames[1].sources["speed"], 2025.0);
        assert!(s.frames[1].precise);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
