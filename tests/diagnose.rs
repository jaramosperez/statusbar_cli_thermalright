//! Replays the `diagnose` / `diagnose-agy` output recorded from Python
//! (tests/fixtures/python/generate_diagnose_fixtures.py).

mod common;

use chrono::{TimeZone, Utc};
use statusbar::diagnose::{format_agy_summary, format_tool_summary};
use statusbar::models::ToolStatus;

use common::{fixture_dir, read_json};

#[test]
fn diagnose_output_matches_python() {
    let cases = read_json(&fixture_dir("diagnose_cases.json"));
    let now = Utc.with_ymd_and_hms(2026, 11, 30, 15, 7, 42).unwrap();
    for c in cases["all"].as_array().unwrap() {
        let titles = ["Claude Code", "Cursor", "Antigravity"];
        let got: String = c[0]
            .as_array()
            .unwrap()
            .iter()
            .zip(titles)
            .map(|(s, t)| {
                let st: ToolStatus = serde_json::from_value(s.clone()).unwrap();
                format_tool_summary(t, &st, now) + "\n"
            })
            .collect();
        assert_eq!(got, c[1].as_str().unwrap());
    }
    for c in cases["agy"].as_array().unwrap() {
        let st: ToolStatus = serde_json::from_value(c[0].clone()).unwrap();
        let got = format_agy_summary(c[1].as_str(), &st, c[2].as_str(), now) + "\n";
        assert_eq!(got, c[3].as_str().unwrap());
    }
}
