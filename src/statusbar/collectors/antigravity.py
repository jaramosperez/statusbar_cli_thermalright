"""Local Google Antigravity collector using localhost Connect RPC, transcript logs & hooks."""

from __future__ import annotations

from collections.abc import Callable
from datetime import datetime
from pathlib import Path
from typing import Any

import httpx

from statusbar.collectors.antigravity_ls import (
    discover_antigravity_ls,
    normalize_base_url,
    rpc_headers,
)
from statusbar.collectors.antigravity_quota import (
    detect_running,
    extract_rpc_quota,
    extract_statusline_quotas,
)
from statusbar.collectors.base import degrade_status, truncate_text
from statusbar.collectors.local_insights import (
    _humanize_ag_model,
    detect_cli_version,
    format_compact_tokens,
    inspect_antigravity_last_cwd,
    inspect_antigravity_transcript_usage,
    inspect_ecosystem_counts,
    inspect_git_workspace,
)
from statusbar.models import (
    TOOL_DISPLAY_NAMES,
    ActivityState,
    ConnectionState,
    ToolDetails,
    ToolId,
    ToolStatus,
    utc_now,
)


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
        # Never keep a non-localhost address: the CSRF token would be sent to it.
        self._ls_address = normalize_base_url(ls_address) if ls_address else None
        self._csrf_token = csrf_token
        self._client = http_client
        self._discovery_fn = discovery_fn or (lambda: discover_antigravity_ls(home_dir))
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
            return normalize_base_url(ep[0])
        return self._ls_address

    def _resolve_endpoint(self) -> tuple[str, str] | None:
        if self._ls_address and self._csrf_token:
            self._cached_endpoint = (self._ls_address, self._csrf_token)
            return self._cached_endpoint
        if self._hook_endpoint is not None:
            return self._hook_endpoint
        if self._cached_endpoint is not None:
            return self._cached_endpoint
        found = self._discovery_fn()
        if found is not None:
            addr, csrf = found
            base = normalize_base_url(addr)
            if base is None:
                # Never send the CSRF token to a non-localhost address.
                return None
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
                and (now - self._last_hook_at).total_seconds() < 300.0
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
        headers = rpc_headers(csrf)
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
                is_running = detect_running(conv_data)
            except Exception:
                is_running = self._status.activity == ActivityState.thinking
        except Exception as exc:
            self._hook_endpoint = None
            self._cached_endpoint = None
            if (
                self._last_hook_at is not None
                and (now - self._last_hook_at).total_seconds() < 300.0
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
        primary, secondary, quota_model = extract_rpc_quota(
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

    def ingest_event(self, payload: dict[str, Any]) -> ToolStatus:
        """Accept AGY statusLine payloads, lifecycle hooks, and localhost LS handoff."""
        now = utc_now()
        self._last_hook_at = now
        event = str(payload.get("event") or "status_update").lower()

        raw_sl = payload.get("raw_statusline")
        if not isinstance(raw_sl, dict) and (
            "quota" in payload or "context_window" in payload
        ):
            raw_sl = payload

        ls_addr = payload.get("ls_address")
        csrf = payload.get("csrf_token")
        if (
            isinstance(ls_addr, str)
            and isinstance(csrf, str)
            and csrf.strip()
        ):
            norm = normalize_base_url(ls_addr)
            if norm is not None:
                self._hook_endpoint = (norm, csrf.strip())

        cwd_val = payload.get("cwd")
        if not cwd_val and isinstance(raw_sl, dict):
            ws = raw_sl.get("workspace")
            if isinstance(ws, dict):
                cwd_val = ws.get("current_dir") or ws.get("project_dir")
        if isinstance(cwd_val, str) and cwd_val.strip():
            self._last_cwd = Path(cwd_val.strip())

        tr_val = payload.get("transcript_path") or (
            raw_sl.get("transcript_path") if isinstance(raw_sl, dict) else None
        )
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

        raw_model = payload.get("active_model")
        if isinstance(raw_model, str):
            raw_model = _humanize_ag_model(raw_model) or raw_model
        sl_model: str | None = None
        detail_updates: dict[str, Any] = {
            "last_activity_at": now,
            "current_action": current_action,
        }
        primary = self._status.primary_quota
        secondary = self._status.secondary_quota

        if isinstance(raw_sl, dict):
            model_obj = raw_sl.get("model")
            if isinstance(model_obj, dict):
                m_disp = model_obj.get("display_name") or model_obj.get("id")
                if isinstance(m_disp, str) and m_disp.strip():
                    sl_model = truncate_text(_humanize_ag_model(m_disp) or m_disp, 28)

            if isinstance(raw_sl.get("version"), str) and raw_sl["version"].strip():
                detail_updates["cli_version"] = raw_sl["version"].strip()

            ctx_obj = raw_sl.get("context_window")
            if isinstance(ctx_obj, dict):
                used_pct = ctx_obj.get("used_percentage")
                if used_pct is not None:
                    try:
                        detail_updates["context_used_percent"] = float(used_pct)
                    except (TypeError, ValueError):
                        pass
                cur_u = ctx_obj.get("current_usage")
                win_size = ctx_obj.get("context_window_size")
                tot_in = ctx_obj.get("total_input_tokens")
                tot_out = ctx_obj.get("total_output_tokens")
                if isinstance(tot_in, (int, float)) or isinstance(tot_out, (int, float)):
                    detail_updates["tokens_session"] = int(tot_in or 0) + int(tot_out or 0)
                if isinstance(cur_u, dict) and isinstance(win_size, (int, float)) and win_size > 0:
                    cur_ctx = (
                        int(cur_u.get("input_tokens") or 0)
                        + int(cur_u.get("cache_creation_input_tokens") or 0)
                        + int(cur_u.get("cache_read_input_tokens") or 0)
                    )
                    if cur_ctx > 0:
                        win_txt = format_compact_tokens(int(win_size)).replace(".0", "")
                        detail_updates["context_tokens_text"] = (
                            f"{format_compact_tokens(cur_ctx)}/{win_txt}"
                        )

            cost_obj = raw_sl.get("cost")
            if isinstance(cost_obj, dict) and cost_obj.get("total_usd") is not None:
                try:
                    detail_updates["cost_session_usd"] = round(float(cost_obj["total_usd"]), 2)
                except (TypeError, ValueError):
                    pass

            sl_pri, sl_sec = extract_statusline_quotas(
                raw_sl,
                sl_model or raw_model or self._status.active_model,
                now,
            )
            if sl_pri is not None:
                primary = sl_pri
            if sl_sec is not None:
                secondary = sl_sec

        details, tr_model = self._enrich_details(
            self._status.details.model_copy(update=detail_updates)
        )
        # Re-apply explicit statusline fields that transcript may lag behind on
        re_apply: dict[str, Any] = {}
        for k in ("context_used_percent", "context_tokens_text", "cost_session_usd", "cli_version"):
            if k in detail_updates:
                re_apply[k] = detail_updates[k]
        if re_apply:
            details = details.model_copy(update=re_apply)

        src_mode = (
            "statusline"
            if isinstance(raw_sl, dict)
            else (
                "hook"
                if self._status.source_mode in {"none", "local_rpc"}
                else self._status.source_mode
            )
        )

        self._status = self._status.model_copy(
            update={
                "connection": ConnectionState.online,
                "activity": activity,
                "activity_since": activity_since,
                "active_model": sl_model
                or truncate_text(raw_model, 28)
                or tr_model
                or self._status.active_model,
                "primary_quota": primary,
                "secondary_quota": secondary,
                "last_updated": now,
                "source_mode": src_mode,
                "error_message": None,
                "details": details,
            }
        )
        return self._status
