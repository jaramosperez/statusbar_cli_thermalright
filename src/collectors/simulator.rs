//! Live simulation presets for rapid 480x480 visual experimentation.
//! Port of `statusbar.collectors.simulator`.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, Utc};

use crate::models::{
    ActivityState, ConnectionState, QuotaWindow, SimulationPreset, SimulationState, ToolDetails,
    ToolId, ToolStatus,
};

struct Sim {
    conn: ConnectionState,
    activity: ActivityState,
    model: Option<&'static str>,
    pct: Option<f64>,
    sec_pct: Option<f64>,
    sec_label: &'static str,
    sec_detail: Option<&'static str>,
    detail: Option<&'static str>,
    hours_left: f64,
    err: Option<&'static str>,
    details: ToolDetails,
}

impl Default for Sim {
    fn default() -> Self {
        Self {
            conn: ConnectionState::Online,
            activity: ActivityState::Idle,
            model: None,
            pct: Some(35.0),
            sec_pct: None,
            sec_label: "7d",
            sec_detail: Some("Ctx 38%"),
            detail: None,
            hours_left: 2.5,
            err: None,
            details: ToolDetails::default(),
        }
    }
}

fn sim_status(tid: ToolId, s: Sim, now: DateTime<Utc>) -> ToolStatus {
    let label = match tid {
        ToolId::ClaudeCode => "5h",
        ToolId::Cursor => "Pro",
        _ => "GEM",
    };
    let online = s.conn != ConnectionState::Offline;
    let primary = online.then(|| QuotaWindow {
        label: label.to_string(),
        used_percent: s.pct,
        resets_at: s
            .pct
            .map(|_| now + Duration::milliseconds((s.hours_left * 3_600_000.0) as i64)),
        detail_text: s.detail.map(str::to_string),
    });
    let secondary = (online && s.sec_pct.is_some()).then(|| QuotaWindow {
        label: s.sec_label.to_string(),
        used_percent: s.sec_pct,
        resets_at: s
            .sec_label
            .eq_ignore_ascii_case("7d")
            .then(|| now + Duration::days(4) + Duration::hours(6)),
        detail_text: s.sec_detail.map(str::to_string),
    });
    ToolStatus {
        tool_id: tid,
        display_name: tid.display_name().to_string(),
        icon_key: tid.as_str().to_string(),
        connection: s.conn,
        activity: s.activity,
        activity_since: (s.activity == ActivityState::Thinking).then_some(now),
        active_model: s.model.map(str::to_string),
        primary_quota: primary,
        secondary_quota: secondary,
        last_updated: Some(now),
        source_mode: "simulated".to_string(),
        error_message: s.err.map(str::to_string),
        details: s.details,
    }
}

fn rich_claude_details(
    action: &str,
    ctx_pct: f64,
    sess_cost: f64,
    now: DateTime<Utc>,
) -> ToolDetails {
    ToolDetails {
        cli_version: Some("2.1.76".into()),
        context_used_percent: Some(ctx_pct),
        context_tokens_text: Some("76K/200K".into()),
        cwd_name: Some("statusbar".into()),
        git_branch: Some("001-thermalright-ai-panel".into()),
        git_modified: Some(3),
        current_action: Some(action.into()),
        last_activity_at: Some(now),
        plugins_count: Some(12),
        skills_count: Some(28),
        agents_count: Some(6),
        mcps_count: Some(3),
        hooks_count: Some(4),
        tokens_session: Some(76_400),
        tokens_today: Some(1_420_000),
        tokens_month: Some(42_800_000),
        cost_session_usd: Some(sess_cost),
        cost_today_usd: Some(6.85),
        cost_month_usd: Some(184.40),
        ..Default::default()
    }
}

/// Applies [`SimulationState`] presets or custom overrides over live tool snapshots.
#[derive(Debug, Default, Clone, Copy)]
pub struct StateSimulator;

impl StateSimulator {
    pub fn apply(
        &self,
        live: &BTreeMap<ToolId, ToolStatus>,
        sim: &SimulationState,
    ) -> BTreeMap<ToolId, ToolStatus> {
        self.apply_at(live, sim, Utc::now())
    }

    pub fn apply_at(
        &self,
        live: &BTreeMap<ToolId, ToolStatus>,
        sim: &SimulationState,
        now: DateTime<Utc>,
    ) -> BTreeMap<ToolId, ToolStatus> {
        if !sim.enabled {
            return live.clone();
        }
        use ActivityState::{Idle, Thinking};
        use ToolId::{Antigravity, ClaudeCode, Cursor};
        let preset: Option<[(ToolId, Sim); 3]> = match sim.preset {
            SimulationPreset::None => None,
            SimulationPreset::AllThinking => Some([
                (
                    ClaudeCode,
                    Sim {
                        activity: Thinking,
                        model: Some("Claude Opus 4"),
                        pct: Some(44.0),
                        sec_pct: Some(19.0),
                        detail: Some("$1.42"),
                        details: rich_claude_details("Tool: pytest -v", 38.0, 1.42, now),
                        ..Sim::default()
                    },
                ),
                (
                    Cursor,
                    Sim {
                        activity: Thinking,
                        model: Some("Composer"),
                        pct: Some(62.0),
                        detail: Some("310/500"),
                        hours_left: 144.0,
                        details: ToolDetails {
                            cwd_name: Some("statusbar".into()),
                            git_branch: Some("main".into()),
                            git_modified: Some(2),
                            current_action: Some("Editing widgets.py".into()),
                            skills_count: Some(14),
                            mcps_count: Some(2),
                            hooks_count: Some(2),
                            ..ToolDetails::default()
                        },
                        ..Sim::default()
                    },
                ),
                (
                    Antigravity,
                    Sim {
                        activity: Thinking,
                        model: Some("Gemini 4 Neon"),
                        pct: Some(28.0),
                        sec_pct: Some(28.0),
                        sec_label: "CRD",
                        sec_detail: Some("720 left"),
                        detail: Some("720 left"),
                        details: ToolDetails {
                            cwd_name: Some("statusbar".into()),
                            current_action: Some("Running plan".into()),
                            plugins_count: Some(4),
                            skills_count: Some(24),
                            mcps_count: Some(1),
                            ..ToolDetails::default()
                        },
                        ..Sim::default()
                    },
                ),
            ]),
            SimulationPreset::ClaudeThinking => Some([
                (
                    ClaudeCode,
                    Sim {
                        activity: Thinking,
                        model: Some("Opus 4.6 (200K)"),
                        pct: Some(42.0),
                        sec_pct: Some(18.0),
                        detail: Some("$1.42"),
                        details: rich_claude_details("Tool: pytest -v", 38.0, 1.42, now),
                        ..Sim::default()
                    },
                ),
                (
                    Cursor,
                    Sim {
                        activity: Idle,
                        model: Some("Pro"),
                        pct: Some(38.0),
                        detail: Some("190/500"),
                        hours_left: 200.0,
                        ..Sim::default()
                    },
                ),
                (
                    Antigravity,
                    Sim {
                        activity: Idle,
                        model: Some("Gemini 4"),
                        pct: Some(16.0),
                        sec_pct: Some(16.0),
                        sec_label: "CRD",
                        sec_detail: Some("840 left"),
                        detail: Some("840 left"),
                        ..Sim::default()
                    },
                ),
            ]),
            SimulationPreset::HighQuota => Some([
                (
                    ClaudeCode,
                    Sim {
                        activity: Thinking,
                        model: Some("Opus 4.6"),
                        pct: Some(93.0),
                        sec_pct: Some(82.0),
                        detail: Some("$4.10"),
                        hours_left: 0.45,
                        details: rich_claude_details("Refactoring engine", 84.0, 4.10, now),
                        ..Sim::default()
                    },
                ),
                (
                    Cursor,
                    Sim {
                        activity: Idle,
                        model: Some("Pro"),
                        pct: Some(86.0),
                        detail: Some("430/500"),
                        hours_left: 18.0,
                        ..Sim::default()
                    },
                ),
                (
                    Antigravity,
                    Sim {
                        activity: Idle,
                        model: Some("Gemini 4 Neon"),
                        pct: Some(78.0),
                        sec_pct: Some(78.0),
                        sec_label: "CRD",
                        sec_detail: Some("220 left"),
                        detail: Some("220 left"),
                        ..Sim::default()
                    },
                ),
            ]),
            SimulationPreset::MixedOffline => Some([
                (
                    ClaudeCode,
                    Sim {
                        activity: Thinking,
                        model: Some("Claude Sonnet"),
                        pct: Some(31.0),
                        sec_pct: Some(12.0),
                        detail: Some("$0.54"),
                        details: rich_claude_details("Analyzing spec", 24.0, 0.54, now),
                        ..Sim::default()
                    },
                ),
                (
                    Cursor,
                    Sim {
                        conn: ConnectionState::Stale,
                        pct: Some(64.0),
                        detail: Some("320/500"),
                        ..Sim::default()
                    },
                ),
                (
                    Antigravity,
                    Sim {
                        conn: ConnectionState::Offline,
                        pct: None,
                        err: Some("Antigravity LS offline"),
                        ..Sim::default()
                    },
                ),
            ]),
        };

        let mut result = match preset {
            Some(entries) => entries
                .into_iter()
                .map(|(tid, s)| (tid, sim_status(tid, s, now)))
                .collect(),
            None => live.clone(),
        };
        for (tid, status) in &sim.overrides {
            result.insert(*tid, status.clone());
        }
        result
    }
}
