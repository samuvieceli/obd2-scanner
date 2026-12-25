//! Reading the debug sessions: list, events in order, summary.
//!
//! Everything that leaves the program (export, AI) goes through
//! [`filtered`], which runs the privacy filter again with the switch as it
//! is now, so a session written in Full mode is still hidden in Private.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::redact::Redactor;
use super::{Cat, Dir, Event, INFO_FILE, valid_session};
#[cfg(test)]
use crate::privacy::HIDDEN;
use crate::privacy::Privacy;
use crate::{Error, Result};

/// One session, as listed on the settings screen and to the AI.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SessionEntry {
    pub id: String,
    pub started_at_unix_ms: u64,
    /// Size of its files.
    pub bytes: u64,
    /// Version of the program that wrote it.
    pub app_version: String,
}

/// A finished debug session ready to be sealed into the AI archive.
#[derive(Serialize, Deserialize)]
pub struct DebugCapture {
    pub info: Value,
    pub events: Vec<Event>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    gaps: Vec<usize>,
}

impl DebugCapture {
    pub fn read(root: &Path, id: &str) -> Result<Self> {
        let dir = session_dir(root, id)?;
        let info = read_info(&dir.join(INFO_FILE))?;
        let mut total = 0u64;
        let mut events = Vec::new();
        // Freeze each file at its observed length. Never enumerate again between
        // learning and rendering, even if the live writer rotates the diary.
        let mut gaps = Vec::new();
        let mut previous: u32 = 0;
        let files = numbered_event_files(&dir)?;
        let last = files.last().map(|(number, _)| *number);
        for (number, path) in files {
            if previous.checked_add(1) != Some(number) {
                gaps.push(events.len());
            }
            previous = number;
            let file = regular(&path)?;
            let len = file.metadata()?.len();
            total = total.saturating_add(len);
            if len > 16 * 1024 * 1024 || total > 64 * 1024 * 1024 {
                return Err(std::io::Error::from(std::io::ErrorKind::InvalidData).into());
            }
            let mut input = std::io::Read::take(file, len);
            let mut reader = BufReader::new(&mut input);
            let mut line = Vec::new();
            while reader.read_until(b'\n', &mut line)? > 0 {
                match serde_json::from_slice(&line) {
                    Ok(event) => events.push(event),
                    // The program or the computer stopped in the middle of a
                    // write: only the last line of the diary is lost, not
                    // the diary that tells what happened.
                    Err(_) if last == Some(number) && !line.ends_with(b"\n") => break,
                    Err(error) => return Err(error.into()),
                }
                line.clear();
            }
            if input.limit() != 0 {
                return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
            }
        }
        Ok(Self { info, events, gaps })
    }

    pub fn filtered(self, privacy: Privacy, name: &str, vin: Option<&str>) -> Self {
        self.redact(&mut Redactor::for_export(privacy, Some(name), vin))
    }

    pub(crate) fn redact(mut self, redactor: &mut Redactor) -> Self {
        let privacy = redactor.privacy();
        redactor.learn(&self.info);
        if privacy == Privacy::Private {
            for data in self.events.iter().filter_map(|event| event.data.as_ref()) {
                redactor.learn(data);
            }
        }
        redactor.value(&mut self.info);
        for (index, event) in self.events.iter_mut().enumerate() {
            if privacy == Privacy::Private && self.gaps.binary_search(&index).is_ok() {
                redactor.forget_request();
            }
            redactor.event(event);
        }
        self
    }
}

/// Screen texts that repeat what a label or an error message of the
/// screens said: `click button: <label>`, `screen error: <message>`...
const LABELLED: &[&str] = &[
    "click ",
    "screen error:",
    "unhandled promise:",
    "console.error:",
];

/// The session's initial privacy does not describe every event. Names may
/// be present in labels and are unavailable when reading the diary back.
pub(super) fn hide_label(e: &mut Event, marker: &str) {
    if !matches!(e.cat, Cat::Ui | Cat::Error) || !LABELLED.iter().any(|p| e.text.starts_with(p)) {
        return;
    }
    let head = match e.text.split_once(':') {
        Some((h, _))
            if !h.starts_with("click ")
                || matches!(
                    h,
                    "click button"
                        | "click link"
                        | "click input"
                        | "click select"
                        | "click checkbox"
                ) =>
        {
            h
        }
        _ => "click",
    };
    e.text = format!("{head}: {marker}");
    e.data = None;
}

fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(|f| f.ok()?.metadata().ok())
                .filter(|m| m.is_file())
                .map(|m| m.len())
                .fold(0, u64::saturating_add)
        })
        .unwrap_or(0)
}

/// Session folders in `root` and their size, in no order.
pub fn sessions_on_disk(root: &Path) -> Vec<(String, u64)> {
    let Ok(it) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    it.filter_map(|e| {
        let e = e.ok()?;
        let name = e.file_name().into_string().ok()?;
        (valid_session(&name) && e.file_type().ok()?.is_dir()).then(|| {
            let size = dir_size(&e.path());
            (name, size)
        })
    })
    .collect()
}

pub(super) fn regular(path: &Path) -> std::io::Result<File> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(0o400000 | 0o4000); // O_NOFOLLOW | O_NONBLOCK
    }
    #[cfg(any(target_os = "macos", target_os = "freebsd"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(0x100 | 4); // O_NOFOLLOW | O_NONBLOCK
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let f = opts.open(path)?;
    if !f.metadata()?.is_file() {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(f)
}
fn read_info(path: &Path) -> Result<Value> {
    use std::io::Read;
    const MAX: u64 = 1024 * 1024;
    let mut buf = Vec::new();
    regular(path)?.take(MAX + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidData).into());
    }
    Ok(serde_json::from_slice(&buf)?)
}
/// The details written when the session started (`sessao.json`).
pub fn info(root: &Path, id: &str) -> Result<Value> {
    let dir = session_dir(root, id)?;
    read_info(&dir.join(INFO_FILE))
}

/// The sessions, newest first.
pub fn list(root: &Path) -> Vec<SessionEntry> {
    let mut out: Vec<SessionEntry> = sessions_on_disk(root)
        .into_iter()
        .map(|(id, bytes)| {
            let i = info(root, &id).unwrap_or_default();
            SessionEntry {
                started_at_unix_ms: i["started_at_unix_ms"].as_u64().unwrap_or(0),
                app_version: i["app_version"].as_str().unwrap_or("").to_owned(),
                id,
                bytes,
            }
        })
        .collect();
    out.sort_by(|a, b| b.id.cmp(&a.id));
    out
}

/// The folder of session `id`, refusing names that are not sessions.
pub fn session_dir(root: &Path, id: &str) -> Result<PathBuf> {
    let dir = root.join(id);
    if valid_session(id)
        && std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
    {
        Ok(dir)
    } else {
        Err(Error::NotFound)
    }
}

/// Event files of a session, in order (`eventos-001.jsonl`, ...).
pub fn event_files(dir: &Path) -> Vec<PathBuf> {
    checked_event_files(dir).unwrap_or_default()
}

pub fn checked_event_files(dir: &Path) -> Result<Vec<PathBuf>> {
    Ok(numbered_event_files(dir)?
        .into_iter()
        .map(|(_, path)| path)
        .collect())
}

fn numbered_event_files(dir: &Path) -> Result<Vec<(u32, PathBuf)>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        if let Some(n) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.strip_prefix("eventos-"))
            .and_then(|s| s.strip_suffix(".jsonl"))
            .and_then(|s| s.parse::<u32>().ok())
        {
            files.push((n, entry.path()));
        }
    }
    files.sort();
    Ok(files)
}

/// The events of a session as written (no new filtering). A damaged or
/// half-written line is skipped.
pub fn events(root: &Path, id: &str) -> impl Iterator<Item = Event> {
    let files = session_dir(root, id)
        .map(|d| event_files(&d))
        .unwrap_or_default();
    files.into_iter().flat_map(|path| {
        regular(&path)
            .ok()
            .map(|f| BufReader::new(f).lines())
            .into_iter()
            .flatten()
            .map_while(std::result::Result::ok)
            .filter_map(|l| serde_json::from_str::<Event>(&l).ok())
    })
}

/// The session's details and events with the privacy filter applied now.
pub fn filtered(
    root: &Path,
    id: &str,
    privacy: Privacy,
) -> Result<(Value, impl Iterator<Item = Event>)> {
    filtered_with(root, id, privacy, None, None)
}

/// Variant of [`filtered`] seeding the redactor with `profile_name`, `vin`, and OS user names.
pub fn filtered_with(
    root: &Path,
    id: &str,
    privacy: Privacy,
    profile_name: Option<&str>,
    vin: Option<&str>,
) -> Result<(Value, impl Iterator<Item = Event>)> {
    let mut r = Redactor::for_export(privacy, profile_name, vin);
    let capture = DebugCapture::read(root, id)?.redact(&mut r);
    Ok((capture.info, capture.events.into_iter()))
}

/// Answers of the adapter that tell what went wrong.
const ADAPTER_MESSAGES: &[&str] = &[
    "NO DATA",
    "?",
    "STOPPED",
    "CAN ERROR",
    "BUFFER FULL",
    "BUS BUSY",
    "BUS ERROR",
    "DATA ERROR",
    "FB ERROR",
    "UNABLE TO CONNECT",
    "BUS INIT",
    "LV RESET",
    "ACT ALERT",
    "ERR",
];

/// An `ERRnn` line of the adapter (e.g. `ERR94`), not the word "ERROR".
fn is_numbered_err(line: &str) -> bool {
    line.trim()
        .strip_prefix("ERR")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// One event in a short line, for the context around an error.
pub fn short(e: &Event) -> String {
    short_at(e, e.ms.into())
}
fn short_at(e: &Event, ms: i128) -> String {
    let dir = match e.dir {
        Some(Dir::Tx) => " >",
        Some(Dir::Rx) => " <",
        Some(Dir::Info) => " #",
        None => "",
    };
    let cat = serde_json::to_value(e.cat)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    let mut line = format!("{ms} {cat}{dir} {}", e.text.replace('\n', " | "));
    if let Some(d) = e.dur_ms {
        line.push_str(&format!(" ({d} ms)"));
    }
    line
}

/// Numbers and first clues of a session, for the AI to start from.
pub fn summary(root: &Path, id: &str, privacy: Privacy) -> Result<Value> {
    summary_with(root, id, privacy, None, None)
}

/// Variant of [`summary`] seeding the redactor with `profile_name`, `vin`, and OS user names.
pub fn summary_with(
    root: &Path,
    id: &str,
    privacy: Privacy,
    profile_name: Option<&str>,
    vin: Option<&str>,
) -> Result<Value> {
    let (info, events) = filtered_with(root, id, privacy, profile_name, vin)?;
    Ok(summarize(id, info, events))
}

pub(crate) fn summarize(id: &str, info: Value, events: impl IntoIterator<Item = Event>) -> Value {
    summarize_timed(id, info, events.into_iter().map(|e| (i128::from(e.ms), e)))
}
pub(crate) fn summarize_timed(
    id: &str,
    info: Value,
    events: impl IntoIterator<Item = (i128, Event)>,
) -> Value {
    let mut count = 0u64;
    let mut last_ms = 0u64;
    let mut by_cat: BTreeMap<String, u64> = BTreeMap::new();
    let mut durations: Vec<u64> = Vec::new();
    let mut commands = 0u64;
    let mut messages: BTreeMap<&str, u64> = BTreeMap::new();
    let mut errors: Vec<(String, u64, String, i128)> = Vec::new();
    let mut error_index: HashMap<String, usize> = HashMap::new();
    let mut link: Vec<String> = Vec::new();
    let mut screens: Vec<String> = Vec::new();
    let mut recent: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut first_error: Option<(i128, Event, Vec<String>, Vec<String>)> = None;
    let mut notes: Vec<String> = Vec::new();

    for (ms, e) in events {
        count += 1;
        last_ms = last_ms.max(e.ms);
        let cat = serde_json::to_value(e.cat)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        *by_cat.entry(cat).or_default() += 1;
        match (e.cat, e.dir) {
            (Cat::Elm, Some(Dir::Tx)) => commands += 1,
            (Cat::Elm, Some(Dir::Rx)) => {
                if let Some(d) = e.dur_ms {
                    durations.push(d);
                }
                let upper = e.text.to_ascii_uppercase();
                for m in ADAPTER_MESSAGES {
                    let hit = if *m == "?" {
                        upper.lines().any(|l| l.trim() == "?")
                    } else if *m == "ERR" {
                        // Only the adapter's numbered error (`ERR94`): the
                        // "ERR" inside "CAN ERROR" was counted twice.
                        upper.lines().any(is_numbered_err)
                    } else {
                        upper.contains(m)
                    };
                    if hit {
                        *messages.entry(m).or_default() += 1;
                    }
                }
            }
            (Cat::Link, _) if link.len() < 100 => link.push(format!("{} {}", e.t, e.text)),
            (Cat::Ui, _) if e.text.starts_with("screen ") => {
                screens.push(e.text.clone());
                if screens.len() > 30 {
                    screens.remove(0);
                }
            }
            (Cat::System, _) if e.text.starts_with("older part") => notes.push(e.text.clone()),
            _ => {}
        }
        if let Some((_, _, _, after)) = first_error.as_mut()
            && after.len() < 10
        {
            after.push(short_at(&e, ms));
        }
        if e.cat == Cat::Error {
            let key: String = e.text.chars().take(200).collect();
            match error_index.get(&key) {
                Some(&i) => errors[i].1 += 1,
                None if errors.len() < 50 => {
                    error_index.insert(key.clone(), errors.len());
                    errors.push((key, 1, e.t.clone(), ms));
                }
                None => {}
            }
            if first_error.is_none() {
                first_error = Some((ms, e.clone(), recent.iter().cloned().collect(), Vec::new()));
            }
        }
        recent.push_back(short_at(&e, ms));
        if recent.len() > 20 {
            recent.pop_front();
        }
    }
    durations.sort_unstable();
    let pct = |p: f64| -> Option<u64> {
        (!durations.is_empty())
            .then(|| durations[((durations.len() - 1) as f64 * p).round() as usize])
    };
    let avg = (!durations.is_empty()).then(|| {
        (durations.iter().copied().map(u128::from).sum::<u128>() / durations.len() as u128) as u64
    });
    json!({
        "session": id,
        "details": info,
        "length_s": last_ms / 1000,
        "events": count,
        "by_category": by_cat,
        "adapter": {
            "commands": commands,
            "answers_timed": durations.len(),
            "answer_ms_average": avg,
            "answer_ms_median": pct(0.5),
            "answer_ms_p95": pct(0.95),
            "answer_ms_max": durations.last(),
            "answers_over_1s": durations.iter().filter(|d| **d > 1000).count(),
            "adapter_messages": messages,
        },
        "link_changes": link,
        "errors": errors.iter().map(|(text, n, t, ms)| json!({"text": text, "count": n, "first_at": t, "first_ms": ms})).collect::<Vec<_>>(),
        "first_error": first_error.map(|(ms,e, before, after)| json!({
            "at": e.t,
            "ms": ms,
            "text": e.text,
            "data": e.data,
            "before": before,
            "after": after,
        })),
        "last_screens": screens,
        "notes": notes,
    })
}

/// Deletes one session.
pub fn delete(root: &Path, id: &str) -> Result<()> {
    let dir = session_dir(root, id)?;
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// Deletes every session except `keep` (the one being written).
pub fn delete_all(root: &Path, keep: Option<&str>) -> Result<()> {
    for (id, _) in sessions_on_disk(root) {
        if Some(id.as_str()) != keep {
            std::fs::remove_dir_all(root.join(&id))?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::debug::writer::Recorder;
    use std::time::Duration;

    pub(crate) const VIN: &str = "9BWZZZ377VT004251";

    /// A short session like a failed Bluetooth connection, written in Full
    /// mode (so the VIN is on disk).
    pub(crate) fn sample(tag: &str) -> (PathBuf, String) {
        let root =
            std::env::temp_dir().join(format!("obd-debug-read-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let rec = Recorder::new();
        let id = rec
            .start(
                &root,
                Privacy::Full,
                json!({"app_version": "0.9.0-beta", "settings": {"profile": "Carro do Samuel"}}),
            )
            .unwrap();
        rec.record(Cat::Ui, None, "screen connection", None);
        rec.record(Cat::Link, None, "opening COM5 @ 38400", None);
        rec.record(Cat::Elm, Some(Dir::Tx), "ATZ", None);
        rec.record(Cat::Elm, Some(Dir::Rx), "ELM327 v1.5", None);
        rec.record(Cat::Elm, Some(Dir::Tx), "0902", None);
        let b: Vec<String> = VIN.bytes().map(|b| format!("{b:02X}")).collect();
        rec.record(
            Cat::Elm,
            Some(Dir::Rx),
            &format!(
                "014\n0: 49 02 01 {}\n1: {}\n2: {}",
                b[..3].join(" "),
                b[3..10].join(" "),
                b[10..].join(" ")
            ),
            None,
        );
        rec.record(Cat::Elm, Some(Dir::Tx), "010C", None);
        rec.record(Cat::Elm, Some(Dir::Rx), "NO DATA", None);
        rec.record(Cat::Error, None, "timeout reading rpm", None);
        rec.record(Cat::Error, None, "timeout reading rpm", None);
        rec.record(Cat::Link, None, "reconnecting", None);
        rec.flush(Duration::from_secs(5));
        rec.stop();
        (root, id)
    }

    #[test]
    fn error_words_are_not_counted_again_as_numbered_errors() {
        // Answers of a real connection with the ignition off: "CAN ERROR"
        // and "BUS INIT: ...ERROR" are not the adapter's "ERRnn".
        let answers = [
            "CAN ERROR",
            "BUS INIT: ...ERROR",
            "SEARCHING...\nUNABLE TO CONNECT",
            "ERR94",
            "41 0C 1A F8",
        ];
        let events = answers.iter().map(|text| {
            serde_json::from_value::<Event>(json!({
                "t": "2026-12-03T20:16:00.000Z", "ms": 0, "cat": "elm", "dir": "rx", "text": text,
            }))
            .unwrap()
        });
        let s = summarize("x", json!({}), events);
        let m = &s["adapter"]["adapter_messages"];
        assert_eq!(m["ERR"], 1, "{m}");
        assert_eq!(m["CAN ERROR"], 1, "{m}");
        assert_eq!(m["BUS INIT"], 1, "{m}");
        assert_eq!(m["UNABLE TO CONNECT"], 1, "{m}");
        assert!(is_numbered_err(" ERR94 "));
        assert!(!is_numbered_err("ERROR") && !is_numbered_err("ERR"));
    }

    #[test]
    fn list_events_and_summary() {
        let (root, id) = sample("summary");
        let l = list(&root);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].id, id);
        assert_eq!(l[0].app_version, "0.9.0-beta");
        assert!(l[0].bytes > 0 && l[0].started_at_unix_ms > 0);

        let s = summary(&root, &id, Privacy::Private).unwrap();
        let text = s.to_string();
        assert!(!text.contains("Samuel"), "{text}");
        assert_eq!(s["adapter"]["commands"], 3);
        assert_eq!(s["adapter"]["adapter_messages"]["NO DATA"], 1);
        assert_eq!(s["errors"][0]["count"], 2);
        assert_eq!(s["first_error"]["text"], "timeout reading rpm");
        assert!(
            s["first_error"]["before"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l.as_str().unwrap().contains("NO DATA"))
        );
        assert_eq!(s["link_changes"].as_array().unwrap().len(), 2);

        // Written in Full, read in Private: the VIN bytes are hidden now.
        let (_, ev) = filtered(&root, &id, Privacy::Private).unwrap();
        let rx: Vec<Event> = ev.filter(|e| e.dir == Some(Dir::Rx)).collect();
        assert!(rx[1].text.contains("49 02 01 ** ** **"), "{}", rx[1].text);
        let (_, ev) = filtered(&root, &id, Privacy::Full).unwrap();
        assert!(
            ev.filter(|e| e.dir == Some(Dir::Rx))
                .nth(1)
                .unwrap()
                .text
                .contains("39 42 57")
        );
    }

    fn labelled(tag: &str, written: Privacy) -> (PathBuf, String) {
        let root =
            std::env::temp_dir().join(format!("obd-debug-labels-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let rec = Recorder::new();
        let id = rec
            .start(&root, written, json!({"app_version": "0.9.0"}))
            .unwrap();
        rec.add_name("Meu Compass");
        rec.record(Cat::Ui, None, "screen connection", None);
        rec.record(
            Cat::Ui,
            None,
            "click button: Meu Compass",
            Some(json!({"checked": true})),
        );
        rec.record(
            Cat::Error,
            None,
            "console.error: perfil Meu Compass sumiu",
            Some(json!({"stack": "Error: perfil Meu Compass sumiu", "reason": "Meu Compass"})),
        );
        rec.record(Cat::Error, None, "timeout reading rpm", None);
        rec.flush(Duration::from_secs(5));
        rec.stop();
        (root, id)
    }

    fn texts(root: &Path, id: &str, privacy: Privacy) -> Vec<String> {
        filtered(root, id, privacy)
            .unwrap()
            .1
            .map(|e| e.text)
            .collect()
    }

    #[test]
    fn click_without_delimiter_never_exposes_user_label() {
        let mut e:Event=serde_json::from_value(json!({"ms":0,"t":"","cat":"ui","text":"click button Meu Carro","data":{"label":"Meu Carro"}})).unwrap();
        let mut r = Redactor::new(Privacy::Private);
        r.language(false);
        r.event(&mut e);
        assert_eq!(e.text, "click: [hidden]");
        assert!(e.data.is_none());
    }
    #[test]
    fn labels_of_a_diary_written_in_full_are_hidden_in_private() {
        let (root, id) = labelled("full", Privacy::Full);
        let all = texts(&root, &id, Privacy::Private).join("\n");
        assert!(!all.contains("Compass"), "{all}");
        // What kind of event it was stays; screens and other errors stay.
        assert!(all.contains("click button: [oculto]"), "{all}");
        assert!(all.contains("console.error: [oculto]"), "{all}");
        assert!(all.contains("screen connection") && all.contains("timeout reading rpm"));
        assert!(
            filtered(&root, &id, Privacy::Private)
                .unwrap()
                .1
                .filter(|e| e.text.starts_with("console.error:"))
                .all(|e| e.data.is_none())
        );
        // The same on the way into the AI archive.
        let capture = DebugCapture::read(&root, &id)
            .unwrap()
            .filtered(Privacy::Private, "", None);
        assert!(
            !serde_json::to_string(&capture.events)
                .unwrap()
                .contains("Compass")
        );
        // Full shows them as written.
        assert!(
            texts(&root, &id, Privacy::Full)
                .join("\n")
                .contains("Meu Compass")
        );
    }

    #[test]
    fn initial_privacy_does_not_certify_screen_labels() {
        let (root, id) = labelled("mixed", Privacy::Full);
        let file = root.join(&id).join(INFO_FILE);
        let mut info: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        info["privacy"] = json!("private");
        std::fs::write(&file, serde_json::to_vec(&info).unwrap()).unwrap();
        let all = texts(&root, &id, Privacy::Private).join("\n");
        assert!(!all.contains("Compass"), "{all}");
        assert!(all.contains("click button: [oculto]"), "{all}");
        assert!(all.contains("timeout reading rpm"), "{all}");
        let capture = DebugCapture::read(&root, &id)
            .unwrap()
            .filtered(Privacy::Private, "", None);
        assert!(
            capture
                .events
                .iter()
                .all(|event| !event.text.contains("Compass"))
        );
    }

    #[test]
    fn a_diary_without_the_privacy_note_counts_as_written_in_full() {
        let (root, id) = labelled("old", Privacy::Full);
        let file = root.join(&id).join(INFO_FILE);
        let mut v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        v.as_object_mut().unwrap().remove("privacy");
        std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(
            !texts(&root, &id, Privacy::Private)
                .join("\n")
                .contains("Compass")
        );
    }

    #[test]
    fn rotation_preserves_contiguous_commands_but_not_across_a_missing_file() {
        let (root, id) = sample("missing-part");
        let dir = root.join(&id);
        std::fs::write(
            dir.join("eventos-001.jsonl"),
            r#"{"ms":0,"cat":"elm","dir":"tx","text":"010C"}"#,
        )
        .unwrap();
        let next = dir.join("eventos-002.jsonl");
        std::fs::write(
            &next,
            r#"{"ms":1,"cat":"elm","dir":"rx","text":"41 0C 1A F8"}"#,
        )
        .unwrap();
        assert_eq!(texts(&root, &id, Privacy::Private)[1], "41 0C 1A F8");
        std::fs::remove_file(&next).unwrap();
        std::fs::write(
            dir.join("eventos-003.jsonl"),
            r#"{"ms":3,"cat":"elm","dir":"rx","text":"2:39"}"#,
        )
        .unwrap();
        assert_eq!(texts(&root, &id, Privacy::Private)[1], HIDDEN);
        assert_eq!(texts(&root, &id, Privacy::Full)[1], "2:39");
        delete_all(&root, None).unwrap();
    }

    #[test]
    fn only_session_names_are_read_or_deleted() {
        let (root, id) = sample("names");
        assert!(matches!(info(&root, "../x"), Err(Error::NotFound)));
        assert!(delete(&root, "..").is_err());
        assert_eq!(events(&root, "nope").count(), 0);
        delete_all(&root, Some(&id)).unwrap();
        assert_eq!(list(&root).len(), 1);
        delete(&root, &id).unwrap();
        assert!(list(&root).is_empty());
    }

    #[test]
    fn a_diary_cut_by_a_crash_still_exports_everything_before_the_cut() {
        let (root, id) = sample("cut_tail");
        let dir = session_dir(&root, &id).unwrap();
        let file = checked_event_files(&dir).unwrap().pop().unwrap();
        let whole = DebugCapture::read(&root, &id).unwrap().events.len();
        let original = std::fs::read(&file).unwrap();
        // Cut inside a word, inside an accented letter, and zeros left by a
        // power cut.
        let tails: [&[u8]; 3] = [b"{\"ms\":9,\"te", b"{\"text\":\"liga\xc3", &[0; 64]];
        for tail in tails {
            std::fs::write(&file, [&original[..], tail].concat()).unwrap();
            assert_eq!(DebugCapture::read(&root, &id).unwrap().events.len(), whole);
        }
        // A broken line that was written to the end is damage, not a cut.
        std::fs::write(&file, [&original[..], b"{\"ms\":9\n"].concat()).unwrap();
        assert!(DebugCapture::read(&root, &id).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn numbered_event_files_ignores_directories_and_rejects_huge_info() {
        let (root, id) = sample("read_guards");
        let dir = session_dir(&root, &id).unwrap();
        // A directory disguised as eventos-999.jsonl must be ignored.
        std::fs::create_dir_all(dir.join("eventos-999.jsonl")).unwrap();
        let files = checked_event_files(&dir).unwrap();
        assert!(files.iter().all(|p| !p.ends_with("eventos-999.jsonl")));

        let file = File::create(dir.join("eventos-001.jsonl")).unwrap();
        file.set_len(16 * 1024 * 1024 + 1).unwrap();
        drop(file);
        assert!(DebugCapture::read(&root, &id).is_err());
        // Oversized sessao.json must fail instead of reading unbounded bytes.
        let info_path = dir.join(INFO_FILE);
        let f = File::create(&info_path).unwrap();
        f.set_len(1024 * 1024 + 1).unwrap();
        drop(f);
        assert!(info(&root, &id).is_err());
        assert!(DebugCapture::read(&root, &id).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }
}
