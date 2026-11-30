"""Shared collector protocol, countdown formatting, and stale degradation helpers."""

from __future__ import annotations

from datetime import UTC, datetime
from typing import Any, Protocol

from statusbar.models import (
    TOOL_DISPLAY_NAMES,
    ActivityState,
    ConnectionState,
    ToolId,
    ToolStatus,
)


class Collector(Protocol):
    """Interface implemented by every isolated AI tool collector."""

    @property
    def name(self) -> ToolId:
        """Unique identifier of the monitored tool."""
        ...

    def poll(self) -> ToolStatus:
        """Execute a bounded local poll and always return a valid ToolStatus."""
        ...

    def ingest_event(self, payload: dict[str, Any]) -> ToolStatus:
        """Process an inbound hook payload and update cached state immediately."""
        ...


def truncate_text(value: str | None, max_len: int) -> str | None:
    """Collapse newlines/extra whitespace and safely truncate text to max_len."""
    if value is None:
        return None
    stripped = " ".join(value.split())
    if len(stripped) <= max_len:
        return stripped
    if max_len <= 1:
        return stripped[:max_len]
    return stripped[: max_len - 1] + "…"


def format_countdown(resets_at: datetime | None, now: datetime | None = None) -> str:
    """Format a quota reset timestamp into a compact human-readable countdown."""
    if resets_at is None:
        return "--"
    ref = now or datetime.now(UTC)
    target = resets_at if resets_at.tzinfo is not None else resets_at.replace(tzinfo=UTC)
    delta_sec = int((target - ref).total_seconds())
    if delta_sec <= 0:
        return "Resetting"

    days, rem = divmod(delta_sec, 86400)
    hours, rem = divmod(rem, 3600)
    minutes = rem // 60

    if days > 0:
        return f"{days}d {hours}h"
    if hours > 0:
        return f"{hours}h {minutes:02d}m"
    if minutes > 0:
        return f"{minutes}m"
    return f"{delta_sec}s"


def degrade_status(
    previous: ToolStatus | None,
    tool_id: ToolId,
    error_message: str,
    *,
    unconfigured: bool = False,
    source_mode: str = "none",
) -> ToolStatus:
    """Map a collector error into stale (if prior quota exists) or offline/unconfigured."""
    if previous is not None and (
        previous.primary_quota is not None or previous.secondary_quota is not None
    ):
        return previous.model_copy(
            update={
                "connection": ConnectionState.stale,
                "error_message": error_message,
                "source_mode": previous.source_mode or source_mode,
            }
        )
    return ToolStatus(
        tool_id=tool_id,
        display_name=TOOL_DISPLAY_NAMES[tool_id],
        icon_key=tool_id.value,
        connection=ConnectionState.unconfigured if unconfigured else ConnectionState.offline,
        activity=ActivityState.idle,
        source_mode=source_mode,
        error_message=error_message,
    )
