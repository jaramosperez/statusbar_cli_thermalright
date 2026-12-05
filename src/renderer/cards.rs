//! Card-based layouts (Overview, Focus, Hybrid). Port of Python
//! `renderer/layouts/{overview,focus,hybrid}.py` with the `themes`, `widgets` and `icons`
//! helpers they use. Shapes follow Pillow's geometry so frames match the Python output.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use image::{imageops, imageops::FilterType, Rgb, RgbImage, RgbaImage};

use crate::collectors::local_insights::format_countdown;
use crate::models::{
    ActivityState, ConnectionState, DashboardProfile, OutputMode, SystemTelemetry, ThemeMode,
    ToolId, ToolStatus,
};
use crate::renderer::pixels::{fill_rect, put_pixel_checked, Color, Face, FontEngine};

// ---------------------------------------------------------------------------------------
// Themes (themes.py)
// ---------------------------------------------------------------------------------------

pub struct ThemePalette {
    pub is_white: bool,
    pub canvas_bg: Color,
    pub header_bg: Color,
    pub card_bg: Color,
    pub card_bg_alt: Color,
    pub card_border: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub track_bg: Color,
    pub status_online: Color,
    pub status_stale: Color,
    pub status_offline: Color,
    pub warn_amber: Color,
    pub crit_red: Color,
    accent_claude: Color,
    accent_cursor: Color,
    accent_agy: Color,
}

impl ThemePalette {
    pub fn accent(&self, tid: ToolId) -> Color {
        match tid {
            ToolId::ClaudeCode => self.accent_claude,
            ToolId::Cursor => self.accent_cursor,
            ToolId::Antigravity => self.accent_agy,
            #[allow(unreachable_patterns)]
            _ => self.status_online,
        }
    }

    /// Python `quota_bar_color`.
    pub fn quota_color(&self, percent: Option<f64>, tid: ToolId) -> Color {
        match percent {
            None => self.status_offline,
            Some(p) if p >= 90.0 => self.crit_red,
            Some(p) if p >= 75.0 => self.warn_amber,
            Some(_) => self.accent(tid),
        }
    }
}

pub const WHITE_THEME: ThemePalette = ThemePalette {
    is_white: true,
    canvas_bg: [242, 245, 250],
    header_bg: [255, 255, 255],
    card_bg: [255, 255, 255],
    card_bg_alt: [247, 249, 253],
    card_border: [214, 222, 235],
    text_primary: [15, 23, 42],
    text_secondary: [51, 65, 85],
    text_muted: [100, 116, 139],
    track_bg: [226, 232, 240],
    status_online: [16, 185, 129],
    status_stale: [245, 158, 11],
    status_offline: [148, 163, 184],
    warn_amber: [234, 138, 10],
    crit_red: [220, 38, 38],
    accent_claude: [217, 119, 87],
    accent_cursor: [37, 99, 235],
    accent_agy: [109, 40, 217],
};

pub const DARK_THEME: ThemePalette = ThemePalette {
    is_white: false,
    canvas_bg: [11, 16, 32],
    header_bg: [18, 26, 48],
    card_bg: [21, 29, 52],
    card_bg_alt: [26, 36, 63],
    card_border: [43, 56, 92],
    text_primary: [248, 250, 252],
    text_secondary: [203, 213, 225],
    text_muted: [148, 163, 184],
    track_bg: [39, 50, 82],
    status_online: [52, 211, 153],
    status_stale: [251, 191, 36],
    status_offline: [100, 116, 139],
    warn_amber: [245, 158, 11],
    crit_red: [248, 113, 113],
    accent_claude: [234, 138, 105],
    accent_cursor: [96, 165, 250],
    accent_agy: [167, 139, 250],
};

pub fn get_theme(mode: ThemeMode) -> &'static ThemePalette {
    match mode {
        ThemeMode::White => &WHITE_THEME,
        ThemeMode::Dark => &DARK_THEME,
    }
}

// ---------------------------------------------------------------------------------------
// Pillow-compatible shapes
// ---------------------------------------------------------------------------------------

/// Pixel-center test against the ellipse inscribed in the inclusive bbox, optionally
/// shrunk by `shrink` pixels (inner edge of an outline).
fn in_ellipse(px: i32, py: i32, bbox: (i32, i32, i32, i32), shrink: f64) -> bool {
    let (bx0, by0, bx1, by1) = bbox;
    let rx = f64::from(bx1 - bx0 + 1) / 2.0 - shrink;
    let ry = f64::from(by1 - by0 + 1) / 2.0 - shrink;
    if rx <= 0.0 || ry <= 0.0 {
        return false;
    }
    let dx = (f64::from(px) + 0.5 - f64::from(bx0 + bx1 + 1) / 2.0) / rx;
    let dy = (f64::from(py) + 0.5 - f64::from(by0 + by1 + 1) / 2.0) / ry;
    dx * dx + dy * dy <= 1.0
}

/// Inside test for Pillow `rounded_rectangle(box, radius)` (inclusive box), including its
/// "full_x / full_y" special cases where the corners merge into half circles.
fn in_rounded_rect(px: i32, py: i32, b: (i32, i32, i32, i32), radius: i32, shrink: f64) -> bool {
    let (x0, y0, x1, y1) = b;
    if px < x0 || px > x1 || py < y0 || py > y1 {
        return false;
    }
    let mut d = radius * 2;
    let full_x = d >= x1 - x0 - 1;
    if full_x {
        d = x1 - x0;
    }
    let full_y = d >= y1 - y0 - 1;
    if full_y {
        d = y1 - y0;
    }
    let (fx, fy) = (f64::from(px), f64::from(py));
    let straight_x = fx >= f64::from(x0) + shrink && fx <= f64::from(x1) - shrink;
    let straight_y = fy >= f64::from(y0) + shrink && fy <= f64::from(y1) - shrink;
    if full_x && full_y {
        return in_ellipse(px, py, b, shrink);
    }
    let r = d / 2;
    let (left, right) = (px <= x0 + r, px >= x1 - r);
    let (top, bottom) = (py <= y0 + r, py >= y1 - r);
    let tl = (x0, y0, x0 + d, y0 + d);
    if full_y {
        return if left {
            in_ellipse(px, py, tl, shrink)
        } else if right {
            in_ellipse(px, py, (x1 - d, y0, x1, y0 + d), shrink)
        } else {
            straight_y
        };
    }
    if full_x {
        return if top {
            in_ellipse(px, py, tl, shrink)
        } else if bottom {
            in_ellipse(px, py, (x0, y1 - d, x0 + d, y1), shrink)
        } else {
            straight_x
        };
    }
    match (left, right, top, bottom) {
        (true, _, true, _) => in_ellipse(px, py, tl, shrink),
        (_, true, true, _) => in_ellipse(px, py, (x1 - d, y0, x1, y0 + d), shrink),
        (true, _, _, true) => in_ellipse(px, py, (x0, y1 - d, x0 + d, y1), shrink),
        (_, true, _, true) => in_ellipse(px, py, (x1 - d, y1 - d, x1, y1), shrink),
        _ => straight_x && straight_y,
    }
}

/// Pillow `draw.rounded_rectangle(box, radius, fill, outline, width)`.
fn rounded_rect(
    img: &mut RgbImage,
    b: (i32, i32, i32, i32),
    radius: i32,
    fill: Option<Color>,
    outline: Option<(Color, i32)>,
) {
    let outline = outline.filter(|(c, w)| *w > 0 && Some(*c) != fill);
    for py in b.1.max(0)..=b.3.min(img.height() as i32 - 1) {
        for px in b.0.max(0)..=b.2.min(img.width() as i32 - 1) {
            if !in_rounded_rect(px, py, b, radius, 0.0) {
                continue;
            }
            let color = match outline {
                Some((c, w)) if !in_rounded_rect(px, py, b, radius, f64::from(w)) => Some(c),
                _ => fill,
            };
            if let Some(c) = color {
                img.put_pixel(px as u32, py as u32, Rgb(c));
            }
        }
    }
}

/// Pillow `draw.ellipse(bbox, fill)`.
fn fill_ellipse(img: &mut RgbImage, b: (i32, i32, i32, i32), color: Color) {
    for py in b.1..=b.3 {
        for px in b.0..=b.2 {
            if in_ellipse(px, py, b, 0.0) {
                put_pixel_checked(img, px, py, color);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Icons (icons.py) — brand PNGs embedded in the binary
// ---------------------------------------------------------------------------------------

fn icon_png(tid: ToolId) -> &'static [u8] {
    match tid {
        ToolId::ClaudeCode => include_bytes!("../statusbar/assets/icons/claude_code.png"),
        ToolId::Cursor => include_bytes!("../statusbar/assets/icons/cursor.png"),
        #[allow(unreachable_patterns)]
        _ => include_bytes!("../statusbar/assets/icons/antigravity.png"),
    }
}

type IconMap = HashMap<(ToolId, u32), Arc<RgbaImage>>;

/// Resized RGBA brand icons, cached per (tool, size) like Python `IconCache`.
#[derive(Clone, Default)]
pub struct IconCache {
    cache: Arc<Mutex<IconMap>>,
}

impl IconCache {
    pub fn get(&self, tid: ToolId, size: u32) -> Arc<RgbaImage> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .entry((tid, size))
            .or_insert_with(|| {
                let src = image::load_from_memory(icon_png(tid))
                    .map(|i| i.to_rgba8())
                    .unwrap_or_else(|_| RgbaImage::new(1, 1));
                Arc::new(imageops::resize(&src, size, size, FilterType::Lanczos3))
            })
            .clone()
    }
}

/// Pillow `canvas.paste(icon, pos, icon)` (alpha-masked paste).
fn paste_icon(img: &mut RgbImage, icon: &RgbaImage, x: i32, y: i32) {
    for (ix, iy, p) in icon.enumerate_pixels() {
        let (px, py) = (x + ix as i32, y + iy as i32);
        if px < 0 || py < 0 || px >= img.width() as i32 || py >= img.height() as i32 {
            continue;
        }
        let a = u32::from(p[3]);
        if a == 0 {
            continue;
        }
        let dst = img.get_pixel_mut(px as u32, py as u32);
        for c in 0..3 {
            let v = u32::from(p[c]) * a + u32::from(dst[c]) * (255 - a);
            dst[c] = ((v + 127) / 255) as u8;
        }
    }
}

// ---------------------------------------------------------------------------------------
// Widgets (widgets.py)
// ---------------------------------------------------------------------------------------

struct Ctx<'a> {
    img: RgbImage,
    fonts: &'a FontEngine,
    icons: &'a IconCache,
    pal: &'static ThemePalette,
}

impl Ctx<'_> {
    fn text(&mut self, x: i32, y: i32, text: &str, size: f32, face: Face, color: Color) {
        self.fonts
            .draw_face(&mut self.img, x, y, text, size, face, color);
    }

    #[allow(clippy::too_many_arguments)]
    fn text_clipped(
        &mut self,
        x: i32,
        y: i32,
        text: &str,
        size: f32,
        face: Face,
        color: Color,
        max_w: i32,
    ) {
        self.fonts
            .draw_face_clipped(&mut self.img, x, y, text, size, face, color, max_w);
    }

    /// Draw `text` so that it ends at `right` (Python: `right - int(textlength)`).
    fn text_right(&mut self, right: i32, y: i32, text: &str, size: f32, face: Face, color: Color) {
        let w = self.fonts.measure_face(text, size, face) as i32;
        self.text(right - w, y, text, size, face, color);
    }

    fn card(&mut self, b: (i32, i32, i32, i32), radius: i32, border: Color, width: i32) {
        let fill = self.pal.card_bg;
        rounded_rect(&mut self.img, b, radius, Some(fill), Some((border, width)));
    }

    fn icon(&mut self, tid: ToolId, size: u32, x: i32, y: i32) {
        let icon = self.icons.get(tid, size);
        paste_icon(&mut self.img, &icon, x, y);
    }

    #[allow(clippy::too_many_arguments)]
    fn badge(&mut self, x: i32, y: i32, label: &str, bg: Color, fg: Color, size: f32) -> i32 {
        let (pad_x, pad_y) = (9, 4);
        let bb = self.fonts.text_bbox(label, size, Face::SansBold);
        let (tw, th) = (bb.x1 - bb.x0, bb.y1 - bb.y0);
        let (w, h) = (tw + pad_x * 2, th + pad_y * 2 + 2);
        rounded_rect(&mut self.img, (x, y, x + w, y + h), h / 2, Some(bg), None);
        self.text(
            x + pad_x - bb.x0,
            y + pad_y - bb.y0,
            label,
            size,
            Face::SansBold,
            fg,
        );
        w
    }

    fn progress_bar(&mut self, b: (i32, i32, i32, i32), percent: Option<f64>, tid: ToolId) {
        let (x0, y0, x1, y1) = b;
        let height = y1 - y0;
        let radius = (height / 2).max(3);
        let track = self.pal.track_bg;
        rounded_rect(&mut self.img, b, radius, Some(track), None);
        let Some(p) = percent else { return };
        let clamped = p.clamp(0.0, 100.0);
        if clamped <= 0.0 {
            return;
        }
        let fill_w = height.max((f64::from(x1 - x0) * (clamped / 100.0)) as i32);
        let color = self.pal.quota_color(Some(clamped), tid);
        rounded_rect(
            &mut self.img,
            (x0, y0, x1.min(x0 + fill_w), y1),
            radius,
            Some(color),
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn thinking_dots(
        &mut self,
        x0: i32,
        cy: i32,
        tick: u64,
        accent: Color,
        muted: Color,
        num: i32,
        dot_r: i32,
        spacing: i32,
    ) {
        let active = (tick % num as u64) as i32;
        for idx in 0..num {
            let dist = (idx - active)
                .rem_euclid(num)
                .min((active - idx).rem_euclid(num));
            let (r, color) = if idx == active {
                (dot_r + 2, accent)
            } else if dist == 1 {
                let mix = |a: u8, m: u8| (f64::from(a) * 0.65 + f64::from(m) * 0.35) as u8;
                (
                    dot_r + 1,
                    [
                        mix(accent[0], muted[0]),
                        mix(accent[1], muted[1]),
                        mix(accent[2], muted[2]),
                    ],
                )
            } else {
                (dot_r - 1, muted)
            };
            let cx = x0 + idx * spacing + dot_r + 2;
            fill_ellipse(&mut self.img, (cx - r, cy - r, cx + r, cy + r), color);
        }
    }

    fn header(&mut self, title: &str, right_badge: &str) {
        let height = 44;
        let (bg, border) = (self.pal.header_bg, self.pal.card_border);
        fill_rect(&mut self.img, 0, 0, 480, height, bg);
        fill_rect(&mut self.img, 0, height, 480, height, border);
        let primary = self.pal.text_primary;
        let muted = self.pal.text_muted;
        self.text(18, 12, title, 16.0, Face::SansBold, primary);
        self.text_right(480 - 18, 15, right_badge, 12.0, Face::SansBold, muted);
    }

    /// Python `connection_badge_colors`.
    fn connection_badge(&self, conn: ConnectionState) -> (&'static str, Color, Color) {
        let p = self.pal;
        match conn {
            ConnectionState::Online => (
                "LIVE",
                if p.is_white {
                    [220, 252, 231]
                } else {
                    [16, 65, 48]
                },
                p.status_online,
            ),
            ConnectionState::Stale => (
                "STALE",
                if p.is_white {
                    [254, 243, 199]
                } else {
                    [78, 52, 16]
                },
                p.status_stale,
            ),
            ConnectionState::Offline => ("OFFLINE", p.track_bg, p.text_muted),
            ConnectionState::Unconfigured => ("SETUP", p.track_bg, p.text_muted),
        }
    }
}

fn new_ctx<'a>(fonts: &'a FontEngine, icons: &'a IconCache, theme: ThemeMode) -> Ctx<'a> {
    let pal = get_theme(theme);
    Ctx {
        img: RgbImage::from_pixel(480, 480, Rgb(pal.canvas_bg)),
        fonts,
        icons,
        pal,
    }
}

fn mode_label(profile: &DashboardProfile) -> &'static str {
    match profile.output_mode {
        OutputMode::DirectHardware => "USB DIRECT",
        OutputMode::TrccCoexist => "TRCC VIEW",
    }
}

fn status_of(tools: &BTreeMap<ToolId, ToolStatus>, tid: ToolId) -> ToolStatus {
    tools
        .get(&tid)
        .cloned()
        .unwrap_or_else(|| ToolStatus::default_for(tid))
}

/// Python `f"{v:.0f}%"` / `"--"`.
fn pct_text(v: Option<f64>) -> String {
    v.map_or_else(|| "--".to_string(), |p| format!("{p:.0}%"))
}

fn enabled_tools(profile: &DashboardProfile) -> Vec<ToolId> {
    profile.enabled_tools.iter().copied().take(3).collect()
}

// ---------------------------------------------------------------------------------------
// Overview (overview.py)
// ---------------------------------------------------------------------------------------

pub fn render_overview(
    fonts: &FontEngine,
    icons: &IconCache,
    tools: &BTreeMap<ToolId, ToolStatus>,
    profile: &DashboardProfile,
    anim_tick: u64,
    now: DateTime<Utc>,
) -> RgbImage {
    let mut c = new_ctx(fonts, icons, profile.theme);
    let pal = c.pal;
    c.header("AI USAGE MONITOR", mode_label(profile));

    let enabled = enabled_tools(profile);
    let n = enabled.len() as i32;
    let (top_y, bottom_margin, gap) = (58, 16, 12);
    let avail_h = 480 - top_y - bottom_margin - gap * (n - 1).max(0);
    let card_h = avail_h / n.max(1);

    for (idx, &tid) in enabled.iter().enumerate() {
        let st = status_of(tools, tid);
        let y0 = top_y + idx as i32 * (card_h + gap);
        let y1 = y0 + card_h;
        let accent = pal.accent(tid);
        let thinking = st.activity == ActivityState::Thinking;

        c.card(
            (16, y0, 464, y1),
            16,
            if thinking { accent } else { pal.card_border },
            2,
        );
        c.icon(tid, 44, 30, y0 + 16);

        let title_x = 86;
        c.text_clipped(
            title_x,
            y0 + 15,
            &st.display_name,
            18.0,
            Face::SansBold,
            pal.text_primary,
            175,
        );

        let sub_text = if let Some(m) = &st.active_model {
            m.clone()
        } else if let Some(d) = st
            .secondary_quota
            .as_ref()
            .and_then(|q| q.detail_text.clone())
        {
            d
        } else if let (Some(e), true) = (
            &st.error_message,
            matches!(
                st.connection,
                ConnectionState::Offline | ConnectionState::Unconfigured
            ),
        ) {
            e.clone()
        } else {
            st.source_mode.to_uppercase()
        };
        c.text_clipped(
            title_x,
            y0 + 40,
            &sub_text,
            13.0,
            Face::Sans,
            pal.text_muted,
            210,
        );

        let primary = st.primary_quota.as_ref();
        let pct_val = primary.and_then(|q| q.used_percent);
        c.text_right(
            448,
            y0 + 14,
            &pct_text(pct_val),
            22.0,
            Face::MonoBold,
            pal.text_primary,
        );

        if thinking {
            c.thinking_dots(366, y0 + 50, anim_tick, accent, pal.track_bg, 5, 3, 15);
        } else {
            let (txt, bg, fg) = c.connection_badge(st.connection);
            c.badge(388, y0 + 42, txt, bg, fg, 11.0);
        }

        let bar_y0 = y0 + 72.max(card_h - 48);
        let bar_y1 = bar_y0 + 12;
        c.progress_bar((30, bar_y0, 448, bar_y1), pct_val, tid);

        let footer_y = bar_y1 + 8;
        let mut left = primary.map_or_else(|| "Quota".to_string(), |q| q.label.clone());
        if let Some(d) = primary.and_then(|q| q.detail_text.as_deref()) {
            left = format!("{left} · {d}");
        }
        c.text_clipped(
            30,
            footer_y,
            &left,
            13.0,
            Face::Sans,
            pal.text_secondary,
            220,
        );

        let mut right_parts = Vec::new();
        if let Some(sq) = &st.secondary_quota {
            if let Some(p) = sq.used_percent {
                right_parts.push(format!("{} {p:.0}%", sq.label));
            }
        }
        if profile.show_reset_timers {
            if let Some(r) = primary.and_then(|q| q.resets_at) {
                right_parts.push(format!("Reset {}", format_countdown(r, now)));
            }
        }
        let right = if right_parts.is_empty() {
            (if thinking { "Thinking…" } else { "Ready" }).to_string()
        } else {
            right_parts.join(" | ")
        };
        c.text_right(448, footer_y, &right, 13.0, Face::Sans, pal.text_muted);
    }
    c.img
}

// ---------------------------------------------------------------------------------------
// Focus (focus.py)
// ---------------------------------------------------------------------------------------

/// The first thinking tool, else the first enabled one; plus the remaining tools.
pub fn pick_focus_hero(
    enabled: &[ToolId],
    tools: &BTreeMap<ToolId, ToolStatus>,
) -> Option<(ToolId, Vec<ToolId>)> {
    let hero = enabled
        .iter()
        .copied()
        .find(|t| {
            tools
                .get(t)
                .is_some_and(|s| s.activity == ActivityState::Thinking)
        })
        .or_else(|| enabled.first().copied())?;
    Some((
        hero,
        enabled.iter().copied().filter(|t| *t != hero).collect(),
    ))
}

pub fn render_focus(
    fonts: &FontEngine,
    icons: &IconCache,
    tools: &BTreeMap<ToolId, ToolStatus>,
    profile: &DashboardProfile,
    anim_tick: u64,
    now: DateTime<Utc>,
) -> RgbImage {
    let mut c = new_ctx(fonts, icons, profile.theme);
    let pal = c.pal;
    c.header("ACTIVE FOCUS", mode_label(profile));

    let enabled = enabled_tools(profile);
    // Python raises IndexError with no enabled tools; render the empty frame instead.
    let Some((hero_id, others)) = pick_focus_hero(&enabled, tools) else {
        return c.img;
    };
    let hero = status_of(tools, hero_id);
    let accent = pal.accent(hero_id);
    let thinking = hero.activity == ActivityState::Thinking;

    c.card(
        (16, 58, 464, 326),
        20,
        if thinking { accent } else { pal.card_border },
        if thinking { 3 } else { 2 },
    );
    c.icon(hero_id, 68, 34, 78);

    c.text_clipped(
        116,
        80,
        &hero.display_name,
        24.0,
        Face::SansBold,
        pal.text_primary,
        240,
    );
    let sub = hero
        .active_model
        .clone()
        .unwrap_or_else(|| hero.source_mode.to_uppercase());
    c.text_clipped(116, 112, &sub, 15.0, Face::Sans, pal.text_muted, 240);

    let (txt, bg, fg) = c.connection_badge(hero.connection);
    c.badge(382, 82, txt, bg, fg, 12.0);

    let primary = hero.primary_quota.as_ref();
    let pct_val = primary.and_then(|q| q.used_percent);
    c.text(
        34,
        166,
        &pct_text(pct_val),
        44.0,
        Face::MonoBold,
        pal.text_primary,
    );

    if thinking {
        c.thinking_dots(310, 194, anim_tick, accent, pal.track_bg, 6, 5, 20);
    } else {
        let lbl = primary.map_or("Quota", |q| q.label.as_str()).to_string();
        c.text_clipped(330, 184, &lbl, 15.0, Face::Sans, pal.text_secondary, 118);
    }

    c.progress_bar((34, 232, 446, 250), pct_val, hero_id);

    let left = primary
        .and_then(|q| q.detail_text.clone())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| (if thinking { "Thinking…" } else { "Ready" }).to_string());
    c.text_clipped(34, 266, &left, 14.0, Face::Sans, pal.text_secondary, 210);

    let mut right_parts = Vec::new();
    if let Some(sq) = &hero.secondary_quota {
        if let Some(p) = sq.used_percent {
            right_parts.push(format!("{} {p:.0}%", sq.label));
        }
    }
    if profile.show_reset_timers {
        if let Some(r) = primary.and_then(|q| q.resets_at) {
            right_parts.push(format!("Reset {}", format_countdown(r, now)));
        }
    }
    let right = if right_parts.is_empty() {
        "--".to_string()
    } else {
        right_parts.join(" | ")
    };
    c.text_right(446, 266, &right, 14.0, Face::Sans, pal.text_muted);

    if !others.is_empty() {
        let gap = 12;
        let cols = others.len() as i32;
        let card_w = (448 - gap * (cols - 1)) / cols;
        for (i, &oid) in others.iter().enumerate() {
            let ost = status_of(tools, oid);
            let x0 = 16 + i as i32 * (card_w + gap);
            let x1 = x0 + card_w;
            let o_accent = pal.accent(oid);
            let o_think = ost.activity == ActivityState::Thinking;

            c.card(
                (x0, 342, x1, 464),
                16,
                if o_think { o_accent } else { pal.card_border },
                2,
            );
            c.icon(oid, 32, x0 + 12, 356);
            c.text_clipped(
                x0 + 52,
                360,
                &ost.display_name,
                15.0,
                Face::SansBold,
                pal.text_primary,
                card_w - 64,
            );
            let opct = ost.primary_quota.as_ref().and_then(|q| q.used_percent);
            c.text(
                x0 + 14,
                398,
                &pct_text(opct),
                18.0,
                Face::MonoBold,
                pal.text_primary,
            );
            if o_think {
                c.thinking_dots(x1 - 74, 410, anim_tick, o_accent, pal.track_bg, 4, 3, 14);
            } else {
                let lbl = ost.connection.as_str().to_uppercase();
                c.text_right(x1 - 14, 404, &lbl, 12.0, Face::Sans, pal.text_muted);
            }
            c.progress_bar((x0 + 14, 436, x1 - 14, 446), opct, oid);
        }
    }
    c.img
}

// ---------------------------------------------------------------------------------------
// Hybrid (hybrid.py)
// ---------------------------------------------------------------------------------------

pub fn render_hybrid(
    fonts: &FontEngine,
    icons: &IconCache,
    tools: &BTreeMap<ToolId, ToolStatus>,
    telemetry: &SystemTelemetry,
    profile: &DashboardProfile,
    anim_tick: u64,
    now: DateTime<Utc>,
) -> RgbImage {
    let mut c = new_ctx(fonts, icons, profile.theme);
    let pal = c.pal;
    c.header("HYBRID AI + PC", mode_label(profile));

    let enabled = enabled_tools(profile);
    let n = enabled.len() as i32;
    let show_telem = profile.show_pc_telemetry;
    let bottom_strip_h = if show_telem { 84 } else { 0 };
    let (top_y, gap) = (56, 10);
    let bottom_pad = if show_telem { bottom_strip_h + 24 } else { 16 };
    let avail_h = 480 - top_y - bottom_pad - gap * (n - 1).max(0);
    let card_h = avail_h / n.max(1);

    for (idx, &tid) in enabled.iter().enumerate() {
        let st = status_of(tools, tid);
        let y0 = top_y + idx as i32 * (card_h + gap);
        let y1 = y0 + card_h;
        let accent = pal.accent(tid);
        let thinking = st.activity == ActivityState::Thinking;

        c.card(
            (16, y0, 464, y1),
            14,
            if thinking { accent } else { pal.card_border },
            2,
        );
        c.icon(tid, 38, 28, y0 + 14);
        c.text_clipped(
            76,
            y0 + 13,
            &st.display_name,
            17.0,
            Face::SansBold,
            pal.text_primary,
            170,
        );
        let sub = st
            .active_model
            .clone()
            .unwrap_or_else(|| st.connection.as_str().to_uppercase());
        c.text_clipped(76, y0 + 35, &sub, 12.0, Face::Sans, pal.text_muted, 180);

        let primary = st.primary_quota.as_ref();
        let pct_val = primary.and_then(|q| q.used_percent);
        c.text_right(
            448,
            y0 + 12,
            &pct_text(pct_val),
            20.0,
            Face::MonoBold,
            pal.text_primary,
        );

        if thinking {
            c.thinking_dots(366, y0 + 44, anim_tick, accent, pal.track_bg, 5, 3, 15);
        } else if profile.show_reset_timers {
            if let Some(r) = primary.and_then(|q| q.resets_at) {
                let rst = format_countdown(r, now);
                c.text_right(448, y0 + 38, &rst, 12.0, Face::Sans, pal.text_muted);
            }
        }

        let bar_y0 = y1 - 24;
        c.progress_bar((28, bar_y0, 448, bar_y0 + 10), pct_val, tid);
    }

    if show_telem {
        let (sy0, sy1) = (382, 464);
        let alt = pal.card_bg_alt;
        rounded_rect(
            &mut c.img,
            (16, sy0, 464, sy1),
            14,
            Some(alt),
            Some((pal.card_border, 2)),
        );
        let temp = |v: Option<f64>| v.map_or_else(|| "--°C".to_string(), |t| format!("{t:.0}°C"));
        let cols = [
            (
                "CPU",
                pct_text(telemetry.cpu_percent),
                temp(telemetry.cpu_temp_c),
            ),
            (
                "GPU",
                pct_text(telemetry.gpu_percent),
                temp(telemetry.gpu_temp_c),
            ),
            ("RAM", pct_text(telemetry.ram_percent), "MEM".to_string()),
        ];
        let col_w = 448 / 3;
        for (i, (title, main_v, sub_v)) in cols.iter().enumerate() {
            let cx0 = 16 + i as i32 * col_w;
            if i > 0 {
                let border = pal.card_border;
                fill_rect(&mut c.img, cx0, sy0 + 14, cx0, sy1 - 14, border);
            }
            c.text(
                cx0 + 18,
                sy0 + 12,
                title,
                12.0,
                Face::SansBold,
                pal.text_muted,
            );
            c.text(
                cx0 + 18,
                sy0 + 30,
                main_v,
                18.0,
                Face::MonoBold,
                pal.text_primary,
            );
            c.text_right(
                cx0 + col_w - 16,
                sy0 + 36,
                sub_v,
                12.0,
                Face::Mono,
                pal.text_secondary,
            );
        }
    }
    c.img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_hero_prefers_thinking_tool() {
        let mut tools: BTreeMap<ToolId, ToolStatus> = [ToolId::ClaudeCode, ToolId::Cursor]
            .into_iter()
            .map(|t| (t, ToolStatus::default_for(t)))
            .collect();
        let enabled = [ToolId::ClaudeCode, ToolId::Cursor];
        assert_eq!(
            pick_focus_hero(&enabled, &tools),
            Some((ToolId::ClaudeCode, vec![ToolId::Cursor]))
        );
        tools.get_mut(&ToolId::Cursor).unwrap().activity = ActivityState::Thinking;
        assert_eq!(
            pick_focus_hero(&enabled, &tools),
            Some((ToolId::Cursor, vec![ToolId::ClaudeCode]))
        );
        assert_eq!(pick_focus_hero(&[], &tools), None);
    }

    #[test]
    fn rounded_rect_handles_pill_and_circle_cases() {
        // 12x12 box with radius 6 degenerates to a circle (Pillow full_x && full_y).
        assert!(in_rounded_rect(36, 11, (30, 5, 42, 17), 6, 0.0));
        assert!(!in_rounded_rect(30, 5, (30, 5, 42, 17), 6, 0.0));
        // Long pill: straight middle is fully filled, corners are rounded.
        assert!(in_rounded_rect(200, 5, (30, 5, 448, 17), 6, 0.0));
        assert!(!in_rounded_rect(30, 5, (30, 5, 448, 17), 6, 0.0));
    }
}
