//! Plain-language interpretation of live data.
//!
//! Every rule points to a *possible* cause and a check to make; none replaces
//! a mechanic's diagnosis. Each finding carries a translation key
//! (`findings.<id>` in the UI) and the values used, so the text can say
//! "coolant at 108 °C".
//!
//! How false alarms are kept away:
//!
//! - **Only what the car reports, and only fresh.** A rule runs only when its
//!   parameters are being read right now. A value not updated for
//!   [`STALE_S`] seconds (the parameter left the dashboard, the link dropped)
//!   no longer counts.
//! - **Right conditions.** Mixture and oxygen sensor rules need a warm engine
//!   in closed loop (when the car reports it) and no fuel cut-off while
//!   slowing down; idle rules need a warm engine, stopped car and closed
//!   throttle; charging rules wait a little after the engine starts.
//! - **Confirmation in time (debounce).** A reading must hold for several
//!   seconds (see each rule) before it becomes a finding: a single odd sample
//!   never does.
//! - **Hysteresis.** A finding clears only after the value goes back past a
//!   slightly lower limit, so it does not blink when the reading hovers
//!   around the threshold.
//! - **Hold.** Mixture, idle and catalyst findings are kept while the engine
//!   runs but their conditions are briefly not met (accelerating, braking):
//!   the last valid verdict stays on screen instead of vanishing, for at
//!   most a minute (idle ones only while the car is stopped).
//!
//! Most findings have more than one possible cause. They carry the list,
//! most likely first ([`Finding::causes`]), and the UI says the cause cannot
//! be pinned down. The base order is how often each cause shows up; what the
//! other readings show ([`Finding::clues`]: lean only at idle, one bank only,
//! overheating while stopped...) moves causes up or down, never drops one.

use std::collections::{BTreeMap, HashMap, VecDeque};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Ok,
    Info,
    Warning,
    Critical,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Finding {
    pub id: String,
    pub severity: Severity,
    pub values: BTreeMap<String, f64>,
    /// Possible causes, most likely first (`causes.<id>` in the UI). With
    /// two or more, the readings cannot tell them apart and the UI says so:
    /// the order is the usual frequency, adjusted by the [`clues`](Self::clues).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<String>,
    /// What the other readings say about the causes and why the order
    /// changed (`clues.<id>` in the UI), e.g. "only at idle".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clues: Vec<String>,
}

fn finding(id: &str, severity: Severity, values: &[(&str, f64)]) -> Finding {
    Finding {
        id: id.into(),
        severity,
        values: values
            .iter()
            .map(|(k, v)| (k.to_string(), round1(*v)))
            .collect(),
        causes: Vec::new(),
        clues: Vec::new(),
    }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

impl Finding {
    /// Sets the possible causes, most likely first.
    fn because(mut self, causes: &[&str]) -> Self {
        self.causes = causes.iter().map(|c| c.to_string()).collect();
        self
    }

    /// Adds a clue and moves `first` (in that order) to the top of the
    /// causes, adding the ones not listed yet.
    fn clue(mut self, clue: &str, first: &[&str]) -> Self {
        self.clues.push(clue.into());
        self.causes.retain(|c| !first.contains(&c.as_str()));
        let mut causes: Vec<String> = first.iter().map(|c| c.to_string()).collect();
        causes.append(&mut self.causes);
        self.causes = causes;
        self
    }

    /// Moves causes to the end of the list (less likely after a clue).
    fn demote(mut self, last: &[&str]) -> Self {
        let (mut back, mut front): (Vec<String>, Vec<String>) = self
            .causes
            .drain(..)
            .partition(|c| last.contains(&c.as_str()));
        front.append(&mut back);
        self.causes = front;
        self
    }

    /// Adds a value used by a clue text.
    fn with(mut self, key: &str, value: f64) -> Self {
        self.values.insert(key.into(), round1(value));
        self
    }
}

/// Readings that only a fault in the answer can give: the top of the RPM
/// scale (16383.75 rpm, all bits set, the filler some engine computers and
/// clones send instead of "no data") and no voltage at all (the adapter and
/// the engine computer run on the same battery, so 0 V cannot be read).
fn implausible(key: &str, value: f64) -> bool {
    match key {
        "rpm" => value >= 16_000.0,
        "battery_voltage" | "module_voltage" => value < 3.0,
        _ => false,
    }
}

/// History kept per parameter, in seconds.
const WINDOW_S: f64 = 120.0;
/// A value older than this (compared with the newest sample) is ignored.
pub const STALE_S: f64 = 5.0;
/// With a slow adapter (many parameters on a clone, one round every 6 s) the
/// limit grows with the usual time between readings, up to this.
const STALE_MAX_S: f64 = 15.0;
/// Above this the engine runs; below [`STOPPED_RPM`] it has stopped.
pub const RUNNING_RPM: f64 = 400.0;
const STOPPED_RPM: f64 = 300.0;
/// Engine warm enough for mixture and oxygen sensor rules.
const WARM_C: f64 = 70.0;
/// Engine fully warm (idle and catalyst rules).
const HOT_C: f64 = 80.0;
/// Deceleration fuel cut-off: very low load at a speed the engine never idles at.
const DFCO_LOAD: f64 = 10.0;
const DFCO_RPM: f64 = 1400.0;
/// Classic battery load-test limit while cranking.
const CRANK_MIN_V: f64 = 9.6;

/// Statistics of a parameter over a recent period.
#[derive(Debug, Clone, Copy)]
struct Stats {
    /// Time between the first and last sample in the period.
    dt: f64,
    min: f64,
    max: f64,
    mean: f64,
}

/// Keeps a short history of values and the state needed by the rules.
#[derive(Default)]
pub struct Interpreter {
    history: HashMap<String, VecDeque<(f64, f64)>>,
    /// Selected parameters omitted from the latest live read.
    missing: std::collections::HashSet<String>,
    /// When each finding was last confirmed by its rule (not just held).
    confirmed_at: HashMap<String, f64>,
    /// Findings kept by [`Self::hold`] in the evaluation under way.
    held_now: std::cell::RefCell<Vec<String>>,
    /// Newest sample time.
    now: f64,
    /// Findings of the previous evaluation (hysteresis and hold).
    prev: Vec<Finding>,
    /// When the engine started (or when we first saw it running).
    running_since: Option<f64>,
    /// Highest coolant temperature since the engine started.
    warm_peak: f64,
    /// Voltage samples while the engine was not running (battery preferred over module).
    pre_start: [VecDeque<(f64, f64)>; 2],
    /// Lowest voltage seen during the last start we watched.
    crank_min: Option<f64>,
    /// Last valid mixture correction per bank at warm idle and while
    /// cruising: (time, total %). Where a correction is worse tells the
    /// likely cause apart (an air leak weighs more at idle).
    trim_idle: [Option<(f64, f64)>; 2],
    trim_cruise: [Option<(f64, f64)>; 2],
    /// When the tired-catalyst rule first fired (see [`CATALYST_REPEAT_S`]).
    catalyst_first: Option<f64>,
}

/// One 20 s window of a tired-looking catalyst is only information: it
/// becomes a warning when a second, separate window (this much later)
/// shows it again.
const CATALYST_REPEAT_S: f64 = 20.0;

/// A held finding (see "Hold") disappears this long after its rule last
/// confirmed it: a verdict from minutes ago is no longer news.
const HOLD_MAX_S: f64 = 60.0;

/// Seconds the long-term trim must stay past a mixture limit. Some ECUs
/// (GM, for one) jump the long-term trim for 1-2 s when the load cell
/// changes; one jump alone is not a rich or lean mixture.
const LTFT_SETTLE_S: f64 = 5.0;

/// The long-term trim closest to zero over the last [`LTFT_SETTLE_S`]: the
/// smallest value when the total is lean, the largest when it is rich, so a
/// verdict needs the whole period past the limit. A window crossing zero cannot
/// establish sustained correction in either direction.
fn settled_ltft(stft: f64, lw: &Stats) -> Option<f64> {
    if stft + lw.min > 0.0 {
        Some(lw.min)
    } else if stft + lw.max < 0.0 {
        Some(lw.max)
    } else if stft + lw.max <= 10.0 && stft + lw.min >= -10.0 {
        Some(lw.mean)
    } else {
        None
    }
}

/// Mixture corrections at idle and cruise are compared for this long.
const TRIM_MEMORY_S: f64 = 900.0;
/// Difference between idle and cruise corrections that counts (points of %).
const TRIM_SPLIT: f64 = 8.0;

struct BankKeys {
    name: &'static str,
    stft: &'static str,
    ltft: &'static str,
    unverified: &'static str,
    very_lean: &'static str,
    lean: &'static str,
    very_rich: &'static str,
    rich: &'static str,
}

const BANKS: [BankKeys; 2] = [
    BankKeys {
        name: "b1",
        stft: "stft_b1",
        ltft: "ltft_b1",
        unverified: "mixture_unverified_b1",
        very_lean: "mixture_very_lean_b1",
        lean: "mixture_lean_b1",
        very_rich: "mixture_very_rich_b1",
        rich: "mixture_rich_b1",
    },
    BankKeys {
        name: "b2",
        stft: "stft_b2",
        ltft: "ltft_b2",
        unverified: "mixture_unverified_b2",
        very_lean: "mixture_very_lean_b2",
        lean: "mixture_lean_b2",
        very_rich: "mixture_very_rich_b2",
        rich: "mixture_rich_b2",
    },
];

impl Interpreter {
    pub fn new() -> Self {
        Self::default()
    }

    /// A live read with no sample invalidates the current value, while
    /// retaining real observations for history-based diagnosis.
    pub fn mark_missing(&mut self, t: f64, keys: &[String]) {
        if !t.is_finite() || t < 0.0 {
            return;
        }
        self.now = self.now.max(t);
        for key in keys {
            if self.history.contains_key(key) && !self.missing.contains(key) {
                self.missing.insert(key.clone());
            }
        }
    }

    /// Apply a whole cycle in acquisition order. On equal timestamps RPM
    /// comes first: a simultaneous voltage cannot prove a pre-start dip.
    pub fn push_frame(&mut self, frame: &crate::session::Frame) {
        let t = frame.t_ms as f64 / 1000.;
        self.mark_missing(t, &frame.missing);
        let mut samples: Vec<_> = (&frame.values)
            .into_iter()
            .enumerate()
            .map(|(i, (k, &v))| (frame.sample_time_s(i, k), k, v))
            .collect();
        samples.sort_unstable_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| (a.1 != "rpm", a.1).cmp(&(b.1 != "rpm", b.1)))
        });
        for (at, key, value) in samples {
            self.push(key, at.max(0.), value);
        }
    }

    /// Adds a sample (`t` in seconds). A reading no car can give (see
    /// [`implausible`]) counts as missing, so no rule uses it.
    pub fn push(&mut self, key: &str, t: f64, value: f64) {
        if !t.is_finite() || t < 0.0 || !value.is_finite() {
            return;
        }
        self.now = self.now.max(t);
        if implausible(key, value) {
            if self.history.contains_key(key) && !self.missing.contains(key) {
                self.missing.insert(key.to_string());
            }
            return;
        }
        let h = if let Some(series) = self.history.get_mut(key) {
            series
        } else {
            self.history.entry(key.to_string()).or_default()
        };
        if h.back().is_some_and(|(prev_t, _)| t < *prev_t) {
            return;
        }
        self.missing.remove(key);
        h.push_back((t, value));
        while h.front().is_some_and(|(ts, _)| t - ts > WINDOW_S) {
            h.pop_front();
        }
        match key {
            "rpm" => self.on_rpm(t, value),
            "battery_voltage" | "module_voltage" if self.running_since.is_none() => {
                let slot = usize::from(key == "module_voltage");
                let samples = &mut self.pre_start[slot];
                samples.push_back((t, value));
                while samples.front().is_some_and(|(ts, _)| t - ts > STALE_MAX_S) {
                    samples.pop_front();
                }
            }
            "coolant_temp" if value < 140.0 && self.running_since.is_some() => {
                self.warm_peak = self.warm_peak.max(value);
            }
            _ => {}
        }
    }

    fn on_rpm(&mut self, t: f64, rpm: f64) {
        let was_running = self.running_since.is_some();
        if rpm >= RUNNING_RPM && !was_running {
            self.running_since = Some(t);
            self.catalyst_first = None;
            // We only know the cranking voltage if we saw the engine stopped
            // just before (not when reading starts with the engine running).
            let limit = self.stale_limit("rpm");
            let saw_stopped = self.history.get("rpm").is_some_and(|h| {
                h.iter()
                    .rev()
                    .nth(1)
                    .is_some_and(|(ts, r)| *r < RUNNING_RPM && t - ts <= limit)
            });
            self.crank_min = if saw_stopped {
                self.pre_start.iter().find_map(|samples| {
                    samples
                        .iter()
                        .filter(|(ts, _)| t - ts <= limit)
                        .map(|(_, v)| *v)
                        .reduce(f64::min)
                })
            } else {
                None
            };
            for samples in &mut self.pre_start {
                samples.clear();
            }
        } else if rpm < STOPPED_RPM && was_running {
            self.running_since = None;
            self.warm_peak = 0.0;
            self.crank_min = None;
            self.catalyst_first = None;
        }
    }

    /// How old a value of `key` may be and still count: [`STALE_S`], or
    /// 2.5 times the usual gap between its readings when the adapter is
    /// slower than that (otherwise a slow adapter would silence every rule,
    /// including overheating).
    fn stale_limit(&self, key: &str) -> f64 {
        let Some(h) = self.history.get(key) else {
            return STALE_S;
        };
        let mut gaps = [0.0f64; 10];
        let mut count = 0usize;
        let mut prev_t: Option<f64> = None;
        for &(t, _) in h.iter().rev().take(11) {
            if let Some(pt) = prev_t {
                gaps[count] = pt - t;
                count += 1;
            }
            prev_t = Some(t);
        }
        if count < 3 {
            return STALE_S;
        }
        gaps[..count].sort_by(f64::total_cmp);
        (gaps[count / 2] * 2.5).clamp(STALE_S, STALE_MAX_S)
    }

    /// Maximum time (seconds) before the latest observed samples go stale.
    pub fn continuity_limit_s(&self) -> f64 {
        self.history
            .keys()
            .map(|k| self.stale_limit(k))
            .fold(STALE_S, f64::max)
    }

    /// True when at least one series that is still fresh at `self.now` expires
    /// before `t` under its own cadence-based `stale_limit`.
    pub fn has_expiring_series_at(&self, t: f64) -> bool {
        if !t.is_finite() || t <= self.now {
            return false;
        }
        self.history.iter().any(|(key, samples)| {
            if self.missing.contains(key) {
                return false;
            }
            let Some(&(last_t, _)) = samples.back() else {
                return false;
            };
            let limit = self.stale_limit(key);
            (self.now - last_t) <= limit && (t - last_t) > limit
        })
    }

    /// Latest value, if fresh.
    fn valid_ambient(&self) -> Option<f64> {
        self.latest("ambient_temp")
            .filter(|_| self.sustained("ambient_temp", 3.0, |v| v > -39.0 && v <= 60.0))
    }
    fn latest(&self, key: &str) -> Option<f64> {
        if self.missing.contains(key) {
            return None;
        }
        let limit = self.stale_limit(key);
        self.history
            .get(key)
            .and_then(|h| h.back())
            .filter(|(t, _)| self.now - t <= limit)
            .map(|(_, v)| *v)
    }

    fn samples(&self, key: &str, secs: f64) -> Vec<(f64, f64)> {
        if self.latest(key).is_none() {
            return Vec::new();
        }
        let from = self.now - secs;
        self.history
            .get(key)
            .map(|h| h.iter().filter(|(t, _)| *t >= from).copied().collect())
            .unwrap_or_default()
    }

    /// Statistics over the last `secs` seconds (fresh parameters only).
    fn window(&self, key: &str, secs: f64) -> Option<Stats> {
        self.latest(key)?;
        let from = self.now - secs;
        let h = self.history.get(key)?;
        let mut iter = h.iter().filter(|(t, _)| *t >= from);
        let &(first_t, first_v) = iter.next()?;
        let (mut last_t, mut min, mut max, mut sum, mut count) =
            (first_t, first_v, first_v, first_v, 1usize);
        for &(t, v) in iter {
            last_t = t;
            min = min.min(v);
            max = max.max(v);
            sum += v;
            count += 1;
        }
        Some(Stats {
            dt: last_t - first_t,
            min,
            max,
            mean: sum / count as f64,
        })
    }

    /// `true` when every sample of the last `secs` seconds satisfies `pred`,
    /// the samples cover that period and none is missing for long.
    fn sustained(&self, key: &str, secs: f64, pred: impl Fn(f64) -> bool) -> bool {
        let Some(h) = self.history.get(key) else {
            return false;
        };
        if self.latest(key).is_none() {
            return false;
        }
        let from = self.now - secs;
        // Include the sample just before the period, so a slow polling rate
        // still covers it.
        let start = h.iter().rposition(|(t, _)| *t < from).unwrap_or(0);
        let first = h.get(start).copied();
        let Some((first_t, _)) = first else {
            return false;
        };
        if h.len().saturating_sub(start) < 2 || first_t > from + secs * 0.1 {
            return false;
        }
        let limit = self.stale_limit(key);
        let mut prev: Option<f64> = None;
        for &(t, v) in h.iter().skip(start) {
            if !pred(v) || prev.is_some_and(|pt| t - pt > limit) {
                return false;
            }
            prev = Some(t);
        }
        true
    }

    fn was(&self, id: &str) -> bool {
        self.prev.iter().any(|f| f.id == id)
    }

    /// Hysteresis: `enter` turns a finding on, `stay` keeps it on.
    fn hyst(&self, id: &str, enter: bool, stay: bool) -> bool {
        if self.was(id) { stay } else { enter }
    }

    /// Keeps the previous findings matching `pred` (see "Hold" above), for
    /// at most [`HOLD_MAX_S`] after their rule last confirmed them.
    fn hold(&self, out: &mut Vec<Finding>, pred: impl Fn(&str) -> bool) {
        for f in &self.prev {
            let recent = self
                .confirmed_at
                .get(&f.id)
                .is_some_and(|t| self.now - t <= HOLD_MAX_S);
            if pred(&f.id) && recent && !out.iter().any(|o| o.id == f.id) {
                out.push(f.clone());
                self.held_now.borrow_mut().push(f.id.clone());
            }
        }
    }

    fn running(&self) -> bool {
        self.running_since.is_some() && self.latest("rpm").is_some()
    }

    fn engine_off(&self) -> bool {
        self.latest("rpm").is_some_and(|r| r < 50.0)
    }

    /// Engine off by other readings when the RPM is not read: run time 0,
    /// or no engine load with the car stopped for 10 s. Without such a
    /// reading the state is unknown and the rules behave as if it ran.
    fn off_without_rpm(&self) -> bool {
        if self.latest("rpm").is_some() {
            return false;
        }
        let still = !self.latest("speed").is_some_and(|v| v >= 1.0);
        self.latest("run_time").is_some_and(|r| r < 1.0)
            || (still && self.sustained("engine_load", 10.0, |l| l <= 1.0))
    }

    /// Seconds since the engine started (PID "run time" when available).
    fn running_for(&self) -> f64 {
        if !self.running() {
            return 0.0;
        }
        let own = self.now - self.running_since.unwrap_or(self.now);
        self.latest("run_time").map_or(own, |rt| rt.max(own))
    }

    /// Fuel cut-off while slowing down at any time in the last `secs`
    /// seconds. Conservative: the lowest load and highest RPM of the period
    /// are compared, so doubtful periods are simply not evaluated.
    fn fuel_cut(&self, secs: f64) -> bool {
        let load = self
            .window("engine_load", secs)
            .is_some_and(|l| l.min < DFCO_LOAD);
        let rpm = self.window("rpm", secs).is_some_and(|r| r.max > DFCO_RPM);
        load && rpm
    }

    /// Closed loop for the last `secs` seconds; `true` when the car does not
    /// report the loop state (the warm-engine condition is used instead).
    fn closed_loop(&self, secs: f64) -> bool {
        if self.latest("closed_loop_b1").is_none() {
            return true;
        }
        self.sustained("closed_loop_b1", secs, |v| v >= 0.5)
    }

    fn coolant(&self) -> Option<f64> {
        self.latest("coolant_temp")
    }

    /// Warm idle: engine hot, car stopped and throttle closed for 10 s.
    fn idling(&self) -> bool {
        self.running()
            && self.running_for() >= 30.0
            && self.coolant().is_some_and(|c| c >= HOT_C)
            && self.sustained("speed", 10.0, |v| v < 1.0)
            // Revving in neutral is not idling.
            && self.window("rpm", 10.0).is_some_and(|r| r.max < 1800.0)
            && (self.latest("throttle").is_none() || self.sustained("throttle", 10.0, |v| v < 25.0))
    }

    /// Evaluates every rule with the latest values.
    pub fn evaluate(&mut self) -> Vec<Finding> {
        self.track_trims();
        self.held_now.borrow_mut().clear();
        let mut out = Vec::new();
        self.coolant_rules(&mut out);
        self.mixture_rules(&mut out);
        self.voltage_rules(&mut out);
        self.idle_rules(&mut out);
        self.air_rules(&mut out);
        self.exhaust_rules(&mut out);
        self.speed_rules(&mut out);
        // Fuel sloshes in corners and on slopes: low for 10 s, and it stays
        // on until the level is clearly back up (refuelled).
        if let Some(f) = self.latest("fuel_level")
            && self.hyst(
                "fuel_low",
                self.sustained("fuel_level", 10.0, |v| v < 10.0),
                f < 12.0,
            )
        {
            out.push(finding("fuel_low", Severity::Info, &[("value", f)]));
        }
        let held = self.held_now.take();
        if let Some(f) = out
            .iter_mut()
            .find(|f| f.id == "catalyst_efficiency_suspect")
        {
            if !held.contains(&f.id) {
                let first = *self.catalyst_first.get_or_insert(self.now);
                if self.now - first < CATALYST_REPEAT_S {
                    f.severity = Severity::Info;
                }
            }
        } else {
            self.catalyst_first = None;
        }
        out.sort_by_key(|f| std::cmp::Reverse(f.severity));
        self.confirmed_at
            .retain(|id, _| out.iter().any(|f| &f.id == id));
        for f in &out {
            if !held.contains(&f.id) {
                self.confirmed_at.insert(f.id.clone(), self.now);
            }
        }
        self.prev = out.clone();
        out
    }

    /// Whether the latest evaluation confirmed this finding without a hold.
    pub fn confirmed_now(&self, id: &str) -> bool {
        self.confirmed_at.get(id) == Some(&self.now)
    }

    // --- causes and clues -------------------------------------------------

    /// The air sensor this car reports (the lean/rich causes name it).
    fn air_sensor(&self, rich: bool) -> &'static str {
        match (
            rich,
            self.latest("maf").is_some(),
            self.latest("intake_map").is_some(),
        ) {
            (true, _, _) => "air_sensor_high",
            (false, true, _) => "maf_dirty",
            (false, false, true) => "map_sensor",
            _ => "air_sensor",
        }
    }

    /// Overheating causes, ordered by the speed over the last minute
    /// (clearly driving or clearly stopped).
    fn overheat_clues(&self, f: Finding) -> Finding {
        let f = f.because(&[
            "cool_level",
            "cool_fan",
            "cool_thermostat_closed",
            "cool_pump",
            "cool_radiator",
            "cool_head_gasket",
        ]);
        match self.window("speed", 60.0) {
            // Air flows through the radiator: the fan matters little.
            Some(s) if s.dt >= 30.0 && s.min > 40.0 => {
                f.clue("overheat_moving", &[]).demote(&["cool_fan"])
            }
            Some(s) if s.dt >= 30.0 && s.max < 15.0 => f.clue("overheat_stopped", &["cool_fan"]),
            _ => f,
        }
    }

    /// Recent correction stored by [`Self::track_trims`].
    fn recent(&self, slot: Option<(f64, f64)>) -> Option<f64> {
        slot.filter(|(t, _)| self.now - t <= TRIM_MEMORY_S)
            .map(|(_, v)| v)
    }

    /// Orders the mixture causes with what the other readings show: where
    /// the correction is worse (idle or cruise), whether the other bank
    /// agrees and whether the canister is being purged.
    fn mixture_clues(&self, f: Finding, i: usize, total: f64, other: Option<f64>) -> Finding {
        let lean = total > 0.0;
        let air = self.air_sensor(!lean);
        let mut f = if lean {
            f.because(&[
                "vacuum_leak",
                "fuel_pressure_low",
                air,
                "injectors_clogged",
                "exhaust_leak_o2",
                "flex_fuel",
            ])
        } else {
            f.because(&[
                "injector_leaking",
                "fuel_pressure_high",
                "evap_purge",
                "oil_dilution",
                air,
                "o2_biased",
                // Flex car still set for ethanol right after filling with petrol.
                "flex_fuel",
            ])
        };
        if let (Some(idle), Some(cruise)) = (
            self.recent(self.trim_idle[i]),
            self.recent(self.trim_cruise[i]),
        ) {
            let with = |f: Finding| f.with("idle", idle).with("cruise", cruise);
            // An air leak adds a fixed amount of air: it weighs more at idle,
            // when little air comes in. Missing fuel shows more under load.
            f = match (lean, idle - cruise) {
                (true, d) if d >= TRIM_SPLIT => with(f).clue("lean_idle_only", &["vacuum_leak"]),
                (true, d) if -d >= TRIM_SPLIT => with(f).clue(
                    "lean_under_load",
                    &["fuel_pressure_low", air, "injectors_clogged"],
                ),
                (false, d) if -d >= TRIM_SPLIT => with(f).clue(
                    "rich_idle_only",
                    &["evap_purge", "oil_dilution", "injector_leaking"],
                ),
                (false, d) if d >= TRIM_SPLIT => {
                    with(f).clue("rich_under_load", &["fuel_pressure_high", air])
                }
                _ => f,
            };
        }
        if let Some(o) = other {
            let shared = [
                "fuel_pressure_low",
                "fuel_pressure_high",
                "maf_dirty",
                "map_sensor",
                "air_sensor",
                "air_sensor_high",
                "flex_fuel",
                "evap_purge",
                "oil_dilution",
            ];
            if o * total > 0.0 && o.abs() >= 8.0 {
                f = f.clue("both_banks", &[]);
            } else if o.abs() < 5.0 {
                f = f.clue("one_bank", &["bank_side"]).demote(&shared);
            }
        }
        if !lean
            && let Some(p) = self.latest("evap_purge")
            && p > 20.0
        {
            f = f.with("purge", p).clue("purge_active", &["evap_purge"]);
        }
        f
    }

    /// Highest voltage seen with the engine above 1,500 rpm in the last
    /// two minutes, if the alternator charged then.
    fn charge_when_revving(&self, key: &str) -> Option<f64> {
        let rpm = self.history.get("rpm")?;
        self.history
            .get(key)?
            .iter()
            .filter(|(t, v)| {
                if *v < 13.3 {
                    return false;
                }
                let lo = rpm.partition_point(|(tr, _)| *tr < *t - 2.0);
                rpm.iter()
                    .skip(lo)
                    .take_while(|(tr, _)| *tr <= *t + 2.0)
                    .any(|(_, r)| *r > 1500.0)
            })
            .map(|(_, v)| *v)
            .reduce(f64::max)
    }

    fn lean_now(out: &[Finding]) -> bool {
        out.iter()
            .any(|f| f.id.starts_with("mixture_lean") || f.id.starts_with("mixture_very_lean"))
    }

    // --- rules -------------------------------------------------------------

    fn coolant_rules(&self, out: &mut Vec<Finding>) {
        use Severity::*;
        let Some(c) = self.coolant() else {
            return;
        };
        let running = self.running();
        // -40 °C is what an open circuit (unplugged sensor, broken wire) reads.
        if self.sustained("coolant_temp", 5.0, |v| v <= -39.0) {
            out.push(
                finding("coolant_sensor_open", Warning, &[("value", c)])
                    .because(&["sensor_wiring", "sensor_faulty"]),
            );
            return;
        }
        // Liquid coolant never gets this hot (it boils first): a reading like
        // this is a shorted sensor or wire, not an engine to stop at once.
        if self.sustained("coolant_temp", 5.0, |v| v >= 140.0) {
            out.push(
                finding("coolant_sensor_short", Warning, &[("value", c)])
                    .because(&["sensor_wiring", "sensor_faulty"]),
            );
            return;
        }
        // The engine is never much colder than the outside air once it has
        // run a few minutes (right after a start, an outside sensor heated by
        // the sun can read more than the engine).
        if let Some(a) = self.valid_ambient()
            && running
            && self.running_for() >= 180.0
            && self.sustained("coolant_temp", 10.0, |v| v < a - 10.0)
        {
            out.push(
                finding(
                    "coolant_sensor_implausible",
                    Warning,
                    &[("value", c), ("ambient", a)],
                )
                .because(&["sensor_faulty", "sensor_wiring", "ambient_sensor"]),
            );
        }
        // With the engine off the temperature climbs for a while (no pump,
        // no fan: "heat soak"); that is normal and nothing to switch off.
        // Without the RPM, other readings may still show the engine off.
        let stopped = self.engine_off() || self.off_without_rpm();
        let overheat = !stopped
            && self.hyst(
                "coolant_overheat",
                self.sustained("coolant_temp", 5.0, |v| v >= 115.0),
                c >= 112.0,
            );
        let high = !stopped
            && self.hyst(
                "coolant_high",
                self.sustained("coolant_temp", 10.0, |v| v >= 108.0),
                c >= 105.0,
            );
        // Stuck-open thermostat: never warms up, or cools down while driving
        // (the radiator gets the coolant all the time).
        let not_warming = running
            && self.running_for() >= 900.0
            && self.hyst(
                "coolant_low_thermostat",
                self.sustained("coolant_temp", 30.0, |v| v < 70.0),
                c < 75.0,
            );
        let drops = running
            && self.warm_peak >= 85.0
            && self.hyst(
                "coolant_drops_driving",
                self.sustained("speed", 45.0, |v| v > 40.0)
                    && self.sustained("coolant_temp", 30.0, |v| v < 75.0),
                c < 80.0,
            );
        if overheat {
            out.push(self.overheat_clues(finding("coolant_overheat", Critical, &[("value", c)])));
        } else if high {
            out.push(self.overheat_clues(finding("coolant_high", Warning, &[("value", c)])));
        } else if drops {
            out.push(
                finding(
                    "coolant_drops_driving",
                    Warning,
                    &[("value", c), ("peak", self.warm_peak)],
                )
                .because(&[
                    "cool_thermostat_open",
                    "cool_fan_always_on",
                    "temp_sensor_low",
                ]),
            );
        } else if not_warming {
            let mut f = finding("coolant_low_thermostat", Warning, &[("value", c)]).because(&[
                "cool_thermostat_open",
                "temp_sensor_low",
                "cool_fan_always_on",
            ]);
            if let Some(a) = self.valid_ambient()
                && a < 5.0
            {
                f = f.with("ambient", a).clue("cold_weather", &["cold_idle"]);
            }
            out.push(f);
        } else if running && c < WARM_C {
            out.push(finding("engine_warming_up", Info, &[("value", c)]));
        } else if (WARM_C..105.0).contains(&c)
            && !out.iter().any(|f| f.id == "coolant_sensor_implausible")
        {
            // Never "normal" at 105 °C or more, even while the overheating
            // rule is still confirming it (or the engine just stopped).
            out.push(finding("coolant_ok", Ok, &[("value", c)]));
        }
    }

    /// Warm engine, closed loop, no fuel cut, not at full load: fuel trims
    /// mean something.
    fn steady_mixture(&self) -> bool {
        self.mixture_conditions() && self.sustained("closed_loop_b1", 5.0, |v| v >= 0.5)
    }

    fn mixture_conditions(&self) -> bool {
        self.running()
            && self.running_for() >= 60.0
            && self.coolant().is_some_and(|c| c >= WARM_C)
            && !self.fuel_cut(10.0)
            && self.latest("engine_load").is_none_or(|l| l < 80.0)
    }

    /// Total correction of a bank: short-term trim averaged over 10 s plus
    /// the long-term trim (`None` without 8 s of short-term samples).
    fn settled_bank(&self, bank: &BankKeys) -> Option<(f64, f64)> {
        let s = self.window(bank.stft, 10.0)?;
        let lw = self.window(bank.ltft, LTFT_SETTLE_S)?;
        if s.dt < 8.0
            || lw.dt < LTFT_SETTLE_S - 1.0
            || !self.sustained(bank.stft, 8.0, |_| true)
            || !self.sustained(bank.ltft, LTFT_SETTLE_S, |_| true)
        {
            return None;
        }
        Some((s.mean, settled_ltft(s.mean, &lw)?))
    }

    fn bank_total(&self, bank: &BankKeys) -> Option<f64> {
        self.settled_bank(bank).map(|(s, l)| s + l)
    }

    /// Remembers the correction at warm idle and while cruising.
    fn track_trims(&mut self) {
        if !self.steady_mixture() {
            return;
        }
        let idle = self.sustained("speed", 10.0, |v| v < 1.0)
            && self.window("rpm", 10.0).is_some_and(|r| r.max < 1200.0);
        let cruise = self.window("rpm", 10.0).is_some_and(|r| r.min > 1700.0)
            && (self.latest("speed").is_none() || self.sustained("speed", 10.0, |v| v > 30.0));
        for (i, bank) in BANKS.iter().enumerate() {
            let Some(total) = self.bank_total(bank) else {
                continue;
            };
            if idle {
                self.trim_idle[i] = Some((self.now, total));
            }
            if cruise {
                self.trim_cruise[i] = Some((self.now, total));
            }
        }
    }

    /// Fuel trims: the short-term trim averaged over 10 s plus the long-term
    /// trim held for [`LTFT_SETTLE_S`] (see [`settled_ltft`]), in closed loop
    /// with a warm engine.
    fn mixture_rules(&self, out: &mut Vec<Finding>) {
        use Severity::*;
        let steady = self.steady_mixture();
        let totals = [self.bank_total(&BANKS[0]), self.bank_total(&BANKS[1])];
        for (i, bank) in BANKS.iter().enumerate() {
            let Some((s, l)) = self.settled_bank(bank) else {
                continue;
            };
            let total = s + l;
            let vals = [("stft", s), ("ltft", l), ("total", total)];
            if !steady {
                if self.mixture_conditions()
                    && self.latest("closed_loop_b1").is_none()
                    && self.hyst(bank.unverified, total.abs() > 10.0, total.abs() > 8.0)
                {
                    out.push(finding(bank.unverified, Info, &vals));
                }
                continue;
            }
            let found = if self.hyst(bank.very_lean, total > 20.0, total > 17.0) {
                finding(bank.very_lean, Warning, &vals)
            } else if self.hyst(bank.lean, total > 10.0, total > 8.0) {
                finding(bank.lean, Info, &vals)
            } else if self.hyst(bank.very_rich, total < -20.0, total < -17.0) {
                finding(bank.very_rich, Warning, &vals)
            } else if self.hyst(bank.rich, total < -10.0, total < -8.0) {
                finding(bank.rich, Info, &vals)
            } else {
                if bank.name == "b1" {
                    out.push(finding("mixture_ok", Ok, &vals));
                }
                continue;
            };
            out.push(self.mixture_clues(found, i, total, totals[1 - i]));
        }
    }

    // The screens use the same voltage and coolant limits (src/limits.ts):
    // change both together.
    fn voltage_rules(&self, out: &mut Vec<Finding>) {
        use Severity::*;
        let key = ["battery_voltage", "module_voltage"]
            .into_iter()
            .find(|k| self.latest(k).is_some());
        let Some(key) = key else {
            return;
        };
        let v = self.latest(key).unwrap_or_default();
        if self.running() {
            if let Some(m) = self.crank_min
                && m < CRANK_MIN_V
                && self.running_since.is_some_and(|s| self.now - s <= 120.0)
            {
                out.push(
                    finding("cranking_voltage_low", Warning, &[("value", m)]).because(&[
                        "battery_worn",
                        "battery_discharged",
                        "cables_ground",
                        "starter_draw",
                    ]),
                );
            }
            // The alternator needs a moment after the start.
            if self.running_for() < 20.0 {
                return;
            }
            // Cars that recover energy when braking charge above 15 V for a
            // few seconds on purpose: only a long or very high reading counts.
            let too_high =
                self.sustained(key, 10.0, |x| x > 15.5) || self.sustained(key, 30.0, |x| x > 15.0);
            if self.hyst("charging_high", too_high, v > 14.8) {
                out.push(
                    finding("charging_high", Warning, &[("value", v)]).because(&[
                        "regulator",
                        "cables_ground",
                        "voltage_reading",
                    ]),
                );
            } else if self.hyst(
                "charging_low",
                self.sustained(key, 20.0, |x| x < 12.6),
                v < 12.9,
            ) {
                let mut f = finding("charging_low", Warning, &[("value", v)]);
                let idle = self.latest("rpm").is_some_and(|r| r < 1100.0);
                f = match (idle, self.charge_when_revving(key)) {
                    (true, Some(rev)) => f
                        .because(&["alternator", "belt", "cables_ground", "voltage_reading"])
                        .with("rev", rev)
                        .clue("charges_revving", &["electric_load", "belt"]),
                    (true, None) => f.because(&[
                        "alternator",
                        "belt",
                        "electric_load",
                        "cables_ground",
                        "voltage_reading",
                    ]),
                    _ => f.because(&["alternator", "belt", "cables_ground", "voltage_reading"]),
                };
                out.push(f);
            } else if self.sustained(key, 30.0, |x| x < 13.2) {
                // Many recent cars lower the alternator voltage on purpose
                // ("smart charging") when the battery is full.
                out.push(finding("charging_smart", Info, &[("value", v)]));
            } else if v >= 13.2 {
                out.push(finding("charging_ok", Ok, &[("value", v)]));
            }
        } else if self.engine_off() && self.sustained("rpm", 30.0, |r| r < 50.0) {
            // Judged after 30 s off: a start-stop pause at a traffic light
            // (the battery feeds everything for a few seconds) is no verdict.
            // The computer answers the RPM, so the ignition is on and the
            // units draw current: limits 0.2 V below a battery at true rest
            // (VOLTS.restIgnitionDrop in src/limits.ts).
            if self.hyst(
                "battery_low",
                self.sustained(key, 5.0, |x| x < 11.8),
                v < 12.0,
            ) {
                out.push(finding("battery_low", Warning, &[("value", v)]).because(&[
                    "battery_discharged",
                    "battery_worn",
                    "parasitic_drain",
                    "ignition_loads",
                    "voltage_reading",
                ]));
            } else if self.hyst(
                "battery_partial",
                self.sustained(key, 5.0, |x| x < 12.2),
                v < 12.3,
            ) {
                out.push(finding("battery_partial", Info, &[("value", v)]).because(&[
                    "battery_discharged",
                    "ignition_loads",
                    "battery_worn",
                ]));
            } else {
                out.push(finding("battery_ok", Ok, &[("value", v)]));
            }
        }
    }

    fn idle_rules(&self, out: &mut Vec<Finding>) {
        use Severity::*;
        // Idle verdicts are not kept once the car drives off.
        let moving = self.latest("speed").is_some_and(|v| v > 5.0);
        let held = |id: &str| id.starts_with("idle_") && !moving;
        if !self.idling() {
            if self.running() {
                self.hold(out, held);
            }
            return;
        }
        let Some(rpm) = self.latest("rpm") else {
            return;
        };
        // A lean mixture at the same time points to an air leak.
        let lean = Self::lean_now(out);
        let leak = |f: Finding| {
            if lean {
                f.clue("with_lean", &["vacuum_leak"])
            } else {
                f
            }
        };
        let mut found = Vec::new();
        // A healthy idle has a low load; a hybrid charging its battery
        // keeps the engine at 1400 rpm with a much higher one.
        let light_load = self.latest("engine_load").is_none_or(|l| l < 35.0);
        if light_load
            && self.hyst(
                "idle_high",
                self.sustained("rpm", 10.0, |r| r > 1150.0),
                rpm > 1050.0,
            )
        {
            found.push(leak(
                finding("idle_high", Info, &[("value", rpm)]).because(&[
                    "ac_on",
                    "vacuum_leak",
                    "throttle_dirty",
                ]),
            ));
        } else if self.hyst(
            "idle_low",
            self.sustained("rpm", 10.0, |r| r < 500.0),
            rpm < 550.0,
        ) {
            found.push(finding("idle_low", Info, &[("value", rpm)]).because(&[
                "throttle_dirty",
                "misfire",
                "fuel_pressure_low",
            ]));
        }
        // Irregular idle: the RPM keeps jumping, sample after sample. A single
        // step (A/C compressor, cooling fan) does not count.
        let s = self.samples("rpm", 15.0);
        if s.len() >= 8 && s[s.len() - 1].0 - s[0].0 >= 12.0 {
            let jumps = s
                .windows(2)
                .filter(|w| (w[1].1 - w[0].1).abs() > 80.0)
                .count();
            let (lo, hi) = s.iter().fold((f64::MAX, f64::MIN), |(lo, hi), (_, v)| {
                (lo.min(*v), hi.max(*v))
            });
            if hi - lo > 250.0 && jumps * 2 >= s.len() - 1 {
                found.push(leak(
                    finding("idle_unstable", Info, &[("min", lo), ("max", hi)]).because(&[
                        "misfire",
                        "vacuum_leak",
                        "throttle_dirty",
                        "egr_open",
                    ]),
                ));
            }
        }
        // Weak vacuum at idle (manifold pressure close to the outside one).
        // Only petrol/ethanol engines have it: a diesel has no throttle, so
        // its manifold is always near outside pressure (or boosted). Fuel
        // trims or a narrow-band oxygen sensor show a spark-ignition engine.
        let spark = ["stft_b1", "stft_b2", "o2_b1s1", "o2_b2s1"]
            .iter()
            .any(|k| self.latest(k).is_some());
        if spark && let Some(map) = self.window("intake_map", 15.0) {
            let baro = self
                .latest("baro_pressure")
                .filter(|&b| (50.0..=120.0).contains(&b))
                .unwrap_or(101.0);
            if self.hyst(
                "idle_vacuum_low",
                map.dt >= 12.0 && self.sustained("intake_map", 15.0, |m| m > 0.7 * baro),
                map.mean > 0.65 * baro,
            ) {
                found.push(leak(
                    finding(
                        "idle_vacuum_low",
                        Info,
                        &[("value", map.mean), ("baro", baro)],
                    )
                    .because(&[
                        "vacuum_leak",
                        "timing_off",
                        "compression_low",
                        "map_sensor",
                        "exhaust_restricted",
                    ]),
                ));
            }
        }
        out.append(&mut found);
    }

    fn air_rules(&self, out: &mut Vec<Finding>) {
        use Severity::*;
        let running = self.running();
        let ambient = self.valid_ambient();
        // With the engine stopped for a while and the ignition on, the
        // manifold is at outside pressure: both sensors must agree.
        if let (Some(map), Some(baro)) = (self.latest("intake_map"), self.latest("baro_pressure"))
            && self.engine_off() && self.sustained("baro_pressure", 3.0, |v| (50.0..=120.0).contains(&v))
            // A tight engine keeps vacuum for tens of seconds after it stops.
            && self.sustained("rpm", 60.0, |r| r < 50.0)
            && self.sustained("intake_map", 10.0, |m| (m - baro).abs() > 10.0)
        {
            out.push(
                finding(
                    "map_baro_mismatch",
                    Warning,
                    &[("map", map), ("baro", baro)],
                )
                .because(&["map_sensor", "sensor_wiring"]),
            );
        }
        // Air meter reading (almost) nothing with the engine running.
        if let Some(maf) = self.latest("maf")
            && running
            && self.running_for() >= 10.0
            && self.sustained("rpm", 5.0, |r| r > 600.0)
            && self.sustained("maf", 5.0, |m| m < 0.5)
        {
            out.push(
                finding("maf_no_signal", Warning, &[("value", maf)]).because(&[
                    "sensor_wiring",
                    "sensor_power",
                    "sensor_faulty",
                ]),
            );
        }
        let Some(iat) = self.latest("intake_temp") else {
            return;
        };
        if running && self.sustained("intake_temp", 5.0, |v| v <= -39.0) {
            out.push(
                finding("intake_sensor_open", Warning, &[("value", iat)])
                    .because(&["sensor_wiring", "sensor_faulty"]),
            );
            return;
        }
        if let Some(a) = ambient
            && running
            && self.running_for() >= 180.0
            && self.sustained("intake_temp", 10.0, |v| v < a - 15.0)
        {
            out.push(
                finding(
                    "intake_sensor_implausible",
                    Info,
                    &[("value", iat), ("ambient", a)],
                )
                .because(&["sensor_faulty", "ambient_sensor", "sensor_wiring"]),
            );
        }
        // Hot intake air is normal when stopped (heat soak); not while driving.
        let (enter, stay) = match ambient {
            Some(a) => (a + 30.0, a + 25.0),
            None => (65.0, 60.0),
        };
        if running
            && self.sustained("speed", 30.0, |v| v > 40.0)
            && self.hyst(
                "intake_hot",
                self.sustained("intake_temp", 30.0, |v| v > enter),
                iat > stay,
            )
        {
            out.push(finding("intake_hot", Info, &[("value", iat)]).because(&[
                "hot_air_intake",
                "intercooler",
                "sensor_faulty",
            ]));
        }
    }

    fn exhaust_rules(&self, out: &mut Vec<Finding>) {
        use Severity::*;
        // Often a value the computer calculates, not measures: around 900 °C
        // under long heavy load can be normal; damage starts near 1,000 °C.
        if let Some(cat) = self.latest("catalyst_temp_b1s1")
            && self.hyst(
                "catalyst_overheat",
                self.sustained("catalyst_temp_b1s1", 10.0, |v| v > 950.0),
                cat > 920.0,
            )
        {
            let mut f = finding("catalyst_overheat", Warning, &[("value", cat)]).because(&[
                "misfire",
                "rich_mixture",
                "heavy_load",
            ]);
            if let Some(load) = self.window("engine_load", 30.0)
                && load.mean > 70.0
            {
                f = f
                    .with("load", load.mean)
                    .clue("heavy_load", &["heavy_load"]);
            }
            out.push(f);
        }
        let running = self.running();
        let warm = self.coolant().is_some_and(|c| c >= WARM_C);
        // Cars with a wideband front sensor: its 0x14 voltage may not switch.
        let wideband = ["lambda_b1s1", "wb_lambda_s1"]
            .iter()
            .any(|k| self.latest(k).is_some());
        let base = running && warm && !wideband && self.closed_loop(10.0);
        // Upstream O2 sensor should switch between lean (<0.3 V) and rich
        // (>0.6 V). Not during fuel cut (it reads lean on purpose). 20 s, so
        // a sensor switching at the same pace as the readings cannot look
        // flat by chance.
        if let Some(up) = self.window("o2_b1s1", 20.0)
            && base
            && !self.fuel_cut(20.0)
            // Full load runs rich in open loop on purpose (without PID 03 the
            // loop state is unknown): a sensor staying rich is then normal.
            && self.window("engine_load", 20.0).is_none_or(|l| l.max < 80.0)
            && up.dt >= 16.0
            && up.max - up.min < 0.3
        {
            let f = finding(
                "o2_not_switching",
                Warning,
                &[("min", up.min), ("max", up.max), ("mean", up.mean)],
            );
            // Where it is stuck tells the likely cause.
            out.push(if up.mean < 0.3 {
                f.because(&["real_lean", "exhaust_leak_o2", "o2_worn"])
                    .clue("o2_stuck_lean", &[])
            } else if up.mean > 0.6 {
                f.because(&["real_rich", "o2_contaminated", "o2_worn"])
                    .clue("o2_stuck_rich", &[])
            } else {
                f.because(&["o2_heater", "o2_worn", "sensor_wiring"])
                    .clue("o2_stuck_mid", &[])
            });
        }
        // Downstream sensor switching almost as often as the upstream one =
        // the catalyst no longer stores oxygen. Only at steady speed with a
        // hot catalyst: speed changes and fuel cuts move both sensors.
        let hot = base && self.running_for() >= 300.0 && self.coolant().is_some_and(|c| c >= HOT_C);
        let steady = hot
            && !self.fuel_cut(20.0)
            && self
                .window("rpm", 20.0)
                .is_some_and(|r| r.max - r.min < 500.0);
        let crossings = |key: &str| {
            let s = self.samples(key, 20.0);
            let mut n = 0usize;
            let mut side: Option<bool> = None;
            for &(_, v) in &s {
                let now = if v < 0.35 {
                    Some(false)
                } else if v > 0.55 {
                    Some(true)
                } else {
                    side
                };
                if let (Some(prev), Some(curr)) = (side, now)
                    && prev != curr
                {
                    n += 1;
                }
                side = now;
            }
            (
                n,
                s.last().map_or(0.0, |l| l.0) - s.first().map_or(0.0, |f| f.0),
            )
        };
        if steady
            && let (Some(_), Some(down)) =
                (self.window("o2_b1s1", 20.0), self.window("o2_b1s2", 20.0))
        {
            let ((up_n, dt), (down_n, _)) = (crossings("o2_b1s1"), crossings("o2_b1s2"));
            if dt >= 15.0
                && up_n >= 6
                && down.max - down.min > 0.4
                && down_n as f64 >= 0.7 * up_n as f64
            {
                out.push(
                    finding(
                        "catalyst_efficiency_suspect",
                        Warning,
                        &[("up", up_n as f64), ("down", down_n as f64)],
                    )
                    .because(&[
                        "catalyst_worn",
                        "exhaust_leak_rear",
                        "rear_o2",
                    ]),
                );
            }
        } else if running {
            self.hold(out, |id| id == "catalyst_efficiency_suspect");
        }
        // Rear sensor stuck lean for a minute while the front one switches
        // normally: after the catalyst the average mixture is not lean, so
        // outside air (a leak) or the sensor itself is the suspect. After a
        // fuel cut the catalyst is full of oxygen for a while: none may
        // have happened in the last 100 s.
        let unverified_lean = out.iter().any(|f| {
            f.id.starts_with("mixture_unverified_")
                && f.values.get("total").is_some_and(|t| *t > 8.0)
        });
        if hot
            && !self.fuel_cut(100.0)
            && !Self::lean_now(out)
            && !unverified_lean
            && let (Some(up), Some(down)) = (self.window("o2_b1s1", 20.0), self.latest("o2_b1s2"))
            && up.dt >= 16.0
            && up.max - up.min > 0.5
            && self.hyst(
                "o2_rear_stuck_lean",
                self.sustained("o2_b1s2", 60.0, |v| v < 0.2),
                down < 0.3,
            )
        {
            out.push(
                finding("o2_rear_stuck_lean", Info, &[("value", down)]).because(&[
                    "exhaust_leak_rear",
                    "rear_o2",
                    "sensor_wiring",
                ]),
            );
        }
    }

    /// Engine working hard for half a minute while the car reports 0 km/h:
    /// the car is moving, the speed signal is missing.
    ///
    /// A car standing still can also load its engine on its own: a hybrid
    /// charging its battery, a diesel burning off the soot in its particulate
    /// filter (DPF regeneration). So the driver must be pressing the pedal
    /// when the car reports it; without the pedal, cars that show a hybrid
    /// battery or a DPF are not judged, and the RPM must change (a car on the
    /// move changes speed; an engine working for itself holds a steady RPM).
    fn speed_rules(&self, out: &mut Vec<Finding>) {
        let driver = if self.latest("relative_pedal").is_some() {
            self.sustained("relative_pedal", 30.0, |p| p > 5.0)
        } else {
            let self_load = self
                .history
                .keys()
                .any(|k| k == "hybrid_battery_life" || k.starts_with("dpf_"));
            !self_load
                && self
                    .window("rpm", 30.0)
                    .is_some_and(|r| r.max - r.min >= 150.0)
        };
        if self.running()
            && driver
            && self.sustained("speed", 30.0, |v| v < 1.0)
            && self.sustained("rpm", 30.0, |r| r > 1800.0)
            && self.sustained("engine_load", 30.0, |l| l > 40.0)
        {
            out.push(finding("speed_no_signal", Severity::Info, &[]).because(&[
                "speed_sensor",
                "abs_module",
                "sensor_wiring",
            ]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds the same values once per second from `from` for `secs` seconds,
    /// evaluating every second like the app does, and returns the last result.
    fn feed(i: &mut Interpreter, from: u32, secs: u32, values: &[(&str, f64)]) -> Vec<Finding> {
        let mut last = Vec::new();
        for n in from..from + secs {
            for (k, v) in values {
                i.push(k, n as f64, *v);
            }
            last = i.evaluate();
        }
        last
    }

    fn ids(f: &[Finding]) -> Vec<&str> {
        f.iter().map(|f| f.id.as_str()).collect()
    }

    fn has(f: &[Finding], id: &str) -> bool {
        f.iter().any(|f| f.id == id)
    }

    /// Warm engine at idle, closed loop, after a long run.
    const WARM_IDLE: [(&str, f64); 6] = [
        ("rpm", 800.0),
        ("coolant_temp", 90.0),
        ("run_time", 1200.0),
        ("speed", 0.0),
        ("engine_load", 25.0),
        ("closed_loop_b1", 1.0),
    ];

    fn with(
        base: &[(&'static str, f64)],
        extra: &[(&'static str, f64)],
    ) -> Vec<(&'static str, f64)> {
        let mut v: Vec<_> = base
            .iter()
            .filter(|(k, _)| !extra.iter().any(|(e, _)| e == k))
            .copied()
            .collect();
        v.extend_from_slice(extra);
        v
    }

    // --- general behaviour ---------------------------------------------

    #[test]
    fn missing_live_value_is_unavailable_until_a_real_sample_returns() {
        let mut interpreter = Interpreter::new();
        interpreter.push("speed", 0.0, 20.0);
        interpreter.mark_missing(0.1, &["speed".to_owned()]);
        assert_eq!(interpreter.latest("speed"), None);
        interpreter.push("speed", 0.2, 0.0);
        assert_eq!(interpreter.latest("speed"), Some(0.0));
    }

    #[test]
    fn stale_values_are_ignored() {
        let mut i = Interpreter::new();
        feed(&mut i, 0, 10, &[("coolant_temp", 120.0)]);
        // Coolant leaves the dashboard; only RPM keeps coming.
        let f = feed(&mut i, 10, 10, &[("rpm", 800.0)]);
        assert!(
            !f.iter().any(|f| f.id.starts_with("coolant")),
            "{:?}",
            ids(&f)
        );
    }

    #[test]
    fn a_single_sample_is_not_enough() {
        let mut i = Interpreter::new();
        i.push("coolant_temp", 0.0, 120.0);
        assert!(!has(&i.evaluate(), "coolant_overheat"));
    }

    #[test]
    fn low_fuel_needs_ten_seconds_and_ignores_sloshing() {
        let mut i = Interpreter::new();
        // A corner: the level dips for a few seconds only.
        feed(&mut i, 0, 20, &[("fuel_level", 30.0)]);
        assert!(!has(
            &feed(&mut i, 20, 3, &[("fuel_level", 8.0)]),
            "fuel_low"
        ));
        assert!(!has(
            &feed(&mut i, 23, 5, &[("fuel_level", 30.0)]),
            "fuel_low"
        ));
        // Really low: on after 10 s, kept while just below 12 %.
        assert!(!has(
            &feed(&mut i, 28, 8, &[("fuel_level", 8.0)]),
            "fuel_low"
        ));
        assert!(has(
            &feed(&mut i, 36, 4, &[("fuel_level", 8.0)]),
            "fuel_low"
        ));
        assert!(has(
            &feed(&mut i, 40, 3, &[("fuel_level", 11.0)]),
            "fuel_low"
        ));
        // Refuelled: off.
        assert!(!has(
            &feed(&mut i, 43, 3, &[("fuel_level", 60.0)]),
            "fuel_low"
        ));
    }

    // --- coolant ---------------------------------------------------------

    #[test]
    fn overheating_needs_five_seconds_and_has_hysteresis() {
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 3, &[("coolant_temp", 117.0)]);
        assert!(!has(&f, "coolant_overheat"));
        let f = feed(&mut i, 3, 4, &[("coolant_temp", 117.0)]);
        assert_eq!(f[0].id, "coolant_overheat");
        assert_eq!(f[0].severity, Severity::Critical);
        // Hovering just below the limit keeps it on...
        assert!(has(
            &feed(&mut i, 7, 2, &[("coolant_temp", 113.0)]),
            "coolant_overheat"
        ));
        // ...a clear drop turns it off.
        assert!(!has(
            &feed(&mut i, 9, 1, &[("coolant_temp", 109.0)]),
            "coolant_overheat"
        ));
    }

    #[test]
    fn hot_but_normal_engine_is_not_flagged() {
        // Many cars run at 100–105 °C in traffic before the fan starts.
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 30, &with(&WARM_IDLE, &[("coolant_temp", 104.0)]));
        assert!(has(&f, "coolant_ok"));
        assert!(!has(&f, "coolant_high"));
        let f = feed(
            &mut i,
            30,
            12,
            &with(&WARM_IDLE, &[("coolant_temp", 109.0)]),
        );
        assert!(has(&f, "coolant_high"));
    }

    #[test]
    fn thermostat_stuck_open_after_long_run() {
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 40, &with(&WARM_IDLE, &[("coolant_temp", 60.0)]));
        assert!(has(&f, "coolant_low_thermostat"));
        // Just started: warming up is normal.
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            40,
            &with(&WARM_IDLE, &[("coolant_temp", 60.0), ("run_time", 300.0)]),
        );
        assert_eq!(ids(&f), ["engine_warming_up"]);
    }

    #[test]
    fn coolant_dropping_while_driving() {
        let driving = with(
            &WARM_IDLE,
            &[("speed", 90.0), ("rpm", 2500.0), ("engine_load", 40.0)],
        );
        let mut i = Interpreter::new();
        feed(&mut i, 0, 20, &with(&driving, &[("coolant_temp", 90.0)]));
        let f = feed(&mut i, 20, 50, &with(&driving, &[("coolant_temp", 70.0)]));
        assert!(has(&f, "coolant_drops_driving"), "{:?}", ids(&f));
        // Same temperatures while stopped in traffic: not this rule.
        let mut i = Interpreter::new();
        feed(&mut i, 0, 20, &WARM_IDLE);
        let f = feed(&mut i, 20, 50, &with(&WARM_IDLE, &[("coolant_temp", 74.0)]));
        assert!(!has(&f, "coolant_drops_driving"));
    }

    #[test]
    fn coolant_sensor_faults() {
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 8, &with(&WARM_IDLE, &[("coolant_temp", -40.0)]));
        assert_eq!(ids(&f), ["coolant_sensor_open"]);

        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            15,
            &with(&WARM_IDLE, &[("coolant_temp", 5.0), ("ambient_temp", 25.0)]),
        );
        assert!(has(&f, "coolant_sensor_implausible"));
        // Cold start on a cold morning: engine as cold as the air.
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            15,
            &with(
                &WARM_IDLE,
                &[("coolant_temp", 12.0), ("ambient_temp", 14.0)],
            ),
        );
        assert!(!has(&f, "coolant_sensor_implausible"));
    }

    // --- mixture -------------------------------------------------------------

    #[test]
    fn lean_mixture_after_ten_seconds_in_closed_loop() {
        let lean = with(&WARM_IDLE, &[("stft_b1", 6.0), ("ltft_b1", 8.0)]);
        let mut i = Interpreter::new();
        assert!(!has(&feed(&mut i, 0, 5, &lean), "mixture_lean_b1"));
        let f = feed(&mut i, 5, 6, &lean);
        let m = f.iter().find(|f| f.id == "mixture_lean_b1").expect("lean");
        assert_eq!(m.severity, Severity::Info);
        assert_eq!(m.values["total"], 14.0);
    }

    #[test]
    fn mixture_hysteresis_and_ok() {
        let mut i = Interpreter::new();
        assert!(has(
            &feed(
                &mut i,
                0,
                12,
                &with(&WARM_IDLE, &[("stft_b1", 4.0), ("ltft_b1", 8.0)])
            ),
            "mixture_lean_b1"
        ));
        // Total 9 %: still lean (clears below 8 %).
        assert!(has(
            &feed(
                &mut i,
                12,
                12,
                &with(&WARM_IDLE, &[("stft_b1", 1.0), ("ltft_b1", 8.0)])
            ),
            "mixture_lean_b1"
        ));
        let f = feed(
            &mut i,
            24,
            12,
            &with(&WARM_IDLE, &[("stft_b1", 0.0), ("ltft_b1", 3.0)]),
        );
        assert_eq!(ids(&f), ["coolant_ok", "mixture_ok"]);
    }

    #[test]
    fn mixture_ignored_when_conditions_are_wrong() {
        let lean = with(&WARM_IDLE, &[("stft_b1", 15.0), ("ltft_b1", 15.0)]);
        // Open loop (cold start enrichment, full throttle).
        let mut i = Interpreter::new();
        assert!(
            !feed(&mut i, 0, 15, &with(&lean, &[("closed_loop_b1", 0.0)]))
                .iter()
                .any(|f| f.id.starts_with("mixture"))
        );
        // Cold engine.
        let mut i = Interpreter::new();
        assert!(
            !feed(&mut i, 0, 15, &with(&lean, &[("coolant_temp", 50.0)]))
                .iter()
                .any(|f| f.id.starts_with("mixture"))
        );
        // Fuel cut while slowing down.
        let mut i = Interpreter::new();
        let cut = with(
            &lean,
            &[("rpm", 2200.0), ("engine_load", 5.0), ("speed", 60.0)],
        );
        assert!(
            !feed(&mut i, 0, 15, &cut)
                .iter()
                .any(|f| f.id.starts_with("mixture"))
        );
        // Just started.
        let mut i = Interpreter::new();
        assert!(
            !feed(&mut i, 0, 15, &with(&lean, &[("run_time", 20.0)]))
                .iter()
                .any(|f| f.id.starts_with("mixture"))
        );
    }

    #[test]
    fn missing_loop_state_reports_uncertainty_without_a_mixture_diagnosis() {
        let mut samples = with(&WARM_IDLE, &[("stft_b1", -6.0), ("ltft_b1", -8.0)]);
        samples.retain(|(key, _)| *key != "closed_loop_b1");
        let mut i = Interpreter::new();
        let found = feed(&mut i, 0, 12, &samples);
        assert!(has(&found, "mixture_unverified_b1"));
        assert!(!has(&found, "mixture_rich_b1"));
        let confirmed = with(&samples, &[("closed_loop_b1", 1.0)]);
        let found = feed(&mut i, 13, 12, &confirmed);
        assert!(has(&found, "mixture_rich_b1"));
        assert!(!has(&found, "mixture_unverified_b1"));
    }

    #[test]
    fn mixture_verdict_is_not_confirmed_during_fuel_cut() {
        let lean = with(&WARM_IDLE, &[("stft_b1", 6.0), ("ltft_b1", 8.0)]);
        let mut i = Interpreter::new();
        assert!(has(&feed(&mut i, 0, 12, &lean), "mixture_lean_b1"));
        let cut = with(
            &lean,
            &[("rpm", 2200.0), ("engine_load", 5.0), ("speed", 60.0)],
        );
        assert!(!has(&feed(&mut i, 12, 3, &cut), "mixture_lean_b1"));
    }

    #[test]
    fn zero_crossing_does_not_bypass_settling() {
        for (start, jump, id) in [
            (0., 25., "mixture_very_lean_b1"),
            (-1., 25., "mixture_very_lean_b1"),
            (0., -25., "mixture_very_rich_b1"),
            (1., -25., "mixture_very_rich_b1"),
        ] {
            let mut i = Interpreter::new();
            let base = with(&WARM_IDLE, &[("stft_b1", 0.), ("ltft_b1", start)]);
            feed(&mut i, 0, 12, &base);
            let high = with(&base, &[("ltft_b1", jump)]);
            let transition = feed(&mut i, 12, 1, &high);
            assert!(!has(&transition, id));
            assert!(!has(&transition, "mixture_ok"));
            assert!(has(&feed(&mut i, 13, 7, &high), id));
        }
    }

    #[test]
    fn one_second_ltft_jump_is_not_a_rich_mixture() {
        // Onix 2022 (08/12/2026): LTFT -6.25 % drops to -18.75 % for about
        // one second when the load cell changes.
        let base = with(&WARM_IDLE, &[("stft_b1", -2.0), ("ltft_b1", -6.25)]);
        let jump = with(&base, &[("ltft_b1", -18.75)]);
        let mut i = Interpreter::new();
        assert!(has(&feed(&mut i, 0, 12, &base), "mixture_ok"));
        for f in [feed(&mut i, 12, 1, &jump), feed(&mut i, 13, 3, &base)] {
            assert!(has(&f, "mixture_ok"), "{:?}", ids(&f));
            assert!(
                !f.iter()
                    .any(|f| f.id.starts_with("mixture_very_rich") || f.id == "mixture_rich_b1")
            );
        }
        // Held for longer than LTFT_SETTLE_S it is a real finding.
        let f = feed(&mut i, 16, 7, &jump);
        assert!(has(&f, "mixture_very_rich_b1"), "{:?}", ids(&f));
    }

    #[test]
    fn very_rich_second_bank() {
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            12,
            &with(&WARM_IDLE, &[("stft_b2", -10.0), ("ltft_b2", -15.0)]),
        );
        let m = f
            .iter()
            .find(|f| f.id == "mixture_very_rich_b2")
            .expect("rich");
        assert_eq!(m.severity, Severity::Warning);
    }

    // --- battery and charging ------------------------------------------

    #[test]
    fn charging_rules() {
        let mut i = Interpreter::new();
        assert!(has(
            &feed(
                &mut i,
                0,
                30,
                &with(&WARM_IDLE, &[("battery_voltage", 12.3)])
            ),
            "charging_low"
        ));
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            40,
            &with(&WARM_IDLE, &[("battery_voltage", 12.9)]),
        );
        assert!(has(&f, "charging_smart") && !has(&f, "charging_low"));
        let mut i = Interpreter::new();
        assert!(has(
            &feed(
                &mut i,
                0,
                30,
                &with(&WARM_IDLE, &[("battery_voltage", 15.3)])
            ),
            "charging_high"
        ));
        let mut i = Interpreter::new();
        assert!(has(
            &feed(
                &mut i,
                0,
                30,
                &with(&WARM_IDLE, &[("battery_voltage", 14.2)])
            ),
            "charging_ok"
        ));
    }

    #[test]
    fn no_charging_verdict_right_after_start() {
        let mut i = Interpreter::new();
        feed(&mut i, 0, 3, &[("rpm", 0.0), ("battery_voltage", 12.5)]);
        let f = feed(&mut i, 3, 10, &[("rpm", 900.0), ("battery_voltage", 12.2)]);
        assert!(
            !f.iter().any(|f| f.id.starts_with("charging")),
            "{:?}",
            ids(&f)
        );
    }

    #[test]
    fn coolant_slow_adapter_short_and_heat_soak() {
        // Slow adapter: one reading every 6 s still confirms an overheat,
        // and 120 °C is never "normal".
        let mut i = Interpreter::new();
        let mut last = Vec::new();
        for n in 0..20 {
            i.push("rpm", n as f64 * 6.0, 900.0);
            i.push("coolant_temp", n as f64 * 6.0, 120.0);
            last = i.evaluate();
        }
        assert!(has(&last, "coolant_overheat"), "{:?}", ids(&last));
        assert!(!has(&last, "coolant_ok"));
        // Shorted sensor: 215 °C is a wiring fault, not an engine to stop.
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 10, &[("rpm", 900.0), ("coolant_temp", 215.0)]);
        assert!(has(&f, "coolant_sensor_short") && !has(&f, "coolant_overheat"));
        // Engine off, temperature rising a little: no warning, no "normal".
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 30, &[("rpm", 0.0), ("coolant_temp", 112.0)]);
        assert!(
            f.iter().all(|f| !f.id.starts_with("coolant")),
            "{:?}",
            ids(&f)
        );
    }

    #[test]
    fn held_verdicts_expire() {
        let mut i = Interpreter::new();
        feed(&mut i, 0, 30, &with(&WARM_IDLE, &[("rpm", 1300.0)]));
        // Drives off: the idle verdict does not follow the car down the road.
        let f = feed(
            &mut i,
            30,
            5,
            &with(&WARM_IDLE, &[("rpm", 2300.0), ("speed", 80.0)]),
        );
        assert!(
            !f.iter().any(|f| f.id.starts_with("idle_")),
            "{:?}",
            ids(&f)
        );
    }

    #[test]
    fn battery_with_engine_off() {
        let off = |v: f64| [("rpm", 0.0), ("battery_voltage", v)];
        let mut i = Interpreter::new();
        // A start-stop pause (engine off for a few seconds) is no verdict.
        assert!(feed(&mut i, 0, 8, &off(11.6)).is_empty());
        assert!(has(&feed(&mut i, 8, 30, &off(11.6)), "battery_low"));
        let mut i = Interpreter::new();
        assert!(has(&feed(&mut i, 0, 35, &off(12.1)), "battery_partial"));
        // Ignition on (the computer answers): 12.25 V is a charged battery.
        let mut i = Interpreter::new();
        assert!(has(&feed(&mut i, 0, 35, &off(12.25)), "battery_ok"));
        let mut i = Interpreter::new();
        assert!(has(&feed(&mut i, 0, 35, &off(12.6)), "battery_ok"));
        // Without RPM we cannot tell whether the engine runs: no verdict.
        let mut i = Interpreter::new();
        assert!(feed(&mut i, 0, 8, &[("battery_voltage", 11.8)]).is_empty());
    }

    #[test]
    fn cranking_dip_requires_a_reading_before_the_start() {
        use crate::session::Frame;
        for (ages, expected) in [([0, 0], false), ([0, 100], false), ([100, 0], true)] {
            let mut i = Interpreter::new();
            for (t, rpm, v) in [(0, 0., 12.5), (1000, 900., 9.1), (2000, 900., 14.1)] {
                i.push_frame(&Frame {
                    t_ms: t,
                    values: [("rpm", rpm), ("battery_voltage", v)].into(),
                    sample_ages_ms: if t == 1000 {
                        ages.into()
                    } else {
                        Box::default()
                    },
                    ..Frame::default()
                });
            }
            assert_eq!(has(&i.evaluate(), "cranking_voltage_low"), expected);
        }
    }

    #[test]
    fn cranking_voltage() {
        let start = |dip: f64| {
            let mut i = Interpreter::new();
            feed(&mut i, 0, 3, &[("rpm", 0.0), ("battery_voltage", 12.5)]);
            feed(&mut i, 3, 1, &[("rpm", 200.0), ("battery_voltage", dip)]);
            feed(&mut i, 4, 5, &[("rpm", 900.0), ("battery_voltage", 14.1)])
        };
        let f = start(9.1);
        assert_eq!(
            f.iter()
                .find(|f| f.id == "cranking_voltage_low")
                .unwrap()
                .values["value"],
            9.1
        );
        assert!(!has(&start(10.4), "cranking_voltage_low"));
        // Reading started with the engine already running: no claim.
        let mut i = Interpreter::new();
        i.push("battery_voltage", 0.0, 9.0);
        assert!(!has(
            &feed(&mut i, 1, 5, &[("rpm", 900.0), ("battery_voltage", 14.1)]),
            "cranking_voltage_low"
        ));
    }

    // --- idle ------------------------------------------------------------------

    #[test]
    fn high_idle_only_when_stopped_and_warm() {
        let mut i = Interpreter::new();
        assert!(has(
            &feed(&mut i, 0, 12, &with(&WARM_IDLE, &[("rpm", 1250.0)])),
            "idle_high"
        ));
        let mut i = Interpreter::new();
        assert!(!has(
            &feed(
                &mut i,
                0,
                12,
                &with(&WARM_IDLE, &[("rpm", 1250.0), ("speed", 50.0)])
            ),
            "idle_high"
        ));
        let mut i = Interpreter::new();
        assert!(!has(
            &feed(
                &mut i,
                0,
                12,
                &with(&WARM_IDLE, &[("rpm", 1250.0), ("coolant_temp", 40.0)])
            ),
            "idle_high"
        ));
    }

    #[test]
    fn hybrid_charging_at_high_load_is_not_high_idle() {
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            12,
            &with(&WARM_IDLE, &[("rpm", 1400.0), ("engine_load", 45.0)]),
        );
        assert!(!has(&f, "idle_high"));
    }

    #[test]
    fn non_finite_values_are_ignored() {
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 12, &with(&WARM_IDLE, &[("stft_b1", f64::NAN)]));
        assert!(!has(&f, "mixture_ok"));
    }

    #[test]
    fn revving_in_neutral_is_not_idle() {
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 12, &with(&WARM_IDLE, &[("rpm", 2500.0)]));
        assert!(!has(&f, "idle_high") && !has(&f, "idle_unstable"));
    }

    #[test]
    fn unstable_idle() {
        let mut i = Interpreter::new();
        feed(&mut i, 0, 10, &WARM_IDLE);
        for n in 10..30 {
            let rpm = if n % 2 == 0 { 650.0 } else { 950.0 };
            for (k, v) in with(&WARM_IDLE, &[("rpm", rpm)]) {
                i.push(k, n as f64, v);
            }
        }
        assert!(has(&i.evaluate(), "idle_unstable"));
        // One step (A/C compressor kicks in) is normal.
        let mut i = Interpreter::new();
        feed(&mut i, 0, 20, &WARM_IDLE);
        let f = feed(&mut i, 20, 8, &with(&WARM_IDLE, &[("rpm", 1050.0)]));
        assert!(!has(&f, "idle_unstable"));
    }

    #[test]
    fn weak_idle_vacuum() {
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            20,
            &with(
                &WARM_IDLE,
                &[
                    ("intake_map", 75.0),
                    ("baro_pressure", 95.0),
                    ("stft_b1", 1.0),
                ],
            ),
        );
        assert!(has(&f, "idle_vacuum_low"));
        // A diesel (no fuel trims, no narrow-band sensor) has no vacuum at all.
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            20,
            &with(
                &WARM_IDLE,
                &[("intake_map", 101.0), ("baro_pressure", 100.0)],
            ),
        );
        assert!(!has(&f, "idle_vacuum_low"));
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            20,
            &with(&WARM_IDLE, &[("intake_map", 35.0), ("baro_pressure", 95.0)]),
        );
        assert!(!has(&f, "idle_vacuum_low"));
    }

    // --- air sensors ---------------------------------------------------------

    #[test]
    fn map_vs_baro_with_engine_off() {
        let mut i = Interpreter::new();
        let off = [("rpm", 0.0), ("intake_map", 80.0), ("baro_pressure", 95.0)];
        // Right after the engine stops the manifold may still hold vacuum.
        assert!(!has(&feed(&mut i, 0, 50, &off), "map_baro_mismatch"));
        assert!(has(&feed(&mut i, 50, 15, &off), "map_baro_mismatch"));
        let mut i = Interpreter::new();
        assert!(!has(
            &feed(
                &mut i,
                0,
                8,
                &[("rpm", 0.0), ("intake_map", 93.0), ("baro_pressure", 95.0)]
            ),
            "map_baro_mismatch"
        ));
        // Engine running: manifold vacuum is normal.
        let mut i = Interpreter::new();
        assert!(!has(
            &feed(
                &mut i,
                0,
                8,
                &with(&WARM_IDLE, &[("intake_map", 35.0), ("baro_pressure", 95.0)])
            ),
            "map_baro_mismatch"
        ));
    }

    #[test]
    fn maf_without_signal() {
        let mut i = Interpreter::new();
        assert!(has(
            &feed(&mut i, 0, 15, &with(&WARM_IDLE, &[("maf", 0.1)])),
            "maf_no_signal"
        ));
        let mut i = Interpreter::new();
        assert!(!has(
            &feed(&mut i, 0, 15, &with(&WARM_IDLE, &[("maf", 3.2)])),
            "maf_no_signal"
        ));
    }

    #[test]
    fn intake_air_temperature() {
        for a in [-40.0, 120.0] {
            let mut i = Interpreter::new();
            let readings = with(
                &WARM_IDLE,
                &[
                    ("speed", 80.0),
                    ("rpm", 2500.0),
                    ("engine_load", 40.0),
                    ("intake_temp", 28.0),
                    ("ambient_temp", a),
                ],
            );
            let f = feed(&mut i, 0, 35, &readings);
            assert!(!has(&f, "intake_hot") && !has(&f, "intake_sensor_implausible"));
        }
        let driving = with(
            &WARM_IDLE,
            &[("speed", 80.0), ("rpm", 2500.0), ("engine_load", 40.0)],
        );
        let mut i = Interpreter::new();
        assert!(has(
            &feed(
                &mut i,
                0,
                35,
                &with(&driving, &[("intake_temp", 70.0), ("ambient_temp", 28.0)])
            ),
            "intake_hot"
        ));
        // Stopped in traffic: heat soak is normal.
        let mut i = Interpreter::new();
        assert!(!has(
            &feed(
                &mut i,
                0,
                35,
                &with(&WARM_IDLE, &[("intake_temp", 70.0), ("ambient_temp", 28.0)])
            ),
            "intake_hot"
        ));
        // Sensor reading far below the outside air.
        let mut i = Interpreter::new();
        assert!(has(
            &feed(
                &mut i,
                0,
                15,
                &with(&WARM_IDLE, &[("intake_temp", 5.0), ("ambient_temp", 28.0)])
            ),
            "intake_sensor_implausible"
        ));
        let mut i = Interpreter::new();
        assert!(has(
            &feed(&mut i, 0, 8, &with(&WARM_IDLE, &[("intake_temp", -40.0)])),
            "intake_sensor_open"
        ));
    }

    // --- exhaust ---------------------------------------------------------------

    #[test]
    fn flat_o2_sensor() {
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 22, &with(&WARM_IDLE, &[("o2_b1s1", 0.45)]));
        let o2 = f.iter().find(|f| f.id == "o2_not_switching").expect("flat");
        // Stuck in the middle: a cold or disconnected sensor first.
        assert_eq!(o2.clues, ["o2_stuck_mid"]);
        assert_eq!(o2.causes[0], "o2_heater");
        // Stuck lean: the mixture may really be lean.
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 22, &with(&WARM_IDLE, &[("o2_b1s1", 0.1)]));
        let o2 = f.iter().find(|f| f.id == "o2_not_switching").expect("flat");
        assert_eq!(o2.clues, ["o2_stuck_lean"]);
        assert_eq!(o2.causes[0], "real_lean");
        // 10 s flat is not enough (could be the reading pace).
        let mut i = Interpreter::new();
        assert!(!has(
            &feed(&mut i, 0, 11, &with(&WARM_IDLE, &[("o2_b1s1", 0.45)])),
            "o2_not_switching"
        ));
    }

    #[test]
    fn lean_o2_during_fuel_cut_is_normal() {
        let mut i = Interpreter::new();
        let cut = with(
            &WARM_IDLE,
            &[("rpm", 2200.0), ("engine_load", 5.0), ("o2_b1s1", 0.08)],
        );
        assert!(!has(&feed(&mut i, 0, 22, &cut), "o2_not_switching"));
        // Open loop: the computer is not using the sensor.
        let mut i = Interpreter::new();
        let open = with(&WARM_IDLE, &[("closed_loop_b1", 0.0), ("o2_b1s1", 0.8)]);
        assert!(!has(&feed(&mut i, 0, 22, &open), "o2_not_switching"));
        // Full load without PID 03: rich on purpose.
        let mut i = Interpreter::new();
        let full: Vec<_> = with(
            &WARM_IDLE,
            &[("rpm", 4500.0), ("engine_load", 100.0), ("o2_b1s1", 0.85)],
        )
        .into_iter()
        .filter(|(k, _)| *k != "closed_loop_b1")
        .collect();
        assert!(!has(&feed(&mut i, 0, 25, &full), "o2_not_switching"));
    }

    fn cruise_with_o2(down_switches: bool) -> Vec<Finding> {
        let cruise = with(
            &WARM_IDLE,
            &[("rpm", 2400.0), ("speed", 90.0), ("engine_load", 40.0)],
        );
        let mut i = Interpreter::new();
        feed(&mut i, 0, 10, &cruise);
        for n in 10..35 {
            let up = if n % 2 == 0 { 0.1 } else { 0.8 };
            let down = if down_switches { up } else { 0.65 };
            for (k, v) in with(&cruise, &[("o2_b1s1", up), ("o2_b1s2", down)]) {
                i.push(k, n as f64, v);
            }
        }
        i.evaluate()
    }

    #[test]
    fn tired_catalyst() {
        assert!(has(&cruise_with_o2(true), "catalyst_efficiency_suspect"));
        assert!(!has(&cruise_with_o2(false), "catalyst_efficiency_suspect"));
    }

    #[test]
    fn tired_catalyst_needs_two_windows_for_a_warning() {
        let cruise = with(
            &WARM_IDLE,
            &[("rpm", 2400.0), ("speed", 90.0), ("engine_load", 40.0)],
        );
        let mut i = Interpreter::new();
        feed(&mut i, 0, 10, &cruise);
        let severity_at = |from: usize, to: usize, i: &mut Interpreter| {
            let mut last = None;
            for n in from..to {
                let v = if n % 2 == 0 { 0.1 } else { 0.8 };
                for (k, val) in with(&cruise, &[("o2_b1s1", v), ("o2_b1s2", v)]) {
                    i.push(k, n as f64, val);
                }
                last = i
                    .evaluate()
                    .into_iter()
                    .find(|f| f.id == "catalyst_efficiency_suspect")
                    .map(|f| f.severity);
            }
            last
        };
        // First window: only information.
        assert_eq!(severity_at(10, 35, &mut i), Some(Severity::Info));
        // Seen again in a separate window: warning.
        assert_eq!(severity_at(35, 60, &mut i), Some(Severity::Warning));
    }

    #[test]
    fn catalyst_temperature() {
        let mut i = Interpreter::new();
        // Around 900 °C can be normal under heavy load (often a calculated
        // value): only above 950 °C for 10 s.
        assert!(!has(
            &feed(&mut i, 0, 20, &[("catalyst_temp_b1s1", 920.0)]),
            "catalyst_overheat"
        ));
        let mut i = Interpreter::new();
        assert!(!has(
            &feed(&mut i, 0, 5, &[("catalyst_temp_b1s1", 980.0)]),
            "catalyst_overheat"
        ));
        let f = feed(&mut i, 5, 7, &[("catalyst_temp_b1s1", 980.0)]);
        let c = f.iter().find(|f| f.id == "catalyst_overheat").expect("hot");
        assert_eq!(c.causes[0], "misfire");
        // Long full load: the load comes first.
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            35,
            &[("catalyst_temp_b1s1", 980.0), ("engine_load", 85.0)],
        );
        let c = f.iter().find(|f| f.id == "catalyst_overheat").expect("hot");
        assert_eq!(c.causes[0], "heavy_load");
        assert_eq!(c.clues, ["heavy_load"]);
    }

    // --- causes and clues ------------------------------------------------------

    fn get<'a>(f: &'a [Finding], id: &str) -> &'a Finding {
        f.iter()
            .find(|f| f.id == id)
            .unwrap_or_else(|| panic!("{id} missing in {:?}", ids(f)))
    }

    const CRUISE: [(&str, f64); 3] = [("rpm", 2500.0), ("speed", 90.0), ("engine_load", 40.0)];

    /// Idle, then cruise, then idle again, with the given trims (STFT, LTFT)
    /// at idle and at cruise. Returns the findings at the end.
    fn idle_cruise_idle(idle: (f64, f64), cruise: (f64, f64)) -> Vec<Finding> {
        let at_idle = with(&WARM_IDLE, &[("stft_b1", idle.0), ("ltft_b1", idle.1)]);
        let cruising = with(
            &with(&WARM_IDLE, &CRUISE),
            &[("stft_b1", cruise.0), ("ltft_b1", cruise.1)],
        );
        let mut i = Interpreter::new();
        feed(&mut i, 0, 15, &at_idle);
        feed(&mut i, 15, 15, &cruising);
        feed(&mut i, 30, 15, &at_idle)
    }

    #[test]
    fn lean_only_at_idle_points_to_an_air_leak() {
        let f = idle_cruise_idle((6.0, 8.0), (0.0, 2.0));
        let m = get(&f, "mixture_lean_b1");
        assert_eq!(m.clues, ["lean_idle_only"]);
        assert_eq!(m.causes[0], "vacuum_leak");
        assert_eq!((m.values["idle"], m.values["cruise"]), (14.0, 2.0));
        // Several causes stay listed: the readings cannot pin one down.
        assert!(m.causes.len() >= 3);
    }

    #[test]
    fn lean_under_load_points_to_fuel_delivery() {
        let mut i = Interpreter::new();
        let at_idle = with(&WARM_IDLE, &[("stft_b1", 0.0), ("ltft_b1", 2.0)]);
        let cruising = with(
            &with(&WARM_IDLE, &CRUISE),
            &[("stft_b1", 6.0), ("ltft_b1", 10.0)],
        );
        feed(&mut i, 0, 15, &at_idle);
        let f = feed(&mut i, 15, 15, &cruising);
        let m = get(&f, "mixture_lean_b1");
        assert_eq!(m.clues, ["lean_under_load"]);
        // No MAF or MAP on screen: the air sensor is named in general.
        assert_eq!(m.causes[..2], ["fuel_pressure_low", "air_sensor"]);
    }

    #[test]
    fn lean_everywhere_keeps_the_usual_order() {
        let f = idle_cruise_idle((6.0, 8.0), (6.0, 8.0));
        let m = get(&f, "mixture_lean_b1");
        assert!(m.clues.is_empty());
        assert_eq!(m.causes[0], "vacuum_leak");
        // A car with a MAF names it.
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            12,
            &with(
                &WARM_IDLE,
                &[("stft_b1", 6.0), ("ltft_b1", 8.0), ("maf", 3.0)],
            ),
        );
        assert!(
            get(&f, "mixture_lean_b1")
                .causes
                .contains(&"maf_dirty".into())
        );
    }

    #[test]
    fn rich_only_at_idle_points_to_vapors() {
        let f = idle_cruise_idle((-8.0, -6.0), (0.0, -2.0));
        let m = get(&f, "mixture_rich_b1");
        assert_eq!(m.clues, ["rich_idle_only"]);
        assert_eq!(m.causes[0], "evap_purge");
    }

    #[test]
    fn rich_mixture_names_a_recent_fuel_switch() {
        let f = idle_cruise_idle((-8.0, -6.0), (0.0, -2.0));
        assert!(
            get(&f, "mixture_rich_b1")
                .causes
                .iter()
                .any(|c| c == "flex_fuel")
        );
    }

    #[test]
    fn one_bank_or_both() {
        let one = with(
            &WARM_IDLE,
            &[
                ("stft_b1", 6.0),
                ("ltft_b1", 8.0),
                ("stft_b2", 0.0),
                ("ltft_b2", 1.0),
            ],
        );
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 12, &one);
        let m = get(&f, "mixture_lean_b1");
        assert_eq!(m.clues, ["one_bank"]);
        assert_eq!(m.causes[0], "bank_side");
        // Shared causes go to the end.
        assert_eq!(m.causes.last().unwrap(), "flex_fuel");
        assert!(!has(&f, "mixture_lean_b2"));

        let both = with(
            &WARM_IDLE,
            &[
                ("stft_b1", 6.0),
                ("ltft_b1", 8.0),
                ("stft_b2", 5.0),
                ("ltft_b2", 7.0),
            ],
        );
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 12, &both);
        for id in ["mixture_lean_b1", "mixture_lean_b2"] {
            let m = get(&f, id);
            assert_eq!(m.clues, ["both_banks"]);
            assert!(!m.causes.contains(&"bank_side".into()));
        }
    }

    #[test]
    fn rich_while_purging_the_canister() {
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            12,
            &with(
                &WARM_IDLE,
                &[("stft_b1", -8.0), ("ltft_b1", -5.0), ("evap_purge", 45.0)],
            ),
        );
        let m = get(&f, "mixture_rich_b1");
        assert_eq!(m.clues, ["purge_active"]);
        assert_eq!(m.causes[0], "evap_purge");
        assert_eq!(m.values["purge"], 45.0);
    }

    #[test]
    fn overheating_causes_depend_on_speed() {
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 40, &with(&WARM_IDLE, &[("coolant_temp", 116.0)]));
        let c = get(&f, "coolant_overheat");
        assert_eq!(c.clues, ["overheat_stopped"]);
        assert_eq!(c.causes[0], "cool_fan");

        let mut i = Interpreter::new();
        let driving = with(&with(&WARM_IDLE, &CRUISE), &[("coolant_temp", 116.0)]);
        let c = feed(&mut i, 0, 40, &driving);
        let c = get(&c, "coolant_overheat");
        assert_eq!(c.clues, ["overheat_moving"]);
        assert_eq!(c.causes[0], "cool_level");
        assert_eq!(c.causes.last().unwrap(), "cool_fan");

        // Without speed: the usual order, no clue.
        let mut i = Interpreter::new();
        let c = feed(&mut i, 0, 10, &[("coolant_temp", 116.0)]);
        let c = get(&c, "coolant_overheat");
        assert!(c.clues.is_empty());
        assert_eq!(c.causes.len(), 6);
    }

    #[test]
    fn thermostat_in_cold_weather() {
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            40,
            &with(
                &WARM_IDLE,
                &[("coolant_temp", 60.0), ("ambient_temp", -2.0)],
            ),
        );
        let c = get(&f, "coolant_low_thermostat");
        assert_eq!(c.clues, ["cold_weather"]);
        assert_eq!(c.causes[0], "cold_idle");
    }

    #[test]
    fn sensor_compared_with_outside_air_only_after_a_few_minutes() {
        // Sunny parking lot: the bumper sensor reads more than the engine.
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            15,
            &with(
                &WARM_IDLE,
                &[
                    ("coolant_temp", 25.0),
                    ("ambient_temp", 45.0),
                    ("intake_temp", 26.0),
                    ("run_time", 40.0),
                ],
            ),
        );
        assert!(!has(&f, "coolant_sensor_implausible"));
        assert!(!has(&f, "intake_sensor_implausible"));
    }

    #[test]
    fn low_charging_at_idle_that_charges_when_revving() {
        let mut i = Interpreter::new();
        feed(
            &mut i,
            0,
            25,
            &with(&WARM_IDLE, &[("rpm", 2000.0), ("battery_voltage", 13.9)]),
        );
        let f = feed(
            &mut i,
            25,
            30,
            &with(&WARM_IDLE, &[("battery_voltage", 12.3)]),
        );
        let c = get(&f, "charging_low");
        assert_eq!(c.clues, ["charges_revving"]);
        assert_eq!(c.causes[0], "electric_load");
        assert_eq!(c.values["rev"], 13.9);
        // Low everywhere: alternator first.
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            30,
            &with(&WARM_IDLE, &[("battery_voltage", 12.3)]),
        );
        let c = get(&f, "charging_low");
        assert!(c.clues.is_empty());
        assert_eq!(c.causes[0], "alternator");
        assert!(c.causes.contains(&"voltage_reading".into()));
    }

    #[test]
    fn brief_high_charge_when_braking_is_normal() {
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            40,
            &with(&WARM_IDLE, &[("battery_voltage", 14.2)]),
        );
        assert!(has(&f, "charging_ok"));
        // Energy recovery: 15.2 V for 15 s.
        let f = feed(
            &mut i,
            40,
            15,
            &with(&WARM_IDLE, &[("battery_voltage", 15.2)]),
        );
        assert!(!has(&f, "charging_high"), "{:?}", ids(&f));
        // ...but half a minute is too long.
        let f = feed(
            &mut i,
            55,
            20,
            &with(&WARM_IDLE, &[("battery_voltage", 15.2)]),
        );
        assert!(has(&f, "charging_high"));
        // Very high: 10 s are enough.
        let mut i = Interpreter::new();
        feed(
            &mut i,
            0,
            25,
            &with(&WARM_IDLE, &[("battery_voltage", 14.2)]),
        );
        let f = feed(
            &mut i,
            25,
            12,
            &with(&WARM_IDLE, &[("battery_voltage", 15.8)]),
        );
        assert!(has(&f, "charging_high"));
    }

    #[test]
    fn idle_with_lean_mixture_suspects_an_air_leak() {
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            15,
            &with(
                &WARM_IDLE,
                &[("rpm", 1250.0), ("stft_b1", 6.0), ("ltft_b1", 8.0)],
            ),
        );
        let c = get(&f, "idle_high");
        assert_eq!(c.clues, ["with_lean"]);
        assert_eq!(c.causes[0], "vacuum_leak");
        // Without the lean mixture the A/C comes first.
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 15, &with(&WARM_IDLE, &[("rpm", 1250.0)]));
        assert_eq!(get(&f, "idle_high").causes[0], "ac_on");
    }

    #[test]
    fn very_low_idle() {
        let mut i = Interpreter::new();
        assert!(has(
            &feed(&mut i, 0, 15, &with(&WARM_IDLE, &[("rpm", 470.0)])),
            "idle_low"
        ));
        let mut i = Interpreter::new();
        assert!(!has(
            &feed(&mut i, 0, 15, &with(&WARM_IDLE, &[("rpm", 650.0)])),
            "idle_low"
        ));
    }

    fn cruise_with_rear(rear: f64) -> Vec<Finding> {
        let cruise = with(&WARM_IDLE, &CRUISE);
        let mut i = Interpreter::new();
        let mut last = Vec::new();
        for n in 0..90 {
            let up = if n % 2 == 0 { 0.1 } else { 0.8 };
            for (k, v) in with(&cruise, &[("o2_b1s1", up), ("o2_b1s2", rear)]) {
                i.push(k, n as f64, v);
            }
            last = i.evaluate();
        }
        last
    }

    #[test]
    fn rear_oxygen_sensor_stuck_lean() {
        let f = cruise_with_rear(0.08);
        assert_eq!(get(&f, "o2_rear_stuck_lean").causes[0], "exhaust_leak_rear");
        assert!(!has(&cruise_with_rear(0.65), "o2_rear_stuck_lean"));
        // Right after a fuel cut the catalyst is full of oxygen: no claim.
        let mut i = Interpreter::new();
        let cruise = with(&WARM_IDLE, &CRUISE);
        let cut = with(&cruise, &[("engine_load", 5.0)]);
        let mut last = Vec::new();
        for n in 0..90 {
            let up = if n % 2 == 0 { 0.1 } else { 0.8 };
            let base = if n < 20 { &cut } else { &cruise };
            for (k, v) in with(base, &[("o2_b1s1", up), ("o2_b1s2", 0.08)]) {
                i.push(k, n as f64, v);
            }
            last = i.evaluate();
        }
        assert!(!has(&last, "o2_rear_stuck_lean"));
    }

    /// Feeds `values` once per second with the RPM going up and down
    /// between 2300 and 2700 (a car on the move).
    fn feed_driving(i: &mut Interpreter, secs: u32, values: &[(&str, f64)]) -> Vec<Finding> {
        let mut last = Vec::new();
        for n in 0..secs {
            for (k, v) in values {
                i.push(k, n as f64, *v);
            }
            i.push("rpm", n as f64, 2300.0 + f64::from(n % 5) * 100.0);
            last = i.evaluate();
        }
        last
    }

    #[test]
    fn speed_signal_missing() {
        // The RPM comes from `feed_driving`.
        let pulling: Vec<_> = with(&WARM_IDLE, &[("engine_load", 55.0), ("speed", 0.0)])
            .into_iter()
            .filter(|(k, _)| *k != "rpm")
            .collect();
        let mut i = Interpreter::new();
        assert!(has(&feed_driving(&mut i, 35, &pulling), "speed_no_signal"));
        // Revving in neutral: low load.
        let mut i = Interpreter::new();
        let revving = with(&pulling, &[("engine_load", 22.0)]);
        assert!(!has(&feed_driving(&mut i, 35, &revving), "speed_no_signal"));
        // Pedal reported and pressed: judged even at a steady RPM.
        let mut i = Interpreter::new();
        let pedal = with(&pulling, &[("rpm", 2500.0), ("relative_pedal", 30.0)]);
        assert!(has(&feed(&mut i, 0, 35, &pedal), "speed_no_signal"));
    }

    #[test]
    fn speed_signal_not_judged_when_the_car_loads_its_own_engine() {
        // Hybrid charging its battery while stopped: steady RPM, high load.
        let charging = with(
            &WARM_IDLE,
            &[("rpm", 2000.0), ("engine_load", 60.0), ("speed", 0.0)],
        );
        let mut i = Interpreter::new();
        assert!(!has(&feed(&mut i, 0, 60, &charging), "speed_no_signal"));
        // Same with the hybrid battery read and the RPM moving.
        let charging: Vec<_> = charging.into_iter().filter(|(k, _)| *k != "rpm").collect();
        let mut i = Interpreter::new();
        let hybrid = with(&charging, &[("hybrid_battery_life", 55.0)]);
        assert!(!has(&feed_driving(&mut i, 60, &hybrid), "speed_no_signal"));
        // Diesel burning off its particulate filter, parked.
        let mut i = Interpreter::new();
        let regen = with(&charging, &[("dpf_temp_in_b1", 600.0)]);
        assert!(!has(&feed_driving(&mut i, 60, &regen), "speed_no_signal"));
        // Pedal reported and released: not the driver.
        let mut i = Interpreter::new();
        let released = with(&charging, &[("relative_pedal", 0.0)]);
        assert!(!has(
            &feed_driving(&mut i, 60, &released),
            "speed_no_signal"
        ));
    }

    #[test]
    fn impossible_readings_are_ignored() {
        // RPM 16383 (the "no data" filler) is not an engine running.
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            30,
            &[
                ("rpm", 16383.75),
                ("coolant_temp", 112.0),
                ("battery_voltage", 12.5),
            ],
        );
        assert!(!i.running(), "{:?}", ids(&f));
        assert!(!has(&f, "idle_high"));
        // 0 V after a good reading: the good value is not kept as fresh either.
        let mut i = Interpreter::new();
        feed(&mut i, 0, 10, &[("rpm", 900.0), ("battery_voltage", 14.0)]);
        let f = feed(&mut i, 10, 30, &[("rpm", 900.0), ("battery_voltage", 0.0)]);
        assert!(i.latest("battery_voltage").is_none());
        assert!(
            f.iter().all(|f| !f.id.starts_with("charging")),
            "{:?}",
            ids(&f)
        );
    }

    #[test]
    fn heat_soak_without_the_rpm() {
        // No RPM read; no load and the car stopped: engine off, no overheat.
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            30,
            &[
                ("coolant_temp", 112.0),
                ("engine_load", 0.0),
                ("speed", 0.0),
            ],
        );
        assert!(
            f.iter().all(|f| !f.id.starts_with("coolant")),
            "{:?}",
            ids(&f)
        );
        // Run time 0: engine off too.
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 30, &[("coolant_temp", 120.0), ("run_time", 0.0)]);
        assert!(
            f.iter().all(|f| !f.id.starts_with("coolant")),
            "{:?}",
            ids(&f)
        );
        // The engine is working: still a warning without the RPM.
        let mut i = Interpreter::new();
        let f = feed(
            &mut i,
            0,
            30,
            &[
                ("coolant_temp", 112.0),
                ("engine_load", 30.0),
                ("speed", 0.0),
            ],
        );
        assert!(has(&f, "coolant_high"), "{:?}", ids(&f));
        // Nothing tells the engine state: still warns (safety first).
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 30, &[("coolant_temp", 120.0)]);
        assert!(has(&f, "coolant_overheat"), "{:?}", ids(&f));
    }

    #[test]
    fn causes_are_left_out_of_json_when_empty() {
        let f = finding("coolant_ok", Severity::Ok, &[("value", 90.0)]);
        let json = serde_json::to_string(&f).unwrap();
        assert!(!json.contains("causes") && !json.contains("clues"));
        // Old saved findings (without the fields) still load.
        let back: Finding =
            serde_json::from_str(r#"{"id":"x","severity":"info","values":{}}"#).unwrap();
        assert!(back.causes.is_empty());
    }

    #[test]
    fn demo_car_drive_has_no_false_alarms_and_explains_its_air_leak() {
        // The simulator's car has a small air leak (lean at idle only) and a
        // tired catalyst, which only shows at a steady speed: its
        // stop-and-go cycle never has one. 20 minutes of it, read at 1 Hz:
        // nothing worse than information, and the leak's clue.
        let mut i = Interpreter::new();
        let mut clues = Vec::new();
        for n in 0..1200 {
            let e = crate::simulator::engine_at(n as f64);
            let t = n as f64;
            for (k, v) in [
                ("rpm", e.rpm),
                ("speed", e.speed),
                ("engine_load", e.load),
                ("throttle", e.throttle),
                ("coolant_temp", e.coolant),
                ("intake_temp", e.intake_temp),
                ("maf", e.maf),
                ("intake_map", e.map),
                ("stft_b1", e.stft),
                ("ltft_b1", e.ltft),
                ("o2_b1s1", e.o2_up),
                ("o2_b1s2", e.o2_down),
                ("catalyst_temp_b1s1", e.catalyst_temp),
                ("module_voltage", e.module_voltage),
                ("run_time", e.run_time),
                (
                    "closed_loop_b1",
                    if e.coolant >= 60.0 && e.load >= 10.0 {
                        1.0
                    } else {
                        0.0
                    },
                ),
            ] {
                i.push(k, t, v);
            }
            let f = i.evaluate();
            let serious: Vec<_> = f.iter().filter(|f| f.severity > Severity::Info).collect();
            assert!(serious.is_empty(), "t={n}: {serious:?}");
            if let Some(m) = f.iter().find(|f| f.id == "mixture_lean_b1") {
                clues.extend(m.clues.clone());
            }
        }
        assert!(clues.iter().any(|c| c == "lean_idle_only"), "{clues:?}");
    }

    #[test]
    fn o2_crossings_handle_exact_midpoint_and_suppress_noise_deadband() {
        let cruise = with(
            &WARM_IDLE,
            &[("rpm", 2400.0), ("speed", 90.0), ("engine_load", 40.0)],
        );
        // Crossing through exact 0.45 V still counts.
        let mut i = Interpreter::new();
        feed(&mut i, 0, 10, &cruise);
        for n in 10..35 {
            let v = match n % 4 {
                0 => 0.1,
                1 | 3 => 0.45,
                _ => 0.8,
            };
            for (k, val) in with(&cruise, &[("o2_b1s1", v), ("o2_b1s2", v)]) {
                i.push(k, n as f64, val);
            }
        }
        assert!(has(&i.evaluate(), "catalyst_efficiency_suspect"));

        // Oscillation inside [0.35, 0.55] deadband around 0.45 V does not count as crossings.
        let mut i = Interpreter::new();
        feed(&mut i, 0, 10, &cruise);
        for n in 10..35 {
            let up = if n % 2 == 0 { 0.1 } else { 0.8 };
            let down = if n % 2 == 0 { 0.40 } else { 0.50 };
            for (k, val) in with(&cruise, &[("o2_b1s1", up), ("o2_b1s2", down)]) {
                i.push(k, n as f64, val);
            }
        }
        assert!(!has(&i.evaluate(), "catalyst_efficiency_suspect"));
    }

    #[test]
    fn o2_rear_stuck_lean_suppressed_by_unverified_lean_without_mode03() {
        let mut cruise: Vec<_> = with(
            &WARM_IDLE,
            &[
                ("rpm", 2400.0),
                ("speed", 90.0),
                ("engine_load", 40.0),
                ("stft_b1", 6.0),
                ("ltft_b1", 8.0),
            ],
        );
        cruise.retain(|(k, _)| *k != "closed_loop_b1");
        let mut i = Interpreter::new();
        let mut last = Vec::new();
        for n in 0..90 {
            let up = if n % 2 == 0 { 0.1 } else { 0.8 };
            for (k, v) in with(&cruise, &[("o2_b1s1", up), ("o2_b1s2", 0.08)]) {
                i.push(k, n as f64, v);
            }
            last = i.evaluate();
        }
        assert!(has(&last, "mixture_unverified_b1"));
        assert!(!has(&last, "o2_rear_stuck_lean"));

        // Normal trims without PID 03 do not suppress o2_rear_stuck_lean.
        let mut i = Interpreter::new();
        let mut last = Vec::new();
        let normal = with(&cruise, &[("stft_b1", 0.0), ("ltft_b1", 1.0)]);
        for n in 0..90 {
            let up = if n % 2 == 0 { 0.1 } else { 0.8 };
            for (k, v) in with(&normal, &[("o2_b1s1", up), ("o2_b1s2", 0.08)]) {
                i.push(k, n as f64, v);
            }
            last = i.evaluate();
        }
        assert!(has(&last, "o2_rear_stuck_lean"));
    }

    #[test]
    fn slow_cranking_preferred_voltage_source_and_expiry() {
        // Slow adapter (6 s cadence): saw_stopped uses stale_limit("rpm") and retains cranking dip,
        // then expires after 120 s of running.
        let mut i = Interpreter::new();
        for (t, rpm, bat, mod_v) in [
            (0.0, 0.0, 12.5, 12.4),
            (6.0, 0.0, 12.5, 12.4),
            (12.0, 0.0, 12.5, 12.4),
            (18.0, 200.0, 9.1, 10.5),
            (24.0, 900.0, 14.1, 14.0),
        ] {
            i.push("rpm", t, rpm);
            i.push("battery_voltage", t, bat);
            i.push("module_voltage", t, mod_v);
        }
        let f = i.evaluate();
        assert!(has(&f, "cranking_voltage_low"), "{:?}", ids(&f));
        for step in 1..=21 {
            let t = 24.0 + step as f64 * 6.0;
            i.push("rpm", t, 900.0);
            i.push("battery_voltage", t, 14.1);
            i.push("module_voltage", t, 14.0);
        }
        let f = i.evaluate();
        assert!(!has(&f, "cranking_voltage_low"), "{:?}", ids(&f));

        // Preferred source in pre_start: healthy battery_voltage ignores low module_voltage glitch.
        let mut i = Interpreter::new();
        for (t, rpm, bat, mod_v) in [
            (0.0, 0.0, 12.4, 12.4),
            (1.0, 0.0, 12.4, 12.4),
            (2.0, 0.0, 12.4, 12.4),
            (3.0, 200.0, 10.8, 8.9),
            (4.0, 900.0, 14.1, 14.0),
        ] {
            i.push("rpm", t, rpm);
            i.push("battery_voltage", t, bat);
            i.push("module_voltage", t, mod_v);
        }
        assert!(!has(&i.evaluate(), "cranking_voltage_low"));
    }

    #[test]
    fn hysteresis_and_ignition_on_rules() {
        // mixture_unverified_b1 hysteresis: enters > 10 %, stays at 9 %, clears <= 8 %.
        let mut base: Vec<_> = with(&WARM_IDLE, &[("stft_b1", 4.0), ("ltft_b1", 8.0)]);
        base.retain(|(k, _)| *k != "closed_loop_b1");
        let mut i = Interpreter::new();
        assert!(has(&feed(&mut i, 0, 12, &base), "mixture_unverified_b1"));
        assert!(has(
            &feed(&mut i, 12, 12, &with(&base, &[("stft_b1", 1.0)])),
            "mixture_unverified_b1"
        ));
        assert!(!has(
            &feed(&mut i, 24, 12, &with(&base, &[("stft_b1", -1.0)])),
            "mixture_unverified_b1"
        ));

        // battery_partial debounce and hysteresis: 1 s dip ignored; stays < 12.3 V after trigger.
        let off = |v: f64| [("rpm", 0.0), ("battery_voltage", v)];
        let mut i = Interpreter::new();
        feed(&mut i, 0, 35, &off(12.6));
        assert!(has(&feed(&mut i, 35, 1, &off(12.1)), "battery_ok"));
        assert!(has(&feed(&mut i, 36, 6, &off(12.1)), "battery_partial"));
        assert!(has(&feed(&mut i, 42, 3, &off(12.25)), "battery_partial"));
        assert!(has(&feed(&mut i, 45, 2, &off(12.6)), "battery_ok"));

        // coolant_sensor_open triggers with ignition on (engine off).
        let mut i = Interpreter::new();
        let f = feed(&mut i, 0, 8, &[("rpm", 0.0), ("coolant_temp", -40.0)]);
        assert!(has(&f, "coolant_sensor_open"));
    }

    #[test]
    fn catalyst_first_resets_after_recovery_and_engine_restart() {
        let cruise = with(
            &WARM_IDLE,
            &[("rpm", 2400.0), ("speed", 90.0), ("engine_load", 40.0)],
        );
        let mut i = Interpreter::new();
        feed(&mut i, 0, 10, &cruise);

        let push_window = |i: &mut Interpreter, from: usize, to: usize, bad: bool| {
            let mut last = None;
            for n in from..to {
                let up = if n % 2 == 0 { 0.1 } else { 0.8 };
                let down = if bad { up } else { 0.65 };
                for (k, val) in with(&cruise, &[("o2_b1s1", up), ("o2_b1s2", down)]) {
                    i.push(k, n as f64, val);
                }
                last = i
                    .evaluate()
                    .into_iter()
                    .find(|f| f.id == "catalyst_efficiency_suspect")
                    .map(|f| f.severity);
            }
            last
        };

        // First tired window -> Info, sets catalyst_first.
        assert_eq!(push_window(&mut i, 10, 35, true), Some(Severity::Info));
        assert!(i.catalyst_first.is_some());
        // Catalyst returns to normal -> catalyst_first resets to None.
        assert_eq!(push_window(&mut i, 35, 65, false), None);
        assert!(i.catalyst_first.is_none());
        // A later single tired window starts fresh as Info (not immediately Warning).
        assert_eq!(push_window(&mut i, 65, 90, true), Some(Severity::Info));
        assert!(i.catalyst_first.is_some());

        // Engine stops and restarts -> catalyst_first resets to None.
        i.push("rpm", 91.0, 0.0);
        assert!(i.catalyst_first.is_none());
        i.push("rpm", 92.0, 900.0);
        assert!(i.catalyst_first.is_none());
    }

    #[test]
    fn b3_non_finite_and_negative_timestamps_are_ignored() {
        let mut i = Interpreter::new();
        for bad_t in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -5.0] {
            i.mark_missing(bad_t, &["coolant_temp".into()]);
            i.push("coolant_temp", bad_t, 120.0);
            i.push("rpm", bad_t, 900.0);
        }
        assert_eq!(i.now, 0.0);
        assert!(i.evaluate().is_empty());

        // Subsequent valid samples still evaluate normally.
        for s in 0..=8 {
            i.push("rpm", s as f64, 900.0);
            i.push("coolant_temp", s as f64, 118.0);
            i.push("speed", s as f64, 0.0);
        }
        let found = i.evaluate();
        assert!(found.iter().any(|f| f.id == "coolant_overheat"));
    }

    #[test]
    fn out_of_order_sample_does_not_clear_missing_flag() {
        let mut i = Interpreter::new();
        i.push("battery_voltage", 9.0, 14.0);
        i.mark_missing(10.0, &["battery_voltage".into()]);
        assert_eq!(i.latest("battery_voltage"), None);

        // Late sample older than 9.0 must be dropped without clearing `missing`.
        i.push("battery_voltage", 8.5, 13.9);
        assert_eq!(i.latest("battery_voltage"), None);

        // Fresh in-order sample clears `missing` and becomes visible.
        i.push("battery_voltage", 11.0, 14.1);
        assert_eq!(i.latest("battery_voltage"), Some(14.1));
    }

    #[test]
    fn implausible_baro_does_not_trigger_idle_vacuum_low() {
        let mut i = Interpreter::new();
        for s in 0..=20 {
            let t = s as f64;
            i.push("rpm", t, 800.0);
            i.push("speed", t, 0.0);
            i.push("coolant_temp", t, 90.0);
            i.push("stft_b1", t, 0.0);
            i.push("intake_map", t, 30.0);
            i.push("baro_pressure", t, 0.0);
        }
        assert!(!i.evaluate().iter().any(|f| f.id == "idle_vacuum_low"));
    }
}
