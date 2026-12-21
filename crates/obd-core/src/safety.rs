//! Read-only guard for commands typed by the user.
//!
//! The program never writes to the car's control units (only reading, plus
//! clearing trouble codes on purpose with its own button). The AT terminal is
//! the one place where any text could reach the car, so every line typed
//! there goes through [`check_terminal_command`] first:
//!
//! - AT commands are allowed, except those that write to the adapter's own
//!   permanent memory or cut the link: `ATPP xx SV/ON/OFF` (`ATPPS` only
//!   lists them and stays allowed), `ATSD` (save data byte), `ATCV`
//!   (voltage calibration), `ATBRD`/`ATBRT` (baud rate change), `AT@3`
//!   (device ID, written once for good), `ATLP` (sleep), plus `ATCAF0`,
//!   which would let a raw CAN frame hide a write behind a read service, and
//!   `ATWM` (a message the adapter repeats to the car on its own).
//! - Headers (`ATSH`) only to diagnostic addresses, and no command that
//!   makes the adapter send bytes of its own (`ATFCSH/SD/SM`, `ATRTR`) or
//!   changes the identifier frames go out with (`ATPB`, `ATCP`, `ATTA`,
//!   `ATCEA`). One AT command per line, at most 14 characters.
//! - An empty line is refused: the ELM327 would repeat the last command.
//! - The line is sent exactly as checked ([`normalize`]): no spaces, line
//!   breaks or invisible characters, so it cannot carry a second command.
//! - Car requests are allowed only for services that read: OBD modes 01, 02,
//!   03, 05, 06, 07, 09, 0A, KWP 1A/21 and UDS 19/22.
//! - Mode 04 / UDS 14 (clear codes) are refused here: the Trouble codes
//!   screen has a button that asks for confirmation and checks that the
//!   engine is off ([`crate::elm327::Elm327::clear_dtcs`]).
//! - Everything else (coding, actuator tests, resets, security access,
//!   programming...) is refused.

/// OBD / KWP / UDS services that only read.
const READ_SERVICES: &[u8] = &[
    0x01, 0x02, 0x03, 0x05, 0x06, 0x07, 0x09, 0x0A, // OBD-II (SAE J1979)
    0x19, 0x1A, 0x21, 0x22, // read DTC / ECU id / data (UDS, KWP 2000)
];

/// Why a command was refused. [`Blocked::code`] names the UI text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    /// Writes to the adapter's permanent memory or changes its baud rate.
    AdapterMemory,
    /// Clears trouble codes: use the button on the Trouble codes screen.
    ClearCodes,
    /// A service that changes something in the car.
    Write,
    /// Neither an AT command nor a hexadecimal request.
    Unknown,
}

impl Blocked {
    pub fn code(self) -> &'static str {
        match self {
            Blocked::AdapterMemory => "blocked_adapter_memory",
            Blocked::ClearCodes => "blocked_clear_codes",
            Blocked::Write => "blocked_write",
            Blocked::Unknown => "blocked_unknown",
        }
    }
}

/// The command as it is checked and sent: printable ASCII only, upper case.
/// Spaces, line breaks and invisible characters are removed, so one line can
/// never carry a second command (the ELM327 runs whatever follows a CR).
pub fn normalize(cmd: &str) -> String {
    cmd.chars()
        .filter(char::is_ascii_graphic)
        .collect::<String>()
        .to_ascii_uppercase()
}

/// Checks one terminal line; send [`normalize`]`(cmd)`, never the raw text.
/// A command that passed [`check_terminal_command`], normalized. Code
/// outside the core can only send to the adapter through it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedCommand(String, bool);

impl CheckedCommand {
    /// Checks `cmd` against the read-only filter for real adapters.
    pub fn new(cmd: &str) -> Result<Self, Blocked> {
        check_terminal_command(cmd)?;
        Ok(Self(normalize(cmd), false))
    }

    /// Checks `cmd` for the built-in virtual car (Demo mode). Allows `ATSIM...`
    /// simulated-fault buttons in addition to everything [`Self::new`] allows;
    /// [`crate::elm327::Elm327::send_checked`] still refuses demo-only commands
    /// on any non-Demo transport.
    pub fn new_for_demo(cmd: &str) -> Result<Self, Blocked> {
        let c = normalize(cmd);
        if is_demo_command(&c) {
            return Ok(Self(c, true));
        }
        Self::new(cmd)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_demo_only(&self) -> bool {
        self.1
    }
}

fn is_demo_command(normalized: &str) -> bool {
    let Some(at) = normalized.strip_prefix("AT") else {
        return false;
    };
    at.starts_with("SIM") && !at.contains("AT") && normalized.len() <= MAX_AT_LEN
}

pub fn check_terminal_command(cmd: &str) -> Result<(), Blocked> {
    let c = normalize(cmd);
    if c.is_empty() {
        // An empty line makes the ELM327 repeat its last command, which may
        // have been the clear-codes request of the Trouble codes screen.
        return Err(Blocked::Unknown);
    }
    if let Some(at) = c.strip_prefix("AT") {
        // One AT command per line: a second "AT" glued on (from a line
        // break) or an over-long line could run on a clone that only reads
        // the start or the end. "AT AT0/1/2" (adaptive timing) is the one
        // command that starts with AT itself.
        let glued = match at.strip_prefix("AT") {
            Some(rest) => !matches!(rest, "0" | "1" | "2"),
            None => at.contains("AT"),
        };
        if at.is_empty() || glued || at.starts_with("SIM") {
            return Err(Blocked::Unknown);
        }
        // Headers: only diagnostic addresses (requests from the tester to
        // a control unit). Any other CAN identifier could reach a module
        // that takes the bytes as an order (door, lights, gauges).
        if let Some(h) = at.strip_prefix("SH") {
            return if diagnostic_header(h) {
                Ok(())
            } else {
                Err(Blocked::Write)
            };
        }
        // FCSH/FCSD/FCSM: the adapter would send bytes chosen here to the
        // car by itself; RTR sends a remote frame; PB/CP/TA/CEA change the
        // identifier or the address that frames go out with.
        if ["FCS", "RTR", "PB", "CP", "TA", "CEA"]
            .iter()
            .any(|p| at.starts_with(p))
        {
            return Err(Blocked::Write);
        }
        // CAF0 turns CAN auto-formatting off: the first data byte typed is
        // then the frame length, so a write could pass as a mode 01-0A read.
        // @3 stores the device ID for good; WM sets a message the adapter
        // repeats to the car by itself (a way around the read-only list);
        // SW sets the automatic wakeup interval; LP puts the adapter to sleep.
        let writes = (at.starts_with("PP") && at != "PPS")
            || at == "M1" // Enable persistent protocol memory.
            || at.starts_with("SW")
            || ["SD", "CV", "BRD", "BRT", "CAF0", "@3", "WM", "LP"]
                .iter()
                .any(|p| at.contains(p));
        return if writes {
            Err(Blocked::AdapterMemory)
        } else if c.len() > MAX_AT_LEN {
            Err(Blocked::Unknown)
        } else {
            Ok(())
        };
    }
    // An over-long request could end in a write (e.g. reading service 22
    // followed by zeros and "2E..."), and a clone that keeps only the end of
    // the line would send the write.
    if c.len() < 2 || c.len() > MAX_OBD_LEN || !c.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(Blocked::Unknown);
    }
    match u8::from_str_radix(&c[..2], 16) {
        Ok(0x04 | 0x14) => Err(Blocked::ClearCodes),
        Ok(s) if READ_SERVICES.contains(&s) => Ok(()),
        _ => Err(Blocked::Write),
    }
}

/// Longest AT command the terminal sends ("ATCRA 18DAF110" is 13).
const MAX_AT_LEN: usize = 14;

/// Longest OBD request: service 01 with six PIDs (14 hex digits) plus the
/// response-count digit is 15.
const MAX_OBD_LEN: usize = 16;

/// True for a header that addresses a control unit for diagnosis: 11-bit
/// CAN 600-7FF, 29-bit CAN 18DA xx F1 / 18DB 33 F1 (also written without
/// the 18), and the J1850 / KWP 3-byte headers sent by the tester (F1).
fn diagnostic_header(h: &str) -> bool {
    if !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return false;
    }
    match h.len() {
        3 => matches!(h.as_bytes()[0], b'6' | b'7'),
        6 => {
            h.ends_with("F1")
                && [
                    "DA", "DB", "68", "6C", "61", "81", "82", "83", "C1", "C2", "C3",
                ]
                .iter()
                .any(|p| h.starts_with(p))
        }
        8 => (h.starts_with("18DA") || h.starts_with("18DB")) && h.ends_with("F1"),
        _ => false,
    }
}

/// AT commands that only read: identification, voltage, protocol, status.
/// Anything else may change how the adapter talks to the car (headers,
/// spaces, protocol, a reset), so the program sets it up again afterwards.
const AT_READ_ONLY: &[&str] = &["I", "@1", "@2", "RV", "DP", "DPN", "PPS", "CS", "IGN", "RD"];

/// True when an allowed terminal command may leave the adapter set up
/// differently from what the program expects (see [`AT_READ_ONLY`]).
/// The demo car's `ATSIM...` buttons (simulated faults) only exist in the
/// virtual adapter and change nothing in its setup, so they do not count.
pub fn changes_adapter_setup(cmd: &str) -> bool {
    normalize(cmd)
        .strip_prefix("AT")
        .is_some_and(|at| !AT_READ_ONLY.contains(&at) && !at.starts_with("SIM"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_changes_are_detected() {
        for c in [
            "ATZ", "ATH1", "AT S0", "ATSH7E0", "ATTP6", "ATSP0", "ATE1", "ATMA",
        ] {
            assert!(changes_adapter_setup(c), "{c}");
        }
        for c in [
            "ATI",
            "ATRV",
            "at dp",
            "ATDPN",
            "ATPPS",
            "0100",
            "03",
            "0902",
            "ATSIMHANG",
            "at sim misfire",
        ] {
            assert!(!changes_adapter_setup(c), "{c}");
        }
    }

    #[test]
    fn reading_commands_pass() {
        for cmd in [
            "ATI", "at rv", "ATPPS", "ATZ", "ATSP0", "ATSH7E0", "0100", "01 0C", "03", "0902",
            "22F190", "19 02 FF", "ATMA", "ATCM1F", "ATM0",
        ] {
            assert_eq!(check_terminal_command(cmd), Ok(()), "{cmd}");
        }
    }

    #[test]
    fn demo_and_blocked_at_commands_are_enforced() {
        for cmd in ["ATSIMHANG", "ATSIMOFF", "at sim misfire"] {
            assert_eq!(check_terminal_command(cmd), Err(Blocked::Unknown), "{cmd}");
            assert_eq!(CheckedCommand::new(cmd), Err(Blocked::Unknown), "{cmd}");
            let demo = CheckedCommand::new_for_demo(cmd).expect("demo command");
            assert!(demo.is_demo_only(), "{cmd}");
        }
        for cmd in ["AT", "at", "AT "] {
            assert_eq!(check_terminal_command(cmd), Err(Blocked::Unknown), "{cmd}");
        }
        for cmd in ["ATSW", "ATSW00", "AT SW 10", "at m1", "ATM1"] {
            assert_eq!(
                check_terminal_command(cmd),
                Err(Blocked::AdapterMemory),
                "{cmd}"
            );
        }
        assert!(!CheckedCommand::new_for_demo("ATRV").unwrap().is_demo_only());
        assert_eq!(
            CheckedCommand::new_for_demo("ATSIMHANGATZ"),
            Err(Blocked::Unknown)
        );
    }

    #[test]
    fn only_diagnostic_headers_and_no_self_sending() {
        for cmd in [
            "ATSH7DF",
            "ATSH 7E0",
            "ATSH760",
            "ATSHDB33F1",
            "ATSH DA10F1",
            "ATSH18DA10F1",
            "ATSH686AF1",
            "ATSHC133F1",
            "ATAT1",
            "ATCRA18DAF110",
            "ATCAF1",
        ] {
            assert_eq!(check_terminal_command(cmd), Ok(()), "{cmd}");
        }
        for cmd in [
            "ATSH 2A0",
            "ATSH123",
            "ATSH 18FEF100",
            "ATSH00AAF1",
            "ATSH7E03E",
            "ATSH7E",
            "ATFCSH7E0",
            "ATFCSD300000",
            "ATFCSM1",
            "ATRTR",
            "ATPB C001",
            "ATCP 10",
            "ATTA F2",
            "ATCEA 10",
        ] {
            assert_eq!(check_terminal_command(cmd), Err(Blocked::Write), "{cmd}");
        }
    }

    #[test]
    fn glued_and_long_lines_are_refused() {
        for cmd in [
            "ATI\rATPP0CSV23",
            "ATZ\nATI",
            "ATATZ",
            "ATSP0ATZ",
            "ATCRA18DAF11000",
            "010C0D05110F1011F",
        ] {
            assert!(check_terminal_command(cmd).is_err(), "{cmd}");
        }
        // A read on the outside, a write (service 2E) at the end.
        let hidden = format!("22{}2EF19001", "0".repeat(120));
        assert!(check_terminal_command(&hidden).is_err());
        // Six PIDs plus the response-count digit still fit.
        assert_eq!(check_terminal_command("010C0D05110F101"), Ok(()));
    }

    #[test]
    fn empty_lines_are_refused() {
        // Would make the adapter repeat its last command.
        for cmd in ["", "   ", "\u{200b}", "é", "\r\n"] {
            assert_eq!(
                check_terminal_command(cmd),
                Err(Blocked::Unknown),
                "{cmd:?}"
            );
        }
    }

    #[test]
    fn adapter_memory_writes_are_blocked() {
        for cmd in [
            "ATPP 0C SV 23",
            "ATPP0CON",
            "ATPPFFOFF",
            "ATSD 01",
            "ATCV1250",
            "AT BRD 23",
            "ATBRT",
            "AT@3 ABCDEFGHIJKL",
            "ATWM 2E F1 90 00",
            "ATLP",
        ] {
            assert_eq!(
                check_terminal_command(cmd),
                Err(Blocked::AdapterMemory),
                "{cmd}"
            );
        }
    }

    #[test]
    fn car_writes_and_clears_are_blocked() {
        assert_eq!(check_terminal_command("04"), Err(Blocked::ClearCodes));
        assert_eq!(
            check_terminal_command("14 FF FF FF"),
            Err(Blocked::ClearCodes)
        );
        for cmd in [
            "08 01",
            "2E F1 90 00",
            "31 01 FF 00",
            "27 01",
            "11 01",
            "10 03",
            "2F 01",
            "3B 90",
            "34",
            "85 02",
        ] {
            assert_eq!(check_terminal_command(cmd), Err(Blocked::Write), "{cmd}");
        }
        assert_eq!(
            check_terminal_command("STSBR 115200"),
            Err(Blocked::Unknown)
        );
        assert_eq!(check_terminal_command("hello"), Err(Blocked::Unknown));
        assert_eq!(
            check_terminal_command("AT CAF0"),
            Err(Blocked::AdapterMemory)
        );
        assert_eq!(check_terminal_command("ATCAF1"), Ok(()));
    }

    #[test]
    fn one_line_is_one_command() {
        // A second command after a line break or hidden by NUL bytes is
        // glued to the first one and checked as a whole.
        assert_eq!(normalize("ati\r\natpp0csv23"), "ATIATPP0CSV23");
        assert_eq!(normalize("AT\0PP 0C SV 23"), "ATPP0CSV23");
        assert_eq!(
            check_terminal_command("AT\0PP 0C SV 23"),
            Err(Blocked::AdapterMemory)
        );
        assert_eq!(normalize("01 0c"), "010C");
    }
}
