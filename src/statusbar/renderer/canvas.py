"""480x480 canvas router composing layouts, icons, and themes."""

from __future__ import annotations

from typing import Protocol

from PIL import Image

from statusbar.models import DashboardProfile, LayoutMode, SystemTelemetry, ToolId, ToolStatus
from statusbar.renderer.icons import IconCache
from statusbar.renderer.layouts.focus import FocusLayout
from statusbar.renderer.layouts.hybrid import HybridLayout
from statusbar.renderer.layouts.overview import OverviewLayout
from statusbar.renderer.layouts.terminal import TerminalLayout


class LayoutStrategy(Protocol):
    """Internal strategy implemented by each 480x480 layout."""

    def render(
        self,
        tools: dict[ToolId, ToolStatus],
        telemetry: SystemTelemetry,
        profile: DashboardProfile,
        anim_tick: int,
        icons: IconCache,
    ) -> Image.Image:
        ...


class CanvasRenderer:
    """Dispatches DashboardProfile.layout to the matching 480x480 renderer."""

    def __init__(self, icons: IconCache | None = None) -> None:
        self._icons = icons or IconCache()
        self._layouts: dict[LayoutMode, LayoutStrategy] = {
            LayoutMode.terminal: TerminalLayout(),
            LayoutMode.overview: OverviewLayout(),
            LayoutMode.focus: FocusLayout(),
            LayoutMode.hybrid: HybridLayout(),
        }

    def register_layout(self, mode: LayoutMode, layout: LayoutStrategy) -> None:
        """Register or replace a layout renderer for LayoutMode."""
        self._layouts[mode] = layout

    def render(
        self,
        tools: dict[ToolId, ToolStatus],
        telemetry: SystemTelemetry,
        profile: DashboardProfile,
        anim_tick: int = 0,
    ) -> Image.Image:
        """Render an exact 480x480 RGB image."""
        strategy = self._layouts.get(profile.layout) or self._layouts[LayoutMode.terminal]
        image = strategy.render(tools, telemetry, profile, anim_tick, self._icons)
        if image.size != (480, 480) or image.mode != "RGB":
            image = image.convert("RGB").resize((480, 480), Image.Resampling.LANCZOS)
        return image
