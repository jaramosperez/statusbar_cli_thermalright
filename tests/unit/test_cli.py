"""CLI argument validation."""

from __future__ import annotations

import pytest

from statusbar.__main__ import build_parser


@pytest.mark.parametrize("host", ["127.0.0.1", "localhost", "LOCALHOST", "::1"])
def test_host_accepts_loopback(host: str) -> None:
    assert build_parser().parse_args(["--host", host]).host == host.lower()


@pytest.mark.parametrize("host", ["0.0.0.0", "192.168.1.10", "::", "example.com"])
def test_host_rejects_non_loopback(host: str) -> None:
    with pytest.raises(SystemExit):
        build_parser().parse_args(["--host", host])


@pytest.mark.parametrize(
    ("port", "ok"), [("18480", True), ("1024", True), ("80", False), ("70000", False)]
)
def test_port_range(port: str, ok: bool) -> None:
    if ok:
        assert build_parser().parse_args(["--port", port]).port == int(port)
    else:
        with pytest.raises(SystemExit):
            build_parser().parse_args(["--port", port])


def test_log_level_is_case_insensitive() -> None:
    assert build_parser().parse_args(["--log-level", "debug"]).log_level == "DEBUG"
