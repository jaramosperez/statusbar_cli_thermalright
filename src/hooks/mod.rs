//! IDE hook forwarders: read the hook JSON from stdin, POST a normalized event to the
//! local dashboard and print what the IDE expects on stdout. They never block the IDE:
//! every failure is swallowed and the process always exits 0.
//!
//! Port of `statusbar.hooks.{_common,claude_hook,cursor_hook,agy_hook}`; the binary runs
//! them as `statusbar hook <claude|cursor|agy> --event <name>`.

pub mod installer;

use std::io::{IsTerminal, Read};
use std::path::Path;
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::collectors::local_insights::is_truthy;

const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 18480;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum HookTool {
    Claude,
    Cursor,
    Agy,
}

impl HookTool {
    /// Tool id in `/api/events/{tool}`.
    pub fn api_name(self) -> &'static str {
        match self {
            Self::Claude => "claude_code",
            Self::Cursor => "cursor",
            Self::Agy => "antigravity",
        }
    }

    pub fn default_event(self) -> &'static str {
        match self {
            Self::Claude => "status_update",
            Self::Cursor => "beforeSubmitPrompt",
            Self::Agy => "PreInvocation",
        }
    }
}

/// `/api/events/{tool}` URL from `STATUSBAR_URL` or the persisted profile's localhost bind.
pub fn resolve_event_url(tool: &str, env_url: Option<&str>, profile_path: &Path) -> String {
    if let Some(env) = env_url.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("{}/api/events/{tool}", env.trim_end_matches('/'));
    }
    let data = std::fs::read_to_string(profile_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok());
    if let Some(data) = data.as_ref().filter(|d| d.is_object()) {
        let host = match data.get("bind_host").filter(|v| is_truthy(v)) {
            Some(Value::String(s)) => s.trim().to_lowercase(),
            Some(_) => String::new(),
            None => DEFAULT_HOST.to_string(),
        };
        let port = data
            .get("bind_port")
            .filter(|v| v.is_i64() || v.is_u64())
            .and_then(Value::as_i64);
        if let Some(port) = port.filter(|p| (1024..=65535).contains(p)) {
            if ["127.0.0.1", "localhost", "::1"].contains(&host.as_str()) {
                let h = if host == "::1" { "[::1]" } else { "127.0.0.1" };
                return format!("http://{h}:{port}/api/events/{tool}");
            }
        }
    }
    format!("http://{DEFAULT_HOST}:{DEFAULT_PORT}/api/events/{tool}")
}

/// Fire-and-forget JSON POST (250 ms, proxies bypassed).
pub fn post_event(url: &str, body: &Value) {
    let Ok(client) = reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(250))
        .no_proxy()
        .build()
    else {
        return;
    };
    let _ = client.post(url).json(body).send();
}

/// Environment a hook reads besides stdin.
#[derive(Debug, Clone, Default)]
pub struct HookEnv {
    /// Process working directory (Claude falls back to it).
    pub cwd: Option<String>,
    pub ls_address: Option<String>,
    pub csrf_token: Option<String>,
}

impl HookEnv {
    pub fn from_process() -> Self {
        let var = |k: &str| std::env::var(k).ok();
        Self {
            cwd: std::env::current_dir()
                .ok()
                .map(|p| p.to_string_lossy().into_owned()),
            ls_address: var("ANTIGRAVITY_LS_ADDRESS"),
            csrf_token: var("ANTIGRAVITY_CSRF_TOKEN"),
        }
    }
}

/// Event body to POST and text to print for the IDE.
#[derive(Debug, Clone, PartialEq)]
pub struct HookOutput {
    pub body: Value,
    pub stdout: Option<String>,
}

/// Parse hook stdin: a JSON object or nothing.
pub fn parse_stdin(raw: &str) -> Map<String, Value> {
    if raw.trim().is_empty() {
        return Map::new();
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn nonblank_str(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Python `str(x)` for the JSON values a hook may print.
fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

fn first_root(v: Option<&Value>) -> Option<Value> {
    // `roots[0].strip() or None` when the first root is a string.
    let first = v?.as_array()?.first()?.as_str()?;
    let t = first.trim();
    Some(if t.is_empty() {
        Value::Null
    } else {
        Value::String(t.to_string())
    })
}

fn claude_hook(event: &str, p: &Map<String, Value>, env: &HookEnv) -> HookOutput {
    let cwd = if let Some(c) = nonblank_str(p.get("cwd")) {
        json!(c)
    } else if let Some(cur) = p
        .get("workspace")
        .and_then(Value::as_object)
        .and_then(|ws| ws.get("current_dir"))
        .and_then(Value::as_str)
    {
        Some(cur.trim())
            .filter(|s| !s.is_empty())
            .map_or(Value::Null, |s| json!(s))
    } else {
        json!(env.cwd)
    };

    if event == "statusline" {
        let body = json!({"event": "status_update", "raw_statusline": p, "cwd": cwd});
        let model = p
            .get("model")
            .filter(|m| is_truthy(m))
            .and_then(|m| m.get("display_name"))
            .filter(|d| is_truthy(d))
            .map_or_else(|| "Claude".to_string(), py_str);
        let limits = p.get("rate_limits").filter(|l| is_truthy(l));
        let pct = |window: &str| {
            limits
                .and_then(|l| l.get(window))
                .filter(|w| is_truthy(w))
                .and_then(|w| w.get("used_percentage"))
                .filter(|v| !v.is_null())
                .and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()))
        };
        let mut parts = vec![format!("[{model}]")];
        if let Some(f) = pct("five_hour") {
            parts.push(format!("5h:{f:.0}%"));
        }
        if let Some(s) = pct("seven_day") {
            parts.push(format!("7d:{s:.0}%"));
        }
        return HookOutput {
            body,
            stdout: Some(parts.join(" | ")),
        };
    }

    let mut body = json!({"event": event, "cwd": cwd});
    if let Some(disp) = p
        .get("model")
        .and_then(Value::as_object)
        .and_then(|m| m.get("display_name"))
        .filter(|d| is_truthy(d))
    {
        body["active_model"] = disp.clone();
    }
    if let Some(tool) = nonblank_str(p.get("tool_name")) {
        body["current_action"] = json!(format!("Tool: {tool}"));
    }
    HookOutput { body, stdout: None }
}

fn cursor_hook(event: &str, p: &Map<String, Value>) -> HookOutput {
    let ev = event.to_lowercase();
    let starting = matches!(ev.as_str(), "beforesubmitprompt" | "thinking_start");
    let cwd = nonblank_str(p.get("cwd"))
        .map(Value::String)
        .or_else(|| first_root(p.get("workspace_roots")))
        .unwrap_or(Value::Null);
    let mut body = json!({
        "event": if starting { "thinking_start" } else { "thinking_stop" },
        "cwd": cwd,
    });
    if let Some(m) = p.get("model").filter(|m| m.is_string()) {
        body["active_model"] = m.clone();
    }
    let out = if starting {
        r#"{"continue": true}"#
    } else {
        "{}"
    };
    HookOutput {
        body,
        stdout: Some(out.to_string()),
    }
}

fn agy_hook(event: &str, p: &Map<String, Value>, env: &HookEnv) -> HookOutput {
    let ev = event.to_lowercase();
    let mapped = match ev.as_str() {
        "preinvocation" => "thinking_start",
        "posttooluse" => "thinking_heartbeat",
        "stop" => "thinking_stop",
        "statusline" => {
            let state = p
                .get("agent_state")
                .filter(|v| is_truthy(v))
                .map(py_str)
                .unwrap_or_default()
                .to_lowercase();
            match state.as_str() {
                "working" | "tool_use" | "reviewing" => "thinking_heartbeat",
                "idle" => "thinking_stop",
                _ => "status_update",
            }
        }
        _ => "status_update",
    };

    let ws = p.get("workspace").and_then(Value::as_object);
    let cwd = nonblank_str(p.get("cwd"))
        .or_else(|| {
            ws.and_then(|w| {
                ["current_dir", "project_dir"]
                    .iter()
                    .find_map(|k| nonblank_str(w.get(*k)))
            })
        })
        .map(Value::String)
        .or_else(|| first_root(p.get("workspacePaths")))
        .unwrap_or(Value::Null);

    let mut body = json!({"event": mapped, "cwd": cwd});
    if ev == "statusline" && !p.is_empty() {
        body["raw_statusline"] = Value::Object(p.clone());
    }

    let model_name = nonblank_str(p.get("modelName")).filter(|m| m.to_lowercase() != "auto");
    if let Some(m) = model_name {
        body["active_model"] = json!(m);
    } else if let Some(m) = p.get("model").and_then(Value::as_object) {
        let disp = m
            .get("display_name")
            .filter(|v| is_truthy(v))
            .or_else(|| m.get("id"));
        if let Some(d) = nonblank_str(disp) {
            body["active_model"] = json!(d);
        }
    }

    if let Some(name) = p
        .get("toolCall")
        .and_then(Value::as_object)
        .and_then(|t| nonblank_str(t.get("name")))
    {
        body["current_action"] = json!(format!("Tool: {name}"));
    }

    if let (Some(addr), Some(csrf)) = (
        env.ls_address.as_deref().filter(|s| !s.is_empty()),
        env.csrf_token.as_deref().filter(|s| !s.is_empty()),
    ) {
        body["ls_address"] = json!(addr.trim());
        body["csrf_token"] = json!(csrf.trim());
    }

    let truthy_or = |a: &str, b: &str| p.get(a).filter(|v| is_truthy(v)).or_else(|| p.get(b));
    if let Some(t) = nonblank_str(truthy_or("transcript_path", "transcriptPath")) {
        body["transcript_path"] = json!(t);
    }
    if let Some(c) = nonblank_str(truthy_or("conversation_id", "conversationId")) {
        body["conversation_id"] = json!(c);
    }

    let stdout = match ev.as_str() {
        "statusline" => None,
        "preinvocation" => Some(r#"{"injectSteps": [], "terminationBehavior": ""}"#),
        "stop" => Some(r#"{"decision": "allow"}"#),
        _ => Some("{}"),
    };
    HookOutput {
        body,
        stdout: stdout.map(str::to_string),
    }
}

/// Pure hook logic: the event body and IDE output for one invocation.
pub fn build_hook(tool: HookTool, event: &str, stdin: &str, env: &HookEnv) -> HookOutput {
    let parsed = parse_stdin(stdin);
    match tool {
        HookTool::Claude => claude_hook(event, &parsed, env),
        HookTool::Cursor => cursor_hook(event, &parsed),
        HookTool::Agy => agy_hook(event, &parsed, env),
    }
}

/// Entry point of `statusbar hook`: read stdin, POST, print. Always succeeds.
pub fn run_hook(tool: HookTool, event: Option<&str>, url: Option<&str>) {
    let mut raw = String::new();
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        let _ = stdin.lock().read_to_string(&mut raw);
    }
    let event = event.unwrap_or(tool.default_event());
    let out = build_hook(tool, event, &raw, &HookEnv::from_process());
    let url = url.map(str::to_string).unwrap_or_else(|| {
        resolve_event_url(
            tool.api_name(),
            std::env::var("STATUSBAR_URL").ok().as_deref(),
            &crate::config::default_profile_path(),
        )
    });
    post_event(&url, &out.body);
    if let Some(text) = out.stdout {
        println!("{text}");
    }
}
