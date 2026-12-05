//! Fixed-position 480x480 dashboard: PC metrics on top, AI context below.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, Local, Timelike, Utc};
use image::{Rgb, RgbImage};

use crate::collectors::local_insights::{format_compact_tokens, format_countdown};
use crate::models::{
    ActivityState, AiAppId, AiAppStatus, ConnectionState, DashboardProfile, GithubActivity,
    NowPlaying, PlaybackState, QuotaWindow, SystemTelemetry, ThemeMode, ToolId, ToolStatus,
};
use crate::renderer::pixels::{
    clip_with_ellipsis, draw_hline, fill_rect, mix, to_single_line, Color, FontEngine,
    TerminalPalette, DARK_CLI, WHITE_CLI,
};
use crate::renderer::terminal::{draw_activity_band, typed_prefix};

const RIGHT: i32 = 468;
const PC_ROW_TOP: i32 = 56;
const PC_ROW_STEP: i32 = 22;
const AI_ROW_TOP: i32 = 196;
const AI_ROW_STEP: i32 = 58;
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

pub const TITLE: &str = "WORKSTATION";
/// AI applications shown in the LLM section.
pub const AI_ROWS: usize = 2;

/// Dark theme of the dashboard: the terminal palette with bright grays, readable on the
/// panel in daylight (the terminal view and Python keep `DARK_CLI`).
pub const DASHBOARD_DARK: TerminalPalette = TerminalPalette {
    text: [255, 255, 255],
    secondary: [235, 235, 235],
    muted: [215, 215, 215],
    divider: [140, 140, 140],
    bar_muted_dim: [150, 150, 150],
    ..DARK_CLI
};

/// Fill color of column `i` of a `width`-px bar in its own color: a dark tint up to 25%,
/// then a linear ramp to `base` at 80%, then towards the text color (35% at the end).
pub fn tint_color(base: Color, i: i32, width: i32, pal: &TerminalPalette) -> Color {
    let (pos, w) = (i64::from(i) * 100, i64::from(width.max(1)));
    // On a dark background the tint starts brighter, so bars read in daylight.
    let floor = if pal.bg.iter().map(|&c| u32::from(c)).sum::<u32>() < 3 * 128 {
        65
    } else {
        30
    };
    let dark = mix(pal.bg, base, floor, 100);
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
    fonts.draw_text(img, 40, 6, TITLE, 21.0, true, pal.coral);
    let title_end = 40 + fonts.measure_text(TITLE, 21.0, true);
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

/// One row of the AI block: a hook-driven tool or another AI application.
#[derive(Debug, Clone, Copy)]
pub enum AiRow<'a> {
    Tool(&'a ToolStatus),
    App(&'a AiAppStatus),
}

impl AiRow<'_> {
    /// Tie-break order: Claude, OpenCode, Codex, Grok, Cursor, Antigravity.
    fn rank(&self) -> u8 {
        match self {
            AiRow::Tool(s) => match s.tool_id {
                ToolId::ClaudeCode => 0,
                ToolId::Cursor => 4,
                ToolId::Antigravity => 5,
            },
            AiRow::App(a) => match a.app {
                AiAppId::OpenCode => 1,
                AiAppId::Codex => 2,
                AiAppId::Grok => 3,
            },
        }
    }

    fn thinking(&self) -> bool {
        match self {
            AiRow::Tool(s) => s.activity == ActivityState::Thinking,
            AiRow::App(a) => a.thinking,
        }
    }

    fn last_activity(&self) -> Option<DateTime<Utc>> {
        match self {
            AiRow::Tool(s) => s.details.last_activity_at.max(s.activity_since),
            AiRow::App(a) => a.last_activity_at,
        }
    }
}

/// Up to 3 rows active in the last 24 h, most recent first (thinking counts as `now`).
pub fn select_ai_rows<'a>(
    tools: &'a BTreeMap<ToolId, ToolStatus>,
    apps: &'a [AiAppStatus],
    profile: &DashboardProfile,
    now: DateTime<Utc>,
) -> Vec<AiRow<'a>> {
    let since = now - chrono::Duration::hours(24);
    let mut rows: Vec<(DateTime<Utc>, AiRow<'a>)> = tools
        .values()
        .filter(|s| profile.enabled_tools.contains(&s.tool_id))
        .map(AiRow::Tool)
        .chain(apps.iter().map(AiRow::App))
        .filter_map(|row| {
            let at = if row.thinking() {
                now
            } else {
                // Small clock skew counts as now; a time far ahead is not trusted.
                let t = row.last_activity()?;
                if t > now + Duration::minutes(5) {
                    return None;
                }
                t.min(now)
            };
            (at >= since).then_some((at, row))
        })
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.rank().cmp(&b.1.rank())));
    rows.into_iter().take(AI_ROWS).map(|(_, row)| row).collect()
}

fn app_color(app: AiAppId, pal: &TerminalPalette) -> Color {
    match app {
        AiAppId::OpenCode => pal.teal,
        AiAppId::Codex => pal.secondary,
        AiAppId::Grok => pal.gold_label,
    }
}

/// `2s`, `5m`, `3h`.
fn ago(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = (now - at).num_seconds().max(0);
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m", secs / 60),
        _ => format!("{}h", secs / 3600),
    }
}

/// What a row shows, independent of where it came from.
struct AiView<'a> {
    name: &'static str,
    color: Color,
    dimmed: bool,
    model: Option<&'a str>,
    thinking: bool,
    action: Option<&'a str>,
    last_activity_at: Option<DateTime<Utc>>,
    bar_percent: Option<f64>,
    bar_text: String,
    primary: Option<&'a QuotaWindow>,
    secondary: Option<&'a QuotaWindow>,
    tok_per_sec: Option<f64>,
    server: Option<&'a str>,
}

fn view<'a>(row: &AiRow<'a>, now: DateTime<Utc>, pal: &TerminalPalette) -> AiView<'a> {
    match *row {
        AiRow::Tool(s) => {
            let d = &s.details;
            let quota_bar = s.tool_id != ToolId::ClaudeCode;
            let (bar_percent, bar_text) = if quota_bar {
                let p = s.primary_quota.as_ref().and_then(|q| q.used_percent);
                (
                    p,
                    p.map_or_else(|| "--".into(), |p| format!("cuota {p:.0}%")),
                )
            } else {
                let p = d.context_used_percent;
                let tokens = d
                    .context_tokens_text
                    .as_deref()
                    .and_then(|t| t.split('/').next())
                    .unwrap_or("");
                let text = p.map_or_else(
                    || "--".into(),
                    |p| format!("{p:.0}% {tokens}").trim_end().to_string(),
                );
                (p, text)
            };
            AiView {
                name: s.tool_id.display_name(),
                color: pal.badge_bg(s.tool_id),
                dimmed: s.connection != ConnectionState::Online,
                model: Some(
                    s.active_model
                        .as_deref()
                        .unwrap_or_else(|| s.connection.as_str()),
                ),
                thinking: s.activity == ActivityState::Thinking,
                action: d.current_action.as_deref(),
                last_activity_at: d.last_activity_at,
                bar_percent,
                bar_text,
                primary: s.primary_quota.as_ref(),
                secondary: s.secondary_quota.as_ref(),
                tok_per_sec: None,
                server: None,
            }
        }
        AiRow::App(a) => {
            let percent = match (a.context_used_tokens, a.context_window) {
                (Some(used), Some(window)) if window > 0 => {
                    Some((used as f64 / window as f64 * 100.0).min(100.0))
                }
                _ => None,
            };
            let bar_text = percent.map_or_else(
                || "--".into(),
                |p| format!("{p:.0}% {}", format_compact_tokens(a.context_used_tokens)),
            );
            let recent = a
                .last_activity_at
                .is_some_and(|t| now - t < chrono::Duration::minutes(10));
            AiView {
                name: a.app.display_name(),
                color: app_color(a.app, pal),
                dimmed: !a.thinking && !recent,
                model: a.model.as_deref(),
                thinking: a.thinking,
                action: a.action.as_deref(),
                last_activity_at: a.last_activity_at,
                bar_percent: percent,
                bar_text,
                primary: a.primary_quota.as_ref(),
                secondary: a.secondary_quota.as_ref(),
                tok_per_sec: a.tok_per_sec,
                server: a.server.as_deref(),
            }
        }
    }
}

/// One AI row: name/model/state, context bar, and quotas or local server line (60 px).
#[allow(clippy::too_many_arguments)]
fn draw_ai_block(
    img: &mut RgbImage,
    fonts: &FontEngine,
    y: i32,
    row: &AiRow,
    profile: &DashboardProfile,
    anim_tick: u64,
    now: DateTime<Utc>,
    pal: &TerminalPalette,
) {
    let v = view(row, now, pal);
    let accent = v.color;
    let name_color = if v.dimmed { pal.muted } else { accent };
    fonts.draw_text(img, 12, y, v.name, 17.0, true, name_color);
    let model_x = 12 + fonts.measure_text(v.name, 17.0, true) + 8;
    if let Some(model) = v.model {
        let model = clipped(fonts, model, 13.0, 150);
        fonts.draw_text(img, model_x, y + 3, &model, 13.0, true, pal.muted);
    }

    let (state, state_color) = if v.thinking {
        let typed = typed_prefix(v.action.unwrap_or("pensando"), v.last_activity_at, now);
        (clipped(fonts, &typed, 13.0, 150), accent)
    } else {
        ("inactivo".to_string(), pal.muted)
    };
    draw_right(img, fonts, y + 3, &state, 13.0, state_color);

    draw_bracket_bar(
        img,
        fonts,
        12,
        y + 20,
        330,
        14,
        v.bar_percent,
        accent,
        v.thinking,
        anim_tick,
        pal,
    );
    let value_color = if v.bar_percent.is_some() {
        accent
    } else {
        pal.muted
    };
    draw_right(img, fonts, y + 19, &v.bar_text, 15.0, value_color);

    if v.tok_per_sec.is_some() || v.server.is_some() {
        let mut x = 12;
        if let Some(rate) = v.tok_per_sec {
            let text = format!("{rate:.0} tok/s");
            fonts.draw_text(img, x, y + 38, &text, 13.0, true, accent);
            x += fonts.measure_text(&text, 13.0, true) + 8;
        }
        let mut rest: Vec<String> = Vec::new();
        if let Some(server) = v.server {
            rest.push(server.to_string());
        }
        if let Some(at) = v.last_activity_at {
            rest.push(format!("hace {}", ago(at, now)));
        }
        let text = rest.join(" · ");
        fonts.draw_text_clipped(img, x, y + 39, &text, 12.0, true, pal.muted, RIGHT - x);
        return;
    }

    let show_reset = profile.show_reset_timers;
    let hourly = draw_quota(
        img,
        fonts,
        12,
        y + 40,
        "5H",
        pal.bar_amber,
        v.primary,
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
        v.secondary,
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

const COVER_X: i32 = 12;
const COVER_Y: i32 = 384;
const COVER_SIZE: i32 = 82;
const MEDIA_X: i32 = 106;
const MEDIA_BAR_Y: i32 = 450;
const MEDIA_BAR_W: i32 = 264;

/// `m:ss`, or `h:mm:ss` from one hour.
pub fn format_clock(sec: f64) -> String {
    let total = sec.max(0.0) as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn media_color(app: &str, pal: &TerminalPalette) -> Color {
    match app {
        "Spotify" => pal.bar_green,
        "Amazon Music" => pal.cyan_label,
        _ => pal.coral,
    }
}

/// Position now: advances while playing, frozen in pause, within the duration.
fn media_position(media: &NowPlaying, now: DateTime<Utc>) -> Option<f64> {
    let mut pos = media.position_sec?;
    if media.state == PlaybackState::Playing {
        pos += (now - media.sampled_at).num_milliseconds().max(0) as f64 / 1000.0;
    }
    Some(media.duration_sec.map_or(pos, |d| pos.min(d)).max(0.0))
}

/// Bottom block while something plays: cover, app, title, artist, progress and time.
fn draw_now_playing(
    img: &mut RgbImage,
    fonts: &FontEngine,
    media: &NowPlaying,
    now: DateTime<Utc>,
    pal: &TerminalPalette,
) {
    let color = media_color(&media.app, pal);
    draw_hline(img, 12, RIGHT, 376, pal.divider);
    match &media.cover {
        Some(cover) => {
            for (x, y, p) in cover.enumerate_pixels() {
                let (x, y) = (COVER_X + x as i32, COVER_Y + y as i32);
                if x < COVER_X + COVER_SIZE && y < COVER_Y + COVER_SIZE {
                    img.put_pixel(x as u32, y as u32, *p);
                }
            }
        }
        None => fill_rect(
            img,
            COVER_X,
            COVER_Y,
            COVER_X + COVER_SIZE - 1,
            COVER_Y + COVER_SIZE - 1,
            color,
        ),
    }

    let text_w = RIGHT - MEDIA_X;
    let mut app_w = text_w;
    if media.state == PlaybackState::Paused {
        let label = "en pausa";
        let w = fonts.measure_text(label, 13.0, true);
        draw_right(img, fonts, 386, label, 13.0, pal.muted);
        let icon_x = RIGHT - w - 14;
        fill_rect(img, icon_x, 388, icon_x + 2, 397, pal.muted);
        fill_rect(img, icon_x + 6, 388, icon_x + 8, 397, pal.muted);
        app_w = icon_x - 8 - MEDIA_X;
    }
    crate::renderer::media_icons::media_icon(&media.app).draw(img, MEDIA_X, 385);
    let name_x = MEDIA_X + 18;
    fonts.draw_text_clipped(img, name_x, 386, &media.app, 13.0, true, color, app_w - 18);
    fonts.draw_text_clipped(
        img,
        MEDIA_X,
        402,
        &media.title,
        17.0,
        true,
        pal.text,
        text_w,
    );
    if let Some(artist) = &media.artist {
        fonts.draw_text_clipped(img, MEDIA_X, 424, artist, 14.0, false, pal.muted, text_w);
    }

    let pos = media_position(media, now);
    let time = match (pos, media.duration_sec) {
        (Some(p), Some(d)) => format!("{} / {}", format_clock(p), format_clock(d)),
        (Some(p), None) => format_clock(p),
        _ => String::new(),
    };
    let time_w = fonts.measure_text(&time, 12.0, true);
    draw_right(img, fonts, 446, &time, 12.0, pal.muted);
    if let (Some(p), Some(d)) = (pos, media.duration_sec) {
        let width = MEDIA_BAR_W.min(RIGHT - time_w - 10 - MEDIA_X);
        let percent = p / d * 100.0;
        draw_tinted_bar(
            img,
            MEDIA_X,
            MEDIA_BAR_Y,
            width,
            8,
            Some(percent),
            color,
            false,
            0,
            pal,
        );
    }
}

const GITHUB_TOP: i32 = 316;
const GRID_X: i32 = 12;
const GRID_Y: i32 = 331;
const GRID_STEP: i32 = 6;
const GRID_CELL: i32 = 5;
const GRID_WEEKS: i32 = 53;

/// Contribution calendar (one column per week, Sunday on top, this week on the right)
/// and the year total, today and streak.
fn draw_github(
    img: &mut RgbImage,
    fonts: &FontEngine,
    gh: &GithubActivity,
    now: DateTime<Utc>,
    pal: &TerminalPalette,
) {
    use chrono::Datelike;
    draw_section(img, fonts, GITHUB_TOP, "GITHUB", pal.purple, pal);
    let color = |level: u8| match level {
        0 => mix(pal.bg, pal.muted, 25, 100),
        1 => mix(pal.bg, pal.bar_green, 40, 100),
        2 => mix(pal.bg, pal.bar_green, 60, 100),
        3 => mix(pal.bg, pal.bar_green, 80, 100),
        _ => pal.bar_green,
    };
    let last_row = gh.last_date.weekday().num_days_from_sunday() as i32;
    let n = gh.levels.len() as i32;
    for (i, &level) in gh.levels.iter().enumerate() {
        let pos = (GRID_WEEKS - 1) * 7 + last_row - (n - 1 - i as i32);
        if pos < 0 {
            continue;
        }
        let (col, row) = (pos / 7, pos % 7);
        let x = GRID_X + col * GRID_STEP;
        let y = GRID_Y + row * GRID_STEP;
        fill_rect(
            img,
            x,
            y,
            x + GRID_CELL - 1,
            y + GRID_CELL - 1,
            color(level),
        );
    }
    let stats_x = GRID_X + GRID_WEEKS * GRID_STEP + 12;
    let (today, streak) =
        crate::collectors::github::today_and_streak(gh, now.with_timezone(&Local).date_naive());
    let lines = [
        (format!("{} / año", gh.total), pal.text),
        (format!("hoy {today}"), pal.bar_green),
        (format!("racha {streak}d"), pal.muted),
    ];
    for (k, (text, c)) in lines.iter().enumerate() {
        let y = GRID_Y - 3 + 13 * k as i32;
        fonts.draw_text_clipped(img, stats_x, y, text, 12.0, true, *c, RIGHT - stats_x);
    }
}

/// Render the dashboard at a fixed instant (deterministic for tests).
#[allow(clippy::too_many_arguments)]
pub fn render_dashboard_at(
    fonts: &FontEngine,
    tools: &BTreeMap<ToolId, ToolStatus>,
    telemetry: &SystemTelemetry,
    apps: &[AiAppStatus],
    media: Option<&NowPlaying>,
    github: Option<&GithubActivity>,
    profile: &DashboardProfile,
    anim_tick: u64,
    now: DateTime<Utc>,
) -> RgbImage {
    let pal = match profile.theme {
        ThemeMode::White => &WHITE_CLI,
        ThemeMode::Dark => &DASHBOARD_DARK,
    };
    let mut img = RgbImage::from_pixel(480, 480, Rgb(pal.bg));
    draw_header(&mut img, fonts, now, pal);
    draw_pc(&mut img, fonts, telemetry, pal);
    let rows = select_ai_rows(tools, apps, profile, now);
    if !rows.is_empty() {
        draw_section(&mut img, fonts, 175, "LLM · CTX", pal.blue_label, pal);
    }
    for (i, row) in rows.iter().enumerate() {
        let y = AI_ROW_TOP + AI_ROW_STEP * i as i32;
        draw_ai_block(&mut img, fonts, y, row, profile, anim_tick, now, pal);
    }
    if let Some(gh) = github {
        draw_github(&mut img, fonts, gh, now, pal);
    }
    if let Some(media) = media {
        draw_now_playing(&mut img, fonts, media, now, pal);
    } else if profile.enabled_tools.contains(&ToolId::ClaudeCode) {
        let fallback = ToolStatus::default_for(ToolId::ClaudeCode);
        let claude = tools.get(&ToolId::ClaudeCode).unwrap_or(&fallback);
        draw_today(&mut img, fonts, claude, pal);
    }
    img
}
