"""Color palettes and tool naming for the Terminal CLI layout."""

from __future__ import annotations

from dataclasses import dataclass

from statusbar.models import ThemeMode, ToolId
from statusbar.renderer.themes import RGB


@dataclass(frozen=True)
class TerminalPalette:
    bg: RGB
    pill_bg: RGB
    divider: RGB
    text: RGB
    secondary: RGB
    muted: RGB
    dot_online: RGB
    dot_stale: RGB
    dot_offline: RGB
    coral: RGB
    pink_model: RGB
    purple: RGB
    blue_label: RGB
    cyan_label: RGB
    gold_label: RGB
    bar_green: RGB
    bar_green_dim: RGB
    bar_amber: RGB
    bar_amber_dim: RGB
    bar_red: RGB
    bar_red_dim: RGB
    bar_muted_dim: RGB
    badge_bg: dict[ToolId, RGB]
    badge_fg: RGB


DARK_CLI = TerminalPalette(
    bg=(30, 30, 30),
    pill_bg=(48, 48, 48),
    divider=(72, 72, 72),
    text=(232, 232, 232),
    secondary=(176, 176, 176),
    muted=(120, 120, 120),
    dot_online=(126, 217, 87),
    dot_stale=(242, 166, 73),
    dot_offline=(102, 102, 102),
    coral=(222, 124, 105),
    pink_model=(224, 108, 159),
    purple=(145, 139, 244),
    blue_label=(126, 168, 248),
    cyan_label=(86, 194, 224),
    gold_label=(229, 192, 123),
    bar_green=(127, 217, 98),
    bar_green_dim=(68, 118, 56),
    bar_amber=(242, 166, 73),
    bar_amber_dim=(126, 86, 40),
    bar_red=(229, 107, 111),
    bar_red_dim=(120, 56, 58),
    bar_muted_dim=(78, 78, 78),
    badge_bg={
        ToolId.claude_code: (232, 139, 56),
        ToolId.cursor: (91, 155, 248),
        ToolId.antigravity: (168, 130, 250),
    },
    badge_fg=(22, 22, 22),
)

WHITE_CLI = TerminalPalette(
    bg=(243, 243, 238),
    pill_bg=(224, 224, 216),
    divider=(196, 196, 188),
    text=(26, 26, 26),
    secondary=(72, 72, 72),
    muted=(116, 116, 116),
    dot_online=(34, 158, 66),
    dot_stale=(202, 118, 14),
    dot_offline=(156, 156, 156),
    coral=(201, 81, 59),
    pink_model=(190, 52, 108),
    purple=(104, 88, 214),
    blue_label=(37, 99, 215),
    cyan_label=(14, 116, 144),
    gold_label=(161, 98, 7),
    bar_green=(40, 167, 69),
    bar_green_dim=(166, 214, 176),
    bar_amber=(217, 119, 6),
    bar_amber_dim=(232, 198, 150),
    bar_red=(210, 48, 56),
    bar_red_dim=(230, 170, 173),
    bar_muted_dim=(192, 192, 186),
    badge_bg={
        ToolId.claude_code: (224, 122, 46),
        ToolId.cursor: (59, 130, 246),
        ToolId.antigravity: (139, 92, 246),
    },
    badge_fg=(255, 255, 255),
)

BADGE_NAMES: dict[ToolId, str] = {
    ToolId.claude_code: "claude-code",
    ToolId.cursor: "cursor",
    ToolId.antigravity: "antigravity",
}


def palette_for(theme: ThemeMode) -> TerminalPalette:
    return WHITE_CLI if theme == ThemeMode.white else DARK_CLI
