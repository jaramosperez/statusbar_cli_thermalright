//! 480x480 CanvasRenderer dispatching across Terminal, Overview, Focus, and Hybrid modes.

pub mod pixels;
pub mod terminal;

use std::collections::BTreeMap;

use image::RgbImage;

use crate::models::{
    DashboardProfile, LayoutMode, SystemTelemetry, TerminalViewMode, ToolId, ToolStatus,
};
use crate::renderer::pixels::FontEngine;
use crate::renderer::terminal::render_terminal;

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
        let mut effective = profile.clone();
        match profile.layout {
            LayoutMode::Terminal => {
                render_terminal(&self.fonts, tools, telemetry, &effective, anim_tick)
            }
            LayoutMode::Overview => {
                effective.terminal_view = TerminalViewMode::Multi;
                effective.show_pc_telemetry = false;
                render_terminal(&self.fonts, tools, telemetry, &effective, anim_tick)
            }
            LayoutMode::Focus => {
                effective.terminal_view = TerminalViewMode::Detail;
                render_terminal(&self.fonts, tools, telemetry, &effective, anim_tick)
            }
            LayoutMode::Hybrid => {
                effective.terminal_view = TerminalViewMode::Multi;
                effective.show_pc_telemetry = true;
                render_terminal(&self.fonts, tools, telemetry, &effective, anim_tick)
            }
        }
    }
}
