"""CLI entrypoint for Statusbar (`statusbar`)."""

from __future__ import annotations

import argparse
import logging
import time
from pathlib import Path

import uvicorn

from statusbar.engine import StatusbarEngine
from statusbar.logging_setup import configure_logging, default_log_path
from statusbar.models import LayoutMode, OutputMode, ThemeMode, UsbFrameFormat
from statusbar.transports.preview_server import create_app

_LOCAL_HOSTS = frozenset({"127.0.0.1", "localhost", "::1"})


def _local_host(value: str) -> str:
    """argparse type: the server must never bind to a non-loopback interface."""
    host = value.strip().lower()
    if host not in _LOCAL_HOSTS:
        raise argparse.ArgumentTypeError(
            f"--host must be a loopback address ({', '.join(sorted(_LOCAL_HOSTS))}), got {value!r}"
        )
    return host


def _port(value: str) -> int:
    port = int(value)
    if not 1024 <= port <= 65535:
        raise argparse.ArgumentTypeError(f"--port must be between 1024 and 65535, got {port}")
    return port


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="statusbar",
        description="Thermalright Grand Vision 360 AI Usage Panel",
    )
    sub = parser.add_subparsers(dest="command")

    parser.add_argument(
        "--mode",
        choices=[m.value for m in OutputMode],
        default=None,
        help="Override output mode (trcc_coexist or direct_hardware)",
    )
    parser.add_argument(
        "--host",
        type=_local_host,
        default=None,
        help="Loopback bind host for this run only (default: profile, 127.0.0.1)",
    )
    parser.add_argument(
        "--port",
        type=_port,
        default=None,
        help="Localhost port (default: 18480)",
    )
    parser.add_argument(
        "--profile",
        type=Path,
        default=None,
        help="Custom path to profile.json",
    )
    parser.add_argument(
        "--preview-window",
        action="store_true",
        help="Open the borderless 480x480 desktop preview window",
    )
    parser.add_argument(
        "--log-level",
        choices=["DEBUG", "INFO", "WARNING", "ERROR"],
        type=str.upper,
        default=None,
        help="Log verbosity (default: INFO when serving, WARNING for one-shot commands)",
    )
    parser.add_argument(
        "--log-file",
        type=Path,
        default=None,
        help=r"Rotating log file when serving (default: %%LOCALAPPDATA%%\statusbar\logs)",
    )
    parser.add_argument(
        "--no-log-file",
        action="store_true",
        help="Disable file logging (console only)",
    )

    sub.add_parser(
        "install-hooks",
        help="Register non-blocking Claude Code, Cursor, and AGY hooks",
    )
    sub.add_parser(
        "uninstall-hooks",
        help="Remove Statusbar hooks from Claude Code, Cursor, and AGY",
    )
    sub.add_parser(
        "diagnose",
        help="Poll Claude Code, Cursor, and Antigravity once and print sanitized status summary",
    )
    sub.add_parser(
        "diagnose-agy",
        help="Probe local Antigravity Language Server and transcript logs (no CSRF printed)",
    )
    test_usb = sub.add_parser(
        "test-usb",
        help="Probe Thermalright USB LCD, print handshake PM/SUB, and send a 480x480 test frame",
    )
    test_usb.add_argument(
        "--fmt",
        choices=[f.value for f in UsbFrameFormat],
        default="jpeg",
        help="Frame pixel format to test (default: jpeg)",
    )
    test_usb.add_argument(
        "--vid",
        type=lambda x: int(x, 0),
        default=0x87AD,
        help="USB Vendor ID (default: 0x87AD)",
    )
    test_usb.add_argument(
        "--pid",
        type=lambda x: int(x, 0),
        default=0x70DB,
        help="USB Product ID (default: 0x70DB)",
    )
    test_usb.add_argument(
        "--duration",
        type=float,
        default=5.0,
        help="Seconds to stream animated test frames (default: 5.0)",
    )
    test_usb.add_argument(
        "--layout",
        choices=[m.value for m in LayoutMode],
        default=LayoutMode.terminal.value,
        help="Layout to render during test (default: terminal)",
    )
    test_usb.add_argument(
        "--theme",
        choices=[t.value for t in ThemeMode],
        default=ThemeMode.dark.value,
        help="Theme to render during test (default: dark)",
    )
    return parser


def _run_test_usb(
    *,
    vid: int,
    pid: int,
    fmt: str,
    duration: float = 5.0,
    layout: str = LayoutMode.terminal.value,
    theme: str = ThemeMode.dark.value,
) -> int:
    from statusbar.collectors.simulator import StateSimulator
    from statusbar.models import (
        DashboardProfile,
        SimulationPreset,
        SimulationState,
        SystemTelemetry,
        ToolId,
        ToolStatus,
    )
    from statusbar.renderer.canvas import CanvasRenderer
    from statusbar.transports.base import TransportUnavailableError
    from statusbar.transports.thermalright_usb import ThermalrightUSBTransport

    transport = ThermalrightUSBTransport(vid=vid, pid=pid, fmt=fmt)
    try:
        transport.open()
    except TransportUnavailableError as exc:
        print(f"ERROR: {exc}")
        return 1

    try:
        ep_out, ep_in = transport.endpoints
        resp = transport.handshake_response
        print(f"Connected: {transport.device_label}")
        print(f"Endpoints: OUT=0x{ep_out:02X}, IN=0x{ep_in:02X}")
        print(
            f"Handshake ({len(resp)} bytes): PM={transport.pm} SUB={transport.sub} "
            f"head={resp[:40].hex(' ')}"
        )

        sim = StateSimulator().apply(
            {tid: ToolStatus.default_for(tid) for tid in ToolId},
            SimulationState(enabled=True, preset=SimulationPreset.all_thinking),
        )
        profile = DashboardProfile(
            layout=LayoutMode(layout),
            theme=ThemeMode(theme),
            usb_format=UsbFrameFormat(fmt),
        )
        renderer = CanvasRenderer()
        telem = SystemTelemetry()

        deadline = time.monotonic() + max(0.0, duration)
        tick = 0
        frames_sent = 0
        while True:
            img = renderer.render(sim, telem, profile, anim_tick=tick)
            transport.send_frame(img, jpeg_quality=profile.jpeg_quality)
            frames_sent += 1
            tick += 1
            if time.monotonic() >= deadline:
                break
            time.sleep(0.1)

        print(
            f"Streamed {frames_sent} animated 480x480 frames ({fmt.upper()}) "
            f"over {max(0.0, duration):.1f}s."
        )
        return 0
    finally:
        transport.close()


def _run_diagnose_agy() -> int:
    from statusbar.collectors.antigravity import AntigravityCollector
    from statusbar.collectors.base import format_countdown
    from statusbar.collectors.local_insights import (
        format_compact_tokens,
        inspect_antigravity_transcript_usage,
    )

    collector = AntigravityCollector()
    status = collector.poll()
    tr = inspect_antigravity_transcript_usage()

    endpoint = collector.discovered_endpoint_url or "none"
    print(f"Endpoint: {endpoint}")
    print(f"Connection: {status.connection.value} (source={status.source_mode})")
    print(f"Model: {status.active_model or tr.get('active_model') or '--'}")
    if status.primary_quota:
        pq = status.primary_quota
        pct = f"{pq.used_percent:.1f}%" if pq.used_percent is not None else "--"
        rst = format_countdown(pq.resets_at) if pq.resets_at else "--"
        print(f"Primary Quota ({pq.label}): {pct} used (reset in {rst})")
    else:
        print("Primary Quota: --")

    if status.secondary_quota:
        sq = status.secondary_quota
        pct = f"{sq.used_percent:.1f}%" if sq.used_percent is not None else "--"
        print(f"Secondary ({sq.label}): {pct} ({sq.detail_text or '--'})")

    det = status.details
    ctx_pct = f"{det.context_used_percent:.1f}%" if det.context_used_percent is not None else "--"
    print(f"Context: {ctx_pct} ({det.context_tokens_text or '--'})")
    print(
        "Tokens: "
        f"session={format_compact_tokens(det.tokens_session)} | "
        f"today={format_compact_tokens(det.tokens_today)} | "
        f"month={format_compact_tokens(det.tokens_month)}"
    )
    if status.error_message:
        print(f"Error: {status.error_message}")
    return 0


def _run_diagnose_all() -> int:
    from statusbar.collectors.antigravity import AntigravityCollector
    from statusbar.collectors.base import format_countdown
    from statusbar.collectors.claude_code import ClaudeCodeCollector
    from statusbar.collectors.cursor import CursorCollector
    from statusbar.collectors.local_insights import format_compact_tokens

    collectors = [
        ("Claude Code", ClaudeCodeCollector()),
        ("Cursor", CursorCollector()),
        ("Antigravity", AntigravityCollector()),
    ]
    for title, collector in collectors:
        status = collector.poll()
        det = status.details
        pq = status.primary_quota
        sq = status.secondary_quota
        p_txt = (
            f"{pq.label}={pq.used_percent:.1f}%"
            if pq and pq.used_percent is not None
            else (f"{pq.label}=--" if pq else "--")
        )
        if pq and pq.resets_at:
            p_txt += f" ({format_countdown(pq.resets_at)})"
        s_txt = (
            f"{sq.label}={sq.used_percent:.1f}%"
            if sq and sq.used_percent is not None
            else (sq.detail_text if sq and sq.detail_text else "--")
        )
        ctx_txt = (
            f"{det.context_used_percent:.1f}% ({det.context_tokens_text or '--'})"
            if det.context_used_percent is not None
            else "--"
        )
        pwd_txt = f"{det.cwd_name or '--'} ({det.git_branch or '--'})"
        tok_txt = (
            f"{format_compact_tokens(det.tokens_session)}/"
            f"{format_compact_tokens(det.tokens_today)}d/"
            f"{format_compact_tokens(det.tokens_month)}m"
        )
        print(f"=== {title} ===")
        print(f"  Connection: {status.connection.value} (source={status.source_mode})")
        print(f"  Model: {status.active_model or '--'} | PWD: {pwd_txt}")
        print(f"  5H/Primary: {p_txt} | WK/Secondary: {s_txt}")
        print(f"  Context: {ctx_txt} | Tokens: {tok_txt}")
        if status.error_message:
            print(f"  Note: {status.error_message}")
    return 0


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)

    if args.command is not None:
        # One-shot commands: console only, quiet by default so their output stays readable.
        configure_logging(args.log_level or "WARNING", log_file=None)

    if args.command == "diagnose":
        return _run_diagnose_all()

    if args.command == "diagnose-agy":
        return _run_diagnose_agy()

    if args.command == "install-hooks":
        from statusbar.hooks.installer import install_all_hooks

        results = install_all_hooks()
        for name, path in results.items():
            print(f"Installed {name} hooks -> {path}")
        return 0

    if args.command == "uninstall-hooks":
        from statusbar.hooks.installer import uninstall_all_hooks

        results = uninstall_all_hooks()
        for name, path in results.items():
            print(f"Removed {name} hooks -> {path}")
        return 0

    if args.command == "test-usb":
        return _run_test_usb(
            vid=args.vid,
            pid=args.pid,
            fmt=args.fmt,
            duration=args.duration,
            layout=args.layout,
            theme=args.theme,
        )

    log_file = configure_logging(
        args.log_level or "INFO",
        log_file=None if args.no_log_file else (args.log_file or default_log_path()),
    )
    logger = logging.getLogger("statusbar")
    logger.info("Statusbar starting (log file: %s)", log_file or "disabled")

    engine = StatusbarEngine(profile_path=args.profile, log_file=log_file)
    patch: dict[str, object] = {}
    if args.mode is not None:
        patch["output_mode"] = args.mode
    if args.preview_window:
        patch["show_preview_window"] = True
    if patch:
        engine.update_profile(patch)

    profile = engine.get_profile()
    bind_host = args.host or profile.bind_host
    bind_port = args.port or profile.bind_port
    logger.info("Statusbar listening on http://%s:%d", bind_host, bind_port)
    app = create_app(engine)
    engine.start()
    try:
        uvicorn.run(
            app,
            host=bind_host,
            port=bind_port,
            log_level="warning",
        )
    finally:
        engine.stop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
