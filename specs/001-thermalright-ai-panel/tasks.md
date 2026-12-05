# Tasks: Thermalright Grand Vision 360 AI Usage Panel

**Input**: Design documents from `/specs/001-thermalright-ai-panel/`

**Prerequisites**: [plan.md](./plan.md) (required), [spec.md](./spec.md) (required for user stories), [research.md](./research.md), [data-model.md](./data-model.md), [contracts/](./contracts/), [quickstart.md](./quickstart.md)

**Tests**: Automated hardware-free tests (`pytest`) are included per project Constitution Principle VI (`Spec-Driven Development & Verification`) and `plan.md`.

**Organization**: Tasks are grouped by user story to enable independent implementation and testing of each story.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies)
- **[Story]**: Which user story this task belongs to (`US1`, `US2`, `US3`, `US4`)
- Exact file paths are included in every task description

## Path Conventions

- **Single project**: `src/statusbar/`, `tests/` at repository root (`C:\Users\jaram\Proyectos\statusbar`)

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Project initialization, `uv` packaging, tooling configuration, and bundled brand icon assets

- [X] T001 Create package directory scaffold (`src/statusbar/`, `src/statusbar/collectors/`, `src/statusbar/renderer/layouts/`, `src/statusbar/transports/`, `src/statusbar/hooks/`, `src/statusbar/web/`, `src/statusbar/assets/icons/`, `tests/unit/`, `tests/contract/`, `tests/integration/`) and Python `.gitignore` in `.gitignore`
- [X] T002 Create `pyproject.toml` with Python `>=3.12`, runtime dependencies (`pillow`, `fastapi`, `uvicorn`, `pydantic`, `pyusb`, `libusb-package`, `httpx`, `psutil`), dev dependencies (`pytest`, `ruff`), and `statusbar = "statusbar.__main__:main"` script entrypoint in `pyproject.toml`
- [X] T003 [P] Configure `ruff` and `pytest` settings in `pyproject.toml` and verify environment resolution with `uv sync --dev`
- [X] T004 [P] Generate or bundle crisp 128x128 RGBA PNG brand icons for `claude_code.png`, `cursor.png`, and `antigravity.png` in `src/statusbar/assets/icons/`

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Shared data models, configuration persistence, collector/transport protocols, and theme/icon foundations required by all user stories

**âš ï¸ CRITICAL**: No user story work can begin until this phase is complete

- [X] T005 Implement Pydantic enums (`ToolId`, `ConnectionState`, `ActivityState`, `LayoutMode`, `ThemeMode`, `OutputMode`, `SimulationPreset`) and canonical entities in `src/statusbar/models.py` enforcing every constrained field from `data-model.md`: `QuotaWindow.label`, `QuotaWindow.used_percent`, `QuotaWindow.resets_at`, `QuotaWindow.detail_text`, `ToolStatus.tool_id`, `ToolStatus.display_name`, `ToolStatus.icon_key`, `ToolStatus.connection`, `ToolStatus.activity`, `ToolStatus.activity_since`, `ToolStatus.active_model`, `ToolStatus.primary_quota`, `ToolStatus.secondary_quota`, `ToolStatus.last_updated`, `ToolStatus.source_mode`, `ToolStatus.error_message`, `SystemTelemetry.available`, `SystemTelemetry.cpu_percent`, `SystemTelemetry.cpu_temp_c`, `SystemTelemetry.gpu_percent`, `SystemTelemetry.gpu_temp_c`, `SystemTelemetry.ram_percent`, `SystemTelemetry.last_updated`, `DashboardProfile.layout`, `DashboardProfile.theme`, `DashboardProfile.output_mode`, `DashboardProfile.enabled_tools`, `DashboardProfile.show_pc_telemetry`, `DashboardProfile.show_reset_timers`, `DashboardProfile.show_preview_window`, `DashboardProfile.thinking_timeout_sec`, `DashboardProfile.active_fps`, `DashboardProfile.idle_fps`, `DashboardProfile.jpeg_quality`, `DashboardProfile.usb_vid`, `DashboardProfile.usb_pid`, `DashboardProfile.bind_host`, `DashboardProfile.bind_port`, `SimulationState.enabled`, `SimulationState.preset`, `SimulationState.overrides`, `TransportHealth.requested_mode`, `TransportHealth.active_mode`, `TransportHealth.connected`, `TransportHealth.fallback_active`, `TransportHealth.device_label`, `TransportHealth.last_error`, `TransportHealth.frames_sent`, and `TransportHealth.current_fps`
- [X] T006 [P] Implement local JSON profile load/save/partial-update persistence (`%APPDATA%\statusbar\profile.json` or override path) validating `DashboardProfile` updates in `src/statusbar/config.py`
- [X] T007 [P] Define `Collector` protocol, shared stale/offline error-mapping helpers, and countdown formatting utilities in `src/statusbar/collectors/base.py` and `src/statusbar/collectors/__init__.py`
- [X] T008 [P] Define `FrameTransport` protocol and `TransportUnavailableError` exception contract per `contracts/collector-and-transport.md` in `src/statusbar/transports/base.py` and `src/statusbar/transports/__init__.py`
- [X] T009 [P] Implement White (`ThemeMode.white` for ARGB WHITE hardware) and Dark (`ThemeMode.dark`) color palettes plus cached high-DPI PNG brand icon loader with fallback badges in `src/statusbar/renderer/themes.py` and `src/statusbar/renderer/icons.py`
- [X] T010 Write foundational unit tests covering `data-model.md` field bounds, `QuotaWindow.used_percent` clamping, `DashboardProfile` validation/persistence, and `ToolStatus.activity` watchdog expiration in `tests/unit/test_models_and_watchdog.py`

**Checkpoint**: Foundation ready â€” user story implementation can now begin in parallel

---

## Phase 3: User Story 1 - Multi-AI Usage Dashboard with Brand Icons (Priority: P1) ðŸŽ¯ MVP

**Goal**: Collect local quota/status for Claude Code, Cursor, and Antigravity and render a legible 480x480 dashboard with brand icons, progress bars, reset countdowns, and graceful offline states.

**Independent Test**: Run collector unit tests with mocked local payloads and renderer tests generating 480x480 PNG outputs for online, stale, and offline tool states; verify crisp icons, non-overlapping text, and accurate quota/reset rendering.

### Implementation for User Story 1

- [X] T011 [P] [US1] Implement `ClaudeCodeCollector` (parsing `statusLine` JSON `rate_limits.five_hour`, `rate_limits.seven_day`, `resets_at`, `cost`, `context_window` and passive `~/.claude/` fallback) populating `ToolStatus` per `data-model.md` (`ToolStatus.primary_quota`, `ToolStatus.secondary_quota`, `ToolStatus.connection`, `ToolStatus.source_mode`) in `src/statusbar/collectors/claude_code.py`
- [X] T012 [P] [US1] Implement `CursorCollector` (read-only SQLite token extraction from `%APPDATA%\Cursor\User\globalStorage\state.vscdb` + local usage API / optional Team Admin API with graceful `offline`/`stale` handling) populating `ToolStatus` per `data-model.md` (`ToolStatus.primary_quota`, `ToolStatus.connection`, `ToolStatus.error_message`) in `src/statusbar/collectors/cursor.py`
- [X] T013 [P] [US1] Implement `AntigravityCollector` (localhost Language Server Connect RPC discovery calling `GetUserStatus` and `ListConversations`, mapping per-model quota/credits and `RUN_STATE_RUNNING` activity) populating `ToolStatus` per `data-model.md` (`ToolStatus.primary_quota`, `ToolStatus.active_model`, `ToolStatus.activity`, `ToolStatus.connection`) in `src/statusbar/collectors/antigravity.py`
- [X] T014 [P] [US1] Implement reusable 480x480 drawing primitives (rounded cards, quota progress bars, reset countdown pills, offline/stale badges, typography truncation) in `src/statusbar/renderer/widgets.py`
- [X] T015 [US1] Implement `OverviewLayout` (`LayoutMode.overview` 3-Tool Overview with brand icons, primary/secondary quota bars, and reset timers respecting `DashboardProfile.enabled_tools` and `DashboardProfile.show_reset_timers` per `data-model.md`) in `src/statusbar/renderer/layouts/overview.py` and `src/statusbar/renderer/layouts/__init__.py`
- [X] T016 [US1] Implement `CanvasRenderer` (`LayoutRenderer` protocol producing exact 480x480 RGB `PIL.Image.Image` frames) in `src/statusbar/renderer/canvas.py` and `src/statusbar/renderer/__init__.py`
- [X] T017 [P] [US1] Write unit tests for `ClaudeCodeCollector`, `CursorCollector`, and `AntigravityCollector` covering valid quotas, malformed payloads, timeouts, and missing local files in `tests/unit/test_collectors.py`
- [X] T018 [P] [US1] Write unit tests for `OverviewLayout` and `CanvasRenderer` asserting exact 480x480 RGB output, brand icon rendering, and offline/stale card legibility in `tests/unit/test_renderer_layouts.py`

**Checkpoint**: User Story 1 delivers complete local collection + 480x480 multi-AI visual rendering verified independently in `pytest`

---

## Phase 4: User Story 2 - Dual Output Modes: Replace TRCC vs. Coexist with TRCC (Priority: P1)

**Goal**: Deliver identical 480x480 frames through both **TRCC-Coexistence Mode** (localhost server `/canvas` MJPEG/PNG + optional borderless preview window) and **Direct Hardware Mode** (Thermalright `87AD:70DB` USB bulk transport), with automatic non-crashing fallback when TRCC holds the USB interface.

**Independent Test**: Verify `87AD:70DB` handshake/64B-header/16 KiB/ZLP framing against a mocked `pyusb` device, verify `FastAPI` endpoints via `TestClient`, and verify automatic fallback to `trcc_coexist` when the mock USB transport raises `TransportUnavailableError`.

### Implementation for User Story 2

- [X] T019 [P] [US2] Implement `ThermalrightUSBTransport` (`pyusb` + `libusb-package` targeting `DashboardProfile.usb_vid` / `DashboardProfile.usb_pid` per `data-model.md`, implementing 64-byte `0x12345678` handshake, 64-byte LE frame header, 16 KiB chunking, ZLP on 512-byte boundary, and `TransportUnavailableError` on TRCC contention/missing WinUSB) in `src/statusbar/transports/thermalright_usb.py`
- [X] T020 [P] [US2] Create frameless 480x480 live HTML canvas view in `src/statusbar/web/canvas.html` and optional borderless `tkinter` 480x480 preview window in `src/statusbar/transports/preview_window.py` (respecting `DashboardProfile.show_preview_window` per `data-model.md`)
- [X] T021 [US2] Implement localhost `FastAPI` preview server & API (`GET /canvas`, `GET /api/frame.png`, `GET /api/stream.mjpeg`, `GET /api/state`, `GET /api/profile`, `PATCH /api/profile`, `GET /api/health`) bound strictly to `DashboardProfile.bind_host` / `DashboardProfile.bind_port` (`127.0.0.1:18480`) per `contracts/local-api.md` in `src/statusbar/transports/preview_server.py`
- [X] T022 [US2] Implement core `StatusbarEngine` orchestrating collector polling, frame rendering, hot output-mode switching (`OutputMode.trcc_coexist` <-> `OutputMode.direct_hardware`), 5-second USB reconnect retries, and `TransportHealth` reporting (`TransportHealth.requested_mode`, `TransportHealth.active_mode`, `TransportHealth.connected`, `TransportHealth.fallback_active`, `TransportHealth.device_label`, `TransportHealth.last_error`, `TransportHealth.frames_sent`, `TransportHealth.current_fps` per `data-model.md`) in `src/statusbar/engine.py`
- [X] T023 [US2] Implement CLI entrypoint (`statusbar` default daemon startup with `--mode`, `--port`, `--preview-window` flags) in `src/statusbar/__init__.py` and `src/statusbar/__main__.py`
- [X] T024 [P] [US2] Write unit tests for `ThermalrightUSBTransport` verifying 64-byte handshake, 64-byte LE JPEG/RGB565 header, 16 KiB chunks, ZLP emission at exact 512-byte multiples, and contention error mapping in `tests/unit/test_thermalright_usb_protocol.py`
- [X] T025 [P] [US2] Write contract tests for `/canvas`, `/api/frame.png`, `/api/state`, `/api/profile`, `PATCH /api/profile`, and `/api/health` per `contracts/local-api.md` in `tests/contract/test_local_api.py`
- [X] T026 [US2] Write integration test verifying `StatusbarEngine` automatic fallback from `direct_hardware` to `trcc_coexist` on USB contention and clean recovery on reconnect in `tests/integration/test_engine_fallback_and_simulation.py`

**Checkpoint**: User Stories 1 + 2 complete â€” full runnable dual-mode application usable immediately with TRCC Screen Cast or Direct USB

---

## Phase 5: User Story 3 - Animated "Thinking" & Activity Indicators (Priority: P2)

**Goal**: Detect real-time thinking/working states for Claude Code, Cursor, and Antigravity and render smooth animated dot-matrix loading indicators at adaptive FPS (`12 FPS` active / `1 FPS` idle) with safe stale-activity timeout.

**Independent Test**: Pipe sample stdin payloads into `claude_hook.py` and `cursor_hook.py` verifying exit `0` + `{"continue": true}` even when daemon is down, verify `POST /api/events/{tool}` triggers `ActivityState.thinking`, verify distinct pixel diffs across consecutive animation frames, and verify automatic revert to `idle` after `thinking_timeout_sec`.

### Implementation for User Story 3

- [X] T027 [P] [US3] Add animated sequential pulsing dot-matrix loading indicator (`anim_tick` driven) to `src/statusbar/renderer/widgets.py` and integrate into `OverviewLayout` (`src/statusbar/renderer/layouts/overview.py`) when `ToolStatus.activity == ActivityState.thinking`
- [X] T028 [P] [US3] Implement non-blocking Claude Code `statusLine` & lifecycle hook forwarder (`<=250ms` localhost timeout, strict exit `0`) per `contracts/collector-and-transport.md` in `src/statusbar/hooks/claude_hook.py`
- [X] T029 [P] [US3] Implement non-blocking Cursor Windows lifecycle hook forwarder (`beforeSubmitPrompt` always printing `{"continue": true}`, `stop` printing `{}`, `<=250ms` timeout, exit `0`) per `contracts/collector-and-transport.md` in `src/statusbar/hooks/cursor_hook.py`
- [X] T030 [US3] Implement idempotent hook installer (`statusbar install-hooks` / `uninstall-hooks` updating `~/.claude/settings.json` and `~/.cursor/hooks.json` with backup) in `src/statusbar/hooks/installer.py`, `src/statusbar/hooks/__init__.py`, and `src/statusbar/__main__.py`
- [X] T031 [US3] Wire `POST /api/events/{tool}` in `src/statusbar/transports/preview_server.py` and enforce adaptive frame pacing (`DashboardProfile.active_fps` / `DashboardProfile.idle_fps` per `data-model.md`) plus `DashboardProfile.thinking_timeout_sec` watchdog in `src/statusbar/engine.py`
- [X] T032 [P] [US3] Write contract tests for `claude_hook.py` and `cursor_hook.py` (unreachable server exit `0`, valid `{"continue": true}` stdout) in `tests/contract/test_hook_scripts.py` and add animated thinking-dot pixel-diff assertions in `tests/unit/test_renderer_layouts.py`

**Checkpoint**: User Story 3 complete â€” live thinking dots animate smoothly across all 3 tools without ever blocking IDEs or wasting idle CPU

---

## Phase 6: User Story 4 - Swappable Layouts, Themes & Live Experimentation (Priority: P2)

**Goal**: Provide 3 swappable 480x480 layouts (`overview`, `focus`, `hybrid` with optional PC telemetry), White/Light and Dark themes, live simulation presets, and an interactive Control Studio web UI at `/` for zero-restart visual experimentation.

**Independent Test**: Switch layouts (`overview`, `focus`, `hybrid`), toggle themes (`white`, `dark`), toggle PC telemetry, and apply `SimulationPreset` presets via `/api/profile` and `/api/simulate`, asserting immediate visual/state changes and contrast validity across all combinations.

### Implementation for User Story 4

- [X] T033 [P] [US4] Implement `SystemTelemetryCollector` (`psutil` CPU%/RAM% + optional Windows temperature sensor bridge degrading cleanly to `None` when sensors are unavailable) populating `SystemTelemetry` per `data-model.md` in `src/statusbar/collectors/system_telemetry.py`
- [X] T034 [P] [US4] Implement `FocusLayout` (`LayoutMode.focus` highlighting the active/thinking or most recently active tool prominently with compact status bars for the remaining tools) in `src/statusbar/renderer/layouts/focus.py`
- [X] T035 [P] [US4] Implement `HybridLayout` (`LayoutMode.hybrid` combining AI tool cards with `SystemTelemetry` CPU/GPU/RAM strip respecting `DashboardProfile.show_pc_telemetry` per `data-model.md`) in `src/statusbar/renderer/layouts/hybrid.py`
- [X] T036 [P] [US4] Implement `StateSimulator` (`SimulationState.enabled`, `SimulationState.preset`, `SimulationState.overrides` for `SimulationPreset` values `none`, `all_thinking`, `claude_thinking`, `high_quota`, `mixed_offline` per `data-model.md`) in `src/statusbar/collectors/simulator.py` and wire `POST /api/simulate` in `src/statusbar/transports/preview_server.py`
- [X] T037 [US4] Register `FocusLayout` and `HybridLayout` in `src/statusbar/renderer/canvas.py` and build the interactive **Control Studio** HTML/JS UI (`GET /` for layout/theme/output-mode/widget toggles, simulation preset buttons, live 480x480 preview, and `TransportHealth` diagnostics) in `src/statusbar/web/index.html` and `src/statusbar/transports/preview_server.py`
- [X] T038 [P] [US4] Expand renderer unit tests covering `FocusLayout`, `HybridLayout`, missing telemetry `N/A` rendering, and White vs. Dark theme background/foreground luminance contrast in `tests/unit/test_renderer_layouts.py`
- [X] T039 [P] [US4] Add live simulation preset and hot profile-switching tests to `tests/contract/test_local_api.py` and `tests/integration/test_engine_fallback_and_simulation.py`

**Checkpoint**: All 4 user stories are independently functional and testable

---

## Phase 7: Polish & Cross-Cutting Concerns

**Purpose**: Documentation, code quality gates, and end-to-end validation per `quickstart.md`

- [X] T040 [P] Document installation, TRCC-Coexistence vs. Direct USB setup (including `WinUSB` / Zadig note for `87AD:70DB`), hook registration, and Control Studio usage in `README.md`
- [X] T041 Run full lint and test suite (`uv run ruff check src tests` and `uv run pytest`) and fix any issues across `src/statusbar/` and `tests/`
- [X] T042 Execute `specs/001-thermalright-ai-panel/quickstart.md` Flow A end-to-end validation (`uv run statusbar`, `GET /`, `GET /canvas`, `GET /api/frame.png`, `POST /api/simulate`, `PATCH /api/profile`) and confirm zero errors

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: No dependencies â€” start immediately (`T001` -> `T002` -> `T003`/`T004`)
- **Foundational (Phase 2)**: Depends on Phase 1 â€” **BLOCKS all user stories** (`T005` -> `T006`..`T009` in parallel -> `T010`)
- **User Story 1 (Phase 3 - P1)**: Depends on Phase 2 â€” delivers collectors + 480x480 renderer
- **User Story 2 (Phase 4 - P1)**: Depends on Phase 2 and consumes US1's `CanvasRenderer` + collectors (`T019`, `T020` can be authored in parallel with US1 before `T021`â€“`T023` wire `StatusbarEngine`)
- **User Story 3 (Phase 5 - P2)**: Depends on Phase 2 + US1 (`widgets.py`/`overview.py`) and US2 (`preview_server.py`/`engine.py` event ingestion & adaptive FPS)
- **User Story 4 (Phase 6 - P2)**: Depends on Phase 2 + US1 (`CanvasRenderer`) and US2 (`preview_server.py`); `system_telemetry.py`, `focus.py`, `hybrid.py`, and `simulator.py` can be built in parallel
- **Polish (Phase 7)**: Depends on completion of Phases 3â€“6

### Parallel Opportunities

- **Phase 1**: `T003` and `T004` run in parallel once `T002` creates `pyproject.toml`.
- **Phase 2**: `T006`, `T007`, `T008`, `T009` all touch distinct files and run in parallel right after `T005` (`models.py`).
- **Phase 3 (US1)**: `T011` (`claude_code.py`), `T012` (`cursor.py`), `T013` (`antigravity.py`), and `T014` (`widgets.py`) run in parallel; `T017` and `T018` run in parallel after implementation.
- **Phase 4 (US2)**: `T019` (`thermalright_usb.py`) and `T020` (`canvas.html` + `preview_window.py`) run in parallel; `T024` and `T025` run in parallel.
- **Phase 5 (US3)**: `T027` (`widgets.py`), `T028` (`claude_hook.py`), and `T029` (`cursor_hook.py`) run in parallel.
- **Phase 6 (US4)**: `T033` (`system_telemetry.py`), `T034` (`focus.py`), `T035` (`hybrid.py`), and `T036` (`simulator.py`) run in parallel.

---

## Parallel Example: User Story 1

```text
# Launch all three AI collectors + shared drawing widgets together:
Task: "T011 [P] [US1] Implement ClaudeCodeCollector in src/statusbar/collectors/claude_code.py"
Task: "T012 [P] [US1] Implement CursorCollector in src/statusbar/collectors/cursor.py"
Task: "T013 [P] [US1] Implement AntigravityCollector in src/statusbar/collectors/antigravity.py"
Task: "T014 [P] [US1] Implement 480x480 drawing primitives in src/statusbar/renderer/widgets.py"
```

---

## Implementation Strategy

### MVP First (User Story 1 + User Story 2)

1. Complete **Phase 1 (Setup)** + **Phase 2 (Foundational)**.
2. Complete **Phase 3 (US1)** to get live local collectors and crisp 480x480 multi-AI rendering.
3. Complete **Phase 4 (US2)** to serve `/canvas` (TRCC Screen Cast), optional preview window, and Direct USB `87AD:70DB` with automatic fallback.
4. **STOP and VALIDATE**: Run `uv run pytest` and launch `uv run statusbar` in TRCC-Coexistence Mode to see your 3 AI tools on screen right away.

### Incremental Delivery

1. **Increment 1 (MVP)**: Setup + Foundational + US1 + US2 -> working 480x480 AI panel in both TRCC-Coexistence and Direct USB modes.
2. **Increment 2 (Live Activity)**: Add US3 -> animated pulsing thinking dots at 12 FPS + non-blocking Claude Code/Cursor hooks.
3. **Increment 3 (Visual Studio & Experimentation)**: Add US4 -> Control Studio web UI, White/Dark themes, `focus` & `hybrid` (+ CPU/GPU) layouts, and live state simulator.
4. **Increment 4 (Polish)**: Phase 7 docs, `ruff` + `pytest`, and quickstart validation.

---

## Notes

- `[P]` tasks operate on independent files with no unmet prerequisites.
- `[US#]` labels map every feature task directly to `specs/001-thermalright-ai-panel/spec.md`.
- Every constrained field in `specs/001-thermalright-ai-panel/data-model.md` is explicitly cited by `Entity.field` in Phase 2 (`T005`) and enforcing story tasks.
- All automated verification runs cleanly without requiring physical Thermalright USB hardware attached.
