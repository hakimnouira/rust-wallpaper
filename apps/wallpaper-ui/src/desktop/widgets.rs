use super::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wallpaper_core::telemetry::{SystemStats, TelemetrySampler};
use wallpaper_core::widgets::{
    AppGroupWidgetConfig, AppShortcutEntry, DesktopWidgetKind, TodoItem, WidgetOverlaySettings,
    WidgetThemePreset,
};

fn format_pack_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        let kb = (bytes as f64 / 1024.0).max(if bytes > 0 { 1.0 } else { 0.0 });
        format!("{kb:.0} KB")
    }
}

fn parse_hex_rgb_u8(hex: &str) -> [u8; 3] {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() >= 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&clean[0..2], 16),
            u8::from_str_radix(&clean[2..4], 16),
            u8::from_str_radix(&clean[4..6], 16),
        ) {
            return [r, g, b];
        }
    }
    [56, 189, 248]
}

fn widget_category(kind: DesktopWidgetKind) -> &'static str {
    match kind {
        DesktopWidgetKind::SystemMonitor
        | DesktopWidgetKind::UptimeBattery
        | DesktopWidgetKind::StorageNetwork
        | DesktopWidgetKind::CircularRings
        | DesktopWidgetKind::LiveSparkline
        | DesktopWidgetKind::EwwDashboard
        | DesktopWidgetKind::TokyoSystray
        | DesktopWidgetKind::AxarvaSliders
        | DesktopWidgetKind::AdiArinBar
        | DesktopWidgetKind::TokyoDashboard
        | DesktopWidgetKind::AxarvaSidebar
        | DesktopWidgetKind::AdiNordDashboard
        | DesktopWidgetKind::DeskGlazeWorkbench
        | DesktopWidgetKind::TokyoRail
        | DesktopWidgetKind::AxarvaTopBar
        | DesktopWidgetKind::StudioGlass
        | DesktopWidgetKind::NoctaliaBar
        | DesktopWidgetKind::YasbIslands
        | DesktopWidgetKind::MaterialDash
        | DesktopWidgetKind::AtriumGlass
        | DesktopWidgetKind::ServiceMonitor => "system",
        DesktopWidgetKind::Clock
        | DesktopWidgetKind::DeskGlazeClock
        | DesktopWidgetKind::Greeting
        | DesktopWidgetKind::MiniCalendar
        | DesktopWidgetKind::CalendarEvents
        | DesktopWidgetKind::QuickNotes
        | DesktopWidgetKind::PomodoroTimer
        | DesktopWidgetKind::HabitRings
        | DesktopWidgetKind::TokyoTopBox
        | DesktopWidgetKind::AxarvaCenter
        | DesktopWidgetKind::QuickSearch => "time",
        DesktopWidgetKind::MediaPlayer
        | DesktopWidgetKind::AudioVisualizer
        | DesktopWidgetKind::AudioSlider
        | DesktopWidgetKind::AudioDevices
        | DesktopWidgetKind::MicSlider => "media",
        DesktopWidgetKind::DynamicIsland
        | DesktopWidgetKind::BrightnessSlider
        | DesktopWidgetKind::KeyboardLayout
        | DesktopWidgetKind::VirtualDesktop
        | DesktopWidgetKind::QuickActions
        | DesktopWidgetKind::AxarvaDock => "desktop",
        DesktopWidgetKind::Weather
        | DesktopWidgetKind::StocksTicker
        | DesktopWidgetKind::RssFeed
        | DesktopWidgetKind::CustomApi => "feeds",
    }
}

struct WidgetsTabState {
    sampler: TelemetrySampler,
    stats: SystemStats,
    last_sample: Instant,
    settings: WidgetOverlaySettings,
    new_todo_text: String,
    search_query: String,
    enabled_only: bool,
    desktop_shortcuts: Vec<wallpaper_windows::DesktopShortcutInfo>,
    shortcuts_loaded: bool,
    #[cfg(windows)]
    shortcuts_rx: Option<std::sync::mpsc::Receiver<Vec<wallpaper_windows::DesktopShortcutInfo>>>,
    imported_packs: Vec<wallpaper_core::ImportedIconPack>,
    packs_loaded: bool,
    packs_refresh_at: Option<Instant>,
    imported_widget_packs: Vec<wallpaper_core::widget_packs::ImportedWidgetPack>,
    widget_packs_loaded: bool,
    expanded_pack_id: Option<String>,
    pack_page: usize,
    selected_pack_icon: Option<wallpaper_core::ImportedIconEntry>,
    pack_preview_textures: HashMap<PathBuf, egui::TextureHandle>,
    pack_preview_failed: HashSet<PathBuf>,
    show_previews: bool,
    #[cfg(windows)]
    overlay_fonts: std::sync::Arc<wallpaper_windows::widget_overlay::OverlayFonts>,
    #[cfg(windows)]
    widget_previews: HashMap<DesktopWidgetKind, (u64, egui::TextureHandle)>,
    #[cfg(windows)]
    widget_preview_pending: HashSet<DesktopWidgetKind>,
    #[cfg(windows)]
    widget_preview_tx: Option<std::sync::mpsc::Sender<WidgetPreviewJob>>,
    #[cfg(windows)]
    widget_preview_rx: Option<
        std::sync::mpsc::Receiver<(
            DesktopWidgetKind,
            u64,
            wallpaper_windows::widget_overlay::PixelBuffer,
        )>,
    >,
    #[cfg(windows)]
    custom_widget_mtimes: HashMap<DesktopWidgetKind, u64>,
    #[cfg(windows)]
    custom_mtime_checked: Option<Instant>,
    #[cfg(windows)]
    scene_previews: HashMap<String, (u64, egui::TextureHandle)>,
    #[cfg(windows)]
    scene_stats: HashMap<String, wallpaper_windows::widget_overlay::SceneRenderStats>,
    #[cfg(windows)]
    scene_pending_key: u64,
    #[cfg(windows)]
    scene_rx: Option<
        std::sync::mpsc::Receiver<(
            String,
            u64,
            wallpaper_windows::widget_overlay::PixelBuffer,
            wallpaper_windows::widget_overlay::SceneRenderStats,
        )>,
    >,
    #[cfg(windows)]
    scene_loading: bool,
    scene_search: String,
    scene_tag: Option<String>,
    /// Scene shown in the large preview window.
    scene_focus: Option<String>,
    /// (scene name, daemon RAM before apply, when) for the measured RAM delta.
    scene_ram_probe: Option<(String, u64, Instant)>,
    /// Timestamp of the last local toggle/edit so stale snapshots do not revert it mid-IPC.
    last_local_edit: Option<Instant>,
    #[cfg(windows)]
    mac_top_bar_preview: Option<(u64, egui::TextureHandle)>,
    #[cfg(windows)]
    mac_dock_preview: Option<(u64, egui::TextureHandle)>,
    cached_audio_vol: (u8, bool),
    eww_editor_id: String,
    eww_editor_text: String,
    eww_editor_status: String,
}

impl WidgetsTabState {
    fn new() -> Self {
        let settings = WidgetOverlaySettings::load();
        let mut sampler = TelemetrySampler::new();
        if let Some(weather) = settings.get(DesktopWidgetKind::Weather) {
            if !weather.weather_city.trim().is_empty() {
                sampler.set_weather_city(Some(weather.weather_city.clone()));
            }
        }
        let stats = sampler.sample();
        Self {
            sampler,
            stats,
            last_sample: Instant::now(),
            settings,
            new_todo_text: String::new(),
            search_query: String::new(),
            enabled_only: false,
            desktop_shortcuts: Vec::new(),
            shortcuts_loaded: false,
            #[cfg(windows)]
            shortcuts_rx: None,
            imported_packs: Vec::new(),
            packs_loaded: false,
            packs_refresh_at: None,
            imported_widget_packs: Vec::new(),
            widget_packs_loaded: false,
            expanded_pack_id: None,
            pack_page: 0,
            selected_pack_icon: None,
            pack_preview_textures: HashMap::new(),
            pack_preview_failed: HashSet::new(),
            show_previews: true,
            #[cfg(windows)]
            overlay_fonts: std::sync::Arc::new(
                wallpaper_windows::widget_overlay::OverlayFonts::load_system(),
            ),
            #[cfg(windows)]
            widget_previews: HashMap::new(),
            #[cfg(windows)]
            widget_preview_pending: HashSet::new(),
            #[cfg(windows)]
            widget_preview_tx: None,
            #[cfg(windows)]
            widget_preview_rx: None,
            #[cfg(windows)]
            custom_widget_mtimes: HashMap::new(),
            #[cfg(windows)]
            custom_mtime_checked: None,
            #[cfg(windows)]
            scene_previews: HashMap::new(),
            #[cfg(windows)]
            scene_stats: HashMap::new(),
            #[cfg(windows)]
            scene_pending_key: 0,
            #[cfg(windows)]
            scene_rx: None,
            #[cfg(windows)]
            scene_loading: false,
            scene_search: String::new(),
            scene_tag: None,
            scene_focus: None,
            scene_ram_probe: None,
            last_local_edit: None,
            #[cfg(windows)]
            mac_top_bar_preview: None,
            #[cfg(windows)]
            mac_dock_preview: None,
            #[cfg(windows)]
            cached_audio_vol: wallpaper_windows::get_default_volume().unwrap_or((68, false)),
            #[cfg(not(windows))]
            cached_audio_vol: (68, false),
            eww_editor_id: "tokyo_dashboard".to_string(),
            eww_editor_text: wallpaper_core::eww_layout::load_eww_pack("tokyo_dashboard")
                .and_then(|p| serde_json::to_string_pretty(&p).ok())
                .unwrap_or_default(),
            eww_editor_status: String::new(),
        }
    }

    fn refresh_if_due(&mut self) {
        if self.last_sample.elapsed() >= Duration::from_secs(1) {
            self.stats = self.sampler.sample();
            #[cfg(windows)]
            if let Ok(v) = wallpaper_windows::get_default_volume() {
                self.cached_audio_vol = v;
                self.stats.volume_pct = Some(v.0);
                self.stats.volume_muted = Some(v.1);
            }
            self.last_sample = Instant::now();
        }
    }
}

fn tab_state() -> &'static Mutex<WidgetsTabState> {
    static STATE: OnceLock<Mutex<WidgetsTabState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(WidgetsTabState::new()))
}

pub(super) fn clear_icon_pack_preview_textures() {
    if let Ok(mut state) = tab_state().try_lock() {
        if !state.pack_preview_textures.is_empty() || !state.pack_preview_failed.is_empty() {
            state.pack_preview_textures.clear();
            state.pack_preview_failed.clear();
        }
    }
}

fn load_icon_preview_texture(ctx: &egui::Context, path: &Path) -> Option<egui::TextureHandle> {
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let thumb = if img.width() > 48 || img.height() > 48 {
        img.thumbnail(48, 48)
    } else {
        img
    };
    let rgba = thumb.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    let tex_name = format!("icon_pack_preview:{}", path.display());
    Some(ctx.load_texture(tex_name, color_image, egui::TextureOptions::LINEAR))
}

#[cfg(windows)]
fn pixel_buffer_to_color_image(
    buf: &wallpaper_windows::widget_overlay::PixelBuffer,
) -> egui::ColorImage {
    let mut rgba = Vec::with_capacity(buf.data.len());
    for px in buf.data.as_chunks::<4>().0 {
        // Premultiplied BGRA -> premultiplied RGBA
        rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    egui::ColorImage::from_rgba_premultiplied([buf.width as usize, buf.height as usize], &rgba)
}

/// Compact human size for RAM badges (`"640 KB"`, `"3.4 MB"`).
fn format_bytes_short(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// Cache key of a scene preview: wallpaper + monitor (doesn't churn every 60s).
fn scene_preview_key(wall_key: u64, id: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (wall_key, id).hash(&mut h);
    h.finish()
}

/// Kinds of the scene that are enabled right now, in scene order.
fn scene_enabled_kinds(
    settings: &wallpaper_core::WidgetOverlaySettings,
    scene: &wallpaper_core::scenes::ScenePreset,
) -> (usize, usize) {
    let total = scene.placements.len();
    let on = scene
        .placements
        .iter()
        .filter(|p| settings.get(p.kind).is_some_and(|w| w.enabled))
        .count();
    (on, total)
}

/// Primary monitor work area `(x, y, width, height)` in physical px (falls
/// back to the largest monitor, then to 0,0,1920x1080) - the canvas scenes are
/// laid out on. The work area excludes the taskbar so bottom-anchored scene
/// widgets are not hidden behind it.
#[cfg(windows)]
fn primary_work_area(snapshot: &Snapshot) -> (i32, i32, u32, u32) {
    let Some(m) = snapshot
        .monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| snapshot.monitors.iter().max_by_key(|m| m.width * m.height))
    else {
        return (0, 0, 1920, 1080);
    };
    if m.work_width >= 320 && m.work_height >= 240 {
        (m.work_x, m.work_y, m.work_width, m.work_height)
    } else {
        (m.x, m.y, m.width.max(640), m.height.max(360))
    }
}

/// Decoded wallpaper used behind scene previews, cached by source key as an `Arc`
/// (including negative hits so videos/missing files aren't reopened every frame!).
#[cfg(windows)]
fn scene_wallpaper_image(
    snapshot: &Snapshot,
) -> Option<(String, std::sync::Arc<image::DynamicImage>)> {
    use std::sync::Arc;
    type CachedWallpaper = (String, Option<Arc<image::DynamicImage>>);
    static CACHE: std::sync::Mutex<Option<CachedWallpaper>> = std::sync::Mutex::new(None);
    let source = snapshot
        .players
        .iter()
        .find_map(|p| p.source.as_deref())
        .map(|s| s.to_string())?;
    let key = snapshot
        .wallpapers
        .iter()
        .find(|w| w.metadata.source == source)
        .and_then(|w| w.metadata.thumbnail_path.clone())
        .filter(|p| Path::new(p).exists())
        .unwrap_or_else(|| source.clone());
    {
        let guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((k, img)) = guard.as_ref() {
            if *k == key {
                return img.as_ref().map(|a| (k.clone(), Arc::clone(a)));
            }
        }
    }
    // Never feed raw video files to `image::open` on the UI thread.
    let lower = key.to_ascii_lowercase();
    let is_image = [".png", ".jpg", ".jpeg", ".webp", ".bmp"]
        .iter()
        .any(|ext| lower.ends_with(ext));
    let loaded = if is_image {
        image::open(&key).ok().map(|img| {
            let scaled = if img.width() > 960 || img.height() > 540 {
                img.resize(960, 540, image::imageops::FilterType::Triangle)
            } else {
                img
            };
            Arc::new(scaled)
        })
    } else {
        None
    };
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((key.clone(), loaded.clone()));
    loaded.map(|a| (key, a))
}

/// Copies live telemetry and fills empty optional fields with tasteful sample values
/// so unconfigured/disabled widgets still show a realistic preview before being added.
#[cfg(windows)]
fn build_preview_stats(live: &SystemStats) -> SystemStats {
    let mut s = live.clone();
    if s.cpu_cores == 0 {
        s.cpu_usage_pct = 24.0;
        s.cpu_cores = 8;
        s.ram_used_gb = 9.4;
        s.ram_total_gb = 16.0;
        s.ram_pct = 58.8;
        s.gpu_usage_pct = Some(18.0);
        s.disk_used_gb = 210.0;
        s.disk_total_gb = 512.0;
        s.disk_pct = 41.0;
        s.net_down_kbps = 1420.0;
        s.net_up_kbps = 280.0;
        s.uptime_secs = 4 * 3600 + 22 * 60;
    }
    if s.battery_pct.is_none() {
        s.battery_pct = Some(84);
        s.on_battery = Some(true);
        s.battery_time_remaining_secs = Some(3 * 3600 + 18 * 60);
        s.battery_charge_rate_mw = Some(-11_400);
    }
    if s.weather.is_none() {
        s.weather = Some(wallpaper_core::telemetry::WeatherStats {
            temp_c: 21.5,
            condition: "Clear".to_string(),
            city: "London".to_string(),
            is_day: true,
        });
    }
    if s.media.is_none() {
        s.media = Some(wallpaper_core::telemetry::MediaNowPlaying {
            title: "Midnight City".to_string(),
            artist: "M83 · Hurry Up, We're Dreaming".to_string(),
            album: "Hurry Up, We're Dreaming".to_string(),
            is_playing: true,
            app_name: "Spotify".to_string(),
            position_secs: 92,
            duration_secs: 243,
            dominant_rgb: Some([56, 189, 248]),
        });
    }
    if s.audio_bars.is_empty() {
        s.audio_bars = vec![
            0.28, 0.52, 0.78, 0.64, 0.90, 0.72, 0.48, 0.85, 0.60, 0.42, 0.74, 0.56, 0.34, 0.62,
            0.40, 0.24,
        ];
    }
    if s.stocks.is_empty() {
        s.stocks = vec![
            wallpaper_core::telemetry::StockQuote {
                symbol: "AAPL".to_string(),
                price: Some(229.40),
                change_pct: Some(1.42),
            },
            wallpaper_core::telemetry::StockQuote {
                symbol: "NVDA".to_string(),
                price: Some(138.25),
                change_pct: Some(2.85),
            },
            wallpaper_core::telemetry::StockQuote {
                symbol: "BTC-USD".to_string(),
                price: Some(96420.0),
                change_pct: Some(-0.64),
            },
        ];
    }
    if s.custom_api_values.is_empty() {
        s.custom_api_label = "API".to_string();
        s.custom_api_values = vec![
            wallpaper_core::telemetry::CustomApiMetric {
                label: "Latency".to_string(),
                value: "18 ms".to_string(),
            },
            wallpaper_core::telemetry::CustomApiMetric {
                label: "Users".to_string(),
                value: "1,284".to_string(),
            },
        ];
    }
    if s.service_statuses.is_empty() {
        s.service_statuses = vec![
            wallpaper_core::telemetry::ServiceStatus {
                name: "API".to_string(),
                url: "https://example.com".to_string(),
                up: true,
                status_code: Some(200),
                latency_ms: 24,
            },
            wallpaper_core::telemetry::ServiceStatus {
                name: "CDN".to_string(),
                url: "https://cdn.example.com".to_string(),
                up: true,
                status_code: Some(200),
                latency_ms: 11,
            },
        ];
    }
    if s.rss_headlines.is_empty() {
        s.rss_headlines = vec![
            "Rust 1.84 released with faster builds".to_string(),
            "New lightweight GPU pacing updates".to_string(),
            "Open-source desktop widget patterns".to_string(),
        ];
    }
    if s.calendar_events.is_empty() {
        s.calendar_events = vec![
            ("10:00".to_string(), "Design sync".to_string()),
            ("14:30".to_string(), "Release review".to_string()),
            ("17:00".to_string(), "Ship v2.2 build".to_string()),
        ];
    }
    if s.active_window_title.trim().is_empty() {
        s.active_window_title = "RustWallpaper".to_string();
    }
    if s.keyboard_layout.is_none() {
        s.keyboard_layout = Some("en-US".to_string());
    }
    if s.cpu_history.len() < 4 {
        s.cpu_history = vec![
            18.0, 24.0, 21.0, 35.0, 42.0, 29.0, 31.0, 46.0, 38.0, 27.0, 33.0, 41.0, 36.0, 25.0,
        ];
    }
    if s.ram_history.len() < 4 {
        s.ram_history = vec![
            52.0, 53.0, 55.0, 54.0, 58.0, 60.0, 59.0, 62.0, 61.0, 58.0, 57.0, 59.0, 60.0, 59.0,
        ];
    }
    if s.net_down_history.len() < 4 {
        s.net_down_history = vec![
            120.0, 480.0, 320.0, 890.0, 1420.0, 640.0, 510.0, 1180.0, 760.0, 420.0, 950.0, 1310.0,
        ];
    }
    if s.volume_pct.is_none() {
        s.volume_pct = Some(68);
        s.volume_muted = Some(false);
    }
    if s.mic_volume_pct.is_none() {
        s.mic_volume_pct = Some(74);
        s.mic_muted = Some(false);
    }
    if s.audio_devices.is_empty() {
        s.audio_devices = vec![
            wallpaper_core::telemetry::AudioDeviceSnapshot {
                id: "preview-speakers".to_string(),
                name: "Speakers (Realtek High Definition Audio)".to_string(),
                is_playback: true,
                volume_pct: 68,
                is_muted: false,
                is_default: true,
            },
            wallpaper_core::telemetry::AudioDeviceSnapshot {
                id: "preview-headphones".to_string(),
                name: "Headphones (WH-1000XM5)".to_string(),
                is_playback: true,
                volume_pct: 42,
                is_muted: false,
                is_default: false,
            },
            wallpaper_core::telemetry::AudioDeviceSnapshot {
                id: "preview-hdmi".to_string(),
                name: "LG UltraGear (HDMI)".to_string(),
                is_playback: true,
                volume_pct: 55,
                is_muted: true,
                is_default: false,
            },
        ];
    }
    if s.brightness_pct.is_none() {
        s.brightness_pct = Some(72);
    }
    if s.virtual_desktop_index.is_none() {
        s.virtual_desktop_index = Some(1);
        s.virtual_desktop_count = Some(4);
    }
    s
}

#[cfg(windows)]
fn paint_preview_backdrop(
    ui: &mut egui::Ui,
    box_size: egui::Vec2,
    light_mode: bool,
    accent: egui::Color32,
) -> egui::Rect {
    let (rect, _resp) = ui.allocate_exact_size(box_size, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let (base, edge) = if light_mode {
        (
            egui::Color32::from_rgb(208, 222, 240),
            egui::Color32::from_rgba_unmultiplied(15, 23, 42, 34),
        )
    } else {
        (
            egui::Color32::from_rgb(16, 24, 39),
            egui::Color32::from_rgba_unmultiplied(148, 163, 184, 38),
        )
    };
    painter.rect_filled(rect, egui::Rounding::same(10.0), base);
    // Subtle clipped corner tint so transparent/glassmorphic widget styles stay legible.
    let glow_a = egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 26);
    let glow_b = if light_mode {
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 55)
    } else {
        egui::Color32::from_rgba_unmultiplied(56, 189, 248, 18)
    };
    painter.circle_filled(
        egui::pos2(
            rect.left() + rect.width() * 0.20,
            rect.top() + rect.height() * 0.30,
        ),
        rect.height() * 0.42,
        glow_a,
    );
    painter.circle_filled(
        egui::pos2(
            rect.right() - rect.width() * 0.18,
            rect.bottom() - rect.height() * 0.24,
        ),
        rect.height() * 0.38,
        glow_b,
    );
    painter.rect_stroke(
        rect,
        egui::Rounding::same(10.0),
        egui::Stroke::new(1.0_f32, edge),
    );
    rect
}

#[cfg(windows)]
fn hash_preview_key<T: std::hash::Hash>(
    extra: &T,
    preset: WidgetThemePreset,
    light_mode: bool,
    backdrop: wallpaper_core::WidgetBackdrop,
    auto_theme: bool,
    minute_bucket: i64,
    stats_bucket: u64,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    extra.hash(&mut h);
    (preset as u8).hash(&mut h);
    light_mode.hash(&mut h);
    (backdrop as u8).hash(&mut h);
    auto_theme.hash(&mut h);
    minute_bucket.hash(&mut h);
    stats_bucket.hash(&mut h);
    h.finish()
}

#[cfg(windows)]
struct WidgetPreviewJob {
    kind: DesktopWidgetKind,
    key: u64,
    cfg: wallpaper_core::widgets::DesktopWidgetConfig,
    stats: SystemStats,
    preset: WidgetThemePreset,
    light_mode: bool,
    backdrop: wallpaper_core::WidgetBackdrop,
    auto_theme: bool,
    eg_ctx: egui::Context,
}

#[cfg(windows)]
fn ensure_widget_preview_worker(
    state: &mut WidgetsTabState,
) -> std::sync::mpsc::Sender<WidgetPreviewJob> {
    if let Some(tx) = &state.widget_preview_tx {
        return tx.clone();
    }
    let (job_tx, job_rx) = std::sync::mpsc::channel::<WidgetPreviewJob>();
    let (res_tx, res_rx) = std::sync::mpsc::channel();
    let fonts = std::sync::Arc::clone(&state.overlay_fonts);
    std::thread::Builder::new()
        .name("widget-preview-worker".to_string())
        .spawn(move || {
            while let Ok(job) = job_rx.recv() {
                let wp_accent = if job.auto_theme {
                    Some([122, 162, 247])
                } else {
                    None
                };
                let buf = wallpaper_windows::widget_overlay::render_widget_buffer_studio(
                    &job.cfg,
                    &job.stats,
                    &fonts,
                    job.preset,
                    job.light_mode,
                    job.backdrop,
                    wp_accent,
                    job.auto_theme,
                    None,
                );
                if res_tx.send((job.kind, job.key, buf)).is_err() {
                    break;
                }
                job.eg_ctx.request_repaint();
            }
        })
        .ok();
    state.widget_preview_tx = Some(job_tx.clone());
    state.widget_preview_rx = Some(res_rx);
    job_tx
}

#[cfg(windows)]
fn refresh_custom_widget_mtimes(state: &mut WidgetsTabState) {
    if state
        .custom_mtime_checked
        .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
    {
        return;
    }
    state.custom_mtime_checked = Some(Instant::now());
    let dir = wallpaper_core::eww_layout::custom_widgets_dir();
    for kind in [
        DesktopWidgetKind::TokyoDashboard,
        DesktopWidgetKind::AxarvaSidebar,
        DesktopWidgetKind::AdiNordDashboard,
        DesktopWidgetKind::TokyoRail,
        DesktopWidgetKind::TokyoTopBox,
        DesktopWidgetKind::AxarvaTopBar,
        DesktopWidgetKind::AxarvaCenter,
        DesktopWidgetKind::AxarvaDock,
        DesktopWidgetKind::StudioGlass,
        DesktopWidgetKind::DeskGlazeClock,
        DesktopWidgetKind::DeskGlazeWorkbench,
        DesktopWidgetKind::NoctaliaBar,
        DesktopWidgetKind::MaterialDash,
        DesktopWidgetKind::AtriumGlass,
        DesktopWidgetKind::YasbIslands,
    ] {
        let mtime = std::fs::metadata(dir.join(format!("{}.json", kind.id())))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        state.custom_widget_mtimes.insert(kind, mtime);
    }
}

#[cfg(windows)]
struct WidgetPreviewCtx<'a> {
    eg_ctx: &'a egui::Context,
    stats: &'a SystemStats,
    preset: WidgetThemePreset,
    light_mode: bool,
    backdrop: wallpaper_core::WidgetBackdrop,
    auto_theme: bool,
    cache: &'a HashMap<DesktopWidgetKind, (u64, egui::TextureHandle)>,
    pending: &'a mut HashSet<DesktopWidgetKind>,
    mtimes: &'a HashMap<DesktopWidgetKind, u64>,
    tx: &'a std::sync::mpsc::Sender<WidgetPreviewJob>,
}

#[cfg(windows)]
fn draw_widget_preview_box(
    ui: &mut egui::Ui,
    widget: &wallpaper_core::widgets::DesktopWidgetConfig,
    pctx: &mut WidgetPreviewCtx<'_>,
) {
    let rgb = parse_hex_rgb_u8(&widget.accent_hex);
    let accent = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let box_w = ui.available_width().clamp(180.0, 268.0);
    let box_size = egui::vec2(box_w, 128.0);
    let rect = paint_preview_backdrop(ui, box_size, pctx.light_mode, accent);

    // Draw existing cached texture immediately (zero flicker, zero UI-thread stall).
    let cached = pctx.cache.get(&widget.kind);
    if let Some((_, tex)) = cached {
        let tex_sz = tex.size_vec2();
        let inner = rect.shrink(10.0);
        let fit = (inner.width() / tex_sz.x.max(1.0))
            .min(inner.height() / tex_sz.y.max(1.0))
            .min(1.0);
        let draw_sz = tex_sz * fit;
        let draw_rect = egui::Rect::from_center_size(inner.center(), draw_sz);
        ui.painter().image(
            tex.id(),
            draw_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    } else {
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Rendering…",
            egui::FontId::proportional(11.5),
            if pctx.light_mode {
                egui::Color32::from_rgb(71, 85, 105)
            } else {
                egui::Color32::from_rgb(148, 163, 184)
            },
        );
    }

    let (badge_text, badge_bg) = if widget.enabled {
        (
            "LIVE",
            egui::Color32::from_rgba_unmultiplied(34, 197, 94, 215),
        )
    } else {
        (
            "PREVIEW",
            egui::Color32::from_rgba_unmultiplied(15, 23, 42, 195),
        )
    };
    let badge_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 8.0, rect.top() + 7.0),
        egui::vec2(if widget.enabled { 36.0 } else { 54.0 }, 15.0),
    );
    ui.painter()
        .rect_filled(badge_rect, egui::Rounding::same(4.0), badge_bg);
    ui.painter().text(
        badge_rect.center(),
        egui::Align2::CENTER_CENTER,
        badge_text,
        egui::FontId::proportional(9.0),
        egui::Color32::WHITE,
    );

    // Only compute cache keys & queue background renders for visible cards.
    if !ui.is_rect_visible(rect) {
        return;
    }

    let mut preview_cfg = widget.clone();
    preview_cfg.enabled = true;
    preview_cfg.locked = false;
    preview_cfg.x = 0;
    preview_cfg.y = 0;
    preview_cfg.scale = 1.0;

    let cfg_bytes = serde_json::to_vec(&preview_cfg).unwrap_or_default();
    let minute_bucket = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        / 60;
    let stats_bucket = match widget.kind {
        DesktopWidgetKind::SystemMonitor => {
            ((pctx.stats.cpu_usage_pct as u64) << 16) | (pctx.stats.ram_pct as u64)
        }
        DesktopWidgetKind::UptimeBattery => {
            ((pctx.stats.uptime_secs / 60) << 8) | (pctx.stats.battery_pct.unwrap_or(0) as u64)
        }
        DesktopWidgetKind::StorageNetwork => {
            ((pctx.stats.net_down_kbps as u64) << 16) | (pctx.stats.disk_pct as u64)
        }
        DesktopWidgetKind::CircularRings => {
            ((pctx.stats.cpu_usage_pct as u64) << 24)
                | ((pctx.stats.ram_pct as u64) << 16)
                | ((pctx.stats.gpu_usage_pct.unwrap_or(0.0) as u64) << 8)
                | (pctx.stats.disk_pct as u64)
        }
        DesktopWidgetKind::LiveSparkline => {
            ((pctx.stats.cpu_usage_pct as u64) << 16) | (pctx.stats.ram_pct as u64)
        }
        DesktopWidgetKind::AudioSlider => {
            ((pctx.stats.volume_pct.unwrap_or(0) as u64) << 1)
                | u64::from(pctx.stats.volume_muted.unwrap_or(false))
        }
        other => pctx.mtimes.get(&other).copied().unwrap_or(0),
    };
    let key = hash_preview_key(
        &cfg_bytes,
        pctx.preset,
        pctx.light_mode,
        pctx.backdrop,
        pctx.auto_theme,
        minute_bucket,
        stats_bucket,
    );

    let needs_render = cached.is_none_or(|(cached_key, _)| *cached_key != key);
    if needs_render && pctx.pending.insert(widget.kind) {
        let _ = pctx.tx.send(WidgetPreviewJob {
            kind: widget.kind,
            key,
            cfg: preview_cfg,
            stats: pctx.stats.clone(),
            preset: pctx.preset,
            light_mode: pctx.light_mode,
            backdrop: pctx.backdrop,
            auto_theme: pctx.auto_theme,
            eg_ctx: pctx.eg_ctx.clone(),
        });
    }
}

impl DesktopApp {
    /// Applies a full desktop scene: enables exactly its widgets, resolved for
    /// this monitor, and remembers the daemon RAM baseline for a measured delta.
    #[cfg(windows)]
    fn apply_full_scene(
        &mut self,
        state: &mut WidgetsTabState,
        snapshot: &Snapshot,
        scene: &wallpaper_core::scenes::ScenePreset,
        mon: (i32, i32, u32, u32),
    ) {
        let placements =
            wallpaper_core::scenes::resolve_scene_in(scene, mon.0, mon.1, mon.2, mon.3);
        state.settings.theme_preset = scene.preset;
        state.settings.backdrop = scene.backdrop;
        state.settings.auto_theme_from_wallpaper = scene.auto_theme;
        state.settings.light_mode = scene.light_mode;
        for w in &mut state.settings.widgets {
            w.enabled = false;
        }
        for p in &placements {
            if let Some(w) = state.settings.widgets.iter_mut().find(|w| w.kind == p.kind) {
                w.enabled = true;
                w.locked = true;
                w.x = p.x;
                w.y = p.y;
                w.scale = p.scale;
                w.opacity = 0.96;
                w.accent_hex = scene.preset.default_accent_hex().to_string();
                w.bg_hex = None;
                w.corner_radius = None;
                w.border_width = None;
            }
        }
        let _ = state.settings.save();
        state.last_local_edit = Some(Instant::now());
        let msg = format!("Applied {} full scene.", scene.name);
        if snapshot.connected {
            self.send(Command::SetWidgetsConfig(state.settings.clone()), &msg);
        }
        self.notice = msg;
        state.scene_ram_probe = Some((
            scene.name.clone(),
            snapshot.daemon_ram_bytes,
            Instant::now(),
        ));
    }
    pub(super) fn render_widgets(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.ctx().request_repaint_after(Duration::from_secs(1));

        let Ok(mut state) = tab_state().lock() else {
            ui.label("Unable to lock widget telemetry state.");
            return;
        };
        if !snapshot.connected {
            state.refresh_if_due();
        } else {
            let local_edit_pending = state
                .last_local_edit
                .is_some_and(|t| t.elapsed() < Duration::from_millis(750));
            for remote in &snapshot.widgets_config.widgets {
                if let Some(local) = state
                    .settings
                    .widgets
                    .iter_mut()
                    .find(|w| w.kind == remote.kind)
                {
                    local.x = remote.x;
                    local.y = remote.y;
                    local.locked = remote.locked;
                    if !local_edit_pending {
                        local.enabled = remote.enabled;
                        local.scale = remote.scale;
                    }
                }
            }
            if !local_edit_pending {
                state.settings.auto_hide_clock_on_scene_clock =
                    snapshot.widgets_config.auto_hide_clock_on_scene_clock;
                state.settings.theme_preset = snapshot.widgets_config.theme_preset;
                state.settings.light_mode = snapshot.widgets_config.light_mode;
                state.settings.backdrop = snapshot.widgets_config.backdrop;
                state.settings.auto_theme_from_wallpaper =
                    snapshot.widgets_config.auto_theme_from_wallpaper;
                state.settings.snap_to_grid = snapshot.widgets_config.snap_to_grid;
            }
            for remote_grp in &snapshot.widgets_config.app_groups {
                if let Some(local_grp) = state
                    .settings
                    .app_groups
                    .iter_mut()
                    .find(|g| g.id == remote_grp.id)
                {
                    local_grp.x = remote_grp.x;
                    local_grp.y = remote_grp.y;
                }
            }
        }
        #[cfg(windows)]
        {
            if let Some(rx) = state.shortcuts_rx.as_ref() {
                if let Ok(list) = rx.try_recv() {
                    state.desktop_shortcuts = list;
                    state.shortcuts_rx = None;
                }
            }
            if !state.shortcuts_loaded {
                state.shortcuts_loaded = true;
                let (tx, rx) = std::sync::mpsc::channel();
                state.shortcuts_rx = Some(rx);
                let eg_ctx = ui.ctx().clone();
                std::thread::Builder::new()
                    .name("shortcuts-scan".to_string())
                    .spawn(move || {
                        let list = wallpaper_windows::scan_desktop_shortcuts();
                        let _ = tx.send(list);
                        eg_ctx.request_repaint();
                    })
                    .ok();
            }
            let mut ready_w = Vec::new();
            if let Some(rx) = state.widget_preview_rx.as_ref() {
                while let Ok(item) = rx.try_recv() {
                    ready_w.push(item);
                }
            }
            for (kind, key, buf) in ready_w {
                let tex = ui.ctx().load_texture(
                    format!("widget_preview:{kind:?}"),
                    pixel_buffer_to_color_image(&buf),
                    egui::TextureOptions::LINEAR,
                );
                state.widget_previews.insert(kind, (key, tex));
                state.widget_preview_pending.remove(&kind);
            }
            refresh_custom_widget_mtimes(&mut state);
            if !state.widget_preview_pending.is_empty() {
                ui.ctx().request_repaint_after(Duration::from_millis(80));
            }
        }
        #[cfg(not(windows))]
        if !state.shortcuts_loaded {
            state.shortcuts_loaded = true;
        }
        if !state.packs_loaded
            || state
                .packs_refresh_at
                .is_some_and(|at| Instant::now() >= at)
        {
            state.packs_loaded = true;
            state.packs_refresh_at = None;
            state.imported_packs = wallpaper_core::list_imported_icon_packs();
        }
        if !state.widget_packs_loaded {
            state.widget_packs_loaded = true;
            state.imported_widget_packs =
                wallpaper_core::widget_packs::list_imported_widget_packs();
        }

        let accent = accent_color(&self.theme);
        let stats = if snapshot.connected && snapshot.system_stats.cpu_cores > 0 {
            snapshot.system_stats.clone()
        } else {
            state.stats.clone()
        };

        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.heading(self.i18n.t("widgets.heading"));
                ui.small(
                    "Native pure-Rust desktop overlays inspired by Eww, Tokyo Night, Axarva, adi1090x, DeskGlaze, Way-Edges, Zebar, Noctalia, Atrium, Yasb & Caelestia.",
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Reset Positions").clicked() {
                    state.settings.reset_positions();
                    let _ = state.settings.save();
                    state.last_local_edit = Some(Instant::now());
                    if snapshot.connected {
                        self.send(
                            Command::SetWidgetsConfig(state.settings.clone()),
                            "Resetting widget overlay positions…",
                        );
                    }
                    self.notice = "Widget positions reset to defaults.".to_string();
                }
                if ui.button("Reset All Defaults").clicked() {
                    state.settings.reset_defaults();
                    state.sampler.set_weather_city(None);
                    let _ = state.settings.save();
                    state.last_local_edit = Some(Instant::now());
                    if snapshot.connected {
                        self.send(
                            Command::SetWidgetsConfig(state.settings.clone()),
                            "Resetting widget overlay settings…",
                        );
                    }
                    self.notice = "Widget settings reset to defaults.".to_string();
                }
                let all_locked = state.settings.widgets.iter().all(|w| w.locked);
                let lock_label = if all_locked {
                    "🔓 Unlock All"
                } else {
                    "🔒 Lock All"
                };
                if ui.button(lock_label).clicked() {
                    let target = !all_locked;
                    for w in &mut state.settings.widgets {
                        w.locked = target;
                    }
                    let _ = state.settings.save();
                    state.last_local_edit = Some(Instant::now());
                    if snapshot.connected {
                        self.send(
                            Command::SetWidgetsConfig(state.settings.clone()),
                            if target {
                                "Locking all desktop widgets…"
                            } else {
                                "Unlocking all desktop widgets…"
                            },
                        );
                    }
                    self.notice = if target {
                        "All desktop widgets locked.".to_string()
                    } else {
                        "All desktop widgets unlocked — drag them on your desktop to reposition."
                            .to_string()
                    };
                }
            });
        });
        // Scene gallery browser: search, tag chips, RAM badges, preview.
        // Gallery of composite previews (live wallpaper + every widget of the
        // scene resolved for this monitor) with search, tag filters, a large
        // preview window, static-RAM badges and a measured RAM delta on apply.
        let (mon_x, mon_y, mon_w, mon_h) = primary_work_area(snapshot);
        let wall = scene_wallpaper_image(snapshot);
        let preview_stats = build_preview_stats(&stats);
        let scenes = wallpaper_core::scenes::builtin_scenes();
        let wall_key: u64 = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            wall.as_ref().map(|(k, _)| k.as_str()).hash(&mut h);
            (mon_w, mon_h).hash(&mut h);
            h.finish()
        };
        // Drain any completed background scene previews without blocking the UI thread.
        let mut ready = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = state.scene_rx.as_ref() {
            loop {
                match rx.try_recv() {
                    Ok(item) => ready.push(item),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        for (id, key, buf, mem) in ready {
            let tex = ui.ctx().load_texture(
                format!("scene_preview:{id}"),
                pixel_buffer_to_color_image(&buf),
                egui::TextureOptions::LINEAR,
            );
            state.scene_previews.insert(id.clone(), (key, tex));
            state.scene_stats.insert(id, mem);
        }
        if disconnected {
            state.scene_rx = None;
            state.scene_loading = false;
        }

        // Kick off a background worker whenever wallpaper/monitor changes and previews are stale.
        let missing_scenes: Vec<wallpaper_core::scenes::ScenePreset> = scenes
            .iter()
            .filter(|sc| {
                let key = scene_preview_key(wall_key, &sc.id);
                state
                    .scene_previews
                    .get(&sc.id)
                    .is_none_or(|(k, _)| *k != key)
            })
            .cloned()
            .collect();
        if !missing_scenes.is_empty()
            && (!state.scene_loading || state.scene_pending_key != wall_key)
        {
            let (tx, rx) = std::sync::mpsc::channel();
            state.scene_rx = Some(rx);
            state.scene_loading = true;
            state.scene_pending_key = wall_key;
            let wall_arc = wall.as_ref().map(|(_, a)| std::sync::Arc::clone(a));
            let stats_bg = preview_stats.clone();
            let eg_ctx = ui.ctx().clone();
            let preview_w = 960u32;
            let preview_h =
                ((960.0 * mon_h as f32 / mon_w.max(1) as f32).round() as u32).clamp(360, 720);
            let fonts_shared = std::sync::Arc::clone(&state.overlay_fonts);
            std::thread::Builder::new()
                .name("scene-preview-worker".to_string())
                .spawn(move || {
                    let fonts = fonts_shared;
                    for sc in missing_scenes {
                        let key = scene_preview_key(wall_key, &sc.id);
                        let (buf, mut mem) =
                            wallpaper_windows::widget_overlay::render_scene_preview(
                                &sc,
                                (preview_w, preview_h),
                                &stats_bg,
                                &fonts,
                                wall_arc.as_deref(),
                                None,
                                480,
                            );
                        // Scale reported static widget/backdrop RAM back up to actual monitor size.
                        let area_ratio = ((mon_w as f64 * mon_h as f64)
                            / (preview_w as f64 * preview_h as f64))
                            .max(1.0);
                        mem.widget_bytes = (mem.widget_bytes as f64 * area_ratio).round() as u64;
                        mem.backdrop_bytes =
                            (mem.backdrop_bytes as f64 * area_ratio).round() as u64;
                        if tx.send((sc.id, key, buf, mem)).is_err() {
                            break;
                        }
                        eg_ctx.request_repaint();
                    }
                })
                .ok();
        }
        if state.scene_loading {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }
        let applied: Option<String> = scenes
            .iter()
            .find(|sc| {
                let (on, total) = scene_enabled_kinds(&state.settings, sc);
                on == total && total > 0
            })
            .map(|sc| sc.id.clone());

        // Measured RAM delta of the last apply (daemon working set before/after).
        if let Some((name, base, at)) = state.scene_ram_probe.clone() {
            if snapshot.connected
                && snapshot.daemon_ram_bytes > 0
                && at.elapsed() >= Duration::from_secs(3)
            {
                let after = snapshot.daemon_ram_bytes;
                state.scene_ram_probe = None;
                if base > 0 {
                    let delta = after as i64 - base as i64;
                    self.notice = format!(
                        "Applied {name}: daemon RAM {:.1} MB → {:.1} MB ({}{:.1} MB measured).",
                        base as f64 / 1048576.0,
                        after as f64 / 1048576.0,
                        if delta >= 0 { "+" } else { "" },
                        delta as f64 / 1048576.0
                    );
                }
            }
        }

        let mut tags: Vec<String> = scenes.iter().flat_map(|s| s.tags.clone()).collect();
        tags.sort();
        tags.dedup();
        let query = state.scene_search.trim().to_lowercase();
        let tag_filter = state.scene_tag.clone();
        let visible: Vec<usize> = scenes
            .iter()
            .enumerate()
            .filter(|(_, sc)| {
                let tag_ok = tag_filter.as_ref().is_none_or(|t| sc.tags.contains(t));
                let text_ok = query.is_empty()
                    || format!(
                        "{} {} {} {}",
                        sc.name,
                        sc.description,
                        sc.source,
                        sc.tags.join(" ")
                    )
                    .to_lowercase()
                    .contains(&query);
                tag_ok && text_ok
            })
            .map(|(i, _)| i)
            .collect();

        let mut apply_scene: Option<wallpaper_core::scenes::ScenePreset> = None;
        let mut cleared = false;
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
        let max_page_w = ui.available_width().max(240.0);
        ui.set_max_width(max_page_w);
        ui.group(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Scene Gallery").strong());
                ui.add(
                    egui::TextEdit::singleline(&mut state.scene_search)
                        .hint_text("Search scenes, tags or projects…")
                        .desired_width(240.0),
                );
                if ui.small_button("Clear All").on_hover_text("Hide all floating desktop widgets").clicked() {
                    cleared = true;
                }
                if let Some(name) = applied
                    .as_ref()
                    .and_then(|id| scenes.iter().find(|s| &s.id == id))
                    .map(|s| s.name.clone())
                {
                    ui.label(egui::RichText::new(format!("Active: {name}")).color(accent));
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui.selectable_label(tag_filter.is_none(), "All").clicked() {
                    state.scene_tag = None;
                }
                for t in &tags {
                    let sel = tag_filter.as_deref() == Some(t.as_str());
                    if ui.selectable_label(sel, t).clicked() {
                        state.scene_tag = if sel { None } else { Some(t.clone()) };
                    }
                }
                ui.small("· RAM = memory kept by the scene's widgets + blurred wallpaper");
            });
            ui.separator();
            let avail_w = ui.available_width().max(220.0);
            let gap = 10.0_f32;
            let cols = ((avail_w + gap) / 290.0).floor().clamp(1.0, 4.0) as usize;
            let card_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32 - 18.0)
                .clamp(180.0, 320.0);
            if visible.is_empty() {
                ui.label("No scenes match the search.");
            } else {
                for row in visible.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        for &i in row {
                            let sc = scenes[i].clone();
                            let tex_opt = state.scene_previews.get(&sc.id).map(|(_, t)| t.clone());
                            let mem = state.scene_stats.get(&sc.id).copied().unwrap_or_default();
                            let is_applied = applied.as_deref() == Some(sc.id.as_str());
                            egui::Frame::none()
                                .inner_margin(egui::Margin::same(8.0))
                                .rounding(egui::Rounding::same(10.0))
                                .stroke(egui::Stroke::new(
                                    if is_applied { 2.0_f32 } else { 1.0 },
                                    if is_applied {
                                        accent
                                    } else {
                                        egui::Color32::from_rgba_unmultiplied(148, 163, 184, 50)
                                    },
                                ))
                                .show(ui, |ui| {
                                    // Explicit vertical layout: `Frame::show` inside `horizontal_*`
                                    // otherwise inherits LeftToRight and stacks card text over images.
                                    ui.vertical(|ui| {
                                        ui.set_width(card_w);
                                        ui.set_max_width(card_w);
                                        let size =
                                            egui::vec2(card_w, (card_w * 9.0 / 16.0).round());
                                        if let Some(tex) = tex_opt {
                                            let resp = ui.add(
                                                egui::Image::new((tex.id(), size))
                                                    .rounding(8.0)
                                                    .sense(egui::Sense::click()),
                                            );
                                            resp.clone()
                                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                                            if resp.clicked() {
                                                state.scene_focus = Some(sc.id.clone());
                                            }
                                        } else {
                                            let (rect, _) =
                                                ui.allocate_exact_size(size, egui::Sense::hover());
                                            ui.painter().rect_filled(
                                                rect,
                                                8.0,
                                                egui::Color32::from_rgba_unmultiplied(
                                                    30, 34, 48, 180,
                                                ),
                                            );
                                            ui.painter().text(
                                                rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                "Rendering preview…",
                                                egui::FontId::proportional(12.0),
                                                egui::Color32::from_rgb(148, 163, 184),
                                            );
                                        }
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        egui::RichText::new(format!(
                                                            "≈ {}",
                                                            format_bytes_short(mem.total_bytes())
                                                        ))
                                                        .small()
                                                        .color(if self.theme.colors().2 {
                                                            egui::Color32::from_rgb(125, 211, 252)
                                                        } else {
                                                            egui::Color32::from_rgb(2, 132, 199)
                                                        }),
                                                    )
                                                    .on_hover_text(format!(
                                                        "Static RAM while on screen:\n{} widget layers ({} widgets)\n{} blurred wallpaper backdrops",
                                                        format_bytes_short(mem.widget_bytes),
                                                        mem.widgets,
                                                        format_bytes_short(mem.backdrop_bytes)
                                                    ));
                                                    ui.with_layout(
                                                        egui::Layout::left_to_right(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    egui::RichText::new(&sc.name)
                                                                        .strong(),
                                                                )
                                                                .truncate(),
                                                            )
                                                            .on_hover_text(&sc.name);
                                                        },
                                                    );
                                                },
                                            );
                                        });
                                        ui.small(if sc.source.is_empty() {
                                            sc.description.clone()
                                        } else {
                                            format!("via {}", sc.source)
                                        });
                                        ui.horizontal_wrapped(|ui| {
                                            for t in &sc.tags {
                                                ui.label(
                                                    egui::RichText::new(t).small().weak().italics(),
                                                );
                                            }
                                        });
                                        ui.add_space(2.0);
                                        ui.horizontal(|ui| {
                                            let label =
                                                if is_applied { "Applied" } else { "Apply scene" };
                                            if ui
                                                .add(egui::Button::new(label).fill(if is_applied {
                                                    accent.gamma_multiply(0.6)
                                                } else {
                                                    accent.gamma_multiply(0.35)
                                                }))
                                                .clicked()
                                            {
                                                apply_scene = Some(sc.clone());
                                            }
                                            if ui.button("Preview").clicked() {
                                                state.scene_focus = Some(sc.id.clone());
                                            }
                                        });
                                    });
                                });
                        }
                    });
                    ui.add_space(6.0);
                }
            }
        });

        // Large preview window.
        if let Some(id) = state.scene_focus.clone() {
            if let Some(sc) = scenes.iter().find(|s| s.id == id) {
                let mut open = true;
                let mem = state.scene_stats.get(&sc.id).copied().unwrap_or_default();
                let (on, total) = scene_enabled_kinds(&state.settings, sc);
                let mut do_apply = false;
                egui::Window::new(format!("{}  ·  scene preview", sc.name))
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(true)
                    .default_width(1000.0)
                    .show(ui.ctx(), |ui| {
                        if let Some((_, tex)) = state.scene_previews.get(&sc.id) {
                            let avail = ui.available_width().min(1100.0);
                            let h = avail * 9.0 / 16.0;
                            ui.add(
                                egui::Image::new((tex.id(), egui::vec2(avail, h))).rounding(8.0),
                            );
                        }
                        ui.add_space(6.0);
                        ui.label(&sc.description);
                        ui.horizontal_wrapped(|ui| {
                            if !sc.source.is_empty() {
                                ui.label(
                                    egui::RichText::new(format!("Inspired by {}", sc.source))
                                        .small()
                                        .weak(),
                                );
                            }
                            for t in &sc.tags {
                                ui.label(egui::RichText::new(t).small().weak().italics());
                            }
                        });
                        ui.label(format!(
                            "RAM: ≈ {} ({} widget layers, {} widgets, {} backdrop)",
                            format_bytes_short(mem.total_bytes()),
                            format_bytes_short(mem.widget_bytes),
                            mem.widgets,
                            format_bytes_short(mem.backdrop_bytes)
                        ));
                        ui.label(format!(
                            "Widgets: {on} of {total} enabled · monitor {}×{}",
                            mon_w, mon_h
                        ));
                        ui.add_space(4.0);
                        if ui.button("Apply this scene").clicked() {
                            do_apply = true;
                        }
                    });
                if do_apply {
                    apply_scene = Some(sc.clone());
                }
                if !open {
                    state.scene_focus = None;
                }
            } else {
                state.scene_focus = None;
            }
        }

        if let Some(scene) = apply_scene {
            self.apply_full_scene(&mut state, snapshot, &scene, (mon_x, mon_y, mon_w, mon_h));
        }
        if cleared {
            for w in &mut state.settings.widgets {
                w.enabled = false;
            }
            let _ = state.settings.save();
            state.last_local_edit = Some(Instant::now());
            if snapshot.connected {
                self.send(
                    Command::SetWidgetsConfig(state.settings.clone()),
                    "Cleared all desktop widgets.",
                );
            }
            self.notice = "Cleared all desktop widgets.".to_string();
        }
        // Two compact rows instead of one very long row, so the controls never
        // run past the window edge; the 7 style presets live in a dropdown.
        ui.vertical(|ui| {
            let mut global_changed = false;
            ui.horizontal_wrapped(|ui| {
                ui.label("Engine:");
                for eng in [
                    wallpaper_core::WidgetRenderEngine::RustNative,
                    wallpaper_core::WidgetRenderEngine::HtmlCss,
                ] {
                    if ui
                        .selectable_label(state.settings.render_engine == eng, eng.label())
                        .clicked()
                    {
                        state.settings.render_engine = eng;
                        global_changed = true;
                    }
                }
                ui.separator();
                egui::ComboBox::from_id_salt("widget_style_preset")
                    .selected_text(format!("Style: {}", state.settings.theme_preset.label()))
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        for preset in WidgetThemePreset::ALL {
                            if ui
                                .selectable_label(
                                    state.settings.theme_preset == preset,
                                    preset.label(),
                                )
                                .clicked()
                            {
                                state.settings.theme_preset = preset;
                                global_changed = true;
                            }
                        }
                    });
                if ui
                    .small_button("Apply Palette")
                    .on_hover_text(
                        "Set all widgets' accent colors to match the selected theme preset",
                    )
                    .clicked()
                {
                    let hex = state.settings.theme_preset.default_accent_hex().to_string();
                    for w in &mut state.settings.widgets {
                        w.accent_hex = hex.clone();
                        w.bg_hex = None;
                        w.corner_radius = None;
                        w.border_width = None;
                    }
                    global_changed = true;
                }
                ui.separator();
                ui.label("Backdrop:");
                for bd in wallpaper_core::WidgetBackdrop::ALL {
                    if ui
                        .selectable_label(state.settings.backdrop == bd, bd.label())
                        .clicked()
                    {
                        state.settings.backdrop = bd;
                        global_changed = true;
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                global_changed |= ui
                    .checkbox(&mut state.settings.auto_theme_from_wallpaper, "Auto-Theme")
                    .on_hover_text(
                        "Automatically harmonize widget accents & Mica tint with the active wallpaper palette",
                    )
                    .changed();
                global_changed |= ui
                    .checkbox(&mut state.settings.light_mode, "Light Mode")
                    .changed();
                global_changed |= ui
                    .checkbox(&mut state.settings.snap_to_grid, "Snap to Grid (16px)")
                    .changed();
                global_changed |= ui
                    .checkbox(
                        &mut state.settings.auto_hide_clock_on_scene_clock,
                        "Auto-hide Clock on Scene Clock",
                    )
                    .changed();
                ui.separator();
                let icons_btn_lbl = if snapshot.desktop_icons_hidden {
                    "👁 Show Desktop Icons"
                } else {
                    "🙈 Hide Desktop Icons"
                };
                if ui.button(icons_btn_lbl).clicked() {
                    let next = !snapshot.desktop_icons_hidden;
                    self.send(
                        Command::SetDesktopIconsHidden { hidden: next },
                        if next {
                            "Hiding desktop icons…"
                        } else {
                            "Showing desktop icons…"
                        },
                    );
                }
            });
            if global_changed {
                let _ = state.settings.save();
                state.last_local_edit = Some(Instant::now());
                if snapshot.connected {
                    self.send(
                        Command::SetWidgetsConfig(state.settings.clone()),
                        "Updating widget theme & layout…",
                    );
                }
            }
        });
        ui.add_space(10.0);

        // --- Live Telemetry Summary Cards ---
            ui.label(egui::RichText::new("Live System Telemetry").strong());
            ui.add_space(4.0);
            ui.columns(4, |cols| {
                ui_kit::stat_tile(
                    &mut cols[0],
                    "CPU",
                    &format!("{:.1}%", stats.cpu_usage_pct),
                    &format!("{} cores", stats.cpu_cores),
                    Some((stats.cpu_usage_pct / 100.0).clamp(0.0, 1.0)),
                    &self.theme,
                );
                ui_kit::stat_tile(
                    &mut cols[1],
                    "MEMORY",
                    &format!("{:.1}%", stats.ram_pct),
                    &format!("{:.1} / {:.1} GB", stats.ram_used_gb, stats.ram_total_gb),
                    Some((stats.ram_pct / 100.0).clamp(0.0, 1.0)),
                    &self.theme,
                );
                let gpu_text = stats
                    .gpu_usage_pct
                    .map(|g| format!("{:.1}%", g))
                    .unwrap_or_else(|| format!("{:.0}%", stats.disk_pct));
                let gpu_title = if stats.gpu_usage_pct.is_some() {
                    "GPU"
                } else {
                    "DISK"
                };
                let gpu_progress = stats
                    .gpu_usage_pct
                    .unwrap_or(stats.disk_pct)
                    .clamp(0.0, 100.0)
                    / 100.0;
                ui_kit::stat_tile(
                    &mut cols[2],
                    gpu_title,
                    &gpu_text,
                    &format!("Disk {:.0}% used", stats.disk_pct),
                    Some(gpu_progress),
                    &self.theme,
                );
                let power = match (stats.battery_pct, stats.on_battery) {
                    (Some(pct), Some(true)) => {
                        format!("↑ {:.0} KB/s · {}% Bat", stats.net_up_kbps, pct)
                    }
                    (Some(pct), _) => format!("↑ {:.0} KB/s · {}% AC", stats.net_up_kbps, pct),
                    _ => format!("↑ {:.0} KB/s · AC", stats.net_up_kbps),
                };
                ui_kit::stat_tile(
                    &mut cols[3],
                    "NETWORK & POWER",
                    &format!("↓ {:.0} KB/s", stats.net_down_kbps),
                    &power,
                    None,
                    &self.theme,
                );
            });

            if let Some(w) = &stats.weather {
                ui.add_space(4.0);
                ui.small(format!(
                    "Weather: {:.1}°C · {} · {}   |   Uptime: {}h {:02}m",
                    w.temp_c,
                    w.condition,
                    w.city,
                    stats.uptime_secs / 3600,
                    (stats.uptime_secs % 3600) / 60
                ));
            }

            ui.add_space(12.0);
            ui.separator();
            ui.add_space(8.0);

            // --- Floating Desktop Overlays ---
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Floating Desktop Overlays").strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.checkbox(&mut state.show_previews, "Show Previews");
                });
            });
            ui.small(
                "Preview each widget below before adding it. Drag any unlocked widget to move it, or drag its bottom-right grip / scroll wheel to resize it live on the desktop.",
            );
            ui.add_space(6.0);

            // --- Category filter & search bar ---
            let category_options: Vec<(String, String)> = vec![
                ("all".to_string(), "All".to_string()),
                ("eww".to_string(), "Eww".to_string()),
                ("system".to_string(), "System".to_string()),
                ("time".to_string(), "Time & Focus".to_string()),
                ("media".to_string(), "Media & Audio".to_string()),
                ("desktop".to_string(), "Desktop".to_string()),
                ("feeds".to_string(), "Feeds".to_string()),
            ];
            let picked_cat = ui_kit::filter_bar(
                ui,
                &category_options,
                &self.widgets_filter,
                &self.theme,
            );
            if let Some(id) = picked_cat {
                self.widgets_filter = if id == "all" { String::new() } else { id };
            }
            ui.add_space(4.0);
            let total_widgets = state.settings.widgets.len();
            let enabled_count = state.settings.widgets.iter().filter(|w| w.enabled).count();
            ui.horizontal_wrapped(|ui| {
                ui_kit::search_field(ui, &mut state.search_query, "Filter widgets…", &self.theme);
                ui.checkbox(&mut state.enabled_only, format!("Enabled only ({enabled_count})"));
            });
            let active_filter = self.widgets_filter.clone();
            let search_needle = state.search_query.trim().to_lowercase();
            let enabled_only = state.enabled_only;
            let matches_widget = |w: &wallpaper_core::widgets::DesktopWidgetConfig| -> bool {
                if active_filter == "eww" {
                    if !matches!(
                        w.kind,
                        DesktopWidgetKind::TokyoSystray
                            | DesktopWidgetKind::AxarvaSliders
                            | DesktopWidgetKind::AdiArinBar
                            | DesktopWidgetKind::TokyoDashboard
                            | DesktopWidgetKind::AxarvaSidebar
                            | DesktopWidgetKind::AdiNordDashboard
                            | DesktopWidgetKind::DeskGlazeClock
                            | DesktopWidgetKind::DeskGlazeWorkbench
                            | DesktopWidgetKind::EwwDashboard
                            | DesktopWidgetKind::CircularRings
                            | DesktopWidgetKind::LiveSparkline
                    ) {
                        return false;
                    }
                } else if !active_filter.is_empty() && widget_category(w.kind) != active_filter {
                    return false;
                }
                if enabled_only && !w.enabled {
                    return false;
                }
                if !search_needle.is_empty() {
                    let hay = format!("{} {}", w.kind.label(), w.kind.id()).to_lowercase();
                    if !hay.contains(&search_needle) {
                        return false;
                    }
                }
                true
            };
            let visible_widgets = state
                .settings
                .widgets
                .iter()
                .filter(|w| matches_widget(w))
                .count();
            if visible_widgets < total_widgets {
                ui.add_space(2.0);
                ui_kit::hint_text(
                    ui,
                    &format!("Showing {visible_widgets} of {total_widgets} widgets"),
                    &self.theme,
                );
            }
            ui.add_space(6.0);

            if visible_widgets == 0 {
                ui_kit::empty_state(
                    ui,
                    icons::Icon::Window,
                    "No matching widgets",
                    "Try a different category, search term, or disable 'Enabled only'.",
                    &self.theme,
                );
                ui.add_space(4.0);
                ui.vertical_centered(|ui| {
                    if ui.button("Reset filters").clicked() {
                        self.widgets_filter.clear();
                        state.search_query.clear();
                        state.enabled_only = false;
                    }
                });
                ui.add_space(8.0);
            }

            let mut changed = false;
            let mut city_changed: Option<String> = None;
            let mut new_todo_text = std::mem::take(&mut state.new_todo_text);
            let show_previews = state.show_previews;
            let theme_preset = state.settings.theme_preset;
            let light_mode = state.settings.light_mode;
            let backdrop = state.settings.backdrop;
            let auto_theme = state.settings.auto_theme_from_wallpaper;
            let html_mode =
                state.settings.render_engine == wallpaper_core::WidgetRenderEngine::HtmlCss;
            #[cfg(windows)]
            let preview_stats = build_preview_stats(&stats);
            #[cfg(windows)]
            let preview_tx = ensure_widget_preview_worker(&mut state);
            let ui_ctx = ui.ctx().clone();
            let WidgetsTabState {
                settings,
                cached_audio_vol,
                #[cfg(windows)]
                widget_previews,
                #[cfg(windows)]
                widget_preview_pending,
                #[cfg(windows)]
                custom_widget_mtimes,
                ..
            } = &mut *state;

            for widget in &mut settings.widgets {
                if !matches_widget(widget) {
                    continue;
                }
                card_frame(&self.theme).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        changed |= ui
                            .checkbox(
                                &mut widget.enabled,
                                egui::RichText::new(widget.kind.label()).strong(),
                            )
                            .changed();
                        if ui.small_button("↺ Reset").on_hover_text("Reset size, opacity, accent, style, and position").clicked() {
                            let (dx, dy) = widget.kind.default_position();
                            widget.x = dx;
                            widget.y = dy;
                            widget.scale = 1.0;
                            widget.opacity = 0.90;
                            widget.accent_hex = theme_preset.default_accent_hex().to_string();
                            widget.bg_hex = None;
                            widget.corner_radius = None;
                            widget.border_width = None;
                            widget.custom_title.clear();
                            changed = true;
                        }
                        changed |= ui
                            .checkbox(&mut widget.locked, "Lock")
                            .changed();
                        changed |= ui
                            .add(egui::DragValue::new(&mut widget.x).speed(2.0).prefix("X "))
                            .changed();
                        changed |= ui
                            .add(egui::DragValue::new(&mut widget.y).speed(2.0).prefix("Y "))
                            .changed();
                    });

                    ui.add_space(4.0);
                    #[cfg(windows)]
                    let show_side_preview = show_previews && ui.available_width() >= 680.0;
                    #[cfg(windows)]
                    if show_previews && !show_side_preview {
                        let mut pctx = WidgetPreviewCtx {
                            eg_ctx: &ui_ctx,
                            stats: &preview_stats,
                            preset: theme_preset,
                            light_mode,
                            backdrop,
                            auto_theme,
                            cache: widget_previews,
                            pending: widget_preview_pending,
                            mtimes: custom_widget_mtimes,
                            tx: &preview_tx,
                        };
                        draw_widget_preview_box(ui, widget, &mut pctx);
                        ui.add_space(6.0);
                    }
                    let (bw, bh) = wallpaper_windows::widget_base_dimensions(widget);
                    let cur_w = (bw * widget.scale.clamp(0.5, 2.5)).round() as u32;
                    let cur_h = (bh * widget.scale.clamp(0.5, 2.5)).round() as u32;
                    #[cfg(windows)]
                    let preview_widget = show_side_preview.then(|| widget.clone());
                    let mut render_card_body = |ui: &mut egui::Ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Size:");
                        changed |= ui
                            .add(egui::Slider::new(&mut widget.scale, 0.50..=2.50).step_by(0.05))
                            .changed();
                        for (lbl, preset_scale) in [("S", 0.75_f32), ("M", 1.0), ("L", 1.3), ("XL", 1.65)] {
                            if ui
                                .selectable_label((widget.scale - preset_scale).abs() < 0.03, lbl)
                                .clicked()
                            {
                                widget.scale = preset_scale;
                                changed = true;
                            }
                        }
                        ui.small(format!("{cur_w}×{cur_h} px"));
                        ui.add_space(8.0);
                        ui.label("Opacity:");
                        changed |= ui
                            .add(egui::Slider::new(&mut widget.opacity, 0.2..=1.0).step_by(0.05))
                            .changed();
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Accent:");
                        let mut rgb = parse_hex_rgb_u8(&widget.accent_hex);
                        if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() {
                            widget.accent_hex = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                            changed = true;
                        }
                        for (cname, hex) in [
                            ("Sky", "#38BDF8"),
                            ("Tokyo", "#7AA2F7"),
                            ("Violet", "#BB9AF7"),
                            ("Axarva", "#D35D6E"),
                            ("Adi", "#C04364"),
                            ("Mint", "#73DACA"),
                        ] {
                            if ui
                                .selectable_label(widget.accent_hex.eq_ignore_ascii_case(hex), cname)
                                .clicked()
                            {
                                widget.accent_hex = hex.to_string();
                                changed = true;
                            }
                        }
                    });
                    egui::CollapsingHeader::new("Customize Style (Eww Designer)")
                        .id_salt(("eww_style", widget.kind))
                        .default_open(false)
                        .show(ui, |ui| {
                            let mut rad = widget.corner_radius.unwrap_or(14.0);
                            let mut bw_val = widget.border_width.unwrap_or(1.5);
                            ui.horizontal_wrapped(|ui| {
                                ui.label("Radius:");
                                if ui
                                    .add(egui::Slider::new(&mut rad, 0.0..=32.0).suffix("px"))
                                    .changed()
                                {
                                    widget.corner_radius = Some(rad);
                                    changed = true;
                                }
                                ui.label("Border:");
                                if ui
                                    .add(egui::Slider::new(&mut bw_val, 0.0..=4.0).step_by(0.25).suffix("px"))
                                    .changed()
                                {
                                    widget.border_width = Some(bw_val);
                                    changed = true;
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label("BG:");
                                let cur_bg = widget.bg_hex.as_deref().unwrap_or("#1A1B26");
                                let mut bg_rgb = parse_hex_rgb_u8(cur_bg);
                                if egui::color_picker::color_edit_button_srgb(ui, &mut bg_rgb)
                                    .changed()
                                {
                                    widget.bg_hex = Some(format!(
                                        "#{:02X}{:02X}{:02X}",
                                        bg_rgb[0], bg_rgb[1], bg_rgb[2]
                                    ));
                                    changed = true;
                                }
                                for (bname, bhex) in [
                                    ("Tokyo", "#1A1B26"),
                                    ("Axarva", "#121212"),
                                    ("Adi Paper", "#F5EEE6"),
                                    ("OLED", "#05070B"),
                                    ("Slate", "#1E293B"),
                                ] {
                                    if ui
                                        .selectable_label(
                                            widget
                                                .bg_hex
                                                .as_deref()
                                                .is_some_and(|h| h.eq_ignore_ascii_case(bhex)),
                                            bname,
                                        )
                                        .clicked()
                                    {
                                        widget.bg_hex = Some(bhex.to_string());
                                        changed = true;
                                    }
                                }
                                if ui.small_button("Use Theme").clicked() {
                                    widget.bg_hex = None;
                                    widget.corner_radius = None;
                                    widget.border_width = None;
                                    changed = true;
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label("Title:");
                                let w = ui.available_width().min(180.0);
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.custom_title)
                                            .hint_text("Default title")
                                            .desired_width(w),
                                    )
                                    .changed();
                            });
                        });

                    match widget.kind {
                        DesktopWidgetKind::Clock => {
                            ui.horizontal(|ui| {
                                changed |=
                                    ui.checkbox(&mut widget.use_24h, "24-Hour Format").changed();
                                changed |= ui
                                    .checkbox(&mut widget.analog_clock, "Analog Clock")
                                    .changed();
                            });
                        }
                        DesktopWidgetKind::Weather => {
                            ui.horizontal(|ui| {
                                ui.label("Weather City (blank = auto IP):");
                                let resp = ui.text_edit_singleline(&mut widget.weather_city);
                                if resp.changed() {
                                    changed = true;
                                    city_changed = Some(widget.weather_city.clone());
                                }
                            });
                        }
                        DesktopWidgetKind::SystemMonitor | DesktopWidgetKind::UptimeBattery => {}
                        DesktopWidgetKind::StorageNetwork => {
                            ui.horizontal(|ui| {
                                ui.label("Drive Filter (blank = all, e.g. C:, D:):");
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.drive_filter)
                                            .desired_width(140.0),
                                    )
                                    .changed();
                            });
                            ui.horizontal(|ui| {
                                changed |= ui
                                    .checkbox(
                                        &mut widget.disk_si_units,
                                        "SI Units (1 GB = 10⁹ B; uncheck for IEC GiB)",
                                    )
                                    .changed();
                            });
                        }
                        DesktopWidgetKind::MediaPlayer => {
                            changed |= ui
                                .checkbox(
                                    &mut widget.media_compact,
                                    "Compact Dynamic Pill Mode (336×74)",
                                )
                                .changed();
                            ui.horizontal(|ui| {
                                ui.small("Transport:");
                                if ui.button("⏮ Prev").clicked() {
                                    self.send(
                                        Command::MediaControl {
                                            action: "prev".into(),
                                        },
                                        "Previous track",
                                    );
                                }
                                if ui.button("⏯ Play/Pause").clicked() {
                                    self.send(
                                        Command::MediaControl {
                                            action: "play_pause".into(),
                                        },
                                        "Toggled media playback",
                                    );
                                }
                                if ui.button("⏭ Next").clicked() {
                                    self.send(
                                        Command::MediaControl {
                                            action: "next".into(),
                                        },
                                        "Next track",
                                    );
                                }
                            });
                        }
                        DesktopWidgetKind::AudioVisualizer => {
                            changed |= ui
                                .checkbox(
                                    &mut widget.visualizer_circular,
                                    "Circular Radial Equalizer (uncheck for 24-Bar Spectrum)",
                                )
                                .changed();
                        }
                        DesktopWidgetKind::MiniCalendar => {
                            changed |= ui
                                .checkbox(&mut widget.week_starts_monday, "Week Starts on Monday")
                                .changed();
                        }
                        DesktopWidgetKind::QuickNotes => {
                            ui.label("Pinned Note:");
                            if ui
                                .add(
                                    egui::TextEdit::multiline(&mut widget.notes_text)
                                        .desired_rows(2)
                                        .desired_width(f32::INFINITY),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            ui.add_space(4.0);
                            let mut remove_idx: Option<usize> = None;
                            for (idx, todo) in widget.todos.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    changed |= ui.checkbox(&mut todo.done, &todo.text).changed();
                                    if ui.small_button("✕").clicked() {
                                        remove_idx = Some(idx);
                                    }
                                });
                            }
                            if let Some(idx) = remove_idx {
                                widget.todos.remove(idx);
                                changed = true;
                            }
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut new_todo_text)
                                        .hint_text("New to-do item…")
                                        .desired_width(180.0),
                                );
                                if ui.button("+ Add").clicked() && !new_todo_text.trim().is_empty()
                                {
                                    widget.todos.push(TodoItem {
                                        text: new_todo_text.trim().to_string(),
                                        done: false,
                                    });
                                    new_todo_text.clear();
                                    changed = true;
                                }
                            });
                        }
                        DesktopWidgetKind::PomodoroTimer => {
                            ui.horizontal(|ui| {
                                ui.label("Focus (m):");
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut widget.pomodoro_work_mins)
                                            .range(1..=120),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.label("Break (m):");
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut widget.pomodoro_break_mins)
                                            .range(1..=60),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                let tog_lbl = if widget.pomodoro_running {
                                    "⏸ Pause"
                                } else {
                                    "▶ Start"
                                };
                                if ui.button(tog_lbl).clicked() {
                                    widget.pomodoro_running = !widget.pomodoro_running;
                                    changed = true;
                                }
                                if ui.button("↺ Reset").clicked() {
                                    widget.pomodoro_running = false;
                                    widget.pomodoro_is_break = false;
                                    widget.pomodoro_remaining_secs =
                                        widget.pomodoro_work_mins.max(1) * 60;
                                    changed = true;
                                }
                            });
                        }
                        DesktopWidgetKind::Greeting => {
                            ui.horizontal(|ui| {
                                ui.label("Display Name (optional):");
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.greeting_name)
                                            .hint_text("e.g. Hakim")
                                            .desired_width(160.0),
                                    )
                                    .changed();
                            });
                        }
                        DesktopWidgetKind::QuickSearch => {
                            ui.horizontal_wrapped(|ui| {
                                ui.label("Search Engine:");
                                for (code, label) in [
                                    ("google", "Google"),
                                    ("duckduckgo", "DuckDuckGo"),
                                    ("bing", "Bing"),
                                    ("brave", "Brave"),
                                ] {
                                    if ui
                                        .selectable_label(
                                            widget.search_engine.eq_ignore_ascii_case(code),
                                            label,
                                        )
                                        .clicked()
                                    {
                                        widget.search_engine = code.to_string();
                                        changed = true;
                                    }
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("Custom URL ({q}):");
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.search_engine)
                                            .desired_width(220.0),
                                    )
                                    .changed();
                            });
                        }
                        DesktopWidgetKind::StocksTicker => {
                            let mut joined = widget.stocks_symbols.join(", ");
                            ui.horizontal(|ui| {
                                ui.label("Tickers (comma-sep):");
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut joined)
                                            .hint_text("AAPL, NVDA, BTC-USD")
                                            .desired_width(200.0),
                                    )
                                    .changed()
                                {
                                    widget.stocks_symbols = joined
                                        .split(',')
                                        .map(|s| s.trim().to_ascii_uppercase())
                                        .filter(|s| !s.is_empty())
                                        .take(6)
                                        .collect();
                                    changed = true;
                                }
                                changed |= ui
                                    .checkbox(&mut widget.stocks_show_percent, "Show % Change")
                                    .changed();
                            });
                        }
                        DesktopWidgetKind::CustomApi => {
                            ui.horizontal_wrapped(|ui| {
                                ui.small("Presets:");
                                if ui.small_button("GitHub Repo").clicked() {
                                    widget.custom_api_label = "GitHub Repo".to_string();
                                    widget.custom_api_url =
                                        "https://api.github.com/repos/hakimnouira/rust-wallpaper"
                                            .to_string();
                                    widget.custom_api_fields = vec![
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "Stars".into(),
                                            json_path: "stargazers_count".into(),
                                            suffix: String::new(),
                                        },
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "Forks".into(),
                                            json_path: "forks_count".into(),
                                            suffix: String::new(),
                                        },
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "Issues".into(),
                                            json_path: "open_issues_count".into(),
                                            suffix: String::new(),
                                        },
                                    ];
                                    changed = true;
                                }
                                if ui.small_button("Home Assistant").clicked() {
                                    widget.custom_api_label = "Home Assistant".to_string();
                                    widget.custom_api_url =
                                        "http://homeassistant.local:8123/api/states/sensor.temperature"
                                            .to_string();
                                    widget.custom_api_fields = vec![
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "Sensor".into(),
                                            json_path: "attributes.friendly_name".into(),
                                            suffix: String::new(),
                                        },
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "State".into(),
                                            json_path: "state".into(),
                                            suffix: String::new(),
                                        },
                                    ];
                                    changed = true;
                                }
                                if ui.small_button("Glances").clicked() {
                                    widget.custom_api_label = "Glances".to_string();
                                    widget.custom_api_url =
                                        "http://localhost:61208/api/4/quicklook".to_string();
                                    widget.custom_api_fields = vec![
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "CPU".into(),
                                            json_path: "cpu".into(),
                                            suffix: "%".into(),
                                        },
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "RAM".into(),
                                            json_path: "mem".into(),
                                            suffix: "%".into(),
                                        },
                                    ];
                                    changed = true;
                                }
                                if ui.small_button("qBittorrent").clicked() {
                                    widget.custom_api_label = "qBittorrent".to_string();
                                    widget.custom_api_url =
                                        "http://localhost:8080/api/v2/transfer/info".to_string();
                                    widget.custom_api_fields = vec![
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "DL B/s".into(),
                                            json_path: "dl_info_speed".into(),
                                            suffix: String::new(),
                                        },
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "UL B/s".into(),
                                            json_path: "up_info_speed".into(),
                                            suffix: String::new(),
                                        },
                                    ];
                                    changed = true;
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("Label:");
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.custom_api_label)
                                            .desired_width(120.0),
                                    )
                                    .changed();
                                ui.label("Refresh (s):");
                                changed |= ui
                                    .add(
                                        egui::DragValue::new(&mut widget.custom_api_refresh_secs)
                                            .range(5..=3600),
                                    )
                                    .changed();
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label("JSON URL:");
                                let w = ui.available_width().min(200.0);
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.custom_api_url)
                                            .hint_text("https://api.example.com/status.json")
                                            .desired_width(w),
                                    )
                                    .changed();
                            });
                            let mut remove_idx: Option<usize> = None;
                            for (idx, field) in widget.custom_api_fields.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::singleline(&mut field.label)
                                                .hint_text("Label")
                                                .desired_width(90.0),
                                        )
                                        .changed();
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::singleline(&mut field.json_path)
                                                .hint_text("data.items[0].value")
                                                .desired_width(150.0),
                                        )
                                        .changed();
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::singleline(&mut field.suffix)
                                                .hint_text("unit")
                                                .desired_width(48.0),
                                        )
                                        .changed();
                                    if ui.small_button("✕").clicked() {
                                        remove_idx = Some(idx);
                                    }
                                });
                            }
                            if let Some(idx) = remove_idx {
                                widget.custom_api_fields.remove(idx);
                                changed = true;
                            }
                            if widget.custom_api_fields.len() < 6
                                && ui.small_button("+ Add Field").clicked()
                            {
                                widget
                                    .custom_api_fields
                                    .push(wallpaper_core::widgets::CustomApiField {
                                        label: "Metric".to_string(),
                                        json_path: "value".to_string(),
                                        suffix: String::new(),
                                    });
                                changed = true;
                            }
                        }
                        DesktopWidgetKind::ServiceMonitor => {
                            let mut remove_idx: Option<usize> = None;
                            for (idx, svc) in widget.monitored_services.iter_mut().enumerate() {
                                ui.horizontal_wrapped(|ui| {
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::singleline(&mut svc.name)
                                                .hint_text("Name")
                                                .desired_width(92.0),
                                        )
                                        .changed();
                                    let w = (ui.available_width() - 28.0).clamp(80.0, 180.0);
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::singleline(&mut svc.url)
                                                .hint_text("https://example.com")
                                                .desired_width(w),
                                        )
                                        .changed();
                                    if ui.small_button("✕").clicked() {
                                        remove_idx = Some(idx);
                                    }
                                });
                            }
                            if let Some(idx) = remove_idx {
                                widget.monitored_services.remove(idx);
                                changed = true;
                            }
                            if widget.monitored_services.len() < 6
                                && ui.small_button("+ Add Service").clicked()
                            {
                                widget
                                    .monitored_services
                                    .push(wallpaper_core::widgets::MonitoredService {
                                        name: "Service".to_string(),
                                        url: "https://".to_string(),
                                    });
                                changed = true;
                            }
                        }
                        DesktopWidgetKind::RssFeed => {
                            ui.horizontal(|ui| {
                                ui.label("Title:");
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.rss_feed_title)
                                            .desired_width(100.0),
                                    )
                                    .changed();
                                ui.label("Feed URL:");
                                let w = ui.available_width().min(190.0);
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.rss_feed_url)
                                            .hint_text("https://news.ycombinator.com/rss")
                                            .desired_width(w),
                                    )
                                    .changed();
                            });
                        }
                        DesktopWidgetKind::CalendarEvents => {
                            ui.horizontal_wrapped(|ui| {
                                ui.label("iCal (.ics) URL:");
                                let w = ui.available_width().min(200.0);
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.ical_url)
                                            .hint_text("https://example.com/calendar.ics")
                                            .desired_width(w),
                                    )
                                    .changed();
                            });
                        }
                        DesktopWidgetKind::CircularRings => {
                            ui.small("Eww-style multi-metric circular rings (CPU, RAM, GPU, Disk).");
                        }
                        DesktopWidgetKind::LiveSparkline => {
                            ui.horizontal(|ui| {
                                ui.label("Metric:");
                                for (val, lbl) in [("cpu", "CPU"), ("ram", "RAM"), ("net", "Net ↓")] {
                                    if ui
                                        .selectable_label(
                                            widget.graph_metric.eq_ignore_ascii_case(val),
                                            lbl,
                                        )
                                        .clicked()
                                    {
                                        widget.graph_metric = val.to_string();
                                        changed = true;
                                    }
                                }
                            });
                        }
                        DesktopWidgetKind::HabitRings => {
                            ui.horizontal_wrapped(|ui| {
                                for i in 0..3 {
                                    let step = [10u8, 5, 20][i];
                                    let lbl = format!("{} {}%", widget.habit_labels[i], widget.habit_values[i]);
                                    if ui.small_button(format!("{lbl} +{step}")).clicked() {
                                        let cur = widget.habit_values[i];
                                        widget.habit_values[i] = if cur >= 100 {
                                            0
                                        } else {
                                            cur.saturating_add(step).min(100)
                                        };
                                        changed = true;
                                    }
                                }
                                if ui.small_button("↺ Reset").clicked() {
                                    widget.habit_values = [0, 0, 0];
                                    changed = true;
                                }
                            });
                        }
                        DesktopWidgetKind::AudioSlider => {
                            #[cfg(windows)]
                            ui.horizontal(|ui| {
                                let (cur_v, cur_m) = *cached_audio_vol;
                                let mut v = cur_v;
                                if ui.small_button(if cur_m { "Unmute" } else { "Mute" }).clicked()
                                    && wallpaper_windows::set_default_mute(!cur_m).is_ok()
                                {
                                    cached_audio_vol.1 = !cur_m;
                                }
                                if ui
                                    .add(egui::Slider::new(&mut v, 0..=100).suffix("%"))
                                    .changed()
                                    && wallpaper_windows::set_default_volume(v).is_ok()
                                {
                                    cached_audio_vol.0 = v;
                                }
                            });
                        }
                        DesktopWidgetKind::AudioDevices => {
                            ui.small("Click a row on the desktop overlay to make that playback device the default.");
                            ui.small("Shows each device's volume; muted devices are dimmed.");
                        }
                        DesktopWidgetKind::MicSlider => {
                            ui.small("Drag the slider or click the mic button on the desktop overlay to mute/unmute.");
                            ui.small("Controls the default capture (microphone) endpoint.");
                        }
                        DesktopWidgetKind::KeyboardLayout => {
                            ui.small("Displays the active keyboard layout / input language (e.g. EN, DE).");
                        }
                        DesktopWidgetKind::DynamicIsland => {
                            ui.horizontal(|ui| {
                                changed |= ui
                                    .checkbox(
                                        &mut widget.island_expanded,
                                        "Expanded (CPU / RAM / Battery bars)",
                                    )
                                    .changed();
                            });
                            ui.small("Click the pill on the desktop overlay to collapse or expand it.");
                        }
                        DesktopWidgetKind::BrightnessSlider => {
                            ui.small("Controls the built-in display brightness (WMI). Laptops / supported panels only.");
                        }
                        DesktopWidgetKind::VirtualDesktop => {
                            ui.small("Shows the active virtual desktop and lets you click to switch (Ctrl+Win+←/→).");
                        }
                        DesktopWidgetKind::QuickActions => {
                            ui.small("Way-Edges pill button bar: Lock PC, Mute Audio, Snipping Tool, and Toggle Desktop Icons.");
                        }
                        DesktopWidgetKind::EwwDashboard => {
                            ui.horizontal_wrapped(|ui| {
                                changed |= ui.checkbox(&mut widget.use_24h, "24h").changed();
                                ui.label("Subtitle:");
                                let w = ui.available_width().min(160.0);
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.greeting_name)
                                            .hint_text("Your name")
                                            .desired_width(w),
                                    )
                                    .changed();
                            });
                            ui.small("Flagship bento dashboard combining Tokyo Night, Axarva & adi1090x layouts.");
                        }
                        DesktopWidgetKind::TokyoSystray => {
                            ui.small("Original raexera/tokyo 2×2 radial rings (#1A1B26, #7AA2F7, #BB9AF7, #9ECE6A, #E0AF68). Override any color in Customize Style.");
                        }
                        DesktopWidgetKind::AxarvaSliders => {
                            ui.small("Original Axarva/dotfiles-2.0 sliders panel (#121212, #FFD5CD, #D35D6E, #4E4E4E). Override any color in Customize Style.");
                        }
                        DesktopWidgetKind::AdiArinBar => {
                            ui.horizontal_wrapped(|ui| {
                                changed |= ui.checkbox(&mut widget.use_24h, "24h").changed();
                            });
                            ui.small("Original adi1090x/widgets Arin dock pill (#F5EEE6 cream, #161616 border, #C04364 berry, #FFC8C8 blush). Override any color in Customize Style.");
                        }
                        DesktopWidgetKind::TokyoDashboard => {
                            ui.small("Full raexera/tokyo multi-panel dashboard (Profile + Quotes + 2×2 Leaf Rings + Clock + Music + Weather/Stats). Editable in Eww Layout Studio below.");
                        }
                        DesktopWidgetKind::AxarvaSidebar => {
                            ui.small("Full Axarva/dotfiles-2.0 sidebar (Calendar + Weather + Time + Player + 4 Sliders + Search). Editable in Eww Layout Studio below.");
                        }
                        DesktopWidgetKind::AdiNordDashboard => {
                            ui.small("Full adi1090x/widgets Nord dashboard (Profile + Chunky Bars + Clock + Uptime + Weather + Music + Disk). Editable in Eww Layout Studio below.");
                        }
                        DesktopWidgetKind::DeskGlazeClock => {
                            ui.small("Faithful perfree/deskglaze Glass Clock (22px rounded card, HH:MM, date + day-progress bar). Editable in Studio below.");
                        }
                        DesktopWidgetKind::DeskGlazeWorkbench => {
                            ui.small("Faithful perfree/deskglaze Workbench styled with theme-paper (#2B2520, #F1E6D6, #B4552D). Editable in Studio below.");
                        }
                        DesktopWidgetKind::TokyoRail => {
                            ui.small("Tokyo Night right-hand vertical rail (systray + disk bars + CPU/RAM + tracks). Part of the Tokyo Night full scene.");
                        }
                        DesktopWidgetKind::TokyoTopBox => {
                            ui.small("Tokyo Night floating top box (date, time, uptime, bspwm/weather). Part of the Tokyo Night full scene.");
                        }
                        DesktopWidgetKind::AxarvaTopBar => {
                            ui.small("Axarva/dotfiles-2.0 eww top bar (launcher, workspaces, clock, battery, sys tray, power).");
                        }
                        DesktopWidgetKind::AxarvaCenter => {
                            ui.small("Axarva/dotfiles-2.0 centre column (date, clock, greeting, weather, picture frame, controls).");
                        }
                        DesktopWidgetKind::AxarvaDock => {
                            ui.small("Axarva/dotfiles-2.0 macOS-style icon dock with brand-coloured app icons.");
                        }
                        DesktopWidgetKind::StudioGlass => {
                            ui.small("Studio Glass: Windows 11 fluent acrylic top bar + weather/clock card with live wallpaper backdrop blur.");
                        }
                        DesktopWidgetKind::NoctaliaBar => {
                            ui.small("Noctalia (MIT): floating capsule bar with workspaces, stacked clock, live CPU/RAM meters and a power pill.");
                        }
                        DesktopWidgetKind::MaterialDash => {
                            ui.small("Material You dashboard (original design; layout studied from Caelestia, GPL-3.0): profile, weather, calendar, stacked clock, rings, media.");
                        }
                        DesktopWidgetKind::AtriumGlass => {
                            ui.small("Atrium (MIT): glass weather + calendar card, now playing, system rings and date card over the blurred wallpaper.");
                        }
                        DesktopWidgetKind::YasbIslands => {
                            ui.small("Yasb (MIT): Windows 11 dark islands bar with active window, workspaces, media transport and system tray.");
                        }
                    }
                    if html_mode
                        && matches!(
                            widget.kind,
                            DesktopWidgetKind::TokyoDashboard
                                | DesktopWidgetKind::AxarvaSidebar
                                | DesktopWidgetKind::AdiNordDashboard
                                | DesktopWidgetKind::TokyoRail
                                | DesktopWidgetKind::TokyoTopBox
                                | DesktopWidgetKind::AxarvaTopBar
                                | DesktopWidgetKind::AxarvaCenter
                                | DesktopWidgetKind::AxarvaDock
                                | DesktopWidgetKind::StudioGlass
                                | DesktopWidgetKind::NoctaliaBar
                                | DesktopWidgetKind::MaterialDash
                                | DesktopWidgetKind::AtriumGlass
                                | DesktopWidgetKind::YasbIslands
                                | DesktopWidgetKind::DeskGlazeClock
                                | DesktopWidgetKind::DeskGlazeWorkbench
                        )
                    {
                        ui.horizontal_wrapped(|ui| {
                            if ui.small_button("🌐 Open HTML / CSS").clicked() {
                                if let Ok(path) = wallpaper_core::eww_layout::export_eww_pack_html(
                                    widget.kind.id(),
                                    &preview_stats,
                                ) {
                                    let _ = std::process::Command::new(wallpaper_windows::system_tool("explorer.exe"))
                                        .arg(&path)
                                        .spawn();
                                }
                            }
                            if ui
                                .small_button("Apply as Web Wallpaper")
                                .on_hover_text("Load this HTML5/CSS3 widget directly into the embedded WebPlayer")
                                .clicked()
                            {
                                if let Ok(path) = wallpaper_core::eww_layout::export_eww_pack_html(
                                    widget.kind.id(),
                                    &preview_stats,
                                ) {
                                    self.send(
                                        Command::ImportWallpaper {
                                            path: path.to_string_lossy().to_string(),
                                            title: Some(widget.kind.label().to_string()),
                                            replace_existing: false,
                                        },
                                        "Applying HTML/CSS widget…",
                                    );
                                }
                            }
                        });
                    }
                    };
                    #[cfg(windows)]
                    if show_side_preview {
                        // Place the preview on the LEFT so wide controls can never push it
                        // past the right edge of the window, and strictly bound the controls
                        // column to the remaining available width.
                        let total_w = ui.available_width();
                        let preview_w = 256.0_f32.min(total_w * 0.42);
                        let body_w = (total_w - preview_w - 14.0).max(180.0);
                        ui.horizontal_top(|ui| {
                            if let Some(ref pw) = preview_widget {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(preview_w, 130.0),
                                    egui::Layout::top_down(egui::Align::LEFT),
                                    |ui| {
                                        ui.set_max_width(preview_w);
                                        let mut pctx = WidgetPreviewCtx {
                                            eg_ctx: &ui_ctx,
                                            stats: &preview_stats,
                                            preset: theme_preset,
                                            light_mode,
                                            backdrop,
                                            auto_theme,
                                            cache: widget_previews,
                                            pending: widget_preview_pending,
                                            mtimes: custom_widget_mtimes,
                                            tx: &preview_tx,
                                        };
                                        draw_widget_preview_box(ui, pw, &mut pctx);
                                    },
                                );
                            }
                            ui.add_space(10.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(body_w, 0.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    ui.set_max_width(body_w);
                                    render_card_body(ui);
                                },
                            );
                        });
                    } else {
                        render_card_body(ui);
                    }
                    #[cfg(not(windows))]
                    render_card_body(ui);
                });
                ui.add_space(6.0);
            }
            state.new_todo_text = new_todo_text;

            if let Some(city) = city_changed {
                state.sampler.set_weather_city(Some(city));
            }
            if changed {
                let _ = state.settings.save();
                state.last_local_edit = Some(Instant::now());
                if snapshot.connected {
                    self.send(
                        Command::SetWidgetsConfig(state.settings.clone()),
                        "Updating widget overlays…",
                    );
                }
            }

            // --- Eww Layout / CSS Studio ---
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);
            ui.label(egui::RichText::new("🎨 Eww Layout / CSS Studio (Pure Rust, Zero WebView)").strong());
            ui.small(
                "Edit colors, border-radius, borders, spacing, fonts, leaf corners, labels, bars, and rings for any full dashboard. Saved to %LOCALAPPDATA%\\RustWallpaper\\custom_widgets\\.",
            );
            ui.add_space(6.0);
            card_frame(&self.theme).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (id, label) in [
                        ("tokyo_dashboard", "Tokyo Dashboard"),
                        ("axarva_sidebar", "Axarva Sidebar"),
                        ("adi_nord_dashboard", "adi1090x Nord"),
                        ("deskglaze_clock", "DeskGlaze Clock"),
                        ("deskglaze_workbench", "DeskGlaze Workbench"),
                    ] {
                        if ui
                            .selectable_label(state.eww_editor_id == id, label)
                            .clicked()
                        {
                            state.eww_editor_id = id.to_string();
                            state.eww_editor_text = wallpaper_core::eww_layout::load_eww_pack(id)
                                .and_then(|p| serde_json::to_string_pretty(&p).ok())
                                .unwrap_or_default();
                            state.eww_editor_status.clear();
                        }
                    }
                    if ui.button("Save & Apply").clicked() {
                        match serde_json::from_str::<wallpaper_core::eww_layout::EwwPack>(
                            &state.eww_editor_text,
                        ) {
                            Ok(pack) => match wallpaper_core::eww_layout::save_eww_pack(&pack) {
                                Ok(path) => {
                                    #[cfg(windows)]
                                    state.widget_previews.clear();
                #[cfg(windows)]
                state.scene_previews.clear();
                                    state.eww_editor_status =
                                        format!("Saved {}", path.file_name().unwrap_or_default().to_string_lossy());
                                }
                                Err(e) => {
                                    state.eww_editor_status = format!("Save failed: {e}");
                                }
                            },
                            Err(e) => {
                                state.eww_editor_status = format!("Invalid layout JSON: {e}");
                            }
                        }
                    }
                    if ui.button("Open HTML / CSS").clicked() {
                        let id = state.eww_editor_id.clone();
                        match wallpaper_core::eww_layout::export_eww_pack_html(&id, &stats) {
                            Ok(path) => {
                                let _ = std::process::Command::new(wallpaper_windows::system_tool("explorer.exe"))
                                    .arg(&path)
                                    .spawn();
                                state.eww_editor_status = format!(
                                    "Exported & opened {}",
                                    path.file_name().unwrap_or_default().to_string_lossy()
                                );
                            }
                            Err(e) => {
                                state.eww_editor_status = format!("HTML export failed: {e}");
                            }
                        }
                    }
                    if ui.button("Reset Original").clicked() {
                        let id = state.eww_editor_id.clone();
                        let _ = wallpaper_core::eww_layout::reset_eww_pack(&id);
                        state.eww_editor_text = wallpaper_core::eww_layout::builtin_eww_pack(&id)
                            .and_then(|p| serde_json::to_string_pretty(&p).ok())
                            .unwrap_or_default();
                        #[cfg(windows)]
                        state.widget_previews.clear();
                #[cfg(windows)]
                state.scene_previews.clear();
                        state.eww_editor_status = "Restored original repo layout.".to_string();
                    }
                });
                if !state.eww_editor_status.is_empty() {
                    ui.small(&state.eww_editor_status);
                }
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("eww_layout_editor_scroll")
                    .max_height(240.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut state.eww_editor_text)
                                .code_editor()
                                .desired_width(f32::INFINITY)
                                .desired_rows(14),
                        );
                    });
            });

            // --- Imported Widget Packs (VisualSkins / GitHub) ---
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("📦 Imported Widget Packs (VisualSkins / GitHub)").strong(),
            );
            ui.small(
                ".rmskin, Zebar zpack.json, and HTML/CSS widget .zip packs imported by the Chrome extension or local file picker appear here.",
            );
            ui.add_space(6.0);
            card_frame(&self.theme).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Import Archive…").clicked() {
                        if let Some(archive) = rfd::FileDialog::new()
                            .add_filter("Widget Pack Archives", &["rmskin", "zip"])
                            .pick_file()
                        {
                            match wallpaper_core::widget_packs::import_widget_pack_archive(
                                &archive, None, None,
                            ) {
                                Ok(pack) => {
                                    state.imported_widget_packs =
                                        wallpaper_core::widget_packs::list_imported_widget_packs();
                                    self.notice = format!(
                                        "Imported widget pack '{}' ({} files).",
                                        pack.name, pack.files_count
                                    );
                                }
                                Err(e) => {
                                    self.notice = format!("Widget pack import failed: {e}");
                                }
                            }
                        }
                    }
                    if ui.button("↻ Refresh").clicked() {
                        state.imported_widget_packs =
                            wallpaper_core::widget_packs::list_imported_widget_packs();
                        self.notice = format!(
                            "Refreshed widget packs ({} available).",
                            state.imported_widget_packs.len()
                        );
                    }
                    if ui.button("Open Folder").clicked() {
                        let dir = wallpaper_core::widget_packs::imported_widgets_dir();
                        let _ = std::fs::create_dir_all(&dir);
                        let _ = std::process::Command::new(wallpaper_windows::system_tool("explorer.exe"))
                            .arg(&dir)
                            .spawn();
                    }
                });

                ui.add_space(6.0);
                if state.imported_widget_packs.is_empty() {
                    ui.small(
                        "No imported widget packs yet. Click 'Import Archive…' or import one via the Chrome extension.",
                    );
                } else {
                    let widget_packs_snapshot = state.imported_widget_packs.clone();
                    let mut widget_pack_to_delete: Option<String> = None;

                    for pack in &widget_packs_snapshot {
                        let type_badge = match pack.kind {
                            wallpaper_core::widget_packs::WidgetPackKind::RmSkin => "RMSKIN",
                            wallpaper_core::widget_packs::WidgetPackKind::ZebarZpack => "ZEBAR",
                            wallpaper_core::widget_packs::WidgetPackKind::HtmlBundle => "HTML",
                        };
                        let file_label = if pack.files_count == 1 {
                            "1 file".to_string()
                        } else {
                            format!("{} files", pack.files_count)
                        };
                        let is_html_entry = pack.entry_file.as_ref().is_some_and(|p| {
                            p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                                e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm")
                            })
                        });

                        ui.horizontal_wrapped(|ui| {
                            ui.strong(&pack.name);
                            ui_kit::badge(ui, type_badge, &self.theme);
                            ui.small(&file_label);
                            ui.small(format_pack_size(pack.size_bytes));
                            if pack.kind == wallpaper_core::widget_packs::WidgetPackKind::RmSkin
                                && !pack.skins.is_empty()
                            {
                                let skin_label = if pack.skins.len() == 1 {
                                    "1 skin".to_string()
                                } else {
                                    format!("{} skins", pack.skins.len())
                                };
                                ui.small(skin_label);
                            }
                            if ui.small_button("Open").clicked() {
                                let target = pack.entry_file.as_ref().unwrap_or(&pack.root_dir);
                                let _ = std::process::Command::new(wallpaper_windows::system_tool("explorer.exe"))
                                    .arg(target)
                                    .spawn();
                            }
                            if is_html_entry
                                && ui
                                    .small_button("Apply as Web Wallpaper")
                                    .on_hover_text(
                                        "Load this HTML widget pack into the embedded WebPlayer",
                                    )
                                    .clicked()
                            {
                                if let Some(entry) = pack.entry_file.as_ref() {
                                    self.send(
                                        Command::ImportWallpaper {
                                            path: entry.to_string_lossy().to_string(),
                                            title: Some(pack.name.clone()),
                                            replace_existing: false,
                                        },
                                        "Applying widget pack as web wallpaper…",
                                    );
                                }
                            }
                            if ui.small_button("Delete").clicked() {
                                widget_pack_to_delete = Some(pack.id.clone());
                            }
                        });
                    }

                    if let Some(del_id) = widget_pack_to_delete {
                        match wallpaper_core::widget_packs::delete_imported_widget_pack(&del_id) {
                            Ok(()) => {
                                state.imported_widget_packs =
                                    wallpaper_core::widget_packs::list_imported_widget_packs();
                                self.notice = "Deleted widget pack.".into();
                            }
                            Err(e) => {
                                self.notice = format!("Delete failed: {e}");
                            }
                        }
                    }
                }
            });

            // --- macOS Desktop Layout Mode ---
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("🍎 macOS Desktop Layout Mode").strong());
                let mac_active =
                    state.settings.mac_dock.enabled && state.settings.mac_top_bar.enabled;
                if ui
                    .button(if mac_active {
                        "Disable macOS Layout"
                    } else {
                        "Enable macOS Layout Preset"
                    })
                    .clicked()
                {
                    let next = !mac_active;
                    state.settings.mac_dock.enabled = next;
                    state.settings.mac_top_bar.enabled = next;
                    state.settings.mac_dock.hide_windows_taskbar = next;
                    if next {
                        state.settings.mac_dock.position = wallpaper_core::MacDockPosition::Top;
                    }
                    let _ = state.settings.save();
                    if snapshot.connected {
                        self.send(
                            Command::ApplyMacLayoutPreset { enabled: next },
                            if next {
                                "Enabled macOS Dock & Top Menu Bar!"
                            } else {
                                "Restored standard Windows desktop layout."
                            },
                        );
                    }
                }
            });
            ui.small("Floating frosted macOS Glass Dock, Top Menu Bar, and optional safe Windows Taskbar hide.");
            ui.add_space(6.0);

            let mut mac_changed = false;
            card_frame(&self.theme).show(ui, |ui| {
                ui.horizontal(|ui| {
                    mac_changed |= ui
                        .checkbox(&mut state.settings.mac_dock.enabled, "macOS Glass Dock")
                        .changed();
                    mac_changed |= ui
                        .checkbox(&mut state.settings.mac_top_bar.enabled, "macOS Top Menu Bar")
                        .changed();
                    mac_changed |= ui
                        .checkbox(
                            &mut state.settings.mac_dock.magnification,
                            "Hover Magnification",
                        )
                        .changed();
                });
                ui.horizontal(|ui| {
                    ui.label("Dock Position:");
                    mac_changed |= ui
                        .selectable_value(
                            &mut state.settings.mac_dock.position,
                            wallpaper_core::MacDockPosition::Top,
                            "Top (Default)",
                        )
                        .changed();
                    mac_changed |= ui
                        .selectable_value(
                            &mut state.settings.mac_dock.position,
                            wallpaper_core::MacDockPosition::Bottom,
                            "Bottom",
                        )
                        .changed();
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Dock Icon Size:");
                    mac_changed |= ui
                        .add(
                            egui::Slider::new(&mut state.settings.mac_dock.icon_size, 32..=68)
                                .suffix("px"),
                        )
                        .changed();
                    ui.label("Dock Opacity:");
                    mac_changed |= ui
                        .add(
                            egui::Slider::new(&mut state.settings.mac_dock.opacity, 0.30..=1.0)
                                .step_by(0.05),
                        )
                        .changed();
                    mac_changed |= ui
                        .checkbox(
                            &mut state.settings.mac_dock.hide_windows_taskbar,
                            "Hide Windows Taskbar (auto-restored on exit)",
                        )
                        .changed();
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Top Bar Height:");
                    mac_changed |= ui
                        .add(
                            egui::Slider::new(&mut state.settings.mac_top_bar.height, 24..=40)
                                .suffix("px"),
                        )
                        .changed();
                    ui.label("Opacity:");
                    mac_changed |= ui
                        .add(
                            egui::Slider::new(&mut state.settings.mac_top_bar.opacity, 0.30..=1.0)
                                .step_by(0.05),
                        )
                        .changed();
                    mac_changed |= ui
                        .checkbox(&mut state.settings.mac_top_bar.show_cpu_ram, "CPU/RAM")
                        .changed();
                    mac_changed |= ui
                        .checkbox(&mut state.settings.mac_top_bar.show_battery, "Battery")
                        .changed();
                    mac_changed |= ui
                        .checkbox(&mut state.settings.mac_top_bar.show_clock, "Clock")
                        .changed();
                    mac_changed |= ui
                        .checkbox(
                            &mut state.settings.mac_top_bar.reserve_work_area,
                            "Reserve Work Area (AppBar)",
                        )
                        .changed();
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.button("+ Add App to Dock…").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Apps & Shortcuts", &["exe", "lnk", "url"])
                            .pick_file()
                        {
                            let name = path
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("App")
                                .to_string();
                            state.settings.mac_dock.items.push(AppShortcutEntry {
                                id: format!("dock_{}", uuid::Uuid::new_v4()),
                                name,
                                target_path: path.to_string_lossy().to_string(),
                                custom_icon_path: None,
                            });
                            mac_changed = true;
                        }
                    }
                    if ui.button("↺ Reset Default Dock Apps").clicked() {
                        state.settings.mac_dock.items = wallpaper_core::default_mac_dock_items();
                        mac_changed = true;
                    }
                });
                let mut remove_dock_idx: Option<usize> = None;
                for (idx, item) in state.settings.mac_dock.items.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.small(&item.name);
                        if ui.small_button("Change Icon…").clicked() {
                            if let Some(img) = rfd::FileDialog::new()
                                .add_filter("Images & Icons", &["png", "jpg", "jpeg", "ico"])
                                .pick_file()
                            {
                                item.custom_icon_path = Some(img.to_string_lossy().to_string());
                                wallpaper_windows::clear_icon_cache();
                                mac_changed = true;
                            }
                        }
                        if ui.small_button("✕").clicked() {
                            remove_dock_idx = Some(idx);
                        }
                    });
                }
                if let Some(idx) = remove_dock_idx {
                    state.settings.mac_dock.items.remove(idx);
                    mac_changed = true;
                }
                #[cfg(windows)]
                if state.show_previews {
                    ui.add_space(8.0);
                    let preview_w = ui.available_width().clamp(200.0, 760.0);
                    let rect = paint_preview_backdrop(
                        ui,
                        egui::vec2(preview_w, 122.0),
                        light_mode,
                        accent,
                    );
                    if ui.is_rect_visible(rect) {
                        let bar_bytes =
                            serde_json::to_vec(&state.settings.mac_top_bar).unwrap_or_default();
                        let dock_bytes =
                            serde_json::to_vec(&state.settings.mac_dock).unwrap_or_default();
                        let minute_bucket = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs() as i64
                            / 60;
                        let bar_stats_bucket = ((preview_stats.cpu_usage_pct as u64) << 16)
                            | ((preview_stats.ram_pct as u64) << 8)
                            | (preview_stats.battery_pct.unwrap_or(0) as u64);
                        let bar_key = hash_preview_key(
                            &bar_bytes,
                            theme_preset,
                            light_mode,
                            state.settings.backdrop,
                            state.settings.auto_theme_from_wallpaper,
                            minute_bucket,
                            bar_stats_bucket,
                        );
                        if state
                            .mac_top_bar_preview
                            .as_ref()
                            .is_none_or(|(k, _)| *k != bar_key)
                        {
                            let buf = wallpaper_windows::desktop_shell::render_mac_top_bar(
                                &state.settings.mac_top_bar,
                                &preview_stats,
                                &state.overlay_fonts,
                                1100,
                                light_mode,
                            );
                            let tex = ui_ctx.load_texture(
                                "mac_top_bar_preview",
                                pixel_buffer_to_color_image(&buf),
                                egui::TextureOptions::LINEAR,
                            );
                            state.mac_top_bar_preview = Some((bar_key, tex));
                        }
                        let dock_key = hash_preview_key(
                            &dock_bytes,
                            theme_preset,
                            light_mode,
                            state.settings.backdrop,
                            state.settings.auto_theme_from_wallpaper,
                            0,
                            0,
                        );
                        if state
                            .mac_dock_preview
                            .as_ref()
                            .is_none_or(|(k, _)| *k != dock_key)
                        {
                            let buf = wallpaper_windows::desktop_shell::render_mac_dock(
                                &state.settings.mac_dock,
                                &state.overlay_fonts,
                                light_mode,
                                Some(1),
                            );
                            let tex = ui_ctx.load_texture(
                                "mac_dock_preview",
                                pixel_buffer_to_color_image(&buf),
                                egui::TextureOptions::LINEAR,
                            );
                            state.mac_dock_preview = Some((dock_key, tex));
                        }
                    }
                    if let Some((_, bar_tex)) = &state.mac_top_bar_preview {
                        let bh = (state.settings.mac_top_bar.height as f32).clamp(22.0, 32.0);
                        let bar_rect = egui::Rect::from_min_size(
                            egui::pos2(rect.left() + 8.0, rect.top() + 8.0),
                            egui::vec2(rect.width() - 16.0, bh),
                        );
                        ui.painter().image(
                            bar_tex.id(),
                            bar_rect,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    }
                    if let Some((_, dock_tex)) = &state.mac_dock_preview {
                        let tex_sz = dock_tex.size_vec2();
                        let avail_h = (rect.height() - 48.0).max(40.0);
                        let avail_w = rect.width() - 24.0;
                        let fit = (avail_w / tex_sz.x.max(1.0))
                            .min(avail_h / tex_sz.y.max(1.0))
                            .min(1.0);
                        let draw_sz = tex_sz * fit;
                        let cy = rect.bottom() - draw_sz.y * 0.5 - 6.0;
                        let dock_rect =
                            egui::Rect::from_center_size(egui::pos2(rect.center().x, cy), draw_sz);
                        ui.painter().image(
                            dock_tex.id(),
                            dock_rect,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    }
                }
            });

            // --- Custom Desktop App Group Widgets ---
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("📁 Desktop App Group Widgets (Fences / App Library)").strong());
                if ui.button("+ New App Group").clicked() {
                    let count = state.settings.app_groups.len() + 1;
                    state.settings.app_groups.push(AppGroupWidgetConfig {
                        id: format!("grp_{}", uuid::Uuid::new_v4()),
                        title: format!("App Group {count}"),
                        enabled: true,
                        x: 700 + ((count as i32 - 1) * 32),
                        y: 64 + ((count as i32 - 1) * 32),
                        ..Default::default()
                    });
                    mac_changed = true;
                }
                if ui.button("📥 Import Desktop Shortcuts").clicked() {
                    #[cfg(windows)]
                    {
                        let shortcuts = wallpaper_windows::scan_desktop_shortcuts();
                        let items: Vec<AppShortcutEntry> = shortcuts
                            .iter()
                            .take(12)
                            .map(|s| AppShortcutEntry {
                                id: format!("lnk_{}", uuid::Uuid::new_v4()),
                                name: s.name.clone(),
                                target_path: s.target_path.clone(),
                                custom_icon_path: None,
                            })
                            .collect();
                        state.settings.app_groups.push(AppGroupWidgetConfig {
                            id: format!("grp_desktop_{}", uuid::Uuid::new_v4()),
                            title: "Desktop Apps".into(),
                            enabled: true,
                            x: 720,
                            y: 64,
                            columns: 4,
                            items,
                            ..Default::default()
                        });
                        mac_changed = true;
                    }
                }
            });
            ui.small("Group apps into floating desktop folders with real extracted icons and click-to-launch.");
            ui.add_space(6.0);

            let mut delete_grp_idx: Option<usize> = None;
            for (g_idx, grp) in state.settings.app_groups.iter_mut().enumerate() {
                card_frame(&self.theme).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        mac_changed |= ui.checkbox(&mut grp.enabled, "Show").changed();
                        mac_changed |= ui
                            .add(egui::TextEdit::singleline(&mut grp.title).desired_width(140.0))
                            .changed();
                        ui.label("Cols:");
                        mac_changed |= ui
                            .add(egui::DragValue::new(&mut grp.columns).range(2..=6))
                            .changed();
                        mac_changed |= ui.checkbox(&mut grp.locked, "Lock").changed();
                        if ui.small_button("🗑 Delete Group").clicked() {
                            delete_grp_idx = Some(g_idx);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Size:");
                        mac_changed |= ui
                            .add(egui::Slider::new(&mut grp.scale, 0.50..=2.20).step_by(0.05))
                            .changed();
                        for (lbl, ps) in [("S", 0.75_f32), ("M", 1.0), ("L", 1.3), ("XL", 1.6)] {
                            if ui.selectable_label((grp.scale - ps).abs() < 0.03, lbl).clicked() {
                                grp.scale = ps;
                                mac_changed = true;
                            }
                        }
                        ui.label("Opacity:");
                        mac_changed |= ui
                            .add(egui::Slider::new(&mut grp.opacity, 0.25..=1.0).step_by(0.05))
                            .changed();
                        let mut rgb = parse_hex_rgb_u8(&grp.accent_hex);
                        if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() {
                            grp.accent_hex = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                            mac_changed = true;
                        }
                        mac_changed |= ui
                            .add(egui::DragValue::new(&mut grp.x).speed(2.0).prefix("X "))
                            .changed();
                        mac_changed |= ui
                            .add(egui::DragValue::new(&mut grp.y).speed(2.0).prefix("Y "))
                            .changed();
                        if ui.button("+ Add App / Shortcut…").clicked() {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Apps & Shortcuts", &["exe", "lnk", "url"])
                                .pick_file()
                            {
                                let name = path
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("App")
                                    .to_string();
                                grp.items.push(AppShortcutEntry {
                                    id: format!("app_{}", uuid::Uuid::new_v4()),
                                    name,
                                    target_path: path.to_string_lossy().to_string(),
                                    custom_icon_path: None,
                                });
                                mac_changed = true;
                            }
                        }
                    });
                    let mut remove_item_idx: Option<usize> = None;
                    for (i_idx, item) in grp.items.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.small(&item.name);
                            if ui.small_button("Change Icon…").clicked() {
                                if let Some(img) = rfd::FileDialog::new()
                                    .add_filter("Images & Icons", &["png", "jpg", "jpeg", "ico"])
                                    .pick_file()
                                {
                                    item.custom_icon_path = Some(img.to_string_lossy().to_string());
                                    wallpaper_windows::clear_icon_cache();
                                    mac_changed = true;
                                }
                            }
                            if ui.small_button("✕").clicked() {
                                remove_item_idx = Some(i_idx);
                            }
                        });
                    }
                    if let Some(idx) = remove_item_idx {
                        grp.items.remove(idx);
                        mac_changed = true;
                    }
                });
                ui.add_space(4.0);
            }
            if let Some(idx) = delete_grp_idx {
                state.settings.app_groups.remove(idx);
                mac_changed = true;
            }

            if mac_changed {
                let _ = state.settings.save();
                if snapshot.connected {
                    self.send(
                        Command::SetWidgetsConfig(state.settings.clone()),
                        "Updated macOS layout & app groups…",
                    );
                }
            }

            // --- Desktop Icons Customizer ---
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);
            ui.label(egui::RichText::new("🎨 Desktop Icons Customizer").strong());
            ui.small("Swap Windows system icons & desktop shortcuts, apply built-in icon packs, or resize Explorer icons.");
            ui.add_space(6.0);

            card_frame(&self.theme).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Desktop Icon Size:");
                    for sz in [
                        wallpaper_windows::DesktopIconSize::Small,
                        wallpaper_windows::DesktopIconSize::Medium,
                        wallpaper_windows::DesktopIconSize::Large,
                    ] {
                        if ui.button(sz.label()).clicked() {
                            #[cfg(windows)]
                            {
                                match wallpaper_windows::set_desktop_icon_size(sz) {
                                    Ok(()) => {
                                        self.notice = format!("Set desktop icons to {}.", sz.label());
                                    }
                                    Err(e) => {
                                        self.notice = format!("Icon size error: {e}");
                                    }
                                }
                            }
                        }
                    }
                    ui.separator();
                    ui.label("Icon Packs:");
                    for pack in wallpaper_windows::IconPackTheme::ALL {
                        if ui.button(pack.label()).clicked() {
                            #[cfg(windows)]
                            {
                                match wallpaper_windows::apply_icon_pack(pack) {
                                    Ok(msg) => self.notice = msg,
                                    Err(e) => self.notice = format!("Icon pack error: {e}"),
                                }
                            }
                        }
                    }
                    if ui.button("↺ Restore Windows Defaults").clicked() {
                        #[cfg(windows)]
                        {
                            match wallpaper_windows::restore_default_system_icons() {
                                Ok(msg) => self.notice = msg,
                                Err(e) => self.notice = format!("Restore error: {e}"),
                            }
                        }
                    }
                });

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.small("System Icons:");
                    for kind in wallpaper_windows::SystemIconKind::ALL {
                        if ui.button(format!("Change {}…", kind.label())).clicked() {
                            if let Some(img) = rfd::FileDialog::new()
                                .add_filter("Images & Icons", &["png", "jpg", "jpeg", "ico"])
                                .pick_file()
                            {
                                #[cfg(windows)]
                                {
                                    match wallpaper_windows::set_system_icon(kind, &img) {
                                        Ok(()) => {
                                            self.notice =
                                                format!("Updated {} desktop icon!", kind.label());
                                        }
                                        Err(e) => {
                                            self.notice = format!("Failed to set icon: {e}");
                                        }
                                    }
                                }
                            }
                        }
                    }
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.small(format!(
                        "Desktop Shortcuts ({} .lnk found):",
                        state.desktop_shortcuts.len()
                    ));
                    if ui.small_button("🔄 Refresh").clicked() {
                        #[cfg(windows)]
                        {
                            state.desktop_shortcuts = wallpaper_windows::scan_desktop_shortcuts();
                        }
                    }
                });
                for sc in state.desktop_shortcuts.iter().take(10) {
                    ui.horizontal(|ui| {
                        ui.small(&sc.name);
                        if ui.small_button("Change Icon…").clicked() {
                            if let Some(img) = rfd::FileDialog::new()
                                .add_filter("Images & Icons", &["png", "jpg", "jpeg", "ico"])
                                .pick_file()
                            {
                                #[cfg(windows)]
                                {
                                    match wallpaper_windows::set_shortcut_icon(&sc.lnk_path, &img) {
                                        Ok(()) => {
                                            self.notice =
                                                format!("Updated '{}' shortcut icon!", sc.name);
                                        }
                                        Err(e) => {
                                            self.notice = format!("Failed to update shortcut: {e}");
                                        }
                                    }
                                }
                            }
                        }
                    });
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("Imported Icon Pack Library (VSThemes / .zip / .rar / .7z)")
                        .strong(),
                );
                ui.small("Tip: Download icon packs from vsthemes.org with the Browser Companion Extension — .zip, .rar, and .7z icon packs can be imported here (turn on auto-import in the extension).");
                ui.add_space(4.0);

                ui.horizontal_wrapped(|ui| {
                    if ui.button("+ Import Icon Pack (.zip/.rar/.7z)…").clicked() {
                        if let Some(archive) = rfd::FileDialog::new()
                            .add_filter("Icon Pack Archives", &["zip", "rar", "7z"])
                            .pick_file()
                        {
                            let path_str = archive.to_string_lossy().to_string();
                            if snapshot.connected {
                                self.send(
                                    Command::ImportIconPack {
                                        path: path_str,
                                        name: None,
                                        source_url: None,
                                    },
                                    "Importing icon pack archive…",
                                );
                                state.packs_refresh_at =
                                    Some(Instant::now() + Duration::from_millis(900));
                            } else {
                                match wallpaper_core::import_icon_pack_archive(&archive, None, None, false) {
                                    Ok(Some(pack)) => {
                                        state.imported_packs =
                                            wallpaper_core::list_imported_icon_packs();
                                        self.notice = format!(
                                            "Imported icon pack '{}' ({} icons).",
                                            pack.name, pack.icon_count
                                        );
                                    }
                                    Ok(None) => {
                                        self.notice =
                                            "Archive contained no supported icons.".into();
                                    }
                                    Err(e) => {
                                        self.notice = format!("Icon pack import failed: {e}");
                                    }
                                }
                            }
                        }
                    }
                    if ui.button("🔄 Refresh Packs").clicked() {
                        state.imported_packs = wallpaper_core::list_imported_icon_packs();
                        self.notice = format!(
                            "Refreshed icon packs ({} available).",
                            state.imported_packs.len()
                        );
                    }
                    if ui.button("↺ Restore All Windows Defaults").clicked() {
                        if snapshot.connected {
                            self.send(
                                Command::RestoreAllIcons,
                                "Restoring all Windows system & shortcut icons to defaults…",
                            );
                        } else {
                            #[cfg(windows)]
                            {
                                match wallpaper_windows::restore_all_icons(&mut state.settings) {
                                    Ok((shortcuts, widgets_restored)) => {
                                        let _ = state.settings.save();
                                        self.notice = format!(
                                            "Restored Windows system icons, {shortcuts} shortcuts, and {widgets_restored} dock/group icons."
                                        );
                                    }
                                    Err(e) => self.notice = format!("Restore error: {e}"),
                                }
                            }
                        }
                    }
                });

                ui.add_space(6.0);
                if state.imported_packs.is_empty() {
                    ui.small("No imported icon packs yet. Click '+ Import Icon Pack' or download one via the browser extension.");
                } else {
                    const PAGE_SIZE: usize = 24;
                    let packs_snapshot = state.imported_packs.clone();
                    let mut pack_to_delete: Option<String> = None;

                    for pack in &packs_snapshot {
                        let is_expanded = state.expanded_pack_id.as_deref() == Some(&pack.id);
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(&pack.name);
                            ui.small(format!("({} icons)", pack.icon_count));
                            if ui.small_button("Auto-Match & Apply").clicked() {
                                if snapshot.connected {
                                    self.send(
                                        Command::ApplyIconPack {
                                            pack_id: pack.id.clone(),
                                        },
                                        &format!("Auto-matching & applying '{}'…", pack.name),
                                    );
                                } else {
                                    #[cfg(windows)]
                                    {
                                        match wallpaper_windows::apply_imported_icon_pack(
                                            pack,
                                            &mut state.settings,
                                        ) {
                                            Ok(report) => {
                                                let _ = state.settings.save();
                                                self.notice = format!(
                                                    "Applied '{}': {} system, {} shortcuts.",
                                                    pack.name,
                                                    report.system_matched,
                                                    report.shortcuts_matched
                                                );
                                            }
                                            Err(e) => {
                                                self.notice = format!("Apply failed: {e}");
                                            }
                                        }
                                    }
                                }
                            }
                            let browse_lbl = if is_expanded {
                                "Collapse"
                            } else {
                                "Browse & Pick"
                            };
                            if ui.small_button(browse_lbl).clicked() {
                                state.pack_preview_textures.clear();
                                state.pack_preview_failed.clear();
                                state.selected_pack_icon = None;
                                state.pack_page = 0;
                                if is_expanded {
                                    state.expanded_pack_id = None;
                                } else {
                                    state.expanded_pack_id = Some(pack.id.clone());
                                }
                            }
                            if ui.small_button("Delete").clicked() {
                                pack_to_delete = Some(pack.id.clone());
                            }
                        });

                        if state.expanded_pack_id.as_deref() == Some(&pack.id) {
                            let total_icons = pack.icons.len();
                            let total_pages = total_icons.div_ceil(PAGE_SIZE).max(1);
                            if state.pack_page >= total_pages {
                                state.pack_page = total_pages - 1;
                            }
                            let start = state.pack_page * PAGE_SIZE;
                            let end = (start + PAGE_SIZE).min(total_icons);
                            let page_entries = &pack.icons[start..end];

                            // Lazy-load up to 4 thumbnails per frame for the active page only.
                            let mut decoded_this_frame = 0usize;
                            let mut any_pending = false;
                            for entry in page_entries {
                                let p = PathBuf::from(&entry.file_path);
                                if !state.pack_preview_textures.contains_key(&p)
                                    && !state.pack_preview_failed.contains(&p)
                                {
                                    if decoded_this_frame < 4 {
                                        decoded_this_frame += 1;
                                        if let Some(tex) =
                                            load_icon_preview_texture(ui.ctx(), &p)
                                        {
                                            state.pack_preview_textures.insert(p, tex);
                                        } else {
                                            state.pack_preview_failed.insert(p);
                                        }
                                    } else {
                                        any_pending = true;
                                    }
                                }
                            }
                            if any_pending {
                                ui.ctx().request_repaint();
                            }

                            ui.indent(format!("pack_gallery_{}", pack.id), |ui| {
                                ui.horizontal(|ui| {
                                    if ui
                                        .add_enabled(state.pack_page > 0, egui::Button::new("◀ Prev"))
                                        .clicked()
                                    {
                                        state.pack_page -= 1;
                                        state.pack_preview_textures.clear();
                                        state.pack_preview_failed.clear();
                                    }
                                    ui.small(format!(
                                        "Page {} / {} (items {}–{} of {})",
                                        state.pack_page + 1,
                                        total_pages,
                                        start + 1,
                                        end,
                                        total_icons
                                    ));
                                    if ui
                                        .add_enabled(
                                            state.pack_page + 1 < total_pages,
                                            egui::Button::new("Next ▶"),
                                        )
                                        .clicked()
                                    {
                                        state.pack_page += 1;
                                        state.pack_preview_textures.clear();
                                        state.pack_preview_failed.clear();
                                    }
                                });

                                ui.horizontal_wrapped(|ui| {
                                    for entry in page_entries {
                                        let p = PathBuf::from(&entry.file_path);
                                        let selected = state
                                            .selected_pack_icon
                                            .as_ref()
                                            .is_some_and(|s| s.file_path == entry.file_path);
                                        let btn_resp = if let Some(tex) =
                                            state.pack_preview_textures.get(&p)
                                        {
                                            ui.add(
                                                egui::Button::image_and_text(
                                                    egui::load::SizedTexture::new(
                                                        tex.id(),
                                                        egui::vec2(32.0, 32.0),
                                                    ),
                                                    &entry.name,
                                                )
                                                .selected(selected),
                                            )
                                        } else {
                                            ui.add(
                                                egui::Button::new(&entry.name).selected(selected),
                                            )
                                        };
                                        if btn_resp
                                            .on_hover_text("Click to assign to a System Icon or Desktop Shortcut")
                                            .clicked()
                                        {
                                            state.selected_pack_icon = Some(entry.clone());
                                        }
                                    }
                                });

                                if let Some(chosen) = state.selected_pack_icon.clone() {
                                    ui.add_space(4.0);
                                    card_frame(&self.theme).show(ui, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.strong(format!("Assign '{}':", chosen.name));
                                            for kind in wallpaper_windows::SystemIconKind::ALL {
                                                if ui.small_button(kind.label()).clicked() {
                                                    #[cfg(windows)]
                                                    {
                                                        match wallpaper_windows::set_system_icon(
                                                            kind,
                                                            Path::new(&chosen.file_path),
                                                        ) {
                                                            Ok(()) => {
                                                                self.notice = format!(
                                                                    "Assigned '{}' to {}!",
                                                                    chosen.name,
                                                                    kind.label()
                                                                );
                                                                state.selected_pack_icon = None;
                                                            }
                                                            Err(e) => {
                                                                self.notice = format!(
                                                                    "Failed to set system icon: {e}"
                                                                );
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            if !state.desktop_shortcuts.is_empty() {
                                                let mut clear_selected = false;
                                                egui::ComboBox::from_id_salt("assign_pack_icon_sc")
                                                    .selected_text("Assign to Shortcut…")
                                                    .show_ui(ui, |ui| {
                                                        for sc in &state.desktop_shortcuts {
                                                            if ui.selectable_label(false, &sc.name).clicked() {
                                                                #[cfg(windows)]
                                                                {
                                                                    match wallpaper_windows::set_shortcut_icon(
                                                                        &sc.lnk_path,
                                                                        Path::new(&chosen.file_path),
                                                                    ) {
                                                                        Ok(()) => {
                                                                            self.notice = format!(
                                                                                "Assigned '{}' to '{}'!",
                                                                                chosen.name, sc.name
                                                                            );
                                                                            clear_selected = true;
                                                                        }
                                                                        Err(e) => {
                                                                            self.notice = format!(
                                                                                "Failed to update shortcut: {e}"
                                                                            );
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    });
                                                if clear_selected {
                                                    state.selected_pack_icon = None;
                                                }
                                            }
                                            if ui.small_button("Cancel").clicked() {
                                                state.selected_pack_icon = None;
                                            }
                                        });
                                    });
                                }
                            });
                        }
                    }

                    if let Some(del_id) = pack_to_delete {
                        if state.expanded_pack_id.as_deref() == Some(del_id.as_str()) {
                            state.expanded_pack_id = None;
                            state.pack_preview_textures.clear();
                            state.pack_preview_failed.clear();
                            state.selected_pack_icon = None;
                        }
                        if snapshot.connected {
                            self.send(
                                Command::DeleteIconPack {
                                    pack_id: del_id.clone(),
                                },
                                "Deleting icon pack…",
                            );
                            state.imported_packs.retain(|p| p.id != del_id);
                            state.packs_refresh_at =
                                Some(Instant::now() + Duration::from_millis(600));
                        } else if let Err(e) = wallpaper_core::delete_imported_icon_pack(&del_id) {
                            self.notice = format!("Delete failed: {e}");
                        } else {
                            state.imported_packs.retain(|p| p.id != del_id);
                            self.notice = "Deleted icon pack.".into();
                        }
                    }
                }
            });
        // Close Scene Gallery + Widgets ScrollArea
        });
    }
}
