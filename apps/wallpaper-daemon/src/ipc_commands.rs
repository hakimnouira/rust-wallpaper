#![cfg(windows)]

use super::*;
use wallpaper_core::{FullscreenPauseMode, PlaybackSettings};

const FULLSCREEN_PAUSE_KEY: &str = "fullscreen_pause_mode";
const PAUSE_ON_LOCK_KEY: &str = "pause_on_lock";
const PAUSE_ON_DISPLAY_OFF_KEY: &str = "pause_on_display_off";
const PAUSE_ON_SUSPEND_KEY: &str = "pause_on_suspend";
const PAUSE_ON_BATTERY_KEY: &str = "playback.pause_on_battery";
const ADAPTIVE_RESOURCE_MODE_KEY: &str = "playback.adaptive_resource_mode";
const TOTAL_RAM_BUDGET_KEY: &str = "total_ram_budget_mb";
const GPU_VRAM_BUDGET_KEY: &str = "gpu_vram_budget_mb";
const SCENE_RENDER_SCALE_KEY: &str = "scene_render_scale";
const ROTATION_PLAYLIST_KEY: &str = "rotation.active_playlist_id";
const ROTATION_AUTO_ENABLED_KEY: &str = "rotation.auto_cycle_enabled";
const ROTATION_AUTO_INTERVAL_KEY: &str = "rotation.auto_cycle_interval_secs";
const ROTATION_AUTO_SHUFFLE_KEY: &str = "rotation.auto_cycle_shuffle";
const AUTOMATION_RULES_KEY: &str = "automation.rules_json";
const LAYOUT_PROFILES_KEY: &str = "monitors.layout_profiles_json";
const ACCESSIBILITY_KEY: &str = "accessibility.settings_json";
const TRANSITION_KEY: &str = "playback.transition";
const TRANSITION_DURATION_KEY: &str = "playback.transition_duration_ms";
const AUDIO_VISUALIZER_ENABLED_KEY: &str = "audio_visualizer_enabled";
const AUTO_ACCENT_SYNC_KEY: &str = "auto_accent_sync";

pub(super) fn load_layout_profiles(
    library: &WallpaperLibrary,
) -> Vec<wallpaper_core::MonitorLayoutProfile> {
    library
        .get_setting(LAYOUT_PROFILES_KEY)
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

pub(super) fn save_layout_profiles(
    library: &WallpaperLibrary,
    profiles: &[wallpaper_core::MonitorLayoutProfile],
) -> Result<(), String> {
    let json = serde_json::to_string(profiles).map_err(|e| e.to_string())?;
    library
        .set_setting(LAYOUT_PROFILES_KEY, &json)
        .map_err(|e| e.to_string())
}

pub(super) fn load_accessibility_settings(
    library: &WallpaperLibrary,
) -> wallpaper_core::AccessibilitySettings {
    library
        .get_setting(ACCESSIBILITY_KEY)
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

pub(super) fn save_accessibility_settings(
    library: &WallpaperLibrary,
    settings: &wallpaper_core::AccessibilitySettings,
) -> Result<(), String> {
    let json = serde_json::to_string(settings).map_err(|e| e.to_string())?;
    library
        .set_setting(ACCESSIBILITY_KEY, &json)
        .map_err(|e| e.to_string())
}

pub(super) fn load_automation_rules(
    library: &WallpaperLibrary,
) -> Vec<wallpaper_core::AutomationRule> {
    library
        .get_setting(AUTOMATION_RULES_KEY)
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

pub(super) fn save_automation_rules(
    library: &WallpaperLibrary,
    rules: &[wallpaper_core::AutomationRule],
) -> Result<(), String> {
    let json = serde_json::to_string(rules).map_err(|e| e.to_string())?;
    library
        .set_setting(AUTOMATION_RULES_KEY, &json)
        .map_err(|e| e.to_string())
}

fn load_bool(library: &WallpaperLibrary, key: &str, default: bool) -> bool {
    match library.get_setting(key) {
        Ok(Some(value)) => matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        _ => default,
    }
}

/// Reads persistent playback automation settings. Missing or corrupt values fall
/// back to the Balanced profile defaults rather than failing daemon startup.
pub(super) fn load_playback_settings(library: &WallpaperLibrary) -> PlaybackSettings {
    let default = PlaybackSettings::default();
    PlaybackSettings {
        fullscreen_pause: library
            .get_setting(FULLSCREEN_PAUSE_KEY)
            .ok()
            .flatten()
            .and_then(|value| FullscreenPauseMode::parse(&value))
            .unwrap_or(default.fullscreen_pause),
        pause_on_lock: load_bool(library, PAUSE_ON_LOCK_KEY, default.pause_on_lock),
        pause_on_display_off: load_bool(
            library,
            PAUSE_ON_DISPLAY_OFF_KEY,
            default.pause_on_display_off,
        ),
        pause_on_suspend: load_bool(library, PAUSE_ON_SUSPEND_KEY, default.pause_on_suspend),
        pause_on_battery: load_bool(library, PAUSE_ON_BATTERY_KEY, default.pause_on_battery),
        adaptive_resource_mode: load_bool(
            library,
            ADAPTIVE_RESOURCE_MODE_KEY,
            default.adaptive_resource_mode,
        ),
        transition: library
            .get_setting(TRANSITION_KEY)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str(&format!("\"{v}\"")).ok())
            .unwrap_or(default.transition),
        transition_duration_ms: library
            .get_setting(TRANSITION_DURATION_KEY)
            .ok()
            .flatten()
            .and_then(|v| v.parse::<u32>().ok())
            .map(|ms| ms.clamp(50, 2000))
            .unwrap_or(default.transition_duration_ms),
    }
}

fn persist_playback_settings(library: &WallpaperLibrary, settings: PlaybackSettings) {
    let _ = library.set_setting(FULLSCREEN_PAUSE_KEY, settings.fullscreen_pause.as_str());
    for (key, value) in [
        (PAUSE_ON_LOCK_KEY, settings.pause_on_lock),
        (PAUSE_ON_DISPLAY_OFF_KEY, settings.pause_on_display_off),
        (PAUSE_ON_SUSPEND_KEY, settings.pause_on_suspend),
        (PAUSE_ON_BATTERY_KEY, settings.pause_on_battery),
        (ADAPTIVE_RESOURCE_MODE_KEY, settings.adaptive_resource_mode),
    ] {
        let _ = library.set_setting(key, if value { "1" } else { "0" });
    }
    if let Ok(tr_json) = serde_json::to_string(&settings.transition) {
        let _ = library.set_setting(TRANSITION_KEY, tr_json.trim_matches('"'));
    }
    let _ = library.set_setting(
        TRANSITION_DURATION_KEY,
        &settings.transition_duration_ms.to_string(),
    );
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ExtendedPerformanceSettings {
    pub target_fps: Option<u32>,
    pub ram_budget_mb: Option<u32>,
    pub total_ram_budget_mb: Option<u32>,
    pub gpu_vram_budget_mb: Option<u32>,
    pub quality: wallpaper_core::VideoQuality,
    pub scene_render_scale: Option<f32>,
}

pub(super) fn load_extended_performance_settings(
    library: &WallpaperLibrary,
) -> ExtendedPerformanceSettings {
    let (target_fps, ram_budget_mb, quality) = load_performance_settings(library);
    let total_ram_budget_mb = match library.get_setting(TOTAL_RAM_BUDGET_KEY) {
        Ok(Some(value)) if value.trim().is_empty() => None,
        Ok(Some(value)) => value.trim().parse::<u32>().ok().filter(|&v| v > 0),
        _ => None,
    };
    let gpu_vram_budget_mb = match library.get_setting(GPU_VRAM_BUDGET_KEY) {
        Ok(Some(value)) if value.trim().is_empty() => None,
        Ok(Some(value)) => value.trim().parse::<u32>().ok().filter(|&v| v > 0),
        _ => None,
    };
    let scene_render_scale = match library.get_setting(SCENE_RENDER_SCALE_KEY) {
        Ok(Some(value)) if value.trim().is_empty() => None,
        Ok(Some(value)) => value.trim().parse::<f32>().ok().map(|v| v.clamp(0.5, 1.0)),
        _ => None,
    };
    ExtendedPerformanceSettings {
        target_fps,
        ram_budget_mb,
        total_ram_budget_mb,
        gpu_vram_budget_mb,
        quality,
        scene_render_scale,
    }
}

/// Computes `(fps_cap, render_scale, quality, cache_mb)` for a comparison profile.
pub(super) fn comparison_profile_knobs(
    profile: PerformanceProfile,
    mode: wallpaper_protocol::ComparisonMode,
    ext_perf: ExtendedPerformanceSettings,
) -> (Option<u32>, f32, wallpaper_core::VideoQuality, Option<u32>) {
    match mode {
        wallpaper_protocol::ComparisonMode::RenderQuality => match profile {
            PerformanceProfile::Eco => {
                (Some(30), 0.75, wallpaper_core::VideoQuality::Fast, Some(32))
            }
            PerformanceProfile::Balanced => (
                Some(60),
                0.85,
                wallpaper_core::VideoQuality::Balanced,
                Some(64),
            ),
            PerformanceProfile::Performance => {
                (None, 1.0, wallpaper_core::VideoQuality::High, Some(128))
            }
            PerformanceProfile::Custom => (
                ext_perf.target_fps,
                ext_perf
                    .scene_render_scale
                    .unwrap_or_else(|| WallpaperManager::scale_for_quality(ext_perf.quality)),
                ext_perf.quality,
                ext_perf.ram_budget_mb,
            ),
        },
        wallpaper_protocol::ComparisonMode::PlaybackPolicy => {
            let scale = effective_scene_render_scale(
                profile,
                ext_perf.scene_render_scale,
                ext_perf.quality,
            );
            let fps = if profile == PerformanceProfile::Eco && ext_perf.target_fps.is_none() {
                Some(30)
            } else {
                ext_perf.target_fps
            };
            (fps, scale, ext_perf.quality, ext_perf.ram_budget_mb)
        }
    }
}

pub(super) fn effective_scene_render_scale(
    profile: PerformanceProfile,
    custom_scale: Option<f32>,
    quality: wallpaper_core::VideoQuality,
) -> f32 {
    if profile == PerformanceProfile::Eco && custom_scale.is_none() {
        0.75
    } else {
        custom_scale
            .unwrap_or_else(|| WallpaperManager::scale_for_quality(quality))
            .clamp(0.5, 1.0)
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct AdaptiveStatusSnapshot {
    pub active: bool,
    pub reason: Option<String>,
    pub effective_fps_cap: Option<u32>,
    pub effective_render_scale: f32,
}

#[derive(Debug, Clone)]
pub(super) struct ProfileSampleAccumulator {
    pub profile: PerformanceProfile,
    pub started_at: Instant,
    pub last_sample: Instant,
    pub warmup_secs: u64,
    pub startup_samples: Vec<u64>,
    pub fps_samples: Vec<f32>,
    pub cpu_samples: Vec<f32>,
    pub ram_samples_mb: Vec<u32>,
}

fn median_f32(vals: &[f32]) -> Option<f32> {
    if vals.is_empty() {
        return None;
    }
    let mut s = vals.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let mid = s.len() / 2;
    let m = if s.len() % 2 == 1 {
        s[mid]
    } else {
        (s[mid - 1] + s[mid]) * 0.5
    };
    Some((m * 10.0).round() / 10.0)
}

fn p95_f32(vals: &[f32]) -> f32 {
    if vals.is_empty() {
        return 0.0;
    }
    let mut s = vals.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let idx = (((s.len() as f64) * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(s.len() - 1);
    (s[idx] * 10.0).round() / 10.0
}

fn median_u32(vals: &[u32]) -> u32 {
    if vals.is_empty() {
        return 0;
    }
    let mut s = vals.to_vec();
    s.sort_unstable();
    let mid = s.len() / 2;
    if s.len() % 2 == 1 {
        s[mid]
    } else {
        ((s[mid - 1] as u64 + s[mid] as u64) / 2) as u32
    }
}

fn median_u64(vals: &[u64]) -> u64 {
    if vals.is_empty() {
        return 0;
    }
    let mut s = vals.to_vec();
    s.sort_unstable();
    let mid = s.len() / 2;
    if s.len() % 2 == 1 {
        s[mid]
    } else {
        (s[mid - 1] + s[mid]) / 2
    }
}

impl ProfileSampleAccumulator {
    pub fn new(
        profile: PerformanceProfile,
        startup_ms: u64,
        warmup_secs: u64,
        now: Instant,
    ) -> Self {
        Self {
            profile,
            started_at: now,
            last_sample: now - Duration::from_millis(250),
            warmup_secs,
            startup_samples: vec![startup_ms],
            fps_samples: Vec::new(),
            cpu_samples: Vec::new(),
            ram_samples_mb: Vec::new(),
        }
    }

    pub fn begin_repeat(&mut self, startup_ms: u64, now: Instant) {
        self.started_at = now;
        self.last_sample = now - Duration::from_millis(250);
        self.startup_samples.push(startup_ms);
    }

    pub fn record(&mut self, fps: Option<f32>, cpu_percent: f32, ram_bytes: u64, now: Instant) {
        self.last_sample = now;
        if now.saturating_duration_since(self.started_at) < Duration::from_secs(self.warmup_secs) {
            return;
        }
        if let Some(f) = fps.filter(|&v| v > 0.0) {
            self.fps_samples.push(f);
        }
        self.cpu_samples.push(cpu_percent.max(0.0));
        let ram_mb = (ram_bytes as f64 / (1024.0 * 1024.0)).round() as u32;
        self.ram_samples_mb.push(ram_mb);
    }

    pub fn finish(
        &self,
        duration_secs: u64,
        repeats: u32,
    ) -> wallpaper_protocol::ProfileBenchmarkSample {
        let avg_fps = if self.fps_samples.is_empty() {
            None
        } else {
            let sum: f64 = self.fps_samples.iter().map(|&v| v as f64).sum();
            Some(((sum / self.fps_samples.len() as f64) * 10.0).round() as f32 / 10.0)
        };
        let avg_cpu = if self.cpu_samples.is_empty() {
            0.0
        } else {
            let sum: f64 = self.cpu_samples.iter().map(|&v| v as f64).sum();
            ((sum / self.cpu_samples.len() as f64) * 10.0).round() as f32 / 10.0
        };
        let peak_cpu = self.cpu_samples.iter().copied().fold(0.0_f32, f32::max);
        let avg_ram = if self.ram_samples_mb.is_empty() {
            0
        } else {
            let sum: u64 = self.ram_samples_mb.iter().map(|&v| v as u64).sum();
            (sum / self.ram_samples_mb.len() as u64) as u32
        };
        let peak_ram = self.ram_samples_mb.iter().copied().max().unwrap_or(0);
        let startup_ms = median_u64(&self.startup_samples);
        wallpaper_protocol::ProfileBenchmarkSample {
            profile: self.profile,
            avg_fps,
            avg_cpu_percent: avg_cpu,
            peak_cpu_percent: (peak_cpu * 10.0).round() / 10.0,
            avg_ram_mb: avg_ram,
            peak_ram_mb: peak_ram,
            startup_ms,
            duration_secs,
            median_fps: median_f32(&self.fps_samples),
            p95_cpu_percent: p95_f32(&self.cpu_samples),
            median_ram_mb: median_u32(&self.ram_samples_mb),
            median_startup_ms: startup_ms,
            repeats,
            warmup_secs: self.warmup_secs,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct ActiveProfileComparison {
    pub wallpaper_id: wallpaper_core::WallpaperId,
    pub device: String,
    pub profile_b: PerformanceProfile,
    pub mode: wallpaper_protocol::ComparisonMode,
    pub duration_secs: u64,
    pub warmup_secs: u64,
    pub repeats: u32,
    pub current_repeat: u32,
    pub original_profile: PerformanceProfile,
    pub phase: u8, // 0 = running A, 1 = running B
    pub current: ProfileSampleAccumulator,
    pub sample_a: Option<wallpaper_protocol::ProfileBenchmarkSample>,
}

/// Shared reader for the persisted global FPS/RAM/quality settings.
pub(super) fn load_performance_settings(
    library: &WallpaperLibrary,
) -> (Option<u32>, Option<u32>, wallpaper_core::VideoQuality) {
    let target_fps = match library.get_setting("target_fps") {
        Ok(Some(value)) if value.is_empty() => None,
        Ok(Some(value)) => value.parse().ok(),
        _ => Some(30),
    };
    let ram_budget_mb = match library.get_setting("ram_budget_mb") {
        Ok(Some(value)) if value.is_empty() => None,
        Ok(Some(value)) => value.parse().ok(),
        _ => Some(64),
    };
    let quality = library
        .get_setting("quality")
        .ok()
        .flatten()
        .and_then(|value| wallpaper_core::VideoQuality::parse(&value))
        .unwrap_or_default();
    (target_fps, ram_budget_mb, quality)
}

pub struct ActiveBenchmark {
    pub wallpaper_id: wallpaper_core::WallpaperId,
    pub device: String,
    pub started_at: Instant,
    pub last_sample: Instant,
    pub peak_ram_bytes: u64,
    pub peak_cpu_percent: f64,
}

/// Daemon-side cache for infrequently changing snapshots (monitors, browser extension registry)
/// and persisted background playlist / auto-cycle rotation state.
pub(super) struct DaemonCache {
    pub monitors: Vec<wallpaper_protocol::MonitorInfo>,
    pub extension_status: Option<(Instant, wallpaper_windows::ExtensionStatus)>,
    pub cached_wallpapers: Option<(Instant, Vec<wallpaper_core::Wallpaper>)>,
    pub cached_playlists: Option<(Instant, Vec<wallpaper_core::WallpaperPlaylist>)>,
    pub active_playlist_id: Option<String>,
    pub active_playlist_index: usize,
    pub active_playlist_last_time: Instant,
    pub auto_cycle_enabled: bool,
    pub auto_cycle_interval_secs: u64,
    pub auto_cycle_shuffle: bool,
    pub auto_cycle_index: usize,
    pub auto_cycle_last_time: Instant,
    pub rotation_counter: u64,
    pub adaptive_status: AdaptiveStatusSnapshot,
    pub adaptive_per_monitor: std::collections::HashMap<String, AdaptiveStatusSnapshot>,
    pub active_comparison: Option<ActiveProfileComparison>,
    pub last_comparison: Option<wallpaper_protocol::ProfileComparisonResult>,
    pub automation_rules: Vec<wallpaper_core::AutomationRule>,
    pub active_automation_rule: Option<String>,
    pub layout_profiles: Vec<wallpaper_core::MonitorLayoutProfile>,
    pub active_topology_signature: String,
    pub accessibility: wallpaper_core::AccessibilitySettings,
    pub audio_visualizer_enabled: bool,
    pub auto_accent_sync: bool,
    pub active_accent_rgb: Option<[u8; 3]>,
    pub audio_bands: Vec<u8>,
}

impl DaemonCache {
    pub(super) fn load(library: &WallpaperLibrary) -> Self {
        let now = Instant::now();
        let active_playlist_id = library
            .get_setting(ROTATION_PLAYLIST_KEY)
            .ok()
            .flatten()
            .filter(|s| !s.trim().is_empty());
        let auto_cycle_enabled = load_bool(library, ROTATION_AUTO_ENABLED_KEY, false);
        let auto_cycle_interval_secs = library
            .get_setting(ROTATION_AUTO_INTERVAL_KEY)
            .ok()
            .flatten()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&v| v >= 10)
            .unwrap_or(900);
        let auto_cycle_shuffle = load_bool(library, ROTATION_AUTO_SHUFFLE_KEY, true);
        let automation_rules = load_automation_rules(library);
        let layout_profiles = load_layout_profiles(library);
        let accessibility = load_accessibility_settings(library);
        let audio_visualizer_enabled = load_bool(library, AUDIO_VISUALIZER_ENABLED_KEY, false);
        let auto_accent_sync = load_bool(library, AUTO_ACCENT_SYNC_KEY, false);

        Self {
            monitors: Vec::new(),
            extension_status: None,
            cached_wallpapers: None,
            cached_playlists: None,
            active_playlist_id,
            active_playlist_index: 0,
            active_playlist_last_time: now,
            auto_cycle_enabled,
            auto_cycle_interval_secs,
            auto_cycle_shuffle,
            auto_cycle_index: 0,
            auto_cycle_last_time: now,
            rotation_counter: 0,
            adaptive_status: AdaptiveStatusSnapshot {
                active: false,
                reason: None,
                effective_fps_cap: None,
                effective_render_scale: 1.0,
            },
            adaptive_per_monitor: std::collections::HashMap::new(),
            active_comparison: None,
            last_comparison: None,
            automation_rules,
            active_automation_rule: None,
            layout_profiles,
            active_topology_signature: String::new(),
            accessibility,
            audio_visualizer_enabled,
            auto_accent_sync,
            active_accent_rgb: None,
            audio_bands: Vec::new(),
        }
    }

    pub(super) fn set_monitors_from_details(
        &mut self,
        monitors: &[wallpaper_windows::MonitorDetails],
    ) {
        self.monitors = monitors
            .iter()
            .map(|details| {
                let descriptor = details.clone().into_descriptor();
                let (work_x, work_y, work_width, work_height) = details.info.work;
                wallpaper_protocol::MonitorInfo {
                    id: descriptor.id.to_string(),
                    device_name: descriptor.device_name,
                    x: descriptor.x,
                    y: descriptor.y,
                    width: descriptor.width,
                    height: descriptor.height,
                    is_primary: descriptor.is_primary,
                    work_x,
                    work_y,
                    work_width,
                    work_height,
                }
            })
            .collect();
    }

    fn monitors_or_refresh(&mut self) -> Result<Vec<wallpaper_protocol::MonitorInfo>, String> {
        if !self.monitors.is_empty() {
            return Ok(self.monitors.clone());
        }
        let monitors = enumerate_monitor_details().map_err(|e| e.to_string())?;
        self.set_monitors_from_details(&monitors);
        Ok(self.monitors.clone())
    }

    fn extension_status_cached(&mut self) -> &wallpaper_windows::ExtensionStatus {
        const EXT_TTL: Duration = Duration::from_secs(60);
        let expired = self
            .extension_status
            .as_ref()
            .is_none_or(|(fetched_at, _)| fetched_at.elapsed() >= EXT_TTL);
        if expired {
            let status = wallpaper_windows::get_extension_status();
            self.extension_status = Some((Instant::now(), status));
        }
        &self.extension_status.as_ref().unwrap().1
    }

    pub(super) fn invalidate_library(&mut self) {
        self.cached_wallpapers = None;
        self.cached_playlists = None;
    }

    fn wallpapers_or_refresh(
        &mut self,
        library: &WallpaperLibrary,
    ) -> Result<Vec<wallpaper_core::Wallpaper>, wallpaper_core::LibraryError> {
        const LIB_TTL: Duration = Duration::from_secs(5);
        let expired = self
            .cached_wallpapers
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= LIB_TTL);
        if expired {
            let items = library.list()?;
            self.cached_wallpapers = Some((Instant::now(), items));
        }
        Ok(self.cached_wallpapers.as_ref().unwrap().1.clone())
    }

    fn playlists_or_refresh(
        &mut self,
        library: &WallpaperLibrary,
    ) -> Result<Vec<wallpaper_core::WallpaperPlaylist>, wallpaper_core::LibraryError> {
        const PL_TTL: Duration = Duration::from_secs(5);
        let expired = self
            .cached_playlists
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= PL_TTL);
        if expired {
            let items = library.list_playlists()?;
            self.cached_playlists = Some((Instant::now(), items));
        }
        Ok(self.cached_playlists.as_ref().unwrap().1.clone())
    }
}

pub(crate) fn build_player_status_items(
    runtime: &RuntimeSupervisor,
    manager: &WallpaperManager,
    known: &[String],
    selected: Option<&str>,
    adaptive_per_monitor: Option<&std::collections::HashMap<String, AdaptiveStatusSnapshot>>,
) -> Vec<wallpaper_protocol::PlayerStatusInfo> {
    let states = runtime.runtime.status(known);
    let players = manager.player_statuses();
    let mut items = Vec::with_capacity(players.len());
    for (device, decoder, state, memory_bytes) in players {
        if selected.is_some_and(|sel| sel != device) {
            continue;
        }
        let status = states.iter().find(|status| status.device == device);
        let renderer = if decoder.is_empty() {
            "auto".to_string()
        } else {
            decoder.clone()
        };
        let cpu_percent = manager.sample_player_cpu(&device) as f32;
        let measured_fps = manager.get_player_fps(&device);
        let is_scene = manager.is_scene_player(&device);
        let effective_render_scale = manager.get_player_render_scale(&device);
        let estimated_gpu_texture_bytes = manager.get_player_estimated_texture_bytes(&device);
        let estimated_gpu_framebuffer_bytes = manager
            .get_player_surface_size(&device)
            .map(|(w, h)| {
                wallpaper_core::estimate_framebuffer_bytes(
                    w,
                    h,
                    effective_render_scale.unwrap_or(1.0),
                    is_scene,
                )
            })
            .unwrap_or(0);
        let mon_adapt = adaptive_per_monitor.and_then(|m| m.get(&device));
        items.push(wallpaper_protocol::PlayerStatusInfo {
            monitor: device.clone(),
            state,
            active_decoder: decoder,
            memory_bytes,
            suspended: status.map(|s| s.suspended).unwrap_or(false),
            suspension_reasons: status
                .map(|s| {
                    s.reasons
                        .iter()
                        .map(|reason| reason.as_str().to_string())
                        .collect()
                })
                .unwrap_or_default(),
            source: manager.active_source_string(&device),
            renderer,
            cpu_percent,
            measured_fps,
            effective_render_scale,
            estimated_gpu_texture_bytes,
            estimated_gpu_framebuffer_bytes,
            adaptive_throttled: mon_adapt.is_some_and(|a| a.active),
            adaptive_reason: mon_adapt.and_then(|a| a.reason.clone()),
            effective_fps_cap: mon_adapt.and_then(|a| a.effective_fps_cap),
        });
    }
    items
}

pub(super) fn assigned_source(runtime: &RuntimeSupervisor, device: &str) -> Option<PathBuf> {
    let reg = runtime.lifecycle.registry();
    let desc = reg.descriptor_for_device(device)?;
    reg.desired(&desc.id)
        .map(|(assignment, _)| assignment.video_path.clone())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_wallpaper_by_id(
    wallpaper_id: wallpaper_core::WallpaperId,
    monitor: Option<String>,
    library: &WallpaperLibrary,
    runtime: &mut RuntimeSupervisor,
    manager: &mut WallpaperManager,
    known: &[String],
    now: Instant,
    active_benchmark: &mut Option<ActiveBenchmark>,
) -> Result<(), (wallpaper_protocol::ErrorCode, String)> {
    use wallpaper_protocol::ErrorCode;

    let wallpaper = library
        .get(wallpaper_id)
        .map_err(|error| (ErrorCode::Internal, error.to_string()))?
        .ok_or_else(|| {
            (
                ErrorCode::NotFound,
                format!("wallpaper {wallpaper_id} was not found"),
            )
        })?;
    let _playback_guard =
        wallpaper_core::storage_cleanup::ActivePathGuard::global(&wallpaper.metadata.source);

    let pb_settings = runtime.runtime.playback_settings();
    let acc = load_accessibility_settings(library);

    let is_span = monitor.as_deref().is_some_and(|m| {
        m.eq_ignore_ascii_case(wallpaper_windows::SPAN_DEVICE_NAME)
            || m.eq_ignore_ascii_case("SPAN")
            || m.eq_ignore_ascii_case("ALL_SPAN")
    });

    if is_span {
        let mut play_config = wallpaper.config.clone();
        let (default_fps, default_ram, global_quality) = load_performance_settings(library);
        if play_config.target_fps.is_none() {
            play_config.target_fps = default_fps;
        }
        if play_config.ram_budget_mb.is_none() {
            play_config.ram_budget_mb = default_ram;
        }
        play_config.quality = global_quality;
        let video_path = PathBuf::from(&wallpaper.metadata.source);
        manager
            .play_video_span(video_path, play_config)
            .map_err(|e| {
                (
                    ErrorCode::RuntimeFailure,
                    format!("could not apply spanned wallpaper: {e}"),
                )
            })?;
        manager.apply_accessibility_overrides(
            acc.reduced_motion,
            acc.lower_contrast,
            acc.motion_intensity,
        );
        if pb_settings.transition != wallpaper_core::WallpaperTransition::None {
            manager.start_monitor_transition(
                wallpaper_windows::SPAN_DEVICE_NAME,
                pb_settings.transition,
                pb_settings.transition_duration_ms,
            );
        }
        return Ok(());
    }

    let targets: Vec<String> = match monitor {
        Some(name) => match resolve_device(&name, known) {
            Some(device) => vec![device],
            None => return Err((ErrorCode::NotFound, format!("unknown monitor '{name}'"))),
        },
        None => known.to_vec(),
    };
    if targets.is_empty() {
        return Err((
            ErrorCode::NotFound,
            "no connected monitors are available".into(),
        ));
    }

    // Route Web, Scene, HLS (.m3u8), Video, and Image wallpapers uniformly through
    // runtime.assign_user so RuntimeSupervisor::lifecycle tracks the assignment and
    // reconcile() will not overwrite active web/stream playback.
    let mut play_config = wallpaper.config.clone();
    let ext_perf = load_extended_performance_settings(library);
    let effective_cache = wallpaper_core::effective_per_player_cache_mb(
        ext_perf.ram_budget_mb,
        ext_perf.total_ram_budget_mb,
        known.len(),
    );
    if play_config.target_fps.is_none() {
        play_config.target_fps = ext_perf.target_fps;
    }
    if play_config.ram_budget_mb.is_none() {
        play_config.ram_budget_mb = effective_cache;
    }
    play_config.quality = ext_perf.quality;
    let assignment = Assignment {
        video_path: PathBuf::from(&wallpaper.metadata.source),
        config: play_config,
    };
    for device in &targets {
        runtime
            .assign_user(device, assignment.clone(), manager, now)
            .map_err(|error| {
                (
                    ErrorCode::RuntimeFailure,
                    format!("could not assign wallpaper to {device}: {error}"),
                )
            })?;
        runtime.runtime.set_user_paused(Some(device), false);
    }
    runtime.reconcile(manager, now);
    for device in &targets {
        if pb_settings.transition != wallpaper_core::WallpaperTransition::None {
            manager.start_monitor_transition(
                device,
                pb_settings.transition,
                pb_settings.transition_duration_ms,
            );
        }
    }
    manager.apply_accessibility_overrides(
        acc.reduced_motion,
        acc.lower_contrast,
        acc.motion_intensity,
    );
    let unix_now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let _ = library.record_played(wallpaper_id, unix_now);
    if let Some(target_dev) = targets.first() {
        *active_benchmark = Some(ActiveBenchmark {
            wallpaper_id,
            device: target_dev.clone(),
            started_at: Instant::now(),
            last_sample: Instant::now(),
            peak_ram_bytes: 0,
            peak_cpu_percent: 0.0,
        });
    }
    Ok(())
}

/// Checks Day/Night scheduled playlists, manual active playlists, and auto-cycle rotation
/// on a 1-second daemon cadence so wallpapers rotate even when the UI is hidden or closed.
pub(super) fn tick_rotation(
    library: &WallpaperLibrary,
    runtime: &mut RuntimeSupervisor,
    manager: &mut WallpaperManager,
    known: &[String],
    now: Instant,
    cache: &mut DaemonCache,
    active_benchmark: &mut Option<ActiveBenchmark>,
) {
    if known.is_empty() {
        return;
    }

    let playlists = library.list_playlists().unwrap_or_default();
    let scheduled_pl = playlists.iter().find(|p| {
        p.time_slot != wallpaper_core::ScheduleTimeSlot::AllDay && p.time_slot.is_active_now()
    });

    let active_playlist = if let Some(scheduled) = scheduled_pl {
        if cache.active_playlist_id.as_deref() != Some(scheduled.id.as_str()) {
            cache.active_playlist_id = Some(scheduled.id.clone());
            cache.active_playlist_index = 0;
            cache.active_playlist_last_time = Instant::now();
            let _ = library.set_setting(ROTATION_PLAYLIST_KEY, &scheduled.id);
        }
        Some(scheduled.clone())
    } else {
        cache
            .active_playlist_id
            .as_ref()
            .and_then(|id| playlists.iter().find(|p| &p.id == id))
            .cloned()
    };

    if let Some(playlist) = active_playlist {
        if playlist.wallpaper_ids.is_empty() {
            return;
        }
        let interval = Duration::from_secs(playlist.interval_secs.max(10));
        if cache.active_playlist_last_time.elapsed() < interval {
            return;
        }
        cache.rotation_counter = cache.rotation_counter.wrapping_add(1);
        let next_wp_id = if playlist.shuffle {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as usize;
            let idx = (nanos ^ (cache.rotation_counter as usize)) % playlist.wallpaper_ids.len();
            playlist.wallpaper_ids[idx]
        } else {
            cache.active_playlist_index =
                (cache.active_playlist_index + 1) % playlist.wallpaper_ids.len();
            playlist.wallpaper_ids[cache.active_playlist_index]
        };
        cache.active_playlist_last_time = Instant::now();
        if let Err((_, err)) = apply_wallpaper_by_id(
            next_wp_id,
            None,
            library,
            runtime,
            manager,
            known,
            now,
            active_benchmark,
        ) {
            warn!(%err, playlist = %playlist.name, "Scheduled playlist rotation failed");
        }
        return;
    }

    if cache.auto_cycle_enabled {
        let interval = Duration::from_secs(cache.auto_cycle_interval_secs.max(10));
        if cache.auto_cycle_last_time.elapsed() < interval {
            return;
        }
        let ready: Vec<_> = library
            .list()
            .unwrap_or_default()
            .into_iter()
            .filter(|w| w.metadata.is_ready())
            .collect();
        if ready.is_empty() {
            return;
        }
        cache.rotation_counter = cache.rotation_counter.wrapping_add(1);
        let next_wp = if cache.auto_cycle_shuffle {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as usize;
            let idx = (nanos ^ (cache.rotation_counter as usize)) % ready.len();
            &ready[idx]
        } else {
            cache.auto_cycle_index = (cache.auto_cycle_index + 1) % ready.len();
            &ready[cache.auto_cycle_index]
        };
        cache.auto_cycle_last_time = Instant::now();
        if let Err((_, err)) = apply_wallpaper_by_id(
            next_wp.id,
            None,
            library,
            runtime,
            manager,
            known,
            now,
            active_benchmark,
        ) {
            warn!(%err, "Auto-cycle wallpaper rotation failed");
        }
    }
}

pub(super) const DESKTOP_ICONS_AUTO_HIDE_KEY: &str = "desktop_icons_auto_hide";
pub(super) const DESKTOP_ICONS_RESTORE_KEY: &str = "desktop_icons_restore_on_exit";

#[derive(Debug, Clone, Copy)]
pub(super) struct DesktopIconPolicy {
    pub auto_hide_when_active: bool,
    pub restore_on_exit: bool,
    pub daemon_hid_icons: bool,
}

impl DesktopIconPolicy {
    pub fn load(library: &WallpaperLibrary) -> Self {
        let auto_hide_when_active = library
            .get_setting(DESKTOP_ICONS_AUTO_HIDE_KEY)
            .ok()
            .flatten()
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let restore_on_exit = library
            .get_setting(DESKTOP_ICONS_RESTORE_KEY)
            .ok()
            .flatten()
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(true);
        Self {
            auto_hide_when_active,
            restore_on_exit,
            daemon_hid_icons: false,
        }
    }

    pub fn save(&self, library: &WallpaperLibrary) {
        let _ = library.set_setting(
            DESKTOP_ICONS_AUTO_HIDE_KEY,
            if self.auto_hide_when_active { "1" } else { "0" },
        );
        let _ = library.set_setting(
            DESKTOP_ICONS_RESTORE_KEY,
            if self.restore_on_exit { "1" } else { "0" },
        );
    }
}

pub(super) fn sync_widgets_with_scene_clock(
    widgets_config: &wallpaper_core::WidgetOverlaySettings,
    scene_has_clock: bool,
    widget_overlay: &mut wallpaper_windows::WidgetOverlayManager,
    stats: &wallpaper_core::SystemStats,
) {
    sync_widgets_with_scene_clock_media(
        widgets_config,
        scene_has_clock,
        widget_overlay,
        stats,
        None,
    );
}

pub(super) fn sync_widgets_with_scene_clock_media(
    widgets_config: &wallpaper_core::WidgetOverlaySettings,
    scene_has_clock: bool,
    widget_overlay: &mut wallpaper_windows::WidgetOverlayManager,
    stats: &wallpaper_core::SystemStats,
    album_art: Option<&(u32, u32, Vec<u8>)>,
) {
    if widgets_config.auto_hide_clock_on_scene_clock && scene_has_clock {
        let mut effective = widgets_config.clone();
        if let Some(clock) = effective
            .widgets
            .iter_mut()
            .find(|w| w.kind == wallpaper_core::DesktopWidgetKind::Clock)
        {
            clock.enabled = false;
        }
        widget_overlay.sync_with_media(&effective, stats, album_art);
    } else {
        widget_overlay.sync_with_media(widgets_config, stats, album_art);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn dispatch_ipc(
    request: wallpaper_protocol::RequestEnvelope,
    library: &WallpaperLibrary,
    pipeline: &pipeline::ExtractionPipeline,
    runtime: &mut RuntimeSupervisor,
    manager: &mut WallpaperManager,
    known: &[String],
    now: Instant,
    active_benchmark: &mut Option<ActiveBenchmark>,
    cache: &mut DaemonCache,
    widgets_config: &mut wallpaper_core::WidgetOverlaySettings,
    widget_overlay: &mut wallpaper_windows::WidgetOverlayManager,
    system_stats: &std::sync::Arc<std::sync::RwLock<wallpaper_core::SystemStats>>,
    telemetry_sampler: &mut wallpaper_core::TelemetrySampler,
    media_monitor: &wallpaper_windows::MediaSessionMonitor,
    audio_capture: &wallpaper_windows::AudioVisualizerCapture,
    icon_policy: &mut DesktopIconPolicy,
    desktop_shell: &mut wallpaper_windows::DesktopShellManager,
) -> wallpaper_protocol::ResponseEnvelope {
    use wallpaper_protocol::{
        BrowserInfo, Command, DashboardSnapshot, ErrorCode, Response, ResponseEnvelope,
    };

    let request_id = request.request_id;
    if let Err(error) = request.validate() {
        return ResponseEnvelope::error(request_id, ErrorCode::ProtocolMismatch, error.to_string());
    }

    let failure = |code, message: String| ResponseEnvelope::error(request_id, code, message);

    let result = match request.command {
        Command::Ping => Response::Pong,
        Command::Quit => {
            crate::request_shutdown();
            Response::Accepted
        }
        Command::ListWallpapers => match cache.wallpapers_or_refresh(library) {
            Ok(items) => Response::WallpaperList(items),
            Err(error) => return failure(ErrorCode::Internal, error.to_string()),
        },
        Command::ListMonitors => match cache.monitors_or_refresh() {
            Ok(items) => Response::MonitorList(items),
            Err(error) => return failure(ErrorCode::RuntimeFailure, error),
        },
        Command::PreviewImport { path } => {
            let existing = cache.wallpapers_or_refresh(library).unwrap_or_default();
            match wallpaper_core::inspect_import_candidate(std::path::Path::new(&path), &existing) {
                Ok(preview) => Response::ImportPreview(preview),
                Err(err) => return failure(ErrorCode::InvalidRequest, err),
            }
        }
        Command::ImportWallpaper {
            path,
            title,
            replace_existing,
        } => {
            cache.invalidate_library();
            if replace_existing {
                if let Ok(existing) = library.list() {
                    if let Ok(preview) = wallpaper_core::inspect_import_candidate(
                        std::path::Path::new(&path),
                        &existing,
                    ) {
                        if let Some(dup_id) = preview.duplicate_wallpaper_id {
                            let _ = library.delete(dup_id);
                        }
                    }
                }
            }
            let _import_guard = wallpaper_core::storage_cleanup::ActivePathGuard::global(&path);
            let mut _extracted_guard = None;
            let mut import_path = path.clone();
            let mut import_title = title.clone();
            let mut pack_manifest: Option<wallpaper_core::WallpaperPackManifest> = None;
            if wallpaper_core::is_zip_file(std::path::Path::new(&path)) {
                let local_app_data = std::env::var_os("LOCALAPPDATA")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\RustWallpaper"));
                let downloads_dir = local_app_data.join("RustWallpaper").join("downloads");
                let _staging_guard =
                    wallpaper_core::storage_cleanup::ActivePathGuard::global(&downloads_dir);
                if wallpaper_core::read_pack_manifest_from_zip(std::path::Path::new(&path))
                    .is_some()
                {
                    let pack_dir = downloads_dir.join(format!("pack_{}", uuid::Uuid::new_v4()));
                    match wallpaper_core::extract_wallpaper_pack(
                        std::path::Path::new(&path),
                        &pack_dir,
                    ) {
                        Ok((entry, manifest)) => {
                            _extracted_guard = Some(
                                wallpaper_core::storage_cleanup::ActivePathGuard::global(&entry),
                            );
                            import_path = entry.to_string_lossy().to_string();
                            if import_title
                                .as_deref()
                                .map(str::trim)
                                .is_none_or(str::is_empty)
                            {
                                import_title = Some(manifest.title.clone());
                            }
                            pack_manifest = Some(manifest);
                        }
                        Err(error) => return failure(ErrorCode::InvalidRequest, error),
                    }
                } else {
                    match wallpaper_core::extract_wallpaper_from_zip(
                        std::path::Path::new(&path),
                        &downloads_dir,
                        title.as_deref(),
                    ) {
                        Ok(extracted) => {
                            _extracted_guard =
                                Some(wallpaper_core::storage_cleanup::ActivePathGuard::global(
                                    &extracted.media_path,
                                ));
                            import_path = extracted.media_path.to_string_lossy().to_string();
                            if import_title
                                .as_deref()
                                .map(str::trim)
                                .is_none_or(str::is_empty)
                            {
                                import_title = Some(extracted.title);
                            }
                        }
                        Err(error) => return failure(ErrorCode::InvalidRequest, error.to_string()),
                    }
                }
            }
            match library.import_video(&import_path, import_title.as_deref(), None) {
                Ok(wallpaper) => {
                    if let Some(ref pack) = pack_manifest {
                        let _ = library.update_config(wallpaper.id, &pack.config);
                        let _ = library.update_organization(
                            wallpaper.id,
                            &pack.tags,
                            pack.collection.as_deref(),
                        );
                        if let Some(ref sc_settings) = pack.scene_settings {
                            if let Some(dir) = std::path::Path::new(&import_path).parent() {
                                let _ = sc_settings.save_to_scene_dir(dir);
                            }
                        }
                    }
                    info!(wallpaper_id = %wallpaper.id, source = %import_path, "Wallpaper imported through IPC");
                    let already_ready = wallpaper.metadata.processing_state
                        == wallpaper_core::ProcessingStatus::Completed
                        && wallpaper
                            .metadata
                            .thumbnail_path
                            .as_deref()
                            .is_some_and(|p| std::path::Path::new(p).is_file());
                    if !already_ready {
                        if let Err(error) =
                            pipeline.submit(wallpaper.id, PathBuf::from(&import_path))
                        {
                            let message = error.to_string();
                            let _ = library.set_processing_state(
                                wallpaper.id,
                                wallpaper_core::ProcessingStatus::Failed,
                                Some(&message),
                            );
                            return failure(ErrorCode::RuntimeFailure, message);
                        }
                    }
                    Response::Accepted
                }
                Err(error) => return failure(ErrorCode::InvalidRequest, error.to_string()),
            }
        }
        Command::RetryProcessing { wallpaper_id } => {
            cache.invalidate_library();
            match library.get(wallpaper_id) {
                Ok(Some(wallpaper)) => {
                    let source = PathBuf::from(&wallpaper.metadata.source);
                    if let Err(error) = library.set_processing_state(
                        wallpaper_id,
                        wallpaper_core::ProcessingStatus::Pending,
                        None,
                    ) {
                        return failure(ErrorCode::Internal, error.to_string());
                    }
                    match pipeline.submit(wallpaper_id, source) {
                        Ok(()) => Response::Accepted,
                        Err(error) => {
                            let message = error.to_string();
                            let _ = library.set_processing_state(
                                wallpaper_id,
                                wallpaper_core::ProcessingStatus::Failed,
                                Some(&message),
                            );
                            return failure(ErrorCode::RuntimeFailure, message);
                        }
                    }
                }
                Ok(None) => {
                    return failure(
                        ErrorCode::NotFound,
                        format!("wallpaper {wallpaper_id} was not found"),
                    )
                }
                Err(error) => return failure(ErrorCode::Internal, error.to_string()),
            }
        }
        Command::RemoveWallpaper { wallpaper_id } => {
            cache.invalidate_library();
            let wallpaper = match library.get(wallpaper_id) {
                Ok(Some(wallpaper)) => wallpaper,
                Ok(None) => {
                    return failure(
                        ErrorCode::NotFound,
                        format!("wallpaper {wallpaper_id} was not found"),
                    )
                }
                Err(error) => return failure(ErrorCode::Internal, error.to_string()),
            };
            if runtime
                .lifecycle
                .registry()
                .is_path_assigned(std::path::Path::new(&wallpaper.metadata.source))
            {
                return failure(
                    ErrorCode::InvalidRequest,
                    "wallpaper is assigned to a monitor or configured as the fallback; unassign it before removing it from the library".into(),
                );
            }
            // Delete associated thumbnail from disk if present
            if let Some(ref thumb_path_str) = wallpaper.metadata.thumbnail_path {
                let thumb_path = PathBuf::from(thumb_path_str);
                if thumb_path.is_file() {
                    let _ = std::fs::remove_file(&thumb_path);
                }
            }
            let candidate_thumb = pipeline.thumbnail_path(wallpaper_id);
            if candidate_thumb.is_file() {
                let _ = std::fs::remove_file(&candidate_thumb);
            }
            match library.delete(wallpaper_id) {
                Ok(true) => Response::Accepted,
                Ok(false) => {
                    return failure(
                        ErrorCode::NotFound,
                        format!("wallpaper {wallpaper_id} was not found"),
                    )
                }
                Err(error) => return failure(ErrorCode::RuntimeFailure, error.to_string()),
            }
        }
        Command::ApplyWallpaper {
            wallpaper_id,
            monitor,
        } => {
            if let Err((code, msg)) = apply_wallpaper_by_id(
                wallpaper_id,
                monitor,
                library,
                runtime,
                manager,
                known,
                now,
                active_benchmark,
            ) {
                return failure(code, msg);
            }
            let stats_snapshot = system_stats.read().map(|s| s.clone()).unwrap_or_default();
            widget_overlay
                .set_active_wallpaper_accent(resolve_active_accent_rgb(library, runtime, known));
            sync_widgets_with_scene_clock(
                widgets_config,
                manager.active_scene_has_clock(),
                widget_overlay,
                &stats_snapshot,
            );
            if icon_policy.auto_hide_when_active {
                if let Some(app_data_dir) = crate::logging::data_dir() {
                    if let Ok(true) = crate::desktop_recovery::hide_icons_tracked(
                        &app_data_dir,
                        &crate::desktop_recovery::WindowsDesktopStateOps,
                    ) {
                        icon_policy.daemon_hid_icons = true;
                    }
                } else if wallpaper_windows::set_desktop_icons_hidden(true).is_ok() {
                    icon_policy.daemon_hid_icons = true;
                }
            }
            Response::Accepted
        }
        Command::UnassignWallpaper { monitor } => match resolve_device(&monitor, known) {
            Some(device) => match runtime.unassign_user(&device, manager, now) {
                Ok(()) => Response::Accepted,
                Err(error) => return failure(ErrorCode::RuntimeFailure, error),
            },
            None => return failure(ErrorCode::NotFound, format!("unknown monitor '{monitor}'")),
        },
        command @ (Command::Pause { .. } | Command::Resume { .. }) => {
            let (monitor, paused) = match command {
                Command::Pause { monitor } => (monitor, true),
                Command::Resume { monitor } => (monitor, false),
                _ => unreachable!(),
            };
            match monitor {
                Some(name) => match resolve_device(&name, known) {
                    Some(device) => {
                        runtime.runtime.set_user_paused(Some(&device), paused);
                    }
                    None => {
                        return failure(ErrorCode::NotFound, format!("unknown monitor '{name}'"))
                    }
                },
                None => {
                    runtime.runtime.set_user_paused(None, paused);
                }
            }
            Response::Accepted
        }
        Command::SetVolume { monitor, volume } => {
            if volume > 100 {
                return failure(
                    ErrorCode::InvalidRequest,
                    "volume must be between 0 and 100".into(),
                );
            }
            let targets: Vec<String> = match monitor {
                Some(name) => match resolve_device(&name, known) {
                    Some(device) => vec![device],
                    None => {
                        return failure(ErrorCode::NotFound, format!("unknown monitor '{name}'"))
                    }
                },
                None => known.to_vec(),
            };
            for device in targets {
                if let Err(error) = manager.set_volume_monitor(&device, volume) {
                    if error.contains("no active player") {
                        continue;
                    }
                    return failure(
                        ErrorCode::RuntimeFailure,
                        format!("volume update failed on {device}: {error}"),
                    );
                }
            }
            Response::Accepted
        }
        Command::SetMute { monitor, muted } => {
            let targets: Vec<String> = match monitor {
                Some(name) => match resolve_device(&name, known) {
                    Some(device) => vec![device],
                    None => {
                        return failure(ErrorCode::NotFound, format!("unknown monitor '{name}'"))
                    }
                },
                None => known.to_vec(),
            };
            for device in targets {
                if let Err(error) = manager.set_mute_monitor(&device, muted) {
                    if error.contains("no active player") {
                        continue;
                    }
                    return failure(
                        ErrorCode::RuntimeFailure,
                        format!("mute update failed on {device}: {error}"),
                    );
                }
            }
            Response::Accepted
        }
        Command::SetProfile { profile } => {
            let profile_name = match profile {
                PerformanceProfile::Eco => "eco",
                PerformanceProfile::Balanced => "balanced",
                PerformanceProfile::Performance => "performance",
                PerformanceProfile::Custom => "custom",
            };
            if let Err(error) = library.set_setting("performance_profile", profile_name) {
                return failure(ErrorCode::Internal, error.to_string());
            }
            runtime.runtime.set_profile(profile);
            let ext_perf = load_extended_performance_settings(library);
            let scale = effective_scene_render_scale(
                profile,
                ext_perf.scene_render_scale,
                ext_perf.quality,
            );
            let fps = if profile == PerformanceProfile::Eco && ext_perf.target_fps.is_none() {
                Some(30)
            } else {
                ext_perf.target_fps
            };
            manager.apply_scene_performance(fps, scale);
            Response::Accepted
        }
        Command::GetProfile => Response::Profile(runtime.runtime.policy().profile),
        Command::GetPlaybackSettings => {
            Response::PlaybackSettings(runtime.runtime.playback_settings())
        }
        Command::SetPlaybackSettings(settings) => {
            persist_playback_settings(library, settings);
            runtime.runtime.set_playback_settings(settings);
            Response::PlaybackSettings(settings)
        }
        Command::GetStatus { monitor } => {
            let selected: Option<String> = match monitor {
                Some(name) => match resolve_device(&name, known) {
                    Some(device) => Some(device),
                    None => {
                        return failure(ErrorCode::NotFound, format!("unknown monitor '{name}'"))
                    }
                },
                None => None,
            };
            let items = build_player_status_items(
                runtime,
                manager,
                known,
                selected.as_deref(),
                Some(&cache.adaptive_per_monitor),
            );
            Response::PlayerStatus(items)
        }
        Command::Stop { .. } => {
            return failure(
                ErrorCode::Unsupported,
                "Stop is not exposed until its runtime semantics are defined".into(),
            );
        }
        Command::SetPerformanceSettings {
            target_fps,
            ram_budget_mb,
            quality,
            total_ram_budget_mb,
            scene_render_scale,
            gpu_vram_budget_mb,
        } => {
            let _ = library.set_setting(
                "target_fps",
                &target_fps.map(|v| v.to_string()).unwrap_or_default(),
            );
            let _ = library.set_setting(
                "ram_budget_mb",
                &ram_budget_mb.map(|v| v.to_string()).unwrap_or_default(),
            );
            let _ = library.set_setting(
                TOTAL_RAM_BUDGET_KEY,
                &total_ram_budget_mb
                    .filter(|&v| v > 0)
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
            );
            let _ = library.set_setting(
                GPU_VRAM_BUDGET_KEY,
                &gpu_vram_budget_mb
                    .filter(|&v| v > 0)
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
            );
            let _ = library.set_setting("quality", quality.as_str());
            let clamped_scale = scene_render_scale.map(|s| s.clamp(0.5, 1.0));
            let _ = library.set_setting(
                SCENE_RENDER_SCALE_KEY,
                &clamped_scale.map(|s| format!("{s:.2}")).unwrap_or_default(),
            );

            let usages = manager.player_ram_usages();
            let allocated = if usages.is_empty() {
                Vec::new()
            } else {
                wallpaper_core::allocate_mpv_cache_budgets_mb(
                    ram_budget_mb,
                    total_ram_budget_mb,
                    &usages,
                )
            };
            let fallback_cache = wallpaper_core::effective_per_player_cache_mb(
                ram_budget_mb,
                total_ram_budget_mb,
                known.len(),
            );
            let profile = runtime.runtime.policy().profile;
            let scale = effective_scene_render_scale(profile, clamped_scale, quality);
            for device in known {
                let per_dev_cache = allocated
                    .iter()
                    .find(|(d, _)| d == device)
                    .and_then(|(_, b)| *b)
                    .or(fallback_cache);
                manager.apply_player_performance(device, target_fps, scale, per_dev_cache);
            }
            runtime.lifecycle.registry_mut().apply_playback_defaults(
                target_fps,
                fallback_cache,
                quality,
            );
            Response::Accepted
        }
        Command::GetPerformanceSettings => {
            let ext_perf = load_extended_performance_settings(library);
            Response::PerformanceSettings {
                target_fps: ext_perf.target_fps,
                ram_budget_mb: ext_perf.ram_budget_mb,
                quality: ext_perf.quality,
                total_ram_budget_mb: ext_perf.total_ram_budget_mb,
                scene_render_scale: ext_perf.scene_render_scale,
                gpu_vram_budget_mb: ext_perf.gpu_vram_budget_mb,
            }
        }
        Command::SetWallpaperRotation {
            wallpaper_id,
            rotation,
        } => {
            cache.invalidate_library();
            let normalized_rot = rotation % 360;
            let _ = library.update_rotation(wallpaper_id, normalized_rot);
            if let Ok(Some(wp)) = library.get(wallpaper_id) {
                // When rotating 90°/270° while on the legacy default `Fill` mode, switch to
                // `AutoFit` so vertical wallpapers fit cleanly at full sharpness on landscape
                // monitors and still fill edge-to-edge on vertical monitors.
                let auto_fit_upgrade = matches!(normalized_rot, 90 | 270)
                    && wp.config.scale_mode == wallpaper_core::WallpaperScaleMode::Fill;
                if auto_fit_upgrade {
                    let _ = library.update_playback_config(
                        wallpaper_id,
                        None,
                        Some(wallpaper_core::WallpaperScaleMode::AutoFit),
                        None,
                        None,
                    );
                }
                let wp_path = PathBuf::from(&wp.metadata.source);
                for device in known {
                    let matches = manager
                        .active_source_path(device)
                        .map(|p| p == wp_path.as_path())
                        .unwrap_or(false);
                    if matches {
                        if auto_fit_upgrade {
                            let _ = manager.set_player_scale_mode(
                                device,
                                wallpaper_core::WallpaperScaleMode::AutoFit,
                            );
                        }
                        let _ = manager.set_player_rotation(device, normalized_rot);
                    }
                }
            }
            Response::Accepted
        }
        Command::SetWallpaperPlayback {
            wallpaper_id,
            playback_speed_pct,
            scale_mode,
            volume,
            mute,
        } => {
            cache.invalidate_library();
            let _ = library.update_playback_config(
                wallpaper_id,
                playback_speed_pct,
                scale_mode,
                volume,
                mute,
            );
            if let Ok(Some(wp)) = library.get(wallpaper_id) {
                let wp_path = PathBuf::from(&wp.metadata.source);
                for device in known {
                    let matches = manager
                        .active_source_path(device)
                        .map(|p| p == wp_path.as_path())
                        .unwrap_or(false);
                    if matches {
                        if let Some(speed) = playback_speed_pct {
                            let _ = manager.set_player_speed(device, speed);
                        }
                        if let Some(mode) = scale_mode {
                            let _ = manager.set_player_scale_mode(device, mode);
                        }
                        if let Some(vol) = volume {
                            let _ = manager.set_volume_monitor(device, vol);
                        }
                        if let Some(m) = mute {
                            let _ = manager.set_mute_monitor(device, m);
                        }
                    }
                }
            }
            Response::Accepted
        }
        Command::BenchmarkWallpaper {
            wallpaper_id,
            monitor,
        } => {
            let target_dev = match monitor {
                Some(name) => resolve_device(&name, known)
                    .unwrap_or_else(|| known.first().cloned().unwrap_or_default()),
                None => known.first().cloned().unwrap_or_default(),
            };
            if !target_dev.is_empty() {
                *active_benchmark = Some(ActiveBenchmark {
                    wallpaper_id,
                    device: target_dev,
                    started_at: Instant::now(),
                    last_sample: Instant::now(),
                    peak_ram_bytes: 0,
                    peak_cpu_percent: 0.0,
                });
            }
            Response::Accepted
        }
        Command::CompareProfiles {
            wallpaper_id,
            monitor,
            profile_a,
            profile_b,
            duration_secs,
            mode,
            warmup_secs,
            repeats,
        } => {
            let target_dev = match monitor {
                Some(name) => resolve_device(&name, known)
                    .unwrap_or_else(|| known.first().cloned().unwrap_or_default()),
                None => known.first().cloned().unwrap_or_default(),
            };
            if target_dev.is_empty() {
                return failure(
                    ErrorCode::NotFound,
                    "no connected monitors are available for comparison".into(),
                );
            }
            let secs = duration_secs.unwrap_or(5).clamp(3, 10);
            let warmup = warmup_secs.unwrap_or(1).min(secs.saturating_sub(1)).min(3);
            let reps = repeats.unwrap_or(2).clamp(1, 5);
            let original_profile = runtime.runtime.policy().profile;
            runtime.runtime.set_profile(profile_a);
            let ext_perf = load_extended_performance_settings(library);
            let (fps_a, scale_a, qual_a, cache_a) =
                comparison_profile_knobs(profile_a, mode, ext_perf);
            let start_t = Instant::now();
            if let Ok(Some(wp)) = library.get(wallpaper_id) {
                let mut cfg = wp.config.clone();
                cfg.target_fps = fps_a;
                cfg.ram_budget_mb = cache_a;
                cfg.quality = qual_a;
                if let Err(err) = runtime.assign_user(
                    &target_dev,
                    Assignment {
                        video_path: PathBuf::from(&wp.metadata.source),
                        config: cfg,
                    },
                    manager,
                    now,
                ) {
                    runtime.runtime.set_profile(original_profile);
                    return failure(ErrorCode::RuntimeFailure, err.to_string());
                }
            } else {
                runtime.runtime.set_profile(original_profile);
                return failure(
                    ErrorCode::NotFound,
                    format!("wallpaper {wallpaper_id} was not found"),
                );
            }
            manager.apply_player_performance(&target_dev, fps_a, scale_a, cache_a);
            let startup_ms = start_t.elapsed().as_millis() as u64;
            cache.active_comparison = Some(ActiveProfileComparison {
                wallpaper_id,
                device: target_dev.clone(),
                profile_b,
                mode,
                duration_secs: secs,
                warmup_secs: warmup,
                repeats: reps,
                current_repeat: 1,
                original_profile,
                phase: 0,
                current: ProfileSampleAccumulator::new(profile_a, startup_ms, warmup, now),
                sample_a: None,
            });
            cache.last_comparison = Some(wallpaper_protocol::ProfileComparisonResult {
                wallpaper_id,
                monitor: target_dev,
                profile_a: None,
                profile_b: None,
                in_progress: true,
                status_text: format!(
                    "Measuring {profile_a:?} (1/2, pass 1/{reps}, {warmup}s warmup + {}s)…",
                    secs - warmup
                ),
                mode,
            });
            Response::Accepted
        }
        Command::GetProfileComparison => Response::ProfileComparison(cache.last_comparison.clone()),
        Command::SavePlaylist { playlist } => {
            cache.invalidate_library();
            match library.save_playlist(&playlist) {
                Ok(()) => Response::Accepted,
                Err(e) => return failure(ErrorCode::Internal, e.to_string()),
            }
        }
        Command::ListPlaylists => match cache.playlists_or_refresh(library) {
            Ok(playlists) => Response::PlaylistList(playlists),
            Err(e) => return failure(ErrorCode::Internal, e.to_string()),
        },
        Command::DeletePlaylist { playlist_id } => {
            cache.invalidate_library();
            match library.delete_playlist(&playlist_id) {
                Ok(_) => Response::Accepted,
                Err(e) => return failure(ErrorCode::Internal, e.to_string()),
            }
        }
        Command::GetExtensionStatus => {
            let status = cache.extension_status_cached();
            Response::ExtensionStatus {
                registered: status.registered,
                crx_available: status.crx_available,
                crx_path: status.crx_path.clone(),
                unpacked_available: status.unpacked_available,
                browsers: status
                    .browsers
                    .iter()
                    .map(|b| BrowserInfo {
                        name: b.name.clone(),
                        exe_path: b.exe_path.clone(),
                        registered: b.registered,
                    })
                    .collect(),
                extension_id: status.extension_id.clone(),
                version: status.version.clone(),
            }
        }
        Command::SetExtensionEnabled { enabled } => {
            cache.extension_status = None;
            if enabled {
                match wallpaper_windows::enable_extension() {
                    Ok(count) => {
                        let _ = library.set_setting("extension_enabled", "1");
                        info!("Browser extension enabled ({count} browsers registered)");
                        Response::Accepted
                    }
                    Err(e) => {
                        return failure(ErrorCode::RuntimeFailure, e);
                    }
                }
            } else {
                wallpaper_windows::disable_extension();
                let _ = library.set_setting("extension_enabled", "0");
                info!("Browser extension disabled (unregistered from all browsers)");
                Response::Accepted
            }
        }
        Command::GetDashboardSnapshot => {
            let monitors = match cache.monitors_or_refresh() {
                Ok(items) => items,
                Err(error) => return failure(ErrorCode::RuntimeFailure, error),
            };
            let wallpapers = match cache.wallpapers_or_refresh(library) {
                Ok(items) => items,
                Err(error) => return failure(ErrorCode::Internal, error.to_string()),
            };
            let playlists = match cache.playlists_or_refresh(library) {
                Ok(items) => items,
                Err(error) => return failure(ErrorCode::Internal, error.to_string()),
            };
            let players = build_player_status_items(
                runtime,
                manager,
                known,
                None,
                Some(&cache.adaptive_per_monitor),
            );
            let ext_perf = load_extended_performance_settings(library);
            let profile = runtime.runtime.policy().profile;
            let playback_settings = runtime.runtime.playback_settings();
            let active_playlist_id = cache.active_playlist_id.clone();
            let auto_cycle_enabled = cache.auto_cycle_enabled;
            let auto_cycle_interval_secs = cache.auto_cycle_interval_secs;
            let auto_cycle_shuffle = cache.auto_cycle_shuffle;
            let ext = cache.extension_status_cached();
            let stats_snapshot = system_stats.read().map(|s| s.clone()).unwrap_or_default();

            Response::DashboardSnapshot(Box::new(DashboardSnapshot {
                monitors,
                wallpapers,
                playlists,
                players,
                profile,
                playback_settings,
                target_fps: ext_perf.target_fps,
                ram_budget_mb: ext_perf.ram_budget_mb,
                quality: ext_perf.quality,
                extension_registered: ext.registered,
                extension_crx_available: ext.crx_available,
                extension_crx_path: ext.crx_path.clone(),
                extension_unpacked_available: ext.unpacked_available,
                extension_browsers: ext
                    .browsers
                    .iter()
                    .map(|b| BrowserInfo {
                        name: b.name.clone(),
                        exe_path: b.exe_path.clone(),
                        registered: b.registered,
                    })
                    .collect(),
                extension_id: ext.extension_id.clone(),
                extension_version: ext.version.clone(),
                active_playlist_id,
                auto_cycle_enabled,
                auto_cycle_interval_secs,
                auto_cycle_shuffle,
                widgets_config: widgets_config.clone(),
                system_stats: stats_snapshot,
                desktop_icons_hidden: wallpaper_windows::are_desktop_icons_hidden(),
                desktop_icons_auto_hide: icon_policy.auto_hide_when_active,
                desktop_icons_restore_on_exit: icon_policy.restore_on_exit,
                daemon_ram_bytes: wallpaper_windows::get_current_process_ram_bytes(),
                total_ram_budget_mb: ext_perf.total_ram_budget_mb,
                scene_render_scale: ext_perf.scene_render_scale,
                adaptive_active: cache.adaptive_status.active,
                adaptive_reason: cache.adaptive_status.reason.clone(),
                effective_fps_cap: cache.adaptive_status.effective_fps_cap,
                effective_render_scale: if cache.adaptive_status.active {
                    cache.adaptive_status.effective_render_scale
                } else {
                    effective_scene_render_scale(
                        profile,
                        ext_perf.scene_render_scale,
                        ext_perf.quality,
                    )
                },
                gpu_vram_budget_mb: ext_perf.gpu_vram_budget_mb,
                profile_comparison: cache.last_comparison.clone(),
                automation_rules: cache.automation_rules.clone(),
                active_automation_rule: cache.active_automation_rule.clone(),
                layout_profiles: cache.layout_profiles.clone(),
                active_topology_signature: cache.active_topology_signature.clone(),
                transition: playback_settings.transition,
                transition_duration_ms: playback_settings.transition_duration_ms,
                accessibility: cache.accessibility,
                health_issue_count: collect_health_issues(library, runtime).len(),
                audio_visualizer_enabled: cache.audio_visualizer_enabled,
                auto_accent_sync: cache.auto_accent_sync,
                active_accent_rgb: if cache.auto_accent_sync {
                    cache
                        .active_accent_rgb
                        .or_else(|| resolve_active_accent_rgb(library, runtime, known))
                } else {
                    None
                },
                audio_bands: cache.audio_bands.clone(),
            }))
        }
        Command::SetFavorite {
            wallpaper_id,
            favorite,
        } => {
            cache.invalidate_library();
            match library.set_favorite(wallpaper_id, favorite) {
                Ok(true) => Response::Accepted,
                Ok(false) => {
                    return failure(
                        ErrorCode::NotFound,
                        format!("wallpaper {wallpaper_id} was not found"),
                    )
                }
                Err(error) => return failure(ErrorCode::Internal, error.to_string()),
            }
        }
        Command::SetActivePlaylist { playlist_id } => {
            cache.active_playlist_id = playlist_id.clone();
            cache.active_playlist_index = 0;
            cache.active_playlist_last_time = Instant::now();
            let val = playlist_id.unwrap_or_default();
            if let Err(error) = library.set_setting(ROTATION_PLAYLIST_KEY, &val) {
                return failure(ErrorCode::Internal, error.to_string());
            }
            Response::Accepted
        }
        Command::SetAutoCycle {
            enabled,
            interval_secs,
            shuffle,
        } => {
            let clamped_interval = interval_secs.max(10);
            cache.auto_cycle_enabled = enabled;
            cache.auto_cycle_interval_secs = clamped_interval;
            cache.auto_cycle_shuffle = shuffle;
            cache.auto_cycle_last_time = Instant::now();
            let _ = library.set_setting(ROTATION_AUTO_ENABLED_KEY, if enabled { "1" } else { "0" });
            let _ = library.set_setting(ROTATION_AUTO_INTERVAL_KEY, &clamped_interval.to_string());
            let _ = library.set_setting(ROTATION_AUTO_SHUFFLE_KEY, if shuffle { "1" } else { "0" });
            Response::Accepted
        }
        Command::GetWidgetsConfig => Response::WidgetsConfig(widgets_config.clone()),
        Command::SetWidgetsConfig(cfg) => {
            if let Err(err) = cfg.save() {
                warn!(%err, "Failed to persist widget overlay settings");
            }
            *widgets_config = cfg;
            let media_enabled = widgets_config
                .get(wallpaper_core::DesktopWidgetKind::MediaPlayer)
                .is_some_and(|w| w.enabled);
            let viz_enabled = widgets_config
                .get(wallpaper_core::DesktopWidgetKind::AudioVisualizer)
                .is_some_and(|w| w.enabled);
            media_monitor.set_enabled(media_enabled);
            audio_capture.set_enabled(viz_enabled || cache.audio_visualizer_enabled);

            let city = widgets_config
                .widgets
                .iter()
                .find(|w| w.kind == wallpaper_core::DesktopWidgetKind::Weather)
                .map(|w| w.weather_city.trim().to_string())
                .filter(|s| !s.is_empty());
            telemetry_sampler.set_weather_city(city);
            let mut stats_snapshot = system_stats.read().map(|s| s.clone()).unwrap_or_default();
            let media_snap = if media_enabled {
                media_monitor.snapshot()
            } else {
                Default::default()
            };
            stats_snapshot.media = media_snap.info;
            if viz_enabled {
                stats_snapshot.audio_bars = audio_capture.bars();
            }
            widget_overlay
                .set_active_wallpaper_accent(resolve_active_accent_rgb(library, runtime, known));
            sync_widgets_with_scene_clock_media(
                widgets_config,
                manager.active_scene_has_clock(),
                widget_overlay,
                &stats_snapshot,
                media_snap.art_rgba.as_ref(),
            );
            desktop_shell.sync(widgets_config, &stats_snapshot, false);
            Response::WidgetsConfig(widgets_config.clone())
        }
        Command::GetSystemStats => {
            let stats_snapshot = system_stats.read().map(|s| s.clone()).unwrap_or_default();
            Response::SystemStats(Box::new(stats_snapshot))
        }
        Command::GetSceneSettings { wallpaper_id } => {
            let wp = match library.get(wallpaper_id) {
                Ok(Some(w)) => w,
                Ok(None) => {
                    return failure(
                        ErrorCode::NotFound,
                        format!("wallpaper {wallpaper_id} was not found"),
                    )
                }
                Err(error) => return failure(ErrorCode::Internal, error.to_string()),
            };
            let settings = std::path::Path::new(&wp.metadata.source)
                .parent()
                .map(wallpaper_core::SceneUserSettings::load_from_scene_dir)
                .unwrap_or_default();
            Response::SceneSettings(settings)
        }
        Command::SetSceneSettings {
            wallpaper_id,
            settings,
        } => {
            let wp = match library.get(wallpaper_id) {
                Ok(Some(w)) => w,
                Ok(None) => {
                    return failure(
                        ErrorCode::NotFound,
                        format!("wallpaper {wallpaper_id} was not found"),
                    )
                }
                Err(error) => return failure(ErrorCode::Internal, error.to_string()),
            };
            if let Some(scene_dir) = std::path::Path::new(&wp.metadata.source).parent() {
                if let Err(err) = settings.save_to_scene_dir(scene_dir) {
                    return failure(ErrorCode::Internal, err.to_string());
                }
                manager.update_scene_settings_for_dir(scene_dir, &settings);
            }
            let stats_snapshot = system_stats.read().map(|s| s.clone()).unwrap_or_default();
            widget_overlay
                .set_active_wallpaper_accent(resolve_active_accent_rgb(library, runtime, known));
            sync_widgets_with_scene_clock(
                widgets_config,
                manager.active_scene_has_clock(),
                widget_overlay,
                &stats_snapshot,
            );
            Response::SceneSettings(settings)
        }
        Command::SetDesktopIconsHidden { hidden } => {
            if let Some(app_data_dir) = crate::logging::data_dir() {
                if hidden {
                    match crate::desktop_recovery::hide_icons_tracked(
                        &app_data_dir,
                        &crate::desktop_recovery::WindowsDesktopStateOps,
                    ) {
                        Ok(hid_by_us) => {
                            if hid_by_us {
                                icon_policy.daemon_hid_icons = true;
                            }
                        }
                        Err(err) => return failure(ErrorCode::RuntimeFailure, err),
                    }
                } else {
                    if let Err(err) = crate::desktop_recovery::show_icons_tracked(
                        &app_data_dir,
                        &crate::desktop_recovery::WindowsDesktopStateOps,
                    ) {
                        return failure(ErrorCode::RuntimeFailure, err);
                    }
                    icon_policy.daemon_hid_icons = false;
                }
            } else {
                if let Err(err) = wallpaper_windows::set_desktop_icons_hidden(hidden) {
                    return failure(ErrorCode::RuntimeFailure, err);
                }
                icon_policy.daemon_hid_icons = hidden;
            }
            Response::DesktopIconsState {
                hidden: wallpaper_windows::are_desktop_icons_hidden(),
                auto_hide_when_active: icon_policy.auto_hide_when_active,
                restore_on_exit: icon_policy.restore_on_exit,
            }
        }
        Command::GetDesktopIconsState => Response::DesktopIconsState {
            hidden: wallpaper_windows::are_desktop_icons_hidden(),
            auto_hide_when_active: icon_policy.auto_hide_when_active,
            restore_on_exit: icon_policy.restore_on_exit,
        },
        Command::SetDesktopIconsPolicy {
            auto_hide_when_active,
            restore_on_exit,
        } => {
            icon_policy.auto_hide_when_active = auto_hide_when_active;
            icon_policy.restore_on_exit = restore_on_exit;
            icon_policy.save(library);
            if auto_hide_when_active {
                if let Some(app_data_dir) = crate::logging::data_dir() {
                    if let Ok(true) = crate::desktop_recovery::hide_icons_tracked(
                        &app_data_dir,
                        &crate::desktop_recovery::WindowsDesktopStateOps,
                    ) {
                        icon_policy.daemon_hid_icons = true;
                    }
                } else if wallpaper_windows::set_desktop_icons_hidden(true).is_ok() {
                    icon_policy.daemon_hid_icons = true;
                }
            }
            Response::DesktopIconsState {
                hidden: wallpaper_windows::are_desktop_icons_hidden(),
                auto_hide_when_active: icon_policy.auto_hide_when_active,
                restore_on_exit: icon_policy.restore_on_exit,
            }
        }
        Command::MediaControl { action } => {
            media_monitor.send_command(&action);
            Response::Accepted
        }
        Command::MediaSeek { position_secs } => {
            media_monitor.send_command(&format!("seek:{position_secs}"));
            Response::Accepted
        }
        Command::LaunchShortcut { target_path } => {
            if let Err(err) = wallpaper_windows::launch_shortcut(&target_path) {
                return failure(ErrorCode::RuntimeFailure, err);
            }
            Response::Accepted
        }
        Command::ApplyMacLayoutPreset { enabled } => {
            widgets_config.mac_dock.enabled = enabled;
            widgets_config.mac_top_bar.enabled = enabled;
            if enabled {
                widgets_config.mac_dock.position = wallpaper_core::MacDockPosition::Top;
                widgets_config.mac_dock.hide_windows_taskbar = true;
                if let Some(app_data_dir) = crate::logging::data_dir() {
                    crate::desktop_recovery::sync_taskbar_tracked(
                        &app_data_dir,
                        true,
                        &crate::desktop_recovery::WindowsDesktopStateOps,
                    );
                    if let Ok(true) = crate::desktop_recovery::hide_icons_tracked(
                        &app_data_dir,
                        &crate::desktop_recovery::WindowsDesktopStateOps,
                    ) {
                        icon_policy.daemon_hid_icons = true;
                    }
                } else {
                    let _ = wallpaper_windows::set_desktop_icons_hidden(true);
                    icon_policy.daemon_hid_icons = true;
                }
            } else {
                widgets_config.mac_dock.hide_windows_taskbar = false;
                if let Some(app_data_dir) = crate::logging::data_dir() {
                    crate::desktop_recovery::sync_taskbar_tracked(
                        &app_data_dir,
                        false,
                        &crate::desktop_recovery::WindowsDesktopStateOps,
                    );
                    let _ = crate::desktop_recovery::show_icons_tracked(
                        &app_data_dir,
                        &crate::desktop_recovery::WindowsDesktopStateOps,
                    );
                } else {
                    let _ = wallpaper_windows::set_desktop_icons_hidden(false);
                }
                icon_policy.daemon_hid_icons = false;
            }
            let _ = widgets_config.save();
            let stats_snapshot = system_stats.read().map(|s| s.clone()).unwrap_or_default();
            desktop_shell.sync(widgets_config, &stats_snapshot, false);
            Response::WidgetsConfig(widgets_config.clone())
        }
        Command::TrimMemory => {
            wallpaper_windows::clear_icon_cache();
            wallpaper_windows::trim_process_working_set();
            Response::MemoryTrimmed {
                daemon_ram_bytes: wallpaper_windows::get_current_process_ram_bytes(),
            }
        }
        Command::CleanupStorage => {
            let Some(app_data_dir) = crate::logging::data_dir() else {
                return failure(
                    ErrorCode::Internal,
                    "could not locate RustWallpaper data directory".into(),
                );
            };
            let active_sources: Vec<String> = runtime
                .lifecycle
                .registry()
                .assigned_video_paths()
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            let report = wallpaper_core::inspect_and_clean_storage(
                library,
                &app_data_dir,
                &active_sources,
                false,
            );
            wallpaper_windows::trim_process_working_set();
            Response::StorageCleaned {
                files_removed: report.files_removed,
                dirs_removed: report.dirs_removed,
                bytes_freed: report.bytes_freed,
            }
        }
        Command::ListIconPacks => Response::IconPacks(wallpaper_core::list_imported_icon_packs()),
        Command::ImportIconPack {
            path,
            name,
            source_url,
        } => {
            let _icon_pack_guard = wallpaper_core::storage_cleanup::ActivePathGuard::global(&path);
            match wallpaper_core::import_icon_pack_archive(
                std::path::Path::new(&path),
                name.as_deref(),
                source_url.as_deref(),
                false,
            ) {
                Ok(Some(pack)) => Response::IconPackImported(pack),
                Ok(None) => {
                    return failure(
                        ErrorCode::InvalidRequest,
                        "archive did not contain any supported icon files".into(),
                    );
                }
                Err(err) => return failure(ErrorCode::InvalidRequest, err.to_string()),
            }
        }
        Command::ApplyIconPack { pack_id } => {
            let Some(pack) = wallpaper_core::list_imported_icon_packs()
                .into_iter()
                .find(|p| p.id == pack_id)
            else {
                return failure(
                    ErrorCode::NotFound,
                    format!("icon pack '{pack_id}' was not found"),
                );
            };
            let report = match wallpaper_windows::apply_imported_icon_pack(&pack, widgets_config) {
                Ok(r) => r,
                Err(err) => return failure(ErrorCode::RuntimeFailure, err),
            };
            if let Err(err) = widgets_config.save() {
                warn!(%err, "Failed to persist widget overlay settings after applying icon pack");
            }
            let stats_snapshot = system_stats.read().map(|s| s.clone()).unwrap_or_default();
            desktop_shell.sync(widgets_config, &stats_snapshot, false);
            Response::IconPackApplied {
                system_matched: report.system_matched,
                shortcuts_matched: report.shortcuts_matched,
                dock_matched: report.dock_matched,
                groups_matched: report.groups_matched,
            }
        }
        Command::DeleteIconPack { pack_id } => {
            match wallpaper_core::delete_imported_icon_pack(&pack_id) {
                Ok(()) => Response::Accepted,
                Err(wallpaper_core::IconPackImportError::NotFound(id)) => {
                    return failure(
                        ErrorCode::NotFound,
                        format!("icon pack '{id}' was not found"),
                    )
                }
                Err(err) => return failure(ErrorCode::InvalidRequest, err.to_string()),
            }
        }
        Command::RestoreAllIcons => {
            if let Err(err) = wallpaper_windows::restore_all_icons(widgets_config) {
                return failure(ErrorCode::RuntimeFailure, err);
            }
            if let Err(err) = widgets_config.save() {
                warn!(%err, "Failed to persist widget overlay settings after restoring icons");
            }
            let stats_snapshot = system_stats.read().map(|s| s.clone()).unwrap_or_default();
            desktop_shell.sync(widgets_config, &stats_snapshot, false);
            Response::Accepted
        }
        Command::ExportSetup => {
            let wallpapers = cache.wallpapers_or_refresh(library).unwrap_or_default();
            let playlists = cache.playlists_or_refresh(library).unwrap_or_default();
            let ext_perf = load_extended_performance_settings(library);
            let portable_pls = wallpaper_core::to_portable_playlists(&playlists, &wallpapers);
            let active_playlist_name = cache.active_playlist_id.as_deref().and_then(|aid| {
                playlists
                    .iter()
                    .find(|p| p.id == aid)
                    .map(|p| p.name.clone())
            });
            let mut monitor_assignments = Vec::new();
            for dev in known {
                if let Some(desc) = runtime.lifecycle.registry().descriptor_for_device(dev) {
                    if let Some((assign, _)) = runtime.lifecycle.registry().desired(&desc.id) {
                        let src_str = assign.video_path.to_string_lossy();
                        let matched_wp = wallpapers.iter().find(|w| w.source() == src_str);
                        monitor_assignments.push(wallpaper_core::PortableMonitorAssignment {
                            monitor: dev.clone(),
                            wallpaper_title: matched_wp
                                .map(|w| w.title().to_string())
                                .unwrap_or_default(),
                            wallpaper_filename: wallpaper_core::portable_filename(&src_str),
                            mute: assign.config.mute,
                            volume: assign.config.volume,
                            playback_speed_pct: assign.config.playback_speed_pct,
                        });
                    }
                }
            }
            let backup = wallpaper_core::SetupBackup {
                schema_version: wallpaper_core::SETUP_BACKUP_SCHEMA_VERSION,
                profile: runtime.runtime.policy().profile,
                playback_settings: runtime.runtime.playback_settings(),
                target_fps: ext_perf.target_fps,
                ram_budget_mb: ext_perf.ram_budget_mb,
                total_ram_budget_mb: ext_perf.total_ram_budget_mb,
                gpu_vram_budget_mb: ext_perf.gpu_vram_budget_mb,
                quality: ext_perf.quality,
                scene_render_scale: ext_perf.scene_render_scale,
                auto_cycle_enabled: cache.auto_cycle_enabled,
                auto_cycle_interval_secs: cache.auto_cycle_interval_secs,
                auto_cycle_shuffle: cache.auto_cycle_shuffle,
                active_playlist_name,
                playlists: portable_pls,
                monitor_assignments,
                automation_rules: cache.automation_rules.clone(),
            };
            match serde_json::to_string_pretty(&backup) {
                Ok(json) => Response::SetupExported { json },
                Err(err) => return failure(ErrorCode::Internal, err.to_string()),
            }
        }
        Command::RestoreSetup { json } => {
            let backup: wallpaper_core::SetupBackup = match serde_json::from_str(&json) {
                Ok(b) => b,
                Err(err) => {
                    return failure(
                        ErrorCode::InvalidRequest,
                        format!("Invalid setup JSON: {err}"),
                    )
                }
            };
            let mut warnings = Vec::new();
            let wallpapers = cache.wallpapers_or_refresh(library).unwrap_or_default();

            persist_playback_settings(library, backup.playback_settings);
            runtime
                .runtime
                .set_playback_settings(backup.playback_settings);
            runtime.runtime.set_profile(backup.profile);
            let _ = library.set_setting(
                "performance_profile",
                match backup.profile {
                    PerformanceProfile::Eco => "eco",
                    PerformanceProfile::Balanced => "balanced",
                    PerformanceProfile::Performance => "performance",
                    PerformanceProfile::Custom => "custom",
                },
            );
            let _ = library.set_setting(
                "target_fps",
                &backup.target_fps.map(|v| v.to_string()).unwrap_or_default(),
            );
            let _ = library.set_setting(
                "ram_budget_mb",
                &backup
                    .ram_budget_mb
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
            );
            let _ = library.set_setting(
                TOTAL_RAM_BUDGET_KEY,
                &backup
                    .total_ram_budget_mb
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
            );
            let _ = library.set_setting(
                GPU_VRAM_BUDGET_KEY,
                &backup
                    .gpu_vram_budget_mb
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
            );
            let _ = library.set_setting("quality", backup.quality.as_str());
            let _ = library.set_setting(
                SCENE_RENDER_SCALE_KEY,
                &backup
                    .scene_render_scale
                    .map(|s| format!("{:.2}", s.clamp(0.5, 1.0)))
                    .unwrap_or_default(),
            );

            let mut playlists_restored = 0usize;
            let mut restored_active_pl_id: Option<String> = None;
            for ppl in &backup.playlists {
                let mut item_ids = Vec::new();
                for (t, f) in ppl.item_titles.iter().zip(ppl.item_filenames.iter()) {
                    if let Some(id) = wallpaper_core::match_portable_wallpaper(t, f, &wallpapers) {
                        item_ids.push(id);
                    } else {
                        warnings.push(format!(
                            "Playlist '{}' skipped missing item '{t}' ({f})",
                            ppl.name
                        ));
                    }
                }
                let mut pl = wallpaper_core::WallpaperPlaylist::new(
                    ppl.name.clone(),
                    item_ids,
                    ppl.interval_secs.max(10),
                    ppl.shuffle,
                );
                pl.time_slot = ppl.schedule_slot;
                if backup.active_playlist_name.as_deref() == Some(ppl.name.as_str()) {
                    restored_active_pl_id = Some(pl.id.clone());
                }
                if library.save_playlist(&pl).is_ok() {
                    playlists_restored += 1;
                }
            }
            cache.auto_cycle_enabled = backup.auto_cycle_enabled;
            cache.auto_cycle_interval_secs = backup.auto_cycle_interval_secs.max(10);
            cache.auto_cycle_shuffle = backup.auto_cycle_shuffle;
            cache.active_playlist_id = restored_active_pl_id;
            cache.invalidate_library();

            let rules_restored = backup.automation_rules.len();
            if save_automation_rules(library, &backup.automation_rules).is_ok() {
                cache.automation_rules = backup.automation_rules;
            }

            let mut assignments_restored = 0usize;
            for ma in &backup.monitor_assignments {
                if let Some(target_dev) = resolve_device(&ma.monitor, known) {
                    if let Some(wp_id) = wallpaper_core::match_portable_wallpaper(
                        &ma.wallpaper_title,
                        &ma.wallpaper_filename,
                        &wallpapers,
                    ) {
                        if let Some(wp) = wallpapers.iter().find(|w| w.id == wp_id) {
                            let mut cfg = wp.config.clone();
                            cfg.mute = ma.mute;
                            cfg.volume = ma.volume;
                            cfg.playback_speed_pct = ma.playback_speed_pct.clamp(25, 200);
                            if runtime
                                .assign_user(
                                    &target_dev,
                                    Assignment {
                                        video_path: PathBuf::from(wp.source()),
                                        config: cfg,
                                    },
                                    manager,
                                    now,
                                )
                                .is_ok()
                            {
                                assignments_restored += 1;
                            }
                        }
                    } else {
                        warnings.push(format!(
                            "Monitor {} skipped missing wallpaper '{}' ({})",
                            ma.monitor, ma.wallpaper_title, ma.wallpaper_filename
                        ));
                    }
                } else {
                    warnings.push(format!("Monitor {} is not connected", ma.monitor));
                }
            }

            Response::SetupRestored {
                playlists_restored,
                assignments_restored,
                rules_restored,
                warnings,
            }
        }
        Command::GetAutomationRules => Response::AutomationRules(cache.automation_rules.clone()),
        Command::SaveAutomationRules { rules } => {
            if let Err(err) = save_automation_rules(library, &rules) {
                return failure(ErrorCode::Internal, err);
            }
            cache.automation_rules = rules;
            Response::AutomationRules(cache.automation_rules.clone())
        }
        Command::SetWallpaperOrganization {
            wallpaper_id,
            tags,
            collection,
        } => {
            cache.invalidate_library();
            match library.update_organization(wallpaper_id, &tags, collection.as_deref()) {
                Ok(true) => Response::Accepted,
                Ok(false) => {
                    return failure(
                        ErrorCode::NotFound,
                        format!("wallpaper {wallpaper_id} was not found"),
                    )
                }
                Err(err) => return failure(ErrorCode::Internal, err.to_string()),
            }
        }
        Command::GetLayoutProfiles => Response::LayoutProfiles(cache.layout_profiles.clone()),
        Command::SaveLayoutProfile { name, auto_apply } => {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return failure(
                    ErrorCode::InvalidRequest,
                    "Layout profile name is required".to_string(),
                );
            }
            let sig = if cache.active_topology_signature.is_empty() {
                let tuples: Vec<(String, u32, u32)> = cache
                    .monitors
                    .iter()
                    .map(|m| (m.id.clone(), m.width, m.height))
                    .collect();
                wallpaper_core::compute_topology_signature(&tuples)
            } else {
                cache.active_topology_signature.clone()
            };
            let mut assignments = std::collections::BTreeMap::new();
            let all_wps = library.list().unwrap_or_default();
            for mon in &cache.monitors {
                if let Some(src) = assigned_source(runtime, &mon.device_name) {
                    if let Some(wp) = all_wps.iter().find(|w| {
                        w.metadata
                            .source
                            .eq_ignore_ascii_case(&src.to_string_lossy())
                    }) {
                        assignments.insert(mon.id.clone(), wp.id);
                    }
                }
            }
            let profile = wallpaper_core::MonitorLayoutProfile {
                id: uuid::Uuid::new_v4().to_string(),
                name: trimmed.to_string(),
                topology_signature: sig,
                monitor_assignments: assignments,
                auto_apply,
            };
            cache.layout_profiles.push(profile);
            if let Err(err) = save_layout_profiles(library, &cache.layout_profiles) {
                return failure(ErrorCode::Internal, err);
            }
            Response::LayoutProfiles(cache.layout_profiles.clone())
        }
        Command::ApplyLayoutProfile { id } => {
            let Some(profile) = cache.layout_profiles.iter().find(|p| p.id == id).cloned() else {
                return failure(
                    ErrorCode::NotFound,
                    format!("Layout profile '{id}' not found"),
                );
            };
            for mon in &cache.monitors {
                if let Some(&wp_id) = profile.monitor_assignments.get(&mon.id) {
                    let _ = apply_wallpaper_by_id(
                        wp_id,
                        Some(mon.device_name.clone()),
                        library,
                        runtime,
                        manager,
                        known,
                        now,
                        active_benchmark,
                    );
                }
            }
            Response::Accepted
        }
        Command::DeleteLayoutProfile { id } => {
            cache.layout_profiles.retain(|p| p.id != id);
            if let Err(err) = save_layout_profiles(library, &cache.layout_profiles) {
                return failure(ErrorCode::Internal, err);
            }
            Response::LayoutProfiles(cache.layout_profiles.clone())
        }
        Command::SetTransitionSettings {
            transition,
            duration_ms,
        } => {
            let mut settings = runtime.runtime.playback_settings();
            settings.transition = transition;
            settings.transition_duration_ms = duration_ms.clamp(50, 2000);
            persist_playback_settings(library, settings);
            runtime.runtime.set_playback_settings(settings);
            Response::PlaybackSettings(settings)
        }
        Command::SetAccessibilitySettings { settings } => {
            let mut clamped = settings;
            clamped.motion_intensity = clamped.motion_intensity.clamp(0.0, 1.0);
            if let Err(err) = save_accessibility_settings(library, &clamped) {
                return failure(ErrorCode::Internal, err);
            }
            cache.accessibility = clamped;
            if clamped.quick_pause_all {
                manager.pause_all();
            } else {
                manager.resume_all();
            }
            let effective_fps = if clamped.reduced_motion {
                Some(15)
            } else if clamped.motion_intensity < 0.85 {
                Some((60.0 * clamped.motion_intensity.max(0.2)).round() as u32)
            } else {
                load_extended_performance_settings(library).target_fps
            };
            let ext = load_extended_performance_settings(library);
            let base_scale = effective_scene_render_scale(
                runtime.runtime.policy().profile,
                ext.scene_render_scale,
                ext.quality,
            );
            for dev in known {
                manager.apply_player_performance(dev, effective_fps, base_scale, ext.ram_budget_mb);
            }
            manager.apply_accessibility_overrides(
                clamped.reduced_motion,
                clamped.lower_contrast,
                clamped.motion_intensity,
            );
            Response::Accepted
        }
        Command::SetWallpaperAudioRules {
            wallpaper_id,
            volume,
            mute,
            mute_on_battery,
            mute_when_apps,
        } => {
            cache.invalidate_library();
            match library.update_audio_rules(
                wallpaper_id,
                volume,
                mute,
                mute_on_battery,
                mute_when_apps,
            ) {
                Ok(true) => {
                    if let Ok(Some(wp)) = library.get(wallpaper_id) {
                        for dev in known {
                            if assigned_source(runtime, dev).is_some_and(|p| {
                                p.to_string_lossy().eq_ignore_ascii_case(wp.source())
                            }) {
                                let _ = manager.set_mute_monitor(dev, wp.config.mute);
                                let _ = manager.set_volume_monitor(dev, wp.config.volume);
                            }
                        }
                    }
                    Response::Accepted
                }
                Ok(false) => {
                    return failure(ErrorCode::NotFound, "wallpaper not found".to_string())
                }
                Err(err) => return failure(ErrorCode::Internal, err.to_string()),
            }
        }
        Command::BulkUpdateWallpapers {
            wallpaper_ids,
            favorite,
            add_tags,
            set_collection,
            delete,
        } => {
            cache.invalidate_library();
            let mut updated = 0usize;
            let mut deleted = 0usize;
            for id in wallpaper_ids {
                if delete {
                    if library.delete(id).unwrap_or(false) {
                        deleted += 1;
                    }
                    continue;
                }
                let mut touched = false;
                if let Some(fav) = favorite {
                    if library.set_favorite(id, fav).unwrap_or(false) {
                        touched = true;
                    }
                }
                if !add_tags.is_empty() || set_collection.is_some() {
                    if let Ok(Some(wp)) = library.get(id) {
                        let mut tags = wp.metadata.tags.clone();
                        for t in &add_tags {
                            let clean = t.trim();
                            if !clean.is_empty()
                                && !tags.iter().any(|e| e.eq_ignore_ascii_case(clean))
                            {
                                tags.push(clean.to_string());
                            }
                        }
                        let coll = match &set_collection {
                            Some(new_c) => new_c.clone(),
                            None => wp.metadata.collection.clone(),
                        };
                        if library
                            .update_organization(id, &tags, coll.as_deref())
                            .unwrap_or(false)
                        {
                            touched = true;
                        }
                    }
                }
                if touched {
                    updated += 1;
                }
            }
            Response::BulkUpdated { updated, deleted }
        }
        Command::CreateCustomScene { spec } => {
            cache.invalidate_library();
            let local_app_data = std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\RustWallpaper"));
            let scenes_root = local_app_data.join("RustWallpaper").join("scenes");
            let index_html = match wallpaper_core::create_custom_scene_bundle(&scenes_root, &spec) {
                Ok(p) => p,
                Err(err) => return failure(ErrorCode::Internal, err),
            };
            let title = if spec.title.trim().is_empty() {
                None
            } else {
                Some(spec.title.trim())
            };
            let index_str = index_html.to_string_lossy().into_owned();
            match library.import_video(&index_str, title, None) {
                Ok(mut wp) => {
                    if let Some(dir) = index_html.parent() {
                        let thumb = dir.join("preview_thumb.jpg");
                        if thumb.is_file() {
                            wp.metadata.width = Some(1280);
                            wp.metadata.height = Some(720);
                            wp.metadata.thumbnail_path = Some(thumb.to_string_lossy().into_owned());
                            let _ = library.update_metadata(wp.id, &wp.metadata);
                        }
                    }
                    let _ = library.set_processing_state(
                        wp.id,
                        wallpaper_core::ProcessingStatus::Completed,
                        None,
                    );
                    Response::Accepted
                }
                Err(err) => return failure(ErrorCode::Internal, err.to_string()),
            }
        }
        Command::ExportWallpaperPack {
            wallpaper_id,
            output_path,
        } => {
            let wp = match library.get(wallpaper_id) {
                Ok(Some(w)) => w,
                Ok(None) => return failure(ErrorCode::NotFound, "wallpaper not found".to_string()),
                Err(err) => return failure(ErrorCode::Internal, err.to_string()),
            };
            let scene_cfg = std::path::Path::new(wp.source())
                .parent()
                .filter(|p| p.join("scene_bundle.json").is_file())
                .map(wallpaper_core::SceneUserSettings::load_from_scene_dir);
            let out = std::path::Path::new(&output_path);
            match wallpaper_core::export_wallpaper_pack(&wp, scene_cfg.as_ref(), out) {
                Ok(bytes) => Response::PackExported {
                    path: output_path,
                    bytes,
                },
                Err(err) => return failure(ErrorCode::Internal, err),
            }
        }
        Command::GetHealthIssues => Response::HealthIssues(collect_health_issues(library, runtime)),
        Command::RepairWallpaperPath {
            wallpaper_id,
            new_path,
        } => {
            cache.invalidate_library();
            if !std::path::Path::new(&new_path).is_file() {
                return failure(
                    ErrorCode::InvalidRequest,
                    format!("Selected file does not exist: {new_path}"),
                );
            }
            match library.update_source_path(wallpaper_id, &new_path) {
                Ok(true) => Response::HealthIssues(collect_health_issues(library, runtime)),
                Ok(false) => {
                    return failure(ErrorCode::NotFound, "wallpaper not found".to_string())
                }
                Err(err) => return failure(ErrorCode::Internal, err.to_string()),
            }
        }
        Command::ResetWallpaperSettings { wallpaper_id } => {
            cache.invalidate_library();
            match library.reset_config(wallpaper_id) {
                Ok(true) => {
                    if let Ok(Some(wp)) = library.get(wallpaper_id) {
                        if let Some(dir) = std::path::Path::new(wp.source())
                            .parent()
                            .filter(|p| p.join("scene_bundle.json").is_file())
                        {
                            let def = wallpaper_core::SceneUserSettings::default();
                            let _ = def.save_to_scene_dir(dir);
                        }
                    }
                    Response::Accepted
                }
                Ok(false) => {
                    return failure(ErrorCode::NotFound, "wallpaper not found".to_string())
                }
                Err(err) => return failure(ErrorCode::Internal, err.to_string()),
            }
        }
        Command::RetryWallpaper {
            wallpaper_id,
            monitor,
        } => {
            if let Some(id) = wallpaper_id {
                let _ = apply_wallpaper_by_id(
                    id,
                    monitor,
                    library,
                    runtime,
                    manager,
                    known,
                    now,
                    active_benchmark,
                );
            } else if let Some(dev) = monitor {
                if let Some(src) = assigned_source(runtime, &dev) {
                    if let Ok(all) = library.list() {
                        if let Some(wp) = all.iter().find(|w| {
                            w.metadata
                                .source
                                .eq_ignore_ascii_case(&src.to_string_lossy())
                        }) {
                            let _ = apply_wallpaper_by_id(
                                wp.id,
                                Some(dev),
                                library,
                                runtime,
                                manager,
                                known,
                                now,
                                active_benchmark,
                            );
                        }
                    }
                }
            }
            Response::HealthIssues(collect_health_issues(library, runtime))
        }
        Command::SetWallpaperGrading {
            wallpaper_id,
            brightness,
            contrast,
            saturation,
            gamma,
            ab_loop_a_secs,
            ab_loop_b_secs,
        } => {
            cache.invalidate_library();
            match library.update_video_grading_and_trim(
                wallpaper_id,
                brightness,
                contrast,
                saturation,
                gamma,
                ab_loop_a_secs,
                ab_loop_b_secs,
            ) {
                Ok(true) => {
                    if let Ok(Some(wp)) = library.get(wallpaper_id) {
                        for dev in known {
                            if assigned_source(runtime, dev).is_some_and(|p| {
                                p.to_string_lossy().eq_ignore_ascii_case(wp.source())
                            }) {
                                manager.apply_video_grading_and_trim(
                                    dev,
                                    brightness,
                                    contrast,
                                    saturation,
                                    gamma,
                                    ab_loop_a_secs,
                                    ab_loop_b_secs,
                                );
                            }
                        }
                    }
                    Response::Accepted
                }
                Ok(false) => {
                    return failure(ErrorCode::NotFound, "wallpaper not found".to_string())
                }
                Err(err) => return failure(ErrorCode::Internal, err.to_string()),
            }
        }
        Command::ExportDiagnosticsBundle { output_path } => {
            let mut active_wallpapers = Vec::new();
            for dev in known {
                if let Some(src) = assigned_source(runtime, dev) {
                    active_wallpapers.push(format!("{dev}: {}", src.display()));
                }
            }
            let issues = collect_health_issues(library, runtime);
            let recent_errors: Vec<String> = issues
                .iter()
                .map(|i| format!("{:?}: {}", i.kind, i.reason))
                .collect();
            let mut extra = std::collections::BTreeMap::new();
            extra.insert("health_issue_count".into(), issues.len().to_string());
            extra.insert(
                "audio_visualizer_enabled".into(),
                cache.audio_visualizer_enabled.to_string(),
            );
            extra.insert(
                "auto_accent_sync".into(),
                cache.auto_accent_sync.to_string(),
            );

            let unix_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let report = wallpaper_core::DiagnosticsReport {
                generated_at_utc: format!("{unix_secs}"),
                app_version: env!("CARGO_PKG_VERSION").to_string(),
                os_info: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
                profile: format!("{:?}", runtime.runtime.policy().profile),
                monitors: known.to_vec(),
                active_wallpapers,
                recent_errors,
                extra,
            };
            let mut log_files = Vec::new();
            if let Some(logs_dir) = crate::logging::logs_dir() {
                if let Ok(entries) = std::fs::read_dir(logs_dir) {
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if p.is_file() {
                            log_files.push(p);
                        }
                    }
                }
            }
            match wallpaper_core::export_diagnostics_bundle(
                std::path::Path::new(&output_path),
                &report,
                &log_files,
            ) {
                Ok(bytes) => Response::DiagnosticsExported {
                    path: output_path,
                    bytes,
                },
                Err(err) => return failure(ErrorCode::Internal, err),
            }
        }
        Command::SetAudioVisualizerEnabled { enabled } => {
            cache.audio_visualizer_enabled = enabled;
            let _ = library.set_setting(
                AUDIO_VISUALIZER_ENABLED_KEY,
                if enabled { "1" } else { "0" },
            );
            if !enabled {
                cache.audio_bands.clear();
                manager.push_audio_bands([0.0; 16]);
            }
            let widget_viz = widgets_config
                .get(wallpaper_core::DesktopWidgetKind::AudioVisualizer)
                .is_some_and(|w| w.enabled);
            audio_capture.set_enabled(enabled || widget_viz);
            Response::Accepted
        }
        Command::SetAutoAccentSync { enabled } => {
            cache.auto_accent_sync = enabled;
            let _ = library.set_setting(AUTO_ACCENT_SYNC_KEY, if enabled { "1" } else { "0" });
            cache.active_accent_rgb = if enabled {
                resolve_active_accent_rgb(library, runtime, known)
            } else {
                None
            };
            Response::Accepted
        }
    };

    ResponseEnvelope::new(request_id, result)
}

fn resolve_active_accent_rgb(
    library: &WallpaperLibrary,
    runtime: &RuntimeSupervisor,
    known: &[String],
) -> Option<[u8; 3]> {
    let wps = library.list().ok()?;
    for dev in known {
        let Some(src) = assigned_source(runtime, dev) else {
            continue;
        };
        let src_str = src.to_string_lossy();
        if let Some(wp) = wps
            .iter()
            .find(|w| w.metadata.source.eq_ignore_ascii_case(&src_str))
        {
            if let Some(rgb) = wp.metadata.dominant_color {
                return Some(rgb);
            }
            if let Some(ref thumb) = wp.metadata.thumbnail_path {
                if let Some(pal) =
                    wallpaper_core::extract_palette_from_image(std::path::Path::new(thumb))
                {
                    let _ = library.update_dominant_color(wp.id, pal.dominant_rgb);
                    return Some(pal.accent_rgb);
                }
            }
            if let Some(pal) = wallpaper_core::extract_palette_from_image(&src) {
                let _ = library.update_dominant_color(wp.id, pal.dominant_rgb);
                return Some(pal.accent_rgb);
            }
        }
    }
    None
}

fn collect_health_issues(
    library: &WallpaperLibrary,
    runtime: &RuntimeSupervisor,
) -> Vec<wallpaper_protocol::WallpaperHealthIssue> {
    let mut issues = Vec::new();
    if let Ok(wps) = library.list() {
        for wp in wps {
            if !std::path::Path::new(wp.source()).is_file() {
                issues.push(wallpaper_protocol::WallpaperHealthIssue {
                    wallpaper_id: Some(wp.id),
                    title: wp.title().to_string(),
                    monitor: None,
                    kind: wallpaper_protocol::HealthIssueKind::MissingFile,
                    reason: format!("Media file not found: {}", wp.source()),
                    source_path: Some(wp.source().to_string()),
                });
            } else if wp.metadata.processing_state == wallpaper_core::ProcessingStatus::Failed {
                issues.push(wallpaper_protocol::WallpaperHealthIssue {
                    wallpaper_id: Some(wp.id),
                    title: wp.title().to_string(),
                    monitor: None,
                    kind: wallpaper_protocol::HealthIssueKind::ProcessingFailed,
                    reason: wp
                        .metadata
                        .processing_error
                        .clone()
                        .unwrap_or_else(|| "Metadata/thumbnail extraction failed".into()),
                    source_path: Some(wp.source().to_string()),
                });
            }
        }
    }
    for h in runtime.health() {
        if !h.status.is_healthy() {
            issues.push(wallpaper_protocol::WallpaperHealthIssue {
                wallpaper_id: None,
                title: format!("Display {}", h.device),
                monitor: Some(h.device.clone()),
                kind: wallpaper_protocol::HealthIssueKind::PlayerFault,
                reason: format!("{:?}", h.status),
                source_path: assigned_source(runtime, &h.device)
                    .map(|p| p.to_string_lossy().to_string()),
            });
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_settings_battery_saver_persists_across_reload() {
        let library = WallpaperLibrary::in_memory().unwrap();
        let settings = PlaybackSettings {
            fullscreen_pause: FullscreenPauseMode::MaximizedAndFullscreen,
            pause_on_lock: false,
            pause_on_display_off: true,
            pause_on_suspend: false,
            pause_on_battery: true,
            adaptive_resource_mode: true,
            ..PlaybackSettings::default()
        };
        persist_playback_settings(&library, settings);
        let reloaded = load_playback_settings(&library);
        assert_eq!(reloaded, settings);

        let disabled = PlaybackSettings {
            pause_on_battery: false,
            adaptive_resource_mode: false,
            ..settings
        };
        persist_playback_settings(&library, disabled);
        assert_eq!(load_playback_settings(&library), disabled);
    }

    #[test]
    fn extended_performance_settings_persist_global_ram_and_scale() {
        let library = WallpaperLibrary::in_memory().unwrap();
        let _ = library.set_setting(TOTAL_RAM_BUDGET_KEY, "512");
        let _ = library.set_setting(GPU_VRAM_BUDGET_KEY, "1024");
        let _ = library.set_setting(SCENE_RENDER_SCALE_KEY, "0.78");
        let ext = load_extended_performance_settings(&library);
        assert_eq!(ext.total_ram_budget_mb, Some(512));
        assert_eq!(ext.gpu_vram_budget_mb, Some(1024));
        assert!((ext.scene_render_scale.unwrap() - 0.78).abs() < 1e-3);
    }

    #[test]
    fn profile_sample_accumulator_discards_warmup_and_computes_median_and_p95() {
        let t0 = Instant::now();
        let mut acc = ProfileSampleAccumulator::new(PerformanceProfile::Balanced, 140, 1, t0);
        // Warmup sample (0.5s < 1s) must be discarded
        acc.record(
            Some(10.0),
            99.0,
            999 * 1024 * 1024,
            t0 + Duration::from_millis(500),
        );
        // Post-warmup samples
        acc.record(
            Some(55.0),
            4.0,
            100 * 1024 * 1024,
            t0 + Duration::from_millis(1200),
        );
        acc.record(
            Some(60.0),
            6.0,
            120 * 1024 * 1024,
            t0 + Duration::from_millis(1500),
        );
        acc.record(
            Some(58.0),
            5.0,
            140 * 1024 * 1024,
            t0 + Duration::from_millis(1800),
        );
        // Second repeat
        acc.begin_repeat(160, t0 + Duration::from_secs(2));
        acc.record(
            Some(59.0),
            5.5,
            130 * 1024 * 1024,
            t0 + Duration::from_secs(3),
        );
        let summary = acc.finish(5, 2);
        assert_eq!(summary.profile, PerformanceProfile::Balanced);
        assert_eq!(summary.repeats, 2);
        assert_eq!(summary.warmup_secs, 1);
        assert_eq!(summary.median_startup_ms, 150);
        assert!((summary.median_fps.unwrap() - 58.5).abs() < 0.2);
        assert_eq!(summary.median_ram_mb, 125);
        assert_eq!(summary.peak_ram_mb, 140);
        assert!(summary.p95_cpu_percent >= 5.5 && summary.p95_cpu_percent <= 6.0);
    }

    struct TestDispatchHarness {
        root: PathBuf,
        library: WallpaperLibrary,
        pipeline: crate::pipeline::ExtractionPipeline,
        runtime: RuntimeSupervisor,
        manager: WallpaperManager,
        known: Vec<String>,
        active_benchmark: Option<ActiveBenchmark>,
        cache: DaemonCache,
        widgets_config: wallpaper_core::WidgetOverlaySettings,
        widget_overlay: wallpaper_windows::WidgetOverlayManager,
        system_stats: std::sync::Arc<std::sync::RwLock<wallpaper_core::SystemStats>>,
        telemetry_sampler: wallpaper_core::TelemetrySampler,
        media_monitor: wallpaper_windows::MediaSessionMonitor,
        audio_capture: wallpaper_windows::AudioVisualizerCapture,
        icon_policy: DesktopIconPolicy,
        desktop_shell: wallpaper_windows::DesktopShellManager,
    }

    impl TestDispatchHarness {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "rw_ipc_test_{}_{}_{}",
                name,
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let library = WallpaperLibrary::in_memory().unwrap();
            let pipeline =
                crate::pipeline::ExtractionPipeline::start(library.clone(), root.join("thumbs"));
            let assignment_store =
                SqliteAssignmentStore::open(root.join("assignments.db")).unwrap();
            let registry = MonitorRegistry::new(Box::new(assignment_store), None);
            let lifecycle = MonitorLifecycle::new(registry);
            let runtime_state =
                RuntimeState::new(PlaybackPolicy::for_profile(PerformanceProfile::Balanced));
            let runtime = RuntimeSupervisor::new(runtime_state, lifecycle, HealthPolicy::default());
            let manager = WallpaperManager::init_headless_for_test();
            let mut cache = DaemonCache::load(&library);
            cache.monitors = vec![wallpaper_protocol::MonitorInfo {
                id: "mon-1".into(),
                device_name: r"\\.\DISPLAY1".into(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                is_primary: true,
                work_x: 0,
                work_y: 0,
                work_width: 0,
                work_height: 0,
            }];
            let icon_policy = DesktopIconPolicy::load(&library);
            Self {
                root,
                library,
                pipeline,
                runtime,
                manager,
                known: vec![r"\\.\DISPLAY1".into()],
                active_benchmark: None,
                cache,
                widgets_config: wallpaper_core::WidgetOverlaySettings::default(),
                widget_overlay: wallpaper_windows::WidgetOverlayManager::new(),
                system_stats: std::sync::Arc::new(std::sync::RwLock::new(
                    wallpaper_core::SystemStats::default(),
                )),
                telemetry_sampler: wallpaper_core::TelemetrySampler::new(),
                media_monitor: wallpaper_windows::MediaSessionMonitor::new(),
                audio_capture: wallpaper_windows::AudioVisualizerCapture::new(),
                icon_policy,
                desktop_shell: wallpaper_windows::DesktopShellManager::new(),
            }
        }

        fn send(&mut self, command: wallpaper_protocol::Command) -> wallpaper_protocol::Response {
            let req = wallpaper_protocol::RequestEnvelope::new(command);
            let env = dispatch_ipc(
                req,
                &self.library,
                &self.pipeline,
                &mut self.runtime,
                &mut self.manager,
                &self.known,
                Instant::now(),
                &mut self.active_benchmark,
                &mut self.cache,
                &mut self.widgets_config,
                &mut self.widget_overlay,
                &self.system_stats,
                &mut self.telemetry_sampler,
                &self.media_monitor,
                &self.audio_capture,
                &mut self.icon_policy,
                &mut self.desktop_shell,
            );
            env.result
        }

        fn add_test_wallpaper(&self, title: &str, filename: &str) -> wallpaper_core::Wallpaper {
            let file_path = self.root.join(filename);
            std::fs::write(&file_path, b"dummy media bytes").unwrap();
            let wp = wallpaper_core::Wallpaper::new(
                title.to_string(),
                file_path.to_string_lossy().to_string(),
                wallpaper_core::WallpaperKind::Video,
            );
            self.library.insert(&wp).unwrap();
            wp
        }
    }

    impl Drop for TestDispatchHarness {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn bulk_update_wallpapers_updates_and_deletes() {
        let mut h = TestDispatchHarness::new("bulk");
        let w1 = h.add_test_wallpaper("One", "one.mp4");
        let w2 = h.add_test_wallpaper("Two", "two.mp4");

        let resp = h.send(wallpaper_protocol::Command::BulkUpdateWallpapers {
            wallpaper_ids: vec![w1.id, w2.id],
            favorite: Some(true),
            add_tags: vec!["scenic".into(), "4k".into()],
            set_collection: Some(Some("Nature".into())),
            delete: false,
        });
        assert!(matches!(
            resp,
            wallpaper_protocol::Response::BulkUpdated {
                updated: 2,
                deleted: 0
            }
        ));

        let loaded1 = h.library.get(w1.id).unwrap().unwrap();
        assert!(loaded1.metadata.is_favorite);
        assert_eq!(loaded1.metadata.collection.as_deref(), Some("Nature"));
        assert!(loaded1.metadata.tags.contains(&"scenic".to_string()));

        let del_resp = h.send(wallpaper_protocol::Command::BulkUpdateWallpapers {
            wallpaper_ids: vec![w1.id],
            favorite: None,
            add_tags: vec![],
            set_collection: None,
            delete: true,
        });
        assert!(matches!(
            del_resp,
            wallpaper_protocol::Response::BulkUpdated {
                updated: 0,
                deleted: 1
            }
        ));
        assert!(h.library.get(w1.id).unwrap().is_none());
    }

    #[test]
    fn layout_profiles_save_list_apply_and_delete() {
        let mut h = TestDispatchHarness::new("layouts");
        let resp = h.send(wallpaper_protocol::Command::SaveLayoutProfile {
            name: "Desk Setup".into(),
            auto_apply: true,
        });
        let saved_id = match resp {
            wallpaper_protocol::Response::LayoutProfiles(list) => {
                assert_eq!(list.len(), 1);
                assert_eq!(list[0].name, "Desk Setup");
                assert!(list[0].auto_apply);
                list[0].id.clone()
            }
            other => panic!("unexpected response: {other:?}"),
        };

        let listed = h.send(wallpaper_protocol::Command::GetLayoutProfiles);
        assert!(matches!(
            listed,
            wallpaper_protocol::Response::LayoutProfiles(ref v) if v.len() == 1
        ));

        let applied = h.send(wallpaper_protocol::Command::ApplyLayoutProfile {
            id: saved_id.clone(),
        });
        assert!(matches!(applied, wallpaper_protocol::Response::Accepted));

        let deleted = h.send(wallpaper_protocol::Command::DeleteLayoutProfile { id: saved_id });
        assert!(matches!(
            deleted,
            wallpaper_protocol::Response::LayoutProfiles(ref v) if v.is_empty()
        ));
    }

    #[test]
    fn health_issues_detects_missing_file_and_repairs_path() {
        let mut h = TestDispatchHarness::new("health");
        let wp = h.add_test_wallpaper("Broken", "missing.mp4");
        std::fs::remove_file(wp.source()).unwrap();

        let issues = match h.send(wallpaper_protocol::Command::GetHealthIssues) {
            wallpaper_protocol::Response::HealthIssues(v) => v,
            other => panic!("unexpected response: {other:?}"),
        };
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].wallpaper_id, Some(wp.id));
        assert_eq!(
            issues[0].kind,
            wallpaper_protocol::HealthIssueKind::MissingFile
        );

        let replacement = h.root.join("repaired.mp4");
        std::fs::write(&replacement, b"valid").unwrap();
        let after = match h.send(wallpaper_protocol::Command::RepairWallpaperPath {
            wallpaper_id: wp.id,
            new_path: replacement.to_string_lossy().to_string(),
        }) {
            wallpaper_protocol::Response::HealthIssues(v) => v,
            other => panic!("unexpected response: {other:?}"),
        };
        assert!(after.is_empty());
        let reloaded = h.library.get(wp.id).unwrap().unwrap();
        assert_eq!(reloaded.source(), replacement.to_string_lossy());
    }

    #[test]
    fn rwpack_zip_export_and_import_roundtrip() {
        let mut h = TestDispatchHarness::new("rwpack");
        let wp = h.add_test_wallpaper("Pack Source", "pack_video.mp4");
        let out_zip = h.root.join("export.rwpack.zip");

        let exported = h.send(wallpaper_protocol::Command::ExportWallpaperPack {
            wallpaper_id: wp.id,
            output_path: out_zip.to_string_lossy().to_string(),
        });
        match exported {
            wallpaper_protocol::Response::PackExported { path, bytes } => {
                assert!(bytes > 0);
                assert!(std::path::Path::new(&path).is_file());
            }
            other => panic!("unexpected response: {other:?}"),
        }

        let imported = h.send(wallpaper_protocol::Command::ImportWallpaper {
            path: out_zip.to_string_lossy().to_string(),
            title: Some("Imported Pack".into()),
            replace_existing: false,
        });
        assert!(matches!(imported, wallpaper_protocol::Response::Accepted));
        let all = h.library.list().unwrap();
        assert!(all.iter().any(|w| w.title() == "Imported Pack"));
    }

    #[test]
    fn audio_rules_and_grading_trim_persist_via_ipc() {
        let mut h = TestDispatchHarness::new("grading");
        let wp = h.add_test_wallpaper("Graded", "graded.mp4");

        let audio_resp = h.send(wallpaper_protocol::Command::SetWallpaperAudioRules {
            wallpaper_id: wp.id,
            volume: 35,
            mute: false,
            mute_on_battery: true,
            mute_when_apps: vec!["discord.exe".into()],
        });
        assert!(matches!(audio_resp, wallpaper_protocol::Response::Accepted));

        let grade_resp = h.send(wallpaper_protocol::Command::SetWallpaperGrading {
            wallpaper_id: wp.id,
            brightness: 12,
            contrast: -8,
            saturation: 20,
            gamma: 5,
            ab_loop_a_secs: Some(1.5),
            ab_loop_b_secs: Some(9.0),
        });
        assert!(matches!(grade_resp, wallpaper_protocol::Response::Accepted));

        let loaded = h.library.get(wp.id).unwrap().unwrap();
        assert_eq!(loaded.config.volume, 35);
        assert!(loaded.config.mute_on_battery);
        assert_eq!(
            loaded.config.mute_when_apps,
            vec!["discord.exe".to_string()]
        );
        assert_eq!(loaded.config.brightness, 12);
        assert_eq!(loaded.config.contrast, -8);
        assert_eq!(loaded.config.saturation, 20);
        assert_eq!(loaded.config.gamma, 5);
        assert_eq!(loaded.config.ab_loop_a_secs, Some(1.5));
        assert_eq!(loaded.config.ab_loop_b_secs, Some(9.0));
    }

    #[test]
    fn accessibility_visualizer_accent_sync_and_diagnostics_export() {
        let mut h = TestDispatchHarness::new("diag");
        let acc = wallpaper_core::AccessibilitySettings {
            reduced_motion: true,
            lower_contrast: true,
            motion_intensity: 0.4,
            quick_pause_all: false,
        };
        assert!(matches!(
            h.send(wallpaper_protocol::Command::SetAccessibilitySettings { settings: acc }),
            wallpaper_protocol::Response::Accepted
        ));
        assert!(matches!(
            h.send(wallpaper_protocol::Command::SetAudioVisualizerEnabled { enabled: true }),
            wallpaper_protocol::Response::Accepted
        ));
        assert!(matches!(
            h.send(wallpaper_protocol::Command::SetAutoAccentSync { enabled: true }),
            wallpaper_protocol::Response::Accepted
        ));

        let snap = match h.send(wallpaper_protocol::Command::GetDashboardSnapshot) {
            wallpaper_protocol::Response::DashboardSnapshot(s) => s,
            other => panic!("unexpected response: {other:?}"),
        };
        assert!(snap.accessibility.reduced_motion);
        assert!(snap.accessibility.lower_contrast);
        assert!(snap.audio_visualizer_enabled);
        assert!(snap.auto_accent_sync);

        let diag_zip = h.root.join("diag.zip");
        match h.send(wallpaper_protocol::Command::ExportDiagnosticsBundle {
            output_path: diag_zip.to_string_lossy().to_string(),
        }) {
            wallpaper_protocol::Response::DiagnosticsExported { path, bytes } => {
                assert!(bytes > 0);
                assert!(std::path::Path::new(&path).is_file());
            }
            other => panic!("unexpected response: {other:?}"),
        }
    }
}
