"""Live simulation presets for rapid 480x480 visual experimentation."""

from __future__ import annotations

from datetime import timedelta

from statusbar.models import (
    TOOL_DISPLAY_NAMES,
    ActivityState,
    ConnectionState,
    QuotaWindow,
    SimulationPreset,
    SimulationState,
    ToolDetails,
    ToolId,
    ToolStatus,
    utc_now,
)


def _sim_status(
    tid: ToolId,
    *,
    conn: ConnectionState = ConnectionState.online,
    activity: ActivityState = ActivityState.idle,
    model: str | None = None,
    pct: float | None = 35.0,
    sec_pct: float | None = None,
    sec_label: str = "7d",
    sec_detail: str | None = "Ctx 38%",
    detail: str | None = None,
    hours_left: float = 2.5,
    err: str | None = None,
    details: ToolDetails | None = None,
) -> ToolStatus:
    now = utc_now()
    lbl = "5h" if tid == ToolId.claude_code else ("Pro" if tid == ToolId.cursor else "GEM")
    primary = (
        QuotaWindow(
            label=lbl,
            used_percent=pct,
            resets_at=now + timedelta(hours=hours_left) if pct is not None else None,
            detail_text=detail,
        )
        if conn != ConnectionState.offline
        else None
    )
    secondary = (
        QuotaWindow(
            label=sec_label,
            used_percent=sec_pct,
            resets_at=now + timedelta(days=4, hours=6) if sec_label.lower() == "7d" else None,
            detail_text=sec_detail,
        )
        if sec_pct is not None and conn != ConnectionState.offline
        else None
    )
    return ToolStatus(
        tool_id=tid,
        display_name=TOOL_DISPLAY_NAMES[tid],
        icon_key=tid.value,
        connection=conn,
        activity=activity,
        activity_since=now if activity == ActivityState.thinking else None,
        active_model=model,
        primary_quota=primary,
        secondary_quota=secondary,
        last_updated=now,
        source_mode="simulated",
        error_message=err,
        details=details or ToolDetails(),
    )


def _rich_claude_details(
    *,
    action: str | None = "Tool: pytest -v",
    ctx_pct: float = 38.0,
    sess_cost: float = 1.42,
) -> ToolDetails:
    return ToolDetails(
        cli_version="2.1.76",
        context_used_percent=ctx_pct,
        context_tokens_text="76K/200K",
        cwd_name="statusbar",
        git_branch="001-thermalright-ai-panel",
        git_modified=3,
        current_action=action,
        last_activity_at=utc_now(),
        plugins_count=12,
        skills_count=28,
        agents_count=6,
        mcps_count=3,
        hooks_count=4,
        tokens_session=76_400,
        tokens_today=1_420_000,
        tokens_month=42_800_000,
        cost_session_usd=sess_cost,
        cost_today_usd=6.85,
        cost_month_usd=184.40,
    )


class StateSimulator:
    """Applies SimulationState presets or custom overrides over live tool snapshots."""

    def apply(
        self,
        live_tools: dict[ToolId, ToolStatus],
        sim: SimulationState,
    ) -> dict[ToolId, ToolStatus]:
        if not sim.enabled:
            return live_tools

        result = dict(live_tools)
        preset = sim.preset

        if preset == SimulationPreset.all_thinking:
            result = {
                ToolId.claude_code: _sim_status(
                    ToolId.claude_code,
                    activity=ActivityState.thinking,
                    model="Claude Opus 4",
                    pct=44.0,
                    sec_pct=19.0,
                    detail="$1.42",
                    details=_rich_claude_details(),
                ),
                ToolId.cursor: _sim_status(
                    ToolId.cursor,
                    activity=ActivityState.thinking,
                    model="Composer",
                    pct=62.0,
                    detail="310/500",
                    hours_left=144.0,
                    details=ToolDetails(
                        cwd_name="statusbar",
                        git_branch="main",
                        git_modified=2,
                        current_action="Editing widgets.py",
                        skills_count=14,
                        mcps_count=2,
                        hooks_count=2,
                    ),
                ),
                ToolId.antigravity: _sim_status(
                    ToolId.antigravity,
                    activity=ActivityState.thinking,
                    model="Gemini 4 Neon",
                    pct=28.0,
                    sec_pct=28.0,
                    sec_label="CRD",
                    sec_detail="720 left",
                    detail="720 left",
                    details=ToolDetails(
                        cwd_name="statusbar",
                        current_action="Running plan",
                        plugins_count=4,
                        skills_count=24,
                        mcps_count=1,
                    ),
                ),
            }
        elif preset == SimulationPreset.claude_thinking:
            result = {
                ToolId.claude_code: _sim_status(
                    ToolId.claude_code,
                    activity=ActivityState.thinking,
                    model="Opus 4.6 (200K)",
                    pct=42.0,
                    sec_pct=18.0,
                    detail="$1.42",
                    details=_rich_claude_details(action="Tool: pytest -v", ctx_pct=38.0),
                ),
                ToolId.cursor: _sim_status(
                    ToolId.cursor,
                    activity=ActivityState.idle,
                    model="Pro",
                    pct=38.0,
                    detail="190/500",
                    hours_left=200.0,
                ),
                ToolId.antigravity: _sim_status(
                    ToolId.antigravity,
                    activity=ActivityState.idle,
                    model="Gemini 4",
                    pct=16.0,
                    sec_pct=16.0,
                    sec_label="CRD",
                    sec_detail="840 left",
                    detail="840 left",
                ),
            }
        elif preset == SimulationPreset.high_quota:
            result = {
                ToolId.claude_code: _sim_status(
                    ToolId.claude_code,
                    activity=ActivityState.thinking,
                    model="Opus 4.6",
                    pct=93.0,
                    sec_pct=82.0,
                    detail="$4.10",
                    hours_left=0.45,
                    details=_rich_claude_details(
                        action="Refactoring engine",
                        ctx_pct=84.0,
                        sess_cost=4.10,
                    ),
                ),
                ToolId.cursor: _sim_status(
                    ToolId.cursor,
                    activity=ActivityState.idle,
                    model="Pro",
                    pct=86.0,
                    detail="430/500",
                    hours_left=18.0,
                ),
                ToolId.antigravity: _sim_status(
                    ToolId.antigravity,
                    activity=ActivityState.idle,
                    model="Gemini 4 Neon",
                    pct=78.0,
                    sec_pct=78.0,
                    sec_label="CRD",
                    sec_detail="220 left",
                    detail="220 left",
                ),
            }
        elif preset == SimulationPreset.mixed_offline:
            result = {
                ToolId.claude_code: _sim_status(
                    ToolId.claude_code,
                    activity=ActivityState.thinking,
                    model="Claude Sonnet",
                    pct=31.0,
                    sec_pct=12.0,
                    detail="$0.54",
                    details=_rich_claude_details(
                        action="Analyzing spec",
                        ctx_pct=24.0,
                        sess_cost=0.54,
                    ),
                ),
                ToolId.cursor: _sim_status(
                    ToolId.cursor,
                    conn=ConnectionState.stale,
                    pct=64.0,
                    detail="320/500",
                ),
                ToolId.antigravity: _sim_status(
                    ToolId.antigravity,
                    conn=ConnectionState.offline,
                    pct=None,
                    err="Antigravity LS offline",
                ),
            }

        for tid, override in sim.overrides.items():
            result[tid] = override

        return result
