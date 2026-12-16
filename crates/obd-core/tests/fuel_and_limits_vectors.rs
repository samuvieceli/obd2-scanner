use std::collections::HashMap;

use obd_core::fuel::{
    FuelMethod, FuelProps, blend, fuel_props, fuel_reading, instant_economy, is_diesel_fuel,
    is_valid_fuel,
};
use obd_core::interpret::RUNNING_RPM;
use obd_core::session::FuelSnapshot;
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/fuel_and_limits_vectors.json");

fn parse_num(v: &Value) -> Option<f64> {
    match v {
        Value::Null => None,
        Value::Number(n) => n.as_f64(),
        Value::String(s) => match s.as_str() {
            "NaN" => Some(f64::NAN),
            "Infinity" => Some(f64::INFINITY),
            "-Infinity" => Some(f64::NEG_INFINITY),
            other => panic!("unexpected numeric token: {other}"),
        },
        other => panic!("unexpected value: {other}"),
    }
}

fn props_from(v: &Value) -> FuelProps {
    let a = v.as_array().expect("props array");
    FuelProps {
        afr: parse_num(&a[0]).unwrap(),
        density: parse_num(&a[1]).unwrap(),
        lhv: parse_num(&a[2]).unwrap(),
    }
}

fn assert_close(label: &str, got: f64, exp: f64, tol: f64) {
    assert!(
        (got - exp).abs() <= tol,
        "{label}: got {got}, expected {exp} (tol {tol})"
    );
}

#[test]
fn shared_fuel_and_limit_vectors_match_core() {
    let root: Value = serde_json::from_str(FIXTURE).expect("valid JSON fixture");
    let tol = root["tol"].as_f64().unwrap();

    for case in root["blend_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let got = blend(
            props_from(&case["a"]),
            props_from(&case["b"]),
            parse_num(&case["pct"]).unwrap(),
        );
        let exp = props_from(&case["expected"]);
        assert_close(&format!("blend.{name}.afr"), got.afr, exp.afr, tol);
        assert_close(
            &format!("blend.{name}.density"),
            got.density,
            exp.density,
            tol,
        );
        assert_close(&format!("blend.{name}.lhv"), got.lhv, exp.lhv, tol);
    }

    for case in root["fuel_cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let region = case["region"].as_str().unwrap();
        let eth = parse_num(&case["ethanol"]);
        assert_eq!(
            is_valid_fuel(id),
            case["valid"].as_bool().unwrap(),
            "valid {id}"
        );
        assert_eq!(
            is_diesel_fuel(id),
            case["diesel"].as_bool().unwrap(),
            "diesel {id}"
        );
        let got = fuel_props(id, eth, region);
        if case["props"].is_null() {
            assert!(got.is_none(), "expected None for {id}");
        } else {
            let got = got.unwrap_or_else(|| panic!("expected Some for {id}"));
            let exp = props_from(&case["props"]);
            assert_close(&format!("fuel.{id}.afr"), got.afr, exp.afr, tol);
            assert_close(&format!("fuel.{id}.density"), got.density, exp.density, tol);
            assert_close(&format!("fuel.{id}.lhv"), got.lhv, exp.lhv, tol);
        }
    }

    for case in root["reading_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let vals: HashMap<String, f64> = case["v"]
            .as_object()
            .unwrap()
            .iter()
            .filter_map(|(k, v)| parse_num(v).map(|n| (k.clone(), n)))
            .collect();
        let snap = (!case["s"].is_null()).then(|| {
            let s = &case["s"];
            FuelSnapshot {
                fuel: s["fuel"].as_str().unwrap().into(),
                fuel_region: s["region"].as_str().unwrap().into(),
                displacement_l: parse_num(&s["disp"]),
                volumetric_eff: parse_num(&s["ve"]),
                turbo: s["turbo"].as_bool(),
                allow_map: s["allowMap"].as_bool(),
                maf_factor: parse_num(&s["mafFactor"]).unwrap(),
                maf_calibrated: false,
                map_calibrated: false,
            }
        });
        let got = fuel_reading(|k| vals.get(k).copied(), snap.as_ref());
        if case["expected"].is_null() {
            assert!(got.is_none(), "reading.{name}: expected None, got {got:?}");
        } else {
            let got = got.unwrap_or_else(|| panic!("reading.{name}: expected Some"));
            let exp = &case["expected"];
            let exp_method = exp["method"].as_str().map(|m| match m {
                "pid" => FuelMethod::Pid,
                "maf" => FuelMethod::Maf,
                "map" => FuelMethod::Map,
                other => panic!("unknown method {other}"),
            });
            assert_eq!(got.method, exp_method, "reading.{name}.method");
            assert_close(
                &format!("reading.{name}.lph"),
                got.lph,
                parse_num(&exp["lph"]).unwrap(),
                tol,
            );
        }
    }

    for case in root["economy_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let got = instant_economy(parse_num(&case["lph"]), parse_num(&case["speed"]));
        match parse_num(&case["expected"]) {
            None => assert!(got.is_none(), "economy.{name}: expected None, got {got:?}"),
            Some(exp) => assert_close(&format!("economy.{name}"), got.unwrap(), exp, tol),
        }
    }

    assert_eq!(RUNNING_RPM, 400.0);
}
