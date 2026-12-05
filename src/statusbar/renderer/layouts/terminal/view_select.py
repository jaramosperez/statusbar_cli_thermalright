"""Decide between the Single-Agent Deep HUD and the multi-tool CLI overview."""

from __future__ import annotations

from datetime import datetime

from statusbar.models import (
    ActivityState,
    ConnectionState,
    DashboardProfile,
    TerminalViewMode,
    ToolId,
    ToolStatus,
)


def select_single_focus_tool(
    enabled: list[ToolId],
    tools: dict[ToolId, ToolStatus],
    profile: DashboardProfile,
    now: datetime,
) -> ToolId | None:
    """Return the tool to show in the Deep HUD, or ``None`` for the 3-tool overview."""
    if not enabled or profile.terminal_view == TerminalViewMode.multi:
        return None

    thinking = [
        tid
        for tid in enabled
        if (tools.get(tid) or ToolStatus.default_for(tid)).activity == ActivityState.thinking
    ]
    online = [
        tid
        for tid in enabled
        if (tools.get(tid) or ToolStatus.default_for(tid)).connection == ConnectionState.online
    ]

    if profile.terminal_view == TerminalViewMode.detail:
        if thinking:
            return thinking[0]
        if online:
            return online[0]
        return enabled[0]

    # Auto-adaptive mode
    if len(thinking) == 1:
        return thinking[0]
    if len(thinking) > 1:
        return None

    cooldown = profile.single_focus_cooldown_sec
    if cooldown > 0:
        recent: list[tuple[datetime, ToolId]] = []
        for tid in enabled:
            st = tools.get(tid)
            if st and st.details.last_activity_at is not None:
                age = (now - st.details.last_activity_at).total_seconds()
                if 0.0 <= age <= cooldown:
                    recent.append((st.details.last_activity_at, tid))
        if len(recent) == 1:
            return recent[0][1]

    if len(online) == 1:
        return online[0]

    return None
