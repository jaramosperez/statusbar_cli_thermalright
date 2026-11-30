"""Local Google Antigravity collector using localhost Connect RPC, transcript logs & hooks."""

from __future__ import annotations

import json
import os
import re
from collections.abc import Callable
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import httpx
import psutil

from statusbar.collectors.base import degrade_status, truncate_text
from statusbar.collectors.local_insights import (
    detect_cli_version,
    inspect_antigravity_last_cwd,
    inspect_antigravity_transcript_usage,
    inspect_ecosystem_counts,
    inspect_git_workspace,
)
from statusbar.models import (
    TOOL_DISPLAY_NAMES,
    ActivityState,
    ConnectionState,
    QuotaWindow,
    ToolDetails,
    ToolId,
    ToolStatus,
    utc_now,
)

_LOCALHOST_RE = re.compile(
    r"^(?:(https?)://)?(127\.0\.0\.1|localhost):(\d{1,5})/?$",
    re.IGNORECASE,
)


def _is_localhost_address(addr: str) -> bool:
    """Validate that an endpoint address strictly targets localhost:<port>."""
    m = _LOCALHOST_RE.fullmatch(addr.strip())
    if not m:
        return False
    port = int(m.group(3))
    return 1 <= port <= 65535


def _normalize_base_url(addr: str) -> str | None:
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


def _rpc_headers(csrf: str) -> dict[str, str]:
    return {
        "Content-Type": "application/json",
        "Connect-Protocol-Version": "1",
        "x-antigravity-csrf-token": csrf,
        "x-codeium-csrf-token": csrf,
    }


def _probe_ls_endpoint(base_url: str, csrf: str) -> bool:
    """Probe a candidate localhost LS URL with GetUserStatus."""
    try:
        with httpx.Client(
            timeout=0.4,
            trust_env=False,
            verify=not base_url.startswith("https://"),
        ) as client:
            resp = client.post(
                f"{base_url}/exa.language_server_pb.LanguageServerService/GetUserStatus",
                headers=_rpc_headers(csrf),
                json={},
            )
            if resp.status_code != 200:
                return False
            data = resp.json()
            return isinstance(data, dict) and "userStatus" in data
    except Exception:
        return False


def _short_pool_label(model_name: str | None) -> str:
    low = (model_name or "").lower()
    if "gemini" in low or "orchestrator" in low:
        return "GEM"
    if any(k in low for k in ("claude", "opus", "sonnet", "haiku")):
        return "CLD"
    if "gpt" in low or "openai" in low:
        return "GPT"
    return "POOL"


def _norm_model_key(value: str | None) -> str:
    return re.sub(r"[^a-z0-9]+", "", (value or "").lower())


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


def _discover_antigravity_ls(home_dir: Path | None = None) -> tuple[str, str] | None:
    """Find and probe running Antigravity Language Server address and CSRF token locally."""
    env_addr = os.environ.get("ANTIGRAVITY_LS_ADDRESS")
    env_csrf = os.environ.get("ANTIGRAVITY_CSRF_TOKEN")
    if env_addr and env_csrf:
        norm = _normalize_base_url(env_addr)
        if norm:
            return norm, env_csrf.strip()

    for port, csrf in _discover_daemon_candidates(home_dir):
        for scheme in ("http", "https"):
            url = f"{scheme}://127.0.0.1:{port}"
            if _probe_ls_endpoint(url, csrf):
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
                        if _probe_ls_endpoint(url, csrf):
                            return url, csrf
    except Exception:
        return None
    return None


def _parse_iso(value: Any) -> datetime | None:
    if not isinstance(value, str):
        return None
    try:
        dt = datetime.fromisoformat(value.replace("Z", "+00:00"))
        return dt if dt.tzinfo is not None else dt.replace(tzinfo=UTC)
    except ValueError:
        return None


class AntigravityCollector:
    """Polls local Antigravity Language Server GetUserStatus + transcript context logs."""

    def __init__(
        self,
        ls_address: str | None = None,
        csrf_token: str | None = None,
        http_client: httpx.Client | None = None,
        discovery_fn: Callable[[], tuple[str, str] | None] | None = None,
        home_dir: Path | None = None,
    ) -> None:
        self._ls_address = ls_address
        self._csrf_token = csrf_token
        self._client = http_client
        self._discovery_fn = discovery_fn or (lambda: _discover_antigravity_ls(home_dir))
        self._home_dir = home_dir
        self._status = ToolStatus.default_for(ToolId.antigravity)
        self._hook_endpoint: tuple[str, str] | None = None
        self._cached_endpoint: tuple[str, str] | None = None
        self._last_cwd: Path | None = None
        self._last_transcript_path: Path | None = None
        self._last_hook_at: datetime | None = None

    @property
    def name(self) -> ToolId:
        return ToolId.antigravity

    def restore_cached_status(self, cached: ToolStatus) -> None:
        """Restore persisted last-known quotas/metadata on cold start."""
        self._status = cached.model_copy(
            update={
                "connection": ConnectionState.stale,
                "activity": ActivityState.idle,
                "activity_since": None,
                "details": cached.details.model_copy(update={"current_action": None}),
            }
        )

    @property
    def discovered_endpoint_url(self) -> str | None:
        """Return sanitized localhost URL of the active endpoint without CSRF token."""
        ep = self._cached_endpoint or self._hook_endpoint
        if ep is not None:
            return _normalize_base_url(ep[0]) or ep[0]
        if self._ls_address:
            return _normalize_base_url(self._ls_address) or self._ls_address
        return None

    def _resolve_endpoint(self) -> tuple[str, str] | None:
        if self._ls_address and self._csrf_token:
            base = _normalize_base_url(self._ls_address) or self._ls_address
            self._cached_endpoint = (base, self._csrf_token)
            return self._cached_endpoint
        if self._hook_endpoint is not None:
            return self._hook_endpoint
        if self._cached_endpoint is not None:
            return self._cached_endpoint
        found = self._discovery_fn()
        if found is not None:
            addr, csrf = found
            base = _normalize_base_url(addr) or addr
            self._cached_endpoint = (base, csrf)
            return self._cached_endpoint
        return None

    def _enrich_details(self, base: ToolDetails) -> tuple[ToolDetails, str | None]:
        eco = inspect_ecosystem_counts(ToolId.antigravity, home=self._home_dir)
        cwd_target = self._last_cwd or inspect_antigravity_last_cwd(home=self._home_dir)
        cwd_name, branch, modified = inspect_git_workspace(cwd_target)
        ver = base.cli_version or detect_cli_version("agy")
        tr_usage = inspect_antigravity_transcript_usage(
            home=self._home_dir,
            active_transcript=self._last_transcript_path,
        )
        updates: dict[str, Any] = {**eco}
        if ver:
            updates["cli_version"] = ver
        if cwd_name:
            updates["cwd_name"] = cwd_name
        if branch:
            updates["git_branch"] = branch
        if modified is not None:
            updates["git_modified"] = modified
        for key in (
            "context_used_percent",
            "context_tokens_text",
            "tokens_session",
            "tokens_today",
            "tokens_month",
        ):
            if key in tr_usage:
                updates[key] = tr_usage[key]
        tr_model = truncate_text(tr_usage.get("active_model"), 28)
        return base.model_copy(update=updates), tr_model

    def poll(self) -> ToolStatus:
        """Poll Antigravity quota, running state, and local transcript context."""
        now = utc_now()
        enriched_base, tr_model = self._enrich_details(self._status.details)
        endpoint = self._resolve_endpoint()
        if endpoint is None:
            if (
                self._last_hook_at is not None
                and (now - self._last_hook_at).total_seconds() < 120.0
            ):
                self._status = self._status.model_copy(
                    update={
                        "active_model": self._status.active_model or tr_model,
                        "details": enriched_base,
                    }
                )
                return self._status

            degraded = degrade_status(
                self._status,
                ToolId.antigravity,
                "Antigravity LS not running",
                source_mode="local_rpc",
            )
            if tr_model or enriched_base.context_used_percent is not None:
                degraded = degraded.model_copy(
                    update={
                        "active_model": degraded.active_model or tr_model,
                        "details": enriched_base,
                    }
                )
            self._status = degraded
            return self._status

        base_url, csrf = endpoint
        headers = _rpc_headers(csrf)
        client = self._client or httpx.Client(
            timeout=2.5,
            trust_env=False,
            verify=not base_url.startswith("https://"),
        )
        try:
            user_resp = client.post(
                f"{base_url}/exa.language_server_pb.LanguageServerService/GetUserStatus",
                headers=headers,
                json={},
            )
            user_resp.raise_for_status()
            user_data = user_resp.json()

            is_running = False
            try:
                conv_resp = client.post(
                    f"{base_url}/product.v1.ConversationService/ListConversations",
                    headers=headers,
                    json={"pageSize": 5, "includeArchived": False},
                )
                conv_resp.raise_for_status()
                conv_data = conv_resp.json()
                is_running = self._detect_running(conv_data)
            except Exception:
                is_running = self._status.activity == ActivityState.thinking
        except Exception as exc:
            self._hook_endpoint = None
            self._cached_endpoint = None
            if (
                self._last_hook_at is not None
                and (now - self._last_hook_at).total_seconds() < 120.0
            ):
                self._status = self._status.model_copy(
                    update={
                        "active_model": self._status.active_model or tr_model,
                        "details": enriched_base,
                    }
                )
                return self._status
            degraded = degrade_status(
                self._status,
                ToolId.antigravity,
                truncate_text(str(exc), 80) or "Antigravity RPC error",
                source_mode="local_rpc",
            )
            self._status = degraded.model_copy(
                update={
                    "active_model": degraded.active_model or tr_model,
                    "details": enriched_base,
                }
            )
            return self._status
        finally:
            if self._client is None:
                client.close()

        preferred_model = tr_model or self._status.active_model
        primary, secondary, quota_model = self._extract_quota(
            user_data,
            preferred_model=preferred_model,
        )
        activity = ActivityState.thinking if is_running else ActivityState.idle
        activity_since = (
            (self._status.activity_since or now) if activity == ActivityState.thinking else None
        )
        last_active = (
            now
            if activity == ActivityState.thinking or self._status.activity == ActivityState.thinking
            else enriched_base.last_activity_at
        )
        current_action = (
            enriched_base.current_action or "Active conversation"
            if is_running
            else None
        )
        details = enriched_base.model_copy(
            update={
                "last_activity_at": last_active,
                "current_action": current_action,
            }
        )

        self._status = ToolStatus(
            tool_id=ToolId.antigravity,
            display_name=TOOL_DISPLAY_NAMES[ToolId.antigravity],
            icon_key=ToolId.antigravity.value,
            connection=ConnectionState.online,
            activity=activity,
            activity_since=activity_since,
            active_model=quota_model or tr_model or self._status.active_model,
            primary_quota=primary,
            secondary_quota=secondary,
            last_updated=now,
            source_mode="local_rpc",
            error_message=None,
            details=details,
        )
        return self._status

    @staticmethod
    def _extract_quota(
        user_data: dict[str, Any],
        *,
        preferred_model: str | None = None,
    ) -> tuple[QuotaWindow | None, QuotaWindow | None, str | None]:
        status_obj = user_data.get("userStatus") or user_data
        cascade = status_obj.get("cascadeModelConfigData") or {}
        configs = cascade.get("clientModelConfigs") or status_obj.get("modelConfigs") or []

        primary: QuotaWindow | None = None
        active_model: str | None = None

        dict_configs = (
            [c for c in configs if isinstance(c, dict)] if isinstance(configs, list) else []
        )
        if dict_configs:
            chosen: dict[str, Any] | None = None
            pref_key = _norm_model_key(preferred_model)
            if pref_key:
                for cfg in dict_configs:
                    lbl_key = _norm_model_key(cfg.get("label"))
                    id_key = _norm_model_key((cfg.get("modelOrAlias") or {}).get("model"))
                    if pref_key and (
                        pref_key in lbl_key
                        or lbl_key in pref_key
                        or pref_key == id_key
                    ):
                        chosen = cfg
                        break

            if chosen is None:
                for cfg in dict_configs:
                    rem = (cfg.get("quotaInfo") or {}).get("remainingFraction")
                    if rem is not None and float(rem) < 0.9999:
                        chosen = cfg
                        break

            if chosen is None:
                chosen = dict_configs[0]

            active_model = truncate_text(
                chosen.get("label") or (chosen.get("modelOrAlias") or {}).get("model"),
                28,
            )
            qinfo = chosen.get("quotaInfo") or {}
            rem = qinfo.get("remainingFraction")
            used_pct = (1.0 - float(rem)) * 100.0 if rem is not None else None
            primary = QuotaWindow(
                label=_short_pool_label(active_model or preferred_model),
                used_percent=used_pct,
                resets_at=_parse_iso(qinfo.get("resetTime")),
            )

        plan_status = status_obj.get("planStatus") or {}
        avail_credits = plan_status.get("availablePromptCredits")
        monthly_credits = (plan_status.get("planInfo") or {}).get("monthlyPromptCredits")
        secondary: QuotaWindow | None = None
        if avail_credits is not None and monthly_credits:
            used_credits = max(0, int(monthly_credits) - int(avail_credits))
            pct = used_credits / float(monthly_credits) * 100.0
            secondary = QuotaWindow(
                label="CRD",
                used_percent=pct,
                detail_text=truncate_text(f"{int(avail_credits)} left", 32),
            )
        elif primary is None:
            primary = QuotaWindow(label="POOL", used_percent=0.0, detail_text="Connected")

        return primary, secondary, active_model

    @staticmethod
    def _detect_running(conv_data: dict[str, Any]) -> bool:
        convs = conv_data.get("conversations") or []
        if not isinstance(convs, list):
            return False
        for item in convs:
            if not isinstance(item, dict):
                continue
            state = item.get("state") or {}
            if state.get("runState") in {"RUN_STATE_RUNNING", "RUN_STATE_CANCELLING"}:
                return True
        return False

    def ingest_event(self, payload: dict[str, Any]) -> ToolStatus:
        """Accept AGY hook events, transcript path hints, and localhost LS handoff."""
        now = utc_now()
        self._last_hook_at = now
        event = str(payload.get("event") or "status_update").lower()

        ls_addr = payload.get("ls_address")
        csrf = payload.get("csrf_token")
        if (
            isinstance(ls_addr, str)
            and isinstance(csrf, str)
            and csrf.strip()
        ):
            norm = _normalize_base_url(ls_addr)
            if norm is not None:
                self._hook_endpoint = (norm, csrf.strip())

        cwd_val = payload.get("cwd")
        if isinstance(cwd_val, str) and cwd_val.strip():
            self._last_cwd = Path(cwd_val.strip())

        tr_val = payload.get("transcript_path")
        if isinstance(tr_val, str) and tr_val.strip():
            tr_path = Path(tr_val.strip())
            try:
                if tr_path.is_file():
                    self._last_transcript_path = tr_path
            except OSError:
                pass

        activity = self._status.activity
        activity_since = self._status.activity_since
        current_action = self._status.details.current_action

        if event in {"thinking_start", "thinking_heartbeat"}:
            activity = ActivityState.thinking
            activity_since = self._status.activity_since or now
            if isinstance(payload.get("current_action"), str) and payload["current_action"].strip():
                current_action = truncate_text(payload["current_action"], 48)
        elif event == "thinking_stop":
            activity = ActivityState.idle
            activity_since = None
            current_action = None

        details, tr_model = self._enrich_details(
            self._status.details.model_copy(
                update={
                    "last_activity_at": now,
                    "current_action": current_action,
                }
            )
        )

        self._status = self._status.model_copy(
            update={
                "connection": ConnectionState.online,
                "activity": activity,
                "activity_since": activity_since,
                "active_model": truncate_text(payload.get("active_model"), 28)
                or tr_model
                or self._status.active_model,
                "last_updated": now,
                "source_mode": "hook"
                if self._status.source_mode in {"none", "local_rpc"}
                else self._status.source_mode,
                "error_message": None,
                "details": details,
            }
        )
        return self._status
