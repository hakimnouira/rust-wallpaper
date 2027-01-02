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
                for _ in 0..10 {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    if IsWindowVisible(listview).as_bool() {
                        break;
                    }
                }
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
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            if !IsWindowVisible(listview).as_bool() {
                break;
            }
        }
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

/// Saved screen coordinate of a single Windows desktop icon (`SysListView32` item).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopIconPosition {
    pub label: String,
    pub x: i32,
    pub y: i32,
}

/// Returns `(label, x, y)` entries whose current position differs from `saved` by more than `tolerance` px.
pub fn diff_icon_positions(
    saved: &[DesktopIconPosition],
    current: &[DesktopIconPosition],
    tolerance: i32,
) -> Vec<DesktopIconPosition> {
    let mut out = Vec::new();
    for target in saved {
        if let Some(cur) = current.iter().find(|c| c.label == target.label) {
            if (cur.x - target.x).abs() > tolerance || (cur.y - target.y).abs() > tolerance {
                out.push(target.clone());
            }
        }
    }
    out
}

#[cfg(windows)]
mod positions {
    use super::{locate_desktop_views, DesktopIconPosition};
    use std::ffi::c_void;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, LPARAM, POINT, WPARAM};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, GetWindowThreadProcessId, SendMessageTimeoutW, GWL_STYLE, SMTO_ABORTIFHUNG,
    };

    const LVM_FIRST: u32 = 0x1000;
    const LVM_GETITEMCOUNT: u32 = LVM_FIRST + 4;
    const LVM_SETITEMPOSITION: u32 = LVM_FIRST + 15;
    const LVM_GETITEMPOSITION: u32 = LVM_FIRST + 16;
    const LVM_GETITEMTEXTW: u32 = LVM_FIRST + 115;
    const LVS_AUTOARRANGE: u32 = 0x0100;
    const MEM_COMMIT: u32 = 0x1000;
    const MEM_RESERVE: u32 = 0x2000;
    const MEM_RELEASE: u32 = 0x8000;
    const PAGE_READWRITE: u32 = 0x04;

    #[repr(C)]
    #[derive(Default)]
    struct LvItemW {
        mask: u32,
        i_item: i32,
        i_sub_item: i32,
        state: u32,
        state_mask: u32,
        psz_text: u64,
        cch_text_max: i32,
        i_image: i32,
        l_param: isize,
        i_indent: i32,
        i_group_id: i32,
        c_columns: u32,
        pu_columns: u64,
        pi_col_fmt: u64,
        i_group: i32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn VirtualAllocEx(
            h_process: HANDLE,
            lp_address: *const c_void,
            dw_size: usize,
            fl_allocation_type: u32,
            fl_protect: u32,
        ) -> *mut c_void;
        fn VirtualFreeEx(
            h_process: HANDLE,
            lp_address: *mut c_void,
            dw_size: usize,
            dw_free_type: u32,
        ) -> i32;
        fn ReadProcessMemory(
            h_process: HANDLE,
            lp_base_address: *const c_void,
            lp_buffer: *mut c_void,
            n_size: usize,
            lp_number_of_bytes_read: *mut usize,
        ) -> i32;
        fn WriteProcessMemory(
            h_process: HANDLE,
            lp_base_address: *mut c_void,
            lp_buffer: *const c_void,
            n_size: usize,
            lp_number_of_bytes_written: *mut usize,
        ) -> i32;
    }

    struct RemoteBuf {
        proc_h: HANDLE,
        ptr: *mut c_void,
    }

    impl Drop for RemoteBuf {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                unsafe {
                    let _ = VirtualFreeEx(self.proc_h, self.ptr, 0, MEM_RELEASE);
                }
                self.ptr = std::ptr::null_mut();
            }
        }
    }

    struct ProcHandle(HANDLE);
    impl Drop for ProcHandle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn make_lparam(x: i32, y: i32) -> LPARAM {
        let lo = (x as u16) as usize;
        let hi = ((y as u16) as usize) << 16;
        LPARAM((lo | hi) as isize)
    }

    /// Snapshots all desktop icon labels and `(x, y)` coordinates from Explorer's `SysListView32`.
    /// Returns an empty vector if Auto Arrange is enabled or Explorer is unavailable.
    pub fn snapshot_desktop_icon_positions() -> Vec<DesktopIconPosition> {
        let Some((_defview, listview)) = locate_desktop_views() else {
            return Vec::new();
        };
        unsafe {
            let style = GetWindowLongW(listview, GWL_STYLE) as u32;
            if (style & LVS_AUTOARRANGE) != 0 {
                return Vec::new();
            }
            let mut count_res: usize = 0;
            let _ = SendMessageTimeoutW(
                listview,
                LVM_GETITEMCOUNT,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                500,
                Some(&mut count_res),
            );
            let count = count_res.min(1024) as i32;
            if count <= 0 {
                return Vec::new();
            }

            let mut pid: u32 = 0;
            GetWindowThreadProcessId(listview, Some(&mut pid));
            if pid == 0 {
                return Vec::new();
            }
            let Ok(proc_h) = OpenProcess(
                PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE,
                false,
                pid,
            ) else {
                return Vec::new();
            };
            let _proc_guard = ProcHandle(proc_h);

            const MAX_TEXT_CHARS: usize = 260;
            let lv_size = std::mem::size_of::<LvItemW>();
            let pt_size = std::mem::size_of::<POINT>();
            let txt_size = MAX_TEXT_CHARS * 2;
            let total = lv_size + pt_size + txt_size;
            let raw = VirtualAllocEx(
                proc_h,
                std::ptr::null(),
                total,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            );
            if raw.is_null() {
                return Vec::new();
            }
            let _remote_guard = RemoteBuf { proc_h, ptr: raw };
            let remote_pt = (raw as usize + lv_size) as *mut c_void;
            let remote_txt = (raw as usize + lv_size + pt_size) as u64;

            let mut out = Vec::with_capacity(count as usize);
            for idx in 0..count {
                let mut pos_ok: usize = 0;
                let _ = SendMessageTimeoutW(
                    listview,
                    LVM_GETITEMPOSITION,
                    WPARAM(idx as usize),
                    LPARAM(remote_pt as isize),
                    SMTO_ABORTIFHUNG,
                    300,
                    Some(&mut pos_ok),
                );
                if pos_ok == 0 {
                    continue;
                }
                let mut pt = POINT::default();
                let mut read = 0usize;
                if ReadProcessMemory(
                    proc_h,
                    remote_pt,
                    &mut pt as *mut _ as *mut c_void,
                    pt_size,
                    &mut read,
                ) == 0
                    || read != pt_size
                {
                    continue;
                }

                let item = LvItemW {
                    i_sub_item: 0,
                    psz_text: remote_txt,
                    cch_text_max: MAX_TEXT_CHARS as i32,
                    ..Default::default()
                };
                let mut written = 0usize;
                if WriteProcessMemory(
                    proc_h,
                    raw,
                    &item as *const _ as *const c_void,
                    lv_size,
                    &mut written,
                ) == 0
                    || written != lv_size
                {
                    continue;
                }
                let mut text_len_res: usize = 0;
                let _ = SendMessageTimeoutW(
                    listview,
                    LVM_GETITEMTEXTW,
                    WPARAM(idx as usize),
                    LPARAM(raw as isize),
                    SMTO_ABORTIFHUNG,
                    300,
                    Some(&mut text_len_res),
                );
                let mut text_buf = [0u16; MAX_TEXT_CHARS];
                let mut txt_read = 0usize;
                if ReadProcessMemory(
                    proc_h,
                    remote_txt as *const c_void,
                    text_buf.as_mut_ptr() as *mut c_void,
                    txt_size,
                    &mut txt_read,
                ) == 0
                {
                    continue;
                }
                let end = text_buf
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(text_buf.len());
                let label = String::from_utf16_lossy(&text_buf[..end]);
                if !label.is_empty() {
                    out.push(DesktopIconPosition {
                        label,
                        x: pt.x,
                        y: pt.y,
                    });
                }
            }
            out
        }
    }

    /// Restores desktop icon coordinates matching labels in `saved`. Returns how many icons moved.
    pub fn restore_desktop_icon_positions(saved: &[DesktopIconPosition]) -> usize {
        if saved.is_empty() {
            return 0;
        }
        let Some((_defview, listview)) = locate_desktop_views() else {
            return 0;
        };
        let current = snapshot_desktop_icon_positions();
        if current.is_empty() {
            return 0;
        }
        let mut restored = 0usize;
        for (idx, cur) in current.iter().enumerate() {
            if let Some(target) = saved.iter().find(|s| s.label == cur.label) {
                if (cur.x - target.x).abs() > 2 || (cur.y - target.y).abs() > 2 {
                    unsafe {
                        let _ = SendMessageTimeoutW(
                            listview,
                            LVM_SETITEMPOSITION,
                            WPARAM(idx),
                            make_lparam(target.x, target.y),
                            SMTO_ABORTIFHUNG,
                            300,
                            None,
                        );
                    }
                    restored += 1;
                }
            }
        }
        restored
    }
}

#[cfg(windows)]
pub use positions::{restore_desktop_icon_positions, snapshot_desktop_icon_positions};

#[cfg(not(windows))]
pub fn snapshot_desktop_icon_positions() -> Vec<DesktopIconPosition> {
    Vec::new()
}

#[cfg(not(windows))]
pub fn restore_desktop_icon_positions(_saved: &[DesktopIconPosition]) -> usize {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_icon_visibility_query_does_not_panic() {
        let _ = are_desktop_icons_hidden();
    }

    #[test]
    fn diff_icon_positions_respects_tolerance() {
        let saved = vec![
            DesktopIconPosition {
                label: "Trash".into(),
                x: 20,
                y: 20,
            },
            DesktopIconPosition {
                label: "Docs".into(),
                x: 20,
                y: 120,
            },
        ];
        let current = vec![
            DesktopIconPosition {
                label: "Trash".into(),
                x: 21,
                y: 19,
            },
            DesktopIconPosition {
                label: "Docs".into(),
                x: 400,
                y: 120,
            },
        ];
        let moved = diff_icon_positions(&saved, &current, 2);
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].label, "Docs");
    }
}
