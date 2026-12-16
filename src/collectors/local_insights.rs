//! Fast, TTL-cached pure-local scanners for git, ecosystem counts, and JSONL/transcript usage.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::Value;

use crate::models::ToolId;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

type GitTuple = (Option<String>, Option<String>, Option<u32>);

static GIT_CACHE: OnceLock<Mutex<HashMap<String, (Instant, GitTuple)>>> = OnceLock::new();
type EcoCache = HashMap<(ToolId, String), (Instant, EcosystemCounts)>;

static ECO_CACHE: OnceLock<Mutex<EcoCache>> = OnceLock::new();
static VERSION_CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();

pub fn format_compact_tokens(count: Option<u64>) -> String {
    let Some(val) = count else {
        return "--".to_string();
    };
    if val >= 1_000_000_000 {
        format!("{:.1}B", val as f64 / 1_000_000_000.0)
    } else if val >= 1_000_000 {
        format!("{:.1}M", val as f64 / 1_000_000.0)
    } else if val >= 1_000 {
        format!("{:.1}K", val as f64 / 1_000.0)
    } else {
        val.to_string()
    }
}

/// Port of Python `collectors.base.format_countdown`.
pub fn format_countdown(resets_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = (resets_at - now).num_seconds();
    if secs <= 0 {
        return "Resetting".to_string();
    }
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins:02}m")
    } else if mins > 0 {
        format!("{mins}m")
    } else {
        format!("{secs}s")
    }
}

#[cfg(test)]
mod countdown_tests {
    use super::format_countdown;
    use chrono::{Duration, TimeZone, Utc};

    #[test]
    fn matches_python_format_countdown() {
        let now = Utc.with_ymd_and_hms(2026, 11, 30, 15, 7, 42).unwrap();
        // Expected strings produced by Python statusbar.collectors.base.format_countdown.
        for (secs, want) in [
            (-5, "Resetting"),
            (0, "Resetting"),
            (42, "42s"),
            (60, "1m"),
            (59 * 60 + 59, "59m"),
            (3600 + 5 * 60, "1h 05m"),
            (2 * 3600 + 13 * 60, "2h 13m"),
            (86400 * 4 + 6 * 3600 + 59, "4d 6h"),
        ] {
            assert_eq!(
                format_countdown(now + Duration::seconds(secs), now),
                want,
                "{secs}s"
            );
        }
    }
}

pub fn humanize_ag_model(slug: &str) -> Option<String> {
    let raw = slug.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.contains(' ') {
        return Some(raw.to_string());
    }
    let mut parts: Vec<&str> = raw.split('-').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return Some(raw.to_string());
    }
    let mut tier: Option<String> = None;
    if parts.len() > 1 {
        let last_low = parts[parts.len() - 1].to_ascii_lowercase();
        if matches!(last_low.as_str(), "low" | "medium" | "high" | "xhigh") {
            parts.pop();
            tier = Some(if last_low == "xhigh" {
                "XHigh".to_string()
            } else {
                cap_first(&last_low)
            });
        }
    }
    let words: Vec<String> = parts
        .into_iter()
        .map(|p| {
            let low = p.to_ascii_lowercase();
            if matches!(low.as_str(), "gpt" | "oss") {
                p.to_ascii_uppercase()
            } else if p.chars().any(|c| c.is_ascii_digit()) {
                p.to_string()
            } else {
                cap_first(&low)
            }
        })
        .collect();
    let label = words.join(" ");
    Some(match tier {
        Some(t) => format!("{label} ({t})"),
        None => label,
    })
}

pub fn humanize_claude_model(slug: &str) -> Option<String> {
    let raw = slug.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.contains(' ') {
        return Some(raw.to_string());
    }
    let tokens: Vec<&str> = raw
        .split('-')
        .filter(|t| !t.is_empty() && !(t.len() == 8 && t.bytes().all(|b| b.is_ascii_digit())))
        .collect();
    if tokens.is_empty() {
        return Some(raw.to_string());
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let t = tokens[i];
        if t.bytes().all(|b| b.is_ascii_digit())
            && i + 1 < tokens.len()
            && tokens[i + 1].bytes().all(|b| b.is_ascii_digit())
        {
            out.push(format!("{t}.{}", tokens[i + 1]));
            i += 2;
            continue;
        }
        let low = t.to_ascii_lowercase();
        if matches!(low.as_str(), "gpt" | "oss") {
            out.push(t.to_ascii_uppercase());
        } else {
            out.push(cap_first(&low));
        }
        i += 1;
    }
    Some(out.join(" "))
}

fn cap_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

fn read_json_value(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null)
}

/// Python truthiness of a JSON value (`if v:`).
pub fn is_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn count_dir_entries(path: &Path) -> u32 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_str()
                .map(|n| !n.starts_with('.'))
                .unwrap_or(false)
        })
        .count() as u32
}

/// Run a hidden command and return (stdout, stderr) when it exits successfully within
/// `timeout`; a command still running at the deadline is killed.
fn run_with_timeout(cmd: &mut Command, timeout: Duration) -> Option<(String, String)> {
    use std::process::Stdio;
    if crate::os::shutting_down() {
        return None;
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let out = child.wait_with_output().ok()?;
    out.status.success().then(|| {
        (
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    })
}

fn run_quiet_cmd(cmd: &mut Command) -> Option<String> {
    run_with_timeout(cmd, Duration::from_millis(600)).map(|(out, _)| out)
}

pub fn inspect_git_workspace(cwd: Option<&Path>, ttl_sec: u64) -> GitTuple {
    let Some(dir) = cwd else {
        return (None, None, None);
    };
    if !dir.exists() {
        return (None, None, None);
    }
    let key = fs::canonicalize(dir)
        .unwrap_or_else(|_| dir.to_path_buf())
        .to_string_lossy()
        .to_string();

    let cache = GIT_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some((ts, res)) = guard.get(&key) {
            if ts.elapsed().as_secs() < ttl_sec {
                return res.clone();
            }
        }
    }

    let cwd_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .or_else(|| Some(dir.to_string_lossy().to_string()));

    let branch =
        run_quiet_cmd(Command::new("git").args(["-C", &key, "symbolic-ref", "--short", "HEAD"]))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                run_quiet_cmd(Command::new("git").args([
                    "-C",
                    &key,
                    "rev-parse",
                    "--abbrev-ref",
                    "HEAD",
                ]))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            });

    let modified = if branch.is_some() {
        run_quiet_cmd(Command::new("git").args(["-C", &key, "status", "--porcelain"]))
            .map(|out| out.lines().filter(|l| !l.trim().is_empty()).count() as u32)
    } else {
        None
    };

    let result = (cwd_name, branch, modified);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, (Instant::now(), result.clone()));
    }
    result
}

#[derive(Debug, Clone, Default)]
pub struct EcosystemCounts {
    pub plugins_count: u32,
    pub skills_count: u32,
    pub agents_count: u32,
    pub hooks_count: u32,
    pub mcps_count: u32,
}

pub fn inspect_ecosystem_counts(
    tool_id: ToolId,
    home: Option<&Path>,
    ttl_sec: u64,
) -> EcosystemCounts {
    let base = home
        .map(Path::to_path_buf)
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let key = (tool_id, base.to_string_lossy().to_string());
    let cache = ECO_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if ttl_sec > 0 {
        if let Ok(guard) = cache.lock() {
            if let Some((ts, res)) = guard.get(&key) {
                if ts.elapsed().as_secs() < ttl_sec {
                    return res.clone();
                }
            }
        }
    }

    let counts = match tool_id {
        ToolId::ClaudeCode => {
            let claude_dir = base.join(".claude");
            let settings = read_json_value(&claude_dir.join("settings.json"));
            let claude_json = read_json_value(&base.join(".claude.json"));

            let mut plugins = count_dir_entries(&claude_dir.join("plugins"));
            if let Some(ep) = settings.get("enabledPlugins").and_then(|v| v.as_object()) {
                let enabled = ep.values().filter(|v| is_truthy(v)).count() as u32;
                plugins = plugins.max(enabled);
            }
            let skills = count_dir_entries(&claude_dir.join("skills"))
                + count_dir_entries(&base.join(".agents").join("skills"));
            let agents = count_dir_entries(&claude_dir.join("agents"));

            let mut hooks_total = 0u32;
            if let Some(hooks) = settings.get("hooks").and_then(|v| v.as_object()) {
                for entries in hooks.values() {
                    if let Some(arr) = entries.as_array() {
                        for entry in arr {
                            if let Some(sub) = entry.get("hooks").and_then(|v| v.as_array()) {
                                hooks_total += sub.len() as u32;
                            } else {
                                hooks_total += 1;
                            }
                        }
                    }
                }
            }

            let mut mcps = 0u32;
            for obj in [&settings, &claude_json] {
                if let Some(srv) = obj.get("mcpServers").and_then(|v| v.as_object()) {
                    mcps += srv.len() as u32;
                }
            }
            EcosystemCounts {
                plugins_count: plugins,
                skills_count: skills,
                agents_count: agents,
                hooks_count: hooks_total,
                mcps_count: mcps,
            }
        }
        ToolId::Cursor => {
            let cursor_dir = base.join(".cursor");
            let hooks_json = read_json_value(&cursor_dir.join("hooks.json"));
            let mcp_json = read_json_value(&cursor_dir.join("mcp.json"));
            let mut hooks_total = 0u32;
            if let Some(h) = hooks_json.get("hooks").and_then(|v| v.as_object()) {
                for entries in h.values() {
                    if let Some(arr) = entries.as_array() {
                        hooks_total += arr.len() as u32;
                    }
                }
            }
            let mcps = mcp_json
                .get("mcpServers")
                .and_then(|v| v.as_object())
                .map(|m| m.len() as u32)
                .unwrap_or(0);
            let skills = count_dir_entries(&cursor_dir.join("rules"))
                + count_dir_entries(&base.join(".agents").join("skills"));
            EcosystemCounts {
                plugins_count: count_dir_entries(&cursor_dir.join("extensions")),
                skills_count: skills,
                agents_count: 0,
                hooks_count: hooks_total,
                mcps_count: mcps,
            }
        }
        ToolId::Antigravity => {
            let ag_dir = base.join(".gemini");
            let plugins = count_dir_entries(&ag_dir.join("config").join("plugins"));
            let skills = count_dir_entries(&base.join(".agents").join("skills"))
                + count_dir_entries(
                    &ag_dir
                        .join("antigravity-cli")
                        .join("builtin")
                        .join("skills"),
                );
            let mcps = count_dir_entries(&ag_dir.join("antigravity-cli").join("mcp"));
            let hooks_json = read_json_value(&ag_dir.join("config").join("hooks.json"));
            let mut hooks_total = 0u32;
            if let Some(h) = hooks_json.get("hooks").and_then(|v| v.as_object()) {
                for entries in h.values() {
                    if let Some(arr) = entries.as_array() {
                        hooks_total += arr.len() as u32;
                    }
                }
            } else if let Some(obj) = hooks_json.as_object() {
                for pval in obj.values() {
                    if let Some(pobj) = pval.as_object() {
                        if pobj.get("enabled").and_then(|v| v.as_bool()) == Some(false) {
                            continue;
                        }
                        for (k, v) in pobj {
                            if k != "enabled" {
                                if let Some(arr) = v.as_array() {
                                    hooks_total += arr.len() as u32;
                                }
                            }
                        }
                    }
                }
            }
            EcosystemCounts {
                plugins_count: plugins,
                skills_count: skills,
                agents_count: 0,
                hooks_count: hooks_total,
                mcps_count: mcps,
            }
        }
    };

    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, (Instant::now(), counts.clone()));
    }
    counts
}

fn collect_jsonl_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        if path.is_dir() {
            collect_jsonl_files(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("jsonl") {
            out.push(path);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ClaudeLatestSession {
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
    pub cli_version: Option<String>,
    pub active_model: Option<String>,
    pub context_used_percent: Option<f64>,
    pub context_tokens_text: Option<String>,
    pub tokens_session: Option<u64>,
    pub cost_session_usd: Option<f64>,
}

/// Per transcript: bytes already scanned, the largest context (input + cache tokens)
/// any assistant turn reported, the session cost so far, and the
/// (message id, request id) pairs already counted.
#[derive(Default)]
struct SessionTotals {
    offset: u64,
    peak: u64,
    cost: f64,
    seen: std::collections::HashSet<(String, String)>,
}

static SESSION_PEAK_CACHE: LazyLock<Mutex<HashMap<PathBuf, SessionTotals>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Largest context ever used in a session transcript and its estimated USD cost.
/// Scans only the bytes appended since the previous call (complete lines), so a long
/// session is read once.
pub fn session_totals(path: &Path, size: u64) -> (u64, f64) {
    let mut cache = SESSION_PEAK_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let t = cache.entry(path.to_path_buf()).or_default();
    if size < t.offset {
        *t = SessionTotals::default();
    }
    let (mut offset, mut peak, mut cost) = (t.offset, t.peak, t.cost);
    if size > offset {
        if let Ok(mut f) = File::open(path) {
            let mut buf = Vec::new();
            if f.seek(SeekFrom::Start(offset)).is_ok()
                && f.take(size - offset).read_to_end(&mut buf).is_ok()
            {
                let end = buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
                for line in String::from_utf8_lossy(&buf[..end]).lines() {
                    if !line.contains("\"usage\"") {
                        continue;
                    }
                    let Ok(rec) = serde_json::from_str::<Value>(line.trim()) else {
                        continue;
                    };
                    if !rec.is_object() {
                        continue;
                    }
                    if let Some(id) = rec
                        .get("message")
                        .and_then(|m| m.get("id"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        let req = rec
                            .get("requestId")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if !t.seen.insert((id.to_string(), req)) {
                            continue;
                        }
                    }
                    cost += extract_tokens_and_cost(&rec).1;
                    if let Some(u) = rec
                        .get("message")
                        .and_then(|m| m.get("usage"))
                        .and_then(Value::as_object)
                    {
                        let tok = |k: &str| u.get(k).and_then(json_int).unwrap_or(0).max(0) as u64;
                        peak = peak.max(
                            tok("input_tokens")
                                + tok("cache_creation_input_tokens")
                                + tok("cache_read_input_tokens"),
                        );
                    }
                }
                offset += end as u64;
            }
        }
    }
    (t.offset, t.peak, t.cost) = (offset, peak, cost);
    (peak, cost)
}

pub fn inspect_claude_latest_session(claude_dir: Option<&Path>) -> ClaudeLatestSession {
    let root = claude_dir
        .map(Path::to_path_buf)
        .or_else(|| dirs::home_dir().map(|h| h.join(".claude")))
        .unwrap_or_else(|| PathBuf::from(".claude"));
    let projects_dir = root.join("projects");
    let mut files = Vec::new();
    collect_jsonl_files(&projects_dir, &mut files);

    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    for p in files {
        if let Ok(meta) = fs::metadata(&p) {
            if let Ok(mt) = meta.modified() {
                if newest.as_ref().map(|(t, _)| mt > *t).unwrap_or(true) {
                    newest = Some((mt, p));
                }
            }
        }
    }
    let Some((_, latest_path)) = newest else {
        return ClaudeLatestSession::default();
    };

    let Ok(mut file) = File::open(&latest_path) else {
        return ClaudeLatestSession::default();
    };
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let offset = size.saturating_sub(65_536);
    if offset > 0 && file.seek(SeekFrom::Start(offset)).is_err() {
        return ClaudeLatestSession::default();
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() {
        return ClaudeLatestSession::default();
    }
    let chunk = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = chunk.lines().collect();
    if offset > 0 && !lines.is_empty() {
        lines.remove(0);
    }

    let (session_peak, session_cost) = session_totals(&latest_path, size);
    let mut info = ClaudeLatestSession::default();
    if session_cost > 0.0 {
        info.cost_session_usd = Some(round2(session_cost));
    }
    for line in lines.into_iter().rev() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if info.cwd.is_none() {
            if let Some(s) = rec
                .get("cwd")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                info.cwd = Some(s.to_string());
            }
        }
        if info.git_branch.is_none() {
            if let Some(s) = rec
                .get("gitBranch")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                info.git_branch = Some(s.to_string());
            }
        }
        if info.cli_version.is_none() {
            if let Some(s) = rec
                .get("version")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                info.cli_version = Some(s.to_string());
            }
        }
        if let Some(msg) = rec.get("message").and_then(|v| v.as_object()) {
            if info.active_model.is_none() {
                if let Some(m) = msg.get("model").and_then(|v| v.as_str()) {
                    info.active_model = humanize_claude_model(m);
                }
            }
            if info.context_used_percent.is_none() {
                if let Some(u) = msg.get("usage").and_then(|v| v.as_object()) {
                    let tok = |k: &str| u.get(k).and_then(json_int).unwrap_or(0).max(0) as u64;
                    let in_tok = tok("input_tokens");
                    let cc_tok = tok("cache_creation_input_tokens");
                    let cr_tok = tok("cache_read_input_tokens");
                    let out_tok = tok("output_tokens");
                    let ctx_tok = in_tok + cc_tok + cr_tok;
                    if ctx_tok > 0 {
                        // Python: str(msg.get("model") or info.get("active_model") or "")
                        let raw_m = msg
                            .get("model")
                            .filter(|v| is_truthy(v))
                            .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                            .or_else(|| info.active_model.clone())
                            .unwrap_or_default();
                        // A session that ever went past 200K has a 1M window, even after
                        // /compact brought usage back down.
                        let win = fit_context_window(
                            if raw_m.to_lowercase().contains("1m") {
                                1_000_000
                            } else {
                                200_000
                            },
                            ctx_tok.max(session_peak),
                        );
                        let pct = ((ctx_tok as f64 / win as f64) * 100.0).min(100.0);
                        info.context_used_percent = Some((pct * 100.0).round() / 100.0);
                        let win_txt = format_compact_tokens(Some(win)).replace(".0", "");
                        info.context_tokens_text = Some(format!(
                            "{}/{}",
                            format_compact_tokens(Some(ctx_tok)),
                            win_txt
                        ));
                        info.tokens_session = Some(ctx_tok + out_tok);
                    }
                }
            }
        }
        if info.cwd.is_some() && info.active_model.is_some() && info.context_used_percent.is_some()
        {
            break;
        }
    }
    info
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClaudeJsonlSummary {
    pub tokens_today: u64,
    pub tokens_month: u64,
    pub cost_today_usd: f64,
    pub cost_month_usd: f64,
}

/// Per-day (tokens, cost) totals of one JSONL file.
type DailyTotals = HashMap<String, (i64, f64)>;

/// Parsed files keyed by path, valid while (mtime, size) are unchanged.
type JsonlFileCache = HashMap<PathBuf, (SystemTime, u64, DailyTotals)>;
static JSONL_FILE_CACHE: OnceLock<Mutex<JsonlFileCache>> = OnceLock::new();
/// Summaries keyed by "<projects_dir>|<YYYY-MM-DD>", reused for 60 s like Python.
static JSONL_SUMMARY_CACHE: OnceLock<Mutex<HashMap<String, (Instant, ClaudeJsonlSummary)>>> =
    OnceLock::new();
const JSONL_SUMMARY_TTL: Duration = Duration::from_secs(60);

/// Python `int(x)` for JSON numbers and numeric strings.
pub fn json_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

/// USD per million tokens: (input, output, cache read), most specific model first.
/// Cache writes cost 1.25x input (5 min TTL) or 2x input (1 h TTL).
const MODEL_PRICES: &[(&str, (f64, f64, f64))] = &[
    ("fable-5-2", (8.0, 40.0, 0.20)),
    ("mythos-5-2", (8.0, 40.0, 0.20)),
    ("fable", (10.0, 50.0, 1.0)),
    ("mythos", (10.0, 50.0, 1.0)),
    ("opus-5-5", (4.0, 20.0, 0.20)),
    ("opus-5", (5.0, 25.0, 0.50)),
    ("opus-4-8", (5.0, 25.0, 0.50)),
    ("opus-4-7", (5.0, 25.0, 0.50)),
    ("opus-4-6", (5.0, 25.0, 0.50)),
    ("opus-4-5", (5.0, 25.0, 0.50)),
    ("opus", (15.0, 75.0, 1.50)),
    ("sonnet-5-5", (2.0, 10.0, 0.10)),
    ("sonnet-5", (2.0, 10.0, 0.20)),
    ("sonnet", (3.0, 15.0, 0.30)),
    ("haiku-5-5", (0.10, 0.50, 0.01)),
    ("haiku-4-5", (1.0, 5.0, 0.10)),
    ("haiku", (0.80, 4.0, 0.08)),
];
/// Claude Haiku 5.5 prompts over 100K tokens are billed at $0.50 / $2.50.
const HAIKU_55_LONG: (f64, f64, f64) = (0.50, 2.50, 0.05);

fn usage_int(u: &serde_json::Map<String, Value>, key: &str) -> u64 {
    match u.get(key) {
        Some(Value::Number(n)) => n
            .as_i64()
            .map(|v| v.max(0) as u64)
            .or_else(|| n.as_f64().map(|f| f.max(0.0) as u64))
            .unwrap_or(0),
        _ => 0,
    }
}

/// API-list-price estimate for one response (0.0 for unknown/synthetic models).
pub fn estimate_cost_usd(model: Option<&str>, u: &serde_json::Map<String, Value>) -> f64 {
    let low = model.unwrap_or("").to_lowercase();
    let Some(mut prices) = MODEL_PRICES
        .iter()
        .find(|(k, _)| low.contains(k))
        .map(|(_, p)| *p)
    else {
        return 0.0;
    };
    let inp = usage_int(u, "input_tokens");
    let out = usage_int(u, "output_tokens");
    let read = usage_int(u, "cache_read_input_tokens");
    let write = usage_int(u, "cache_creation_input_tokens");
    let (mut w5, mut w1h) = (0, 0);
    if let Some(split) = u.get("cache_creation").and_then(Value::as_object) {
        w5 = usage_int(split, "ephemeral_5m_input_tokens");
        w1h = usage_int(split, "ephemeral_1h_input_tokens");
    }
    if w5 + w1h == 0 {
        w5 = write;
    }
    if low.contains("haiku-5-5") && inp + read + w5 + w1h > 100_000 {
        prices = HAIKU_55_LONG;
    }
    let (p_in, p_out, p_read) = prices;
    let total = inp as f64 * p_in
        + out as f64 * p_out
        + read as f64 * p_read
        + w5 as f64 * p_in * 1.25
        + w1h as f64 * p_in * 2.0;
    total / 1_000_000.0
}

/// Python `_extract_tokens_and_cost`.
fn extract_tokens_and_cost(rec: &Value) -> (i64, f64) {
    let usage = rec
        .get("usage")
        .filter(|u| u.is_object())
        .or_else(|| rec.get("message").and_then(|m| m.get("usage")))
        .and_then(Value::as_object);
    let Some(u) = usage else {
        return (0, 0.0);
    };
    let tokens = [
        "input_tokens",
        "output_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
    ]
    .iter()
    .filter_map(|k| u.get(*k).filter(|v| v.is_number()).and_then(json_int))
    .sum();
    let cost = match rec.get("costUSD").filter(|v| v.is_number()) {
        Some(c) => c.as_f64().unwrap_or(0.0),
        // Current Claude Code transcripts carry no costUSD: estimate from list prices.
        None => estimate_cost_usd(
            rec.get("message")
                .and_then(|m| m.get("model"))
                .and_then(Value::as_str),
            u,
        ),
    };
    (tokens, cost)
}

/// Python `_parse_jsonl_file_daily`.
fn parse_jsonl_file_daily(path: &Path) -> DailyTotals {
    let mut daily = DailyTotals::new();
    let mut seen = std::collections::HashSet::new();
    let Ok(f) = File::open(path) else {
        return daily;
    };
    for raw in BufReader::new(f).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&raw);
        if !line.contains("\"usage\"") {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if !rec.is_object() {
            continue;
        }
        // Claude Code writes one line per content block, each repeating the message
        // usage: count every (message id, request id) once.
        if let Some(id) = rec
            .get("message")
            .and_then(|m| m.get("id"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let req = rec
                .get("requestId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !seen.insert((id.to_string(), req)) {
                continue;
            }
        }
        let (tokens, cost) = extract_tokens_and_cost(&rec);
        if tokens <= 0 && cost <= 0.0 {
            continue;
        }
        // Bucket by UTC hour, so day boundaries can follow the local zone.
        let bucket = match rec.get("timestamp").and_then(Value::as_str) {
            Some(ts) if ts.chars().count() >= 13 => ts.chars().take(13).collect(),
            Some(ts) if ts.chars().count() >= 10 => ts.chars().take(10).collect(),
            _ => "unknown".to_string(),
        };
        let entry = daily.entry(bucket).or_insert((0, 0.0));
        entry.0 += tokens;
        entry.1 += cost;
    }
    daily
}

pub const RECENT_BUCKETS: usize = 12;
pub const RECENT_BUCKET_SEC: i64 = 300;

/// Tokens per 5-minute bucket over the last hour (oldest first) and its USD cost.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecentActivity {
    pub buckets: [u64; RECENT_BUCKETS],
    pub cost_usd: f64,
}

/// Incremental read state of one transcript (transcripts are append-only).
#[derive(Default)]
struct RecentFileState {
    offset: u64,
    seen: std::collections::HashSet<(String, String)>,
    /// Deduplicated in-window usage events: (epoch seconds, tokens, cost).
    events: Vec<(f64, i64, f64)>,
}

static RECENT_FILE_CACHE: LazyLock<Mutex<HashMap<PathBuf, RecentFileState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Python `datetime.fromisoformat` for transcript timestamps (naive = UTC). Covers the
/// forms Claude Code writes (RFC 3339), not every ISO 8601 variant Python accepts.
fn parse_record_ts(ts: &str) -> Option<f64> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(ts) {
        return Some(dt.timestamp_micros() as f64 / 1e6);
    }
    let naive = NaiveDateTime::parse_from_str(ts, "%Y-%m-%dT%H:%M:%S%.f")
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(ts, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        })?;
    Some(naive.and_utc().timestamp_micros() as f64 / 1e6)
}

fn recent_event(
    raw: &[u8],
    seen: &mut std::collections::HashSet<(String, String)>,
) -> Option<(f64, i64, f64)> {
    let line = String::from_utf8_lossy(raw);
    if !line.contains("\"usage\"") {
        return None;
    }
    let rec = serde_json::from_str::<Value>(&line).ok()?;
    if !rec.is_object() {
        return None;
    }
    if let Some(id) = rec
        .get("message")
        .and_then(|m| m.get("id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let req = rec
            .get("requestId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !seen.insert((id.to_string(), req)) {
            return None;
        }
    }
    let ts = rec
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(parse_record_ts)?;
    let (tokens, cost) = extract_tokens_and_cost(&rec);
    (tokens > 0 || cost > 0.0).then_some((ts, tokens, cost))
}

/// Parse only the bytes appended since the last read. A trailing line without a newline
/// is consumed only if it is complete JSON (otherwise it is re-read later).
fn read_appended_events(path: &Path, state: &mut RecentFileState) {
    use std::io::{Read, Seek, SeekFrom};
    let mut chunk = Vec::new();
    let read = File::open(path).and_then(|mut f| {
        f.seek(SeekFrom::Start(state.offset))?;
        f.read_to_end(&mut chunk)
    });
    if read.is_err() {
        return;
    }
    let mut end = chunk.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let mut lines: Vec<&[u8]> = chunk[..end].split(|&b| b == b'\n').collect();
    let tail = &chunk[end..];
    if !String::from_utf8_lossy(tail).trim().is_empty()
        && serde_json::from_str::<Value>(&String::from_utf8_lossy(tail)).is_ok()
    {
        lines.push(tail);
        end = chunk.len();
    }
    state.offset += end as u64;
    for line in lines {
        if let Some(event) = recent_event(line, &mut state.seen) {
            state.events.push(event);
        }
    }
}

/// Python `inspect_claude_recent_activity`. `None` when there is no projects directory.
pub fn inspect_claude_recent_activity(
    claude_dir: Option<&Path>,
    now: DateTime<Utc>,
) -> Option<RecentActivity> {
    let root = claude_dir
        .map(Path::to_path_buf)
        .or_else(|| dirs::home_dir().map(|h| h.join(".claude")))
        .unwrap_or_else(|| PathBuf::from(".claude"));
    let projects_dir = root.join("projects");
    if !projects_dir.is_dir() {
        return None;
    }
    let now_ts = now.timestamp_micros() as f64 / 1e6;
    let window = (RECENT_BUCKETS as i64 * RECENT_BUCKET_SEC) as f64;
    let mut out = RecentActivity::default();
    let mut cost = 0.0;
    let mut files = Vec::new();
    collect_jsonl_files(&projects_dir, &mut files);
    let mut cache = RECENT_FILE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let mut visited = std::collections::HashSet::new();
    for path in files {
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let mtime_ts = meta
            .modified()
            .unwrap_or(UNIX_EPOCH)
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        if mtime_ts < now_ts - window {
            continue;
        }
        let size = meta.len();
        let state = cache.entry(path.clone()).or_default();
        if size < state.offset {
            *state = RecentFileState::default(); // truncated or replaced
        }
        if size > state.offset {
            read_appended_events(&path, state);
        }
        // Events only age: once out of the window they never come back.
        state.events.retain(|e| now_ts - e.0 < window);
        for &(ts, tokens, ev_cost) in &state.events {
            let age = now_ts - ts;
            if age < 0.0 {
                continue;
            }
            let idx = RECENT_BUCKETS - 1 - (age / RECENT_BUCKET_SEC as f64).floor() as usize;
            out.buckets[idx] += tokens.max(0) as u64;
            cost += ev_cost;
        }
        visited.insert(path);
    }
    cache.retain(|k, _| visited.contains(k));
    out.cost_usd = round2(cost);
    Some(out)
}

/// The machine's current UTC offset.
pub fn local_utc_offset() -> FixedOffset {
    *chrono::Local::now().offset()
}

/// Local YYYY-MM-DD of a UTC "YYYY-MM-DDTHH" / "YYYY-MM-DD" bucket.
fn bucket_local_day(bucket: &str, offset: FixedOffset) -> Option<String> {
    let start = match bucket.len() {
        13 => {
            NaiveDateTime::parse_from_str(&format!("{bucket}:00:00"), "%Y-%m-%dT%H:%M:%S").ok()?
        }
        10 => NaiveDate::parse_from_str(bucket, "%Y-%m-%d")
            .ok()?
            .and_hms_opt(0, 0, 0)?,
        _ => return None,
    };
    let local = start + chrono::Duration::seconds(i64::from(offset.local_minus_utc()));
    Some(local.format("%Y-%m-%d").to_string())
}

/// Aggregate today/month Claude Code tokens and cost from `<claude_dir>/projects/**/*.jsonl`.
/// Returns `None` when there is no projects directory (Python returns `{}`).
///
/// Days and months follow the local zone given by `offset`.
pub fn inspect_claude_jsonl_usage(
    claude_dir: Option<&Path>,
    now: DateTime<Utc>,
    offset: FixedOffset,
) -> Option<ClaudeJsonlSummary> {
    let root = claude_dir
        .map(Path::to_path_buf)
        .or_else(|| dirs::home_dir().map(|h| h.join(".claude")))
        .unwrap_or_else(|| PathBuf::from(".claude"));
    let projects_dir = root.join("projects");
    if !projects_dir.is_dir() {
        return None;
    }

    let local_now = now.with_timezone(&offset);
    let today_prefix = local_now.format("%Y-%m-%d").to_string();
    let month_prefix = local_now.format("%Y-%m").to_string();
    let cache_key = format!(
        "{}|{today_prefix}|{}",
        projects_dir.display(),
        offset.local_minus_utc()
    );
    let summaries = JSONL_SUMMARY_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some((ts, cached)) = summaries
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&cache_key)
    {
        if ts.elapsed() < JSONL_SUMMARY_TTL {
            return Some(cached.clone());
        }
    }

    let month_start = offset
        .with_ymd_and_hms(local_now.year(), local_now.month(), 1, 0, 0, 0)
        .single()
        .map_or(UNIX_EPOCH, SystemTime::from);

    let mut files = Vec::new();
    collect_jsonl_files(&projects_dir, &mut files);

    let (mut tok_today, mut tok_month) = (0i64, 0i64);
    let (mut cost_today, mut cost_month) = (0.0f64, 0.0f64);
    let file_cache = JSONL_FILE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    for path in files {
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
        if mtime < month_start {
            continue;
        }
        let size = meta.len();
        let cached = file_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&path)
            .filter(|(m, s, _)| *m == mtime && *s == size)
            .map(|(_, _, d)| d.clone());
        let daily = cached.unwrap_or_else(|| {
            let d = parse_jsonl_file_daily(&path);
            file_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(path.clone(), (mtime, size, d.clone()));
            d
        });
        for (bucket, (tok, cost)) in &daily {
            let Some(day) = bucket_local_day(bucket, offset) else {
                continue;
            };
            if day == today_prefix {
                tok_today += tok;
                cost_today += cost;
            }
            if day.starts_with(&month_prefix) {
                tok_month += tok;
                cost_month += cost;
            }
        }
    }

    let summary = ClaudeJsonlSummary {
        tokens_today: tok_today.max(0) as u64,
        tokens_month: tok_month.max(0) as u64,
        cost_today_usd: round2(cost_today),
        cost_month_usd: round2(cost_month),
    };
    summaries
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(cache_key, (Instant::now(), summary.clone()));
    Some(summary)
}

/// Python `round(x, 2)`.
pub fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

#[derive(Debug, Clone, Default)]
pub struct AgTranscriptSummary {
    pub context_used_percent: Option<f64>,
    pub context_tokens_text: Option<String>,
    pub tokens_session: Option<u64>,
    pub tokens_today: Option<u64>,
    pub tokens_month: Option<u64>,
    pub active_model: Option<String>,
}

/// Grow an inferred context window to 1M when usage already exceeds it (only possible
/// there): JSONL/transcript model ids do not say whether the 1M window is on.
pub fn fit_context_window(limit: u64, used_tokens: u64) -> u64 {
    if used_tokens > limit {
        1_000_000
    } else {
        limit
    }
}

fn infer_ag_ctx_limit(model_name: Option<&str>) -> u64 {
    let low = model_name.unwrap_or("").to_ascii_lowercase();
    if ["claude", "opus", "sonnet", "haiku"]
        .iter()
        .any(|k| low.contains(k))
    {
        200_000
    } else if ["gpt", "o1", "o3"].iter().any(|k| low.contains(k)) {
        128_000
    } else {
        1_000_000
    }
}

#[derive(Debug, Clone, Default)]
struct ParsedAgFile {
    session_tokens: i64,
    last_ctx_tokens: i64,
    last_model: Option<String>,
    daily: HashMap<String, i64>,
}

type AgFileCache = HashMap<PathBuf, (SystemTime, u64, ParsedAgFile)>;
static AG_FILE_CACHE: OnceLock<Mutex<AgFileCache>> = OnceLock::new();
type AgSummaryCache = HashMap<String, (Instant, (u64, u64))>;
static AG_SUMMARY_CACHE: OnceLock<Mutex<AgSummaryCache>> = OnceLock::new();
const AG_SUMMARY_TTL: Duration = Duration::from_secs(15);

/// Python `_parse_ag_transcript_file`: PLANNER_RESPONSE token usage of one transcript.
fn parse_ag_transcript(path: &Path) -> Option<ParsedAgFile> {
    let file = File::open(path).ok()?;
    let mut parsed = ParsedAgFile::default();
    for raw in BufReader::new(file).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&raw);
        if !line.contains("\"PLANNER_RESPONSE\"") {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if rec.get("type").and_then(Value::as_str) != Some("PLANNER_RESPONSE") {
            continue;
        }
        let field = |k: &str| rec.get(k).filter(|v| !v.is_null());
        let (in_v, ca_v, out_v) = (
            field("input_tokens"),
            field("cache_read_tokens"),
            field("output_tokens"),
        );
        if in_v.is_none() && ca_v.is_none() && out_v.is_none() {
            continue;
        }
        // Python int(x or 0)
        let int = |v: Option<&Value>| v.filter(|v| is_truthy(v)).and_then(json_int).unwrap_or(0);
        let (in_i, ca_i, out_i) = (int(in_v), int(ca_v), int(out_v));
        let turn_total = in_i + ca_i + out_i;
        parsed.session_tokens += turn_total;
        parsed.last_ctx_tokens = in_i + ca_i;
        if let Some(m) = rec
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parsed.last_model = Some(m.to_string());
        }
        let day = match rec.get("created_at").and_then(Value::as_str) {
            Some(ts) if ts.chars().count() >= 10 => ts.chars().take(10).collect(),
            _ => "unknown".to_string(),
        };
        *parsed.daily.entry(day).or_insert(0) += turn_total;
    }
    Some(parsed)
}

/// Parse with a per-file cache keyed by (mtime, size), like Python.
fn read_ag_transcript_cached(path: &Path) -> Option<ParsedAgFile> {
    let meta = fs::metadata(path).ok()?;
    let (mtime, size) = (meta.modified().unwrap_or(UNIX_EPOCH), meta.len());
    let cache = AG_FILE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some((m, s, p)) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(path) {
        if *m == mtime && *s == size {
            return Some(p.clone());
        }
    }
    let parsed = parse_ag_transcript(path)?;
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.to_path_buf(), (mtime, size, parsed.clone()));
    Some(parsed)
}

/// Live context %, session tokens and today/month totals from AGY transcripts under
/// `~/.gemini/antigravity-cli/brain/*/.system_generated/logs/transcript.jsonl`.
pub fn inspect_antigravity_transcript_usage(
    home: Option<&Path>,
    active_transcript: Option<&Path>,
    now: DateTime<Utc>,
) -> AgTranscriptSummary {
    let base = home
        .map(Path::to_path_buf)
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let brain_dir = base.join(".gemini").join("antigravity-cli").join("brain");

    let mut transcript_files: Vec<(SystemTime, PathBuf)> = Vec::new();
    if let Ok(entries) = fs::read_dir(&brain_dir) {
        for entry in entries.filter_map(|e| e.ok()) {
            if !entry.path().is_dir() {
                continue;
            }
            let cand = entry
                .path()
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl");
            if let Ok(meta) = fs::metadata(&cand) {
                transcript_files.push((meta.modified().unwrap_or(UNIX_EPOCH), cand));
            }
        }
    }
    transcript_files.sort_by_key(|f| std::cmp::Reverse(f.0));

    let chosen_active = active_transcript
        .filter(|p| p.is_file())
        .map(Path::to_path_buf)
        .or_else(|| transcript_files.first().map(|(_, p)| p.clone()));

    let mut summary = AgTranscriptSummary::default();
    if let Some(parsed) = chosen_active.as_deref().and_then(read_ag_transcript_cached) {
        if parsed.session_tokens > 0 {
            summary.tokens_session = Some(parsed.session_tokens as u64);
        }
        if parsed.last_ctx_tokens > 0 {
            let limit = fit_context_window(
                infer_ag_ctx_limit(parsed.last_model.as_deref()),
                parsed.last_ctx_tokens as u64,
            );
            let pct = (parsed.last_ctx_tokens as f64 / limit as f64 * 100.0).min(100.0);
            summary.context_used_percent = Some(round2(pct));
            let lim_txt = format_compact_tokens(Some(limit)).replace(".0", "");
            summary.context_tokens_text = Some(format!(
                "{}/{}",
                format_compact_tokens(Some(parsed.last_ctx_tokens as u64)),
                lim_txt
            ));
        }
        summary.active_model = parsed.last_model.as_deref().and_then(humanize_ag_model);
    }

    if !transcript_files.is_empty() {
        let today_prefix = now.format("%Y-%m-%d").to_string();
        let month_prefix = now.format("%Y-%m").to_string();
        let key = format!("{}|{today_prefix}", brain_dir.display());
        let sums = AG_SUMMARY_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        let cached = sums
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .filter(|(ts, _)| ts.elapsed() < AG_SUMMARY_TTL)
            .map(|(_, v)| *v);
        let (today, month) = cached.unwrap_or_else(|| {
            let month_start = Utc
                .with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0)
                .single()
                .map_or(UNIX_EPOCH, SystemTime::from);
            let (mut today, mut month) = (0i64, 0i64);
            for (mtime, path) in &transcript_files {
                if *mtime < month_start {
                    continue;
                }
                if let Some(parsed) = read_ag_transcript_cached(path) {
                    for (day, tok) in &parsed.daily {
                        if *day == today_prefix {
                            today += tok;
                        }
                        if day.starts_with(&month_prefix) {
                            month += tok;
                        }
                    }
                }
            }
            let v = (today.max(0) as u64, month.max(0) as u64);
            sums.lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key, (Instant::now(), v));
            v
        });
        summary.tokens_today = Some(today);
        summary.tokens_month = Some(month);
    }
    summary
}

pub fn inspect_antigravity_last_cwd(home: Option<&Path>) -> Option<PathBuf> {
    let base = home
        .map(Path::to_path_buf)
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let hist = base
        .join(".gemini")
        .join("antigravity-cli")
        .join("history.jsonl");
    let mut file = File::open(&hist).ok()?;
    let size = file.metadata().ok()?.len();
    let offset = size.saturating_sub(8192);
    if offset > 0 {
        file.seek(SeekFrom::Start(offset)).ok()?;
    }
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    for line in text.lines().rev() {
        let t = line.trim();
        if !t.starts_with('{') {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<Value>(t) else {
            continue;
        };
        for key in [
            "cwd",
            "workspace",
            "workspacePath",
            "projectPath",
            "rootDirectory",
        ] {
            if let Some(val) = rec
                .get(key)
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let cand = PathBuf::from(val);
                if cand.is_dir() {
                    return Some(cand);
                }
            }
        }
    }
    None
}

pub fn detect_cli_version(binary: &str) -> Option<String> {
    let cache = VERSION_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(cached) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(binary) {
        return cached.clone();
    }

    // `cmd /c` resolves npm-style `claude.cmd` / `agy.cmd` shims as well as .exe files.
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("cmd");
        c.args(["/c", binary, "--version"]);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new(binary);
        c.arg("--version");
        c
    };
    let version = run_with_timeout(&mut cmd, Duration::from_millis(800)).and_then(|(out, err)| {
        // Python: re.search(..., proc.stdout or proc.stderr)
        extract_semver_token(if out.is_empty() { &err } else { &out })
    });

    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(binary.to_string(), version.clone());
    version
}

/// First `\d+.\d+.\d+` run plus any non-space suffix (Python `detect_cli_version`).
pub fn extract_semver_token(text: &str) -> Option<String> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"\d+\.\d+\.\d+\S*").expect("valid regex"))
        .find(text)
        .map(|m| m.as_str().to_string())
}

#[cfg(test)]
mod session_peak_tests {
    use super::inspect_claude_latest_session;
    use serde_json::json;

    fn rec(ctx: u64, cwd: &str) -> String {
        json!({"type": "assistant", "cwd": cwd, "message": {
            "model": "claude-sonnet-5-5", "usage": {"cache_read_input_tokens": ctx}}})
        .to_string()
    }

    #[test]
    fn window_stays_1m_after_compact() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join(".claude/projects/repo-c");
        std::fs::create_dir_all(&proj).unwrap();
        let cwd = tmp.path().to_string_lossy();
        // 350K before /compact, filler past the 64 KB tail window, then 120K.
        let pad = json!({"type": "user", "pad": "x".repeat(1000)}).to_string();
        let mut lines = vec![rec(350_000, &cwd)];
        lines.extend(std::iter::repeat_n(pad, 100));
        lines.push(rec(120_000, &cwd));
        std::fs::write(proj.join("s.jsonl"), lines.join("\n") + "\n").unwrap();

        let info = inspect_claude_latest_session(Some(&tmp.path().join(".claude")));
        assert_eq!(info.context_tokens_text.as_deref(), Some("120.0K/1M"));
        assert_eq!(info.context_used_percent, Some(12.0));
    }
}

#[cfg(test)]
mod recent_activity_tests {
    use super::*;
    use chrono::TimeZone;
    use std::io::{Seek, SeekFrom, Write};

    fn rec(ts: &str, id: &str) -> String {
        format!(
            "{{\"timestamp\":\"{ts}\",\"requestId\":\"r\",\"message\":{{\"id\":\"{id}\",\"model\":\"claude-sonnet-5-5\",\"usage\":{{\"input_tokens\":1000,\"output_tokens\":0}}}}}}\n"
        )
    }

    fn touch(path: &Path, at: SystemTime) {
        fs::OpenOptions::new()
            .append(true)
            .open(path)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }

    #[test]
    fn reads_only_appended_bytes_and_evicts() {
        let root = std::env::temp_dir().join(format!("sb-recent-{}", std::process::id()));
        let proj = root.join("projects").join("repo-r");
        fs::create_dir_all(&proj).unwrap();
        let path = proj.join("s.jsonl");
        let now = Utc.with_ymd_and_hms(2026, 11, 30, 15, 7, 42).unwrap();
        let now_st = UNIX_EPOCH + std::time::Duration::from_secs(now.timestamp() as u64);
        let total = |r: Option<RecentActivity>| r.unwrap().buckets.iter().sum::<u64>();

        let first = rec("2026-11-30T14:00:00Z", "old") + &rec("2026-11-30T15:00:00Z", "a");
        fs::write(&path, &first).unwrap();
        touch(&path, now_st);
        assert_eq!(
            total(inspect_claude_recent_activity(Some(&root), now)),
            1000
        );
        {
            let cache = RECENT_FILE_CACHE.lock().unwrap();
            assert_eq!(cache[&path].events.len(), 1, "only in-window events kept");
        }

        // Blank the read prefix (same length) and append: must not re-parse it, and must
        // still dedup against ids seen before.
        let mut f = fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.write_all(" ".repeat(first.len() - 1).as_bytes()).unwrap();
        f.seek(SeekFrom::End(0)).unwrap();
        f.write_all(
            (rec("2026-11-30T15:00:00Z", "a") + &rec("2026-11-30T15:05:00Z", "b")).as_bytes(),
        )
        .unwrap();
        drop(f);
        touch(&path, now_st);
        assert_eq!(
            total(inspect_claude_recent_activity(Some(&root), now)),
            2000
        );

        // Out of the window: evicted.
        touch(&path, now_st - std::time::Duration::from_secs(7200));
        inspect_claude_recent_activity(Some(&root), now);
        assert!(!RECENT_FILE_CACHE.lock().unwrap().contains_key(&path));
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod shutdown_tests {
    use super::*;

    #[test]
    fn no_child_process_while_windows_shuts_down() {
        let mut ok = Command::new("cmd");
        ok.args(["/c", "echo", "hi"]);
        assert!(run_with_timeout(&mut ok, Duration::from_secs(5)).is_some());

        let _guard = crate::os::simulate_shutdown();
        let mut cmd = Command::new("cmd");
        cmd.args(["/c", "echo", "hi"]);
        assert!(run_with_timeout(&mut cmd, Duration::from_secs(5)).is_none());
    }
}
