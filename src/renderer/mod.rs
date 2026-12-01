//! 480x480 CanvasRenderer dispatching across Terminal, Overview, Focus, and Hybrid modes.

pub mod pixels;
pub mod terminal;

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use image::RgbImage;

use crate::models::{
    DashboardProfile, LayoutMode, SystemTelemetry, TerminalViewMode, ToolId, ToolStatus,
};
use crate::renderer::pixels::FontEngine;
use crate::renderer::terminal::render_terminal_at;

#[derive(Clone)]
pub struct CanvasRenderer {
    fonts: FontEngine,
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
        let mut effective = profile.clone();
        match profile.layout {
            LayoutMode::Terminal => {
                render_terminal_at(&self.fonts, tools, telemetry, &effective, anim_tick, now)
            }
            LayoutMode::Overview => {
                effective.terminal_view = TerminalViewMode::Multi;
                effective.show_pc_telemetry = false;
                render_terminal_at(&self.fonts, tools, telemetry, &effective, anim_tick, now)
            }
            LayoutMode::Focus => {
                effective.terminal_view = TerminalViewMode::Detail;
                render_terminal_at(&self.fonts, tools, telemetry, &effective, anim_tick, now)
            }
            LayoutMode::Hybrid => {
                effective.terminal_view = TerminalViewMode::Multi;
                effective.show_pc_telemetry = true;
                render_terminal_at(&self.fonts, tools, telemetry, &effective, anim_tick, now)
            }
        }
    }
}
