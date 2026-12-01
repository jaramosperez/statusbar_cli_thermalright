"""Localhost FastAPI Control Studio & 480x480 MJPEG/PNG preview server."""

from __future__ import annotations

import asyncio
from collections.abc import Iterable
from pathlib import Path
from typing import TYPE_CHECKING, Annotated, Any
from urllib.parse import urlsplit

from fastapi import Body, FastAPI, HTTPException, Request, Response
from fastapi.responses import HTMLResponse, PlainTextResponse, StreamingResponse
from starlette.types import ASGIApp, Receive, Scope, Send

from statusbar.models import EventPayload, SimulationState, ToolId

if TYPE_CHECKING:
    from statusbar.engine import StatusbarEngine

WEB_DIR = Path(__file__).resolve().parent.parent / "web"

_FALLBACK_INDEX = """<!DOCTYPE html>
<html lang="en">
<head><meta charset="utf-8"><title>Statusbar Control Studio</title></head>
<body>
  <h1>Statusbar 480x480</h1>
  <p>Live canvas: <a href="/canvas">/canvas</a></p>
</body>
</html>"""


LOCAL_HOSTNAMES = frozenset({"127.0.0.1", "localhost", "::1"})
_SAFE_METHODS = frozenset({"GET", "HEAD", "OPTIONS"})


def _hostname(netloc: str) -> str | None:
    """Return the lowercase hostname of a ``host[:port]`` value (IPv6-aware)."""
    try:
        return urlsplit(f"//{netloc}").hostname
    except ValueError:
        return None


class LocalOnlyMiddleware:
    """Reject requests that did not originate from this localhost origin.

    - Host header must name a local hostname. Blocks DNS rebinding, where an
      attacker domain resolves to 127.0.0.1 but the browser keeps its Host.
    - State-changing requests carrying an ``Origin`` must be same-origin
      (exact scheme/host/port). Blocks cross-site form/fetch CSRF, including
      from other local ports. Requests without ``Origin`` (hook scripts using
      urllib, curl) are allowed: browsers always send it on cross-origin writes.
    """

    def __init__(self, app: ASGIApp, allowed_hosts: Iterable[str] = LOCAL_HOSTNAMES) -> None:
        self.app = app
        self.allowed_hosts = frozenset(h.lower().strip("[]") for h in allowed_hosts)

    async def __call__(self, scope: Scope, receive: Receive, send: Send) -> None:
        if scope["type"] not in {"http", "websocket"}:
            await self.app(scope, receive, send)
            return
        headers = {k.decode("latin-1"): v.decode("latin-1") for k, v in scope["headers"]}
        host = headers.get("host", "")
        if _hostname(host) not in self.allowed_hosts:
            await PlainTextResponse("Invalid host header", status_code=400)(scope, receive, send)
            return
        method = scope.get("method", "GET").upper()
        origin = headers.get("origin")
        if origin is not None and method not in _SAFE_METHODS:
            parts = urlsplit(origin) if origin != "null" else None
            same_origin = (
                parts is not None
                and parts.scheme in {"http", "https"}
                and parts.netloc.lower() == host.lower()
            )
            if not same_origin:
                await PlainTextResponse("Cross-origin request rejected", status_code=403)(
                    scope, receive, send
                )
                return
        await self.app(scope, receive, send)


def create_app(engine: StatusbarEngine) -> FastAPI:
    """Create the localhost FastAPI app backed by StatusbarEngine."""
    app = FastAPI(title="Statusbar Local Control Studio", docs_url=None, redoc_url=None)
    app.add_middleware(
        LocalOnlyMiddleware,
        allowed_hosts=LOCAL_HOSTNAMES | {engine.get_profile().bind_host},
    )

    @app.get("/", response_class=HTMLResponse)
    def get_index() -> HTMLResponse:
        index_path = WEB_DIR / "index.html"
        if index_path.is_file():
            return HTMLResponse(index_path.read_text(encoding="utf-8"))
        return HTMLResponse(_FALLBACK_INDEX)

    @app.get("/canvas", response_class=HTMLResponse)
    def get_canvas() -> HTMLResponse:
        canvas_path = WEB_DIR / "canvas.html"
        return HTMLResponse(canvas_path.read_text(encoding="utf-8"))

    @app.get("/api/frame.png")
    def get_frame_png() -> Response:
        png_bytes = engine.get_latest_png()
        return Response(
            content=png_bytes,
            media_type="image/png",
            headers={"Cache-Control": "no-store"},
        )

    @app.get("/api/stream.mjpeg")
    async def stream_mjpeg(request: Request) -> StreamingResponse:
        async def frame_generator():
            while True:
                if await request.is_disconnected():
                    break
                jpeg_bytes, fps = engine.get_latest_jpeg_and_fps()
                yield (
                    b"--frame\r\n"
                    b"Content-Type: image/jpeg\r\n"
                    + f"Content-Length: {len(jpeg_bytes)}\r\n\r\n".encode("ascii")
                    + jpeg_bytes
                    + b"\r\n"
                )
                delay = 1.0 / max(1.0, fps)
                await asyncio.sleep(delay)

        return StreamingResponse(
            frame_generator(),
            media_type="multipart/x-mixed-replace; boundary=frame",
            headers={"Cache-Control": "no-store"},
        )

    @app.get("/api/state")
    def get_state() -> dict[str, Any]:
        return engine.get_state_snapshot().model_dump(mode="json")

    @app.get("/api/profile")
    def get_profile() -> dict[str, Any]:
        return engine.get_profile().model_dump(mode="json")

    @app.patch("/api/profile")
    def patch_profile(patch: Annotated[dict[str, Any], Body(...)]) -> dict[str, Any]:
        try:
            updated = engine.update_profile(patch)
            return updated.model_dump(mode="json")
        except Exception as exc:
            raise HTTPException(status_code=422, detail=str(exc)) from exc

    @app.post("/api/events/{tool}", status_code=202)
    def post_event(
        tool: str,
        payload: Annotated[EventPayload, Body(...)],
    ) -> dict[str, Any]:
        try:
            tool_id = ToolId(tool)
        except ValueError as exc:
            raise HTTPException(status_code=404, detail=f"Unknown tool: {tool}") from exc
        engine.ingest_tool_event(tool_id, payload.model_dump(mode="python"))
        return {"accepted": True, "tool": tool_id.value}

    @app.post("/api/simulate")
    def post_simulate(sim: Annotated[SimulationState, Body(...)]) -> dict[str, Any]:
        updated = engine.set_simulation(sim)
        return updated.model_dump(mode="json")

    @app.get("/api/health")
    def get_health() -> dict[str, Any]:
        return engine.get_health().model_dump(mode="json")

    return app
