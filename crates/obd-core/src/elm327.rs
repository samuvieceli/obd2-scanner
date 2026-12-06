//! ELM327 protocol driver, written to survive cheap clones.
//!
//! Strategy:
//! * Generous, configurable timeouts (a clone may take 1-3 s to answer `ATZ`).
//! * Never rely on `OK` or on echo being off; [`crate::response`] cleans both.
//! * Commands that a clone does not support (`?`) are skipped during setup.
//! * A raw traffic log callback feeds the AT terminal in the UI.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::dtc::{Dtc, decode_dtc_response};
use crate::optimize::{self, LinkOptimization};
use crate::pid::{PIDS, PidValue, decode_supported};
use crate::readiness::{MonitorState, Readiness, decode_readiness};
use crate::response::{
    assemble_can_with_headers, assemble_can_with_senders, assemble_messages, check_errors,
    clean_lines, filter_responses, has_interleaved_frames,
};
use crate::transport::Transport;
use crate::vin::assemble_mode09_string;
use crate::{ObdError, Result};

/// Tunable timings and options. Defaults suit most adapters, including clones.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ElmConfig {
    /// Wait for a normal command (ms).
    pub command_timeout_ms: u64,
    /// Wait after `ATZ` reset (ms). Clones can be slow here.
    pub reset_timeout_ms: u64,
    /// Wait for the first OBD request, when the adapter searches the protocol (ms).
    pub search_timeout_ms: u64,
    /// OBD protocol for `ATSP`: `"0"` = automatic, `"6"` = CAN 11/500, etc.
    pub protocol: String,
    /// Optional `ATST` value (hex, 4 ms units) to speed up replies. Empty = adapter default.
    pub elm_timeout_hex: String,
    /// Ask up to 6 PIDs in one request on CAN cars when the link supports it.
    /// Idea from ELMduino (MIT).
    pub multi_pid: bool,
    /// Protocol this adapter found on this car last time (`"7"`...). With
    /// `protocol` automatic, it is tried first with `ATTP` (not saved in the
    /// adapter) and the normal automatic search follows if the car does not
    /// answer. Empty or invalid = search as usual.
    pub remembered_protocol: String,
}

impl Default for ElmConfig {
    fn default() -> Self {
        Self {
            command_timeout_ms: 2_000,
            reset_timeout_ms: 5_000,
            search_timeout_ms: 15_000,
            protocol: "0".into(),
            elm_timeout_hex: String::new(),
            multi_pid: true,
            remembered_protocol: String::new(),
        }
    }
}

impl ElmConfig {
    pub fn validate(&self) -> Result<()> {
        let protocol = self.protocol.as_bytes();
        let valid_protocol = match protocol {
            [digit] | [b'A', digit] => matches!(digit, b'0'..=b'9' | b'A'..=b'C'),
            _ => false,
        };
        let timeout = self.elm_timeout_hex.as_bytes();
        let valid_adapter_timeout =
            timeout.is_empty() || (timeout.len() == 2 && timeout.iter().all(u8::is_ascii_hexdigit));
        let valid_waits = [
            self.command_timeout_ms,
            self.reset_timeout_ms,
            self.search_timeout_ms,
        ]
        .into_iter()
        .all(|ms| (1..=60_000).contains(&ms));
        if valid_protocol && valid_adapter_timeout && valid_waits {
            Ok(())
        } else {
            Err(ObdError::Refused("invalid_connection_config"))
        }
    }
}

/// What we learned about the adapter and the vehicle bus during setup.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AdapterInfo {
    /// Text returned by `ATI`, e.g. `ELM327 v1.5`.
    pub version: String,
    /// Protocol name from `ATDP`.
    pub protocol: String,
    /// Protocol number from `ATDPN` (`"6"`, `"A6"`...).
    pub protocol_number: String,
    /// Transport description (`COM5 @ 38400`).
    pub transport: String,
    /// PIDs of mode 01 supported by the ECU.
    pub supported_pids: Vec<u8>,
    /// Fields absent in a valid response to a supported multi-field PID.
    #[serde(default)]
    pub unsupported_pid_keys: Vec<String>,
    /// First PID whose support could not be checked because a bitmap was missing.
    #[serde(default)]
    pub unconfirmed_pid_from: Option<u8>,
    /// Fields whose availability flags could not be read at connection time.
    #[serde(default)]
    pub unconfirmed_pid_keys: Vec<String>,
    /// AT commands this adapter rejected (`?`) or ignored during setup.
    pub unsupported_at: Vec<String>,
    /// Version string typical of clones (v1.5, v2.1, v2.2 were never sold
    /// by ELM Electronics). Informational only: clones work for most tasks.
    pub likely_clone: bool,
    /// Remembered protocol at the last vehicle search: `Some(true)` it
    /// answered (no automatic search), `Some(false)` it failed and the
    /// automatic search was used, `None` not tried.
    #[serde(default)]
    pub remembered_protocol: Option<bool>,
}

/// How hard [`Elm327::discover_vehicle`] looks for the car.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Search {
    /// Only the protocol set now (check after an interruption).
    Known,
    /// Remembered protocol and automatic search.
    Quick,
    /// As `Quick`, then each protocol one by one (plan B).
    Full,
}

/// Version strings used by clones: ELM Electronics never released 1.5,
/// 2.0 (as "v2.0" clones), 2.1 or 2.2 under those names.
pub fn looks_like_clone(version: &str) -> bool {
    let v = version.to_ascii_lowercase();
    ["v1.5", "v2.1", "v2.2"].iter().any(|k| v.contains(k))
}

/// Start-up text of an ELM327 (or `LV RESET`): seen in the middle of a
/// session it means the adapter rebooted, e.g. during engine cranking.
fn is_reset_banner(line: &str) -> bool {
    let l = line.trim().to_ascii_uppercase();
    l.starts_with("ELM327") || l.contains("LV RESET")
}

/// A remembered protocol worth trying: one digit 1-9 or A-C (an `A` for
/// "found automatically" in front is dropped). `"0"`, empty or anything else
/// means none.
fn remembered_protocol(text: &str) -> Option<String> {
    let text = text.trim().to_ascii_uppercase();
    let digit = match text.as_bytes() {
        [b'A', d] | [d] => *d,
        _ => return None,
    };
    matches!(digit, b'1'..=b'9' | b'A'..=b'C').then(|| (digit as char).to_string())
}

/// `ATDPN` answer: one protocol digit 1-9 or A-C, `A` first when automatic.
fn is_protocol_number(n: &str) -> bool {
    let n = n.trim();
    let n = if n.len() == 2 {
        n.strip_prefix('A').unwrap_or(n)
    } else {
        n
    };
    n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9' | b'A'..=b'C')
}

/// Protocol number from the `ATDP` text (`AUTO, ISO 15765-4 (CAN 11/500)`).
fn protocol_from_description(d: &str) -> Option<&'static str> {
    let d = d.to_ascii_uppercase();
    let can = d.contains("15765") || d.contains("CAN");
    let bits29 = d.contains("29/");
    let k250 = d.contains("/250");
    Some(match () {
        _ if can && !bits29 && !k250 => "6",
        _ if can && bits29 && !k250 => "7",
        _ if can && !bits29 => "8",
        _ if can => "9",
        _ if d.contains("J1850 PWM") => "1",
        _ if d.contains("J1850 VPW") => "2",
        _ if d.contains("9141") => "3",
        _ if d.contains("14230") && d.contains("FAST") => "5",
        _ if d.contains("14230") => "4",
        _ => return None,
    })
}

impl AdapterInfo {
    pub fn known_protocol(&self) -> Option<&str> {
        let number = self.protocol_number.trim();
        is_protocol_number(number).then(|| {
            if number.len() == 2 {
                &number[1..]
            } else {
                number
            }
        })
    }

    /// A missing bitmap or field probe leaves support unconfirmed.
    pub fn pid_support(&self, pid: u8, key: &str) -> Option<bool> {
        if self.unsupported_pid_keys.iter().any(|k| k == key) {
            Some(false)
        } else if self.unconfirmed_pid_keys.iter().any(|k| k == key) {
            None
        } else if self.supported_pids.contains(&pid) {
            Some(true)
        } else if self.unconfirmed_pid_from.is_some_and(|first| pid >= first) {
            None
        } else {
            Some(false)
        }
    }

    /// CAN protocols (6-9, also when prefixed with `A` for "automatic").
    pub fn is_can(&self) -> bool {
        matches!(self.known_protocol(), Some("6" | "7" | "8" | "9"))
    }
}

/// Direction of a logged line.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LogDirection {
    Tx,
    Rx,
    Info,
}

pub type Logger = Box<dyn FnMut(LogDirection, &str) + Send>;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct OxygenSensorLocation {
    pub bank: u8,
    pub sensor: u8,
}

fn oxygen_sensor_locations(bitmap: u8) -> Vec<OxygenSensorLocation> {
    (0..8)
        .filter(|bit| bitmap & (1 << bit) != 0)
        .map(|bit| OxygenSensorLocation {
            bank: bit / 4 + 1,
            sensor: bit % 4 + 1,
        })
        .collect()
}

/// Vehicle identification read through mode 09, plus mode 01 PIDs that
/// describe the car rather than measure it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VehicleIdentity {
    pub vin: Option<String>,
    pub calibration_id: Option<String>,
    pub ecu_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ecu_address: Option<u32>,
    /// PID 1C: OBD standard the car declares (e.g. 0x1D = OBDBr-2). The UI
    /// names the codes (SAE J1979 table).
    #[serde(default)]
    pub obd_standard: Option<u8>,
    /// PID 51: fuel type (e.g. 0x01 gasoline, 0x03 ethanol, 0x09 bifuel
    /// gasoline). Many flex cars do not support it.
    #[serde(default)]
    pub fuel_type: Option<u8>,
    /// Positions declared by PID 13. A missing reply means unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oxygen_sensor_locations: Option<Vec<OxygenSensorLocation>>,
}

/// Where a manufacturer request goes (see [`crate::maker`]). Standard OBD
/// requests are broadcast to every unit; a manufacturer request is sent to
/// one control unit and its answer is picked out by address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Addressing {
    /// Request header as `ATSH` takes it: `7E0` (11-bit CAN) or `DA10F1`
    /// (29-bit CAN, default priority 18).
    pub header: String,
    /// Address the answer comes from, for `ATCRA`: `7E8` or `18DAF110`.
    pub receive: String,
    /// Sends the flow control frames of long answers to `header`
    /// (`ATFCSM1`), for units that do not answer from request address + 8.
    pub flow_control: bool,
}

pub struct Elm327 {
    vehicle_contacts: u64,
    restore_headers: bool,
    live_headers_unsupported: bool,
    engine_sender: Option<u32>,
    /// Unit whose freeze-frame code was read last; its measurements are the
    /// only ones that belong to the same frame.
    freeze_sender: Option<u32>,
    deadline: Option<Instant>,
    cancelled: Option<Arc<AtomicBool>>,
    transport: Box<dyn Transport>,
    pub config: ElmConfig,
    pub info: AdapterInfo,
    logger: Option<Logger>,
    /// A command ended without a prompt. Verify the stream before reusing it.
    needs_sync: bool,
    last_was_identity: bool,
    reply_tail: Vec<u8>,
    /// Set when the transport failed (port closed, Bluetooth dropped).
    link_lost: bool,
    /// Set while the adapter is addressed to one unit for manufacturer
    /// requests; standard requests put the usual broadcast back first.
    addressing: Option<Addressing>,
    /// False while the addressing above is only partly set up (a command
    /// failed): the next request redoes or undoes it instead of trusting it.
    addressing_ready: bool,
    /// Connection profile in use now (see [`crate::optimize`]).
    optimization: LinkOptimization,
    /// Profile asked for, kept to check it again after a reconnection.
    wanted_optimization: LinkOptimization,
    /// Single-frame groups seen answered by one unit: they may get the digit.
    digit_checked: HashMap<Vec<u8>, u32>,
    /// Digit answers that failed where a plain request worked.
    digit_strikes: u8,
    digit_good: u32,
    digit_retried: bool,
    /// Set when the profile was turned off while reading.
    optimization_event: Option<&'static str>,
    /// Units that answered the last live request (0 = unknown, no headers).
    last_live_senders: usize,
}

/// Failed digit answers that turn the connection profile off.
const DIGIT_STRIKES: u8 = 3;
/// Good digit answers that forgive earlier failures.
const DIGIT_FORGIVE: u32 = 100;

/// Longest answer accepted from the adapter (a full ECU scan is a few KB).
const MAX_REPLY_BYTES: usize = 64 * 1024;

fn is_engine_sender(id: u32) -> bool {
    id == 0x7E8 || id & 0x00FF_FFFF == 0x00DA_F110
}

fn is_engine_name(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name.contains("ENGINE") || name.starts_with("ECM")
}

/// Longest wait for the answer to a clear-codes request.
const CLEAR_TIMEOUT_MS: u64 = 8_000;

impl Elm327 {
    pub fn new(transport: Box<dyn Transport>, config: ElmConfig) -> Self {
        let info = AdapterInfo {
            transport: transport.describe(),
            ..Default::default()
        };
        Self {
            vehicle_contacts: 0,
            restore_headers: false,
            live_headers_unsupported: false,
            freeze_sender: None,
            engine_sender: None,
            deadline: None,
            cancelled: None,
            transport,
            config,
            info,
            logger: None,
            needs_sync: false,
            last_was_identity: false,
            reply_tail: Vec::new(),
            link_lost: false,
            addressing: None,
            addressing_ready: true,
            optimization: LinkOptimization::STANDARD,
            wanted_optimization: LinkOptimization::STANDARD,
            digit_checked: HashMap::new(),
            digit_strikes: 0,
            digit_good: 0,
            digit_retried: false,
            optimization_event: None,
            last_live_senders: 0,
        }
    }

    /// Connection profile in use now.
    pub fn optimization(&self) -> LinkOptimization {
        self.optimization
    }

    /// Connection profile asked for (checked with [`optimize::apply`]).
    pub fn wanted_optimization(&self) -> LinkOptimization {
        self.wanted_optimization
    }

    pub(crate) fn set_optimization(&mut self, active: LinkOptimization) {
        self.optimization = active;
        self.digit_checked.clear();
        self.digit_strikes = 0;
        self.digit_good = 0;
    }

    /// Temporarily reverts the active optimization to Standard while keeping
    /// `wanted_optimization` intact across recoveries/reconnections.
    pub fn drop_optimization_to_standard(&mut self) {
        self.set_optimization(LinkOptimization::STANDARD);
    }

    pub(crate) fn set_wanted_optimization(&mut self, wanted: LinkOptimization) {
        self.wanted_optimization = wanted;
    }

    pub(crate) fn mark_digit_checked(&mut self, pids: &[u8], sender: u32) {
        self.digit_checked.insert(pids.to_vec(), sender);
    }

    /// Reason code once the profile was turned off while reading
    /// ([`optimize::reason::FALLBACK`]), then `None` until it happens again.
    pub fn take_optimization_event(&mut self) -> Option<&'static str> {
        self.optimization_event.take()
    }

    /// Units that answered the last live request (0 = unknown).
    pub(crate) fn last_live_senders(&self) -> usize {
        self.last_live_senders
    }

    pub(crate) fn log_info(&mut self, text: &str) {
        self.log(LogDirection::Info, text);
    }

    pub fn set_deadline(&mut self, deadline: Option<Instant>) {
        self.deadline = deadline;
    }

    pub fn set_cancellation(&mut self, cancelled: Arc<AtomicBool>) {
        self.cancelled = Some(cancelled);
    }

    fn remaining(&self, deadline: Instant) -> Result<Duration> {
        if self
            .cancelled
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            return Err(ObdError::NotConnected);
        }
        deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .ok_or(ObdError::Timeout)
    }

    /// True once the transport has failed: the port must be opened again.
    pub fn link_lost(&self) -> bool {
        self.link_lost
    }

    /// Releases the port (Windows refuses to open a COM port twice), keeping
    /// what is known about the adapter.
    pub fn close(&mut self) {
        self.transport = Box::new(crate::transport::Closed);
        self.link_lost = true;
    }

    /// Quiet "are you there?" check used while idle (not shown in the
    /// terminal log). Any answer counts, even `?`.
    pub fn ping(&mut self) -> Result<()> {
        let logger = self.logger.take();
        let r = self.raw_command("ATRV", Duration::from_millis(1_500));
        self.logger = logger;
        let raw = r?;
        if clean_lines(&raw, "ATRV")
            .iter()
            .any(|line| is_reset_banner(line))
        {
            return Err(ObdError::AdapterReset);
        }
        Ok(())
    }

    /// Notes transport failures so the worker can reconnect.
    fn io<T>(&mut self, r: Result<T>) -> Result<T> {
        if let Err(
            ObdError::Io(_) | ObdError::Connection(_) | ObdError::Port(..) | ObdError::NotConnected,
        ) = &r
        {
            self.link_lost = true;
        }
        r
    }

    pub fn set_logger(&mut self, logger: Logger) {
        self.logger = Some(logger);
    }

    fn log(&mut self, dir: LogDirection, text: &str) {
        if let Some(l) = self.logger.as_mut() {
            l(dir, text);
        }
    }

    /// Sends a command and returns the raw text up to the `>` prompt.
    pub fn raw_command(&mut self, cmd: &str, timeout: Duration) -> Result<String> {
        self.raw_command_before(cmd, timeout, None)
    }

    fn raw_command_before(
        &mut self,
        cmd: &str,
        timeout: Duration,
        write_before: Option<Instant>,
    ) -> Result<String> {
        if cmd.trim().is_empty() || !cmd.bytes().all(|b| (b' '..=b'~').contains(&b)) {
            return Err(ObdError::Refused("blocked_unknown"));
        }
        self.remaining(self.command_deadline(timeout)?)?;
        if self.needs_sync {
            let sync_deadline = self.command_deadline(timeout.min(Duration::from_millis(500)))?;
            // A delayed ATI reply cannot confirm a fresh ATI. Use a probe
            // with a different response format when ATI was the last command.
            let probe = if self.last_was_identity {
                "ATRV"
            } else {
                "ATI"
            };
            self.write_command(probe, sync_deadline)?;
            let confirmation = self.read_reply(sync_deadline, Some(probe))?;
            self.needs_sync = false;
            if cmd.eq_ignore_ascii_case(probe) {
                return Ok(confirmation);
            }
        }
        let deadline = self.command_deadline(timeout)?;
        let r = self.transport.clear_input();
        self.io(r)?;
        self.write_command(
            cmd,
            write_before.map_or(deadline, |limit| deadline.min(limit)),
        )?;
        self.read_reply(deadline, None)
    }

    fn command_deadline(&self, timeout: Duration) -> Result<Instant> {
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or(ObdError::Timeout)?;
        Ok(self.deadline.map_or(deadline, |limit| deadline.min(limit)))
    }

    fn write_command(&mut self, cmd: &str, deadline: Instant) -> Result<()> {
        let remaining = self.remaining(deadline)?;
        self.log(LogDirection::Tx, cmd);
        self.needs_sync = true;
        self.reply_tail.clear();
        self.last_was_identity = cmd
            .bytes()
            .filter(|&byte| byte != b' ')
            .map(|byte| byte.to_ascii_uppercase())
            .eq(*b"ATI");
        let r = self
            .transport
            .write_all_with_timeout(format!("{cmd}\r").as_bytes(), remaining);
        self.io(r)
    }

    fn read_reply(&mut self, deadline: Instant, probe: Option<&str>) -> Result<String> {
        let mut out: Vec<u8> = Vec::new();
        let mut buf = [0u8; 512];
        let mut total = 0;
        'reply: loop {
            let remaining = match self.remaining(deadline) {
                Ok(left) => left,
                Err(ObdError::Timeout) => break,
                Err(error) => return Err(error),
            };
            let slice = if self.cancelled.is_some() {
                remaining.min(Duration::from_millis(150))
            } else {
                remaining
            };
            let n = if self.reply_tail.is_empty() {
                let r = self.transport.read(&mut buf, slice);
                self.io(r)?
            } else {
                let tail = std::mem::take(&mut self.reply_tail);
                buf[..tail.len()].copy_from_slice(&tail);
                tail.len()
            };
            total += n;
            // No real answer is this long: a broken or hostile adapter
            // streaming text without end must not fill memory.
            if total > MAX_REPLY_BYTES {
                self.log(LogDirection::Info, "answer too long, ignored");
                return Err(ObdError::Parse("reply too long".into()));
            }
            let mut consumed = 0;
            for part in buf[..n].split_inclusive(|&byte| byte == b'>') {
                consumed += part.len();
                out.extend_from_slice(part);
                if part.last() == Some(&b'>') {
                    if probe.is_none_or(|cmd| self.matches_probe(cmd, &out)) {
                        self.needs_sync = false;
                        self.reply_tail.extend_from_slice(&buf[consumed..n]);
                        break 'reply;
                    }
                    out.clear();
                }
            }
        }
        if let Some(limit) = self.deadline {
            self.remaining(limit)?;
        }
        let prompted = out.ends_with(b">");
        if !prompted {
            let last = out.iter().rfind(|&&b| !matches!(b, 0 | b' ' | b'\t'));
            if !matches!(last, Some(b'\r' | b'\n'))
                || probe.is_some_and(|cmd| !self.matches_probe(cmd, &out))
            {
                return Err(ObdError::Timeout);
            }
        }
        let text = String::from_utf8_lossy(&out).into_owned();
        let shown = text.replace('\0', "").replace('\r', "\n");
        let shown = shown.trim_end_matches(['>', '\n', ' ']).trim().to_string();
        if !shown.is_empty() {
            self.log(LogDirection::Rx, &shown);
        }
        if !prompted {
            self.log(
                LogDirection::Info,
                "no '>' prompt received, using complete lines",
            );
        }
        Ok(text)
    }

    fn matches_probe(&self, cmd: &str, raw: &[u8]) -> bool {
        clean_lines(&String::from_utf8_lossy(raw), cmd)
            .iter()
            .any(|line| {
                let upper = line.to_ascii_uppercase();
                if cmd == "ATRV" {
                    return upper
                        .strip_suffix('V')
                        .and_then(|value| value.trim().replace(',', ".").parse::<f64>().ok())
                        .is_some_and(|value| value.is_finite() && value >= 0.0);
                }
                if cmd == "ATDPN" {
                    return matches!(upper.as_bytes(), [b'0'..=b'9' | b'A'..=b'C'])
                        || matches!(upper.as_bytes(), [b'A', b'0'..=b'9' | b'A'..=b'C']);
                }
                ["ELM", "STN", "OBDLINK", "VLINK"]
                    .iter()
                    .any(|prefix| upper.starts_with(prefix))
                    || line.eq_ignore_ascii_case(&self.info.version)
            })
    }

    /// Sends a command and returns the cleaned response lines.
    pub fn command(&mut self, cmd: &str) -> Result<Vec<String>> {
        let t = Duration::from_millis(self.config.command_timeout_ms);
        let raw = self.raw_command(cmd, t)?;
        Ok(clean_lines(&raw, cmd))
    }

    fn command_once_checked(&mut self, cmd: &str) -> Result<Vec<String>> {
        let lines = self.command(cmd)?;
        if lines.iter().any(|l| is_reset_banner(l)) {
            self.log(LogDirection::Info, "adapter restarted by itself");
            return Err(ObdError::AdapterReset);
        }
        check_errors(&lines)?;
        Ok(lines)
    }

    /// OBD request with one retry on transient failures common on clones:
    /// a lost answer (timeout), `STOPPED`, `BUFFER FULL` or a bus error.
    /// After a timeout, the next exchange first verifies the adapter's reply
    /// boundary with an adapter query. A bare CR would repeat the last command.
    fn command_with_retry(&mut self, cmd: &str) -> Result<Vec<String>> {
        match self.command_once_checked(cmd) {
            Err(e @ (ObdError::Timeout | ObdError::Bus(_))) => {
                self.log(LogDirection::Info, &format!("{cmd}: {e}, retrying once"));
                self.command_once_checked(cmd)
            }
            other => other,
        }
    }

    /// AT command that tolerates unsupported (`?`) answers. Returns `true` if accepted.
    fn at_optional(&mut self, cmd: &str) -> Result<bool> {
        let accepted = match self.command(cmd) {
            Ok(lines) => !lines.iter().any(|l| l.trim() == "?"),
            Err(ObdError::Timeout) => {
                self.log(LogDirection::Info, &format!("{cmd}: no answer, ignoring"));
                false
            }
            Err(e) => return Err(e),
        };
        if !accepted && !self.info.unsupported_at.iter().any(|c| c == cmd) {
            self.info.unsupported_at.push(cmd.to_string());
        }
        Ok(accepted)
    }

    /// Full setup: [`Self::setup_adapter`] then [`Self::connect_vehicle`].
    pub fn initialize(&mut self) -> Result<&AdapterInfo> {
        self.setup_adapter()?;
        self.connect_vehicle()
    }

    /// Step 1: reset and configure the adapter. Does not need the car.
    pub fn setup_adapter(&mut self) -> Result<()> {
        self.config.validate()?;
        self.log(LogDirection::Info, "initializing adapter");
        // Wake-up: some adapters ignore the first command after opening the
        // port. `ATI` is harmless; a bare CR would repeat the last command
        // the adapter received (possibly from another program).
        let _ = self.raw_command("ATI", Duration::from_millis(300));
        if self.needs_sync {
            // Protocol number has a distinct shape from the wake-up banner.
            // Voltage is optional and may be absent on a working clone.
            let deadline = self.command_deadline(Duration::from_millis(500))?;
            // A clone that does not know ATDPN never matches this probe. That
            // must not stop the setup: the ATZ below resets the adapter and
            // clears the input anyway.
            let synced = self
                .write_command("ATDPN", deadline)
                .and_then(|()| self.read_reply(deadline, Some("ATDPN")));
            match synced {
                Ok(_) | Err(ObdError::Timeout) => {}
                Err(error) => return Err(error),
            }
            self.needs_sync = false;
        }
        let reset = Duration::from_millis(self.config.reset_timeout_ms);
        let lines = clean_lines(&self.raw_command("ATZ", reset)?, "ATZ");
        if !lines.is_empty() {
            check_errors(&lines)?;
        }
        if (self.addressing.is_some() || self.restore_headers)
            && !lines
                .iter()
                .any(|line| is_reset_banner(line) || line.eq_ignore_ascii_case("OK"))
        {
            return Err(ObdError::NoData);
        }
        // A reset also clears any manufacturer addressing.
        self.addressing = None;
        self.addressing_ready = true;
        self.restore_headers = false;
        if let Some(v) = lines
            .iter()
            .find(|l| l.to_ascii_uppercase().contains("ELM"))
        {
            self.info.version = v.trim().to_string();
        }
        // Echo off, linefeeds off, spaces on, headers off, adaptive timing.
        for cmd in ["ATE0", "ATL0", "ATS1", "ATH0", "ATAT1"] {
            self.at_optional(cmd)?;
        }
        if let Ok(lines) = self.command("ATI")
            && let Some(v) = lines
                .into_iter()
                .find(|l| !l.trim().is_empty() && l != "?" && !l.eq_ignore_ascii_case("OK"))
        {
            self.info.version = v;
        }
        self.info.likely_clone = looks_like_clone(&self.info.version);
        if !self.config.elm_timeout_hex.is_empty() {
            let st = format!("ATST{}", self.config.elm_timeout_hex);
            self.at_optional(&st)?;
        }
        // The adapter keeps the protocol set here; allowed by rule P2.
        let sp = format!("ATSP{}", self.config.protocol);
        self.at_optional(&sp)?;
        Ok(())
    }

    /// Step 2: talk to the vehicle (ignition must be on), detect the protocol
    /// and read the supported PIDs.
    ///
    /// Full search: the remembered protocol, the automatic search and, if the
    /// car still does not answer, each protocol one by one (plan B). Used by
    /// "Try again", when the person says the ignition is on.
    pub fn connect_vehicle(&mut self) -> Result<&AdapterInfo> {
        self.config.validate()?;
        self.discover_vehicle(self.config.search_timeout_ms, Search::Full)
    }

    /// Quick search: the remembered protocol and the automatic search only.
    /// When the car is silent this is almost always the ignition still off,
    /// and trying each protocol one by one would only waste seconds (7.7 s
    /// in a real session). Used at the first connection and by the automatic
    /// retries while the car does not answer; plan B is left to "Try again".
    pub fn find_vehicle(&mut self) -> Result<&AdapterInfo> {
        self.config.validate()?;
        self.discover_vehicle(self.config.search_timeout_ms, Search::Quick)
    }

    /// Checks the current protocol without a full search after an interruption.
    pub fn reconnect_vehicle(&mut self) -> Result<&AdapterInfo> {
        self.config.validate()?;
        // A freshly reopened K-line adapter can still need bus initialization.
        let timeout = self
            .config
            .command_timeout_ms
            .max(self.config.search_timeout_ms.min(5_000));
        self.discover_vehicle(timeout, Search::Known)
    }

    fn discover_vehicle(&mut self, timeout_ms: u64, search: Search) -> Result<&AdapterInfo> {
        self.standard_addressing()?;
        let automatic = self.config.protocol == "0";
        let remembered = if search != Search::Known && automatic {
            self.try_remembered_protocol()?
        } else {
            None
        };
        let first = match remembered.map_or_else(|| self.first_contact(timeout_ms), Ok) {
            Ok(f) => f,
            Err(e) if search == Search::Full && automatic && Self::worth_retrying(&e) => {
                match self.try_protocols_one_by_one() {
                    Ok(first) => first,
                    Err(error @ ObdError::AdapterReset) => return Err(error),
                    Err(error) if self.link_lost() => return Err(error),
                    Err(_) => return Err(e),
                }
            }
            Err(e) => return Err(e),
        };
        let mut supported = Vec::new();
        let mut unconfirmed_pid_from = None;
        for m in first {
            supported.extend(decode_supported(0x00, &m[2..]));
        }

        if let Ok(lines) = self.command("ATDPN") {
            self.info.protocol_number = lines.first().cloned().unwrap_or_default();
        }
        if let Ok(lines) = self.command("ATDP") {
            // A "?" means the clone does not know ATDP: say nothing instead.
            self.info.protocol = lines
                .first()
                .filter(|l| l.as_str() != "?")
                .cloned()
                .unwrap_or_default();
        }
        // Some clones answer "?" or a description to ATDPN: work the number
        // out from the ATDP text, or CAN cars would be treated as older ones.
        if !is_protocol_number(&self.info.protocol_number) {
            self.info.protocol_number = protocol_from_description(&self.info.protocol)
                .map(str::to_string)
                .unwrap_or_default();
        }

        // Ranges 0x20, 0x40... are only valid if the previous range says so.
        let mut base = 0x00u8;
        while base < 0xE0 && supported.contains(&(base + 0x20)) {
            base += 0x20;
            match self.request(0x01, &[base]) {
                Ok(msgs) if msgs.iter().any(|m| m.len() >= 6) => {
                    for m in msgs.iter().filter(|m| m.len() >= 6) {
                        supported.extend(decode_supported(base, &m[2..]));
                    }
                }
                Err(error) if self.link_lost() => return Err(error),
                _ => {
                    unconfirmed_pid_from = Some(base + 1);
                    break;
                }
            }
        }
        supported.sort_unstable();
        supported.dedup();
        let mut unsupported_pid_keys = Vec::new();
        let mut unconfirmed_pid_keys = Vec::new();
        for &pid in &supported {
            let Some(def) = crate::pid::find(pid) else {
                continue;
            };
            if def.support_mask == 0 {
                continue;
            }
            let data = match self.request(0x01, &[pid]) {
                Ok(messages) => messages
                    .into_iter()
                    .filter(|message| message.len() >= 2 + def.bytes)
                    .collect::<Vec<_>>(),
                Err(error) if self.link_lost() => return Err(error),
                Err(_) => Vec::new(),
            };
            for field in crate::pid::defs_for(pid) {
                if !data.is_empty() {
                    if !data
                        .iter()
                        .any(|message| field.supports_data(&message[2..]))
                    {
                        unsupported_pid_keys.push(field.key.to_owned());
                    }
                } else if field.support_mask != 0 {
                    unconfirmed_pid_keys.push(field.key.to_owned());
                }
            }
        }
        if let Some(limit) = self.deadline {
            self.remaining(limit)?;
        }
        self.info.unsupported_pid_keys = unsupported_pid_keys;
        self.info.unconfirmed_pid_from = unconfirmed_pid_from;
        self.info.unconfirmed_pid_keys = unconfirmed_pid_keys;
        self.info.supported_pids = supported;
        self.vehicle_contacts = self.vehicle_contacts.wrapping_add(1);
        self.log(
            LogDirection::Info,
            &format!(
                "protocol {}, {} PIDs supported",
                self.info.protocol,
                self.info.supported_pids.len()
            ),
        );
        Ok(&self.info)
    }

    /// Successful support discovery count, including explicit retry jobs.
    pub fn vehicle_contacts(&self) -> u64 {
        self.vehicle_contacts
    }

    /// Checks whether the adapter still answers even if the bus is silent.
    pub fn verify_adapter(&mut self) -> Result<()> {
        for wait_ms in [1_000, 2_000] {
            match self.raw_command("ATI", Duration::from_millis(wait_ms)) {
                Ok(raw) if raw.contains('>') || raw.to_ascii_uppercase().contains("ELM") => {
                    return Ok(());
                }
                Err(error) if self.link_lost() => return Err(error),
                _ => {}
            }
        }
        Err(ObdError::Connection("the adapter stopped answering".into()))
    }

    /// Restores adapter settings, using the already known protocol.
    pub fn reset_adapter(&mut self) -> Result<()> {
        let Some(mut protocol) = self.info.known_protocol().map(str::to_owned) else {
            return self.setup_adapter();
        };
        std::mem::swap(&mut protocol, &mut self.config.protocol);
        let result = self.setup_adapter();
        self.config.protocol = protocol;
        result
    }

    /// Brings a frozen or rebooted adapter back without closing the port.
    pub fn recover(&mut self) -> Result<()> {
        self.verify_adapter()?;
        self.reconfigure()
    }

    /// Restores settings after a tool changed them, then checks the known vehicle.
    pub fn reconfigure(&mut self) -> Result<()> {
        self.reset_adapter()?;
        if !self.info.protocol_number.is_empty() {
            self.reconnect_vehicle()?;
        }
        Ok(())
    }

    /// First OBD request (`0100`): the adapter searches the protocol, which can
    /// take seconds.
    fn first_contact(&mut self, timeout_ms: u64) -> Result<Vec<Vec<u8>>> {
        let raw = self.raw_command("0100", Duration::from_millis(timeout_ms))?;
        let lines = clean_lines(&raw, "0100");
        if lines.iter().any(|line| is_reset_banner(line)) {
            return Err(ObdError::AdapterReset);
        }
        check_errors(&lines)?;
        let mut messages = filter_responses(assemble_messages(&lines), 0x01, &[0x00])?;
        messages.retain(|message| message.len() >= 6);
        if messages.is_empty() {
            return Err(ObdError::Parse(
                "incomplete vehicle support response".into(),
            ));
        }
        Ok(messages)
    }

    /// Tries the protocol found on this car last time, without the automatic
    /// search. `ATTP` is not saved in the adapter (rule P2). If the car does
    /// not answer, the adapter goes back to automatic search (`ATSP0`, as in
    /// the setup) and `None` lets the normal search run.
    fn try_remembered_protocol(&mut self) -> Result<Option<Vec<Vec<u8>>>> {
        self.info.remembered_protocol = None;
        let Some(protocol) = remembered_protocol(&self.config.remembered_protocol) else {
            return Ok(None);
        };
        self.log(
            LogDirection::Info,
            &format!("trying remembered protocol {protocol}"),
        );
        if !self.at_optional(&format!("ATTP{protocol}"))? {
            return Ok(None);
        }
        // K-line cars need a few seconds of bus initialization; CAN answers at once.
        let wait = self
            .config
            .search_timeout_ms
            .min(self.config.command_timeout_ms.saturating_mul(3).max(5_000));
        match self.first_contact(wait) {
            Ok(first) => {
                self.info.remembered_protocol = Some(true);
                return Ok(Some(first));
            }
            Err(error) if self.link_lost() || matches!(error, ObdError::AdapterReset) => {
                return Err(error);
            }
            _ => {}
        }
        self.info.remembered_protocol = Some(false);
        self.log(
            LogDirection::Info,
            &format!("remembered protocol {protocol} did not answer, searching"),
        );
        let sp = format!("ATSP{}", self.config.protocol);
        self.at_optional(&sp)?;
        Ok(None)
    }

    fn worth_retrying(e: &ObdError) -> bool {
        matches!(
            e,
            ObdError::UnableToConnect
                | ObdError::NoData
                | ObdError::Bus(_)
                | ObdError::Timeout
                | ObdError::Parse(_)
        )
    }

    /// Plan B when automatic search fails (some adapter/car combinations do not
    /// work in auto mode): try each protocol with `ATTP`, most common first.
    /// Idea from python-OBD / pyOBD (GPL-2.0-or-later).
    fn try_protocols_one_by_one(&mut self) -> Result<Vec<Vec<u8>>> {
        const ORDER: [&str; 9] = ["6", "8", "1", "7", "9", "2", "3", "4", "5"];
        let per_try = (self.config.command_timeout_ms * 3).max(3_000);
        let mut last = ObdError::UnableToConnect;
        for p in ORDER {
            self.log(
                LogDirection::Info,
                &format!("automatic search failed, trying protocol {p}"),
            );
            if !self.at_optional(&format!("ATTP{p}"))? {
                continue;
            }
            match self.first_contact(per_try) {
                Ok(f) => return Ok(f),
                Err(e @ ObdError::AdapterReset) => return Err(e),
                Err(e) if self.link_lost() => return Err(e),
                Err(e) => last = e,
            }
        }
        // Back to automatic search, so "Try again" (ignition now on) does not
        // start on the last protocol of the list.
        let _ = self.at_optional("ATSP0");
        Err(last)
    }

    /// Sends an OBD request (`mode` + `data`) and returns the positive answers,
    /// one per responding ECU.
    pub fn request(&mut self, mode: u8, data: &[u8]) -> Result<Vec<Vec<u8>>> {
        self.standard_addressing()?;
        self.request_as_set(mode, data)
    }

    /// [`Self::request`] with the addressing as it is now.
    pub(crate) fn request_as_set(&mut self, mode: u8, data: &[u8]) -> Result<Vec<Vec<u8>>> {
        let mut cmd = format!("{mode:02X}");
        for b in data {
            cmd.push_str(&format!("{b:02X}"));
        }
        let messages = self.reply_messages(&cmd)?;
        // Mode 02 echoes the PID but the frame number is part of the answer.
        let echo_len = if mode == 0x02 { 1 } else { data.len() };
        filter_responses(messages, mode, &data[..echo_len.min(data.len())])
    }

    fn restore_standard_headers(&mut self) -> Result<()> {
        if self.restore_headers {
            self.at_confirmed("ATH0")?;
            self.restore_headers = false;
        }
        Ok(())
    }

    /// Restore the temporary display format before releasing the adapter,
    /// even though shutdown cancelled pending OBD requests.
    pub fn finish_live_reading(&mut self) {
        if !(self.restore_headers || self.addressing.is_some()) || self.link_lost {
            return;
        }
        let cancellation = self.cancelled.take();
        let deadline = self
            .deadline
            .replace(Instant::now() + Duration::from_millis(250));
        // Header format first, then the address of a manufacturer request
        // (header, receive filter, flow control). Best effort within the
        // short deadline: a failure leaves the state marked for the next
        // request, which restores it before anything else.
        let _ = self.restore_addressing();
        self.deadline = deadline;
        self.cancelled = cancellation;
    }

    fn reply_messages(&mut self, cmd: &str) -> Result<Vec<Vec<u8>>> {
        self.restore_standard_headers()?;
        let lines = self.command_with_retry(cmd)?;
        if self.info.is_can() && has_interleaved_frames(&lines) {
            self.log(
                LogDirection::Info,
                &format!("{cmd}: long answers from several units mixed, asking again with headers"),
            );
            self.at_required("ATH1")?;
            self.restore_headers = true;
            let headed = self.command_with_retry(cmd);
            self.restore_standard_headers()?;
            Ok(assemble_can_with_headers(&headed?))
        } else {
            Ok(assemble_messages(&lines))
        }
    }

    /// Manufacturer request (service 0x21 or 0x22 only: both only read) to
    /// one control unit. Returns the data after the service and identifier
    /// echo. CAN only.
    pub fn read_manufacturer(
        &mut self,
        to: &Addressing,
        service: u8,
        id: &[u8],
    ) -> Result<Vec<u8>> {
        if !matches!(service, 0x21 | 0x22) {
            return Err(ObdError::Refused("blocked_write"));
        }
        if !self.info.is_can() {
            return Err(ObdError::Refused("maker_needs_can"));
        }
        self.select_address(to)?;
        let msgs = self.request_as_set(service, id)?;
        if msgs.is_empty() || msgs[0].len() <= 1 + id.len() {
            return Err(ObdError::NoData);
        }
        Ok(msgs[0][1 + id.len()..].to_vec())
    }

    pub(crate) fn select_address(&mut self, to: &Addressing) -> Result<()> {
        if !self.addressing_ready || self.addressing.as_ref() != Some(to) {
            self.standard_addressing()?;
            // Recorded first and marked unfinished, so a failure below is
            // undone (back to broadcast) before the next request of any kind.
            self.addressing = Some(to.clone());
            self.addressing_ready = false;
            self.at_confirmed(&format!("ATSH{}", to.header))?;
            self.at_confirmed(&format!("ATCRA{}", to.receive))?;
            if to.flow_control {
                let full = if to.header.len() == 6 {
                    format!("18{}", to.header)
                } else {
                    to.header.clone()
                };
                self.at_required(&format!("ATFCSH{full}"))?;
                self.at_required("ATFCSD300000")?;
                self.at_required("ATFCSM1")?;
            }
            self.addressing_ready = true;
        }
        Ok(())
    }

    pub(crate) fn begin_headed_read(&mut self) -> Result<()> {
        self.standard_addressing()?;
        self.restore_headers = true;
        self.at_confirmed("ATH1")
    }

    /// Puts back the usual broadcast addressing after manufacturer requests
    /// (header 7DF or DB33F1, no receive filter, automatic flow control).
    /// Does nothing when it was never changed.
    pub fn standard_addressing(&mut self) -> Result<()> {
        match self.restore_addressing() {
            Err(ObdError::UnknownCommand | ObdError::NoData) => {
                // Some clones reject a filter command even when a reset can
                // restore the factory addressing. Keep the pending state until
                // the reset has answered.
                self.reconfigure()
            }
            result => result,
        }
    }

    fn restore_addressing(&mut self) -> Result<()> {
        self.restore_standard_headers()?;
        // Forgotten only once every command went through: a failed restore
        // is tried again before the next request.
        let Some(previous) = self.addressing.clone() else {
            return Ok(());
        };
        self.addressing_ready = false;
        let header = if previous.header.len() >= 6 {
            "DB33F1"
        } else {
            "7DF"
        };
        self.at_confirmed(&format!("ATSH{header}"))?;
        self.at_confirmed("ATCRA")?;
        if previous.flow_control {
            self.at_confirmed("ATFCSM0")?;
        }
        self.addressing = None;
        self.addressing_ready = true;
        Ok(())
    }

    /// AT command the adapter must accept (`?` means it does not know it).
    fn at_required(&mut self, cmd: &str) -> Result<()> {
        if self.command(cmd)?.iter().any(|l| l.trim() == "?") {
            return Err(ObdError::UnknownCommand);
        }
        Ok(())
    }

    fn at_confirmed(&mut self, cmd: &str) -> Result<()> {
        let lines = self.command(cmd)?;
        check_errors(&lines)?;
        if lines.iter().any(|line| line.eq_ignore_ascii_case("OK")) {
            Ok(())
        } else {
            Err(ObdError::NoData)
        }
    }

    /// Leaves headers on between live requests. Any ordinary OBD request
    /// restores the adapter's usual format first.
    fn live_can_messages(&mut self, cmd: &str, retry: bool) -> Result<Option<Vec<(u32, Vec<u8>)>>> {
        if !self.info.is_can() || self.live_headers_unsupported {
            return Ok(None);
        }
        if self.addressing.is_some() || !self.restore_headers {
            self.standard_addressing()?;
            self.restore_headers = true;
            match self.at_confirmed("ATH1") {
                Ok(()) => {}
                Err(ObdError::UnknownCommand | ObdError::NoData) => {
                    self.restore_headers = false;
                    self.live_headers_unsupported = true;
                    return Ok(None);
                }
                Err(error) => return Err(error),
            }
        }
        let lines = if retry {
            self.command_with_retry(cmd)?
        } else {
            self.command_once_checked(cmd)?
        };
        let mut messages = assemble_can_with_senders(&lines);
        let service = u8::from_str_radix(&cmd[..2], 16).unwrap_or_default();
        if messages.is_empty()
            && assemble_messages(&lines)
                .iter()
                .any(|m| m.first() == Some(&(service + 0x40)) || m.starts_with(&[0x7F, service]))
        {
            // Some clones return OK for ATH1 but still omit the headers.
            self.restore_standard_headers()?;
            self.live_headers_unsupported = true;
            return Ok(None);
        }
        // Prefer the usual engine address. Otherwise keep a deterministic
        // sender ordering, regardless of which reply arrived first.
        messages
            .sort_by_key(|(id, _)| (Some(*id) != self.engine_sender, !is_engine_sender(*id), *id));
        Ok(Some(messages))
    }

    /// Reads live PIDs (up to 6). With a connection profile, a group whose
    /// answer fits one CAN frame gets the response-count digit once it was
    /// seen answered by one unit; a failed digit answer is asked again
    /// without it, and repeated failures turn the profile off.
    pub fn read_live_pids(&mut self, pids: &[u8]) -> Result<Vec<(String, f64, Option<u32>)>> {
        self.digit_retried = false;
        if pids.is_empty() {
            return Err(ObdError::NoData);
        }
        let pids = &pids[..pids.len().min(6)];
        let digit_allowed = self.optimization.response_count
            && self.info.is_can()
            && optimize::fits_single_frame(pids);
        if !digit_allowed {
            let result = self.read_live_once(pids, false);
            if self.optimization.short_groups && !self.optimization.response_count && pids.len() > 1
            {
                if result
                    .as_ref()
                    .is_ok_and(|got| optimize::count_read(pids, got) == pids.len())
                {
                    self.forgive_optimization_failure();
                } else if !self.link_lost() {
                    self.digit_strikes += 1;
                    if self.digit_strikes >= DIGIT_STRIKES {
                        self.disable_live_optimization();
                    }
                }
            }
            return result;
        }
        let Some(sender) = self.digit_checked.get(pids).copied() else {
            let got = self.read_live_once(pids, false)?;
            if self.last_live_senders == 1
                && let Some(Some(sender)) = optimize::complete_from(pids, &got)
            {
                self.mark_digit_checked(pids, sender);
            }
            return Ok(got);
        };
        let with_digit = self.read_live_once(pids, true);
        let refused = match &with_digit {
            Ok(got)
                if self.last_live_senders == 1
                    && optimize::complete_from(pids, got) == Some(Some(sender)) =>
            {
                self.forgive_optimization_failure();
                return with_digit;
            }
            Ok(_) => false,
            Err(ObdError::UnknownCommand) => true,
            Err(
                ObdError::NoData
                | ObdError::Timeout
                | ObdError::Parse(_)
                | ObdError::Bus(_)
                | ObdError::NegativeResponse(_),
            ) => false,
            Err(_) => return with_digit,
        };
        self.digit_retried = true;
        let plain = self.read_live_once(pids, false);
        if self.last_live_senders > 1 {
            self.disable_live_optimization();
            return plain;
        }
        let plain = plain?;
        if optimize::count_read(pids, &plain) == pids.len() {
            self.digit_strikes += 1;
            self.log(
                LogDirection::Info,
                "answer with the response-count digit failed, plain request worked",
            );
            if refused || self.digit_strikes >= DIGIT_STRIKES {
                self.disable_live_optimization();
            }
        }
        Ok(plain)
    }

    pub(crate) fn digit_retried(&self) -> bool {
        self.digit_retried
    }

    fn forgive_optimization_failure(&mut self) {
        self.digit_good += 1;
        if self.digit_good >= DIGIT_FORGIVE {
            self.digit_good = 0;
            self.digit_strikes = 0;
        }
    }

    fn disable_live_optimization(&mut self) {
        self.set_optimization(LinkOptimization::STANDARD);
        self.optimization_event = Some(optimize::reason::FALLBACK);
        self.log(
            LogDirection::Info,
            "connection profile turned off: back to standard mode",
        );
    }

    /// One live request, with or without the response-count digit.
    pub(crate) fn read_live_once(
        &mut self,
        pids: &[u8],
        digit: bool,
    ) -> Result<Vec<(String, f64, Option<u32>)>> {
        let mut cmd = pids.iter().fold(String::from("01"), |mut cmd, pid| {
            use std::fmt::Write as _;
            let _ = write!(cmd, "{pid:02X}");
            cmd
        });
        if digit {
            cmd.push('1');
        }
        self.last_live_senders = 0;
        let Some(messages) = self.live_can_messages(&cmd, !digit)? else {
            let readings = if let [pid] = pids {
                self.read_pid_values(*pid)?
            } else {
                self.read_pids_multi(pids)?
            };
            return Ok(readings
                .into_iter()
                .map(|(key, value)| (key, value, None))
                .collect());
        };
        let mut senders: Vec<u32> = messages.iter().map(|(id, _)| *id).collect();
        senders.sort_unstable();
        senders.dedup();
        self.last_live_senders = senders.len();
        let mut negative = None;
        let mut has_positive = false;
        let mut out = Vec::new();
        let mut seen = Vec::new();
        for (sender, message) in messages {
            if message.len() >= 3 && message[0] == 0x7F && message[1] == 0x01 {
                negative = Some(message[2]);
                continue;
            }
            if message.first() == Some(&0x41) {
                has_positive = true;
            }
            if let Some(readings) = Self::decode_live_group(&message, pids, &mut seen)? {
                out.extend(
                    readings
                        .into_iter()
                        .map(|(key, value)| (key, value, Some(sender))),
                );
            }
        }
        if out.is_empty() {
            Err(match negative {
                Some(code) if !has_positive => ObdError::NegativeResponse(code),
                _ => ObdError::NoData,
            })
        } else {
            Ok(out)
        }
    }

    fn decode_live_group(
        message: &[u8],
        pids: &[u8],
        seen: &mut Vec<String>,
    ) -> Result<Option<Vec<(String, f64)>>> {
        if message.first() != Some(&0x41) {
            return Ok(None);
        }
        let mut readings = Vec::new();
        let mut rest = &message[1..];
        while let Some((&pid, data)) = rest.split_first() {
            if pid == 0 && data.iter().all(|byte| *byte == 0) {
                break;
            }
            let Some(first) = PIDS.iter().find(|d| d.pid == pid && pids.contains(&pid)) else {
                return Ok(None);
            };
            let Some((data, tail)) = data.split_at_checked(first.bytes) else {
                return Ok(None);
            };
            Self::append_pid_values(pid, data, &mut readings)?;
            rest = tail;
        }
        readings.retain(|(key, _)| {
            if seen.contains(key) {
                return false;
            }
            seen.push(key.clone());
            true
        });
        Ok(Some(readings))
    }

    /// Reads several mode 01 PIDs in one request (CAN allows up to 6).
    /// Returns `(key, value)` for every key of every PID answered; PIDs
    /// missing from the answer are simply absent.
    pub fn read_pids_multi(&mut self, pids: &[u8]) -> Result<Vec<(String, f64)>> {
        self.standard_addressing()?;
        let pids = &pids[..pids.len().min(6)];
        let mut cmd = String::from("01");
        for p in pids {
            cmd.push_str(&format!("{p:02X}"));
        }
        let mut out = Vec::new();
        let mut seen = Vec::new();
        for message in self.reply_messages(&cmd)? {
            if let Some(readings) = Self::decode_live_group(&message, pids, &mut seen)? {
                out.extend(readings);
            }
        }
        if out.is_empty() {
            return Err(ObdError::NoData);
        }
        Ok(out)
    }

    /// Reads one PID and returns every key it carries.
    pub fn read_pid_values(&mut self, pid: u8) -> Result<Vec<(String, f64)>> {
        let def = crate::pid::find(pid)
            .ok_or_else(|| ObdError::Parse(format!("PID {pid:02X} not in catalog")))?;
        let msgs = self.request(0x01, &[pid])?;
        let mut out = Vec::new();
        if def.support_mask == 0 {
            // Without headers the sender is unknown: prefer the first answer
            // that holds the whole value (a short one from another unit
            // must not hide the engine's).
            let data = msgs
                .iter()
                .map(|m| &m[2..])
                .find(|data| data.len() >= def.bytes)
                .unwrap_or(&msgs[0][2..]);
            Self::append_pid_values(pid, data, &mut out)?;
        } else {
            let mut complete = false;
            for data in msgs
                .iter()
                .map(|m| &m[2..])
                .filter(|data| data.len() >= def.bytes)
            {
                complete = true;
                let mut readings = Vec::new();
                Self::append_pid_values(pid, data, &mut readings)?;
                for (key, value) in readings {
                    if !out.iter().any(|(seen, _)| *seen == key) {
                        out.push((key, value));
                    }
                }
            }
            if !complete {
                return Err(ObdError::Parse(format!(
                    "PID {pid:02X}: incomplete response"
                )));
            }
        }
        if out.is_empty() {
            return Err(ObdError::NoData);
        }
        Ok(out)
    }

    fn append_pid_values(pid: u8, data: &[u8], out: &mut Vec<(String, f64)>) -> Result<()> {
        for def in crate::pid::defs_for(pid) {
            match def.decode_value(data) {
                Ok(reading) => out.push((def.key.to_owned(), reading.value)),
                Err(ObdError::NoData) => (),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Reads one live PID (mode 01).
    pub fn read_pid(&mut self, pid: u8) -> Result<PidValue> {
        let def = PIDS
            .iter()
            .find(|d| d.pid == pid)
            .ok_or_else(|| ObdError::Parse(format!("PID {pid:02X} not in catalog")))?;
        let msgs = self.request(0x01, &[pid])?;
        // Several units may answer: the first answer that decodes wins.
        let mut last = Err(ObdError::NoData);
        for m in &msgs {
            last = def.decode_value(&m[2..]);
            if last.is_ok() {
                break;
            }
        }
        last
    }

    /// Battery voltage measured by the adapter itself (`ATRV`).
    pub fn battery_voltage(&mut self) -> Result<f64> {
        let lines = self.command("ATRV")?;
        let text = lines.first().ok_or(ObdError::NoData)?;
        // A clone without ATRV answers "?" (or NO DATA): not a damaged answer.
        match text.trim() {
            "?" => return Err(ObdError::UnknownCommand),
            t if t.eq_ignore_ascii_case("NO DATA") => return Err(ObdError::NoData),
            _ => {}
        }
        text.trim()
            .trim_end_matches(['V', 'v'])
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .map_err(|_| ObdError::Parse(format!("ATRV: {text}")))
    }

    fn read_dtc_mode(&mut self, mode: u8) -> Result<Vec<Dtc>> {
        Ok(self.read_dtc_mode_answered(mode)?.unwrap_or_default())
    }

    /// The codes of one mode, or `None` when no unit answered (NO DATA).
    fn read_dtc_mode_answered(&mut self, mode: u8) -> Result<Option<Vec<Dtc>>> {
        match self.request(mode, &[]) {
            Ok(msgs) => {
                let can = self.info.is_can();
                let mut out = Vec::new();
                let mut answered = false;
                for m in msgs {
                    let data = &m[1..];
                    if can
                        && data
                            .first()
                            .is_none_or(|&count| 1 + usize::from(count) * 2 > data.len())
                        || !can && data.len() < 2
                    {
                        continue;
                    }
                    answered = true;
                    for d in decode_dtc_response(data, can) {
                        if !out.contains(&d) {
                            out.push(d);
                        }
                    }
                }
                Ok(answered.then_some(out))
            }
            Err(ObdError::NoData) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Stored (confirmed) trouble codes, mode 03.
    pub fn read_stored_dtcs(&mut self) -> Result<Vec<Dtc>> {
        self.read_dtc_mode(0x03)
    }

    pub fn read_stored_dtcs_checked(&mut self) -> Result<Option<Vec<Dtc>>> {
        self.read_dtc_mode_answered(0x03)
    }

    /// Pending trouble codes, mode 07. A unit that refuses the service has
    /// none to show: that must not hide the stored codes read with it.
    pub fn read_pending_dtcs(&mut self) -> Result<Vec<Dtc>> {
        Ok(self.read_pending_dtcs_checked()?.unwrap_or_default())
    }

    pub fn read_pending_dtcs_checked(&mut self) -> Result<Option<Vec<Dtc>>> {
        match self.read_dtc_mode_answered(0x07) {
            Err(ObdError::UnknownCommand | ObdError::NegativeResponse(_)) => Ok(None),
            r => r,
        }
    }

    /// Permanent trouble codes, mode 0A (not every car supports it).
    pub fn read_permanent_dtcs(&mut self) -> Result<Vec<Dtc>> {
        Ok(self.read_permanent_dtcs_checked()?.unwrap_or_default())
    }

    /// Like [`Self::read_permanent_dtcs`], but `None` when the car does not
    /// support mode 0A. A unit that supports it answers even with no codes
    /// (`4A 00`), so silence or a refusal means "not supported", which is
    /// not the same as "no permanent codes".
    pub fn read_permanent_dtcs_checked(&mut self) -> Result<Option<Vec<Dtc>>> {
        match self.read_dtc_mode_answered(0x0A) {
            Err(ObdError::UnknownCommand | ObdError::NegativeResponse(_)) => Ok(None),
            r => r,
        }
    }

    /// Clears trouble codes and turns the MIL off (mode 04).
    /// Clears trouble codes (mode 04), only with the engine stopped and the
    /// car standing still: refused with [`ObdError::Refused`]`("engine_running")`
    /// otherwise, or when the car does not say (see [`Self::engine_running`]).
    pub fn clear_dtcs(&mut self) -> Result<()> {
        // Bound both checks together, without shortening the wait for the clear itself.
        let deadline = self.command_deadline(Duration::from_secs(2))?;
        let previous = self.deadline.replace(deadline);
        let running = self.engine_running();
        self.deadline = previous;
        if running? {
            return Err(ObdError::Refused("engine_running"));
        }
        self.remaining(deadline)?;
        // Some units take seconds to erase: a short wait would report a
        // failure for a clear that did happen (and invite a second one).
        let wait = Duration::from_millis(self.config.command_timeout_ms.max(CLEAR_TIMEOUT_MS));
        let lines = clean_lines(&self.raw_command_before("04", wait, Some(deadline))?, "04");
        check_errors(&lines)?;
        let mut msgs = assemble_messages(&lines);
        // "Response pending" (7F 04 78): the unit is still erasing and will
        // answer by itself. Wait once more for the real answer.
        if msgs.iter().any(|m| m.starts_with(&[0x7F, 0x04, 0x78]))
            && !msgs.iter().any(|m| m.first() == Some(&0x44))
        {
            self.log(LogDirection::Info, "unit is still working, waiting");
            let deadline = self.command_deadline(wait)?;
            if let Ok(raw) = self.read_reply(deadline, None) {
                let more = clean_lines(&raw, "04");
                check_errors(&more)?;
                msgs.extend(assemble_messages(&more));
            }
        }
        // Done only when a unit confirms (0x44); a refusal or anything else
        // (a lone "OK", an echo) is not a confirmation.
        if msgs.iter().any(|m| m.first() == Some(&0x44)) {
            return Ok(());
        }
        match msgs.iter().rev().find(|m| m.len() >= 3 && m[0] == 0x7F) {
            Some(m) => Err(ObdError::NegativeResponse(m[2])),
            None => Err(ObdError::NoData),
        }
    }

    /// Checks RPM and speed on the spot. Any positive reading means the
    /// engine or vehicle is moving; confirming a stop requires both readings.
    pub fn engine_running(&mut self) -> Result<bool> {
        let rpm = match self.read_pid_max(0x0C) {
            Ok(v) => Some(v.value),
            Err(ObdError::NoData | ObdError::NegativeResponse(_)) => None,
            Err(e) => return Err(e),
        };
        if rpm.is_some_and(|r| r > 0.0) {
            return Ok(true);
        }
        let speed = match self.read_pid_max(0x0D) {
            Ok(v) if v.value > 0.0 => return Ok(true),
            Ok(v) => Some(v.value),
            Err(ObdError::NoData | ObdError::NegativeResponse(_)) => None,
            Err(e) => return Err(e),
        };
        if rpm == Some(0.0) && speed == Some(0.0) {
            Ok(false)
        } else {
            Err(ObdError::Refused("engine_unknown"))
        }
    }

    /// One PID as the highest value among all units that answer (the
    /// engine unit may not be the first to answer: a gearbox saying RPM 0
    /// must not hide an engine that turns).
    fn read_pid_max(&mut self, pid: u8) -> Result<PidValue> {
        let def = PIDS
            .iter()
            .find(|d| d.pid == pid)
            .ok_or_else(|| ObdError::Parse(format!("PID {pid:02X} not in catalog")))?;
        self.standard_addressing()?;
        self.restore_standard_headers()?;
        let cmd = format!("01{pid:02X}");
        let raw = self.raw_command(&cmd, Duration::from_millis(self.config.command_timeout_ms))?;
        let lines = clean_lines(&raw, &cmd);
        if lines.iter().any(|line| is_reset_banner(line)) {
            return Err(ObdError::AdapterReset);
        }
        check_errors(&lines)?;
        let messages = assemble_messages(&lines);
        if messages
            .iter()
            .any(|message| message.starts_with(&[0x7F, 0x01]))
        {
            return Err(ObdError::Refused("engine_unknown"));
        }
        let msgs = filter_responses(messages, 0x01, &[pid])?;
        let mut best: Option<PidValue> = None;
        let mut last_err = ObdError::NoData;
        for m in &msgs {
            match def.decode_value(&m[2..]) {
                Ok(value) => {
                    if best.as_ref().is_none_or(|b| value.value > b.value) {
                        best = Some(value);
                    }
                }
                Err(e) => last_err = e,
            }
        }
        best.ok_or(last_err)
    }

    /// Monitor status since DTCs cleared (mode 01 PID 01). With several
    /// units answering, the monitors come from the one that supports the
    /// most (the engine unit); the light is on when any unit says so, and
    /// the code count adds up every unit's own count.
    pub fn read_readiness(&mut self) -> Result<Readiness> {
        let msgs = self.request(0x01, &[0x01])?;
        let all: Vec<Readiness> = msgs
            .iter()
            .filter_map(|m| decode_readiness(&m[2..]).ok())
            .collect();
        let supported = |r: &Readiness| {
            r.monitors
                .iter()
                .filter(|m| m.state != MonitorState::NotSupported)
                .count()
        };
        let Some(best) = all.iter().max_by_key(|r| supported(r)) else {
            return decode_readiness(&msgs[0][2..]);
        };
        let mut out = best.clone();
        out.mil_on = all.iter().any(|r| r.mil_on);
        out.dtc_count = all
            .iter()
            .fold(0u8, |n, r| n.saturating_add(r.dtc_count))
            .min(127);
        Ok(out)
    }

    /// Mode 06: on-board test results (CAN vehicles only). Returns every
    /// record of every supported monitor; monitors that fail to answer are
    /// skipped.
    pub fn read_mode06(&mut self) -> Result<Vec<crate::mode06::TestResult>> {
        if !self.info.is_can() {
            return Err(ObdError::Parse(
                "mode 06 is only supported on CAN vehicles".into(),
            ));
        }
        let mut mids = Vec::new();
        let mut base = 0u8;
        loop {
            let msgs = match self.request(0x06, &[base]) {
                Ok(m) => m,
                // A clone that announced one more range than the car has:
                // keep the monitors already found.
                Err(ObdError::NoData | ObdError::NegativeResponse(_)) if !mids.is_empty() => break,
                Err(e) => return Err(e),
            };
            let mut more = false;
            for m in &msgs {
                if m.len() < 6 {
                    continue;
                }
                for mid in crate::pid::decode_supported(base, &m[2..6]) {
                    if mid.is_multiple_of(0x20) {
                        more |= mid == base.wrapping_add(0x20);
                    } else if !mids.contains(&mid) {
                        mids.push(mid);
                    }
                }
            }
            if !more || base >= 0xE0 {
                break;
            }
            base += 0x20;
        }
        mids.sort_unstable();
        let mut out = Vec::new();
        for mid in mids {
            match self.request(0x06, &[mid]) {
                Ok(msgs) => {
                    for m in msgs {
                        out.extend(crate::mode06::decode_records(&m[1..]));
                    }
                }
                Err(ObdError::NoData) | Err(ObdError::NegativeResponse(_)) => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    /// Mode 02 request for frame zero, answers tagged with the unit that sent
    /// them when the adapter can tell (CAN with headers). Other answers carry
    /// `None`. Only answers for frame zero and the asked PID are kept.
    fn freeze_answers(&mut self, pid: u8) -> Result<Vec<(Option<u32>, Vec<u8>)>> {
        let cmd = format!("02{pid:02X}00");
        if let Some(messages) = self.live_can_messages(&cmd, true)? {
            let all: Vec<Vec<u8>> = messages.iter().map(|(_, m)| m.clone()).collect();
            let kept: Vec<_> = messages
                .into_iter()
                .filter(|(_, m)| m.first() == Some(&0x42) && m.get(1) == Some(&pid))
                .filter(|(_, m)| m.get(2) == Some(&0))
                .map(|(id, m)| (Some(id), m))
                .collect();
            if kept.is_empty() {
                // Reuse the usual error: negative response or no data.
                filter_responses(all, 0x02, &[pid])?;
                return Err(ObdError::NoData);
            }
            return Ok(kept);
        }
        Ok(self
            .request(0x02, &[pid, 0x00])?
            .into_iter()
            .filter(|m| m.get(2) == Some(&0))
            .map(|m| (None, m))
            .collect())
    }

    /// The DTC that caused the freeze frame (mode 02 PID 02). Remembers which
    /// unit reported it: the measurements read afterwards must come from the
    /// same unit and the same frame (frame zero).
    pub fn read_freeze_frame_dtc(&mut self) -> Result<Option<Dtc>> {
        self.freeze_sender = None;
        let msgs = self.freeze_answers(0x02)?;
        // 42 02 00 HH LL, one per unit: the first unit holding a code wins.
        for (sender, m) in &msgs {
            if m.len() >= 5
                && let Some(dtc) = decode_dtc_response(&m[3..5], false).into_iter().next()
            {
                self.freeze_sender = *sender;
                return Ok(Some(dtc));
            }
        }
        Ok(None)
    }

    /// Answers of the unit that reported the freeze-frame code (any unit when
    /// the adapter cannot say who answered).
    fn freeze_data(&mut self, pid: u8) -> Result<Vec<Vec<u8>>> {
        let source = self.freeze_sender;
        let data: Vec<_> = self
            .freeze_answers(pid)?
            .into_iter()
            .filter(|(sender, _)| source.is_none() || *sender == source)
            .map(|(_, m)| m)
            .collect();
        if data.is_empty() {
            return Err(ObdError::NoData);
        }
        Ok(data)
    }

    /// Reads one PID from the freeze frame (mode 02, frame 0).
    pub fn read_freeze_frame_pid(&mut self, pid: u8) -> Result<PidValue> {
        let def = PIDS
            .iter()
            .find(|d| d.pid == pid)
            .ok_or_else(|| ObdError::Parse(format!("PID {pid:02X} not in catalog")))?;
        // 42 PID FRAME A B ..., from the unit of the code: the first that decodes.
        let mut last = Err(ObdError::NoData);
        for m in &self.freeze_data(pid)? {
            last = def.decode_value(m.get(3..).unwrap_or(&[]));
            if last.is_ok() {
                break;
            }
        }
        last
    }

    /// Supported identifiers announced by mode 02 (frame zero) or mode 09.
    /// A missing first bitmap is distinct from a valid, empty bitmap.
    fn diagnostic_ids(&mut self, mode: u8, frame: Option<u8>) -> Result<Option<Vec<u8>>> {
        let mut found = None::<Vec<u8>>;
        for base in (0..=0xE0u8).step_by(0x20) {
            let args = [base, frame.unwrap_or_default()];
            let messages = match self.request(mode, &args[..1 + usize::from(frame.is_some())]) {
                Ok(messages) => messages,
                Err(
                    ObdError::NoData | ObdError::UnknownCommand | ObdError::NegativeResponse(_),
                ) => break,
                Err(err) => return Err(err),
            };
            let offset = 2 + usize::from(frame.is_some());
            let mut more = false;
            for message in messages {
                if frame.is_some_and(|index| message.get(2) != Some(&index)) {
                    continue;
                }
                if let Some(bitmap) = message.get(offset..offset + 4) {
                    let ids = found.get_or_insert_with(Vec::new);
                    for id in decode_supported(base, bitmap) {
                        if id.is_multiple_of(0x20) {
                            more = true;
                        } else if !ids.contains(&id) {
                            ids.push(id);
                        }
                    }
                }
            }
            if !more {
                break;
            }
        }
        Ok(found)
    }

    /// All catalogued fields with a valid value in the stored frame.
    pub fn read_freeze_frame_values(&mut self, legacy_pids: &[u8]) -> Result<Vec<(String, f64)>> {
        let pids = self.diagnostic_ids(0x02, Some(0))?;
        let mut values = Vec::new();
        for &pid in pids.as_deref().unwrap_or(legacy_pids) {
            if pid == 0x02 || !PIDS.iter().any(|field| field.pid == pid) {
                continue;
            }
            let messages = match self.freeze_data(pid) {
                Ok(messages) => messages,
                Err(
                    ObdError::NoData | ObdError::NegativeResponse(_) | ObdError::UnknownCommand,
                ) => continue,
                Err(err) => return Err(err),
            };
            let data: Vec<_> = messages
                .iter()
                .filter_map(|message| message.get(3..))
                .collect();
            for field in PIDS.iter().filter(|field| field.pid == pid) {
                if let Some(value) = data.iter().find_map(|bytes| field.decode_value(bytes).ok()) {
                    values.push((field.key.to_owned(), value.value));
                }
            }
        }
        Ok(values)
    }

    /// Mode 09 items that the vehicle reports. String items use the same
    /// transport decoding as vehicle identity. Other items retain their bytes.
    pub fn read_vehicle_items(&mut self) -> Result<Vec<(u8, String)>> {
        let ids = self.diagnostic_ids(0x09, None)?;
        let mut out = Vec::new();
        for &id in ids.as_deref().unwrap_or(&[0x02, 0x04, 0x0A]) {
            let messages = match self.request(0x09, &[id]) {
                Ok(messages) => messages,
                Err(
                    ObdError::NoData | ObdError::NegativeResponse(_) | ObdError::UnknownCommand,
                ) => continue,
                Err(err) => return Err(err),
            };
            let value = if matches!(id, 0x02 | 0x04 | 0x0A) {
                assemble_mode09_string(&messages, self.info.is_can())
            } else {
                let records: Vec<_> = messages
                    .iter()
                    .filter_map(|m| m.get(2..))
                    .filter(|m| !m.is_empty())
                    .map(|record| {
                        record
                            .iter()
                            .map(|byte| format!("{byte:02X}"))
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .collect();
                (!records.is_empty()).then(|| records.join(" / "))
            };
            if let Some(value) = value {
                out.push((id, value));
            }
        }
        Ok(out)
    }

    pub fn read_vin(&mut self) -> Option<String> {
        let can = self.info.is_can();
        let messages = self.request(0x09, &[0x02]).ok()?;
        if can {
            messages.iter().find_map(|message| {
                assemble_mode09_string(std::slice::from_ref(message), true)
                    .filter(|vin| crate::vin::valid_vehicle_vin(vin))
            })
        } else {
            assemble_mode09_string(&messages, false)
                .filter(|vin| crate::vin::valid_vehicle_vin(vin))
        }
    }

    /// VIN, calibration ID and ECU name (mode 09). Missing items stay `None`.
    pub fn read_vehicle_identity(&mut self) -> VehicleIdentity {
        if self.info.is_can() && !self.live_headers_unsupported {
            let identity = self.read_headed_identity();
            if self.restore_standard_headers().is_ok()
                && let Some(identity) = identity
            {
                if is_engine_sender(identity.ecu_address.unwrap_or(0))
                    || identity.ecu_name.as_deref().is_some_and(is_engine_name)
                {
                    self.engine_sender = identity.ecu_address;
                }
                return identity;
            }
        }
        let can = self.info.is_can();
        let read = |me: &mut Self, pid: u8| -> Option<String> {
            me.request(0x09, &[pid])
                .ok()
                .and_then(|m| assemble_mode09_string(&m, can))
        };
        // First data byte of a mode 01 answer (`41 PID A`).
        let byte = |me: &mut Self, pid: u8| -> Option<u8> {
            let msgs = me.request(0x01, &[pid]).ok()?;
            msgs.iter().find_map(|m| m.get(2).copied())
        };
        let probe_locations = self.info.pid_support(0x13, "oxygen_sensor_locations") != Some(false);
        VehicleIdentity {
            vin: self.read_vin(),
            calibration_id: read(self, 0x04),
            ecu_name: read(self, 0x0A),
            ecu_address: None,
            obd_standard: byte(self, 0x1C),
            fuel_type: byte(self, 0x51),
            oxygen_sensor_locations: if probe_locations {
                byte(self, 0x13).map(oxygen_sensor_locations)
            } else {
                None
            },
        }
    }

    fn read_headed_identity(&mut self) -> Option<VehicleIdentity> {
        let probe_locations = self.info.pid_support(0x13, "oxygen_sensor_locations") != Some(false);
        let mut read = |mode: u8, pid: u8| {
            self.live_can_messages(&format!("{mode:02X}{pid:02X}"), true)
                .ok()
                .flatten()
                .unwrap_or_default()
                .into_iter()
                .filter(|(_, data)| data.starts_with(&[mode + 0x40, pid]) && data.len() > 2)
                .collect::<Vec<_>>()
        };
        let names = read(9, 0x0A);
        let calibrations = read(9, 0x04);
        let vins = read(9, 0x02);
        let senders = names.iter().chain(&calibrations).chain(&vins);
        let preferred = senders
            .clone()
            .map(|(id, _)| *id)
            .find(|id| is_engine_sender(*id))
            .or_else(|| {
                names.iter().find_map(|(id, bytes)| {
                    let name = assemble_mode09_string(std::slice::from_ref(bytes), true)?;
                    is_engine_name(&name).then_some(*id)
                })
            })
            .or_else(|| senders.map(|(id, _)| *id).min())?;
        let vin_for = |candidate| {
            vins.iter()
                .filter(|(id, _)| *id == candidate)
                .find_map(|(_, bytes)| {
                    assemble_mode09_string(std::slice::from_ref(bytes), true)
                        .filter(|vin| crate::vin::valid_vehicle_vin(vin))
                })
        };
        let sender = if vin_for(preferred).is_some() {
            preferred
        } else {
            vins.iter()
                .map(|(id, _)| *id)
                .find(|id| vin_for(*id).is_some())
                .unwrap_or(preferred)
        };
        let vin = vin_for(sender);
        let from_sender = |messages: Vec<(u32, Vec<u8>)>| {
            messages
                .into_iter()
                .filter(|(id, _)| *id == sender)
                .map(|(_, m)| m)
                .collect::<Vec<_>>()
        };
        let calibration_id = assemble_mode09_string(&from_sender(calibrations), true);
        let ecu_name = assemble_mode09_string(&from_sender(names), true);
        let mut byte = |pid| {
            from_sender(read(1, pid))
                .first()
                .and_then(|m| m.get(2).copied())
        };
        Some(VehicleIdentity {
            vin,
            calibration_id,
            ecu_name,
            ecu_address: Some(sender),
            obd_standard: byte(0x1C),
            fuel_type: byte(0x51),
            oxygen_sensor_locations: if probe_locations {
                byte(0x13).map(oxygen_sensor_locations)
            } else {
                None
            },
        })
    }

    pub fn transport_description(&self) -> String {
        self.transport.describe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembered_protocol_accepts_only_one_real_protocol() {
        assert_eq!(remembered_protocol("7").as_deref(), Some("7"));
        assert_eq!(remembered_protocol(" a6 ").as_deref(), Some("6"));
        assert_eq!(remembered_protocol("C").as_deref(), Some("C"));
        for none in ["", "0", "A0", "D", "67", "?", "ATZ"] {
            assert_eq!(remembered_protocol(none), None, "{none:?}");
        }
    }

    #[test]
    fn protocol_number_from_atdp_when_atdpn_fails() {
        assert!(is_protocol_number("A6"));
        assert!(is_protocol_number("3"));
        assert!(!is_protocol_number("?"));
        assert!(!is_protocol_number("AUTO, ISO 15765-4"));
        assert_eq!(
            protocol_from_description("AUTO, ISO 15765-4 (CAN 11/500)"),
            Some("6")
        );
        assert_eq!(
            protocol_from_description("ISO 15765-4 (CAN 29/500)"),
            Some("7")
        );
        assert_eq!(
            protocol_from_description("ISO 15765-4 (CAN 11/250)"),
            Some("8")
        );
        assert_eq!(
            protocol_from_description("ISO 14230-4 (KWP FAST)"),
            Some("5")
        );
        assert_eq!(protocol_from_description("ISO 9141-2"), Some("3"));
        assert_eq!(protocol_from_description("?"), None);
    }
}
