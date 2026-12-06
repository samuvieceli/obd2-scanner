//! Catalog of mode 01 PIDs (live data) with SAE J1979 formulas.
//!
//! Names and explanations are not here: the UI translates them from the `key`
//! (see `src/locales/`). Formulas follow SAE J1979 / ISO 15031-5 and were
//! cross-checked with the open-source project provrb/obdium (GPL-3.0).

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::{ObdError, Result};

/// Grouping used by the UI.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PidCategory {
    Engine,
    Fuel,
    Air,
    Temperature,
    Emissions,
    Electrical,
    Vehicle,
}

/// Definition of one live parameter.
#[derive(Debug, Clone)]
pub struct PidDef {
    pub pid: u8,
    /// Stable identifier, also used as translation key and CSV column.
    pub key: &'static str,
    pub unit: &'static str,
    /// Typical range, used to scale gauges and charts.
    pub min: f64,
    pub max: f64,
    /// Total data bytes of the PID answer (several keys can share one PID,
    /// e.g. a wideband O2 sensor reports lambda and current).
    pub bytes: usize,
    /// Where this value starts inside the answer.
    pub offset: usize,
    /// Bytes used by the formula, starting at `offset`.
    pub len: usize,
    /// Field availability bits in the first data byte, or zero for ordinary PIDs.
    pub(crate) support_mask: u8,
    pub category: PidCategory,
    pub formula: fn(&[u8]) -> f64,
}

/// Serializable description of a PID for the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PidMeta {
    pub pid: u8,
    pub key: String,
    pub unit: String,
    pub min: f64,
    pub max: f64,
    pub category: PidCategory,
}

/// A decoded reading.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct PidValue {
    pub pid: u8,
    pub value: f64,
}

impl PidDef {
    pub(crate) fn supports_data(&self, data: &[u8]) -> bool {
        self.support_mask == 0
            || data
                .first()
                .is_some_and(|flags| flags & self.support_mask != 0)
    }

    pub fn decode_value(&self, data: &[u8]) -> Result<PidValue> {
        let end = self.offset + self.len;
        let need = if self.support_mask == 0 {
            end
        } else {
            self.bytes
        };
        if data.len() < need {
            return Err(ObdError::Parse(format!(
                "PID {:02X}: expected {} bytes, got {}",
                self.pid,
                need,
                data.len()
            )));
        }
        if !self.supports_data(data) {
            return Err(ObdError::NoData);
        }
        let value = (self.formula)(&data[self.offset..end]);
        Ok(PidValue {
            pid: self.pid,
            value: (value * 1000.0).round() / 1000.0,
        })
    }

    pub fn meta(&self) -> PidMeta {
        PidMeta {
            pid: self.pid,
            key: self.key.into(),
            unit: self.unit.into(),
            min: self.min,
            max: self.max,
            category: self.category,
        }
    }
}

fn a(d: &[u8]) -> f64 {
    d[0] as f64
}
fn ab(d: &[u8]) -> f64 {
    d[0] as f64 * 256.0 + d[1] as f64
}
fn percent(d: &[u8]) -> f64 {
    a(d) * 100.0 / 255.0
}
fn temp(d: &[u8]) -> f64 {
    a(d) - 40.0
}
fn trim(d: &[u8]) -> f64 {
    a(d) * 100.0 / 128.0 - 100.0
}
fn o2_voltage(d: &[u8]) -> f64 {
    a(d) / 200.0
}

use PidCategory::*;

macro_rules! pid {
    ($pid:expr, $key:expr, $unit:expr, $min:expr, $max:expr, $bytes:expr, $cat:expr, $f:expr) => {
        PidDef {
            pid: $pid,
            key: $key,
            unit: $unit,
            min: $min,
            max: $max,
            bytes: $bytes,
            offset: 0,
            len: $bytes,
            support_mask: 0,
            category: $cat,
            formula: $f,
        }
    };
}

/// PID whose answer carries several values: `total` bytes, this value at
/// `offset` using `len` bytes. Mostly from SAE J1979 2008+ PIDs; list
/// cross-checked with AndrOBD's pids.csv (GPL-3.0).
macro_rules! pidx {
    ($pid:expr, $key:expr, $unit:expr, $min:expr, $max:expr, $total:expr, $offset:expr, $len:expr, $cat:expr, $f:expr, $mask:expr) => {
        PidDef {
            support_mask: $mask,
            ..pidx!(
                $pid, $key, $unit, $min, $max, $total, $offset, $len, $cat, $f
            )
        }
    };
    ($pid:expr, $key:expr, $unit:expr, $min:expr, $max:expr, $total:expr, $offset:expr, $len:expr, $cat:expr, $f:expr) => {
        PidDef {
            pid: $pid,
            key: $key,
            unit: $unit,
            min: $min,
            max: $max,
            bytes: $total,
            offset: $offset,
            len: $len,
            support_mask: 0,
            category: $cat,
            formula: $f,
        }
    };
}

fn signed16(d: &[u8]) -> f64 {
    i16::from_be_bytes([d[0], d[1]]) as f64
}
fn torque_pct(d: &[u8]) -> f64 {
    a(d) - 125.0
}
fn temp_wide(d: &[u8]) -> f64 {
    ab(d) / 10.0 - 40.0
}

/// Live-data PIDs supported by the app.
pub static PIDS: &[PidDef] = &[
    // Fuel system status, system 1. Only normal closed loop confirms
    // feedback for mixture diagnosis. The separate "closed loop with fault"
    // state (0x10) is not confirmation.
    pidx!(0x03, "closed_loop_b1", "", 0.0, 1.0, 2, 0, 1, Fuel, |d| {
        if a(d) as u8 == 0x02 { 1.0 } else { 0.0 }
    }),
    pid!(0x04, "engine_load", "%", 0.0, 100.0, 1, Engine, percent),
    pid!(
        0x05,
        "coolant_temp",
        "°C",
        -40.0,
        130.0,
        1,
        Temperature,
        temp
    ),
    pid!(0x06, "stft_b1", "%", -25.0, 25.0, 1, Fuel, trim),
    pid!(0x07, "ltft_b1", "%", -25.0, 25.0, 1, Fuel, trim),
    pid!(0x08, "stft_b2", "%", -25.0, 25.0, 1, Fuel, trim),
    pid!(0x09, "ltft_b2", "%", -25.0, 25.0, 1, Fuel, trim),
    pid!(0x0A, "fuel_pressure", "kPa", 0.0, 765.0, 1, Fuel, |d| a(d)
        * 3.0),
    pid!(0x0B, "intake_map", "kPa", 0.0, 255.0, 1, Air, a),
    pid!(0x0C, "rpm", "rpm", 0.0, 8000.0, 2, Engine, |d| ab(d) / 4.0),
    pid!(0x0D, "speed", "km/h", 0.0, 220.0, 1, Vehicle, a),
    pid!(0x0E, "timing_advance", "°", -64.0, 63.5, 1, Engine, |d| a(
        d
    )
        / 2.0
        - 64.0),
    pid!(
        0x0F,
        "intake_temp",
        "°C",
        -40.0,
        100.0,
        1,
        Temperature,
        temp
    ),
    pid!(0x10, "maf", "g/s", 0.0, 300.0, 2, Air, |d| ab(d) / 100.0),
    pid!(0x11, "throttle", "%", 0.0, 100.0, 1, Engine, percent),
    pid!(0x14, "o2_b1s1", "V", 0.0, 1.275, 2, Emissions, o2_voltage),
    pid!(0x15, "o2_b1s2", "V", 0.0, 1.275, 2, Emissions, o2_voltage),
    pid!(0x16, "o2_b1s3", "V", 0.0, 1.275, 2, Emissions, o2_voltage),
    pid!(0x17, "o2_b1s4", "V", 0.0, 1.275, 2, Emissions, o2_voltage),
    pid!(0x18, "o2_b2s1", "V", 0.0, 1.275, 2, Emissions, o2_voltage),
    pid!(0x19, "o2_b2s2", "V", 0.0, 1.275, 2, Emissions, o2_voltage),
    pid!(0x1F, "run_time", "s", 0.0, 65535.0, 2, Vehicle, ab),
    pid!(0x21, "distance_mil", "km", 0.0, 65535.0, 2, Vehicle, ab),
    pid!(
        0x22,
        "fuel_rail_pressure_rel",
        "kPa",
        0.0,
        5177.0,
        2,
        Fuel,
        |d| ab(d) * 0.079
    ),
    pid!(
        0x23,
        "fuel_rail_pressure",
        "kPa",
        0.0,
        655350.0,
        2,
        Fuel,
        |d| ab(d) * 10.0
    ),
    pid!(
        0x2C,
        "egr_commanded",
        "%",
        0.0,
        100.0,
        1,
        Emissions,
        percent
    ),
    pid!(0x2E, "evap_purge", "%", 0.0, 100.0, 1, Emissions, percent),
    pid!(0x2F, "fuel_level", "%", 0.0, 100.0, 1, Fuel, percent),
    pid!(0x30, "warmups_since_clear", "", 0.0, 255.0, 1, Vehicle, a),
    pid!(
        0x31,
        "distance_since_clear",
        "km",
        0.0,
        65535.0,
        2,
        Vehicle,
        ab
    ),
    pid!(0x33, "baro_pressure", "kPa", 0.0, 255.0, 1, Air, a),
    pid!(
        0x3C,
        "catalyst_temp_b1s1",
        "°C",
        -40.0,
        1000.0,
        2,
        Emissions,
        |d| ab(d) / 10.0 - 40.0
    ),
    pid!(
        0x3D,
        "catalyst_temp_b2s1",
        "°C",
        -40.0,
        1000.0,
        2,
        Emissions,
        |d| ab(d) / 10.0 - 40.0
    ),
    pid!(
        0x42,
        "module_voltage",
        "V",
        0.0,
        18.0,
        2,
        Electrical,
        |d| ab(d) / 1000.0
    ),
    pid!(0x43, "absolute_load", "%", 0.0, 400.0, 2, Engine, |d| ab(d)
        * 100.0
        / 255.0),
    pid!(0x44, "commanded_lambda", "λ", 0.0, 2.0, 2, Fuel, |d| ab(d)
        * 2.0
        / 65536.0),
    pid!(
        0x45,
        "relative_throttle",
        "%",
        0.0,
        100.0,
        1,
        Engine,
        percent
    ),
    pid!(
        0x46,
        "ambient_temp",
        "°C",
        -40.0,
        60.0,
        1,
        Temperature,
        temp
    ),
    pid!(0x47, "throttle_b", "%", 0.0, 100.0, 1, Engine, percent),
    pid!(0x49, "accel_pedal_d", "%", 0.0, 100.0, 1, Engine, percent),
    pid!(0x4A, "accel_pedal_e", "%", 0.0, 100.0, 1, Engine, percent),
    pid!(
        0x4C,
        "commanded_throttle",
        "%",
        0.0,
        100.0,
        1,
        Engine,
        percent
    ),
    pid!(0x4D, "time_with_mil", "min", 0.0, 65535.0, 2, Vehicle, ab),
    pid!(0x52, "ethanol_percent", "%", 0.0, 100.0, 1, Fuel, percent),
    pid!(0x5A, "relative_pedal", "%", 0.0, 100.0, 1, Engine, percent),
    pid!(0x5C, "oil_temp", "°C", -40.0, 160.0, 1, Temperature, temp),
    pid!(0x5E, "fuel_rate", "L/h", 0.0, 100.0, 2, Fuel, |d| ab(d)
        / 20.0),
    // --- Extra PIDs (wideband O2, newer cars, diesel and turbo) ---
    pidx!(
        0x24,
        "lambda_b1s1",
        "λ",
        0.0,
        2.0,
        4,
        0,
        2,
        Emissions,
        |d| ab(d) * 2.0 / 65536.0
    ),
    pidx!(
        0x25,
        "lambda_b1s2",
        "λ",
        0.0,
        2.0,
        4,
        0,
        2,
        Emissions,
        |d| ab(d) * 2.0 / 65536.0
    ),
    pidx!(
        0x34,
        "wb_lambda_s1",
        "λ",
        0.0,
        2.0,
        4,
        0,
        2,
        Emissions,
        |d| ab(d) * 2.0 / 65536.0
    ),
    pidx!(
        0x34,
        "wb_current_s1",
        "mA",
        -128.0,
        128.0,
        4,
        2,
        2,
        Emissions,
        |d| ab(d) / 256.0 - 128.0
    ),
    pidx!(
        0x35,
        "wb_lambda_s2",
        "λ",
        0.0,
        2.0,
        4,
        0,
        2,
        Emissions,
        |d| ab(d) * 2.0 / 65536.0
    ),
    pidx!(
        0x35,
        "wb_current_s2",
        "mA",
        -128.0,
        128.0,
        4,
        2,
        2,
        Emissions,
        |d| ab(d) / 256.0 - 128.0
    ),
    pid!(0x2D, "egr_error", "%", -100.0, 100.0, 1, Emissions, trim),
    pid!(
        0x32,
        "evap_vapor_pressure",
        "Pa",
        -8192.0,
        8192.0,
        2,
        Emissions,
        |d| signed16(d) / 4.0
    ),
    pid!(
        0x3E,
        "catalyst_temp_b1s2",
        "°C",
        -40.0,
        1000.0,
        2,
        Emissions,
        temp_wide
    ),
    pid!(
        0x3F,
        "catalyst_temp_b2s2",
        "°C",
        -40.0,
        1000.0,
        2,
        Emissions,
        temp_wide
    ),
    pid!(0x48, "throttle_c", "%", 0.0, 100.0, 1, Engine, percent),
    pid!(0x4B, "accel_pedal_f", "%", 0.0, 100.0, 1, Engine, percent),
    pid!(
        0x4E,
        "time_since_clear",
        "min",
        0.0,
        65535.0,
        2,
        Vehicle,
        ab
    ),
    pid!(
        0x53,
        "evap_vapor_pressure_abs",
        "kPa",
        0.0,
        327.7,
        2,
        Emissions,
        |d| ab(d) / 200.0
    ),
    pidx!(0x55, "sec_stft_b1", "%", -25.0, 25.0, 2, 0, 1, Fuel, trim),
    pidx!(0x56, "sec_ltft_b1", "%", -25.0, 25.0, 2, 0, 1, Fuel, trim),
    pidx!(0x57, "sec_stft_b2", "%", -25.0, 25.0, 2, 0, 1, Fuel, trim),
    pidx!(0x58, "sec_ltft_b2", "%", -25.0, 25.0, 2, 0, 1, Fuel, trim),
    pid!(
        0x59,
        "fuel_rail_pressure_abs",
        "kPa",
        0.0,
        655350.0,
        2,
        Fuel,
        |d| ab(d) * 10.0
    ),
    pid!(
        0x5B,
        "hybrid_battery_life",
        "%",
        0.0,
        100.0,
        1,
        Electrical,
        percent
    ),
    pid!(
        0x5D,
        "injection_timing",
        "°",
        -210.0,
        302.0,
        2,
        Fuel,
        |d| ab(d) / 128.0 - 210.0
    ),
    pid!(
        0x61,
        "torque_demand",
        "%",
        -125.0,
        130.0,
        1,
        Engine,
        torque_pct
    ),
    pid!(
        0x62,
        "torque_actual",
        "%",
        -125.0,
        130.0,
        1,
        Engine,
        torque_pct
    ),
    pid!(0x63, "torque_reference", "Nm", 0.0, 1000.0, 2, Engine, ab),
    pidx!(
        0x66,
        "maf_a",
        "g/s",
        0.0,
        300.0,
        5,
        1,
        2,
        Air,
        |d| ab(d) / 32.0,
        0x01
    ),
    pidx!(
        0x67,
        "coolant_temp_1",
        "°C",
        -40.0,
        130.0,
        3,
        1,
        1,
        Temperature,
        temp,
        0x01
    ),
    pidx!(
        0x68,
        "intake_temp_b1s1",
        "°C",
        -40.0,
        100.0,
        7,
        1,
        1,
        Temperature,
        temp,
        0x01
    ),
    // NOT CONFIRMED against SAE J1979 (audit 2026-12-01): 0x9A and 0x9B
    // (concentration and temperature) come from secondary sources;
    // public pages only confirm 0x9B level. Check on a real diesel/hybrid car.
    pidx!(
        0x6F,
        "turbo_inlet_pressure_a",
        "kPa",
        0.0,
        255.0,
        3,
        1,
        1,
        Air,
        a,
        0x01
    ),
    pidx!(
        0x6F,
        "turbo_inlet_pressure_b",
        "kPa",
        0.0,
        255.0,
        3,
        2,
        1,
        Air,
        a,
        0x02
    ),
    pidx!(
        0x70,
        "boost_pressure_cmd_a",
        "kPa",
        0.0,
        300.0,
        10,
        1,
        2,
        Air,
        |d| ab(d) / 32.0,
        0x01
    ),
    pidx!(
        0x70,
        "boost_pressure_a",
        "kPa",
        0.0,
        300.0,
        10,
        3,
        2,
        Air,
        |d| ab(d) / 32.0,
        0x02
    ),
    pidx!(
        0x72,
        "wastegate_cmd_a",
        "%",
        0.0,
        100.0,
        5,
        1,
        1,
        Air,
        percent,
        0x01
    ),
    pidx!(
        0x72,
        "wastegate_a",
        "%",
        0.0,
        100.0,
        5,
        2,
        1,
        Air,
        percent,
        0x02
    ),
    pidx!(
        0x72,
        "wastegate_cmd_b",
        "%",
        0.0,
        100.0,
        5,
        3,
        1,
        Air,
        percent,
        0x04
    ),
    pidx!(
        0x72,
        "wastegate_b",
        "%",
        0.0,
        100.0,
        5,
        4,
        1,
        Air,
        percent,
        0x08
    ),
    pidx!(
        0x73,
        "exhaust_pressure_b1",
        "kPa",
        0.0,
        655.0,
        5,
        1,
        2,
        Emissions,
        |d| ab(d) / 100.0,
        0x01
    ),
    pidx!(
        0x74,
        "turbo_rpm_a",
        "rpm",
        0.0,
        250000.0,
        5,
        1,
        2,
        Air,
        |d| ab(d) * 10.0,
        0x01
    ),
    pidx!(
        0x78, "egt_b1s1", "°C", -40.0, 1000.0, 9, 1, 2, Emissions, temp_wide, 0x01
    ),
    pidx!(
        0x7A,
        "dpf_pressure_delta_b1",
        "kPa",
        -327.0,
        327.0,
        7,
        1,
        2,
        Emissions,
        |d| signed16(d) / 100.0,
        0x01
    ),
    pidx!(
        0x7C,
        "dpf_temp_in_b1",
        "°C",
        -40.0,
        1000.0,
        9,
        1,
        2,
        Emissions,
        temp_wide,
        0x01
    ),
    pid!(0xA6, "odometer", "km", 0.0, 2_000_000.0, 4, Vehicle, |d| {
        u32::from_be_bytes([d[0], d[1], d[2], d[3]]) as f64 / 10.0
    }),
    // Additional scalar readings and fields verified against the SAE J1979 data tables.
    pid!(
        0x54,
        "evap_vapor_pressure_extended",
        "Pa",
        -32768.0,
        32767.0,
        2,
        Emissions,
        signed16
    ),
    pidx!(
        0x66,
        "maf_b",
        "g/s",
        0.0,
        300.0,
        5,
        3,
        2,
        Air,
        |d| ab(d) / 32.0,
        0x02
    ),
    pidx!(
        0x67,
        "coolant_temp_2",
        "°C",
        -40.0,
        130.0,
        3,
        2,
        1,
        Temperature,
        temp,
        0x02
    ),
    pidx!(
        0x68,
        "intake_temp_b1s2",
        "°C",
        -40.0,
        130.0,
        7,
        2,
        1,
        Temperature,
        temp,
        0x02
    ),
    pidx!(
        0x68,
        "intake_temp_b1s3",
        "°C",
        -40.0,
        130.0,
        7,
        3,
        1,
        Temperature,
        temp,
        0x04
    ),
    pidx!(
        0x68,
        "intake_temp_b2s1",
        "°C",
        -40.0,
        130.0,
        7,
        4,
        1,
        Temperature,
        temp,
        0x08
    ),
    pidx!(
        0x68,
        "intake_temp_b2s2",
        "°C",
        -40.0,
        130.0,
        7,
        5,
        1,
        Temperature,
        temp,
        0x10
    ),
    pidx!(
        0x68,
        "intake_temp_b2s3",
        "°C",
        -40.0,
        130.0,
        7,
        6,
        1,
        Temperature,
        temp,
        0x20
    ),
    pidx!(
        0x70,
        "boost_pressure_cmd_b",
        "kPa",
        0.0,
        300.0,
        10,
        5,
        2,
        Air,
        |d| ab(d) / 32.0,
        0x08
    ),
    pidx!(
        0x70,
        "boost_pressure_b",
        "kPa",
        0.0,
        300.0,
        10,
        7,
        2,
        Air,
        |d| ab(d) / 32.0,
        0x10
    ),
    pidx!(
        0x73,
        "exhaust_pressure_b2",
        "kPa",
        0.0,
        655.0,
        5,
        3,
        2,
        Emissions,
        |d| ab(d) / 100.0,
        0x02
    ),
    pidx!(
        0x74,
        "turbo_rpm_b",
        "rpm",
        0.0,
        250000.0,
        5,
        3,
        2,
        Air,
        |d| ab(d) * 10.0,
        0x02
    ),
    pidx!(
        0x78, "egt_b1s2", "°C", -40.0, 1000.0, 9, 3, 2, Emissions, temp_wide, 0x02
    ),
    pidx!(
        0x78, "egt_b1s3", "°C", -40.0, 1000.0, 9, 5, 2, Emissions, temp_wide, 0x04
    ),
    pidx!(
        0x78, "egt_b1s4", "°C", -40.0, 1000.0, 9, 7, 2, Emissions, temp_wide, 0x08
    ),
    pidx!(
        0x79, "egt_b2s1", "°C", -40.0, 1000.0, 9, 1, 2, Emissions, temp_wide, 0x01
    ),
    pidx!(
        0x79, "egt_b2s2", "°C", -40.0, 1000.0, 9, 3, 2, Emissions, temp_wide, 0x02
    ),
    pidx!(
        0x79, "egt_b2s3", "°C", -40.0, 1000.0, 9, 5, 2, Emissions, temp_wide, 0x04
    ),
    pidx!(
        0x79, "egt_b2s4", "°C", -40.0, 1000.0, 9, 7, 2, Emissions, temp_wide, 0x08
    ),
    pidx!(
        0x7A,
        "dpf_pressure_in_b1",
        "kPa",
        0.0,
        655.0,
        7,
        3,
        2,
        Emissions,
        |d| ab(d) / 100.0,
        0x02
    ),
    pidx!(
        0x7A,
        "dpf_pressure_out_b1",
        "kPa",
        0.0,
        655.0,
        7,
        5,
        2,
        Emissions,
        |d| ab(d) / 100.0,
        0x04
    ),
    pidx!(
        0x7B,
        "dpf_pressure_delta_b2",
        "kPa",
        -327.0,
        327.0,
        7,
        1,
        2,
        Emissions,
        |d| signed16(d) / 100.0,
        0x01
    ),
    pidx!(
        0x7B,
        "dpf_pressure_in_b2",
        "kPa",
        0.0,
        655.0,
        7,
        3,
        2,
        Emissions,
        |d| ab(d) / 100.0,
        0x02
    ),
    pidx!(
        0x7B,
        "dpf_pressure_out_b2",
        "kPa",
        0.0,
        655.0,
        7,
        5,
        2,
        Emissions,
        |d| ab(d) / 100.0,
        0x04
    ),
    pidx!(
        0x7C,
        "dpf_temp_out_b1",
        "°C",
        -40.0,
        1000.0,
        9,
        3,
        2,
        Emissions,
        temp_wide,
        0x02
    ),
    pidx!(
        0x7C,
        "dpf_temp_in_b2",
        "°C",
        -40.0,
        1000.0,
        9,
        5,
        2,
        Emissions,
        temp_wide,
        0x04
    ),
    pidx!(
        0x7C,
        "dpf_temp_out_b2",
        "°C",
        -40.0,
        1000.0,
        9,
        7,
        2,
        Emissions,
        temp_wide,
        0x08
    ),
    pidx!(
        0x87,
        "intake_map_a",
        "kPa",
        0.0,
        400.0,
        5,
        1,
        2,
        Air,
        |d| ab(d) / 32.0,
        0x01
    ),
    pidx!(
        0x87,
        "intake_map_b",
        "kPa",
        0.0,
        400.0,
        5,
        3,
        2,
        Air,
        |d| ab(d) / 32.0,
        0x02
    ),
    pid!(
        0x8E,
        "friction_torque",
        "%",
        -125.0,
        130.0,
        1,
        Engine,
        torque_pct
    ),
    pidx!(
        0x9A,
        "traction_battery_voltage",
        "V",
        0.0,
        1000.0,
        6,
        2,
        2,
        Electrical,
        |d| ab(d) / 64.0,
        0x02
    ),
    pidx!(
        0x9A,
        "traction_battery_current",
        "A",
        -350.0,
        350.0,
        6,
        4,
        2,
        Electrical,
        |d| signed16(d) / 10.0,
        0x04
    ),
    pidx!(
        0x9B,
        "def_concentration",
        "%",
        0.0,
        100.0,
        4,
        1,
        1,
        Emissions,
        |d| a(d) / 4.0,
        0x02
    ),
    pidx!(
        0x9B,
        "def_temperature",
        "°C",
        -40.0,
        90.0,
        4,
        2,
        1,
        Emissions,
        temp,
        0x04
    ),
    pidx!(
        0x9B,
        "def_level",
        "%",
        0.0,
        100.0,
        4,
        3,
        1,
        Emissions,
        percent,
        0x08
    ),
];

static KEY_INDEX: LazyLock<HashMap<&'static str, usize>> = LazyLock::new(|| {
    PIDS.iter()
        .enumerate()
        .map(|(i, d)| (d.key, i))
        .collect()
});

static PID_INDEX: LazyLock<HashMap<u8, Vec<usize>>> = LazyLock::new(|| {
    let mut map: HashMap<u8, Vec<usize>> = HashMap::new();
    for (i, d) in PIDS.iter().enumerate() {
        map.entry(d.pid).or_default().push(i);
    }
    map
});

/// Every key reported by one PID (most PIDs have a single one).
pub fn defs_for(pid: u8) -> impl Iterator<Item = &'static PidDef> {
    PID_INDEX
        .get(&pid)
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .map(|&i| &PIDS[i])
}

/// Pseudo PID used for the adapter's own battery voltage reading (`ATRV`).
pub const BATTERY_VOLTAGE_KEY: &str = "battery_voltage";

pub fn find_by_key(key: &str) -> Option<&'static PidDef> {
    KEY_INDEX.get(key).map(|&i| &PIDS[i])
}

pub fn find(pid: u8) -> Option<&'static PidDef> {
    PID_INDEX
        .get(&pid)
        .and_then(|idxs| idxs.first())
        .map(|&i| &PIDS[i])
}

/// Full catalog for the UI, plus the `ATRV` pseudo PID.
pub fn catalog() -> Vec<PidMeta> {
    let mut v: Vec<PidMeta> = PIDS.iter().map(PidDef::meta).collect();
    v.push(PidMeta {
        pid: 0,
        key: BATTERY_VOLTAGE_KEY.into(),
        unit: "V".into(),
        min: 0.0,
        max: 18.0,
        category: PidCategory::Electrical,
    });
    v
}

/// Decodes the 4-byte bitmap answered to PID 00/20/40... into PID numbers.
pub fn decode_supported(base: u8, bitmap: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, byte) in bitmap.iter().take(4).enumerate() {
        for bit in 0..8 {
            // Past 0xFF (bitmap of range E0) there is no PID: skipped.
            let pid = base.checked_add((i as u8) * 8 + bit + 1);
            if let (true, Some(pid)) = (byte & (0x80 >> bit) != 0, pid) {
                out.push(pid);
            }
        }
    }
    out
}

/// Inverse of [`decode_supported`], used by the simulator.
pub fn encode_supported(base: u8, pids: &[u8]) -> [u8; 4] {
    let mut out = [0u8; 4];
    for &p in pids {
        if p > base && p <= base.saturating_add(0x20) {
            let n = (p - base - 1) as usize;
            out[n / 8] |= 0x80 >> (n % 8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(key: &str, data: &[u8]) -> f64 {
        find_by_key(key).unwrap().decode_value(data).unwrap().value
    }

    #[test]
    fn formulas() {
        assert_eq!(decode("rpm", &[0x1A, 0xF8]), 1726.0);
        assert_eq!(decode("coolant_temp", &[0x7B]), 83.0);
        assert_eq!(decode("speed", &[0x50]), 80.0);
        assert_eq!(decode("stft_b1", &[0x80]), 0.0);
        assert_eq!(decode("ltft_b1", &[0x85]), 3.906);
        assert_eq!(decode("maf", &[0x01, 0x2C]), 3.0);
        assert_eq!(decode("module_voltage", &[0x37, 0x1A]), 14.106);
        assert_eq!(decode("throttle", &[0xFF]), 100.0);
        assert_eq!(decode("o2_b1s1", &[0x5A, 0xFF]), 0.45);
        assert_eq!(decode("catalyst_temp_b1s1", &[0x11, 0x94]), 410.0);
    }

    #[test]
    fn multi_value_pids() {
        // 0x70 boost: support byte, commanded A = 0x0FA0/32 = 125, actual A = 0x0C80/32 = 100.
        let data = [0x03, 0x0F, 0xA0, 0x0C, 0x80, 0, 0, 0, 0, 0];
        assert_eq!(decode("boost_pressure_cmd_a", &data), 125.0);
        assert_eq!(decode("boost_pressure_a", &data), 100.0);
        assert_eq!(decode("odometer", &[0x00, 0x01, 0xE2, 0x40]), 12_345.6);
        assert_eq!(decode("wb_current_s1", &[0x80, 0x00, 0x80, 0x00]), 0.0);
        assert_eq!(defs_for(0x34).count(), 2);
        assert_eq!(decode("closed_loop_b1", &[0x02, 0x00]), 1.0);
        assert_eq!(decode("closed_loop_b1", &[0x10, 0x00]), 0.0);
        assert_eq!(decode("closed_loop_b1", &[0x04, 0x00]), 0.0);
    }

    #[test]
    fn additional_pid_scales_and_field_flags() {
        assert_eq!(
            decode("evap_vapor_pressure_extended", &[0xFC, 0x18]),
            -1000.0
        );
        assert_eq!(decode("friction_torque", &[0x80]), 3.0);
        assert_eq!(decode("maf_b", &[2, 0xFF, 0xFF, 1, 0x90]), 12.5);
        assert_eq!(decode("coolant_temp_2", &[2, 0xFF, 0x7B]), 83.0);
        assert_eq!(decode("intake_temp_b2s3", &[0x20, 0, 0, 0, 0, 0, 65]), 25.0);
        assert_eq!(decode("turbo_inlet_pressure_a", &[1, 100, 0]), 100.0);
        assert_eq!(decode("turbo_inlet_pressure_a", &[5, 100, 0]), 100.0);
        assert!(matches!(
            find_by_key("turbo_inlet_pressure_a")
                .unwrap()
                .decode_value(&[4, 100, 0]),
            Err(ObdError::NoData)
        ));
        assert_eq!(decode("turbo_inlet_pressure_b", &[2, 0, 25]), 25.0);
        assert_eq!(decode("turbo_inlet_pressure_b", &[10, 0, 25]), 25.0);
        assert!(matches!(
            find_by_key("turbo_inlet_pressure_b")
                .unwrap()
                .decode_value(&[8, 0, 25]),
            Err(ObdError::NoData)
        ));
        assert_eq!(
            decode(
                "boost_pressure_cmd_b",
                &[0x08, 0, 0, 0, 0, 0x0F, 0xA0, 0, 0, 0]
            ),
            125.0
        );
        assert_eq!(
            decode("boost_pressure_b", &[0x10, 0, 0, 0, 0, 0, 0, 0x0C, 0x80, 0]),
            100.0
        );
        assert_eq!(decode("exhaust_pressure_b2", &[2, 0, 0, 0x27, 0x10]), 100.0);
        assert_eq!(decode("turbo_rpm_b", &[2, 0, 0, 0x27, 0x10]), 100_000.0);
        assert_eq!(
            decode("egt_b2s4", &[8, 0, 0, 0, 0, 0, 0, 0x11, 0x94]),
            410.0
        );
        assert_eq!(
            decode("dpf_pressure_delta_b2", &[1, 0xFF, 0x9C, 0, 0, 0, 0]),
            -1.0
        );
        assert_eq!(
            decode("dpf_pressure_out_b2", &[4, 0, 0, 0, 0, 0xFF, 0x9C]),
            654.36
        );
        assert_eq!(
            decode("dpf_temp_out_b2", &[8, 0, 0, 0, 0, 0, 0, 0x11, 0x94]),
            410.0
        );
        assert_eq!(
            decode("traction_battery_voltage", &[6, 0, 0x60, 0, 0xFF, 0x85]),
            384.0
        );
        assert_eq!(
            decode("traction_battery_current", &[6, 0, 0x60, 0, 0xFF, 0x85]),
            -12.3
        );
        assert_eq!(decode("def_concentration", &[0x0E, 130, 65, 255]), 32.5);
        assert_eq!(decode("def_temperature", &[0x0E, 130, 65, 255]), 25.0);
        assert_eq!(decode("def_level", &[0x0E, 130, 65, 255]), 100.0);
        assert!(matches!(
            find_by_key("maf_a")
                .unwrap()
                .decode_value(&[2, 0xFF, 0xFF, 1, 0x90]),
            Err(ObdError::NoData)
        ));
        assert!(matches!(
            find_by_key("def_level")
                .unwrap()
                .decode_value(&[8, 130, 65]),
            Err(ObdError::Parse(_))
        ));
    }

    #[test]
    fn extended_map_scales_both_channels_and_rejects_missing_data() {
        let both = [3, 0x0C, 0x81, 0x12, 0xC8];
        assert_eq!(decode("intake_map_a", &both), 100.031);
        assert_eq!(decode("intake_map_b", &both), 150.25);
        let channel_b = find_by_key("intake_map_b").unwrap();
        assert!(matches!(
            channel_b.decode_value(&[1, 0x0C, 0x81, 0, 0]),
            Err(ObdError::NoData)
        ));
        assert!(matches!(
            channel_b.decode_value(&[2, 0x0C, 0x81, 0]),
            Err(ObdError::Parse(_))
        ));
    }

    #[test]
    fn every_formula_matches_hand_computed_values() {
        // Expected values computed by hand from the SAE J1979 formulas
        // (not by this code), one case for each key that has no other test.
        let cases: &[(&str, &[u8], f64)] = &[
            ("engine_load", &[0x80], 50.196),
            ("stft_b2", &[0x90], 12.5),
            ("ltft_b2", &[0x70], -12.5),
            ("fuel_pressure", &[0x64], 300.0),
            ("intake_map", &[0x65], 101.0),
            ("timing_advance", &[0x90], 8.0),
            ("intake_temp", &[0x41], 25.0),
            ("egr_commanded", &[0x80], 50.196),
            ("evap_purge", &[0x33], 20.0),
            ("fuel_level", &[0xFF], 100.0),
            ("warmups_since_clear", &[0x07], 7.0),
            ("baro_pressure", &[0x65], 101.0),
            ("relative_throttle", &[0x80], 50.196),
            ("ambient_temp", &[0x3C], 20.0),
            ("throttle_b", &[0x80], 50.196),
            ("accel_pedal_d", &[0xFF], 100.0),
            ("accel_pedal_e", &[0x00], 0.0),
            ("accel_pedal_f", &[0x80], 50.196),
            ("commanded_throttle", &[0x80], 50.196),
            ("throttle_c", &[0x33], 20.0),
            ("ethanol_percent", &[0xFF], 100.0),
            ("relative_pedal", &[0x80], 50.196),
            ("oil_temp", &[0x82], 90.0),
            ("egr_error", &[0x80], 0.0),
            ("hybrid_battery_life", &[0x80], 50.196),
            ("torque_demand", &[0x7D], 0.0),
            ("torque_actual", &[0xFA], 125.0),
            ("sec_stft_b1", &[0x80], 0.0),
            ("sec_ltft_b1", &[0x90], 12.5),
            ("sec_stft_b2", &[0x70], -12.5),
            ("sec_ltft_b2", &[0x80], 0.0),
            ("o2_b1s2", &[0x5A, 0x80], 0.45),
            ("o2_b1s3", &[0xC8, 0xFF], 1.0),
            ("o2_b1s4", &[0x64, 0x80], 0.5),
            ("o2_b2s1", &[0x28, 0x80], 0.2),
            ("o2_b2s2", &[0x00, 0x80], 0.0),
            ("run_time", &[0x01, 0x2C], 300.0),
            ("distance_mil", &[0x00, 0x64], 100.0),
            ("fuel_rail_pressure_rel", &[0x03, 0xE8], 79.0),
            ("fuel_rail_pressure", &[0x03, 0xE8], 10000.0),
            ("distance_since_clear", &[0x27, 0x10], 10000.0),
            ("catalyst_temp_b2s1", &[0x11, 0x94], 410.0),
            ("absolute_load", &[0x01, 0x00], 100.392),
            ("commanded_lambda", &[0x80, 0x00], 1.0),
            ("time_with_mil", &[0x00, 0x0A], 10.0),
            ("fuel_rate", &[0x01, 0x90], 20.0),
            ("lambda_b1s1", &[0x80, 0x00], 1.0),
            ("lambda_b1s2", &[0x40, 0x00], 0.5),
            ("wb_lambda_s1", &[0x80, 0x00], 1.0),
            ("wb_lambda_s2", &[0xC0, 0x00], 1.5),
            ("evap_vapor_pressure", &[0xFF, 0xF0], -4.0),
            ("catalyst_temp_b1s2", &[0x05, 0x14], 90.0),
            ("catalyst_temp_b2s2", &[0x05, 0x14], 90.0),
            ("time_since_clear", &[0x00, 0x3C], 60.0),
            ("evap_vapor_pressure_abs", &[0x4E, 0x20], 100.0),
            ("fuel_rail_pressure_abs", &[0x0B, 0xB8], 30000.0),
            ("injection_timing", &[0x6B, 0x80], 5.0),
            ("torque_reference", &[0x01, 0xF4], 500.0),
            ("wb_current_s2", &[0x00, 0x00, 0x90, 0x00], 16.0),
            ("coolant_temp_1", &[0x01, 0x7B, 0x00], 83.0),
            ("intake_temp_b1s1", &[0x01, 0x41], 25.0),
            ("intake_temp_b1s2", &[0x02, 0x00, 0x41], 25.0),
            ("intake_temp_b1s3", &[0x04, 0x00, 0x00, 0x41], 25.0),
            ("intake_temp_b2s1", &[0x08, 0x00, 0x00, 0x00, 0x41], 25.0),
            (
                "intake_temp_b2s2",
                &[0x10, 0x00, 0x00, 0x00, 0x00, 0x41],
                25.0,
            ),
            ("wastegate_cmd_a", &[0x01, 0x80, 0x00, 0x00, 0x00], 50.196),
            ("wastegate_a", &[0x02, 0x00, 0xFF, 0x00, 0x00], 100.0),
            ("wastegate_cmd_b", &[0x04, 0x00, 0x00, 0x33, 0x00], 20.0),
            ("wastegate_b", &[0x08, 0x00, 0x00, 0x00, 0x80], 50.196),
            (
                "exhaust_pressure_b1",
                &[0x01, 0x27, 0x10, 0x00, 0x00],
                100.0,
            ),
            ("turbo_rpm_a", &[0x01, 0x27, 0x10, 0x00, 0x00], 100000.0),
            (
                "egt_b1s1",
                &[0x01, 0x11, 0x94, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
                410.0,
            ),
            (
                "egt_b1s2",
                &[0x02, 0x00, 0x00, 0x11, 0x94, 0x00, 0x00, 0x00, 0x00],
                410.0,
            ),
            (
                "egt_b1s3",
                &[0x04, 0x00, 0x00, 0x00, 0x00, 0x11, 0x94, 0x00, 0x00],
                410.0,
            ),
            (
                "egt_b1s4",
                &[0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x11, 0x94],
                410.0,
            ),
            (
                "egt_b2s1",
                &[0x01, 0x11, 0x94, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
                410.0,
            ),
            (
                "egt_b2s2",
                &[0x02, 0x00, 0x00, 0x11, 0x94, 0x00, 0x00, 0x00, 0x00],
                410.0,
            ),
            (
                "egt_b2s3",
                &[0x04, 0x00, 0x00, 0x00, 0x00, 0x11, 0x94, 0x00, 0x00],
                410.0,
            ),
            (
                "dpf_pressure_delta_b1",
                &[0x01, 0xFF, 0x9C, 0x00, 0x00, 0x00, 0x00],
                -1.0,
            ),
            (
                "dpf_pressure_in_b1",
                &[0x02, 0x00, 0x00, 0x27, 0x10, 0x00, 0x00],
                100.0,
            ),
            (
                "dpf_pressure_out_b1",
                &[0x04, 0x00, 0x00, 0x00, 0x00, 0x27, 0x10],
                100.0,
            ),
            (
                "dpf_pressure_in_b2",
                &[0x02, 0x00, 0x00, 0x27, 0x10, 0x00, 0x00],
                100.0,
            ),
            (
                "dpf_temp_in_b1",
                &[0x01, 0x11, 0x94, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
                410.0,
            ),
            (
                "dpf_temp_out_b1",
                &[0x02, 0x00, 0x00, 0x11, 0x94, 0x00, 0x00, 0x00, 0x00],
                410.0,
            ),
            (
                "dpf_temp_in_b2",
                &[0x04, 0x00, 0x00, 0x00, 0x00, 0x11, 0x94, 0x00, 0x00],
                410.0,
            ),
        ];
        for (key, data, expected) in cases {
            // Bytes after the ones the case sets are zero (a complete answer).
            let mut full = data.to_vec();
            full.resize(full.len().max(find_by_key(key).unwrap().bytes), 0);
            let got = decode(key, &full);
            assert!(
                (got - expected).abs() < 0.0015,
                "{key}: expected {expected}, got {got}"
            );
        }
    }

    #[test]
    fn too_few_bytes_is_error() {
        assert!(find_by_key("rpm").unwrap().decode_value(&[0x10]).is_err());
    }

    #[test]
    fn supported_bitmap_roundtrip() {
        // Classic example: 41 00 BE 1F A8 13
        let pids = decode_supported(0x00, &[0xBE, 0x1F, 0xA8, 0x13]);
        assert_eq!(
            pids,
            vec![
                1, 3, 4, 5, 6, 7, 0x0C, 0x0D, 0x0E, 0x0F, 0x10, 0x11, 0x13, 0x15, 0x1C, 0x1F, 0x20
            ]
        );
        assert_eq!(encode_supported(0x00, &pids), [0xBE, 0x1F, 0xA8, 0x13]);
    }

    #[test]
    fn keys_are_unique() {
        let mut keys: Vec<_> = PIDS.iter().map(|p| p.key).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), PIDS.len());
    }
}
