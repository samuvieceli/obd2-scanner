//! Unusual and hostile adapter behaviour: a link that dies in the middle of
//! an answer, random bytes, late answers, clones that refuse or skip
//! commands, a swapped car, cut long answers and cancellation. None of it
//! may crash the program or put a wrong value on screen.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use obd_core::ObdError;
use obd_core::elm327::{Elm327, ElmConfig};
use obd_core::transport::Transport;
use obd_core::transport::scripted::ScriptedTransport;

fn fast_config() -> ElmConfig {
    ElmConfig {
        command_timeout_ms: 300,
        reset_timeout_ms: 500,
        search_timeout_ms: 500,
        ..Default::default()
    }
}

/// Adapter setup answered the usual way.
fn set_up(t: ScriptedTransport) -> ScriptedTransport {
    t.expect("ATZ", "\r\rELM327 v1.5\r\r>")
        .expect("ATE0", "OK\r\r>")
        .expect("ATL0", "OK\r\r>")
        .expect("ATS1", "OK\r\r>")
        .expect("ATH0", "OK\r\r>")
        .expect("ATAT1", "OK\r\r>")
        .expect("ATI", "ELM327 v1.5\r\r>")
        .expect("ATSP0", "OK\r\r>")
}

/// What one read of [`Stream`] gives.
enum Step {
    Bytes(Vec<u8>),
    Fail(std::io::ErrorKind),
}

/// Ignores what is written and plays the reads in order (then silence).
struct Stream(VecDeque<Step>);

impl Transport for Stream {
    fn write_all(&mut self, _: &[u8]) -> obd_core::Result<()> {
        Ok(())
    }
    fn read(&mut self, buf: &mut [u8], _: Duration) -> obd_core::Result<usize> {
        match self.0.pop_front() {
            Some(Step::Bytes(bytes)) => {
                buf[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            }
            Some(Step::Fail(kind)) => Err(std::io::Error::from(kind).into()),
            None => Ok(0),
        }
    }
    // The stale-input flush would eat the scripted reads.
    fn clear_input(&mut self) -> obd_core::Result<()> {
        Ok(())
    }
    fn describe(&self) -> String {
        "stream".into()
    }
}

#[test]
fn adapter_vanishing_in_the_middle_of_an_answer_is_a_lost_link() {
    let steps = [
        Step::Bytes(b"41 0C 1A".to_vec()),
        Step::Fail(std::io::ErrorKind::BrokenPipe),
    ];
    let mut elm = Elm327::new(Box::new(Stream(steps.into())), fast_config());
    assert!(matches!(elm.read_pid(0x0C), Err(ObdError::Io(_))));
    assert!(elm.link_lost());
}

#[test]
fn random_bytes_ending_with_a_prompt_are_not_data() {
    let steps = [Step::Bytes(vec![0xFF, 0xFE, 0x80, 0x00, b'Z', b'\r', b'>'])];
    let mut elm = Elm327::new(Box::new(Stream(steps.into())), fast_config());
    // The garbage is answered with "no data", never with a made-up value.
    assert!(matches!(elm.read_pid(0x0C), Err(ObdError::NoData)));
    assert!(!elm.link_lost());
}

#[test]
fn a_late_answer_of_the_previous_request_is_not_taken_for_the_next_one() {
    // 010C is answered only after the wait: the old "41 0C 1A F8" arrives
    // while the adapter is being checked and must not become the value.
    let t = ScriptedTransport::new()
        .expect("010C", "")
        .expect("ATI", "41 0C 1A F8\r\r>ELM327 v1.5\r\r>")
        .expect("010C", "41 0C 0F A0\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert_eq!(elm.read_pid(0x0C).unwrap().value, 1000.0);
}

#[test]
fn echo_left_on_with_headers_still_reads_live_values() {
    let t = ScriptedTransport::new()
        .expect("ATH1", "ATH1\rOK\r\r>")
        .expect("010C", "010C\r7E8 04 41 0C 0F A0\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.info.protocol_number = "A6".into();
    let got = elm.read_live_pids(&[0x0C]).unwrap();
    assert_eq!(got, [("rpm".to_owned(), 1000.0, Some(0x7E8))]);
}

#[test]
fn ignition_off_answers_end_the_search_with_the_first_error() {
    for (answer, expected) in [
        ("SEARCHING...\rUNABLE TO CONNECT\r\r>", "unable"),
        ("NO DATA\r\r>", "no data"),
        ("BUS INIT: ...ERROR\r\r>", "bus"),
        ("CAN ERROR\r\r>", "bus"),
    ] {
        // Every protocol tried one by one is refused ("?"): the search ends
        // and the adapter is put back on automatic search.
        let t = set_up(ScriptedTransport::new()).expect("0100", answer);
        let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut elm = Elm327::new(Box::new(Spy(t, sent.clone())), fast_config());
        elm.setup_adapter().unwrap();
        let error = elm.connect_vehicle().unwrap_err();
        let kind = match error {
            ObdError::UnableToConnect => "unable",
            ObdError::NoData => "no data",
            ObdError::Bus(_) => "bus",
            other => panic!("{answer}: {other:?}"),
        };
        assert_eq!(kind, expected, "{answer}");
        assert!(!elm.link_lost());
        assert_eq!(sent.lock().unwrap().last().unwrap(), "ATSP0", "{answer}");
    }
}

#[test]
fn clone_refusing_atdpn_and_headers_still_reads() {
    let t = set_up(ScriptedTransport::new())
        .expect("0100", "41 00 98 18 00 01\r\r>")
        .expect("ATDPN", "?\r\r>")
        .expect("ATDP", "AUTO, ISO 15765-4 (CAN 11/500)\r\r>")
        .expect("ATH1", "?\r\r>")
        .expect("010C", "41 0C 0F A0\r\r>")
        .expect("010C", "41 0C 1F 40\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.initialize().unwrap();
    // The protocol number comes from the ATDP text.
    assert!(elm.info.is_can());
    let got = elm.read_live_pids(&[0x0C]).unwrap();
    assert_eq!(got, [("rpm".to_owned(), 1000.0, None)]);
    // Headers are not asked again on every reading.
    let got = elm.read_live_pids(&[0x0C]).unwrap();
    assert_eq!(got, [("rpm".to_owned(), 2000.0, None)]);
}

#[test]
fn clone_answering_atz_without_banner_or_ok_still_sets_up() {
    let t = ScriptedTransport::new()
        .expect("ATI", "OBDII v1.5\r>")
        .expect("ATZ", "\r\r>")
        .expect("ATE0", "\r>")
        .expect("ATL0", ">")
        .expect("ATS1", "OK\r>")
        .expect("ATH0", "OK\r>")
        .expect("ATAT1", "OK\r>")
        .expect("ATI", "OBDII v1.5\r>")
        .expect("ATSP0", "OK\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.setup_adapter().unwrap();
    assert_eq!(elm.info.version, "OBDII v1.5");
    assert!(elm.info.likely_clone);
}

#[test]
fn buffer_full_twice_is_a_bus_error_and_the_next_request_works() {
    let t = ScriptedTransport::new()
        .expect("010D", "41 0D 3\rBUFFER FULL\r\r>")
        .expect("010D", "BUFFER FULL\r\r>")
        .expect("010D", "41 0D 32\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert!(matches!(elm.read_pid(0x0D), Err(ObdError::Bus(_))));
    assert_eq!(elm.read_pid(0x0D).unwrap().value, 50.0);
}

#[test]
fn the_longest_iso_tp_answer_is_put_together() {
    // 0xFFF bytes: frame numbers wrap many times; the answer stays far
    // below the 64 KB limit.
    let mut reply = String::from("FFF\r0: 49 0A 01 41 42 43\r");
    let mut left = 0xFFF - 6;
    let mut index = 1u8;
    while left > 0 {
        let n = left.min(7);
        reply.push_str(&format!(
            "{:X}: {}\r",
            index & 0x0F,
            ["45"; 7][..n].join(" ")
        ));
        left -= n;
        index = index.wrapping_add(1);
    }
    reply.push_str("\r>");
    let t = ScriptedTransport::new().expect("090A", &reply);
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.info.protocol_number = "6".into();
    let msgs = elm.request(0x09, &[0x0A]).unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].len(), 0xFFF);
}

#[test]
fn a_cut_long_answer_gives_no_vin() {
    // Frame 2 of the VIN never arrived.
    let t = ScriptedTransport::new().expect(
        "0902",
        "014\r0: 49 02 01 31 47 31\r1: 4A 43 35 34 34 34 52\r\r>",
    );
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.info.protocol_number = "6".into();
    assert_eq!(elm.read_vin(), None);
    // With headers on: the last frame is missing too.
    let t = ScriptedTransport::new()
        .expect("ATH1", "OK\r>")
        .expect(
            "090A",
            "7E8 10 17 49 0A 01 45 43 4D\r7E8 21 00 2D 45 6E 67 69 6E\r>",
        )
        .expect("0904", "NO DATA\r>")
        .expect("0902", "NO DATA\r>")
        .expect("ATH0", "OK\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.info.protocol_number = "6".into();
    let identity = elm.read_vehicle_identity();
    assert_eq!(identity.ecu_name, None);
    assert_eq!(identity.vin, None);
}

/// Sets the cancel flag on the first read, as the Stop button would.
struct CancelOnRead(ScriptedTransport, Arc<AtomicBool>);

impl Transport for CancelOnRead {
    fn write_all(&mut self, data: &[u8]) -> obd_core::Result<()> {
        self.0.write_all(data)
    }
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> obd_core::Result<usize> {
        self.1.store(true, Ordering::Relaxed);
        self.0.read(buf, timeout)
    }
    fn clear_input(&mut self) -> obd_core::Result<()> {
        Ok(())
    }
    fn describe(&self) -> String {
        "cancel".into()
    }
}

#[test]
fn cancelling_a_request_is_not_a_lost_link_and_the_next_one_is_checked_first() {
    let cancel = Arc::new(AtomicBool::new(false));
    let t = ScriptedTransport::new()
        .expect("010C", "41 0C 1A")
        .expect("ATI", " F8\r\r>ELM327 v1.5\r\r>")
        .expect("010C", "41 0C 0F A0\r\r>");
    let mut elm = Elm327::new(Box::new(CancelOnRead(t, cancel.clone())), fast_config());
    elm.set_cancellation(cancel.clone());
    assert!(matches!(elm.read_pid(0x0C), Err(ObdError::NotConnected)));
    assert!(!elm.link_lost());
    // A new reading after the stop: the rest of the old answer is skipped.
    let flag = Arc::new(AtomicBool::new(false));
    elm.set_cancellation(flag);
    cancel.store(false, Ordering::Relaxed);
    // CancelOnRead still sets the old flag, which no longer matters.
    assert_eq!(elm.read_pid(0x0C).unwrap().value, 1000.0);
}

#[test]
fn another_car_on_reconnection_replaces_what_was_known() {
    // CAN car first, then a K-line car (ISO 9141) on the same adapter.
    let t = ScriptedTransport::new()
        .expect("0100", "41 00 98 18 00 01\r\r>")
        .expect("ATDPN", "A6\r\r>")
        .expect("ATDP", "AUTO, ISO 15765-4 (CAN 11/500)\r\r>")
        .expect("0100", "41 00 80 00 00 00\r\r>")
        .expect("ATDPN", "A3\r\r>")
        .expect("ATDP", "AUTO, ISO 9141-2\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.connect_vehicle().unwrap();
    assert!(elm.info.is_can());
    assert!(elm.info.supported_pids.contains(&0x0C));
    elm.reconnect_vehicle().unwrap();
    assert!(!elm.info.is_can());
    assert_eq!(elm.info.protocol, "AUTO, ISO 9141-2");
    assert_eq!(elm.info.supported_pids, [0x01]);
}

/// Passes everything to a scripted adapter and keeps a copy of the commands.
struct Spy(ScriptedTransport, Arc<std::sync::Mutex<Vec<String>>>);

impl Transport for Spy {
    fn write_all(&mut self, data: &[u8]) -> obd_core::Result<()> {
        self.1
            .lock()
            .unwrap()
            .push(String::from_utf8_lossy(data).trim().to_string());
        self.0.write_all(data)
    }
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> obd_core::Result<usize> {
        self.0.read(buf, timeout)
    }
    fn describe(&self) -> String {
        self.0.describe()
    }
}

/// Answers every command with a random reply built from pieces adapters
/// really send, sometimes cut, sometimes without the prompt.
struct Noise {
    seed: u64,
    out: VecDeque<u8>,
}

impl Noise {
    fn next(&mut self) -> u64 {
        // xorshift64: deterministic, so a failure can be replayed.
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        self.seed
    }
}

const PIECES: [&str; 26] = [
    "41 ",
    "0C ",
    "1A ",
    "F8 ",
    "00 ",
    "FF ",
    "7E8 ",
    "7E9 ",
    "10 ",
    "21 ",
    "22 ",
    "03 ",
    "06 ",
    "0: ",
    "1: ",
    "014",
    "NO DATA",
    "?",
    "OK",
    "SEARCHING...",
    "BUS INIT: ...",
    "7F 01 12 ",
    "STOPPED",
    "ELM327 v1.5",
    "49 02 01 ",
    "\r",
];

impl Transport for Noise {
    fn write_all(&mut self, _: &[u8]) -> obd_core::Result<()> {
        let pieces = self.next() % 24;
        for _ in 0..pieces {
            let roll = self.next();
            if roll.is_multiple_of(11) {
                self.out.push_back((roll >> 8) as u8);
            } else {
                let piece = PIECES[(roll >> 8) as usize % PIECES.len()];
                self.out.extend(piece.bytes());
            }
        }
        if !self.next().is_multiple_of(10) {
            self.out.extend(b"\r\r>");
        }
        Ok(())
    }
    fn read(&mut self, buf: &mut [u8], _: Duration) -> obd_core::Result<usize> {
        if self.out.is_empty() {
            std::thread::sleep(Duration::from_millis(1));
            return Ok(0);
        }
        let n = (self.next() % 40 + 1) as usize;
        let n = n.min(buf.len()).min(self.out.len());
        for (slot, byte) in buf.iter_mut().zip(self.out.drain(..n)) {
            *slot = byte;
        }
        Ok(n)
    }
    fn clear_input(&mut self) -> obd_core::Result<()> {
        self.out.clear();
        Ok(())
    }
    fn describe(&self) -> String {
        "noise".into()
    }
}

#[test]
fn random_answers_never_crash_any_reading() {
    let config = ElmConfig {
        command_timeout_ms: 5,
        reset_timeout_ms: 5,
        search_timeout_ms: 5,
        // Automatic search would add the slow one-by-one protocol tries.
        protocol: "6".into(),
        ..Default::default()
    };
    for seed in 1..=12u64 {
        let noise = Noise {
            seed: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
            out: VecDeque::new(),
        };
        let mut elm = Elm327::new(Box::new(noise), config.clone());
        let _ = elm.initialize();
        elm.info.protocol_number = ["A6", "3", "", "7"][seed as usize % 4].into();
        let _ = elm.read_pid(0x0C);
        let _ = elm.read_live_pids(&[0x0C, 0x0D, 0x05]);
        let _ = elm.read_pids_multi(&[0x0C, 0x0D]);
        let _ = elm.read_stored_dtcs();
        let _ = elm.read_pending_dtcs();
        let _ = elm.read_permanent_dtcs();
        let _ = elm.read_readiness();
        let _ = elm.read_mode06();
        let _ = elm.read_freeze_frame_dtc();
        let _ = elm.read_freeze_frame_values(&[0x0C, 0x05]);
        let _ = elm.read_vehicle_items();
        let _ = elm.read_vehicle_identity();
        let _ = elm.battery_voltage();
        let _ = elm.engine_running();
        let _ = obd_core::ecu_scan::scan_ecus(&mut elm);
        let _ =
            obd_core::optimize::apply(&mut elm, obd_core::optimize::LinkOptimization::OPTIMIZED);
        let _ = elm.read_live_pids(&[0x0C, 0x0D]);
        let _ = elm.read_manufacturer(
            &obd_core::elm327::Addressing {
                header: "7E0".into(),
                receive: "7E8".into(),
                flow_control: true,
            },
            0x22,
            &[0xF1, 0x90],
        );
        let _ = elm.reconfigure();
        elm.finish_live_reading();
    }
}

// ----- Error paths of manufacturer addressing and the unit scan -----

fn spied(t: ScriptedTransport) -> (Elm327, Arc<std::sync::Mutex<Vec<String>>>) {
    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut elm = Elm327::new(Box::new(Spy(t, log.clone())), fast_config());
    elm.info.protocol_number = "6".into();
    (elm, log)
}

fn engine_unit() -> obd_core::elm327::Addressing {
    obd_core::elm327::Addressing {
        header: "7E0".into(),
        receive: "7E8".into(),
        flow_control: false,
    }
}

#[test]
fn clone_refusing_the_default_address_is_reset_before_the_next_request() {
    // After a manufacturer read the clone refuses ATCRA (no filter). The
    // engine address must not stay on: the adapter is reset and the car
    // checked again before the next ordinary request goes out.
    let t = ScriptedTransport::new()
        .expect("ATSH7E0", "OK\r\r>")
        .expect("ATCRA7E8", "OK\r\r>")
        .expect("22F190", "62 F1 90 41\r\r>")
        .expect("ATSH7DF", "OK\r\r>")
        .expect("ATCRA", "?\r\r>")
        .expect("ATZ", "\r\rELM327 v1.5\r\r>")
        .expect("ATE0", "OK\r\r>")
        .expect("ATL0", "OK\r\r>")
        .expect("ATS1", "OK\r\r>")
        .expect("ATH0", "OK\r\r>")
        .expect("ATAT1", "OK\r\r>")
        .expect("ATI", "ELM327 v1.5\r\r>")
        .expect("ATSP6", "OK\r\r>")
        .expect("0100", "41 00 00 10 00 00\r\r>")
        .expect("ATDPN", "6\r\r>")
        .expect("ATDP", "ISO 15765-4 (CAN 11/500)\r\r>")
        .expect("010C", "41 0C 0F A0\r\r>");
    let (mut elm, log) = spied(t);
    assert_eq!(
        elm.read_manufacturer(&engine_unit(), 0x22, &[0xF1, 0x90])
            .unwrap(),
        [0x41]
    );
    assert_eq!(elm.read_pid(0x0C).unwrap().value, 1000.0);
    let sent = log.lock().unwrap().clone();
    let reset = sent.iter().position(|c| c == "ATZ").expect("adapter reset");
    let reading = sent.iter().rposition(|c| c == "010C").unwrap();
    assert!(reset < reading, "reset before the request: {sent:?}");
}

#[test]
fn an_address_change_failing_midway_is_undone_before_the_next_request() {
    // The clone takes the header but refuses the receive filter: the read
    // fails and the next ordinary request first puts back 7DF without filter.
    let t = ScriptedTransport::new()
        .expect("ATSH7E0", "OK\r\r>")
        .expect("ATCRA7E8", "?\r\r>")
        .expect("ATSH7DF", "OK\r\r>")
        .expect("ATCRA", "OK\r\r>")
        .expect("010C", "41 0C 0F A0\r\r>");
    let (mut elm, log) = spied(t);
    assert!(
        elm.read_manufacturer(&engine_unit(), 0x22, &[0xF1, 0x90])
            .is_err()
    );
    assert_eq!(elm.read_pid(0x0C).unwrap().value, 1000.0);
    let sent = log.lock().unwrap().clone();
    assert_eq!(
        sent[sent.len() - 3..],
        ["ATSH7DF", "ATCRA", "010C"],
        "{sent:?}"
    );
}

/// Dies (link lost) when `fatal` is written.
struct DiesOn(ScriptedTransport, &'static str);

impl Transport for DiesOn {
    fn write_all(&mut self, data: &[u8]) -> obd_core::Result<()> {
        if String::from_utf8_lossy(data).trim() == self.1 {
            return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe).into());
        }
        self.0.write_all(data)
    }
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> obd_core::Result<usize> {
        self.0.read(buf, timeout)
    }
    fn describe(&self) -> String {
        "dies".into()
    }
}

#[test]
fn a_unit_scan_cut_midway_is_a_lost_link_not_a_partial_list() {
    // Two units answer; the adapter vanishes while the second is selected.
    let t = ScriptedTransport::new()
        .expect("ATH1", "OK\r\r>")
        .expect(
            "0100",
            "7E8 06 41 00 BE 1F A8 13\r7E9 06 41 00 98 18 00 01\r\r>",
        )
        .expect("ATH0", "OK\r\r>")
        .expect("ATSH7E0", "OK\r\r>")
        .expect("ATCRA7E8", "OK\r\r>")
        .expect("090A", "NO DATA\r\r>")
        .expect("0902", "NO DATA\r\r>")
        .expect("22F190", "NO DATA\r\r>")
        .expect("ATSH7DF", "OK\r\r>")
        .expect("ATCRA", "OK\r\r>");
    let mut elm = Elm327::new(Box::new(DiesOn(t, "ATSH7E1")), fast_config());
    elm.info.protocol_number = "6".into();
    let started = std::time::Instant::now();
    assert!(matches!(
        obd_core::ecu_scan::scan_ecus(&mut elm),
        Err(ObdError::Io(_))
    ));
    assert!(elm.link_lost());
    // Gives up at once instead of waiting on a dead adapter.
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_clone_that_never_sends_the_prompt_still_reads_complete_lines() {
    // No ">" ever: complete lines are used once the wait ends, and the next
    // request first checks the adapter (ATI), also without ">".
    let t = ScriptedTransport::new()
        .expect("010C", "41 0C 0F A0\r\r")
        .expect("ATI", "ELM327 v1.5\r\r")
        .expect("010D", "41 0D 32\r\r");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert_eq!(elm.read_pid(0x0C).unwrap().value, 1000.0);
    assert_eq!(elm.read_pid(0x0D).unwrap().value, 50.0);
    assert!(!elm.link_lost());
}

#[test]
fn a_cut_answer_without_the_prompt_gives_no_value() {
    // The line stops in the middle and ">" never comes: no made-up value,
    // no lost link, and the wait stays bounded.
    let t = ScriptedTransport::new()
        .expect("010C", "41 0C 1A")
        .expect("ATI", "ELM327 v1.5\r\r")
        .expect("010C", "41 0C 1A");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    let started = std::time::Instant::now();
    assert!(matches!(elm.read_pid(0x0C), Err(ObdError::Timeout)));
    assert!(!elm.link_lost());
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn commands_from_outside_the_core_pass_the_read_only_filter_first() {
    // Clearing codes, a write service or a write to the adapter's memory is
    // refused before anything goes out; a read goes out normalized.
    let (mut elm, log) = spied(ScriptedTransport::new().expect("010C", "41 0C 0F A0\r\r>"));
    for blocked in ["04", "2E F1 90 00", "ATPP 0C SV 19", "ATWM01"] {
        assert!(
            matches!(
                elm.raw_command(blocked, Duration::from_millis(300)),
                Err(ObdError::Refused(_))
            ),
            "{blocked}"
        );
        assert!(
            matches!(elm.checked_command(blocked), Err(ObdError::Refused(_))),
            "{blocked}"
        );
    }
    assert!(log.lock().unwrap().is_empty());
    assert_eq!(
        elm.checked_command("01 0c").unwrap(),
        vec!["41 0C 0F A0".to_string()]
    );
    assert_eq!(log.lock().unwrap().as_slice(), ["010C"]);
}
