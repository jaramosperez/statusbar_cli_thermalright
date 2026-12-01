//! Collector trait, shared degradation helpers, and concrete collector modules.

// TODO(phase2): pub mod antigravity;
// TODO(phase2): pub mod claude;
// TODO(phase2): pub mod cursor;
pub mod local_insights;
// TODO(phase2): pub mod simulator;
// TODO(phase2): pub mod telemetry;

use serde_json::Value;

use crate::models::{truncate_text, ActivityState, ConnectionState, ToolId, ToolStatus};

pub trait ToolCollector: Send + Sync {
    fn name(&self) -> ToolId;
    fn poll(&mut self) -> ToolStatus;
    fn ingest_event(&mut self, payload: &Value) -> ToolStatus;
    fn restore_cached_status(&mut self, cached: &ToolStatus);
}

pub fn degrade_status(
    prev: Option<&ToolStatus>,
    tool_id: ToolId,
    error_message: &str,
    unconfigured: bool,
    source_mode: &str,
) -> ToolStatus {
    let base = prev
        .cloned()
        .unwrap_or_else(|| ToolStatus::default_for(tool_id));
    let next_conn = if unconfigured {
        ConnectionState::Unconfigured
    } else if base.last_updated.is_some() {
        ConnectionState::Stale
    } else {
        ConnectionState::Offline
    };
    ToolStatus {
        tool_id,
        display_name: tool_id.display_name().to_string(),
        icon_key: tool_id.as_str().to_string(),
        connection: next_conn,
        activity: ActivityState::Idle,
        activity_since: None,
        active_model: base.active_model,
        primary_quota: base.primary_quota,
        secondary_quota: base.secondary_quota,
        last_updated: base.last_updated,
        source_mode: source_mode.to_string(),
        error_message: truncate_text(Some(error_message), 120),
        details: base.details,
    }
}
