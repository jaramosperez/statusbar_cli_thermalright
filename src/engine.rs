//! Central engine: per-source polling threads, thinking watchdog, simulation overlay,
//! adaptive-FPS rendering and USB output with fallback. Port of `statusbar.engine`.
//!
//! Locking: `render` serializes rendering and owns the USB transport; `state` guards the
//! shared snapshot and is only held briefly. When both are needed, `render` is taken
//! first. Drawing, frame comparison, encoding and USB I/O run outside `state`, so API
//! reads never wait on a frame. Each collector has its own mutex; hook events are applied
//! in order by one worker thread per tool, so an HTTP handler never waits on a slow poll.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, RgbImage};
use serde_json::Value;

use crate::collectors::ai_apps::{AiAppsCollector, AiAppsPoll};
use crate::collectors::antigravity::AntigravityCollector;
use crate::collectors::claude::ClaudeCodeCollector;
use crate::collectors::cursor::CursorCollector;
use crate::collectors::github::{GithubCollector, GithubPoll};
use crate::collectors::media::{MediaCollector, MediaPoll};
use crate::collectors::simulator::StateSimulator;
use crate::collectors::telemetry::SystemTelemetryCollector;
use crate::collectors::ToolCollector;
use crate::config::{
    default_state_cache_path, load_cached_tools, load_profile, redact_opt, redact_secrets,
    save_cached_tools, update_profile,
};
use crate::models::{
    apply_thinking_watchdog, truncate_text, ActivityState, AiAppStatus, CollectorDiagnostic,
    DashboardProfile, GithubActivity, HealthResponse, LayoutMode, NowPlaying, OutputMode,
    SimulationState, StateSnapshot, SystemTelemetry, ToolId, ToolStatus, TransportHealth,
    ValidationError,
};
use crate::preview_window::PreviewWindow;
use crate::renderer::CanvasRenderer;
use crate::usb::{FrameTransport, ThermalrightUsbTransport};

pub const USB_KEEPALIVE: Duration = Duration::from_millis(800);
pub const USB_RETRY: Duration = Duration::from_secs(5);
pub const FAST_POLL: Duration = Duration::from_secs(2);
pub const SLOW_POLL: Duration = Duration::from_secs(30);
const CACHE_SAVE_EVERY: Duration = Duration::from_secs(10);
const PREVIEW_LABEL: &str = "Preview / TRCC Screen Cast";

pub type TelemetryPoll = Box<dyn FnMut() -> SystemTelemetry + Send>;
pub type UsbFactory =
    Box<dyn Fn(&DashboardProfile) -> Result<Box<dyn FrameTransport>, String> + Send + Sync>;

/// Everything the engine is built from; tests replace the defaults.
pub struct EngineConfig {
    pub profile_path: Option<PathBuf>,
    pub state_cache_path: Option<PathBuf>,
    /// Restore tool snapshots from the state cache on start.
    pub restore_cache: bool,
    pub collectors: Vec<Box<dyn ToolCollector>>,
    pub telemetry: Option<TelemetryPoll>,
    /// OpenCode, Codex and Grok, polled with the telemetry.
    pub ai_apps: Option<AiAppsPoll>,
    /// Windows media sessions, polled with the telemetry while the layout is dashboard.
    pub media: Option<MediaPoll>,
    /// GitHub calendar (cached 30 min inside), polled with media while the layout is dashboard.
    pub github: Option<GithubPoll>,
    pub usb_factory: UsbFactory,
    pub fast_poll: Duration,
    pub slow_poll: Duration,
    pub log_file: Option<PathBuf>,
}

impl EngineConfig {
    /// Real collectors, telemetry and USB transport.
    pub fn production(profile_path: Option<PathBuf>, log_file: Option<PathBuf>) -> Self {
        let mut telemetry = SystemTelemetryCollector::default();
        Self {
            profile_path,
            state_cache_path: None,
            restore_cache: true,
            collectors: vec![
                Box::new(ClaudeCodeCollector::default()),
                Box::new(CursorCollector::default()),
                Box::new(AntigravityCollector::default()),
            ],
            telemetry: Some(Box::new(move || telemetry.poll())),
            ai_apps: {
                let mut apps = AiAppsCollector::default();
                Some(Box::new(move || apps.poll(Utc::now())))
            },
            media: {
                let mut media = MediaCollector::default();
                Some(Box::new(move || media.poll(Utc::now())))
            },
            github: {
                let mut github = GithubCollector::default();
                Some(Box::new(move || github.poll(Instant::now())))
            },
            usb_factory: Box::new(|p: &DashboardProfile| {
                ThermalrightUsbTransport::new(p.usb_vid, p.usb_pid, p.usb_format)
                    .map(|t| Box::new(t) as Box<dyn FrameTransport>)
                    .map_err(|e| e.to_string())
            }),
            fast_poll: FAST_POLL,
            slow_poll: SLOW_POLL,
            log_file,
        }
    }
}

struct Shared {
    profile: DashboardProfile,
    tools: BTreeMap<ToolId, ToolStatus>,
    telemetry: SystemTelemetry,
    ai_apps: Vec<AiAppStatus>,
    now_playing: Option<NowPlaying>,
    github: Option<GithubActivity>,
    simulation: SimulationState,
    health: TransportHealth,
    poll_errors: BTreeMap<String, (String, DateTime<Utc>)>,
    logged_status_errors: BTreeMap<ToolId, Option<String>>,
    last_cache_save: Option<Instant>,
    anim_tick: u64,
    frame_dirty: bool,
    latest_image: Arc<RgbImage>,
    frame_gen: u64,
    latest_png: Option<Arc<Vec<u8>>>,
    latest_jpeg: Option<Arc<Vec<u8>>>,
}

struct RenderState {
    renderer: CanvasRenderer,
    usb: Option<Box<dyn FrameTransport>>,
    last_frame: Option<Arc<RgbImage>>,
    last_usb_retry: Option<Instant>,
    last_usb_push: Option<Instant>,
}

/// Stop flag + wake flag sharing one condvar.
#[derive(Default)]
struct Signals {
    stop: bool,
    wake: bool,
}

struct Inner {
    state: Mutex<Shared>,
    render: Mutex<RenderState>,
    collectors: BTreeMap<ToolId, Mutex<Box<dyn ToolCollector>>>,
    telemetry: Option<Mutex<TelemetryPoll>>,
    ai_apps: Option<Mutex<AiAppsPoll>>,
    media: Option<Mutex<MediaPoll>>,
    github: Option<Mutex<GithubPoll>>,
    usb_factory: UsbFactory,
    simulator: StateSimulator,
    profile_path: Option<PathBuf>,
    state_cache_path: PathBuf,
    log_file: Option<PathBuf>,
    fast_poll: Duration,
    slow_poll: Duration,
    signals: Mutex<Signals>,
    cond: Condvar,
    event_tx: Mutex<BTreeMap<ToolId, Sender<Value>>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    preview: Mutex<Option<PreviewWindow>>,
}

/// Cheaply clonable handle shared by the HTTP server and background threads.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn trcc_health(h: &mut TransportHealth, label: &str, fallback: bool) {
    h.active_mode = OutputMode::TrccCoexist;
    h.connected = true;
    h.fallback_active = fallback;
    h.device_label = label.to_string();
}

pub fn encode_png(image: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = image.write_to(&mut Cursor::new(&mut out), ImageFormat::Png);
    out
}

pub fn encode_jpeg(image: &RgbImage, quality: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = JpegEncoder::new_with_quality(&mut out, quality).encode_image(image);
    out
}

impl Engine {
    pub fn new(cfg: EngineConfig) -> Self {
        let profile = load_profile(cfg.profile_path.as_deref());
        let state_cache_path = cfg
            .state_cache_path
            .clone()
            .unwrap_or_else(|| default_state_cache_path(cfg.profile_path.as_deref()));

        let mut tools: BTreeMap<ToolId, ToolStatus> =
            [ToolId::ClaudeCode, ToolId::Cursor, ToolId::Antigravity]
                .into_iter()
                .map(|t| (t, ToolStatus::default_for(t)))
                .collect();
        let mut collectors = BTreeMap::new();
        let cached = if cfg.restore_cache {
            load_cached_tools(Some(&state_cache_path))
        } else {
            BTreeMap::new()
        };
        for mut c in cfg.collectors {
            let tid = c.name();
            if let Some(st) = cached.get(&tid) {
                c.restore_cached_status(st);
            }
            collectors.insert(tid, Mutex::new(c));
        }
        for (tid, st) in cached {
            tools.insert(tid, st);
        }

        let health = TransportHealth {
            requested_mode: profile.output_mode,
            current_fps: f64::from(profile.idle_fps),
            ..TransportHealth::default()
        };
        let inner = Inner {
            state: Mutex::new(Shared {
                profile,
                tools,
                telemetry: SystemTelemetry::default(),
                ai_apps: Vec::new(),
                now_playing: None,
                github: None,
                simulation: SimulationState::default(),
                health,
                poll_errors: BTreeMap::new(),
                logged_status_errors: BTreeMap::new(),
                last_cache_save: None,
                anim_tick: 0,
                frame_dirty: true,
                latest_image: Arc::new(RgbImage::from_pixel(480, 480, image::Rgb([242, 245, 250]))),
                frame_gen: 0,
                latest_png: None,
                latest_jpeg: None,
            }),
            render: Mutex::new(RenderState {
                renderer: CanvasRenderer::new(),
                usb: None,
                last_frame: None,
                last_usb_retry: None,
                last_usb_push: None,
            }),
            collectors,
            telemetry: cfg.telemetry.map(Mutex::new),
            ai_apps: cfg.ai_apps.map(Mutex::new),
            media: cfg.media.map(Mutex::new),
            github: cfg.github.map(Mutex::new),
            usb_factory: cfg.usb_factory,
            simulator: StateSimulator,
            profile_path: cfg.profile_path,
            state_cache_path,
            log_file: cfg.log_file,
            fast_poll: cfg.fast_poll,
            slow_poll: cfg.slow_poll,
            signals: Mutex::new(Signals::default()),
            cond: Condvar::new(),
            event_tx: Mutex::new(BTreeMap::new()),
            threads: Mutex::new(Vec::new()),
            preview: Mutex::new(None),
        };
        let engine = Self {
            inner: Arc::new(inner),
        };
        // Initial synchronous render so /api/frame.png is ready immediately.
        engine.render_once(false);
        engine
    }

    // ---- lifecycle -------------------------------------------------------------------

    /// Start the per-source poll loops, the hook event workers and the render loop.
    pub fn start(&self) {
        let mut threads = lock(&self.inner.threads);
        if !threads.is_empty() {
            return;
        }
        lock(&self.inner.signals).stop = false;
        self.sync_preview_window();
        let spawn = |name: String, f: Box<dyn FnOnce() + Send>| {
            std::thread::Builder::new()
                .name(name)
                .spawn(f)
                .expect("spawn engine thread")
        };
        // One thread per source so a slow network poll never stalls the fast local ones.
        for &tid in self.inner.collectors.keys() {
            let interval = if tid == ToolId::Antigravity {
                self.inner.fast_poll
            } else {
                self.inner.slow_poll
            };
            let me = self.clone();
            threads.push(spawn(
                format!("poll-{}", tid.as_str()),
                Box::new(move || me.poll_loop(tid.as_str(), interval, || me.poll_tool(tid))),
            ));

            let (tx, rx) = mpsc::channel::<Value>();
            lock(&self.inner.event_tx).insert(tid, tx);
            let me = self.clone();
            threads.push(spawn(
                format!("events-{}", tid.as_str()),
                Box::new(move || me.event_worker(tid, rx)),
            ));
        }
        if self.inner.telemetry.is_some()
            || self.inner.ai_apps.is_some()
            || self.inner.media.is_some()
        {
            let me = self.clone();
            let interval = self.inner.fast_poll;
            threads.push(spawn(
                "poll-telemetry".into(),
                Box::new(move || {
                    me.poll_loop("telemetry", interval, || {
                        // Telemetry first: a slow media session never delays CPU/GPU.
                        me.run_poll("ai_apps", || me.poll_ai_apps());
                        let telemetry = me.poll_telemetry();
                        me.run_poll("media", || me.poll_media());
                        telemetry
                    })
                }),
            ));
        }
        if self.inner.github.is_some() {
            // Own thread: `gh` can take seconds (or hang until killed) and must never delay
            // the PC telemetry. The collector caches for 30 min, so this tick is cheap.
            let me = self.clone();
            threads.push(spawn(
                "poll-github".into(),
                Box::new(move || {
                    me.poll_loop("github", Duration::from_secs(60), || me.poll_github())
                }),
            ));
        }
        let me = self.clone();
        threads.push(spawn(
            "render-loop".into(),
            Box::new(move || me.render_loop()),
        ));
    }

    /// Stop the background loops, release USB and persist the state cache.
    pub fn stop(&self) {
        {
            let mut s = lock(&self.inner.signals);
            s.stop = true;
            s.wake = true;
        }
        self.inner.cond.notify_all();
        // Closing the senders ends the event workers.
        lock(&self.inner.event_tx).clear();
        let threads: Vec<_> = lock(&self.inner.threads).drain(..).collect();
        let deadline = Instant::now() + Duration::from_secs(3);
        for t in threads {
            while !t.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
        if let Some(mut usb) = lock(&self.inner.render).usb.take() {
            usb.close();
        }
        self.save_state_cache(&mut lock(&self.inner.state), true);
        if let Some(win) = lock(&self.inner.preview).take() {
            win.stop();
        }
    }

    /// Open or close the desktop preview to match `profile.show_preview_window`.
    fn sync_preview_window(&self) {
        let want = lock(&self.inner.state).profile.show_preview_window;
        let mut preview = lock(&self.inner.preview);
        let running = preview.as_ref().is_some_and(PreviewWindow::is_running);
        if want && !running {
            // Weak: the window must not keep the engine alive.
            let weak: Weak<Inner> = Arc::downgrade(&self.inner);
            *preview = Some(PreviewWindow::start(Box::new(move || {
                weak.upgrade()
                    .map(|inner| lock(&inner.state).latest_image.clone())
            })));
        } else if !want {
            if let Some(win) = preview.take() {
                win.stop();
            }
        }
    }

    fn stopped(&self) -> bool {
        lock(&self.inner.signals).stop
    }

    /// Sleep up to `timeout`; returns early on stop (or on wake when `on_wake`).
    fn wait(&self, timeout: Duration, on_wake: bool) {
        let deadline = Instant::now() + timeout;
        let mut s = lock(&self.inner.signals);
        loop {
            if s.stop || (on_wake && s.wake) {
                return;
            }
            let now = Instant::now();
            if now >= deadline {
                return;
            }
            s = self
                .inner
                .cond
                .wait_timeout(s, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    fn wake(&self) {
        lock(&self.inner.signals).wake = true;
        self.inner.cond.notify_all();
    }

    // ---- state -----------------------------------------------------------------------

    fn save_state_cache(&self, st: &mut Shared, force: bool) {
        if !force
            && st
                .last_cache_save
                .is_some_and(|t| t.elapsed() < CACHE_SAVE_EVERY)
        {
            return;
        }
        if save_cached_tools(&st.tools, Some(&self.inner.state_cache_path)).is_ok() {
            st.last_cache_save = Some(Instant::now());
        }
    }

    pub fn get_profile(&self) -> DashboardProfile {
        lock(&self.inner.state).profile.clone()
    }

    pub fn update_profile(&self, patch: &Value) -> Result<DashboardProfile, ValidationError> {
        let updated;
        {
            // render first: a USB reset must not race an in-flight frame push.
            let mut rs = lock(&self.inner.render);
            let usb_changed;
            {
                let mut st = lock(&self.inner.state);
                let old = (
                    st.profile.output_mode,
                    st.profile.usb_vid,
                    st.profile.usb_pid,
                    st.profile.usb_format,
                );
                updated = update_profile(&st.profile, patch, self.inner.profile_path.as_deref())?;
                st.profile = updated.clone();
                st.health.requested_mode = updated.output_mode;
                let new = (
                    updated.output_mode,
                    updated.usb_vid,
                    updated.usb_pid,
                    updated.usb_format,
                );
                usb_changed = new != old;
                if usb_changed && updated.output_mode == OutputMode::TrccCoexist {
                    trcc_health(&mut st.health, PREVIEW_LABEL, false);
                    st.health.last_error = None;
                }
                st.frame_dirty = true;
            }
            if usb_changed {
                if let Some(mut usb) = rs.usb.take() {
                    usb.close();
                }
                rs.last_usb_retry = None;
                rs.last_usb_push = None;
            }
        }
        self.sync_preview_window();
        self.wake();
        self.render_once(false);
        Ok(updated)
    }

    pub fn set_simulation(&self, sim: SimulationState) -> SimulationState {
        {
            let mut st = lock(&self.inner.state);
            st.simulation = sim.clone();
            st.frame_dirty = true;
        }
        self.wake();
        self.render_once(false);
        sim
    }

    /// Queue a hook event for `tool`; applied in arrival order by the tool's worker.
    /// Before `start()` (tests, one-shot use) the event is applied synchronously.
    pub fn ingest_tool_event(&self, tool: ToolId, payload: Value) {
        let tx = lock(&self.inner.event_tx).get(&tool).cloned();
        match tx {
            Some(tx) => {
                let _ = tx.send(payload);
            }
            None => self.apply_event(tool, &payload),
        }
    }

    fn apply_event(&self, tool: ToolId, payload: &Value) {
        let Some(coll) = self.inner.collectors.get(&tool) else {
            return;
        };
        let updated = {
            let mut c = lock(coll);
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| c.ingest_event(payload)))
            {
                Ok(s) => s,
                Err(p) => {
                    log::warn!("{} event failed: {}", tool.as_str(), panic_message(&p));
                    return;
                }
            }
        };
        {
            let mut st = lock(&self.inner.state);
            st.tools.insert(tool, updated);
            st.frame_dirty = true;
            self.save_state_cache(&mut st, false);
        }
        self.wake();
    }

    fn event_worker(&self, tool: ToolId, rx: Receiver<Value>) {
        while let Ok(payload) = rx.recv() {
            self.apply_event(tool, &payload);
        }
    }

    fn effective_tools(&self, st: &mut Shared) -> BTreeMap<ToolId, ToolStatus> {
        let now = Utc::now();
        let timeout = st.profile.thinking_timeout_sec;
        for status in st.tools.values_mut() {
            *status = apply_thinking_watchdog(status.clone(), now, timeout);
        }
        if st.simulation.enabled {
            self.inner
                .simulator
                .apply_at(&st.tools, &st.simulation, now)
        } else {
            st.tools.clone()
        }
    }

    pub fn get_state_snapshot(&self) -> StateSnapshot {
        let mut st = lock(&self.inner.state);
        StateSnapshot {
            tools: self.effective_tools(&mut st),
            telemetry: st.telemetry.clone(),
            simulation: st.simulation.clone(),
            ai_apps: st.ai_apps.clone(),
            now_playing: st.now_playing.clone(),
            github: st.github.clone(),
        }
    }

    pub fn get_health(&self) -> HealthResponse {
        let mut st = lock(&self.inner.state);
        let tools = self.effective_tools(&mut st);
        let collectors = tools
            .iter()
            .map(|(tid, s)| {
                let err = st.poll_errors.get(tid.as_str());
                (
                    *tid,
                    CollectorDiagnostic {
                        connection: s.connection,
                        source_mode: s.source_mode.clone(),
                        error_message: redact_opt(s.error_message.as_deref()),
                        last_updated: s.last_updated,
                        poll_error: err.map(|e| e.0.clone()),
                        poll_error_at: err.map(|e| e.1),
                    },
                )
            })
            .collect();
        HealthResponse {
            transport: st.health.clone(),
            collectors,
            log_file: self
                .inner
                .log_file
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
        }
    }

    /// Latest frame as PNG, encoded on first request and reused until the frame changes.
    pub fn get_latest_png(&self) -> Arc<Vec<u8>> {
        let (image, gen) = {
            let st = lock(&self.inner.state);
            if let Some(png) = &st.latest_png {
                return png.clone();
            }
            (st.latest_image.clone(), st.frame_gen)
        };
        let data = Arc::new(encode_png(&image));
        let mut st = lock(&self.inner.state);
        if st.frame_gen == gen {
            st.latest_png = Some(data.clone());
        }
        data
    }

    pub fn get_latest_jpeg_and_fps(&self) -> (Arc<Vec<u8>>, f64) {
        let (image, gen, quality, fps) = {
            let st = lock(&self.inner.state);
            let fps = st.health.current_fps;
            if let Some(jpeg) = &st.latest_jpeg {
                return (jpeg.clone(), fps);
            }
            (
                st.latest_image.clone(),
                st.frame_gen,
                st.profile.jpeg_quality,
                fps,
            )
        };
        let data = Arc::new(encode_jpeg(&image, quality));
        let mut st = lock(&self.inner.state);
        if st.frame_gen == gen {
            st.latest_jpeg = Some(data.clone());
        }
        (data, fps)
    }

    // ---- polling ---------------------------------------------------------------------

    fn poll_tool(&self, tid: ToolId) -> Result<(), String> {
        let Some(coll) = self.inner.collectors.get(&tid) else {
            return Ok(());
        };
        let status = {
            let mut c = lock(coll);
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| c.poll()))
                .map_err(|p| panic_message(&p))?
        };
        let prev = {
            let mut st = lock(&self.inner.state);
            st.tools.insert(tid, status.clone());
            let prev = st
                .logged_status_errors
                .insert(tid, status.error_message.clone())
                .flatten();
            self.save_state_cache(&mut st, false);
            prev
        };
        self.wake();
        // Log collector-reported degradation only when the message changes.
        match (&status.error_message, prev) {
            (Some(err), prev) if prev.as_ref() != Some(err) => log::warn!(
                "{} {}: {}",
                tid.as_str(),
                status.connection.as_str(),
                redact_secrets(err)
            ),
            (None, Some(_)) => {
                log::info!(
                    "{} recovered ({})",
                    tid.as_str(),
                    status.connection.as_str()
                )
            }
            _ => {}
        }
        Ok(())
    }

    fn poll_telemetry(&self) -> Result<(), String> {
        let Some(t) = &self.inner.telemetry else {
            return Ok(());
        };
        let telem = {
            let mut poll = lock(t);
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut *poll))
                .map_err(|p| panic_message(&p))?
        };
        lock(&self.inner.state).telemetry = telem;
        Ok(())
    }

    fn poll_ai_apps(&self) -> Result<(), String> {
        let Some(p) = &self.inner.ai_apps else {
            return Ok(());
        };
        let apps = {
            let mut poll = lock(p);
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut *poll))
                .map_err(|p| panic_message(&p))?
        };
        lock(&self.inner.state).ai_apps = apps;
        Ok(())
    }

    fn poll_media(&self) -> Result<(), String> {
        let Some(p) = &self.inner.media else {
            return Ok(());
        };
        if lock(&self.inner.state).profile.layout != LayoutMode::Dashboard {
            lock(&self.inner.state).now_playing = None;
            return Ok(());
        }
        let media = {
            let mut poll = lock(p);
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut *poll))
                .map_err(|p| panic_message(&p))?
        };
        lock(&self.inner.state).now_playing = media;
        Ok(())
    }

    fn poll_github(&self) -> Result<(), String> {
        let Some(p) = &self.inner.github else {
            return Ok(());
        };
        if lock(&self.inner.state).profile.layout != LayoutMode::Dashboard {
            return Ok(());
        }
        let github = {
            let mut poll = lock(p);
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut *poll))
                .map_err(|p| panic_message(&p))?
        };
        lock(&self.inner.state).github = github;
        Ok(())
    }

    /// Run one poll, recording/logging failures only on transitions.
    fn run_poll(&self, key: &str, poll: impl FnOnce() -> Result<(), String>) {
        match poll() {
            Err(err) => {
                let msg = redact_secrets(&truncate_text(Some(&err), 160).unwrap_or_default());
                let prev = lock(&self.inner.state)
                    .poll_errors
                    .insert(key.to_string(), (msg.clone(), Utc::now()));
                if prev.is_none_or(|p| p.0 != msg) {
                    log::warn!("Poll {key} failed: {msg}");
                } else {
                    log::debug!("Poll {key} still failing: {msg}");
                }
            }
            Ok(()) => {
                if lock(&self.inner.state).poll_errors.remove(key).is_some() {
                    log::info!("Poll {key} recovered");
                }
            }
        }
    }

    /// Poll every collector and the telemetry once (fault-isolated), then save the cache.
    pub fn poll_collectors_once(&self) {
        for &tid in self.inner.collectors.keys() {
            self.run_poll(tid.as_str(), || self.poll_tool(tid));
        }
        self.run_poll("telemetry", || self.poll_telemetry());
        self.run_poll("ai_apps", || self.poll_ai_apps());
        self.run_poll("media", || self.poll_media());
        self.run_poll("github", || self.poll_github());
        self.save_state_cache(&mut lock(&self.inner.state), true);
    }

    fn poll_loop(&self, key: &str, interval: Duration, poll: impl Fn() -> Result<(), String>) {
        while !self.stopped() {
            self.run_poll(key, &poll);
            self.wait(interval, false);
        }
    }

    // ---- rendering -------------------------------------------------------------------

    /// Render one frame, publish it, and push it to USB in direct-hardware mode.
    pub fn render_once(&self, force_usb: bool) {
        let mut rs = lock(&self.inner.render);
        let (tools, telemetry, apps, media, github, profile, fps, tick, forced) = {
            let mut st = lock(&self.inner.state);
            let tools = self.effective_tools(&mut st);
            // On the dashboard, a thinking OpenCode/Codex row animates too.
            let thinking = tools
                .values()
                .any(|s| s.activity == ActivityState::Thinking)
                || (st.profile.layout == LayoutMode::Dashboard
                    && st.ai_apps.iter().any(|a| a.thinking));
            let fps = f64::from(if thinking {
                st.profile.active_fps
            } else {
                st.profile.idle_fps
            });
            let tick = if thinking { st.anim_tick } else { 0 };
            if thinking {
                st.anim_tick += 1;
            }
            let forced = std::mem::replace(&mut st.frame_dirty, false);
            (
                tools,
                st.telemetry.clone(),
                st.ai_apps.clone(),
                st.now_playing.clone(),
                st.github.clone(),
                st.profile.clone(),
                fps,
                tick,
                forced,
            )
        };

        let image = Arc::new(rs.renderer.render_with_apps(
            &tools,
            &telemetry,
            &apps,
            media.as_ref(),
            github.as_ref(),
            &profile,
            tick,
            Utc::now(),
        ));
        let changed = forced || rs.last_frame.as_deref() != Some(&*image);
        rs.last_frame = Some(image.clone());

        {
            let mut st = lock(&self.inner.state);
            if changed {
                st.latest_image = image.clone();
                st.frame_gen += 1;
                st.latest_png = None;
                st.latest_jpeg = None;
            }
            st.health.current_fps = fps;
            if profile.output_mode == OutputMode::TrccCoexist {
                trcc_health(&mut st.health, PREVIEW_LABEL, false);
                st.health.frames_sent += u64::from(changed);
            }
        }

        if profile.output_mode == OutputMode::DirectHardware && force_usb {
            self.dispatch_usb(&mut rs, &image, &profile, changed);
        }
    }

    fn set_fallback(&self, err: String) {
        let mut st = lock(&self.inner.state);
        trcc_health(
            &mut st.health,
            "Preview / TRCC Screen Cast (USB fallback)",
            true,
        );
        st.health.last_error = Some(err);
    }

    /// Push a frame over USB. Caller holds `render` (not `state`).
    fn dispatch_usb(
        &self,
        rs: &mut RenderState,
        image: &RgbImage,
        profile: &DashboardProfile,
        changed: bool,
    ) {
        let now = Instant::now();
        if rs.usb.is_none() {
            if rs.last_usb_retry.is_some_and(|t| now - t < USB_RETRY) {
                return;
            }
            rs.last_usb_retry = Some(now);
            let opened = (self.inner.usb_factory)(profile).and_then(|mut t| {
                t.open().map_err(|e| e.to_string())?;
                Ok(t)
            });
            match opened {
                Err(e) => {
                    self.set_fallback(e);
                    return;
                }
                Ok(t) => {
                    let mut st = lock(&self.inner.state);
                    st.health.active_mode = OutputMode::DirectHardware;
                    st.health.connected = true;
                    st.health.fallback_active = false;
                    st.health.device_label = t.device_label();
                    st.health.last_error = None;
                    rs.usb = Some(t);
                    rs.last_usb_push = None;
                }
            }
        }
        if !changed && rs.last_usb_push.is_some_and(|t| now - t < USB_KEEPALIVE) {
            return;
        }
        let Some(usb) = rs.usb.as_mut() else {
            return;
        };
        if let Err(e) = usb.send_frame(image, profile.jpeg_quality) {
            if let Some(mut t) = rs.usb.take() {
                t.close();
            }
            rs.last_usb_retry = Some(now);
            self.set_fallback(e.to_string());
            return;
        }
        rs.last_usb_push = Some(now);
        let mut st = lock(&self.inner.state);
        st.health.active_mode = OutputMode::DirectHardware;
        st.health.connected = true;
        st.health.fallback_active = false;
        st.health.last_error = None;
        st.health.frames_sent += 1;
    }

    fn render_loop(&self) {
        while !self.stopped() {
            // Clear before rendering so a wake requested mid-frame is not lost.
            lock(&self.inner.signals).wake = false;
            if let Err(p) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.render_once(true)))
            {
                log::error!("Unexpected error in render loop: {}", panic_message(&p));
            }
            let fps = lock(&self.inner.state).health.current_fps;
            self.wait(Duration::from_secs_f64(1.0 / fps.max(1.0)), true);
        }
    }
}

fn panic_message(p: &Box<dyn std::any::Any + Send>) -> String {
    let msg = p
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown".into());
    format!("panic: {msg}")
}
