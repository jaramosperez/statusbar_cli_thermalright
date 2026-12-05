//! 480x480 CanvasRenderer dispatching across Terminal, Overview, Focus, and Hybrid modes.

pub mod cards;
pub mod dashboard;
pub mod media_icons;
pub mod pixels;
pub mod terminal;

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use image::RgbImage;

use crate::models::{
    AiAppStatus, DashboardProfile, GithubActivity, LayoutMode, NowPlaying, SystemTelemetry, ToolId,
    ToolStatus,
};
use crate::renderer::cards::{render_focus, render_hybrid, render_overview, IconCache};
use crate::renderer::dashboard::render_dashboard_at;
use crate::renderer::pixels::FontEngine;
use crate::renderer::terminal::render_terminal_at;

/// Dispatches `DashboardProfile.layout` to the matching 480x480 renderer
/// (Python `renderer.canvas.CanvasRenderer`).
#[derive(Clone)]
pub struct CanvasRenderer {
    fonts: FontEngine,
    icons: IconCache,
}

impl Default for CanvasRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasRenderer {
    pub fn new() -> Self {
        Self {
            fonts: FontEngine::load(),
            icons: IconCache::default(),
        }
    }

    pub fn render(
        &self,
        tools: &BTreeMap<ToolId, ToolStatus>,
        telemetry: &SystemTelemetry,
        profile: &DashboardProfile,
        anim_tick: u64,
    ) -> RgbImage {
        self.render_at(tools, telemetry, profile, anim_tick, Utc::now())
    }

    /// Render at a fixed instant (deterministic output for tests and comparisons).
    pub fn render_at(
        &self,
        tools: &BTreeMap<ToolId, ToolStatus>,
        telemetry: &SystemTelemetry,
        profile: &DashboardProfile,
        anim_tick: u64,
        now: DateTime<Utc>,
    ) -> RgbImage {
        self.render_with_apps(tools, telemetry, &[], None, None, profile, anim_tick, now)
    }

    /// Like `render_at`, plus the AI applications that are not `ToolId`s and what is
    /// playing (dashboard only).
    #[allow(clippy::too_many_arguments)]
    pub fn render_with_apps(
        &self,
        tools: &BTreeMap<ToolId, ToolStatus>,
        telemetry: &SystemTelemetry,
        apps: &[AiAppStatus],
        media: Option<&NowPlaying>,
        github: Option<&GithubActivity>,
        profile: &DashboardProfile,
        anim_tick: u64,
        now: DateTime<Utc>,
    ) -> RgbImage {
        let (fonts, icons) = (&self.fonts, &self.icons);
        match profile.layout {
            LayoutMode::Terminal => {
                render_terminal_at(fonts, tools, telemetry, profile, anim_tick, now)
            }
            LayoutMode::Overview => render_overview(fonts, icons, tools, profile, anim_tick, now),
            LayoutMode::Focus => render_focus(fonts, icons, tools, profile, anim_tick, now),
            LayoutMode::Hybrid => {
                render_hybrid(fonts, icons, tools, telemetry, profile, anim_tick, now)
            }
            LayoutMode::Dashboard => render_dashboard_at(
                fonts, tools, telemetry, apps, media, github, profile, anim_tick, now,
            ),
        }
    }
}
