//! Renderer invariants. Visual parity with Python is checked by scripts/render_parity.py.

use std::collections::BTreeMap;

use chrono::{TimeZone, Utc};
use statusbar::models::{
    ActivityState, DashboardProfile, LayoutMode, SystemTelemetry, TerminalViewMode, ThemeMode,
    ToolId, ToolStatus,
};
use statusbar::renderer::CanvasRenderer;

fn tools(thinking: bool) -> BTreeMap<ToolId, ToolStatus> {
    [ToolId::ClaudeCode, ToolId::Cursor, ToolId::Antigravity]
        .into_iter()
        .map(|tid| {
            let mut st = ToolStatus::default_for(tid);
            if thinking && tid == ToolId::ClaudeCode {
                st.activity = ActivityState::Thinking;
            }
            (tid, st)
        })
        .collect()
}

#[test]
fn frames_are_480x480_and_deterministic_at_a_fixed_instant() {
    let renderer = CanvasRenderer::new();
    let now = Utc.with_ymd_and_hms(2026, 11, 30, 15, 7, 42).unwrap();
    let telemetry = SystemTelemetry::default();
    for layout in [
        LayoutMode::Terminal,
        LayoutMode::Overview,
        LayoutMode::Focus,
        LayoutMode::Hybrid,
        LayoutMode::Dashboard,
    ] {
        for theme in [ThemeMode::Dark, ThemeMode::White] {
            for view in [
                TerminalViewMode::Auto,
                TerminalViewMode::Multi,
                TerminalViewMode::Detail,
            ] {
                let profile = DashboardProfile {
                    layout,
                    theme,
                    terminal_view: view,
                    ..Default::default()
                };
                let a = renderer.render_at(&tools(true), &telemetry, &profile, 3, now);
                let b = renderer.render_at(&tools(true), &telemetry, &profile, 3, now);
                assert_eq!(a.dimensions(), (480, 480));
                assert_eq!(a.as_raw(), b.as_raw(), "{layout:?}/{theme:?}/{view:?}");
            }
        }
    }
}

#[test]
fn thinking_animation_changes_frames_between_ticks() {
    let renderer = CanvasRenderer::new();
    let now = Utc.with_ymd_and_hms(2026, 11, 30, 15, 7, 42).unwrap();
    let profile = DashboardProfile::default();
    let t = SystemTelemetry::default();
    let f0 = renderer.render_at(&tools(true), &t, &profile, 0, now);
    let f1 = renderer.render_at(&tools(true), &t, &profile, 1, now);
    assert_ne!(
        f0.as_raw(),
        f1.as_raw(),
        "spinner/dots should animate while thinking"
    );
}

#[test]
fn every_layout_renders_with_no_enabled_tools() {
    let renderer = CanvasRenderer::new();
    let now = Utc.with_ymd_and_hms(2026, 11, 30, 15, 7, 42).unwrap();
    for layout in [
        LayoutMode::Terminal,
        LayoutMode::Overview,
        LayoutMode::Focus,
        LayoutMode::Hybrid,
        LayoutMode::Dashboard,
    ] {
        let profile = DashboardProfile {
            layout,
            enabled_tools: vec![],
            ..Default::default()
        };
        let img = renderer.render_at(&tools(false), &SystemTelemetry::default(), &profile, 0, now);
        assert_eq!(img.dimensions(), (480, 480), "{layout:?}");
    }
}
