//! Native Windows desktop icon visibility controller (`SHELLDLL_DefView` / `SysListView32`).

#[cfg(windows)]
use windows::core::w;
#[cfg(windows)]
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HWND, LPARAM, WPARAM};
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::{InvalidateRect, UpdateWindow};
#[cfg(windows)]
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, IsWindowVisible, SendMessageTimeoutW, ShowWindow,
    SMTO_ABORTIFHUNG, SW_HIDE, SW_SHOW, WM_COMMAND,
};

/// Cross-process guard so the daemon and UI cannot concurrently send the Explorer
/// `0x7402` toggle command (which would double-toggle icons back to hidden on exit).
#[cfg(windows)]
struct CrossProcessIconLock(Option<HANDLE>);

#[cfg(windows)]
impl CrossProcessIconLock {
    fn acquire() -> Self {
        unsafe {
            match CreateMutexW(None, false, w!("Local\\RustWallpaperDesktopIconsLock")) {
                Ok(handle) if !handle.is_invalid() => {
                    let _ = WaitForSingleObject(handle, 1500);
                    Self(Some(handle))
                }
                _ => Self(None),
            }
        }
    }
}

#[cfg(windows)]
impl Drop for CrossProcessIconLock {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            unsafe {
                let _ = ReleaseMutex(handle);
                let _ = CloseHandle(handle);
            }
        }
    }
}

#[cfg(windows)]
unsafe extern "system" fn find_shelldll_enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let out = &mut *(lparam.0 as *mut Option<HWND>);
    if let Ok(defview) = FindWindowExW(hwnd, HWND::default(), w!("SHELLDLL_DefView"), None) {
        if !defview.0.is_null() {
            *out = Some(defview);
            return BOOL(0);
        }
    }
    BOOL(1)
}

#[cfg(windows)]
fn locate_desktop_views() -> Option<(HWND, HWND)> {
    unsafe {
        let mut defview: Option<HWND> = None;
        if let Ok(progman) = FindWindowW(w!("Progman"), None) {
            if !progman.0.is_null() {
                if let Ok(dv) =
                    FindWindowExW(progman, HWND::default(), w!("SHELLDLL_DefView"), None)
                {
                    if !dv.0.is_null() {
                        defview = Some(dv);
                    }
                }
            }
        }
        if defview.is_none() {
            let ptr = &mut defview as *mut Option<HWND> as isize;
            let _ = EnumWindows(Some(find_shelldll_enum_proc), LPARAM(ptr));
        }
        let dv = defview?;
        let listview = FindWindowExW(dv, HWND::default(), w!("SysListView32"), None).ok()?;
        if listview.0.is_null() {
            return None;
        }
        Some((dv, listview))
    }
}

/// Returns `true` if Windows desktop icons are currently hidden.
#[cfg(windows)]
pub fn are_desktop_icons_hidden() -> bool {
    let Some((defview, listview)) = locate_desktop_views() else {
        return false;
    };
    unsafe { !(IsWindowVisible(defview).as_bool() && IsWindowVisible(listview).as_bool()) }
}

#[cfg(not(windows))]
pub fn are_desktop_icons_hidden() -> bool {
    false
}

/// Shows (`hidden = false`) or hides (`hidden = true`) Windows desktop icons natively.
#[cfg(windows)]
pub fn set_desktop_icons_hidden(hidden: bool) -> Result<(), String> {
    let _lock = CrossProcessIconLock::acquire();
    let Some((defview, listview)) = locate_desktop_views() else {
        return Err("Could not locate Windows desktop SHELLDLL_DefView / SysListView32".into());
    };

    unsafe {
        if !hidden {
            // Showing icons: always make sure SHELLDLL_DefView itself is visible first.
            if !IsWindowVisible(defview).as_bool() {
                let _ = ShowWindow(defview, SW_SHOW);
            }
            if !IsWindowVisible(listview).as_bool() {
                // Try Explorer's native toggle command (0x7402) so the desktop context menu stays in sync.
                let _ = SendMessageTimeoutW(
                    defview,
                    WM_COMMAND,
                    WPARAM(0x7402),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    500,
                    None,
                );
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            // If Explorer's internal toggle was out of sync or didn't show the listview, force-show it.
            if !IsWindowVisible(listview).as_bool() {
                let _ = ShowWindow(listview, SW_SHOW);
            }
            let _ = InvalidateRect(defview, None, true);
            let _ = UpdateWindow(listview);
            return Ok(());
        }

        // Hiding icons
        if !IsWindowVisible(listview).as_bool() {
            return Ok(());
        }
        let _ = SendMessageTimeoutW(
            defview,
            WM_COMMAND,
            WPARAM(0x7402),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            500,
            None,
        );
        std::thread::sleep(std::time::Duration::from_millis(30));
        if IsWindowVisible(listview).as_bool() {
            let _ = ShowWindow(listview, SW_HIDE);
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn set_desktop_icons_hidden(_hidden: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_icon_visibility_query_does_not_panic() {
        let _ = are_desktop_icons_hidden();
    }
}
