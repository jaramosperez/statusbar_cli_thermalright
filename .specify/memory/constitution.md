# Statusbar — Thermalright Grand Vision 360 AI Panel Constitution

## Core Principles

### I. Dual-Mode Hardware Independence

Rendering and data collection MUST be strictly decoupled from the display transport. The exact same 480x480 rendered frame MUST be routable to either:
- **Direct USB Mode** (sending frames directly to the Thermalright Grand Vision 360 LCD over USB, replacing TRCC), or
- **TRCC-Coexistence Mode** (exposing a local 480x480 preview window and/or local web view suitable for TRCC Screen Cast without claiming the USB device).

*Rationale*: Users must be able to switch between replacing TRCC and keeping TRCC open, or preview layouts without hardware attached, with zero changes to collectors or visual layouts.

### II. Modular, Fault-Tolerant Collectors

Each data source (Claude Code, Cursor, Antigravity, and optional PC telemetry) MUST be implemented as an isolated collector behind a unified status contract with its own polling/event cadence, local cache, and explicit stale/offline reporting. A failure, missing installation, expired session, or timeout in one collector MUST NEVER block, crash, or degrade other collectors or the display renderer.

*Rationale*: AI tools may be installed selectively, closed, offline, or rate-limited at any moment; the panel must stay live and informative at all times.

### III. Local-First & Privacy-Preserving

All session tokens, local state files, usage counters, and telemetry MUST remain strictly on the user's machine. Collectors MUST NEVER transmit prompt contents, source code, conversation history, or credentials to third-party servers, and MUST NEVER consume paid LLM tokens solely to poll quota or activity status.

*Rationale*: Reading local tool state and quota endpoints touches sensitive developer credentials and workflows; privacy and zero token waste are non-negotiable.

### IV. Visual Composability & Live Experimentation

Layouts, brand icons, themes (including a Light/White theme tailored to the Grand Vision 360 ARGB WHITE aesthetic and a Dark theme), and animated thinking indicators MUST be cleanly separated from data collectors and hot-switchable at runtime without restarting the application. Simulated/mock collector states MUST be supported so visual layouts and animations can be iterated rapidly.

*Rationale*: Discovering the ideal at-a-glance layout for a 480x480 PC-case display requires fast, frictionless visual experimentation.

### V. Windows-First Reliability & Low Overhead

The application MUST target Windows 10/11 natively, keep background CPU and memory footprint minimal via adaptive frame pacing (higher frame rate only while animated thinking indicators or transitions are active; low refresh rate when idle), and recover cleanly from USB disconnect/reconnect, sleep/wake cycles, or TRCC lock conflicts with clear user feedback.

*Rationale*: A background status monitor running alongside IDEs and builds must never noticeably tax system resources or silently freeze after system sleep.

### VI. Spec-Driven Development & Verification

Every feature MUST progress through the Spec Kit workflow (`spec` -> `plan` -> `tasks` -> `implement`). Every collector, state machine, and layout renderer MUST be verifiable automatically without requiring physical Thermalright USB hardware attached, using deterministic unit tests, mock data states, and rendered image/frame assertions.

*Rationale*: Hardware-independent automated verification prevents regressions and keeps iteration fast even when the physical LCD is unavailable or occupied by TRCC.

## Platform & Hardware Constraints

- **Target Display Hardware**: Thermalright Grand Vision 360 ARGB WHITE (480x480 square IPS LCD, USB `87AD:70DB`), while keeping resolution and transport parameters configurable for portability.
- **Target OS**: Windows 10 and Windows 11 (x64).
- **Resilience to Contention**: Direct USB access MUST detect when TRCC or another process holds the USB interface and report a clear, actionable conflict without crashing, allowing instant fallback to TRCC-Coexistence / Preview mode.

## Development Workflow & Quality Gates

- **Specification Before Code**: No feature implementation begins until `spec.md`, `plan.md`, and `tasks.md` are reviewed and aligned with this constitution.
- **Traceability**: Functional requirements (`FR-*`), user stories, and verification tasks MUST remain traceable across spec, plan, and implementation artifacts.
- **Clean Repo Hygiene**: Local machine state, credentials, and temporary screenshots MUST remain untracked in git.

## Governance

This constitution supersedes ad-hoc design choices across the `statusbar` repository. Amendments require:
1. Documenting the proposed change and rationale in `.specify/memory/constitution.md`.
2. Incrementing the semantic version (`MAJOR` for incompatible principle removals or redefinitions, `MINOR` for new principles or material expansions, `PATCH` for clarifications and non-semantic refinements).
3. Updating `Last Amended` to the ISO date (`YYYY-MM-DD`) of the change and verifying downstream specs/plans remain compliant.

Compliance with these principles MUST be verified during `/speckit-plan` and code/spec reviews; any intentional deviation MUST be explicitly justified in the feature's `plan.md`.

**Version**: 1.0.0 | **Ratified**: 2026-11-30 | **Last Amended**: 2026-11-30
