//! Replays the scenarios recorded from the Python ClaudeCodeCollector
//! (tests/fixtures/python/generate_claude_fixtures.py) and compares every ToolStatus.

use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{TimeZone, Utc};
use serde_json::Value;
use statusbar::collectors::claude::{ClaudeCodeCollector, UsageApi, UsageError};
use statusbar::collectors::ToolCollector;
use statusbar::models::ToolStatus;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/python/claude")
}

/// Fake OAuth endpoint: answers from the recorded queue and logs each request.
struct FakeApi {
    responses: Mutex<VecDeque<(u16, Value)>>,
    requests: Arc<Mutex<Vec<(String, String)>>>,
}

impl UsageApi for FakeApi {
    fn fetch(&self, token: &str, cli_version: &str) -> Result<Value, UsageError> {
        self.requests.lock().unwrap().push((
            format!("Bearer {token}"),
            format!("claude-code/{cli_version}"),
        ));
        let (code, body) = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected OAuth request");
        match code {
            429 => Err(UsageError::RateLimited),
            200..=299 => Ok(body),
            _ => Err(UsageError::Failed),
        }
    }
}

fn apply_mtimes() {
    let mtimes: BTreeMap<String, f64> =
        serde_json::from_str(&std::fs::read_to_string(root().join("mtimes.json")).unwrap())
            .unwrap();
    for (rel, ts) in mtimes {
        let t = UNIX_EPOCH + Duration::from_secs_f64(ts);
        File::options()
            .write(true)
            .open(root().join(rel))
            .unwrap()
            .set_modified(t)
            .unwrap();
        assert!(t < SystemTime::now());
    }
}

fn diff(actual: &Value, expected: &Value, path: &str, out: &mut Vec<String>) {
    match (actual, expected) {
        (Value::Object(a), Value::Object(e)) => {
            let keys: std::collections::BTreeSet<_> = a.keys().chain(e.keys()).collect();
            for k in keys {
                let p = format!("{path}.{k}");
                match (a.get(k), e.get(k)) {
                    (Some(x), Some(y)) => diff(x, y, &p, out),
                    (x, y) => out.push(format!("{p}: rust={x:?} python={y:?}")),
                }
            }
        }
        (Value::Number(x), Value::Number(y))
            if x.as_f64()
                .zip(y.as_f64())
                .is_some_and(|(x, y)| (x - y).abs() < 1e-9) => {}
        _ if actual == expected => {}
        _ => out.push(format!("{path}: rust={actual} python={expected}")),
    }
}

#[test]
fn claude_collector_matches_python() {
    apply_mtimes();
    let cases: BTreeMap<String, Value> =
        serde_json::from_str(&std::fs::read_to_string(root().join("cases.json")).unwrap()).unwrap();
    let base = Utc.with_ymd_and_hms(2026, 11, 30, 15, 7, 42).unwrap();
    let mut recorded: BTreeMap<String, Value> = BTreeMap::new();
    let mut failures = Vec::new();

    // Scenario order matters: "restore_then_oauth_error" restores a full_session snapshot.
    let order = [
        "full_session",
        "context_only_statusline",
        "restore_then_oauth_error",
        "stats_rate_limited",
        "missing_claude_dir",
    ];
    assert_eq!(order.len(), cases.len());
    for name in order {
        let case = &cases[name];
        let responses = case["oauth_responses"]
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
        let home = root().join(case["home"].as_str().unwrap()).join(".claude");
        let mut collector = ClaudeCodeCollector::new(home, Box::new(api), Duration::from_secs(120))
            .with_version_probe(|_| None)
            // Same fixed UTC-3 zone the Python generator uses.
            .with_utc_offset(chrono::FixedOffset::west_opt(3 * 3600).unwrap());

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
            let mut d = Vec::new();
            diff(&actual, expected, "$", &mut d);
            for line in d {
                failures.push(format!("{name}/{i} ({op}) {line}"));
            }
            recorded.insert(format!("{name}/{i}"), actual);
        }

        let want: Vec<(String, String)> = case["oauth_requests"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["authorization"].as_str().unwrap().to_string(),
                    r["user_agent"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        let got = requests.lock().unwrap().clone();
        if got != want {
            failures.push(format!(
                "{name}: OAuth requests rust={got:?} python={want:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
