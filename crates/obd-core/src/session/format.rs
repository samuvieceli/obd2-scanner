//! The recording file (JSON, format 3): compact frames written and read back.

use super::*;

pub(super) fn valid_sender(values: &Values, key: &str, sender: f64) -> bool {
    values.get(key).is_some()
        && sender.fract() == 0.0
        && (0.0..=f64::from(0x1FFF_FFFF_u32)).contains(&sender)
}

/// Kept while reading a file, so a version-2 file can be expanded.
pub(super) fn kept_sender(values: &Values, key: &str, sender: f64) -> bool {
    valid_sender(values, key, sender) || (sender == UNKNOWN_SOURCE && values.get(key).is_some())
}

/// Turns the sources of a version-2 file ("only when it changes") back into
/// one source per reading, as in memory. Version 1 only loses the markers.
pub(super) fn expand_sources(frames: &mut [Frame], changes_only: bool) {
    let mut last: std::collections::HashMap<Arc<str>, f64> = Default::default();
    for frame in frames {
        if !changes_only && frame.sources.is_empty() {
            continue;
        }
        let n = frame.values.keys.len();
        let mut keys = Vec::with_capacity(n);
        let mut vals = Vec::with_capacity(n);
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
            if sender.fract() == 0.0 && (0.0..=f64::from(0x1FFF_FFFF_u32)).contains(&sender) {
                keys.push(key.clone());
                vals.push(sender);
            }
        }
        frame.sources = if vals.len() == n && n > 0 {
            Values {
                keys: frame.values.keys.clone(),
                vals: vals.into_boxed_slice(),
            }
        } else {
            Values::from_sorted_interned(keys, vals)
        };
    }
}

/// A single frame serialized in version-3 compact array form:
/// `[dt_ms, schema_id, vals, missing_idx, speed_age_ms, ages_ms, precise, ecu_changes]`,
/// omitting trailing default fields when empty/`None`/`false`.
pub(super) struct CompactFrameOut<'a> {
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

pub(super) struct FramesV3Out<'a> {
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
}

pub(super) struct CompactFrameRaw {
    dt_ms: u64,
    schema_id: usize,
    vals: Vec<Option<f64>>,
    missing_idx: Vec<usize>,
    speed_age_ms: Option<u64>,
    ages_ms: Vec<u64>,
    precise: bool,
    ecu_changes: Vec<(usize, f64)>,
}

pub(super) enum FrameWire {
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

pub(super) enum RawFrames {
    Empty,
    Objects(Vec<Frame>),
    Compact(Vec<CompactFrameRaw>),
}

pub(super) fn validate_object_frame<E: serde::de::Error>(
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
        let mut kept_keys = Vec::with_capacity(frame.sources.len());
        let mut kept_vals = Vec::with_capacity(frame.sources.len());
        for (key, &id) in frame.sources.keys.iter().zip(frame.sources.vals.iter()) {
            if kept_sender(&frame.values, key, id) {
                kept_keys.push(key.clone());
                kept_vals.push(id);
            }
        }
        frame.sources = Values::from_sorted_interned(kept_keys, kept_vals);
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

pub(super) fn deserialize_raw_frames<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<RawFrames, D::Error> {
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
                        validate_object_frame(
                            &mut frame,
                            list,
                            &mut sets,
                            &mut keys,
                            &mut samples,
                        )?;
                        list.push(frame);
                    }
                    FrameWire::Compact(cf) => {
                        if objects.is_some() {
                            return Err(S::Error::custom("mixed frame formats in recording"));
                        }
                        let list = compact.get_or_insert_with(Vec::new);
                        samples = samples
                            .saturating_add(cf.vals.len())
                            .saturating_add(cf.missing_idx.len())
                            .saturating_add(cf.ecu_changes.len());
                        if list.len() >= MAX_SESSION_FRAMES || samples > MAX_SESSION_VALUES {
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

/// A recording as read from a file, before [`expand_sources`].
#[derive(Deserialize)]
pub(super) struct SessionRaw {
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
}

pub(super) fn expand_compact_frames(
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
        let is_canonical =
            schema.iter().all(|k| is_param_name(k)) && schema.windows(2).all(|w| w[0] < w[1]);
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

        let sources = if cf.ecu_changes.is_empty() {
            Values::default()
        } else {
            let mut src_entries = Vec::with_capacity(cf.ecu_changes.len());
            for (col_idx, sender) in cf.ecu_changes {
                let key = schema
                    .get(col_idx)
                    .ok_or_else(|| "invalid source column index".to_string())?;
                if kept_sender(&values, key, sender) {
                    src_entries.push((key.as_str(), sender));
                }
            }
            src_entries.into_iter().collect()
        };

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
        })
    }
}

impl Session {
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
        }
    }

    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }
}
