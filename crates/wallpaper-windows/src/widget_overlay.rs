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
    DesktopWidgetConfig, DesktopWidgetKind, WidgetOverlaySettings, WidgetThemePreset,
};

#[derive(Debug, Clone, Copy, PartialEq)]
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
        self.fill_rounded_rect(x, y, w, h, h * 0.5, [148, 163, 184, track_a]);
        let clamped = (pct / 100.0).clamp(0.0, 1.0);
        let fill_w = (w * clamped).max(if clamped > 0.01 { h } else { 0.0 });
        if fill_w > 0.5 {
            self.fill_rounded_rect(x, y, fill_w, h, h * 0.5, accent);
        }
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
}

impl Default for OverlayFonts {
    fn default() -> Self {
        Self::load_system()
    }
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
        Self { regular, bold }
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
    buf.draw_circle_outline(cx, cy, radius, thickness, track_rgba);
    let steps = (progress.clamp(0.0, 1.0) * 90.0).round() as usize;
    if steps < 2 {
        return;
    }
    let mut prev_x = cx;
    let mut prev_y = cy - radius;
    for i in 1..=steps {
        let t = (i as f32 / 90.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let nx = cx + t.cos() * radius;
        let ny = cy + t.sin() * radius;
        buf.draw_line(prev_x, prev_y, nx, ny, thickness, fill_rgba);
        prev_x = nx;
        prev_y = ny;
    }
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

fn fill_triangle(
    buf: &mut PixelBuffer,
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    rgba: [u8; 4],
) {
    let min_x = p0.0.min(p1.0).min(p2.0).floor().max(0.0) as i32;
    let max_x = p0.0.max(p1.0).max(p2.0).ceil().min(buf.width as f32) as i32;
    let min_y = p0.1.min(p1.1).min(p2.1).floor().max(0.0) as i32;
    let max_y = p0.1.max(p1.1).max(p2.1).ceil().min(buf.height as f32) as i32;
    let edge = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| -> f32 {
        (c.0 - a.0) * (b.1 - a.1) - (c.1 - a.1) * (b.0 - a.0)
    };
    let area = edge(p0, p1, p2);
    if area.abs() < 0.001 {
        return;
    }
    let sign = area.signum();
    let len0 = (p2.0 - p1.0).hypot(p2.1 - p1.1).max(0.001);
    let len1 = (p0.0 - p2.0).hypot(p0.1 - p2.1).max(0.001);
    let len2 = (p1.0 - p0.0).hypot(p1.1 - p0.1).max(0.001);
    for py in min_y..max_y {
        for px in min_x..max_x {
            let pt = (px as f32 + 0.5, py as f32 + 0.5);
            let d0 = edge(p1, p2, pt) * sign / len0;
            let d1 = edge(p2, p0, pt) * sign / len1;
            let d2 = edge(p0, p1, pt) * sign / len2;
            if d0 >= -0.5 && d1 >= -0.5 && d2 >= -0.5 {
                let min_d = d0.min(d1).min(d2);
                let cov = (min_d + 0.5).clamp(0.0, 1.0);
                let a = ((rgba[3] as f32) * cov).round() as u8;
                buf.blend_pixel(px, py, rgba[0], rgba[1], rgba[2], a);
            }
        }
    }
}

fn draw_icon_play(buf: &mut PixelBuffer, cx: f32, cy: f32, size: f32, rgba: [u8; 4]) {
    let r = size * 0.45;
    fill_triangle(
        buf,
        (cx - r * 0.55, cy - r * 0.88),
        (cx - r * 0.55, cy + r * 0.88),
        (cx + r * 0.95, cy),
        rgba,
    );
}

fn draw_icon_pause(buf: &mut PixelBuffer, cx: f32, cy: f32, size: f32, rgba: [u8; 4]) {
    let bw = (size * 0.24).max(2.0);
    let bh = size * 0.78;
    let gap = size * 0.16;
    buf.fill_rounded_rect(cx - gap - bw, cy - bh * 0.5, bw, bh, 1.2, rgba);
    buf.fill_rounded_rect(cx + gap, cy - bh * 0.5, bw, bh, 1.2, rgba);
}

fn draw_icon_prev(buf: &mut PixelBuffer, cx: f32, cy: f32, size: f32, rgba: [u8; 4]) {
    let r = size * 0.42;
    let bar_w = (size * 0.15).max(1.8);
    buf.fill_rounded_rect(cx - r * 0.92, cy - r * 0.82, bar_w, r * 1.64, 1.0, rgba);
    fill_triangle(
        buf,
        (cx - r * 0.60, cy),
        (cx + r * 0.75, cy - r * 0.82),
        (cx + r * 0.75, cy + r * 0.82),
        rgba,
    );
}

fn draw_icon_next(buf: &mut PixelBuffer, cx: f32, cy: f32, size: f32, rgba: [u8; 4]) {
    let r = size * 0.42;
    let bar_w = (size * 0.15).max(1.8);
    fill_triangle(
        buf,
        (cx - r * 0.75, cy - r * 0.82),
        (cx - r * 0.75, cy + r * 0.82),
        (cx + r * 0.60, cy),
        rgba,
    );
    buf.fill_rounded_rect(
        cx + r * 0.92 - bar_w,
        cy - r * 0.82,
        bar_w,
        r * 1.64,
        1.0,
        rgba,
    );
}

fn draw_icon_music_note(buf: &mut PixelBuffer, cx: f32, cy: f32, size: f32, rgba: [u8; 4]) {
    let r = size * 0.16;
    fill_circle_px(buf, cx - size * 0.18, cy + size * 0.22, r, rgba);
    fill_circle_px(buf, cx + size * 0.20, cy + size * 0.14, r, rgba);
    let stem = (size * 0.08).max(2.0);
    buf.fill_rounded_rect(
        cx - size * 0.07,
        cy - size * 0.28,
        stem,
        size * 0.50,
        1.0,
        rgba,
    );
    buf.fill_rounded_rect(
        cx + size * 0.31,
        cy - size * 0.36,
        stem,
        size * 0.50,
        1.0,
        rgba,
    );
    buf.draw_line(
        cx - size * 0.05,
        cy - size * 0.28,
        cx + size * 0.36,
        cy - size * 0.36,
        (size * 0.13).max(2.5),
        rgba,
    );
}

fn draw_icon_check(buf: &mut PixelBuffer, cx: f32, cy: f32, size: f32, rgba: [u8; 4]) {
    let th = (size * 0.17).max(1.6);
    buf.draw_line(
        cx - size * 0.32,
        cy + size * 0.02,
        cx - size * 0.06,
        cy + size * 0.28,
        th,
        rgba,
    );
    buf.draw_line(
        cx - size * 0.06,
        cy + size * 0.28,
        cx + size * 0.34,
        cy - size * 0.26,
        th,
        rgba,
    );
}

fn format_mm_ss(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

pub fn widget_base_dimensions(cfg: &DesktopWidgetConfig) -> (f32, f32) {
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
    let s = cfg.scale.clamp(0.5, 2.5);
    let op = cfg.opacity.clamp(0.2, 1.0);
    let [ar, ag, ab] = parse_hex_rgb(&cfg.accent_hex);

    let (base_w, base_h) = widget_base_dimensions(cfg);

    let width = (base_w * s).round().max(64.0) as u32;
    let height = (base_h * s).round().max(64.0) as u32;
    let mut buf = PixelBuffer::new(width, height);

    let (bg, border, title_col, text_col, muted_col, track_col) = match (preset, light_mode) {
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
    let accent = [ar, ag, ab, scale_alpha(240, op)];

    let pad = 16.0 * s;
    let radius = if preset == WidgetThemePreset::NeonHud {
        12.0 * s
    } else {
        16.0 * s
    };
    buf.fill_rounded_rect(
        1.0,
        1.0,
        width as f32 - 2.0,
        height as f32 - 2.0,
        radius,
        bg,
    );
    if border[3] > 0 {
        buf.stroke_rounded_rect(
            1.0,
            1.0,
            width as f32 - 2.0,
            height as f32 - 2.0,
            radius,
            if preset == WidgetThemePreset::NeonHud {
                (1.8 * s).max(1.2)
            } else {
                (1.2 * s).max(1.0)
            },
            border,
        );
    } else {
        // Editorial Minimal: thin crisp left accent bar
        buf.fill_rounded_rect(
            4.0 * s,
            14.0 * s,
            3.0 * s,
            height as f32 - 28.0 * s,
            1.5 * s,
            accent,
        );
    }

    let regular = fonts.regular.as_ref();
    let bold = fonts.bold.as_ref().or(regular);

    match cfg.kind {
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
                (Some(pct), Some(true)) => format!("Battery {}% · Discharging", pct),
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
            let lock_hint = if cfg.locked {
                "Locked (click-through)"
            } else {
                "Drag to reposition"
            };
            draw_text(
                &mut buf,
                regular,
                lock_hint,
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

            // Subtle ambient glow from album dominant color on the left half
            let glow_col = [mr, mg, mb, scale_alpha(30, op)];
            fill_circle_px(&mut buf, 58.0 * s, height as f32 * 0.5, 68.0 * s, glow_col);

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
        SendMessageW, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
        UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, GWL_EXSTYLE, HTCAPTION,
        HWND_BOTTOM, IDC_ARROW, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
        SW_SHOWNOACTIVATE, ULW_ALPHA, WM_EXITSIZEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
        WM_MOUSEWHEEL, WM_NCDESTROY, WM_NCLBUTTONDOWN, WNDCLASSEXW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
    };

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
    }

    struct OverlayWindow {
        hwnd: HWND,
        user_data_ptr: *mut WindowUserData,
        last_x: i32,
        last_y: i32,
        last_locked: bool,
        last_render_key: Option<u64>,
    }

    /// Computes a cache key for widgets whose appearance only changes on config/theme/minute
    /// boundaries (e.g. Clock, QuickNotes, Greeting, MiniCalendar), skipping redundant bitmap
    /// rasterization and `UpdateLayeredWindow` uploads. Returns `None` for live-updating widgets.
    fn static_or_clock_render_key(
        cfg: &DesktopWidgetConfig,
        settings: &WidgetOverlaySettings,
    ) -> Option<u64> {
        use chrono::Timelike;
        use std::hash::{Hash, Hasher};
        let time_bucket: u64 = match cfg.kind {
            DesktopWidgetKind::Clock => {
                let now = chrono::Local::now();
                let secs = if cfg.analog_clock {
                    now.second() as u64
                } else {
                    0
                };
                ((now.year() as u64) << 24)
                    | ((now.ordinal() as u64) << 12)
                    | ((now.hour() as u64) << 7)
                    | ((now.minute() as u64) << 1)
                    ^ secs
            }
            DesktopWidgetKind::Greeting
            | DesktopWidgetKind::QuickNotes
            | DesktopWidgetKind::MiniCalendar => {
                let now = chrono::Local::now();
                ((now.year() as u64) << 16) | ((now.ordinal() as u64) << 6) | (now.hour() as u64)
            }
            _ => return None,
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        time_bucket.hash(&mut h);
        (settings.theme_preset as u8).hash(&mut h);
        settings.light_mode.hash(&mut h);
        if let Ok(json) = serde_json::to_vec(cfg) {
            json.hash(&mut h);
        }
        Some(h.finish())
    }

    pub struct WidgetOverlayManager {
        windows: HashMap<DesktopWidgetKind, OverlayWindow>,
        moved_queue: Arc<Mutex<Vec<(DesktopWidgetKind, i32, i32)>>>,
        resized_queue: Arc<Mutex<Vec<(DesktopWidgetKind, f32)>>>,
        interaction_queue: Arc<Mutex<Vec<WidgetInteraction>>>,
        fonts: OverlayFonts,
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
                let buf = render_widget_buffer_themed(
                    cfg,
                    stats,
                    &self.fonts,
                    settings.theme_preset,
                    settings.light_mode,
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
                        }
                    }
                    if win.last_locked != cfg.locked {
                        set_click_through(win.hwnd, cfg.locked);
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

                    let render_key = static_or_clock_render_key(cfg, settings);
                    if render_key.is_some() && win.last_render_key == render_key {
                        continue;
                    }
                    let art_opt = if cfg.kind == DesktopWidgetKind::MediaPlayer {
                        album_art
                    } else {
                        None
                    };
                    let buf = render_widget_buffer_themed(
                        cfg,
                        stats,
                        &self.fonts,
                        settings.theme_preset,
                        settings.light_mode,
                        art_opt,
                    );
                    present_layered_buffer(win.hwnd, cfg.x, cfg.y, &buf);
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
            if cfg.locked {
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

    unsafe extern "system" fn overlay_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowUserData;
        match msg {
            WM_LBUTTONDOWN => {
                if !ptr.is_null() && !(*ptr).locked {
                    let s = (*ptr).scale.clamp(0.5, 2.5);
                    let lx = (lparam.0 & 0xFFFF) as i16 as f32 / s;
                    let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / s;
                    // Bottom-right corner resize grip (22x22 logical area)
                    if lx >= (*ptr).base_w - 22.0 && ly >= (*ptr).base_h - 22.0 {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        (*ptr).resizing = true;
                        (*ptr).resize_start_x = pt.x;
                        (*ptr).resize_start_y = pt.y;
                        (*ptr).resize_start_scale = s;
                        let _ = SetCapture(hwnd);
                        return LRESULT(0);
                    }
                    let mut hit: Option<WidgetInteraction> = None;
                    match (*ptr).kind {
                        DesktopWidgetKind::MediaPlayer => {
                            if (*ptr).media_compact {
                                // Compact Pill (336x74): buttons centered at cy=37, cx=246, 280, 314
                                if (20.0..=54.0).contains(&ly) {
                                    if (230.0..=262.0).contains(&lx) {
                                        hit = Some(WidgetInteraction::MediaPrev);
                                    } else if (264.0..=298.0).contains(&lx) {
                                        hit = Some(WidgetInteraction::MediaPlayPause);
                                    } else if (300.0..=332.0).contains(&lx) {
                                        hit = Some(WidgetInteraction::MediaNext);
                                    }
                                }
                            } else {
                                // Expanded Card (388x152): buttons centered at cy=92, cx=140, 178, 216
                                if (74.0..=110.0).contains(&ly) {
                                    if (124.0..=156.0).contains(&lx) {
                                        hit = Some(WidgetInteraction::MediaPrev);
                                    } else if (160.0..=196.0).contains(&lx) {
                                        hit = Some(WidgetInteraction::MediaPlayPause);
                                    } else if (200.0..=232.0).contains(&lx) {
                                        hit = Some(WidgetInteraction::MediaNext);
                                    }
                                } else if (120.0..=142.0).contains(&ly)
                                    && (16.0..=372.0).contains(&lx)
                                {
                                    let pct = ((lx - 16.0) / 356.0).clamp(0.0, 1.0);
                                    hit = Some(WidgetInteraction::MediaSeekPct(pct));
                                }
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
                        DesktopWidgetKind::QuickNotes
                            if (12.0..=284.0).contains(&lx) && ly >= 40.0 =>
                        {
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
                        _ => {}
                    }
                    if let Some(act) = hit {
                        if let Ok(mut iq) = (*ptr).interaction_queue.lock() {
                            iq.push(act);
                        }
                        return LRESULT(0);
                    }
                    let _ = ReleaseCapture();
                    let _ = SendMessageW(
                        hwnd,
                        WM_NCLBUTTONDOWN,
                        WPARAM(HTCAPTION as usize),
                        LPARAM(0),
                    );
                    return LRESULT(0);
                }
            }
            WM_MOUSEMOVE => {
                if !ptr.is_null() && (*ptr).resizing {
                    let mut pt = POINT::default();
                    if GetCursorPos(&mut pt).is_ok() {
                        let dx = (pt.x - (*ptr).resize_start_x) as f32;
                        let dy = (pt.y - (*ptr).resize_start_y) as f32;
                        let delta_scale =
                            ((dx / (*ptr).base_w.max(80.0)) + (dy / (*ptr).base_h.max(80.0))) * 0.5;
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
            }
            WM_LBUTTONUP => {
                if !ptr.is_null() && (*ptr).resizing {
                    (*ptr).resizing = false;
                    let _ = ReleaseCapture();
                    return LRESULT(0);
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
        let fonts = OverlayFonts {
            regular: None,
            bold: None,
        };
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
                assert!(buf.width >= 180);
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
                alpha > 100 || kind == DesktopWidgetKind::AudioVisualizer,
                "expected opaque-ish center alpha for {:?}",
                kind
            );
        }
    }

    #[test]
    fn analog_clock_renders_without_panic() {
        let fonts = OverlayFonts {
            regular: None,
            bold: None,
        };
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
}
