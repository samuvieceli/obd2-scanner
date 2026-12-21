//! What the AI may see: the privacy switch.
//!
//! Two positions, chosen by the user:
//! - **Private** (default): exact dates and times, make, model year and
//!   country stay (the AI needs them to compare months and to know the car);
//!   the chassis number (VIN, which identifies one car), the profile name
//!   (which may hold the owner's name or the plate) and any location are
//!   removed.
//! - **Full**: everything goes as recorded.
//!
//! The filter works on the JSON the AI will receive, after every other step,
//! so nothing added later to a recording can slip past it by accident:
//! - keys that name a sensitive fact (`vin`, `serial`, `latitude`...) are
//!   dropped wherever they are;
//! - every text is searched for the known secrets (the VINs found in the
//!   data, the profile name) and for anything shaped like a VIN, which are
//!   replaced by [`HIDDEN`].

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// What replaces a hidden text (Portuguese; the default).
pub const HIDDEN: &str = "[oculto]";
/// What replaces a hidden text in an English export.
pub const HIDDEN_EN: &str = "[hidden]";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Privacy {
    #[default]
    Private,
    Full,
}

/// Words that make a key sensitive in Private mode, wherever they appear in
/// the key (`vin`, `vehicle_vin`, `vinNumber`, `ecu_serial`, `profileName`,
/// `latitude_deg`...). Keys are cut into words at `_`, `-`, spaces and
/// lower-to-upper case changes, so `driving` or `provincial` do not match.
/// `serial` and `plant` are parts of the VIN (decoded VIN info); the
/// location words are here so a future GPS track cannot leak by mistake.
const SENSITIVE_WORDS: &[&str] = &[
    "vin",
    "vins",
    "serial",
    "plant",
    "chassi",
    "chassis",
    "plate",
    "placa",
    "profile",
    "owner",
    "proprietario",
    "nome",
    "latitude",
    "longitude",
    "lat",
    "lon",
    "lng",
    "location",
    "geolocation",
    "coordinates",
    "coordinate",
    "gps",
    "route",
    "track",
    "host",
    "hostname",
    "ip",
    "mac",
    "bssid",
    "ssid",
    "imei",
    "email",
    "token",
    "password",
    "senha",
    "secret",
    "apikey",
];

/// Shortest name hidden anywhere in text as a whole word; 2-3 character names
/// ("Gol", "Ka", "Up", "Ana") are hidden only in delimited/identifying contexts
/// so common words ("Eu") do not blank normal prose. Counted in letters and digits.
const MIN_NAME_LEN: usize = 4;
/// Shortest delimited profile/car name hidden in identifying contexts.
const MIN_SHORT_NAME_LEN: usize = 2;
/// Shortest piece of a VIN hidden in the texts.
const MIN_VIN_PART: usize = 6;

/// The words of a key, lower case: `vehicleIdentificationNumber` →
/// `vehicle`, `identification`, `number`.
fn key_words(key: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in key.chars() {
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower && !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        cur.extend(c.to_lowercase());
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

pub(crate) fn device_name(map: &Map<String, Value>) -> Option<&str> {
    if !map.get("kind")?.as_str()?.eq_ignore_ascii_case("ble") {
        return None;
    }
    map.get("name")?.as_str().filter(|s| {
        !matches!(
            s.trim().to_ascii_uppercase().as_str(),
            "OBDII" | "OBD2" | "ELM327" | "V-LINK" | "VLINK" | "OBDLINK" | "VGATE" | "VEEPEAK"
        )
    })
}
/// Whether a key (or the `key` of an identity entry) names a private fact.
pub fn sensitive_key(key: &str) -> bool {
    let words = key_words(key);
    matches!(
        words
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice(),
        ["adapter", "name"] | ["api", "key"]
    ) || words.iter().any(|w| SENSITIVE_WORDS.contains(&w.as_str()))
        || (words.iter().any(|w| w == "identification") && words.iter().any(|w| w == "number"))
}

pub(crate) fn is_vin_key(key: &str) -> bool {
    let words = key_words(key);
    words
        .iter()
        .any(|s| matches!(s.as_str(), "vin" | "vins" | "chassis" | "chassi"))
        || (words.iter().any(|s| s == "identification") && words.iter().any(|s| s == "number"))
}

/// Whether a key names a user/vehicle/plate label whose short values (2-3 chars)
/// should be learned with delimited-context protection via [`Filter::add_name`].
pub(crate) fn is_name_key(key: &str) -> bool {
    key_words(key).iter().any(|w| {
        matches!(
            w.as_str(),
            "host"
                | "hostname"
                | "ssid"
                | "profile"
                | "owner"
                | "proprietario"
                | "nome"
                | "plate"
                | "placa"
        )
    })
}
/// Make, model year and country decoded from the VIN: what Private still
/// shows about the car.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct VehicleSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_year: Option<u16>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub country: String,
}

impl VehicleSummary {
    /// From a VIN, or `None` when it is missing or not a valid VIN.
    pub fn from_vin(vin: Option<&str>, current_year: u16) -> Option<Self> {
        let info = obd_core::vin::decode_vin(vin?, current_year);
        info.valid_format.then_some(Self {
            manufacturer: info.manufacturer,
            model_year: info.model_year,
            country: info.country,
        })
    }
}

/// A text to hide, kept as its letters and digits in lower case, so it is
/// found whatever the case, accents kept, and whatever spaces or dashes
/// were put between its characters ("9BW ZZZ 377...", "Carro  do  João").
#[derive(PartialEq)]
struct Secret {
    chars: Vec<char>,
    /// Names must be whole words ("Load" does not hide "engine_load");
    /// VINs are hidden even glued to other text ("VIN9BW...").
    whole_word: bool,
    /// Short names (2-3 chars) only match in delimited/identifying contexts.
    delimited_only: bool,
}

/// Letters and digits of `text` in lower case, with the byte range each came
/// from.
fn fold(text: &str) -> Vec<(char, usize, usize)> {
    let mut out = Vec::<(char, usize, usize)>::new();
    for (i, c) in text.char_indices() {
        if ('\u{300}'..='\u{36f}').contains(&c) {
            if let Some((_, _, end)) = out.last_mut() {
                *end = i + c.len_utf8();
            }
            continue;
        }
        for lower in c.to_lowercase().filter(|c| c.is_alphanumeric()) {
            let base = match lower {
                'á' | 'à' | 'ã' | 'â' | 'ä' => 'a',
                'ç' => 'c',
                'é' | 'ê' | 'è' | 'ë' => 'e',
                'í' | 'ì' | 'î' | 'ï' => 'i',
                'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
                'ú' | 'ù' | 'û' | 'ü' => 'u',
                'ñ' => 'n',
                other => other,
            };
            out.push((base, i, i + c.len_utf8()));
        }
    }
    out
}

fn folded(text: &str) -> Vec<char> {
    fold(text).into_iter().map(|(c, _, _)| c).collect()
}

/// The filter for one answer to the AI.
pub struct Filter {
    privacy: Privacy,
    secrets: Vec<Secret>,
    marker: &'static str,
}

impl Filter {
    /// `names`: texts known to be private as whole words (profile name,
    /// names of the recordings). VINs go in with [`Filter::add_vin`], and
    /// those inside the data are found by [`Filter::learn`].
    pub fn new<I, S>(privacy: Privacy, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut f = Self {
            privacy,
            secrets: Vec::new(),
            marker: HIDDEN,
        };
        for n in names {
            f.add_name(n.as_ref());
        }
        f
    }

    /// Registers a private name (profile, owner, plate). Names of 4+
    /// alphanumeric characters are hidden as whole words anywhere; 2-3
    /// character names ("Gol", "Ka", "Ana") are hidden only in delimited or
    /// identifying contexts.
    pub fn add_name(&mut self, name: &str) {
        let delimited_only = folded(name).len() < MIN_NAME_LEN;
        self.add(name, true, delimited_only, MIN_SHORT_NAME_LEN);
    }

    pub(crate) fn add_learned(&mut self, text: &str, as_name: bool) {
        if as_name {
            self.add_name(text);
        } else {
            self.add(text, true, false, MIN_VIN_PART);
        }
    }

    pub fn privacy(&self) -> Privacy {
        self.privacy
    }

    /// Hidden texts become [`HIDDEN_EN`] instead of [`HIDDEN`] (an export
    /// in English).
    pub fn in_language(mut self, portuguese: bool) -> Self {
        self.marker = if portuguese { HIDDEN } else { HIDDEN_EN };
        self
    }

    fn add(&mut self, text: &str, whole_word: bool, delimited_only: bool, min: usize) {
        let chars = folded(text);
        if chars.len() < min {
            return;
        }
        let secret = Secret {
            chars,
            whole_word,
            delimited_only,
        };
        if !self.secrets.contains(&secret) {
            self.secrets.push(secret);
        }
    }

    /// A chassis number to hide anywhere, also its last 8 characters (the
    /// part that tells one car from another).
    pub fn add_vin(&mut self, vin: &str) {
        self.add(vin, false, false, MIN_VIN_PART);
        let chars = folded(vin);
        if chars.len() >= 17 {
            let tail: String = chars[chars.len() - 8..].iter().collect();
            self.add(&tail, false, false, MIN_VIN_PART);
        }
    }

    /// Learns the texts kept under sensitive keys in `v` (e.g. the VIN of
    /// each control unit, its serial part), so they are also hidden where
    /// they show up in other texts. Call before [`Filter::apply`].
    pub fn learn(&mut self, v: &Value) {
        match v {
            Value::Object(map) => {
                if let Some(name) = device_name(map) {
                    self.add_name(name);
                }
                for (k, x) in map {
                    // A group under a sensitive key (`vinInfo`) is read
                    // field by field below: its make and year are not secret.
                    if sensitive_key(k) && !x.is_object() {
                        self.learn_all(x, k);
                    }
                    self.learn(x);
                }
                // {"key": "vin", "value": "9BW..."} (identity lists).
                if let (Some(Value::String(k)), Some(x)) = (map.get("key"), map.get("value"))
                    && sensitive_key(k)
                {
                    self.learn_all(x, k);
                }
            }
            Value::Array(items) => items.iter().for_each(|x| self.learn(x)),
            _ => {}
        }
    }

    /// Every text under a sensitive key, also inside lists and numbers.
    fn learn_all(&mut self, v: &Value, key: &str) {
        match v {
            Value::String(s) if is_vin_key(key) => self.add_vin(s),
            Value::String(s) => self.add_learned(s, is_name_key(key)),
            Value::Number(n) => self.add(&n.to_string(), true, false, MIN_VIN_PART),
            Value::Array(items) => items.iter().for_each(|x| self.learn_all(x, key)),
            Value::Object(_) => self.learn(v),
            _ => {}
        }
    }

    /// Removes what the AI may not see from `v`, in place.
    pub fn apply(&self, v: &mut Value) {
        if self.privacy == Privacy::Full {
            return;
        }
        match v {
            Value::Object(map) => {
                let old = std::mem::take(map);
                let ble = old
                    .get("kind")
                    .and_then(Value::as_str)
                    .is_some_and(|v| v.eq_ignore_ascii_case("ble"));
                let tcp = old
                    .get("kind")
                    .and_then(Value::as_str)
                    .is_some_and(|v| v.eq_ignore_ascii_case("tcp"));
                let id_pair = matches!(old.get("key"), Some(Value::String(k)) if sensitive_key(k));
                let mut out = Map::new();
                for (k, mut x) in old {
                    // VIN info also carries the nonidentifying vehicle summary.
                    let vin_info = matches!(k.as_str(), "vinInfo" | "vin_info") && x.is_object();
                    // A measurement can keep private data in statistics or chart
                    // points alongside `key`, not just the identity field `value`.
                    if (sensitive_key(&k) && !vin_info) || (id_pair && k != "key") {
                        continue;
                    }
                    if ble && matches!(k.as_str(), "name" | "id") {
                        continue;
                    }
                    if tcp && k == "host" {
                        continue;
                    }
                    if matches!(k.as_str(), "adapter" | "transport")
                        && let Some(label) = x.as_str()
                    {
                        x = Value::String(self.adapter(label));
                    } else {
                        self.apply(&mut x);
                    }
                    // Keys are names from the program (parameters, fields):
                    // only a VIN is looked for in them, never a name, so a
                    // recording called "Load" cannot rename `engine_load`.
                    out.insert(self.hide(&k, false), x);
                }
                *map = out;
            }
            Value::Array(items) => items.iter_mut().for_each(|x| self.apply(x)),
            Value::String(s) => *s = self.text(s),
            _ => {}
        }
    }

    /// Adapter names are user-controlled. Only expose a known transport.
    pub fn adapter(&self, label: &str) -> String {
        if self.privacy == Privacy::Full {
            return label.to_owned();
        }
        let category = label
            .split_once('(')
            .map_or(label, |(_, s)| s)
            .split([' ', ')'])
            .next()
            .unwrap_or_default();
        ["BLE", "USB", "TCP", "Serial", "Wi-Fi", "Bluetooth"]
            .into_iter()
            .find(|name| category.eq_ignore_ascii_case(name))
            .map_or_else(|| "ELM327".to_owned(), |name| format!("ELM327 ({name})"))
    }

    /// `s` with the secrets and anything shaped like a VIN replaced.
    pub fn text(&self, s: &str) -> String {
        self.hide(s, true)
    }

    fn hide(&self, s: &str, names: bool) -> String {
        if self.privacy == Privacy::Full {
            return s.to_owned();
        }
        let f = fold(s);
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        for secret in self.secrets.iter().filter(|x| names || !x.whole_word) {
            let n = secret.chars.len();
            if n == 0 || f.len() < n {
                continue;
            }
            for i in 0..=f.len() - n {
                if f[i..i + n]
                    .iter()
                    .map(|x| x.0)
                    .eq(secret.chars.iter().copied())
                {
                    let (start, end) = (f[i].1, f[i + n - 1].2);
                    if secret.whole_word && !word_edges(s, start, end) {
                        continue;
                    }
                    if secret.delimited_only && !is_delimited_short_match(s, start, end) {
                        continue;
                    }
                    ranges.push((start, end));
                }
            }
        }
        let out = if ranges.is_empty() {
            s.to_owned()
        } else {
            cut(s, ranges, self.marker)
        };
        let out = hide_vin_shapes(&out, self.marker);
        let out = hide_credentials(&out, self.marker);
        let out = hide_user_paths(&out, self.marker);
        let out = hide_mac_and_ble(&out, self.marker);
        let out = hide_ipv6(&out, self.marker);
        let out = hide_ipv4(&out, self.marker);
        if !names {
            return out;
        }
        hide_plates(&out, self.marker)
    }
}

/// Whether `s[start..end]` is not glued to other letters or digits.
///
/// `_` joins words only inside bare parameter names (`engine_load`: lower case
/// ASCII, digits and `_`, not inside paths or file names). Elsewhere it
/// separates them, as in saved file names (`OBD2_Gravação_Onix_2026-12-02.json`
/// or `relatorio_gol_2026.pdf`).
fn word_edges(s: &str, start: usize, end: usize) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let token_start = s[..start]
        .rfind(|c: char| !word(c))
        .map_or(0, |i| i + s[i..].chars().next().map_or(1, char::len_utf8));
    let token_end = s[end..]
        .find(|c: char| !word(c))
        .map_or(s.len(), |i| end + i);
    let in_path_or_file = s[..token_start].ends_with(['/', '\\'])
        || s[token_end..]
            .strip_prefix('.')
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphanumeric()));
    let key = !in_path_or_file
        && s[token_start..token_end]
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    let joins = |c: char| c.is_alphanumeric() || (key && c == '_');
    let before = s[..start].chars().next_back().is_none_or(|c| !joins(c));
    let after = s[end..].chars().next().is_none_or(|c| !joins(c));
    before && after
}

/// Whether a 2-3 character name appears in an identifying/delimited context
/// (path segment, filename token with `_`/`-`/`.`ext, or exact standalone label)
/// rather than ordinary prose.
fn is_delimited_short_match(s: &str, start: usize, end: usize) -> bool {
    if s[..start].trim().is_empty() && s[end..].trim().is_empty() {
        return true;
    }
    let is_delim = |c: char| matches!(c, '_' | '-' | '\\' | '/' | ':' | '=');
    let before = s[..start].chars().next_back();
    let after = s[end..].chars().next();
    let dot_ext =
        after == Some('.') && s[end + 1..].starts_with(|c: char| c.is_ascii_alphanumeric());
    let before_delim = before.is_some_and(is_delim);
    let after_delim = after.is_some_and(is_delim) || dot_ext;
    (before_delim || after_delim)
        && before.is_none_or(|c| !c.is_alphanumeric())
        && after.is_none_or(|c| !c.is_alphanumeric())
}

/// `s` with each byte range (merged when they overlap) replaced by [`HIDDEN`].
fn cut(s: &str, mut ranges: Vec<(usize, usize)>, marker: &str) -> String {
    ranges.sort_unstable();
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for (start, end) in ranges {
        if end <= last {
            continue;
        }
        if start >= last {
            out.push_str(&s[last..start]);
            out.push_str(marker);
        }
        last = end;
    }
    out.push_str(&s[last..]);
    out
}

/// Whether a run of letters and digits looks like a VIN: 17 characters
/// without I, O or Q, with both letters and digits.
fn vin_shaped(run: &str) -> bool {
    run.len() == 17
        && run.bytes().all(|b| {
            b.is_ascii_alphanumeric() && !matches!(b.to_ascii_uppercase(), b'I' | b'O' | b'Q')
        })
        && run.bytes().any(|b| b.is_ascii_digit())
        && run.bytes().any(|b| b.is_ascii_alphabetic())
}

fn hide_vin_shapes(s: &str, marker: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run_start = None;
    let flush = |out: &mut String, run: &str| {
        if vin_shaped(run) {
            out.push_str(marker);
        } else {
            out.push_str(run);
        }
    };
    for (i, c) in s.char_indices() {
        if c.is_ascii_alphanumeric() {
            run_start.get_or_insert(i);
        } else {
            if let Some(st) = run_start.take() {
                flush(&mut out, &s[st..i]);
            }
            out.push(c);
        }
    }
    if let Some(st) = run_start {
        flush(&mut out, &s[st..]);
    }
    out
}

/// Replaces Windows (`C:\Users\<name>\...`, `C:\\Users\\<name>\\...`,
/// `c:/users/<name>/...`) and Linux (`/home/<name>/...`) user folder names
/// with `replacement`. Already-masked `[...]` segments and `Users\Public` stay.
pub(crate) fn hide_user_paths(s: &str, replacement: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    let mut from = 0;

    while from < bytes.len() {
        let next_users = lower[from..].find("users").map(|p| (from + p, 5, true));
        let next_docs = lower[from..]
            .find("documents and settings")
            .map(|p| (from + p, 22, true));
        let next_home = lower[from..].find("home").map(|p| (from + p, 4, false));
        let Some((at, word_len, is_users)) = [next_users, next_docs, next_home]
            .into_iter()
            .flatten()
            .min_by_key(|x| x.0)
        else {
            break;
        };
        let after = at + word_len;
        from = after;

        let sep = bytes.get(after).copied();
        let valid_prefix = if is_users {
            at > 0 && matches!(bytes[at - 1], b'\\' | b'/') && matches!(sep, Some(b'\\' | b'/'))
        } else {
            at > 0
                && bytes[at - 1] == b'/'
                && sep == Some(b'/')
                && (at == 1
                    || !matches!(
                        bytes[at - 2],
                        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_'
                    ))
        };
        if !valid_prefix {
            continue;
        }
        let mut name_start = after + 1;
        // Support JSON-escaped double backslashes (`C:\\Users\\name\\...`).
        if is_users && sep == Some(b'\\') && bytes.get(name_start) == Some(&b'\\') {
            name_start += 1;
        }
        let tail = &s[name_start..];
        let mut end = tail
            .find(['\\', '/', '"', '\'', '\n', '\r', ',', ';', ')', '\t'])
            .unwrap_or(tail.len());
        for (at, _) in tail[..end].match_indices(' ') {
            let next = &tail[at + 1..];
            let word = next.split_whitespace().next().unwrap_or("");
            if next.starts_with(['/', '\\'])
                || word.starts_with("http")
                || word.as_bytes().get(1) == Some(&b':')
                || matches!(
                    word,
                    "from"
                        | "to"
                        | "at"
                        | "arquivo"
                        | "salvo"
                        | "em"
                        | "para"
                        | "not"
                        | "failed"
                        | "missing"
                )
            {
                end = at;
                break;
            }
        }
        let name_end = name_start + end;
        let name = &s[name_start..name_end];
        if name.is_empty()
            || (is_users && name.eq_ignore_ascii_case("public"))
            || (name.starts_with('[') && name.ends_with(']'))
        {
            continue;
        }
        out.push_str(&s[last..name_start]);
        out.push_str(replacement);
        last = name_end;
        from = name_end;
    }
    out.push_str(&s[last..]);
    out
}

/// Masks separated MAC addresses (`AA:BB:CC:DD:EE:FF`, `AA-BB-CC-DD-EE-FF`),
/// BlueZ `dev_AA_BB_CC_DD_EE_FF`, unseparated 12-hex Bluetooth addresses in
/// `BTHENUM` / `BLE ` contexts, and BLE UUID identifiers (`BLE <uuid>`).
pub(crate) fn hide_mac_and_ble(s: &str, marker: &str) -> String {
    let mut step1 = hide_separated_macs(s);
    if step1.to_ascii_uppercase().contains("BTHENUM") {
        step1 = hide_bthenum_hex_macs(&step1);
    }
    hide_ble_identifiers(&step1, marker)
}

fn hide_separated_macs(s: &str) -> String {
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
        let sep_ok = matches!(sep, b':' | b'-')
            || (sep == b'_' && i >= 4 && b[i - 4..i].eq_ignore_ascii_case(b"dev_"));
        let is_mac = sep_ok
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

fn hide_bthenum_hex_macs(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut last = 0;
    while i + 12 <= b.len() {
        let prev = i.checked_sub(1).map(|p| b[p]);
        let next = b.get(i + 12).copied();
        let bounded = prev.is_none_or(|c| !c.is_ascii_hexdigit() && c != b'-')
            && next.is_none_or(|c| !c.is_ascii_hexdigit() && c != b'-');
        if bounded
            && b[i..i + 12].iter().all(u8::is_ascii_hexdigit)
            && b[i..i + 12].iter().any(|&c| c != b'0')
        {
            out.push_str(&s[last..i + 6]);
            out.push_str("xxxxxx");
            i += 12;
            last = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&s[last..]);
    out
}

fn is_uuid_36(b: &[u8]) -> bool {
    b.len() == 36
        && b[8] == b'-'
        && b[13] == b'-'
        && b[18] == b'-'
        && b[23] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| matches!(i, 8 | 13 | 18 | 23) || c.is_ascii_hexdigit())
}

/// Known standard/app BLE GATT service and characteristic UUIDs kept visible for debugging.
const KNOWN_GATT_UUIDS: &[&str] = &[
    "E7810A71-73AE-499D-8C15-FAA9AEF0C3F2",
    "BEF8D6C9-9C21-4C9E-B632-BD58C1009F9F",
    "6E400001-B5A3-F393-E0A9-E50E24DCCA9E",
    "49535343-FE7D-4AE5-8FA9-9FAFD205E455",
    "0000FE59-0000-1000-8000-00805F9B34FB",
    "00001530-1212-EFDE-1523-785FEABCD123",
    "F000FFC0-0451-4000-B000-000000000000",
    "0000FEF5-0000-1000-8000-00805F9B34FB",
    "1D14D6EE-FD63-4FA1-BFA4-8F47B42119F0",
    "00060000-F8CE-11E4-ABF4-0002A5D5C51B",
    "8D53DC1D-1DB7-4CD3-868B-8A527460AA84",
    "8EC90001-F315-4F60-9FB8-838830DAEA50",
    "DA2E7828-FBCE-4E01-AE9E-261174997C48",
];

fn is_standard_bt_uuid(uuid: &str) -> bool {
    uuid.len() == 36
        && uuid[8..].eq_ignore_ascii_case("-0000-1000-8000-00805F9B34FB")
        && uuid[..8].bytes().all(|b| b.is_ascii_hexdigit())
}

fn hide_standalone_uuids(s: &str, marker: &str) -> String {
    let b = s.as_bytes();
    if b.len() < 36 {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut last = 0;
    while i + 36 <= b.len() {
        let prev_ok = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        let next_ok = b.get(i + 36).is_none_or(|c| !c.is_ascii_alphanumeric());
        if prev_ok && next_ok && is_uuid_36(&b[i..i + 36]) {
            let candidate = &s[i..i + 36];
            if !is_standard_bt_uuid(candidate)
                && !KNOWN_GATT_UUIDS
                    .iter()
                    .any(|u| u.eq_ignore_ascii_case(candidate))
            {
                out.push_str(&s[last..i]);
                out.push_str(marker);
                i += 36;
                last = i;
                continue;
            }
            i += 36;
            continue;
        }
        i += 1;
    }
    out.push_str(&s[last..]);
    out
}

fn hide_ble_identifiers(s: &str, marker: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    let mut from = 0;
    while let Some(pos) = lower[from..].find("ble ") {
        let at = from + pos;
        let id_start = at + 4;
        from = id_start;
        if at > 0 && bytes[at - 1].is_ascii_alphanumeric() {
            continue;
        }
        let id_end = s[id_start..]
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(c, '.' | ':' | '}' | ')' | ']' | ',' | ';' | '"' | '\'')
            })
            .map_or(s.len(), |i| id_start + i);
        let token = &s[id_start..id_end];
        let tb = token.as_bytes();
        if tb.len() == 12 && tb.iter().all(u8::is_ascii_hexdigit) {
            out.push_str(&s[last..id_start + 6]);
            out.push_str("xxxxxx");
            last = id_end;
            from = id_end;
        } else if is_uuid_36(tb) {
            out.push_str(&s[last..id_start]);
            out.push_str(marker);
            last = id_end;
            from = id_end;
        }
    }
    out.push_str(&s[last..]);
    hide_standalone_uuids(&out, marker)
}

fn hide_credentials(s: &str, marker: &str) -> String {
    if !s.contains('@') {
        return s.to_owned();
    }
    let mut ranges = Vec::new();
    let mut last = 0;
    for (at, _) in s.match_indices('@') {
        let left = &s[last..at];
        let start = left
            .rfind(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '(' | '['))
            .map_or(0, |i| i + left[i..].chars().next().unwrap().len_utf8());
        let start = start + last;
        let left = &s[start..at];
        last = at + 1;
        if let Some(scheme) = left.rfind("://") {
            ranges.push((start + scheme + 3, at));
            continue;
        }
        let domain = &s[at + 1..];
        let len = domain
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
            .count();
        if !left.is_empty() && domain[..len].contains('.') {
            ranges.push((start, at + 1 + len));
        }
    }
    cut(s, ranges, marker)
}
/// Replaces literal IPv6 addresses validated via `std::net::Ipv6Addr`.
pub(crate) fn hide_ipv6(s: &str, marker: &str) -> String {
    if !s.contains("::") && s.bytes().filter(|&c| c == b':').count() < 2 {
        return s.to_owned();
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut last = 0;
    while i < b.len() {
        let is_v6_char = |c: u8| c.is_ascii_hexdigit() || c == b':' || c == b'.';
        if !is_v6_char(b[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && is_v6_char(b[i]) {
            i += 1;
        }
        let raw = &s[start..i];
        let candidate = raw.trim_matches('.');
        if !candidate.contains(':') {
            continue;
        }
        let parsed = |v: &str| v.len() >= 3 && v.parse::<std::net::Ipv6Addr>().is_ok();
        let suffix = candidate.split_once(':').map(|(_, s)| s);
        let Some(addr) = [Some(candidate), suffix]
            .into_iter()
            .flatten()
            .find_map(|v| {
                if parsed(v) {
                    return Some(v);
                }
                let without_separator = v.trim_end_matches(':');
                if parsed(without_separator) {
                    return Some(without_separator);
                }
                let (host, port) = without_separator.rsplit_once(':')?;
                (port.parse::<u16>().is_ok() && parsed(host)).then_some(host)
            })
        else {
            continue;
        };
        let begin = start + raw.find(addr).unwrap();
        let mut end = begin + addr.len();
        if b.get(end) == Some(&b'%') {
            end += 1;
            while end < b.len()
                && (b[end].is_ascii_alphanumeric() || matches!(b[end], b'.' | b'_' | b'-'))
            {
                end += 1;
            }
            i = end;
        }
        if b.get(end).is_none_or(|x| !x.is_ascii_alphanumeric()) {
            out.push_str(&s[last..begin]);
            out.push_str(marker);
            last = end;
        }
    }
    out.push_str(&s[last..]);
    out
}

/// Replaces IPv4 addresses (`192.168.0.10`, including inside `Wi-Fi 192.168.0.10:35000`).
pub(crate) fn hide_ipv4(s: &str, marker: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut last = 0;
    while i < b.len() {
        if b[i].is_ascii_digit()
            && (i == 0 || (!b[i - 1].is_ascii_alphanumeric() && b[i - 1] != b'.'))
            && let Some(end) = match_ipv4(b, i)
        {
            out.push_str(&s[last..i]);
            out.push_str(marker);
            i = end;
            last = end;
            continue;
        }
        i += 1;
    }
    out.push_str(&s[last..]);
    out
}

fn match_ipv4(b: &[u8], start: usize) -> Option<usize> {
    let mut pos = start;
    for octet_idx in 0..4 {
        let oct_start = pos;
        while pos < b.len() && b[pos].is_ascii_digit() && pos - oct_start < 3 {
            pos += 1;
        }
        let oct_len = pos - oct_start;
        if oct_len == 0 || (oct_len > 1 && b[oct_start] == b'0') {
            return None;
        }
        let val: u16 = std::str::from_utf8(&b[oct_start..pos]).ok()?.parse().ok()?;
        if val > 255 {
            return None;
        }
        if octet_idx < 3 {
            if b.get(pos) != Some(&b'.') {
                return None;
            }
            pos += 1;
        }
    }
    if b.get(pos)
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'.')
    {
        return None;
    }
    Some(pos)
}

const TECHNICAL_PREFIXES: &[&str] = &[
    "ISO", "SAE", "KWP", "OBD", "CAN", "ECU", "ECM", "TCM", "ABS", "BCM", "PID", "DID", "DTC",
    "ELM", "STN", "USB", "COM", "BLE", "TCP", "UDP", "MAC", "ERR", "RFC", "UTC", "CSV", "PDF",
    "API", "APP", "LOG", "SIM", "WIN", "MCP", "OSX",
];

fn same_ascii_case(letters: &[u8]) -> bool {
    letters.iter().all(u8::is_ascii_uppercase) || letters.iter().all(u8::is_ascii_lowercase)
}

/// Replaces Brazilian license plates (`ABC-1234` and Mercosul `ABC1D23`) in
/// free text without matching DTCs (`P0171`, `U0100`, `B1234`, `C0035`),
/// parameter keys, or technical standards (`ISO-9141`, `KWP-2000`).
pub(crate) fn hide_plates(s: &str, marker: &str) -> String {
    let b = s.as_bytes();
    if b.len() < 7 {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut last = 0;
    while i + 7 <= b.len() {
        let prev_ok = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if prev_ok && b[i].is_ascii_alphabetic() {
            // Old format: LLL-DDDD (8 bytes).
            if i + 8 <= b.len()
                && b[i..i + 3].iter().all(u8::is_ascii_alphabetic)
                && b[i + 3] == b'-'
                && b[i + 4..i + 8].iter().all(u8::is_ascii_digit)
                && b.get(i + 8).is_none_or(|c| !c.is_ascii_alphanumeric())
                && same_ascii_case(&b[i..i + 3])
            {
                let prefix = s[i..i + 3].to_ascii_uppercase();
                if !TECHNICAL_PREFIXES.contains(&prefix.as_str()) {
                    out.push_str(&s[last..i]);
                    out.push_str(marker);
                    i += 8;
                    last = i;
                    continue;
                }
            }
            // Mercosul format: LLL D L DD (7 bytes).
            if b[i..i + 3].iter().all(u8::is_ascii_alphabetic)
                && b[i + 3].is_ascii_digit()
                && b[i + 4].is_ascii_alphanumeric()
                && b[i + 5..i + 7].iter().all(u8::is_ascii_digit)
                && b.get(i + 7).is_none_or(|c| !c.is_ascii_alphanumeric())
                && if b[i + 4].is_ascii_digit() {
                    same_ascii_case(&b[i..i + 3])
                } else {
                    same_ascii_case(&[b[i], b[i + 1], b[i + 2], b[i + 4]])
                }
            {
                let prefix = s[i..i + 3].to_ascii_uppercase();
                if !TECHNICAL_PREFIXES.contains(&prefix.as_str()) {
                    out.push_str(&s[last..i]);
                    out.push_str(marker);
                    i += 7;
                    last = i;
                    continue;
                }
            }
        }
        i += 1;
    }
    out.push_str(&s[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const VIN: &str = "9BWZZZ377VT004251";

    fn sample() -> Value {
        json!({
            "started_at_unix_ms": 1_764_000_000_000u64,
            "vehicle": {"vin": VIN, "calibration_id": "1037394113", "ecu_name": "ECM-EngineControl"},
            "diagnostics": [{
                "vehicle": {"identity": {"vin": VIN}, "vinInfo": {"vin": VIN, "serial": "004251", "plant_code": "T", "manufacturer": "Volkswagen", "model_year": 1997}},
                "ecus": [{"address": "7E8", "vin": "9BWAA05U5BP012345", "ids": [{"key": "vin", "value": "9BWAA05U5BP012345"}, {"key": "cal_id", "value": "ABC"}]}]
            }],
            "events": [{"kind": "manual", "code": "nota sobre 9bwzzz377vt004251 e Carro do Samuel"}],
            "track": [{"lat": -23.5, "lon": -46.6}],
            "frames": [{"t_ms": 0, "values": {"rpm": 812.5}}]
        })
    }

    fn filtered(privacy: Privacy) -> Value {
        let mut v = sample();
        let mut f = Filter::new(privacy, ["Carro do Samuel"]);
        f.add_vin(VIN);
        f.learn(&v);
        f.apply(&mut v);
        v
    }

    #[test]
    fn private_mode_leaves_no_vin_name_or_location_anywhere() {
        let text = filtered(Privacy::Private).to_string().to_uppercase();
        for secret in [
            VIN,
            "9BWAA05U5BP012345",
            "004251",
            "CARRO DO SAMUEL",
            "-23.5",
            "PLANT_CODE",
        ] {
            assert!(!text.contains(secret), "{secret} leaked: {text}");
        }
    }

    #[test]
    fn private_mode_keeps_dates_make_year_and_readings() {
        let v = filtered(Privacy::Private);
        assert_eq!(v["started_at_unix_ms"], 1_764_000_000_000u64);
        assert_eq!(v["vehicle"]["calibration_id"], "1037394113");
        assert_eq!(
            v["diagnostics"][0]["vehicle"]["vinInfo"]["manufacturer"],
            "Volkswagen"
        );
        assert_eq!(
            v["diagnostics"][0]["vehicle"]["vinInfo"]["model_year"],
            1997
        );
        assert_eq!(v["diagnostics"][0]["ecus"][0]["ids"][1]["value"], "ABC");
        assert_eq!(v["frames"][0]["values"]["rpm"], 812.5);
        assert_eq!(v["events"][0]["code"], "nota sobre [oculto] e [oculto]");
    }

    #[test]
    fn full_mode_changes_nothing() {
        assert_eq!(filtered(Privacy::Full), sample());
    }

    #[test]
    fn vin_shapes_are_hidden_but_not_other_codes() {
        let f = Filter::new(Privacy::Private, Vec::<String>::new());
        assert_eq!(f.text("VIN: 9BWZZZ377VT004251."), "VIN: [oculto].");
        let en = Filter::new(Privacy::Private, Vec::<String>::new()).in_language(false);
        assert_eq!(en.text("VIN: 9BWZZZ377VT004251."), "VIN: [hidden].");
        // Trouble codes, parameter names, long words and 17 digits stay.
        for keep in [
            "P0301",
            "mfr_208_vss_6a8",
            "INTERNACIONALIZAR",
            "12345678901234567",
            "1037394113",
        ] {
            assert_eq!(f.text(keep), keep);
        }
    }

    #[test]
    fn adapter_label_is_never_free_text_in_private_mode() {
        for (privacy, expected) in [
            (Privacy::Private, "ELM327 (BLE)"),
            (Privacy::Full, "ELM327 (BLE ABC1D23 Orange)"),
        ] {
            let f = Filter::new(privacy, Vec::<String>::new());
            let mut info = serde_json::json!({"adapter":"ELM327 (BLE ABC1D23 Orange)", "code":"P0171", "protocol":"ISO-9141"});
            f.apply(&mut info);
            assert_eq!(info["adapter"], expected);
            assert_eq!(info["code"], "P0171");
            assert_eq!(info["protocol"], "ISO-9141");
        }
    }

    #[test]
    fn nested_ble_identity_does_not_leave_the_private_diary() {
        let mut event = serde_json::json!({"target":{"kind":"ble","name":"Orchid Den","id":"Garden Blue"},"adapter":{"transport":"BLE Orchid Den","protocol":"CAN"}});
        let original = event.clone();
        Filter::new(Privacy::Full, Vec::<String>::new()).apply(&mut event);
        assert_eq!(event, original);
        Filter::new(Privacy::Private, Vec::<String>::new()).apply(&mut event);
        assert_eq!(event["target"], serde_json::json!({"kind":"ble"}));
        assert_eq!(event["adapter"]["transport"], "ELM327 (BLE)");
        assert_eq!(event["adapter"]["protocol"], "CAN");
    }

    #[test]
    fn names_with_accents_and_spaced_vins_are_found() {
        let mut f = Filter::new(Privacy::Private, ["Carro do João"]);
        f.add_vin(VIN);
        assert_eq!(f.text("carro  DO joão andou"), "[oculto] andou");
        assert_eq!(f.text("chassi 9bw zzz 377-vt-004251."), "chassi [oculto].");
        assert_eq!(f.text("VIN9BWZZZ377VT004251"), "VIN[oculto]");
        assert_eq!(f.text("final VT004251"), "final [oculto]");
    }

    #[test]
    fn names_hide_whole_words_only_and_never_keys() {
        let mut v = serde_json::json!({"engine_load": 1, "events": [{"code": "engine_load"}, {"code": "Load"}]});
        let f = Filter::new(Privacy::Private, ["Load"]);
        f.apply(&mut v);
        assert_eq!(v["engine_load"], 1);
        assert_eq!(v["events"][0]["code"], "engine_load");
        assert_eq!(v["events"][1]["code"], "[oculto]");
    }

    #[test]
    fn names_are_hidden_in_saved_file_names() {
        let f = Filter::new(Privacy::Private, ["Onix", "load"]);
        assert_eq!(
            f.text(r"C:\Desktop\OBD2_Gravação_Onix_2026-12-02_15-59-30.json"),
            r"C:\Desktop\OBD2_Gravação_[oculto]_2026-12-02_15-59-30.json"
        );
        assert_eq!(
            f.text("OBD2_Relatório_onix_2026.pdf"),
            "OBD2_Relatório_[oculto]_2026.pdf"
        );
        // Parameter names keep their words.
        assert_eq!(f.text("engine_load e load_b1"), "engine_load e load_b1");
        assert_eq!(f.text("Load"), "[oculto]");
    }

    #[test]
    fn key_names_are_read_by_words() {
        for k in [
            "vin",
            "VIN",
            "vehicle_vin",
            "vinNumber",
            "ecu_serial",
            "profileName",
            "latitude_deg",
            "gpsFix",
            "vehicleIdentificationNumber",
            "chassi",
        ] {
            assert!(sensitive_key(k), "{k}");
        }
        for k in [
            "driving",
            "provincial",
            "rpm",
            "lateral_accel",
            "ecu_name",
            "calibration_id",
            "engine_load",
        ] {
            assert!(!sensitive_key(k), "{k}");
        }
    }

    #[test]
    fn values_under_sensitive_keys_are_learned_even_in_lists() {
        let mut v = serde_json::json!({"vins": ["9BWAA05U5BP012345"], "note": "9bwaa05u5bp012345"});
        let mut f = Filter::new(Privacy::Private, Vec::<String>::new());
        f.learn(&v);
        f.apply(&mut v);
        assert!(!v.to_string().to_lowercase().contains("9bwaa05u5bp012345"));
    }

    #[test]
    fn short_names_are_not_used_as_secrets() {
        let f = Filter::new(Privacy::Private, ["Eu", ""]);
        assert_eq!(f.text("Eu vi a luz"), "Eu vi a luz");
    }

    #[test]
    fn short_names_are_hidden_in_delimited_and_identity_contexts_only() {
        let f = Filter::new(Privacy::Private, ["Gol", "Uno", "Ka", "Up", "Ana"]);
        assert_eq!(
            f.text(r"C:\Users\Ana\Desktop\OBD2_Gravação_Gol_2026-12-02.json"),
            r"C:\Users\[oculto]\Desktop\OBD2_Gravação_[oculto]_2026-12-02.json"
        );
        assert_eq!(
            f.text("relatorio_up_2026.pdf"),
            "relatorio_[oculto]_2026.pdf"
        );
        assert_eq!(
            f.text("/home/ana/uno-2026.csv"),
            "/home/[oculto]/[oculto]-2026.csv"
        );
        assert_eq!(f.text("ka.json"), "[oculto].json");
        assert_eq!(f.text("Gol"), "[oculto]");
        assert_eq!(f.text("warm_up e engine_up"), "warm_up e engine_up");
        assert_eq!(f.text("Subiu up e canal"), "Subiu up e canal");
    }

    #[test]
    fn summary_comes_from_the_vin() {
        let s = VehicleSummary::from_vin(Some("9BWAB45U8LT012345"), 2026).unwrap();
        assert_eq!(s.manufacturer.as_deref(), Some("Volkswagen (Brasil)"));
        assert_eq!(s.model_year, Some(2020));
        assert_eq!(s.country, "Brazil");
        assert!(VehicleSummary::from_vin(Some("00000000000000000"), 2026).is_none());
        assert!(VehicleSummary::from_vin(None, 2026).is_none());
    }

    #[test]
    fn redacts_ips_ble_ids_user_paths_and_brazilian_plates_without_false_positives() {
        let f = Filter::new(Privacy::Private, Vec::<String>::new());

        // Positive cases: IPv4, BLE MAC/UUID, Windows/escaped/Linux paths, BR plates.
        assert_eq!(f.text("Wi-Fi 192.168.0.10:35000"), "Wi-Fi [oculto]:35000");
        assert_eq!(f.text("host 10.0.0.1 ok"), "host [oculto] ok");
        assert_eq!(
            f.text("ELM327 v1.5 (BLE 00:1D:A5:68:98:8A)"),
            "ELM327 v1.5 (BLE 00:1D:A5:xx:xx:xx)"
        );
        assert_eq!(f.text("BLE 001DA568988B"), "BLE 001DA5xxxxxx");
        assert_eq!(
            f.text("BLE 550E8400-E29B-41D4-A716-446655440000"),
            "BLE [oculto]"
        );
        assert_eq!(
            f.text(r"C:\Users\samue\AppData\file.json"),
            r"C:\Users\[oculto]\AppData\file.json"
        );
        assert_eq!(
            f.text(r"C:\\Users\\samue\\AppData\\file.json"),
            r"C:\\Users\\[oculto]\\AppData\\file.json"
        );
        assert_eq!(
            f.text("/home/samuel/docs/a.json"),
            "/home/[oculto]/docs/a.json"
        );
        assert_eq!(
            f.text("placa ABC-1234 e mercosul ABC1D23"),
            "placa [oculto] e mercosul [oculto]"
        );
        assert_eq!(f.text("arquivo_BRA2E19.json"), "arquivo_[oculto].json");

        // Negative cases: DTCs, PIDs, versions, protocols, public folder stay intact.
        for keep in [
            "P0171",
            "U0100",
            "B1234",
            "C0035",
            "coolant_temp",
            "mfr_208_vss_6a8",
            "stft_b1",
            "ISO-9141",
            "KWP-2000",
            "SAE-1979",
            "ELM327 v1.5",
            "0.9.0-beta",
            "v1.2.3.4",
            "999.1.2.3",
            r"C:\Users\Public\shared.json",
            "https://example.com/home/about",
        ] {
            assert_eq!(f.text(keep), keep, "false positive on {keep}");
        }
    }

    #[test]
    fn short_names_learned_from_profile_and_owner_are_hidden_in_delimited_contexts() {
        let mut v = json!({
            "profile": "Gol",
            "owner": "Ana",
            "file": r"D:\Dados\relatorio_gol_2026.pdf",
            "note": "Ana",
            "prose": "O gol foi bonito e canal aberto",
            "pid": "warm_up"
        });
        let mut f = Filter::new(Privacy::Private, Vec::<String>::new());
        f.learn(&v);
        f.apply(&mut v);
        assert!(v.get("profile").is_none());
        assert!(v.get("owner").is_none());
        assert_eq!(v["file"], r"D:\Dados\relatorio_[oculto]_2026.pdf");
        assert_eq!(v["note"], "[oculto]");
        // Ordinary prose containing the 3-char name without delimiters is preserved.
        assert_eq!(v["prose"], "O gol foi bonito e canal aberto");
        assert_eq!(v["pid"], "warm_up");
    }

    #[test]
    fn private_free_text_and_devices() {
        let mut f = Filter::new(Privacy::Private, ["José"]);
        let mut devices = json!([{"kind":"ble","name":"CarroAzul"},{"kind":"ble","name":"OBDII"},{"kind":"tcp","host":"minharede.local"},{"apiKey":"abc123","senha":"abc123"}]);
        f.learn(&devices);
        f.apply(&mut devices);
        assert_eq!(devices[3], json!({}));
        for secret in [
            "CarroAzul",
            "minharede.local",
            "::ffff:192.168.0.10",
            "fe80::1%eth0",
            "ABC1234",
            "Jose\u{301}",
            "a@example.com",
        ] {
            assert_eq!(f.text(secret), HIDDEN, "{secret}");
        }
        assert_eq!(
            f.text("OBDII MCP2515 ISO 9141 Dec 2026 P0301 U0100"),
            "OBDII MCP2515 ISO 9141 Dec 2026 P0301 U0100"
        );
        assert_eq!(f.text("tcp:2001:db8::1:35000"), "tcp:[oculto]:35000");
        assert_eq!(f.text("host:fe80::1:"), "host:[oculto]:");
        assert_eq!(f.text("fe80::1:35000"), "[oculto]:35000");
        assert_eq!(f.text("https://user:pass@site"), "https://[oculto]@site");
        assert_eq!(f.text("/home/Maria Silva/docs"), "/home/[oculto]/docs");
        assert_eq!(
            f.text(r"Missing C:\Users\John Doe from /etc/app.conf"),
            r"Missing C:\Users\[oculto] from /etc/app.conf"
        );
        assert!(!f.text("BLE 123456ABCDEF.").contains("ABCDEF"));
    }
    #[test]
    fn hides_spaced_user_paths_without_swallowing_prose_and_masks_tcp_ipv6_and_uuids() {
        let f = Filter::new(Privacy::Private, Vec::<String>::new());
        assert_eq!(
            f.text(r"C:\Users\John Doe\file.json"),
            r"C:\Users\[oculto]\file.json"
        );
        assert_eq!(
            f.text(r"C:\Users\samue arquivo salvo"),
            r"C:\Users\[oculto] arquivo salvo"
        );
        assert_eq!(
            f.text(r"C:\Documents and Settings\Maria Silva\x"),
            r"C:\Documents and Settings\[oculto]\x"
        );

        let mut tcp = json!({ "kind": "tcp", "host": "localhost", "port": 35000 });
        f.apply(&mut tcp);
        assert!(tcp.get("host").is_none());
        assert_eq!(tcp["port"], 35000);

        let mut tcp2 = json!({ "kind": "tcp", "host": "obd-casa.local", "port": 35000 });
        f.apply(&mut tcp2);
        assert!(tcp2.get("host").is_none());

        assert_eq!(f.text("connect fe80::1 ok"), "connect [oculto] ok");
        assert_eq!(f.text("addr 2001:db8::1"), "addr [oculto]");
        assert_eq!(
            f.text("hora 12:34:56 e foo::bar"),
            "hora 12:34:56 e foo::bar"
        );

        // Standalone non-GATT UUID is hidden; known GATT UUID is preserved.
        assert_eq!(
            f.text("id 550E8400-E29B-41D4-A716-446655440000"),
            "id [oculto]"
        );
        assert_eq!(
            f.text("svc E7810A71-73AE-499D-8C15-FAA9AEF0C3F2"),
            "svc E7810A71-73AE-499D-8C15-FAA9AEF0C3F2"
        );

        // Mercosul plate vs technical prefix.
        assert_eq!(f.text("placa BRA2E19 ok"), "placa [oculto] ok");
        assert_eq!(f.text("ECU1A23 PID0A01"), "ECU1A23 PID0A01");
    }
}
