//! Replays the scenarios recorded from the Python CursorCollector
//! (tests/fixtures/python/generate_cursor_fixtures.py) and compares every ToolStatus.

mod common;

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use chrono::{TimeZone, Utc};
use serde_json::Value;
use statusbar::collectors::cursor::{CursorApi, CursorCollector, HttpError};
use statusbar::collectors::ToolCollector;
use statusbar::models::ToolStatus;

use common::{fixture_dir, json_diff, read_json};

/// Fake Cursor endpoints answering from the recorded queue.
struct FakeApi {
    responses: Mutex<VecDeque<(u16, Value)>>,
    requests: Arc<Mutex<Vec<String>>>,
}

impl FakeApi {
    fn answer(&self, request: String) -> Result<Value, HttpError> {
        self.requests.lock().unwrap().push(request);
        let (code, body) = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected HTTP request");
        if (200..300).contains(&code) {
            Ok(body)
        } else {
            Err(HttpError::Status(code))
        }
    }
}

impl CursorApi for FakeApi {
    fn usage(&self, token: &str) -> Result<Value, HttpError> {
        self.answer(format!("GET https://cursor.com/api/usage Bearer {token}"))
    }

    fn team_spend(&self, api_key: &str) -> Result<Value, HttpError> {
        self.answer(format!(
            "POST https://api.cursor.com/teams/spend key={api_key}"
        ))
    }
}

#[test]
fn cursor_collector_matches_python() {
    let root = fixture_dir("cursor");
    let cases: BTreeMap<String, Value> =
        serde_json::from_value(read_json(&root.join("cases.json"))).unwrap();
    let base = Utc.with_ymd_and_hms(2026, 11, 30, 15, 7, 42).unwrap();
    let mut recorded: BTreeMap<String, Value> = BTreeMap::new();
    let mut failures = Vec::new();

    // "restore_then_expired" restores a snapshot from "local_usage_session": run that first.
    let mut names: Vec<&String> = cases.keys().collect();
    names.sort_by_key(|n| n.starts_with("restore"));
    for name in names {
        let case = &cases[name];
        let responses = case["responses"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (r[0].as_u64().unwrap() as u16, r[1].clone()))
            .collect();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let api = FakeApi {
            responses: Mutex::new(responses),
            requests: requests.clone(),
        };
        let api_key = case["api_key"].as_str().map(str::to_string);
        let mut collector = CursorCollector::new(
            root.join(case["db"].as_str().unwrap()),
            Some(root.join("home")),
            Box::new(api),
            api_key.clone(),
        );

        for (i, (step, expected)) in case["steps"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["expected"].as_array().unwrap())
            .enumerate()
        {
            let op = step[0].as_str().unwrap();
            if op == "restore" {
                let snap: ToolStatus =
                    serde_json::from_value(recorded[step[1].as_str().unwrap()].clone()).unwrap();
                collector.restore_cached_status(&snap);
                continue;
            }
            let now = base + chrono::Duration::seconds(step[1].as_i64().unwrap());
            let st = if op == "poll" {
                collector.poll_at(now)
            } else {
                collector.ingest_event_at(&step[2], now)
            };
            let actual = serde_json::to_value(&st).unwrap();
            for line in json_diff(&actual, expected) {
                failures.push(format!("{name}/{i} ({op}) {line}"));
            }
            recorded.insert(format!("{name}/{i}"), actual);
        }

        // Same endpoints, credentials and order as the Python collector.
        let want: Vec<String> = case["requests"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let url = r["url"].as_str().unwrap();
                if r["method"] == "POST" {
                    assert_eq!(r["body"], serde_json::json!({"page": 1, "pageSize": 10}));
                    format!("POST {url} key={}", api_key.as_deref().unwrap())
                } else {
                    format!("GET {url} {}", r["authorization"].as_str().unwrap())
                }
            })
            .collect();
        let got = requests.lock().unwrap().clone();
        if got != want {
            failures.push(format!("{name}: requests rust={got:?} python={want:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
