"""Shared stdlib-only localhost endpoint resolution & non-blocking POST for hooks."""

from __future__ import annotations

import json
import os
import urllib.request
from pathlib import Path
from typing import Any

_DEFAULT_HOST = "127.0.0.1"
_DEFAULT_PORT = 18480


def _default_profile_path() -> Path:
    appdata = os.environ.get("APPDATA")
    if appdata:
        return Path(appdata) / "statusbar" / "profile.json"
    return Path.home() / ".config" / "statusbar" / "profile.json"


def resolve_event_url(tool: str, *, profile_path: Path | None = None) -> str:
    """Resolve /api/events/{tool} URL from STATUSBAR_URL env or persisted profile.json."""
    env_url = os.environ.get("STATUSBAR_URL", "").strip()
    if env_url:
        return f"{env_url.rstrip('/')}/api/events/{tool}"

    target = profile_path or _default_profile_path()
    try:
        if target.is_file():
            data = json.loads(target.read_text(encoding="utf-8"))
            if isinstance(data, dict):
                raw_host = str(data.get("bind_host") or _DEFAULT_HOST).strip().lower()
                raw_port = data.get("bind_port")
                if (
                    raw_host in {"127.0.0.1", "localhost", "::1"}
                    and isinstance(raw_port, int)
                    and 1024 <= raw_port <= 65535
                ):
                    host = "[::1]" if raw_host == "::1" else "127.0.0.1"
                    return f"http://{host}:{raw_port}/api/events/{tool}"
    except Exception:
        pass

    return f"http://{_DEFAULT_HOST}:{_DEFAULT_PORT}/api/events/{tool}"


def post_event(url: str, payload: dict[str, Any], *, timeout: float = 0.25) -> None:
    """Fire-and-forget localhost JSON POST bypassing system HTTP proxies."""
    data = json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=data,
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with opener.open(req, timeout=timeout):
            pass
    except Exception:
        pass
