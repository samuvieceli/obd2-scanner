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
//!   Only the bytes that could be letters or digits of a VIN become `**`,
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
use crate::privacy::{Filter, HIDDEN, Privacy};

/// Commands whose answer holds the VIN or a serial number (normalized:
/// upper case, no spaces).
const SECRET_COMMANDS: &[&str] = &["0902", "22F190", "22F18C", "1A90"];
/// What replaces the Windows user name in a path.
const USER: &str = "[usuário]";
/// What replaces a hex byte that may be a VIN character.
const MASKED_BYTE: &str = "**";

pub struct Redactor {
    privacy: Privacy,
    names: Vec<String>,
    vins: Vec<String>,
    filter: Filter,
    /// Last command sent, normalized.
    last_tx: String,
}

impl Redactor {
    pub fn new(privacy: Privacy) -> Self {
        Self {
            privacy,
            names: Vec::new(),
            vins: Vec::new(),
            filter: Filter::new(privacy, std::iter::empty::<&str>()),
            last_tx: String::new(),
        }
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
        self.filter = f;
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
        if vin.len() >= 11 && !self.vins.contains(&vin) {
            self.vins.push(vin);
            self.rebuild();
        }
    }

    /// Learns the private texts of a settings snapshot or session details
    /// (values under `vin`, `profile`... keys).
    pub fn learn(&mut self, v: &Value) {
        self.filter.learn(v);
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
        if self.privacy == Privacy::Full {
            return;
        }
        if e.cat == Cat::Elm && e.dir == Some(Dir::Rx) {
            let secret_cmd = SECRET_COMMANDS.iter().any(|c| self.last_tx.starts_with(c));
            if secret_cmd || self.spells_known_vin(&e.text) {
                e.text = mask_hex(&e.text);
            }
        }
        if let Some(data) = e.data.as_mut() {
            if e.cat == Cat::System
                && e.text == "file saved"
                && let Some(fields) = data.as_object_mut()
                && let Some(path) = fields.get_mut("path")
            {
                *path = HIDDEN.into();
            }
            self.filter.learn(data);
            self.filter.apply(data);
            self.strings(data);
        }
        e.text = self.text(&e.text);
    }

    /// One text, outside the order of the diary (session details).
    pub fn text(&self, s: &str) -> String {
        if self.privacy == Privacy::Full {
            return s.to_owned();
        }
        hide_mac(&hide_user(&self.filter.text(s)))
    }

    /// Any JSON value (session details), keys and texts.
    pub fn value(&mut self, v: &mut Value) {
        if self.privacy == Privacy::Full {
            return;
        }
        self.filter.learn(v);
        self.filter.apply(v);
        self.strings(v);
    }

    fn strings(&self, v: &mut Value) {
        match v {
            Value::String(s) => *s = hide_mac(&hide_user(s)),
            Value::Array(items) => items.iter_mut().for_each(|x| self.strings(x)),
            Value::Object(map) => map.values_mut().for_each(|x| self.strings(x)),
            _ => {}
        }
    }

    /// Whether the hex bytes of an answer spell a VIN already seen (or its
    /// last 8 characters).
    fn spells_known_vin(&self, text: &str) -> bool {
        if self.vins.is_empty() {
            return false;
        }
        let spelled: String = hex_tokens(text)
            .filter_map(|b| vin_char(b).then_some(b as char))
            .collect();
        if spelled.len() < 8 {
            return false;
        }
        self.vins.iter().any(|v| {
            spelled.contains(v.as_str()) || (v.len() >= 17 && spelled.contains(&v[v.len() - 8..]))
        })
    }
}

/// Bytes written as two hex digits between spaces.
fn hex_tokens(text: &str) -> impl Iterator<Item = u8> + '_ {
    text.split_whitespace()
        .filter(|t| t.len() == 2)
        .filter_map(|t| u8::from_str_radix(t, 16).ok())
}

/// A byte that may be a character of a VIN: digits and capital letters
/// except I, O and Q (which a VIN never has, so `49 02` stays readable).
fn vin_char(b: u8) -> bool {
    (b.is_ascii_digit() || b.is_ascii_uppercase()) && !matches!(b, b'I' | b'O' | b'Q')
}

/// The answer with every byte that may be a VIN character replaced by
/// `**`. A line without spaces (`ATS0`) cannot be cut into bytes safely and
/// is hidden whole when it is long.
fn mask_hex(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            let trimmed = line.trim();
            if !trimmed.contains(' ') {
                let hexish = trimmed.len() > 8
                    && trimmed.bytes().all(|b| b.is_ascii_hexdigit() || b == b':');
                return if hexish {
                    HIDDEN.to_owned()
                } else {
                    line.to_owned()
                };
            }
            line.split(' ')
                .map(|tok| {
                    let byte = (tok.len() == 2)
                        .then(|| u8::from_str_radix(tok, 16).ok())
                        .flatten();
                    match byte {
                        Some(b) if vin_char(b) => MASKED_BYTE,
                        _ => tok,
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `C:\Users\<name>\...` (any drive, either slash, any case) with the name
/// replaced.
fn hide_user(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    let mut from = 0;
    while let Some(pos) = lower[from..].find("users") {
        let at = from + pos;
        let after = at + "users".len();
        from = after;
        let before_ok = at > 0 && matches!(s.as_bytes()[at - 1], b'\\' | b'/');
        let sep = s.as_bytes().get(after).copied();
        if !before_ok || !matches!(sep, Some(b'\\' | b'/')) {
            continue;
        }
        let name_start = after + 1;
        let name_end = s[name_start..]
            .find(['\\', '/', '"', '\'', '\n', ',', ';'])
            .map_or(s.len(), |i| name_start + i);
        if name_end == name_start || s[name_start..name_end].eq_ignore_ascii_case("public") {
            continue;
        }
        out.push_str(&s[last..name_start]);
        out.push_str(USER);
        last = name_end;
        from = name_end;
    }
    out.push_str(&s[last..]);
    out
}

/// Bluetooth addresses `AA:BB:CC:DD:EE:FF` (or with `-`) keep only their
/// first half.
fn hide_mac(s: &str) -> String {
    let b = s.as_bytes();
    if b.len() < 17 {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut last = 0;
    while i + 17 <= b.len() {
        let w = &b[i..i + 17];
        let sep = w[2];
        let is_mac = matches!(sep, b':' | b'-')
            && (0..6).all(|k| w[k * 3].is_ascii_hexdigit() && w[k * 3 + 1].is_ascii_hexdigit())
            && (0..5).all(|k| w[k * 3 + 2] == sep)
            && b.get(i + 17)
                .is_none_or(|c| !c.is_ascii_hexdigit() && *c != sep);
        if is_mac {
            let sep = sep as char;
            out.push_str(&s[last..i + 8]);
            out.push_str(&format!("{sep}xx{sep}xx{sep}xx"));
            i += 17;
            last = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&s[last..]);
    out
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
        let bytes: String = hex_tokens(text)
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
}
