"""Pure Antigravity parsers and LS address guards (no network, no processes)."""

from __future__ import annotations

from datetime import UTC, datetime, timedelta

import pytest

from statusbar.collectors.antigravity import AntigravityCollector
from statusbar.collectors.antigravity_ls import is_localhost_address, normalize_base_url
from statusbar.collectors.antigravity_quota import (
    detect_running,
    extract_rpc_quota,
    extract_statusline_quotas,
    parse_iso,
)

NOW = datetime(2026, 11, 30, 12, 0, tzinfo=UTC)


@pytest.mark.parametrize(
    ("addr", "expected"),
    [
        ("127.0.0.1:52011", "http://127.0.0.1:52011"),
        ("https://localhost:443/", "https://localhost:443"),
        ("HTTP://LOCALHOST:8080", "http://localhost:8080"),
        ("http://127.0.0.1:0", None),
        ("http://127.0.0.1:70000", None),
        ("http://127.0.0.1.evil.com:80", None),
        ("http://evil.com:80", None),
        ("http://127.0.0.1:80/path", None),
        ("10.0.0.5:80", None),
    ],
)
def test_normalize_base_url_only_accepts_localhost(addr: str, expected: str | None) -> None:
    assert normalize_base_url(addr) == expected
    assert is_localhost_address(addr) is (expected is not None)


def test_discovery_result_outside_localhost_is_dropped() -> None:
    coll = AntigravityCollector(discovery_fn=lambda: ("http://evil.example:9000", "csrf"))
    assert coll._resolve_endpoint() is None


def test_parse_iso_handles_z_naive_and_garbage() -> None:
    assert parse_iso("2026-11-30T12:00:00Z") == NOW
    assert parse_iso("2026-11-30T12:00:00") == NOW
    assert parse_iso("not a date") is None
    assert parse_iso(None) is None


def test_detect_running_states() -> None:
    assert detect_running({"conversations": [{"state": {"runState": "RUN_STATE_RUNNING"}}]})
    assert detect_running({"conversations": [{"state": {"runState": "RUN_STATE_CANCELLING"}}]})
    assert not detect_running({"conversations": [{"state": {"runState": "RUN_STATE_IDLE"}}]})
    assert not detect_running({"conversations": "bad"})
    assert not detect_running({})


def _cfg(label: str, remaining: float | None, model: str = "") -> dict:
    q = {} if remaining is None else {"remainingFraction": remaining}
    return {"label": label, "modelOrAlias": {"model": model}, "quotaInfo": q}


def test_rpc_quota_prefers_requested_model_then_first_consumed() -> None:
    data = {
        "userStatus": {
            "cascadeModelConfigData": {
                "clientModelConfigs": [
                    _cfg("Gemini 3 Pro", 1.0, "MODEL_GEMINI"),
                    _cfg("Claude Sonnet 5.5", 0.25, "MODEL_CLAUDE"),
                ]
            },
            "planStatus": {
                "availablePromptCredits": 300,
                "planInfo": {"monthlyPromptCredits": 1000},
            },
        }
    }
    primary, secondary, model = extract_rpc_quota(data, preferred_model="gemini-3-pro")
    assert model == "Gemini 3 Pro"
    assert primary is not None and primary.used_percent == pytest.approx(0.0)
    assert secondary is not None
    assert secondary.label == "CRD"
    assert secondary.used_percent == pytest.approx(70.0)
    assert secondary.detail_text == "300 left"

    # Without a preference, the first partially-consumed model wins.
    primary, _, model = extract_rpc_quota(data)
    assert model == "Claude Sonnet 5.5"
    assert primary is not None and primary.used_percent == pytest.approx(75.0)


def test_rpc_quota_without_models_or_credits_reports_connected_pool() -> None:
    primary, secondary, model = extract_rpc_quota({"userStatus": {}})
    assert model is None
    assert secondary is None
    assert primary is not None
    assert (primary.label, primary.used_percent, primary.detail_text) == ("POOL", 0.0, "Connected")


def test_statusline_buckets_classify_hourly_weekly_and_pick_model_family() -> None:
    raw = {
        "quota": {
            "gemini-5h": {"remaining_fraction": 0.9, "reset_in_seconds": 3600},
            "claude-5h": {"remaining_fraction": 0.4, "reset_in_seconds": 1800},
            "weekly": {"remaining_fraction": 0.5, "reset_in_seconds": 5 * 86400},
            "old-pool": {"remaining_fraction": 0.0, "disabled": True},
        }
    }
    primary, secondary = extract_statusline_quotas(raw, "Claude Sonnet 5.5", NOW)
    assert primary is not None and secondary is not None
    assert primary.used_percent == pytest.approx(60.0)
    assert primary.resets_at == NOW + timedelta(seconds=1800)
    assert secondary.label == "7d"
    assert secondary.used_percent == pytest.approx(50.0)
    assert secondary.resets_at == NOW + timedelta(days=5)


def test_statusline_credits_fallback_and_empty_inputs() -> None:
    raw = {"quota": {"prompt-credits": {"remaining_amount": 42}}}
    primary, secondary = extract_statusline_quotas(raw, None, NOW)
    assert primary is None
    assert secondary is not None
    assert (secondary.label, secondary.used_percent, secondary.detail_text) == (
        "CRD",
        None,
        "42 left",
    )
    assert extract_statusline_quotas({}, None, NOW) == (None, None)
    assert extract_statusline_quotas({"quota": {"x": "bad"}}, None, NOW) == (None, None)
