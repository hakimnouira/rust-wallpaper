//! Rainmeter-style native transparent floating desktop widget overlays.
//!
//! Renders crisp glassmorphic dark cards into 32-bit premultiplied ARGB DIBs
//! using pure-Rust rasterization + `ab_glyph` (`segoeui.ttf` / `segoeuib.ttf`)
//! and presents them via `UpdateLayeredWindow` at `HWND_BOTTOM`.

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use chrono::{Datelike, Local, NaiveDate};
use std::collections::HashMap;
use wallpaper_core::telemetry::SystemStats;
use wallpaper_core::widgets::{
    DesktopWidgetConfig, DesktopWidgetKind, WidgetBackdrop, WidgetOverlaySettings,
    WidgetThemePreset,
};

#[derive(Debug, Clone, PartialEq)]
pub enum WidgetInteraction {
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    MediaSeekPct(f32),
    PomodoroToggle,
    PomodoroReset,
    TodoToggle(usize),
    StocksToggleMode,
    QuickSearchOpen,
    HabitIncrement(usize),
    AudioToggleMute,
    AudioSetVolumePct(f32),
    AudioSelectDevice(String),
    MicToggleMute,
    MicSetVolumePct(f32),
    BrightnessSetPct(f32),
    IslandToggleExpand,
    VirtualDesktopSelect(u8),
    QuickAction(u8),
    /// Declarative scene action string from an `EwwStyle.action` (see `eww_layout` docs).
    SceneAction(String),
}

/// Premultiplied BGRA pixel buffer (matches Win32 32-bit DIB layout).
#[derive(Debug, Clone)]
pub struct PixelBuffer {
    pub width: u32,
    pub height: u32,
    /// Premultiplied BGRA bytes (`width * height * 4`).
    pub data: Vec<u8>,
}

impl PixelBuffer {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0u8; (width as usize) * (height as usize) * 4],
        }
    }

    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 || a == 0 {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        let sa = a as f32 / 255.0;
        let inv = 1.0 - sa;

        let dst_b = self.data[idx] as f32;
        let dst_g = self.data[idx + 1] as f32;
        let dst_r = self.data[idx + 2] as f32;
        let dst_a = self.data[idx + 3] as f32;

        let out_b = (b as f32 * sa + dst_b * inv).round().clamp(0.0, 255.0) as u8;
        let out_g = (g as f32 * sa + dst_g * inv).round().clamp(0.0, 255.0) as u8;
        let out_r = (r as f32 * sa + dst_r * inv).round().clamp(0.0, 255.0) as u8;
        let out_a = (a as f32 + dst_a * inv).round().clamp(0.0, 255.0) as u8;

        self.data[idx] = out_b;
        self.data[idx + 1] = out_g;
        self.data[idx + 2] = out_r;
        self.data[idx + 3] = out_a;
    }

    pub fn fill_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        rgba: [u8; 4],
    ) {
        let x0 = (x.floor() as i32).max(0);
        let y0 = (y.floor() as i32).max(0);
        let x1 = ((x + w).ceil() as i32).min(self.width as i32);
        let y1 = ((y + h).ceil() as i32).min(self.height as i32);
        let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);

        for py in y0..y1 {
            for px in x0..x1 {
                let fx = px as f32 + 0.5;
                let fy = py as f32 + 0.5;
                let dist = rounded_rect_sdf(fx - x, fy - y, w, h, r);
                if dist <= 0.5 {
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    let a = ((rgba[3] as f32) * cov).round() as u8;
                    self.blend_pixel(px, py, rgba[0], rgba[1], rgba[2], a);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        thickness: f32,
        rgba: [u8; 4],
    ) {
        let x0 = (x.floor() as i32).max(0);
        let y0 = (y.floor() as i32).max(0);
        let x1 = ((x + w).ceil() as i32).min(self.width as i32);
        let y1 = ((y + h).ceil() as i32).min(self.height as i32);
        let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);

        for py in y0..y1 {
            for px in x0..x1 {
                let fx = px as f32 + 0.5;
                let fy = py as f32 + 0.5;
                let dist = rounded_rect_sdf(fx - x, fy - y, w, h, r);
                if dist <= 0.5 && dist >= -thickness - 0.5 {
                    let outer = (0.5 - dist).clamp(0.0, 1.0);
                    let inner = (dist + thickness + 0.5).clamp(0.0, 1.0);
                    let cov = outer.min(inner);
                    let a = ((rgba[3] as f32) * cov).round() as u8;
                    self.blend_pixel(px, py, rgba[0], rgba[1], rgba[2], a);
                }
            }
        }
    }

    pub fn draw_circle_outline(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        thickness: f32,
        rgba: [u8; 4],
    ) {
        let x0 = ((cx - radius - thickness - 1.0).floor() as i32).max(0);
        let y0 = ((cy - radius - thickness - 1.0).floor() as i32).max(0);
        let x1 = ((cx + radius + thickness + 1.0).ceil() as i32).min(self.width as i32);
        let y1 = ((cy + radius + thickness + 1.0).ceil() as i32).min(self.height as i32);

        for py in y0..y1 {
            for px in x0..x1 {
                let dx = (px as f32 + 0.5) - cx;
                let dy = (py as f32 + 0.5) - cy;
                let d = (dx * dx + dy * dy).sqrt() - radius;
                let cov = (thickness * 0.5 + 0.5 - d.abs()).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = ((rgba[3] as f32) * cov).round() as u8;
                    self.blend_pixel(px, py, rgba[0], rgba[1], rgba[2], a);
                }
            }
        }
    }

    pub fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, rgba: [u8; 4]) {
        let min_x = (x0.min(x1) - thickness - 1.0).floor() as i32;
        let min_y = (y0.min(y1) - thickness - 1.0).floor() as i32;
        let max_x = (x0.max(x1) + thickness + 1.0).ceil() as i32;
        let max_y = (y0.max(y1) + thickness + 1.0).ceil() as i32;

        let vx = x1 - x0;
        let vy = y1 - y0;
        let len_sq = (vx * vx + vy * vy).max(1e-6);

        for py in min_y..=max_y {
            for px in min_x..=max_x {
                let fx = px as f32 + 0.5;
                let fy = py as f32 + 0.5;
                let t = (((fx - x0) * vx + (fy - y0) * vy) / len_sq).clamp(0.0, 1.0);
                let proj_x = x0 + t * vx;
                let proj_y = y0 + t * vy;
                let dist = ((fx - proj_x).powi(2) + (fy - proj_y).powi(2)).sqrt();
                let cov = (thickness * 0.5 + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let a = ((rgba[3] as f32) * cov).round() as u8;
                    self.blend_pixel(px, py, rgba[0], rgba[1], rgba[2], a);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_progress_bar(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        pct: f32,
        accent: [u8; 4],
        alpha_mul: f32,
    ) {
        let track_a = (46.0 * alpha_mul).round().clamp(0.0, 255.0) as u8;
        crate::studio_gfx::draw_progress_bar_skia(
            self,
            x,
            y,
            w,
            h,
            pct,
            [148, 163, 184, track_a],
            accent,
        );
    }
}

#[inline]
fn rounded_rect_sdf(px: f32, py: f32, w: f32, h: f32, r: f32) -> f32 {
    let half_w = w * 0.5;
    let half_h = h * 0.5;
    let cx = px - half_w;
    let cy = py - half_h;
    let qx = cx.abs() - (half_w - r);
    let qy = cy.abs() - (half_h - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

/// Loaded Windows UI fonts with graceful fallback when running headless/off-Windows.
pub struct OverlayFonts {
    pub regular: Option<FontArc>,
    pub bold: Option<FontArc>,
    /// Bundled OFL families (Inter, Inter Display, JetBrains Mono) used by the
    /// declarative scene renderer for real typography with weights & tracking.
    pub styled: Option<StyledFonts>,
}

impl Default for OverlayFonts {
    fn default() -> Self {
        Self::load_system()
    }
}

/// Bundled multi-weight font families (compiled into the binary, ~4 MB total).
#[derive(Debug, Clone)]
pub struct StyledFonts {
    /// `(weight, font)` pairs sorted by weight.
    pub inter: Vec<(u16, FontArc)>,
    pub display: Vec<(u16, FontArc)>,
    pub mono: Vec<(u16, FontArc)>,
}

macro_rules! bundle_font {
    ($bytes:expr) => {
        FontArc::try_from_slice(include_bytes!($bytes)).ok()
    };
}

impl StyledFonts {
    fn bundled() -> Self {
        Self {
            inter: [
                (300u16, bundle_font!("../assets/fonts/Inter-Light.ttf")),
                (400, bundle_font!("../assets/fonts/Inter-Regular.ttf")),
                (500, bundle_font!("../assets/fonts/Inter-Medium.ttf")),
                (600, bundle_font!("../assets/fonts/Inter-SemiBold.ttf")),
                (700, bundle_font!("../assets/fonts/Inter-Bold.ttf")),
            ]
            .into_iter()
            .filter_map(|(w, f)| f.map(|f| (w, f)))
            .collect(),
            display: [
                (
                    300u16,
                    bundle_font!("../assets/fonts/InterDisplay-Light.ttf"),
                ),
                (
                    600,
                    bundle_font!("../assets/fonts/InterDisplay-SemiBold.ttf"),
                ),
                (700, bundle_font!("../assets/fonts/InterDisplay-Bold.ttf")),
            ]
            .into_iter()
            .filter_map(|(w, f)| f.map(|f| (w, f)))
            .collect(),
            mono: [
                (
                    400u16,
                    bundle_font!("../assets/fonts/JetBrainsMono-Regular.ttf"),
                ),
                (
                    500,
                    bundle_font!("../assets/fonts/JetBrainsMono-Medium.ttf"),
                ),
                (700, bundle_font!("../assets/fonts/JetBrainsMono-Bold.ttf")),
            ]
            .into_iter()
            .filter_map(|(w, f)| f.map(|f| (w, f)))
            .collect(),
        }
    }

    /// Picks the closest available weight from a family (ties prefer the heavier cut).
    fn pick(family: &[(u16, FontArc)], weight: u16) -> Option<&FontArc> {
        family
            .iter()
            .min_by_key(|(w, _)| {
                let d = (*w as i32 - weight as i32).unsigned_abs();
                (d, std::cmp::Reverse(*w))
            })
            .map(|(_, f)| f)
    }

    /// Resolves a `font_family` string (`"inter"`, `"inter-display"`, `"mono"`) + weight.
    pub fn resolve(&self, family: Option<&str>, weight: u16) -> Option<&FontArc> {
        let fam = wallpaper_core::typography::FontFamily::parse(family.unwrap_or("inter"))?;
        match fam {
            wallpaper_core::typography::FontFamily::Inter => Self::pick(&self.inter, weight),
            wallpaper_core::typography::FontFamily::InterDisplay => {
                Self::pick(&self.display, weight).or_else(|| Self::pick(&self.inter, weight))
            }
            wallpaper_core::typography::FontFamily::JetBrainsMono => Self::pick(&self.mono, weight),
        }
    }
}

/// Process-wide bundled font set (parsed once; `FontArc` clones are ref-counted).
fn bundled_fonts() -> Option<StyledFonts> {
    static FONTS: std::sync::OnceLock<Option<StyledFonts>> = std::sync::OnceLock::new();
    FONTS.get_or_init(|| Some(StyledFonts::bundled())).clone()
}

impl OverlayFonts {
    pub fn load_system() -> Self {
        let regular = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf")
            .ok()
            .and_then(|b| FontArc::try_from_vec(b).ok());
        let bold = std::fs::read(r"C:\Windows\Fonts\segoeuib.ttf")
            .ok()
            .and_then(|b| FontArc::try_from_vec(b).ok())
            .or_else(|| regular.clone());
        Self {
            regular,
            bold,
            styled: bundled_fonts(),
        }
    }

    /// Font set without any fonts (tests / headless fallback text).
    pub fn none() -> Self {
        Self {
            regular: None,
            bold: None,
            styled: None,
        }
    }

    /// Resolves the font for a scene label: bundled family + weight first, then
    /// the system regular/bold faces.
    pub fn styled_font(&self, family: Option<&str>, weight: Option<u16>) -> Option<&FontArc> {
        let w = weight.unwrap_or(400).clamp(100, 900);
        self.styled
            .as_ref()
            .and_then(|s| s.resolve(family, w))
            .or({
                if w >= 600 {
                    self.bold.as_ref()
                } else {
                    self.regular.as_ref()
                }
            })
            .or(self.regular.as_ref())
    }
}

pub(crate) fn measure_text_w(font: Option<&FontArc>, text: &str, size_px: f32) -> f32 {
    let Some(font) = font else {
        return text.chars().count() as f32 * size_px * 0.56;
    };
    measure_text_tracked(Some(font), text, size_px, 0.0)
}

/// Cap-height ratio used to optically center uppercase digits/text.
pub(crate) const CAP_RATIO: f32 = 0.72;

/// Text advance width including letter-spacing (`tracking_em` × font size per glyph).
pub(crate) fn measure_text_tracked(
    font: Option<&FontArc>,
    text: &str,
    size_px: f32,
    tracking_em: f32,
) -> f32 {
    let Some(font) = font else {
        return text.chars().count() as f32 * size_px * 0.56;
    };
    let scaled = font.as_scaled(PxScale::from(size_px));
    let mut w = 0.0f32;
    let mut prev = None;
    let extra = tracking_em * size_px;
    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        if let Some(p) = prev {
            w += scaled.kern(p, gid);
        }
        w += scaled.h_advance(gid);
        w += extra;
        prev = Some(gid);
    }
    (w - extra).max(0.0)
}

/// Draws text with letter-spacing, baseline placed so the cap height is
/// vertically centered on `center_y`, and an optional 1px drop shadow.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_text_styled(
    buf: &mut PixelBuffer,
    font: Option<&FontArc>,
    text: &str,
    x: f32,
    center_y: f32,
    size_px: f32,
    tracking_em: f32,
    rgba: [u8; 4],
    shadow: bool,
) {
    let baseline = center_y + size_px * CAP_RATIO * 0.5;
    draw_text_baseline(
        buf,
        font,
        text,
        x,
        baseline,
        size_px,
        tracking_em,
        rgba,
        shadow,
    );
}

/// Draws text with a known baseline y and optional letter-spacing/shadow.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_text_baseline(
    buf: &mut PixelBuffer,
    font: Option<&FontArc>,
    text: &str,
    x: f32,
    baseline_y: f32,
    size_px: f32,
    tracking_em: f32,
    rgba: [u8; 4],
    shadow: bool,
) {
    let Some(font) = font else {
        draw_fallback_text(buf, text, x, baseline_y - size_px * 0.8, size_px, rgba);
        return;
    };
    if shadow && rgba[3] > 0 {
        let sa = ((rgba[3] as f32) * 0.35).round() as u8;
        if sa > 0 {
            draw_text_baseline(
                buf,
                Some(font),
                text,
                x,
                baseline_y + 1.0,
                size_px,
                tracking_em,
                [0, 0, 0, sa],
                false,
            );
        }
    }
    let scale = PxScale::from(size_px);
    let scaled = font.as_scaled(scale);
    let extra = tracking_em * size_px;
    let mut cursor_x = x;
    let mut prev_glyph = None;
    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        if let Some(prev) = prev_glyph {
            cursor_x += scaled.kern(prev, gid);
        }
        let glyph = gid.with_scale_and_position(scale, ab_glyph::point(cursor_x, baseline_y));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, cov| {
                let px = bounds.min.x as i32 + gx as i32;
                let py = bounds.min.y as i32 + gy as i32;
                let a = ((rgba[3] as f32) * cov).round().clamp(0.0, 255.0) as u8;
                buf.blend_pixel(px, py, rgba[0], rgba[1], rgba[2], a);
            });
        }
        cursor_x += scaled.h_advance(gid) + extra;
        prev_glyph = Some(gid);
    }
}

pub(crate) fn draw_text(
    buf: &mut PixelBuffer,
    font: Option<&FontArc>,
    text: &str,
    x: f32,
    y_top: f32,
    size_px: f32,
    rgba: [u8; 4],
) {
    let Some(font) = font else {
        draw_fallback_text(buf, text, x, y_top, size_px, rgba);
        return;
    };

    let scale = PxScale::from(size_px);
    let scaled = font.as_scaled(scale);
    let baseline_y = y_top + scaled.ascent();
    let mut cursor_x = x;
    let mut prev_glyph = None;

    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        if let Some(prev) = prev_glyph {
            cursor_x += scaled.kern(prev, gid);
        }
        let glyph = gid.with_scale_and_position(scale, ab_glyph::point(cursor_x, baseline_y));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, cov| {
                let px = bounds.min.x as i32 + gx as i32;
                let py = bounds.min.y as i32 + gy as i32;
                let a = ((rgba[3] as f32) * cov).round().clamp(0.0, 255.0) as u8;
                buf.blend_pixel(px, py, rgba[0], rgba[1], rgba[2], a);
            });
        }
        cursor_x += scaled.h_advance(gid);
        prev_glyph = Some(gid);
    }
}

fn draw_fallback_text(
    buf: &mut PixelBuffer,
    text: &str,
    x: f32,
    y_top: f32,
    size_px: f32,
    rgba: [u8; 4],
) {
    let cell = (size_px * 0.52).max(4.0);
    let mut cx = x;
    for ch in text.chars() {
        if !ch.is_whitespace() {
            buf.fill_rounded_rect(
                cx,
                y_top + size_px * 0.2,
                cell * 0.72,
                size_px * 0.65,
                1.5,
                rgba,
            );
        }
        cx += cell;
    }
}

pub fn parse_hex_rgb(hex: &str) -> [u8; 3] {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() >= 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&clean[0..2], 16),
            u8::from_str_radix(&clean[2..4], 16),
            u8::from_str_radix(&clean[4..6], 16),
        ) {
            return [r, g, b];
        }
    }
    [56, 189, 248]
}

pub(crate) fn scale_alpha(a: u8, opacity: f32) -> u8 {
    ((a as f32) * opacity.clamp(0.15, 1.0))
        .round()
        .clamp(0.0, 255.0) as u8
}

/// Renders a single floating desktop widget card into a premultiplied BGRA `PixelBuffer`.
pub fn render_widget_buffer(
    cfg: &DesktopWidgetConfig,
    stats: &SystemStats,
    fonts: &OverlayFonts,
) -> PixelBuffer {
    render_widget_buffer_themed(
        cfg,
        stats,
        fonts,
        WidgetThemePreset::FrostedGlass,
        false,
        None,
    )
}

pub(crate) fn fill_circle_px(buf: &mut PixelBuffer, cx: f32, cy: f32, radius: f32, rgba: [u8; 4]) {
    let x0 = ((cx - radius - 1.0).floor() as i32).max(0);
    let y0 = ((cy - radius - 1.0).floor() as i32).max(0);
    let x1 = ((cx + radius + 1.0).ceil() as i32).min(buf.width as i32);
    let y1 = ((cy + radius + 1.0).ceil() as i32).min(buf.height as i32);
    for py in y0..y1 {
        for px in x0..x1 {
            let d = ((px as f32 + 0.5 - cx).powi(2) + (py as f32 + 0.5 - cy).powi(2)).sqrt();
            let cov = (radius + 0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                let a = ((rgba[3] as f32) * cov).round() as u8;
                buf.blend_pixel(px, py, rgba[0], rgba[1], rgba[2], a);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ring_arc(
    buf: &mut PixelBuffer,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    progress: f32,
    track_rgba: [u8; 4],
    fill_rgba: [u8; 4],
) {
    crate::studio_gfx::draw_ring_arc_skia(
        buf, cx, cy, radius, thickness, progress, track_rgba, fill_rgba,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_sparkline(
    buf: &mut PixelBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    values: &[f32],
    color: [u8; 4],
    thickness: f32,
) {
    if values.len() < 2 {
        return;
    }
    let max_v = values.iter().copied().fold(1.0f32, f32::max).max(1.0);
    let step_x = w / (values.len() - 1) as f32;
    for i in 0..(values.len() - 1) {
        let x0 = x + i as f32 * step_x;
        let x1 = x + (i + 1) as f32 * step_x;
        let y0 = y + h - (values[i] / max_v).clamp(0.0, 1.0) * h;
        let y1 = y + h - (values[i + 1] / max_v).clamp(0.0, 1.0) * h;
        buf.draw_line(x0, y0, x1, y1, thickness, color);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn blit_rgba_rounded(
    buf: &mut PixelBuffer,
    dst_x: i32,
    dst_y: i32,
    dst_w: u32,
    dst_h: u32,
    src_w: u32,
    src_h: u32,
    rgba: &[u8],
    radius: f32,
    opacity: f32,
) {
    if src_w == 0 || src_h == 0 || rgba.len() < (src_w * src_h * 4) as usize {
        return;
    }
    for py in 0..dst_h {
        for px in 0..dst_w {
            let dist = rounded_rect_sdf(
                px as f32 + 0.5,
                py as f32 + 0.5,
                dst_w as f32,
                dst_h as f32,
                radius,
            );
            if dist > 0.5 {
                continue;
            }
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            let sx = ((px as f32 / dst_w as f32) * src_w as f32).min((src_w - 1) as f32) as u32;
            let sy = ((py as f32 / dst_h as f32) * src_h as f32).min((src_h - 1) as f32) as u32;
            let s_idx = ((sy * src_w + sx) * 4) as usize;
            let a = ((rgba[s_idx + 3] as f32) * cov * opacity)
                .round()
                .clamp(0.0, 255.0) as u8;
            buf.blend_pixel(
                dst_x + px as i32,
                dst_y + py as i32,
                rgba[s_idx],
                rgba[s_idx + 1],
                rgba[s_idx + 2],
                a,
            );
        }
    }
}

/// Which frosted style the daemon should pre-blur the wallpaper into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropStyle {
    /// Tokyo Night / Axarva / Nord: darkening-only blur (`BackdropSettings::DARK`).
    Dark,
    /// Studio Glass / Windows 11 acrylic (`BackdropSettings::ACRYLIC`).
    Acrylic,
}

/// Style requested by a pack kind; `None` for packs that never draw cards.
pub fn backdrop_style_for(
    kind: wallpaper_core::widgets::DesktopWidgetKind,
) -> Option<BackdropStyle> {
    use wallpaper_core::widgets::DesktopWidgetKind as K;
    match kind {
        K::StudioGlass | K::AtriumGlass => Some(BackdropStyle::Acrylic),
        K::TokyoRail
        | K::TokyoTopBox
        | K::TokyoDashboard
        | K::AxarvaTopBar
        | K::AxarvaCenter
        | K::AxarvaDock
        | K::AxarvaSidebar
        | K::AdiNordDashboard
        | K::NoctaliaBar
        | K::MaterialDash
        | K::YasbIslands => Some(BackdropStyle::Dark),
        _ => None,
    }
}

type BackdropSlot = Option<(
    u64,
    std::sync::Arc<wallpaper_core::backdrop::BackdropTexture>,
)>;
static WIDGET_BACKDROP_DARK: std::sync::Mutex<BackdropSlot> = std::sync::Mutex::new(None);
static WIDGET_BACKDROP_ACRYLIC: std::sync::Mutex<BackdropSlot> = std::sync::Mutex::new(None);

fn backdrop_slot(style: BackdropStyle) -> &'static std::sync::Mutex<BackdropSlot> {
    match style {
        BackdropStyle::Dark => &WIDGET_BACKDROP_DARK,
        BackdropStyle::Acrylic => &WIDGET_BACKDROP_ACRYLIC,
    }
}

/// Publishes (or clears) the pre-blurred wallpaper backdrop used by scene cards.
/// `key` must change whenever the wallpaper/geometry changes so widgets re-render.
/// The texture is shared (`Arc`), computed once by the daemon, and only
/// re-sampled lazily while painting cards - never on a per-frame timer.
pub fn set_widget_backdrop(
    style: BackdropStyle,
    key: u64,
    tex: Option<wallpaper_core::backdrop::BackdropTexture>,
) {
    let mut guard = backdrop_slot(style)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    match tex {
        Some(_) if guard.as_ref().map(|(k, _)| *k) == Some(key) => {}
        Some(t) => *guard = Some((key, std::sync::Arc::new(t))),
        None => *guard = None,
    }
}

/// Current backdrop for a style, or `None` while the daemon has not published one.
pub fn current_widget_backdrop(
    style: BackdropStyle,
) -> Option<std::sync::Arc<wallpaper_core::backdrop::BackdropTexture>> {
    backdrop_slot(style)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|(_, t)| t.clone())
}

fn current_backdrop_for(
    kind: wallpaper_core::widgets::DesktopWidgetKind,
) -> Option<std::sync::Arc<wallpaper_core::backdrop::BackdropTexture>> {
    backdrop_style_for(kind).and_then(current_widget_backdrop)
}

fn backdrop_key() -> u64 {
    [BackdropStyle::Dark, BackdropStyle::Acrylic]
        .iter()
        .filter_map(|st| {
            backdrop_slot(*st)
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|(k, _)| *k)
        })
        .fold(0u64, |acc, k| acc.rotate_left(17) ^ k)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let start = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or_default();
    let next = NaiveDate::from_ymd_opt(ny, nm, 1).unwrap_or_default();
    (next - start).num_days().max(28) as u32
}

fn draw_icon_play(buf: &mut PixelBuffer, cx: f32, cy: f32, size: f32, rgba: [u8; 4]) {
    crate::studio_gfx::draw_svg_icon(buf, crate::studio_gfx::StudioIcon::Play, cx, cy, size, rgba);
}

fn draw_icon_pause(buf: &mut PixelBuffer, cx: f32, cy: f32, size: f32, rgba: [u8; 4]) {
    crate::studio_gfx::draw_svg_icon(
        buf,
        crate::studio_gfx::StudioIcon::Pause,
        cx,
        cy,
        size,
        rgba,
    );
}

fn draw_icon_prev(buf: &mut PixelBuffer, cx: f32, cy: f32, size: f32, rgba: [u8; 4]) {
    crate::studio_gfx::draw_svg_icon(
        buf,
        crate::studio_gfx::StudioIcon::SkipBack,
        cx,
        cy,
        size,
        rgba,
    );
}

fn draw_icon_next(buf: &mut PixelBuffer, cx: f32, cy: f32, size: f32, rgba: [u8; 4]) {
    crate::studio_gfx::draw_svg_icon(
        buf,
        crate::studio_gfx::StudioIcon::SkipForward,
        cx,
        cy,
        size,
        rgba,
    );
}

fn draw_icon_music_note(buf: &mut PixelBuffer, cx: f32, cy: f32, size: f32, rgba: [u8; 4]) {
    crate::studio_gfx::draw_svg_icon(
        buf,
        crate::studio_gfx::StudioIcon::Music,
        cx,
        cy,
        size,
        rgba,
    );
}

fn draw_icon_check(buf: &mut PixelBuffer, cx: f32, cy: f32, size: f32, rgba: [u8; 4]) {
    crate::studio_gfx::draw_svg_icon(
        buf,
        crate::studio_gfx::StudioIcon::Check,
        cx,
        cy,
        size,
        rgba,
    );
}

fn format_mm_ss(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// Whether this widget kind renders a declarative pack with clickable actions.
/// True when a widget handles direct clicks even while locked (declarative packs
/// with `action` regions plus interactive native controls/sliders/buttons).
pub fn kind_is_interactive(kind: DesktopWidgetKind) -> bool {
    kind.eww_pack_id().is_some()
        || matches!(
            kind,
            DesktopWidgetKind::MediaPlayer
                | DesktopWidgetKind::PomodoroTimer
                | DesktopWidgetKind::QuickNotes
                | DesktopWidgetKind::StocksTicker
                | DesktopWidgetKind::QuickSearch
                | DesktopWidgetKind::HabitRings
                | DesktopWidgetKind::AudioSlider
                | DesktopWidgetKind::AudioDevices
                | DesktopWidgetKind::MicSlider
                | DesktopWidgetKind::BrightnessSlider
                | DesktopWidgetKind::DynamicIsland
                | DesktopWidgetKind::VirtualDesktop
                | DesktopWidgetKind::QuickActions
        )
}

pub fn widget_base_dimensions(cfg: &DesktopWidgetConfig) -> (f32, f32) {
    // Declarative packs define their own canvas size.
    if let Some(pack) = cfg
        .kind
        .eww_pack_id()
        .and_then(wallpaper_core::eww_layout::load_eww_pack)
    {
        return (pack.width as f32, pack.height as f32);
    }
    match cfg.kind {
        DesktopWidgetKind::Clock => {
            if cfg.analog_clock {
                (230.0, 230.0)
            } else {
                (290.0, 146.0)
            }
        }
        DesktopWidgetKind::SystemMonitor => (300.0, 214.0),
        DesktopWidgetKind::Weather => (280.0, 136.0),
        DesktopWidgetKind::UptimeBattery => (280.0, 132.0),
        DesktopWidgetKind::MediaPlayer => {
            if cfg.media_compact {
                (336.0, 74.0)
            } else {
                (388.0, 152.0)
            }
        }
        DesktopWidgetKind::AudioVisualizer => {
            if cfg.visualizer_circular {
                (220.0, 220.0)
            } else {
                (360.0, 128.0)
            }
        }
        DesktopWidgetKind::MiniCalendar => (300.0, 276.0),
        DesktopWidgetKind::QuickNotes => (300.0, 224.0),
        DesktopWidgetKind::PomodoroTimer => (260.0, 206.0),
        DesktopWidgetKind::StorageNetwork => (320.0, 214.0),
        DesktopWidgetKind::Greeting => (300.0, 88.0),
        DesktopWidgetKind::QuickSearch => (320.0, 68.0),
        DesktopWidgetKind::StocksTicker => (340.0, 108.0),
        DesktopWidgetKind::CustomApi => (300.0, 152.0),
        DesktopWidgetKind::ServiceMonitor => (300.0, 176.0),
        DesktopWidgetKind::RssFeed => (320.0, 180.0),
        DesktopWidgetKind::CalendarEvents => (320.0, 180.0),
        DesktopWidgetKind::CircularRings => (320.0, 128.0),
        DesktopWidgetKind::LiveSparkline => (320.0, 132.0),
        DesktopWidgetKind::HabitRings => (300.0, 130.0),
        DesktopWidgetKind::AudioSlider => (300.0, 96.0),
        DesktopWidgetKind::AudioDevices => (300.0, 196.0),
        DesktopWidgetKind::MicSlider => (300.0, 96.0),
        DesktopWidgetKind::KeyboardLayout => (240.0, 104.0),
        DesktopWidgetKind::DynamicIsland => {
            if cfg.island_expanded {
                (420.0, 132.0)
            } else {
                (360.0, 54.0)
            }
        }
        DesktopWidgetKind::BrightnessSlider => (300.0, 108.0),
        DesktopWidgetKind::VirtualDesktop => (300.0, 108.0),
        DesktopWidgetKind::QuickActions => (320.0, 96.0),
        DesktopWidgetKind::EwwDashboard => (360.0, 176.0),
        DesktopWidgetKind::TokyoSystray => (248.0, 248.0),
        DesktopWidgetKind::AxarvaSliders => (280.0, 152.0),
        DesktopWidgetKind::AdiArinBar => (396.0, 146.0),
        DesktopWidgetKind::TokyoDashboard => (756.0, 404.0),
        DesktopWidgetKind::AxarvaSidebar => (292.0, 546.0),
        DesktopWidgetKind::AdiNordDashboard => (768.0, 396.0),
        DesktopWidgetKind::DeskGlazeClock => (220.0, 116.0),
        DesktopWidgetKind::DeskGlazeWorkbench => (264.0, 152.0),
        // Every remaining pack kind returns its canvas size in the early branch above.
        DesktopWidgetKind::TokyoRail
        | DesktopWidgetKind::TokyoTopBox
        | DesktopWidgetKind::AxarvaTopBar
        | DesktopWidgetKind::AxarvaCenter
        | DesktopWidgetKind::AxarvaDock
        | DesktopWidgetKind::StudioGlass
        | DesktopWidgetKind::NoctaliaBar
        | DesktopWidgetKind::MaterialDash
        | DesktopWidgetKind::AtriumGlass
        | DesktopWidgetKind::YasbIslands => (300.0, 160.0),
    }
}

pub fn render_widget_buffer_themed(
    cfg: &DesktopWidgetConfig,
    stats: &SystemStats,
    fonts: &OverlayFonts,
    preset: WidgetThemePreset,
    light_mode: bool,
    album_art: Option<&(u32, u32, Vec<u8>)>,
) -> PixelBuffer {
    render_widget_buffer_studio(
        cfg,
        stats,
        fonts,
        preset,
        light_mode,
        WidgetBackdrop::Acrylic,
        None,
        false,
        album_art,
    )
}

/// Static memory a scene keeps while it is on screen: every widget's layered
/// bitmap at its real scale plus the shared blurred wallpaper backdrops. This is
/// what the gallery shows next to each scene ("~X MB"), so users can pick a
/// lightweight scene on low-RAM machines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SceneRenderStats {
    pub widgets: u32,
    /// Sum of all widget layer bitmaps (BGRA, physical px at scene scale).
    pub widget_bytes: u64,
    /// One DARK + one ACRYLIC blurred backdrop texture.
    pub backdrop_bytes: u64,
}

impl SceneRenderStats {
    pub fn total_bytes(&self) -> u64 {
        self.widget_bytes + self.backdrop_bytes
    }
}

/// Renders a complete desktop scene (wallpaper + every widget of the scene at
/// its resolved position) downsampled to `out_w` px, for the UI "Full Scenes"
/// gallery. Pure CPU, called only when the preview cache key changes.
fn scene_needs_style(scene: &wallpaper_core::scenes::ScenePreset, style: BackdropStyle) -> bool {
    scene
        .placements
        .iter()
        .filter_map(|p| backdrop_style_for(p.kind))
        .any(|s| s == style)
}

#[allow(clippy::too_many_arguments)]
pub fn render_scene_preview(
    scene: &wallpaper_core::scenes::ScenePreset,
    monitor: (u32, u32),
    stats: &SystemStats,
    fonts: &OverlayFonts,
    wallpaper: Option<&image::DynamicImage>,
    album_art: Option<&(u32, u32, Vec<u8>)>,
    out_w: u32,
) -> (PixelBuffer, SceneRenderStats) {
    use wallpaper_core::backdrop::{BackdropSettings, BackdropTexture};
    let mut mem = SceneRenderStats::default();
    let (w, h) = (monitor.0.max(320), monitor.1.max(200));
    let mut canvas = PixelBuffer::new(w, h);
    match wallpaper {
        Some(img) => {
            let scale =
                (w as f32 / img.width().max(1) as f32).max(h as f32 / img.height().max(1) as f32);
            let cw = (img.width() as f32 * scale).ceil() as u32;
            let ch = (img.height() as f32 * scale).ceil() as u32;
            let fitted = img.resize_exact(cw, ch, image::imageops::FilterType::Triangle);
            let rgba = fitted.to_rgba8();
            let ox = (cw - w) / 2;
            let oy = (ch - h) / 2;
            for y in 0..h {
                for x in 0..w {
                    let px = rgba.get_pixel((x + ox).min(cw - 1), (y + oy).min(ch - 1));
                    // Same dimming the desktop shows behind wallpapered scenes.
                    let k = 0.62;
                    canvas.blend_pixel(
                        x as i32,
                        y as i32,
                        (px[0] as f32 * k) as u8,
                        (px[1] as f32 * k) as u8,
                        (px[2] as f32 * k) as u8,
                        255,
                    );
                }
            }
            for (style, settings) in [
                (BackdropStyle::Dark, BackdropSettings::DARK),
                (BackdropStyle::Acrylic, BackdropSettings::ACRYLIC),
            ] {
                // Only the style(s) a scene actually uses are kept alive by the
                // daemon, so only those count toward the scene's RAM.
                if !scene_needs_style(scene, style) {
                    continue;
                }
                let tex = BackdropTexture::from_image(&fitted, settings);
                mem.backdrop_bytes += tex.image.as_raw().len() as u64;
                set_widget_backdrop(
                    style,
                    0x51ce_0000 ^ u64::from(w) << 16 ^ u64::from(h),
                    Some(tex),
                );
            }
        }
        None => {
            crate::gfx_assets::fill_tile_gradient(
                &mut canvas,
                0.0,
                0.0,
                w as f32,
                h as f32,
                0.0,
                [26, 27, 46, 255],
                Some([37, 41, 70, 255]),
            );
        }
    }
    for p in wallpaper_core::scenes::resolve_scene(scene, w, h) {
        let mut cfg = DesktopWidgetConfig::new(p.kind);
        cfg.enabled = true;
        cfg.locked = true;
        cfg.x = p.x;
        cfg.y = p.y;
        cfg.scale = p.scale;
        let buf = if p.kind.eww_pack_id().is_some() {
            render_widget_pack_assets(&cfg, stats, fonts, album_art).0
        } else {
            render_widget_buffer_studio(
                &cfg,
                stats,
                fonts,
                scene.preset,
                scene.light_mode,
                scene.backdrop,
                None,
                false,
                album_art,
            )
        };
        mem.widgets += 1;
        mem.widget_bytes += buf.data.len() as u64;
        for sy in 0..buf.height as i32 {
            for sx in 0..buf.width as i32 {
                let s_idx = ((sy as usize) * buf.width as usize + sx as usize) * 4;
                let a = buf.data[s_idx + 3];
                if a == 0 {
                    continue;
                }
                canvas.blend_pixel(
                    p.x + sx,
                    p.y + sy,
                    buf.data[s_idx + 2],
                    buf.data[s_idx + 1],
                    buf.data[s_idx],
                    a,
                );
            }
        }
    }
    // Box-filter downsample to the requested gallery width.
    let out_w = out_w.clamp(160, w);
    let out_h = ((out_w as f32 * h as f32 / w as f32).round() as u32).max(90);
    let mut out = PixelBuffer::new(out_w, out_h);
    let fx = w as f32 / out_w as f32;
    let fy = h as f32 / out_h as f32;
    for oy in 0..out_h {
        let y0 = (oy as f32 * fy) as u32;
        let y1 = (((oy + 1) as f32 * fy) as u32).clamp(y0 + 1, h);
        for ox in 0..out_w {
            let x0 = (ox as f32 * fx) as u32;
            let x1 = (((ox + 1) as f32 * fx) as u32).clamp(x0 + 1, w);
            let (mut b, mut g, mut r, mut a, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for y in y0..y1 {
                let row = y as usize * w as usize * 4;
                for x in x0..x1 {
                    let i = row + x as usize * 4;
                    b += u32::from(canvas.data[i]);
                    g += u32::from(canvas.data[i + 1]);
                    r += u32::from(canvas.data[i + 2]);
                    a += u32::from(canvas.data[i + 3]);
                    n += 1;
                }
            }
            let n = n.max(1);
            let o = ((oy as usize) * out_w as usize + ox as usize) * 4;
            out.data[o] = (b / n) as u8;
            out.data[o + 1] = (g / n) as u8;
            out.data[o + 2] = (r / n) as u8;
            out.data[o + 3] = (a / n) as u8;
        }
    }
    (out, mem)
}

#[allow(clippy::too_many_arguments)]
/// Renders a declarative pack widget with live assets (avatar, album art,
/// blurred wallpaper backdrop) and returns clickable regions in logical px.
pub fn render_widget_pack_assets(
    cfg: &DesktopWidgetConfig,
    stats: &SystemStats,
    fonts: &OverlayFonts,
    album_art: Option<&(u32, u32, Vec<u8>)>,
) -> (PixelBuffer, Vec<crate::eww_renderer::HitRegion>) {
    let Some(id) = cfg.kind.eww_pack_id() else {
        return (PixelBuffer::new(64, 64), Vec::new());
    };
    let Some(pack) = wallpaper_core::eww_layout::load_eww_pack(id) else {
        return (PixelBuffer::new(64, 64), Vec::new());
    };
    let assets = crate::eww_renderer::EwwAssets {
        avatar: wallpaper_core::user_assets::load_avatar_rgba(),
        album_art: album_art.cloned(),
        backdrop: current_backdrop_for(cfg.kind).map(|t| (*t).clone()),
        origin: (cfg.x as f32, cfg.y as f32),
    };
    let out = crate::eww_renderer::render_eww_pack_assets(
        &pack,
        stats,
        fonts,
        cfg.scale.clamp(0.5, 2.5),
        cfg.opacity.clamp(0.2, 1.0),
        &assets,
    );
    (out.buf, out.hits)
}

#[allow(clippy::too_many_arguments)]
pub fn render_widget_buffer_studio(
    cfg: &DesktopWidgetConfig,
    stats: &SystemStats,
    fonts: &OverlayFonts,
    preset: WidgetThemePreset,
    light_mode: bool,
    backdrop: WidgetBackdrop,
    wallpaper_accent: Option<[u8; 3]>,
    auto_theme_from_wallpaper: bool,
    album_art: Option<&(u32, u32, Vec<u8>)>,
) -> PixelBuffer {
    let s = cfg.scale.clamp(0.5, 2.5);
    let op = cfg.opacity.clamp(0.2, 1.0);
    if cfg.kind.eww_pack_id().is_some() {
        return render_widget_pack_assets(cfg, stats, fonts, album_art).0;
    }
    let [ar, ag, ab] = if auto_theme_from_wallpaper {
        if let Some(wp_rgb) = wallpaper_accent {
            crate::studio_gfx::derive_auto_accent_rgb(wp_rgb, !light_mode)
        } else {
            parse_hex_rgb(&cfg.accent_hex)
        }
    } else {
        parse_hex_rgb(&cfg.accent_hex)
    };

    let (base_w, base_h) = widget_base_dimensions(cfg);

    let width = (base_w * s).round().max(64.0) as u32;
    let height = (base_h * s).round().max(64.0) as u32;
    let mut buf = PixelBuffer::new(width, height);

    // Repo-exact Eww widgets render with their authentic source repo palette & border
    // by default; users can still override BG, radius, border, accent, and title freely.
    let eff_preset = match cfg.kind {
        DesktopWidgetKind::TokyoSystray => WidgetThemePreset::TokyoNight,
        DesktopWidgetKind::AxarvaSliders => WidgetThemePreset::AxarvaVelvet,
        DesktopWidgetKind::AdiArinBar => WidgetThemePreset::AdiPaper,
        _ => preset,
    };

    let (bg, border, title_col, text_col, muted_col, track_col) = match (eff_preset, light_mode) {
        (WidgetThemePreset::EditorialMinimal, false) => (
            [10, 14, 22, scale_alpha(52, op)],
            [ar, ag, ab, scale_alpha(0, op)],
            [ar, ag, ab, scale_alpha(245, op)],
            [250, 252, 255, scale_alpha(252, op)],
            [203, 213, 225, scale_alpha(225, op)],
            [255, 255, 255, scale_alpha(44, op)],
        ),
        (WidgetThemePreset::EditorialMinimal, true) => (
            [248, 250, 252, scale_alpha(86, op)],
            [ar, ag, ab, scale_alpha(0, op)],
            [ar, ag, ab, scale_alpha(245, op)],
            [15, 23, 42, scale_alpha(250, op)],
            [51, 65, 85, scale_alpha(225, op)],
            [15, 23, 42, scale_alpha(44, op)],
        ),
        (WidgetThemePreset::NeonHud, _) => (
            [6, 9, 16, scale_alpha(224, op)],
            [ar, ag, ab, scale_alpha(210, op)],
            [ar, ag, ab, scale_alpha(250, op)],
            [240, 249, 255, scale_alpha(252, op)],
            [148, 163, 184, scale_alpha(220, op)],
            [ar, ag, ab, scale_alpha(42, op)],
        ),
        (WidgetThemePreset::TokyoNight, _) => (
            [26, 27, 38, scale_alpha(232, op)],
            [122, 162, 247, scale_alpha(120, op)],
            [187, 154, 247, scale_alpha(248, op)],
            [169, 177, 214, scale_alpha(252, op)],
            [120, 130, 168, scale_alpha(230, op)],
            [30, 32, 46, scale_alpha(210, op)],
        ),
        (WidgetThemePreset::AxarvaVelvet, _) => (
            [18, 18, 18, scale_alpha(252, op)],
            [211, 93, 110, scale_alpha(135, op)],
            [211, 93, 110, scale_alpha(250, op)],
            [255, 213, 205, scale_alpha(252, op)],
            [182, 152, 148, scale_alpha(225, op)],
            [78, 78, 78, scale_alpha(150, op)],
        ),
        (WidgetThemePreset::AdiPaper, _) => (
            [245, 238, 230, 255],
            [22, 22, 22, 255],
            [192, 67, 100, 255],
            [21, 21, 21, 255],
            [92, 82, 76, 255],
            [216, 206, 194, 255],
        ),
        (WidgetThemePreset::DeskGlazePaper, false) => (
            [43, 37, 32, scale_alpha(232, op)],
            [241, 230, 214, scale_alpha(52, op)],
            [180, 85, 45, scale_alpha(250, op)],
            [241, 230, 214, scale_alpha(252, op)],
            [203, 188, 168, scale_alpha(230, op)],
            [74, 63, 54, scale_alpha(200, op)],
        ),
        (WidgetThemePreset::DeskGlazePaper, true) => (
            [247, 240, 227, scale_alpha(244, op)],
            [74, 59, 42, scale_alpha(78, op)],
            [180, 85, 45, scale_alpha(250, op)],
            [74, 59, 42, scale_alpha(252, op)],
            [118, 98, 76, scale_alpha(225, op)],
            [226, 216, 198, scale_alpha(220, op)],
        ),
        (WidgetThemePreset::FrostedGlass, true) => (
            [244, 247, 252, scale_alpha(216, op)],
            [ar, ag, ab, scale_alpha(120, op)],
            [ar, ag, ab, scale_alpha(235, op)],
            [15, 23, 42, scale_alpha(248, op)],
            [71, 85, 105, scale_alpha(225, op)],
            [15, 23, 42, scale_alpha(38, op)],
        ),
        (WidgetThemePreset::FrostedGlass, false) => (
            [11, 16, 28, scale_alpha(208, op)],
            [ar, ag, ab, scale_alpha(96, op)],
            [ar, ag, ab, scale_alpha(235, op)],
            [248, 250, 252, scale_alpha(250, op)],
            [148, 163, 184, scale_alpha(220, op)],
            [255, 255, 255, scale_alpha(32, op)],
        ),
    };
    let bg = if let Some(hex) = cfg.bg_hex.as_deref() {
        let trimmed = hex.trim();
        if trimmed.len() >= 6 {
            let [br, bg_g, bb] = parse_hex_rgb(trimmed);
            [br, bg_g, bb, bg[3]]
        } else {
            bg
        }
    } else {
        bg
    };
    let accent = [ar, ag, ab, scale_alpha(240, op)];

    let pad = crate::studio_gfx::snap_4(16.0 * s).max(8.0);
    let default_radius = match eff_preset {
        WidgetThemePreset::NeonHud
        | WidgetThemePreset::TokyoNight
        | WidgetThemePreset::AdiPaper => crate::studio_gfx::snap_4(12.0 * s),
        WidgetThemePreset::AxarvaVelvet => crate::studio_gfx::snap_4(12.0 * s),
        _ => crate::studio_gfx::snap_4(16.0 * s),
    };
    let radius = cfg
        .corner_radius
        .map(|r| r.clamp(0.0, 32.0) * s)
        .unwrap_or(default_radius);
    let default_border_w = match eff_preset {
        WidgetThemePreset::AdiPaper => (1.8 * s).max(1.2),
        WidgetThemePreset::NeonHud => (1.8 * s).max(1.2),
        WidgetThemePreset::EditorialMinimal | WidgetThemePreset::AxarvaVelvet => 0.0,
        _ => (1.1 * s).max(1.0),
    };
    let border_w = cfg
        .border_width
        .map(|bw| bw.clamp(0.0, 4.0) * s)
        .unwrap_or(default_border_w);
    // TokyoSystray draws 4 individual floating leaf-shaped cards (no outer wrapper box).
    if cfg.kind != DesktopWidgetKind::TokyoSystray {
        let shadow_inset = if cfg.kind == DesktopWidgetKind::AdiArinBar {
            5.0 * s
        } else {
            4.0 * s
        };
        let card_x = 2.0 * s;
        let card_y = 1.5 * s;
        let cw = (width as f32 - shadow_inset - 1.0 * s).max(16.0);
        let ch = (height as f32 - shadow_inset - 2.0 * s).max(16.0);
        // Multi-pass soft Gaussian-approximated drop shadow via tiny-skia
        crate::studio_gfx::fill_soft_shadow(
            &mut buf,
            card_x,
            card_y,
            cw,
            ch,
            radius,
            (if cfg.kind == DesktopWidgetKind::AdiArinBar {
                5.5
            } else {
                7.0
            }) * s,
            2.5 * s,
            scale_alpha(
                if cfg.kind == DesktopWidgetKind::AdiArinBar {
                    52
                } else {
                    68
                },
                op,
            ),
        );
        // Anti-aliased glass card surface with Acrylic grain or Mica wallpaper tint wash
        let eff_backdrop = if cfg.kind == DesktopWidgetKind::AdiArinBar {
            WidgetBackdrop::Off
        } else {
            backdrop
        };
        let tint_rgb = wallpaper_accent.or(Some([ar, ag, ab]));
        crate::studio_gfx::fill_rounded_card(
            &mut buf,
            card_x,
            card_y,
            cw,
            ch,
            radius,
            bg,
            eff_backdrop,
            tint_rgb,
            light_mode,
        );
        // Top-weighted 1px specular glass rim highlight (skips matte paper AdiArinBar)
        if cfg.kind != DesktopWidgetKind::AdiArinBar
            && eff_preset != WidgetThemePreset::EditorialMinimal
        {
            crate::studio_gfx::stroke_specular_rim(
                &mut buf,
                card_x,
                card_y,
                cw,
                ch,
                radius,
                (1.0 * s).max(0.85),
                light_mode,
                op,
            );
        }
        if border_w > 0.05 && (border[3] > 0 || cfg.border_width.is_some()) {
            let eff_border = if border[3] == 0 {
                [ar, ag, ab, scale_alpha(200, op)]
            } else {
                border
            };
            crate::studio_gfx::stroke_rounded_border(
                &mut buf, card_x, card_y, cw, ch, radius, border_w, eff_border,
            );
        } else if eff_preset == WidgetThemePreset::EditorialMinimal {
            // Editorial Minimal: thin crisp left accent bar
            buf.fill_rounded_rect(
                card_x + 3.0 * s,
                card_y + 12.0 * s,
                3.0 * s,
                (ch - 24.0 * s).max(8.0),
                1.5 * s,
                accent,
            );
        }
    }

    let regular = fonts.regular.as_ref();
    let bold = fonts.bold.as_ref().or(regular);

    match cfg.kind {
        // Declarative packs are rendered by the Eww pack engine above.
        DesktopWidgetKind::TokyoDashboard
        | DesktopWidgetKind::TokyoRail
        | DesktopWidgetKind::TokyoTopBox
        | DesktopWidgetKind::AxarvaSidebar
        | DesktopWidgetKind::AxarvaTopBar
        | DesktopWidgetKind::AxarvaCenter
        | DesktopWidgetKind::AxarvaDock
        | DesktopWidgetKind::AdiNordDashboard
        | DesktopWidgetKind::DeskGlazeClock
        | DesktopWidgetKind::DeskGlazeWorkbench
        | DesktopWidgetKind::StudioGlass
        | DesktopWidgetKind::NoctaliaBar
        | DesktopWidgetKind::MaterialDash
        | DesktopWidgetKind::AtriumGlass
        | DesktopWidgetKind::YasbIslands => {}
        DesktopWidgetKind::Clock => {
            let now = chrono::Local::now();
            if cfg.analog_clock {
                let cx = width as f32 * 0.5;
                let cy = height as f32 * 0.48;
                let r = 74.0 * s;
                buf.draw_circle_outline(cx, cy, r, 2.0 * s, [148, 163, 184, scale_alpha(120, op)]);
                for tick in 0..12 {
                    let ang =
                        (tick as f32) * std::f32::consts::TAU / 12.0 - std::f32::consts::FRAC_PI_2;
                    let r_in = if tick % 3 == 0 {
                        r - 10.0 * s
                    } else {
                        r - 5.0 * s
                    };
                    buf.draw_line(
                        cx + ang.cos() * r_in,
                        cy + ang.sin() * r_in,
                        cx + ang.cos() * (r - 2.0 * s),
                        cy + ang.sin() * (r - 2.0 * s),
                        if tick % 3 == 0 { 2.0 * s } else { 1.2 * s },
                        muted_col,
                    );
                }
                let hour = (now.format("%I").to_string().parse::<f32>().unwrap_or(12.0) % 12.0)
                    + now.format("%M").to_string().parse::<f32>().unwrap_or(0.0) / 60.0;
                let min = now.format("%M").to_string().parse::<f32>().unwrap_or(0.0);
                let sec = now.format("%S").to_string().parse::<f32>().unwrap_or(0.0);

                let h_ang = hour * std::f32::consts::TAU / 12.0 - std::f32::consts::FRAC_PI_2;
                let m_ang = min * std::f32::consts::TAU / 60.0 - std::f32::consts::FRAC_PI_2;
                let s_ang = sec * std::f32::consts::TAU / 60.0 - std::f32::consts::FRAC_PI_2;

                buf.draw_line(
                    cx,
                    cy,
                    cx + h_ang.cos() * (r * 0.52),
                    cy + h_ang.sin() * (r * 0.52),
                    3.4 * s,
                    text_col,
                );
                buf.draw_line(
                    cx,
                    cy,
                    cx + m_ang.cos() * (r * 0.74),
                    cy + m_ang.sin() * (r * 0.74),
                    2.4 * s,
                    text_col,
                );
                buf.draw_line(
                    cx,
                    cy,
                    cx + s_ang.cos() * (r * 0.82),
                    cy + s_ang.sin() * (r * 0.82),
                    1.4 * s,
                    accent,
                );

                let date_str = now.format("%a, %b %d").to_string();
                draw_text(
                    &mut buf,
                    regular,
                    &date_str,
                    cx - 38.0 * s,
                    height as f32 - 28.0 * s,
                    13.0 * s,
                    muted_col,
                );
            } else {
                draw_text(&mut buf, bold, "CLOCK", pad, pad, 11.0 * s, title_col);
                let time_str = if cfg.use_24h {
                    now.format("%H:%M:%S").to_string()
                } else {
                    now.format("%I:%M:%S %p").to_string()
                };
                let date_str = now.format("%A, %b %d, %Y").to_string();
                draw_text(
                    &mut buf,
                    bold,
                    &time_str,
                    pad,
                    pad + 20.0 * s,
                    38.0 * s,
                    text_col,
                );
                draw_text(
                    &mut buf,
                    regular,
                    &date_str,
                    pad,
                    pad + 72.0 * s,
                    14.0 * s,
                    muted_col,
                );
            }
        }
        DesktopWidgetKind::SystemMonitor => {
            draw_text(
                &mut buf,
                bold,
                "SYSTEM MONITOR",
                pad,
                pad,
                11.0 * s,
                title_col,
            );
            let bar_w = width as f32 - pad * 2.0;

            let cpu_line = match stats.cpu_temp_c {
                Some(t) => format!("CPU  {:.0}%   {:.0}°C", stats.cpu_usage_pct, t),
                None => format!("CPU  {:.0}%", stats.cpu_usage_pct),
            };
            draw_text(
                &mut buf,
                bold,
                &cpu_line,
                pad,
                pad + 24.0 * s,
                15.0 * s,
                text_col,
            );
            buf.draw_progress_bar(
                pad,
                pad + 46.0 * s,
                bar_w,
                6.0 * s,
                stats.cpu_usage_pct,
                accent,
                op,
            );

            let ram_line = format!(
                "RAM  {:.1} / {:.1} GB ({:.0}%)",
                stats.ram_used_gb, stats.ram_total_gb, stats.ram_pct
            );
            draw_text(
                &mut buf,
                bold,
                &ram_line,
                pad,
                pad + 64.0 * s,
                15.0 * s,
                text_col,
            );
            buf.draw_progress_bar(
                pad,
                pad + 86.0 * s,
                bar_w,
                6.0 * s,
                stats.ram_pct,
                accent,
                op,
            );

            let gpu_pct = stats.gpu_usage_pct.unwrap_or(0.0);
            let gpu_line = match stats.gpu_usage_pct {
                Some(g) => format!("GPU  {:.0}%", g),
                None => "GPU  N/A".to_string(),
            };
            draw_text(
                &mut buf,
                bold,
                &gpu_line,
                pad,
                pad + 104.0 * s,
                15.0 * s,
                text_col,
            );
            buf.draw_progress_bar(pad, pad + 126.0 * s, bar_w, 6.0 * s, gpu_pct, accent, op);

            let net_line = format!(
                "NET  ↓ {:.0} KB/s   ↑ {:.0} KB/s",
                stats.net_down_kbps, stats.net_up_kbps
            );
            draw_text(
                &mut buf,
                regular,
                &net_line,
                pad,
                pad + 148.0 * s,
                13.0 * s,
                muted_col,
            );
            let disk_line = format!(
                "DISK {:.0}/{:.0} GB ({:.0}%)",
                stats.disk_used_gb, stats.disk_total_gb, stats.disk_pct
            );
            draw_text(
                &mut buf,
                regular,
                &disk_line,
                pad,
                pad + 168.0 * s,
                13.0 * s,
                muted_col,
            );
        }
        DesktopWidgetKind::Weather => {
            draw_text(&mut buf, bold, "WEATHER", pad, pad, 11.0 * s, title_col);
            if let Some(w) = &stats.weather {
                let temp = format!("{:.1}°C", w.temp_c);
                draw_text(
                    &mut buf,
                    bold,
                    &temp,
                    pad,
                    pad + 20.0 * s,
                    36.0 * s,
                    text_col,
                );
                draw_text(
                    &mut buf,
                    bold,
                    &w.condition,
                    pad,
                    pad + 68.0 * s,
                    15.0 * s,
                    text_col,
                );
                draw_text(
                    &mut buf,
                    regular,
                    &w.city,
                    pad,
                    pad + 90.0 * s,
                    13.0 * s,
                    muted_col,
                );
            } else {
                draw_text(
                    &mut buf,
                    bold,
                    "--.-°C",
                    pad,
                    pad + 20.0 * s,
                    36.0 * s,
                    text_col,
                );
                draw_text(
                    &mut buf,
                    regular,
                    "Fetching forecast…",
                    pad,
                    pad + 72.0 * s,
                    14.0 * s,
                    muted_col,
                );
            }
        }
        DesktopWidgetKind::UptimeBattery => {
            draw_text(
                &mut buf,
                bold,
                "UPTIME & POWER",
                pad,
                pad,
                11.0 * s,
                title_col,
            );
            let hrs = stats.uptime_secs / 3600;
            let mins = (stats.uptime_secs % 3600) / 60;
            let uptime = format!("{}h {:02}m", hrs, mins);
            draw_text(
                &mut buf,
                bold,
                &uptime,
                pad,
                pad + 22.0 * s,
                30.0 * s,
                text_col,
            );

            let power = match (stats.battery_pct, stats.on_battery) {
                (Some(pct), Some(true)) => {
                    let mut line = format!("Battery {}% · Discharging", pct);
                    if let Some(secs) = stats.battery_time_remaining_secs {
                        line.push_str(&format!(
                            " ({})",
                            wallpaper_core::telemetry::format_duration_hm(secs)
                        ));
                    }
                    line
                }
                (Some(pct), Some(false)) => format!("Battery {}% · Plugged in", pct),
                (Some(pct), None) => format!("Battery {}%", pct),
                _ => "Desktop · AC Power".to_string(),
            };
            draw_text(
                &mut buf,
                regular,
                &power,
                pad,
                pad + 68.0 * s,
                14.0 * s,
                muted_col,
            );
            let mut sub_parts: Vec<String> = Vec::new();
            if let Some(mw) = stats.battery_charge_rate_mw {
                let watts = (mw.unsigned_abs() as f32) / 1000.0;
                let dir = if mw > 0 { "+" } else { "-" };
                sub_parts.push(format!("{dir}{watts:.1}W"));
            }
            if stats.battery_saver == Some(true) {
                sub_parts.push("Saver On".to_string());
            }
            let lock_hint = if !sub_parts.is_empty() {
                sub_parts.join(" · ")
            } else if cfg.locked {
                "Locked (click-through)".to_string()
            } else {
                "Drag to reposition".to_string()
            };
            draw_text(
                &mut buf,
                regular,
                &lock_hint,
                pad,
                pad + 90.0 * s,
                12.0 * s,
                muted_col,
            );
        }
        DesktopWidgetKind::MediaPlayer => {
            let [mr, mg, mb] = stats
                .media
                .as_ref()
                .and_then(|m| m.dominant_rgb)
                .unwrap_or([ar, ag, ab]);
            let media_accent = [mr, mg, mb, scale_alpha(242, op)];
            let (title, artist, app_name, playing, pos_s, dur_s) = if let Some(m) = &stats.media {
                (
                    if m.title.is_empty() {
                        "Unknown Track".into()
                    } else {
                        m.title.clone()
                    },
                    m.artist.clone(),
                    m.app_name.clone(),
                    m.is_playing,
                    m.position_secs,
                    m.duration_secs,
                )
            } else {
                (
                    "Nothing Playing".into(),
                    "Play Spotify, YouTube, or any media".into(),
                    "IDLE".into(),
                    false,
                    0,
                    0,
                )
            };

            // Soft feathered ambient glow from album dominant color, clipped inside the card
            let glow_col = [mr, mg, mb, scale_alpha(52, op)];
            crate::studio_gfx::fill_radial_glow_clipped(
                &mut buf,
                2.0 * s,
                1.5 * s,
                (width as f32 - 5.0 * s).max(16.0),
                (height as f32 - 6.0 * s).max(16.0),
                radius,
                64.0 * s,
                height as f32 * 0.45,
                118.0 * s,
                glow_col,
            );

            if cfg.media_compact {
                // Compact Dynamic-Island / Pill Layout (336x74)
                let art_sz = (50.0 * s).round() as u32;
                let art_x = (12.0 * s) as i32;
                let art_y = (12.0 * s) as i32;
                if let Some((aw, ah, rgba)) = album_art {
                    blit_rgba_rounded(
                        &mut buf,
                        art_x,
                        art_y,
                        art_sz,
                        art_sz,
                        *aw,
                        *ah,
                        rgba,
                        10.0 * s,
                        op,
                    );
                } else {
                    buf.fill_rounded_rect(
                        art_x as f32,
                        art_y as f32,
                        art_sz as f32,
                        art_sz as f32,
                        10.0 * s,
                        track_col,
                    );
                    draw_icon_music_note(
                        &mut buf,
                        art_x as f32 + art_sz as f32 * 0.5,
                        art_y as f32 + art_sz as f32 * 0.5,
                        24.0 * s,
                        media_accent,
                    );
                }

                let tx = 12.0 * s + art_sz as f32 + 12.0 * s;
                let t_short: String = if title.chars().count() > 20 {
                    format!("{}…", title.chars().take(19).collect::<String>())
                } else {
                    title
                };
                let a_short: String = if artist.chars().count() > 22 {
                    format!("{}…", artist.chars().take(21).collect::<String>())
                } else {
                    artist
                };
                draw_text(&mut buf, bold, &t_short, tx, 16.0 * s, 14.0 * s, text_col);
                draw_text(
                    &mut buf,
                    regular,
                    &a_short,
                    tx,
                    36.0 * s,
                    11.5 * s,
                    muted_col,
                );

                // Right-aligned vector controls: Prev, Play/Pause, Next
                let cy = height as f32 * 0.5;
                let btn_r = 14.0 * s;
                let cx_next = width as f32 - 22.0 * s;
                let cx_play = cx_next - 34.0 * s;
                let cx_prev = cx_play - 34.0 * s;
                fill_circle_px(&mut buf, cx_prev, cy, btn_r * 0.9, track_col);
                draw_icon_prev(&mut buf, cx_prev, cy, 13.0 * s, text_col);
                fill_circle_px(&mut buf, cx_play, cy, btn_r, media_accent);
                if playing {
                    draw_icon_pause(&mut buf, cx_play, cy, 14.0 * s, [10, 14, 22, 255]);
                } else {
                    draw_icon_play(&mut buf, cx_play, cy, 14.0 * s, [10, 14, 22, 255]);
                }
                fill_circle_px(&mut buf, cx_next, cy, btn_r * 0.9, track_col);
                draw_icon_next(&mut buf, cx_next, cy, 13.0 * s, text_col);
            } else {
                // Expanded Apple Music Glass Card (388x152)
                let art_sz = (94.0 * s).round() as u32;
                let art_x = (16.0 * s) as i32;
                let art_y = (16.0 * s) as i32;
                if let Some((aw, ah, rgba)) = album_art {
                    blit_rgba_rounded(
                        &mut buf,
                        art_x,
                        art_y,
                        art_sz,
                        art_sz,
                        *aw,
                        *ah,
                        rgba,
                        12.0 * s,
                        op,
                    );
                } else {
                    buf.fill_rounded_rect(
                        art_x as f32,
                        art_y as f32,
                        art_sz as f32,
                        art_sz as f32,
                        12.0 * s,
                        track_col,
                    );
                    draw_icon_music_note(
                        &mut buf,
                        art_x as f32 + art_sz as f32 * 0.5,
                        art_y as f32 + art_sz as f32 * 0.5,
                        40.0 * s,
                        media_accent,
                    );
                }

                let tx = 16.0 * s + art_sz as f32 + 14.0 * s;
                // App source pill + animated 3-bar mini equalizer
                let badge = app_name.to_uppercase();
                draw_text(&mut buf, bold, &badge, tx, 16.0 * s, 10.5 * s, media_accent);
                if playing {
                    let phase = Local::now().timestamp_subsec_millis() as f32 / 1000.0;
                    for b in 0..3 {
                        let bh =
                            (4.0 + ((phase * 6.0 + b as f32 * 1.4).sin() * 0.5 + 0.5) * 7.0) * s;
                        buf.fill_rounded_rect(
                            width as f32 - 30.0 * s + (b as f32) * 4.5 * s,
                            27.0 * s - bh,
                            2.8 * s,
                            bh,
                            1.2 * s,
                            media_accent,
                        );
                    }
                }

                let t_short: String = if title.chars().count() > 28 {
                    format!("{}…", title.chars().take(27).collect::<String>())
                } else {
                    title
                };
                let a_short: String = if artist.chars().count() > 32 {
                    format!("{}…", artist.chars().take(31).collect::<String>())
                } else {
                    artist
                };
                draw_text(&mut buf, bold, &t_short, tx, 34.0 * s, 16.5 * s, text_col);
                draw_text(
                    &mut buf,
                    regular,
                    &a_short,
                    tx,
                    57.0 * s,
                    12.5 * s,
                    muted_col,
                );

                // Vector transport buttons cleanly aligned below artist
                let btn_cy = 92.0 * s;
                let cx_prev = tx + 16.0 * s;
                let cx_play = tx + 54.0 * s;
                let cx_next = tx + 92.0 * s;
                fill_circle_px(&mut buf, cx_prev, btn_cy, 13.5 * s, track_col);
                draw_icon_prev(&mut buf, cx_prev, btn_cy, 13.0 * s, text_col);
                fill_circle_px(&mut buf, cx_play, btn_cy, 16.0 * s, media_accent);
                if playing {
                    draw_icon_pause(&mut buf, cx_play, btn_cy, 15.0 * s, [10, 14, 22, 255]);
                } else {
                    draw_icon_play(&mut buf, cx_play, btn_cy, 15.0 * s, [10, 14, 22, 255]);
                }
                fill_circle_px(&mut buf, cx_next, btn_cy, 13.5 * s, track_col);
                draw_icon_next(&mut buf, cx_next, btn_cy, 13.0 * s, text_col);

                // Bottom full-width live progress bar + M:SS timestamps
                let bar_x = 16.0 * s;
                let bar_w = width as f32 - 32.0 * s;
                let bar_y = 128.0 * s;
                let pct = if dur_s > 0 {
                    (pos_s as f32 / dur_s as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                buf.fill_rounded_rect(bar_x, bar_y, bar_w, 5.0 * s, 2.5 * s, track_col);
                if pct > 0.005 {
                    let fill_w = (bar_w * pct).max(5.0 * s);
                    buf.fill_rounded_rect(bar_x, bar_y, fill_w, 5.0 * s, 2.5 * s, media_accent);
                    fill_circle_px(&mut buf, bar_x + fill_w, bar_y + 2.5 * s, 4.5 * s, text_col);
                }
                if dur_s > 0 {
                    draw_text(
                        &mut buf,
                        regular,
                        &format_mm_ss(pos_s),
                        bar_x,
                        136.0 * s,
                        10.0 * s,
                        muted_col,
                    );
                    draw_text(
                        &mut buf,
                        regular,
                        &format_mm_ss(dur_s),
                        width as f32 - 42.0 * s,
                        136.0 * s,
                        10.0 * s,
                        muted_col,
                    );
                }
            }
        }
        DesktopWidgetKind::AudioVisualizer => {
            draw_text(
                &mut buf,
                bold,
                "AUDIO SPECTRUM",
                pad,
                pad * 0.75,
                11.5 * s,
                title_col,
            );
            let bars: Vec<f32> = if stats.audio_bars.is_empty() {
                vec![0.12; 24]
            } else {
                stats.audio_bars.clone()
            };
            if cfg.visualizer_circular {
                let cx = width as f32 * 0.5;
                let cy = height as f32 * 0.53;
                let r_in = 42.0 * s;
                buf.draw_circle_outline(cx, cy, r_in - 3.0 * s, 1.5 * s, track_col);
                for (i, &val) in bars.iter().enumerate() {
                    let ang = (i as f32 / bars.len() as f32) * std::f32::consts::TAU
                        - std::f32::consts::FRAC_PI_2;
                    let len = (6.0 + val.clamp(0.0, 1.0) * 44.0) * s;
                    buf.draw_line(
                        cx + ang.cos() * r_in,
                        cy + ang.sin() * r_in,
                        cx + ang.cos() * (r_in + len),
                        cy + ang.sin() * (r_in + len),
                        (4.2 * s).max(2.0),
                        accent,
                    );
                }
            } else {
                let n = bars.len().max(1);
                let chart_w = width as f32 - pad * 2.0;
                let chart_h = height as f32 - pad * 2.0 - 18.0 * s;
                let step = chart_w / n as f32;
                let bar_w = (step * 0.68).max(3.0);
                let base_y = height as f32 - pad;
                for (i, &val) in bars.iter().enumerate() {
                    let bh = (val.clamp(0.04, 1.0) * chart_h).max(4.0 * s);
                    let bx = pad + i as f32 * step;
                    buf.fill_rounded_rect(bx, base_y - bh, bar_w, bh, 2.5 * s, accent);
                }
            }
        }
        DesktopWidgetKind::MiniCalendar => {
            let now = Local::now();
            let year = now.year();
            let month = now.month();
            let today = now.day();
            let header = now.format("%B %Y").to_string().to_uppercase();
            draw_text(&mut buf, bold, &header, pad, pad, 13.0 * s, title_col);

            let labels = if cfg.week_starts_monday {
                ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
            } else {
                ["SU", "MO", "TU", "WE", "TH", "FR", "SA"]
            };
            let cell_w = (width as f32 - pad * 2.0) / 7.0;
            let row_h = 26.0 * s;
            let top_y = pad + 28.0 * s;
            for (c, lbl) in labels.iter().enumerate() {
                draw_text(
                    &mut buf,
                    bold,
                    lbl,
                    pad + c as f32 * cell_w + 6.0 * s,
                    top_y,
                    10.5 * s,
                    muted_col,
                );
            }

            let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or_default();
            let offset = if cfg.week_starts_monday {
                first.weekday().num_days_from_monday()
            } else {
                first.weekday().num_days_from_sunday()
            };
            let total_days = days_in_month(year, month);
            for d in 1..=total_days {
                let slot = offset + (d - 1);
                let col = slot % 7;
                let row = slot / 7;
                let cx = pad + col as f32 * cell_w + cell_w * 0.45;
                let cy = top_y + 22.0 * s + row as f32 * row_h + 10.0 * s;
                if d == today {
                    fill_circle_px(&mut buf, cx, cy, 11.5 * s, accent);
                }
                let txt = format!("{d:2}");
                let fg = if d == today {
                    [10, 14, 22, 255]
                } else {
                    text_col
                };
                draw_text(
                    &mut buf,
                    if d == today { bold } else { regular },
                    &txt,
                    cx - 8.0 * s,
                    cy - 7.5 * s,
                    12.5 * s,
                    fg,
                );
            }

            // Day progress bar at bottom
            let secs_today = now.format("%H").to_string().parse::<f32>().unwrap_or(0.0) * 3600.0
                + now.format("%M").to_string().parse::<f32>().unwrap_or(0.0) * 60.0;
            let day_pct = (secs_today / 86400.0).clamp(0.0, 1.0);
            let bar_y = height as f32 - 22.0 * s;
            let bar_w = width as f32 - pad * 2.0;
            draw_text(
                &mut buf,
                regular,
                &format!("Day {}%", (day_pct * 100.0).round() as u32),
                pad,
                bar_y - 16.0 * s,
                10.5 * s,
                muted_col,
            );
            buf.fill_rounded_rect(pad, bar_y, bar_w, 5.0 * s, 2.5 * s, track_col);
            buf.fill_rounded_rect(pad, bar_y, bar_w * day_pct, 5.0 * s, 2.5 * s, accent);
        }
        DesktopWidgetKind::QuickNotes => {
            draw_text(
                &mut buf,
                bold,
                "QUICK NOTES & TO-DO",
                pad,
                pad,
                12.5 * s,
                title_col,
            );
            let mut y = pad + 26.0 * s;
            let note_trim = cfg.notes_text.trim();
            if !note_trim.is_empty() {
                for line in note_trim.lines().take(2) {
                    let short: String = line.chars().take(34).collect();
                    draw_text(&mut buf, regular, &short, pad, y, 12.5 * s, muted_col);
                    y += 18.0 * s;
                }
                y += 4.0 * s;
            }
            for (idx, item) in cfg.todos.iter().take(4).enumerate() {
                let box_sz = 14.0 * s;
                if item.done {
                    buf.fill_rounded_rect(pad, y + 2.0 * s, box_sz, box_sz, 3.5 * s, accent);
                    draw_icon_check(
                        &mut buf,
                        pad + box_sz * 0.5,
                        y + 2.0 * s + box_sz * 0.5,
                        box_sz * 0.78,
                        [10, 14, 22, 255],
                    );
                } else {
                    buf.stroke_rounded_rect(
                        pad,
                        y + 2.0 * s,
                        box_sz,
                        box_sz,
                        3.5 * s,
                        1.4 * s,
                        accent,
                    );
                }
                let txt: String = item.text.chars().take(28).collect();
                let fg = if item.done { muted_col } else { text_col };
                draw_text(
                    &mut buf,
                    regular,
                    &txt,
                    pad + box_sz + 9.0 * s,
                    y - 1.0 * s,
                    13.0 * s,
                    fg,
                );
                let _ = idx;
                y += 28.0 * s;
            }
            if cfg.todos.is_empty() && note_trim.is_empty() {
                draw_text(
                    &mut buf,
                    regular,
                    "Add notes or tasks in Widgets tab",
                    pad,
                    y,
                    12.5 * s,
                    muted_col,
                );
            }
        }
        DesktopWidgetKind::PomodoroTimer => {
            let phase = if cfg.pomodoro_is_break {
                "BREAK"
            } else {
                "FOCUS"
            };
            draw_text(
                &mut buf,
                bold,
                &format!("POMODORO • {phase}"),
                pad,
                pad,
                12.0 * s,
                title_col,
            );
            let cx = width as f32 * 0.5;
            let cy = height as f32 * 0.49;
            let r = 50.0 * s;
            let total_secs = if cfg.pomodoro_is_break {
                cfg.pomodoro_break_mins.max(1) * 60
            } else {
                cfg.pomodoro_work_mins.max(1) * 60
            };
            let rem = cfg.pomodoro_remaining_secs.min(total_secs);
            let progress = if total_secs > 0 {
                rem as f32 / total_secs as f32
            } else {
                1.0
            };
            draw_ring_arc(&mut buf, cx, cy, r, 6.0 * s, progress, track_col, accent);
            let mins = rem / 60;
            let secs = rem % 60;
            let clock_txt = format!("{mins:02}:{secs:02}");
            draw_text(
                &mut buf,
                bold,
                &clock_txt,
                cx - 32.0 * s,
                cy - 14.0 * s,
                24.0 * s,
                text_col,
            );

            let btn_y = height as f32 - 36.0 * s;
            let half = (width as f32 - pad * 2.0 - 10.0 * s) * 0.5;
            let toggle_lbl = if cfg.pomodoro_running {
                "Pause"
            } else {
                "Start"
            };
            buf.fill_rounded_rect(pad, btn_y, half, 24.0 * s, 6.0 * s, accent);
            draw_text(
                &mut buf,
                bold,
                toggle_lbl,
                pad + half * 0.34,
                btn_y + 4.0 * s,
                12.0 * s,
                [10, 14, 22, 255],
            );
            buf.fill_rounded_rect(
                pad + half + 10.0 * s,
                btn_y,
                half,
                24.0 * s,
                6.0 * s,
                track_col,
            );
            draw_text(
                &mut buf,
                bold,
                "Reset",
                pad + half + 10.0 * s + half * 0.32,
                btn_y + 4.0 * s,
                12.0 * s,
                text_col,
            );
        }
        DesktopWidgetKind::StorageNetwork => {
            draw_text(
                &mut buf,
                bold,
                "DRIVES & NETWORK",
                pad,
                pad,
                12.5 * s,
                title_col,
            );
            let mut y = pad + 26.0 * s;
            let bar_w = width as f32 - pad * 2.0;
            let filter_lower = cfg.drive_filter.trim().to_ascii_lowercase();
            let filtered_drives: Vec<_> = stats
                .drives
                .iter()
                .filter(|d| {
                    filter_lower.is_empty()
                        || filter_lower.split(',').any(|tok| {
                            !tok.trim().is_empty()
                                && d.mount.to_ascii_lowercase().contains(tok.trim())
                        })
                })
                .take(3)
                .collect();
            for drv in filtered_drives {
                let name = if drv.label.is_empty() {
                    drv.mount.clone()
                } else {
                    format!("{} ({})", drv.mount, drv.label)
                };
                let right = format!("{:.0}/{:.0} GB", drv.used_gb, drv.total_gb);
                draw_text(&mut buf, regular, &name, pad, y, 12.0 * s, text_col);
                draw_text(
                    &mut buf,
                    regular,
                    &right,
                    width as f32 - pad - 88.0 * s,
                    y,
                    11.5 * s,
                    muted_col,
                );
                buf.fill_rounded_rect(pad, y + 17.0 * s, bar_w, 5.5 * s, 2.5 * s, track_col);
                let fill_w = (bar_w * (drv.pct / 100.0).clamp(0.0, 1.0)).max(2.0);
                buf.fill_rounded_rect(pad, y + 17.0 * s, fill_w, 5.5 * s, 2.5 * s, accent);
                y += 32.0 * s;
            }
            let net_y = height as f32 - 58.0 * s;
            let net_str = format!(
                "↓ {:.0} KB/s   ↑ {:.0} KB/s",
                stats.net_down_kbps, stats.net_up_kbps
            );
            draw_text(&mut buf, bold, &net_str, pad, net_y, 12.0 * s, text_col);
            draw_sparkline(
                &mut buf,
                pad,
                net_y + 20.0 * s,
                bar_w,
                26.0 * s,
                &stats.net_down_history,
                accent,
                2.0 * s,
            );
        }
        DesktopWidgetKind::Greeting => {
            use chrono::Timelike;
            let now = Local::now();
            let greeting =
                wallpaper_core::widgets::greeting_for_hour(now.hour(), &cfg.greeting_name);
            draw_text(&mut buf, bold, "GREETING", pad, pad, 10.5 * s, title_col);
            draw_text(
                &mut buf,
                bold,
                &greeting,
                pad,
                pad + 22.0 * s,
                20.0 * s,
                text_col,
            );
            let date_line = now.format("%A, %B %d").to_string();
            draw_text(
                &mut buf,
                regular,
                &date_line,
                pad,
                pad + 48.0 * s,
                12.0 * s,
                muted_col,
            );
        }
        DesktopWidgetKind::QuickSearch => {
            let box_x = pad - 2.0 * s;
            let box_y = 14.0 * s;
            let box_w = width as f32 - (pad - 2.0 * s) * 2.0;
            let box_h = 40.0 * s;
            buf.fill_rounded_rect(box_x, box_y, box_w, box_h, 12.0 * s, track_col);
            buf.stroke_rounded_rect(box_x, box_y, box_w, box_h, 12.0 * s, 1.0 * s, accent);
            let engine_label = match cfg.search_engine.trim().to_ascii_lowercase().as_str() {
                "duckduckgo" | "ddg" => "DDG",
                "bing" => "Bing",
                "brave" => "Brave",
                e if e.contains("{q}") => "Custom",
                _ => "Google",
            };
            draw_text(
                &mut buf,
                bold,
                "Search the web…",
                box_x + 14.0 * s,
                box_y + 12.0 * s,
                13.5 * s,
                muted_col,
            );
            let badge_w = 54.0 * s;
            let badge_x = box_x + box_w - badge_w - 8.0 * s;
            buf.fill_rounded_rect(
                badge_x,
                box_y + 9.0 * s,
                badge_w,
                22.0 * s,
                7.0 * s,
                [accent[0], accent[1], accent[2], scale_alpha(55, op)],
            );
            draw_text(
                &mut buf,
                bold,
                engine_label,
                badge_x + 8.0 * s,
                box_y + 13.0 * s,
                11.0 * s,
                text_col,
            );
        }
        DesktopWidgetKind::StocksTicker => {
            let mode_hint = if cfg.stocks_show_percent {
                "STOCKS · % CHANGE (click)"
            } else {
                "STOCKS · PRICE (click)"
            };
            draw_text(&mut buf, bold, mode_hint, pad, pad, 10.5 * s, title_col);
            let items: Vec<(String, String, [u8; 4])> = if !stats.stocks.is_empty() {
                stats
                    .stocks
                    .iter()
                    .take(4)
                    .map(|q| {
                        let up = q.change_pct.unwrap_or(0.0) >= 0.0;
                        let val_col = if q.change_pct.is_none() {
                            muted_col
                        } else if up {
                            [52, 211, 153, scale_alpha(240, op)]
                        } else {
                            [251, 113, 133, scale_alpha(240, op)]
                        };
                        let val_text = if cfg.stocks_show_percent {
                            q.change_pct
                                .map(|c| format!("{c:+.2}%"))
                                .unwrap_or_else(|| "—".into())
                        } else {
                            q.price
                                .map(|p| {
                                    if p >= 1000.0 {
                                        format!("${p:.0}")
                                    } else {
                                        format!("${p:.2}")
                                    }
                                })
                                .unwrap_or_else(|| "—".into())
                        };
                        (q.symbol.clone(), val_text, val_col)
                    })
                    .collect()
            } else {
                cfg.stocks_symbols
                    .iter()
                    .take(4)
                    .map(|sym| (sym.clone(), "…".to_string(), muted_col))
                    .collect()
            };
            let count = items.len().max(1);
            let col_w = (width as f32 - pad * 2.0) / (count as f32);
            let block_y = pad + 24.0 * s;
            for (idx, (sym, val, vcol)) in items.into_iter().enumerate() {
                let bx = pad + idx as f32 * col_w;
                buf.fill_rounded_rect(
                    bx,
                    block_y,
                    (col_w - 6.0 * s).max(20.0),
                    52.0 * s,
                    9.0 * s,
                    track_col,
                );
                draw_text(
                    &mut buf,
                    bold,
                    &sym,
                    bx + 8.0 * s,
                    block_y + 8.0 * s,
                    11.0 * s,
                    muted_col,
                );
                draw_text(
                    &mut buf,
                    bold,
                    &val,
                    bx + 8.0 * s,
                    block_y + 27.0 * s,
                    13.5 * s,
                    vcol,
                );
            }
        }
        DesktopWidgetKind::CustomApi => {
            let heading = if cfg.custom_api_label.trim().is_empty() {
                "CUSTOM API".to_string()
            } else {
                cfg.custom_api_label.to_ascii_uppercase()
            };
            draw_text(&mut buf, bold, &heading, pad, pad, 11.0 * s, title_col);
            let mut y = pad + 26.0 * s;
            if stats.custom_api_values.is_empty() {
                let msg = if cfg.custom_api_url.trim().is_empty() {
                    "Set URL & JSON fields in Widgets tab"
                } else {
                    "Waiting for JSON response…"
                };
                draw_text(&mut buf, regular, msg, pad, y, 12.0 * s, muted_col);
            } else {
                for metric in stats.custom_api_values.iter().take(4) {
                    draw_text(
                        &mut buf,
                        regular,
                        &metric.label,
                        pad,
                        y,
                        12.0 * s,
                        muted_col,
                    );
                    draw_text(
                        &mut buf,
                        bold,
                        &metric.value,
                        width as f32 * 0.48,
                        y,
                        12.5 * s,
                        text_col,
                    );
                    y += 24.0 * s;
                }
            }
        }
        DesktopWidgetKind::ServiceMonitor => {
            draw_text(
                &mut buf,
                bold,
                "SERVICE MONITOR",
                pad,
                pad,
                11.0 * s,
                title_col,
            );
            let mut y = pad + 26.0 * s;
            if stats.service_statuses.is_empty() {
                for svc in cfg.monitored_services.iter().take(4) {
                    let dot = [148, 163, 184, scale_alpha(200, op)];
                    buf.fill_rounded_rect(pad, y + 4.0 * s, 8.0 * s, 8.0 * s, 4.0 * s, dot);
                    draw_text(
                        &mut buf,
                        regular,
                        &svc.name,
                        pad + 16.0 * s,
                        y,
                        12.5 * s,
                        text_col,
                    );
                    draw_text(
                        &mut buf,
                        regular,
                        "…",
                        width as f32 - pad - 48.0 * s,
                        y,
                        12.0 * s,
                        muted_col,
                    );
                    y += 26.0 * s;
                }
            } else {
                for svc in stats.service_statuses.iter().take(5) {
                    let dot = if svc.up {
                        [52, 211, 153, scale_alpha(245, op)]
                    } else {
                        [251, 113, 133, scale_alpha(245, op)]
                    };
                    buf.fill_rounded_rect(pad, y + 4.0 * s, 8.0 * s, 8.0 * s, 4.0 * s, dot);
                    draw_text(
                        &mut buf,
                        bold,
                        &svc.name,
                        pad + 16.0 * s,
                        y,
                        12.5 * s,
                        text_col,
                    );
                    let status_txt = if svc.up {
                        format!("{} ms", svc.latency_ms)
                    } else if let Some(code) = svc.status_code {
                        format!("HTTP {code}")
                    } else {
                        "Down".to_string()
                    };
                    draw_text(
                        &mut buf,
                        regular,
                        &status_txt,
                        width as f32 - pad - 68.0 * s,
                        y,
                        11.5 * s,
                        if svc.up { muted_col } else { dot },
                    );
                    y += 26.0 * s;
                }
            }
        }
        DesktopWidgetKind::RssFeed => {
            let heading = if cfg.rss_feed_title.trim().is_empty() {
                "RSS FEED".to_string()
            } else {
                cfg.rss_feed_title.to_ascii_uppercase()
            };
            draw_text(&mut buf, bold, &heading, pad, pad, 11.0 * s, title_col);
            let mut y = pad + 26.0 * s;
            if stats.rss_headlines.is_empty() {
                let msg = if cfg.rss_feed_url.trim().is_empty() {
                    "Set RSS/Atom feed URL in Widgets tab"
                } else {
                    "Loading headlines…"
                };
                draw_text(&mut buf, regular, msg, pad, y, 12.0 * s, muted_col);
            } else {
                for title in stats.rss_headlines.iter().take(5) {
                    let short = if title.chars().count() > 38 {
                        let prefix: String = title.chars().take(37).collect();
                        format!("{prefix}…")
                    } else {
                        title.clone()
                    };
                    buf.fill_rounded_rect(pad, y + 6.0 * s, 5.0 * s, 5.0 * s, 2.5 * s, accent);
                    draw_text(
                        &mut buf,
                        regular,
                        &short,
                        pad + 12.0 * s,
                        y,
                        12.0 * s,
                        text_col,
                    );
                    y += 26.0 * s;
                }
            }
        }
        DesktopWidgetKind::CalendarEvents => {
            draw_text(
                &mut buf,
                bold,
                "UPCOMING EVENTS",
                pad,
                pad,
                11.0 * s,
                title_col,
            );
            let mut y = pad + 26.0 * s;
            if stats.calendar_events.is_empty() {
                let msg = if cfg.ical_url.trim().is_empty() {
                    "Set iCal (.ics) URL in Widgets tab"
                } else {
                    "No upcoming events found"
                };
                draw_text(&mut buf, regular, msg, pad, y, 12.0 * s, muted_col);
            } else {
                for (date_lbl, summary) in stats.calendar_events.iter().take(5) {
                    let short = if summary.chars().count() > 26 {
                        let prefix: String = summary.chars().take(25).collect();
                        format!("{prefix}…")
                    } else {
                        summary.clone()
                    };
                    draw_text(&mut buf, bold, date_lbl, pad, y, 11.5 * s, accent);
                    draw_text(
                        &mut buf,
                        regular,
                        &short,
                        pad + 86.0 * s,
                        y,
                        12.0 * s,
                        text_col,
                    );
                    y += 26.0 * s;
                }
            }
        }
        DesktopWidgetKind::CircularRings => {
            draw_text(
                &mut buf,
                bold,
                "SYSTEM RINGS",
                pad,
                pad,
                11.0 * s,
                title_col,
            );
            let gauges: [(&str, f32, [u8; 4]); 4] = [
                (
                    "CPU",
                    stats.cpu_usage_pct.clamp(0.0, 100.0),
                    [ar, ag, ab, 255],
                ),
                ("RAM", stats.ram_pct.clamp(0.0, 100.0), [168, 85, 247, 255]),
                (
                    "GPU",
                    stats.gpu_usage_pct.unwrap_or(0.0).clamp(0.0, 100.0),
                    [34, 197, 94, 255],
                ),
                (
                    "DISK",
                    stats.disk_pct.clamp(0.0, 100.0),
                    [249, 115, 22, 255],
                ),
            ];
            let slot_w = (width as f32 - pad * 2.0) / 4.0;
            let cy = 66.0 * s;
            let r = 24.0 * s;
            for (i, (label, val, col)) in gauges.iter().enumerate() {
                let cx = pad + slot_w * (i as f32 + 0.5);
                draw_ring_arc(&mut buf, cx, cy, r, 5.0 * s, *val / 100.0, track_col, *col);
                let val_txt = format!("{:.0}%", val);
                let tw = val_txt.len() as f32 * 6.0 * s;
                draw_text(
                    &mut buf,
                    bold,
                    &val_txt,
                    cx - tw * 0.5,
                    cy - 7.0 * s,
                    11.5 * s,
                    text_col,
                );
                let lw = label.len() as f32 * 6.0 * s;
                draw_text(
                    &mut buf,
                    regular,
                    label,
                    cx - lw * 0.5,
                    cy + r + 8.0 * s,
                    10.0 * s,
                    muted_col,
                );
            }
        }
        DesktopWidgetKind::LiveSparkline => {
            let metric = cfg.graph_metric.trim().to_ascii_lowercase();
            let (title, series, latest_txt, col): (&str, &[f32], String, [u8; 4]) =
                match metric.as_str() {
                    "ram" => (
                        "MEMORY GRAPH",
                        &stats.ram_history,
                        format!("{:.0}%", stats.ram_pct),
                        [168, 85, 247, 255],
                    ),
                    "net" => (
                        "NETWORK DOWN",
                        &stats.net_down_history,
                        format!("{:.0} KB/s", stats.net_down_kbps),
                        [34, 197, 94, 255],
                    ),
                    _ => (
                        "CPU GRAPH",
                        &stats.cpu_history,
                        format!("{:.0}%", stats.cpu_usage_pct),
                        [ar, ag, ab, 255],
                    ),
                };
            draw_text(&mut buf, bold, title, pad, pad, 11.0 * s, title_col);
            let lw = latest_txt.len() as f32 * 8.2 * s;
            draw_text(
                &mut buf,
                bold,
                &latest_txt,
                width as f32 - pad - lw,
                pad - 1.0 * s,
                14.0 * s,
                text_col,
            );
            let gx = pad;
            let gy = 40.0 * s;
            let gw = width as f32 - pad * 2.0;
            let gh = height as f32 - gy - pad - 4.0 * s;
            buf.fill_rounded_rect(
                gx,
                gy,
                gw,
                gh,
                6.0 * s,
                [
                    track_col[0],
                    track_col[1],
                    track_col[2],
                    scale_alpha(64, op),
                ],
            );
            for line_i in 1..3 {
                let ly = gy + (gh * line_i as f32 / 3.0);
                buf.draw_line(
                    gx + 4.0 * s,
                    ly,
                    gx + gw - 4.0 * s,
                    ly,
                    1.0 * s,
                    [
                        track_col[0],
                        track_col[1],
                        track_col[2],
                        scale_alpha(120, op),
                    ],
                );
            }
            if series.len() >= 2 {
                draw_sparkline(
                    &mut buf,
                    gx + 4.0 * s,
                    gy + 6.0 * s,
                    gw - 8.0 * s,
                    gh - 12.0 * s,
                    series,
                    col,
                    2.2 * s,
                );
            } else {
                draw_text(
                    &mut buf,
                    regular,
                    "Collecting samples…",
                    gx + 10.0 * s,
                    gy + gh * 0.42,
                    11.0 * s,
                    muted_col,
                );
            }
        }
        DesktopWidgetKind::HabitRings => {
            draw_text(
                &mut buf,
                bold,
                "FOCUS & HABITS",
                pad,
                pad,
                11.0 * s,
                title_col,
            );
            draw_text(
                &mut buf,
                regular,
                "Click a ring +",
                width as f32 - pad - 76.0 * s,
                pad,
                10.0 * s,
                muted_col,
            );
            let colors: [[u8; 4]; 3] = [
                [100, 210, 255, 255],
                [48, 209, 88, 255],
                [255, 159, 10, 255],
            ];
            let slot_w = (width as f32 - pad * 2.0) / 3.0;
            let cy = 66.0 * s;
            let r = 25.0 * s;
            for (i, color) in colors.iter().enumerate() {
                let cx = pad + slot_w * (i as f32 + 0.5);
                let pct = cfg.habit_values[i].min(100);
                draw_ring_arc(
                    &mut buf,
                    cx,
                    cy,
                    r,
                    5.5 * s,
                    pct as f32 / 100.0,
                    track_col,
                    *color,
                );
                let ptxt = format!("{pct}%");
                let tw = measure_text_w(bold, &ptxt, 11.5 * s);
                draw_text(
                    &mut buf,
                    bold,
                    &ptxt,
                    cx - tw * 0.5,
                    cy - 7.0 * s,
                    11.5 * s,
                    text_col,
                );
                let lbl = cfg.habit_labels[i].trim();
                let lbl = if lbl.is_empty() { "Goal" } else { lbl };
                let lw = measure_text_w(regular, lbl, 10.5 * s);
                draw_text(
                    &mut buf,
                    regular,
                    lbl,
                    cx - lw * 0.5,
                    cy + r + 8.0 * s,
                    10.5 * s,
                    muted_col,
                );
            }
        }
        DesktopWidgetKind::AudioDevices => {
            let total = stats.audio_devices.len();
            let title = if total > 0 {
                format!("AUDIO OUTPUT · {} DEVICES", total)
            } else {
                "AUDIO OUTPUT".to_string()
            };
            draw_text(&mut buf, bold, &title, pad, pad, 11.0 * s, title_col);
            let row_h = 30.0 * s;
            let max_rows = (((height as f32 - 44.0 * s) / row_h).floor() as usize).max(1);
            if stats.audio_devices.is_empty() {
                draw_text(
                    &mut buf,
                    regular,
                    "No audio devices detected",
                    pad,
                    pad + 26.0 * s,
                    11.5 * s,
                    muted_col,
                );
            } else {
                for (i, dev) in stats.audio_devices.iter().take(max_rows).enumerate() {
                    let ry = pad + 26.0 * s + i as f32 * row_h;
                    let active = dev.is_default && dev.is_playback;
                    let row_bg = if active {
                        [ar, ag, ab, 40]
                    } else {
                        [148, 163, 184, 26]
                    };
                    buf.fill_rounded_rect(
                        pad - 4.0 * s,
                        ry,
                        width as f32 - (pad - 4.0 * s) * 2.0,
                        row_h - 4.0 * s,
                        8.0 * s,
                        row_bg,
                    );
                    let dot_col = if dev.is_playback {
                        if active {
                            accent
                        } else {
                            [148, 163, 184, 200]
                        }
                    } else {
                        [148, 163, 184, 120]
                    };
                    fill_circle_px(
                        &mut buf,
                        pad + 6.0 * s,
                        ry + row_h * 0.5 - 2.0 * s,
                        3.5 * s,
                        dot_col,
                    );
                    let max_chars = (((width as f32 - pad * 2.0) / (6.3 * s)).floor() as usize)
                        .saturating_sub(10);
                    let mut name: String = dev.name.chars().take(max_chars).collect();
                    if dev.name.chars().count() > max_chars {
                        name.push('…');
                    }
                    draw_text(
                        &mut buf,
                        if active { bold } else { regular },
                        &name,
                        pad + 16.0 * s,
                        ry + 4.5 * s,
                        11.5 * s,
                        if active { text_col } else { muted_col },
                    );
                    if active {
                        let tag = if dev.is_muted {
                            "MUTED".to_string()
                        } else {
                            format!("{}%", dev.volume_pct)
                        };
                        let tw = tag.len() as f32 * 6.6 * s;
                        draw_text(
                            &mut buf,
                            bold,
                            &tag,
                            width as f32 - pad - tw,
                            ry + 5.5 * s,
                            10.5 * s,
                            if dev.is_muted {
                                [248, 113, 113, 255]
                            } else {
                                accent
                            },
                        );
                    }
                }
            }
        }
        DesktopWidgetKind::MicSlider => {
            let vol = stats.mic_volume_pct.unwrap_or(70).min(100);
            let muted = stats.mic_muted.unwrap_or(false);
            let bar_col = if muted { [148, 163, 184, 210] } else { accent };
            draw_text(
                &mut buf,
                bold,
                if muted {
                    "MICROPHONE · MUTED"
                } else {
                    "MICROPHONE"
                },
                pad,
                pad,
                11.0 * s,
                if muted { muted_col } else { title_col },
            );
            let pct_txt = if muted {
                "MUTE".to_string()
            } else {
                format!("{vol}%")
            };
            let pw = pct_txt.len() as f32 * 7.6 * s;
            draw_text(
                &mut buf,
                bold,
                &pct_txt,
                width as f32 - pad - pw,
                pad - 2.0 * s,
                14.0 * s,
                text_col,
            );
            let btn_x = pad;
            let btn_y = 46.0 * s;
            let btn_sz = 30.0 * s;
            buf.fill_rounded_rect(
                btn_x,
                btn_y,
                btn_sz,
                btn_sz,
                8.0 * s,
                if muted { [239, 68, 68, 220] } else { track_col },
            );
            draw_text(
                &mut buf,
                bold,
                if muted { "M" } else { "A" },
                btn_x + 10.0 * s,
                btn_y + 7.5 * s,
                13.0 * s,
                if muted {
                    [255, 255, 255, 255]
                } else {
                    text_col
                },
            );
            let sx = btn_x + btn_sz + 12.0 * s;
            let sy = btn_y + 9.0 * s;
            let sw = (width as f32 - pad - sx).max(60.0 * s);
            let sh = 12.0 * s;
            buf.fill_rounded_rect(sx, sy, sw, sh, 6.0 * s, track_col);
            let fill_w = (sw * (vol as f32 / 100.0)).max(0.0);
            if fill_w > 2.0 * s {
                buf.fill_rounded_rect(sx, sy, fill_w, sh, 6.0 * s, bar_col);
            }
            let knob_x = (sx + fill_w).clamp(sx + 6.0 * s, sx + sw - 6.0 * s);
            fill_circle_px(&mut buf, knob_x, sy + sh * 0.5, 8.0 * s, text_col);
        }
        DesktopWidgetKind::KeyboardLayout => {
            let layout = stats
                .keyboard_layout
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("EN")
                .to_string();
            draw_text(
                &mut buf,
                bold,
                "KEYBOARD LAYOUT",
                pad,
                pad,
                10.5 * s,
                title_col,
            );
            let chip_w = (width as f32 - pad * 2.0).max(60.0 * s);
            let chip_h = 42.0 * s;
            let chip_y = pad + 22.0 * s;
            buf.fill_rounded_rect(pad, chip_y, chip_w, chip_h, 10.0 * s, track_col);
            let tw = layout.len() as f32 * 10.5 * s;
            draw_text(
                &mut buf,
                bold,
                &layout,
                pad + (chip_w - tw) * 0.5,
                chip_y + (chip_h - 20.0 * s) * 0.5,
                18.0 * s,
                text_col,
            );
        }
        DesktopWidgetKind::DynamicIsland => {
            let expanded = cfg.island_expanded;
            let now = Local::now();
            let time_str = now.format("%H:%M").to_string();
            let date_str = now.format("%a %b %d").to_string();
            let cpu = stats.cpu_usage_pct.clamp(0.0, 100.0);
            let ram = stats.ram_pct.clamp(0.0, 100.0);
            let battery = stats.battery_pct.map(|b| b.min(100) as f32);
            let pill_y = 4.0 * s;
            let pill_h = if expanded {
                height as f32 - 12.0 * s
            } else {
                46.0 * s
            };
            let pill_w = width as f32 - 8.0 * s;
            buf.fill_rounded_rect(
                4.0 * s,
                pill_y,
                pill_w,
                pill_h,
                pill_h * 0.5,
                [0, 0, 0, 240],
            );
            buf.stroke_rounded_rect(
                4.0 * s,
                pill_y,
                pill_w,
                pill_h,
                pill_h * 0.5,
                1.0 * s,
                [255, 255, 255, 26],
            );
            let cy = pill_y + pill_h * 0.5;
            let white = [245, 247, 250, 250];
            let dim = [160, 172, 190, 235];
            draw_text(
                &mut buf,
                bold,
                &time_str,
                22.0 * s,
                cy - 9.0 * s,
                16.0 * s,
                white,
            );
            fill_circle_px(&mut buf, width as f32 * 0.5, cy, 4.0 * s, [18, 20, 26, 255]);
            fill_circle_px(&mut buf, width as f32 * 0.5, cy, 2.0 * s, [36, 60, 92, 255]);
            let status = battery
                .map(|b| format!("{:.0}%", b))
                .unwrap_or_else(|| "AC".to_string());
            let sw = status.len() as f32 * 7.2 * s;
            draw_text(
                &mut buf,
                bold,
                &status,
                width as f32 - 22.0 * s - sw,
                cy - 7.5 * s,
                13.0 * s,
                white,
            );
            if !expanded {
                fill_circle_px(&mut buf, width as f32 - 16.0 * s, cy, 3.0 * s, accent);
            } else {
                let strip_y = cy + 14.0 * s;
                let metrics: [(&str, f32, [u8; 4]); 3] = [
                    ("CPU", cpu, accent),
                    ("RAM", ram, [96, 165, 250, 255]),
                    (
                        "BAT",
                        battery.unwrap_or(0.0),
                        if battery.map(|b| b < 20.0).unwrap_or(false) {
                            [248, 113, 113, 255]
                        } else {
                            [74, 222, 128, 255]
                        },
                    ),
                ];
                let col_w = (width as f32 - 44.0 * s) / 3.0;
                for (i, (label, val, col)) in metrics.iter().enumerate() {
                    let mx = 22.0 * s + i as f32 * col_w;
                    draw_text(&mut buf, bold, label, mx, strip_y, 9.5 * s, dim);
                    draw_text(
                        &mut buf,
                        bold,
                        &format!("{:.0}%", val),
                        mx + 30.0 * s,
                        strip_y - 1.5 * s,
                        12.0 * s,
                        white,
                    );
                    let bar_y = strip_y + 18.0 * s;
                    let bar_w = col_w - 14.0 * s;
                    buf.fill_rounded_rect(mx, bar_y, bar_w, 4.0 * s, 2.0 * s, [255, 255, 255, 26]);
                    let fw = (bar_w * (val / 100.0).clamp(0.0, 1.0)).max(0.0);
                    if fw > 1.0 * s {
                        buf.fill_rounded_rect(mx, bar_y, fw, 4.0 * s, 2.0 * s, *col);
                    }
                }
                draw_text(
                    &mut buf,
                    regular,
                    &date_str,
                    22.0 * s,
                    height as f32 - 22.0 * s,
                    10.0 * s,
                    dim,
                );
            }
        }
        DesktopWidgetKind::BrightnessSlider => {
            let level = stats.brightness_pct.unwrap_or(50).min(100);
            draw_text(
                &mut buf,
                bold,
                "DISPLAY BRIGHTNESS",
                pad,
                pad,
                11.0 * s,
                title_col,
            );
            let pct_txt = format!("{level}%");
            let pw = pct_txt.len() as f32 * 7.6 * s;
            draw_text(
                &mut buf,
                bold,
                &pct_txt,
                width as f32 - pad - pw,
                pad - 2.0 * s,
                14.0 * s,
                text_col,
            );
            let sx = pad;
            let sy = 52.0 * s;
            let sw = (width as f32 - pad * 2.0).max(80.0 * s);
            let sh = 12.0 * s;
            buf.fill_rounded_rect(sx, sy, sw, sh, 6.0 * s, track_col);
            let fill_w = (sw * (level as f32 / 100.0)).max(0.0);
            if fill_w > 2.0 * s {
                buf.fill_rounded_rect(sx, sy, fill_w, sh, 6.0 * s, accent);
            }
            let knob_x = (sx + fill_w).clamp(sx + 6.0 * s, sx + sw - 6.0 * s);
            fill_circle_px(&mut buf, knob_x, sy + sh * 0.5, 8.0 * s, text_col);
            let low = [148, 163, 184, 180];
            draw_text(&mut buf, regular, "LOW", pad, 78.0 * s, 9.0 * s, low);
            let high_w = 28.0 * s;
            draw_text(
                &mut buf,
                regular,
                "HIGH",
                width as f32 - pad - high_w,
                78.0 * s,
                9.0 * s,
                low,
            );
        }
        DesktopWidgetKind::VirtualDesktop => {
            let count = stats.virtual_desktop_count.unwrap_or(1).max(1);
            let current = stats.virtual_desktop_index.unwrap_or(0);
            draw_text(
                &mut buf,
                bold,
                "VIRTUAL DESKTOPS",
                pad,
                pad,
                10.5 * s,
                title_col,
            );
            let label = format!("{} / {}", current.saturating_add(1), count);
            let lw = label.len() as f32 * 7.0 * s;
            draw_text(
                &mut buf,
                bold,
                &label,
                width as f32 - pad - lw,
                pad - 1.5 * s,
                12.5 * s,
                text_col,
            );
            let row_y = pad + 26.0 * s;
            let gap = 10.0 * s;
            let pill_w = ((width as f32 - pad * 2.0 - gap * (count.saturating_sub(1) as f32))
                / count as f32)
                .clamp(28.0 * s, 72.0 * s);
            let pill_h = 44.0 * s;
            for i in 0..count {
                let px = pad + i as f32 * (pill_w + gap);
                let active = i == current;
                buf.fill_rounded_rect(
                    px,
                    row_y,
                    pill_w,
                    pill_h,
                    10.0 * s,
                    if active { accent } else { track_col },
                );
                let num = format!("{}", i + 1);
                let nw = num.len() as f32 * 8.0 * s;
                draw_text(
                    &mut buf,
                    bold,
                    &num,
                    px + (pill_w - nw) * 0.5,
                    row_y + (pill_h - 17.0 * s) * 0.5,
                    15.0 * s,
                    if active { [15, 23, 42, 255] } else { text_col },
                );
            }
            let hint = "Click a desktop to switch";
            draw_text(
                &mut buf,
                regular,
                hint,
                pad,
                height as f32 - 26.0 * s,
                10.0 * s,
                muted_col,
            );
        }
        DesktopWidgetKind::QuickActions => {
            // Way-Edges `button` inspired pill-shaped tactile action bar:
            // border-framed pills with subtle vertical shading for quick desktop controls.
            draw_text(
                &mut buf,
                bold,
                "QUICK ACTIONS",
                pad,
                pad,
                10.5 * s,
                title_col,
            );
            let muted = stats.volume_muted.unwrap_or(false);
            let icons_hidden = crate::desktop_icons::are_desktop_icons_hidden();
            let items: [(&str, bool, crate::studio_gfx::StudioIcon); 4] = [
                ("LOCK", false, crate::studio_gfx::StudioIcon::Lock),
                (
                    if muted { "UNMUTE" } else { "MUTE" },
                    muted,
                    if muted {
                        crate::studio_gfx::StudioIcon::VolumeMute
                    } else {
                        crate::studio_gfx::StudioIcon::Volume
                    },
                ),
                ("SNIP", false, crate::studio_gfx::StudioIcon::Scissors),
                (
                    if icons_hidden { "SHOW" } else { "ICONS" },
                    icons_hidden,
                    if icons_hidden {
                        crate::studio_gfx::StudioIcon::Eye
                    } else {
                        crate::studio_gfx::StudioIcon::EyeOff
                    },
                ),
            ];
            let gap = 8.0 * s;
            let row_y = 36.0 * s;
            let pill_h = 44.0 * s;
            let total_w = (width as f32 - pad * 2.0 - gap * 3.0).max(80.0 * s);
            let pill_w = total_w / 4.0;
            for (i, (label, active, icon)) in items.iter().enumerate() {
                let px = pad + i as f32 * (pill_w + gap);
                let inner_r =
                    crate::studio_gfx::concentric_radius(radius, 8.0 * s).min(pill_h * 0.42);
                let fill = if *active {
                    [ar, ag, ab, scale_alpha(232, op)]
                } else {
                    track_col
                };
                let rim = if *active {
                    [ar, ag, ab, scale_alpha(255, op)]
                } else {
                    border
                };
                let fg_rgb = if *active {
                    crate::studio_gfx::adaptive_ink_rgb([ar, ag, ab])
                } else {
                    [text_col[0], text_col[1], text_col[2]]
                };
                let fg_col = [fg_rgb[0], fg_rgb[1], fg_rgb[2], 255];
                crate::studio_gfx::fill_rounded_card(
                    &mut buf,
                    px,
                    row_y,
                    pill_w,
                    pill_h,
                    inner_r,
                    fill,
                    WidgetBackdrop::Off,
                    None,
                    light_mode,
                );
                crate::studio_gfx::stroke_rounded_border(
                    &mut buf,
                    px,
                    row_y,
                    pill_w,
                    pill_h,
                    inner_r,
                    1.1 * s,
                    rim,
                );
                crate::studio_gfx::draw_svg_icon(
                    &mut buf,
                    *icon,
                    px + pill_w * 0.5,
                    row_y + 15.0 * s,
                    16.0 * s,
                    fg_col,
                );
                let lw = measure_text_w(bold, label, 9.0 * s);
                draw_text(
                    &mut buf,
                    bold,
                    label,
                    px + (pill_w - lw) * 0.5,
                    row_y + 27.5 * s,
                    9.0 * s,
                    fg_col,
                );
            }
        }
        DesktopWidgetKind::EwwDashboard => {
            // Flagship Eww-style bento card inspired by Tokyo Night, Axarva & adi1090x:
            // header title + weather badge, large bold clock + date, now-playing pill, and 3 bars.
            let now = Local::now();
            let header = if cfg.custom_title.trim().is_empty() {
                "BENTO DASHBOARD"
            } else {
                cfg.custom_title.trim()
            };
            draw_text(
                &mut buf,
                bold,
                header,
                pad,
                pad - 1.0 * s,
                10.0 * s,
                title_col,
            );

            if let Some(w) = &stats.weather {
                let wtxt = format!("{:.0}°C · {}", w.temp_c, w.city);
                let pill_w = (wtxt.len() as f32 * 6.0 * s + 16.0 * s).min(130.0 * s);
                let px = width as f32 - pad - pill_w;
                buf.fill_rounded_rect(px, pad - 4.0 * s, pill_w, 18.0 * s, 9.0 * s, track_col);
                draw_text(
                    &mut buf,
                    bold,
                    &wtxt,
                    px + 8.0 * s,
                    pad - 0.5 * s,
                    9.5 * s,
                    text_col,
                );
            }

            let time_fmt = if cfg.use_24h { "%H:%M" } else { "%I:%M" };
            let time_str = now.format(time_fmt).to_string();
            draw_text(&mut buf, bold, &time_str, pad, 34.0 * s, 30.0 * s, text_col);

            let date_str = now.format("%A, %b %d").to_string();
            draw_text(
                &mut buf,
                regular,
                &date_str,
                pad + 98.0 * s,
                40.0 * s,
                12.0 * s,
                muted_col,
            );

            let subtitle = if let Some(m) = &stats.media {
                let t: String = m.title.chars().take(24).collect();
                format!("♪ {t}")
            } else if !cfg.greeting_name.trim().is_empty() {
                format!("Hi, {}", cfg.greeting_name.trim())
            } else {
                "No media playing".to_string()
            };
            draw_text(
                &mut buf,
                bold,
                &subtitle,
                pad + 98.0 * s,
                56.0 * s,
                10.5 * s,
                accent,
            );

            // 3 sleek horizontal Eww progress bars (CPU / RAM / DISK)
            let bars: [(&str, f32, [u8; 4]); 3] = [
                (
                    "CPU",
                    stats.cpu_usage_pct.clamp(0.0, 100.0),
                    [ar, ag, ab, 255],
                ),
                ("RAM", stats.ram_pct.clamp(0.0, 100.0), [187, 154, 247, 255]),
                (
                    "DISK",
                    stats.disk_pct.clamp(0.0, 100.0),
                    [115, 218, 202, 255],
                ),
            ];
            let bar_x = pad + 42.0 * s;
            let val_w = 38.0 * s;
            let bar_w = (width as f32 - pad - bar_x - val_w).max(60.0 * s);
            let bar_h = 8.0 * s;
            for (i, (label, pct, col)) in bars.iter().enumerate() {
                let ry = 88.0 * s + i as f32 * 25.0 * s;
                draw_text(
                    &mut buf,
                    bold,
                    label,
                    pad,
                    ry - 2.0 * s,
                    10.5 * s,
                    muted_col,
                );
                buf.fill_rounded_rect(bar_x, ry, bar_w, bar_h, bar_h * 0.5, track_col);
                let fill_w = (bar_w * (pct / 100.0)).max(if *pct > 0.5 { bar_h } else { 0.0 });
                if fill_w > 0.5 {
                    buf.fill_rounded_rect(bar_x, ry, fill_w, bar_h, bar_h * 0.5, *col);
                }
                let ptxt = format!("{:.0}%", pct);
                let pw = ptxt.len() as f32 * 6.2 * s;
                draw_text(
                    &mut buf,
                    bold,
                    &ptxt,
                    width as f32 - pad - pw,
                    ry - 2.0 * s,
                    10.5 * s,
                    text_col,
                );
            }
        }
        DesktopWidgetKind::TokyoSystray => {
            // Exact raexera/tokyo `TokyoNight.png` 2×2 leaf cards (verbatim SCSS hexes):
            // #1A1B26 bg, #1E202E track, #7AA2F7 RAM, #BB9AF7 VOL, #9ECE6A BAT, #E0AF68 BRI.
            let tile_bg = if let Some(hex) = cfg.bg_hex.as_deref() {
                if hex.trim().len() >= 6 {
                    let [br, bg_g, bb] = parse_hex_rgb(hex.trim());
                    [br, bg_g, bb, scale_alpha(255, op)]
                } else {
                    [26, 27, 38, scale_alpha(255, op)]
                }
            } else {
                [26, 27, 38, scale_alpha(255, op)]
            };
            let track = [30, 32, 46, scale_alpha(255, op)];
            let gap = 12.0 * s;
            let cell = ((width as f32).min(height as f32) - gap) * 0.5;
            let big_r = (cell * 0.28).clamp(18.0 * s, 34.0 * s);
            let small_r = 4.0 * s;
            let tiles: [(f32, [u8; 4], u8); 4] = [
                (
                    stats.ram_pct.clamp(0.0, 100.0),
                    [122, 162, 247, scale_alpha(255, op)],
                    0,
                ), // RAM pie
                (
                    stats.volume_pct.unwrap_or(65) as f32,
                    [187, 154, 247, scale_alpha(255, op)],
                    1,
                ), // VOL speaker
                (
                    stats.battery_pct.unwrap_or(100) as f32,
                    [158, 206, 106, scale_alpha(255, op)],
                    2,
                ), // BAT bolt
                (
                    stats.brightness_pct.unwrap_or(80) as f32,
                    [224, 175, 104, scale_alpha(255, op)],
                    3,
                ), // BRI sun
            ];
            for (i, (val, col, icon_id)) in tiles.iter().enumerate() {
                let tx = (i % 2) as f32 * (cell + gap);
                let ty = (i / 2) as f32 * (cell + gap);
                // Anti-aliased asymmetric `border-radius: 2rem 0;` (TL & BR large, TR & BL small)
                crate::studio_gfx::fill_leaf_card(
                    &mut buf, tx, ty, cell, cell, big_r, small_r, tile_bg,
                );
                let cx = tx + cell * 0.5;
                let cy = ty + cell * 0.5;
                draw_ring_arc(
                    &mut buf,
                    cx,
                    cy,
                    cell * 0.29,
                    9.5 * s,
                    *val / 100.0,
                    track,
                    *col,
                );
                // Centered crisp `resvg` SVG icon (matches TokyoNight.png)
                let svg_icon = match icon_id {
                    0 => crate::studio_gfx::StudioIcon::PieChart,
                    1 => crate::studio_gfx::StudioIcon::Volume,
                    2 => crate::studio_gfx::StudioIcon::Battery,
                    _ => crate::studio_gfx::StudioIcon::Sun,
                };
                crate::studio_gfx::draw_svg_icon(&mut buf, svg_icon, cx, cy, 20.0 * s, *col);
            }
        }
        DesktopWidgetKind::AxarvaSliders => {
            // Pixel-matched recreation of Axarva/dotfiles-2.0 `sidebar.png` sliders card:
            // pure #121212 borderless rounded card, NO title, NO % numbers,
            // 4 colored icons on left + 4 thin colored bars on dark grey troughs.
            let trough = [78, 78, 78, scale_alpha(255, op)]; // #4e4e4e verbatim from eww.scss
            let rows: [(f32, [u8; 4], u8); 4] = [
                (
                    stats.volume_pct.unwrap_or(72) as f32,
                    [196, 126, 183, scale_alpha(255, op)],
                    0,
                ), // #c47eb7
                (
                    stats.brightness_pct.unwrap_or(82) as f32,
                    [132, 175, 219, scale_alpha(255, op)],
                    1,
                ), // #84afdb
                (
                    stats.cpu_usage_pct.clamp(0.0, 100.0),
                    [211, 93, 110, scale_alpha(255, op)],
                    2,
                ), // #D35D6E
                (
                    stats.battery_pct.unwrap_or(88) as f32,
                    [144, 200, 97, scale_alpha(255, op)],
                    3,
                ), // #90c861
            ];
            let ix = 26.0 * s;
            let sx = 52.0 * s;
            let sw = (width as f32 - sx - 22.0 * s).max(80.0 * s);
            let sh = 4.8 * s;
            let row_step = (height as f32 - 36.0 * s) / 4.0;
            for (i, (pct, col, icon_id)) in rows.iter().enumerate() {
                let cy = 20.0 * s + row_step * (i as f32 + 0.5);
                let svg_icon = match icon_id {
                    0 => crate::studio_gfx::StudioIcon::Headphones,
                    1 => crate::studio_gfx::StudioIcon::Sun,
                    2 => crate::studio_gfx::StudioIcon::Cpu,
                    _ => crate::studio_gfx::StudioIcon::Plug,
                };
                crate::studio_gfx::draw_svg_icon(&mut buf, svg_icon, ix, cy, 16.0 * s, *col);
                crate::studio_gfx::draw_progress_bar_skia(
                    &mut buf,
                    sx,
                    cy - sh * 0.5,
                    sw,
                    sh,
                    *pct,
                    trough,
                    *col,
                );
            }
        }
        DesktopWidgetKind::AdiArinBar => {
            // Pixel-matched recreation of adi1090x/widgets `arin.png` system rings box:
            // #F5EEE6 cream outer box + 1.5px #161616 border + 3 inner rounded boxes
            // with thin colored rings (CPU pink, MEMORY purple, DISK cyan) and bottom
            // bordered % pills overlapping each inner card.
            let ink = [22, 22, 22, 255];
            let inner_bg = [239, 232, 222, 255];
            let inner_border = [208, 198, 186, 255];
            let pill_bg = [245, 238, 230, 255];
            let track = [218, 210, 200, 255];
            let gap = 12.0 * s;
            let outer_pad = 14.0 * s;
            let avail_w = width as f32 - 5.0 * s - outer_pad * 2.0 - gap * 2.0;
            let box_w = (avail_w / 3.0).max(50.0 * s);
            let box_h = height as f32 - 5.0 * s - outer_pad * 2.0 - 8.0 * s;
            let items: [(&str, f32, [u8; 4]); 3] = [
                (
                    "CPU",
                    stats.cpu_usage_pct.clamp(0.0, 100.0),
                    [229, 115, 153, scale_alpha(255, op)],
                ),
                (
                    "MEMORY",
                    stats.ram_pct.clamp(0.0, 100.0),
                    [155, 135, 245, scale_alpha(255, op)],
                ),
                (
                    "DISK",
                    stats.disk_pct.clamp(0.0, 100.0),
                    [79, 195, 247, scale_alpha(255, op)],
                ),
            ];
            for (i, (lbl, val, col)) in items.iter().enumerate() {
                let bx = 1.0 + outer_pad + i as f32 * (box_w + gap);
                let by = 1.0 + outer_pad;
                buf.fill_rounded_rect(bx, by, box_w, box_h, 12.0 * s, inner_bg);
                buf.stroke_rounded_rect(
                    bx,
                    by,
                    box_w,
                    box_h,
                    12.0 * s,
                    (1.0 * s).max(0.8),
                    inner_border,
                );

                let cx = bx + box_w * 0.5;
                let cy = by + box_h * 0.45;
                let r = (box_w.min(box_h) * 0.34).max(16.0 * s);
                draw_ring_arc(&mut buf, cx, cy, r, 3.6 * s, *val / 100.0, track, *col);

                let lw = measure_text_w(bold, lbl, 9.0 * s);
                draw_text(
                    &mut buf,
                    bold,
                    lbl,
                    cx - lw * 0.5,
                    cy - 5.5 * s,
                    9.0 * s,
                    [68, 62, 58, 255],
                );

                let ptxt = format!("{:.0}%", val);
                let pw = 40.0 * s;
                let ph = 18.0 * s;
                let px = cx - pw * 0.5;
                let py = by + box_h - ph * 0.55;
                buf.fill_rounded_rect(px, py, pw, ph, ph * 0.5, pill_bg);
                buf.stroke_rounded_rect(px, py, pw, ph, ph * 0.5, (1.3 * s).max(1.0), ink);
                let tw = measure_text_w(bold, &ptxt, 9.5 * s);
                draw_text(
                    &mut buf,
                    bold,
                    &ptxt,
                    cx - tw * 0.5,
                    py + 3.5 * s,
                    9.5 * s,
                    ink,
                );
            }
        }
        DesktopWidgetKind::AudioSlider => {
            let vol = stats.volume_pct.unwrap_or(65).min(100);
            let muted = stats.volume_muted.unwrap_or(false);
            let bar_col = if muted {
                [148, 163, 184, 210]
            } else {
                [ar, ag, ab, 255]
            };
            draw_text(
                &mut buf,
                bold,
                if muted {
                    "VOLUME · MUTED"
                } else {
                    "SYSTEM VOLUME"
                },
                pad,
                pad,
                11.0 * s,
                if muted { muted_col } else { title_col },
            );
            let pct_txt = if muted {
                "MUTE".to_string()
            } else {
                format!("{vol}%")
            };
            let pw = pct_txt.len() as f32 * 8.0 * s;
            draw_text(
                &mut buf,
                bold,
                &pct_txt,
                width as f32 - pad - pw,
                pad - 2.0 * s,
                14.0 * s,
                text_col,
            );
            // Clickable mute pill button (left) + slider bar (right)
            let btn_x = pad;
            let btn_y = 46.0 * s;
            let btn_sz = 30.0 * s;
            buf.fill_rounded_rect(
                btn_x,
                btn_y,
                btn_sz,
                btn_sz,
                8.0 * s,
                if muted { [239, 68, 68, 220] } else { track_col },
            );
            draw_text(
                &mut buf,
                bold,
                if muted { "M" } else { "V" },
                btn_x + 10.5 * s,
                btn_y + 7.5 * s,
                13.0 * s,
                if muted {
                    [255, 255, 255, 255]
                } else {
                    text_col
                },
            );
            let sx = btn_x + btn_sz + 12.0 * s;
            let sy = btn_y + 9.0 * s;
            let sw = (width as f32 - pad - sx).max(60.0 * s);
            let sh = 12.0 * s;
            buf.fill_rounded_rect(sx, sy, sw, sh, 6.0 * s, track_col);
            let fill_w = (sw * (vol as f32 / 100.0)).max(0.0);
            if fill_w > 2.0 * s {
                buf.fill_rounded_rect(sx, sy, fill_w, sh, 6.0 * s, bar_col);
            }
            let knob_x = (sx + fill_w).clamp(sx + 6.0 * s, sx + sw - 6.0 * s);
            fill_circle_px(&mut buf, knob_x, sy + sh * 0.5, 8.0 * s, text_col);
        }
    }

    if !cfg.locked {
        // Subtle bottom-right corner resize grip (2 crisp diagonal ticks)
        let grip_col = [
            muted_col[0],
            muted_col[1],
            muted_col[2],
            scale_alpha(150, op),
        ];
        for offset in [4.0 * s, 9.0 * s] {
            let len = (offset + 4.0 * s).round() as i32;
            for step in 0..=len {
                let gx = (width as f32 - 4.0 * s - step as f32).round() as i32;
                let gy = (height as f32 - 4.0 * s - (len - step) as f32).round() as i32;
                buf.blend_pixel(gx, gy, grip_col[0], grip_col[1], grip_col[2], grip_col[3]);
            }
        }
    }

    buf
}

#[cfg(windows)]
pub(crate) mod platform {
    use super::*;
    use std::ffi::c_void;
    use std::sync::{Arc, Mutex, Once};
    use windows::core::w;
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
        AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
        HDC, HGDIOBJ,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
        GetWindowLongPtrW, GetWindowRect, LoadCursorW, PeekMessageW, RegisterClassExW,
        SendMessageW, SetCursor, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
        UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, GWL_EXSTYLE, HTCAPTION,
        HTCLIENT, HTTRANSPARENT, HWND_BOTTOM, IDC_ARROW, IDC_HAND, MSG, PM_REMOVE, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_EXITSIZEMOVE,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_NCHITTEST,
        WM_NCLBUTTONDOWN, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
    };

    const WM_MOUSELEAVE: u32 = 0x02A3;
    const TME_LEAVE: u32 = 0x0000_0002;

    #[repr(C)]
    struct TrackMouseEventInfo {
        cb_size: u32,
        dw_flags: u32,
        hwnd_track: HWND,
        dw_hover_time: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn TrackMouseEvent(lp_event_track: *mut TrackMouseEventInfo) -> i32;
    }

    static REGISTER_CLASS: Once = Once::new();
    const CLASS_NAME: windows::core::PCWSTR = w!("RustWallpaperWidgetOverlay");

    struct WindowUserData {
        kind: DesktopWidgetKind,
        locked: bool,
        scale: f32,
        base_w: f32,
        base_h: f32,
        media_compact: bool,
        snap_to_grid: bool,
        grid_size: i32,
        resizing: bool,
        resize_start_x: i32,
        resize_start_y: i32,
        resize_start_scale: f32,
        moved_queue: Arc<Mutex<Vec<(DesktopWidgetKind, i32, i32)>>>,
        resized_queue: Arc<Mutex<Vec<(DesktopWidgetKind, f32)>>>,
        interaction_queue: Arc<Mutex<Vec<WidgetInteraction>>>,
        /// Latest telemetry slice for widgets whose click targets depend on live data
        /// (e.g. the ordered audio-device list or virtual-desktop count).
        last_stats: SystemStats,
        /// Clickable action regions (logical pack px) of the last rendered frame.
        hits: Vec<crate::eww_renderer::HitRegion>,
        /// Last rendered clean frame buffer (used for zero-cost hover/press feedback overlays).
        base_buf: Option<PixelBuffer>,
        win_x: i32,
        win_y: i32,
        hovered_hit: Option<usize>,
        pressed_hit: Option<usize>,
        tracking_leave: bool,
    }
    struct OverlayWindow {
        hwnd: HWND,
        user_data_ptr: *mut WindowUserData,
        last_x: i32,
        last_y: i32,
        last_locked: bool,
        last_backdrop: WidgetBackdrop,
        last_light_mode: bool,
        last_render_key: Option<u64>,
    }

    /// Fine-grained per-source dirty key (inspired by Eww's `ScopeGraph`).
    /// Each widget hashes only its own config, theme, and subscribed telemetry slice so unrelated
    /// updates never trigger redundant rasterization or `UpdateLayeredWindow` uploads.
    fn widget_render_key(
        cfg: &DesktopWidgetConfig,
        settings: &WidgetOverlaySettings,
        stats: &SystemStats,
        art_present: bool,
    ) -> Option<u64> {
        use chrono::Timelike;
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (settings.theme_preset as u8).hash(&mut h);
        settings.light_mode.hash(&mut h);
        (settings.backdrop as u8).hash(&mut h);
        settings.auto_theme_from_wallpaper.hash(&mut h);
        if let Ok(json) = serde_json::to_vec(cfg) {
            json.hash(&mut h);
        }
        if cfg.kind.eww_pack_id().is_some() {
            backdrop_key().hash(&mut h);
            wallpaper_core::user_assets::locate_avatar().hash(&mut h);
        }
        match cfg.kind {
            DesktopWidgetKind::TokyoRail
            | DesktopWidgetKind::TokyoTopBox
            | DesktopWidgetKind::AxarvaTopBar
            | DesktopWidgetKind::AxarvaCenter
            | DesktopWidgetKind::AxarvaDock
            | DesktopWidgetKind::StudioGlass
            | DesktopWidgetKind::NoctaliaBar
            | DesktopWidgetKind::MaterialDash
            | DesktopWidgetKind::AtriumGlass
            | DesktopWidgetKind::YasbIslands => {}
            DesktopWidgetKind::Clock => {
                let now = chrono::Local::now();
                let secs = if cfg.analog_clock {
                    now.second() as u64
                } else {
                    0
                };
                (((now.year() as u64) << 24)
                    | ((now.ordinal() as u64) << 12)
                    | ((now.hour() as u64) << 7)
                    | ((now.minute() as u64) << 1) ^ secs)
                    .hash(&mut h);
            }
            DesktopWidgetKind::Greeting
            | DesktopWidgetKind::QuickNotes
            | DesktopWidgetKind::MiniCalendar => {
                let now = chrono::Local::now();
                (((now.year() as u64) << 16) | ((now.ordinal() as u64) << 6) | (now.hour() as u64))
                    .hash(&mut h);
            }
            DesktopWidgetKind::Weather => {
                if let Ok(b) = serde_json::to_vec(&stats.weather) {
                    b.hash(&mut h);
                }
            }
            DesktopWidgetKind::StocksTicker => {
                if let Ok(b) = serde_json::to_vec(&stats.stocks) {
                    b.hash(&mut h);
                }
            }
            DesktopWidgetKind::RssFeed => {
                if let Ok(b) = serde_json::to_vec(&stats.rss_headlines) {
                    b.hash(&mut h);
                }
            }
            DesktopWidgetKind::CalendarEvents => {
                if let Ok(b) = serde_json::to_vec(&stats.calendar_events) {
                    b.hash(&mut h);
                }
            }
            DesktopWidgetKind::CircularRings => {
                (stats.cpu_usage_pct as i32).hash(&mut h);
                (stats.ram_pct as i32).hash(&mut h);
                stats.gpu_usage_pct.map(|g| g as i32).hash(&mut h);
                (stats.disk_pct as i32).hash(&mut h);
            }
            DesktopWidgetKind::LiveSparkline => {
                for v in stats
                    .cpu_history
                    .iter()
                    .chain(stats.ram_history.iter())
                    .chain(stats.net_down_history.iter())
                {
                    (*v as i32).hash(&mut h);
                }
            }
            DesktopWidgetKind::HabitRings => {
                cfg.habit_values.hash(&mut h);
            }
            DesktopWidgetKind::AudioSlider => {
                stats.volume_pct.hash(&mut h);
                stats.volume_muted.hash(&mut h);
            }
            DesktopWidgetKind::AudioDevices => {
                if let Ok(b) = serde_json::to_vec(&stats.audio_devices) {
                    b.hash(&mut h);
                }
            }
            DesktopWidgetKind::MicSlider => {
                stats.mic_volume_pct.hash(&mut h);
                stats.mic_muted.hash(&mut h);
            }
            DesktopWidgetKind::KeyboardLayout => {
                stats.keyboard_layout.hash(&mut h);
            }
            DesktopWidgetKind::DynamicIsland => {
                let now = chrono::Local::now();
                (((now.year() as u64) << 20)
                    | ((now.ordinal() as u64) << 12)
                    | ((now.hour() as u64) << 6)
                    | (now.minute() as u64))
                    .hash(&mut h);
                (stats.cpu_usage_pct as i32).hash(&mut h);
                (stats.ram_pct as i32).hash(&mut h);
                stats.battery_pct.map(|b| b as i32).hash(&mut h);
            }
            DesktopWidgetKind::BrightnessSlider => {
                stats.brightness_pct.hash(&mut h);
            }
            DesktopWidgetKind::VirtualDesktop => {
                stats.virtual_desktop_index.hash(&mut h);
                stats.virtual_desktop_count.hash(&mut h);
            }
            DesktopWidgetKind::QuickActions => {
                stats.volume_muted.hash(&mut h);
                crate::desktop_icons::are_desktop_icons_hidden().hash(&mut h);
            }
            DesktopWidgetKind::EwwDashboard => {
                let now = Local::now();
                ((now.day() as u64) << 12 | (now.hour() as u64) << 6 | now.minute() as u64)
                    .hash(&mut h);
                (stats.cpu_usage_pct as i32).hash(&mut h);
                (stats.ram_pct as i32).hash(&mut h);
                (stats.disk_pct as i32).hash(&mut h);
                if let Some(w) = &stats.weather {
                    (w.temp_c as i32).hash(&mut h);
                    w.city.hash(&mut h);
                }
                if let Some(m) = &stats.media {
                    m.title.hash(&mut h);
                }
            }
            DesktopWidgetKind::TokyoSystray => {
                (stats.ram_pct as i32).hash(&mut h);
                stats.volume_pct.hash(&mut h);
                stats.battery_pct.hash(&mut h);
                stats.brightness_pct.hash(&mut h);
            }
            DesktopWidgetKind::AxarvaSliders => {
                stats.volume_pct.hash(&mut h);
                stats.brightness_pct.hash(&mut h);
                (stats.ram_pct as i32).hash(&mut h);
                stats.battery_pct.hash(&mut h);
            }
            DesktopWidgetKind::AdiArinBar => {
                let now = Local::now();
                ((now.day() as u64) << 12 | (now.hour() as u64) << 6 | now.minute() as u64)
                    .hash(&mut h);
                stats.virtual_desktop_index.hash(&mut h);
                stats.battery_pct.hash(&mut h);
                stats.volume_pct.hash(&mut h);
                (stats.cpu_usage_pct as i32).hash(&mut h);
            }
            DesktopWidgetKind::TokyoDashboard
            | DesktopWidgetKind::AxarvaSidebar
            | DesktopWidgetKind::AdiNordDashboard
            | DesktopWidgetKind::DeskGlazeClock
            | DesktopWidgetKind::DeskGlazeWorkbench => {
                let now = Local::now();
                ((now.day() as u64) << 12 | (now.hour() as u64) << 6 | now.minute() as u64)
                    .hash(&mut h);
                (stats.cpu_usage_pct as i32).hash(&mut h);
                (stats.ram_pct as i32).hash(&mut h);
                (stats.disk_pct as i32).hash(&mut h);
                stats.volume_pct.hash(&mut h);
                stats.brightness_pct.hash(&mut h);
                stats.battery_pct.hash(&mut h);
                if let Some(m) = &stats.media {
                    m.title.hash(&mut h);
                    (m.position_secs / 5).hash(&mut h);
                }
                if let Some(w) = &stats.weather {
                    (w.temp_c as i32).hash(&mut h);
                }
                // Hash custom layout file mtime so edits in the CSS/JSON studio redraw immediately.
                let path = wallpaper_core::eww_layout::custom_widgets_dir()
                    .join(format!("{}.json", cfg.kind.id()));
                if let Ok(mtime) = std::fs::metadata(path).and_then(|m| m.modified()) {
                    mtime.hash(&mut h);
                }
            }
            DesktopWidgetKind::CustomApi => {
                stats.custom_api_label.hash(&mut h);
                if let Ok(b) = serde_json::to_vec(&stats.custom_api_values) {
                    b.hash(&mut h);
                }
            }
            DesktopWidgetKind::ServiceMonitor => {
                if let Ok(b) = serde_json::to_vec(&stats.service_statuses) {
                    b.hash(&mut h);
                }
            }
            DesktopWidgetKind::MediaPlayer => {
                art_present.hash(&mut h);
                if let Ok(b) = serde_json::to_vec(&stats.media) {
                    b.hash(&mut h);
                }
            }
            DesktopWidgetKind::UptimeBattery => {
                stats.uptime_secs.hash(&mut h);
                stats.battery_pct.hash(&mut h);
                stats.on_battery.hash(&mut h);
                stats.battery_time_remaining_secs.hash(&mut h);
                stats.battery_saver.hash(&mut h);
                stats.battery_charge_rate_mw.hash(&mut h);
            }
            DesktopWidgetKind::StorageNetwork => {
                stats.net_down_kbps.to_bits().hash(&mut h);
                stats.net_up_kbps.to_bits().hash(&mut h);
                stats.disk_used_gb.to_bits().hash(&mut h);
                stats.disk_total_gb.to_bits().hash(&mut h);
                if let Ok(b) = serde_json::to_vec(&stats.drives) {
                    b.hash(&mut h);
                }
            }
            DesktopWidgetKind::SystemMonitor => {
                stats.cpu_usage_pct.to_bits().hash(&mut h);
                stats.ram_used_gb.to_bits().hash(&mut h);
                stats.ram_total_gb.to_bits().hash(&mut h);
                stats.gpu_usage_pct.map(f32::to_bits).hash(&mut h);
                stats.cpu_temp_c.map(f32::to_bits).hash(&mut h);
            }
            // AudioVisualizer and PomodoroTimer animate continuously.
            DesktopWidgetKind::AudioVisualizer
            | DesktopWidgetKind::PomodoroTimer
            | DesktopWidgetKind::QuickSearch => return None,
        }
        Some(h.finish())
    }

    pub struct WidgetOverlayManager {
        windows: HashMap<DesktopWidgetKind, OverlayWindow>,
        moved_queue: Arc<Mutex<Vec<(DesktopWidgetKind, i32, i32)>>>,
        resized_queue: Arc<Mutex<Vec<(DesktopWidgetKind, f32)>>>,
        interaction_queue: Arc<Mutex<Vec<WidgetInteraction>>>,
        fonts: OverlayFonts,
        active_wallpaper_accent: Option<[u8; 3]>,
    }

    impl Default for WidgetOverlayManager {
        fn default() -> Self {
            Self::new()
        }
    }

    impl WidgetOverlayManager {
        pub fn new() -> Self {
            register_overlay_class();
            Self {
                windows: HashMap::new(),
                moved_queue: Arc::new(Mutex::new(Vec::new())),
                resized_queue: Arc::new(Mutex::new(Vec::new())),
                interaction_queue: Arc::new(Mutex::new(Vec::new())),
                fonts: OverlayFonts::load_system(),
                active_wallpaper_accent: None,
            }
        }

        pub fn set_active_wallpaper_accent(&mut self, rgb: Option<[u8; 3]>) {
            if self.active_wallpaper_accent != rgb {
                self.active_wallpaper_accent = rgb;
                for win in self.windows.values_mut() {
                    win.last_render_key = None;
                }
            }
        }

        pub fn poll_interactions(&mut self) -> Vec<WidgetInteraction> {
            if let Ok(mut q) = self.interaction_queue.lock() {
                return std::mem::take(&mut *q);
            }
            Vec::new()
        }

        pub fn sync(&mut self, settings: &WidgetOverlaySettings, stats: &SystemStats) {
            self.sync_with_media(settings, stats, None);
        }

        pub fn update_single_widget(
            &mut self,
            settings: &WidgetOverlaySettings,
            kind: DesktopWidgetKind,
            stats: &SystemStats,
        ) {
            let Some(cfg) = settings.get(kind) else {
                return;
            };
            if !cfg.enabled {
                return;
            }
            if let Some(win) = self.windows.get(&kind) {
                let buf = render_widget_buffer_studio(
                    cfg,
                    stats,
                    &self.fonts,
                    settings.theme_preset,
                    settings.light_mode,
                    settings.backdrop,
                    self.active_wallpaper_accent,
                    settings.auto_theme_from_wallpaper,
                    None,
                );
                present_layered_buffer(win.hwnd, cfg.x, cfg.y, &buf);
            }
        }

        pub fn sync_with_media(
            &mut self,
            settings: &WidgetOverlaySettings,
            stats: &SystemStats,
            album_art: Option<&(u32, u32, Vec<u8>)>,
        ) {
            let mut active_kinds = Vec::new();
            for cfg in &settings.widgets {
                if !cfg.enabled {
                    continue;
                }
                active_kinds.push(cfg.kind);

                if !self.windows.contains_key(&cfg.kind) {
                    if let Some(win) = create_overlay_window(
                        cfg,
                        settings.snap_to_grid,
                        settings.grid_size,
                        Arc::clone(&self.moved_queue),
                        Arc::clone(&self.resized_queue),
                        Arc::clone(&self.interaction_queue),
                    ) {
                        self.windows.insert(cfg.kind, win);
                    }
                }

                if let Some(win) = self.windows.get_mut(&cfg.kind) {
                    let (bw, bh) = widget_base_dimensions(cfg);
                    unsafe {
                        if !win.user_data_ptr.is_null() {
                            (*win.user_data_ptr).scale = cfg.scale;
                            (*win.user_data_ptr).base_w = bw;
                            (*win.user_data_ptr).base_h = bh;
                            (*win.user_data_ptr).media_compact = cfg.media_compact;
                            (*win.user_data_ptr).snap_to_grid = settings.snap_to_grid;
                            (*win.user_data_ptr).grid_size = settings.grid_size.max(4);
                            (*win.user_data_ptr).win_x = cfg.x;
                            (*win.user_data_ptr).win_y = cfg.y;
                        }
                    }
                    if win.last_locked != cfg.locked {
                        set_click_through(win.hwnd, cfg.locked && !kind_is_interactive(cfg.kind));
                        unsafe {
                            if !win.user_data_ptr.is_null() {
                                (*win.user_data_ptr).locked = cfg.locked;
                            }
                        }
                        win.last_locked = cfg.locked;
                    }

                    if win.last_x != cfg.x || win.last_y != cfg.y {
                        unsafe {
                            let _ = SetWindowPos(
                                win.hwnd,
                                HWND_BOTTOM,
                                cfg.x,
                                cfg.y,
                                0,
                                0,
                                SWP_NOACTIVATE | SWP_NOSIZE,
                            );
                        }
                        win.last_x = cfg.x;
                        win.last_y = cfg.y;
                    } else {
                        unsafe {
                            let _ = SetWindowPos(
                                win.hwnd,
                                HWND_BOTTOM,
                                0,
                                0,
                                0,
                                0,
                                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                            );
                        }
                    }

                    let art_opt = if cfg.kind == DesktopWidgetKind::MediaPlayer
                        || cfg.kind.eww_pack_id().is_some()
                    {
                        album_art
                    } else {
                        None
                    };
                    // Keep the live telemetry slice available to the window procedure so
                    // data-dependent click targets (device rows, desktop pills) resolve correctly.
                    if !win.user_data_ptr.is_null() {
                        unsafe {
                            (*win.user_data_ptr).last_stats = stats.clone();
                        }
                    }
                    if win.last_backdrop != settings.backdrop
                        || win.last_light_mode != settings.light_mode
                    {
                        crate::studio_gfx::apply_window_backdrop(
                            win.hwnd,
                            settings.backdrop,
                            !settings.light_mode,
                        );
                        win.last_backdrop = settings.backdrop;
                        win.last_light_mode = settings.light_mode;
                        win.last_render_key = None;
                    }
                    let render_key = widget_render_key(cfg, settings, stats, art_opt.is_some());
                    if render_key.is_some() && win.last_render_key == render_key {
                        continue;
                    }
                    let (buf, hits) = if cfg.kind.eww_pack_id().is_some() {
                        render_widget_pack_assets(cfg, stats, &self.fonts, art_opt)
                    } else {
                        (
                            render_widget_buffer_studio(
                                cfg,
                                stats,
                                &self.fonts,
                                settings.theme_preset,
                                settings.light_mode,
                                settings.backdrop,
                                self.active_wallpaper_accent,
                                settings.auto_theme_from_wallpaper,
                                art_opt,
                            ),
                            Vec::new(),
                        )
                    };
                    if !win.user_data_ptr.is_null() {
                        unsafe {
                            (*win.user_data_ptr).hits = hits;
                            (*win.user_data_ptr).win_x = cfg.x;
                            (*win.user_data_ptr).win_y = cfg.y;
                            (*win.user_data_ptr).base_buf = Some(buf.clone());
                            // Preserve active hover visual cleanly if cursor is currently over a button.
                            let hover_idx = (*win.user_data_ptr).hovered_hit;
                            let press_idx = (*win.user_data_ptr).pressed_hit;
                            if hover_idx.is_some() || press_idx.is_some() {
                                let composite = compose_feedback_frame(
                                    &buf,
                                    &(*win.user_data_ptr).hits,
                                    (*win.user_data_ptr).scale.clamp(0.5, 2.5),
                                    hover_idx,
                                    press_idx,
                                );
                                present_layered_buffer(win.hwnd, cfg.x, cfg.y, &composite);
                            } else {
                                present_layered_buffer(win.hwnd, cfg.x, cfg.y, &buf);
                            }
                        }
                    } else {
                        present_layered_buffer(win.hwnd, cfg.x, cfg.y, &buf);
                    }
                    win.last_render_key = render_key;
                    unsafe {
                        let _ = ShowWindow(win.hwnd, SW_SHOWNOACTIVATE);
                        let _ = SetWindowPos(
                            win.hwnd,
                            HWND_BOTTOM,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                        );
                    }
                }
            }

            let to_remove: Vec<DesktopWidgetKind> = self
                .windows
                .keys()
                .copied()
                .filter(|k| !active_kinds.contains(k))
                .collect();
            for kind in to_remove {
                if let Some(win) = self.windows.remove(&kind) {
                    unsafe {
                        let _ = ShowWindow(win.hwnd, SW_HIDE);
                        let _ = DestroyWindow(win.hwnd);
                    }
                }
            }
        }

        pub fn pump_messages(&mut self) {
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }

        pub fn take_moved_positions(&mut self) -> Vec<(DesktopWidgetKind, i32, i32)> {
            let Ok(mut queue) = self.moved_queue.lock() else {
                return Vec::new();
            };
            let out = std::mem::take(&mut *queue);
            for (kind, x, y) in &out {
                if let Some(win) = self.windows.get_mut(kind) {
                    win.last_x = *x;
                    win.last_y = *y;
                }
            }
            out
        }

        pub fn take_resized_scales(&mut self) -> Vec<(DesktopWidgetKind, f32)> {
            let Ok(mut queue) = self.resized_queue.lock() else {
                return Vec::new();
            };
            std::mem::take(&mut *queue)
        }

        pub fn destroy_all(&mut self) {
            for (_kind, win) in self.windows.drain() {
                unsafe {
                    let _ = DestroyWindow(win.hwnd);
                }
            }
        }

        #[cfg(test)]
        pub(super) fn window_count(&self) -> usize {
            self.windows.len()
        }

        #[cfg(test)]
        pub(super) fn window_hwnd(&self, kind: DesktopWidgetKind) -> Option<HWND> {
            self.windows.get(&kind).map(|w| w.hwnd)
        }
    }

    impl Drop for WidgetOverlayManager {
        fn drop(&mut self) {
            self.destroy_all();
        }
    }

    fn register_overlay_class() {
        REGISTER_CLASS.call_once(|| unsafe {
            let hinstance = GetModuleHandleW(None).unwrap_or_default();
            let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(overlay_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: cursor,
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });
    }

    fn create_overlay_window(
        cfg: &DesktopWidgetConfig,
        snap_to_grid: bool,
        grid_size: i32,
        moved_queue: Arc<Mutex<Vec<(DesktopWidgetKind, i32, i32)>>>,
        resized_queue: Arc<Mutex<Vec<(DesktopWidgetKind, f32)>>>,
        interaction_queue: Arc<Mutex<Vec<WidgetInteraction>>>,
    ) -> Option<OverlayWindow> {
        unsafe {
            let hinstance = GetModuleHandleW(None).ok()?;
            let mut ex_style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            // Interactive scene packs stay hit-testable when locked; the window
            // procedure reports HTTRANSPARENT outside their action regions.
            if cfg.locked && !kind_is_interactive(cfg.kind) {
                ex_style |= WS_EX_TRANSPARENT;
            }
            let (base_w, base_h) = widget_base_dimensions(cfg);
            let user_data = Box::new(WindowUserData {
                kind: cfg.kind,
                locked: cfg.locked,
                scale: cfg.scale,
                base_w,
                base_h,
                media_compact: cfg.media_compact,
                snap_to_grid,
                grid_size: grid_size.max(4),
                resizing: false,
                resize_start_x: 0,
                resize_start_y: 0,
                resize_start_scale: cfg.scale,
                moved_queue,
                resized_queue,
                interaction_queue,
                last_stats: SystemStats::default(),
                hits: Vec::new(),
                base_buf: None,
                win_x: cfg.x,
                win_y: cfg.y,
                hovered_hit: None,
                pressed_hit: None,
                tracking_leave: false,
            });
            let user_data_ptr = Box::into_raw(user_data);

            let hwnd = CreateWindowExW(
                ex_style,
                CLASS_NAME,
                w!("RustWallpaper Widget"),
                WS_POPUP,
                cfg.x,
                cfg.y,
                280,
                160,
                None,
                None,
                hinstance,
                Some(user_data_ptr as *const c_void),
            )
            .ok()?;

            SetWindowLongPtrW(hwnd, GWLP_USERDATA, user_data_ptr as isize);
            let _ = SetWindowPos(
                hwnd,
                HWND_BOTTOM,
                cfg.x,
                cfg.y,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE,
            );

            Some(OverlayWindow {
                hwnd,
                user_data_ptr,
                last_x: cfg.x,
                last_y: cfg.y,
                last_locked: cfg.locked,
                last_backdrop: WidgetBackdrop::Off,
                last_light_mode: false,
                last_render_key: None,
            })
        }
    }

    fn set_click_through(hwnd: HWND, locked: bool) {
        unsafe {
            let cur = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let transparent_bit = WS_EX_TRANSPARENT.0 as isize;
            let next = if locked {
                cur | transparent_bit
            } else {
                cur & !transparent_bit
            };
            if next != cur {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            }
        }
    }

    pub(crate) fn present_layered_buffer(hwnd: HWND, x: i32, y: i32, buf: &PixelBuffer) {
        unsafe {
            let screen_dc = HDC::default();
            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_invalid() {
                return;
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: buf.width as i32,
                    biHeight: -(buf.height as i32), // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits: *mut c_void = std::ptr::null_mut();
            let hbitmap: HBITMAP =
                match CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                    Ok(bmp) => bmp,
                    Err(_) => {
                        let _ = DeleteDC(mem_dc);
                        return;
                    }
                };

            if !bits.is_null() {
                std::ptr::copy_nonoverlapping(buf.data.as_ptr(), bits as *mut u8, buf.data.len());
            }

            let old_obj: HGDIOBJ = SelectObject(mem_dc, HGDIOBJ(hbitmap.0));
            let dst_pt = POINT { x, y };
            let size = SIZE {
                cx: buf.width as i32,
                cy: buf.height as i32,
            };
            let src_pt = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            let _ = UpdateLayeredWindow(
                hwnd,
                screen_dc,
                Some(&dst_pt),
                Some(&size),
                mem_dc,
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );

            SelectObject(mem_dc, old_obj);
            let _ = DeleteObject(HGDIOBJ(hbitmap.0));
            let _ = DeleteDC(mem_dc);
        }
    }

    fn compose_feedback_frame(
        base: &PixelBuffer,
        hits: &[crate::eww_renderer::HitRegion],
        scale: f32,
        hovered: Option<usize>,
        pressed: Option<usize>,
    ) -> PixelBuffer {
        let mut out = base.clone();
        let target = pressed.or(hovered);
        let Some(idx) = target else {
            return out;
        };
        let Some(h) = hits.get(idx) else {
            return out;
        };
        let is_pressed = pressed == Some(idx);
        let x = h.x * scale;
        let y = h.y * scale;
        let w = h.w * scale;
        let hh = h.h * scale;
        let r = (w.min(hh) * 0.28).clamp(4.0, 18.0 * scale);
        let fill_a = if is_pressed { 58 } else { 26 };
        let rim_a = if is_pressed { 170 } else { 110 };
        crate::studio_gfx::fill_rounded_card(
            &mut out,
            x,
            y,
            w,
            hh,
            r,
            [255, 255, 255, fill_a],
            WidgetBackdrop::Off,
            None,
            false,
        );
        crate::studio_gfx::stroke_rounded_border(
            &mut out,
            x,
            y,
            w,
            hh,
            r,
            (1.2 * scale).max(1.0),
            [255, 255, 255, rim_a],
        );
        out
    }

    unsafe fn paint_hover_state(hwnd: HWND, ptr: *mut WindowUserData) {
        if let Some(ref base) = (*ptr).base_buf {
            let s = (*ptr).scale.clamp(0.5, 2.5);
            let frame = compose_feedback_frame(
                base,
                &(*ptr).hits,
                s,
                (*ptr).hovered_hit,
                (*ptr).pressed_hit,
            );
            present_layered_buffer(hwnd, (*ptr).win_x, (*ptr).win_y, &frame);
        }
    }

    unsafe fn resolve_native_hit(
        ptr: *mut WindowUserData,
        lx: f32,
        ly: f32,
    ) -> Option<WidgetInteraction> {
        let mut hit: Option<WidgetInteraction> = None;
        match (*ptr).kind {
            DesktopWidgetKind::MediaPlayer => {
                if (*ptr).media_compact {
                    if (20.0..=54.0).contains(&ly) {
                        if (230.0..=262.0).contains(&lx) {
                            hit = Some(WidgetInteraction::MediaPrev);
                        } else if (264.0..=298.0).contains(&lx) {
                            hit = Some(WidgetInteraction::MediaPlayPause);
                        } else if (300.0..=332.0).contains(&lx) {
                            hit = Some(WidgetInteraction::MediaNext);
                        }
                    }
                } else if (74.0..=110.0).contains(&ly) {
                    if (124.0..=156.0).contains(&lx) {
                        hit = Some(WidgetInteraction::MediaPrev);
                    } else if (160.0..=196.0).contains(&lx) {
                        hit = Some(WidgetInteraction::MediaPlayPause);
                    } else if (200.0..=232.0).contains(&lx) {
                        hit = Some(WidgetInteraction::MediaNext);
                    }
                } else if (120.0..=142.0).contains(&ly) && (16.0..=372.0).contains(&lx) {
                    let pct = ((lx - 16.0) / 356.0).clamp(0.0, 1.0);
                    hit = Some(WidgetInteraction::MediaSeekPct(pct));
                }
            }
            DesktopWidgetKind::PomodoroTimer => {
                if (166.0..=200.0).contains(&ly) {
                    if (14.0..=126.0).contains(&lx) {
                        hit = Some(WidgetInteraction::PomodoroToggle);
                    } else if (134.0..=246.0).contains(&lx) {
                        hit = Some(WidgetInteraction::PomodoroReset);
                    }
                }
            }
            DesktopWidgetKind::QuickNotes if (12.0..=284.0).contains(&lx) && ly >= 40.0 => {
                let idx = ((ly - 40.0) / 28.0).floor() as usize;
                if idx < 4 {
                    hit = Some(WidgetInteraction::TodoToggle(idx));
                }
            }
            DesktopWidgetKind::StocksTicker if ly >= 36.0 => {
                hit = Some(WidgetInteraction::StocksToggleMode);
            }
            DesktopWidgetKind::QuickSearch => {
                hit = Some(WidgetInteraction::QuickSearchOpen);
            }
            DesktopWidgetKind::HabitRings if ly >= 32.0 => {
                let idx = (((lx - 14.0) / 90.0).floor() as i32).clamp(0, 2) as usize;
                hit = Some(WidgetInteraction::HabitIncrement(idx));
            }
            DesktopWidgetKind::AudioSlider if (42.0..=80.0).contains(&ly) => {
                if (12.0..=48.0).contains(&lx) {
                    hit = Some(WidgetInteraction::AudioToggleMute);
                } else if lx >= 56.0 {
                    let pct = ((lx - 58.0) / 224.0).clamp(0.0, 1.0);
                    hit = Some(WidgetInteraction::AudioSetVolumePct(pct));
                }
            }
            DesktopWidgetKind::AudioDevices if ly >= 40.0 => {
                let row = ((ly - 42.0) / 30.0).floor() as i32;
                if row >= 0 {
                    let devices = &(*ptr).last_stats.audio_devices;
                    if let Some(dev) = devices.get(row as usize) {
                        hit = Some(WidgetInteraction::AudioSelectDevice(dev.id.clone()));
                    }
                }
            }
            DesktopWidgetKind::MicSlider if (42.0..=80.0).contains(&ly) => {
                if (12.0..=48.0).contains(&lx) {
                    hit = Some(WidgetInteraction::MicToggleMute);
                } else if lx >= 56.0 {
                    let pct = ((lx - 58.0) / 224.0).clamp(0.0, 1.0);
                    hit = Some(WidgetInteraction::MicSetVolumePct(pct));
                }
            }
            DesktopWidgetKind::BrightnessSlider if ly >= 36.0 => {
                let pct = ((lx - 16.0) / ((*ptr).base_w - 32.0)).clamp(0.0, 1.0);
                hit = Some(WidgetInteraction::BrightnessSetPct(pct));
            }
            DesktopWidgetKind::DynamicIsland => {
                hit = Some(WidgetInteraction::IslandToggleExpand);
            }
            DesktopWidgetKind::VirtualDesktop if ly >= 36.0 => {
                let count = (*ptr).last_stats.virtual_desktop_count.unwrap_or(1).max(1);
                let gap = 10.0;
                let pill_w = (((*ptr).base_w - 32.0 - gap * (count.saturating_sub(1) as f32))
                    / count as f32)
                    .clamp(28.0, 72.0);
                if lx >= 16.0 {
                    let idx = ((lx - 16.0) / (pill_w + gap)).floor() as i32;
                    let idx = idx.clamp(0, count as i32 - 1) as u8;
                    hit = Some(WidgetInteraction::VirtualDesktopSelect(idx));
                }
            }
            DesktopWidgetKind::QuickActions if (36.0..=86.0).contains(&ly) => {
                let pad = 16.0;
                let gap = 8.0;
                let pill_w = ((*ptr).base_w - pad * 2.0 - gap * 3.0) / 4.0;
                if lx >= pad && lx <= (*ptr).base_w - pad {
                    let slot = ((lx - pad) / (pill_w + gap)).floor() as i32;
                    let local_x = (lx - pad) - slot as f32 * (pill_w + gap);
                    if (0..4).contains(&slot) && local_x <= pill_w {
                        hit = Some(WidgetInteraction::QuickAction(slot as u8));
                    }
                }
            }
            _ => {}
        }
        hit
    }

    unsafe extern "system" fn overlay_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowUserData;
        match msg {
            WM_NCHITTEST => {
                // Locked interactive widgets/packs stay click-through everywhere EXCEPT
                // on actual buttons, sliders, and declarative `action` hit regions.
                if !ptr.is_null() && (*ptr).locked && kind_is_interactive((*ptr).kind) {
                    let mut rect = RECT::default();
                    if GetWindowRect(hwnd, &mut rect).is_ok() {
                        let sx = ((lparam.0 & 0xFFFF) as i16) as i32 - rect.left;
                        let sy = (((lparam.0 >> 16) & 0xFFFF) as i16) as i32 - rect.top;
                        let s = (*ptr).scale.clamp(0.5, 2.5);
                        let lx = sx as f32 / s;
                        let ly = sy as f32 / s;
                        let on_pack_action = (*ptr)
                            .hits
                            .iter()
                            .any(|h| lx >= h.x && lx <= h.x + h.w && ly >= h.y && ly <= h.y + h.h);
                        let on_native_action = resolve_native_hit(ptr, lx, ly).is_some();
                        return if on_pack_action || on_native_action {
                            LRESULT(HTCLIENT as isize)
                        } else {
                            LRESULT(HTTRANSPARENT as isize)
                        };
                    }
                }
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            WM_SETCURSOR => {
                if !ptr.is_null() && (*ptr).hovered_hit.is_some() {
                    if let Ok(hand) = LoadCursorW(None, IDC_HAND) {
                        let _ = SetCursor(hand);
                        return LRESULT(1);
                    }
                } else if !ptr.is_null() && kind_is_interactive((*ptr).kind) {
                    let mut pt = POINT::default();
                    let mut rect = RECT::default();
                    if GetCursorPos(&mut pt).is_ok() && GetWindowRect(hwnd, &mut rect).is_ok() {
                        let s = (*ptr).scale.clamp(0.5, 2.5);
                        let lx = (pt.x - rect.left) as f32 / s;
                        let ly = (pt.y - rect.top) as f32 / s;
                        if resolve_native_hit(ptr, lx, ly).is_some() {
                            if let Ok(hand) = LoadCursorW(None, IDC_HAND) {
                                let _ = SetCursor(hand);
                                return LRESULT(1);
                            }
                        }
                    }
                }
            }
            WM_LBUTTONDOWN => {
                if !ptr.is_null() {
                    let s = (*ptr).scale.clamp(0.5, 2.5);
                    let lx = (lparam.0 & 0xFFFF) as i16 as f32 / s;
                    let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / s;
                    // Bottom-right corner resize grip (22x22 logical area, only when unlocked)
                    if !(*ptr).locked && lx >= (*ptr).base_w - 22.0 && ly >= (*ptr).base_h - 22.0 {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        (*ptr).resizing = true;
                        (*ptr).resize_start_x = pt.x;
                        (*ptr).resize_start_y = pt.y;
                        (*ptr).resize_start_scale = s;
                        let _ = SetCapture(hwnd);
                        return LRESULT(0);
                    }
                    // Interactive buttons/sliders/actions work BOTH locked and unlocked!
                    let mut hit = resolve_native_hit(ptr, lx, ly);
                    if hit.is_none() && !(*ptr).hits.is_empty() {
                        if let Some((idx, h)) = (*ptr)
                            .hits
                            .iter()
                            .enumerate()
                            .rev()
                            .find(|(_, h)| {
                                lx >= h.x && lx <= h.x + h.w && ly >= h.y && ly <= h.y + h.h
                            })
                        {
                            (*ptr).pressed_hit = Some(idx);
                            (*ptr).hovered_hit = Some(idx);
                            paint_hover_state(hwnd, ptr);
                            hit = Some(WidgetInteraction::SceneAction(h.action.clone()));
                        } else if (*ptr).locked {
                            return LRESULT(0);
                        }
                    }
                    if let Some(act) = hit {
                        if let Ok(mut iq) = (*ptr).interaction_queue.lock() {
                            iq.push(act);
                        }
                        return LRESULT(0);
                    }
                    if !(*ptr).locked {
                        let _ = ReleaseCapture();
                        let _ = SendMessageW(
                            hwnd,
                            WM_NCLBUTTONDOWN,
                            WPARAM(HTCAPTION as usize),
                            LPARAM(0),
                        );
                    }
                    return LRESULT(0);
                }
            }
            WM_MOUSEMOVE => {
                if !ptr.is_null() {
                    if (*ptr).resizing {
                        let mut pt = POINT::default();
                        if GetCursorPos(&mut pt).is_ok() {
                            let dx = (pt.x - (*ptr).resize_start_x) as f32;
                            let dy = (pt.y - (*ptr).resize_start_y) as f32;
                            let delta_scale = ((dx / (*ptr).base_w.max(80.0))
                                + (dy / (*ptr).base_h.max(80.0)))
                                * 0.5;
                            let next = ((((*ptr).resize_start_scale + delta_scale) * 20.0).round()
                                / 20.0)
                                .clamp(0.5, 2.5);
                            if (next - (*ptr).scale).abs() >= 0.02 {
                                (*ptr).scale = next;
                                if let Ok(mut q) = (*ptr).resized_queue.lock() {
                                    q.push(((*ptr).kind, next));
                                }
                            }
                        }
                        return LRESULT(0);
                    }
                    if !(*ptr).hits.is_empty() {
                        if !(*ptr).tracking_leave {
                            let mut tme = TrackMouseEventInfo {
                                cb_size: std::mem::size_of::<TrackMouseEventInfo>() as u32,
                                dw_flags: TME_LEAVE,
                                hwnd_track: hwnd,
                                dw_hover_time: 0,
                            };
                            if TrackMouseEvent(&mut tme) != 0 {
                                (*ptr).tracking_leave = true;
                            }
                        }
                        let s = (*ptr).scale.clamp(0.5, 2.5);
                        let lx = (lparam.0 & 0xFFFF) as i16 as f32 / s;
                        let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / s;
                        let next_hover = (*ptr)
                            .hits
                            .iter()
                            .enumerate()
                            .rev()
                            .find(|(_, h)| {
                                lx >= h.x && lx <= h.x + h.w && ly >= h.y && ly <= h.y + h.h
                            })
                            .map(|(idx, _)| idx);
                        if next_hover != (*ptr).hovered_hit {
                            (*ptr).hovered_hit = next_hover;
                            paint_hover_state(hwnd, ptr);
                        }
                        return LRESULT(0);
                    }
                }
            }
            WM_MOUSELEAVE => {
                if !ptr.is_null() {
                    (*ptr).tracking_leave = false;
                    if (*ptr).hovered_hit.is_some() || (*ptr).pressed_hit.is_some() {
                        (*ptr).hovered_hit = None;
                        (*ptr).pressed_hit = None;
                        paint_hover_state(hwnd, ptr);
                    }
                    return LRESULT(0);
                }
            }
            WM_LBUTTONUP => {
                if !ptr.is_null() {
                    if (*ptr).resizing {
                        (*ptr).resizing = false;
                        let _ = ReleaseCapture();
                        return LRESULT(0);
                    }
                    if (*ptr).pressed_hit.is_some() {
                        (*ptr).pressed_hit = None;
                        paint_hover_state(hwnd, ptr);
                        return LRESULT(0);
                    }
                }
            }
            WM_MOUSEWHEEL => {
                if !ptr.is_null() && !(*ptr).locked {
                    let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
                    let next =
                        ((((*ptr).scale + delta * 0.05) * 20.0).round() / 20.0).clamp(0.5, 2.5);
                    if (next - (*ptr).scale).abs() >= 0.01 {
                        (*ptr).scale = next;
                        if let Ok(mut q) = (*ptr).resized_queue.lock() {
                            q.push(((*ptr).kind, next));
                        }
                    }
                    return LRESULT(0);
                }
            }
            WM_EXITSIZEMOVE => {
                if !ptr.is_null() {
                    let mut rect = RECT::default();
                    if GetWindowRect(hwnd, &mut rect).is_ok() {
                        let (mut nx, mut ny) = (rect.left, rect.top);
                        if (*ptr).snap_to_grid {
                            let g = (*ptr).grid_size.max(4);
                            nx = ((nx + g / 2) / g) * g;
                            ny = ((ny + g / 2) / g) * g;
                        }
                        (*ptr).win_x = nx;
                        (*ptr).win_y = ny;
                        if let Ok(mut queue) = (*ptr).moved_queue.lock() {
                            queue.push(((*ptr).kind, nx, ny));
                        }
                    }
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_BOTTOM,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                    );
                }
            }
            WM_NCDESTROY if !ptr.is_null() => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    #[derive(Default)]
    pub struct WidgetOverlayManager;

    impl WidgetOverlayManager {
        pub fn new() -> Self {
            Self
        }

        pub fn sync(&mut self, _settings: &WidgetOverlaySettings, _stats: &SystemStats) {}

        pub fn sync_with_media(
            &mut self,
            _settings: &WidgetOverlaySettings,
            _stats: &SystemStats,
            _album_art: Option<&(u32, u32, Vec<u8>)>,
        ) {
        }

        pub fn update_single_widget(
            &mut self,
            _settings: &WidgetOverlaySettings,
            _kind: DesktopWidgetKind,
            _stats: &SystemStats,
        ) {
        }

        pub fn set_active_wallpaper_accent(&mut self, _rgb: Option<[u8; 3]>) {}

        pub fn poll_interactions(&mut self) -> Vec<WidgetInteraction> {
            Vec::new()
        }

        pub fn pump_messages(&mut self) {}

        pub fn take_moved_positions(&mut self) -> Vec<(DesktopWidgetKind, i32, i32)> {
            Vec::new()
        }

        pub fn take_resized_scales(&mut self) -> Vec<(DesktopWidgetKind, f32)> {
            Vec::new()
        }

        pub fn destroy_all(&mut self) {}
    }
}

pub use platform::WidgetOverlayManager;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_widget_buffers_have_expected_dimensions_and_alpha() {
        let fonts = OverlayFonts::none();
        let stats = SystemStats {
            cpu_usage_pct: 42.0,
            ram_used_gb: 8.0,
            ram_total_gb: 16.0,
            ram_pct: 50.0,
            gpu_usage_pct: Some(25.0),
            disk_used_gb: 100.0,
            disk_total_gb: 500.0,
            disk_pct: 20.0,
            net_down_kbps: 120.0,
            net_up_kbps: 30.0,
            uptime_secs: 7200,
            battery_pct: Some(90),
            on_battery: Some(false),
            ..Default::default()
        };

        for kind in DesktopWidgetKind::ALL {
            let mut cfg = DesktopWidgetConfig::new(kind);
            cfg.enabled = true;
            for preset in WidgetThemePreset::ALL {
                let buf = render_widget_buffer_themed(&cfg, &stats, &fonts, preset, false, None);
                // Scene packs (top boxes, docks...) can be narrower than 180 px.
                let min_w = if kind.eww_pack_id().is_some() {
                    64
                } else {
                    180
                };
                assert!(buf.width >= min_w, "{:?} width {}", kind, buf.width);
                assert!(buf.height >= 64);
                assert_eq!(
                    buf.data.len(),
                    (buf.width as usize) * (buf.height as usize) * 4
                );
            }
            let buf = render_widget_buffer(&cfg, &stats, &fonts);
            let cx = (buf.width / 2) as usize;
            let cy = (buf.height / 2) as usize;
            let alpha = buf.data[(cy * buf.width as usize + cx) * 4 + 3];
            assert!(
                alpha > 100
                    || matches!(
                        kind,
                        DesktopWidgetKind::AudioVisualizer
                            | DesktopWidgetKind::TokyoSystray
                            | DesktopWidgetKind::TokyoDashboard
                            | DesktopWidgetKind::AxarvaSidebar
                            | DesktopWidgetKind::AdiNordDashboard
                    )
                    // Full-scene packs are sparse layouts (gaps between cards).
                    || kind.eww_pack_id().is_some(),
                "expected opaque-ish center alpha for {:?}",
                kind
            );
        }
    }

    #[test]
    fn analog_clock_renders_without_panic() {
        let fonts = OverlayFonts::none();
        let mut cfg = DesktopWidgetConfig::new(DesktopWidgetKind::Clock);
        cfg.analog_clock = true;
        cfg.scale = 1.25;
        let buf = render_widget_buffer(&cfg, &SystemStats::default(), &fonts);
        assert!(buf.width > 250);
        assert!(buf.height > 250);
    }

    #[cfg(windows)]
    #[test]
    fn overlay_windows_have_expected_styles_and_visibility() {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowLongPtrW, IsWindowVisible, GWL_EXSTYLE, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
        };

        let mut mgr = WidgetOverlayManager::new();
        let mut settings = WidgetOverlaySettings::default();
        mgr.sync(&settings, &SystemStats::default());

        assert_eq!(mgr.window_count(), 2);
        for kind in [DesktopWidgetKind::Clock, DesktopWidgetKind::SystemMonitor] {
            let hwnd = mgr.window_hwnd(kind).expect("overlay window created");
            unsafe {
                assert!(
                    IsWindowVisible(hwnd).as_bool(),
                    "expected {:?} overlay window to be visible",
                    kind
                );
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
                let required = (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0;
                assert_eq!(ex & required, required);
                assert_eq!(ex & WS_EX_TRANSPARENT.0, 0);
            }
        }

        if let Some(clock) = settings.get_mut(DesktopWidgetKind::Clock) {
            clock.locked = true;
        }
        mgr.sync(&settings, &SystemStats::default());
        let clock_hwnd = mgr
            .window_hwnd(DesktopWidgetKind::Clock)
            .expect("clock window");
        unsafe {
            let ex = GetWindowLongPtrW(clock_hwnd, GWL_EXSTYLE) as u32;
            assert_ne!(ex & WS_EX_TRANSPARENT.0, 0);
        }

        mgr.destroy_all();
    }

    /// Prints the static RAM of every built-in scene (`cargo test -p wallpaper-windows
    /// --lib -- scene_ram_report --ignored --nocapture`).
    #[test]
    #[ignore]
    fn scene_ram_report() {
        let fonts = OverlayFonts::load_system();
        let stats = SystemStats {
            cpu_usage_pct: 37.0,
            ram_pct: 62.0,
            disk_pct: 54.0,
            gpu_usage_pct: Some(18.0),
            volume_pct: Some(72),
            battery_pct: Some(85),
            net_down_kbps: 2400.0,
            net_up_kbps: 180.0,
            ..Default::default()
        };
        let wall = [
            r"D:\work\scenes_wallpaper.jpg",
            r"D:\work\scenes_wallpaper.png",
        ]
        .iter()
        .map(std::path::Path::new)
        .find(|p| p.exists())
        .and_then(|p| image::open(p).ok())
        .map(|w| w.resize_exact(1920, 1080, image::imageops::FilterType::Triangle));
        println!("scene,widgets,widget_kb,backdrop_kb,total_mb");
        for sc in wallpaper_core::scenes::builtin_scenes() {
            let (_buf, m) =
                render_scene_preview(&sc, (1920, 1080), &stats, &fonts, wall.as_ref(), None, 320);
            println!(
                "{},{},{},{},{:.1}",
                sc.id,
                m.widgets,
                m.widget_bytes / 1024,
                m.backdrop_bytes / 1024,
                m.total_bytes() as f64 / 1048576.0
            );
        }
    }

    #[test]
    fn dump_eww_exact_previews_when_requested() {
        if std::env::var_os("DUMP_EWW_PREVIEWS").is_none() {
            return;
        }
        let fonts = OverlayFonts::load_system();
        let stats = SystemStats {
            cpu_usage_pct: 23.0,
            ram_pct: 48.0,
            disk_pct: 39.0,
            volume_pct: Some(72),
            brightness_pct: Some(80),
            battery_pct: Some(85),
            ..Default::default()
        };
        let out_dir = std::path::PathBuf::from(
            r"C:\Users\hakim\.gemini\antigravity\brain\02ba55dc-3345-47fd-8af5-f81c79f25ce4\scratch",
        );
        for (kind, name, backdrop) in [
            (
                DesktopWidgetKind::TokyoSystray,
                "preview_tokyo_systray.png",
                WidgetBackdrop::Acrylic,
            ),
            (
                DesktopWidgetKind::AxarvaSliders,
                "preview_axarva_sliders.png",
                WidgetBackdrop::Acrylic,
            ),
            (
                DesktopWidgetKind::TokyoDashboard,
                "preview_tokyo_dashboard.png",
                WidgetBackdrop::Acrylic,
            ),
            (
                DesktopWidgetKind::AxarvaSidebar,
                "preview_axarva_sidebar.png",
                WidgetBackdrop::Acrylic,
            ),
            (
                DesktopWidgetKind::AdiNordDashboard,
                "preview_adi_nord_dashboard.png",
                WidgetBackdrop::Acrylic,
            ),
            (
                DesktopWidgetKind::SystemMonitor,
                "preview_studio_sysmon_acrylic.png",
                WidgetBackdrop::Acrylic,
            ),
            (
                DesktopWidgetKind::SystemMonitor,
                "preview_studio_sysmon_mica.png",
                WidgetBackdrop::Mica,
            ),
            (
                DesktopWidgetKind::MediaPlayer,
                "preview_studio_media.png",
                WidgetBackdrop::Acrylic,
            ),
            (
                DesktopWidgetKind::QuickActions,
                "preview_studio_quick_actions.png",
                WidgetBackdrop::Acrylic,
            ),
            (
                DesktopWidgetKind::CircularRings,
                "preview_studio_rings.png",
                WidgetBackdrop::Mica,
            ),
        ] {
            let mut cfg = DesktopWidgetConfig::new(kind);
            cfg.enabled = true;
            cfg.locked = true;
            let buf = render_widget_buffer_studio(
                &cfg,
                &stats,
                &fonts,
                WidgetThemePreset::FrostedGlass,
                false,
                backdrop,
                Some([122, 162, 247]),
                backdrop == WidgetBackdrop::Mica,
                None,
            );
            let mut rgba = Vec::with_capacity(buf.data.len());
            for px in buf.data.as_chunks::<4>().0 {
                rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
            let img = image::RgbaImage::from_raw(buf.width, buf.height, rgba).expect("rgba");
            img.save(out_dir.join(name)).expect("save png");
        }

        // ---- Wallpaper-sampled scenes (v2): new kinds + full-scene composites.
        let wall_path = [
            r"D:\work\scenes_wallpaper.jpg",
            r"D:\work\scenes_wallpaper.png",
            r"D:\work\tokyo\TokyoNight.png",
        ]
        .iter()
        .map(std::path::Path::new)
        .find(|p| p.exists());
        let Some(wall) = wall_path.and_then(|p| image::open(p).ok()) else {
            return;
        };
        let wall = wall.resize_exact(1920, 1080, image::imageops::FilterType::Lanczos3);
        set_widget_backdrop(
            BackdropStyle::Dark,
            0x5ce7e,
            Some(wallpaper_core::backdrop::BackdropTexture::from_image(
                &wall,
                wallpaper_core::backdrop::BackdropSettings::DARK,
            )),
        );
        set_widget_backdrop(
            BackdropStyle::Acrylic,
            0x5ce7e,
            Some(wallpaper_core::backdrop::BackdropTexture::from_image(
                &wall,
                wallpaper_core::backdrop::BackdropSettings::ACRYLIC,
            )),
        );
        let stats = SystemStats {
            cpu_usage_pct: 37.0,
            ram_pct: 62.0,
            disk_pct: 54.0,
            gpu_usage_pct: Some(18.0),
            volume_pct: Some(72),
            battery_pct: Some(85),
            net_down_kbps: 2400.0,
            net_up_kbps: 180.0,
            ..Default::default()
        };
        let pack_kinds = [
            DesktopWidgetKind::TokyoRail,
            DesktopWidgetKind::TokyoTopBox,
            DesktopWidgetKind::AxarvaTopBar,
            DesktopWidgetKind::AxarvaCenter,
            DesktopWidgetKind::AxarvaDock,
            DesktopWidgetKind::StudioGlass,
            DesktopWidgetKind::NoctaliaBar,
            DesktopWidgetKind::MaterialDash,
            DesktopWidgetKind::AtriumGlass,
            DesktopWidgetKind::YasbIslands,
        ];
        let album_art: Option<(u32, u32, Vec<u8>)> = None;
        for kind in pack_kinds {
            let mut cfg = DesktopWidgetConfig::new(kind);
            cfg.enabled = true;
            cfg.locked = true;
            cfg.x = 0;
            cfg.y = 0;
            let (buf, _hits) = render_widget_pack_assets(&cfg, &stats, &fonts, album_art.as_ref());
            save_bgra(
                &buf,
                &out_dir.join(format!("preview_scene_{}.png", kind.id())),
            );
        }
        for scene in wallpaper_core::scenes::builtin_scenes() {
            let (w, h) = (1920u32, 1080u32);
            let mut canvas = PixelBuffer::new(w, h);
            let src = wall.to_rgba8();
            for (i, px) in src.pixels().enumerate() {
                let x = (i as u32 % w) as i32;
                let y = (i as u32 / w) as i32;
                canvas.blend_pixel(x, y, px[0], px[1], px[2], 255);
            }
            for p in wallpaper_core::scenes::resolve_scene(&scene, w, h) {
                let mut cfg = DesktopWidgetConfig::new(p.kind);
                cfg.enabled = true;
                cfg.locked = true;
                cfg.x = p.x;
                cfg.y = p.y;
                cfg.scale = p.scale;
                let buf = if p.kind.eww_pack_id().is_some() {
                    render_widget_pack_assets(&cfg, &stats, &fonts, album_art.as_ref()).0
                } else {
                    render_widget_buffer_studio(
                        &cfg,
                        &stats,
                        &fonts,
                        scene.preset,
                        scene.light_mode,
                        scene.backdrop,
                        None,
                        false,
                        album_art.as_ref(),
                    )
                };
                for sy in 0..buf.height as i32 {
                    for sx in 0..buf.width as i32 {
                        let s_idx = ((sy as usize) * buf.width as usize + sx as usize) * 4;
                        let b = buf.data[s_idx];
                        let g = buf.data[s_idx + 1];
                        let r = buf.data[s_idx + 2];
                        let a = buf.data[s_idx + 3];
                        if a == 0 {
                            continue;
                        }
                        canvas.blend_pixel(p.x + sx, p.y + sy, r, g, b, a);
                    }
                }
            }
            save_bgra(
                &canvas,
                &out_dir.join(format!("scene_full_{}.png", scene.id)),
            );
        }
    }

    fn save_bgra(buf: &PixelBuffer, path: &std::path::Path) {
        let mut rgba = Vec::with_capacity(buf.data.len());
        for px in buf.data.as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
        let img = image::RgbaImage::from_raw(buf.width, buf.height, rgba).expect("rgba");
        img.save(path).expect("save png");
    }
}
