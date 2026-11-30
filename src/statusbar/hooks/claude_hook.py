"""Non-blocking Claude Code hook & statusLine forwarder (stdlib-only, exit 0 always)."""

from __future__ import annotations

import argparse
import json
import os
import sys
import urllib.request
from typing import Any


def _default_url() -> str:
    return os.environ.get("STATUSBAR_URL", "http://127.0.0.1:18480") + "/api/events/claude_code"


def _post_event(url: str, payload: dict[str, Any]) -> None:
    data = json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=data,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=0.25):
            pass
    except Exception:
        pass


def _extract_cwd(parsed: dict[str, Any]) -> str | None:
    if isinstance(parsed.get("cwd"), str) and parsed["cwd"].strip():
        return parsed["cwd"].strip()
    ws = parsed.get("workspace")
    if isinstance(ws, dict) and isinstance(ws.get("current_dir"), str):
        return ws["current_dir"].strip() or None
    try:
        return os.getcwd()
    except Exception:
        return None


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--event", default="status_update")
    parser.add_argument("--url", default=None)
    args, _ = parser.parse_known_args(argv)

    raw_text = ""
    try:
        if not sys.stdin.isatty():
            raw_text = sys.stdin.read()
    except Exception:
        raw_text = ""

    parsed: dict[str, Any] = {}
    if raw_text.strip():
        try:
            obj = json.loads(raw_text)
            if isinstance(obj, dict):
                parsed = obj
        except Exception:
            parsed = {}

    cwd = _extract_cwd(parsed)

    if args.event == "statusline":
        body: dict[str, Any] = {
            "event": "status_update",
            "raw_statusline": parsed,
            "cwd": cwd,
        }
        _post_event(args.url or _default_url(), body)
        model = (parsed.get("model") or {}).get("display_name") or "Claude"
        limits = parsed.get("rate_limits") or {}
        five = (limits.get("five_hour") or {}).get("used_percentage")
        seven = (limits.get("seven_day") or {}).get("used_percentage")
        parts = [f"[{model}]"]
        if five is not None:
            parts.append(f"5h:{float(five):.0f}%")
        if seven is not None:
            parts.append(f"7d:{float(seven):.0f}%")
        print(" | ".join(parts))
    else:
        body = {"event": args.event, "cwd": cwd}
        if isinstance(parsed.get("model"), dict) and parsed["model"].get("display_name"):
            body["active_model"] = parsed["model"]["display_name"]
        tool_name = parsed.get("tool_name")
        if isinstance(tool_name, str) and tool_name.strip():
            body["current_action"] = f"Tool: {tool_name.strip()}"
        _post_event(args.url or _default_url(), body)

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
