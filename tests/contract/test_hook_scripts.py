"""Contract tests for non-blocking Claude Code & Cursor hooks and installer."""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

from statusbar.hooks.installer import (
    install_antigravity_hooks,
    install_claude_hooks,
    install_cursor_hooks,
    uninstall_antigravity_hooks,
    uninstall_claude_hooks,
    uninstall_cursor_hooks,
)


def test_claude_hook_unreachable_server_exits_zero() -> None:
    payload = json.dumps(
        {
            "model": {"display_name": "Claude Sonnet 4"},
            "rate_limits": {
                "five_hour": {"used_percentage": 22.0},
                "seven_day": {"used_percentage": 11.0},
            },
        }
    )
    proc = subprocess.run(
        [
            sys.executable,
            "-m",
            "statusbar.hooks.claude_hook",
            "--event",
            "statusline",
            "--url",
            "http://127.0.0.1:19999/api/events/claude_code",
        ],
        input=payload,
        text=True,
        capture_output=True,
        timeout=5,
        check=False,
    )
    assert proc.returncode == 0
    assert "Claude Sonnet 4" in proc.stdout
    assert "5h:22%" in proc.stdout


def test_cursor_hook_unreachable_server_always_returns_continue_true() -> None:
    proc_start = subprocess.run(
        [
            sys.executable,
            "-m",
            "statusbar.hooks.cursor_hook",
            "--event",
            "beforeSubmitPrompt",
            "--url",
            "http://127.0.0.1:19999/api/events/cursor",
        ],
        input='{"prompt": "hi"}',
        text=True,
        capture_output=True,
        timeout=5,
        check=False,
    )
    assert proc_start.returncode == 0
    assert json.loads(proc_start.stdout.strip()) == {"continue": True}

    proc_stop = subprocess.run(
        [
            sys.executable,
            "-m",
            "statusbar.hooks.cursor_hook",
            "--event",
            "stop",
            "--url",
            "http://127.0.0.1:19999/api/events/cursor",
        ],
        input="{}",
        text=True,
        capture_output=True,
        timeout=5,
        check=False,
    )
    assert proc_stop.returncode == 0
    assert json.loads(proc_stop.stdout.strip()) == {}


def test_hook_installer_is_idempotent_and_reversible(tmp_path: Path) -> None:
    claude_cfg = tmp_path / ".claude" / "settings.json"
    cursor_cfg = tmp_path / ".cursor" / "hooks.json"

    install_claude_hooks(claude_cfg, python_exe="python")
    install_claude_hooks(claude_cfg, python_exe="python")
    c_data = json.loads(claude_cfg.read_text(encoding="utf-8"))
    assert len(c_data["hooks"]["UserPromptSubmit"]) == 1

    install_cursor_hooks(cursor_cfg, python_exe="python")
    install_cursor_hooks(cursor_cfg, python_exe="python")
    k_data = json.loads(cursor_cfg.read_text(encoding="utf-8"))
    assert len(k_data["hooks"]["beforeSubmitPrompt"]) == 1

    uninstall_claude_hooks(claude_cfg)
    c_after = json.loads(claude_cfg.read_text(encoding="utf-8"))
    assert c_after["hooks"]["UserPromptSubmit"] == []

    uninstall_cursor_hooks(cursor_cfg)
    k_after = json.loads(cursor_cfg.read_text(encoding="utf-8"))
    assert k_after["hooks"]["beforeSubmitPrompt"] == []


def test_agy_hook_unreachable_server_and_installer(tmp_path: Path) -> None:
    for event, expected in (
        ("PreInvocation", {"injectSteps": [], "terminationBehavior": ""}),
        ("PostToolUse", {}),
        ("Stop", {"decision": "allow"}),
    ):
        proc = subprocess.run(
            [
                sys.executable,
                "-m",
                "statusbar.hooks.agy_hook",
                "--event",
                event,
                "--url",
                "http://127.0.0.1:19999/api/events/antigravity",
            ],
            input=json.dumps(
                {
                    "modelName": "auto",
                    "cwd": str(tmp_path),
                    "toolCall": {"name": "run_command"},
                }
            ),
            text=True,
            capture_output=True,
            timeout=5,
            check=False,
        )
        assert proc.returncode == 0
        assert json.loads(proc.stdout.strip()) == expected

    agy_cfg = tmp_path / ".gemini" / "config" / "hooks.json"
    agy_cfg.parent.mkdir(parents=True)
    agy_cfg.write_text(json.dumps({"user-hook": {"enabled": True}}), encoding="utf-8")

    install_antigravity_hooks(agy_cfg, python_exe="python")
    install_antigravity_hooks(agy_cfg, python_exe="python")
    data = json.loads(agy_cfg.read_text(encoding="utf-8"))
    assert "user-hook" in data
    mon = data["statusbar-monitor"]
    assert mon["enabled"] is True
    assert len(mon["PreInvocation"]) == 1
    assert mon["PostToolUse"][0]["matcher"] == "*"
    assert len(mon["Stop"]) == 1

    uninstall_antigravity_hooks(agy_cfg)
    after = json.loads(agy_cfg.read_text(encoding="utf-8"))
    assert "user-hook" in after
    assert "statusbar-monitor" not in after


def test_agy_hook_forwards_transcript_path_and_conversation_id(tmp_path: Path) -> None:
    import http.server
    import threading

    received: list[dict[str, object]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_POST(self) -> None:  # noqa: N802
            length = int(self.headers.get("Content-Length", "0"))
            raw = self.rfile.read(length).decode("utf-8")
            received.append(json.loads(raw))
            self.send_response(200)
            self.end_headers()

        def log_message(self, format: str, *args: object) -> None:  # noqa: A002
            return

    server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.handle_request, daemon=True)
    thread.start()
    try:
        proc = subprocess.run(
            [
                sys.executable,
                "-m",
                "statusbar.hooks.agy_hook",
                "--event",
                "PostToolUse",
                "--url",
                f"http://127.0.0.1:{port}/api/events/antigravity",
            ],
            input=json.dumps(
                {
                    "cwd": str(tmp_path),
                    "conversationId": "conv-abc-123",
                    "transcriptPath": str(tmp_path / "transcript.jsonl"),
                    "toolCall": {"name": "read_file"},
                }
            ),
            text=True,
            capture_output=True,
            timeout=5,
            check=False,
        )
        assert proc.returncode == 0
        thread.join(timeout=2)
    finally:
        server.server_close()

    assert len(received) == 1
    assert received[0]["event"] == "thinking_heartbeat"
    assert received[0]["conversation_id"] == "conv-abc-123"
    assert received[0]["transcript_path"] == str(tmp_path / "transcript.jsonl")


def test_agy_statusline_hook_and_settings_installer(tmp_path: Path) -> None:
    import http.server
    import threading

    received: list[dict[str, object]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_POST(self) -> None:  # noqa: N802
            length = int(self.headers.get("Content-Length", "0"))
            raw = self.rfile.read(length).decode("utf-8")
            received.append(json.loads(raw))
            self.send_response(200)
            self.end_headers()

        def log_message(self, format: str, *args: object) -> None:  # noqa: A002
            return

    server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.handle_request, daemon=True)
    thread.start()
    try:
        proc = subprocess.run(
            [
                sys.executable,
                "-m",
                "statusbar.hooks.agy_hook",
                "--event",
                "statusline",
                "--url",
                f"http://127.0.0.1:{port}/api/events/antigravity",
            ],
            input=json.dumps(
                {
                    "cwd": str(tmp_path),
                    "agent_state": "working",
                    "model": {"display_name": "Gemini 4 Neon (High)"},
                    "quota": {
                        "gemini-weekly": {
                            "remaining_fraction": 0.9,
                            "reset_in_seconds": 500000,
                        }
                    },
                }
            ),
            text=True,
            capture_output=True,
            timeout=5,
            check=False,
        )
        assert proc.returncode == 0
        assert proc.stdout == ""
        thread.join(timeout=2)
    finally:
        server.server_close()

    assert len(received) == 1
    assert received[0]["event"] == "thinking_heartbeat"
    assert received[0]["active_model"] == "Gemini 4 Neon (High)"
    assert isinstance(received[0]["raw_statusline"], dict)

    # Installer adds statusLine while preserving user keys and removes it cleanly
    hooks_cfg = tmp_path / "hooks.json"
    settings_cfg = tmp_path / "settings.json"
    settings_cfg.write_text(json.dumps({"colorScheme": "tokyo night"}), encoding="utf-8")

    install_antigravity_hooks(hooks_cfg, settings_path=settings_cfg, python_exe="python")
    s_data = json.loads(settings_cfg.read_text(encoding="utf-8"))
    assert s_data["colorScheme"] == "tokyo night"
    assert s_data["statusLine"]["stack_with_default"] is True
    expected_cmd = "python -m statusbar.hooks.agy_hook --event statusline"
    assert s_data["statusLine"]["command"] == expected_cmd
    assert '"' not in s_data["statusLine"]["command"]

    uninstall_antigravity_hooks(hooks_cfg, settings_path=settings_cfg)
    s_after = json.loads(settings_cfg.read_text(encoding="utf-8"))
    assert s_after["colorScheme"] == "tokyo night"
    assert "statusLine" not in s_after


def test_resolve_event_url_reads_profile_and_validates_host(
    tmp_path: Path,
    monkeypatch: object,
) -> None:
    from statusbar.hooks._common import resolve_event_url

    prof = tmp_path / "profile.json"
    prof.write_text(json.dumps({"bind_host": "localhost", "bind_port": 18499}), encoding="utf-8")

    monkeypatch.delenv("STATUSBAR_URL", raising=False)  # type: ignore[attr-defined]
    assert (
        resolve_event_url("antigravity", profile_path=prof)
        == "http://127.0.0.1:18499/api/events/antigravity"
    )

    # Non-localhost host is rejected -> falls back to default 18480
    prof.write_text(json.dumps({"bind_host": "0.0.0.0", "bind_port": 19999}), encoding="utf-8")
    assert (
        resolve_event_url("claude_code", profile_path=prof)
        == "http://127.0.0.1:18480/api/events/claude_code"
    )

    # Explicit STATUSBAR_URL overrides profile.json
    monkeypatch.setenv("STATUSBAR_URL", "http://127.0.0.1:18555/")  # type: ignore[attr-defined]
    assert (
        resolve_event_url("cursor", profile_path=prof)
        == "http://127.0.0.1:18555/api/events/cursor"
    )
