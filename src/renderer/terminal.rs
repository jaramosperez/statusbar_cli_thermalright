//! Pixel-crisp Terminal CLI layout (480x480) with Auto-Adaptive Single-Agent Deep HUD.

use std::collections::BTreeMap;

use chrono::{DateTime, Local, Timelike, Utc};
use image::{Rgb, RgbImage};

use crate::collectors::local_insights::{format_compact_tokens, format_countdown};
use crate::models::{
    ActivityState, ConnectionState, DashboardProfile, QuotaWindow, SystemTelemetry,
    TerminalViewMode, ThemeMode, ToolId, ToolStatus,
};
use crate::renderer::pixels::{
    bar_colors, draw_hline, draw_pixel_bar, draw_pixel_spinner, draw_pixel_sprite, draw_vline,
    fill_rect, outline_rect, to_single_line, Color, FontEngine, TerminalPalette, DARK_CLI,
    WHITE_CLI,
};

/// Lowest y the optional ecosystem rows (P/Sk/MCP, TOK, USD) may use.
const ECO_BOTTOM: i32 = 422;
/// Last-hour activity band (sparkline + burn rate) above the status-line divider.
const BAND_TOP: i32 = 384;
const BAND_BARS_H: u64 = 28;

const IDLE_QUOTES: [(&str, &str); 3] = [
    ("Make it work, make it right, make it fast.", "Kent Beck"),
    (
        "Simplicity is prerequisite for reliability.",
        "Edsger Dijkstra",
    ),
    (
        "First, solve the problem. Then, write code.",
        "John Johnson",
    ),
];

pub fn select_single_focus_tool(
    enabled: &[ToolId],
    tools: &BTreeMap<ToolId, ToolStatus>,
    profile: &DashboardProfile,
    now: DateTime<Utc>,
) -> Option<ToolId> {
    if enabled.is_empty() || profile.terminal_view == TerminalViewMode::Multi {
        return None;
    }

    let thinking: Vec<ToolId> = enabled
        .iter()
        .copied()
        .filter(|tid| {
            tools
                .get(tid)
                .map(|s| s.activity == ActivityState::Thinking)
                .unwrap_or(false)
        })
        .collect();

    let online: Vec<ToolId> = enabled
        .iter()
        .copied()
        .filter(|tid| {
            tools
                .get(tid)
                .map(|s| s.connection == ConnectionState::Online)
                .unwrap_or(false)
        })
        .collect();

    if profile.terminal_view == TerminalViewMode::Detail {
        if let Some(&t) = thinking.first() {
            return Some(t);
        }
        if let Some(&t) = online.first() {
            return Some(t);
        }
        return enabled.first().copied();
    }

    if thinking.len() == 1 {
        return Some(thinking[0]);
    }
    if thinking.len() > 1 {
        return None;
    }

    let cooldown = profile.single_focus_cooldown_sec as i64;
    if cooldown > 0 {
        let mut recent: Vec<ToolId> = Vec::new();
        for &tid in enabled {
            if let Some(st) = tools.get(&tid) {
                if let Some(ts) = st.details.last_activity_at {
                    let age = (now - ts).num_seconds();
                    if (0..=cooldown).contains(&age) {
                        recent.push(tid);
                    }
                }
            }
        }
        if recent.len() == 1 {
            return Some(recent[0]);
        }
    }

    if online.len() == 1 {
        return Some(online[0]);
    }

    None
}

fn hourly_label_and_text(
    primary: Option<&QuotaWindow>,
    show_reset_timers: bool,
    now: DateTime<Utc>,
) -> (String, String, Option<f64>) {
    let Some(p) = primary else {
        return ("5H:".to_string(), "--%".to_string(), None);
    };
    let raw_lbl = to_single_line(&p.label).to_ascii_uppercase();
    let pct = p.used_percent;
    let pct_txt = pct.map_or_else(|| "--%".to_string(), |v| format!("{v:.0}%"));
    let mut parts = vec![pct_txt];
    if show_reset_timers {
        if let Some(resets) = p.resets_at {
            parts.push(format_countdown(resets, now));
        }
    }
    if matches!(raw_lbl.as_str(), "GEM" | "CLD" | "GPT" | "POOL") {
        parts.push(format!("({raw_lbl})"));
    } else if raw_lbl != "5H" {
        if let Some(det) = p.detail_text.as_deref() {
            parts.push(to_single_line(det));
        }
    }
    let bar_lbl = if matches!(raw_lbl.as_str(), "5H" | "GEM" | "CLD" | "GPT" | "POOL") {
        "5H:".to_string()
    } else {
        let short: String = raw_lbl.chars().take(4).collect();
        format!("{short}:")
    };
    (bar_lbl, parts.join(" · "), pct)
}

fn weekly_label_and_text(
    secondary: Option<&QuotaWindow>,
    show_reset_timers: bool,
    now: DateTime<Utc>,
) -> (String, String, Option<f64>) {
    let Some(s) = secondary else {
        return ("WK:".to_string(), "--%".to_string(), None);
    };
    let raw_lbl = to_single_line(&s.label).to_ascii_uppercase();
    let pct = s.used_percent;
    let pct_txt = pct.map_or_else(|| "--%".to_string(), |v| format!("{v:.0}%"));
    if matches!(raw_lbl.as_str(), "7D" | "WK" | "WEEK" | "WEEKLY") {
        let mut parts = vec![pct_txt];
        if show_reset_timers {
            if let Some(resets) = s.resets_at {
                parts.push(format_countdown(resets, now));
            }
        }
        return ("WK:".to_string(), parts.join(" · "), pct);
    }
    if raw_lbl == "CRD" {
        let mut parts = vec![pct_txt];
        if let Some(det) = s.detail_text.as_deref() {
            parts.push(to_single_line(det));
        }
        return ("CRD:".to_string(), parts.join(" · "), pct);
    }
    let mut parts = vec![pct_txt];
    if show_reset_timers {
        if let Some(resets) = s.resets_at {
            parts.push(format_countdown(resets, now));
        } else if let Some(det) = s.detail_text.as_deref() {
            parts.push(to_single_line(det));
        }
    } else if let Some(det) = s.detail_text.as_deref() {
        parts.push(to_single_line(det));
    }
    let short: String = raw_lbl.chars().take(4).collect();
    (format!("{short}:"), parts.join(" · "), pct)
}

fn new_canvas(bg: Color) -> RgbImage {
    RgbImage::from_pixel(480, 480, Rgb(bg))
}

pub fn render_terminal(
    fonts: &FontEngine,
    tools: &BTreeMap<ToolId, ToolStatus>,
    telemetry: &SystemTelemetry,
    profile: &DashboardProfile,
    anim_tick: u64,
) -> RgbImage {
    render_terminal_at(fonts, tools, telemetry, profile, anim_tick, Utc::now())
}

/// Render at a fixed instant. The header clock is `now` in the local time zone, so a
/// frozen `now` makes the whole frame deterministic (used by tests and comparisons).
pub fn render_terminal_at(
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
    let enabled: Vec<ToolId> = profile.enabled_tools.iter().copied().take(3).collect();
    if let Some(focus_tid) = select_single_focus_tool(&enabled, tools, profile, now) {
        render_single_hud(
            fonts, focus_tid, tools, telemetry, profile, anim_tick, pal, now,
        )
    } else {
        render_multi_cli(
            fonts, &enabled, tools, telemetry, profile, anim_tick, pal, now,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn render_single_hud(
    fonts: &FontEngine,
    focus_tid: ToolId,
    tools: &BTreeMap<ToolId, ToolStatus>,
    telemetry: &SystemTelemetry,
    profile: &DashboardProfile,
    anim_tick: u64,
    pal: &TerminalPalette,
    now: DateTime<Utc>,
) -> RgbImage {
    let mut img = new_canvas(pal.bg);
    let fallback = ToolStatus::default_for(focus_tid);
    let status = tools.get(&focus_tid).unwrap_or(&fallback);
    let details = &status.details;
    let is_thinking = status.activity == ActivityState::Thinking;
    let accent = pal.badge_bg(focus_tid);

    // 1. Header
    let local_clock = now.with_timezone(&Local).format("%H:%M").to_string();
    draw_hline(&mut img, 12, 22, 17, pal.divider);
    fonts.draw_text(&mut img, 26, 8, "|", 16.0, true, pal.muted);
    draw_pixel_sprite(&mut img, 39, 9, focus_tid, accent, 2);

    let hdr_title = format!("{} CLI", focus_tid.badge_name().to_ascii_uppercase());
    fonts.draw_text(&mut img, 61, 6, &hdr_title, 21.0, true, accent);
    let hw = fonts.measure_text(&hdr_title, 21.0, true);
    let pipe2_x = 61 + hw + 8;
    fonts.draw_text(&mut img, pipe2_x, 8, "|", 16.0, true, pal.muted);

    let clk_w = fonts.measure_text(&local_clock, 16.0, true);
    fonts.draw_text(
        &mut img,
        468 - clk_w,
        8,
        &local_clock,
        16.0,
        true,
        pal.muted,
    );
    let clock_x = 468 - clk_w;
    // Heartbeat: on every other wall-clock second, so it also ticks at idle fps.
    let beat = if now.second().is_multiple_of(2) {
        pal.bar_green
    } else {
        pal.divider
    };
    fill_rect(&mut img, clock_x - 9, 13, clock_x - 6, 16, beat);
    if pipe2_x + 14 < clock_x - 14 {
        draw_hline(&mut img, pipe2_x + 12, clock_x - 14, 17, pal.divider);
    }

    // 2. ENV row
    let y_env = 34;
    fonts.draw_text(&mut img, 12, y_env, "ENV:", 18.0, true, pal.muted);
    let model_lbl = to_single_line(
        status
            .active_model
            .as_deref()
            .unwrap_or_else(|| status.connection.as_str()),
    );
    fonts.draw_text_clipped(
        &mut img,
        58,
        y_env - 1,
        &model_lbl,
        19.0,
        true,
        pal.pink_model,
        242,
    );
    let mw = fonts.measure_text(&model_lbl, 19.0, true).min(242);
    let env_x = 58 + mw + 8;
    let mut tail_parts: Vec<String> = Vec::new();
    if let Some(ver) = details.cli_version.as_deref() {
        tail_parts.push(format!("v{ver}"));
    } else if !status.source_mode.is_empty() && status.source_mode != "none" {
        tail_parts.push(status.source_mode.to_ascii_uppercase());
    }
    if let Some(h) = details.hooks_count {
        if h > 0 {
            tail_parts.push(format!("H:{h}"));
        }
    }
    if !tail_parts.is_empty() {
        let tail = format!("| {}", tail_parts.join(" | "));
        fonts.draw_text_clipped(
            &mut img,
            env_x,
            y_env + 1,
            &tail,
            16.0,
            false,
            pal.blue_label,
            (468 - env_x).max(20),
        );
    }

    let mut y = 60;

    draw_hline(&mut img, 12, 468, y, pal.divider);
    y += 6;

    // 4. CONTEXT section (only when available)
    if let Some(ctx_pct) = details.context_used_percent {
        fill_rect(&mut img, 14, y + 6, 22, y + 14, pal.purple);
        fonts.draw_text(&mut img, 28, y, "CONTEXT:", 19.0, true, pal.purple);
        let ctx_right = match details.context_tokens_text.as_deref() {
            Some(tok) => format!("{ctx_pct:.0}% ({tok})"),
            None => format!("{ctx_pct:.0}%"),
        };
        let (ctx_fill, _) = bar_colors(Some(ctx_pct), pal);
        let cr_w = fonts.measure_text(&ctx_right, 19.0, true);
        fonts.draw_text(&mut img, 468 - cr_w, y, &ctx_right, 19.0, true, ctx_fill);
        y += 23;

        fonts.draw_text(&mut img, 12, y - 1, "[", 18.0, true, pal.text);
        draw_pixel_bar(
            &mut img,
            26,
            y + 1,
            428,
            16,
            Some(ctx_pct),
            is_thinking,
            anim_tick,
            pal,
        );
        fonts.draw_text(&mut img, 457, y - 1, "]", 18.0, true, pal.text);
        y += 24;
        draw_hline(&mut img, 12, 468, y, pal.divider);
        y += 6;
    }

    // 5. Dual Usage Bars (Hourly + Weekly / Credits)
    let (hr_lbl, hr_txt, hr_pct) = hourly_label_and_text(
        status.primary_quota.as_ref(),
        profile.show_reset_timers,
        now,
    );
    fill_rect(&mut img, 14, y + 6, 22, y + 14, pal.bar_amber);
    fonts.draw_text(&mut img, 28, y, &hr_lbl, 19.0, true, pal.bar_amber);
    let hr_lbl_w = fonts.measure_text(&hr_lbl, 19.0, true);
    let (hr_fill, _) = bar_colors(hr_pct, pal);
    let hr_val_col = if hr_pct.is_some() { hr_fill } else { pal.muted };
    let hr_max_w = (468 - (28 + hr_lbl_w + 8)).max(40);
    let hr_w = fonts.measure_text(&hr_txt, 18.0, true).min(hr_max_w);
    fonts.draw_text_clipped(
        &mut img,
        468 - hr_w,
        y + 1,
        &hr_txt,
        18.0,
        true,
        hr_val_col,
        hr_max_w,
    );
    y += 23;

    fonts.draw_text(&mut img, 12, y - 1, "[", 18.0, true, pal.text);
    draw_pixel_bar(
        &mut img,
        26,
        y + 1,
        428,
        16,
        hr_pct,
        is_thinking,
        anim_tick,
        pal,
    );
    fonts.draw_text(&mut img, 457, y - 1, "]", 18.0, true, pal.text);
    y += 24;

    let (wk_lbl, wk_txt, wk_pct) = weekly_label_and_text(
        status.secondary_quota.as_ref(),
        profile.show_reset_timers,
        now,
    );
    fill_rect(&mut img, 14, y + 6, 22, y + 14, pal.cyan_label);
    fonts.draw_text(&mut img, 28, y, &wk_lbl, 19.0, true, pal.cyan_label);
    let wk_lbl_w = fonts.measure_text(&wk_lbl, 19.0, true);
    let (wk_fill, _) = bar_colors(wk_pct, pal);
    let wk_val_col = if wk_pct.is_some() { wk_fill } else { pal.muted };
    let wk_max_w = (468 - (28 + wk_lbl_w + 8)).max(40);
    let wk_w = fonts.measure_text(&wk_txt, 18.0, true).min(wk_max_w);
    fonts.draw_text_clipped(
        &mut img,
        468 - wk_w,
        y + 1,
        &wk_txt,
        18.0,
        true,
        wk_val_col,
        wk_max_w,
    );
    y += 23;

    fonts.draw_text(&mut img, 12, y - 1, "[", 18.0, true, pal.text);
    draw_pixel_bar(
        &mut img,
        26,
        y + 1,
        428,
        16,
        wk_pct,
        is_thinking,
        anim_tick,
        pal,
    );
    fonts.draw_text(&mut img, 457, y - 1, "]", 18.0, true, pal.text);
    y += 24;

    draw_hline(&mut img, 12, 468, y, pal.divider);
    y += 6;

    // 6. Live Activity or Quote
    if is_thinking {
        draw_pixel_spinner(&mut img, 14, y + 6, anim_tick, pal.coral, 2);
        let dots = ".".repeat(((anim_tick as usize) % 3) + 1);
        let elapsed_txt = status
            .activity_since
            .map(|s| format!(" ({}s)", (now - s).num_seconds().max(0)))
            .unwrap_or_default();
        let hdr = format!("Deliberating{dots}{elapsed_txt}");
        fonts.draw_text_clipped(&mut img, 34, y, &hdr, 21.0, true, pal.coral, 468 - 34);
        draw_vline(&mut img, 18, y + 24, y + 39, pal.muted);
        draw_hline(&mut img, 18, 32, y + 39, pal.muted);
        let act_detail = typed_prefix(
            details
                .current_action
                .as_deref()
                .unwrap_or("Streaming response"),
            details.last_activity_at,
            now,
        );
        fonts.draw_text_clipped(
            &mut img,
            38,
            y + 29,
            &act_detail,
            18.0,
            false,
            pal.secondary,
            468 - 38,
        );
    } else if profile.show_terminal_quote {
        let q_idx = ((now.timestamp().max(0) / 300) as usize) % IDLE_QUOTES.len();
        let (q_text, q_author) = IDLE_QUOTES[q_idx];
        fill_rect(&mut img, 14, y + 6, 22, y + 14, pal.bar_amber);
        fonts.draw_text_clipped(
            &mut img,
            30,
            y + 1,
            &format!("\"{q_text}\""),
            18.0,
            false,
            pal.bar_green,
            468 - 30,
        );
        fonts.draw_text_clipped(
            &mut img,
            30,
            y + 29,
            &format!("-- {q_author}"),
            16.0,
            false,
            pal.gold_label,
            468 - 30,
        );
    } else {
        let is_online = status.connection == ConnectionState::Online;
        let has_cached = hr_pct.is_some() || wk_pct.is_some();
        let dot_col = if is_online {
            pal.dot_online
        } else {
            pal.dot_stale
        };
        fill_rect(&mut img, 14, y + 6, 22, y + 14, dot_col);
        let state_hdr = if is_online {
            "Ready (idle)".to_string()
        } else if status.connection == ConnectionState::Stale && has_cached {
            "Cached (idle)".to_string()
        } else {
            status
                .error_message
                .clone()
                .unwrap_or_else(|| status.connection.as_str().to_string())
        };
        fonts.draw_text_clipped(&mut img, 30, y, &state_hdr, 21.0, true, pal.text, 468 - 30);
        draw_vline(&mut img, 18, y + 24, y + 39, pal.muted);
        draw_hline(&mut img, 18, 32, y + 39, pal.muted);
        let sub_idle = if let Some(last) = details.last_activity_at {
            format!("Active {}s ago", (now - last).num_seconds().max(0))
        } else if status.connection == ConnectionState::Stale && has_cached {
            "Last-known quota · polling local state".to_string()
        } else {
            "Listening on local hooks / RPC".to_string()
        };
        fonts.draw_text_clipped(
            &mut img,
            38,
            y + 29,
            &sub_idle,
            18.0,
            false,
            pal.secondary,
            468 - 38,
        );
    }
    y += 56;

    // 7. Optional Ecosystem, Tokens & USD Costs (omit zeros / duplicates)
    let mut eco_parts = Vec::new();
    for (lbl, cnt) in [
        ("P", details.plugins_count),
        ("Sk", details.skills_count),
        ("Ag", details.agents_count),
        ("MCP", details.mcps_count),
    ] {
        if let Some(c) = cnt {
            if c > 0 {
                eco_parts.push(format!("{lbl}:{c}"));
            }
        }
    }
    let has_tokens = [
        details.tokens_session,
        details.tokens_today,
        details.tokens_month,
    ]
    .iter()
    .any(|v| v.unwrap_or(0) > 0);
    let has_usd = [
        details.cost_session_usd,
        details.cost_today_usd,
        details.cost_month_usd,
    ]
    .iter()
    .any(Option::is_some);

    let has_band = details.activity_buckets.is_some();
    let eco_bottom = if has_band { BAND_TOP - 4 } else { ECO_BOTTOM };
    if (!eco_parts.is_empty() || has_tokens || has_usd) && y + 24 <= eco_bottom {
        draw_hline(&mut img, 12, 468, y, pal.divider);
        y += 6;

        if !eco_parts.is_empty() && y + 20 <= eco_bottom {
            fill_rect(&mut img, 14, y + 5, 22, y + 13, pal.purple);
            fonts.draw_text_clipped(
                &mut img,
                28,
                y,
                &eco_parts.join(" | "),
                16.0,
                true,
                pal.cyan_label,
                468 - 28,
            );
            y += 24;
        }

        if has_tokens && y + 22 <= eco_bottom {
            fonts.draw_text(&mut img, 12, y, "TOK:", 18.0, true, pal.bar_green);
            let mut tp = Vec::new();
            if details.tokens_session.unwrap_or(0) > 0 {
                tp.push(format_compact_tokens(details.tokens_session));
            }
            if details.tokens_today.unwrap_or(0) > 0 {
                tp.push(format!("{}/d", format_compact_tokens(details.tokens_today)));
            }
            if details.tokens_month.unwrap_or(0) > 0 {
                tp.push(format!("{}/m", format_compact_tokens(details.tokens_month)));
            }
            fonts.draw_text_clipped(
                &mut img,
                60,
                y,
                &tp.join(" · "),
                18.0,
                false,
                pal.text,
                468 - 60,
            );
            y += 26;
        }

        if has_usd && y + 22 <= eco_bottom {
            fonts.draw_text(&mut img, 12, y, "USD:", 18.0, true, pal.secondary);
            let mut cp = Vec::new();
            if let Some(v) = details.cost_session_usd {
                cp.push(format!("${v:.2}"));
            }
            if let Some(v) = details.cost_today_usd {
                cp.push(format!("${v:.2}/d"));
            }
            if let Some(v) = details.cost_month_usd {
                cp.push(format!("${v:.2}/m"));
            }
            fonts.draw_text_clipped(
                &mut img,
                60,
                y,
                &cp.join(" · "),
                18.0,
                true,
                pal.gold_label,
                468 - 60,
            );
        }
    }

    if has_band {
        draw_activity_band(&mut img, fonts, details, pal, is_thinking, accent, BAND_TOP);
    }

    // 8. Anchored Bottom: PC Telemetry
    draw_hline(&mut img, 12, 468, 426, pal.divider);
    let fps = if is_thinking {
        profile.active_fps
    } else {
        profile.idle_fps
    };
    let mode_desc = match profile.output_mode {
        crate::models::OutputMode::DirectHardware => "usb",
        crate::models::OutputMode::TrccCoexist => "trcc",
    };
    fonts.draw_text(&mut img, 12, 436, ">>", 18.0, true, pal.purple);
    let left_bot = format!("{mode_desc}·{fps}f");
    fonts.draw_text(&mut img, 38, 436, &left_bot, 18.0, true, pal.purple);
    let lb_w = fonts.measure_text(&left_bot, 18.0, true);

    let right_bot = if profile.show_pc_telemetry {
        let cpu = telemetry
            .cpu_percent
            .map_or_else(|| "--".into(), |v| format!("{v:.0}%"));
        let ram = telemetry
            .ram_percent
            .map_or_else(|| "--".into(), |v| format!("{v:.0}%"));
        if let Some(temp) = telemetry.cpu_temp_c {
            format!("CPU {cpu} {temp:.0}°C · RAM {ram}")
        } else {
            format!("CPU {cpu} · RAM {ram}")
        }
    } else {
        "(auto hud)".to_string()
    };
    fonts.draw_text_clipped(
        &mut img,
        38 + lb_w + 10,
        438,
        &right_bot,
        16.0,
        true,
        pal.muted,
        (468 - (38 + lb_w + 10)).max(10),
    );

    img
}

#[allow(clippy::too_many_arguments)]
fn render_multi_cli(
    fonts: &FontEngine,
    enabled: &[ToolId],
    tools: &BTreeMap<ToolId, ToolStatus>,
    telemetry: &SystemTelemetry,
    profile: &DashboardProfile,
    anim_tick: u64,
    pal: &TerminalPalette,
    now: DateTime<Utc>,
) -> RgbImage {
    let mut img = new_canvas(pal.bg);
    let local_clock = now.with_timezone(&Local).format("%H:%M").to_string();

    fill_rect(&mut img, 12, 6, 132, 34, pal.pill_bg);
    fonts.draw_text(&mut img, 18, 11, ">", 16.0, true, pal.muted);
    fonts.draw_text(&mut img, 34, 9, "/status", 18.0, true, pal.text);

    let mode_tag = match profile.output_mode {
        crate::models::OutputMode::DirectHardware => "USB 87AD",
        crate::models::OutputMode::TrccCoexist => "TRCC VIEW",
    };
    let right_hdr = format!("{mode_tag} · {local_clock}");
    let rh_w = fonts.measure_text(&right_hdr, 16.0, true);
    fonts.draw_text(&mut img, 468 - rh_w, 11, &right_hdr, 16.0, true, pal.muted);

    let block_top = 40;
    let block_stride = 114;

    for (idx, &tid) in enabled.iter().enumerate() {
        let def = ToolStatus::default_for(tid);
        let status = tools.get(&tid).unwrap_or(&def);
        let y0 = block_top + (idx as i32) * block_stride;
        let is_thinking = status.activity == ActivityState::Thinking;

        let dot_col = match status.connection {
            ConnectionState::Online => pal.dot_online,
            ConnectionState::Stale => pal.dot_stale,
            ConnectionState::Offline | ConnectionState::Unconfigured => pal.dot_offline,
        };
        fill_rect(&mut img, 12, y0 + 9, 19, y0 + 16, dot_col);
        let badge_bg = pal.badge_bg(tid);
        draw_pixel_sprite(&mut img, 24, y0 + 4, tid, badge_bg, 2);

        let badge_lbl = tid.badge_name();
        let bw = fonts.measure_text(badge_lbl, 18.0, true) + 12;
        fill_rect(&mut img, 46, y0, 46 + bw, y0 + 24, badge_bg);
        fonts.draw_text(&mut img, 52, y0 + 1, badge_lbl, 18.0, true, pal.badge_fg);

        let model_str = status
            .active_model
            .as_deref()
            .unwrap_or_else(|| status.connection.as_str());
        let model_text = format!("({})", to_single_line(model_str));
        let mx = 46 + bw + 7;
        fonts.draw_text_clipped(
            &mut img,
            mx,
            y0 + 2,
            &model_text,
            17.0,
            false,
            pal.secondary,
            (468 - mx).max(20),
        );

        draw_vline(&mut img, 17, y0 + 25, y0 + 39, pal.muted);
        draw_hline(&mut img, 17, 30, y0 + 39, pal.muted);

        if is_thinking {
            draw_pixel_spinner(&mut img, 35, y0 + 32, anim_tick, pal.coral, 2);
            let dots = ".".repeat(((anim_tick as usize) % 3) + 1);
            let think_txt = format!("Deliberating{dots}");
            fonts.draw_text(&mut img, 52, y0 + 27, &think_txt, 17.0, true, pal.coral);
            let tw = fonts.measure_text(&think_txt, 17.0, true);
            let act_hint = status
                .details
                .current_action
                .as_deref()
                .unwrap_or("(active)");
            fonts.draw_text_clipped(
                &mut img,
                52 + tw + 8,
                y0 + 29,
                act_hint,
                15.0,
                false,
                pal.muted,
                (468 - (52 + tw + 8)).max(10),
            );
        } else {
            let has_cached = status
                .primary_quota
                .as_ref()
                .and_then(|q| q.used_percent)
                .is_some();
            let mut parts = Vec::new();
            if matches!(
                status.connection,
                ConnectionState::Offline | ConnectionState::Unconfigured
            ) && !has_cached
            {
                parts.push(
                    status
                        .error_message
                        .clone()
                        .unwrap_or_else(|| status.connection.as_str().to_string()),
                );
            } else {
                let state_lbl = match status.connection {
                    ConnectionState::Online => "Ready",
                    ConnectionState::Stale => "Cached",
                    ConnectionState::Offline | ConnectionState::Unconfigured => {
                        status.connection.as_str()
                    }
                };
                parts.push(state_lbl.to_string());
                if profile.show_reset_timers {
                    if let Some(resets) = status.primary_quota.as_ref().and_then(|q| q.resets_at) {
                        parts.push(format!("Reset {}", format_countdown(resets, now)));
                    }
                }
                if let Some(det) = status
                    .primary_quota
                    .as_ref()
                    .and_then(|q| q.detail_text.as_deref())
                {
                    parts.push(det.to_string());
                }
            }
            fonts.draw_text_clipped(
                &mut img,
                35,
                y0 + 28,
                &to_single_line(&parts.join(" · ")),
                16.0,
                true,
                pal.secondary,
                468 - 35,
            );
        }

        let primary = status.primary_quota.as_ref();
        let secondary = status.secondary_quota.as_ref();

        // Bar 1: Hourly / rolling pool
        let mut hr_lbl =
            to_single_line(primary.map(|q| q.label.as_str()).unwrap_or("5H")).to_ascii_uppercase();
        hr_lbl = hr_lbl.chars().take(4).collect();
        if matches!(hr_lbl.as_str(), "GEM" | "CLD" | "GPT" | "POOL") {
            hr_lbl = "5H".to_string();
        }
        fonts.draw_text(&mut img, 32, y0 + 50, &hr_lbl, 17.0, true, pal.blue_label);
        fonts.draw_text(&mut img, 72, y0 + 50, "|", 17.0, false, pal.muted);
        fonts.draw_text(&mut img, 83, y0 + 50, "[", 17.0, true, pal.text);

        let bar_x = 95;
        let bar_w = 156;
        let hr_val = primary.and_then(|q| q.used_percent);
        let (hr_col, _) = draw_pixel_bar(
            &mut img,
            bar_x,
            y0 + 53,
            bar_w,
            14,
            hr_val,
            is_thinking,
            anim_tick,
            pal,
        );
        fonts.draw_text(
            &mut img,
            bar_x + bar_w + 2,
            y0 + 50,
            "]",
            17.0,
            true,
            pal.text,
        );

        let hr_str = hr_val.map_or_else(|| "--%".into(), |v| format!("{v:.0}%"));
        let hr_px = bar_x + bar_w + 14;
        fonts.draw_text(
            &mut img,
            hr_px,
            y0 + 48,
            &hr_str,
            19.0,
            true,
            if hr_val.is_some() { hr_col } else { pal.muted },
        );
        let hr_pw = fonts.measure_text(&hr_str, 19.0, true);

        let hr_extra = if let Some(ctx) = status.details.context_used_percent {
            Some(format!("Ctx {ctx:.0}%"))
        } else if let Some(p) = primary {
            let up = p.label.to_ascii_uppercase();
            if matches!(up.as_str(), "GEM" | "CLD" | "GPT") {
                Some(up)
            } else {
                p.detail_text.as_deref().map(to_single_line)
            }
        } else {
            None
        };
        if let Some(ex) = hr_extra {
            let ex_x = hr_px + hr_pw + 6;
            fonts.draw_text_clipped(
                &mut img,
                ex_x,
                y0 + 52,
                &format!("| {ex}"),
                15.0,
                true,
                pal.secondary,
                (468 - ex_x).max(10),
            );
        }

        // Bar 2: Weekly / 7d (or Credits) — omit empty WK bar without weekly pool
        if secondary.is_some() || tid == ToolId::ClaudeCode {
            let wk_lbl = match secondary {
                Some(s) => {
                    let raw = to_single_line(&s.label).to_ascii_uppercase();
                    if matches!(raw.as_str(), "7D" | "WK" | "WEEK" | "WEEKLY") {
                        "WK".to_string()
                    } else {
                        raw.chars().take(4).collect()
                    }
                }
                None => "WK".to_string(),
            };
            fonts.draw_text(&mut img, 32, y0 + 76, &wk_lbl, 17.0, true, pal.cyan_label);
            fonts.draw_text(&mut img, 72, y0 + 76, "|", 17.0, false, pal.muted);
            fonts.draw_text(&mut img, 83, y0 + 76, "[", 17.0, true, pal.text);

            let wk_val = secondary.and_then(|q| q.used_percent);
            let (wk_col, _) = draw_pixel_bar(
                &mut img,
                bar_x,
                y0 + 79,
                bar_w,
                14,
                wk_val,
                is_thinking,
                anim_tick,
                pal,
            );
            fonts.draw_text(
                &mut img,
                bar_x + bar_w + 2,
                y0 + 76,
                "]",
                17.0,
                true,
                pal.text,
            );

            let wk_str = wk_val.map_or_else(|| "--%".into(), |v| format!("{v:.0}%"));
            let wk_px = bar_x + bar_w + 14;
            fonts.draw_text(
                &mut img,
                wk_px,
                y0 + 74,
                &wk_str,
                19.0,
                true,
                if wk_val.is_some() { wk_col } else { pal.muted },
            );
            let wk_pw = fonts.measure_text(&wk_str, 19.0, true);

            let wk_extra = secondary.and_then(|s| {
                if profile.show_reset_timers {
                    s.resets_at.map(|r| format_countdown(r, now))
                } else {
                    None
                }
                .or_else(|| s.detail_text.as_deref().map(to_single_line))
            });
            if let Some(wx) = wk_extra {
                let wx_x = wk_px + wk_pw + 6;
                fonts.draw_text_clipped(
                    &mut img,
                    wx_x,
                    y0 + 78,
                    &format!("| {wx}"),
                    15.0,
                    true,
                    pal.secondary,
                    (468 - wx_x).max(10),
                );
            }
        } else {
            let mut meta = Vec::new();
            if let Some(c) = status.details.cwd_name.as_deref() {
                meta.push(to_single_line(c));
            }
            if profile.show_reset_timers {
                if let Some(r) = primary.and_then(|q| q.resets_at) {
                    meta.push(format!("Reset {}", format_countdown(r, now)));
                }
            }
            meta.push("monthly plan".to_string());
            fonts.draw_text_clipped(
                &mut img,
                32,
                y0 + 78,
                &meta.join(" · "),
                15.0,
                false,
                pal.muted,
                468 - 32,
            );
        }
    }

    draw_hline(&mut img, 12, 468, 382, pal.divider);
    fonts.draw_text(&mut img, 12, 390, ">", 18.0, true, pal.muted);
    let any_thinking = enabled.iter().any(|tid| {
        tools
            .get(tid)
            .map(|s| s.activity == ActivityState::Thinking)
            .unwrap_or(false)
    });
    let cursor_solid = !any_thinking || anim_tick.is_multiple_of(2);
    if cursor_solid {
        fill_rect(&mut img, 30, 391, 40, 411, pal.text);
    } else {
        outline_rect(&mut img, 30, 391, 40, 411, pal.secondary);
    }

    let prompt_info = if profile.show_pc_telemetry {
        let cpu = telemetry
            .cpu_percent
            .map_or_else(|| "--".into(), |v| format!("{v:.0}%"));
        let ram = telemetry
            .ram_percent
            .map_or_else(|| "--".into(), |v| format!("{v:.0}%"));
        let mut t_parts = vec![
            telemetry
                .cpu_temp_c
                .map_or_else(|| format!("CPU {cpu}"), |t| format!("CPU {cpu} {t:.0}°C")),
            format!("RAM {ram}"),
        ];
        if let Some(gt) = telemetry.gpu_temp_c {
            t_parts.push(format!("GPU {gt:.0}°C"));
        }
        t_parts.join(" · ")
    } else {
        "statusline ready".to_string()
    };
    fonts.draw_text_clipped(
        &mut img,
        51,
        391,
        &prompt_info,
        17.0,
        false,
        pal.secondary,
        468 - 51,
    );

    draw_hline(&mut img, 12, 468, 422, pal.divider);
    let fps = if any_thinking {
        profile.active_fps
    } else {
        profile.idle_fps
    };
    let mode_desc = match profile.output_mode {
        crate::models::OutputMode::DirectHardware => "direct usb",
        crate::models::OutputMode::TrccCoexist => "trcc view",
    };
    fonts.draw_text(&mut img, 12, 432, ">>", 18.0, true, pal.purple);
    let left_bot = format!("{mode_desc} · {fps} fps");
    fonts.draw_text(&mut img, 38, 432, &left_bot, 18.0, true, pal.purple);
    let lb_w = fonts.measure_text(&left_bot, 18.0, true);
    fonts.draw_text_clipped(
        &mut img,
        38 + lb_w + 8,
        434,
        "(pixel cli)",
        16.0,
        true,
        pal.muted,
        (468 - (38 + lb_w + 8)).max(10),
    );

    img
}

/// `1h ▁▂▅█▇▃  $X.XX/h`: tokens per 5 min over the last hour, oldest first.
pub(crate) fn draw_activity_band(
    img: &mut RgbImage,
    fonts: &FontEngine,
    details: &crate::models::ToolDetails,
    pal: &TerminalPalette,
    is_thinking: bool,
    accent: Color,
    top: i32,
) {
    let all = details.activity_buckets.as_deref().unwrap_or(&[]);
    let buckets = &all[all.len().saturating_sub(12)..];
    fonts.draw_text(img, 12, top + 8, "1h", 16.0, true, pal.muted);
    let base_y = top + 34;
    draw_hline(img, 44, 44 + 12 * 26 - 4 - 1, base_y, pal.divider);
    let peak = buckets.iter().copied().max().unwrap_or(0);
    for (i, &v) in buckets.iter().enumerate() {
        if v == 0 || peak == 0 {
            continue;
        }
        let h = ((BAND_BARS_H * v + peak / 2) / peak).max(1) as i32;
        let x = 44 + i as i32 * 26;
        let color = if i < buckets.len() - 1 {
            pal.bar_green_dim
        } else if is_thinking {
            accent // newest bucket: tool accent while thinking
        } else {
            pal.bar_green
        };
        fill_rect(img, x, base_y - h, x + 21, base_y - 1, color);
    }
    let rate = format!("${:.2}/h", details.cost_last_hour_usd.unwrap_or(0.0));
    let rate_w = fonts.measure_text(&rate, 16.0, true);
    fonts.draw_text(
        img,
        468 - rate_w,
        top + 8,
        &rate,
        16.0,
        true,
        pal.gold_label,
    );
}

/// Typewriter effect: 2 chars + 30 chars/s since the action started (full text when the
/// start is unknown or in the future). Counts chars, not bytes.
pub fn typed_prefix(
    text: &str,
    last_activity_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> String {
    let Some(start) = last_activity_at else {
        return text.to_string();
    };
    let secs = (now - start).num_microseconds().unwrap_or(i64::MAX) as f64 / 1e6;
    if secs < 0.0 {
        return text.to_string();
    }
    let shown = (2.0 + 30.0 * secs) as usize;
    text.chars().take(shown).collect()
}

#[cfg(test)]
mod typed_prefix_tests {
    use super::typed_prefix;
    use chrono::{Duration, TimeZone, Utc};

    #[test]
    fn grows_with_time_and_shows_full_text_when_unknown_or_skewed() {
        let now = Utc.with_ymd_and_hms(2026, 11, 30, 15, 7, 42).unwrap();
        let text = "Bash: cargo test";
        assert_eq!(typed_prefix(text, None, now), text);
        assert_eq!(
            typed_prefix(text, Some(now - Duration::milliseconds(100)), now),
            "Bash:"
        );
        assert_eq!(
            typed_prefix(text, Some(now - Duration::seconds(10)), now),
            text
        );
        assert_eq!(
            typed_prefix(text, Some(now + Duration::seconds(5)), now),
            text
        );
        assert_eq!(typed_prefix("ñandú✓ok", Some(now), now), "ña");
    }
}
