"""Central StatusbarEngine: scheduling, watchdog, adaptive FPS, and dual transport fallback."""

from __future__ import annotations

import hashlib
import io
import logging
import threading
import time
from collections.abc import Callable
from datetime import datetime
from pathlib import Path
from typing import Any

from PIL import Image

from statusbar.collectors.antigravity import AntigravityCollector
from statusbar.collectors.base import Collector, truncate_text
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
from statusbar.logging_setup import redact_secrets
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
FAST_POLL_SEC = 2.0
SLOW_POLL_SEC = 30.0

logger = logging.getLogger(__name__)


def _encode_image(image: Image.Image, fmt: str, **params: Any) -> bytes:
    buf = io.BytesIO()
    image.save(buf, format=fmt, **params)
    return buf.getvalue()


class StatusbarEngine:
    """Coordinates collectors, simulation overlays, 480x480 rendering, and output transports.

    Locking: ``_render_lock`` serializes rendering and owns the USB transport;
    ``_lock`` guards shared state and is only held briefly. When both are needed,
    always acquire ``_render_lock`` first. Rendering and frame encoding happen
    outside ``_lock`` so API reads never wait on a frame.
    """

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
        fast_poll_sec: float = FAST_POLL_SEC,
        slow_poll_sec: float = SLOW_POLL_SEC,
        log_file: Path | None = None,
    ) -> None:
        self._lock = threading.RLock()
        self._render_lock = threading.Lock()
        self._fast_poll_sec = fast_poll_sec
        self._slow_poll_sec = slow_poll_sec
        self._log_file = log_file
        # Per-source error bookkeeping, used to log only on transitions and for /api/health.
        self._poll_errors: dict[str, tuple[str, datetime]] = {}
        self._logged_status_errors: dict[ToolId, str | None] = {}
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
        self._frame_dirty = True
        self._last_usb_push_ts = 0.0

        # Encoded bytes are produced lazily on first request and reused until the frame changes.
        self._latest_image: Image.Image = Image.new("RGB", (480, 480), (242, 245, 250))
        self._frame_gen = 0
        self._latest_png: bytes | None = None
        self._latest_jpeg: bytes | None = None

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
        # One thread per source so a slow network poll (Claude/Cursor) never
        # stalls the fast local ones (Antigravity RPC, telemetry).
        threads: list[threading.Thread] = []
        for tid in self._collectors:
            interval = (
                self._fast_poll_sec if tid == ToolId.antigravity else self._slow_poll_sec
            )
            threads.append(
                threading.Thread(
                    target=self._poll_loop,
                    args=(tid.value, lambda t=tid: self._poll_tool(t), interval),
                    name=f"poll-{tid.value}",
                    daemon=True,
                )
            )
        if self._telemetry_collector is not None:
            threads.append(
                threading.Thread(
                    target=self._poll_loop,
                    args=("telemetry", self._poll_telemetry, self._fast_poll_sec),
                    name="poll-telemetry",
                    daemon=True,
                )
            )
        threads.append(threading.Thread(target=self._render_loop, name="render-loop", daemon=True))
        self._threads = threads
        for t in self._threads:
            t.start()

    def stop(self) -> None:
        """Stop background loops and release USB/preview resources cleanly."""
        self._stop_event.set()
        self._wake_event.set()
        deadline = time.monotonic() + 3.0
        for t in self._threads:
            t.join(timeout=max(0.0, deadline - time.monotonic()))
        self._threads = []
        with self._render_lock:
            self._close_usb()
        with self._lock:
            self._maybe_save_state_cache_locked(force=True)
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
        # _render_lock first: a USB reset must not race an in-flight frame push.
        with self._render_lock:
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
                usb_changed = updated.output_mode != old_mode or new_usb != old_usb
                if usb_changed and updated.output_mode == OutputMode.trcc_coexist:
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
                self._frame_dirty = True
            if usb_changed:
                self._close_usb()
                self._last_usb_retry_ts = 0.0
                self._last_usb_push_ts = 0.0
        self._wake_event.set()
        self.render_once(force_usb=False)
        return updated

    def set_simulation(self, sim: SimulationState) -> SimulationState:
        with self._lock:
            self._simulation = sim
            self._frame_dirty = True
        self._wake_event.set()
        self.render_once(force_usb=False)
        return sim

    def ingest_tool_event(self, tool_id: ToolId, payload: dict[str, Any]) -> ToolStatus:
        with self._lock:
            collector = self._collectors[tool_id]
            updated = collector.ingest_event(payload)
            self._tools[tool_id] = updated
            self._frame_dirty = True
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
            diagnostics: dict[ToolId, CollectorDiagnostic] = {}
            for tid, status in tools.items():
                poll_err = self._poll_errors.get(tid.value)
                diagnostics[tid] = CollectorDiagnostic(
                    connection=status.connection,
                    source_mode=status.source_mode,
                    error_message=redact_secrets(status.error_message),
                    last_updated=status.last_updated,
                    poll_error=poll_err[0] if poll_err else None,
                    poll_error_at=poll_err[1] if poll_err else None,
                )
            return HealthResponse(
                transport=self._health,
                collectors=diagnostics,
                log_file=str(self._log_file) if self._log_file else None,
            )

    def get_latest_png(self) -> bytes:
        with self._lock:
            if self._latest_png is not None:
                return self._latest_png
            image, gen = self._latest_image, self._frame_gen
        data = _encode_image(image, "PNG", optimize=False)
        with self._lock:
            if self._frame_gen == gen:
                self._latest_png = data
        return data

    def get_latest_jpeg_and_fps(self) -> tuple[bytes, float]:
        with self._lock:
            fps = self._health.current_fps
            if self._latest_jpeg is not None:
                return self._latest_jpeg, fps
            image, gen = self._latest_image, self._frame_gen
            quality = self._profile.jpeg_quality
        data = _encode_image(image, "JPEG", quality=quality)
        with self._lock:
            if self._frame_gen == gen:
                self._latest_jpeg = data
        return data, fps

    def _poll_tool(self, tid: ToolId) -> None:
        status = self._collectors[tid].poll()
        with self._lock:
            self._tools[tid] = status
            prev_err = self._logged_status_errors.get(tid)
            self._logged_status_errors[tid] = status.error_message
            self._maybe_save_state_cache_locked()
        # Log collector-reported degradation only when the message changes.
        if status.error_message and status.error_message != prev_err:
            logger.warning(
                "%s %s: %s",
                tid.value,
                status.connection.value,
                redact_secrets(status.error_message),
            )
        elif prev_err and not status.error_message:
            logger.info("%s recovered (%s)", tid.value, status.connection.value)

    def _run_poll(self, key: str, poll: Callable[[], None]) -> None:
        """Run one poll, recording/logging unexpected exceptions only on transitions."""
        try:
            poll()
        except Exception as exc:
            msg = redact_secrets(truncate_text(f"{type(exc).__name__}: {exc}", 160)) or ""
            with self._lock:
                prev = self._poll_errors.get(key)
                self._poll_errors[key] = (msg, utc_now())
            if prev is None or prev[0] != msg:
                logger.warning("Poll %s failed: %s", key, msg, exc_info=True)
            else:
                logger.debug("Poll %s still failing: %s", key, msg)
            return
        with self._lock:
            recovered = self._poll_errors.pop(key, None) is not None
        if recovered:
            logger.info("Poll %s recovered", key)

    def _poll_telemetry(self) -> None:
        telem = self._telemetry_collector.poll()
        with self._lock:
            self._telemetry = telem

    def poll_collectors_once(self) -> None:
        """Poll all configured collectors once (fault-isolated per collector)."""
        for tid in self._collectors:
            self._run_poll(tid.value, lambda t=tid: self._poll_tool(t))
        if self._telemetry_collector is not None:
            self._run_poll("telemetry", self._poll_telemetry)
        with self._lock:
            self._maybe_save_state_cache_locked(force=True)

    def render_once(self, *, force_usb: bool = True) -> None:
        """Render a single 480x480 frame and dispatch to active transport(s).

        Only the state snapshot and result publication hold ``_lock``; drawing,
        hashing and USB I/O run outside it. PNG/JPEG encoding is deferred to the
        first consumer and skipped entirely while the frame is unchanged.
        """
        with self._render_lock:
            with self._lock:
                tools = self._effective_tools_locked()
                telemetry = self._telemetry
                profile = self._profile
                any_thinking = any(s.activity == ActivityState.thinking for s in tools.values())
                fps = float(profile.active_fps if any_thinking else profile.idle_fps)
                tick = self._anim_tick if any_thinking else 0
                if any_thinking:
                    self._anim_tick += 1
                forced = self._frame_dirty
                self._frame_dirty = False

            image = self._renderer.render(tools, telemetry, profile, anim_tick=tick)
            digest = hashlib.blake2b(image.tobytes(), digest_size=16).digest()
            changed = forced or digest != self._last_frame_digest
            self._last_frame_digest = digest

            with self._lock:
                if changed:
                    self._latest_image = image
                    self._frame_gen += 1
                    self._latest_png = None
                    self._latest_jpeg = None
                self._health = self._health.model_copy(update={"current_fps": fps})
                if profile.output_mode == OutputMode.trcc_coexist:
                    self._health = self._health.model_copy(
                        update={
                            "active_mode": OutputMode.trcc_coexist,
                            "connected": True,
                            "fallback_active": False,
                            "device_label": "Preview / TRCC Screen Cast",
                            "frames_sent": self._health.frames_sent + (1 if changed else 0),
                        }
                    )

            if profile.output_mode == OutputMode.direct_hardware and force_usb:
                self._dispatch_usb(image, profile, changed=changed)

    def _set_health(self, **updates: Any) -> None:
        with self._lock:
            self._health = self._health.model_copy(update=updates)

    def _dispatch_usb(
        self,
        image: Image.Image,
        profile: DashboardProfile,
        *,
        changed: bool,
    ) -> None:
        """Push a frame over USB. Caller must hold ``_render_lock`` (not ``_lock``)."""
        now_mono = time.monotonic()
        fallback = {
            "active_mode": OutputMode.trcc_coexist,
            "connected": True,
            "fallback_active": True,
            "device_label": "Preview / TRCC Screen Cast (USB fallback)",
        }
        if self._usb_transport is None:
            if now_mono - self._last_usb_retry_ts < 5.0:
                return
            self._last_usb_retry_ts = now_mono
            transport = self._usb_factory(profile)
            try:
                transport.open()
            except TransportUnavailableError as exc:
                self._set_health(**fallback, last_error=str(exc))
                return
            self._usb_transport = transport
            self._last_usb_push_ts = 0.0
            self._set_health(
                active_mode=OutputMode.direct_hardware,
                connected=True,
                fallback_active=False,
                device_label=getattr(
                    transport,
                    "device_label",
                    f"Thermalright {profile.usb_vid:04X}:{profile.usb_pid:04X}",
                ),
                last_error=None,
            )

        if not changed and (now_mono - self._last_usb_push_ts) < USB_KEEPALIVE_SEC:
            return

        try:
            self._usb_transport.send_frame(image, jpeg_quality=profile.jpeg_quality)
        except TransportUnavailableError as exc:
            self._close_usb()
            self._last_usb_retry_ts = now_mono
            self._set_health(**fallback, last_error=str(exc))
            return
        self._last_usb_push_ts = now_mono
        with self._lock:
            self._health = self._health.model_copy(
                update={
                    "active_mode": OutputMode.direct_hardware,
                    "connected": True,
                    "fallback_active": False,
                    "last_error": None,
                    "frames_sent": self._health.frames_sent + 1,
                }
            )

    def _close_usb(self) -> None:
        """Release the USB transport. Caller must hold ``_render_lock``."""
        if self._usb_transport is not None:
            try:
                self._usb_transport.close()
            except Exception:
                logger.debug("USB close failed", exc_info=True)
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

    def _poll_loop(self, name: str, poll: Callable[[], None], interval: float) -> None:
        while not self._stop_event.is_set():
            self._run_poll(name, poll)
            self._stop_event.wait(interval)

    def _render_loop(self) -> None:
        while not self._stop_event.is_set():
            # Clear before rendering so a wake requested mid-frame is not lost.
            self._wake_event.clear()
            try:
                self.render_once(force_usb=True)
            except Exception:
                logger.exception("Unexpected error in render loop")
            with self._lock:
                fps = self._health.current_fps
            self._wake_event.wait(timeout=1.0 / max(1.0, fps))
