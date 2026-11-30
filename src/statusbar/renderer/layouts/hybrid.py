"""Hybrid layout (480x480): AI tool cards + CPU/GPU/RAM PC telemetry bar."""

from __future__ import annotations

from datetime import UTC, datetime

from PIL import Image, ImageDraw

from statusbar.collectors.base import format_countdown
from statusbar.models import (
    ActivityState,
    DashboardProfile,
    SystemTelemetry,
    ToolId,
    ToolStatus,
)
from statusbar.renderer.icons import IconCache
from statusbar.renderer.themes import get_theme, load_font
from statusbar.renderer.widgets import (
    draw_card,
    draw_header,
    draw_progress_bar,
    draw_text_clipped,
    draw_thinking_dots,
    paste_icon,
)


class HybridLayout:
    """Combines compact AI status cards with a bottom PC telemetry strip."""

    def render(
        self,
        tools: dict[ToolId, ToolStatus],
        telemetry: SystemTelemetry,
        profile: DashboardProfile,
        anim_tick: int,
        icons: IconCache,
    ) -> Image.Image:
        palette = get_theme(profile.theme)
        img = Image.new("RGB", (480, 480), palette.canvas_bg)
        draw = ImageDraw.Draw(img)

        mode_label = "USB DIRECT" if profile.output_mode.value == "direct_hardware" else "TRCC VIEW"
        draw_header(draw, palette, title="HYBRID AI + PC", right_badge=mode_label)

        enabled = profile.enabled_tools[:3]
        show_telem = profile.show_pc_telemetry
        bottom_strip_h = 84 if show_telem else 0
        top_y = 56
        gap = 10
        bottom_pad = bottom_strip_h + 24 if show_telem else 16
        avail_h = 480 - top_y - bottom_pad - gap * max(0, len(enabled) - 1)
        card_h = avail_h // max(1, len(enabled))

        name_font = load_font(17, bold=True)
        pct_font = load_font(20, bold=True, mono=True)
        meta_font = load_font(12, bold=False)
        now = datetime.now(UTC)

        for idx, tid in enumerate(enabled):
            status = tools.get(tid) or ToolStatus.default_for(tid)
            y0 = top_y + idx * (card_h + gap)
            y1 = y0 + card_h
            accent = palette.accent_map.get(tid, palette.status_online)
            is_thinking = status.activity == ActivityState.thinking

            draw_card(
                draw,
                (16, y0, 464, y1),
                palette,
                radius=14,
                border=accent if is_thinking else palette.card_border,
            )
            paste_icon(img, icons.get(status.icon_key, 38), (28, y0 + 14))

            draw_text_clipped(
                draw,
                (76, y0 + 13),
                status.display_name,
                font=name_font,
                fill=palette.text_primary,
                max_width=170,
            )
            sub_txt = status.active_model or status.connection.value.upper()
            draw_text_clipped(
                draw,
                (76, y0 + 35),
                sub_txt,
                font=meta_font,
                fill=palette.text_muted,
                max_width=180,
            )

            primary = status.primary_quota
            pct_val = primary.used_percent if primary else None
            pct_text = f"{pct_val:.0f}%" if pct_val is not None else "--"
            pw = int(draw.textlength(pct_text, font=pct_font))
            draw.text((448 - pw, y0 + 12), pct_text, font=pct_font, fill=palette.text_primary)

            if is_thinking:
                draw_thinking_dots(
                    draw,
                    (366, y0 + 44),
                    anim_tick=anim_tick,
                    accent=accent,
                    muted=palette.track_bg,
                    num_dots=5,
                    dot_radius=3,
                    spacing=15,
                )
            elif profile.show_reset_timers and primary and primary.resets_at:
                rst = format_countdown(primary.resets_at, now=now)
                rw = int(draw.textlength(rst, font=meta_font))
                draw.text((448 - rw, y0 + 38), rst, font=meta_font, fill=palette.text_muted)

            bar_y0 = y1 - 24
            draw_progress_bar(
                draw,
                (28, bar_y0, 448, bar_y0 + 10),
                pct_val,
                tool_id=tid,
                palette=palette,
            )

        if show_telem:
            sy0, sy1 = 382, 464
            draw_card(draw, (16, sy0, 464, sy1), palette, radius=14, fill=palette.card_bg_alt)
            lbl_font = load_font(12, bold=True)
            val_font = load_font(18, bold=True, mono=True)
            sub_font = load_font(12, bold=False, mono=True)

            cpu_val = (
                f"{telemetry.cpu_percent:.0f}%" if telemetry.cpu_percent is not None else "--"
            )
            cpu_tmp = (
                f"{telemetry.cpu_temp_c:.0f}°C" if telemetry.cpu_temp_c is not None else "--°C"
            )
            gpu_val = (
                f"{telemetry.gpu_percent:.0f}%" if telemetry.gpu_percent is not None else "--"
            )
            gpu_tmp = (
                f"{telemetry.gpu_temp_c:.0f}°C" if telemetry.gpu_temp_c is not None else "--°C"
            )
            ram_val = (
                f"{telemetry.ram_percent:.0f}%" if telemetry.ram_percent is not None else "--"
            )

            cols = [
                ("CPU", cpu_val, cpu_tmp),
                ("GPU", gpu_val, gpu_tmp),
                ("RAM", ram_val, "MEM"),
            ]
            col_w = 448 // 3
            for i, (title, main_v, sub_v) in enumerate(cols):
                cx0 = 16 + i * col_w
                if i > 0:
                    draw.line([cx0, sy0 + 14, cx0, sy1 - 14], fill=palette.card_border, width=1)
                draw.text((cx0 + 18, sy0 + 12), title, font=lbl_font, fill=palette.text_muted)
                draw.text((cx0 + 18, sy0 + 30), main_v, font=val_font, fill=palette.text_primary)
                sw = int(draw.textlength(sub_v, font=sub_font))
                draw.text(
                    (cx0 + col_w - 16 - sw, sy0 + 36),
                    sub_v,
                    font=sub_font,
                    fill=palette.text_secondary,
                )

        return img
