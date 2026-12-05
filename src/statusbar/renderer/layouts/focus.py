"""Active Focus layout (480x480): highlights thinking/primary agent + compact footer."""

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


class FocusLayout:
    """Enlarges the currently thinking (or primary) tool while keeping peers visible."""

    @staticmethod
    def _pick_hero(
        enabled: list[ToolId],
        tools: dict[ToolId, ToolStatus],
    ) -> tuple[ToolId, list[ToolId]]:
        for tid in enabled:
            st = tools.get(tid)
            if st and st.activity == ActivityState.thinking:
                return tid, [x for x in enabled if x != tid]
        hero = enabled[0]
        return hero, enabled[1:]

    def render(
        self,
        tools: dict[ToolId, ToolStatus],
        telemetry: SystemTelemetry,
        profile: DashboardProfile,
        anim_tick: int,
        icons: IconCache,
    ) -> Image.Image:
        del telemetry
        palette = get_theme(profile.theme)
        img = Image.new("RGB", (480, 480), palette.canvas_bg)
        draw = ImageDraw.Draw(img)

        mode_label = "USB DIRECT" if profile.output_mode.value == "direct_hardware" else "TRCC VIEW"
        draw_header(draw, palette, title="ACTIVE FOCUS", right_badge=mode_label)

        enabled = profile.enabled_tools[:3]
        hero_id, others = self._pick_hero(enabled, tools)
        hero = tools.get(hero_id) or ToolStatus.default_for(hero_id)
        accent = palette.accent_map.get(hero_id, palette.status_online)
        is_thinking = hero.activity == ActivityState.thinking
        now = datetime.now(UTC)

        # Hero Card: y=58..326
        draw_card(
            draw,
            (16, 58, 464, 326),
            palette,
            radius=20,
            border=accent if is_thinking else palette.card_border,
            border_width=3 if is_thinking else 2,
        )

        paste_icon(img, icons.get(hero.icon_key, 68), (34, 78))

        title_font = load_font(24, bold=True)
        sub_font = load_font(15, bold=False)
        hero_pct_font = load_font(44, bold=True, mono=True)
        meta_font = load_font(14, bold=False)

        draw_text_clipped(
            draw,
            (116, 80),
            hero.display_name,
            font=title_font,
            fill=palette.text_primary,
            max_width=240,
        )
        sub_txt = hero.active_model or hero.source_mode.upper()
        draw_text_clipped(
            draw,
            (116, 112),
            sub_txt,
            font=sub_font,
            fill=palette.text_muted,
            max_width=240,
        )

        badge_txt, badge_bg, badge_fg = connection_badge_colors(hero.connection, palette)
        draw_badge(draw, (382, 82), badge_txt, bg=badge_bg, fg=badge_fg, font_size=12)

        primary = hero.primary_quota
        pct_val = primary.used_percent if primary else None
        pct_text = f"{pct_val:.0f}%" if pct_val is not None else "--"
        draw.text((34, 166), pct_text, font=hero_pct_font, fill=palette.text_primary)

        if is_thinking:
            draw_thinking_dots(
                draw,
                (310, 194),
                anim_tick=anim_tick,
                accent=accent,
                muted=palette.track_bg,
                num_dots=6,
                dot_radius=5,
                spacing=20,
            )
        else:
            lbl = primary.label if primary else "Quota"
            draw_text_clipped(
                draw,
                (330, 184),
                lbl,
                font=sub_font,
                fill=palette.text_secondary,
                max_width=118,
            )

        draw_progress_bar(draw, (34, 232, 446, 250), pct_val, tool_id=hero_id, palette=palette)

        # Hero detail row
        left_detail = (
            primary.detail_text
            if primary and primary.detail_text
            else ("Thinking…" if is_thinking else "Ready")
        )
        draw_text_clipped(
            draw,
            (34, 266),
            left_detail,
            font=meta_font,
            fill=palette.text_secondary,
            max_width=210,
        )

        right_parts: list[str] = []
        if hero.secondary_quota and hero.secondary_quota.used_percent is not None:
            right_parts.append(
                f"{hero.secondary_quota.label} {hero.secondary_quota.used_percent:.0f}%"
            )
        if profile.show_reset_timers and primary and primary.resets_at:
            right_parts.append(f"Reset {format_countdown(primary.resets_at, now=now)}")
        right_txt = to_single_line(" | ".join(right_parts) or "--")
        rw = int(draw.textlength(right_txt, font=meta_font))
        draw.text((446 - rw, 266), right_txt, font=meta_font, fill=palette.text_muted)

        # Compact Footer Cards: y=342..464
        if others:
            gap = 12
            cols = len(others)
            card_w = (448 - gap * (cols - 1)) // cols
            name_sm = load_font(15, bold=True)
            pct_sm = load_font(18, bold=True, mono=True)
            meta_sm = load_font(12, bold=False)

            for i, oid in enumerate(others):
                ost = tools.get(oid) or ToolStatus.default_for(oid)
                x0 = 16 + i * (card_w + gap)
                x1 = x0 + card_w
                o_accent = palette.accent_map.get(oid, palette.status_online)
                o_think = ost.activity == ActivityState.thinking

                draw_card(
                    draw,
                    (x0, 342, x1, 464),
                    palette,
                    radius=16,
                    border=o_accent if o_think else palette.card_border,
                )
                paste_icon(img, icons.get(ost.icon_key, 32), (x0 + 12, 356))
                draw_text_clipped(
                    draw,
                    (x0 + 52, 360),
                    ost.display_name,
                    font=name_sm,
                    fill=palette.text_primary,
                    max_width=card_w - 64,
                )

                opct = ost.primary_quota.used_percent if ost.primary_quota else None
                opct_txt = f"{opct:.0f}%" if opct is not None else "--"
                draw.text((x0 + 14, 398), opct_txt, font=pct_sm, fill=palette.text_primary)
                if o_think:
                    draw_thinking_dots(
                        draw,
                        (x1 - 74, 410),
                        anim_tick=anim_tick,
                        accent=o_accent,
                        muted=palette.track_bg,
                        num_dots=4,
                        dot_radius=3,
                        spacing=14,
                    )
                else:
                    lbl = ost.connection.value.upper()
                    lw = int(draw.textlength(lbl, font=meta_sm))
                    draw.text((x1 - 14 - lw, 404), lbl, font=meta_sm, fill=palette.text_muted)

                draw_progress_bar(
                    draw,
                    (x0 + 14, 436, x1 - 14, 446),
                    opct,
                    tool_id=oid,
                    palette=palette,
                )

        return img
