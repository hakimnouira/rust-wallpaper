//! Native macOS-inspired desktop shell overlays:
//! 1. **macOS Glass Dock (`RustWallpaperMacDock`)** ??? bottom-center frosted glass dock
//!    with real extracted app icons, running dot indicators, hover magnification & tooltips.
//! 2. **macOS Top Menu Bar (`RustWallpaperMacTopBar`)** ??? top-edge frosted bar showing
//!    active window title, quick actions (`RustWallpaper`, `Hide Icons`), CPU/RAM, Battery & Clock.
//! 3. **Custom App Group Widgets (`RustWallpaperAppGroup`)** ??? Fences / macOS App Library
//!    floating folders on the desktop with real extracted icons & click-to-launch.
//! 4. Safe Windows Taskbar hide/restore helper (`Shell_TrayWnd` / `Shell_SecondaryTrayWnd`).

use crate::icon_customizer::extract_file_icon_rgba;
use crate::widget_overlay::{
    blit_rgba_rounded, draw_text, fill_circle_px, parse_hex_rgb, scale_alpha, OverlayFonts,
    PixelBuffer,
};
use chrono::Local;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use wallpaper_core::telemetry::SystemStats;
use wallpaper_core::widgets::{
    AppGroupWidgetConfig, MacDockConfig, MacDockPosition, MacTopBarConfig, WidgetOverlaySettings,
    WidgetThemePreset,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellAction {
    Launch(String),
    ToggleDesktopIcons,
    ShowMainWindow,
}

/// Shows or hides the Windows Taskbar (`Shell_TrayWnd` & `Shell_SecondaryTrayWnd`).
#[cfg(windows)]
pub fn set_windows_taskbar_hidden(hidden: bool) {
    use windows::core::w;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowW, GetClassNameW, ShowWindow, SW_HIDE, SW_SHOWNA,
    };

    let cmd = if hidden { SW_HIDE } else { SW_SHOWNA };
    unsafe {
        if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), None) {
            if !tray.0.is_null() {
                let _ = ShowWindow(tray, cmd);
            }
        }
        unsafe extern "system" fn enum_sec(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let mut buf = [0u16; 64];
            let len = GetClassNameW(hwnd, &mut buf) as usize;
            if len > 0 {
                let cls = String::from_utf16_lossy(&buf[..len]);
                if cls == "Shell_SecondaryTrayWnd" {
                    let cmd =
                        windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD(lparam.0 as i32);
                    let _ = ShowWindow(hwnd, cmd);
                }
            }
            BOOL(1)
        }
        let _ = EnumWindows(Some(enum_sec), LPARAM(cmd.0 as isize));
    }
}

#[cfg(not(windows))]
pub fn set_windows_taskbar_hidden(_hidden: bool) {}

/// Queries the foreground window's title for the macOS Top Menu Bar.
#[cfg(windows)]
pub fn query_active_window_title() -> String {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return "Desktop".into();
        }
        let mut buf = [0u16; 128];
        let n = GetWindowTextW(fg, &mut buf);
        if n <= 0 {
            return "Desktop".into();
        }
        let title = String::from_utf16_lossy(&buf[..n as usize])
            .trim()
            .to_string();
        if title.is_empty() {
            "Desktop".into()
        } else {
            title
        }
    }
}

#[cfg(not(windows))]
pub fn query_active_window_title() -> String {
    "Desktop".into()
}

/// Queries the focused window's active keyboard layout locale (e.g. `"en-US"`).
///
/// Adapted from Zebar's `providers/keyboard/keyboard_provider.rs`: reads
/// `GUITHREADINFO::hwndFocus` so edge/UWP/hosted apps return the right input layout.
#[cfg(windows)]
pub fn query_active_keyboard_layout() -> Option<String> {
    use windows::Win32::Globalization::{LCIDToLocaleName, LOCALE_ALLOW_NEUTRAL_NAMES};
    use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
    };

    const LOCALE_NAME_MAX_LEN: usize = 85;
    unsafe {
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(0, &mut gui).is_err() {
            return None;
        }
        let thread_id = GetWindowThreadProcessId(gui.hwndFocus, None);
        let hkl = GetKeyboardLayout(thread_id);
        let lang_id = (hkl.0 as usize as u32) & 0xffff;
        let mut buf = [0u16; LOCALE_NAME_MAX_LEN];
        let written = LCIDToLocaleName(lang_id, Some(&mut buf), LOCALE_ALLOW_NEUTRAL_NAMES);
        if written <= 0 {
            return None;
        }
        let end = (written as usize).saturating_sub(1);
        let name = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        (!name.is_empty()).then_some(name)
    }
}

#[cfg(not(windows))]
pub fn query_active_keyboard_layout() -> Option<String> {
    None
}

/// Renders the macOS Top Menu Bar into a premultiplied BGRA `PixelBuffer`.
pub fn render_mac_top_bar(
    cfg: &MacTopBarConfig,
    stats: &SystemStats,
    fonts: &OverlayFonts,
    screen_w: u32,
    light_mode: bool,
) -> PixelBuffer {
    let w = screen_w.max(640);
    let h = cfg.height.clamp(24, 40);
    let op = cfg.opacity.clamp(0.3, 1.0);
    let mut buf = PixelBuffer::new(w, h);

    let (bg, border, text_col, muted_col, pill_bg) = if light_mode {
        (
            [244, 247, 252, scale_alpha(222, op)],
            [15, 23, 42, scale_alpha(38, op)],
            [15, 23, 42, scale_alpha(248, op)],
            [71, 85, 105, scale_alpha(225, op)],
            [15, 23, 42, scale_alpha(24, op)],
        )
    } else {
        (
            [12, 16, 26, scale_alpha(218, op)],
            [255, 255, 255, scale_alpha(28, op)],
            [248, 250, 252, scale_alpha(248, op)],
            [148, 163, 184, scale_alpha(225, op)],
            [255, 255, 255, scale_alpha(26, op)],
        )
    };
    buf.fill_rounded_rect(0.0, 0.0, w as f32, h as f32, 0.0, bg);
    buf.fill_rounded_rect(0.0, h as f32 - 1.0, w as f32, 1.0, 0.0, border);

    let regular = fonts.regular.as_ref();
    let bold = fonts.bold.as_ref().or(regular);
    let mid_y = (h as f32 - 14.0) * 0.5;

    // Left: Geometric logo dot + "RustWallpaper" pill + active window title + "Icons" pill
    fill_circle_px(&mut buf, 18.0, h as f32 * 0.5, 5.5, [56, 189, 248, 245]);
    buf.fill_rounded_rect(30.0, 4.0, 96.0, h as f32 - 8.0, 5.0, pill_bg);
    draw_text(&mut buf, bold, "RustWallpaper", 37.0, mid_y, 12.0, text_col);

    buf.fill_rounded_rect(134.0, 4.0, 54.0, h as f32 - 8.0, 5.0, pill_bg);
    draw_text(&mut buf, regular, "Icons", 145.0, mid_y, 11.5, muted_col);

    let active_app: String = if stats.active_window_title.is_empty() {
        "Desktop".into()
    } else {
        let t = stats
            .active_window_title
            .rsplit(" - ")
            .next()
            .unwrap_or(&stats.active_window_title);
        t.chars().take(28).collect()
    };
    draw_text(&mut buf, bold, &active_app, 202.0, mid_y, 12.0, text_col);

    // Right: CPU/RAM, Battery, Clock
    let mut rx = w as f32 - 14.0;
    if cfg.show_clock {
        let now_str = Local::now().format("%a %b %d   %I:%M %p").to_string();
        let tw = now_str.len() as f32 * 6.8 + 8.0;
        rx -= tw;
        draw_text(&mut buf, bold, &now_str, rx, mid_y, 12.0, text_col);
        rx -= 16.0;
    }
    if cfg.show_battery {
        if let Some(pct) = stats.battery_pct {
            let mut btxt = if stats.on_battery == Some(true) {
                format!("Bat {pct}%")
            } else {
                format!("AC {pct}%")
            };
            if stats.on_battery == Some(true) {
                if let Some(secs) = stats.battery_time_remaining_secs {
                    btxt.push_str(&format!(
                        " ?? {}",
                        wallpaper_core::telemetry::format_duration_hm(secs)
                    ));
                }
            }
            let bw = btxt.len() as f32 * 6.5 + 8.0;
            rx -= bw;
            draw_text(&mut buf, regular, &btxt, rx, mid_y, 11.5, muted_col);
            rx -= 14.0;
        }
    }
    if let Some(layout) = stats.keyboard_layout.as_deref() {
        let short = layout.split('-').next().unwrap_or(layout).to_uppercase();
        if !short.is_empty() {
            let lw = (short.len() as f32 * 7.2 + 12.0).max(28.0);
            rx -= lw;
            buf.fill_rounded_rect(rx, 5.0, lw, (h as f32 - 10.0).max(14.0), 5.0, pill_bg);
            draw_text(&mut buf, bold, &short, rx + 6.0, mid_y, 10.5, text_col);
            rx -= 12.0;
        }
    }
    if cfg.show_cpu_ram {
        let sys_txt = format!(
            "CPU {:.0}%  ??  RAM {:.0}%",
            stats.cpu_usage_pct, stats.ram_pct
        );
        let sw = sys_txt.len() as f32 * 6.4 + 8.0;
        rx -= sw;
        draw_text(&mut buf, regular, &sys_txt, rx, mid_y, 11.5, muted_col);
    }

    buf
}

#[derive(Debug, Clone, Default)]
pub struct DockAnimState {
    pub scales: Vec<f32>,
    pub bounce_offsets: Vec<f32>,
    pub hovered_idx: Option<usize>,
    pub tooltip_idx: Option<usize>,
    pub tooltip_alpha: f32,
}

fn ease_out_cubic(t: f32) -> f32 {
    crate::edge_motion::EasingCurve::EaseCubic.eval(t as f64) as f32
}

/// Renders the macOS Floating Glass Dock into a premultiplied BGRA `PixelBuffer`
/// with smooth per-icon scale, click bounce, and tooltip fade animation state.
pub fn render_mac_dock_animated(
    cfg: &MacDockConfig,
    fonts: &OverlayFonts,
    light_mode: bool,
    anim: &DockAnimState,
) -> PixelBuffer {
    let n = cfg.items.len().max(1);
    let icon_sz = cfg.icon_size.clamp(32, 68);
    let slot_w = icon_sz as f32 + 16.0;
    let pad_x = 16.0;
    let dock_h = icon_sz as f32 + 24.0;
    let apron = 30.0;
    let width = ((n as f32) * slot_w + pad_x * 2.0).ceil().max(120.0) as u32;
    let height = (dock_h + apron + 6.0).ceil() as u32;

    let is_top = cfg.position == MacDockPosition::Top;
    let pill_y = if is_top { 4.0 } else { apron };

    let mut buf = PixelBuffer::new(width, height);
    let op = cfg.opacity.clamp(0.3, 1.0);
    let (bg, border, tip_bg, tip_fg) = if light_mode {
        (
            [244, 247, 252, scale_alpha(205, op)],
            [255, 255, 255, scale_alpha(175, op)],
            [15, 23, 42, scale_alpha(230, anim.tooltip_alpha)],
            [248, 250, 252, scale_alpha(255, anim.tooltip_alpha)],
        )
    } else {
        (
            [14, 19, 30, scale_alpha(198, op)],
            [255, 255, 255, scale_alpha(52, op)],
            [15, 23, 42, scale_alpha(235, anim.tooltip_alpha)],
            [248, 250, 252, scale_alpha(255, anim.tooltip_alpha)],
        )
    };

    buf.fill_rounded_rect(1.0, pill_y, width as f32 - 2.0, dock_h, 18.0, bg);
    buf.stroke_rounded_rect(1.0, pill_y, width as f32 - 2.0, dock_h, 18.0, 1.2, border);

    let bold = fonts.bold.as_ref().or(fonts.regular.as_ref());
    for (idx, item) in cfg.items.iter().enumerate() {
        let scale = anim
            .scales
            .get(idx)
            .copied()
            .unwrap_or(1.0)
            .clamp(1.0, 1.45);
        let bounce = anim
            .bounce_offsets
            .get(idx)
            .copied()
            .unwrap_or(0.0)
            .clamp(0.0, 18.0);
        let is_hov = anim.hovered_idx == Some(idx) && cfg.magnification;
        let draw_sz = ((icon_sz as f32) * scale).round().clamp(24.0, 92.0) as u32;
        let extra = draw_sz as f32 - icon_sz as f32;

        let cx = pad_x + (idx as f32 + 0.5) * slot_w;
        let ix = (cx - draw_sz as f32 * 0.5).round() as i32;
        let iy = if is_top {
            (pill_y + 10.0 + bounce).round() as i32
        } else {
            (pill_y + 10.0 - extra * 0.55 - bounce).round() as i32
        };

        if let Some((iw, ih, rgba)) =
            extract_file_icon_rgba(&item.target_path, item.custom_icon_path.as_deref(), draw_sz)
        {
            blit_rgba_rounded(&mut buf, ix, iy, draw_sz, draw_sz, iw, ih, &rgba, 10.0, 1.0);
        }

        // Subtle dock indicator dot
        let dot_y = if is_top {
            pill_y + 5.0
        } else {
            pill_y + dock_h - 5.0
        };
        fill_circle_px(
            &mut buf,
            cx,
            dot_y,
            if is_hov { 2.6 } else { 2.1 },
            if is_hov {
                [56, 189, 248, 255]
            } else {
                [226, 232, 240, 180]
            },
        );
    }

    if let Some(tidx) = anim.tooltip_idx {
        if anim.tooltip_alpha > 0.04 {
            if let Some(item) = cfg.items.get(tidx) {
                let cx = pad_x + (tidx as f32 + 0.5) * slot_w;
                let lbl: String = item.name.chars().take(18).collect();
                let lw = (lbl.len() as f32 * 6.8 + 16.0).max(52.0);
                let tx = (cx - lw * 0.5).clamp(2.0, width as f32 - lw - 2.0);
                let tip_y = if is_top { pill_y + dock_h + 6.0 } else { 4.0 };
                buf.fill_rounded_rect(tx, tip_y, lw, 20.0, 6.0, tip_bg);
                draw_text(&mut buf, bold, &lbl, tx + 8.0, tip_y + 2.5, 11.5, tip_fg);
            }
        }
    }

    buf
}

/// Renders the macOS Floating Glass Dock into a premultiplied BGRA `PixelBuffer`.
pub fn render_mac_dock(
    cfg: &MacDockConfig,
    fonts: &OverlayFonts,
    light_mode: bool,
    hovered_idx: Option<usize>,
) -> PixelBuffer {
    let n = cfg.items.len();
    let mut scales = vec![1.0f32; n];
    if let Some(h) = hovered_idx {
        if cfg.magnification {
            for (i, s) in scales.iter_mut().enumerate() {
                *s = match h.abs_diff(i) {
                    0 => 1.36,
                    1 => 1.18,
                    2 => 1.06,
                    _ => 1.0,
                };
            }
        }
    }
    let anim = DockAnimState {
        scales,
        bounce_offsets: vec![0.0; n],
        hovered_idx,
        tooltip_idx: hovered_idx,
        tooltip_alpha: if hovered_idx.is_some() { 1.0 } else { 0.0 },
    };
    render_mac_dock_animated(cfg, fonts, light_mode, &anim)
}

pub fn app_group_dimensions(cfg: &AppGroupWidgetConfig) -> (u32, u32) {
    let s = cfg.scale.clamp(0.5, 2.5);
    let cols = cfg.columns.clamp(2, 6);
    let count = cfg.items.len().max(1) as u32;
    let rows = count.div_ceil(cols).clamp(1, 5);
    let w = ((cols as f32 * 74.0 + 28.0) * s).round().max(160.0) as u32;
    let h = ((rows as f32 * 74.0 + 52.0) * s).round().max(110.0) as u32;
    (w, h)
}

/// Renders a Custom Desktop App Group Widget (Fences / macOS App Library folder)
/// with optional hover highlight and click-launch pulse animation.
pub fn render_app_group_buffer_animated(
    cfg: &AppGroupWidgetConfig,
    fonts: &OverlayFonts,
    preset: WidgetThemePreset,
    light_mode: bool,
    hovered_idx: Option<usize>,
    flash_idx: Option<(usize, f32)>,
) -> PixelBuffer {
    let s = cfg.scale.clamp(0.5, 2.5);
    let op = cfg.opacity.clamp(0.25, 1.0);
    let [ar, ag, ab] = parse_hex_rgb(&cfg.accent_hex);
    let (width, height) = app_group_dimensions(cfg);
    let mut buf = PixelBuffer::new(width, height);

    let (bg, border, title_col, text_col, tile_bg) = match (preset, light_mode) {
        (WidgetThemePreset::EditorialMinimal, false) => (
            [10, 14, 22, scale_alpha(56, op)],
            [ar, ag, ab, 0],
            [ar, ag, ab, scale_alpha(245, op)],
            [248, 250, 252, scale_alpha(250, op)],
            [255, 255, 255, scale_alpha(22, op)],
        ),
        (WidgetThemePreset::EditorialMinimal, true) => (
            [248, 250, 252, scale_alpha(92, op)],
            [ar, ag, ab, 0],
            [ar, ag, ab, scale_alpha(245, op)],
            [15, 23, 42, scale_alpha(250, op)],
            [15, 23, 42, scale_alpha(20, op)],
        ),
        (WidgetThemePreset::NeonHud, _) => (
            [6, 9, 16, scale_alpha(224, op)],
            [ar, ag, ab, scale_alpha(210, op)],
            [ar, ag, ab, scale_alpha(250, op)],
            [240, 249, 255, scale_alpha(250, op)],
            [ar, ag, ab, scale_alpha(28, op)],
        ),
        (WidgetThemePreset::TokyoNight, _) => (
            [26, 27, 38, scale_alpha(232, op)],
            [122, 162, 247, scale_alpha(120, op)],
            [187, 154, 247, scale_alpha(248, op)],
            [169, 177, 214, scale_alpha(252, op)],
            [30, 32, 46, scale_alpha(200, op)],
        ),
        (WidgetThemePreset::AxarvaVelvet, _) => (
            [18, 18, 18, scale_alpha(238, op)],
            [211, 93, 110, scale_alpha(135, op)],
            [211, 93, 110, scale_alpha(250, op)],
            [255, 213, 205, scale_alpha(252, op)],
            [78, 78, 78, scale_alpha(130, op)],
        ),
        (WidgetThemePreset::AdiPaper, _) => (
            [245, 238, 230, scale_alpha(246, op)],
            [22, 22, 22, scale_alpha(245, op)],
            [192, 67, 100, scale_alpha(250, op)],
            [21, 21, 21, scale_alpha(252, op)],
            [216, 206, 194, scale_alpha(200, op)],
        ),
        (WidgetThemePreset::DeskGlazePaper, false) => (
            [43, 37, 32, scale_alpha(234, op)],
            [241, 230, 214, scale_alpha(48, op)],
            [180, 85, 45, scale_alpha(250, op)],
            [241, 230, 214, scale_alpha(252, op)],
            [74, 63, 54, scale_alpha(190, op)],
        ),
        (WidgetThemePreset::DeskGlazePaper, true) => (
            [247, 240, 227, scale_alpha(244, op)],
            [74, 59, 42, scale_alpha(80, op)],
            [180, 85, 45, scale_alpha(250, op)],
            [74, 59, 42, scale_alpha(252, op)],
            [226, 216, 198, scale_alpha(210, op)],
        ),
        (WidgetThemePreset::FrostedGlass, true) => (
            [244, 247, 252, scale_alpha(216, op)],
            [ar, ag, ab, scale_alpha(120, op)],
            [ar, ag, ab, scale_alpha(235, op)],
            [15, 23, 42, scale_alpha(248, op)],
            [15, 23, 42, scale_alpha(20, op)],
        ),
        (WidgetThemePreset::FrostedGlass, false) => (
            [11, 16, 28, scale_alpha(208, op)],
            [ar, ag, ab, scale_alpha(96, op)],
            [ar, ag, ab, scale_alpha(235, op)],
            [248, 250, 252, scale_alpha(250, op)],
            [255, 255, 255, scale_alpha(22, op)],
        ),
    };

    buf.fill_rounded_rect(
        1.0,
        1.0,
        width as f32 - 2.0,
        height as f32 - 2.0,
        16.0 * s,
        bg,
    );
    if border[3] > 0 {
        buf.stroke_rounded_rect(
            1.0,
            1.0,
            width as f32 - 2.0,
            height as f32 - 2.0,
            16.0 * s,
            1.2 * s,
            border,
        );
    }

    let regular = fonts.regular.as_ref();
    let bold = fonts.bold.as_ref().or(regular);
    let pad = 14.0 * s;
    draw_text(
        &mut buf,
        bold,
        &cfg.title.to_uppercase(),
        pad,
        pad * 0.85,
        11.5 * s,
        title_col,
    );

    if cfg.items.is_empty() {
        draw_text(
            &mut buf,
            regular,
            "Add apps in Widgets tab",
            pad,
            pad + 26.0 * s,
            12.0 * s,
            text_col,
        );
        return buf;
    }

    let cols = cfg.columns.clamp(2, 6);
    let cell_w = 74.0 * s;
    let cell_h = 74.0 * s;
    let icon_sz = (40.0 * s).round().clamp(24.0, 72.0) as u32;
    let top_y = 38.0 * s;

    for (idx, item) in cfg.items.iter().take((cols * 5) as usize).enumerate() {
        let col = (idx as u32) % cols;
        let row = (idx as u32) / cols;
        let cx = pad + col as f32 * cell_w;
        let cy = top_y + row as f32 * cell_h;

        let is_hov = hovered_idx == Some(idx);
        let flash_amp = flash_idx
            .filter(|(fi, _)| *fi == idx)
            .map(|(_, a)| a.clamp(0.0, 1.0))
            .unwrap_or(0.0);
        let cur_tile_bg = if flash_amp > 0.01 {
            [
                ar,
                ag,
                ab,
                scale_alpha((44.0 + 70.0 * flash_amp).round() as u8, op),
            ]
        } else if is_hov {
            [ar, ag, ab, scale_alpha(48, op)]
        } else {
            tile_bg
        };

        buf.fill_rounded_rect(
            cx + 3.0 * s,
            cy,
            cell_w - 6.0 * s,
            cell_h - 6.0 * s,
            10.0 * s,
            cur_tile_bg,
        );
        if is_hov || flash_amp > 0.01 {
            buf.stroke_rounded_rect(
                cx + 3.0 * s,
                cy,
                cell_w - 6.0 * s,
                cell_h - 6.0 * s,
                10.0 * s,
                1.2 * s,
                [ar, ag, ab, scale_alpha(180, op)],
            );
        }
        let draw_icon_sz = if is_hov {
            (icon_sz + 4).min(76)
        } else {
            icon_sz
        };
        let ix = (cx + (cell_w - draw_icon_sz as f32) * 0.5).round() as i32;
        let iy = (cy + 6.0 * s - if is_hov { 2.0 * s } else { 0.0 }).round() as i32;
        if let Some((iw, ih, rgba)) = extract_file_icon_rgba(
            &item.target_path,
            item.custom_icon_path.as_deref(),
            draw_icon_sz,
        ) {
            blit_rgba_rounded(
                &mut buf,
                ix,
                iy,
                draw_icon_sz,
                draw_icon_sz,
                iw,
                ih,
                &rgba,
                8.0 * s,
                op,
            );
        }
        let short: String = item.name.chars().take(10).collect();
        draw_text(
            &mut buf,
            regular,
            &short,
            cx + 8.0 * s,
            cy + 6.0 * s + icon_sz as f32 + 4.0 * s,
            10.5 * s,
            text_col,
        );
    }

    if !cfg.locked {
        let grip_col = [text_col[0], text_col[1], text_col[2], scale_alpha(140, op)];
        for offset in [4.0 * s, 9.0 * s] {
            let len = (offset + 4.0 * s).round() as i32;
            for step in 0..=len {
                let gx = (width as f32 - 4.0 * s - step as f32).round() as i32;
                let gy = (height as f32 - 4.0 * s - (len - step) as f32).round() as i32;
                buf.blend_pixel(gx, gy, grip_col[0], grip_col[1], grip_col[2], grip_col[3]);
            }
        }
    }

    buf
}

/// Renders a Custom Desktop App Group Widget (Fences / macOS App Library folder).
pub fn render_app_group_buffer(
    cfg: &AppGroupWidgetConfig,
    fonts: &OverlayFonts,
    preset: WidgetThemePreset,
    light_mode: bool,
) -> PixelBuffer {
    render_app_group_buffer_animated(cfg, fonts, preset, light_mode, None, None)
}

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::widget_overlay::platform::present_layered_buffer;
    use std::ffi::c_void;
    use std::sync::Once;
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
        GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, LoadCursorW, PeekMessageW,
        RegisterClassExW, SendMessageW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
        TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, GWL_EXSTYLE, HTCAPTION,
        HWND_BOTTOM, HWND_TOPMOST, IDC_ARROW, MSG, PM_REMOVE, SM_CXSCREEN, SM_CYSCREEN,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, WM_EXITSIZEMOVE,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_NCLBUTTONDOWN,
        WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
        WS_POPUP,
    };
    const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

    static REGISTER_SHELL: Once = Once::new();
    const SHELL_CLASS: windows::core::PCWSTR = w!("RustWallpaperShellOverlay");

    enum ShellWindowKind {
        Dock,
        TopBar,
        AppGroup(String),
    }

    struct ShellUserData {
        kind: ShellWindowKind,
        locked: bool,
        scale: f32,
        base_w: f32,
        base_h: f32,
        columns: u32,
        icon_size: u32,
        snap_to_grid: bool,
        grid_size: i32,
        resizing: bool,
        resize_start_x: i32,
        resize_start_y: i32,
        resize_start_scale: f32,
        targets: Vec<String>,
        hovered_dock_idx: Option<usize>,
        clicked_dock_idx: Option<usize>,
        dock_hover_dirty: bool,
        hovered_group_idx: Option<usize>,
        clicked_group_idx: Option<usize>,
        group_hover_dirty: bool,
        tracking_leave: bool,
        moved_groups: Arc<Mutex<Vec<(String, i32, i32)>>>,
        resized_groups: Arc<Mutex<Vec<(String, f32)>>>,
        actions: Arc<Mutex<Vec<ShellAction>>>,
    }

    struct ShellWin {
        hwnd: HWND,
        user_data_ptr: *mut ShellUserData,
        last_x: i32,
        last_y: i32,
    }

    pub struct DesktopShellManager {
        dock: Option<ShellWin>,
        top_bar: Option<ShellWin>,
        groups: HashMap<String, ShellWin>,
        moved_groups: Arc<Mutex<Vec<(String, i32, i32)>>>,
        resized_groups: Arc<Mutex<Vec<(String, f32)>>>,
        actions: Arc<Mutex<Vec<ShellAction>>>,
        fonts: OverlayFonts,
        taskbar_hidden_by_us: bool,
        restore_taskbar_on_exit: bool,
        dock_scales: Vec<f32>,
        dock_bounce_t: Vec<f32>,
        dock_tooltip_alpha: f32,
        dock_tooltip_idx: Option<usize>,
        dock_slide: f32,
        top_bar_slide: f32,
        /// Active AppBar work-area reservation for the top menu bar, if any.
        top_bar_appbar: Option<crate::app_bar::AppBarGuard>,
        /// Height the AppBar was registered with, so we can re-register on resize.
        top_bar_appbar_height: u32,
        group_flash: HashMap<String, (usize, f32)>,
        last_anim_instant: std::time::Instant,
        animating: bool,
    }

    impl Default for DesktopShellManager {
        fn default() -> Self {
            Self::new()
        }
    }

    impl DesktopShellManager {
        pub fn new() -> Self {
            register_shell_class();
            Self {
                dock: None,
                top_bar: None,
                groups: HashMap::new(),
                moved_groups: Arc::new(Mutex::new(Vec::new())),
                resized_groups: Arc::new(Mutex::new(Vec::new())),
                actions: Arc::new(Mutex::new(Vec::new())),
                fonts: OverlayFonts::load_system(),
                taskbar_hidden_by_us: false,
                restore_taskbar_on_exit: true,
                dock_scales: Vec::new(),
                dock_bounce_t: Vec::new(),
                dock_tooltip_alpha: 0.0,
                dock_tooltip_idx: None,
                dock_slide: 1.0,
                top_bar_slide: 1.0,
                top_bar_appbar: None,
                top_bar_appbar_height: 0,
                group_flash: HashMap::new(),
                last_anim_instant: std::time::Instant::now(),
                animating: false,
            }
        }

        pub fn pump_messages(&mut self) {
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }

        pub fn take_moved_groups(&mut self) -> Vec<(String, i32, i32)> {
            let mut out = Vec::new();
            if let Ok(mut q) = self.moved_groups.lock() {
                out.append(&mut *q);
            }
            for (id, x, y) in &out {
                if let Some(win) = self.groups.get_mut(id) {
                    win.last_x = *x;
                    win.last_y = *y;
                }
            }
            out
        }

        pub fn take_resized_groups(&mut self) -> Vec<(String, f32)> {
            if let Ok(mut q) = self.resized_groups.lock() {
                return std::mem::take(&mut *q);
            }
            Vec::new()
        }

        pub fn poll_shell_actions(&mut self) -> Vec<ShellAction> {
            if let Ok(mut q) = self.actions.lock() {
                return std::mem::take(&mut *q);
            }
            Vec::new()
        }

        pub fn is_animating(&self) -> bool {
            self.animating
        }

        fn dock_target_xy(
            settings: &WidgetOverlaySettings,
            screen_w: i32,
            screen_h: i32,
            buf_w: u32,
            buf_h: u32,
            slide: f32,
        ) -> (i32, i32) {
            let dx = ((screen_w - buf_w as i32) / 2).max(0);
            let eased = ease_out_cubic(slide);
            let dy = if settings.mac_dock.position == MacDockPosition::Top {
                let base_y = if settings.mac_top_bar.enabled {
                    settings.mac_top_bar.height.clamp(24, 40) as i32 + 4
                } else {
                    6
                };
                let slide_y = ((1.0 - eased) * -(buf_h as f32 + base_y as f32)).round() as i32;
                base_y + slide_y
            } else {
                let base_y = (screen_h - buf_h as i32 - 8).max(0);
                let slide_y = ((1.0 - eased) * (buf_h as f32 + 12.0)).round() as i32;
                base_y + slide_y
            };
            (dx, dy)
        }

        fn build_dock_anim_state(
            scales: &[f32],
            bounce_t: &[f32],
            tooltip_idx: Option<usize>,
            tooltip_alpha: f32,
            hovered: Option<usize>,
        ) -> DockAnimState {
            let bounce_offsets = bounce_t
                .iter()
                .map(|&t| t * ((1.0 - t) * std::f32::consts::PI * 2.0).sin().abs() * 14.0)
                .collect();
            DockAnimState {
                scales: scales.to_vec(),
                bounce_offsets,
                hovered_idx: hovered,
                tooltip_idx,
                tooltip_alpha,
            }
        }

        pub fn tick_animations(
            &mut self,
            settings: &WidgetOverlaySettings,
            stats: &SystemStats,
        ) -> bool {
            let now = std::time::Instant::now();
            let dt = now
                .saturating_duration_since(self.last_anim_instant)
                .as_secs_f32()
                .clamp(0.001, 0.08);
            self.last_anim_instant = now;

            let mut any_moving = false;
            let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800);
            let screen_h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(600);

            // 1. Top Bar slide-in animation
            if settings.mac_top_bar.enabled {
                if let Some(win) = self.top_bar.as_ref() {
                    if self.top_bar_slide < 1.0 {
                        self.top_bar_slide = (self.top_bar_slide + dt * 3.8).min(1.0);
                        let buf = render_mac_top_bar(
                            &settings.mac_top_bar,
                            stats,
                            &self.fonts,
                            screen_w as u32,
                            settings.light_mode,
                        );
                        let slide_y = ((1.0 - ease_out_cubic(self.top_bar_slide))
                            * -(buf.height as f32))
                            .round() as i32;
                        present_layered_buffer(win.hwnd, 0, slide_y, &buf);
                        if self.top_bar_slide < 1.0 {
                            any_moving = true;
                        }
                    }
                }
            }

            // 2. Dock spring wave, bounce, tooltip fade, & slide-in
            if settings.mac_dock.enabled {
                if let Some(win) = self.dock.as_mut() {
                    let n = settings.mac_dock.items.len();
                    if self.dock_scales.len() != n {
                        self.dock_scales.resize(n, 1.0);
                    }
                    if self.dock_bounce_t.len() != n {
                        self.dock_bounce_t.resize(n, 0.0);
                    }

                    let (hovered, clicked) = unsafe {
                        if win.user_data_ptr.is_null() {
                            (None, None)
                        } else {
                            (*win.user_data_ptr).dock_hover_dirty = false;
                            let h = (*win.user_data_ptr).hovered_dock_idx;
                            let c = (*win.user_data_ptr).clicked_dock_idx.take();
                            (h, c)
                        }
                    };
                    if let Some(ci) = clicked {
                        if let Some(slot) = self.dock_bounce_t.get_mut(ci) {
                            *slot = 1.0;
                        }
                    }

                    let mut dock_dirty = false;
                    if self.dock_slide < 1.0 {
                        self.dock_slide = (self.dock_slide + dt * 3.8).min(1.0);
                        dock_dirty = true;
                        if self.dock_slide < 1.0 {
                            any_moving = true;
                        }
                    }

                    let smooth = 1.0 - (-dt * 18.0).exp();
                    for i in 0..n {
                        let target = if let Some(h) = hovered {
                            if settings.mac_dock.magnification {
                                match h.abs_diff(i) {
                                    0 => 1.36,
                                    1 => 1.18,
                                    2 => 1.06,
                                    _ => 1.0,
                                }
                            } else {
                                1.0
                            }
                        } else {
                            1.0
                        };
                        let cur = &mut self.dock_scales[i];
                        if (*cur - target).abs() > 0.004 {
                            *cur += (target - *cur) * smooth;
                            if (*cur - target).abs() <= 0.004 {
                                *cur = target;
                            } else {
                                any_moving = true;
                            }
                            dock_dirty = true;
                        } else if (*cur - target).abs() > 0.0 {
                            *cur = target;
                            dock_dirty = true;
                        }

                        let bt = &mut self.dock_bounce_t[i];
                        if *bt > 0.0 {
                            *bt = (*bt - dt * 1.6).max(0.0);
                            dock_dirty = true;
                            if *bt > 0.0 {
                                any_moving = true;
                            }
                        }
                    }

                    if let Some(h) = hovered {
                        self.dock_tooltip_idx = Some(h);
                        if self.dock_tooltip_alpha < 1.0 {
                            self.dock_tooltip_alpha = (self.dock_tooltip_alpha + dt * 7.0).min(1.0);
                            dock_dirty = true;
                            if self.dock_tooltip_alpha < 1.0 {
                                any_moving = true;
                            }
                        }
                    } else if self.dock_tooltip_alpha > 0.0 {
                        self.dock_tooltip_alpha = (self.dock_tooltip_alpha - dt * 7.0).max(0.0);
                        dock_dirty = true;
                        if self.dock_tooltip_alpha <= 0.0 {
                            self.dock_tooltip_idx = None;
                        } else {
                            any_moving = true;
                        }
                    }

                    if dock_dirty {
                        let anim = Self::build_dock_anim_state(
                            &self.dock_scales,
                            &self.dock_bounce_t,
                            self.dock_tooltip_idx,
                            self.dock_tooltip_alpha,
                            hovered,
                        );
                        let buf = render_mac_dock_animated(
                            &settings.mac_dock,
                            &self.fonts,
                            settings.light_mode,
                            &anim,
                        );
                        let (dx, dy) = Self::dock_target_xy(
                            settings,
                            screen_w,
                            screen_h,
                            buf.width,
                            buf.height,
                            self.dock_slide,
                        );
                        win.last_x = dx;
                        win.last_y = dy;
                        present_layered_buffer(win.hwnd, dx, dy, &buf);
                    }
                }
            }

            // 3. App Group hover + click flash animation
            for grp in &settings.app_groups {
                if !grp.enabled {
                    continue;
                }
                let Some(win) = self.groups.get_mut(&grp.id) else {
                    continue;
                };
                let (hover_dirty, hovered, clicked) = unsafe {
                    if win.user_data_ptr.is_null() {
                        (false, None, None)
                    } else {
                        let hd = (*win.user_data_ptr).group_hover_dirty;
                        (*win.user_data_ptr).group_hover_dirty = false;
                        let h = (*win.user_data_ptr).hovered_group_idx;
                        let c = (*win.user_data_ptr).clicked_group_idx.take();
                        (hd, h, c)
                    }
                };
                if let Some(ci) = clicked {
                    self.group_flash.insert(grp.id.clone(), (ci, 1.0));
                }
                let mut flash_dirty = false;
                let mut active_flash = None;
                if let Some((fi, amp)) = self.group_flash.get_mut(&grp.id) {
                    *amp = (*amp - dt * 3.2).max(0.0);
                    flash_dirty = true;
                    if *amp > 0.0 {
                        active_flash = Some((*fi, *amp));
                        any_moving = true;
                    }
                }
                if active_flash.is_none() && flash_dirty {
                    self.group_flash.remove(&grp.id);
                }
                if hover_dirty || flash_dirty {
                    let buf = render_app_group_buffer_animated(
                        grp,
                        &self.fonts,
                        settings.theme_preset,
                        settings.light_mode,
                        hovered,
                        active_flash,
                    );
                    present_layered_buffer(win.hwnd, grp.x, grp.y, &buf);
                }
            }

            self.animating = any_moving;
            any_moving
        }

        pub fn sync(
            &mut self,
            settings: &WidgetOverlaySettings,
            stats: &SystemStats,
            fullscreen_active: bool,
        ) {
            self.restore_taskbar_on_exit = settings.mac_dock.restore_taskbar_on_exit;
            let want_hide_taskbar =
                settings.mac_dock.enabled && settings.mac_dock.hide_windows_taskbar;
            if want_hide_taskbar && !self.taskbar_hidden_by_us {
                set_windows_taskbar_hidden(true);
                self.taskbar_hidden_by_us = true;
            } else if !want_hide_taskbar && self.taskbar_hidden_by_us {
                set_windows_taskbar_hidden(false);
                self.taskbar_hidden_by_us = false;
            }

            let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800) as u32;
            let screen_h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(600) as u32;

            // 1. macOS Top Menu Bar
            if settings.mac_top_bar.enabled && !fullscreen_active {
                if self.top_bar.is_none() {
                    self.top_bar_slide = 0.0;
                    self.animating = true;
                    self.top_bar = create_shell_win(
                        ShellWindowKind::TopBar,
                        0,
                        0,
                        false,
                        1.0,
                        0,
                        0,
                        false,
                        16,
                        Vec::new(),
                        Arc::clone(&self.moved_groups),
                        Arc::clone(&self.resized_groups),
                        Arc::clone(&self.actions),
                    );
                }
                if let Some(win) = self.top_bar.as_ref() {
                    let buf = render_mac_top_bar(
                        &settings.mac_top_bar,
                        stats,
                        &self.fonts,
                        screen_w,
                        settings.light_mode,
                    );
                    let slide_y = ((1.0 - ease_out_cubic(self.top_bar_slide))
                        * -(buf.height as f32))
                        .round() as i32;
                    present_layered_buffer(win.hwnd, 0, slide_y, &buf);
                    unsafe {
                        let _ = ShowWindow(win.hwnd, SW_SHOWNOACTIVATE);
                        let _ = SetWindowPos(
                            win.hwnd,
                            HWND_TOPMOST,
                            0,
                            slide_y,
                            0,
                            0,
                            SWP_NOACTIVATE | SWP_NOSIZE,
                        );
                    }

                    // Reserve real work-area space for the top bar so maximized windows
                    // stop underneath it. Re-register whenever the bar height changes.
                    let want_reserve = settings.mac_top_bar.reserve_work_area;
                    let bar_h = buf.height.max(1);
                    if want_reserve {
                        if self.top_bar_appbar.is_none() || self.top_bar_appbar_height != bar_h {
                            self.top_bar_appbar = None; // drop old reservation first
                            let rect = crate::app_bar::AppBarRect {
                                x: 0,
                                y: 0,
                                width: screen_w as i32,
                                height: bar_h as i32,
                            };
                            match crate::app_bar::AppBarGuard::register(
                                win.hwnd.0 as isize,
                                rect,
                                crate::app_bar::AppBarEdge::Top,
                            ) {
                                Ok(guard) => {
                                    self.top_bar_appbar = Some(guard);
                                    self.top_bar_appbar_height = bar_h;
                                }
                                Err(_) => {
                                    self.top_bar_appbar_height = 0;
                                }
                            }
                        }
                    } else if self.top_bar_appbar.take().is_some() {
                        self.top_bar_appbar_height = 0;
                    }
                }
            } else {
                // Release the AppBar reservation before destroying the window.
                self.top_bar_appbar = None;
                self.top_bar_appbar_height = 0;
                if let Some(win) = self.top_bar.take() {
                    self.top_bar_slide = 0.0;
                    unsafe {
                        let _ = DestroyWindow(win.hwnd);
                    }
                }
            }

            // 2. macOS Glass Dock
            if settings.mac_dock.enabled && !fullscreen_active {
                let targets: Vec<String> = settings
                    .mac_dock
                    .items
                    .iter()
                    .map(|i| i.target_path.clone())
                    .collect();
                let n = targets.len();
                if self.dock_scales.len() != n {
                    self.dock_scales.resize(n, 1.0);
                }
                if self.dock_bounce_t.len() != n {
                    self.dock_bounce_t.resize(n, 0.0);
                }
                if self.dock.is_none() {
                    self.dock_slide = 0.0;
                    self.animating = true;
                    self.dock = create_shell_win(
                        ShellWindowKind::Dock,
                        0,
                        0,
                        false,
                        1.0,
                        0,
                        settings.mac_dock.icon_size,
                        false,
                        16,
                        targets.clone(),
                        Arc::clone(&self.moved_groups),
                        Arc::clone(&self.resized_groups),
                        Arc::clone(&self.actions),
                    );
                }
                if let Some(win) = self.dock.as_mut() {
                    let hovered = unsafe {
                        if !win.user_data_ptr.is_null() {
                            (*win.user_data_ptr).targets = targets;
                            (*win.user_data_ptr).icon_size = settings.mac_dock.icon_size;
                            (*win.user_data_ptr).dock_hover_dirty = false;
                            (*win.user_data_ptr).hovered_dock_idx
                        } else {
                            None
                        }
                    };
                    let anim = Self::build_dock_anim_state(
                        &self.dock_scales,
                        &self.dock_bounce_t,
                        self.dock_tooltip_idx,
                        self.dock_tooltip_alpha,
                        hovered,
                    );
                    let buf = render_mac_dock_animated(
                        &settings.mac_dock,
                        &self.fonts,
                        settings.light_mode,
                        &anim,
                    );
                    let (dx, dy) = Self::dock_target_xy(
                        settings,
                        screen_w as i32,
                        screen_h as i32,
                        buf.width,
                        buf.height,
                        self.dock_slide,
                    );
                    win.last_x = dx;
                    win.last_y = dy;
                    present_layered_buffer(win.hwnd, dx, dy, &buf);
                    unsafe {
                        let _ = ShowWindow(win.hwnd, SW_SHOWNOACTIVATE);
                        let _ = SetWindowPos(
                            win.hwnd,
                            HWND_TOPMOST,
                            dx,
                            dy,
                            0,
                            0,
                            SWP_NOACTIVATE | SWP_NOSIZE,
                        );
                    }
                }
            } else if let Some(win) = self.dock.take() {
                self.dock_slide = 0.0;
                unsafe {
                    let _ = DestroyWindow(win.hwnd);
                }
            }

            // 3. App Group Desktop Widgets
            let mut active_ids = Vec::new();
            for grp in &settings.app_groups {
                if !grp.enabled {
                    continue;
                }
                active_ids.push(grp.id.clone());
                let targets: Vec<String> =
                    grp.items.iter().map(|i| i.target_path.clone()).collect();
                if !self.groups.contains_key(&grp.id) {
                    if let Some(win) = create_shell_win(
                        ShellWindowKind::AppGroup(grp.id.clone()),
                        grp.x,
                        grp.y,
                        grp.locked,
                        grp.scale,
                        grp.columns,
                        0,
                        settings.snap_to_grid,
                        settings.grid_size,
                        targets.clone(),
                        Arc::clone(&self.moved_groups),
                        Arc::clone(&self.resized_groups),
                        Arc::clone(&self.actions),
                    ) {
                        self.groups.insert(grp.id.clone(), win);
                    }
                }
                if let Some(win) = self.groups.get_mut(&grp.id) {
                    let cols = grp.columns.clamp(2, 6);
                    let count = grp.items.len().max(1) as u32;
                    let rows = count.div_ceil(cols).clamp(1, 5);
                    let base_w = (cols as f32 * 74.0 + 28.0).max(160.0);
                    let base_h = (rows as f32 * 74.0 + 52.0).max(110.0);
                    let hovered_grp = unsafe {
                        if !win.user_data_ptr.is_null() {
                            (*win.user_data_ptr).scale = grp.scale;
                            (*win.user_data_ptr).base_w = base_w;
                            (*win.user_data_ptr).base_h = base_h;
                            (*win.user_data_ptr).columns = grp.columns;
                            (*win.user_data_ptr).snap_to_grid = settings.snap_to_grid;
                            (*win.user_data_ptr).grid_size = settings.grid_size.max(4);
                            (*win.user_data_ptr).targets = targets;
                            if (*win.user_data_ptr).locked != grp.locked {
                                (*win.user_data_ptr).locked = grp.locked;
                                let cur = GetWindowLongPtrW(win.hwnd, GWL_EXSTYLE);
                                let bit = WS_EX_TRANSPARENT.0 as isize;
                                let next = if grp.locked { cur | bit } else { cur & !bit };
                                SetWindowLongPtrW(win.hwnd, GWL_EXSTYLE, next);
                            }
                            (*win.user_data_ptr).hovered_group_idx
                        } else {
                            None
                        }
                    };
                    let flash = self.group_flash.get(&grp.id).copied();
                    let buf = render_app_group_buffer_animated(
                        grp,
                        &self.fonts,
                        settings.theme_preset,
                        settings.light_mode,
                        hovered_grp,
                        flash,
                    );
                    present_layered_buffer(win.hwnd, grp.x, grp.y, &buf);
                    unsafe {
                        let _ = ShowWindow(win.hwnd, SW_SHOWNOACTIVATE);
                        let _ = SetWindowPos(
                            win.hwnd,
                            HWND_BOTTOM,
                            grp.x,
                            grp.y,
                            0,
                            0,
                            SWP_NOACTIVATE | SWP_NOSIZE,
                        );
                    }
                }
            }
            let stale: Vec<String> = self
                .groups
                .keys()
                .filter(|id| !active_ids.contains(id))
                .cloned()
                .collect();
            for id in stale {
                if let Some(win) = self.groups.remove(&id) {
                    unsafe {
                        let _ = ShowWindow(win.hwnd, SW_HIDE);
                        let _ = DestroyWindow(win.hwnd);
                    }
                }
            }
        }

        pub fn destroy_all(&mut self) {
            self.top_bar_appbar = None;
            self.top_bar_appbar_height = 0;
            if let Some(win) = self.top_bar.take() {
                unsafe {
                    let _ = DestroyWindow(win.hwnd);
                }
            }
            if let Some(win) = self.dock.take() {
                unsafe {
                    let _ = DestroyWindow(win.hwnd);
                }
            }
            for (_, win) in self.groups.drain() {
                unsafe {
                    let _ = DestroyWindow(win.hwnd);
                }
            }
            if self.restore_taskbar_on_exit || self.taskbar_hidden_by_us {
                set_windows_taskbar_hidden(false);
                self.taskbar_hidden_by_us = false;
            }
        }
    }

    impl Drop for DesktopShellManager {
        fn drop(&mut self) {
            self.destroy_all();
        }
    }

    fn register_shell_class() {
        REGISTER_SHELL.call_once(|| unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(shell_wnd_proc),
                hInstance: hinst.into(),
                hCursor: cursor,
                lpszClassName: SHELL_CLASS,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn create_shell_win(
        kind: ShellWindowKind,
        x: i32,
        y: i32,
        locked: bool,
        scale: f32,
        columns: u32,
        icon_size: u32,
        snap_to_grid: bool,
        grid_size: i32,
        targets: Vec<String>,
        moved_groups: Arc<Mutex<Vec<(String, i32, i32)>>>,
        resized_groups: Arc<Mutex<Vec<(String, f32)>>>,
        actions: Arc<Mutex<Vec<ShellAction>>>,
    ) -> Option<ShellWin> {
        unsafe {
            let hinst = GetModuleHandleW(None).ok()?;
            let mut ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            if locked {
                ex |= WS_EX_TRANSPARENT;
            }
            let c = columns.clamp(2, 6);
            let count = targets.len().max(1) as u32;
            let rows = count.div_ceil(c).clamp(1, 5);
            let ud = Box::new(ShellUserData {
                kind,
                locked,
                scale,
                base_w: (c as f32 * 74.0 + 28.0).max(160.0),
                base_h: (rows as f32 * 74.0 + 52.0).max(110.0),
                columns,
                icon_size,
                snap_to_grid,
                grid_size: grid_size.max(4),
                resizing: false,
                resize_start_x: 0,
                resize_start_y: 0,
                resize_start_scale: scale,
                targets,
                hovered_dock_idx: None,
                clicked_dock_idx: None,
                dock_hover_dirty: false,
                hovered_group_idx: None,
                clicked_group_idx: None,
                group_hover_dirty: false,
                tracking_leave: false,
                moved_groups,
                resized_groups,
                actions,
            });
            let ud_ptr = Box::into_raw(ud);
            let hwnd = CreateWindowExW(
                ex,
                SHELL_CLASS,
                w!("RustWallpaper Shell"),
                WS_POPUP,
                x,
                y,
                200,
                60,
                None,
                None,
                hinst,
                Some(ud_ptr as *const c_void),
            )
            .ok()?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ud_ptr as isize);
            Some(ShellWin {
                hwnd,
                user_data_ptr: ud_ptr,
                last_x: x,
                last_y: y,
            })
        }
    }

    unsafe extern "system" fn shell_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ShellUserData;
        match msg {
            WM_MOUSEMOVE => {
                if !ptr.is_null() {
                    let lx = (lparam.0 & 0xFFFF) as i16 as f32;
                    let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    match &(*ptr).kind {
                        ShellWindowKind::Dock => {
                            if !(*ptr).tracking_leave {
                                let mut tme = TRACKMOUSEEVENT {
                                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                                    dwFlags: TME_LEAVE,
                                    hwndTrack: hwnd,
                                    dwHoverTime: 0,
                                };
                                let _ = TrackMouseEvent(&mut tme);
                                (*ptr).tracking_leave = true;
                            }
                            let slot_w = (*ptr).icon_size.clamp(32, 68) as f32 + 16.0;
                            let idx = ((lx - 16.0) / slot_w).floor() as isize;
                            let next = if idx >= 0 && (idx as usize) < (*ptr).targets.len() {
                                Some(idx as usize)
                            } else {
                                None
                            };
                            if (*ptr).hovered_dock_idx != next {
                                (*ptr).hovered_dock_idx = next;
                                (*ptr).dock_hover_dirty = true;
                            }
                        }
                        ShellWindowKind::AppGroup(id) => {
                            if !(*ptr).locked {
                                if (*ptr).resizing {
                                    let mut pt = POINT::default();
                                    if GetCursorPos(&mut pt).is_ok() {
                                        let dx = (pt.x - (*ptr).resize_start_x) as f32;
                                        let dy = (pt.y - (*ptr).resize_start_y) as f32;
                                        let delta_scale = ((dx / (*ptr).base_w.max(120.0))
                                            + (dy / (*ptr).base_h.max(90.0)))
                                            * 0.5;
                                        let next = ((((*ptr).resize_start_scale + delta_scale)
                                            * 20.0)
                                            .round()
                                            / 20.0)
                                            .clamp(0.5, 2.5);
                                        if (next - (*ptr).scale).abs() >= 0.02 {
                                            (*ptr).scale = next;
                                            if let Ok(mut q) = (*ptr).resized_groups.lock() {
                                                q.push((id.clone(), next));
                                            }
                                        }
                                    }
                                    return LRESULT(0);
                                }
                                if !(*ptr).tracking_leave {
                                    let mut tme = TRACKMOUSEEVENT {
                                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                                        dwFlags: TME_LEAVE,
                                        hwndTrack: hwnd,
                                        dwHoverTime: 0,
                                    };
                                    let _ = TrackMouseEvent(&mut tme);
                                    (*ptr).tracking_leave = true;
                                }
                                let s = (*ptr).scale.clamp(0.5, 2.5);
                                let sx = lx / s;
                                let sy = ly / s;
                                let next = if sy >= 38.0 && sx >= 14.0 {
                                    let cols = (*ptr).columns.clamp(2, 6) as usize;
                                    let col = ((sx - 14.0) / 74.0).floor() as usize;
                                    let row = ((sy - 38.0) / 74.0).floor() as usize;
                                    let idx = row * cols + col;
                                    if col < cols && idx < (*ptr).targets.len() {
                                        Some(idx)
                                    } else {
                                        None
                                    }
                                } else {
                                    None
                                };
                                if (*ptr).hovered_group_idx != next {
                                    (*ptr).hovered_group_idx = next;
                                    (*ptr).group_hover_dirty = true;
                                }
                            }
                        }
                        ShellWindowKind::TopBar => {}
                    }
                }
            }
            WM_MOUSELEAVE_MSG => {
                if !ptr.is_null() {
                    (*ptr).tracking_leave = false;
                    match &(*ptr).kind {
                        ShellWindowKind::Dock => {
                            if (*ptr).hovered_dock_idx.is_some() {
                                (*ptr).hovered_dock_idx = None;
                                (*ptr).dock_hover_dirty = true;
                            }
                        }
                        ShellWindowKind::AppGroup(_) => {
                            if (*ptr).hovered_group_idx.is_some() {
                                (*ptr).hovered_group_idx = None;
                                (*ptr).group_hover_dirty = true;
                            }
                        }
                        ShellWindowKind::TopBar => {}
                    }
                }
            }
            WM_LBUTTONDOWN => {
                if !ptr.is_null() {
                    let lx = (lparam.0 & 0xFFFF) as i16 as f32;
                    let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    match &(*ptr).kind {
                        ShellWindowKind::Dock => {
                            let slot_w = (*ptr).icon_size.clamp(32, 68) as f32 + 16.0;
                            let idx = ((lx - 16.0) / slot_w).floor() as isize;
                            if idx >= 0 {
                                // avoids an implicit raw-pointer autoref
                                #[allow(unknown_lints, clippy::unnecessary_as_slice)]
                                if let Some(target) = (*ptr).targets.as_slice().get(idx as usize) {
                                    (*ptr).clicked_dock_idx = Some(idx as usize);
                                    if let Ok(mut q) = (*ptr).actions.lock() {
                                        q.push(ShellAction::Launch(target.clone()));
                                    }
                                }
                            }
                            return LRESULT(0);
                        }
                        ShellWindowKind::TopBar => {
                            if (30.0..=126.0).contains(&lx) {
                                if let Ok(mut q) = (*ptr).actions.lock() {
                                    q.push(ShellAction::ShowMainWindow);
                                }
                            } else if (134.0..=188.0).contains(&lx) {
                                if let Ok(mut q) = (*ptr).actions.lock() {
                                    q.push(ShellAction::ToggleDesktopIcons);
                                }
                            }
                            return LRESULT(0);
                        }
                        ShellWindowKind::AppGroup(_) => {
                            if !(*ptr).locked {
                                let s = (*ptr).scale.clamp(0.5, 2.5);
                                let sx = lx / s;
                                let sy = ly / s;
                                if sx >= (*ptr).base_w - 22.0 && sy >= (*ptr).base_h - 22.0 {
                                    let mut pt = POINT::default();
                                    let _ = GetCursorPos(&mut pt);
                                    (*ptr).resizing = true;
                                    (*ptr).resize_start_x = pt.x;
                                    (*ptr).resize_start_y = pt.y;
                                    (*ptr).resize_start_scale = s;
                                    let _ = SetCapture(hwnd);
                                    return LRESULT(0);
                                }
                                if sy >= 38.0 && sx >= 14.0 {
                                    let cols = (*ptr).columns.clamp(2, 6) as usize;
                                    let col = ((sx - 14.0) / 74.0).floor() as usize;
                                    let row = ((sy - 38.0) / 74.0).floor() as usize;
                                    if col < cols {
                                        let idx = row * cols + col;
                                        // avoids an implicit raw-pointer autoref
                                        #[allow(unknown_lints, clippy::unnecessary_as_slice)]
                                        if let Some(target) = (*ptr).targets.as_slice().get(idx) {
                                            (*ptr).clicked_group_idx = Some(idx);
                                            if let Ok(mut q) = (*ptr).actions.lock() {
                                                q.push(ShellAction::Launch(target.clone()));
                                            }
                                            return LRESULT(0);
                                        }
                                    }
                                }
                                let _ = ReleaseCapture();
                                let _ = SendMessageW(
                                    hwnd,
                                    WM_NCLBUTTONDOWN,
                                    WPARAM(HTCAPTION as usize),
                                    LPARAM(0),
                                );
                                return LRESULT(0);
                            }
                        }
                    }
                }
            }
            WM_LBUTTONUP => {
                if !ptr.is_null() && (*ptr).resizing {
                    (*ptr).resizing = false;
                    let _ = ReleaseCapture();
                    return LRESULT(0);
                }
            }
            WM_MOUSEWHEEL => {
                if !ptr.is_null() && !(*ptr).locked {
                    if let ShellWindowKind::AppGroup(id) = &(*ptr).kind {
                        let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
                        let next =
                            ((((*ptr).scale + delta * 0.05) * 20.0).round() / 20.0).clamp(0.5, 2.5);
                        if (next - (*ptr).scale).abs() >= 0.01 {
                            (*ptr).scale = next;
                            if let Ok(mut q) = (*ptr).resized_groups.lock() {
                                q.push((id.clone(), next));
                            }
                        }
                        return LRESULT(0);
                    }
                }
            }
            WM_EXITSIZEMOVE => {
                if !ptr.is_null() {
                    if let ShellWindowKind::AppGroup(id) = &(*ptr).kind {
                        let mut rect = RECT::default();
                        if GetWindowRect(hwnd, &mut rect).is_ok() {
                            let (mut nx, mut ny) = (rect.left, rect.top);
                            if (*ptr).snap_to_grid {
                                let g = (*ptr).grid_size.max(4);
                                nx = ((nx + g / 2) / g) * g;
                                ny = ((ny + g / 2) / g) * g;
                            }
                            if let Ok(mut q) = (*ptr).moved_groups.lock() {
                                q.push((id.clone(), nx, ny));
                            }
                        }
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_BOTTOM,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                        );
                    }
                }
            }
            WM_NCDESTROY if !ptr.is_null() => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    #[derive(Default)]
    pub struct DesktopShellManager;

    impl DesktopShellManager {
        pub fn new() -> Self {
            Self
        }
        pub fn pump_messages(&mut self) {}
        pub fn take_moved_groups(&mut self) -> Vec<(String, i32, i32)> {
            Vec::new()
        }
        pub fn take_resized_groups(&mut self) -> Vec<(String, f32)> {
            Vec::new()
        }
        pub fn poll_shell_actions(&mut self) -> Vec<ShellAction> {
            Vec::new()
        }
        pub fn is_animating(&self) -> bool {
            false
        }
        pub fn tick_animations(
            &mut self,
            _settings: &WidgetOverlaySettings,
            _stats: &SystemStats,
        ) -> bool {
            false
        }
        pub fn sync(
            &mut self,
            _settings: &WidgetOverlaySettings,
            _stats: &SystemStats,
            _fullscreen_active: bool,
        ) {
        }
        pub fn destroy_all(&mut self) {}
    }
}

pub use platform::DesktopShellManager;

#[cfg(test)]
mod tests {
    use super::*;
    use wallpaper_core::widgets::AppShortcutEntry;

    #[test]
    fn renders_mac_dock_top_bar_and_app_group_without_panic() {
        let fonts = OverlayFonts::none();
        let stats = SystemStats {
            cpu_usage_pct: 12.0,
            ram_pct: 42.0,
            active_window_title: "Visual Studio Code".into(),
            ..Default::default()
        };

        let dock_cfg = MacDockConfig {
            enabled: true,
            ..Default::default()
        };
        assert_eq!(dock_cfg.position, MacDockPosition::Top);
        let dock_buf = render_mac_dock(&dock_cfg, &fonts, false, Some(1));
        assert!(dock_buf.width > 200);
        assert!(dock_buf.height > 60);

        let dock_bottom_cfg = MacDockConfig {
            enabled: true,
            position: MacDockPosition::Bottom,
            ..Default::default()
        };
        let dock_bottom_buf = render_mac_dock(&dock_bottom_cfg, &fonts, false, Some(1));
        assert_eq!(dock_buf.width, dock_bottom_buf.width);
        assert_eq!(dock_buf.height, dock_bottom_buf.height);

        let bar_cfg = MacTopBarConfig {
            enabled: true,
            ..Default::default()
        };
        let bar_buf = render_mac_top_bar(&bar_cfg, &stats, &fonts, 1920, false);
        assert_eq!(bar_buf.width, 1920);
        assert_eq!(bar_buf.height, 28);

        let grp_cfg = AppGroupWidgetConfig {
            enabled: true,
            title: "Work".into(),
            items: vec![AppShortcutEntry {
                id: "note".into(),
                name: "Notepad".into(),
                target_path: r"C:\Windows\System32\notepad.exe".into(),
                custom_icon_path: None,
            }],
            ..Default::default()
        };
        let grp_buf =
            render_app_group_buffer(&grp_cfg, &fonts, WidgetThemePreset::FrostedGlass, false);
        assert!(grp_buf.width >= 160);
        assert!(grp_buf.height >= 110);
    }

    #[test]
    fn dump_v040_visual_previews_when_requested() {
        let Ok(out_dir) = std::env::var("RW_DUMP_PREVIEWS_DIR") else {
            return;
        };
        let out_dir = std::path::PathBuf::from(out_dir);
        std::fs::create_dir_all(&out_dir).expect("create preview dir");

        let save_preview = |name: &str, buf: &PixelBuffer| {
            let mut img = image::RgbaImage::new(buf.width, buf.height);
            for y in 0..buf.height {
                let t = y as f32 / buf.height.max(1) as f32;
                let bg_r = 34.0 * (1.0 - t) + 18.0 * t;
                let bg_g = 88.0 * (1.0 - t) + 42.0 * t;
                let bg_b = 148.0 * (1.0 - t) + 76.0 * t;
                for x in 0..buf.width {
                    let i = ((y * buf.width + x) * 4) as usize;
                    let pb = buf.data[i] as f32;
                    let pg = buf.data[i + 1] as f32;
                    let pr = buf.data[i + 2] as f32;
                    let pa = buf.data[i + 3] as f32 / 255.0;
                    let inv = 1.0 - pa;
                    let r = (pr + bg_r * inv).round().clamp(0.0, 255.0) as u8;
                    let g = (pg + bg_g * inv).round().clamp(0.0, 255.0) as u8;
                    let b = (pb + bg_b * inv).round().clamp(0.0, 255.0) as u8;
                    img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
                }
            }
            img.save(out_dir.join(name)).expect("save preview png");
        };

        let fonts = OverlayFonts::load_system();

        // Synthetic 96x96 warm coral-amber album art
        let mut art_rgba = vec![0u8; 96 * 96 * 4];
        for y in 0..96u32 {
            for x in 0..96u32 {
                let i = ((y * 96 + x) * 4) as usize;
                let dx = (x as f32 - 48.0) / 48.0;
                let dy = (y as f32 - 48.0) / 48.0;
                let radial = (1.0 - (dx * dx + dy * dy).sqrt().min(1.0)).powf(0.8);
                art_rgba[i] = (180.0 + 70.0 * radial).clamp(0.0, 255.0) as u8;
                art_rgba[i + 1] = (82.0 + 68.0 * radial).clamp(0.0, 255.0) as u8;
                art_rgba[i + 2] = (46.0 + 40.0 * (1.0 - radial)).clamp(0.0, 255.0) as u8;
                art_rgba[i + 3] = 255;
            }
        }
        let album_art = (96u32, 96u32, art_rgba);

        let media_stats = SystemStats {
            cpu_usage_pct: 14.0,
            ram_pct: 41.0,
            battery_pct: Some(86),
            on_battery: Some(false),
            active_window_title: "Visual Studio Code".into(),
            media: Some(wallpaper_core::telemetry::MediaNowPlaying {
                title: "Cowboys and Angels (2011 Remaster)".into(),
                artist: "George Michael - Topic".into(),
                is_playing: true,
                position_secs: 92,
                duration_secs: 274,
                dominant_rgb: Some([235, 118, 64]),
                ..Default::default()
            }),
            ..Default::default()
        };

        let media_expanded_cfg = wallpaper_core::widgets::DesktopWidgetConfig {
            kind: wallpaper_core::widgets::DesktopWidgetKind::MediaPlayer,
            enabled: true,
            media_compact: false,
            scale: 1.0,
            ..Default::default()
        };
        let buf_expanded = crate::widget_overlay::render_widget_buffer_themed(
            &media_expanded_cfg,
            &media_stats,
            &fonts,
            WidgetThemePreset::FrostedGlass,
            false,
            Some(&album_art),
        );
        save_preview("preview_media_expanded.png", &buf_expanded);

        let mut media_compact_cfg = media_expanded_cfg;
        media_compact_cfg.media_compact = true;
        let buf_compact = crate::widget_overlay::render_widget_buffer_themed(
            &media_compact_cfg,
            &media_stats,
            &fonts,
            WidgetThemePreset::FrostedGlass,
            false,
            Some(&album_art),
        );
        save_preview("preview_media_compact.png", &buf_compact);

        let dock_cfg = MacDockConfig {
            enabled: true,
            ..Default::default()
        };
        let buf_dock = render_mac_dock(&dock_cfg, &fonts, false, Some(1));
        save_preview("preview_mac_dock.png", &buf_dock);

        let bar_cfg = MacTopBarConfig {
            enabled: true,
            ..Default::default()
        };
        let buf_bar = render_mac_top_bar(&bar_cfg, &media_stats, &fonts, 1280, false);
        save_preview("preview_mac_top_bar.png", &buf_bar);

        let grp_cfg = AppGroupWidgetConfig {
            enabled: true,
            title: "Quick Apps".into(),
            columns: 4,
            items: vec![
                AppShortcutEntry {
                    id: "exp".into(),
                    name: "Explorer".into(),
                    target_path: r"C:\Windows\explorer.exe".into(),
                    custom_icon_path: None,
                },
                AppShortcutEntry {
                    id: "note".into(),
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
                    id: "paint".into(),
                    name: "Paint".into(),
                    target_path: r"C:\Windows\System32\mspaint.exe".into(),
                    custom_icon_path: None,
                },
            ],
            ..Default::default()
        };
        let buf_grp =
            render_app_group_buffer(&grp_cfg, &fonts, WidgetThemePreset::FrostedGlass, false);
        save_preview("preview_app_group.png", &buf_grp);
    }
}
