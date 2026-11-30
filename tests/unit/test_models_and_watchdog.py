"""Foundational unit tests for models, profile persistence, countdowns, and watchdog."""

from __future__ import annotations

from datetime import UTC, datetime, timedelta
from pathlib import Path

import pytest
from pydantic import ValidationError

from statusbar.collectors.base import format_countdown
from statusbar.config import load_profile, save_profile, update_profile
from statusbar.models import (
    ActivityState,
    DashboardProfile,
    LayoutMode,
    OutputMode,
    QuotaWindow,
    ThemeMode,
    ToolId,
    ToolStatus,
    apply_thinking_watchdog,
)


def test_quota_window_clamps_used_percent() -> None:
    low = QuotaWindow(label="5h", used_percent=-12.5)
    high = QuotaWindow(label="7d", used_percent=145.678)
    none_val = QuotaWindow(label="Pro", used_percent=None)

    assert low.used_percent == 0.0
    assert high.used_percent == 100.0
    assert none_val.used_percent is None


def test_dashboard_profile_validation_and_persistence(tmp_path: Path) -> None:
    profile_path = tmp_path / "profile.json"
    default = load_profile(profile_path)
    assert default.layout == LayoutMode.terminal
    assert default.theme == ThemeMode.dark
    assert default.output_mode == OutputMode.trcc_coexist
    assert default.usb_vid == 0x87AD
    assert default.usb_pid == 0x70DB

    updated = update_profile(
        default,
        {"layout": "focus", "theme": "dark", "active_fps": 15},
        path=profile_path,
    )
    assert updated.layout == LayoutMode.focus
    assert updated.theme == ThemeMode.dark
    assert updated.active_fps == 15

    reloaded = load_profile(profile_path)
    assert reloaded == updated

    # Corrupted profile file falls back cleanly to defaults
    profile_path.write_text("{not-json", encoding="utf-8")
    assert load_profile(profile_path) == DashboardProfile()


def test_dashboard_profile_rejects_non_local_bind_host(tmp_path: Path) -> None:
    with pytest.raises(ValidationError):
        DashboardProfile(bind_host="0.0.0.0")

    with pytest.raises(ValidationError):
        DashboardProfile(thinking_timeout_sec=5)

    p = DashboardProfile(enabled_tools=[ToolId.claude_code, ToolId.claude_code, ToolId.cursor])
    assert p.enabled_tools == [ToolId.claude_code, ToolId.cursor]
    save_profile(p, tmp_path / "dedup.json")
    assert load_profile(tmp_path / "dedup.json").enabled_tools == [
        ToolId.claude_code,
        ToolId.cursor,
    ]


def test_format_countdown_handles_past_and_future() -> None:
    now = datetime(2026, 11, 30, 12, 0, 0, tzinfo=UTC)
    assert format_countdown(None, now=now) == "--"
    assert format_countdown(now - timedelta(seconds=10), now=now) == "Resetting"
    assert format_countdown(now + timedelta(seconds=45), now=now) == "45s"
    assert format_countdown(now + timedelta(minutes=18), now=now) == "18m"
    assert format_countdown(now + timedelta(hours=3, minutes=5), now=now) == "3h 05m"
    assert format_countdown(now + timedelta(days=2, hours=4), now=now) == "2d 4h"


def test_thinking_watchdog_reverts_stuck_activity() -> None:
    now = datetime(2026, 11, 30, 12, 5, 0, tzinfo=UTC)
    active = ToolStatus.default_for(ToolId.claude_code).model_copy(
        update={
            "activity": ActivityState.thinking,
            "activity_since": now - timedelta(seconds=60),
        }
    )
    still_thinking = apply_thinking_watchdog(active, now=now, timeout_sec=120)
    assert still_thinking.activity == ActivityState.thinking

    expired = apply_thinking_watchdog(active, now=now + timedelta(seconds=60), timeout_sec=120)
    assert expired.activity == ActivityState.idle
    assert expired.activity_since is None
