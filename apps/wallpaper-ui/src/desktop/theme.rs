//! Lightweight UI theming. Theme state lives in the UI process only: applying a
//! theme is a few egui style assignments, so changing colors never touches the
//! daemon's playback loop or adds per-frame IPC work.

use eframe::egui;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreset {
    Midnight,
    Graphite,
    Aurora,
    Ember,
    Frost,
    Custom,
}

impl ThemePreset {
    pub const ALL: [Self; 6] = [
        Self::Midnight,
        Self::Graphite,
        Self::Aurora,
        Self::Ember,
        Self::Frost,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Midnight => "Midnight (blue)",
            Self::Graphite => "Graphite (neutral)",
            Self::Aurora => "Aurora (teal)",
            Self::Ember => "Ember (warm)",
            Self::Frost => "Frost (soft light)",
            Self::Custom => "Custom",
        }
    }

    fn palette(self) -> Option<(&'static str, &'static str, bool)> {
        match self {
            Self::Midnight => Some(("#7C7CFF", "#0A0B0E", true)),
            Self::Graphite => Some(("#38BDF8", "#121214", true)),
            Self::Aurora => Some(("#10B981", "#0D1514", true)),
            Self::Ember => Some(("#F59E0B", "#171412", true)),
            Self::Frost => Some(("#2563EB", "#DCE4EE", false)),
            Self::Custom => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiTheme {
    pub preset: ThemePreset,
    pub accent: String,
    pub background: String,
    pub dark_mode: bool,
    pub scale: f32,
}

impl Default for UiTheme {
    fn default() -> Self {
        Self {
            preset: ThemePreset::Midnight,
            accent: "#7C7CFF".into(),
            background: "#0A0B0E".into(),
            dark_mode: true,
            scale: 1.0,
        }
    }
}

impl UiTheme {
    pub fn load() -> Self {
        let Some(path) = config_path() else {
            return Self::default();
        };
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        let mut theme: Self = serde_json::from_slice(&bytes).unwrap_or_default();
        theme.sync_from_preset();
        theme
    }

    /// Synchronizes stored hex colors and polarity with the selected built-in preset.
    /// Does nothing for `ThemePreset::Custom`.
    pub fn sync_from_preset(&mut self) {
        if let Some((accent, background, dark)) = self.preset.palette() {
            self.accent = accent.into();
            self.background = background.into();
            self.dark_mode = dark;
        }
    }

    pub fn save(&self) {
        let Some(path) = config_path() else {
            return;
        };
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            write_file_atomic(&path, &bytes);
        }
    }

    /// Resolves preset colors into concrete values. Custom themes use the stored hex.
    pub fn colors(&self) -> (egui::Color32, egui::Color32, bool) {
        if let Some((accent, background, dark)) = self.preset.palette() {
            return (parse_hex(accent), parse_hex(background), dark);
        }
        (
            parse_hex(&self.accent),
            parse_hex(&self.background),
            self.dark_mode,
        )
    }

    /// Applies the theme once. Called on startup and only when the user changes it.
    pub fn apply(&self, ctx: &egui::Context) {
        let (accent, background, dark) = self.colors();
        let mut visuals = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };

        let border = if dark {
            shade(background, 0.16)
        } else {
            egui::Color32::from_rgb(186, 198, 214)
        };
        let raised = if dark {
            shade(background, 0.05)
        } else {
            egui::Color32::from_rgb(245, 248, 252)
        };
        let sunken = if dark {
            shade(background, -0.07)
        } else {
            egui::Color32::from_rgb(224, 231, 241)
        };
        let text = primary_text(self);
        let muted = secondary_text(self);

        visuals.panel_fill = background;
        visuals.window_fill = background;
        visuals.faint_bg_color = raised;
        visuals.extreme_bg_color = sunken;
        visuals.code_bg_color = sunken;
        visuals.hyperlink_color = accent;
        visuals.warn_fg_color = warning_color(self);
        visuals.error_fg_color = danger_color(self);
        let _ = muted;
        visuals.selection.bg_fill = if dark {
            shade(accent, -0.30)
        } else {
            mix(accent, egui::Color32::WHITE, 0.72)
        };
        visuals.selection.stroke.color = accent;

        visuals.widgets.noninteractive.bg_fill = raised;
        visuals.widgets.noninteractive.weak_bg_fill = raised;
        visuals.widgets.noninteractive.bg_stroke.color = border;
        visuals.widgets.noninteractive.fg_stroke.color = text;

        visuals.widgets.inactive.weak_bg_fill = raised;
        visuals.widgets.inactive.bg_fill = raised;
        visuals.widgets.inactive.bg_stroke.color = border;
        visuals.widgets.inactive.fg_stroke.color = text;

        visuals.widgets.hovered.weak_bg_fill = if dark {
            shade(accent, -0.42)
        } else {
            mix(accent, egui::Color32::WHITE, 0.80)
        };
        visuals.widgets.hovered.bg_fill = if dark {
            shade(accent, -0.38)
        } else {
            mix(accent, egui::Color32::WHITE, 0.74)
        };
        visuals.widgets.hovered.bg_stroke.color = accent;
        visuals.widgets.hovered.fg_stroke.color = text;

        visuals.widgets.active.weak_bg_fill = if dark {
            shade(accent, -0.26)
        } else {
            mix(accent, egui::Color32::WHITE, 0.64)
        };
        visuals.widgets.active.bg_fill = if dark {
            shade(accent, -0.22)
        } else {
            mix(accent, egui::Color32::WHITE, 0.58)
        };
        visuals.widgets.active.bg_stroke.color = accent;
        visuals.widgets.active.fg_stroke.color = text;

        visuals.widgets.open = visuals.widgets.hovered;

        visuals.window_rounding = egui::Rounding::same(10.0);
        visuals.menu_rounding = egui::Rounding::same(8.0);
        visuals.widgets.noninteractive.rounding = egui::Rounding::same(6.0);
        visuals.widgets.inactive.rounding = egui::Rounding::same(6.0);
        visuals.widgets.hovered.rounding = egui::Rounding::same(6.0);
        visuals.widgets.active.rounding = egui::Rounding::same(6.0);
        visuals.widgets.open.rounding = egui::Rounding::same(6.0);

        ctx.set_visuals(visuals);
        ctx.set_zoom_factor(self.scale.clamp(0.8, 1.3));
        ctx.style_mut(|s| {
            s.spacing.item_spacing = egui::vec2(10.0, 8.0);
            s.spacing.button_padding = egui::vec2(12.0, 6.0);
            s.spacing.window_margin = egui::Margin::same(16.0);
        });
    }
}

/// Background fill color used by raised card surfaces.
pub fn card_fill(theme: &UiTheme) -> egui::Color32 {
    let (_, _background, dark) = theme.colors();
    if dark {
        egui::Color32::from_rgb(18, 20, 28)
    } else {
        egui::Color32::from_rgb(245, 248, 252)
    }
}

/// Raised surface used for cards, settings groups and status tiles.
pub fn card_frame(theme: &UiTheme) -> egui::Frame {
    let (_, _background, dark) = theme.colors();
    egui::Frame::none()
        .fill(card_fill(theme))
        .stroke(egui::Stroke::new(
            1.0_f32,
            if dark {
                egui::Color32::from_rgb(29, 33, 45)
            } else {
                egui::Color32::from_rgb(186, 198, 214)
            },
        ))
        .rounding(egui::Rounding::same(10.0))
        .inner_margin(egui::Margin::same(14.0))
        .outer_margin(egui::Margin::same(2.0))
}

/// Quieter surface for secondary content such as filters or helper text.
#[allow(dead_code)]
pub fn subtle_frame(theme: &UiTheme) -> egui::Frame {
    let (_, _background, dark) = theme.colors();
    egui::Frame::none()
        .fill(if dark {
            egui::Color32::from_rgb(14, 16, 22)
        } else {
            egui::Color32::from_rgb(226, 233, 242)
        })
        .stroke(egui::Stroke::new(
            1.0_f32,
            if dark {
                egui::Color32::from_rgb(29, 33, 45)
            } else {
                egui::Color32::from_rgb(192, 204, 220)
            },
        ))
        .rounding(egui::Rounding::same(10.0))
        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
        .outer_margin(egui::Margin::symmetric(0.0, 3.0))
}

pub fn accent_color(theme: &UiTheme) -> egui::Color32 {
    theme.colors().0
}

pub fn soft_accent(theme: &UiTheme) -> egui::Color32 {
    let (accent, _, dark) = theme.colors();
    if dark {
        shade(accent, -0.48)
    } else {
        mix(accent, egui::Color32::WHITE, 0.82)
    }
}

pub fn primary_text(theme: &UiTheme) -> egui::Color32 {
    let (_, _, dark) = theme.colors();
    if dark {
        egui::Color32::from_rgb(236, 240, 246)
    } else {
        egui::Color32::from_rgb(18, 24, 38)
    }
}

pub fn secondary_text(theme: &UiTheme) -> egui::Color32 {
    let (_, _, dark) = theme.colors();
    if dark {
        egui::Color32::from_rgb(148, 163, 184)
    } else {
        egui::Color32::from_rgb(71, 85, 105)
    }
}

pub fn chip_fill(theme: &UiTheme, active: bool) -> egui::Color32 {
    let (_, _, dark) = theme.colors();
    if active {
        soft_accent(theme)
    } else if dark {
        egui::Color32::from_rgb(24, 27, 36)
    } else {
        egui::Color32::from_rgb(226, 233, 242)
    }
}

pub fn chip_stroke(theme: &UiTheme, active: bool) -> egui::Color32 {
    let (accent, _, dark) = theme.colors();
    if active {
        accent
    } else if dark {
        egui::Color32::from_rgb(42, 47, 62)
    } else {
        egui::Color32::from_rgb(186, 198, 214)
    }
}

#[allow(dead_code)]
pub fn badge_fill(theme: &UiTheme) -> egui::Color32 {
    let (_, _, dark) = theme.colors();
    if dark {
        egui::Color32::from_rgb(26, 31, 44)
    } else {
        egui::Color32::from_rgb(219, 228, 240)
    }
}

pub fn success_color(theme: &UiTheme) -> egui::Color32 {
    let (_, _, dark) = theme.colors();
    if dark {
        egui::Color32::from_rgb(34, 197, 94)
    } else {
        egui::Color32::from_rgb(21, 128, 61)
    }
}

pub fn warning_color(theme: &UiTheme) -> egui::Color32 {
    let (_, _, dark) = theme.colors();
    if dark {
        egui::Color32::from_rgb(245, 158, 11)
    } else {
        egui::Color32::from_rgb(180, 83, 9)
    }
}

pub fn danger_color(theme: &UiTheme) -> egui::Color32 {
    let (_, _, dark) = theme.colors();
    if dark {
        egui::Color32::from_rgb(239, 68, 68)
    } else {
        egui::Color32::from_rgb(185, 28, 28)
    }
}

pub fn monitor_fill(theme: &UiTheme, selected: bool, primary: bool) -> egui::Color32 {
    let (accent, background, dark) = theme.colors();
    if selected {
        mix(accent, background, if dark { 0.45 } else { 0.68 })
    } else if primary {
        mix(accent, background, if dark { 0.78 } else { 0.84 })
    } else {
        shade(background, if dark { 0.08 } else { -0.05 })
    }
}

#[allow(dead_code)]
pub fn muted_color(theme: &UiTheme) -> egui::Color32 {
    secondary_text(theme)
}

fn config_path() -> Option<std::path::PathBuf> {
    let app_data = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("APPDATA"))?;
    Some(
        std::path::PathBuf::from(app_data)
            .join("RustWallpaper")
            .join("ui-theme.json"),
    )
}

fn default_icons_hotkey() -> String {
    "H".into()
}

fn default_profile_hotkey() -> String {
    "P".into()
}

fn default_language() -> String {
    "en".into()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    pub hotkey_next_char: String,
    pub hotkey_pause_char: String,
    pub hotkey_mute_char: String,
    #[serde(default = "default_icons_hotkey")]
    pub hotkey_icons_char: String,
    #[serde(default = "default_profile_hotkey")]
    pub hotkey_profile_char: String,
    #[serde(default = "default_language")]
    pub language: String,
    pub view_mode_list: bool,
    pub thumb_scale: u8,
    pub master_volume: u32,
    pub master_muted: bool,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            hotkey_next_char: "N".into(),
            hotkey_pause_char: "W".into(),
            hotkey_mute_char: "M".into(),
            hotkey_icons_char: "H".into(),
            hotkey_profile_char: "P".into(),
            language: "en".into(),
            view_mode_list: false,
            thumb_scale: 1,
            master_volume: 100,
            master_muted: false,
        }
    }
}

impl UiPrefs {
    fn prefs_path() -> Option<std::path::PathBuf> {
        let app_data = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("APPDATA"))?;
        Some(
            std::path::PathBuf::from(app_data)
                .join("RustWallpaper")
                .join("ui-prefs.json"),
        )
    }

    pub fn load() -> Self {
        let Some(path) = Self::prefs_path() else {
            return Self::default();
        };
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::prefs_path() else {
            return;
        };
        if let Ok(bytes) = serde_json::to_vec_pretty(self) {
            write_file_atomic(&path, &bytes);
        }
    }
}

fn write_file_atomic(path: &std::path::Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::write(path, bytes);
        let _ = std::fs::remove_file(&tmp);
    }
}

fn parse_hex(value: &str) -> egui::Color32 {
    let value = value.trim().trim_start_matches('#');
    if value.len() != 6 {
        return egui::Color32::from_gray(40);
    }
    let Ok(r) = u8::from_str_radix(&value[0..2], 16) else {
        return egui::Color32::from_gray(40);
    };
    let Ok(g) = u8::from_str_radix(&value[2..4], 16) else {
        return egui::Color32::from_gray(40);
    };
    let Ok(b) = u8::from_str_radix(&value[4..6], 16) else {
        return egui::Color32::from_gray(40);
    };
    egui::Color32::from_rgb(r, g, b)
}

pub fn color_to_hex(color: egui::Color32) -> String {
    let [r, g, b, _] = color.to_array();
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn mix(from: egui::Color32, to: egui::Color32, amount: f32) -> egui::Color32 {
    let [r1, g1, b1, a1] = from.to_array();
    let [r2, g2, b2, a2] = to.to_array();
    let t = amount.clamp(0.0, 1.0);
    let channel = |a: u8, b: u8| -> u8 {
        (a as f32 + (b as f32 - a as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    egui::Color32::from_rgba_premultiplied(
        channel(r1, r2),
        channel(g1, g2),
        channel(b1, b2),
        channel(a1, a2),
    )
}

/// Mixes a color towards white (`amount > 0`) or black (`amount < 0`).
fn shade(color: egui::Color32, amount: f32) -> egui::Color32 {
    let [r, g, b, a] = color.to_array();
    let target = if amount >= 0.0 { 255.0 } else { 0.0 };
    let t = amount.abs().clamp(0.0, 1.0);
    let channel = |value: u8| -> u8 {
        (value as f32 + (target - value as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    egui::Color32::from_rgba_premultiplied(channel(r), channel(g), channel(b), a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_from_preset_repairs_mismatched_light_preset() {
        let mut theme = UiTheme {
            preset: ThemePreset::Frost,
            accent: "#7C7CFF".into(),
            background: "#0A0B0E".into(),
            dark_mode: true,
            scale: 1.1,
        };
        theme.sync_from_preset();
        assert!(!theme.dark_mode);
        assert_eq!(theme.accent, "#2563EB");
        assert_eq!(theme.background, "#DCE4EE");
        assert!((theme.scale - 1.1).abs() < f32::EPSILON);
    }

    #[test]
    fn sync_from_preset_preserves_custom_theme() {
        let mut theme = UiTheme {
            preset: ThemePreset::Custom,
            accent: "#FF5500".into(),
            background: "#F0F2F5".into(),
            dark_mode: false,
            scale: 0.95,
        };
        theme.sync_from_preset();
        assert!(!theme.dark_mode);
        assert_eq!(theme.accent, "#FF5500");
        assert_eq!(theme.background, "#F0F2F5");
    }

    #[test]
    fn write_file_atomic_round_trips_json() {
        let dir = std::env::temp_dir().join(format!("rw-theme-test-{}", std::process::id()));
        let path = dir.join("ui-theme.json");
        let theme = UiTheme {
            preset: ThemePreset::Frost,
            accent: "#2563EB".into(),
            background: "#DCE4EE".into(),
            dark_mode: false,
            scale: 1.05,
        };
        let bytes = serde_json::to_vec_pretty(&theme).unwrap();
        write_file_atomic(&path, &bytes);
        let loaded: UiTheme = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(loaded, theme);
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
