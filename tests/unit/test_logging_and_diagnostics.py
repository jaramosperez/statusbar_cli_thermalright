"""Logging setup, secret redaction, and per-collector error diagnostics."""

from __future__ import annotations

import logging
from pathlib import Path
from typing import Any

import pytest
from PIL import Image

from statusbar.engine import StatusbarEngine
from statusbar.logging_setup import configure_logging, redact_secrets
from statusbar.models import ConnectionState, SystemTelemetry, ToolId, ToolStatus


@pytest.mark.parametrize(
    ("raw", "leaked"),
    [
        ("401 for Authorization: Bearer sk-ant-oat01-abcdefghijklmnop", "sk-ant-oat01"),
        ("GET https://api.example.com/usage?token=s3cr3tvalue123&x=1", "s3cr3tvalue123"),
        ("csrf_token=deadbeefdeadbeefdeadbeef failed", "deadbeefdeadbeef"),
        ("bad key eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJlc2ln end", "eyJhbGci"),
    ],
)
def test_redact_secrets_masks_tokens(raw: str, leaked: str) -> None:
    out = redact_secrets(raw)
    assert leaked not in out
    assert "***" in out


def test_redact_secrets_keeps_plain_messages() -> None:
    msg = "Connection refused to 127.0.0.1:52011"
    assert redact_secrets(msg) == msg
    assert redact_secrets(None) is None


def test_configure_logging_writes_redacted_rotating_file(tmp_path: Path) -> None:
    log_file = tmp_path / "logs" / "statusbar.log"
    try:
        path = configure_logging("DEBUG", log_file=log_file, console=False)
        assert path == log_file
        assert logging.getLogger("httpx").level == logging.WARNING
        logging.getLogger("statusbar.test").warning("token=abcdef1234567890xyz leaked?")
        for h in logging.getLogger().handlers:
            h.flush()
        text = log_file.read_text(encoding="utf-8")
        assert "leaked?" in text
        assert "abcdef1234567890xyz" not in text
    finally:
        configure_logging("WARNING", log_file=None, console=False)


class _Renderer:
    def render(self, *args: Any, **kwargs: Any) -> Image.Image:
        return Image.new("RGB", (480, 480), (0, 0, 0))


class _ScriptedCollector:
    def __init__(self, tid: ToolId) -> None:
        self._tid = tid
        self.mode = "ok"

    @property
    def name(self) -> ToolId:
        return self._tid

    def poll(self) -> ToolStatus:
        if self.mode == "raise":
            raise RuntimeError("boom Bearer abcdefghijklmnopqrstuvwxyz")
        base = ToolStatus.default_for(self._tid)
        if self.mode == "degraded":
            return base.model_copy(
                update={"connection": ConnectionState.offline, "error_message": "HTTP 503"}
            )
        return base.model_copy(update={"connection": ConnectionState.online})

    def ingest_event(self, payload: dict[str, Any]) -> ToolStatus:
        return ToolStatus.default_for(self._tid)


class _Telemetry:
    def poll(self) -> SystemTelemetry:
        return SystemTelemetry()


def _engine(tmp_path: Path) -> tuple[StatusbarEngine, dict[ToolId, _ScriptedCollector]]:
    collectors = {tid: _ScriptedCollector(tid) for tid in ToolId}
    engine = StatusbarEngine(
        profile_path=tmp_path / "profile.json",
        collectors=collectors,  # type: ignore[arg-type]
        telemetry_collector=_Telemetry(),
        renderer=_Renderer(),  # type: ignore[arg-type]
        log_file=tmp_path / "statusbar.log",
    )
    return engine, collectors


def test_health_exposes_poll_exception_and_logs_once(
    tmp_path: Path, caplog: pytest.LogCaptureFixture
) -> None:
    engine, collectors = _engine(tmp_path)
    collectors[ToolId.cursor].mode = "raise"
    caplog.set_level(logging.DEBUG, logger="statusbar.engine")

    for _ in range(3):
        engine.poll_collectors_once()

    health = engine.get_health()
    diag = health.collectors[ToolId.cursor]
    assert diag.poll_error is not None
    assert diag.poll_error.startswith("RuntimeError: boom")
    assert "abcdefghijklmnop" not in diag.poll_error
    assert diag.poll_error_at is not None
    assert health.log_file == str(tmp_path / "statusbar.log")

    warnings = [r for r in caplog.records if r.levelno == logging.WARNING and "cursor" in r.message]
    assert len(warnings) == 1

    collectors[ToolId.cursor].mode = "ok"
    engine.poll_collectors_once()
    assert engine.get_health().collectors[ToolId.cursor].poll_error is None
    assert any(r.levelno == logging.INFO and "recovered" in r.message for r in caplog.records)
    engine.stop()


def test_health_exposes_collector_error_message_and_logs_transitions(
    tmp_path: Path, caplog: pytest.LogCaptureFixture
) -> None:
    engine, collectors = _engine(tmp_path)
    collectors[ToolId.claude_code].mode = "degraded"
    caplog.set_level(logging.DEBUG, logger="statusbar.engine")

    engine.poll_collectors_once()
    engine.poll_collectors_once()

    diag = engine.get_health().collectors[ToolId.claude_code]
    assert diag.connection == ConnectionState.offline
    assert diag.error_message == "HTTP 503"
    assert diag.poll_error is None
    warnings = [
        r for r in caplog.records if r.levelno == logging.WARNING and "HTTP 503" in r.message
    ]
    assert len(warnings) == 1
    engine.stop()
