//! Now playing from the Windows media controls (Spotify, Amazon Music, browsers).
//! Titles and artists are never logged.

use std::sync::Arc;
use std::time::{Duration as StdDuration, Instant};

use chrono::{DateTime, Duration, Utc};
use image::{ImageReader, Limits, RgbImage};

pub use crate::models::{NowPlaying, PlaybackState};

pub const COVER_PX: u32 = 82;
pub const PAUSE_HOLD_SEC: i64 = 60;
/// Larger thumbnails are ignored (browsers pass on artwork chosen by the web page).
const MAX_COVER_BYTES: usize = 4 * 1024 * 1024;
const MAX_COVER_SIDE: u32 = 4096;
/// Thumbnail fetches per track while it is missing or still the previous track's.
pub const COVER_ATTEMPTS: usize = 3;

pub type MediaPoll = Box<dyn FnMut() -> Option<NowPlaying> + Send>;

/// One media session as Windows reports it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaSession {
    pub app_id: String,
    pub playing: bool,
    pub paused: bool,
    pub title: String,
    pub artist: Option<String>,
    pub position_sec: Option<f64>,
    pub duration_sec: Option<f64>,
    pub updated_at: Option<DateTime<Utc>>,
}

pub trait MediaSource: Send {
    fn sessions(&mut self) -> Result<Vec<MediaSession>, String>;
    /// Encoded thumbnail of the session with this app and title.
    fn cover(&mut self, app_id: &str, title: &str) -> Option<Vec<u8>>;
}

pub fn app_label(app_id: &str) -> String {
    let lower = app_id.to_ascii_lowercase();
    for (needle, label) in [
        ("spotify", "Spotify"),
        ("amazonmusic", "Amazon Music"),
        ("amazon music", "Amazon Music"),
        ("amazon.music", "Amazon Music"),
        ("msedge", "Edge"),
        ("chrome", "Chrome"),
        ("firefox", "Firefox"),
    ] {
        if lower.contains(needle) {
            return label.to_string();
        }
    }
    let id = app_id.split('!').next().unwrap_or(app_id);
    let base = id.rsplit(['\\', '/']).next().unwrap_or(id);
    if base.to_ascii_lowercase().ends_with(".exe") {
        base[..base.len() - 4].to_string()
    } else {
        base.to_string()
    }
}

/// Center-cropped to a square and scaled to `COVER_PX`.
pub fn decode_cover(bytes: &[u8]) -> Option<RgbImage> {
    if bytes.len() > MAX_COVER_BYTES {
        return None;
    }
    let mut reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_COVER_SIDE);
    limits.max_image_height = Some(MAX_COVER_SIDE);
    limits.max_alloc = Some(64 << 20);
    reader.limits(limits);
    let img = reader.decode().ok()?.to_rgb8();
    let (w, h) = img.dimensions();
    let side = w.min(h);
    if side == 0 {
        return None;
    }
    let square =
        image::imageops::crop_imm(&img, (w - side) / 2, (h - side) / 2, side, side).to_image();
    Some(image::imageops::thumbnail(&square, COVER_PX, COVER_PX))
}

type TrackKey = (String, String);

fn key(s: &MediaSession) -> TrackKey {
    (s.app_id.clone(), s.title.clone())
}

fn now_playing(s: &MediaSession, state: PlaybackState, now: DateTime<Utc>) -> NowPlaying {
    let duration = s.duration_sec.filter(|d| *d > 0.0);
    let position = s.position_sec.map(|p| {
        let mut p = p;
        if state == PlaybackState::Playing {
            if let Some(updated) = s.updated_at {
                p += ((now - updated).num_milliseconds().max(0)) as f64 / 1000.0;
            }
        }
        let p = p.max(0.0);
        duration.map_or(p, |d| p.min(d))
    });
    NowPlaying {
        app: app_label(&s.app_id),
        title: s.title.trim().to_string(),
        artist: s.artist.clone().filter(|a| !a.trim().is_empty()),
        state,
        position_sec: position,
        duration_sec: duration,
        sampled_at: now,
        cover: None,
    }
}

/// Cover of the current track. Windows may still serve the previous track's thumbnail,
/// or none, right after a change, so it is fetched again a few times until it differs.
struct CoverState {
    track: TrackKey,
    cover: Option<Arc<RgbImage>>,
    hash: Option<u64>,
    attempts: usize,
    settled: bool,
}

fn bytes_hash(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

pub struct MediaCollector {
    source: Box<dyn MediaSource>,
    /// Track last seen playing, and when.
    shown: Option<(TrackKey, DateTime<Utc>)>,
    cover: Option<CoverState>,
    /// Thumbnail of the track before the current one.
    previous_hash: Option<u64>,
    last_error: Option<String>,
}

impl Default for MediaCollector {
    fn default() -> Self {
        Self::new(Box::new(WinMediaSource::default()))
    }
}

impl MediaCollector {
    pub fn new(source: Box<dyn MediaSource>) -> Self {
        Self {
            source,
            shown: None,
            cover: None,
            previous_hash: None,
            last_error: None,
        }
    }

    pub fn poll(&mut self, now: DateTime<Utc>) -> Option<NowPlaying> {
        let sessions = match self.source.sessions() {
            Ok(s) => {
                self.last_error = None;
                s
            }
            Err(e) => {
                if self.last_error.as_ref() != Some(&e) {
                    log::debug!("media sessions failed: {e}");
                    self.last_error = Some(e);
                }
                return None;
            }
        };
        let valid = || sessions.iter().filter(|s| !s.title.trim().is_empty());
        let (session, state) = match valid().filter(|s| s.playing).max_by_key(|s| s.updated_at) {
            Some(s) => {
                self.shown = Some((key(s), now));
                (s, PlaybackState::Playing)
            }
            None => {
                let (shown, seen) = self.shown.as_ref()?;
                if now - *seen > Duration::seconds(PAUSE_HOLD_SEC) {
                    self.shown = None;
                    return None;
                }
                let s = valid().find(|s| s.paused && key(s) == *shown)?;
                (s, PlaybackState::Paused)
            }
        };
        let track = key(session);
        if self.cover.as_ref().map(|c| &c.track) != Some(&track) {
            if let Some(old) = self.cover.take() {
                self.previous_hash = old.hash;
            }
            self.cover = Some(CoverState {
                track: track.clone(),
                cover: None,
                hash: None,
                attempts: 0,
                settled: false,
            });
        }
        let current = self.cover.as_mut().expect("cover state set above");
        if !current.settled && current.attempts < COVER_ATTEMPTS {
            current.attempts += 1;
            if let Some(bytes) = self.source.cover(&track.0, &track.1) {
                let hash = bytes_hash(&bytes);
                if current.hash != Some(hash) {
                    if let Some(img) = decode_cover(&bytes) {
                        current.cover = Some(Arc::new(img));
                        current.hash = Some(hash);
                    }
                }
                current.settled = current.hash == Some(hash) && Some(hash) != self.previous_hash;
            }
        }
        let mut np = now_playing(session, state, now);
        np.cover = self.cover.as_ref().and_then(|c| c.cover.clone());
        Some(np)
    }
}

/// Windows media controls (WinRT). Every async call is bounded.
pub struct WinMediaSource {
    manager: Option<windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager>,
    /// Sessions read in this poll, with their properties, for `cover`.
    last: Vec<(MediaSession, WinProps)>,
    /// Every WinRT wait of one poll ends by this instant.
    poll_end: Instant,
}

impl Default for WinMediaSource {
    fn default() -> Self {
        Self {
            manager: None,
            last: Vec::new(),
            poll_end: Instant::now(),
        }
    }
}

const ASYNC_TIMEOUT: StdDuration = StdDuration::from_millis(500);
/// All WinRT waits of one poll (sessions plus cover) share this budget.
const POLL_BUDGET: StdDuration = StdDuration::from_millis(1000);

/// When one async call must end: its own timeout, cut by the poll's budget.
fn call_deadline(poll_end: Instant, now: Instant) -> Option<Instant> {
    (now < poll_end).then(|| (now + ASYNC_TIMEOUT).min(poll_end))
}

fn wait<T: windows::core::RuntimeType + 'static>(
    op: windows_future::IAsyncOperation<T>,
    poll_end: Instant,
) -> Result<T, String> {
    use windows_future::AsyncStatus;
    let Some(deadline) = call_deadline(poll_end, Instant::now()) else {
        let _ = op.Cancel();
        return Err("media poll budget spent".into());
    };
    loop {
        match op.Status().map_err(|e| e.to_string())? {
            AsyncStatus::Completed => return op.GetResults().map_err(|e| e.to_string()),
            AsyncStatus::Started if Instant::now() < deadline => {
                std::thread::sleep(StdDuration::from_millis(2))
            }
            AsyncStatus::Started => {
                let _ = op.Cancel();
                return Err("media call timed out".into());
            }
            other => return Err(format!("media call ended with status {}", other.0)),
        }
    }
}

/// 100 ns ticks since 1601-01-01 to UTC.
fn from_filetime(ticks: i64) -> Option<DateTime<Utc>> {
    const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
    if ticks <= 0 {
        return None;
    }
    let since_unix = ticks - UNIX_EPOCH_TICKS;
    DateTime::from_timestamp(
        since_unix.div_euclid(10_000_000),
        (since_unix.rem_euclid(10_000_000) * 100) as u32,
    )
}

fn seconds(span: windows::Foundation::TimeSpan) -> f64 {
    span.Duration as f64 / 10_000_000.0
}

type WinSession = windows::Media::Control::GlobalSystemMediaTransportControlsSession;
type WinProps = windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties;

impl WinMediaSource {
    fn sessions_raw(&mut self) -> Result<Vec<WinSession>, String> {
        use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager;
        if self.manager.is_none() {
            let op = Manager::RequestAsync().map_err(|e| e.to_string())?;
            self.manager = Some(wait(op, self.poll_end)?);
        }
        let manager = self.manager.as_ref().ok_or("no media manager")?;
        match manager.GetSessions() {
            Ok(list) => Ok(list.into_iter().collect()),
            Err(e) => {
                self.manager = None;
                Err(e.to_string())
            }
        }
    }

    fn read(s: &WinSession, poll_end: Instant) -> Result<(MediaSession, WinProps), String> {
        use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;
        let err = |e: windows::core::Error| e.to_string();
        let status = s
            .GetPlaybackInfo()
            .and_then(|p| p.PlaybackStatus())
            .map_err(err)?;
        let props = wait(s.TryGetMediaPropertiesAsync().map_err(err)?, poll_end)?;
        let timeline = s.GetTimelineProperties().ok();
        let span = |f: fn(
            &windows::Media::Control::GlobalSystemMediaTransportControlsSessionTimelineProperties,
        ) -> windows::core::Result<windows::Foundation::TimeSpan>| {
            timeline.as_ref().and_then(|t| f(t).ok()).map(seconds)
        };
        let start = span(|t| t.StartTime()).unwrap_or(0.0);
        let session = MediaSession {
            app_id: s.SourceAppUserModelId().map_err(err)?.to_string(),
            playing: status == Status::Playing,
            paused: status == Status::Paused,
            title: props.Title().map_err(err)?.to_string(),
            artist: props.Artist().ok().map(|a| a.to_string()),
            position_sec: span(|t| t.Position()).map(|p| p - start),
            duration_sec: span(|t| t.EndTime()).map(|e| e - start),
            updated_at: timeline
                .as_ref()
                .and_then(|t| t.LastUpdatedTime().ok())
                .and_then(|d| from_filetime(d.UniversalTime)),
        };
        Ok((session, props))
    }

    fn thumbnail(props: &WinProps, poll_end: Instant) -> Result<Vec<u8>, String> {
        use windows::Storage::Streams::DataReader;
        let err = |e: windows::core::Error| e.to_string();
        let stream = wait(
            props
                .Thumbnail()
                .map_err(err)?
                .OpenReadAsync()
                .map_err(err)?,
            poll_end,
        )?;
        let size = stream.Size().map_err(err)?;
        if size == 0 || size > MAX_COVER_BYTES as u64 {
            return Err("thumbnail size out of range".into());
        }
        let reader = DataReader::CreateDataReader(&stream).map_err(err)?;
        wait(reader.LoadAsync(size as u32).map_err(err)?, poll_end)?;
        let mut buf = vec![0u8; size as usize];
        reader.ReadBytes(&mut buf).map_err(err)?;
        Ok(buf)
    }
}

impl MediaSource for WinMediaSource {
    fn sessions(&mut self) -> Result<Vec<MediaSession>, String> {
        self.poll_end = Instant::now() + POLL_BUDGET;
        let poll_end = self.poll_end;
        // One app answering badly does not hide the others.
        self.last = self
            .sessions_raw()?
            .iter()
            .filter_map(|s| Self::read(s, poll_end).ok())
            .collect();
        Ok(self.last.iter().map(|(m, _)| m.clone()).collect())
    }

    fn cover(&mut self, app_id: &str, title: &str) -> Option<Vec<u8>> {
        let (_, props) = self
            .last
            .iter()
            .find(|(m, _)| m.app_id == app_id && m.title == title)?;
        Self::thumbnail(props, self.poll_end).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};
    use std::sync::{Arc, Mutex};

    fn t0() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 5, 12, 0, 0).unwrap()
    }

    fn session(app: &str, title: &str, playing: bool) -> MediaSession {
        MediaSession {
            app_id: app.into(),
            playing,
            paused: !playing,
            title: title.into(),
            artist: Some("Artist".into()),
            position_sec: Some(30.0),
            duration_sec: Some(200.0),
            updated_at: Some(t0()),
        }
    }

    fn png(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        let img = RgbImage::from_fn(w, h, |x, y| image::Rgb(f(x, y)));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[derive(Clone)]
    struct Fake {
        sessions: Arc<Mutex<Result<Vec<MediaSession>, String>>>,
        cover: Arc<Mutex<Option<Vec<u8>>>>,
        cover_calls: Arc<Mutex<usize>>,
    }

    impl Default for Fake {
        fn default() -> Self {
            Self {
                sessions: Arc::new(Mutex::new(Ok(Vec::new()))),
                cover: Arc::default(),
                cover_calls: Arc::default(),
            }
        }
    }

    impl Fake {
        fn set(&self, s: Vec<MediaSession>) {
            *self.sessions.lock().unwrap() = Ok(s);
        }
    }

    impl MediaSource for Fake {
        fn sessions(&mut self) -> Result<Vec<MediaSession>, String> {
            self.sessions.lock().unwrap().clone()
        }
        fn cover(&mut self, _app_id: &str, _title: &str) -> Option<Vec<u8>> {
            *self.cover_calls.lock().unwrap() += 1;
            self.cover.lock().unwrap().clone()
        }
    }

    fn collector() -> (Fake, MediaCollector) {
        let fake = Fake::default();
        fake.set(Vec::new());
        (fake.clone(), MediaCollector::new(Box::new(fake)))
    }

    #[test]
    fn playing_session_wins_and_position_advances() {
        let (fake, mut c) = collector();
        let mut spotify = session("Spotify.exe", "Song", true);
        spotify.updated_at = Some(t0() - Duration::seconds(5));
        fake.set(vec![session("MSEdge", "Video", false), spotify]);
        let np = c.poll(t0()).unwrap();
        assert_eq!(np.app, "Spotify");
        assert_eq!(np.state, PlaybackState::Playing);
        assert_eq!(np.position_sec, Some(35.0));
        assert_eq!(np.duration_sec, Some(200.0));
        assert_eq!(np.sampled_at, t0());
    }

    #[test]
    fn pause_is_held_60s_then_dropped() {
        let (fake, mut c) = collector();
        fake.set(vec![session("Spotify.exe", "Song", true)]);
        assert!(c.poll(t0()).is_some());
        fake.set(vec![session("Spotify.exe", "Song", false)]);
        let paused = c.poll(t0() + Duration::seconds(30)).unwrap();
        assert_eq!(paused.state, PlaybackState::Paused);
        assert_eq!(paused.position_sec, Some(30.0));
        assert!(c.poll(t0() + Duration::seconds(61)).is_none());
        fake.set(vec![session("Spotify.exe", "Song", true)]);
        let back = c.poll(t0() + Duration::seconds(62)).unwrap();
        assert_eq!(back.state, PlaybackState::Playing);
        // A paused session never seen playing is not shown.
        let (fake, mut c) = collector();
        fake.set(vec![session("Spotify.exe", "Song", false)]);
        assert!(c.poll(t0()).is_none());
    }

    #[test]
    fn cover_is_decoded_once_per_track() {
        let (fake, mut c) = collector();
        *fake.cover.lock().unwrap() = Some(png(100, 100, |_, _| [200, 10, 10]));
        fake.set(vec![session("Spotify.exe", "Song", true)]);
        for _ in 0..3 {
            let np = c.poll(t0()).unwrap();
            assert_eq!(np.cover.unwrap().dimensions(), (COVER_PX, COVER_PX));
        }
        assert_eq!(*fake.cover_calls.lock().unwrap(), 1);
        fake.set(vec![session("Spotify.exe", "Other", true)]);
        c.poll(t0());
        assert_eq!(*fake.cover_calls.lock().unwrap(), 2);
    }

    #[test]
    fn late_thumbnail_after_a_track_change_is_picked_up() {
        let (fake, mut c) = collector();
        let red = png(10, 10, |_, _| [255, 0, 0]);
        let blue = png(10, 10, |_, _| [0, 0, 255]);
        *fake.cover.lock().unwrap() = Some(red.clone());
        fake.set(vec![session("Spotify.exe", "A", true)]);
        assert_eq!(
            c.poll(t0()).unwrap().cover.unwrap().get_pixel(5, 5).0,
            [255, 0, 0]
        );
        // B starts while Windows still serves A's thumbnail.
        fake.set(vec![session("Spotify.exe", "B", true)]);
        c.poll(t0());
        *fake.cover.lock().unwrap() = Some(blue);
        let np = c.poll(t0()).unwrap();
        assert_eq!(np.cover.unwrap().get_pixel(5, 5).0, [0, 0, 255]);
        let calls = *fake.cover_calls.lock().unwrap();
        c.poll(t0());
        assert_eq!(
            *fake.cover_calls.lock().unwrap(),
            calls,
            "settled cover is not refetched"
        );
        // No thumbnail yet: retried a bounded number of times, then picked up if it comes.
        *fake.cover.lock().unwrap() = None;
        fake.set(vec![session("Spotify.exe", "C", true)]);
        c.poll(t0());
        *fake.cover.lock().unwrap() = Some(red);
        assert!(c.poll(t0()).unwrap().cover.is_some());
        *fake.cover.lock().unwrap() = None;
        fake.set(vec![session("Spotify.exe", "D", true)]);
        let before = *fake.cover_calls.lock().unwrap();
        for _ in 0..10 {
            c.poll(t0());
        }
        assert_eq!(*fake.cover_calls.lock().unwrap() - before, COVER_ATTEMPTS);
    }

    #[test]
    fn oversized_cover_dimensions_are_rejected() {
        assert!(decode_cover(&png(4200, 10, |_, _| [1, 2, 3])).is_none());
    }

    #[test]
    fn async_calls_share_one_budget_per_poll() {
        let start = Instant::now();
        let poll_end = start + StdDuration::from_millis(800);
        assert_eq!(call_deadline(poll_end, start), Some(start + ASYNC_TIMEOUT));
        let late = start + StdDuration::from_millis(600);
        assert_eq!(call_deadline(poll_end, late), Some(poll_end));
        assert_eq!(call_deadline(poll_end, poll_end), None);
    }

    #[test]
    fn broken_cover_and_empty_titles() {
        let (fake, mut c) = collector();
        *fake.cover.lock().unwrap() = Some(b"garbage".to_vec());
        fake.set(vec![session("Spotify.exe", "Song", true)]);
        let np = c.poll(t0()).unwrap();
        assert!(np.cover.is_none());
        fake.set(vec![session("Spotify.exe", "  ", true)]);
        assert!(c.poll(t0()).is_none());
    }

    #[test]
    fn position_is_clamped() {
        let (fake, mut c) = collector();
        let mut s = session("Spotify.exe", "Song", true);
        s.position_sec = Some(500.0);
        fake.set(vec![s.clone()]);
        assert_eq!(c.poll(t0()).unwrap().position_sec, Some(200.0));
        s.duration_sec = Some(0.0);
        s.position_sec = Some(10.0);
        s.updated_at = Some(t0() + Duration::seconds(30));
        fake.set(vec![s]);
        let np = c.poll(t0()).unwrap();
        assert_eq!(np.duration_sec, None);
        assert_eq!(np.position_sec, Some(10.0));
    }

    #[test]
    fn source_error_is_none() {
        let (fake, mut c) = collector();
        *fake.sessions.lock().unwrap() = Err("no service".into());
        assert!(c.poll(t0()).is_none());
    }

    #[test]
    fn non_square_cover_is_center_cropped() {
        // 200×100: left 50 px red, middle 100 px green, right 50 px blue.
        let bytes = png(200, 100, |x, _| match x {
            0..=49 => [255, 0, 0],
            50..=149 => [0, 255, 0],
            _ => [0, 0, 255],
        });
        let img = decode_cover(&bytes).unwrap();
        assert_eq!(img.dimensions(), (82, 82));
        for x in [0, 41, 81] {
            let p = img.get_pixel(x, 41).0;
            assert!(p[1] > 200 && p[0] < 40 && p[2] < 40, "x={x} {p:?}");
        }
        assert!(decode_cover(b"nope").is_none());
    }

    #[test]
    fn app_labels() {
        assert_eq!(app_label("Spotify.exe"), "Spotify");
        assert_eq!(
            app_label("AmazonMobileLLC.AmazonMusic_kc6t79cpj4tp0!AmazonMobileLLC.AmazonMusic"),
            "Amazon Music"
        );
        // Desktop app installed from amazon.com (verified 2026-12-06).
        assert_eq!(app_label("Amazon.Music"), "Amazon Music");
        assert_eq!(app_label("MSEdge"), "Edge");
        assert_eq!(app_label("Chrome"), "Chrome");
        assert_eq!(app_label(r"C:\Program Files\Foo\Bar.exe"), "Bar");
        assert_eq!(app_label("Some.App_123!Main"), "Some.App_123");
    }
}
