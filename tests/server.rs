//! End-to-end checks of the engine behind the real axum server, with fake collectors,
//! telemetry and USB transport (no network, no device).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use image::RgbImage;
use serde_json::{json, Value};
use statusbar::collectors::ToolCollector;
use statusbar::engine::{Engine, EngineConfig};
use statusbar::models::{
    ActivityState, AiAppId, AiAppStatus, ConnectionState, GithubActivity, NowPlaying, OutputMode,
    PlaybackState, SystemTelemetry, ToolId, ToolStatus,
};
use statusbar::usb::{FrameTransport, UsbTransportError};

struct FakeCollector {
    tool: ToolId,
    events: Arc<Mutex<Vec<Value>>>,
}

impl ToolCollector for FakeCollector {
    fn name(&self) -> ToolId {
        self.tool
    }
    fn poll(&mut self) -> ToolStatus {
        let mut s = ToolStatus::default_for(self.tool);
        s.connection = ConnectionState::Online;
        s.source_mode = "fake".into();
        s
    }
    fn ingest_event(&mut self, payload: &Value) -> ToolStatus {
        self.events.lock().unwrap().push(payload.clone());
        let mut s = ToolStatus::default_for(self.tool);
        s.connection = ConnectionState::Online;
        s.active_model = payload["active_model"].as_str().map(str::to_string);
        s
    }
    fn restore_cached_status(&mut self, _cached: &ToolStatus) {}
}

#[derive(Default)]
struct UsbLog {
    opened: usize,
    frames: usize,
    fail_next: bool,
}

struct FakeUsb(Arc<Mutex<UsbLog>>);

impl FrameTransport for FakeUsb {
    fn mode(&self) -> OutputMode {
        OutputMode::DirectHardware
    }
    fn device_label(&self) -> String {
        "Fake LCD".into()
    }
    fn open(&mut self) -> Result<(), UsbTransportError> {
        self.0.lock().unwrap().opened += 1;
        Ok(())
    }
    fn send_frame(&mut self, image: &RgbImage, _q: u8) -> Result<(), UsbTransportError> {
        assert_eq!(image.dimensions(), (480, 480));
        let mut log = self.0.lock().unwrap();
        if std::mem::take(&mut log.fail_next) {
            return Err(UsbTransportError::Unavailable("unplugged".into()));
        }
        log.frames += 1;
        Ok(())
    }
    fn close(&mut self) {}
}

struct Harness {
    engine: Engine,
    base: String,
    events: Arc<Mutex<Vec<Value>>>,
    usb: Arc<Mutex<UsbLog>>,
    usb_available: Arc<Mutex<bool>>,
    dir: tempfile::TempDir,
    _rt: tokio::runtime::Runtime,
}

fn harness() -> Harness {
    harness_with(None)
}

fn harness_with(github: Option<statusbar::collectors::github::GithubPoll>) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let usb = Arc::new(Mutex::new(UsbLog::default()));
    let usb_available = Arc::new(Mutex::new(false));
    let (u, avail) = (usb.clone(), usb_available.clone());
    let cfg = EngineConfig {
        profile_path: Some(dir.path().join("profile.json")),
        state_cache_path: Some(dir.path().join("state_cache.json")),
        restore_cache: false,
        collectors: [ToolId::ClaudeCode, ToolId::Cursor, ToolId::Antigravity]
            .into_iter()
            .map(|tool| {
                Box::new(FakeCollector {
                    tool,
                    events: events.clone(),
                }) as Box<dyn ToolCollector>
            })
            .collect(),
        telemetry: Some(Box::new(|| SystemTelemetry {
            available: true,
            cpu_percent: Some(12.5),
            ..Default::default()
        })),
        ai_apps: Some(Box::new(|| {
            vec![AiAppStatus {
                app: AiAppId::Codex,
                ..Default::default()
            }]
        })),
        media: Some(Box::new(|| {
            Some(NowPlaying {
                app: "Spotify".into(),
                title: "Track".into(),
                artist: None,
                state: PlaybackState::Playing,
                position_sec: Some(1.0),
                duration_sec: Some(2.0),
                sampled_at: chrono::Utc::now(),
                cover: Some(Arc::new(RgbImage::new(82, 82))),
            })
        })),
        github: github.or(Some(Box::new(|| {
            Some(GithubActivity {
                total: 3036,
                today: 6,
                streak_days: 3,
                levels: vec![1, 2],
                last_date: chrono::NaiveDate::from_ymd_opt(2026, 12, 5).unwrap(),
            })
        }))),
        usb_factory: Box::new(move |_| {
            if *avail.lock().unwrap() {
                Ok(Box::new(FakeUsb(u.clone())) as Box<dyn FrameTransport>)
            } else {
                Err("Thermalright 87AD:70DB not found".into())
            }
        }),
        fast_poll: Duration::from_secs(2),
        slow_poll: Duration::from_secs(30),
        log_file: None,
    };
    let engine = Engine::new(cfg);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let listener = rt
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
        .unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = statusbar::server::create_app(engine.clone());
    rt.spawn(async move { axum::serve(listener, app).await.unwrap() });
    Harness {
        engine,
        base,
        events,
        usb,
        usb_available,
        dir,
        _rt: rt,
    }
}

fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

#[test]
fn api_routes_match_the_python_server() {
    let h = harness();
    let c = client();
    let url = |p: &str| format!("{}{p}", h.base);

    let index = c.get(url("/")).send().unwrap();
    assert_eq!(index.status(), 200);
    assert!(index.text().unwrap().contains("<html"));
    assert!(c
        .get(url("/canvas"))
        .send()
        .unwrap()
        .text()
        .unwrap()
        .contains("<html"));

    let png = c.get(url("/api/frame.png")).send().unwrap();
    assert_eq!(png.headers()["content-type"], "image/png");
    assert_eq!(png.headers()["cache-control"], "no-store");
    let img = image::load_from_memory(&png.bytes().unwrap()).unwrap();
    assert_eq!((img.width(), img.height()), (480, 480));

    let state: Value = c.get(url("/api/state")).send().unwrap().json().unwrap();
    let tools = state["tools"].as_object().unwrap();
    assert_eq!(
        tools.keys().collect::<Vec<_>>(),
        ["claude_code", "cursor", "antigravity"]
    );
    assert_eq!(state["simulation"]["enabled"], false);

    // Hook events: 202, unknown keys dropped, all EventPayload fields present.
    let r = c
        .post(url("/api/events/cursor"))
        .json(&json!({"event": "thinking_start", "active_model": "gpt-5", "junk": 1}))
        .send()
        .unwrap();
    assert_eq!(r.status(), 202);
    assert_eq!(
        r.json::<Value>().unwrap(),
        json!({"accepted": true, "tool": "cursor"})
    );
    let ev = h.events.lock().unwrap()[0].clone();
    assert_eq!(ev["event"], "thinking_start");
    assert!(ev.get("junk").is_none());
    assert!(ev.get("csrf_token").is_some_and(Value::is_null));
    let state: Value = c.get(url("/api/state")).send().unwrap().json().unwrap();
    assert_eq!(state["tools"]["cursor"]["active_model"], "gpt-5");

    let r = c
        .post(url("/api/events/vscode"))
        .json(&json!({}))
        .send()
        .unwrap();
    assert_eq!(r.status(), 404);
    assert_eq!(r.json::<Value>().unwrap()["detail"], "Unknown tool: vscode");
    let r = c
        .post(url("/api/events/cursor"))
        .json(&json!({"primary_used_percent": "lots"}))
        .send()
        .unwrap();
    assert_eq!(r.status(), 422);

    // Profile: validated, persisted.
    let r = c
        .patch(url("/api/profile"))
        .json(&json!({"layout": "focus", "active_fps": 15}))
        .send()
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().unwrap()["layout"], "focus");
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(h.dir.path().join("profile.json")).unwrap())
            .unwrap();
    assert_eq!(saved["active_fps"], 15);
    let r = c
        .patch(url("/api/profile"))
        .json(&json!({"layout": "sideways"}))
        .send()
        .unwrap();
    assert_eq!(r.status(), 422);
    let profile: Value = c.get(url("/api/profile")).send().unwrap().json().unwrap();
    assert_eq!(profile["layout"], "focus");

    // Simulation overlay.
    let r = c
        .post(url("/api/simulate"))
        .json(&json!({"enabled": true, "preset": "all_thinking"}))
        .send()
        .unwrap();
    assert_eq!(r.status(), 200);
    let state: Value = c.get(url("/api/state")).send().unwrap().json().unwrap();
    assert_eq!(state["tools"]["claude_code"]["activity"], "thinking");
    assert_eq!(state["tools"]["claude_code"]["source_mode"], "simulated");

    let health: Value = c.get(url("/api/health")).send().unwrap().json().unwrap();
    assert_eq!(health["transport"]["active_mode"], "trcc_coexist");
    assert_eq!(health["transport"]["current_fps"], 15.0);
    assert!(health["collectors"]["antigravity"].is_object());

    // MJPEG: multipart frames.
    let mut stream = c.get(url("/api/stream.mjpeg")).send().unwrap();
    assert_eq!(
        stream.headers()["content-type"],
        "multipart/x-mixed-replace; boundary=frame"
    );
    let mut buf = vec![0u8; 64];
    std::io::Read::read_exact(&mut stream, &mut buf).unwrap();
    assert!(buf.starts_with(b"--frame\r\nContent-Type: image/jpeg\r\nContent-Length: "));
}

#[test]
fn ai_apps_reach_the_state_api_only_when_present() {
    let h = harness();
    let c = client();
    let state = || -> Value {
        c.get(format!("{}/api/state", h.base))
            .send()
            .unwrap()
            .json()
            .unwrap()
    };
    assert!(state().get("ai_apps").is_none());
    h.engine.poll_collectors_once();
    assert_eq!(state()["ai_apps"][0]["app"], "codex");
}

#[test]
fn now_playing_reaches_the_state_api_without_cover() {
    let h = harness();
    let c = client();
    let state = || -> Value {
        c.get(format!("{}/api/state", h.base))
            .send()
            .unwrap()
            .json()
            .unwrap()
    };
    h.engine.poll_collectors_once();
    assert!(state().get("now_playing").is_none(), "terminal layout");
    h.engine
        .update_profile(&json!({"layout": "dashboard"}))
        .unwrap();
    h.engine.poll_collectors_once();
    let np = state()["now_playing"].clone();
    assert_eq!(np["title"], "Track");
    assert!(np.get("cover").is_none());
    assert_eq!(
        c.get(format!("{}/api/frame.png", h.base))
            .send()
            .unwrap()
            .status(),
        200
    );
}

#[test]
fn github_reaches_the_state_api() {
    let h = harness();
    h.engine
        .update_profile(&json!({"layout": "dashboard"}))
        .unwrap();
    h.engine.poll_collectors_once();
    let state: Value = client()
        .get(format!("{}/api/state", h.base))
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(state["github"]["total"], 3036);
}

#[test]
fn local_only_guard_rejects_rebinding_and_csrf() {
    let h = harness();
    let c = client();
    let r = c
        .get(format!("{}/api/state", h.base))
        .header("host", "evil.example:18480")
        .send()
        .unwrap();
    assert_eq!(r.status(), 400);
    let r = c
        .post(format!("{}/api/simulate", h.base))
        .header("origin", "http://127.0.0.1:1")
        .json(&json!({"enabled": true}))
        .send()
        .unwrap();
    assert_eq!(r.status(), 403);
    let state = h.engine.get_state_snapshot();
    assert!(!state.simulation.enabled);
}

#[test]
fn usb_output_falls_back_and_recovers() {
    let h = harness();
    h.engine
        .update_profile(&json!({"output_mode": "direct_hardware"}))
        .unwrap();

    // No device: TRCC fallback, retried at most every 5 s.
    h.engine.render_once(true);
    let t = h.engine.get_health().transport;
    assert!(t.fallback_active);
    assert_eq!(t.active_mode, OutputMode::TrccCoexist);
    assert_eq!(
        t.last_error.as_deref(),
        Some("Thermalright 87AD:70DB not found")
    );

    // Device appears; changing the USB settings resets the retry timer.
    *h.usb_available.lock().unwrap() = true;
    h.engine
        .update_profile(&json!({"usb_format": "rgb565"}))
        .unwrap();
    h.engine.render_once(true);
    let t = h.engine.get_health().transport;
    assert_eq!(t.active_mode, OutputMode::DirectHardware);
    assert_eq!(t.device_label, "Fake LCD");
    assert!(!t.fallback_active);
    assert_eq!(h.usb.lock().unwrap().frames, 1);

    // Unchanged frame within the 0.8 s keepalive: not resent.
    h.engine.render_once(true);
    assert_eq!(h.usb.lock().unwrap().frames, 1);

    // Write failure: fallback with the error, then reopen after the retry window.
    h.engine.set_simulation(
        serde_json::from_value(json!({"enabled": true, "preset": "all_thinking"})).unwrap(),
    );
    h.usb.lock().unwrap().fail_next = true;
    h.engine.render_once(true);
    let t = h.engine.get_health().transport;
    assert!(t.fallback_active);
    assert!(t.last_error.unwrap().contains("unplugged"));
    assert_eq!(h.usb.lock().unwrap().opened, 1);
}

#[test]
fn background_loops_poll_and_stop() {
    let h = harness();
    h.engine.start();
    std::thread::sleep(Duration::from_millis(400));
    let state = h.engine.get_state_snapshot();
    assert!(state
        .tools
        .values()
        .all(|s| s.source_mode == "fake" && s.connection == ConnectionState::Online));
    assert_eq!(state.telemetry.cpu_percent, Some(12.5));

    // Events go through the per-tool worker, in order.
    for model in ["a", "b", "c"] {
        h.engine
            .ingest_tool_event(ToolId::ClaudeCode, json!({"active_model": model}));
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        h.engine.get_state_snapshot().tools[&ToolId::ClaudeCode]
            .active_model
            .as_deref(),
        Some("c")
    );
    assert_eq!(
        h.engine.get_state_snapshot().tools[&ToolId::ClaudeCode].activity,
        ActivityState::Idle
    );
    let started = std::time::Instant::now();
    h.engine.stop();
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn github_runs_on_its_own_thread() {
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let s2 = seen.clone();
    let h = harness_with(Some(Box::new(move || {
        let name = std::thread::current().name().unwrap_or("").to_string();
        s2.lock().unwrap().push(name);
        None
    })));
    h.engine
        .update_profile(&json!({"layout": "dashboard"}))
        .unwrap();
    h.engine.start();
    std::thread::sleep(Duration::from_millis(400));
    h.engine.stop();
    let names = seen.lock().unwrap().clone();
    assert!(!names.is_empty());
    assert!(names.iter().all(|n| n == "poll-github"), "{names:?}");
}
