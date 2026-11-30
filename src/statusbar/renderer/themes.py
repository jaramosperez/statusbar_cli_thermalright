"""Color palettes and Windows-friendly font helpers for 480x480 rendering."""

from __future__ import annotations

from dataclasses import dataclass
from functools import lru_cache
from pathlib import Path

from PIL import ImageFont

from statusbar.models import ThemeMode, ToolId

RGB = tuple[int, int, int]


@dataclass(frozen=True)
class ThemePalette:
    """Theme colors for the 480x480 LCD canvas."""

    name: ThemeMode
    canvas_bg: RGB
    header_bg: RGB
    card_bg: RGB
    card_bg_alt: RGB
    card_border: RGB
    text_primary: RGB
    text_secondary: RGB
    text_muted: RGB
    track_bg: RGB
    status_online: RGB
    status_stale: RGB
    status_offline: RGB
    warn_amber: RGB
    crit_red: RGB
    accent_map: dict[ToolId, RGB]


WHITE_THEME = ThemePalette(
    name=ThemeMode.white,
    canvas_bg=(242, 245, 250),
    header_bg=(255, 255, 255),
    card_bg=(255, 255, 255),
    card_bg_alt=(247, 249, 253),
    card_border=(214, 222, 235),
    text_primary=(15, 23, 42),
    text_secondary=(51, 65, 85),
    text_muted=(100, 116, 139),
    track_bg=(226, 232, 240),
    status_online=(16, 185, 129),
    status_stale=(245, 158, 11),
    status_offline=(148, 163, 184),
    warn_amber=(234, 138, 10),
    crit_red=(220, 38, 38),
    accent_map={
        ToolId.claude_code: (217, 119, 87),
        ToolId.cursor: (37, 99, 235),
        ToolId.antigravity: (109, 40, 217),
    },
)

DARK_THEME = ThemePalette(
    name=ThemeMode.dark,
    canvas_bg=(11, 16, 32),
    header_bg=(18, 26, 48),
    card_bg=(21, 29, 52),
    card_bg_alt=(26, 36, 63),
    card_border=(43, 56, 92),
    text_primary=(248, 250, 252),
    text_secondary=(203, 213, 225),
    text_muted=(148, 163, 184),
    track_bg=(39, 50, 82),
    status_online=(52, 211, 153),
    status_stale=(251, 191, 36),
    status_offline=(100, 116, 139),
    warn_amber=(245, 158, 11),
    crit_red=(248, 113, 113),
    accent_map={
        ToolId.claude_code: (234, 138, 105),
        ToolId.cursor: (96, 165, 250),
        ToolId.antigravity: (167, 139, 250),
    },
)


def get_theme(mode: ThemeMode) -> ThemePalette:
    """Return the ThemePalette corresponding to ThemeMode."""
    return WHITE_THEME if mode == ThemeMode.white else DARK_THEME


def quota_bar_color(percent: float | None, tool_id: ToolId, palette: ThemePalette) -> RGB:
    """Pick progress fill color based on usage threshold or tool brand accent."""
    if percent is None:
        return palette.status_offline
    if percent >= 90.0:
        return palette.crit_red
    if percent >= 75.0:
        return palette.warn_amber
    return palette.accent_map.get(tool_id, palette.status_online)


_FONT_CANDIDATES: dict[tuple[bool, bool], tuple[str, ...]] = {
    (True, False): ("C:/Windows/Fonts/segoeuib.ttf", "C:/Windows/Fonts/arialbd.ttf"),
    (False, False): ("C:/Windows/Fonts/segoeui.ttf", "C:/Windows/Fonts/arial.ttf"),
    (True, True): (
        "C:/Windows/Fonts/consolab.ttf",
        "C:/Windows/Fonts/CascadiaMono.ttf",
        "C:/Windows/Fonts/courbd.ttf",
    ),
    (False, True): (
        "C:/Windows/Fonts/CascadiaMono.ttf",
        "C:/Windows/Fonts/consola.ttf",
        "C:/Windows/Fonts/cour.ttf",
    ),
}


@lru_cache(maxsize=64)
def load_font(
    size: int,
    *,
    bold: bool = False,
    mono: bool = False,
) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    """Load a crisp TrueType font on Windows with safe fallback."""
    for candidate in _FONT_CANDIDATES[(bold, mono)]:
        if Path(candidate).is_file():
            try:
                return ImageFont.truetype(candidate, size=size)
            except OSError:
                continue
    return ImageFont.load_default(size=size)
