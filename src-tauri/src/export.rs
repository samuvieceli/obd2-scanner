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
    blocking(move || {
        let sliced = session.slice(start_ms, end_ms, preserve_clock);
        write_excerpt(&sliced, &vehicle, &format, &path, privacy, true)?;
        debug::saved("recording_excerpt_export", &path);
        if let Some(id) = id {
            let _ = history::keep_exported_recording(&app.state::<AppState>(), &id);
        }
        Ok(())
    })
    .await
}

/// A recording file (`.json`) under the privacy switch (P19), with the same
/// filter as the Markdown: in Private the chassis number (VIN) and the profile
/// name go, wherever they are. The program's own names (parameters and their
/// lists) are not searched, so the file still opens; without a VIN the
/// program asks which car it belongs to when it is opened again.
pub(crate) fn recording_json(
    session: &Session,
    vehicle: &history::HistoryVehicle,
    privacy: obd_ai::Privacy,
    portuguese: bool,
) -> serde_json::Result<serde_json::Value> {
    let mut value = serde_json::to_value(session.file())?;
    if privacy == obd_ai::Privacy::Full {
        return Ok(value);
    }
    let mut filter =
        obd_ai::privacy::Filter::new(privacy, vehicle.profile_name.as_deref().into_iter())
            .in_language(portuguese);
    if let Some(vin) = &vehicle.vin {
        filter.add_vin(vin);
    }
    filter.learn(&value);
    let kept: Vec<(&str, serde_json::Value)> = ["pids", "schemas", "missing_keys"]
        .into_iter()
        .filter_map(|k| value.as_object_mut()?.remove(k).map(|v| (k, v)))
        .collect();
    filter.apply(&mut value);
    if let Some(map) = value.as_object_mut() {
        for (k, v) in kept {
            map.insert(k.to_owned(), v);
        }
    }
    Ok(value)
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
        "csv" => files::write_atomic_with(path, |out| {
            session.write_csv(CsvStyle::Standard, true, out)
        })
        .map_err(|e| CmdError::other("file", e)),
        "csv_br" => files::write_atomic_with(path, |out| {
            session.write_csv(CsvStyle::ExcelBr, true, out)
        })
        .map_err(|e| CmdError::other("file", e)),
        "json" if privacy == obd_ai::Privacy::Full => files::write_atomic_with(path, |out| {
            serde_json::to_writer(&mut *out, &session.file()).map_err(std::io::Error::other)
        })
        .map_err(|e| CmdError::other("file", e)),
        "json" => {
            let value =
                recording_json(session, vehicle, privacy, portuguese).map_err(|e| CmdError::other("file", e))?;
            files::write_atomic_with(path, |out| {
                serde_json::to_writer(&mut *out, &value).map_err(std::io::Error::other)
            })
        }
        .map_err(|e| CmdError::other("file", e)),
        other => Err(CmdError::other("format", format!("unknown format {other}"))),
    }
}

pub(crate) fn write_excerpt(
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
        let summary = export.summary()?;
        return files::write_atomic_with(path, |out| {
            export
                .write(out, &summary)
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

pub(crate) fn read_recording_json<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> CmdResult<T> {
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
pub(crate) async fn save_file(state: State<'_, AppState>, path: String, data: Vec<u8>) -> CmdResult<()> {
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
pub(crate) async fn save_text(state: State<'_, AppState>, path: String, text: String) -> CmdResult<()> {
    let path = prepare_save(&state, &path, &["html", "csv", "json"])?;
    blocking(move || {
        files::write_atomic(&path, text.as_bytes()).map_err(|e| CmdError::other("file", e))?;
        debug::saved("text", &path);
        Ok(())
    })
    .await
}
