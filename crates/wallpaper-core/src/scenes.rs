//! Full-monitor widget *scenes*: named multi-zone layouts that place several
//! desktop widgets (packs like `tokyo_rail` / `tokyo_dashboard`, or native
//! widgets like the clock) at the same relative spots on any monitor.
//!
//! Placements are authored on a 1920×1080 reference canvas. [`resolve_scene`]
//! scales every widget by `min(mon_w / 1920, mon_h / 1080)` (clamped so tiny
//! monitors stay readable and 4K monitors don't blow up RAM) and anchors each
//! widget to its edge, so a scene looks the same at 1366×768, 1080p, 1440p
//! or 4K without hand-tuning.

use serde::{Deserialize, Serialize};

use crate::eww_layout::builtin_eww_pack;
use crate::widgets::{DesktopWidgetKind, WidgetBackdrop, WidgetThemePreset};

/// Reference canvas the placements are authored on.
pub const SCENE_CANVAS: (f32, f32) = (1920.0, 1080.0);

/// Where a widget sticks on the monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl Anchor {
    /// Horizontal alignment: 0 = left, 0.5 = center, 1 = right.
    pub fn align_x(self) -> f32 {
        match self {
            Self::TopLeft | Self::Left | Self::BottomLeft => 0.0,
            Self::Top | Self::Center | Self::Bottom => 0.5,
            Self::TopRight | Self::Right | Self::BottomRight => 1.0,
        }
    }

    /// Vertical alignment: 0 = top, 0.5 = center, 1 = bottom.
    pub fn align_y(self) -> f32 {
        match self {
            Self::TopLeft | Self::Top | Self::TopRight => 0.0,
            Self::Left | Self::Center | Self::Right => 0.5,
            Self::BottomLeft | Self::Bottom | Self::BottomRight => 1.0,
        }
    }
}

/// One widget in a scene, positioned on the 1920×1080 canvas.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub kind: DesktopWidgetKind,
    pub anchor: Anchor,
    /// Offset from the anchored edge in canvas px (positive = inward/right/down).
    pub dx: f32,
    pub dy: f32,
    /// Extra per-widget scale multiplier on top of the monitor scale.
    pub scale: f32,
}

impl Placement {
    pub const fn new(kind: DesktopWidgetKind, anchor: Anchor, dx: f32, dy: f32) -> Self {
        Self {
            kind,
            anchor,
            dx,
            dy,
            scale: 1.0,
        }
    }

    pub const fn scaled(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }
}

/// A named, applyable full-desktop layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScenePreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub preset: WidgetThemePreset,
    pub backdrop: WidgetBackdrop,
    pub auto_theme: bool,
    pub light_mode: bool,
    pub placements: Vec<Placement>,
    /// Browser filter chips (`"dark"`, `"glass"`, `"minimal"`, `"windows"`...).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Upstream project the look is based on (`"owner/repo"`), shown on the card.
    #[serde(default)]
    pub source: String,
}

/// A placement resolved to real monitor pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedPlacement {
    pub kind: DesktopWidgetKind,
    /// Top-left position in monitor-local physical px.
    pub x: i32,
    pub y: i32,
    /// Effective widget scale (canvas scale × placement scale).
    pub scale: f32,
    /// Widget size in physical px at `scale`.
    pub size: (f32, f32),
}

/// Global scene scale for a monitor: `min(w/1920, h/1080)`, clamped to 0.55..=2.0.
pub fn scene_scale(mon_w: u32, mon_h: u32) -> f32 {
    let s = (mon_w.max(1) as f32 / SCENE_CANVAS.0).min(mon_h.max(1) as f32 / SCENE_CANVAS.1);
    s.clamp(0.55, 2.0)
}

/// Base (scale 1.0) size of a widget kind in logical px, used by scene layouts.
/// Pack-rendered widgets report their pack canvas size.
pub fn reference_size(kind: DesktopWidgetKind) -> (f32, f32) {
    if let Some(id) = kind.eww_pack_id() {
        if let Some(pack) = builtin_eww_pack(id) {
            return (pack.width as f32, pack.height as f32);
        }
    }
    match kind {
        DesktopWidgetKind::Clock => (290.0, 146.0),
        DesktopWidgetKind::SystemMonitor => (300.0, 214.0),
        DesktopWidgetKind::Weather => (280.0, 136.0),
        DesktopWidgetKind::UptimeBattery => (280.0, 132.0),
        DesktopWidgetKind::MediaPlayer => (388.0, 152.0),
        DesktopWidgetKind::AudioVisualizer => (360.0, 128.0),
        DesktopWidgetKind::CircularRings => (320.0, 128.0),
        DesktopWidgetKind::QuickActions => (320.0, 96.0),
        DesktopWidgetKind::StorageNetwork => (320.0, 214.0),
        DesktopWidgetKind::Greeting => (300.0, 88.0),
        _ => (300.0, 160.0),
    }
}

/// Resolves every placement of `scene` for a `mon_w × mon_h` monitor.
pub fn resolve_scene(scene: &ScenePreset, mon_w: u32, mon_h: u32) -> Vec<ResolvedPlacement> {
    resolve_scene_in(scene, 0, 0, mon_w, mon_h)
}

/// Like [`resolve_scene`], but for a monitor whose top-left corner sits at
/// `(ox, oy)` in virtual-desktop px. Pass the monitor *work area* so bottom-anchored
/// widgets (docks, dashboards) stay above the Windows taskbar.
pub fn resolve_scene_in(
    scene: &ScenePreset,
    ox: i32,
    oy: i32,
    mon_w: u32,
    mon_h: u32,
) -> Vec<ResolvedPlacement> {
    let gs = scene_scale(mon_w, mon_h);
    scene
        .placements
        .iter()
        .map(|p| {
            let (bw, bh) = reference_size(p.kind);
            // Fit-to-monitor: never let a widget (e.g. a full-width bar pack)
            // grow past the monitor at any DPI or saved scale.
            let fit = if bw > 0.0 && bh > 0.0 {
                (mon_w as f32 / bw).min(mon_h as f32 / bh)
            } else {
                3.0
            };
            let scale = (gs * p.scale).min(fit).clamp(0.4, 3.0);
            let (w, h) = (bw * scale, bh * scale);
            let x = p.anchor.align_x() * (mon_w as f32 - w) + p.dx * gs;
            let y = p.anchor.align_y() * (mon_h as f32 - h) + p.dy * gs;
            ResolvedPlacement {
                kind: p.kind,
                x: ox + x.round() as i32,
                y: oy + y.round() as i32,
                scale,
                size: (w, h),
            }
        })
        .collect()
}

const fn p(kind: DesktopWidgetKind, anchor: Anchor, dx: f32, dy: f32) -> Placement {
    Placement::new(kind, anchor, dx, dy)
}

/// Built-in full-desktop scenes.
pub fn builtin_scenes() -> Vec<ScenePreset> {
    use Anchor::*;
    use DesktopWidgetKind as K;
    vec![
        ScenePreset {
            id: "scene_tokyo_night".into(),
            name: "Tokyo Night".into(),
            description: "Terminal box, app rail and the bottom AestheticArch dashboard.".into(),
            preset: WidgetThemePreset::TokyoNight,
            backdrop: WidgetBackdrop::Acrylic,
            auto_theme: false,
            light_mode: false,
            tags: ["dark", "terminal", "linux", "colorful"].iter().map(|t| t.to_string()).collect(),
            source: "raexera/tokyo".into(),
            placements: vec![
                p(K::TokyoTopBox, TopLeft, 24.0, 24.0),
                p(K::TokyoRail, Left, 20.0, 0.0),
                p(K::TokyoDashboard, Bottom, 0.0, -24.0).scaled(1.0),
            ],
        },
        ScenePreset {
            id: "scene_axarva".into(),
            name: "Axarva Velvet".into(),
            description: "Status pill top bar with toast, sidebar, center info and colored dock."
                .into(),
            preset: WidgetThemePreset::AxarvaVelvet,
            backdrop: WidgetBackdrop::Acrylic,
            auto_theme: false,
            light_mode: false,
            tags: ["colorful", "linux", "indigo", "dock"].iter().map(|t| t.to_string()).collect(),
            source: "Axarva/dotfiles-2.0".into(),
            placements: vec![
                p(K::AxarvaTopBar, Top, 0.0, 0.0),
                p(K::AxarvaSidebar, TopLeft, 28.0, 150.0),
                p(K::AxarvaCenter, Center, 120.0, 40.0),
                p(K::AxarvaDock, Bottom, 0.0, -22.0),
            ],
        },
        ScenePreset {
            id: "scene_nord".into(),
            name: "Nord Dashboard".into(),
            description:
                "adi1090x Nord dashboard: clock, uptime, weather, power, media and drives.".into(),
            preset: WidgetThemePreset::AdiPaper,
            backdrop: WidgetBackdrop::Acrylic,
            auto_theme: false,
            light_mode: false,
            tags: ["dark", "minimal", "linux", "nord"].iter().map(|t| t.to_string()).collect(),
            source: "adi1090x/widgets".into(),
            placements: vec![p(K::AdiNordDashboard, Center, 0.0, 20.0)],
        },
        ScenePreset {
            id: "scene_studio_glass".into(),
            name: "Studio Glass".into(),
            description:
                "Windows 11 acrylic: clock, system monitor, rings, media and quick actions.".into(),
            preset: WidgetThemePreset::FrostedGlass,
            backdrop: WidgetBackdrop::Acrylic,
            auto_theme: true,
            light_mode: false,
            tags: ["glass", "windows", "minimal", "light"].iter().map(|t| t.to_string()).collect(),
            source: "perfree/deskglaze".into(),
            placements: vec![
                p(K::Clock, TopLeft, 48.0, 48.0),
                p(K::SystemMonitor, TopRight, -48.0, 48.0),
                p(K::StudioGlass, Center, 0.0, 0.0),
                p(K::QuickActions, BottomLeft, 48.0, -48.0),
                p(K::Weather, BottomRight, -48.0, -48.0),
            ],
        },
        ScenePreset {
            id: "scene_noctalia".into(),
            name: "Noctalia Capsule".into(),
            description: "Noctalia-style floating capsule bar with a clock, media card and weather dock.".into(),
            preset: WidgetThemePreset::TokyoNight,
            backdrop: WidgetBackdrop::Acrylic,
            auto_theme: false,
            light_mode: false,
            tags: ["dark", "minimal", "bar", "linux"].iter().map(|t| t.to_string()).collect(),
            source: "noctalia-dev/noctalia".into(),
            placements: vec![
                p(K::NoctaliaBar, Top, 0.0, 12.0),
                p(K::Clock, BottomLeft, 48.0, -200.0),
                p(K::MediaPlayer, BottomLeft, 48.0, -48.0),
                p(K::Weather, BottomRight, -48.0, -48.0),
            ],
        },
        ScenePreset {
            id: "scene_material".into(),
            name: "Material You".into(),
            description: "Bottom-centered Material You dashboard: profile, weather, calendar, clock, rings and media.".into(),
            preset: WidgetThemePreset::EditorialMinimal,
            backdrop: WidgetBackdrop::Acrylic,
            auto_theme: true,
            light_mode: false,
            tags: ["dark", "colorful", "dashboard", "material", "android"].iter().map(|t| t.to_string()).collect(),
            source: "Caelestia (design study)".into(),
            placements: vec![p(K::MaterialDash, Bottom, 0.0, -32.0)],
        },
        ScenePreset {
            id: "scene_atrium".into(),
            name: "Atrium Glass".into(),
            description: "Atrium-style glass dashboard: weather + calendar, now playing, rings and date card.".into(),
            preset: WidgetThemePreset::FrostedGlass,
            backdrop: WidgetBackdrop::Acrylic,
            auto_theme: true,
            light_mode: false,
            tags: ["glass", "windows", "macos", "dashboard", "colorful"].iter().map(|t| t.to_string()).collect(),
            source: "wynter-yaxley/atrium-desktop".into(),
            placements: vec![
                p(K::AtriumGlass, Top, 0.0, 48.0),
                p(K::Clock, TopLeft, 48.0, 724.0),
                p(K::QuickActions, TopRight, -48.0, 724.0),
            ],
        },
        ScenePreset {
            id: "scene_yasb".into(),
            name: "Yasb Islands".into(),
            description: "Windows 11 style dark islands bar with a media card and system tray.".into(),
            preset: WidgetThemePreset::FrostedGlass,
            backdrop: WidgetBackdrop::Acrylic,
            auto_theme: false,
            light_mode: false,
            tags: ["dark", "windows", "minimal", "bar"].iter().map(|t| t.to_string()).collect(),
            source: "amnweb/yasb".into(),
            placements: vec![
                p(K::YasbIslands, Top, 0.0, 10.0),
                p(K::SystemMonitor, BottomRight, -48.0, -48.0),
            ],
        },
    ]
}

/// Looks up a built-in scene by id.
pub fn builtin_scene(id: &str) -> Option<ScenePreset> {
    builtin_scenes().into_iter().find(|s| s.id == id)
}

/// Returns the default `scenes` folder beside the project root (when running from a
/// Cargo workspace like `target\debug`, `target\release`, or `dist`) or beside the
/// executable itself for installed/portable builds.
pub fn default_scenes_dir() -> std::path::PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            // Walk up a few levels looking for a Cargo workspace root (`Cargo.toml` with `[workspace]`).
            for ancestor in exe_dir.ancestors().take(5) {
                let manifest = ancestor.join("Cargo.toml");
                if manifest.is_file() {
                    if let Ok(text) = std::fs::read_to_string(&manifest) {
                        if text.contains("[workspace]") {
                            return ancestor.join("scenes");
                        }
                    }
                }
            }
            return exe_dir.join("scenes");
        }
    }
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\ProgramData\RustWallpaper"))
        .join("RustWallpaper")
        .join("scenes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_to_monitor_and_keeps_widgets_on_screen() {
        for scene in builtin_scenes() {
            for (w, h) in [
                (1366u32, 768u32),
                (1920, 1080),
                (2560, 1440),
                (3840, 2160),
                (1080, 1920),
            ] {
                let resolved = resolve_scene(&scene, w, h);
                assert_eq!(resolved.len(), scene.placements.len());
                for r in &resolved {
                    assert!(
                        r.x >= -2,
                        "{} {:?} x={} off-screen ({w}x{h})",
                        scene.id,
                        r.kind,
                        r.x
                    );
                    assert!(
                        r.y >= -2,
                        "{} {:?} y={} off-screen ({w}x{h})",
                        scene.id,
                        r.kind,
                        r.y
                    );
                    assert!(r.x as f32 <= w as f32, "{} right overflow", scene.id);
                    assert!(r.y as f32 <= h as f32, "{} bottom overflow", scene.id);
                }
            }
        }
    }

    #[test]
    fn scenes_fit_inside_monitor_work_areas() {
        for scene in builtin_scenes() {
            for (w, h) in [(1366u32, 728u32), (1920, 1040), (2560, 1380), (3840, 2080)] {
                for r in resolve_scene(&scene, w, h) {
                    assert!(
                        r.x + r.size.0.ceil() as i32 <= w as i32 + 1,
                        "{} {:?} overflows right on {w}x{h}",
                        scene.id,
                        r.kind
                    );
                    assert!(
                        r.y + r.size.1.ceil() as i32 <= h as i32 + 1,
                        "{} {:?} overflows bottom on {w}x{h}",
                        scene.id,
                        r.kind
                    );
                }
            }
            let r = resolve_scene_in(&scene, 100, 50, 1920, 1040);
            assert!(
                r.iter().all(|p| p.x >= 100 && p.y >= 50),
                "{} origin",
                scene.id
            );
        }
    }
    #[test]
    fn anchors_map_to_edges() {
        let scene = builtin_scene("scene_tokyo_night").unwrap();
        let r = resolve_scene(&scene, 1920, 1080);
        let top = r
            .iter()
            .find(|p| p.kind == DesktopWidgetKind::TokyoTopBox)
            .unwrap();
        assert_eq!((top.x, top.y), (24, 24));
        let dash = r
            .iter()
            .find(|p| p.kind == DesktopWidgetKind::TokyoDashboard)
            .unwrap();
        assert!(
            (dash.y + dash.size.1 as i32 - 1080 + 24).abs() <= 1,
            "dashboard bottom margin"
        );
        assert_eq!(scene_scale(1920, 1080), 1.0);
        assert!(scene_scale(3840, 2160) <= 2.0);
    }
}
