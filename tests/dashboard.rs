//! Dashboard layout: formats and rendered invariants.

use std::collections::BTreeMap;

use chrono::{TimeZone, Utc};
use image::RgbImage;
use statusbar::models::{
    DashboardProfile, LayoutMode, SystemTelemetry, ThemeMode, ToolId, ToolStatus,
};
use statusbar::renderer::dashboard::{format_gib_pair, format_rate};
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
    assert_eq!(img.get_pixel(68, 60).0, DARK_CLI.bar_green); // CPU filled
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
