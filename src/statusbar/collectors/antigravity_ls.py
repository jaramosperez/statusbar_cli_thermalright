"""Antigravity Language Server discovery and Connect RPC access (localhost only).

The LS listens on a random localhost port and requires a per-process CSRF token.
Discovery reads candidates from the AGY daemon state files and the running
``language_server`` process, and every address is validated to be
``127.0.0.1``/``localhost`` before a token is ever sent to it.
"""

from __future__ import annotations

import json
import os
import re
from pathlib import Path
from typing import Any

import httpx
import psutil

_LOCALHOST_RE = re.compile(
    r"^(?:(https?)://)?(127\.0\.0\.1|localhost):(\d{1,5})/?$",
    re.IGNORECASE,
)


def is_localhost_address(addr: str) -> bool:
    """Validate that an endpoint address strictly targets localhost:<port>."""
    m = _LOCALHOST_RE.fullmatch(addr.strip())
    if not m:
        return False
    port = int(m.group(3))
    return 1 <= port <= 65535


def normalize_base_url(addr: str) -> str | None:
    """Return canonical http(s)://host:port URL if addr strictly targets localhost."""
    m = _LOCALHOST_RE.fullmatch(addr.strip())
    if not m:
        return None
    port = int(m.group(3))
    if not (1 <= port <= 65535):
        return None
    scheme = (m.group(1) or "http").lower()
    host = m.group(2).lower()
    return f"{scheme}://{host}:{port}"


def rpc_headers(csrf: str) -> dict[str, str]:
    return {
        "Content-Type": "application/json",
        "Connect-Protocol-Version": "1",
        "x-antigravity-csrf-token": csrf,
        "x-codeium-csrf-token": csrf,
    }


def probe_ls_endpoint(base_url: str, csrf: str) -> bool:
    """Probe a candidate localhost LS URL with GetUserStatus."""
    try:
        with httpx.Client(
            timeout=0.4,
            trust_env=False,
            verify=not base_url.startswith("https://"),
        ) as client:
            resp = client.post(
                f"{base_url}/exa.language_server_pb.LanguageServerService/GetUserStatus",
                headers=rpc_headers(csrf),
                json={},
            )
            if resp.status_code != 200:
                return False
            data = resp.json()
            return isinstance(data, dict) and "userStatus" in data
    except Exception:
        return False


def _append_unique(items: list[Any], val: Any) -> None:
    if val not in items:
        items.append(val)


def _discover_daemon_candidates(home_dir: Path | None = None) -> list[tuple[int, str]]:
    """Collect optional (port, csrf) hints from ~/.gemini/antigravity-cli/daemon/."""
    daemon_dir = (home_dir or Path.home()) / ".gemini" / "antigravity-cli" / "daemon"
    candidates: list[tuple[int, str]] = []
    try:
        if not daemon_dir.is_dir():
            return candidates
        for entry in daemon_dir.iterdir():
            if not entry.is_file() or entry.suffix.lower() != ".json":
                continue
            try:
                data = json.loads(entry.read_text(encoding="utf-8"))
            except Exception:
                continue
            if not isinstance(data, dict):
                continue
            csrf = data.get("csrfToken") or data.get("csrf_token")
            if not isinstance(csrf, str) or not csrf.strip():
                continue
            for key in ("httpPort", "httpsPort", "port", "lsPort", "serverPort"):
                raw_port = data.get(key)
                if isinstance(raw_port, int) and 1 <= raw_port <= 65535:
                    _append_unique(candidates, (raw_port, csrf.strip()))
    except OSError:
        return candidates
    return candidates


def discover_antigravity_ls(home_dir: Path | None = None) -> tuple[str, str] | None:
    """Find and probe running Antigravity Language Server address and CSRF token locally."""
    env_addr = os.environ.get("ANTIGRAVITY_LS_ADDRESS")
    env_csrf = os.environ.get("ANTIGRAVITY_CSRF_TOKEN")
    if env_addr and env_csrf:
        norm = normalize_base_url(env_addr)
        if norm:
            return norm, env_csrf.strip()

    for port, csrf in _discover_daemon_candidates(home_dir):
        for scheme in ("http", "https"):
            url = f"{scheme}://127.0.0.1:{port}"
            if probe_ls_endpoint(url, csrf):
                return url, csrf

    try:
        for proc in psutil.process_iter(["name", "cmdline"]):
            name = (proc.info.get("name") or "").lower()
            if (
                "language_server" not in name
                and "antigravity" not in name
                and "agy" not in name
            ):
                continue
            cmdline_parts = proc.info.get("cmdline") or []
            cmdline = " ".join(cmdline_parts)

            tokens: list[str] = []
            for pat in (
                r"--csrf_token[=\s]+([^\s]+)",
                r"--extension_server_csrf_token[=\s]+([^\s]+)",
            ):
                for m in re.finditer(pat, cmdline):
                    tok = m.group(1).strip("\"'")
                    if tok:
                        _append_unique(tokens, tok)
            if not tokens:
                continue

            ports: list[int] = []
            try:
                for conn in proc.net_connections(kind="inet"):
                    if conn.status == psutil.CONN_LISTEN and conn.laddr:
                        if conn.laddr.ip in {"127.0.0.1", "::1", "0.0.0.0", "::"}:
                            _append_unique(ports, int(conn.laddr.port))
            except Exception:
                pass

            for pat in (
                r"--(?:lsp_port|server_port|port)[=\s]+(\d+)",
                r"--extension_server_port[=\s]+(\d+)",
            ):
                for m in re.finditer(pat, cmdline):
                    port = int(m.group(1))
                    if 1 <= port <= 65535:
                        _append_unique(ports, port)

            for csrf in tokens:
                for port in ports:
                    for scheme in ("http", "https"):
                        url = f"{scheme}://127.0.0.1:{port}"
                        if probe_ls_endpoint(url, csrf):
                            return url, csrf
    except Exception:
        return None
    return None
