//! Windows-specific integration boundary.
//!
//! Provides monitor enumeration, desktop host (`WorkerW`/`Progman`) discovery,
//! native Win32 wallpaper window orchestration, and embedded MPV video playback.

pub mod app_bar;
pub mod audio_capture;
pub mod autostart;
pub mod browser_extension;
pub mod desktop_host;
pub mod desktop_icons;
pub mod desktop_shell;
pub mod display_brightness;
pub mod edge_motion;
pub mod events;
pub mod eww_renderer;
pub mod fullscreen;
/// Asset painting helpers (scoped pixmaps, tiles, backdrop cards, brand icons, images).
mod gfx_assets;
pub mod icon_customizer;
pub mod manager;
pub mod media_session;
pub mod mpv;
pub mod pace;
pub mod policy;
pub mod scene_player;
pub mod single_instance;
pub mod static_wallpaper;
pub mod studio_gfx;
pub mod system_audio;
pub mod virtual_desktop;
pub mod vram;
pub mod web_player;
pub mod widget_overlay;
pub mod windhawk;
pub mod window;

pub use app_bar::{
    compute_adjusted_rect, register_app_bar, remove_app_bar, set_tool_window_exstyle, AppBarEdge,
    AppBarGuard, AppBarRect,
};
pub use audio_capture::{compute_16_bands, AudioVisualizerCapture};
pub use autostart::{
    get_autostart_command, get_autostart_delay_secs, is_autostart_enabled, set_autostart,
    set_autostart_for, set_autostart_with_options,
};
pub use browser_extension::{
    copy_extension_path_hint, disable_extension, enable_browser_shortcut_integration,
    enable_extension, ensure_canonical_crx, ensure_canonical_unpacked, find_crx_candidate,
    find_installed_browser, find_unpacked_candidate, get_extension_status,
    is_browser_extension_registered, is_canonical_extension_up_to_date,
    launch_browser_with_extension, launch_browser_with_extension_url, register_browser_extension,
    register_browser_extension_elevated, unregister_browser_extension, BrowserDetection,
    ExtensionStatus, EXTENSION_ID, EXTENSION_VERSION, UPDATE_URL,
};
pub use desktop_icons::{
    are_desktop_icons_hidden, restore_desktop_icon_positions, set_desktop_icons_hidden,
    snapshot_desktop_icon_positions, DesktopIconPosition,
};
pub use desktop_shell::{
    query_active_keyboard_layout, query_active_window_title, set_windows_taskbar_hidden,
    DesktopShellManager, ShellAction,
};
pub use display_brightness::{
    brightness_from_slider, format_brightness_pct, get_brightness, set_brightness,
    BrightnessPoller, BRIGHTNESS_POLL_INTERVAL,
};
pub use edge_motion::{
    draw_ring_arc_rgba, format_binary_pair, EasingCurve, EdgePopState, HoverCrossfade,
    RingGaugePreset, ToggleAnimation, ToggleDirection,
};
pub use icon_customizer::{
    apply_icon_pack, apply_imported_icon_pack, clear_icon_cache, convert_image_to_ico,
    extract_file_icon_rgba, get_current_process_ram_bytes, launch_shortcut, restore_all_icons,
    restore_default_system_icons, scan_desktop_shortcuts, set_desktop_icon_size, set_shortcut_icon,
    set_system_icon, trim_process_working_set, ApplyIconPackReport, DesktopIconSize,
    DesktopShortcutInfo, IconPackTheme, SystemIconKind,
};
pub use media_session::{MediaSessionMonitor, MediaSessionSnapshot};
pub use pace::wait_compositor_tick;

pub use desktop_host::{ensure_desktop_host, DesktopHost, DesktopHostDiagnostics, DesktopHostKind};
pub use events::{query_power_status, ListenerPoll, SystemEventListener, SystemPlatformEvent};
pub use eww_renderer::{parse_css_rgba, render_eww_pack};
pub use fullscreen::{
    check_foreground_fullscreen, FullscreenProbe, FullscreenStatus, FullscreenTracker,
};
pub use manager::{WallpaperManager, WallpaperManagerError, SPAN_DEVICE_NAME};
pub use mpv::{
    find_mpv_executable, video_read_mode_args, MpvError, MpvLaunchConfig, MpvPlayer, VideoReadMode,
};
pub use policy::{
    ActualPlayback, ControlCommand, ForegroundObservation, MonitorStatus, PendingWork,
    PlaybackSink, PlaybackSupervisor, PlayerCommand, PlayerSuspensionManager, ProcessBackoff,
    RuntimeEvent, StateDebouncer,
};
pub use scene_player::{NativeScenePlayer, SceneRuntimeControl};
pub use single_instance::{
    focus_existing_ui_window, SingleInstanceGuard, SingleInstanceRole, UI_WINDOW_TITLE,
};
pub use static_wallpaper::{
    apply_desktop_background_color, apply_static_desktop_wallpaper,
    apply_static_desktop_wallpaper_span, query_monitor_desktop_wallpaper, rgb_to_colorref,
};
pub use system_audio::{
    get_default_volume, get_default_volume_for, list_audio_devices, set_default_device,
    set_default_mute, set_default_mute_for, set_default_volume, set_default_volume_for,
    set_device_mute, set_device_volume, AudioChangeDebouncer, AudioDeviceInfo, AUDIO_BATCH_DELAY,
};
pub use virtual_desktop::{
    parse_virtual_desktop_state, query_virtual_desktop, select_virtual_desktop,
    switch_virtual_desktop, VirtualDesktopState,
};
pub use vram::{is_vram_over_budget, GpuVramMonitor};
pub use web_player::{
    find_web_browser_executable, inject_web_pause_shim, is_web_player_paused,
    set_web_player_paused, WebPlayer, WebPlayerError, WEB_PAUSE_SHIM_JS,
};
pub use widget_overlay::{widget_base_dimensions, WidgetOverlayManager};
pub use window::WallpaperWindow;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    pub device_name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
    /// Work area `(x, y, width, height)` from `rcWork` (excludes the taskbar).
    pub work: (i32, i32, u32, u32),
}

/// A monitor plus its hardware identity, for tracking monitors across topology changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorDetails {
    pub info: MonitorInfo,
    /// Hardware device-interface path from `EnumDisplayDevices`, when Windows provides one.
    pub interface_path: Option<String>,
}

impl MonitorDetails {
    /// Converts into the platform-neutral descriptor used by the runtime.
    pub fn into_descriptor(self) -> wallpaper_core::monitors::MonitorDescriptor {
        use wallpaper_core::monitors::{MonitorDescriptor, MonitorId};
        let id = MonitorId::from_interface_path(
            self.interface_path.as_deref().unwrap_or(""),
            &self.info.device_name,
        );
        MonitorDescriptor {
            id,
            device_name: self.info.device_name,
            x: self.info.x,
            y: self.info.y,
            width: self.info.width,
            height: self.info.height,
            is_primary: self.info.is_primary,
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::MonitorInfo;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, DISPLAY_DEVICEW, HDC, HMONITOR,
        MONITORINFOEXW,
    };

    /// Enumerates active Windows display monitors.
    pub fn enumerate_monitors() -> windows::core::Result<Vec<MonitorInfo>> {
        struct Context {
            monitors: Vec<MonitorInfo>,
            error: Option<windows::core::Error>,
        }

        unsafe extern "system" fn callback(
            monitor: HMONITOR,
            _dc: HDC,
            _rect: *mut RECT,
            data: LPARAM,
        ) -> BOOL {
            let context = &mut *(data.0 as *mut Context);
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;

            if let Err(error) = GetMonitorInfoW(monitor, &mut info.monitorInfo).ok() {
                context.error = Some(error);
                return BOOL(0);
            }

            let rect = info.monitorInfo.rcMonitor;
            let work = info.monitorInfo.rcWork;
            let name_len = info
                .szDevice
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(info.szDevice.len());
            let device_name = String::from_utf16_lossy(&info.szDevice[..name_len]);

            context.monitors.push(MonitorInfo {
                device_name,
                x: rect.left,
                y: rect.top,
                width: (rect.right - rect.left).max(0) as u32,
                height: (rect.bottom - rect.top).max(0) as u32,
                is_primary: (info.monitorInfo.dwFlags & 1) != 0,
                work: (
                    work.left,
                    work.top,
                    (work.right - work.left).max(0) as u32,
                    (work.bottom - work.top).max(0) as u32,
                ),
            });

            BOOL(1)
        }

        let mut context = Context {
            monitors: Vec::new(),
            error: None,
        };

        unsafe {
            EnumDisplayMonitors(
                HDC::default(),
                None,
                Some(callback),
                LPARAM(&mut context as *mut Context as isize),
            )
            .ok()?;
        }

        if let Some(error) = context.error {
            return Err(error);
        }

        Ok(context.monitors)
    }

    /// `EDD_GET_DEVICE_INTERFACE_NAME`: ask for the monitor's device-interface path.
    const EDD_GET_DEVICE_INTERFACE_NAME: u32 = 0x0000_0001;
    /// `DISPLAY_DEVICE_ACTIVE`.
    const DISPLAY_DEVICE_ACTIVE: u32 = 0x0000_0001;

    // Minimal QueryDisplayConfig (QDC) ABI definitions (avoids extra windows-rs features).
    const QDC_ONLY_ACTIVE_PATHS: u32 = 0x0000_0002;
    const DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME: i32 = 1;
    const DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME: i32 = 2;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Luid {
        low_part: u32,
        high_part: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct DisplayConfigPathSourceInfo {
        adapter_id: Luid,
        id: u32,
        mode_info_idx: u32,
        status_flags: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct DisplayConfigRational {
        numerator: u32,
        denominator: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct DisplayConfigPathTargetInfo {
        adapter_id: Luid,
        id: u32,
        mode_info_idx: u32,
        output_technology: i32,
        rotation: i32,
        scaling: i32,
        refresh_rate: DisplayConfigRational,
        scan_line_ordering: i32,
        target_available: i32,
        status_flags: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct DisplayConfigPathInfo {
        source_info: DisplayConfigPathSourceInfo,
        target_info: DisplayConfigPathTargetInfo,
        flags: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct DisplayConfigModeInfo {
        _raw: [u8; 64],
    }

    impl Default for DisplayConfigModeInfo {
        fn default() -> Self {
            Self { _raw: [0; 64] }
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct DisplayConfigDeviceInfoHeader {
        info_type: i32,
        size: u32,
        adapter_id: Luid,
        id: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct DisplayConfigSourceDeviceName {
        header: DisplayConfigDeviceInfoHeader,
        view_gdi_device_name: [u16; 32],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct DisplayConfigTargetDeviceName {
        header: DisplayConfigDeviceInfoHeader,
        flags: u32,
        output_technology: i32,
        edid_manufacture_id: u16,
        edid_product_code_id: u16,
        connector_instance: u32,
        monitor_friendly_device_name: [u16; 64],
        monitor_device_path: [u16; 128],
    }

    const _: () = assert!(std::mem::size_of::<DisplayConfigPathInfo>() == 72);
    const _: () = assert!(std::mem::size_of::<DisplayConfigModeInfo>() == 64);
    const _: () = assert!(std::mem::size_of::<DisplayConfigDeviceInfoHeader>() == 20);
    const _: () = assert!(std::mem::size_of::<DisplayConfigSourceDeviceName>() == 84);
    const _: () = assert!(std::mem::size_of::<DisplayConfigTargetDeviceName>() == 420);

    #[link(name = "user32")]
    extern "system" {
        fn GetDisplayConfigBufferSizes(
            flags: u32,
            num_path_array_elements: *mut u32,
            num_mode_info_array_elements: *mut u32,
        ) -> i32;
        fn QueryDisplayConfig(
            flags: u32,
            num_path_array_elements: *mut u32,
            path_array: *mut DisplayConfigPathInfo,
            num_mode_info_array_elements: *mut u32,
            mode_info_array: *mut DisplayConfigModeInfo,
            current_topology_id: *mut i32,
        ) -> i32;
        fn DisplayConfigGetDeviceInfo(request_packet: *mut DisplayConfigDeviceInfoHeader) -> i32;
    }

    fn utf16z_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    }

    /// Queries Windows DisplayConfig (`QDC_ONLY_ACTIVE_PATHS`) to map each GDI display name
    /// (e.g. `\\.\DISPLAY1`) to its persistent EDID `monitorDevicePath` (e.g. `\\?\DISPLAY#...`).
    fn qdc_monitor_paths() -> std::collections::HashMap<String, String> {
        let mut map = std::collections::HashMap::new();
        unsafe {
            let mut path_count: u32 = 0;
            let mut mode_count: u32 = 0;
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
                != 0
                || path_count == 0
            {
                return map;
            }
            let mut paths = vec![DisplayConfigPathInfo::default(); path_count as usize];
            let mut modes = vec![DisplayConfigModeInfo::default(); mode_count.max(1) as usize];
            if QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                std::ptr::null_mut(),
            ) != 0
            {
                return map;
            }
            paths.truncate(path_count as usize);

            for path in paths {
                let mut src = DisplayConfigSourceDeviceName {
                    header: DisplayConfigDeviceInfoHeader {
                        info_type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                        size: std::mem::size_of::<DisplayConfigSourceDeviceName>() as u32,
                        adapter_id: path.source_info.adapter_id,
                        id: path.source_info.id,
                    },
                    view_gdi_device_name: [0; 32],
                };
                if DisplayConfigGetDeviceInfo(&mut src.header) != 0 {
                    continue;
                }
                let gdi_name = utf16z_to_string(&src.view_gdi_device_name);
                if gdi_name.is_empty() {
                    continue;
                }

                let mut tgt = DisplayConfigTargetDeviceName {
                    header: DisplayConfigDeviceInfoHeader {
                        info_type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                        size: std::mem::size_of::<DisplayConfigTargetDeviceName>() as u32,
                        adapter_id: path.target_info.adapter_id,
                        id: path.target_info.id,
                    },
                    flags: 0,
                    output_technology: 0,
                    edid_manufacture_id: 0,
                    edid_product_code_id: 0,
                    connector_instance: 0,
                    monitor_friendly_device_name: [0; 64],
                    monitor_device_path: [0; 128],
                };
                if DisplayConfigGetDeviceInfo(&mut tgt.header) != 0 {
                    continue;
                }
                let device_path = utf16z_to_string(&tgt.monitor_device_path);
                if !device_path.trim().is_empty() {
                    map.entry(gdi_name).or_insert(device_path);
                }
            }
        }
        map
    }

    /// Sets the current process priority class to `BELOW_NORMAL_PRIORITY_CLASS` (when `true`)
    /// or `NORMAL_PRIORITY_CLASS` (when `false`), matching Wallpaper Engine's priority toggle.
    pub fn set_process_below_normal_priority(below_normal: bool) -> bool {
        use windows::Win32::System::Threading::{
            GetCurrentProcess, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
        };
        let class = if below_normal {
            BELOW_NORMAL_PRIORITY_CLASS
        } else {
            NORMAL_PRIORITY_CLASS
        };
        unsafe { SetPriorityClass(GetCurrentProcess(), class).is_ok() }
    }

    /// Enables or disables Windows EcoQoS (`ProcessPowerThrottling`) on the current process.
    pub fn set_process_eco_qos(enabled: bool) -> bool {
        use windows::Win32::System::Threading::GetCurrentProcess;
        #[repr(C)]
        struct ProcessPowerThrottlingState {
            version: u32,
            control_mask: u32,
            state_mask: u32,
        }
        const PROCESS_POWER_THROTTLING: i32 = 4;
        const PROCESS_POWER_THROTTLING_CURRENT_VERSION: u32 = 1;
        const PROCESS_POWER_THROTTLING_EXECUTION_SPEED: u32 = 0x1;
        #[link(name = "kernel32")]
        extern "system" {
            fn SetProcessInformation(
                h_process: windows::Win32::Foundation::HANDLE,
                process_information_class: i32,
                process_information: *const core::ffi::c_void,
                process_information_size: u32,
            ) -> i32;
        }
        let state = ProcessPowerThrottlingState {
            version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            control_mask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            state_mask: if enabled {
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            } else {
                0
            },
        };
        unsafe {
            SetProcessInformation(
                GetCurrentProcess(),
                PROCESS_POWER_THROTTLING,
                &state as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<ProcessPowerThrottlingState>() as u32,
            ) != 0
        }
    }

    /// Hardware device-interface path of the monitor attached to `adapter_output`
    /// (e.g. `\\.\DISPLAY1`), or `None` if Windows does not report one.
    fn interface_path(adapter_output: &str) -> Option<String> {
        let wide: Vec<u16> = adapter_output
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        for index in 0..8u32 {
            let mut dd = DISPLAY_DEVICEW {
                cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            let ok = unsafe {
                EnumDisplayDevicesW(
                    PCWSTR(wide.as_ptr()),
                    index,
                    &mut dd,
                    EDD_GET_DEVICE_INTERFACE_NAME,
                )
            };
            if !ok.as_bool() {
                return None;
            }
            if dd.StateFlags & DISPLAY_DEVICE_ACTIVE == 0 {
                continue;
            }
            let len = dd
                .DeviceID
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(dd.DeviceID.len());
            let path = String::from_utf16_lossy(&dd.DeviceID[..len]);
            return (!path.trim().is_empty()).then_some(path);
        }
        None
    }

    /// Enumerates active monitors together with their stable hardware identity.
    /// Prefers `QueryDisplayConfig` EDID `monitorDevicePath` (survives display index swaps
    /// after sleep/GPU reconnects), falling back to `EnumDisplayDevicesW`.
    pub fn enumerate_monitor_details() -> windows::core::Result<Vec<super::MonitorDetails>> {
        let qdc = qdc_monitor_paths();
        Ok(enumerate_monitors()?
            .into_iter()
            .map(|info| {
                let interface_path = qdc
                    .get(&info.device_name)
                    .cloned()
                    .or_else(|| interface_path(&info.device_name));
                super::MonitorDetails {
                    info,
                    interface_path,
                }
            })
            .collect())
    }
}

#[cfg(windows)]
pub use platform::{
    enumerate_monitor_details, enumerate_monitors, set_process_below_normal_priority,
    set_process_eco_qos,
};

#[cfg(not(windows))]
pub fn enumerate_monitors() -> Result<Vec<MonitorInfo>, &'static str> {
    Err("Windows monitor enumeration is available only on Windows")
}

#[cfg(not(windows))]
pub fn set_process_below_normal_priority(_below_normal: bool) -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_process_eco_qos(_enabled: bool) -> bool {
    false
}

#[cfg(test)]
mod lib_tests {
    use super::*;

    #[test]
    fn enumerate_monitor_details_returns_stable_descriptors() {
        let details =
            enumerate_monitor_details().expect("enumerate_monitor_details should succeed");
        for d in details {
            assert!(!d.info.device_name.is_empty());
            assert!(d.info.width > 0 && d.info.height > 0);
        }
    }
}

#[cfg(not(windows))]
pub fn enumerate_monitor_details() -> Result<Vec<MonitorDetails>, &'static str> {
    Err("Windows monitor enumeration is available only on Windows")
}
