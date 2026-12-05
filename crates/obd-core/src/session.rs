//! Recording of live data and export to CSV / JSON.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};

use serde::de::{Error as _, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::elm327::VehicleIdentity;
use crate::pid::PidMeta;

/// One polling cycle: every PID read in that cycle.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Frame {
    /// Milliseconds since the start of the recording.
    pub t_ms: u64,
    pub values: Values,
    /// Parameters queried in this cycle that did not supply a value.
    #[serde(default, skip_serializing_if = "<[String]>::is_empty")]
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
    /// Readings counted against [`MAX_SESSION_VALUES`] when a file is opened.
    pub fn sample_count(&self) -> usize {
        self.values.len() + self.missing.len() + self.sources.len()
    }
}

fn is_false(value: &bool) -> bool {
    !*value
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
/// - 2: a frame lists the source of a reading only when it changes (see
///   [`Session::file`]); about half the size for a car with one ECU.
pub const FORMAT_VERSION: u32 = 2;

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
    static SETS: OnceLock<Mutex<HashSet<Arc<[Arc<str>]>>>> = OnceLock::new();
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

fn valid_sender(values: &Values, key: &str, sender: f64) -> bool {
    values.get(key).is_some()
        && sender.fract() == 0.0
        && (0.0..=f64::from(0x1FFF_FFFF_u32)).contains(&sender)
}

/// Kept while reading a file, so a version-2 file can be expanded.
fn kept_sender(values: &Values, key: &str, sender: f64) -> bool {
    valid_sender(values, key, sender) || (sender == UNKNOWN_SOURCE && values.get(key).is_some())
}

/// Turns the sources of a version-2 file ("only when it changes") back into
/// one source per reading, as in memory. Version 1 only loses the markers.
fn expand_sources(frames: &mut [Frame], changes_only: bool) {
    let mut last: std::collections::HashMap<Arc<str>, f64> = Default::default();
    for frame in frames {
        if !changes_only && frame.sources.is_empty() {
            continue;
        }
        let mut out = Vec::new();
        for key in frame.values.keys.iter() {
            let sender = match frame.sources.get(key) {
                Some(&id) => {
                    if changes_only {
                        last.insert(key.clone(), id);
                    }
                    id
                }
                None if changes_only => last.get(key).copied().unwrap_or(UNKNOWN_SOURCE),
                None => continue,
            };
            if valid_sender(&frame.values, key, sender) {
                out.push((key.clone(), sender));
            }
        }
        frame.sources = out.into_iter().collect();
    }
}

/// A frame as written to a version-2 file: sources only where they change.
#[derive(Serialize)]
struct FrameOut<'a> {
    t_ms: u64,
    values: &'a Values,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    missing: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    speed_age_ms: Option<u64>,
    #[serde(skip_serializing_if = "<[u64]>::is_empty")]
    sample_ages_ms: &'a [u64],
    #[serde(skip_serializing_if = "is_false")]
    precise: bool,
    #[serde(skip_serializing_if = "Values::is_empty")]
    sources: Values,
}

struct FramesOut<'a>(&'a [Frame]);

impl Serialize for FramesOut<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut last: std::collections::HashMap<&str, f64> = Default::default();
        let mut seq = s.serialize_seq(Some(self.0.len()))?;
        for f in self.0 {
            let mut changed = Vec::new();
            for key in f.values.keys() {
                let now = f.sources.get(key).copied().unwrap_or(UNKNOWN_SOURCE);
                let before = last.get(key).copied().unwrap_or(UNKNOWN_SOURCE);
                if now != before {
                    changed.push((key, now));
                    last.insert(key, now);
                }
            }
            seq.serialize_element(&FrameOut {
                t_ms: f.t_ms,
                values: &f.values,
                missing: &f.missing,
                speed_age_ms: f.speed_age_ms,
                sample_ages_ms: &f.sample_ages_ms,
                precise: f.precise,
                sources: changed.into_iter().collect(),
            })?;
        }
        seq.end()
    }
}

/// How a recording is written to a file (see [`Session::file`]).
#[derive(Serialize)]
pub struct SessionFile<'a> {
    format_version: u32,
    app_version: &'a str,
    started_at_unix_ms: u64,
    adapter: &'a str,
    protocol: &'a str,
    vehicle: &'a VehicleIdentity,
    pids: &'a [PidMeta],
    #[serde(skip_serializing_if = "Option::is_none")]
    fuel_snapshot: Option<&'a FuelSnapshot>,
    frames: FramesOut<'a>,
    marks: &'a [u64],
    diagnostics: &'a [Snapshot],
    #[serde(skip_serializing_if = "<[Event]>::is_empty")]
    events: &'a [Event],
    #[serde(skip_serializing_if = "is_false")]
    automatic: bool,
}

fn deserialize_frames<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Frame>, D::Error> {
    struct Frames;
    impl<'de> Visitor<'de> for Frames {
        type Value = Vec<Frame>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a bounded sequence of frames in time order")
        }
        fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Vec<Frame>, S::Error> {
            let mut frames: Vec<Frame> = Vec::new();
            let mut sets = HashSet::new();
            let mut keys = HashSet::new();
            let mut samples = 0;
            while let Some(mut frame) = seq.next_element::<Frame>()? {
                samples += frame.sample_count();
                if !frame.sample_ages_ms.is_empty()
                    && frame.sample_ages_ms.len() != frame.values.len()
                {
                    return Err(S::Error::custom(
                        "reply ages do not match the frame readings",
                    ));
                }
                if frame
                    .sources
                    .iter()
                    .any(|(key, id)| !kept_sender(&frame.values, key, *id))
                {
                    frame.sources = frame
                        .sources
                        .iter()
                        .filter(|(key, id)| kept_sender(&frame.values, key, **id))
                        .map(|(key, id)| (key, *id))
                        .collect();
                }
                if frames.len() >= MAX_SESSION_FRAMES
                    || samples > MAX_SESSION_VALUES
                    || frame.missing.len() > MAX_SESSION_KEYS
                {
                    return Err(S::Error::custom("too many readings in one recording"));
                }
                if frames.last().is_some_and(|last| last.t_ms > frame.t_ms) {
                    return Err(S::Error::custom("recording frames are out of time order"));
                }
                if sets.len() >= MAX_SHARED_KEY_SETS || sets.insert(frame.values.keys.as_ptr()) {
                    keys.extend(frame.values.keys.iter().cloned());
                    if keys.len() > MAX_SESSION_KEYS {
                        return Err(S::Error::custom("too many different recording parameters"));
                    }
                }
                frames.push(frame);
            }
            Ok(frames)
        }
    }
    d.deserialize_seq(Frames)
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
#[serde(from = "SessionRaw")]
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
    /// True for a recording the black box saved by itself around a fault
    /// (see [`crate::blackbox`]), false for one the user started.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automatic: bool,
}

/// A recording as read from a file, before [`expand_sources`].
#[derive(Deserialize)]
struct SessionRaw {
    format_version: u32,
    app_version: String,
    started_at_unix_ms: u64,
    adapter: String,
    protocol: String,
    vehicle: VehicleIdentity,
    pids: Vec<PidMeta>,
    #[serde(default)]
    fuel_snapshot: Option<FuelSnapshot>,
    #[serde(deserialize_with = "deserialize_frames")]
    frames: Vec<Frame>,
    #[serde(default)]
    marks: Vec<u64>,
    #[serde(default)]
    diagnostics: Vec<Snapshot>,
    #[serde(default)]
    events: Vec<Event>,
    #[serde(default)]
    automatic: bool,
}

impl From<SessionRaw> for Session {
    fn from(r: SessionRaw) -> Self {
        let mut frames = r.frames;
        expand_sources(&mut frames, r.format_version >= 2);
        Session {
            format_version: r.format_version,
            app_version: r.app_version,
            started_at_unix_ms: r.started_at_unix_ms,
            adapter: r.adapter,
            protocol: r.protocol,
            vehicle: r.vehicle,
            pids: r.pids,
            fuel_snapshot: r.fuel_snapshot,
            frames,
            marks: r.marks,
            diagnostics: r.diagnostics,
            events: r.events,
            automatic: r.automatic,
        }
    }
}

/// The few facts a list of recordings shows (start, car, faults, length),
/// read from a recording file without keeping its readings in memory:
/// listing 30 automatic recordings stays quick however long they are.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Summary {
    #[serde(default)]
    pub started_at_unix_ms: u64,
    #[serde(default)]
    pub vehicle: VehicleIdentity,
    #[serde(default)]
    pub events: Vec<Event>,
    /// Time of the last frame; the frames themselves are skipped.
    #[serde(default, rename = "frames", deserialize_with = "last_frame_time")]
    last_t_ms: u64,
}

impl Summary {
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    pub fn duration_s(&self) -> f64 {
        self.last_t_ms as f64 / 1000.0
    }
}

/// Goes through the list of frames keeping only the time of the last one.
fn last_frame_time<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    /// A frame with only its time: the values are skipped unread.
    #[derive(Deserialize)]
    struct Time {
        t_ms: u64,
    }
    struct Last;
    impl<'de> serde::de::Visitor<'de> for Last {
        type Value = u64;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a list of frames")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<u64, A::Error> {
            let mut last = 0;
            while let Some(Time { t_ms }) = seq.next_element()? {
                last = t_ms;
            }
            Ok(last)
        }
    }
    d.deserialize_seq(Last)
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

    /// Columns present in the frames, in catalog order.
    fn columns(&self) -> Vec<(String, String)> {
        let present = self.reading_keys();
        let mut cols: Vec<(String, String)> = self
            .pids
            .iter()
            .filter(|p| present.contains(&p.key.as_str()))
            .map(|p| (p.key.clone(), p.unit.clone()))
            .collect();
        for k in present {
            if !cols.iter().any(|(c, _)| c == k) {
                cols.push((k.to_string(), String::new()));
            }
        }
        cols
    }

    /// Wide CSV: one row per cycle, one column per parameter. Empty cell = not read.
    pub fn to_csv(&self, style: CsvStyle) -> String {
        let (sep, dec) = match style {
            CsvStyle::Standard => (',', '.'),
            CsvStyle::ExcelBr => (';', ','),
        };
        // Numbers are written straight into the text (no temporary string
        // per cell: a day of recording has millions of cells).
        let num = |out: &mut String, v: f64| {
            let from = out.len();
            let _ = write!(out, "{v}");
            if dec == ','
                && let Some(p) = out[from..].find('.')
            {
                out.replace_range(from + p..from + p + 1, ",");
            }
        };
        let cols = self.columns();
        // A mark goes on the first row at or after its time (frames are in
        // time order); `marked[i]` = number of marks on row `i`.
        let mut marked = vec![
            0usize;
            if self.marks.is_empty() {
                0
            } else {
                self.frames.len()
            }
        ];
        for m in &self.marks {
            let i = self.frames.partition_point(|f| f.t_ms < *m);
            if let Some(n) = marked.get_mut(i.min(self.frames.len().saturating_sub(1))) {
                *n += 1;
            }
        }
        let mut out = String::with_capacity(self.frames.len() * (cols.len() + 1) * 8);
        out.push_str("time_s");
        for (key, unit) in &cols {
            out.push(sep);
            if unit.is_empty() {
                out.push_str(key);
            } else {
                let _ = write!(out, "{key} ({unit})");
            }
        }
        if !self.marks.is_empty() {
            out.push(sep);
            out.push_str("mark");
        }
        out.push_str("\r\n");
        for (i, f) in self.frames.iter().enumerate() {
            num(&mut out, f.t_ms as f64 / 1000.0);
            for (key, _) in &cols {
                out.push(sep);
                if let Some(v) = f.values.get(key) {
                    num(&mut out, *v);
                }
            }
            if !self.marks.is_empty() {
                out.push(sep);
                if marked[i] > 0 {
                    let _ = write!(out, "{}", marked[i]);
                }
            }
            out.push_str("\r\n");
        }
        out
    }

    /// The recording as compact JSON (no indentation: a long recording is
    /// about a quarter smaller than the indented form and is written
    /// faster).
    pub fn to_json(&self) -> String {
        self.try_to_json().unwrap_or_else(|_| "{}".into())
    }

    /// Like [`Session::to_json`], but a failure is an error, so a file is
    /// never saved with empty content.
    pub fn try_to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&self.file())
    }

    /// The recording as written to files, in the current [`FORMAT_VERSION`]:
    /// the source ECU of a reading is written only when it changes. Reading
    /// the file back gives the same recording. (Between the program's own
    /// parts the plain form is used, with every source.)
    pub fn file(&self) -> SessionFile<'_> {
        SessionFile {
            format_version: FORMAT_VERSION,
            app_version: &self.app_version,
            started_at_unix_ms: self.started_at_unix_ms,
            adapter: &self.adapter,
            protocol: &self.protocol,
            vehicle: &self.vehicle,
            pids: &self.pids,
            fuel_snapshot: self.fuel_snapshot.as_ref(),
            frames: FramesOut(&self.frames),
            marks: &self.marks,
            diagnostics: &self.diagnostics,
            events: &self.events,
            automatic: self.automatic,
        }
    }

    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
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
        let json = session.to_json();
        assert_eq!(Session::from_json(&json).unwrap().frames, session.frames);
        let mut file: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(file["frames"][1].get("sample_ages_ms").is_none());
        file["frames"][0]["sample_ages_ms"] = serde_json::json!([25]);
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
        let json = s.to_json();
        let file: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(file["format_version"], FORMAT_VERSION);
        let written: Vec<_> = file["frames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.get("sources").cloned())
            .collect();
        assert_eq!(
            written[0],
            Some(serde_json::json!({"rpm": ecm, "speed": ecm}))
        );
        assert_eq!(written[1], None);
        assert_eq!(written[2], Some(serde_json::json!({"speed": tcm})));
        assert_eq!(
            written[3],
            Some(serde_json::json!({"speed": UNKNOWN_SOURCE}))
        );
        assert_eq!(written[4], None);
        assert_eq!(written[5], Some(serde_json::json!({"speed": ecm})));
        // Read back, every frame has its sources again, exactly as recorded.
        assert_eq!(Session::from_json(&json).unwrap().frames, s.frames);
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
        let json = s.to_json();
        assert_eq!(json.matches("\"sources\"").count(), 1);
        assert!(json.len() * 2 < serde_json::to_string(&s).unwrap().len() + json.len());
        assert_eq!(Session::from_json(&json).unwrap().frames, s.frames);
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
        let back = Session::from_json(&s.to_json()).unwrap();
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
    fn summary_skips_the_readings() {
        let mut s = sample();
        s.started_at_unix_ms = 42;
        s.vehicle.vin = Some("9BWZZZ377VT004251".into());
        s.events.push(Event {
            t_ms: 900,
            kind: "dtc_stored".into(),
            code: "P0301".into(),
            performance: None,
        });
        let sum = Summary::from_json(&s.to_json()).unwrap();
        assert_eq!(sum.started_at_unix_ms, 42);
        assert_eq!(sum.vehicle.vin.as_deref(), Some("9BWZZZ377VT004251"));
        assert_eq!(sum.events, s.events);
        assert_eq!(sum.duration_s(), s.duration_s());
        assert_eq!(
            Summary::from_json(r#"{"frames":[]}"#).unwrap().duration_s(),
            0.0
        );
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
        assert_eq!(Session::from_json(&s.to_json()).unwrap().frames, s.frames);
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
}
