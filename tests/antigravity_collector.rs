//! Replays what the Python Antigravity collector and quota parsers returned
//! (tests/fixtures/python/generate_antigravity_fixtures.py) and compares the results.

mod common;

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use chrono::{DateTime, TimeZone, Utc};
use serde_json::{json, Value};
use statusbar::collectors::antigravity::{AgRpc, AntigravityCollector};
use statusbar::collectors::antigravity_ls::http_status_message;
use statusbar::collectors::antigravity_quota::{
    detect_running, extract_rpc_quota, extract_statusline_quotas,
};
use statusbar::collectors::ToolCollector;
use statusbar::models::ToolStatus;

use common::{fixture_dir, json_diff, read_json};

fn base_now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 30, 15, 7, 42).unwrap()
}

fn setup() -> (std::path::PathBuf, Value) {
    let root = fixture_dir("antigravity");
    let mtimes = read_json(&root.join("mtimes.json"));
    for (rel, ts) in mtimes.as_object().unwrap() {
        let when = UNIX_EPOCH + Duration::from_secs_f64(ts.as_f64().unwrap());
        std::fs::File::options()
            .write(true)
            .open(root.join(rel))
            .unwrap()
            .set_modified(when)
            .unwrap();
    }
    let cases = read_json(&root.join("cases.json"));
    (root, cases)
}

#[test]
fn quota_parsers_match_python() {
    let (_, cases) = setup();
    let mut failures = Vec::new();
    for (i, c) in cases["rpc_quota_cases"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let (p, s, m) = extract_rpc_quota(&c[0], c[1].as_str());
        let got = json!([p, s, m]);
        for line in json_diff(&got, &c[2]) {
            failures.push(format!("rpc[{i}] {line}"));
        }
    }
    for (i, c) in cases["statusline_quota_cases"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let (p, s) = extract_statusline_quotas(&c[0], c[1].as_str(), base_now());
        for line in json_diff(&json!([p, s]), &c[2]) {
            failures.push(format!("statusline[{i}] {line}"));
        }
    }
    for c in cases["running_cases"].as_array().unwrap() {
        if detect_running(&c[0]) != c[1].as_bool().unwrap() {
            failures.push(format!("detect_running({}) != {}", c[0], c[1]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Fake LS answering from the recorded queue; errors mimic httpx's messages.
struct FakeRpc {
    responses: Mutex<VecDeque<(String, u16, Value)>>,
    requests: Arc<Mutex<Vec<Value>>>,
}

impl AgRpc for FakeRpc {
    fn call(&self, base_url: &str, path: &str, csrf: &str, body: &Value) -> Result<Value, String> {
        let url = format!("{base_url}{path}");
        self.requests
            .lock()
            .unwrap()
            .push(json!([url, csrf, csrf, body]));
        let (want, code, resp) = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected RPC call");
        assert!(path.ends_with(&want), "{path} != {want}");
        if (200..300).contains(&code) {
            Ok(resp)
        } else {
            Err(http_status_message(code, &url))
        }
    }
}

fn sub_root(v: &Value, root: &str) -> Value {
    match v {
        Value::String(s) => Value::String(s.replace("<ROOT>", root)),
        Value::Array(a) => Value::Array(a.iter().map(|x| sub_root(x, root)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), sub_root(x, root)))
                .collect(),
        ),
        other => other.clone(),
    }
}

#[test]
fn antigravity_collector_matches_python() {
    let (root, cases) = setup();
    let root_str = root.to_string_lossy().replace('\\', "/");
    let scenarios = cases["scenarios"].as_object().unwrap();
    let mut recorded: BTreeMap<String, Value> = BTreeMap::new();
    let mut failures = Vec::new();

    // "restore_then_rpc" restores a snapshot from "statusline_flow": run that first.
    let mut names: Vec<&String> = scenarios.keys().collect();
    names.sort_by_key(|n| n.starts_with("restore"));
    for name in names {
        let case = &scenarios[name];
        let discovery: Arc<Mutex<VecDeque<(String, String)>>> = Arc::new(Mutex::new(
            case["discovery"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| (d[0].as_str().unwrap().into(), d[1].as_str().unwrap().into()))
                .collect(),
        ));
        let responses = case["responses"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r[0].as_str().unwrap().to_string(),
                    r[1].as_u64().unwrap() as u16,
                    r[2].clone(),
                )
            })
            .collect();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let rpc = FakeRpc {
            responses: Mutex::new(responses),
            requests: requests.clone(),
        };
        let disc = discovery.clone();
        let mut collector = AntigravityCollector::new(
            Some(root.join("home")),
            Box::new(rpc),
            Box::new(move || disc.lock().unwrap().pop_front()),
        )
        .with_version_probe(|_| None);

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
            let now = base_now() + chrono::Duration::seconds(step[1].as_i64().unwrap());
            let st = if op == "poll" {
                collector.poll_at(now)
            } else {
                collector.ingest_event_at(&sub_root(&step[2], &root_str), now)
            };
            let actual = serde_json::to_value(&st).unwrap();
            for line in json_diff(&actual, expected) {
                failures.push(format!("{name}/{i} ({op}) {line}"));
            }
            recorded.insert(format!("{name}/{i}"), actual);
        }

        // Same URLs, CSRF headers and bodies, in the same order, as Python.
        let want: Vec<Value> = case["requests"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let body: Value = serde_json::from_str(r[3].as_str().unwrap()).unwrap();
                json!([r[0], r[1], r[2], body])
            })
            .collect();
        let got = requests.lock().unwrap().clone();
        if got != want {
            failures.push(format!("{name}: requests rust={got:?} python={want:?}"));
        }
        let endpoint = collector.discovered_endpoint_url();
        if json!(endpoint) != case["endpoint_url"] {
            failures.push(format!(
                "{name}: endpoint rust={endpoint:?} python={}",
                case["endpoint_url"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
