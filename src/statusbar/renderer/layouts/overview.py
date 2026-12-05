"""3-Tool Overview layout (480x480) for Claude Code, Cursor, and Antigravity."""

from __future__ import annotations

from datetime import UTC, datetime

from PIL import Image, ImageDraw

from statusbar.collectors.base import format_countdown
from statusbar.models import (
    ActivityState,
    ConnectionState,
    DashboardProfile,
    SystemTelemetry,
    ToolId,
    ToolStatus,
)
from statusbar.renderer.icons import IconCache
from statusbar.renderer.themes import get_theme, load_font
from statusbar.renderer.widgets import (
    connection_badge_colors,
    draw_badge,
    draw_card,
    draw_header,
    draw_progress_bar,
    draw_text_clipped,
    draw_thinking_dots,
    paste_icon,
    to_single_line,
)


class OverviewLayout:
    """Renders stacked cards for up to 3 enabled AI tools on a 480x480 canvas."""

    def render(
        self,
        tools: dict[ToolId, ToolStatus],
        telemetry: SystemTelemetry,
        profile: DashboardProfile,
        anim_tick: int,
        icons: IconCache,
    ) -> Image.Image:
        del telemetry  # Overview focuses purely on AI tool cards
        palette = get_theme(profile.theme)
        img = Image.new("RGB", (480, 480), palette.canvas_bg)
        draw = ImageDraw.Draw(img)

        mode_label = "USB DIRECT" if profile.output_mode.value == "direct_hardware" else "TRCC VIEW"
        draw_header(draw, palette, title="AI USAGE MONITOR", right_badge=mode_label)

        enabled = profile.enabled_tools[:3]
        top_y = 58
        bottom_margin = 16
        gap = 12
        avail_h = 480 - top_y - bottom_margin - gap * max(0, len(enabled) - 1)
        card_h = avail_h // max(1, len(enabled))

        name_font = load_font(18, bold=True)
        pct_font = load_font(22, bold=True, mono=True)
        meta_font = load_font(13, bold=False)
        now = datetime.now(UTC)

        for idx, tool_id in enumerate(enabled):
            status = tools.get(tool_id) or ToolStatus.default_for(tool_id)
            y0 = top_y + idx * (card_h + gap)
            y1 = y0 + card_h
            accent = palette.accent_map.get(tool_id, palette.status_online)
            is_thinking = status.activity == ActivityState.thinking

            draw_card(
                draw,
                (16, y0, 464, y1),
                palette,
                border=accent if is_thinking else palette.card_border,
                border_width=2,
            )

            icon = icons.get(status.icon_key, 44)
            paste_icon(img, icon, (30, y0 + 16))

            title_x = 86
            draw_text_clipped(
                draw,
                (title_x, y0 + 15),
                status.display_name,
                font=name_font,
                fill=palette.text_primary,
                max_width=175,
            )

            sub_parts: list[str] = []
            if status.active_model:
                sub_parts.append(status.active_model)
            elif status.secondary_quota and status.secondary_quota.detail_text:
                sub_parts.append(status.secondary_quota.detail_text)
            elif status.error_message and status.connection in {
                ConnectionState.offline,
                ConnectionState.unconfigured,
            }:
                sub_parts.append(status.error_message)
            sub_text = " · ".join(sub_parts) if sub_parts else status.source_mode.upper()
            draw_text_clipped(
                draw,
                (title_x, y0 + 40),
                sub_text,
                font=meta_font,
                fill=palette.text_muted,
                max_width=210,
            )

            primary = status.primary_quota
            pct_val = primary.used_percent if primary else None
            pct_text = f"{pct_val:.0f}%" if pct_val is not None else "--"
            pct_w = int(draw.textlength(pct_text, font=pct_font))
            draw.text((448 - pct_w, y0 + 14), pct_text, font=pct_font, fill=palette.text_primary)

            # Right-aligned activity dots when thinking, otherwise connection pill
            if is_thinking:
                draw_thinking_dots(
                    draw,
                    (366, y0 + 50),
                    anim_tick=anim_tick,
                    accent=accent,
                    muted=palette.track_bg,
                    num_dots=5,
                    dot_radius=3,
                    spacing=15,
                )
            else:
                badge_txt, badge_bg, badge_fg = connection_badge_colors(status.connection, palette)
                draw_badge(draw, (388, y0 + 42), badge_txt, bg=badge_bg, fg=badge_fg, font_size=11)

            # Progress bar
            bar_y0 = y0 + max(72, card_h - 48)
            bar_y1 = bar_y0 + 12
            draw_progress_bar(
                draw,
                (30, bar_y0, 448, bar_y1),
                pct_val,
                tool_id=tool_id,
                palette=palette,
            )

            # Footer row: quota label + reset countdown + secondary quota summary
            footer_y = bar_y1 + 8
            left_lbl = primary.label if primary else "Quota"
            if primary and primary.detail_text:
                left_lbl = f"{left_lbl} · {primary.detail_text}"
            draw_text_clipped(
                draw,
                (30, footer_y),
                left_lbl,
                font=meta_font,
                fill=palette.text_secondary,
                max_width=220,
            )

            right_parts: list[str] = []
            if status.secondary_quota and status.secondary_quota.used_percent is not None:
                right_parts.append(
                    f"{status.secondary_quota.label} {status.secondary_quota.used_percent:.0f}%"
                )
            if profile.show_reset_timers and primary and primary.resets_at:
                right_parts.append(f"Reset {format_countdown(primary.resets_at, now=now)}")
            idle_fallback = "Thinking…" if is_thinking else "Ready"
            right_str = to_single_line(" | ".join(right_parts) if right_parts else idle_fallback)
            rw = int(draw.textlength(right_str, font=meta_font))
            draw.text((448 - rw, footer_y), right_str, font=meta_font, fill=palette.text_muted)

        return img
