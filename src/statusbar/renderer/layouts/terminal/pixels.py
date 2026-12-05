"""Pixel-art primitives for the Terminal layout: sprites, spinner, diamond and stippled bars."""

from __future__ import annotations

from PIL import ImageDraw

from statusbar.models import ToolId
from statusbar.renderer.layouts.terminal.palette import TerminalPalette
from statusbar.renderer.themes import RGB

# 8x8 pixel-art sprites rendered at 2x2 per pixel (16x16 px crisp blocks)
SPRITES: dict[ToolId, tuple[str, ...]] = {
    ToolId.claude_code: (
        "...##...",
        "#..##..#",
        ".#.###..",
        "..####..",
        "########",
        "..####..",
        ".#.##.#.",
        "#......#",
    ),
    ToolId.cursor: (
        ".##.....",
        ".####...",
        ".######.",
        ".#######",
        ".#####..",
        ".###.#..",
        ".#....#.",
        ".......#",
    ),
    ToolId.antigravity: (
        "...##...",
        "..####..",
        ".##..##.",
        ".#....#.",
        "##.##.##",
        "##.##.##",
        "#......#",
        "#......#",
    ),
}

# 5x5 pixel asterisk frames rendered at 2x2 per pixel (10x10 px)
SPINNER_FRAMES: tuple[tuple[str, ...], ...] = (
    ("..#..", ".###.", "#####", ".###.", "..#.."),
    ("#...#", ".#.#.", "..#..", ".#.#.", "#...#"),
    ("..#..", "..#..", "#####", "..#..", "..#.."),
    ("#...#", ".###.", "..#..", ".###.", "#...#"),
)


def _draw_pattern(
    draw: ImageDraw.ImageDraw,
    x: int,
    y: int,
    rows: tuple[str, ...],
    color: RGB,
    scale: int,
) -> None:
    for ry, row in enumerate(rows):
        for rx, ch in enumerate(row):
            if ch == "#":
                px = x + rx * scale
                py = y + ry * scale
                draw.rectangle([px, py, px + scale - 1, py + scale - 1], fill=color)


def draw_pixel_sprite(
    draw: ImageDraw.ImageDraw,
    x: int,
    y: int,
    tool_id: ToolId,
    color: RGB,
    scale: int = 2,
) -> None:
    _draw_pattern(draw, x, y, SPRITES[tool_id], color, scale)


def draw_pixel_spinner(
    draw: ImageDraw.ImageDraw,
    x: int,
    y: int,
    anim_tick: int,
    color: RGB,
    scale: int = 2,
) -> None:
    _draw_pattern(draw, x, y, SPINNER_FRAMES[anim_tick % len(SPINNER_FRAMES)], color, scale)


def draw_pixel_diamond(draw: ImageDraw.ImageDraw, cx: int, cy: int, color: RGB) -> None:
    draw.polygon([(cx, cy - 4), (cx + 4, cy), (cx, cy + 4), (cx - 4, cy)], fill=color)


def bar_colors(percent: float | None, pal: TerminalPalette) -> tuple[RGB, RGB]:
    """Return (fill, dim) colors: green < 75% <= amber < 90% <= red; muted when unknown."""
    if percent is None:
        return pal.bar_muted_dim, pal.bar_muted_dim
    if percent >= 90.0:
        return pal.bar_red, pal.bar_red_dim
    if percent >= 75.0:
        return pal.bar_amber, pal.bar_amber_dim
    return pal.bar_green, pal.bar_green_dim


def _mix(a: RGB, b: RGB, num: int, den: int) -> RGB:
    """Integer blend a -> b by num/den (identical rounding in the Rust port)."""
    return (
        (a[0] * (den - num) + b[0] * num) // den,
        (a[1] * (den - num) + b[1] * num) // den,
        (a[2] * (den - num) + b[2] * num) // den,
    )


def gradient_color(i: int, width: int, pal: TerminalPalette) -> RGB:
    """Fill color of column `i` of a `width`-px quota bar: green up to 50%, green->amber
    to 75%, amber->red to 90%, red beyond."""
    pos = i * 100
    if pos < 50 * width:
        return pal.bar_green
    if pos < 75 * width:
        return _mix(pal.bar_green, pal.bar_amber, pos - 50 * width, 25 * width)
    if pos < 90 * width:
        return _mix(pal.bar_amber, pal.bar_red, pos - 75 * width, 15 * width)
    return pal.bar_red


def draw_pixel_bar(
    draw: ImageDraw.ImageDraw,
    x: int,
    y: int,
    width: int,
    height: int,
    percent: float | None,
    *,
    is_thinking: bool,
    anim_tick: int,
    pal: TerminalPalette,
    force_colors: tuple[RGB, RGB] | None = None,
) -> tuple[RGB, RGB]:
    """Render a pixel-by-pixel stippled terminal bar matching `[███░░░░░░]`."""
    fill_col, dim_col = force_colors or bar_colors(percent, pal)
    clamped = 0.0 if percent is None else max(0.0, min(100.0, percent))
    fill_w = int((width * clamped) / 100.0)
    if clamped > 0.0 and fill_w < 4:
        fill_w = 4

    # The fill is a positional gradient (flat when the colors are forced or unknown).
    gradient = force_colors is None and percent is not None
    sweep_x = x + (anim_tick * 8) % fill_w if is_thinking and fill_w > 12 else None
    for px in range(x, x + fill_w):
        col = gradient_color(px - x, width, pal) if gradient else fill_col
        if sweep_x is not None and sweep_x <= px < sweep_x + 12:
            # A lighter 12 px band sweeps across the filled part while thinking.
            col = ((col[0] + 255) // 2, (col[1] + 255) // 2, (col[2] + 255) // 2)
        draw.line([px, y, px, y + height - 1], fill=col)

    pulse_x = x + ((anim_tick * 16) % max(16, width))
    for px in range(x + fill_w, x + width, 3):
        for py in range(y, y + height, 3):
            is_pulse = is_thinking and abs(px - pulse_x) <= 9
            dot_col = fill_col if is_pulse else dim_col
            x2 = min(px + 1, x + width - 1)
            y2 = min(py + 1, y + height - 1)
            draw.rectangle([px, py, x2, y2], fill=dot_col)

    return fill_col, dim_col
