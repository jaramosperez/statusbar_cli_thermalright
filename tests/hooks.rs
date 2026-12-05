//! Replays the hook forwarder cases recorded from Python
//! (tests/fixtures/python/generate_hook_fixtures.py).

mod common;

use serde_json::{json, Value};
use statusbar::hooks::{build_hook, resolve_event_url, HookEnv, HookTool};

use common::{fixture_dir, json_diff, read_json};

fn tool(name: &str) -> HookTool {
    match name {
        "claude" => HookTool::Claude,
        "cursor" => HookTool::Cursor,
        _ => HookTool::Agy,
    }
}

#[test]
fn hook_forwarders_match_python() {
    let cases = read_json(&fixture_dir("hooks").join("cases.json"));
    let mut failures = Vec::new();
    for (i, c) in cases["hooks"].as_array().unwrap().iter().enumerate() {
        let t = tool(c[0].as_str().unwrap());
        let argv: Vec<&str> = c[1]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        let event = argv
            .iter()
            .position(|a| *a == "--event")
            .map_or(t.default_event(), |p| argv[p + 1]);
        let env_var = |k: &str| c[3].get(k).and_then(Value::as_str).map(str::to_string);
        let env = HookEnv {
            cwd: cases["fake_cwd"].as_str().map(str::to_string),
            ls_address: env_var("ANTIGRAVITY_LS_ADDRESS"),
            csrf_token: env_var("ANTIGRAVITY_CSRF_TOKEN"),
        };
        let out = build_hook(t, event, c[2].as_str().unwrap(), &env);
        let want = &c[4];
        for line in json_diff(&out.body, &want["body"]) {
            failures.push(format!("hook[{i}] {} {event}: {line}", c[0]));
        }
        let stdout = out.stdout.map(|s| s + "\n").unwrap_or_default();
        if json!(stdout) != want["stdout"] {
            failures.push(format!(
                "hook[{i}] stdout rust={stdout:?} python={}",
                want["stdout"]
            ));
        }
    }
    for c in cases["urls"].as_array().unwrap() {
        let name = c[0].as_str().unwrap();
        let path = fixture_dir("hooks").join(format!("{name}.json"));
        let got = resolve_event_url("cursor", c[1].as_str(), &path);
        if json!(got) != c[2] {
            failures.push(format!("url {name}: rust={got} python={}", c[2]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
