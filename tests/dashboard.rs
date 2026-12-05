//! Dashboard layout: formats and rendered invariants.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{DateTime, Duration, TimeZone, Utc};
use image::RgbImage;
use statusbar::models::{
    ActivityState, AiAppId, AiAppStatus, ConnectionState, DashboardProfile, GithubActivity,
    LayoutMode, NowPlaying, PlaybackState, QuotaWindow, SystemTelemetry, ThemeMode, ToolId,
    ToolStatus,
};
use statusbar::renderer::dashboard::{
    format_gib_pair, format_rate, select_ai_rows, tint_color, AiRow, DASHBOARD_DARK,
};
use statusbar::renderer::media_icons::{media_icon, ICON_SIZE};
use statusbar::renderer::pixels::{DARK_CLI, WHITE_CLI};
use statusbar::renderer::CanvasRenderer;

fn profile() -> DashboardProfile {
    DashboardProfile {
        layout: LayoutMode::Dashboard,
        ..Default::default()
    }
}

fn render_with(
    tools: &BTreeMap<ToolId, ToolStatus>,
    telemetry: &SystemTelemetry,
    profile: &DashboardProfile,
    tick: u64,
) -> RgbImage {
    let now = Utc.with_ymd_and_hms(2026, 12, 5, 3, 16, 42).unwrap();
    CanvasRenderer::new().render_at(tools, telemetry, profile, tick, now)
}

fn render(telemetry: &SystemTelemetry) -> RgbImage {
    render_with(&BTreeMap::new(), telemetry, &profile(), 0)
}

#[test]
fn formats() {
    assert_eq!(format_rate(None), "--");
    assert_eq!(format_rate(Some(0)), "0 KB/s");
    assert_eq!(format_rate(Some(819_200)), "800 KB/s");
    assert_eq!(format_rate(Some(13_002_342)), "12.4 MB/s");
    const G: u64 = 1 << 30;
    assert_eq!(format_gib_pair(Some(26 * G), Some(32 * G)), "26/32G");
    assert_eq!(
        format_gib_pair(Some(15_551_000_000), Some(17_094_000_000)),
        "14.5/15.9G"
    );
    assert_eq!(format_gib_pair(None, Some(G)), "--");
}

#[test]
fn pc_bars_follow_telemetry() {
    let img = render(&SystemTelemetry {
        cpu_percent: Some(59.0),
        ..Default::default()
    });
    assert_eq!(img.dimensions(), (480, 480));
    assert_eq!(
        img.get_pixel(68, 60).0,
        tint_color(DARK_CLI.blue_label, 0, 260, &DASHBOARD_DARK)
    ); // CPU filled
    assert_eq!(img.get_pixel(68, 78).0, DASHBOARD_DARK.bar_muted_dim); // GPU unknown
}

#[test]
fn white_theme_uses_the_white_palette() {
    let white = DashboardProfile {
        theme: ThemeMode::White,
        ..profile()
    };
    let img = render_with(&BTreeMap::new(), &SystemTelemetry::default(), &white, 0);
    assert_eq!(img.get_pixel(0, 0).0, WHITE_CLI.bg);
}

fn claude(edit: impl FnOnce(&mut ToolStatus)) -> BTreeMap<ToolId, ToolStatus> {
    let mut st = ToolStatus::default_for(ToolId::ClaudeCode);
    st.connection = ConnectionState::Online;
    st.activity = ActivityState::Thinking;
    st.details.context_used_percent = Some(51.0);
    edit(&mut st);
    BTreeMap::from([(ToolId::ClaudeCode, st)])
}

fn render_tools(tools: &BTreeMap<ToolId, ToolStatus>, tick: u64) -> RgbImage {
    render_with(tools, &SystemTelemetry::default(), &profile(), tick)
}

#[test]
fn claude_context_bar_and_thinking_animation() {
    let tools = claude(|_| {});
    let a = render_tools(&tools, 0);
    assert_eq!(
        a.get_pixel(60, 220).0,
        tint_color(DARK_CLI.badge_claude, 38, 310, &DASHBOARD_DARK)
    ); // past the tick-0 sweep
    assert_ne!(a.as_raw(), render_tools(&tools, 3).as_raw());
}

#[test]
fn long_texts_stay_inside_the_margin() {
    let long = "x".repeat(200);
    let tools = claude(|st| {
        st.active_model = Some(long.clone());
        st.details.current_action = Some(long.clone());
    });
    let img = render_tools(&tools, 0);
    for y in 175..376 {
        for x in 470..480 {
            assert_eq!(img.get_pixel(x, y).0, DARK_CLI.bg, "({x},{y})");
        }
    }
}

#[test]
fn renders_without_claude() {
    let unconfigured = BTreeMap::from([(
        ToolId::ClaudeCode,
        ToolStatus::default_for(ToolId::ClaudeCode),
    )]);
    assert_eq!(render_tools(&unconfigured, 0).dimensions(), (480, 480));
    assert_eq!(render_tools(&BTreeMap::new(), 0).dimensions(), (480, 480));

    let disabled = DashboardProfile {
        enabled_tools: vec![ToolId::Cursor],
        ..profile()
    };
    let img = render_with(&claude(|_| {}), &SystemTelemetry::default(), &disabled, 0);
    for y in 175..376 {
        for x in 0..480 {
            assert_eq!(img.get_pixel(x, y).0, DARK_CLI.bg, "({x},{y})");
        }
    }
}

#[test]
fn widest_pc_value_does_not_touch_the_bar() {
    const G: u64 = 1 << 30;
    let img = render(&SystemTelemetry {
        ram_percent: Some(100.0),
        ram_used_bytes: Some(68_303_958_016),
        ram_total_bytes: Some(64 * G - 400_000_000),
        ..Default::default()
    });
    // gap between the closing bracket and the value of the RAM row
    for y in 100..114 {
        for x in 339..343 {
            assert_eq!(img.get_pixel(x, y).0, DARK_CLI.bg, "({x},{y})");
        }
    }
}

#[test]
fn expired_quota_reset_adds_no_countdown_text() {
    // "Resetting" is wider than the room next to the quota bars and overlapped them.
    let with = |resets_at| {
        let tools = claude(|st| {
            st.activity = ActivityState::Idle;
            let mut quota = QuotaWindow::new("5H", Some(100.0));
            quota.resets_at = resets_at;
            st.primary_quota = Some(quota.clone());
            st.secondary_quota = Some(quota);
        });
        render_tools(&tools, 0)
    };
    let past = Utc.with_ymd_and_hms(2026, 12, 4, 0, 0, 0).unwrap();
    assert_eq!(with(Some(past)).as_raw(), with(None).as_raw());
}

#[test]
fn tint_is_flat_to_25_then_ramps() {
    let (pal, base, w) = (&DARK_CLI, DARK_CLI.purple, 400);
    let dark = tint_color(base, 0, w, pal);
    assert_eq!(tint_color(base, 99, w, pal), dark);
    assert_ne!(tint_color(base, 100, w, pal), tint_color(base, 200, w, pal));
    assert_eq!(tint_color(base, 320, w, pal), base);
    assert_ne!(tint_color(base, 399, w, pal), base); // lighter than base at the end
}

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 5, 3, 16, 42).unwrap()
}

fn app(id: AiAppId, mins_ago: i64) -> AiAppStatus {
    AiAppStatus {
        app: id,
        last_activity_at: Some(now() - Duration::minutes(mins_ago)),
        ..Default::default()
    }
}

fn row_name(row: &AiRow) -> &'static str {
    match row {
        AiRow::Tool(s) => s.tool_id.display_name(),
        AiRow::App(a) => a.app.display_name(),
    }
}

fn render_apps(tools: &BTreeMap<ToolId, ToolStatus>, apps: &[AiAppStatus], tick: u64) -> RgbImage {
    CanvasRenderer::new().render_with_apps(
        tools,
        &SystemTelemetry::default(),
        apps,
        None,
        None,
        &profile(),
        tick,
        now(),
    )
}

#[test]
fn rows_are_the_two_most_recent_within_a_day() {
    let tools = claude(|st| {
        st.activity = ActivityState::Idle;
        st.details.last_activity_at = Some(now() - Duration::minutes(30));
    });
    let apps = [
        app(AiAppId::OpenCode, 1),
        app(AiAppId::Codex, 60),
        app(AiAppId::Grok, 5),
        app(AiAppId::Codex, 60 * 25),
    ];
    let rows = select_ai_rows(&tools, &apps, &profile(), now());
    let names: Vec<_> = rows.iter().map(row_name).collect();
    assert_eq!(names, ["OpenCode", "Grok"]);
}

#[test]
fn thinking_and_small_clock_skew_rank_as_now() {
    let mut thinking = app(AiAppId::Codex, 600);
    thinking.thinking = true;
    let mut skewed = app(AiAppId::Grok, 0);
    skewed.last_activity_at = Some(now() + Duration::minutes(2));
    let apps = [skewed, thinking, app(AiAppId::OpenCode, 2)];
    let none = BTreeMap::new();
    let rows = select_ai_rows(&none, &apps, &profile(), now());
    assert_eq!(
        rows.iter().map(row_name).collect::<Vec<_>>(),
        ["Codex", "Grok"]
    );
}

#[test]
fn far_future_timestamp_is_not_shown() {
    let mut future = app(AiAppId::Grok, 0);
    future.last_activity_at = Some(now() + Duration::days(3));
    let apps = [future, app(AiAppId::OpenCode, 2)];
    let none = BTreeMap::new();
    let rows = select_ai_rows(&none, &apps, &profile(), now());
    assert_eq!(rows.iter().map(row_name).collect::<Vec<_>>(), ["OpenCode"]);
}

#[test]
fn app_context_bar_is_drawn_from_tokens() {
    let mut oc = app(AiAppId::OpenCode, 0);
    oc.context_used_tokens = Some(131_072);
    oc.context_window = Some(262_144);
    let img = render_apps(&BTreeMap::new(), &[oc], 0);
    assert_eq!(
        img.get_pixel(60, 220).0,
        tint_color(DARK_CLI.teal, 38, 310, &DASHBOARD_DARK)
    ); // filled
    assert_eq!(
        img.get_pixel(301, 220).0,
        tint_color(DARK_CLI.teal, 0, 310, &DASHBOARD_DARK)
    ); // empty dot
}

#[test]
fn two_rows_stay_above_the_github_block() {
    let mut apps = vec![
        app(AiAppId::OpenCode, 1),
        app(AiAppId::Codex, 2),
        app(AiAppId::Grok, 3),
    ];
    for a in &mut apps {
        a.model = Some("m".repeat(120));
        a.thinking = true;
        a.action = Some("a".repeat(120));
        a.context_used_tokens = Some(10);
        a.context_window = Some(20);
        a.tok_per_sec = Some(190.0);
        a.server = Some("Strata (local)".into());
    }
    let img = render_apps(&BTreeMap::new(), &apps, 0);
    for y in 175..376 {
        for x in 470..480 {
            assert_eq!(img.get_pixel(x, y).0, DARK_CLI.bg, "({x},{y})");
        }
    }
    for y in 312..376 {
        for x in 0..480 {
            assert_eq!(img.get_pixel(x, y).0, DARK_CLI.bg, "({x},{y})");
        }
    }
}

const COVER_RGB: [u8; 3] = [10, 200, 250];

fn track(state: PlaybackState) -> NowPlaying {
    NowPlaying {
        app: "Edge".into(),
        title: "Song title".into(),
        artist: Some("Artist".into()),
        state,
        position_sec: Some(60.0),
        duration_sec: Some(120.0),
        sampled_at: now() - Duration::seconds(30),
        cover: Some(Arc::new(RgbImage::from_pixel(
            82,
            82,
            image::Rgb(COVER_RGB),
        ))),
    }
}

fn render_media(media: Option<&NowPlaying>) -> RgbImage {
    let tools = claude(|_| {});
    CanvasRenderer::new().render_with_apps(
        &tools,
        &SystemTelemetry::default(),
        &[],
        media,
        None,
        &profile(),
        0,
        now(),
    )
}

fn has_color(
    img: &RgbImage,
    xs: std::ops::Range<u32>,
    ys: std::ops::Range<u32>,
    c: [u8; 3],
) -> bool {
    xs.clone()
        .any(|x| ys.clone().any(|y| img.get_pixel(x, y).0 == c))
}

/// Every pixel of the progress bar column is lit (the empty part is dotted).
fn bar_filled_at(img: &RgbImage, x: u32) -> bool {
    (450..458).all(|y| img.get_pixel(x, y).0 != DARK_CLI.bg)
}

#[test]
fn now_playing_replaces_today() {
    let img = render_media(Some(&track(PlaybackState::Playing)));
    assert!(!has_color(&img, 12..468, 380..470, DARK_CLI.bar_green));
    assert_eq!(img.get_pixel(50, 420).0, COVER_RGB);
}

#[test]
fn no_media_still_shows_today() {
    let img = render_media(None);
    assert!(has_color(&img, 12..60, 386..420, DARK_CLI.bar_green));
}

#[test]
fn missing_cover_draws_app_colored_square() {
    let mut t = track(PlaybackState::Playing);
    t.app = "Spotify".into();
    t.cover = None;
    let img = render_media(Some(&t));
    assert_eq!(img.get_pixel(53, 425).0, DARK_CLI.bar_green);
}

#[test]
fn progress_extrapolates_while_playing_and_freezes_when_paused() {
    let at = |p: f64| 106 + (264.0 * p) as u32;
    let playing = render_media(Some(&track(PlaybackState::Playing)));
    assert!(bar_filled_at(&playing, at(0.70)));
    assert!(!bar_filled_at(&playing, at(0.80)));
    let paused = render_media(Some(&track(PlaybackState::Paused)));
    assert!(bar_filled_at(&paused, at(0.45)));
    assert!(!bar_filled_at(&paused, at(0.55)));
}

#[test]
fn long_title_stays_inside() {
    let mut t = track(PlaybackState::Playing);
    t.title = "Una canción muy larga 🎵 東京の夜 ".repeat(8);
    t.artist = Some("Artista con nombre larguísimo ".repeat(6));
    let img = render_media(Some(&t));
    for y in 398..446 {
        for x in (95..106).chain(469..480) {
            assert_eq!(img.get_pixel(x, y).0, DARK_CLI.bg, "({x},{y})");
        }
    }
}

#[test]
fn dark_dashboard_is_high_contrast_for_daylight() {
    let d = &DASHBOARD_DARK;
    assert_eq!(d.bg, DARK_CLI.bg);
    assert_eq!(
        (d.text, d.secondary, d.muted, d.divider, d.bar_muted_dim),
        ([255; 3], [235; 3], [215; 3], [140; 3], [150; 3])
    );
    // Bars start at 65 % of their own color on the dark background, 30 % on white.
    let start = |pal, base: [u8; 3]| tint_color(base, 0, 100, pal);
    let blue = DARK_CLI.blue_label;
    let at = |bg: [u8; 3], base: [u8; 3], pct: i32| -> [u8; 3] {
        std::array::from_fn(|c| ((bg[c] as i32 * (100 - pct) + base[c] as i32 * pct) / 100) as u8)
    };
    assert_eq!(start(d, blue), at(d.bg, blue, 65));
    assert_eq!(
        start(&WHITE_CLI, WHITE_CLI.blue_label),
        at(WHITE_CLI.bg, WHITE_CLI.blue_label, 30)
    );
    // The rendered dark dashboard uses it: the CPU bar bracket is the bright gray.
    let img = render(&SystemTelemetry::default());
    assert!(has_color(&img, 56..68, 50..76, d.muted));
}

#[test]
fn header_and_llm_section_names() {
    // The new titles are wider than the old ones: the header line starts after them.
    let img = render(&SystemTelemetry::default());
    let lit = |x0, x1, y0, y1| {
        (x0..x1).any(|x| (y0..y1).any(|y| img.get_pixel(x, y).0 == DASHBOARD_DARK.coral))
    };
    assert!(
        lit(150, 175, 8, 28),
        "WORKSTATION reaches past where MI PANEL ended"
    );
}

fn github(days: usize, level: u8, last: (i32, u32, u32)) -> GithubActivity {
    GithubActivity {
        total: 3036,
        today: 6,
        streak_days: 12,
        levels: vec![level; days],
        last_date: chrono::NaiveDate::from_ymd_opt(last.0, last.1, last.2).unwrap(),
    }
}

fn render_github(gh: Option<&GithubActivity>) -> RgbImage {
    CanvasRenderer::new().render_with_apps(
        &BTreeMap::new(),
        &SystemTelemetry::default(),
        &[],
        None,
        gh,
        &profile(),
        0,
        now(),
    )
}

#[test]
fn github_grid_is_right_aligned_by_weekday() {
    // 2026-12-03 is a Thursday: last column, fifth row (Sunday on top).
    let img = render_github(Some(&github(10, 4, (2026, 12, 3))));
    let (x, y) = (12 + 52 * 6 + 2, 331 + 4 * 6 + 2);
    assert_eq!(img.get_pixel(x, y).0, DASHBOARD_DARK.bar_green);
    // Friday of that week has no data yet.
    assert_eq!(img.get_pixel(x, y + 6).0, DASHBOARD_DARK.bg);
    // Ten days: Sunday..Thursday of this week, then Tuesday..Saturday of the previous one.
    let prev = |row: u32| img.get_pixel(x - 6, 331 + row * 6 + 2).0;
    assert_eq!(prev(2), DASHBOARD_DARK.bar_green);
    assert_eq!(prev(1), DASHBOARD_DARK.bg);
}

#[test]
fn github_block_stays_between_rows_and_bottom() {
    let without = render_github(None);
    let with = render_github(Some(&github(371, 4, (2026, 12, 5))));
    for (x, y, p) in with.enumerate_pixels() {
        if *p != *without.get_pixel(x, y) {
            assert!(
                (316..372).contains(&y) && (12..=468).contains(&x),
                "({x},{y})"
            );
        }
    }
    assert!(
        has_color(&with, 340..468, 330..372, DASHBOARD_DARK.text),
        "stats on the right"
    );
}

#[test]
fn no_github_no_block() {
    let img = render_github(None);
    for y in 316..372 {
        for x in 0..480 {
            assert_eq!(img.get_pixel(x, y).0, DASHBOARD_DARK.bg, "({x},{y})");
        }
    }
}

#[test]
fn each_service_has_its_icon() {
    let names = [
        "Spotify",
        "Amazon Music",
        "YouTube",
        "Edge",
        "Chrome",
        "Firefox",
    ];
    let generic = media_icon("Foo");
    for (i, a) in names.iter().enumerate() {
        let icon = media_icon(a);
        assert!(!std::ptr::eq(icon, generic), "{a}");
        assert!(
            icon.rows.iter().all(|r| r.chars().count() == ICON_SIZE),
            "{a}"
        );
        for b in &names[i + 1..] {
            assert!(!std::ptr::eq(icon, media_icon(b)), "{a} vs {b}");
        }
    }
    assert!(generic.rows.iter().all(|r| r.chars().count() == ICON_SIZE));
}

#[test]
fn media_icon_sits_left_of_the_app_name() {
    let mut t = track(PlaybackState::Playing);
    t.app = "Spotify".into();
    let img = render_media(Some(&t));
    let green = media_icon("Spotify").color('g').unwrap();
    assert!(has_color(&img, 106..120, 385..399, green));
    for y in 385..400 {
        for x in 120..124 {
            assert_eq!(img.get_pixel(x, y).0, DASHBOARD_DARK.bg, "({x},{y})");
        }
    }
}
