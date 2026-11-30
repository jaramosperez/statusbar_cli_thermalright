"""Pixel-by-pixel Terminal CLI layout (480x480) with Auto-Adaptive Single-Agent Deep HUD."""

from __future__ import annotations

from dataclasses import dataclass
from datetime import UTC, datetime

from PIL import Image, ImageDraw

from statusbar.collectors.base import format_countdown
from statusbar.collectors.local_insights import format_compact_tokens
from statusbar.models import (
    ActivityState,
    ConnectionState,
    DashboardProfile,
    QuotaWindow,
    SystemTelemetry,
    TerminalViewMode,
    ThemeMode,
    ToolId,
    ToolStatus,
)
from statusbar.renderer.icons import IconCache
from statusbar.renderer.themes import RGB, load_font
from statusbar.renderer.widgets import draw_text_clipped, to_single_line


@dataclass(frozen=True)
class _TerminalPalette:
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


_DARK_CLI = _TerminalPalette(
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

_WHITE_CLI = _TerminalPalette(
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

_BADGE_NAMES: dict[ToolId, str] = {
    ToolId.claude_code: "claude-code",
    ToolId.cursor: "cursor",
    ToolId.antigravity: "antigravity",
}

_IDLE_QUOTES: tuple[tuple[str, str], ...] = (
    ("Make it work, make it right, make it fast.", "Kent Beck"),
    ("Simplicity is prerequisite for reliability.", "Edsger Dijkstra"),
    ("First, solve the problem. Then, write code.", "John Johnson"),
)

# 8x8 pixel-art sprites rendered at 2x2 per pixel (16x16 px crisp blocks)
_SPRITES: dict[ToolId, tuple[str, ...]] = {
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
_SPINNER_FRAMES: tuple[tuple[str, ...], ...] = (
    ("..#..", ".###.", "#####", ".###.", "..#.."),
    ("#...#", ".#.#.", "..#..", ".#.#.", "#...#"),
    ("..#..", "..#..", "#####", "..#..", "..#.."),
    ("#...#", ".###.", "..#..", ".###.", "#...#"),
)


def _draw_pixel_sprite(
    draw: ImageDraw.ImageDraw,
    x: int,
    y: int,
    tool_id: ToolId,
    color: RGB,
    scale: int = 2,
) -> None:
    for ry, row in enumerate(_SPRITES[tool_id]):
        for rx, ch in enumerate(row):
            if ch == "#":
                px = x + rx * scale
                py = y + ry * scale
                draw.rectangle([px, py, px + scale - 1, py + scale - 1], fill=color)


def _draw_pixel_spinner(
    draw: ImageDraw.ImageDraw,
    x: int,
    y: int,
    anim_tick: int,
    color: RGB,
    scale: int = 2,
) -> None:
    frame = _SPINNER_FRAMES[anim_tick % len(_SPINNER_FRAMES)]
    for ry, row in enumerate(frame):
        for rx, ch in enumerate(row):
            if ch == "#":
                px = x + rx * scale
                py = y + ry * scale
                draw.rectangle([px, py, px + scale - 1, py + scale - 1], fill=color)


def _draw_pixel_diamond(draw: ImageDraw.ImageDraw, cx: int, cy: int, color: RGB) -> None:
    draw.polygon([(cx, cy - 4), (cx + 4, cy), (cx, cy + 4), (cx - 4, cy)], fill=color)


def _bar_colors(percent: float | None, pal: _TerminalPalette) -> tuple[RGB, RGB]:
    if percent is None:
        return pal.bar_muted_dim, pal.bar_muted_dim
    if percent >= 90.0:
        return pal.bar_red, pal.bar_red_dim
    if percent >= 75.0:
        return pal.bar_amber, pal.bar_amber_dim
    return pal.bar_green, pal.bar_green_dim


def _draw_pixel_bar(
    draw: ImageDraw.ImageDraw,
    x: int,
    y: int,
    width: int,
    height: int,
    percent: float | None,
    *,
    is_thinking: bool,
    anim_tick: int,
    pal: _TerminalPalette,
    force_colors: tuple[RGB, RGB] | None = None,
) -> tuple[RGB, RGB]:
    """Render a pixel-by-pixel stippled terminal bar matching `[███░░░░░░]`."""
    fill_col, dim_col = force_colors or _bar_colors(percent, pal)
    clamped = 0.0 if percent is None else max(0.0, min(100.0, percent))
    fill_w = int((width * clamped) / 100.0)
    if clamped > 0.0 and fill_w < 4:
        fill_w = 4

    if fill_w > 0:
        draw.rectangle([x, y, x + fill_w - 1, y + height - 1], fill=fill_col)

    pulse_x = x + ((anim_tick * 16) % max(16, width))
    for px in range(x + fill_w, x + width, 3):
        for py in range(y, y + height, 3):
            is_pulse = is_thinking and abs(px - pulse_x) <= 9
            dot_col = fill_col if is_pulse else dim_col
            x2 = min(px + 1, x + width - 1)
            y2 = min(py + 1, y + height - 1)
            draw.rectangle([px, py, x2, y2], fill=dot_col)

    return fill_col, dim_col


def select_single_focus_tool(
    enabled: list[ToolId],
    tools: dict[ToolId, ToolStatus],
    profile: DashboardProfile,
    now: datetime,
) -> ToolId | None:
    """Decide whether to render Single-Agent Deep HUD or the 3-tool overview."""
    if not enabled or profile.terminal_view == TerminalViewMode.multi:
        return None

    thinking = [
        tid
        for tid in enabled
        if (tools.get(tid) or ToolStatus.default_for(tid)).activity == ActivityState.thinking
    ]
    online = [
        tid
        for tid in enabled
        if (tools.get(tid) or ToolStatus.default_for(tid)).connection == ConnectionState.online
    ]

    if profile.terminal_view == TerminalViewMode.detail:
        if thinking:
            return thinking[0]
        if online:
            return online[0]
        return enabled[0]

    # Auto-adaptive mode
    if len(thinking) == 1:
        return thinking[0]
    if len(thinking) > 1:
        return None

    cooldown = profile.single_focus_cooldown_sec
    if cooldown > 0:
        recent: list[tuple[datetime, ToolId]] = []
        for tid in enabled:
            st = tools.get(tid)
            if st and st.details.last_activity_at is not None:
                age = (now - st.details.last_activity_at).total_seconds()
                if 0.0 <= age <= cooldown:
                    recent.append((st.details.last_activity_at, tid))
        if len(recent) == 1:
            return recent[0][1]

    if len(online) == 1:
        return online[0]

    return None


def _fmt_usd(val: float | None) -> str:
    if val is None:
        return "$--"
    return f"${val:.2f}"


def _fmt_count(val: int | None) -> str:
    return str(val) if val is not None else "--"


def _hourly_label_and_text(
    primary: QuotaWindow | None,
    *,
    show_reset_timers: bool,
    now: datetime,
) -> tuple[str, str, float | None]:
    """Return (row_label, summary_text, percent) for Bar 1 (hourly/rolling pool)."""
    if primary is None:
        return "5H:", "--%", None
    raw_lbl = to_single_line(primary.label).upper()
    pct = primary.used_percent
    pct_txt = f"{pct:.0f}%" if pct is not None else "--%"
    parts = [pct_txt]
    if show_reset_timers and primary.resets_at:
        parts.append(format_countdown(primary.resets_at, now=now))
    if raw_lbl in {"GEM", "CLD", "GPT", "POOL"}:
        parts.append(f"({raw_lbl})")
    elif raw_lbl != "5H" and primary.detail_text:
        parts.append(to_single_line(primary.detail_text))

    bar_lbl = (
        "5H:" if raw_lbl in {"5H", "GEM", "CLD", "GPT", "POOL"} else f"{raw_lbl[:4]}:"
    )
    return bar_lbl, " · ".join(parts), pct


def _weekly_label_and_text(
    secondary: QuotaWindow | None,
    *,
    show_reset_timers: bool,
    now: datetime,
) -> tuple[str, str, float | None]:
    """Return (row_label, summary_text, percent) for Bar 2 (weekly / credits)."""
    if secondary is None:
        return "WK:", "--%", None
    raw_lbl = to_single_line(secondary.label).upper()
    pct = secondary.used_percent
    pct_txt = f"{pct:.0f}%" if pct is not None else "--%"
    if raw_lbl in {"7D", "WK", "WEEK", "WEEKLY"}:
        parts = [pct_txt]
        if show_reset_timers and secondary.resets_at:
            parts.append(format_countdown(secondary.resets_at, now=now))
        return "WK:", " · ".join(parts), pct
    if raw_lbl == "CRD":
        parts = [pct_txt]
        if secondary.detail_text:
            parts.append(to_single_line(secondary.detail_text))
        return "CRD:", " · ".join(parts), pct
    parts = [pct_txt]
    if show_reset_timers and secondary.resets_at:
        parts.append(format_countdown(secondary.resets_at, now=now))
    elif secondary.detail_text:
        parts.append(to_single_line(secondary.detail_text))
    return f"{raw_lbl[:4]}:", " · ".join(parts), pct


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
        pal = _WHITE_CLI if profile.theme == ThemeMode.white else _DARK_CLI
        now = datetime.now(UTC)
        enabled = profile.enabled_tools[:3]

        focus_tid = select_single_focus_tool(enabled, tools, profile, now)
        if focus_tid is not None:
            return self._render_single_hud(
                focus_tid,
                enabled,
                tools,
                telemetry,
                profile,
                anim_tick,
                pal,
                now,
            )
        return self._render_multi_cli(enabled, tools, telemetry, profile, anim_tick, pal, now)

    def _render_single_hud(
        self,
        focus_tid: ToolId,
        enabled: list[ToolId],
        tools: dict[ToolId, ToolStatus],
        telemetry: SystemTelemetry,
        profile: DashboardProfile,
        anim_tick: int,
        pal: _TerminalPalette,
        now: datetime,
    ) -> Image.Image:
        img = Image.new("RGB", (480, 480), pal.bg)
        draw = ImageDraw.Draw(img)

        mono_xl = load_font(21, bold=True, mono=True)
        mono_lg = load_font(19, bold=True, mono=True)
        mono_md_bold = load_font(18, bold=True, mono=True)
        mono_md = load_font(18, bold=False, mono=True)
        mono_sm_bold = load_font(16, bold=True, mono=True)
        mono_sm = load_font(16, bold=False, mono=True)

        status = tools.get(focus_tid) or ToolStatus.default_for(focus_tid)
        details = status.details
        is_thinking = status.activity == ActivityState.thinking
        accent = pal.badge_bg[focus_tid]

        # 1. Header: -- | [sprite] ANTIGRAVITY CLI | --- HH:MM
        local_clock = datetime.now().strftime("%H:%M")
        draw.line([12, 17, 22, 17], fill=pal.divider, width=1)
        draw.text((26, 8), "|", font=mono_sm_bold, fill=pal.muted)
        _draw_pixel_sprite(draw, 39, 9, focus_tid, accent, scale=2)

        hdr_title = f"{_BADGE_NAMES[focus_tid].upper()} CLI"
        draw.text((61, 6), hdr_title, font=mono_xl, fill=accent)
        hw = int(draw.textlength(hdr_title, font=mono_xl))
        pipe2_x = 61 + hw + 8
        draw.text((pipe2_x, 8), "|", font=mono_sm_bold, fill=pal.muted)

        clk_w = int(draw.textlength(local_clock, font=mono_sm_bold))
        draw.text((468 - clk_w, 8), local_clock, font=mono_sm_bold, fill=pal.muted)
        if pipe2_x + 14 < 468 - clk_w - 8:
            draw.line([pipe2_x + 12, 17, 468 - clk_w - 8, 17], fill=pal.divider, width=1)

        # 2. ENV row: ENV: Gemini 4 Neon (High) | v1.12 | H:3
        y_env = 34
        draw.text((12, y_env), "ENV:", font=mono_md_bold, fill=pal.muted)
        model_lbl = to_single_line(status.active_model or status.connection.value)
        draw_text_clipped(
            draw,
            (58, y_env - 1),
            model_lbl,
            font=mono_lg,
            fill=pal.pink_model,
            max_width=242,
        )
        mw = min(242, int(draw.textlength(model_lbl, font=mono_lg)))
        env_x = 58 + mw + 8
        tail_parts: list[str] = []
        if details.cli_version:
            tail_parts.append(f"v{details.cli_version}")
        elif status.source_mode and status.source_mode != "none":
            tail_parts.append(status.source_mode.upper())
        if details.hooks_count is not None and details.hooks_count > 0:
            tail_parts.append(f"H:{details.hooks_count}")
        if tail_parts:
            draw_text_clipped(
                draw,
                (env_x, y_env + 1),
                "| " + " | ".join(tail_parts),
                font=mono_sm,
                fill=pal.blue_label,
                max_width=max(20, 468 - env_x),
            )

        y = 60

        # 3. PWD / Branch / Mod row (only when workspace info is available)
        if details.cwd_name or details.git_branch:
            _draw_pixel_diamond(draw, 17, y + 10, pal.cyan_label)
            draw.text((27, y), "PWD:", font=mono_md_bold, fill=pal.cyan_label)
            pwd_parts: list[str] = []
            if details.cwd_name:
                pwd_parts.append(to_single_line(details.cwd_name))
            if details.git_branch:
                pwd_parts.append(to_single_line(details.git_branch))
            if details.git_modified is not None:
                pwd_parts.append(f"+{details.git_modified}")
            draw_text_clipped(
                draw,
                (74, y),
                " | ".join(pwd_parts),
                font=mono_md,
                fill=pal.text,
                max_width=468 - 74,
            )
            y += 26

        draw.line([12, y, 468, y], fill=pal.divider, width=1)
        y += 6

        # 4. CONTEXT section (only rendered when context telemetry exists)
        ctx_pct = details.context_used_percent
        if ctx_pct is not None:
            draw.rectangle([14, y + 6, 22, y + 14], fill=pal.purple)
            draw.text((28, y), "CONTEXT:", font=mono_lg, fill=pal.purple)
            ctx_right = (
                f"{ctx_pct:.0f}% ({details.context_tokens_text})"
                if details.context_tokens_text
                else f"{ctx_pct:.0f}%"
            )
            ctx_fill_col, _ = _bar_colors(ctx_pct, pal)
            cr_w = int(draw.textlength(ctx_right, font=mono_lg))
            draw.text((468 - cr_w, y), ctx_right, font=mono_lg, fill=ctx_fill_col)
            y += 23

            draw.text((12, y - 1), "[", font=mono_md_bold, fill=pal.text)
            _draw_pixel_bar(
                draw,
                26,
                y + 1,
                428,
                16,
                ctx_pct,
                is_thinking=is_thinking,
                anim_tick=anim_tick,
                pal=pal,
            )
            draw.text((457, y - 1), "]", font=mono_md_bold, fill=pal.text)
            y += 24
            draw.line([12, y, 468, y], fill=pal.divider, width=1)
            y += 6

        # 5. USAGE Bar 1 (Hourly / Rolling Pool) & Bar 2 (Weekly / Credits)
        primary = status.primary_quota
        secondary = status.secondary_quota

        hr_lbl, hr_txt, hr_pct = _hourly_label_and_text(
            primary,
            show_reset_timers=profile.show_reset_timers,
            now=now,
        )
        draw.rectangle([14, y + 6, 22, y + 14], fill=pal.bar_amber)
        draw.text((28, y), hr_lbl, font=mono_lg, fill=pal.bar_amber)
        hr_lbl_w = int(draw.textlength(hr_lbl, font=mono_lg))
        hr_fill_col, _ = _bar_colors(hr_pct, pal)
        hr_val_col = hr_fill_col if hr_pct is not None else pal.muted
        hr_max_w = max(40, 468 - (28 + hr_lbl_w + 8))
        hr_w = min(hr_max_w, int(draw.textlength(hr_txt, font=mono_md_bold)))
        draw_text_clipped(
            draw,
            (468 - hr_w, y + 1),
            hr_txt,
            font=mono_md_bold,
            fill=hr_val_col,
            max_width=hr_max_w,
        )
        y += 23

        draw.text((12, y - 1), "[", font=mono_md_bold, fill=pal.text)
        _draw_pixel_bar(
            draw,
            26,
            y + 1,
            428,
            16,
            hr_pct,
            is_thinking=is_thinking,
            anim_tick=anim_tick,
            pal=pal,
        )
        draw.text((457, y - 1), "]", font=mono_md_bold, fill=pal.text)
        y += 24

        wk_lbl, wk_txt, wk_pct = _weekly_label_and_text(
            secondary,
            show_reset_timers=profile.show_reset_timers,
            now=now,
        )
        draw.rectangle([14, y + 6, 22, y + 14], fill=pal.cyan_label)
        draw.text((28, y), wk_lbl, font=mono_lg, fill=pal.cyan_label)
        wk_lbl_w = int(draw.textlength(wk_lbl, font=mono_lg))
        wk_fill_col, _ = _bar_colors(wk_pct, pal)
        wk_val_col = wk_fill_col if wk_pct is not None else pal.muted
        wk_max_w = max(40, 468 - (28 + wk_lbl_w + 8))
        wk_w = min(wk_max_w, int(draw.textlength(wk_txt, font=mono_md_bold)))
        draw_text_clipped(
            draw,
            (468 - wk_w, y + 1),
            wk_txt,
            font=mono_md_bold,
            fill=wk_val_col,
            max_width=wk_max_w,
        )
        y += 23

        draw.text((12, y - 1), "[", font=mono_md_bold, fill=pal.text)
        _draw_pixel_bar(
            draw,
            26,
            y + 1,
            428,
            16,
            wk_pct,
            is_thinking=is_thinking,
            anim_tick=anim_tick,
            pal=pal,
        )
        draw.text((457, y - 1), "]", font=mono_md_bold, fill=pal.text)
        y += 24

        draw.line([12, y, 468, y], fill=pal.divider, width=1)
        y += 6

        # 6. Live Activity OR Optional Quote block
        if is_thinking:
            _draw_pixel_spinner(draw, 14, y + 6, anim_tick, pal.coral, scale=2)
            dots = "." * ((anim_tick % 3) + 1)
            elapsed_txt = ""
            if status.activity_since is not None:
                secs = max(0, int((now - status.activity_since).total_seconds()))
                elapsed_txt = f" ({secs}s)"
            draw_text_clipped(
                draw,
                (34, y),
                f"Deliberating{dots}{elapsed_txt}",
                font=mono_xl,
                fill=pal.coral,
                max_width=468 - 34,
            )
            draw.line([18, y + 24, 18, y + 39], fill=pal.muted, width=1)
            draw.line([18, y + 39, 32, y + 39], fill=pal.muted, width=1)
            act_detail = details.current_action or "Streaming response"
            draw_text_clipped(
                draw,
                (38, y + 29),
                act_detail,
                font=mono_md,
                fill=pal.secondary,
                max_width=468 - 38,
            )
        elif profile.show_terminal_quote:
            q_idx = (now.minute // 5) % len(_IDLE_QUOTES)
            q_text, q_author = _IDLE_QUOTES[q_idx]
            draw.rectangle([14, y + 6, 22, y + 14], fill=pal.bar_amber)
            draw_text_clipped(
                draw,
                (30, y + 1),
                f'"{q_text}"',
                font=mono_md,
                fill=pal.bar_green,
                max_width=468 - 30,
            )
            draw_text_clipped(
                draw,
                (30, y + 29),
                f"-- {q_author}",
                font=mono_sm,
                fill=pal.gold_label,
                max_width=468 - 30,
            )
        else:
            is_online = status.connection == ConnectionState.online
            has_cached_quotas = hr_pct is not None or wk_pct is not None
            dot_col = pal.dot_online if is_online else pal.dot_stale
            draw.rectangle([14, y + 6, 22, y + 14], fill=dot_col)
            if is_online:
                state_hdr = "Ready (idle)"
            elif status.connection == ConnectionState.stale and has_cached_quotas:
                state_hdr = "Cached (idle)"
            else:
                state_hdr = status.error_message or status.connection.value
            draw_text_clipped(
                draw,
                (30, y),
                state_hdr,
                font=mono_xl,
                fill=pal.text,
                max_width=468 - 30,
            )
            draw.line([18, y + 24, 18, y + 39], fill=pal.muted, width=1)
            draw.line([18, y + 39, 32, y + 39], fill=pal.muted, width=1)
            if details.last_activity_at is not None:
                sub_idle = f"Active {int((now - details.last_activity_at).total_seconds())}s ago"
            elif status.connection == ConnectionState.stale and has_cached_quotas:
                sub_idle = "Last-known quota · polling local state"
            else:
                sub_idle = "Listening on local hooks / RPC"
            draw_text_clipped(
                draw,
                (38, y + 29),
                sub_idle,
                font=mono_md,
                fill=pal.secondary,
                max_width=468 - 38,
            )
        y += 56

        # 7. Optional Ecosystem Counts, Tokens, and USD Cost (no empty -- / Ag:0 / dup CRD)
        eco_parts: list[str] = []
        for label_p, cnt in (
            ("P", details.plugins_count),
            ("Sk", details.skills_count),
            ("Ag", details.agents_count),
            ("MCP", details.mcps_count),
        ):
            if cnt is not None and cnt > 0:
                eco_parts.append(f"{label_p}:{cnt}")

        has_tokens = any(
            (v or 0) > 0
            for v in (details.tokens_session, details.tokens_today, details.tokens_month)
        )
        has_usd = any(
            v is not None
            for v in (details.cost_session_usd, details.cost_today_usd, details.cost_month_usd)
        )

        if (eco_parts or has_tokens or has_usd) and y + 24 <= 382:
            draw.line([12, y, 468, y], fill=pal.divider, width=1)
            y += 6

            if eco_parts and y + 20 <= 382:
                draw.rectangle([14, y + 5, 22, y + 13], fill=pal.purple)
                draw_text_clipped(
                    draw,
                    (28, y),
                    " | ".join(eco_parts),
                    font=mono_sm_bold,
                    fill=pal.cyan_label,
                    max_width=468 - 28,
                )
                y += 24

            if has_tokens and y + 22 <= 382:
                draw.text((12, y), "TOK:", font=mono_md_bold, fill=pal.bar_green)
                tok_parts: list[str] = []
                if details.tokens_session:
                    tok_parts.append(format_compact_tokens(details.tokens_session))
                if details.tokens_today:
                    tok_parts.append(f"{format_compact_tokens(details.tokens_today)}/d")
                if details.tokens_month:
                    tok_parts.append(f"{format_compact_tokens(details.tokens_month)}/m")
                draw_text_clipped(
                    draw,
                    (60, y),
                    " · ".join(tok_parts),
                    font=mono_md,
                    fill=pal.text,
                    max_width=468 - 60,
                )
                y += 26

            if has_usd and y + 22 <= 382:
                draw.text((12, y), "USD:", font=mono_md_bold, fill=pal.secondary)
                cost_parts: list[str] = []
                if details.cost_session_usd is not None:
                    cost_parts.append(_fmt_usd(details.cost_session_usd))
                if details.cost_today_usd is not None:
                    cost_parts.append(f"{_fmt_usd(details.cost_today_usd)}/d")
                if details.cost_month_usd is not None:
                    cost_parts.append(f"{_fmt_usd(details.cost_month_usd)}/m")
                draw_text_clipped(
                    draw,
                    (60, y),
                    " · ".join(cost_parts),
                    font=mono_md_bold,
                    fill=pal.gold_label,
                    max_width=468 - 60,
                )

        draw.line([12, 386, 468, 386], fill=pal.divider, width=1)

        # 9. Prompt + Peer tools compact bar
        draw.text((12, 394), ">", font=mono_md_bold, fill=pal.muted)
        cursor_solid = (not is_thinking) or (anim_tick % 2 == 0)
        if cursor_solid:
            draw.rectangle([28, 395, 38, 415], fill=pal.text)
        else:
            draw.rectangle([28, 395, 38, 415], outline=pal.secondary, width=1)

        peers = [tid for tid in enabled if tid != focus_tid]
        peer_parts: list[str] = []
        conn_short = {
            ConnectionState.online: "ok",
            ConnectionState.stale: "stale",
            ConnectionState.offline: "off",
            ConnectionState.unconfigured: "off",
        }
        for pid in peers:
            pst = tools.get(pid) or ToolStatus.default_for(pid)
            if pst.primary_quota and pst.primary_quota.used_percent is not None:
                peer_parts.append(f"{_BADGE_NAMES[pid]} {pst.primary_quota.used_percent:.0f}%")
            else:
                peer_parts.append(f"{_BADGE_NAMES[pid]} {conn_short[pst.connection]}")
        peer_txt = " | ".join(peer_parts) if peer_parts else "single focus"
        draw_text_clipped(
            draw,
            (47, 395),
            peer_txt,
            font=mono_md,
            fill=pal.secondary,
            max_width=468 - 47,
        )

        draw.line([12, 426, 468, 426], fill=pal.divider, width=1)

        # 10. Bottom status line + compact PC telemetry
        fps = profile.active_fps if is_thinking else profile.idle_fps
        mode_desc = "usb" if profile.output_mode.value == "direct_hardware" else "trcc"
        draw.text((12, 436), ">>", font=mono_md_bold, fill=pal.purple)
        left_bot = f"{mode_desc}·{fps}f"
        draw.text((38, 436), left_bot, font=mono_md_bold, fill=pal.purple)
        lb_w = int(draw.textlength(left_bot, font=mono_md_bold))

        if profile.show_pc_telemetry:
            cpu = f"{telemetry.cpu_percent:.0f}%" if telemetry.cpu_percent is not None else "--"
            ram = f"{telemetry.ram_percent:.0f}%" if telemetry.ram_percent is not None else "--"
            right_bot = f"CPU {cpu} · RAM {ram}"
            if telemetry.cpu_temp_c is not None:
                right_bot = f"CPU {cpu} {telemetry.cpu_temp_c:.0f}°C · RAM {ram}"
        else:
            right_bot = "(auto hud)"
        draw_text_clipped(
            draw,
            (38 + lb_w + 10, 438),
            right_bot,
            font=mono_sm_bold,
            fill=pal.muted,
            max_width=max(10, 468 - (38 + lb_w + 10)),
        )

        return img

    def _render_multi_cli(
        self,
        enabled: list[ToolId],
        tools: dict[ToolId, ToolStatus],
        telemetry: SystemTelemetry,
        profile: DashboardProfile,
        anim_tick: int,
        pal: _TerminalPalette,
        now: datetime,
    ) -> Image.Image:
        img = Image.new("RGB", (480, 480), pal.bg)
        draw = ImageDraw.Draw(img)

        mono_pct = load_font(19, bold=True, mono=True)
        mono_bold = load_font(18, bold=True, mono=True)
        mono_reg_bold = load_font(17, bold=True, mono=True)
        mono_reg = load_font(17, bold=False, mono=True)
        mono_sm_bold = load_font(16, bold=True, mono=True)
        mono_xs_bold = load_font(15, bold=True, mono=True)
        mono_xs = load_font(15, bold=False, mono=True)

        local_clock = datetime.now().strftime("%H:%M")

        draw.rectangle([12, 6, 132, 34], fill=pal.pill_bg)
        draw.text((18, 11), ">", font=mono_sm_bold, fill=pal.muted)
        draw.text((34, 9), "/status", font=mono_bold, fill=pal.text)

        mode_tag = "USB 87AD" if profile.output_mode.value == "direct_hardware" else "TRCC VIEW"
        right_hdr = f"{mode_tag} · {local_clock}"
        rh_w = int(draw.textlength(right_hdr, font=mono_sm_bold))
        draw.text((468 - rh_w, 11), right_hdr, font=mono_sm_bold, fill=pal.muted)

        block_top = 40
        block_stride = 114

        for idx, tid in enumerate(enabled):
            status = tools.get(tid) or ToolStatus.default_for(tid)
            y0 = block_top + idx * block_stride
            is_thinking = status.activity == ActivityState.thinking

            if status.connection == ConnectionState.online:
                dot_col = pal.dot_online
            elif status.connection == ConnectionState.stale:
                dot_col = pal.dot_stale
            else:
                dot_col = pal.dot_offline

            draw.rectangle([12, y0 + 9, 19, y0 + 16], fill=dot_col)
            badge_bg = pal.badge_bg[tid]
            _draw_pixel_sprite(draw, 24, y0 + 4, tid, badge_bg, scale=2)

            badge_label = _BADGE_NAMES[tid]
            bw = int(draw.textlength(badge_label, font=mono_bold)) + 12
            bx0, by0 = 46, y0
            draw.rectangle([bx0, by0, bx0 + bw, by0 + 24], fill=badge_bg)
            draw.text((bx0 + 6, by0 + 1), badge_label, font=mono_bold, fill=pal.badge_fg)

            model_str = status.active_model or status.connection.value
            model_text = f"({to_single_line(model_str)})"
            mx = bx0 + bw + 7
            draw_text_clipped(
                draw,
                (mx, y0 + 2),
                model_text,
                font=mono_reg,
                fill=pal.secondary,
                max_width=max(20, 468 - mx),
            )

            draw.line([17, y0 + 25, 17, y0 + 39], fill=pal.muted, width=1)
            draw.line([17, y0 + 39, 30, y0 + 39], fill=pal.muted, width=1)

            if is_thinking:
                _draw_pixel_spinner(draw, 35, y0 + 32, anim_tick, pal.coral, scale=2)
                dots = "." * ((anim_tick % 3) + 1)
                think_txt = f"Deliberating{dots}"
                draw.text((52, y0 + 27), think_txt, font=mono_reg_bold, fill=pal.coral)
                tw = int(draw.textlength(think_txt, font=mono_reg_bold))
                act_hint = status.details.current_action or "(active)"
                draw_text_clipped(
                    draw,
                    (52 + tw + 8, y0 + 29),
                    act_hint,
                    font=mono_xs,
                    fill=pal.muted,
                    max_width=max(10, 468 - (52 + tw + 8)),
                )
            else:
                parts: list[str] = []
                has_cached = (
                    status.primary_quota is not None
                    and status.primary_quota.used_percent is not None
                )
                if (
                    status.connection in {ConnectionState.offline, ConnectionState.unconfigured}
                    and not has_cached
                ):
                    parts.append(status.error_message or status.connection.value)
                else:
                    if status.connection == ConnectionState.online:
                        state_lbl = "Ready"
                    elif status.connection == ConnectionState.stale:
                        state_lbl = "Cached"
                    else:
                        state_lbl = status.connection.value
                    parts.append(state_lbl)
                    if (
                        profile.show_reset_timers
                        and status.primary_quota
                        and status.primary_quota.resets_at
                    ):
                        parts.append(
                            f"Reset {format_countdown(status.primary_quota.resets_at, now=now)}"
                        )
                    if status.primary_quota and status.primary_quota.detail_text:
                        parts.append(status.primary_quota.detail_text)
                line2 = to_single_line(" · ".join(parts))
                draw_text_clipped(
                    draw,
                    (35, y0 + 28),
                    line2,
                    font=mono_sm_bold,
                    fill=pal.secondary,
                    max_width=468 - 35,
                )

            primary = status.primary_quota
            secondary = status.secondary_quota

            # Bar 1: Hourly / rolling short-term quota
            hr_lbl = to_single_line(primary.label if primary else "5H").upper()[:4]
            if hr_lbl in {"GEM", "CLD", "GPT", "POOL"}:
                hr_lbl = "5H"
            draw.text((32, y0 + 50), hr_lbl, font=mono_reg_bold, fill=pal.blue_label)
            draw.text((72, y0 + 50), "|", font=mono_reg, fill=pal.muted)
            draw.text((83, y0 + 50), "[", font=mono_reg_bold, fill=pal.text)

            bar_x = 95
            bar_w = 156
            hr_val = primary.used_percent if primary else None
            hr_col, _ = _draw_pixel_bar(
                draw,
                bar_x,
                y0 + 53,
                bar_w,
                14,
                hr_val,
                is_thinking=is_thinking,
                anim_tick=anim_tick,
                pal=pal,
            )
            draw.text((bar_x + bar_w + 2, y0 + 50), "]", font=mono_reg_bold, fill=pal.text)

            hr_str = f"{hr_val:.0f}%" if hr_val is not None else "--%"
            hr_px = bar_x + bar_w + 14
            draw.text(
                (hr_px, y0 + 48),
                hr_str,
                font=mono_pct,
                fill=hr_col if hr_val is not None else pal.muted,
            )
            hr_pw = int(draw.textlength(hr_str, font=mono_pct))

            hr_extra: str | None = None
            if status.details.context_used_percent is not None:
                hr_extra = f"Ctx {status.details.context_used_percent:.0f}%"
            elif primary and primary.label.upper() in {"GEM", "CLD", "GPT"}:
                hr_extra = primary.label.upper()
            elif primary and primary.detail_text:
                hr_extra = to_single_line(primary.detail_text)
            if hr_extra:
                ex_x = hr_px + hr_pw + 6
                draw_text_clipped(
                    draw,
                    (ex_x, y0 + 52),
                    f"| {hr_extra}",
                    font=mono_xs_bold,
                    fill=pal.secondary,
                    max_width=max(10, 468 - ex_x),
                )

            # Bar 2: Weekly / 7d (or Credits) — omit empty WK bar without weekly pool
            if secondary is not None or tid == ToolId.claude_code:
                wk_lbl = "WK"
                if secondary is not None:
                    raw_s = to_single_line(secondary.label).upper()
                    wk_lbl = "WK" if raw_s in {"7D", "WK", "WEEK", "WEEKLY"} else raw_s[:4]
                draw.text((32, y0 + 76), wk_lbl, font=mono_reg_bold, fill=pal.cyan_label)
                draw.text((72, y0 + 76), "|", font=mono_reg, fill=pal.muted)
                draw.text((83, y0 + 76), "[", font=mono_reg_bold, fill=pal.text)

                wk_val = secondary.used_percent if secondary else None
                wk_col, _ = _draw_pixel_bar(
                    draw,
                    bar_x,
                    y0 + 79,
                    bar_w,
                    14,
                    wk_val,
                    is_thinking=is_thinking,
                    anim_tick=anim_tick,
                    pal=pal,
                )
                draw.text((bar_x + bar_w + 2, y0 + 76), "]", font=mono_reg_bold, fill=pal.text)

                wk_str = f"{wk_val:.0f}%" if wk_val is not None else "--%"
                wk_px = bar_x + bar_w + 14
                draw.text(
                    (wk_px, y0 + 74),
                    wk_str,
                    font=mono_pct,
                    fill=wk_col if wk_val is not None else pal.muted,
                )
                wk_pw = int(draw.textlength(wk_str, font=mono_pct))

                wk_extra: str | None = None
                if secondary is not None:
                    if profile.show_reset_timers and secondary.resets_at:
                        wk_extra = format_countdown(secondary.resets_at, now=now)
                    elif secondary.detail_text:
                        wk_extra = to_single_line(secondary.detail_text)
                if wk_extra:
                    wx_x = wk_px + wk_pw + 6
                    draw_text_clipped(
                        draw,
                        (wx_x, y0 + 78),
                        f"| {wk_extra}",
                        font=mono_xs_bold,
                        fill=pal.secondary,
                        max_width=max(10, 468 - wx_x),
                    )
            else:
                meta_parts: list[str] = []
                if status.details.cwd_name:
                    meta_parts.append(to_single_line(status.details.cwd_name))
                if profile.show_reset_timers and primary and primary.resets_at:
                    meta_parts.append(f"Reset {format_countdown(primary.resets_at, now=now)}")
                meta_parts.append("monthly plan")
                draw_text_clipped(
                    draw,
                    (32, y0 + 78),
                    " · ".join(meta_parts),
                    font=mono_xs,
                    fill=pal.muted,
                    max_width=468 - 32,
                )

        draw.line([12, 382, 468, 382], fill=pal.divider, width=1)

        draw.text((12, 390), ">", font=mono_bold, fill=pal.muted)
        any_thinking = any(
            (tools.get(tid) or ToolStatus.default_for(tid)).activity == ActivityState.thinking
            for tid in enabled
        )
        cursor_solid = (not any_thinking) or (anim_tick % 2 == 0)
        if cursor_solid:
            draw.rectangle([30, 391, 40, 411], fill=pal.text)
        else:
            draw.rectangle([30, 391, 40, 411], outline=pal.secondary, width=1)

        if profile.show_pc_telemetry:
            cpu = f"{telemetry.cpu_percent:.0f}%" if telemetry.cpu_percent is not None else "--"
            ram = f"{telemetry.ram_percent:.0f}%" if telemetry.ram_percent is not None else "--"
            t_parts = [f"CPU {cpu}", f"RAM {ram}"]
            if telemetry.cpu_temp_c is not None:
                t_parts[0] = f"CPU {cpu} {telemetry.cpu_temp_c:.0f}°C"
            if telemetry.gpu_temp_c is not None:
                t_parts.append(f"GPU {telemetry.gpu_temp_c:.0f}°C")
            prompt_info = " · ".join(t_parts)
        else:
            prompt_info = "statusline ready"

        draw_text_clipped(
            draw,
            (51, 391),
            prompt_info,
            font=mono_reg,
            fill=pal.secondary,
            max_width=468 - 51,
        )

        draw.line([12, 422, 468, 422], fill=pal.divider, width=1)

        fps = profile.active_fps if any_thinking else profile.idle_fps
        mode_desc = "direct usb" if profile.output_mode.value == "direct_hardware" else "trcc view"
        draw.text((12, 432), ">>", font=mono_bold, fill=pal.purple)
        left_bot = f"{mode_desc} · {fps} fps"
        draw.text((38, 432), left_bot, font=mono_bold, fill=pal.purple)
        lb_w = int(draw.textlength(left_bot, font=mono_bold))
        draw_text_clipped(
            draw,
            (38 + lb_w + 8, 434),
            "(pixel cli)",
            font=mono_sm_bold,
            fill=pal.muted,
            max_width=max(10, 468 - (38 + lb_w + 8)),
        )

        return img
