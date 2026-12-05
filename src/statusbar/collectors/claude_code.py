"""Local Claude Code status collector (statusLine + hooks + OAuth usage + JSONL insights)."""

from __future__ import annotations

import json
import time
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

import httpx

from statusbar.collectors.base import degrade_status, truncate_text
from statusbar.collectors.local_insights import (
    detect_cli_version,
    format_compact_tokens,
    inspect_claude_jsonl_usage,
    inspect_claude_latest_session,
    inspect_claude_recent_activity,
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


def _parse_epoch_or_iso(value: Any) -> datetime | None:
    if value is None:
        return None
    if isinstance(value, (int, float)):
        return datetime.fromtimestamp(float(value), tz=UTC)
    if isinstance(value, str):
        try:
            dt = datetime.fromisoformat(value.replace("Z", "+00:00"))
            return dt if dt.tzinfo is not None else dt.replace(tzinfo=UTC)
        except ValueError:
            return None
    return None


# How long a statusLine payload keeps precedence over the transcript scan.
_STATUSLINE_FRESH_SEC = 120.0


class ClaudeCodeCollector:
    """Collects Claude Code quota via hooks, OAuth usage endpoint, and local JSONL insights."""

    def __init__(
        self,
        claude_dir: Path | None = None,
        http_client: httpx.Client | None = None,
        oauth_poll_interval_sec: float = 120.0,
        utc_offset: timedelta | None = None,
    ) -> None:
        self._claude_dir = claude_dir or (Path.home() / ".claude")
        self._client = http_client
        self._oauth_poll_interval_sec = oauth_poll_interval_sec
        # Local zone for today/month totals (None: this machine's current offset).
        self._utc_offset = utc_offset
        self._status = ToolStatus.default_for(ToolId.claude_code)
        self._has_live_event = False
        self._last_rate_limit_at: datetime | None = None
        self._last_cwd: Path | None = None
        self._next_oauth_poll_ts = 0.0
        # Last statusLine payload: the only live source of model and context window.
        self._statusline_at: datetime | None = None

    @property
    def name(self) -> ToolId:
        return ToolId.claude_code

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

    def _read_oauth_token(self) -> str | None:
        cred_path = self._claude_dir / ".credentials.json"
        try:
            if not cred_path.is_file():
                return None
            data = json.loads(cred_path.read_text(encoding="utf-8"))
        except Exception:
            return None
        if not isinstance(data, dict):
            return None
        oauth = data.get("claudeAiOauth")
        if not isinstance(oauth, dict):
            return None
        tok = oauth.get("accessToken")
        return tok.strip() if isinstance(tok, str) and tok.strip() else None

    def _poll_oauth_usage(
        self,
        version: str | None,
    ) -> tuple[QuotaWindow | None, QuotaWindow | None] | None:
        now_mono = time.monotonic()
        if now_mono < self._next_oauth_poll_ts:
            return None
        token = self._read_oauth_token()
        if not token:
            return None

        headers = {
            "Authorization": f"Bearer {token}",
            "anthropic-beta": "oauth-2025-04-20",
            "User-Agent": f"claude-code/{version or '2.1.0'}",
            "Accept": "application/json",
        }
        client = self._client or httpx.Client(timeout=3.0)
        try:
            resp = client.get("https://api.anthropic.com/api/oauth/usage", headers=headers)
            if resp.status_code == 429:
                self._next_oauth_poll_ts = time.monotonic() + 300.0
                return None
            resp.raise_for_status()
            payload = resp.json()
        except Exception:
            self._next_oauth_poll_ts = time.monotonic() + 60.0
            return None
        finally:
            if self._client is None:
                client.close()

        self._next_oauth_poll_ts = time.monotonic() + self._oauth_poll_interval_sec
        if not isinstance(payload, dict):
            return None

        p_quota: QuotaWindow | None = None
        five = payload.get("five_hour")
        if isinstance(five, dict):
            pct = five.get("utilization")
            if pct is None:
                pct = five.get("used_percentage")
            p_quota = QuotaWindow(
                label="5h",
                used_percent=pct,
                resets_at=_parse_epoch_or_iso(five.get("resets_at")),
            )

        s_quota: QuotaWindow | None = None
        seven = payload.get("seven_day")
        if isinstance(seven, dict):
            pct = seven.get("utilization")
            if pct is None:
                pct = seven.get("used_percentage")
            s_quota = QuotaWindow(
                label="7d",
                used_percent=pct,
                resets_at=_parse_epoch_or_iso(seven.get("resets_at")),
            )
        return p_quota, s_quota

    def _statusline_live(self, now: datetime) -> bool:
        return (
            self._statusline_at is not None
            and (now - self._statusline_at).total_seconds() < _STATUSLINE_FRESH_SEC
        )

    def _enrich_details(self, base: ToolDetails, now: datetime) -> tuple[ToolDetails, str | None]:
        eco = inspect_ecosystem_counts(ToolId.claude_code, home=self._claude_dir.parent)
        jsonl = inspect_claude_jsonl_usage(self._claude_dir, now=now, utc_offset=self._utc_offset)
        latest = inspect_claude_latest_session(self._claude_dir)
        if self._last_cwd is None and isinstance(latest.get("cwd"), str):
            cand = Path(latest["cwd"])
            try:
                if cand.is_dir():
                    self._last_cwd = cand
            except OSError:
                pass

        cwd_name, branch, modified = inspect_git_workspace(self._last_cwd)
        if branch is None and isinstance(latest.get("git_branch"), str):
            branch = latest["git_branch"]
        version = base.cli_version or latest.get("cli_version") or detect_cli_version("claude")

        recent = inspect_claude_recent_activity(self._claude_dir, now=now)
        updates: dict[str, Any] = {**eco, **jsonl, **recent}
        # Without a recent statusLine, the latest transcript is fresher than a cached
        # or previous-session value, so it wins.
        live = self._statusline_live(now)
        if (not live or base.context_used_percent is None) and latest.get(
            "context_used_percent"
        ) is not None:
            updates["context_used_percent"] = latest["context_used_percent"]
        if (not live or not base.context_tokens_text) and latest.get("context_tokens_text"):
            updates["context_tokens_text"] = latest["context_tokens_text"]
        if (not live or base.tokens_session is None) and latest.get("tokens_session") is not None:
            updates["tokens_session"] = latest["tokens_session"]
        if (not live or base.cost_session_usd is None) and latest.get(
            "cost_session_usd"
        ) is not None:
            updates["cost_session_usd"] = latest["cost_session_usd"]
        if version:
            updates["cli_version"] = version
        if cwd_name:
            updates["cwd_name"] = cwd_name
        elif isinstance(latest.get("cwd"), str):
            updates["cwd_name"] = Path(latest["cwd"]).name or latest["cwd"]
        if branch:
            updates["git_branch"] = branch
        if modified is not None:
            updates["git_modified"] = modified
        latest_model = truncate_text(latest.get("active_model"), 28)
        return base.model_copy(update=updates), latest_model

    def poll(self) -> ToolStatus:
        """Refresh local ecosystem/JSONL metadata and passive OAuth usage quotas."""
        now = utc_now()
        try:
            if not self._claude_dir.exists():
                if self._status.primary_quota is not None:
                    return self._status
                self._status = degrade_status(
                    None,
                    ToolId.claude_code,
                    "~/.claude not found",
                    unconfigured=True,
                    source_mode="passive",
                )
                return self._status

            details, latest_model = self._enrich_details(self._status.details, now)
            need_oauth = (
                self._status.primary_quota is None
                or self._status.primary_quota.used_percent is None
                or self._status.secondary_quota is None
                or self._last_rate_limit_at is None
                or (now - self._last_rate_limit_at).total_seconds() >= self._oauth_poll_interval_sec
            )
            oauth_res = self._poll_oauth_usage(details.cli_version) if need_oauth else None

            primary = self._status.primary_quota
            secondary = self._status.secondary_quota
            source_mode = self._status.source_mode

            if oauth_res is not None:
                o_pri, o_sec = oauth_res
                if o_pri is not None:
                    primary = o_pri.model_copy(
                        update={
                            "detail_text": primary.detail_text if primary else None,
                        }
                    )
                if o_sec is not None:
                    secondary = o_sec.model_copy(
                        update={
                            "detail_text": secondary.detail_text if secondary else None,
                        }
                    )
                if source_mode in {"none", "passive"}:
                    source_mode = "oauth"
            elif primary is None:
                settings_path = self._claude_dir / "settings.json"
                stats_path = self._claude_dir / "stats-cache.json"
                detail = "Hook ready"
                if stats_path.is_file():
                    try:
                        stats = json.loads(stats_path.read_text(encoding="utf-8"))
                        today_msgs = stats.get("totalMessages")
                        if isinstance(today_msgs, int):
                            detail = truncate_text(f"{today_msgs} msgs", 32) or detail
                    except Exception:
                        pass
                elif settings_path.is_file():
                    detail = "Configured"
                primary = QuotaWindow(label="5h", used_percent=None, detail_text=detail)
                source_mode = "passive"

            if source_mode == "none":
                source_mode = "passive"

            self._status = ToolStatus(
                tool_id=ToolId.claude_code,
                display_name=TOOL_DISPLAY_NAMES[ToolId.claude_code],
                icon_key=ToolId.claude_code.value,
                connection=ConnectionState.online,
                activity=self._status.activity,
                activity_since=self._status.activity_since,
                active_model=(self._status.active_model or latest_model)
                if self._statusline_live(now)
                else (latest_model or self._status.active_model),
                primary_quota=primary,
                secondary_quota=secondary,
                last_updated=now,
                source_mode=source_mode,
                details=details,
            )
            return self._status
        except Exception as exc:
            self._status = degrade_status(
                self._status,
                ToolId.claude_code,
                truncate_text(str(exc), 80) or "Claude poll failed",
                source_mode="passive",
            )
            return self._status

    def ingest_event(self, payload: dict[str, Any]) -> ToolStatus:
        """Ingest Claude Code hook or statusLine JSON payload."""
        now = utc_now()
        self._has_live_event = True
        event = str(payload.get("event") or "status_update").lower()

        details = self._status.details
        activity = self._status.activity
        activity_since = self._status.activity_since
        current_action = details.current_action

        if event in {"thinking_start", "thinking_heartbeat", "userpromptsubmit", "pretooluse"}:
            activity = ActivityState.thinking
            activity_since = now
            if isinstance(payload.get("current_action"), str) and payload["current_action"].strip():
                current_action = truncate_text(payload["current_action"], 48)
        elif event in {"thinking_stop", "stop"}:
            activity = ActivityState.idle
            activity_since = None
            current_action = None

        raw = payload.get("raw_statusline")
        if not isinstance(raw, dict):
            raw = payload if "rate_limits" in payload or "context_window" in payload else None

        cwd_val = payload.get("cwd")
        if not cwd_val and isinstance(raw, dict):
            ws = raw.get("workspace")
            if isinstance(ws, dict):
                cwd_val = ws.get("current_dir")
        if isinstance(cwd_val, str) and cwd_val.strip():
            self._last_cwd = Path(cwd_val.strip())

        active_model = self._status.active_model
        model_explicit = False
        if isinstance(payload.get("active_model"), str):
            active_model = truncate_text(payload["active_model"], 28)
            model_explicit = True

        primary = self._status.primary_quota
        secondary = self._status.secondary_quota
        detail_updates: dict[str, Any] = {
            "current_action": current_action,
            "last_activity_at": now
            if event in {"thinking_start", "thinking_heartbeat", "thinking_stop", "stop"}
            else details.last_activity_at,
        }
        if isinstance(payload.get("cli_version"), str) and payload["cli_version"].strip():
            detail_updates["cli_version"] = payload["cli_version"].strip()

        if raw is not None:
            if isinstance(raw.get("version"), str) and raw["version"].strip():
                detail_updates["cli_version"] = raw["version"].strip()

            model_obj = raw.get("model")
            if isinstance(model_obj, dict) and isinstance(model_obj.get("display_name"), str):
                active_model = truncate_text(model_obj["display_name"], 28)
                model_explicit = True
            if "model" in raw or "context_window" in raw:
                self._statusline_at = now

            cost_detail: str | None = None
            cost_obj = raw.get("cost")
            if isinstance(cost_obj, dict) and cost_obj.get("total_cost_usd") is not None:
                try:
                    sess_cost = float(cost_obj["total_cost_usd"])
                    detail_updates["cost_session_usd"] = round(sess_cost, 2)
                    cost_detail = truncate_text(f"${sess_cost:.2f}", 32)
                except (TypeError, ValueError):
                    pass

            ctx_detail: str | None = None
            ctx_obj = raw.get("context_window")
            if isinstance(ctx_obj, dict):
                used_pct = ctx_obj.get("used_percentage")
                if used_pct is not None:
                    try:
                        pct_f = float(used_pct)
                        detail_updates["context_used_percent"] = pct_f
                        ctx_detail = truncate_text(f"Ctx {pct_f:.0f}%", 32)
                    except (TypeError, ValueError):
                        pass

                in_tok = ctx_obj.get("total_input_tokens")
                out_tok = ctx_obj.get("total_output_tokens")
                win_size = ctx_obj.get("context_window_size")
                if isinstance(in_tok, (int, float)) or isinstance(out_tok, (int, float)):
                    sess_tok = int(in_tok or 0) + int(out_tok or 0)
                    detail_updates["tokens_session"] = sess_tok
                    if isinstance(win_size, (int, float)) and win_size > 0:
                        detail_updates["context_tokens_text"] = (
                            f"{format_compact_tokens(sess_tok)}/{format_compact_tokens(int(win_size))}"
                        )

            limits = raw.get("rate_limits")
            if isinstance(limits, dict):
                self._last_rate_limit_at = now
                five_hr = limits.get("five_hour")
                if isinstance(five_hr, dict):
                    primary = QuotaWindow(
                        label="5h",
                        used_percent=five_hr.get("used_percentage"),
                        resets_at=_parse_epoch_or_iso(five_hr.get("resets_at")),
                        detail_text=cost_detail,
                    )
                seven_day = limits.get("seven_day")
                if isinstance(seven_day, dict):
                    secondary = QuotaWindow(
                        label="7d",
                        used_percent=seven_day.get("used_percentage"),
                        resets_at=_parse_epoch_or_iso(seven_day.get("resets_at")),
                        detail_text=ctx_detail,
                    )
                elif ctx_detail is not None:
                    secondary = QuotaWindow(
                        label="Ctx",
                        used_percent=ctx_obj.get("used_percentage")
                        if isinstance(ctx_obj, dict)
                        else None,
                        detail_text=ctx_detail,
                    )
            elif ctx_detail is not None:
                primary = primary or QuotaWindow(
                    label="Ctx",
                    used_percent=ctx_obj.get("used_percentage")
                    if isinstance(ctx_obj, dict)
                    else None,
                    detail_text=cost_detail or ctx_detail,
                )

        if payload.get("primary_used_percent") is not None:
            primary = QuotaWindow(
                label=primary.label if primary else "5h",
                used_percent=payload.get("primary_used_percent"),
                resets_at=_parse_epoch_or_iso(payload.get("resets_at"))
                or (primary.resets_at if primary else None),
                detail_text=truncate_text(payload.get("detail_text"), 32)
                or (primary.detail_text if primary else None),
            )

        updated_details, latest_model = self._enrich_details(
            details.model_copy(update=detail_updates), now
        )
        self._status = ToolStatus(
            tool_id=ToolId.claude_code,
            display_name=TOOL_DISPLAY_NAMES[ToolId.claude_code],
            icon_key=ToolId.claude_code.value,
            connection=ConnectionState.online,
            activity=activity,
            activity_since=activity_since,
            active_model=(active_model or latest_model)
            if model_explicit or self._statusline_live(now)
            else (latest_model or active_model),
            primary_quota=primary,
            secondary_quota=secondary,
            last_updated=now,
            source_mode="hook",
            error_message=None,
            details=updated_details,
        )
        return self._status
