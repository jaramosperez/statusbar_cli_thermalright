# Livelier Single-Tool HUD Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the terminal single-tool HUD feel alive: a last-hour activity sparkline,
a burn rate and a heartbeat that cost nothing while idle, plus motion that runs only
while thinking.

**Architecture:**
- **Data.** Two new `ToolDetails` fields, filled by a Claude JSONL scan of the last
  60 min.
- **Rendering.** Drawn by the single-HUD renderers in Python
  (`src/statusbar/renderer/layouts/terminal/`) and Rust (`src/renderer/terminal.rs`).
- **Parity.** Every change lands in both languages; parity is enforced by the
  recorded Python fixtures and `scripts/render_parity.py`.

**Tech Stack:**
- Python 3.12 (Pillow, pydantic) and Rust (image, ab_glyph, chrono, serde_json).
- Tests: pytest, cargo test.

**Spec:** `docs/superpowers/specs/2026-12-01-livelier-hud-design.md`

## Global Constraints

- **Idle cost.** No change to idle fps or idle CPU/USB cost. Idle motion is driven
  by the wall-clock second, never by `anim_tick` (it is 0 while idle).
- **Parity.** Python and Rust stay visually identical:
  - `uv run python scripts/render_parity.py` reports `ok` for every scenario;
  - all `cargo test`, `pytest`, `cargo clippy --all-targets -- -D warnings` and
    `ruff check src tests` pass.
- **Readability.** Motion never covers digits or text.
- **Sparkline data.** 12 buckets of 5 minutes covering the last 60 min, oldest
  first.
- **Burn-rate format.** `$X.XX/h`, gold (`pal.gold_label`).
- **Heartbeat.** On when `now.second` is even.
- **Fill sweep.** A lighter 12 px band at `(anim_tick * 8) % fill_width` inside the
  filled part, only while thinking.
- **Typewriter.** The visible chars of the current action are
  `min(len, 2 + 30 * secs_since(last_activity_at))`, or the full text when
  `last_activity_at` is None.

## Review Focus

1. **No activity in the last hour** (all buckets 0): band shows `1h` and an empty
   baseline, no bars, and `$0.00/h`. It must not crash on max=0.
2. **Cursor / Antigravity focus** (fields None): band is hidden and the layout is
   unchanged from today.
3. **A long ecosystem block** (P/Sk/MCP + TOK + USD) plus the band: the USD row is
   clipped before it overlaps the band.
4. **Restored cache from an older version** without the new fields: it loads with
   the fields None.
5. **Clock skew** (`last_activity_at` in the future): the typewriter shows the full
   text, not an empty or negative slice.

---

### Task 1: `ToolDetails` fields

**Files:**
- Modify: `src/statusbar/models.py:139` (after `cost_month_usd`), `src/models.rs:248`
  (same).
- Test: `tests/fixtures/python/generate_fixtures.py`, `tests/python_compat.rs`.

**Interfaces:**
- Produces, Python: `activity_buckets: list[int] | None = None` and
  `cost_last_hour_usd: float | None = None`.
- Produces, Rust: `pub activity_buckets: Option<Vec<u64>>` and
  `pub cost_last_hour_usd: Option<f64>`, both `#[serde(default)]`.

- [ ] **Step 1:** In `generate_fixtures.py`, give one cached tool
  `activity_buckets=[0,0,3,0,0,0,0,0,0,120,4000,9]` and `cost_last_hour_usd=1.23`.
  Regenerate: `uv run python tests/fixtures/python/generate_fixtures.py`.
- [ ] **Step 2:** Run `cargo test --test python_compat`. Expected: FAIL (unknown
  fields are dropped on write-back).
- [ ] **Step 3:** Add the fields in both models, in the same order as Python. Also
  add a Review Focus #4 test to `tests/python_compat.rs`: a state cache JSON without
  the fields deserializes with both `None`.
- [ ] **Step 4:** Run `cargo test --test python_compat && uv run pytest -q`.
  Expected: PASS.
- [ ] **Step 5:** Commit `feat: activity_buckets and cost_last_hour_usd in ToolDetails`.

### Task 2: Claude last-hour activity scan

**Files:**
- Modify: `src/statusbar/collectors/local_insights.py`,
  `src/statusbar/collectors/claude_code.py` (`_enrich_details`),
  `src/collectors/local_insights.rs`, `src/collectors/claude.rs` (`enrich_details`).
- Test: `tests/fixtures/python/generate_claude_fixtures.py`,
  `tests/claude_collector.rs`, `tests/unit/test_local_insights.py`.

**Interfaces:**
- Consumes: Task 1 fields; the existing `_extract_tokens_and_cost` /
  `extract_tokens_and_cost`, and the `(message.id, requestId)` dedup.
- Produces, Python:
  `inspect_claude_recent_activity(claude_dir: Path | None, *, now: datetime) -> dict`
  returning `{"activity_buckets": list[int] (12), "cost_last_hour_usd": float (2 dp)}`,
  or `{}` when there is no projects dir.
- Produces, Rust: `pub fn inspect_claude_recent_activity(claude_dir: Option<&Path>,
  now: DateTime<Utc>) -> Option<RecentActivity>`, with
  `pub struct RecentActivity { pub buckets: [u64; 12], pub cost_usd: f64 }`.
- The collector copies the result into the details on every poll and ingest.

- [ ] **Step 1:** Add a pytest test
  `test_recent_activity_buckets_dedup_and_cost`. Write one JSONL where:
  - `now` = 2026-11-30T15:07:42Z;
  - records at 14:05 (outside the window), 14:10, 15:00 twice with the same
    `message.id` + `requestId`, and 15:07;
  - the model is `claude-sonnet-5-5` with known usage.

  Assert:
  - the 14:05 record is excluded;
  - the duplicate is counted once;
  - bucket index = `11 - floor((now - ts) / 300 s)`;
  - `cost_last_hour_usd` equals `round(sum of estimate_cost_usd, 2)`.
- [ ] **Step 2:** Run it. Expected: FAIL (`inspect_claude_recent_activity`
  undefined).
- [ ] **Step 3:** Implement it in Python.
  - Only scan files with `mtime >= now - 3600 s`.
  - The window is `now - 3600 s < ts <= now`, and `ts` is parsed as ISO UTC.
  - Skip records without a parseable timestamp.
  - Cache per file on `(mtime_ns, size)`: store the deduped `(ts, tokens, cost)`
    list.
  - Call it from `_enrich_details`.
- [ ] **Step 4:** In `generate_claude_fixtures.py`, add 15:00Z and 14:30Z records
  (with one duplicate) to `proj-c/session3.jsonl`, then regenerate.
- [ ] **Step 5:** Implement the Rust mirror.
- [ ] **Step 6:** Run `cargo test && uv run pytest -q`. Expected: PASS, with
  `claude_collector_matches_python` covering the new fields.
- [ ] **Step 7:** Commit `feat: last-hour Claude activity buckets and burn rate`.

### Task 3: Sparkline band, burn rate and heartbeat (idle-safe)

**Files:**
- Modify: `src/statusbar/renderer/layouts/terminal/single_hud.py`,
  `src/renderer/terminal.rs`.
- Test: `scripts/render_parity.py` (`_tool_scenarios`), `tests/render.rs`.

**Interfaces:**
- Consumes: Task 1 fields.
- Produces, Python: `_draw_activity_band(hud, details) -> None` and
  `_draw_heartbeat(hud, clock_x: int) -> None`.
- Produces, Rust: mirrored as private fns.
- Produces: band constants `BAND_TOP = 384`, `BAND_BARS_H = 28`; `ECO_BOTTOM`
  becomes `BAND_TOP - 4` when the band is shown, else 422.

Layout (x from 12 to 468):
- `1h` label (`f.sm_bold`, muted) at (12, BAND_TOP + 8).
- 12 bars from x = 44, each 22 px wide with a 4 px gap.
  - Bars are bottom-aligned at `BAND_TOP + 34`.
  - Height = `round(28 * v / max)`, at least 1 when v > 0; no bars when max = 0.
  - Color: `pal.bar_green_dim`; the newest bar uses `pal.bar_green`.
- `$X.XX/h` right-aligned at `RIGHT`, at y = BAND_TOP + 8.
- The heartbeat is a 4x4 dot at `(clock_x - 9, 13)`.
  - Color: `pal.bar_green` when `now.second % 2 == 0`, else `pal.divider`.
  - It uses `hud.now` in both renderers, and the header clock also moves to
    `hud.now`, so parity is deterministic.

- [ ] **Step 1:** In `_tool_scenarios`, give the `claude_think_rich` and
  `idle_online_cached` Claude statuses:
  - buckets `[0,0,2000,0,0,15000,40000,9000,0,0,120000,30000]`;
  - `cost_last_hour_usd=4.1`.

  Add a scenario `idle_quiet_hour` with all zeros and `0.0` (Review Focus #1).
  Add a Python unit test that renders a Cursor-focused frame with both fields None
  and asserts it is pixel-identical to the frame before this change (Review Focus
  #2; render once with a fixture profile).
- [ ] **Step 2:** Run `uv run python scripts/render_parity.py`. Expected: the new
  scenarios match only after both sides draw the band (FAIL / diff until Step 4).
- [ ] **Step 3:** Implement in Python, including the ecosystem clipping (Review
  Focus #3: the USD row is drawn only if `y + 22 <= ECO_BOTTOM`).
- [ ] **Step 4:** Implement in Rust.
- [ ] **Step 5:** Run `render_parity.py`, `cargo test`, `pytest` and both linters.
  Expected: all `ok` / PASS.
- [ ] **Step 6:** Commit `feat: activity sparkline, burn rate and heartbeat in HUD`.

### Task 4: Thinking motion (fill sweep and typewriter)

**Files:**
- Modify: `src/statusbar/renderer/layouts/terminal/pixels.py` (`draw_pixel_bar`),
  `src/renderer/pixels.rs` (`draw_pixel_bar`), `single_hud.py` (`_draw_thinking`),
  `src/renderer/terminal.rs` (thinking row).
- Test: `scripts/render_parity.py`, `tests/render.rs`.

**Interfaces:**
- Consumes: the existing `draw_pixel_bar(..., is_thinking, anim_tick, ...)`.
- Produces, Python: `typed_prefix(text: str, last_activity_at: datetime | None,
  now: datetime) -> str`.
- Produces, Rust: `typed_prefix(text: &str, last_activity_at: Option<DateTime<Utc>>,
  now: DateTime<Utc>) -> String`.
- Both count chars, not bytes.

- [ ] **Step 1:** Add the pytest test `test_typed_prefix`, with text = "Bash: cargo
  test" (16 chars):
  - None → full text;
  - 0.1 s → 5 chars;
  - 10 s → full;
  - −5 s (future) → full (Review Focus #5).

  Add the mirror Rust unit test.
- [ ] **Step 2:** Run both. Expected: FAIL (undefined).
- [ ] **Step 3:** Implement `typed_prefix` in both languages.
  - Use it in the thinking row for `current_action`.
  - Add the fill sweep in `draw_pixel_bar`: while thinking, with `fill_w > 12`, draw
    a band from `x + (anim_tick*8) % fill_w`, 12 px wide (clipped to the fill), in
    the fill color mixed 50% with white.
  - Bar fills carry no text, so the sweep never touches digits.
  - While thinking, the newest sparkline bar uses the tool accent
    (`pal.badge_bg[focus_tid]`) instead of `pal.bar_green`.
- [ ] **Step 4:** Add a `render_parity.py` scenario `claude_think_typing` with:
  - `anim_tick=3`;
  - `last_activity_at = now - 0.2 s`;
  - `current_action="Bash: cargo test --release"`.
- [ ] **Step 5:** Run `render_parity.py`, `cargo test`, `pytest` and both linters.
  Expected: all PASS.
- [ ] **Step 6:** Commit `feat: thinking sweep and typed action in HUD`.

### Task 5: Ship to the installed panel

- [ ] **Step 1:** Run
  `powershell -ExecutionPolicy Bypass -File scripts\install-windows.ps1 -NoHooks`.
  Expected: "Started.".
- [ ] **Step 2:** Run `curl --noproxy '*' http://127.0.0.1:18480/api/frame.png` and
  look at it. Expected: a sparkline with real buckets, `$X.XX/h`, and the heartbeat
  dot left of the clock.
- [ ] **Step 3:** `git push`.
