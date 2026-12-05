"""Visual parity check: render the same scenarios with Python and Rust and compare pixels.

Usage (repo root):  uv run python scripts/render_parity.py [--out DIR] [--max-diff PCT]

Both sides render at the same frozen instant. Fonts are rasterized differently (Pillow
hints glyph outlines, ab_glyph does not), so frames cannot be pixel-identical; layout,
sizes, clipping and colors must match. A scenario fails when more than --max-diff percent
of its pixels differ by more than 40 levels. Side-by-side PNGs (Python | Rust | diff) are
written to <out>/side for visual review.
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
import tempfile
from datetime import UTC, datetime, timedelta
from pathlib import Path

from PIL import Image, ImageChops

FIXED_AWARE = datetime(2026, 11, 30, 15, 7, 42, tzinfo=UTC)
DIFF_LEVEL = 40
# Sparkline bars of the terminal single-tool HUD (x0, y0, x1, y1), no text inside.
BAND_REGION = (44, 386, 353, 419)


class _FrozenDatetime(datetime):
    @classmethod
    def now(cls, tz=None):  # type: ignore[override]
        return FIXED_AWARE if tz is not None else FIXED_AWARE.astimezone().replace(tzinfo=None)


def _freeze_python_clock() -> None:
    import statusbar.renderer.canvas  # noqa: F401  (load every layout module first)

    for name, mod in list(sys.modules.items()):
        if name.startswith("statusbar.renderer.layouts") and hasattr(mod, "datetime"):
            mod.datetime = _FrozenDatetime


# Scenarios rendered at another animation frame (default 1).
ANIM_TICKS = {"claude_think_typing": 3}
BUSY_HOUR = [0, 0, 2000, 0, 0, 15000, 40000, 9000, 0, 0, 120000, 30000]


def _tool_scenarios() -> dict[str, dict]:
    from statusbar.models import (
        ActivityState,
        ConnectionState,
        QuotaWindow,
        ToolDetails,
        ToolId,
        ToolStatus,
    )

    now = FIXED_AWARE

    def q(label, pct, *, reset=True, detail=None):
        return QuotaWindow(
            label=label,
            used_percent=pct,
            resets_at=(now + timedelta(hours=2, minutes=13)) if reset else None,
            detail_text=detail,
        )

    def st(tid, **kw):
        return ToolStatus.default_for(tid).model_copy(update=kw)

    rich = ToolDetails(
        cli_version="1.12.3",
        context_used_percent=67.4,
        context_tokens_text="134k/200k",
        cwd_name="statusbar",
        git_branch="001-thermalright-ai-panel",
        git_modified=5,
        current_action="Editing engine.py",
        last_activity_at=now - timedelta(seconds=42),
        plugins_count=3,
        skills_count=12,
        agents_count=0,
        mcps_count=4,
        hooks_count=6,
        tokens_session=1_234_567,
        tokens_today=9_870_000,
        cost_session_usd=1.5,
        cost_today_usd=12.75,
        activity_buckets=BUSY_HOUR,
        cost_last_hour_usd=4.1,
    )
    return {
        "all_default": {tid: ToolStatus.default_for(tid) for tid in ToolId},
        "claude_think_rich": {
            ToolId.claude_code: st(
                ToolId.claude_code,
                connection=ConnectionState.online,
                activity=ActivityState.thinking,
                activity_since=now - timedelta(seconds=17),
                active_model="Claude Opus 5.5 (1M context window very long name)",
                primary_quota=q("5H", 42.0),
                secondary_quota=q("7D", 91.0),
                source_mode="hook",
                details=rich,
            ),
            ToolId.cursor: st(
                ToolId.cursor,
                connection=ConnectionState.stale,
                primary_quota=q("MO", 77.0, detail="412/500 req"),
                error_message="Session expired (401)",
            ),
            ToolId.antigravity: st(ToolId.antigravity, connection=ConnectionState.offline),
        },
        "two_thinking_mixed": {
            ToolId.claude_code: st(
                ToolId.claude_code,
                connection=ConnectionState.online,
                activity=ActivityState.thinking,
                primary_quota=q("CLD", 12.0),
                secondary_quota=q("CRD", 55.0, detail="$4.20 left"),
            ),
            ToolId.cursor: st(
                ToolId.cursor,
                connection=ConnectionState.online,
                activity=ActivityState.thinking,
                active_model="gpt-6",
                primary_quota=q("GPT", 99.9, reset=False, detail="burst"),
                details=ToolDetails(current_action="Running tests", cwd_name="web"),
            ),
            ToolId.antigravity: st(
                ToolId.antigravity,
                connection=ConnectionState.stale,
                primary_quota=q("POOL", None),
                secondary_quota=q("WEEKLY", 3.0, reset=False, detail="fresh"),
            ),
        },
        "claude_think_typing": {
            ToolId.claude_code: st(
                ToolId.claude_code,
                connection=ConnectionState.online,
                activity=ActivityState.thinking,
                activity_since=now - timedelta(seconds=3),
                primary_quota=q("5H", 64.0),
                secondary_quota=q("7D", 30.0),
                details=rich.model_copy(
                    update={
                        "current_action": "Bash: cargo test --release",
                        "last_activity_at": now - timedelta(milliseconds=200),
                    }
                ),
            ),
        },
        "idle_quiet_hour": {
            ToolId.claude_code: st(
                ToolId.claude_code,
                connection=ConnectionState.online,
                primary_quota=q("5H", 20.0),
                details=ToolDetails(activity_buckets=[0] * 12, cost_last_hour_usd=0.0),
            ),
        },
        "idle_online_cached": {
            ToolId.claude_code: st(
                ToolId.claude_code,
                connection=ConnectionState.stale,
                primary_quota=q("5H", 0.5),
                secondary_quota=q("XYZW", 80.0, reset=False, detail="custom"),
                details=ToolDetails(
                    tokens_session=5, activity_buckets=BUSY_HOUR, cost_last_hour_usd=4.1
                ),
            ),
            ToolId.cursor: st(
                ToolId.cursor,
                connection=ConnectionState.online,
                primary_quota=q("MONTHLY", 60.0, detail="300/500"),
                details=ToolDetails(cost_month_usd=20.0, context_used_percent=95.0),
            ),
            ToolId.antigravity: st(
                ToolId.antigravity,
                connection=ConnectionState.unconfigured,
                error_message="Antigravity LS not running",
            ),
        },
    }


def render_python(out: Path) -> list[dict]:
    from statusbar.models import (
        DashboardProfile,
        LayoutMode,
        OutputMode,
        SystemTelemetry,
        TerminalViewMode,
        ThemeMode,
    )
    from statusbar.renderer.canvas import CanvasRenderer

    _freeze_python_clock()
    telemetry = SystemTelemetry(
        cpu_percent=37.2, ram_percent=64.9, cpu_temp_c=58.0, gpu_temp_c=61.0
    )
    renderer = CanvasRenderer()
    (out / "py").mkdir(parents=True, exist_ok=True)
    scenarios = []
    variants = [(LayoutMode.terminal, v) for v in (TerminalViewMode.auto, TerminalViewMode.multi)]
    variants += [(m, TerminalViewMode.auto) for m in (
        LayoutMode.overview, LayoutMode.focus, LayoutMode.hybrid
    )]
    for sname, tools in _tool_scenarios().items():
        for theme in (ThemeMode.dark, ThemeMode.white):
            for layout, view in variants:
                profile = DashboardProfile(
                    layout=layout,
                    theme=theme,
                    terminal_view=view,
                    show_terminal_quote=(sname == "idle_online_cached"),
                    output_mode=(
                        OutputMode.direct_hardware
                        if sname == "two_thinking_mixed"
                        else OutputMode.trcc_coexist
                    ),
                    show_pc_telemetry=(sname != "all_default" or theme == ThemeMode.dark),
                )
                suffix = view.value if layout == LayoutMode.terminal else layout.value
                name = f"{sname}__{theme.value}__{suffix}"
                tick = ANIM_TICKS.get(sname, 1)
                renderer.render(tools, telemetry, profile, anim_tick=tick).save(
                    out / "py" / f"{name}.png"
                )
                scenarios.append(
                    {
                        "name": name,
                        "now": FIXED_AWARE.isoformat().replace("+00:00", "Z"),
                        "anim_tick": tick,
                        "profile": profile.model_dump(mode="json"),
                        "tools": {k.value: v.model_dump(mode="json") for k, v in tools.items()},
                        "telemetry": telemetry.model_dump(mode="json"),
                    }
                )
    return scenarios


def compare(out: Path) -> list[tuple[float, str]]:
    (out / "side").mkdir(exist_ok=True)
    rows = []
    for py_png in sorted((out / "py").glob("*.png")):
        a = Image.open(py_png).convert("RGB")
        b = Image.open(out / "rs" / py_png.name).convert("RGB")
        mask = ImageChops.difference(a, b).convert("L").point(
            lambda v: 255 if v > DIFF_LEVEL else 0
        )
        pct = 100.0 * mask.histogram()[255] / (a.width * a.height)
        black = Image.new("L", a.size, 0)
        side = Image.new("RGB", (a.width * 3 + 20, a.height), (128, 128, 128))
        side.paste(a, (0, 0))
        side.paste(b, (a.width + 10, 0))
        side.paste(Image.merge("RGB", (mask, black, black)), (2 * a.width + 20, 0))
        side.save(out / "side" / py_png.name)
        rows.append((pct, py_png.stem))
        if py_png.stem.endswith(("__auto", "__multi")):
            # The terminal activity band holds no text, so it must match almost exactly:
            # a missing or misplaced sparkline is ~1% of the frame and would hide in `pct`.
            band = mask.crop(BAND_REGION)
            band_pct = 100.0 * band.histogram()[255] / (band.width * band.height)
            rows.append((band_pct, f"{py_png.stem} [band]"))
    return sorted(rows, reverse=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, default=None)
    parser.add_argument("--max-diff", type=float, default=1.5)
    args = parser.parse_args()
    out = args.out or Path(tempfile.mkdtemp(prefix="render_parity_"))
    out.mkdir(parents=True, exist_ok=True)

    scenarios = render_python(out)
    (out / "scenarios.json").write_text(json.dumps(scenarios), encoding="utf-8")
    subprocess.run(
        [
            "cargo", "run", "--quiet", "--release", "--example", "render_scenarios", "--",
            str(out / "scenarios.json"), str(out / "rs"),
        ],
        check=True,
    )

    rows = compare(out)
    failed = [(pct, name) for pct, name in rows if pct > args.max_diff]
    for pct, name in rows:
        print(f"{'FAIL' if pct > args.max_diff else 'ok  '} {pct:5.2f}%  {name}")
    print(f"side-by-side images: {out / 'side'}")
    if failed:
        print(f"{len(failed)} scenario(s) differ by more than {args.max_diff}%", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
