"""Integration tests for dual-mode fallback, USB recovery, and live updates."""

from __future__ import annotations

from pathlib import Path

from PIL import Image

from statusbar.engine import StatusbarEngine
from statusbar.models import DashboardProfile, OutputMode
from statusbar.transports.base import TransportUnavailableError


class _MockUSBTransport:
    def __init__(self, *, should_fail: bool) -> None:
        self.should_fail = should_fail
        self.frames: list[Image.Image] = []
        self.closed = False

    @property
    def mode(self) -> OutputMode:
        return OutputMode.direct_hardware

    @property
    def device_label(self) -> str:
        return "Thermalright 87AD:70DB (Mock)"

    def open(self) -> None:
        if self.should_fail:
            raise TransportUnavailableError("TRCC holds USB interface")

    def send_frame(self, image: Image.Image, jpeg_quality: int = 90) -> None:
        del jpeg_quality
        if self.should_fail:
            raise TransportUnavailableError("USB disconnected")
        self.frames.append(image)

    def close(self) -> None:
        self.closed = True


def test_direct_usb_contention_falls_back_cleanly_and_recovers(tmp_path: Path) -> None:
    state = {"fail": True}
    created: list[_MockUSBTransport] = []

    def factory(_: DashboardProfile) -> _MockUSBTransport:
        t = _MockUSBTransport(should_fail=state["fail"])
        created.append(t)
        return t

    engine = StatusbarEngine(
        profile_path=tmp_path / "profile.json",
        usb_transport_factory=factory,
    )

    engine.update_profile({"output_mode": "direct_hardware"})
    engine.render_once(force_usb=True)
    health_busy = engine.get_health()
    assert health_busy.transport.requested_mode == OutputMode.direct_hardware
    assert health_busy.transport.active_mode == OutputMode.trcc_coexist
    assert health_busy.transport.fallback_active is True
    assert "TRCC" in (health_busy.transport.last_error or "")
    assert len(engine.get_latest_png()) > 0

    # Release TRCC lock and reset retry timer to simulate 5s reconnect window
    state["fail"] = False
    engine._last_usb_retry_ts = 0.0
    engine.render_once(force_usb=True)
    health_ok = engine.get_health()
    assert health_ok.transport.active_mode == OutputMode.direct_hardware
    assert health_ok.transport.fallback_active is False
    assert health_ok.transport.last_error is None
    assert len(created[-1].frames) == 1
    assert created[-1].frames[0].size == (480, 480)
    engine.stop()


def test_simulation_presets_and_hot_profile_switching(tmp_path: Path) -> None:
    from statusbar.models import LayoutMode, SimulationPreset, SimulationState, ThemeMode

    engine = StatusbarEngine(profile_path=tmp_path / "profile.json")
    engine.set_simulation(SimulationState(enabled=True, preset=SimulationPreset.high_quota))
    snap = engine.get_state_snapshot()
    assert snap.tools[list(snap.tools.keys())[0]].primary_quota is not None

    engine.update_profile({"layout": "hybrid", "theme": "dark"})
    assert engine.get_profile().layout == LayoutMode.hybrid
    assert engine.get_profile().theme == ThemeMode.dark
    assert len(engine.get_latest_png()) > 0
    engine.stop()


def test_direct_usb_sends_initial_frame_immediately_and_keepalives(tmp_path: Path) -> None:
    from statusbar.engine import USB_KEEPALIVE_SEC

    created: list[_MockUSBTransport] = []

    def factory(_: DashboardProfile) -> _MockUSBTransport:
        t = _MockUSBTransport(should_fail=False)
        created.append(t)
        return t

    engine = StatusbarEngine(
        profile_path=tmp_path / "profile.json",
        usb_transport_factory=factory,
    )
    engine.update_profile({"output_mode": "direct_hardware"})
    engine.render_once(force_usb=True)
    assert len(created) == 1
    assert len(created[0].frames) == 1

    # Immediate call within keepalive window does not spam unchanged frames
    engine.render_once(force_usb=True)
    assert len(created[0].frames) == 1

    # After USB_KEEPALIVE_SEC elapses, a keepalive frame is pushed
    engine._last_usb_push_ts -= USB_KEEPALIVE_SEC + 0.1
    engine.render_once(force_usb=True)
    assert len(created[0].frames) == 2
    engine.stop()


def test_engine_persists_last_known_tool_quotas_across_restarts(tmp_path: Path) -> None:
    from statusbar.models import ConnectionState, QuotaWindow, ToolId, ToolStatus

    class _FakeCollector:
        def __init__(self, tid: ToolId, status: ToolStatus) -> None:
            self._tid = tid
            self._status = status

        @property
        def name(self) -> ToolId:
            return self._tid

        def poll(self) -> ToolStatus:
            return self._status

        def ingest_event(self, payload: dict[str, object]) -> ToolStatus:
            del payload
            return self._status

    class _OfflineCollector:
        def __init__(self, tid: ToolId) -> None:
            self._tid = tid
            self._status = ToolStatus.default_for(tid)

        @property
        def name(self) -> ToolId:
            return self._tid

        def restore_cached_status(self, cached: ToolStatus) -> None:
            self._status = cached

        def poll(self) -> ToolStatus:
            return self._status

        def ingest_event(self, payload: dict[str, object]) -> ToolStatus:
            del payload
            return self._status

    profile_path = tmp_path / "profile.json"
    cache_path = tmp_path / "state_cache.json"

    live_claude = ToolStatus(
        tool_id=ToolId.claude_code,
        display_name="Claude Code",
        icon_key="claude_code",
        connection=ConnectionState.online,
        active_model="Claude Opus 5.5",
        primary_quota=QuotaWindow(label="5h", used_percent=33.0),
        secondary_quota=QuotaWindow(label="7d", used_percent=12.0),
        source_mode="oauth",
    )
    engine1 = StatusbarEngine(
        profile_path=profile_path,
        state_cache_path=cache_path,
        collectors={
            ToolId.claude_code: _FakeCollector(ToolId.claude_code, live_claude),
            ToolId.cursor: _FakeCollector(ToolId.cursor, ToolStatus.default_for(ToolId.cursor)),
            ToolId.antigravity: _FakeCollector(
                ToolId.antigravity, ToolStatus.default_for(ToolId.antigravity)
            ),
        },
    )
    engine1.poll_collectors_once()
    engine1.stop()
    assert cache_path.is_file()

    # Restart engine with idle/offline collector: cached 5h + 7d quotas remain visible as stale
    engine2 = StatusbarEngine(
        profile_path=profile_path,
        state_cache_path=cache_path,
        collectors={
            ToolId.claude_code: _OfflineCollector(ToolId.claude_code),
            ToolId.cursor: _OfflineCollector(ToolId.cursor),
            ToolId.antigravity: _OfflineCollector(ToolId.antigravity),
        },
    )
    snap = engine2.get_state_snapshot()
    restored = snap.tools[ToolId.claude_code]
    assert restored.connection == ConnectionState.stale
    assert restored.active_model == "Claude Opus 5.5"
    assert restored.primary_quota is not None
    assert restored.primary_quota.used_percent == 33.0
    assert restored.secondary_quota is not None
    assert restored.secondary_quota.used_percent == 12.0
    engine2.stop()
