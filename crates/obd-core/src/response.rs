//! Parsing of raw ELM327 text into OBD-II messages.
//!
//! The adapter answers with text lines such as:
//!
//! ```text
//! 41 0C 1A F8            <- single frame
//! 014                    <- CAN ISO-TP: total length (hex) of a long answer
//! 0: 49 02 01 31 47 31   <- CAN ISO-TP: frame 0
//! 1: 4A 43 35 34 34 34 52
//! ```
//!
//! Clones are inconsistent: some keep the echo on, add `SEARCHING...`, send
//! NULL bytes, drop spaces or forget the final `OK`. This module cleans all of
//! that before decoding.

use crate::{ObdError, Result};

/// Cleans a raw reply: removes the prompt, NULs, echo, status chatter and
/// blank lines. Returns the meaningful lines.
pub fn clean_lines(raw: &str, sent_command: &str) -> Vec<String> {
    let cmd_norm = compact(sent_command);
    let text: String = raw.chars().filter(|&c| c != '\0' && c != '>').collect();
    let mut lines = Vec::new();
    for line in text.split(['\r', '\n']) {
        let mut line = line.trim().to_string();
        // "BUS INIT: ...OK" (without the dots on some adapters) and
        // "SEARCHING..." may prefix the data on the same line.
        for prefix in [
            "SEARCHING...",
            "BUS INIT: ...OK",
            "BUS INIT: OK",
            "BUS INIT: ...",
            "BUS INIT:",
        ] {
            if let Some(rest) = line.to_ascii_uppercase().strip_prefix(prefix) {
                line = line[line.len() - rest.len()..].trim().to_string();
            }
        }
        if line.is_empty() {
            continue;
        }
        // Echo of the command (with or without spaces).
        if !cmd_norm.is_empty() && compact(&line) == cmd_norm && lines.is_empty() {
            continue;
        }
        lines.push(line);
    }
    lines
}

fn compact(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase()
}

/// Recognizes startup/identity banners of supported ELM327-compatible adapter
/// families (ELM327, STN1xxx/STN2xxx, OBDLink, vLinker).
pub fn is_adapter_banner(line: &str) -> bool {
    let l = line.trim().to_ascii_uppercase();
    l.starts_with("ELM327")
        || l.starts_with("OBDLINK")
        || l.starts_with("VLINKER")
        || l.starts_with("V-LINK")
        || l.strip_prefix("STN")
            .is_some_and(|rest| rest.as_bytes().first().is_some_and(u8::is_ascii_digit))
}

/// True when a line indicates an unexpected adapter reboot (`LV RESET` or a
/// startup banner appearing mid-session).
pub fn is_reset_banner(line: &str) -> bool {
    let l = line.trim().to_ascii_uppercase();
    is_adapter_banner(&l) || l.contains("LV RESET")
}

/// Maps adapter status words to errors. Returns `Ok(())` when the lines look
/// like data.
pub fn check_errors(lines: &[String]) -> Result<()> {
    check_errors_inner(lines, false)
}

/// Like [`check_errors`], for deliberate `ATZ` resets where an adapter startup
/// banner (`ELM327`, `STN`, `OBDLink`, `vLinker`) is the expected confirmation.
pub fn check_reset_errors(lines: &[String]) -> Result<()> {
    check_errors_inner(lines, true)
}

fn check_errors_inner(lines: &[String], allow_adapter_banner: bool) -> Result<()> {
    if lines.is_empty() {
        return Err(ObdError::NoData);
    }
    let all_text: Vec<String> = lines.iter().map(|l| l.to_ascii_uppercase()).collect();
    if all_text
        .iter()
        .any(|l| l.contains("LV RESET") || (!allow_adapter_banner && is_adapter_banner(l)))
    {
        return Err(ObdError::AdapterReset);
    }
    let has_data = all_text
        .iter()
        .any(|l| parse_hex_line(l).is_some() || is_frame_line(l));
    // K-line init failures print "BUS INIT: ...ERROR" before it: the more
    // useful "car not answering" must not be hidden by that "ERROR".
    if all_text.iter().any(|l| l.contains("UNABLE TO CONNECT")) {
        return Err(ObdError::UnableToConnect);
    }
    for l in &all_text {
        let l = l.as_str();
        if l == "?" {
            return Err(ObdError::UnknownCommand);
        }
        // These mean the data on screen may be truncated or corrupt even
        // when some hex is present: report them so the request is retried.
        if l.contains("BUFFER FULL") || l.contains("<DATA ERROR") || l == "STOPPED" {
            return Err(ObdError::Bus(l.to_string()));
        }
        if !has_data {
            if l.contains("NO DATA") {
                return Err(ObdError::NoData);
            }
            for word in [
                "CAN ERROR",
                "BUS ERROR",
                "BUS BUSY",
                "FB ERROR",
                "DATA ERROR",
                "RX ERROR",
                "BUFFER FULL",
                "ACT ALERT",
                "ERR",
            ] {
                if l.contains(word) {
                    return Err(ObdError::Bus(l.to_string()));
                }
            }
        }
    }
    Ok(())
}

fn is_frame_line(l: &str) -> bool {
    split_frame_index(l).is_some()
}

/// `"1: 4A 43"` -> `Some((1, "4A 43"))`
fn split_frame_index(l: &str) -> Option<(u8, &str)> {
    let (idx, rest) = l.split_once(':')?;
    let idx = idx.trim();
    if idx.len() == 1 {
        let mut hex_digits = 0usize;
        for b in rest.bytes() {
            if b.is_ascii_hexdigit() {
                hex_digits += 1;
            } else if !b.is_ascii_whitespace() {
                return None;
            }
        }
        if hex_digits < 2 {
            return None;
        }
        u8::from_str_radix(idx, 16).ok().map(|i| (i, rest))
    } else {
        None
    }
}

/// Parses `"41 0C 1A F8"` or `"410C1AF8"` into bytes.
pub fn parse_hex_line(l: &str) -> Option<Vec<u8>> {
    let hex: String = l.chars().filter(|c| !c.is_whitespace()).collect();
    if hex.is_empty() || !hex.len().is_multiple_of(2) || !hex.chars().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
}

struct CanMessage {
    length: usize,
    bytes: Vec<u8>,
    next: u8,
    valid: bool,
}

impl CanMessage {
    fn new(length: usize, bytes: Vec<u8>, next: u8) -> Self {
        Self {
            length,
            bytes,
            next,
            valid: length != 0,
        }
    }

    fn complete(&self) -> bool {
        self.valid && self.bytes.len() >= self.length
    }

    fn append(&mut self, index: u8, bytes: &[u8]) {
        if index != self.next || bytes.is_empty() {
            self.valid = false;
        }
        if self.valid && !self.complete() {
            self.bytes.extend_from_slice(bytes);
            self.next = (index + 1) & 0x0F;
        }
    }

    fn finish(mut self) -> Option<Vec<u8>> {
        if !self.complete() {
            return None;
        }
        self.bytes.truncate(self.length);
        Some(self.bytes)
    }
}

/// Turns cleaned lines into complete messages, joining CAN multi-frame answers.
/// Numbered sequences require the length line to detect a missing final frame.
pub fn assemble_messages(lines: &[String]) -> Vec<Vec<u8>> {
    checked_messages(lines).0
}

/// Preserve evidence of lost fragments alongside the other units' usable data.
pub(crate) fn checked_messages(lines: &[String]) -> (Vec<Vec<u8>>, bool) {
    let mut incomplete = false;
    let mut messages = Vec::new();
    let mut multi: Option<CanMessage> = None;

    for line in lines {
        let compacted = compact(line);
        if compacted.len() == 3
            && let Ok(len) = usize::from_str_radix(&compacted, 16)
        {
            incomplete |= multi.is_some();
            multi = Some(CanMessage::new(len, Vec::new(), 0));
        } else if let Some((index, rest)) = split_frame_index(line) {
            if let Some(message) = &mut multi {
                if let Some(bytes) = parse_hex_line(rest) {
                    message.append(index, &bytes);
                } else {
                    message.valid = false;
                }
                if message.complete() {
                    messages.extend(multi.take().and_then(CanMessage::finish));
                }
            } else {
                incomplete = true;
            }
        } else if let Some(bytes) = parse_hex_line(line) {
            incomplete |= multi.take().is_some();
            messages.push(bytes);
        } else {
            incomplete = true;
        }
    }
    (messages, incomplete || multi.is_some())
}

/// With headers off, two units sending long answers at the same time (for
/// example engine and gearbox for `03` or `0902`) show up as interleaved
/// frames that cannot be told apart: a new length line arrives before the
/// previous message is complete, or another unit's single frame arrives in
/// the middle of it. The caller then asks again with headers on and uses
/// [`assemble_can_with_headers`].
pub fn has_interleaved_frames(lines: &[String]) -> bool {
    // (declared length, bytes received so far) of the message in progress.
    let mut open: Option<(usize, usize)> = None;
    for line in lines {
        let compacted = compact(line);
        if compacted.len() == 3 && compacted.chars().all(|c| c.is_ascii_hexdigit()) {
            if open.is_some_and(|(len, got)| got < len) {
                return true;
            }
            open = Some((usize::from_str_radix(&compacted, 16).unwrap_or(0), 0));
        } else if let Some((_, rest)) = split_frame_index(line) {
            if let (Some((_, got)), Some(bytes)) = (open.as_mut(), parse_hex_line(rest)) {
                *got += bytes.len();
            }
        } else if parse_hex_line(line).is_some() && open.is_some_and(|(len, got)| got < len) {
            return true;
        }
    }
    false
}

/// CAN answer lines with headers on (`ATH1`), joined per sending unit:
/// `7E8 10 14 49 02 01 31 47 31` (first frame), `7E8 21 ...` (next ones),
/// `7E9 06 41 00 ...` (single frame). Frames of different units may be
/// interleaved; each unit's message is assembled on its own. Returned in the
/// order the units first answered.
pub fn assemble_can_with_headers(lines: &[String]) -> Vec<Vec<u8>> {
    assemble_can_with_senders(lines)
        .into_iter()
        .map(|(_, bytes)| bytes)
        .collect()
}

pub fn assemble_can_with_senders(lines: &[String]) -> Vec<(u32, Vec<u8>)> {
    let mut incomplete = false;
    checked_can_with_senders(lines, &mut incomplete)
}

pub(crate) fn checked_can_with_senders(
    lines: &[String],
    incomplete: &mut bool,
) -> Vec<(u32, Vec<u8>)> {
    let mut by_unit: Vec<(u32, CanMessage)> = Vec::new();
    for line in lines {
        let line = compact(line);
        // The three hex digits of an 11-bit identifier make the compact
        // line odd-length; a 29-bit identifier uses eight digits.
        let header_len = if line.len().is_multiple_of(2) { 8 } else { 3 };
        let Some((unit, payload)) = line.split_at_checked(header_len) else {
            *incomplete = true;
            continue;
        };
        let Ok(id) = u32::from_str_radix(unit, 16) else {
            *incomplete = true;
            continue;
        };
        if id > if header_len == 3 { 0x7FF } else { 0x1FFFFFFF } {
            *incomplete = true;
            continue;
        }
        let Some(data) = parse_hex_line(payload) else {
            *incomplete = true;
            continue;
        };
        let pci = data[0];
        let previous = by_unit.iter_mut().rev().find(|(sender, _)| *sender == id);
        match pci >> 4 {
            0 | 1 => {
                if let Some((_, message)) = previous
                    && !message.complete()
                {
                    message.valid = false;
                }
                if pci >> 4 == 0 {
                    let length = (pci & 0x0F) as usize;
                    if let Some(bytes) = data.get(1..1 + length) {
                        by_unit.push((id, CanMessage::new(length, bytes.to_vec(), 0)));
                    } else {
                        *incomplete = true;
                    }
                } else if let Some(&low) = data.get(1) {
                    let length = (((pci & 0x0F) as usize) << 8) | usize::from(low);
                    by_unit.push((id, CanMessage::new(length, data[2..].to_vec(), 1)));
                } else {
                    *incomplete = true;
                }
            }
            2 => {
                if let Some((_, message)) = previous
                    && !message.complete()
                {
                    message.append(pci & 0x0F, &data[1..]);
                } else {
                    *incomplete = true;
                }
            }
            _ => *incomplete = true,
        }
    }
    *incomplete |= by_unit.iter().any(|(_, message)| !message.complete());
    by_unit
        .into_iter()
        .filter_map(|(sender, m)| Some((sender, m.finish()?)))
        .collect()
}

/// Keeps only the messages that answer `mode` (positive response = mode + 0x40)
/// and, when given, start with the request bytes after the mode (e.g. the PID).
/// A negative response (`7F <mode> <code>`) becomes an error if nothing else
/// answered.
pub fn filter_responses(messages: Vec<Vec<u8>>, mode: u8, echo: &[u8]) -> Result<Vec<Vec<u8>>> {
    let positive = mode.wrapping_add(0x40);
    let mut negative = None;
    let mut out = Vec::new();
    for m in messages {
        if m.len() >= 3 && m[0] == 0x7F && m[1] == mode {
            negative = Some(m[2]);
            continue;
        }
        if m.first() == Some(&positive) && m.len() > echo.len() && m[1..=echo.len()] == *echo {
            out.push(m);
        }
    }
    if out.is_empty() {
        return Err(match negative {
            Some(code) => ObdError::NegativeResponse(code),
            None => ObdError::NoData,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn cleans_echo_searching_and_nulls() {
        let raw = "010C\r\0SEARCHING...\r41 0C 1A F8 \r\r>";
        assert_eq!(clean_lines(raw, "010C"), lines(&["41 0C 1A F8"]));
        // K-line cars: the bus start-up, with and without the dots, is not an
        // answer and leaves no loose "OK" that would look like a cut reading.
        for raw in [
            "BUS INIT: OK\r41 0C 1A F8\r>",
            "BUS INIT: ...OK\r41 0C 1A F8\r>",
            "BUS INIT: OK 41 0C 1A F8\r>",
        ] {
            assert_eq!(clean_lines(raw, "010C"), vec!["41 0C 1A F8"], "{raw:?}");
        }
        let raw = "SEARCHING...41 0C 1A F8\r>";
        assert_eq!(clean_lines(raw, "01 0C"), lines(&["41 0C 1A F8"]));
    }

    #[test]
    fn unable_to_connect_wins_over_the_bus_init_error() {
        let got = check_errors(&clean_lines(
            "BUS INIT: ...ERROR\rUNABLE TO CONNECT\r>",
            "0100",
        ));
        assert!(matches!(got, Err(ObdError::UnableToConnect)));
        let got = check_errors(&clean_lines("BUS INIT: ...ERROR\r>", "0100"));
        assert!(matches!(got, Err(ObdError::Bus(_))));
    }

    #[test]
    fn parses_hex_with_and_without_spaces() {
        assert_eq!(
            parse_hex_line("41 0C 1A F8"),
            Some(vec![0x41, 0x0C, 0x1A, 0xF8])
        );
        assert_eq!(
            parse_hex_line("410C1AF8"),
            Some(vec![0x41, 0x0C, 0x1A, 0xF8])
        );
        assert_eq!(parse_hex_line("NO DATA"), None);
        assert_eq!(parse_hex_line("41 0"), None);
    }

    #[test]
    fn assembles_can_multiframe_vin() {
        let l = lines(&[
            "014",
            "0: 49 02 01 31 47 31",
            "1: 4A 43 35 34 34 34 52",
            "2: 37 32 35 32 33 36 37",
        ]);
        let msgs = assemble_messages(&l);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].len(), 0x14);
        assert_eq!(&msgs[0][..3], &[0x49, 0x02, 0x01]);
    }

    #[test]
    fn multiple_ecus_give_multiple_messages() {
        let l = lines(&["41 00 BE 3E B8 11", "41 00 80 00 00 00"]);
        assert_eq!(assemble_messages(&l).len(), 2);
    }

    #[test]
    fn errors_are_detected() {
        assert!(matches!(
            check_errors(&lines(&["NO DATA"])),
            Err(ObdError::NoData)
        ));
        assert!(matches!(
            check_errors(&lines(&["?"])),
            Err(ObdError::UnknownCommand)
        ));
        assert!(matches!(
            check_errors(&lines(&["UNABLE TO CONNECT"])),
            Err(ObdError::UnableToConnect)
        ));
        assert!(matches!(
            check_errors(&lines(&["CAN ERROR"])),
            Err(ObdError::Bus(_))
        ));
        assert!(check_errors(&lines(&["41 0C 1A F8"])).is_ok());
    }

    #[test]
    fn filter_keeps_matching_pid_and_reports_negative() {
        let msgs = vec![vec![0x41, 0x0D, 0x20], vec![0x41, 0x0C, 0x1A, 0xF8]];
        let r = filter_responses(msgs, 0x01, &[0x0C]).unwrap();
        assert_eq!(r, vec![vec![0x41, 0x0C, 0x1A, 0xF8]]);
        let neg = filter_responses(vec![vec![0x7F, 0x01, 0x12]], 0x01, &[0x0C]);
        assert!(matches!(neg, Err(ObdError::NegativeResponse(0x12))));
    }

    #[test]
    fn interleaved_multi_frame_answers_are_detected_and_split_with_headers() {
        let lines = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Headers off: engine and gearbox start long answers at the same time.
        let off = lines(&[
            "00A",
            "0: 43 04 01 33 02 20",
            "00A",
            "0: 43 04 07 00 07 01",
            "1: 03 00 11 00",
            "1: 07 02 07 03",
        ]);
        assert!(has_interleaved_frames(&off));
        let clean = lines(&["00A", "0: 43 04 01 33 02 20", "1: 03 00 11 00 00 00 00"]);
        assert!(!has_interleaved_frames(&clean));
        // Another unit's single frame in the middle of the engine's long
        // answer: without headers the engine message would be lost.
        let single_inside = lines(&["00A", "0: 43 04 01 33 02 20", "43 00", "1: 03 00 11 00"]);
        assert!(has_interleaved_frames(&single_inside));
        // Before or after a complete long answer it is not a mix.
        let around = lines(&[
            "43 00",
            "00A",
            "0: 43 04 01 33 02 20",
            "1: 03 00 11 00",
            "43 00",
        ]);
        assert!(!has_interleaved_frames(&around));

        let on = lines(&[
            "7E8 10 0A 43 04 01 33 02 20",
            "7E9 10 0A 43 04 07 00 07 01",
            "7E8 21 03 00 11 00 00 00 00",
            "7E9 21 07 02 07 03 00 00 00",
            "7EA 03 43 01 00",
        ]);
        let msgs = assemble_can_with_headers(&on);
        assert_eq!(
            msgs,
            vec![
                vec![0x43, 0x04, 0x01, 0x33, 0x02, 0x20, 0x03, 0x00, 0x11, 0x00],
                vec![0x43, 0x04, 0x07, 0x00, 0x07, 0x01, 0x07, 0x02, 0x07, 0x03],
                vec![0x43, 0x01, 0x00],
            ]
        );
    }

    #[test]
    fn incomplete_and_out_of_sequence_messages_do_not_hide_other_units() {
        let without_headers = lines(&[
            "00A",
            "0: 41 0D 00 00 00 00",
            "009",
            "0: 41 0D 00 00 00 00",
            "2: 00 00 00",
            "41 0D 32",
        ]);
        assert_eq!(
            assemble_messages(&without_headers),
            [vec![0x41, 0x0D, 0x32]]
        );

        let with_headers = lines(&[
            "7E8 10 08 41 0D 12 34 56 78",
            "7E8 22 AA BB",
            "7E9 10 08 41 0D 00 AA BB CC",
            "7EA03410D00",
        ]);
        assert_eq!(
            assemble_can_with_headers(&with_headers),
            [vec![0x41, 0x0D, 0]]
        );
    }

    #[test]
    fn frame_numbers_wrap_after_sixteen_frames() {
        // 0x80 = 128 bytes: frames 0..F then 0, 1 again (ISO-TP sequence wraps).
        let mut lines = vec!["080".to_string()];
        for i in 0..19u8 {
            lines.push(format!("{:X}: {}", i % 16, ["AA"; 7].join(" ")));
        }
        let msgs = assemble_messages(&lines);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].len(), 0x80);
    }

    #[test]
    fn check_errors_treats_lv_reset_as_adapter_reset() {
        let lines = vec!["LV RESET".to_string()];
        assert!(matches!(check_errors(&lines), Err(ObdError::AdapterReset)));
        // Even when preceded by valid hex data lines.
        let mixed = vec!["41 0C 0F A0".to_string(), "LV RESET".to_string()];
        assert!(matches!(check_errors(&mixed), Err(ObdError::AdapterReset)));
    }

    #[test]
    fn split_frame_index_rejects_non_hex_status_lines() {
        assert_eq!(
            split_frame_index("0: 49 02 01 31"),
            Some((0, " 49 02 01 31"))
        );
        assert_eq!(split_frame_index("A: 490201"), Some((0xA, " 490201")));
        assert_eq!(split_frame_index("0: ERROR"), None);
        assert_eq!(split_frame_index("A: NO DATA"), None);
        assert_eq!(split_frame_index("0: "), None);
        assert_eq!(split_frame_index("0: A"), None);

        assert!(matches!(
            check_errors(&lines(&["0: ERROR"])),
            Err(ObdError::Bus(_))
        ));
        assert!(matches!(
            check_errors(&lines(&["A: NO DATA"])),
            Err(ObdError::NoData)
        ));
    }

    #[test]
    fn adapter_banners_are_detected_precisely_and_trigger_reset_outside_atz() {
        for banner in [
            "ELM327 v1.5",
            "elm327 v2.3",
            "STN1110 v4.0.1",
            "STN2120 v5.6.5",
            "OBDLink MX+",
            "vLinker FS",
            "V-Link v2.1",
        ] {
            assert!(is_adapter_banner(banner), "{banner} should be a banner");
            assert!(is_reset_banner(banner), "{banner} should be a reset banner");
            assert!(
                matches!(check_errors(&lines(&[banner])), Err(ObdError::AdapterReset)),
                "unexpected {banner} must map to AdapterReset"
            );
            assert!(
                matches!(
                    check_errors(&lines(&["41 0C 0F A0", banner])),
                    Err(ObdError::AdapterReset)
                ),
                "mixed data + {banner} must map to AdapterReset"
            );
            assert!(
                check_reset_errors(&lines(&[banner])).is_ok(),
                "deliberate ATZ banner {banner} must be accepted"
            );
        }

        for non_banner in [
            "41 0C 0F A0",
            "OK",
            "ELEMENT",
            "STONE",
            "STN",
            "STN_INFO",
            "VLINKED",
            "OBDII v1.5",
        ] {
            assert!(
                !is_adapter_banner(non_banner),
                "{non_banner} must not match adapter banner"
            );
            assert!(
                !is_reset_banner(non_banner),
                "{non_banner} must not match reset banner"
            );
        }

        // Deliberate ATZ must still reject LV RESET and '?'.
        assert!(matches!(
            check_reset_errors(&lines(&["LV RESET"])),
            Err(ObdError::AdapterReset)
        ));
        assert!(matches!(
            check_reset_errors(&lines(&["?"])),
            Err(ObdError::UnknownCommand)
        ));

        // Reset banner mixed after recoverable errors must still report AdapterReset.
        assert!(matches!(
            check_errors(&lines(&["NO DATA", "STN2120 v5.6.5"])),
            Err(ObdError::AdapterReset)
        ));
        assert!(matches!(
            check_errors(&lines(&["?", "OBDLink MX+"])),
            Err(ObdError::AdapterReset)
        ));
        assert!(matches!(
            check_errors(&lines(&["UNABLE TO CONNECT", "ELM327 v1.5"])),
            Err(ObdError::AdapterReset)
        ));
    }
}
