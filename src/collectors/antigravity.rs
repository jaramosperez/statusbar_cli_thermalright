//! Google Antigravity collector: localhost Connect RPC, transcript logs, statusLine and
//! lifecycle hooks. Port of `statusbar.collectors.antigravity`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use crate::collectors::antigravity_ls::{
    discover_antigravity_ls, normalize_base_url, post_rpc, GET_USER_STATUS, LIST_CONVERSATIONS,
};
use crate::collectors::antigravity_quota::{
    detect_running, extract_rpc_quota, extract_statusline_quotas,
};
use crate::collectors::local_insights::{
    detect_cli_version, format_compact_tokens, humanize_ag_model, inspect_antigravity_last_cwd,
    inspect_antigravity_transcript_usage, inspect_ecosystem_counts, inspect_git_workspace,
    is_truthy, json_int, round2,
};
use crate::collectors::{degrade_status, ToolCollector};
use crate::models::{
    truncate_text, ActivityState, ConnectionState, ToolDetails, ToolId, ToolStatus,
};

/// Hooks keep the tool "live" for 5 minutes even when the LS cannot be reached.
const HOOK_GRACE_SECS: f64 = 300.0;

/// Connect RPC transport to the LS, injectable for tests.
pub trait AgRpc: Send + Sync {
    /// POST `path` on `base_url` with the CSRF headers; `Err` carries the error text.
    fn call(&self, base_url: &str, path: &str, csrf: &str, body: &Value) -> Result<Value, String>;
}

/// Real transport (2.5 s timeout, no proxies, self-signed TLS accepted on localhost).
#[derive(Default)]
pub struct HttpAgRpc;

impl AgRpc for HttpAgRpc {
    fn call(&self, base_url: &str, path: &str, csrf: &str, body: &Value) -> Result<Value, String> {
        post_rpc(base_url, path, csrf, body, Duration::from_millis(2500))
    }
}

type DiscoveryFn = Box<dyn Fn() -> Option<(String, String)> + Send + Sync>;

pub struct AntigravityCollector {
    home: Option<PathBuf>,
    rpc: Box<dyn AgRpc>,
    discovery: DiscoveryFn,
    ls_address: Option<String>,
    csrf_token: Option<String>,
    status: ToolStatus,
    hook_endpoint: Option<(String, String)>,
    cached_endpoint: Option<(String, String)>,
    last_cwd: Option<PathBuf>,
    last_transcript_path: Option<PathBuf>,
    last_hook_at: Option<DateTime<Utc>>,
    version_probe: fn(&str) -> Option<String>,
}

impl Default for AntigravityCollector {
    fn default() -> Self {
        Self::new(
            None,
            Box::new(HttpAgRpc),
            Box::new(|| discover_antigravity_ls(None)),
        )
    }
}

impl AntigravityCollector {
    /// `home` is where `.gemini/` lives (None = the user's home).
    pub fn new(home: Option<PathBuf>, rpc: Box<dyn AgRpc>, discovery: DiscoveryFn) -> Self {
        Self {
            home,
            rpc,
            discovery,
            ls_address: None,
            csrf_token: None,
            status: ToolStatus::default_for(ToolId::Antigravity),
            hook_endpoint: None,
            cached_endpoint: None,
            last_cwd: None,
            last_transcript_path: None,
            last_hook_at: None,
            version_probe: detect_cli_version,
        }
    }

    /// Fixed LS endpoint (CLI flags). A non-localhost address is dropped so the CSRF token
    /// is never sent elsewhere.
    pub fn with_endpoint(mut self, ls_address: &str, csrf_token: &str) -> Self {
        self.ls_address = normalize_base_url(ls_address);
        self.csrf_token = Some(csrf_token.to_string()).filter(|c| !c.is_empty());
        self
    }

    /// Replace `agy --version` detection (tests must not run the real binary).
    pub fn with_version_probe(mut self, probe: fn(&str) -> Option<String>) -> Self {
        self.version_probe = probe;
        self
    }

    /// Sanitized URL of the endpoint in use (never includes the CSRF token).
    pub fn discovered_endpoint_url(&self) -> Option<String> {
        self.cached_endpoint
            .as_ref()
            .or(self.hook_endpoint.as_ref())
            .and_then(|(url, _)| normalize_base_url(url))
            .or_else(|| self.ls_address.clone())
    }

    fn resolve_endpoint(&mut self) -> Option<(String, String)> {
        if let (Some(addr), Some(csrf)) = (&self.ls_address, &self.csrf_token) {
            self.cached_endpoint = Some((addr.clone(), csrf.clone()));
            return self.cached_endpoint.clone();
        }
        if self.hook_endpoint.is_some() {
            return self.hook_endpoint.clone();
        }
        if self.cached_endpoint.is_some() {
            return self.cached_endpoint.clone();
        }
        let (addr, csrf) = (self.discovery)()?;
        let base = normalize_base_url(&addr)?;
        self.cached_endpoint = Some((base, csrf));
        self.cached_endpoint.clone()
    }

    fn enrich_details(
        &self,
        mut d: ToolDetails,
        now: DateTime<Utc>,
    ) -> (ToolDetails, Option<String>) {
        let home = self.home.as_deref();
        let eco = inspect_ecosystem_counts(ToolId::Antigravity, home, 60);
        let cwd_target = self
            .last_cwd
            .clone()
            .or_else(|| inspect_antigravity_last_cwd(home));
        let (cwd_name, branch, modified) = inspect_git_workspace(cwd_target.as_deref(), 5);
        let ver = d
            .cli_version
            .clone()
            .or_else(|| (self.version_probe)("agy"));
        let tr =
            inspect_antigravity_transcript_usage(home, self.last_transcript_path.as_deref(), now);

        d.plugins_count = Some(eco.plugins_count);
        d.skills_count = Some(eco.skills_count);
        d.agents_count = Some(eco.agents_count);
        d.hooks_count = Some(eco.hooks_count);
        d.mcps_count = Some(eco.mcps_count);
        if ver.is_some() {
            d.cli_version = ver;
        }
        if cwd_name.is_some() {
            d.cwd_name = cwd_name;
        }
        if branch.is_some() {
            d.git_branch = branch;
        }
        if modified.is_some() {
            d.git_modified = modified;
        }
        if tr.context_used_percent.is_some() {
            d.context_used_percent = tr.context_used_percent;
        }
        if tr.context_tokens_text.is_some() {
            d.context_tokens_text = tr.context_tokens_text.clone();
        }
        if tr.tokens_session.is_some() {
            d.tokens_session = tr.tokens_session;
        }
        if tr.tokens_today.is_some() {
            d.tokens_today = tr.tokens_today;
        }
        if tr.tokens_month.is_some() {
            d.tokens_month = tr.tokens_month;
        }
        (d, truncate_text(tr.active_model.as_deref(), 28))
    }

    fn hook_is_recent(&self, now: DateTime<Utc>) -> bool {
        self.last_hook_at
            .is_some_and(|t| ((now - t).num_milliseconds() as f64 / 1000.0) < HOOK_GRACE_SECS)
    }

    /// Keep the current snapshot, refreshing only the model fallback and local details.
    fn keep_with(&mut self, details: ToolDetails, tr_model: Option<String>) -> ToolStatus {
        if self.status.active_model.is_none() {
            self.status.active_model = tr_model;
        }
        self.status.details = details;
        self.status.clone()
    }

    pub fn poll_at(&mut self, now: DateTime<Utc>) -> ToolStatus {
        let (enriched, tr_model) = self.enrich_details(self.status.details.clone(), now);
        let Some((base_url, csrf)) = self.resolve_endpoint() else {
            if self.hook_is_recent(now) {
                return self.keep_with(enriched, tr_model);
            }
            let mut degraded = degrade_status(
                Some(&self.status),
                ToolId::Antigravity,
                "Antigravity LS not running",
                false,
                "local_rpc",
            );
            if tr_model.is_some() || enriched.context_used_percent.is_some() {
                if degraded.active_model.is_none() {
                    degraded.active_model = tr_model;
                }
                degraded.details = enriched;
            }
            self.status = degraded;
            return self.status.clone();
        };

        let user_data = match self.rpc.call(&base_url, GET_USER_STATUS, &csrf, &json!({})) {
            Ok(v) => v,
            Err(err) => {
                self.hook_endpoint = None;
                self.cached_endpoint = None;
                if self.hook_is_recent(now) {
                    return self.keep_with(enriched, tr_model);
                }
                let msg = truncate_text(Some(&err), 80)
                    .unwrap_or_else(|| "Antigravity RPC error".to_string());
                self.status = degrade_status(
                    Some(&self.status),
                    ToolId::Antigravity,
                    &msg,
                    false,
                    "local_rpc",
                );
                return self.keep_with(enriched, tr_model);
            }
        };
        let is_running = match self.rpc.call(
            &base_url,
            LIST_CONVERSATIONS,
            &csrf,
            &json!({"pageSize": 5, "includeArchived": false}),
        ) {
            Ok(conv) => detect_running(&conv),
            Err(_) => self.status.activity == ActivityState::Thinking,
        };

        let preferred = tr_model
            .clone()
            .or_else(|| self.status.active_model.clone());
        let (primary, secondary, quota_model) = extract_rpc_quota(&user_data, preferred.as_deref());
        let activity = if is_running {
            ActivityState::Thinking
        } else {
            ActivityState::Idle
        };
        let activity_since = is_running.then(|| self.status.activity_since.unwrap_or(now));
        let was_thinking = self.status.activity == ActivityState::Thinking;
        let mut details = enriched;
        if is_running || was_thinking {
            details.last_activity_at = Some(now);
        }
        details.current_action = if is_running {
            details
                .current_action
                .clone()
                .or_else(|| Some("Active conversation".to_string()))
        } else {
            None
        };

        self.status = ToolStatus {
            connection: ConnectionState::Online,
            activity,
            activity_since,
            active_model: quota_model
                .or(tr_model)
                .or_else(|| self.status.active_model.clone()),
            primary_quota: primary,
            secondary_quota: secondary,
            last_updated: Some(now),
            source_mode: "local_rpc".to_string(),
            error_message: None,
            details,
            ..ToolStatus::default_for(ToolId::Antigravity)
        };
        self.status.clone()
    }

    /// Accept AGY statusLine payloads, lifecycle hooks and the localhost LS handoff.
    pub fn ingest_event_at(&mut self, payload: &Value, now: DateTime<Utc>) -> ToolStatus {
        self.last_hook_at = Some(now);
        let event = match payload.get("event").filter(|v| is_truthy(v)) {
            Some(Value::String(s)) => s.to_lowercase(),
            Some(v) => v.to_string().to_lowercase(),
            None => "status_update".to_string(),
        };

        let raw_sl = match payload.get("raw_statusline") {
            Some(r) if r.is_object() => Some(r),
            _ if payload.get("quota").is_some() || payload.get("context_window").is_some() => {
                Some(payload)
            }
            _ => None,
        };

        if let (Some(addr), Some(csrf)) = (
            payload.get("ls_address").and_then(Value::as_str),
            payload
                .get("csrf_token")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|c| !c.is_empty()),
        ) {
            if let Some(norm) = normalize_base_url(addr) {
                self.hook_endpoint = Some((norm, csrf.to_string()));
            }
        }

        let mut cwd_val = payload.get("cwd").filter(|v| is_truthy(v));
        if cwd_val.is_none() {
            if let Some(ws) = raw_sl
                .and_then(|r| r.get("workspace"))
                .filter(|w| w.is_object())
            {
                cwd_val = ws
                    .get("current_dir")
                    .filter(|v| is_truthy(v))
                    .or_else(|| ws.get("project_dir"));
            }
        }
        if let Some(c) = cwd_val
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            self.last_cwd = Some(PathBuf::from(c));
        }

        let tr_val = payload
            .get("transcript_path")
            .filter(|v| is_truthy(v))
            .or_else(|| raw_sl.and_then(|r| r.get("transcript_path")));
        if let Some(t) = tr_val
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            let p = Path::new(t);
            if p.is_file() {
                self.last_transcript_path = Some(p.to_path_buf());
            }
        }

        let mut activity = self.status.activity;
        let mut activity_since = self.status.activity_since;
        let mut current_action = self.status.details.current_action.clone();
        match event.as_str() {
            "thinking_start" | "thinking_heartbeat" => {
                activity = ActivityState::Thinking;
                activity_since = Some(activity_since.unwrap_or(now));
                if let Some(a) = payload
                    .get("current_action")
                    .and_then(Value::as_str)
                    .filter(|a| !a.trim().is_empty())
                {
                    current_action = truncate_text(Some(a), 48);
                }
            }
            "thinking_stop" => {
                activity = ActivityState::Idle;
                activity_since = None;
                current_action = None;
            }
            _ => {}
        }

        let raw_model = payload
            .get("active_model")
            .and_then(Value::as_str)
            .map(|m| humanize_ag_model(m).unwrap_or_else(|| m.to_string()));

        let mut d = self.status.details.clone();
        d.last_activity_at = Some(now);
        d.current_action = current_action;
        // Statusline fields re-applied after the transcript enrichment (it may lag behind).
        let mut sl_ctx_pct = None;
        let mut sl_ctx_text = None;
        let mut sl_cost = None;
        let mut sl_version = None;
        let mut sl_model = None;
        let mut primary = self.status.primary_quota.clone();
        let mut secondary = self.status.secondary_quota.clone();

        if let Some(raw) = raw_sl {
            if let Some(m) = raw.get("model").filter(|m| m.is_object()) {
                let disp = m
                    .get("display_name")
                    .filter(|v| is_truthy(v))
                    .or_else(|| m.get("id"));
                if let Some(disp) = disp
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    let human = humanize_ag_model(disp).unwrap_or_else(|| disp.to_string());
                    sl_model = truncate_text(Some(&human), 28);
                }
            }
            if let Some(v) = raw
                .get("version")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                sl_version = Some(v.to_string());
            }
            if let Some(ctx) = raw.get("context_window").filter(|c| c.is_object()) {
                if let Some(p) = ctx
                    .get("used_percentage")
                    .filter(|v| !v.is_null())
                    .and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()))
                {
                    sl_ctx_pct = Some(p);
                }
                let num = |k: &str| ctx.get(k).filter(|v| v.is_number());
                let (tot_in, tot_out) = (num("total_input_tokens"), num("total_output_tokens"));
                if tot_in.is_some() || tot_out.is_some() {
                    let int = |v: Option<&Value>| v.and_then(json_int).unwrap_or(0);
                    d.tokens_session = Some((int(tot_in) + int(tot_out)).max(0) as u64);
                }
                let win = num("context_window_size")
                    .and_then(Value::as_f64)
                    .filter(|w| *w > 0.0);
                if let (Some(cur), Some(win)) =
                    (ctx.get("current_usage").filter(|c| c.is_object()), win)
                {
                    let tok = |k: &str| {
                        cur.get(k)
                            .filter(|v| is_truthy(v))
                            .and_then(json_int)
                            .unwrap_or(0)
                    };
                    let cur_ctx = tok("input_tokens")
                        + tok("cache_creation_input_tokens")
                        + tok("cache_read_input_tokens");
                    if cur_ctx > 0 {
                        let win_txt = format_compact_tokens(Some(win as u64)).replace(".0", "");
                        sl_ctx_text = Some(format!(
                            "{}/{win_txt}",
                            format_compact_tokens(Some(cur_ctx as u64))
                        ));
                    }
                }
            }
            if let Some(c) = raw
                .get("cost")
                .and_then(|c| c.get("total_usd"))
                .filter(|v| !v.is_null())
                .and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()))
            {
                sl_cost = Some(round2(c));
            }

            let model_hint = sl_model
                .clone()
                .or_else(|| raw_model.clone())
                .or_else(|| self.status.active_model.clone());
            let (sl_pri, sl_sec) = extract_statusline_quotas(raw, model_hint.as_deref(), now);
            if sl_pri.is_some() {
                primary = sl_pri;
            }
            if sl_sec.is_some() {
                secondary = sl_sec;
            }
        }

        let apply = |d: &mut ToolDetails| {
            if sl_ctx_pct.is_some() {
                d.context_used_percent = sl_ctx_pct;
            }
            if sl_ctx_text.is_some() {
                d.context_tokens_text = sl_ctx_text.clone();
            }
            if sl_cost.is_some() {
                d.cost_session_usd = sl_cost;
            }
            if sl_version.is_some() {
                d.cli_version = sl_version.clone();
            }
        };
        apply(&mut d);
        let (mut details, tr_model) = self.enrich_details(d, now);
        apply(&mut details);

        let src_mode = if raw_sl.is_some() {
            "statusline".to_string()
        } else if matches!(self.status.source_mode.as_str(), "none" | "local_rpc") {
            "hook".to_string()
        } else {
            self.status.source_mode.clone()
        };

        self.status.connection = ConnectionState::Online;
        self.status.activity = activity;
        self.status.activity_since = activity_since;
        self.status.active_model = sl_model
            .or_else(|| truncate_text(raw_model.as_deref(), 28))
            .or(tr_model)
            .or_else(|| self.status.active_model.clone());
        self.status.primary_quota = primary;
        self.status.secondary_quota = secondary;
        self.status.last_updated = Some(now);
        self.status.source_mode = src_mode;
        self.status.error_message = None;
        self.status.details = details;
        self.status.clone()
    }
}

impl ToolCollector for AntigravityCollector {
    fn name(&self) -> ToolId {
        ToolId::Antigravity
    }

    fn poll(&mut self) -> ToolStatus {
        self.poll_at(Utc::now())
    }

    fn ingest_event(&mut self, payload: &Value) -> ToolStatus {
        self.ingest_event_at(payload, Utc::now())
    }

    fn restore_cached_status(&mut self, cached: &ToolStatus) {
        let mut s = cached.clone();
        s.connection = ConnectionState::Stale;
        s.activity = ActivityState::Idle;
        s.activity_since = None;
        s.details.current_action = None;
        self.status = s;
    }
}
