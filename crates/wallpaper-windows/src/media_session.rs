//! Windows Global System Media Transport Controls (GSMTC) monitor & transport controller.
//!
//! Runs a lightweight background worker thread that polls active media playback
//! (Spotify, Chrome/Brave/Edge YouTube, Windows Media Player, etc.) ONLY when enabled,
//! and sleeps on a `Condvar` when disabled.

use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use wallpaper_core::telemetry::MediaNowPlaying;

#[derive(Debug, Clone, Default)]
pub struct MediaSessionSnapshot {
    pub info: Option<MediaNowPlaying>,
    pub art_rgba: Option<(u32, u32, Vec<u8>)>,
}

struct MediaControlState {
    enabled: bool,
    stop: bool,
    pending_action: Option<String>,
}

pub struct MediaSessionMonitor {
    state: Arc<(Mutex<MediaControlState>, Condvar)>,
    snapshot: Arc<Mutex<MediaSessionSnapshot>>,
    thread: Option<JoinHandle<()>>,
}

impl Default for MediaSessionMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaSessionMonitor {
    pub fn new() -> Self {
        let state = Arc::new((
            Mutex::new(MediaControlState {
                enabled: false,
                stop: false,
                pending_action: None,
            }),
            Condvar::new(),
        ));
        let snapshot = Arc::new(Mutex::new(MediaSessionSnapshot::default()));
        let state_bg = Arc::clone(&state);
        let snap_bg = Arc::clone(&snapshot);

        let thread = thread::Builder::new()
            .name("rw-gsmtc-media".into())
            .spawn(move || run_media_loop(state_bg, snap_bg))
            .ok();

        Self {
            state,
            snapshot,
            thread,
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        let (lock, cv) = &*self.state;
        if let Ok(mut g) = lock.lock() {
            if g.enabled != enabled {
                g.enabled = enabled;
                if !enabled {
                    if let Ok(mut s) = self.snapshot.lock() {
                        *s = MediaSessionSnapshot::default();
                    }
                }
                cv.notify_all();
            }
        }
    }

    pub fn send_command(&self, action: &str) {
        let (lock, cv) = &*self.state;
        if let Ok(mut g) = lock.lock() {
            g.pending_action = Some(action.to_string());
            cv.notify_all();
        }
    }

    pub fn snapshot(&self) -> MediaSessionSnapshot {
        self.snapshot.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Drop for MediaSessionMonitor {
    fn drop(&mut self) {
        let (lock, cv) = &*self.state;
        if let Ok(mut g) = lock.lock() {
            g.stop = true;
            cv.notify_all();
        }
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

/// Returns `true` when a GSMTC `SourceAppUserModelId` belongs to RustWallpaper or its
/// embedded wallpaper players (`mpv.exe`, `wallpaper-daemon.exe`, etc.), so the Media
/// Now Playing widget ignores wallpaper audio.
pub fn is_wallpaper_media_session(app_id: &str) -> bool {
    let lower = app_id.to_ascii_lowercase();
    lower.contains("mpv")
        || lower.contains("rustwallpaper")
        || lower.contains("wallpaper-daemon")
        || lower.contains("wallpaper_daemon")
        || lower.contains("wallpaper-ui")
}

#[cfg(windows)]
fn select_user_media_session(
    mgr: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager,
) -> Option<windows::Media::Control::GlobalSystemMediaTransportControlsSession> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus;

    if let Ok(current) = mgr.GetCurrentSession() {
        let app_id = current
            .SourceAppUserModelId()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        if !is_wallpaper_media_session(&app_id) {
            return Some(current);
        }
    }

    let sessions = mgr.GetSessions().ok()?;
    let count = sessions.Size().ok()?;
    let mut fallback = None;
    for i in 0..count {
        let Ok(session) = sessions.GetAt(i) else {
            continue;
        };
        let app_id = session
            .SourceAppUserModelId()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        if is_wallpaper_media_session(&app_id) {
            continue;
        }
        let is_playing = session
            .GetPlaybackInfo()
            .and_then(|p| p.PlaybackStatus())
            .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
            .unwrap_or(false);
        if is_playing {
            return Some(session);
        }
        if fallback.is_none() {
            fallback = Some(session);
        }
    }
    fallback
}

#[cfg(windows)]
fn friendly_app_name(raw_id: &str) -> String {
    let lower = raw_id.to_ascii_lowercase();
    if lower.contains("spotify") {
        "Spotify".into()
    } else if lower.contains("brave") {
        "Brave".into()
    } else if lower.contains("chrome") {
        "Chrome".into()
    } else if lower.contains("msedge") {
        "Edge".into()
    } else if lower.contains("firefox") {
        "Firefox".into()
    } else if lower.contains("vlc") {
        "VLC".into()
    } else if lower.contains("zune") || lower.contains("mediaplayer") {
        "Media Player".into()
    } else {
        raw_id
            .split(['!', '.', '\\'])
            .find(|s| !s.is_empty())
            .unwrap_or("Media")
            .to_string()
    }
}

#[cfg(windows)]
fn run_media_loop(
    state: Arc<(Mutex<MediaControlState>, Condvar)>,
    snapshot: Arc<Mutex<MediaSessionSnapshot>>,
) {
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };
    use windows::Storage::Streams::{Buffer, InputStreamOptions};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
    let mut last_art_key: Option<(String, String)> = None;
    let mut cached_art: Option<(u32, u32, Vec<u8>)> = None;
    let mut cached_dominant: Option<[u8; 3]> = None;

    loop {
        let (enabled, action) = {
            let (lock, cv) = &*state;
            let mut g = lock.lock().unwrap();
            while !g.enabled && g.pending_action.is_none() && !g.stop {
                g = cv.wait(g).unwrap();
            }
            if g.stop {
                break;
            }
            (g.enabled, g.pending_action.take())
        };

        if manager.is_none() {
            if let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() {
                if let Ok(mgr) = op.get() {
                    manager = Some(mgr);
                }
            }
        }

        if let (Some(act), Some(mgr)) = (action.as_deref(), manager.as_ref()) {
            if let Some(session) = select_user_media_session(mgr) {
                match act {
                    "play_pause" => {
                        if let Ok(op) = session.TryTogglePlayPauseAsync() {
                            let _ = op.get();
                        }
                    }
                    "next" => {
                        if let Ok(op) = session.TrySkipNextAsync() {
                            let _ = op.get();
                        }
                    }
                    "prev" => {
                        if let Ok(op) = session.TrySkipPreviousAsync() {
                            let _ = op.get();
                        }
                    }
                    other if other.starts_with("seek:") => {
                        if let Ok(secs) = other[5..].parse::<i64>() {
                            let ticks = secs.max(0) * 10_000_000;
                            if let Ok(op) = session.TryChangePlaybackPositionAsync(ticks) {
                                let _ = op.get();
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        if enabled {
            let mut next_snap = MediaSessionSnapshot::default();
            if let Some(mgr) = manager.as_ref() {
                if let Some(session) = select_user_media_session(mgr) {
                    let app_id = session
                        .SourceAppUserModelId()
                        .map(|s| s.to_string_lossy())
                        .unwrap_or_default();
                    let is_playing = session
                        .GetPlaybackInfo()
                        .and_then(|p| p.PlaybackStatus())
                        .map(|st| {
                            st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing
                        })
                        .unwrap_or(false);
                    let (position_secs, duration_secs) = session
                        .GetTimelineProperties()
                        .ok()
                        .map(|tl| {
                            let pos = tl
                                .Position()
                                .map(|t| (t.Duration.max(0) / 10_000_000) as u64)
                                .unwrap_or(0);
                            let end = tl
                                .EndTime()
                                .map(|t| (t.Duration.max(0) / 10_000_000) as u64)
                                .unwrap_or(0);
                            (pos.min(end), end)
                        })
                        .unwrap_or((0, 0));

                    if let Ok(props_op) = session.TryGetMediaPropertiesAsync() {
                        if let Ok(props) = props_op.get() {
                            let title = props
                                .Title()
                                .map(|s| s.to_string_lossy())
                                .unwrap_or_default();
                            let artist = props
                                .Artist()
                                .map(|s| s.to_string_lossy())
                                .unwrap_or_default();
                            let album = props
                                .AlbumTitle()
                                .map(|s| s.to_string_lossy())
                                .unwrap_or_default();

                            if !title.trim().is_empty() || !artist.trim().is_empty() {
                                let key = (title.clone(), artist.clone());
                                if last_art_key.as_ref() != Some(&key) {
                                    last_art_key = Some(key);
                                    cached_art = None;
                                    cached_dominant = None;
                                    if let Ok(thumb_ref) = props.Thumbnail() {
                                        if let Ok(stream_op) = thumb_ref.OpenReadAsync() {
                                            if let Ok(stream) = stream_op.get() {
                                                if let Ok(size) = stream.Size() {
                                                    let len = size.min(2 * 1024 * 1024) as u32;
                                                    if len > 0 {
                                                        if let Ok(buf) = Buffer::Create(len) {
                                                            if let Ok(read_op) = stream.ReadAsync(
                                                                &buf,
                                                                len,
                                                                InputStreamOptions::ReadAhead,
                                                            ) {
                                                                if read_op.get().is_ok() {
                                                                    if let Ok(reader) = windows::Storage::Streams::DataReader::FromBuffer(&buf) {
                                                                        let actual = buf.Length().unwrap_or(0) as usize;
                                                                        let mut raw = vec![0u8; actual];
                                                                        if actual > 0 && reader.ReadBytes(&mut raw).is_ok() {
                                                                            if let Ok(img) = image::load_from_memory(&raw) {
                                                                                let thumb = img.resize_to_fill(
                                                                                    96,
                                                                                    96,
                                                                                    image::imageops::FilterType::Triangle,
                                                                                ).to_rgba8();
                                                                                let bytes = thumb.into_raw();
                                                                                cached_dominant = compute_dominant_rgb(&bytes);
                                                                                cached_art = Some((96, 96, bytes));
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                next_snap.info = Some(MediaNowPlaying {
                                    title,
                                    artist,
                                    album,
                                    is_playing,
                                    app_name: friendly_app_name(&app_id),
                                    position_secs,
                                    duration_secs,
                                    dominant_rgb: cached_dominant,
                                });
                                next_snap.art_rgba = cached_art.clone();
                            }
                        }
                    }
                }
            }
            if let Ok(mut guard) = snapshot.lock() {
                *guard = next_snap;
            }
        }

        let (lock, cv) = &*state;
        let g = lock.lock().unwrap();
        if !g.stop && g.pending_action.is_none() {
            let _ = cv.wait_timeout(g, Duration::from_millis(1200));
        }
    }

    unsafe {
        CoUninitialize();
    }
}

#[cfg(windows)]
fn compute_dominant_rgb(rgba: &[u8]) -> Option<[u8; 3]> {
    let mut r_sum = 0u64;
    let mut g_sum = 0u64;
    let mut b_sum = 0u64;
    let mut weight_sum = 0u64;
    for px in rgba.as_chunks::<4>().0.iter().step_by(4) {
        if px[3] < 128 {
            continue;
        }
        let max_c = px[0].max(px[1]).max(px[2]) as u64;
        let min_c = px[0].min(px[1]).min(px[2]) as u64;
        let sat = max_c.saturating_sub(min_c);
        let w = 1 + (sat / 16);
        r_sum += (px[0] as u64) * w;
        g_sum += (px[1] as u64) * w;
        b_sum += (px[2] as u64) * w;
        weight_sum += w;
    }
    if weight_sum == 0 {
        return None;
    }
    Some([
        (r_sum / weight_sum).min(255) as u8,
        (g_sum / weight_sum).min(255) as u8,
        (b_sum / weight_sum).min(255) as u8,
    ])
}

#[cfg(not(windows))]
fn run_media_loop(
    _state: Arc<(Mutex<MediaControlState>, Condvar)>,
    _snapshot: Arc<Mutex<MediaSessionSnapshot>>,
) {
}

#[cfg(test)]
mod tests {
    use super::is_wallpaper_media_session;

    #[test]
    fn filters_wallpaper_player_sessions_and_keeps_user_apps() {
        assert!(is_wallpaper_media_session("mpv.exe"));
        assert!(is_wallpaper_media_session(
            "C:\\Program Files\\mpv\\mpv.exe"
        ));
        assert!(is_wallpaper_media_session("RustWallpaper.exe"));
        assert!(is_wallpaper_media_session("wallpaper-daemon.exe"));
        assert!(!is_wallpaper_media_session("Spotify.exe"));
        assert!(!is_wallpaper_media_session("Brave"));
        assert!(!is_wallpaper_media_session("Chrome"));
        assert!(!is_wallpaper_media_session("msedge.exe"));
        assert!(!is_wallpaper_media_session("vlc.exe"));
    }
}
