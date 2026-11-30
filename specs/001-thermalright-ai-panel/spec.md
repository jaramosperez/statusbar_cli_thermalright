# Feature Specification: Thermalright Grand Vision 360 AI Usage Panel

**Feature Branch**: `001-thermalright-ai-panel`

**Created**: 2026-11-30

**Status**: Draft

**Input**: User description: "Mostrar el status de uso de claude code, cursor, antigravity en el panel de mi Thermalright Grand Vision 360 ARGB WHITE; probar ambas opciones (reemplazar TRCC y mantenerlo igual); mostrar diferentes opciones de qué mostrar, iconos de cada herramienta y puntitos animados como barra de carga cuando el modelo está pensando."

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Multi-AI Usage Dashboard with Brand Icons (Priority: P1)

As a developer using Claude Code, Cursor, and Antigravity on Windows, I want to see the live usage/quota status of all three tools on my Thermalright Grand Vision 360 ARGB WHITE 480x480 panel—each clearly identified by its brand icon—so I can monitor remaining capacity and reset windows at a glance without switching windows or breaking focus.

**Why this priority**: Displaying clear, recognizable quota and reset information for the three AI tools on the 480x480 square screen is the core value of the project and delivers an immediately useful MVP on its own.

**Independent Test**: Can be fully tested by launching the dashboard against live or simulated collector states for Claude Code, Cursor, and Antigravity and verifying that the 480x480 output renders each tool's brand icon, usage percentage, progress bar, reset countdown, and availability state cleanly and legibly.

**Acceptance Scenarios**:

1. **Given** Claude Code, Cursor, and Antigravity have valid local usage data, **When** the panel refreshes, **Then** each tool card displays its distinct brand icon, current usage/remaining quota percentage, a visual progress indicator, and time remaining until quota reset.
2. **Given** the Grand Vision 360 panel is mounted inside a PC case and viewed at arm's length on a 480x480 square display, **When** the default overview renders, **Then** all text, icons, and progress bars remain legible without clipping, overlap, or truncation.
3. **Given** one of the three tools is not installed, not logged in, or temporarily unreachable, **When** the panel updates, **Then** that tool displays a clear "Unavailable" or "Offline" state while the remaining tools continue updating normally.

---

### User Story 2 - Dual Output Modes: Replace TRCC vs. Coexist with TRCC (Priority: P1)

As the owner of a Thermalright Grand Vision 360 cooler, I want to run the exact same AI dashboard either by replacing TRCC (sending frames directly to the LCD panel) or alongside TRCC (rendering a clean 480x480 view ready for TRCC Screen Cast and desktop preview), so I can test and choose whichever workflow works best on my system without reconfiguring my layouts or data sources.

**Why this priority**: Supporting both output modes was explicitly requested and guarantees the user can immediately use and evaluate the dashboard even if TRCC stays open for fan/pump/ARGB control or if direct hardware mode is preferred.

**Independent Test**: Can be fully tested by switching the output mode configuration between TRCC-Coexistence Mode (producing a borderless/clean 480x480 preview surface) and Direct Hardware Mode (targeting the attached 480x480 display) and confirming identical visual content in both modes plus clear conflict handling if TRCC already holds the device.

**Acceptance Scenarios**:

1. **Given** the user selects **TRCC-Coexistence Mode**, **When** the application starts, **Then** it leaves the cooler's hardware connection untouched and provides a clean 480x480 visual output suitable for desktop preview or capture via TRCC Screen Cast.
2. **Given** TRCC is closed and the user selects **Direct Hardware Mode**, **When** the application starts, **Then** it connects directly to the Grand Vision 360 480x480 panel and displays the rendered dashboard frames continuously.
3. **Given** TRCC is currently running and occupying the panel when the user selects **Direct Hardware Mode**, **When** connection is attempted, **Then** the application detects the conflict, informs the user with an actionable message (close TRCC or switch mode), and falls back gracefully to preview/coexistence mode instead of crashing.
4. **Given** the user switches between output modes in settings, **When** the change is applied, **Then** all active layouts, themes, icons, and collector data remain preserved.

---

### User Story 3 - Animated "Thinking" & Activity Indicators (Priority: P2)

As a developer running long prompts or agentic coding tasks, I want to see smooth animated "thinking" indicators—such as pulsing dots or a dot-matrix loading bar—next to whichever tool (Claude Code, Cursor, or Antigravity) is actively generating or thinking, so I can tell at a glance from my PC panel when an agent is still working versus ready for input.

**Why this priority**: Live thinking animations turn the panel from a passive quota meter into an active ambient companion while waiting on AI turns.

**Independent Test**: Can be fully tested by triggering active-thinking and idle state transitions (both via real tool activity signals and via the built-in state simulator) and observing smooth animation frames while active and calm low-refresh rendering when all tools return to idle.

**Acceptance Scenarios**:

1. **Given** Claude Code, Cursor, or Antigravity enters an active thinking/generating state, **When** the activity monitor detects it, **Then** that tool's card displays an animated dot-style loading indicator (e.g., sequential pulsing dots) within 2 seconds.
2. **Given** two or more tools are thinking simultaneously, **When** the panel renders, **Then** each active tool independently shows its own animated thinking indicator without interfering with the others.
3. **Given** an active tool finishes generating and returns to idle, **When** the idle state is confirmed, **Then** the animated loading dots stop cleanly and the card reverts to its calm idle state while reducing refresh activity.

---

### User Story 4 - Swappable Layouts, Themes & Live Experimentation (Priority: P2)

As a user who wants to experiment with different information setups on my white Thermalright Grand Vision 360 ARGB WHITE cooler, I want to switch between multiple layouts, toggle optional PC metrics, pick between Light/White and Dark themes, and preview or simulate states live without restarting the app, so I can find my ideal visual setup effortlessly.

**Why this priority**: The user explicitly wants to try different options of what to display and match their white ARGB hardware aesthetic; rapid experimentation ensures high usability and visual polish.

**Independent Test**: Can be fully tested by switching layouts, toggling themes (White/Light vs. Dark), enabling/disabling optional system metrics, and triggering simulated thinking/usage presets via a live control view while observing immediate updates on the 480x480 output.

**Acceptance Scenarios**:

1. **Given** the application is running, **When** the user switches between available layouts—(a) **3-Tool Overview** (all three tools side-by-side/stacked with icons, quotas, resets, and thinking dots), (b) **Active Focus** (highlights the currently thinking or most recently active tool prominently while keeping compact bars for the others), and (c) **Hybrid AI + PC Telemetry** (AI usage combined with CPU/GPU load and temperatures)—**Then** the 480x480 panel updates immediately without restarting.
2. **Given** the user wants the display to match their Grand Vision 360 ARGB WHITE build, **When** they choose the **White/Light** theme (or switch to **Dark** theme), **Then** backgrounds, typography, progress tracks, and icon contrast adapt cleanly to maintain high readability.
3. **Given** the user wants to test animations or layout behavior at high quota or active thinking states without waiting for real usage changes, **When** they enable simulation mode or trigger a test preset, **Then** the dashboard renders realistic mock percentages, reset timers, and thinking animations immediately.

---

### Edge Cases

- **Partial Tool Installation**: Only one or two of Claude Code, Cursor, or Antigravity are installed or authenticated on the machine; the unconfigured slots must show a neat "Not Configured / Offline" badge (or be hideable via layout preferences) without errors.
- **Stale or Rate-Limited Data**: A local quota source temporarily fails to refresh or hits a rate limit; the panel retains the last known values marked with a subtle stale/aged timestamp indicator rather than blanking out.
- **TRCC Contention & Device Recovery**: If the panel is unplugged, Windows goes to sleep/wakes up, or TRCC is launched while Direct Hardware Mode is active, the output layer pauses hardware writes cleanly, surfaces a clear status notice, and automatically resumes when the device becomes available again.
- **Stuck Thinking Indicator**: If an AI tool crashes or closes mid-generation without emitting an explicit completion event, a configurable activity timeout ensures the animated thinking dots do not spin forever.
- **High-Contrast Legibility at 480x480**: Long model names, multi-pool quotas, or large numbers never overflow card bounds or render below readable sizes on a 2.8"–3.5" 480x480 square LCD.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: System MUST collect local usage/quota status (percentage used or remaining, reset countdown when available, and connection state) independently for **Claude Code**, **Cursor**, and **Antigravity**.
- **FR-002**: System MUST NOT transmit user source code, prompt text, conversation history, or credentials outside the local machine, and MUST NOT consume paid LLM tokens merely to poll usage status.
- **FR-003**: System MUST render every dashboard layout onto a native **480x480 pixel** square canvas matching the Thermalright Grand Vision 360 display proportions.
- **FR-004**: System MUST display recognizable brand icons and distinct status labels for Claude Code, Cursor, and Antigravity across all AI-focused layouts.
- **FR-005**: System MUST support **TRCC-Coexistence Mode**, presenting the rendered 480x480 canvas in a clean local preview/capture surface compatible with TRCC Screen Cast without claiming the cooler's hardware connection.
- **FR-006**: System MUST support **Direct Hardware Mode**, transmitting rendered 480x480 frames directly to the Thermalright Grand Vision 360 display when TRCC is not holding the device.
- **FR-007**: System MUST detect hardware contention (such as TRCC holding the display), display an actionable status message, and fall back to TRCC-Coexistence / Preview mode without crashing.
- **FR-008**: System MUST monitor per-tool activity state (idle vs. thinking/generating) and render an animated dot-style loading indicator on each active tool's section while thinking.
- **FR-009**: System MUST automatically clear a thinking indicator if a tool finishes generating or exceeds a configurable stale-activity timeout.
- **FR-010**: System MUST provide at least three switchable visual layouts: **3-Tool Overview**, **Active Focus**, and **Hybrid AI + PC Telemetry** (supporting optional CPU/GPU temperature and utilization readings).
- **FR-011**: System MUST provide at least two visual themes—**White/Light** (matched to the Grand Vision 360 ARGB WHITE cooler) and **Dark**—with instant switching at runtime.
- **FR-012**: System MUST allow users to switch layouts, themes, visible tools/widgets, output modes, and simulated test states (mock usage percentages and mock thinking dots) at runtime without restarting the application, and persist user preferences locally.
- **FR-013**: System MUST use adaptive frame pacing so smooth animations run only while thinking indicators or transitions are active, keeping idle background resource usage minimal.

### Key Entities

- **ToolStatus**: Represents the current state of one monitored AI tool (`claude_code`, `cursor`, `antigravity`), including display name, brand icon reference, connection state (`online`, `stale`, `offline`, `unconfigured`), activity state (`idle`, `thinking`), quota metrics (percentage used, secondary/weekly percentage if applicable, reset timestamp), and last-updated time.
- **SystemTelemetry**: Optional host metrics snapshot containing CPU load/temperature, GPU load/temperature, and memory usage for hybrid layouts.
- **DashboardProfile**: Persisted user preference defining the active layout (`overview`, `focus`, `hybrid`), color theme (`white`, `dark`), enabled tools/widgets, polling intervals, and output mode (`trcc_coexist`, `direct_hardware`).
- **FrameOutputTarget**: Abstract destination receiving rendered 480x480 frames—either the local preview/Screen Cast surface or the direct Thermalright display transport—reporting connection health and contention errors.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Users can launch the dashboard in TRCC-Coexistence Mode and see a live 480x480 view with icons and status for all configured tools within 5 seconds of startup.
- **SC-002**: Users can switch between TRCC-Coexistence Mode and Direct Hardware Mode, as well as between all 3 layouts and both themes (White/Light and Dark), in under 2 seconds without restarting or losing configuration.
- **SC-003**: When an AI tool transitions to thinking (real or simulated), the animated dot loading indicator appears on the 480x480 canvas within 2 seconds and animates smoothly at 10+ frames per second until the tool returns to idle.
- **SC-004**: When all monitored tools are idle, background CPU utilization stays below 2% on a modern desktop PC while maintaining periodic quota refreshes.
- **SC-005**: 100% of collector failure scenarios (missing tool, unauthenticated session, timeout, or TRCC hardware lock) degrade gracefully with clear status indicators and zero unhandled application crashes.

## Assumptions

- The target hardware is a **Thermalright Grand Vision 360 ARGB WHITE** running on Windows 10 or Windows 11 (x64) with a 480x480 square LCD.
- Users may keep TRCC running for fan curves, pump speed, or ARGB lighting while testing TRCC-Coexistence Mode, and will close TRCC (or ensure it is not claiming the LCD) when testing Direct Hardware Mode.
- Local quota and activity signals for Claude Code, Cursor, and Antigravity can be read from each tool's local configuration, local status hooks, session state, or local service endpoints on the user's machine; exact per-tool adapter mechanics will be finalized during technical planning (`/speckit-plan`), with graceful fallback when a tool does not expose live thinking or quota signals on a given setup.
- First-time visual verification can be completed entirely on-screen via preview/simulation even before connecting or releasing the physical USB display.
