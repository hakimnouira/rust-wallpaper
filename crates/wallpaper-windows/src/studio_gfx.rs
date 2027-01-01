//! Studio-grade vector graphics, `resvg` SVG icon rasterizer/cache, concentric 4px grid
//! helpers, wallpaper-aware adaptive contrast utilities, and Windows 11 DWM backdrop control.

use crate::widget_overlay::PixelBuffer;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use tiny_skia::{
    Color, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder, Pixmap,
    Point, SpreadMode, Stroke, Transform,
};
use wallpaper_core::widgets::WidgetBackdrop;

/// Formal 4px logical design grid unit (inspired by Atrium Desktop's 4-DIP grid).
pub const GRID_UNIT: f32 = 4.0;

/// Snaps a logical coordinate or spacing value to the nearest multiple of `4.0`.
#[inline]
pub fn snap_4(value: f32) -> f32 {
    (value / GRID_UNIT).round() * GRID_UNIT
}

/// Computes a concentric inner corner radius (`outer_r - padding`) so nested elements
/// visually hug their parent card contour without pinching or squaring off awkwardly.
#[inline]
pub fn concentric_radius(outer_r: f32, padding: f32) -> f32 {
    if outer_r <= 0.5 {
        0.0
    } else {
        (outer_r - padding).max(2.0)
    }
}

/// WCAG 2.1 linearized sRGB relative luminance in `[0.0, 1.0]`.
pub fn relative_luminance(rgb: [u8; 3]) -> f32 {
    fn channel(c: u8) -> f32 {
        let s = c as f32 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2])
}

/// Returns high-contrast foreground ink (`#0F172A` or `#F8FAFC`) for a given background RGB.
pub fn adaptive_ink_rgb(bg_rgb: [u8; 3]) -> [u8; 3] {
    if relative_luminance(bg_rgb) > 0.42 {
        [15, 23, 42]
    } else {
        [248, 250, 252]
    }
}

/// Linearly interpolates between two RGB colors (`t` clamped to `[0.0, 1.0]`).
#[inline]
pub fn blend_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    [
        (a[0] as f32 * inv + b[0] as f32 * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a[1] as f32 * inv + b[1] as f32 * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a[2] as f32 * inv + b[2] as f32 * t)
            .round()
            .clamp(0.0, 255.0) as u8,
    ]
}

/// Nudges a wallpaper-extracted accent color so it maintains strong contrast and vibrancy
/// on dark or light widget surfaces.
pub fn derive_auto_accent_rgb(wallpaper_accent: [u8; 3], dark_surface: bool) -> [u8; 3] {
    let lum = relative_luminance(wallpaper_accent);
    if dark_surface && lum < 0.24 {
        blend_rgb(wallpaper_accent, [248, 250, 252], 0.42)
    } else if !dark_surface && lum > 0.56 {
        blend_rgb(wallpaper_accent, [15, 23, 42], 0.46)
    } else {
        wallpaper_accent
    }
}

/// Converts an RGB triple to uppercase `#RRGGBB` hex string.
pub fn rgb_to_hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

#[inline]
fn rgba_to_skia_color(rgba: [u8; 4]) -> Color {
    Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3])
}

/// Public re-export of the skia blit used by other render modules.
pub(crate) fn blit_skia_pixmap_pub(buf: &mut PixelBuffer, pixmap: &Pixmap, dst_x: i32, dst_y: i32) {
    blit_skia_pixmap(buf, pixmap, dst_x, dst_y);
}

/// Composites a premultiplied-RGBA `tiny-skia` `Pixmap` onto our premultiplied-BGRA `PixelBuffer`
/// at integer offset `(dst_x, dst_y)` using Porter-Duff `source-over`.
fn blit_skia_pixmap(buf: &mut PixelBuffer, pixmap: &Pixmap, dst_x: i32, dst_y: i32) {
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let bw = buf.width as i32;
    let bh = buf.height as i32;
    let src = pixmap.data();

    for sy in 0..ph {
        let dy = dst_y + sy;
        if dy < 0 || dy >= bh {
            continue;
        }
        let row_src = (sy as usize) * (pw as usize) * 4;
        let row_dst = (dy as usize) * (bw as usize) * 4;
        for sx in 0..pw {
            let dx = dst_x + sx;
            if dx < 0 || dx >= bw {
                continue;
            }
            let si = row_src + (sx as usize) * 4;
            let sa_u8 = src[si + 3];
            if sa_u8 == 0 {
                continue;
            }
            let di = row_dst + (dx as usize) * 4;
            if sa_u8 == 255 {
                // Fast opaque copy (swap R<->B for BGRA)
                buf.data[di] = src[si + 2];
                buf.data[di + 1] = src[si + 1];
                buf.data[di + 2] = src[si];
                buf.data[di + 3] = 255;
            } else {
                // Premultiplied source-over: out = src + dst * (1 - src_a)
                let inv = 1.0 - (sa_u8 as f32 / 255.0);
                buf.data[di] = (src[si + 2] as f32 + buf.data[di] as f32 * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                buf.data[di + 1] = (src[si + 1] as f32 + buf.data[di + 1] as f32 * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                buf.data[di + 2] = (src[si] as f32 + buf.data[di + 2] as f32 * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                buf.data[di + 3] = (sa_u8 as f32 + buf.data[di + 3] as f32 * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Builds a smooth cubic-bezier rounded rectangle `Path` using the standard circular kappa.
pub fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    let mut pb = PathBuilder::new();
    if r <= 0.1 {
        pb.push_rect(tiny_skia::Rect::from_xywh(x, y, w, h)?);
        return pb.finish();
    }
    // 4/3 * (sqrt(2) - 1)
    let k = 0.552_284_8 * r;
    let right = x + w;
    let bottom = y + h;

    pb.move_to(x + r, y);
    pb.line_to(right - r, y);
    pb.cubic_to(right - r + k, y, right, y + r - k, right, y + r);
    pb.line_to(right, bottom - r);
    pb.cubic_to(
        right,
        bottom - r + k,
        right - r + k,
        bottom,
        right - r,
        bottom,
    );
    pb.line_to(x + r, bottom);
    pb.cubic_to(x + r - k, bottom, x, bottom - r + k, x, bottom - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Draws a multi-pass soft Gaussian-approximated drop shadow around a rounded card.
#[allow(clippy::too_many_arguments)]
pub fn fill_soft_shadow(
    buf: &mut PixelBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    spread: f32,
    y_offset: f32,
    peak_alpha: u8,
) {
    if peak_alpha == 0 || spread <= 0.25 {
        return;
    }
    // Scoped scratch buffer: only the card + blur spread, never the whole widget.
    let pad = spread + y_offset.abs() + 2.0;
    let Some(mut scoped) = crate::gfx_assets::ScopedPixmap::new(buf, x, y, x + w, y + h, pad)
    else {
        return;
    };
    let (ox, oy) = (scoped.transform.tx, scoped.transform.ty);
    const LAYERS: usize = 4;
    let layer_alpha_base = (peak_alpha as f32 / LAYERS as f32 * 1.15).clamp(1.0, 255.0);
    for i in 0..LAYERS {
        let t = (i + 1) as f32 / LAYERS as f32;
        let pad_i = spread * t;
        let a = (layer_alpha_base * (1.15 - t * 0.65))
            .round()
            .clamp(1.0, 255.0) as u8;
        if let Some(path) = rounded_rect_path(
            x + ox - pad_i * 0.5,
            y + oy + y_offset * t - pad_i * 0.25,
            w + pad_i,
            h + pad_i * 0.75,
            radius + pad_i * 0.35,
        ) {
            let mut paint = Paint::default();
            paint.set_color_rgba8(2, 6, 14, a);
            paint.anti_alias = true;
            scoped.pixmap.fill_path(
                &path,
                &paint,
                tiny_skia::FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
    scoped.blit(buf);
}

/// Draws an anti-aliased rounded widget card with optional vertical glass gradient,
/// subtle Acrylic micro-grain, and Mica wallpaper tint wash.
#[allow(clippy::too_many_arguments)]
pub fn fill_rounded_card(
    buf: &mut PixelBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    base_rgba: [u8; 4],
    backdrop: WidgetBackdrop,
    wallpaper_tint: Option<[u8; 3]>,
    light_mode: bool,
) {
    let Some(mut scoped) = crate::gfx_assets::ScopedPixmap::new(buf, x, y, x + w, y + h, 1.0)
    else {
        return;
    };
    let (ox, oy) = (scoped.transform.tx, scoped.transform.ty);
    let Some(path) = rounded_rect_path(x + ox, y + oy, w, h, radius) else {
        return;
    };

    // Subtle elevation shift: top slightly brighter, bottom slightly grounded.
    let (top_rgb, bot_rgb) = match backdrop {
        WidgetBackdrop::Off => (
            [base_rgba[0], base_rgba[1], base_rgba[2]],
            [base_rgba[0], base_rgba[1], base_rgba[2]],
        ),
        WidgetBackdrop::Acrylic => {
            // Keep dark glass deep & velvety (like Noctalia / Atrium / Tokyo Night)
            // instead of washing slate surfaces out to muddy gray.
            let (top, bot) = if light_mode {
                (
                    blend_rgb(
                        [base_rgba[0], base_rgba[1], base_rgba[2]],
                        [255, 255, 255],
                        0.08,
                    ),
                    blend_rgb(
                        [base_rgba[0], base_rgba[1], base_rgba[2]],
                        [15, 23, 42],
                        0.04,
                    ),
                )
            } else {
                (
                    blend_rgb(
                        [base_rgba[0], base_rgba[1], base_rgba[2]],
                        [255, 255, 255],
                        0.03,
                    ),
                    blend_rgb([base_rgba[0], base_rgba[1], base_rgba[2]], [0, 2, 8], 0.22),
                )
            };
            (top, bot)
        }
        WidgetBackdrop::Mica => {
            let tint = wallpaper_tint.unwrap_or(if light_mode {
                [214, 224, 240]
            } else {
                [38, 56, 92]
            });
            let strength = if light_mode { 0.10 } else { 0.12 };
            let top = blend_rgb([base_rgba[0], base_rgba[1], base_rgba[2]], tint, strength);
            let bot = blend_rgb(
                [base_rgba[0], base_rgba[1], base_rgba[2]],
                [0, 2, 8],
                if light_mode { 0.03 } else { 0.18 },
            );
            (top, bot)
        }
    };

    let top_col = Color::from_rgba8(top_rgb[0], top_rgb[1], top_rgb[2], base_rgba[3]);
    let bot_col = Color::from_rgba8(bot_rgb[0], bot_rgb[1], bot_rgb[2], base_rgba[3]);

    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    if let Some(grad) = LinearGradient::new(
        Point::from_xy(x + ox, y + oy),
        Point::from_xy(x + ox, y + oy + h),
        vec![
            GradientStop::new(0.0, top_col),
            GradientStop::new(1.0, bot_col),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = grad;
    } else {
        paint.set_color(top_col);
    }

    scoped.pixmap.fill_path(
        &path,
        &paint,
        tiny_skia::FillRule::Winding,
        Transform::identity(),
        None,
    );

    // Subtle procedural frosted noise grain exclusively for Acrylic mode (zero asset bloat).
    // Uses a 32-bit Murmur/Wang avalanche mix so there is zero diagonal striping/banding.
    if backdrop == WidgetBackdrop::Acrylic && base_rgba[3] >= 48 {
        let pw = scoped.pixmap.width() as usize;
        let ph = scoped.pixmap.height() as usize;
        let px_data = scoped.pixmap.data_mut();
        let lx0 = (x + ox).floor().max(0.0) as usize;
        let ly0 = (y + oy).floor().max(0.0) as usize;
        let lx1 = ((x + ox + w).ceil().min(pw as f32)) as usize;
        let ly1 = ((y + oy + h).ceil().min(ph as f32)) as usize;
        for py in ly0..ly1 {
            let row = py * pw * 4;
            let y_mix = ((py as f32 - oy) as i32 as u32).wrapping_mul(0x9E37_79B9);
            for px in lx0..lx1 {
                let idx = row + px * 4;
                let a = px_data[idx + 3];
                if a < 40 {
                    continue;
                }
                let mut z = (px as u32).wrapping_mul(0x85EB_CA6B) ^ y_mix;
                z ^= z >> 16;
                z = z.wrapping_mul(0x7FEB_352D);
                z ^= z >> 15;
                let delta = ((z & 0x03) as i16) - 1;
                if delta != 0 {
                    px_data[idx] = (px_data[idx] as i16 + delta).clamp(0, a as i16) as u8;
                    px_data[idx + 1] = (px_data[idx + 1] as i16 + delta).clamp(0, a as i16) as u8;
                    px_data[idx + 2] = (px_data[idx + 2] as i16 + delta).clamp(0, a as i16) as u8;
                }
            }
        }
    }

    scoped.blit(buf);
}

/// Draws a soft feathered radial ambient glow clipped cleanly inside a rounded card.
#[allow(clippy::too_many_arguments)]
pub fn fill_radial_glow_clipped(
    buf: &mut PixelBuffer,
    card_x: f32,
    card_y: f32,
    card_w: f32,
    card_h: f32,
    card_radius: f32,
    glow_cx: f32,
    glow_cy: f32,
    glow_radius: f32,
    rgba: [u8; 4],
) {
    if rgba[3] == 0 || glow_radius <= 1.0 {
        return;
    }
    let Some(path) = rounded_rect_path(card_x, card_y, card_w, card_h, card_radius) else {
        return;
    };
    let Some(mut pixmap) = Pixmap::new(buf.width, buf.height) else {
        return;
    };
    let Some(grad) = tiny_skia::RadialGradient::new(
        Point::from_xy(glow_cx, glow_cy),
        Point::from_xy(glow_cx, glow_cy),
        glow_radius,
        vec![
            GradientStop::new(0.0, Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3])),
            GradientStop::new(
                0.55,
                Color::from_rgba8(rgba[0], rgba[1], rgba[2], (rgba[3] as f32 * 0.36) as u8),
            ),
            GradientStop::new(1.0, Color::from_rgba8(rgba[0], rgba[1], rgba[2], 0)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let paint = Paint {
        shader: grad,
        anti_alias: true,
        ..Default::default()
    };
    pixmap.fill_path(
        &path,
        &paint,
        tiny_skia::FillRule::Winding,
        Transform::identity(),
        None,
    );
    blit_skia_pixmap(buf, &pixmap, 0, 0);
}

/// Draws an anti-aliased asymmetric leaf-shaped tile (`border-radius: big_r small_r;`)
/// used by `TokyoSystray` without pixel stair-stepping.
#[allow(clippy::too_many_arguments)]
pub fn fill_leaf_card(
    buf: &mut PixelBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    big_r: f32,
    small_r: f32,
    rgba: [u8; 4],
) {
    let br = big_r.min(w * 0.5).min(h * 0.5).max(0.0);
    let sr = small_r.min(w * 0.5).min(h * 0.5).max(0.0);
    let kb = 0.552_284_8 * br;
    let ks = 0.552_284_8 * sr;
    let right = x + w;
    let bottom = y + h;
    let mut pb = PathBuilder::new();
    pb.move_to(x + br, y);
    pb.line_to(right - sr, y);
    pb.cubic_to(right - sr + ks, y, right, y + sr - ks, right, y + sr);
    pb.line_to(right, bottom - br);
    pb.cubic_to(
        right,
        bottom - br + kb,
        right - br + kb,
        bottom,
        right - br,
        bottom,
    );
    pb.line_to(x + sr, bottom);
    pb.cubic_to(x + sr - ks, bottom, x, bottom - sr + ks, x, bottom - sr);
    pb.line_to(x, y + br);
    pb.cubic_to(x, y + br - kb, x + br - kb, y, x + br, y);
    pb.close();
    let Some(path) = pb.finish() else {
        return;
    };
    let Some(mut pixmap) = Pixmap::new(buf.width, buf.height) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(rgba_to_skia_color(rgba));
    paint.anti_alias = true;
    pixmap.fill_path(
        &path,
        &paint,
        tiny_skia::FillRule::Winding,
        Transform::identity(),
        None,
    );
    blit_skia_pixmap(buf, &pixmap, 0, 0);
}

/// Draws a crisp top-weighted `1px` specular glass rim highlight inside a rounded card.
#[allow(clippy::too_many_arguments)]
pub fn stroke_specular_rim(
    buf: &mut PixelBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    stroke_w: f32,
    light_mode: bool,
    opacity: f32,
) {
    let inset = stroke_w * 0.5 + 0.5;
    let Some(path) = rounded_rect_path(
        x + inset,
        y + inset,
        (w - inset * 2.0).max(1.0),
        (h - inset * 2.0).max(1.0),
        concentric_radius(radius, inset),
    ) else {
        return;
    };
    let Some(mut pixmap) = Pixmap::new(buf.width, buf.height) else {
        return;
    };
    let op = opacity.clamp(0.15, 1.0);
    let (top_a, bot_a, rgb) = if light_mode {
        ((155.0 * op) as u8, (24.0 * op) as u8, [255, 255, 255])
    } else {
        ((82.0 * op) as u8, (10.0 * op) as u8, [255, 255, 255])
    };
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    if let Some(grad) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x, y + h),
        vec![
            GradientStop::new(0.0, Color::from_rgba8(rgb[0], rgb[1], rgb[2], top_a)),
            GradientStop::new(0.42, Color::from_rgba8(rgb[0], rgb[1], rgb[2], bot_a)),
            GradientStop::new(1.0, Color::from_rgba8(rgb[0], rgb[1], rgb[2], 0)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = grad;
    } else {
        paint.set_color_rgba8(rgb[0], rgb[1], rgb[2], top_a);
    }
    let stroke = Stroke {
        width: stroke_w.max(0.8),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    blit_skia_pixmap(buf, &pixmap, 0, 0);
}

/// Draws a crisp anti-aliased rounded rectangle outline via `tiny-skia`.
#[allow(clippy::too_many_arguments)]
pub fn stroke_rounded_border(
    buf: &mut PixelBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    stroke_w: f32,
    rgba: [u8; 4],
) {
    if rgba[3] == 0 || stroke_w <= 0.05 {
        return;
    }
    let Some(path) = rounded_rect_path(x, y, w, h, radius) else {
        return;
    };
    let Some(mut pixmap) = Pixmap::new(buf.width, buf.height) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(rgba_to_skia_color(rgba));
    paint.anti_alias = true;
    let stroke = Stroke {
        width: stroke_w,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    blit_skia_pixmap(buf, &pixmap, 0, 0);
}

/// Draws an ultra-smooth anti-aliased circular ring track and rounded-cap progress arc.
#[allow(clippy::too_many_arguments)]
pub fn draw_ring_arc_skia(
    buf: &mut PixelBuffer,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    progress: f32,
    track_rgba: [u8; 4],
    fill_rgba: [u8; 4],
) {
    let pad = (thickness + 4.0).ceil();
    let box_x = (cx - radius - pad).floor() as i32;
    let box_y = (cy - radius - pad).floor() as i32;
    let box_sz = ((radius + pad) * 2.0).ceil().max(4.0) as u32;
    let Some(mut pixmap) = Pixmap::new(box_sz, box_sz) else {
        return;
    };
    let lcx = cx - box_x as f32;
    let lcy = cy - box_y as f32;

    let stroke = Stroke {
        width: thickness.max(1.0),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };

    if track_rgba[3] > 0 {
        if let Some(track_path) = PathBuilder::from_circle(lcx, lcy, radius.max(0.5)) {
            let mut paint = Paint::default();
            paint.set_color(rgba_to_skia_color(track_rgba));
            paint.anti_alias = true;
            pixmap.stroke_path(&track_path, &paint, &stroke, Transform::identity(), None);
        }
    }

    let pct = progress.clamp(0.0, 1.0);
    if pct > 0.005 && fill_rgba[3] > 0 {
        let arc_path = if pct >= 0.999 {
            PathBuilder::from_circle(lcx, lcy, radius.max(0.5))
        } else {
            let segs = ((pct * 96.0).ceil() as usize).max(4);
            let sweep = pct * std::f32::consts::TAU;
            let start = -std::f32::consts::FRAC_PI_2;
            let mut pb = PathBuilder::new();
            for i in 0..=segs {
                let ang = start + sweep * (i as f32 / segs as f32);
                let px = lcx + ang.cos() * radius;
                let py = lcy + ang.sin() * radius;
                if i == 0 {
                    pb.move_to(px, py);
                } else {
                    pb.line_to(px, py);
                }
            }
            pb.finish()
        };
        if let Some(path) = arc_path {
            let mut paint = Paint::default();
            paint.set_color(rgba_to_skia_color(fill_rgba));
            paint.anti_alias = true;
            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }

    blit_skia_pixmap(buf, &pixmap, box_x, box_y);
}

/// Draws a smooth anti-aliased pill progress bar with a gentle horizontal luminance gradient.
#[allow(clippy::too_many_arguments)]
pub fn draw_progress_bar_skia(
    buf: &mut PixelBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    pct: f32,
    track_rgba: [u8; 4],
    accent_rgba: [u8; 4],
) {
    if w <= 1.0 || h <= 1.0 {
        return;
    }
    let bx = (x - 1.0).floor() as i32;
    let by = (y - 1.0).floor() as i32;
    let pw = (w + 3.0).ceil().max(4.0) as u32;
    let ph = (h + 3.0).ceil().max(4.0) as u32;
    let Some(mut pixmap) = Pixmap::new(pw, ph) else {
        return;
    };
    let lx = x - bx as f32;
    let ly = y - by as f32;
    let r = h * 0.5;

    if let Some(track) = rounded_rect_path(lx, ly, w, h, r) {
        let mut paint = Paint::default();
        paint.set_color(rgba_to_skia_color(track_rgba));
        paint.anti_alias = true;
        pixmap.fill_path(
            &track,
            &paint,
            tiny_skia::FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    let clamped = (pct / 100.0).clamp(0.0, 1.0);
    let fill_w = (w * clamped).max(if clamped > 0.008 { h } else { 0.0 });
    if fill_w > 0.5 && accent_rgba[3] > 0 {
        if let Some(fill) = rounded_rect_path(lx, ly, fill_w.min(w), h, r) {
            let bright = blend_rgb(
                [accent_rgba[0], accent_rgba[1], accent_rgba[2]],
                [255, 255, 255],
                0.24,
            );
            let mut paint = Paint {
                anti_alias: true,
                ..Default::default()
            };
            if let Some(grad) = LinearGradient::new(
                Point::from_xy(lx, ly),
                Point::from_xy(lx + fill_w, ly),
                vec![
                    GradientStop::new(0.0, rgba_to_skia_color(accent_rgba)),
                    GradientStop::new(
                        1.0,
                        Color::from_rgba8(bright[0], bright[1], bright[2], accent_rgba[3]),
                    ),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                paint.shader = grad;
            } else {
                paint.set_color(rgba_to_skia_color(accent_rgba));
            }
            pixmap.fill_path(
                &fill,
                &paint,
                tiny_skia::FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }

    blit_skia_pixmap(buf, &pixmap, bx, by);
}

/// Crisp embedded Lucide-style 24??24 SVG icon catalog rasterized on demand via `resvg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StudioIcon {
    Cpu,
    Memory,
    Disk,
    Volume,
    VolumeMute,
    Mic,
    Sun,
    Battery,
    Zap,
    Headphones,
    Plug,
    Music,
    Play,
    Pause,
    SkipBack,
    SkipForward,
    Lock,
    Scissors,
    Eye,
    EyeOff,
    Search,
    Monitor,
    Keyboard,
    PieChart,
    Check,
    Clock,
    Cloud,
    Power,
    Refresh,
    Moon,
    LogOut,
    Wind,
    Folder,
    Timer,
    Globe,
    Terminal,
    Mail,
    Code,
    MessageCircle,
    Sliders,
    Heart,
    Wifi,
    User,
}

impl StudioIcon {
    /// Every catalogued icon.
    pub const ALL: [Self; 43] = [
        Self::Cpu,
        Self::Memory,
        Self::Disk,
        Self::Volume,
        Self::VolumeMute,
        Self::Mic,
        Self::Sun,
        Self::Battery,
        Self::Zap,
        Self::Headphones,
        Self::Plug,
        Self::Music,
        Self::Play,
        Self::Pause,
        Self::SkipBack,
        Self::SkipForward,
        Self::Lock,
        Self::Scissors,
        Self::Eye,
        Self::EyeOff,
        Self::Search,
        Self::Monitor,
        Self::Keyboard,
        Self::PieChart,
        Self::Check,
        Self::Clock,
        Self::Cloud,
        Self::Power,
        Self::Refresh,
        Self::Moon,
        Self::LogOut,
        Self::Wind,
        Self::Folder,
        Self::Timer,
        Self::Globe,
        Self::Terminal,
        Self::Mail,
        Self::Code,
        Self::MessageCircle,
        Self::Sliders,
        Self::Heart,
        Self::Wifi,
        Self::User,
    ];

    /// Canonical Lucide name (also the JSON `icon` identifier used by Eww packs).
    pub const fn canonical(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Disk => "disk",
            Self::Volume => "volume",
            Self::VolumeMute => "volumemute",
            Self::Mic => "mic",
            Self::Sun => "sun",
            Self::Battery => "battery",
            Self::Zap => "zap",
            Self::Headphones => "headphones",
            Self::Plug => "plug",
            Self::Music => "music",
            Self::Play => "play",
            Self::Pause => "pause",
            Self::SkipBack => "skipback",
            Self::SkipForward => "skipforward",
            Self::Lock => "lock",
            Self::Scissors => "scissors",
            Self::Eye => "eye",
            Self::EyeOff => "eyeoff",
            Self::Search => "search",
            Self::Monitor => "monitor",
            Self::Keyboard => "keyboard",
            Self::PieChart => "piechart",
            Self::Check => "check",
            Self::Clock => "clock",
            Self::Cloud => "cloud",
            Self::Power => "power",
            Self::Refresh => "refresh",
            Self::Moon => "moon",
            Self::LogOut => "logout",
            Self::Wind => "wind",
            Self::Folder => "folder",
            Self::Timer => "timer",
            Self::Globe => "globe",
            Self::Terminal => "terminal",
            Self::Mail => "mail",
            Self::Code => "code",
            Self::MessageCircle => "messagecircle",
            Self::Sliders => "sliders",
            Self::Heart => "heart",
            Self::Wifi => "wifi",
            Self::User => "user",
        }
    }

    /// Parses a friendly icon identifier (used by declarative `EwwNode::Icon` JSON packs).
    pub fn from_name(name: &str) -> Option<Self> {
        let canonical = wallpaper_core::icons::normalize_lucide_name(name)?;
        Self::ALL
            .iter()
            .copied()
            .find(|i| i.canonical() == canonical)
    }

    fn svg_body(self) -> &'static str {
        wallpaper_core::icons::lucide_svg_canonical(self.canonical()).unwrap_or("")
    }
}

type IconCacheKey = (StudioIcon, u32, [u8; 4]);

fn icon_cache() -> &'static Mutex<HashMap<IconCacheKey, Vec<u8>>> {
    static CACHE: OnceLock<Mutex<HashMap<IconCacheKey, Vec<u8>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn rasterize_svg_icon(icon: StudioIcon, px_size: u32, rgba: [u8; 4]) -> Option<Vec<u8>> {
    let sz = px_size.clamp(6, 128);
    let hex = rgb_to_hex([rgba[0], rgba[1], rgba[2]]);
    let body = icon.svg_body().replace("\"C\"", &format!("\"{hex}\""));
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{sz}" height="{sz}" viewBox="0 0 24 24">{body}</svg>"#
    );
    let opts = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(&svg, &opts).ok()?;
    let mut pixmap = Pixmap::new(sz, sz)?;
    // `usvg` already maps the 24x24 viewBox to the requested `width="{sz}" height="{sz}"` tree size,
    // so rendering with `Transform::identity()` keeps icons sharp and properly centered.
    resvg::render(&tree, Transform::identity(), &mut pixmap.as_mut());

    // Apply requested icon alpha uniformly on top of resvg's premultiplied RGBA output.
    let mut data = pixmap.take();
    if rgba[3] < 255 {
        let mul = rgba[3] as f32 / 255.0;
        for px in data.as_chunks_mut::<4>().0 {
            px[0] = (px[0] as f32 * mul).round().clamp(0.0, 255.0) as u8;
            px[1] = (px[1] as f32 * mul).round().clamp(0.0, 255.0) as u8;
            px[2] = (px[2] as f32 * mul).round().clamp(0.0, 255.0) as u8;
            px[3] = (px[3] as f32 * mul).round().clamp(0.0, 255.0) as u8;
        }
    }
    Some(data)
}

/// Renders a crisp, cached `resvg` SVG icon centered at `(cx, cy)` onto `buf`.
pub fn draw_svg_icon(
    buf: &mut PixelBuffer,
    icon: StudioIcon,
    cx: f32,
    cy: f32,
    size_px: f32,
    rgba: [u8; 4],
) {
    if rgba[3] == 0 {
        return;
    }
    let sz = size_px.round().clamp(6.0, 128.0) as u32;
    let key = (icon, sz, rgba);

    let data = {
        let mut cache = icon_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = cache.get(&key) {
            existing.clone()
        } else {
            let Some(rendered) = rasterize_svg_icon(icon, sz, rgba) else {
                return;
            };
            // Keep cache bounded (~512 icons max) to preserve low RAM footprint.
            if cache.len() >= 512 {
                cache.clear();
            }
            cache.insert(key, rendered.clone());
            rendered
        }
    };

    let Some(pixmap) = Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(sz, sz).unwrap()) else {
        return;
    };
    let dst_x = (cx - sz as f32 * 0.5).round() as i32;
    let dst_y = (cy - sz as f32 * 0.5).round() as i32;
    blit_skia_pixmap(buf, &pixmap, dst_x, dst_y);
}

/// Applies Windows 11 DWM rounded corner preference, immersive dark/light mode, and
/// system backdrop attribute (`Mica` / `Acrylic` / `None`). Gracefully no-ops on older builds.
#[cfg(windows)]
pub fn apply_window_backdrop(
    hwnd: windows::Win32::Foundation::HWND,
    backdrop: WidgetBackdrop,
    dark_mode: bool,
) {
    use core::ffi::c_void;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWINDOWATTRIBUTE,
    };

    // DWM_WINDOW_CORNER_PREFERENCE: DWMWCP_ROUND = 2
    let corner_pref: u32 = 2;
    // DWM_SYSTEMBACKDROP_TYPE values (Win11 22H2+)
    let backdrop_type: u32 = match backdrop {
        WidgetBackdrop::Off => 1,     // DWMSBT_NONE
        WidgetBackdrop::Mica => 2,    // DWMSBT_MAINWINDOW
        WidgetBackdrop::Acrylic => 3, // DWMSBT_TRANSIENTWINDOW
    };
    let dark_val: i32 = i32::from(dark_mode);

    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_WINDOW_CORNER_PREFERENCE.0),
            &corner_pref as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_USE_IMMERSIVE_DARK_MODE.0),
            &dark_val as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_SYSTEMBACKDROP_TYPE.0),
            &backdrop_type as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_and_concentric_radius_math() {
        assert_eq!(snap_4(14.0), 16.0);
        assert_eq!(snap_4(12.0), 12.0);
        assert_eq!(snap_4(5.0), 4.0);
        assert_eq!(concentric_radius(16.0, 12.0), 4.0);
        assert_eq!(concentric_radius(12.0, 16.0), 2.0);
        assert_eq!(concentric_radius(0.0, 8.0), 0.0);
    }

    #[test]
    fn adaptive_ink_and_auto_accent_contrast() {
        assert_eq!(adaptive_ink_rgb([255, 255, 255]), [15, 23, 42]);
        assert_eq!(adaptive_ink_rgb([10, 14, 24]), [248, 250, 252]);
        let lifted = derive_auto_accent_rgb([20, 24, 60], true);
        assert!(relative_luminance(lifted) > relative_luminance([20, 24, 60]));
        let darkened = derive_auto_accent_rgb([245, 248, 255], false);
        assert!(relative_luminance(darkened) < relative_luminance([245, 248, 255]));
    }

    #[test]
    fn svg_icons_rasterize_and_cache_nonzero_pixels() {
        let mut buf = PixelBuffer::new(48, 48);
        for icon in [
            StudioIcon::Play,
            StudioIcon::Pause,
            StudioIcon::SkipBack,
            StudioIcon::SkipForward,
            StudioIcon::Cpu,
            StudioIcon::Volume,
            StudioIcon::Lock,
            StudioIcon::Search,
        ] {
            buf.data.fill(0);
            draw_svg_icon(&mut buf, icon, 24.0, 24.0, 20.0, [248, 250, 252, 255]);
            let non_zero = buf
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] > 0)
                .count();
            assert!(
                non_zero > 12,
                "icon {icon:?} rendered too few pixels ({non_zero})"
            );
        }
    }

    #[test]
    fn skia_card_shadow_ring_and_progress_bar_render_smoothly() {
        let mut buf = PixelBuffer::new(160, 100);
        fill_soft_shadow(&mut buf, 10.0, 8.0, 140.0, 80.0, 16.0, 10.0, 4.0, 72);
        fill_rounded_card(
            &mut buf,
            10.0,
            8.0,
            140.0,
            80.0,
            16.0,
            [18, 24, 38, 220],
            WidgetBackdrop::Acrylic,
            Some([56, 189, 248]),
            false,
        );
        stroke_specular_rim(&mut buf, 10.0, 8.0, 140.0, 80.0, 16.0, 1.0, false, 1.0);
        draw_ring_arc_skia(
            &mut buf,
            50.0,
            48.0,
            20.0,
            5.0,
            0.72,
            [255, 255, 255, 40],
            [56, 189, 248, 255],
        );
        draw_progress_bar_skia(
            &mut buf,
            80.0,
            44.0,
            58.0,
            8.0,
            64.0,
            [255, 255, 255, 36],
            [56, 189, 248, 255],
        );

        let center_idx = ((48 * 160 + 80) * 4) as usize;
        assert!(
            buf.data[center_idx + 3] > 180,
            "card center should be solid glass"
        );
        let outside_idx = ((95 * 160 + 80) * 4) as usize;
        assert!(
            buf.data[outside_idx + 3] > 0,
            "soft shadow should bleed below card"
        );
    }
}
