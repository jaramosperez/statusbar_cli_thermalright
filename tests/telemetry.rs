//! Replays the LibreHardwareMonitor parsing cases recorded from Python
//! (tests/fixtures/python/generate_telemetry_fixtures.py).

mod common;

use serde_json::{json, Value};
use statusbar::collectors::telemetry::{parse_celsius, parse_percent, walk_lhm_tree, LhmSensors};

use common::{fixture_dir, read_json};

#[test]
fn lhm_parsing_matches_python() {
    let cases = read_json(&fixture_dir("telemetry_cases.json"));
    let mut failures = Vec::new();
    for (i, c) in cases["trees"].as_array().unwrap().iter().enumerate() {
        let mut found = LhmSensors::default();
        walk_lhm_tree(&c[0], &mut found, "");
        let got = json!({
            "cpu_temp_c": found.cpu_temp_c,
            "gpu_temp_c": found.gpu_temp_c,
            "gpu_percent": found.gpu_percent,
        });
        if got != c[1] {
            failures.push(format!("tree[{i}] rust={got} python={}", c[1]));
        }
    }
    for (key, f) in [
        ("celsius", parse_celsius as fn(&str) -> Option<f64>),
        ("percent", parse_percent),
    ] {
        for c in cases[key].as_array().unwrap() {
            let got = json!(f(c[0].as_str().unwrap()));
            let want: &Value = &c[1];
            if got != *want {
                failures.push(format!("{key}({}) rust={got} python={want}", c[0]));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
