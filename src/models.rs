//! Canonical data models, enumerations, validation, and watchdog logic.

use std::collections::{BTreeMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use image::RgbImage;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

pub fn utc_now() -> DateTime<Utc> {
    Utc::now()
}

/// Collapse whitespace and truncate to `max_len` characters with an ellipsis.
/// Unlike Python, empty input gives `None` (Python returns "", which callers treat as falsy).
pub fn truncate_text(text: Option<&str>, max_len: usize) -> Option<String> {
    let raw = text?;
    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim();
    if trimmed.is_empty() {
        return None;
    }
    let count = trimmed.chars().count();
    if count <= max_len {
        return Some(trimmed.to_string());
    }
    // Python collectors.base.truncate_text: cut to max_len - 1 chars plus "…".
    if max_len <= 1 {
        return Some(trimmed.chars().take(max_len).collect());
    }
    let prefix: String = trimmed.chars().take(max_len - 1).collect();
    Some(format!("{prefix}…"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolId {
    ClaudeCode,
    Cursor,
    Antigravity,
}

impl ToolId {
    pub const ALL: [ToolId; 3] = [ToolId::ClaudeCode, ToolId::Cursor, ToolId::Antigravity];

    pub fn as_str(self) -> &'static str {
        match self {
            ToolId::ClaudeCode => "claude_code",
            ToolId::Cursor => "cursor",
            ToolId::Antigravity => "antigravity",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            ToolId::ClaudeCode => "Claude Code",
            ToolId::Cursor => "Cursor",
            ToolId::Antigravity => "Antigravity",
        }
    }

    pub fn badge_name(self) -> &'static str {
        match self {
            ToolId::ClaudeCode => "claude-code",
            ToolId::Cursor => "cursor",
            ToolId::Antigravity => "antigravity",
        }
    }
}

impl FromStr for ToolId {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "claude_code" | "claude" => Ok(ToolId::ClaudeCode),
            "cursor" => Ok(ToolId::Cursor),
            "antigravity" | "agy" => Ok(ToolId::Antigravity),
            other => Err(format!("Unknown tool: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    Online,
    Stale,
    Offline,
    #[default]
    Unconfigured,
}

impl ConnectionState {
    pub fn as_str(self) -> &'static str {
        match self {
            ConnectionState::Online => "online",
            ConnectionState::Stale => "stale",
            ConnectionState::Offline => "offline",
            ConnectionState::Unconfigured => "unconfigured",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ActivityState {
    #[default]
    Idle,
    Thinking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
#[value(rename_all = "snake_case")]
pub enum LayoutMode {
    #[default]
    Terminal,
    Overview,
    Focus,
    Hybrid,
    /// PC metrics and AI context (Rust only).
    Dashboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
#[value(rename_all = "snake_case")]
pub enum TerminalViewMode {
    #[default]
    Auto,
    Multi,
    Detail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
#[value(rename_all = "snake_case")]
pub enum ThemeMode {
    White,
    #[default]
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
#[value(rename_all = "snake_case")]
pub enum OutputMode {
    #[default]
    TrccCoexist,
    DirectHardware,
}

impl OutputMode {
    pub fn as_str(self) -> &'static str {
        match self {
            OutputMode::TrccCoexist => "trcc_coexist",
            OutputMode::DirectHardware => "direct_hardware",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
#[value(rename_all = "snake_case")]
pub enum UsbFrameFormat {
    #[default]
    Jpeg,
    Rgb565,
    Rgb565Be,
}

impl UsbFrameFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            UsbFrameFormat::Jpeg => "jpeg",
            UsbFrameFormat::Rgb565 => "rgb565",
            UsbFrameFormat::Rgb565Be => "rgb565_be",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
#[value(rename_all = "snake_case")]
pub enum SimulationPreset {
    #[default]
    None,
    AllThinking,
    ClaudeThinking,
    HighQuota,
    MixedOffline,
}

pub fn clamp_percent(value: f64) -> f64 {
    let clamped = value.clamp(0.0, 100.0);
    (clamped * 100.0).round() / 100.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaWindow {
    pub label: String,
    #[serde(default)]
    pub used_percent: Option<f64>,
    #[serde(default)]
    pub resets_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub detail_text: Option<String>,
}

impl QuotaWindow {
    pub fn new(label: impl Into<String>, used_percent: Option<f64>) -> Self {
        Self {
            label: truncate_text(Some(&label.into()), 24).unwrap_or_else(|| "Pool".to_string()),
            used_percent: used_percent.map(clamp_percent),
            resets_at: None,
            detail_text: None,
        }
    }

    pub fn normalize(mut self) -> Self {
        self.used_percent = self.used_percent.map(clamp_percent);
        self.detail_text = truncate_text(self.detail_text.as_deref(), 32);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ToolDetails {
    pub cli_version: Option<String>,
    pub context_used_percent: Option<f64>,
    pub context_tokens_text: Option<String>,
    pub cwd_name: Option<String>,
    pub git_branch: Option<String>,
    pub git_modified: Option<u32>,
    pub current_action: Option<String>,
    pub last_activity_at: Option<DateTime<Utc>>,
    pub plugins_count: Option<u32>,
    pub skills_count: Option<u32>,
    pub agents_count: Option<u32>,
    pub mcps_count: Option<u32>,
    pub hooks_count: Option<u32>,
    pub tokens_session: Option<u64>,
    pub tokens_today: Option<u64>,
    pub tokens_month: Option<u64>,
    pub cost_session_usd: Option<f64>,
    pub cost_today_usd: Option<f64>,
    pub cost_month_usd: Option<f64>,
    /// Last 60 min in 5-min buckets (tokens, oldest first).
    pub activity_buckets: Option<Vec<u64>>,
    /// Estimated USD spent in the last 60 min.
    pub cost_last_hour_usd: Option<f64>,
}

impl ToolDetails {
    pub fn normalize(mut self) -> Self {
        self.context_used_percent = self.context_used_percent.map(clamp_percent);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolStatus {
    pub tool_id: ToolId,
    pub display_name: String,
    pub icon_key: String,
    pub connection: ConnectionState,
    pub activity: ActivityState,
    pub activity_since: Option<DateTime<Utc>>,
    pub active_model: Option<String>,
    pub primary_quota: Option<QuotaWindow>,
    pub secondary_quota: Option<QuotaWindow>,
    pub last_updated: Option<DateTime<Utc>>,
    pub source_mode: String,
    pub error_message: Option<String>,
    pub details: ToolDetails,
}

impl Default for ToolStatus {
    fn default() -> Self {
        Self::default_for(ToolId::ClaudeCode)
    }
}

impl ToolStatus {
    pub fn default_for(tool_id: ToolId) -> Self {
        Self {
            tool_id,
            display_name: tool_id.display_name().to_string(),
            icon_key: tool_id.as_str().to_string(),
            connection: ConnectionState::Unconfigured,
            activity: ActivityState::Idle,
            activity_since: None,
            active_model: None,
            primary_quota: None,
            secondary_quota: None,
            last_updated: None,
            source_mode: "none".to_string(),
            error_message: None,
            details: ToolDetails::default(),
        }
    }

    pub fn normalize(mut self) -> Self {
        self.active_model = truncate_text(self.active_model.as_deref(), 28);
        self.primary_quota = self.primary_quota.map(QuotaWindow::normalize);
        self.secondary_quota = self.secondary_quota.map(QuotaWindow::normalize);
        self.details = self.details.normalize();
        self
    }
}

/// AI applications that are not `ToolId`s (no hooks, Rust-only dashboard rows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AiAppId {
    #[default]
    OpenCode,
    Codex,
    Grok,
}

impl AiAppId {
    pub fn display_name(self) -> &'static str {
        match self {
            AiAppId::OpenCode => "OpenCode",
            AiAppId::Codex => "Codex",
            AiAppId::Grok => "Grok",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AiAppStatus {
    pub app: AiAppId,
    pub model: Option<String>,
    pub thinking: bool,
    pub action: Option<String>,
    pub last_activity_at: Option<DateTime<Utc>>,
    pub context_used_tokens: Option<u64>,
    pub context_window: Option<u64>,
    pub primary_quota: Option<QuotaWindow>,
    pub secondary_quota: Option<QuotaWindow>,
    pub tok_per_sec: Option<f64>,
    /// Local server label, e.g. "Strata (local)".
    pub server: Option<String>,
}

pub fn apply_thinking_watchdog(
    mut status: ToolStatus,
    now: DateTime<Utc>,
    timeout_sec: u64,
) -> ToolStatus {
    if status.activity != ActivityState::Thinking {
        return status;
    }
    if let Some(since) = status.activity_since {
        let elapsed = (now - since).num_seconds();
        if elapsed >= timeout_sec as i64 {
            status.activity = ActivityState::Idle;
            status.activity_since = None;
            status.details.last_activity_at = Some(now);
            status.details.current_action = None;
        }
    }
    status
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SystemTelemetry {
    pub available: bool,
    pub cpu_percent: Option<f64>,
    pub cpu_temp_c: Option<f64>,
    pub gpu_percent: Option<f64>,
    pub gpu_temp_c: Option<f64>,
    pub ram_percent: Option<f64>,
    pub last_updated: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_mem_used_mib: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_mem_total_mib: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ram_used_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ram_total_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net_down_bps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net_up_bps: Option<u64>,
    /// Download bytes/s, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub net_history: Vec<u64>,
}

#[derive(Debug, Error)]
pub enum ValidationError {
    #[error("{0}")]
    Invalid(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DashboardProfile {
    pub layout: LayoutMode,
    pub theme: ThemeMode,
    pub output_mode: OutputMode,
    pub enabled_tools: Vec<ToolId>,
    pub show_pc_telemetry: bool,
    pub show_reset_timers: bool,
    pub show_preview_window: bool,
    pub terminal_view: TerminalViewMode,
    pub single_focus_cooldown_sec: u32,
    pub show_terminal_quote: bool,
    pub thinking_timeout_sec: u64,
    pub active_fps: u32,
    pub idle_fps: u32,
    pub jpeg_quality: u8,
    pub usb_format: UsbFrameFormat,
    pub usb_vid: u16,
    pub usb_pid: u16,
    pub bind_host: String,
    pub bind_port: u16,
}

impl Default for DashboardProfile {
    fn default() -> Self {
        Self {
            layout: LayoutMode::Terminal,
            theme: ThemeMode::Dark,
            output_mode: OutputMode::TrccCoexist,
            enabled_tools: vec![ToolId::ClaudeCode, ToolId::Cursor, ToolId::Antigravity],
            show_pc_telemetry: true,
            show_reset_timers: true,
            show_preview_window: false,
            terminal_view: TerminalViewMode::Auto,
            single_focus_cooldown_sec: 25,
            show_terminal_quote: false,
            thinking_timeout_sec: 120,
            active_fps: 12,
            idle_fps: 1,
            jpeg_quality: 90,
            usb_format: UsbFrameFormat::Jpeg,
            usb_vid: 0x87AD,
            usb_pid: 0x70DB,
            bind_host: "127.0.0.1".to_string(),
            bind_port: 18480,
        }
    }
}

impl DashboardProfile {
    pub fn validate(&mut self) -> Result<(), ValidationError> {
        let host = self.bind_host.trim();
        if !matches!(host, "127.0.0.1" | "localhost" | "::1") {
            return Err(ValidationError::Invalid(format!(
                "bind_host must stay local (127.0.0.1, localhost, ::1), got {host}"
            )));
        }
        self.bind_host = host.to_string();

        if self.bind_port < 1024 {
            return Err(ValidationError::Invalid(format!(
                "bind_port must be >= 1024, got {}",
                self.bind_port
            )));
        }
        if !(15..=900).contains(&self.thinking_timeout_sec) {
            return Err(ValidationError::Invalid(
                "thinking_timeout_sec must be between 15 and 900".to_string(),
            ));
        }
        if !(10..=30).contains(&self.active_fps) {
            return Err(ValidationError::Invalid(
                "active_fps must be between 10 and 30".to_string(),
            ));
        }
        if !(1..=5).contains(&self.idle_fps) {
            return Err(ValidationError::Invalid(
                "idle_fps must be between 1 and 5".to_string(),
            ));
        }
        if !(60..=98).contains(&self.jpeg_quality) {
            return Err(ValidationError::Invalid(
                "jpeg_quality must be between 60 and 98".to_string(),
            ));
        }
        if self.single_focus_cooldown_sec > 300 {
            return Err(ValidationError::Invalid(
                "single_focus_cooldown_sec must be <= 300".to_string(),
            ));
        }

        let mut seen = HashSet::new();
        let mut deduped = Vec::new();
        for &tid in &self.enabled_tools {
            if seen.insert(tid) {
                deduped.push(tid);
            }
        }
        if deduped.is_empty() {
            return Err(ValidationError::Invalid(
                "enabled_tools must contain at least one tool".to_string(),
            ));
        }
        self.enabled_tools = deduped;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SimulationState {
    pub enabled: bool,
    pub preset: SimulationPreset,
    pub overrides: BTreeMap<ToolId, ToolStatus>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TransportHealth {
    pub requested_mode: OutputMode,
    pub active_mode: OutputMode,
    pub connected: bool,
    pub fallback_active: bool,
    pub device_label: String,
    pub last_error: Option<String>,
    pub frames_sent: u64,
    pub current_fps: f64,
}

impl Default for TransportHealth {
    fn default() -> Self {
        Self {
            requested_mode: OutputMode::TrccCoexist,
            active_mode: OutputMode::TrccCoexist,
            connected: true,
            fallback_active: false,
            device_label: "Preview / TRCC Screen Cast".to_string(),
            last_error: None,
            frames_sent: 0,
            current_fps: 1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct EventPayload {
    pub event: String,
    pub active_model: Option<String>,
    pub raw_statusline: Option<Value>,
    pub primary_used_percent: Option<f64>,
    pub resets_at: Option<DateTime<Utc>>,
    pub detail_text: Option<String>,
    pub cwd: Option<String>,
    pub current_action: Option<String>,
    pub cli_version: Option<String>,
    pub ls_address: Option<String>,
    pub csrf_token: Option<String>,
    pub transcript_path: Option<String>,
    pub conversation_id: Option<String>,
}

/// GitHub contributions of the last year (dashboard).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GithubActivity {
    pub total: u32,
    pub today: u32,
    pub streak_days: u32,
    /// Level 0..=4 per day, oldest first, ending on `last_date`.
    pub levels: Vec<u8>,
    pub last_date: chrono::NaiveDate,
}

/// Whether the shown media is playing or held in pause.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackState {
    Playing,
    Paused,
}

/// What the Windows media controls report as playing (dashboard bottom block).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NowPlaying {
    /// Display label: "Spotify", "Amazon Music", "Edge", "Chrome", ...
    pub app: String,
    pub title: String,
    pub artist: Option<String>,
    pub state: PlaybackState,
    /// Position at `sampled_at`, in seconds.
    pub position_sec: Option<f64>,
    pub duration_sec: Option<f64>,
    pub sampled_at: DateTime<Utc>,
    /// Cover already scaled to 82x82; never serialized.
    #[serde(skip)]
    pub cover: Option<Arc<RgbImage>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StateSnapshot {
    pub tools: BTreeMap<ToolId, ToolStatus>,
    pub telemetry: SystemTelemetry,
    pub simulation: SimulationState,
    /// OpenCode, Codex and Grok (Rust only; omitted when empty).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai_apps: Vec<AiAppStatus>,
    /// What is playing (dashboard only; the cover is never serialized).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now_playing: Option<NowPlaying>,
    /// GitHub contributions (dashboard only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<GithubActivity>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectorDiagnostic {
    pub connection: ConnectionState,
    pub source_mode: String,
    pub error_message: Option<String>,
    pub last_updated: Option<DateTime<Utc>>,
    pub poll_error: Option<String>,
    pub poll_error_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthResponse {
    pub transport: TransportHealth,
    pub collectors: BTreeMap<ToolId, CollectorDiagnostic>,
    pub log_file: Option<String>,
}
