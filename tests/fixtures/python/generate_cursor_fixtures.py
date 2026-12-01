"""Build a fake Cursor home/state.vscdb and record what the Python CursorCollector returns.

Run from the repo root:  uv run python tests/fixtures/python/generate_cursor_fixtures.py

Writes tests/fixtures/python/cursor/ (home with .cursor config, two SQLite databases)
and cases.json, replayed by tests/cursor_collector.rs against the Rust collector.
"""

from __future__ import annotations

import json
import shutil
import sqlite3
from datetime import UTC, datetime, timedelta
from pathlib import Path

import httpx

import statusbar.collectors.cursor as cur
from statusbar.collectors import local_insights
from statusbar.models import ToolStatus

ROOT = Path(__file__).resolve().parent / "cursor"
NOW = datetime(2026, 11, 30, 15, 7, 42, tzinfo=UTC)
TOKEN = "fixture-cursor-token"


def _write(rel: str, content: object) -> None:
    path = ROOT / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    text = content if isinstance(content, str) else json.dumps(content, indent=2)
    path.write_text(text, encoding="utf-8", newline="\n")


def _db(rel: str, rows: list[tuple[str, object]]) -> None:
    path = ROOT / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(path)
    conn.execute("CREATE TABLE ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB)")
    conn.executemany("INSERT INTO ItemTable VALUES (?, ?)", rows)
    conn.commit()
    conn.close()


def build() -> None:
    shutil.rmtree(ROOT, ignore_errors=True)
    _write(
        "home/.cursor/hooks.json",
        {"version": 1, "hooks": {"beforeSubmitPrompt": [{}, {}], "stop": [{}], "x": "y"}},
    )
    _write("home/.cursor/mcp.json", {"mcpServers": {"a": {}, "b": {}}})
    for rel in (
        "home/.cursor/rules/style.mdc",
        "home/.cursor/extensions/ext1/package.json",
        "home/.cursor/extensions/.obsolete",
        "home/.agents/skills/k1/SKILL.md",
    ):
        _write(rel, "x\n")
    _db(
        "state.vscdb",
        [("cursorAuth/accessToken", f"  {TOKEN}\n"), ("other/key", "ignored")],
    )
    _db("state_no_token.vscdb", [("cursorAuth/accessToken", "   ")])


USAGE_GPT4 = {
    "gpt-4": {"numRequests": 310, "maxRequestUsage": 500},
    "startOfMonth": "2026-11-03T10:00:00.000Z",
}

# (db file, api key, HTTP responses in call order, steps)
# step: ["poll", secs] | ["ingest", secs, payload] | ["restore", "<scenario>/<step>"]
SCENARIOS = {
    "local_usage_session": (
        "state.vscdb",
        None,
        [[200, USAGE_GPT4], [401, {}], [403, {}], [500, {}]],
        [
            ["poll", 0],
            [
                "ingest",
                3,
                {
                    "event": "beforeSubmitPrompt",
                    "cwd": "D:/repos/web-app",
                    "current_action": "Editing   widgets.py\nand a lot more text after that point",
                    "active_model": "claude-4.5-sonnet-thinking-with-a-long-name",
                },
            ],
            ["ingest", 8, {"event": "Stop", "current_action": "   "}],
            ["ingest", 9, {"primary_used_percent": "77.777", "detail_text": "hook detail"}],
            ["poll", 10],
            ["poll", 20],
            ["poll", 30],
        ],
    ),
    "plan_shape": (
        "state.vscdb",
        None,
        [
            [
                200,
                {
                    "individualUsage": {"plan": {"used": 12.5, "limit": 20}},
                    "billingCycleEnd": "2026-12-31T08:30:00Z",
                },
            ]
        ],
        [["poll", 0]],
    ),
    "plan_without_limit_and_requests_only": (
        "state.vscdb",
        None,
        [
            [200, {"individualUsage": {"plan": {"used": 3}}}],
            [200, {"gpt-4": {"numRequests": 42.9}, "startOfMonth": "2026-01-31"}],
        ],
        [["poll", 0], ["poll", 5]],
    ),
    "unknown_shape": ("state.vscdb", None, [[200, {"something": 1}]], [["poll", 0]]),
    "team_api": (
        "state.vscdb",
        "team-key-123",
        [
            [
                200,
                {
                    "teamMemberSpend": [
                        {"spendCents": 1234, "hardLimitOverrideDollars": 50},
                        {"spendCents": 66},
                        "junk",
                    ]
                },
            ],
            [200, {"teamMemberSpend": []}],
        ],
        [["poll", 0], ["poll", 5]],
    ),
    "missing_db": ("missing.vscdb", None, [], [["poll", 0], ["ingest", 2, {"event": "x"}]]),
    "no_token": ("state_no_token.vscdb", None, [], [["poll", 0]]),
    "restore_then_expired": (
        "state.vscdb",
        None,
        [[401, {}]],
        [["restore", "local_usage_session/4"], ["poll", 40]],
    ),
}


def run() -> dict[str, object]:
    real_eco = local_insights.inspect_ecosystem_counts
    cur.inspect_ecosystem_counts = lambda tid, **kw: real_eco(tid, home=ROOT / "home", **kw)
    recorded: dict[str, dict] = {}
    out: dict[str, object] = {}
    for name, (db, api_key, responses, steps) in SCENARIOS.items():
        queue = list(responses)
        requests: list[dict[str, str]] = []

        def handler(request: httpx.Request, queue=queue, requests=requests) -> httpx.Response:
            body = request.content.decode() if request.content else ""
            requests.append(
                {
                    "method": request.method,
                    "url": str(request.url),
                    "authorization": request.headers.get("authorization", ""),
                    "body": json.loads(body) if body else None,
                }
            )
            code, payload = queue.pop(0)
            return httpx.Response(code, json=payload, request=request)

        client = httpx.Client(transport=httpx.MockTransport(handler))
        collector = cur.CursorCollector(db_path=ROOT / db, http_client=client, api_key=api_key)
        results = []
        for i, step in enumerate(steps):
            if step[0] == "restore":
                collector.restore_cached_status(ToolStatus.model_validate(recorded[step[1]]))
                results.append(None)
                continue
            now = NOW + timedelta(seconds=step[1])
            cur.utc_now = lambda now=now: now
            st = collector.poll() if step[0] == "poll" else collector.ingest_event(step[2])
            dumped = st.model_dump(mode="json")
            recorded[f"{name}/{i}"] = dumped
            results.append(dumped)
        out[name] = {
            "db": db,
            "api_key": api_key,
            "responses": responses,
            "steps": steps,
            "expected": results,
            "requests": requests,
        }
    return out


def main() -> None:
    build()
    cases = run()
    _write("cases.json", cases)
    print(f"wrote {len(cases)} scenarios to {ROOT}")


if __name__ == "__main__":
    main()
