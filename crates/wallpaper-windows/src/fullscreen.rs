//! Fullscreen application and game detection.
//!
//! Turns raw Win32 window facts into a [`ForegroundKind`] per monitor. The classification
//! rules themselves live in `wallpaper_core::runtime` (pure, unit-tested); this module only
//! gathers facts:
//!
//! * the foreground window and the monitor it is on (multi-monitor aware),
//! * the owning process image name (for logs and shell-overlay filtering),
//! * the shell's own "an exclusive Direct3D fullscreen app is running" signal
//!   (`SHQueryUserNotificationState`).
//!
//! # Windows that lose focus
//!
//! A borderless game on monitor 2 stays visible when the user clicks a window on monitor 1.
//! [`FullscreenTracker`] therefore remembers windows that qualified as maximized-or-better and
//! keeps re-inspecting them until they are closed, minimized or stop covering their monitor.
//! This avoids both resuming the wallpaper behind a still-visible game and the cost and
//! false positives of enumerating every window (cloaked UWP windows, for instance).

use tracing::debug;
use wallpaper_core::runtime::ForegroundObservation;
use wallpaper_core::ForegroundKind;

pub use wallpaper_core::runtime::{is_game_heuristic, is_rect_fullscreen};

/// Snapshot of the foreground window, kept for logging and backwards compatibility.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullscreenStatus {
    /// Covers its monitor without normal window chrome (borderless or exclusive).
    pub is_fullscreen: bool,
    /// Classified as a game / immersive app (same condition as `is_fullscreen`).
    pub is_game: bool,
    pub kind: ForegroundKind,
    /// Monitor device name, e.g. `\\.\DISPLAY1`; empty if unknown.
    pub monitor_device: String,
    pub process_name: String,
    pub window_title: String,
    pub class_name: String,
    pub monitor_rect: (i32, i32, i32, i32),
    pub window_rect: (i32, i32, i32, i32),
}

impl Default for FullscreenStatus {
    fn default() -> Self {
        Self {
            is_fullscreen: false,
            is_game: false,
            kind: ForegroundKind::None,
            monitor_device: String::new(),
            process_name: String::new(),
            window_title: String::new(),
            class_name: String::new(),
            monitor_rect: (0, 0, 0, 0),
            window_rect: (0, 0, 0, 0),
        }
    }
}

/// Result of one detection pass.
#[derive(Debug, Clone, Default)]
pub struct FullscreenProbe {
    /// The current foreground window.
    pub foreground: FullscreenStatus,
    /// Strongest window per monitor (foreground plus remembered covering windows).
    pub observations: Vec<ForegroundObservation>,
}

/// Maximum number of covering windows remembered at once.
const MAX_TRACKED: usize = 16;

static IGNORED_WALLPAPER_HWNDS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashSet<isize>>,
> = std::sync::OnceLock::new();

fn ignored_hwnds() -> &'static std::sync::Mutex<std::collections::HashSet<isize>> {
    IGNORED_WALLPAPER_HWNDS.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}

/// Registers an embedded wallpaper HWND (such as a kiosk `WebPlayer` window) so fullscreen
/// detection never mistakes RustWallpaper's own wallpaper surface for a fullscreen app.
pub fn register_ignored_wallpaper_hwnd(hwnd: isize) {
    if hwnd != 0 {
        if let Ok(mut set) = ignored_hwnds().lock() {
            set.insert(hwnd);
        }
    }
}

/// Removes a previously registered wallpaper HWND when its player stops.
pub fn unregister_ignored_wallpaper_hwnd(hwnd: isize) {
    if hwnd != 0 {
        if let Ok(mut set) = ignored_hwnds().lock() {
            set.remove(&hwnd);
        }
    }
}

fn is_ignored_wallpaper_hwnd(hwnd: isize) -> bool {
    hwnd != 0
        && ignored_hwnds()
            .lock()
            .ok()
            .is_some_and(|set| set.contains(&hwnd))
}

#[cfg(windows)]
pub use platform::FullscreenTracker;

#[cfg(not(windows))]
#[derive(Debug, Default)]
pub struct FullscreenTracker;

#[cfg(not(windows))]
impl FullscreenTracker {
    pub fn new() -> Self {
        Self
    }
    pub fn take_dirty(&self) -> bool {
        false
    }
    pub fn probe(&mut self) -> FullscreenProbe {
        FullscreenProbe::default()
    }
}

/// Stateless convenience probe of the current foreground window only.
pub fn check_foreground_fullscreen() -> FullscreenStatus {
    FullscreenTracker::new().probe().foreground
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};
    use wallpaper_core::runtime::{classify_foreground, Rect, WindowFacts};
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONULL,
    };
    use windows::Win32::System::Threading::{
        GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowLongW, GetWindowRect,
        GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
        PostThreadMessageW, GWL_STYLE, MSG, WM_QUIT, WS_CAPTION, WS_CHILD, WS_THICKFRAME,
    };

    // Minimal dwmapi binding for `DWMWA_CLOAKED` (matches `SHQueryUserNotificationState` below).
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: HWND,
            dwattribute: u32,
            pvattribute: *mut core::ffi::c_void,
            cbattribute: u32,
        ) -> i32;
    }
    const DWMWA_CLOAKED: u32 = 14;

    /// True when DWM reports the window is cloaked (hidden UWP app or on another virtual desktop).
    unsafe fn is_window_cloaked(hwnd: HWND) -> bool {
        let mut cloaked: u32 = 0;
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
        hr >= 0 && cloaked != 0
    }

    // Minimal user32 WinEventHook bindings for instant fullscreen / focus notifications.
    type HWineventhook = isize;
    type WinEventProc = Option<
        unsafe extern "system" fn(
            hook: HWineventhook,
            event: u32,
            hwnd: HWND,
            id_object: i32,
            id_child: i32,
            id_event_thread: u32,
            dwms_event_time: u32,
        ),
    >;
    #[link(name = "user32")]
    extern "system" {
        fn SetWinEventHook(
            event_min: u32,
            event_max: u32,
            hmod_win_event_proc: *mut core::ffi::c_void,
            pfn_win_event_proc: WinEventProc,
            id_process: u32,
            id_thread: u32,
            dw_flags: u32,
        ) -> HWineventhook;
        fn UnhookWinEvent(h_win_event_hook: HWineventhook) -> i32;
    }
    const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
    const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
    const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
    const EVENT_OBJECT_DESTROY: u32 = 0x8001;
    const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
    const OBJID_WINDOW: i32 = 0;
    const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
    const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;

    static WIN_EVENT_DIRTY: AtomicBool = AtomicBool::new(false);

    unsafe extern "system" fn win_event_callback(
        _hook: HWineventhook,
        _event: u32,
        _hwnd: HWND,
        id_object: i32,
        id_child: i32,
        _id_event_thread: u32,
        _dwms_event_time: u32,
    ) {
        if id_object == OBJID_WINDOW && id_child == 0 {
            WIN_EVENT_DIRTY.store(true, Ordering::Release);
        }
    }

    struct WinEventWatcher {
        thread_id: Arc<AtomicU32>,
        join: Option<JoinHandle<()>>,
    }

    impl std::fmt::Debug for WinEventWatcher {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("WinEventWatcher").finish()
        }
    }

    impl WinEventWatcher {
        fn start() -> Self {
            let thread_id = Arc::new(AtomicU32::new(0));
            let tid_bg = Arc::clone(&thread_id);
            let join = thread::Builder::new()
                .name("rw-winevent-hook".into())
                .spawn(move || unsafe {
                    let tid = GetCurrentThreadId();
                    tid_bg.store(tid, Ordering::Release);

                    let h1 = SetWinEventHook(
                        EVENT_SYSTEM_FOREGROUND,
                        EVENT_SYSTEM_FOREGROUND,
                        core::ptr::null_mut(),
                        Some(win_event_callback),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    );
                    let h2 = SetWinEventHook(
                        EVENT_SYSTEM_MINIMIZESTART,
                        EVENT_SYSTEM_MINIMIZEEND,
                        core::ptr::null_mut(),
                        Some(win_event_callback),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    );
                    let h3 = SetWinEventHook(
                        EVENT_OBJECT_DESTROY,
                        EVENT_OBJECT_LOCATIONCHANGE,
                        core::ptr::null_mut(),
                        Some(win_event_callback),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    );

                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {
                        // Out-of-context WinEvent hooks dispatch inside GetMessageW.
                    }

                    for h in [h1, h2, h3] {
                        if h != 0 {
                            UnhookWinEvent(h);
                        }
                    }
                })
                .ok();
            Self { thread_id, join }
        }
    }

    impl Drop for WinEventWatcher {
        fn drop(&mut self) {
            let tid = self.thread_id.load(Ordering::Acquire);
            if tid != 0 {
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
                }
            }
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }

    // `SHQueryUserNotificationState` lives in shell32 and returns an HRESULT; the generated
    // bindings would need an extra crate feature, so declare it directly.
    #[link(name = "shell32")]
    extern "system" {
        fn SHQueryUserNotificationState(pquns: *mut i32) -> i32;
    }
    /// `QUNS_RUNNING_D3D_FULL_SCREEN` (verified against the `windows` crate metadata).
    const QUNS_RUNNING_D3D_FULL_SCREEN: i32 = 3;

    /// True when the shell reports that an exclusive Direct3D fullscreen app is running.
    fn exclusive_fullscreen_running() -> bool {
        let mut state = 0i32;
        let hr = unsafe { SHQueryUserNotificationState(&mut state) };
        hr >= 0 && state == QUNS_RUNNING_D3D_FULL_SCREEN
    }

    struct Inspected {
        kind: ForegroundKind,
        device: String,
        description: String,
        status: FullscreenStatus,
    }

    fn lossy(buf: &[u16], len: i32) -> String {
        String::from_utf16_lossy(&buf[..(len.max(0) as usize).min(buf.len())])
    }

    /// Lower-cased image file name of the window's process, or empty if inaccessible.
    unsafe fn process_name(hwnd: HWND) -> String {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return String::new();
        }
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
        full.rsplit('\\').next().unwrap_or("").to_ascii_lowercase()
    }

    fn rect(r: RECT) -> Rect {
        Rect::new(r.left, r.top, r.right, r.bottom)
    }

    /// Gathers facts for one window and classifies it. `None` if it is not a candidate
    /// (gone, hidden or minimized).
    unsafe fn inspect(hwnd: HWND, exclusive_hint: bool) -> Option<Inspected> {
        if hwnd == HWND::default()
            || is_ignored_wallpaper_hwnd(hwnd.0 as isize)
            || !IsWindow(hwnd).as_bool()
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || is_window_cloaked(hwnd)
        {
            return None;
        }

        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if (style & WS_CHILD.0) != 0 {
            return None;
        }

        let mut class_buf = [0u16; 256];
        let class_len = GetClassNameW(hwnd, &mut class_buf);
        let class_name = lossy(&class_buf, class_len);

        let mut title_buf = [0u16; 256];
        let title_len = GetWindowTextW(hwnd, &mut title_buf);
        let window_title = lossy(&title_buf, title_len);

        let mut win_rect = RECT::default();
        if GetWindowRect(hwnd, &mut win_rect).is_err() {
            return None;
        }

        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
        if hmon.is_invalid() {
            return None;
        }
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // Pass the whole MONITORINFOEXW so the extended `szDevice` field is filled in.
        if !GetMonitorInfoW(hmon, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            return None;
        }
        let name_len = mi
            .szDevice
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(mi.szDevice.len());
        let device = String::from_utf16_lossy(&mi.szDevice[..name_len]);

        let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
        let has_thick_frame = (style & WS_THICKFRAME.0) == WS_THICKFRAME.0;
        let process = process_name(hwnd);

        let facts = WindowFacts {
            class_name: class_name.clone(),
            title: window_title.clone(),
            process_name: process.clone(),
            is_zoomed: IsZoomed(hwnd).as_bool(),
            has_caption,
            has_thick_frame,
            window_rect: rect(win_rect),
            monitor_rect: rect(mi.monitorInfo.rcMonitor),
            work_rect: rect(mi.monitorInfo.rcWork),
            exclusive_fullscreen_hint: exclusive_hint,
        };
        let kind = classify_foreground(&facts);

        let shown_title: String = window_title.chars().take(60).collect();
        let description = format!("{process} \"{shown_title}\" [{class_name}]");
        let mon = mi.monitorInfo.rcMonitor;
        let status = FullscreenStatus {
            is_fullscreen: kind >= ForegroundKind::BorderlessFullscreen,
            is_game: kind >= ForegroundKind::BorderlessFullscreen,
            kind,
            monitor_device: device.clone(),
            process_name: process,
            window_title,
            class_name,
            monitor_rect: (mon.left, mon.top, mon.right, mon.bottom),
            window_rect: (win_rect.left, win_rect.top, win_rect.right, win_rect.bottom),
        };

        Some(Inspected {
            kind,
            device,
            description,
            status,
        })
    }

    /// Detects covering windows across monitors, remembering ones that lose focus.
    #[derive(Debug)]
    pub struct FullscreenTracker {
        /// Window handles (as integers) that qualified as `Maximized` or better.
        tracked: Vec<isize>,
        _watcher: WinEventWatcher,
    }

    impl Default for FullscreenTracker {
        fn default() -> Self {
            Self::new()
        }
    }

    impl FullscreenTracker {
        pub fn new() -> Self {
            Self {
                tracked: Vec::new(),
                _watcher: WinEventWatcher::start(),
            }
        }

        /// Returns `true` (and clears the flag) if a foreground/focus/minimize/resize WinEvent
        /// fired since the previous check.
        pub fn take_dirty(&self) -> bool {
            WIN_EVENT_DIRTY.swap(false, Ordering::AcqRel)
        }

        pub fn probe(&mut self) -> FullscreenProbe {
            let exclusive = exclusive_fullscreen_running();
            let foreground_hwnd = unsafe { GetForegroundWindow() };
            let foreground_id = foreground_hwnd.0 as isize;

            let mut candidates = self.tracked.clone();
            if foreground_id != 0 && !candidates.contains(&foreground_id) {
                candidates.push(foreground_id);
            }

            let mut next_tracked = Vec::new();
            let mut foreground = FullscreenStatus::default();
            let mut strongest: HashMap<String, (ForegroundKind, String)> = HashMap::new();

            for id in candidates {
                let hwnd = HWND(id as *mut core::ffi::c_void);
                let is_foreground = id == foreground_id;
                // The shell's exclusive-fullscreen signal describes the foreground app.
                let Some(info) = (unsafe { inspect(hwnd, exclusive && is_foreground) }) else {
                    continue;
                };

                if info.kind >= ForegroundKind::Maximized && next_tracked.len() < MAX_TRACKED {
                    next_tracked.push(id);
                }
                if info.kind > ForegroundKind::None {
                    let entry = strongest
                        .entry(info.device.clone())
                        .or_insert((ForegroundKind::None, String::new()));
                    if info.kind > entry.0 {
                        *entry = (info.kind, info.description.clone());
                    }
                }
                if is_foreground {
                    debug!(
                        kind = ?info.kind,
                        device = %info.device,
                        window = %info.description,
                        "Foreground window evaluation"
                    );
                    foreground = info.status;
                }
            }

            self.tracked = next_tracked;

            let mut observations: Vec<ForegroundObservation> = strongest
                .into_iter()
                .map(|(device, (kind, description))| ForegroundObservation {
                    device,
                    kind,
                    description,
                })
                .collect();
            observations.sort_by(|a, b| a.device.cmp(&b.device));

            FullscreenProbe {
                foreground,
                observations,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_status_is_inert() {
        let s = FullscreenStatus::default();
        assert!(!s.is_fullscreen && !s.is_game);
        assert_eq!(s.kind, ForegroundKind::None);
    }

    #[test]
    fn rect_and_heuristic_helpers_remain_available() {
        assert!(is_rect_fullscreen(0, 0, 1920, 1080, 0, 0, 1920, 1080));
        assert!(!is_rect_fullscreen(0, 0, 1920, 1040, 0, 0, 1920, 1080));
        assert!(is_game_heuristic("SDL_App", "RetroArch", false, false));
        assert!(!is_game_heuristic(
            "Chrome_WidgetWin_1",
            "Google Chrome",
            true,
            true
        ));
        assert!(!is_game_heuristic("Shell_TrayWnd", "", false, false));
    }

    /// Smoke test: probing the live desktop must never panic and must be self-consistent.
    #[test]
    fn probe_is_consistent_on_the_live_desktop() {
        let mut tracker = FullscreenTracker::new();
        for _ in 0..3 {
            let probe = tracker.probe();
            for o in &probe.observations {
                assert!(o.kind > ForegroundKind::None);
            }
        }
    }

    #[test]
    fn ignored_wallpaper_hwnd_registry_tracks_and_clears() {
        let fake_hwnd = 0x1234_5678_isize;
        assert!(!is_ignored_wallpaper_hwnd(fake_hwnd));
        register_ignored_wallpaper_hwnd(fake_hwnd);
        assert!(is_ignored_wallpaper_hwnd(fake_hwnd));
        unregister_ignored_wallpaper_hwnd(fake_hwnd);
        assert!(!is_ignored_wallpaper_hwnd(fake_hwnd));
    }
}
