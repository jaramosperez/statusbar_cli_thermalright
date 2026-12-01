"""Build a fake Antigravity home and record what the Python collector and parsers return.

Run from the repo root:  uv run python tests/fixtures/python/generate_antigravity_fixtures.py

Writes tests/fixtures/python/antigravity/ (home with .gemini config, transcripts and
history), mtimes.json and cases.json, replayed by tests/antigravity_collector.rs.
Payload strings containing "<ROOT>" are replaced with the fixture directory at runtime.
"""

from __future__ import annotations

import json
import os
import shutil
from datetime import UTC, datetime, timedelta
from pathlib import Path

import httpx

import statusbar.collectors.antigravity as ag
from statusbar.collectors import antigravity_quota as q
from statusbar.collectors import local_insights
from statusbar.models import ToolStatus

ROOT = Path(__file__).resolve().parent / "antigravity"
NOW = datetime(2026, 11, 30, 15, 7, 42, tzinfo=UTC)
BRAIN = "home/.gemini/antigravity-cli/brain"


def _write(rel: str, content: object) -> None:
    path = ROOT / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    text = content if isinstance(content, str) else json.dumps(content, indent=2)
    path.write_text(text, encoding="utf-8", newline="\n")


def _jsonl(rel: str, records: list[object]) -> None:
    lines = [r if isinstance(r, str) else json.dumps(r) for r in records]
    _write(rel, "\n".join(lines) + "\n")


def _planner(model: str | None, created: str | None, **tok: object) -> dict[str, object]:
    rec: dict[str, object] = {"type": "PLANNER_RESPONSE", **tok}
    if model is not None:
        rec["model"] = model
    if created is not None:
        rec["created_at"] = created
    return rec


def build() -> dict[str, float]:
    shutil.rmtree(ROOT, ignore_errors=True)
    for rel in (
        "home/.gemini/config/plugins/pl1/plugin.json",
        "home/.gemini/antigravity-cli/builtin/skills/b1/SKILL.md",
        "home/.gemini/antigravity-cli/builtin/skills/b2/SKILL.md",
        "home/.gemini/antigravity-cli/mcp/m1.json",
        "home/.agents/skills/k1/SKILL.md",
    ):
        _write(rel, "x\n")
    _write(
        "home/.gemini/config/hooks.json",
        {
            "pluginA": {"enabled": True, "PreToolUse": [{}, {}], "Stop": [{}]},
            "pluginB": {"enabled": False, "Stop": [{}]},
            "note": "ignored",
        },
    )
    _jsonl(
        "home/.gemini/antigravity-cli/history.jsonl",
        ["not json", {"cwd": "C:/nonexistent/agy-project"}],
    )
    _jsonl(
        f"{BRAIN}/conv-old/.system_generated/logs/transcript.jsonl",
        [_planner("gemini-2-pro", "2026-10-30T10:00:00Z", input_tokens=500, output_tokens=5)],
    )
    _jsonl(
        f"{BRAIN}/conv-a/.system_generated/logs/transcript.jsonl",
        [
            {"type": "USER_INPUT", "text": "hi"},
            _planner("claude-sonnet-4-5", "2026-11-20T10:00:00Z", input_tokens=1000),
            _planner(
                "claude-sonnet-4-5",
                "2026-11-30T09:00:00Z",
                input_tokens=30000,
                cache_read_tokens=10000,
                output_tokens=700,
            ),
        ],
    )
    _jsonl(
        f"{BRAIN}/conv-b/.system_generated/logs/transcript.jsonl",
        [
            _planner("gemini-3-pro-high", "2026-11-30T12:00:00Z", input_tokens=200000.9),
            _planner(None, "2026-11", input_tokens=7, output_tokens=3),
            _planner("  ", None, cache_read_tokens=50),
            '{"type": "PLANNER_RESPONSE", broken',
            _planner(
                "gemini-3-pro-high",
                "2026-11-30T14:00:00Z",
                input_tokens=120000,
                cache_read_tokens=30000,
                output_tokens=4000,
            ),
            {"type": "PLANNER_RESPONSE", "model": "ignored-no-tokens"},
        ],
    )
    mtimes = {
        f"{BRAIN}/conv-old/.system_generated/logs/transcript.jsonl": datetime(
            2026, 10, 30, tzinfo=UTC
        ),
        f"{BRAIN}/conv-a/.system_generated/logs/transcript.jsonl": datetime(
            2026, 11, 20, tzinfo=UTC
        ),
        f"{BRAIN}/conv-b/.system_generated/logs/transcript.jsonl": NOW - timedelta(hours=1),
    }
    out = {}
    for rel, dt in mtimes.items():
        os.utime(ROOT / rel, (dt.timestamp(), dt.timestamp()))
        out[rel] = dt.timestamp()
    return out


# --- RPC payloads -------------------------------------------------------------------------
def _cfg(label, model, rem=None, reset=None):
    cfg = {"label": label, "modelOrAlias": {"model": model}}
    if rem is not None or reset is not None:
        cfg["quotaInfo"] = {
            k: v for k, v in (("remainingFraction", rem), ("resetTime", reset)) if v is not None
        }
    return cfg


USER_A = {
    "userStatus": {
        "cascadeModelConfigData": {
            "clientModelConfigs": [
                _cfg("Gemini 3 Pro (High)", "MODEL_GEMINI_3_PRO", 1.0, "2026-11-30T20:00:00Z"),
                _cfg("Claude Sonnet 4.5", "MODEL_CLAUDE_45", 0.4, "2026-11-30T18:00:00Z"),
                "junk",
            ]
        },
        "planStatus": {
            "availablePromptCredits": 720,
            "planInfo": {"monthlyPromptCredits": 1000},
        },
    }
}
USER_B = {"userStatus": {"modelConfigs": [_cfg("", "gpt-oss-120b", 0.25)]}}
USER_C = {
    "userStatus": {
        "planStatus": {"availablePromptCredits": 1500, "planInfo": {"monthlyPromptCredits": 1000}}
    }
}
RUNNING = {
    "conversations": [
        {"state": {"runState": "RUN_STATE_IDLE"}},
        {"state": {"runState": "RUN_STATE_RUNNING"}},
    ]
}
IDLE = {"conversations": [{"state": {"runState": "RUN_STATE_IDLE"}}, "junk"]}

RPC_CASES = [
    [USER_A, None],
    [USER_A, "Gemini 3 Pro (High)"],
    [USER_A, "model_claude_45"],
    [USER_B, "anything"],
    [USER_B, None],
    [USER_C, None],
    [{}, None],
    [{"userStatus": {}, "modelConfigs": [_cfg("X", "y")]}, None],
    [{"modelConfigs": [_cfg(None, "MODEL_ORCHESTRATOR")]}, None],
    [
        {
            "userStatus": {
                "planStatus": {"availablePromptCredits": 0, "planInfo": {"monthlyPromptCredits": 0}}
            }
        },
        None,
    ],
]

QUOTA = {
    "gemini_5h": {"remaining_fraction": 0.7, "reset_in_seconds": 3600},
    "claude_5h": {"remaining_fraction": 0.2, "reset_time": "2026-11-30T19:00:00Z"},
    "weekly_all": {"remaining_fraction": 0.9, "reset_in_seconds": 400000},
    "gpt_window": {"remaining_fraction": 0.1, "reset_in_seconds": 90000.5},
    "credits": {"remaining_amount": 812.9},
    "old": {"remaining_fraction": 0.0, "disabled": True},
}
STATUSLINE_CASES = [
    [{"quota": QUOTA}, None],
    [{"quota": QUOTA}, "Gemini 3 Pro"],
    [{"quota": QUOTA}, "claude-opus"],
    [{"quota": {"a": {"remaining_fraction": 0.5}, "b": {"remaining_fraction": 0.5}}}, None],
    [{"quota": {"credit_pool": {"remaining_fraction": 0.25, "remaining_amount": 10}}}, None],
    [{"quota": {"only_disabled": {"disabled": True, "remaining_fraction": 0.3}}}, None],
    [{"quota": {"x": "not a dict"}}, None],
    [{"quota": {}}, None],
    [{"no_quota": 1}, None],
    [{"quota": {"gemini_hourly": {"reset_in_seconds": -5}}}, "gemini"],
]

STATUSLINE = {
    "version": "1.4.2",
    "model": {"display_name": "", "id": "gemini-3-flash-low"},
    "workspace": {"current_dir": "", "project_dir": "D:/repos/agy-app"},
    "transcript_path": "<ROOT>/" + BRAIN + "/conv-a/.system_generated/logs/transcript.jsonl",
    "cost": {"total_usd": "0.456"},
    "context_window": {
        "used_percentage": 33.3,
        "total_input_tokens": 90000,
        "total_output_tokens": 1234,
        "context_window_size": 1000000,
        "current_usage": {"input_tokens": 300000, "cache_read_input_tokens": 33000},
    },
    "quota": QUOTA,
}

# (home, discovery results in call order, RPC responses in call order, steps)
SCENARIOS = {
    "rpc_session": (
        [["127.0.0.1:52011", "csrf-1"], ["http://localhost:52012/", "csrf-2"]],
        [
            ["GetUserStatus", 200, USER_A],
            ["ListConversations", 200, RUNNING],
            ["GetUserStatus", 200, USER_A],
            ["ListConversations", 500, {}],
            ["GetUserStatus", 500, {}],
            ["GetUserStatus", 200, USER_B],
            ["ListConversations", 200, IDLE],
        ],
        [["poll", 0], ["poll", 5], ["poll", 10], ["poll", 15]],
    ),
    "statusline_flow": (
        [],
        [],
        [
            ["ingest", 0, STATUSLINE],
            ["ingest", 2, {"event": "THINKING_START", "current_action": "Planning   the\nchange"}],
            ["ingest", 4, {"event": "thinking_heartbeat", "current_action": "  "}],
            ["poll", 10],
            ["ingest", 20, {"event": "thinking_stop"}],
            ["poll", 400],
        ],
    ),
    "hook_handoff": (
        [],
        [["GetUserStatus", 200, USER_C], ["ListConversations", 200, IDLE]],
        [
            [
                "ingest",
                0,
                {
                    "ls_address": "localhost:52013",
                    "csrf_token": " csrf-3 ",
                    "active_model": "gpt-oss-120b-medium",
                },
            ],
            ["ingest", 1, {"ls_address": "http://evil.com:80", "csrf_token": "stolen"}],
            ["poll", 2],
        ],
    ),
    "cold_no_ls": ([], [], [["poll", 0]]),
    "restore_then_rpc": (
        [["127.0.0.1:52014", "csrf-4"]],
        [["GetUserStatus", 200, USER_A], ["ListConversations", 200, IDLE]],
        [["restore", "statusline_flow/1"], ["poll", 30]],
    ),
}


def _sub_root(obj):
    if isinstance(obj, str):
        return obj.replace("<ROOT>", str(ROOT).replace("\\", "/"))
    if isinstance(obj, dict):
        return {k: _sub_root(v) for k, v in obj.items()}
    if isinstance(obj, list):
        return [_sub_root(v) for v in obj]
    return obj


def _dump(w):
    return w.model_dump(mode="json") if w is not None else None


def run() -> dict[str, object]:
    current = {"now": NOW}

    class FrozenDatetime(datetime):
        @classmethod
        def now(cls, tz=None):  # type: ignore[override]
            return current["now"]

    local_insights.datetime = FrozenDatetime  # transcript "today" uses datetime.now(UTC)
    ag.utc_now = lambda: current["now"]
    ag.detect_cli_version = lambda _binary: None

    out: dict[str, object] = {
        "rpc_quota_cases": [
            [ud, pref, [_dump(p), _dump(s), m]]
            for ud, pref in RPC_CASES
            for p, s, m in [q.extract_rpc_quota(ud, preferred_model=pref)]
        ],
        "statusline_quota_cases": [
            [raw, model, [_dump(p), _dump(s)]]
            for raw, model in STATUSLINE_CASES
            for p, s in [q.extract_statusline_quotas(raw, model, NOW)]
        ],
        "running_cases": [
            [c, q.detect_running(c)] for c in (RUNNING, IDLE, {}, {"conversations": 3})
        ],
        "scenarios": {},
    }

    recorded: dict[str, dict] = {}
    for name, (discovery, responses, steps) in SCENARIOS.items():
        disc_queue = [tuple(d) for d in discovery]
        rpc_queue = list(responses)
        requests: list[list[str]] = []

        def handler(request: httpx.Request, rpc_queue=rpc_queue, requests=requests):
            path, code, body = rpc_queue.pop(0)
            assert str(request.url).endswith(path), (request.url, path)
            requests.append(
                [
                    str(request.url),
                    request.headers.get("x-antigravity-csrf-token", ""),
                    request.headers.get("x-codeium-csrf-token", ""),
                    request.content.decode(),
                ]
            )
            return httpx.Response(code, json=body, request=request)

        collector = ag.AntigravityCollector(
            http_client=httpx.Client(transport=httpx.MockTransport(handler)),
            discovery_fn=lambda q=disc_queue: q.pop(0) if q else None,
            home_dir=ROOT / "home",
        )
        results = []
        for i, step in enumerate(steps):
            if step[0] == "restore":
                collector.restore_cached_status(ToolStatus.model_validate(recorded[step[1]]))
                results.append(None)
                continue
            current["now"] = NOW + timedelta(seconds=step[1])
            if step[0] == "poll":
                st = collector.poll()
            else:
                st = collector.ingest_event(_sub_root(step[2]))
            dumped = st.model_dump(mode="json")
            recorded[f"{name}/{i}"] = dumped
            results.append(dumped)
        out["scenarios"][name] = {
            "discovery": discovery,
            "responses": responses,
            "steps": steps,
            "expected": results,
            "requests": requests,
            "endpoint_url": collector.discovered_endpoint_url,
        }
    return out


def main() -> None:
    mtimes = build()
    _write("mtimes.json", mtimes)
    _write("cases.json", run())
    print(f"wrote {ROOT}")


if __name__ == "__main__":
    main()
