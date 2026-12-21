//! Recording of live data and export to CSV / JSON.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};

use serde::de::{Error as _, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::elm327::VehicleIdentity;
use crate::pid::PidMeta;

mod csv;
mod format;

pub use format::SessionFile;
use format::*;

/// One polling cycle: every PID read in that cycle.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Frame {
    /// Milliseconds since the start of the recording.
    pub t_ms: u64,
    pub values: Values,
    /// Parameters queried in this cycle that did not supply a value.
    #[serde(
        default,
        skip_serializing_if = "<[String]>::is_empty",
        deserialize_with = "deserialize_missing_list"
    )]
    pub missing: Box<[String]>,
    /// Time between the speed request's answer and the end of this cycle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_age_ms: Option<u64>,
    /// Milliseconds from each reply to the end of the frame, in the same
    /// sorted key order as `values`. Empty for recordings without this timing.
    #[serde(
        default,
        skip_serializing_if = "<[u64]>::is_empty",
        deserialize_with = "deserialize_sample_ages"
    )]
    pub sample_ages_ms: Box<[u64]>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub precise: bool,
    /// CAN sender IDs, stored only for readings with known provenance.
    #[serde(default, skip_serializing_if = "Values::is_empty")]
    pub sources: Values,
}

impl Frame {
    /// Time of the individual reply. Older or incomplete age vectors cannot
    /// be aligned reliably, so only the independently timed speed is used.
    pub fn sample_time_s(&self, index: usize, key: &str) -> f64 {
        let age = if self.values.len() == self.sample_ages_ms.len() {
            self.sample_ages_ms.get(index).copied().unwrap_or_default()
        } else if key == "speed" {
            self.speed_age_ms.unwrap_or_default()
        } else {
            0
        };
        (self.t_ms as f64 - age as f64) / 1000.
    }
    /// Readings counted against [`MAX_SESSION_VALUES`] when a file is opened.
    pub fn sample_count(&self) -> usize {
        self.values.len() + self.missing.len() + self.sources.len()
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn deserialize_missing_list<'de, D: Deserializer<'de>>(d: D) -> Result<Box<[String]>, D::Error> {
    format::deserialize_bounded_seq(d, MAX_SESSION_KEYS, "too many missing keys in one frame")
        .map(Vec::into_boxed_slice)
}

fn deserialize_sample_ages<'de, D: Deserializer<'de>>(d: D) -> Result<Box<[u64]>, D::Error> {
    struct Ages;
    impl<'de> Visitor<'de> for Ages {
        type Value = Box<[u64]>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("one reply age per reading in the frame")
        }
        fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
            let mut ages = Vec::new();
            while let Some(age) = seq.next_element::<u64>()? {
                if ages.len() == MAX_FRAME_VALUES {
                    return Err(S::Error::custom("too many reply ages in one frame"));
                }
                ages.push(age);
            }
            Ok(ages.into_boxed_slice())
        }
    }
    d.deserialize_seq(Ages)
}

/// The values of one frame, kept small because a long recording holds
/// hundreds of thousands of frames in memory. Frames almost always carry
/// the same parameters, so the sorted list of names (`["rpm", "speed"]`) is
/// shared by all of them and each frame keeps only its numbers: about 7
/// times less memory than a map per frame.
/// In files it is still a JSON object: `{"rpm": 812.5, "speed": 0}`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Values {
    keys: Arc<[Arc<str>]>,
    vals: Box<[f64]>,
}

/// Most distinct name lists kept for sharing; past it new lists are simply
/// not shared (only memory, never correctness, depends on this).
const MAX_SHARED_KEY_SETS: usize = 4096;

/// Most distinct parameter names kept for reuse. Names past this cap still
/// belong to their frames and are released when those frames are dropped.
const MAX_NAMES: usize = 20_000;
const MAX_FRAME_VALUES: usize = 512;
/// Format version written to recording files and the newest one this program reads.
///
/// - 1: every frame lists the source ECU of each reading.
/// - 2: a frame lists the source of a reading only when it changes; object frames.
/// - 3: schema-table + delta-time compact frames (`schemas`, optional `missing_keys`,
///   and `[dt_ms, schema_id, vals, missing_idx, speed_age_ms, ages_ms, precise, ecu_changes]`).
pub const FORMAT_VERSION: u32 = 3;

/// In a version-2 file, the source of a reading became unknown.
const UNKNOWN_SOURCE: f64 = -1.0;
/// Most frames and readings a recording file may hold when opened. Recording
/// stops adding at the same limits, so what was saved can always be reopened.
pub const MAX_SESSION_FRAMES: usize = 1_500_000;
pub const MAX_SESSION_VALUES: usize = 10_000_000;
const MAX_SESSION_KEYS: usize = 2048;

/// Longest parameter name accepted from a file (the longest real one is
/// about 30 characters).
pub const MAX_NAME_LEN: usize = 64;

/// Whether `name` looks like a parameter name (`rpm`, `mfr_208_vss_6a8`):
/// ASCII letters, digits and `_`, at most [`MAX_NAME_LEN`] long. Anything
/// else in a file (spaces, quotes, `=` that a spreadsheet would run as a
/// formula) is not a parameter and is skipped when the file is opened.
pub fn is_param_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The one shared copy of a parameter name. Names come from the PID
/// catalog and from opened files.
fn intern(name: &str) -> Arc<str> {
    static NAMES: OnceLock<Mutex<HashSet<Arc<str>>>> = OnceLock::new();
    let mut names = NAMES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(n) = names.get(name) {
        return n.clone();
    }
    let n: Arc<str> = Arc::from(name);
    if names.len() < MAX_NAMES {
        names.insert(n.clone());
    }
    n
}

/// The shared copy of a sorted list of names.
fn shared_keys(keys: Vec<Arc<str>>) -> Arc<[Arc<str>]> {
    type KeySet = Arc<[Arc<str>]>;
    static SETS: OnceLock<Mutex<HashSet<KeySet>>> = OnceLock::new();
    let mut sets = SETS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(k) = sets.get(keys.as_slice()) {
        return k.clone();
    }
    let k: Arc<[Arc<str>]> = keys.into();
    if sets.len() < MAX_SHARED_KEY_SETS {
        sets.insert(k.clone());
    }
    k
}

impl Values {
    pub fn get(&self, key: &str) -> Option<&f64> {
        self.keys
            .binary_search_by(|candidate| candidate.as_ref().cmp(key))
            .ok()
            .map(|i| &self.vals[i])
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> + '_ {
        self.keys.iter().map(AsRef::as_ref)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &f64)> {
        self.keys().zip(self.vals.iter())
    }

    pub fn len(&self) -> usize {
        self.vals.len()
    }

    pub fn is_empty(&self) -> bool {
        self.vals.is_empty()
    }

    /// Builds `Values` from keys that are already strictly sorted, unique,
    /// and interned, avoiding repeated `NAMES` mutex locks and map allocations.
    pub(super) fn from_sorted_interned(keys: Vec<Arc<str>>, vals: Vec<f64>) -> Self {
        debug_assert_eq!(keys.len(), vals.len());
        debug_assert!(keys.windows(2).all(|w| w[0] < w[1]));
        debug_assert!(vals.iter().all(|v| v.is_finite()));
        if keys.is_empty() {
            return Self::default();
        }
        Self {
            keys: shared_keys(keys),
            vals: vals.into_boxed_slice(),
        }
    }
}

impl<'a> IntoIterator for &'a Values {
    type Item = (&'a str, &'a f64);
    type IntoIter = std::iter::Zip<
        std::iter::Map<std::slice::Iter<'a, Arc<str>>, fn(&Arc<str>) -> &str>,
        std::slice::Iter<'a, f64>,
    >;
    fn into_iter(self) -> Self::IntoIter {
        self.keys
            .iter()
            .map(AsRef::as_ref as fn(&Arc<str>) -> &str)
            .zip(self.vals.iter())
    }
}

impl std::ops::Index<&str> for Values {
    type Output = f64;
    fn index(&self, key: &str) -> &f64 {
        self.get(key)
            .unwrap_or_else(|| panic!("no value for {key}"))
    }
}

impl<K: AsRef<str>> FromIterator<(K, f64)> for Values {
    fn from_iter<I: IntoIterator<Item = (K, f64)>>(iter: I) -> Self {
        // Sorted by name, one entry per name (the last one wins, as in a map).
        // A value that is not a number (NaN, infinite) is not a reading: JSON
        // could not even write it back.
        let map: BTreeMap<Arc<str>, f64> = iter
            .into_iter()
            .filter(|(_, v)| v.is_finite())
            .map(|(k, v)| (intern(k.as_ref()), v))
            .collect();
        if map.is_empty() {
            return Values::default();
        }
        let (keys, vals): (Vec<_>, Vec<_>) = map.into_iter().unzip();
        Values {
            keys: shared_keys(keys),
            vals: vals.into(),
        }
    }
}

impl<K: AsRef<str>, const N: usize> From<[(K, f64); N]> for Values {
    fn from(items: [(K, f64); N]) -> Self {
        items.into_iter().collect()
    }
}

impl Serialize for Values {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(self.iter())
    }
}

impl<'de> Deserialize<'de> for Values {
    /// Reads `{"rpm": 812.5, ...}`, skipping what is not a reading: a name
    /// that is not a parameter name ([`is_param_name`]) and an empty value
    /// (`null`, which is how JSON writes a number that is not finite).
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct FrameValues;
        impl<'de> Visitor<'de> for FrameValues {
            type Value = Values;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a bounded object of parameter readings")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Values, M::Error> {
                let mut entries = BTreeMap::new();
                let mut count = 0;
                while let Some((name, value)) = map.next_entry::<String, Option<f64>>()? {
                    count += 1;
                    if count > MAX_FRAME_VALUES {
                        return Err(M::Error::custom("too many parameters in one frame"));
                    }
                    if is_param_name(&name) {
                        entries.insert(name, value);
                    }
                }
                Ok(entries
                    .into_iter()
                    .filter_map(|(name, value)| value.map(|v| (name, v)))
                    .collect())
            }
        }
        d.deserialize_map(FrameValues)
    }
}

/// Fuel settings at the start of a recording, without vehicle or profile identity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FuelSnapshot {
    pub fuel: String,
    pub fuel_region: String,
    pub displacement_l: Option<f64>,
    pub volumetric_eff: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turbo: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_map: Option<bool>,
    pub maf_factor: f64,
    pub maf_calibrated: bool,
    pub map_calibrated: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(try_from = "SessionRaw")]
pub struct Session {
    /// Format version of the JSON file.
    pub format_version: u32,
    pub app_version: String,
    /// Start time, milliseconds since 1970-01-01 UTC.
    pub started_at_unix_ms: u64,
    pub adapter: String,
    pub protocol: String,
    pub vehicle: VehicleIdentity,
    pub pids: Vec<PidMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuel_snapshot: Option<FuelSnapshot>,
    pub frames: Vec<Frame>,
    /// Moments the driver marked during the recording (milliseconds since
    /// the start), e.g. "the engine stumbled here". Missing in older files.
    #[serde(default)]
    pub marks: Vec<u64>,
    /// Diagnostic reads saved with the recording: one at the start (vehicle,
    /// trouble codes, freeze frame, readiness, Mode 06) and one at the end
    /// (codes and readiness again). Missing in older files.
    #[serde(default)]
    pub diagnostics: Vec<Snapshot>,
    /// What happened at some marks, found by the program itself (a new
    /// trouble code, the check-engine light...). Missing in older files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<Event>,
}

/// Something the program noticed during a recording.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Event {
    /// Milliseconds since the start of the recording.
    pub t_ms: u64,
    /// `dtc_stored`, `dtc_pending`, `mil` (check-engine light turned on),
    /// `alert` (a value left the limits set by the user) or `manual` (the
    /// user asked to keep the last minutes).
    pub kind: String,
    /// The trouble code (`P0301`) or the parameter (`coolant_temp`); empty
    /// when there is none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub performance: Option<PerformanceEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PerformanceEvent {
    Selected,
    Armed,
    Started,
    Discarded {
        reason: PerformanceAbort,
    },
    Finished {
        time_ms: u64,
        distance_dm: u64,
        rate_deci_hz: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PerformanceAbort {
    Gap,
    Reversed,
    Stalled,
    Timeout,
    Released,
    Cancelled,
    Changed,
    Left,
    Connection,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticMoment {
    Start,
    End,
}

/// Adapter / bus link quality statistics collected during a recording.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LinkStats {
    pub rate_hz: f64,
    pub ok_cycles: u64,
    pub retries: u64,
    pub timeouts: u64,
    pub recoveries: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ecu_p50_ms: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ecu_p95_ms: BTreeMap<String, f64>,
}

/// Diagnostic reads taken at one moment of a recording. Each part is kept
/// exactly as the program showed it (the shapes are in `src/api.ts`), so the
/// report can show it again later, even with the car far away. A part that
/// could not be read is left out.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    /// Milliseconds since the start of the recording (set by the recorder).
    #[serde(default)]
    pub t_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moment: Option<DiagnosticMoment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vehicle: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dtcs: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freeze: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readiness: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode06: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_stats: Option<LinkStats>,
}

/// CSV flavour. Excel in Brazil expects `;` as separator and `,` as decimal mark.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CsvStyle {
    /// `,` separator, `.` decimal (international, Python, LibreOffice en-US...).
    Standard,
    /// `;` separator, `,` decimal (Excel pt-BR).
    ExcelBr,
}

impl Session {
    /// Recorded from the virtual car (Connection → Demo), not a real one.
    /// The adapter text reads "<version> (Demo)" or "<version> (Demo (clone))".
    pub fn is_demo(&self) -> bool {
        self.adapter.contains("(Demo")
    }

    pub fn duration_s(&self) -> f64 {
        self.frames
            .last()
            .map(|f| f.t_ms as f64 / 1000.0)
            .unwrap_or(0.0)
    }

    pub fn reading_keys(&self) -> Vec<&str> {
        // Frames share their list of names, so each distinct list is looked
        // at once (a long recording has hundreds of thousands of frames and
        // usually a handful of lists).
        let mut seen = HashSet::new();
        let mut unique = HashSet::new();
        let mut present = Vec::new();
        for f in &self.frames {
            if !seen.insert(f.values.keys.as_ptr()) {
                continue;
            }
            for k in f.values.keys() {
                if unique.insert(k) {
                    present.push(k);
                }
            }
        }
        present
    }

    /// Returns a sub-recording covering `[start_ms, end_ms]` (inclusive).
    ///
    /// When `preserve_clock` is `false`, `frames`, `marks`, `events`, and
    /// `diagnostics` timestamps are rebased by `- start_ms` (clamping any
    /// pre-`start_ms` baseline diagnostic snapshot to `0`) and
    /// `started_at_unix_ms` is advanced by `start_ms`.
    pub fn slice(&self, start_ms: u64, end_ms: u64, preserve_clock: bool) -> Session {
        let rebase = |t_ms: u64| {
            if preserve_clock {
                t_ms
            } else {
                t_ms.saturating_sub(start_ms)
            }
        };
        let frames = self
            .frames
            .iter()
            .filter(|f| f.t_ms >= start_ms && f.t_ms <= end_ms)
            .cloned()
            .map(|mut f| {
                f.t_ms = rebase(f.t_ms);
                f
            })
            .collect();
        let marks = self
            .marks
            .iter()
            .copied()
            .filter(|&m| m >= start_ms && m <= end_ms)
            .map(rebase)
            .collect();
        let events = self
            .events
            .iter()
            .filter(|e| e.t_ms >= start_ms && e.t_ms <= end_ms)
            .cloned()
            .map(|mut e| {
                e.t_ms = rebase(e.t_ms);
                e
            })
            .collect();
        let baseline = self
            .diagnostics
            .iter()
            .enumerate()
            .filter(|(_, d)| d.t_ms < start_ms)
            .max_by_key(|(idx, d)| (d.t_ms, *idx))
            .map(|(_, d)| d);
        let diagnostics = baseline
            .into_iter()
            .chain(
                self.diagnostics
                    .iter()
                    .filter(|d| d.t_ms >= start_ms && d.t_ms <= end_ms),
            )
            .cloned()
            .map(|mut d| {
                d.t_ms = rebase(d.t_ms);
                d
            })
            .collect();
        Session {
            format_version: FORMAT_VERSION,
            app_version: self.app_version.clone(),
            started_at_unix_ms: if preserve_clock {
                self.started_at_unix_ms
            } else {
                self.started_at_unix_ms.saturating_add(start_ms)
            },
            adapter: self.adapter.clone(),
            protocol: self.protocol.clone(),
            vehicle: self.vehicle.clone(),
            pids: self.pids.clone(),
            fuel_snapshot: self.fuel_snapshot.clone(),
            frames,
            marks,
            diagnostics,
            events,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pid::find_by_key;

    #[test]
    fn frames_have_a_structural_limit_independent_of_file_size() {
        let many_values: BTreeMap<_, _> = (0..=MAX_FRAME_VALUES)
            .map(|i| (format!("value{i}"), i))
            .collect();
        let frame = serde_json::json!({ "t_ms": 0, "values": many_values });
        assert!(serde_json::from_value::<Frame>(frame).is_err());
    }

    #[test]
    fn demo_sessions_are_recognised_by_the_adapter_text() {
        // Same text as `session_template` builds: "<version> (<transport>)".
        for (adapter, demo) in [
            ("ELM327 v1.5 (Demo)", true),
            ("ELM327 v1.5 (Demo (clone))", true),
            ("ELM327 v2.1 (COM3 @ 38400)", false),
            ("OBDII Demo Device (BLE)", false),
            ("", false),
        ] {
            let s = Session {
                adapter: adapter.into(),
                ..Default::default()
            };
            assert_eq!(s.is_demo(), demo, "{adapter}");
        }
    }

    fn sample() -> Session {
        let mut s = Session {
            format_version: 1,
            pids: vec![
                find_by_key("rpm").unwrap().meta(),
                find_by_key("speed").unwrap().meta(),
            ],
            ..Default::default()
        };
        s.frames.push(Frame {
            t_ms: 0,
            values: [("rpm", 812.5), ("speed", 0.0)].into(),
            ..Frame::default()
        });
        s.frames.push(Frame {
            t_ms: 1250,
            values: [("rpm", 1500.0)].into(),
            missing: ["speed".into()].into(),
            ..Frame::default()
        });
        s
    }

    #[test]
    fn csv_standard() {
        let csv = sample().to_csv(CsvStyle::Standard);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "time_s,rpm (rpm),speed (km/h)");
        assert_eq!(lines[1], "0,812.5,0");
        assert_eq!(lines[2], "1.25,1500,");
    }

    #[test]
    fn csv_excel_br() {
        let csv = sample().to_csv(CsvStyle::ExcelBr);
        assert!(csv.contains("1,25;1500;"));
        assert!(csv.contains("0;812,5;0"));
    }

    fn with_sources(t_ms: u64, values: &[(&str, f64)], sources: &[(&str, f64)]) -> Frame {
        Frame {
            t_ms,
            values: values.iter().copied().collect(),
            sources: sources.iter().copied().collect(),
            ..Frame::default()
        }
    }

    #[test]
    fn reply_ages_round_trip_in_sorted_value_order_and_are_optional_in_older_frames() {
        let current = Frame {
            t_ms: 160,
            values: [("speed", 12.0), ("rpm", 850.0)].into(),
            speed_age_ms: Some(0),
            sample_ages_ms: [25, 0].into(),
            ..Frame::default()
        };
        let older = with_sources(200, &[("rpm", 860.0)], &[]);
        let session = Session {
            frames: vec![current, older],
            ..Default::default()
        };
        let json = session.try_to_json().unwrap();
        assert_eq!(Session::from_json(&json).unwrap().frames, session.frames);
        let mut file: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(file["frames"][1].as_array().unwrap().get(5).is_none());
        file["frames"][0][5] = serde_json::json!([25]);
        assert!(Session::from_json(&file.to_string()).is_err());
    }

    #[test]
    fn files_write_each_source_only_when_it_changes() {
        let (ecm, tcm) = (f64::from(0x18DA_F110_u32), f64::from(0x18DA_F118_u32));
        let s = Session {
            frames: vec![
                with_sources(
                    0,
                    &[("rpm", 800.0), ("speed", 0.0)],
                    &[("rpm", ecm), ("speed", ecm)],
                ),
                with_sources(
                    100,
                    &[("rpm", 810.0), ("speed", 1.0)],
                    &[("rpm", ecm), ("speed", ecm)],
                ),
                // Speed now comes from another ECU, then from an unknown one.
                with_sources(
                    200,
                    &[("rpm", 820.0), ("speed", 2.0)],
                    &[("rpm", ecm), ("speed", tcm)],
                ),
                with_sources(300, &[("rpm", 830.0), ("speed", 3.0)], &[("rpm", ecm)]),
                // A parameter left out for a while keeps its source.
                with_sources(400, &[("speed", 4.0)], &[]),
                with_sources(
                    500,
                    &[("rpm", 840.0), ("speed", 5.0)],
                    &[("rpm", ecm), ("speed", ecm)],
                ),
            ],
            ..Default::default()
        };
        let json = s.try_to_json().unwrap();
        let file: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(file["format_version"], FORMAT_VERSION);
        assert_eq!(
            file["schemas"],
            serde_json::json!([["rpm", "speed"], ["speed"]])
        );
        // Column indices in schema 0 (`["rpm", "speed"]`): rpm = 0, speed = 1.
        let written: Vec<_> = file["frames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_array().unwrap().get(7).cloned())
            .collect();
        assert_eq!(written[0], Some(serde_json::json!([[0, ecm], [1, ecm]])));
        assert_eq!(written[1], None);
        assert_eq!(written[2], Some(serde_json::json!([[1, tcm]])));
        assert_eq!(written[3], Some(serde_json::json!([[1, UNKNOWN_SOURCE]])));
        assert_eq!(written[4], None);
        assert_eq!(written[5], Some(serde_json::json!([[1, ecm]])));
        // Read back, every frame has its sources again, exactly as recorded.
        assert_eq!(Session::from_json(&json).unwrap().frames, s.frames);
    }

    #[test]
    fn version_2_files_expand_delta_sources_and_roundtrip_to_v3_losslessly() {
        let ecm = 2016.0_f64;
        let tcm = 2017.0_f64;
        let v2_json = serde_json::json!({
            "format_version": 2,
            "app_version": "1.2.3",
            "started_at_unix_ms": 1_700_000_000_000u64,
            "adapter": "ELM327 v1.5",
            "protocol": "ISO 15765-4",
            "vehicle": { "vin": "9BWZZZ377VT004251" },
            "pids": [],
            "frames": [
                {
                    "t_ms": 0,
                    "values": {"rpm": 812.5, "speed": 0.0},
                    "speed_age_ms": 4,
                    "sample_ages_ms": [12, 4],
                    "precise": true,
                    "sources": {"rpm": ecm, "speed": ecm}
                },
                {
                    "t_ms": 150,
                    "values": {"rpm": 950.25, "speed": 14.5},
                    "sample_ages_ms": [10, 2],
                    "precise": true
                },
                {
                    "t_ms": 325,
                    "values": {"rpm": 1200.75},
                    "missing": ["speed", "maf"],
                    "sources": {"rpm": tcm}
                }
            ],
            "marks": [150],
            "diagnostics": [{
                "t_ms": 50,
                "moment": "start",
                "link_stats": {
                    "rate_hz": 12.5,
                    "ok_cycles": 100,
                    "retries": 2,
                    "timeouts": 1,
                    "recoveries": 1,
                    "ecu_p50_ms": {"7E8": 18.5},
                    "ecu_p95_ms": {"7E8": 42.0}
                }
            }],
            "events": [{
                "t_ms": 300,
                "kind": "manual",
                "code": ""
            }]
        })
        .to_string();

        let from_v2 = Session::from_json(&v2_json).unwrap();
        assert_eq!(from_v2.format_version, 2);
        assert_eq!(from_v2.frames.len(), 3);
        assert_eq!(from_v2.frames[1].sources.get("rpm"), Some(&ecm));
        assert_eq!(from_v2.frames[1].sources.get("speed"), Some(&ecm));
        assert_eq!(from_v2.frames[2].sources.get("rpm"), Some(&tcm));

        let v3_json = from_v2.try_to_json().unwrap();
        let v3_raw: serde_json::Value = serde_json::from_str(&v3_json).unwrap();
        assert_eq!(v3_raw["format_version"], FORMAT_VERSION);

        let from_v3 = Session::from_json(&v3_json).unwrap();
        assert_eq!(from_v3.format_version, FORMAT_VERSION);
        assert_eq!(from_v3.frames, from_v2.frames);
        assert_eq!(from_v3.marks, from_v2.marks);
        assert_eq!(from_v3.diagnostics, from_v2.diagnostics);
        assert_eq!(from_v3.events, from_v2.events);
        assert_eq!(from_v3.started_at_unix_ms, from_v2.started_at_unix_ms);
    }

    #[test]
    fn version_1_files_keep_unknown_sources_unknown() {
        let old = r#"{"format_version":1,"app_version":"","started_at_unix_ms":0,"adapter":"","protocol":"","vehicle":{},"pids":[],"frames":[
            {"t_ms":0,"values":{"rpm":800},"sources":{"rpm":2015}},
            {"t_ms":100,"values":{"rpm":810}},
            {"t_ms":200,"values":{"rpm":820},"sources":{"rpm":-1}}]}"#;
        let s = Session::from_json(old).unwrap();
        assert_eq!(s.frames[0].sources.get("rpm"), Some(&2015.0));
        assert!(s.frames[1].sources.is_empty());
        assert!(s.frames[2].sources.is_empty());
    }

    #[test]
    fn a_car_with_one_ecu_writes_its_source_once() {
        let ecm = f64::from(0x18DA_F111_u32);
        let s = Session {
            frames: (0..1000)
                .map(|i| {
                    with_sources(
                        i * 100,
                        &[("rpm", 800.0 + i as f64), ("engine_load", 20.0)],
                        &[("rpm", ecm), ("engine_load", ecm)],
                    )
                })
                .collect(),
            ..Default::default()
        };
        let json = s.try_to_json().unwrap();
        let file: serde_json::Value = serde_json::from_str(&json).unwrap();
        let frames_with_ecu_changes = file["frames"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f.as_array().unwrap().len() >= 8)
            .count();
        assert_eq!(frames_with_ecu_changes, 1);
        assert!(json.len() * 2 < serde_json::to_string(&s).unwrap().len() + json.len());
        assert_eq!(Session::from_json(&json).unwrap().frames, s.frames);
    }

    #[test]
    fn slice_preserves_sources_at_boundary_diagnostics_and_clocks() {
        let (ecm, tcm) = (2016.0_f64, 2017.0_f64);
        let original = Session {
            format_version: FORMAT_VERSION,
            app_version: "2.0.0".into(),
            started_at_unix_ms: 10_000,
            adapter: "ELM327".into(),
            protocol: "CAN".into(),
            pids: vec![
                find_by_key("rpm").unwrap().meta(),
                find_by_key("speed").unwrap().meta(),
            ],
            fuel_snapshot: Some(FuelSnapshot {
                fuel: "gasoline".into(),
                fuel_region: "br".into(),
                displacement_l: Some(1.6),
                volumetric_eff: Some(0.85),
                turbo: None,
                allow_map: Some(true),
                maf_factor: 1.0,
                maf_calibrated: false,
                map_calibrated: false,
            }),
            frames: vec![
                with_sources(
                    0,
                    &[("rpm", 800.0), ("speed", 0.0)],
                    &[("rpm", ecm), ("speed", tcm)],
                ),
                with_sources(
                    500,
                    &[("rpm", 900.0), ("speed", 10.0)],
                    &[("rpm", ecm), ("speed", tcm)],
                ),
                with_sources(
                    1000,
                    &[("rpm", 1000.0), ("speed", 20.0)],
                    &[("rpm", ecm), ("speed", tcm)],
                ),
                with_sources(
                    1500,
                    &[("rpm", 1100.0), ("speed", 30.0)],
                    &[("rpm", ecm), ("speed", tcm)],
                ),
                with_sources(
                    2000,
                    &[("rpm", 1200.0), ("speed", 40.0)],
                    &[("rpm", ecm), ("speed", tcm)],
                ),
            ],
            marks: vec![250, 1000, 1500, 2200],
            diagnostics: vec![
                Snapshot {
                    t_ms: 100,
                    dtcs: Some(serde_json::json!({"stored": ["P0100"]})),
                    ..Default::default()
                },
                Snapshot {
                    t_ms: 400,
                    dtcs: Some(serde_json::json!({"stored": ["P0171"]})),
                    ..Default::default()
                },
                Snapshot {
                    t_ms: 1200,
                    dtcs: Some(serde_json::json!({"stored": ["P0171", "P0300"]})),
                    ..Default::default()
                },
                Snapshot {
                    t_ms: 1900,
                    dtcs: Some(serde_json::json!({"stored": []})),
                    ..Default::default()
                },
            ],
            events: vec![
                Event {
                    t_ms: 300,
                    kind: "alert".into(),
                    code: "rpm".into(),
                    performance: None,
                },
                Event {
                    t_ms: 1100,
                    kind: "dtc_stored".into(),
                    code: "P0300".into(),
                    performance: None,
                },
            ],
            ..Default::default()
        };

        // Roundtrip through delta-encoded v3 JSON first so frames 1..=4 had no ecu_changes on disk.
        let reloaded = Session::from_json(&original.try_to_json().unwrap()).unwrap();

        let rebased = reloaded.slice(500, 1500, false);
        assert_eq!(rebased.started_at_unix_ms, 10_500);
        assert_eq!(rebased.format_version, FORMAT_VERSION);
        assert_eq!(rebased.adapter, "ELM327");
        assert_eq!(rebased.protocol, "CAN");
        assert_eq!(rebased.pids.len(), 2);
        assert_eq!(rebased.fuel_snapshot, original.fuel_snapshot);
        assert_eq!(rebased.frames.len(), 3);
        assert_eq!(
            rebased.frames.iter().map(|f| f.t_ms).collect::<Vec<_>>(),
            vec![0, 500, 1000]
        );
        // First frame of slice retains exact sources despite delta encoding before 500 ms.
        assert_eq!(rebased.frames[0].sources.get("rpm"), Some(&ecm));
        assert_eq!(rebased.frames[0].sources.get("speed"), Some(&tcm));
        // Re-serializing the slice to v3 and reading back still retains sources on frame 0.
        let rebased_rt = Session::from_json(&rebased.try_to_json().unwrap()).unwrap();
        assert_eq!(rebased_rt.frames, rebased.frames);

        assert_eq!(rebased.marks, vec![500, 1000]);
        assert_eq!(rebased.events.len(), 1);
        assert_eq!(rebased.events[0].t_ms, 600);
        // Diagnostics: latest before 500ms (400ms -> clamped to 0) + in-slice (1200ms -> 700ms).
        assert_eq!(rebased.diagnostics.len(), 2);
        assert_eq!(rebased.diagnostics[0].t_ms, 0);
        assert_eq!(
            rebased.diagnostics[0].dtcs,
            Some(serde_json::json!({"stored": ["P0171"]}))
        );
        assert_eq!(rebased.diagnostics[1].t_ms, 700);

        let preserved = reloaded.slice(500, 1500, true);
        assert_eq!(preserved.started_at_unix_ms, 10_000);
        assert_eq!(
            preserved.frames.iter().map(|f| f.t_ms).collect::<Vec<_>>(),
            vec![500, 1000, 1500]
        );
        assert_eq!(preserved.marks, vec![1000, 1500]);
        assert_eq!(preserved.events[0].t_ms, 1100);
        assert_eq!(preserved.diagnostics[0].t_ms, 400);
        assert_eq!(preserved.diagnostics[1].t_ms, 1200);
    }

    #[test]
    fn json_roundtrip() {
        let mut s = sample();
        s.fuel_snapshot = Some(FuelSnapshot {
            fuel: "auto".into(),
            fuel_region: "br".into(),
            displacement_l: Some(1.6),
            volumetric_eff: Some(0.85),
            turbo: None,
            allow_map: None,
            maf_factor: 1.0,
            maf_calibrated: false,
            map_calibrated: true,
        });
        s.marks.push(900);
        s.diagnostics.push(Snapshot {
            t_ms: 10,
            moment: Some(DiagnosticMoment::Start),
            dtcs: Some(serde_json::json!({"stored": [{"code": "P0171"}]})),
            ..Default::default()
        });
        let back = Session::from_json(&s.try_to_json().unwrap()).unwrap();
        assert_eq!(back.frames, s.frames);
        assert_eq!(back.fuel_snapshot, s.fuel_snapshot);
        assert_eq!(back.marks, vec![900]);
        assert_eq!(back.diagnostics, s.diagnostics);
        // Files from older versions have no marks.
        let old = r#"{"format_version":1,"app_version":"","started_at_unix_ms":0,"adapter":"","protocol":"","vehicle":{},"pids":[],"frames":[]}"#;
        let old = Session::from_json(old).unwrap();
        assert!(old.marks.is_empty() && old.diagnostics.is_empty());
        assert!(old.fuel_snapshot.is_none());
    }

    #[test]
    fn opened_files_keep_only_real_readings() {
        // `null` (how JSON writes NaN), made-up names and formulas a
        // spreadsheet would run are not readings.
        let json =
            r#"{"t_ms":1,"values":{"rpm":800,"maf":null,"=cmd|' /C calc'!A0":1,"bad name":2}}"#;
        let f: Frame = serde_json::from_str(json).unwrap();
        assert_eq!(f.values.iter().collect::<Vec<_>>(), vec![("rpm", &800.0)]);
        // Values that are not numbers never enter a frame, so a saved file
        // can always be opened again.
        let v: Values = [("rpm", f64::NAN), ("speed", f64::INFINITY), ("maf", 3.5)].into();
        assert_eq!(v.iter().collect::<Vec<_>>(), vec![("maf", &3.5)]);
        let mut s = sample();
        s.frames.push(Frame {
            t_ms: 2000,
            values: v,
            ..Frame::default()
        });
        assert_eq!(
            Session::from_json(&s.try_to_json().unwrap())
                .unwrap()
                .frames,
            s.frames
        );
        // Every parameter the program reads survives a save and reopen.
        assert!(crate::pid::catalog().iter().all(|p| is_param_name(&p.key)));
        assert!(is_param_name("mfr_208_vss_6a8"));
        assert!(!is_param_name(&"a".repeat(MAX_NAME_LEN + 1)));
        assert!(!is_param_name(""));
    }

    #[test]
    fn csv_marks_after_the_last_frame_go_on_the_last_row() {
        let mut s = sample();
        s.marks.extend([0, 5000, 9000]);
        let csv = s.to_csv(CsvStyle::ExcelBr);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[1], "0;812,5;0;1");
        assert_eq!(lines[2], "1,25;1500;;2");
    }

    #[test]
    fn csv_marks_column() {
        let mut s = sample();
        s.marks.push(900);
        let csv = s.to_csv(CsvStyle::Standard);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "time_s,rpm (rpm),speed (km/h),mark");
        assert_eq!(lines[1], "0,812.5,0,");
        assert_eq!(lines[2], "1.25,1500,,1");
    }

    #[test]
    fn values_keep_the_json_object_format() {
        let f = Frame {
            t_ms: 5,
            values: [("speed", 3.0), ("rpm", 800.0)].into(),
            ..Frame::default()
        };
        let json = serde_json::to_string(&f).unwrap();
        // Sorted by name, as a map always was.
        assert_eq!(json, r#"{"t_ms":5,"values":{"rpm":800.0,"speed":3.0}}"#);
        let back: Frame = serde_json::from_str(&json).unwrap();
        assert_eq!(back, f);
        assert_eq!(back.values["rpm"], 800.0);
        assert_eq!(back.values.get("maf"), None);
        // A repeated name keeps the last value, like a map.
        let v: Values = [("rpm", 1.0), ("rpm", 2.0)].into();
        assert_eq!((v.len(), v["rpm"]), (1, 2.0));
    }

    #[test]
    fn frames_with_the_same_parameters_share_one_list_of_names() {
        let a: Values = [("rpm", 1.0), ("speed", 2.0)].into();
        let b: Values = [("speed", 5.0), ("rpm", 4.0)].into();
        assert!(Arc::ptr_eq(&a.keys, &b.keys));
        assert_eq!(
            b.iter().collect::<Vec<_>>(),
            vec![("rpm", &4.0), ("speed", &5.0)]
        );
    }

    #[test]
    fn csv_header_escapes_separator_quotes_and_newlines() {
        let mut s = Session {
            format_version: FORMAT_VERSION,
            pids: vec![
                PidMeta {
                    pid: 0,
                    key: "custom_a".into(),
                    unit: "g/s, \"est\"".into(),
                    min: 0.0,
                    max: 100.0,
                    category: crate::pid::PidCategory::Vehicle,
                },
                PidMeta {
                    pid: 0,
                    key: "custom_b".into(),
                    unit: "a;b\nc".into(),
                    min: 0.0,
                    max: 100.0,
                    category: crate::pid::PidCategory::Vehicle,
                },
                PidMeta {
                    pid: 0,
                    key: "plain".into(),
                    unit: "rpm".into(),
                    min: 0.0,
                    max: 8000.0,
                    category: crate::pid::PidCategory::Engine,
                },
            ],
            frames: vec![Frame {
                t_ms: 0,
                values: [("custom_a", 1.5), ("custom_b", 2.5), ("plain", 800.0)].into(),
                ..Frame::default()
            }],
            ..Default::default()
        };
        let std_csv = s.to_csv(CsvStyle::Standard);
        assert!(
            std_csv.starts_with(
                "time_s,\"custom_a (g/s, \"\"est\"\")\",\"custom_b (a;b\nc)\",plain (rpm)\r\n"
            ),
            "{std_csv:?}"
        );
        let br_csv = s.to_csv(CsvStyle::ExcelBr);
        assert!(
            br_csv.starts_with(
                "time_s;\"custom_a (g/s, \"\"est\"\")\";\"custom_b (a;b\nc)\";plain (rpm)\r\n"
            ),
            "{br_csv:?}"
        );
        // Unit containing only comma does not need quoting under ExcelBr (';' separator).
        s.pids = vec![PidMeta {
            pid: 0,
            key: "comma_unit".into(),
            unit: "a,b".into(),
            min: 0.0,
            max: 10.0,
            category: crate::pid::PidCategory::Vehicle,
        }];
        s.frames = vec![Frame {
            t_ms: 0,
            values: [("comma_unit", 1.0)].into(),
            ..Frame::default()
        }];
        assert!(
            s.to_csv(CsvStyle::Standard)
                .starts_with("time_s,\"comma_unit (a,b)\"\r\n")
        );
        assert!(
            s.to_csv(CsvStyle::ExcelBr)
                .starts_with("time_s;comma_unit (a,b)\r\n")
        );
    }

    #[test]
    fn write_csv_filtered_drops_columns_and_sanitizes_units() {
        let s = Session {
            pids: vec![
                PidMeta {
                    key: "rpm".into(),
                    pid: 0x0C,
                    unit: "rpm".into(),
                    min: 0.0,
                    max: 8000.0,
                    category: crate::pid::PidCategory::Engine,
                },
                PidMeta {
                    key: "gps_lat".into(),
                    pid: 0x00,
                    unit: "deg".into(),
                    min: -90.0,
                    max: 90.0,
                    category: crate::pid::PidCategory::Vehicle,
                },
            ],
            marks: vec![500],
            frames: vec![
                Frame {
                    t_ms: 0,
                    values: [("gps_lat", -23.5), ("rpm", 900.0)].into(),
                    ..Frame::default()
                },
                Frame {
                    t_ms: 500,
                    values: [("gps_lat", -23.6)].into(),
                    ..Frame::default()
                },
            ],
            ..Session::default()
        };

        let mut std_buf = Vec::new();
        s.write_csv_filtered(
            CsvStyle::Standard,
            false,
            |key, unit| (key != "gps_lat").then(|| format!("{unit}_ok")),
            &mut std_buf,
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(std_buf).unwrap(),
            "time_s,rpm (rpm_ok),mark\r\n0,900,\r\n0.5,,1\r\n"
        );

        let mut br_buf = Vec::new();
        s.write_csv_filtered(CsvStyle::ExcelBr, false, |_, _| None, &mut br_buf)
            .unwrap();
        assert_eq!(
            String::from_utf8(br_buf).unwrap(),
            "time_s;mark\r\n0;\r\n0,5;1\r\n"
        );

        // Negative control: keeping all columns matches `to_csv` identically.
        let mut all_buf = Vec::new();
        s.write_csv_filtered(
            CsvStyle::ExcelBr,
            false,
            |_, unit| Some(unit.to_owned()),
            &mut all_buf,
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(all_buf).unwrap(),
            s.to_csv(CsvStyle::ExcelBr)
        );
    }

    #[test]
    fn expand_sources_reuses_frame_value_keys_when_all_readings_have_senders() {
        let ecm = f64::from(0x7E8u32);
        let s = Session {
            frames: vec![
                with_sources(
                    0,
                    &[("rpm", 800.0), ("speed", 0.0)],
                    &[("rpm", ecm), ("speed", ecm)],
                ),
                with_sources(
                    100,
                    &[("rpm", 900.0), ("speed", 10.0)],
                    &[("rpm", ecm), ("speed", ecm)],
                ),
            ],
            ..Default::default()
        };
        let back = Session::from_json(&s.try_to_json().unwrap()).unwrap();
        assert_eq!(back.frames, s.frames);
        assert!(Arc::ptr_eq(
            &back.frames[0].values.keys,
            &back.frames[0].sources.keys
        ));
        assert!(Arc::ptr_eq(
            &back.frames[1].values.keys,
            &back.frames[1].sources.keys
        ));
    }

    #[test]
    fn compact_frames_enforce_max_session_values_while_streaming() {
        // Build a compact v3 frame stream with null values whose total exceeds
        // MAX_SESSION_VALUES: must fail during streaming deserialization.
        let vals = vec![serde_json::Value::Null; MAX_FRAME_VALUES];
        let frames_needed = MAX_SESSION_VALUES / MAX_FRAME_VALUES + 1;
        let mut json = String::from(
            r#"{"format_version":3,"app_version":"","started_at_unix_ms":0,"adapter":"","protocol":"","vehicle":{},"pids":[],"schemas":[[]],"frames":["#,
        );
        let one_frame = format!("[0,0,{}]", serde_json::to_string(&vals).unwrap());
        for i in 0..frames_needed {
            if i > 0 {
                json.push(',');
            }
            json.push_str(&one_frame);
        }
        json.push_str("]}");
        let err = Session::from_json(&json).unwrap_err();
        assert!(
            err.to_string().contains("too many readings"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn serializing_rejects_backwards_frame_timestamps() {
        let mut s = Session {
            format_version: FORMAT_VERSION,
            frames: vec![
                Frame {
                    t_ms: 100,
                    ..Default::default()
                },
                Frame {
                    t_ms: 90,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let err = serde_json::to_string(&s.file()).unwrap_err();
        assert!(
            err.to_string().contains("backwards"),
            "unexpected error: {err}"
        );
        // Equal timestamps stay valid (monotonic non-decreasing).
        s.frames[1].t_ms = 100;
        assert!(serde_json::to_string(&s.file()).is_ok());
    }
}
