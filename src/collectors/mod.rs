//! Collector trait, shared degradation helpers, and concrete collector modules.

pub mod ai_apps;
pub mod antigravity;
pub mod antigravity_ls;
pub mod antigravity_quota;
pub mod claude;
pub mod codex;
pub mod cursor;
pub mod github;
pub mod gpu;
pub mod grok;
pub mod local_insights;
pub mod local_llm;
pub mod media;
pub mod network;
pub mod opencode;
pub mod simulator;
pub mod telemetry;

use serde_json::Value;

use crate::models::{ActivityState, ConnectionState, ToolId, ToolStatus};

pub trait ToolCollector: Send + Sync {
    fn name(&self) -> ToolId;
    fn poll(&mut self) -> ToolStatus;
    fn ingest_event(&mut self, payload: &Value) -> ToolStatus;
    fn restore_cached_status(&mut self, cached: &ToolStatus);
}

/// Port of Python `collectors.base.degrade_status`: keep the previous snapshot as *stale*
/// when it already had a quota, otherwise report offline / unconfigured.
pub fn degrade_status(
    prev: Option<&ToolStatus>,
    tool_id: ToolId,
    error_message: &str,
    unconfigured: bool,
    source_mode: &str,
) -> ToolStatus {
    if let Some(p) = prev.filter(|p| p.primary_quota.is_some() || p.secondary_quota.is_some()) {
        let mut s = p.clone();
        s.connection = ConnectionState::Stale;
        s.error_message = Some(error_message.to_string());
        if s.source_mode.is_empty() {
            s.source_mode = source_mode.to_string();
        }
        return s;
    }
    ToolStatus {
        connection: if unconfigured {
            ConnectionState::Unconfigured
        } else {
            ConnectionState::Offline
        },
        activity: ActivityState::Idle,
        source_mode: source_mode.to_string(),
        error_message: Some(error_message.to_string()),
        ..ToolStatus::default_for(tool_id)
    }
}
