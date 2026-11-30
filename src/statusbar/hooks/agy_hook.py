"""Non-blocking Google Antigravity (AGY) lifecycle hook forwarder (stdlib-only, exit 0 always)."""

from __future__ import annotations

import argparse
import json
import os
import sys
import urllib.request
from typing import Any


def _default_url() -> str:
    return os.environ.get("STATUSBAR_URL", "http://127.0.0.1:18480") + "/api/events/antigravity"


def _post_event(url: str, payload: dict[str, Any]) -> None:
    data = json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=data,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with opener.open(req, timeout=0.25):
            pass
    except Exception:
        pass


def _extract_cwd(parsed: dict[str, Any]) -> str | None:
    if isinstance(parsed.get("cwd"), str) and parsed["cwd"].strip():
        return parsed["cwd"].strip()
    roots = parsed.get("workspacePaths")
    if isinstance(roots, list) and roots and isinstance(roots[0], str):
        return roots[0].strip() or None
    return None


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--event", default="PreInvocation")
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

    ev = args.event.lower()
    if ev == "preinvocation":
        mapped = "thinking_start"
    elif ev == "posttooluse":
        mapped = "thinking_heartbeat"
    elif ev == "stop":
        mapped = "thinking_stop"
    else:
        mapped = "status_update"

    body: dict[str, Any] = {"event": mapped, "cwd": _extract_cwd(parsed)}
    model_name = parsed.get("modelName")
    if isinstance(model_name, str) and model_name.strip() and model_name.strip().lower() != "auto":
        body["active_model"] = model_name.strip()

    tool_call = parsed.get("toolCall")
    if isinstance(tool_call, dict):
        tool_name = tool_call.get("name")
        if isinstance(tool_name, str) and tool_name.strip():
            body["current_action"] = f"Tool: {tool_name.strip()}"

    ls_addr = os.environ.get("ANTIGRAVITY_LS_ADDRESS")
    csrf = os.environ.get("ANTIGRAVITY_CSRF_TOKEN")
    if ls_addr and csrf:
        body["ls_address"] = ls_addr.strip()
        body["csrf_token"] = csrf.strip()

    transcript_path = parsed.get("transcriptPath")
    if isinstance(transcript_path, str) and transcript_path.strip():
        body["transcript_path"] = transcript_path.strip()

    conv_id = parsed.get("conversationId")
    if isinstance(conv_id, str) and conv_id.strip():
        body["conversation_id"] = conv_id.strip()

    _post_event(args.url or _default_url(), body)

    if ev == "preinvocation":
        print('{"injectSteps": [], "terminationBehavior": ""}')
    elif ev == "stop":
        print('{"decision": "allow"}')
    else:
        print("{}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
