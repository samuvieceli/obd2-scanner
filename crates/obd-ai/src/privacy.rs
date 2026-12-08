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

/// Whether a key (or the `key` of an identity entry) names a private fact.
pub fn sensitive_key(key: &str) -> bool {
    let words = key_words(key);
    words.iter().any(|w| SENSITIVE_WORDS.contains(&w.as_str()))
        || (words.iter().any(|w| w == "identification") && words.iter().any(|w| w == "number"))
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
    text.char_indices()
        .filter(|(_, c)| c.is_alphanumeric())
        .map(|(i, c)| (c.to_lowercase().next().unwrap_or(c), i, i + c.len_utf8()))
        .collect()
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
            let text = n.as_ref();
            let delimited_only = folded(text).len() < MIN_NAME_LEN;
            f.add(text, true, delimited_only, MIN_SHORT_NAME_LEN);
        }
        f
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
                for (k, x) in map {
                    // A group under a sensitive key (`vinInfo`) is read
                    // field by field below: its make and year are not secret.
                    if sensitive_key(k) && !x.is_object() {
                        self.learn_all(x);
                    }
                    self.learn(x);
                }
                // {"key": "vin", "value": "9BW..."} (identity lists).
                if let (Some(Value::String(k)), Some(x)) = (map.get("key"), map.get("value"))
                    && sensitive_key(k)
                {
                    self.learn_all(x);
                }
            }
            Value::Array(items) => items.iter().for_each(|x| self.learn(x)),
            _ => {}
        }
    }

    /// Every text under a sensitive key, also inside lists and numbers.
    fn learn_all(&mut self, v: &Value) {
        match v {
            Value::String(s) if folded(s).len() >= 17 => self.add_vin(s),
            Value::String(s) => self.add(s, true, false, MIN_VIN_PART),
            Value::Number(n) => self.add(&n.to_string(), true, false, MIN_VIN_PART),
            Value::Array(items) => items.iter().for_each(|x| self.learn_all(x)),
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
                    self.apply(&mut x);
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
        hide_vin_shapes(&out, self.marker)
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
    let dot_ext = after == Some('.')
        && s[end + 1..].starts_with(|c: char| c.is_ascii_alphanumeric());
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
        assert_eq!(f.text("/home/ana/uno-2026.csv"), "/home/[oculto]/[oculto]-2026.csv");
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
}
