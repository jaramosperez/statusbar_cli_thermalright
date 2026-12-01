"""Text formatting helpers for Terminal layout rows (quota labels, money, telemetry)."""

from __future__ import annotations

from datetime import datetime

from statusbar.collectors.base import format_countdown
from statusbar.models import QuotaWindow, SystemTelemetry
from statusbar.renderer.widgets import to_single_line

# Short-term pool labels that are displayed under the generic "5H" row.
POOL_LABELS = frozenset({"GEM", "CLD", "GPT", "POOL"})
WEEKLY_LABELS = frozenset({"7D", "WK", "WEEK", "WEEKLY"})


def fmt_usd(val: float | None) -> str:
    if val is None:
        return "$--"
    return f"${val:.2f}"


def fmt_pct(val: float | None) -> str:
    return f"{val:.0f}%" if val is not None else "--%"


def cpu_ram_text(telemetry: SystemTelemetry) -> tuple[str, str]:
    cpu = f"{telemetry.cpu_percent:.0f}%" if telemetry.cpu_percent is not None else "--"
    ram = f"{telemetry.ram_percent:.0f}%" if telemetry.ram_percent is not None else "--"
    return cpu, ram


def hourly_label_and_text(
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
    parts = [fmt_pct(pct)]
    if show_reset_timers and primary.resets_at:
        parts.append(format_countdown(primary.resets_at, now=now))
    if raw_lbl in POOL_LABELS:
        parts.append(f"({raw_lbl})")
    elif raw_lbl != "5H" and primary.detail_text:
        parts.append(to_single_line(primary.detail_text))

    bar_lbl = "5H:" if raw_lbl == "5H" or raw_lbl in POOL_LABELS else f"{raw_lbl[:4]}:"
    return bar_lbl, " · ".join(parts), pct


def weekly_label_and_text(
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
    parts = [fmt_pct(pct)]
    if raw_lbl in WEEKLY_LABELS:
        if show_reset_timers and secondary.resets_at:
            parts.append(format_countdown(secondary.resets_at, now=now))
        return "WK:", " · ".join(parts), pct
    if raw_lbl == "CRD":
        if secondary.detail_text:
            parts.append(to_single_line(secondary.detail_text))
        return "CRD:", " · ".join(parts), pct
    if show_reset_timers and secondary.resets_at:
        parts.append(format_countdown(secondary.resets_at, now=now))
    elif secondary.detail_text:
        parts.append(to_single_line(secondary.detail_text))
    return f"{raw_lbl[:4]}:", " · ".join(parts), pct


def typed_prefix(text: str, last_activity_at: datetime | None, now: datetime) -> str:
    """Typewriter effect: 2 chars + 30 chars/s since the action started (full text when
    the start is unknown or in the future)."""
    if last_activity_at is None:
        return text
    secs = (now - last_activity_at).total_seconds()
    if secs < 0:
        return text
    return text[: min(len(text), int(2 + 30 * secs))]
