//! Recording of live data and export to CSV / JSON.

use std::collections::{BTreeMap, HashMap, HashSet};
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

/// A single frame serialized in version-3 compact array form:
/// `[dt_ms, schema_id, vals, missing_idx, speed_age_ms, ages_ms, precise, ecu_changes]`,
/// omitting trailing default fields when empty/`None`/`false`.
struct CompactFrameOut<'a> {
    dt_ms: u64,
    schema_id: usize,
    vals: &'a [f64],
    missing_idx: &'a [usize],
    speed_age_ms: Option<u64>,
    ages_ms: &'a [u64],
    precise: bool,
    ecu_changes: &'a [(usize, f64)],
}

impl Serialize for CompactFrameOut<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let len = if !self.ecu_changes.is_empty() {
            8
        } else if self.precise {
            7
        } else if !self.ages_ms.is_empty() {
            6
        } else if self.speed_age_ms.is_some() {
            5
        } else if !self.missing_idx.is_empty() {
            4
        } else {
            3
        };
        let mut seq = s.serialize_seq(Some(len))?;
        seq.serialize_element(&self.dt_ms)?;
        seq.serialize_element(&self.schema_id)?;
        seq.serialize_element(self.vals)?;
        if len >= 4 {
            seq.serialize_element(self.missing_idx)?;
        }
        if len >= 5 {
            seq.serialize_element(&self.speed_age_ms)?;
        }
        if len >= 6 {
            seq.serialize_element(self.ages_ms)?;
        }
        if len >= 7 {
            seq.serialize_element(&self.precise)?;
        }
        if len >= 8 {
            seq.serialize_element(self.ecu_changes)?;
        }
        seq.end()
    }
}

struct FramesV3Out<'a> {
    frames: &'a [Frame],
    frame_schemas: Vec<usize>,
    frame_missing: Vec<Vec<usize>>,
}

impl Serialize for FramesV3Out<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut last: HashMap<&str, f64> = HashMap::new();
        let mut prev_t_ms: u64 = 0;
        let mut seq = s.serialize_seq(Some(self.frames.len()))?;
        for (idx, f) in self.frames.iter().enumerate() {
            let dt_ms = f.t_ms.saturating_sub(prev_t_ms);
            prev_t_ms = f.t_ms;
            let mut ecu_changes: Vec<(usize, f64)> = Vec::new();
            for (col_idx, key) in f.values.keys().enumerate() {
                let now = f.sources.get(key).copied().unwrap_or(UNKNOWN_SOURCE);
                let before = last.get(key).copied().unwrap_or(UNKNOWN_SOURCE);
                if now != before {
                    ecu_changes.push((col_idx, now));
                    last.insert(key, now);
                }
            }
            seq.serialize_element(&CompactFrameOut {
                dt_ms,
                schema_id: self.frame_schemas[idx],
                vals: &f.values.vals,
                missing_idx: &self.frame_missing[idx],
                speed_age_ms: f.speed_age_ms,
                ages_ms: &f.sample_ages_ms,
                precise: f.precise,
                ecu_changes: &ecu_changes,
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
    schemas: Vec<Vec<&'a str>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    missing_keys: Vec<&'a str>,
    frames: FramesV3Out<'a>,
    marks: &'a [u64],
    diagnostics: &'a [Snapshot],
    #[serde(skip_serializing_if = "<[Event]>::is_empty")]
    events: &'a [Event],
    #[serde(skip_serializing_if = "is_false")]
    automatic: bool,
}

struct CompactFrameRaw {
    dt_ms: u64,
    schema_id: usize,
    vals: Vec<Option<f64>>,
    missing_idx: Vec<usize>,
    speed_age_ms: Option<u64>,
    ages_ms: Vec<u64>,
    precise: bool,
    ecu_changes: Vec<(usize, f64)>,
}

enum FrameWire {
    Object(Frame),
    Compact(CompactFrameRaw),
}

impl<'de> Deserialize<'de> for FrameWire {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct WireVisitor;
        impl<'de> Visitor<'de> for WireVisitor {
            type Value = FrameWire;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a frame object or compact v3 frame array")
            }
            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                let frame = Frame::deserialize(serde::de::value::MapAccessDeserializer::new(map))?;
                Ok(FrameWire::Object(frame))
            }
            fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
                let dt_ms = seq
                    .next_element::<u64>()?
                    .ok_or_else(|| S::Error::invalid_length(0, &self))?;
                let schema_id = seq
                    .next_element::<usize>()?
                    .ok_or_else(|| S::Error::invalid_length(1, &self))?;
                let vals = seq
                    .next_element::<Vec<Option<f64>>>()?
                    .ok_or_else(|| S::Error::invalid_length(2, &self))?;
                if vals.len() > MAX_FRAME_VALUES {
                    return Err(S::Error::custom("too many parameters in one frame"));
                }
                let missing_idx = seq.next_element::<Vec<usize>>()?.unwrap_or_default();
                if missing_idx.len() > MAX_SESSION_KEYS {
                    return Err(S::Error::custom("too many missing keys in one frame"));
                }
                let speed_age_ms = seq.next_element::<Option<u64>>()?.flatten();
                let ages_ms = seq.next_element::<Vec<u64>>()?.unwrap_or_default();
                if ages_ms.len() > MAX_FRAME_VALUES {
                    return Err(S::Error::custom("too many reply ages in one frame"));
                }
                let precise = seq.next_element::<bool>()?.unwrap_or(false);
                let ecu_changes = seq.next_element::<Vec<(usize, f64)>>()?.unwrap_or_default();
                if ecu_changes.len() > MAX_FRAME_VALUES {
                    return Err(S::Error::custom("too many source entries in one frame"));
                }
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(FrameWire::Compact(CompactFrameRaw {
                    dt_ms,
                    schema_id,
                    vals,
                    missing_idx,
                    speed_age_ms,
                    ages_ms,
                    precise,
                    ecu_changes,
                }))
            }
        }
        d.deserialize_any(WireVisitor)
    }
}

enum RawFrames {
    Empty,
    Objects(Vec<Frame>),
    Compact(Vec<CompactFrameRaw>),
}

fn validate_object_frame<E: serde::de::Error>(
    frame: &mut Frame,
    frames: &[Frame],
    sets: &mut HashSet<*const Arc<str>>,
    keys: &mut HashSet<Arc<str>>,
    samples: &mut usize,
) -> Result<(), E> {
    *samples += frame.sample_count();
    if !frame.sample_ages_ms.is_empty() && frame.sample_ages_ms.len() != frame.values.len() {
        return Err(E::custom("reply ages do not match the frame readings"));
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
        || *samples > MAX_SESSION_VALUES
        || frame.missing.len() > MAX_SESSION_KEYS
    {
        return Err(E::custom("too many readings in one recording"));
    }
    if frames.last().is_some_and(|last| last.t_ms > frame.t_ms) {
        return Err(E::custom("recording frames are out of time order"));
    }
    if sets.len() >= MAX_SHARED_KEY_SETS || sets.insert(frame.values.keys.as_ptr()) {
        keys.extend(frame.values.keys.iter().cloned());
        if keys.len() > MAX_SESSION_KEYS {
            return Err(E::custom("too many different recording parameters"));
        }
    }
    Ok(())
}

fn deserialize_raw_frames<'de, D: Deserializer<'de>>(d: D) -> Result<RawFrames, D::Error> {
    struct Frames;
    impl<'de> Visitor<'de> for Frames {
        type Value = RawFrames;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a bounded sequence of frames in time order")
        }
        fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<RawFrames, S::Error> {
            let mut objects: Option<Vec<Frame>> = None;
            let mut compact: Option<Vec<CompactFrameRaw>> = None;
            let mut sets = HashSet::new();
            let mut keys = HashSet::new();
            let mut samples = 0usize;

            while let Some(wire) = seq.next_element::<FrameWire>()? {
                match wire {
                    FrameWire::Object(mut frame) => {
                        if compact.is_some() {
                            return Err(S::Error::custom("mixed frame formats in recording"));
                        }
                        let list = objects.get_or_insert_with(Vec::new);
                        validate_object_frame(&mut frame, list, &mut sets, &mut keys, &mut samples)?;
                        list.push(frame);
                    }
                    FrameWire::Compact(cf) => {
                        if objects.is_some() {
                            return Err(S::Error::custom("mixed frame formats in recording"));
                        }
                        let list = compact.get_or_insert_with(Vec::new);
                        if list.len() >= MAX_SESSION_FRAMES {
                            return Err(S::Error::custom("too many readings in one recording"));
                        }
                        list.push(cf);
                    }
                }
            }
            Ok(match (objects, compact) {
                (Some(list), None) => RawFrames::Objects(list),
                (None, Some(list)) => RawFrames::Compact(list),
                _ => RawFrames::Empty,
            })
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
    #[serde(default)]
    schemas: Vec<Vec<String>>,
    #[serde(default)]
    missing_keys: Vec<String>,
    #[serde(deserialize_with = "deserialize_raw_frames")]
    frames: RawFrames,
    #[serde(default)]
    marks: Vec<u64>,
    #[serde(default)]
    diagnostics: Vec<Snapshot>,
    #[serde(default)]
    events: Vec<Event>,
    #[serde(default)]
    automatic: bool,
}

fn expand_compact_frames(
    schemas: &[Vec<String>],
    missing_keys: &[String],
    compact: Vec<CompactFrameRaw>,
) -> Result<Vec<Frame>, String> {
    if missing_keys.len() > MAX_SESSION_KEYS {
        return Err("too many missing keys in recording".into());
    }
    let mut distinct_keys: HashSet<&str> = HashSet::new();
    let mut canonical_schemas: Vec<Option<Arc<[Arc<str>]>>> = Vec::with_capacity(schemas.len());
    for schema in schemas {
        if schema.len() > MAX_FRAME_VALUES {
            return Err("too many parameters in one frame".into());
        }
        for k in schema {
            distinct_keys.insert(k.as_str());
        }
        if distinct_keys.len() > MAX_SESSION_KEYS {
            return Err("too many different recording parameters".into());
        }
        let is_canonical = schema.iter().all(|k| is_param_name(k))
            && schema.windows(2).all(|w| w[0] < w[1]);
        if is_canonical {
            let interned: Vec<Arc<str>> = schema.iter().map(|k| intern(k)).collect();
            canonical_schemas.push(Some(shared_keys(interned)));
        } else {
            canonical_schemas.push(None);
        }
    }

    let mut frames = Vec::with_capacity(compact.len());
    let mut t_ms: u64 = 0;
    let mut samples: usize = 0;

    for cf in compact {
        t_ms = t_ms
            .checked_add(cf.dt_ms)
            .ok_or_else(|| "recording frame timestamp overflow".to_string())?;
        let schema = schemas
            .get(cf.schema_id)
            .ok_or_else(|| "invalid frame schema index".to_string())?;
        if cf.vals.len() != schema.len() {
            return Err("frame values do not match schema".into());
        }
        if !cf.ages_ms.is_empty() && cf.ages_ms.len() != cf.vals.len() {
            return Err("reply ages do not match the frame readings".into());
        }
        let values = match &canonical_schemas[cf.schema_id] {
            Some(keys) if cf.vals.iter().all(|v| v.is_some_and(f64::is_finite)) => Values {
                keys: keys.clone(),
                vals: cf.vals.iter().map(|v| v.unwrap()).collect(),
            },
            _ => {
                let mut entries = BTreeMap::new();
                for (name, val) in schema.iter().zip(cf.vals.iter()) {
                    if is_param_name(name)
                        && let Some(v) = val.filter(|v| v.is_finite())
                    {
                        entries.insert(name.as_str(), v);
                    }
                }
                let built: Values = entries.into_iter().collect();
                if !cf.ages_ms.is_empty() && cf.ages_ms.len() != built.len() {
                    return Err("reply ages do not match the frame readings".into());
                }
                built
            }
        };

        let mut missing = Vec::with_capacity(cf.missing_idx.len());
        for idx in cf.missing_idx {
            let name = missing_keys
                .get(idx)
                .ok_or_else(|| "invalid missing key index".to_string())?;
            missing.push(name.clone());
        }

        let mut src_entries = Vec::new();
        for (col_idx, sender) in cf.ecu_changes {
            let key = schema
                .get(col_idx)
                .ok_or_else(|| "invalid source column index".to_string())?;
            if kept_sender(&values, key, sender) {
                src_entries.push((key.as_str(), sender));
            }
        }
        let sources: Values = src_entries.into_iter().collect();

        let frame = Frame {
            t_ms,
            values,
            missing: missing.into_boxed_slice(),
            speed_age_ms: cf.speed_age_ms,
            sample_ages_ms: cf.ages_ms.into_boxed_slice(),
            precise: cf.precise,
            sources,
        };
        samples += frame.sample_count();
        if samples > MAX_SESSION_VALUES {
            return Err("too many readings in one recording".into());
        }
        frames.push(frame);
    }

    Ok(frames)
}

impl TryFrom<SessionRaw> for Session {
    type Error = String;

    fn try_from(r: SessionRaw) -> Result<Self, Self::Error> {
        let mut frames = match r.frames {
            RawFrames::Empty => Vec::new(),
            RawFrames::Objects(list) => list,
            RawFrames::Compact(compact) => {
                expand_compact_frames(&r.schemas, &r.missing_keys, compact)?
            }
        };
        expand_sources(&mut frames, r.format_version >= 2);
        Ok(Session {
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
        })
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
/// Supports both v1/v2 object frames (`{"t_ms": ...}`) and v3 compact frames (`[dt_ms, ...]`).
fn last_frame_time<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    #[serde(field_identifier)]
    enum FrameField {
        #[serde(rename = "t_ms")]
        TMs,
        #[serde(other)]
        Ignore,
    }
    enum FrameTime {
        Absolute(u64),
        Delta(u64),
    }
    impl<'de> Deserialize<'de> for FrameTime {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct FrameTimeVisitor;
            impl<'de> Visitor<'de> for FrameTimeVisitor {
                type Value = FrameTime;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("a frame object or compact frame array")
                }
                fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<FrameTime, M::Error> {
                    let mut t_ms = None;
                    while let Some(key) = map.next_key::<FrameField>()? {
                        match key {
                            FrameField::TMs => t_ms = Some(map.next_value::<u64>()?),
                            FrameField::Ignore => {
                                map.next_value::<serde::de::IgnoredAny>()?;
                            }
                        }
                    }
                    Ok(FrameTime::Absolute(
                        t_ms.ok_or_else(|| M::Error::missing_field("t_ms"))?,
                    ))
                }
                fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<FrameTime, S::Error> {
                    let dt_ms = seq
                        .next_element::<u64>()?
                        .ok_or_else(|| S::Error::invalid_length(0, &self))?;
                    while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                    Ok(FrameTime::Delta(dt_ms))
                }
            }
            d.deserialize_any(FrameTimeVisitor)
        }
    }
    struct Last;
    impl<'de> serde::de::Visitor<'de> for Last {
        type Value = u64;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a list of frames")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<u64, A::Error> {
            let mut last = 0u64;
            while let Some(item) = seq.next_element::<FrameTime>()? {
                match item {
                    FrameTime::Absolute(t_ms) => last = t_ms,
                    FrameTime::Delta(dt_ms) => last = last.saturating_add(dt_ms),
                }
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

    /// Streams wide CSV (`O(1)` column index lookup via `col_map`) into `out`.
    pub fn write_csv(
        &self,
        style: CsvStyle,
        bom: bool,
        out: &mut impl std::io::Write,
    ) -> std::io::Result<()> {
        let (sep, dec) = match style {
            CsvStyle::Standard => (b',', '.'),
            CsvStyle::ExcelBr => (b';', ','),
        };
        fn write_num(
            out: &mut impl std::io::Write,
            num_buf: &mut String,
            dec: char,
            v: f64,
        ) -> std::io::Result<()> {
            num_buf.clear();
            let _ = write!(num_buf, "{v}");
            if dec == ','
                && let Some(p) = num_buf.find('.')
            {
                num_buf.replace_range(p..p + 1, ",");
            }
            out.write_all(num_buf.as_bytes())
        }
        let mut num_buf = String::with_capacity(32);
        let cols = self.columns();
        let col_index: HashMap<&str, usize> = cols
            .iter()
            .enumerate()
            .map(|(i, (k, _))| (k.as_str(), i))
            .collect();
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
        if bom {
            out.write_all("\u{FEFF}".as_bytes())?;
        }
        out.write_all(b"time_s")?;
        for (key, unit) in &cols {
            out.write_all(&[sep])?;
            out.write_all(key.as_bytes())?;
            if !unit.is_empty() {
                write!(out, " ({unit})")?;
            }
        }
        if !self.marks.is_empty() {
            out.write_all(&[sep])?;
            out.write_all(b"mark")?;
        }
        out.write_all(b"\r\n")?;
        let mut row: Vec<Option<f64>> = vec![None; cols.len()];
        for (i, f) in self.frames.iter().enumerate() {
            write_num(out, &mut num_buf, dec, f.t_ms as f64 / 1000.0)?;
            for (k, &v) in f.values.iter() {
                if let Some(&idx) = col_index.get(k) {
                    row[idx] = Some(v);
                }
            }
            for cell in &mut row {
                out.write_all(&[sep])?;
                if let Some(v) = cell.take() {
                    write_num(out, &mut num_buf, dec, v)?;
                }
            }
            if !self.marks.is_empty() {
                out.write_all(&[sep])?;
                if marked[i] > 0 {
                    write!(out, "{}", marked[i])?;
                }
            }
            out.write_all(b"\r\n")?;
        }
        Ok(())
    }

    /// Wide CSV: one row per cycle, one column per parameter. Empty cell = not read.
    pub fn to_csv(&self, style: CsvStyle) -> String {
        let mut buf = Vec::with_capacity(self.frames.len() * (self.pids.len().min(16) + 1) * 8);
        self.write_csv(style, false, &mut buf)
            .expect("writing CSV to memory never fails");
        String::from_utf8(buf).expect("CSV is valid UTF-8")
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
    /// distinct schemas are stored once, frame timestamps are delta-encoded,
    /// and the source ECU of a reading is written only when it changes.
    /// Reading the file back gives the exact same recording.
    pub fn file(&self) -> SessionFile<'_> {
        let mut schemas: Vec<Vec<&str>> = Vec::new();
        let mut schema_by_ptr: HashMap<(*const Arc<str>, usize), usize> = HashMap::new();
        let mut schema_by_keys: HashMap<&[Arc<str>], usize> = HashMap::new();
        let mut frame_schemas = Vec::with_capacity(self.frames.len());

        let mut missing_keys: Vec<&str> = Vec::new();
        let mut missing_by_name: HashMap<&str, usize> = HashMap::new();
        let mut frame_missing = Vec::with_capacity(self.frames.len());

        for f in &self.frames {
            let ptr_key = (f.values.keys.as_ptr(), f.values.keys.len());
            let schema_id = if let Some(&id) = schema_by_ptr.get(&ptr_key) {
                id
            } else if let Some(&id) = schema_by_keys.get(f.values.keys.as_ref()) {
                schema_by_ptr.insert(ptr_key, id);
                id
            } else {
                let id = schemas.len();
                schemas.push(f.values.keys().collect());
                schema_by_ptr.insert(ptr_key, id);
                schema_by_keys.insert(f.values.keys.as_ref(), id);
                id
            };
            frame_schemas.push(schema_id);

            if f.missing.is_empty() {
                frame_missing.push(Vec::new());
            } else {
                let mut idxs = Vec::with_capacity(f.missing.len());
                for m in &f.missing {
                    let m_str = m.as_str();
                    let id = match missing_by_name.get(m_str) {
                        Some(&id) => id,
                        None => {
                            let id = missing_keys.len();
                            missing_keys.push(m_str);
                            missing_by_name.insert(m_str, id);
                            id
                        }
                    };
                    idxs.push(id);
                }
                frame_missing.push(idxs);
            }
        }

        SessionFile {
            format_version: FORMAT_VERSION,
            app_version: &self.app_version,
            started_at_unix_ms: self.started_at_unix_ms,
            adapter: &self.adapter,
            protocol: &self.protocol,
            vehicle: &self.vehicle,
            pids: &self.pids,
            fuel_snapshot: self.fuel_snapshot.as_ref(),
            schemas,
            missing_keys,
            frames: FramesV3Out {
                frames: &self.frames,
                frame_schemas,
                frame_missing,
            },
            marks: &self.marks,
            diagnostics: &self.diagnostics,
            events: &self.events,
            automatic: self.automatic,
        }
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
        let json = s.to_json();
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
        assert_eq!(
            written[0],
            Some(serde_json::json!([[0, ecm], [1, ecm]]))
        );
        assert_eq!(written[1], None);
        assert_eq!(written[2], Some(serde_json::json!([[1, tcm]])));
        assert_eq!(
            written[3],
            Some(serde_json::json!([[1, UNKNOWN_SOURCE]]))
        );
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
            }],
            "automatic": true
        })
        .to_string();

        let from_v2 = Session::from_json(&v2_json).unwrap();
        assert_eq!(from_v2.format_version, 2);
        assert_eq!(from_v2.frames.len(), 3);
        assert_eq!(from_v2.frames[1].sources.get("rpm"), Some(&ecm));
        assert_eq!(from_v2.frames[1].sources.get("speed"), Some(&ecm));
        assert_eq!(from_v2.frames[2].sources.get("rpm"), Some(&tcm));

        let v3_json = from_v2.to_json();
        let v3_raw: serde_json::Value = serde_json::from_str(&v3_json).unwrap();
        assert_eq!(v3_raw["format_version"], FORMAT_VERSION);

        let from_v3 = Session::from_json(&v3_json).unwrap();
        assert_eq!(from_v3.format_version, FORMAT_VERSION);
        assert_eq!(from_v3.frames, from_v2.frames);
        assert_eq!(from_v3.marks, from_v2.marks);
        assert_eq!(from_v3.diagnostics, from_v2.diagnostics);
        assert_eq!(from_v3.events, from_v2.events);
        assert_eq!(from_v3.automatic, from_v2.automatic);
        assert_eq!(from_v3.started_at_unix_ms, from_v2.started_at_unix_ms);

        let sum_v2 = Summary::from_json(&v2_json).unwrap();
        let sum_v3 = Summary::from_json(&v3_json).unwrap();
        assert_eq!(sum_v3.duration_s(), 0.325);
        assert_eq!(sum_v3.duration_s(), sum_v2.duration_s());
        assert_eq!(sum_v3.started_at_unix_ms, sum_v2.started_at_unix_ms);
        assert_eq!(sum_v3.vehicle.vin, sum_v2.vehicle.vin);
        assert_eq!(sum_v3.events, sum_v2.events);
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
                with_sources(0, &[("rpm", 800.0), ("speed", 0.0)], &[("rpm", ecm), ("speed", tcm)]),
                with_sources(500, &[("rpm", 900.0), ("speed", 10.0)], &[("rpm", ecm), ("speed", tcm)]),
                with_sources(1000, &[("rpm", 1000.0), ("speed", 20.0)], &[("rpm", ecm), ("speed", tcm)]),
                with_sources(1500, &[("rpm", 1100.0), ("speed", 30.0)], &[("rpm", ecm), ("speed", tcm)]),
                with_sources(2000, &[("rpm", 1200.0), ("speed", 40.0)], &[("rpm", ecm), ("speed", tcm)]),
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
            automatic: true,
            ..Default::default()
        };

        // Roundtrip through delta-encoded v3 JSON first so frames 1..=4 had no ecu_changes on disk.
        let reloaded = Session::from_json(&original.to_json()).unwrap();

        let rebased = reloaded.slice(500, 1500, false);
        assert_eq!(rebased.started_at_unix_ms, 10_500);
        assert_eq!(rebased.format_version, FORMAT_VERSION);
        assert_eq!(rebased.adapter, "ELM327");
        assert_eq!(rebased.protocol, "CAN");
        assert_eq!(rebased.pids.len(), 2);
        assert_eq!(rebased.fuel_snapshot, original.fuel_snapshot);
        assert!(rebased.automatic);
        assert_eq!(rebased.frames.len(), 3);
        assert_eq!(
            rebased.frames.iter().map(|f| f.t_ms).collect::<Vec<_>>(),
            vec![0, 500, 1000]
        );
        // First frame of slice retains exact sources despite delta encoding before 500 ms.
        assert_eq!(rebased.frames[0].sources.get("rpm"), Some(&ecm));
        assert_eq!(rebased.frames[0].sources.get("speed"), Some(&tcm));
        // Re-serializing the slice to v3 and reading back still retains sources on frame 0.
        let rebased_rt = Session::from_json(&rebased.to_json()).unwrap();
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
