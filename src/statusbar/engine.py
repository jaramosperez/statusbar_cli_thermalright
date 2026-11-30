"""Central StatusbarEngine: scheduling, watchdog, adaptive FPS, and dual transport fallback."""

from __future__ import annotations

import hashlib
import io
import logging
import threading
import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

from PIL import Image

from statusbar.collectors.antigravity import AntigravityCollector
from statusbar.collectors.base import Collector
from statusbar.collectors.claude_code import ClaudeCodeCollector
from statusbar.collectors.cursor import CursorCollector
from statusbar.collectors.simulator import StateSimulator
from statusbar.collectors.system_telemetry import SystemTelemetryCollector
from statusbar.config import (
    default_state_cache_path,
    load_cached_tools,
    load_profile,
    save_cached_tools,
)
from statusbar.config import update_profile as persist_profile_patch
from statusbar.models import (
    ActivityState,
    CollectorDiagnostic,
    DashboardProfile,
    HealthResponse,
    OutputMode,
    SimulationPreset,
    SimulationState,
    StateSnapshot,
    SystemTelemetry,
    ToolId,
    ToolStatus,
    TransportHealth,
    apply_thinking_watchdog,
    utc_now,
)
from statusbar.renderer.canvas import CanvasRenderer
from statusbar.transports.base import FrameTransport, TransportUnavailableError
from statusbar.transports.preview_window import PreviewWindow
from statusbar.transports.thermalright_usb import ThermalrightUSBTransport

USB_KEEPALIVE_SEC = 0.8


class StatusbarEngine:
    """Coordinates collectors, simulation overlays, 480x480 rendering, and output transports."""

    def __init__(
        self,
        *,
        profile_path: Path | None = None,
        state_cache_path: Path | None = None,
        collectors: dict[ToolId, Collector] | None = None,
        telemetry_collector: Any | None = None,
        simulator: Any | None = None,
        renderer: CanvasRenderer | None = None,
        usb_transport_factory: Callable[[DashboardProfile], FrameTransport] | None = None,
        preview_window_factory: Callable[[Callable[[], bytes]], PreviewWindow] | None = None,
    ) -> None:
        self._lock = threading.RLock()
        self._profile_path = profile_path
        self._state_cache_path = state_cache_path or default_state_cache_path(profile_path)
        self._profile = load_profile(profile_path)
        self._collectors: dict[ToolId, Collector] = collectors or {
            ToolId.claude_code: ClaudeCodeCollector(),
            ToolId.cursor: CursorCollector(),
            ToolId.antigravity: AntigravityCollector(),
        }
        self._telemetry_collector = telemetry_collector or SystemTelemetryCollector()
        self._simulator = simulator or StateSimulator()
        self._renderer = renderer or CanvasRenderer()
        self._usb_factory = usb_transport_factory or (
            lambda p: ThermalrightUSBTransport(
                vid=p.usb_vid,
                pid=p.usb_pid,
                fmt=p.usb_format.value,
            )
        )
        self._preview_window_factory = preview_window_factory or PreviewWindow

        self._tools: dict[ToolId, ToolStatus] = {
            tid: ToolStatus.default_for(tid) for tid in ToolId
        }
        if collectors is None or state_cache_path is not None:
            cached = load_cached_tools(self._state_cache_path)
            for tid, cached_st in cached.items():
                self._tools[tid] = cached_st
                coll = self._collectors.get(tid)
                restore_fn = getattr(coll, "restore_cached_status", None)
                if callable(restore_fn):
                    restore_fn(cached_st)
        self._last_cache_save_ts = 0.0
        self._telemetry = SystemTelemetry()
        self._simulation = SimulationState()
        self._health = TransportHealth(
            requested_mode=self._profile.output_mode,
            active_mode=OutputMode.trcc_coexist,
            connected=True,
            fallback_active=False,
            device_label="Preview / TRCC Screen Cast",
            current_fps=float(self._profile.idle_fps),
        )

        self._usb_transport: FrameTransport | None = None
        self._preview_window: PreviewWindow | None = None
        self._last_usb_retry_ts = 0.0
        self._anim_tick = 0
        self._last_frame_digest: bytes | None = None
        self._last_usb_push_ts = 0.0

        self._latest_image: Image.Image = Image.new("RGB", (480, 480), (242, 245, 250))
        self._latest_png = b""
        self._latest_jpeg = b""

        self._stop_event = threading.Event()
        self._wake_event = threading.Event()
        self._threads: list[threading.Thread] = []

        # Perform initial synchronous render so /api/frame.png is ready immediately
        self.render_once(force_usb=False)

    def start(self) -> None:
        """Start background collector and render/transport loops."""
        if self._threads:
            return
        self._stop_event.clear()
        self._sync_preview_window()
        t_collect = threading.Thread(
            target=self._collector_loop,
            name="collector-loop",
            daemon=True,
        )
        t_render = threading.Thread(target=self._render_loop, name="render-loop", daemon=True)
        self._threads = [t_collect, t_render]
        for t in self._threads:
            t.start()

    def stop(self) -> None:
        """Stop background loops and release USB/preview resources cleanly."""
        self._stop_event.set()
        self._wake_event.set()
        for t in self._threads:
            t.join(timeout=2.0)
        self._threads = []
        with self._lock:
            self._maybe_save_state_cache_locked(force=True)
            self._close_usb_locked()
            if self._preview_window is not None:
                self._preview_window.stop()
                self._preview_window = None

    def _maybe_save_state_cache_locked(self, *, force: bool = False) -> None:
        now_mono = time.monotonic()
        if not force and (now_mono - self._last_cache_save_ts) < 10.0:
            return
        try:
            save_cached_tools(self._tools, self._state_cache_path)
            self._last_cache_save_ts = now_mono
        except Exception:
            pass

    def get_profile(self) -> DashboardProfile:
        with self._lock:
            return self._profile

    def update_profile(self, patch: dict[str, Any]) -> DashboardProfile:
        with self._lock:
            old_mode = self._profile.output_mode
            old_usb = (
                self._profile.usb_vid,
                self._profile.usb_pid,
                self._profile.usb_format,
            )
            updated = persist_profile_patch(self._profile, patch, path=self._profile_path)
            self._profile = updated
            self._health = self._health.model_copy(
                update={"requested_mode": updated.output_mode}
            )
            new_usb = (updated.usb_vid, updated.usb_pid, updated.usb_format)
            if updated.output_mode != old_mode or new_usb != old_usb:
                self._close_usb_locked()
                self._last_usb_retry_ts = 0.0
                self._last_usb_push_ts = 0.0
                if updated.output_mode == OutputMode.trcc_coexist:
                    self._health = self._health.model_copy(
                        update={
                            "active_mode": OutputMode.trcc_coexist,
                            "connected": True,
                            "fallback_active": False,
                            "device_label": "Preview / TRCC Screen Cast",
                            "last_error": None,
                        }
                    )
            self._sync_preview_window()
            self._last_frame_digest = None
        self._wake_event.set()
        self.render_once(force_usb=False)
        return updated

    def set_simulation(self, sim: SimulationState) -> SimulationState:
        with self._lock:
            self._simulation = sim
            self._last_frame_digest = None
        self._wake_event.set()
        self.render_once(force_usb=False)
        return sim

    def ingest_tool_event(self, tool_id: ToolId, payload: dict[str, Any]) -> ToolStatus:
        with self._lock:
            collector = self._collectors[tool_id]
            updated = collector.ingest_event(payload)
            self._tools[tool_id] = updated
            self._last_frame_digest = None
            self._maybe_save_state_cache_locked()
        self._wake_event.set()
        return updated

    def _effective_tools_locked(self) -> dict[ToolId, ToolStatus]:
        now = utc_now()
        timeout = self._profile.thinking_timeout_sec
        resolved: dict[ToolId, ToolStatus] = {}
        for tid in ToolId:
            base = apply_thinking_watchdog(self._tools[tid], now=now, timeout_sec=timeout)
            self._tools[tid] = base
            resolved[tid] = base

        if self._simulation.enabled:
            if self._simulator is not None:
                resolved = self._simulator.apply(resolved, self._simulation)
            elif self._simulation.overrides:
                for tid, override in self._simulation.overrides.items():
                    resolved[tid] = override
            elif self._simulation.preset != SimulationPreset.none:
                for tid in resolved:
                    if self._simulation.preset == SimulationPreset.all_thinking:
                        resolved[tid] = resolved[tid].model_copy(
                            update={"activity": ActivityState.thinking, "source_mode": "simulated"}
                        )
        return resolved

    def get_state_snapshot(self) -> StateSnapshot:
        with self._lock:
            return StateSnapshot(
                tools=self._effective_tools_locked(),
                telemetry=self._telemetry,
                simulation=self._simulation,
            )

    def get_health(self) -> HealthResponse:
        with self._lock:
            tools = self._effective_tools_locked()
            diagnostics = {
                tid: CollectorDiagnostic(
                    connection=status.connection,
                    source_mode=status.source_mode,
                )
                for tid, status in tools.items()
            }
            return HealthResponse(transport=self._health, collectors=diagnostics)

    def get_latest_png(self) -> bytes:
        with self._lock:
            return self._latest_png

    def get_latest_jpeg_and_fps(self) -> tuple[bytes, float]:
        with self._lock:
            return self._latest_jpeg, self._health.current_fps

    def poll_collectors_once(self) -> None:
        """Poll all configured collectors once (fault-isolated per collector)."""
        for tid, collector in self._collectors.items():
            try:
                status = collector.poll()
                with self._lock:
                    self._tools[tid] = status
            except Exception:
                pass
        if self._telemetry_collector is not None:
            try:
                telem = self._telemetry_collector.poll()
                with self._lock:
                    self._telemetry = telem
            except Exception:
                pass
        with self._lock:
            self._maybe_save_state_cache_locked(force=True)

    def render_once(self, *, force_usb: bool = True) -> None:
        """Render a single 480x480 frame and dispatch to active transport(s)."""
        with self._lock:
            tools = self._effective_tools_locked()
            telemetry = self._telemetry
            profile = self._profile
            any_thinking = any(s.activity == ActivityState.thinking for s in tools.values())
            fps = float(profile.active_fps if any_thinking else profile.idle_fps)
            tick = self._anim_tick if any_thinking else 0
            if any_thinking:
                self._anim_tick += 1

            image = self._renderer.render(tools, telemetry, profile, anim_tick=tick)

            png_buf = io.BytesIO()
            image.save(png_buf, format="PNG", optimize=False)
            png_bytes = png_buf.getvalue()

            jpg_buf = io.BytesIO()
            image.save(jpg_buf, format="JPEG", quality=profile.jpeg_quality)
            jpg_bytes = jpg_buf.getvalue()

            digest = hashlib.blake2b(image.tobytes(), digest_size=16).digest()
            changed = digest != self._last_frame_digest
            self._last_frame_digest = digest
            self._latest_image = image
            self._latest_png = png_bytes
            self._latest_jpeg = jpg_bytes
            self._health = self._health.model_copy(update={"current_fps": fps})

            if profile.output_mode == OutputMode.direct_hardware and force_usb:
                self._dispatch_usb_locked(image, profile, changed=changed)
            elif profile.output_mode == OutputMode.trcc_coexist:
                self._health = self._health.model_copy(
                    update={
                        "active_mode": OutputMode.trcc_coexist,
                        "connected": True,
                        "fallback_active": False,
                        "device_label": "Preview / TRCC Screen Cast",
                        "frames_sent": self._health.frames_sent + (1 if changed else 0),
                    }
                )

    def _dispatch_usb_locked(
        self,
        image: Image.Image,
        profile: DashboardProfile,
        *,
        changed: bool,
    ) -> None:
        now_mono = time.monotonic()
        if self._usb_transport is None:
            if now_mono - self._last_usb_retry_ts < 5.0:
                return
            self._last_usb_retry_ts = now_mono
            transport = self._usb_factory(profile)
            try:
                transport.open()
                self._usb_transport = transport
                self._last_usb_push_ts = 0.0
                self._health = self._health.model_copy(
                    update={
                        "active_mode": OutputMode.direct_hardware,
                        "connected": True,
                        "fallback_active": False,
                        "device_label": getattr(
                            transport,
                            "device_label",
                            f"Thermalright {profile.usb_vid:04X}:{profile.usb_pid:04X}",
                        ),
                        "last_error": None,
                    }
                )
            except TransportUnavailableError as exc:
                self._usb_transport = None
                self._health = self._health.model_copy(
                    update={
                        "active_mode": OutputMode.trcc_coexist,
                        "connected": True,
                        "fallback_active": True,
                        "device_label": "Preview / TRCC Screen Cast (USB fallback)",
                        "last_error": str(exc),
                    }
                )
                return

        if not changed and (now_mono - self._last_usb_push_ts) < USB_KEEPALIVE_SEC:
            return

        try:
            self._usb_transport.send_frame(image, jpeg_quality=profile.jpeg_quality)
            self._last_usb_push_ts = now_mono
            self._health = self._health.model_copy(
                update={
                    "active_mode": OutputMode.direct_hardware,
                    "connected": True,
                    "fallback_active": False,
                    "last_error": None,
                    "frames_sent": self._health.frames_sent + 1,
                }
            )
        except TransportUnavailableError as exc:
            self._close_usb_locked()
            self._last_usb_retry_ts = now_mono
            self._health = self._health.model_copy(
                update={
                    "active_mode": OutputMode.trcc_coexist,
                    "connected": True,
                    "fallback_active": True,
                    "device_label": "Preview / TRCC Screen Cast (USB fallback)",
                    "last_error": str(exc),
                }
            )

    def _close_usb_locked(self) -> None:
        if self._usb_transport is not None:
            try:
                self._usb_transport.close()
            except Exception:
                pass
            self._usb_transport = None

    def _sync_preview_window(self) -> None:
        want = self._profile.show_preview_window
        if want and self._preview_window is None:
            win = self._preview_window_factory(self.get_latest_png)
            win.start()
            self._preview_window = win
        elif not want and self._preview_window is not None:
            self._preview_window.stop()
            self._preview_window = None

    def _collector_loop(self) -> None:
        last_slow_poll = -999.0
        while not self._stop_event.is_set():
            now = time.monotonic()
            # Fast poll for Antigravity local RPC & optional telemetry (~2s)
            for tid in (ToolId.antigravity,):
                try:
                    status = self._collectors[tid].poll()
                    with self._lock:
                        self._tools[tid] = status
                except Exception:
                    pass
            if self._telemetry_collector is not None:
                try:
                    telem = self._telemetry_collector.poll()
                    with self._lock:
                        self._telemetry = telem
                except Exception:
                    pass

            # Slower poll for Claude passive/OAuth & Cursor external API (~30s)
            if now - last_slow_poll >= 30.0:
                last_slow_poll = now
                for tid in (ToolId.claude_code, ToolId.cursor):
                    try:
                        status = self._collectors[tid].poll()
                        with self._lock:
                            self._tools[tid] = status
                    except Exception:
                        pass

            with self._lock:
                self._maybe_save_state_cache_locked()

            self._stop_event.wait(2.0)

    def _render_loop(self) -> None:
        logger = logging.getLogger(__name__)
        while not self._stop_event.is_set():
            try:
                self.render_once(force_usb=True)
            except Exception:
                logger.exception("Unexpected error in render loop")
            with self._lock:
                fps = self._health.current_fps
            self._wake_event.wait(timeout=1.0 / max(1.0, fps))
            self._wake_event.clear()
