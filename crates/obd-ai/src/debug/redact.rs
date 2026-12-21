//! Privacy filter of the debug diary.
//!
//! It uses the same switch as the AI access (Settings → AI): **Private**
//! (default) or **Full**. In Private mode, besides what
//! [`crate::privacy::Filter`] already hides in texts (known names, any
//! VIN-shaped text, sensitive JSON keys), the diary hides:
//!
//! - the VIN **inside the adapter's answer**, where it comes as hex bytes
//!   (`49 02 01 39 42 57 ...`): in answers to the commands that read it
//!   (`0902`, UDS `22F190`, KWP `1A90`) and the ECU serial number
//!   (`22F18C`), and in any answer whose bytes spell a VIN already seen.
//!   A serial may contain arbitrary bytes, so its entire response is hidden.
//!   For a VIN only the bytes that could be letters or digits become `**`,
//!   so the shape of the answer (headers, frame numbers, length) stays for
//!   whoever is debugging;
//! - the Windows user name inside folder paths (`C:\Users\samue\...` →
//!   `C:\Users\[usuário]\...`);
//! - the whole destination path of saved files, whose names may hold a profile name;
//! - the last half of Bluetooth addresses (`00:1D:A5:68:98:8A` →
//!   `00:1D:A5:xx:xx:xx`): the first half names the maker of the chip,
//!   useful to recognize a clone.
//!
//! The filter reads the diary **in order**, because it must know which
//! command an answer belongs to. The same filter runs when writing and
//! again when exporting or answering the AI, so a session written in Full
//! mode is hidden too if the switch is later set to Private.

use serde_json::Value;

use super::{Cat, Dir, Event};
use crate::privacy::{
    Filter, HIDDEN, Privacy, hide_user_paths, is_name_key, is_vin_key, sensitive_key,
};

/// Commands whose answer holds the VIN or a serial number (normalized:
/// upper case, no spaces).
const SECRET_COMMANDS: &[&str] = &["0902", "22F190", "22F18C", "1A90"];
/// What replaces the Windows user name in a path.
const USER: &str = "[usuário]";
/// What replaces a hex byte that may be a VIN character.
const MASKED_BYTE: &str = "**";

pub struct Redactor {
    privacy: Privacy,
    portuguese: bool,
    names: Vec<String>,
    vins: Vec<String>,
    /// Secrets learned via `learn()` / `event()` / `value()` so `rebuild()`
    /// never discards them. Tuple is `(is_name_key, raw_text)`.
    learned_secrets: Vec<(bool, String)>,
    filter: Filter,
    /// Last command sent, normalized.
    last_tx: String,
}

impl Redactor {
    pub fn new(privacy: Privacy) -> Self {
        Self {
            privacy,
            portuguese: true,
            names: Vec::new(),
            vins: Vec::new(),
            learned_secrets: Vec::new(),
            filter: Filter::new(privacy, std::iter::empty::<&str>()),
            last_tx: String::new(),
        }
    }

    pub(crate) fn for_export(privacy: Privacy, name: Option<&str>, vin: Option<&str>) -> Self {
        let mut r = Self::new(privacy);
        r.add_names(
            ["USERNAME", "USER"]
                .into_iter()
                .filter_map(|k| std::env::var(k).ok()),
        );
        if let Some(name) = name {
            r.add_name(name);
        }
        if let Some(vin) = vin {
            r.add_vin(vin);
        }
        r
    }

    pub(crate) fn language(&mut self, portuguese: bool) {
        self.portuguese = portuguese;
        self.rebuild();
    }
    pub(super) fn marker(&self) -> &'static str {
        if self.portuguese {
            HIDDEN
        } else {
            crate::privacy::HIDDEN_EN
        }
    }
    pub(crate) fn into_filter(self) -> Filter {
        self.filter
    }

    pub fn privacy(&self) -> Privacy {
        self.privacy
    }

    pub fn set_privacy(&mut self, privacy: Privacy) {
        self.privacy = privacy;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        let mut f = Filter::new(self.privacy, &self.names);
        for v in &self.vins {
            f.add_vin(v);
        }
        for (as_name, secret) in &self.learned_secrets {
            f.add_learned(secret, *as_name);
        }
        self.filter = f.in_language(self.portuguese);
    }

    /// A text to hide as a whole word (profile name, plate).
    pub fn add_name(&mut self, name: &str) {
        if self.push_name(name) {
            self.rebuild();
        }
    }

    /// Adds a batch of names and rebuilds the filter once.
    pub fn add_names<I, S>(&mut self, names: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut changed = false;
        for name in names {
            if self.push_name(name.as_ref()) {
                changed = true;
            }
        }
        if changed {
            self.rebuild();
        }
    }

    fn push_name(&mut self, name: &str) -> bool {
        let name = name.trim();
        if !name.is_empty() && !self.names.iter().any(|n| n == name) {
            self.names.push(name.to_owned());
            return true;
        }
        false
    }

    /// A chassis number to hide anywhere, also spelled in hex bytes.
    pub fn add_vin(&mut self, vin: &str) {
        let vin: String = vin
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if vin.len() >= 6 && !self.vins.contains(&vin) {
            self.vins.push(vin);
            self.rebuild();
        }
    }

    /// Learns the private texts of a settings snapshot or session details
    /// (values under `vin`, `profile`... keys), keeping them across rebuilds
    /// and registering learned VINs for hex detection too.
    pub fn learn(&mut self, v: &Value) {
        self.learn_from(v);
    }

    fn learn_from(&mut self, v: &Value) {
        match v {
            Value::Object(map) => {
                if let Some(name) = crate::privacy::device_name(map) {
                    self.add_name(name);
                }
                for (k, x) in map {
                    if sensitive_key(k) && !x.is_object() {
                        self.learn_all(x, k);
                    }
                    self.learn_from(x);
                }
                if let (Some(Value::String(k)), Some(x)) = (map.get("key"), map.get("value"))
                    && sensitive_key(k)
                {
                    self.learn_all(x, k);
                }
            }
            Value::Array(items) => items.iter().for_each(|x| self.learn_from(x)),
            _ => {}
        }
    }

    fn learn_all(&mut self, v: &Value, key: &str) {
        match v {
            Value::String(s) => {
                let alnum: String = s
                    .chars()
                    .filter(char::is_ascii_alphanumeric)
                    .map(|c| c.to_ascii_uppercase())
                    .collect();
                if is_vin_key(key) && alnum.len() >= 6 {
                    if !self.vins.contains(&alnum) {
                        self.vins.push(alnum);
                    }
                    self.filter.add_vin(s);
                } else {
                    let as_name = is_name_key(key);
                    let entry = (as_name, s.clone());
                    if !self.learned_secrets.contains(&entry) {
                        self.learned_secrets.push(entry);
                    }
                    self.filter.add_learned(s, as_name);
                }
            }
            Value::Number(n) => {
                let text = n.to_string();
                let entry = (false, text.clone());
                if !self.learned_secrets.contains(&entry) {
                    self.learned_secrets.push(entry);
                }
                self.filter.add_learned(&text, false);
            }
            Value::Array(items) => items.iter().for_each(|x| self.learn_all(x, key)),
            Value::Object(_) => self.learn_from(v),
            _ => {}
        }
    }

    pub(super) fn forget_request(&mut self) {
        self.last_tx.clear();
    }

    /// Hides what may not leave, in place. Call for every event, in order.
    pub fn event(&mut self, e: &mut Event) {
        let tx = e.cat == Cat::Elm && e.dir == Some(Dir::Tx);
        if tx {
            self.last_tx = e
                .text
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_uppercase();
        }
        // The adapter logs the entire multiline answer in one Rx. Do not let
        // a dropped Tx pair the next answer with a command already consumed.
        let reply_to = (e.cat == Cat::Elm && e.dir == Some(Dir::Rx))
            .then(|| std::mem::take(&mut self.last_tx));
        if self.privacy == Privacy::Full {
            return;
        }
        super::read::hide_label(e, self.marker());
        if e.cat == Cat::System
            && e.data
                .as_ref()
                .is_some_and(|v| v.get("removed_files").is_some())
        {
            self.last_tx.clear();
        }
        if let Some(command) = reply_to {
            // A rotated or bounded capture can start mid-reply. Without a
            // request we cannot tell VIN fragments from arbitrary serial bytes.
            let orphan = command.is_empty()
                && e.text.lines().any(|line| {
                    let line = line.trim().trim_end_matches('>');
                    !line.is_empty()
                        && line
                            .bytes()
                            .all(|b| b.is_ascii_hexdigit() || b.is_ascii_whitespace() || b == b':')
                });
            let requested = is_secret_command(&command);
            let response = identification_reply(&e.text);
            if orphan
                || requests_did(&command, b"F18C")
                || matches!(response, Some(IdentityReply::Serial))
                || (!requested && response.is_some())
            {
                e.text = HIDDEN.to_owned();
            } else if requested || self.spells_known_vin(&e.text) {
                e.text = mask_hex(&e.text);
            }
        }
        if let Some(data) = e.data.as_mut() {
            // A scan lists nearby devices, including unrelated phones and
            // paired serial ports. Never export their free-form descriptions.
            if e.cat == Cat::Link
                && matches!(
                    e.text.as_str(),
                    "ports found" | "Bluetooth LE devices found"
                )
            {
                let count = data
                    .as_array()
                    .map(Vec::len)
                    .or_else(|| data.get("count")?.as_u64().map(|n| n as usize));
                *data = serde_json::json!({ "count": count });
            }
            if e.cat == Cat::System
                && e.text == "file saved"
                && let Some(fields) = data.as_object_mut()
                && let Some(path) = fields.get_mut("path")
            {
                *path = HIDDEN.into();
            }
            self.learn_from(data);
            self.hide_users_in_value(data);
            self.filter.apply(data);
        }
        e.text = self.text(&e.text);
    }

    /// One text, outside the order of the diary (session details).
    pub fn text(&self, s: &str) -> String {
        if self.privacy == Privacy::Full {
            return s.to_owned();
        }
        // Apply `[usuário]` before `Filter::text` (which preserves already-masked
        // `[...]` user segments while redacting secrets, VINs, IPs, BLE/MAC, plates).
        let with_user = hide_user(s);
        self.filter.text(&with_user)
    }

    /// Any JSON value (session details), keys and texts.
    pub fn value(&mut self, v: &mut Value) {
        if self.privacy == Privacy::Full {
            return;
        }
        self.learn_from(v);
        self.hide_users_in_value(v);
        self.filter.apply(v);
    }

    fn hide_users_in_value(&self, v: &mut Value) {
        match v {
            Value::String(s) => *s = hide_user(s),
            Value::Array(items) => items.iter_mut().for_each(|x| self.hide_users_in_value(x)),
            Value::Object(map) => map.values_mut().for_each(|x| self.hide_users_in_value(x)),
            _ => {}
        }
    }

    /// Whether the hex bytes of an answer spell a VIN already seen (or its
    /// last 8 characters), both with spaces and in compact `ATS0` form.
    fn spells_known_vin(&self, text: &str) -> bool {
        if self.vins.is_empty() {
            return false;
        }
        let spelled: String = hex_bytes_any_format(text)
            .into_iter()
            .filter_map(|b| vin_char(b).then_some(b as char))
            .collect();
        if spelled.len() < 8 {
            return false;
        }
        self.vins.iter().filter(|v| v.len() >= 11).any(|v| {
            spelled.contains(v.as_str()) || (v.len() >= 17 && spelled.contains(&v[v.len() - 8..]))
        })
    }
}

/// Whether `tx` (normalized uppercase, no spaces) reads a VIN or serial number,
/// including UDS multi-DID service 0x22 requests carrying `F190` or `F18C`.
fn is_secret_command(tx: &str) -> bool {
    if SECRET_COMMANDS.iter().any(|c| tx.starts_with(c)) {
        return true;
    }
    requests_did(tx, b"F190") || requests_did(tx, b"F18C")
}

fn requests_did(tx: &str, did: &[u8; 4]) -> bool {
    tx.strip_prefix("22").is_some_and(|rest| {
        rest.as_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|chunk| chunk == did)
    })
}

enum IdentityReply {
    Vin,
    Serial,
}

// If both an old answer and the next request were lost, a stale command
// can remain. Check the service at the payload start, not arbitrary PID data.
fn identification_reply(text: &str) -> Option<IdentityReply> {
    let mut response = None;
    for line in text.lines() {
        let bytes = hex_bytes_any_format(line.trim_end_matches('>'));
        // The decoder already skips 11-bit identifiers.
        let frame = match bytes.as_slice() {
            [0x18, 0xda | 0xdb, _, _, rest @ ..] => rest,
            other => other,
        };
        let payload = match frame {
            [0x00..=0x0f, rest @ ..] | [0x10..=0x1f, _, rest @ ..] => rest,
            other => other,
        };
        match payload {
            // Serial data can include arbitrary bytes and takes priority even
            // if another ECU in the same answer returned a VIN first.
            [0x62, 0xf1, 0x8c, ..] => return Some(IdentityReply::Serial),
            [0x49, 0x02, ..] | [0x62, 0xf1, 0x90, ..] | [0x5a, 0x90, ..] => {
                response = Some(IdentityReply::Vin)
            }
            _ => {}
        }
    }
    response
}

fn frame_prefix(idx: &str) -> bool {
    matches!(idx.len(), 1..=3 | 8) && idx.bytes().all(|b| b.is_ascii_hexdigit())
}

fn hex_parts(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .map(|part| {
            part.strip_prefix("0x")
                .or_else(|| part.strip_prefix("0X"))
                .unwrap_or(part)
        })
        .filter(|part| part.len() >= 2 && part.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Extracts hex bytes from spaced (`49 02 01 39`), frame-indexed compact
/// (`0: 490201394257`) and headered compact (`7E81014490201394257`) answers.
fn hex_bytes_any_format(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let body = match trimmed.split_once(':') {
            Some((idx, rest)) if frame_prefix(idx.trim()) => rest,
            _ => trimmed,
        };
        for tok in hex_parts(body) {
            if tok.len() == 2 {
                if let Ok(b) = u8::from_str_radix(tok, 16) {
                    out.push(b);
                }
            } else if tok.len() >= 4
                && tok.len().is_multiple_of(2)
                && tok.bytes().all(|b| b.is_ascii_hexdigit())
            {
                for i in (0..tok.len()).step_by(2) {
                    if let Ok(b) = u8::from_str_radix(&tok[i..i + 2], 16) {
                        out.push(b);
                    }
                }
            } else if tok.len() >= 5
                && !tok.len().is_multiple_of(2)
                && tok.bytes().all(|b| b.is_ascii_hexdigit())
            {
                // 11-bit CAN compact line: 3-nibble ID + even payload bytes.
                let payload = &tok[3..];
                for i in (0..payload.len()).step_by(2) {
                    if let Ok(b) = u8::from_str_radix(&payload[i..i + 2], 16) {
                        out.push(b);
                    }
                }
            }
        }
    }
    out
}

/// A byte that may be a character of a VIN: digits and capital letters
/// except I, O and Q (which a VIN never has, so `49 02` stays readable).
fn vin_char(b: u8) -> bool {
    (b.is_ascii_digit() || b.is_ascii_uppercase()) && !matches!(b, b'I' | b'O' | b'Q')
}

/// Masks every byte that may be a VIN character in a compact even-length hex token.
fn mask_compact_hex_token(tok: &str) -> String {
    let mut out = String::with_capacity(tok.len());
    for i in (0..tok.len()).step_by(2) {
        let pair = &tok[i..i + 2];
        match u8::from_str_radix(pair, 16) {
            Ok(b) if vin_char(b) => out.push_str(MASKED_BYTE),
            _ => out.push_str(pair),
        }
    }
    out
}

/// The answer with every byte that may be a VIN character replaced by
/// `**`. Compact (`ATS0`) lines without spaces, or compact hex payloads after
/// a frame index (`0: 490201394257...`), are masked too.
fn mask_hex(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            let line = line.trim().trim_end_matches('>').trim_end();
            let (prefix, body) = match line.split_once(':') {
                Some((idx, rest)) if frame_prefix(idx.trim()) => {
                    line.split_at(line.len() - rest.trim_start().len())
                }
                _ => ("", line),
            };
            let mut masked = String::from(prefix);
            for (i, tok) in body.split_whitespace().enumerate() {
                if i > 0 {
                    masked.push(' ');
                }
                if !tok.bytes().all(|b| b.is_ascii_hexdigit()) {
                    if hex_parts(tok).next().is_some()
                        || (tok.contains(':')
                            && tok.bytes().all(|b| b.is_ascii_hexdigit() || b == b':'))
                    {
                        masked.push_str(HIDDEN);
                    } else {
                        masked.push_str(tok);
                    }
                } else if tok.len().is_multiple_of(2) {
                    // Eight digits can be payload even at the start of a line.
                    masked.push_str(&mask_compact_hex_token(tok));
                } else if i == 0
                    && tok.len() == 3
                    && prefix.is_empty()
                    && u16::from_str_radix(tok, 16).is_ok_and(|id| id <= 0x7ff)
                {
                    masked.push_str(tok);
                } else {
                    masked.push_str(HIDDEN);
                }
            }
            masked
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `C:\Users\<name>\...`, `C:\\Users\\<name>\\...`, and `/home/<name>/...`
/// with the user name replaced by [`USER`].
fn hide_user(s: &str) -> String {
    hide_user_paths(s, USER)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const VIN: &str = "9BWZZZ377VT004251";

    fn hex(s: &str) -> String {
        s.bytes()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn elm(dir: Dir, text: &str) -> Event {
        Event {
            t: String::new(),
            ms: 0,
            cat: Cat::Elm,
            dir: Some(dir),
            text: text.into(),
            dur_ms: None,
            data: None,
        }
    }

    #[test]
    fn private_scan_keeps_only_the_count_even_on_reexport() {
        for text in ["ports found", "Bluetooth LE devices found"] {
            let mut event = Event {
                cat: Cat::Link,
                dir: None,
                text: text.into(),
                data: Some(
                    json!([{"name":"Neighbor","id":"Nearby","rssi":-60},{"description":"Other device"}]),
                ),
                ..elm(Dir::Info, "")
            };
            Redactor::new(Privacy::Full).event(&mut event);
            assert_eq!(event.data.as_ref().unwrap()[0]["name"], "Neighbor");
            for _ in 0..2 {
                Redactor::new(Privacy::Private).event(&mut event);
                assert_eq!(event.data, Some(json!({"count":2})));
            }
        }
    }

    #[test]
    fn saved_destinations_do_not_depend_on_known_profile_names() {
        let path = r"D:\Dados\OBD2_Gravação_Ana_2026-12-02.json";
        let mut event = Event {
            cat: Cat::System,
            dir: None,
            text: "file saved".into(),
            data: Some(json!({"kind": "recording_export", "path": path})),
            ..elm(Dir::Info, "")
        };
        Redactor::new(Privacy::Full).event(&mut event);
        assert_eq!(event.data.as_ref().unwrap()["path"], path);
        Redactor::new(Privacy::Private).event(&mut event);
        let data = event.data.unwrap();
        assert_eq!(data["path"], HIDDEN);
        assert_eq!(data["kind"], "recording_export");
    }

    /// The VIN's characters spelled anywhere in `text`, as letters or as
    /// hex bytes.
    fn leaks(text: &str) -> bool {
        let letters: String = text.chars().filter(char::is_ascii_alphanumeric).collect();
        let bytes: String = hex_bytes_any_format(text)
            .into_iter()
            .map(|b| b as char)
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let tail = &VIN[9..];
        letters.contains(VIN)
            || letters.contains(tail)
            || bytes.contains(VIN)
            || bytes.contains(tail)
    }

    /// A CAN answer to 0902 in the three shapes the adapter gives.
    fn answers() -> Vec<String> {
        let b: Vec<String> = VIN.bytes().map(|b| format!("{b:02X}")).collect();
        let no_headers = format!(
            "014\n0: 49 02 01 {}\n1: {}\n2: {}",
            b[..3].join(" "),
            b[3..10].join(" "),
            b[10..].join(" ")
        );
        let headers = format!(
            "7E8 10 14 49 02 01 {}\n7E8 21 {}\n7E8 22 {}",
            b[..3].join(" "),
            b[3..10].join(" "),
            b[10..].join(" ")
        );
        let no_spaces = format!("7E8101449020139425A\n7E821{}", b[3..10].concat());
        vec![no_headers, headers, no_spaces]
    }

    #[test]
    fn long_labels_do_not_hide_schema_keys_after_a_policy_change() {
        let mut r = Redactor::new(Privacy::Full);
        let data = serde_json::json!({"profile":"Chevrolet Onix Protocol",
            "owner":"Chevrolet Onix Duration", "vin":VIN, "serial":"SerialNumberPressure"});
        r.learn(&data);
        r.set_privacy(Privacy::Private);
        let mut fields = serde_json::json!({"protocol":"CAN","duration":5,"pressure":1});
        r.value(&mut fields);
        assert_eq!(
            fields,
            serde_json::json!({"protocol":"CAN","duration":5,"pressure":1})
        );
        assert!(!r.text("Chevrolet Onix Protocol").contains("Onix"));
        assert!(!r.text(&VIN[9..]).contains(&VIN[9..]));
    }

    #[test]
    fn lost_command_does_not_expose_orphan_fragments() {
        let mut r = Redactor::new(Privacy::Private);
        for raw in ["2:39", "62 F1 8C 61 62 63", "39>"] {
            let mut reply = elm(Dir::Rx, raw);
            r.event(&mut reply);
            assert_ne!(reply.text, raw);
        }
        let mut no_data = elm(Dir::Rx, "NO DATA");
        r.event(&mut no_data);
        assert_eq!(no_data.text, "NO DATA");
        r.event(&mut elm(Dir::Tx, "010C"));
        let mut gap = Event {
            cat: Cat::System,
            dir: None,
            data: Some(serde_json::json!({"removed_files":["eventos-002.jsonl"]})),
            ..elm(Dir::Info, "older part removed")
        };
        r.event(&mut gap);
        let mut reply = elm(Dir::Rx, "2:3531");
        r.event(&mut reply);
        assert!(!reply.text.contains("3531"));
        r.event(&mut elm(Dir::Tx, "0902"));
        let mut reply = elm(Dir::Rx, "49 02 01 39>");
        r.event(&mut reply);
        assert!(!reply.text.contains("39"));
    }

    #[test]
    fn identification_reply_after_a_lost_pair_is_not_a_pid_reading() {
        let mut r = Redactor::new(Privacy::Private);
        for (command, raw) in [
            ("010C", "62F18C61626364"),
            ("0902", "62F18C61626364"),
            ("22F190", "7E8 10 14 49 02 01 39\n7E9 06 62 F1 8C 61 62 63"),
            ("010C", "7E8 10 14 49 02 01 39"),
            ("010C", "18DAF110 06 62 F1 8C 61 62 63"),
        ] {
            r.event(&mut elm(Dir::Tx, command));
            // The old response and the following identification request were lost.
            let mut rx = elm(Dir::Rx, raw);
            r.event(&mut rx);
            assert_eq!(rx.text, HIDDEN);
        }
        r.event(&mut elm(Dir::Tx, "010C"));
        let mut ordinary = elm(Dir::Rx, "41 0C 49 02");
        r.event(&mut ordinary);
        assert_eq!(ordinary.text, "41 0C 49 02");
    }

    #[test]
    fn a_completed_exchange_does_not_authorize_the_next_reply() {
        for raw in ["62F18C6162636465", "49 02 01 39", "2:3531"] {
            let mut r = Redactor::new(Privacy::Private);
            r.event(&mut elm(Dir::Tx, "010C"));
            let mut rpm = elm(Dir::Rx, "41 0C 1A F8");
            r.event(&mut rpm);
            assert_eq!(rpm.text, "41 0C 1A F8");
            let mut orphan = elm(Dir::Rx, raw);
            r.event(&mut orphan);
            assert_eq!(orphan.text, HIDDEN);
        }
    }

    #[test]
    fn private_serial_numbers_can_be_arbitrary_bytes() {
        for command in ["22F18C", "22 F1 90 F1 8C"] {
            for reply in ["62F18C6162636465", "62 F1 8C 61 62 63 64 65", "2:ff0011"] {
                let mut r = Redactor::new(Privacy::Full);
                r.event(&mut elm(Dir::Tx, command));
                let mut rx = elm(Dir::Rx, reply);
                r.event(&mut rx);
                assert_eq!(rx.text, reply);
                r.set_privacy(Privacy::Private);
                r.event(&mut elm(Dir::Tx, command));
                r.event(&mut rx);
                assert_eq!(rx.text, HIDDEN);
            }
        }
    }

    #[test]
    fn masks_short_indexed_and_ambiguous_identification_fragments() {
        let mut r = Redactor::new(Privacy::Private);
        for (raw, fragment) in [
            ("39", "39"),
            ("2:39", "39"),
            ("2:3531", "3531"),
            ("49 02 01 39\r\n", "39"),
            ("49\t02\t39", "39"),
            ("3942575A 5A5A3337", "3942575A"),
            ("7E82235", "35"),
            ("18DAF110 10 14 49 02 01 39", "39"),
        ] {
            r.event(&mut elm(Dir::Tx, "0902"));
            let mut rx = elm(Dir::Rx, raw);
            r.event(&mut rx);
            assert!(!rx.text.contains(fragment), "{}", rx.text);
        }
    }

    #[test]
    fn masks_indexed_and_punctuated_identity_bytes() {
        for prefix in ["10:", "7E8:", "18DAF110:"] {
            for payload in [
                hex(VIN).replace(' ', ","),
                format!("[{}]", hex(VIN).replace(' ', "],[")),
                format!("0x{}", hex(VIN).replace(' ', " 0x")),
            ] {
                let text = format!("{prefix}49 02 01 {payload}");
                assert!(leaks(&text));
                assert!(matches!(
                    identification_reply(&text),
                    Some(IdentityReply::Vin)
                ));
                let mut r = Redactor::new(Privacy::Private);
                r.event(&mut elm(Dir::Tx, "0902"));
                let mut reply = elm(Dir::Rx, &text);
                r.event(&mut reply);
                assert!(!leaks(&reply.text));
                assert!(!reply.text.contains("39"));
                assert!(reply.text.starts_with(prefix));
                let mut full = elm(Dir::Rx, &text);
                Redactor::new(Privacy::Full).event(&mut full);
                assert_eq!(full.text, text);
            }
        }
    }

    #[test]
    fn vin_in_hex_is_hidden_but_the_shape_stays() {
        for answer in answers() {
            assert!(
                leaks(&answer) || answer.contains("7E81014"),
                "test data spells the VIN"
            );
            let mut r = Redactor::new(Privacy::Private);
            let mut tx = elm(Dir::Tx, "0902");
            r.event(&mut tx);
            let mut rx = elm(Dir::Rx, &answer);
            r.event(&mut rx);
            assert!(!leaks(&rx.text), "{}", rx.text);
            assert_eq!(rx.text.lines().count(), answer.lines().count());
            if answer.contains(' ') {
                assert!(rx.text.contains("49 02 01"), "{}", rx.text);
            }
        }
    }

    #[test]
    fn a_known_vin_is_hidden_after_any_command_and_in_text() {
        let mut r = Redactor::new(Privacy::Private);
        r.add_vin(VIN);
        let mut tx = elm(Dir::Tx, "22 F1 A0");
        r.event(&mut tx);
        let mut rx = elm(Dir::Rx, &format!("62 F1 A0 {}", hex(VIN)));
        r.event(&mut rx);
        assert!(!leaks(&rx.text), "{}", rx.text);
        let mut info = Event {
            cat: Cat::Ui,
            dir: None,
            ..elm(Dir::Info, &format!("chassi {VIN}"))
        };
        r.event(&mut info);
        assert!(!leaks(&info.text));
        // Ordinary answers are left alone.
        let mut tx = elm(Dir::Tx, "010C");
        r.event(&mut tx);
        let mut rx = elm(Dir::Rx, "41 0C 1A F8");
        r.event(&mut rx);
        assert_eq!(rx.text, "41 0C 1A F8");
    }

    #[test]
    fn full_mode_changes_nothing() {
        let mut r = Redactor::new(Privacy::Full);
        r.add_name("Carro do Samuel");
        let mut tx = elm(Dir::Tx, "0902");
        r.event(&mut tx);
        let answer = answers().remove(1);
        let mut rx = elm(Dir::Rx, &answer);
        r.event(&mut rx);
        assert_eq!(rx.text, answer);
        assert_eq!(
            r.text(r"C:\Users\samue\x Carro do Samuel"),
            r"C:\Users\samue\x Carro do Samuel"
        );
    }

    #[test]
    fn user_folder_mac_and_names() {
        let mut r = Redactor::new(Privacy::Private);
        r.add_name("Carro do Samuel");
        assert_eq!(
            r.text(
                r#"C:\Users\samue\AppData\Local\x and c:/users/Ana Paula/doc "C:\Users\Public\y""#
            ),
            r#"C:\Users\[usuário]\AppData\Local\x and c:/users/[usuário]/doc "C:\Users\Public\y""#
        );
        assert_eq!(
            r.text("BluetoothLE#BluetoothLEb8:31:b5:91:22:cd-00:1D:A5:68:98:8A"),
            "BluetoothLE#BluetoothLEb8:31:b5:xx:xx:xx-00:1D:A5:xx:xx:xx"
        );
        assert_eq!(
            r.text("perfil Carro do Samuel ok"),
            format!("perfil {HIDDEN} ok")
        );
        // Not addresses: answer bytes, times.
        assert_eq!(r.text("41 0C 1A F8 00 11 22 33"), "41 0C 1A F8 00 11 22 33");
        assert_eq!(r.text("12:30:45"), "12:30:45");
    }

    #[test]
    fn data_is_filtered_and_switch_can_change() {
        let mut r = Redactor::new(Privacy::Private);
        let mut e = Event {
            cat: Cat::Config,
            dir: None,
            data: Some(
                json!({"profile": "Carro do Samuel", "vin": VIN, "lang": "pt-BR", "folder": r"C:\Users\samue\x"}),
            ),
            ..elm(Dir::Info, "")
        };
        r.event(&mut e);
        let text = e.data.as_ref().unwrap().to_string();
        assert!(
            !text.contains("Samuel") && !leaks(&text) && text.contains("pt-BR"),
            "{text}"
        );
        assert!(text.contains("[usuário]"));
        r.set_privacy(Privacy::Full);
        assert_eq!(r.privacy(), Privacy::Full);
        assert_eq!(r.text(VIN), VIN);
    }

    #[test]
    fn rebuild_preserves_learned_secrets_and_registers_learned_vins_for_hex() {
        let mut r = Redactor::new(Privacy::Private);
        r.learn(&json!({"profile": "Carro da Ana", "vin": VIN, "owner": "Ana"}));
        // Calling add_name triggers rebuild(): previously learned secrets & VIN must survive.
        r.learn(&json!({"vin":"9AX456","kind":"ble","name":"CasaVerde"}));
        r.add_name("Outro Perfil");
        assert_eq!(r.text("9AX456 CasaVerde"), "[oculto] [oculto]");
        assert!(!r.text("perfil Carro da Ana").contains("Ana"));
        assert_eq!(
            r.text("relatorio_ana_2026.pdf"),
            "relatorio_[oculto]_2026.pdf"
        );

        // Learned VIN must also be detected in hex replies after an unrelated command.
        let mut tx = elm(Dir::Tx, "22F1A0");
        r.event(&mut tx);
        let mut rx = elm(
            Dir::Rx,
            &format!(
                "62F1A0{}",
                VIN.bytes().map(|b| format!("{b:02X}")).collect::<String>()
            ),
        );
        r.event(&mut rx);
        assert!(!rx.text.contains("394257"), "{}", rx.text);
    }

    #[test]
    fn compact_ats0_frame_indexed_and_multi_did_secret_commands_are_masked() {
        let b: Vec<String> = VIN.bytes().map(|b| format!("{b:02X}")).collect();
        let compact_indexed = format!(
            "014\n0: 490201{}\n1: {}\n2: {}",
            b[..3].concat(),
            b[3..10].concat(),
            b[10..].concat()
        );
        let mut r = Redactor::new(Privacy::Private);
        let mut tx = elm(Dir::Tx, "0902");
        r.event(&mut tx);
        let mut rx = elm(Dir::Rx, &compact_indexed);
        r.event(&mut rx);
        assert!(rx.text.contains("0: 490201******"), "{}", rx.text);
        assert!(!rx.text.contains("394257"), "{}", rx.text);

        // Known VIN in compact ATS0 form after a non-secret command is detected by spells_known_vin.
        let mut r2 = Redactor::new(Privacy::Private);
        r2.add_vin(VIN);
        let mut tx = elm(Dir::Tx, "22F1AA");
        r2.event(&mut tx);
        let mut rx = elm(Dir::Rx, &compact_indexed);
        r2.event(&mut rx);
        assert!(!rx.text.contains("394257"), "{}", rx.text);

        // Multi-DID UDS 22 request containing F190 or F18C is recognized as secret.
        assert!(is_secret_command("22F187F190"));
        assert!(is_secret_command("22F187F18C"));
        assert!(is_secret_command("22F187F1901"));
        assert!(!is_secret_command("22F187"));
        assert!(!is_secret_command("2200F19000"));
        let mut r3 = Redactor::new(Privacy::Private);
        let mut tx = elm(Dir::Tx, "22 F1 87 F1 90");
        r3.event(&mut tx);
        let mut rx = elm(Dir::Rx, &format!("62 F1 87 01 F1 90 {}", hex(VIN)));
        r3.event(&mut rx);
        assert!(!leaks(&rx.text), "{}", rx.text);
    }

    #[test]
    fn hides_escaped_paths_linux_home_unseparated_macs_ips_and_plates() {
        let r = Redactor::new(Privacy::Private);
        assert_eq!(
            r.text(r"C:\\Users\\samue\\AppData\\Local\\obd.log"),
            r"C:\\Users\\[usuário]\\AppData\\Local\\obd.log"
        );
        assert_eq!(
            r.text("abrir /home/samuel/logs/obd.jsonl agora"),
            "abrir /home/[usuário]/logs/obd.jsonl agora"
        );
        assert_eq!(
            r.text(r"BTHENUM\{00001101-0000-1000-8000-00805f9b34fb}_LOCALMFG&0002\7&12345678&0&001DA568988B_C00000000"),
            r"BTHENUM\{00001101-0000-1000-8000-00805f9b34fb}_LOCALMFG&0002\7&12345678&0&001DA5xxxxxx_C00000000"
        );
        assert_eq!(r.text("BLE 001DA568988B"), "BLE 001DA5xxxxxx");
        assert_eq!(r.text("Wi-Fi 192.168.0.10:35000"), "Wi-Fi [oculto]:35000");
        assert_eq!(
            r.text("placa ABC-1234 e mercosul ABC1D23"),
            "placa [oculto] e mercosul [oculto]"
        );
        // Negative cases: DTCs, normal hex, protocols stay intact.
        assert_eq!(
            r.text("DTC P0171 U0100 B1234 C0035"),
            "DTC P0171 U0100 B1234 C0035"
        );
        assert_eq!(
            r.text("ISO-9141 KWP-2000 41 0C 1A F8"),
            "ISO-9141 KWP-2000 41 0C 1A F8"
        );
    }
}
