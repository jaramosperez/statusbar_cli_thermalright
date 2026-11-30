# Implementation Plan: Thermalright Grand Vision 360 AI Usage Panel

**Branch**: `001-thermalright-ai-panel` | **Date**: 2026-11-30 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/001-thermalright-ai-panel/spec.md`

## Summary

Build a lightweight, local-first Windows background service and 480x480 dashboard renderer for the **Thermalright Grand Vision 360 ARGB WHITE** IPS LCD (`VID 0x87AD : PID 0x70DB`) that displays live usage quotas, reset timers, recognizable brand icons, and animated dot-matrix "thinking" indicators for **Claude Code**, **Cursor**, and **Antigravity**. Using a single decoupled Pillow 480x480 rendering pipeline and adaptive frame-pacing engine, the application supports both **TRCC-Coexistence Mode** (localhost Control Studio + frameless `/canvas` MJPEG view / optional borderless `tkinter` preview window for TRCC Screen Cast) and **Direct Hardware Mode** (raw USB bulk transfers via `pyusb` + `libusb-package` with automatic conflict fallback), while enabling live switching across 3 layouts (`overview`, `focus`, `hybrid`) and 2 themes (`white`, `dark`).

## Technical Context

**Language/Version**: Python `>=3.12` (managed via `uv`; recommend Python `3.13` via `uv` if any binary wheel lacks Python `3.14` support)

**Primary Dependencies**: `pillow` (480x480 canvas & animations), `fastapi` + `uvicorn` (localhost Control Studio & `/canvas` MJPEG stream), `pydantic` (models & profile validation), `pyusb` + `libusb-package` (Thermalright `87AD:70DB` USB bulk transport), `httpx` (local Cursor/Antigravity/hook HTTP), `psutil` (optional CPU/RAM telemetry), `tkinter` (stdlib optional borderless 480x480 preview window)

**Storage**: Local JSON user profile (`%APPDATA%\statusbar\profile.json`, configurable) + in-memory collector cache; read-only local SQLite access for Cursor `state.vscdb`

**Testing**: `pytest` + `fastapi.testclient` (`httpx`), deterministic Pillow frame/contrast/pixel-diff tests, and mocked `pyusb` endpoint framing tests (zero physical USB hardware required)

**Target Platform**: Windows 10 and Windows 11 (x64)

**Project Type**: Single desktop background service + local web studio & hardware driver package

**Performance Goals**: `12–15 FPS` (`>=10 FPS`) smooth animation while any tool is in `thinking` state; `1 FPS` (skip unchanged frames) when all tools are `idle`; `<2%` idle CPU usage; `<2s` live layout/theme/mode switch latency

**Constraints**: Strictly local (`127.0.0.1:18480`); zero prompt/code exfiltration; zero LLM tokens spent for polling; non-blocking IDE hooks (exit `0`, `<=250ms` timeout); graceful fallback to `trcc_coexist` when TRCC holds USB `87AD:70DB`

**Scale/Scope**: Single-user local workstation monitoring 3 AI tools + optional CPU/GPU/RAM telemetry, 3 layouts, 2 themes, 2 output modes

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Gate Requirement | Pre-Design | Post-Design | Design Alignment |
|---|---|---|---|---|
| **I. Dual-Mode Hardware Independence** | Rendering & collection decoupled from transport; same 480x480 frame feeds Direct USB or TRCC-Coexistence | PASS | PASS | `LayoutRenderer` produces 480x480 `PIL.Image` passed identically to `PreviewServerTransport` / `PreviewWindowTransport` and `ThermalrightUSBTransport` |
| **II. Modular, Fault-Tolerant Collectors** | Isolated per-tool collectors with independent cadence, cache, and graceful `stale`/`offline` states | PASS | PASS | `Collector` protocol isolates `claude_code`, `cursor`, `antigravity`, and `system_telemetry`; exceptions map to `stale`/`offline` without blocking render loop |
| **III. Local-First & Privacy-Preserving** | Credentials/state remain local; no prompt/code exfiltration; zero LLM tokens consumed | PASS | PASS | Bound strictly to `127.0.0.1:18480`; reads local hooks/SQLite/Connect RPC only; zero LLM completions |
| **IV. Visual Composability & Live Experimentation** | Layouts, icons, themes (`white`/`dark`), and thinking dots hot-switchable + mock simulator | PASS | PASS | `PATCH /api/profile` + `POST /api/simulate` hot-swap layouts, themes, telemetry toggles, and presets live without restart |
| **V. Windows-First Reliability & Low Overhead** | Windows 10/11 target, adaptive FPS, USB contention & disconnect/sleep recovery | PASS | PASS | Adaptive `12 FPS` active / `1 FPS` idle loop, 120s thinking watchdog, non-blocking Windows hooks, 5s USB reconnect with automatic preview fallback |
| **VI. Spec-Driven Development & Verification** | Spec -> Plan -> Tasks cycle; verifiable without physical USB hardware | PASS | PASS | `pytest` validates collectors, API contracts, Pillow frames, and `87AD:70DB` wire packets using mocks |

## Project Structure

### Documentation (this feature)

```text
specs/001-thermalright-ai-panel/
├── spec.md                              # Feature specification
├── plan.md                              # This implementation plan
├── research.md                          # Phase 0 technical decisions
├── data-model.md                        # Phase 1 entities, schemas & state machines
├── quickstart.md                        # Phase 1 end-to-end validation scenarios
├── checklists/
│   └── requirements.md                  # Spec quality validation checklist
└── contracts/
    ├── local-api.md                     # Localhost Control Studio & stream API
    └── collector-and-transport.md       # Internal protocols, USB framing & hook contracts
```

### Source Code (repository root)

```text
pyproject.toml
src/
└── statusbar/
    ├── __init__.py
    ├── __main__.py                      # CLI entrypoint (`statusbar`, `install-hooks`)
    ├── config.py                        # Profile persistence & defaults
    ├── models.py                        # Pydantic models & enums
    ├── engine.py                        # Collector scheduler, watchdog & adaptive FPS loop
    ├── assets/
    │   └── icons/                       # High-DPI PNG brand icons (claude, cursor, antigravity)
    ├── collectors/
    │   ├── __init__.py
    │   ├── base.py                      # Collector protocol & stale/error helpers
    │   ├── claude_code.py               # statusLine + hook ingestion + passive ~/.claude fallback
    │   ├── cursor.py                    # Read-only state.vscdb quota + hook ingestion
    │   ├── antigravity.py               # Local Language Server Connect RPC (GetUserStatus + ListConversations)
    │   ├── system_telemetry.py          # psutil CPU/RAM + optional sensor temps
    │   └── simulator.py                 # Live visual testing presets & overrides
    ├── renderer/
    │   ├── __init__.py
    │   ├── canvas.py                    # 480x480 layout router & frame composer
    │   ├── themes.py                    # White (ARGB WHITE) and Dark palettes
    │   ├── icons.py                     # Cached high-DPI icon loader & fallback badges
    │   ├── widgets.py                   # Progress bars, countdowns & animated thinking dots
    │   └── layouts/
    │       ├── __init__.py
    │       ├── overview.py              # 3-Tool Overview layout
    │       ├── focus.py                 # Active Focus layout
    │       └── hybrid.py                # Hybrid AI + PC Telemetry layout
    ├── transports/
    │   ├── __init__.py
    │   ├── base.py                      # FrameTransport protocol & TransportUnavailableError
    │   ├── preview_server.py            # FastAPI + MJPEG/PNG stream + Control Studio host
    │   ├── preview_window.py            # Optional borderless 480x480 tkinter window for TRCC Screen Cast
    │   └── thermalright_usb.py          # 87AD:70DB handshake + 64B header + 16 KiB/ZLP bulk sender
    ├── hooks/
    │   ├── __init__.py
    │   ├── claude_hook.py               # Non-blocking Claude Code statusLine & lifecycle forwarder
    │   ├── cursor_hook.py               # Non-blocking Cursor hook forwarder (`{"continue": true}`)
    │   └── installer.py                 # Safe idempotent hook registration & backup
    └── web/
        ├── index.html                   # Control Studio UI
        └── canvas.html                  # Frameless 480x480 live view for TRCC Screen Cast

tests/
├── unit/
│   ├── test_models_and_watchdog.py
│   ├── test_collectors.py
│   ├── test_renderer_layouts.py
│   └── test_thermalright_usb_protocol.py
├── contract/
│   ├── test_local_api.py
│   └── test_hook_scripts.py
└── integration/
    └── test_engine_fallback_and_simulation.py
```

**Structure Decision**: Single Python package layout (`src/statusbar/`) managed by `uv`, cleanly separating `collectors/`, `renderer/`, `transports/`, `hooks/`, and `web/` static views so each layer is independently testable without physical Thermalright USB hardware.

## Complexity Tracking

No constitution violations — no justifications required.
