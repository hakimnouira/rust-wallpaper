//! Rainmeter-style native transparent floating desktop widget overlays.
//!
//! Renders crisp glassmorphic dark cards into 32-bit premultiplied ARGB DIBs
//! using pure-Rust rasterization + `ab_glyph` (`segoeui.ttf` / `segoeuib.ttf`)
//! and presents them via `UpdateLayeredWindow` at `HWND_BOTTOM`.

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use std::collections::HashMap;
use wallpaper_core::telemetry::SystemStats;
use wallpaper_core::widgets::{DesktopWidgetConfig, DesktopWidgetKind, WidgetOverlaySettings};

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

fn draw_text(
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

fn scale_alpha(a: u8, opacity: f32) -> u8 {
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
    let s = cfg.scale.clamp(0.6, 2.0);
    let op = cfg.opacity.clamp(0.2, 1.0);
    let [ar, ag, ab] = parse_hex_rgb(&cfg.accent_hex);

    let (base_w, base_h) = match cfg.kind {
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
    };

    let width = (base_w * s).round().max(64.0) as u32;
    let height = (base_h * s).round().max(64.0) as u32;
    let mut buf = PixelBuffer::new(width, height);

    let bg = [11, 16, 28, scale_alpha(208, op)];
    let border = [ar, ag, ab, scale_alpha(96, op)];
    let title_col = [ar, ag, ab, scale_alpha(235, op)];
    let text_col = [248, 250, 252, scale_alpha(250, op)];
    let muted_col = [148, 163, 184, scale_alpha(220, op)];
    let accent = [ar, ag, ab, scale_alpha(235, op)];

    let pad = 16.0 * s;
    let radius = 16.0 * s;
    buf.fill_rounded_rect(
        1.0,
        1.0,
        width as f32 - 2.0,
        height as f32 - 2.0,
        radius,
        bg,
    );
    buf.stroke_rounded_rect(
        1.0,
        1.0,
        width as f32 - 2.0,
        height as f32 - 2.0,
        radius,
        (1.2 * s).max(1.0),
        border,
    );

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

            let cpu_line = format!("CPU  {:.0}%", stats.cpu_usage_pct);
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
    }

    buf
}

#[cfg(windows)]
mod platform {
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
    use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindowLongPtrW,
        GetWindowRect, LoadCursorW, PeekMessageW, RegisterClassExW, SendMessageW,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, UpdateLayeredWindow,
        CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, GWL_EXSTYLE, HTCAPTION, HWND_BOTTOM, IDC_ARROW, MSG,
        PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
        WM_EXITSIZEMOVE, WM_LBUTTONDOWN, WM_NCDESTROY, WM_NCLBUTTONDOWN, WNDCLASSEXW,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
    };

    static REGISTER_CLASS: Once = Once::new();
    const CLASS_NAME: windows::core::PCWSTR = w!("RustWallpaperWidgetOverlay");

    struct WindowUserData {
        kind: DesktopWidgetKind,
        locked: bool,
        moved_queue: Arc<Mutex<Vec<(DesktopWidgetKind, i32, i32)>>>,
    }

    struct OverlayWindow {
        hwnd: HWND,
        user_data_ptr: *mut WindowUserData,
        last_x: i32,
        last_y: i32,
        last_locked: bool,
    }

    pub struct WidgetOverlayManager {
        windows: HashMap<DesktopWidgetKind, OverlayWindow>,
        moved_queue: Arc<Mutex<Vec<(DesktopWidgetKind, i32, i32)>>>,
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
                fonts: OverlayFonts::load_system(),
            }
        }

        pub fn sync(&mut self, settings: &WidgetOverlaySettings, stats: &SystemStats) {
            let mut active_kinds = Vec::new();
            for cfg in &settings.widgets {
                if !cfg.enabled {
                    continue;
                }
                active_kinds.push(cfg.kind);

                if !self.windows.contains_key(&cfg.kind) {
                    if let Some(win) = create_overlay_window(cfg, Arc::clone(&self.moved_queue)) {
                        self.windows.insert(cfg.kind, win);
                    }
                }

                if let Some(win) = self.windows.get_mut(&cfg.kind) {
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

                    let buf = render_widget_buffer(cfg, stats, &self.fonts);
                    present_layered_buffer(win.hwnd, cfg.x, cfg.y, &buf);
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
        moved_queue: Arc<Mutex<Vec<(DesktopWidgetKind, i32, i32)>>>,
    ) -> Option<OverlayWindow> {
        unsafe {
            let hinstance = GetModuleHandleW(None).ok()?;
            let mut ex_style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            if cfg.locked {
                ex_style |= WS_EX_TRANSPARENT;
            }
            let user_data = Box::new(WindowUserData {
                kind: cfg.kind,
                locked: cfg.locked,
                moved_queue,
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

    fn present_layered_buffer(hwnd: HWND, x: i32, y: i32, buf: &PixelBuffer) {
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
            WM_EXITSIZEMOVE => {
                if !ptr.is_null() {
                    let mut rect = RECT::default();
                    if GetWindowRect(hwnd, &mut rect).is_ok() {
                        if let Ok(mut queue) = (*ptr).moved_queue.lock() {
                            queue.push(((*ptr).kind, rect.left, rect.top));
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
            WM_NCDESTROY => {
                if !ptr.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(ptr));
                }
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

        pub fn pump_messages(&mut self) {}

        pub fn take_moved_positions(&mut self) -> Vec<(DesktopWidgetKind, i32, i32)> {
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
            let buf = render_widget_buffer(&cfg, &stats, &fonts);
            assert!(buf.width >= 200);
            assert!(buf.height >= 120);
            assert_eq!(
                buf.data.len(),
                (buf.width as usize) * (buf.height as usize) * 4
            );
            // Center pixel must be non-transparent (glassmorphic background).
            let cx = (buf.width / 2) as usize;
            let cy = (buf.height / 2) as usize;
            let alpha = buf.data[(cy * buf.width as usize + cx) * 4 + 3];
            assert!(
                alpha > 100,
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
