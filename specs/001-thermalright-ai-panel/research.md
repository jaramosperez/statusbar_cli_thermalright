# Phase 0 Research: Thermalright Grand Vision 360 AI Usage Panel

**Feature**: `001-thermalright-ai-panel`  
**Date**: 2026-11-30  
**Spec**: [spec.md](./spec.md)

This document resolves all technical decisions for building the dual-mode Windows AI status panel for the Thermalright Grand Vision 360 ARGB WHITE (480x480 square LCD, USB `87AD:70DB`).

---

## 1. Runtime & Packaging

- **Decision**: Python `>=3.12` managed via `uv` (`pyproject.toml` + `uv.lock`), targeting Windows 10/11 (x64). Pin/recommend Python `3.12` or `3.13` via `uv` (`--python 3.13`) if any native wheel (`libusb-package` or `Pillow`) lacks prebuilt Python 3.14 wheels at install time.
- **Rationale**: `uv` is already installed on the target machine (`uv 0.12.3`), resolves virtual environments and lockfiles deterministically without global Python pollution, and supports fast test execution (`uv run pytest`). Python provides first-class libraries for USB bulk transfers (`pyusb`), image synthesis (`Pillow`), localhost HTTP/MJPEG serving (`FastAPI`/`uvicorn`), and system telemetry (`psutil`).
- **Alternatives considered**:
  - *C# / .NET + SkiaSharp*: Strong Windows USB/GUI story, but higher project boilerplate, slower live-scripted hook iteration, and lacks simple `uv` single-command workflows.
  - *Node.js / Electron / Tauri*: Great for web UI, but heavier idle memory footprint (violates low-overhead Principle V) and weaker raw `libusb`/Pillow bitmap control.

---

## 2. 480x480 Frame Rendering & Brand Icons

- **Decision**: Render every frame server-side using `Pillow` (`PIL`) onto an exact **480x480 RGB** canvas using crisp bundled/generated high-DPI PNG brand icons for **Claude Code**, **Cursor**, and **Antigravity**, plus pure-Pillow animated thinking indicators (sequential pulsing dots / dot-matrix loading bar).
- **Rationale**:
  - Guarantees pixel-identical output between **TRCC-Coexistence Mode** (local preview / MJPEG stream / borderless window) and **Direct Hardware Mode** (JPEG/RGB565 frames pushed over USB `87AD:70DB`), satisfying Constitution Principle I.
  - Avoids native Cairo/GTK DLL installation headaches on Windows (`cairosvg`). High-DPI PNG icon assets (e.g., 96x96 or 128x128 RGBA) downsampled via `Image.Resampling.LANCZOS` stay razor-sharp in both White/Light and Dark themes.
  - Enables fast, deterministic automated tests in `pytest` (asserting exact 480x480 dimensions, Light vs. Dark theme luminance contrast, and pixel deltas across animated thinking dot phases without hardware).
- **Alternatives considered**:
  - *Headless Chromium / Playwright screenshot capture*: Far too heavy for a 12-15 FPS background monitor (<2% idle CPU target).
  - *HTML/CSS-only dashboard*: Cannot directly produce raw JPEG/RGB565 frames for the USB bulk transport without an extra capture pipeline.

---

## 3. Dual Output Architecture (TRCC-Coexistence vs. Direct Hardware)

### 3A. TRCC-Coexistence Mode

- **Decision**: Embed a lightweight `FastAPI` + `uvicorn` server strictly bound to `127.0.0.1:18480` serving:
  - `GET /canvas`: Frameless 480x480 live HTML view consuming `/api/stream.mjpeg` (with `/api/frame.png` fallback) for direct **TRCC Screen Cast** region capture or browser preview.
  - Optional lightweight `tkinter` borderless 480x480 preview window (uses Python's built-in stdlib GUI with zero extra dependencies) so TRCC Screen Cast can target either a clean desktop window or a browser tab.
  - `GET /`: Interactive **Control Studio** web UI for live layout switching, White/Light vs. Dark theme switching, PC telemetry toggle, output mode switching, health diagnostics, and simulated thinking/usage presets.
- **Rationale**: Allows keeping Thermalright's official TRCC running for fan curves, pump speed, or ARGB lighting while testing and using the AI panel immediately without touching USB drivers. Binding strictly to `127.0.0.1` protects local state (Constitution Principle III).
- **Alternatives considered**:
  - *Virtual Display Driver (IddSampleDriver) + shared memory injection into `USBLCDNEW.exe`*: Fragile across TRCC updates, requires installing unsigned/custom kernel virtual display drivers, and breaks easily on Windows updates.
  - *Desktop-only Tkinter control panel*: Less ergonomic than a clean browser Control Studio for rapid layout/theme experimentation and simulation triggers.

### 3B. Direct Hardware Mode (Thermalright Grand Vision 360 ARGB WHITE)

- **Decision**: Implement a raw USB bulk frame transport using `pyusb` backed by `libusb-package` (bundling `libusb-1.0.dll` on Windows) targeting **VID `0x87AD` : PID `0x70DB`**, interface class `0xFF`, Bulk OUT `0x01` and Bulk IN `0x81`:
  - **Handshake**: Send a 64-byte packet with Little-Endian `uint32` magic `0x12345678` at bytes `0..3` and byte `56` set to `0x01`, then read up to 1024 bytes from endpoint `0x81`.
  - **Frame Transfer**: Prepend a 64-byte Little-Endian header (`magic=0x12345678`, `cmd=0x02` JPEG or `0x03` RGB565, `width=480`, `height=480`, `flags=0x02` at offset `56`, `payload_len` at offset `60`) followed by image payload bytes written in **16 KiB** bulk chunks, plus a **Zero-Length Packet (ZLP)** if the total byte length is an exact multiple of 512 bytes.
  - **Driver & Contention Handling**: On Windows, `libusb` requires `WinUSB` bound to `87AD:70DB` (checked at runtime; if TRCC or an incompatible driver holds the interface, `USBError` / access-denied is caught, surfaced clearly in `/api/health` and Control Studio with actionable guidance, and the engine automatically falls back to `trcc_coexist` preview mode without crashing).
- **Rationale**: Matches the reverse-engineered `trcc-linux` protocol for Thermalright's modern Vision 480x480 IPS series (`87AD:70DB`), requires zero TRCC process running, and isolates all hardware details behind the `FrameTransport` contract.
- **Alternatives considered**:
  - *USB HID 64-byte packets (`0x0416:0x8001`)*: Used by 7-segment LED coolers, not the 480x480 Grand Vision IPS LCD.
  - *SCSI-over-USB (`/dev/sgX`)*: Used by older Thermalright Vision models, not `87AD:70DB`.

---

## 4. Per-Tool Local Collectors & Real-Time Thinking Detection

All collectors run strictly locally, never send prompts or source code externally, and never spend LLM tokens to poll quota status (Constitution Principles II & III).

### 4A. Claude Code Collector

- **Decision**: Primary integration via native Claude Code **hooks + `statusLine`**:
  - `statusLine` command forwards Claude Code's stdin JSON (`rate_limits.five_hour.used_percentage`, `rate_limits.seven_day.used_percentage`, `resets_at`, `cost.total_cost_usd`, `context_window.used_percentage`, `model.display_name`) to `POST http://127.0.0.1:18480/api/events/claude_code`.
  - Lifecycle hooks (`UserPromptSubmit`, `PreToolUse` -> `thinking`; `Stop`, `Notification` -> `idle`) post lightweight activity events to the same local endpoint with a short HTTP timeout (<=250 ms) and always exit `0` so Claude Code is never blocked if the panel app is closed.
  - Passive fallback: When hooks have not emitted data yet, a read-only scanner checks `~/.claude/` local files/cache (`settings.json` / recent session metadata) to report whether Claude Code is configured and idle/available.
- **Rationale**: Claude Code's native `statusLine` JSON already delivers exact 5-hour and 7-day rolling limits without extra network requests or tokens, while `UserPromptSubmit`/`Stop` give sub-second thinking detection.
- **Alternatives considered**:
  - *Running `claude /usage` in a hidden CLI subprocess*: Slow, fragile against TUI changes, and risks session contention.

### 4B. Cursor Collector

- **Decision**: Combine local read-only quota polling with non-blocking Windows lifecycle hooks:
  - **Quota**: Read the local Cursor auth token in read-only mode from `%APPDATA%\Cursor\User\globalStorage\state.vscdb` (copying to a temporary snapshot or opening with SQLite `?mode=ro&immutable=1` to avoid locking Cursor's live DB) and query Cursor's local-session usage endpoint (`https://cursor.com/api/usage` / `GetCurrentPeriodUsage`) on a conservative cadence (e.g., every 60s), or use an optional Team Admin API key if configured via environment/local config.
  - **Thinking detection**: Optional `~/.cursor/hooks.json` entries for `beforeSubmitPrompt` (-> `thinking`) and `stop` (-> `idle`), invoked via a fast helper command that **always prints `{"continue": true}`** (for `beforeSubmitPrompt`) or `{}` (for `stop`) and exits `0` immediately even if `127.0.0.1:18480` is unreachable.
- **Rationale**: Individual Cursor accounts do not have a documented public REST API; reusing the local IDE session read-only matches proven community trackers while strictly protecting Cursor from hook blocks on Windows (`continue: true`).
- **Alternatives considered**:
  - *Scraping `cursor.com/dashboard` in a browser*: Requires maintaining separate browser cookies and breaks on MFA/UI changes.

### 4C. Antigravity Collector

- **Decision**: Query the local Antigravity Language Server Connect RPC service on `127.0.0.1` (zero LLM token overhead):
  - Discover active language server port and CSRF token (from environment variables `ANTIGRAVITY_LS_ADDRESS` / `ANTIGRAVITY_CSRF_TOKEN` when present, or local running language-server process metadata/arguments on Windows).
  - Poll `POST /exa.language_server_pb.LanguageServerService/GetUserStatus` (per-model pool quota percentages, credits, and reset timers) every 30-60s.
  - Poll `POST /product.v1.ConversationService/ListConversations` every 1.5-2s (only inspecting top recent items) to detect `state.runState == "RUN_STATE_RUNNING"` (or `"RUN_STATE_CANCELLING"`) -> `thinking`, and `"RUN_STATE_IDLE"` -> `idle`.
  - Graceful fallback: If the Antigravity language server is not running, report `offline` (or stale cached quota with timestamp) cleanly.
- **Rationale**: `ConversationService/ListConversations` provides exact ground-truth `RUN_STATE_RUNNING` state natively without requiring extra hooks, and `GetUserStatus` exposes per-model quota pools directly over localhost HTTP+JSON (`Connect-Protocol-Version: 1`).
- **Alternatives considered**:
  - *Spawning `antigravity-usage` Node CLI repeatedly*: Adds Node subprocess startup overhead every poll and lacks real-time `RUN_STATE_RUNNING` thinking detection.

### 4D. Optional PC Telemetry Collector

- **Decision**: Use `psutil` for CPU% and RAM% (works with zero elevation on Windows), plus an optional read-only Windows temperature reader (LibreHardwareMonitor local JSON/WMI namespace when running, degrading gracefully to `N/A` when not available) for the **Hybrid AI + PC Telemetry** layout.
- **Rationale**: Keeps baseline dependencies light and admin-free while supporting CPU/GPU temperatures for users who already run LibreHardwareMonitor/HWiNFO/WMI sensors.
- **Alternatives considered**:
  - *Bundling kernel-level WinRing0/LibreHardwareMonitorLib drivers*: Triggers Windows Defender/anti-cheat flags and forces UAC elevation on every launch.

---

## 5. Adaptive Frame Pacing & Stale Activity Safety

- **Decision**: Drive rendering from a single central engine loop with adaptive cadence:
  - **Active rate (`active_fps`, default `12` FPS)**: Engaged whenever at least one tool has `activity == "thinking"` or a layout/theme/simulation state just changed, ensuring smooth sequential dot-matrix loading animations (`>=10 FPS`).
  - **Idle rate (`idle_fps`, default `1` FPS, or immediate wake on event)**: Engaged when all tools are `idle`, skipping redundant USB frame writes if the rendered frame hash/digest has not changed (periodic keepalive every ~5s if needed by USB panel).
  - **Stale thinking watchdog (`thinking_timeout_sec`, default `120`s)**: Automatically transitions any tool stuck in `thinking` without a refresh/completion event back to `idle` so an IDE crash never leaves loading dots spinning indefinitely.
- **Rationale**: Satisfies SC-003 (`10+ FPS` thinking animation) and SC-004 (`<2%` idle CPU) simultaneously while preventing stuck UI states.
- **Alternatives considered**:
  - *Fixed 30 FPS render loop*: Wastes CPU and USB bandwidth continuously encoding identical idle frames.

---

## 6. Verification & Hardware-Free Testing Strategy

- **Decision**: Verify the entire pipeline with `pytest` + FastAPI `TestClient` using deterministic fixtures and mock transports:
  - Unit tests for models, state transitions, stale-thinking timeout, collector parsing (Claude Code `statusLine`, Cursor SQLite/API mock, Antigravity Connect RPC mock), and USB packet framing (`87AD:70DB` 64-byte header, 16 KiB chunks, ZLP boundary at multiples of 512 bytes).
  - Visual/renderer tests asserting 480x480 RGB dimensions, White vs. Dark theme contrast ratios, distinct pixel diffs between consecutive thinking animation frames, and non-empty icon rendering across all 3 layouts (`overview`, `focus`, `hybrid`).
  - Integration/contract tests against `127.0.0.1` API routes (`/api/state`, `/api/profile`, `/api/events/{tool}`, `/api/simulate`, `/api/frame.png`, `/api/health`) plus fallback behavior when the mock USB transport raises a contention error.
- **Rationale**: Fulfills Constitution Principle VI and ensures every PR/task can be validated automatically on any machine even without the Grand Vision 360 connected.
- **Alternatives considered**:
  - *Manual visual inspection only*: Error-prone and cannot catch protocol framing or state-machine regressions automatically.
