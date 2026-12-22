//! "See an example": a drive of a made-up car, generated here, to replay on
//! the screens and to show what a report looks like without a car. It has
//! nothing to do with the Demo connection. The adapter text carries the demo
//! marker, so every rule that keeps virtual data out of files, history and
//! profiles (P18) already applies to it.
use crate::{AppState, CmdResult, blocking, files};
use obd_core::dtc::describe;
use obd_core::pid;
use obd_core::report::RecordingReport;
use obd_core::session::{DiagnosticMoment, FORMAT_VERSION, Frame, FuelSnapshot, Session, Snapshot};
use obd_core::simulator::engine_at;
use serde_json::json;
use tauri::{AppHandle, Manager};

/// Mirrored in src/views/example.ts.
const ADAPTER: &str = "Example (Demo)";
const DURATION_MS: u64 = 240_000;
const STEP_MS: u64 = 250;

fn example_session(lang: &str) -> Session {
    let values = |t: f64| {
        let e = engine_at(t);
        [
            ("closed_loop_b1", 1.0),
            ("rpm", e.rpm),
            ("speed", e.speed),
            ("engine_load", e.load),
            ("throttle", e.throttle),
            ("coolant_temp", e.coolant),
            ("intake_temp", e.intake_temp),
            ("maf", e.maf),
            ("intake_map", e.map),
            ("timing_advance", e.timing),
            ("stft_b1", e.stft),
            ("ltft_b1", e.ltft),
            ("fuel_level", e.fuel_level),
            ("module_voltage", e.module_voltage),
        ]
    };
    let frames = (0..=DURATION_MS / STEP_MS)
        .map(|i| Frame {
            t_ms: i * STEP_MS,
            values: values((i * STEP_MS) as f64 / 1000.0).into(),
            ..Default::default()
        })
        .collect();
    let code = describe("P0420", lang);
    let dtcs = json!({
        "stored": [&code], "pending": [], "permanent": [],
        "permanentSupported": true, "storedAvailable": true, "pendingAvailable": true,
    });
    // The moment the code was stored: warm, cruising at about 80 km/h.
    let freeze: Vec<_> = values(215.0)
        .into_iter()
        .filter(|(key, _)| {
            matches!(
                *key,
                "rpm" | "speed" | "engine_load" | "coolant_temp" | "stft_b1" | "ltft_b1"
            )
        })
        .map(|(key, value)| json!({ "key": key, "value": value.round() }))
        .collect();
    let monitor = |key: &str, state: &str| json!({ "key": key, "state": state });
    let readiness = json!({
        "mil_on": true, "dtc_count": 1, "compression_ignition": false,
        "monitors": [
            monitor("misfire", "complete"),
            monitor("fuel_system", "complete"),
            monitor("components", "complete"),
            monitor("catalyst", "complete"),
            monitor("evap_system", "incomplete"),
            monitor("o2_sensor", "complete"),
            monitor("o2_heater", "complete"),
        ],
    });
    let snapshot = |t_ms, moment| Snapshot {
        t_ms,
        moment: Some(moment),
        dtcs: Some(dtcs.clone()),
        readiness: Some(readiness.clone()),
        ..Default::default()
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    Session {
        format_version: FORMAT_VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        started_at_unix_ms: now.saturating_sub(DURATION_MS),
        adapter: ADAPTER.into(),
        pids: pid::catalog(),
        fuel_snapshot: Some(FuelSnapshot {
            fuel: "gasoline".into(),
            fuel_region: "br".into(),
            displacement_l: Some(1.6),
            volumetric_eff: None,
            turbo: Some(false),
            allow_map: Some(false),
            maf_factor: 1.0,
            maf_calibrated: false,
            map_calibrated: false,
        }),
        frames,
        diagnostics: vec![
            Snapshot {
                freeze: Some(json!({ "dtc": code, "values": freeze })),
                ..snapshot(0, DiagnosticMoment::Start)
            },
            snapshot(DURATION_MS, DiagnosticMoment::End),
        ],
        ..Default::default()
    }
}

/// The example, transferred like any recording opened from a file.
#[tauri::command]
pub(crate) async fn example_recording(
    app: AppHandle,
    lang: String,
) -> CmdResult<files::SessionLoad> {
    blocking(move || {
        files::load_for_window(&app.state::<AppState>(), || Ok(example_session(&lang)))
    })
    .await
}

#[tauri::command]
pub(crate) async fn example_report(lang: String) -> CmdResult<RecordingReport> {
    blocking(move || Ok(RecordingReport::from_session(&example_session(&lang)))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_is_marked_as_virtual_and_tells_a_story() {
        let session = example_session("pt-BR");
        // The marker is what blocks saving, exporting and importing it.
        assert!(crate::history::is_demo_session(&session));
        assert!(session.vehicle.vin.is_none());
        let known: Vec<&str> = session.pids.iter().map(|p| p.key.as_ref()).collect();
        for key in session.frames[0].values.keys() {
            assert!(known.contains(&key), "{key} is not a parameter");
        }
        let report = RecordingReport::from_session(&session);
        assert_eq!(report.duration_s, 240.0);
        assert!(!report.charts.is_empty());
        assert!(
            !report.findings.is_empty(),
            "the example should show a clue"
        );
        // Survives the same validation as a recording opened from a file.
        let text = serde_json::to_string(&session).unwrap();
        assert!(serde_json::from_str::<Session>(&text).is_ok());
    }
}
