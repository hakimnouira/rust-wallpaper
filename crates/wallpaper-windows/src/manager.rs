//! Multi-monitor wallpaper window manager and orchestrator.
//!
//! Manages wallpaper windows across all connected display monitors, orchestrates
//! desktop host discovery, supervises isolated video player processes per display,
//! handles display configuration updates, and recovers automatically if Windows Explorer
//! restarts.

use crate::desktop_host::{ensure_desktop_host, DesktopHost, DesktopHostError};
use crate::enumerate_monitors;
use crate::mpv::{MpvError, MpvLaunchConfig, MpvPlayer};
use crate::policy::ProcessBackoff;
use crate::window::{WallpaperWindow, WindowError};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use thiserror::Error;
use tracing::{debug, error, info, warn};
use wallpaper_core::{PlaybackConfig, PlaybackState, PlayerTelemetry};

#[derive(Debug, Error)]
pub enum WallpaperManagerError {
    #[error("desktop host error: {0}")]
    DesktopHost(#[from] DesktopHostError),
    #[error("window error: {0}")]
    Window(#[from] WindowError),
    #[error("player error: {0}")]
    Player(#[from] MpvError),
    #[error("monitor enumeration error: {0}")]
    MonitorError(String),
    #[error("monitor not found: {0}")]
    MonitorNotFound(String),
    #[error("video file not found or inaccessible: {path} ({error})")]
    VideoFileInaccessible { path: PathBuf, error: String },
    #[error("failed to stop existing player on monitor '{device}': {source}")]
    PlayerShutdownFailed {
        device: String,
        #[source]
        source: MpvError,
    },
    #[error(
        "operation failed ({original}) and window attachment recovery also failed: {recovery}"
    )]
    AttachmentRecoveryFailed {
        original: String,
        recovery: WindowError,
    },
    #[error(
        "Explorer recovery completed with partial failure: failed to stop or recover monitors: {failed_monitors:?}"
    )]
    ExplorerRecoveryPartial {
        failed_monitors: Vec<String>,
        errors: Vec<(String, String)>,
    },
    #[error("Monitor synchronization completed with failure on monitors: {failed_monitors:?}")]
    MonitorSyncFailed {
        failed_monitors: Vec<String>,
        errors: Vec<(String, String)>,
    },
}

/// Summary of results from a global shutdown operation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShutdownSummary {
    /// Device names of players that were successfully terminated and removed.
    pub stopped: Vec<String>,
    /// Device names and corresponding error messages for players that failed to terminate.
    pub failed: Vec<(String, String)>,
}

impl ShutdownSummary {
    /// Returns true if all players terminated successfully without errors.
    pub fn is_success(&self) -> bool {
        self.failed.is_empty()
    }
}

/// Palette of background colors for different displays.
const MONITOR_PALETTE: &[(u8, u8, u8)] = &[
    (24, 32, 47), // Deep navy slate
    (22, 40, 48), // Dark slate teal
    (38, 28, 44), // Dark plum slate
    (32, 42, 30), // Dark forest slate
];

/// Virtual display device name representing all monitors spanned into a single canvas.
pub const SPAN_DEVICE_NAME: &str = r"\\.\SPAN";

#[cfg(windows)]
fn color_to_colorref(r: u8, g: u8, b: u8) -> windows::Win32::Foundation::COLORREF {
    windows::Win32::Foundation::COLORREF(r as u32 | ((g as u32) << 8) | ((b as u32) << 16))
}

struct SceneFadeRamp {
    started_at: std::time::Instant,
    duration_ms: u32,
    start_alpha: f32,
}

pub struct WallpaperManager {
    host: DesktopHost,
    windows: HashMap<String, WallpaperWindow>,
    players: HashMap<String, MpvPlayer>,
    static_players: HashMap<String, (&'static str, u64)>,
    web_players: HashMap<String, crate::web_player::WebPlayer>,
    scene_players: HashMap<String, crate::scene_player::NativeScenePlayer>,
    active_sources: HashMap<String, (PathBuf, PlaybackConfig)>,
    backoffs: HashMap<String, ProcessBackoff>,
    disconnected_failed_players: HashSet<String>,
    mpv_transition_cancels: HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>,
    scene_fade_ramps: std::sync::Mutex<HashMap<String, SceneFadeRamp>>,
    accessibility_overrides: (bool, bool, f32),
    #[doc(hidden)]
    test_monitors: Option<Vec<crate::MonitorInfo>>,
    #[doc(hidden)]
    lifecycle_recorder: Option<std::sync::Arc<std::sync::Mutex<Vec<String>>>>,
}

impl WallpaperManager {
    /// Initializes desktop host discovery and attaches wallpaper windows to all active monitors.
    pub fn init() -> Result<Self, WallpaperManagerError> {
        info!("Initializing desktop wallpaper manager");

        let host = ensure_desktop_host()?;
        let mut manager = Self {
            host,
            windows: HashMap::new(),
            players: HashMap::new(),
            static_players: HashMap::new(),
            web_players: HashMap::new(),
            scene_players: HashMap::new(),
            active_sources: HashMap::new(),
            backoffs: HashMap::new(),
            disconnected_failed_players: HashSet::new(),
            mpv_transition_cancels: HashMap::new(),
            scene_fade_ramps: std::sync::Mutex::new(HashMap::new()),
            accessibility_overrides: (false, false, 1.0),
            test_monitors: None,
            lifecycle_recorder: None,
        };

        manager.attach_all_monitors()?;
        manager.pump_messages();
        Ok(manager)
    }

    /// Creates a headless manager instance for unit/integration tests without touching Win32 desktop hosts.
    #[cfg(windows)]
    #[doc(hidden)]
    pub fn init_headless_for_test() -> Self {
        let host = DesktopHost {
            hwnd: windows::Win32::Foundation::HWND(std::ptr::null_mut()),
            kind: crate::desktop_host::DesktopHostKind::WorkerW,
            rect: windows::Win32::Foundation::RECT::default(),
            shell_view_hwnd: None,
            diagnostics: crate::desktop_host::DesktopHostDiagnostics {
                progman_hwnd: 0,
                shell_container_hwnd: None,
                shell_view_hwnd: None,
                workerw_windows: Vec::new(),
                selected_host_hwnd: 0,
                host_kind: crate::desktop_host::DesktopHostKind::WorkerW,
                host_rect: (0, 0, 1920, 1080),
            },
        };
        Self {
            host,
            windows: HashMap::new(),
            players: HashMap::new(),
            static_players: HashMap::new(),
            web_players: HashMap::new(),
            scene_players: HashMap::new(),
            active_sources: HashMap::new(),
            backoffs: HashMap::new(),
            disconnected_failed_players: HashSet::new(),
            mpv_transition_cancels: HashMap::new(),
            scene_fade_ramps: std::sync::Mutex::new(HashMap::new()),
            accessibility_overrides: (false, false, 1.0),
            test_monitors: None,
            lifecycle_recorder: None,
        }
    }

    /// Attaches or synchronizes wallpaper windows for all detected monitors.
    fn attach_all_monitors(&mut self) -> Result<(), WallpaperManagerError> {
        let monitors = if let Some(test_mons) = &self.test_monitors {
            test_mons.clone()
        } else {
            enumerate_monitors().map_err(|e| WallpaperManagerError::MonitorError(e.to_string()))?
        };

        debug!(
            count = monitors.len(),
            "Synchronizing wallpaper windows across monitors"
        );

        #[cfg(windows)]
        {
            let mut active_devices = std::collections::HashSet::new();
            let mut sync_failures = Vec::new();

            for (idx, monitor) in monitors.into_iter().enumerate() {
                active_devices.insert(monitor.device_name.clone());

                let dev = monitor.device_name.clone();
                let (client_x, client_y) = self.host.screen_to_client(monitor.x, monitor.y);
                let (r, g, b) = MONITOR_PALETTE[idx % MONITOR_PALETTE.len()];
                let bg_color = color_to_colorref(r, g, b);

                // 1. Reconcile reconnected monitor that had a failed player on earlier disconnect
                if self.disconnected_failed_players.contains(&dev) {
                    warn!(
                        device = %dev,
                        "Reconnected monitor had a retained failed player; attempting shutdown before restoring"
                    );
                    let has_player = self.players.contains_key(&dev);
                    if has_player {
                        self.record_lifecycle_event(&format!("player_stop_attempt:{dev}"));
                    }
                    let mut player_stopped_cleanly = true;
                    if let Some(res) = self.players.get_mut(&dev).map(|p| p.stop()) {
                        match res {
                            Ok(()) => {
                                self.record_lifecycle_event(&format!("player_stop_success:{dev}"));
                                info!(device = %dev, "Retained player on reconnected monitor stopped successfully");
                                self.players.remove(&dev);
                                self.disconnected_failed_players.remove(&dev);
                            }
                            Err(e) => {
                                self.record_lifecycle_event(&format!("player_stop_fail:{dev}"));
                                warn!(
                                    device = %dev,
                                    %e,
                                    "Failed to stop retained player on reconnected monitor; skipping playback to prevent duplicate"
                                );
                                sync_failures.push((
                                    dev.clone(),
                                    format!("Failed to stop retained player on reconnected monitor: {e}"),
                                ));
                                player_stopped_cleanly = false;
                            }
                        }
                    } else {
                        self.disconnected_failed_players.remove(&dev);
                    }

                    if !player_stopped_cleanly {
                        self.record_lifecycle_event(&format!("window_preserved:{dev}"));
                        continue;
                    }

                    // Shutdown succeeded: clean up the old preserved window
                    if self.windows.remove(&dev).is_some() {
                        self.record_lifecycle_event(&format!("window_destroy:{dev}"));
                    }

                    // Reconnection must create a valid new window
                    let win = WallpaperWindow::create_with_insert_after(
                        self.host.hwnd,
                        self.host.insert_after_hwnd(),
                        dev.clone(),
                        client_x,
                        client_y,
                        monitor.width,
                        monitor.height,
                        monitor.is_primary,
                        bg_color,
                    )?;
                    win.attach_to_host()?;
                    self.windows.insert(dev.clone(), win);

                    // Restore playback from preserved source/configuration if one exists
                    if let Some((path, cfg)) = self.active_sources.get(&dev).cloned() {
                        info!(device = %dev, "Reconnected monitor: restoring preserved wallpaper playback");
                        if let Err(e) = self.play_video_on_monitor(&dev, path, cfg) {
                            error!(
                                device = %dev,
                                %e,
                                "Failed to restore playback on reconnected monitor"
                            );
                            sync_failures.push((
                                dev.clone(),
                                format!("Failed to restore playback on reconnected monitor: {e}"),
                            ));
                        }
                    }
                    continue;
                }

                // 2. Detect stale wallpaper HWND
                let is_stale = self
                    .windows
                    .get(&dev)
                    .map(|w| !w.is_valid())
                    .unwrap_or(false);

                if is_stale {
                    warn!(
                        device = %dev,
                        "Existing wallpaper window has become invalid or stale; reconciling player and window"
                    );

                    // Reconcile MPV / scene / web players associated with this stale monitor
                    if let Some(mut scene) = self.scene_players.remove(&dev) {
                        scene.stop();
                    }
                    if let Some(mut web) = self.web_players.remove(&dev) {
                        let _ = web.stop();
                    }
                    let has_player = self.players.contains_key(&dev);
                    if has_player {
                        self.record_lifecycle_event(&format!("player_stop_attempt:{dev}"));
                    }
                    let mut player_stopped_cleanly = true;
                    if let Some(res) = self.players.get_mut(&dev).map(|p| p.stop()) {
                        match res {
                            Ok(()) => {
                                self.record_lifecycle_event(&format!("player_stop_success:{dev}"));
                                info!(device = %dev, "Stopped MPV player associated with stale window");
                                self.players.remove(&dev);
                            }
                            Err(e) => {
                                self.record_lifecycle_event(&format!("player_stop_fail:{dev}"));
                                warn!(
                                    device = %dev,
                                    %e,
                                    "Failed to stop MPV player on stale window; retaining player tracking"
                                );
                                sync_failures.push((
                                    dev.clone(),
                                    format!("Failed to stop player on stale window: {e}"),
                                ));
                                player_stopped_cleanly = false;
                            }
                        }
                    }

                    if !player_stopped_cleanly {
                        self.record_lifecycle_event(&format!("window_preserved:{dev}"));
                        continue;
                    }

                    // Player shutdown succeeded (or no player was running): remove stale window
                    if self.windows.remove(&dev).is_some() {
                        self.record_lifecycle_event(&format!("window_destroy:{dev}"));
                    }

                    // Recreate wallpaper window
                    let win = WallpaperWindow::create_with_insert_after(
                        self.host.hwnd,
                        self.host.insert_after_hwnd(),
                        dev.clone(),
                        client_x,
                        client_y,
                        monitor.width,
                        monitor.height,
                        monitor.is_primary,
                        bg_color,
                    )?;
                    win.attach_to_host()?;
                    self.windows.insert(dev.clone(), win);

                    // Restore playback from preserved source/configuration if one exists
                    if let Some((path, cfg)) = self.active_sources.get(&dev).cloned() {
                        info!(device = %dev, "Restoring playback on recreated wallpaper window");
                        if let Err(e) = self.play_video_on_monitor(&dev, path, cfg) {
                            error!(
                                device = %dev,
                                %e,
                                "Failed to restore playback on recreated wallpaper window"
                            );
                            sync_failures.push((
                                dev.clone(),
                                format!("Failed to restore playback on recreated window: {e}"),
                            ));
                        }
                    }
                } else if let Some(existing) = self.windows.get_mut(&dev) {
                    existing.insert_after_hwnd = self.host.insert_after_hwnd();
                    if existing.client_x != client_x
                        || existing.client_y != client_y
                        || existing.width != monitor.width
                        || existing.height != monitor.height
                    {
                        info!(device = %dev, "Updating monitor geometry");
                        existing.update_geometry(client_x, client_y, monitor.width, monitor.height);
                        if let Some(scene) = self.scene_players.get(&dev) {
                            scene.resize(monitor.width, monitor.height);
                        }
                    }
                } else {
                    // Window missing (e.g. initial attach, reconnected monitor, or recreated host)
                    info!(
                        device = %dev,
                        primary = monitor.is_primary,
                        client_x,
                        client_y,
                        width = monitor.width,
                        height = monitor.height,
                        "Creating wallpaper window for monitor"
                    );

                    let win = WallpaperWindow::create_with_insert_after(
                        self.host.hwnd,
                        self.host.insert_after_hwnd(),
                        dev.clone(),
                        client_x,
                        client_y,
                        monitor.width,
                        monitor.height,
                        monitor.is_primary,
                        bg_color,
                    )?;
                    win.attach_to_host()?;
                    self.windows.insert(dev.clone(), win);

                    // Reconnected monitor with preserved source: restore playback
                    if let Some((path, cfg)) = self.active_sources.get(&dev).cloned() {
                        // If an old player was retained from an earlier failure, attempt to stop it
                        let can_play = if let Some(player) = self.players.get_mut(&dev) {
                            match player.stop() {
                                Ok(()) => {
                                    info!(device = %dev, "Stopped retained player prior to reconnected playback");
                                    self.players.remove(&dev);
                                    true
                                }
                                Err(e) => {
                                    warn!(
                                        device = %dev,
                                        %e,
                                        "Failed to stop retained player on reconnected monitor; skipping playback to prevent duplicate"
                                    );
                                    sync_failures.push((
                                        dev.clone(),
                                        format!("Failed to stop retained player on reconnected monitor: {e}"),
                                    ));
                                    false
                                }
                            }
                        } else {
                            true
                        };

                        if can_play {
                            info!(device = %dev, "Reconnected monitor: restoring preserved wallpaper playback");
                            if let Err(e) = self.play_video_on_monitor(&dev, path, cfg) {
                                error!(
                                    device = %dev,
                                    %e,
                                    "Failed to restore playback on reconnected monitor"
                                );
                                sync_failures.push((
                                    dev.clone(),
                                    format!(
                                        "Failed to restore playback on reconnected monitor: {e}"
                                    ),
                                ));
                            }
                        }
                    }
                }
            }

            // Disconnected displays cleanup:
            // Strictly enforce process-before-render-target teardown ordering:
            // 1. For each disconnected monitor, attempt to stop its MPV player first.
            // 2. Only destroy the wallpaper window after the player has successfully terminated.
            // 3. If shutdown fails, retain the player and window in tracking and preserve source.
            let mut disconnected_devs: Vec<String> = self
                .windows
                .keys()
                .chain(self.players.keys())
                .filter(|d| !active_devices.contains(*d))
                .cloned()
                .collect();
            disconnected_devs.sort();
            disconnected_devs.dedup();

            for dev in disconnected_devs {
                info!(device = %dev, "Display disconnected: stopping video player and reconciling window");

                if let Some(mut scene) = self.scene_players.remove(&dev) {
                    scene.stop();
                }
                if let Some(mut web) = self.web_players.remove(&dev) {
                    let _ = web.stop();
                }
                let has_player = self.players.contains_key(&dev);
                if has_player {
                    self.record_lifecycle_event(&format!("player_stop_attempt:{dev}"));
                }
                let mut player_stopped_cleanly = true;
                if let Some(res) = self.players.get_mut(&dev).map(|p| p.stop()) {
                    match res {
                        Ok(()) => {
                            self.record_lifecycle_event(&format!("player_stop_success:{dev}"));
                            info!(device = %dev, "Disconnected monitor player stopped successfully");
                            self.players.remove(&dev);
                            self.disconnected_failed_players.remove(&dev);
                        }
                        Err(e) => {
                            self.record_lifecycle_event(&format!("player_stop_fail:{dev}"));
                            warn!(
                                device = %dev,
                                %e,
                                "Failed to stop player on disconnected display; retaining tracking"
                            );
                            self.disconnected_failed_players.insert(dev.clone());
                            sync_failures.push((
                                dev.clone(),
                                format!("Failed to stop player on disconnected display: {e}"),
                            ));
                            player_stopped_cleanly = false;
                        }
                    }
                }

                if player_stopped_cleanly {
                    // Only destroy the wallpaper window after the player has successfully terminated
                    if self.windows.remove(&dev).is_some() {
                        info!(device = %dev, "Display disconnected: removed wallpaper window");
                        self.record_lifecycle_event(&format!("window_destroy:{dev}"));
                    }
                } else {
                    // Avoid unnecessarily destroying the wallpaper HWND while the failed player may still depend on it
                    self.record_lifecycle_event(&format!("window_preserved:{dev}"));
                }
            }

            if !sync_failures.is_empty() {
                let mut failed_monitors = Vec::new();
                for (d, _) in &sync_failures {
                    if !failed_monitors.contains(d) {
                        failed_monitors.push(d.clone());
                    }
                }
                warn!(
                    failed_count = failed_monitors.len(),
                    failed_monitors = ?failed_monitors,
                    "Monitor synchronization completed with failures"
                );
                return Err(WallpaperManagerError::MonitorSyncFailed {
                    failed_monitors,
                    errors: sync_failures,
                });
            }
        }

        Ok(())
    }

    fn monitor_screen_rect(&self, device: &str) -> (i32, i32, u32, u32) {
        if let Ok(monitors) = enumerate_monitors() {
            if let Some(m) = monitors.into_iter().find(|m| m.device_name == device) {
                return (m.x, m.y, m.width, m.height);
            }
        }
        if let Some(win) = self.windows.get(device) {
            return (win.client_x, win.client_y, win.width, win.height);
        }
        (0, 0, 1920, 1080)
    }

    fn apply_static_on_monitor(
        &mut self,
        device: &str,
        image_path: &Path,
        scale_mode: wallpaper_core::WallpaperScaleMode,
        rotation: u32,
    ) -> Result<(), WallpaperManagerError> {
        let rect = self.monitor_screen_rect(device);
        match crate::static_wallpaper::apply_static_desktop_wallpaper(
            device, rect, image_path, scale_mode, rotation,
        ) {
            Ok(applied_path) => {
                if let Some(win) = self.windows.get_mut(device) {
                    win.clear_static_image();
                    win.hide();
                }
                self.static_players
                    .insert(device.to_string(), ("windows-native", 0));
                info!(
                    device = %device,
                    path = %applied_path.display(),
                    "Static image applied via Windows IDesktopWallpaper (0 MB RAM)"
                );
                Ok(())
            }
            Err(err) => {
                warn!(
                    device = %device,
                    %err,
                    "IDesktopWallpaper failed; falling back to Win32 GDI static image"
                );
                let win = self
                    .windows
                    .get_mut(device)
                    .ok_or_else(|| WallpaperManagerError::MonitorNotFound(device.to_string()))?;
                let mem_bytes = win.set_static_image(image_path, scale_mode, rotation)?;
                let _ = win.attach_to_host();
                win.show();
                self.static_players
                    .insert(device.to_string(), ("native-gdi", mem_bytes));
                info!(
                    device = %device,
                    mem_kb = mem_bytes / 1024,
                    "Static image rendered via native Win32 GDI fallback"
                );
                Ok(())
            }
        }
    }

    /// Plays a video wallpaper on a specific monitor, or across all displays if SPAN.
    pub fn play_video_on_monitor(
        &mut self,
        device: &str,
        video_path: PathBuf,
        config: PlaybackConfig,
    ) -> Result<(), WallpaperManagerError> {
        if device == SPAN_DEVICE_NAME {
            return self.play_video_span(video_path, config);
        }
        // 1. Explicit video-file existence and accessibility validation before modifying window state
        let is_network_stream =
            wallpaper_core::online::is_network_stream_url(&video_path.to_string_lossy());
        if !is_network_stream {
            if let Err(err) = std::fs::File::open(&video_path) {
                return Err(WallpaperManagerError::VideoFileInaccessible {
                    path: video_path,
                    error: err.to_string(),
                });
            }
        }

        {
            let win = self
                .windows
                .get(device)
                .ok_or_else(|| WallpaperManagerError::MonitorNotFound(device.to_string()))?;
            if !win.is_valid() {
                return Err(WallpaperManagerError::Window(WindowError::ApiError(
                    format!(
                        "Wallpaper window for monitor '{device}' has become invalid or was destroyed"
                    ),
                )));
            }
        }

        // 2. Native Windows IDesktopWallpaper fast-path (with Win32 GDI fallback) for static images
        if wallpaper_core::is_static_image_path(&video_path) {
            if let Some(existing_player) = self.players.get_mut(device) {
                if let Err(source) = existing_player.stop() {
                    return Err(WallpaperManagerError::PlayerShutdownFailed {
                        device: device.to_string(),
                        source,
                    });
                }
            }
            self.players.remove(device);
            if let Some(mut existing_web) = self.web_players.remove(device) {
                let _ = existing_web.stop();
            }
            if let Some(mut existing_scene) = self.scene_players.remove(device) {
                existing_scene.stop();
            }

            self.apply_static_on_monitor(
                device,
                &video_path,
                config.scale_mode,
                config.video_rotation.unwrap_or(0),
            )?;
            self.active_sources
                .insert(device.to_string(), (video_path, config));
            return Ok(());
        }

        // 3. Hot-swap on existing compatible MPV instance via Named Pipe IPC (instant, zero flicker)
        if let Some(mut existing_web) = self.web_players.remove(device) {
            let _ = existing_web.stop();
        }
        if let Some(mut existing_scene) = self.scene_players.remove(device) {
            existing_scene.stop();
        }
        if self.static_players.remove(device).is_some() {
            if let Some(win) = self.windows.get_mut(device) {
                win.clear_static_image();
                win.show();
            }
        }
        if let Some(existing_player) = self.players.get_mut(device) {
            if existing_player.can_hot_swap(&config) {
                match existing_player.load_file(&video_path, &config) {
                    Ok(()) => {
                        if let Some(win) = self.windows.get(device) {
                            win.show();
                        }
                        self.active_sources
                            .insert(device.to_string(), (video_path, config));
                        info!(device = %device, "Hot-swapped video wallpaper via MPV IPC");
                        return Ok(());
                    }
                    Err(err) => {
                        warn!(device = %device, %err, "MPV IPC hot-swap failed; falling back to relaunch");
                    }
                }
            }
        }

        // 4. Stop any existing player on this monitor; report failure and preserve manager state
        if let Some(existing_player) = self.players.get_mut(device) {
            if let Err(source) = existing_player.stop() {
                return Err(WallpaperManagerError::PlayerShutdownFailed {
                    device: device.to_string(),
                    source,
                });
            }
        }
        self.players.remove(device);
        self.active_sources.remove(device);

        let win = self
            .windows
            .get(device)
            .ok_or_else(|| WallpaperManagerError::MonitorNotFound(device.to_string()))?;

        // 5. Temporarily detach window to top-level popup so MPV can embed without cross-process child restrictions
        if let Err(detach_err) = win.detach_from_host() {
            if let Err(recov_err) = win.attach_to_host() {
                return Err(WallpaperManagerError::AttachmentRecoveryFailed {
                    original: format!("detach_from_host failed: {detach_err}"),
                    recovery: recov_err,
                });
            }
            return Err(WallpaperManagerError::Window(detach_err));
        }

        let wid = win.hwnd.0 as isize;
        let monitor_size = (win.width, win.height);
        self.pump_messages();
        info!(
            device = %device,
            video = %video_path.display(),
            wid = format_args!("0x{:X}", wid),
            "Starting video wallpaper on monitor"
        );

        let launch_cfg = MpvLaunchConfig {
            video_path: video_path.clone(),
            wid,
            config: config.clone(),
        };

        let mut player = match MpvPlayer::launch_with_monitor_size(launch_cfg, monitor_size) {
            Ok(p) => p,
            Err(e) => {
                if let Err(recov_err) = win.attach_to_host() {
                    return Err(WallpaperManagerError::AttachmentRecoveryFailed {
                        original: format!("MpvPlayer::launch failed: {e}"),
                        recovery: recov_err,
                    });
                }
                return Err(WallpaperManagerError::Player(e));
            }
        };

        // 4. Ensure window is in correct bottom z-order behind desktop icons
        if let Err(attach_err) = win.attach_to_host() {
            let stop_res = player.stop();
            if let Err(recov_err) = win.attach_to_host() {
                let stop_msg = match stop_res {
                    Ok(()) => String::new(),
                    Err(e) => format!(" (player termination also failed: {e})"),
                };
                return Err(WallpaperManagerError::AttachmentRecoveryFailed {
                    original: format!("attach_to_host failed: {attach_err}{stop_msg}"),
                    recovery: recov_err,
                });
            }
            return Err(WallpaperManagerError::Window(attach_err));
        }

        #[cfg(windows)]
        if let Some(child_hwnd) = win.find_child_hwnd() {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                    child_hwnd,
                    windows::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE,
                );
                let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
                    child_hwnd,
                    windows::Win32::Foundation::HWND::default(),
                    0,
                    0,
                    win.width as i32,
                    win.height as i32,
                    windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER
                        | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE
                        | windows::Win32::UI::WindowsAndMessaging::SWP_SHOWWINDOW,
                );
            }
        }
        win.show();

        self.players.insert(device.to_string(), player);
        self.active_sources
            .insert(device.to_string(), (video_path, config));

        Ok(())
    }

    /// Plays the same video wallpaper across all detected monitors.
    pub fn play_video_on_all(
        &mut self,
        video_path: PathBuf,
        config: PlaybackConfig,
    ) -> Result<(), WallpaperManagerError> {
        let devices: Vec<String> = self.windows.keys().cloned().collect();
        for dev in devices {
            self.play_video_on_monitor(&dev, video_path.clone(), config.clone())?;
        }
        Ok(())
    }

    /// Pauses all active video players.
    pub fn pause_all(&mut self) {
        for player in self.web_players.values_mut() {
            player.pause();
        }
        for scene in self.scene_players.values() {
            scene.pause();
        }
        for (dev, player) in &self.players {
            if let Err(err) = player.queue_state_command(
                &[
                    serde_json::json!("set_property"),
                    serde_json::json!("pause"),
                    serde_json::json!(true),
                ],
                PlaybackState::Paused,
            ) {
                warn!(device = %dev, %err, "Failed to queue pause command");
            }
        }
    }

    /// Resumes all paused video players.
    pub fn resume_all(&mut self) {
        for (dev, player) in &mut self.web_players {
            if let Some(win) = self.windows.get(dev) {
                player.resume(win.width, win.height);
            }
        }
        for scene in self.scene_players.values() {
            scene.resume();
        }
        for (dev, player) in &self.players {
            if let Err(err) = player.queue_state_command(
                &[
                    serde_json::json!("set_property"),
                    serde_json::json!("pause"),
                    serde_json::json!(false),
                ],
                PlaybackState::Playing,
            ) {
                warn!(device = %dev, %err, "Failed to queue resume command");
            }
        }
    }

    /// Checks whether an ultra-wide panoramic spanned wallpaper is currently active.
    pub fn is_spanned_active(&self) -> bool {
        self.active_sources.contains_key(SPAN_DEVICE_NAME)
    }

    /// Plays a video wallpaper spanning across all active monitors seamlessly.
    pub fn play_video_span(
        &mut self,
        video_path: PathBuf,
        config: PlaybackConfig,
    ) -> Result<(), WallpaperManagerError> {
        if let Err(err) = std::fs::File::open(&video_path) {
            return Err(WallpaperManagerError::VideoFileInaccessible {
                path: video_path,
                error: err.to_string(),
            });
        }

        let monitors = crate::enumerate_monitors()
            .map_err(|e| WallpaperManagerError::MonitorError(e.to_string()))?;
        if monitors.is_empty() {
            return Err(WallpaperManagerError::MonitorNotFound(
                "No monitors connected to span".into(),
            ));
        }

        let min_x = monitors.iter().map(|m| m.x).min().unwrap_or(0);
        let min_y = monitors.iter().map(|m| m.y).min().unwrap_or(0);
        let max_x = monitors
            .iter()
            .map(|m| m.x + m.width as i32)
            .max()
            .unwrap_or(1920);
        let max_y = monitors
            .iter()
            .map(|m| m.y + m.height as i32)
            .max()
            .unwrap_or(1080);
        let width = (max_x - min_x) as u32;
        let height = (max_y - min_y) as u32;

        // Stop per-monitor players and hide their windows
        for (_, mut player) in self.players.drain() {
            let _ = player.stop();
        }
        for (dev, _) in self.static_players.drain() {
            if let Some(win) = self.windows.get_mut(&dev) {
                win.clear_static_image();
            }
        }
        for (_, mut wp) in self.web_players.drain() {
            let _ = wp.stop();
        }
        for (_, mut sp) in self.scene_players.drain() {
            sp.stop();
        }
        for (dev, win) in &self.windows {
            if dev != SPAN_DEVICE_NAME {
                win.hide();
            }
        }

        if wallpaper_core::is_static_image_path(&video_path) {
            crate::static_wallpaper::apply_static_desktop_wallpaper_span(
                &video_path,
                (min_x, min_y, width, height),
            )
            .map_err(|e| WallpaperManagerError::Window(WindowError::ApiError(e)))?;
            if let Some(span_win) = self.windows.get(SPAN_DEVICE_NAME) {
                span_win.hide();
            }
            self.static_players
                .insert(SPAN_DEVICE_NAME.to_string(), ("windows-native", 0));
            self.active_sources
                .insert(SPAN_DEVICE_NAME.to_string(), (video_path, config));
            info!(
                width,
                height, "Spanned static image wallpaper applied via IDesktopWallpaper"
            );
            return Ok(());
        }

        let (client_x, client_y) = self.host.screen_to_client(min_x, min_y);
        let insert_after = self.host.insert_after_hwnd();
        let span_win = if let Some(win) = self.windows.get_mut(SPAN_DEVICE_NAME) {
            win.insert_after_hwnd = insert_after;
            win.update_geometry(client_x, client_y, width, height);
            win.show();
            win
        } else {
            let bg = color_to_colorref(18, 20, 24);
            let win = WallpaperWindow::create_with_insert_after(
                self.host.hwnd,
                insert_after,
                SPAN_DEVICE_NAME.to_string(),
                client_x,
                client_y,
                width,
                height,
                false,
                bg,
            )
            .map_err(WallpaperManagerError::Window)?;
            self.windows.insert(SPAN_DEVICE_NAME.to_string(), win);
            self.windows.get_mut(SPAN_DEVICE_NAME).unwrap()
        };

        let wid = span_win.hwnd.0 as isize;
        self.pump_messages();

        let launch_cfg = MpvLaunchConfig {
            video_path: video_path.clone(),
            wid,
            config: config.clone(),
        };

        let player = MpvPlayer::launch_with_monitor_size(launch_cfg, (width, height))
            .map_err(WallpaperManagerError::Player)?;
        self.players.insert(SPAN_DEVICE_NAME.to_string(), player);
        self.active_sources
            .insert(SPAN_DEVICE_NAME.to_string(), (video_path, config));

        info!(
            width,
            height, "Ultra-wide spanned video wallpaper running across displays"
        );
        Ok(())
    }

    /// Plays an interactive web/shader/HTML5 wallpaper on a monitor.
    pub fn play_web_on_monitor(
        &mut self,
        device: &str,
        source: &str,
    ) -> Result<(), WallpaperManagerError> {
        {
            let win = self
                .windows
                .get(device)
                .ok_or_else(|| WallpaperManagerError::MonitorNotFound(device.to_string()))?;
            if !win.is_valid() {
                return Err(WallpaperManagerError::Window(WindowError::ApiError(
                    format!("Wallpaper window for monitor '{device}' has become invalid"),
                )));
            }
        }

        if let Some(mut existing_player) = self.players.remove(device) {
            let _ = existing_player.stop();
        }
        if self.static_players.remove(device).is_some() {
            if let Some(win) = self.windows.get_mut(device) {
                win.clear_static_image();
            }
        }
        if let Some(mut existing_web) = self.web_players.remove(device) {
            let _ = existing_web.stop();
        }
        if let Some(mut existing_scene) = self.scene_players.remove(device) {
            existing_scene.stop();
        }
        self.active_sources.remove(device);

        let (wid, w, h) = {
            let win = self
                .windows
                .get(device)
                .ok_or_else(|| WallpaperManagerError::MonitorNotFound(device.to_string()))?;
            win.show();
            (win.hwnd.0 as isize, win.width, win.height)
        };
        let player = crate::web_player::WebPlayer::launch(wid, source, w, h)
            .map_err(|e| WallpaperManagerError::Player(MpvError::Player(e.to_string())))?;

        self.web_players.insert(device.to_string(), player);
        info!(device = %device, source = %source, "Interactive web wallpaper player attached to display");
        Ok(())
    }

    /// Plays a compiled 4K `scene.pkg` wallpaper natively using OpenGL 3.3 (`NativeScenePlayer`).
    pub fn play_scene_on_monitor(
        &mut self,
        device: &str,
        scene_dir: &Path,
        config: &PlaybackConfig,
    ) -> Result<(), WallpaperManagerError> {
        {
            let win = self
                .windows
                .get(device)
                .ok_or_else(|| WallpaperManagerError::MonitorNotFound(device.to_string()))?;
            win.show();
        }

        if let Some(mut existing) = self.players.remove(device) {
            let _ = existing.stop();
        }
        if self.static_players.remove(device).is_some() {
            if let Some(win) = self.windows.get_mut(device) {
                win.clear_static_image();
            }
        }
        if let Some(mut existing_web) = self.web_players.remove(device) {
            let _ = existing_web.stop();
        }
        if let Some(mut existing_scene) = self.scene_players.remove(device) {
            existing_scene.stop();
        }

        let (wid, w, h) = {
            let win = self
                .windows
                .get(device)
                .ok_or_else(|| WallpaperManagerError::MonitorNotFound(device.to_string()))?;
            win.show();
            (win.hwnd.0 as isize, win.width, win.height)
        };

        let render_scale = Self::scale_for_quality(config.quality);
        let player = crate::scene_player::NativeScenePlayer::launch(
            wid,
            w,
            h,
            scene_dir,
            config.mute,
            (config.volume as f32) / 100.0,
            config.target_fps,
            render_scale,
        )
        .map_err(|e| WallpaperManagerError::Player(MpvError::Player(e)))?;

        self.active_sources.insert(
            device.to_string(),
            (scene_dir.join("index.html"), config.clone()),
        );
        let (reduced_motion, lower_contrast, motion_intensity) = self.accessibility_overrides;
        if reduced_motion || lower_contrast || (motion_intensity - 1.0).abs() > f32::EPSILON {
            player.set_accessibility_overrides(reduced_motion, lower_contrast, motion_intensity);
        }
        self.scene_players.insert(device.to_string(), player);
        info!(
            device = %device,
            scene_dir = %scene_dir.display(),
            "Native OpenGL 3.3 4K scene renderer attached to display"
        );
        Ok(())
    }

    /// Returns `true` if any active native 4K scene on any monitor has a built-in live clock.
    pub fn active_scene_has_clock(&self) -> bool {
        self.scene_players.values().any(|s| s.has_clock())
    }

    /// Maps a global `VideoQuality` preset to a native 4K scene FBO render scale.
    pub fn scale_for_quality(quality: wallpaper_core::VideoQuality) -> f32 {
        match quality {
            wallpaper_core::VideoQuality::Fast => 0.75,
            wallpaper_core::VideoQuality::Balanced => 0.85,
            wallpaper_core::VideoQuality::High => 1.0,
        }
    }

    /// Live-updates scene performance caps across all active native 4K scene renderers.
    pub fn apply_scene_performance(&mut self, fps_cap: Option<u32>, render_scale: f32) {
        let clamped = render_scale.clamp(0.5, 1.0);
        for scene in self.scene_players.values() {
            scene.update_performance(fps_cap, clamped);
        }
    }

    /// Live-updates FPS cap, scene/web render scale, and/or MPV demuxer cache on a single monitor.
    pub fn apply_player_performance(
        &mut self,
        device: &str,
        fps_cap: Option<u32>,
        render_scale: f32,
        cache_mb: Option<u32>,
    ) {
        let clamped = render_scale.clamp(0.5, 1.0);
        if let Some(scene) = self.scene_players.get(device) {
            scene.update_performance(fps_cap, clamped);
        }
        if let Some(web) = self.web_players.get(device) {
            // For Chromium WebGL kiosks without an explicit FPS cap under Low-GPU (`<= 0.75`)
            // render scale, default to a 30 FPS cap to cut heavy fragment-shader GPU usage in half.
            let effective_web_fps = fps_cap.or(if clamped <= 0.75 { Some(30) } else { None });
            web.update_performance(effective_web_fps, clamped);
        }
        if let Some(player) = self.players.get_mut(device) {
            if player.launch_config().target_fps != fps_cap {
                let _ = player.set_fps_cap(fps_cap);
            }
            if let Some(mb) = cache_mb {
                if player.launch_config().ram_budget_mb != Some(mb) {
                    let _ = player.set_demuxer_cache_mb(mb);
                }
            }
        }
    }

    /// Trims working-set memory on all active MPV child processes and the current daemon process.
    pub fn trim_all_players_working_set(&self) {
        for player in self.players.values() {
            player.trim_working_set();
        }
        crate::trim_process_working_set();
    }

    /// Returns measured RAM usage and player kind for every active monitor player.
    pub fn player_ram_usages(&self) -> Vec<wallpaper_core::ActivePlayerRamUsage> {
        let mut out = Vec::new();
        for (dev, player) in &self.players {
            let mb = (player.get_memory_bytes() as f64 / (1024.0 * 1024.0)).round() as u32;
            out.push(wallpaper_core::ActivePlayerRamUsage {
                device: dev.clone(),
                is_mpv: true,
                measured_ram_mb: mb,
            });
        }
        for (dev, scene) in &self.scene_players {
            let mb = (scene.memory_bytes() as f64 / (1024.0 * 1024.0)).round() as u32;
            out.push(wallpaper_core::ActivePlayerRamUsage {
                device: dev.clone(),
                is_mpv: false,
                measured_ram_mb: mb,
            });
        }
        for (dev, web) in &self.web_players {
            let mb = (web.get_memory_bytes() as f64 / (1024.0 * 1024.0)).round() as u32;
            out.push(wallpaper_core::ActivePlayerRamUsage {
                device: dev.clone(),
                is_mpv: false,
                measured_ram_mb: mb,
            });
        }
        out
    }

    /// Live-updates per-scene settings on any active monitor running `scene_dir`.
    pub fn update_scene_settings_for_dir(
        &mut self,
        scene_dir: &Path,
        settings: &wallpaper_core::SceneUserSettings,
    ) {
        let index_path = scene_dir.join("index.html");
        let matching_devices: Vec<String> = self
            .active_sources
            .iter()
            .filter_map(|(dev, (p, _))| {
                if p == &index_path {
                    Some(dev.clone())
                } else {
                    None
                }
            })
            .collect();

        for dev in matching_devices {
            if settings.use_browser_fallback {
                if self.scene_players.contains_key(&dev) {
                    let url = index_path.to_string_lossy().to_string();
                    let _ = self.play_web_on_monitor(&dev, &url);
                }
            } else if let Some(scene) = self.scene_players.get(&dev) {
                scene.update_scene_settings(settings.clone());
            } else if self.web_players.contains_key(&dev) {
                if let Some((_, cfg)) = self.active_sources.get(&dev).cloned() {
                    let _ = self.play_scene_on_monitor(&dev, scene_dir, &cfg);
                }
            }
        }
    }

    /// Pauses a specific video or web wallpaper player.
    pub fn pause_monitor(&mut self, device: &str) {
        if let Some(player) = self.players.get(device) {
            if let Err(err) = player.queue_state_command(
                &[
                    serde_json::json!("set_property"),
                    serde_json::json!("pause"),
                    serde_json::json!(true),
                ],
                PlaybackState::Paused,
            ) {
                warn!(device = %device, %err, "Failed to queue pause command");
            }
        }
        if let Some(web) = self.web_players.get_mut(device) {
            web.pause();
        }
        if let Some(scene) = self.scene_players.get(device) {
            scene.pause();
        }
    }

    /// Resumes a specific video or web wallpaper player.
    pub fn resume_monitor(&mut self, device: &str) {
        if let Some(player) = self.players.get(device) {
            if let Err(err) = player.queue_state_command(
                &[
                    serde_json::json!("set_property"),
                    serde_json::json!("pause"),
                    serde_json::json!(false),
                ],
                PlaybackState::Playing,
            ) {
                warn!(device = %device, %err, "Failed to queue resume command");
            }
        }
        if let Some((web, win)) = self
            .web_players
            .get_mut(device)
            .zip(self.windows.get(device))
        {
            web.resume(win.width, win.height);
        }
        if let Some(scene) = self.scene_players.get(device) {
            scene.resume();
        }
    }

    /// Queues volume changes for all players without waiting on their IPC pipes.
    pub fn set_volume_all(&mut self, volume: u32) {
        let vol_f = (volume.min(100) as f32) / 100.0;
        for scene in self.scene_players.values() {
            scene.set_volume(vol_f);
        }
        for (dev, player) in &self.players {
            if let Err(err) =
                player.queue_property_command("volume", serde_json::json!(volume.min(100)))
            {
                warn!(device = %dev, %err, "Failed to queue volume update");
            }
        }
    }

    /// Queues mute changes for all players without waiting on their IPC pipes.
    pub fn set_mute_all(&mut self, muted: bool) {
        for scene in self.scene_players.values() {
            scene.set_muted(muted);
        }
        for (dev, player) in &self.players {
            if let Err(err) = player.queue_property_command("mute", serde_json::json!(muted)) {
                warn!(device = %dev, %err, "Failed to queue mute update");
            }
        }
    }

    pub fn set_volume_monitor(&mut self, device: &str, volume: u32) -> Result<(), String> {
        if let Some((_, ref mut cfg)) = self.active_sources.get_mut(device) {
            cfg.volume = volume.min(100);
        }
        if self.static_players.contains_key(device) {
            return Ok(());
        }
        if let Some(scene) = self.scene_players.get(device) {
            scene.set_volume((volume.min(100) as f32) / 100.0);
            return Ok(());
        }
        self.players
            .get(device)
            .ok_or_else(|| format!("no active player on {device}"))?
            .queue_property_command("volume", serde_json::json!(volume.min(100)))
            .map_err(|error| error.to_string())
    }

    pub fn set_mute_monitor(&mut self, device: &str, muted: bool) -> Result<(), String> {
        if self.static_players.contains_key(device) {
            if let Some((_, ref mut cfg)) = self.active_sources.get_mut(device) {
                cfg.mute = muted;
            }
            return Ok(());
        }
        if let Some(scene) = self.scene_players.get(device) {
            if let Some((_, ref mut cfg)) = self.active_sources.get_mut(device) {
                cfg.mute = muted;
            }
            scene.set_muted(muted);
            return Ok(());
        }
        let needs_relaunch = !muted && self.players.get(device).is_some_and(|p| p.audio_disabled());
        if needs_relaunch {
            if let Some((path, mut cfg)) = self.active_sources.get(device).cloned() {
                cfg.mute = false;
                return self
                    .play_video_on_monitor(device, path, cfg)
                    .map_err(|e| e.to_string());
            }
        }
        if let Some((_, ref mut cfg)) = self.active_sources.get_mut(device) {
            cfg.mute = muted;
        }
        self.players
            .get(device)
            .ok_or_else(|| format!("no active player on {device}"))?
            .queue_property_command("mute", serde_json::json!(muted))
            .map_err(|error| error.to_string())
    }

    /// Stops all video players, retaining any failed players in tracking.
    ///
    /// Clears active sources to prevent unintended auto-restarts, attempts to stop each
    /// player, removes only successfully terminated players from tracking, and logs a
    /// clear shutdown summary with affected monitor IDs.
    pub fn stop_all(&mut self) -> ShutdownSummary {
        // Clear active sources to prevent unintended automatic restarts after an explicit stop
        self.active_sources.clear();

        let mut summary = ShutdownSummary::default();

        for (dev, player) in &mut self.players {
            match player.stop() {
                Ok(()) => {
                    info!(device = %dev, "Stopped video player");
                    summary.stopped.push(dev.clone());
                }
                Err(err) => {
                    warn!(device = %dev, %err, "Failed to stop video player");
                    summary.failed.push((dev.clone(), err.to_string()));
                }
            }
        }

        // Remove only successfully stopped players from tracking.
        // Failed players remain in self.players so they stay observable and can be retried.
        for dev in &summary.stopped {
            self.players.remove(dev);
            self.disconnected_failed_players.remove(dev);
        }

        for web in self.web_players.values_mut() {
            let _ = web.stop();
        }
        self.web_players.clear();
        for scene in self.scene_players.values_mut() {
            scene.stop();
        }
        self.scene_players.clear();
        for (dev, _) in self.static_players.drain() {
            if let Some(win) = self.windows.get_mut(&dev) {
                win.clear_static_image();
            }
        }

        let failed_ids: Vec<&str> = summary.failed.iter().map(|(d, _)| d.as_str()).collect();
        if summary.failed.is_empty() {
            info!(
                stopped_count = summary.stopped.len(),
                stopped_monitors = ?summary.stopped,
                "Global shutdown completed successfully for all monitors"
            );
        } else {
            warn!(
                stopped_count = summary.stopped.len(),
                failed_count = summary.failed.len(),
                failed_monitors = ?failed_ids,
                "Global shutdown completed with failures; retained failed players in tracking"
            );
        }

        summary
    }

    /// Returns a list of active players with their diagnostic metrics.
    pub fn player_statuses(&self) -> Vec<(String, String, PlaybackState, u64)> {
        let mut list = Vec::new();
        for (dev, player) in &self.players {
            list.push((
                dev.clone(),
                player.active_decoder().to_string(),
                player.state(),
                player.get_memory_bytes(),
            ));
        }
        for (dev, (backend, mem_bytes)) in &self.static_players {
            if !self.players.contains_key(dev) {
                list.push((
                    dev.clone(),
                    (*backend).to_string(),
                    PlaybackState::Playing,
                    *mem_bytes,
                ));
            }
        }
        for (dev, web) in &self.web_players {
            if !self.players.contains_key(dev) {
                list.push((
                    dev.clone(),
                    "chromium-kiosk".to_string(),
                    if web.is_paused() {
                        PlaybackState::Paused
                    } else {
                        PlaybackState::Playing
                    },
                    web.get_memory_bytes(),
                ));
            }
        }
        let scene_count = self.scene_players.len().max(1) as u64;
        for (device, scene) in &self.scene_players {
            if !self.players.contains_key(device) {
                list.push((
                    device.clone(),
                    "rust-gl-scene".to_string(),
                    if scene.is_paused() {
                        PlaybackState::Paused
                    } else if scene.is_alive() {
                        PlaybackState::Playing
                    } else {
                        PlaybackState::Stopped
                    },
                    scene.memory_bytes() / scene_count,
                ));
            }
        }
        list
    }

    /// Queries working set RAM bytes of a player process for a given monitor device.
    pub fn get_player_memory(&self, device: &str) -> u64 {
        self.players
            .get(device)
            .map(|p| p.get_memory_bytes())
            .or_else(|| self.scene_players.get(device).map(|s| s.memory_bytes()))
            .or_else(|| self.web_players.get(device).map(|w| w.get_memory_bytes()))
            .unwrap_or(0)
    }

    /// Samples the current CPU percentage of a player process for a given monitor device.
    pub fn sample_player_cpu(&self, device: &str) -> f64 {
        self.players
            .get(device)
            .map(|p| p.sample_cpu())
            .unwrap_or(0.0)
    }

    /// Returns cached/measured FPS for a native scene or MPV video player on `device`, if available.
    pub fn get_player_fps(&self, device: &str) -> Option<f32> {
        self.scene_players
            .get(device)
            .and_then(|s| s.measured_fps())
            .or_else(|| {
                self.players
                    .get(device)
                    .and_then(|p| p.cached_measured_fps())
            })
    }

    /// Actively samples live FPS for a native scene or MPV video player on `device`.
    pub fn sample_player_fps(&mut self, device: &str) -> Option<f32> {
        if let Some(s) = self.scene_players.get(device) {
            return s.measured_fps();
        }
        self.players
            .get_mut(device)
            .and_then(|p| p.get_measured_fps())
    }

    /// Returns effective render scale (`0.50..=1.00`) for a native scene player on `device`.
    pub fn get_player_render_scale(&self, device: &str) -> Option<f32> {
        self.scene_players
            .get(device)
            .map(|s| s.effective_render_scale())
    }

    /// Returns estimated GPU texture memory (bytes) uploaded by the scene player on `device`.
    pub fn get_player_estimated_texture_bytes(&self, device: &str) -> u64 {
        self.scene_players
            .get(device)
            .map(|s| s.estimated_texture_bytes())
            .unwrap_or(0)
    }

    /// Returns the surface `(width, height)` for `device` if a host window exists.
    pub fn get_player_surface_size(&self, device: &str) -> Option<(u32, u32)> {
        self.windows.get(device).map(|w| (w.width, w.height))
    }

    /// Returns `true` if `device` is currently running a native OpenGL scene player.
    pub fn is_scene_player(&self, device: &str) -> bool {
        self.scene_players.contains_key(device)
    }

    /// Dynamically changes the video rotation (0, 90, 180, 270) of a running player.
    pub fn set_player_rotation(
        &mut self,
        device: &str,
        rotation: u32,
    ) -> Result<(), WallpaperManagerError> {
        if let Some(player) = self.players.get_mut(device) {
            player
                .set_video_rotation(rotation)
                .map_err(WallpaperManagerError::Player)?;
        }
        if let Some((_, ref mut cfg)) = self.active_sources.get_mut(device) {
            cfg.video_rotation = Some(rotation);
            if self.static_players.contains_key(device) {
                let scale_mode = cfg.scale_mode;
                if let Some((src_path, _)) = self.active_sources.get(device).cloned() {
                    let _ = self.apply_static_on_monitor(device, &src_path, scale_mode, rotation);
                }
            }
        }
        Ok(())
    }

    /// Dynamically changes the playback speed (`25..=200`%) on a running player.
    pub fn set_player_speed(
        &mut self,
        device: &str,
        speed_pct: u32,
    ) -> Result<(), WallpaperManagerError> {
        if let Some(player) = self.players.get(device) {
            player
                .set_speed(speed_pct)
                .map_err(WallpaperManagerError::Player)?;
        }
        if let Some((_, ref mut cfg)) = self.active_sources.get_mut(device) {
            cfg.playback_speed_pct = speed_pct.clamp(25, 200);
        }
        Ok(())
    }

    /// Dynamically changes the scale/fit mode on a running video or static image player.
    pub fn set_player_scale_mode(
        &mut self,
        device: &str,
        mode: wallpaper_core::WallpaperScaleMode,
    ) -> Result<(), WallpaperManagerError> {
        if let Some(player) = self.players.get_mut(device) {
            player
                .set_scale_mode(mode)
                .map_err(WallpaperManagerError::Player)?;
        }
        if let Some((src_path, ref mut cfg)) = self.active_sources.get_mut(device) {
            cfg.scale_mode = mode;
            if self.static_players.contains_key(device) {
                let src = src_path.clone();
                let rot = cfg.video_rotation.unwrap_or(0);
                self.apply_static_on_monitor(device, &src, mode, rot)?;
            }
        }
        Ok(())
    }

    /// Applies per-monitor video color grading (`brightness`, `contrast`, `saturation`, `gamma`)
    /// and A-B loop trim points (`ab_a`, `ab_b`) to any running MPV player on `device`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_video_grading_and_trim(
        &mut self,
        device: &str,
        brightness: i32,
        contrast: i32,
        saturation: i32,
        gamma: i32,
        ab_a: Option<f64>,
        ab_b: Option<f64>,
    ) {
        if let Some(player) = self.players.get(device) {
            let _ = player.set_video_eq(brightness, contrast, saturation, gamma);
            let _ = player.set_ab_loop(ab_a, ab_b);
        }
        if let Some((_, ref mut cfg)) = self.active_sources.get_mut(device) {
            cfg.brightness = brightness.clamp(-100, 100);
            cfg.contrast = contrast.clamp(-100, 100);
            cfg.saturation = saturation.clamp(-100, 100);
            cfg.gamma = gamma.clamp(-100, 100);
            cfg.ab_loop_a_secs = ab_a.filter(|v| v.is_finite() && *v >= 0.0);
            cfg.ab_loop_b_secs = ab_b.filter(|v| v.is_finite() && *v >= 0.0);
        }
    }

    /// Starts a non-blocking per-monitor Fade/Dim transition on `device` using a background
    /// ramp thread for MPV brightness and smooth per-frame fade steps for native scenes.
    /// Never freezes unrelated monitors or blocks IPC.
    pub fn start_monitor_transition(
        &mut self,
        device: &str,
        transition: wallpaper_core::WallpaperTransition,
        duration_ms: u32,
    ) {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use wallpaper_core::WallpaperTransition;

        if let Some(prev_cancel) = self.mpv_transition_cancels.remove(device) {
            prev_cancel.store(true, Ordering::Relaxed);
        }
        if let Ok(mut ramps) = self.scene_fade_ramps.lock() {
            ramps.remove(device);
        }

        let target_brightness = self
            .active_sources
            .get(device)
            .map(|(_, cfg)| cfg.brightness.clamp(-100, 100))
            .unwrap_or(0);

        let (start_brightness, start_alpha) = match transition {
            WallpaperTransition::None => {
                if let Some(player) = self.players.get(device) {
                    let _ = player.set_brightness_override(target_brightness);
                }
                if let Some(scene) = self.scene_players.get(device) {
                    scene.set_fade_level(1.0);
                }
                return;
            }
            WallpaperTransition::Fade => (-100, 0.0f32),
            WallpaperTransition::Dim => ((-55 + target_brightness).clamp(-100, 100), 0.35f32),
            WallpaperTransition::BriefPause => {
                ((-35 + target_brightness).clamp(-100, 100), 0.65f32)
            }
        };

        let duration_ms = duration_ms.clamp(50, 2000);

        if let Some(player) = self.players.get(device) {
            let _ = player.set_brightness_override(start_brightness);
            let sender = player.property_sender();
            let cancel = Arc::new(AtomicBool::new(false));
            let cancel_bg = Arc::clone(&cancel);
            self.mpv_transition_cancels
                .insert(device.to_string(), cancel);

            let _ = std::thread::Builder::new()
                .name("rw-mpv-transition".into())
                .spawn(move || {
                    let steps = (duration_ms / 16).max(3);
                    let step_sleep =
                        std::time::Duration::from_millis((duration_ms / steps).max(8) as u64);
                    for step in 1..=steps {
                        if cancel_bg.load(Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(step_sleep);
                        if cancel_bg.load(Ordering::Relaxed) {
                            return;
                        }
                        let t = step as f32 / steps as f32;
                        let eased = t * (2.0 - t);
                        let val = (start_brightness as f32
                            + (target_brightness - start_brightness) as f32 * eased)
                            .round() as i32;
                        if sender.set_brightness(val).is_err() {
                            return;
                        }
                    }
                });
        }

        if let Some(scene) = self.scene_players.get(device) {
            scene.set_fade_level(start_alpha);
            if let Ok(mut ramps) = self.scene_fade_ramps.lock() {
                ramps.insert(
                    device.to_string(),
                    SceneFadeRamp {
                        started_at: std::time::Instant::now(),
                        duration_ms,
                        start_alpha,
                    },
                );
            }
        }
    }

    /// Applies accessibility overrides (`reduced_motion`, `lower_contrast`, `motion_intensity`)
    /// across all active scene and video players.
    pub fn apply_accessibility_overrides(
        &mut self,
        reduced_motion: bool,
        lower_contrast: bool,
        motion_intensity: f32,
    ) {
        let clamped_intensity = motion_intensity.clamp(0.0, 2.0);
        self.accessibility_overrides = (reduced_motion, lower_contrast, clamped_intensity);
        for scene in self.scene_players.values() {
            scene.set_accessibility_overrides(reduced_motion, lower_contrast, clamped_intensity);
        }
        for (device, player) in &self.players {
            let base_contrast = self
                .active_sources
                .get(device)
                .map(|(_, cfg)| cfg.contrast)
                .unwrap_or(0);
            let effective_contrast = if lower_contrast {
                base_contrast.saturating_sub(20).clamp(-100, 100)
            } else {
                base_contrast.clamp(-100, 100)
            };
            let _ =
                player.queue_property_command("contrast", serde_json::json!(effective_contrast));
        }
    }

    /// Pushes 16 normalized audio spectrum bands (`0.0..=1.0`) to all active scene players.
    pub fn push_audio_bands(&mut self, bands: [f32; 16]) {
        for scene in self.scene_players.values() {
            scene.set_audio_bands(bands);
        }
    }

    /// Checks if a player for a specific monitor is running and recovers if crashed.
    pub fn check_and_recover_players(&mut self) {
        let devices: Vec<String> = self.windows.keys().cloned().collect();

        for dev in devices {
            // Do not attempt to recover a player on a monitor that is tracked as failed on disconnect
            if self.disconnected_failed_players.contains(&dev) {
                continue;
            }

            // Only check/recover if there is an active configured source for this device
            if !self.active_sources.contains_key(&dev)
                || self.static_players.contains_key(&dev)
                || self.scene_players.contains_key(&dev)
                || self.web_players.contains_key(&dev)
            {
                continue;
            }

            let needs_restart = match self.players.get_mut(&dev) {
                Some(player) => player.uptime_secs() >= 1 && !player.is_alive(),
                None => true,
            };

            if needs_restart {
                let backoff = self.backoffs.entry(dev.clone()).or_default();
                if backoff.can_retry() {
                    warn!(device = %dev, attempt = backoff.consecutive_failures + 1, "Player dead or missing. Attempting recovery...");
                    if backoff.record_failure() {
                        if let Some((path, cfg)) = self.active_sources.get(&dev).cloned() {
                            if let Err(error) = self.play_video_on_monitor(&dev, path, cfg) {
                                warn!(device = %dev, %error, "Player recovery failed");
                            }
                        }
                    } else {
                        warn!(device = %dev, "Max retry limit reached. Backing off recovery until manual intervention.");
                    }
                }
            } else if let Some(player) = self.players.get_mut(&dev) {
                if player.is_alive() {
                    if let Some(backoff) = self.backoffs.get_mut(&dev) {
                        if backoff.consecutive_failures > 0 {
                            backoff.record_success();
                            info!(device = %dev, "Player recovered successfully; reset backoff.");
                        }
                    }
                }
            }
        }
    }

    /// Returns structured telemetry for all active players.
    pub fn collect_telemetry(&mut self) -> Vec<PlayerTelemetry> {
        let mut metrics = Vec::new();

        for (dev, player) in &mut self.players {
            let (w, h, fps, gpu) = player.query_video_details();
            metrics.push(PlayerTelemetry {
                device_name: dev.clone(),
                active_decoder: player.active_decoder().to_string(),
                state: player.state(),
                memory_working_set_bytes: player.get_memory_bytes(),
                uptime_secs: player.uptime_secs(),
                video_width: w,
                video_height: h,
                video_fps: fps,
                gpu_context: gpu,
            });
        }

        metrics
    }

    /// Checks host health and display configuration, recovering if Explorer restarted.
    pub fn refresh(&mut self) -> Result<(), WallpaperManagerError> {
        #[cfg(windows)]
        {
            if !self.host.is_valid() {
                self.force_recover_explorer()?;
            } else {
                let _ = self.host.update_rect();
                self.attach_all_monitors()?;
            }
        }

        Ok(())
    }

    /// Explicitly handles Explorer restart notification: tears down players and re-attaches to the new WorkerW.
    pub fn force_recover_explorer(&mut self) -> Result<(), WallpaperManagerError> {
        #[cfg(windows)]
        {
            warn!("Explorer restart detected: tearing down existing MPV players and windows");

            // 1. Preserve active sources across all failure and recovery paths
            let saved_sources = self.active_sources.clone();

            // 2. Stop all players and inspect shutdown outcomes
            let shutdown_summary = self.stop_all();
            let failed_devices: std::collections::HashSet<String> = shutdown_summary
                .failed
                .iter()
                .map(|(d, _)| d.clone())
                .collect();

            // 3. Clear windows that belong to successfully stopped players or dead host.
            // When Explorer restarts, old WorkerW and its child HWNDs may already be destroyed.
            // WallpaperWindow::drop safely handles already-destroyed HWNDs.
            self.windows.clear();

            // 4. Re-discover fresh desktop host.
            // If Explorer is still initializing and WorkerW is not yet ready, restore
            // active sources so future recovery attempts retain the assignments.
            let host_res = ensure_desktop_host();
            let new_host = match host_res {
                Ok(h) => h,
                Err(e) => {
                    self.active_sources = saved_sources;
                    return Err(WallpaperManagerError::DesktopHost(e));
                }
            };
            self.host = new_host;
            info!(
                selected_host = format_args!("0x{:X}", self.host.hwnd.0 as isize),
                "Re-discovered new desktop host after Explorer restart"
            );

            // 5. Re-attach wallpaper windows to the new host.
            // If attachment fails, restore active sources for future recovery attempts.
            if let Err(e) = self.attach_all_monitors() {
                self.active_sources = saved_sources;
                return Err(e);
            }

            // 6. Handle successful and failed monitors independently:
            // - NEVER launch a replacement player for a monitor whose previous player failed to terminate.
            // - Preserve saved wallpaper assignments in self.active_sources for all monitors.
            // - Launch replacement players only on healthy monitors where shutdown succeeded.
            let mut launch_errors = Vec::new();
            for (dev, (path, cfg)) in saved_sources {
                if failed_devices.contains(&dev) {
                    warn!(
                        device = %dev,
                        "Skipping player launch during Explorer recovery: previous player failed to terminate"
                    );
                    // Preserve assignment in active_sources for future recovery retry
                    self.active_sources.insert(dev, (path, cfg));
                    continue;
                }

                if self.windows.contains_key(&dev) {
                    info!(device = %dev, "Restoring video wallpaper on recreated host window");
                    if let Err(e) = self.play_video_on_monitor(&dev, path.clone(), cfg.clone()) {
                        error!(device = %dev, error = %e, "Failed to launch replacement player during Explorer recovery");
                        launch_errors.push((dev.clone(), e.to_string()));
                        // Preserve assignment even if launch failed
                        self.active_sources.insert(dev, (path, cfg));
                    }
                }
            }

            // 7. Clearly expose recovery failure if any player failed shutdown or launch
            if !shutdown_summary.failed.is_empty() || !launch_errors.is_empty() {
                let mut all_failed_monitors = Vec::new();
                for (d, _) in &shutdown_summary.failed {
                    if !all_failed_monitors.contains(d) {
                        all_failed_monitors.push(d.clone());
                    }
                }
                for (d, _) in &launch_errors {
                    if !all_failed_monitors.contains(d) {
                        all_failed_monitors.push(d.clone());
                    }
                }
                let mut all_errors = shutdown_summary.failed;
                all_errors.extend(launch_errors);

                warn!(
                    failed_count = all_failed_monitors.len(),
                    failed_monitors = ?all_failed_monitors,
                    "Explorer recovery completed with partial failure; retained failed players"
                );

                return Err(WallpaperManagerError::ExplorerRecoveryPartial {
                    failed_monitors: all_failed_monitors,
                    errors: all_errors,
                });
            }
        }

        Ok(())
    }

    /// Pumps pending Win32 messages without blocking.
    pub fn pump_messages(&self) -> bool {
        #[cfg(windows)]
        {
            use windows::Win32::UI::WindowsAndMessaging::{
                DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE, WM_QUIT,
            };

            let mut msg = MSG::default();
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        return false;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }

        if let Ok(mut ramps) = self.scene_fade_ramps.lock() {
            if !ramps.is_empty() {
                let now = std::time::Instant::now();
                let mut done = Vec::new();
                for (dev, ramp) in ramps.iter() {
                    if let Some(scene) = self.scene_players.get(dev) {
                        let elapsed =
                            now.saturating_duration_since(ramp.started_at).as_secs_f32() * 1000.0;
                        let t = (elapsed / ramp.duration_ms.max(1) as f32).clamp(0.0, 1.0);
                        let eased = t * (2.0 - t);
                        let alpha = ramp.start_alpha + (1.0 - ramp.start_alpha) * eased;
                        scene.set_fade_level(alpha);
                        if t >= 1.0 {
                            done.push(dev.clone());
                        }
                    } else {
                        done.push(dev.clone());
                    }
                }
                for dev in done {
                    ramps.remove(&dev);
                }
            }
        }

        true
    }

    /// Returns a reference to the active desktop host.
    pub fn host(&self) -> &DesktopHost {
        &self.host
    }

    /// Returns a reference to the wallpaper window for a specific monitor device.
    pub fn window(&self, device: &str) -> Option<&WallpaperWindow> {
        self.windows.get(device)
    }

    /// Returns list of active monitor device names.
    pub fn active_devices(&self) -> Vec<String> {
        self.windows.keys().cloned().collect()
    }

    /// Returns the number of active wallpaper windows.
    pub fn window_count(&self) -> usize {
        self.windows.len()
    }

    /// Returns the number of active video players.
    pub fn player_count(&self) -> usize {
        self.players.len()
    }

    /// Returns a reference to the active video player for a specific monitor device.
    pub fn player(&self, device: &str) -> Option<&MpvPlayer> {
        self.players.get(device)
    }

    /// Returns a mutable reference to the active video player for a specific monitor device.
    pub fn player_mut(&mut self, device: &str) -> Option<&mut MpvPlayer> {
        self.players.get_mut(device)
    }

    /// Returns whether a monitor device has an active video source configured.
    pub fn has_active_source(&self, device: &str) -> bool {
        self.active_sources.contains_key(device)
    }

    /// Returns the active video source path for a monitor device if active.
    pub fn active_source_path(&self, device: &str) -> Option<&Path> {
        self.active_sources.get(device).map(|(p, _)| p.as_path())
    }

    /// Returns the active source string (video path or web URL) for a monitor device if active.
    pub fn active_source_string(&self, device: &str) -> Option<String> {
        self.active_sources
            .get(device)
            .map(|(p, _)| p.to_string_lossy().to_string())
            .or_else(|| self.web_players.get(device).map(|w| w.url().to_string()))
    }

    /// Returns the number of configured active video sources.
    pub fn active_source_count(&self) -> usize {
        self.active_sources.len()
    }

    /// For testing: overrides monitor enumeration with a simulated monitor topology.
    #[doc(hidden)]
    pub fn set_test_monitors(&mut self, monitors: Option<Vec<crate::MonitorInfo>>) {
        self.test_monitors = monitors;
    }

    /// For testing: sets an event recorder to verify execution order deterministically.
    #[doc(hidden)]
    pub fn set_lifecycle_recorder(
        &mut self,
        recorder: Option<std::sync::Arc<std::sync::Mutex<Vec<String>>>>,
    ) {
        self.lifecycle_recorder = recorder;
    }

    #[doc(hidden)]
    pub fn record_lifecycle_event(&self, event: &str) {
        if let Some(recorder) = &self.lifecycle_recorder {
            if let Ok(mut list) = recorder.lock() {
                list.push(event.to_string());
            }
        }
    }
}

fn is_compiled_scene_source(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("index.html"))
        && path
            .parent()
            .is_some_and(|p| p.join("scene_bundle.json").is_file())
}

fn is_web_wallpaper_source(path: &Path) -> bool {
    let s = path.to_string_lossy();
    if wallpaper_core::online::is_network_stream_url(&s) {
        return false;
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        return true;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
}

impl wallpaper_core::monitors::WallpaperHost for WallpaperManager {
    fn start_wallpaper(
        &mut self,
        device: &str,
        assignment: &wallpaper_core::monitors::Assignment,
    ) -> Result<(), wallpaper_core::monitors::StartError> {
        let source_str = assignment.video_path.to_string_lossy();
        if is_compiled_scene_source(&assignment.video_path) {
            if let Some(scene_dir) = assignment.video_path.parent() {
                let settings = wallpaper_core::SceneUserSettings::load_from_scene_dir(scene_dir);
                if !settings.use_browser_fallback {
                    match self.play_scene_on_monitor(device, scene_dir, &assignment.config) {
                        Ok(()) => return Ok(()),
                        Err(err) => {
                            error!(
                                device = %device,
                                %err,
                                "Native OpenGL 3.3 scene renderer failed; refusing automatic browser fallback"
                            );
                            return Err(wallpaper_core::monitors::StartError::Failed(format!(
                                "native scene renderer failed: {err}"
                            )));
                        }
                    }
                }
                // Explicit browser mode (`use_browser_fallback == true`)
                return self
                    .play_web_on_monitor(device, &source_str)
                    .map_err(|error| {
                        wallpaper_core::monitors::StartError::Failed(error.to_string())
                    });
            }
            return Err(wallpaper_core::monitors::StartError::Failed(
                "compiled scene source missing parent directory".to_string(),
            ));
        }
        if is_web_wallpaper_source(&assignment.video_path) {
            if let Some(dir) = assignment.video_path.parent() {
                let settings = wallpaper_core::SceneUserSettings::load_from_scene_dir(dir);
                if !settings.use_browser_fallback {
                    match settings.web_render_mode {
                        wallpaper_core::WebRenderMode::BakedVideo => {
                            let baked_mp4 = dir.join("rw_baked.mp4");
                            if baked_mp4.is_file() {
                                info!(
                                    device = %device,
                                    baked = %baked_mp4.display(),
                                    "Playing baked low-RAM video (Option A)"
                                );
                                return self
                                    .play_video_on_monitor(
                                        device,
                                        baked_mp4,
                                        assignment.config.clone(),
                                    )
                                    .map_err(|error| {
                                        wallpaper_core::monitors::StartError::Failed(
                                            error.to_string(),
                                        )
                                    });
                            }
                            warn!(
                                device = %device,
                                scene_dir = %dir.display(),
                                "Option A (Baked Video) selected, but rw_baked.mp4 has not been baked yet; playing in browser"
                            );
                        }
                        wallpaper_core::WebRenderMode::NativeScene => {
                            if wallpaper_core::scene_pkg::is_desktophut_web_bundle(dir) {
                                match wallpaper_core::scene_pkg::convert_desktophut_to_native_scene(
                                    dir,
                                ) {
                                    Ok(_) => {
                                        info!(
                                            device = %device,
                                            scene_dir = %dir.display(),
                                            "Playing converted native OpenGL 3.3 scene (Option B)"
                                        );
                                        match self.play_scene_on_monitor(
                                            device,
                                            dir,
                                            &assignment.config,
                                        ) {
                                            Ok(()) => return Ok(()),
                                            Err(err) => {
                                                warn!(
                                                    device = %device,
                                                    %err,
                                                    "Native scene playback failed; falling back to web player"
                                                );
                                            }
                                        }
                                    }
                                    Err(err) => {
                                        warn!(
                                            device = %device,
                                            %err,
                                            "Could not convert DesktopHut bundle; falling back to web player"
                                        );
                                    }
                                }
                            } else {
                                warn!(
                                    device = %device,
                                    scene_dir = %dir.display(),
                                    "Option B (Native OpenGL) selected, but this web bundle is not a DesktopHut 2.5D format; playing in browser"
                                );
                            }
                        }
                        wallpaper_core::WebRenderMode::Browser => {}
                    }
                }
            }
            return self
                .play_web_on_monitor(device, &source_str)
                .map_err(|error| wallpaper_core::monitors::StartError::Failed(error.to_string()));
        }
        if !wallpaper_core::online::is_network_stream_url(&source_str)
            && !assignment.video_path.is_file()
        {
            return Err(wallpaper_core::monitors::StartError::Failed(format!(
                "wallpaper file does not exist: {}",
                assignment.video_path.display()
            )));
        }
        self.play_video_on_monitor(
            device,
            assignment.video_path.clone(),
            assignment.config.clone(),
        )
        .map_err(|error| wallpaper_core::monitors::StartError::Failed(error.to_string()))
    }

    fn stop_wallpaper(&mut self, device: &str) -> Result<(), String> {
        if let Some(mut player) = self.players.remove(device) {
            if let Err(error) = player.stop() {
                self.players.insert(device.to_string(), player);
                return Err(error.to_string());
            }
        }
        if self.static_players.remove(device).is_some() {
            if let Some(win) = self.windows.get_mut(device) {
                win.clear_static_image();
            }
        }
        if let Some(mut web) = self.web_players.remove(device) {
            let _ = web.stop();
        }
        if let Some(mut scene) = self.scene_players.remove(device) {
            scene.stop();
        }
        self.active_sources.remove(device);
        self.backoffs.remove(device);
        self.disconnected_failed_players.remove(device);
        Ok(())
    }

    fn player_reports(&mut self) -> Vec<wallpaper_core::health::PlayerReport> {
        use wallpaper_core::health::{PlayerReport, RecoveryState, Signal};

        let mut reports = Vec::with_capacity(
            self.players.len() + self.static_players.len() + self.web_players.len(),
        );
        for (device, (_, mem_bytes)) in &self.static_players {
            reports.push(PlayerReport {
                device: device.clone(),
                state: PlaybackState::Playing,
                uptime: None,
                memory_bytes: *mem_bytes,
                process_alive: Signal::from_bool(true),
                recovery: None,
            });
        }
        let scene_count = self.scene_players.len().max(1) as u64;
        for (device, scene) in &self.scene_players {
            if self.players.contains_key(device) || self.static_players.contains_key(device) {
                continue;
            }
            reports.push(PlayerReport {
                device: device.clone(),
                state: if scene.is_paused() {
                    PlaybackState::Paused
                } else if scene.is_alive() {
                    PlaybackState::Playing
                } else {
                    PlaybackState::Stopped
                },
                uptime: None,
                memory_bytes: scene.memory_bytes() / scene_count,
                process_alive: Signal::from_bool(scene.is_alive()),
                recovery: None,
            });
        }
        for (device, web) in &mut self.web_players {
            if self.players.contains_key(device) || self.static_players.contains_key(device) {
                continue;
            }
            reports.push(PlayerReport {
                device: device.clone(),
                state: if web.is_paused() {
                    PlaybackState::Paused
                } else {
                    PlaybackState::Playing
                },
                uptime: Some(web.uptime()),
                memory_bytes: web.get_memory_bytes(),
                process_alive: Signal::from_bool(web.is_alive()),
                recovery: None,
            });
        }
        for (device, player) in &mut self.players {
            let recovery = self.backoffs.get(device).and_then(|backoff| {
                if backoff.consecutive_failures == 0 {
                    None
                } else if backoff.consecutive_failures > backoff.max_failures {
                    Some(RecoveryState::Exhausted {
                        attempts: backoff.consecutive_failures,
                    })
                } else {
                    Some(RecoveryState::InProgress {
                        attempt: backoff.consecutive_failures,
                    })
                }
            });
            reports.push(PlayerReport {
                device: device.clone(),
                state: player.state(),
                uptime: Some(std::time::Duration::from_secs(player.uptime_secs())),
                memory_bytes: player.get_memory_bytes(),
                process_alive: Signal::from_bool(player.is_alive()),
                recovery,
            });
        }
        reports
    }
}

impl WallpaperManager {
    /// Performs one bounded MPV IPC health probe per active player.
    pub fn probe_players(&mut self) -> Vec<wallpaper_core::health::ProbeResult> {
        let mut results = Vec::with_capacity(self.players.len());
        for (device, player) in &self.players {
            if let Some((ipc_responded, video_initialized)) =
                player.request_video_probe().ok().flatten()
            {
                results.push(wallpaper_core::health::ProbeResult {
                    device: device.clone(),
                    ipc_responded,
                    video_initialized,
                });
            }
        }
        results
    }
}

impl Drop for WallpaperManager {
    fn drop(&mut self) {
        self.stop_all();
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use wallpaper_core::monitors::{Assignment, WallpaperHost};

    #[test]
    fn start_wallpaper_does_not_auto_fallback_to_browser_on_scene_failure() {
        let root = std::env::temp_dir().join(format!(
            "rw-mgr-no-fallback-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let index_html = root.join("index.html");
        std::fs::write(&index_html, "<!DOCTYPE html><html></html>").unwrap();
        std::fs::write(root.join("scene_bundle.json"), "{}").unwrap();

        let host = DesktopHost {
            hwnd: windows::Win32::Foundation::HWND(std::ptr::null_mut()),
            kind: crate::desktop_host::DesktopHostKind::WorkerW,
            rect: windows::Win32::Foundation::RECT::default(),
            shell_view_hwnd: None,
            diagnostics: crate::desktop_host::DesktopHostDiagnostics {
                progman_hwnd: 0,
                shell_container_hwnd: None,
                shell_view_hwnd: None,
                workerw_windows: Vec::new(),
                selected_host_hwnd: 0,
                host_kind: crate::desktop_host::DesktopHostKind::WorkerW,
                host_rect: (0, 0, 1920, 1080),
            },
        };

        let mut manager = WallpaperManager {
            host,
            windows: HashMap::new(),
            players: HashMap::new(),
            static_players: HashMap::new(),
            web_players: HashMap::new(),
            scene_players: HashMap::new(),
            active_sources: HashMap::new(),
            backoffs: HashMap::new(),
            disconnected_failed_players: HashSet::new(),
            mpv_transition_cancels: HashMap::new(),
            scene_fade_ramps: std::sync::Mutex::new(HashMap::new()),
            accessibility_overrides: (false, false, 1.0),
            test_monitors: None,
            lifecycle_recorder: None,
        };

        let assignment = Assignment {
            video_path: index_html,
            config: PlaybackConfig::default(),
        };

        let res = manager.start_wallpaper("\\\\.\\DISPLAY_MISSING", &assignment);
        match res {
            Err(wallpaper_core::monitors::StartError::Failed(msg)) => {
                assert!(
                    msg.contains("native scene renderer failed"),
                    "unexpected error message: {msg}"
                );
            }
            other => {
                panic!("expected native scene failure without browser fallback, got {other:?}")
            }
        }
        assert!(
            manager.web_players.is_empty(),
            "WebPlayer must not be launched on native scene failure"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
