# Data Model: Thermalright Grand Vision 360 AI Usage Panel

**Feature**: `001-thermalright-ai-panel`  
**Date**: 2026-11-30  
**Spec**: [spec.md](./spec.md)

All entities are strongly typed, serializable to JSON for the local Control Studio API (`127.0.0.1:18480`) and persisted user profile storage, and cleanly decoupled from both collector mechanics and display transports.

---

## 1. Enumerations

| Enum | Values | Notes |
|---|---|---|
| `ToolId` | `claude_code`, `cursor`, `antigravity` | Monitored AI coding tools |
| `ConnectionState` | `online`, `stale`, `offline`, `unconfigured` | Data freshness / availability of a collector |
| `ActivityState` | `idle`, `thinking` | Drives animated dot-matrix loading indicator |
| `LayoutMode` | `overview`, `focus`, `hybrid` | 480x480 visual composition |
| `ThemeMode` | `white`, `dark` | `white` matches Grand Vision 360 ARGB WHITE |
| `OutputMode` | `trcc_coexist`, `direct_hardware` | Dual output target selection |
| `SimulationPreset` | `none`, `all_thinking`, `claude_thinking`, `high_quota`, `mixed_offline` | Built-in live visual testing presets |

---

## 2. Core Entities

### `QuotaWindow`

Represents a single usage/quota meter for a tool (for example, Claude Code's 5-hour rolling window or 7-day weekly window, Cursor's monthly period, or Antigravity's active model pool).

| Field | Type | Default / Constraints | Description |
|---|---|---|---|
| `label` | `str` | Required, max 24 chars | Short display label (e.g., `"5h"`, `"7d"`, `"Pro"`, `"Gemini"`) |
| `used_percent` | `float \| None` | `0.0` .. `100.0` or `None` | Percentage used (`None` if unknown/unconfigured) |
| `resets_at` | `datetime \| None` | UTC ISO-8601 | Next quota reset timestamp for countdown display |
| `detail_text` | `str \| None` | Optional, max 32 chars | Compact secondary info (e.g., `"$1.42"`, `"142/500"`, `"Ctx 38%"`) |

**Validation Rules**:
- If `used_percent` is provided, clamp to `[0.0, 100.0]`.
- `resets_at` in the past renders as `"Resetting"` / `"0m"` rather than negative duration.

---

### `ToolStatus`

Canonical snapshot of one monitored AI tool's state consumed by all renderers and exposed via `/api/state`.

| Field | Type | Default / Constraints | Description |
|---|---|---|---|
| `tool_id` | `ToolId` | Required | Tool identifier |
| `display_name` | `str` | Required | Human-readable label (`"Claude Code"`, `"Cursor"`, `"Antigravity"`) |
| `icon_key` | `str` | Matches `tool_id` | Bundled brand icon identifier |
| `connection` | `ConnectionState` | `unconfigured` | Current collector health/freshness |
| `activity` | `ActivityState` | `idle` | Whether the model/agent is currently thinking |
| `activity_since` | `datetime \| None` | UTC | Timestamp when `thinking` started (for watchdog timeout) |
| `active_model` | `str \| None` | Optional, max 28 chars | Active model label if reported (e.g., `"Claude Sonnet"`, `"Gemini 4"`) |
| `primary_quota` | `QuotaWindow \| None` | `None` | Main quota bar rendered on compact/overview cards |
| `secondary_quota` | `QuotaWindow \| None` | `None` | Secondary bar (e.g., 7-day weekly limit or context window) |
| `last_updated` | `datetime \| None` | UTC | Timestamp of last successful data refresh |
| `source_mode` | `str` | `"none"` | Active signal source (`"hook"`, `"local_rpc"`, `"local_db"`, `"passive"`, `"simulated"`) |
| `error_message` | `str \| None` | `None` | Short non-sensitive diagnostic if `stale` or `offline` |

---

### `SystemTelemetry`

Optional PC hardware metrics snapshot for the `hybrid` layout.

| Field | Type | Default / Constraints | Description |
|---|---|---|---|
| `available` | `bool` | `False` | Whether host metrics were successfully read |
| `cpu_percent` | `float \| None` | `0.0` .. `100.0` | CPU utilization percentage |
| `cpu_temp_c` | `float \| None` | `None` if sensor unavailable | CPU temperature in Celsius |
| `gpu_percent` | `float \| None` | `0.0` .. `100.0` or `None` | GPU utilization percentage |
| `gpu_temp_c` | `float \| None` | `None` if sensor unavailable | GPU temperature in Celsius |
| `ram_percent` | `float \| None` | `0.0` .. `100.0` | System memory utilization percentage |
| `last_updated` | `datetime \| None` | UTC | Snapshot timestamp |

---

### `DashboardProfile`

Persisted user configuration stored locally (e.g., `%APPDATA%\statusbar\profile.json` or configurable path) and hot-updated via `PATCH /api/profile`.

| Field | Type | Default | Constraints / Notes |
|---|---|---|---|
| `layout` | `LayoutMode` | `overview` | Active 480x480 layout |
| `theme` | `ThemeMode` | `white` | Default `white` for ARGB WHITE build |
| `output_mode` | `OutputMode` | `trcc_coexist` | Safe default until user switches to `direct_hardware` |
| `enabled_tools` | `list[ToolId]` | `["claude_code", "cursor", "antigravity"]` | Non-empty list, preserved display order |
| `show_pc_telemetry` | `bool` | `True` | Shows CPU/GPU strip in `hybrid` (or footer if desired) |
| `show_reset_timers` | `bool` | `True` | Toggle countdown labels |
| `show_preview_window` | `bool` | `False` | Optional borderless 480x480 `tkinter` preview window |
| `thinking_timeout_sec` | `int` | `120` | `15` .. `900` seconds before stuck `thinking` resets |
| `active_fps` | `int` | `12` | `10` .. `30` FPS while any tool is `thinking` |
| `idle_fps` | `int` | `1` | `1` .. `5` FPS while all tools are `idle` |
| `jpeg_quality` | `int` | `90` | `60` .. `98` for USB JPEG frame payload |
| `usb_vid` | `int` | `0x87AD` | Thermalright Grand Vision VID (`34733`) |
| `usb_pid` | `int` | `0x70DB` | Thermalright Grand Vision PID (`28891`) |
| `bind_host` | `str` | `"127.0.0.1"` | Locked to localhost |
| `bind_port` | `int` | `18480` | `1024` .. `65535` |

---

### `SimulationState`

In-memory override state allowing instant testing of layouts, themes, high-usage colors, and dot animations without waiting for live API quota shifts.

| Field | Type | Default | Description |
|---|---|---|---|
| `enabled` | `bool` | `False` | When `True`, simulated overrides overlay live collector snapshots |
| `preset` | `SimulationPreset` | `none` | Named quick preset |
| `overrides` | `dict[ToolId, ToolStatus]` | `{}` | Optional per-tool manual overrides |

---

### `TransportHealth`

Live status of the output transport layer, surfaced at `/api/health` and in Control Studio.

| Field | Type | Default | Description |
|---|---|---|---|
| `requested_mode` | `OutputMode` | `trcc_coexist` | Mode configured in `DashboardProfile` |
| `active_mode` | `OutputMode` | `trcc_coexist` | Actual active mode (may differ during fallback) |
| `connected` | `bool` | `True` | `True` when active transport can emit frames |
| `fallback_active` | `bool` | `False` | `True` if `direct_hardware` fell back due to TRCC contention/missing USB |
| `device_label` | `str` | `"Preview / TRCC Screen Cast"` | Human-readable target label (e.g., `"Thermalright 87AD:70DB"`) |
| `last_error` | `str \| None` | `None` | Actionable reason if USB failed (e.g., `"USB interface busy (close TRCC or check WinUSB driver)"`) |
| `frames_sent` | `int` | `0` | Total frames transmitted since startup/reconnect |
| `current_fps` | `float` | `1.0` | Current adaptive loop cadence |

---

## 3. State Transitions

### A. Per-Tool Activity State (`ActivityState`)

```text
  [idle] ──(hook start / RPC RUN_STATE_RUNNING / sim thinking)──▶ [thinking]
    ▲                                                                 │
    └────(hook stop / RPC RUN_STATE_IDLE / timeout >= thinking_timeout_sec)────┘
```

- Entering `thinking` records `activity_since = now_utc` (if not already `thinking`) and wakes the render loop immediately to `active_fps`.
- Receiving a heartbeat/tool event while `thinking` refreshes `activity_since = now_utc`.
- If `now_utc - activity_since >= thinking_timeout_sec`, the engine automatically resets `activity = idle` and clears `activity_since`.

### B. Output Transport State (`TransportHealth`)

```text
  [trcc_coexist] ◀──(user switches to trcc_coexist)── [direct_hardware: connected]
        │                                                       ▲         │
        │ (user switches to direct_hardware)                    │         │ (USBError / TRCC lock / unplug)
        ▼                                                       │         ▼
  [probe 87AD:70DB] ──(success)─────────────────────────────────┘   [fallback: trcc_coexist]
        │                                                                 │
        └──(busy / missing / WinUSB error)────────────────────────────────┴──(periodic retry every 5s)
```

- Hardware contention or disconnect **never** terminates the application: `fallback_active` becomes `True`, `last_error` explains the conflict, preview streaming continues uninterrupted, and a background reconnect attempt runs every 5 seconds while `requested_mode == direct_hardware`.
