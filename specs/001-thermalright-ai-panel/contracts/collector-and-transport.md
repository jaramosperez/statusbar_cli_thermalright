# Contract: Collectors, Hooks & Thermalright USB Transport

**Feature**: `001-thermalright-ai-panel`  
**Date**: 2026-11-30

---

## 1. Internal Python Interface Contracts

### `Collector` Protocol

Each tool collector (`claude_code`, `cursor`, `antigravity`) and telemetry provider implements an isolated async/thread-safe interface:

- `name -> ToolId | str`: Unique identifier.
- `poll() -> ToolStatus`: Executes a bounded-timeout local read/poll (`<=3s`), returning a `ToolStatus`. Must **never raise** uncaught exceptions to the engine; failures map to `connection = "stale"` (if prior cached quota exists) or `"offline"` / `"unconfigured"` with a short `error_message`.
- `ingest_event(payload: dict) -> ToolStatus`: Processes a pushed hook payload and updates cached state + `activity` immediately.

### `LayoutRenderer` Protocol

- `render(tools: dict[ToolId, ToolStatus], telemetry: SystemTelemetry, profile: DashboardProfile, anim_tick: int) -> PIL.Image.Image`
- **Invariant**: Always returns an exact `480x480` `"RGB"` Pillow image regardless of missing/offline tools or missing telemetry fields.
- `anim_tick` increments monotonically during active frames (`thinking` dots cycle cleanly across `anim_tick % 4` or smooth phase).

### `FrameTransport` Protocol

- `mode -> OutputMode`
- `open() -> None`: Initializes transport (e.g., claims USB `87AD:70DB` and performs handshake, or binds preview buffer). Raises a typed `TransportUnavailableError` with actionable remediation text on conflict/missing device.
- `send_frame(image: PIL.Image.Image, jpeg_quality: int = 90) -> None`: Pushes the 480x480 frame.
- `close() -> None`: Releases USB interface cleanly on shutdown or mode switch.

---

## 2. Thermalright Grand Vision 360 (`87AD:70DB`) USB Wire Contract

Used exclusively by `ThermalrightUSBTransport` when `output_mode == "direct_hardware"`:

- **USB Device**: `idVendor = 0x87AD`, `idProduct = 0x70DB`, Vendor-specific Interface Class `0xFF`.
- **Endpoints**: Bulk OUT `0x01`, Bulk IN `0x81`.
- **Handshake Sequence**:
  1. Write 64-byte packet: wire bytes `0..3 = 12 34 56 78` (`0x78563412` LE), byte `56 = 0x01`, all other bytes `0x00`.
  2. Read up to `1024` bytes from bulk IN endpoint (`0x81`) to validate device readiness (`PM = resp[24]`, `SUB = resp[36]`).
- **Frame Packet Layout (64-byte Header + Payload)**:

| Offset | Size | Type | Value | Description |
|---|---|---|---|---|
| `0` | 4 | `bytes` | `12 34 56 78` (`0x78563412` LE) | Magic header |
| `4` | 4 | `uint32 LE` | `0x02` (JPEG) / `0x03` (RGB565) | Payload format command |
| `8` | 4 | `uint32 LE` | `480` | Frame width |
| `12` | 4 | `uint32 LE` | `480` | Frame height |
| `16` | 40 | `bytes` | `0x00` * 40 | Reserved padding |
| `56` | 4 | `uint32 LE` | `0x02` | Frame mode flag |
| `60` | 4 | `uint32 LE` | `len(payload)` | Payload byte count |

- **Chunking & ZLP**:
  - Concatenate 64-byte header + JPEG/RGB565 payload and transmit via `0x01` in `16384`-byte (16 KiB) chunks.
  - If `total_length % 512 == 0`, send a Zero-Length Packet (ZLP) on `0x01` so the panel firmware flushes the frame.

---

## 3. Non-Blocking Tool Hook Contracts (Windows-Safe)

Hook helper scripts installed into user settings MUST obey strict safety guarantees:

1. **Zero IDE Blocking**:
   - Every hook helper enforces a `<=250 ms` socket timeout when posting to `http://127.0.0.1:18480/api/events/{tool}`.
   - If the `statusbar` daemon is stopped or unreachable, the hook silently ignores the connection error and exits with **code `0`**.
2. **Claude Code (`~/.claude/settings.json`)**:
   - `statusLine`: Reads Claude Code JSON from `stdin`, forwards it to `/api/events/claude_code`, and prints a compact status line to `stdout` (or preserves user text).
   - `hooks.UserPromptSubmit` / `hooks.PreToolUse` -> `{"event": "thinking_start"}` / `{"event": "thinking_heartbeat"}`.
   - `hooks.Stop` -> `{"event": "thinking_stop"}`.
3. **Cursor (`~/.cursor/hooks.json`)**:
   - Invoked via PowerShell/Python command that reads `stdin`, posts `thinking_start` (`beforeSubmitPrompt`) or `thinking_stop` (`stop`) to `/api/events/cursor`, and **always** writes `{"continue": true}` on `beforeSubmitPrompt` (or `{}` on `stop`) to `stdout` with exit code `0`.
4. **Antigravity**:
   - No user config injection required; polled directly via localhost Connect RPC (`GetUserStatus` + `ListConversations` checking `state.runState == "RUN_STATE_RUNNING"`).
