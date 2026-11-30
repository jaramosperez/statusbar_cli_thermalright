"""Non-blocking Cursor Windows lifecycle hook forwarder (stdlib-only, exit 0 always)."""

from __future__ import annotations

import argparse
import json
import os
import sys
import urllib.request
from typing import Any


def _default_url() -> str:
    return os.environ.get("STATUSBAR_URL", "http://127.0.0.1:18480") + "/api/events/cursor"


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
    roots = parsed.get("workspace_roots")
    if isinstance(roots, list) and roots and isinstance(roots[0], str):
        return roots[0].strip() or None
    return None


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--event", default="beforeSubmitPrompt")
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
    mapped = "thinking_start" if ev in {"beforesubmitprompt", "thinking_start"} else "thinking_stop"
    body: dict[str, Any] = {"event": mapped, "cwd": _extract_cwd(parsed)}
    if isinstance(parsed.get("model"), str):
        body["active_model"] = parsed["model"]
    _post_event(args.url or _default_url(), body)

    if ev in {"beforesubmitprompt", "thinking_start"}:
        print('{"continue": true}')
    else:
        print("{}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
