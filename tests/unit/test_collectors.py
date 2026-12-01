"""Unit tests for Claude Code, Cursor, and Antigravity local collectors."""

from __future__ import annotations

import json
import sqlite3
from pathlib import Path

import httpx

from statusbar.collectors.antigravity import AntigravityCollector
from statusbar.collectors.claude_code import ClaudeCodeCollector
from statusbar.collectors.cursor import CursorCollector
from statusbar.models import ActivityState, ConnectionState, ToolId


def test_claude_collector_passive_and_hook_ingest(tmp_path: Path) -> None:
    missing_dir = tmp_path / "no-claude"
    collector = ClaudeCodeCollector(claude_dir=missing_dir)
    assert collector.poll().connection == ConnectionState.unconfigured

    claude_dir = tmp_path / ".claude"
    claude_dir.mkdir()
    (claude_dir / "stats-cache.json").write_text(
        json.dumps({"totalMessages": 42}),
        encoding="utf-8",
    )
    collector = ClaudeCodeCollector(claude_dir=claude_dir)
    passive = collector.poll()
    assert passive.connection == ConnectionState.online
    assert passive.primary_quota is not None
    assert passive.primary_quota.detail_text == "42 msgs"

    status = collector.ingest_event(
        {
            "event": "thinking_start",
            "raw_statusline": {
                "model": {"display_name": "Claude Sonnet 4"},
                "cost": {"total_cost_usd": 1.35},
                "context_window": {"used_percentage": 38.0},
                "rate_limits": {
                    "five_hour": {"used_percentage": 44.0, "resets_at": 1796083200},
                    "seven_day": {"used_percentage": 19.0, "resets_at": 1796515200},
                },
            },
        }
    )
    assert status.connection == ConnectionState.online
    assert status.activity == ActivityState.thinking
    assert status.active_model == "Claude Sonnet 4"
    assert status.primary_quota is not None
    assert status.primary_quota.used_percent == 44.0
    assert status.primary_quota.detail_text == "$1.35"
    assert status.secondary_quota is not None
    assert status.secondary_quota.used_percent == 19.0
    assert status.secondary_quota.detail_text == "Ctx 38%"

    stopped = collector.ingest_event({"event": "thinking_stop"})
    assert stopped.activity == ActivityState.idle


def test_cursor_collector_reads_sqlite_and_handles_timeout(tmp_path: Path) -> None:
    db_path = tmp_path / "state.vscdb"
    conn = sqlite3.connect(db_path)
    conn.execute("CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value TEXT)")
    conn.execute("INSERT INTO ItemTable VALUES ('cursorAuth/accessToken', 'tok-123')")
    conn.commit()
    conn.close()

    def handler(request: httpx.Request) -> httpx.Response:
        assert request.headers["Authorization"] == "Bearer tok-123"
        return httpx.Response(
            200,
            json={
                "gpt-4": {"numRequests": 150, "maxRequestUsage": 500},
                "startOfMonth": "2026-11-01T00:00:00Z",
            },
        )

    client = httpx.Client(transport=httpx.MockTransport(handler))
    collector = CursorCollector(db_path=db_path, http_client=client)
    ok = collector.poll()
    assert ok.connection == ConnectionState.online
    assert ok.primary_quota is not None
    assert ok.primary_quota.used_percent == 30.0
    assert ok.primary_quota.detail_text == "150/500"

    # Subsequent HTTP timeout degrades gracefully to stale keeping cached quota
    def fail_handler(_: httpx.Request) -> httpx.Response:
        raise httpx.ReadTimeout("timed out")

    failing_collector = CursorCollector(
        db_path=db_path,
        http_client=httpx.Client(transport=httpx.MockTransport(fail_handler)),
    )
    failing_collector._status = ok
    stale = failing_collector.poll()
    assert stale.connection == ConnectionState.stale
    assert stale.primary_quota is not None
    assert stale.primary_quota.used_percent == 30.0

    # Missing state.vscdb returns unconfigured
    unconf = CursorCollector(db_path=tmp_path / "missing.vscdb").poll()
    assert unconf.connection == ConnectionState.unconfigured


def test_antigravity_collector_rpc_and_offline(tmp_path: Path) -> None:
    offline = AntigravityCollector(discovery_fn=lambda: None, home_dir=tmp_path).poll()
    assert offline.connection == ConnectionState.offline

    def rpc_handler(request: httpx.Request) -> httpx.Response:
        assert request.headers["x-antigravity-csrf-token"] == "csrf-abc"
        assert request.headers["x-codeium-csrf-token"] == "csrf-abc"
        if request.url.path.endswith("GetUserStatus"):
            return httpx.Response(
                200,
                json={
                    "userStatus": {
                        "cascadeModelConfigData": {
                            "clientModelConfigs": [
                                {
                                    "label": "Gemini 4 Neon",
                                    "quotaInfo": {
                                        "remainingFraction": 0.65,
                                        "resetTime": "2026-12-01T00:00:00Z",
                                    },
                                }
                            ]
                        },
                        "planStatus": {
                            "availablePromptCredits": 400,
                            "planInfo": {"monthlyPromptCredits": 1000},
                        },
                    }
                },
            )
        if request.url.path.endswith("ListConversations"):
            return httpx.Response(
                200,
                json={"conversations": [{"id": "c1", "state": {"runState": "RUN_STATE_RUNNING"}}]},
            )
        return httpx.Response(404)

    client = httpx.Client(transport=httpx.MockTransport(rpc_handler))
    collector = AntigravityCollector(
        ls_address="127.0.0.1:42000",
        csrf_token="csrf-abc",
        http_client=client,
        home_dir=tmp_path,
    )
    res = collector.poll()
    assert res.tool_id == ToolId.antigravity
    assert res.connection == ConnectionState.online
    assert res.activity == ActivityState.thinking
    assert res.active_model == "Gemini 4 Neon"
    assert res.primary_quota is not None
    assert res.primary_quota.label == "GEM"
    assert res.primary_quota.used_percent == 35.0
    assert res.secondary_quota is not None
    assert res.secondary_quota.label == "CRD"
    assert res.secondary_quota.used_percent == 60.0


def test_antigravity_pool_matching_and_transcript_context(tmp_path: Path) -> None:
    ag_logs = (
        tmp_path / ".gemini" / "antigravity-cli" / "brain" / "c9" / ".system_generated" / "logs"
    )
    ag_logs.mkdir(parents=True)
    tr_path = ag_logs / "transcript.jsonl"
    tr_path.write_text(
        json.dumps(
            {
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "model": "claude-sonnet-5-5-high",
                "input_tokens": 15_000,
                "cache_read_tokens": 25_000,
                "output_tokens": 500,
                "created_at": "2026-11-30T20:00:00Z",
            }
        )
        + "\n",
        encoding="utf-8",
    )

    def rpc_handler(request: httpx.Request) -> httpx.Response:
        if request.url.path.endswith("GetUserStatus"):
            return httpx.Response(
                200,
                json={
                    "userStatus": {
                        "cascadeModelConfigData": {
                            "clientModelConfigs": [
                                {
                                    "label": "Gemini 4 Neon (High)",
                                    "quotaInfo": {"remainingFraction": 0.55},
                                },
                                {
                                    "label": "Claude Sonnet 5.5 (High)",
                                    "quotaInfo": {"remainingFraction": 0.80},
                                },
                            ]
                        },
                        "planStatus": {
                            "availablePromptCredits": 500,
                            "planInfo": {"monthlyPromptCredits": 50000},
                        },
                    }
                },
            )
        # ListConversations fails (404) -> GetUserStatus quota must still succeed!
        return httpx.Response(404)

    client = httpx.Client(transport=httpx.MockTransport(rpc_handler))
    collector = AntigravityCollector(
        ls_address="https://127.0.0.1:52029",
        csrf_token="csrf-xyz",
        http_client=client,
        home_dir=tmp_path,
    )
    hook_st = collector.ingest_event(
        {
            "event": "thinking_start",
            "transcript_path": str(tr_path),
            "cwd": str(tmp_path),
        }
    )
    assert hook_st.details.context_used_percent == 20.0
    assert hook_st.details.context_tokens_text == "40.0K/200K"
    assert hook_st.details.tokens_session == 40_500

    polled = collector.poll()
    assert polled.connection == ConnectionState.online
    assert polled.active_model == "Claude Sonnet 5.5 (High)"
    assert polled.primary_quota is not None
    assert polled.primary_quota.label == "CLD"
    assert polled.primary_quota.used_percent == 20.0
    assert polled.details.context_used_percent == 20.0
    assert "csrf-xyz" not in polled.model_dump_json()


def test_claude_collector_passive_oauth_and_429_backoff(tmp_path: Path) -> None:
    claude_dir = tmp_path / ".claude"
    proj = claude_dir / "projects" / "demo"
    proj.mkdir(parents=True)
    repo = tmp_path / "statusbar"
    repo.mkdir()
    (proj / "sess.jsonl").write_text(
        json.dumps(
            {
                "type": "assistant",
                "cwd": str(repo),
                "gitBranch": "main",
                "version": "2.1.90",
                "message": {
                    "model": "claude-opus-5-5",
                    "usage": {
                        "input_tokens": 1000,
                        "cache_read_input_tokens": 39_000,
                        "output_tokens": 500,
                    },
                },
            }
        )
        + "\n",
        encoding="utf-8",
    )
    (claude_dir / ".credentials.json").write_text(
        json.dumps({"claudeAiOauth": {"accessToken": "secret-oauth-tok"}}),
        encoding="utf-8",
    )

    calls = {"count": 0, "status": 200}

    def oauth_handler(request: httpx.Request) -> httpx.Response:
        calls["count"] += 1
        assert request.headers["Authorization"] == "Bearer secret-oauth-tok"
        assert request.headers["anthropic-beta"] == "oauth-2025-04-20"
        if calls["status"] == 429:
            return httpx.Response(429)
        return httpx.Response(
            200,
            json={
                "five_hour": {"utilization": 27.5, "resets_at": "2026-12-01T01:00:00Z"},
                "seven_day": {"utilization": 14.0, "resets_at": "2026-12-06T00:00:00Z"},
            },
        )

    client = httpx.Client(transport=httpx.MockTransport(oauth_handler))
    collector = ClaudeCodeCollector(
        claude_dir=claude_dir,
        http_client=client,
        oauth_poll_interval_sec=0.0,
    )
    ok = collector.poll()
    assert calls["count"] == 1
    assert ok.connection == ConnectionState.online
    assert ok.source_mode == "oauth"
    assert ok.active_model == "Claude Opus 5.5"
    assert ok.details.cwd_name == "statusbar"
    assert ok.details.git_branch == "main"
    assert ok.details.context_used_percent == 20.0
    assert ok.primary_quota is not None
    assert ok.primary_quota.label == "5h"
    assert ok.primary_quota.used_percent == 27.5
    assert ok.secondary_quota is not None
    assert ok.secondary_quota.label == "7d"
    assert ok.secondary_quota.used_percent == 14.0
    assert "secret-oauth-tok" not in ok.model_dump_json()

    # On HTTP 429, backoff sets cooldown and preserves previously fetched 5h + 7d quotas
    calls["status"] = 429
    collector._next_oauth_poll_ts = 0.0
    backed_off = collector.poll()
    assert calls["count"] == 2
    assert backed_off.primary_quota is not None
    assert backed_off.primary_quota.used_percent == 27.5
    assert backed_off.secondary_quota is not None
    assert backed_off.secondary_quota.used_percent == 14.0

    # Immediate re-poll skips HTTP due to 429 backoff
    collector.poll()
    assert calls["count"] == 2


def test_antigravity_statusline_populates_hourly_weekly_context_and_cost(tmp_path: Path) -> None:
    collector = AntigravityCollector(discovery_fn=lambda: None, home_dir=tmp_path)
    st = collector.ingest_event(
        {
            "event": "thinking_heartbeat",
            "raw_statusline": {
                "cwd": str(tmp_path),
                "version": "1.5.20",
                "agent_state": "working",
                "model": {"display_name": "Gemini 4 Argon (Medium)"},
                "context_window": {
                    "context_window_size": 1_000_000,
                    "used_percentage": 14.24,
                    "total_input_tokens": 88_000,
                    "total_output_tokens": 12_000,
                    "current_usage": {
                        "input_tokens": 60_000,
                        "cache_read_input_tokens": 20_000,
                    },
                },
                "quota": {
                    "gemini-5h": {
                        "remaining_fraction": 0.42,
                        "reset_in_seconds": 7200,
                    },
                    "gemini-weekly": {
                        "remaining_fraction": 0.88,
                        "reset_in_seconds": 432000,
                    },
                },
                "cost": {"total_usd": 0.42},
            },
        }
    )

    assert st.connection == ConnectionState.online
    assert st.activity == ActivityState.thinking
    assert st.source_mode == "statusline"
    assert st.active_model == "Gemini 4 Argon (Medium)"
    assert st.primary_quota is not None
    assert st.primary_quota.label == "GEM"
    assert st.primary_quota.used_percent == 58.0
    assert st.secondary_quota is not None
    assert st.secondary_quota.label == "7d"
    assert st.secondary_quota.used_percent == 12.0
    assert st.details.context_used_percent == 14.24
    assert st.details.context_tokens_text == "80.0K/1M"
    assert st.details.tokens_session == 100_000
    assert st.details.cost_session_usd == 0.42

    # Even with RPC discovery returning None, poll preserves online status & quotas within 300s
    polled = collector.poll()
    assert polled.connection == ConnectionState.online
    assert polled.primary_quota is not None
    assert polled.primary_quota.used_percent == 58.0
    assert polled.secondary_quota is not None
    assert polled.secondary_quota.used_percent == 12.0


def test_antigravity_hook_endpoint_handoff_and_localhost_guard(tmp_path: Path) -> None:
    seen_hosts: list[str] = []

    def rpc_handler(request: httpx.Request) -> httpx.Response:
        seen_hosts.append(f"{request.url.host}:{request.url.port}")
        if request.url.path.endswith("GetUserStatus"):
            return httpx.Response(200, json={"userStatus": {}})
        return httpx.Response(200, json={"conversations": []})

    client = httpx.Client(transport=httpx.MockTransport(rpc_handler))
    collector = AntigravityCollector(
        http_client=client,
        discovery_fn=lambda: None,
        home_dir=tmp_path,
    )

    # Non-localhost endpoint must be rejected
    collector.ingest_event(
        {
            "event": "thinking_start",
            "ls_address": "evil.example:443",
            "csrf_token": "secret-csrf",
        }
    )
    assert collector._hook_endpoint is None

    # Valid localhost handoff updates in-memory endpoint without leaking token into ToolStatus
    st = collector.ingest_event(
        {
            "event": "thinking_heartbeat",
            "ls_address": "localhost:52029",
            "csrf_token": "secret-csrf",
            "cwd": str(tmp_path),
            "current_action": "Tool: run_command",
        }
    )
    assert "secret-csrf" not in st.model_dump_json()
    assert st.activity == ActivityState.thinking
    assert st.details.current_action == "Tool: run_command"
    assert st.details.cwd_name == tmp_path.name

    polled = collector.poll()
    assert polled.connection == ConnectionState.online
    assert "localhost:52029" in seen_hosts
