"""Idempotent local hook installer/uninstaller for Claude Code and Cursor."""

from __future__ import annotations

import json
import shutil
import sys
from pathlib import Path
from typing import Any

_MARKER = "statusbar.hooks."
_AGY_HOOK_KEY = "statusbar-monitor"


def _quote_cmd(exe: str, module: str, event: str) -> str:
    quoted_exe = f'"{exe}"' if " " in exe else exe
    return f"{quoted_exe} -m {module} --event {event}"


def _backup_and_write(path: Path, data: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.is_file():
        backup = path.with_suffix(path.suffix + ".bak")
        if not backup.exists():
            shutil.copy2(path, backup)
    path.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


def _load_json(path: Path) -> dict[str, Any]:
    if not path.is_file():
        return {}
    try:
        loaded = json.loads(path.read_text(encoding="utf-8"))
        return loaded if isinstance(loaded, dict) else {}
    except Exception:
        return {}


def install_claude_hooks(
    settings_path: Path | None = None,
    *,
    python_exe: str | None = None,
) -> Path:
    """Register non-blocking Claude Code statusLine and thinking hooks."""
    target = settings_path or (Path.home() / ".claude" / "settings.json")
    exe = python_exe or sys.executable
    data = _load_json(target)

    if "statusLine" not in data:
        data["statusLine"] = {
            "type": "command",
            "command": _quote_cmd(exe, "statusbar.hooks.claude_hook", "statusline"),
        }

    hooks = data.setdefault("hooks", {})
    if not isinstance(hooks, dict):
        hooks = {}
        data["hooks"] = hooks

    mapping = {
        "UserPromptSubmit": "thinking_start",
        "PreToolUse": "thinking_heartbeat",
        "Stop": "thinking_stop",
    }
    for hook_name, ev in mapping.items():
        entries = hooks.get(hook_name)
        if not isinstance(entries, list):
            entries = []
        cmd = _quote_cmd(exe, "statusbar.hooks.claude_hook", ev)
        already = any(
            isinstance(e, dict)
            and any(
                isinstance(h, dict) and _MARKER in str(h.get("command", ""))
                for h in (e.get("hooks") or [])
            )
            for e in entries
        )
        if not already:
            entries.append(
                {
                    "matcher": "",
                    "hooks": [{"type": "command", "command": cmd}],
                }
            )
        hooks[hook_name] = entries

    _backup_and_write(target, data)
    return target


def install_cursor_hooks(
    hooks_path: Path | None = None,
    *,
    python_exe: str | None = None,
) -> Path:
    """Register non-blocking Cursor Windows lifecycle hooks (`beforeSubmitPrompt`, `stop`)."""
    target = hooks_path or (Path.home() / ".cursor" / "hooks.json")
    exe = python_exe or sys.executable
    data = _load_json(target)
    data.setdefault("version", 1)

    hooks = data.setdefault("hooks", {})
    if not isinstance(hooks, dict):
        hooks = {}
        data["hooks"] = hooks

    for hook_name in ("beforeSubmitPrompt", "stop"):
        entries = hooks.get(hook_name)
        if not isinstance(entries, list):
            entries = []
        cmd = _quote_cmd(exe, "statusbar.hooks.cursor_hook", hook_name)
        already = any(
            isinstance(e, dict) and _MARKER in str(e.get("command", ""))
            for e in entries
        )
        if not already:
            entries.append({"command": cmd})
        hooks[hook_name] = entries

    _backup_and_write(target, data)
    return target


def uninstall_claude_hooks(settings_path: Path | None = None) -> Path:
    """Remove Statusbar hooks from Claude Code settings.json."""
    target = settings_path or (Path.home() / ".claude" / "settings.json")
    if not target.is_file():
        return target
    data = _load_json(target)
    sl = data.get("statusLine")
    if isinstance(sl, dict) and _MARKER in str(sl.get("command", "")):
        data.pop("statusLine", None)
    hooks = data.get("hooks")
    if isinstance(hooks, dict):
        for hook_name, entries in list(hooks.items()):
            if isinstance(entries, list):
                hooks[hook_name] = [
                    e
                    for e in entries
                    if not (
                        isinstance(e, dict)
                        and any(
                            isinstance(h, dict) and _MARKER in str(h.get("command", ""))
                            for h in (e.get("hooks") or [])
                        )
                    )
                ]
    _backup_and_write(target, data)
    return target


def uninstall_cursor_hooks(hooks_path: Path | None = None) -> Path:
    """Remove Statusbar hooks from Cursor hooks.json."""
    target = hooks_path or (Path.home() / ".cursor" / "hooks.json")
    if not target.is_file():
        return target
    data = _load_json(target)
    hooks = data.get("hooks")
    if isinstance(hooks, dict):
        for hook_name, entries in list(hooks.items()):
            if isinstance(entries, list):
                hooks[hook_name] = [
                    e
                    for e in entries
                    if not (isinstance(e, dict) and _MARKER in str(e.get("command", "")))
                ]
    _backup_and_write(target, data)
    return target


def install_antigravity_hooks(
    hooks_path: Path | None = None,
    *,
    settings_path: Path | None = None,
    python_exe: str | None = None,
) -> Path:
    """Register non-blocking AGY hooks + statusLine in ~/.gemini/config & antigravity-cli."""
    target = hooks_path or (Path.home() / ".gemini" / "config" / "hooks.json")
    exe = python_exe or sys.executable
    data = _load_json(target)

    data[_AGY_HOOK_KEY] = {
        "enabled": True,
        "PreInvocation": [
            {
                "type": "command",
                "command": _quote_cmd(exe, "statusbar.hooks.agy_hook", "PreInvocation"),
                "timeout": 3,
            }
        ],
        "PostToolUse": [
            {
                "matcher": "*",
                "hooks": [
                    {
                        "type": "command",
                        "command": _quote_cmd(exe, "statusbar.hooks.agy_hook", "PostToolUse"),
                        "timeout": 3,
                    }
                ],
            }
        ],
        "Stop": [
            {
                "type": "command",
                "command": _quote_cmd(exe, "statusbar.hooks.agy_hook", "Stop"),
                "timeout": 3,
            }
        ],
    }
    _backup_and_write(target, data)

    ag_settings = (
        settings_path
        if settings_path is not None
        else (
            (Path.home() / ".gemini" / "antigravity-cli" / "settings.json")
            if hooks_path is None
            else None
        )
    )
    if ag_settings is not None:
        s_data = _load_json(ag_settings)
        existing_sl = s_data.get("statusLine")
        if existing_sl is None or (
            isinstance(existing_sl, dict) and _MARKER in str(existing_sl.get("command", ""))
        ):
            s_data["statusLine"] = {
                "type": "command",
                "command": _quote_cmd(exe, "statusbar.hooks.agy_hook", "statusline"),
                "enabled": True,
                "padding": 0,
                "stack_with_default": True,
            }
            _backup_and_write(ag_settings, s_data)

    return target


def uninstall_antigravity_hooks(
    hooks_path: Path | None = None,
    *,
    settings_path: Path | None = None,
) -> Path:
    """Remove Statusbar hooks and statusLine from Antigravity configuration."""
    target = hooks_path or (Path.home() / ".gemini" / "config" / "hooks.json")
    if target.is_file():
        data = _load_json(target)
        if _AGY_HOOK_KEY in data:
            data.pop(_AGY_HOOK_KEY, None)
            _backup_and_write(target, data)

    ag_settings = (
        settings_path
        if settings_path is not None
        else (
            (Path.home() / ".gemini" / "antigravity-cli" / "settings.json")
            if hooks_path is None
            else None
        )
    )
    if ag_settings is not None and ag_settings.is_file():
        s_data = _load_json(ag_settings)
        sl = s_data.get("statusLine")
        if isinstance(sl, dict) and _MARKER in str(sl.get("command", "")):
            s_data.pop("statusLine", None)
            _backup_and_write(ag_settings, s_data)

    return target


def install_all_hooks() -> dict[str, Path]:
    """Install hooks for Claude Code, Cursor, and Antigravity."""
    return {
        "claude_code": install_claude_hooks(),
        "cursor": install_cursor_hooks(),
        "antigravity": install_antigravity_hooks(),
    }


def uninstall_all_hooks() -> dict[str, Path]:
    """Remove hooks for Claude Code, Cursor, and Antigravity."""
    return {
        "claude_code": uninstall_claude_hooks(),
        "cursor": uninstall_cursor_hooks(),
        "antigravity": uninstall_antigravity_hooks(),
    }
