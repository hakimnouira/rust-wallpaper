//! Declarative Eww-inspired layout & CSS-style widget definition engine.
//!
//! Lets RustWallpaper render **full multi-panel dashboards** (Tokyo Night, Axarva
//! Sidebar, adi1090x Nord Dashboard) using pure Rust (`PixelBuffer` + `ab_glyph`)
//! with **zero WebView2/GTK3/Electron overhead**, while allowing users to inspect
//! and edit every color, radius, border, spacing, font size, and layout node in
//! `%LOCALAPPDATA%\RustWallpaper\custom_widgets\<id>.json`.

use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use crate::telemetry::SystemStats;

/// CSS-inspired visual properties attachable to any [`EwwNode`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EwwStyle {
    pub background: Option<String>,
    pub color: Option<String>,
    pub track_color: Option<String>,
    pub border_color: Option<String>,
    pub border_width: Option<f32>,
    pub border_radius: Option<f32>,
    /// When true, applies Tokyo's asymmetric `border-radius: r 0 r 0` leaf corners.
    pub leaf_corners: bool,
    pub padding: Option<f32>,
    pub spacing: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub font_size: Option<f32>,
    pub bold: Option<bool>,
    /// Horizontal text alignment: `"left"`, `"center"`, or `"right"`.
    pub align: Option<String>,
    /// Bundled font family: `"inter"`, `"inter-display"` (headlines / numerals) or `"mono"`.
    pub font_family: Option<String>,
    /// Font weight 100–900 (400 regular, 500 medium, 600 semibold, 700 bold).
    pub font_weight: Option<u16>,
    /// Letter-spacing in em, e.g. `0.08` for tracked overlines.
    pub tracking: Option<f32>,
    /// Multiplies the node's own alpha (0.0–1.0).
    pub opacity: Option<f32>,
    /// Filled tile color drawn behind an icon/badge (e.g. colored app tiles).
    pub tile_bg: Option<String>,
    /// Optional second stop of a top-left → bottom-right tile gradient.
    pub tile_bg2: Option<String>,
    /// Draws a subtle drop shadow under label text for contrast on busy wallpapers.
    pub text_shadow: Option<bool>,
    /// Main-axis placement for rows/columns with fixed-size children:
    /// `"start"` (default), `"center"`, `"end"`, `"space_between"` or `"space_around"`.
    pub justify: Option<String>,
    /// Cross-axis placement of children: `"start"` (default), `"center"` or `"end"`.
    pub align_items: Option<String>,
    /// Click action: `"media.play_pause"`, `"media.next"`, `"media.prev"`, `"media.mute"`,
    /// `"volume.up"`, `"volume.down"`, `"power.lock"`, `"power.sleep"`, `"power.shutdown"`,
    /// `"power.restart"`, `"power.logout"`, `"launch:<path|uri>"`, `"open:settings|library|widgets|monitor"`,
    /// `"search"`, or `"next_wallpaper"`.
    pub action: Option<String>,
}

impl EwwStyle {
    /// Multiplicative opacity from `opacity` (default 1.0), clamped to a sane range.
    pub fn opacity_mul(&self) -> f32 {
        self.opacity.unwrap_or(1.0).clamp(0.0, 1.0)
    }
}

/// Declarative Eww-style widget tree node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EwwNode {
    Row {
        #[serde(default)]
        style: EwwStyle,
        #[serde(default)]
        children: Vec<EwwNode>,
    },
    Column {
        #[serde(default)]
        style: EwwStyle,
        #[serde(default)]
        children: Vec<EwwNode>,
    },
    Label {
        text: String,
        #[serde(default)]
        style: EwwStyle,
    },
    Bar {
        /// Metric binding: `"cpu"`, `"ram"`, `"disk"`, `"gpu"`, `"vol"`, `"bri"`, `"bat"`, `"media"`.
        metric: String,
        #[serde(default)]
        style: EwwStyle,
    },
    Ring {
        metric: String,
        #[serde(default)]
        label: String,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default = "default_ring_thickness")]
        thickness: f32,
        #[serde(default)]
        style: EwwStyle,
    },
    Badge {
        text: String,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default)]
        style: EwwStyle,
    },
    Icon {
        name: String,
        #[serde(default)]
        size: Option<f32>,
        #[serde(default)]
        style: EwwStyle,
    },
    /// Raster image: `"avatar"` (Windows user account picture), `"album_art"` (current media
    /// thumbnail) or an absolute/`~`-prefixed file path. Rendered circle-clipped when the
    /// node box is square and `border_radius` is omitted or ≥ half the box size.
    Image {
        src: String,
        #[serde(default)]
        style: EwwStyle,
    },
    Spacer {
        #[serde(default)]
        size: Option<f32>,
    },
}

fn default_ring_thickness() -> f32 {
    7.0
}

/// Complete declarative dashboard / widget pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EwwPack {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub source_repo: String,
    pub width: u32,
    pub height: u32,
    pub root: EwwNode,
    /// Built-in revision. User overrides saved from an older built-in revision are
    /// migrated (backed up to `<id>.json.stale`) so upgraded scenes are not shadowed.
    #[serde(default)]
    pub builtin_version: u32,
}

/// Returns `%LOCALAPPDATA%\RustWallpaper\custom_widgets`.
pub fn custom_widgets_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join("RustWallpaper")
        .join("custom_widgets")
}

/// Loads a user-customized [`EwwPack`] from disk if valid, otherwise returns the built-in pack.
///
/// **Stale override migration:** an on-disk override whose `builtin_version` is older than the
/// shipped built-in (e.g. a `tokyo_dashboard.json` saved before a redesign) is renamed to
/// `<id>.json.stale` and the fresh built-in is used, so upgrades are never shadowed. Overrides
/// carrying the current version (or a higher one) are user edits and always win.
pub fn load_eww_pack(id: &str) -> Option<EwwPack> {
    let builtin = builtin_eww_pack(id);
    let path = custom_widgets_dir().join(format!("{id}.json"));
    if let Ok(bytes) = fs::read(&path) {
        if let Ok(pack) = serde_json::from_slice::<EwwPack>(&bytes) {
            match &builtin {
                Some(b) if pack.builtin_version < b.builtin_version => {
                    let stale = path.with_extension("json.stale");
                    let _ = fs::rename(&path, &stale);
                }
                _ => return Some(pack),
            }
        }
    }
    builtin
}

/// Built-in packs authored as JSON under `crates/wallpaper-core/assets/scenes/<id>.json`.
const JSON_PACKS: &[(&str, &str)] = &[
    (
        "tokyo_dashboard",
        include_str!("../assets/scenes/tokyo_dashboard.json"),
    ),
    (
        "tokyo_rail",
        include_str!("../assets/scenes/tokyo_rail.json"),
    ),
    (
        "tokyo_topbox",
        include_str!("../assets/scenes/tokyo_topbox.json"),
    ),
    (
        "axarva_sidebar",
        include_str!("../assets/scenes/axarva_sidebar.json"),
    ),
    (
        "axarva_topbar",
        include_str!("../assets/scenes/axarva_topbar.json"),
    ),
    (
        "axarva_center",
        include_str!("../assets/scenes/axarva_center.json"),
    ),
    (
        "axarva_dock",
        include_str!("../assets/scenes/axarva_dock.json"),
    ),
    (
        "adi_nord_dashboard",
        include_str!("../assets/scenes/adi_nord_dashboard.json"),
    ),
    (
        "studio_glass",
        include_str!("../assets/scenes/studio_glass.json"),
    ),
    (
        "noctalia_bar",
        include_str!("../assets/scenes/noctalia_bar.json"),
    ),
    (
        "material_dash",
        include_str!("../assets/scenes/material_dash.json"),
    ),
    (
        "atrium_glass",
        include_str!("../assets/scenes/atrium_glass.json"),
    ),
    (
        "yasb_islands",
        include_str!("../assets/scenes/yasb_islands.json"),
    ),
];

fn json_packs() -> &'static std::collections::HashMap<String, EwwPack> {
    static PACKS: OnceLock<std::collections::HashMap<String, EwwPack>> = OnceLock::new();
    PACKS.get_or_init(|| {
        let mut map = std::collections::HashMap::new();
        for (id, raw) in JSON_PACKS {
            match serde_json::from_str::<EwwPack>(raw) {
                Ok(pack) => {
                    map.insert((*id).to_string(), pack);
                }
                Err(err) => {
                    debug_assert!(false, "builtin pack {id} failed to parse: {err}");
                    let _ = err;
                }
            }
        }
        map
    })
}

/// Returns the parsed raw JSON text of a built-in pack (used by the HTML exporter to ship fonts).
pub fn builtin_pack_json(id: &str) -> Option<&'static str> {
    JSON_PACKS
        .iter()
        .find(|(pid, _)| *pid == id)
        .map(|(_, raw)| *raw)
}

/// Persists a user-edited [`EwwPack`] JSON file to `%LOCALAPPDATA%\RustWallpaper\custom_widgets`.
pub fn save_eww_pack(pack: &EwwPack) -> std::io::Result<PathBuf> {
    let dir = custom_widgets_dir();
    fs::create_dir_all(&dir)?;
    let safe_id: String = pack
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    let filename = if safe_id.is_empty() {
        "custom_widget"
    } else {
        safe_id.as_str()
    };
    let path = dir.join(format!("{filename}.json"));
    let json = serde_json::to_vec_pretty(pack).map_err(std::io::Error::other)?;
    fs::write(&path, json)?;
    Ok(path)
}

/// Removes any user override for `id`, restoring the original repo preset.
pub fn reset_eww_pack(id: &str) -> std::io::Result<()> {
    let path = custom_widgets_dir().join(format!("{id}.json"));
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Looks up a built-in repo dashboard/widget by ID (JSON-authored packs first, then legacy
/// Rust-authored ones).
pub fn builtin_eww_pack(id: &str) -> Option<EwwPack> {
    if let Some(pack) = json_packs().get(id) {
        return Some(pack.clone());
    }
    match id {
        "deskglaze_clock" => Some(builtin_deskglaze_clock()),
        "deskglaze_workbench" => Some(builtin_deskglaze_workbench()),
        _ => None,
    }
}

/// IDs of every built-in pack (JSON-authored + legacy).
pub fn builtin_eww_pack_ids() -> Vec<&'static str> {
    let mut ids: Vec<&'static str> = JSON_PACKS.iter().map(|(id, _)| *id).collect();
    ids.push("deskglaze_clock");
    ids.push("deskglaze_workbench");
    ids
}

/// `builtin_tokyo_dashboard()` → JSON pack `tokyo_dashboard` (returns an empty placeholder
/// pack if the embedded JSON were ever missing, which tests would catch).
pub fn builtin_tokyo_dashboard() -> EwwPack {
    builtin_or_placeholder("tokyo_dashboard")
}

pub fn builtin_axarva_sidebar() -> EwwPack {
    builtin_or_placeholder("axarva_sidebar")
}

pub fn builtin_adi_nord_dashboard() -> EwwPack {
    builtin_or_placeholder("adi_nord_dashboard")
}

fn builtin_or_placeholder(id: &str) -> EwwPack {
    builtin_eww_pack(id).unwrap_or_else(|| EwwPack {
        id: id.to_string(),
        name: id.to_string(),
        source_repo: String::new(),
        width: 320,
        height: 160,
        root: EwwNode::Column {
            style: EwwStyle::default(),
            children: Vec::new(),
        },
        builtin_version: 0,
    })
}

/// Returns `%LOCALAPPDATA%\RustWallpaper\html_widgets`.
pub fn html_widgets_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join("RustWallpaper")
        .join("html_widgets")
}

/// Escapes text for safe embedding inside HTML elements.
fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn node_css(style: &EwwStyle, is_row: bool, is_col: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    if is_row {
        parts.push("display:flex;flex-direction:row;align-items:stretch".to_string());
    } else if is_col {
        parts.push("display:flex;flex-direction:column;justify-content:center".to_string());
    }
    if let Some(bg) = style.background.as_deref() {
        parts.push(format!("background:{bg}"));
    }
    if let Some(c) = style.color.as_deref() {
        parts.push(format!("color:{c}"));
    }
    if style.leaf_corners {
        let r = style.border_radius.unwrap_or(20.0);
        parts.push(format!("border-radius:{r}px 4px {r}px 4px"));
    } else if let Some(r) = style.border_radius {
        parts.push(format!("border-radius:{r}px"));
    }
    if let Some(bw) = style.border_width {
        let bc = style
            .border_color
            .as_deref()
            .unwrap_or("rgba(255,255,255,.2)");
        if bw > 0.0 {
            parts.push(format!("border:{bw}px solid {bc}"));
        }
    }
    if let Some(p) = style.padding {
        parts.push(format!("padding:{p}px"));
    }
    if let Some(g) = style.spacing {
        parts.push(format!("gap:{g}px"));
    }
    if let Some(w) = style.width {
        parts.push(format!("width:{w}px;flex:0 0 {w}px"));
    } else {
        parts.push("flex:1 1 0".to_string());
    }
    if let Some(h) = style.height {
        parts.push(format!("height:{h}px;flex:0 0 {h}px"));
    }
    if let Some(fs) = style.font_size {
        parts.push(format!("font-size:{fs}px"));
    }
    let family = style
        .font_family
        .as_deref()
        .and_then(crate::typography::FontFamily::parse);
    if let Some(family) = family {
        parts.push(format!("font-family:{}", family.css_stack()));
    }
    let weight = style.font_weight.or(if style.bold == Some(true) {
        Some(700)
    } else if style.bold == Some(false) {
        Some(400)
    } else {
        None
    });
    if let Some(w) = weight {
        parts.push(format!("font-weight:{w}"));
    }
    if let Some(t) = style.tracking {
        parts.push(format!("letter-spacing:{t}em"));
    }
    if let Some(o) = style.opacity {
        parts.push(format!("opacity:{}", o.clamp(0.0, 1.0)));
    }
    if let Some(tile) = style.tile_bg.as_deref() {
        match style.tile_bg2.as_deref() {
            Some(t2) => parts.push(format!("background:linear-gradient(135deg,{tile},{t2})")),
            None => parts.push(format!("background:{tile}")),
        }
    }
    if style.text_shadow == Some(true) {
        parts.push("text-shadow:0 1px 2px rgba(0,0,0,.45)".to_string());
    }
    if let Some(a) = style.align.as_deref() {
        parts.push(format!("text-align:{a}"));
    }
    parts.join(";")
}

fn action_attr(style: &EwwStyle) -> String {
    match style.action.as_deref() {
        Some(a) if !a.is_empty() => format!(" data-action=\"{}\"", esc_html(a)),
        _ => String::new(),
    }
}

/// Renders a brand/app icon as inline SVG (multicolor marks keep their brand colors).
fn brand_icon_html(name: &str, size: f32, tint: Option<&str>) -> Option<String> {
    let icon = crate::brand_icons::BrandIcon::from_name(name)?;
    let (body, brand) = icon.svg_and_color();
    let body = match tint {
        Some(c) => body.replace("\"B\"", &format!("\"{c}\"")),
        None => body.replace("\"B\"", &format!("\"{brand}\"")),
    };
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 24 24">{body}</svg>"#
    ))
}

fn render_node_html(node: &EwwNode, stats: &SystemStats) -> String {
    match node {
        EwwNode::Row { style, children } => {
            let inner: String = children
                .iter()
                .map(|c| render_node_html(c, stats))
                .collect();
            format!(
                r#"<div{} style="{}">{inner}</div>"#,
                action_attr(style),
                node_css(style, true, false)
            )
        }
        EwwNode::Column { style, children } => {
            let inner: String = children
                .iter()
                .map(|c| render_node_html(c, stats))
                .collect();
            format!(
                r#"<div{} style="{}">{inner}</div>"#,
                action_attr(style),
                node_css(style, false, true)
            )
        }
        EwwNode::Label { text, style } => {
            let val = esc_html(&resolve_eww_text(text, stats));
            format!(
                r#"<div class="lbl"{} style="{}">{val}</div>"#,
                action_attr(style),
                node_css(style, false, false)
            )
        }
        EwwNode::Badge { text, icon, style } => {
            let val = esc_html(&resolve_eww_text(text, stats));
            let color = style.color.as_deref();
            let isz = style.font_size.unwrap_or(14.0) * 1.2;
            let label = if let Some(ic) = icon.as_deref().filter(|_| val.is_empty()) {
                if let Some(svg) = brand_icon_html(ic, isz, color) {
                    svg
                } else if let Some(icon) = crate::icons::lucide_by_name(ic) {
                    let c = color.unwrap_or("#F0F4F8");
                    format!(
                        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{isz}" height="{isz}" viewBox="0 0 24 24">{}</svg>"#,
                        icon.replace("\"C\"", &format!("\"{c}\""))
                    )
                } else {
                    esc_html(ic)
                }
            } else {
                val
            };
            format!(
                r#"<div class="badge"{} style="{}">{label}</div>"#,
                action_attr(style),
                node_css(style, false, false)
            )
        }
        EwwNode::Icon { name, size, style } => {
            let color = style.color.as_deref();
            let isz = size.unwrap_or(style.font_size.unwrap_or(16.0));
            let body = brand_icon_html(name, isz, color).or_else(|| {
                let svg = crate::icons::lucide_by_name(name)?;
                let c = color.unwrap_or("#F0F4F8");
                Some(format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="{isz}" height="{isz}" viewBox="0 0 24 24">{}</svg>"#,
                    svg.replace("\"C\"", &format!("\"{c}\""))
                ))
            });
            let label = body.unwrap_or_else(|| esc_html(name));
            format!(
                r#"<div class="badge"{} style="{}">{label}</div>"#,
                action_attr(style),
                node_css(style, false, false)
            )
        }
        EwwNode::Image { src, style } => {
            let resolved = match src.trim() {
                "avatar" => resolve_avatar_data_uri(),
                "album_art" => album_art_css(stats),
                other => {
                    let path = if let Some(rest) = other.strip_prefix("~/") {
                        std::env::var_os("USERPROFILE")
                            .map(|h| PathBuf::from(h).join(rest))
                            .unwrap_or_else(|| PathBuf::from(other))
                    } else {
                        PathBuf::from(other)
                    };
                    fs::read(path).ok().and_then(|b| data_uri_for(&b))
                }
            };
            let r = style.border_radius.unwrap_or(9999.0);
            let bg = resolved
                .map(|u| {
                    if u.starts_with("linear-gradient") {
                        format!("background:{u};")
                    } else {
                        format!("background:url({u}) center/cover;")
                    }
                })
                .unwrap_or_default();
            format!(
                r#"<div class="img"{} style="{bg}border-radius:{r}px"></div>"#,
                action_attr(style)
            )
        }
        EwwNode::Bar { metric, style } => {
            let pct = (resolve_eww_metric(metric, stats) * 100.0).clamp(0.0, 100.0);
            let h = style.height.unwrap_or(8.0);
            let r = style.border_radius.unwrap_or(h * 0.5);
            let track = style.track_color.as_deref().unwrap_or("#3A404C");
            let fill = style.color.as_deref().unwrap_or("#7AA2F7");
            let border = match (style.border_width, style.border_color.as_deref()) {
                (Some(bw), Some(bc)) if bw > 0.0 => format!("border:{bw}px solid {bc};"),
                _ => String::new(),
            };
            format!(
                r#"<div style="height:{h}px;border-radius:{r}px;background:{track};{border}overflow:hidden"><div style="width:{pct:.1}%;height:100%;border-radius:{r}px;background:{fill}"></div></div>"#
            )
        }
        EwwNode::Ring {
            metric,
            label,
            icon: _,
            thickness,
            style,
        } => {
            let pct = (resolve_eww_metric(metric, stats) * 100.0).clamp(0.0, 100.0);
            let track = style.track_color.as_deref().unwrap_or("#1E202E");
            let fill = style.color.as_deref().unwrap_or("#7AA2F7");
            let lbl = esc_html(&resolve_eww_text(label, stats));
            let r = 36.0;
            let circ = 2.0 * std::f32::consts::PI * r;
            let dash = circ * (pct / 100.0);
            let fs = style.font_size.unwrap_or(11.0);
            format!(
                r##"<div class="ring-wrap" style="{}"><svg viewBox="0 0 100 100"><circle cx="50" cy="50" r="{r}" fill="none" stroke="{track}" stroke-width="{thickness}"/><circle cx="50" cy="50" r="{r}" fill="none" stroke="{fill}" stroke-width="{thickness}" stroke-dasharray="{dash:.1} {circ:.1}" stroke-linecap="round" transform="rotate(-90 50 50)"/><text x="50" y="54" text-anchor="middle" fill="#e5e9f0" font-size="{fs}" font-weight="700">{lbl}</text></svg></div>"##,
                node_css(style, false, false)
            )
        }
        EwwNode::Spacer { size } => {
            let px = size.unwrap_or(6.0);
            format!(r#"<div style="flex:0 0 {px}px;width:{px}px;height:{px}px"></div>"#)
        }
    }
}

/// Converts any [`EwwPack`] into a standalone, editable HTML5 + CSS3 widget page
/// (real Flexbox, `border-radius`, `backdrop-filter: blur(...)`, bundled-font type scale,
/// SVG rings/bars/brand icons, live avatar & album art, and `data-action` click targets).
pub fn render_eww_pack_html(pack: &EwwPack, stats: &SystemStats) -> String {
    let body = render_node_html(&pack.root, stats);
    let title = esc_html(&pack.name);
    let repo = esc_html(&pack.source_repo);
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width,initial-scale=1"/>
<title>{title} — RustWallpaper HTML Widget</title>
<link rel="preconnect" href="https://fonts.googleapis.com"/>
<link href="https://fonts.googleapis.com/css2?family=Inter:wght@300;400;500;600;700&family=JetBrains+Mono:wght@400;500;700&display=swap" rel="stylesheet"/>
<style>
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  html, body {{
    width: 100%; height: 100%;
    background: radial-gradient(circle at 20% 20%, #1e2433 0%, #0d1018 70%);
    font-family: 'Inter', 'Segoe UI', system-ui, -apple-system, sans-serif;
    -webkit-font-smoothing: antialiased;
    display: flex; align-items: center; justify-content: center;
    overflow: hidden; color: #f8fafc;
  }}
  .rw-widget {{
    width: {w}px; height: {h}px;
    display: flex; flex-direction: column;
    filter: drop-shadow(0 18px 40px rgba(0,0,0,.45));
    backdrop-filter: blur(18px);
  }}
  .lbl {{ line-height: 1.25; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; display: flex; align-items: center; }}
  .badge {{ display: flex; align-items: center; justify-content: center; padding: 0 10px; gap: 6px; }}
  .badge svg {{ flex: 0 0 auto; }}
  .img {{ flex: 1 1 0; width: 100%; height: 100%; }}
  [data-action] {{ cursor: pointer; transition: filter .12s ease, transform .12s ease; }}
  [data-action]:hover {{ filter: brightness(1.18); }}
  [data-action]:active {{ transform: scale(.97); }}
  .ring-wrap {{ display: flex; align-items: center; justify-content: center; position: relative; }}
  .ring-wrap svg {{ width: 92%; height: 92%; }}
  .src {{ position: fixed; bottom: 10px; right: 14px; font-size: 11px; opacity: .45; }}
</style>
</head>
<body>
  <div class="rw-widget">{body}</div>
  <div class="src">{repo}</div>
</body>
</html>
"#,
        w = pack.width,
        h = pack.height
    )
}

/// Encodes raw image bytes as a `data:` URI when the format is recognisable.
fn data_uri_for(bytes: &[u8]) -> Option<String> {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else if bytes.len() > 12 && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else if bytes.starts_with(b"BM") {
        "image/bmp"
    } else {
        return None;
    };
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 32);
    out.push_str("data:");
    out.push_str(mime);
    out.push_str(";base64,");
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    Some(out)
}

fn resolve_avatar_data_uri() -> Option<String> {
    let bytes = crate::user_assets::load_avatar_bytes()?;
    data_uri_for(&bytes)
}

/// Album art placeholder for HTML export: a brand-free gradient derived from the cover's
/// dominant color (the native renderer uses the real thumbnail when available).
fn album_art_css(stats: &SystemStats) -> Option<String> {
    let m = stats.media.as_ref()?;
    let [r, g, b] = m.dominant_rgb.unwrap_or([122, 162, 247]);
    let mix = |t: f32| {
        let f = |c: u8| (c as f32 * (1.0 - t)).round().clamp(0.0, 255.0) as u8;
        (f(r), f(g), f(b))
    };
    let (lr, lg, lb) = mix(-0.18);
    let (dr, dg, db) = mix(0.45);
    Some(format!(
        "linear-gradient(135deg,rgb({lr},{lg},{lb}),rgb({dr},{dg},{db}))"
    ))
}

/// Writes a standalone HTML5/CSS3 widget file to `%LOCALAPPDATA%\RustWallpaper\html_widgets\<id>.html`.
pub fn export_eww_pack_html(id: &str, stats: &SystemStats) -> std::io::Result<PathBuf> {
    let pack = load_eww_pack(id).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Unknown widget: {id}"),
        )
    })?;
    let dir = html_widgets_dir();
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{id}.html"));
    let html = render_eww_pack_html(&pack, stats);
    fs::write(&path, html)?;
    Ok(path)
}

/// Resolves a normalized `0.0..=1.0` metric value from live [`SystemStats`].
pub fn resolve_eww_metric(metric: &str, stats: &SystemStats) -> f32 {
    let raw = match metric.trim().to_ascii_lowercase().as_str() {
        "cpu" => stats.cpu_usage_pct,
        "ram" | "mem" | "memory" => stats.ram_pct,
        "disk" => stats.disk_pct,
        "gpu" => stats.gpu_usage_pct.unwrap_or(0.0),
        "vol" | "volume" => stats.volume_pct.unwrap_or(65) as f32,
        "bri" | "brightness" => stats.brightness_pct.unwrap_or(80) as f32,
        "bat" | "battery" => stats.battery_pct.unwrap_or(100) as f32,
        "day" => {
            let now = Local::now();
            ((now.hour() * 60 + now.minute()) as f32 / 1440.0) * 100.0
        }
        "media" => stats
            .media
            .as_ref()
            .filter(|m| m.duration_secs > 0)
            .map(|m| (m.position_secs as f32 / m.duration_secs as f32) * 100.0)
            .unwrap_or(0.0),
        _ => 0.0,
    };
    (raw / 100.0).clamp(0.0, 1.0)
}

/// Expands `{placeholder}` tokens inside an Eww label/badge string.
pub fn resolve_eww_text(template: &str, stats: &SystemStats) -> String {
    if !template.contains('{') {
        return template.to_string();
    }
    let now = Local::now();
    let hour24 = now.hour();
    let hour12 = match hour24 % 12 {
        0 => 12,
        h => h,
    };
    let mer = if hour24 >= 12 { "PM" } else { "AM" };
    let hrs = stats.uptime_secs / 3600;
    let mins = (stats.uptime_secs % 3600) / 60;
    let (w_temp, w_cond, w_city) = match &stats.weather {
        Some(w) => (
            format!("{:.0}°C", w.temp_c),
            w.condition.clone(),
            w.city.clone(),
        ),
        None => ("21°C".to_string(), "Clear".to_string(), "Local".to_string()),
    };
    let (m_title, m_artist) = match &stats.media {
        Some(m) => (m.title.clone(), m.artist.clone()),
        None => ("Offline".to_string(), "Nothing Playing".to_string()),
    };
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".to_string());
    let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "desktop".to_string());
    let ram_used = format!("{:.1} GB", stats.ram_used_gb);
    let disk_free = format!(
        "{:.0} GB",
        (stats.disk_total_gb - stats.disk_used_gb).max(0.0)
    );

    template
        .replace("{cpu}", &format!("{:.0}%", stats.cpu_usage_pct))
        .replace("{ram}", &format!("{:.0}%", stats.ram_pct))
        .replace("{ram_used}", &ram_used)
        .replace("{disk}", &format!("{:.0}%", stats.disk_pct))
        .replace("{disk_free}", &disk_free)
        .replace(
            "{disk_total}",
            &format!("{:.0} GB", stats.disk_total_gb.max(0.0)),
        )
        .replace("{vol}", &format!("{}%", stats.volume_pct.unwrap_or(65)))
        .replace("{bri}", &format!("{}%", stats.brightness_pct.unwrap_or(80)))
        .replace("{bat}", &format!("{}%", stats.battery_pct.unwrap_or(100)))
        .replace("{hour}", &format!("{hour24:02}"))
        .replace("{hour12}", &format!("{hour12:02}"))
        .replace("{clock_h}", &format!("{hour12}"))
        .replace("{minute}", &format!("{:02}", now.minute()))
        .replace("{meridiem}", mer)
        .replace("{time}", &now.format("%I:%M %p").to_string())
        .replace("{time24}", &now.format("%H:%M").to_string())
        .replace("{day}", &format!("{:02}", now.day()))
        .replace("{weekday}", &now.format("%A").to_string())
        .replace("{weekday_short}", &now.format("%a").to_string())
        .replace("{month_day}", &now.format("%b %d").to_string())
        .replace("{month}", &now.format("%b").to_string())
        .replace("{date}", &now.format("%m/%d/%y").to_string())
        .replace("{uptime}", &format!("{hrs}h {mins:02}m"))
        .replace("{uptime_h}", &format!("{hrs} hours"))
        .replace("{uptime_m}", &format!("{mins} minutes"))
        .replace("{weather_temp}", &w_temp)
        .replace("{weather_cond}", &w_cond)
        .replace("{weather_city}", &w_city)
        .replace("{media_title}", &m_title)
        .replace("{media_artist}", &m_artist)
        .replace("{user}", &user)
        .replace("{host}", &host)
}

fn s_card(bg: &str, radius: f32, pad: f32, spacing: f32) -> EwwStyle {
    EwwStyle {
        background: Some(bg.to_string()),
        border_radius: Some(radius),
        padding: Some(pad),
        spacing: Some(spacing),
        ..Default::default()
    }
}

/// Full **`perfree/deskglaze`** glass clock widget.
pub fn builtin_deskglaze_clock() -> EwwPack {
    let bg = "#2B2520E6";
    let fg = "#F1E6D6";
    let muted = "#CBBCA8";
    let track = "#4A3F36";
    let accent = "#B4552D";

    EwwPack {
        id: "deskglaze_clock".to_string(),
        name: "DeskGlaze Glass Clock".to_string(),
        source_repo: "https://github.com/perfree/deskglaze".to_string(),
        builtin_version: 1,
        width: 220,
        height: 116,
        root: EwwNode::Column {
            style: EwwStyle {
                background: Some(bg.to_string()),
                border_color: Some("#F1E6D628".to_string()),
                border_width: Some(1.0),
                border_radius: Some(22.0),
                padding: Some(14.0),
                spacing: Some(6.0),
                ..Default::default()
            },
            children: vec![
                EwwNode::Label {
                    text: "{hour}:{minute}".to_string(),
                    style: EwwStyle {
                        color: Some(fg.to_string()),
                        font_size: Some(40.0),
                        bold: Some(true),
                        align: Some("center".to_string()),
                        ..Default::default()
                    },
                },
                EwwNode::Label {
                    text: "{date}  {weekday}".to_string(),
                    style: EwwStyle {
                        color: Some(muted.to_string()),
                        font_size: Some(12.0),
                        align: Some("center".to_string()),
                        ..Default::default()
                    },
                },
                EwwNode::Bar {
                    metric: "day".to_string(),
                    style: EwwStyle {
                        color: Some(accent.to_string()),
                        track_color: Some(track.to_string()),
                        border_radius: Some(3.0),
                        height: Some(5.0),
                        ..Default::default()
                    },
                },
            ],
        },
    }
}

/// Faithful **`perfree/deskglaze`** Workbench (`examples/plugins/workbench/main.js`
/// styled with `theme-paper/plugin.ini`: `#2B2520`, `#F1E6D6`, `#B4552D`).
pub fn builtin_deskglaze_workbench() -> EwwPack {
    let bg = "#2B2520EE";
    let fg = "#F1E6D6";
    let muted = "#CBBCA8";
    let track = "#4A3F36";
    let accent = "#B4552D";

    EwwPack {
        id: "deskglaze_workbench".to_string(),
        name: "DeskGlaze Workbench".to_string(),
        source_repo: "https://github.com/perfree/deskglaze".to_string(),
        builtin_version: 1,
        width: 264,
        height: 152,
        root: EwwNode::Column {
            style: EwwStyle {
                background: Some(bg.to_string()),
                border_color: Some("#F1E6D628".to_string()),
                border_width: Some(1.0),
                border_radius: Some(14.0),
                padding: Some(16.0),
                spacing: Some(10.0),
                ..Default::default()
            },
            children: vec![
                EwwNode::Label {
                    text: "DeskGlaze".to_string(),
                    style: EwwStyle {
                        color: Some(accent.to_string()),
                        font_size: Some(12.0),
                        bold: Some(true),
                        ..Default::default()
                    },
                },
                EwwNode::Row {
                    style: EwwStyle {
                        height: Some(46.0),
                        spacing: Some(10.0),
                        ..Default::default()
                    },
                    children: vec![
                        EwwNode::Column {
                            style: s_card(track, 10.0, 8.0, 2.0),
                            children: vec![EwwNode::Label {
                                text: "CPU {cpu}".to_string(),
                                style: EwwStyle {
                                    color: Some(fg.to_string()),
                                    font_size: Some(15.0),
                                    bold: Some(true),
                                    align: Some("center".to_string()),
                                    ..Default::default()
                                },
                            }],
                        },
                        EwwNode::Column {
                            style: s_card(track, 10.0, 8.0, 2.0),
                            children: vec![EwwNode::Label {
                                text: "RAM {ram}".to_string(),
                                style: EwwStyle {
                                    color: Some(fg.to_string()),
                                    font_size: Some(15.0),
                                    bold: Some(true),
                                    align: Some("center".to_string()),
                                    ..Default::default()
                                },
                            }],
                        },
                    ],
                },
                EwwNode::Label {
                    text: "RAM  {ram_used} ({ram})".to_string(),
                    style: EwwStyle {
                        color: Some(muted.to_string()),
                        font_size: Some(10.5),
                        ..Default::default()
                    },
                },
                EwwNode::Bar {
                    metric: "ram".to_string(),
                    style: EwwStyle {
                        color: Some(accent.to_string()),
                        track_color: Some(track.to_string()),
                        border_radius: Some(4.0),
                        height: Some(8.0),
                        ..Default::default()
                    },
                },
            ],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_packs_roundtrip_and_resolve_tokens() {
        let stats = SystemStats {
            cpu_usage_pct: 37.0,
            ram_pct: 64.0,
            ram_used_gb: 10.2,
            disk_total_gb: 500.0,
            disk_used_gb: 200.0,
            disk_pct: 40.0,
            uptime_secs: 3 * 3600 + 25 * 60,
            ..Default::default()
        };
        assert_eq!(
            resolve_eww_text("CPU {cpu} RAM {ram}", &stats),
            "CPU 37% RAM 64%"
        );
        assert!((resolve_eww_metric("cpu", &stats) - 0.37).abs() < 0.001);
        assert_eq!(resolve_eww_text("{disk_free}", &stats), "300 GB");

        for id in [
            "tokyo_dashboard",
            "axarva_sidebar",
            "adi_nord_dashboard",
            "deskglaze_clock",
            "deskglaze_workbench",
        ] {
            let pack = builtin_eww_pack(id).expect("builtin exists");
            let json = serde_json::to_string(&pack).expect("serialize");
            let parsed: EwwPack = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(pack, parsed);
            let html = render_eww_pack_html(&pack, &stats);
            assert!(html.contains("<!doctype html>") && html.contains(&pack.name));
        }
    }

    #[test]
    fn every_json_builtin_pack_parses_with_actions_and_fonts() {
        let ids = builtin_eww_pack_ids();
        assert!(
            ids.len() >= 11,
            "expected 9 JSON + 2 deskglaze packs, got {ids:?}"
        );
        for id in ids {
            let pack = builtin_eww_pack(id).unwrap_or_else(|| panic!("{id} missing"));
            assert_eq!(pack.id, id);
            assert!(pack.builtin_version >= 2 || id.starts_with("deskglaze"));
            assert!(pack.width >= 40 && pack.height >= 40, "{id} too small");
            if let Some((_, raw)) = JSON_PACKS.iter().find(|(pid, _)| *pid == id) {
                assert!(raw.contains("\"type\""), "{id} json empty");
            }
            let html = render_eww_pack_html(&pack, &SystemStats::default());
            assert!(
                html.contains("data-action=") || id.starts_with("deskglaze"),
                "{id} has no actions"
            );
        }
    }
}
