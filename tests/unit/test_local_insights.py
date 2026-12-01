"""Unit tests for fast local insights scanners (git, ecosystem counts, JSONL usage)."""

from __future__ import annotations

import json
import subprocess
from datetime import UTC, datetime
from pathlib import Path

from statusbar.collectors.local_insights import (
    format_compact_tokens,
    inspect_antigravity_transcript_usage,
    inspect_claude_jsonl_usage,
    inspect_claude_latest_session,
    inspect_ecosystem_counts,
    inspect_git_workspace,
)
from statusbar.models import ToolId


def test_format_compact_tokens() -> None:
    assert format_compact_tokens(None) == "--"
    assert format_compact_tokens(0) == "0"
    assert format_compact_tokens(6500) == "6.5K"
    assert format_compact_tokens(1_240_000) == "1.2M"
    assert format_compact_tokens(1_100_000_000) == "1.1B"


def test_inspect_ecosystem_counts_for_claude(tmp_path: Path) -> None:
    claude = tmp_path / ".claude"
    (claude / "skills" / "s1").mkdir(parents=True)
    (claude / "agents").mkdir(parents=True)
    (claude / "agents" / "a1.md").write_text("# agent", encoding="utf-8")
    (tmp_path / ".agents" / "skills" / "s2").mkdir(parents=True)
    (claude / "settings.json").write_text(
        json.dumps(
            {
                "enabledPlugins": {"superpowers": True, "disabled": False},
                "hooks": {
                    "UserPromptSubmit": [{"hooks": [{"type": "command", "command": "x"}]}],
                    "Stop": [{"hooks": [{"type": "command", "command": "y"}]}],
                },
                "mcpServers": {"jira": {}},
            }
        ),
        encoding="utf-8",
    )
    (tmp_path / ".claude.json").write_text(
        json.dumps({"mcpServers": {"github": {}, "postgres": {}}}),
        encoding="utf-8",
    )

    counts = inspect_ecosystem_counts(ToolId.claude_code, home=tmp_path, ttl_sec=0.0)
    assert counts["plugins_count"] == 1
    assert counts["skills_count"] == 2
    assert counts["agents_count"] == 1
    assert counts["hooks_count"] == 2
    assert counts["mcps_count"] == 3


def test_inspect_claude_jsonl_usage(tmp_path: Path) -> None:
    proj = tmp_path / ".claude" / "projects" / "demo"
    proj.mkdir(parents=True)
    now = datetime(2026, 11, 30, 18, 0, 0, tzinfo=UTC)
    lines = [
        json.dumps(
            {
                "timestamp": "2026-11-30T14:00:00Z",
                "costUSD": 1.25,
                "message": {
                    "usage": {
                        "input_tokens": 1000,
                        "output_tokens": 500,
                        "cache_read_input_tokens": 200,
                    }
                },
            }
        ),
        json.dumps(
            {
                "timestamp": "2026-11-15T10:00:00Z",
                "costUSD": 2.50,
                "usage": {"input_tokens": 2000, "output_tokens": 300},
            }
        ),
    ]
    (proj / "session.jsonl").write_text("\n".join(lines) + "\n", encoding="utf-8")

    summary = inspect_claude_jsonl_usage(tmp_path / ".claude", now=now, ttl_sec=0.0)
    assert summary["tokens_today"] == 1700
    assert summary["tokens_month"] == 4000
    assert summary["cost_today_usd"] == 1.25
    assert summary["cost_month_usd"] == 3.75


def test_inspect_git_workspace(tmp_path: Path) -> None:
    subprocess.run(["git", "init", "-b", "feat/hud"], cwd=tmp_path, check=True, capture_output=True)
    (tmp_path / "dirty.txt").write_text("hi", encoding="utf-8")

    cwd_name, branch, modified = inspect_git_workspace(tmp_path, ttl_sec=0.0)
    assert cwd_name == tmp_path.name
    assert branch == "feat/hud"
    assert modified == 1


def test_inspect_antigravity_transcript_and_hooks(tmp_path: Path) -> None:
    ag_logs = (
        tmp_path / ".gemini" / "antigravity-cli" / "brain" / "conv-1" / ".system_generated" / "logs"
    )
    ag_logs.mkdir(parents=True)
    tr_path = ag_logs / "transcript.jsonl"
    now = datetime(2026, 11, 30, 20, 0, 0, tzinfo=UTC)

    rows = [
        json.dumps({"step_index": 0, "type": "USER_INPUT"}),
        json.dumps(
            {
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "model": "gemini-4-neon-high",
                "input_tokens": 20_000,
                "cache_read_tokens": 30_000,
                "output_tokens": 1_000,
                "created_at": "2026-11-30T18:00:00Z",
            }
        ),
        json.dumps(
            {
                "step_index": 2,
                "type": "PLANNER_RESPONSE",
                "model": None,
                "input_tokens": None,
                "cache_read_tokens": None,
                "output_tokens": None,
                "created_at": "2026-11-30T18:01:00Z",
            }
        ),
    ]
    tr_path.write_text("\n".join(rows) + "\n", encoding="utf-8")

    summary = inspect_antigravity_transcript_usage(home=tmp_path, now=now, ttl_sec=0.0)
    assert summary["context_used_percent"] == 5.0
    assert summary["context_tokens_text"] == "50.0K/1M"
    assert summary["tokens_session"] == 51_000
    assert summary["tokens_today"] == 51_000
    assert summary["tokens_month"] == 51_000
    assert summary["active_model"] == "Gemini 4 Neon (High)"

    # Append a turn with higher context -> cache must invalidate immediately via mtime+size
    extra = json.dumps(
        {
            "step_index": 3,
            "type": "PLANNER_RESPONSE",
            "model": "claude-opus-5-5-high",
            "input_tokens": 40_000,
            "cache_read_tokens": 60_000,
            "output_tokens": 2_000,
            "created_at": "2026-11-30T19:00:00Z",
        }
    )
    tr_path.write_text("\n".join([*rows, extra]) + "\n", encoding="utf-8")
    updated = inspect_antigravity_transcript_usage(
        home=tmp_path,
        active_transcript=tr_path,
        now=now,
        ttl_sec=0.0,
    )
    assert updated["context_used_percent"] == 50.0
    assert updated["context_tokens_text"] == "100.0K/200K"
    assert updated["tokens_session"] == 153_000

    hooks_cfg = tmp_path / ".gemini" / "config" / "hooks.json"
    hooks_cfg.parent.mkdir(parents=True)
    hooks_cfg.write_text(
        json.dumps(
            {
                "statusbar-monitor": {
                    "enabled": True,
                    "PreInvocation": [{"matcher": "*"}],
                    "PostToolUse": [{"matcher": "*"}],
                    "Stop": [{"matcher": "*"}],
                }
            }
        ),
        encoding="utf-8",
    )
    eco = inspect_ecosystem_counts(ToolId.antigravity, home=tmp_path, ttl_sec=0.0)
    assert eco["hooks_count"] == 3


def test_inspect_claude_latest_session_tail_scan(tmp_path: Path) -> None:
    proj = tmp_path / ".claude" / "projects" / "repo-a"
    proj.mkdir(parents=True)
    work_dir = tmp_path / "my-repo"
    work_dir.mkdir()
    lines = [
        json.dumps(
            {"type": "user", "cwd": str(work_dir), "gitBranch": "main", "version": "2.1.76"}
        ),
        json.dumps(
            {
                "type": "assistant",
                "cwd": str(work_dir),
                "gitBranch": "feat/usage",
                "version": "2.1.80",
                "message": {
                    "model": "claude-opus-5-5",
                    "usage": {
                        "input_tokens": 100,
                        "cache_creation_input_tokens": 900,
                        "cache_read_input_tokens": 99_000,
                        "output_tokens": 500,
                    },
                },
            }
        ),
    ]
    (proj / "session.jsonl").write_text("\n".join(lines) + "\n", encoding="utf-8")

    info = inspect_claude_latest_session(tmp_path / ".claude", ttl_sec=0.0)
    assert info["cwd"] == str(work_dir)
    assert info["git_branch"] == "feat/usage"
    assert info["cli_version"] == "2.1.80"
    assert info["active_model"] == "Claude Opus 5.5"
    assert info["context_used_percent"] == 50.0
    assert info["context_tokens_text"] == "100.0K/200K"
    assert info["tokens_session"] == 100_500


def test_claude_context_window_grows_to_1m_when_usage_exceeds_200k(tmp_path: Path) -> None:
    proj = tmp_path / ".claude" / "projects" / "repo-b"
    proj.mkdir(parents=True)
    rec = {
        "type": "assistant",
        "cwd": str(tmp_path),
        "message": {
            "model": "claude-sonnet-5-5",
            "usage": {"input_tokens": 10, "cache_read_input_tokens": 289_990, "output_tokens": 5},
        },
    }
    (proj / "s.jsonl").write_text(json.dumps(rec) + "\n", encoding="utf-8")

    info = inspect_claude_latest_session(tmp_path / ".claude", ttl_sec=0.0)
    assert info["context_tokens_text"] == "290.0K/1M"
    assert info["context_used_percent"] == 29.0


def test_claude_context_window_stays_1m_after_compact(tmp_path: Path) -> None:
    proj = tmp_path / ".claude" / "projects" / "repo-c"
    proj.mkdir(parents=True)

    def rec(ctx: int) -> str:
        msg = {"model": "claude-sonnet-5-5", "usage": {"cache_read_input_tokens": ctx}}
        return json.dumps({"type": "assistant", "cwd": str(tmp_path), "message": msg})

    # 350K before /compact, then far more than the 64 KB tail window of filler,
    # then 120K after compact: the window must stay 1M.
    filler = "\n".join(json.dumps({"type": "user", "pad": "x" * 1000}) for _ in range(100))
    lines = [rec(350_000), filler, rec(120_000)]
    (proj / "s.jsonl").write_text("\n".join(lines) + "\n", encoding="utf-8")

    info = inspect_claude_latest_session(tmp_path / ".claude", ttl_sec=0.0)
    assert info["context_tokens_text"] == "120.0K/1M"
    assert info["context_used_percent"] == 12.0


def test_recent_activity_buckets_dedup_and_cost(tmp_path: Path) -> None:
    from statusbar.collectors.local_insights import inspect_claude_recent_activity

    proj = tmp_path / ".claude" / "projects" / "repo-r"
    proj.mkdir(parents=True)
    usage = {"input_tokens": 100_000, "output_tokens": 10_000}  # $0.30 on Sonnet 5.5

    def rec(ts: str, msg_id: str) -> str:
        msg = {"id": msg_id, "model": "claude-sonnet-5-5", "usage": usage}
        return json.dumps({"timestamp": ts, "requestId": f"r-{msg_id}", "message": msg})

    lines = [
        rec("2026-11-30T14:05:00Z", "old"),  # 62 min ago: outside the window
        rec("2026-11-30T14:10:00Z", "a"),  # 57m42s ago -> bucket 0
        rec("2026-11-30T15:00:00Z", "b"),  # 7m42s ago -> bucket 10
        rec("2026-11-30T15:00:00Z", "b"),  # duplicate content-block line
        rec("2026-11-30T15:07:00Z", "c"),  # 42s ago -> bucket 11
        json.dumps({"timestamp": "bad", "message": {"usage": usage}}),
    ]
    (proj / "s.jsonl").write_text("\n".join(lines) + "\n", encoding="utf-8")

    now = datetime(2026, 11, 30, 15, 7, 42, tzinfo=UTC)
    info = inspect_claude_recent_activity(tmp_path / ".claude", now=now)
    assert info["activity_buckets"] == [110_000] + [0] * 9 + [110_000, 110_000]
    assert info["cost_last_hour_usd"] == 0.9
    assert inspect_claude_recent_activity(tmp_path / "missing", now=now) == {}


def test_recent_activity_reads_only_appended_bytes_and_evicts(tmp_path: Path) -> None:
    import os

    from statusbar.collectors import local_insights as li

    proj = tmp_path / ".claude" / "projects" / "repo-r"
    proj.mkdir(parents=True)
    usage = {"input_tokens": 1000, "output_tokens": 0}

    def rec(ts: str, msg_id: str) -> str:
        msg = {"id": msg_id, "model": "claude-sonnet-5-5", "usage": usage}
        return json.dumps({"timestamp": ts, "requestId": "r", "message": msg}) + "\n"

    path = proj / "s.jsonl"
    first = rec("2026-11-30T14:00:00Z", "old") + rec("2026-11-30T15:00:00Z", "a")
    path.write_text(first, encoding="utf-8")
    now = datetime(2026, 11, 30, 15, 7, 42, tzinfo=UTC)
    os.utime(path, (now.timestamp(), now.timestamp()))
    assert (
        sum(li.inspect_claude_recent_activity(tmp_path / ".claude", now=now)["activity_buckets"])
        == 1000
    )
    # Only in-window events are kept per file.
    assert len(li._RECENT_FILE_CACHE[str(path)].events) == 1

    # Blank out the already-read prefix (same length) and append: an incremental reader
    # must not re-parse the prefix, and must still dedup against ids seen before.
    with path.open("r+", encoding="utf-8") as fh:
        fh.write(" " * (len(first) - 1))
        fh.seek(0, 2)
        fh.write(rec("2026-11-30T15:00:00Z", "a") + rec("2026-11-30T15:05:00Z", "b"))
    os.utime(path, (now.timestamp(), now.timestamp()))
    assert (
        sum(li.inspect_claude_recent_activity(tmp_path / ".claude", now=now)["activity_buckets"])
        == 2000
    )

    # A file that falls out of the window is evicted from the cache.
    old = now.timestamp() - 7200
    os.utime(path, (old, old))
    li.inspect_claude_recent_activity(tmp_path / ".claude", now=now)
    assert str(path) not in li._RECENT_FILE_CACHE
