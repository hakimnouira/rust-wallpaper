//! Native Windows desktop icon visibility controller (`SHELLDLL_DefView` / `SysListView32`).

#[cfg(windows)]
use windows::core::w;
#[cfg(windows)]
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, IsWindowVisible, SendMessageTimeoutW, ShowWindow,
    SMTO_ABORTIFHUNG, SW_HIDE, SW_SHOW, WM_COMMAND,
};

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
    let Some((_, listview)) = locate_desktop_views() else {
        return false;
    };
    unsafe { !IsWindowVisible(listview).as_bool() }
}

#[cfg(not(windows))]
pub fn are_desktop_icons_hidden() -> bool {
    false
}

/// Shows (`hidden = false`) or hides (`hidden = true`) Windows desktop icons natively.
#[cfg(windows)]
pub fn set_desktop_icons_hidden(hidden: bool) -> Result<(), String> {
    let Some((defview, listview)) = locate_desktop_views() else {
        return Err("Could not locate Windows desktop SHELLDLL_DefView / SysListView32".into());
    };
    let currently_hidden = unsafe { !IsWindowVisible(listview).as_bool() };
    if currently_hidden == hidden {
        return Ok(());
    }

    // Explorer native command 0x7402 toggles desktop icon visibility cleanly and updates desktop context menu state.
    unsafe {
        let _ = SendMessageTimeoutW(
            defview,
            WM_COMMAND,
            WPARAM(0x7402),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            500,
            None,
        );
        if !IsWindowVisible(listview).as_bool() != hidden {
            let _ = ShowWindow(listview, if hidden { SW_HIDE } else { SW_SHOW });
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
