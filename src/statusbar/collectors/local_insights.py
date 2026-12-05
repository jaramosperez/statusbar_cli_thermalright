"""Fast, TTL-cached pure-local scanners for git, ecosystem counts, and JSONL usage."""

from __future__ import annotations

import json
import re
import subprocess
import time
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from statusbar.models import ToolId

_GIT_CACHE: dict[str, tuple[float, tuple[str | None, str | None, int | None]]] = {}
_ECO_CACHE: dict[tuple[ToolId, str], tuple[float, dict[str, int]]] = {}
_JSONL_FILE_CACHE: dict[str, tuple[int, int, dict[str, tuple[int, float]]]] = {}
_JSONL_SUMMARY_CACHE: dict[str, tuple[float, dict[str, int | float]]] = {}
_AG_TRANSCRIPT_FILE_CACHE: dict[str, tuple[int, int, dict[str, Any]]] = {}
_AG_SUMMARY_CACHE: dict[str, tuple[float, dict[str, int]]] = {}
_CLAUDE_LATEST_CACHE: dict[str, tuple[float, int, int, dict[str, Any]]] = {}
_AG_CWD_CACHE: dict[str, tuple[float, Path | None]] = {}
_VERSION_CACHE: dict[str, str | None] = {}


def format_compact_tokens(count: int | None) -> str:
    """Format integer token counts into compact CLI notation (e.g., 6.5K, 1.2M, 1.1B)."""
    if count is None:
        return "--"
    val = max(0, int(count))
    if val >= 1_000_000_000:
        return f"{val / 1_000_000_000:.1f}B"
    if val >= 1_000_000:
        return f"{val / 1_000_000:.1f}M"
    if val >= 1_000:
        return f"{val / 1_000:.1f}K"
    return str(val)


def _read_json(path: Path) -> dict[str, Any]:
    if not path.is_file():
        return {}
    try:
        obj = json.loads(path.read_text(encoding="utf-8"))
        return obj if isinstance(obj, dict) else {}
    except Exception:
        return {}


def _count_dir_entries(path: Path) -> int:
    if not path.is_dir():
        return 0
    try:
        return sum(1 for item in path.iterdir() if not item.name.startswith("."))
    except Exception:
        return 0


def inspect_git_workspace(
    cwd: Path | None,
    *,
    ttl_sec: float = 5.0,
) -> tuple[str | None, str | None, int | None]:
    """Return (cwd_name, git_branch, git_modified_count) with 5s TTL caching."""
    if cwd is None or not cwd.exists():
        return None, None, None
    key = str(cwd.resolve())
    now = time.monotonic()
    cached = _GIT_CACHE.get(key)
    if cached is not None and (now - cached[0]) < ttl_sec:
        return cached[1]

    cwd_name = cwd.name or str(cwd)
    branch: str | None = None
    modified: int | None = None
    try:
        br = subprocess.run(
            ["git", "-C", key, "symbolic-ref", "--short", "HEAD"],
            capture_output=True,
            text=True,
            timeout=0.6,
            check=False,
        )
        if br.returncode != 0 or not br.stdout.strip():
            br = subprocess.run(
                ["git", "-C", key, "rev-parse", "--abbrev-ref", "HEAD"],
                capture_output=True,
                text=True,
                timeout=0.6,
                check=False,
            )
        if br.returncode == 0 and br.stdout.strip():
            branch = br.stdout.strip()
            st = subprocess.run(
                ["git", "-C", key, "status", "--porcelain"],
                capture_output=True,
                text=True,
                timeout=0.6,
                check=False,
            )
            if st.returncode == 0:
                modified = sum(1 for line in st.stdout.splitlines() if line.strip())
    except Exception:
        pass

    result = (cwd_name, branch, modified)
    _GIT_CACHE[key] = (now, result)
    return result


def inspect_ecosystem_counts(
    tool_id: ToolId,
    home: Path | None = None,
    *,
    ttl_sec: float = 60.0,
) -> dict[str, int]:
    """Count local plugins, skills, agents, hooks, and MCP servers with 60s TTL cache."""
    base = home or Path.home()
    cache_key = (tool_id, str(base))
    now = time.monotonic()
    cached = _ECO_CACHE.get(cache_key)
    if cached is not None and (now - cached[0]) < ttl_sec:
        return cached[1]

    counts: dict[str, int] = {}
    if tool_id == ToolId.claude_code:
        claude_dir = base / ".claude"
        settings = _read_json(claude_dir / "settings.json")
        claude_json = _read_json(base / ".claude.json")

        enabled_plugins = settings.get("enabledPlugins")
        plugins = _count_dir_entries(claude_dir / "plugins")
        if isinstance(enabled_plugins, dict):
            plugins = max(plugins, sum(1 for v in enabled_plugins.values() if v))

        skills = _count_dir_entries(claude_dir / "skills") + _count_dir_entries(
            base / ".agents" / "skills"
        )
        agents = _count_dir_entries(claude_dir / "agents")

        hooks_cfg = settings.get("hooks")
        hooks_total = 0
        if isinstance(hooks_cfg, dict):
            for entries in hooks_cfg.values():
                if isinstance(entries, list):
                    for entry in entries:
                        if isinstance(entry, dict) and isinstance(entry.get("hooks"), list):
                            hooks_total += len(entry["hooks"])
                        else:
                            hooks_total += 1

        mcps = 0
        for obj in (settings, claude_json):
            srv = obj.get("mcpServers")
            if isinstance(srv, dict):
                mcps += len(srv)

        counts = {
            "plugins_count": plugins,
            "skills_count": skills,
            "agents_count": agents,
            "hooks_count": hooks_total,
            "mcps_count": mcps,
        }
    elif tool_id == ToolId.cursor:
        cursor_dir = base / ".cursor"
        hooks_json = _read_json(cursor_dir / "hooks.json")
        mcp_json = _read_json(cursor_dir / "mcp.json")
        hooks_cfg = hooks_json.get("hooks")
        hooks_total = 0
        if isinstance(hooks_cfg, dict):
            for entries in hooks_cfg.values():
                if isinstance(entries, list):
                    hooks_total += len(entries)
        mcp_servers = mcp_json.get("mcpServers")
        mcps = len(mcp_servers) if isinstance(mcp_servers, dict) else 0
        skills = _count_dir_entries(cursor_dir / "rules") + _count_dir_entries(
            base / ".agents" / "skills"
        )
        counts = {
            "plugins_count": _count_dir_entries(cursor_dir / "extensions"),
            "skills_count": skills,
            "agents_count": 0,
            "hooks_count": hooks_total,
            "mcps_count": mcps,
        }
    elif tool_id == ToolId.antigravity:
        ag_dir = base / ".gemini"
        plugins = _count_dir_entries(ag_dir / "config" / "plugins")
        skills = _count_dir_entries(base / ".agents" / "skills") + _count_dir_entries(
            ag_dir / "antigravity-cli" / "builtin" / "skills"
        )
        mcps = _count_dir_entries(ag_dir / "antigravity-cli" / "mcp")
        hooks_json = _read_json(ag_dir / "config" / "hooks.json")
        hooks_total = 0
        if isinstance(hooks_json.get("hooks"), dict):
            for entries in hooks_json["hooks"].values():
                if isinstance(entries, list):
                    hooks_total += len(entries)
        else:
            for plugin_val in hooks_json.values():
                if not isinstance(plugin_val, dict):
                    continue
                if plugin_val.get("enabled") is False:
                    continue
                for k, v in plugin_val.items():
                    if k != "enabled" and isinstance(v, list):
                        hooks_total += len(v)
        counts = {
            "plugins_count": plugins,
            "skills_count": skills,
            "agents_count": 0,
            "hooks_count": hooks_total,
            "mcps_count": mcps,
        }

    _ECO_CACHE[cache_key] = (now, counts)
    return counts


# USD per million tokens: (input, output, cache read), most specific model first.
# Cache writes cost 1.25x input (5 min TTL) or 2x input (1 h TTL).
_MODEL_PRICES: tuple[tuple[str, tuple[float, float, float]], ...] = (
    ("fable-5-2", (8.0, 40.0, 0.20)),
    ("mythos-5-2", (8.0, 40.0, 0.20)),
    ("fable", (10.0, 50.0, 1.0)),
    ("mythos", (10.0, 50.0, 1.0)),
    ("opus-5-5", (4.0, 20.0, 0.20)),
    ("opus-5", (5.0, 25.0, 0.50)),
    ("opus-4-8", (5.0, 25.0, 0.50)),
    ("opus-4-7", (5.0, 25.0, 0.50)),
    ("opus-4-6", (5.0, 25.0, 0.50)),
    ("opus-4-5", (5.0, 25.0, 0.50)),
    ("opus", (15.0, 75.0, 1.50)),
    ("sonnet-5-5", (2.0, 10.0, 0.10)),
    ("sonnet-5", (2.0, 10.0, 0.20)),
    ("sonnet", (3.0, 15.0, 0.30)),
    ("haiku-5-5", (0.10, 0.50, 0.01)),
    ("haiku-4-5", (1.0, 5.0, 0.10)),
    ("haiku", (0.80, 4.0, 0.08)),
)
# Claude Haiku 5.5 prompts over 100K tokens are billed at $0.50 / $2.50.
_HAIKU_55_LONG = (0.50, 2.50, 0.05)


def _usage_int(usage: dict[str, Any], key: str) -> int:
    val = usage.get(key)
    return max(0, int(val)) if isinstance(val, (int, float)) else 0


def estimate_cost_usd(model: str | None, usage: dict[str, Any]) -> float:
    """API-list-price estimate for one response (0.0 for unknown/synthetic models)."""
    low = (model or "").lower()
    prices = next((p for key, p in _MODEL_PRICES if key in low), None)
    if prices is None:
        return 0.0
    inp = _usage_int(usage, "input_tokens")
    out = _usage_int(usage, "output_tokens")
    read = _usage_int(usage, "cache_read_input_tokens")
    write = _usage_int(usage, "cache_creation_input_tokens")
    split = usage.get("cache_creation")
    w5 = w1h = 0
    if isinstance(split, dict):
        w5 = _usage_int(split, "ephemeral_5m_input_tokens")
        w1h = _usage_int(split, "ephemeral_1h_input_tokens")
    if w5 + w1h == 0:
        w5 = write
    if "haiku-5-5" in low and inp + read + w5 + w1h > 100_000:
        prices = _HAIKU_55_LONG
    p_in, p_out, p_read = prices
    total = inp * p_in + out * p_out + read * p_read + w5 * p_in * 1.25 + w1h * p_in * 2.0
    return total / 1_000_000


def _extract_tokens_and_cost(record: dict[str, Any]) -> tuple[int, float]:
    msg = record.get("message")
    usage = record.get("usage")
    if not isinstance(usage, dict):
        usage = msg.get("usage") if isinstance(msg, dict) else None
    if not isinstance(usage, dict):
        return 0, 0.0

    tokens = 0
    for key in (
        "input_tokens",
        "output_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
    ):
        val = usage.get(key)
        if isinstance(val, (int, float)):
            tokens += int(val)

    raw_cost = record.get("costUSD")
    if isinstance(raw_cost, (int, float)):
        cost = float(raw_cost)
    else:
        # Current Claude Code transcripts carry no costUSD: estimate from list prices.
        model = msg.get("model") if isinstance(msg, dict) else None
        cost = estimate_cost_usd(model if isinstance(model, str) else None, usage)
    return tokens, cost


def _parse_jsonl_file_daily(path: Path) -> dict[str, tuple[int, float]]:
    daily: dict[str, tuple[int, float]] = {}
    seen: set[tuple[str, str]] = set()
    try:
        with path.open("r", encoding="utf-8", errors="ignore") as handle:
            for line in handle:
                if '"usage"' not in line:
                    continue
                try:
                    rec = json.loads(line)
                except Exception:
                    continue
                if not isinstance(rec, dict):
                    continue
                # Claude Code writes one line per content block, each repeating the
                # message usage: count every (message id, request id) once.
                msg = rec.get("message")
                msg_id = msg.get("id") if isinstance(msg, dict) else None
                if isinstance(msg_id, str) and msg_id:
                    req = rec.get("requestId")
                    key = (msg_id, req if isinstance(req, str) else "")
                    if key in seen:
                        continue
                    seen.add(key)
                tokens, cost = _extract_tokens_and_cost(rec)
                if tokens <= 0 and cost <= 0.0:
                    continue
                # Bucket by UTC hour, so day boundaries can follow the local zone.
                ts = rec.get("timestamp")
                if isinstance(ts, str) and len(ts) >= 13:
                    bucket = ts[:13]
                elif isinstance(ts, str) and len(ts) >= 10:
                    bucket = ts[:10]
                else:
                    bucket = "unknown"
                prev_tok, prev_cost = daily.get(bucket, (0, 0.0))
                daily[bucket] = (prev_tok + tokens, prev_cost + cost)
    except Exception:
        return {}
    return daily


RECENT_BUCKETS = 12
RECENT_BUCKET_SEC = 300


class _RecentFileState:
    """Incremental read state of one transcript (transcripts are append-only)."""

    __slots__ = ("events", "offset", "seen")

    def __init__(self) -> None:
        self.offset = 0
        self.seen: set[tuple[str, str]] = set()
        # Deduplicated in-window usage events: (epoch seconds, tokens, cost).
        self.events: list[tuple[float, int, float]] = []


_RECENT_FILE_CACHE: dict[str, _RecentFileState] = {}


def _parse_record_ts(ts: Any) -> float | None:
    if not isinstance(ts, str):
        return None
    try:
        parsed = datetime.fromisoformat(ts.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=UTC)
    return parsed.timestamp()


def _recent_event(line: bytes, seen: set[tuple[str, str]]) -> tuple[float, int, float] | None:
    if b'"usage"' not in line:
        return None
    try:
        rec = json.loads(line.decode("utf-8", errors="ignore"))
    except ValueError:
        return None
    if not isinstance(rec, dict):
        return None
    msg = rec.get("message")
    msg_id = msg.get("id") if isinstance(msg, dict) else None
    if isinstance(msg_id, str) and msg_id:
        req = rec.get("requestId")
        key = (msg_id, req if isinstance(req, str) else "")
        if key in seen:
            return None
        seen.add(key)
    ts = _parse_record_ts(rec.get("timestamp"))
    if ts is None:
        return None
    tokens, cost = _extract_tokens_and_cost(rec)
    if tokens > 0 or cost > 0.0:
        return (ts, tokens, cost)
    return None


def _read_appended_events(path: Path, state: _RecentFileState) -> None:
    """Parse only the bytes appended since the last read. A trailing line without a
    newline is consumed only if it is complete JSON (otherwise it is re-read later)."""
    try:
        with path.open("rb") as handle:
            handle.seek(state.offset)
            chunk = handle.read()
    except OSError:
        return
    end = chunk.rfind(b"\n") + 1
    lines = chunk[:end].split(b"\n")
    tail = chunk[end:]
    if tail.strip():
        try:
            json.loads(tail.decode("utf-8", errors="ignore"))
        except ValueError:
            tail = b""
        else:
            lines.append(tail)
            end = len(chunk)
    state.offset += end
    for line in lines:
        event = _recent_event(line, state.seen)
        if event is not None:
            state.events.append(event)


def inspect_claude_recent_activity(
    claude_dir: Path | None = None, *, now: datetime
) -> dict[str, Any]:
    """Tokens per 5-minute bucket over the last hour (oldest first) and its USD cost."""
    projects_dir = (claude_dir or (Path.home() / ".claude")) / "projects"
    if not projects_dir.is_dir():
        return {}
    now_ts = now.timestamp()
    window = RECENT_BUCKETS * RECENT_BUCKET_SEC
    buckets = [0] * RECENT_BUCKETS
    cost = 0.0
    visited: set[str] = set()
    try:
        for jsonl in projects_dir.rglob("*.jsonl"):
            try:
                st = jsonl.stat()
            except OSError:
                continue
            if st.st_mtime < now_ts - window:
                continue
            key = str(jsonl)
            visited.add(key)
            state = _RECENT_FILE_CACHE.get(key)
            if state is None or st.st_size < state.offset:  # new or truncated
                state = _RECENT_FILE_CACHE[key] = _RecentFileState()
            if st.st_size > state.offset:
                _read_appended_events(jsonl, state)
            # Events only age: once out of the window they never come back.
            state.events = [e for e in state.events if now_ts - e[0] < window]
            for ts, tokens, ev_cost in state.events:
                age = now_ts - ts
                if age < 0:
                    continue
                buckets[RECENT_BUCKETS - 1 - int(age // RECENT_BUCKET_SEC)] += tokens
                cost += ev_cost
    except OSError:
        pass
    for key in [k for k in _RECENT_FILE_CACHE if k not in visited]:
        del _RECENT_FILE_CACHE[key]
    return {"activity_buckets": buckets, "cost_last_hour_usd": round(cost, 2)}


def local_utc_offset() -> timedelta:
    """The machine's current UTC offset."""
    return datetime.now().astimezone().utcoffset() or timedelta(0)


def _bucket_local_day(bucket: str, offset: timedelta) -> str | None:
    """Local YYYY-MM-DD of a UTC "YYYY-MM-DDTHH" / "YYYY-MM-DD" bucket."""
    try:
        if len(bucket) == 13:
            start = datetime.strptime(bucket, "%Y-%m-%dT%H")
        elif len(bucket) == 10:
            start = datetime.strptime(bucket, "%Y-%m-%d")
        else:
            return None
    except ValueError:
        return None
    return (start + offset).strftime("%Y-%m-%d")


def inspect_claude_jsonl_usage(
    claude_dir: Path | None = None,
    *,
    now: datetime | None = None,
    ttl_sec: float = 60.0,
    utc_offset: timedelta | None = None,
) -> dict[str, int | float]:
    """Aggregate today/month Claude Code token and cost totals from JSONL logs.

    Days and months follow the local zone (`utc_offset`, default: this machine's).
    """
    root = claude_dir or (Path.home() / ".claude")
    projects_dir = root / "projects"
    if not projects_dir.is_dir():
        return {}

    offset = local_utc_offset() if utc_offset is None else utc_offset
    ref_utc = now or datetime.now(UTC)
    ref = ref_utc.astimezone(UTC).replace(tzinfo=None) + offset
    today_prefix = ref.strftime("%Y-%m-%d")
    month_prefix = ref.strftime("%Y-%m")
    cache_key = f"{projects_dir}|{today_prefix}|{offset.total_seconds()}"

    mono_now = time.monotonic()
    cached = _JSONL_SUMMARY_CACHE.get(cache_key)
    if cached is not None and (mono_now - cached[0]) < ttl_sec:
        return cached[1]

    local_month_start = ref.replace(day=1, hour=0, minute=0, second=0, microsecond=0)
    month_start_ts = (local_month_start - offset).replace(tzinfo=UTC).timestamp()
    tokens_today = 0
    tokens_month = 0
    cost_today = 0.0
    cost_month = 0.0

    try:
        for jsonl in projects_dir.rglob("*.jsonl"):
            try:
                st = jsonl.stat()
            except OSError:
                continue
            if st.st_mtime < month_start_ts:
                continue

            fkey = str(jsonl)
            fcached = _JSONL_FILE_CACHE.get(fkey)
            if fcached is not None and fcached[0] == st.st_mtime_ns and fcached[1] == st.st_size:
                daily = fcached[2]
            else:
                daily = _parse_jsonl_file_daily(jsonl)
                _JSONL_FILE_CACHE[fkey] = (st.st_mtime_ns, st.st_size, daily)

            for bucket, (tok, cost) in daily.items():
                day_key = _bucket_local_day(bucket, offset)
                if day_key is None:
                    continue
                if day_key == today_prefix:
                    tokens_today += tok
                    cost_today += cost
                if day_key.startswith(month_prefix):
                    tokens_month += tok
                    cost_month += cost
    except Exception:
        pass

    summary: dict[str, int | float] = {
        "tokens_today": tokens_today,
        "tokens_month": tokens_month,
        "cost_today_usd": round(cost_today, 2),
        "cost_month_usd": round(cost_month, 2),
    }
    _JSONL_SUMMARY_CACHE[cache_key] = (mono_now, summary)
    return summary


def _fit_context_window(limit: int, used_tokens: int) -> int:
    """Grow an inferred window to 1M when usage already exceeds it (only possible there)."""
    return 1_000_000 if used_tokens > limit else limit


def _infer_ag_context_limit(model_name: str | None) -> int:
    """Infer context window limit (in tokens) from an AGY model identifier/label."""
    low = (model_name or "").lower()
    if any(k in low for k in ("claude", "opus", "sonnet", "haiku")):
        return 200_000
    if any(k in low for k in ("gpt", "o1", "o3")):
        return 128_000
    return 1_000_000


def _humanize_ag_model(model_slug: str | None) -> str | None:
    """Convert AGY transcript model slug like 'gemini-4-neon-high' to display label."""
    if not isinstance(model_slug, str) or not model_slug.strip():
        return None
    raw = model_slug.strip()
    if " " in raw:
        return raw
    parts = [p for p in raw.split("-") if p]
    if not parts:
        return raw
    tier: str | None = None
    if len(parts) > 1 and parts[-1].lower() in {"low", "medium", "high", "xhigh"}:
        t = parts.pop().lower()
        tier = "XHigh" if t == "xhigh" else t.capitalize()
    words: list[str] = []
    for part in parts:
        low = part.lower()
        if low in {"gpt", "oss"}:
            words.append(part.upper())
        elif any(ch.isdigit() for ch in part):
            words.append(part)
        else:
            words.append(part.capitalize())
    label = " ".join(words)
    return f"{label} ({tier})" if tier else label


def _parse_ag_transcript_file(path: Path) -> dict[str, Any]:
    """Parse PLANNER_RESPONSE token usage from one Antigravity transcript.jsonl."""
    session_tokens = 0
    last_ctx_tokens = 0
    last_model: str | None = None
    daily: dict[str, int] = {}

    try:
        with path.open("r", encoding="utf-8", errors="ignore") as handle:
            for line in handle:
                if '"PLANNER_RESPONSE"' not in line:
                    continue
                try:
                    rec = json.loads(line)
                except Exception:
                    continue
                if not isinstance(rec, dict) or rec.get("type") != "PLANNER_RESPONSE":
                    continue
                in_tok = rec.get("input_tokens")
                cache_tok = rec.get("cache_read_tokens")
                out_tok = rec.get("output_tokens")
                if in_tok is None and cache_tok is None and out_tok is None:
                    continue
                in_i = int(in_tok or 0)
                cache_i = int(cache_tok or 0)
                out_i = int(out_tok or 0)
                turn_total = in_i + cache_i + out_i
                session_tokens += turn_total
                last_ctx_tokens = in_i + cache_i
                model_val = rec.get("model")
                if isinstance(model_val, str) and model_val.strip():
                    last_model = model_val.strip()
                ts = rec.get("created_at")
                day_key = str(ts)[:10] if isinstance(ts, str) and len(ts) >= 10 else "unknown"
                daily[day_key] = daily.get(day_key, 0) + turn_total
    except Exception:
        return {}

    return {
        "session_tokens": session_tokens,
        "last_ctx_tokens": last_ctx_tokens,
        "last_model": last_model,
        "daily": daily,
    }


def _read_ag_transcript_cached(path: Path) -> dict[str, Any]:
    try:
        st = path.stat()
    except OSError:
        return {}
    fkey = str(path)
    cached = _AG_TRANSCRIPT_FILE_CACHE.get(fkey)
    if cached is not None and cached[0] == st.st_mtime_ns and cached[1] == st.st_size:
        return cached[2]
    parsed = _parse_ag_transcript_file(path)
    _AG_TRANSCRIPT_FILE_CACHE[fkey] = (st.st_mtime_ns, st.st_size, parsed)
    return parsed


def inspect_antigravity_transcript_usage(
    home: Path | None = None,
    active_transcript: Path | None = None,
    *,
    now: datetime | None = None,
    ttl_sec: float = 15.0,
) -> dict[str, Any]:
    """Read live context % and session/today/month tokens from AGY transcript.jsonl."""
    base = home or Path.home()
    brain_dir = base / ".gemini" / "antigravity-cli" / "brain"

    transcript_files: list[tuple[float, Path]] = []
    if brain_dir.is_dir():
        try:
            for conv_dir in brain_dir.iterdir():
                if not conv_dir.is_dir():
                    continue
                candidate = conv_dir / ".system_generated" / "logs" / "transcript.jsonl"
                try:
                    st = candidate.stat()
                except OSError:
                    continue
                transcript_files.append((st.st_mtime, candidate))
        except OSError:
            transcript_files = []

    chosen_active: Path | None = None
    try:
        if active_transcript is not None and active_transcript.is_file():
            chosen_active = active_transcript
    except OSError:
        chosen_active = None

    if chosen_active is None and transcript_files:
        transcript_files.sort(key=lambda item: item[0], reverse=True)
        chosen_active = transcript_files[0][1]

    result: dict[str, Any] = {}
    if chosen_active is not None:
        active_data = _read_ag_transcript_cached(chosen_active)
        if active_data:
            session_tok = int(active_data.get("session_tokens") or 0)
            ctx_tok = int(active_data.get("last_ctx_tokens") or 0)
            model_slug = active_data.get("last_model")
            human_model = _humanize_ag_model(model_slug)
            if session_tok > 0:
                result["tokens_session"] = session_tok
            if ctx_tok > 0:
                ctx_limit = _fit_context_window(_infer_ag_context_limit(model_slug), ctx_tok)
                result["context_used_percent"] = round(
                    min(100.0, (ctx_tok / float(ctx_limit)) * 100.0), 2
                )
                limit_txt = format_compact_tokens(ctx_limit).replace(".0", "")
                result["context_tokens_text"] = f"{format_compact_tokens(ctx_tok)}/{limit_txt}"
            if human_model:
                result["active_model"] = human_model

    if transcript_files:
        ref = now or datetime.now(UTC)
        today_prefix = ref.strftime("%Y-%m-%d")
        month_prefix = ref.strftime("%Y-%m")
        cache_key = f"{brain_dir}|{today_prefix}"
        mono_now = time.monotonic()
        cached_sum = _AG_SUMMARY_CACHE.get(cache_key)
        if cached_sum is not None and (mono_now - cached_sum[0]) < ttl_sec:
            result.update(cached_sum[1])
        else:
            month_start_ts = ref.replace(
                day=1, hour=0, minute=0, second=0, microsecond=0
            ).timestamp()
            tokens_today = 0
            tokens_month = 0
            for mtime, path in transcript_files:
                if mtime < month_start_ts:
                    continue
                parsed = _read_ag_transcript_cached(path)
                daily = parsed.get("daily") or {}
                for day_key, tok in daily.items():
                    if day_key == today_prefix:
                        tokens_today += int(tok)
                    if str(day_key).startswith(month_prefix):
                        tokens_month += int(tok)
            summary = {
                "tokens_today": tokens_today,
                "tokens_month": tokens_month,
            }
            _AG_SUMMARY_CACHE[cache_key] = (mono_now, summary)
            result.update(summary)

    return result


def _humanize_model_slug(model_slug: str | None) -> str | None:
    """Turn slug like 'claude-opus-5-5' or 'claude-sonnet-4-20250514' into a display name."""
    if not isinstance(model_slug, str) or not model_slug.strip():
        return None
    raw = model_slug.strip()
    if " " in raw:
        return raw
    tokens = [t for t in raw.split("-") if t and not (len(t) == 8 and t.isdigit())]
    if not tokens:
        return raw
    out: list[str] = []
    i = 0
    while i < len(tokens):
        tok = tokens[i]
        if tok.isdigit() and i + 1 < len(tokens) and tokens[i + 1].isdigit():
            out.append(f"{tok}.{tokens[i + 1]}")
            i += 2
            continue
        out.append(tok.upper() if tok.lower() in {"gpt", "oss"} else tok.capitalize())
        i += 1
    return " ".join(out)


# Per transcript: (bytes already scanned, largest context any assistant turn reported,
# session cost so far, (message id, request id) pairs already counted).
_SESSION_PEAK_CACHE: dict[str, tuple[int, int, float, set[tuple[str, str]]]] = {}


def _session_totals(path: Path, size: int) -> tuple[int, float]:
    """Largest context (input + cache tokens) and estimated USD cost of a session.

    Scans only the bytes appended since the previous call (complete lines), so a long
    session is read once.
    """
    key = str(path)
    offset, peak, cost, seen = _SESSION_PEAK_CACHE.get(key, (0, 0, 0.0, set()))
    if size < offset:
        offset, peak, cost, seen = 0, 0, 0.0, set()
    if size > offset:
        try:
            with path.open("rb") as handle:
                handle.seek(offset)
                buf = handle.read(size - offset)
        except OSError:
            buf = b""
        end = buf.rfind(b"\n") + 1
        for raw in buf[:end].decode("utf-8", errors="ignore").splitlines():
            if '"usage"' not in raw:
                continue
            try:
                rec = json.loads(raw)
            except ValueError:
                continue
            if not isinstance(rec, dict):
                continue
            msg = rec.get("message")
            msg_id = msg.get("id") if isinstance(msg, dict) else None
            if isinstance(msg_id, str) and msg_id:
                req = rec.get("requestId")
                ids = (msg_id, req if isinstance(req, str) else "")
                if ids in seen:
                    continue
                seen.add(ids)
            cost += _extract_tokens_and_cost(rec)[1]
            usage = msg.get("usage") if isinstance(msg, dict) else None
            if isinstance(usage, dict):
                total = 0
                for k in ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"):
                    try:
                        total += max(0, int(usage.get(k) or 0))
                    except (TypeError, ValueError):
                        pass
                peak = max(peak, total)
        offset += end
    _SESSION_PEAK_CACHE[key] = (offset, peak, cost, seen)
    return peak, cost


def inspect_claude_latest_session(
    claude_dir: Path | None = None,
    *,
    ttl_sec: float = 10.0,
) -> dict[str, Any]:
    """Tail-scan latest Claude Code JSONL for passive model, cwd, branch, and context %."""
    root = claude_dir or (Path.home() / ".claude")
    projects_dir = root / "projects"
    try:
        if not projects_dir.is_dir():
            return {}
        latest_path: Path | None = None
        latest_st: Any = None
        for jsonl in projects_dir.rglob("*.jsonl"):
            try:
                st = jsonl.stat()
            except OSError:
                continue
            if latest_st is None or st.st_mtime > latest_st.st_mtime:
                latest_path = jsonl
                latest_st = st
    except OSError:
        return {}

    if latest_path is None or latest_st is None:
        return {}

    cache_key = str(latest_path)
    mono_now = time.monotonic()
    cached = _CLAUDE_LATEST_CACHE.get(cache_key)
    if (
        cached is not None
        and cached[1] == latest_st.st_mtime_ns
        and cached[2] == latest_st.st_size
        and (mono_now - cached[0]) < ttl_sec
    ):
        return cached[3]

    info: dict[str, Any] = {}
    try:
        offset = max(0, int(latest_st.st_size) - 65536)
        with latest_path.open("rb") as handle:
            if offset > 0:
                handle.seek(offset)
            chunk = handle.read().decode("utf-8", errors="ignore")
        lines = chunk.splitlines()
        if offset > 0 and lines:
            lines = lines[1:]

        session_peak, session_cost = _session_totals(latest_path, int(latest_st.st_size))
        for raw_line in reversed(lines):
            if not raw_line.strip().startswith("{"):
                continue
            try:
                rec = json.loads(raw_line)
            except Exception:
                continue
            if not isinstance(rec, dict):
                continue

            if "cwd" not in info and isinstance(rec.get("cwd"), str) and rec["cwd"].strip():
                info["cwd"] = rec["cwd"].strip()
            if (
                "git_branch" not in info
                and isinstance(rec.get("gitBranch"), str)
                and rec["gitBranch"].strip()
            ):
                info["git_branch"] = rec["gitBranch"].strip()
            if (
                "cli_version" not in info
                and isinstance(rec.get("version"), str)
                and rec["version"].strip()
            ):
                info["cli_version"] = rec["version"].strip()

            msg = rec.get("message")
            if isinstance(msg, dict):
                if "active_model" not in info and isinstance(msg.get("model"), str):
                    human = _humanize_model_slug(msg["model"])
                    if human:
                        info["active_model"] = human
                usage = msg.get("usage")
                if "context_used_percent" not in info and isinstance(usage, dict):
                    in_tok = int(usage.get("input_tokens") or 0)
                    cc_tok = int(usage.get("cache_creation_input_tokens") or 0)
                    cr_tok = int(usage.get("cache_read_input_tokens") or 0)
                    out_tok = int(usage.get("output_tokens") or 0)
                    ctx_tok = in_tok + cc_tok + cr_tok
                    if ctx_tok > 0:
                        raw_m = str(msg.get("model") or info.get("active_model") or "").lower()
                        # A session that ever went past 200K has a 1M window, even after
                        # /compact brought usage back down.
                        win = _fit_context_window(
                            1_000_000 if "1m" in raw_m else 200_000,
                            max(ctx_tok, session_peak),
                        )
                        info["context_used_percent"] = round(
                            min(100.0, (ctx_tok / float(win)) * 100.0), 2
                        )
                        win_txt = format_compact_tokens(win).replace(".0", "")
                        info["context_tokens_text"] = f"{format_compact_tokens(ctx_tok)}/{win_txt}"
                        info["tokens_session"] = ctx_tok + out_tok

            if "cwd" in info and "active_model" in info and "context_used_percent" in info:
                break
        if session_cost > 0:
            info["cost_session_usd"] = round(session_cost, 2)
    except OSError:
        return {}

    _CLAUDE_LATEST_CACHE[cache_key] = (mono_now, latest_st.st_mtime_ns, latest_st.st_size, info)
    return info


def inspect_antigravity_last_cwd(
    home: Path | None = None,
    *,
    ttl_sec: float = 15.0,
) -> Path | None:
    """Safely check the last line of AGY history.jsonl for a workspace directory."""
    hist = (home or Path.home()) / ".gemini" / "antigravity-cli" / "history.jsonl"
    cache_key = str(hist)
    mono_now = time.monotonic()
    cached = _AG_CWD_CACHE.get(cache_key)
    if cached is not None and (mono_now - cached[0]) < ttl_sec:
        return cached[1]

    found: Path | None = None
    try:
        if hist.is_file():
            size = hist.stat().st_size
            with hist.open("rb") as handle:
                if size > 8192:
                    handle.seek(size - 8192)
                tail = handle.read().decode("utf-8", errors="ignore").splitlines()
            for raw_line in reversed(tail):
                if not raw_line.strip().startswith("{"):
                    continue
                try:
                    rec = json.loads(raw_line)
                except Exception:
                    continue
                if not isinstance(rec, dict):
                    continue
                for key in ("cwd", "workspace", "workspacePath", "projectPath", "rootDirectory"):
                    val = rec.get(key)
                    if isinstance(val, str) and val.strip():
                        cand = Path(val.strip())
                        try:
                            if cand.is_dir():
                                found = cand
                                break
                        except OSError:
                            continue
                if found is not None:
                    break
    except OSError:
        found = None

    _AG_CWD_CACHE[cache_key] = (mono_now, found)
    return found


def detect_cli_version(binary: str) -> str | None:
    """Return cached CLI version string (e.g. '2.1.76') or None if unavailable."""
    if binary in _VERSION_CACHE:
        return _VERSION_CACHE[binary]
    version: str | None = None
    try:
        proc = subprocess.run(
            [binary, "--version"],
            capture_output=True,
            text=True,
            timeout=0.8,
            check=False,
        )
        if proc.returncode == 0:
            m = re.search(r"(\d+\.\d+\.\d+[^\s]*)", proc.stdout or proc.stderr)
            if m:
                version = m.group(1)
    except Exception:
        version = None
    _VERSION_CACHE[binary] = version
    return version
