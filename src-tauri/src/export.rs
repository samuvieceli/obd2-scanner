//! Saving and reading recording files: export checks, JSON/CSV writing, excerpts and plain file saves.

use crate::*;

/// Saves the last recording. `format`: `csv`, `csv_br` or `json`.
pub(crate) fn check_not_demo_export(state: &AppState) -> CmdResult<()> {
    if state.is_demo() {
        return Err(CmdError::other(
            "demo_artifact",
            "exports unavailable in demo mode",
        ));
    }
    Ok(())
}

pub(crate) fn excerpt_extensions(format: &str) -> CmdResult<&'static [&'static str]> {
    match format {
        "csv" | "csv_br" => Ok(&["csv"]),
        "json" => Ok(&["json"]),
        "md" => Ok(&["md"]),
        _ => Err(CmdError::other("format", "unknown export format")),
    }
}

pub(crate) fn last_recording_for_export(
    state: &AppState,
    recording_id: Option<&str>,
) -> CmdResult<(Option<String>, Arc<Session>, history::HistoryVehicle, bool)> {
    let r = lock_or_err(&state.recorder, "recorder")?;
    let id = r
        .last_capture
        .as_ref()
        .map(|(capture, _, _)| capture.id.clone());
    let vehicle = r
        .last_capture
        .as_ref()
        .map(|(capture, _, _)| capture.vehicle.clone())
        .unwrap_or_default();
    let unsaved = r
        .last_capture
        .as_ref()
        .is_some_and(|(capture, _, _)| capture.vehicle.demo);
    if recording_id.is_some_and(|expected| id.as_deref() != Some(expected)) {
        return Err(CmdError::other("no_recording", "recording changed"));
    }
    let session = r
        .last
        .clone()
        .ok_or_else(|| CmdError::other("no_recording", "nothing recorded yet"))?;
    Ok((id, session, vehicle, unsaved))
}

/// Maximum PNG screenshot/chart payload accepted over IPC (32 MiB).
pub(crate) const MAX_SAVE_IMAGE_BYTES: usize = 32 * 1024 * 1024;
/// Maximum HTML/CSV/JSON text payload accepted over IPC (64 MiB).
pub(crate) const MAX_SAVE_TEXT_BYTES: usize = 64 * 1024 * 1024;

pub(crate) fn validate_ipc_save_size(bytes: usize, max_bytes: usize) -> CmdResult<()> {
    if bytes > max_bytes {
        return Err(CmdError::other(
            "file",
            format!(
                "{} MB (limit {} MB)",
                bytes / 1024 / 1024,
                max_bytes / 1024 / 1024
            ),
        ));
    }
    Ok(())
}

#[derive(Debug)]
pub(crate) struct LastExcerptSource {
    pub(crate) id: Option<String>,
    pub(crate) session: Arc<Session>,
    pub(crate) vehicle: history::HistoryVehicle,
    pub(crate) extensions: &'static [&'static str],
}

pub(crate) fn resolve_last_excerpt_source(
    state: &AppState,
    recording_id: &str,
    start_ms: u64,
    end_ms: u64,
    format: &str,
) -> CmdResult<LastExcerptSource> {
    check_not_demo_export(state)?;
    if start_ms > end_ms {
        return Err(CmdError::other("format", "invalid excerpt range"));
    }
    let extensions = excerpt_extensions(format)?;
    let (id, session, vehicle, unsaved) = last_recording_for_export(state, Some(recording_id))?;
    if history::is_demo_session(&session) {
        return Err(CmdError::other(
            "demo_artifact",
            "exports unavailable in demo mode",
        ));
    }
    if unsaved {
        return Err(CmdError::other("file", "this recording is memory-only"));
    }
    Ok(LastExcerptSource {
        id,
        session,
        vehicle,
        extensions,
    })
}

#[tauri::command]
pub(crate) async fn export_last_excerpt(
    app: AppHandle,
    format: String,
    path: String,
    start_ms: u64,
    end_ms: u64,
    preserve_clock: bool,
    recording_id: String,
) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let policy = files::ExportPolicy::capture(&state)?;
    let LastExcerptSource {
        id,
        session,
        vehicle,
        extensions,
    } = resolve_last_excerpt_source(&state, &recording_id, start_ms, end_ms, &format)?;
    let path = files::write_grant(&state, &path, extensions)?;

    let portuguese = state.portuguese();
    let _pin = id
        .as_deref()
        .map(|source_id| state.protected_sources.hold_owned(source_id));
    blocking(move || {
        let _pin = _pin;
        let state = app.state::<AppState>();
        let sliced = session.slice(start_ms, end_ms, preserve_clock);
        write_excerpt(
            &state, &sliced, &vehicle, &format, &path, policy, portuguese,
        )?;
        debug::saved("recording_excerpt_export", &path);
        if let Some(id) = id {
            history::keep_exported_recording(&state, &id)?;
        }
        Ok(())
    })
    .await
}

const UNKNOWN_SOURCE: f64 = -1.0;

/// Header and text-bearing fields of a recording file, sanitized in Private
/// mode without ever materializing the up to 1.5M frames as `serde_json::Value`.
#[derive(Serialize)]
struct SessionHeaderOut<'a> {
    format_version: u32,
    app_version: &'a str,
    started_at_unix_ms: u64,
    adapter: &'a str,
    protocol: &'a str,
    vehicle: &'a VehicleIdentity,
    #[serde(skip_serializing_if = "Option::is_none")]
    fuel_snapshot: Option<&'a obd_core::session::FuelSnapshot>,
    marks: &'a [u64],
    diagnostics: &'a [obd_core::session::Snapshot],
    #[serde(skip_serializing_if = "<[obd_core::session::Event]>::is_empty")]
    events: &'a [obd_core::session::Event],
}

fn is_allowed_key(key: &str) -> bool {
    !obd_ai::privacy::sensitive_key(key)
}

fn allowed_entries<'a>(
    values: &'a obd_core::session::Values,
) -> impl Iterator<Item = (usize, &'a str, f64)> + 'a {
    values
        .iter()
        .enumerate()
        .filter(|(_, (key, _))| is_allowed_key(key))
        .map(|(raw_idx, (key, &val))| (raw_idx, key, val))
}

fn allowed_keys<'a>(values: &'a obd_core::session::Values) -> impl Iterator<Item = &'a str> + 'a {
    allowed_entries(values).map(|(_, key, _)| key)
}

fn session_header_value(session: &Session) -> serde_json::Result<serde_json::Value> {
    serde_json::to_value(SessionHeaderOut {
        format_version: obd_core::session::FORMAT_VERSION,
        app_version: &session.app_version,
        started_at_unix_ms: session.started_at_unix_ms,
        adapter: &session.adapter,
        protocol: &session.protocol,
        vehicle: &session.vehicle,
        fuel_snapshot: session.fuel_snapshot.as_ref(),
        marks: &session.marks,
        diagnostics: &session.diagnostics,
        events: &session.events,
    })
}

fn build_export_filter_with_users<I, S>(
    header: &serde_json::Value,
    vehicle: &history::HistoryVehicle,
    privacy: obd_ai::Privacy,
    portuguese: bool,
    os_users: I,
) -> obd_ai::privacy::Filter
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut filter =
        obd_ai::privacy::Filter::new(privacy, std::iter::empty::<&str>()).in_language(portuguese);
    for user in os_users {
        filter.add_name(user.as_ref());
    }
    if let Some(profile) = vehicle.profile_name.as_deref() {
        filter.add_name(profile);
    }
    for previous in &vehicle.previous_profile_names {
        filter.add_name(previous);
    }
    if let Some(vin) = &vehicle.vin {
        filter.add_vin(vin);
    }
    filter.learn(header);
    filter
}

fn build_export_filter(
    header: &serde_json::Value,
    vehicle: &history::HistoryVehicle,
    privacy: obd_ai::Privacy,
    portuguese: bool,
) -> obd_ai::privacy::Filter {
    build_export_filter_with_users(
        header,
        vehicle,
        privacy,
        portuguese,
        ["USERNAME", "USER"]
            .into_iter()
            .filter_map(|k| std::env::var(k).ok()),
    )
}

struct CompactFrameStream<'a> {
    dt_ms: u64,
    schema_id: usize,
    vals: &'a [f64],
    missing_idx: &'a [usize],
    speed_age_ms: Option<u64>,
    ages_ms: &'a [u64],
    precise: bool,
    ecu_changes: &'a [(usize, f64)],
}

impl Serialize for CompactFrameStream<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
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

struct FramesV3Stream<'a> {
    frames: &'a [obd_core::session::Frame],
    schemas: &'a [Vec<&'a str>],
    schema_by_keys: &'a std::collections::HashMap<Vec<&'a str>, usize>,
    missing_by_name: &'a std::collections::HashMap<&'a str, usize>,
}

impl Serialize for FramesV3Stream<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut last_ecu: std::collections::HashMap<&str, f64> = std::collections::HashMap::new();
        let mut prev_t_ms: u64 = 0;
        let mut last_schema_id: Option<usize> = None;
        let mut key_buf: Vec<&str> = Vec::new();
        let mut vals_buf: Vec<f64> = Vec::new();
        let mut ages_buf: Vec<u64> = Vec::new();
        let mut missing_buf: Vec<usize> = Vec::new();
        let mut ecu_buf: Vec<(usize, f64)> = Vec::new();

        let mut seq = s.serialize_seq(Some(self.frames.len()))?;
        for f in self.frames {
            let dt_ms = f.t_ms.saturating_sub(prev_t_ms);
            prev_t_ms = f.t_ms;

            let schema_id = if let Some(id) = last_schema_id
                && self.schemas[id].iter().copied().eq(allowed_keys(&f.values))
            {
                id
            } else {
                key_buf.clear();
                key_buf.extend(allowed_keys(&f.values));
                let id = self.schema_by_keys[&key_buf];
                last_schema_id = Some(id);
                id
            };

            missing_buf.clear();
            for m in &f.missing {
                let m_str = m.as_str();
                if is_allowed_key(m_str)
                    && let Some(&idx) = self.missing_by_name.get(m_str)
                {
                    missing_buf.push(idx);
                }
            }

            vals_buf.clear();
            ages_buf.clear();
            ecu_buf.clear();
            let has_ages = !f.sample_ages_ms.is_empty() && f.sample_ages_ms.len() == f.values.len();
            for (col_idx, (raw_idx, key, val)) in allowed_entries(&f.values).enumerate() {
                vals_buf.push(val);
                if has_ages {
                    ages_buf.push(f.sample_ages_ms[raw_idx]);
                }
                let now = f.sources.get(key).copied().unwrap_or(UNKNOWN_SOURCE);
                let before = last_ecu.get(key).copied().unwrap_or(UNKNOWN_SOURCE);
                if now != before {
                    ecu_buf.push((col_idx, now));
                    last_ecu.insert(key, now);
                }
            }

            seq.serialize_element(&CompactFrameStream {
                dt_ms,
                schema_id,
                vals: &vals_buf,
                missing_idx: &missing_buf,
                speed_age_ms: f.speed_age_ms,
                ages_ms: &ages_buf,
                precise: f.precise,
                ecu_changes: &ecu_buf,
            })?;
        }
        seq.end()
    }
}

struct PrivateSessionOut<'a> {
    header: &'a serde_json::Map<String, serde_json::Value>,
    pids: &'a [PidMeta],
    schemas: &'a [Vec<&'a str>],
    missing_keys: &'a [&'a str],
    frames: FramesV3Stream<'a>,
}

impl Serialize for PrivateSessionOut<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let extra = 3 + usize::from(!self.missing_keys.is_empty());
        let mut map = s.serialize_map(Some(self.header.len() + extra))?;
        for (k, v) in self.header {
            map.serialize_entry(k, v)?;
        }
        map.serialize_entry("pids", self.pids)?;
        map.serialize_entry("schemas", self.schemas)?;
        if !self.missing_keys.is_empty() {
            map.serialize_entry("missing_keys", self.missing_keys)?;
        }
        map.serialize_entry("frames", &self.frames)?;
        map.end()
    }
}

/// Streams a recording file (`.json`) under the privacy switch (P19) directly
/// to `out`: only metadata/text-bearing fields pass through the privacy filter
/// while `frames` (numbers and booleans only in v3 compact format) stream
/// directly without building a `serde_json::Value` DOM.
pub(crate) fn write_private_recording_json(
    session: &Session,
    vehicle: &history::HistoryVehicle,
    privacy: obd_ai::Privacy,
    portuguese: bool,
    out: &mut impl std::io::Write,
) -> serde_json::Result<()> {
    if privacy == obd_ai::Privacy::Full {
        return serde_json::to_writer(out, &session.file());
    }
    let mut header = session_header_value(session)?;
    let filter = build_export_filter(&header, vehicle, privacy, portuguese);
    filter.apply(&mut header);

    let filtered_pids: Vec<PidMeta> = session
        .pids
        .iter()
        .filter(|p| is_allowed_key(&p.key))
        .map(|p| {
            let mut clean = p.clone();
            clean.unit = filter.text(&p.unit);
            clean
        })
        .collect();

    let mut schemas: Vec<Vec<&str>> = Vec::new();
    let mut schema_by_keys: std::collections::HashMap<Vec<&str>, usize> =
        std::collections::HashMap::new();
    let mut missing_keys: Vec<&str> = Vec::new();
    let mut missing_by_name: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::new();
    let mut last_schema_id: Option<usize> = None;

    for f in &session.frames {
        let same_as_last = last_schema_id
            .is_some_and(|id| schemas[id].iter().copied().eq(allowed_keys(&f.values)));
        if !same_as_last {
            let keys: Vec<&str> = allowed_keys(&f.values).collect();
            let id = if let Some(&id) = schema_by_keys.get(&keys) {
                id
            } else {
                let id = schemas.len();
                schemas.push(keys.clone());
                schema_by_keys.insert(keys, id);
                id
            };
            last_schema_id = Some(id);
        }
        for m in &f.missing {
            let m_str = m.as_str();
            if !is_allowed_key(m_str) {
                continue;
            }
            if !missing_by_name.contains_key(m_str) {
                let id = missing_keys.len();
                missing_keys.push(m_str);
                missing_by_name.insert(m_str, id);
            }
        }
    }

    let empty = serde_json::Map::new();
    let header_map = header.as_object().unwrap_or(&empty);
    let stream = PrivateSessionOut {
        header: header_map,
        pids: &filtered_pids,
        schemas: &schemas,
        missing_keys: &missing_keys,
        frames: FramesV3Stream {
            frames: &session.frames,
            schemas: &schemas,
            schema_by_keys: &schema_by_keys,
            missing_by_name: &missing_by_name,
        },
    };
    serde_json::to_writer(out, &stream)
}

#[cfg(test)]
pub(crate) fn recording_json(
    session: &Session,
    vehicle: &history::HistoryVehicle,
    privacy: obd_ai::Privacy,
    portuguese: bool,
) -> serde_json::Result<serde_json::Value> {
    let mut buf = Vec::new();
    write_private_recording_json(session, vehicle, privacy, portuguese, &mut buf)?;
    serde_json::from_slice(&buf)
}

fn write_csv_recording(
    state: &AppState,
    session: &Session,
    style: CsvStyle,
    path: &std::path::Path,
    vehicle: &history::HistoryVehicle,
    policy: files::ExportPolicy,
    portuguese: bool,
) -> CmdResult<()> {
    let privacy = policy.expected_privacy;
    if privacy == obd_ai::Privacy::Full {
        return policy
            .write(state, path, |out| session.write_csv(style, true, out))
            .map_err(|e| CmdError::other("file", e));
    }
    let header = session_header_value(session).map_err(|e| CmdError::other("file", e))?;
    let filter = build_export_filter(&header, vehicle, privacy, portuguese);
    policy
        .write(state, path, |out| {
            session.write_csv_filtered(
                style,
                true,
                |key, unit| is_allowed_key(key).then(|| filter.text(unit)),
                out,
            )
        })
        .map_err(|e| CmdError::other("file", e))
}

pub(crate) fn write_recording(
    state: &AppState,
    session: &Session,
    format: &str,
    path: &std::path::Path,
    vehicle: &history::HistoryVehicle,
    policy: files::ExportPolicy,
    portuguese: bool,
) -> CmdResult<()> {
    let privacy = policy.expected_privacy;
    match format {
        "csv" => write_csv_recording(
            state,
            session,
            CsvStyle::Standard,
            path,
            vehicle,
            policy,
            portuguese,
        ),
        "csv_br" => write_csv_recording(
            state,
            session,
            CsvStyle::ExcelBr,
            path,
            vehicle,
            policy,
            portuguese,
        ),
        "json" if privacy == obd_ai::Privacy::Full => policy
            .write(state, path, |out| {
                serde_json::to_writer(&mut *out, &session.file()).map_err(std::io::Error::other)
            })
            .map_err(|e| CmdError::other("file", e)),
        "json" => policy
            .write(state, path, |out| {
                write_private_recording_json(session, vehicle, privacy, portuguese, &mut *out)
                    .map_err(std::io::Error::other)
            })
            .map_err(|e| CmdError::other("file", e)),
        other => Err(CmdError::other("format", format!("unknown format {other}"))),
    }
}

pub(crate) fn write_excerpt(
    state: &AppState,
    session: &Session,
    vehicle: &history::HistoryVehicle,
    format: &str,
    path: &std::path::Path,
    policy: files::ExportPolicy,
    portuguese: bool,
) -> CmdResult<()> {
    let privacy = policy.expected_privacy;
    if format == "md" {
        let export = analysis_export::Export {
            vehicle,
            session: Some(session),
            report: None,
            annotations: &[],
            debug: None,
            debug_jsonl: None,
            privacy,
            portuguese,
        };
        return policy
            .write(state, path, |out| {
                export
                    .write(out)
                    .map_err(|e| std::io::Error::other(e.message))
            })
            .map_err(|e| CmdError::other("file", e));
    }
    write_recording(state, session, format, path, vehicle, policy, portuguese)
}

/// Biggest recording file opened (about 20 h of a busy recording): a bigger
/// one would freeze the window and use gigabytes of memory.
pub(crate) const MAX_RECORDING_BYTES: u64 = 500 * 1024 * 1024;

/// A file written by a newer version may carry things this one would drop
/// silently: refuse it with a clear reason instead.
pub(crate) fn check_format_version(session: &Session) -> CmdResult<()> {
    if session.format_version > obd_core::session::FORMAT_VERSION {
        return Err(CmdError::other(
            "file_damaged",
            format!(
                "created by a newer version of the program (file format {})",
                session.format_version
            ),
        ));
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn recording_file_identity(
    state: State<'_, AppState>,
    path: String,
) -> CmdResult<RecordingFileIdentity> {
    let path = files::inspect_recording_grant(&state, &path)?;
    blocking(move || read_recording_identity(&path)).await
}

fn read_recording_identity(path: &std::path::Path) -> CmdResult<RecordingFileIdentity> {
    use std::io::Read;

    #[derive(Deserialize)]
    struct Header {
        adapter: String,
        #[serde(default)]
        vehicle: VehicleIdentity,
    }

    let text = path
        .to_str()
        .ok_or_else(|| CmdError::other("file_type", "unreadable file name"))?;
    let path = files::local_file(text, &["json"])?;
    files::verify_target(&path, false)?;
    let file = std::fs::File::open(&path).map_err(|e| CmdError::other("file", e))?;
    let metadata = file.metadata().map_err(|e| CmdError::other("file", e))?;
    if !metadata.is_file() {
        return Err(CmdError::other(
            "file_type",
            "recording must be a regular file",
        ));
    }
    let size = metadata.len();
    if size > MAX_RECORDING_BYTES {
        return Err(CmdError::other(
            "file",
            format!("{} MB (limit 500 MB)", size / 1024 / 1024),
        ));
    }
    // Fast path: read the first 64 KiB (where SessionFile writes adapter & vehicle).
    // Falls back to full `read_recording_json` if fields are reordered or larger.
    let mut prefix = Vec::with_capacity(64 * 1024);
    file.take(64 * 1024)
        .read_to_end(&mut prefix)
        .map_err(|e| CmdError::other("file", e))?;
    if let Some(identity) = parse_header_prefix(&prefix) {
        return Ok(identity);
    }
    let header: Header = read_recording_json(&path)?;
    Ok(RecordingFileIdentity {
        adapter: header.adapter,
        vin: header.vehicle.vin,
    })
}

fn parse_header_prefix(bytes: &[u8]) -> Option<RecordingFileIdentity> {
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i) != Some(&b'{') {
        return None;
    }
    i += 1;
    let mut adapter: Option<String> = None;
    let mut vehicle: Option<VehicleIdentity> = None;
    loop {
        i = skip_ws(bytes, i);
        match bytes.get(i)? {
            b'}' => break,
            b',' => {
                i += 1;
                continue;
            }
            b'"' => {}
            _ => return None,
        }
        let key_end = find_json_string_end(bytes, i)?;
        let key = serde_json::from_slice::<String>(&bytes[i..=key_end]).ok()?;
        i = skip_ws(bytes, key_end + 1);
        if bytes.get(i) != Some(&b':') {
            return None;
        }
        i = skip_ws(bytes, i + 1);
        let val_end = find_json_value_end(bytes, i)?;
        let val_slice = &bytes[i..val_end];
        match key.as_str() {
            "adapter" => adapter = Some(serde_json::from_slice(val_slice).ok()?),
            "vehicle" => vehicle = Some(serde_json::from_slice(val_slice).ok()?),
            _ => {}
        }
        if let (Some(adapter), Some(vehicle)) = (&adapter, &vehicle) {
            return Some(RecordingFileIdentity {
                adapter: adapter.clone(),
                vin: vehicle.vin.clone(),
            });
        }
        i = val_end;
    }
    adapter.map(|adapter| RecordingFileIdentity {
        adapter,
        vin: vehicle.and_then(|v| v.vin),
    })
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

fn find_json_string_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 1;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if b == b'"' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_json_value_end(bytes: &[u8], start: usize) -> Option<usize> {
    let first = *bytes.get(start)?;
    if first == b'"' {
        return find_json_string_end(bytes, start).map(|e| e + 1);
    }
    if first == b'{' || first == b'[' {
        let mut i = start;
        let mut depth = 0usize;
        let mut in_str = false;
        let mut escaped = false;
        while i < bytes.len() {
            let b = bytes[i];
            if in_str {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_str = false;
                }
            } else {
                match b {
                    b'"' => in_str = true,
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth = depth.checked_sub(1)?;
                        if depth == 0 {
                            return Some(i + 1);
                        }
                    }
                    _ => {}
                }
            }
            i += 1;
        }
        return None;
    }
    let mut i = start;
    while i < bytes.len() && !matches!(bytes[i], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
    {
        i += 1;
    }
    (i > start).then_some(i)
}

#[derive(Debug, Serialize)]
pub(crate) struct RecordingFileIdentity {
    adapter: String,
    vin: Option<String>,
}

pub(crate) fn read_recording_json<T: serde::de::DeserializeOwned>(
    path: &std::path::Path,
) -> CmdResult<T> {
    use std::io::Read;
    let text = path
        .to_str()
        .ok_or_else(|| CmdError::other("file_type", "unreadable file name"))?;
    let path = files::local_file(text, &["json"])?;
    files::verify_target(&path, false)?;
    let file = std::fs::File::open(path).map_err(|e| CmdError::other("file", e))?;
    let metadata = file.metadata().map_err(|e| CmdError::other("file", e))?;
    if !metadata.is_file() {
        return Err(CmdError::other(
            "file_type",
            "recording must be a regular file",
        ));
    }
    let size = metadata.len();
    if size > MAX_RECORDING_BYTES {
        return Err(CmdError::other(
            "file",
            format!("{} MB (limit 500 MB)", size / 1024 / 1024),
        ));
    }
    let mut reader = std::io::BufReader::new(file.take(MAX_RECORDING_BYTES + 1));
    let result =
        serde_json::from_reader(&mut reader).map_err(|e| CmdError::other("file_damaged", e))?;
    if reader.get_ref().limit() == 0 {
        return Err(CmdError::other("file", "recording exceeds 500 MB"));
    }
    Ok(result)
}

pub(crate) fn read_session(path: &std::path::Path) -> CmdResult<Session> {
    let session = read_recording_json(path)?;
    check_format_version(&session)?;
    Ok(session)
}

/// Interprets a window of recorded frames (used while replaying a recording,
/// when there is no live worker computing findings).
#[tauri::command]
pub(crate) async fn interpret_frames(
    frames: Vec<obd_core::session::Frame>,
) -> CmdResult<Vec<obd_core::interpret::Finding>> {
    if frames.len() > 4096 || frames.iter().map(|f| f.values.len()).sum::<usize>() > 65_536 {
        return Err(CmdError::other(
            "file",
            "too many readings in the interpretation window",
        ));
    }
    blocking(move || {
        let mut interpreter = obd_core::interpret::Interpreter::new();
        for f in &frames {
            interpreter.push_frame(f);
        }
        Ok(interpreter.evaluate())
    })
    .await
}

pub(crate) fn prepare_save(
    state: &AppState,
    path: &str,
    extensions: &[&str],
) -> CmdResult<std::path::PathBuf> {
    check_not_demo_export(state)?;
    files::write_grant(state, path, extensions)
}

/// Saves bytes produced by the UI (PNG charts and images of the screens).
#[tauri::command]
pub(crate) async fn save_file(
    app: AppHandle,
    policy: files::ExportPolicy,
    state: State<'_, AppState>,
    path: String,
    data: Vec<u8>,
) -> CmdResult<()> {
    validate_ipc_save_size(data.len(), MAX_SAVE_IMAGE_BYTES)?;
    let path = prepare_save(&state, &path, &["png"])?;
    blocking(move || {
        policy
            .write(&app.state::<AppState>(), &path, |out| {
                std::io::Write::write_all(out, &data)
            })
            .map_err(|e| CmdError::other("file", e))?;
        debug::saved("image", &path);
        Ok(())
    })
    .await
}

/// Saves text produced by the UI (HTML report, trip CSV).
#[tauri::command]
pub(crate) async fn save_text(
    app: AppHandle,
    policy: files::ExportPolicy,
    state: State<'_, AppState>,
    path: String,
    text: String,
) -> CmdResult<()> {
    validate_ipc_save_size(text.len(), MAX_SAVE_TEXT_BYTES)?;
    let path = prepare_save(&state, &path, &["html", "csv", "json"])?;
    blocking(move || {
        policy
            .write(&app.state::<AppState>(), &path, |out| {
                std::io::Write::write_all(out, text.as_bytes())
            })
            .map_err(|e| CmdError::other("file", e))?;
        debug::saved("text", &path);
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use obd_core::session::{Event, Frame, FuelSnapshot, LinkStats, Snapshot};

    #[test]
    fn streaming_private_json_matches_dom_filter_parity_and_preserves_all_frames() {
        let vin = "9BGKS48U0NG123456";
        let profile = "Carro do Samuel";
        let ecm = 2016.0_f64;
        let tcm = 2017.0_f64;
        let session = Session {
            format_version: obd_core::session::FORMAT_VERSION,
            app_version: "1.2.3".into(),
            started_at_unix_ms: 1_764_000_000_000,
            adapter: format!("ELM327 ({profile})"),
            protocol: "ISO 15765-4".into(),
            vehicle: VehicleIdentity {
                vin: Some(vin.into()),
                calibration_id: Some("CAL12345".into()),
                ecu_name: Some("ECM".into()),
                ..Default::default()
            },
            pids: vec![
                PidMeta {
                    key: "rpm".into(),
                    pid: 0x0C,
                    unit: "rpm".into(),
                    min: 0.0,
                    max: 8000.0,
                    category: obd_core::pid::PidCategory::Engine,
                },
                PidMeta {
                    key: "speed".into(),
                    pid: 0x0D,
                    unit: "km/h".into(),
                    min: 0.0,
                    max: 255.0,
                    category: obd_core::pid::PidCategory::Vehicle,
                },
            ],
            fuel_snapshot: Some(FuelSnapshot {
                fuel: "gasoline".into(),
                fuel_region: "BR".into(),
                displacement_l: Some(1.0),
                volumetric_eff: Some(0.85),
                turbo: Some(true),
                allow_map: Some(true),
                maf_factor: 1.0,
                maf_calibrated: false,
                map_calibrated: false,
            }),
            frames: vec![
                Frame {
                    t_ms: 0,
                    values: [("rpm", 800.0), ("speed", 0.0)].into(),
                    speed_age_ms: Some(5),
                    sample_ages_ms: [12, 5].into(),
                    precise: true,
                    sources: [("rpm", ecm), ("speed", ecm)].into(),
                    ..Default::default()
                },
                Frame {
                    t_ms: 250,
                    values: [("rpm", 1500.0), ("speed", 22.5)].into(),
                    sources: [("rpm", ecm), ("speed", tcm)].into(),
                    ..Default::default()
                },
                Frame {
                    t_ms: 500,
                    values: [("rpm", 1800.0)].into(),
                    missing: ["speed".into(), "maf".into()].into(),
                    ..Default::default()
                },
                Frame {
                    t_ms: 750,
                    values: [("rpm", 1900.0), ("speed", 35.0)].into(),
                    sources: [("rpm", ecm), ("speed", ecm)].into(),
                    ..Default::default()
                },
            ],
            marks: vec![250, 500],
            diagnostics: vec![Snapshot {
                t_ms: 0,
                vehicle: Some(serde_json::json!({
                    "identity": { "vin": vin },
                    "vinInfo": { "vin": vin, "serial": "123456", "manufacturer": "Chevrolet" }
                })),
                link_stats: Some(LinkStats {
                    rate_hz: 4.0,
                    ok_cycles: 4,
                    ..Default::default()
                }),
                ..Default::default()
            }],
            events: vec![Event {
                t_ms: 250,
                kind: "manual".into(),
                code: format!("nota {vin} {profile}"),
                performance: None,
            }],
        };
        let vehicle = history::HistoryVehicle {
            vin: Some(vin.into()),
            profile_name: Some(profile.into()),
            ..Default::default()
        };

        for portuguese in [true, false] {
            // Reference DOM-filtered value (legacy algorithm).
            let mut reference = serde_json::to_value(session.file()).unwrap();
            let mut filter = obd_ai::privacy::Filter::new(
                obd_ai::Privacy::Private,
                ["USERNAME", "USER"]
                    .into_iter()
                    .filter_map(|k| std::env::var(k).ok())
                    .chain(vehicle.profile_name.iter().cloned()),
            )
            .in_language(portuguese);
            filter.add_vin(vin);
            filter.learn(&reference);
            let kept: Vec<(&str, serde_json::Value)> = ["pids", "schemas", "missing_keys"]
                .into_iter()
                .filter_map(|k| reference.as_object_mut()?.remove(k).map(|v| (k, v)))
                .collect();
            filter.apply(&mut reference);
            if let Some(map) = reference.as_object_mut() {
                for (k, v) in kept {
                    map.insert(k.to_owned(), v);
                }
            }

            // Streaming implementation.
            let mut buf = Vec::new();
            write_private_recording_json(
                &session,
                &vehicle,
                obd_ai::Privacy::Private,
                portuguese,
                &mut buf,
            )
            .unwrap();
            let streamed_str = String::from_utf8(buf).unwrap();
            let streamed_val: serde_json::Value = serde_json::from_str(&streamed_str).unwrap();

            assert_eq!(streamed_val, reference);
            assert!(!streamed_str.contains(vin));
            assert!(!streamed_str.contains("NG123456"));
            assert!(!streamed_str.contains(profile));
            let expected_marker = if portuguese {
                obd_ai::privacy::HIDDEN
            } else {
                obd_ai::privacy::HIDDEN_EN
            };
            assert!(streamed_str.contains(expected_marker));

            let reopened = Session::from_json(&streamed_str).unwrap();
            assert_eq!(reopened.frames, session.frames);
            assert_eq!(reopened.marks, session.marks);
            assert_eq!(reopened.vehicle.vin, None);
            assert_eq!(reopened.pids.len(), 2);
        }
    }

    #[test]
    fn private_json_filters_sensitive_columns_and_preserves_alignment_on_roundtrip() {
        let vin = "9BGKS48U0NG123456";
        let profile = "PerfilAzul";
        let previous = "CarroVerde";
        let ecm = 2016.0_f64;
        let tcm = 2017.0_f64;
        let abs = 2018.0_f64;
        let sync = 2000.0_f64;

        let session = Session {
            format_version: obd_core::session::FORMAT_VERSION,
            app_version: "0.9.0-beta".into(),
            started_at_unix_ms: 1_764_000_000_000,
            adapter: format!("ELM327 ({profile})"),
            protocol: "ISO 15765-4".into(),
            vehicle: VehicleIdentity {
                vin: Some(vin.into()),
                calibration_id: Some("CAL12345".into()),
                ecu_name: Some("ECM".into()),
                ..Default::default()
            },
            pids: vec![
                PidMeta {
                    key: "coolant_temp".into(),
                    pid: 0x05,
                    unit: "°C".into(),
                    min: -40.0,
                    max: 215.0,
                    category: obd_core::pid::PidCategory::Engine,
                },
                PidMeta {
                    key: "latitude_deg".into(),
                    pid: 0x00,
                    unit: "deg".into(),
                    min: -90.0,
                    max: 90.0,
                    category: obd_core::pid::PidCategory::Vehicle,
                },
                PidMeta {
                    key: "mfr_ranger_sync_gps_altitude".into(),
                    pid: 0x00,
                    unit: "m".into(),
                    min: 0.0,
                    max: 65535.0,
                    category: obd_core::pid::PidCategory::Engine,
                },
                PidMeta {
                    key: "rpm".into(),
                    pid: 0x0C,
                    unit: "rpm".into(),
                    min: 0.0,
                    max: 8000.0,
                    category: obd_core::pid::PidCategory::Engine,
                },
                PidMeta {
                    key: "speed".into(),
                    pid: 0x0D,
                    unit: format!("km/h ({profile})"),
                    min: 0.0,
                    max: 255.0,
                    category: obd_core::pid::PidCategory::Vehicle,
                },
            ],
            frames: vec![
                // Frame 0: sensitive key in the MIDDLE, ages + sources + mixed missing.
                Frame {
                    t_ms: 0,
                    values: [
                        ("coolant_temp", 82.0),
                        ("latitude_deg", -23.5505),
                        ("rpm", 900.0),
                    ]
                    .into(),
                    missing: ["mfr_ranger_sync_gps_altitude".into(), "speed".into()].into(),
                    speed_age_ms: Some(7),
                    sample_ages_ms: [11, 22, 33].into(),
                    precise: true,
                    sources: [("coolant_temp", ecm), ("latitude_deg", sync), ("rpm", tcm)].into(),
                },
                // Frame 1: repeats the same raw schema (tests repeated-schema fast path),
                // changes ECU on rpm, only sensitive key in missing.
                Frame {
                    t_ms: 250,
                    values: [
                        ("coolant_temp", 83.5),
                        ("latitude_deg", -23.5515),
                        ("rpm", 1500.0),
                    ]
                    .into(),
                    missing: ["latitude_deg".into()].into(),
                    speed_age_ms: None,
                    sample_ages_ms: [14, 25, 36].into(),
                    precise: false,
                    sources: [("coolant_temp", ecm), ("latitude_deg", sync), ("rpm", abs)].into(),
                },
                // Frame 2: sensitive key FIRST, NO sample_ages_ms (must stay empty),
                // coolant_temp loses its source while rpm keeps abs.
                Frame {
                    t_ms: 500,
                    values: [
                        ("aaa_vin_code", 1234.0),
                        ("coolant_temp", 84.0),
                        ("rpm", 1750.0),
                    ]
                    .into(),
                    missing: Default::default(),
                    speed_age_ms: None,
                    sample_ages_ms: Default::default(),
                    precise: false,
                    sources: [("aaa_vin_code", sync), ("rpm", abs)].into(),
                },
                // Frame 3: schema changes, sensitive key LAST, ages + sources present.
                Frame {
                    t_ms: 750,
                    values: [("rpm", 2100.0), ("speed", 48.5), ("zzz_gps_track", 99.25)].into(),
                    missing: Default::default(),
                    speed_age_ms: Some(4),
                    sample_ages_ms: [41, 42, 43].into(),
                    precise: true,
                    sources: [("rpm", abs), ("speed", ecm), ("zzz_gps_track", sync)].into(),
                },
                // Frame 4: ONLY sensitive keys, with ages/sources/missing that must all disappear.
                Frame {
                    t_ms: 1000,
                    values: [
                        ("latitude_deg", -23.5599),
                        ("mfr_ranger_sync_gps_altitude", 742.5),
                    ]
                    .into(),
                    missing: ["gps_lon".into()].into(),
                    speed_age_ms: None,
                    sample_ages_ms: [51, 52].into(),
                    precise: false,
                    sources: [
                        ("latitude_deg", sync),
                        ("mfr_ranger_sync_gps_altitude", sync),
                    ]
                    .into(),
                },
                // Frame 5: allowed-only frame matching earlier filtered schema ["coolant_temp", "rpm"],
                // without ages and without sources, with allowed missing key.
                Frame {
                    t_ms: 1250,
                    values: [("coolant_temp", 85.0), ("rpm", 1200.0)].into(),
                    missing: ["maf".into()].into(),
                    speed_age_ms: None,
                    sample_ages_ms: Default::default(),
                    precise: false,
                    sources: Default::default(),
                },
            ],
            marks: vec![250, 1000],
            events: vec![Event {
                t_ms: 500,
                kind: "manual".into(),
                code: format!("evento {vin} {profile} {previous}"),
                performance: None,
            }],
            ..Default::default()
        };
        let vehicle = history::HistoryVehicle {
            vin: Some(vin.into()),
            profile_name: Some(profile.into()),
            previous_profile_names: vec![previous.into()],
            ..Default::default()
        };

        for portuguese in [true, false] {
            let mut buf = Vec::new();
            write_private_recording_json(
                &session,
                &vehicle,
                obd_ai::Privacy::Private,
                portuguese,
                &mut buf,
            )
            .unwrap();
            let raw = String::from_utf8(buf).unwrap();

            for forbidden in [
                "latitude_deg",
                "mfr_ranger_sync_gps_altitude",
                "aaa_vin_code",
                "zzz_gps_track",
                "gps_lon",
                "-23.5505",
                "-23.5515",
                "-23.5599",
                "742.5",
                "99.25",
                vin,
                "NG123456",
                profile,
                previous,
            ] {
                assert!(
                    !raw.contains(forbidden),
                    "private JSON leaked `{forbidden}`: {raw}"
                );
            }

            let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let schemas = val["schemas"].as_array().unwrap();
            // Frames 0, 1, 2, 5 share ["coolant_temp", "rpm"]; Frame 3 is ["rpm", "speed"]; Frame 4 is [].
            assert_eq!(schemas.len(), 3, "unexpected schemas: {schemas:?}");
            assert_eq!(val["missing_keys"], serde_json::json!(["speed", "maf"]));

            let reopened = Session::from_json(&raw).unwrap();
            assert_eq!(reopened.frames.len(), 6);
            assert_eq!(
                reopened.frames.iter().map(|f| f.t_ms).collect::<Vec<_>>(),
                vec![0, 250, 500, 750, 1000, 1250]
            );
            assert_eq!(
                reopened
                    .pids
                    .iter()
                    .map(|p| p.key.as_str())
                    .collect::<Vec<_>>(),
                vec!["coolant_temp", "rpm", "speed"]
            );
            let marker = if portuguese {
                obd_ai::privacy::HIDDEN
            } else {
                obd_ai::privacy::HIDDEN_EN
            };
            assert_eq!(reopened.pids[2].unit, format!("km/h ({marker})"));

            // Frame 0
            let f0 = &reopened.frames[0];
            assert_eq!(f0.values.get("coolant_temp"), Some(&82.0));
            assert_eq!(f0.values.get("rpm"), Some(&900.0));
            assert_eq!(f0.values.len(), 2);
            assert_eq!(f0.sample_ages_ms.as_ref(), &[11, 33]);
            assert_eq!(f0.sources.get("coolant_temp"), Some(&ecm));
            assert_eq!(f0.sources.get("rpm"), Some(&tcm));
            assert_eq!(f0.sources.len(), 2);
            assert_eq!(f0.missing.as_ref(), &["speed".to_string()]);
            assert_eq!(f0.speed_age_ms, Some(7));
            assert!(f0.precise);

            // Frame 1
            let f1 = &reopened.frames[1];
            assert_eq!(f1.values.get("coolant_temp"), Some(&83.5));
            assert_eq!(f1.values.get("rpm"), Some(&1500.0));
            assert_eq!(f1.values.len(), 2);
            assert_eq!(f1.sample_ages_ms.as_ref(), &[14, 36]);
            assert_eq!(f1.sources.get("coolant_temp"), Some(&ecm));
            assert_eq!(f1.sources.get("rpm"), Some(&abs));
            assert!(f1.missing.is_empty());

            // Frame 2: no ages invented; coolant_temp has no source; rpm keeps abs
            let f2 = &reopened.frames[2];
            assert_eq!(f2.values.get("coolant_temp"), Some(&84.0));
            assert_eq!(f2.values.get("rpm"), Some(&1750.0));
            assert!(f2.sample_ages_ms.is_empty());
            assert_eq!(f2.sources.get("coolant_temp"), None);
            assert_eq!(f2.sources.get("rpm"), Some(&abs));

            // Frame 3: rpm + speed
            let f3 = &reopened.frames[3];
            assert_eq!(f3.values.get("rpm"), Some(&2100.0));
            assert_eq!(f3.values.get("speed"), Some(&48.5));
            assert_eq!(f3.values.len(), 2);
            assert_eq!(f3.sample_ages_ms.as_ref(), &[41, 42]);
            assert_eq!(f3.sources.get("rpm"), Some(&abs));
            assert_eq!(f3.sources.get("speed"), Some(&ecm));
            assert_eq!(f3.speed_age_ms, Some(4));
            assert!(f3.precise);

            // Frame 4: only removed keys -> empty values, ages, sources, missing
            let f4 = &reopened.frames[4];
            assert!(f4.values.is_empty());
            assert!(f4.sample_ages_ms.is_empty());
            assert!(f4.sources.is_empty());
            assert!(f4.missing.is_empty());

            // Frame 5: allowed-only, no ages, no sources
            let f5 = &reopened.frames[5];
            assert_eq!(f5.values.get("coolant_temp"), Some(&85.0));
            assert_eq!(f5.values.get("rpm"), Some(&1200.0));
            assert!(f5.sample_ages_ms.is_empty());
            assert!(f5.sources.is_empty());
            assert_eq!(f5.missing.as_ref(), &["maf".to_string()]);
        }

        // Full privacy export must keep everything intact.
        let mut full_buf = Vec::new();
        write_private_recording_json(
            &session,
            &vehicle,
            obd_ai::Privacy::Full,
            true,
            &mut full_buf,
        )
        .unwrap();
        let full_raw = String::from_utf8(full_buf).unwrap();
        assert!(full_raw.contains("latitude_deg"));
        assert!(full_raw.contains("mfr_ranger_sync_gps_altitude"));
        assert!(full_raw.contains(vin));
        assert!(full_raw.contains(profile));
        assert!(full_raw.contains(previous));
        let full_reopened = Session::from_json(&full_raw).unwrap();
        assert_eq!(full_reopened.frames, session.frames);
        assert_eq!(
            full_reopened
                .pids
                .iter()
                .map(|p| (p.key.as_str(), p.unit.as_str()))
                .collect::<Vec<_>>(),
            session
                .pids
                .iter()
                .map(|p| (p.key.as_str(), p.unit.as_str()))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn private_csv_and_excerpt_filter_sensitive_columns_in_both_styles() {
        let dir = std::env::temp_dir().join(format!("obd2-m5-csv-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let profile = "PerfilAzul";
        let previous = "CarroVerde";
        let vin = "9BGKS48U0NG123456";
        let session = Session {
            format_version: obd_core::session::FORMAT_VERSION,
            started_at_unix_ms: 10_000,
            adapter: "ELM327 (USB)".into(),
            vehicle: VehicleIdentity {
                vin: Some(vin.into()),
                ..Default::default()
            },
            pids: vec![
                PidMeta {
                    key: "rpm".into(),
                    pid: 0x0C,
                    unit: "rpm".into(),
                    min: 0.0,
                    max: 8000.0,
                    category: obd_core::pid::PidCategory::Engine,
                },
                PidMeta {
                    key: "mfr_ranger_sync_gps_altitude".into(),
                    pid: 0x00,
                    unit: "m".into(),
                    min: 0.0,
                    max: 65535.0,
                    category: obd_core::pid::PidCategory::Engine,
                },
                PidMeta {
                    key: "coolant_temp".into(),
                    pid: 0x05,
                    unit: format!("°C ({profile} {previous})"),
                    min: -40.0,
                    max: 215.0,
                    category: obd_core::pid::PidCategory::Engine,
                },
            ],
            marks: vec![1_000],
            frames: vec![
                Frame {
                    t_ms: 0,
                    values: [
                        ("coolant_temp", 82.5),
                        ("latitude_deg", -23.55),
                        ("mfr_ranger_sync_gps_altitude", 742.5),
                        ("rpm", 900.0),
                    ]
                    .into(),
                    ..Default::default()
                },
                Frame {
                    t_ms: 1_000,
                    values: [
                        ("coolant_temp", 83.25),
                        ("latitude_deg", -23.56),
                        ("mfr_ranger_sync_gps_altitude", 743.25),
                        ("rpm", 1500.0),
                    ]
                    .into(),
                    ..Default::default()
                },
                Frame {
                    t_ms: 2_000,
                    values: [
                        ("latitude_deg", -23.57),
                        ("mfr_ranger_sync_gps_altitude", 744.0),
                    ]
                    .into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let vehicle = history::HistoryVehicle {
            vin: Some(vin.into()),
            profile_name: Some(profile.into()),
            previous_profile_names: vec![previous.into()],
            ..Default::default()
        };

        for (format, sep, expected_header, expected_row0) in [
            (
                "csv",
                ",",
                "time_s,rpm (rpm),coolant_temp (°C ([oculto] [oculto])),mark",
                "0,900,82.5,",
            ),
            (
                "csv_br",
                ";",
                "time_s;rpm (rpm);coolant_temp (°C ([oculto] [oculto]));mark",
                "0;900;82,5;",
            ),
        ] {
            // Full recording - Private
            let priv_path = dir.join(format!("private-{format}.csv"));
            write_recording(
                &AppState::default(),
                &session,
                format,
                &priv_path,
                &vehicle,
                crate::files::ExportPolicy::initial(obd_ai::Privacy::Private),
                true,
            )
            .unwrap();
            let priv_csv = std::fs::read_to_string(&priv_path).unwrap();
            let priv_body = priv_csv.strip_prefix('\u{FEFF}').unwrap();
            for forbidden in [
                "latitude_deg",
                "mfr_ranger_sync_gps_altitude",
                "-23.55",
                "-23,55",
                "742.5",
                "742,5",
                profile,
                previous,
            ] {
                assert!(
                    !priv_body.contains(forbidden),
                    "private {format} leaked `{forbidden}`:\n{priv_body}"
                );
            }
            let lines: Vec<&str> = priv_body.lines().collect();
            assert_eq!(lines[0], expected_header);
            assert_eq!(lines[1], expected_row0);
            // Frame 2 had only sensitive keys -> empty allowed cells, time_s still emitted.
            assert_eq!(lines[3], format!("2{sep}{sep}{sep}"));

            // Excerpt - Private
            let sliced = session.slice(1_000, 2_000, true);
            let excerpt_path = dir.join(format!("excerpt-private-{format}.csv"));
            write_excerpt(
                &AppState::default(),
                &sliced,
                &vehicle,
                format,
                &excerpt_path,
                crate::files::ExportPolicy::initial(obd_ai::Privacy::Private),
                true,
            )
            .unwrap();
            let exc_csv = std::fs::read_to_string(&excerpt_path).unwrap();
            assert!(!exc_csv.contains("latitude_deg"));
            assert!(!exc_csv.contains("mfr_ranger_sync_gps_altitude"));
            assert!(!exc_csv.contains(profile));
            assert!(!exc_csv.contains(previous));
            assert!(exc_csv.contains("1500"));

            // Full recording - Full privacy keeps all columns
            let full_path = dir.join(format!("full-{format}.csv"));
            write_recording(
                &AppState {
                    privacy: std::sync::Mutex::new(obd_ai::Privacy::Full),
                    ..Default::default()
                },
                &session,
                format,
                &full_path,
                &vehicle,
                crate::files::ExportPolicy::initial(obd_ai::Privacy::Full),
                true,
            )
            .unwrap();
            let full_csv = std::fs::read_to_string(&full_path).unwrap();
            assert!(full_csv.contains("latitude_deg"));
            assert!(full_csv.contains("mfr_ranger_sync_gps_altitude"));
            assert!(full_csv.contains(profile));
            assert!(full_csv.contains(previous));
        }

        // Write error must not corrupt an existing file or leave temp files behind.
        let existing = dir.join("keep.json");
        std::fs::write(&existing, "conteudo-original").unwrap();
        let err = write_recording(
            &AppState::default(),
            &session,
            "formato_invalido",
            &existing,
            &vehicle,
            crate::files::ExportPolicy::initial(obd_ai::Privacy::Private),
            true,
        )
        .unwrap_err();
        assert_eq!(err.code, "format");
        assert_eq!(
            std::fs::read_to_string(&existing).unwrap(),
            "conteudo-original"
        );
        let dir_as_target = dir.join("subdir");
        std::fs::create_dir(&dir_as_target).unwrap();
        let io_err = write_recording(
            &AppState::default(),
            &session,
            "json",
            &dir_as_target,
            &vehicle,
            crate::files::ExportPolicy::initial(obd_ai::Privacy::Private),
            true,
        )
        .unwrap_err();
        assert_eq!(io_err.code, "file");
        let leftover_tmps: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftover_tmps.is_empty());

        // Negative control: normal session (no sensitive columns) matches standard CSV identically.
        let normal = Session {
            format_version: obd_core::session::FORMAT_VERSION,
            adapter: "ELM327 (USB)".into(),
            pids: vec![PidMeta {
                key: "rpm".into(),
                pid: 0x0C,
                unit: "rpm".into(),
                min: 0.0,
                max: 8000.0,
                category: obd_core::pid::PidCategory::Engine,
            }],
            frames: vec![Frame {
                t_ms: 0,
                values: [("rpm", 850.5)].into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let empty_vehicle = history::HistoryVehicle::default();
        for (format, style) in [("csv", CsvStyle::Standard), ("csv_br", CsvStyle::ExcelBr)] {
            let p = dir.join(format!("normal-{format}.csv"));
            write_recording(
                &AppState::default(),
                &normal,
                format,
                &p,
                &empty_vehicle,
                crate::files::ExportPolicy::initial(obd_ai::Privacy::Private),
                true,
            )
            .unwrap();
            assert_eq!(
                std::fs::read_to_string(&p).unwrap(),
                format!("\u{FEFF}{}", normal.to_csv(style))
            );
        }

        // Demo mode continues blocking recording and excerpt exports.
        let demo_state = AppState::default();
        *demo_state.adapter.lock().unwrap() = Some(AdapterInfo {
            transport: "Demo".into(),
            ..Default::default()
        });
        assert_eq!(
            check_not_demo_export(&demo_state).unwrap_err().code,
            "demo_artifact"
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_filter_hides_system_user_in_header_and_unit_metadata() {
        let session = Session {
            adapter: "ELM327 (UsuarioTeste99)".into(),
            ..Default::default()
        };
        let mut header = session_header_value(&session).unwrap();
        let filter = build_export_filter_with_users(
            &header,
            &history::HistoryVehicle::default(),
            obd_ai::Privacy::Private,
            true,
            ["UsuarioTeste99"],
        );
        filter.apply(&mut header);
        assert_eq!(header["adapter"], "ELM327");
        assert_eq!(filter.text("km/h UsuarioTeste99"), "km/h [oculto]");
    }

    #[test]
    fn excerpt_and_ipc_save_distinguish_demo_unsaved_missing_and_size_limits() {
        let state = AppState::default();
        // No recording yet -> no_recording.
        assert_eq!(
            resolve_last_excerpt_source(&state, "old", 0, 1000, "csv")
                .unwrap_err()
                .code,
            "no_recording"
        );

        // Real car in memory-only ("unsaved") mode -> file (NOT demo_artifact).
        {
            let mut r = state.recorder.lock().unwrap();
            r.start(
                Session {
                    adapter: "ELM327 (USB)".into(),
                    ..Default::default()
                },
                history::HistoryVehicle {
                    demo: true,
                    ..Default::default()
                },
            );
            r.push(Frame::default(), std::time::Instant::now());
            let _ = r.stop();
        }
        assert!(resolve_last_excerpt_source(&state, "old", 0, 1000, "csv").is_err());
        let id = state
            .recorder
            .lock()
            .unwrap()
            .last_capture
            .as_ref()
            .unwrap()
            .0
            .id
            .clone();
        assert_eq!(
            resolve_last_excerpt_source(&state, &id, 0, 1000, "csv")
                .unwrap_err()
                .code,
            "file"
        );

        // Demo session (even after disconnecting demo adapter) -> demo_artifact.
        {
            let mut r = state.recorder.lock().unwrap();
            r.start(
                Session {
                    adapter: "ELM327 (Demo)".into(),
                    ..Default::default()
                },
                history::HistoryVehicle {
                    demo: true,
                    ..Default::default()
                },
            );
            r.push(Frame::default(), std::time::Instant::now());
            let _ = r.stop();
        }
        assert!(resolve_last_excerpt_source(&state, "old", 0, 1000, "csv").is_err());
        let id = state
            .recorder
            .lock()
            .unwrap()
            .last_capture
            .as_ref()
            .unwrap()
            .0
            .id
            .clone();
        assert_eq!(
            resolve_last_excerpt_source(&state, &id, 0, 1000, "csv")
                .unwrap_err()
                .code,
            "demo_artifact"
        );

        // B5 IPC size limits: legitimate sizes up to exact limit pass; over limit returns "file" (never demo_artifact).
        assert!(validate_ipc_save_size(MAX_SAVE_IMAGE_BYTES, MAX_SAVE_IMAGE_BYTES).is_ok());
        assert_eq!(
            validate_ipc_save_size(MAX_SAVE_IMAGE_BYTES + 1, MAX_SAVE_IMAGE_BYTES)
                .unwrap_err()
                .code,
            "file"
        );
        assert!(validate_ipc_save_size(MAX_SAVE_TEXT_BYTES, MAX_SAVE_TEXT_BYTES).is_ok());
        assert_eq!(
            validate_ipc_save_size(MAX_SAVE_TEXT_BYTES + 1, MAX_SAVE_TEXT_BYTES)
                .unwrap_err()
                .code,
            "file"
        );
    }

    #[test]
    fn read_recording_identity_reads_header_without_scanning_frames_and_rejects_bad_header() {
        let dir = std::env::temp_dir().join(format!("obd2-id-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("good.json");
        std::fs::write(
            &good,
            r#"{"adapter":"ELM327","vehicle":{"vin":"9BWZZZ377VT004251"},"frames":[not_even_parsed"#,
        )
        .unwrap();
        let identity = read_recording_identity(&good).unwrap();
        assert_eq!(identity.adapter, "ELM327");
        assert_eq!(identity.vin.as_deref(), Some("9BWZZZ377VT004251"));

        let missing = dir.join("missing.json");
        std::fs::write(&missing, r#"{"vehicle":{"vin":"9BWZZZ377VT004251"}}"#).unwrap();
        assert_eq!(
            read_recording_identity(&missing).unwrap_err().code,
            "file_damaged"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
