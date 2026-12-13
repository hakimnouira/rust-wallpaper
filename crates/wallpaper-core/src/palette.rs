//! Dominant and accent color palette extraction from wallpaper thumbnails and images.

use image::imageops::FilterType;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// Dominant and vibrant accent RGB colors extracted from an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallpaperPalette {
    pub dominant_rgb: [u8; 3],
    pub accent_rgb: [u8; 3],
}

/// Computes Euclidean distance between two RGB triples in `[0.0, ~441.67]`.
pub fn color_distance(a: [u8; 3], b: [u8; 3]) -> f32 {
    let dr = a[0] as f32 - b[0] as f32;
    let dg = a[1] as f32 - b[1] as f32;
    let db = a[2] as f32 - b[2] as f32;
    (dr * dr + dg * dg + db * db).sqrt()
}

fn rgb_saturation(rgb: [u8; 3]) -> f32 {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    if max <= f32::EPSILON {
        0.0
    } else {
        (max - min) / max
    }
}

fn rgb_luma(rgb: [u8; 3]) -> f32 {
    0.2126 * rgb[0] as f32 + 0.7152 * rgb[1] as f32 + 0.0722 * rgb[2] as f32
}

/// Extracts dominant and vibrant accent RGB colors from an image file on disk.
pub fn extract_palette_from_image(path: &Path) -> Option<WallpaperPalette> {
    if !path.is_file() {
        return None;
    }
    let img = image::open(path).ok()?;
    let small = img.resize_exact(48, 48, FilterType::Triangle).to_rgb8();

    struct Bucket {
        count: u64,
        sum_r: u64,
        sum_g: u64,
        sum_b: u64,
    }

    let mut buckets: HashMap<(u8, u8, u8), Bucket> = HashMap::new();
    for pixel in small.pixels() {
        let [r, g, b] = pixel.0;
        let key = (r >> 4, g >> 4, b >> 4);
        let entry = buckets.entry(key).or_insert(Bucket {
            count: 0,
            sum_r: 0,
            sum_g: 0,
            sum_b: 0,
        });
        entry.count += 1;
        entry.sum_r += r as u64;
        entry.sum_g += g as u64;
        entry.sum_b += b as u64;
    }

    if buckets.is_empty() {
        return None;
    }

    let mut ranked: Vec<([u8; 3], u64)> = buckets
        .into_values()
        .map(|b| {
            let avg = [
                (b.sum_r / b.count) as u8,
                (b.sum_g / b.count) as u8,
                (b.sum_b / b.count) as u8,
            ];
            (avg, b.count)
        })
        .collect();

    ranked.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let dominant_rgb = ranked[0].0;

    // Choose a vibrant accent color; prefer buckets distinct from dominant when available.
    let mut best_accent = dominant_rgb;
    let mut best_accent_score = -1.0f32;
    for &(rgb, count) in &ranked {
        let sat = rgb_saturation(rgb);
        let luma = rgb_luma(rgb);
        let luma_weight = if (25.0..=235.0).contains(&luma) {
            1.0
        } else {
            0.35
        };
        let dist_bonus = if color_distance(rgb, dominant_rgb) >= 60.0 {
            1.45
        } else {
            0.8
        };
        let score = (sat + 0.05) * (count as f32).sqrt() * luma_weight * dist_bonus;
        if score > best_accent_score {
            best_accent_score = score;
            best_accent = rgb;
        }
    }

    Some(WallpaperPalette {
        dominant_rgb,
        accent_rgb: best_accent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgb, RgbImage};
    use std::fs;

    #[test]
    fn color_distance_is_symmetric_and_ordered() {
        assert_eq!(color_distance([10, 20, 30], [10, 20, 30]), 0.0);
        let near = color_distance([20, 100, 220], [30, 110, 210]);
        let far = color_distance([20, 100, 220], [240, 40, 20]);
        assert!(near < far);
        assert!(
            (color_distance([10, 50, 200], [200, 50, 10])
                - color_distance([200, 50, 10], [10, 50, 200]))
            .abs()
                < 1e-5
        );
    }

    #[test]
    fn extracts_dominant_and_accent_from_image() {
        let root = std::env::temp_dir().join(format!("rw_palette_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let img_path = root.join("sample.png");

        let mut img = RgbImage::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                if y < 50 {
                    // Dominant muted navy
                    img.put_pixel(x, y, Rgb([24, 48, 96]));
                } else {
                    // Vibrant coral accent band
                    img.put_pixel(x, y, Rgb([250, 90, 40]));
                }
            }
        }
        img.save_with_format(&img_path, ImageFormat::Png).unwrap();

        let pal = extract_palette_from_image(&img_path).unwrap();
        assert!(
            color_distance(pal.dominant_rgb, [24, 48, 96]) < 20.0,
            "unexpected dominant {:?}",
            pal.dominant_rgb
        );
        assert!(
            color_distance(pal.accent_rgb, [250, 90, 40]) < 35.0,
            "unexpected accent {:?}",
            pal.accent_rgb
        );
        assert!(extract_palette_from_image(&root.join("missing.png")).is_none());

        let _ = fs::remove_dir_all(&root);
    }
}
