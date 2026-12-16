//! Connection profile (faster live readings) against the simulator and
//! scripted adapters: the digit is used only where it is safe, and anything
//! wrong goes back to the standard behaviour.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use obd_core::elm327::{Elm327, ElmConfig, LogDirection};
use obd_core::optimize::{self, LinkOptimization, LinkTestMode, reason};
use obd_core::simulator::{Simulator, SimulatorOptions};
use obd_core::transport::Transport;
use obd_core::transport::scripted::ScriptedTransport;
use std::sync::atomic::AtomicBool;

fn fast_config() -> ElmConfig {
    ElmConfig {
        command_timeout_ms: 300,
        reset_timeout_ms: 500,
        search_timeout_ms: 500,
        ..Default::default()
    }
}

/// Connected demo car plus the list of commands sent from now on.
fn demo(opts: SimulatorOptions) -> (Elm327, Arc<Mutex<Vec<String>>>) {
    let mut elm = Elm327::new(Box::new(Simulator::new(opts)), fast_config());
    elm.initialize().expect("initialize");
    let sent = Arc::new(Mutex::new(Vec::new()));
    let log = sent.clone();
    elm.set_logger(Box::new(move |direction, text| {
        if direction == LogDirection::Tx {
            log.lock().unwrap().push(text.to_owned());
        }
    }));
    (elm, sent)
}

fn taken(sent: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    std::mem::take(&mut *sent.lock().unwrap())
}

#[test]
fn without_a_profile_requests_stay_as_they_were() {
    let (mut elm, sent) = demo(SimulatorOptions::default());
    for _ in 0..3 {
        elm.read_live_pids(&[0x0C, 0x0D]).unwrap();
    }
    let sent = taken(&sent);
    assert!(sent.iter().all(|c| !c.ends_with("0D1")), "{sent:?}");
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
}

#[test]
fn checked_profile_adds_the_digit_only_to_single_frame_groups() {
    let (mut elm, sent) = demo(SimulatorOptions::default());
    let status = optimize::apply(&mut elm, LinkOptimization::OPTIMIZED).unwrap();
    assert_eq!(status.reason, None);
    assert_eq!(status.active, LinkOptimization::OPTIMIZED);
    taken(&sent);

    // A new group is asked plainly once, then with the digit.
    for _ in 0..3 {
        let got = elm.read_live_pids(&[0x05, 0x04]).unwrap();
        assert_eq!(got.len(), 2);
    }
    assert_eq!(
        taken(&sent),
        ["0105 04", "0105041", "0105041"].map(|c| c.replace(' ', ""))
    );

    // Six PIDs do not fit one frame: never the digit (it would cut them).
    for _ in 0..2 {
        let got = elm
            .read_live_pids(&[0x0C, 0x0D, 0x05, 0x04, 0x11, 0x0B])
            .unwrap();
        assert_eq!(got.len(), 6);
    }
    assert!(taken(&sent).iter().all(|c| c == "010C0D0504110B"));
    assert_eq!(elm.take_optimization_event(), None);
}

#[test]
fn simulator_cuts_a_multi_frame_answer_with_the_digit() {
    // What the real test showed: 6 PIDs + digit 1 loses most of the answer.
    let (mut elm, _) = demo(SimulatorOptions::default());
    let cut = elm
        .raw_command("010C0D0504110B1", Duration::from_millis(300))
        .unwrap();
    let whole = elm
        .raw_command("010C0D0504110B", Duration::from_millis(300))
        .unwrap();
    let frames = |text: &str| text.split(['\r', '\n']).filter(|l| l.contains(':')).count();
    assert!(frames(&cut) < frames(&whole), "{cut:?} / {whole:?}");
}

#[test]
fn adapter_that_refuses_the_digit_stays_standard() {
    for opts in [
        SimulatorOptions {
            refuse_response_count: true,
            ..Default::default()
        },
        SimulatorOptions {
            quirky: true,
            ..Default::default()
        },
    ] {
        let (mut elm, _) = demo(opts);
        let status = optimize::apply(&mut elm, LinkOptimization::OPTIMIZED).unwrap();
        assert_eq!(status.active, LinkOptimization::STANDARD);
        assert!(status.reason.is_some());
        // Reading goes on as before.
        assert_eq!(elm.read_live_pids(&[0x0C, 0x0D]).unwrap().len(), 2);
    }
}

fn can_adapter(t: ScriptedTransport) -> Elm327 {
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.info.protocol_number = "6".into();
    elm.info.supported_pids = vec![0x0C, 0x0D];
    elm
}

const BOTH: &str = "7E8 06 41 0C 0F A0 0D 32\r\r>";

#[test]
fn two_units_answering_keep_the_standard_mode() {
    let t = ScriptedTransport::new()
        .expect("ATH1", "OK\r>")
        .expect("010C0D", "7E8 06 41 0C 0F A0 0D 32\r7E9 03 41 0D 32\r\r>");
    let mut elm = can_adapter(t);
    let status = optimize::apply(&mut elm, LinkOptimization::OPTIMIZED).unwrap();
    assert_eq!(status.reason, Some(reason::SEVERAL_UNITS));
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
}

#[test]
fn a_cut_check_answer_keeps_the_standard_mode() {
    let t = ScriptedTransport::new()
        .expect("ATH1", "OK\r>")
        .expect("010C0D", BOTH)
        .expect("010C0D", BOTH)
        .expect("010C0D1", "7E8 10 08 41 0C 0F A0 0D 32\r\r>");
    let mut elm = can_adapter(t);
    let status = optimize::apply(&mut elm, LinkOptimization::OPTIMIZED).unwrap();
    assert_eq!(status.reason, Some(reason::CHECK_FAILED));
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
}

#[test]
fn a_valid_plain_reply_from_two_units_turns_the_profile_off() {
    let mut script = ScriptedTransport::new()
        .expect("ATH1", "OK\r>")
        .expect("010C0D", BOTH)
        .expect("010C0D", BOTH);
    for _ in 0..5 {
        script = script.expect("010C0D1", BOTH);
    }
    let mut elm = can_adapter(
        script
            .expect("010C0D1", "7E8 04 41 0C 0F A0\r\r>")
            .expect("010C0D", "7E8 04 41 0C 0F A0\r7E9 03 41 0D 32\r\r>"),
    );
    assert_eq!(
        optimize::apply(&mut elm, LinkOptimization::OPTIMIZED)
            .unwrap()
            .active,
        LinkOptimization::OPTIMIZED
    );
    let got = elm.read_live_pids(&[0x0C, 0x0D]).unwrap();
    assert_eq!(got.len(), 2);
    assert_ne!(got[0].2, got[1].2);
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
    assert_eq!(elm.take_optimization_event(), Some(reason::FALLBACK));
}

#[test]
fn response_count_can_be_validated_with_a_single_supported_pid() {
    const SPEED: &str = "7E8 03 41 0D 32\r\r>";
    for multi_pid in [true, false] {
        let mut script = ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("010D", SPEED)
            .expect("010D", SPEED);
        for _ in 0..6 {
            script = script.expect("010D1", SPEED);
        }
        let mut elm = can_adapter(script);
        elm.info.supported_pids = vec![0x0D];
        elm.config.multi_pid = multi_pid;
        assert_eq!(
            optimize::apply(&mut elm, LinkOptimization::RESPONSE_COUNT)
                .unwrap()
                .active,
            LinkOptimization::RESPONSE_COUNT
        );
        assert_eq!(elm.read_live_pids(&[0x0D]).unwrap().len(), 1);
        assert_eq!(elm.take_optimization_event(), None);
    }
}

#[test]
fn repeated_bad_digit_answers_turn_the_profile_off_while_reading() {
    let mut t = ScriptedTransport::new()
        .expect("ATH1", "OK\r>")
        .expect("010C0D", BOTH)
        .expect("010C0D", BOTH);
    for _ in 0..5 {
        t = t.expect("010C0D1", BOTH);
    }
    // Later: a late answer from another unit instead of the one asked.
    for _ in 0..3 {
        t = t
            .expect("010C0D1", "7E9 03 41 0D 32\r\r>")
            .expect("010C0D", BOTH);
    }
    let mut elm = can_adapter(t);
    assert_eq!(
        optimize::apply(&mut elm, LinkOptimization::OPTIMIZED)
            .unwrap()
            .reason,
        None
    );
    for round in 0..3 {
        // Every reading still comes back complete, from the plain request.
        let got = elm.read_live_pids(&[0x0C, 0x0D]).unwrap();
        assert_eq!(got.len(), 2, "round {round}");
    }
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
    assert_eq!(elm.take_optimization_event(), Some(reason::FALLBACK));
    assert_eq!(elm.take_optimization_event(), None);
    // The wanted profile is remembered for the next connection check.
    assert_eq!(elm.wanted_optimization(), LinkOptimization::OPTIMIZED);
}

#[test]
fn link_test_measures_both_ways_and_puts_the_profile_back() {
    let (mut elm, _) = demo(SimulatorOptions::default());
    let report = optimize::run_link_test(&mut elm, Duration::from_millis(400)).unwrap();
    assert!(report.standard.requests > 0);
    let optimized = report.optimized.expect("optimized rounds ran");
    assert!(optimized.requests > 0);
    assert_eq!(optimized.failures, 0);
    assert!(report.gain_percent.is_some());
    assert_eq!(report.reason, None);
    // Nothing wanted before the test: nothing active after it.
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
}

#[test]
fn link_test_with_a_refusing_adapter_recommends_the_standard_mode() {
    let (mut elm, _) = demo(SimulatorOptions {
        refuse_response_count: true,
        ..Default::default()
    });
    let report = optimize::run_link_test(&mut elm, Duration::from_millis(200)).unwrap();
    assert_eq!(report.recommended, LinkOptimization::STANDARD);
    assert!(report.optimized.is_none());
    assert_eq!(report.reason, Some(reason::REFUSED));
}

#[test]
fn cancelled_link_test_stops_and_puts_the_asked_profile_back() {
    use std::sync::atomic::AtomicBool;
    let (mut elm, _) = demo(SimulatorOptions::default());
    // The person asked for the standard mode before the test.
    optimize::apply(&mut elm, LinkOptimization::STANDARD).unwrap();
    let cancel = AtomicBool::new(true);
    let started = std::time::Instant::now();
    let err = optimize::run_link_test_cancellable(&mut elm, Duration::from_secs(40), &cancel)
        .unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(matches!(
        err,
        obd_core::ObdError::Refused(optimize::CANCELLED)
    ));
    assert_eq!(elm.wanted_optimization(), LinkOptimization::STANDARD);
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
}

#[test]
fn link_test_that_loses_the_link_keeps_the_profile_asked_for() {
    let (mut elm, _) = demo(SimulatorOptions::default());
    optimize::apply(&mut elm, LinkOptimization::STANDARD).unwrap();
    elm.close();
    let result = optimize::run_link_test(&mut elm, Duration::from_millis(200));
    assert!(result.is_err());
    assert_eq!(elm.wanted_optimization(), LinkOptimization::STANDARD);
}

#[derive(Clone, Copy)]
enum Situation {
    Waiting,
    TwoUnits,
    Intermittent,
    Drop,
}

/// Adds timing and fault behavior around the same ELM simulator used by the app.
struct BenchmarkAdapter {
    simulator: Simulator,
    situation: Situation,
    next: Option<&'static [u8]>,
    digit_requests: u32,
}

impl Transport for BenchmarkAdapter {
    fn write_all(&mut self, data: &[u8]) -> obd_core::Result<()> {
        let command = std::str::from_utf8(data).unwrap().trim();
        if command.starts_with("01") && command.len() % 2 == 1 {
            self.digit_requests += 1;
            if matches!(self.situation, Situation::Drop) && self.digit_requests >= 8 {
                return Err(std::io::Error::from(std::io::ErrorKind::ConnectionAborted).into());
            }
            if matches!(self.situation, Situation::Intermittent)
                && self.digit_requests.is_multiple_of(7)
            {
                self.next = Some(b"NO DATA\r>");
                return Ok(());
            }
        } else if command.starts_with("01") && command != "0100" {
            std::thread::sleep(Duration::from_millis(8));
        }
        if matches!(self.situation, Situation::TwoUnits) && command == "010C0D" {
            self.next = Some(b"7E8 06 41 0C 0F A0 0D 32\r7E9 03 41 0D 32\r>");
            return Ok(());
        }
        self.simulator.write_all(data)
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> obd_core::Result<usize> {
        if let Some(reply) = self.next.take() {
            let len = buf.len().min(reply.len());
            buf[..len].copy_from_slice(&reply[..len]);
            self.next = (!reply[len..].is_empty()).then_some(&reply[len..]);
            return Ok(len);
        }
        self.simulator.read(buf, timeout)
    }

    fn clear_input(&mut self) -> obd_core::Result<()> {
        self.next = None;
        self.simulator.clear_input()
    }

    fn describe(&self) -> String {
        "Benchmark simulator".into()
    }
}

fn benchmark(situation: Situation) -> Elm327 {
    let adapter = BenchmarkAdapter {
        simulator: Simulator::new(SimulatorOptions::default()),
        situation,
        next: None,
        digit_requests: 0,
    };
    let mut elm = Elm327::new(Box::new(adapter), fast_config());
    elm.initialize().unwrap();
    elm
}

fn complete(elm: &mut Elm327) -> optimize::LinkTestReport {
    optimize::run_link_test_mode(
        elm,
        LinkTestMode::Complete,
        Duration::from_millis(3600),
        &AtomicBool::new(false),
    )
    .unwrap()
}

#[test]
fn complete_simulates_fast_mixed_and_wide_loads_with_a_slow_adapter() {
    let mut elm = benchmark(Situation::Waiting);
    let report = complete(&mut elm);
    assert_eq!(
        report.scenarios.iter().map(|s| s.name).collect::<Vec<_>>(),
        ["fast", "mixed", "wide"]
    );
    for scenario in &report.scenarios {
        assert_eq!(scenario.candidates.len(), 4);
        assert!(
            scenario.candidates.iter().all(|c| c.round.requests >= 4),
            "{scenario:?}"
        );
        assert!(
            scenario
                .candidates
                .iter()
                .all(|c| c.round.p95_ms >= c.round.median_ms)
        );
    }
    assert!(report.recommended.response_count, "{report:?}");
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
}

#[test]
fn complete_rejects_the_digit_when_two_units_respond() {
    let mut elm = benchmark(Situation::TwoUnits);
    let report = complete(&mut elm);
    assert!(
        report
            .scenarios
            .iter()
            .all(|s| s.candidates[2].reason == Some(reason::SEVERAL_UNITS))
    );
    assert!(!report.recommended.response_count);
}

#[test]
fn complete_counts_recovered_intermittent_failures() {
    let mut elm = benchmark(Situation::Intermittent);
    let report = complete(&mut elm);
    assert!(
        report
            .scenarios
            .iter()
            .flat_map(|s| &s.candidates)
            .any(|c| c.rule.response_count && c.round.failures > 0)
    );
    assert!(!report.recommended.response_count);
}

#[test]
fn complete_rejects_a_refusing_clone_and_preserves_a_previous_profile_on_cancel() {
    let (mut elm, sent) = demo(SimulatorOptions {
        refuse_response_count: true,
        ..Default::default()
    });
    optimize::apply(&mut elm, LinkOptimization::SHORT_GROUPS).unwrap();
    let report = complete(&mut elm);
    assert!(
        report
            .scenarios
            .iter()
            .all(|s| s.candidates[3].reason == Some(reason::REFUSED))
    );
    assert!(!report.recommended.response_count);
    taken(&sent);
    let stopped = optimize::run_link_test_mode(
        &mut elm,
        LinkTestMode::Complete,
        Duration::from_secs(72),
        &AtomicBool::new(true),
    );
    assert!(matches!(
        stopped,
        Err(obd_core::ObdError::Refused(optimize::CANCELLED))
    ));
    assert!(taken(&sent).is_empty());
    assert_eq!(elm.optimization(), LinkOptimization::SHORT_GROUPS);
}

#[test]
fn complete_aborts_when_the_adapter_drops_in_an_optimized_round() {
    let mut elm = benchmark(Situation::Drop);
    let result = optimize::run_link_test_mode(
        &mut elm,
        LinkTestMode::Complete,
        Duration::from_millis(3600),
        &AtomicBool::new(false),
    );
    assert!(result.is_err());
    assert!(elm.link_lost());
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
    assert_eq!(elm.wanted_optimization(), LinkOptimization::STANDARD);
}

#[test]
fn short_groups_are_validated_and_turn_off_after_repeated_missing_answers() {
    let mut script = ScriptedTransport::new()
        .expect("ATH1", "OK\r>")
        .expect("010C0D", BOTH);
    // The car answers, but the group comes back cut: the group is the problem.
    for _ in 0..3 {
        script = script.expect("010C0D", "7E8 04 41 0C 0F A0\r\r>");
    }
    let mut elm = can_adapter(script);
    assert_eq!(
        optimize::apply(&mut elm, LinkOptimization::SHORT_GROUPS)
            .unwrap()
            .active,
        LinkOptimization::SHORT_GROUPS
    );
    for _ in 0..3 {
        assert_eq!(elm.read_live_pids(&[0x0C, 0x0D]).unwrap().len(), 1);
    }
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
    assert_eq!(elm.take_optimization_event(), Some(reason::FALLBACK));
}

#[test]
fn short_groups_stay_on_when_the_ignition_is_turned_off() {
    let mut script = ScriptedTransport::new()
        .expect("ATH1", "OK\r>")
        .expect("010C0D", BOTH);
    // Ignition off or a start: the car is silent, the group did nothing wrong
    // (a silent request may be asked twice, hence the spare answers).
    for _ in 0..8 {
        script = script.expect("010C0D", "NO DATA\r\r>");
    }
    for _ in 0..8 {
        script = script.expect("010C0D", "CAN ERROR\r\r>");
    }
    let mut elm = can_adapter(script);
    assert_eq!(
        optimize::apply(&mut elm, LinkOptimization::SHORT_GROUPS)
            .unwrap()
            .active,
        LinkOptimization::SHORT_GROUPS
    );
    for _ in 0..8 {
        let got = elm.read_live_pids(&[0x0C, 0x0D]);
        assert!(got.as_ref().map_or(true, |v| v.is_empty()), "{got:?}");
    }
    assert_eq!(elm.optimization(), LinkOptimization::SHORT_GROUPS);
    assert_eq!(elm.take_optimization_event(), None);
}

#[test]
fn partial_plain_reply_from_two_units_turns_the_profile_off() {
    let mut script = ScriptedTransport::new()
        .expect("ATH1", "OK\r>")
        .expect("010C0D", BOTH)
        .expect("010C0D", BOTH);
    for _ in 0..5 {
        script = script.expect("010C0D1", BOTH);
    }
    let mut elm = can_adapter(
        script
            .expect("010C0D1", "7E9 03 41 0D 32\r\r>")
            .expect("010C0D", "7E8 04 41 0C 0F A0\r7E9 03 7F 01 12\r\r>"),
    );
    assert_eq!(
        optimize::apply(&mut elm, LinkOptimization::OPTIMIZED)
            .unwrap()
            .active,
        LinkOptimization::OPTIMIZED
    );
    let got = elm.read_live_pids(&[0x0C, 0x0D]).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
    assert_eq!(elm.take_optimization_event(), Some(reason::FALLBACK));
}

#[test]
fn f10_prechecks_and_link_test_propagate_fatal_errors_without_reconfiguring_dead_link() {
    use obd_core::error::ObdError;

    // 1. Short-group pre-check propagates AdapterReset instead of returning CHECK_FAILED.
    let mut elm = can_adapter(
        ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("010C0D", "ELM327 v1.5\r>"),
    );
    let err = optimize::apply(&mut elm, LinkOptimization::SHORT_GROUPS).unwrap_err();
    assert!(matches!(err, ObdError::AdapterReset), "got {err:?}");
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
    assert_eq!(elm.wanted_optimization(), LinkOptimization::SHORT_GROUPS);

    // 2. Digit pre-check propagates AdapterReset during plain check AND during digit check.
    let mut elm = can_adapter(
        ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("010C0D", "LV RESET\r>"),
    );
    let err = optimize::apply(&mut elm, LinkOptimization::OPTIMIZED).unwrap_err();
    assert!(matches!(err, ObdError::AdapterReset), "got {err:?}");

    let mut elm = can_adapter(
        ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("010C0D", BOTH)
            .expect("010C0D", BOTH)
            .expect("010C0D1", "ELM327 v1.5\r>"),
    );
    let err = optimize::apply(&mut elm, LinkOptimization::OPTIMIZED).unwrap_err();
    assert!(matches!(err, ObdError::AdapterReset), "got {err:?}");

    // 3. Transport disconnect (Connection / NotConnected) propagates and never sends commands once link_lost.
    struct DropAfterHeaders(bool);
    impl Transport for DropAfterHeaders {
        fn write_all(&mut self, data: &[u8]) -> obd_core::Result<()> {
            if std::str::from_utf8(data).unwrap_or("").trim() == "ATH1" {
                self.0 = true;
                return Ok(());
            }
            Err(ObdError::Connection("dropped".into()))
        }
        fn read(&mut self, buf: &mut [u8], _: Duration) -> obd_core::Result<usize> {
            if self.0 {
                self.0 = false;
                let msg = b"OK\r>";
                buf[..msg.len()].copy_from_slice(msg);
                return Ok(msg.len());
            }
            Err(ObdError::Connection("dropped".into()))
        }
        fn describe(&self) -> String {
            "drop-after-headers".into()
        }
    }
    let mut elm = Elm327::new(Box::new(DropAfterHeaders(false)), fast_config());
    elm.info.protocol_number = "6".into();
    elm.info.supported_pids = vec![0x0C, 0x0D];
    let err = optimize::apply(&mut elm, LinkOptimization::SHORT_GROUPS).unwrap_err();
    assert!(matches!(err, ObdError::Connection(_)), "got {err:?}");
    assert!(elm.link_lost());
    assert!(matches!(
        optimize::apply(&mut elm, LinkOptimization::OPTIMIZED),
        Err(ObdError::NotConnected)
    ));

    // 4. Basic and complete link tests abort on fatal pre-check error without reconfiguring dead link.
    let mut elm = can_adapter(
        ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("010C0D", BOTH)
            .expect("010C0D", "ELM327 v1.5\r>"),
    );
    let err = optimize::run_link_test(&mut elm, Duration::from_millis(10)).unwrap_err();
    assert!(
        matches!(
            err,
            ObdError::AdapterReset | ObdError::Connection(_) | ObdError::NotConnected
        ),
        "got {err:?}"
    );
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);

    let mut elm = can_adapter(
        ScriptedTransport::new()
            .expect("ATH1", "OK\r>")
            .expect("010C0D", "LV RESET\r>"),
    );
    let err = optimize::run_link_test_mode(
        &mut elm,
        LinkTestMode::Complete,
        Duration::from_millis(20),
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(err, ObdError::AdapterReset), "got {err:?}");
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
}

#[test]
fn f10_link_test_aborts_on_preexisting_lost_link_and_surfaces_fatal_restore_over_cancel() {
    use obd_core::ObdError;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    // 1. Pre-existing lost link must fail immediately before any STANDARD write in Basic & Complete.
    struct CountingTransport(Arc<AtomicUsize>);
    impl Transport for CountingTransport {
        fn write_all(&mut self, _: &[u8]) -> obd_core::Result<()> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(ObdError::Connection("should not write".into()))
        }
        fn read(&mut self, _: &mut [u8], _: Duration) -> obd_core::Result<usize> {
            Err(ObdError::Connection("should not read".into()))
        }
        fn describe(&self) -> String {
            "counting".into()
        }
    }
    let writes = Arc::new(AtomicUsize::new(0));
    let mut elm = Elm327::new(Box::new(CountingTransport(writes.clone())), fast_config());
    elm.info.protocol_number = "6".into();
    elm.info.supported_pids = vec![0x0C, 0x0D];
    elm.close(); // marks link_lost = true
    assert!(elm.link_lost());

    for mode in [LinkTestMode::Basic, LinkTestMode::Complete] {
        let err = optimize::run_link_test_mode(
            &mut elm,
            mode,
            Duration::from_millis(20),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(matches!(err, ObdError::NotConnected), "got {err:?}");
    }
    assert_eq!(
        writes.load(Ordering::SeqCst),
        0,
        "must not write any command when link_lost is already set"
    );

    // 2. Cancelling a measurement with a previously active optimized profile while restore hits
    //    AdapterReset must return AdapterReset (not Cancelled), keep wanted, and reset active to STANDARD.
    struct CancelThenResetRestore {
        cancel: Arc<AtomicBool>,
        reads: usize,
        reply: Vec<u8>,
    }
    impl Transport for CancelThenResetRestore {
        fn write_all(&mut self, data: &[u8]) -> obd_core::Result<()> {
            let cmd = std::str::from_utf8(data).unwrap_or("").trim();
            self.reply = match cmd {
                "ATH1" => b"OK\r>".to_vec(),
                "010C0D" => {
                    self.reads += 1;
                    match self.reads {
                        // 1st call: initial optimize::apply(SHORT_GROUPS) pre-check succeeds.
                        1 => BOTH.as_bytes().to_vec(),
                        // 2nd call: first measurement read in Basic cancels the link test.
                        2 => {
                            self.cancel.store(true, Ordering::SeqCst);
                            BOTH.as_bytes().to_vec()
                        }
                        // 3rd call: restore apply_checked(SHORT_GROUPS) hits adapter reboot.
                        _ => b"ELM327 v1.5\r>".to_vec(),
                    }
                }
                _ => b"OK\r>".to_vec(),
            };
            Ok(())
        }
        fn read(&mut self, buf: &mut [u8], _: Duration) -> obd_core::Result<usize> {
            let n = buf.len().min(self.reply.len());
            buf[..n].copy_from_slice(&self.reply[..n]);
            self.reply.drain(..n);
            Ok(n)
        }
        fn describe(&self) -> String {
            "cancel-then-reset".into()
        }
        fn clear_input(&mut self) -> obd_core::Result<()> {
            Ok(())
        }
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let mut elm = Elm327::new(
        Box::new(CancelThenResetRestore {
            cancel: cancel.clone(),
            reads: 0,
            reply: Vec::new(),
        }),
        fast_config(),
    );
    elm.info.protocol_number = "6".into();
    elm.info.supported_pids = vec![0x0C, 0x0D];
    let applied = optimize::apply(&mut elm, LinkOptimization::SHORT_GROUPS).unwrap();
    assert_eq!(applied.active, LinkOptimization::SHORT_GROUPS);

    let err = optimize::run_link_test_mode(
        &mut elm,
        LinkTestMode::Basic,
        Duration::from_millis(50),
        &cancel,
    )
    .unwrap_err();
    assert!(
        matches!(err, ObdError::AdapterReset),
        "fatal restore error must take precedence over cancellation, got {err:?}"
    );
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
    assert_eq!(elm.wanted_optimization(), LinkOptimization::SHORT_GROUPS);
}
