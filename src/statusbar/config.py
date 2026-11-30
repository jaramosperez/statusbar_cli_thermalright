"""Local JSON persistence for DashboardProfile and cached last-known tool status."""

from __future__ import annotations

import json
import os
from pathlib import Path
from typing import Any

from statusbar.models import (
    ActivityState,
    ConnectionState,
    DashboardProfile,
    ToolId,
    ToolStatus,
)


def default_profile_path() -> Path:
    """Return the user-local path for persisting DashboardProfile."""
    appdata = os.environ.get("APPDATA")
    if appdata:
        return Path(appdata) / "statusbar" / "profile.json"
    return Path.home() / ".config" / "statusbar" / "profile.json"


def load_profile(path: Path | None = None) -> DashboardProfile:
    """Load persisted profile from disk, returning defaults if absent or corrupt."""
    target = path or default_profile_path()
    if not target.is_file():
        return DashboardProfile()
    try:
        raw = target.read_text(encoding="utf-8")
        return DashboardProfile.model_validate_json(raw)
    except Exception:
        return DashboardProfile()


def save_profile(profile: DashboardProfile, path: Path | None = None) -> Path:
    """Atomically write DashboardProfile to disk."""
    target = path or default_profile_path()
    target.parent.mkdir(parents=True, exist_ok=True)
    tmp_path = target.with_suffix(".json.tmp")
    tmp_path.write_text(profile.model_dump_json(indent=2), encoding="utf-8")
    os.replace(tmp_path, target)
    return target


def update_profile(
    current: DashboardProfile,
    patch: dict[str, Any],
    path: Path | None = None,
) -> DashboardProfile:
    """Validate partial profile updates and persist immediately."""
    merged = current.model_dump()
    merged.update(patch)
    updated = DashboardProfile.model_validate(merged)
    save_profile(updated, path)
    return updated


def default_state_cache_path(profile_path: Path | None = None) -> Path:
    """Return the user-local path for persisting last-known non-sensitive tool status."""
    base_dir = profile_path.parent if profile_path is not None else default_profile_path().parent
    return base_dir / "state_cache.json"


def _sanitize_for_cache(status: ToolStatus, *, force_stale: bool) -> ToolStatus:
    conn = (
        ConnectionState.stale
        if force_stale and status.connection == ConnectionState.online
        else status.connection
    )
    return status.model_copy(
        update={
            "connection": conn,
            "activity": ActivityState.idle,
            "activity_since": None,
            "details": status.details.model_copy(update={"current_action": None}),
        }
    )


def load_cached_tools(path: Path | None = None) -> dict[ToolId, ToolStatus]:
    """Load persisted last-known tool quotas as stale baseline statuses."""
    target = path or default_state_cache_path()
    if not target.is_file():
        return {}
    try:
        raw = json.loads(target.read_text(encoding="utf-8"))
    except Exception:
        return {}
    if not isinstance(raw, dict):
        return {}

    restored: dict[ToolId, ToolStatus] = {}
    for key, val in raw.items():
        if not isinstance(val, dict):
            continue
        try:
            tid = ToolId(key)
            status = ToolStatus.model_validate(val)
        except Exception:
            continue
        if status.source_mode == "simulated":
            continue
        restored[tid] = _sanitize_for_cache(status, force_stale=True)
    return restored


def save_cached_tools(
    tools: dict[ToolId, ToolStatus],
    path: Path | None = None,
) -> Path:
    """Atomically save non-simulated tool quotas/details without secrets or transient state."""
    target = path or default_state_cache_path()
    target.parent.mkdir(parents=True, exist_ok=True)
    payload: dict[str, Any] = {}
    for tid, status in tools.items():
        if status.source_mode == "simulated":
            continue
        has_useful_data = any(
            x is not None
            for x in (
                status.primary_quota,
                status.secondary_quota,
                status.active_model,
                status.details.context_used_percent,
            )
        )
        if not has_useful_data:
            continue
        payload[tid.value] = _sanitize_for_cache(status, force_stale=False).model_dump(
            mode="json"
        )

    tmp_path = target.with_suffix(".json.tmp")
    tmp_path.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    os.replace(tmp_path, target)
    return target
