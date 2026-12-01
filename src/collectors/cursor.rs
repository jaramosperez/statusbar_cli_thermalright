//! Cursor IDE collector: session token from the local `state.vscdb`, usage API, optional
//! Team Admin API and lifecycle hooks. Port of `statusbar.collectors.cursor`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::{json, Value};

use crate::collectors::local_insights::{
    inspect_ecosystem_counts, inspect_git_workspace, is_truthy,
};
use crate::collectors::{degrade_status, ToolCollector};
use crate::models::{
    clamp_percent, truncate_text, ActivityState, ConnectionState, QuotaWindow, ToolDetails, ToolId,
    ToolStatus,
};

const USAGE_URL: &str = "https://cursor.com/api/usage";
const TEAM_SPEND_URL: &str = "https://api.cursor.com/teams/spend";

#[derive(Debug)]
pub enum HttpError {
    /// Non-2xx response.
    Status(u16),
    /// Network failure or invalid JSON.
    Other(String),
}

/// Cursor HTTP endpoints, injectable for tests.
pub trait CursorApi: Send + Sync {
    /// `GET cursor.com/api/usage` with the IDE session token.
    fn usage(&self, token: &str) -> Result<Value, HttpError>;
    /// `POST api.cursor.com/teams/spend` with the Team Admin API key (basic auth).
    fn team_spend(&self, api_key: &str) -> Result<Value, HttpError>;
}

pub struct HttpCursorApi {
    client: reqwest::blocking::Client,
}

impl Default for HttpCursorApi {
    fn default() -> Self {
        Self {
            client: reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .expect("reqwest client"),
        }
    }
}

fn finish(resp: reqwest::Result<reqwest::blocking::Response>) -> Result<Value, HttpError> {
    let resp = resp.map_err(|e| HttpError::Other(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(HttpError::Status(resp.status().as_u16()));
    }
    resp.json::<Value>()
        .map_err(|e| HttpError::Other(e.to_string()))
}

impl CursorApi for HttpCursorApi {
    fn usage(&self, token: &str) -> Result<Value, HttpError> {
        finish(self.client.get(USAGE_URL).bearer_auth(token).send())
    }

    fn team_spend(&self, api_key: &str) -> Result<Value, HttpError> {
        finish(
            self.client
                .post(TEAM_SPEND_URL)
                .basic_auth(api_key, Some(""))
                .json(&json!({"page": 1, "pageSize": 10}))
                .send(),
        )
    }
}

/// Cursor's `state.vscdb` (`%APPDATA%\Cursor\User\globalStorage` on Windows).
pub fn default_cursor_db_path() -> PathBuf {
    let tail = ["Cursor", "User", "globalStorage", "state.vscdb"];
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".config")
        });
    tail.iter().fold(base, |p, part| p.join(part))
}

/// Python `_next_month_reset`: same day (max 28) and time next month, in the timestamp's
/// own UTC offset.
pub fn next_month_reset(start_iso: Option<&str>) -> Option<DateTime<Utc>> {
    let s = start_iso.filter(|s| !s.is_empty())?.trim();
    let start: DateTime<FixedOffset> = DateTime::parse_from_rfc3339(&s.replace(' ', "T"))
        .ok()
        .or_else(|| {
            ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"]
                .iter()
                .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
                .or_else(|| {
                    NaiveDate::parse_from_str(s, "%Y-%m-%d")
                        .ok()
                        .and_then(|d| d.and_hms_opt(0, 0, 0))
                })
                .map(|n| n.and_utc().fixed_offset())
        })?;
    let (year, month) = if start.month() == 12 {
        (start.year() + 1, 1)
    } else {
        (start.year(), start.month() + 1)
    };
    let day = start.day().min(28);
    let naive = NaiveDate::from_ymd_opt(year, month, day)?.and_time(start.time());
    start
        .offset()
        .from_local_datetime(&naive)
        .single()
        .map(|d| d.with_timezone(&Utc))
}

fn json_float(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

/// Python truncate_text, which returns "" (not None) for blank input.
fn py_truncate(v: Option<&Value>, max_len: usize) -> Option<String> {
    let s = v?.as_str()?;
    Some(truncate_text(Some(s), max_len).unwrap_or_default())
}

/// Python `_parse_usage_json`.
pub fn parse_usage_json(data: &Value) -> QuotaWindow {
    let q = |label: &str, used: Option<f64>, resets, detail: Option<String>| QuotaWindow {
        label: label.to_string(),
        used_percent: used.map(clamp_percent),
        resets_at: resets,
        detail_text: detail,
    };
    if let Some(gpt4) = data.get("gpt-4").filter(|v| v.is_object()) {
        let used = gpt4
            .get("numRequests")
            .filter(|v| is_truthy(v))
            .and_then(json_float)
            .unwrap_or(0.0);
        let limit = gpt4
            .get("maxRequestUsage")
            .filter(|v| is_truthy(v))
            .and_then(json_float);
        let (pct, detail) = match limit {
            Some(l) => (
                Some(used / l * 100.0),
                format!("{}/{}", used as i64, l as i64),
            ),
            None => (None, format!("{} reqs", used as i64)),
        };
        return q(
            "Pro",
            pct,
            next_month_reset(data.get("startOfMonth").and_then(Value::as_str)),
            truncate_text(Some(&detail), 32),
        );
    }
    if let Some(plan) = data
        .get("individualUsage")
        .and_then(|i| i.get("plan"))
        .filter(|p| p.is_object())
    {
        let used = plan.get("used").and_then(json_float).unwrap_or(0.0);
        let limit = plan.get("limit").and_then(json_float).unwrap_or(0.0);
        let pct = (limit > 0.0).then(|| used / limit * 100.0);
        let detail = (limit != 0.0)
            .then(|| truncate_text(Some(&format!("{}/{}", used as i64, limit as i64)), 32))
            .flatten();
        return q(
            "Plan",
            pct,
            next_month_reset(data.get("billingCycleEnd").and_then(Value::as_str)),
            detail,
        );
    }
    q("Cursor", None, None, Some("Active".to_string()))
}

/// Read `cursorAuth/accessToken` from a private copy of the database (Cursor keeps it
/// open and locked while running).
pub fn read_local_token(db_path: &Path) -> Result<Option<String>, String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let copy = tmp.path().join("state.vscdb");
    std::fs::copy(db_path, &copy).map_err(|e| e.to_string())?;
    let conn = rusqlite::Connection::open_with_flags(
        &copy,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| e.to_string())?;
    conn.busy_timeout(Duration::from_secs(1))
        .map_err(|e| e.to_string())?;
    let row: Option<rusqlite::types::Value> = conn
        .query_row(
            "SELECT value FROM ItemTable WHERE key = 'cursorAuth/accessToken' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other.to_string()),
        })?;
    Ok(match row {
        Some(rusqlite::types::Value::Text(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    })
}

pub struct CursorCollector {
    db_path: PathBuf,
    home: Option<PathBuf>,
    api: Box<dyn CursorApi>,
    api_key: Option<String>,
    status: ToolStatus,
    last_cwd: Option<PathBuf>,
}

impl Default for CursorCollector {
    fn default() -> Self {
        Self::new(
            default_cursor_db_path(),
            None,
            Box::new(HttpCursorApi::default()),
            std::env::var("CURSOR_API_KEY")
                .ok()
                .filter(|k| !k.is_empty()),
        )
    }
}

impl CursorCollector {
    /// `home` is where `.cursor/` lives (None = the user's home).
    pub fn new(
        db_path: PathBuf,
        home: Option<PathBuf>,
        api: Box<dyn CursorApi>,
        api_key: Option<String>,
    ) -> Self {
        Self {
            db_path,
            home,
            api,
            api_key,
            status: ToolStatus::default_for(ToolId::Cursor),
            last_cwd: None,
        }
    }

    fn enrich_details(&self, mut d: ToolDetails) -> ToolDetails {
        let eco = inspect_ecosystem_counts(ToolId::Cursor, self.home.as_deref(), 60);
        let (cwd_name, branch, modified) = inspect_git_workspace(self.last_cwd.as_deref(), 5);
        d.plugins_count = Some(eco.plugins_count);
        d.skills_count = Some(eco.skills_count);
        d.agents_count = Some(eco.agents_count);
        d.hooks_count = Some(eco.hooks_count);
        d.mcps_count = Some(eco.mcps_count);
        if cwd_name.as_deref().is_some_and(|c| !c.is_empty()) {
            d.cwd_name = cwd_name;
        }
        if branch.as_deref().is_some_and(|b| !b.is_empty()) {
            d.git_branch = branch;
        }
        if modified.is_some() {
            d.git_modified = modified;
        }
        d
    }

    fn degrade(&mut self, msg: &str, unconfigured: bool, keep_prev: bool) -> ToolStatus {
        let prev = keep_prev.then(|| self.status.clone());
        self.status = degrade_status(prev.as_ref(), ToolId::Cursor, msg, unconfigured, "local_db");
        self.status.clone()
    }

    fn http_error(&mut self, err: HttpError) -> ToolStatus {
        let msg = match err {
            HttpError::Status(401) => "Session expired (401)".to_string(),
            HttpError::Status(403) => "Auth required (403)".to_string(),
            HttpError::Status(code) => format!("HTTP {code}"),
            HttpError::Other(e) => {
                truncate_text(Some(&e), 80).unwrap_or_else(|| "Cursor poll error".to_string())
            }
        };
        self.degrade(&msg, false, true)
    }

    pub fn poll_at(&mut self, now: DateTime<Utc>) -> ToolStatus {
        if let Some(key) = self.api_key.clone() {
            let payload = match self.api.team_spend(&key) {
                Ok(p) => p,
                Err(e) => return self.http_error(e),
            };
            let members: Vec<&Value> = payload
                .get("teamMemberSpend")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter(|m| m.is_object()).collect())
                .unwrap_or_default();
            let int = |m: &Value, k: &str| m.get(k).and_then(json_float).unwrap_or(0.0) as i64;
            let total_cents: i64 = members.iter().map(|m| int(m, "spendCents")).sum();
            let limit_cents = members
                .iter()
                .map(|m| int(m, "hardLimitOverrideDollars") * 100)
                .max()
                .unwrap_or(0);
            let pct = (limit_cents > 0).then(|| total_cents as f64 / limit_cents as f64 * 100.0);
            self.status.connection = ConnectionState::Online;
            self.status.primary_quota = Some(QuotaWindow {
                label: "Team".to_string(),
                used_percent: pct.map(clamp_percent),
                resets_at: None,
                detail_text: truncate_text(
                    Some(&format!("${:.2}", total_cents as f64 / 100.0)),
                    32,
                ),
            });
            self.status.last_updated = Some(now);
            self.status.source_mode = "team_api".to_string();
            self.status.error_message = None;
            return self.status.clone();
        }

        if !self.db_path.is_file() {
            return self.degrade("Cursor state.vscdb not found", true, false);
        }
        let token = match read_local_token(&self.db_path) {
            Ok(Some(t)) => t,
            Ok(None) => return self.degrade("No local Cursor session token", true, true),
            Err(e) => return self.http_error(HttpError::Other(e)),
        };
        let usage = match self.api.usage(&token) {
            Ok(u) => u,
            Err(e) => return self.http_error(e),
        };
        let quota = parse_usage_json(&usage);
        let details = self.enrich_details(self.status.details.clone());
        self.status.connection = ConnectionState::Online;
        self.status.primary_quota = Some(quota);
        self.status.last_updated = Some(now);
        self.status.source_mode = "local_db".to_string();
        self.status.error_message = None;
        self.status.details = details;
        self.status.clone()
    }

    pub fn ingest_event_at(&mut self, payload: &Value, now: DateTime<Utc>) -> ToolStatus {
        let event = match payload.get("event").filter(|v| is_truthy(v)) {
            Some(Value::String(s)) => s.to_lowercase(),
            Some(v) => v.to_string().to_lowercase(),
            None => "status_update".to_string(),
        };
        let mut activity = self.status.activity;
        let mut activity_since = self.status.activity_since;

        if let Some(c) = payload
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            self.last_cwd = Some(PathBuf::from(c));
        }
        match event.as_str() {
            "thinking_start" | "thinking_heartbeat" | "beforesubmitprompt" => {
                activity = ActivityState::Thinking;
                activity_since = Some(now);
            }
            "thinking_stop" | "stop" => {
                activity = ActivityState::Idle;
                activity_since = None;
            }
            _ => {}
        }

        let mut primary = self.status.primary_quota.clone();
        if payload
            .get("primary_used_percent")
            .is_some_and(|v| !v.is_null())
        {
            let detail = truncate_text(payload.get("detail_text").and_then(Value::as_str), 32)
                .or_else(|| primary.as_ref().and_then(|p| p.detail_text.clone()));
            primary = Some(QuotaWindow {
                label: primary
                    .as_ref()
                    .map_or("Pro".to_string(), |p| p.label.clone()),
                used_percent: payload
                    .get("primary_used_percent")
                    .and_then(json_float)
                    .map(clamp_percent),
                resets_at: None,
                detail_text: detail,
            });
        }

        let src_mode = if self.status.source_mode == "none" {
            "hook".to_string()
        } else {
            self.status.source_mode.clone()
        };
        let mut d = self.status.details.clone();
        d.last_activity_at = Some(now);
        d.current_action = py_truncate(payload.get("current_action"), 48);
        let details = self.enrich_details(d);
        let active_model = truncate_text(payload.get("active_model").and_then(Value::as_str), 28)
            .or_else(|| self.status.active_model.clone());

        if self.status.connection == ConnectionState::Unconfigured {
            self.status.connection = ConnectionState::Online;
        }
        self.status.activity = activity;
        self.status.activity_since = activity_since;
        self.status.active_model = active_model;
        self.status.primary_quota = primary;
        self.status.last_updated = Some(now);
        self.status.source_mode = src_mode;
        self.status.error_message = None;
        self.status.details = details;
        self.status.clone()
    }
}

impl ToolCollector for CursorCollector {
    fn name(&self) -> ToolId {
        ToolId::Cursor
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
