"""Regenerate the Python-produced fixtures used by the Rust compatibility tests.

Run from the repo root:  uv run python tests/fixtures/python/generate_fixtures.py

tests/python_compat.rs asserts that the Rust implementation reads these files and writes
them back unchanged, and that its secret redaction matches Python's.
"""

from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta
from pathlib import Path

from statusbar.config import load_cached_tools, save_cached_tools
from statusbar.logging_setup import redact_secrets
from statusbar.models import (
    ConnectionState,
    DashboardProfile,
    LayoutMode,
    OutputMode,
    QuotaWindow,
    SimulationPreset,
    SimulationState,
    TerminalViewMode,
    ThemeMode,
    ToolDetails,
    ToolId,
    ToolStatus,
    UsbFrameFormat,
)

OUT = Path(__file__).resolve().parent
NOW = datetime(2026, 11, 30, 15, 7, 42, tzinfo=UTC)

REDACTION_INPUTS = [
    "401 for Authorization: Bearer sk-ant-oat01-abcdefghijklmnop",
    "GET https://api.example.com/usage?token=s3cr3tvalue123&x=1",
    "csrf_token=deadbeefdeadbeefdeadbeef failed",
    "bad key eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJlc2ln end",
    "Connection refused to 127.0.0.1:52011",
    "Session expired (401)",
    'api_key: "abcd1234efgh" and password=hunter22',
    "ghp_abcdefghijklmnopqrstuv token",
    "x-codeium-csrf-token: 0f9e8d7c6b5a4321",
    "authorization: Basic dXNlcjpwYXNzd29yZA==",
    "key sk-ant-api03-abcdefghijklmnopqrstuvwx used",
    "ünïcödé token=abcdéf12345 ok",
]


def _write(name: str, text: str) -> None:
    (OUT / name).write_text(text, encoding="utf-8")


def main() -> None:
    _write("profile_default.json", DashboardProfile().model_dump_json(indent=2))
    custom = DashboardProfile(
        layout=LayoutMode.terminal,
        theme=ThemeMode.dark,
        terminal_view=TerminalViewMode.detail,
        output_mode=OutputMode.direct_hardware,
        usb_format=UsbFrameFormat.rgb565_be,
        enabled_tools=[ToolId.antigravity, ToolId.claude_code],
        idle_fps=3,
        active_fps=15,
        jpeg_quality=80,
        show_pc_telemetry=False,
        show_terminal_quote=True,
        bind_host="localhost",
        bind_port=18500,
    )
    _write("profile_custom.json", custom.model_dump_json(indent=2))

    tools = {
        ToolId.claude_code: ToolStatus.default_for(ToolId.claude_code).model_copy(
            update={
                "connection": ConnectionState.online,
                "active_model": "Claude Opus 5.5",
                "primary_quota": QuotaWindow(
                    label="5H", used_percent=42.5, resets_at=NOW + timedelta(hours=2)
                ),
                "secondary_quota": QuotaWindow(
                    label="7D", used_percent=91.0, resets_at=NOW + timedelta(days=3)
                ),
                "last_updated": NOW,
                "source_mode": "oauth",
                "details": ToolDetails(
                    cli_version="2.1.0",
                    context_used_percent=67.4,
                    context_tokens_text="134k/200k",
                    cwd_name="statusbar",
                    git_branch="main",
                    git_modified=3,
                    tokens_today=9_870_000,
                    cost_today_usd=12.75,
                    activity_buckets=[0, 0, 3, 0, 0, 0, 0, 0, 0, 120, 4000, 9],
                    cost_last_hour_usd=1.23,
                    plugins_count=2,
                    last_activity_at=NOW,
                ),
            }
        ),
        ToolId.cursor: ToolStatus.default_for(ToolId.cursor).model_copy(
            update={
                "connection": ConnectionState.stale,
                "primary_quota": QuotaWindow(
                    label="MO", used_percent=77.0, detail_text="412/500 req"
                ),
                "last_updated": NOW - timedelta(minutes=5),
                "source_mode": "local_db",
                "error_message": "Session expired (401)",
            }
        ),
        ToolId.antigravity: ToolStatus.default_for(ToolId.antigravity),
    }
    save_cached_tools(tools, OUT / "state_cache.json")

    loaded = load_cached_tools(OUT / "state_cache.json")
    _write(
        "state_cache_loaded.json",
        json.dumps({k.value: v.model_dump(mode="json") for k, v in loaded.items()}, indent=2),
    )
    _write(
        "redaction_cases.json",
        json.dumps(
            [[c, redact_secrets(c)] for c in REDACTION_INPUTS], indent=2, ensure_ascii=False
        ),
    )


def write_simulator_presets() -> None:
    import statusbar.collectors.simulator as simulator

    simulator.utc_now = lambda: NOW  # freeze the clock used by the presets
    live = {tid: ToolStatus.default_for(tid) for tid in ToolId}
    out = {
        preset.value: {
            k.value: v.model_dump(mode="json")
            for k, v in simulator.StateSimulator()
            .apply(live, SimulationState(enabled=True, preset=preset))
            .items()
        }
        for preset in SimulationPreset
    }
    _write("simulator_presets.json", json.dumps(out, indent=2))


if __name__ == "__main__":
    main()
    write_simulator_presets()
