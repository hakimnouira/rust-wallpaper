//! Lucide-style 24×24 line icon catalog (ISC licensed, lucide.dev).
//!
//! Single source of truth shared by the native `resvg` renderer
//! (`wallpaper-windows::studio_gfx::StudioIcon`) and the HTML/CSS exporter.
//! Bodies use `"C"` placeholders for the stroke/fill color.

/// Maps friendly aliases (`"ram"`, `"prev"`, `"shutdown"`…) to a canonical icon name.
pub fn normalize_lucide_name(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "cpu" => Some("cpu"),
        "chip" => Some("cpu"),
        "memory" => Some("memory"),
        "ram" => Some("memory"),
        "disk" => Some("disk"),
        "storage" => Some("disk"),
        "drive" => Some("disk"),
        "hdd" => Some("disk"),
        "volume" => Some("volume"),
        "audio" => Some("volume"),
        "speaker" => Some("volume"),
        "mute" => Some("volumemute"),
        "volume_mute" => Some("volumemute"),
        "mic" => Some("mic"),
        "microphone" => Some("mic"),
        "sun" => Some("sun"),
        "brightness" => Some("sun"),
        "battery" => Some("battery"),
        "bat" => Some("battery"),
        "zap" => Some("zap"),
        "bolt" => Some("zap"),
        "headphones" => Some("headphones"),
        "headset" => Some("headphones"),
        "plug" => Some("plug"),
        "ac" => Some("plug"),
        "music" => Some("music"),
        "note" => Some("music"),
        "play" => Some("play"),
        "pause" => Some("pause"),
        "prev" => Some("skipback"),
        "skip_back" => Some("skipback"),
        "back" => Some("skipback"),
        "next" => Some("skipforward"),
        "skip_forward" => Some("skipforward"),
        "forward" => Some("skipforward"),
        "lock" => Some("lock"),
        "scissors" => Some("scissors"),
        "snip" => Some("scissors"),
        "eye" => Some("eye"),
        "eye_off" => Some("eyeoff"),
        "search" => Some("search"),
        "monitor" => Some("monitor"),
        "display" => Some("monitor"),
        "keyboard" => Some("keyboard"),
        "kbd" => Some("keyboard"),
        "pie" => Some("piechart"),
        "pie_chart" => Some("piechart"),
        "check" => Some("check"),
        "clock" => Some("clock"),
        "cloud" => Some("cloud"),
        "weather" => Some("cloud"),
        "power" => Some("power"),
        "shutdown" => Some("power"),
        "refresh" => Some("refresh"),
        "reboot" => Some("refresh"),
        "restart" => Some("refresh"),
        "moon" => Some("moon"),
        "sleep" => Some("moon"),
        "night" => Some("moon"),
        "logout" => Some("logout"),
        "exit" => Some("logout"),
        "wind" => Some("wind"),
        "mist" => Some("wind"),
        "folder" => Some("folder"),
        "dir" => Some("folder"),
        "timer" => Some("timer"),
        "uptime" => Some("timer"),
        "stopwatch" => Some("timer"),
        "globe" => Some("globe"),
        "web" => Some("globe"),
        "browser" => Some("globe"),
        "terminal" => Some("terminal"),
        "shell" => Some("terminal"),
        "mail" => Some("mail"),
        "email" => Some("mail"),
        "code" => Some("code"),
        "vscode" => Some("code"),
        "chat" => Some("messagecircle"),
        "discord" => Some("messagecircle"),
        "message" => Some("messagecircle"),
        "sliders" => Some("sliders"),
        "heart" => Some("heart"),
        "health" => Some("heart"),
        "wifi" => Some("wifi"),
        "network" => Some("wifi"),
        "user" => Some("user"),
        "avatar" => Some("user"),
        "profile" => Some("user"),
        _ => None,
    }
}

/// Returns the SVG body (24×24 viewBox, `"C"` color placeholders) for any alias.
pub fn lucide_svg(name: &str) -> Option<&'static str> {
    let canonical = normalize_lucide_name(name)?;
    lucide_svg_canonical(canonical)
}

/// Alias kept for exporters/tests that refer to icons by friendly name.
pub fn lucide_by_name(name: &str) -> Option<&'static str> {
    lucide_svg(name)
}

/// Returns the SVG body for a canonical icon name.
pub fn lucide_svg_canonical(canonical: &str) -> Option<&'static str> {
    match canonical {
        "cpu" => Some(
            r#"<rect x="4" y="4" width="16" height="16" rx="2" stroke="C" stroke-width="2" fill="none"/><rect x="9" y="9" width="6" height="6" fill="C"/><path d="M9 1v3M15 1v3M9 20v3M15 20v3M20 9h3M20 14h3M1 9h3M1 14h3" stroke="C" stroke-width="2" stroke-linecap="round"/>"#,
        ),
        "memory" => Some(
            r#"<rect x="2" y="6" width="20" height="11" rx="2" stroke="C" stroke-width="2" fill="none"/><path d="M6 10v3M10 10v3M14 10v3M18 10v3M6 17v2M18 17v2" stroke="C" stroke-width="2" stroke-linecap="round"/>"#,
        ),
        "disk" => Some(
            r#"<ellipse cx="12" cy="5" rx="9" ry="3" stroke="C" stroke-width="2" fill="none"/><path d="M3 5v14c0 1.66 4.03 3 9 3s9-1.34 9-3V5M3 12c0 1.66 4.03 3 9 3s9-1.34 9-3" stroke="C" stroke-width="2" fill="none"/>"#,
        ),
        "volume" => Some(
            r#"<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="C"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07M19.07 4.93a10 10 0 0 1 0 14.14" stroke="C" stroke-width="2" stroke-linecap="round" fill="none"/>"#,
        ),
        "volumemute" => Some(
            r#"<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="C"/><path d="M22 9l-6 6M16 9l6 6" stroke="C" stroke-width="2.2" stroke-linecap="round"/>"#,
        ),
        "mic" => Some(
            r#"<rect x="9" y="2" width="6" height="12" rx="3" stroke="C" stroke-width="2" fill="none"/><path d="M5 10a7 7 0 0 0 14 0M12 17v5M8 22h8" stroke="C" stroke-width="2" stroke-linecap="round" fill="none"/>"#,
        ),
        "sun" => Some(
            r#"<circle cx="12" cy="12" r="4.5" fill="C"/><path d="M12 2v2.5M12 19.5V22M4.93 4.93l1.77 1.77M17.3 17.3l1.77 1.77M2 12h2.5M19.5 12H22M4.93 19.07l1.77-1.77M17.3 6.7l1.77-1.77" stroke="C" stroke-width="2" stroke-linecap="round"/>"#,
        ),
        "battery" => Some(
            r#"<rect x="2" y="7" width="17" height="10" rx="2" stroke="C" stroke-width="2" fill="none"/><path d="M22 10.5v3" stroke="C" stroke-width="2.2" stroke-linecap="round"/><path d="M11 9.5l-2.5 3h3L10 15" stroke="C" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        ),
        "zap" => Some(r#"<polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2" fill="C"/>"#),
        "headphones" => Some(
            r#"<path d="M3 18v-6a9 9 0 0 1 18 0v6" stroke="C" stroke-width="2.2" stroke-linecap="round" fill="none"/><rect x="3" y="13" width="4" height="7" rx="1.5" fill="C"/><rect x="17" y="13" width="4" height="7" rx="1.5" fill="C"/>"#,
        ),
        "plug" => Some(
            r#"<path d="M12 22v-5M9 8V2M15 8V2M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z" stroke="C" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        ),
        "music" => Some(
            r#"<path d="M9 18V5l12-2v13" stroke="C" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/><circle cx="6" cy="18" r="3" fill="C"/><circle cx="18" cy="16" r="3" fill="C"/>"#,
        ),
        "play" => Some(r#"<polygon points="7 4 20 12 7 20 7 4" fill="C"/>"#),
        "pause" => Some(
            r#"<rect x="6" y="4" width="4.5" height="16" rx="1.4" fill="C"/><rect x="13.5" y="4" width="4.5" height="16" rx="1.4" fill="C"/>"#,
        ),
        "skipback" => Some(
            r#"<rect x="4" y="5" width="3" height="14" rx="1" fill="C"/><polygon points="20 5 9 12 20 19 20 5" fill="C"/>"#,
        ),
        "skipforward" => Some(
            r#"<polygon points="4 5 15 12 4 19 4 5" fill="C"/><rect x="17" y="5" width="3" height="14" rx="1" fill="C"/>"#,
        ),
        "lock" => Some(
            r#"<rect x="5" y="11" width="14" height="10" rx="2" stroke="C" stroke-width="2" fill="none"/><path d="M8 11V7a4 4 0 0 1 8 0v4" stroke="C" stroke-width="2" stroke-linecap="round" fill="none"/>"#,
        ),
        "scissors" => Some(
            r#"<circle cx="6" cy="6" r="3" stroke="C" stroke-width="2" fill="none"/><circle cx="6" cy="18" r="3" stroke="C" stroke-width="2" fill="none"/><path d="M20 4L8.12 15.88M14.47 14.48L20 20M8.12 8.12L12 12" stroke="C" stroke-width="2" stroke-linecap="round"/>"#,
        ),
        "eye" => Some(
            r#"<path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7-10-7-10-7z" stroke="C" stroke-width="2" fill="none"/><circle cx="12" cy="12" r="3" fill="C"/>"#,
        ),
        "eyeoff" => Some(
            r#"<path d="M17.94 17.94A10.94 10.94 0 0 1 12 19c-6.4 0-10-7-10-7a18.4 18.4 0 0 1 5.06-5.94M9.9 4.24A9.12 9.12 0 0 1 12 4c6.4 0 10 7 10 7a18.5 18.5 0 0 1-2.16 3.19M1 1l22 22" stroke="C" stroke-width="2" stroke-linecap="round" fill="none"/>"#,
        ),
        "search" => Some(
            r#"<circle cx="11" cy="11" r="7" stroke="C" stroke-width="2.2" fill="none"/><path d="M20 20l-4-4" stroke="C" stroke-width="2.2" stroke-linecap="round"/>"#,
        ),
        "monitor" => Some(
            r#"<rect x="2" y="3" width="20" height="14" rx="2" stroke="C" stroke-width="2" fill="none"/><path d="M8 21h8M12 17v4" stroke="C" stroke-width="2" stroke-linecap="round"/>"#,
        ),
        "keyboard" => Some(
            r#"<rect x="2" y="5" width="20" height="14" rx="2" stroke="C" stroke-width="2" fill="none"/><path d="M6 9h2M11 9h2M16 9h2M6 13h2M11 13h2M16 13h2M7 16h10" stroke="C" stroke-width="1.8" stroke-linecap="round"/>"#,
        ),
        "piechart" => Some(
            r#"<path d="M21.21 15.89A10 10 0 1 1 8 2.83" stroke="C" stroke-width="2.2" stroke-linecap="round" fill="none"/><path d="M22 12A10 10 0 0 0 12 2v10z" stroke="C" stroke-width="2.2" stroke-linejoin="round" fill="none"/>"#,
        ),
        "check" => Some(
            r#"<polyline points="20 6 9 17 4 12" stroke="C" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        ),
        "clock" => Some(
            r#"<circle cx="12" cy="12" r="9" stroke="C" stroke-width="2" fill="none"/><path d="M12 7v5l3.5 2" stroke="C" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        ),
        "cloud" => Some(
            r#"<path d="M18 10h-1.26A8 8 0 1 0 9 20h9a5 5 0 0 0 0-10z" stroke="C" stroke-width="2" stroke-linejoin="round" fill="none"/>"#,
        ),
        "power" => Some(
            r#"<path d="M18.36 6.64a9 9 0 1 1-12.73 0M12 2v10" stroke="C" stroke-width="2.2" stroke-linecap="round" fill="none"/>"#,
        ),
        "refresh" => Some(
            r#"<path d="M21 12a9 9 0 1 1-2.64-6.36L21 8M21 3v5h-5" stroke="C" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        ),
        "moon" => Some(
            r#"<path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z" stroke="C" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        ),
        "logout" => Some(
            r#"<path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4M16 17l5-5-5-5M21 12H9" stroke="C" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        ),
        "wind" => Some(
            r#"<path d="M9.59 4.59A2 2 0 1 1 11 8H2M12.59 19.41A2 2 0 1 0 14 16H2M17.73 7.73A2.5 2.5 0 1 1 19.5 12H2" stroke="C" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        ),
        "folder" => Some(
            r#"<path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" fill="C"/>"#,
        ),
        "timer" => Some(
            r#"<circle cx="12" cy="13" r="8" stroke="C" stroke-width="2.2" fill="none"/><path d="M12 9v4l2.5 2M9 2h6M12 2v3" stroke="C" stroke-width="2.2" stroke-linecap="round" fill="none"/>"#,
        ),
        "globe" => Some(
            r#"<circle cx="12" cy="12" r="9.5" stroke="C" stroke-width="2" fill="none"/><path d="M2.5 12h19M12 2.5a15 15 0 0 1 0 19M12 2.5a15 15 0 0 0 0 19" stroke="C" stroke-width="1.8" fill="none"/>"#,
        ),
        "terminal" => Some(
            r#"<rect x="2" y="4" width="20" height="16" rx="2.5" stroke="C" stroke-width="2" fill="none"/><path d="M6.5 9.5L10 12l-3.5 2.5M12.5 15h5" stroke="C" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        ),
        "mail" => Some(
            r#"<rect x="2" y="4" width="20" height="16" rx="2.5" stroke="C" stroke-width="2" fill="none"/><path d="M22 6l-10 7L2 6" stroke="C" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        ),
        "code" => Some(
            r#"<path d="M16 18l6-6-6-6M8 6l-6 6 6 6" stroke="C" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        ),
        "messagecircle" => Some(
            r#"<path d="M21 11.5a8.38 8.38 0 0 1-.9 3.8 8.5 8.5 0 0 1-7.6 4.7 8.38 8.38 0 0 1-3.8-.9L3 21l1.9-5.7a8.38 8.38 0 0 1-.9-3.8 8.5 8.5 0 0 1 4.7-7.6 8.38 8.38 0 0 1 3.8-.9h.5a8.48 8.48 0 0 1 8 8v.5z" stroke="C" stroke-width="2" stroke-linejoin="round" fill="none"/>"#,
        ),
        "sliders" => Some(
            r#"<path d="M4 21v-7M4 10V3M12 21v-9M12 8V3M20 21v-5M20 12V3M1 14h6M9 8h6M17 16h6" stroke="C" stroke-width="2" stroke-linecap="round" fill="none"/>"#,
        ),
        "heart" => Some(
            r#"<path d="M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78l1.06 1.06L12 21.23l7.78-7.78 1.06-1.06a5.5 5.5 0 0 0 0-7.78z" fill="C"/>"#,
        ),
        "wifi" => Some(
            r#"<path d="M5 12.55a11 11 0 0 1 14.08 0M1.42 9a16 16 0 0 1 21.16 0M8.53 16.11a6 6 0 0 1 6.95 0" stroke="C" stroke-width="2.1" stroke-linecap="round" fill="none"/><circle cx="12" cy="19.5" r="1.4" fill="C"/>"#,
        ),
        "user" => Some(
            r#"<circle cx="12" cy="8" r="4" stroke="C" stroke-width="2" fill="none"/><path d="M5 20c0-3.87 3.13-7 7-7s7 3.13 7 7" stroke="C" stroke-width="2" stroke-linecap="round" fill="none"/>"#,
        ),
        _ => None,
    }
}

/// Every canonical icon name.
pub const LUCIDE_NAMES: &[&str] = &[
    "cpu",
    "memory",
    "disk",
    "volume",
    "volumemute",
    "mic",
    "sun",
    "battery",
    "zap",
    "headphones",
    "plug",
    "music",
    "play",
    "pause",
    "skipback",
    "skipforward",
    "lock",
    "scissors",
    "eye",
    "eyeoff",
    "search",
    "monitor",
    "keyboard",
    "piechart",
    "check",
    "clock",
    "cloud",
    "power",
    "refresh",
    "moon",
    "logout",
    "wind",
    "folder",
    "timer",
    "globe",
    "terminal",
    "mail",
    "code",
    "messagecircle",
    "sliders",
    "heart",
    "wifi",
    "user",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_resolve_to_svg_bodies() {
        assert_eq!(normalize_lucide_name("RAM"), Some("memory"));
        assert_eq!(normalize_lucide_name("shutdown"), Some("power"));
        assert!(lucide_svg("skip_forward").is_some());
        assert!(lucide_svg("does-not-exist").is_none());
        for name in LUCIDE_NAMES {
            assert!(lucide_svg_canonical(name).is_some(), "{name}");
        }
    }
}
