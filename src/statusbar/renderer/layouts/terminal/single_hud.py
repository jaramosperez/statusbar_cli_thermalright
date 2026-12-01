"""Single-Agent Deep HUD: one tool in full detail.

Vertical structure (480x480, 12px side gutters, right edge at x=468):

    header      sprite + "<TOOL> CLI" + clock
    ENV         model | version | hooks
    CONTEXT     label + [bar]                        (optional)
    5H / WK     two quota rows, each label + [bar]
    activity    spinner "Deliberating" | quote | idle state
    ecosystem   P/Sk/Ag/MCP, TOK, USD                (optional, clipped above the band)
    activity    last-hour sparkline + $/h            (optional, y=384..418)
    status      ">> mode·fps" + telemetry   (y=436)
"""

from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime

from PIL import Image, ImageDraw, ImageFont

from statusbar.collectors.local_insights import format_compact_tokens
from statusbar.models import (
    ActivityState,
    ConnectionState,
    DashboardProfile,
    SystemTelemetry,
    ToolDetails,
    ToolId,
    ToolStatus,
)
from statusbar.renderer.layouts.terminal.formatting import (
    cpu_ram_text,
    fmt_usd,
    hourly_label_and_text,
    typed_prefix,
    weekly_label_and_text,
)
from statusbar.renderer.layouts.terminal.palette import BADGE_NAMES, TerminalPalette
from statusbar.renderer.layouts.terminal.pixels import (
    bar_colors,
    draw_pixel_bar,
    draw_pixel_spinner,
    draw_pixel_sprite,
)
from statusbar.renderer.themes import RGB, load_font
from statusbar.renderer.widgets import draw_text_clipped, to_single_line

RIGHT = 468
ECO_BOTTOM = 422
# Last-hour activity band (sparkline + burn rate) above the status-line divider.
BAND_TOP = 384
BAND_BARS_H = 28

IDLE_QUOTES: tuple[tuple[str, str], ...] = (
    ("Make it work, make it right, make it fast.", "Kent Beck"),
    ("Simplicity is prerequisite for reliability.", "Edsger Dijkstra"),
    ("First, solve the problem. Then, write code.", "John Johnson"),
)

Font = ImageFont.FreeTypeFont | ImageFont.ImageFont


@dataclass(frozen=True)
class _Fonts:
    xl: Font
    lg: Font
    md_bold: Font
    md: Font
    sm_bold: Font
    sm: Font

    @classmethod
    def load(cls) -> _Fonts:
        return cls(
            xl=load_font(21, bold=True, mono=True),
            lg=load_font(19, bold=True, mono=True),
            md_bold=load_font(18, bold=True, mono=True),
            md=load_font(18, bold=False, mono=True),
            sm_bold=load_font(16, bold=True, mono=True),
            sm=load_font(16, bold=False, mono=True),
        )


@dataclass(frozen=True)
class _Hud:
    draw: ImageDraw.ImageDraw
    pal: TerminalPalette
    fonts: _Fonts
    profile: DashboardProfile
    anim_tick: int
    is_thinking: bool
    now: datetime

    def divider(self, y: int) -> None:
        self.draw.line([12, y, RIGHT, y], fill=self.pal.divider, width=1)

    def tree_elbow(self, y: int) -> None:
        """Draw the `└` connector under a section title."""
        self.draw.line([18, y + 24, 18, y + 39], fill=self.pal.muted, width=1)
        self.draw.line([18, y + 39, 32, y + 39], fill=self.pal.muted, width=1)

    def bracket_bar(self, y: int, percent: float | None) -> None:
        """Draw a full-width `[bar]` row whose text baseline is at ``y``."""
        f = self.fonts
        self.draw.text((12, y - 1), "[", font=f.md_bold, fill=self.pal.text)
        draw_pixel_bar(
            self.draw,
            26,
            y + 1,
            428,
            16,
            percent,
            is_thinking=self.is_thinking,
            anim_tick=self.anim_tick,
            pal=self.pal,
        )
        self.draw.text((457, y - 1), "]", font=f.md_bold, fill=self.pal.text)


def render_single_hud(
    focus_tid: ToolId,
    tools: dict[ToolId, ToolStatus],
    telemetry: SystemTelemetry,
    profile: DashboardProfile,
    anim_tick: int,
    pal: TerminalPalette,
    now: datetime,
) -> Image.Image:
    img = Image.new("RGB", (480, 480), pal.bg)
    status = tools.get(focus_tid) or ToolStatus.default_for(focus_tid)
    hud = _Hud(
        draw=ImageDraw.Draw(img),
        pal=pal,
        fonts=_Fonts.load(),
        profile=profile,
        anim_tick=anim_tick,
        is_thinking=status.activity == ActivityState.thinking,
        now=now,
    )
    details = status.details

    _draw_header(hud, focus_tid)
    _draw_env_row(hud, status)

    y = 60
    hud.divider(y)
    y += 6

    if details.context_used_percent is not None:
        y = _draw_context(hud, details, y)

    hr_lbl, hr_txt, hr_pct = hourly_label_and_text(
        status.primary_quota, show_reset_timers=profile.show_reset_timers, now=now
    )
    y = _draw_quota_row(hud, y, hr_lbl, hr_txt, hr_pct, label_color=pal.bar_amber)
    wk_lbl, wk_txt, wk_pct = weekly_label_and_text(
        status.secondary_quota, show_reset_timers=profile.show_reset_timers, now=now
    )
    y = _draw_quota_row(hud, y, wk_lbl, wk_txt, wk_pct, label_color=pal.cyan_label)
    hud.divider(y)
    y += 6

    has_cached_quotas = hr_pct is not None or wk_pct is not None
    _draw_activity(hud, status, y, has_cached_quotas=has_cached_quotas)
    y += 56

    has_band = details.activity_buckets is not None
    _draw_ecosystem(hud, details, y, bottom=BAND_TOP - 4 if has_band else ECO_BOTTOM)
    if has_band:
        _draw_activity_band(hud, details, accent=pal.badge_bg[focus_tid])
    hud.divider(426)
    _draw_status_line(hud, telemetry)
    return img


def _draw_header(hud: _Hud, focus_tid: ToolId) -> None:
    """`-- | [sprite] ANTIGRAVITY CLI | ----- HH:MM`"""
    draw, pal, f = hud.draw, hud.pal, hud.fonts
    accent = pal.badge_bg[focus_tid]
    local_clock = datetime.now().strftime("%H:%M")
    draw.line([12, 17, 22, 17], fill=pal.divider, width=1)
    draw.text((26, 8), "|", font=f.sm_bold, fill=pal.muted)
    draw_pixel_sprite(draw, 39, 9, focus_tid, accent, scale=2)

    title = f"{BADGE_NAMES[focus_tid].upper()} CLI"
    draw.text((61, 6), title, font=f.xl, fill=accent)
    pipe2_x = 61 + int(draw.textlength(title, font=f.xl)) + 8
    draw.text((pipe2_x, 8), "|", font=f.sm_bold, fill=pal.muted)

    clk_w = int(draw.textlength(local_clock, font=f.sm_bold))
    draw.text((RIGHT - clk_w, 8), local_clock, font=f.sm_bold, fill=pal.muted)
    clock_x = RIGHT - clk_w
    _draw_heartbeat(hud, clock_x)
    if pipe2_x + 14 < clock_x - 14:
        draw.line([pipe2_x + 12, 17, clock_x - 14, 17], fill=pal.divider, width=1)


def _draw_heartbeat(hud: _Hud, clock_x: int) -> None:
    """4x4 dot left of the clock, on every other wall-clock second (works at idle fps)."""
    on = hud.now.second % 2 == 0
    color = hud.pal.bar_green if on else hud.pal.divider
    hud.draw.rectangle([clock_x - 9, 13, clock_x - 6, 16], fill=color)


def _draw_activity_band(hud: _Hud, details: ToolDetails, *, accent: RGB) -> None:
    """`1h ▁▂▅█▇▃  $X.XX/h`: tokens per 5 min over the last hour, oldest first."""
    draw, pal, f = hud.draw, hud.pal, hud.fonts
    buckets = list(details.activity_buckets or [])[-12:]
    draw.text((12, BAND_TOP + 8), "1h", font=f.sm_bold, fill=pal.muted)
    base_y = BAND_TOP + 34
    draw.line([44, base_y, 44 + 12 * 26 - 4 - 1, base_y], fill=pal.divider, width=1)
    peak = max(buckets, default=0)
    for i, v in enumerate(buckets):
        if v <= 0 or peak <= 0:
            continue
        h = max(1, (BAND_BARS_H * v + peak // 2) // peak)
        x = 44 + i * 26
        if i < len(buckets) - 1:
            color = pal.bar_green_dim
        else:  # newest bucket: tool accent while thinking
            color = accent if hud.is_thinking else pal.bar_green
        draw.rectangle([x, base_y - h, x + 21, base_y - 1], fill=color)
    rate = f"{fmt_usd(details.cost_last_hour_usd or 0.0)}/h"
    rate_w = int(draw.textlength(rate, font=f.sm_bold))
    draw.text((RIGHT - rate_w, BAND_TOP + 8), rate, font=f.sm_bold, fill=pal.gold_label)


def _draw_env_row(hud: _Hud, status: ToolStatus) -> None:
    """`ENV: <model> | v1.12 | H:3`"""
    draw, pal, f = hud.draw, hud.pal, hud.fonts
    details = status.details
    y = 34
    draw.text((12, y), "ENV:", font=f.md_bold, fill=pal.muted)
    model_lbl = to_single_line(status.active_model or status.connection.value)
    draw_text_clipped(draw, (58, y - 1), model_lbl, font=f.lg, fill=pal.pink_model, max_width=242)

    tail_parts: list[str] = []
    if details.cli_version:
        tail_parts.append(f"v{details.cli_version}")
    elif status.source_mode and status.source_mode != "none":
        tail_parts.append(status.source_mode.upper())
    if details.hooks_count is not None and details.hooks_count > 0:
        tail_parts.append(f"H:{details.hooks_count}")
    if tail_parts:
        env_x = 58 + min(242, int(draw.textlength(model_lbl, font=f.lg))) + 8
        draw_text_clipped(
            draw,
            (env_x, y + 1),
            "| " + " | ".join(tail_parts),
            font=f.sm,
            fill=pal.blue_label,
            max_width=max(20, RIGHT - env_x),
        )


def _draw_context(hud: _Hud, details: ToolDetails, y: int) -> int:
    """`■ CONTEXT:        67% (134k/200k)` + bar + divider."""
    draw, pal, f = hud.draw, hud.pal, hud.fonts
    ctx_pct = details.context_used_percent
    assert ctx_pct is not None
    draw.rectangle([14, y + 6, 22, y + 14], fill=pal.purple)
    draw.text((28, y), "CONTEXT:", font=f.lg, fill=pal.purple)
    ctx_right = (
        f"{ctx_pct:.0f}% ({details.context_tokens_text})"
        if details.context_tokens_text
        else f"{ctx_pct:.0f}%"
    )
    fill_col, _ = bar_colors(ctx_pct, pal)
    right_x = RIGHT - int(draw.textlength(ctx_right, font=f.lg))
    draw.text((right_x, y), ctx_right, font=f.lg, fill=fill_col)
    y += 23
    hud.bracket_bar(y, ctx_pct)
    y += 24
    hud.divider(y)
    return y + 6


def _draw_quota_row(
    hud: _Hud,
    y: int,
    label: str,
    summary: str,
    pct: float | None,
    *,
    label_color: RGB,
) -> int:
    """`■ 5H:            42% · 2h 13m` + bar. Returns the next y."""
    draw, pal, f = hud.draw, hud.pal, hud.fonts
    draw.rectangle([14, y + 6, 22, y + 14], fill=label_color)
    draw.text((28, y), label, font=f.lg, fill=label_color)
    lbl_w = int(draw.textlength(label, font=f.lg))
    fill_col, _ = bar_colors(pct, pal)
    max_w = max(40, RIGHT - (28 + lbl_w + 8))
    txt_w = min(max_w, int(draw.textlength(summary, font=f.md_bold)))
    draw_text_clipped(
        draw,
        (RIGHT - txt_w, y + 1),
        summary,
        font=f.md_bold,
        fill=fill_col if pct is not None else pal.muted,
        max_width=max_w,
    )
    y += 23
    hud.bracket_bar(y, pct)
    return y + 24


def _draw_activity(hud: _Hud, status: ToolStatus, y: int, *, has_cached_quotas: bool) -> None:
    """Live activity when thinking, otherwise an optional quote or the idle state."""
    if hud.is_thinking:
        _draw_thinking(hud, status, y)
    elif hud.profile.show_terminal_quote:
        _draw_quote(hud, y)
    else:
        _draw_idle(hud, status, y, has_cached_quotas=has_cached_quotas)


def _draw_thinking(hud: _Hud, status: ToolStatus, y: int) -> None:
    draw, pal, f = hud.draw, hud.pal, hud.fonts
    draw_pixel_spinner(draw, 14, y + 6, hud.anim_tick, pal.coral, scale=2)
    dots = "." * ((hud.anim_tick % 3) + 1)
    elapsed_txt = ""
    if status.activity_since is not None:
        secs = max(0, int((hud.now - status.activity_since).total_seconds()))
        elapsed_txt = f" ({secs}s)"
    draw_text_clipped(
        draw,
        (34, y),
        f"Deliberating{dots}{elapsed_txt}",
        font=f.xl,
        fill=pal.coral,
        max_width=RIGHT - 34,
    )
    hud.tree_elbow(y)
    draw_text_clipped(
        draw,
        (38, y + 29),
        typed_prefix(
            status.details.current_action or "Streaming response",
            status.details.last_activity_at,
            hud.now,
        ),
        font=f.md,
        fill=pal.secondary,
        max_width=RIGHT - 38,
    )


def _draw_quote(hud: _Hud, y: int) -> None:
    draw, pal, f = hud.draw, hud.pal, hud.fonts
    q_text, q_author = IDLE_QUOTES[(hud.now.minute // 5) % len(IDLE_QUOTES)]
    draw.rectangle([14, y + 6, 22, y + 14], fill=pal.bar_amber)
    draw_text_clipped(
        draw, (30, y + 1), f'"{q_text}"', font=f.md, fill=pal.bar_green, max_width=RIGHT - 30
    )
    draw_text_clipped(
        draw,
        (30, y + 29),
        f"-- {q_author}",
        font=f.sm,
        fill=pal.gold_label,
        max_width=RIGHT - 30,
    )


def _draw_idle(hud: _Hud, status: ToolStatus, y: int, *, has_cached_quotas: bool) -> None:
    draw, pal, f = hud.draw, hud.pal, hud.fonts
    is_online = status.connection == ConnectionState.online
    cached = status.connection == ConnectionState.stale and has_cached_quotas
    draw.rectangle([14, y + 6, 22, y + 14], fill=pal.dot_online if is_online else pal.dot_stale)
    if is_online:
        state_hdr = "Ready (idle)"
    elif cached:
        state_hdr = "Cached (idle)"
    else:
        state_hdr = status.error_message or status.connection.value
    draw_text_clipped(draw, (30, y), state_hdr, font=f.xl, fill=pal.text, max_width=RIGHT - 30)
    hud.tree_elbow(y)

    last = status.details.last_activity_at
    if last is not None:
        sub_idle = f"Active {int((hud.now - last).total_seconds())}s ago"
    elif cached:
        sub_idle = "Last-known quota · polling local state"
    else:
        sub_idle = "Listening on local hooks / RPC"
    draw_text_clipped(
        draw, (38, y + 29), sub_idle, font=f.md, fill=pal.secondary, max_width=RIGHT - 38
    )


def _draw_ecosystem(hud: _Hud, details: ToolDetails, y: int, *, bottom: int) -> None:
    """Optional plugin/skill/agent/MCP counts, token totals and USD cost, clipped at `bottom`."""
    eco_parts = [
        f"{label}:{cnt}"
        for label, cnt in (
            ("P", details.plugins_count),
            ("Sk", details.skills_count),
            ("Ag", details.agents_count),
            ("MCP", details.mcps_count),
        )
        if cnt is not None and cnt > 0
    ]
    has_tokens = any(
        (v or 0) > 0 for v in (details.tokens_session, details.tokens_today, details.tokens_month)
    )
    has_usd = any(
        v is not None
        for v in (details.cost_session_usd, details.cost_today_usd, details.cost_month_usd)
    )
    if not (eco_parts or has_tokens or has_usd) or y + 24 > bottom:
        return

    draw, pal, f = hud.draw, hud.pal, hud.fonts
    hud.divider(y)
    y += 6

    if eco_parts and y + 20 <= bottom:
        draw.rectangle([14, y + 5, 22, y + 13], fill=pal.purple)
        draw_text_clipped(
            draw,
            (28, y),
            " | ".join(eco_parts),
            font=f.sm_bold,
            fill=pal.cyan_label,
            max_width=RIGHT - 28,
        )
        y += 24

    if has_tokens and y + 22 <= bottom:
        draw.text((12, y), "TOK:", font=f.md_bold, fill=pal.bar_green)
        tok_parts: list[str] = []
        if details.tokens_session:
            tok_parts.append(format_compact_tokens(details.tokens_session))
        if details.tokens_today:
            tok_parts.append(f"{format_compact_tokens(details.tokens_today)}/d")
        if details.tokens_month:
            tok_parts.append(f"{format_compact_tokens(details.tokens_month)}/m")
        draw_text_clipped(
            draw, (60, y), " · ".join(tok_parts), font=f.md, fill=pal.text, max_width=RIGHT - 60
        )
        y += 26

    if has_usd and y + 22 <= bottom:
        draw.text((12, y), "USD:", font=f.md_bold, fill=pal.secondary)
        cost_parts: list[str] = []
        if details.cost_session_usd is not None:
            cost_parts.append(fmt_usd(details.cost_session_usd))
        if details.cost_today_usd is not None:
            cost_parts.append(f"{fmt_usd(details.cost_today_usd)}/d")
        if details.cost_month_usd is not None:
            cost_parts.append(f"{fmt_usd(details.cost_month_usd)}/m")
        draw_text_clipped(
            draw,
            (60, y),
            " · ".join(cost_parts),
            font=f.md_bold,
            fill=pal.gold_label,
            max_width=RIGHT - 60,
        )


def _draw_status_line(hud: _Hud, telemetry: SystemTelemetry) -> None:
    """`>> trcc·2f  CPU 37% 58°C · RAM 65%`"""
    draw, pal, f, profile = hud.draw, hud.pal, hud.fonts, hud.profile
    fps = profile.active_fps if hud.is_thinking else profile.idle_fps
    mode_desc = "usb" if profile.output_mode.value == "direct_hardware" else "trcc"
    draw.text((12, 436), ">>", font=f.md_bold, fill=pal.purple)
    left_bot = f"{mode_desc}·{fps}f"
    draw.text((38, 436), left_bot, font=f.md_bold, fill=pal.purple)
    lb_w = int(draw.textlength(left_bot, font=f.md_bold))

    if profile.show_pc_telemetry:
        cpu, ram = cpu_ram_text(telemetry)
        if telemetry.cpu_temp_c is not None:
            right_bot = f"CPU {cpu} {telemetry.cpu_temp_c:.0f}°C · RAM {ram}"
        else:
            right_bot = f"CPU {cpu} · RAM {ram}"
    else:
        right_bot = "(auto hud)"
    draw_text_clipped(
        draw,
        (38 + lb_w + 10, 438),
        right_bot,
        font=f.sm_bold,
        fill=pal.muted,
        max_width=max(10, RIGHT - (38 + lb_w + 10)),
    )
