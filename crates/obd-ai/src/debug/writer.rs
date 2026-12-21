//! Writes the debug diary in the background.
//!
//! The program calls [`Recorder::record`] from anywhere (the adapter's
//! thread, the screens' commands); it only stamps the time and hands the
//! event to a channel, so it costs microseconds and never waits for the
//! disk. One writer thread filters each event ([`super::redact`]), adds the
//! time each answer took and writes it, saving to disk once a second.
//!
//! Limits, so the diary never fills the disk:
//! - a file holds up to [`Limits::file`] (5 MB), then the next one starts;
//! - a session keeps up to [`Limits::session`] (50 MB): past it the files
//!   in the **middle** are dropped, keeping the first one (start, connection,
//!   first errors) and the newest;
//! - the whole folder keeps up to [`Limits::root`] (200 MB): past it the
//!   oldest sessions are dropped.
//!
//! If writing fails (disk full, folder removed) the diary stops quietly and
//! says so in [`Recorder::status`]; the program goes on as if it were off.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};

use super::redact::Redactor;
use super::{Cat, Dir, Event, INFO_FILE, iso_ms, read, session_name};
use crate::privacy::Privacy;
use crate::{Result, now_ms};

/// Events waiting for the writer before new ones are dropped (counted).
const QUEUE: usize = 20_000;
/// How often the writer saves to disk.
const FLUSH_EVERY: Duration = Duration::from_secs(1);
/// Longest text kept in one event.
const MAX_TEXT: usize = 8 * 1024;
/// Longest serialized JSON payload kept in one event's `data` field.
const MAX_DATA_BYTES: usize = 32 * 1024;
/// Maximum total estimated bytes held in the in-memory event queue.
const MAX_QUEUE_BYTES: usize = 32 * 1024 * 1024;

fn cap_event_data(data: Value) -> Value {
    let bytes = serde_json::to_vec(&data).map_or(usize::MAX, |b| b.len());
    if bytes > MAX_DATA_BYTES {
        serde_json::json!({ "truncated": true, "bytes": bytes })
    } else {
        data
    }
}

/// Sizes of the diary.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub file: u64,
    pub session: u64,
    pub root: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            file: 5 * 1024 * 1024,
            session: 50 * 1024 * 1024,
            root: 200 * 1024 * 1024,
        }
    }
}

/// Name of events file number `n` (1-based).
pub fn events_file(n: u32) -> String {
    format!("eventos-{n:03}.jsonl")
}

enum Msg {
    Event(Event),
    Name(String),
    Names(Vec<String>),
    Vin(String),
    Learn(Value),
    Privacy(Privacy, Option<mpsc::Sender<bool>>),
    Flush(mpsc::Sender<bool>),
    Stop,
}

#[derive(Default)]
struct Shared {
    failed: AtomicBool,
    dropped: AtomicU64,
    /// Set when a transition to `Privacy::Private` could not be confirmed in
    /// time: blocks new events until the writer applies the stricter policy.
    privacy_suspended: AtomicBool,
}

struct QueueState {
    queue: VecDeque<(Msg, usize)>,
    queued_events: usize,
    queued_bytes: usize,
    event_limit: usize,
    byte_limit: usize,
    closed: bool,
}

/// Ordered FIFO shared between producers and the single writer thread.
/// Regular events are bounded by `event_limit` (counted in `shared.dropped`);
/// critical control messages (`Name`, `Vin`, `Learn`, `Privacy`, `Flush`, `Stop`)
/// are admitted without waiting on event capacity while preserving strict order.
struct Channel {
    state: Mutex<QueueState>,
    cv: Condvar,
}

fn lock_before<T>(m: &Mutex<T>, deadline: Instant) -> Option<std::sync::MutexGuard<'_, T>> {
    loop {
        match m.try_lock() {
            Ok(g) => return Some(g),
            Err(std::sync::TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::yield_now();
            }
        }
    }
}

impl Channel {
    fn new(event_limit: usize) -> Self {
        Self::with_byte_limit(event_limit, MAX_QUEUE_BYTES)
    }

    fn with_byte_limit(event_limit: usize, byte_limit: usize) -> Self {
        Self {
            state: Mutex::new(QueueState {
                queue: VecDeque::new(),
                queued_events: 0,
                queued_bytes: 0,
                event_limit,
                byte_limit,
                closed: false,
            }),
            cv: Condvar::new(),
        }
    }

    fn estimate_event_bytes(event: &Event) -> usize {
        let data_len = event
            .data
            .as_ref()
            .and_then(|v| serde_json::to_vec(v).ok())
            .map_or(0, |b| b.len());
        event
            .text
            .len()
            .saturating_add(data_len)
            .saturating_add(128)
    }

    fn try_push_event(&self, event: Event, shared: &Shared, nonblocking: bool) {
        let est = Self::estimate_event_bytes(&event);
        let mut q = if nonblocking {
            let Ok(g) = self.state.try_lock() else {
                shared.dropped.fetch_add(1, Ordering::Relaxed);
                return;
            };
            g
        } else {
            self.state.lock().unwrap_or_else(|e| e.into_inner())
        };
        if q.closed {
            return;
        }
        if shared.privacy_suspended.load(Ordering::Acquire) {
            shared.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        if q.queued_events >= q.event_limit || q.queued_bytes.saturating_add(est) > q.byte_limit {
            shared.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        q.queued_events += 1;
        q.queued_bytes = q.queued_bytes.saturating_add(est);
        q.queue.push_back((Msg::Event(event), est));
        self.cv.notify_one();
    }

    fn push_control(&self, msg: Msg) -> bool {
        let mut q = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if q.closed {
            return false;
        }
        q.queue.push_back((msg, 0));
        self.cv.notify_one();
        true
    }

    fn push_control_before(&self, msg: Msg, deadline: Instant) -> bool {
        let Some(mut q) = lock_before(&self.state, deadline) else {
            return false;
        };
        if q.closed {
            return false;
        }
        q.queue.push_back((msg, 0));
        self.cv.notify_one();
        true
    }

    fn close_with_end(&self, end_event: Event) {
        let mut q = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if q.closed {
            return;
        }
        q.closed = true;
        q.queue.push_back((Msg::Event(end_event), 0));
        q.queue.push_back((Msg::Stop, 0));
        self.cv.notify_all();
    }

    fn recv_timeout(&self, timeout: Duration) -> Option<Msg> {
        let mut q = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if q.queue.is_empty() {
            let (guard, _) = self
                .cv
                .wait_timeout_while(q, timeout, |state| state.queue.is_empty())
                .unwrap_or_else(|e| e.into_inner());
            q = guard;
        }
        let (msg, est) = q.queue.pop_front()?;
        if matches!(msg, Msg::Event(_)) {
            q.queued_events = q.queued_events.saturating_sub(1);
            q.queued_bytes = q.queued_bytes.saturating_sub(est);
        }
        Some(msg)
    }
}

struct Running {
    channel: Arc<Channel>,
    handle: Option<JoinHandle<()>>,
    started: Instant,
    expires_at: Option<u64>,
    id: String,
    shared: Arc<Shared>,
}

impl Running {
    fn accepts_events_at(&self, now: u64) -> bool {
        self.expires_at.is_none_or(|end| now < end)
            && !self.shared.privacy_suspended.load(Ordering::Acquire)
    }
}

/// What the settings screen shows about the running diary.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// Session being written, if any.
    pub session: Option<String>,
    /// Writing stopped after an error (disk full...).
    pub failed: bool,
    /// Events lost because the writer could not keep up.
    pub dropped: u64,
}

/// The diary of this run of the program. One per program, usually in a
/// `static`.
pub struct Recorder {
    running: Mutex<Option<Running>>,
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}

impl Recorder {
    /// Ownership belongs to the local app and stays outside exported diary data.
    pub const OWNER_FILE: &'static str = "vehicle-owner.json";
    pub const fn new() -> Self {
        Self {
            running: Mutex::new(None),
        }
    }

    /// Starts a session in folder `root` (nothing when one is already
    /// running) and returns its name. `info`: versions, system and settings,
    /// written to `sessao.json` after the privacy filter.
    pub fn start(&self, root: &Path, privacy: Privacy, info: Value) -> Result<String> {
        self.start_with(root, privacy, info, Limits::default())
    }

    /// Starts or renews a session whose events stop at `expires_at` (UTC ms).
    pub fn start_until(
        &self,
        root: &Path,
        privacy: Privacy,
        info: Value,
        expires_at: u64,
    ) -> Result<String> {
        self.start_session(
            root,
            privacy,
            info,
            Limits::default(),
            Some(expires_at),
            None,
            &[],
            None,
            None,
        )
    }

    pub fn start_owned_until(
        &self,
        root: &Path,
        privacy: Privacy,
        info: Value,
        expires_at: u64,
        owner: &[u8],
    ) -> Result<String> {
        self.start_session(
            root,
            privacy,
            info,
            Limits::default(),
            Some(expires_at),
            Some(owner),
            &[],
            None,
            None,
        )
    }

    /// Starts or renews an owned session, seeding `Redactor` with `names` and `vin`
    /// before writing `sessao.json` to disk.
    #[allow(clippy::too_many_arguments)]
    pub fn start_owned_until_with_secrets(
        &self,
        root: &Path,
        privacy: Privacy,
        info: Value,
        expires_at: u64,
        owner: &[u8],
        names: &[&str],
        vin: Option<&str>,
        archive: Option<&Path>,
    ) -> Result<String> {
        self.start_session(
            root,
            privacy,
            info,
            Limits::default(),
            Some(expires_at),
            Some(owner),
            names,
            vin,
            archive,
        )
    }

    pub fn start_with(
        &self,
        root: &Path,
        privacy: Privacy,
        info: Value,
        limits: Limits,
    ) -> Result<String> {
        self.start_session(root, privacy, info, limits, None, None, &[], None, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn start_session(
        &self,
        root: &Path,
        privacy: Privacy,
        mut info: Value,
        limits: Limits,
        expires_at: Option<u64>,
        owner: Option<&[u8]>,
        names: &[&str],
        vin: Option<&str>,
        archive: Option<&Path>,
    ) -> Result<String> {
        let mut guard = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = guard.as_mut() {
            if privacy == Privacy::Private {
                r.channel.push_control(Msg::Privacy(privacy, None));
            }
            r.channel
                .push_control(Msg::Names(names.iter().map(|s| s.to_string()).collect()));
            if let Some(vin) = vin {
                r.channel.push_control(Msg::Vin(vin.into()));
            }
            r.channel.push_control(Msg::Learn(info));
            if expires_at.is_some() {
                r.expires_at = expires_at;
            }
            return Ok(r.id.clone());
        }
        std::fs::create_dir_all(root)?;
        let now = now_ms();
        let id = available_id(root, archive, session_name(now))?;
        let dir = root.join(&id);
        std::fs::create_dir(&dir)?;
        let mut redactor = Redactor::for_export(privacy, None, None);
        redactor.add_names(names);
        if let Some(vin) = vin {
            redactor.add_vin(vin);
        }
        if let Value::Object(m) = &mut info {
            m.insert("session".into(), json!(id));
            m.insert("started_at".into(), json!(iso_ms(now)));
            m.insert("started_at_unix_ms".into(), json!(now));
            m.insert("privacy".into(), serde_json::to_value(privacy)?);
        }
        redactor.value(&mut info);
        let prepared = std::fs::write(dir.join(INFO_FILE), serde_json::to_vec_pretty(&info)?)
            .and_then(|()| {
                owner.map_or(Ok(()), |owner| {
                    std::fs::write(dir.join(Self::OWNER_FILE), owner)
                })
            });
        if let Err(error) = prepared {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(error.into());
        }
        prune_root(root, &id, limits.root);

        let channel = Arc::new(Channel::new(QUEUE));
        let shared = Arc::new(Shared::default());
        let cleanup = |_: &std::io::Error| {
            let _ = std::fs::remove_dir_all(&dir);
        };
        let file = open(&dir, 1).inspect_err(cleanup)?;
        let mut w = Writer {
            root: root.to_owned(),
            dir: dir.clone(),
            id: id.clone(),
            limits,
            files: vec![(1, 0)],
            out: BufWriter::new(file),
            redactor,
            last_tx_ms: None,
            shared: shared.clone(),
        };
        let rx = Arc::clone(&channel);
        let handle = std::thread::Builder::new()
            .name("debug-diary".into())
            .spawn(move || w.run(&rx))
            .inspect_err(cleanup)?;
        *guard = Some(Running {
            channel,
            handle: Some(handle),
            started: Instant::now(),
            expires_at,
            id: id.clone(),
            shared,
        });
        drop(guard);
        self.record(Cat::System, None, "session started", None);
        Ok(id)
    }

    /// Whether a session is being written.
    pub fn is_on(&self) -> bool {
        self.running
            .lock()
            .is_ok_and(|g| g.as_ref().is_some_and(|r| r.accepts_events_at(now_ms())))
    }

    pub fn status(&self) -> Status {
        let g = self.running.lock().unwrap_or_else(|e| e.into_inner());
        g.as_ref().map_or_else(Status::default, |r| Status {
            session: Some(r.id.clone()),
            failed: r.shared.failed.load(Ordering::Relaxed),
            dropped: r.shared.dropped.load(Ordering::Relaxed),
        })
    }

    /// Notes one event. Costs almost nothing when the diary is off.
    pub fn record(&self, cat: Cat, dir: Option<Dir>, text: &str, data: Option<Value>) {
        self.record_inner(cat, dir, text, data, false);
    }

    /// Best-effort non-blocking event admission for panic hooks.
    pub fn try_record(&self, cat: Cat, dir: Option<Dir>, text: &str, data: Option<Value>) {
        self.record_inner(cat, dir, text, data, true);
    }

    fn record_inner(
        &self,
        cat: Cat,
        dir: Option<Dir>,
        text: &str,
        data: Option<Value>,
        nonblocking: bool,
    ) {
        let now = now_ms();
        let (channel, shared, ms) = {
            let guard = if nonblocking {
                let Ok(g) = self.running.try_lock() else {
                    return;
                };
                g
            } else {
                let Ok(g) = self.running.lock() else {
                    return;
                };
                g
            };
            let Some(r) = guard.as_ref() else { return };
            if !r.accepts_events_at(now) {
                return;
            }
            (
                Arc::clone(&r.channel),
                Arc::clone(&r.shared),
                r.started.elapsed().as_millis() as u64,
            )
        };
        let mut text = text.to_owned();
        if text.len() > MAX_TEXT {
            let mut cut = MAX_TEXT;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
            text.push_str(" …[cortado]");
        }
        let data = data.map(cap_event_data);
        let e = Event {
            t: iso_ms(now),
            ms,
            cat,
            dir,
            text,
            dur_ms: None,
            data,
        };
        channel.try_push_event(e, &shared, nonblocking);
    }

    fn send_control(&self, msg: Msg) -> bool {
        let channel = {
            let Ok(g) = self.running.lock() else {
                return false;
            };
            let Some(r) = g.as_ref() else {
                return false;
            };
            // Control messages must survive a pause or expiration so renewed sessions stay private.
            Arc::clone(&r.channel)
        };
        channel.push_control(msg)
    }

    /// Whether a session is being written (returns `false` without blocking if the lock is currently held).
    pub fn try_is_on(&self) -> bool {
        self.running
            .try_lock()
            .is_ok_and(|g| g.as_ref().is_some_and(|r| r.accepts_events_at(now_ms())))
    }

    /// A name to hide (profile name, plate).
    pub fn add_name(&self, name: &str) {
        self.send_control(Msg::Name(name.to_owned()));
    }

    /// Adds a batch of names to hide in one message.
    pub fn add_names(&self, names: Vec<String>) {
        if !names.is_empty() {
            self.send_control(Msg::Names(names));
        }
    }

    /// A chassis number to hide, also spelled in hex.
    pub fn add_vin(&self, vin: &str) {
        self.send_control(Msg::Vin(vin.to_owned()));
    }

    /// Learns private values of a settings snapshot (under `profile`...).
    pub fn learn(&self, v: Value) {
        self.send_control(Msg::Learn(v));
    }

    /// The privacy switch changed.
    pub fn set_privacy(&self, p: Privacy) {
        self.send_control(Msg::Privacy(p, None));
    }

    /// A late writer acknowledgement must never reopen admission.
    pub fn set_privacy_confirmed(&self, p: Privacy, timeout: Duration) -> bool {
        self.confirm_privacy_then(p, timeout, || true)
    }

    /// The caller serializes changes and diary lifecycle. Admit new events
    /// only after the writer and the persisted preference both agree.
    pub fn confirm_privacy_then(
        &self,
        p: Privacy,
        timeout: Duration,
        commit: impl FnOnce() -> bool,
    ) -> bool {
        let Some(deadline) = Instant::now().checked_add(timeout) else {
            return false;
        };
        let (channel, shared) = {
            let Some(g) = lock_before(&self.running, deadline) else {
                return false;
            };
            let Some(r) = g.as_ref() else {
                drop(g);
                return commit();
            };
            r.shared.privacy_suspended.store(true, Ordering::Release);
            (Arc::clone(&r.channel), Arc::clone(&r.shared))
        };
        let (tx, rx) = mpsc::channel();
        if !channel.push_control_before(Msg::Privacy(p, Some(tx)), deadline)
            || !rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap_or(false)
            || !commit()
        {
            return false;
        }
        shared.privacy_suspended.store(false, Ordering::Release);
        true
    }

    fn acquire_channel_before(
        &self,
        id: Option<&str>,
        deadline: Instant,
    ) -> Option<Option<Arc<Channel>>> {
        let g = lock_before(&self.running, deadline)?;
        Some(
            g.as_ref()
                .filter(|r| id.is_none_or(|want| r.id == want))
                .map(|r| Arc::clone(&r.channel)),
        )
    }

    /// Waits (at most `timeout` total across acquisition, admission and writer
    /// confirmation) until everything noted so far is flushed to disk without error.
    pub fn flush(&self, timeout: Duration) -> bool {
        let Some(deadline) = Instant::now().checked_add(timeout) else {
            return false;
        };
        let Some(maybe_channel) = self.acquire_channel_before(None, deadline) else {
            return false;
        };
        let Some(channel) = maybe_channel else {
            return true;
        };
        let (tx, rx) = mpsc::channel();
        if !channel.push_control_before(Msg::Flush(tx), deadline) {
            return false;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        rx.recv_timeout(remaining).unwrap_or(false)
    }

    /// A busy or failed live diary must not produce a partial export.
    /// `timeout` bounds lock acquisition, admission and disk flush confirmation.
    pub fn flush_for_export(&self, id: &str, timeout: Duration) -> bool {
        let Some(deadline) = Instant::now().checked_add(timeout) else {
            return false;
        };
        let Some(maybe_channel) = self.acquire_channel_before(Some(id), deadline) else {
            return false;
        };
        let Some(channel) = maybe_channel else {
            return true;
        };
        let (tx, rx) = mpsc::channel();
        if !channel.push_control_before(Msg::Flush(tx), deadline) {
            return false;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        rx.recv_timeout(remaining).unwrap_or(false)
    }

    /// Ends the session: stops new admissions immediately, writes queued items
    /// and closes the files.
    pub fn stop(&self) {
        let running = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(mut r) = running {
            let e = Event {
                t: iso_ms(now_ms()),
                ms: r.started.elapsed().as_millis() as u64,
                cat: Cat::System,
                dir: None,
                text: "session ended".into(),
                dur_ms: None,
                data: None,
            };
            r.channel.close_with_end(e);
            if let Some(h) = r.handle.take() {
                let _ = h.join();
            }
        }
    }
}

fn open(dir: &Path, n: u32) -> std::io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(events_file(n)))
}

struct Writer {
    root: PathBuf,
    dir: PathBuf,
    id: String,
    limits: Limits,
    /// Files of the session still on disk: number and size.
    files: Vec<(u32, u64)>,
    out: BufWriter<File>,
    redactor: Redactor,
    last_tx_ms: Option<u64>,
    shared: Arc<Shared>,
}

impl Writer {
    fn run(&mut self, rx: &Channel) {
        loop {
            match rx.recv_timeout(FLUSH_EVERY) {
                Some(Msg::Event(e)) => self.write(e),
                Some(Msg::Name(n)) => self.redactor.add_name(&n),
                Some(Msg::Names(names)) => self.redactor.add_names(names),
                Some(Msg::Vin(v)) => self.redactor.add_vin(&v),
                Some(Msg::Learn(v)) => self.redactor.learn(&v),
                Some(Msg::Privacy(p, ack)) => {
                    self.redactor.set_privacy(p);
                    if let Some(ack) = ack {
                        let _ = ack.send(!self.failed());
                    }
                }
                Some(Msg::Flush(ack)) => {
                    self.flush();
                    let _ = ack.send(!self.failed());
                }
                Some(Msg::Stop) => {
                    self.flush();
                    return;
                }
                None => self.flush(),
            }
        }
    }

    fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Relaxed)
    }

    fn fail(&self) {
        self.shared.failed.store(true, Ordering::Relaxed);
    }

    fn flush(&mut self) {
        if !self.failed() && self.out.flush().is_err() {
            self.fail();
        }
    }

    fn write(&mut self, mut e: Event) {
        if self.failed() {
            return;
        }
        if e.cat == Cat::Elm {
            match e.dir {
                Some(Dir::Tx) => self.last_tx_ms = Some(e.ms),
                Some(Dir::Rx) => {
                    let tx = self.last_tx_ms.take();
                    e.dur_ms = e.dur_ms.or_else(|| tx.map(|t| e.ms.saturating_sub(t)));
                }
                _ => {}
            }
        }
        self.redactor.event(&mut e);
        let Ok(mut line) = serde_json::to_vec(&e) else {
            return;
        };
        line.push(b'\n');
        let mut len = line.len() as u64;
        if len > self.limits.file {
            e.data = Some(serde_json::json!({ "truncated": true, "bytes": len }));
            if e.text.len() > 256 {
                let mut cut = 256;
                while !e.text.is_char_boundary(cut) {
                    cut -= 1;
                }
                e.text.truncate(cut);
                e.text.push_str(" …[cortado]");
            }
            let Ok(mut shrunk) = serde_json::to_vec(&e) else {
                return;
            };
            shrunk.push(b'\n');
            len = shrunk.len() as u64;
            if len > self.limits.file {
                return;
            }
            line = shrunk;
        }
        let current = self.files.last().map_or(0, |f| f.1);
        if current > 0
            && current.saturating_add(len) > self.limits.file
            && self.rotate(e.ms).is_err()
        {
            self.fail();
            return;
        }
        if self.out.write_all(&line).is_err() {
            self.fail();
            return;
        }
        if let Some(f) = self.files.last_mut() {
            f.1 += len;
        }
    }

    /// Starts the next file and keeps the session and the folder within
    /// their limits.
    fn rotate(&mut self, ms: u64) -> std::io::Result<()> {
        self.out.flush()?;
        let next = self.files.last().map_or(1, |f| f.0) + 1;
        self.out = BufWriter::new(open(&self.dir, next)?);
        self.files.push((next, 0));
        let mut dropped = Vec::new();
        // The first file and the new one always stay.
        while self.files.iter().map(|f| f.1).fold(0, u64::saturating_add) > self.limits.session
            && self.files.len() > 2
        {
            let (n, _) = self.files.remove(1);
            let _ = std::fs::remove_file(self.dir.join(events_file(n)));
            dropped.push(events_file(n));
        }
        if !dropped.is_empty() {
            let note = Event {
                t: iso_ms(now_ms()),
                ms,
                cat: Cat::System,
                dir: None,
                text: "older part of the session removed to stay within the size limit".into(),
                dur_ms: None,
                data: Some(json!({ "removed_files": dropped })),
            };
            let mut line = serde_json::to_vec(&note).unwrap_or_default();
            line.push(b'\n');
            self.out.write_all(&line)?;
            if let Some(f) = self.files.last_mut() {
                f.1 += line.len() as u64;
            }
        }
        prune_root(&self.root, &self.id, self.limits.root);
        Ok(())
    }
}

fn available_id(root: &Path, archive: Option<&Path>, base: String) -> std::io::Result<String> {
    let mut id = base.clone();
    let mut n = 1;
    while root.join(&id).try_exists()?
        || archive
            .map(|p| p.join(&id).try_exists())
            .transpose()?
            .unwrap_or(false)
    {
        if n >= 9999 {
            return Err(std::io::ErrorKind::AlreadyExists.into());
        }
        n += 1;
        id = format!("{base}_{n}");
    }
    Ok(id)
}

/// Drops the oldest sessions (never `keep`) while the folder is over `max`.
fn prune_root(root: &Path, keep: &str, max: u64) {
    let mut sessions = read::sessions_on_disk(root);
    let mut total: u64 = sessions.iter().map(|s| s.1).fold(0, u64::saturating_add);
    sessions.sort();
    for (id, bytes) in sessions {
        if total <= max {
            break;
        }
        // An owned source is still awaiting publication in History.
        if id != keep
            && root
                .join(&id)
                .join(Recorder::OWNER_FILE)
                .try_exists()
                .is_ok_and(|exists| !exists)
            && std::fs::remove_dir_all(root.join(&id)).is_ok()
        {
            total = total.saturating_sub(bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn folder(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("obd-debug-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn lines(dir: &Path) -> Vec<Event> {
        read::events(
            dir.parent().unwrap(),
            dir.file_name().unwrap().to_str().unwrap(),
        )
        .collect()
    }

    #[test]
    fn avoids_ids_already_published_in_the_same_second() {
        let root = folder("collisions");
        let archive = root.join("history");
        let base = session_name(now_ms());
        std::fs::create_dir_all(archive.join(&base)).unwrap();
        std::fs::create_dir_all(root.join(format!("{base}_2"))).unwrap();
        assert_eq!(
            available_id(&root, Some(&archive), base.clone()).unwrap(),
            format!("{base}_3")
        );
    }

    #[test]
    fn a_scoped_diary_writes_its_owner_outside_the_exposed_diary_info() {
        let root = folder("owner");
        let rec = Recorder::new();
        let owner = br#"{"profileId":"only-local"}"#;
        let id = rec
            .start_owned_until(&root, Privacy::Private, json!({}), now_ms() + 60_000, owner)
            .unwrap();
        rec.stop();
        prune_root(&root, "another-session", 0);
        assert_eq!(
            std::fs::read(root.join(&id).join(Recorder::OWNER_FILE)).unwrap(),
            owner
        );
        assert!(
            !read::info(&root, &id)
                .unwrap()
                .to_string()
                .contains("only-local")
        );
    }

    #[test]
    fn writes_times_answers_and_filters() {
        let root = folder("write");
        let rec = Recorder::new();
        assert!(!rec.is_on());
        rec.record(Cat::Elm, Some(Dir::Tx), "ignored while off", None);
        let id = rec
            .start(&root, Privacy::Private, json!({"app": "0.9.0", "profile": "Carro do Samuel", "folder": r"C:\Users\samue\x"}))
            .unwrap();
        assert!(rec.is_on());
        assert_eq!(
            rec.start(&root, Privacy::Private, json!({})).unwrap(),
            id,
            "one session per run"
        );
        rec.add_name("Carro do Samuel");
        rec.record(Cat::Elm, Some(Dir::Tx), "010C", None);
        std::thread::sleep(Duration::from_millis(20));
        rec.record(Cat::Elm, Some(Dir::Rx), "41 0C 1A F8", None);
        rec.record(Cat::Ui, None, "screen Carro do Samuel", None);
        {
            let _busy = rec.running.lock().unwrap();
            assert!(!rec.flush_for_export(&id, Duration::ZERO));
        }
        assert!(rec.flush_for_export(&id, Duration::from_secs(5)));
        assert_eq!(rec.status().session.as_deref(), Some(id.as_str()));
        rec.stop();
        assert!(!rec.is_on());

        let info = std::fs::read_to_string(root.join(&id).join(INFO_FILE)).unwrap();
        assert!(
            !info.contains("Samuel") && !info.contains("samue\\") && info.contains("0.9.0"),
            "{info}"
        );
        let ev = lines(&root.join(&id));
        assert_eq!(ev.first().unwrap().text, "session started");
        assert_eq!(ev.last().unwrap().text, "session ended");
        let rx = ev.iter().find(|e| e.dir == Some(Dir::Rx)).unwrap();
        assert!(rx.dur_ms.unwrap() >= 15, "{rx:?}");
        assert!(ev.iter().all(|e| !e.text.contains("Samuel")));
        assert!(ev.iter().all(|e| e.text != "ignored while off"));
    }

    #[test]
    fn expired_diary_stops_accepting_events_before_it_closes() {
        let root = folder("expires");
        let rec = Recorder::new();
        let id = rec
            .start_until(&root, Privacy::Private, json!({}), now_ms() + 60_000)
            .unwrap();
        rec.record(Cat::Ui, None, "before expiration", None);

        assert_eq!(
            rec.start_until(&root, Privacy::Private, json!({}), now_ms())
                .unwrap(),
            id
        );
        assert!(!rec.is_on());
        rec.record(Cat::Ui, None, "after expiration", None);
        rec.stop();
        rec.stop();

        let ev = lines(&root.join(&id));
        assert!(ev.iter().any(|e| e.text == "before expiration"));
        assert!(ev.iter().all(|e| e.text != "after expiration"));
        assert_eq!(ev.iter().filter(|e| e.text == "session ended").count(), 1);
        assert_eq!(rec.status().session, None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_saved_file_path_outside_the_users_folder_hides_the_windows_name() {
        let root = folder("saved-path");
        let rec = Recorder::new();
        let id = rec.start(&root, Privacy::Private, json!({})).unwrap();
        // The program adds the Windows user name to the names to hide.
        rec.add_name("Samuel Vieceli");
        rec.record(
            Cat::System,
            None,
            "file saved",
            Some(json!({"kind": "pdf", "path": r"D:\Samuel Vieceli\obd2\a.pdf"})),
        );
        rec.record(
            Cat::System,
            None,
            "file saved",
            Some(json!({"kind": "pdf", "path": r"C:\Users\samue\AppData\a.pdf"})),
        );
        rec.flush(Duration::from_secs(5));
        rec.stop();
        let ev = lines(&root.join(&id));
        let saved: Vec<String> = ev
            .iter()
            .filter(|e| e.text == "file saved")
            .map(|e| e.data.as_ref().unwrap().to_string())
            .collect();
        assert_eq!(saved.len(), 2);
        assert!(
            saved
                .iter()
                .all(|s| !s.contains("Samuel") && !s.contains("samue\\")),
            "{saved:?}"
        );
        assert!(saved.iter().all(|s| s.contains("pdf")));
    }

    #[test]
    fn files_rotate_and_sizes_stay_bounded() {
        let root = folder("rotate");
        // An old session that must go when the folder is full.
        let old = root.join("2020-01-01_00-00-00");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join(events_file(1)), vec![b'x'; 40_000]).unwrap();

        let rec = Recorder::new();
        let limits = Limits {
            file: 4_000,
            session: 20_000,
            root: 30_000,
        };
        let id = rec
            .start_with(&root, Privacy::Private, json!({}), limits)
            .unwrap();
        for i in 0..1_000 {
            rec.record(
                Cat::Elm,
                Some(Dir::Rx),
                &format!("41 0C {i:04} padding padding padding padding"),
                None,
            );
        }
        rec.stop();
        assert!(!old.exists(), "oldest session dropped");
        let dir = root.join(&id);
        let total: u64 = std::fs::read_dir(&dir)
            .unwrap()
            .map(|f| f.unwrap().metadata().unwrap().len())
            .sum();
        assert!(total <= 20_000 + 4_000 + 1_000, "{total}");
        assert!(dir.join(events_file(1)).exists(), "first file kept");
        let ev = lines(&dir);
        assert!(ev.iter().any(|e| e.text.starts_with("older part")));
        assert_eq!(ev.last().unwrap().text, "session ended");
    }

    #[test]
    fn a_vanished_folder_stops_quietly() {
        let root = folder("vanish");
        let rec = Recorder::new();
        let limits = Limits {
            file: 300,
            ..Limits::default()
        };
        rec.start_with(&root, Privacy::Full, json!({}), limits)
            .unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        for _ in 0..50 {
            rec.record(Cat::Ui, None, "click click click click click click", None);
        }
        rec.flush(Duration::from_secs(5));
        // On some systems an open file still takes writes after its folder
        // is removed; then nothing failed, which is fine too.
        let st = rec.status();
        assert!(st.session.is_some());
        rec.stop();
    }

    #[test]
    fn start_owned_with_secrets_masks_portable_user_and_profile_in_sessao_json() {
        let root = folder("initial-secrets");
        let rec = Recorder::new();
        let id = rec
            .start_owned_until_with_secrets(
                &root,
                Privacy::Private,
                json!({
                    "data_folder": r"D:\SamuelVieceli\obd2",
                    "program": r"D:\SamuelVieceli\obd2\obd2.exe",
                    "note": "Carro do Onix",
                }),
                now_ms() + 60_000,
                br#"{"profileId":"p1"}"#,
                &["SamuelVieceli", "Onix"],
                Some("9BWZZZ377VT004251"),
                None,
            )
            .unwrap();
        rec.stop();
        let info = std::fs::read_to_string(root.join(&id).join(INFO_FILE)).unwrap();
        assert!(!info.contains("SamuelVieceli"), "{info}");
        assert!(!info.contains("Onix"), "{info}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn f8_full_queue_orders_controls_bounds_flush_and_suspends_unconfirmed_privacy() {
        let ev = |txt: &str| Event {
            t: String::new(),
            ms: 0,
            cat: Cat::Ui,
            dir: None,
            text: txt.into(),
            dur_ms: None,
            data: None,
        };
        let ch = Channel::new(2);
        let shared = Shared::default();
        ch.try_push_event(ev("e1"), &shared, false);
        ch.try_push_event(ev("e2"), &shared, false);
        ch.try_push_event(ev("e3-drop"), &shared, false);
        assert_eq!(shared.dropped.load(Ordering::Relaxed), 1);

        // Critical controls admit without blocking even on a full event queue, preserving FIFO order.
        assert!(ch.push_control(Msg::Name("Segredo".into())));
        assert!(ch.push_control(Msg::Privacy(Privacy::Private, None)));
        ch.close_with_end(ev("end"));
        // Closed channel rejects late admissions so nothing leaks into another session.
        assert!(!ch.push_control(Msg::Name("Tardio".into())));
        ch.try_push_event(ev("late"), &shared, false);

        assert!(matches!(ch.recv_timeout(Duration::ZERO), Some(Msg::Event(e)) if e.text == "e1"));
        assert!(matches!(ch.recv_timeout(Duration::ZERO), Some(Msg::Event(e)) if e.text == "e2"));
        assert!(matches!(ch.recv_timeout(Duration::ZERO), Some(Msg::Name(n)) if n == "Segredo"));
        assert!(matches!(
            ch.recv_timeout(Duration::ZERO),
            Some(Msg::Privacy(Privacy::Private, None))
        ));
        assert!(matches!(ch.recv_timeout(Duration::ZERO), Some(Msg::Event(e)) if e.text == "end"));
        assert!(matches!(ch.recv_timeout(Duration::ZERO), Some(Msg::Stop)));
        assert!(ch.recv_timeout(Duration::ZERO).is_none());

        // Total flush deadline covers lock contention; unconfirmed Private suspends admission; failed write returns false.
        let rec = Recorder::new();
        let ch_paused = Arc::new(Channel::new(2));
        let sh_paused = Arc::new(Shared::default());
        *rec.running.lock().unwrap() = Some(Running {
            channel: Arc::clone(&ch_paused),
            handle: None,
            started: Instant::now(),
            expires_at: None,
            id: "2026-12-14_12-00-00".into(),
            shared: Arc::clone(&sh_paused),
        });
        assert!(!rec.set_privacy_confirmed(Privacy::Full, Duration::from_millis(20)));
        assert!(!rec.is_on());
        if let Some(Msg::Privacy(_, Some(late))) = ch_paused.recv_timeout(Duration::ZERO) {
            assert!(late.send(true).is_err());
        } else {
            panic!("expected delayed confirmation");
        }
        assert!(!rec.is_on());
        assert!(!rec.set_privacy_confirmed(Privacy::Private, Duration::from_millis(20)));
        assert!(sh_paused.privacy_suspended.load(Ordering::Acquire));
        assert!(!rec.is_on());

        rec.add_name("Novo");
        rec.add_vin("9AX456");
        assert!(matches!(
            ch_paused.recv_timeout(Duration::ZERO),
            Some(Msg::Privacy(..))
        ));
        assert!(matches!(
            ch_paused.recv_timeout(Duration::ZERO),
            Some(Msg::Name(_))
        ));
        assert!(matches!(
            ch_paused.recv_timeout(Duration::ZERO),
            Some(Msg::Vin(_))
        ));
        assert!(!rec.flush(Duration::MAX));
        // Contended lock: panic-hook try_record never blocks and flush respects total timeout.
        let guard = rec.running.lock().unwrap();
        let t0 = Instant::now();
        rec.try_record(Cat::Error, None, "crash", None);
        assert!(!rec.flush(Duration::from_millis(25)));
        assert!(t0.elapsed() < Duration::from_millis(250));
        drop(guard);

        // Writer failure makes confirmed flush return false (distinguishing processed vs written).
        let root = folder("f8-failed");
        let rec2 = Recorder::new();
        let id = rec2.start(&root, Privacy::Full, json!({})).unwrap();
        assert!(rec2.set_privacy_confirmed(Privacy::Private, Duration::from_secs(2)));
        rec2.running
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .shared
            .failed
            .store(true, Ordering::Relaxed);
        assert!(!rec2.flush_for_export(&id, Duration::from_secs(1)));
        rec2.stop();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn event_data_cap_queue_bytes_and_suspended_dropped_are_enforced() {
        let huge = json!({ "blob": "x".repeat(MAX_DATA_BYTES + 1024) });
        let capped = cap_event_data(huge);
        assert_eq!(capped["truncated"], true);

        let small = json!({ "ok": true });
        assert_eq!(cap_event_data(small.clone()), small);

        let ch = Channel::with_byte_limit(100, 300);
        let shared = Shared {
            failed: AtomicBool::new(false),
            dropped: AtomicU64::new(0),
            privacy_suspended: AtomicBool::new(false),
        };
        let make_ev = |text: &str| Event {
            t: "2026-12-20T00:00:00.000Z".into(),
            ms: 0,
            cat: Cat::Ui,
            dir: None,
            text: text.into(),
            dur_ms: None,
            data: None,
        };
        // First event (~138 B) fits; second (~138 B) fits; third exceeds 300 B -> dropped.
        ch.try_push_event(make_ev("1234567890"), &shared, false);
        ch.try_push_event(make_ev("1234567890"), &shared, false);
        ch.try_push_event(make_ev("1234567890"), &shared, false);
        assert_eq!(shared.dropped.load(Ordering::Relaxed), 1);

        // Draining frees queued_bytes so a new event is accepted again.
        assert!(ch.recv_timeout(Duration::from_millis(50)).is_some());
        shared.privacy_suspended.store(true, Ordering::Release);
        ch.try_push_event(make_ev("1234567890"), &shared, false);
        assert_eq!(shared.dropped.load(Ordering::Relaxed), 2);
        shared.privacy_suspended.store(false, Ordering::Release);
        ch.try_push_event(make_ev("1234567890"), &shared, false);
        assert_eq!(shared.dropped.load(Ordering::Relaxed), 2);

        // Dropping when closed does NOT increment dropped.
        ch.close_with_end(make_ev("end"));
        ch.try_push_event(make_ev("after-close"), &shared, false);
        assert_eq!(shared.dropped.load(Ordering::Relaxed), 2);
    }
}
