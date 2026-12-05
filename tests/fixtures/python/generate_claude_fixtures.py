"""Build fake ~/.claude homes and record what the Python ClaudeCodeCollector returns.

Run from the repo root:  uv run python tests/fixtures/python/generate_claude_fixtures.py

Writes tests/fixtures/python/claude/{home_full,home_stats}/... plus mtimes.json (file
modification times the Rust test re-applies, since git does not keep them) and
cases.json (inputs and expected ToolStatus for each step). tests/claude_collector.rs
replays the same steps against the Rust collector.
"""

from __future__ import annotations

import json
import os
import shutil
from datetime import UTC, datetime, timedelta
from pathlib import Path

import httpx

import statusbar.collectors.claude_code as cc
from statusbar.models import ToolStatus

ROOT = Path(__file__).resolve().parent / "claude"
NOW = datetime(2026, 11, 30, 15, 7, 42, tzinfo=UTC)
# Fixed local zone (UTC-3) so day/month boundaries do not depend on the machine.
UTC_OFFSET = timedelta(hours=-3)
TOKEN = "fixture-token"


def _write(rel: str, content: object) -> None:
    path = ROOT / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    text = content if isinstance(content, str) else json.dumps(content, indent=2)
    path.write_text(text, encoding="utf-8", newline="\n")


def _jsonl(rel: str, records: list[object]) -> None:
    lines = [r if isinstance(r, str) else json.dumps(r) for r in records]
    _write(rel, "\n".join(lines) + "\n")


def build_homes() -> dict[str, float]:
    shutil.rmtree(ROOT, ignore_errors=True)
    full = "home_full"
    _write(
        f"{full}/.claude/settings.json",
        {
            "enabledPlugins": {"a@m": True, "b@m": False, "c@m": "yes", "d@m": 0},
            "hooks": {
                "PreToolUse": [{"hooks": [{"type": "command"}, {"type": "command"}]}, {"x": 1}],
                "Stop": [{"hooks": [{"type": "command"}]}],
            },
            "mcpServers": {"one": {}},
        },
    )
    _write(f"{full}/.claude.json", {"mcpServers": {"two": {}, "three": {}}})
    for rel in (
        ".claude/plugins/p1/plugin.json",
        ".claude/plugins/.hidden",
        ".claude/skills/s1/SKILL.md",
        ".claude/skills/s2/SKILL.md",
        ".claude/agents/reviewer.md",
        ".agents/skills/k1/SKILL.md",
    ):
        _write(f"{full}/{rel}", "x\n")
    _write(f"{full}/.claude/.credentials.json", {"claudeAiOauth": {"accessToken": f" {TOKEN} "}})

    usage = {"input_tokens": 1000, "output_tokens": 300}
    _jsonl(
        f"{full}/.claude/projects/old/session0.jsonl",
        [{"timestamp": "2026-10-30T10:00:00Z", "usage": usage, "costUSD": 9.0}],
    )
    _jsonl(
        f"{full}/.claude/projects/proj-a/session1.jsonl",
        [
            {"timestamp": "2026-11-10T09:00:00Z", "message": {"usage": usage}, "costUSD": 0.5},
            {"timestamp": "2026-11-30T08:00:00Z", "usage": {"input_tokens": 10.7}, "costUSD": 1},
            {"timestamp": "2026-11", "usage": usage},
            '{"usage": broken json',
            {"timestamp": "2026-11-30T09:00:00Z", "usage": {}, "costUSD": 0},
        ],
    )
    _jsonl(
        f"{full}/.claude/projects/proj-b/session2.jsonl",
        [
            {"type": "user", "cwd": "C:/work/demo-project", "gitBranch": "feature/x"},
            # Last-hour activity (NOW = 15:07:42Z): 14:30 -> bucket 4, 15:00 twice with the
            # same ids -> counted once in bucket 10, 14:00 is outside the window.
            *[
                {
                    "timestamp": ts,
                    "requestId": "req_recent",
                    "message": {
                        "id": mid,
                        "model": "claude-sonnet-5-5",
                        "usage": {"input_tokens": 4000, "output_tokens": 600},
                    },
                }
                for ts, mid in (
                    ("2026-11-30T14:00:00Z", "msg_r0"),
                    ("2026-11-30T14:30:00Z", "msg_r1"),
                    ("2026-11-30T15:00:00Z", "msg_r2"),
                    ("2026-11-30T15:00:00Z", "msg_r2"),
                )
            ],
            {
                "timestamp": "2026-11-30T14:00:00Z",
                "cwd": "C:/work/demo-project",
                "gitBranch": "feature/x",
                "version": "2.1.80",
                "costUSD": 0.25,
                "message": {
                    "model": "claude-sonnet-4-5-20250929",
                    "usage": {
                        "input_tokens": 1000,
                        "cache_creation_input_tokens": 2000,
                        "cache_read_input_tokens": 50000,
                        "output_tokens": 300,
                    },
                },
            },
        ],
    )

    # No costUSD (current Claude Code): cost is estimated from list prices, and the
    # per-content-block duplicates of one message are counted once.
    opus_msg = {
        "id": "msg_1",
        "model": "claude-opus-5-5",
        "usage": {
            "input_tokens": 1200,
            "cache_creation_input_tokens": 30000,
            "cache_read_input_tokens": 400000,
            "output_tokens": 2500,
            "cache_creation": {
                "ephemeral_5m_input_tokens": 10000,
                "ephemeral_1h_input_tokens": 20000,
            },
        },
    }
    _jsonl(
        f"{full}/.claude/projects/proj-c/session3.jsonl",
        [
            {"timestamp": "2026-11-30T10:00:00Z", "requestId": "req_1", "message": opus_msg},
            {"timestamp": "2026-11-30T10:00:01Z", "requestId": "req_1", "message": opus_msg},
            {
                "timestamp": "2026-11-30T10:05:00Z",
                "requestId": "req_2",
                "message": {
                    "id": "msg_2",
                    "model": "claude-haiku-5-5",
                    "usage": {"input_tokens": 150000, "output_tokens": 800},
                },
            },
            {
                "timestamp": "2026-11-30T10:06:00Z",
                "message": {
                    "id": "msg_3",
                    "model": "<synthetic>",
                    "usage": {"input_tokens": 5, "output_tokens": 5},
                },
            },
            {
                "timestamp": "2026-11-12T10:00:00Z",
                "message": {
                    "model": "claude-sonnet-5-5",
                    "usage": {"input_tokens": 2000, "cache_creation_input_tokens": 4000},
                },
            },
            # UTC-3 day boundaries: 02:00Z is the previous local day, 01:00Z on the 1st
            # is still last month, and a bare date counts from UTC midnight.
            {"timestamp": "2026-11-30T02:00:00Z", "usage": {"input_tokens": 7}, "costUSD": 0.07},
            {"timestamp": "2026-11-01T01:00:00Z", "usage": {"input_tokens": 9}, "costUSD": 0.09},
            {"timestamp": "2026-11-30", "usage": {"input_tokens": 11}, "costUSD": 0.11},
        ],
    )

    stats = "home_stats"
    _write(f"{stats}/.claude/settings.json", {})
    _write(f"{stats}/.claude/stats-cache.json", {"totalMessages": 1234})
    _write(f"{stats}/.claude/.credentials.json", {"claudeAiOauth": {"accessToken": TOKEN}})

    mtimes = {
        f"{full}/.claude/projects/old/session0.jsonl": datetime(2026, 10, 30, tzinfo=UTC),
        f"{full}/.claude/projects/proj-a/session1.jsonl": datetime(2026, 11, 10, tzinfo=UTC),
        f"{full}/.claude/projects/proj-c/session3.jsonl": datetime(2026, 11, 30, 10, tzinfo=UTC),
        f"{full}/.claude/projects/proj-b/session2.jsonl": NOW - timedelta(hours=1),
    }
    out = {}
    for rel, dt in mtimes.items():
        ts = dt.timestamp()
        os.utime(ROOT / rel, (ts, ts))
        out[rel] = ts
    return out


STATUSLINE = {
    "version": "2.1.81",
    "model": {"display_name": "Opus 4.6 (1M context) extra long model label"},
    "workspace": {"current_dir": "D:/repos/statusline-app"},
    "cost": {"total_cost_usd": 1.4567},
    "context_window": {
        "used_percentage": 38.4,
        "total_input_tokens": 70000,
        "total_output_tokens": 6400,
        "context_window_size": 200000,
    },
    "rate_limits": {
        "five_hour": {"used_percentage": 44.25, "resets_at": 1764523800},
        "seven_day": {"used_percentage": 19, "resets_at": "2026-12-04T06:00:00+00:00"},
    },
}

OAUTH_OK = {
    "five_hour": {"utilization": 37.456, "resets_at": "2026-11-30T18:00:00Z"},
    "seven_day": {"utilization": None, "used_percentage": "12", "resets_at": 1765000000},
}

# Each scenario: (home, oauth responses in call order, steps).
# A step is ["poll", seconds_after_NOW] or ["ingest", seconds_after_NOW, payload]
# or ["restore", <name of an earlier recorded step>].
SCENARIOS = {
    "full_session": (
        "home_full",
        [[200, OAUTH_OK]],
        [
            ["poll", 0],
            ["ingest", 5, STATUSLINE],
            [
                "ingest",
                10,
                {
                    "event": "thinking_start",
                    "current_action": "  Running   tests\nnow with a very long action description",
                    "cwd": "D:/repos/other-app",
                },
            ],
            ["ingest", 12, {"event": "PreToolUse"}],
            ["ingest", 20, {"event": "stop"}],
            [
                "ingest",
                25,
                {
                    "primary_used_percent": 150,
                    "detail_text": "custom detail that is definitely longer than 32 chars",
                    "resets_at": "2026-12-01T00:00:00",
                },
            ],
            ["poll", 30],
            [
                "ingest",
                35,
                {
                    "event": "thinking_heartbeat",
                    "raw_statusline": {"context_window": {"used_percentage": 55.5}},
                },
            ],
        ],
    ),
    "context_only_statusline": (
        "home_full",
        [],
        [
            [
                "ingest",
                0,
                {
                    "cost": {"total_cost_usd": "0.5"},
                    "context_window": {"used_percentage": 12.6, "total_output_tokens": 5},
                },
            ],
        ],
    ),
    "restore_then_oauth_error": (
        "home_full",
        [[500, {"error": "boom"}]],
        [["restore", "full_session/5"], ["poll", 40]],
    ),
    "stats_rate_limited": (
        "home_stats",
        [[429, {}]],
        [["poll", 0], ["poll", 5]],
    ),
    "missing_claude_dir": ("home_missing", [], [["poll", 0]]),
}


def run_scenarios() -> dict[str, object]:
    cc.detect_cli_version = lambda _binary: None  # never run the real `claude` binary
    recorded: dict[str, dict] = {}
    out: dict[str, object] = {}
    for name, (home, responses, steps) in SCENARIOS.items():
        queue = list(responses)
        requests: list[dict[str, str]] = []

        def handler(request: httpx.Request, queue=queue, requests=requests) -> httpx.Response:
            requests.append(
                {
                    "authorization": request.headers.get("authorization", ""),
                    "user_agent": request.headers.get("user-agent", ""),
                    "beta": request.headers.get("anthropic-beta", ""),
                }
            )
            code, body = queue.pop(0)
            return httpx.Response(code, json=body)

        client = httpx.Client(transport=httpx.MockTransport(handler))
        collector = cc.ClaudeCodeCollector(
            claude_dir=ROOT / home / ".claude", http_client=client, utc_offset=UTC_OFFSET
        )
        results = []
        for i, step in enumerate(steps):
            if step[0] == "restore":
                collector.restore_cached_status(ToolStatus.model_validate(recorded[step[1]]))
                results.append(None)
                continue
            now = NOW + timedelta(seconds=step[1])
            cc.utc_now = lambda now=now: now
            st = collector.poll() if step[0] == "poll" else collector.ingest_event(step[2])
            dumped = st.model_dump(mode="json")
            recorded[f"{name}/{i}"] = dumped
            results.append(dumped)
        out[name] = {
            "home": home,
            "oauth_responses": responses,
            "steps": steps,
            "expected": results,
            "oauth_requests": requests,
        }
    return out


def main() -> None:
    mtimes = build_homes()
    _write("mtimes.json", mtimes)
    cases = run_scenarios()
    _write("cases.json", cases)
    print(f"wrote {len(cases)} scenarios to {ROOT}")


if __name__ == "__main__":
    main()
