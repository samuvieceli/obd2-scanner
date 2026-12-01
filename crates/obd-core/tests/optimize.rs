//! Connection profile (faster live readings) against the simulator and
//! scripted adapters: the digit is used only where it is safe, and anything
//! wrong goes back to the standard behaviour.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use obd_core::elm327::{Elm327, ElmConfig, LogDirection};
use obd_core::optimize::{self, LinkOptimization, reason};
use obd_core::simulator::{Simulator, SimulatorOptions};
use obd_core::transport::scripted::ScriptedTransport;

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
    let status = optimize::apply(&mut elm, LinkOptimization::OPTIMIZED);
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
        let status = optimize::apply(&mut elm, LinkOptimization::OPTIMIZED);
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
    let status = optimize::apply(&mut elm, LinkOptimization::OPTIMIZED);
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
    let status = optimize::apply(&mut elm, LinkOptimization::OPTIMIZED);
    assert_eq!(status.reason, Some(reason::CHECK_FAILED));
    assert_eq!(elm.optimization(), LinkOptimization::STANDARD);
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
        optimize::apply(&mut elm, LinkOptimization::OPTIMIZED).reason,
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
    optimize::apply(&mut elm, LinkOptimization::STANDARD);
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
    optimize::apply(&mut elm, LinkOptimization::STANDARD);
    elm.close();
    let result = optimize::run_link_test(&mut elm, Duration::from_millis(200));
    assert!(result.is_err());
    assert_eq!(elm.wanted_optimization(), LinkOptimization::STANDARD);
}
