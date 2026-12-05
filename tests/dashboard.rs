//! Dashboard layout: formats and rendered invariants.

use std::collections::BTreeMap;

use chrono::{TimeZone, Utc};
use image::RgbImage;
use statusbar::models::{
    ActivityState, ConnectionState, DashboardProfile, LayoutMode, QuotaWindow, SystemTelemetry,
    ThemeMode, ToolId, ToolStatus,
};
use statusbar::renderer::dashboard::{format_gib_pair, format_rate, tint_color};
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
        tint_color(DARK_CLI.blue_label, 0, 260, &DARK_CLI)
    ); // CPU filled
    assert_eq!(img.get_pixel(68, 78).0, DARK_CLI.bar_muted_dim); // GPU unknown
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
        tint_color(DARK_CLI.badge_claude, 38, 310, &DARK_CLI)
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
