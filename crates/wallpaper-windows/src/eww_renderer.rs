//! Pure-Rust recursive flex-layout & CSS-style renderer for [`EwwPack`] dashboards.
//!
//! Renders full multi-panel dashboards (`tokyo_dashboard`, `axarva_sidebar`,
//! `adi_nord_dashboard`) and any user-edited layout JSON from
//! `%LOCALAPPDATA%\RustWallpaper\custom_widgets\` directly into a premultiplied BGRA
//! [`PixelBuffer`] using `ab_glyph` — **zero WebView2/GTK3/Electron overhead**.

use ab_glyph::{Font, FontArc, ScaleFont};
use wallpaper_core::eww_layout::{resolve_eww_metric, resolve_eww_text, EwwNode, EwwPack, EwwStyle};
use wallpaper_core::telemetry::SystemStats;

use crate::widget_overlay::{draw_text, OverlayFonts, PixelBuffer};

/// Parses `#RGB`, `#RRGGBB`, or `#RRGGBBAA` into `[r, g, b, a]`.
pub fn parse_css_rgba(hex: &str, default: [u8; 4]) -> [u8; 4] {
    let s = hex.trim().trim_start_matches('#');
    match s.len() {
        6 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok();
            let g = u8::from_str_radix(&s[2..4], 16).ok();
            let b = u8::from_str_radix(&s[4..6], 16).ok();
            match (r, g, b) {
                (Some(r), Some(g), Some(b)) => [r, g, b, 255],
                _ => default,
            }
        }
        8 => {
            let r = u8::from_str_radix(&s[0..2], 16).ok();
            let g = u8::from_str_radix(&s[2..4], 16).ok();
            let b = u8::from_str_radix(&s[4..6], 16).ok();
            let a = u8::from_str_radix(&s[6..8], 16).ok();
            match (r, g, b, a) {
                (Some(r), Some(g), Some(b), Some(a)) => [r, g, b, a],
                _ => default,
            }
        }
        _ => default,
    }
}

fn measure_text_w(font: Option<&FontArc>, text: &str, size_px: f32) -> f32 {
    let Some(font) = font else {
        return text.chars().count() as f32 * size_px * 0.56;
    };
    let scaled = font.as_scaled(ab_glyph::PxScale::from(size_px));
    let mut w = 0.0f32;
    let mut prev = None;
    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        if let Some(p) = prev {
            w += scaled.kern(p, gid);
        }
        w += scaled.h_advance(gid);
        prev = Some(gid);
    }
    w
}

fn fill_leaf_rect(buf: &mut PixelBuffer, x: f32, y: f32, w: f32, h: f32, big_r: f32, rgba: [u8; 4]) {
    let small_r = 4.0f32.min(w * 0.1).min(h * 0.1);
    let br = big_r.min(w * 0.45).min(h * 0.45);
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let x1 = (x + w).ceil() as i32;
    let y1 = (y + h).ceil() as i32;
    for py in y0..y1 {
        for px in x0..x1 {
            let lx = (px as f32 + 0.5) - x;
            let ly = (py as f32 + 0.5) - y;
            let inside = if lx < br && ly < br {
                (lx - br).hypot(ly - br) <= br
            } else if lx > w - br && ly > h - br {
                (lx - (w - br)).hypot(ly - (h - br)) <= br
            } else if lx > w - small_r && ly < small_r {
                (lx - (w - small_r)).hypot(ly - small_r) <= small_r
            } else if lx < small_r && ly > h - small_r {
                (lx - small_r).hypot(ly - (h - small_r)) <= small_r
            } else {
                lx >= 0.0 && lx <= w && ly >= 0.0 && ly <= h
            };
            if inside {
                buf.blend_pixel(px, py, rgba[0], rgba[1], rgba[2], rgba[3]);
            }
        }
    }
}

fn apply_alpha(mut c: [u8; 4], opacity: f32) -> [u8; 4] {
    c[3] = ((c[3] as f32) * opacity.clamp(0.15, 1.0)).round() as u8;
    c
}

fn paint_box_chrome(buf: &mut PixelBuffer, x: f32, y: f32, w: f32, h: f32, st: &EwwStyle, op: f32) {
    let radius = st.border_radius.unwrap_or(0.0).max(0.0);
    if let Some(bg_hex) = st.background.as_deref() {
        let bg = apply_alpha(parse_css_rgba(bg_hex, [0, 0, 0, 0]), op);
        if bg[3] > 0 {
            if st.leaf_corners {
                fill_leaf_rect(buf, x, y, w, h, radius.max(16.0), bg);
            } else {
                buf.fill_rounded_rect(x, y, w, h, radius, bg);
            }
        }
    }
    let bw = st.border_width.unwrap_or(0.0);
    if bw > 0.05 && !st.leaf_corners {
        let bc = st
            .border_color
            .as_deref()
            .map(|h| parse_css_rgba(h, [255, 255, 255, 80]))
            .unwrap_or([255, 255, 255, 80]);
        buf.stroke_rounded_rect(x, y, w, h, radius, bw, apply_alpha(bc, op));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ring_simple(
    buf: &mut PixelBuffer,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    progress: f32,
    track: [u8; 4],
    fill: [u8; 4],
) {
    buf.draw_circle_outline(cx, cy, radius, thickness, track);
    let steps = (progress.clamp(0.0, 1.0) * 90.0).round() as usize;
    if steps < 2 {
        return;
    }
    let mut px = cx;
    let mut py = cy - radius;
    for i in 1..=steps {
        let t = (i as f32 / 90.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let nx = cx + t.cos() * radius;
        let ny = cy + t.sin() * radius;
        buf.draw_line(px, py, nx, ny, thickness, fill);
        px = nx;
        py = ny;
    }
}

fn intrinsic_size(node: &EwwNode) -> (Option<f32>, Option<f32>) {
    match node {
        EwwNode::Row { style, .. }
        | EwwNode::Column { style, .. }
        | EwwNode::Bar { style, .. }
        | EwwNode::Ring { style, .. }
        | EwwNode::Badge { style, .. } => (style.width, style.height),
        EwwNode::Label { style, .. } => (
            style.width,
            style
                .height
                .or_else(|| Some((style.font_size.unwrap_or(12.0) * 1.32).ceil())),
        ),
        EwwNode::Spacer { size } => (*size, *size),
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_node(
    buf: &mut PixelBuffer,
    node: &EwwNode,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    opacity: f32,
    stats: &SystemStats,
    fonts: &OverlayFonts,
) {
    if w <= 1.0 || h <= 1.0 {
        return;
    }
    match node {
        EwwNode::Row { style, children } => {
            paint_box_chrome(buf, x, y, w, h, style, opacity);
            let pad = style.padding.unwrap_or(0.0) * scale;
            let gap = style.spacing.unwrap_or(0.0) * scale;
            let inner_x = x + pad;
            let inner_y = y + pad;
            let inner_w = (w - pad * 2.0).max(0.0);
            let inner_h = (h - pad * 2.0).max(0.0);
            if children.is_empty() {
                return;
            }
            let mut fixed_sum = 0.0f32;
            let mut flex_count = 0usize;
            for c in children {
                if let Some(cw) = intrinsic_size(c).0 {
                    fixed_sum += cw * scale;
                } else {
                    flex_count += 1;
                }
            }
            let total_gap = gap * (children.len().saturating_sub(1) as f32);
            let rem_w = (inner_w - fixed_sum - total_gap).max(0.0);
            let flex_w = if flex_count > 0 {
                rem_w / flex_count as f32
            } else {
                0.0
            };
            let mut cx = inner_x;
            for c in children {
                let cw = intrinsic_size(c).0.map(|v| v * scale).unwrap_or(flex_w);
                paint_node(buf, c, cx, inner_y, cw, inner_h, scale, opacity, stats, fonts);
                cx += cw + gap;
            }
        }
        EwwNode::Column { style, children } => {
            paint_box_chrome(buf, x, y, w, h, style, opacity);
            let pad = style.padding.unwrap_or(0.0) * scale;
            let gap = style.spacing.unwrap_or(0.0) * scale;
            let inner_x = x + pad;
            let inner_y = y + pad;
            let inner_w = (w - pad * 2.0).max(0.0);
            let inner_h = (h - pad * 2.0).max(0.0);
            if children.is_empty() {
                return;
            }
            let mut fixed_sum = 0.0f32;
            let mut flex_count = 0usize;
            for c in children {
                if let Some(ch) = intrinsic_size(c).1 {
                    fixed_sum += ch * scale;
                } else {
                    flex_count += 1;
                }
            }
            let total_gap = gap * (children.len().saturating_sub(1) as f32);
            let rem_h = (inner_h - fixed_sum - total_gap).max(0.0);
            let flex_h = if flex_count > 0 {
                rem_h / flex_count as f32
            } else {
                0.0
            };
            let mut cy = inner_y;
            for c in children {
                let ch = intrinsic_size(c).1.map(|v| v * scale).unwrap_or(flex_h);
                paint_node(buf, c, inner_x, cy, inner_w, ch, scale, opacity, stats, fonts);
                cy += ch + gap;
            }
        }
        EwwNode::Label { text, style } => {
            paint_box_chrome(buf, x, y, w, h, style, opacity);
            let resolved = resolve_eww_text(text, stats);
            let fsize = style.font_size.unwrap_or(12.0) * scale;
            let is_bold = style.bold.unwrap_or(false);
            let font = if is_bold {
                fonts.bold.as_ref().or(fonts.regular.as_ref())
            } else {
                fonts.regular.as_ref()
            };
            let color = style
                .color
                .as_deref()
                .map(|c| parse_css_rgba(c, [240, 244, 248, 255]))
                .unwrap_or([240, 244, 248, 255]);
            let tw = measure_text_w(font, &resolved, fsize);
            let tx = match style.align.as_deref() {
                Some("center") => x + (w - tw) * 0.5,
                Some("right") => x + w - tw,
                _ => x,
            };
            let ty = y + (h - fsize * 1.15).max(0.0) * 0.5;
            draw_text(buf, font, &resolved, tx, ty, fsize, apply_alpha(color, opacity));
        }
        EwwNode::Badge { text, style } => {
            paint_box_chrome(buf, x, y, w, h, style, opacity);
            let resolved = resolve_eww_text(text, stats);
            let fsize = style.font_size.unwrap_or(11.0) * scale;
            let font = if style.bold.unwrap_or(true) {
                fonts.bold.as_ref().or(fonts.regular.as_ref())
            } else {
                fonts.regular.as_ref()
            };
            let color = style
                .color
                .as_deref()
                .map(|c| parse_css_rgba(c, [240, 244, 248, 255]))
                .unwrap_or([240, 244, 248, 255]);
            let tw = measure_text_w(font, &resolved, fsize);
            let tx = x + (w - tw) * 0.5;
            let ty = y + (h - fsize * 1.12).max(0.0) * 0.5;
            draw_text(buf, font, &resolved, tx, ty, fsize, apply_alpha(color, opacity));
        }
        EwwNode::Bar { metric, style } => {
            let pct = resolve_eww_metric(metric, stats);
            let radius = style.border_radius.unwrap_or(h * 0.5).max(0.0) * scale;
            let track = style
                .track_color
                .as_deref()
                .map(|c| parse_css_rgba(c, [64, 64, 68, 230]))
                .unwrap_or([64, 64, 68, 230]);
            let fill = style
                .color
                .as_deref()
                .map(|c| parse_css_rgba(c, [122, 162, 247, 255]))
                .unwrap_or([122, 162, 247, 255]);
            buf.fill_rounded_rect(x, y, w, h, radius, apply_alpha(track, opacity));
            let fw = (w * pct).max(if pct > 0.01 { radius.max(2.0) } else { 0.0 }).min(w);
            if fw > 0.5 {
                buf.fill_rounded_rect(x, y, fw, h, radius, apply_alpha(fill, opacity));
            }
            let bw = style.border_width.unwrap_or(0.0) * scale;
            if bw > 0.05 {
                let bc = style
                    .border_color
                    .as_deref()
                    .map(|c| parse_css_rgba(c, [240, 244, 248, 200]))
                    .unwrap_or([240, 244, 248, 200]);
                buf.stroke_rounded_rect(x, y, w, h, radius, bw, apply_alpha(bc, opacity));
            }
        }
        EwwNode::Ring {
            metric,
            label,
            thickness,
            style,
        } => {
            paint_box_chrome(buf, x, y, w, h, style, opacity);
            let pct = resolve_eww_metric(metric, stats);
            let track = style
                .track_color
                .as_deref()
                .map(|c| parse_css_rgba(c, [30, 32, 46, 255]))
                .unwrap_or([30, 32, 46, 255]);
            let fill = style
                .color
                .as_deref()
                .map(|c| parse_css_rgba(c, [122, 162, 247, 255]))
                .unwrap_or([122, 162, 247, 255]);
            let cx = x + w * 0.5;
            let cy = y + h * 0.5;
            let t = (*thickness * scale).max(2.0);
            let r = (w.min(h) * 0.36 - t * 0.25).max(8.0);
            draw_ring_simple(
                buf,
                cx,
                cy,
                r,
                t,
                pct,
                apply_alpha(track, opacity),
                apply_alpha(fill, opacity),
            );
            if !label.trim().is_empty() {
                let resolved = resolve_eww_text(label, stats);
                let fsize = style.font_size.unwrap_or(10.0) * scale;
                let font = fonts.bold.as_ref().or(fonts.regular.as_ref());
                let tw = measure_text_w(font, &resolved, fsize);
                draw_text(
                    buf,
                    font,
                    &resolved,
                    cx - tw * 0.5,
                    cy - fsize * 0.55,
                    fsize,
                    apply_alpha([235, 240, 248, 255], opacity),
                );
            }
        }
        EwwNode::Spacer { .. } => {}
    }
}

/// Renders an [`EwwPack`] into a premultiplied BGRA [`PixelBuffer`].
pub fn render_eww_pack(
    pack: &EwwPack,
    stats: &SystemStats,
    fonts: &OverlayFonts,
    scale: f32,
    opacity: f32,
) -> PixelBuffer {
    let s = scale.clamp(0.4, 2.5);
    let w = (pack.width as f32 * s).round().max(64.0) as u32;
    let h = (pack.height as f32 * s).round().max(64.0) as u32;
    let mut buf = PixelBuffer::new(w, h);
    paint_node(
        &mut buf,
        &pack.root,
        0.0,
        0.0,
        w as f32,
        h as f32,
        s,
        opacity,
        stats,
        fonts,
    );
    buf
}

#[cfg(test)]
mod tests {
    use super::*;
    use wallpaper_core::eww_layout::{
        builtin_adi_nord_dashboard, builtin_axarva_sidebar, builtin_tokyo_dashboard,
    };

    #[test]
    fn renders_all_three_full_dashboards() {
        let fonts = OverlayFonts {
            regular: None,
            bold: None,
        };
        let stats = SystemStats {
            cpu_usage_pct: 32.0,
            ram_pct: 58.0,
            ram_used_gb: 9.3,
            disk_pct: 44.0,
            disk_total_gb: 512.0,
            disk_used_gb: 225.0,
            volume_pct: Some(72),
            brightness_pct: Some(80),
            battery_pct: Some(88),
            uptime_secs: 4 * 3600 + 18 * 60,
            ..Default::default()
        };
        for pack in [
            builtin_tokyo_dashboard(),
            builtin_axarva_sidebar(),
            builtin_adi_nord_dashboard(),
        ] {
            let buf = render_eww_pack(&pack, &stats, &fonts, 1.0, 1.0);
            assert_eq!(buf.width, pack.width);
            assert_eq!(buf.height, pack.height);
            assert!(buf.data.iter().any(|&b| b > 0), "{} rendered blank", pack.id);
        }
    }
}
