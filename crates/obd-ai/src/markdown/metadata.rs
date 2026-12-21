use std::collections::{BTreeMap, BTreeSet};

use obd_core::{
    maker, pid,
    report::{COVERAGE_MAX_GAP_MS, RecordingReport},
    session::{Session, Snapshot},
};
use serde_json::{Map, Value, json};

use crate::iso_utc;

pub const SCHEMA_VERSION: &str = "3.0.1";
pub const BLOCK_MS: u64 = 300_000;

fn resolve_unit<'a>(
    key: &str,
    units: &BTreeMap<&str, &'a str>,
    stat_unit: Option<&'a str>,
) -> Option<&'a str> {
    units
        .get(key)
        .copied()
        .or_else(|| pid::find_by_key(key).map(|def| def.unit))
        .or_else(|| stat_unit.filter(|u| !u.is_empty()))
}

fn channel_stats(session: &Session, report: &RecordingReport) -> BTreeMap<String, Value> {
    let stats: BTreeMap<_, _> = report
        .stats
        .iter()
        .map(|stat| (stat.key.as_str(), stat))
        .collect();
    let mut missing_only = BTreeMap::<&str, usize>::new();
    for frame in &session.frames {
        for key in &frame.missing {
            if !stats.contains_key(key.as_str()) {
                *missing_only.entry(key.as_str()).or_default() += 1;
            }
        }
    }
    let units: BTreeMap<_, _> = session
        .pids
        .iter()
        .map(|p| (p.key.as_str(), p.unit.as_str()))
        .collect();
    let mut out = BTreeMap::new();
    for (&key, stat) in &stats {
        let mut entry = Map::new();
        entry.insert(
            "unit".into(),
            json!(resolve_unit(key, &units, Some(stat.unit.as_str()))),
        );
        entry.insert("valid_count".into(), json!(stat.count));
        entry.insert("missing_count".into(), json!(stat.missing_count));
        entry.insert("first_frame_ms".into(), json!(stat.first_frame_ms));
        entry.insert("last_frame_ms".into(), json!(stat.last_frame_ms));
        entry.insert("observed_hz".into(), json!(stat.observed_hz));
        entry.insert("max_gap_ms".into(), json!(stat.max_gap_ms));
        entry.insert("min".into(), json!(stat.min));
        entry.insert("max".into(), json!(stat.max));
        entry.insert("sample_mean".into(), json!(stat.avg));
        entry.insert("p05".into(), json!(stat.p05));
        entry.insert("p95".into(), json!(stat.p95));
        entry.insert("std_dev".into(), json!(stat.std_dev));
        if let Some(tavg) = stat.time_avg {
            entry.insert("time_weighted_mean".into(), json!(tavg));
        }
        entry.insert("integration_covered_s".into(), json!(stat.covered_s));
        out.insert(key.to_owned(), Value::Object(entry));
    }
    for (key, missing) in missing_only {
        let mut entry = Map::new();
        entry.insert("unit".into(), json!(resolve_unit(key, &units, None)));
        entry.insert("valid_count".into(), json!(0));
        entry.insert("missing_count".into(), json!(missing));
        entry.insert("first_frame_ms".into(), Value::Null);
        entry.insert("last_frame_ms".into(), Value::Null);
        entry.insert("observed_hz".into(), Value::Null);
        entry.insert("max_gap_ms".into(), Value::Null);
        out.insert(key.to_owned(), Value::Object(entry));
    }
    out
}

fn compact_diagnostics(snapshot: &Snapshot) -> Value {
    let dtcs = snapshot.dtcs.as_ref().map(|report| {
        [
            ("stored", "storedAvailable"),
            ("pending", "pendingAvailable"),
            ("permanent", "permanentSupported"),
        ]
        .into_iter()
        .map(|(kind, flag)| {
            let available = report[flag].as_bool();
            let codes = report[kind]
                .as_array()
                .filter(|_| available != Some(false))
                .map(|codes| {
                    codes
                        .iter()
                        .filter_map(|code| code["code"].as_str())
                        .collect::<Vec<_>>()
                });
            (kind, json!({"available": available, "codes": codes}))
        })
        .collect::<BTreeMap<_, _>>()
    });
    let readiness = snapshot
        .readiness
        .as_ref()
        .filter(|value| value.is_object());
    let mode06 = snapshot
        .mode06
        .as_ref()
        .and_then(Value::as_array)
        .map(|tests| {
            let mut indeterminate = 0;
            let mut outside_limits = 0;
            let mut attention = Vec::new();
            for test in tests {
                // Older snapshots lack completed. An explicit false overrides
                // passed, including old all-zero records marked as passing.
                let known = test["completed"].as_bool() != Some(false)
                    && test["scaled"].as_bool() == Some(true);
                let status = match (known, test["passed"].as_bool()) {
                    (true, Some(true)) => continue,
                    (true, Some(false)) => {
                        outside_limits += 1;
                        "reported_outside_limits"
                    }
                    _ => {
                        indeterminate += 1;
                        "indeterminate"
                    }
                };
                if attention.len() < 12 {
                    attention
                        .push(json!({"mid": test["mid"], "tid": test["tid"], "status": status}));
                }
            }
            json!({
                "available": true,
                "test_count": tests.len(),
                "reported_outside_limits_count": outside_limits,
                "indeterminate_count": indeterminate,
                "attention": attention
            })
        });
    json!({
        "snapshot_t_ms": snapshot.t_ms,
        "moment": snapshot.moment,
        "dtcs": dtcs,
        "readiness": {"available": readiness.map(|_| true), "data": readiness},
        "mode_06": mode06.unwrap_or_else(|| json!({"available": null})),
    })
}

fn block_index(session: &Session) -> Vec<Value> {
    super::ordered_frames(session)
        .chunk_by(|a, b| a.t_ms / BLOCK_MS == b.t_ms / BLOCK_MS)
        .enumerate()
        .map(|(idx, frames)| {
            let block_num = frames[0].t_ms / BLOCK_MS;
            let start_ms = block_num * BLOCK_MS;
            let end_ms = frames.last().map_or(start_ms, |f| f.t_ms);
            let marks_ms: Vec<u64> = session
                .marks
                .iter()
                .copied()
                .filter(|m| m / BLOCK_MS == block_num)
                .collect();
            let events: Vec<Value> = session
                .events
                .iter()
                .filter(|e| e.t_ms / BLOCK_MS == block_num)
                .map(|e| json!({"t_ms": e.t_ms, "kind": e.kind, "code": e.code}))
                .collect();
            let mut item = Map::new();
            item.insert("block".into(), json!(format!("B{idx:03}")));
            item.insert("start_ms".into(), json!(start_ms));
            item.insert("end_ms".into(), json!(end_ms));
            item.insert("frames".into(), json!(frames.len()));
            if !marks_ms.is_empty() {
                item.insert("marks_ms".into(), json!(marks_ms));
            }
            if !events.is_empty() {
                item.insert("events".into(), json!(events));
            }
            Value::Object(item)
        })
        .collect()
}

pub(super) fn summary(session: &Session, report: &RecordingReport) -> Value {
    json!({
        "md_schema_version": SCHEMA_VERSION,
        "source_format_version": session.format_version,
        "session": {
            "started_at": iso_utc(session.started_at_unix_ms),
            "started_at_unix_ms": session.started_at_unix_ms,
            "last_frame_ms": session.frames.iter().map(|f|f.t_ms).max(),
            "frame_count": session.frames.len(),
        },
        "block_index": block_index(session),
        "statistics": {
            "sampling_time_basis": "frame_ms",
            "integration_max_gap_ms": COVERAGE_MAX_GAP_MS,
            "channels": channel_stats(session, report),
        },
        "diagnostic_snapshots": report.diagnostics.iter().map(compact_diagnostics).collect::<Vec<_>>(),
    })
}

pub(super) fn channel_catalog<'a>(
    session: &'a Session,
    report: Option<&'a RecordingReport>,
) -> BTreeMap<&'a str, Value> {
    let recorded: BTreeMap<_, _> = session
        .pids
        .iter()
        .map(|meta| (meta.key.as_str(), meta))
        .collect();
    let keys: BTreeSet<_> = session
        .reading_keys()
        .into_iter()
        .chain(
            session
                .frames
                .iter()
                .flat_map(|frame| frame.missing.iter().map(String::as_str)),
        )
        .chain(
            report
                .into_iter()
                .flat_map(|r| r.stats.iter().map(|s| s.key.as_str())),
        )
        .collect();
    keys.into_iter()
        .map(|key| {
            let meta = recorded.get(key);
            let unit = meta.map(|m| m.unit.as_str());
            let mut details = if key == pid::BATTERY_VOLTAGE_KEY {
                json!({"source": "adapter_voltage", "request": "ATRV", "unit": unit.or(Some("V"))})
            } else if key.starts_with(maker::KEY_PREFIX) {
                let hint = maker::catalog_request(key).map(|(service, id)| {
                    json!({
                        "service": format!("{service:02X}"),
                        "request": format!("{service:02X}{id}"),
                    })
                });
                json!({"source": "manufacturer", "unit": unit, "catalog_hint": hint})
            } else if matches!(key, "calc_fuel_flow" | "calc_economy") {
                let derived_unit = if key == "calc_fuel_flow" {
                    "L/h"
                } else {
                    "km/L"
                };
                json!({"source": "derived", "unit": unit.or(Some(derived_unit))})
            } else if let Some(id) = meta.map(|m| m.pid).filter(|&id| id != 0) {
                json!({"source": "obd_std", "request": format!("01{id:02X}"), "unit": unit})
            } else if let Some(def) = pid::find_by_key(key) {
                json!({"source": "obd_std", "request": format!("01{:02X}", def.pid), "unit": unit.or(Some(def.unit))})
            } else {
                json!({"source": "unknown", "unit": unit})
            };
            if let Some(recorded) = meta {
                details["display_range"] = json!([recorded.min, recorded.max]);
            }
            (key, details)
        })
        .collect()
}

pub(super) fn pid_support_snapshots(report: &RecordingReport) -> Vec<Value> {
    type SupportSignature = (Vec<String>, Vec<String>, Value, Value, Value);
    let mut first_signature: Option<SupportSignature> = None;
    report
        .diagnostics
        .iter()
        .enumerate()
        .filter_map(|(index, snapshot)| {
            let adapter = snapshot.vehicle.as_ref()?.get("adapter")?;
            let ids = adapter.get("supported_pids")?.as_array()?;
            let (announced, ranges): (Vec<_>, Vec<_>) = ids
                .iter()
                .filter_map(Value::as_u64)
                .filter_map(|id| u8::try_from(id).ok())
                .partition(|&id| id % 0x20 != 0);
            let requests = |ids: Vec<u8>| {
                ids.into_iter()
                    .map(|id| format!("01{id:02X}"))
                    .collect::<Vec<_>>()
            };
            let ann = requests(announced);
            let rng = requests(ranges);
            let unconf_from = json!(
                adapter["unconfirmed_pid_from"]
                    .as_u64()
                    .map(|id| format!("01{id:02X}"))
            );
            let unconf_keys = adapter["unconfirmed_pid_keys"].clone();
            let unsupp_keys = adapter["unsupported_pid_keys"].clone();
            let sig = (ann, rng, unconf_from, unconf_keys, unsupp_keys);
            if first_signature.as_ref() == Some(&sig) {
                return Some(json!({
                    "snapshot_t_ms": snapshot.t_ms,
                    "moment": snapshot.moment,
                    "same_as_start_pids": true,
                }));
            }
            if index == 0 {
                first_signature = Some(sig.clone());
            }
            Some(json!({
                "snapshot_t_ms": snapshot.t_ms,
                "moment": snapshot.moment,
                "scope": "combined_ecu_responses",
                "announced_pids_mode01": sig.0,
                "announced_discovery_ranges": sig.1,
                "unconfirmed_pid_from": sig.2,
                "unconfirmed_pid_keys": sig.3,
                "unsupported_pid_keys": sig.4,
            }))
        })
        .collect()
}

pub(super) fn diagnostics_for_context(report: &RecordingReport) -> Value {
    let mut value = serde_json::to_value(&report.diagnostics).unwrap_or(Value::Array(Vec::new()));
    let Some(arr) = value.as_array_mut() else {
        return value;
    };
    let first_pids = arr
        .first()
        .and_then(|s| s.get("vehicle"))
        .and_then(|v| v.get("adapter"))
        .and_then(|a| a.get("supported_pids"))
        .filter(|v| !v.is_null())
        .cloned();
    if let Some(first) = first_pids {
        for snap in arr.iter_mut().skip(1) {
            if let Some(adapter) = snap
                .get_mut("vehicle")
                .and_then(|v| v.get_mut("adapter"))
                .and_then(Value::as_object_mut)
                && adapter.get("supported_pids") == Some(&first)
            {
                adapter.remove("supported_pids");
                adapter.insert("same_as_start_pids".into(), Value::Bool(true));
            }
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_mode06_results_are_neither_failures_nor_passes() {
        let snapshot = Snapshot {
            mode06: Some(json!([
                {"completed":false, "scaled":true, "passed":false},
                {"completed":false, "scaled":true, "passed":true},
                {"scaled":true, "passed":true},
                {"scaled":true, "passed":false}
            ])),
            ..Default::default()
        };
        let mode = &compact_diagnostics(&snapshot)["mode_06"];
        assert_eq!(mode["indeterminate_count"], 2);
        assert_eq!(mode["reported_outside_limits_count"], 1);
        assert_eq!(mode["attention"].as_array().unwrap().len(), 3);
    }
}
