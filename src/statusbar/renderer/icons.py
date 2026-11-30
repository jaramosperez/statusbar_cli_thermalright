"""Cached brand icon loader with vector badge fallback."""

from __future__ import annotations

from pathlib import Path

from PIL import Image, ImageDraw

from statusbar.models import ToolId
from statusbar.renderer.themes import WHITE_THEME, load_font

DEFAULT_ICONS_DIR = Path(__file__).resolve().parent.parent / "assets" / "icons"

_FALLBACK_GLYPHS: dict[str, str] = {
    ToolId.claude_code.value: "C",
    ToolId.cursor.value: "Cu",
    ToolId.antigravity.value: "Ag",
}


class IconCache:
    """Loads, resizes, and caches RGBA brand icons for the 480x480 renderer."""

    def __init__(self, icons_dir: Path | None = None) -> None:
        self._dir = icons_dir or DEFAULT_ICONS_DIR
        self._cache: dict[tuple[str, int], Image.Image] = {}

    def get(self, icon_key: str, size: int) -> Image.Image:
        """Return an RGBA Pillow Image of exact size (size, size)."""
        cache_key = (icon_key, size)
        cached = self._cache.get(cache_key)
        if cached is not None:
            return cached

        asset_path = self._dir / f"{icon_key}.png"
        if asset_path.is_file():
            try:
                with Image.open(asset_path) as raw:
                    icon = raw.convert("RGBA").resize((size, size), Image.Resampling.LANCZOS)
                self._cache[cache_key] = icon
                return icon
            except OSError:
                pass

        icon = self._build_fallback_badge(icon_key, size)
        self._cache[cache_key] = icon
        return icon

    @staticmethod
    def _build_fallback_badge(icon_key: str, size: int) -> Image.Image:
        img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
        draw = ImageDraw.Draw(img)
        try:
            accent = WHITE_THEME.accent_map[ToolId(icon_key)]
        except ValueError:
            accent = (71, 85, 105)
        radius = max(4, size // 5)
        draw.rounded_rectangle([0, 0, size - 1, size - 1], radius=radius, fill=(*accent, 255))
        glyph = _FALLBACK_GLYPHS.get(icon_key, "?")
        font = load_font(max(10, size // 2), bold=True)
        bbox = draw.textbbox((0, 0), glyph, font=font)
        tw, th = bbox[2] - bbox[0], bbox[3] - bbox[1]
        draw.text(
            ((size - tw) // 2 - bbox[0], (size - th) // 2 - bbox[1]),
            glyph,
            fill=(255, 255, 255, 255),
            font=font,
        )
        return img
