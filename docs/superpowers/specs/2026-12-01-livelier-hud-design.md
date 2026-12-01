# Livelier single-tool HUD — design

## Intent
The 480x480 terminal single-tool HUD feels static. The user wants it to feel more
alive. Two parts:
- **(A)** Use the ~70 px left empty after the PWD and prompt rows were removed. Show
  live data and add a heartbeat, at no extra idle cost.
- **(B)** Add motion only while the tool is thinking. The panel already renders at
  10–30 fps then, and that is when people look at it.

## Goals
- **Activity sparkline.** Tokens per 5-minute bucket over the last 60 min (12 bars)
  for the focused tool, drawn in the empty band above the status line.
- **Burn rate.** Estimated USD spent in the last 60 min, shown as `$X.XX/h` next to
  the sparkline.
- **Heartbeat.** A small dot next to the header clock alternates on/off every
  second. It is driven by the wall-clock second, because `anim_tick` stays at 0
  while idle, so it works at idle 1 fps.
- **While thinking:**
  - a bright band sweeps across the filled part of each bar, driven by `anim_tick`;
  - the current action types in (characters shown grow with time since
    `last_activity_at`);
  - the newest sparkline bar is drawn in the accent color.

## Non-goals
- **Bar colors by percent.** Already exist: green < 75 % ≤ amber < 90 % ≤ red.
- **Animated mascot (option C).** Deferred.
- **Raising idle fps.** Not part of this change.
- **Multi-tool layout and the card layouts.** Untouched.

## Anti-goals
- Anything that raises idle USB traffic or CPU.
- Motion that makes numbers hard to read: the sweep never covers digits.
- A Python vs Rust visual mismatch: `scripts/render_parity.py` must stay green.

## Approaches (picked: A + B)
- **A, live data:** no idle cost; uses the empty space.
- **B, motion only while thinking:** uses frames that are already rendered.
- **C, animated sprite:** most expressive, but needs 2–4 fps idle and is subjective.
  Deferred.

## Design

### Data
- **Model.** `ToolDetails` gets two fields:
  - `activity_buckets: list[int] | None`: 12 token counts, oldest first;
  - `cost_last_hour_usd: float | None`.
- **Persistence.** Both persist in `state_cache.json` like the other details. The
  Rust model mirrors them; the `python_compat` fixtures are regenerated.
- **Claude.** A new `inspect_claude_recent_activity(claude_dir, now)` scans JSONL
  files modified in the last 60 min. It uses the same per-message dedup and cost
  estimate as the daily totals, buckets by 5 min, and caches per file on
  `(mtime, size)`.
- **Other tools.** Cursor and Antigravity leave the fields `None`; the band is then
  hidden.

### Rendering (single HUD, Python and Rust)
- **Band position.** Above the status-line divider (y≈426); the ecosystem block is
  capped above it.
- **Band content.** 12 bars, max height ≈ 28 px, scaled to the max bucket (min
  1 px when > 0).
- **Labels.** The label `1h` sits on the left and `$X.XX/h` (gold) on the right.
- **Heartbeat.** A 4x4 dot left of the clock; on when `now.second` is even.
- **Sweep.** While thinking, a lighter 12 px band moves across each filled bar,
  positioned at `(anim_tick * 8) % fill_width`.
- **Typewriter.**
  - Shown text = the first `min(len, 2 + 30 * secs_since_last_activity)` chars of
    the current action.
  - The full text shows when that time is unknown.

### Testing
- **Parity.** The Python fixture generator records the new collector outputs
  (dedup, buckets, cost) and the Rust tests replay them.
- **Render parity.** `scripts/render_parity.py` gets scenarios with the sparkline,
  an idle heartbeat on and off, and thinking with the sweep and typing.

## Left to the builder
- Exact pixel offsets and colors from the existing palette (accent = tool badge
  color, dim = `bar_*_dim`).
- Clipping the ecosystem rows when the band is shown.
