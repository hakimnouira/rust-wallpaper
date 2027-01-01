//! Versioned, bounded messages shared between the daemon and desktop clients.
//! The wire format is one UTF-8 JSON envelope per line. The framing helpers enforce
//! a hard limit before growing the input buffer without bound.

#[cfg(windows)]
pub mod client;

use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use uuid::Uuid;
use wallpaper_core::{
    AccessibilitySettings, MonitorLayoutProfile, PerformanceProfile, PlaybackSettings,
    PlaybackState, SceneCreatorSpec, VideoQuality, Wallpaper, WallpaperId, WallpaperScaleMode,
    WallpaperTransition,
};

/// Increment when an incompatible wire-contract change is made.
pub const PROTOCOL_VERSION: u16 = 1;
/// Maximum encoded envelope size (excluding the trailing newline).
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequestEnvelope {
    pub protocol_version: u16,
    pub request_id: Uuid,
    pub command: Command,
}

impl RequestEnvelope {
    pub fn new(command: Command) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            request_id: Uuid::new_v4(),
            command,
        }
    }

    /// Validate compatibility before dispatching a request.
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.protocol_version != PROTOCOL_VERSION {
            return Err(ProtocolError::VersionMismatch {
                received: self.protocol_version,
                supported: PROTOCOL_VERSION,
            });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", content = "payload", rename_all = "snake_case")]
pub enum Command {
    Ping,
    ListMonitors,
    ListWallpapers,
    ImportWallpaper {
        path: String,
        title: Option<String>,
        #[serde(default)]
        replace_existing: bool,
    },
    /// Inspect a candidate file or archive before importing into the library.
    PreviewImport {
        path: String,
    },
    RemoveWallpaper {
        wallpaper_id: WallpaperId,
    },
    RetryProcessing {
        wallpaper_id: WallpaperId,
    },
    SetProfile {
        profile: PerformanceProfile,
    },
    GetProfile,
    GetPlaybackSettings,
    /// Persistent playback automation: fullscreen threshold and system-event pauses.
    SetPlaybackSettings(PlaybackSettings),
    ApplyWallpaper {
        wallpaper_id: WallpaperId,
        monitor: Option<String>,
    },
    UnassignWallpaper {
        monitor: String,
    },
    Pause {
        monitor: Option<String>,
    },
    Resume {
        monitor: Option<String>,
    },
    Stop {
        monitor: Option<String>,
    },
    SetVolume {
        monitor: Option<String>,
        volume: u32,
    },
    SetMute {
        monitor: Option<String>,
        muted: bool,
    },
    GetStatus {
        monitor: Option<String>,
    },
    SetPerformanceSettings {
        target_fps: Option<u32>,
        ram_budget_mb: Option<u32>,
        quality: VideoQuality,
        #[serde(default)]
        total_ram_budget_mb: Option<u32>,
        #[serde(default)]
        scene_render_scale: Option<f32>,
        #[serde(default)]
        gpu_vram_budget_mb: Option<u32>,
    },
    GetPerformanceSettings,
    SetWallpaperRotation {
        wallpaper_id: WallpaperId,
        rotation: u32,
    },
    /// Update per-wallpaper playback speed, fit/fill scale mode, volume, or mute.
    SetWallpaperPlayback {
        wallpaper_id: WallpaperId,
        playback_speed_pct: Option<u32>,
        scale_mode: Option<WallpaperScaleMode>,
        volume: Option<u32>,
        mute: Option<bool>,
    },
    BenchmarkWallpaper {
        wallpaper_id: WallpaperId,
        monitor: Option<String>,
    },
    /// Run a bounded side-by-side comparison of one wallpaper under two profiles.
    CompareProfiles {
        wallpaper_id: WallpaperId,
        monitor: Option<String>,
        profile_a: PerformanceProfile,
        profile_b: PerformanceProfile,
        #[serde(default)]
        duration_secs: Option<u64>,
        #[serde(default)]
        mode: ComparisonMode,
        #[serde(default)]
        warmup_secs: Option<u64>,
        #[serde(default)]
        repeats: Option<u32>,
    },
    /// Query the active or most recent profile comparison result.
    GetProfileComparison,
    SavePlaylist {
        playlist: wallpaper_core::WallpaperPlaylist,
    },
    ListPlaylists,
    DeletePlaylist {
        playlist_id: String,
    },
    /// Stop the daemon and all wallpaper players after acknowledging the request.
    Quit,
    /// Query the full status of the browser companion extension.
    GetExtensionStatus,
    /// Enable or disable the browser companion extension.
    SetExtensionEnabled {
        enabled: bool,
    },
    /// Fetch all dashboard state in a single batched IPC round-trip.
    GetDashboardSnapshot,
    /// Mark or unmark a wallpaper as favorite.
    SetFavorite {
        wallpaper_id: WallpaperId,
        favorite: bool,
    },
    /// Persist and activate a playlist (or clear with `None`) in the daemon.
    SetActivePlaylist {
        playlist_id: Option<String>,
    },
    /// Persist auto-cycle rotation settings in the daemon.
    SetAutoCycle {
        enabled: bool,
        interval_secs: u64,
        shuffle: bool,
    },
    /// Query persistent floating desktop widget overlay settings.
    GetWidgetsConfig,
    /// Update and persist floating desktop widget overlay settings.
    SetWidgetsConfig(wallpaper_core::WidgetOverlaySettings),
    /// Query the latest live system telemetry snapshot.
    GetSystemStats,
    /// Query per-scene live settings (`scene_settings.json`) for a 4K Scene wallpaper.
    GetSceneSettings {
        wallpaper_id: WallpaperId,
    },
    /// Update and persist per-scene live settings (`scene_settings.json`) for a 4K Scene wallpaper.
    SetSceneSettings {
        wallpaper_id: WallpaperId,
        settings: wallpaper_core::SceneUserSettings,
    },
    /// Show or hide Windows desktop icons (`SHELLDLL_DefView` / `SysListView32`).
    SetDesktopIconsHidden {
        hidden: bool,
    },
    /// Query current desktop icons visibility and policy.
    GetDesktopIconsState,
    /// Configure desktop icon auto-hide & exit-restore policy.
    SetDesktopIconsPolicy {
        auto_hide_when_active: bool,
        restore_on_exit: bool,
    },
    /// Send a media transport command (`play_pause`, `next`, `prev`) via Windows GSMTC.
    MediaControl {
        action: String,
    },
    /// Seek active media session to `position_secs` via Windows GSMTC.
    MediaSeek {
        position_secs: u64,
    },
    /// Launch a desktop app/shortcut/URI from a widget or dock.
    LaunchShortcut {
        target_path: String,
    },
    /// Enable or disable the complete macOS Layout Mode preset.
    ApplyMacLayoutPreset {
        enabled: bool,
    },
    /// Trim daemon working-set memory and return updated RAM usage.
    TrimMemory,
    /// Safely clean orphaned thumbnails, stale downloads, scenes, streams, and old logs.
    CleanupStorage,
    /// List all imported custom icon packs.
    ListIconPacks,
    /// Import an icon pack archive (`.zip`, `.rar`, `.7z`).
    ImportIconPack {
        path: String,
        name: Option<String>,
        source_url: Option<String>,
    },
    /// Apply an imported icon pack across system icons, shortcuts, dock, and app groups.
    ApplyIconPack {
        pack_id: String,
    },
    /// Delete an imported icon pack by ID.
    DeleteIconPack {
        pack_id: String,
    },
    /// Restore Windows system icons, backed-up shortcuts, and dock/group icons.
    RestoreAllIcons,
    /// Export portable setup (monitor assignments, playlists, settings, automation rules) as JSON.
    ExportSetup,
    /// Restore a portable setup JSON backup on this machine.
    RestoreSetup {
        json: String,
    },
    /// Query configured automation rules.
    GetAutomationRules,
    /// Save and activate automation rules.
    SaveAutomationRules {
        rules: Vec<wallpaper_core::AutomationRule>,
    },
    /// Update user-assigned tags and collection for a wallpaper.
    SetWallpaperOrganization {
        wallpaper_id: WallpaperId,
        tags: Vec<String>,
        collection: Option<String>,
    },
    /// Monitor layout profiles (save, apply, delete, list).
    GetLayoutProfiles,
    SaveLayoutProfile {
        name: String,
        #[serde(default)]
        auto_apply: bool,
    },
    ApplyLayoutProfile {
        id: String,
    },
    DeleteLayoutProfile {
        id: String,
    },
    /// Configure wallpaper switch transition style & duration.
    SetTransitionSettings {
        transition: WallpaperTransition,
        duration_ms: u32,
    },
    /// Configure accessibility settings (reduced motion, lower contrast, motion intensity, quick pause).
    SetAccessibilitySettings {
        settings: AccessibilitySettings,
    },
    /// Configure per-wallpaper audio rules (default volume, mute, mute on battery, mute when apps active).
    SetWallpaperAudioRules {
        wallpaper_id: WallpaperId,
        volume: u32,
        mute: bool,
        mute_on_battery: bool,
        mute_when_apps: Vec<String>,
    },
    /// Apply bulk actions to multiple wallpapers at once.
    BulkUpdateWallpapers {
        wallpaper_ids: Vec<WallpaperId>,
        #[serde(default)]
        favorite: Option<bool>,
        #[serde(default)]
        add_tags: Vec<String>,
        #[serde(default)]
        set_collection: Option<Option<String>>,
        #[serde(default)]
        delete: bool,
    },
    /// Create a new custom procedural scene wallpaper and add it to the library.
    CreateCustomScene {
        spec: SceneCreatorSpec,
    },
    /// Export a shareable `.rwpack.zip` bundle for a wallpaper.
    ExportWallpaperPack {
        wallpaper_id: WallpaperId,
        output_path: String,
    },
    /// Inspect wallpaper & player health issues and perform repairs.
    GetHealthIssues,
    RepairWallpaperPath {
        wallpaper_id: WallpaperId,
        new_path: String,
    },
    ResetWallpaperSettings {
        wallpaper_id: WallpaperId,
    },
    RetryWallpaper {
        #[serde(default)]
        wallpaper_id: Option<WallpaperId>,
        #[serde(default)]
        monitor: Option<String>,
    },
    /// Update per-wallpaper color grading and optional A-B loop range.
    SetWallpaperGrading {
        wallpaper_id: WallpaperId,
        brightness: i32,
        contrast: i32,
        saturation: i32,
        gamma: i32,
        #[serde(default)]
        ab_loop_a_secs: Option<f64>,
        #[serde(default)]
        ab_loop_b_secs: Option<f64>,
    },
    /// Export a diagnostics zip bundle to the specified path.
    ExportDiagnosticsBundle {
        output_path: String,
    },
    /// Enable or disable the WASAPI audio visualizer / audio-reactive shader pipeline.
    SetAudioVisualizerEnabled {
        enabled: bool,
    },
    /// Enable or disable automatic Windows accent color sync from the active wallpaper.
    SetAutoAccentSync {
        enabled: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: String,
    pub device_name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
    /// Work area (monitor minus taskbar/docked bars) in virtual-desktop px.
    /// Zero sizes mean "unknown" - fall back to the full monitor rect.
    #[serde(default)]
    pub work_x: i32,
    #[serde(default)]
    pub work_y: i32,
    #[serde(default)]
    pub work_width: u32,
    #[serde(default)]
    pub work_height: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerStatusInfo {
    pub monitor: String,
    pub state: PlaybackState,
    pub active_decoder: String,
    pub memory_bytes: u64,
    pub suspended: bool,
    pub suspension_reasons: Vec<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub renderer: String,
    #[serde(default)]
    pub cpu_percent: f32,
    #[serde(default)]
    pub measured_fps: Option<f32>,
    #[serde(default)]
    pub effective_render_scale: Option<f32>,
    #[serde(default)]
    pub estimated_gpu_texture_bytes: u64,
    #[serde(default)]
    pub estimated_gpu_framebuffer_bytes: u64,
    #[serde(default)]
    pub adaptive_throttled: bool,
    #[serde(default)]
    pub adaptive_reason: Option<String>,
    #[serde(default)]
    pub effective_fps_cap: Option<u32>,
}

/// Whether a profile comparison tests render quality/resource presets or playback pause policies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonMode {
    #[default]
    RenderQuality,
    PlaybackPolicy,
}

/// Measured resource summary for one profile in a [`ProfileComparisonResult`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileBenchmarkSample {
    pub profile: PerformanceProfile,
    pub avg_fps: Option<f32>,
    pub avg_cpu_percent: f32,
    pub peak_cpu_percent: f32,
    pub avg_ram_mb: u32,
    pub peak_ram_mb: u32,
    pub startup_ms: u64,
    pub duration_secs: u64,
    #[serde(default)]
    pub median_fps: Option<f32>,
    #[serde(default)]
    pub p95_cpu_percent: f32,
    #[serde(default)]
    pub median_ram_mb: u32,
    #[serde(default)]
    pub median_startup_ms: u64,
    #[serde(default)]
    pub repeats: u32,
    #[serde(default)]
    pub warmup_secs: u64,
}

/// Result (or in-progress status) of a finite two-profile comparison.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileComparisonResult {
    pub wallpaper_id: WallpaperId,
    pub monitor: String,
    pub profile_a: Option<ProfileBenchmarkSample>,
    pub profile_b: Option<ProfileBenchmarkSample>,
    pub in_progress: bool,
    pub status_text: String,
    #[serde(default)]
    pub mode: ComparisonMode,
}

/// Complete batched snapshot returned by `Command::GetDashboardSnapshot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashboardSnapshot {
    pub monitors: Vec<MonitorInfo>,
    pub wallpapers: Vec<Wallpaper>,
    pub playlists: Vec<wallpaper_core::WallpaperPlaylist>,
    pub players: Vec<PlayerStatusInfo>,
    pub profile: PerformanceProfile,
    pub playback_settings: PlaybackSettings,
    pub target_fps: Option<u32>,
    pub ram_budget_mb: Option<u32>,
    pub quality: VideoQuality,
    pub extension_registered: bool,
    pub extension_crx_available: bool,
    pub extension_crx_path: Option<String>,
    pub extension_unpacked_available: bool,
    pub extension_browsers: Vec<BrowserInfo>,
    pub extension_id: String,
    pub extension_version: String,
    #[serde(default)]
    pub active_playlist_id: Option<String>,
    #[serde(default)]
    pub auto_cycle_enabled: bool,
    #[serde(default)]
    pub auto_cycle_interval_secs: u64,
    #[serde(default)]
    pub auto_cycle_shuffle: bool,
    #[serde(default)]
    pub widgets_config: wallpaper_core::WidgetOverlaySettings,
    #[serde(default)]
    pub system_stats: wallpaper_core::SystemStats,
    #[serde(default)]
    pub desktop_icons_hidden: bool,
    #[serde(default)]
    pub desktop_icons_auto_hide: bool,
    #[serde(default)]
    pub desktop_icons_restore_on_exit: bool,
    #[serde(default)]
    pub daemon_ram_bytes: u64,
    #[serde(default)]
    pub total_ram_budget_mb: Option<u32>,
    #[serde(default)]
    pub scene_render_scale: Option<f32>,
    #[serde(default)]
    pub adaptive_active: bool,
    #[serde(default)]
    pub adaptive_reason: Option<String>,
    #[serde(default)]
    pub effective_fps_cap: Option<u32>,
    #[serde(default)]
    pub effective_render_scale: f32,
    #[serde(default)]
    pub gpu_vram_budget_mb: Option<u32>,
    #[serde(default)]
    pub profile_comparison: Option<ProfileComparisonResult>,
    #[serde(default)]
    pub automation_rules: Vec<wallpaper_core::AutomationRule>,
    #[serde(default)]
    pub active_automation_rule: Option<String>,
    #[serde(default)]
    pub layout_profiles: Vec<MonitorLayoutProfile>,
    #[serde(default)]
    pub active_topology_signature: String,
    #[serde(default)]
    pub transition: WallpaperTransition,
    #[serde(default = "default_snapshot_transition_ms")]
    pub transition_duration_ms: u32,
    #[serde(default)]
    pub accessibility: AccessibilitySettings,
    #[serde(default)]
    pub health_issue_count: usize,
    #[serde(default)]
    pub audio_visualizer_enabled: bool,
    #[serde(default)]
    pub auto_accent_sync: bool,
    #[serde(default)]
    pub active_accent_rgb: Option<[u8; 3]>,
    #[serde(default)]
    pub audio_bands: Vec<u8>,
}

fn default_snapshot_transition_ms() -> u32 {
    350
}

/// Classification of a wallpaper or player health issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthIssueKind {
    MissingFile,
    ProcessingFailed,
    PlayerFault,
}

/// Actionable health issue shown in the Health & Repair screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallpaperHealthIssue {
    pub wallpaper_id: Option<WallpaperId>,
    pub title: String,
    pub monitor: Option<String>,
    pub kind: HealthIssueKind,
    pub reason: String,
    pub source_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserInfo {
    pub name: String,
    pub exe_path: Option<String>,
    pub registered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    ProtocolMismatch,
    InvalidRequest,
    NotFound,
    Unsupported,
    RuntimeFailure,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResponseEnvelope {
    pub protocol_version: u16,
    pub request_id: Uuid,
    pub result: Response,
}

impl ResponseEnvelope {
    pub fn new(request_id: Uuid, result: Response) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            request_id,
            result,
        }
    }

    pub fn success(request_id: Uuid, result: Response) -> Self {
        Self::new(request_id, result)
    }

    pub fn error(request_id: Uuid, code: ErrorCode, message: impl Into<String>) -> Self {
        Self::new(
            request_id,
            Response::Error {
                code,
                message: message.into(),
            },
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "result", content = "payload", rename_all = "snake_case")]
pub enum Response {
    Pong,
    MonitorList(Vec<MonitorInfo>),
    WallpaperList(Vec<Wallpaper>),
    PlaybackChanged {
        wallpaper_id: Option<WallpaperId>,
        monitor: Option<String>,
        state: PlaybackState,
    },
    PlayerStatus(Vec<PlayerStatusInfo>),
    Profile(PerformanceProfile),
    PlaybackSettings(PlaybackSettings),
    PerformanceSettings {
        target_fps: Option<u32>,
        ram_budget_mb: Option<u32>,
        quality: VideoQuality,
        #[serde(default)]
        total_ram_budget_mb: Option<u32>,
        #[serde(default)]
        scene_render_scale: Option<f32>,
        #[serde(default)]
        gpu_vram_budget_mb: Option<u32>,
    },
    ProfileComparison(Option<ProfileComparisonResult>),
    PlaylistList(Vec<wallpaper_core::WallpaperPlaylist>),
    /// Browser companion extension status — serialized from wallpaper_windows::ExtensionStatus.
    ExtensionStatus {
        registered: bool,
        crx_available: bool,
        crx_path: Option<String>,
        unpacked_available: bool,
        browsers: Vec<BrowserInfo>,
        extension_id: String,
        version: String,
    },
    DashboardSnapshot(Box<DashboardSnapshot>),
    WidgetsConfig(wallpaper_core::WidgetOverlaySettings),
    SystemStats(Box<wallpaper_core::SystemStats>),
    SceneSettings(wallpaper_core::SceneUserSettings),
    DesktopIconsState {
        hidden: bool,
        auto_hide_when_active: bool,
        restore_on_exit: bool,
    },
    MemoryTrimmed {
        daemon_ram_bytes: u64,
    },
    StorageCleaned {
        files_removed: u64,
        dirs_removed: u64,
        bytes_freed: u64,
    },
    IconPacks(Vec<wallpaper_core::ImportedIconPack>),
    IconPackImported(wallpaper_core::ImportedIconPack),
    IconPackApplied {
        system_matched: usize,
        shortcuts_matched: usize,
        dock_matched: usize,
        groups_matched: usize,
    },
    SetupExported {
        json: String,
    },
    SetupRestored {
        playlists_restored: usize,
        assignments_restored: usize,
        rules_restored: usize,
        warnings: Vec<String>,
    },
    AutomationRules(Vec<wallpaper_core::AutomationRule>),
    ImportPreview(wallpaper_core::ImportPreview),
    LayoutProfiles(Vec<MonitorLayoutProfile>),
    PackExported {
        path: String,
        bytes: u64,
    },
    HealthIssues(Vec<WallpaperHealthIssue>),
    BulkUpdated {
        updated: usize,
        deleted: usize,
    },
    DiagnosticsExported {
        path: String,
        bytes: u64,
    },
    Accepted,
    Error {
        code: ErrorCode,
        message: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("protocol version mismatch: client sent {received}, server supports {supported}")]
    VersionMismatch { received: u16, supported: u16 },
    #[error("frame exceeds maximum size of {MAX_FRAME_BYTES} bytes")]
    FrameTooLarge,
    #[error("unexpected end of stream while reading a frame")]
    UnexpectedEof,
    #[error("invalid JSON envelope: {0}")]
    Json(#[from] serde_json::Error),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

/// Read one newline-terminated frame without allowing unbounded buffering.
pub fn read_frame<R: Read>(reader: &mut R) -> Result<Vec<u8>, ProtocolError> {
    let mut frame = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    loop {
        match reader.read(&mut byte)? {
            0 if frame.is_empty() => return Err(ProtocolError::UnexpectedEof),
            0 => return Err(ProtocolError::UnexpectedEof),
            _ if byte[0] == b'\n' => return Ok(frame),
            _ => {
                if frame.len() == MAX_FRAME_BYTES {
                    return Err(ProtocolError::FrameTooLarge);
                }
                frame.push(byte[0]);
            }
        }
    }
}

pub fn read_request<R: Read>(reader: &mut R) -> Result<RequestEnvelope, ProtocolError> {
    let frame = read_frame(reader)?;
    Ok(serde_json::from_slice(&frame)?)
}

pub fn write_response<W: Write>(
    writer: &mut W,
    response: &ResponseEnvelope,
) -> Result<(), ProtocolError> {
    let encoded = serde_json::to_vec(response)?;
    if encoded.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge);
    }
    writer.write_all(&encoded)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn request_round_trips_and_validates_version() {
        let request = RequestEnvelope::new(Command::Ping);
        let encoded = serde_json::to_vec(&request).unwrap();
        let decoded: RequestEnvelope = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, request);
        decoded.validate().unwrap();
    }

    #[test]
    fn library_mutation_commands_round_trip() {
        let import = RequestEnvelope::new(Command::ImportWallpaper {
            path: r"C:\\Wallpapers\\demo.mp4".into(),
            title: Some("Demo".into()),
            replace_existing: false,
        });
        let encoded = serde_json::to_vec(&import).unwrap();
        let decoded: RequestEnvelope = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, import);

        let remove = RequestEnvelope::new(Command::RemoveWallpaper {
            wallpaper_id: WallpaperId::new(),
        });
        let encoded = serde_json::to_vec(&remove).unwrap();
        let decoded: RequestEnvelope = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, remove);

        let retry = RequestEnvelope::new(Command::RetryProcessing {
            wallpaper_id: WallpaperId::new(),
        });
        let encoded = serde_json::to_vec(&retry).unwrap();
        let decoded: RequestEnvelope = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, retry);

        let profile = RequestEnvelope::new(Command::SetProfile {
            profile: PerformanceProfile::Eco,
        });
        let encoded = serde_json::to_vec(&profile).unwrap();
        let decoded: RequestEnvelope = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, profile);

        let unassign = RequestEnvelope::new(Command::UnassignWallpaper {
            monitor: r"\\.\DISPLAY1".into(),
        });
        let encoded = serde_json::to_vec(&unassign).unwrap();
        let decoded: RequestEnvelope = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, unassign);

        let quit = RequestEnvelope::new(Command::Quit);
        let encoded = serde_json::to_vec(&quit).unwrap();
        let decoded: RequestEnvelope = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, quit);
    }

    #[test]
    fn playback_settings_round_trip() {
        use wallpaper_core::{FullscreenPauseMode, PlaybackSettings};

        let settings = PlaybackSettings {
            fullscreen_pause: FullscreenPauseMode::ExclusiveOnly,
            pause_on_lock: false,
            pause_on_display_off: true,
            pause_on_suspend: false,
            pause_on_battery: false,
            adaptive_resource_mode: true,
            ..PlaybackSettings::default()
        };
        let request = RequestEnvelope::new(Command::SetPlaybackSettings(settings));
        let encoded = serde_json::to_vec(&request).unwrap();
        assert_eq!(
            serde_json::from_slice::<RequestEnvelope>(&encoded).unwrap(),
            request
        );

        let response = ResponseEnvelope::new(Uuid::new_v4(), Response::PlaybackSettings(settings));
        let encoded = serde_json::to_vec(&response).unwrap();
        assert_eq!(
            serde_json::from_slice::<ResponseEnvelope>(&encoded).unwrap(),
            response
        );
    }

    #[test]
    fn version_mismatch_is_reported() {
        let mut request = RequestEnvelope::new(Command::Ping);
        request.protocol_version = PROTOCOL_VERSION + 1;
        assert!(matches!(
            request.validate(),
            Err(ProtocolError::VersionMismatch { .. })
        ));
    }

    #[test]
    fn bounded_frame_reader_accepts_one_line() {
        let mut input = Cursor::new(br#"{"ok":true}"#.to_vec());
        input.get_mut().extend_from_slice(b"\nnext");
        assert_eq!(read_frame(&mut input).unwrap(), br#"{"ok":true}"#.to_vec());
    }

    #[test]
    fn frame_reader_rejects_oversized_input() {
        let input = vec![b'x'; MAX_FRAME_BYTES + 1];
        assert!(matches!(
            read_frame(&mut Cursor::new(input)),
            Err(ProtocolError::FrameTooLarge)
        ));
    }

    #[test]
    fn response_writer_emits_newline_delimited_json() {
        let request_id = Uuid::new_v4();
        let response = ResponseEnvelope::new(request_id, Response::Pong);
        let mut output = Vec::new();
        write_response(&mut output, &response).unwrap();
        assert_eq!(output.last(), Some(&b'\n'));
        let decoded: ResponseEnvelope =
            serde_json::from_slice(&output[..output.len() - 1]).unwrap();
        assert_eq!(decoded, response);
    }

    #[test]
    fn dashboard_and_rotation_commands_round_trip() {
        for command in [
            Command::GetDashboardSnapshot,
            Command::SetFavorite {
                wallpaper_id: WallpaperId::new(),
                favorite: true,
            },
            Command::SetActivePlaylist {
                playlist_id: Some("pl-1".into()),
            },
            Command::SetAutoCycle {
                enabled: true,
                interval_secs: 600,
                shuffle: false,
            },
        ] {
            let req = RequestEnvelope::new(command);
            let encoded = serde_json::to_vec(&req).unwrap();
            let decoded: RequestEnvelope = serde_json::from_slice(&encoded).unwrap();
            assert_eq!(decoded, req);
        }

        let snap = DashboardSnapshot {
            monitors: Vec::new(),
            wallpapers: Vec::new(),
            playlists: Vec::new(),
            players: vec![PlayerStatusInfo {
                monitor: r"\\.\DISPLAY1".into(),
                state: PlaybackState::Playing,
                active_decoder: "d3d11va".into(),
                memory_bytes: 1024,
                suspended: false,
                suspension_reasons: Vec::new(),
                source: Some("video.mp4".into()),
                renderer: "d3d11va".into(),
                cpu_percent: 1.5,
                measured_fps: Some(60.0),
                effective_render_scale: Some(1.0),
                estimated_gpu_texture_bytes: 0,
                estimated_gpu_framebuffer_bytes: 1920 * 1080 * 12,
                adaptive_throttled: false,
                adaptive_reason: None,
                effective_fps_cap: Some(60),
            }],
            profile: PerformanceProfile::Balanced,
            playback_settings: PlaybackSettings::default(),
            target_fps: Some(30),
            ram_budget_mb: Some(64),
            quality: VideoQuality::Balanced,
            extension_registered: false,
            extension_crx_available: false,
            extension_crx_path: None,
            extension_unpacked_available: false,
            extension_browsers: Vec::new(),
            extension_id: "id".into(),
            extension_version: "1.0.0".into(),
            active_playlist_id: None,
            auto_cycle_enabled: false,
            auto_cycle_interval_secs: 900,
            auto_cycle_shuffle: true,
            widgets_config: wallpaper_core::WidgetOverlaySettings::default(),
            system_stats: wallpaper_core::SystemStats::default(),
            desktop_icons_hidden: false,
            desktop_icons_auto_hide: false,
            desktop_icons_restore_on_exit: true,
            daemon_ram_bytes: 0,
            total_ram_budget_mb: Some(512),
            scene_render_scale: Some(0.85),
            adaptive_active: true,
            adaptive_reason: Some("Battery power".into()),
            effective_fps_cap: Some(15),
            effective_render_scale: 0.70,
            gpu_vram_budget_mb: Some(1024),
            profile_comparison: None,
            automation_rules: Vec::new(),
            active_automation_rule: None,
            layout_profiles: Vec::new(),
            active_topology_signature: String::new(),
            transition: WallpaperTransition::None,
            transition_duration_ms: 350,
            accessibility: AccessibilitySettings::default(),
            health_issue_count: 0,
            audio_visualizer_enabled: false,
            auto_accent_sync: false,
            active_accent_rgb: None,
            audio_bands: Vec::new(),
        };
        let resp =
            ResponseEnvelope::new(Uuid::new_v4(), Response::DashboardSnapshot(Box::new(snap)));
        let encoded = serde_json::to_vec(&resp).unwrap();
        let decoded: ResponseEnvelope = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, resp);

        let scene_req = RequestEnvelope::new(Command::SetSceneSettings {
            wallpaper_id: WallpaperId::new(),
            settings: wallpaper_core::SceneUserSettings {
                fps_cap: Some(30),
                render_scale: 0.75,
                ..Default::default()
            },
        });
        let s_enc = serde_json::to_vec(&scene_req).unwrap();
        let s_dec: RequestEnvelope = serde_json::from_slice(&s_enc).unwrap();
        assert_eq!(s_dec, scene_req);

        let cmp_req = RequestEnvelope::new(Command::CompareProfiles {
            wallpaper_id: WallpaperId::new(),
            monitor: None,
            profile_a: PerformanceProfile::Eco,
            profile_b: PerformanceProfile::Performance,
            duration_secs: Some(5),
            mode: ComparisonMode::RenderQuality,
            warmup_secs: Some(1),
            repeats: Some(2),
        });
        let c_enc = serde_json::to_vec(&cmp_req).unwrap();
        let c_dec: RequestEnvelope = serde_json::from_slice(&c_enc).unwrap();
        assert_eq!(c_dec, cmp_req);

        let org_req = RequestEnvelope::new(Command::SetWallpaperOrganization {
            wallpaper_id: WallpaperId::new(),
            tags: vec!["rain".into(), "4k".into()],
            collection: Some("Night".into()),
        });
        let o_enc = serde_json::to_vec(&org_req).unwrap();
        let o_dec: RequestEnvelope = serde_json::from_slice(&o_enc).unwrap();
        assert_eq!(o_dec, org_req);

        let bulk_req = RequestEnvelope::new(Command::BulkUpdateWallpapers {
            wallpaper_ids: vec![WallpaperId::new()],
            favorite: Some(true),
            add_tags: vec!["chill".into()],
            set_collection: Some(Some("Favorites".into())),
            delete: false,
        });
        let b_enc = serde_json::to_vec(&bulk_req).unwrap();
        let b_dec: RequestEnvelope = serde_json::from_slice(&b_enc).unwrap();
        assert_eq!(b_dec, bulk_req);

        let health_resp = ResponseEnvelope::new(
            Uuid::new_v4(),
            Response::HealthIssues(vec![WallpaperHealthIssue {
                wallpaper_id: Some(WallpaperId::new()),
                title: "Missing Video".into(),
                monitor: None,
                kind: HealthIssueKind::MissingFile,
                reason: "File not found on disk".into(),
                source_path: Some("C:\\missing.mp4".into()),
            }]),
        );
        let h_enc = serde_json::to_vec(&health_resp).unwrap();
        let h_dec: ResponseEnvelope = serde_json::from_slice(&h_enc).unwrap();
        assert_eq!(h_dec, health_resp);
    }

    #[test]
    fn wave1_commands_and_responses_round_trip() {
        for command in [
            Command::SetWallpaperGrading {
                wallpaper_id: WallpaperId::new(),
                brightness: 10,
                contrast: -5,
                saturation: 15,
                gamma: 5,
                ab_loop_a_secs: Some(1.5),
                ab_loop_b_secs: Some(12.25),
            },
            Command::ExportDiagnosticsBundle {
                output_path: r"C:\Temp\diag.zip".into(),
            },
            Command::SetAudioVisualizerEnabled { enabled: true },
            Command::SetAutoAccentSync { enabled: false },
        ] {
            let req = RequestEnvelope::new(command);
            let encoded = serde_json::to_vec(&req).unwrap();
            let decoded: RequestEnvelope = serde_json::from_slice(&encoded).unwrap();
            assert_eq!(decoded, req);
        }

        let diag_resp = ResponseEnvelope::new(
            Uuid::new_v4(),
            Response::DiagnosticsExported {
                path: r"C:\Temp\diag.zip".into(),
                bytes: 4096,
            },
        );
        let encoded = serde_json::to_vec(&diag_resp).unwrap();
        let decoded: ResponseEnvelope = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, diag_resp);
    }
}
