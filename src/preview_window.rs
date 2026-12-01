//! Optional borderless, draggable 480x480 desktop preview of the latest frame (for TRCC
//! Screen Cast). Port of the Python tkinter `PreviewWindow`, using minifb.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use image::RgbImage;
use minifb::{MouseButton, MouseMode, Window, WindowOptions};

/// Returns the frame to show (None once the engine is gone).
pub type FrameProvider = Box<dyn Fn() -> Option<Arc<RgbImage>> + Send>;

pub struct PreviewWindow {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn to_argb(img: &RgbImage, buf: &mut [u32]) {
    for (dst, p) in buf.iter_mut().zip(img.pixels()) {
        let [r, g, b] = p.0;
        *dst = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
    }
}

impl PreviewWindow {
    /// Open the window on its own thread (minifb windows live on the creating thread).
    pub fn start(provider: FrameProvider) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("preview-window".into())
            .spawn(move || run(provider, &flag))
            .ok();
        Self { stop, thread }
    }

    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Close the window (waits up to 1.5 s, like Python).
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let deadline = std::time::Instant::now() + Duration::from_millis(1500);
            while !t.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
    }
}

fn run(provider: FrameProvider, stop: &AtomicBool) {
    // `none` = bare popup: no title bar or frame (`borderless` alone keeps the caption).
    // Topmost, because TRCC Screen Cast captures this screen region: a background
    // process cannot bring its window to the front, so it would otherwise stay hidden.
    let opts = WindowOptions {
        none: true,
        topmost: true,
        borderless: true,
        title: false,
        resize: false,
        ..WindowOptions::default()
    };
    let mut window = match Window::new("Statusbar 480x480", 480, 480, opts) {
        Ok(w) => w,
        Err(e) => {
            log::warn!("Preview window unavailable: {e}");
            return;
        }
    };
    window.set_position(80, 80);
    // ~10 fps refresh, like the tkinter `after(100)` loop.
    window.set_target_fps(10);
    let mut buf = vec![0u32; 480 * 480];
    let mut drag: Option<(f32, f32)> = None;

    while window.is_open() && !stop.load(Ordering::Relaxed) {
        let Some(frame) = provider() else { break };
        if frame.dimensions() == (480, 480) {
            to_argb(&frame, &mut buf);
        }
        // Drag anywhere to move: keep the grab point under the cursor.
        if window.get_mouse_down(MouseButton::Left) {
            if let Some((mx, my)) = window.get_mouse_pos(MouseMode::Pass) {
                match drag {
                    None => drag = Some((mx, my)),
                    Some((sx, sy)) => {
                        let (x, y) = window.get_position();
                        let (dx, dy) = ((mx - sx) as isize, (my - sy) as isize);
                        if dx != 0 || dy != 0 {
                            window.set_position(x + dx, y + dy);
                        }
                    }
                }
            }
        } else {
            drag = None;
        }
        if window.update_with_buffer(&buf, 480, 480).is_err() {
            break;
        }
    }
}
