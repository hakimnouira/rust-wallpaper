//! Portable setup export and restore (playlists, monitor assignments, playback settings, automation rules).
//!
//! Deliberately excludes machine-specific absolute paths, credentials, API tokens, and pairing codes.

use crate::{
    AutomationRule, PerformanceProfile, PlaybackSettings, VideoQuality, Wallpaper, WallpaperId,
    WallpaperPlaylist,
};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const SETUP_BACKUP_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortablePlaylist {
    pub name: String,
    pub item_titles: Vec<String>,
    pub item_filenames: Vec<String>,
    pub interval_secs: u64,
    pub shuffle: bool,
    #[serde(default)]
    pub schedule_slot: crate::ScheduleTimeSlot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableMonitorAssignment {
    /// Monitor device or index label (e.g. `\\.\DISPLAY1`).
    pub monitor: String,
    pub wallpaper_title: String,
    pub wallpaper_filename: String,
    pub mute: bool,
    pub volume: u32,
    pub playback_speed_pct: u32,
}

/// Portable JSON backup of user setup (no credentials, tokens, or machine-local directories).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetupBackup {
    pub schema_version: u32,
    pub profile: PerformanceProfile,
    pub playback_settings: PlaybackSettings,
    pub target_fps: Option<u32>,
    pub ram_budget_mb: Option<u32>,
    #[serde(default)]
    pub total_ram_budget_mb: Option<u32>,
    #[serde(default)]
    pub gpu_vram_budget_mb: Option<u32>,
    pub quality: VideoQuality,
    #[serde(default)]
    pub scene_render_scale: Option<f32>,
    pub auto_cycle_enabled: bool,
    pub auto_cycle_interval_secs: u64,
    pub auto_cycle_shuffle: bool,
    #[serde(default)]
    pub active_playlist_name: Option<String>,
    #[serde(default)]
    pub playlists: Vec<PortablePlaylist>,
    #[serde(default)]
    pub monitor_assignments: Vec<PortableMonitorAssignment>,
    #[serde(default)]
    pub automation_rules: Vec<AutomationRule>,
}

/// Extracts only the final filename component from a path so machine-specific folders are stripped.
pub fn portable_filename(path_or_url: &str) -> String {
    let trimmed = path_or_url.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        // Strip query/credentials and keep only the final path segment.
        let without_query = trimmed.split('?').next().unwrap_or(trimmed);
        return without_query
            .rsplit('/')
            .next()
            .unwrap_or(without_query)
            .to_string();
    }
    Path::new(trimmed)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string()
}

/// Matches a portable `(title, filename)` pair against the target machine's library.
pub fn match_portable_wallpaper(
    title: &str,
    filename: &str,
    library_wallpapers: &[Wallpaper],
) -> Option<WallpaperId> {
    if !filename.is_empty() {
        if let Some(wp) = library_wallpapers
            .iter()
            .find(|w| portable_filename(w.source()).eq_ignore_ascii_case(filename))
        {
            return Some(wp.id);
        }
    }
    let norm_title = title.trim();
    if !norm_title.is_empty() {
        if let Some(wp) = library_wallpapers
            .iter()
            .find(|w| w.title().trim().eq_ignore_ascii_case(norm_title))
        {
            return Some(wp.id);
        }
    }
    None
}

/// Builds portable playlists from library playlists, stripping machine-specific paths.
pub fn to_portable_playlists(
    playlists: &[WallpaperPlaylist],
    wallpapers: &[Wallpaper],
) -> Vec<PortablePlaylist> {
    playlists
        .iter()
        .map(|pl| {
            let mut titles = Vec::with_capacity(pl.wallpaper_ids.len());
            let mut filenames = Vec::with_capacity(pl.wallpaper_ids.len());
            for id in &pl.wallpaper_ids {
                if let Some(wp) = wallpapers.iter().find(|w| w.id == *id) {
                    titles.push(wp.title().to_string());
                    filenames.push(portable_filename(wp.source()));
                }
            }
            PortablePlaylist {
                name: pl.name.clone(),
                item_titles: titles,
                item_filenames: filenames,
                interval_secs: pl.interval_secs,
                shuffle: pl.shuffle,
                schedule_slot: pl.time_slot,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{WallpaperKind, WallpaperMetadata};

    #[test]
    fn export_strips_machine_paths_and_restores_matching_wallpapers() {
        let mut wp = Wallpaper::new(
            "Neon Rain",
            r"C:\Users\alice\AppData\Local\RustWallpaper\downloads\neon_rain.mp4",
            WallpaperKind::Video,
        );
        wp.metadata = WallpaperMetadata {
            title: "Neon Rain".into(),
            source: r"C:\Users\alice\AppData\Local\RustWallpaper\downloads\neon_rain.mp4".into(),
            ..wp.metadata
        };
        let pl = WallpaperPlaylist {
            id: "pl-1".into(),
            name: "Evening".into(),
            wallpaper_ids: vec![wp.id],
            interval_secs: 600,
            shuffle: true,
            created_at: "0".into(),
            time_slot: crate::ScheduleTimeSlot::Sunset,
        };
        let portable_pls = to_portable_playlists(&[pl], &[wp.clone()]);
        let backup = SetupBackup {
            schema_version: SETUP_BACKUP_SCHEMA_VERSION,
            profile: PerformanceProfile::Balanced,
            playback_settings: PlaybackSettings::default(),
            target_fps: Some(60),
            ram_budget_mb: Some(64),
            total_ram_budget_mb: Some(512),
            gpu_vram_budget_mb: None,
            quality: VideoQuality::Balanced,
            scene_render_scale: Some(0.85),
            auto_cycle_enabled: true,
            auto_cycle_interval_secs: 600,
            auto_cycle_shuffle: true,
            active_playlist_name: Some("Evening".into()),
            playlists: portable_pls,
            monitor_assignments: vec![PortableMonitorAssignment {
                monitor: r"\\.\DISPLAY1".into(),
                wallpaper_title: "Neon Rain".into(),
                wallpaper_filename: portable_filename(wp.source()),
                mute: true,
                volume: 50,
                playback_speed_pct: 100,
            }],
            automation_rules: Vec::new(),
        };

        let json = serde_json::to_string_pretty(&backup).unwrap();
        assert!(
            !json.contains("C:\\Users\\alice"),
            "leaked machine path: {json}"
        );
        assert!(!json.contains("api_token"));

        let parsed: SetupBackup = serde_json::from_str(&json).unwrap();
        // Simulate restoring on a different PC where the file lives under D:\Wallpapers
        let target_wp = Wallpaper::new(
            "Neon Rain",
            r"D:\Wallpapers\neon_rain.mp4",
            WallpaperKind::Video,
        );
        let matched = match_portable_wallpaper(
            &parsed.monitor_assignments[0].wallpaper_title,
            &parsed.monitor_assignments[0].wallpaper_filename,
            std::slice::from_ref(&target_wp),
        );
        assert_eq!(matched, Some(target_wp.id));
    }
}
