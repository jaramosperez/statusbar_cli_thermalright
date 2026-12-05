"""Local Cursor IDE collector (read-only state.vscdb token + usage API + hooks)."""

from __future__ import annotations

import os
import shutil
import sqlite3
import tempfile
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import httpx

from statusbar.collectors.base import degrade_status, truncate_text
from statusbar.collectors.local_insights import inspect_ecosystem_counts, inspect_git_workspace
from statusbar.models import (
    ActivityState,
    ConnectionState,
    QuotaWindow,
    ToolDetails,
    ToolId,
    ToolStatus,
    utc_now,
)


def default_cursor_db_path() -> Path:
    """Return Cursor's local state.vscdb path on Windows/POSIX."""
    appdata = os.environ.get("APPDATA")
    if appdata:
        return Path(appdata) / "Cursor" / "User" / "globalStorage" / "state.vscdb"
    return Path.home() / ".config" / "Cursor" / "User" / "globalStorage" / "state.vscdb"


def _next_month_reset(start_iso: str | None) -> datetime | None:
    if not start_iso:
        return None
    try:
        start = datetime.fromisoformat(start_iso.replace("Z", "+00:00"))
        if start.tzinfo is None:
            start = start.replace(tzinfo=UTC)
        year = start.year + (1 if start.month == 12 else 0)
        month = 1 if start.month == 12 else start.month + 1
        day = min(start.day, 28)
        return start.replace(year=year, month=month, day=day)
    except ValueError:
        return None


class CursorCollector:
    """Collects Cursor quota from local IDE state and activity from local hooks."""

    def __init__(
        self,
        db_path: Path | None = None,
        http_client: httpx.Client | None = None,
        api_key: str | None = None,
    ) -> None:
        self._db_path = db_path or default_cursor_db_path()
        self._client = http_client
        self._api_key = api_key or os.environ.get("CURSOR_API_KEY")
        self._status = ToolStatus.default_for(ToolId.cursor)
        self._last_cwd: Path | None = None

    def _enrich_details(self, base: ToolDetails) -> ToolDetails:
        eco = inspect_ecosystem_counts(ToolId.cursor)
        cwd_name, branch, modified = inspect_git_workspace(self._last_cwd)
        updates: dict[str, Any] = {**eco}
        if cwd_name:
            updates["cwd_name"] = cwd_name
        if branch:
            updates["git_branch"] = branch
        if modified is not None:
            updates["git_modified"] = modified
        return base.model_copy(update=updates)

    @property
    def name(self) -> ToolId:
        return ToolId.cursor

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

    def _read_local_token(self) -> str | None:
        if not self._db_path.is_file():
            return None
        with tempfile.TemporaryDirectory() as tmpdir:
            copy_path = Path(tmpdir) / "state.vscdb"
            shutil.copy2(self._db_path, copy_path)
            conn = sqlite3.connect(f"file:{copy_path}?mode=ro", uri=True, timeout=1.0)
            try:
                cur = conn.execute(
                    "SELECT value FROM ItemTable WHERE key = 'cursorAuth/accessToken' LIMIT 1"
                )
                row = cur.fetchone()
                if row and isinstance(row[0], str) and row[0].strip():
                    return row[0].strip()
            finally:
                conn.close()
        return None

    def _parse_usage_json(self, data: dict[str, Any]) -> tuple[QuotaWindow, str | None]:
        # Individual cursor.com/api/usage shape:
        # {"gpt-4": {"numRequests": X, "maxRequestUsage": Y}, "startOfMonth": "..."}
        gpt4 = data.get("gpt-4")
        if isinstance(gpt4, dict):
            used = gpt4.get("numRequests") or 0
            limit = gpt4.get("maxRequestUsage")
            pct = (float(used) / float(limit) * 100.0) if limit else None
            detail = f"{int(used)}/{int(limit)}" if limit else f"{int(used)} reqs"
            return (
                QuotaWindow(
                    label="Pro",
                    used_percent=pct,
                    resets_at=_next_month_reset(data.get("startOfMonth")),
                    detail_text=truncate_text(detail, 32),
                ),
                None,
            )

        # Alternative period usage shape
        indiv = data.get("individualUsage")
        if isinstance(indiv, dict) and isinstance(indiv.get("plan"), dict):
            plan = indiv["plan"]
            used = float(plan.get("used", 0.0))
            limit = float(plan.get("limit", 0.0))
            pct = (used / limit * 100.0) if limit > 0 else None
            return (
                QuotaWindow(
                    label="Plan",
                    used_percent=pct,
                    resets_at=_next_month_reset(data.get("billingCycleEnd")),
                    detail_text=truncate_text(f"{int(used)}/{int(limit)}", 32) if limit else None,
                ),
                None,
            )

        return (
            QuotaWindow(label="Cursor", used_percent=None, detail_text="Active"),
            None,
        )

    def poll(self) -> ToolStatus:
        """Poll Cursor local session usage or Team Admin API without touching user prompts."""
        now = utc_now()
        try:
            if self._api_key:
                client = self._client or httpx.Client(timeout=3.0)
                try:
                    resp = client.post(
                        "https://api.cursor.com/teams/spend",
                        auth=(self._api_key, ""),
                        json={"page": 1, "pageSize": 10},
                    )
                    resp.raise_for_status()
                    payload = resp.json()
                finally:
                    if self._client is None:
                        client.close()

                members = [m for m in (payload.get("teamMemberSpend") or []) if isinstance(m, dict)]
                total_cents = sum(int(m.get("spendCents", 0)) for m in members)
                limit_cents = max(
                    (int(m.get("hardLimitOverrideDollars", 0)) * 100 for m in members),
                    default=0,
                )
                pct = (total_cents / limit_cents * 100.0) if limit_cents > 0 else None
                self._status = self._status.model_copy(
                    update={
                        "connection": ConnectionState.online,
                        "primary_quota": QuotaWindow(
                            label="Team",
                            used_percent=pct,
                            detail_text=truncate_text(f"${total_cents / 100:.2f}", 32),
                        ),
                        "last_updated": now,
                        "source_mode": "team_api",
                        "error_message": None,
                    }
                )
                return self._status

            if not self._db_path.is_file():
                self._status = degrade_status(
                    None,
                    ToolId.cursor,
                    "Cursor state.vscdb not found",
                    unconfigured=True,
                    source_mode="local_db",
                )
                return self._status

            token = self._read_local_token()
            if not token:
                self._status = degrade_status(
                    self._status,
                    ToolId.cursor,
                    "No local Cursor session token",
                    unconfigured=True,
                    source_mode="local_db",
                )
                return self._status

            client = self._client or httpx.Client(timeout=3.0)
            try:
                resp = client.get(
                    "https://cursor.com/api/usage",
                    headers={"Authorization": f"Bearer {token}"},
                )
                resp.raise_for_status()
                usage_data = resp.json()
            finally:
                if self._client is None:
                    client.close()

            quota, model_name = self._parse_usage_json(usage_data)
            self._status = self._status.model_copy(
                update={
                    "connection": ConnectionState.online,
                    "active_model": model_name or self._status.active_model,
                    "primary_quota": quota,
                    "last_updated": now,
                    "source_mode": "local_db",
                    "error_message": None,
                    "details": self._enrich_details(self._status.details),
                }
            )
            return self._status
        except httpx.HTTPStatusError as exc:
            code = exc.response.status_code
            short_msg = (
                "Session expired (401)"
                if code == 401
                else ("Auth required (403)" if code == 403 else f"HTTP {code}")
            )
            self._status = degrade_status(
                self._status,
                ToolId.cursor,
                short_msg,
                source_mode="local_db",
            )
            return self._status
        except Exception as exc:
            self._status = degrade_status(
                self._status,
                ToolId.cursor,
                truncate_text(str(exc), 80) or "Cursor poll error",
                source_mode="local_db",
            )
            return self._status

    def ingest_event(self, payload: dict[str, Any]) -> ToolStatus:
        """Process inbound Cursor lifecycle hook events."""
        now = utc_now()
        event = str(payload.get("event") or "status_update").lower()
        activity = self._status.activity
        activity_since = self._status.activity_since

        if isinstance(payload.get("cwd"), str) and payload["cwd"].strip():
            self._last_cwd = Path(payload["cwd"].strip())

        if event in {"thinking_start", "thinking_heartbeat", "beforesubmitprompt"}:
            activity = ActivityState.thinking
            activity_since = now
        elif event in {"thinking_stop", "stop"}:
            activity = ActivityState.idle
            activity_since = None

        primary = self._status.primary_quota
        if payload.get("primary_used_percent") is not None:
            primary = QuotaWindow(
                label=primary.label if primary else "Pro",
                used_percent=payload.get("primary_used_percent"),
                detail_text=truncate_text(payload.get("detail_text"), 32)
                or (primary.detail_text if primary else None),
            )

        src_mode = "hook" if self._status.source_mode == "none" else self._status.source_mode
        updated_details = self._enrich_details(
            self._status.details.model_copy(
                update={
                    "last_activity_at": now,
                    "current_action": truncate_text(payload.get("current_action"), 48),
                }
            )
        )
        self._status = self._status.model_copy(
            update={
                "connection": ConnectionState.online
                if self._status.connection == ConnectionState.unconfigured
                else self._status.connection,
                "activity": activity,
                "activity_since": activity_since,
                "active_model": truncate_text(payload.get("active_model"), 28)
                or self._status.active_model,
                "primary_quota": primary,
                "last_updated": now,
                "source_mode": src_mode,
                "error_message": None,
                "details": updated_details,
            }
        )
        return self._status
