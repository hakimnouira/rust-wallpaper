//! Built-in interactive HTML5, WebGL, and Canvas wallpapers.
//!
//! Provides self-contained, offline-capable interactive widgets such as
//! Digital Clock HUDs, Matrix Digital Rain, 3D Hyperspace Starfield,
//! and Glowing Audio Visualizers that run inside the embedded WebPlayer.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Rendering backend chosen for desktop widgets (mirrors the wallpaper engine selector).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetRenderEngine {
    /// Zero-browser pure-Rust Win32 layered overlays (`ab_glyph` + `PixelBuffer`).
    #[default]
    RustNative,
    /// Self-contained HTML5/CSS3 widgets opened via the WebPlayer or browser.
    HtmlCss,
}

impl WidgetRenderEngine {
    pub fn label(self) -> &'static str {
        match self {
            Self::RustNative => "Rust Native (Low RAM)",
            Self::HtmlCss => "HTML / CSS (Web)",
        }
    }
}

/// Window material backdrop style for studio-grade floating desktop widgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetBackdrop {
    /// Clean translucent card fill (classic layered overlay).
    Off,
    /// Frosted Acrylic glass material with specular rim and subtle grain.
    #[default]
    Acrylic,
    /// Windows 11 Mica-inspired wallpaper-tinted material surface.
    Mica,
}

impl WidgetBackdrop {
    pub const ALL: [Self; 3] = [Self::Off, Self::Acrylic, Self::Mica];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Acrylic => "Acrylic",
            Self::Mica => "Mica",
        }
    }
}

/// Visual design preset applied to all floating desktop widgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetThemePreset {
    #[default]
    FrostedGlass,
    EditorialMinimal,
    NeonHud,
    TokyoNight,
    AxarvaVelvet,
    AdiPaper,
    DeskGlazePaper,
}

impl WidgetThemePreset {
    pub const ALL: [Self; 7] = [
        Self::FrostedGlass,
        Self::EditorialMinimal,
        Self::NeonHud,
        Self::TokyoNight,
        Self::AxarvaVelvet,
        Self::AdiPaper,
        Self::DeskGlazePaper,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::FrostedGlass => "Frosted Glass",
            Self::EditorialMinimal => "Editorial Minimal",
            Self::NeonHud => "Neon HUD",
            Self::TokyoNight => "Tokyo Night",
            Self::AxarvaVelvet => "Axarva Velvet",
            Self::AdiPaper => "Adi Paper",
            Self::DeskGlazePaper => "DeskGlaze Paper",
        }
    }

    /// Signature accent hex inspired by each Eww/DeskGlaze showcase repo.
    pub fn default_accent_hex(self) -> &'static str {
        match self {
            Self::FrostedGlass => "#38BDF8",
            Self::EditorialMinimal => "#F8FAFC",
            Self::NeonHud => "#22D3EE",
            Self::TokyoNight => "#7AA2F7",
            Self::AxarvaVelvet => "#D35D6E",
            Self::AdiPaper => "#C04364",
            Self::DeskGlazePaper => "#B4552D",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    pub text: String,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CustomApiField {
    pub label: String,
    pub json_path: String,
    #[serde(default)]
    pub suffix: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct MonitoredService {
    pub name: String,
    pub url: String,
}

/// Kind of native transparent floating desktop widget overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopWidgetKind {
    Clock,
    SystemMonitor,
    Weather,
    UptimeBattery,
    MediaPlayer,
    AudioVisualizer,
    MiniCalendar,
    QuickNotes,
    PomodoroTimer,
    StorageNetwork,
    Greeting,
    QuickSearch,
    StocksTicker,
    CustomApi,
    ServiceMonitor,
    RssFeed,
    CalendarEvents,
    CircularRings,
    LiveSparkline,
    HabitRings,
    AudioSlider,
    AudioDevices,
    MicSlider,
    KeyboardLayout,
    DynamicIsland,
    BrightnessSlider,
    VirtualDesktop,
    QuickActions,
    EwwDashboard,
    TokyoSystray,
    AxarvaSliders,
    AdiArinBar,
    TokyoDashboard,
    AxarvaSidebar,
    AdiNordDashboard,
    DeskGlazeClock,
    DeskGlazeWorkbench,
    TokyoRail,
    TokyoTopBox,
    AxarvaTopBar,
    AxarvaCenter,
    AxarvaDock,
    StudioGlass,
    NoctaliaBar,
    MaterialDash,
    AtriumGlass,
    YasbIslands,
}

impl DesktopWidgetKind {
    pub const ALL: [Self; 47] = [
        Self::Clock,
        Self::SystemMonitor,
        Self::Weather,
        Self::UptimeBattery,
        Self::MediaPlayer,
        Self::AudioVisualizer,
        Self::MiniCalendar,
        Self::QuickNotes,
        Self::PomodoroTimer,
        Self::StorageNetwork,
        Self::Greeting,
        Self::QuickSearch,
        Self::StocksTicker,
        Self::CustomApi,
        Self::ServiceMonitor,
        Self::RssFeed,
        Self::CalendarEvents,
        Self::CircularRings,
        Self::LiveSparkline,
        Self::HabitRings,
        Self::AudioSlider,
        Self::AudioDevices,
        Self::MicSlider,
        Self::KeyboardLayout,
        Self::DynamicIsland,
        Self::BrightnessSlider,
        Self::VirtualDesktop,
        Self::QuickActions,
        Self::EwwDashboard,
        Self::TokyoSystray,
        Self::AxarvaSliders,
        Self::AdiArinBar,
        Self::TokyoDashboard,
        Self::AxarvaSidebar,
        Self::AdiNordDashboard,
        Self::DeskGlazeClock,
        Self::DeskGlazeWorkbench,
        Self::TokyoRail,
        Self::TokyoTopBox,
        Self::AxarvaTopBar,
        Self::AxarvaCenter,
        Self::AxarvaDock,
        Self::StudioGlass,
        Self::NoctaliaBar,
        Self::MaterialDash,
        Self::AtriumGlass,
        Self::YasbIslands,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Clock => "clock",
            Self::SystemMonitor => "system_monitor",
            Self::Weather => "weather",
            Self::UptimeBattery => "uptime_battery",
            Self::MediaPlayer => "media_player",
            Self::AudioVisualizer => "audio_visualizer",
            Self::MiniCalendar => "mini_calendar",
            Self::QuickNotes => "quick_notes",
            Self::PomodoroTimer => "pomodoro_timer",
            Self::StorageNetwork => "storage_network",
            Self::Greeting => "greeting",
            Self::QuickSearch => "quick_search",
            Self::StocksTicker => "stocks_ticker",
            Self::CustomApi => "custom_api",
            Self::ServiceMonitor => "service_monitor",
            Self::RssFeed => "rss_feed",
            Self::CalendarEvents => "calendar_events",
            Self::CircularRings => "circular_rings",
            Self::LiveSparkline => "live_sparkline",
            Self::HabitRings => "habit_rings",
            Self::AudioSlider => "audio_slider",
            Self::AudioDevices => "audio_devices",
            Self::MicSlider => "mic_slider",
            Self::KeyboardLayout => "keyboard_layout",
            Self::DynamicIsland => "dynamic_island",
            Self::BrightnessSlider => "brightness_slider",
            Self::VirtualDesktop => "virtual_desktop",
            Self::QuickActions => "quick_actions",
            Self::EwwDashboard => "eww_dashboard",
            Self::TokyoSystray => "tokyo_systray",
            Self::AxarvaSliders => "axarva_sliders",
            Self::AdiArinBar => "adi_arin_bar",
            Self::TokyoDashboard => "tokyo_dashboard",
            Self::AxarvaSidebar => "axarva_sidebar",
            Self::AdiNordDashboard => "adi_nord_dashboard",
            Self::DeskGlazeClock => "deskglaze_clock",
            Self::DeskGlazeWorkbench => "deskglaze_workbench",
            Self::TokyoRail => "tokyo_rail",
            Self::TokyoTopBox => "tokyo_topbox",
            Self::AxarvaTopBar => "axarva_topbar",
            Self::AxarvaCenter => "axarva_center",
            Self::AxarvaDock => "axarva_dock",
            Self::StudioGlass => "studio_glass",
            Self::NoctaliaBar => "noctalia_bar",
            Self::MaterialDash => "material_dash",
            Self::AtriumGlass => "atrium_glass",
            Self::YasbIslands => "yasb_islands",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Clock => "Clock & Date",
            Self::SystemMonitor => "System Monitor",
            Self::Weather => "Weather",
            Self::UptimeBattery => "Uptime & Battery",
            Self::MediaPlayer => "Media Now Playing",
            Self::AudioVisualizer => "Audio Visualizer",
            Self::MiniCalendar => "Mini Calendar",
            Self::QuickNotes => "Quick Notes & To-Do",
            Self::PomodoroTimer => "Pomodoro Timer",
            Self::StorageNetwork => "Drives & Network",
            Self::Greeting => "Greeting",
            Self::QuickSearch => "Quick Search",
            Self::StocksTicker => "Stocks Ticker",
            Self::CustomApi => "Custom JSON API",
            Self::ServiceMonitor => "Service Monitor",
            Self::RssFeed => "RSS / News Feed",
            Self::CalendarEvents => "Calendar Events (iCal)",
            Self::CircularRings => "Circular Rings (Eww)",
            Self::LiveSparkline => "Live Graph (Eww)",
            Self::HabitRings => "Habit Gauges (DeskGlaze)",
            Self::AudioSlider => "Volume Slider (Way-Edges)",
            Self::AudioDevices => "Audio Devices (Zebar)",
            Self::MicSlider => "Mic Volume Slider (Way-Edges)",
            Self::KeyboardLayout => "Keyboard Layout (Zebar)",
            Self::DynamicIsland => "Dynamic Island (DeskGlaze)",
            Self::BrightnessSlider => "Brightness Slider (Way-Edges)",
            Self::VirtualDesktop => "Virtual Desktops (Zebar)",
            Self::QuickActions => "Quick Actions (Way-Edges)",
            Self::EwwDashboard => "Bento Dashboard (Eww)",
            Self::TokyoSystray => "Tokyo 2×2 Radial (raexera/tokyo)",
            Self::AxarvaSliders => "Axarva Sliders (Axarva/dotfiles-2.0)",
            Self::AdiArinBar => "Arin Dock Bar (adi1090x/widgets)",
            Self::TokyoDashboard => "Full Tokyo Dashboard (raexera/tokyo)",
            Self::AxarvaSidebar => "Full Axarva Sidebar (Axarva/dotfiles-2.0)",
            Self::AdiNordDashboard => "Full Nord Dashboard (adi1090x/widgets)",
            Self::DeskGlazeClock => "DeskGlaze Glass Clock (deskglaze)",
            Self::DeskGlazeWorkbench => "DeskGlaze Workbench (deskglaze)",
            Self::TokyoRail => "Tokyo App Rail (raexera/tokyo)",
            Self::TokyoTopBox => "Tokyo Terminal Box (raexera/tokyo)",
            Self::AxarvaTopBar => "Axarva Top Bar & Toast (Axarva/dotfiles-2.0)",
            Self::AxarvaCenter => "Axarva Center Info & Visualizer (Axarva/dotfiles-2.0)",
            Self::AxarvaDock => "Axarva Dock (Axarva/dotfiles-2.0)",
            Self::StudioGlass => "Studio Glass Windows 11 Panel",
            Self::NoctaliaBar => "Noctalia Capsule Bar (noctalia-dev/noctalia)",
            Self::MaterialDash => "Material You Dashboard (Caelestia-inspired)",
            Self::AtriumGlass => "Atrium Glass Dashboard (wynter-yaxley/atrium-desktop)",
            Self::YasbIslands => "Yasb Islands Bar (amnweb/yasb)",
        }
    }

    pub fn default_position(self) -> (i32, i32) {
        match self {
            Self::Clock => (40, 40),
            Self::SystemMonitor => (40, 210),
            Self::Weather => (48, 464),
            Self::UptimeBattery => (48, 624),
            Self::MediaPlayer => (380, 40),
            Self::AudioVisualizer => (380, 200),
            Self::MiniCalendar => (740, 40),
            Self::QuickNotes => (740, 320),
            Self::PomodoroTimer => (380, 360),
            Self::StorageNetwork => (380, 540),
            Self::Greeting => (40, 780),
            Self::QuickSearch => (380, 780),
            Self::StocksTicker => (740, 580),
            Self::CustomApi => (740, 700),
            Self::ServiceMonitor => (1080, 40),
            Self::RssFeed => (1080, 236),
            Self::CalendarEvents => (1080, 432),
            Self::CircularRings => (1080, 628),
            Self::LiveSparkline => (1080, 772),
            Self::HabitRings => (740, 868),
            Self::AudioSlider => (380, 868),
            Self::AudioDevices => (48, 940),
            Self::MicSlider => (380, 980),
            Self::KeyboardLayout => (700, 1020),
            Self::DynamicIsland => (860, 1020),
            Self::BrightnessSlider => (40, 1050),
            Self::VirtualDesktop => (1080, 920),
            Self::QuickActions => (700, 1140),
            Self::EwwDashboard => (40, 1170),
            Self::TokyoSystray => (420, 1170),
            Self::AxarvaSliders => (690, 1260),
            Self::AdiArinBar => (990, 1170),
            Self::TokyoDashboard => (80, 120),
            Self::AxarvaSidebar => (24, 60),
            Self::AdiNordDashboard => (120, 140),
            Self::DeskGlazeClock => (60, 90),
            Self::DeskGlazeWorkbench => (300, 90),
            Self::TokyoRail => (20, 220),
            Self::TokyoTopBox => (100, 40),
            Self::AxarvaTopBar => (0, 0),
            Self::AxarvaCenter => (420, 220),
            Self::AxarvaDock => (640, 940),
            Self::StudioGlass => (440, 380),
            Self::NoctaliaBar => (24, 12),
            Self::MaterialDash => (400, 620),
            Self::AtriumGlass => (324, 216),
            Self::YasbIslands => (24, 12),
        }
    }

    /// Returns the `eww_*` pack id this kind renders with, if it is a declarative pack.
    pub fn eww_pack_id(self) -> Option<&'static str> {
        matches!(
            self,
            Self::TokyoDashboard
                | Self::TokyoRail
                | Self::TokyoTopBox
                | Self::AxarvaSidebar
                | Self::AxarvaTopBar
                | Self::AxarvaCenter
                | Self::AxarvaDock
                | Self::AdiNordDashboard
                | Self::DeskGlazeClock
                | Self::DeskGlazeWorkbench
                | Self::StudioGlass
                | Self::NoctaliaBar
                | Self::MaterialDash
                | Self::AtriumGlass
                | Self::YasbIslands
        )
        .then(|| self.id())
    }
}

fn default_habit_values() -> [u8; 3] {
    [40, 65, 20]
}
fn default_habit_labels() -> [String; 3] {
    [
        "Water".to_string(),
        "Moves".to_string(),
        "Focus".to_string(),
    ]
}
fn default_graph_metric() -> String {
    "cpu".to_string()
}

fn default_search_engine() -> String {
    "google".to_string()
}
fn default_stocks_symbols() -> Vec<String> {
    vec![
        "AAPL".to_string(),
        "NVDA".to_string(),
        "BTC-USD".to_string(),
    ]
}
fn default_custom_api_refresh() -> u32 {
    60
}

/// Returns a time-of-day greeting string for `hour` (0..=23) and optional display `name`.
pub fn greeting_for_hour(hour: u32, name: &str) -> String {
    let base = match hour % 24 {
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        18..=21 => "Good evening",
        _ => "Good night",
    };
    let trimmed = name.trim();
    if trimmed.is_empty() {
        base.to_string()
    } else {
        format!("{base}, {trimmed}")
    }
}

/// Builds a browser launch URL for the Quick Search widget.
pub fn build_search_url(engine: &str, query: &str) -> String {
    let q = query.trim();
    if q.starts_with("http://") || q.starts_with("https://") {
        return q.to_string();
    }
    let encoded: String = q
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    let e = engine.trim();
    if e.contains("{q}") {
        return e.replace("{q}", &encoded);
    }
    match e.to_ascii_lowercase().as_str() {
        "duckduckgo" | "ddg" => format!("https://duckduckgo.com/?q={encoded}"),
        "bing" => format!("https://www.bing.com/search?q={encoded}"),
        "brave" => format!("https://search.brave.com/search?q={encoded}"),
        _ => format!("https://www.google.com/search?q={encoded}"),
    }
}

/// Extracts a scalar value from JSON using a dot/bracket path with optional Eww/`jaq`-style
/// format pipes (`| round`, `| round(n)`, `| upper`, `| lower`, `| abs`, `| pct`, `| trim`),
/// e.g. `data.items[0].price | round` or `data.ratio | pct`.
pub fn extract_json_path(value: &serde_json::Value, path: &str) -> Option<String> {
    let mut stages = path.split('|');
    let raw_path = stages.next()?.trim();
    let mut cur = value;
    for raw_part in raw_path.split('.') {
        if raw_part.is_empty() {
            continue;
        }
        // Handle `key[0]` segments cleanly.
        let mut rest = raw_part;
        while let Some(open) = rest.find('[') {
            let key = &rest[..open];
            if !key.is_empty() {
                cur = cur.get(key)?;
            }
            let close = rest[open..].find(']')? + open;
            let idx: usize = rest[open + 1..close].trim().parse().ok()?;
            cur = cur.get(idx)?;
            rest = &rest[close + 1..];
        }
        if !rest.is_empty() {
            if let Ok(idx) = rest.parse::<usize>() {
                if let Some(el) = cur.get(idx) {
                    cur = el;
                    continue;
                }
            }
            cur = cur.get(rest)?;
        }
    }
    let mut formatted = match cur {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                if f.fract() == 0.0 && f.abs() < 1e12 {
                    format!("{f:.0}")
                } else {
                    format!("{f:.2}")
                }
            } else {
                n.to_string()
            }
        }
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Null => "—".to_string(),
        other => other.to_string(),
    };
    for pipe in stages {
        formatted = apply_json_pipe(&formatted, pipe.trim());
    }
    Some(formatted)
}

fn apply_json_pipe(input: &str, pipe: &str) -> String {
    if pipe.is_empty() {
        return input.to_string();
    }
    if pipe == "upper" {
        return input.to_uppercase();
    }
    if pipe == "lower" {
        return input.to_lowercase();
    }
    if pipe == "trim" {
        return input.trim().to_string();
    }
    if pipe == "abs" {
        if let Ok(v) = input.trim().parse::<f64>() {
            let a = v.abs();
            return if a.fract() == 0.0 && a < 1e12 {
                format!("{a:.0}")
            } else {
                format!("{a:.2}")
            };
        }
        return input.to_string();
    }
    if pipe == "round" {
        if let Ok(v) = input.trim().parse::<f64>() {
            return format!("{:.0}", v.round());
        }
        return input.to_string();
    }
    if let Some(inner) = pipe
        .strip_prefix("round(")
        .and_then(|s| s.strip_suffix(')'))
    {
        if let (Ok(v), Ok(places)) = (input.trim().parse::<f64>(), inner.trim().parse::<usize>()) {
            let p = places.min(6);
            return format!("{v:.p$}");
        }
        return input.to_string();
    }
    if pipe == "pct" {
        if let Ok(v) = input.trim().parse::<f64>() {
            return format!("{:.0}%", (v * 100.0).round());
        }
        return input.to_string();
    }
    input.to_string()
}

/// Time-windowed auto-scaling sparkline history (inspired by Eww's `graph.rs`).
#[derive(Debug, Clone)]
pub struct SparklineHistory {
    samples: std::collections::VecDeque<(std::time::Instant, f64)>,
    window: std::time::Duration,
    max_samples: usize,
}

impl SparklineHistory {
    pub fn new(window: std::time::Duration, max_samples: usize) -> Self {
        Self {
            samples: std::collections::VecDeque::new(),
            window,
            max_samples: max_samples.max(2),
        }
    }

    pub fn push(&mut self, value: f64, now: std::time::Instant) {
        if !value.is_finite() {
            return;
        }
        self.samples.push_back((now, value));
        while let Some((ts, _)) = self.samples.front() {
            if now.saturating_duration_since(*ts) > self.window
                || self.samples.len() > self.max_samples
            {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Returns `(min, max)` across the retained window, expanding slightly if flat.
    pub fn bounds(&self) -> (f64, f64) {
        let Some(&(_, first)) = self.samples.front() else {
            return (0.0, 1.0);
        };
        let (mut lo, mut hi) = (first, first);
        for &(_, v) in &self.samples {
            if v < lo {
                lo = v;
            }
            if v > hi {
                hi = v;
            }
        }
        if (hi - lo).abs() < 1e-6 {
            (lo, lo + 1.0)
        } else {
            (lo, hi)
        }
    }

    /// Returns values normalized into `0.0..=1.0` across the active dynamic window.
    pub fn normalized(&self) -> Vec<f32> {
        let (lo, hi) = self.bounds();
        let span = hi - lo;
        self.samples
            .iter()
            .map(|&(_, v)| ((v - lo) / span).clamp(0.0, 1.0) as f32)
            .collect()
    }
}

/// Extracts up to `max_items` headline titles from an RSS or Atom XML feed.
pub fn parse_rss_titles(xml: &str, max_items: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while out.len() < max_items {
        let item_pos = rest.find("<item").or_else(|| rest.find("<entry"));
        let Some(start) = item_pos else { break };
        rest = &rest[start..];
        let Some(t_open) = rest.find("<title") else {
            break;
        };
        let after_open = &rest[t_open..];
        let Some(gt) = after_open.find('>') else {
            break;
        };
        let inner = &after_open[gt + 1..];
        let Some(t_close) = inner.find("</title>") else {
            break;
        };
        let raw = inner[..t_close].trim();
        let un_cdata = raw
            .strip_prefix("<![CDATA[")
            .and_then(|s| s.strip_suffix("]]>"))
            .unwrap_or(raw);
        let decoded = un_cdata
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&apos;", "'");
        let clean = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
        if !clean.is_empty() {
            out.push(clean);
        }
        rest = &inner[t_close + 8..];
    }
    out
}

/// Extracts upcoming `(date_label, summary)` entries from an iCalendar (`.ics`) payload.
pub fn parse_ical_events(ics: &str, max_items: usize) -> Vec<(String, String)> {
    let mut events: Vec<(String, String, String)> = Vec::new();
    let mut in_event = false;
    let mut summary = String::new();
    let mut dtstart = String::new();

    for raw_line in ics.lines() {
        let line = raw_line.trim();
        if line == "BEGIN:VEVENT" {
            in_event = true;
            summary.clear();
            dtstart.clear();
        } else if line == "END:VEVENT" && in_event {
            if !summary.is_empty() {
                let date_label = format_ical_dt(&dtstart);
                events.push((dtstart.clone(), date_label, summary.clone()));
            }
            in_event = false;
        } else if in_event {
            if let Some(val) = line.strip_prefix("SUMMARY:") {
                summary = val.trim().replace("\\,", ",").replace("\\;", ";");
            } else if let Some(val) = line.strip_prefix("DTSTART:").or_else(|| {
                line.strip_prefix("DTSTART;")
                    .and_then(|s| s.split_once(':').map(|x| x.1))
            }) {
                dtstart = val.trim().to_string();
            }
        }
    }
    events.sort_by(|a, b| a.0.cmp(&b.0));
    events.truncate(max_items);
    events
        .into_iter()
        .map(|(_, label, sum)| (label, sum))
        .collect()
}

fn format_ical_dt(raw: &str) -> String {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 8 {
        let m = &digits[4..6];
        let d = &digits[6..8];
        if digits.len() >= 12 {
            return format!("{m}/{d} {}:{}", &digits[8..10], &digits[10..12]);
        }
        return format!("{m}/{d}");
    }
    "TBD".to_string()
}

fn default_scale() -> f32 {
    1.0
}
fn default_opacity() -> f32 {
    0.90
}
fn default_accent() -> String {
    "#38BDF8".to_string()
}
fn default_pomodoro_work() -> u32 {
    25
}
fn default_pomodoro_break() -> u32 {
    5
}
fn default_pomodoro_remaining() -> u32 {
    25 * 60
}
fn default_grid_size() -> i32 {
    16
}

/// Configuration for a single floating desktop widget overlay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopWidgetConfig {
    pub id: String,
    pub kind: DesktopWidgetKind,
    pub enabled: bool,
    pub x: i32,
    pub y: i32,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    pub locked: bool,
    pub use_24h: bool,
    pub analog_clock: bool,
    pub weather_city: String,
    #[serde(default = "default_accent")]
    pub accent_hex: String,
    #[serde(default = "default_true")]
    pub week_starts_monday: bool,
    #[serde(default)]
    pub visualizer_circular: bool,
    #[serde(default)]
    pub notes_text: String,
    #[serde(default)]
    pub todos: Vec<TodoItem>,
    #[serde(default = "default_pomodoro_work")]
    pub pomodoro_work_mins: u32,
    #[serde(default = "default_pomodoro_break")]
    pub pomodoro_break_mins: u32,
    #[serde(default)]
    pub pomodoro_running: bool,
    #[serde(default)]
    pub pomodoro_is_break: bool,
    #[serde(default = "default_pomodoro_remaining")]
    pub pomodoro_remaining_secs: u32,
    #[serde(default)]
    pub media_compact: bool,
    #[serde(default)]
    pub greeting_name: String,
    #[serde(default = "default_search_engine")]
    pub search_engine: String,
    #[serde(default = "default_stocks_symbols")]
    pub stocks_symbols: Vec<String>,
    #[serde(default)]
    pub stocks_show_percent: bool,
    #[serde(default)]
    pub custom_api_label: String,
    #[serde(default)]
    pub custom_api_url: String,
    #[serde(default = "default_custom_api_refresh")]
    pub custom_api_refresh_secs: u32,
    #[serde(default)]
    pub custom_api_fields: Vec<CustomApiField>,
    #[serde(default)]
    pub monitored_services: Vec<MonitoredService>,
    #[serde(default)]
    pub drive_filter: String,
    #[serde(default)]
    pub rss_feed_title: String,
    #[serde(default)]
    pub rss_feed_url: String,
    #[serde(default)]
    pub ical_url: String,
    #[serde(default = "default_habit_values")]
    pub habit_values: [u8; 3],
    #[serde(default = "default_habit_labels")]
    pub habit_labels: [String; 3],
    #[serde(default = "default_graph_metric")]
    pub graph_metric: String,
    /// Dynamic Island widget: expanded shows clock + date + media + CPU/RAM, compact shows time only.
    #[serde(default = "default_true")]
    pub island_expanded: bool,
    /// Drives & Network widget: display capacities in SI units (GB = 1e9) instead of IEC (GiB).
    #[serde(default)]
    pub disk_si_units: bool,
    /// Optional Eww-style corner radius override in pixels (0..=32).
    #[serde(default)]
    pub corner_radius: Option<f32>,
    /// Optional Eww-style border thickness override in pixels (0..=4).
    #[serde(default)]
    pub border_width: Option<f32>,
    /// Optional custom card background hex color (e.g. `"#1A1B26"`).
    #[serde(default)]
    pub bg_hex: Option<String>,
    /// Optional custom title override for the card header.
    #[serde(default)]
    pub custom_title: String,
}

impl Default for DesktopWidgetConfig {
    fn default() -> Self {
        Self::new(DesktopWidgetKind::Clock)
    }
}

impl DesktopWidgetConfig {
    pub fn new(kind: DesktopWidgetKind) -> Self {
        let (x, y) = kind.default_position();
        Self {
            id: kind.id().to_string(),
            kind,
            enabled: matches!(
                kind,
                DesktopWidgetKind::Clock | DesktopWidgetKind::SystemMonitor
            ),
            x,
            y,
            scale: 1.0,
            opacity: 0.90,
            locked: false,
            use_24h: false,
            analog_clock: false,
            weather_city: String::new(),
            accent_hex: "#38BDF8".to_string(),
            week_starts_monday: true,
            visualizer_circular: false,
            notes_text: String::new(),
            todos: vec![
                TodoItem {
                    text: "Review daily setup".to_string(),
                    done: false,
                },
                TodoItem {
                    text: "Stay focused".to_string(),
                    done: false,
                },
            ],
            pomodoro_work_mins: 25,
            pomodoro_break_mins: 5,
            pomodoro_running: false,
            pomodoro_is_break: false,
            pomodoro_remaining_secs: 25 * 60,
            media_compact: false,
            greeting_name: String::new(),
            search_engine: default_search_engine(),
            stocks_symbols: default_stocks_symbols(),
            stocks_show_percent: false,
            custom_api_label: "Custom API".to_string(),
            custom_api_url: String::new(),
            custom_api_refresh_secs: default_custom_api_refresh(),
            custom_api_fields: Vec::new(),
            monitored_services: vec![MonitoredService {
                name: "Cloudflare".to_string(),
                url: "https://1.1.1.1".to_string(),
            }],
            drive_filter: String::new(),
            rss_feed_title: "RSS Feed".to_string(),
            rss_feed_url: String::new(),
            ical_url: String::new(),
            habit_values: default_habit_values(),
            habit_labels: default_habit_labels(),
            graph_metric: default_graph_metric(),
            island_expanded: true,
            disk_si_units: false,
            corner_radius: None,
            border_width: None,
            bg_hex: None,
            custom_title: String::new(),
        }
    }
}

/// Persistent settings for all native floating desktop widget overlays.
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppShortcutEntry {
    pub id: String,
    pub name: String,
    pub target_path: String,
    #[serde(default)]
    pub custom_icon_path: Option<String>,
}

fn default_group_cols() -> u32 {
    4
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppGroupWidgetConfig {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    pub x: i32,
    pub y: i32,
    #[serde(default = "default_group_cols")]
    pub columns: u32,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    pub locked: bool,
    #[serde(default = "default_accent")]
    pub accent_hex: String,
    #[serde(default)]
    pub items: Vec<AppShortcutEntry>,
}

impl Default for AppGroupWidgetConfig {
    fn default() -> Self {
        Self {
            id: "group_apps".into(),
            title: "Apps".into(),
            enabled: false,
            x: 720,
            y: 60,
            columns: 4,
            scale: 1.0,
            opacity: 0.90,
            locked: false,
            accent_hex: "#38BDF8".into(),
            items: Vec::new(),
        }
    }
}

fn default_dock_icon_size() -> u32 {
    46
}
fn default_dock_opacity() -> f32 {
    0.88
}
fn default_top_bar_height() -> u32 {
    28
}
fn default_top_bar_opacity() -> f32 {
    0.85
}

pub fn default_mac_dock_items() -> Vec<AppShortcutEntry> {
    vec![
        AppShortcutEntry {
            id: "explorer".into(),
            name: "Finder (Explorer)".into(),
            target_path: r"C:\Windows\explorer.exe".into(),
            custom_icon_path: None,
        },
        AppShortcutEntry {
            id: "terminal".into(),
            name: "Terminal".into(),
            target_path: r"C:\Windows\System32\cmd.exe".into(),
            custom_icon_path: None,
        },
        AppShortcutEntry {
            id: "notepad".into(),
            name: "Notepad".into(),
            target_path: r"C:\Windows\System32\notepad.exe".into(),
            custom_icon_path: None,
        },
        AppShortcutEntry {
            id: "calc".into(),
            name: "Calculator".into(),
            target_path: r"C:\Windows\System32\calc.exe".into(),
            custom_icon_path: None,
        },
        AppShortcutEntry {
            id: "settings".into(),
            name: "Windows Settings".into(),
            target_path: "ms-settings:".into(),
            custom_icon_path: None,
        },
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MacDockPosition {
    #[default]
    Top,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MacDockConfig {
    pub enabled: bool,
    #[serde(default)]
    pub position: MacDockPosition,
    #[serde(default = "default_dock_icon_size")]
    pub icon_size: u32,
    #[serde(default = "default_dock_opacity")]
    pub opacity: f32,
    #[serde(default = "default_true")]
    pub magnification: bool,
    pub hide_windows_taskbar: bool,
    #[serde(default = "default_true")]
    pub restore_taskbar_on_exit: bool,
    #[serde(default = "default_mac_dock_items")]
    pub items: Vec<AppShortcutEntry>,
}

impl Default for MacDockConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            position: MacDockPosition::Top,
            icon_size: 46,
            opacity: 0.88,
            magnification: true,
            hide_windows_taskbar: false,
            restore_taskbar_on_exit: true,
            items: default_mac_dock_items(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MacTopBarConfig {
    pub enabled: bool,
    #[serde(default = "default_top_bar_height")]
    pub height: u32,
    #[serde(default = "default_top_bar_opacity")]
    pub opacity: f32,
    #[serde(default = "default_true")]
    pub show_cpu_ram: bool,
    #[serde(default = "default_true")]
    pub show_clock: bool,
    #[serde(default = "default_true")]
    pub show_battery: bool,
    /// Reserve the top screen strip via `SHAppBarMessage` so maximized windows do not overlap the bar.
    #[serde(default = "default_true")]
    pub reserve_work_area: bool,
}

impl Default for MacTopBarConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            height: 28,
            opacity: 0.85,
            show_cpu_ram: true,
            show_clock: true,
            show_battery: true,
            reserve_work_area: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WidgetOverlaySettings {
    pub widgets: Vec<DesktopWidgetConfig>,
    #[serde(default = "default_true")]
    pub auto_hide_clock_on_scene_clock: bool,
    #[serde(default)]
    pub theme_preset: WidgetThemePreset,
    #[serde(default)]
    pub light_mode: bool,
    #[serde(default = "default_true")]
    pub snap_to_grid: bool,
    #[serde(default = "default_grid_size")]
    pub grid_size: i32,
    #[serde(default)]
    pub app_groups: Vec<AppGroupWidgetConfig>,
    #[serde(default)]
    pub mac_dock: MacDockConfig,
    #[serde(default)]
    pub mac_top_bar: MacTopBarConfig,
    /// Widget rendering backend (`RustNative` = ultra-low RAM, `HtmlCss` = real HTML5/CSS3).
    #[serde(default)]
    pub render_engine: WidgetRenderEngine,
    /// Glass/material backdrop mode (`Off`, `Acrylic`, or `Mica`).
    #[serde(default)]
    pub backdrop: WidgetBackdrop,
    /// Automatically derive widget accents and Mica tint from the active wallpaper palette.
    #[serde(default)]
    pub auto_theme_from_wallpaper: bool,
}

impl Default for WidgetOverlaySettings {
    fn default() -> Self {
        Self {
            widgets: DesktopWidgetKind::ALL
                .into_iter()
                .map(DesktopWidgetConfig::new)
                .collect(),
            auto_hide_clock_on_scene_clock: true,
            theme_preset: WidgetThemePreset::FrostedGlass,
            light_mode: false,
            snap_to_grid: true,
            grid_size: 16,
            app_groups: Vec::new(),
            mac_dock: MacDockConfig::default(),
            mac_top_bar: MacTopBarConfig::default(),
            render_engine: WidgetRenderEngine::RustNative,
            backdrop: WidgetBackdrop::Acrylic,
            auto_theme_from_wallpaper: false,
        }
    }
}

impl WidgetOverlaySettings {
    /// Returns the persistent config path `%LOCALAPPDATA%\RustWallpaper\widgets_config.json`.
    pub fn config_path() -> PathBuf {
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        local_app_data
            .join("RustWallpaper")
            .join("widgets_config.json")
    }

    /// Loads settings from `%LOCALAPPDATA%\RustWallpaper\widgets_config.json`,
    /// falling back to defaults if missing or invalid.
    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(bytes) = fs::read(path) else {
            return Self::default();
        };
        let mut parsed: Self = serde_json::from_slice(&bytes).unwrap_or_default();
        parsed.ensure_all_kinds();
        parsed
    }

    /// Saves settings to `%LOCALAPPDATA%\RustWallpaper\widgets_config.json`.
    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&Self::config_path())
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_vec_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(path, json)
    }

    /// Resets all widget configs back to their defaults.
    pub fn reset_defaults(&mut self) {
        *self = Self::default();
    }

    /// Resets `(x, y)` positions of all widgets back to their default screen coordinates.
    pub fn reset_positions(&mut self) {
        for widget in &mut self.widgets {
            let (x, y) = widget.kind.default_position();
            widget.x = x;
            widget.y = y;
        }
    }

    pub fn ensure_all_kinds(&mut self) {
        for kind in DesktopWidgetKind::ALL {
            if !self.widgets.iter().any(|w| w.kind == kind) {
                self.widgets.push(DesktopWidgetConfig::new(kind));
            }
        }
    }

    pub fn get(&self, kind: DesktopWidgetKind) -> Option<&DesktopWidgetConfig> {
        self.widgets.iter().find(|w| w.kind == kind)
    }

    pub fn get_mut(&mut self, kind: DesktopWidgetKind) -> Option<&mut DesktopWidgetConfig> {
        self.widgets.iter_mut().find(|w| w.kind == kind)
    }
}

/// Metadata and source template for a built-in interactive HTML5 wallpaper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractiveWidget {
    pub id: String,
    pub title: String,
    pub description: String,
    pub category: String,
    pub badge: String,
    pub html_content: String,
}

/// Returns the catalog of built-in interactive HTML5/Canvas live wallpapers.
pub fn get_builtin_widgets() -> Vec<InteractiveWidget> {
    vec![
        InteractiveWidget {
            id: "widget-cyber-clock".to_string(),
            title: "Cyber Digital Clock & HUD".to_string(),
            description: "Futuristic glowing digital clock with live date, pulsing radar ring, and floating ambient dust particles.".to_string(),
            category: "Clock & HUD".to_string(),
            badge: "🕒 Live HUD".to_string(),
            html_content: CYBER_CLOCK_HTML.to_string(),
        },
        InteractiveWidget {
            id: "widget-matrix-rain".to_string(),
            title: "Matrix Digital Code Rain".to_string(),
            description: "Classic phosphorescent green falling matrix characters on deep OLED black. High performance 60FPS canvas.".to_string(),
            category: "Retro & Sci-Fi".to_string(),
            badge: "🟢 Matrix 60FPS".to_string(),
            html_content: MATRIX_RAIN_HTML.to_string(),
        },
        InteractiveWidget {
            id: "widget-starfield".to_string(),
            title: "3D Hyperspace Warp Starfield".to_string(),
            description: "Deep space warp simulation with 1,200 stars flying past the screen in full 3D perspective.".to_string(),
            category: "Space & Stars".to_string(),
            badge: "🌌 3D Warp".to_string(),
            html_content: STARFIELD_HTML.to_string(),
        },
        InteractiveWidget {
            id: "widget-audio-visualizer".to_string(),
            title: "Neon Wave Spectrum Visualizer".to_string(),
            description: "Pulsing audio frequency wavebars with cyan-to-magenta glowing gradients and ambient background waves.".to_string(),
            category: "Music & Beats".to_string(),
            badge: "🎵 Visualizer".to_string(),
            html_content: AUDIO_VISUALIZER_HTML.to_string(),
        },
        InteractiveWidget {
            id: "widget-pc-hud".to_string(),
            title: "PC Performance HUD".to_string(),
            description: "Live hardware telemetry dashboard showing CPU, RAM, GPU, Disk, Network, Uptime, Battery, and Weather via local daemon API.".to_string(),
            category: "System & Telemetry".to_string(),
            badge: "⚡ Live HUD".to_string(),
            html_content: PC_PERFORMANCE_HUD_HTML.to_string(),
        },
    ]
}

/// Ensures the interactive widget HTML file exists on disk in LocalAppData and returns its canonical path.
pub fn ensure_widget_file(widget: &InteractiveWidget) -> std::io::Result<PathBuf> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\RustWallpaper"));

    let dir = local_app_data.join("RustWallpaper").join("widgets");
    fs::create_dir_all(&dir)?;

    let path = dir.join(format!("{}.html", widget.id));
    fs::write(&path, &widget.html_content)?;
    Ok(path)
}

const CYBER_CLOCK_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Cyber Clock HUD</title>
<style>
  * { margin: 0; padding: 0; box-sizing: border-box; }
  body {
    background: radial-gradient(circle at 50% 50%, #0d1117 0%, #05070a 100%);
    color: #e2e8f0;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, "Helvetica Neue", sans-serif;
    height: 100vh;
    overflow: hidden;
    display: flex;
    align-items: center;
    justify-content: center;
    user-select: none;
  }
  #particles { position: absolute; top: 0; left: 0; width: 100%; height: 100%; pointer-events: none; }
  .hud-container {
    position: relative;
    z-index: 10;
    text-align: center;
    background: rgba(15, 23, 42, 0.45);
    border: 1px solid rgba(56, 189, 248, 0.2);
    border-radius: 24px;
    padding: 48px 64px;
    backdrop-filter: blur(16px);
    box-shadow: 0 0 50px rgba(14, 165, 233, 0.15), inset 0 0 20px rgba(56, 189, 248, 0.05);
  }
  .tag {
    font-size: 13px;
    font-weight: 700;
    letter-spacing: 4px;
    text-transform: uppercase;
    color: #38bdf8;
    margin-bottom: 12px;
    opacity: 0.9;
  }
  .time {
    font-size: 88px;
    font-weight: 800;
    font-variant-numeric: tabular-nums;
    letter-spacing: 2px;
    color: #ffffff;
    text-shadow: 0 0 30px rgba(56, 189, 248, 0.6), 0 0 60px rgba(56, 189, 248, 0.2);
    line-height: 1;
    margin-bottom: 14px;
  }
  .seconds {
    font-size: 42px;
    color: #38bdf8;
    font-weight: 600;
  }
  .date {
    font-size: 18px;
    font-weight: 500;
    letter-spacing: 2px;
    color: #94a3b8;
    text-transform: uppercase;
  }
  .status-bar {
    margin-top: 24px;
    display: flex;
    justify-content: center;
    gap: 20px;
    font-size: 11px;
    letter-spacing: 1.5px;
    color: #64748b;
  }
  .status-item { display: flex; align-items: center; gap: 6px; }
  .pulse { width: 8px; height: 8px; border-radius: 50%; background: #10b981; box-shadow: 0 0 8px #10b981; animation: blink 2s infinite; }
  @keyframes blink { 0%, 100% { opacity: 1; } 50% { opacity: 0.3; } }
</style>
</head>
<body>
<canvas id="particles"></canvas>
<div class="hud-container">
  <div class="tag">SYSTEM MONITOR · LIVE DESKTOP</div>
  <div class="time"><span id="hours">00</span>:<span id="minutes">00</span><span class="seconds">:<span id="seconds">00</span></span></div>
  <div class="date" id="date">LOADING DATE…</div>
  <div class="status-bar">
    <div class="status-item"><span class="pulse"></span> LIVE ENGINE ACTIVE</div>
    <div class="status-item">GPU ACCELERATED</div>
    <div class="status-item">60 FPS</div>
  </div>
</div>
<script>
  function updateTime() {
    const now = new Date();
    const h = String(now.getHours()).padStart(2, '0');
    const m = String(now.getMinutes()).padStart(2, '0');
    const s = String(now.getSeconds()).padStart(2, '0');
    document.getElementById('hours').textContent = h;
    document.getElementById('minutes').textContent = m;
    document.getElementById('seconds').textContent = s;
    const options = { weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' };
    document.getElementById('date').textContent = now.toLocaleDateString(undefined, options);
  }
  setInterval(updateTime, 1000);
  updateTime();

  const canvas = document.getElementById('particles');
  const ctx = canvas.getContext('2d');
  let width, height;
  function resize() {
    width = canvas.width = window.innerWidth;
    height = canvas.height = window.innerHeight;
  }
  window.addEventListener('resize', resize);
  resize();

  const dots = [];
  for (let i = 0; i < 70; i++) {
    dots.push({
      x: Math.random() * width,
      y: Math.random() * height,
      vx: (Math.random() - 0.5) * 0.4,
      vy: (Math.random() - 0.5) * 0.4,
      r: Math.random() * 2 + 1,
      alpha: Math.random() * 0.5 + 0.2
    });
  }

  let rafId = null;
  function render() {
    if (document.hidden) {
      rafId = null;
      return;
    }
    ctx.clearRect(0, 0, width, height);
    for (let d of dots) {
      d.x += d.vx;
      d.y += d.vy;
      if (d.x < 0) d.x = width;
      if (d.x > width) d.x = 0;
      if (d.y < 0) d.y = height;
      if (d.y > height) d.y = 0;
      ctx.beginPath();
      ctx.arc(d.x, d.y, d.r, 0, Math.PI * 2);
      ctx.fillStyle = `rgba(56, 189, 248, ${d.alpha})`;
      ctx.fill();
    }
    rafId = requestAnimationFrame(render);
  }
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden && !rafId) {
      updateTime();
      rafId = requestAnimationFrame(render);
    }
  });
  render();
</script>
</body>
</html>"#;

const MATRIX_RAIN_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Matrix Digital Rain</title>
<style>
  * { margin: 0; padding: 0; }
  body { background: #000000; overflow: hidden; }
  canvas { display: block; position: absolute; top: 0; left: 0; }
</style>
</head>
<body>
<canvas id="matrix"></canvas>
<script>
  const canvas = document.getElementById('matrix');
  const ctx = canvas.getContext('2d');
  let width = canvas.width = window.innerWidth;
  let height = canvas.height = window.innerHeight;

  window.addEventListener('resize', () => {
    width = canvas.width = window.innerWidth;
    height = canvas.height = window.innerHeight;
  });

  const chars = 'アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヲン0123456789ABCDEF';
  const fontSize = 16;
  let columns = Math.floor(width / fontSize);
  let drops = Array(columns).fill(1);

  function draw() {
    if (document.hidden) return;
    ctx.fillStyle = 'rgba(0, 0, 0, 0.05)';
    ctx.fillRect(0, 0, width, height);

    ctx.font = fontSize + 'px monospace';

    for (let i = 0; i < drops.length; i++) {
      const text = chars.charAt(Math.floor(Math.random() * chars.length));
      const x = i * fontSize;
      const y = drops[i] * fontSize;

      ctx.fillStyle = '#ffffff';
      ctx.fillText(text, x, y);

      ctx.fillStyle = '#00ff66';
      ctx.fillText(text, x, y - fontSize);

      if (y > height && Math.random() > 0.975) {
        drops[i] = 0;
      }
      drops[i]++;
    }
  }

  let timerId = setInterval(draw, 33);
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      if (timerId !== null) {
        clearInterval(timerId);
        timerId = null;
      }
    } else if (timerId === null) {
      timerId = setInterval(draw, 33);
    }
  });
</script>
</body>
</html>"#;

const STARFIELD_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>3D Hyperspace Warp Starfield</title>
<style>
  * { margin: 0; padding: 0; }
  body { background: #020205; overflow: hidden; }
  canvas { display: block; position: absolute; top: 0; left: 0; }
</style>
</head>
<body>
<canvas id="stars"></canvas>
<script>
  const canvas = document.getElementById('stars');
  const ctx = canvas.getContext('2d');
  let width = canvas.width = window.innerWidth;
  let height = canvas.height = window.innerHeight;

  window.addEventListener('resize', () => {
    width = canvas.width = window.innerWidth;
    height = canvas.height = window.innerHeight;
  });

  const numStars = 1000;
  const stars = [];
  for (let i = 0; i < numStars; i++) {
    stars.push({
      x: (Math.random() - 0.5) * 2000,
      y: (Math.random() - 0.5) * 2000,
      z: Math.random() * 1000,
      pz: 1000
    });
  }

  const speed = 6;
  let starRafId = null;
  function update() {
    if (document.hidden) {
      starRafId = null;
      return;
    }
    ctx.fillStyle = 'rgba(2, 2, 5, 0.35)';
    ctx.fillRect(0, 0, width, height);

    const cx = width / 2;
    const cy = height / 2;

    for (let s of stars) {
      s.pz = s.z;
      s.z -= speed;
      if (s.z <= 0) {
        s.z = 1000;
        s.pz = 1000;
        s.x = (Math.random() - 0.5) * 2000;
        s.y = (Math.random() - 0.5) * 2000;
      }

      const k = 250 / s.z;
      const px = s.x * k + cx;
      const py = s.y * k + cy;

      const pk = 250 / s.pz;
      const ppx = s.x * pk + cx;
      const ppy = s.y * pk + cy;

      const size = Math.max(0.5, (1 - s.z / 1000) * 3);
      const alpha = Math.min(1, (1 - s.z / 1000) * 1.5);

      ctx.beginPath();
      ctx.moveTo(ppx, ppy);
      ctx.lineTo(px, py);
      ctx.strokeStyle = `rgba(180, 220, 255, ${alpha})`;
      ctx.lineWidth = size;
      ctx.stroke();
    }
    starRafId = requestAnimationFrame(update);
  }
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden && !starRafId) {
      starRafId = requestAnimationFrame(update);
    }
  });
  update();
</script>
</body>
</html>"#;

const AUDIO_VISUALIZER_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Neon Spectrum Wave Visualizer</title>
<style>
  * { margin: 0; padding: 0; }
  body { background: radial-gradient(circle at 50% 60%, #110d1e 0%, #06040a 100%); overflow: hidden; }
  canvas { display: block; position: absolute; top: 0; left: 0; }
</style>
</head>
<body>
<canvas id="viz"></canvas>
<script>
  const canvas = document.getElementById('viz');
  const ctx = canvas.getContext('2d');
  let width = canvas.width = window.innerWidth;
  let height = canvas.height = window.innerHeight;

  window.addEventListener('resize', () => {
    width = canvas.width = window.innerWidth;
    height = canvas.height = window.innerHeight;
  });

  const bars = 64;
  let phase = 0;
  let audioData = null;
  let hasRealAudio = false;

  // Web Audio API & Loopback capture
  if (navigator.mediaDevices && navigator.mediaDevices.getUserMedia) {
    navigator.mediaDevices.getUserMedia({ audio: true }).then(stream => {
      const audioCtx = new (window.AudioContext || window.webkitAudioContext)();
      const source = audioCtx.createMediaStreamSource(stream);
      const analyser = audioCtx.createAnalyser();
      analyser.fftSize = 128;
      analyser.smoothingTimeConstant = 0.82;
      source.connect(analyser);
      audioData = new Uint8Array(analyser.frequencyBinCount);
      let sampleRafId = null;
      function sampleAudio() {
        if (document.hidden) {
          sampleRafId = null;
          return;
        }
        analyser.getByteFrequencyData(audioData);
        let sum = 0;
        for (let j = 0; j < audioData.length; j++) sum += audioData[j];
        hasRealAudio = (sum / audioData.length) > 2.0;
        sampleRafId = requestAnimationFrame(sampleAudio);
      }
      document.addEventListener('visibilitychange', () => {
        if (!document.hidden && !sampleRafId) {
          sampleRafId = requestAnimationFrame(sampleAudio);
        }
      });
      sampleAudio();
    }).catch(() => {
      // Graceful fallback to fluid organic harmonic synthesis
    });
  }

  let vizRafId = null;
  function render() {
    if (document.hidden) {
      vizRafId = null;
      return;
    }
    ctx.clearRect(0, 0, width, height);

    const barWidth = (width / bars) * 0.72;
    const spacing = (width / bars) * 0.28;
    const baseY = height * 0.75;
    phase += 0.035;

    for (let i = 0; i < bars; i++) {
      let amp = 0;
      if (hasRealAudio && audioData) {
        const binIndex = Math.floor((i / bars) * audioData.length);
        amp = (audioData[binIndex] || 0) / 255.0;
      } else {
        const freq1 = Math.sin(phase + i * 0.14) * 0.45;
        const freq2 = Math.cos(phase * 1.6 + i * 0.28) * 0.35;
        const freq3 = Math.sin(phase * 0.7 - i * 0.08) * 0.2;
        amp = Math.abs(freq1 + freq2 + freq3);
      }

      const h = Math.max(10, amp * (height * 0.52));
      const x = i * (barWidth + spacing) + spacing / 2;
      const y = baseY - h;

      const grad = ctx.createLinearGradient(0, y, 0, baseY);
      grad.addColorStop(0, '#06b6d4');
      grad.addColorStop(0.5, '#8b5cf6');
      grad.addColorStop(1, '#ec4899');

      ctx.fillStyle = grad;
      ctx.shadowColor = '#8b5cf6';
      ctx.shadowBlur = 16;

      ctx.beginPath();
      ctx.roundRect(x, y, barWidth, h, [4, 4, 0, 0]);
      ctx.fill();

      // Mirror reflection below
      const refGrad = ctx.createLinearGradient(0, baseY, 0, baseY + h * 0.32);
      refGrad.addColorStop(0, 'rgba(139, 92, 246, 0.3)');
      refGrad.addColorStop(1, 'rgba(139, 92, 246, 0)');
      ctx.fillStyle = refGrad;
      ctx.shadowBlur = 0;
      ctx.fillRect(x, baseY + 2, barWidth, h * 0.32);
    }

    vizRafId = requestAnimationFrame(render);
  }
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden && !vizRafId) {
      vizRafId = requestAnimationFrame(render);
    }
  });
  render();
</script>
</body>
</html>"#;

const PC_PERFORMANCE_HUD_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>PC Performance HUD</title>
<style>
  * { margin: 0; padding: 0; box-sizing: border-box; }
  body {
    background: radial-gradient(circle at 20% 20%, #0f172a 0%, #05070d 65%, #020308 100%);
    color: #e2e8f0;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    min-height: 100vh;
    overflow: hidden;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 32px;
    user-select: none;
  }
  .shell {
    width: min(920px, 94vw);
    background: rgba(15, 23, 42, 0.58);
    border: 1px solid rgba(56, 189, 248, 0.22);
    border-radius: 22px;
    padding: 28px 32px;
    backdrop-filter: blur(18px);
    box-shadow: 0 24px 60px rgba(0, 0, 0, 0.55), inset 0 0 24px rgba(56, 189, 248, 0.06);
  }
  .header {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    margin-bottom: 22px;
    border-bottom: 1px solid rgba(148, 163, 184, 0.14);
    padding-bottom: 14px;
  }
  .title { font-size: 13px; font-weight: 700; letter-spacing: 3px; text-transform: uppercase; color: #38bdf8; }
  .clock { font-size: 28px; font-weight: 700; font-variant-numeric: tabular-nums; color: #f8fafc; }
  .grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 16px; }
  .card {
    background: rgba(2, 6, 23, 0.52);
    border: 1px solid rgba(148, 163, 184, 0.14);
    border-radius: 14px;
    padding: 16px;
  }
  .label { font-size: 11px; letter-spacing: 1.5px; text-transform: uppercase; color: #94a3b8; margin-bottom: 8px; }
  .value { font-size: 28px; font-weight: 700; font-variant-numeric: tabular-nums; color: #f8fafc; }
  .sub { font-size: 12px; color: #64748b; margin-top: 6px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .bar { height: 6px; border-radius: 999px; background: rgba(148, 163, 184, 0.16); margin-top: 10px; overflow: hidden; }
  .fill { height: 100%; border-radius: 999px; background: linear-gradient(90deg, #38bdf8, #818cf8); transition: width 0.35s ease; width: 0%; }
  .footer {
    margin-top: 18px;
    display: flex;
    justify-content: space-between;
    font-size: 12px;
    color: #94a3b8;
  }
  .dot { display: inline-block; width: 8px; height: 8px; border-radius: 50%; background: #10b981; margin-right: 6px; }
</style>
</head>
<body>
<div class="shell">
  <div class="header">
    <div>
      <div class="title">PC Performance HUD</div>
      <div class="sub" id="cpu-brand">Connecting to RustWallpaper telemetry…</div>
    </div>
    <div class="clock" id="hud-clock">--:--:--</div>
  </div>
  <div class="grid">
    <div class="card">
      <div class="label">CPU Load</div>
      <div class="value" id="cpu-val">--%</div>
      <div class="bar"><div class="fill" id="cpu-bar"></div></div>
      <div class="sub" id="cpu-cores">-- cores</div>
    </div>
    <div class="card">
      <div class="label">Memory</div>
      <div class="value" id="ram-val">--%</div>
      <div class="bar"><div class="fill" id="ram-bar"></div></div>
      <div class="sub" id="ram-sub">-- / -- GB</div>
    </div>
    <div class="card">
      <div class="label">GPU / Disk</div>
      <div class="value" id="gpu-val">--%</div>
      <div class="bar"><div class="fill" id="gpu-bar"></div></div>
      <div class="sub" id="disk-sub">Disk --%</div>
    </div>
    <div class="card">
      <div class="label">Network</div>
      <div class="value" id="net-down">-- KB/s</div>
      <div class="sub" id="net-up">Up -- KB/s</div>
    </div>
    <div class="card">
      <div class="label">Uptime & Power</div>
      <div class="value" id="uptime-val">--</div>
      <div class="sub" id="battery-sub">AC Power</div>
    </div>
    <div class="card">
      <div class="label">Weather</div>
      <div class="value" id="weather-val">--°C</div>
      <div class="sub" id="weather-sub">Waiting for location…</div>
    </div>
  </div>
  <div class="footer">
    <div><span class="dot" id="status-dot"></span><span id="status-text">Polling http://127.0.0.1:24242/api/system-stats</span></div>
    <div>1000ms refresh</div>
  </div>
</div>
<script>
  function fmtUptime(secs) {
    const h = Math.floor(secs / 3600);
    const m = Math.floor((secs % 3600) / 60);
    return h + 'h ' + m + 'm';
  }
  function updateClock() {
    const d = new Date();
    document.getElementById('hud-clock').textContent = d.toLocaleTimeString([], { hour12: false });
  }
  async function pollStats() {
    try {
      const res = await fetch('http://127.0.0.1:24242/api/system-stats', { cache: 'no-store' });
      if (!res.ok) throw new Error('HTTP ' + res.status);
      const s = await res.json();
      document.getElementById('cpu-brand').textContent = s.cpu_brand || 'System CPU';
      document.getElementById('cpu-val').textContent = (s.cpu_usage_pct || 0).toFixed(1) + '%';
      document.getElementById('cpu-bar').style.width = Math.min(100, s.cpu_usage_pct || 0) + '%';
      document.getElementById('cpu-cores').textContent = (s.cpu_cores || 0) + ' logical cores';

      document.getElementById('ram-val').textContent = (s.ram_pct || 0).toFixed(1) + '%';
      document.getElementById('ram-bar').style.width = Math.min(100, s.ram_pct || 0) + '%';
      document.getElementById('ram-sub').textContent = (s.ram_used_gb || 0).toFixed(1) + ' / ' + (s.ram_total_gb || 0).toFixed(1) + ' GB';

      const gpuPct = typeof s.gpu_usage_pct === 'number' ? s.gpu_usage_pct : null;
      document.getElementById('gpu-val').textContent = gpuPct !== null ? gpuPct.toFixed(1) + '%' : 'N/A';
      document.getElementById('gpu-bar').style.width = (gpuPct !== null ? Math.min(100, gpuPct) : (s.disk_pct || 0)) + '%';
      document.getElementById('disk-sub').textContent = 'Disk ' + (s.disk_used_gb || 0).toFixed(0) + ' / ' + (s.disk_total_gb || 0).toFixed(0) + ' GB (' + (s.disk_pct || 0).toFixed(0) + '%)';

      document.getElementById('net-down').textContent = '↓ ' + (s.net_down_kbps || 0).toFixed(1) + ' KB/s';
      document.getElementById('net-up').textContent = '↑ ' + (s.net_up_kbps || 0).toFixed(1) + ' KB/s';
      document.getElementById('uptime-val').textContent = fmtUptime(s.uptime_secs || 0);
      document.getElementById('battery-sub').textContent = typeof s.battery_pct === 'number'
        ? ('Battery ' + s.battery_pct + '% · ' + (s.on_battery ? 'Discharging' : 'Plugged in'))
        : 'Desktop / AC Power';

      if (s.weather) {
        document.getElementById('weather-val').textContent = s.weather.temp_c.toFixed(1) + '°C';
        document.getElementById('weather-sub').textContent = s.weather.condition + ' · ' + s.weather.city;
      }
      document.getElementById('status-dot').style.background = '#10b981';
      document.getElementById('status-text').textContent = 'Connected to RustWallpaper Daemon';
    } catch (_) {
      document.getElementById('status-dot').style.background = '#f59e0b';
      document.getElementById('status-text').textContent = 'Waiting for daemon API on 127.0.0.1:24242';
    }
  }
  updateClock();
  pollStats();
  setInterval(updateClock, 1000);
  setInterval(pollStats, 1000);
</script>
</body>
</html>"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_overlay_settings_roundtrip() {
        let dir = std::env::temp_dir().join(format!("rw_widgets_test_{}", std::process::id()));
        let path = dir.join("widgets_config.json");
        let mut settings = WidgetOverlaySettings::default();
        if let Some(clock) = settings.get_mut(DesktopWidgetKind::Clock) {
            clock.enabled = true;
            clock.x = 123;
            clock.y = 456;
            clock.use_24h = true;
            clock.analog_clock = true;
        }
        settings.save_to(&path).expect("save");
        let loaded = WidgetOverlaySettings::load_from(&path);
        assert_eq!(settings, loaded);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_defaults_restores_four_widgets() {
        let mut settings = WidgetOverlaySettings::default();
        settings.widgets.clear();
        settings.reset_defaults();
        assert_eq!(settings.widgets.len(), DesktopWidgetKind::ALL.len());

        let clock = settings.get(DesktopWidgetKind::Clock).expect("clock");
        assert!(clock.enabled);
        assert_eq!((clock.x, clock.y), (40, 40));

        let sys_mon = settings
            .get(DesktopWidgetKind::SystemMonitor)
            .expect("system_monitor");
        assert!(sys_mon.enabled);
        assert_eq!((sys_mon.x, sys_mon.y), (40, 210));

        let weather = settings.get(DesktopWidgetKind::Weather).expect("weather");
        assert!(!weather.enabled);

        let uptime = settings
            .get(DesktopWidgetKind::UptimeBattery)
            .expect("uptime_battery");
        assert!(!uptime.enabled);
    }

    #[test]
    fn new_reference_widgets_are_backfilled_with_defaults() {
        let mut settings = WidgetOverlaySettings::default();
        settings.widgets.clear();
        // Simulate a legacy config that only knew about the original clock widget.
        settings
            .widgets
            .push(DesktopWidgetConfig::new(DesktopWidgetKind::Clock));
        settings.ensure_all_kinds();
        assert_eq!(settings.widgets.len(), DesktopWidgetKind::ALL.len());

        // Every kind id must be unique so config lookup and previews stay unambiguous.
        let mut ids: Vec<&str> = DesktopWidgetKind::ALL.iter().map(|k| k.id()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), DesktopWidgetKind::ALL.len());

        for kind in [
            DesktopWidgetKind::AudioDevices,
            DesktopWidgetKind::MicSlider,
            DesktopWidgetKind::KeyboardLayout,
            DesktopWidgetKind::DynamicIsland,
            DesktopWidgetKind::BrightnessSlider,
            DesktopWidgetKind::VirtualDesktop,
        ] {
            let w = settings.get(kind).expect("backfilled widget");
            assert!(!w.enabled, "{kind:?} should be opt-in");
            assert_eq!(w.id, kind.id());
        }

        let island = settings
            .get(DesktopWidgetKind::DynamicIsland)
            .expect("island");
        assert!(island.island_expanded);
        let drives = settings
            .get(DesktopWidgetKind::StorageNetwork)
            .expect("drives");
        assert!(!drives.disk_si_units);
        assert!(settings.mac_top_bar.reserve_work_area);

        // Legacy JSON without the new fields still loads with safe defaults.
        let legacy = r#"{"mac_top_bar":{"enabled":true,"height":30}}"#;
        let parsed: WidgetOverlaySettings = serde_json::from_str(legacy).expect("legacy json");
        assert!(parsed.mac_top_bar.reserve_work_area);
        assert_eq!(parsed.mac_top_bar.height, 30);
    }

    #[test]
    fn builtin_widgets_includes_pc_performance_hud() {
        let list = get_builtin_widgets();
        let hud = list.iter().find(|w| w.id == "widget-pc-hud");
        assert!(hud.is_some());
        assert!(hud.unwrap().html_content.contains("/api/system-stats"));
    }

    #[test]
    fn tier1_widget_helpers_work() {
        assert_eq!(greeting_for_hour(8, ""), "Good morning");
        assert_eq!(greeting_for_hour(14, "Hakim"), "Good afternoon, Hakim");
        assert_eq!(greeting_for_hour(19, "Ali"), "Good evening, Ali");
        assert_eq!(greeting_for_hour(23, ""), "Good night");

        assert_eq!(
            build_search_url("duckduckgo", "rust wallpaper"),
            "https://duckduckgo.com/?q=rust+wallpaper"
        );
        assert_eq!(
            build_search_url("https://example.com/?s={q}", "test 1"),
            "https://example.com/?s=test+1"
        );
        assert_eq!(
            build_search_url("google", "https://github.com"),
            "https://github.com"
        );

        let val = serde_json::json!({
            "data": {
                "items": [{ "price": 123.456, "count": 42, "ok": true }]
            }
        });
        assert_eq!(
            extract_json_path(&val, "data.items[0].price").as_deref(),
            Some("123.46")
        );
        assert_eq!(
            extract_json_path(&val, "data.items.0.count").as_deref(),
            Some("42")
        );
        assert_eq!(
            extract_json_path(&val, "data.items[0].ok").as_deref(),
            Some("true")
        );
        assert_eq!(extract_json_path(&val, "data.missing"), None);
        assert_eq!(
            extract_json_path(&val, "data.items[0].price | round").as_deref(),
            Some("123")
        );
        assert_eq!(
            extract_json_path(&val, "data.items[0].price | round(1)").as_deref(),
            Some("123.5")
        );
        let piped = serde_json::json!({"name": "  ok ", "ratio": 0.42, "neg": -7.25});
        assert_eq!(
            extract_json_path(&piped, "name | trim | upper").as_deref(),
            Some("OK")
        );
        assert_eq!(
            extract_json_path(&piped, "ratio | pct").as_deref(),
            Some("42%")
        );
        assert_eq!(
            extract_json_path(&piped, "neg | abs | round").as_deref(),
            Some("7")
        );

        let rss = r#"<rss><channel><title>Feed</title><item><title><![CDATA[Hello &amp; World]]></title></item><item><title>Second Post</title></item></channel></rss>"#;
        assert_eq!(
            parse_rss_titles(rss, 5),
            vec!["Hello & World".to_string(), "Second Post".to_string()]
        );

        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20261231T153000Z\nSUMMARY:New Year Sync\nEND:VEVENT\nBEGIN:VEVENT\nDTSTART;VALUE=DATE:20270101\nSUMMARY:Holiday\nEND:VEVENT\nEND:VCALENDAR";
        assert_eq!(
            parse_ical_events(ics, 5),
            vec![
                ("12/31 15:30".to_string(), "New Year Sync".to_string()),
                ("01/01".to_string(), "Holiday".to_string()),
            ]
        );
    }

    #[test]
    fn sparkline_history_windows_and_normalizes_dynamically() {
        let t0 = std::time::Instant::now();
        let mut s = SparklineHistory::new(std::time::Duration::from_secs(10), 4);
        s.push(10.0, t0);
        s.push(20.0, t0 + std::time::Duration::from_secs(2));
        s.push(30.0, t0 + std::time::Duration::from_secs(4));
        s.push(f64::NAN, t0 + std::time::Duration::from_secs(5));
        assert_eq!(s.len(), 3);
        let norm = s.normalized();
        assert!((norm[0] - 0.0).abs() < 1e-4);
        assert!((norm[1] - 0.5).abs() < 1e-4);
        assert!((norm[2] - 1.0).abs() < 1e-4);
        // Pushing past the 10s window evicts t0.
        s.push(40.0, t0 + std::time::Duration::from_secs(12));
        assert_eq!(s.len(), 3);
        assert_eq!(s.bounds(), (20.0, 40.0));
    }
}
