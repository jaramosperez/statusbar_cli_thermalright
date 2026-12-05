# Quickstart & Validation Guide: Thermalright Grand Vision 360 AI Usage Panel

**Feature**: `001-thermalright-ai-panel`  
**Date**: 2026-11-30  
**Contracts**: [local-api.md](./contracts/local-api.md) | [collector-and-transport.md](./contracts/collector-and-transport.md)

This guide defines the end-to-end validation scenarios to verify the dashboard once implementation is complete.

---

## Prerequisites

- **OS**: Windows 10 or Windows 11 (x64)
- **Tooling**: `uv` (`>=0.12`), Python `>=3.12` (recommended `3.13` via `uv` if native wheels require it)
- **Hardware (only for Flow C)**: Thermalright Grand Vision 360 ARGB WHITE connected via USB (`VID 0x87AD : PID 0x70DB`) with `WinUSB` bound for direct mode when TRCC is closed.

---

## 1. Setup & Automated Verification (No Hardware Required)

Install dependencies and run the automated unit, renderer, contract, and mock-transport test suite:

```powershell
uv sync --dev
uv run pytest
```

**Expected outcome**:
- All unit, contract, and renderer tests pass without a physical Thermalright panel connected.
- Automated assertions verify 480x480 RGB image output, White/Light vs. Dark theme contrast, animated dot-frame progression, and USB `87AD:70DB` 64-byte header + 16 KiB chunk/ZLP framing.

---

## 2. Validation Flow A: TRCC-Coexistence Mode & Live Visual Experimentation

1. Keep **TRCC** open (optional) managing fans/ARGB.
2. Start the statusbar service in default coexistence mode:
   ```powershell
   uv run statusbar
   ```
3. Open **Control Studio** in your browser at `http://127.0.0.1:18480/` and the **480x480 canvas** at `http://127.0.0.1:18480/canvas` (or enable **Show 480x480 Preview Window** in Control Studio).
4. **Verify**:
   - All three tool cards (**Claude Code**, **Cursor**, **Antigravity**) appear with brand icons, quota bars, reset countdowns, or clean `Offline`/`Unconfigured` badges.
   - Switch between layouts (`overview`, `focus`, `hybrid`) and themes (`white` vs. `dark`) in Control Studio — `/canvas` updates within 2 seconds without restarting.
   - Trigger simulation preset `all_thinking` (`POST /api/simulate`) — pulsing loading dots animate smoothly at 10+ FPS on all active cards, then stop cleanly when cleared (`none`).
   - In **TRCC**, select **Screen Cast** and capture the `/canvas` browser view or borderless 480x480 preview window onto the Grand Vision 360 LCD.

---

## 3. Validation Flow B: Local Hooks & Live AI Signals

1. Install the non-blocking local hooks (optional, reversible) for Claude Code and Cursor:
   ```powershell
   uv run statusbar install-hooks
   ```
2. **Verify Claude Code**: Send a prompt in Claude Code -> `Claude Code` card switches to `thinking` with animated dots, reverts to `idle` on `Stop`, and reflects `5h`/`7d` `statusLine` percentages in `GET /api/state`.
3. **Verify Cursor**: Submit a prompt in Cursor -> prompt is **not** blocked (`{"continue": true}`), `Cursor` card animates while running, and returns to `idle` on `stop`.
4. **Verify Antigravity**: With Antigravity running, verify `GET /api/state` reports per-model quota status and switches to `thinking` automatically whenever a conversation enters `RUN_STATE_RUNNING`.

---

## 4. Validation Flow C: Direct Hardware Mode (Replace TRCC) & Contention Fallback

1. **Contention test (TRCC still open)**:
   - In Control Studio, switch `output_mode` to `direct_hardware` (`PATCH /api/profile`).
   - **Expected outcome**: App does **not** crash; `/api/health` reports `fallback_active: true` with an actionable message (`close TRCC or check WinUSB driver`), and preview output continues seamlessly.
2. **Direct USB test (TRCC closed)**:
   - Close TRCC completely (including its system tray process).
   - Ensure `87AD:70DB` uses `WinUSB` (if Windows still binds a proprietary driver, bind `WinUSB` via Zadig).
   - Keep or re-apply `output_mode: "direct_hardware"` — within 5 seconds the transport connects to `Thermalright 87AD:70DB` (`connected: true`, `fallback_active: false`) and streams live 480x480 frames directly to the Grand Vision 360 ARGB WHITE LCD.
3. Switch back to `trcc_coexist` in Control Studio when you want to re-open TRCC.
