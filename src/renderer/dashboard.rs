//! Fixed-position 480x480 dashboard: PC metrics on top, AI context below.

use std::collections::BTreeMap;

use chrono::{DateTime, Local, Timelike, Utc};
use image::{Rgb, RgbImage};

use crate::collectors::local_insights::{format_compact_tokens, format_countdown};
use crate::models::{
    ActivityState, ConnectionState, DashboardProfile, QuotaWindow, SystemTelemetry, ThemeMode,
    ToolId, ToolStatus,
};
use crate::renderer::pixels::{
    clip_with_ellipsis, draw_hline, fill_rect, mix, to_single_line, Color, FontEngine,
    TerminalPalette, DARK_CLI, WHITE_CLI,
};
use crate::renderer::terminal::{draw_activity_band, typed_prefix};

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

/// Fill color of column `i` of a `width`-px bar in its own color: a dark tint up to 25%,
/// then a linear ramp to `base` at 80%, then towards the text color (35% at the end).
pub fn tint_color(base: Color, i: i32, width: i32, pal: &TerminalPalette) -> Color {
    let (pos, w) = (i64::from(i) * 100, i64::from(width.max(1)));
    let dark = mix(pal.bg, base, 30, 100);
    if pos < 25 * w {
        dark
    } else if pos < 80 * w {
        mix(dark, base, pos - 25 * w, 55 * w)
    } else {
        mix(base, pal.text, (pos - 80 * w) * 35, 20 * w * 100)
    }
}

/// Like `draw_pixel_bar`, but filled with `tint_color` of `base`.
#[allow(clippy::too_many_arguments)]
fn draw_tinted_bar(
    img: &mut RgbImage,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    percent: Option<f64>,
    base: Color,
    is_thinking: bool,
    anim_tick: u64,
    pal: &TerminalPalette,
) {
    let clamped = percent.unwrap_or(0.0).clamp(0.0, 100.0);
    let mut fill_w = (f64::from(width) * clamped / 100.0) as i32;
    if clamped > 0.0 && fill_w < 4 {
        fill_w = 4;
    }
    let sweep_x =
        (is_thinking && fill_w > 12).then(|| x + ((anim_tick * 8) % fill_w as u64) as i32);
    for px in x..x + fill_w {
        let mut col = tint_color(base, px - x, width, pal);
        if sweep_x.is_some_and(|sx| (sx..sx + 12).contains(&px)) {
            col = col.map(|c| ((u16::from(c) + 255) / 2) as u8);
        }
        fill_rect(img, px, y, px, y + height - 1, col);
    }
    let dot = if percent.is_some() {
        tint_color(base, 0, width, pal)
    } else {
        pal.bar_muted_dim
    };
    let mut px = x + fill_w;
    while px < x + width {
        let x2 = (px + 1).min(x + width - 1);
        let mut py = y;
        while py < y + height {
            fill_rect(img, px, py, x2, (py + 1).min(y + height - 1), dot);
            py += 3;
        }
        px += 3;
    }
}

/// `[` tinted pixel bar `]`.
#[allow(clippy::too_many_arguments)]
fn draw_bracket_bar(
    img: &mut RgbImage,
    fonts: &FontEngine,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    percent: Option<f64>,
    base: Color,
    is_thinking: bool,
    anim_tick: u64,
    pal: &TerminalPalette,
) {
    let size = (height + 4) as f32;
    fonts.draw_text(img, x, y - 3, "[", size, true, pal.muted);
    draw_tinted_bar(
        img,
        x + 10,
        y,
        width - 20,
        height,
        percent,
        base,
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
            pal.blue_label,
            t.cpu_percent,
            percent_text(t.cpu_percent, t.cpu_temp_c),
        ),
        (
            "GPU",
            pal.purple,
            t.gpu_percent,
            percent_text(t.gpu_percent, t.gpu_temp_c),
        ),
        ("RAM", pal.cyan_label, t.ram_percent, ram_text),
        ("VRAM", pal.pink_model, vram_percent, vram_text),
    ];
    for (i, (label, base, percent, value)) in rows.into_iter().enumerate() {
        let y = PC_ROW_TOP + PC_ROW_STEP * i as i32;
        fonts.draw_text(img, 12, y - 1, label, 15.0, true, base);
        draw_bracket_bar(img, fonts, 58, y, 280, 14, percent, base, false, 0, pal);
        let color = if percent.is_some() { base } else { pal.muted };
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

fn clipped(fonts: &FontEngine, text: &str, size: f32, max_width: i32) -> String {
    clip_with_ellipsis(&to_single_line(text), max_width as f32, |t| {
        fonts.measure_text_f(t, size, true)
    })
}

/// One quota window: label, small bar, `NN% reset`.
#[allow(clippy::too_many_arguments)]
fn draw_quota(
    img: &mut RgbImage,
    fonts: &FontEngine,
    label_x: i32,
    y: i32,
    label: &str,
    label_color: Color,
    quota: Option<&QuotaWindow>,
    show_reset: bool,
    now: DateTime<Utc>,
    pal: &TerminalPalette,
) -> String {
    fonts.draw_text(img, label_x, y - 2, label, 12.0, true, label_color);
    let percent = quota.and_then(|q| q.used_percent);
    let bar_x = if label_x == 12 { 34 } else { 280 };
    draw_tinted_bar(img, bar_x, y, 110, 9, percent, label_color, false, 0, pal);
    let mut text = percent.map_or_else(|| "--".to_string(), |p| format!("{p:.0}%"));
    if let Some(resets) = quota
        .and_then(|q| q.resets_at)
        .filter(|resets| show_reset && *resets > now)
    {
        text = format!("{text} {}", format_countdown(resets, now));
    }
    text
}

/// One AI application: name/model/state, context bar, quota windows (~62 px).
#[allow(clippy::too_many_arguments)]
fn draw_ai_block(
    img: &mut RgbImage,
    fonts: &FontEngine,
    y: i32,
    status: &ToolStatus,
    profile: &DashboardProfile,
    anim_tick: u64,
    now: DateTime<Utc>,
    pal: &TerminalPalette,
) {
    let details = &status.details;
    let thinking = status.activity == ActivityState::Thinking;
    let accent = pal.badge_bg(status.tool_id);
    let name_color = if status.connection == ConnectionState::Online {
        accent
    } else {
        pal.muted
    };
    let name = status.tool_id.display_name();
    fonts.draw_text(img, 12, y, name, 17.0, true, name_color);
    let model_x = 12 + fonts.measure_text(name, 17.0, true) + 8;
    let model = status
        .active_model
        .as_deref()
        .unwrap_or_else(|| status.connection.as_str());
    let model = clipped(fonts, model, 13.0, 150);
    fonts.draw_text(img, model_x, y + 3, &model, 13.0, true, pal.muted);

    let (state, state_color) = if thinking {
        let action = details.current_action.as_deref().unwrap_or("pensando");
        let typed = typed_prefix(action, details.last_activity_at, now);
        (clipped(fonts, &typed, 13.0, 150), accent)
    } else {
        ("inactivo".to_string(), pal.muted)
    };
    draw_right(img, fonts, y + 3, &state, 13.0, state_color);

    let context = details.context_used_percent;
    draw_bracket_bar(
        img,
        fonts,
        12,
        y + 20,
        330,
        14,
        context,
        accent,
        thinking,
        anim_tick,
        pal,
    );
    let tokens = details
        .context_tokens_text
        .as_deref()
        .and_then(|t| t.split('/').next())
        .unwrap_or("");
    let value = context.map_or_else(
        || "--".to_string(),
        |p| format!("{p:.0}% {tokens}").trim_end().to_string(),
    );
    let value_color = if context.is_some() { accent } else { pal.muted };
    draw_right(img, fonts, y + 19, &value, 15.0, value_color);

    let show_reset = profile.show_reset_timers;
    let hourly = draw_quota(
        img,
        fonts,
        12,
        y + 40,
        "5H",
        pal.bar_amber,
        status.primary_quota.as_ref(),
        show_reset,
        now,
        pal,
    );
    fonts.draw_text(img, 150, y + 38, &hourly, 12.0, true, pal.muted);
    let weekly = draw_quota(
        img,
        fonts,
        250,
        y + 40,
        "SEM",
        pal.cyan_label,
        status.secondary_quota.as_ref(),
        show_reset,
        now,
        pal,
    );
    draw_right(img, fonts, y + 38, &weekly, 12.0, pal.muted);
}

/// Claude Code totals for today, shown in the bottom area.
fn draw_today(img: &mut RgbImage, fonts: &FontEngine, status: &ToolStatus, pal: &TerminalPalette) {
    let d = &status.details;
    draw_hline(img, 12, RIGHT, 376, pal.divider);
    draw_section(img, fonts, 386, "HOY", pal.bar_green, pal);

    let tokens = format!(
        "{} · {}/d · {}/m",
        format_compact_tokens(d.tokens_session),
        format_compact_tokens(d.tokens_today),
        format_compact_tokens(d.tokens_month)
    );
    fonts.draw_text(img, 12, 406, "TOK:", 16.0, true, pal.bar_green);
    fonts.draw_text_clipped(img, 60, 406, &tokens, 16.0, true, pal.text, RIGHT - 60);

    let money = |v: Option<f64>| v.map_or_else(|| "--".to_string(), |v| format!("${v:.2}"));
    let cost = format!(
        "{} · {}/d · {}/m",
        money(d.cost_session_usd),
        money(d.cost_today_usd),
        money(d.cost_month_usd)
    );
    fonts.draw_text(img, 12, 424, "USD:", 16.0, true, pal.muted);
    fonts.draw_text_clipped(img, 60, 424, &cost, 16.0, true, pal.gold_label, RIGHT - 60);

    if d.activity_buckets.is_some() {
        let thinking = status.activity == ActivityState::Thinking;
        let accent = pal.badge_bg(status.tool_id);
        draw_activity_band(img, fonts, d, pal, thinking, accent, 438);
    }
}

/// Render the dashboard at a fixed instant (deterministic for tests).
pub fn render_dashboard_at(
    fonts: &FontEngine,
    tools: &BTreeMap<ToolId, ToolStatus>,
    telemetry: &SystemTelemetry,
    profile: &DashboardProfile,
    anim_tick: u64,
    now: DateTime<Utc>,
) -> RgbImage {
    let pal = match profile.theme {
        ThemeMode::White => &WHITE_CLI,
        ThemeMode::Dark => &DARK_CLI,
    };
    let mut img = RgbImage::from_pixel(480, 480, Rgb(pal.bg));
    draw_header(&mut img, fonts, now, pal);
    draw_pc(&mut img, fonts, telemetry, pal);
    if profile.enabled_tools.contains(&ToolId::ClaudeCode) {
        draw_section(&mut img, fonts, 175, "IA · CONTEXTO", pal.blue_label, pal);
        let fallback = ToolStatus::default_for(ToolId::ClaudeCode);
        let claude = tools.get(&ToolId::ClaudeCode).unwrap_or(&fallback);
        draw_ai_block(&mut img, fonts, 196, claude, profile, anim_tick, now, pal);
        draw_today(&mut img, fonts, claude, pal);
    }
    img
}
