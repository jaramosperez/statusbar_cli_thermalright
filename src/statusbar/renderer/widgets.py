"""Reusable 480x480 Pillow drawing primitives and animated thinking widgets."""

from __future__ import annotations

from PIL import Image, ImageDraw

from statusbar.models import ConnectionState, ToolId
from statusbar.renderer.themes import RGB, ThemePalette, load_font, quota_bar_color


def to_single_line(text: str) -> str:
    """Collapse newlines and extra whitespace so Pillow textlength never raises."""
    return " ".join(str(text).split())


def draw_text_clipped(
    draw: ImageDraw.ImageDraw,
    pos: tuple[int, int],
    text: str,
    *,
    font: object,
    fill: RGB,
    max_width: int,
) -> None:
    """Draw single-line text clipped cleanly with an ellipsis if it exceeds max_width."""
    candidate = to_single_line(text)
    while candidate and draw.textlength(candidate, font=font) > max_width:
        if len(candidate) <= 2:
            candidate = candidate[:1]
            break
        candidate = candidate[:-2] + "…"
    draw.text(pos, candidate, font=font, fill=fill)


def draw_card(
    draw: ImageDraw.ImageDraw,
    box: tuple[int, int, int, int],
    palette: ThemePalette,
    *,
    radius: int = 16,
    fill: RGB | None = None,
    border: RGB | None = None,
    border_width: int = 2,
) -> None:
    """Draw a crisp rounded card with subtle border."""
    draw.rounded_rectangle(
        box,
        radius=radius,
        fill=fill or palette.card_bg,
        outline=border or palette.card_border,
        width=border_width,
    )


def draw_badge(
    draw: ImageDraw.ImageDraw,
    pos: tuple[int, int],
    label: str,
    *,
    bg: RGB,
    fg: RGB,
    font_size: int = 12,
    pad_x: int = 9,
    pad_y: int = 4,
) -> int:
    """Draw a rounded status pill badge and return its rendered width."""
    clean_label = to_single_line(label)
    font = load_font(font_size, bold=True)
    bbox = draw.textbbox((0, 0), clean_label, font=font)
    tw, th = bbox[2] - bbox[0], bbox[3] - bbox[1]
    x, y = pos
    w = tw + pad_x * 2
    h = th + pad_y * 2 + 2
    draw.rounded_rectangle([x, y, x + w, y + h], radius=h // 2, fill=bg)
    draw.text((x + pad_x - bbox[0], y + pad_y - bbox[1]), clean_label, font=font, fill=fg)
    return w


def draw_progress_bar(
    draw: ImageDraw.ImageDraw,
    box: tuple[int, int, int, int],
    percent: float | None,
    *,
    tool_id: ToolId,
    palette: ThemePalette,
) -> None:
    """Draw a rounded quota progress bar."""
    x0, y0, x1, y1 = box
    height = y1 - y0
    radius = max(3, height // 2)
    draw.rounded_rectangle([x0, y0, x1, y1], radius=radius, fill=palette.track_bg)

    if percent is None:
        return
    clamped = max(0.0, min(100.0, percent))
    if clamped <= 0.0:
        return
    fill_w = max(height, int((x1 - x0) * (clamped / 100.0)))
    fill_color = quota_bar_color(clamped, tool_id, palette)
    draw.rounded_rectangle([x0, y0, min(x1, x0 + fill_w), y1], radius=radius, fill=fill_color)


def draw_thinking_dots(
    draw: ImageDraw.ImageDraw,
    pos: tuple[int, int],
    *,
    anim_tick: int,
    accent: RGB,
    muted: RGB,
    num_dots: int = 5,
    dot_radius: int = 4,
    spacing: int = 14,
) -> int:
    """Render sequential pulsing dots (loading bar) driven by anim_tick."""
    x0, cy = pos
    active_idx = anim_tick % num_dots
    for idx in range(num_dots):
        dist = min((idx - active_idx) % num_dots, (active_idx - idx) % num_dots)
        if idx == active_idx:
            r = dot_radius + 2
            color = accent
        elif dist == 1:
            r = dot_radius + 1
            color = tuple(int(a * 0.65 + m * 0.35) for a, m in zip(accent, muted, strict=True))
        else:
            r = dot_radius - 1
            color = muted
        cx = x0 + idx * spacing + dot_radius + 2
        draw.ellipse([cx - r, cy - r, cx + r, cy + r], fill=color)
    return num_dots * spacing


def paste_icon(
    canvas: Image.Image,
    icon: Image.Image,
    pos: tuple[int, int],
) -> None:
    """Alpha-composite an RGBA icon onto an RGB canvas."""
    canvas.paste(icon, pos, icon)


def connection_badge_colors(
    conn: ConnectionState,
    palette: ThemePalette,
) -> tuple[str, RGB, RGB]:
    """Return short label, background, and text color for connection state."""
    is_white = palette.name.value == "white"
    if conn == ConnectionState.online:
        bg = (220, 252, 231) if is_white else (16, 65, 48)
        return "LIVE", bg, palette.status_online
    if conn == ConnectionState.stale:
        bg = (254, 243, 199) if is_white else (78, 52, 16)
        return "STALE", bg, palette.status_stale
    if conn == ConnectionState.offline:
        return "OFFLINE", palette.track_bg, palette.text_muted
    return "SETUP", palette.track_bg, palette.text_muted


def draw_header(
    draw: ImageDraw.ImageDraw,
    palette: ThemePalette,
    *,
    title: str,
    right_badge: str,
    height: int = 44,
) -> None:
    """Draw the top 480px header bar."""
    draw.rectangle([0, 0, 480, height], fill=palette.header_bg)
    draw.line([0, height, 480, height], fill=palette.card_border, width=1)
    title_font = load_font(16, bold=True)
    badge_font = load_font(12, bold=True)
    clean_title = to_single_line(title)
    clean_badge = to_single_line(right_badge)
    draw.text((18, 12), clean_title, font=title_font, fill=palette.text_primary)
    rw = draw.textlength(clean_badge, font=badge_font)
    draw.text((480 - 18 - int(rw), 15), clean_badge, font=badge_font, fill=palette.text_muted)
