use std::collections::{BTreeMap, BTreeSet};

use obd_ai::tools::iso_utc;
use obd_core::{
    maker, pid,
    report::{COVERAGE_MAX_GAP_MS, RecordingReport},
    session::{Session, Snapshot},
};
use serde_json::{Value, json};

pub(super) const SCHEMA_VERSION: &str = "2.1.0";
pub(super) const MINUTE_MS: u64 = 60_000;

#[derive(Default)]
struct Sampling {
    valid: usize,
    missing: usize,
    first_ms: Option<u64>,
    last_ms: Option<u64>,
    max_gap_ms: Option<u64>,
}

impl Sampling {
    fn record(&mut self, t_ms: u64) {
        self.valid += 1;
        self.first_ms.get_or_insert(t_ms);
        if let Some(last) = self.last_ms.replace(t_ms) {
            let gap = t_ms.saturating_sub(last);
            self.max_gap_ms = Some(self.max_gap_ms.unwrap_or(0).max(gap));
        }
    }

    fn observed_hz(&self) -> Option<f64> {
        let span = self.last_ms?.checked_sub(self.first_ms?)?;
        (span != 0).then(|| (self.valid - 1) as f64 * 1000.0 / span as f64)
    }
}

fn channel_stats(session: &Session, report: &RecordingReport) -> BTreeMap<String, Value> {
    let mut sampling = BTreeMap::<&str, Sampling>::new();
    for frame in &session.frames {
        for key in frame.values.keys() {
            sampling.entry(key).or_default().record(frame.t_ms);
        }
        for key in &frame.missing {
            sampling.entry(key).or_default().missing += 1;
        }
    }
    let stats: BTreeMap<_, _> = report
        .stats
        .iter()
        .map(|stat| (stat.key.as_str(), stat))
        .collect();
    let units: BTreeMap<_, _> = session
        .pids
        .iter()
        .map(|p| (p.key.as_str(), p.unit.as_str()))
        .collect();
    sampling
        .into_iter()
        .map(|(key, sample)| {
            let mut entry = json!({
                "unit": units.get(key).copied().or_else(|| pid::find_by_key(key).map(|def| def.unit)),
                "valid_count": sample.valid, "missing_count": sample.missing,
                "first_frame_ms": sample.first_ms, "last_frame_ms": sample.last_ms,
                "observed_hz": sample.observed_hz(), "max_gap_ms": sample.max_gap_ms,
            });
            if let Some(stat) = stats.get(key) {
                entry["min"] = json!(stat.min);
                entry["max"] = json!(stat.max);
                entry["sample_mean"] = json!(stat.avg);
                entry["p05"] = json!(stat.p05);
                entry["p95"] = json!(stat.p95);
                entry["std_dev"] = json!(stat.std_dev);
                entry["time_weighted_mean"] = json!(stat.time_avg);
                entry["integration_covered_s"] = json!(stat.covered_s);
            }
            (key.to_owned(), entry)
        })
        .collect()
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
    let mode06 = snapshot.mode06.as_ref().and_then(Value::as_array).map(|tests| {
        let mut indeterminate = 0;
        let mut outside_limits = 0;
        let mut attention = Vec::new();
        for test in tests {
            let status = match (test["scaled"].as_bool(), test["passed"].as_bool()) {
                (Some(true), Some(true)) => continue,
                (Some(true), Some(false)) => {
                    outside_limits += 1;
                    "reported_outside_limits"
                }
                _ => {
                    indeterminate += 1;
                    "indeterminate"
                }
            };
            if attention.len() < 12 {
                attention.push(json!({"mid": test["mid"], "tid": test["tid"], "status": status}));
            }
        }
        json!({
            "available": true, "test_count": tests.len(), "reported_outside_limits_count": outside_limits,
            "indeterminate_count": indeterminate, "attention": attention
        })
    });
    json!({
        "snapshot_t_ms": snapshot.t_ms, "moment": snapshot.moment,
        "dtcs": dtcs,
        "readiness": {"available": readiness.map(|_| true), "data": readiness},
        "mode_06": mode06.unwrap_or_else(|| json!({"available": null})),
    })
}

fn minute_index(session: &Session) -> Vec<Value> {
    session
        .frames
        .chunk_by(|a, b| a.t_ms / MINUTE_MS == b.t_ms / MINUTE_MS)
        .enumerate()
        .map(|(idx, frames)| {
            let minute = frames[0].t_ms / MINUTE_MS;
            let start_ms = minute * MINUTE_MS;
            let end_ms = frames.last().map_or(start_ms, |f| f.t_ms);
            let marks_ms: Vec<u64> = session
                .marks
                .iter()
                .copied()
                .filter(|m| m / MINUTE_MS == minute)
                .collect();
            let events: Vec<Value> = session
                .events
                .iter()
                .filter(|e| e.t_ms / MINUTE_MS == minute)
                .map(|e| json!({"t_ms": e.t_ms, "kind": e.kind, "code": e.code}))
                .collect();
            json!({
                "block": format!("M{idx:03}"),
                "start_ms": start_ms,
                "end_ms": end_ms,
                "frames": frames.len(),
                "marks_ms": marks_ms,
                "events": events,
            })
        })
        .collect()
}

pub(super) fn summary(session: &Session, report: &RecordingReport) -> Value {
    json!({
        "md_schema_version": SCHEMA_VERSION, "source_format_version": session.format_version,
        "session": {
            "started_at": iso_utc(session.started_at_unix_ms),
            "started_at_unix_ms": session.started_at_unix_ms,
            "last_frame_ms": session.frames.last().map(|f| f.t_ms),
            "frame_count": session.frames.len(),
        },
        "minute_index": minute_index(session),
        "statistics": {
            "sampling_time_basis": "frame_ms",
            "integration_max_gap_ms": COVERAGE_MAX_GAP_MS,
            "channels": channel_stats(session, report),
        },
        "diagnostic_snapshots": session.diagnostics.iter().map(compact_diagnostics).collect::<Vec<_>>(),
    })
}

pub(super) fn channel_catalog(session: &Session) -> BTreeMap<&str, Value> {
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
        .collect();
    keys.into_iter().map(|key| {
        let meta = recorded.get(key);
        let unit = meta.map(|m| m.unit.as_str());
        let mut details = if key == pid::BATTERY_VOLTAGE_KEY {
            json!({"source": "adapter_voltage", "request": "ATRV", "unit": unit.or(Some("V"))})
        } else if key.starts_with(maker::KEY_PREFIX) {
            let hint = maker::catalog_request(key).map(|(service, id)| json!({
                "service": format!("{service:02X}"), "request": format!("{service:02X}{id}"),
            }));
            json!({"source": "manufacturer", "unit": unit, "catalog_hint": hint})
        } else if matches!(key, "calc_fuel_flow" | "calc_economy") {
            let derived_unit = if key == "calc_fuel_flow" { "L/h" } else { "km/L" };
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
    }).collect()
}

pub(super) fn pid_support_snapshots(session: &Session) -> Vec<Value> {
    session.diagnostics.iter().filter_map(|snapshot| {
        let adapter = snapshot.vehicle.as_ref()?.get("adapter")?;
        let ids = adapter.get("supported_pids")?.as_array()?;
        let (announced, ranges): (Vec<_>, Vec<_>) = ids.iter().filter_map(Value::as_u64)
            .filter_map(|id| u8::try_from(id).ok())
            .partition(|&id| id % 0x20 != 0);
        let requests = |ids: Vec<u8>| {
            ids.into_iter().map(|id| format!("01{id:02X}")).collect::<Vec<_>>()
        };
        Some(json!({
            "snapshot_t_ms": snapshot.t_ms, "moment": snapshot.moment,
            "scope": "combined_ecu_responses",
            "announced_pids_mode01": requests(announced),
            "announced_discovery_ranges": requests(ranges),
            "unconfirmed_pid_from": adapter["unconfirmed_pid_from"].as_u64().map(|id| format!("01{id:02X}")),
            "unconfirmed_pid_keys": adapter["unconfirmed_pid_keys"],
            "unsupported_pid_keys": adapter["unsupported_pid_keys"],
        }))
    }).collect()
}
