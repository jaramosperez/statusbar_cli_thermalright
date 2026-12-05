//! Fixed-position 480x480 dashboard: PC metrics on top, AI context below.

use std::collections::BTreeMap;

use chrono::{DateTime, Local, Timelike, Utc};
use image::{Rgb, RgbImage};

use crate::models::{DashboardProfile, SystemTelemetry, ThemeMode, ToolId, ToolStatus};
use crate::renderer::pixels::{
    bar_colors, draw_hline, draw_pixel_bar, fill_rect, Color, FontEngine, TerminalPalette,
    DARK_CLI, WHITE_CLI,
};

const RIGHT: i32 = 468;
const PC_ROW_TOP: i32 = 56;
const PC_ROW_STEP: i32 = 22;
const GIB: f64 = (1u64 << 30) as f64;

/// `800 KB/s` below 1 MiB/s, `12.4 MB/s` above.
pub fn format_rate(bps: Option<u64>) -> String {
    match bps {
        None => "--".to_string(),
        Some(v) if v < 1 << 20 => format!("{:.0} KB/s", v as f64 / 1024.0),
        Some(v) => format!("{:.1} MB/s", v as f64 / (1u64 << 20) as f64),
    }
}

fn gib(bytes: u64) -> String {
    let text = format!("{:.1}", bytes as f64 / GIB);
    text.strip_suffix(".0").map(str::to_string).unwrap_or(text)
}

/// `26/32G`.
pub fn format_gib_pair(used_bytes: Option<u64>, total_bytes: Option<u64>) -> String {
    match (used_bytes, total_bytes) {
        (Some(used), Some(total)) => format!("{}/{}G", gib(used), gib(total)),
        _ => "--".to_string(),
    }
}

fn draw_right(img: &mut RgbImage, fonts: &FontEngine, y: i32, text: &str, size: f32, color: Color) {
    let width = fonts.measure_text(text, size, true);
    fonts.draw_text(img, RIGHT - width, y, text, size, true, color);
}

/// `[` pixel bar `]`, like the single-tool HUD.
#[allow(clippy::too_many_arguments)]
fn draw_bracket_bar(
    img: &mut RgbImage,
    fonts: &FontEngine,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    percent: Option<f64>,
    is_thinking: bool,
    anim_tick: u64,
    pal: &TerminalPalette,
) {
    let size = (height + 4) as f32;
    fonts.draw_text(img, x, y - 3, "[", size, true, pal.muted);
    draw_pixel_bar(
        img,
        x + 10,
        y,
        width - 20,
        height,
        percent,
        is_thinking,
        anim_tick,
        pal,
    );
    fonts.draw_text(img, x + width - 8, y - 3, "]", size, true, pal.muted);
}

/// `▪ TITLE ───────`.
fn draw_section(
    img: &mut RgbImage,
    fonts: &FontEngine,
    y: i32,
    title: &str,
    color: Color,
    pal: &TerminalPalette,
) {
    fill_rect(img, 12, y + 4, 19, y + 11, color);
    fonts.draw_text(img, 26, y, title, 15.0, true, color);
    let end = 26 + fonts.measure_text(title, 15.0, true);
    draw_hline(img, end + 8, RIGHT, y + 8, pal.divider);
}

fn draw_header(img: &mut RgbImage, fonts: &FontEngine, now: DateTime<Utc>, pal: &TerminalPalette) {
    draw_hline(img, 12, 22, 17, pal.divider);
    fonts.draw_text(img, 26, 8, "|", 16.0, true, pal.muted);
    fonts.draw_text(img, 40, 6, "MI PANEL", 21.0, true, pal.coral);
    let title_end = 40 + fonts.measure_text("MI PANEL", 21.0, true);
    fonts.draw_text(img, title_end + 8, 8, "|", 16.0, true, pal.muted);

    let clock = now.with_timezone(&Local).format("%H:%M").to_string();
    let clock_x = RIGHT - fonts.measure_text(&clock, 16.0, true);
    fonts.draw_text(img, clock_x, 8, &clock, 16.0, true, pal.muted);
    // Heartbeat: on every other wall-clock second, so it also ticks at idle fps.
    let beat = if now.second().is_multiple_of(2) {
        pal.bar_green
    } else {
        pal.divider
    };
    fill_rect(img, clock_x - 9, 13, clock_x - 6, 16, beat);
    draw_hline(img, title_end + 20, clock_x - 14, 17, pal.divider);
}

fn percent_text(percent: Option<f64>, temp_c: Option<f64>) -> String {
    match (percent, temp_c) {
        (None, _) => "--".to_string(),
        (Some(p), None) => format!("{p:.0}%"),
        (Some(p), Some(t)) => format!("{p:.0}%  {t:.0}°C"),
    }
}

fn draw_pc(img: &mut RgbImage, fonts: &FontEngine, t: &SystemTelemetry, pal: &TerminalPalette) {
    draw_section(img, fonts, 38, "PC", pal.purple, pal);

    let ram_text = match t.ram_percent {
        Some(p) => format!(
            "{p:.0}%  {}",
            format_gib_pair(t.ram_used_bytes, t.ram_total_bytes)
        ),
        None => "--".to_string(),
    };
    let vram = t
        .gpu_mem_used_mib
        .zip(t.gpu_mem_total_mib)
        .filter(|(_, total)| *total > 0);
    let vram_percent = vram.map(|(used, total)| used as f64 / total as f64 * 100.0);
    let vram_text = format_gib_pair(
        vram.map(|(used, _)| used << 20),
        vram.map(|(_, total)| total << 20),
    );

    let rows = [
        (
            "CPU",
            t.cpu_percent,
            percent_text(t.cpu_percent, t.cpu_temp_c),
        ),
        (
            "GPU",
            t.gpu_percent,
            percent_text(t.gpu_percent, t.gpu_temp_c),
        ),
        ("RAM", t.ram_percent, ram_text),
        ("VRAM", vram_percent, vram_text),
    ];
    for (i, (label, percent, value)) in rows.into_iter().enumerate() {
        let y = PC_ROW_TOP + PC_ROW_STEP * i as i32;
        fonts.draw_text(img, 12, y - 1, label, 15.0, true, pal.text);
        draw_bracket_bar(img, fonts, 58, y, 290, 14, percent, false, 0, pal);
        let color = if percent.is_some() {
            bar_colors(percent, pal).0
        } else {
            pal.muted
        };
        draw_right(img, fonts, y - 1, &value, 15.0, color);
    }

    let y = PC_ROW_TOP + PC_ROW_STEP * 4;
    fonts.draw_text(img, 12, y, "RED", 15.0, true, pal.text);
    let down = format!("↓ {}", format_rate(t.net_down_bps));
    fonts.draw_text(img, 68, y, &down, 15.0, true, pal.blue_label);
    let up = format!("↑ {}", format_rate(t.net_up_bps));
    fonts.draw_text(img, 190, y, &up, 15.0, true, pal.purple);
    let peak = t.net_history.iter().copied().max().unwrap_or(0);
    let base = y + 16;
    for (i, &v) in t.net_history.iter().take(24).enumerate() {
        if v == 0 || peak == 0 {
            continue;
        }
        let h = (v.saturating_mul(16) / peak).max(1) as i32;
        let x = 300 + i as i32 * 7;
        fill_rect(img, x, base - h, x + 4, base - 1, pal.blue_label);
    }
}

/// Render the dashboard at a fixed instant (deterministic for tests).
pub fn render_dashboard_at(
    fonts: &FontEngine,
    _tools: &BTreeMap<ToolId, ToolStatus>,
    telemetry: &SystemTelemetry,
    profile: &DashboardProfile,
    _anim_tick: u64,
    now: DateTime<Utc>,
) -> RgbImage {
    let pal = match profile.theme {
        ThemeMode::White => &WHITE_CLI,
        ThemeMode::Dark => &DARK_CLI,
    };
    let mut img = RgbImage::from_pixel(480, 480, Rgb(pal.bg));
    draw_header(&mut img, fonts, now, pal);
    draw_pc(&mut img, fonts, telemetry, pal);
    img
}
