//! Win32 AppBar desktop work-area reservation & taskbar-visibility helper.
//!
//! Adapted from Zebar's `common/windows/app_bar.rs` and `window_ext_windows.rs`:
//! - Uses `SHAppBarMessage` (`ABM_NEW` -> `ABM_QUERYPOS` -> `ABM_SETPOS` / `ABM_REMOVE`)
//!   so docked bars (like the macOS-style top menu bar) reserve real desktop work-area
//!   space and maximized windows stop overlapping them.
//! - Provides an RAII [`AppBarGuard`] so reserved space is always released on drop.
//! - Documents the `GWL_EXSTYLE` quirk where overwriting with `WS_EX_TOOLWINDOW`
//!   prevents `WS_EX_APPWINDOW` from lingering on overlay windows.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppBarEdge {
    Top,
    Bottom,
    Left,
    Right,
}

impl AppBarEdge {
    pub fn is_horizontal(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppBarRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl AppBarRect {
    pub fn right(self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(self) -> i32 {
        self.y + self.height
    }
}

/// Computes the adjusted AppBar position and size after `ABM_QUERYPOS` modifies `queried`.
///
/// Preserves the bar's thickness along the docked edge axis while clamping its span along
/// the perpendicular axis to any area already claimed by other docked bars (e.g. a left bar
/// narrowing a top bar's width). Also handles shifted top/bottom bars cleanly without
/// inflating the bar's height.
pub fn compute_adjusted_rect(
    requested: AppBarRect,
    queried_left: i32,
    queried_top: i32,
    queried_right: i32,
    queried_bottom: i32,
    edge: AppBarEdge,
) -> AppBarRect {
    match edge {
        AppBarEdge::Top => {
            let width = (queried_right - queried_left).min(requested.width).max(0);
            AppBarRect {
                x: queried_left,
                y: queried_top,
                width,
                height: requested.height.max(0),
            }
        }
        AppBarEdge::Bottom => {
            let width = (queried_right - queried_left).min(requested.width).max(0);
            let height = requested.height.max(0);
            AppBarRect {
                x: queried_left,
                y: queried_bottom - height,
                width,
                height,
            }
        }
        AppBarEdge::Left => {
            let height = (queried_bottom - queried_top).min(requested.height).max(0);
            AppBarRect {
                x: queried_left,
                y: queried_top,
                width: requested.width.max(0),
                height,
            }
        }
        AppBarEdge::Right => {
            let width = requested.width.max(0);
            let height = (queried_bottom - queried_top).min(requested.height).max(0);
            AppBarRect {
                x: queried_right - width,
                y: queried_top,
                width,
                height,
            }
        }
    }
}

/// Registers an overlay window handle as a docked Win32 AppBar and returns the
/// adjusted screen rectangle reserved by the shell.
#[cfg(windows)]
pub fn register_app_bar(
    hwnd: isize,
    rect: AppBarRect,
    edge: AppBarEdge,
) -> Result<AppBarRect, String> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::Shell::{
        SHAppBarMessage, ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_NEW, ABM_QUERYPOS,
        ABM_REMOVE, ABM_SETPOS, APPBARDATA,
    };

    let mut data = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: HWND(hwnd as _),
        uCallbackMessage: 0,
        uEdge: match edge {
            AppBarEdge::Left => ABE_LEFT,
            AppBarEdge::Top => ABE_TOP,
            AppBarEdge::Right => ABE_RIGHT,
            AppBarEdge::Bottom => ABE_BOTTOM,
        },
        rc: RECT {
            left: rect.x,
            top: rect.y,
            right: rect.right(),
            bottom: rect.bottom(),
        },
        ..Default::default()
    };

    if unsafe { SHAppBarMessage(ABM_NEW, &mut data) } == 0 {
        return Err("SHAppBarMessage(ABM_NEW) failed".to_string());
    }

    if unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut data) } == 0 {
        let _ = unsafe { SHAppBarMessage(ABM_REMOVE, &mut data) };
        return Err("SHAppBarMessage(ABM_QUERYPOS) failed".to_string());
    }

    let adjusted = compute_adjusted_rect(
        rect,
        data.rc.left,
        data.rc.top,
        data.rc.right,
        data.rc.bottom,
        edge,
    );

    data.rc = RECT {
        left: adjusted.x,
        top: adjusted.y,
        right: adjusted.x + rect.width,
        bottom: adjusted.y + rect.height,
    };

    if unsafe { SHAppBarMessage(ABM_SETPOS, &mut data) } == 0 {
        let _ = unsafe { SHAppBarMessage(ABM_REMOVE, &mut data) };
        return Err("SHAppBarMessage(ABM_SETPOS) failed".to_string());
    }

    Ok(adjusted)
}

#[cfg(not(windows))]
pub fn register_app_bar(
    _hwnd: isize,
    rect: AppBarRect,
    _edge: AppBarEdge,
) -> Result<AppBarRect, String> {
    Ok(rect)
}

/// Removes a previously registered AppBar reservation for `hwnd`.
///
/// Safe to call even if the handle is invalid or already unregistered.
#[cfg(windows)]
pub fn remove_app_bar(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_REMOVE, APPBARDATA};

    let mut data = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: HWND(hwnd as _),
        ..Default::default()
    };
    unsafe {
        let _ = SHAppBarMessage(ABM_REMOVE, &mut data);
    }
}

#[cfg(not(windows))]
pub fn remove_app_bar(_hwnd: isize) {}

/// RAII guard that releases an AppBar work-area reservation on drop.
#[derive(Debug)]
pub struct AppBarGuard {
    hwnd: isize,
    rect: AppBarRect,
}

impl AppBarGuard {
    pub fn register(hwnd: isize, rect: AppBarRect, edge: AppBarEdge) -> Result<Self, String> {
        let adjusted = register_app_bar(hwnd, rect, edge)?;
        Ok(Self {
            hwnd,
            rect: adjusted,
        })
    }

    pub fn rect(&self) -> AppBarRect {
        self.rect
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd
    }
}

impl Drop for AppBarGuard {
    fn drop(&mut self) {
        remove_app_bar(self.hwnd);
    }
}

/// Overwrites `GWL_EXSTYLE` with `WS_EX_TOOLWINDOW` (or `WS_EX_APPWINDOW`).
///
/// On Windows, simply toggling `WS_EX_TOOLWINDOW` while clearing `WS_EX_APPWINDOW` can leave
/// the taskbar button visible; overwriting the style directly avoids that quirk.
#[cfg(windows)]
pub fn set_tool_window_exstyle(hwnd: isize, tool_window: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    let style = if tool_window {
        WS_EX_TOOLWINDOW.0 as isize
    } else {
        WS_EX_APPWINDOW.0 as isize
    };
    unsafe {
        let _ = SetWindowLongPtrW(HWND(hwnd as _), GWL_EXSTYLE, style);
    }
}

#[cfg(not(windows))]
pub fn set_tool_window_exstyle(_hwnd: isize, _tool_window: bool) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_adjusted_rect_handles_all_edges() {
        // Top bar pushed down by another 40px top bar.
        let top = AppBarRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 28,
        };
        let adj_top = compute_adjusted_rect(top, 0, 40, 1920, 68, AppBarEdge::Top);
        assert_eq!(
            adj_top,
            AppBarRect {
                x: 0,
                y: 40,
                width: 1920,
                height: 28
            }
        );

        // Top bar narrowed on the left by a 60px docked sidebar.
        let adj_narrow = compute_adjusted_rect(top, 60, 0, 1920, 28, AppBarEdge::Top);
        assert_eq!(adj_narrow.x, 60);
        assert_eq!(adj_narrow.width, 1860);
        assert_eq!(adj_narrow.height, 28);

        // Bottom bar on secondary monitor offset (x = 1920).
        let bot = AppBarRect {
            x: 1920,
            y: 1040,
            width: 1920,
            height: 40,
        };
        let adj_bot = compute_adjusted_rect(bot, 1920, 1000, 3840, 1040, AppBarEdge::Bottom);
        assert_eq!(
            adj_bot,
            AppBarRect {
                x: 1920,
                y: 1000,
                width: 1920,
                height: 40
            }
        );

        // Left bar trimmed vertically by a top bar.
        let left = AppBarRect {
            x: 0,
            y: 0,
            width: 48,
            height: 1080,
        };
        let adj_left = compute_adjusted_rect(left, 0, 28, 48, 1080, AppBarEdge::Left);
        assert_eq!(adj_left.y, 28);
        assert_eq!(adj_left.height, 1052);
        assert!(AppBarEdge::Top.is_horizontal());
        assert!(!AppBarEdge::Left.is_horizontal());
    }
}
