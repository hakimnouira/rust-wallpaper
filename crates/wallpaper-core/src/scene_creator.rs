//! Procedural live-scene creator that generates a native OpenGL & HTML scene bundle.

use crate::scene_pkg::{
    write_scene_html_wrapper, CompiledObject, CompiledSceneBundle, SceneUserSettings,
};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

/// Visual generator pattern for custom scenes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScenePattern {
    #[default]
    Aurora,
    Starfield,
    NeonGrid,
    SunsetGradient,
    MinimalPulse,
}

impl ScenePattern {
    pub const ALL: [Self; 5] = [
        Self::Aurora,
        Self::Starfield,
        Self::NeonGrid,
        Self::SunsetGradient,
        Self::MinimalPulse,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Aurora => "Aurora Waves",
            Self::Starfield => "Deep Starfield",
            Self::NeonGrid => "Neon Horizon Grid",
            Self::SunsetGradient => "Sunset Gradient",
            Self::MinimalPulse => "Minimal Pulse",
        }
    }
}

/// Parameters for creating a custom procedural scene wallpaper.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneCreatorSpec {
    pub title: String,
    #[serde(default)]
    pub pattern: ScenePattern,
    #[serde(default = "default_primary")]
    pub primary_color: [u8; 3],
    #[serde(default = "default_secondary")]
    pub secondary_color: [u8; 3],
    #[serde(default = "default_one")]
    pub brightness: f32,
    #[serde(default = "default_one")]
    pub saturation: f32,
    #[serde(default = "default_one")]
    pub contrast: f32,
    #[serde(default = "default_one")]
    pub bloom_intensity: f32,
    #[serde(default = "default_one")]
    pub effect_speed: f32,
    #[serde(default = "default_one")]
    pub effect_intensity: f32,
    #[serde(default = "default_true")]
    pub parallax_enabled: bool,
}

fn default_primary() -> [u8; 3] {
    [40, 175, 255]
}
fn default_secondary() -> [u8; 3] {
    [135, 55, 220]
}
fn default_one() -> f32 {
    1.0
}
fn default_true() -> bool {
    true
}

impl Default for SceneCreatorSpec {
    fn default() -> Self {
        Self {
            title: "Custom Aurora Scene".into(),
            pattern: ScenePattern::Aurora,
            primary_color: default_primary(),
            secondary_color: default_secondary(),
            brightness: 1.0,
            saturation: 1.0,
            contrast: 1.0,
            bloom_intensity: 1.15,
            effect_speed: 1.0,
            effect_intensity: 1.0,
            parallax_enabled: true,
        }
    }
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let t = t.clamp(0.0, 1.0);
    (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8
}

fn render_procedural_bg(spec: &SceneCreatorSpec, width: u32, height: u32) -> RgbImage {
    let mut img = RgbImage::new(width, height);
    let [r1, g1, b1] = spec.primary_color;
    let [r2, g2, b2] = spec.secondary_color;

    for y in 0..height {
        let ny = y as f32 / height.max(1) as f32;
        for x in 0..width {
            let nx = x as f32 / width.max(1) as f32;
            let mix = match spec.pattern {
                ScenePattern::Aurora => {
                    let wave = ((nx * std::f32::consts::TAU).sin() * 0.16 + 0.45 - ny).abs();
                    (1.0 - (wave * 3.2).clamp(0.0, 1.0)) * 0.85 + ny * 0.15
                }
                ScenePattern::Starfield => {
                    let hash = ((x.wrapping_mul(73856093) ^ y.wrapping_mul(19349663)) % 997) as f32;
                    let star = if hash < 3.0 { 0.95 } else { 0.0 };
                    (ny * 0.25 + star).clamp(0.0, 1.0)
                }
                ScenePattern::NeonGrid => {
                    let horizon = (ny - 0.55).max(0.0);
                    let grid_x = ((nx * 18.0).fract() - 0.5).abs() < 0.04;
                    let grid_y = ((horizon * 22.0).fract() - 0.5).abs() < 0.05;
                    if ny > 0.55 && (grid_x || grid_y) {
                        0.9
                    } else {
                        (1.0 - (ny - 0.55).abs() * 2.0).clamp(0.08, 0.7)
                    }
                }
                ScenePattern::SunsetGradient => (1.0 - ny * 0.85 + (nx - 0.5).abs() * 0.1).clamp(0.0, 1.0),
                ScenePattern::MinimalPulse => {
                    let dx = nx - 0.5;
                    let dy = ny - 0.5;
                    let dist = (dx * dx + dy * dy).sqrt();
                    (1.0 - dist * 1.65).clamp(0.05, 1.0)
                }
            };

            let r = lerp_u8(r2 / 4, r1, mix);
            let g = lerp_u8(g2 / 4, g1, mix);
            let b = lerp_u8(b2 / 4, b1, mix);
            img.put_pixel(x, y, Rgb([r, g, b]));
        }
    }
    img
}

/// Generates a complete scene folder (background image, preview, bundle JSON, settings, and HTML wrapper)
/// and returns the path to `index.html` ready for `WallpaperLibrary::import`.
pub fn create_custom_scene_bundle(
    output_root: &Path,
    spec: &SceneCreatorSpec,
) -> Result<PathBuf, String> {
    let id = uuid::Uuid::new_v4().to_string();
    let dir = output_root.join(format!("custom_{id}"));
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create scene folder: {e}"))?;

    let width = 1280u32;
    let height = 720u32;
    let bg_img = render_procedural_bg(spec, width, height);
    let bg_path = dir.join("bg.png");
    DynamicImage::ImageRgb8(bg_img.clone())
        .save_with_format(&bg_path, ImageFormat::Png)
        .map_err(|e| format!("Failed to save scene background: {e}"))?;

    let thumb = DynamicImage::ImageRgb8(bg_img).resize_to_fill(
        480,
        270,
        image::imageops::FilterType::Triangle,
    );
    let thumb_path = dir.join("preview_thumb.jpg");
    thumb
        .save_with_format(&thumb_path, ImageFormat::Jpeg)
        .map_err(|e| format!("Failed to save scene preview: {e}"))?;

    let title = if spec.title.trim().is_empty() {
        spec.pattern.label().to_string()
    } else {
        spec.title.trim().to_string()
    };

    let bundle = CompiledSceneBundle {
        width,
        height,
        clear_color: [
            spec.secondary_color[0] as f32 / 255.0 * 0.15,
            spec.secondary_color[1] as f32 / 255.0 * 0.15,
            spec.secondary_color[2] as f32 / 255.0 * 0.15,
        ],
        parallax: spec.parallax_enabled,
        parallax_amount: if spec.parallax_enabled { 0.45 } else { 0.0 },
        has_clock: false,
        fonts: Vec::new(),
        objects: vec![CompiledObject {
            id: 1,
            parent: None,
            kind: "image".into(),
            name: title.clone(),
            visible: true,
            origin: [width as f32 / 2.0, height as f32 / 2.0, 0.0],
            size: Some([width as f32, height as f32]),
            scale: [1.0, 1.0, 1.0],
            angles: [0.0, 0.0, 0.0],
            alpha: 1.0,
            color: [1.0, 1.0, 1.0],
            blending: "normal".into(),
            texture: Some("bg.png".into()),
            texture_size: Some([width, height]),
            font_family: None,
            pointsize: 0.0,
            horizontalalign: "center".into(),
            verticalalign: "center".into(),
            padding: [0.0, 0.0],
            spacing: [0.0, 0.0],
            text_value: None,
            text_script: None,
            text_script_props: json!({}),
            text_binding: None,
            effects: Vec::new(),
        }],
        particles: Vec::new(),
        audio: Vec::new(),
    };

    let bundle_json = serde_json::to_string_pretty(&bundle)
        .map_err(|e| format!("Failed to serialize scene bundle: {e}"))?;
    fs::write(dir.join("scene_bundle.json"), bundle_json)
        .map_err(|e| format!("Failed to write scene_bundle.json: {e}"))?;

    let settings = SceneUserSettings {
        preset_name: "Custom".into(),
        color_tint: [
            (spec.primary_color[0] as f32 / 255.0).max(0.2),
            (spec.primary_color[1] as f32 / 255.0).max(0.2),
            (spec.primary_color[2] as f32 / 255.0).max(0.2),
        ],
        brightness: spec.brightness.clamp(0.3, 2.0),
        saturation: spec.saturation.clamp(0.0, 2.0),
        contrast: spec.contrast.clamp(0.5, 2.0),
        bloom_intensity: spec.bloom_intensity.clamp(0.0, 2.0),
        effect_speed: spec.effect_speed.clamp(0.25, 2.5),
        effect_intensity: spec.effect_intensity.clamp(0.0, 2.0),
        parallax_enabled: spec.parallax_enabled,
        ..Default::default()
    };
    let _ = settings.save_to_scene_dir(&dir);

    let meta = json!({
        "kind": "scene",
        "width": width,
        "height": height,
        "title": title,
        "has_clock": false,
        "preview": "preview_thumb.jpg"
    });
    fs::write(
        dir.join("scene_meta.json"),
        serde_json::to_string_pretty(&meta).unwrap_or_default(),
    )
    .map_err(|e| format!("Failed to write scene_meta.json: {e}"))?;

    write_scene_html_wrapper(&dir).map_err(|e| format!("Failed to write HTML wrapper: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_valid_custom_scene_bundle() {
        let root = std::env::temp_dir().join(format!("rw_scene_creator_{}", uuid::Uuid::new_v4()));
        let spec = SceneCreatorSpec {
            title: "Aurora Test".into(),
            pattern: ScenePattern::NeonGrid,
            ..Default::default()
        };
        let index_html = create_custom_scene_bundle(&root, &spec).unwrap();
        assert!(index_html.is_file());
        let dir = index_html.parent().unwrap();
        assert!(dir.join("bg.png").is_file());
        assert!(dir.join("preview_thumb.jpg").is_file());
        assert!(dir.join("scene_bundle.json").is_file());
        assert!(dir.join("scene_settings.json").is_file());

        let parsed: CompiledSceneBundle =
            serde_json::from_str(&fs::read_to_string(dir.join("scene_bundle.json")).unwrap())
                .unwrap();
        assert_eq!(parsed.width, 1280);
        assert_eq!(parsed.objects.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }
}
