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

/// What replaces a hidden text.
pub const HIDDEN: &str = "[oculto]";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Privacy {
    #[default]
    Private,
    Full,
}

/// Keys dropped in Private mode, compared without case. `serial` and
/// `plant_code` are parts of the VIN (decoded VIN info); the rest is
/// location, kept here so a future GPS track cannot leak by mistake.
const SENSITIVE_KEYS: &[&str] = &[
    "vin",
    "vins",
    "serial",
    "plant_code",
    "plate",
    "placa",
    "profile",
    "profile_name",
    "owner",
    "latitude",
    "longitude",
    "lat",
    "lon",
    "lng",
    "location",
    "gps",
    "route",
    "track",
];

/// Shortest secret searched in the texts: a 2-letter profile name ("Eu")
/// would otherwise blank half of the words.
const MIN_SECRET_LEN: usize = 4;

fn sensitive_key(key: &str) -> bool {
    SENSITIVE_KEYS.iter().any(|k| k.eq_ignore_ascii_case(key))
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

/// The filter for one answer to the AI.
pub struct Filter {
    privacy: Privacy,
    /// Upper-case texts to hide wherever they appear.
    secrets: Vec<String>,
}

impl Filter {
    /// `secrets`: texts known to be private (VINs, the profile name). The
    /// VINs inside the data itself are found by [`Filter::learn`].
    pub fn new<I, S>(privacy: Privacy, secrets: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut f = Self {
            privacy,
            secrets: Vec::new(),
        };
        for s in secrets {
            f.add_secret(s.as_ref());
        }
        f
    }

    pub fn privacy(&self) -> Privacy {
        self.privacy
    }

    fn add_secret(&mut self, s: &str) {
        let s = s.trim().to_ascii_uppercase();
        if s.chars().count() >= MIN_SECRET_LEN && !self.secrets.contains(&s) {
            self.secrets.push(s);
        }
    }

    /// Adds as secrets the texts kept under sensitive keys in `v` (e.g. the
    /// VIN of each control unit), so they are also hidden where they show
    /// up in other texts. Call before [`Filter::apply`].
    pub fn learn(&mut self, v: &Value) {
        match v {
            Value::Object(map) => {
                for (k, x) in map {
                    if sensitive_key(k)
                        && let Value::String(s) = x
                    {
                        self.add_secret(s);
                    }
                    self.learn(x);
                }
                // {"key": "vin", "value": "9BW..."} (identity lists).
                if let (Some(Value::String(k)), Some(Value::String(s))) =
                    (map.get("key"), map.get("value"))
                    && sensitive_id(k)
                {
                    self.add_secret(s);
                }
            }
            Value::Array(items) => items.iter().for_each(|x| self.learn(x)),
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
                let id_pair = matches!(old.get("key"), Some(Value::String(k)) if sensitive_id(k));
                let mut out = Map::new();
                for (k, mut x) in old {
                    if sensitive_key(&k) || (id_pair && k == "value") {
                        continue;
                    }
                    self.apply(&mut x);
                    out.insert(self.text(&k), x);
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
        if self.privacy == Privacy::Full {
            return s.to_owned();
        }
        let mut out = s.to_owned();
        for secret in &self.secrets {
            out = replace_ignoring_case(&out, secret, HIDDEN);
        }
        hide_vin_shapes(&out)
    }
}

/// An identity entry (`{"key": ..., "value": ...}`) whose value is private.
fn sensitive_id(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.contains("vin") || k.contains("serial")
}

/// `text` with every `needle` (ASCII upper case) replaced, ignoring case.
fn replace_ignoring_case(text: &str, needle: &str, with: &str) -> String {
    if needle.is_empty() {
        return text.to_owned();
    }
    let upper = text.to_uppercase();
    // Upper-casing can change byte lengths outside ASCII; then match exactly.
    if upper.len() != text.len() {
        return text.replace(needle, with);
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (i, _) in upper.match_indices(needle) {
        if i < last {
            continue;
        }
        out.push_str(&text[last..i]);
        out.push_str(with);
        last = i + needle.len();
    }
    out.push_str(&text[last..]);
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

fn hide_vin_shapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run_start = None;
    let flush = |out: &mut String, run: &str| {
        if vin_shaped(run) {
            out.push_str(HIDDEN);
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
    fn short_names_are_not_used_as_secrets() {
        let f = Filter::new(Privacy::Private, ["Eu", ""]);
        assert_eq!(f.text("Eu vi a luz"), "Eu vi a luz");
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
