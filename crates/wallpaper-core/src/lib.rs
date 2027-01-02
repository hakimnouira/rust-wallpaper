//! Platform-independent domain types for the wallpaper engine.

pub mod adaptive;
pub mod automation;
/// Blurred wallpaper-region backdrops for frosted cards.
pub mod backdrop;
pub mod brand_icons;
pub mod diagnostics;
pub mod eww_layout;
pub mod filter;
pub mod health;
pub mod i18n;
pub mod icon_packs;
pub mod icons;
pub mod import_preview;
pub mod layout_profiles;
pub mod library;
pub mod monitors;
pub mod online;
pub mod palette;
pub mod recommendations;
pub mod registration;
pub mod runtime;
pub mod scene_creator;
pub mod scene_pkg;
/// Multi-zone full-monitor widget scene presets.
pub mod scenes;
pub mod setup_export;
pub mod storage_cleanup;
pub mod supervisor;
pub mod system;
pub mod telemetry;
pub mod typography;
pub mod updater;
pub mod user_assets;
pub mod wallpaper_pack;
pub mod widget_packs;
pub mod widgets;
pub mod windhawk;
pub mod workshop;
pub mod zip_wallpaper;

pub use adaptive::{AdaptiveDecision, AdaptiveInput, AdaptiveResourceController};
pub use automation::{
    AutomationAction, AutomationEngine, AutomationRule, AutomationTrigger, FiredAutomationRule,
};
pub use diagnostics::{export_diagnostics_bundle, sanitize_diagnostic_text, DiagnosticsReport};
pub use eww_layout::{
    builtin_adi_nord_dashboard, builtin_axarva_sidebar, builtin_deskglaze_clock,
    builtin_deskglaze_workbench, builtin_eww_pack, builtin_tokyo_dashboard, custom_widgets_dir,
    export_eww_pack_html, html_widgets_dir, load_eww_pack, render_eww_pack_html, reset_eww_pack,
    resolve_eww_metric, resolve_eww_text, save_eww_pack, EwwNode, EwwPack, EwwStyle,
};
pub use filter::{
    AspectRatioFilter, CodecFilter, LibraryQuery, ResolutionFilter, SortDirection, SortKey,
    StatusFilter, WallpaperKindFilter,
};
pub use i18n::{LocaleFile, LocaleMeta, Translator};
pub use icon_packs::{
    delete_imported_icon_pack, import_icon_pack_archive, is_icon_pack_archive_ext,
    list_imported_icon_packs, match_icon_for_name, IconPackImportError, ImportedIconEntry,
    ImportedIconPack,
};
pub use import_preview::{inspect_import_candidate, ImportPreview};
pub use layout_profiles::{
    compute_topology_signature, find_matching_profile, MonitorLayoutProfile,
};
pub use library::{LibraryError, WallpaperLibrary};
pub use online::{
    detect_media_extension_from_magic_bytes, download_online_file,
    download_online_file_cancellable, ensure_stream_file, fetch_thumbnail_bytes,
    get_curated_live_streams, get_curated_video_wallpapers, is_network_stream_url,
    resolve_direct_video_url, resolve_web_media_info, resolve_web_media_info_with_cancel,
    resolve_web_media_info_with_policy, search_wallhaven, LiveStream, OnlineError, OnlineWallpaper,
    ResolvedWebMedia,
};
pub use palette::{color_distance, extract_palette_from_image, WallpaperPalette};
pub use recommendations::{recommend_wallpapers, WallpaperRecommendation};
pub use scene_creator::{create_custom_scene_bundle, SceneCreatorSpec, ScenePattern};
pub use scene_pkg::{
    classify_text_binding, compile_scene_pkg, is_scene_pkg_file, CompiledAudio, CompiledEffect,
    CompiledFont, CompiledObject, CompiledParticle, CompiledScene, CompiledSceneBundle,
    ScenePkgError, SceneUserSettings, WebRenderMode,
};
pub use scenes::default_scenes_dir;
use serde::{Deserialize, Serialize};
pub use setup_export::{
    match_portable_wallpaper, portable_filename, to_portable_playlists, PortableMonitorAssignment,
    PortablePlaylist, SetupBackup, SETUP_BACKUP_SCHEMA_VERSION,
};
use std::fmt;
use std::str::FromStr;
pub use storage_cleanup::{inspect_and_clean_storage, StorageCleanupReport};
pub use system::{expand_env_vars, is_web_url, system_tool};
pub use telemetry::{DriveUsage, MediaNowPlaying, SystemStats, TelemetrySampler, WeatherStats};
use thiserror::Error;
pub use updater::{
    check_github_release, download_update_asset, is_allowed_update_url, is_newer_version,
    parse_github_release_json, ReleaseInfo, UpdateCheckResult, DEFAULT_GITHUB_REPO,
};
use uuid::Uuid;
pub use wallpaper_pack::{
    export_wallpaper_pack, extract_wallpaper_pack, read_pack_manifest_from_zip,
    WallpaperPackManifest,
};
pub use widget_packs::{
    delete_imported_widget_pack, import_widget_pack_archive, imported_widgets_dir,
    is_widget_pack_archive_ext, list_imported_widget_packs, ImportedWidgetPack, WidgetPackKind,
};
pub use widgets::{
    default_mac_dock_items, ensure_widget_file, get_builtin_widgets, AppGroupWidgetConfig,
    AppShortcutEntry, DesktopWidgetConfig, DesktopWidgetKind, InteractiveWidget, MacDockConfig,
    MacDockPosition, MacTopBarConfig, TodoItem, WidgetBackdrop, WidgetOverlaySettings,
    WidgetRenderEngine, WidgetThemePreset,
};
pub use workshop::{
    detect_steam_and_wallpaper_engine, fetch_steam_workshop_items, find_steam_installations,
    find_steam_library_folders, get_curated_steam_workshop_items, import_workshop_folder,
    parse_workshop_directory, scan_wallpaper_engine_items, SteamEngineStatus,
    SteamWorkshopOnlineItem, WorkshopItem, WALLPAPER_ENGINE_APP_ID,
};
pub use zip_wallpaper::{
    clean_wallpaper_zip_title, extract_wallpaper_from_zip, extract_wallpaper_from_zip_to_scenes,
    is_zip_file, ExtractedZipWallpaper, ZipExtractError,
};

/// Stable identifier for an imported wallpaper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WallpaperId(pub Uuid);

impl WallpaperId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for WallpaperId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for WallpaperId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl FromStr for WallpaperId {
    type Err = uuid::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self(Uuid::parse_str(s)?))
    }
}

/// Supported wallpaper content kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperKind {
    Video,
    Web,
    Scene,
}

/// Hardware decoding acceleration options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareAcceleration {
    #[default]
    Auto,
    D3d11va,
    Dxva2,
    Disabled,
}

impl HardwareAcceleration {
    pub fn as_mpv_arg(&self) -> &'static str {
        match self {
            Self::Auto => "auto-safe",
            Self::D3d11va => "d3d11va",
            Self::Dxva2 => "dxva2",
            Self::Disabled => "no",
        }
    }
}

/// Video scaling and post-processing quality profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoQuality {
    #[default]
    Fast,
    Balanced,
    High,
}

impl VideoQuality {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "fast" | "eco" | "bilinear" => Some(Self::Fast),
            "balanced" | "spline36" => Some(Self::Balanced),
            "high" | "lanczos" | "ewa_lanczos" => Some(Self::High),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Balanced => "balanced",
            Self::High => "high",
        }
    }
}

/// How a wallpaper is scaled to fit the target display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperScaleMode {
    /// Smart orientation-aware scaling: fills when wallpaper and monitor
    /// orientations match (minimal crop, native sharpness), and fits cleanly
    /// without excessive zoom/blur when orientations differ (e.g. vertical on landscape).
    AutoFit,
    #[default]
    Fill,
    Fit,
    Stretch,
}

impl WallpaperScaleMode {
    pub const ALL: [Self; 4] = [Self::AutoFit, Self::Fill, Self::Fit, Self::Stretch];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::AutoFit => "auto_fit",
            Self::Fill => "fill",
            Self::Fit => "fit",
            Self::Stretch => "stretch",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AutoFit => "Auto-Fit",
            Self::Fill => "Fill",
            Self::Fit => "Fit",
            Self::Stretch => "Stretch",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto_fit" | "autofit" | "auto" => Some(Self::AutoFit),
            "fill" | "cover" | "crop" => Some(Self::Fill),
            "fit" | "contain" => Some(Self::Fit),
            "stretch" => Some(Self::Stretch),
            _ => None,
        }
    }
}

/// Returns the effective `(width, height)` after applying a clockwise rotation in degrees.
#[inline]
pub fn rotated_dimensions(width: u32, height: u32, rotation_deg: u32) -> (u32, u32) {
    match rotation_deg % 360 {
        90 | 270 => (height, width),
        _ => (width, height),
    }
}

/// Resolves [`WallpaperScaleMode::AutoFit`] into either `Fill` or `Fit` based on the
/// wallpaper's rotated aspect ratio vs. the target monitor dimensions.
///
/// - When the rotated wallpaper and monitor share the same orientation and aspect mismatch
///   is modest (`<= 1.35`, e.g. 16:9 on 16:9, 9:16 on a vertical 9:16 monitor, 16:10 on 16:9),
///   resolves to `Fill` so the wallpaper covers the screen edge-to-edge at native sharpness.
/// - When orientations differ (e.g. a rotated/vertical 9:16 wallpaper on a landscape 16:9
///   monitor, where `Fill` would zoom in ~3.16x and degrade image quality) or aspect mismatch
///   is extreme, resolves to `Fit` to preserve full sharpness and avoid heavy cropping.
pub fn resolve_effective_scale_mode(
    mode: WallpaperScaleMode,
    media_size: Option<(u32, u32)>,
    rotation_deg: u32,
    monitor_size: (u32, u32),
) -> WallpaperScaleMode {
    if mode != WallpaperScaleMode::AutoFit {
        return mode;
    }

    let (mon_w, mon_h) = monitor_size;
    if mon_w == 0 || mon_h == 0 {
        return WallpaperScaleMode::Fit;
    }

    if let Some((mw, mh)) = media_size.filter(|&(w, h)| w > 0 && h > 0) {
        let (eff_w, eff_h) = rotated_dimensions(mw, mh, rotation_deg);
        let src_aspect = eff_w as f64 / eff_h as f64;
        let mon_aspect = mon_w as f64 / mon_h as f64;
        let mismatch = (src_aspect / mon_aspect).max(mon_aspect / src_aspect);
        let same_orientation =
            (eff_w >= eff_h && mon_w >= mon_h) || (eff_h >= eff_w && mon_h >= mon_w);
        if same_orientation && mismatch <= 1.35 {
            WallpaperScaleMode::Fill
        } else {
            WallpaperScaleMode::Fit
        }
    } else {
        // Fallback when media dimensions are not yet known:
        // rotating 90Â°/270Â° on a landscape monitor is typically portrait-on-landscape -> Fit;
        // rotating 90Â°/270Â° on a vertical monitor is typically landscape-turned-vertical -> Fill.
        let is_transposed = matches!(rotation_deg % 360, 90 | 270);
        if is_transposed && mon_w > mon_h {
            WallpaperScaleMode::Fit
        } else {
            WallpaperScaleMode::Fill
        }
    }
}

/// Returns `true` when `path` points to a static raster image that can be
/// rendered directly by the native Win32/GDI host without spawning MPV.
pub fn is_static_image_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "bmp"
            )
        })
}

fn default_playback_speed_pct() -> u32 {
    100
}

/// Playback configuration settings for a wallpaper instance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaybackConfig {
    pub loop_playback: bool,
    pub mute: bool,
    pub volume: u32,
    pub hardware_acceleration: HardwareAcceleration,
    #[serde(default)]
    pub target_fps: Option<u32>,
    #[serde(default)]
    pub ram_budget_mb: Option<u32>,
    #[serde(default)]
    pub quality: VideoQuality,
    #[serde(default)]
    pub video_rotation: Option<u32>,
    #[serde(default = "default_playback_speed_pct")]
    pub playback_speed_pct: u32,
    #[serde(default)]
    pub scale_mode: WallpaperScaleMode,
    #[serde(default)]
    pub mute_on_battery: bool,
    #[serde(default)]
    pub mute_when_apps: Vec<String>,
    #[serde(default)]
    pub brightness: i32,
    #[serde(default)]
    pub contrast: i32,
    #[serde(default)]
    pub saturation: i32,
    #[serde(default)]
    pub gamma: i32,
    #[serde(default)]
    pub ab_loop_a_secs: Option<f64>,
    #[serde(default)]
    pub ab_loop_b_secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_dimensions: Option<(u32, u32)>,
}

impl Default for PlaybackConfig {
    fn default() -> Self {
        Self {
            loop_playback: true,
            mute: true,
            volume: 100,
            hardware_acceleration: HardwareAcceleration::Auto,
            target_fps: None,
            ram_budget_mb: None,
            quality: VideoQuality::Fast,
            video_rotation: None,
            playback_speed_pct: 100,
            scale_mode: WallpaperScaleMode::Fill,
            mute_on_battery: false,
            mute_when_apps: Vec::new(),
            brightness: 0,
            contrast: 0,
            saturation: 0,
            gamma: 0,
            ab_loop_a_secs: None,
            ab_loop_b_secs: None,
            source_dimensions: None,
        }
    }
}

impl PlaybackConfig {
    /// Returns `true` when this wallpaper should be muted given current power and foreground app state.
    pub fn effective_muted(&self, on_battery: bool, foreground_process: &str) -> bool {
        if self.mute || (self.mute_on_battery && on_battery) {
            return true;
        }
        let fg = foreground_process
            .trim()
            .trim_end_matches(".exe")
            .trim_end_matches(".EXE");
        if fg.is_empty() {
            return false;
        }
        self.mute_when_apps.iter().any(|app| {
            let norm = app.trim().trim_end_matches(".exe").trim_end_matches(".EXE");
            !norm.is_empty() && norm.eq_ignore_ascii_case(fg)
        })
    }
}

/// Physical orientation of a wallpaper asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperOrientation {
    #[default]
    Unknown,
    Horizontal, // Landscape (width > height)
    Vertical,   // Portrait (height > width)
    Square,     // width == height
}

impl WallpaperOrientation {
    pub fn display_label(&self) -> &'static str {
        match self {
            Self::Horizontal => "Horizontal (Landscape)",
            Self::Vertical => "Vertical (Portrait)",
            Self::Square => "Square",
            Self::Unknown => "Unknown",
        }
    }
}

/// Status of thumbnail generation and video metadata extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingStatus {
    Pending,
    Processing,
    #[default]
    Completed,
    Failed,
}

/// Helper function to classify video resolution into standard human-friendly categories.
pub fn categorize_resolution(width: u32, height: u32) -> &'static str {
    let min_dim = width.min(height);
    let max_dim = width.max(height);
    if max_dim >= 7680 || min_dim >= 4320 {
        "8K UHD"
    } else if max_dim >= 3840 || min_dim >= 2160 {
        "4K UHD"
    } else if max_dim >= 2560 || min_dim >= 1440 {
        "1440p QHD"
    } else if max_dim >= 1920 || min_dim >= 1080 {
        "1080p FHD"
    } else if max_dim >= 1280 || min_dim >= 720 {
        "720p HD"
    } else if max_dim >= 854 || min_dim >= 480 {
        "480p SD"
    } else {
        "SD"
    }
}

/// Metadata describing a wallpaper asset.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct WallpaperMetadata {
    pub title: String,
    pub source: String,
    pub duration_secs: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    #[serde(default)]
    pub aspect_ratio: Option<f64>,
    #[serde(default)]
    pub fps: Option<f64>,
    #[serde(default)]
    pub codec: Option<String>,
    #[serde(default)]
    pub file_size: Option<u64>,
    #[serde(default)]
    pub resolution_category: Option<String>,
    #[serde(default)]
    pub processing_state: ProcessingStatus,
    #[serde(default)]
    pub processing_error: Option<String>,
    pub thumbnail_path: Option<String>,
    #[serde(default)]
    pub source_mtime: Option<u64>,
    #[serde(default)]
    pub peak_ram_mb: Option<u32>,
    #[serde(default)]
    pub peak_cpu_percent: Option<f64>,
    #[serde(default)]
    pub is_favorite: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub collection: Option<String>,
    #[serde(default)]
    pub last_played_at: Option<i64>,
    #[serde(default)]
    pub dominant_color: Option<[u8; 3]>,
}

impl WallpaperMetadata {
    pub fn is_ready(&self) -> bool {
        self.processing_state == ProcessingStatus::Completed
    }

    pub fn is_failed(&self) -> bool {
        self.processing_state == ProcessingStatus::Failed
    }

    pub fn is_processing(&self) -> bool {
        matches!(
            self.processing_state,
            ProcessingStatus::Pending | ProcessingStatus::Processing
        )
    }

    pub fn orientation(&self) -> WallpaperOrientation {
        match (self.width, self.height) {
            (Some(w), Some(h)) if w > h => WallpaperOrientation::Horizontal,
            (Some(w), Some(h)) if h > w => WallpaperOrientation::Vertical,
            (Some(w), Some(h)) if w == h => WallpaperOrientation::Square,
            _ => WallpaperOrientation::Unknown,
        }
    }

    pub fn is_horizontal(&self) -> bool {
        self.orientation() == WallpaperOrientation::Horizontal
    }

    pub fn is_vertical(&self) -> bool {
        self.orientation() == WallpaperOrientation::Vertical
    }
}

/// Target time slot for daylight-aware or scheduled day/night playlists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleTimeSlot {
    #[default]
    AllDay,
    Daytime,   // 08:00 - 18:00
    Sunset,    // 18:00 - 22:00
    Nighttime, // 22:00 - 08:00
}

impl ScheduleTimeSlot {
    pub const ALL: [Self; 4] = [Self::AllDay, Self::Daytime, Self::Sunset, Self::Nighttime];

    pub fn label(self) -> &'static str {
        match self {
            Self::AllDay => "ðŸ”„ All-Day (Continuous)",
            Self::Daytime => "ðŸŒ… Daytime (08:00 - 18:00)",
            Self::Sunset => "ðŸŒ‡ Sunset / Evening (18:00 - 22:00)",
            Self::Nighttime => "ðŸŒ™ Night / OLED Dark (22:00 - 08:00)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::AllDay => "All-Day",
            Self::Daytime => "ðŸŒ… Daytime",
            Self::Sunset => "ðŸŒ‡ Sunset",
            Self::Nighttime => "ðŸŒ™ Night",
        }
    }

    pub fn is_active_now(self) -> bool {
        let hour = current_local_hour();
        match self {
            Self::AllDay => true,
            Self::Daytime => (8..18).contains(&hour),
            Self::Sunset => (18..22).contains(&hour),
            Self::Nighttime => !(8..22).contains(&hour),
        }
    }
}

/// Returns the current local hour of day (0..23).
pub fn current_local_hour() -> u32 {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct SystemTimeFields {
            w_year: u16,
            w_month: u16,
            w_day_of_week: u16,
            w_day: u16,
            w_hour: u16,
            w_minute: u16,
            w_second: u16,
            w_milliseconds: u16,
        }
        extern "system" {
            fn GetLocalTime(lp_system_time: *mut SystemTimeFields);
        }
        let mut st = SystemTimeFields {
            w_year: 0,
            w_month: 0,
            w_day_of_week: 0,
            w_day: 0,
            w_hour: 0,
            w_minute: 0,
            w_second: 0,
            w_milliseconds: 0,
        };
        unsafe { GetLocalTime(&mut st) };
        st.w_hour as u32
    }
    #[cfg(not(windows))]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        ((secs % 86400) / 3600) as u32
    }
}

/// A saved wallpaper playlist for sequential or randomized scheduled rotation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallpaperPlaylist {
    pub id: String,
    pub name: String,
    pub wallpaper_ids: Vec<WallpaperId>,
    pub interval_secs: u64,
    pub shuffle: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub time_slot: ScheduleTimeSlot,
}

impl WallpaperPlaylist {
    pub fn new(
        name: impl Into<String>,
        wallpaper_ids: Vec<WallpaperId>,
        interval_secs: u64,
        shuffle: bool,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            wallpaper_ids,
            interval_secs,
            shuffle,
            created_at: String::new(),
            time_slot: ScheduleTimeSlot::AllDay,
        }
    }
}

/// A wallpaper known to the local library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wallpaper {
    pub id: WallpaperId,
    pub kind: WallpaperKind,
    pub metadata: WallpaperMetadata,
    pub config: PlaybackConfig,
}

impl Wallpaper {
    pub fn new(title: impl Into<String>, source: impl Into<String>, kind: WallpaperKind) -> Self {
        let t = title.into();
        let s = source.into();
        Self {
            id: WallpaperId::new(),
            kind,
            metadata: WallpaperMetadata {
                title: t,
                source: s,
                duration_secs: None,
                width: None,
                height: None,
                aspect_ratio: None,
                fps: None,
                codec: None,
                file_size: None,
                resolution_category: None,
                processing_state: ProcessingStatus::Pending,
                processing_error: None,
                thumbnail_path: None,
                source_mtime: None,
                peak_ram_mb: None,
                peak_cpu_percent: None,
                is_favorite: false,
                tags: Vec::new(),
                collection: None,
                last_played_at: None,
                dominant_color: None,
            },
            config: PlaybackConfig::default(),
        }
    }

    #[inline]
    pub fn title(&self) -> &str {
        &self.metadata.title
    }

    #[inline]
    pub fn source(&self) -> &str {
        &self.metadata.source
    }

    /// Returns the visual orientation of this wallpaper taking user rotation into account.
    pub fn effective_orientation(&self) -> WallpaperOrientation {
        let rot = self.config.video_rotation.unwrap_or(0) % 360;
        let is_transposed = rot == 90 || rot == 270;
        match self.metadata.orientation() {
            WallpaperOrientation::Horizontal if is_transposed => WallpaperOrientation::Vertical,
            WallpaperOrientation::Vertical if is_transposed => WallpaperOrientation::Horizontal,
            other => other,
        }
    }

    #[inline]
    pub fn is_effective_vertical(&self) -> bool {
        self.effective_orientation() == WallpaperOrientation::Vertical
    }

    #[inline]
    pub fn is_effective_horizontal(&self) -> bool {
        self.effective_orientation() == WallpaperOrientation::Horizontal
    }

    /// Computes the rotation angle (0Â° or 90Â°) needed to make this wallpaper
    /// match the requested orientation (`want_vertical`), accounting for its
    /// native dimensions so already-vertical media is not rotated sideways.
    pub fn rotation_for_target_orientation(&self, want_vertical: bool) -> u32 {
        let native_vertical = self.metadata.is_vertical();
        if native_vertical == want_vertical {
            0
        } else {
            90
        }
    }
}

/// Explicit reasons why wallpaper playback may be suspended.
/// Multiple reasons can coexist simultaneously (e.g. UserPaused while SessionLocked).
/// A player will only resume when its set of active suspension reasons is completely empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuspensionReason {
    /// Manually paused by user or IPC command.
    UserPaused,
    /// Paused due to a foreground fullscreen window or game.
    FullscreenApplication,
    /// Paused because the Windows workstation session is locked.
    SessionLocked,
    /// Paused because display monitors are powered off or in low-power standby.
    DisplayPoweredOff,
    /// Paused due to system power suspend / sleep.
    SystemSuspended,
    /// Paused due to an active runtime or player failure.
    RuntimeError,
    /// Paused to conserve laptop battery power.
    BatterySaver,
}

impl SuspensionReason {
    /// Every reason, in the fixed order used for deterministic reporting.
    pub const ALL: [SuspensionReason; 7] = [
        SuspensionReason::UserPaused,
        SuspensionReason::FullscreenApplication,
        SuspensionReason::SessionLocked,
        SuspensionReason::DisplayPoweredOff,
        SuspensionReason::SystemSuspended,
        SuspensionReason::RuntimeError,
        SuspensionReason::BatterySaver,
    ];

    /// Stable snake_case name, identical to the serde representation.
    pub fn as_str(self) -> &'static str {
        match self {
            SuspensionReason::UserPaused => "user_paused",
            SuspensionReason::FullscreenApplication => "fullscreen_application",
            SuspensionReason::SessionLocked => "session_locked",
            SuspensionReason::DisplayPoweredOff => "display_powered_off",
            SuspensionReason::SystemSuspended => "system_suspended",
            SuspensionReason::RuntimeError => "runtime_error",
            SuspensionReason::BatterySaver => "battery_saver",
        }
    }
}

/// A container tracking active suspension reasons for a wallpaper player.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SuspensionFlags {
    reasons: std::collections::HashSet<SuspensionReason>,
}

impl SuspensionFlags {
    pub fn new() -> Self {
        Self {
            reasons: std::collections::HashSet::new(),
        }
    }

    /// Adds a suspension reason. Returns true if it was newly added.
    pub fn add(&mut self, reason: SuspensionReason) -> bool {
        self.reasons.insert(reason)
    }

    /// Removes a suspension reason. Returns true if it was removed.
    pub fn remove(&mut self, reason: SuspensionReason) -> bool {
        self.reasons.remove(&reason)
    }

    /// Returns true if any suspension reason requires the player to be suspended.
    pub fn is_suspended(&self) -> bool {
        !self.reasons.is_empty()
    }

    /// Returns true if a specific suspension reason is currently active.
    pub fn contains(&self, reason: SuspensionReason) -> bool {
        self.reasons.contains(&reason)
    }

    /// Clears all suspension reasons.
    pub fn clear(&mut self) {
        self.reasons.clear();
    }

    /// Returns the active reasons in the fixed [`SuspensionReason::ALL`] order.
    pub fn active_reasons(&self) -> Vec<SuspensionReason> {
        SuspensionReason::ALL
            .into_iter()
            .filter(|reason| self.reasons.contains(reason))
            .collect()
    }
}

/// Runtime state reported by a player process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackState {
    Starting,
    Playing,
    Paused,
    Stopped,
    Failed,
}

/// What the most relevant window on a monitor looks like, ordered by how strongly
/// it suggests the wallpaper is hidden or the user is busy with something demanding.
///
/// The derived `Ord` is load-bearing: a policy pauses when the observed kind is
/// `>=` its threshold, so the declaration order below is the severity order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForegroundKind {
    /// Nothing relevant: empty desktop, shell/taskbar/Start, or our own windows.
    None,
    /// An ordinary window that does not fill the monitor.
    Normal,
    /// A maximized window that keeps its normal chrome (title bar / frame).
    /// Typical productivity app: browser, editor, file manager.
    Maximized,
    /// A window covering the whole monitor with its chrome stripped, or a
    /// recognised game-engine window: borderless-fullscreen games, F11 video.
    BorderlessFullscreen,
    /// Exclusive / Direct3D fullscreen, as reported by the shell itself.
    ExclusiveFullscreen,
}

/// Performance profiles governing resource usage and playback pause triggers.
///
/// | Profile     | Pauses for foreground...                | pause / resume debounce | poll   |
/// |-------------|------------------------------------------|-------------------------|--------|
/// | Eco         | maximized, borderless, exclusive         | 1000 ms / 2000 ms       | 500 ms |
/// | Balanced    | borderless, exclusive                    |  500 ms / 1500 ms       | 250 ms |
/// | Performance | exclusive fullscreen only                |  300 ms /  750 ms       | 200 ms |
///
/// All profiles pause for session lock, display power-off and system suspend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerformanceProfile {
    /// Aggressive pause behavior: pauses on any maximized or fullscreen window and
    /// polls the foreground window less often.
    Eco,
    /// Default profile: pauses during borderless/exclusive fullscreen applications and
    /// games but keeps playing behind ordinary maximized productivity apps.
    #[default]
    Balanced,
    /// Maximizes uptime: keeps playing behind maximized and borderless apps and only
    /// pauses for exclusive fullscreen (or the session/power events every profile honours).
    Performance,
    /// User-customized FPS, cache budgets, and scene render scale.
    Custom,
}

impl PerformanceProfile {
    /// Parses a profile name as typed on a CLI or control channel.
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "eco" => Some(Self::Eco),
            "balanced" | "default" => Some(Self::Balanced),
            "performance" | "perf" => Some(Self::Performance),
            "custom" | "manual" => Some(Self::Custom),
            _ => None,
        }
    }
}

/// Policy configuration controlling when wallpaper playback automatically pauses or resumes.
///
/// This type only describes *decisions*; it knows nothing about MPV or Win32.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaybackPolicy {
    /// Active performance profile.
    pub profile: PerformanceProfile,
    /// Lowest [`ForegroundKind`] that suspends a monitor, or `None` to never suspend
    /// for foreground windows.
    pub foreground_pause_threshold: Option<ForegroundKind>,
    /// Whether to pause when the workstation is locked.
    pub pause_on_lock: bool,
    /// Whether to pause while display(s) are powered off.
    pub pause_on_display_power_off: bool,
    /// Whether to pause while the system is suspended / sleeping.
    pub pause_on_system_suspend: bool,
    /// Whether to pause playback when running on laptop battery.
    pub pause_on_battery: bool,
    /// Whether to adaptively lower FPS and scene render scale under battery/load/RAM pressure.
    #[serde(default)]
    pub adaptive_resource_mode: bool,
    /// How long a foreground condition must hold before playback is paused.
    pub pause_debounce_millis: u64,
    /// How long the condition must stay cleared before playback resumes.
    /// Longer than the pause delay so alt-tabbing does not oscillate.
    pub resume_debounce_millis: u64,
    /// How often the foreground window is sampled.
    pub poll_interval_millis: u64,
}

impl Default for PlaybackPolicy {
    fn default() -> Self {
        Self::for_profile(PerformanceProfile::Balanced)
    }
}

impl PlaybackPolicy {
    pub fn for_profile(profile: PerformanceProfile) -> Self {
        let (threshold, pause_ms, resume_ms, poll_ms) = match profile {
            PerformanceProfile::Eco => (ForegroundKind::Maximized, 1000, 2000, 500),
            PerformanceProfile::Balanced | PerformanceProfile::Custom => {
                (ForegroundKind::BorderlessFullscreen, 500, 1500, 250)
            }
            PerformanceProfile::Performance => (ForegroundKind::ExclusiveFullscreen, 300, 750, 200),
        };
        Self {
            profile,
            foreground_pause_threshold: Some(threshold),
            pause_on_lock: true,
            pause_on_display_power_off: true,
            pause_on_system_suspend: true,
            pause_on_battery: matches!(profile, PerformanceProfile::Eco),
            adaptive_resource_mode: false,
            pause_debounce_millis: pause_ms,
            resume_debounce_millis: resume_ms,
            poll_interval_millis: poll_ms,
        }
    }

    /// Returns true when a foreground window of this kind should suspend its monitor.
    pub fn pauses_for(&self, kind: ForegroundKind) -> bool {
        match self.foreground_pause_threshold {
            Some(threshold) => kind != ForegroundKind::None && kind >= threshold,
            None => false,
        }
    }
}

/// How aggressively foreground windows suspend wallpaper playback.
///
/// This is a user-facing override layered on top of a performance profile: the
/// profile still controls debounce timing and polling, while this decides which
/// foreground windows are "important enough" to pause for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FullscreenPauseMode {
    /// Never pause because of foreground windows.
    Never,
    /// Pause only for exclusive/Direct3D fullscreen windows.
    ExclusiveOnly,
    /// Pause for borderless and exclusive fullscreen. Default for Balanced.
    #[default]
    Fullscreen,
    /// Also pause for ordinary maximized windows. Default for Eco.
    MaximizedAndFullscreen,
}

impl FullscreenPauseMode {
    pub const ALL: [Self; 4] = [
        Self::Never,
        Self::ExclusiveOnly,
        Self::Fullscreen,
        Self::MaximizedAndFullscreen,
    ];

    /// Threshold used by [`PlaybackPolicy::pauses_for`].
    pub fn threshold(self) -> Option<ForegroundKind> {
        match self {
            Self::Never => None,
            Self::ExclusiveOnly => Some(ForegroundKind::ExclusiveFullscreen),
            Self::Fullscreen => Some(ForegroundKind::BorderlessFullscreen),
            Self::MaximizedAndFullscreen => Some(ForegroundKind::Maximized),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::ExclusiveOnly => "exclusive_only",
            Self::Fullscreen => "fullscreen",
            Self::MaximizedAndFullscreen => "maximized_and_fullscreen",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "never" | "off" | "none" => Some(Self::Never),
            "exclusive" | "exclusive_only" => Some(Self::ExclusiveOnly),
            "fullscreen" | "borderless" | "default" => Some(Self::Fullscreen),
            "maximized" | "maximized_and_fullscreen" | "aggressive" => {
                Some(Self::MaximizedAndFullscreen)
            }
            _ => None,
        }
    }
}

/// Explicit, persistent playback automation settings.
///
/// These are deliberately separate from [`PerformanceProfile`]: a profile picks
/// sane debounce/poll timings, while these settings let a user say "never pause
/// for fullscreen" or "keep playing while the display is off" without giving up
/// the rest of the profile.
/// Transition style when switching wallpapers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperTransition {
    #[default]
    None,
    Fade,
    Dim,
    BriefPause,
}

impl WallpaperTransition {
    pub const ALL: [Self; 4] = [Self::None, Self::Fade, Self::Dim, Self::BriefPause];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None (Instant)",
            Self::Fade => "Fade",
            Self::Dim => "Dim & Switch",
            Self::BriefPause => "Brief Pause",
        }
    }
}

/// Accessibility preferences for motion, contrast, and quick pause.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccessibilitySettings {
    pub reduced_motion: bool,
    pub lower_contrast: bool,
    pub motion_intensity: f32,
    pub quick_pause_all: bool,
}

impl Default for AccessibilitySettings {
    fn default() -> Self {
        Self {
            reduced_motion: false,
            lower_contrast: false,
            motion_intensity: 1.0,
            quick_pause_all: false,
        }
    }
}

fn default_transition_duration_ms() -> u32 {
    350
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackSettings {
    pub fullscreen_pause: FullscreenPauseMode,
    pub pause_on_lock: bool,
    pub pause_on_display_off: bool,
    pub pause_on_suspend: bool,
    #[serde(default)]
    pub pause_on_battery: bool,
    #[serde(default)]
    pub adaptive_resource_mode: bool,
    #[serde(default)]
    pub transition: WallpaperTransition,
    #[serde(default = "default_transition_duration_ms")]
    pub transition_duration_ms: u32,
}

impl Default for PlaybackSettings {
    fn default() -> Self {
        Self {
            fullscreen_pause: FullscreenPauseMode::Fullscreen,
            pause_on_lock: true,
            pause_on_display_off: true,
            pause_on_suspend: true,
            pause_on_battery: false,
            adaptive_resource_mode: false,
            transition: WallpaperTransition::None,
            transition_duration_ms: default_transition_duration_ms(),
        }
    }
}

impl PlaybackSettings {
    /// Reads the effective settings back out of a policy, so custom policies keep
    /// their behavior when a profile is switched later.
    pub fn from_policy(policy: &PlaybackPolicy) -> Self {
        let fullscreen_pause = match policy.foreground_pause_threshold {
            None => FullscreenPauseMode::Never,
            Some(ForegroundKind::ExclusiveFullscreen) => FullscreenPauseMode::ExclusiveOnly,
            Some(ForegroundKind::Maximized) => FullscreenPauseMode::MaximizedAndFullscreen,
            Some(_) => FullscreenPauseMode::Fullscreen,
        };
        Self {
            fullscreen_pause,
            pause_on_lock: policy.pause_on_lock,
            pause_on_display_off: policy.pause_on_display_power_off,
            pause_on_suspend: policy.pause_on_system_suspend,
            pause_on_battery: policy.pause_on_battery,
            adaptive_resource_mode: policy.adaptive_resource_mode,
            transition: WallpaperTransition::None,
            transition_duration_ms: default_transition_duration_ms(),
        }
    }

    /// Applies these overrides to a policy without changing its timing knobs.
    pub fn apply_to(self, policy: &mut PlaybackPolicy) {
        policy.foreground_pause_threshold = self.fullscreen_pause.threshold();
        policy.pause_on_lock = self.pause_on_lock;
        policy.pause_on_display_power_off = self.pause_on_display_off;
        policy.pause_on_system_suspend = self.pause_on_suspend;
        policy.pause_on_battery = self.pause_on_battery;
        policy.adaptive_resource_mode = self.adaptive_resource_mode;
    }
}

/// Measured memory usage of one active player for shared RAM budget allocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivePlayerRamUsage {
    pub device: String,
    pub is_mpv: bool,
    pub measured_ram_mb: u32,
}

/// Allocates per-player MPV demuxer video cache budgets (in MB) across active players
/// while accounting for measured non-MPV player RAM (scenes/web) and MPV process overhead.
///
/// This is a best-effort budget: when `total_ram_budget_mb` is tight, MPV cache shrinks
/// down to 4 MB (or 0 MB if overhead alone exhausts the budget) rather than forcing a 16 MB floor.
pub fn allocate_mpv_cache_budgets_mb(
    video_cache_cap_mb: Option<u32>,
    total_ram_budget_mb: Option<u32>,
    players: &[ActivePlayerRamUsage],
) -> Vec<(String, Option<u32>)> {
    let mpv_count = players.iter().filter(|p| p.is_mpv).count() as u32;
    let non_mpv_ram_mb: u32 = players
        .iter()
        .filter(|p| !p.is_mpv)
        .map(|p| p.measured_ram_mb)
        .fold(0u32, u32::saturating_add);

    let per_mpv_share = total_ram_budget_mb.filter(|&v| v > 0).map(|total| {
        if mpv_count == 0 {
            return 0;
        }
        let remaining_for_mpv = total.saturating_sub(non_mpv_ram_mb);
        let per_player_total = remaining_for_mpv / mpv_count;
        // Reserve ~28 MB per MPV child process for decoder/runtime working set.
        if per_player_total <= 28 {
            if per_player_total >= 16 {
                4
            } else {
                0
            }
        } else {
            (per_player_total - 28).max(4)
        }
    });

    players
        .iter()
        .map(|p| {
            if !p.is_mpv {
                return (p.device.clone(), None);
            }
            let budget = match (video_cache_cap_mb.filter(|&v| v > 0), per_mpv_share) {
                (Some(cap), Some(share)) => Some(cap.min(share)),
                (Some(cap), None) => Some(cap),
                (None, Some(share)) => Some(share),
                (None, None) => None,
            };
            (p.device.clone(), budget)
        })
        .collect()
}

/// Computes the per-player MPV demuxer video cache budget (MB) when a global shared
/// wallpaper RAM budget (`total_ram_budget_mb`) and/or a per-player `video_cache_mb` cap
/// is configured across `active_players`.
pub fn effective_per_player_cache_mb(
    video_cache_mb: Option<u32>,
    total_ram_budget_mb: Option<u32>,
    active_players: usize,
) -> Option<u32> {
    let count = active_players.max(1);
    let synthetic: Vec<ActivePlayerRamUsage> = (0..count)
        .map(|i| ActivePlayerRamUsage {
            device: format!("display-{i}"),
            is_mpv: true,
            measured_ram_mb: 0,
        })
        .collect();
    allocate_mpv_cache_budgets_mb(video_cache_mb, total_ram_budget_mb, &synthetic)
        .into_iter()
        .next()
        .and_then(|(_, b)| b)
}

/// Estimates GPU framebuffer/swapchain memory (in bytes) for a display surface.
pub fn estimate_framebuffer_bytes(
    width: u32,
    height: u32,
    render_scale: f32,
    is_scene: bool,
) -> u64 {
    let base_pixels = (width as u64).saturating_mul(height as u64);
    if base_pixels == 0 {
        return 0;
    }
    if is_scene {
        // Double-buffered RGBA8 swapchain + optional scaled offscreen FBO.
        let swapchain = base_pixels.saturating_mul(4).saturating_mul(2);
        let scale = render_scale.clamp(0.5, 1.0) as f64;
        if scale < 0.999 {
            let scaled_w = ((width as f64) * scale).round().max(1.0) as u64;
            let scaled_h = ((height as f64) * scale).round().max(1.0) as u64;
            swapchain.saturating_add(scaled_w.saturating_mul(scaled_h).saturating_mul(4))
        } else {
            swapchain
        }
    } else {
        // Triple-buffered RGBA8/NV12 presentation surfaces for hardware video decode.
        base_pixels.saturating_mul(4).saturating_mul(3)
    }
}

/// Runtime telemetry captured for an active player.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerTelemetry {
    pub device_name: String,
    pub active_decoder: String,
    pub state: PlaybackState,
    pub memory_working_set_bytes: u64,
    pub uptime_secs: u64,
    pub video_width: Option<u32>,
    pub video_height: Option<u32>,
    pub video_fps: Option<f64>,
    pub gpu_context: Option<String>,
}

/// Errors returned by platform/runtime operations.
#[derive(Debug, Error)]
pub enum WallpaperError {
    #[error("operation is not supported on this platform")]
    UnsupportedPlatform,
    #[error("wallpaper not found: {0}")]
    NotFound(String),
    #[error("invalid wallpaper source: {0}")]
    InvalidSource(String),
    #[error("player failed: {0}")]
    Player(String),
    #[error("library error: {0}")]
    Library(#[from] LibraryError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallpaper_has_unique_id_and_preserves_metadata() {
        let first = Wallpaper::new("First", "wallpapers/first.mp4", WallpaperKind::Video);
        let second = Wallpaper::new("Second", "wallpapers/second.mp4", WallpaperKind::Video);

        assert_ne!(first.id, second.id);
        assert_eq!(first.title(), "First");
        assert_eq!(first.source(), "wallpapers/first.mp4");
        assert_eq!(first.kind, WallpaperKind::Video);
        assert!(first.config.loop_playback);
    }

    #[test]
    fn test_suspension_flags_coexistence() {
        let mut flags = SuspensionFlags::new();
        assert!(!flags.is_suspended());

        // Lock session
        flags.add(SuspensionReason::SessionLocked);
        assert!(flags.is_suspended());
        assert!(flags.contains(SuspensionReason::SessionLocked));

        // User manually pauses while locked
        flags.add(SuspensionReason::UserPaused);
        assert!(flags.is_suspended());

        // Session unlocks
        flags.remove(SuspensionReason::SessionLocked);
        // Must remain suspended because UserPaused is still active!
        assert!(flags.is_suspended());
        assert!(flags.contains(SuspensionReason::UserPaused));

        // Fullscreen app launches
        flags.add(SuspensionReason::FullscreenApplication);
        assert!(flags.is_suspended());

        // Display powers off
        flags.add(SuspensionReason::DisplayPoweredOff);

        // Display powers on
        flags.remove(SuspensionReason::DisplayPoweredOff);
        assert!(flags.is_suspended());

        // Fullscreen app closes
        flags.remove(SuspensionReason::FullscreenApplication);
        assert!(flags.is_suspended()); // Still UserPaused

        // User resumes
        flags.remove(SuspensionReason::UserPaused);
        assert!(!flags.is_suspended()); // Now fully resumed!
    }

    #[test]
    fn playback_state_serializes_with_stable_names() {
        assert_eq!(serde_json_name(PlaybackState::Playing), "\"playing\"");
    }

    #[test]
    fn profiles_pause_for_documented_foreground_kinds() {
        use ForegroundKind::*;
        let eco = PlaybackPolicy::for_profile(PerformanceProfile::Eco);
        let balanced = PlaybackPolicy::for_profile(PerformanceProfile::Balanced);
        let perf = PlaybackPolicy::for_profile(PerformanceProfile::Performance);

        // (kind, eco, balanced, performance)
        let table = [
            (None, false, false, false),
            (Normal, false, false, false),
            (Maximized, true, false, false),
            (BorderlessFullscreen, true, true, false),
            (ExclusiveFullscreen, true, true, true),
        ];
        for (kind, e, b, p) in table {
            assert_eq!(eco.pauses_for(kind), e, "eco {kind:?}");
            assert_eq!(balanced.pauses_for(kind), b, "balanced {kind:?}");
            assert_eq!(perf.pauses_for(kind), p, "performance {kind:?}");
        }
    }

    #[test]
    fn profiles_have_ordered_debounce_and_polling() {
        let eco = PlaybackPolicy::for_profile(PerformanceProfile::Eco);
        let balanced = PlaybackPolicy::for_profile(PerformanceProfile::Balanced);
        let perf = PlaybackPolicy::for_profile(PerformanceProfile::Performance);

        for p in [&eco, &balanced, &perf] {
            assert!(p.pause_on_lock && p.pause_on_display_power_off && p.pause_on_system_suspend);
            assert!(
                p.resume_debounce_millis > p.pause_debounce_millis,
                "resume must be slower than pause to damp oscillation"
            );
        }
        assert!(eco.pause_debounce_millis > balanced.pause_debounce_millis);
        assert!(balanced.pause_debounce_millis > perf.pause_debounce_millis);
        assert!(eco.poll_interval_millis > balanced.poll_interval_millis);
        assert!(balanced.poll_interval_millis > perf.poll_interval_millis);
    }

    #[test]
    fn foreground_kind_order_is_severity_order() {
        use ForegroundKind::*;
        assert!(None < Normal && Normal < Maximized);
        assert!(Maximized < BorderlessFullscreen && BorderlessFullscreen < ExclusiveFullscreen);
    }

    #[test]
    fn profile_names_parse() {
        assert_eq!(
            PerformanceProfile::parse("ECO"),
            Some(PerformanceProfile::Eco)
        );
        assert_eq!(
            PerformanceProfile::parse(" perf "),
            Some(PerformanceProfile::Performance)
        );
        assert_eq!(
            PerformanceProfile::parse("balanced"),
            Some(PerformanceProfile::Balanced)
        );
        assert_eq!(
            PerformanceProfile::parse("custom"),
            Some(PerformanceProfile::Custom)
        );
        assert_eq!(PerformanceProfile::parse("turbo"), Option::None);
    }

    #[test]
    fn global_ram_budget_splits_per_player_cache_and_estimates_framebuffers() {
        assert_eq!(effective_per_player_cache_mb(Some(128), None, 2), Some(128));
        // 512 MB across 2 players -> 256 - 28 = 228 MB, capped by 128 MB video cache -> 128 MB
        assert_eq!(
            effective_per_player_cache_mb(Some(128), Some(512), 2),
            Some(128)
        );
        // 256 MB across 3 players -> 85 - 28 = 57 MB < 128 MB
        assert_eq!(
            effective_per_player_cache_mb(Some(128), Some(256), 3),
            Some(57)
        );
        // Very tight budget (64 MB across 4 players = 16 MB each) shrinks to 4 MB instead of 16 MB floor
        assert_eq!(effective_per_player_cache_mb(None, Some(64), 4), Some(4));
        // Extremely tight budget (32 MB across 4 players = 8 MB each) drops cache to 0 MB
        assert_eq!(effective_per_player_cache_mb(None, Some(32), 4), Some(0));

        // Mixed video + scene players: scene RAM is subtracted before dividing remaining budget among MPV players
        let mixed = vec![
            ActivePlayerRamUsage {
                device: "DISPLAY1".into(),
                is_mpv: false,
                measured_ram_mb: 180,
            },
            ActivePlayerRamUsage {
                device: "DISPLAY2".into(),
                is_mpv: true,
                measured_ram_mb: 60,
            },
            ActivePlayerRamUsage {
                device: "DISPLAY3".into(),
                is_mpv: true,
                measured_ram_mb: 60,
            },
        ];
        // 300 - 180 = 120 MB for 2 MPV -> 60 MB each - 28 MB overhead = 32 MB cache
        let allocs = allocate_mpv_cache_budgets_mb(Some(128), Some(300), &mixed);
        assert_eq!(allocs[0], ("DISPLAY1".into(), None));
        assert_eq!(allocs[1], ("DISPLAY2".into(), Some(32)));
        assert_eq!(allocs[2], ("DISPLAY3".into(), Some(32)));

        let fb_full = estimate_framebuffer_bytes(1920, 1080, 1.0, true);
        let fb_scaled = estimate_framebuffer_bytes(1920, 1080, 0.75, true);
        assert!(fb_scaled > fb_full);
        assert_eq!(
            estimate_framebuffer_bytes(1920, 1080, 1.0, false),
            1920 * 1080 * 4 * 3
        );
    }

    #[test]
    fn test_effective_orientation_rotation() {
        let mut wp = Wallpaper::new("Landscape Test", "video.mp4", WallpaperKind::Video);
        wp.metadata.width = Some(1920);
        wp.metadata.height = Some(1080);
        assert_eq!(wp.metadata.orientation(), WallpaperOrientation::Horizontal);
        assert!(wp.is_effective_horizontal());
        assert!(!wp.is_effective_vertical());

        // Rotate 90Â° -> becomes effective vertical
        wp.config.video_rotation = Some(90);
        assert_eq!(wp.effective_orientation(), WallpaperOrientation::Vertical);
        assert!(wp.is_effective_vertical());
        assert!(!wp.is_effective_horizontal());

        // Rotate 180Â° -> remains effective horizontal
        wp.config.video_rotation = Some(180);
        assert_eq!(wp.effective_orientation(), WallpaperOrientation::Horizontal);
        assert!(wp.is_effective_horizontal());

        // Rotate 270Â° -> becomes effective vertical
        wp.config.video_rotation = Some(270);
        assert_eq!(wp.effective_orientation(), WallpaperOrientation::Vertical);
        assert!(wp.is_effective_vertical());

        // Reset to 0Â° -> back to horizontal
        wp.config.video_rotation = Some(0);
        assert_eq!(wp.effective_orientation(), WallpaperOrientation::Horizontal);
        assert!(wp.is_effective_horizontal());
    }

    #[test]
    fn active_reasons_are_reported_in_fixed_order() {
        let mut flags = SuspensionFlags::new();
        flags.add(SuspensionReason::RuntimeError);
        flags.add(SuspensionReason::UserPaused);
        flags.add(SuspensionReason::DisplayPoweredOff);
        assert_eq!(
            flags.active_reasons(),
            vec![
                SuspensionReason::UserPaused,
                SuspensionReason::DisplayPoweredOff,
                SuspensionReason::RuntimeError
            ]
        );
    }

    #[test]
    fn playback_config_serde_defaults_and_static_image_detection() {
        let legacy_json = r#"{
            "loop_playback": true,
            "mute": true,
            "volume": 80,
            "hardware_acceleration": "auto"
        }"#;
        let parsed: PlaybackConfig = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.playback_speed_pct, 100);
        assert_eq!(parsed.scale_mode, WallpaperScaleMode::Fill);

        assert!(is_static_image_path(std::path::Path::new("wall.PNG")));
        assert!(is_static_image_path(std::path::Path::new("wall.jpg")));
        assert!(is_static_image_path(std::path::Path::new("wall.webp")));
        assert!(!is_static_image_path(std::path::Path::new("loop.mp4")));
        assert!(!is_static_image_path(std::path::Path::new("anim.gif")));
    }

    #[test]
    fn auto_fit_resolves_sharp_mode_for_rotated_and_vertical_wallpapers() {
        // Landscape 16:9 rotated 90Â° -> vertical 9:16 on landscape 16:9 monitor => Fit (no 3.16x zoom blur)
        assert_eq!(
            resolve_effective_scale_mode(
                WallpaperScaleMode::AutoFit,
                Some((1920, 1080)),
                90,
                (1920, 1080),
            ),
            WallpaperScaleMode::Fit
        );
        // Landscape 16:9 rotated 90Â° -> vertical 9:16 on vertical 9:16 monitor => Fill (1:1 sharp)
        assert_eq!(
            resolve_effective_scale_mode(
                WallpaperScaleMode::AutoFit,
                Some((1920, 1080)),
                90,
                (1080, 1920),
            ),
            WallpaperScaleMode::Fill
        );
        // Portrait 9:16 unrotated on vertical 9:16 monitor => Fill
        assert_eq!(
            resolve_effective_scale_mode(
                WallpaperScaleMode::AutoFit,
                Some((1080, 1920)),
                0,
                (1080, 1920),
            ),
            WallpaperScaleMode::Fill
        );
        // Portrait 9:16 unrotated on landscape 16:9 monitor => Fit
        assert_eq!(
            resolve_effective_scale_mode(
                WallpaperScaleMode::AutoFit,
                Some((1080, 1920)),
                0,
                (1920, 1080),
            ),
            WallpaperScaleMode::Fit
        );
        // Explicit Fill / Fit / Stretch are never overridden
        assert_eq!(
            resolve_effective_scale_mode(
                WallpaperScaleMode::Fill,
                Some((1080, 1920)),
                0,
                (1920, 1080),
            ),
            WallpaperScaleMode::Fill
        );
        // Unknown media dimensions + 90Â° rotation on landscape monitor => Fit
        assert_eq!(
            resolve_effective_scale_mode(WallpaperScaleMode::AutoFit, None, 90, (1920, 1080)),
            WallpaperScaleMode::Fit
        );
        // Unknown media dimensions + 90Â° rotation on vertical monitor => Fill
        assert_eq!(
            resolve_effective_scale_mode(WallpaperScaleMode::AutoFit, None, 90, (1080, 1920)),
            WallpaperScaleMode::Fill
        );
    }

    #[test]
    fn rotation_for_target_orientation_respects_native_aspect() {
        let mut landscape = Wallpaper::new("L", "l.mp4", WallpaperKind::Video);
        landscape.metadata.width = Some(1920);
        landscape.metadata.height = Some(1080);
        assert_eq!(landscape.rotation_for_target_orientation(true), 90);
        assert_eq!(landscape.rotation_for_target_orientation(false), 0);

        let mut portrait = Wallpaper::new("P", "p.mp4", WallpaperKind::Video);
        portrait.metadata.width = Some(1080);
        portrait.metadata.height = Some(1920);
        assert_eq!(portrait.rotation_for_target_orientation(true), 0);
        assert_eq!(portrait.rotation_for_target_orientation(false), 90);
    }

    fn serde_json_name(state: PlaybackState) -> String {
        match state {
            PlaybackState::Starting => "\"starting\"".into(),
            PlaybackState::Playing => "\"playing\"".into(),
            PlaybackState::Paused => "\"paused\"".into(),
            PlaybackState::Stopped => "\"stopped\"".into(),
            PlaybackState::Failed => "\"failed\"".into(),
        }
    }
}
