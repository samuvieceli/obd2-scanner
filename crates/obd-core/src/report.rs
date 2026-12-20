//! Summary of a recording for the diagnostic report: minimum, average and
//! maximum of each parameter, the interpretation findings seen along the
//! whole trip, and a light copy of the main parameters for the charts.
//!
//! Everything comes from the recording alone, so the report can be made
//! again later from a saved file, with the car far away.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::elm327::VehicleIdentity;
use crate::interpret::{Interpreter, RUNNING_RPM, Severity};
use crate::session::{Session, Snapshot};

/// Parameters drawn in the report, in this order of preference.
pub const CHART_KEYS: [&str; 9] = [
    "rpm",
    "speed",
    "coolant_temp",
    "engine_load",
    "stft_b1",
    "ltft_b1",
    "battery_voltage",
    "maf",
    "o2_b1s1",
];
/// Most charts in one report.
pub const MAX_CHARTS: usize = 6;
/// Time slices per chart; each keeps its lowest and highest value, so short
/// peaks still show.
const CHART_SLICES: usize = 300;
/// How often (recording time) the interpretation rules are checked, the
/// same pace as during live reading.
const EVALUATE_EVERY_MS: u64 = 1000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ParamStats {
    pub key: String,
    pub unit: String,
    pub min: f64,
    pub avg: f64,
    pub max: f64,
    /// Number of readings.
    pub count: usize,
    #[serde(default)]
    pub missing_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_frame_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_frame_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_gap_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_hz: Option<f64>,
    pub p05: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median: Option<f64>,
    pub p95: f64,
    pub std_dev: f64,
    pub time_avg: Option<f64>,
    pub covered_s: f64,
    pub sources: Vec<u32>,
    pub unknown_sources: usize,
    pub phases: PhaseRanges,
    /// Only on `calc_economy`: the same statistics in L/100 km, worked out
    /// from each positive reading (100 / km/L) before aggregating. Economy is
    /// not linear in L/100 km, so the km/L figures cannot be converted after
    /// the fact (the range flips, the average and the deviation are wrong).
    /// Missing in reports from earlier versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reciprocal: Option<Box<ParamStats>>,
}

/// Unit of [`ParamStats::reciprocal`].
pub const LITERS_PER_100KM: &str = "L/100 km";
/// Private key of the L/100 km totals while the frames are read; never a
/// parameter of its own in the report.
const ECONOMY_L100: &str = "calc_economy\u{0}l100";

#[derive(Debug, PartialEq)]
pub struct SampleStats {
    pub min: f64,
    pub mean: f64,
    pub max: f64,
    pub p05: f64,
    pub median: f64,
    pub p95: f64,
    pub std_dev: f64,
}

/// Summarizes finite samples with the same linear percentiles and population
/// deviation as the recording charts. Sorting also makes the mean and the
/// running sum of squared deviations independent of the input order.
pub fn summarize_samples(values: &mut [f64]) -> Option<SampleStats> {
    let mut len = 0;
    for i in 0..values.len() {
        if values[i].is_finite() {
            values.swap(len, i);
            len += 1;
        }
    }
    let values = &mut values[..len];
    if values.is_empty() {
        return None;
    }
    values.sort_unstable_by(f64::total_cmp);
    let mut mean = 0.0;
    let mut squares = 0.0;
    for (i, &value) in values.iter().enumerate() {
        let delta = value - mean;
        mean += delta / (i + 1) as f64;
        squares += delta * (value - mean);
    }
    let percentile = |p: f64| {
        let position = p * (values.len() - 1) as f64;
        let lower = position.floor() as usize;
        values[lower]
            + (values[position.ceil() as usize] - values[lower]) * (position - lower as f64)
    };
    Some(SampleStats {
        min: values[0],
        mean,
        max: values[values.len() - 1],
        p05: percentile(0.05),
        median: percentile(0.5),
        p95: percentile(0.95),
        std_dev: (squares / values.len() as f64).max(0.0).sqrt(),
    })
}

#[cfg(test)]
#[test]
fn sample_statistics_match_the_chart_fixtures() {
    #[derive(serde::Deserialize)]
    struct Fixture {
        values: Vec<f64>,
        mean: f64,
        p05: f64,
        p95: f64,
        std_dev: f64,
    }
    let fixtures: Vec<Fixture> =
        serde_json::from_str(include_str!("../tests/fixtures/sample_statistics.json")).unwrap();
    assert!(summarize_samples(&mut []).is_none());
    assert!(summarize_samples(&mut [f64::NAN, f64::INFINITY, f64::NEG_INFINITY]).is_none());
    let mixed = summarize_samples(&mut [1.0, f64::NAN, 5.0, f64::INFINITY, 3.0, f64::NEG_INFINITY])
        .unwrap();
    let clean = summarize_samples(&mut [1.0, 3.0, 5.0]).unwrap();
    assert_eq!(mixed, clean);
    for mut fixture in fixtures {
        let stats = summarize_samples(&mut fixture.values).unwrap();
        for (actual, expected) in [
            (stats.mean, fixture.mean),
            (stats.p05, fixture.p05),
            (stats.p95, fixture.p95),
            (stats.std_dev, fixture.std_dev),
        ] {
            assert!((actual - expected).abs() < 1e-12, "{actual} != {expected}");
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Range {
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PhaseRanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_or_starting: Option<Range>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub running: Option<Range>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unknown: Option<Range>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Coverage {
    pub from_s: f64,
    pub to_s: f64,
    pub keys: BTreeSet<String>,
    pub precise_frames: usize,
    pub frames: usize,
}

/// A finding seen during the recording.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TripFinding {
    pub id: String,
    /// Worst severity reached.
    pub severity: Severity,
    /// Values at the first moment the worst severity was reached.
    pub values: BTreeMap<String, f64>,
    /// First and last time it was seen, seconds since the start.
    pub first_s: f64,
    pub last_s: f64,
    /// Roughly how many seconds it was present.
    pub seconds: u32,
    pub episodes: u32,
    /// Possible causes and clues at that same moment (see [`crate::interpret::Finding`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clues: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChartSeries {
    pub key: String,
    pub unit: String,
    /// Seconds since the start.
    pub t: Vec<f64>,
    pub v: Vec<f64>,
}

/// Everything the report needs from a recording (the frames themselves are
/// left out: a long recording would be heavy to hand to the screen).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordingReport {
    pub app_version: String,
    pub started_at_unix_ms: u64,
    pub adapter: String,
    pub protocol: String,
    pub vehicle: VehicleIdentity,
    pub duration_s: f64,
    pub frames: usize,
    pub marks: Vec<u64>,
    /// Faults noticed automatically during the session.
    pub events: Vec<crate::session::Event>,
    pub diagnostics: Vec<Snapshot>,
    /// In catalog order.
    pub stats: Vec<ParamStats>,
    pub coverage: Vec<Coverage>,
    /// Most serious first, then by first appearance.
    pub findings: Vec<TripFinding>,
    pub mixture_evaluated: bool,
    pub charts: Vec<ChartSeries>,
}

impl RecordingReport {
    pub fn from_session(s: &Session) -> Self {
        let unit = |key: &str| match key {
            "calc_fuel_flow" => "L/h".to_owned(),
            "calc_economy" => "km/L".to_owned(),
            _ => s
                .pids
                .iter()
                .find(|p| p.key == key)
                .map(|p| p.unit.clone())
                .unwrap_or_default(),
        };
        let (mut raw_stats, coverage) = stats_and_coverage(s);
        let reciprocal = raw_stats
            .iter()
            .position(|(k, _)| *k == ECONOMY_L100)
            .map(|i| raw_stats.remove(i).1)
            .and_then(|v| param_stats("calc_economy", LITERS_PER_100KM.to_owned(), v))
            .map(Box::new);
        let chart_bounds: std::collections::HashMap<&str, (u64, u64)> = raw_stats
            .iter()
            .filter_map(|(k, v)| {
                if v.values.len() < 2 {
                    None
                } else {
                    Some((*k, (v.first_ms?, v.last_sample_ms?)))
                }
            })
            .collect();
        let charts = charts_single_pass(s, &chart_bounds, &unit);
        let mut stats: Vec<ParamStats> = raw_stats
            .into_iter()
            .filter_map(|(key, v)| param_stats(key, unit(key), v))
            .collect();
        if let Some(economy) = stats.iter_mut().find(|x| x.key == "calc_economy") {
            economy.reciprocal = reciprocal;
        }
        let (findings, mixture_evaluated) = trip_findings(s);
        Self {
            app_version: s.app_version.clone(),
            started_at_unix_ms: s.started_at_unix_ms,
            adapter: s.adapter.clone(),
            protocol: s.protocol.clone(),
            vehicle: s.vehicle.clone(),
            duration_s: s.duration_s(),
            frames: s.frames.len(),
            marks: s.marks.clone(),
            events: s.events.clone(),
            diagnostics: s.diagnostics.clone(),
            stats,
            coverage,
            findings,
            mixture_evaluated,
            charts,
        }
    }
}

/// The report line of one parameter from its totals; None without readings.
fn param_stats(key: &str, unit: String, mut v: Totals) -> Option<ParamStats> {
    let observed_hz = v.observed_hz();
    let numbers = summarize_samples(&mut v.values)?;
    Some(ParamStats {
        unit,
        key: key.to_string(),
        min: numbers.min,
        avg: numbers.mean,
        max: numbers.max,
        count: v.values.len(),
        missing_count: v.missing_count,
        first_frame_ms: v.first_ms,
        last_frame_ms: v.last_sample_ms,
        max_gap_ms: v.max_gap_ms,
        observed_hz,
        p05: numbers.p05,
        median: Some(numbers.median),
        p95: numbers.p95,
        std_dev: numbers.std_dev,
        time_avg: (v.covered_ms > 0).then(|| v.integral / v.covered_ms as f64),
        covered_s: v.covered_ms as f64 / 1000.0,
        sources: v.sources.into_iter().collect(),
        unknown_sources: v.unknown_sources,
        phases: v.phases,
        reciprocal: None,
    })
}

#[derive(Default)]
struct Totals {
    values: Vec<f64>,
    missing_count: usize,
    first_ms: Option<u64>,
    last_sample_ms: Option<u64>,
    max_gap_ms: Option<u64>,
    last: Option<(u64, f64)>,
    integral: f64,
    covered_ms: u64,
    sources: BTreeSet<u32>,
    unknown_sources: usize,
    phases: PhaseRanges,
}

impl Totals {
    fn observed_hz(&self) -> Option<f64> {
        let span = self.last_sample_ms?.checked_sub(self.first_ms?)?;
        (span != 0).then(|| (self.values.len() - 1) as f64 * 1000.0 / span as f64)
    }
}

// Don't estimate values through interruptions or between isolated samples.
pub const COVERAGE_MAX_GAP_MS: u64 = 2500;
/// (seconds, value).
type Point = (f64, f64);

fn record_sample<'a>(
    acc: &mut BTreeMap<&'a str, Totals>,
    k: &'a str,
    v: f64,
    t_ms: u64,
    phase_rpm: Option<f64>,
    sender: Option<f64>,
) {
    if !v.is_finite() {
        return;
    }
    let e = acc.entry(k).or_default();
    let phase = match phase_rpm {
        Some(rpm) if rpm >= RUNNING_RPM => &mut e.phases.running,
        Some(_) => &mut e.phases.stopped_or_starting,
        None => &mut e.phases.unknown,
    };
    let range = phase.get_or_insert(Range { min: v, max: v });
    range.min = range.min.min(v);
    range.max = range.max.max(v);
    e.values.push(v);
    e.first_ms.get_or_insert(t_ms);
    if let Some(prev_t) = e.last_sample_ms.replace(t_ms) {
        let gap = t_ms.saturating_sub(prev_t);
        e.max_gap_ms = Some(e.max_gap_ms.unwrap_or(0).max(gap));
    }
    if let Some((t, previous)) = e.last {
        let dt = t_ms.saturating_sub(t);
        if dt <= COVERAGE_MAX_GAP_MS {
            let value = if k == "closed_loop_b1" {
                previous
            } else {
                (previous + v) / 2.0
            };
            e.integral += dt as f64 * value;
            e.covered_ms += dt;
        }
    }
    e.last = Some((t_ms, v));
    if let Some(sender) =
        sender.filter(|id| id.fract() == 0.0 && (0.0..=536_870_911.0).contains(id))
    {
        e.sources.insert(sender as u32);
    } else {
        e.unknown_sources += 1;
    }
}

/// One economy reading in km/L, and the same reading in L/100 km, converted
/// on its own. Standing still (0 km/L) has no L/100 km and ends that stretch,
/// as a gap does.
fn record_economy(
    acc: &mut BTreeMap<&str, Totals>,
    eco: f64,
    t_ms: u64,
    phase_rpm: Option<f64>,
    sender: Option<f64>,
) {
    if !eco.is_finite() {
        return;
    }
    record_sample(acc, "calc_economy", eco, t_ms, phase_rpm, sender);
    let l100 = 100.0 / eco;
    if eco > 0.0 && l100.is_finite() {
        record_sample(acc, ECONOMY_L100, l100, t_ms, phase_rpm, sender);
    } else if let Some(e) = acc.get_mut(ECONOMY_L100) {
        e.last = None;
    }
}

/// Totals per parameter (including derived fuel flow and economy) plus minute coverage in a single frame pass.
fn stats_and_coverage(s: &Session) -> (Vec<(&str, Totals)>, Vec<Coverage>) {
    let mut acc: BTreeMap<&str, Totals> = BTreeMap::new();
    let mut precise = false;
    let mut rpm = None;
    let mut fuel_tracker = crate::fuel::SessionFuelTracker::new(s.fuel_snapshot.as_ref());
    let mut prev_lph_some = false;
    let mut prev_eco_some = false;

    let cov_setup = s.frames.last().map(|last| {
        let step = 60_000.max(last.t_ms.div_ceil(120));
        let count = last.t_ms.div_ceil(step).max(1) as usize;
        let bins = (0..count)
            .map(|i| Coverage {
                from_s: (i as u64 * step) as f64 / 1000.0,
                to_s: ((i as u64 + 1).saturating_mul(step).min(last.t_ms)) as f64 / 1000.0,
                ..Coverage::default()
            })
            .collect::<Vec<_>>();
        (step, count, bins)
    });
    let mut cov = cov_setup;

    for f in &s.frames {
        if let Some((step, count, ref mut bins)) = cov {
            let bin = &mut bins[(f.t_ms / step).min(count as u64 - 1) as usize];
            bin.frames += 1;
            bin.precise_frames += usize::from(f.precise);
            for (key, value) in &f.values {
                if value.is_finite() && !bin.keys.contains(key) {
                    bin.keys.insert(key.to_owned());
                }
            }
        }

        if f.precise && !precise {
            rpm = None;
            for (key, totals) in &mut acc {
                if *key != "speed" {
                    totals.last = None;
                }
            }
        }
        precise = f.precise;
        for key in &f.missing {
            let e = acc.entry(key.as_str()).or_default();
            e.missing_count += 1;
            e.last = None;
            // The L/100 km totals follow the economy they come from.
            if key == "calc_economy" {
                let e = acc.entry(ECONOMY_L100).or_default();
                e.missing_count += 1;
                e.last = None;
            }
        }
        if f.missing.iter().any(|key| key == "rpm") {
            rpm = None;
        }
        if let Some(&value) = f.values.get("rpm") {
            rpm = (0.0..16_000.0).contains(&value).then_some((f.t_ms, value));
        }
        let phase_rpm = rpm
            .filter(|(t, _)| f.t_ms.saturating_sub(*t) <= COVERAGE_MAX_GAP_MS)
            .map(|(_, value)| value);
        for (k, &v) in &f.values {
            if k == "calc_economy" {
                record_economy(&mut acc, v, f.t_ms, phase_rpm, f.sources.get(k).copied());
            } else {
                record_sample(&mut acc, k, v, f.t_ms, phase_rpm, f.sources.get(k).copied());
            }
        }
        // A value saved in the frame wins over the one worked out from fuel
        // and speed (as in the Charts) and counts as that frame's reading.
        // A value the frame says is missing was already counted above.
        let saved = |key: &str| f.values.get(key).map(|v| v.is_finite());
        let said_missing = |key: &str| f.missing.iter().any(|k| k == key);

        let derived = fuel_tracker.push(f);
        if let Some(finite) = saved("calc_fuel_flow") {
            prev_lph_some = finite;
        } else if said_missing("calc_fuel_flow") {
            prev_lph_some = false;
        } else if derived.fuel_touched {
            if let Some(lph) = derived.lph {
                record_sample(&mut acc, "calc_fuel_flow", lph, f.t_ms, phase_rpm, None);
            } else if prev_lph_some {
                let e = acc.entry("calc_fuel_flow").or_default();
                e.missing_count += 1;
                e.last = None;
            }
            prev_lph_some = derived.lph.is_some();
        }
        if let Some(finite) = saved("calc_economy") {
            prev_eco_some = finite;
        } else if said_missing("calc_economy") {
            prev_eco_some = false;
        } else if derived.speed_touched {
            if let Some(eco) = derived.economy {
                record_economy(&mut acc, eco, f.t_ms, phase_rpm, None);
            } else if prev_eco_some {
                for key in ["calc_economy", ECONOMY_L100] {
                    let e = acc.entry(key).or_default();
                    e.missing_count += 1;
                    e.last = None;
                }
            }
            prev_eco_some = derived.economy.is_some();
        }
    }

    let order = |k: &str| {
        s.pids
            .iter()
            .position(|p| p.key == k)
            .unwrap_or_else(|| match k {
                "calc_fuel_flow" => s.pids.len(),
                "calc_economy" => s.pids.len() + 1,
                _ => usize::MAX,
            })
    };
    let mut out: Vec<_> = acc.into_iter().collect();
    out.sort_by_key(|(k, _)| order(k));

    let mut merged: Vec<Coverage> = Vec::new();
    if let Some((_, _, bins)) = cov {
        for bin in bins {
            match merged.last_mut() {
                Some(previous)
                    if previous.keys == bin.keys
                        && (previous.precise_frames == 0) == (bin.precise_frames == 0) =>
                {
                    previous.to_s = bin.to_s;
                    previous.frames += bin.frames;
                    previous.precise_frames += bin.precise_frames;
                }
                _ => merged.push(bin),
            }
        }
    }
    (out, merged)
}

#[cfg(test)]
fn coverage(s: &Session) -> Vec<Coverage> {
    stats_and_coverage(s).1
}

/// Lowest and highest value of each time slice across all chart keys in a single frame pass.
fn charts_single_pass(
    s: &Session,
    bounds: &std::collections::HashMap<&str, (u64, u64)>,
    unit: &impl Fn(&str) -> String,
) -> Vec<ChartSeries> {
    struct Acc<'a> {
        key: &'a str,
        t0: f64,
        span: f64,
        slices: Vec<Option<(Point, Point)>>,
    }
    let mut accs: Vec<Acc<'_>> = CHART_KEYS
        .into_iter()
        .filter_map(|key| {
            let &(first_ms, last_ms) = bounds.get(key)?;
            let t0 = first_ms as f64 / 1000.0;
            let t1 = last_ms as f64 / 1000.0;
            Some(Acc {
                key,
                t0,
                span: (t1 - t0).max(1e-9),
                slices: vec![None; CHART_SLICES],
            })
        })
        .take(MAX_CHARTS)
        .collect();
    if accs.is_empty() {
        return Vec::new();
    }
    for f in &s.frames {
        let ts = f.t_ms as f64 / 1000.0;
        for acc in &mut accs {
            if let Some(&val) = f.values.get(acc.key).filter(|v| v.is_finite()) {
                let p = (ts, val);
                let i = (((ts - acc.t0) / acc.span) * CHART_SLICES as f64) as usize;
                let slot = &mut acc.slices[i.min(CHART_SLICES - 1)];
                *slot = Some(match *slot {
                    None => (p, p),
                    Some((lo, hi)) => (
                        if p.1 < lo.1 { p } else { lo },
                        if p.1 > hi.1 { p } else { hi },
                    ),
                });
            }
        }
    }
    accs.into_iter()
        .map(|acc| {
            let mut t = Vec::new();
            let mut v = Vec::new();
            for (lo, hi) in acc.slices.into_iter().flatten() {
                let pair = if lo.0 <= hi.0 { [lo, hi] } else { [hi, lo] };
                for (i, p) in pair.iter().enumerate() {
                    if i == 1 && pair[0] == pair[1] {
                        break;
                    }
                    t.push(p.0);
                    v.push(p.1);
                }
            }
            ChartSeries {
                key: acc.key.to_string(),
                unit: unit(acc.key),
                t,
                v,
            }
        })
        .collect()
}

/// Rounds accumulated milliseconds to whole seconds (minimum 1 s) without
/// `u64` addition overflow or `u32` truncation.
fn rounded_seconds(total_ms: u64) -> u32 {
    let rounded = (total_ms / 1000).saturating_add(u64::from(total_ms % 1000 >= 500));
    u32::try_from(rounded.max(1)).unwrap_or(u32::MAX)
}

/// Replays the recording through the interpretation rules, checking them
/// every second of recording time as live reading does, and keeps every
/// finding seen along the way.
fn trip_findings(s: &Session) -> (Vec<TripFinding>, bool) {
    let mut interpreter = Interpreter::new();
    let mut seen: Vec<TripFinding> = Vec::new();
    let mut active: BTreeSet<String> = BTreeSet::new();
    let mut elapsed_ms: BTreeMap<String, u64> = BTreeMap::new();
    let mut prev_eval_ms: Option<u64> = None;
    let mut prev_frame_ms: Option<u64> = None;
    let mut next_eval = EVALUATE_EVERY_MS;
    let mut last_eval = None;
    let mut mixture_evaluated = false;
    let mut collect = |interpreter: &mut Interpreter,
                       t_ms: u64,
                       seen: &mut Vec<TripFinding>,
                       active: &mut BTreeSet<String>,
                       prev_eval_ms: &mut Option<u64>| {
        let t_s = t_ms as f64 / 1000.0;
        let dt_ms = prev_eval_ms.map_or(EVALUATE_EVERY_MS, |prev| t_ms.saturating_sub(prev));
        *prev_eval_ms = Some(t_ms);
        interpreter.mark_missing(t_s, &[]);
        let findings = interpreter.evaluate();
        mixture_evaluated |= findings
            .iter()
            .any(|f| f.id.starts_with("mixture_") && !f.id.starts_with("mixture_unverified_"));
        let mut now_active = BTreeSet::new();
        for f in findings
            .into_iter()
            .filter(|f| f.severity > Severity::Ok && interpreter.confirmed_now(&f.id))
        {
            let was_active = active.contains(&f.id);
            let step_ms = if was_active {
                dt_ms
            } else {
                EVALUATE_EVERY_MS.min(dt_ms.max(1))
            };
            let total_ms = elapsed_ms
                .entry(f.id.clone())
                .and_modify(|ms| *ms = ms.saturating_add(step_ms))
                .or_insert(step_ms);
            let total_s = rounded_seconds(*total_ms);
            now_active.insert(f.id.clone());
            match seen.iter_mut().find(|x| x.id == f.id) {
                Some(x) => {
                    if !was_active {
                        x.episodes += 1;
                    }
                    x.last_s = t_s;
                    x.seconds = total_s;
                    if f.severity > x.severity {
                        x.severity = f.severity;
                        x.values = f.values;
                        x.causes = f.causes;
                        x.clues = f.clues;
                    }
                }
                None => seen.push(TripFinding {
                    id: f.id,
                    severity: f.severity,
                    values: f.values,
                    first_s: t_s,
                    last_s: t_s,
                    seconds: total_s,
                    episodes: 1,
                    causes: f.causes,
                    clues: f.clues,
                }),
            }
        }
        *active = now_active;
    };
    for f in &s.frames {
        let t = f.t_ms as f64 / 1000.0;
        let is_full_gap = prev_frame_ms.is_some_and(|prev_ms| {
            let gap_s = f.t_ms.saturating_sub(prev_ms) as f64 / 1000.0;
            gap_s > interpreter.continuity_limit_s()
        });
        let has_expired = prev_frame_ms.is_some() && interpreter.has_expiring_series_at(t);
        if is_full_gap || has_expired {
            if let Some(prev_ms) = prev_frame_ms
                && last_eval != Some(prev_ms)
            {
                collect(
                    &mut interpreter,
                    prev_ms,
                    &mut seen,
                    &mut active,
                    &mut prev_eval_ms,
                );
            }
            // Advance past the gap before pushing the new frame so every series
            // that went stale under its own cadence drops hysteresis and the
            // unobserved span is never summed into expired findings.
            interpreter.mark_missing(t, &[]);
            let still_active: BTreeSet<String> = if is_full_gap {
                interpreter.evaluate();
                BTreeSet::new()
            } else {
                interpreter
                    .evaluate()
                    .into_iter()
                    .filter(|r| r.severity > Severity::Ok && interpreter.confirmed_now(&r.id))
                    .map(|r| r.id)
                    .collect()
            };
            active.retain(|id| still_active.contains(id));
            if active.is_empty() {
                prev_eval_ms = Some(f.t_ms);
            }
            last_eval = None;
            next_eval = (f.t_ms / EVALUATE_EVERY_MS)
                .saturating_add(1)
                .saturating_mul(EVALUATE_EVERY_MS);
        } else if f.t_ms >= next_eval {
            let eval_ms = prev_frame_ms
                .map_or(next_eval, |prev_ms| next_eval.max(prev_ms))
                .min(f.t_ms);
            collect(
                &mut interpreter,
                eval_ms,
                &mut seen,
                &mut active,
                &mut prev_eval_ms,
            );
            last_eval = Some(eval_ms);
            next_eval = (f.t_ms / EVALUATE_EVERY_MS)
                .saturating_add(1)
                .saturating_mul(EVALUATE_EVERY_MS);
        }
        interpreter.push_frame(f);
        prev_frame_ms = Some(f.t_ms);
    }
    if let Some(f) = s.frames.last().filter(|f| Some(f.t_ms) != last_eval) {
        collect(
            &mut interpreter,
            f.t_ms,
            &mut seen,
            &mut active,
            &mut prev_eval_ms,
        );
    }
    // Stable sort: same severity keeps the order of first appearance.
    seen.sort_by_key(|f| std::cmp::Reverse(f.severity));
    (seen, mixture_evaluated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pid::find_by_key;
    use crate::session::Frame;

    fn session(frames: Vec<Frame>) -> Session {
        Session {
            pids: ["rpm", "speed", "coolant_temp"]
                .iter()
                .map(|k| find_by_key(k).unwrap().meta())
                .collect(),
            frames,
            ..Default::default()
        }
    }

    /// Economy samples of 10, 20 and 5 km/L at 0, 1 and 3 s (4 L/h at 40, 80
    /// and 20 km/h): vector B of the 0c059e1 audit plan.
    fn economy_session(times_and_speeds: &[(u64, f64)]) -> Session {
        session(
            times_and_speeds
                .iter()
                .map(|&(t_ms, speed)| Frame {
                    t_ms,
                    values: [("rpm", 1800.0), ("fuel_rate", 4.0), ("speed", speed)].into(),
                    ..Frame::default()
                })
                .collect(),
        )
    }

    fn economy(r: &RecordingReport) -> &ParamStats {
        r.stats.iter().find(|x| x.key == "calc_economy").unwrap()
    }

    #[test]
    fn economy_in_liters_per_100km_is_worked_out_per_reading() {
        let r = RecordingReport::from_session(&economy_session(&[
            (0, 40.0),
            (1000, 80.0),
            (3000, 20.0),
        ]));
        let km_l = economy(&r);
        assert_eq!((km_l.min, km_l.max, km_l.count), (5.0, 20.0, 3));
        let l100 = km_l.reciprocal.as_deref().expect("L/100 km statistics");
        assert_eq!(l100.unit, LITERS_PER_100KM);
        assert_eq!(l100.key, "calc_economy");
        let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} != {b}");
        close(l100.min, 5.0);
        close(l100.max, 20.0);
        close(l100.avg, 35.0 / 3.0);
        close(l100.median.unwrap(), 10.0);
        close(l100.p05, 5.5);
        close(l100.p95, 19.0);
        close(l100.std_dev, 6.236_095_644_623_235);
        close(l100.time_avg.unwrap(), 65.0 / 6.0);
        close(l100.covered_s, 3.0);
        assert_eq!(l100.count, 3);
        assert!(l100.reciprocal.is_none());
        // Never a parameter of its own.
        assert_eq!(
            r.stats.iter().filter(|x| x.key == "calc_economy").count(),
            1
        );
        assert!(r.stats.iter().all(|x| !x.key.contains('\u{0}')));
        assert!(r.charts.iter().all(|c| !c.key.contains('\u{0}')));
    }

    #[test]
    fn economy_liters_per_100km_two_samples_and_gaps() {
        // Vector A: 10 and 11 km/L one second apart.
        let r = RecordingReport::from_session(&economy_session(&[(0, 40.0), (1000, 44.0)]));
        let l100 = economy(&r).reciprocal.as_deref().unwrap();
        let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} != {b}");
        close(l100.min, 100.0 / 11.0);
        close(l100.max, 10.0);
        close(l100.std_dev, 0.454_545);
        close(l100.time_avg.unwrap(), 9.545_455);
        // 2.5 s between readings still counts as covered time; 2.501 s does not.
        let r = RecordingReport::from_session(&economy_session(&[(0, 40.0), (2500, 40.0)]));
        close(economy(&r).reciprocal.as_deref().unwrap().covered_s, 2.5);
        let r = RecordingReport::from_session(&economy_session(&[(0, 40.0), (2501, 40.0)]));
        let l100 = economy(&r).reciprocal.as_deref().unwrap();
        assert_eq!((l100.covered_s, l100.time_avg), (0.0, None));
        // Standing still: no economy, so no L/100 km statistics.
        let r = RecordingReport::from_session(&economy_session(&[(0, 0.0), (1000, 0.0)]));
        assert!(r.stats.iter().all(|x| x.key != "calc_economy"));
    }

    #[test]
    fn a_saved_economy_wins_over_the_derived_one_and_counts_once() {
        // Saved 20 km/L next to 4 L/h at 40 km/h (10 km/L derived): the Charts show 20.
        let s = session(vec![Frame {
            t_ms: 0,
            values: [
                ("rpm", 1800.0),
                ("fuel_rate", 4.0),
                ("speed", 40.0),
                ("calc_economy", 20.0),
            ]
            .into(),
            ..Frame::default()
        }]);
        let r = RecordingReport::from_session(&s);
        let km_l = economy(&r);
        assert_eq!((km_l.count, km_l.min, km_l.max), (1, 20.0, 20.0));
        let l100 = km_l.reciprocal.as_deref().unwrap();
        assert_eq!((l100.count, l100.min, l100.max), (1, 5.0, 5.0));
    }

    #[test]
    fn a_saved_economy_alone_also_has_l100km() {
        let s = session(vec![
            Frame {
                t_ms: 0,
                values: [("calc_economy", 20.0)].into(),
                ..Frame::default()
            },
            Frame {
                t_ms: 1000,
                values: [("calc_economy", 10.0)].into(),
                ..Frame::default()
            },
        ]);
        let l100 = economy(&RecordingReport::from_session(&s))
            .reciprocal
            .as_deref()
            .cloned()
            .expect("L/100 km from saved economy");
        assert_eq!((l100.min, l100.max, l100.count), (5.0, 10.0, 2));
        assert_eq!(l100.covered_s, 1.0);
    }

    #[test]
    fn a_missing_economy_ends_the_l100km_stretch_too() {
        let s = session(vec![
            Frame {
                t_ms: 0,
                values: [("calc_economy", 20.0)].into(),
                ..Frame::default()
            },
            Frame {
                t_ms: 500,
                missing: ["calc_economy".into()].into(),
                ..Frame::default()
            },
            Frame {
                t_ms: 1000,
                values: [("calc_economy", 10.0)].into(),
                ..Frame::default()
            },
        ]);
        let km_l = economy(&RecordingReport::from_session(&s)).clone();
        let l100 = km_l.reciprocal.as_deref().unwrap();
        assert_eq!((km_l.covered_s, l100.covered_s), (0.0, 0.0));
        assert_eq!(l100.missing_count, 1);
    }

    fn fuel_frame(t_ms: u64, speed: Option<f64>, saved: Option<f64>, missing: &[&str]) -> Frame {
        let mut values: Vec<(&str, f64)> = vec![("rpm", 1800.0), ("fuel_rate", 4.0)];
        values.extend(speed.map(|v| ("speed", v)));
        values.extend(saved.map(|v| ("calc_economy", v)));
        Frame {
            t_ms,
            values: values.into_iter().collect(),
            missing: missing.iter().map(|k| (*k).into()).collect(),
            ..Frame::default()
        }
    }

    #[test]
    fn a_speed_gap_after_a_saved_economy_ends_the_stretch() {
        // Codex case: 10 km/L saved at 0 s, speed missing at 0.5 s, 20 km/h at 1 and 2 s.
        let report = |saved| {
            RecordingReport::from_session(&session(vec![
                fuel_frame(0, Some(40.0), saved, &[]),
                fuel_frame(500, None, None, &["speed"]),
                fuel_frame(1000, Some(20.0), None, &[]),
                fuel_frame(2000, Some(20.0), None, &[]),
            ]))
        };
        for saved in [Some(10.0), None] {
            let r = report(saved);
            let km_l = economy(&r);
            let l100 = km_l.reciprocal.as_deref().unwrap();
            assert_eq!(
                (km_l.covered_s, l100.covered_s),
                (1.0, 1.0),
                "saved {saved:?}"
            );
            assert!(
                (l100.time_avg.unwrap() - 20.0).abs() < 1e-9,
                "saved {saved:?}"
            );
            assert_eq!(
                (km_l.missing_count, l100.missing_count),
                (1, 1),
                "saved {saved:?}"
            );
        }
    }

    #[test]
    fn a_frame_missing_speed_and_economy_counts_one_missing_reading() {
        // Codex case: derived economy, then speed and calc_economy both said missing.
        let r = RecordingReport::from_session(&session(vec![
            fuel_frame(0, Some(40.0), None, &[]),
            fuel_frame(500, None, None, &["speed", "calc_economy"]),
            fuel_frame(1000, Some(40.0), None, &[]),
        ]));
        let km_l = economy(&r);
        let l100 = km_l.reciprocal.as_deref().unwrap();
        assert_eq!((km_l.missing_count, l100.missing_count), (1, 1));
        assert_eq!((km_l.covered_s, l100.covered_s), (0.0, 0.0));
        assert_eq!((km_l.count, l100.count), (2, 2));
    }

    #[test]
    fn a_saved_flow_counts_once_and_a_gap_after_it_ends_the_stretch() {
        let flow = |t_ms, saved: Option<f64>, missing: &[&str]| {
            let mut values: Vec<(&str, f64)> = vec![("rpm", 1800.0), ("speed", 40.0)];
            if !missing.contains(&"fuel_rate") {
                values.push(("fuel_rate", 4.0));
            }
            values.extend(saved.map(|v| ("calc_fuel_flow", v)));
            Frame {
                t_ms,
                values: values.into_iter().collect(),
                missing: missing.iter().map(|k| (*k).into()).collect(),
                ..Frame::default()
            }
        };
        let r = RecordingReport::from_session(&session(vec![
            flow(0, Some(5.0), &[]),
            flow(500, None, &["fuel_rate"]),
            flow(1000, None, &[]),
        ]));
        let lph = r.stats.iter().find(|x| x.key == "calc_fuel_flow").unwrap();
        assert_eq!((lph.count, lph.min, lph.max), (2, 4.0, 5.0));
        assert_eq!(lph.covered_s, 0.0);
    }

    #[test]
    fn reports_from_earlier_versions_read_without_l100km() {
        let r = RecordingReport::from_session(&economy_session(&[(0, 40.0), (1000, 44.0)]));
        let mut json = serde_json::to_value(&r).unwrap();
        for stat in json["stats"].as_array_mut().unwrap() {
            stat.as_object_mut().unwrap().remove("reciprocal");
        }
        let old: RecordingReport = serde_json::from_value(json).unwrap();
        assert!(economy(&old).reciprocal.is_none());
        let rpm = old.stats.iter().find(|x| x.key == "rpm").unwrap();
        assert!(!serde_json::to_string(rpm).unwrap().contains("reciprocal"));
    }

    #[test]
    fn min_average_and_max_per_parameter() {
        let s = session(vec![
            Frame {
                t_ms: 0,
                values: [("speed", 0.0), ("rpm", 800.0)].into(),
                ..Frame::default()
            },
            Frame {
                t_ms: 500,
                values: [("rpm", 1200.0)].into(),
                ..Frame::default()
            },
            Frame {
                t_ms: 1000,
                values: [("rpm", 1000.0), ("speed", 30.0)].into(),
                ..Frame::default()
            },
        ]);
        let r = RecordingReport::from_session(&s);
        // Catalog order: rpm before speed.
        assert_eq!(r.stats[0].key, "rpm");
        assert_eq!(r.stats[0].unit, "rpm");
        assert_eq!(
            (r.stats[0].min, r.stats[0].avg, r.stats[0].max),
            (800.0, 1000.0, 1200.0)
        );
        assert_eq!(r.stats[0].count, 3);
        assert_eq!(
            (r.stats[1].min, r.stats[1].max, r.stats[1].count),
            (0.0, 30.0, 2)
        );
        assert_eq!(r.frames, 3);
        assert_eq!(r.duration_s, 1.0);
        // Charts follow the preference order and skip what was not recorded.
        let keys: Vec<_> = r.charts.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["rpm", "speed"]);
    }

    #[test]
    fn coverage_and_time_average_leave_large_sensor_gaps_out() {
        let speed = |t_ms, v, precise| Frame {
            t_ms,
            values: [("speed", v)].into_iter().collect(),
            sources: [("speed", f64::from(0x7E8))].into_iter().collect(),
            precise,
            ..Frame::default()
        };
        let s = session(vec![
            speed(0, 20.0, false),
            speed(1000, 40.0, true),
            speed(60_000, 100.0, false),
        ]);
        let r = RecordingReport::from_session(&s);
        assert_eq!(r.stats[0].count, 3);
        assert_eq!(r.stats[0].time_avg, Some(30.0));
        assert_eq!(r.stats[0].covered_s, 1.0);
        assert_eq!(r.stats[0].sources, [0x7E8]);
        assert_eq!(r.coverage[0].precise_frames, 1);
        assert!(r.coverage[0].keys.contains("speed"));
    }

    #[test]
    fn coverage_does_not_bridge_explicitly_missing_values() {
        let rpm = |t_ms, value| Frame {
            t_ms,
            values: [("rpm", value)].into_iter().collect(),
            ..Frame::default()
        };
        let r = RecordingReport::from_session(&session(vec![
            rpm(0, 800.0),
            Frame {
                t_ms: 500,
                missing: vec!["rpm".into()].into_boxed_slice(),
                ..Frame::default()
            },
            rpm(1000, 1000.0),
            rpm(1500, 1200.0),
        ]));
        assert_eq!(r.stats[0].covered_s, 0.5);
        assert_eq!(r.stats[0].time_avg, Some(1100.0));
    }

    #[test]
    fn separates_startup_extrema_and_does_not_guess_with_missing_or_old_rpm() {
        let frame = |t_ms, rpm, oxygen| {
            let mut values: Vec<(&str, f64)> = vec![("o2_b1s1", oxygen)];
            if let Some(rpm) = rpm {
                values.push(("rpm", rpm));
            }
            Frame {
                t_ms,
                values: values.into_iter().collect(),
                ..Frame::default()
            }
        };
        let mut missing = frame(1600, None, 0.8);
        missing.missing = vec!["rpm".into()].into_boxed_slice();
        let s = session(vec![
            frame(0, Some(0.0), 1.275),
            frame(300, Some(200.0), 1.2),
            frame(1000, Some(800.0), 0.2),
            frame(1500, None, 0.4),
            missing,
            frame(2000, Some(900.0), 0.5),
            frame(5000, None, 1.0),
        ]);
        let r = RecordingReport::from_session(&s);
        let oxygen = r.stats.iter().find(|s| s.key == "o2_b1s1").unwrap();
        assert_eq!(
            oxygen.phases.stopped_or_starting,
            Some(Range {
                min: 1.2,
                max: 1.275
            })
        );
        assert_eq!(oxygen.phases.running, Some(Range { min: 0.2, max: 0.5 }));
        assert_eq!(oxygen.phases.unknown, Some(Range { min: 0.8, max: 1.0 }));
        assert_eq!((oxygen.count, oxygen.max), (7, 1.275));
        assert!(
            r.charts
                .iter()
                .any(|c| c.key == "o2_b1s1" && c.v.contains(&1.275))
        );
    }

    #[test]
    fn combines_only_adjacent_coverage_with_the_same_sensors_and_mode() {
        let frame = |t_ms, precise| Frame {
            t_ms,
            precise,
            values: [("speed", 30.0)].into(),
            ..Frame::default()
        };
        let s = session(vec![
            frame(0, false),
            frame(60_000, false),
            frame(180_000, false),
            frame(240_000, true),
            frame(300_000, true),
        ]);
        let bins = coverage(&s);
        assert_eq!(bins.len(), 4);
        assert_eq!(
            (bins[0].from_s, bins[0].to_s, bins[0].frames),
            (0.0, 120.0, 2)
        );
        assert!(bins[1].keys.is_empty());
        assert_eq!((bins[2].from_s, bins[2].to_s), (180.0, 240.0));
        assert_eq!(
            (bins[3].from_s, bins[3].to_s, bins[3].precise_frames),
            (240.0, 300.0, 2)
        );
    }

    #[test]
    fn absence_of_mixture_findings_distinguishes_missing_data_from_a_normal_check() {
        let drive = |coolant| {
            session(
                (0..90)
                    .map(|i| {
                        let mut values = vec![
                            ("rpm", 1800.0),
                            ("closed_loop_b1", 1.0),
                            ("stft_b1", 0.0),
                            ("ltft_b1", 0.0),
                        ];
                        if coolant {
                            values.push(("coolant_temp", 90.0));
                        }
                        Frame {
                            t_ms: i * 1000,
                            values: values.into_iter().collect(),
                            ..Frame::default()
                        }
                    })
                    .collect(),
            )
        };
        assert!(!RecordingReport::from_session(&drive(false)).mixture_evaluated);
        let report = RecordingReport::from_session(&drive(true));
        assert!(report.mixture_evaluated);
        assert!(!report.findings.iter().any(|f| f.id.starts_with("mixture_")));
    }

    #[test]
    fn long_charts_are_thinned_but_keep_peaks() {
        let frames = (0..10_000u64)
            .map(|i| Frame {
                t_ms: i * 100,
                values: [("rpm", if i == 5_000 { 6500.0 } else { 800.0 })].into(),
                ..Frame::default()
            })
            .collect();
        let r = RecordingReport::from_session(&session(frames));
        let c = &r.charts[0];
        assert!(c.t.len() <= 2 * CHART_SLICES);
        assert!(c.v.contains(&6500.0));
        assert!(c.t.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn findings_cover_the_whole_trip() {
        // Engine overheating for a while in the middle, then back to normal:
        // the live screen would no longer show it at the end, the report does.
        let mut frames = Vec::new();
        for i in 0..300u64 {
            let temp = if (100..160).contains(&i) { 118.0 } else { 90.0 };
            frames.push(Frame {
                t_ms: i * 1000,
                values: [("rpm", 900.0), ("coolant_temp", temp), ("speed", 0.0)].into(),
                ..Frame::default()
            });
        }
        let s = session(frames);
        let (found, _) = trip_findings(&s);
        let hot = found
            .iter()
            .find(|f| f.id.starts_with("coolant"))
            .expect("overheating finding");
        assert!(hot.severity >= Severity::Warning);
        assert!(hot.first_s >= 100.0 && hot.last_s < 200.0);
        assert!(hot.seconds >= 30);
        // Worst first.
        assert!(found.windows(2).all(|w| w[0].severity >= w[1].severity));
    }

    #[test]
    fn empty_recording() {
        let r = RecordingReport::from_session(&Session::default());
        assert!(r.stats.is_empty() && r.findings.is_empty() && r.charts.is_empty());
    }

    #[test]
    fn slow_adapter_findings_keep_single_episode_and_accumulate_real_dt() {
        // 6 s cadence: two distinct overheating episodes separated by normal temp.
        let mut frames = Vec::new();
        for step in 0..45u64 {
            let t_s = step * 6;
            let temp = if (24..=84).contains(&t_s) || (132..=192).contains(&t_s) {
                118.0
            } else {
                90.0
            };
            frames.push(Frame {
                t_ms: t_s * 1000,
                values: [("rpm", 900.0), ("coolant_temp", temp), ("speed", 0.0)].into(),
                ..Frame::default()
            });
        }
        let (found, _) = trip_findings(&session(frames));
        let hot = found
            .iter()
            .find(|f| f.id == "coolant_overheat")
            .expect("overheat");
        assert_eq!(hot.episodes, 2);
        assert!(
            hot.seconds >= 80,
            "expected real dt seconds, got {}",
            hot.seconds
        );
    }

    #[test]
    fn f10_gap_before_last_frame_does_not_add_pause_and_reconfirms_new_episode() {
        let hot_frame = |t_ms: u64| Frame {
            t_ms,
            values: [("rpm", 900.0), ("coolant_temp", 118.0), ("speed", 0.0)].into(),
            ..Frame::default()
        };
        let base_frames: Vec<Frame> = (0..=60u64).map(|s| hot_frame(s * 1000)).collect();
        let (base_found, _) = trip_findings(&session(base_frames.clone()));
        let base_hot = base_found
            .iter()
            .find(|f| f.id == "coolant_overheat")
            .expect("base overheat");

        // Adding a 120 s gap right before the last frame must NOT gain the pause.
        let mut with_tail_gap = base_frames.clone();
        with_tail_gap.push(hot_frame(180_000));
        let (gap_found, _) = trip_findings(&session(with_tail_gap));
        let gap_hot = gap_found
            .iter()
            .find(|f| f.id == "coolant_overheat")
            .expect("gap overheat");
        assert_eq!(gap_hot.episodes, 1);
        assert_eq!(gap_hot.seconds, base_hot.seconds);

        // Sustained overheating after a 120 s gap must reconfirm as episode 2 without adding 120 s.
        let mut with_second_ep = base_frames.clone();
        for s in 180..=210u64 {
            with_second_ep.push(hot_frame(s * 1000));
        }
        let (ep2_found, _) = trip_findings(&session(with_second_ep));
        let ep2_hot = ep2_found
            .iter()
            .find(|f| f.id == "coolant_overheat")
            .expect("ep2 overheat");
        assert_eq!(ep2_hot.episodes, 2);
        assert!(
            ep2_hot.seconds > base_hot.seconds && ep2_hot.seconds < base_hot.seconds + 35,
            "unexpected duration with 120 s gap: base={} ep2={}",
            base_hot.seconds,
            ep2_hot.seconds
        );

        // Exact stale threshold on 1 Hz cadence: 5000 ms stays continuous, 5001 ms breaks continuity.
        let mut at_limit = base_frames.clone();
        at_limit.push(hot_frame(65_000));
        let (limit_found, _) = trip_findings(&session(at_limit));
        let limit_hot = limit_found
            .iter()
            .find(|f| f.id == "coolant_overheat")
            .unwrap();
        assert_eq!(limit_hot.episodes, 1);
        assert!(limit_hot.seconds >= base_hot.seconds + 4);

        let mut past_limit = base_frames.clone();
        past_limit.push(hot_frame(65_001));
        let (past_found, _) = trip_findings(&session(past_limit));
        let past_hot = past_found
            .iter()
            .find(|f| f.id == "coolant_overheat")
            .unwrap();
        assert_eq!(past_hot.episodes, 1);
        assert_eq!(past_hot.seconds, base_hot.seconds);

        // Missing coolant_temp while rpm keeps arriving ends the episode instead of extending it.
        let mut missing_key = base_frames;
        for s in 61..=90u64 {
            missing_key.push(Frame {
                t_ms: s * 1000,
                values: [("rpm", 900.0), ("speed", 0.0)].into(),
                ..Frame::default()
            });
        }
        let (miss_found, _) = trip_findings(&session(missing_key));
        let miss_hot = miss_found
            .iter()
            .find(|f| f.id == "coolant_overheat")
            .unwrap();
        assert_eq!(miss_hot.episodes, 1);
        assert!(miss_hot.seconds <= base_hot.seconds + 6);
    }

    #[test]
    fn b3_rounded_seconds_saturates_without_overflow() {
        assert_eq!(rounded_seconds(0), 1);
        assert_eq!(rounded_seconds(499), 1);
        assert_eq!(rounded_seconds(1499), 1);
        assert_eq!(rounded_seconds(1500), 2);
        assert_eq!(rounded_seconds(u64::from(u32::MAX) * 1000), u32::MAX);
        assert_eq!(rounded_seconds(u64::MAX), u32::MAX);
    }

    #[test]
    fn f10_mixed_cadence_slow_sensor_does_not_extend_fast_overheat_across_8s_gap() {
        // coolant_temp at 1 Hz (stale limit = 5 s), intake_temp at 6 s cadence (stale limit = 15 s).
        let mut base_frames: Vec<Frame> = Vec::new();
        for s in 0..=60u64 {
            let values = if s % 6 == 0 {
                [
                    ("rpm", 900.0),
                    ("coolant_temp", 118.0),
                    ("speed", 0.0),
                    ("intake_temp", 32.0),
                ]
                .into()
            } else {
                [("rpm", 900.0), ("coolant_temp", 118.0), ("speed", 0.0)].into()
            };
            base_frames.push(Frame {
                t_ms: s * 1000,
                values,
                ..Frame::default()
            });
        }
        let (base_found, _) = trip_findings(&session(base_frames.clone()));
        let base_hot = base_found
            .iter()
            .find(|f| f.id == "coolant_overheat")
            .expect("base overheat");

        // 8 s gap (< 15 s slow sensor limit, > 5 s fast coolant limit) followed by 1 frame:
        // overheat must drop hysteresis during the 8 s pause and NOT add the 8 s to duration.
        let mut brief_return = base_frames.clone();
        brief_return.push(Frame {
            t_ms: 68_000,
            values: [
                ("rpm", 900.0),
                ("coolant_temp", 118.0),
                ("speed", 0.0),
                ("intake_temp", 32.0),
            ]
            .into(),
            ..Frame::default()
        });
        let (brief_found, _) = trip_findings(&session(brief_return));
        let brief_hot = brief_found
            .iter()
            .find(|f| f.id == "coolant_overheat")
            .expect("brief return overheat");
        assert_eq!(brief_hot.episodes, 1);
        assert_eq!(
            brief_hot.seconds, base_hot.seconds,
            "8 s pause must not be counted when coolant_temp expired"
        );

        // Sustained return after the 8 s gap must reconfirm as a new episode without counting the 8 s gap.
        let mut sustained_return = base_frames;
        for s in 68..=98u64 {
            let values = if (s - 68) % 6 == 0 {
                [
                    ("rpm", 900.0),
                    ("coolant_temp", 118.0),
                    ("speed", 0.0),
                    ("intake_temp", 32.0),
                ]
                .into()
            } else {
                [("rpm", 900.0), ("coolant_temp", 118.0), ("speed", 0.0)].into()
            };
            sustained_return.push(Frame {
                t_ms: s * 1000,
                values,
                ..Frame::default()
            });
        }
        let (ep2_found, _) = trip_findings(&session(sustained_return));
        let ep2_hot = ep2_found
            .iter()
            .find(|f| f.id == "coolant_overheat")
            .expect("reconfirmed overheat");
        assert_eq!(
            ep2_hot.episodes, 2,
            "must reconfirm as episode 2 after 8 s gap"
        );
        assert!(
            ep2_hot.seconds > base_hot.seconds && ep2_hot.seconds < base_hot.seconds + 31,
            "8 s pause must not enter duration: base={} ep2={}",
            base_hot.seconds,
            ep2_hot.seconds
        );
    }
}
