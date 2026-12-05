"""Canonical Pydantic models, enumerations, and state helpers for Statusbar."""

from __future__ import annotations

from datetime import UTC, datetime
from enum import StrEnum
from typing import Any

from pydantic import BaseModel, Field, field_validator


def utc_now() -> datetime:
    """Return timezone-aware current UTC datetime."""
    return datetime.now(UTC)


class ToolId(StrEnum):
    """Monitored AI coding tools."""

    claude_code = "claude_code"
    cursor = "cursor"
    antigravity = "antigravity"


class ConnectionState(StrEnum):
    """Data freshness and availability of a collector."""

    online = "online"
    stale = "stale"
    offline = "offline"
    unconfigured = "unconfigured"


class ActivityState(StrEnum):
    """Real-time execution state driving animated thinking dots."""

    idle = "idle"
    thinking = "thinking"


class LayoutMode(StrEnum):
    """Supported 480x480 dashboard layouts."""

    terminal = "terminal"
    overview = "overview"
    focus = "focus"
    hybrid = "hybrid"
    dashboard = "dashboard"  # Rust only; Python renders the terminal layout


class TerminalViewMode(StrEnum):
    """Adaptive density mode for the Terminal CLI layout."""

    auto = "auto"
    multi = "multi"
    detail = "detail"


class ThemeMode(StrEnum):
    """Color themes tailored for white or dark builds."""

    white = "white"
    dark = "dark"


class OutputMode(StrEnum):
    """Display output transport selection."""

    trcc_coexist = "trcc_coexist"
    direct_hardware = "direct_hardware"


class UsbFrameFormat(StrEnum):
    """Pixel payload encoding for Thermalright 87AD:70DB USB frames."""

    jpeg = "jpeg"
    rgb565 = "rgb565"
    rgb565_be = "rgb565_be"


class SimulationPreset(StrEnum):
    """Built-in visual experimentation presets."""

    none = "none"
    all_thinking = "all_thinking"
    claude_thinking = "claude_thinking"
    high_quota = "high_quota"
    mixed_offline = "mixed_offline"


TOOL_DISPLAY_NAMES: dict[ToolId, str] = {
    ToolId.claude_code: "Claude Code",
    ToolId.cursor: "Cursor",
    ToolId.antigravity: "Antigravity",
}


class QuotaWindow(BaseModel):
    """Single usage/quota meter for an AI tool."""

    label: str = Field(min_length=1, max_length=24)
    used_percent: float | None = Field(default=None)
    resets_at: datetime | None = Field(default=None)
    detail_text: str | None = Field(default=None, max_length=32)

    @field_validator("used_percent", mode="before")
    @classmethod
    def _clamp_used_percent(cls, value: Any) -> float | None:
        if value is None:
            return None
        num = float(value)
        if num < 0.0:
            return 0.0
        if num > 100.0:
            return 100.0
        return round(num, 2)


class ToolDetails(BaseModel):
    """Extended local telemetry for Single-Agent Deep HUD rendering."""

    cli_version: str | None = None
    context_used_percent: float | None = None
    context_tokens_text: str | None = None
    cwd_name: str | None = None
    git_branch: str | None = None
    git_modified: int | None = None
    current_action: str | None = None
    last_activity_at: datetime | None = None
    plugins_count: int | None = None
    skills_count: int | None = None
    agents_count: int | None = None
    mcps_count: int | None = None
    hooks_count: int | None = None
    tokens_session: int | None = None
    tokens_today: int | None = None
    tokens_month: int | None = None
    cost_session_usd: float | None = None
    cost_today_usd: float | None = None
    cost_month_usd: float | None = None
    # Last 60 min in 5-min buckets (tokens, oldest first) and its estimated cost.
    activity_buckets: list[int] | None = None
    cost_last_hour_usd: float | None = None

    @field_validator("context_used_percent", mode="before")
    @classmethod
    def _clamp_context_percent(cls, value: Any) -> float | None:
        if value is None:
            return None
        num = float(value)
        if num < 0.0:
            return 0.0
        if num > 100.0:
            return 100.0
        return round(num, 2)


class ToolStatus(BaseModel):
    """Canonical snapshot of a monitored AI tool's status."""

    tool_id: ToolId
    display_name: str
    icon_key: str
    connection: ConnectionState = ConnectionState.unconfigured
    activity: ActivityState = ActivityState.idle
    activity_since: datetime | None = None
    active_model: str | None = Field(default=None, max_length=28)
    primary_quota: QuotaWindow | None = None
    secondary_quota: QuotaWindow | None = None
    last_updated: datetime | None = None
    source_mode: str = "none"
    error_message: str | None = None
    details: ToolDetails = Field(default_factory=ToolDetails)

    @classmethod
    def default_for(cls, tool_id: ToolId) -> ToolStatus:
        """Create an unconfigured baseline status for the given tool."""
        return cls(
            tool_id=tool_id,
            display_name=TOOL_DISPLAY_NAMES[tool_id],
            icon_key=tool_id.value,
        )


def apply_thinking_watchdog(
    status: ToolStatus,
    now: datetime,
    timeout_sec: int,
) -> ToolStatus:
    """Revert a stuck `thinking` indicator to `idle` if timeout_sec elapsed."""
    if status.activity != ActivityState.thinking or status.activity_since is None:
        return status
    elapsed = (now - status.activity_since).total_seconds()
    if elapsed >= timeout_sec:
        updated_details = status.details.model_copy(
            update={"last_activity_at": now, "current_action": None}
        )
        return status.model_copy(
            update={
                "activity": ActivityState.idle,
                "activity_since": None,
                "details": updated_details,
            }
        )
    return status


class SystemTelemetry(BaseModel):
    """Optional host PC hardware metrics snapshot for hybrid layouts."""

    available: bool = False
    cpu_percent: float | None = Field(default=None, ge=0.0, le=100.0)
    cpu_temp_c: float | None = None
    gpu_percent: float | None = Field(default=None, ge=0.0, le=100.0)
    gpu_temp_c: float | None = None
    ram_percent: float | None = Field(default=None, ge=0.0, le=100.0)
    last_updated: datetime | None = None


class DashboardProfile(BaseModel):
    """Persisted user configuration for layouts, themes, pacing, and output."""

    layout: LayoutMode = LayoutMode.terminal
    theme: ThemeMode = ThemeMode.dark
    output_mode: OutputMode = OutputMode.trcc_coexist
    enabled_tools: list[ToolId] = Field(
        default_factory=lambda: [
            ToolId.claude_code,
            ToolId.cursor,
            ToolId.antigravity,
        ],
        min_length=1,
    )
    show_pc_telemetry: bool = True
    show_reset_timers: bool = True
    show_preview_window: bool = False
    terminal_view: TerminalViewMode = TerminalViewMode.auto
    single_focus_cooldown_sec: int = Field(default=25, ge=0, le=300)
    show_terminal_quote: bool = False
    thinking_timeout_sec: int = Field(default=120, ge=15, le=900)
    active_fps: int = Field(default=12, ge=10, le=30)
    idle_fps: int = Field(default=1, ge=1, le=5)
    jpeg_quality: int = Field(default=90, ge=60, le=98)
    usb_format: UsbFrameFormat = UsbFrameFormat.jpeg
    usb_vid: int = Field(default=0x87AD, ge=0, le=0xFFFF)
    usb_pid: int = Field(default=0x70DB, ge=0, le=0xFFFF)
    bind_host: str = "127.0.0.1"
    bind_port: int = Field(default=18480, ge=1024, le=65535)

    @field_validator("bind_host")
    @classmethod
    def _validate_localhost_only(cls, value: str) -> str:
        allowed = {"127.0.0.1", "localhost", "::1"}
        if value not in allowed:
            raise ValueError(f"bind_host must stay local ({sorted(allowed)})")
        return value

    @field_validator("enabled_tools")
    @classmethod
    def _deduplicate_tools(cls, tools: list[ToolId]) -> list[ToolId]:
        seen: set[ToolId] = set()
        ordered: list[ToolId] = []
        for tool in tools:
            if tool not in seen:
                seen.add(tool)
                ordered.append(tool)
        if not ordered:
            raise ValueError("enabled_tools must contain at least one tool")
        return ordered


class SimulationState(BaseModel):
    """In-memory visual testing state overlaying live collectors when enabled."""

    enabled: bool = False
    preset: SimulationPreset = SimulationPreset.none
    overrides: dict[ToolId, ToolStatus] = Field(default_factory=dict)


class TransportHealth(BaseModel):
    """Live health and fallback state of the active frame transport."""

    requested_mode: OutputMode = OutputMode.trcc_coexist
    active_mode: OutputMode = OutputMode.trcc_coexist
    connected: bool = True
    fallback_active: bool = False
    device_label: str = "Preview / TRCC Screen Cast"
    last_error: str | None = None
    frames_sent: int = Field(default=0, ge=0)
    current_fps: float = Field(default=1.0, ge=0.0)


class EventPayload(BaseModel):
    """Inbound hook event payload posted to /api/events/{tool}."""

    event: str = "status_update"
    active_model: str | None = None
    raw_statusline: dict[str, Any] | None = None
    primary_used_percent: float | None = None
    resets_at: datetime | None = None
    detail_text: str | None = None
    cwd: str | None = None
    current_action: str | None = None
    cli_version: str | None = None
    ls_address: str | None = None
    csrf_token: str | None = None
    transcript_path: str | None = None
    conversation_id: str | None = None


class StateSnapshot(BaseModel):
    """Combined snapshot returned by GET /api/state."""

    tools: dict[ToolId, ToolStatus]
    telemetry: SystemTelemetry
    simulation: SimulationState


class CollectorDiagnostic(BaseModel):
    """Brief collector diagnostic exposed by GET /api/health."""

    connection: ConnectionState
    source_mode: str
    error_message: str | None = None
    """Error reported by the collector itself (redacted), e.g. HTTP 401 or missing creds."""
    last_updated: datetime | None = None
    poll_error: str | None = None
    """Unexpected exception raised by the last poll (redacted), cleared on success."""
    poll_error_at: datetime | None = None


class HealthResponse(BaseModel):
    """Combined health payload returned by GET /api/health."""

    transport: TransportHealth
    collectors: dict[ToolId, CollectorDiagnostic]
    log_file: str | None = None
