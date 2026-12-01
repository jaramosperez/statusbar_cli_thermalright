"""Pixel-by-pixel Terminal CLI layout (480x480) with Auto-Adaptive Single-Agent Deep HUD.

Modules:
    palette      colors and tool badge names per theme
    pixels       sprites, spinner, diamond and stippled `[███░░]` bars
    formatting   quota row labels, money, percent and telemetry strings
    view_select  chooses Deep HUD (one tool) vs multi-tool overview
    single_hud   Deep HUD renderer, one function per vertical section
    multi_cli    `/status` overview renderer, one block per tool
"""

from __future__ import annotations

from datetime import UTC, datetime

from PIL import Image

from statusbar.models import DashboardProfile, SystemTelemetry, ToolId, ToolStatus
from statusbar.renderer.icons import IconCache
from statusbar.renderer.layouts.terminal.multi_cli import render_multi_cli
from statusbar.renderer.layouts.terminal.palette import palette_for
from statusbar.renderer.layouts.terminal.single_hud import render_single_hud
from statusbar.renderer.layouts.terminal.view_select import select_single_focus_tool

__all__ = ["TerminalLayout", "select_single_focus_tool"]


class TerminalLayout:
    """Pixel-crisp CLI statusline dashboard with Auto-Adaptive Single-Agent Deep HUD."""

    def render(
        self,
        tools: dict[ToolId, ToolStatus],
        telemetry: SystemTelemetry,
        profile: DashboardProfile,
        anim_tick: int,
        icons: IconCache,
    ) -> Image.Image:
        del icons
        pal = palette_for(profile.theme)
        now = datetime.now(UTC)
        enabled = profile.enabled_tools[:3]

        focus_tid = select_single_focus_tool(enabled, tools, profile, now)
        if focus_tid is not None:
            return render_single_hud(
                focus_tid, enabled, tools, telemetry, profile, anim_tick, pal, now
            )
        return render_multi_cli(enabled, tools, telemetry, profile, anim_tick, pal, now)
