"""Security contract for the localhost API: DNS rebinding and cross-site request defenses."""

from __future__ import annotations

from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from statusbar.collectors.antigravity import AntigravityCollector
from statusbar.engine import StatusbarEngine
from statusbar.transports.preview_server import create_app

LOCAL = "http://127.0.0.1:18480"


@pytest.fixture()
def app(tmp_path: Path):
    engine = StatusbarEngine(profile_path=tmp_path / "profile.json")
    yield create_app(engine)
    engine.stop()


@pytest.mark.parametrize("base", [LOCAL, "http://localhost:18480", "http://[::1]:18480"])
def test_local_hosts_are_accepted(app, base: str) -> None:
    client = TestClient(app, base_url=base)
    assert client.get("/api/health").status_code == 200


@pytest.mark.parametrize("base", ["http://evil.example", "http://attacker.test:18480"])
def test_rebinding_host_header_is_rejected(app, base: str) -> None:
    # DNS rebinding: attacker domain resolves to 127.0.0.1 but Host header keeps its name.
    client = TestClient(app, base_url=base)
    assert client.get("/api/state").status_code == 400
    assert client.patch("/api/profile", json={"theme": "dark"}).status_code == 400


def test_cross_origin_writes_are_rejected(app) -> None:
    client = TestClient(app, base_url=LOCAL)
    evil = {"Origin": "https://evil.example"}
    assert (
        client.post(
            "/api/events/claude_code", json={"event": "thinking_start"}, headers=evil
        ).status_code
        == 403
    )
    assert client.patch("/api/profile", json={"theme": "dark"}, headers=evil).status_code == 403
    assert client.post("/api/simulate", json={"enabled": True}, headers=evil).status_code == 403
    # Another local port (e.g. some other dev server) is a different origin too.
    other_port = {"Origin": "http://127.0.0.1:3000"}
    assert (
        client.post("/api/simulate", json={"enabled": True}, headers=other_port).status_code == 403
    )
    # Opaque origin from sandboxed iframes / file://
    assert (
        client.post("/api/simulate", json={"enabled": True}, headers={"Origin": "null"}).status_code
        == 403
    )


def test_same_origin_and_originless_writes_are_allowed(app) -> None:
    client = TestClient(app, base_url=LOCAL)
    # Control Studio (same origin) sends Origin on fetch POST/PATCH.
    assert (
        client.post("/api/simulate", json={"enabled": False}, headers={"Origin": LOCAL}).status_code
        == 200
    )
    # Hook scripts use urllib and send no Origin header.
    assert (
        client.post("/api/events/claude_code", json={"event": "thinking_start"}).status_code == 202
    )


def test_text_plain_json_body_is_not_accepted(app) -> None:
    # A cross-site <form enctype="text/plain"> needs no CORS preflight; it must not be parsed.
    client = TestClient(app, base_url=LOCAL)
    resp = client.post(
        "/api/events/claude_code",
        content=b'{"event": "thinking_start"}',
        headers={"Content-Type": "text/plain"},
    )
    assert resp.status_code in {415, 422}


def test_antigravity_ignores_non_local_ls_address() -> None:
    coll = AntigravityCollector(
        ls_address="http://evil.example:4443",
        csrf_token="secret-csrf",
        discovery_fn=lambda: None,
    )
    assert coll.discovered_endpoint_url is None
    assert coll._resolve_endpoint() is None


def test_antigravity_keeps_local_ls_address() -> None:
    coll = AntigravityCollector(
        ls_address="127.0.0.1:52011", csrf_token="secret-csrf", discovery_fn=lambda: None
    )
    assert coll.discovered_endpoint_url == "http://127.0.0.1:52011"
    assert coll._resolve_endpoint() == ("http://127.0.0.1:52011", "secret-csrf")
