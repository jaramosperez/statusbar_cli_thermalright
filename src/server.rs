//! Localhost Control Studio: `/api/*`, the embedded web UI and the MJPEG/PNG preview.
//! Port of `statusbar.transports.preview_server` (FastAPI) to axum.

// Handlers return `Response` errors directly, as axum does.
#![allow(clippy::result_large_err)]

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::models::{EventPayload, SimulationState, ToolId};

const INDEX_HTML: &str = include_str!("statusbar/web/index.html");
const CANVAS_HTML: &str = include_str!("statusbar/web/canvas.html");
pub const LOCAL_HOSTNAMES: [&str; 3] = ["127.0.0.1", "localhost", "::1"];

/// Lowercase hostname of a `host[:port]` value (IPv6-aware), like `urlsplit().hostname`.
pub fn hostname(netloc: &str) -> Option<String> {
    let n = netloc.trim();
    let host = if let Some(rest) = n.strip_prefix('[') {
        rest.split(']').next()?
    } else {
        n.rsplit_once(':').map_or(n, |(h, _)| h)
    };
    (!host.is_empty()).then(|| host.to_lowercase())
}

fn plain(status: StatusCode, msg: &'static str) -> Response {
    (status, msg).into_response()
}

/// Reject requests not originating from this localhost origin:
/// - the Host header must name a local hostname (blocks DNS rebinding);
/// - state-changing requests carrying `Origin` must be same-origin (blocks CSRF, including
///   from other local ports). Requests without `Origin` (hooks, curl) are allowed:
///   browsers always send it on cross-origin writes.
pub fn check_local_only(
    allowed: &HashSet<String>,
    method: &Method,
    headers: &HeaderMap,
) -> Result<(), Response> {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !hostname(host).is_some_and(|h| allowed.contains(&h)) {
        return Err(plain(StatusCode::BAD_REQUEST, "Invalid host header"));
    }
    let safe = matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    if let (false, Some(origin)) = (safe, headers.get(header::ORIGIN)) {
        let origin = origin.to_str().unwrap_or("null");
        let same = origin
            .split_once("://")
            .filter(|(scheme, _)| matches!(scheme.to_lowercase().as_str(), "http" | "https"))
            .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(""))
            .is_some_and(|netloc| netloc.eq_ignore_ascii_case(host));
        if !same {
            return Err(plain(
                StatusCode::FORBIDDEN,
                "Cross-origin request rejected",
            ));
        }
    }
    Ok(())
}

async fn local_only(
    State(allowed): State<Arc<HashSet<String>>>,
    req: Request,
    next: Next,
) -> Response {
    match check_local_only(&allowed, req.method(), req.headers()) {
        Ok(()) => next.run(req).await,
        Err(resp) => resp,
    }
}

fn detail(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({"detail": msg.into()}))).into_response()
}

fn no_store(mut resp: Response) -> Response {
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

/// Run blocking engine work off the async workers.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f)
        .await
        .expect("engine task panicked")
}

async fn frame_png(State(engine): State<Engine>) -> Response {
    let png = blocking(move || engine.get_latest_png()).await;
    no_store(([(header::CONTENT_TYPE, "image/png")], png.as_ref().clone()).into_response())
}

async fn stream_mjpeg(State(engine): State<Engine>) -> Response {
    // The stream is dropped (and the loop ends) when the client disconnects.
    let stream = futures_util::stream::unfold(engine, |engine| async move {
        let e = engine.clone();
        let (jpeg, fps) = blocking(move || e.get_latest_jpeg_and_fps()).await;
        let mut part = Vec::with_capacity(jpeg.len() + 96);
        part.extend_from_slice(b"--frame\r\nContent-Type: image/jpeg\r\n");
        part.extend_from_slice(format!("Content-Length: {}\r\n\r\n", jpeg.len()).as_bytes());
        part.extend_from_slice(&jpeg);
        part.extend_from_slice(b"\r\n");
        tokio::time::sleep(Duration::from_secs_f64(1.0 / fps.max(1.0))).await;
        Some((Ok::<_, std::io::Error>(Bytes::from(part)), engine))
    });
    no_store(
        (
            [(
                header::CONTENT_TYPE,
                "multipart/x-mixed-replace; boundary=frame",
            )],
            Body::from_stream(stream),
        )
            .into_response(),
    )
}

fn parse_json<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, Response> {
    serde_json::from_slice(body)
        .map_err(|e| detail(StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))
}

async fn get_state(State(engine): State<Engine>) -> Response {
    Json(blocking(move || engine.get_state_snapshot()).await).into_response()
}

async fn get_profile(State(engine): State<Engine>) -> Response {
    Json(engine.get_profile()).into_response()
}

async fn patch_profile(State(engine): State<Engine>, body: Bytes) -> Response {
    let patch: Value = match parse_json(&body) {
        Ok(v) => v,
        Err(r) => return r,
    };
    match blocking(move || engine.update_profile(&patch)).await {
        Ok(p) => Json(p).into_response(),
        Err(e) => detail(StatusCode::UNPROCESSABLE_ENTITY, e.to_string()),
    }
}

async fn post_event(
    State(engine): State<Engine>,
    Path(tool): Path<String>,
    body: Bytes,
) -> Response {
    // Validate like the Python EventPayload model: unknown keys are dropped.
    let payload: EventPayload = match parse_json(&body) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Ok(tool_id) = tool.parse::<ToolId>() else {
        return detail(StatusCode::NOT_FOUND, format!("Unknown tool: {tool}"));
    };
    let value = serde_json::to_value(&payload).unwrap_or(Value::Null);
    engine.ingest_tool_event(tool_id, value);
    (
        StatusCode::ACCEPTED,
        Json(json!({"accepted": true, "tool": tool_id.as_str()})),
    )
        .into_response()
}

async fn post_simulate(State(engine): State<Engine>, body: Bytes) -> Response {
    let sim: SimulationState = match parse_json(&body) {
        Ok(s) => s,
        Err(r) => return r,
    };
    Json(blocking(move || engine.set_simulation(sim)).await).into_response()
}

async fn get_health(State(engine): State<Engine>) -> Response {
    Json(blocking(move || engine.get_health()).await).into_response()
}

/// Router with every route behind the local-only guard. `bind_host` joins the allowed
/// Host names, like Python's `LOCAL_HOSTNAMES | {profile.bind_host}`.
pub fn create_app(engine: Engine) -> Router {
    let mut allowed: HashSet<String> = LOCAL_HOSTNAMES.iter().map(|h| h.to_string()).collect();
    let bind = engine.get_profile().bind_host;
    allowed.insert(bind.trim_matches(['[', ']']).to_lowercase());
    Router::new()
        .route("/", get(|| async { Html(INDEX_HTML) }))
        .route("/canvas", get(|| async { Html(CANVAS_HTML) }))
        .route("/api/frame.png", get(frame_png))
        .route("/api/stream.mjpeg", get(stream_mjpeg))
        .route("/api/state", get(get_state))
        .route("/api/profile", get(get_profile).patch(patch_profile))
        .route("/api/events/{tool}", post(post_event))
        .route("/api/simulate", post(post_simulate))
        .route("/api/health", get(get_health))
        .with_state(engine)
        .layer(middleware::from_fn_with_state(
            Arc::new(allowed),
            local_only,
        ))
}

/// Resolve a loopback bind host to a socket address (`localhost` → 127.0.0.1).
pub fn bind_addr(host: &str, port: u16) -> SocketAddr {
    let ip = match host {
        "::1" => std::net::IpAddr::from(std::net::Ipv6Addr::LOCALHOST),
        _ => std::net::IpAddr::from(std::net::Ipv4Addr::LOCALHOST),
    };
    SocketAddr::new(ip, port)
}

/// Serve until `shutdown` resolves.
pub async fn serve(
    engine: Engine,
    addr: SocketAddr,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, create_app(engine))
        .with_graceful_shutdown(shutdown)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, HeaderValue::from_static(v));
        }
        h
    }

    #[test]
    fn local_only_guard() {
        let allowed: HashSet<String> = LOCAL_HOSTNAMES.iter().map(|h| h.to_string()).collect();
        let ok = |m: Method, h: &[(&'static str, &'static str)]| {
            check_local_only(&allowed, &m, &headers(h)).is_ok()
        };
        assert!(ok(Method::GET, &[("host", "127.0.0.1:18480")]));
        assert!(ok(Method::GET, &[("host", "[::1]:18480")]));
        assert!(ok(Method::GET, &[("host", "LocalHost")]));
        assert!(!ok(Method::GET, &[("host", "evil.com:18480")]));
        assert!(!ok(Method::GET, &[]));
        // Hooks and curl send no Origin.
        assert!(ok(Method::POST, &[("host", "127.0.0.1:18480")]));
        assert!(ok(
            Method::POST,
            &[
                ("host", "127.0.0.1:18480"),
                ("origin", "http://127.0.0.1:18480")
            ]
        ));
        assert!(!ok(
            Method::POST,
            &[
                ("host", "127.0.0.1:18480"),
                ("origin", "http://127.0.0.1:3000")
            ]
        ));
        assert!(!ok(
            Method::PATCH,
            &[("host", "127.0.0.1:18480"), ("origin", "null")]
        ));
        assert!(ok(
            Method::GET,
            &[("host", "127.0.0.1:18480"), ("origin", "http://evil.com")]
        ));
    }
}
