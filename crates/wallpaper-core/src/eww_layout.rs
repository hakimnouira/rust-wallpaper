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
        #[serde(default = "default_ring_thickness")]
        thickness: f32,
        #[serde(default)]
        style: EwwStyle,
    },
    Badge {
        text: String,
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
pub fn load_eww_pack(id: &str) -> Option<EwwPack> {
    let path = custom_widgets_dir().join(format!("{id}.json"));
    if let Ok(bytes) = fs::read(&path) {
        if let Ok(pack) = serde_json::from_slice::<EwwPack>(&bytes) {
            return Some(pack);
        }
    }
    builtin_eww_pack(id)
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

/// Looks up one of the 5 built-in verbatim repo dashboards/widgets by ID.
pub fn builtin_eww_pack(id: &str) -> Option<EwwPack> {
    match id {
        "tokyo_dashboard" => Some(builtin_tokyo_dashboard()),
        "axarva_sidebar" => Some(builtin_axarva_sidebar()),
        "adi_nord_dashboard" => Some(builtin_adi_nord_dashboard()),
        "deskglaze_clock" => Some(builtin_deskglaze_clock()),
        "deskglaze_workbench" => Some(builtin_deskglaze_workbench()),
        _ => None,
    }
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
        let bc = style.border_color.as_deref().unwrap_or("rgba(255,255,255,.2)");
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
    if style.bold == Some(true) {
        parts.push("font-weight:700".to_string());
    }
    if let Some(a) = style.align.as_deref() {
        parts.push(format!("text-align:{a}"));
    }
    parts.join(";")
}

fn render_node_html(node: &EwwNode, stats: &SystemStats) -> String {
    match node {
        EwwNode::Row { style, children } => {
            let inner: String = children.iter().map(|c| render_node_html(c, stats)).collect();
            format!(r#"<div style="{}">{inner}</div>"#, node_css(style, true, false))
        }
        EwwNode::Column { style, children } => {
            let inner: String = children.iter().map(|c| render_node_html(c, stats)).collect();
            format!(r#"<div style="{}">{inner}</div>"#, node_css(style, false, true))
        }
        EwwNode::Label { text, style } => {
            let val = esc_html(&resolve_eww_text(text, stats));
            format!(
                r#"<div class="lbl" style="{}">{val}</div>"#,
                node_css(style, false, false)
            )
        }
        EwwNode::Badge { text, style } => {
            let val = esc_html(&resolve_eww_text(text, stats));
            format!(
                r#"<div class="badge" style="{}">{val}</div>"#,
                node_css(style, false, false)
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
/// (real Flexbox, `border-radius`, `backdrop-filter: blur(...)`, SVG rings, CSS bars).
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
<style>
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  html, body {{
    width: 100%; height: 100%;
    background: radial-gradient(circle at 20% 20%, #1e2433 0%, #0d1018 70%);
    font-family: "Segoe UI", system-ui, -apple-system, sans-serif;
    display: flex; align-items: center; justify-content: center;
    overflow: hidden; color: #f8fafc;
  }}
  .rw-widget {{
    width: {w}px; height: {h}px;
    display: flex; flex-direction: column;
    filter: drop-shadow(0 18px 40px rgba(0,0,0,.45));
    backdrop-filter: blur(18px);
  }}
  .lbl {{ line-height: 1.25; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }}
  .badge {{ display: flex; align-items: center; justify-content: center; padding: 0 10px; }}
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

/// Writes a standalone HTML5/CSS3 widget file to `%LOCALAPPDATA%\RustWallpaper\html_widgets\<id>.html`.
pub fn export_eww_pack_html(id: &str, stats: &SystemStats) -> std::io::Result<PathBuf> {
    let pack = load_eww_pack(id).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, format!("Unknown widget: {id}"))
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
    let disk_free = format!("{:.0} GB", (stats.disk_total_gb - stats.disk_used_gb).max(0.0));

    template
        .replace("{cpu}", &format!("{:.0}%", stats.cpu_usage_pct))
        .replace("{ram}", &format!("{:.0}%", stats.ram_pct))
        .replace("{ram_used}", &ram_used)
        .replace("{disk}", &format!("{:.0}%", stats.disk_pct))
        .replace("{disk_free}", &disk_free)
        .replace("{vol}", &format!("{}%", stats.volume_pct.unwrap_or(65)))
        .replace("{bri}", &format!("{}%", stats.brightness_pct.unwrap_or(80)))
        .replace("{bat}", &format!("{}%", stats.battery_pct.unwrap_or(100)))
        .replace("{hour}", &format!("{hour24:02}"))
        .replace("{hour12}", &format!("{hour12:02}"))
        .replace("{minute}", &format!("{:02}", now.minute()))
        .replace("{meridiem}", mer)
        .replace("{time}", &now.format("%I:%M %p").to_string())
        .replace("{time24}", &now.format("%H:%M").to_string())
        .replace("{day}", &format!("{:02}", now.day()))
        .replace("{weekday}", &now.format("%A").to_string())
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

/// Full **`raexera/tokyo`** dashboard (`TokyoNight.png` verbatim palette).
pub fn builtin_tokyo_dashboard() -> EwwPack {
    let bg = "#1A1B26";
    let track = "#1E202E";
    let fg = "#A9B1D6";
    let blue = "#7AA2F7";
    let mag = "#BB9AF7";
    let green = "#9ECE6A";
    let yellow = "#E0AF68";
    let cyan = "#73DACA";
    let red = "#F7768E";

    EwwPack {
        id: "tokyo_dashboard".to_string(),
        name: "Tokyo Night Dashboard".to_string(),
        source_repo: "https://github.com/raexera/tokyo".to_string(),
        width: 700,
        height: 392,
        root: EwwNode::Row {
            style: EwwStyle {
                spacing: Some(12.0),
                padding: Some(6.0),
                ..Default::default()
            },
            children: vec![
                // Left column: Profile + Quote
                EwwNode::Column {
                    style: EwwStyle {
                        width: Some(186.0),
                        spacing: Some(12.0),
                        ..Default::default()
                    },
                    children: vec![
                        EwwNode::Column {
                            style: s_card(bg, 12.0, 16.0, 8.0),
                            children: vec![
                                EwwNode::Ring {
                                    metric: "ram".to_string(),
                                    label: "{user}".to_string(),
                                    thickness: 4.0,
                                    style: EwwStyle {
                                        color: Some(mag.to_string()),
                                        track_color: Some(track.to_string()),
                                        width: Some(92.0),
                                        height: Some(92.0),
                                        font_size: Some(10.0),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Label {
                                    text: "{host}".to_string(),
                                    style: EwwStyle {
                                        color: Some(fg.to_string()),
                                        font_size: Some(15.0),
                                        bold: Some(true),
                                        align: Some("center".to_string()),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Label {
                                    text: "@{user}".to_string(),
                                    style: EwwStyle {
                                        color: Some(blue.to_string()),
                                        font_size: Some(11.5),
                                        align: Some("center".to_string()),
                                        ..Default::default()
                                    },
                                },
                            ],
                        },
                        EwwNode::Column {
                            style: s_card(bg, 12.0, 16.0, 6.0),
                            children: vec![
                                EwwNode::Label {
                                    text: "\"It is through science that we".to_string(),
                                    style: EwwStyle {
                                        color: Some(fg.to_string()),
                                        font_size: Some(10.5),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Label {
                                    text: "prove, but through intuition".to_string(),
                                    style: EwwStyle {
                                        color: Some(fg.to_string()),
                                        font_size: Some(10.5),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Label {
                                    text: "that we discover.\"".to_string(),
                                    style: EwwStyle {
                                        color: Some(fg.to_string()),
                                        font_size: Some(10.5),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Spacer { size: Some(4.0) },
                                EwwNode::Label {
                                    text: "~ Henri Poincaré ~".to_string(),
                                    style: EwwStyle {
                                        color: Some(cyan.to_string()),
                                        font_size: Some(10.0),
                                        align: Some("center".to_string()),
                                        ..Default::default()
                                    },
                                },
                            ],
                        },
                    ],
                },
                // Right area: (2×2 Leaf Rings + Clock | Music) over Task+Weather
                EwwNode::Column {
                    style: EwwStyle {
                        spacing: Some(12.0),
                        ..Default::default()
                    },
                    children: vec![
                        EwwNode::Row {
                            style: EwwStyle {
                                height: Some(228.0),
                                spacing: Some(12.0),
                                ..Default::default()
                            },
                            children: vec![
                                // Systray 2×2 leaf cards + Clock
                                EwwNode::Column {
                                    style: EwwStyle {
                                        width: Some(186.0),
                                        spacing: Some(10.0),
                                        ..Default::default()
                                    },
                                    children: vec![
                                        EwwNode::Row {
                                            style: EwwStyle {
                                                height: Some(74.0),
                                                spacing: Some(10.0),
                                                ..Default::default()
                                            },
                                            children: vec![
                                                EwwNode::Ring {
                                                    metric: "ram".to_string(),
                                                    label: "RAM".to_string(),
                                                    thickness: 7.0,
                                                    style: EwwStyle {
                                                        background: Some(bg.to_string()),
                                                        color: Some(blue.to_string()),
                                                        track_color: Some(track.to_string()),
                                                        leaf_corners: true,
                                                        border_radius: Some(20.0),
                                                        font_size: Some(9.0),
                                                        ..Default::default()
                                                    },
                                                },
                                                EwwNode::Ring {
                                                    metric: "vol".to_string(),
                                                    label: "VOL".to_string(),
                                                    thickness: 7.0,
                                                    style: EwwStyle {
                                                        background: Some(bg.to_string()),
                                                        color: Some(mag.to_string()),
                                                        track_color: Some(track.to_string()),
                                                        leaf_corners: true,
                                                        border_radius: Some(20.0),
                                                        font_size: Some(9.0),
                                                        ..Default::default()
                                                    },
                                                },
                                            ],
                                        },
                                        EwwNode::Row {
                                            style: EwwStyle {
                                                height: Some(74.0),
                                                spacing: Some(10.0),
                                                ..Default::default()
                                            },
                                            children: vec![
                                                EwwNode::Ring {
                                                    metric: "bat".to_string(),
                                                    label: "BAT".to_string(),
                                                    thickness: 7.0,
                                                    style: EwwStyle {
                                                        background: Some(bg.to_string()),
                                                        color: Some(green.to_string()),
                                                        track_color: Some(track.to_string()),
                                                        leaf_corners: true,
                                                        border_radius: Some(20.0),
                                                        font_size: Some(9.0),
                                                        ..Default::default()
                                                    },
                                                },
                                                EwwNode::Ring {
                                                    metric: "bri".to_string(),
                                                    label: "BRI".to_string(),
                                                    thickness: 7.0,
                                                    style: EwwStyle {
                                                        background: Some(bg.to_string()),
                                                        color: Some(yellow.to_string()),
                                                        track_color: Some(track.to_string()),
                                                        leaf_corners: true,
                                                        border_radius: Some(20.0),
                                                        font_size: Some(9.0),
                                                        ..Default::default()
                                                    },
                                                },
                                            ],
                                        },
                                        EwwNode::Column {
                                            style: s_card(bg, 12.0, 8.0, 2.0),
                                            children: vec![
                                                EwwNode::Label {
                                                    text: "{hour}:{minute}".to_string(),
                                                    style: EwwStyle {
                                                        color: Some(fg.to_string()),
                                                        font_size: Some(22.0),
                                                        bold: Some(true),
                                                        align: Some("center".to_string()),
                                                        ..Default::default()
                                                    },
                                                },
                                                EwwNode::Label {
                                                    text: "{date}".to_string(),
                                                    style: EwwStyle {
                                                        color: Some(blue.to_string()),
                                                        font_size: Some(10.5),
                                                        align: Some("center".to_string()),
                                                        ..Default::default()
                                                    },
                                                },
                                            ],
                                        },
                                    ],
                                },
                                // Music card
                                EwwNode::Column {
                                    style: s_card(bg, 12.0, 16.0, 8.0),
                                    children: vec![
                                        EwwNode::Badge {
                                            text: "NOW PLAYING".to_string(),
                                            style: EwwStyle {
                                                background: Some(track.to_string()),
                                                color: Some(mag.to_string()),
                                                border_radius: Some(8.0),
                                                height: Some(24.0),
                                                font_size: Some(9.5),
                                                bold: Some(true),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Spacer { size: Some(12.0) },
                                        EwwNode::Label {
                                            text: "{media_title}".to_string(),
                                            style: EwwStyle {
                                                color: Some(fg.to_string()),
                                                font_size: Some(15.0),
                                                bold: Some(true),
                                                align: Some("center".to_string()),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "{media_artist}".to_string(),
                                            style: EwwStyle {
                                                color: Some(blue.to_string()),
                                                font_size: Some(11.5),
                                                align: Some("center".to_string()),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Spacer { size: Some(10.0) },
                                        EwwNode::Row {
                                            style: EwwStyle {
                                                spacing: Some(12.0),
                                                height: Some(28.0),
                                                ..Default::default()
                                            },
                                            children: vec![
                                                EwwNode::Badge {
                                                    text: "<".to_string(),
                                                    style: EwwStyle {
                                                        background: Some(track.to_string()),
                                                        color: Some(fg.to_string()),
                                                        border_radius: Some(14.0),
                                                        font_size: Some(12.0),
                                                        bold: Some(true),
                                                        ..Default::default()
                                                    },
                                                },
                                                EwwNode::Badge {
                                                    text: "||".to_string(),
                                                    style: EwwStyle {
                                                        background: Some(mag.to_string()),
                                                        color: Some(bg.to_string()),
                                                        border_radius: Some(14.0),
                                                        font_size: Some(12.0),
                                                        bold: Some(true),
                                                        ..Default::default()
                                                    },
                                                },
                                                EwwNode::Badge {
                                                    text: ">".to_string(),
                                                    style: EwwStyle {
                                                        background: Some(track.to_string()),
                                                        color: Some(fg.to_string()),
                                                        border_radius: Some(14.0),
                                                        font_size: Some(12.0),
                                                        bold: Some(true),
                                                        ..Default::default()
                                                    },
                                                },
                                            ],
                                        },
                                        EwwNode::Spacer { size: Some(6.0) },
                                        EwwNode::Bar {
                                            metric: "media".to_string(),
                                            style: EwwStyle {
                                                color: Some(fg.to_string()),
                                                track_color: Some(bg.to_string()),
                                                border_color: Some(fg.to_string()),
                                                border_width: Some(1.5),
                                                border_radius: Some(6.0),
                                                height: Some(10.0),
                                                ..Default::default()
                                            },
                                        },
                                    ],
                                },
                            ],
                        },
                        // Task + Weather bottom card
                        EwwNode::Row {
                            style: s_card(bg, 12.0, 14.0, 14.0),
                            children: vec![
                                EwwNode::Column {
                                    style: EwwStyle {
                                        width: Some(140.0),
                                        spacing: Some(4.0),
                                        background: Some(track.to_string()),
                                        border_radius: Some(10.0),
                                        padding: Some(10.0),
                                        ..Default::default()
                                    },
                                    children: vec![
                                        EwwNode::Label {
                                            text: "{weekday}".to_string(),
                                            style: EwwStyle {
                                                color: Some(fg.to_string()),
                                                font_size: Some(12.0),
                                                bold: Some(true),
                                                align: Some("center".to_string()),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "{weather_temp}".to_string(),
                                            style: EwwStyle {
                                                color: Some(blue.to_string()),
                                                font_size: Some(26.0),
                                                bold: Some(true),
                                                align: Some("center".to_string()),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "{weather_cond}".to_string(),
                                            style: EwwStyle {
                                                color: Some(cyan.to_string()),
                                                font_size: Some(10.5),
                                                align: Some("center".to_string()),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "{weather_city}".to_string(),
                                            style: EwwStyle {
                                                color: Some(fg.to_string()),
                                                font_size: Some(9.5),
                                                align: Some("center".to_string()),
                                                ..Default::default()
                                            },
                                        },
                                    ],
                                },
                                EwwNode::Column {
                                    style: EwwStyle {
                                        spacing: Some(7.0),
                                        padding: Some(6.0),
                                        ..Default::default()
                                    },
                                    children: vec![
                                        EwwNode::Label {
                                            text: "System Summary".to_string(),
                                            style: EwwStyle {
                                                color: Some(yellow.to_string()),
                                                font_size: Some(12.5),
                                                bold: Some(true),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "●  {uptime} uptime".to_string(),
                                            style: EwwStyle {
                                                color: Some(fg.to_string()),
                                                font_size: Some(11.0),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "●  {ram_used} RAM used ({ram})".to_string(),
                                            style: EwwStyle {
                                                color: Some(blue.to_string()),
                                                font_size: Some(11.0),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "■  {disk_free} disk free ({disk})".to_string(),
                                            style: EwwStyle {
                                                color: Some(green.to_string()),
                                                font_size: Some(11.0),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "▲  CPU {cpu}  ·  BAT {bat}".to_string(),
                                            style: EwwStyle {
                                                color: Some(red.to_string()),
                                                font_size: Some(11.0),
                                                ..Default::default()
                                            },
                                        },
                                    ],
                                },
                            ],
                        },
                    ],
                },
            ],
        },
    }
}

/// Full **`Axarva/dotfiles-2.0`** sidebar (`sidebar.png` verbatim palette).
pub fn builtin_axarva_sidebar() -> EwwPack {
    let bg = "#121212";
    let surface = "#272626";
    let peach = "#FFD5CD";
    let coral = "#D35D6E";
    let green = "#90C861";
    let vol = "#C47EB7";
    let bri = "#84AFDB";
    let trough = "#4E4E4E";

    EwwPack {
        id: "axarva_sidebar".to_string(),
        name: "Axarva Sidebar".to_string(),
        source_repo: "https://github.com/Axarva/dotfiles-2.0".to_string(),
        width: 280,
        height: 486,
        root: EwwNode::Column {
            style: EwwStyle {
                spacing: Some(12.0),
                padding: Some(6.0),
                ..Default::default()
            },
            children: vec![
                // Top row: smol_calendar + weather_side
                EwwNode::Row {
                    style: EwwStyle {
                        height: Some(86.0),
                        spacing: Some(12.0),
                        ..Default::default()
                    },
                    children: vec![
                        EwwNode::Column {
                            style: EwwStyle {
                                width: Some(78.0),
                                background: Some(bg.to_string()),
                                border_radius: Some(14.0),
                                padding: Some(10.0),
                                spacing: Some(2.0),
                                ..Default::default()
                            },
                            children: vec![
                                EwwNode::Label {
                                    text: "{day}".to_string(),
                                    style: EwwStyle {
                                        color: Some(coral.to_string()),
                                        font_size: Some(28.0),
                                        bold: Some(true),
                                        align: Some("center".to_string()),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Label {
                                    text: "{month}".to_string(),
                                    style: EwwStyle {
                                        color: Some(peach.to_string()),
                                        font_size: Some(12.0),
                                        bold: Some(true),
                                        align: Some("center".to_string()),
                                        ..Default::default()
                                    },
                                },
                            ],
                        },
                        EwwNode::Column {
                            style: s_card(bg, 14.0, 12.0, 4.0),
                            children: vec![
                                EwwNode::Label {
                                    text: "{weather_temp}".to_string(),
                                    style: EwwStyle {
                                        color: Some(peach.to_string()),
                                        font_size: Some(22.0),
                                        bold: Some(true),
                                        align: Some("center".to_string()),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Label {
                                    text: "{weather_cond}".to_string(),
                                    style: EwwStyle {
                                        color: Some(coral.to_string()),
                                        font_size: Some(12.0),
                                        bold: Some(true),
                                        align: Some("center".to_string()),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Label {
                                    text: "{weather_city}".to_string(),
                                    style: EwwStyle {
                                        color: Some(bri.to_string()),
                                        font_size: Some(10.0),
                                        align: Some("center".to_string()),
                                        ..Default::default()
                                    },
                                },
                            ],
                        },
                    ],
                },
                // time_side
                EwwNode::Column {
                    style: EwwStyle {
                        height: Some(104.0),
                        background: Some(bg.to_string()),
                        border_radius: Some(14.0),
                        padding: Some(12.0),
                        spacing: Some(4.0),
                        ..Default::default()
                    },
                    children: vec![
                        EwwNode::Row {
                            style: EwwStyle {
                                spacing: Some(8.0),
                                height: Some(54.0),
                                ..Default::default()
                            },
                            children: vec![
                                EwwNode::Label {
                                    text: "{hour}".to_string(),
                                    style: EwwStyle {
                                        color: Some(peach.to_string()),
                                        font_size: Some(44.0),
                                        bold: Some(true),
                                        align: Some("right".to_string()),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Label {
                                    text: "{minute}".to_string(),
                                    style: EwwStyle {
                                        color: Some(coral.to_string()),
                                        font_size: Some(44.0),
                                        bold: Some(true),
                                        align: Some("left".to_string()),
                                        ..Default::default()
                                    },
                                },
                            ],
                        },
                        EwwNode::Label {
                            text: "{weekday}".to_string(),
                            style: EwwStyle {
                                color: Some(green.to_string()),
                                font_size: Some(13.0),
                                bold: Some(true),
                                align: Some("center".to_string()),
                                ..Default::default()
                            },
                        },
                    ],
                },
                // player_side
                EwwNode::Column {
                    style: EwwStyle {
                        height: Some(74.0),
                        background: Some(bg.to_string()),
                        border_radius: Some(14.0),
                        padding: Some(12.0),
                        spacing: Some(6.0),
                        ..Default::default()
                    },
                    children: vec![
                        EwwNode::Label {
                            text: "{media_title}".to_string(),
                            style: EwwStyle {
                                color: Some(peach.to_string()),
                                font_size: Some(13.0),
                                bold: Some(true),
                                align: Some("center".to_string()),
                                ..Default::default()
                            },
                        },
                        EwwNode::Label {
                            text: "◄   ‖   ►".to_string(),
                            style: EwwStyle {
                                color: Some(coral.to_string()),
                                font_size: Some(14.0),
                                bold: Some(true),
                                align: Some("center".to_string()),
                                ..Default::default()
                            },
                        },
                    ],
                },
                // sliders_side
                EwwNode::Column {
                    style: EwwStyle {
                        height: Some(98.0),
                        background: Some(bg.to_string()),
                        border_radius: Some(14.0),
                        padding: Some(16.0),
                        spacing: Some(13.0),
                        ..Default::default()
                    },
                    children: vec![
                        EwwNode::Bar {
                            metric: "vol".to_string(),
                            style: EwwStyle {
                                color: Some(vol.to_string()),
                                track_color: Some(trough.to_string()),
                                border_radius: Some(4.0),
                                height: Some(6.0),
                                ..Default::default()
                            },
                        },
                        EwwNode::Bar {
                            metric: "bri".to_string(),
                            style: EwwStyle {
                                color: Some(bri.to_string()),
                                track_color: Some(trough.to_string()),
                                border_radius: Some(4.0),
                                height: Some(6.0),
                                ..Default::default()
                            },
                        },
                        EwwNode::Bar {
                            metric: "ram".to_string(),
                            style: EwwStyle {
                                color: Some(coral.to_string()),
                                track_color: Some(trough.to_string()),
                                border_radius: Some(4.0),
                                height: Some(6.0),
                                ..Default::default()
                            },
                        },
                        EwwNode::Bar {
                            metric: "bat".to_string(),
                            style: EwwStyle {
                                color: Some(green.to_string()),
                                track_color: Some(trough.to_string()),
                                border_radius: Some(4.0),
                                height: Some(6.0),
                                ..Default::default()
                            },
                        },
                    ],
                },
                // sys_side: search pill + power labels
                EwwNode::Column {
                    style: EwwStyle {
                        height: Some(58.0),
                        background: Some(bg.to_string()),
                        border_radius: Some(14.0),
                        padding: Some(10.0),
                        spacing: Some(6.0),
                        ..Default::default()
                    },
                    children: vec![
                        EwwNode::Badge {
                            text: "Search…".to_string(),
                            style: EwwStyle {
                                background: Some(surface.to_string()),
                                color: Some(peach.to_string()),
                                border_radius: Some(10.0),
                                height: Some(24.0),
                                font_size: Some(11.0),
                                ..Default::default()
                            },
                        },
                    ],
                },
            ],
        },
    }
}

/// Full **`adi1090x/widgets`** Nord Dashboard (`previews/dashboard.png` verbatim palette).
pub fn builtin_adi_nord_dashboard() -> EwwPack {
    let win = "#2E3440";
    let trough = "#3A404C";
    let red = "#BF616A";
    let green = "#A3BE8C";
    let yellow = "#EBCB8B";
    let cyan = "#88C0D0";
    let blue = "#81A1C1";
    let purple = "#B48EAD";
    let teal = "#8FBCBB";
    let pink = "#D46389";
    let fg = "#E5E9F0";
    let temp = "#A6D1DD";

    EwwPack {
        id: "adi_nord_dashboard".to_string(),
        name: "adi1090x Nord Dashboard".to_string(),
        source_repo: "https://github.com/adi1090x/widgets".to_string(),
        width: 700,
        height: 368,
        root: EwwNode::Row {
            style: EwwStyle {
                spacing: Some(12.0),
                padding: Some(6.0),
                ..Default::default()
            },
            children: vec![
                // Left column: Profile + Chunky Nord Bars
                EwwNode::Column {
                    style: EwwStyle {
                        width: Some(196.0),
                        spacing: Some(12.0),
                        ..Default::default()
                    },
                    children: vec![
                        EwwNode::Column {
                            style: s_card(win, 16.0, 14.0, 6.0),
                            children: vec![
                                EwwNode::Ring {
                                    metric: "cpu".to_string(),
                                    label: "{user}".to_string(),
                                    thickness: 4.5,
                                    style: EwwStyle {
                                        color: Some(pink.to_string()),
                                        track_color: Some(trough.to_string()),
                                        width: Some(88.0),
                                        height: Some(88.0),
                                        font_size: Some(10.0),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Label {
                                    text: "{user}".to_string(),
                                    style: EwwStyle {
                                        color: Some(pink.to_string()),
                                        font_size: Some(17.0),
                                        bold: Some(true),
                                        align: Some("center".to_string()),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Label {
                                    text: "@{host}".to_string(),
                                    style: EwwStyle {
                                        color: Some(teal.to_string()),
                                        font_size: Some(11.5),
                                        bold: Some(true),
                                        align: Some("center".to_string()),
                                        ..Default::default()
                                    },
                                },
                            ],
                        },
                        EwwNode::Column {
                            style: s_card(win, 16.0, 14.0, 10.0),
                            children: vec![
                                EwwNode::Bar {
                                    metric: "cpu".to_string(),
                                    style: EwwStyle {
                                        color: Some(red.to_string()),
                                        track_color: Some(trough.to_string()),
                                        border_radius: Some(8.0),
                                        height: Some(16.0),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Bar {
                                    metric: "ram".to_string(),
                                    style: EwwStyle {
                                        color: Some(green.to_string()),
                                        track_color: Some(trough.to_string()),
                                        border_radius: Some(8.0),
                                        height: Some(16.0),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Bar {
                                    metric: "bri".to_string(),
                                    style: EwwStyle {
                                        color: Some(yellow.to_string()),
                                        track_color: Some(trough.to_string()),
                                        border_radius: Some(8.0),
                                        height: Some(16.0),
                                        ..Default::default()
                                    },
                                },
                                EwwNode::Bar {
                                    metric: "bat".to_string(),
                                    style: EwwStyle {
                                        color: Some(cyan.to_string()),
                                        track_color: Some(trough.to_string()),
                                        border_radius: Some(8.0),
                                        height: Some(16.0),
                                        ..Default::default()
                                    },
                                },
                            ],
                        },
                    ],
                },
                // Right area: (Clock+Uptime | Weather) over (Music | Disk)
                EwwNode::Column {
                    style: EwwStyle {
                        spacing: Some(12.0),
                        ..Default::default()
                    },
                    children: vec![
                        EwwNode::Row {
                            style: EwwStyle {
                                height: Some(176.0),
                                spacing: Some(12.0),
                                ..Default::default()
                            },
                            children: vec![
                                EwwNode::Column {
                                    style: EwwStyle {
                                        width: Some(196.0),
                                        spacing: Some(12.0),
                                        ..Default::default()
                                    },
                                    children: vec![
                                        EwwNode::Column {
                                            style: s_card(win, 16.0, 12.0, 2.0),
                                            children: vec![
                                                EwwNode::Row {
                                                    style: EwwStyle {
                                                        height: Some(46.0),
                                                        spacing: Some(6.0),
                                                        ..Default::default()
                                                    },
                                                    children: vec![
                                                        EwwNode::Label {
                                                            text: "{hour12}:{minute}".to_string(),
                                                            style: EwwStyle {
                                                                color: Some(blue.to_string()),
                                                                font_size: Some(32.0),
                                                                bold: Some(true),
                                                                ..Default::default()
                                                            },
                                                        },
                                                        EwwNode::Label {
                                                            text: "{meridiem}".to_string(),
                                                            style: EwwStyle {
                                                                color: Some(green.to_string()),
                                                                font_size: Some(16.0),
                                                                bold: Some(true),
                                                                ..Default::default()
                                                            },
                                                        },
                                                    ],
                                                },
                                                EwwNode::Label {
                                                    text: "{weekday}".to_string(),
                                                    style: EwwStyle {
                                                        color: Some(yellow.to_string()),
                                                        font_size: Some(14.0),
                                                        ..Default::default()
                                                    },
                                                },
                                            ],
                                        },
                                        EwwNode::Column {
                                            style: s_card(win, 16.0, 12.0, 2.0),
                                            children: vec![
                                                EwwNode::Label {
                                                    text: "{uptime_h}".to_string(),
                                                    style: EwwStyle {
                                                        color: Some(fg.to_string()),
                                                        font_size: Some(17.0),
                                                        bold: Some(true),
                                                        align: Some("center".to_string()),
                                                        ..Default::default()
                                                    },
                                                },
                                                EwwNode::Label {
                                                    text: "{uptime_m}".to_string(),
                                                    style: EwwStyle {
                                                        color: Some(purple.to_string()),
                                                        font_size: Some(13.0),
                                                        bold: Some(true),
                                                        align: Some("center".to_string()),
                                                        ..Default::default()
                                                    },
                                                },
                                            ],
                                        },
                                    ],
                                },
                                EwwNode::Column {
                                    style: s_card(win, 16.0, 16.0, 8.0),
                                    children: vec![
                                        EwwNode::Label {
                                            text: "{weather_temp}".to_string(),
                                            style: EwwStyle {
                                                color: Some(temp.to_string()),
                                                font_size: Some(46.0),
                                                bold: Some(true),
                                                align: Some("right".to_string()),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "{weather_cond}".to_string(),
                                            style: EwwStyle {
                                                color: Some(red.to_string()),
                                                font_size: Some(22.0),
                                                bold: Some(true),
                                                align: Some("center".to_string()),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "{weather_city}".to_string(),
                                            style: EwwStyle {
                                                color: Some(fg.to_string()),
                                                font_size: Some(12.0),
                                                align: Some("center".to_string()),
                                                ..Default::default()
                                            },
                                        },
                                    ],
                                },
                            ],
                        },
                        EwwNode::Row {
                            style: EwwStyle {
                                spacing: Some(12.0),
                                ..Default::default()
                            },
                            children: vec![
                                EwwNode::Column {
                                    style: s_card(win, 16.0, 16.0, 8.0),
                                    children: vec![
                                        EwwNode::Label {
                                            text: "{media_title}".to_string(),
                                            style: EwwStyle {
                                                color: Some(teal.to_string()),
                                                font_size: Some(17.0),
                                                bold: Some(true),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "{media_artist}".to_string(),
                                            style: EwwStyle {
                                                color: Some(yellow.to_string()),
                                                font_size: Some(12.0),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Spacer { size: Some(10.0) },
                                        EwwNode::Label {
                                            text: "◄   ||   ►".to_string(),
                                            style: EwwStyle {
                                                color: Some(green.to_string()),
                                                font_size: Some(18.0),
                                                bold: Some(true),
                                                align: Some("center".to_string()),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Bar {
                                            metric: "media".to_string(),
                                            style: EwwStyle {
                                                color: Some(purple.to_string()),
                                                track_color: Some(trough.to_string()),
                                                border_radius: Some(6.0),
                                                height: Some(12.0),
                                                ..Default::default()
                                            },
                                        },
                                    ],
                                },
                                EwwNode::Column {
                                    style: EwwStyle {
                                        width: Some(156.0),
                                        background: Some(win.to_string()),
                                        border_radius: Some(16.0),
                                        padding: Some(14.0),
                                        spacing: Some(6.0),
                                        ..Default::default()
                                    },
                                    children: vec![
                                        EwwNode::Badge {
                                            text: "{disk_free}".to_string(),
                                            style: EwwStyle {
                                                background: Some(trough.to_string()),
                                                color: Some(fg.to_string()),
                                                border_radius: Some(10.0),
                                                height: Some(36.0),
                                                font_size: Some(18.0),
                                                bold: Some(true),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "Disk Free ({disk})".to_string(),
                                            style: EwwStyle {
                                                color: Some(cyan.to_string()),
                                                font_size: Some(10.5),
                                                align: Some("center".to_string()),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "Documents".to_string(),
                                            style: EwwStyle {
                                                color: Some(red.to_string()),
                                                font_size: Some(11.0),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "Downloads".to_string(),
                                            style: EwwStyle {
                                                color: Some(green.to_string()),
                                                font_size: Some(11.0),
                                                ..Default::default()
                                            },
                                        },
                                        EwwNode::Label {
                                            text: "Pictures".to_string(),
                                            style: EwwStyle {
                                                color: Some(blue.to_string()),
                                                font_size: Some(11.0),
                                                ..Default::default()
                                            },
                                        },
                                    ],
                                },
                            ],
                        },
                    ],
                },
            ],
        },
    }
}

/// Faithful **`perfree/deskglaze`** Glass Clock (`examples/plugins/desk-clock/main.js`):
/// frosted rounded card (`glass: 22px`), big centered `HH:MM`, `M/D  Weekday`, and day progress bar.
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
                            children: vec![
                                EwwNode::Label {
                                    text: "CPU {cpu}".to_string(),
                                    style: EwwStyle {
                                        color: Some(fg.to_string()),
                                        font_size: Some(15.0),
                                        bold: Some(true),
                                        align: Some("center".to_string()),
                                        ..Default::default()
                                    },
                                },
                            ],
                        },
                        EwwNode::Column {
                            style: s_card(track, 10.0, 8.0, 2.0),
                            children: vec![
                                EwwNode::Label {
                                    text: "RAM {ram}".to_string(),
                                    style: EwwStyle {
                                        color: Some(fg.to_string()),
                                        font_size: Some(15.0),
                                        bold: Some(true),
                                        align: Some("center".to_string()),
                                        ..Default::default()
                                    },
                                },
                            ],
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
        assert_eq!(resolve_eww_text("CPU {cpu} RAM {ram}", &stats), "CPU 37% RAM 64%");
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
}
