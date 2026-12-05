//! Pixel-crisp drawing primitives, stippled progress bars, sprites, and TTF font rasterizer.

use std::path::Path;

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use image::{Rgb, RgbImage};

use crate::models::ToolId;

pub type Color = [u8; 3];

#[derive(Debug, Clone, Copy)]
pub struct TerminalPalette {
    pub bg: Color,
    pub pill_bg: Color,
    pub divider: Color,
    pub text: Color,
    pub secondary: Color,
    pub muted: Color,
    pub dot_online: Color,
    pub dot_stale: Color,
    pub dot_offline: Color,
    pub coral: Color,
    pub pink_model: Color,
    pub purple: Color,
    pub blue_label: Color,
    pub cyan_label: Color,
    pub gold_label: Color,
    pub bar_green: Color,
    pub bar_green_dim: Color,
    pub bar_amber: Color,
    pub bar_amber_dim: Color,
    pub bar_red: Color,
    pub bar_red_dim: Color,
    pub bar_muted_dim: Color,
    pub badge_fg: Color,
    pub badge_claude: Color,
    pub badge_cursor: Color,
    pub badge_antigravity: Color,
    /// OpenCode on the dashboard.
    pub teal: Color,
}

impl TerminalPalette {
    pub fn badge_bg(&self, tid: ToolId) -> Color {
        match tid {
            ToolId::ClaudeCode => self.badge_claude,
            ToolId::Cursor => self.badge_cursor,
            ToolId::Antigravity => self.badge_antigravity,
        }
    }
}

pub const DARK_CLI: TerminalPalette = TerminalPalette {
    bg: [30, 30, 30],
    pill_bg: [48, 48, 48],
    divider: [72, 72, 72],
    text: [232, 232, 232],
    secondary: [176, 176, 176],
    muted: [120, 120, 120],
    dot_online: [126, 217, 87],
    dot_stale: [242, 166, 73],
    dot_offline: [102, 102, 102],
    coral: [222, 124, 105],
    pink_model: [224, 108, 159],
    purple: [145, 139, 244],
    blue_label: [126, 168, 248],
    cyan_label: [86, 194, 224],
    gold_label: [229, 192, 123],
    bar_green: [127, 217, 98],
    bar_green_dim: [68, 118, 56],
    bar_amber: [242, 166, 73],
    bar_amber_dim: [126, 86, 40],
    bar_red: [229, 107, 111],
    bar_red_dim: [120, 56, 58],
    bar_muted_dim: [78, 78, 78],
    badge_fg: [22, 22, 22],
    badge_claude: [232, 139, 56],
    badge_cursor: [91, 155, 248],
    badge_antigravity: [168, 130, 250],
    teal: [110, 220, 190],
};

pub const WHITE_CLI: TerminalPalette = TerminalPalette {
    bg: [243, 243, 238],
    pill_bg: [224, 224, 216],
    divider: [196, 196, 188],
    text: [26, 26, 26],
    secondary: [72, 72, 72],
    muted: [116, 116, 116],
    dot_online: [34, 158, 66],
    dot_stale: [202, 118, 14],
    dot_offline: [156, 156, 156],
    coral: [201, 81, 59],
    pink_model: [190, 52, 108],
    purple: [104, 88, 214],
    blue_label: [37, 99, 215],
    cyan_label: [14, 116, 144],
    gold_label: [161, 98, 7],
    bar_green: [40, 167, 69],
    bar_green_dim: [166, 214, 176],
    bar_amber: [217, 119, 6],
    bar_amber_dim: [232, 198, 150],
    bar_red: [210, 48, 56],
    bar_red_dim: [230, 170, 173],
    bar_muted_dim: [192, 192, 186],
    badge_fg: [255, 255, 255],
    badge_claude: [224, 122, 46],
    badge_cursor: [59, 130, 246],
    badge_antigravity: [139, 92, 246],
    teal: [13, 148, 136],
};

const SPRITE_CLAUDE: [&str; 8] = [
    "...##...", "#..##..#", ".#.###..", "..####..", "########", "..####..", ".#.##.#.", "#......#",
];
const SPRITE_CURSOR: [&str; 8] = [
    ".##.....", ".####...", ".######.", ".#######", ".#####..", ".###.#..", ".#....#.", ".......#",
];
const SPRITE_AGY: [&str; 8] = [
    "...##...", "..####..", ".##..##.", ".#....#.", "##.##.##", "##.##.##", "#......#", "#......#",
];

const SPINNER_FRAMES: [[&str; 5]; 4] = [
    ["..#..", ".###.", "#####", ".###.", "..#.."],
    ["#...#", ".#.#.", "..#..", ".#.#.", "#...#"],
    ["..#..", "..#..", "#####", "..#..", "..#.."],
    ["#...#", ".###.", "..#..", ".###.", "#...#"],
];

pub fn to_single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[inline]
pub fn put_pixel_checked(img: &mut RgbImage, x: i32, y: i32, color: Color) {
    if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
        img.put_pixel(x as u32, y as u32, Rgb(color));
    }
}

pub fn fill_rect(img: &mut RgbImage, x0: i32, y0: i32, x1: i32, y1: i32, color: Color) {
    let sx = x0.max(0);
    let sy = y0.max(0);
    let ex = x1.min(img.width() as i32 - 1);
    let ey = y1.min(img.height() as i32 - 1);
    if ex < sx || ey < sy {
        return;
    }
    let rgb = Rgb(color);
    for py in sy..=ey {
        for px in sx..=ex {
            img.put_pixel(px as u32, py as u32, rgb);
        }
    }
}

pub fn outline_rect(img: &mut RgbImage, x0: i32, y0: i32, x1: i32, y1: i32, color: Color) {
    draw_hline(img, x0, x1, y0, color);
    draw_hline(img, x0, x1, y1, color);
    draw_vline(img, x0, y0, y1, color);
    draw_vline(img, x1, y0, y1, color);
}

pub fn draw_hline(img: &mut RgbImage, x0: i32, x1: i32, y: i32, color: Color) {
    fill_rect(img, x0.min(x1), y, x0.max(x1), y, color);
}

pub fn draw_vline(img: &mut RgbImage, x: i32, y0: i32, y1: i32, color: Color) {
    fill_rect(img, x, y0.min(y1), x, y0.max(y1), color);
}

pub fn draw_pixel_diamond(img: &mut RgbImage, cx: i32, cy: i32, color: Color) {
    for dy in -4i32..=4 {
        let span = 4 - dy.abs();
        for dx in -span..=span {
            put_pixel_checked(img, cx + dx, cy + dy, color);
        }
    }
}

pub fn draw_pixel_sprite(
    img: &mut RgbImage,
    x: i32,
    y: i32,
    tid: ToolId,
    color: Color,
    scale: i32,
) {
    let sprite = match tid {
        ToolId::ClaudeCode => &SPRITE_CLAUDE,
        ToolId::Cursor => &SPRITE_CURSOR,
        ToolId::Antigravity => &SPRITE_AGY,
    };
    for (ry, row) in sprite.iter().enumerate() {
        for (rx, ch) in row.bytes().enumerate() {
            if ch == b'#' {
                let px = x + (rx as i32) * scale;
                let py = y + (ry as i32) * scale;
                fill_rect(img, px, py, px + scale - 1, py + scale - 1, color);
            }
        }
    }
}

pub fn draw_pixel_spinner(
    img: &mut RgbImage,
    x: i32,
    y: i32,
    anim_tick: u64,
    color: Color,
    scale: i32,
) {
    let frame = &SPINNER_FRAMES[(anim_tick as usize) % SPINNER_FRAMES.len()];
    for (ry, row) in frame.iter().enumerate() {
        for (rx, ch) in row.bytes().enumerate() {
            if ch == b'#' {
                let px = x + (rx as i32) * scale;
                let py = y + (ry as i32) * scale;
                fill_rect(img, px, py, px + scale - 1, py + scale - 1, color);
            }
        }
    }
}

pub fn bar_colors(percent: Option<f64>, pal: &TerminalPalette) -> (Color, Color) {
    match percent {
        None => (pal.bar_muted_dim, pal.bar_muted_dim),
        Some(p) if p >= 90.0 => (pal.bar_red, pal.bar_red_dim),
        Some(p) if p >= 75.0 => (pal.bar_amber, pal.bar_amber_dim),
        Some(_) => (pal.bar_green, pal.bar_green_dim),
    }
}

/// Integer blend a -> b by num/den (identical rounding to the Python renderer).
pub(crate) fn mix(a: Color, b: Color, num: i64, den: i64) -> Color {
    std::array::from_fn(|c| ((i64::from(a[c]) * (den - num) + i64::from(b[c]) * num) / den) as u8)
}

/// Fill color of column `i` of a `width`-px quota bar: green up to 50%, green->amber to
/// 75%, amber->red to 90%, red beyond.
pub fn gradient_color(i: i32, width: i32, pal: &TerminalPalette) -> Color {
    let (pos, w) = (i64::from(i) * 100, i64::from(width));
    if pos < 50 * w {
        pal.bar_green
    } else if pos < 75 * w {
        mix(pal.bar_green, pal.bar_amber, pos - 50 * w, 25 * w)
    } else if pos < 90 * w {
        mix(pal.bar_amber, pal.bar_red, pos - 75 * w, 15 * w)
    } else {
        pal.bar_red
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_pixel_bar(
    img: &mut RgbImage,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    percent: Option<f64>,
    is_thinking: bool,
    anim_tick: u64,
    pal: &TerminalPalette,
) -> (Color, Color) {
    let (fill_col, dim_col) = bar_colors(percent, pal);
    let clamped = percent.unwrap_or(0.0).clamp(0.0, 100.0);
    let mut fill_w = ((width as f64) * clamped / 100.0) as i32;
    if clamped > 0.0 && fill_w < 4 {
        fill_w = 4;
    }

    // The fill is a positional gradient (flat when the percent is unknown).
    let gradient = percent.is_some();
    let sweep_x =
        (is_thinking && fill_w > 12).then(|| x + ((anim_tick * 8) % fill_w as u64) as i32);
    for px in x..x + fill_w {
        let mut col = if gradient {
            gradient_color(px - x, width, pal)
        } else {
            fill_col
        };
        if sweep_x.is_some_and(|sx| (sx..sx + 12).contains(&px)) {
            // A lighter 12 px band sweeps across the filled part while thinking.
            col = col.map(|c| ((u16::from(c) + 255) / 2) as u8);
        }
        fill_rect(img, px, y, px, y + height - 1, col);
    }

    let span = width.max(16) as u64;
    let pulse_x = x + ((anim_tick * 16) % span) as i32;
    let mut px = x + fill_w;
    while px < x + width {
        let is_pulse = is_thinking && (px - pulse_x).abs() <= 9;
        let dot_col = if is_pulse { fill_col } else { dim_col };
        let x2 = (px + 1).min(x + width - 1);
        let mut py = y;
        while py < y + height {
            let y2 = (py + 1).min(y + height - 1);
            fill_rect(img, px, py, x2, y2, dot_col);
            py += 3;
        }
        px += 3;
    }

    (fill_col, dim_col)
}

/// Font family/weight, matching Python `themes.load_font(bold=..., mono=...)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Mono,
    MonoBold,
    Sans,
    SansBold,
}

impl Face {
    pub fn mono(bold: bool) -> Self {
        if bold {
            Face::MonoBold
        } else {
            Face::Mono
        }
    }

    pub fn sans(bold: bool) -> Self {
        if bold {
            Face::SansBold
        } else {
            Face::Sans
        }
    }
}

/// Ink bounds of a string drawn at (0, 0), like Pillow `draw.textbbox((0, 0), ...)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextBox {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

#[derive(Clone)]
pub struct FontEngine {
    mono: Option<FontArc>,
    mono_bold: Option<FontArc>,
    sans: Option<FontArc>,
    sans_bold: Option<FontArc>,
}

impl Default for FontEngine {
    fn default() -> Self {
        Self::load()
    }
}

impl FontEngine {
    /// Same candidate order as Python `themes._FONT_CANDIDATES`.
    pub fn load() -> Self {
        let mono = load_first_font(&[
            r"C:\Windows\Fonts\CascadiaMono.ttf",
            r"C:\Windows\Fonts\consola.ttf",
            r"C:\Windows\Fonts\cour.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        ]);
        let mono_bold = load_first_font(&[
            r"C:\Windows\Fonts\consolab.ttf",
            r"C:\Windows\Fonts\CascadiaMono.ttf",
            r"C:\Windows\Fonts\courbd.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
        ]);
        let sans = load_first_font(&[
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ]);
        let sans_bold = load_first_font(&[
            r"C:\Windows\Fonts\segoeuib.ttf",
            r"C:\Windows\Fonts\arialbd.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        ]);
        Self {
            mono,
            mono_bold,
            sans,
            sans_bold,
        }
    }

    fn face(&self, face: Face) -> Option<&FontArc> {
        let primary = match face {
            Face::Mono => &self.mono,
            Face::MonoBold => &self.mono_bold,
            Face::Sans => &self.sans,
            Face::SansBold => &self.sans_bold,
        };
        primary
            .as_ref()
            .or(self.mono.as_ref())
            .or(self.sans.as_ref())
    }

    /// Text width in pixels, truncated like Python's `int(draw.textlength(...))`.
    pub fn measure_text(&self, text: &str, px: f32, bold: bool) -> i32 {
        self.measure_face(text, px, Face::mono(bold)) as i32
    }

    /// Exact text width (Pillow `textlength`) in the monospace face.
    pub fn measure_text_f(&self, text: &str, px: f32, bold: bool) -> f32 {
        self.measure_face(text, px, Face::mono(bold))
    }

    /// Pillow `textbbox((0, 0), text)`: x0 = min(0, ink left), x1 = max(advance, ink
    /// right), y0/y1 = ink top/bottom measured from the ascender line.
    pub fn text_bbox(&self, text: &str, px: f32, face: Face) -> TextBox {
        let line = to_single_line(text);
        let mut bb = TextBox {
            x0: 0,
            y0: i32::MAX,
            x1: self.measure_face(&line, px, face) as i32,
            y1: i32::MIN,
        };
        if let Some(font) = self.face(face) {
            let scale = pillow_scale(font, px);
            let scaled = font.as_scaled(scale);
            let baseline = scaled.ascent().ceil();
            let mut cursor_x = 0.0f32;
            for ch in line.chars() {
                let gid = scaled.glyph_id(ch);
                let glyph = gid.with_scale_and_position(scale, ab_glyph::point(cursor_x, baseline));
                if let Some(outlined) = font.outline_glyph(glyph) {
                    let r = outlined.px_bounds();
                    bb.x0 = bb.x0.min(r.min.x as i32);
                    bb.x1 = bb.x1.max(r.max.x as i32);
                    bb.y0 = bb.y0.min(r.min.y as i32);
                    bb.y1 = bb.y1.max(r.max.y as i32);
                }
                cursor_x += scaled.h_advance(gid).round();
            }
        }
        if bb.y0 > bb.y1 {
            (bb.y0, bb.y1) = (0, 0);
        }
        bb
    }

    /// Exact text width (Pillow `textlength`): sum of whole-pixel advances.
    pub fn measure_face(&self, text: &str, px: f32, face: Face) -> f32 {
        let line = to_single_line(text);
        if line.is_empty() {
            return 0.0;
        }
        if let Some(font) = self.face(face) {
            let scaled = font.as_scaled(pillow_scale(font, px));
            line.chars()
                .map(|ch| scaled.h_advance(scaled.glyph_id(ch)).round())
                .sum()
        } else {
            let step = (px * 0.62).round().max(4.0);
            line.chars().count() as f32 * step
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &self,
        img: &mut RgbImage,
        x: i32,
        y: i32,
        text: &str,
        px: f32,
        bold: bool,
        color: Color,
    ) {
        self.draw_face(img, x, y, text, px, Face::mono(bold), color);
    }

    /// Draw text with Pillow's default anchor "la" (y is the ascender line).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_face(
        &self,
        img: &mut RgbImage,
        x: i32,
        y: i32,
        text: &str,
        px: f32,
        face: Face,
        color: Color,
    ) {
        let line = to_single_line(text);
        if line.is_empty() {
            return;
        }
        if let Some(font) = self.face(face) {
            let scale = pillow_scale(font, px);
            let scaled = font.as_scaled(scale);
            // Pillow's default anchor "la": y is the ascender line, baseline = y + ascent.
            let baseline = (y as f32 + scaled.ascent()).ceil();
            let mut cursor_x = x as f32;
            for ch in line.chars() {
                let gid = scaled.glyph_id(ch);
                let glyph = gid.with_scale_and_position(scale, ab_glyph::point(cursor_x, baseline));
                if let Some(outlined) = font.outline_glyph(glyph) {
                    let bounds = outlined.px_bounds();
                    outlined.draw(|gx, gy, cov| {
                        let px_x = bounds.min.x as i32 + gx as i32;
                        let px_y = bounds.min.y as i32 + gy as i32;
                        if px_x >= 0
                            && px_y >= 0
                            && (px_x as u32) < img.width()
                            && (px_y as u32) < img.height()
                            && cov > 0.02
                        {
                            let bg = img.get_pixel(px_x as u32, px_y as u32).0;
                            let a = cov.clamp(0.0, 1.0);
                            let inv = 1.0 - a;
                            let blended = [
                                (color[0] as f32 * a + bg[0] as f32 * inv) as u8,
                                (color[1] as f32 * a + bg[1] as f32 * inv) as u8,
                                (color[2] as f32 * a + bg[2] as f32 * inv) as u8,
                            ];
                            img.put_pixel(px_x as u32, px_y as u32, Rgb(blended));
                        }
                    });
                }
                // Hinted fonts advance in whole pixels in FreeType/Pillow.
                cursor_x += scaled.h_advance(gid).round();
            }
        } else {
            draw_bitmap_fallback(img, x, y, &line, px, color);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_clipped(
        &self,
        img: &mut RgbImage,
        x: i32,
        y: i32,
        text: &str,
        px: f32,
        bold: bool,
        color: Color,
        max_width: i32,
    ) {
        self.draw_face_clipped(img, x, y, text, px, Face::mono(bold), color, max_width);
    }

    /// Port of Python `widgets.draw_text_clipped`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_face_clipped(
        &self,
        img: &mut RgbImage,
        x: i32,
        y: i32,
        text: &str,
        px: f32,
        face: Face,
        color: Color,
        max_width: i32,
    ) {
        let candidate = clip_with_ellipsis(&to_single_line(text), max_width as f32, |t| {
            self.measure_face(t, px, face)
        });
        self.draw_face(img, x, y, &candidate, px, face, color);
    }
}

/// Pillow's `ImageFont.truetype(size=N)` makes the em box N pixels tall, while ab_glyph's
/// `PxScale` is the ascent-to-descent height. Convert so glyphs match Pillow's size.
fn pillow_scale(font: &FontArc, px: f32) -> PxScale {
    match font.units_per_em() {
        Some(upem) if upem > 0.0 => PxScale::from(px * font.height_unscaled() / upem),
        _ => PxScale::from(px),
    }
}

/// Port of Python `widgets.draw_text_clipped`: while too wide, drop two characters and
/// append "…" (so later rounds replace the previous ellipsis plus one character).
pub fn clip_with_ellipsis(text: &str, max_width: f32, measure: impl Fn(&str) -> f32) -> String {
    let mut candidate: Vec<char> = text.chars().collect();
    while !candidate.is_empty() && measure(&candidate.iter().collect::<String>()) > max_width {
        if candidate.len() <= 2 {
            candidate.truncate(1);
            break;
        }
        candidate.truncate(candidate.len() - 2);
        candidate.push('…');
    }
    candidate.into_iter().collect()
}

fn load_first_font(candidates: &[&str]) -> Option<FontArc> {
    for path in candidates {
        let p = Path::new(path);
        if p.is_file() {
            if let Ok(bytes) = std::fs::read(p) {
                if let Ok(font) = FontArc::try_from_vec(bytes) {
                    return Some(font);
                }
            }
        }
    }
    None
}

fn draw_bitmap_fallback(img: &mut RgbImage, x: i32, y: i32, text: &str, px: f32, color: Color) {
    let scale = ((px / 8.0).round() as i32).max(1);
    let advance = 6 * scale;
    for (idx, ch) in text.chars().enumerate() {
        let cx = x + (idx as i32) * advance;
        if ch == ' ' {
            continue;
        }
        // Simple crisp rectangular fallback block per visible glyph
        fill_rect(img, cx, y + scale, cx + 4 * scale, y + 7 * scale, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_with_ellipsis_matches_python_algorithm() {
        // Truth table produced by Python widgets.draw_text_clipped with 10 px per char.
        let measure = |t: &str| t.chars().count() as f32 * 10.0;
        for (text, max_w, want) in [
            ("statusbar", 200.0, "statusbar"),
            ("statusbar", 90.0, "statusbar"),
            ("statusbar", 50.0, "stat…"),
            ("statusbar", 25.0, "s…"),
            ("ab", 5.0, "a"),
            ("abc", 5.0, "a"),
            ("", 10.0, ""),
            ("ñandú-ü", 40.0, "ñan…"),
        ] {
            assert_eq!(
                clip_with_ellipsis(text, max_w, measure),
                want,
                "{text:?} @ {max_w}"
            );
        }
    }
}

#[cfg(test)]
mod gradient_tests {
    use super::*;

    #[test]
    fn quota_bar_fill_is_a_green_amber_red_gradient() {
        let pal = &DARK_CLI;
        let w = 400;
        assert_eq!(gradient_color(0, w, pal), pal.bar_green);
        assert_eq!(gradient_color(199, w, pal), pal.bar_green);
        assert_eq!(gradient_color(300, w, pal), pal.bar_amber);
        assert_eq!(gradient_color(360, w, pal), pal.bar_red);
        assert_eq!(gradient_color(399, w, pal), pal.bar_red);
        let mid: Color = std::array::from_fn(|c| {
            ((u16::from(pal.bar_green[c]) + u16::from(pal.bar_amber[c])) / 2) as u8
        });
        assert_eq!(gradient_color(250, w, pal), mid);

        let mut img = RgbImage::from_pixel(w as u32, 10, image::Rgb(pal.bg));
        let (fill, _) = draw_pixel_bar(&mut img, 0, 0, w, 10, Some(95.0), false, 0, pal);
        assert_eq!(fill, pal.bar_red);
        assert_eq!(img.get_pixel(0, 5).0, pal.bar_green);
        assert_eq!(img.get_pixel(370, 5).0, pal.bar_red);
    }
}
