//! How often each live parameter is read (the owner's rule, 09/12/2026).
//!
//! Parameters with inertia, which change slowly (temperatures, levels,
//! service life, counters), may be read less often. Critical parameters and
//! the ones that change quickly (rpm, speed, load, throttle, ignition
//! timing, boost, mixture, O2 sensors) are read in every polling cycle and
//! are never slowed down to gain speed. A parameter without a band is read
//! in every cycle: when in doubt, fast.

use std::time::Duration;

use crate::maker;

/// Reading band of a live parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadRate {
    /// Every polling cycle. Never slowed down.
    Fast,
    /// Twice a second: changes within seconds.
    Medium,
    /// Once a second: has inertia, takes minutes to change.
    Slow,
    /// Every few seconds or more: changes over hours or kilometres.
    VerySlow(Duration),
}

/// Pause of [`ReadRate::Medium`].
pub const MEDIUM: Duration = Duration::from_millis(500);
/// Pause of [`ReadRate::Slow`].
pub const SLOW: Duration = Duration::from_secs(1);
/// Usual pause of [`ReadRate::VerySlow`].
pub const VERY_SLOW: Duration = Duration::from_secs(30);
/// Ethanol content: changes over a few kilometres after refuelling.
pub const ETHANOL: Duration = Duration::from_secs(5);

impl ReadRate {
    /// Shortest time between two reads; `None` = every cycle.
    pub fn interval(self) -> Option<Duration> {
        match self {
            ReadRate::Fast => None,
            ReadRate::Medium => Some(MEDIUM),
            ReadRate::Slow => Some(SLOW),
            ReadRate::VerySlow(every) => Some(every),
        }
    }

    /// Band named in a data file (`fast`, `medium`, `slow`, `very_slow`),
    /// with an optional pause in seconds for `very_slow`.
    pub fn from_name(name: &str, seconds: Option<u16>) -> Option<Self> {
        Some(match name {
            "fast" => ReadRate::Fast,
            "medium" => ReadRate::Medium,
            "slow" => ReadRate::Slow,
            "very_slow" => {
                ReadRate::VerySlow(seconds.map_or(VERY_SLOW, |s| Duration::from_secs(u64::from(s))))
            }
            _ => return None,
        })
    }
}

/// Band of a standard (mode 01) parameter, a manufacturer parameter or the
/// adapter's battery voltage. Unknown keys are read in every cycle.
pub fn of(key: &str) -> ReadRate {
    if let Some(rate) = standard(key) {
        return rate;
    }
    if key.starts_with(maker::KEY_PREFIX) {
        return maker::read_rate(key).unwrap_or(ReadRate::Fast);
    }
    ReadRate::Fast
}

/// Standard parameters that may be read less often. Everything else
/// (rpm, speed, load, throttle and pedal, timing, MAF, MAP, boost, fuel
/// trims, lambda and O2 sensors, fuel pressure and rate, torque) is fast.
fn standard(key: &str) -> Option<ReadRate> {
    Some(match key {
        // Changes within seconds and follows how the engine is running.
        "evap_purge"
        | "closed_loop_b1"
        | "module_voltage"
        | "evap_vapor_pressure"
        | "evap_vapor_pressure_abs"
        | "evap_vapor_pressure_extended" => ReadRate::Medium,
        k if k.starts_with("egt_") => ReadRate::Medium,
        // Inertia: temperatures, levels, air pressure, engine run time.
        "coolant_temp" | "coolant_temp_1" | "coolant_temp_2" | "intake_temp" | "ambient_temp"
        | "oil_temp" | "fuel_level" | "baro_pressure" | "run_time" | "def_temperature" => {
            ReadRate::Slow
        }
        k if k.starts_with("intake_temp_")
            || k.starts_with("catalyst_temp_")
            || k.starts_with("dpf_temp_") =>
        {
            ReadRate::Slow
        }
        "ethanol_percent" => ReadRate::VerySlow(ETHANOL),
        // Counters and values that change over hours or kilometres
        // (the torque reference is a fixed number of the engine).
        "odometer"
        | "distance_mil"
        | "distance_since_clear"
        | "warmups_since_clear"
        | "time_with_mil"
        | "time_since_clear"
        | "hybrid_battery_life"
        | "torque_reference"
        | "def_level"
        | "def_concentration" => ReadRate::VerySlow(VERY_SLOW),
        _ => return None,
    })
}

/// Automatic band of a manufacturer parameter whose data file names none
/// (the OBDb catalogue). Only clear cases are slowed down: a temperature,
/// or a service life, odometer, state of health or distance.
pub fn guess_maker(key: &str, unit: &str) -> ReadRate {
    let key = key.to_ascii_lowercase();
    let words: Vec<&str> = key.split('_').collect();
    let has = |w: &str| words.contains(&w);
    if matches!(unit, "km" | "mi") || has("odo") || has("life") || has("soh") || has("mileage") {
        ReadRate::VerySlow(VERY_SLOW)
    } else if matches!(unit, "°C" | "°F") && (key.contains("exh") || key.contains("egt")) {
        // Exhaust gas temperatures change within seconds (like `egt_*`).
        ReadRate::Medium
    } else if matches!(unit, "°C" | "°F") {
        ReadRate::Slow
    } else {
        ReadRate::Fast
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The owner's critical parameters: never slowed down.
    const CRITICAL: &[&str] = &[
        "rpm",
        "speed",
        "engine_load",
        "absolute_load",
        "throttle",
        "relative_throttle",
        "commanded_throttle",
        "accel_pedal_d",
        "relative_pedal",
        "timing_advance",
        "maf",
        "intake_map",
        "intake_map_a",
        "boost_pressure_a",
        "boost_pressure_cmd_a",
        "wastegate_a",
        "turbo_rpm_a",
        "stft_b1",
        "ltft_b1",
        "sec_stft_b1",
        "commanded_lambda",
        "o2_b1s1",
        "o2_b1s2",
        "wb_lambda_s1",
        "lambda_b1s1",
        "fuel_pressure",
        "fuel_rail_pressure",
        "fuel_rate",
        "injection_timing",
        "torque_actual",
        "torque_demand",
        "mfr_onix_boost",
        "mfr_onix_intake_pressure_desired",
        "mfr_onix_gear",
        "mfr_onix_fuel_flow",
        "mfr_onix_injection_time",
    ];

    #[test]
    fn critical_parameters_are_read_every_cycle() {
        for key in CRITICAL {
            assert_eq!(of(key), ReadRate::Fast, "{key}");
            assert_eq!(of(key).interval(), None, "{key}");
        }
    }

    #[test]
    fn every_standard_critical_key_exists() {
        // A renamed key would silently leave this test without its purpose.
        for key in CRITICAL.iter().filter(|k| !k.starts_with("mfr_")) {
            assert!(crate::pid::find_by_key(key).is_some(), "{key}");
        }
    }

    #[test]
    fn unknown_keys_are_fast() {
        assert_eq!(of("something_new"), ReadRate::Fast);
        assert_eq!(of("mfr_not_in_catalog"), ReadRate::Fast);
    }

    #[test]
    fn standard_bands() {
        assert_eq!(of("evap_purge"), ReadRate::Medium);
        assert_eq!(of("egt_b1s1"), ReadRate::Medium);
        assert_eq!(of("coolant_temp"), ReadRate::Slow);
        assert_eq!(of("catalyst_temp_b1s1"), ReadRate::Slow);
        assert_eq!(of("intake_temp_b2s3"), ReadRate::Slow);
        assert_eq!(of("ethanol_percent").interval(), Some(ETHANOL));
        assert_eq!(of("odometer").interval(), Some(VERY_SLOW));
        assert_eq!(of("torque_reference").interval(), Some(VERY_SLOW));
    }

    #[test]
    fn every_banded_standard_key_exists() {
        for key in [
            "evap_purge",
            "closed_loop_b1",
            "module_voltage",
            "evap_vapor_pressure",
            "coolant_temp",
            "intake_temp",
            "ambient_temp",
            "oil_temp",
            "fuel_level",
            "baro_pressure",
            "run_time",
            "def_temperature",
            "ethanol_percent",
            "odometer",
            "distance_mil",
            "distance_since_clear",
            "warmups_since_clear",
            "time_with_mil",
            "time_since_clear",
            "hybrid_battery_life",
            "torque_reference",
            "def_level",
            "def_concentration",
        ] {
            assert!(crate::pid::find_by_key(key).is_some(), "{key}");
        }
    }

    #[test]
    fn onix_bands_come_from_the_data_file() {
        assert_eq!(of("mfr_onix_oil_temp"), ReadRate::Slow);
        // Gearbox temperatures every 5 s (owner, 2026-12-09).
        for key in ["mfr_onix_trans_temp", "mfr_onix_trans_temp_2"] {
            assert_eq!(of(key).interval(), Some(Duration::from_secs(5)), "{key}");
        }
        assert_eq!(of("mfr_onix_fan"), ReadRate::Medium);
        // Accumulated counters: once a second (owner, 2026-12-09).
        assert_eq!(of("mfr_onix_misfire_cyl1"), ReadRate::Slow);
        assert_eq!(of("mfr_onix_ethanol").interval(), Some(ETHANOL));
        assert_eq!(of("mfr_onix_oil_life").interval(), Some(VERY_SLOW));
    }

    #[test]
    fn automatic_maker_bands() {
        assert_eq!(guess_maker("mfr_corolla_eot", "°C"), ReadRate::Slow);
        assert_eq!(
            guess_maker("mfr_ranger_exh_gas_t_1", "°C"),
            ReadRate::Medium
        );
        assert_eq!(
            guess_maker("mfr_hrv_odo", "km"),
            ReadRate::VerySlow(VERY_SLOW)
        );
        assert_eq!(
            guess_maker("mfr_x_oil_life", "%"),
            ReadRate::VerySlow(VERY_SLOW)
        );
        assert_eq!(
            guess_maker("mfr_x_hv_soh", "%"),
            ReadRate::VerySlow(VERY_SLOW)
        );
        // When in doubt, fast: speed, voltages, pressures, state of charge.
        assert_eq!(guess_maker("mfr_x_speed", "km/h"), ReadRate::Fast);
        assert_eq!(guess_maker("mfr_x_hv_soc", "%"), ReadRate::Fast);
        assert_eq!(guess_maker("mfr_x_boost", "kPa"), ReadRate::Fast);
        // "odometer" inside another word does not count.
        assert_eq!(guess_maker("mfr_x_modo", ""), ReadRate::Fast);
    }

    #[test]
    fn names_from_data_files() {
        assert_eq!(ReadRate::from_name("fast", None), Some(ReadRate::Fast));
        assert_eq!(
            ReadRate::from_name("very_slow", Some(5)),
            Some(ReadRate::VerySlow(Duration::from_secs(5)))
        );
        assert_eq!(
            ReadRate::from_name("very_slow", None),
            Some(ReadRate::VerySlow(VERY_SLOW))
        );
        assert_eq!(ReadRate::from_name("quick", None), None);
    }
}
