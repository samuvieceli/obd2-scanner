//! Lightweight in-memory debug collection during active trips and pre-connection.
//!
//! Keeps a bounded pre-connection ring buffer (~256 KiB / 512 events) and a
//! per-recording RAM collector (`SessionDebugCollector`) that skips normal live
//! polling ELM chatter when `in_live_poll` is set, while retaining all errors,
//! anomalies, link transitions, setup traffic and 5 s aggregated `perf` metrics.

use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};

use super::{Cat, Dir};
use crate::Result;

pub const MAX_PRECONNECT_EVENTS: usize = 512;
pub const MAX_PRECONNECT_BYTES: usize = 256 * 1024;
pub const MAX_SESSION_EVENTS: usize = 24_000;
pub const MAX_SESSION_BYTES: usize = 4 * 1024 * 1024;
const MAX_DEBUG_JSONL_BYTES: u64 = 16 * 1024 * 1024;

fn rel_ms(event_unix_ms: u64, started_at_unix_ms: u64) -> i64 {
    let delta = i128::from(event_unix_ms) - i128::from(started_at_unix_ms);
    delta.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

pub const SESSION_DEBUG_CATS: [Cat; 7] = [
    Cat::Elm,
    Cat::Link,
    Cat::Error,
    Cat::Ui,
    Cat::Config,
    Cat::System,
    Cat::Perf,
];

pub const SESSION_DEBUG_DIRS: [Dir; 3] = [Dir::Tx, Dir::Rx, Dir::Info];

#[derive(Debug, Clone, PartialEq)]
pub struct CapturedEvent {
    pub unix_ms: u64,
    pub cat: Cat,
    pub dir: Option<Dir>,
    pub dur_ms: Option<u64>,
    pub text: String,
    pub data: Option<Value>,
    pub approx_bytes: usize,
}

impl CapturedEvent {
    pub fn new(
        unix_ms: u64,
        cat: Cat,
        dir: Option<Dir>,
        dur_ms: Option<u64>,
        text: impl Into<String>,
        data: Option<Value>,
    ) -> Self {
        let text = text.into();
        let data_len = data
            .as_ref()
            .map_or(0, |v| serde_json::to_vec(v).map_or(usize::MAX, |b| b.len()));
        let approx_bytes = 64usize.saturating_add(text.len()).saturating_add(data_len);
        Self {
            unix_ms,
            cat,
            dir,
            dur_ms,
            text,
            data,
            approx_bytes,
        }
    }
}

fn parse_hex_bytes(compact: &str) -> Option<Vec<u8>> {
    if compact.len() < 6
        || !compact.len().is_multiple_of(2)
        || !compact.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    (0..compact.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&compact[i..i + 2], 16).ok())
        .collect()
}

fn is_negative_iso_tp_payload(data: &[u8]) -> bool {
    let Some(&pci) = data.first() else {
        return false;
    };
    match pci >> 4 {
        // Single frame: low nibble holds payload length; negative reply is `7F <sid> <nrc>`.
        0 => (pci & 0x0F) >= 3 && data.len() >= 4 && data[1] == 0x7F,
        // First frame: low nibble + next byte hold length, service starts at byte 2.
        1 => data.len() >= 5 && data[2] == 0x7F,
        // Consecutive (`2x`) and flow-control (`3x`) frames never start a service reply.
        _ => false,
    }
}

fn is_negative_obd_line(raw_line: &str) -> bool {
    let trimmed = raw_line.trim().trim_end_matches('>').trim_end();
    if trimmed.is_empty() {
        return false;
    }
    // Unheadered ISO-TP multi-frame (`0: ...` / `1: ...`): only frame 0 starts the message.
    let body = if let Some((prefix, rest)) = trimmed.split_once(':') {
        let idx_str = prefix.trim();
        if idx_str.is_empty() || !idx_str.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        if u32::from_str_radix(idx_str, 16).ok() != Some(0) {
            return false;
        }
        rest
    } else {
        trimmed
    };
    let compact: String = body.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if compact.len() < 6 || !compact.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    if compact.len().is_multiple_of(2) {
        if let Some(bytes) = parse_hex_bytes(&compact) {
            // Unheadered reply starting with `7F <sid> <nrc>` (a 29-bit CAN ID is <= 0x1FFFFFFF,
            // so its first byte is <= 0x1F and never collides with 0x7F).
            if bytes[0] == 0x7F {
                return true;
            }
            if compact.len() >= 16
                && let Ok(id) = u32::from_str_radix(&compact[..8], 16)
                && id <= 0x1FFF_FFFF
                && let Some(data) = parse_hex_bytes(&compact[8..])
            {
                return is_negative_iso_tp_payload(&data);
            }
        }
        return false;
    }
    // Odd nibble count: 11-bit CAN ID (3 nibbles) + PCI + at least 3 payload bytes.
    compact.len() >= 11
        && u32::from_str_radix(&compact[..3], 16).is_ok_and(|id| id <= 0x7FF)
        && parse_hex_bytes(&compact[3..]).is_some_and(|data| is_negative_iso_tp_payload(&data))
}

fn is_negative_obd_response(upper: &str) -> bool {
    upper.lines().any(is_negative_obd_line)
}

/// Returns `true` if an ELM line during live polling represents an anomaly
/// worth keeping even when routine PID traffic is suppressed.
pub fn is_elm_anomaly(dir: Option<Dir>, text: &str) -> bool {
    if dir == Some(Dir::Info) {
        return true;
    }
    let upper = text.to_ascii_uppercase();
    if dir != Some(Dir::Tx) && is_negative_obd_response(&upper) {
        return true;
    }
    [
        "TIMEOUT",
        "ERROR",
        "STOPPED",
        "NO DATA",
        "UNABLE",
        "BUS INIT",
        "BUFFER FULL",
        "SEARCHING",
        "RESET",
        "LV RESET",
        "ACT ALERT",
        "CAN ",
        "?",
    ]
    .iter()
    .any(|needle| upper.contains(needle))
}

pub struct PreConnectRing {
    events: VecDeque<CapturedEvent>,
    total_bytes: usize,
}

impl Default for PreConnectRing {
    fn default() -> Self {
        Self::new()
    }
}

impl PreConnectRing {
    pub const fn new() -> Self {
        Self {
            events: VecDeque::new(),
            total_bytes: 0,
        }
    }
    pub fn push(&mut self, ev: CapturedEvent) {
        self.total_bytes = self.total_bytes.saturating_add(ev.approx_bytes);
        self.events.push_back(ev);
        while self.events.len() > MAX_PRECONNECT_EVENTS || self.total_bytes > MAX_PRECONNECT_BYTES {
            if let Some(old) = self.events.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(old.approx_bytes);
            } else {
                break;
            }
        }
    }

    pub fn clear(&mut self) {
        self.events.clear();
        self.total_bytes = 0;
    }

    pub fn drain_rebased(&mut self, started_at_unix_ms: u64) -> (Vec<(i64, CapturedEvent)>, usize) {
        let mut out = Vec::with_capacity(self.events.len());
        let bytes = self.total_bytes;
        while let Some(ev) = self.events.pop_front() {
            let rel_ms = rel_ms(ev.unix_ms, started_at_unix_ms);
            out.push((rel_ms, ev));
        }
        self.total_bytes = 0;
        (out, bytes)
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }
}

pub struct SessionDebugCollector {
    pub started_at_unix_ms: u64,
    pub entries: Vec<(i64, CapturedEvent)>,
    pub total_bytes: usize,
    pub dropped: u64,
}

impl SessionDebugCollector {
    pub fn start(started_at_unix_ms: u64, ring: &mut PreConnectRing) -> Self {
        let (entries, total_bytes) = ring.drain_rebased(started_at_unix_ms);
        Self {
            started_at_unix_ms,
            entries,
            total_bytes,
            dropped: 0,
        }
    }

    pub fn push(&mut self, ev: CapturedEvent) {
        if self.entries.len() >= MAX_SESSION_EVENTS
            || self.total_bytes.saturating_add(ev.approx_bytes) > MAX_SESSION_BYTES
        {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        let rel_ms = rel_ms(ev.unix_ms, self.started_at_unix_ms);
        self.total_bytes = self.total_bytes.saturating_add(ev.approx_bytes);
        self.entries.push((rel_ms, ev));
    }

    pub fn write_jsonl(&self, out: &mut impl Write) -> Result<()> {
        let cats: Vec<&str> = SESSION_DEBUG_CATS.iter().map(cat_name).collect();
        let dirs: Vec<&str> = SESSION_DEBUG_DIRS.iter().map(dir_name).collect();
        let header = json!({
            "v": 1,
            "started_at_unix_ms": self.started_at_unix_ms,
            "dropped": self.dropped,
            "cats": cats,
            "dirs": dirs,
        });
        serde_json::to_writer(&mut *out, &header)?;
        writeln!(out)?;
        for (t_ms, ev) in &self.entries {
            let ci = SESSION_DEBUG_CATS
                .iter()
                .position(|&c| c == ev.cat)
                .unwrap_or(5);
            let di = ev
                .dir
                .and_then(|d| SESSION_DEBUG_DIRS.iter().position(|&x| x == d));
            let mut row = vec![
                json!(t_ms),
                json!(ci),
                json!(di),
                json!(ev.dur_ms),
                json!(ev.text),
            ];
            if let Some(data) = &ev.data {
                row.push(data.clone());
            }
            serde_json::to_writer(&mut *out, &row)?;
            writeln!(out)?;
        }
        Ok(())
    }
}

pub fn cat_name(cat: &Cat) -> &'static str {
    match cat {
        Cat::Elm => "elm",
        Cat::Link => "link",
        Cat::Error => "error",
        Cat::Ui => "ui",
        Cat::Config => "config",
        Cat::System => "system",
        Cat::Perf => "perf",
    }
}

pub fn dir_name(dir: &Dir) -> &'static str {
    match dir {
        Dir::Tx => "tx",
        Dir::Rx => "rx",
        Dir::Info => "info",
    }
}

#[derive(Debug, Clone)]
pub struct SessionDebugRow {
    pub t_ms: i64,
    pub cat: String,
    pub dir: Option<String>,
    pub dur_ms: Option<u64>,
    pub text: String,
    pub data: Option<Value>,
}

/// Reads positional `debug.jsonl` written by [`SessionDebugCollector::write_jsonl`].
pub fn read_session_debug_jsonl(path: &Path) -> Result<(Value, Vec<SessionDebugRow>)> {
    let file = super::read::regular(path)?;
    if file.metadata()?.len() > MAX_DEBUG_JSONL_BYTES {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidData).into());
    }
    let mut raw = String::new();
    std::io::Read::read_to_string(
        &mut std::io::Read::take(file, MAX_DEBUG_JSONL_BYTES + 1),
        &mut raw,
    )?;
    if raw.len() as u64 > MAX_DEBUG_JSONL_BYTES {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidData).into());
    }
    let mut lines = raw.lines().filter(|l| !l.trim().is_empty());
    let Some(first) = lines.next() else {
        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
    };
    let header: Value = serde_json::from_str(first)?;
    if !header.is_object() {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidData).into());
    }
    // Never compact or renumber the dictionaries: a shifted index could
    // bypass Elm response masking by reclassifying the event.
    let cats: Vec<Cat> = match header.get("cats") {
        Some(values) => serde_json::from_value(values.clone())?,
        None => SESSION_DEBUG_CATS.to_vec(),
    };
    let dirs: Vec<Dir> = match header.get("dirs") {
        Some(values) => serde_json::from_value(values.clone())?,
        None => SESSION_DEBUG_DIRS.to_vec(),
    };
    let invalid = || std::io::Error::from(std::io::ErrorKind::InvalidData);
    let index = |v: &Value| {
        v.as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(invalid)
    };
    let mut rows = Vec::new();
    for line in lines {
        let arr: Vec<Value> = serde_json::from_str(line)?;
        if arr.len() < 5 || !arr[4].is_string() {
            return Err(invalid().into());
        }
        let t_ms = arr[0].as_i64().ok_or_else(invalid)?;
        let cat = cat_name(cats.get(index(&arr[1])?).ok_or_else(invalid)?).to_owned();
        let dir = if arr[2].is_null() {
            None
        } else {
            Some(dir_name(dirs.get(index(&arr[2])?).ok_or_else(invalid)?).to_owned())
        };
        let dur_ms = arr[3].as_u64();
        let text = arr[4].as_str().unwrap_or("").to_owned();
        let data = arr.get(5).filter(|v| !v.is_null()).cloned();
        rows.push(SessionDebugRow {
            t_ms,
            cat,
            dir,
            dur_ms,
            text,
            data,
        });
    }
    Ok((header, rows))
}

fn parse_cat(s: &str) -> Cat {
    match s {
        "elm" => Cat::Elm,
        "link" => Cat::Link,
        "error" => Cat::Error,
        "ui" => Cat::Ui,
        "config" => Cat::Config,
        "perf" => Cat::Perf,
        _ => Cat::System,
    }
}

fn parse_dir(s: &str) -> Option<Dir> {
    match s {
        "tx" => Some(Dir::Tx),
        "rx" => Some(Dir::Rx),
        "info" => Some(Dir::Info),
        _ => None,
    }
}

/// Reads `debug.jsonl` and applies [`crate::debug::redact::Redactor`] in order.
pub fn read_filtered_jsonl(
    path: &Path,
    privacy: crate::Privacy,
    profile_name: Option<&str>,
    vin: Option<&str>,
) -> Result<(Value, Vec<(i64, crate::debug::Event)>)> {
    let mut r = super::redact::Redactor::for_export(privacy, profile_name, vin);
    filtered_jsonl(path, &mut r)
}

pub(crate) fn filtered_jsonl(
    path: &Path,
    redactor: &mut super::redact::Redactor,
) -> Result<(Value, Vec<(i64, crate::debug::Event)>)> {
    let (mut header, rows) = read_session_debug_jsonl(path)?;
    let privacy = redactor.privacy();
    if privacy == crate::Privacy::Private {
        for data in rows.iter().filter_map(|row| row.data.as_ref()) {
            redactor.learn(data);
        }
    }
    redactor.learn(&header);
    redactor.value(&mut header);
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let mut ev = crate::debug::Event {
            t: String::new(),
            ms: row.t_ms.max(0) as u64,
            cat: parse_cat(&row.cat),
            dir: row.dir.as_deref().and_then(parse_dir),
            text: row.text,
            dur_ms: row.dur_ms,
            data: row.data,
        };

        redactor.event(&mut ev);
        out.push((row.t_ms, ev));
    }
    Ok((header, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_enforces_event_and_byte_bounds() {
        let mut ring = PreConnectRing::default();
        for i in 0..700_u64 {
            ring.push(CapturedEvent::new(
                1000 + i,
                Cat::Link,
                None,
                None,
                "step",
                None,
            ));
        }
        assert_eq!(ring.len(), MAX_PRECONNECT_EVENTS);
        let (drained, _) = ring.drain_rebased(1500);
        assert_eq!(drained.len(), MAX_PRECONNECT_EVENTS);
        assert_eq!(ring.len(), 0);
        // First surviving event was index 700 - 512 = 188 -> unix_ms 1188 -> rel -312
        assert_eq!(drained[0].0, -312);

        // Large payload enforces 256 KiB cap
        let big = "x".repeat(40 * 1024);
        for i in 0..12_u64 {
            ring.push(CapturedEvent::new(
                2000 + i,
                Cat::Error,
                None,
                None,
                &big,
                None,
            ));
        }
        assert!(ring.total_bytes() <= MAX_PRECONNECT_BYTES);
        assert!(ring.len() < 12);
    }

    #[test]
    fn collector_writes_and_reads_positional_debug_jsonl_including_negative_pre_offsets() {
        let mut ring = PreConnectRing::default();
        ring.push(CapturedEvent::new(
            8_800,
            Cat::Elm,
            Some(Dir::Tx),
            None,
            "ATZ",
            None,
        ));
        let mut collector = SessionDebugCollector::start(10_000, &mut ring);
        collector.push(CapturedEvent::new(
            15_000,
            Cat::Perf,
            None,
            None,
            "polling",
            Some(json!({"rate_hz": 4.5, "timeouts": 0})),
        ));
        let path = std::env::temp_dir().join(format!(
            "obd-col-{}.jsonl",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut file = std::fs::File::create(&path).unwrap();
        collector.write_jsonl(&mut file).unwrap();
        drop(file);

        let (header, rows) = read_session_debug_jsonl(&path).unwrap();
        assert_eq!(header["v"], 1);
        assert_eq!(header["started_at_unix_ms"], 10_000);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].t_ms, -1_200);
        assert_eq!(rows[0].cat, "elm");
        assert_eq!(rows[0].dir.as_deref(), Some("tx"));
        assert_eq!(rows[0].text, "ATZ");
        assert_eq!(rows[1].t_ms, 5_000);
        assert_eq!(rows[1].cat, "perf");
        assert_eq!(rows[1].data.as_ref().unwrap()["rate_hz"], 4.5);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn elm_anomaly_filter_passes_errors_and_skips_normal_pid_chatter() {
        assert!(!is_elm_anomaly(Some(Dir::Tx), "010C"));
        assert!(!is_elm_anomaly(Some(Dir::Rx), "41 0C 0F A0"));
        assert!(is_elm_anomaly(Some(Dir::Info), "timeout after 300ms"));
        assert!(is_elm_anomaly(Some(Dir::Rx), "NO DATA"));
        assert!(is_elm_anomaly(Some(Dir::Rx), "7F 01 12"));
        assert!(is_elm_anomaly(Some(Dir::Rx), "7E8 03 7F 01 12"));
        assert!(is_elm_anomaly(Some(Dir::Rx), "18 DA F1 11 03 7F 22 31"));
        assert!(is_elm_anomaly(Some(Dir::Rx), "18DAF111037F2231"));
        assert!(is_elm_anomaly(Some(Dir::Rx), "009 \n0: 7F 09 12 AA AA AA"));
        assert!(!is_elm_anomaly(Some(Dir::Rx), "41 06 7F 07 78"));
        assert!(!is_elm_anomaly(
            Some(Dir::Rx),
            "18 DA F1 11 07 41 04 4A 06 7F 07 76"
        ));
        assert!(!is_elm_anomaly(Some(Dir::Rx), "7E8 06 41 06 7F 07 78 AA"));
        assert!(!is_elm_anomaly(
            Some(Dir::Rx),
            "18 DA F1 11 21 7F 01 12 00 00 00 00"
        ));
        assert!(!is_elm_anomaly(
            Some(Dir::Rx),
            "009 \n0: 41 68 07 40 40 41 \n1: 7F 28 28 AA AA AA AA"
        ));
        assert!(!is_elm_anomaly(Some(Dir::Tx), "7F 01 12"));
        assert!(is_elm_anomaly(Some(Dir::Rx), "?"));
    }

    #[test]
    fn invalid_indices_cannot_turn_identification_replies_into_plain_text() {
        let path = std::env::temp_dir().join(format!("obd-index-{}.jsonl", std::process::id()));
        for data in [
            r#"{"cats":[null,"elm"]}
[0,1,1,null,"39"]"#,
            r#"{"cats":["elm"]}
[0,1,1,null,"39"]"#,
            r#"{"dirs":["tx","rx"]}
[0,0,7,null,"39"]"#,
        ] {
            std::fs::write(&path, data).unwrap();
            assert!(read_filtered_jsonl(&path, crate::Privacy::Private, None, None).is_err());
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn read_filtered_jsonl_hides_ui_and_error_labels_in_private_mode() {
        let mut ring = PreConnectRing::default();
        let mut collector = SessionDebugCollector::start(10_000, &mut ring);
        collector.push(CapturedEvent::new(
            10_500,
            Cat::Ui,
            None,
            None,
            "click button: Meu Carro Particular",
            None,
        ));
        collector.push(CapturedEvent::new(
            10_600,
            Cat::Error,
            None,
            None,
            "console.error: falha no perfil Meu Carro Particular",
            Some(json!({"stack": "Error: Meu Carro Particular"})),
        ));
        collector.push(CapturedEvent::new(
            10_700,
            Cat::Ui,
            None,
            None,
            "screen dashboard",
            None,
        ));

        let path = std::env::temp_dir().join(format!(
            "obd-col-labels-{}.jsonl",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut file = std::fs::File::create(&path).unwrap();
        collector.write_jsonl(&mut file).unwrap();
        drop(file);

        let (_, priv_events) =
            read_filtered_jsonl(&path, crate::Privacy::Private, None, None).unwrap();
        assert_eq!(priv_events[0].1.text, "click button: [oculto]");
        assert_eq!(priv_events[1].1.text, "console.error: [oculto]");
        assert!(priv_events[1].1.data.is_none());
        assert_eq!(priv_events[2].1.text, "screen dashboard");

        let (_, full_events) =
            read_filtered_jsonl(&path, crate::Privacy::Full, None, None).unwrap();
        assert_eq!(full_events[0].1.text, "click button: Meu Carro Particular");
        assert!(full_events[1].1.data.is_some());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn collector_handles_extreme_timestamps_byte_overflow_and_oversized_jsonl() {
        assert_eq!(rel_ms(u64::MAX, 0), i64::MAX);
        assert_eq!(rel_ms(0, u64::MAX), i64::MIN);

        let mut ring = PreConnectRing::new();
        let mut col = SessionDebugCollector::start(1_000, &mut ring);
        col.total_bytes = MAX_SESSION_BYTES - 10;
        col.push(CapturedEvent {
            unix_ms: 1_500,
            cat: Cat::Error,
            dir: None,
            dur_ms: None,
            text: "overflow".into(),
            data: None,
            approx_bytes: usize::MAX,
        });
        assert_eq!(col.dropped, 1);
        assert!(col.entries.is_empty());

        let path = std::env::temp_dir().join(format!("obd-ai-huge-{}.jsonl", std::process::id()));
        let f = std::fs::File::create(&path).unwrap();
        f.set_len(MAX_DEBUG_JSONL_BYTES + 1).unwrap();
        drop(f);
        assert!(read_session_debug_jsonl(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }
}
