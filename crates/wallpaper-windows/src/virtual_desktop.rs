//! Windows virtual desktop state + switching without undocumented COM interfaces.
//!
//! Explorer persists the ordered desktop list and the active desktop in
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops`:
//! - `VirtualDesktopIDs` (`REG_BINARY`, `count * 16` bytes of GUIDs)
//! - `CurrentVirtualDesktop` (`REG_BINARY`, 16 bytes)
//!
//! Reading those values gives a stable, cheap (no COM, no extra process) indicator.
//! Switching is performed by synthesising the same `Win+Ctrl+Left/Right` hotkeys the
//! shell listens to, which works across Windows 10 and 11 builds.

/// Snapshot of the Windows virtual desktop strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VirtualDesktopState {
    /// 0-based index of the active desktop.
    pub index: u8,
    /// Total number of desktops (always at least 1).
    pub count: u8,
}

impl VirtualDesktopState {
    /// Human-readable label such as `Desktop 2 of 4`.
    pub fn label(&self) -> String {
        format!("Desktop {} of {}", self.index as u16 + 1, self.count.max(1))
    }

    /// Clamped target index after moving by `delta` desktops.
    pub fn shifted(&self, delta: i32) -> u8 {
        let count = self.count.max(1) as i32;
        (self.index as i32 + delta).clamp(0, count - 1) as u8
    }
}

/// Parses the raw registry values into a [`VirtualDesktopState`].
///
/// `ids` is the concatenated GUID list, `current` is the active desktop GUID.
/// Returns `None` when the data is malformed or the active GUID is not in the list.
pub fn parse_virtual_desktop_state(ids: &[u8], current: &[u8]) -> Option<VirtualDesktopState> {
    if current.len() != 16 || ids.is_empty() || !ids.len().is_multiple_of(16) {
        return None;
    }
    let count = (ids.len() / 16).min(u8::MAX as usize) as u8;
    let index = ids
        .as_chunks::<16>()
        .0
        .iter()
        .position(|chunk| chunk.as_slice() == current)
        .map(|i| i.min(u8::MAX as usize) as u8)?;
    Some(VirtualDesktopState { index, count })
}

/// Computes the direction and repeat count needed to move from `current` to `target`.
/// Returns `None` when the target is the same or out of range.
pub fn switch_plan(current: VirtualDesktopState, target: u8) -> Option<(bool, usize)> {
    if target >= current.count.max(1) || target == current.index {
        return None;
    }
    let right = target > current.index;
    let steps = target.abs_diff(current.index) as usize;
    Some((right, steps))
}

#[cfg(windows)]
mod imp {
    use super::{parse_virtual_desktop_state, switch_plan, VirtualDesktopState};
    use windows::core::w;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        VIRTUAL_KEY, VK_CONTROL, VK_LEFT, VK_LWIN, VK_RIGHT,
    };

    const VIRTUAL_DESKTOPS_KEY: windows::core::PCWSTR =
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops");

    fn read_binary_value(name: windows::core::PCWSTR, buf: &mut [u8]) -> Option<usize> {
        let mut size = buf.len() as u32;
        let err = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                VIRTUAL_DESKTOPS_KEY,
                name,
                RRF_RT_REG_BINARY,
                None,
                Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                Some(&mut size),
            )
        };
        if err == ERROR_SUCCESS && size > 0 {
            Some(size as usize)
        } else {
            None
        }
    }

    pub fn query_virtual_desktop() -> Option<VirtualDesktopState> {
        let mut ids = [0u8; 64 * 16];
        let ids_len = read_binary_value(w!("VirtualDesktopIDs"), &mut ids)?;
        let mut current = [0u8; 16];
        let cur_len = read_binary_value(w!("CurrentVirtualDesktop"), &mut current)?;
        if cur_len != 16 {
            return None;
        }
        parse_virtual_desktop_state(&ids[..ids_len], &current)
    }

    fn key_input(vk: VIRTUAL_KEY, up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        KEYBD_EVENT_FLAGS(0)
                    },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn send_win_ctrl_arrow(right: bool) -> bool {
        let arrow = if right { VK_RIGHT } else { VK_LEFT };
        // Press Win+Ctrl, tap the arrow, then release in reverse order.
        let inputs = [
            key_input(VK_LWIN, false),
            key_input(VK_CONTROL, false),
            key_input(arrow, false),
            key_input(arrow, true),
            key_input(VK_CONTROL, true),
            key_input(VK_LWIN, true),
        ];
        let sent = unsafe {
            SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) as usize
        };
        sent == inputs.len()
    }

    pub fn switch_virtual_desktop(delta: i32) -> bool {
        if delta == 0 {
            return false;
        }
        let right = delta > 0;
        let mut ok = true;
        for _ in 0..delta.unsigned_abs() {
            ok &= send_win_ctrl_arrow(right);
        }
        ok
    }

    pub fn select_virtual_desktop(target: u8) -> bool {
        let Some(current) = query_virtual_desktop() else {
            return false;
        };
        let Some((right, steps)) = switch_plan(current, target) else {
            return false;
        };
        let mut ok = true;
        for _ in 0..steps {
            ok &= send_win_ctrl_arrow(right);
        }
        ok
    }
}

#[cfg(windows)]
pub fn query_virtual_desktop() -> Option<VirtualDesktopState> {
    imp::query_virtual_desktop()
}

#[cfg(not(windows))]
pub fn query_virtual_desktop() -> Option<VirtualDesktopState> {
    None
}

#[cfg(windows)]
pub fn switch_virtual_desktop(delta: i32) -> bool {
    imp::switch_virtual_desktop(delta)
}

#[cfg(not(windows))]
pub fn switch_virtual_desktop(_delta: i32) -> bool {
    false
}

#[cfg(windows)]
pub fn select_virtual_desktop(target: u8) -> bool {
    imp::select_virtual_desktop(target)
}

#[cfg(not(windows))]
pub fn select_virtual_desktop(_target: u8) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guid(tag: u8) -> [u8; 16] {
        let mut g = [0u8; 16];
        g[0] = tag;
        g[15] = tag.wrapping_mul(3);
        g
    }

    #[test]
    fn parses_active_desktop_from_registry_blob() {
        let mut ids = Vec::new();
        for tag in 1..=4u8 {
            ids.extend_from_slice(&guid(tag));
        }
        let state = parse_virtual_desktop_state(&ids, &guid(3)).expect("state");
        assert_eq!(state.index, 2);
        assert_eq!(state.count, 4);
        assert_eq!(state.label(), "Desktop 3 of 4");
    }

    #[test]
    fn rejects_malformed_blobs_and_unknown_current() {
        assert!(parse_virtual_desktop_state(&[], &guid(1)).is_none());
        assert!(parse_virtual_desktop_state(&[0u8; 15], &guid(1)).is_none());
        assert!(parse_virtual_desktop_state(&guid(1), &[0u8; 8]).is_none());
        // Current GUID not present in the list.
        assert!(parse_virtual_desktop_state(&guid(1), &guid(9)).is_none());
    }

    #[test]
    fn computes_switch_plan_and_clamps_shift() {
        let state = VirtualDesktopState { index: 1, count: 4 };
        assert_eq!(state.shifted(-5), 0);
        assert_eq!(state.shifted(10), 3);
        assert_eq!(switch_plan(state, 3), Some((true, 2)));
        assert_eq!(switch_plan(state, 0), Some((false, 1)));
        assert_eq!(switch_plan(state, 1), None);
        assert_eq!(switch_plan(state, 4), None);
    }
}
