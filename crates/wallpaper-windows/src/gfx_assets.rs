//! Asset & card painting helpers for the declarative scene renderer.
//!
//! - [`ScopedPixmap`] keeps `tiny-skia` scratch buffers sized to the shape being
//!   drawn instead of the whole widget, so a 1920-wide scene with 30 cards no
//!   longer allocates 30 full-frame RGBA buffers per redraw.
//! - [`fill_tile_gradient`] paints colored app tiles (Tokyo rail, Axarva dock???).
//! - [`fill_backdrop_card`] samples the pre-blurred wallpaper region under a card
//!   (see `wallpaper_core::backdrop`) for a real Acrylic/Mica look.
//! - [`draw_brand_icon`] rasterizes simple-icons brand marks through a bounded
//!   cache; [`draw_rgba_image`] blits avatars / album art with rounded clipping.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use tiny_skia::{Color, FillRule, LinearGradient, Paint, Pixmap, Point, SpreadMode, Transform};

use wallpaper_core::backdrop::BackdropTexture;

use crate::widget_overlay::PixelBuffer;

/// A scratch pixmap covering only `[x0, x1) ?? [y0, y1)` (clipped to the target
/// buffer) plus the offset needed to blit it back.
pub struct ScopedPixmap {
    pub pixmap: Pixmap,
    pub ox: i32,
    pub oy: i32,
    /// Draw-time transform translating scene coordinates into pixmap-local ones.
    pub transform: Transform,
}

impl ScopedPixmap {
    /// Allocates a scratch pixmap for the rect expanded by `pad`, clipped to `buf`.
    pub fn new(buf: &PixelBuffer, x0: f32, y0: f32, x1: f32, y1: f32, pad: f32) -> Option<Self> {
        let bw = buf.width as f32;
        let bh = buf.height as f32;
        let cx0 = (x0.min(x1) - pad).floor().clamp(0.0, bw);
        let cy0 = (y0.min(y1) - pad).floor().clamp(0.0, bh);
        let cx1 = (x0.max(x1) + pad).ceil().clamp(0.0, bw);
        let cy1 = (y0.max(y1) + pad).ceil().clamp(0.0, bh);
        let w = (cx1 - cx0) as u32;
        let h = (cy1 - cy0) as u32;
        if w == 0 || h == 0 {
            return None;
        }
        let pixmap = Pixmap::new(w, h)?;
        Some(Self {
            pixmap,
            ox: cx0 as i32,
            oy: cy0 as i32,
            transform: Transform::from_translate(-cx0, -cy0),
        })
    }

    /// Composites the scratch pixmap onto the target buffer at its origin.
    pub fn blit(self, buf: &mut PixelBuffer) {
        crate::studio_gfx::blit_skia_pixmap_pub(buf, &self.pixmap, self.ox, self.oy);
    }
}

/// Local rounded-rect SDF (matches `PixelBuffer::fill_rounded_rect` coverage).
fn rounded_rect_coverage(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let cx = px - x;
    let cy = py - y;
    let qx = (cx - w * 0.5).abs() - (w * 0.5 - r);
    let qy = (cy - h * 0.5).abs() - (h * 0.5 - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    let d = (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r;
    (0.5 - d).clamp(0.0, 1.0)
}

/// Paints a rounded tile with an optional top-left ??? bottom-right gradient.
#[allow(clippy::too_many_arguments)]
pub fn fill_tile_gradient(
    buf: &mut PixelBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    top: [u8; 4],
    bottom: Option<[u8; 4]>,
) {
    let Some(mut scoped) = ScopedPixmap::new(buf, x, y, x + w, y + h, 0.0) else {
        return;
    };
    let Some(path) = crate::studio_gfx::rounded_rect_path(
        scoped.transform.tx + x,
        scoped.transform.ty + y,
        w,
        h,
        radius,
    ) else {
        return;
    };
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    let top_col = Color::from_rgba8(top[0], top[1], top[2], top[3]);
    let bot = bottom.unwrap_or(top);
    let bot_col = Color::from_rgba8(bot[0], bot[1], bot[2], bot[3]);
    let mut paint = Paint {
        anti_alias: true,
        ..Default::default()
    };
    // Light sheen from the top edge, like Windows 11 tiles.
    if let Some(grad) = LinearGradient::new(
        Point::from_xy(path.bounds().x(), path.bounds().y()),
        Point::from_xy(
            path.bounds().x() + path.bounds().width(),
            path.bounds().y() + path.bounds().height(),
        ),
        vec![
            tiny_skia::GradientStop::new(0.0, top_col),
            tiny_skia::GradientStop::new(1.0, bot_col),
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
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    if r > 0.0 {
        // Inner highlight rim on the top edge.
        let mut rim = Paint {
            anti_alias: true,
            ..Default::default()
        };
        rim.set_color_rgba8(255, 255, 255, 26);
        if let Some(inner) = crate::studio_gfx::rounded_rect_path(
            path.bounds().x() + 1.0,
            path.bounds().y() + 1.0,
            w - 2.0,
            h - 2.0,
            (r - 1.0).max(0.0),
        ) {
            scoped.pixmap.stroke_path(
                &inner,
                &rim,
                &tiny_skia::Stroke {
                    width: 1.0,
                    ..Default::default()
                },
                Transform::identity(),
                None,
            );
        }
    }
    scoped.blit(buf);
}

/// Paints a frosted card that samples the blurred wallpaper underneath.
///
/// `rect_on_monitor` is the card's position on the monitor in physical px; the
/// backdrop texture knows the full wallpaper size and maps it accordingly.
#[allow(clippy::too_many_arguments)]
pub fn fill_backdrop_card(
    buf: &mut PixelBuffer,
    tex: &BackdropTexture,
    rect_on_monitor: (f32, f32),
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    strength: f32,
) {
    if w < 2.0 || h < 2.0 {
        return;
    }
    let bx0 = (x.floor().max(0.0)) as i32;
    let by0 = (y.floor().max(0.0)) as i32;
    let bx1 = ((x + w).ceil().min(buf.width as f32)) as i32;
    let by1 = ((y + h).ceil().min(buf.height as f32)) as i32;
    if bx1 <= bx0 || by1 <= by0 {
        return;
    }
    let bw = (bx1 - bx0) as u32;
    let bh = (by1 - by0) as u32;
    // Sample at quarter resolution then bilinear-upsample: it is a blur anyway.
    let sw = (bw / 4).max(1);
    let sh = (bh / 4).max(1);
    let sx = rect_on_monitor.0 + bx0 as f32;
    let sy = rect_on_monitor.1 + by0 as f32;
    let samples = tex.sample_region((sx, sy, bw as f32, bh as f32), sw, sh);
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    let inv_w = sw as f32 / bw as f32;
    let inv_h = sh as f32 / bh as f32;
    let k = strength.clamp(0.0, 1.0);
    for py in by0..by1 {
        let v = (py as f32 + 0.5 - y) * inv_h - 0.5;
        let v0 = v.floor().max(0.0) as u32;
        let v1 = (v0 + 1).min(sh - 1);
        let fv = (v - v0 as f32).clamp(0.0, 1.0);
        for px in bx0..bx1 {
            let cov = if r > 0.0 {
                rounded_rect_coverage(px as f32 + 0.5, py as f32 + 0.5, x, y, w, h, r)
            } else {
                1.0
            };
            if cov <= 0.0 {
                continue;
            }
            let u = (px as f32 + 0.5 - x) * inv_w - 0.5;
            let u0 = u.floor().max(0.0) as u32;
            let u1 = (u0 + 1).min(sw - 1);
            let fu = (u - u0 as f32).clamp(0.0, 1.0);
            let i00 = ((v0 * sw + u0) * 4) as usize;
            let i10 = ((v0 * sw + u1) * 4) as usize;
            let i01 = ((v1 * sw + u0) * 4) as usize;
            let i11 = ((v1 * sw + u1) * 4) as usize;
            let mut c = [0.0f32; 4];
            for ch in 0..4 {
                let t = samples[i00 + ch] as f32 * (1.0 - fu) + samples[i10 + ch] as f32 * fu;
                let b = samples[i01 + ch] as f32 * (1.0 - fu) + samples[i11 + ch] as f32 * fu;
                c[ch] = t * (1.0 - fv) + b * fv;
            }
            let a = c[3] / 255.0 * cov * k;
            if a > 0.002 {
                buf.blend_pixel(
                    px,
                    py,
                    c[0] as u8,
                    c[1] as u8,
                    c[2] as u8,
                    (a * 255.0).round() as u8,
                );
            }
        }
    }
}

type BrandCacheKey = (String, u32, [u8; 4]);

fn brand_cache() -> &'static Mutex<HashMap<BrandCacheKey, Vec<u8>>> {
    static CACHE: OnceLock<Mutex<HashMap<BrandCacheKey, Vec<u8>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn svg_to_premult_rgba(body: &str, sz: u32, alpha: u8) -> Option<Vec<u8>> {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{sz}" height="{sz}" viewBox="0 0 24 24">{body}</svg>"#
    );
    let opts = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(&svg, &opts).ok()?;
    let mut pixmap = Pixmap::new(sz, sz)?;
    resvg::render(&tree, Transform::identity(), &mut pixmap.as_mut());
    let mut data = pixmap.take();
    if alpha < 255 {
        let mul = alpha as f32 / 255.0;
        for px in data.as_chunks_mut::<4>().0 {
            for c in px.iter_mut() {
                *c = (*c as f32 * mul).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Some(data)
}

/// Draws a brand/app icon (simple-icons mark) centered at `(cx, cy)`.
/// `tint` overrides the official brand color (e.g. white glyph on a brand tile);
/// when `None` the official brand color is used. Returns `false` for unknown names.
pub fn draw_brand_icon(
    buf: &mut PixelBuffer,
    name: &str,
    cx: f32,
    cy: f32,
    size_px: f32,
    tint: Option<[u8; 3]>,
    alpha: u8,
) -> bool {
    let Some(icon) = wallpaper_core::brand_icons::BrandIcon::from_name(name) else {
        return false;
    };
    if alpha == 0 {
        return true;
    }
    let sz = size_px.round().clamp(6.0, 160.0) as u32;
    let (_, brand) = icon.svg_and_color();
    let color_hex = tint
        .map(crate::studio_gfx::rgb_to_hex)
        .unwrap_or_else(|| brand.to_string());
    let key = (
        icon.slug.to_string(),
        sz,
        [
            u8::from_str_radix(&color_hex[1..3], 16).unwrap_or(0),
            u8::from_str_radix(&color_hex[3..5], 16).unwrap_or(0),
            u8::from_str_radix(&color_hex[5..7], 16).unwrap_or(0),
            alpha,
        ],
    );
    let data = {
        let mut cache = brand_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.get(&key) {
            hit.clone()
        } else {
            let (body, _) = icon.svg_and_color();
            let body = body.replace("\"B\"", &format!("\"{color_hex}\""));
            let Some(rendered) = svg_to_premult_rgba(&body, sz, alpha) else {
                return true;
            };
            if cache.len() >= 256 {
                cache.clear();
            }
            cache.insert(key, rendered.clone());
            rendered
        }
    };
    let Some(pixmap) = Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(sz, sz).unwrap()) else {
        return true;
    };
    let dx = (cx - sz as f32 * 0.5).round() as i32;
    let dy = (cy - sz as f32 * 0.5).round() as i32;
    crate::studio_gfx::blit_skia_pixmap_pub(buf, &pixmap, dx, dy);
    true
}

/// Bilinear-blits a straight-RGBA image into `[x, x+w) ?? [y, y+h)` with a
/// rounded (or circular) clip and uniform opacity.
#[allow(clippy::too_many_arguments)]
pub fn draw_rgba_image(
    buf: &mut PixelBuffer,
    src: &(u32, u32, Vec<u8>),
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    opacity: f32,
    fallback: [u8; 4],
) {
    let (sw, sh, data) = src;
    let ok = *sw > 0 && *sh > 0 && data.len() == (*sw as usize) * (*sh as usize) * 4;
    if !ok {
        // Placeholder: soft gradient disc so layouts keep their shape.
        crate::gfx_assets::fill_tile_gradient(
            buf,
            x,
            y,
            w,
            h,
            radius,
            [
                fallback[0],
                fallback[1],
                fallback[2],
                (fallback[3] as f32 * opacity) as u8,
            ],
            None,
        );
        return;
    }
    let x0 = x.floor().max(0.0) as i32;
    let y0 = y.floor().max(0.0) as i32;
    let x1 = (x + w).ceil().min(buf.width as f32) as i32;
    let y1 = (y + h).ceil().min(buf.height as f32) as i32;
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    let (su, sv) = (*sw as f32 / w, *sh as f32 / h);
    let op = opacity.clamp(0.0, 1.0);
    for py in y0..y1 {
        for px in x0..x1 {
            let cov = if r > 0.0 {
                rounded_rect_coverage(px as f32 + 0.5, py as f32 + 0.5, x, y, w, h, r)
            } else {
                1.0
            };
            if cov <= 0.0 {
                continue;
            }
            let u = ((px as f32 + 0.5 - x) * su - 0.5).clamp(0.0, *sw as f32 - 1.0);
            let v = ((py as f32 + 0.5 - y) * sv - 0.5).clamp(0.0, *sh as f32 - 1.0);
            let u0 = u.floor() as usize;
            let v0 = v.floor() as usize;
            let u1 = (u0 + 1).min(*sw as usize - 1);
            let v1 = (v0 + 1).min(*sh as usize - 1);
            let fu = u - u0 as f32;
            let fv = v - v0 as f32;
            let idx = |uu: usize, vv: usize| (vv * *sw as usize + uu) * 4;
            let (a00, a10, a01, a11) = (idx(u0, v0), idx(u1, v0), idx(u0, v1), idx(u1, v1));
            let mut c = [0f32; 4];
            for ch in 0..4 {
                let t = data[a00 + ch] as f32 * (1.0 - fu) + data[a10 + ch] as f32 * fu;
                let b = data[a01 + ch] as f32 * (1.0 - fu) + data[a11 + ch] as f32 * fu;
                c[ch] = t * (1.0 - fv) + b * fv;
            }
            let a = c[3] / 255.0 * cov * op;
            if a > 0.002 {
                buf.blend_pixel(
                    px,
                    py,
                    c[0] as u8,
                    c[1] as u8,
                    c[2] as u8,
                    (a * 255.0).round() as u8,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_pixmap_clips_to_buffer() {
        let buf = PixelBuffer::new(100, 80);
        let s = ScopedPixmap::new(&buf, -20.0, 70.0, 40.0, 120.0, 4.0).unwrap();
        assert_eq!((s.ox, s.oy), (0, 66));
        assert_eq!((s.pixmap.width(), s.pixmap.height()), (44, 14));
        assert!(ScopedPixmap::new(&buf, 200.0, 200.0, 260.0, 260.0, 0.0).is_none());
    }

    #[test]
    fn tiles_backdrop_and_brand_icons_paint_pixels() {
        let mut buf = PixelBuffer::new(120, 60);
        fill_tile_gradient(
            &mut buf,
            4.0,
            4.0,
            48.0,
            48.0,
            12.0,
            [88, 101, 242, 255],
            Some([114, 137, 218, 255]),
        );
        // Sample the tile centre (corner (0,0) is outside the rounded rect).
        let c = (28 * 120 + 28) * 4;
        assert!(buf.data[c + 3] > 0);

        let tex = BackdropTexture::from_small_rgba(
            4,
            4,
            vec![200; 64],
            (1920, 1080),
            wallpaper_core::backdrop::BackdropSettings::ACRYLIC,
        )
        .unwrap();
        fill_backdrop_card(&mut buf, &tex, (0.0, 0.0), 60.0, 4.0, 50.0, 50.0, 16.0, 1.0);
        assert!(
            buf.data[(30 * 120 + 80) * 4 + 3] > 0,
            "backdrop card painted"
        );

        assert!(draw_brand_icon(
            &mut buf,
            "discord",
            30.0,
            30.0,
            24.0,
            Some([255, 255, 255]),
            255
        ));
        assert!(draw_brand_icon(
            &mut buf, "vlc", 30.0, 30.0, 20.0, None, 255
        ));
        assert!(!draw_brand_icon(
            &mut buf,
            "not-a-brand",
            30.0,
            30.0,
            20.0,
            None,
            255
        ));

        let img = (2u32, 2u32, vec![255u8; 16]);
        draw_rgba_image(
            &mut buf,
            &img,
            60.0,
            4.0,
            30.0,
            30.0,
            15.0,
            1.0,
            [80, 80, 80, 255],
        );
        assert!(buf.data[(20 * 120 + 75) * 4 + 3] > 0);
    }
}
