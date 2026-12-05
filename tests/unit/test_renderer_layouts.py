"""Unit tests for 480x480 Pillow layouts, brand icons, themes, and animations."""

from __future__ import annotations

from datetime import UTC, datetime, timedelta

from statusbar.models import (
    ActivityState,
    ConnectionState,
    DashboardProfile,
    LayoutMode,
    QuotaWindow,
    SystemTelemetry,
    ThemeMode,
    ToolId,
    ToolStatus,
)
from statusbar.renderer.canvas import CanvasRenderer


def _sample_tools(*, claude_thinking: bool = False) -> dict[ToolId, ToolStatus]:
    now = datetime.now(UTC)
    return {
        ToolId.claude_code: ToolStatus(
            tool_id=ToolId.claude_code,
            display_name="Claude Code",
            icon_key="claude_code",
            connection=ConnectionState.online,
            activity=ActivityState.thinking if claude_thinking else ActivityState.idle,
            activity_since=now if claude_thinking else None,
            active_model="Claude Sonnet 4",
            primary_quota=QuotaWindow(
                label="5h",
                used_percent=42.0,
                resets_at=now + timedelta(hours=2),
                detail_text="$0.95",
            ),
            secondary_quota=QuotaWindow(label="7d", used_percent=18.0, detail_text="Ctx 30%"),
            source_mode="hook",
        ),
        ToolId.cursor: ToolStatus(
            tool_id=ToolId.cursor,
            display_name="Cursor",
            icon_key="cursor",
            connection=ConnectionState.stale,
            activity=ActivityState.idle,
            primary_quota=QuotaWindow(label="Pro", used_percent=78.0, detail_text="390/500"),
            source_mode="local_db",
        ),
        ToolId.antigravity: ToolStatus(
            tool_id=ToolId.antigravity,
            display_name="Antigravity",
            icon_key="antigravity",
            connection=ConnectionState.offline,
            activity=ActivityState.idle,
            error_message="Antigravity LS not running",
            source_mode="local_rpc",
        ),
    }


def test_overview_renders_exact_480x480_rgb_in_white_and_dark() -> None:
    renderer = CanvasRenderer()
    tools = _sample_tools()
    telemetry = SystemTelemetry()

    white_img = renderer.render(
        tools,
        telemetry,
        DashboardProfile(theme=ThemeMode.white),
        anim_tick=0,
    )
    dark_img = renderer.render(
        tools,
        telemetry,
        DashboardProfile(theme=ThemeMode.dark),
        anim_tick=0,
    )

    assert white_img.size == (480, 480)
    assert white_img.mode == "RGB"
    assert dark_img.size == (480, 480)
    assert dark_img.mode == "RGB"
    assert white_img.tobytes() != dark_img.tobytes()


def test_thinking_dots_animate_across_ticks() -> None:
    renderer = CanvasRenderer()
    tools = _sample_tools(claude_thinking=True)
    telemetry = SystemTelemetry()
    profile = DashboardProfile(theme=ThemeMode.white)

    f0 = renderer.render(tools, telemetry, profile, anim_tick=0)
    f1 = renderer.render(tools, telemetry, profile, anim_tick=1)
    f2 = renderer.render(tools, telemetry, profile, anim_tick=2)

    assert f0.tobytes() != f1.tobytes()
    assert f1.tobytes() != f2.tobytes()


def test_focus_hybrid_and_theme_luminance_contrast() -> None:
    renderer = CanvasRenderer()
    tools = _sample_tools(claude_thinking=True)
    telemetry_missing = SystemTelemetry(available=True, cpu_percent=23.0, ram_percent=54.0)

    for layout in (LayoutMode.focus, LayoutMode.hybrid):
        white = renderer.render(
            tools,
            telemetry_missing,
            DashboardProfile(layout=layout, theme=ThemeMode.white),
            anim_tick=1,
        )
        dark = renderer.render(
            tools,
            telemetry_missing,
            DashboardProfile(layout=layout, theme=ThemeMode.dark),
            anim_tick=1,
        )
        assert white.size == (480, 480)
        assert dark.size == (480, 480)

        white_lum = sum(white.convert("L").tobytes()) / (480 * 480)
        dark_lum = sum(dark.convert("L").tobytes()) / (480 * 480)
        assert white_lum > 180
        assert dark_lum < 60


def test_multiline_strings_do_not_crash_renderer() -> None:
    from statusbar.collectors.base import truncate_text

    assert truncate_text("line1\nline2\r\nline3", 80) == "line1 line2 line3"

    renderer = CanvasRenderer()
    tools = _sample_tools(claude_thinking=True)
    tools[ToolId.cursor] = tools[ToolId.cursor].model_copy(
        update={
            "connection": ConnectionState.offline,
            "active_model": "Model\nWith\nNewlines",
            "error_message": "Client error '401 Unauthorized'\nFor more information check: https://x",
            "primary_quota": QuotaWindow(
                label="Pro\nPlan",
                used_percent=50.0,
                detail_text="100/500\nreqs",
            ),
            "secondary_quota": QuotaWindow(label="7d\nPool", used_percent=20.0),
        }
    )
    telemetry = SystemTelemetry(available=True, cpu_percent=12.0, ram_percent=40.0)
    for layout in (LayoutMode.terminal, LayoutMode.overview, LayoutMode.focus, LayoutMode.hybrid):
        img = renderer.render(tools, telemetry, DashboardProfile(layout=layout), anim_tick=1)
        assert img.size == (480, 480)
        assert img.mode == "RGB"


def test_terminal_cli_layout_themes_and_animation() -> None:
    renderer = CanvasRenderer()
    tools = _sample_tools(claude_thinking=True)
    telemetry = SystemTelemetry(
        available=True,
        cpu_percent=24.0,
        cpu_temp_c=52.0,
        gpu_temp_c=45.0,
        ram_percent=48.0,
    )

    dark0 = renderer.render(
        tools,
        telemetry,
        DashboardProfile(layout=LayoutMode.terminal, theme=ThemeMode.dark),
        anim_tick=0,
    )
    dark1 = renderer.render(
        tools,
        telemetry,
        DashboardProfile(layout=LayoutMode.terminal, theme=ThemeMode.dark),
        anim_tick=1,
    )
    white0 = renderer.render(
        tools,
        telemetry,
        DashboardProfile(layout=LayoutMode.terminal, theme=ThemeMode.white),
        anim_tick=0,
    )

    assert dark0.size == (480, 480)
    assert white0.size == (480, 480)
    assert dark0.tobytes() != dark1.tobytes()
    assert sum(dark0.convert("L").tobytes()) / (480 * 480) < 60
    assert sum(white0.convert("L").tobytes()) / (480 * 480) > 180


def test_auto_adaptive_single_focus_and_deep_hud() -> None:
    from statusbar.collectors.simulator import StateSimulator
    from statusbar.models import SimulationPreset, SimulationState, TerminalViewMode
    from statusbar.renderer.layouts.terminal import select_single_focus_tool

    now = datetime.now(UTC)
    enabled = [ToolId.claude_code, ToolId.cursor, ToolId.antigravity]

    # 1. Single thinking tool -> expands to Deep HUD in auto mode
    sim_one = StateSimulator().apply(
        {t: ToolStatus.default_for(t) for t in ToolId},
        SimulationState(enabled=True, preset=SimulationPreset.claude_thinking),
    )
    assert (
        select_single_focus_tool(
            enabled, sim_one, DashboardProfile(terminal_view=TerminalViewMode.auto), now
        )
        == ToolId.claude_code
    )
    assert (
        select_single_focus_tool(
            enabled, sim_one, DashboardProfile(terminal_view=TerminalViewMode.multi), now
        )
        is None
    )

    # 2. Multiple thinking tools -> switches back to 3-tool view
    sim_all = StateSimulator().apply(
        {t: ToolStatus.default_for(t) for t in ToolId},
        SimulationState(enabled=True, preset=SimulationPreset.all_thinking),
    )
    assert (
        select_single_focus_tool(
            enabled, sim_all, DashboardProfile(terminal_view=TerminalViewMode.auto), now
        )
        is None
    )
    assert (
        select_single_focus_tool(
            enabled, sim_all, DashboardProfile(terminal_view=TerminalViewMode.detail), now
        )
        == ToolId.claude_code
    )

    # 3. Cooldown keeps Deep HUD briefly after finishing thinking
    finished = dict(sim_one)
    finished[ToolId.claude_code] = finished[ToolId.claude_code].model_copy(
        update={
            "activity": ActivityState.idle,
            "details": finished[ToolId.claude_code].details.model_copy(
                update={"last_activity_at": now - timedelta(seconds=5)}
            ),
        }
    )
    assert (
        select_single_focus_tool(
            enabled,
            finished,
            DashboardProfile(terminal_view=TerminalViewMode.auto, single_focus_cooldown_sec=25),
            now,
        )
        == ToolId.claude_code
    )

    # 4. Single online tool (others offline) -> Deep HUD automatically
    only_one = _sample_tools()
    only_one[ToolId.cursor] = only_one[ToolId.cursor].model_copy(
        update={"connection": ConnectionState.offline}
    )
    assert (
        select_single_focus_tool(
            enabled,
            only_one,
            DashboardProfile(terminal_view=TerminalViewMode.auto, single_focus_cooldown_sec=0),
            now,
        )
        == ToolId.claude_code
    )

    # 5. Deep HUD renders cleanly in Dark & White with/without quote
    renderer = CanvasRenderer()
    telem = SystemTelemetry(available=True, cpu_percent=22.0, cpu_temp_c=50.0, ram_percent=45.0)
    img_dark = renderer.render(
        sim_one,
        telem,
        DashboardProfile(layout=LayoutMode.terminal, theme=ThemeMode.dark),
        anim_tick=1,
    )
    img_white_quote = renderer.render(
        finished,
        telem,
        DashboardProfile(
            layout=LayoutMode.terminal,
            theme=ThemeMode.white,
            show_terminal_quote=True,
        ),
        anim_tick=0,
    )
    assert img_dark.size == (480, 480)
    assert img_white_quote.size == (480, 480)
    assert sum(img_dark.convert("L").tobytes()) / (480 * 480) < 60
    assert sum(img_white_quote.convert("L").tobytes()) / (480 * 480) > 180

    # 6. AGY Deep HUD with Credits fallback (CRD:) & live context renders cleanly
    from statusbar.models import ToolDetails

    agy_tools = {
        ToolId.claude_code: ToolStatus.default_for(ToolId.claude_code),
        ToolId.cursor: ToolStatus.default_for(ToolId.cursor),
        ToolId.antigravity: ToolStatus(
            tool_id=ToolId.antigravity,
            display_name="Antigravity",
            icon_key="antigravity",
            connection=ConnectionState.online,
            activity=ActivityState.thinking,
            activity_since=now - timedelta(seconds=8),
            active_model="Gemini 4 Neon (High)",
            primary_quota=QuotaWindow(
                label="GEM",
                used_percent=44.7,
                resets_at=now + timedelta(hours=3, minutes=30),
            ),
            secondary_quota=QuotaWindow(label="CRD", used_percent=99.0, detail_text="500 left"),
            source_mode="local_rpc",
            details=ToolDetails(
                cli_version="1.12.0",
                context_used_percent=7.3,
                context_tokens_text="73.0K/1M",
                cwd_name="statusbar",
                git_branch="001-thermalright-ai-panel",
                git_modified=3,
                current_action="Tool: edit_file",
                plugins_count=1,
                skills_count=33,
                agents_count=0,
                mcps_count=1,
                hooks_count=3,
                tokens_session=1_800_000,
                tokens_today=2_400_000,
                tokens_month=9_100_000,
            ),
        ),
    }
    agy_dark = renderer.render(
        agy_tools,
        telem,
        DashboardProfile(layout=LayoutMode.terminal, theme=ThemeMode.dark),
        anim_tick=1,
    )
    agy_white = renderer.render(
        agy_tools,
        telem,
        DashboardProfile(layout=LayoutMode.terminal, theme=ThemeMode.white),
        anim_tick=1,
    )
    assert agy_dark.size == (480, 480)
    assert agy_white.size == (480, 480)
    assert sum(agy_dark.convert("L").tobytes()) / (480 * 480) < 60
    assert sum(agy_white.convert("L").tobytes()) / (480 * 480) > 180

    # 7. Claude Code dual hourly (5h) + weekly (7d) bars render cleanly in dark & white
    claude_dual_dark = renderer.render(
        sim_one,
        telem,
        DashboardProfile(
            layout=LayoutMode.terminal,
            theme=ThemeMode.dark,
            terminal_view=TerminalViewMode.detail,
        ),
        anim_tick=1,
    )
    claude_dual_white = renderer.render(
        sim_one,
        telem,
        DashboardProfile(
            layout=LayoutMode.terminal,
            theme=ThemeMode.white,
            terminal_view=TerminalViewMode.detail,
        ),
        anim_tick=1,
    )
    assert claude_dual_dark.size == (480, 480)
    assert claude_dual_white.size == (480, 480)
    assert sum(claude_dual_dark.convert("L").tobytes()) / (480 * 480) < 60
    assert sum(claude_dual_white.convert("L").tobytes()) / (480 * 480) > 180

    # 8. Clean Deep HUD omits missing PWD/Context/USD and Multi CLI shows cached/stale gracefully
    minimal_tools = {
        ToolId.claude_code: ToolStatus(
            tool_id=ToolId.claude_code,
            display_name="Claude Code",
            icon_key="claude_code",
            connection=ConnectionState.stale,
            active_model="Claude Opus 5.5",
            primary_quota=QuotaWindow(label="5h", used_percent=21.0),
            secondary_quota=QuotaWindow(label="7d", used_percent=9.0),
            source_mode="oauth",
        ),
        ToolId.cursor: ToolStatus(
            tool_id=ToolId.cursor,
            display_name="Cursor",
            icon_key="cursor",
            connection=ConnectionState.stale,
            primary_quota=QuotaWindow(label="Pro", used_percent=40.0, detail_text="200/500"),
            source_mode="local_db",
        ),
        ToolId.antigravity: ToolStatus(
            tool_id=ToolId.antigravity,
            display_name="Antigravity",
            icon_key="antigravity",
            connection=ConnectionState.online,
            active_model="Gemini 4 Neon (High)",
            primary_quota=QuotaWindow(label="GEM", used_percent=45.0),
            secondary_quota=QuotaWindow(label="CRD", used_percent=99.0, detail_text="500 left"),
            source_mode="local_rpc",
        ),
    }
    clean_multi = renderer.render(
        minimal_tools,
        telem,
        DashboardProfile(layout=LayoutMode.terminal, terminal_view=TerminalViewMode.multi),
        anim_tick=0,
    )
    clean_agy_hud = renderer.render(
        minimal_tools,
        telem,
        DashboardProfile(layout=LayoutMode.terminal, terminal_view=TerminalViewMode.detail),
        anim_tick=0,
    )
    assert clean_multi.size == (480, 480)
    assert clean_agy_hud.size == (480, 480)


def test_activity_band_only_drawn_when_buckets_exist() -> None:
    from statusbar.models import TerminalViewMode, ToolDetails

    renderer = CanvasRenderer()
    profile = DashboardProfile(
        layout=LayoutMode.terminal,
        terminal_view=TerminalViewMode.detail,
        enabled_tools=[ToolId.claude_code],
        theme=ThemeMode.dark,
    )
    telemetry = SystemTelemetry()
    base = _sample_tools()

    def render(details: ToolDetails):
        tools = dict(base)
        tools[ToolId.claude_code] = base[ToolId.claude_code].model_copy(update={"details": details})
        return renderer.render(tools, telemetry, profile, anim_tick=0)

    band_box = (44, 386, 352, 419)
    no_band = render(ToolDetails()).crop(band_box)
    bg = no_band.getpixel((0, 0))
    assert all(px == bg for px in no_band.getdata())

    quiet = render(ToolDetails(activity_buckets=[0] * 12, cost_last_hour_usd=0.0)).crop(band_box)
    busy = render(
        ToolDetails(activity_buckets=[0] * 10 + [500, 2000], cost_last_hour_usd=1.5)
    ).crop(band_box)
    assert list(quiet.getdata()) != list(no_band.getdata())  # baseline drawn
    assert list(busy.getdata()) != list(quiet.getdata())  # bars drawn


def test_typed_prefix() -> None:
    from statusbar.renderer.layouts.terminal.formatting import typed_prefix

    now = datetime(2026, 11, 30, 15, 7, 42, tzinfo=UTC)
    text = "Bash: cargo test"  # 16 chars
    assert typed_prefix(text, None, now) == text
    assert typed_prefix(text, now - timedelta(seconds=0.1), now) == "Bash:"
    assert typed_prefix(text, now - timedelta(seconds=10), now) == text
    assert typed_prefix(text, now + timedelta(seconds=5), now) == text  # clock skew
    assert typed_prefix("ñandú✓ok", now, now) == "ña"  # counts chars, not bytes


def test_quota_bar_fill_is_a_green_amber_red_gradient() -> None:
    from PIL import Image, ImageDraw

    from statusbar.renderer.layouts.terminal.palette import DARK_CLI as pal
    from statusbar.renderer.layouts.terminal.pixels import draw_pixel_bar, gradient_color

    w = 400
    assert gradient_color(0, w, pal) == pal.bar_green
    assert gradient_color(199, w, pal) == pal.bar_green  # < 50%
    assert gradient_color(300, w, pal) == pal.bar_amber  # 75%
    assert gradient_color(360, w, pal) == pal.bar_red  # 90%
    assert gradient_color(399, w, pal) == pal.bar_red
    mid = gradient_color(250, w, pal)  # 62.5%: halfway green -> amber
    assert mid == tuple((g + a) // 2 for g, a in zip(pal.bar_green, pal.bar_amber, strict=True))

    img = Image.new("RGB", (w, 10), pal.bg)
    fill, _ = draw_pixel_bar(
        ImageDraw.Draw(img), 0, 0, w, 10, 95.0, is_thinking=False, anim_tick=0, pal=pal
    )
    assert fill == pal.bar_red  # label color stays stepwise
    assert img.getpixel((0, 5)) == pal.bar_green
    assert img.getpixel((370, 5)) == pal.bar_red
