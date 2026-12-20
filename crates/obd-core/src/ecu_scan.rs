//! ECU scan: which control units answer OBD requests, and who they are.
//!
//! With headers on (`ATH1`) every answer line starts with the address of the
//! control unit that sent it, so one `0100` request lists all units that
//! speak OBD (engine, transmission, hybrid system...). On CAN cars each unit
//! is then asked directly for its name (mode 09 PID 0A), the chassis number
//! (VIN) it has stored (mode 09 PID 02) and for the standard
//! UDS identification records (service 0x22, ISO 14229): part number,
//! software version, supplier... Everything here only reads.
//! Idea from DDT4ALL's ECU scanner (GPL-3.0), which does the same with a
//! Renault database; here only standard requests are used.

use serde::Serialize;

use crate::elm327::{Addressing, Elm327};
use crate::pid::decode_supported;
use crate::response::{check_errors, parse_hex_line};
use crate::vin::assemble_mode09_string;
use crate::{ObdError, Result};

/// Standard UDS identification records (ISO 14229-1, annex C), read in this order.
pub const DIDS: &[(u16, &str)] = &[
    (0xF190, "vin"),
    (0xF187, "part_number"),
    (0xF18A, "supplier"),
    (0xF191, "hardware_number"),
    (0xF188, "software_number"),
    (0xF195, "software_version"),
    (0xF18C, "serial_number"),
    (0xF197, "system_name"),
];

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EcuId {
    pub key: &'static str,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EcuInfo {
    /// Address the unit answers from (`7E8`, `18DAF110`, `10`).
    pub address: String,
    /// `engine`, `transmission` or `other` (usual addresses, not guaranteed).
    pub role: &'static str,
    /// Mode 01 PIDs it reports in the 01-20 range.
    pub supported_pids: usize,
    /// Name from mode 09 PID 0A.
    pub name: Option<String>,
    /// Chassis number (VIN) stored in this unit, from mode 09 PID 02. A unit
    /// moved from another car usually keeps that car's VIN, so the
    /// pre-purchase check compares them.
    pub vin: Option<String>,
    /// UDS identification records the unit answered.
    pub ids: Vec<EcuId>,
}

/// One answer line with headers on: `(sender address, data bytes)`.
/// CAN lines carry a PCI byte (single frame length) that is removed;
/// older protocols end with a checksum byte that is removed too.
pub fn parse_headed_line(line: &str, can: bool) -> Option<(String, Vec<u8>)> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if can && tokens.first()?.len() == 3 {
        let id = u16::from_str_radix(tokens[0], 16).ok()?;
        if !tokens[0].bytes().all(|b| b.is_ascii_hexdigit()) || id > 0x7FF {
            return None;
        }
        // 11-bit CAN: "7E8 06 41 00 BE 3F A8 13"
        let bytes = parse_hex_line(&tokens[1..].join(" "))?;
        return Some((tokens[0].to_ascii_uppercase(), single_frame(&bytes)?));
    }
    if can && tokens.len() == 1 && !tokens[0].len().is_multiple_of(2) {
        // Compact 11-bit CAN without spaces (`ATS0`): 3-hex header + even payload >= 2 hex.
        let compact = tokens[0];
        if compact.len() < 5 || !compact.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let (head, payload) = compact.split_at(3);
        let id = u16::from_str_radix(head, 16).ok()?;
        if id > 0x7FF {
            return None;
        }
        let bytes = parse_hex_line(payload)?;
        return Some((head.to_ascii_uppercase(), single_frame(&bytes)?));
    }
    let bytes = parse_hex_line(&tokens.join(" "))?;
    if can {
        // 29-bit CAN: "18 DA F1 10 06 41 00 ..."
        let (head, rest) = (bytes.get(..4)?, bytes.get(4..)?);
        let address: String = head.iter().map(|b| format!("{b:02X}")).collect();
        return Some((address, single_frame(rest)?));
    }
    // J1850 / ISO 9141 / KWP: priority, target, source, data..., checksum
    let data = bytes.get(3..bytes.len().checked_sub(1)?)?;
    Some((format!("{:02X}", bytes[2]), data.to_vec()))
}

fn single_frame(bytes: &[u8]) -> Option<Vec<u8>> {
    let pci = *bytes.first()?;
    let len = (pci & 0x0F) as usize;
    (pci >> 4 == 0 && len > 0).then(|| bytes.get(1..1 + len).map(<[u8]>::to_vec))?
}

/// Usual role of a unit from its address (SAE J1979 / ISO 15765-4 habits).
pub fn role_of(address: &str) -> &'static str {
    let source = address.get(address.len().saturating_sub(2)..).unwrap_or("");
    match (address.len(), address, source) {
        (3, "7E8", _) | (8, _, "10") | (2, _, "10") => "engine",
        (3, "7E9", _) | (8, _, "18") | (2, _, "18") => "transmission",
        _ => "other",
    }
}

/// Physical request header for a unit, CAN only (`7E8` → `7E0`,
/// `18DAF110` → `DA10F1` with the default priority 18).
pub fn request_header(address: &str) -> Option<String> {
    match address.len() {
        3 => {
            let id = u16::from_str_radix(address, 16).ok()?;
            (0x7E8..=0x7EF)
                .contains(&id)
                .then(|| format!("{:03X}", id - 8))
        }
        8 if address.starts_with("18DAF1") => {
            let source = address.get(6..8)?;
            let node = u8::from_str_radix(source, 16).ok()?;
            (source.bytes().all(|b| b.is_ascii_hexdigit()) && node != 0xF1 && node != 0xFF)
                .then(|| format!("DA{node:02X}F1"))
        }
        _ => None,
    }
}

/// Text of an identification record: printable ASCII, otherwise hex.
fn did_text(data: &[u8]) -> Option<String> {
    // Units pad records with 0x00, 0xFF or spaces at either end.
    let pad = |b: &u8| matches!(*b, 0 | 0xFF | b' ');
    let first = data.iter().position(|b| !pad(b))?;
    let last = data.iter().rposition(|b| !pad(b))?;
    let core = &data[first..=last];
    if core.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        Some(String::from_utf8_lossy(core).into_owned())
    } else {
        Some(data.iter().map(|b| format!("{b:02X}")).collect())
    }
}

/// Finds the units, then asks standard CAN responders for identification.
/// Restore broadcast addressing and headers even if a read failed.
pub fn scan_ecus(elm: &mut Elm327) -> Result<Vec<EcuInfo>> {
    let result = scan_inner(elm);
    let restored = elm.standard_addressing();
    let list = result?;
    restored?;
    Ok(list)
}

fn is_fatal_scan_error(e: &ObdError) -> bool {
    matches!(
        e,
        ObdError::Io(_)
            | ObdError::Connection(_)
            | ObdError::Port(..)
            | ObdError::NotConnected
            | ObdError::AdapterReset
    )
}

fn scan_inner(elm: &mut Elm327) -> Result<Vec<EcuInfo>> {
    let can = elm.info.is_can();
    elm.begin_headed_read()?;
    let lines = elm.command("0100")?;
    check_errors(&lines)?;
    let mut ecus: Vec<EcuInfo> = Vec::new();
    for (address, data) in lines.iter().filter_map(|l| parse_headed_line(l, can)) {
        if data.len() < 6 || data[0] != 0x41 || data[1] != 0x00 {
            continue;
        }
        let count = decode_supported(0x00, &data[2..6])
            .iter()
            // 0x20 only says "the next range is supported".
            .filter(|p| **p < 0x20)
            .count();
        if !ecus.iter().any(|e| e.address == address) {
            ecus.push(EcuInfo {
                role: role_of(&address),
                address,
                supported_pids: count,
                name: None,
                vin: None,
                ids: Vec::new(),
            });
        }
    }
    elm.standard_addressing()?;
    ecus.sort_by(|a, b| a.address.cmp(&b.address));
    if !can {
        return Ok(ecus);
    }
    for ecu in &mut ecus {
        let Some(header) = request_header(&ecu.address) else {
            continue;
        };
        let address = Addressing {
            header,
            receive: ecu.address.clone(),
            flow_control: false,
        };
        match elm.select_address(&address) {
            Ok(()) => {}
            Err(ObdError::UnknownCommand | ObdError::NoData) => continue,
            Err(error) => return Err(error),
        }
        ecu.name = match elm.request_as_set(0x09, &[0x0A]) {
            Ok(m) => assemble_mode09_string(&m, true),
            Err(e) if is_fatal_scan_error(&e) => return Err(e),
            Err(_) => None,
        };
        ecu.vin = match elm.request_as_set(0x09, &[0x02]) {
            Ok(m) => assemble_mode09_string(&m, true)
                .map(|v| v.trim().to_string())
                .filter(|v| crate::vin::valid_vehicle_vin(v)),
            Err(e) if is_fatal_scan_error(&e) => return Err(e),
            Err(_) => None,
        };
        for (did, key) in DIDS {
            match elm.request_as_set(0x22, &[(did >> 8) as u8, *did as u8]) {
                Ok(msgs) => {
                    if let Some(value) = msgs.first().and_then(|m| did_text(&m[3..])) {
                        let value = if *key == "vin" {
                            let Some(vin) = crate::vin::normalize_vehicle_vin(&value) else {
                                continue;
                            };
                            vin
                        } else {
                            value
                        };
                        ecu.ids.push(EcuId { key, value });
                    }
                }
                Err(ObdError::NegativeResponse(_)) => {}
                // No answer at all: stop scanning UDS, except on a lone NO DATA
                // for F190 (some ECUs omit VIN while still answering other DIDs).
                Err(ObdError::Timeout) if ecu.ids.is_empty() => break,
                Err(ObdError::NoData) if ecu.ids.is_empty() && *did != 0xF190 => break,
                Err(e) if is_fatal_scan_error(&e) => return Err(e),
                Err(_) => {}
            }
        }
    }
    Ok(ecus)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_11_bit_can() {
        let (a, d) = parse_headed_line("7E8 06 41 00 BE 3F A8 13", true).unwrap();
        assert_eq!(a, "7E8");
        assert_eq!(d, vec![0x41, 0x00, 0xBE, 0x3F, 0xA8, 0x13]);
    }

    #[test]
    fn parses_29_bit_can() {
        let (a, d) = parse_headed_line("18 DA F1 18 06 41 00 80 00 00 01", true).unwrap();
        assert_eq!(a, "18DAF118");
        assert_eq!(d, vec![0x41, 0x00, 0x80, 0x00, 0x00, 0x01]);
        assert_eq!(role_of(&a), "transmission");
        assert_eq!(request_header(&a).as_deref(), Some("DA18F1"));
    }

    #[test]
    fn parses_j1850_with_checksum() {
        let (a, d) = parse_headed_line("48 6B 10 41 00 BE 1F B8 10 AA", false).unwrap();
        assert_eq!(a, "10");
        assert_eq!(d, vec![0x41, 0x00, 0xBE, 0x1F, 0xB8, 0x10]);
        assert_eq!(role_of(&a), "engine");
    }

    #[test]
    fn rejects_non_data_lines() {
        assert!(parse_headed_line("SEARCHING...", true).is_none());
        assert!(parse_headed_line("7E8 10 14 49 02 01 31 47 31", true).is_none());
    }

    #[test]
    fn request_headers() {
        assert_eq!(request_header("7E8").as_deref(), Some("7E0"));
        assert_eq!(request_header("7E9").as_deref(), Some("7E1"));
        assert_eq!(request_header("10"), None);
        assert_eq!(request_header("7EF").as_deref(), Some("7E7"));
        assert_eq!(request_header("700"), None);
        assert_eq!(request_header("18DA10F1"), None);
    }

    #[test]
    fn identification_text() {
        assert_eq!(did_text(b"03C906024AB \0").as_deref(), Some("03C906024AB"));
        assert_eq!(did_text(&[0x01, 0x02]).as_deref(), Some("0102"));
        assert_eq!(did_text(&[0, 0, 0]), None);
        assert_eq!(did_text(b"1K0907115\xFF\xFF").as_deref(), Some("1K0907115"));
    }

    #[test]
    fn did_scan_propagates_adapter_reset_and_not_connected() {
        use crate::elm327::ElmConfig;
        use crate::transport::Transport;
        use crate::transport::scripted::ScriptedTransport;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Duration;

        let cfg = ElmConfig {
            command_timeout_ms: 300,
            reset_timeout_ms: 500,
            search_timeout_ms: 500,
            ..Default::default()
        };

        let t = ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("0100", "7E8 06 41 00 BE 1F A8 13\r>")
            .expect("ATH0", "OK\r>")
            .expect("ATSH7E0", "OK\r>")
            .expect("ATCRA7E8", "OK\r>")
            .expect("090A", "NO DATA\r>")
            .expect("0902", "NO DATA\r>")
            .expect("22F190", "LV RESET\r>")
            .expect("ATSH7DF", "OK\r>")
            .expect("ATCRA", "OK\r>");
        let mut elm = Elm327::new(Box::new(t), cfg.clone());
        elm.info.protocol_number = "6".into();
        assert!(matches!(scan_ecus(&mut elm), Err(ObdError::AdapterReset)));

        struct CancelOnSecondDid(ScriptedTransport, Arc<AtomicBool>);
        impl Transport for CancelOnSecondDid {
            fn write_all(&mut self, data: &[u8]) -> Result<()> {
                let cmd = String::from_utf8_lossy(data);
                if cmd.contains("22F187") {
                    self.1.store(true, Ordering::Relaxed);
                }
                self.0.write_all(data)
            }
            fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize> {
                self.0.read(buf, timeout)
            }
            fn clear_input(&mut self) -> Result<()> {
                Ok(())
            }
            fn describe(&self) -> String {
                "cancel-did".into()
            }
        }

        let cancel = Arc::new(AtomicBool::new(false));
        let t = ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("0100", "7E8 06 41 00 BE 1F A8 13\r>")
            .expect("ATH0", "OK\r>")
            .expect("ATSH7E0", "OK\r>")
            .expect("ATCRA7E8", "OK\r>")
            .expect("090A", "NO DATA\r>")
            .expect("0902", "NO DATA\r>")
            .expect("22F190", "62 F1 90 31 47 31\r>");
        let mut elm = Elm327::new(Box::new(CancelOnSecondDid(t, cancel.clone())), cfg);
        elm.info.protocol_number = "6".into();
        elm.set_cancellation(cancel);
        assert!(matches!(scan_ecus(&mut elm), Err(ObdError::NotConnected)));
    }

    #[test]
    fn parses_compact_11_bit_can_without_spaces_and_rejects_invalid() {
        let (a, d) = parse_headed_line("7E8064100BE3FA813", true).unwrap();
        assert_eq!(a, "7E8");
        assert_eq!(d, vec![0x41, 0x00, 0xBE, 0x3F, 0xA8, 0x13]);

        // Negative cases: ID > 0x7FF, too short, non-hex, multi-frame first frame.
        assert!(parse_headed_line("800064100BE3FA813", true).is_none());
        assert!(parse_headed_line("7E8", true).is_none());
        assert!(parse_headed_line("7E806ZZZZ", true).is_none());
        assert!(parse_headed_line("7E81014490201314731", true).is_none());
    }

    #[test]
    fn mode09_propagates_fatal_errors_and_rejects_placeholder_vins() {
        use crate::elm327::ElmConfig;
        use crate::transport::scripted::ScriptedTransport;

        let cfg = ElmConfig {
            command_timeout_ms: 300,
            reset_timeout_ms: 500,
            search_timeout_ms: 500,
            ..Default::default()
        };

        // Fatal error on 090A must propagate instead of being swallowed.
        let t = ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("0100", "7E8 06 41 00 BE 1F A8 13\r>")
            .expect("ATH0", "OK\r>")
            .expect("ATSH7E0", "OK\r>")
            .expect("ATCRA7E8", "OK\r>")
            .expect("090A", "LV RESET\r>")
            .expect("ATSH7DF", "OK\r>")
            .expect("ATCRA", "OK\r>");
        let mut elm = Elm327::new(Box::new(t), cfg.clone());
        elm.info.protocol_number = "6".into();
        assert!(matches!(scan_ecus(&mut elm), Err(ObdError::AdapterReset)));

        // Fatal error on 0902 must also propagate.
        let t = ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("0100", "7E8 06 41 00 BE 1F A8 13\r>")
            .expect("ATH0", "OK\r>")
            .expect("ATSH7E0", "OK\r>")
            .expect("ATCRA7E8", "OK\r>")
            .expect("090A", "NO DATA\r>")
            .expect("0902", "ELM327 v1.5\r>")
            .expect("ATSH7DF", "OK\r>")
            .expect("ATCRA", "OK\r>");
        let mut elm = Elm327::new(Box::new(t), cfg.clone());
        elm.info.protocol_number = "6".into();
        assert!(matches!(scan_ecus(&mut elm), Err(ObdError::AdapterReset)));

        // Placeholder VIN (all zeros) is rejected by valid_vehicle_vin.
        let zeros = "30 ".repeat(17);
        let t = ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("0100", "7E8 06 41 00 BE 1F A8 13\r>")
            .expect("ATH0", "OK\r>")
            .expect("ATSH7E0", "OK\r>")
            .expect("ATCRA7E8", "OK\r>")
            .expect("090A", "NO DATA\r>")
            .expect("0902", &format!("49 02 01 {zeros}\r>"))
            .expect("22F190", &format!("62 F1 90 {zeros}\r>"))
            .expect("ATSH7DF", "OK\r>")
            .expect("ATCRA", "OK\r>");
        let mut elm = Elm327::new(Box::new(t), cfg);
        elm.info.protocol_number = "6".into();
        let ecus = scan_ecus(&mut elm).unwrap();
        assert_eq!(ecus.len(), 1);
        assert_eq!(ecus[0].vin, None);
        assert!(!ecus[0].ids.iter().any(|i| i.key == "vin"));
    }

    #[test]
    fn did_scan_continues_past_missing_f190_but_stops_when_second_did_has_no_data() {
        use crate::elm327::ElmConfig;
        use crate::transport::scripted::ScriptedTransport;

        let cfg = ElmConfig {
            command_timeout_ms: 300,
            reset_timeout_ms: 500,
            search_timeout_ms: 500,
            ..Default::default()
        };

        // F190 returns NO DATA, but F187 returns part number: scan continues.
        let t = ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("0100", "7E8 06 41 00 BE 1F A8 13\r>")
            .expect("ATH0", "OK\r>")
            .expect("ATSH7E0", "OK\r>")
            .expect("ATCRA7E8", "OK\r>")
            .expect("090A", "NO DATA\r>")
            .expect("0902", "NO DATA\r>")
            .expect("22F190", "NO DATA\r>")
            .expect("22F187", "62 F1 87 30 33 43 39\r>")
            .expect("22F18A", "NO DATA\r>")
            .expect("22F191", "NO DATA\r>")
            .expect("22F188", "NO DATA\r>")
            .expect("22F195", "NO DATA\r>")
            .expect("22F18C", "NO DATA\r>")
            .expect("22F197", "NO DATA\r>")
            .expect("ATSH7DF", "OK\r>")
            .expect("ATCRA", "OK\r>");
        let mut elm = Elm327::new(Box::new(t), cfg.clone());
        elm.info.protocol_number = "6".into();
        let ecus = scan_ecus(&mut elm).unwrap();
        assert_eq!(ecus.len(), 1);
        assert_eq!(ecus[0].ids.len(), 1);
        assert_eq!(ecus[0].ids[0].key, "part_number");
        assert_eq!(ecus[0].ids[0].value, "03C9");

        // Negative case: both F190 and F187 return NO DATA -> break immediately (no 22F18A).
        let t = ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("0100", "7E8 06 41 00 BE 1F A8 13\r>")
            .expect("ATH0", "OK\r>")
            .expect("ATSH7E0", "OK\r>")
            .expect("ATCRA7E8", "OK\r>")
            .expect("090A", "NO DATA\r>")
            .expect("0902", "NO DATA\r>")
            .expect("22F190", "NO DATA\r>")
            .expect("22F187", "NO DATA\r>")
            .expect("ATSH7DF", "OK\r>")
            .expect("ATCRA", "OK\r>");
        let mut elm = Elm327::new(Box::new(t), cfg);
        elm.info.protocol_number = "6".into();
        let ecus = scan_ecus(&mut elm).unwrap();
        assert_eq!(ecus.len(), 1);
        assert!(ecus[0].ids.is_empty());
    }
}
