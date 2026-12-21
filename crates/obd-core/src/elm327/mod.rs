//! ELM327 protocol driver, written to survive cheap clones.
//!
//! Strategy:
//! * Generous, configurable timeouts (a clone may take 1-3 s to answer `ATZ`).
//! * Never rely on `OK` or on echo being off; [`crate::response`] cleans both.
//! * Commands that a clone does not support (`?`) are skipped during setup.
//! * A raw traffic log callback feeds the AT terminal in the UI.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::dtc::{Dtc, decode_dtc_response};
use crate::optimize::{self, LinkOptimization};
use crate::pid::{PIDS, PidValue, decode_supported};
use crate::readiness::{MonitorState, Readiness, decode_readiness};
use crate::response::{
    assemble_can_with_senders, assemble_messages, check_errors, clean_lines, filter_responses,
    has_interleaved_frames,
};
use crate::safety::CheckedCommand;
use crate::transport::Transport;
use crate::vin::assemble_mode09_string;
use crate::{ObdError, Result};

mod addressing;
mod codes;
pub use codes::{DtcQuality, DtcRead};
mod discovery;
mod identity;
mod live;
mod route;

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

/// Start-up text of an ELM327-compatible adapter (or `LV RESET`): seen in the
/// middle of a session it means the adapter rebooted, e.g. during cranking.
fn is_reset_banner(line: &str) -> bool {
    crate::response::is_reset_banner(line)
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
    /// Engine route (see [`Elm327::set_live_route`]): live mode 01 requests
    /// and that unit's manufacturer requests share one physical address, so
    /// the adapter does not switch addresses every polling cycle.
    live_route: Option<Addressing>,
    /// Route named by the car's data, waiting for a manufacturer answer
    /// through it before it is used.
    route_wanted: Option<Addressing>,
    /// Address commands of the route that failed.
    route_strikes: u8,
    /// The adapter refused the route's address commands: not tried again.
    route_refused: bool,
    /// The live request being read goes through the route.
    route_now: bool,
    /// Live routing verdicts and when to retry inconclusive comparisons.
    route_checked: HashMap<Vec<u8>, route::GroupCheck>,
    /// Manufacturer requests (service + identifier) seen answered in one
    /// CAN frame through the route: they may get the response-count digit.
    maker_digit_checked: HashSet<Vec<u8>>,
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
            live_route: None,
            route_wanted: None,
            route_strikes: 0,
            route_refused: false,
            route_now: false,
            route_checked: HashMap::new(),
            maker_digit_checked: HashSet::new(),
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
        self.maker_digit_checked.clear();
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
        let r = self.raw_unchecked("ATRV", Duration::from_millis(1_500));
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

    /// Sends a command from outside the core (the AT terminal, tools, tests)
    /// and returns the raw text up to the `>` prompt. It must pass the
    /// read-only filter ([`CheckedCommand`]): one that would write to the car
    /// or the adapter's memory is refused before it leaves the program.
    pub fn raw_command(&mut self, cmd: &str, timeout: Duration) -> Result<String> {
        let checked = CheckedCommand::new(cmd).map_err(|b| ObdError::Refused(b.code()))?;
        self.send_checked(&checked, timeout)
    }

    /// Sends a command that already passed the read-only filter.
    /// Demo-only commands (`ATSIM...`) are refused on any non-Demo transport.
    /// Any manual command that may alter adapter setup invalidates cached
    /// addressing, header, route and optimization state even if it fails.
    pub fn send_checked(&mut self, cmd: &CheckedCommand, timeout: Duration) -> Result<String> {
        if cmd.is_demo_only() && !self.info.transport.starts_with("Demo") {
            return Err(ObdError::Refused(crate::safety::Blocked::Unknown.code()));
        }
        let changes_setup = crate::safety::changes_adapter_setup(cmd.as_str());
        let reply = self.raw_unchecked(cmd.as_str(), timeout);
        if changes_setup {
            self.invalidate_setup_cache();
        }
        reply
    }

    fn after_reset(&mut self) {
        self.addressing = None;
        self.addressing_ready = true;
        self.restore_headers = false;
        self.live_route = None;
        self.clear_route_state();
        self.engine_sender = None;
        self.freeze_sender = None;
        self.live_headers_unsupported = false;
        if !self.optimization.is_standard() {
            self.optimization_event = Some(crate::optimize::reason::FALLBACK);
        }
        self.drop_optimization_to_standard();
    }
    fn invalidate_setup_cache(&mut self) {
        self.addressing = None;
        self.addressing_ready = false;
        self.restore_headers = true;
        self.live_route = None;
        self.clear_route_state();
        self.drop_optimization_to_standard();
    }

    /// Sends a command of the core itself, without the filter: only the
    /// core's own setup and requests may use it (never text from outside).
    pub(crate) fn raw_unchecked(&mut self, cmd: &str, timeout: Duration) -> Result<String> {
        self.raw_command_before(cmd, timeout, None, || true)
    }

    fn raw_command_before(
        &mut self,
        cmd: &str,
        timeout: Duration,
        write_before: Option<Instant>,
        mut current: impl FnMut() -> bool,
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
            self.write_if_current(probe, sync_deadline, &mut current)?;
            let confirmation = self.read_reply(sync_deadline, Some(probe))?;
            if confirmation.ends_with('>') {
                self.needs_sync = false;
            }
            if cmd.eq_ignore_ascii_case(probe) {
                return Ok(confirmation);
            }
        }
        let deadline = self.command_deadline(timeout)?;
        let r = self.transport.clear_input();
        self.io(r)?;
        self.write_if_current(
            cmd,
            write_before.map_or(deadline, |limit| deadline.min(limit)),
            current,
        )?;
        let reply = self.read_reply(deadline, None)?;
        let normalized: String = cmd
            .bytes()
            .filter(|&b| b != b' ')
            .map(|b| b.to_ascii_uppercase() as char)
            .collect();
        if !matches!(normalized.as_str(), "ATI" | "ATZ")
            && clean_lines(&reply, cmd)
                .iter()
                .any(|line| is_reset_banner(line))
        {
            // An unexpected adapter reboot drops temporary ATSH/ATCRA addressing,
            // headers and active optimization (while preserving `wanted_optimization`
            // so callers can reapply it after recovery).
            self.after_reset();
        }
        Ok(reply)
    }

    fn command_deadline(&self, timeout: Duration) -> Result<Instant> {
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or(ObdError::Timeout)?;
        Ok(self.deadline.map_or(deadline, |limit| deadline.min(limit)))
    }

    fn write_command(&mut self, cmd: &str, deadline: Instant) -> Result<()> {
        self.write_if_current(cmd, deadline, || true)
    }

    fn write_if_current(
        &mut self,
        cmd: &str,
        deadline: Instant,
        mut current: impl FnMut() -> bool,
    ) -> Result<()> {
        self.remaining(deadline)?;
        if !current() {
            return Err(ObdError::NotConnected);
        }
        let bytes = format!("{cmd}\r");
        self.log(LogDirection::Tx, cmd);
        // Logging and checking ownership may block. Recheck cancellation and
        // the age of the proof at the actual transport boundary.
        if !current() {
            return Err(ObdError::NotConnected);
        }
        let remaining = self.remaining(deadline)?;
        self.needs_sync = true;
        self.reply_tail.clear();
        self.last_was_identity = cmd
            .bytes()
            .filter(|&byte| byte != b' ')
            .map(|byte| byte.to_ascii_uppercase())
            .eq(*b"ATI");
        let r = self
            .transport
            .write_all_with_timeout(bytes.as_bytes(), remaining);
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
                if cmd == "ATZ" && upper == "OK" {
                    return true;
                }
                crate::response::is_adapter_banner(line)
                    || (!self.info.version.is_empty()
                        && line.eq_ignore_ascii_case(&self.info.version))
            })
    }

    /// Sends a command of the core itself and returns the cleaned response
    /// lines (no filter: never text from outside the core).
    pub(crate) fn command(&mut self, cmd: &str) -> Result<Vec<String>> {
        let t = Duration::from_millis(self.config.command_timeout_ms);
        let raw = self.raw_unchecked(cmd, t)?;
        Ok(clean_lines(&raw, cmd))
    }

    /// Sends a command from outside the core through the read-only filter
    /// and returns the cleaned response lines.
    pub fn checked_command(&mut self, cmd: &str) -> Result<Vec<String>> {
        let checked = CheckedCommand::new(cmd).map_err(|b| ObdError::Refused(b.code()))?;
        let t = Duration::from_millis(self.config.command_timeout_ms);
        let raw = self.send_checked(&checked, t)?;
        Ok(clean_lines(&raw, checked.as_str()))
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
            Ok(lines) => {
                if lines.iter().any(|l| is_reset_banner(l)) {
                    return Err(ObdError::AdapterReset);
                }
                !lines.iter().any(|l| l.trim() == "?")
            }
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

    #[test]
    fn matches_probe_accepts_ok_for_atz_and_rejects_unrelated_lines() {
        let elm = Elm327::new(
            Box::new(crate::transport::scripted::ScriptedTransport::new()),
            ElmConfig::default(),
        );
        assert!(elm.matches_probe("ATZ", b"OK\r>"));
        assert!(elm.matches_probe("ATZ", b"ELM327 v1.5\r>"));
        assert!(elm.matches_probe("ATZ", b"STN2120 v5.6.5\r>"));
        assert!(elm.matches_probe("ATI", b"OBDLink MX+\r>"));
        assert!(elm.matches_probe("ATI", b"vLinker FS\r>"));
        assert!(!elm.matches_probe("ATZ", b"41 0C 0F A0\r>"));
        assert!(!elm.matches_probe("ATI", b"ELEMENT\r>"));
        assert!(!elm.matches_probe("ATI", b"STONE\r>"));
        assert!(!elm.matches_probe("ATI", b"VLINKED\r>"));
        // "OK" must not satisfy an ATI probe (would accept a stale OK from another AT command).
        assert!(!elm.matches_probe("ATI", b"OK\r>"));
    }

    #[test]
    fn setup_and_restore_accept_stn_and_obdlink_banners_on_atz() {
        use crate::transport::scripted::ScriptedTransport;

        let cfg = ElmConfig {
            command_timeout_ms: 100,
            reset_timeout_ms: 500,
            search_timeout_ms: 100,
            ..Default::default()
        };
        let t = ScriptedTransport::new()
            .expect("ATI", "STN2120 v5.6.5\r>")
            .expect("ATZ", "STN2120 v5.6.5\r>")
            .expect("ATE0", "OK\r>")
            .expect("ATL0", "OK\r>")
            .expect("ATS1", "OK\r>")
            .expect("ATH0", "OK\r>")
            .expect("ATAT1", "OK\r>")
            .expect("ATI", "?\r>")
            .expect("ATSP0", "OK\r>")
            .expect("ATD", "OK\r>")
            .expect("ATZ", "OBDLink MX+\r>");
        let mut elm = Elm327::new(Box::new(t), cfg);
        elm.setup_adapter().unwrap();
        assert_eq!(elm.info.version, "STN2120 v5.6.5");
        elm.restore_tool_defaults().unwrap();
    }

    #[test]
    fn needs_sync_stays_true_until_prompt_is_received() {
        use crate::transport::scripted::ScriptedTransport;

        let cfg = ElmConfig {
            command_timeout_ms: 80,
            reset_timeout_ms: 100,
            search_timeout_ms: 100,
            ..Default::default()
        };
        // First command returns complete line without '>': needs_sync stays true.
        // Next command is ATI (same as sync probe) and ALSO omits '>': needs_sync MUST stay true!
        // Third command sends ATI probe with '>': needs_sync clears to false.
        let t = ScriptedTransport::new()
            .expect("010C", "41 0C 0F A0\r\r")
            .expect("ATI", "ELM327 v1.5\r\r")
            .expect("ATI", "ELM327 v1.5\r>")
            .expect("010D", "41 0D 32\r>");
        let mut elm = Elm327::new(Box::new(t), cfg);
        assert_eq!(elm.read_pid(0x0C).unwrap().value, 1000.0);
        assert!(elm.needs_sync);
        let _ = elm.raw_command("ATI", Duration::from_millis(80)).unwrap();
        assert!(elm.needs_sync, "needs_sync must remain true without '>'");
        assert_eq!(elm.read_pid(0x0D).unwrap().value, 50.0);
        assert!(!elm.needs_sync);
    }

    #[test]
    fn restore_tool_defaults_accepts_ok_atz_without_timeout_when_unsynced() {
        use crate::transport::scripted::ScriptedTransport;

        let cfg = ElmConfig {
            command_timeout_ms: 100,
            reset_timeout_ms: 5_000,
            search_timeout_ms: 100,
            ..Default::default()
        };
        let t = ScriptedTransport::new()
            .expect("ATD", "OK\r")
            .expect("ATZ", "OK\r>");
        let mut elm = Elm327::new(Box::new(t), cfg);
        let started = Instant::now();
        elm.restore_tool_defaults().unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "ATZ returning OK must not hit the 5 s reset timeout"
        );
    }

    #[test]
    fn restore_after_manual_header_from_broadcast() {
        use crate::transport::scripted::ScriptedTransport;
        let mut t = ScriptedTransport::new();
        for cmd in ["ATSH7E0", "ATH0", "ATSH7DF", "ATCRA", "ATFCSM0"] {
            t = t.expect(cmd, "OK\r>");
        }
        let mut elm = Elm327::new(Box::new(t), ElmConfig::default());
        elm.raw_command("ATSH7E0", Duration::from_millis(100))
            .unwrap();
        elm.finish_live_reading();
        assert!(elm.addressing_ready && !elm.restore_headers);
    }
    #[test]
    fn send_checked_invalidates_setup_cache_only_for_setup_commands() {
        use crate::transport::scripted::ScriptedTransport;

        let t = ScriptedTransport::new()
            .expect("ATRV", "12.5V\r>")
            .expect("ATH1", "OK\r>")
            .expect("010C", "41 0C 0F A0\r>");
        let mut elm = Elm327::new(Box::new(t), ElmConfig::default());
        elm.addressing = Some(Addressing {
            header: "7E0".into(),
            receive: "7E8".into(),
            flow_control: false,
        });
        elm.addressing_ready = true;
        elm.restore_headers = true;
        elm.live_route = Some(Addressing {
            header: "7E0".into(),
            receive: "7E8".into(),
            flow_control: false,
        });
        elm.set_wanted_optimization(LinkOptimization::OPTIMIZED);
        elm.set_optimization(LinkOptimization::OPTIMIZED);
        elm.mark_digit_checked(&[0x0C], 0x7E8);

        // Read-only manual command keeps cached setup intact.
        let _ = elm.raw_command("ATRV", Duration::from_millis(100)).unwrap();
        assert!(elm.live_route.is_some());
        assert_eq!(elm.optimization(), LinkOptimization::OPTIMIZED);
        assert!(!elm.digit_checked.is_empty());

        // Setup-changing manual command clears cached adapter state while keeping wanted profile.
        let _ = elm.raw_command("ATH1", Duration::from_millis(100)).unwrap();
        assert!(elm.addressing.is_none());
        assert!(!elm.addressing_ready);
        assert!(elm.restore_headers);
        assert!(elm.live_route.is_none());
        assert!(elm.digit_checked.is_empty());
        assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
        assert_eq!(elm.wanted_optimization(), LinkOptimization::OPTIMIZED);

        // Internal core command does not trigger manual setup invalidation.
        elm.set_optimization(LinkOptimization::SHORT_GROUPS);
        let _ = elm
            .raw_unchecked("010C", Duration::from_millis(100))
            .unwrap();
        assert_eq!(elm.optimization(), LinkOptimization::SHORT_GROUPS);
    }

    #[test]
    fn write_if_current_skips_tx_log_when_already_stale() {
        use crate::transport::scripted::ScriptedTransport;
        use std::sync::atomic::{AtomicBool, Ordering};

        let t = ScriptedTransport::new();
        let mut elm = Elm327::new(Box::new(t), ElmConfig::default());
        let tx_logged = Arc::new(AtomicBool::new(false));
        let flag = tx_logged.clone();
        elm.set_logger(Box::new(move |dir, _| {
            if dir == LogDirection::Tx {
                flag.store(true, Ordering::SeqCst);
            }
        }));
        let err = elm
            .write_if_current("04", Instant::now() + Duration::from_secs(1), || false)
            .unwrap_err();
        assert!(matches!(err, ObdError::NotConnected));
        assert!(
            !tx_logged.load(Ordering::SeqCst),
            "stale command must not log Tx"
        );
    }
}
