//! Pure derived fuel-flow and instant-economy calculations matching the
//! frontend (`src/fuels.ts` and `src/fuel-calculation.ts`).
//!
//! Everything here is derived purely from recorded PID values and
//! [`FuelSnapshot`]; no state or I/O outside [`Session`].

use std::collections::HashMap;

use crate::session::{FuelSnapshot, Session};

pub const CALC_FUEL_FLOW_KEY: &str = "calc_fuel_flow";
pub const CALC_ECONOMY_KEY: &str = "calc_economy";

/// Above this flow (L/h) a reading is treated as a sensor glitch (e.g. `0xFFFF`).
pub const MAX_PLAUSIBLE_LPH: f64 = 500.0;
/// Deceleration fuel cut-off (DFCO): very low engine load above idle speed.
pub const DFCO_LOAD: f64 = 10.0;
pub const DFCO_RPM: f64 = 1400.0;

/// Ethanol in Brazilian regular/additive gasoline, % by volume (ANP / CNPE).
pub const ETHANOL_IN_GASOLINE: f64 = 32.0;
/// Ethanol in Brazilian premium gasoline, % by volume.
pub const ETHANOL_IN_PREMIUM: f64 = 25.0;
/// Biodiesel in Brazilian road diesel, % by volume.
pub const BIODIESEL_IN_DIESEL: f64 = 15.0;
/// Ethanol in E85 as usually sold, % by volume.
pub const ETHANOL_IN_E85: f64 = 75.0;

pub const MIN_DISPLACEMENT: f64 = 0.6;
pub const MAX_DISPLACEMENT: f64 = 8.0;
pub const MIN_EFFICIENCY: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FuelProps {
    /// Stoichiometric air/fuel ratio by mass.
    pub afr: f64,
    /// Density in g/L.
    pub density: f64,
    /// Lower heating value, MJ/kg.
    pub lhv: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FuelMethod {
    Pid,
    Maf,
    Map,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FuelReading {
    pub lph: f64,
    pub method: Option<FuelMethod>,
    /// Uncalibrated estimate before `maf_factor` / `volumetric_eff` correction.
    pub base_lph: Option<f64>,
}

const GASOLINE_A: FuelProps = FuelProps {
    afr: 14.7,
    density: 745.0,
    lhv: 43.4,
};
const ETHANOL_ANHYDROUS: FuelProps = FuelProps {
    afr: 9.0,
    density: 789.0,
    lhv: 26.8,
};
const ETHANOL_HYDRATED: FuelProps = FuelProps {
    afr: 9.0 * 0.93,
    density: 809.0,
    lhv: 26.8 * 0.93,
};
const DIESEL_A: FuelProps = FuelProps {
    afr: 14.5,
    density: 832.0,
    lhv: 42.8,
};
const BIODIESEL: FuelProps = FuelProps {
    afr: 12.5,
    density: 880.0,
    lhv: 37.3,
};
const HVO: FuelProps = FuelProps {
    afr: 15.0,
    density: 780.0,
    lhv: 44.0,
};
const LPG: FuelProps = FuelProps {
    afr: 15.6,
    density: 530.0,
    lhv: 46.0,
};

/// Mixes `pct`% (by volume) of `b` into `a`, weighting AFR and LHV by mass.
pub fn blend(a: FuelProps, b: FuelProps, pct: f64) -> FuelProps {
    if !pct.is_finite() {
        return a;
    }
    let vb = (pct / 100.0).clamp(0.0, 1.0);
    let ma = a.density * (1.0 - vb);
    let mb = b.density * vb;
    if !(ma + mb).is_finite() || ma + mb <= 0.0 {
        return a;
    }
    FuelProps {
        afr: (a.afr * ma + b.afr * mb) / (ma + mb),
        density: ma + mb,
        lhv: (a.lhv * ma + b.lhv * mb) / (ma + mb),
    }
}

fn gasoline_blend(ethanol_pct: f64) -> FuelProps {
    blend(GASOLINE_A, ETHANOL_ANHYDROUS, ethanol_pct)
}

fn diesel_blend(biodiesel_pct: f64) -> FuelProps {
    blend(DIESEL_A, BIODIESEL, biodiesel_pct)
}

/// Resolves a fuel id (or blend alias) to its `(FuelProps, is_diesel)` pair.
fn lookup_fuel(fuel: &str) -> Option<(FuelProps, bool)> {
    match fuel {
        // Brazil
        "gasoline" | "gasoline_e27" | "e32" => Some((gasoline_blend(ETHANOL_IN_GASOLINE), false)),
        "gasoline_premium" | "e25" => Some((gasoline_blend(ETHANOL_IN_PREMIUM), false)),
        "ethanol" => Some((ETHANOL_HYDRATED, false)),
        "diesel" | "b15" => Some((diesel_blend(BIODIESEL_IN_DIESEL), true)),
        "gasoline_pure" | "us_e0" | "e0" => Some((GASOLINE_A, false)),
        // US
        "us_regular" | "e10_regular" | "us_midgrade" | "e10_mid" | "us_premium" | "e10_premium"
        | "eu_e10" | "e10" => Some((gasoline_blend(10.0), false)),
        "us_e15" | "e15" => Some((gasoline_blend(15.0), false)),
        "us_e85" | "eu_e85" | "e85" => Some((gasoline_blend(ETHANOL_IN_E85), false)),
        "us_diesel" | "diesel_b5" => Some((diesel_blend(5.0), true)),
        "us_b20" | "diesel_b20" => Some((diesel_blend(20.0), true)),
        // EU
        "eu_e5" | "e5" => Some((gasoline_blend(5.0), false)),
        "eu_diesel" | "diesel_b7" => Some((diesel_blend(7.0), true)),
        "eu_hvo" | "hvo100" => Some((HVO, true)),
        "eu_lpg" | "lpg" => Some((LPG, false)),
        _ => None,
    }
}

pub fn is_diesel_fuel(fuel: &str) -> bool {
    lookup_fuel(fuel).is_some_and(|(_, is_diesel)| is_diesel)
}

pub fn is_valid_fuel(fuel: &str) -> bool {
    fuel == "auto" || lookup_fuel(fuel).is_some()
}

pub fn is_valid_region(region: &str) -> bool {
    matches!(region, "br" | "us" | "eu")
}

/// Fuel properties for a flex vehicle in `"auto"` mode, given optional PID 52
/// ethanol percentage and region (`"br"`, `"us"`, `"eu"`).
pub fn flex_props(ethanol_percent: Option<f64>, region: &str) -> FuelProps {
    let Some(pct) = ethanol_percent else {
        let default_id = match region {
            "us" => "us_regular",
            "eu" => "eu_e10",
            _ => "gasoline",
        };
        return lookup_fuel(default_id).expect("default regional fuel").0;
    };
    if region != "br" || pct <= ETHANOL_IN_GASOLINE {
        return gasoline_blend(pct);
    }
    let frac = ((pct - ETHANOL_IN_GASOLINE) * 100.0) / (95.0 - ETHANOL_IN_GASOLINE);
    blend(gasoline_blend(ETHANOL_IN_GASOLINE), ETHANOL_HYDRATED, frac)
}

/// Fuel properties for a configured fuel id (or `"auto"`).
pub fn fuel_props(fuel: &str, ethanol_percent: Option<f64>, region: &str) -> Option<FuelProps> {
    if fuel == "auto" {
        Some(flex_props(ethanol_percent, region))
    } else {
        lookup_fuel(fuel).map(|(props, _)| props)
    }
}

pub fn valid_displacement(value: Option<f64>) -> Option<f64> {
    value.filter(|&v| v.is_finite() && (MIN_DISPLACEMENT..=MAX_DISPLACEMENT).contains(&v))
}

pub fn valid_efficiency(value: Option<f64>, turbo: Option<bool>) -> Option<f64> {
    let max = if turbo == Some(true) { 1.8 } else { 1.2 };
    value.filter(|&v| v.is_finite() && v >= MIN_EFFICIENCY && v <= max)
}

fn valid_flow(value: Option<f64>) -> Option<f64> {
    value.filter(|&v| v.is_finite() && v >= 0.0)
}

/// Dynamic signals are fresh for 3 s; the fuel mixture is sampled less often.
pub fn value_max_age(key: &str) -> f64 {
    if key == "ethanol_percent" { 12.0 } else { 3.0 }
}

/// Actual ECU flow (`fuel_rate`) first, then MAF/MAP air-based estimates for
/// non-diesel fuels. Matches `fuelReading` in `src/fuel-calculation.ts`.
pub fn fuel_reading(
    get: impl Fn(&str) -> Option<f64>,
    snapshot: Option<&FuelSnapshot>,
) -> Option<FuelReading> {
    if let Some(rate) = valid_flow(get("fuel_rate")).filter(|&r| r <= MAX_PLAUSIBLE_LPH) {
        return Some(FuelReading {
            lph: rate,
            method: Some(FuelMethod::Pid),
            base_lph: None,
        });
    }
    let rpm = get("rpm");
    if rpm == Some(0.0) {
        return Some(FuelReading {
            lph: 0.0,
            method: None,
            base_lph: None,
        });
    }
    let s = snapshot?;
    if !is_valid_fuel(&s.fuel)
        || !is_valid_region(&s.fuel_region)
        || !s.maf_factor.is_finite()
        || s.maf_factor <= 0.0
        || is_diesel_fuel(&s.fuel)
    {
        return None;
    }

    let maf = valid_flow(get("maf")).filter(|&m| m > 0.0);
    let method = if maf.is_some() {
        FuelMethod::Maf
    } else {
        FuelMethod::Map
    };
    if method == FuelMethod::Map && s.allow_map == Some(false) {
        return None;
    }

    let (air, correction) = match method {
        FuelMethod::Maf => (maf?, s.maf_factor),
        FuelMethod::Map => {
            let disp = valid_displacement(s.displacement_l)?;
            let ve = valid_efficiency(s.volumetric_eff, s.turbo)?;
            let r = valid_flow(rpm).filter(|&r| r > 0.0)?;
            let map = valid_flow(get("intake_map")).filter(|&m| m > 0.0)?;
            let iat = get("intake_temp").filter(|&t| t.is_finite() && t > -273.15)?;
            let density = (map * 1000.0) / (287.05 * (iat + 273.15));
            let engine_vol = (r / 120.0) * (disp / 1000.0);
            (density * engine_vol * 1000.0, ve)
        }
        FuelMethod::Pid => unreachable!(),
    };

    if let (Some(load), Some(r)) = (valid_flow(get("engine_load")), valid_flow(rpm))
        && load < DFCO_LOAD
        && r > DFCO_RPM
    {
        return Some(FuelReading {
            lph: 0.0,
            method: Some(method),
            base_lph: Some(0.0),
        });
    }

    let ethanol = valid_flow(get("ethanol_percent")).filter(|&e| e <= 100.0);
    let props = fuel_props(&s.fuel, ethanol, &s.fuel_region)?;
    let base_lph = ((air / props.afr) * 3600.0) / props.density;
    let lph = base_lph * correction;
    if lph.is_finite() && (0.0..=MAX_PLAUSIBLE_LPH).contains(&lph) {
        Some(FuelReading {
            lph,
            method: Some(method),
            base_lph: Some(base_lph),
        })
    } else {
        None
    }
}

/// Instant economy in km/L. Returns `None` at a standstill (`speed <= 3`),
/// during fuel cut / EV coasting (`lph <= 0.05`), or above `100` km/L.
pub fn instant_economy(lph: Option<f64>, speed: Option<f64>) -> Option<f64> {
    let lph = valid_flow(lph).filter(|&v| v > 0.05)?;
    let speed = valid_flow(speed).filter(|&v| v > 3.0)?;
    let kmpl = speed / lph;
    (kmpl <= 100.0).then_some(kmpl)
}

/// Fastest real speed change, in m/s² (~1.5 g; matches `src/speedcheck.ts`).
const MAX_ACCEL_MS2: f64 = 15.0;
const ALWAYS_OK_KMH: f64 = 10.0;

pub fn implausible_speed_jump(prev: f64, v: f64, dt_s: f64) -> bool {
    let dv = (v - prev).abs();
    dv > ALWAYS_OK_KMH && dt_s > 0.0 && (dv / 3.6) / dt_s > MAX_ACCEL_MS2
}

/// Drops isolated garbage speed spikes while passing cached values through unchanged.
#[derive(Default)]
pub struct SpeedFilter {
    last: Option<(f64, f64)>,
    rejected: bool,
    seen: Option<(f64, f64, Option<f64>)>,
}

impl SpeedFilter {
    pub fn push(&mut self, t: f64, v: Option<f64>, read_at: Option<f64>) -> Option<f64> {
        let v = v.filter(|x| x.is_finite())?;
        if let (Some(ra), Some((sr, sv, sres))) = (read_at, self.seen)
            && ra == sr
            && sv == v
        {
            return sres;
        }
        let result = self.judge(t, v);
        self.seen = read_at.map(|ra| (ra, v, result));
        result
    }

    fn judge(&mut self, t: f64, v: f64) -> Option<f64> {
        if let Some((lt, lv)) = self.last
            && t > lt
            && !self.rejected
            && implausible_speed_jump(lv, v, t - lt)
        {
            self.rejected = true;
            return None;
        }
        self.rejected = false;
        self.last = Some((t, v));
        Some(v)
    }

    pub fn reset(&mut self) {
        self.last = None;
        self.rejected = false;
        self.seen = None;
    }
}

pub struct SessionFuelSample {
    pub lph: Option<f64>,
    pub economy: Option<f64>,
    pub fuel_touched: bool,
    pub speed_touched: bool,
}

fn is_fuel_input_key(key: &str) -> bool {
    matches!(
        key,
        "fuel_rate"
            | "maf"
            | "intake_map"
            | "intake_temp"
            | "rpm"
            | "ethanol_percent"
            | "engine_load"
    )
}

/// Incremental tracker matching `recordingValues()` + `SpeedFilter` across sparse frames.
pub struct SessionFuelTracker<'a> {
    seen: HashMap<&'a str, (f64, f64)>,
    previous: f64,
    precise: bool,
    speed_filter: SpeedFilter,
    speed_read_t: Option<f64>,
    snapshot: Option<&'a FuelSnapshot>,
}

impl<'a> SessionFuelTracker<'a> {
    pub fn new(snapshot: Option<&'a FuelSnapshot>) -> Self {
        Self {
            seen: HashMap::new(),
            previous: f64::NEG_INFINITY,
            precise: false,
            speed_filter: SpeedFilter::default(),
            speed_read_t: None,
            snapshot,
        }
    }

    pub fn push(&mut self, frame: &'a crate::session::Frame) -> SessionFuelSample {
        let t = frame.t_ms as f64 / 1000.0;
        if t < self.previous || t - self.previous > 10.0 {
            self.seen.clear();
            self.speed_filter.reset();
            self.speed_read_t = None;
        }
        self.previous = t;

        let entering_precise = frame.precise && !self.precise;
        self.precise = frame.precise;
        if entering_precise {
            self.seen.retain(|&k, _| k == "speed");
        }
        let mut fuel_touched = entering_precise;
        let mut speed_touched = false;

        for key in &frame.missing {
            let k = key.as_str();
            self.seen.remove(k);
            if k == "speed" {
                self.speed_read_t = None;
                speed_touched = true;
            }
            if is_fuel_input_key(k) {
                fuel_touched = true;
            }
        }
        for (i, (key, &value)) in (&frame.values).into_iter().enumerate() {
            if key == "speed" {
                speed_touched = true;
            }
            if is_fuel_input_key(key) {
                fuel_touched = true;
            }
            if value.is_finite() {
                let at = frame.sample_time_s(i, key);
                self.seen.insert(key, (at, value));
                if key == "speed" {
                    self.speed_read_t = Some(at);
                }
            } else {
                self.seen.remove(key);
                if key == "speed" {
                    self.speed_read_t = None;
                }
            }
        }
        self.seen.retain(|key, (sample_t, _)| {
            let keep = t - *sample_t <= value_max_age(key);
            if !keep {
                speed_touched |= *key == "speed";
                fuel_touched |= is_fuel_input_key(key);
            }
            keep
        });
        if !self.seen.contains_key("speed") {
            self.speed_read_t = None;
        }

        let reading = fuel_reading(|k| self.seen.get(k).map(|(_, v)| *v), self.snapshot);
        let lph = reading.map(|r| r.lph);
        let speed = self.speed_filter.push(
            t,
            self.seen.get("speed").map(|(_, v)| *v),
            self.speed_read_t,
        );
        let economy = instant_economy(lph, speed);
        SessionFuelSample {
            lph,
            economy,
            fuel_touched,
            speed_touched: speed_touched || fuel_touched,
        }
    }
}

/// Computes `(calc_fuel_flow_lph, calc_economy_kmpl)` for each frame in
/// `session.frames`, preserving sparse-frame freshness, speed-spike filtering,
/// and explicit `missing` semantics.
pub fn session_derived_series(session: &Session) -> Vec<(Option<f64>, Option<f64>)> {
    let mut tracker = SessionFuelTracker::new(session.fuel_snapshot.as_ref());
    let mut out = Vec::with_capacity(session.frames.len());
    for frame in &session.frames {
        let s = tracker.push(frame);
        out.push((s.lph, s.economy));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Frame;

    fn snap(fuel: &str, region: &str) -> FuelSnapshot {
        FuelSnapshot {
            fuel: fuel.into(),
            fuel_region: region.into(),
            displacement_l: Some(1.6),
            volumetric_eff: Some(0.85),
            turbo: None,
            allow_map: Some(true),
            maf_factor: 1.0,
            maf_calibrated: false,
            map_calibrated: false,
        }
    }

    fn session_with(snapshot: Option<FuelSnapshot>, frames: Vec<Frame>) -> Session {
        Session {
            fuel_snapshot: snapshot,
            frames,
            ..Default::default()
        }
    }

    #[test]
    fn maf_calculation_matches_brazilian_e32_e25_and_ethanol() {
        let maf = 12.0; // g/s
        let speed = 72.0; // km/h

        let expected = |fuel_id: &str| {
            let props = lookup_fuel(fuel_id).unwrap().0;
            let lph = ((maf / props.afr) * 3600.0) / props.density;
            (lph, speed / lph)
        };

        for (fuel, alias) in [
            ("gasoline", "e32"),
            ("gasoline_premium", "e25"),
            ("ethanol", "ethanol"),
        ] {
            let s1 = session_with(
                Some(snap(fuel, "br")),
                vec![Frame {
                    t_ms: 0,
                    values: [("rpm", 2200.0), ("maf", maf), ("speed", speed)].into(),
                    ..Default::default()
                }],
            );
            let s2 = session_with(
                Some(snap(alias, "br")),
                vec![Frame {
                    t_ms: 0,
                    values: [("rpm", 2200.0), ("maf", maf), ("speed", speed)].into(),
                    ..Default::default()
                }],
            );
            let res1 = session_derived_series(&s1);
            let res2 = session_derived_series(&s2);
            let (exp_lph, exp_kmpl) = expected(fuel);
            assert!((res1[0].0.unwrap() - exp_lph).abs() < 1e-12);
            assert!((res1[0].1.unwrap() - exp_kmpl).abs() < 1e-12);
            assert!((res2[0].0.unwrap() - exp_lph).abs() < 1e-12);
            assert!((res2[0].1.unwrap() - exp_kmpl).abs() < 1e-12);
        }

        // Ethanol consumes higher L/h than E25, and E32 higher than E25 for same air mass.
        let lph_e25 = expected("e25").0;
        let lph_e32 = expected("e32").0;
        let lph_eth = expected("ethanol").0;
        assert!(lph_eth > lph_e32 && lph_e32 > lph_e25);
    }

    #[test]
    fn map_calculation_uses_displacement_and_volumetric_efficiency() {
        let mut s_cfg = snap("us_regular", "us");
        s_cfg.displacement_l = Some(2.0);
        s_cfg.volumetric_eff = Some(0.9);
        s_cfg.maf_factor = 1.0;

        let s = session_with(
            Some(s_cfg),
            vec![Frame {
                t_ms: 0,
                values: [
                    ("rpm", 2400.0),
                    ("intake_map", 50.0),
                    ("intake_temp", 25.0),
                    ("speed", 80.0),
                ]
                .into(),
                ..Default::default()
            }],
        );
        let out = session_derived_series(&s);
        let density = (50.0 * 1000.0) / (287.05 * (25.0 + 273.15));
        let engine_vol = (2400.0 / 120.0) * (2.0 / 1000.0);
        let air = density * engine_vol * 1000.0;
        let props = lookup_fuel("e10_regular").unwrap().0;
        let exp_lph = (((air / props.afr) * 3600.0) / props.density) * 0.9;
        let exp_kmpl = 80.0 / exp_lph;
        assert!((out[0].0.unwrap() - exp_lph).abs() < 1e-12);
        assert!((out[0].1.unwrap() - exp_kmpl).abs() < 1e-12);
    }

    #[test]
    fn dfco_cuts_fuel_to_zero_and_hides_economy() {
        let s = session_with(
            Some(snap("gasoline", "br")),
            vec![Frame {
                t_ms: 0,
                values: [
                    ("rpm", 2600.0),
                    ("maf", 8.0),
                    ("engine_load", DFCO_LOAD - 0.5),
                    ("speed", 90.0),
                ]
                .into(),
                ..Default::default()
            }],
        );
        let out = session_derived_series(&s);
        assert_eq!(out, vec![(Some(0.0), None)]);
    }

    #[test]
    fn hybrid_or_coasting_rpm_zero_gives_zero_flow_even_without_fuel_snapshot() {
        let s = session_with(
            None,
            vec![
                // Hybrid EV glide: rpm == 0, speed > 0 -> 0 L/h, economy None
                Frame {
                    t_ms: 0,
                    values: [("rpm", 0.0), ("speed", 45.0)].into(),
                    ..Default::default()
                },
                // Engine running without fuel_snapshot and without fuel_rate PID -> (None, None)
                Frame {
                    t_ms: 500,
                    values: [("rpm", 1800.0), ("maf", 10.0), ("speed", 45.0)].into(),
                    ..Default::default()
                },
                // Direct ECU fuel_rate works even without fuel_snapshot
                Frame {
                    t_ms: 1000,
                    values: [("rpm", 1800.0), ("fuel_rate", 6.0), ("speed", 60.0)].into(),
                    ..Default::default()
                },
            ],
        );
        let out = session_derived_series(&s);
        assert_eq!(out[0], (Some(0.0), None));
        assert_eq!(out[1], (None, None));
        assert_eq!(out[2], (Some(6.0), Some(10.0)));
    }

    #[test]
    fn all_regional_fuel_ids_and_aliases_are_supported() {
        for fuel in [
            "e32",
            "e25",
            "ethanol",
            "b15",
            "e10_regular",
            "e10_mid",
            "e10_premium",
            "e15",
            "e85",
            "e0",
            "diesel_b5",
            "diesel_b20",
            "e10",
            "e5",
            "diesel_b7",
            "hvo100",
            "lpg",
            "gasoline",
            "gasoline_premium",
            "diesel",
            "gasoline_pure",
            "us_regular",
            "us_midgrade",
            "us_premium",
            "us_e15",
            "us_e85",
            "us_e0",
            "us_diesel",
            "us_b20",
            "eu_e10",
            "eu_e5",
            "eu_e85",
            "eu_diesel",
            "eu_hvo",
            "eu_lpg",
        ] {
            let props = fuel_props(fuel, None, "br");
            assert!(props.is_some(), "missing fuel {fuel}");
        }
    }

    #[test]
    fn expiration_is_a_fuel_gap() {
        let mut tracker = SessionFuelTracker::new(None);
        let frame = Frame {
            values: [("fuel_rate", 12.)].into(),
            ..Default::default()
        };
        tracker.push(&frame);
        let gap = tracker.push(&Frame {
            t_ms: 5000,
            ..Default::default()
        });
        assert!(gap.fuel_touched);
        assert!(gap.lph.is_none());
    }
    #[test]
    fn precise_frames_and_expired_replies_cannot_supply_fuel() {
        let mut tracker = SessionFuelTracker::new(None);
        let first = Frame {
            values: [("fuel_rate", 12.)].into(),
            ..Frame::default()
        };
        let precise = Frame {
            t_ms: 1000,
            precise: true,
            values: [("speed", 50.)].into(),
            ..Frame::default()
        };
        let stale = Frame {
            t_ms: 5000,
            values: [("fuel_rate", 12.)].into(),
            sample_ages_ms: [3100].into(),
            ..Frame::default()
        };
        assert_eq!(tracker.push(&first).lph, Some(12.));
        assert_eq!(tracker.push(&precise).lph, None);
        assert_eq!(tracker.push(&stale).lph, None);
    }

    #[test]
    fn sparse_frames_respect_freshness_and_missing_keys() {
        let s = session_with(
            Some(snap("auto", "br")),
            vec![
                Frame {
                    t_ms: 0,
                    values: [("ethanol_percent", 95.0), ("rpm", 2000.0)].into(),
                    ..Default::default()
                },
                // 5s later: ethanol_percent is still fresh (12s max age), rpm refreshed.
                Frame {
                    t_ms: 5_000,
                    values: [("rpm", 2000.0), ("maf", 10.0), ("speed", 50.0)].into(),
                    ..Default::default()
                },
                // 6s later: maf explicitly missing -> cannot compute flow.
                Frame {
                    t_ms: 6_000,
                    values: [("rpm", 2000.0), ("speed", 50.0)].into(),
                    missing: ["maf".into()].into(),
                    ..Default::default()
                },
            ],
        );
        let out = session_derived_series(&s);
        assert_eq!(out[0], (None, None));
        let hyd = ETHANOL_HYDRATED;
        let exp_lph = ((10.0 / hyd.afr) * 3600.0) / hyd.density;
        assert!((out[1].0.unwrap() - exp_lph).abs() < 1e-12);
        assert!((out[1].1.unwrap() - (50.0 / exp_lph)).abs() < 1e-12);
        assert_eq!(out[2], (None, None));
    }

    #[test]
    fn negative_sample_timestamps_remain_distinct_in_speed_cache() {
        let mut tracker = SessionFuelTracker::new(None);
        // Frame 1: t = 0.05s, speed age 200ms -> sample_time_s = -0.15s (distinct from 0.0).
        let f1 = Frame {
            t_ms: 50,
            values: [("speed", 10.0)].into(),
            sample_ages_ms: Box::new([200]),
            ..Default::default()
        };
        let _ = tracker.push(&f1);
        assert_eq!(tracker.speed_read_t, Some(-0.15));

        // Frame 2: t = 0.10s, speed age 150ms -> sample_time_s = -0.05s (must not collide with -0.15s).
        let f2 = Frame {
            t_ms: 100,
            values: [("speed", 10.0)].into(),
            sample_ages_ms: Box::new([150]),
            ..Default::default()
        };
        let _ = tracker.push(&f2);
        assert_eq!(tracker.speed_read_t, Some(-0.05));
    }
}
