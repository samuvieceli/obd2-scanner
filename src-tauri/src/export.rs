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
    let r = state.recorder.lock().unwrap();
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

#[tauri::command]
pub(crate) async fn export_last_excerpt(
    app: AppHandle,
    state: State<'_, AppState>,
    format: String,
    path: String,
    start_ms: u64,
    end_ms: u64,
    preserve_clock: bool,
) -> CmdResult<()> {
    check_not_demo_export(&state)?;
    if start_ms > end_ms {
        return Err(CmdError::other("format", "invalid excerpt range"));
    }
    let extensions = excerpt_extensions(&format)?;
    let (id, session, vehicle, unsaved) = last_recording_for_export(&state, None)?;
    if unsaved || history::is_demo_session(&session) {
        return Err(CmdError::other("file", "this recording is memory-only"));
    }
    let path = files::write_grant(&state, &path, extensions)?;
    let privacy = state.privacy();
    let portuguese = state.portuguese();
    blocking(move || {
        let sliced = session.slice(start_ms, end_ms, preserve_clock);
        write_excerpt(
            &app.state::<AppState>(),
            &sliced,
            &vehicle,
            &format,
            &path,
            privacy,
            portuguese,
        )?;
        debug::saved("recording_excerpt_export", &path);
        if let Some(id) = id {
            let _ = history::keep_exported_recording(&app.state::<AppState>(), &id);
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

struct ValuesNums<'a>(&'a obd_core::session::Values);

impl Serialize for ValuesNums<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.0.iter().map(|(_, &v)| v))
    }
}

struct CompactFrameStream<'a> {
    dt_ms: u64,
    schema_id: usize,
    vals: &'a obd_core::session::Values,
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
        seq.serialize_element(&ValuesNums(self.vals))?;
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
        let mut missing_buf: Vec<usize> = Vec::new();
        let mut ecu_buf: Vec<(usize, f64)> = Vec::new();

        let mut seq = s.serialize_seq(Some(self.frames.len()))?;
        for f in self.frames {
            let dt_ms = f.t_ms.saturating_sub(prev_t_ms);
            prev_t_ms = f.t_ms;

            let schema_id = if let Some(id) = last_schema_id
                && self.schemas[id].len() == f.values.len()
                && self.schemas[id].iter().copied().eq(f.values.keys())
            {
                id
            } else {
                key_buf.clear();
                key_buf.extend(f.values.keys());
                let id = self.schema_by_keys[&key_buf];
                last_schema_id = Some(id);
                id
            };

            missing_buf.clear();
            for m in &f.missing {
                missing_buf.push(self.missing_by_name[m.as_str()]);
            }

            ecu_buf.clear();
            for (col_idx, key) in f.values.keys().enumerate() {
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
                vals: &f.values,
                missing_idx: &missing_buf,
                speed_age_ms: f.speed_age_ms,
                ages_ms: &f.sample_ages_ms,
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
    let mut header = serde_json::to_value(SessionHeaderOut {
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
    })?;
    let mut filter = obd_ai::privacy::Filter::new(privacy, vehicle.profile_name.as_deref())
        .in_language(portuguese);
    if let Some(vin) = &vehicle.vin {
        filter.add_vin(vin);
    }
    filter.learn(&header);
    filter.apply(&mut header);

    let mut schemas: Vec<Vec<&str>> = Vec::new();
    let mut schema_by_keys: std::collections::HashMap<Vec<&str>, usize> =
        std::collections::HashMap::new();
    let mut missing_keys: Vec<&str> = Vec::new();
    let mut missing_by_name: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::new();
    let mut last_schema_id: Option<usize> = None;

    for f in &session.frames {
        let same_as_last = last_schema_id.is_some_and(|id| {
            let prev = &schemas[id];
            prev.len() == f.values.len() && prev.iter().copied().eq(f.values.keys())
        });
        if !same_as_last {
            let keys: Vec<&str> = f.values.keys().collect();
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
        pids: &session.pids,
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

pub(crate) fn write_recording(
    session: &Session,
    format: &str,
    path: &std::path::Path,
    vehicle: &history::HistoryVehicle,
    privacy: obd_ai::Privacy,
    portuguese: bool,
) -> CmdResult<()> {
    match format {
        "csv" => {
            files::write_atomic_with(path, |out| session.write_csv(CsvStyle::Standard, true, out))
                .map_err(|e| CmdError::other("file", e))
        }
        "csv_br" => {
            files::write_atomic_with(path, |out| session.write_csv(CsvStyle::ExcelBr, true, out))
                .map_err(|e| CmdError::other("file", e))
        }
        "json" if privacy == obd_ai::Privacy::Full => files::write_atomic_with(path, |out| {
            serde_json::to_writer(&mut *out, &session.file()).map_err(std::io::Error::other)
        })
        .map_err(|e| CmdError::other("file", e)),
        "json" => files::write_atomic_with(path, |out| {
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
    privacy: obd_ai::Privacy,
    portuguese: bool,
) -> CmdResult<()> {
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
        return files::write_markdown(state, privacy, path, |out| {
            export
                .write(out)
                .map_err(|e| std::io::Error::other(e.message))
        })
        .map_err(|e| CmdError::other("file", e));
    }
    write_recording(session, format, path, vehicle, privacy, portuguese)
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
    blocking(move || {
        #[derive(Deserialize)]
        struct Header {
            adapter: String,
            #[serde(default)]
            vehicle: VehicleIdentity,
        }
        let header: Header = read_recording_json(&path)?;
        Ok(RecordingFileIdentity {
            adapter: header.adapter,
            vin: header.vehicle.vin,
        })
    })
    .await
}

#[derive(Serialize)]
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
            let t = f.t_ms as f64 / 1000.0;
            interpreter.mark_missing(t, &f.missing);
            for (k, v) in &f.values {
                interpreter.push(k, t, *v);
            }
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
    state: State<'_, AppState>,
    path: String,
    data: Vec<u8>,
) -> CmdResult<()> {
    let path = prepare_save(&state, &path, &["png"])?;
    blocking(move || {
        files::write_atomic(&path, &data).map_err(|e| CmdError::other("file", e))?;
        debug::saved("image", &path);
        Ok(())
    })
    .await
}

/// Saves text produced by the UI (HTML report, trip CSV).
#[tauri::command]
pub(crate) async fn save_text(
    state: State<'_, AppState>,
    path: String,
    text: String,
) -> CmdResult<()> {
    let path = prepare_save(&state, &path, &["html", "csv", "json"])?;
    blocking(move || {
        files::write_atomic(&path, text.as_bytes()).map_err(|e| CmdError::other("file", e))?;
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
                vehicle.profile_name.as_deref(),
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
}
