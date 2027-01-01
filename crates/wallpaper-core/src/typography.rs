//! Typography system for desktop widgets & scenes.
//!
//! Widgets and scenes declare text in terms of a small, platform-independent vocabulary:
//! a [`FontFamily`] (Inter, Inter Display or JetBrains Mono), a [`FontWeight`] (100–900)
//! and optional tracking (letter-spacing in em). The renderer maps this onto the bundled
//! OFL font faces in `wallpaper-windows/assets/fonts`. Everything here is pure data so it
//! can be unit-tested anywhere and edited from JSON widget packs.

use serde::{Deserialize, Serialize};

/// Bundled font family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FontFamily {
    /// Inter — UI text (OFL 1.1, rsms/inter).
    Inter,
    /// Inter Display — headlines & large numerals with tighter sidebearings.
    InterDisplay,
    /// JetBrains Mono — monospace (OFL 1.1, JetBrains).
    JetBrainsMono,
}

impl FontFamily {
    pub const ALL: [Self; 3] = [Self::Inter, Self::InterDisplay, Self::JetBrainsMono];

    /// Parses `"inter"`, `"inter display"`, `"inter-display"`, `"mono"`, `"jetbrains"`, `"segoe"`…
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().replace(' ', "-").as_str() {
            "inter" | "sans" | "segoe" | "segoe-ui" => Some(Self::Inter),
            "inter-display" | "display" | "headline" => Some(Self::InterDisplay),
            "jetbrains-mono" | "jetbrains" | "mono" | "code" => Some(Self::JetBrainsMono),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Inter => "Inter",
            Self::InterDisplay => "Inter Display",
            Self::JetBrainsMono => "JetBrains Mono",
        }
    }

    /// CSS font stack for the HTML/CSS export (bundled faces first, then web fallbacks).
    pub fn css_stack(self) -> &'static str {
        match self {
            Self::Inter => "'Inter', 'Segoe UI Variable', 'Segoe UI', system-ui, sans-serif",
            Self::InterDisplay => {
                "'Inter Display', 'Inter', 'Segoe UI Variable Display', system-ui, sans-serif"
            }
            Self::JetBrainsMono => "'JetBrains Mono', 'Cascadia Code', Consolas, monospace",
        }
    }
}

/// Font weight on the standard 100–900 scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum FontWeight {
    Thin,
    ExtraLight,
    Light,
    Regular,
    Medium,
    SemiBold,
    Bold,
    ExtraBold,
    Black,
}

impl FontWeight {
    pub const ALL: [Self; 9] = [
        Self::Thin,
        Self::ExtraLight,
        Self::Light,
        Self::Regular,
        Self::Medium,
        Self::SemiBold,
        Self::Bold,
        Self::ExtraBold,
        Self::Black,
    ];

    pub const fn value(self) -> u16 {
        match self {
            Self::Thin => 100,
            Self::ExtraLight => 200,
            Self::Light => 300,
            Self::Regular => 400,
            Self::Medium => 500,
            Self::SemiBold => 600,
            Self::Bold => 700,
            Self::ExtraBold => 800,
            Self::Black => 900,
        }
    }

    pub const fn from_value(value: u16) -> Self {
        match value {
            v if v < 150 => Self::Thin,
            v if v < 250 => Self::ExtraLight,
            v if v < 350 => Self::Light,
            v if v <= 450 => Self::Regular,
            v if v < 550 => Self::Medium,
            v if v <= 650 => Self::SemiBold,
            v if v < 750 => Self::Bold,
            v if v < 850 => Self::ExtraBold,
            _ => Self::Black,
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value
            .trim()
            .to_ascii_lowercase()
            .replace(['_', '-', ' '], "")
            .as_str()
        {
            "100" | "thin" => Some(Self::Thin),
            "200" | "extralight" | "ultralight" => Some(Self::ExtraLight),
            "300" | "light" => Some(Self::Light),
            "400" | "normal" | "regular" | "book" => Some(Self::Regular),
            "500" | "medium" => Some(Self::Medium),
            "600" | "semibold" | "demibold" => Some(Self::SemiBold),
            "700" | "bold" => Some(Self::Bold),
            "800" | "extrabold" | "heavy" => Some(Self::ExtraBold),
            "900" | "black" => Some(Self::Black),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Thin => "Thin",
            Self::ExtraLight => "Extra Light",
            Self::Light => "Light",
            Self::Regular => "Regular",
            Self::Medium => "Medium",
            Self::SemiBold => "Semi Bold",
            Self::Bold => "Bold",
            Self::ExtraBold => "Extra Bold",
            Self::Black => "Black",
        }
    }
}

/// A fully specified text style (sizes are logical px on a 1920×1080 design canvas).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub family: FontFamily,
    pub weight: FontWeight,
    pub size: f32,
    /// Letter-spacing in em (e.g. `0.08` = 8% of font size). Negative tightens.
    pub tracking: f32,
    /// Line height as a multiple of `size`.
    pub line_height: f32,
}

impl TextStyle {
    pub const fn new(family: FontFamily, weight: FontWeight, size: f32) -> Self {
        Self {
            family,
            weight,
            size,
            tracking: 0.0,
            line_height: 1.2,
        }
    }

    pub const fn with_tracking(mut self, tracking: f32) -> Self {
        self.tracking = tracking;
        self
    }

    pub const fn with_line_height(mut self, line_height: f32) -> Self {
        self.line_height = line_height;
        self
    }

    /// Same style with size multiplied by `factor` (for monitor / user scaling).
    pub fn scaled(&self, factor: f32) -> Self {
        let f = factor.clamp(0.1, 8.0);
        Self {
            size: self.size * f,
            ..*self
        }
    }

    /// Applies optional JSON overrides coming from an [`crate::eww_layout::EwwStyle`].
    pub fn with_overrides(
        self,
        family: Option<&str>,
        weight: Option<u16>,
        tracking: Option<f32>,
    ) -> Self {
        let mut out = self;
        if let Some(f) = family.and_then(FontFamily::parse) {
            out.family = f;
        }
        if let Some(w) = weight {
            out.weight = FontWeight::from_value(w);
        }
        if let Some(t) = tracking {
            out.tracking = t.clamp(-0.2, 1.0);
        }
        out
    }
}

/// Named type scale (Atrium / Material 3 inspired) for consistent hierarchy across scenes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TypeScale {
    /// Huge display numerals (e.g. `18:28`), thin, tight tracking.
    pub display_xl: TextStyle,
    /// Large display numerals (e.g. `10|43` AM/PM split, `35°C`).
    pub display_lg: TextStyle,
    /// Medium display numerals (e.g. `21 | 06`).
    pub display_md: TextStyle,
    /// Card title (e.g. `AestheticArch`, `Clear Sky`).
    pub title: TextStyle,
    /// Body text.
    pub body: TextStyle,
    /// Small label / caption.
    pub caption: TextStyle,
    /// Uppercase tracked overline (e.g. `SYSTEM MONITOR`).
    pub overline: TextStyle,
    /// Monospace (spec cards, terminals).
    pub mono: TextStyle,
}

impl Default for TypeScale {
    fn default() -> Self {
        Self::standard()
    }
}

impl TypeScale {
    /// The standard scene type scale (AestheticArch-style Tokyo / Axarva / Nord look).
    pub const fn standard() -> Self {
        Self {
            display_xl: TextStyle {
                family: FontFamily::InterDisplay,
                weight: FontWeight::Light,
                size: 56.0,
                tracking: -0.02,
                line_height: 1.0,
            },
            display_lg: TextStyle {
                family: FontFamily::InterDisplay,
                weight: FontWeight::Light,
                size: 44.0,
                tracking: -0.015,
                line_height: 1.0,
            },
            display_md: TextStyle {
                family: FontFamily::InterDisplay,
                weight: FontWeight::Light,
                size: 30.0,
                tracking: -0.01,
                line_height: 1.05,
            },
            title: TextStyle {
                family: FontFamily::InterDisplay,
                weight: FontWeight::SemiBold,
                size: 16.0,
                tracking: -0.005,
                line_height: 1.25,
            },
            body: TextStyle {
                family: FontFamily::Inter,
                weight: FontWeight::Regular,
                size: 12.5,
                tracking: 0.0,
                line_height: 1.35,
            },
            caption: TextStyle {
                family: FontFamily::Inter,
                weight: FontWeight::Regular,
                size: 11.0,
                tracking: 0.01,
                line_height: 1.3,
            },
            overline: TextStyle {
                family: FontFamily::Inter,
                weight: FontWeight::SemiBold,
                size: 10.0,
                tracking: 0.08,
                line_height: 1.2,
            },
            mono: TextStyle {
                family: FontFamily::JetBrainsMono,
                weight: FontWeight::Regular,
                size: 11.5,
                tracking: 0.0,
                line_height: 1.45,
            },
        }
    }

    /// Scales every step (used to adapt a 1920×1080 canvas to another monitor).
    pub fn scaled(&self, factor: f32) -> Self {
        Self {
            display_xl: self.display_xl.scaled(factor),
            display_lg: self.display_lg.scaled(factor),
            display_md: self.display_md.scaled(factor),
            title: self.title.scaled(factor),
            body: self.body.scaled(factor),
            caption: self.caption.scaled(factor),
            overline: self.overline.scaled(factor),
            mono: self.mono.scaled(factor),
        }
    }
}

/// Splits a `HH:MM` style string into `(lead, trail)` so scenes can render the leading
/// digits large/thin and the trailing digits smaller & offset (AestheticArch style).
pub fn split_time(time: &str) -> (&str, &str) {
    match time.find(':') {
        Some(idx) => (&time[..idx], &time[idx + 1..]),
        None => (time, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_families_and_weights() {
        assert_eq!(
            FontFamily::parse("Inter Display"),
            Some(FontFamily::InterDisplay)
        );
        assert_eq!(
            FontFamily::parse("inter-display"),
            Some(FontFamily::InterDisplay)
        );
        assert_eq!(
            FontFamily::parse("jetbrains"),
            Some(FontFamily::JetBrainsMono)
        );
        assert_eq!(FontFamily::parse("comic"), None);
        assert_eq!(FontWeight::parse("600"), Some(FontWeight::SemiBold));
        assert_eq!(FontWeight::parse("SemiBold"), Some(FontWeight::SemiBold));
        assert_eq!(FontWeight::from_value(450), FontWeight::Regular);
        assert_eq!(FontWeight::from_value(650), FontWeight::SemiBold);
        assert_eq!(FontWeight::Bold.value(), 700);
    }

    #[test]
    fn type_scale_scales_and_overrides() {
        let s = TypeScale::standard().scaled(0.75);
        assert!((s.display_xl.size - 42.0).abs() < 0.001);
        let b = s.body.with_overrides(Some("mono"), Some(700), Some(0.1));
        assert_eq!(b.family, FontFamily::JetBrainsMono);
        assert_eq!(b.weight, FontWeight::Bold);
        assert!((b.tracking - 0.1).abs() < 1e-6);
    }

    #[test]
    fn splits_time() {
        assert_eq!(split_time("18:28"), ("18", "28"));
        assert_eq!(split_time("1800"), ("1800", ""));
    }
}
