//! Claude Code collector: statusLine/hook events, OAuth usage endpoint and local JSONL
//! insights. Port of `statusbar.collectors.claude_code`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::Value;

use crate::collectors::local_insights::{
    detect_cli_version, format_compact_tokens, inspect_claude_jsonl_usage,
    inspect_claude_latest_session, inspect_claude_recent_activity, inspect_ecosystem_counts,
    inspect_git_workspace, json_int, local_utc_offset, round2,
};
use crate::collectors::{degrade_status, ToolCollector};
use crate::models::{
    clamp_percent, truncate_text, ActivityState, ConnectionState, QuotaWindow, ToolDetails, ToolId,
    ToolStatus,
};

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

/// Outcome of one call to the OAuth usage endpoint.
#[derive(Debug)]
pub enum UsageError {
    /// HTTP 429: back off for 5 minutes.
    RateLimited,
    /// Network error, non-2xx status or invalid JSON: back off for 1 minute.
    Failed,
}

/// Fetches `GET /api/oauth/usage`. Injectable so tests never touch the network.
pub trait UsageApi: Send + Sync {
    fn fetch(&self, token: &str, cli_version: &str) -> Result<Value, UsageError>;
}

/// Real client (3 s timeout, same headers as Claude Code itself).
pub struct HttpUsageApi {
    client: reqwest::blocking::Client,
}

impl Default for HttpUsageApi {
    fn default() -> Self {
        Self {
            client: reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .expect("reqwest client"),
        }
    }
}

impl UsageApi for HttpUsageApi {
    fn fetch(&self, token: &str, cli_version: &str) -> Result<Value, UsageError> {
        let resp = self
            .client
            .get(USAGE_URL)
            .bearer_auth(token)
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("User-Agent", format!("claude-code/{cli_version}"))
            .header("Accept", "application/json")
            .send()
            .map_err(|_| UsageError::Failed)?;
        if resp.status().as_u16() == 429 {
            return Err(UsageError::RateLimited);
        }
        if !resp.status().is_success() {
            return Err(UsageError::Failed);
        }
        resp.json::<Value>().map_err(|_| UsageError::Failed)
    }
}

/// Python `_parse_epoch_or_iso`: epoch seconds or ISO-8601 (naive = UTC).
pub fn parse_epoch_or_iso(v: Option<&Value>) -> Option<DateTime<Utc>> {
    match v? {
        Value::Number(n) => {
            let secs = n.as_f64()?;
            Utc.timestamp_opt(secs.floor() as i64, ((secs.fract()) * 1e9).round() as u32)
                .single()
        }
        Value::String(s) => {
            let s = s.trim();
            if let Ok(dt) = DateTime::parse_from_rfc3339(&s.replace(' ', "T")) {
                return Some(dt.with_timezone(&Utc));
            }
            for fmt in [
                "%Y-%m-%dT%H:%M:%S%.f",
                "%Y-%m-%dT%H:%M",
                "%Y-%m-%d %H:%M:%S%.f",
            ] {
                if let Ok(n) = NaiveDateTime::parse_from_str(s, fmt) {
                    return Some(n.and_utc());
                }
            }
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .map(|n| n.and_utc())
        }
        _ => None,
    }
}

/// Python `float(x)` for JSON numbers and numeric strings.
fn json_float(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

/// QuotaWindow(used_percent=...) validation: None stays None, else clamp + round(2).
fn pct(v: Option<&Value>) -> Option<f64> {
    v.filter(|v| !v.is_null())
        .and_then(json_float)
        .map(clamp_percent)
}

fn non_empty_str(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn quota(
    label: &str,
    used: Option<f64>,
    resets: Option<DateTime<Utc>>,
    detail: Option<String>,
) -> QuotaWindow {
    QuotaWindow {
        label: label.to_string(),
        used_percent: used,
        resets_at: resets,
        detail_text: detail,
    }
}

/// How long a statusLine payload keeps precedence over the transcript scan.
const STATUSLINE_FRESH_SECS: i64 = 120;

pub struct ClaudeCodeCollector {
    claude_dir: PathBuf,
    api: Box<dyn UsageApi>,
    oauth_poll_interval: Duration,
    status: ToolStatus,
    last_rate_limit_at: Option<DateTime<Utc>>,
    last_cwd: Option<PathBuf>,
    next_oauth_poll: Option<Instant>,
    /// Last statusLine payload (the only live source of model and context window).
    statusline_at: Option<DateTime<Utc>>,
    /// Local zone for today/month totals (None: this machine's current offset).
    utc_offset: Option<FixedOffset>,
    version_probe: fn(&str) -> Option<String>,
}

impl Default for ClaudeCodeCollector {
    fn default() -> Self {
        let dir = dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".claude");
        Self::new(
            dir,
            Box::new(HttpUsageApi::default()),
            Duration::from_secs(120),
        )
    }
}

impl ClaudeCodeCollector {
    pub fn new(claude_dir: PathBuf, api: Box<dyn UsageApi>, oauth_poll_interval: Duration) -> Self {
        Self {
            claude_dir,
            api,
            oauth_poll_interval,
            status: ToolStatus::default_for(ToolId::ClaudeCode),
            last_rate_limit_at: None,
            last_cwd: None,
            next_oauth_poll: None,
            statusline_at: None,
            utc_offset: None,
            version_probe: detect_cli_version,
        }
    }

    /// Fix the local zone used for today/month totals (tests).
    pub fn with_utc_offset(mut self, offset: FixedOffset) -> Self {
        self.utc_offset = Some(offset);
        self
    }

    /// Replace `claude --version` detection (tests must not run the real binary).
    pub fn with_version_probe(mut self, probe: fn(&str) -> Option<String>) -> Self {
        self.version_probe = probe;
        self
    }

    pub fn status(&self) -> &ToolStatus {
        &self.status
    }

    fn read_oauth_token(&self) -> Option<String> {
        let raw = std::fs::read_to_string(self.claude_dir.join(".credentials.json")).ok()?;
        let data: Value = serde_json::from_str(&raw).ok()?;
        non_empty_str(data.get("claudeAiOauth")?.get("accessToken")).map(str::to_string)
    }

    /// `Some((5h, 7d))` after a successful call (either may be missing), `None` when
    /// throttled, without credentials or on error.
    fn poll_oauth_usage(
        &mut self,
        version: Option<&str>,
    ) -> Option<(Option<QuotaWindow>, Option<QuotaWindow>)> {
        if self.next_oauth_poll.is_some_and(|t| Instant::now() < t) {
            return None;
        }
        let token = self.read_oauth_token()?;
        let payload = match self.api.fetch(&token, version.unwrap_or("2.1.0")) {
            Ok(p) => p,
            Err(UsageError::RateLimited) => {
                self.next_oauth_poll = Some(Instant::now() + Duration::from_secs(300));
                return None;
            }
            Err(UsageError::Failed) => {
                self.next_oauth_poll = Some(Instant::now() + Duration::from_secs(60));
                return None;
            }
        };
        self.next_oauth_poll = Some(Instant::now() + self.oauth_poll_interval);
        let obj = payload.as_object()?;
        let window = |key: &str, label: &str| {
            obj.get(key).filter(|v| v.is_object()).map(|w| {
                let used = w
                    .get("utilization")
                    .filter(|v| !v.is_null())
                    .or_else(|| w.get("used_percentage"));
                quota(
                    label,
                    pct(used),
                    parse_epoch_or_iso(w.get("resets_at")),
                    None,
                )
            })
        };
        Some((window("five_hour", "5h"), window("seven_day", "7d")))
    }

    fn statusline_live(&self, now: DateTime<Utc>) -> bool {
        self.statusline_at
            .is_some_and(|t| (now - t).num_seconds() < STATUSLINE_FRESH_SECS)
    }

    fn enrich_details(
        &mut self,
        mut d: ToolDetails,
        now: DateTime<Utc>,
    ) -> (ToolDetails, Option<String>) {
        let home = self.claude_dir.parent().map(Path::to_path_buf);
        let eco = inspect_ecosystem_counts(ToolId::ClaudeCode, home.as_deref(), 60);
        let offset = self.utc_offset.unwrap_or_else(local_utc_offset);
        let jsonl = inspect_claude_jsonl_usage(Some(&self.claude_dir), now, offset);
        let latest = inspect_claude_latest_session(Some(&self.claude_dir));
        if self.last_cwd.is_none() {
            if let Some(c) = latest
                .cwd
                .as_deref()
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
            {
                self.last_cwd = Some(c);
            }
        }
        let (cwd_name, mut branch, modified) = inspect_git_workspace(self.last_cwd.as_deref(), 5);
        if branch.is_none() {
            branch = latest.git_branch.clone();
        }
        let version = d
            .cli_version
            .clone()
            .or_else(|| latest.cli_version.clone())
            .or_else(|| (self.version_probe)("claude"));

        d.plugins_count = Some(eco.plugins_count);
        d.skills_count = Some(eco.skills_count);
        d.agents_count = Some(eco.agents_count);
        d.hooks_count = Some(eco.hooks_count);
        d.mcps_count = Some(eco.mcps_count);
        if let Some(j) = jsonl {
            d.tokens_today = Some(j.tokens_today);
            d.tokens_month = Some(j.tokens_month);
            d.cost_today_usd = Some(j.cost_today_usd);
            d.cost_month_usd = Some(j.cost_month_usd);
        }
        if let Some(r) = inspect_claude_recent_activity(Some(&self.claude_dir), now) {
            d.activity_buckets = Some(r.buckets.to_vec());
            d.cost_last_hour_usd = Some(r.cost_usd);
        }
        // Without a recent statusLine, the latest transcript is fresher than a cached
        // or previous-session value, so it wins.
        let live = self.statusline_live(now);
        if (!live || d.context_used_percent.is_none()) && latest.context_used_percent.is_some() {
            d.context_used_percent = latest.context_used_percent;
        }
        if (!live || d.context_tokens_text.as_deref().unwrap_or("").is_empty())
            && latest
                .context_tokens_text
                .as_deref()
                .is_some_and(|s| !s.is_empty())
        {
            d.context_tokens_text = latest.context_tokens_text.clone();
        }
        if (!live || d.tokens_session.is_none()) && latest.tokens_session.is_some() {
            d.tokens_session = latest.tokens_session;
        }
        if (!live || d.cost_session_usd.is_none()) && latest.cost_session_usd.is_some() {
            d.cost_session_usd = latest.cost_session_usd;
        }
        if version.is_some() {
            d.cli_version = version;
        }
        if let Some(name) = cwd_name {
            d.cwd_name = Some(name);
        } else if let Some(c) = latest.cwd.as_deref() {
            let name = Path::new(c)
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| !n.is_empty())
                .unwrap_or(c);
            d.cwd_name = Some(name.to_string());
        }
        if branch.is_some() {
            d.git_branch = branch;
        }
        if modified.is_some() {
            d.git_modified = modified;
        }
        (d, truncate_text(latest.active_model.as_deref(), 28))
    }

    /// Refresh local metadata and the OAuth usage quotas.
    pub fn poll_at(&mut self, now: DateTime<Utc>) -> ToolStatus {
        if !self.claude_dir.exists() {
            if self.status.primary_quota.is_some() {
                return self.status.clone();
            }
            self.status = degrade_status(
                None,
                ToolId::ClaudeCode,
                "~/.claude not found",
                true,
                "passive",
            );
            return self.status.clone();
        }

        let (details, latest_model) = self.enrich_details(self.status.details.clone(), now);
        let need_oauth = self
            .status
            .primary_quota
            .as_ref()
            .is_none_or(|q| q.used_percent.is_none())
            || self.status.secondary_quota.is_none()
            || self.last_rate_limit_at.is_none_or(|t| {
                (now - t).num_milliseconds() as f64 / 1000.0
                    >= self.oauth_poll_interval.as_secs_f64()
            });
        let oauth = if need_oauth {
            let v = details.cli_version.clone();
            self.poll_oauth_usage(v.as_deref())
        } else {
            None
        };

        let mut primary = self.status.primary_quota.clone();
        let mut secondary = self.status.secondary_quota.clone();
        let mut source_mode = self.status.source_mode.clone();

        if let Some((o_pri, o_sec)) = oauth {
            if let Some(mut q) = o_pri {
                q.detail_text = primary.as_ref().and_then(|p| p.detail_text.clone());
                primary = Some(q);
            }
            if let Some(mut q) = o_sec {
                q.detail_text = secondary.as_ref().and_then(|p| p.detail_text.clone());
                secondary = Some(q);
            }
            if source_mode == "none" || source_mode == "passive" {
                source_mode = "oauth".to_string();
            }
        } else if primary.is_none() {
            let stats_path = self.claude_dir.join("stats-cache.json");
            let mut detail = "Hook ready".to_string();
            if stats_path.is_file() {
                let msgs = std::fs::read_to_string(&stats_path)
                    .ok()
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                    .and_then(|v| v.get("totalMessages").and_then(Value::as_i64));
                if let Some(n) = msgs {
                    detail = truncate_text(Some(&format!("{n} msgs")), 32).unwrap_or(detail);
                }
            } else if self.claude_dir.join("settings.json").is_file() {
                detail = "Configured".to_string();
            }
            primary = Some(quota("5h", None, None, Some(detail)));
            source_mode = "passive".to_string();
        }
        if source_mode == "none" {
            source_mode = "passive".to_string();
        }

        self.status = ToolStatus {
            connection: ConnectionState::Online,
            activity: self.status.activity,
            activity_since: self.status.activity_since,
            active_model: if self.statusline_live(now) {
                self.status.active_model.clone().or(latest_model)
            } else {
                latest_model.or_else(|| self.status.active_model.clone())
            },
            primary_quota: primary,
            secondary_quota: secondary,
            last_updated: Some(now),
            source_mode,
            error_message: None,
            details,
            ..ToolStatus::default_for(ToolId::ClaudeCode)
        };
        self.status.clone()
    }

    /// Ingest a Claude Code hook or statusLine JSON payload.
    pub fn ingest_event_at(&mut self, payload: &Value, now: DateTime<Utc>) -> ToolStatus {
        let event = match payload
            .get("event")
            .filter(|v| crate::collectors::local_insights::is_truthy(v))
        {
            Some(Value::String(s)) => s.to_lowercase(),
            Some(v) => v.to_string().to_lowercase(),
            None => "status_update".to_string(),
        };

        let details = self.status.details.clone();
        let mut activity = self.status.activity;
        let mut activity_since = self.status.activity_since;
        let mut current_action = details.current_action.clone();

        match event.as_str() {
            "thinking_start" | "thinking_heartbeat" | "userpromptsubmit" | "pretooluse" => {
                activity = ActivityState::Thinking;
                activity_since = Some(now);
                if let Some(a) = non_empty_str(payload.get("current_action")) {
                    current_action = truncate_text(Some(a), 48);
                }
            }
            "thinking_stop" | "stop" => {
                activity = ActivityState::Idle;
                activity_since = None;
                current_action = None;
            }
            _ => {}
        }

        let raw = match payload.get("raw_statusline") {
            Some(r) if r.is_object() => Some(r),
            _ if payload.get("rate_limits").is_some()
                || payload.get("context_window").is_some() =>
            {
                Some(payload)
            }
            _ => None,
        };

        let mut cwd_val = payload
            .get("cwd")
            .filter(|v| crate::collectors::local_insights::is_truthy(v));
        if cwd_val.is_none() {
            cwd_val = raw
                .and_then(|r| r.get("workspace"))
                .and_then(|w| w.get("current_dir"));
        }
        if let Some(c) = non_empty_str(cwd_val) {
            self.last_cwd = Some(PathBuf::from(c));
        }

        let mut active_model = self.status.active_model.clone();
        let mut model_explicit = false;
        if let Some(m) = payload.get("active_model").and_then(Value::as_str) {
            active_model = truncate_text(Some(m), 28);
            model_explicit = true;
        }

        let mut primary = self.status.primary_quota.clone();
        let mut secondary = self.status.secondary_quota.clone();
        let mut d = details.clone();
        d.current_action = current_action;
        if matches!(
            event.as_str(),
            "thinking_start" | "thinking_heartbeat" | "thinking_stop" | "stop"
        ) {
            d.last_activity_at = Some(now);
        }
        if let Some(v) = non_empty_str(payload.get("cli_version")) {
            d.cli_version = Some(v.to_string());
        }

        if let Some(raw) = raw {
            if let Some(v) = non_empty_str(raw.get("version")) {
                d.cli_version = Some(v.to_string());
            }
            if let Some(name) = raw
                .get("model")
                .and_then(|m| m.get("display_name"))
                .and_then(Value::as_str)
            {
                active_model = truncate_text(Some(name), 28);
                model_explicit = true;
            }
            if raw.get("model").is_some() || raw.get("context_window").is_some() {
                self.statusline_at = Some(now);
            }

            let mut cost_detail = None;
            if let Some(c) = raw
                .get("cost")
                .and_then(|c| c.get("total_cost_usd"))
                .filter(|v| !v.is_null())
                .and_then(json_float)
            {
                d.cost_session_usd = Some(round2(c));
                cost_detail = truncate_text(Some(&format!("${c:.2}")), 32);
            }

            let ctx_obj = raw.get("context_window").filter(|v| v.is_object());
            let mut ctx_detail = None;
            if let Some(ctx) = ctx_obj {
                if let Some(p) = ctx
                    .get("used_percentage")
                    .filter(|v| !v.is_null())
                    .and_then(json_float)
                {
                    d.context_used_percent = Some(p);
                    ctx_detail = truncate_text(Some(&format!("Ctx {p:.0}%")), 32);
                }
                let in_tok = ctx.get("total_input_tokens").filter(|v| v.is_number());
                let out_tok = ctx.get("total_output_tokens").filter(|v| v.is_number());
                if in_tok.is_some() || out_tok.is_some() {
                    let sess = in_tok.and_then(json_int).unwrap_or(0)
                        + out_tok.and_then(json_int).unwrap_or(0);
                    let sess = sess.max(0) as u64;
                    d.tokens_session = Some(sess);
                    if let Some(win) = ctx
                        .get("context_window_size")
                        .and_then(Value::as_f64)
                        .filter(|w| *w > 0.0)
                    {
                        d.context_tokens_text = Some(format!(
                            "{}/{}",
                            format_compact_tokens(Some(sess)),
                            format_compact_tokens(Some(win as u64))
                        ));
                    }
                }
            }
            let ctx_used = || pct(ctx_obj.and_then(|c| c.get("used_percentage")));

            if let Some(limits) = raw.get("rate_limits").filter(|v| v.is_object()) {
                self.last_rate_limit_at = Some(now);
                if let Some(five) = limits.get("five_hour").filter(|v| v.is_object()) {
                    primary = Some(quota(
                        "5h",
                        pct(five.get("used_percentage")),
                        parse_epoch_or_iso(five.get("resets_at")),
                        cost_detail.clone(),
                    ));
                }
                if let Some(seven) = limits.get("seven_day").filter(|v| v.is_object()) {
                    secondary = Some(quota(
                        "7d",
                        pct(seven.get("used_percentage")),
                        parse_epoch_or_iso(seven.get("resets_at")),
                        ctx_detail.clone(),
                    ));
                } else if ctx_detail.is_some() {
                    secondary = Some(quota("Ctx", ctx_used(), None, ctx_detail.clone()));
                }
            } else if ctx_detail.is_some() && primary.is_none() {
                primary = Some(quota(
                    "Ctx",
                    ctx_used(),
                    None,
                    cost_detail.clone().or(ctx_detail.clone()),
                ));
            }
        }

        if payload
            .get("primary_used_percent")
            .is_some_and(|v| !v.is_null())
        {
            let detail = truncate_text(payload.get("detail_text").and_then(Value::as_str), 32)
                .or_else(|| primary.as_ref().and_then(|p| p.detail_text.clone()));
            primary = Some(quota(
                primary.as_ref().map_or("5h", |p| p.label.as_str()),
                pct(payload.get("primary_used_percent")),
                parse_epoch_or_iso(payload.get("resets_at"))
                    .or_else(|| primary.as_ref().and_then(|p| p.resets_at)),
                detail,
            ));
        }

        let (d, latest_model) = self.enrich_details(d, now);
        self.status = ToolStatus {
            connection: ConnectionState::Online,
            activity,
            activity_since,
            active_model: if model_explicit || self.statusline_live(now) {
                active_model.or(latest_model)
            } else {
                latest_model.or(active_model)
            },
            primary_quota: primary,
            secondary_quota: secondary,
            last_updated: Some(now),
            source_mode: "hook".to_string(),
            error_message: None,
            details: d,
            ..ToolStatus::default_for(ToolId::ClaudeCode)
        };
        self.status.clone()
    }
}

impl ToolCollector for ClaudeCodeCollector {
    fn name(&self) -> ToolId {
        ToolId::ClaudeCode
    }

    fn poll(&mut self) -> ToolStatus {
        self.poll_at(Utc::now())
    }

    fn ingest_event(&mut self, payload: &Value) -> ToolStatus {
        self.ingest_event_at(payload, Utc::now())
    }

    /// Restore persisted last-known quotas/metadata on cold start.
    fn restore_cached_status(&mut self, cached: &ToolStatus) {
        let mut s = cached.clone();
        s.connection = ConnectionState::Stale;
        s.activity = ActivityState::Idle;
        s.activity_since = None;
        s.details.current_action = None;
        self.status = s;
    }
}
