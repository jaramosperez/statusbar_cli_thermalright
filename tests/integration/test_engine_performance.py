"""Engine performance/concurrency regressions: frame encoding cache, lock scope, polling."""

from __future__ import annotations

import threading
import time
from pathlib import Path
from typing import Any

from PIL import Image

from statusbar.engine import StatusbarEngine
from statusbar.models import SystemTelemetry, ToolId, ToolStatus


class _StaticRenderer:
    """Renderer stub that returns a fixed color and can block on demand."""

    def __init__(self) -> None:
        self.color = (10, 20, 30)
        self.block = threading.Event()
        self.entered = threading.Event()
        self.release = threading.Event()

    def render(self, tools: Any, telemetry: Any, profile: Any, anim_tick: int = 0) -> Image.Image:
        del tools, telemetry, profile, anim_tick
        if self.block.is_set():
            self.entered.set()
            self.release.wait(timeout=5.0)
        return Image.new("RGB", (480, 480), self.color)


class _CountingCollector:
    def __init__(self, tid: ToolId, *, gate: threading.Event | None = None) -> None:
        self._tid = tid
        self._gate = gate
        self.polls = 0

    @property
    def name(self) -> ToolId:
        return self._tid

    def poll(self) -> ToolStatus:
        self.polls += 1
        if self._gate is not None:
            self._gate.wait(timeout=5.0)
        return ToolStatus.default_for(self._tid)

    def ingest_event(self, payload: dict[str, Any]) -> ToolStatus:
        del payload
        return ToolStatus.default_for(self._tid)


class _Telemetry:
    def poll(self) -> SystemTelemetry:
        return SystemTelemetry()


def _make_engine(tmp_path: Path, renderer: _StaticRenderer, **kwargs: Any) -> StatusbarEngine:
    collectors = kwargs.pop(
        "collectors",
        {tid: _CountingCollector(tid) for tid in ToolId},
    )
    return StatusbarEngine(
        profile_path=tmp_path / "profile.json",
        collectors=collectors,
        telemetry_collector=_Telemetry(),
        renderer=renderer,  # type: ignore[arg-type]
        **kwargs,
    )


def test_unchanged_frame_reuses_encoded_bytes(tmp_path: Path) -> None:
    renderer = _StaticRenderer()
    engine = _make_engine(tmp_path, renderer)

    png1 = engine.get_latest_png()
    jpg1, _ = engine.get_latest_jpeg_and_fps()
    engine.render_once(force_usb=False)
    png2 = engine.get_latest_png()
    jpg2, _ = engine.get_latest_jpeg_and_fps()
    assert png1 and jpg1
    assert png2 is png1
    assert jpg2 is jpg1

    renderer.color = (200, 100, 50)
    engine.render_once(force_usb=False)
    png3 = engine.get_latest_png()
    assert png3 is not png1
    assert png3 != png1
    engine.stop()


def test_render_does_not_block_state_api(tmp_path: Path) -> None:
    renderer = _StaticRenderer()
    engine = _make_engine(tmp_path, renderer)

    renderer.block.set()
    t = threading.Thread(target=engine.render_once, kwargs={"force_usb": False}, daemon=True)
    t.start()
    assert renderer.entered.wait(timeout=2.0)

    done = threading.Event()

    def _query() -> None:
        engine.get_state_snapshot()
        engine.get_health()
        engine.ingest_tool_event(ToolId.claude_code, {"event": "status_update"})
        done.set()

    threading.Thread(target=_query, daemon=True).start()
    try:
        assert done.wait(timeout=1.0), "state API blocked while a frame was rendering"
    finally:
        renderer.release.set()
        t.join(timeout=2.0)
        engine.stop()


def test_slow_collector_does_not_stall_fast_polling(tmp_path: Path) -> None:
    renderer = _StaticRenderer()
    gate = threading.Event()
    collectors = {
        ToolId.claude_code: _CountingCollector(ToolId.claude_code, gate=gate),
        ToolId.cursor: _CountingCollector(ToolId.cursor),
        ToolId.antigravity: _CountingCollector(ToolId.antigravity),
    }
    engine = _make_engine(
        tmp_path,
        renderer,
        collectors=collectors,
        fast_poll_sec=0.05,
        slow_poll_sec=30.0,
    )
    engine.start()
    try:
        deadline = time.monotonic() + 2.0
        while collectors[ToolId.antigravity].polls < 5 and time.monotonic() < deadline:
            time.sleep(0.02)
        assert collectors[ToolId.claude_code].polls == 1
        assert collectors[ToolId.antigravity].polls >= 5
    finally:
        gate.set()
        engine.stop()
