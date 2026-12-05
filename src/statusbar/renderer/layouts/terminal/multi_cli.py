"""Multi-tool `/status` CLI overview: up to three 114px tool blocks plus prompt and status line.

Each tool block (top at y0 = 40 + idx * 114):

    y0+0   ■ [sprite] [badge] (model)
    y0+27  └ Deliberating... <action>   |   Ready · Reset 2h · detail
    y0+50  5H | [bar] 42% | extra
    y0+76  WK | [bar] 91% | extra       (or a cwd/reset/"monthly plan" meta line)
"""

from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime

from PIL import Image, ImageDraw, ImageFont

from statusbar.collectors.base import format_countdown
from statusbar.models import (
    ActivityState,
    ConnectionState,
    DashboardProfile,
    SystemTelemetry,
    ToolId,
    ToolStatus,
)
from statusbar.renderer.layouts.terminal.formatting import (
    POOL_LABELS,
    WEEKLY_LABELS,
    cpu_ram_text,
    fmt_pct,
)
from statusbar.renderer.layouts.terminal.palette import BADGE_NAMES, TerminalPalette
from statusbar.renderer.layouts.terminal.pixels import (
    draw_pixel_bar,
    draw_pixel_spinner,
    draw_pixel_sprite,
)
from statusbar.renderer.themes import RGB, load_font
from statusbar.renderer.widgets import draw_text_clipped, to_single_line

RIGHT = 468
BLOCK_TOP = 40
BLOCK_STRIDE = 114
BAR_X = 95
BAR_W = 156

Font = ImageFont.FreeTypeFont | ImageFont.ImageFont


@dataclass(frozen=True)
class _Fonts:
    pct: Font
    bold: Font
    reg_bold: Font
    reg: Font
    sm_bold: Font
    xs_bold: Font
    xs: Font

    @classmethod
    def load(cls) -> _Fonts:
        return cls(
            pct=load_font(19, bold=True, mono=True),
            bold=load_font(18, bold=True, mono=True),
            reg_bold=load_font(17, bold=True, mono=True),
            reg=load_font(17, bold=False, mono=True),
            sm_bold=load_font(16, bold=True, mono=True),
            xs_bold=load_font(15, bold=True, mono=True),
            xs=load_font(15, bold=False, mono=True),
        )


@dataclass(frozen=True)
class _Cli:
    draw: ImageDraw.ImageDraw
    pal: TerminalPalette
    fonts: _Fonts
    profile: DashboardProfile
    anim_tick: int
    now: datetime


def render_multi_cli(
    enabled: list[ToolId],
    tools: dict[ToolId, ToolStatus],
    telemetry: SystemTelemetry,
    profile: DashboardProfile,
    anim_tick: int,
    pal: TerminalPalette,
    now: datetime,
) -> Image.Image:
    img = Image.new("RGB", (480, 480), pal.bg)
    cli = _Cli(
        draw=ImageDraw.Draw(img),
        pal=pal,
        fonts=_Fonts.load(),
        profile=profile,
        anim_tick=anim_tick,
        now=now,
    )
    _draw_header(cli)
    statuses = [tools.get(tid) or ToolStatus.default_for(tid) for tid in enabled]
    for idx, (tid, status) in enumerate(zip(enabled, statuses, strict=True)):
        _draw_tool_block(cli, tid, status, BLOCK_TOP + idx * BLOCK_STRIDE)

    any_thinking = any(s.activity == ActivityState.thinking for s in statuses)
    _draw_footer(cli, telemetry, any_thinking=any_thinking)
    return img


def _draw_header(cli: _Cli) -> None:
    """`[> /status]                     TRCC VIEW · HH:MM`"""
    draw, pal, f = cli.draw, cli.pal, cli.fonts
    local_clock = datetime.now().strftime("%H:%M")
    draw.rectangle([12, 6, 132, 34], fill=pal.pill_bg)
    draw.text((18, 11), ">", font=f.sm_bold, fill=pal.muted)
    draw.text((34, 9), "/status", font=f.bold, fill=pal.text)

    mode_tag = "USB 87AD" if cli.profile.output_mode.value == "direct_hardware" else "TRCC VIEW"
    right_hdr = f"{mode_tag} · {local_clock}"
    rh_w = int(draw.textlength(right_hdr, font=f.sm_bold))
    draw.text((RIGHT - rh_w, 11), right_hdr, font=f.sm_bold, fill=pal.muted)


def _dot_color(pal: TerminalPalette, connection: ConnectionState) -> RGB:
    if connection == ConnectionState.online:
        return pal.dot_online
    if connection == ConnectionState.stale:
        return pal.dot_stale
    return pal.dot_offline


def _draw_tool_block(cli: _Cli, tid: ToolId, status: ToolStatus, y0: int) -> None:
    draw, pal, f = cli.draw, cli.pal, cli.fonts
    is_thinking = status.activity == ActivityState.thinking

    # Title row: status dot, sprite, colored badge, (model)
    draw.rectangle([12, y0 + 9, 19, y0 + 16], fill=_dot_color(pal, status.connection))
    badge_bg = pal.badge_bg[tid]
    draw_pixel_sprite(draw, 24, y0 + 4, tid, badge_bg, scale=2)

    badge_label = BADGE_NAMES[tid]
    bw = int(draw.textlength(badge_label, font=f.bold)) + 12
    bx0 = 46
    draw.rectangle([bx0, y0, bx0 + bw, y0 + 24], fill=badge_bg)
    draw.text((bx0 + 6, y0 + 1), badge_label, font=f.bold, fill=pal.badge_fg)

    model_text = f"({to_single_line(status.active_model or status.connection.value)})"
    mx = bx0 + bw + 7
    draw_text_clipped(
        draw,
        (mx, y0 + 2),
        model_text,
        font=f.reg,
        fill=pal.secondary,
        max_width=max(20, RIGHT - mx),
    )

    draw.line([17, y0 + 25, 17, y0 + 39], fill=pal.muted, width=1)
    draw.line([17, y0 + 39, 30, y0 + 39], fill=pal.muted, width=1)

    if is_thinking:
        _draw_thinking_line(cli, status, y0)
    else:
        _draw_state_line(cli, status, y0)

    primary = status.primary_quota
    secondary = status.secondary_quota

    # Bar 1: hourly / rolling short-term quota
    hr_lbl = to_single_line(primary.label if primary else "5H").upper()[:4]
    if hr_lbl in POOL_LABELS:
        hr_lbl = "5H"
    hr_extra: str | None = None
    if status.details.context_used_percent is not None:
        hr_extra = f"Ctx {status.details.context_used_percent:.0f}%"
    elif primary and primary.label.upper() in {"GEM", "CLD", "GPT"}:
        hr_extra = primary.label.upper()
    elif primary and primary.detail_text:
        hr_extra = to_single_line(primary.detail_text)
    _draw_bar_row(
        cli,
        y0 + 50,
        hr_lbl,
        pal.blue_label,
        primary.used_percent if primary else None,
        hr_extra,
        is_thinking=is_thinking,
    )

    # Bar 2: weekly / 7d (or credits). Tools without a weekly pool show a meta line instead,
    # except Claude Code which always has one.
    if secondary is not None or tid == ToolId.claude_code:
        wk_lbl = "WK"
        wk_extra: str | None = None
        if secondary is not None:
            raw_s = to_single_line(secondary.label).upper()
            wk_lbl = "WK" if raw_s in WEEKLY_LABELS else raw_s[:4]
            if cli.profile.show_reset_timers and secondary.resets_at:
                wk_extra = format_countdown(secondary.resets_at, now=cli.now)
            elif secondary.detail_text:
                wk_extra = to_single_line(secondary.detail_text)
        _draw_bar_row(
            cli,
            y0 + 76,
            wk_lbl,
            pal.cyan_label,
            secondary.used_percent if secondary else None,
            wk_extra,
            is_thinking=is_thinking,
        )
    else:
        meta_parts: list[str] = []
        if status.details.cwd_name:
            meta_parts.append(to_single_line(status.details.cwd_name))
        if cli.profile.show_reset_timers and primary and primary.resets_at:
            meta_parts.append(f"Reset {format_countdown(primary.resets_at, now=cli.now)}")
        meta_parts.append("monthly plan")
        draw_text_clipped(
            draw,
            (32, y0 + 78),
            " · ".join(meta_parts),
            font=f.xs,
            fill=pal.muted,
            max_width=RIGHT - 32,
        )


def _draw_thinking_line(cli: _Cli, status: ToolStatus, y0: int) -> None:
    draw, pal, f = cli.draw, cli.pal, cli.fonts
    draw_pixel_spinner(draw, 35, y0 + 32, cli.anim_tick, pal.coral, scale=2)
    think_txt = f"Deliberating{'.' * ((cli.anim_tick % 3) + 1)}"
    draw.text((52, y0 + 27), think_txt, font=f.reg_bold, fill=pal.coral)
    hint_x = 52 + int(draw.textlength(think_txt, font=f.reg_bold)) + 8
    draw_text_clipped(
        draw,
        (hint_x, y0 + 29),
        status.details.current_action or "(active)",
        font=f.xs,
        fill=pal.muted,
        max_width=max(10, RIGHT - hint_x),
    )


def _draw_state_line(cli: _Cli, status: ToolStatus, y0: int) -> None:
    """`Ready · Reset 2h 13m · detail`, or the error when offline without cached quota."""
    primary = status.primary_quota
    has_cached = primary is not None and primary.used_percent is not None
    parts: list[str] = []
    if (
        status.connection in {ConnectionState.offline, ConnectionState.unconfigured}
        and not has_cached
    ):
        parts.append(status.error_message or status.connection.value)
    else:
        if status.connection == ConnectionState.online:
            parts.append("Ready")
        elif status.connection == ConnectionState.stale:
            parts.append("Cached")
        else:
            parts.append(status.connection.value)
        if cli.profile.show_reset_timers and primary and primary.resets_at:
            parts.append(f"Reset {format_countdown(primary.resets_at, now=cli.now)}")
        if primary and primary.detail_text:
            parts.append(primary.detail_text)
    draw_text_clipped(
        cli.draw,
        (35, y0 + 28),
        to_single_line(" · ".join(parts)),
        font=cli.fonts.sm_bold,
        fill=cli.pal.secondary,
        max_width=RIGHT - 35,
    )


def _draw_bar_row(
    cli: _Cli,
    y: int,
    label: str,
    label_color: RGB,
    value: float | None,
    extra: str | None,
    *,
    is_thinking: bool,
) -> None:
    """`5H | [██████░░░░] 42% | extra` with its text baseline at ``y``."""
    draw, pal, f = cli.draw, cli.pal, cli.fonts
    draw.text((32, y), label, font=f.reg_bold, fill=label_color)
    draw.text((72, y), "|", font=f.reg, fill=pal.muted)
    draw.text((83, y), "[", font=f.reg_bold, fill=pal.text)
    fill_col, _ = draw_pixel_bar(
        draw,
        BAR_X,
        y + 3,
        BAR_W,
        14,
        value,
        is_thinking=is_thinking,
        anim_tick=cli.anim_tick,
        pal=pal,
    )
    draw.text((BAR_X + BAR_W + 2, y), "]", font=f.reg_bold, fill=pal.text)

    pct_str = fmt_pct(value)
    pct_x = BAR_X + BAR_W + 14
    draw.text(
        (pct_x, y - 2), pct_str, font=f.pct, fill=fill_col if value is not None else pal.muted
    )
    if extra:
        ex_x = pct_x + int(draw.textlength(pct_str, font=f.pct)) + 6
        draw_text_clipped(
            draw,
            (ex_x, y + 2),
            f"| {extra}",
            font=f.xs_bold,
            fill=pal.secondary,
            max_width=max(10, RIGHT - ex_x),
        )


def _draw_footer(cli: _Cli, telemetry: SystemTelemetry, *, any_thinking: bool) -> None:
    """Prompt row with blinking cursor + telemetry, then `>> trcc view · N fps (pixel cli)`."""
    draw, pal, f, profile = cli.draw, cli.pal, cli.fonts, cli.profile
    draw.line([12, 382, RIGHT, 382], fill=pal.divider, width=1)

    draw.text((12, 390), ">", font=f.bold, fill=pal.muted)
    if (not any_thinking) or (cli.anim_tick % 2 == 0):
        draw.rectangle([30, 391, 40, 411], fill=pal.text)
    else:
        draw.rectangle([30, 391, 40, 411], outline=pal.secondary, width=1)

    if profile.show_pc_telemetry:
        cpu, ram = cpu_ram_text(telemetry)
        t_parts = [f"CPU {cpu}", f"RAM {ram}"]
        if telemetry.cpu_temp_c is not None:
            t_parts[0] = f"CPU {cpu} {telemetry.cpu_temp_c:.0f}°C"
        if telemetry.gpu_temp_c is not None:
            t_parts.append(f"GPU {telemetry.gpu_temp_c:.0f}°C")
        prompt_info = " · ".join(t_parts)
    else:
        prompt_info = "statusline ready"
    draw_text_clipped(
        draw, (51, 391), prompt_info, font=f.reg, fill=pal.secondary, max_width=RIGHT - 51
    )

    draw.line([12, 422, RIGHT, 422], fill=pal.divider, width=1)

    fps = profile.active_fps if any_thinking else profile.idle_fps
    mode_desc = "direct usb" if profile.output_mode.value == "direct_hardware" else "trcc view"
    draw.text((12, 432), ">>", font=f.bold, fill=pal.purple)
    left_bot = f"{mode_desc} · {fps} fps"
    draw.text((38, 432), left_bot, font=f.bold, fill=pal.purple)
    lb_x = 38 + int(draw.textlength(left_bot, font=f.bold)) + 8
    draw_text_clipped(
        draw,
        (lb_x, 434),
        "(pixel cli)",
        font=f.sm_bold,
        fill=pal.muted,
        max_width=max(10, RIGHT - lb_x),
    )
