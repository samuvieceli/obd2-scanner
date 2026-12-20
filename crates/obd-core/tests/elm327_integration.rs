//! End-to-end tests of the ELM327 driver against the simulator (normal and
//! clone-like) and against scripted byte streams from real-world adapters.

use std::sync::{Arc, Mutex};

use obd_core::ObdError;
use obd_core::dtc::Dtc;
use obd_core::elm327::{Elm327, ElmConfig, LogDirection};
use obd_core::readiness::MonitorState;
use obd_core::simulator::{DEMO_VIN, Simulator, SimulatorOptions};
use obd_core::transport::scripted::ScriptedTransport;
use obd_core::vin::decode_vin;

fn fast_config() -> ElmConfig {
    ElmConfig {
        command_timeout_ms: 300,
        reset_timeout_ms: 500,
        search_timeout_ms: 500,
        ..Default::default()
    }
}

fn demo(quirky: bool) -> Elm327 {
    let sim = Simulator::new(SimulatorOptions {
        quirky,
        ..Default::default()
    });
    let mut elm = Elm327::new(Box::new(sim), fast_config());
    elm.initialize().expect("initialize");
    elm
}

#[test]
fn full_session_against_simulator() {
    for quirky in [false, true] {
        let mut elm = demo(quirky);
        assert!(
            elm.info.version.contains("ELM327"),
            "version: {}",
            elm.info.version
        );
        assert!(elm.info.is_can());
        assert!(elm.info.supported_pids.contains(&0x0C));
        assert!(elm.info.supported_pids.contains(&0x5C), "range 0x40 read");

        let rpm = elm.read_pid(0x0C).unwrap().value;
        assert!(rpm > 500.0 && rpm < 3000.0, "rpm {rpm}");
        let v = elm.battery_voltage().unwrap();
        assert!(v > 13.0 && v < 15.0);

        let stored = elm.read_stored_dtcs().unwrap();
        assert_eq!(stored, vec![Dtc("P0301".into()), Dtc("P0420".into())]);
        assert_eq!(elm.read_pending_dtcs().unwrap(), vec![Dtc("P0171".into())]);
        assert_eq!(
            elm.read_permanent_dtcs().unwrap(),
            vec![Dtc("P0420".into())]
        );

        let ident = elm.read_vehicle_identity();
        assert_eq!(ident.vin.as_deref(), Some(DEMO_VIN));
        assert_eq!(ident.calibration_id.as_deref(), Some("SIMCAL-0001"));
        assert_eq!(ident.obd_standard, Some(0x1D));
        assert_eq!(ident.fuel_type, Some(0x09));
        // Brazilian VIN: position 9 is not a check digit, so it is not judged.
        assert_eq!(decode_vin(DEMO_VIN, 2026).check_digit_ok, None);

        assert_eq!(
            elm.read_freeze_frame_dtc().unwrap(),
            Some(Dtc("P0301".into()))
        );
        assert_eq!(elm.read_freeze_frame_pid(0x0C).unwrap().value, 2350.0);

        let r = elm.read_readiness().unwrap();
        assert!(r.mil_on);
        assert_eq!(r.dtc_count, 2);

        // Engine running: clearing is refused and the codes stay.
        assert!(matches!(
            elm.clear_dtcs(),
            Err(ObdError::Refused("engine_running"))
        ));
        assert_eq!(elm.read_stored_dtcs().unwrap().len(), 2);
        let off = obd_core::safety::CheckedCommand::new_for_demo("ATSIMOFF").unwrap();
        elm.send_checked(&off, std::time::Duration::from_millis(300))
            .unwrap();
        elm.clear_dtcs().unwrap();
        assert!(elm.read_stored_dtcs().unwrap().is_empty());
        let r = elm.read_readiness().unwrap();
        assert!(!r.mil_on);
        assert!(
            r.monitors
                .iter()
                .any(|m| m.state == MonitorState::Incomplete)
        );
        assert!(matches!(
            elm.read_freeze_frame_pid(0x0C),
            Err(ObdError::NoData)
        ));
    }
}

#[test]
fn diagnostic_picker_uses_each_modes_own_catalogue() {
    let mut elm = demo(false);
    let freeze = elm.read_freeze_frame_values(&[0x0B]).unwrap();
    assert!(
        freeze
            .iter()
            .any(|(key, value)| key == "rpm" && *value == 2350.0)
    );
    assert!(!freeze.iter().any(|(key, _)| key == "intake_map"));

    let items = elm.read_vehicle_items().unwrap();
    assert!(
        items
            .iter()
            .any(|(id, value)| *id == 0x02 && value == DEMO_VIN)
    );
    assert!(
        items
            .iter()
            .any(|(id, value)| *id == 0x04 && value == "SIMCAL-0001")
    );
    assert!(!items.iter().any(|(id, _)| *id == 0x0C));
}

#[test]
fn clone_with_echo_no_ok_and_searching() {
    // A typical cheap clone: echo cannot be disabled, no OK after ATL0,
    // "SEARCHING..." before the first answer, lowercase-free, no spaces.
    let t = ScriptedTransport::new()
        .expect("ATI", "ELM327 v1.5\r\r>")
        .expect("ATZ", "ATZ\r\r\rELM327 v2.1\r\r>")
        .expect("ATE0", "ATE0\rOK\r\r>")
        .expect("ATL0", "ATL0\r\r>")
        .expect("ATS1", "ATS1\rOK\r\r>")
        .expect("ATH0", "ATH0\rOK\r\r>")
        .expect("ATAT1", "ATAT1\r?\r\r>")
        .expect("ATI", "ATI\rELM327 v2.1\r\r>")
        .expect("ATSP0", "ATSP0\rOK\r\r>")
        .expect("0100", "0100\rSEARCHING...\r4100BE3EB811\r\r>")
        .expect("ATDPN", "ATDPN\rA6\r\r>")
        .expect("ATDP", "ATDP\rAUTO, ISO 15765-4 (CAN 11/500)\r\r>")
        .expect("0120", "0120\r4120A007B011\r\r>")
        .expect("010C", "010C\r\x00410C0FA0\r\r>")
        .expect("03", "03\r43020133042000\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.initialize().unwrap();
    assert_eq!(elm.info.version, "ELM327 v2.1");
    assert!(elm.info.supported_pids.contains(&0x0C));
    assert_eq!(elm.read_pid(0x0C).unwrap().value, 1000.0);
    assert_eq!(
        elm.read_stored_dtcs().unwrap(),
        vec![Dtc("P0133".into()), Dtc("P0420".into())]
    );
}

#[test]
fn incomplete_bitmap_keeps_the_following_pid_support_unconfirmed() {
    let t = ScriptedTransport::new()
        // Speed is advertised and the continuation bit is set.
        .expect("0100", "41 00 00 08 00 01\r>")
        .expect("ATDPN", "A6\r>")
        .expect("ATDP", "AUTO, ISO 15765-4 (CAN 11/500)\r>")
        .expect("0120", "41 20 FF\r>")
        .expect("010D", "41 0D 00\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.connect_vehicle().unwrap();

    assert_eq!(elm.info.pid_support(0x0D, "speed"), Some(true));
    assert_eq!(elm.info.pid_support(0x0C, "rpm"), Some(false));
    assert_eq!(elm.info.pid_support(0x21, "distance_with_mil"), None);
    assert_eq!(elm.info.pid_support(0x5C, "oil_temp"), None);
    assert_eq!(elm.read_pid(0x0D).unwrap().value, 0.0);
}

#[test]
fn missing_field_probe_keeps_only_flagged_fields_unconfirmed() {
    let t = ScriptedTransport::new()
        .expect("0100", "41 00 00 00 00 01\r>")
        .expect("ATDPN", "A6\r>")
        .expect("ATDP", "AUTO, ISO 15765-4 (CAN 11/500)\r>")
        .expect("0120", "41 20 00 00 00 01\r>")
        .expect("0140", "41 40 00 00 00 01\r>")
        .expect("0160", "41 60 00 00 40 00\r>")
        .expect("0172", "NO DATA\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.connect_vehicle().unwrap();

    assert_eq!(elm.info.pid_support(0x72, "wastegate_a"), None);
    assert_eq!(elm.info.pid_support(0x72, "wastegate_cmd_a"), None);
    assert!(
        !elm.info
            .unsupported_pid_keys
            .iter()
            .any(|k| k == "wastegate_a")
    );
}

#[test]
fn advertised_multi_field_pid_can_support_only_its_second_field() {
    let t = ScriptedTransport::new()
        .expect("0100", "41 00 00 00 00 01\r>")
        .expect("ATDPN", "A6\r>")
        .expect("ATDP", "AUTO, ISO 15765-4 (CAN 11/500)\r>")
        .expect("0120", "41 20 00 00 00 01\r>")
        .expect("0140", "41 40 00 00 00 01\r>")
        .expect("0160", "41 60 02 00 00 00\r>")
        .expect("0167", "41 67 02 00 7B\r>")
        .expect("0167", "41 67 02 00 7C\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.connect_vehicle().unwrap();
    assert_eq!(elm.info.pid_support(0x67, "coolant_temp_1"), Some(false));
    assert_eq!(elm.info.pid_support(0x67, "coolant_temp_2"), Some(true));
    assert_eq!(
        elm.read_pid_values(0x67).unwrap(),
        [("coolant_temp_2".into(), 84.0)]
    );
}

#[test]
fn known_protocol_retries_find_the_vehicle_after_the_ignition_returns() {
    let t = ScriptedTransport::new()
        .expect("0100", "NO DATA\r>")
        .expect("0100", "41 00 00 08\r>")
        .expect("0100", "41 00 00 08 00 00\r>")
        .expect("ATDPN", "6\r>")
        .expect("ATDP", "ISO 15765-4 (CAN 11/500)\r>")
        .expect("010D", "41 0D 00\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert!(matches!(elm.reconnect_vehicle(), Err(ObdError::NoData)));
    assert!(matches!(elm.reconnect_vehicle(), Err(ObdError::Parse(_))));
    assert_eq!(elm.vehicle_contacts(), 0);
    assert_eq!(
        elm.reconnect_vehicle().unwrap().pid_support(0x0D, "speed"),
        Some(true)
    );
    assert_eq!(elm.vehicle_contacts(), 1);
    assert_eq!(
        elm.read_pid_values(0x0D).unwrap(),
        [("speed".to_owned(), 0.0)]
    );
}

#[test]
fn expired_or_cancelled_attempt_sends_no_command() {
    use std::sync::{Arc, atomic::AtomicBool};
    use std::time::Instant;
    let mut elm = Elm327::new(Box::new(ScriptedTransport::new()), fast_config());
    elm.set_deadline(Some(Instant::now()));
    assert!(matches!(elm.reconnect_vehicle(), Err(ObdError::Timeout)));
    elm.set_deadline(None);
    elm.set_cancellation(Arc::new(AtomicBool::new(true)));
    assert!(matches!(
        elm.reconnect_vehicle(),
        Err(ObdError::NotConnected)
    ));
}

#[test]
fn ignition_off_reports_unable_to_connect() {
    let t = ScriptedTransport::new()
        .expect("ATZ", "\r\rELM327 v1.5\r\r>")
        .expect("ATE0", "OK\r\r>")
        .expect("ATL0", "OK\r\r>")
        .expect("ATS1", "OK\r\r>")
        .expect("ATH0", "OK\r\r>")
        .expect("ATAT1", "OK\r\r>")
        .expect("ATI", "ELM327 v1.5\r\r>")
        .expect("ATSP0", "OK\r\r>")
        .expect("0100", "SEARCHING...\rUNABLE TO CONNECT\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.setup_adapter().unwrap();
    assert!(matches!(
        elm.connect_vehicle(),
        Err(ObdError::UnableToConnect)
    ));
}

/// Adapter set up, then the car silent (ignition off): every `0100` gets
/// `reply`. Returns the adapter and the log of commands sent from then on.
fn silent_car(remembered: &str, reply: &str) -> (Elm327, Arc<Mutex<Vec<String>>>) {
    let mut t = ScriptedTransport::new()
        .expect("ATZ", "\r\rELM327 v2.3\r\r>")
        .expect("ATE0", "OK\r\r>")
        .expect("ATL0", "OK\r\r>")
        .expect("ATS1", "OK\r\r>")
        .expect("ATH0", "OK\r\r>")
        .expect("ATAT1", "OK\r\r>")
        .expect("ATI", "ELM327 v2.3\r\r>")
        .expect("ATSP0", "OK\r\r>");
    for _ in 0..12 {
        t = t.expect("0100", reply);
    }
    for p in ["6", "7", "8", "1", "9", "2", "3", "4", "5"] {
        t = t.expect(&format!("ATTP{p}"), "OK\r\r>");
    }
    let config = ElmConfig {
        remembered_protocol: remembered.into(),
        ..fast_config()
    };
    let mut elm = Elm327::new(Box::new(t), config);
    elm.setup_adapter().unwrap();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let log = sent.clone();
    elm.set_logger(Box::new(move |direction, text| {
        if direction == LogDirection::Tx {
            log.lock().unwrap().push(text.to_owned());
        }
    }));
    (elm, sent)
}

#[test]
fn quick_search_stops_when_the_car_is_silent() {
    // Ignition off: the automatic search fails and the connection does not
    // go on to try each protocol one by one (7.7 s lost in a real session).
    for reply in [
        "SEARCHING...\rUNABLE TO CONNECT\r\r>",
        "SEARCHING...\rNO DATA\r\r>",
    ] {
        let (mut elm, sent) = silent_car("", reply);
        assert!(elm.find_vehicle().is_err());
        let sent = sent.lock().unwrap().clone();
        assert_eq!(sent.iter().filter(|c| *c == "0100").count(), 1, "{sent:?}");
        assert!(!sent.iter().any(|c| c.starts_with("ATTP")), "{sent:?}");
    }
}

#[test]
fn quick_search_still_tries_the_remembered_protocol_first() {
    let (mut elm, sent) = silent_car("7", "NO DATA\r\r>");
    assert!(elm.find_vehicle().is_err());
    assert_eq!(elm.info.remembered_protocol, Some(false));
    let sent = sent.lock().unwrap().clone();
    let attp: Vec<_> = sent.iter().filter(|c| c.starts_with("ATTP")).collect();
    assert_eq!(attp, ["ATTP7"], "{sent:?}");
    // Remembered protocol, then the automatic search: two tries, no more.
    assert_eq!(sent.iter().filter(|c| *c == "0100").count(), 2, "{sent:?}");
}

#[test]
fn try_again_still_tries_each_protocol() {
    // "Try again" is for a car whose ignition is on but that the automatic
    // search does not find: plan B stays there.
    let (mut elm, sent) = silent_car("", "SEARCHING...\rUNABLE TO CONNECT\r\r>");
    assert!(matches!(
        elm.connect_vehicle(),
        Err(ObdError::UnableToConnect)
    ));
    let sent = sent.lock().unwrap().clone();
    assert_eq!(
        sent.iter().filter(|c| c.starts_with("ATTP")).count(),
        9,
        "{sent:?}"
    );
    assert_eq!(sent.last().map(String::as_str), Some("ATSP0"), "{sent:?}");
}

#[test]
fn legacy_protocol_dtcs_and_multi_ecu() {
    // ISO 9141-2 car: DTCs padded with zeros, two ECUs answer 0100.
    let t = ScriptedTransport::new()
        .expect("ATZ", "ELM327 v1.4b\r\r>")
        .expect("ATI", "ELM327 v1.4b\r\r>")
        .expect(
            "0100",
            "BUS INIT: ...OK\r41 00 BE 1F A8 13\r41 00 80 00 00 00\r\r>",
        )
        .expect("ATDPN", "A3\r\r>")
        .expect("ATDP", "AUTO, ISO 9141-2\r\r>")
        .expect("0120", "NO DATA\r\r>")
        .expect("03", "43 01 33 00 00 00 00\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.initialize().unwrap();
    assert!(!elm.info.is_can());
    assert_eq!(elm.read_stored_dtcs().unwrap(), vec![Dtc("P0133".into())]);
}

#[test]
fn falls_back_to_trying_protocols_one_by_one() {
    // Auto search fails, protocol 8 (CAN 11/250) works.
    let t = ScriptedTransport::new()
        .expect("ATZ", "ELM327 v1.5\r\r>")
        .expect("ATI", "ELM327 v1.5\r\r>")
        .expect("0100", "SEARCHING...\rUNABLE TO CONNECT\r\r>")
        .expect("ATTP6", "OK\r\r>")
        .expect("0100", "CAN ERROR\r\r>")
        .expect("ATTP8", "OK\r\r>")
        .expect("0100", "41 00 BE 1F A8 13\r\r>")
        .expect("ATDPN", "8\r\r>")
        .expect("ATDP", "ISO 15765-4 (CAN 11/250)\r\r>")
        .expect("0120", "NO DATA\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.initialize().unwrap();
    assert_eq!(elm.info.protocol_number, "8");
    assert!(elm.info.supported_pids.contains(&0x0C));
}

#[test]
fn incomplete_support_bitmap_does_not_end_protocol_search() {
    let t = ScriptedTransport::new()
        .expect("ATZ", "ELM327 v1.5\r\r>")
        .expect("ATI", "ELM327 v1.5\r\r>")
        .expect("0100", "41 00 80\r>")
        .expect("ATTP6", "OK\r>")
        .expect("0100", "41 00 00\r>")
        .expect("ATTP8", "OK\r>")
        .expect("0100", "41 00 00 10 00 00\r>")
        .expect("ATDPN", "8\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.initialize().unwrap();
    assert_eq!(elm.info.protocol_number, "8");
    assert!(elm.info.supported_pids.contains(&0x0C));
}

#[test]
fn multi_pid_request_against_simulator() {
    let mut elm = demo(false);
    let values = elm
        .read_pids_multi(&[0x0C, 0x0D, 0x05, 0x14, 0x10, 0x99])
        .unwrap();
    let keys: Vec<&str> = values.iter().map(|v| v.0.as_str()).collect();
    assert_eq!(keys, vec!["rpm", "speed", "coolant_temp", "o2_b1s1", "maf"]);
}

#[test]
fn truncated_messages_cannot_be_read_as_zero() {
    let t = ScriptedTransport::new()
        .expect("010D", "00A\r0: 41 0D 00 00 00 00\r>")
        .expect("010D0C", "41 0D 00 0C 01\r>")
        .expect("010D", "41 0D 00\r");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert!(matches!(elm.read_pid_values(0x0D), Err(ObdError::NoData)));
    assert!(matches!(
        elm.read_pids_multi(&[0x0D, 0x0C]),
        Err(ObdError::NoData)
    ));
    assert_eq!(
        elm.read_pid_values(0x0D).unwrap(),
        [("speed".to_owned(), 0.0)]
    );
}

#[test]
fn delayed_data_and_prompt_do_not_finish_the_next_command() {
    let t = ScriptedTransport::new()
        .expect("010D", "41 0D 0")
        .expect("ATI", "0\r>ELM327 v1.4b\r>41 0D 00\r>")
        .expect("010D", "41 0D 32\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert_eq!(elm.read_pid(0x0D).unwrap().value, 50.0);
}

#[test]
fn an_old_identity_reply_cannot_confirm_a_new_probe() {
    let t = ScriptedTransport::new()
        .expect("ATI", "ELM327 v1.4")
        .expect("ATRV", "b\r>ELM327 v1.4b\r>12.6V\r>")
        .expect("010D", "41 0D 32\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert!(matches!(elm.checked_command("ATI"), Err(ObdError::Timeout)));
    assert_eq!(elm.read_pid(0x0D).unwrap().value, 50.0);
}

#[test]
fn complete_lines_from_a_promptless_clone_still_work() {
    let t = ScriptedTransport::new()
        .expect("010D", "41 0D 00\r")
        .expect("ATI", "ELM327 v1.5\r")
        .expect("010C", "41 0C 0F A0\r");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert_eq!(elm.read_pid(0x0D).unwrap().value, 0.0);
    assert_eq!(elm.read_pid(0x0C).unwrap().value, 1000.0);
}

#[test]
fn wake_up_uses_protocol_number_when_the_first_query_is_silent() {
    let transport = ScriptedTransport::new()
        .expect("ATI", "")
        .expect("ATDPN", "A0\r>")
        .expect("ATZ", "ELM327 v1.5\r>")
        .expect("ATE0", "OK\r>")
        .expect("ATL0", "OK\r>")
        .expect("ATS1", "OK\r>")
        .expect("ATH0", "OK\r>")
        .expect("ATAT1", "OK\r>")
        .expect("ATI", "ELM327 v1.5\r>")
        .expect("ATSP0", "OK\r>");
    let mut elm = Elm327::new(
        Box::new(transport),
        ElmConfig {
            elm_timeout_hex: String::new(),
            ..fast_config()
        },
    );
    elm.setup_adapter().unwrap();
}

#[test]
fn trouble_code_availability_requires_a_reply() {
    let transport = ScriptedTransport::new()
        .expect("03", "NO DATA\r>")
        .expect("03", "43 00 00\r>");
    let mut elm = Elm327::new(Box::new(transport), fast_config());
    assert_eq!(elm.read_stored_dtcs_checked().unwrap(), None);
    assert_eq!(elm.read_stored_dtcs_checked().unwrap(), Some(vec![]));
}

#[test]
fn invalid_connection_options_are_rejected_before_any_io() {
    use std::sync::{Arc, Mutex};

    for config in [
        ElmConfig {
            protocol: "6\r".into(),
            ..fast_config()
        },
        ElmConfig {
            elm_timeout_hex: "100".into(),
            ..fast_config()
        },
        ElmConfig {
            command_timeout_ms: u64::MAX,
            ..fast_config()
        },
    ] {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let log = sent.clone();
        let mut elm = Elm327::new(Box::new(ScriptedTransport::new()), config);
        elm.set_logger(Box::new(move |direction, text| {
            if direction == LogDirection::Tx {
                log.lock().unwrap().push(text.to_owned());
            }
        }));
        assert!(matches!(
            elm.setup_adapter(),
            Err(ObdError::Refused("invalid_connection_config"))
        ));
        assert!(sent.lock().unwrap().is_empty());
    }
}

#[test]
fn multi_pid_parses_real_can_answer() {
    // Answer to "010C0D05" from a CAN car: one multi-frame message.
    let t = ScriptedTransport::new().expect(
        "010C0D05",
        "00A\r0: 41 0C 0F A0 0D 32\r1: 05 7B 00 00 00 00 00\r\r>",
    );
    let mut elm = Elm327::new(Box::new(t), fast_config());
    let v = elm.read_pids_multi(&[0x0C, 0x0D, 0x05]).unwrap();
    assert_eq!(
        v.iter().map(|x| x.1).collect::<Vec<_>>(),
        vec![1000.0, 50.0, 83.0]
    );
}

#[test]
fn live_can_values_keep_the_engine_sender_and_restore_header_format() {
    let transport = ScriptedTransport::new()
        .expect("ATH1", "OK\r>")
        .expect(
            "0142",
            "18 DA F1 18 04 41 42 31 93\r18 DA F1 10 04 41 42 32 10\r>",
        )
        .expect("010D", "18 DA F1 10 03 41 0D 50\r>")
        .expect("ATH0", "OK\r>")
        .expect("010D", "41 0D 50\r>");
    let mut elm = Elm327::new(Box::new(transport), fast_config());
    elm.info.protocol_number = "A7".into();
    assert_eq!(
        elm.read_live_pids(&[0x42]).unwrap(),
        [("module_voltage".into(), 12.816, Some(0x18DA_F110))]
    );
    assert_eq!(
        elm.read_live_pids(&[0x0D]).unwrap(),
        [("speed".into(), 80.0, Some(0x18DA_F110))]
    );
    assert_eq!(elm.read_pid_values(0x0D).unwrap(), [("speed".into(), 80.0)]);
}

#[test]
fn live_pid_collects_complementary_fields() {
    let transport = ScriptedTransport::new().expect(
        "0168",
        "41 68 02 00 4A 00 00 00 00\r41 68 04 00 00 50 00 00 00\r>",
    );
    let mut elm = Elm327::new(Box::new(transport), fast_config());
    let values = elm.read_pid_values(0x68).unwrap();
    assert!(values.contains(&("intake_temp_b1s2".into(), 34.0)));
    assert!(values.contains(&("intake_temp_b1s3".into(), 40.0)));
}

#[test]
fn extended_map_discovers_and_reads_only_the_reported_channel() {
    let transport = ScriptedTransport::new()
        .expect("0100", "41 00 00 00 00 01\r>")
        .expect("ATDPN", "A7\r>")
        .expect("ATDP", "AUTO, ISO 15765-4 (CAN 29/500)\r>")
        .expect("0120", "41 20 00 00 00 01\r>")
        .expect("0140", "41 40 00 00 00 01\r>")
        .expect("0160", "41 60 00 00 00 01\r>")
        .expect("0180", "41 80 02 00 00 00\r>")
        .expect("0187", "41 87 02 0C 80 12 C0\r>")
        .expect("0187", "41 87 02 0C 80 12 C8\r>");
    let mut elm = Elm327::new(Box::new(transport), fast_config());
    elm.connect_vehicle().unwrap();
    assert_eq!(elm.info.pid_support(0x87, "intake_map_a"), Some(false));
    assert_eq!(elm.info.pid_support(0x87, "intake_map_b"), Some(true));
    assert_eq!(
        elm.read_pid_values(0x87).unwrap(),
        [("intake_map_b".into(), 150.25)]
    );
}

#[test]
fn vehicle_identity_does_not_mix_engine_and_transmission() {
    let transport = ScriptedTransport::new()
        .expect("ATH1", "OK\r>")
        .expect(
            "090A",
            "7E9 06 49 0A 01 54 43 4D\r7E8 06 49 0A 01 45 43 4D\r>",
        )
        .expect(
            "0904",
            "7E8 06 49 04 01 45 4E 47\r7E9 06 49 04 01 54 43 4D\r>",
        )
        .expect("0902", "NO DATA\r>")
        .expect("011C", "7E9 03 41 1C 01\r7E8 03 41 1C 1D\r>")
        .expect("0151", "7E8 03 41 51 03\r>")
        .expect("0113", "7E9 03 41 13 FF\r7E8 03 41 13 13\r>")
        .expect("ATH0", "OK\r>");
    let mut elm = Elm327::new(Box::new(transport), fast_config());
    elm.info.protocol_number = "A6".into();
    elm.info.supported_pids = vec![0x13];
    let identity = elm.read_vehicle_identity();
    assert_eq!(identity.ecu_address, Some(0x7E8));
    assert_eq!(identity.ecu_name.as_deref(), Some("ECM"));
    assert_eq!(identity.calibration_id.as_deref(), Some("ENG"));
    assert_eq!(identity.obd_standard, Some(29));
    assert_eq!(identity.fuel_type, Some(3));
    let locations: Vec<_> = identity
        .oxygen_sensor_locations
        .unwrap()
        .into_iter()
        .map(|location| (location.bank, location.sensor))
        .collect();
    assert_eq!(locations, [(1, 1), (1, 2), (2, 1)]);
}

#[test]
fn cloned_adapter_can_read_speed_with_unknown_provenance() {
    let transport = ScriptedTransport::new()
        .expect("ATH1", "?\r>")
        .expect("010D", "41 0D 50\r>")
        .expect("010D", "41 0D 51\r>");
    let mut elm = Elm327::new(Box::new(transport), fast_config());
    elm.info.protocol_number = "A6".into();
    assert_eq!(
        elm.read_live_pids(&[0x0D]).unwrap(),
        [("speed".into(), 80.0, None)]
    );
    assert_eq!(
        elm.read_live_pids(&[0x0D]).unwrap(),
        [("speed".into(), 81.0, None)]
    );
}

#[test]
fn turbo_fields_are_discovered_and_read_in_a_group() {
    let mut elm = demo(false);
    for key in [
        "boost_pressure_cmd_b",
        "boost_pressure_b",
        "wastegate_cmd_b",
        "wastegate_b",
    ] {
        assert!(elm.info.unsupported_pid_keys.iter().any(|k| k == key));
    }
    let values = elm.read_pids_multi(&[0x70, 0x72, 0x0C]).unwrap();
    let keys: Vec<_> = values.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "boost_pressure_cmd_a",
            "boost_pressure_a",
            "wastegate_cmd_a",
            "wastegate_a",
            "rpm"
        ]
    );
}

#[test]
fn turbo_readings_distinguish_missing_fields_valid_zero_and_short_answers() {
    let transport = ScriptedTransport::new()
        .expect(
            "0170",
            "00C\r0: 41 70 02 FF FF 0C\r1: 80 00 00 00 00 00 00\r\r>",
        )
        .expect("0172", "41 72 05 00 FF 80 FF\r\r>")
        .expect("0172", "41 72 01 00\r\r>")
        .expect("0172", "41 72 00 FF FF FF FF\r\r>")
        .expect("0172", "41 72 01 80 00 00 00\r41 72 02 00 FF 00 00\r\r>");
    let mut elm = Elm327::new(Box::new(transport), fast_config());
    assert_eq!(
        elm.read_pid_values(0x70).unwrap(),
        [("boost_pressure_a".into(), 100.0)]
    );
    assert_eq!(
        elm.read_pid_values(0x72).unwrap(),
        [
            ("wastegate_cmd_a".into(), 0.0),
            ("wastegate_cmd_b".into(), 50.196)
        ]
    );
    assert!(matches!(elm.read_pid_values(0x72), Err(ObdError::Parse(_))));
    assert!(matches!(elm.read_pid_values(0x72), Err(ObdError::NoData)));
    assert_eq!(
        elm.read_pid_values(0x72).unwrap(),
        [
            ("wastegate_cmd_a".into(), 50.196),
            ("wastegate_a".into(), 100.0)
        ]
    );
}

#[test]
fn reads_high_range_pids_and_odometer() {
    let mut elm = demo(false);
    assert!(
        elm.info.supported_pids.contains(&0xA6),
        "ranges 0x60-0xA0 followed"
    );
    let v = elm.read_pid_values(0xA6).unwrap();
    assert_eq!(v[0].0, "odometer");
    assert!(v[0].1 > 48_000.0);
}

#[test]
fn reads_mode06_test_results() {
    for quirky in [false, true] {
        let mut elm = demo(quirky);
        let results = elm.read_mode06().expect("mode 06");
        assert!(results.len() >= 12, "got {}", results.len());
        let cat = results.iter().find(|r| r.mid == 0x21).expect("catalyst");
        assert!(!cat.passed, "catalyst should fail like P0420");
        let cyl1 = results
            .iter()
            .find(|r| r.mid == 0xA2 && r.tid == 0x0C)
            .unwrap();
        assert!(!cyl1.passed);
        let o2 = results
            .iter()
            .find(|r| r.mid == 0x01 && r.tid == 0x01)
            .unwrap();
        assert_eq!(o2.unit, "mV");
        assert!(o2.passed);
    }
}

#[test]
fn retries_after_stopped_and_buffer_full() {
    // A clone interrupts the first answer, then answers correctly.
    let t = ScriptedTransport::new()
        .expect("010C", "STOPPED\r\r>")
        .expect("010C", "41 0C 0F A0\r\r>")
        .expect("010D", "41 0D 3\rBUFFER FULL\r\r>")
        .expect("010D", "41 0D 32\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert_eq!(elm.read_pid(0x0C).unwrap().value, 1000.0);
    assert_eq!(elm.read_pid(0x0D).unwrap().value, 50.0);
}

#[test]
fn records_rejected_at_commands_and_clone_version() {
    let t = ScriptedTransport::new()
        .expect("ATI", "ELM327 v1.5\r\r>")
        .expect("ATZ", "\r\rELM327 v2.1\r\r>")
        .expect("ATE0", "ATE0\rOK\r\r>")
        .expect("ATL0", "OK\r\r>")
        .expect("ATS1", "?\r\r>")
        .expect("ATH0", "OK\r\r>")
        .expect("ATAT1", "?\r\r>")
        .expect("ATI", "ELM327 v2.1\r\r>")
        .expect("ATSP0", "OK\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.setup_adapter().unwrap();
    assert!(elm.info.likely_clone);
    assert_eq!(elm.info.unsupported_at, vec!["ATS1", "ATAT1"]);
}

#[test]
fn recovers_from_a_frozen_clone() {
    use obd_core::health::{Action, LinkHealth, Outcome};
    let mut elm = demo(true);
    let hang = obd_core::safety::CheckedCommand::new_for_demo("ATSIMHANG").unwrap();
    elm.send_checked(&hang, std::time::Duration::from_millis(300))
        .unwrap();
    // The worker would see three silent requests in a row and recover.
    let mut health = LinkHealth::new();
    let mut action = Action::Continue;
    for _ in 0..3 {
        let r = elm.read_pid(0x0C);
        assert!(matches!(r, Err(ObdError::Timeout)), "{r:?}");
        action = health.record(Outcome::of(&r));
    }
    assert_eq!(action, Action::Recover);
    elm.recover().expect("recover");
    assert!(elm.read_pid(0x0C).is_ok());
    assert!(!elm.link_lost());
}

#[test]
fn notices_an_adapter_that_rebooted() {
    let mut elm = demo(false);
    let reset = obd_core::safety::CheckedCommand::new_for_demo("ATSIMRESET").unwrap();
    elm.send_checked(&reset, std::time::Duration::from_millis(300))
        .unwrap();
    assert!(matches!(elm.read_pid(0x0D), Err(ObdError::AdapterReset)));
    elm.recover().expect("recover");
    assert!(elm.read_pid(0x0D).is_ok());
}

#[test]
fn fully_frozen_adapter_needs_a_reconnection() {
    let mut elm = demo(false);
    let freeze = obd_core::safety::CheckedCommand::new_for_demo("ATSIMFREEZE").unwrap();
    elm.send_checked(&freeze, std::time::Duration::from_millis(300))
        .unwrap();
    assert!(matches!(elm.recover(), Err(ObdError::Connection(_))));
}

#[test]
fn dropped_link_is_flagged() {
    let mut elm = demo(false);
    let drop_cmd = obd_core::safety::CheckedCommand::new_for_demo("ATSIMDROP").unwrap();
    elm.send_checked(&drop_cmd, std::time::Duration::from_millis(300))
        .unwrap();
    assert!(matches!(elm.read_pid(0x0C), Err(ObdError::Io(_))));
    assert!(elm.link_lost());
}

#[test]
fn demo_only_atsim_is_refused_on_real_transport() {
    let mut elm = demo(false);
    elm.info.transport = "USB (COM4)".into();
    let hang = obd_core::safety::CheckedCommand::new_for_demo("ATSIMHANG").unwrap();
    assert!(matches!(
        elm.send_checked(&hang, std::time::Duration::from_millis(300)),
        Err(ObdError::Refused("blocked_unknown"))
    ));
}

#[test]
fn adapter_test_tells_the_real_version() {
    use obd_core::adapter_test::test_adapter;
    let mut elm = demo(false);
    let r = test_adapter(&mut elm).unwrap();
    assert_eq!(r.claimed.as_deref(), Some("1.5"));
    assert_eq!(r.real, Some("1.4b"));
    assert!(!r.overclaims);
    // Settings are back: reading still works.
    assert!(elm.read_pid(0x0C).is_ok());

    let mut elm = demo(true);
    let r = test_adapter(&mut elm).unwrap();
    assert_eq!(r.real, Some("1.1"));
    assert!(r.overclaims);
    assert!(elm.read_pid(0x0C).is_ok());
}

#[test]
fn ecu_scan_finds_engine_and_transmission() {
    use obd_core::ecu_scan::scan_ecus;
    for quirky in [false, true] {
        let mut elm = demo(quirky);
        let ecus = scan_ecus(&mut elm).unwrap();
        assert_eq!(ecus.len(), 2, "{ecus:?}");
        let engine = &ecus[0];
        assert_eq!((engine.address.as_str(), engine.role), ("7E8", "engine"));
        assert_eq!(engine.name.as_deref(), Some("ECM-EngineControl"));
        let id = |k: &str| {
            engine
                .ids
                .iter()
                .find(|i| i.key == k)
                .map(|i| i.value.clone())
        };
        assert_eq!(id("vin").as_deref(), Some(DEMO_VIN));
        assert_eq!(engine.vin.as_deref(), Some(DEMO_VIN));
        assert_eq!(id("software_version").as_deref(), Some("SW 0102"));
        assert_eq!(id("serial_number"), None);
        let tcm = &ecus[1];
        assert_eq!((tcm.address.as_str(), tcm.role), ("7E9", "transmission"));
        assert_eq!(tcm.supported_pids, 4);
        assert_eq!(tcm.name.as_deref(), Some("TCM-Transmission"));
        assert!(tcm.ids.is_empty());
        assert_eq!(tcm.vin.as_deref(), Some(DEMO_VIN));
        // Headers are off again and requests go to every unit.
        assert!(elm.read_pid(0x0C).is_ok());
        assert_eq!(elm.read_vehicle_identity().vin.as_deref(), Some(DEMO_VIN));
    }
}

#[test]
fn speed_zero_without_rpm_is_not_engine_off() {
    // Idling at a traffic light, RPM not answered: never "stopped".
    let t = ScriptedTransport::new()
        .expect("010C", "010C\rNO DATA\r\r>")
        .expect("010D", "010D\r41 0D 00\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert!(matches!(
        elm.engine_running(),
        Err(ObdError::Refused("engine_unknown"))
    ));
}

#[test]
fn zero_rpm_without_vehicle_speed_does_not_allow_clearing() {
    let t = ScriptedTransport::new()
        .expect("010C", "010C\r41 0C 00 00\r\r>")
        .expect("010D", "010D\rNO DATA\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert!(matches!(
        elm.clear_dtcs(),
        Err(ObdError::Refused("engine_unknown"))
    ));
}

#[test]
fn any_engine_rotation_or_vehicle_movement_blocks_clearing() {
    let rotating = ScriptedTransport::new().expect("010C", "010C\r41 0C 00 04\r\r>");
    let moving = ScriptedTransport::new()
        .expect("010C", "010C\r41 0C 00 00\r\r>")
        .expect("010D", "010D\r41 0D 01\r\r>");
    for t in [rotating, moving] {
        let mut elm = Elm327::new(Box::new(t), fast_config());
        assert!(matches!(
            elm.clear_dtcs(),
            Err(ObdError::Refused("engine_running"))
        ));
    }
}

#[test]
fn clear_rejects_incomplete_or_conflicting_standstill_readings() {
    for (reply, error) in [
        ("41 0C 00 00", "timeout"),
        ("41 0C 00 00\r7F 01 22\r>", "refused"),
        ("41 0C 00 00\rBUFFER FULL\r>", "bus"),
        ("CAN ERROR\r41 0C 00 00\r>", "bus"),
    ] {
        let transport = ScriptedTransport::new().expect("010C", reply);
        let mut elm = Elm327::new(Box::new(transport), fast_config());
        let result = elm.clear_dtcs().unwrap_err();
        match error {
            "timeout" => assert!(matches!(
                result,
                ObdError::Timeout | ObdError::Refused("engine_unknown")
            )),
            "refused" => assert!(matches!(result, ObdError::Refused("engine_unknown"))),
            _ => assert!(matches!(result, ObdError::Bus(_))),
        }
    }
}

#[test]
fn clear_needs_a_confirmation_from_a_unit() {
    let stopped = |reply: &str| {
        ScriptedTransport::new()
            .expect("010C", "010C\r41 0C 00 00\r\r>")
            .expect("010D", "010D\r41 0D 00\r\r>")
            .expect("04", reply)
    };
    let mut elm = Elm327::new(Box::new(stopped("04\rOK\r\r>")), fast_config());
    assert!(elm.clear_dtcs().is_err());
    let mut elm = Elm327::new(Box::new(stopped("04\r44\r\r>")), fast_config());
    assert!(elm.clear_dtcs().is_ok());
    let mut elm = Elm327::new(Box::new(stopped("04\r7F 04 22\r\r>")), fast_config());
    assert!(matches!(
        elm.clear_dtcs(),
        Err(ObdError::NegativeResponse(0x22))
    ));
}

#[test]
fn manufacturer_parameters_against_simulator() {
    use obd_core::maker;
    for quirky in [false, true] {
        let mut elm = demo(quirky);
        let keys: Vec<String> = [
            "mfr_corolla_eot",
            "mfr_corolla_vvtot",
            "mfr_corolla_prev_trip_dst",
        ]
        .iter()
        .map(|k| k.to_string())
        .collect();
        let request = maker::request_of(&keys[0]).unwrap();
        assert_eq!(maker::request_of(&keys[1]), Some(request));
        let got = maker::read(&mut elm, request, &keys).expect("manufacturer read");
        let value = |k: &str| got.iter().find(|(key, _)| key == k).map(|(_, v)| *v);
        let oil = value("mfr_corolla_eot").unwrap();
        assert!((-40.0..=215.0).contains(&oil), "{oil}");
        assert_eq!(value("mfr_corolla_prev_trip_dst"), Some(12.34));

        // Transmission fluid: another request to the same unit.
        let atf = ["mfr_corolla_atf_pan_t".to_string()];
        let got = maker::read(&mut elm, maker::request_of(&atf[0]).unwrap(), &atf).unwrap();
        assert_eq!(got.len(), 1);

        // Standard requests go back to every unit afterwards.
        elm.read_pid(0x0C).expect("rpm after manufacturer read");
        let ecus = obd_core::ecu_scan::scan_ecus(&mut elm).expect("scan");
        assert_eq!(ecus.len(), 2, "quirky={quirky}");
    }
}

#[test]
fn manufacturer_request_needs_can_and_a_read_service() {
    use obd_core::elm327::Addressing;
    let mut elm = demo(false);
    let to = Addressing {
        header: "7E0".into(),
        receive: "7E8".into(),
        flow_control: false,
    };
    // Writing services are refused before anything is sent.
    assert!(matches!(
        elm.read_manufacturer(&to, 0x2E, &[0x01, 0x02]),
        Err(ObdError::Refused("blocked_write"))
    ));
    // An identifier the unit does not know: a refusal, not a link problem.
    assert!(matches!(
        elm.read_manufacturer(&to, 0x21, &[0x99]),
        Err(ObdError::NegativeResponse(0x31))
    ));
}

/// The fault watch against the simulator: the codes the car
/// already had are learned, and a new one (`ATSIMDTC`) is reported once.
#[test]
fn fault_watch_notices_a_new_code() {
    use obd_core::fault_watch::FaultWatch;
    let codes = |l: Vec<Dtc>| l.into_iter().map(|d| d.0).collect::<Vec<_>>();
    let mut elm = demo(false);
    elm.connect_vehicle().expect("vehicle");
    let mut w = FaultWatch::new();
    let r = elm.read_readiness().unwrap();
    assert!(w.status(r.mil_on, r.dtc_count));
    let (s, p) = (
        codes(elm.read_stored_dtcs().unwrap()),
        codes(elm.read_pending_dtcs().unwrap()),
    );
    assert!(w.codes(&s, &p).is_empty());

    let dtc = obd_core::safety::CheckedCommand::new_for_demo("ATSIMDTC").unwrap();
    elm.send_checked(&dtc, std::time::Duration::from_millis(300))
        .unwrap();
    let r = elm.read_readiness().unwrap();
    assert!(w.status(r.mil_on, r.dtc_count), "the code count went up");
    let (s, p) = (
        codes(elm.read_stored_dtcs().unwrap()),
        codes(elm.read_pending_dtcs().unwrap()),
    );
    let faults = w.codes(&s, &p);
    assert_eq!(faults.len(), 1);
    assert_eq!(
        (faults[0].kind, faults[0].code.as_str()),
        ("dtc_stored", "P0302")
    );
    assert!(w.codes(&s, &p).is_empty());
}

#[test]
fn several_units_and_refusals_do_not_hide_the_engine_unit() {
    // ISO 9141-2 car with two units: the first answers zeros.
    let t = ScriptedTransport::new()
        .expect("ATZ", "ELM327 v1.4b\r\r>")
        .expect("ATI", "ELM327 v1.4b\r\r>")
        .expect("0100", "41 00 BE 1F A8 13\r41 00 80 00 00 00\r\r>")
        .expect("ATDPN", "A3\r\r>")
        .expect("ATDP", "AUTO, ISO 9141-2\r\r>")
        .expect("0120", "NO DATA\r\r>")
        // Readiness: light on and 2 codes in the second unit.
        .expect("0101", "41 01 00 00 00 00\r41 01 82 07 65 01\r\r>")
        // Mode 07 refused, mode 0A not supported: stored codes still shown.
        .expect("03", "43 01 33 02 20 00 00\r\r>")
        .expect("07", "7F 07 11\r\r>")
        .expect("0A", "NO DATA\r\r>")
        // Clear: gearbox says 0 rpm first, the engine turns.
        .expect("010C", "41 0C 00 00\r41 0C 0F A0\r\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.initialize().unwrap();
    let r = elm.read_readiness().unwrap();
    assert!(r.mil_on);
    assert_eq!(r.dtc_count, 2);
    assert!(
        r.monitors
            .iter()
            .any(|m| m.state != MonitorState::NotSupported)
    );
    assert_eq!(elm.read_stored_dtcs().unwrap().len(), 2);
    assert!(elm.read_pending_dtcs().unwrap().is_empty());
    assert_eq!(elm.read_permanent_dtcs_checked().unwrap(), None);
    assert!(matches!(
        elm.clear_dtcs(),
        Err(ObdError::Refused("engine_running"))
    ));
}

#[test]
fn setup_goes_on_when_the_clone_does_not_know_atdpn() {
    // First ATI unanswered, then ATDPN answered with "?": the setup must
    // still reach the reset instead of failing with a timeout.
    let transport = ScriptedTransport::new()
        .expect("ATI", "")
        .expect("ATDPN", "?\r\r>")
        .expect("ATZ", "ELM327 v1.5\r>")
        .expect("ATE0", "OK\r>")
        .expect("ATL0", "OK\r>")
        .expect("ATS1", "OK\r>")
        .expect("ATH0", "OK\r>")
        .expect("ATAT1", "OK\r>")
        .expect("ATI", "ELM327 v1.5\r>")
        .expect("ATSP0", "OK\r>");
    let mut elm = Elm327::new(Box::new(transport), fast_config());
    elm.setup_adapter().unwrap();
    assert_eq!(elm.info.version, "ELM327 v1.5");
}

#[test]
fn clear_waits_for_a_unit_that_answers_response_pending() {
    let stopped = |reply: &str| {
        ScriptedTransport::new()
            .expect("010C", "010C\r41 0C 00 00\r\r>")
            .expect("010D", "010D\r41 0D 00\r\r>")
            .expect("04", reply)
    };
    // 7F 04 78 first, the confirmation arrives later.
    let mut elm = Elm327::new(
        Box::new(stopped("04\r7F 04 78\r\r>\u{1}44\r\r>")),
        fast_config(),
    );
    assert!(elm.clear_dtcs().is_ok());
    // Some transports deliver both prompt-delimited replies in one read.
    let mut elm = Elm327::new(Box::new(stopped("04\r7F 04 78\r\r>44\r\r>")), fast_config());
    assert!(elm.clear_dtcs().is_ok());
    // Still pending at the end of the wait: not confirmed.
    let mut elm = Elm327::new(Box::new(stopped("04\r7F 04 78\r\r>")), fast_config());
    assert!(matches!(
        elm.clear_dtcs(),
        Err(ObdError::NegativeResponse(0x78))
    ));
}

#[test]
fn an_endless_answer_is_cut_off() {
    let flood = "A".repeat(70 * 1024);
    let transport = ScriptedTransport::new().expect("ATI", &flood);
    let mut elm = Elm327::new(Box::new(transport), fast_config());
    assert!(matches!(
        elm.raw_command("ATI", std::time::Duration::from_millis(500)),
        Err(ObdError::Parse(_))
    ));
}

#[test]
fn freeze_frame_values_come_from_the_unit_that_reported_the_code() {
    // The transmission (7E9) also answers mode 02, and first; its RPM and its
    // frame number 1 must not be mixed into the engine's frame zero.
    let transport = ScriptedTransport::new()
        .expect("ATH1", "OK\r>")
        .expect("020200", "7E9 05 42 02 00 03 00\r7E8 05 42 02 00 03 01\r>")
        .expect("020C00", "7E9 05 42 0C 00 0F A0\r7E8 05 42 0C 00 24 B8\r>")
        .expect("020D00", "7E8 04 42 0D 01 50\r>")
        .expect("ATH0", "OK\r>");
    let mut elm = Elm327::new(Box::new(transport), fast_config());
    elm.info.protocol_number = "A6".into();
    assert_eq!(
        elm.read_freeze_frame_dtc().unwrap(),
        Some(Dtc("P0301".into()))
    );
    // 0x24B8 / 4 = 2350 rpm (engine); the transmission would say 1000.
    assert_eq!(elm.read_freeze_frame_pid(0x0C).unwrap().value, 2350.0);
    // Only a frame-one answer exists for speed: it is not frame zero.
    assert!(matches!(
        elm.read_freeze_frame_pid(0x0D),
        Err(ObdError::NoData)
    ));
}

#[test]
fn freeze_frame_ignores_a_frame_that_is_not_the_first() {
    let transport = ScriptedTransport::new()
        .expect("ATH1", "OK\r>")
        .expect("020200", "7E8 05 42 02 01 01 71\r>")
        .expect("ATH0", "OK\r>");
    let mut elm = Elm327::new(Box::new(transport), fast_config());
    elm.info.protocol_number = "A6".into();
    assert!(matches!(elm.read_freeze_frame_dtc(), Err(ObdError::NoData)));
}

/// Passes everything to a scripted adapter and keeps a copy of the commands.
struct Spy(ScriptedTransport, Arc<Mutex<Vec<String>>>);

impl obd_core::transport::Transport for Spy {
    fn write_all(&mut self, data: &[u8]) -> obd_core::Result<()> {
        self.1
            .lock()
            .unwrap()
            .push(String::from_utf8_lossy(data).trim().to_string());
        self.0.write_all(data)
    }
    fn read(&mut self, buf: &mut [u8], timeout: std::time::Duration) -> obd_core::Result<usize> {
        self.0.read(buf, timeout)
    }
    fn describe(&self) -> String {
        self.0.describe()
    }
}

#[test]
fn reads_onix_oil_temperature_from_its_engine_module() {
    use obd_core::maker;

    let transport = ScriptedTransport::new()
        .expect("ATSHDA11F1", "OK\r>")
        .expect("ATCRA18DAF111", "OK\r>")
        .expect("22005C", "62 00 5C 6E\r>")
        .expect("ATSHDB33F1", "OK\r>")
        .expect("ATCRA", "OK\r>");
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut elm = Elm327::new(Box::new(Spy(transport, log.clone())), fast_config());
    elm.info.protocol_number = "7".into();
    let oil = maker::params("chevrolet-onix-br", Some(2022), "en-US").remove(0);
    let request = maker::request_of(&oil.key).unwrap();
    assert_eq!(
        maker::read(&mut elm, request, std::slice::from_ref(&oil.key)).unwrap(),
        vec![(oil.key, 70.0)]
    );
    elm.finish_live_reading();
    assert_eq!(
        *log.lock().unwrap(),
        [
            "ATSHDA11F1",
            "ATCRA18DAF111",
            "22005C",
            "ATSHDB33F1",
            "ATCRA"
        ]
    );
}

#[test]
fn finishing_the_reading_gives_the_adapter_back_with_standard_addressing() {
    use obd_core::elm327::Addressing;
    let transport = ScriptedTransport::new()
        .expect("ATSH7E1", "OK\r>")
        .expect("ATCRA7E9", "OK\r>")
        .expect("ATFCSH7E1", "OK\r>")
        .expect("ATFCSD300000", "OK\r>")
        .expect("ATFCSM1", "OK\r>")
        .expect("2201 00", "62 01 00 00 01\r>")
        .expect("ATSH7DF", "OK\r>")
        .expect("ATCRA", "OK\r>")
        .expect("ATFCSM0", "OK\r>");
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut elm = Elm327::new(Box::new(Spy(transport, log.clone())), fast_config());
    elm.info.protocol_number = "A6".into();
    let to = Addressing {
        header: "7E1".into(),
        receive: "7E9".into(),
        flow_control: true,
    };
    elm.read_manufacturer(&to, 0x22, &[0x01, 0x00])
        .expect("maker read");
    let before = log.lock().unwrap().len();
    // The reading ends (pause or disconnect) right after the manufacturer read.
    elm.finish_live_reading();
    let sent = log.lock().unwrap().clone();
    assert_eq!(sent[before..], ["ATSH7DF", "ATCRA", "ATFCSM0"]);
    elm.finish_live_reading(); // nothing left to restore: sends nothing more
    assert_eq!(log.lock().unwrap().len(), sent.len());
}

/// Connects to the simulator (a CAN 11/500 car) remembering `remembered` and
/// returns the adapter info and the commands sent.
fn connect_remembering(
    remembered: &str,
    quirky: bool,
) -> (obd_core::elm327::AdapterInfo, Vec<String>) {
    let sim = Simulator::new(SimulatorOptions {
        quirky,
        ..Default::default()
    });
    let config = ElmConfig {
        remembered_protocol: remembered.into(),
        ..fast_config()
    };
    let sent = Arc::new(Mutex::new(Vec::new()));
    let log = sent.clone();
    let mut elm = Elm327::new(Box::new(sim), config);
    elm.set_logger(Box::new(move |direction, text| {
        if direction == LogDirection::Tx {
            log.lock().unwrap().push(text.to_owned());
        }
    }));
    let info = elm.initialize().expect("initialize").clone();
    let sent = sent.lock().unwrap().clone();
    (info, sent)
}

#[test]
fn remembered_protocol_skips_the_automatic_search() {
    for quirky in [false, true] {
        let (info, sent) = connect_remembering("A6", quirky);
        assert_eq!(info.remembered_protocol, Some(true));
        assert_eq!(info.protocol_number, "6");
        assert!(info.supported_pids.contains(&0x0C));
        let tp = sent.iter().position(|c| c == "ATTP6").expect("ATTP6 sent");
        let first = sent.iter().position(|c| c == "0100").expect("0100 sent");
        assert!(tp < first, "{sent:?}");
        // Only the temporary choice: nothing saved in the adapter but the
        // automatic mode of the setup (rule P2).
        assert!(
            sent.iter()
                .filter(|c| c.starts_with("ATSP"))
                .all(|c| c == "ATSP0")
        );
        assert_eq!(sent.iter().filter(|c| *c == "0100").count(), 1, "{sent:?}");
    }
}

#[test]
fn wrong_remembered_protocol_falls_back_to_the_automatic_search() {
    // Same adapter, another car: protocol 7 (CAN 29/500) gets no answer.
    for remembered in ["7", "3"] {
        let (info, sent) = connect_remembering(remembered, false);
        assert_eq!(info.remembered_protocol, Some(false));
        assert_eq!(info.protocol_number, "A6");
        assert!(info.supported_pids.contains(&0x0C));
        let tp = sent
            .iter()
            .position(|c| *c == format!("ATTP{remembered}"))
            .unwrap();
        let back = sent.iter().rposition(|c| c == "ATSP0").unwrap();
        assert!(tp < back, "{sent:?}");
        assert_eq!(sent.iter().filter(|c| *c == "0100").count(), 2, "{sent:?}");
    }
}

#[test]
fn no_or_invalid_remembered_protocol_searches_as_before() {
    for remembered in ["", "0", "Z", "ATZ"] {
        let (info, sent) = connect_remembering(remembered, false);
        assert_eq!(info.remembered_protocol, None);
        assert_eq!(info.protocol_number, "A6");
        assert!(!sent.iter().any(|c| c.starts_with("ATTP")), "{sent:?}");
    }
}

#[test]
fn chosen_protocol_ignores_the_remembered_one() {
    let sim = Simulator::new(SimulatorOptions::default());
    let config = ElmConfig {
        protocol: "6".into(),
        remembered_protocol: "7".into(),
        ..fast_config()
    };
    let mut elm = Elm327::new(Box::new(sim), config);
    let info = elm.initialize().expect("initialize");
    assert_eq!(info.remembered_protocol, None);
    assert_eq!(info.protocol_number, "6");
}

#[test]
fn remembered_protocol_refused_by_a_clone_searches_as_before() {
    let t = ScriptedTransport::new()
        .expect("ATZ", "ELM327 v1.5\r\r>")
        .expect("ATI", "ELM327 v1.5\r\r>")
        .expect("ATTP7", "?\r\r>")
        .expect("0100", "SEARCHING...\r41 00 BE 1F A8 13\r\r>")
        .expect("ATDPN", "A7\r\r>")
        .expect("ATDP", "AUTO, ISO 15765-4 (CAN 29/500)\r\r>")
        .expect("0120", "NO DATA\r\r>");
    let config = ElmConfig {
        remembered_protocol: "7".into(),
        ..fast_config()
    };
    let mut elm = Elm327::new(Box::new(t), config);
    let info = elm.initialize().unwrap();
    assert_eq!(info.remembered_protocol, None);
    assert_eq!(info.protocol_number, "A7");
}

#[test]
fn remembered_protocol_on_a_real_can_29_car() {
    // Onix-like car: CAN 29/500 answers right away on the remembered protocol.
    let t = ScriptedTransport::new()
        .expect("ATZ", "ELM327 v2.3\r\r>")
        .expect("ATI", "ELM327 v2.3\r\r>")
        .expect("ATTP7", "OK\r\r>")
        .expect("0100", "41 00 BE 3F A8 13\r\r>")
        .expect("ATDPN", "7\r\r>")
        .expect("ATDP", "ISO 15765-4 (CAN 29/500)\r\r>")
        .expect("0120", "NO DATA\r\r>");
    let config = ElmConfig {
        remembered_protocol: "7".into(),
        ..fast_config()
    };
    let mut elm = Elm327::new(Box::new(t), config);
    let info = elm.initialize().unwrap();
    assert_eq!(info.remembered_protocol, Some(true));
    assert!(info.is_can());
}

#[test]
fn tool_restore_requires_acknowledgements_and_always_tries_reset() {
    for (defaults, reset, expected) in [
        ("OK\r>", "ELM327 v1.5\r>", true),
        ("?\r>", "ELM327 v1.5\r>", false),
        ("", "ELM327 v1.5\r>", false),
        ("OK\r>", "?\r>", false),
        ("OK\r>", "ATZ\r>", false),
    ] {
        let transport = ScriptedTransport::new()
            .expect("ATD", defaults)
            .expect("ATZ", reset);
        let mut elm = Elm327::new(Box::new(transport), fast_config());
        let commands = Arc::new(Mutex::new(Vec::new()));
        let sent = commands.clone();
        elm.set_logger(Box::new(move |direction, text| {
            if matches!(direction, LogDirection::Tx) {
                sent.lock().unwrap().push(text.to_owned());
            }
        }));
        assert_eq!(elm.restore_tool_defaults().is_ok(), expected);
        assert_eq!(*commands.lock().unwrap(), ["ATD", "ATZ"]);
    }
}

#[test]
fn clear_rejects_zero_without_end_of_reply() {
    for (rpm, speed, config) in [
        ("41 0C 00 00\r", "41 0D 00\r>", fast_config()),
        ("41 0C 00 00\r>", "41 0D 00\r", fast_config()),
        ("41 0C 00 00\r", "41 0D 00\r>", ElmConfig::default()),
    ] {
        let transport = ScriptedTransport::new()
            .expect("010C", rpm)
            .expect("010D", speed)
            .expect("ATI", "ELM327 v1.5\r>")
            .expect("04", "44\r>");
        let mut elm = Elm327::new(Box::new(transport), config);
        let commands = Arc::new(Mutex::new(Vec::new()));
        let sent = commands.clone();
        elm.set_logger(Box::new(move |direction, text| {
            if matches!(direction, LogDirection::Tx) {
                sent.lock().unwrap().push(text.to_owned());
            }
        }));
        assert!(matches!(
            elm.clear_dtcs(),
            Err(ObdError::Refused("engine_unknown"))
        ));
        assert!(
            !commands
                .lock()
                .unwrap()
                .iter()
                .any(|command| command == "04")
        );
    }

    // A positive line can still show rotation without authorizing any write.
    let transport = ScriptedTransport::new().expect("010C", "41 0C 0F A0\r");
    let mut elm = Elm327::new(Box::new(transport), fast_config());
    assert!(matches!(
        elm.clear_dtcs(),
        Err(ObdError::Refused("engine_running"))
    ));
}

#[test]
fn clear_handles_mixed_no_data_or_truncated_rpm_frames() {
    // A complete reply can include NO DATA from a non-answering ECU.
    let t = ScriptedTransport::new()
        .expect("010C", "41 0C 00 00\rNO DATA\r>")
        .expect("010D", "41 0D 00\r>")
        .expect("04", "44\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert!(elm.clear_dtcs().is_ok());

    // Truncated secondary ECU frame before a valid engine RPM frame does not abort early.
    let t = ScriptedTransport::new().expect("010C", "41 0C 00\r41 0C 0F A0\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert!(matches!(
        elm.clear_dtcs(),
        Err(ObdError::Refused("engine_running"))
    ));

    // A zero reading cannot prove a stop when a unit's reading is incomplete.
    for (rpm_reply, speed_reply) in [
        ("41 0C 00\r41 0C 00 00\r>", "41 0D 00\r>"),
        ("41 0C 00 00\r>", "41 0D\r41 0D 00\r>"),
        ("41\r41 0C 00 00\r>", "41 0D 00\r>"),
        ("41 0C 0\r41 0C 00 00\r>", "41 0D 00\r>"),
    ] {
        let transport = ScriptedTransport::new()
            .expect("010C", rpm_reply)
            .expect("010D", speed_reply);
        let mut elm = Elm327::new(Box::new(transport), fast_config());
        assert!(matches!(
            elm.clear_dtcs(),
            Err(ObdError::Refused("engine_unknown"))
        ));
    }

    // When all RPM frames are truncated, an error is still returned.
    let t = ScriptedTransport::new().expect("010C", "41 0C 00\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert!(matches!(elm.clear_dtcs(), Err(ObdError::Parse(_))));
}

#[test]
fn read_pid_values_prefers_complete_frame_when_support_mask_is_zero() {
    // PID 0x34 (4 bytes, support_mask == 0): truncated 2-byte frame precedes full 4-byte frame.
    let t = ScriptedTransport::new().expect("0134", "41 34 80 00\r41 34 80 00 80 00\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    let values = elm.read_pid_values(0x34).unwrap();
    assert_eq!(
        values,
        [
            ("wb_lambda_s1".to_owned(), 1.0),
            ("wb_current_s1".to_owned(), 0.0),
        ]
    );
}

#[test]
fn failed_ath1_on_interleaved_reply_does_not_schedule_ath0() {
    let t = ScriptedTransport::new()
        .expect(
            "03",
            "00A\r0: 43 04 01 33 02 20\r00A\r0: 43 04 07 00 07 01\r1: 03 00 11 00\r1: 07 02 07 03\r>",
        )
        .expect("ATH1", "?\r>")
        .expect("010D", "41 0D 32\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.info.protocol_number = "6".into();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let log = sent.clone();
    elm.set_logger(Box::new(move |dir, text| {
        if dir == LogDirection::Tx {
            log.lock().unwrap().push(text.to_owned());
        }
    }));
    assert!(matches!(
        elm.read_stored_dtcs(),
        Err(ObdError::UnknownCommand)
    ));
    assert_eq!(elm.read_pid(0x0D).unwrap().value, 50.0);
    let tx = sent.lock().unwrap();
    assert!(
        !tx.iter().any(|cmd| cmd == "ATH0"),
        "unexpected ATH0 in {tx:?}"
    );
}

#[test]
fn read_live_pids_preserves_negative_response_with_headers() {
    let t = ScriptedTransport::new()
        .expect("ATH1", "OK\r>")
        .expect("010C", "7E8 03 7F 01 12\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    elm.info.protocol_number = "6".into();
    assert!(matches!(
        elm.read_live_pids(&[0x0C]),
        Err(ObdError::NegativeResponse(0x12))
    ));
}

#[test]
fn ambiguous_stop_proof_never_transmits_clear() {
    for (rpm, speed) in [
        ("41 0C 00 00 41 0C 10 00", "41 0D 00"),
        ("41 0C 00 00", "410D00410D32"),
        ("41 0C 00 00\0", "41 0D 00"),
        ("410C0000", "41 0D 00\r?garbled"),
        ("410C0000\r41 0C 00 00 FF", "410D00"),
    ] {
        let t = ScriptedTransport::new()
            .expect("010C", &format!("{rpm}\r>"))
            .expect("010D", &format!("{speed}\r>"))
            .expect("04", "44\r>");
        let mut elm = Elm327::new(Box::new(t), fast_config());
        let sent = Arc::new(Mutex::new(vec![]));
        let log = sent.clone();
        elm.set_logger(Box::new(move |d, s| {
            if matches!(d, LogDirection::Tx) {
                log.lock().unwrap().push(s.to_owned())
            }
        }));
        assert!(elm.clear_dtcs().is_err(), "{rpm:?} {speed:?}");
        assert!(!sent.lock().unwrap().iter().any(|c| c == "04"));
    }
}

#[test]
fn changing_connection_revokes_confirmation_after_reads() {
    let t = ScriptedTransport::new()
        .expect("010C", "410C0000\r>")
        .expect("010D", "410D00\r>")
        .expect("04", "44\r>");
    let mut elm = Elm327::new(Box::new(t), fast_config());
    assert!(matches!(
        elm.clear_dtcs_if(|| false),
        Err(ObdError::NotConnected)
    ));
}

#[test]
fn monitor_and_code_quality_are_independent_of_reply_order() {
    use obd_core::elm327::DtcQuality;
    for reverse in [false, true] {
        let pair = |a: &str, b: &str| {
            if reverse {
                format!("{b}\r{a}\r>")
            } else {
                format!("{a}\r{b}\r>")
            }
        };
        let t = ScriptedTransport::new()
            .expect("0101", &pair("41 01 00 07 05 05", "41 01 00 07 05 00"));
        let mut elm = Elm327::new(Box::new(t), fast_config());
        let r = elm.read_readiness().unwrap();
        assert_eq!(
            r.monitors
                .iter()
                .filter(|m| m.state == MonitorState::Incomplete)
                .count(),
            2
        );
        assert_eq!(r.units.len(), 2);
        for mode in [3, 7, 10] {
            let p = mode + 0x40;
            for payload in ["00", "01 03 01"] {
                let reply = pair(&format!("{p:02X} {payload}"), &format!("{p:02X} 01 03"));
                let t = ScriptedTransport::new().expect(&format!("{mode:02X}"), &reply);
                let mut elm = Elm327::new(Box::new(t), fast_config());
                elm.info.protocol_number = "6".into();
                let result = elm.read_dtc_service(mode).unwrap();
                assert_eq!(result.quality, DtcQuality::Partial);
                assert_eq!(result.codes.len(), usize::from(payload != "00"));
            }
        }
    }
}
#[test]
fn later_reset_is_not_partial_support() {
    for banner in ["LV RESET", "ELM327 v1.5"] {
        let t = ScriptedTransport::new()
            .expect("0100", "41 00 00 08 00 01\r>")
            .expect("ATDPN", "A6\r>")
            .expect("ATDP", "CAN\r>")
            .expect("0120", &format!("{banner}\r>"));
        let mut elm = Elm327::new(Box::new(t), fast_config());
        assert!(matches!(elm.connect_vehicle(), Err(ObdError::AdapterReset)));
        assert_eq!(elm.vehicle_contacts(), 0);
    }
}

#[test]
fn incomplete_second_unit_or_invalid_count_is_not_empty_success() {
    use obd_core::elm327::DtcQuality;
    for reply in [
        "43 00\r00A\r0: 43 04 03 01 03 02\r>",
        "43 01 00 00\r>",
        "43 00\r1: 00 00\r>",
        "43 00\rGARBLED\r>",
    ] {
        let t = ScriptedTransport::new().expect("03", reply);
        let mut elm = Elm327::new(Box::new(t), fast_config());
        elm.info.protocol_number = "6".into();
        assert_eq!(
            elm.read_dtc_service(3).unwrap().quality,
            DtcQuality::Partial,
            "{reply:?}"
        );
    }
}

#[test]
fn cancellation_during_logging_blocks_the_actual_clear_write() {
    use obd_core::transport::Transport;
    use std::sync::atomic::{AtomicBool, Ordering};
    struct Spy(ScriptedTransport);
    impl Transport for Spy {
        fn write_all(&mut self, data: &[u8]) -> obd_core::Result<()> {
            assert_ne!(data, b"04\r");
            self.0.write_all(data)
        }
        fn read(
            &mut self,
            buf: &mut [u8],
            timeout: std::time::Duration,
        ) -> obd_core::Result<usize> {
            self.0.read(buf, timeout)
        }
        fn describe(&self) -> String {
            "test".into()
        }
    }
    for cancel in [false, true] {
        let t = ScriptedTransport::new()
            .expect("010C", "410C0000\r>")
            .expect("010D", "410D00\r>");
        let mut elm = Elm327::new(Box::new(Spy(t)), fast_config());
        let flag = Arc::new(AtomicBool::new(false));
        if cancel {
            elm.set_cancellation(flag.clone());
        }
        let changed = flag.clone();
        elm.set_logger(Box::new(move |dir, cmd| {
            if dir == LogDirection::Tx && cmd == "04" {
                changed.store(true, Ordering::Release);
            }
        }));
        assert!(matches!(
            elm.clear_dtcs_if(|| cancel || !flag.load(Ordering::Acquire)),
            Err(ObdError::NotConnected)
        ));
    }
}

#[test]
fn only_unambiguous_pairs_prove_a_stop() {
    let mut stops = 0;
    let mut count = 0;
    for (i, rpm) in [
        "41 0C 00 00",
        "410C0000",
        "41 0C 00 00\r41 0C 00 00",
        "41 0C 00 01",
        "41 0C 01 00\r41 0C 00 00",
        "41 0C 00 00\r41 0C 01 00",
        "NO DATA",
        "7F 01 11",
        "41 0C 00",
        "LV RESET",
        "41 0C 00 00\rBUS ERROR",
        "41 0C 00 00\r7F 01 11",
    ]
    .iter()
    .enumerate()
    {
        for (j, speed) in [
            "41 0D 00",
            "410D00",
            "41 0D 00\r41 0D 00",
            "41 0D 01",
            "41 0D 32\r41 0D 00",
            "41 0D 00\r41 0D 32",
            "NO DATA",
            "7F 01 11",
            "41 0D",
            "ELM327 v1.5",
            "41 0D 00\rBUS ERROR",
            "41 0D 00\r7F 01 11",
        ]
        .iter()
        .enumerate()
        {
            let t = ScriptedTransport::new()
                .expect("010C", &format!("{rpm}\r>"))
                .expect("010D", &format!("{speed}\r>"));
            let mut e = Elm327::new(Box::new(t), ElmConfig::default());
            let result = e.engine_running();
            let stopped = matches!(result, Ok(false));
            if stopped {
                stops += 1;
            }
            count += 1;
            assert_eq!(stopped, i < 3 && j < 3, "{i},{j}: {result:?}");
        }
    }
    assert_eq!((count, stops), (144, 9));
}
