"""Record the Python `statusbar diagnose` / `diagnose-agy` output for fixed statuses.

Run from the repo root:  uv run python tests/fixtures/python/generate_diagnose_fixtures.py
Writes tests/fixtures/python/diagnose_cases.json, replayed by tests/diagnose.rs.
"""

from __future__ import annotations

import contextlib
import io
import json
from datetime import UTC, datetime, timedelta
from pathlib import Path

import statusbar.__main__ as cli
from statusbar.collectors import antigravity, base, claude_code, cursor, local_insights
from statusbar.models import ToolId, ToolStatus

OUT = Path(__file__).resolve().parent / "diagnose_cases.json"
NOW = datetime(2026, 11, 30, 15, 7, 42, tzinfo=UTC)


def status(tool: ToolId, **kw) -> ToolStatus:
    return ToolStatus.model_validate({**ToolStatus.default_for(tool).model_dump(), **kw})


FULL = status(
    ToolId.claude_code,
    connection="online",
    source_mode="oauth",
    active_model="Opus 4.6",
    primary_quota={
        "label": "5h",
        "used_percent": 46.25,
        "resets_at": NOW + timedelta(hours=2, minutes=5),
    },
    secondary_quota={"label": "7d", "used_percent": 12.0},
    error_message="",
    details={
        "cwd_name": "statusbar",
        "git_branch": "main",
        "context_used_percent": 33.35,
        "context_tokens_text": "66.7K/200K",
        "tokens_session": 41700,
        "tokens_today": 394700,
        "tokens_month": 1_234_567_890,
    },
)
SPARSE = status(
    ToolId.cursor,
    connection="offline",
    source_mode="local_db",
    primary_quota={"label": "REQ"},
    secondary_quota={"label": "$", "detail_text": "$4.20 spent"},
    error_message="Session expired (401)",
    details={"context_used_percent": 5.0},
)
EMPTY = status(ToolId.antigravity, secondary_quota={"label": "CRD", "detail_text": ""})
AGY = status(
    ToolId.antigravity,
    connection="stale",
    source_mode="local_rpc",
    primary_quota={"label": "GEM", "used_percent": 0.05, "resets_at": NOW - timedelta(seconds=5)},
    secondary_quota={"label": "CRD", "used_percent": 28.0, "detail_text": "720 left"},
    error_message="Antigravity LS not running",
    details={"context_tokens_text": "150.0K/1M", "tokens_session": 999},
)


class Fake:
    queue: list[ToolStatus] = []
    endpoint: str | None = None

    def __init__(self, *a, **k):
        pass

    def poll(self):
        return Fake.queue.pop(0)

    @property
    def discovered_endpoint_url(self):
        return Fake.endpoint


class FrozenDatetime(datetime):
    @classmethod
    def now(cls, tz=None):  # type: ignore[override]
        return NOW


def capture(fn) -> str:
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        assert fn() == 0
    return out.getvalue()


def main() -> None:
    base.datetime = FrozenDatetime
    claude_code.ClaudeCodeCollector = Fake
    cursor.CursorCollector = Fake
    antigravity.AntigravityCollector = Fake
    cases: dict[str, list] = {"all": [], "agy": []}

    for trio in ([FULL, SPARSE, EMPTY], [EMPTY, FULL, AGY]):
        Fake.queue = list(trio)
        cases["all"].append(
            [[s.model_dump(mode="json") for s in trio], capture(cli._run_diagnose_all)]
        )

    for st, endpoint, tr_model in (
        (AGY, "http://127.0.0.1:52011", None),
        (EMPTY, None, "Gemini 3 Pro (High)"),
        (status(ToolId.antigravity, **{**FULL.model_dump(), "active_model": None}), None, None),
    ):
        Fake.queue, Fake.endpoint = [st], endpoint
        local_insights.inspect_antigravity_transcript_usage = lambda m=tr_model: (
            {"active_model": m} if m else {}
        )
        cases["agy"].append(
            [st.model_dump(mode="json"), endpoint, tr_model, capture(cli._run_diagnose_agy)]
        )

    OUT.write_text(json.dumps(cases, indent=2), encoding="utf-8", newline="\n")
    print(f"wrote {OUT}")


if __name__ == "__main__":
    main()
