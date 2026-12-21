//! Commands for diagnosis: trouble codes, freeze frame, readiness, Mode 06 and parameter reads.

use crate::*;
use obd_core::elm327::{DtcQuality, DtcRead};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DtcReport {
    quality: [DtcQuality; 3],
    stored: Vec<DtcInfo>,
    pending: Vec<DtcInfo>,
    permanent: Vec<DtcInfo>,
    /// False when the car does not answer mode 0A: "no permanent codes"
    /// then means "not checked", not "none".
    permanent_supported: bool,
    stored_available: bool,
    pending_available: bool,
}

/// The code lists described in the user's language.
pub(crate) fn describe_codes(
    stored: Option<&DtcRead>,
    pending: Option<&DtcRead>,
    permanent: Option<&DtcRead>,
    lang: &str,
    brand: Option<&'static str>,
) -> DtcReport {
    let d = |list: &[obd_core::dtc::Dtc]| {
        list.iter()
            .map(|c| describe_for(&c.0, lang, brand))
            .collect::<Vec<_>>()
    };
    DtcReport {
        quality: [stored, pending, permanent]
            .map(|r| r.map_or(DtcQuality::Unavailable, |v| v.quality)),
        stored: stored.map(|r| d(&r.codes)).unwrap_or_default(),
        pending: pending.map(|r| d(&r.codes)).unwrap_or_default(),
        permanent: permanent.map(|r| d(&r.codes)).unwrap_or_default(),
        permanent_supported: permanent.is_some_and(DtcRead::complete),
        stored_available: stored.is_some_and(DtcRead::complete),
        pending_available: pending.is_some_and(DtcRead::complete),
    }
}

#[tauri::command]
pub(crate) async fn read_dtcs(
    connection_id: u64,
    link_revision: u64,
    state: State<'_, AppState>,
    lang: String,
) -> CmdResult<DtcReport> {
    let known_vin = lock_or_err(&state.identity, "identity")?.vin.clone();
    on_current_link(&state, connection_id, link_revision, move |elm| {
        let vin = ensure_vin(elm, known_vin);
        let brand = brand_of(vin.as_deref());
        Ok(describe_codes(
            Some(&elm.read_dtc_service(3)?),
            Some(&elm.read_dtc_service(7)?),
            Some(&elm.read_dtc_service(10)?),
            &lang,
            brand,
        ))
    })
    .await
}

#[tauri::command]
pub(crate) async fn clear_dtcs(
    app: AppHandle,
    state: State<'_, AppState>,
    connection_id: u64,
    link_revision: u64,
) -> CmdResult<()> {
    on_worker_for(&state, Some(connection_id), move |elm| {
        let state = app.state::<AppState>();
        if state.link_revision.load(Ordering::Relaxed) != link_revision {
            return Err(ObdError::NotConnected);
        }
        if state.terminal_changed_setup.load(Ordering::Relaxed) {
            return Err(ObdError::Refused("engine_unknown"));
        }
        elm.clear_dtcs_if(|| {
            state.worker.lock().ok().is_some_and(|guard| {
                guard
                    .as_ref()
                    .is_some_and(|worker| worker.connection_id == connection_id)
            }) && state.link_revision.load(Ordering::Relaxed) == link_revision
                && !state.terminal_changed_setup.load(Ordering::Relaxed)
        })
    })
    .await
}

#[derive(Serialize)]
pub(crate) struct FreezeValue {
    key: String,
    value: f64,
}

#[derive(Serialize)]
pub(crate) struct FreezeFrame {
    pub(crate) dtc: Option<DtcInfo>,
    values: Vec<FreezeValue>,
}

pub(crate) const FREEZE_PIDS: [u8; 12] = [
    0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F, 0x11,
];

/// The "photo" of the sensors the car took when it confirmed a code (mode 02).
pub(crate) fn freeze_frame(
    elm: &mut Elm327,
    lang: &str,
    brand: Option<&'static str>,
) -> Result<FreezeFrame, ObdError> {
    let dtc = match elm.read_freeze_frame_dtc() {
        Ok(d) => d.map(|d| describe_for(&d.0, lang, brand)),
        Err(ObdError::NoData) => None,
        Err(e) => return Err(e),
    };
    let mut values = Vec::new();
    if dtc.is_some() {
        for p in FREEZE_PIDS {
            if let (Ok(v), Some(def)) = (elm.read_freeze_frame_pid(p), pid::find(p)) {
                values.push(FreezeValue {
                    key: def.key.into(),
                    value: v.value,
                });
            }
        }
    }
    Ok(FreezeFrame { dtc, values })
}

#[tauri::command]
pub(crate) async fn read_freeze_frame(
    connection_id: u64,
    link_revision: u64,
    state: State<'_, AppState>,
    lang: String,
) -> CmdResult<FreezeFrame> {
    let known_vin = lock_or_err(&state.identity, "identity")?.vin.clone();
    on_current_link(&state, connection_id, link_revision, move |elm| {
        let brand = brand_of(ensure_vin(elm, known_vin).as_deref());
        freeze_frame(elm, &lang, brand)
    })
    .await
}

/// A manual catalogue read uses the frame's own support bitmap. Background
/// captures keep the small list so they can resume live polling promptly.
#[tauri::command]
pub(crate) async fn read_freeze_parameters(
    state: State<'_, AppState>,
    lang: String,
    connection_id: u64,
    link_revision: u64,
) -> CmdResult<FreezeFrame> {
    let known_vin = lock_or_err(&state.identity, "identity")?.vin.clone();
    on_current_link(&state, connection_id, link_revision, move |elm| {
        let brand = brand_of(known_vin.as_deref());
        let dtc = match elm.read_freeze_frame_dtc() {
            Ok(dtc) => dtc.map(|dtc| describe_for(&dtc.0, &lang, brand)),
            Err(ObdError::NoData) => None,
            Err(err) => return Err(err),
        };
        let values = if dtc.is_some() {
            elm.read_freeze_frame_values(&FREEZE_PIDS)?
                .into_iter()
                .map(|(key, value)| FreezeValue { key, value })
                .collect()
        } else {
            Vec::new()
        };
        Ok(FreezeFrame { dtc, values })
    })
    .await
}

#[tauri::command]
pub(crate) async fn read_readiness(
    connection_id: u64,
    link_revision: u64,
    state: State<'_, AppState>,
) -> CmdResult<Readiness> {
    on_current_link(&state, connection_id, link_revision, |elm| {
        elm.read_readiness()
    })
    .await
}

/// Reads the given parameters once (mode 01), outside the live reading:
/// counters such as distance since codes were cleared, or the odometer.
/// Parameters the car does not support, or does not answer, are left out.
#[tauri::command]
pub(crate) async fn read_pids(
    connection_id: u64,
    link_revision: u64,
    state: State<'_, AppState>,
    keys: Vec<String>,
) -> CmdResult<std::collections::BTreeMap<String, f64>> {
    on_current_link(&state, connection_id, link_revision, move |elm| {
        let mut pids: Vec<u8> = keys
            .iter()
            .filter_map(|k| pid::find_by_key(k))
            .map(|d| d.pid)
            .filter(|p| elm.info.supported_pids.contains(p))
            .collect();
        pids.sort_unstable();
        pids.dedup();
        let mut out = std::collections::BTreeMap::new();
        for p in pids {
            match elm.read_pid_values(p) {
                Ok(values) => out.extend(values.into_iter().filter(|(k, _)| keys.contains(k))),
                Err(e @ (ObdError::Io(_) | ObdError::Connection(_) | ObdError::Port(..))) => {
                    return Err(e);
                }
                Err(_) => {}
            }
        }
        Ok(out)
    })
    .await
}

/// Mode 06 on-board test results.
#[tauri::command]
pub(crate) async fn read_mode06(
    state: State<'_, AppState>,
    connection_id: u64,
    link_revision: u64,
) -> CmdResult<Vec<obd_core::mode06::TestResult>> {
    on_current_link(&state, connection_id, link_revision, Elm327::read_mode06).await
}

#[tauri::command]
pub(crate) async fn read_vehicle_parameters(
    state: State<'_, AppState>,
    connection_id: u64,
    link_revision: u64,
) -> CmdResult<Vec<(u8, String)>> {
    on_current_link(
        &state,
        connection_id,
        link_revision,
        Elm327::read_vehicle_items,
    )
    .await
}

/// One known request at a time, so the worker can service live readings
/// between probes. No caller-supplied address, mode or identifier is accepted.
#[tauri::command]
pub(crate) async fn check_maker_parameters(
    state: State<'_, AppState>,
    connection_id: u64,
    link_revision: u64,
    keys: Vec<String>,
) -> CmdResult<Vec<String>> {
    use obd_core::maker;
    let Some(request) = keys.first().and_then(|key| maker::request_of(key)) else {
        return Err(ObdError::NoData.into());
    };
    if keys
        .iter()
        .any(|key| maker::request_of(key) != Some(request))
    {
        return Err(ObdError::Refused("blocked_write").into());
    }
    on_current_link(&state, connection_id, link_revision, move |elm| {
        let result = maker::read(elm, request, &keys);
        elm.standard_addressing()?;
        match result {
            Ok(values) => Ok(values.into_iter().map(|(key, _)| key).collect()),
            Err(ObdError::NoData | ObdError::NegativeResponse(_) | ObdError::UnknownCommand) => {
                Ok(Vec::new())
            }
            Err(err) => Err(err),
        }
    })
    .await
}
