# Contract: Local Control Studio & Stream API

**Feature**: `001-thermalright-ai-panel`  
**Base URL**: `http://127.0.0.1:18480` (strictly bound to localhost; never exposed on `0.0.0.0`)

---

## 1. Visual & Web Endpoints

| Method | Path | Content-Type | Purpose |
|---|---|---|---|
| `GET` | `/` | `text/html` | Interactive **Control Studio** UI (switch layout, theme, output mode, toggles, simulation presets, live preview, health diagnostics) |
| `GET` | `/canvas` | `text/html` | Frameless exact **480x480** live canvas page (`margin: 0; overflow: hidden`) designed for **TRCC Screen Cast** region/window capture |
| `GET` | `/api/frame.png` | `image/png` | Latest rendered 480x480 RGBA/RGB PNG frame (`Cache-Control: no-store`) |
| `GET` | `/api/stream.mjpeg` | `multipart/x-mixed-replace; boundary=frame` | Live adaptive-FPS MJPEG stream of the exact 480x480 rendered frames |

---

## 2. State & Configuration Endpoints

### `GET /api/state`

Returns combined tool statuses, optional PC telemetry, and current simulation flags.

**Response `200 OK`**:
```json
{
  "tools": {
    "claude_code": {
      "tool_id": "claude_code",
      "display_name": "Claude Code",
      "icon_key": "claude_code",
      "connection": "online",
      "activity": "thinking",
      "activity_since": "2026-11-30T22:00:00Z",
      "active_model": "Claude Sonnet",
      "primary_quota": {
        "label": "5h",
        "used_percent": 42.0,
        "resets_at": "2026-11-30T23:45:00Z",
        "detail_text": "$0.85"
      },
      "secondary_quota": {
        "label": "7d",
        "used_percent": 18.5,
        "resets_at": "2026-12-05T00:00:00Z",
        "detail_text": "Ctx 34%"
      },
      "last_updated": "2026-11-30T22:00:02Z",
      "source_mode": "hook",
      "error_message": null
    }
  },
  "telemetry": {
    "available": true,
    "cpu_percent": 24.5,
    "cpu_temp_c": 51.0,
    "gpu_percent": 12.0,
    "gpu_temp_c": 44.0,
    "ram_percent": 48.2,
    "last_updated": "2026-11-30T22:00:02Z"
  },
  "simulation": {
    "enabled": false,
    "preset": "none",
    "overrides": {}
  }
}
```

### `GET /api/profile`

Returns the persisted `DashboardProfile` JSON.

### `PATCH /api/profile`

Partially updates `DashboardProfile`, persists immediately to disk, wakes the render/transport engine, and returns the updated profile (`200 OK`) or `422 Unprocessable Entity` on invalid values.

**Example Request**:
```json
{
  "layout": "focus",
  "theme": "white",
  "output_mode": "direct_hardware",
  "show_pc_telemetry": true
}
```

---

## 3. Event Ingestion & Simulation Endpoints

### `POST /api/events/{tool}`

Accepts real-time activity or quota payloads from local tool hooks (`tool` in `claude_code | cursor | antigravity`). Unknown tools return `404`.

**Request Body** (flexible union supporting both normalized events and raw Claude Code `statusLine` JSON):
```json
{
  "event": "thinking_start",
  "active_model": "Claude Opus",
  "raw_statusline": {
    "model": {"display_name": "Claude Opus"},
    "cost": {"total_cost_usd": 1.24},
    "context_window": {"used_percentage": 41.0},
    "rate_limits": {
      "five_hour": {"used_percentage": 35.0, "resets_at": 1796083200},
      "seven_day": {"used_percentage": 14.0, "resets_at": 1796515200}
    }
  }
}
```
- Normalized `event` values: `"thinking_start"`, `"thinking_heartbeat"`, `"thinking_stop"`, `"status_update"`.
- **Response `202 Accepted`**: `{"accepted": true, "tool": "claude_code"}`.

### `POST /api/simulate`

Applies or clears simulated states for rapid visual experimentation without affecting real persisted hook state.

**Request Body**:
```json
{
  "enabled": true,
  "preset": "all_thinking",
  "overrides": {}
}
```
- Presets: `"none"`, `"all_thinking"`, `"claude_thinking"`, `"high_quota"`, `"mixed_offline"`.
- **Response `200 OK`**: Returns updated `SimulationState`.

---

## 4. Health & Diagnostics

### `GET /api/health`

Returns `TransportHealth` and per-collector diagnostic status.

**Response `200 OK`**:
```json
{
  "transport": {
    "requested_mode": "direct_hardware",
    "active_mode": "trcc_coexist",
    "connected": true,
    "fallback_active": true,
    "device_label": "Preview / TRCC Screen Cast (USB fallback)",
    "last_error": "Thermalright 87AD:70DB busy or inaccessible; close TRCC or verify WinUSB driver.",
    "frames_sent": 1840,
    "current_fps": 12.0
  },
  "collectors": {
    "claude_code": {
      "connection": "online", "source_mode": "hook",
      "error_message": null, "last_updated": "2026-11-30T14:02:11Z",
      "poll_error": null, "poll_error_at": null
    },
    "cursor": {
      "connection": "stale", "source_mode": "local_db",
      "error_message": "HTTP 401 from usage API", "last_updated": "2026-11-30T13:40:00Z",
      "poll_error": null, "poll_error_at": null
    },
    "antigravity": {
      "connection": "offline", "source_mode": "local_rpc",
      "error_message": null, "last_updated": null,
      "poll_error": "ConnectError: All connection attempts failed",
      "poll_error_at": "2026-11-30T14:02:09Z"
    }
  },
  "log_file": "C:\Users\me\AppData\Local\statusbar\logs\statusbar.log"
}
```

- `error_message`: degradation reported by the collector itself (auth failure, missing credentials, HTTP errors).
- `poll_error` / `poll_error_at`: unexpected exception raised by the last poll; cleared on the next successful poll.
- All error strings are truncated and pass through secret redaction (bearer tokens, `key=value` secrets, JWTs, vendor API keys). `log_file` is `null` when file logging is disabled.

---

## 5. Request Origin Policy

All endpoints are served through `LocalOnlyMiddleware`:

| Check | Rule | Rejection |
|-------|------|-----------|
| `Host` header | Hostname must be `127.0.0.1`, `localhost`, `::1` or the profile `bind_host` (any port). Blocks DNS rebinding. | `400 Invalid host header` |
| `Origin` on `POST`/`PATCH`/`PUT`/`DELETE` | If present, must be exactly the same origin as `Host` (scheme `http(s)`, same host and port). `Origin: null` and other local ports are rejected. Blocks cross-site CSRF. | `403 Cross-origin request rejected` |
| No `Origin` | Allowed. Hook scripts (`urllib`) and CLI tools do not send it; browsers always do on cross-origin writes. | — |
| Body content type | JSON bodies require `Content-Type: application/json`, so `<form enctype="text/plain">` cannot submit events. | `422` |
