//! Wallpaper-region backdrop sampling for widget cards (Acrylic/Mica substitute).
//!
//! Windows 10/11 blur-behind (`SetWindowCompositionAttribute` / DWM Mica) only
//! samples what the DWM composites *behind* the layered widget window. Live
//! wallpapers are drawn by their own worker window, which sits below, so the
//! native effect samples black. Instead we blur the active wallpaper image
//! ourselves (the GPU decodes the same file, so RAM stays bounded):
//!
//! 1. downscale the wallpaper to a small buffer (fast, tiny memory),
//! 2. three box-blur passes (a cheap gaussian approximation),
//! 3. tint / darken (the card fill color carries the opacity),
//! 4. bilinear upsample of the region under the card when it is painted.
//!
//! Blurring a `1/k` scale buffer gives a visual radius of `k * radius`
//! full-resolution pixels for a fraction of the work, and the result is
//! computed once per wallpaper/geometry change, never per frame.

use image::{DynamicImage, Rgba, RgbaImage};

/// Tunable blur / tint parameters shared by all cards of a scene.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropSettings {
    /// Downscale factor applied before blurring (4 = blur on a 1/4 buffer).
    pub downsample: u32,
    /// Box-blur radius in downscaled pixels (applied 3 times).
    pub radius: u32,
    /// Linear-space darkening applied after blur (0.0 = untouched, 1.0 = black).
    pub darken: f32,
    /// Optional tint color mixed over the blurred image.
    pub tint: Option<([u8; 3], f32)>,
    /// Overall opacity of the sampled backdrop (0 = fully transparent).
    pub opacity: f32,
}

impl Default for BackdropSettings {
    fn default() -> Self {
        Self {
            downsample: 8,
            radius: 3,
            darken: 0.45,
            tint: None,
            opacity: 0.72,
        }
    }
}

impl BackdropSettings {
    /// Frosted-glass look with a cool tint (Studio Glass scene).
    pub const ACRYLIC: Self = Self {
        downsample: 8,
        radius: 3,
        darken: 0.35,
        tint: Some(([22, 24, 32], 0.25)),
        opacity: 0.68,
    };

    /// Subtle, darkening-only backdrop used by the Tokyo/Axarva/Nord scenes.
    pub const DARK: Self = Self {
        downsample: 10,
        radius: 2,
        darken: 0.55,
        tint: None,
        opacity: 0.62,
    };
}

/// A small, already-blurred snapshot of the wallpaper. `sample_region` cheaply
/// extracts and upsamples the part of it covered by a card rectangle.
#[derive(Debug, Clone)]
pub struct BackdropTexture {
    /// Blurred pixels at 1/`scale` of the original wallpaper.
    pub image: RgbaImage,
    /// Downscale factor relative to the full-size wallpaper.
    pub scale: u32,
    /// Full wallpaper size (original pixels).
    pub source_size: (u32, u32),
    pub settings: BackdropSettings,
}

impl BackdropTexture {
    /// Builds a backdrop texture from a decoded wallpaper image.
    pub fn from_image(source: &DynamicImage, settings: BackdropSettings) -> Self {
        let scale = settings.downsample.max(1);
        let (sw, sh) = (source.width().max(1), source.height().max(1));
        let bw = (sw / scale).max(2);
        let bh = (sh / scale).max(2);
        let small = source.resize_exact(bw, bh, image::imageops::FilterType::Triangle);
        let mut buf = small.to_rgba8();
        for _ in 0..3 {
            if settings.radius > 0 {
                box_blur_rgba(&mut buf, settings.radius as i32);
            }
        }
        apply_tint(&mut buf, settings);
        Self {
            image: buf,
            scale,
            source_size: (sw, sh),
            settings,
        }
    }

    /// Builds a backdrop texture from already-small RGBA pixels (tests/daemon
    /// when only a thumbnail is available).
    pub fn from_small_rgba(
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        source_size: (u32, u32),
        settings: BackdropSettings,
    ) -> Option<Self> {
        if width == 0 || height == 0 || pixels.len() != (width as usize) * (height as usize) * 4 {
            return None;
        }
        let mut buf = RgbaImage::from_raw(width, height, pixels)?;
        for _ in 0..3 {
            if settings.radius > 0 {
                box_blur_rgba(&mut buf, settings.radius.max(1) as i32);
            }
        }
        apply_tint(&mut buf, settings);
        let scale = (source_size.0 / width).max(1);
        Some(Self {
            image: buf,
            scale,
            source_size,
            settings,
        })
    }

    /// Samples the backdrop under `rect` (full-resolution wallpaper pixels,
    /// e.g. the widget's screen rect relative to the monitor origin) into a
    /// `out_w x out_h` straight-RGBA buffer using bilinear filtering.
    pub fn sample_region(&self, rect: (f32, f32, f32, f32), out_w: u32, out_h: u32) -> Vec<u8> {
        let (x, y, w, h) = rect;
        let (sw, sh) = (self.source_size.0 as f32, self.source_size.1 as f32);
        let mut out = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
        let (iw, ih) = (self.image.width() as f32, self.image.height() as f32);
        for oy in 0..out_h {
            let fy = y + (oy as f32 + 0.5) / out_h as f32 * h;
            let sy = (fy / sh * ih - 0.5).clamp(0.0, ih - 1.0);
            for ox in 0..out_w {
                let fx = x + (ox as f32 + 0.5) / out_w as f32 * w;
                let sx = (fx / sw * iw - 0.5).clamp(0.0, iw - 1.0);
                let p = bilinear(&self.image, sx, sy);
                let i = ((oy as usize) * (out_w as usize) + ox as usize) * 4;
                out[i..i + 4].copy_from_slice(&p);
            }
        }
        out
    }
}

fn bilinear(img: &RgbaImage, x: f32, y: f32) -> [u8; 4] {
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(img.width() - 1);
    let y1 = (y0 + 1).min(img.height() - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let a = img.get_pixel(x0.min(img.width() - 1), y0.min(img.height() - 1));
    let b = img.get_pixel(x1, y0.min(img.height() - 1));
    let c = img.get_pixel(x0.min(img.width() - 1), y1);
    let d = img.get_pixel(x1, y1);
    let mut out = [0u8; 4];
    for ch in 0..4 {
        let top = a[ch] as f32 * (1.0 - fx) + b[ch] as f32 * fx;
        let bottom = c[ch] as f32 * (1.0 - fx) + d[ch] as f32 * fx;
        out[ch] = (top * (1.0 - fy) + bottom * fy).round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// In-place separable box blur with radius `r` on RGBA (alpha included).
pub fn box_blur_rgba(img: &mut RgbaImage, r: i32) {
    if r <= 0 {
        return;
    }
    let (w, h) = (img.width() as i32, img.height() as i32);
    let mut tmp = img.clone();
    // Horizontal pass: tmp = blur(img)
    blur_rows(img.as_raw(), tmp.as_mut(), w, h, r);
    // Vertical pass: img = blur(tmp)
    blur_cols(tmp.as_raw(), img.as_mut(), w, h, r);
}

fn blur_rows(src: &[u8], dst: &mut [u8], w: i32, h: i32, r: i32) {
    let win = (2 * r + 1) as u32;
    for y in 0..h {
        let row = (y * w) as usize * 4;
        let mut acc = [0u32; 4];
        for k in -r..=r {
            let x = k.clamp(0, w - 1) as usize;
            for c in 0..4 {
                acc[c] += src[row + x * 4 + c] as u32;
            }
        }
        for x in 0..w {
            let o = row + x as usize * 4;
            for c in 0..4 {
                dst[o + c] = (acc[c] / win) as u8;
            }
            let x_out = (x - r).clamp(0, w - 1) as usize;
            let x_in = (x + r + 1).clamp(0, w - 1) as usize;
            for c in 0..4 {
                acc[c] = acc[c] + src[row + x_in * 4 + c] as u32 - src[row + x_out * 4 + c] as u32;
            }
        }
    }
}

fn blur_cols(src: &[u8], dst: &mut [u8], w: i32, h: i32, r: i32) {
    let win = (2 * r + 1) as u32;
    let stride = w as usize * 4;
    for x in 0..w {
        let col = x as usize * 4;
        let mut acc = [0u32; 4];
        for k in -r..=r {
            let y = k.clamp(0, h - 1) as usize;
            for c in 0..4 {
                acc[c] += src[y * stride + col + c] as u32;
            }
        }
        for y in 0..h {
            let o = y as usize * stride + col;
            for c in 0..4 {
                dst[o + c] = (acc[c] / win) as u8;
            }
            let y_out = (y - r).clamp(0, h - 1) as usize;
            let y_in = (y + r + 1).clamp(0, h - 1) as usize;
            for c in 0..4 {
                acc[c] = acc[c] + src[y_in * stride + col + c] as u32
                    - src[y_out * stride + col + c] as u32;
            }
        }
    }
}

fn apply_tint(buf: &mut RgbaImage, settings: BackdropSettings) {
    let darken = settings.darken.clamp(0.0, 1.0);
    let opacity = settings.opacity.clamp(0.0, 1.0);
    let mul = 1.0 - darken;
    for p in buf.pixels_mut() {
        let mut rgb = [
            (p[0] as f32 * mul).round() as u8,
            (p[1] as f32 * mul).round() as u8,
            (p[2] as f32 * mul).round() as u8,
        ];
        if let Some((tint, amount)) = settings.tint {
            let a = amount.clamp(0.0, 1.0);
            for c in 0..3 {
                rgb[c] = (rgb[c] as f32 * (1.0 - a) + tint[c] as f32 * a).round() as u8;
            }
        }
        p.0 = [
            rgb[0],
            rgb[1],
            rgb[2],
            (p[3] as f32 * opacity).round() as u8,
        ];
    }
}

/// Uniform fill helper (used when no wallpaper image is available yet).
pub fn solid_texture(
    size: (u32, u32),
    color: [u8; 4],
    settings: BackdropSettings,
) -> BackdropTexture {
    let (w, h) = ((size.0 / 8).max(2), (size.1 / 8).max(2));
    BackdropTexture {
        image: RgbaImage::from_pixel(w, h, Rgba(color)),
        scale: 8,
        source_size: size,
        settings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_flattens_detail_and_darkens() {
        // Checkerboard: after blur, neighboring pixels become close.
        let mut img = RgbaImage::new(64, 32);
        for (x, y, p) in img.enumerate_pixels_mut() {
            let v = if (x + y) % 2 == 0 { 255 } else { 0 };
            *p = Rgba([v, v, v, 255]);
        }
        let src = DynamicImage::ImageRgba8(img);
        let tex = BackdropTexture::from_image(
            &src,
            BackdropSettings {
                downsample: 4,
                radius: 3,
                darken: 0.5,
                tint: None,
                opacity: 1.0,
            },
        );
        assert_eq!(tex.image.dimensions(), (16, 8));
        let luma: Vec<i32> = tex.image.pixels().map(|p| p[0] as i32).collect();
        let (min, max) = (*luma.iter().min().unwrap(), *luma.iter().max().unwrap());
        assert!(max - min <= 16, "blurred contrast too high: {min}..{max}");
        assert!(max < 160, "darken not applied: {max}");
    }

    #[test]
    fn sample_region_upsamples_to_requested_size() {
        let src =
            DynamicImage::ImageRgba8(RgbaImage::from_pixel(1920, 1080, Rgba([40, 80, 160, 255])));
        let tex = BackdropTexture::from_image(&src, BackdropSettings::ACRYLIC);
        let out = tex.sample_region((100.0, 50.0, 400.0, 200.0), 80, 40);
        assert_eq!(out.len(), 80 * 40 * 4);
        // Tint + darken still yields a bluish pixel.
        let (r, g, b, a) = (out[0], out[1], out[2], out[3]);
        assert!(b > r && a > 100 && a < 200, "rgba {r},{g},{b},{a}");
    }

    #[test]
    fn small_rgba_rejects_bad_input() {
        assert!(BackdropTexture::from_small_rgba(
            2,
            2,
            vec![0; 3],
            (16, 16),
            BackdropSettings::DARK
        )
        .is_none());
        assert!(BackdropTexture::from_small_rgba(
            2,
            2,
            vec![128; 16],
            (16, 16),
            BackdropSettings::DARK
        )
        .is_some());
    }
}
