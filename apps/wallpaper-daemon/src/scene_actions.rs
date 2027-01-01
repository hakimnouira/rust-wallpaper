//! Executes declarative scene actions (`EwwStyle.action` strings) clicked on
//! desktop widget packs: media transport, volume, power, app/URI launch, UI
//! navigation, search and wallpaper rotation.
//!
//! Actions are plain strings from JSON packs, so every handler is defensive:
//! unknown actions are logged once and ignored, and anything destructive
//! (shutdown / restart / logout) only runs after the user actually clicked
//! the matching region.

use tracing::{info, warn};

/// Everything an action may need from the daemon loop.
pub(crate) struct SceneActionCtx<'a> {
    pub media: &'a wallpaper_windows::media_session::MediaSessionMonitor,
    /// Launches the next ready wallpaper (respects the active playlist/runtime).
    pub next_wallpaper: Option<Box<dyn FnOnce() + 'a>>,
}

/// Supported action prefixes, documented in tests.
#[cfg(test)]
pub(crate) const SCENE_ACTIONS: &[&str] = &[
    "media.play_pause",
    "media.next",
    "media.prev",
    "media.mute",
    "volume.up",
    "volume.down",
    "volume.mute",
    "power.lock",
    "power.sleep",
    "power.shutdown",
    "power.restart",
    "power.logout",
    "open:settings",
    "open:library",
    "open:widgets",
    "open:monitor",
    "search",
    "next_wallpaper",
];

fn spawn(cmd: &str, args: &[&str]) -> bool {
    match std::process::Command::new(cmd)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(_) => true,
        Err(err) => {
            warn!(%err, cmd, "scene action failed to launch");
            false
        }
    }
}

/// Opens a path, folder or URI through the shell (supports `%ENV%` vars).
fn open_target(target: &str) -> bool {
    // `start` treats the first quoted argument as the window title.
    spawn("cmd.exe", &["/C", "start", "", target])
}

fn step_volume(delta: i32) {
    if let Ok((current, _)) = wallpaper_windows::get_default_volume() {
        let next = (current as i32 + delta).clamp(0, 100) as u8;
        let _ = wallpaper_windows::set_default_volume(next);
    }
}

/// Runs one action; returns `true` when it was recognised.
pub(crate) fn execute_scene_action(action: &str, ctx: SceneActionCtx<'_>) -> bool {
    let action = action.trim();
    let lower = action.to_ascii_lowercase();
    match lower.as_str() {
        "media.play_pause" => ctx.media.send_command("play_pause"),
        "media.next" => ctx.media.send_command("next"),
        "media.prev" => ctx.media.send_command("prev"),
        "media.mute" | "volume.mute" => {
            if let Ok((_, muted)) = wallpaper_windows::get_default_volume() {
                let _ = wallpaper_windows::set_default_mute(!muted);
            }
        }
        "volume.up" => step_volume(6),
        "volume.down" => step_volume(-6),
        "power.lock" => {
            spawn("rundll32.exe", &["user32.dll,LockWorkStation"]);
        }
        "power.sleep" => {
            // Suspend (hibernate off): SetSuspendState(0, 0, 0).
            spawn("rundll32.exe", &["powrprof.dll,SetSuspendState", "0,0,0"]);
        }
        "power.shutdown" => {
            info!("scene action: shutdown requested from desktop widget");
            spawn(
                "shutdown.exe",
                &[
                    "/s",
                    "/t",
                    "30",
                    "/c",
                    "RustWallpaper: shutting down in 30s (run 'shutdown /a' to cancel)",
                ],
            );
        }
        "power.restart" => {
            info!("scene action: restart requested from desktop widget");
            spawn(
                "shutdown.exe",
                &[
                    "/r",
                    "/t",
                    "30",
                    "/c",
                    "RustWallpaper: restarting in 30s (run 'shutdown /a' to cancel)",
                ],
            );
        }
        "power.logout" => {
            info!("scene action: sign-out requested from desktop widget");
            spawn("shutdown.exe", &["/l"]);
        }
        "open:settings" => {
            spawn("cmd.exe", &["/C", "start", "", "ms-settings:"]);
        }
        "open:library" | "open:widgets" | "open:monitor" => {
            let _ = wallpaper_windows::focus_existing_ui_window();
        }
        "search" => {
            // Open the Start menu / Windows Search (launching explorer.exe alone
            // toggles nothing on modern builds, so ask the shell for search).
            spawn("cmd.exe", &["/C", "start", "", "ms-search:?q="]);
        }
        "next_wallpaper" => {
            if let Some(next) = ctx.next_wallpaper {
                next();
            }
        }
        _ => {
            if let Some(target) = action.get(5..).filter(|_| lower.starts_with("launch:")) {
                let target = target.trim();
                if target.is_empty() {
                    return true;
                }
                if target.starts_with("http://") || target.starts_with("https://") {
                    open_target(target);
                } else if target == "mailto:" {
                    spawn("cmd.exe", &["/C", "start", "", "mailto:"]);
                } else {
                    // App name ("firefox") or path with env vars ("%USERPROFILE%\\Music").
                    open_target(&format!("\"{}\"", target.trim_matches('"')));
                }
            } else if let Some(uri) = action.get(5..).filter(|_| lower.starts_with("open:")) {
                // Any other `open:` target is treated as a shell URI.
                open_target(&format!("\"{}\"", uri.trim()));
            } else {
                warn!(action, "unknown scene action");
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn unknown_actions_are_rejected_without_side_effects() {
        let media = wallpaper_windows::media_session::MediaSessionMonitor::new();
        assert!(!execute_scene_action(
            "definitely.not.an.action",
            SceneActionCtx {
                media: &media,
                next_wallpaper: None
            }
        ));
    }

    #[test]
    fn next_wallpaper_invokes_callback_exactly_once() {
        let media = wallpaper_windows::media_session::MediaSessionMonitor::new();
        let calls = Cell::new(0);
        assert!(execute_scene_action(
            "next_wallpaper",
            SceneActionCtx {
                media: &media,
                next_wallpaper: Some(Box::new(|| {
                    calls.set(calls.get() + 1);
                })),
            }
        ));
        assert_eq!(calls.get(), 1);
        for a in SCENE_ACTIONS {
            assert_eq!(a.to_ascii_lowercase(), *a);
        }
    }
}
