"""Contract tests for the localhost Control Studio & 480x480 preview API."""

from __future__ import annotations

import io
from pathlib import Path

from fastapi.testclient import TestClient
from PIL import Image

from statusbar.engine import StatusbarEngine
from statusbar.transports.preview_server import create_app


def test_local_api_canvas_frame_state_profile_and_health(tmp_path: Path) -> None:
    engine = StatusbarEngine(profile_path=tmp_path / "profile.json")
    client = TestClient(create_app(engine), base_url="http://127.0.0.1:18480")

    canvas = client.get("/canvas")
    assert canvas.status_code == 200
    assert "480" in canvas.text

    studio = client.get("/")
    assert studio.status_code == 200
    assert "Thermalright Grand Vision 360 Studio" in studio.text

    sim_on = client.post("/api/simulate", json={"enabled": True, "preset": "all_thinking"})
    assert sim_on.status_code == 200
    assert sim_on.json()["enabled"] is True
    assert client.get("/api/state").json()["tools"]["cursor"]["activity"] == "thinking"

    sim_off = client.post("/api/simulate", json={"enabled": False, "preset": "none"})
    assert sim_off.status_code == 200

    frame = client.get("/api/frame.png")
    assert frame.status_code == 200
    assert frame.headers["content-type"] == "image/png"
    img = Image.open(io.BytesIO(frame.content))
    assert img.size == (480, 480)

    state = client.get("/api/state")
    assert state.status_code == 200
    body = state.json()
    assert set(body["tools"].keys()) == {"claude_code", "cursor", "antigravity"}

    profile = client.get("/api/profile")
    assert profile.status_code == 200
    assert profile.json()["layout"] == "terminal"
    assert profile.json()["theme"] == "dark"

    patched = client.patch("/api/profile", json={"theme": "white", "show_reset_timers": False})
    assert patched.status_code == 200
    assert patched.json()["theme"] == "white"
    assert patched.json()["show_reset_timers"] is False

    invalid = client.patch("/api/profile", json={"bind_host": "0.0.0.0"})
    assert invalid.status_code == 422

    health = client.get("/api/health")
    assert health.status_code == 200
    assert health.json()["transport"]["active_mode"] == "trcc_coexist"
    assert "log_file" in health.json()
    for diag in health.json()["collectors"].values():
        assert {"connection", "source_mode", "error_message", "last_updated", "poll_error"} <= set(
            diag
        )

    ev = client.post(
        "/api/events/claude_code",
        json={"event": "thinking_start", "active_model": "Claude Opus"},
    )
    assert ev.status_code == 202
    assert ev.json() == {"accepted": True, "tool": "claude_code"}
    engine.render_once(force_usb=False)
    assert client.get("/api/state").json()["tools"]["claude_code"]["activity"] == "thinking"
    assert client.get("/api/health").json()["transport"]["current_fps"] == 12.0

    unknown = client.post("/api/events/not_a_tool", json={"event": "thinking_start"})
    assert unknown.status_code == 404
