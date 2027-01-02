//! Native Win32 wallpaper window implementation.
//!
//! Creates borderless child windows attached directly into the Windows desktop host
//! (`WorkerW` or `Progman`), properly sized to monitor geometry, rendered with a clean
//! solid background and monitor diagnostics, without stealing keyboard focus or
//! interfering with taskbar / desktop icon interaction.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum WindowError {
    #[error("wallpaper window creation is only supported on Windows")]
    UnsupportedPlatform,
    #[error("failed to register Win32 window class: {0}")]
    ClassRegistrationFailed(String),
    #[error("failed to create Win32 window: {0}")]
    WindowCreationFailed(String),
    #[error("Windows API error: {0}")]
    ApiError(String),
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tracing::{debug, info};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateSolidBrush, DeleteDC,
        DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, InvalidateRect, ReleaseDC,
        SelectObject, SetBkMode, SetTextColor, UpdateWindow, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, DT_CENTER, DT_NOPREFIX, DT_VCENTER, DT_WORDBREAK, HBITMAP, HBRUSH, HDC,
        PAINTSTRUCT, SRCCOPY, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowLongPtrW, IsWindow,
        RegisterClassExW, SetWindowLongPtrW, SetWindowPos, ShowWindow, CS_DBLCLKS, GWLP_USERDATA,
        GWL_EXSTYLE, GWL_STYLE, HWND_BOTTOM, MA_NOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, WM_DESTROY,
        WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_MOUSEACTIVATE, WM_PAINT, WM_SETFOCUS, WNDCLASSEXW,
        WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
        WS_VISIBLE,
    };

    const WINDOW_CLASS_NAME: PCWSTR = w!("RustWallpaperWindow");
    static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

    struct WindowCustomData {
        device_name: String,
        width: u32,
        height: u32,
        is_primary: bool,
        brush: HBRUSH,
        static_bitmap: Option<(HBITMAP, i32, i32)>,
    }

    unsafe extern "system" fn wallpaper_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_ERASEBKGND => {
                // Prevent background erase flicker
                LRESULT(1)
            }
            WM_MOUSEACTIVATE => {
                // Do not activate or steal focus when clicked
                LRESULT(MA_NOACTIVATE as isize)
            }
            WM_LBUTTONDBLCLK => {
                // If desktop icons are hidden and the user double-clicks the wallpaper,
                // restore them off the window procedure thread so Explorer isn't blocked.
                if crate::desktop_icons::are_desktop_icons_hidden() {
                    std::thread::spawn(|| {
                        let _ = crate::desktop_icons::set_desktop_icons_hidden(false);
                    });
                }
                LRESULT(0)
            }
            WM_SETFOCUS => {
                // Do not retain focus
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc: HDC = BeginPaint(hwnd, &mut ps);

                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowCustomData;
                if !ptr.is_null() {
                    let data = &*ptr;
                    let mut client_rect = RECT::default();
                    let _ = GetClientRect(hwnd, &mut client_rect);

                    if let Some((hbmp, bw, bh)) = data.static_bitmap {
                        let mem_dc = CreateCompatibleDC(hdc);
                        if !mem_dc.0.is_null() {
                            let old = SelectObject(mem_dc, hbmp);
                            let _ = BitBlt(hdc, 0, 0, bw, bh, mem_dc, 0, 0, SRCCOPY);
                            SelectObject(mem_dc, old);
                            let _ = DeleteDC(mem_dc);
                        }
                    } else {
                        // Fill background
                        FillRect(hdc, &client_rect, data.brush);

                        // Render monitor identification overlay
                        SetBkMode(hdc, TRANSPARENT);
                        SetTextColor(hdc, COLORREF(0x00E2E8F0)); // Light slate

                        let primary_tag = if data.is_primary { " (Primary)" } else { "" };
                        let banner = format!(
                            "Rust Wallpaper Engine\nMonitor: {}{}\nResolution: {} x {}\nAttached behind desktop icons",
                            data.device_name, primary_tag, data.width, data.height
                        );

                        let mut wide_text: Vec<u16> =
                            banner.encode_utf16().chain(std::iter::once(0)).collect();
                        let text_len = wide_text.len().saturating_sub(1);
                        let mut text_rect = client_rect;
                        DrawTextW(
                            hdc,
                            &mut wide_text[..text_len],
                            &mut text_rect,
                            DT_CENTER | DT_VCENTER | DT_WORDBREAK | DT_NOPREFIX,
                        );
                    }
                }

                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_DESTROY => {
                let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut WindowCustomData;
                if !ptr.is_null() {
                    let mut boxed = Box::from_raw(ptr);
                    if let Some((hbmp, _, _)) = boxed.static_bitmap.take() {
                        let _ = DeleteObject(hbmp);
                    }
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn ensure_window_class() -> Result<(), WindowError> {
        if CLASS_REGISTERED.load(Ordering::Acquire) {
            return Ok(());
        }

        unsafe {
            let hinstance = GetModuleHandleW(PCWSTR::null())
                .map_err(|e| WindowError::ClassRegistrationFailed(e.to_string()))?;

            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS,
                lpfnWndProc: Some(wallpaper_wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance.into(),
                hIcon: windows::Win32::UI::WindowsAndMessaging::HICON::default(),
                hCursor: windows::Win32::UI::WindowsAndMessaging::HCURSOR::default(),
                hbrBackground: HBRUSH::default(),
                lpszMenuName: PCWSTR::null(),
                lpszClassName: WINDOW_CLASS_NAME,
                hIconSm: windows::Win32::UI::WindowsAndMessaging::HICON::default(),
            };

            let atom = RegisterClassExW(&wc);
            if atom == 0 {
                let err = windows::core::Error::from_win32();
                // If the class already exists, that's fine
                if err.code().0 != (0x80070582u32 as i32) && err.code().0 != 1410 {
                    return Err(WindowError::ClassRegistrationFailed(err.to_string()));
                }
            }
        }

        CLASS_REGISTERED.store(true, Ordering::Release);
        Ok(())
    }

    /// An active native desktop wallpaper window.
    pub struct WallpaperWindow {
        pub hwnd: HWND,
        pub host_hwnd: HWND,
        pub insert_after_hwnd: HWND,
        pub device_name: String,
        pub client_x: i32,
        pub client_y: i32,
        pub width: u32,
        pub height: u32,
        pub is_primary: bool,
        brush: HBRUSH,
    }

    impl WallpaperWindow {
        #[inline]
        fn effective_insert_after(&self) -> HWND {
            if self.insert_after_hwnd.0.is_null() {
                HWND_BOTTOM
            } else {
                self.insert_after_hwnd
            }
        }

        /// Creates and attaches a borderless wallpaper window directly into `host_hwnd`.
        #[allow(clippy::too_many_arguments)] // Mirrors Win32 window geometry and host parameters.
        pub fn create(
            host_hwnd: HWND,
            device_name: String,
            client_x: i32,
            client_y: i32,
            width: u32,
            height: u32,
            is_primary: bool,
            bg_color: COLORREF,
        ) -> Result<Self, WindowError> {
            Self::create_with_insert_after(
                host_hwnd,
                HWND_BOTTOM,
                device_name,
                client_x,
                client_y,
                width,
                height,
                is_primary,
                bg_color,
            )
        }

        /// Creates a borderless wallpaper window targeting `host_hwnd` with an explicit Z-order sibling.
        #[allow(clippy::too_many_arguments)] // Mirrors Win32 window geometry and host parameters.
        pub fn create_with_insert_after(
            host_hwnd: HWND,
            insert_after_hwnd: HWND,
            device_name: String,
            client_x: i32,
            client_y: i32,
            width: u32,
            height: u32,
            is_primary: bool,
            bg_color: COLORREF,
        ) -> Result<Self, WindowError> {
            crate::desktop_host::ensure_interactive_desktop();
            ensure_window_class()?;

            let brush = unsafe { CreateSolidBrush(bg_color) };

            let custom_data = Box::new(WindowCustomData {
                device_name: device_name.clone(),
                width,
                height,
                is_primary,
                brush,
                static_bitmap: None,
            });

            let hinstance = unsafe {
                GetModuleHandleW(PCWSTR::null())
                    .map_err(|e| WindowError::WindowCreationFailed(e.to_string()))?
            };

            // Create a borderless popup window first, then attach via SetParent.
            // Direct WS_CHILD creation into cross-process WorkerW prevents MPV's Win32/DirectX
            // windowing subsystem from attaching its surface. Reparenting via SetParent enables
            // full child embedding behind desktop icons while allowing MPV to render smoothly.
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    WINDOW_CLASS_NAME,
                    w!("Rust Wallpaper"),
                    WS_POPUP | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                    client_x,
                    client_y,
                    width as i32,
                    height as i32,
                    HWND::default(),
                    windows::Win32::UI::WindowsAndMessaging::HMENU::default(),
                    hinstance,
                    None,
                )
                .map_err(|e| WindowError::WindowCreationFailed(e.to_string()))?
            };

            let data_ptr = Box::into_raw(custom_data);
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, data_ptr as isize);
                // Keep as a top-level popup initially so MPV's process can attach its child window
                // via CreateWindowEx without violating Win32 cross-process child restrictions.
                // It is then attached to WorkerW via `attach_to_host()` after MPV attaches.
                let _ = SetWindowPos(
                    hwnd,
                    HWND_BOTTOM,
                    client_x,
                    client_y,
                    width as i32,
                    height as i32,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }

            info!(
                hwnd = format_args!("0x{:X}", hwnd.0 as isize),
                device = %device_name,
                x = client_x,
                y = client_y,
                width = width,
                height = height,
                primary = is_primary,
                "Wallpaper window attached to desktop host"
            );

            let insert_after = if insert_after_hwnd.0.is_null() {
                HWND_BOTTOM
            } else {
                insert_after_hwnd
            };

            let win = WallpaperWindow {
                hwnd,
                host_hwnd,
                insert_after_hwnd: insert_after,
                device_name,
                client_x,
                client_y,
                width,
                height,
                is_primary,
                brush,
            };

            Ok(win)
        }

        /// Checks if an embedded child window (such as MPV's render surface) has been created inside this window.
        pub fn has_child_window(&self) -> bool {
            self.find_child_hwnd().is_some()
        }

        /// Checks if the Win32 window handle is currently valid.
        ///
        /// # Win32 Semantics and Limits
        /// `IsWindow` verifies that the HWND identifies an existing window at the moment of the check.
        /// Callers should note:
        /// 1. Windows can asynchronously destroy windows if a parent (`WorkerW` or Explorer) exits or crashes.
        /// 2. `IsWindow` is a point-in-time check and does not eliminate check-then-act concurrency races.
        /// 3. In destruction and cleanup paths, `IsWindow` is used to skip `DestroyWindow` and `InvalidateRect`
        ///    on handles already reaped by the OS, avoiding spurious Win32 errors.
        pub fn is_valid(&self) -> bool {
            unsafe { IsWindow(self.hwnd).as_bool() }
        }

        /// Safely destroys the Win32 window and releases associated GDI resources.
        ///
        /// Idempotent and safe to invoke multiple times or prior to drop.
        pub fn destroy(&mut self) {
            debug!(
                hwnd = format_args!("0x{:X}", self.hwnd.0 as isize),
                device = %self.device_name,
                "Cleaning up wallpaper window"
            );
            unsafe {
                // 1. Check IsWindow(self.hwnd) before calling DestroyWindow.
                // Skip destruction when the HWND is already invalid (e.g. destroyed by Explorer/OS).
                if IsWindow(self.hwnd).as_bool() {
                    let _ = DestroyWindow(self.hwnd);
                } else {
                    debug!(
                        hwnd = format_args!("0x{:X}", self.hwnd.0 as isize),
                        device = %self.device_name,
                        "Skipping DestroyWindow on already-invalid HWND"
                    );
                }
                self.hwnd = HWND::default();

                // 2. Always release the owned GDI brush exactly once.
                if !self.brush.0.is_null() {
                    let _ = DeleteObject(self.brush);
                    self.brush = windows::Win32::Graphics::Gdi::HBRUSH::default();
                }

                // 3. Check IsWindow(self.host_hwnd) before calling InvalidateRect.
                if IsWindow(self.host_hwnd).as_bool() {
                    let _ = InvalidateRect(self.host_hwnd, None, true);
                }
                self.host_hwnd = HWND::default();
            }
        }

        /// Returns the first child window handle inside this window if one exists.
        pub fn find_child_hwnd(&self) -> Option<HWND> {
            unsafe {
                let child = windows::Win32::UI::WindowsAndMessaging::FindWindowExW(
                    self.hwnd,
                    HWND::default(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                );
                match child {
                    Ok(h) if !h.0.is_null() => Some(h),
                    _ => None,
                }
            }
        }

        /// Retrieves the Win32 window class name for a given HWND.
        pub fn get_window_class(hwnd: HWND) -> Option<String> {
            let mut buf = [0u16; 256];
            unsafe {
                let len = windows::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd, &mut buf);
                if len > 0 {
                    Some(String::from_utf16_lossy(&buf[..len as usize]))
                } else {
                    None
                }
            }
        }

        /// Retrieves the current window style (GWL_STYLE).
        pub fn get_style(&self) -> u32 {
            unsafe { GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32 }
        }

        /// Retrieves the current extended window style (GWL_EXSTYLE).
        pub fn get_ex_style(&self) -> u32 {
            unsafe { GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32 }
        }

        /// Attaches this window to the desktop host (behind icons in WorkerW).
        /// Transitions style from WS_POPUP to WS_CHILD and reparents to host_hwnd.
        pub fn attach_to_host(&self) -> Result<(), WindowError> {
            unsafe {
                // 1. Clear WS_POPUP and set WS_CHILD before SetParent (per Win32 docs)
                let mut style = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32;
                style &= !WS_POPUP.0;
                style |= WS_CHILD.0;
                windows::Win32::Foundation::SetLastError(windows::Win32::Foundation::WIN32_ERROR(
                    0,
                ));
                let prev_style = SetWindowLongPtrW(self.hwnd, GWL_STYLE, style as isize);
                if prev_style == 0 {
                    let err = windows::Win32::Foundation::GetLastError();
                    if err.0 != 0 {
                        return Err(WindowError::ApiError(format!(
                            "SetWindowLongPtrW (GWL_STYLE -> WS_CHILD) failed: {err:?}"
                        )));
                    }
                }

                // 2. Reparent to WorkerW host
                windows::Win32::UI::WindowsAndMessaging::SetParent(self.hwnd, self.host_hwnd)
                    .map_err(|e| {
                        WindowError::ApiError(format!(
                            "SetParent to host 0x{:X} failed: {e}",
                            self.host_hwnd.0 as usize
                        ))
                    })?;

                // 3. Apply frame refresh and ensure proper z-order (behind SHELLDLL_DefView on Raised Desktop, else HWND_BOTTOM)
                SetWindowPos(
                    self.hwnd,
                    self.effective_insert_after(),
                    self.client_x,
                    self.client_y,
                    self.width as i32,
                    self.height as i32,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
                )
                .map_err(|e| WindowError::ApiError(format!("SetWindowPos failed: {e}")))?;

                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = InvalidateRect(self.hwnd, None, true);
                Ok(())
            }
        }

        /// Detaches this window from WorkerW, turning it into an unowned top-level popup.
        /// Transitions style from WS_CHILD to WS_POPUP and reparents to desktop top-level.
        pub fn detach_from_host(&self) -> Result<(), WindowError> {
            unsafe {
                // 1. Clear WS_CHILD and restore WS_POPUP before SetParent
                let mut style = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32;
                style &= !WS_CHILD.0;
                style |= WS_POPUP.0;
                windows::Win32::Foundation::SetLastError(windows::Win32::Foundation::WIN32_ERROR(
                    0,
                ));
                let prev_style = SetWindowLongPtrW(self.hwnd, GWL_STYLE, style as isize);
                if prev_style == 0 {
                    let err = windows::Win32::Foundation::GetLastError();
                    if err.0 != 0 {
                        return Err(WindowError::ApiError(format!(
                            "SetWindowLongPtrW (GWL_STYLE -> WS_POPUP) failed: {err:?}"
                        )));
                    }
                }

                // 2. Reparent to NULL (top-level)
                windows::Win32::UI::WindowsAndMessaging::SetParent(self.hwnd, HWND::default())
                    .map_err(|e| {
                        WindowError::ApiError(format!("SetParent to desktop top-level failed: {e}"))
                    })?;

                // 3. Apply frame refresh
                SetWindowPos(
                    self.hwnd,
                    HWND_BOTTOM,
                    self.client_x,
                    self.client_y,
                    self.width as i32,
                    self.height as i32,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
                )
                .map_err(|e| WindowError::ApiError(format!("SetWindowPos failed: {e}")))?;

                let _ = InvalidateRect(self.hwnd, None, true);
                Ok(())
            }
        }

        /// Updates the window geometry (e.g. following display resolution changes).
        pub fn update_geometry(&mut self, client_x: i32, client_y: i32, width: u32, height: u32) {
            self.client_x = client_x;
            self.client_y = client_y;
            self.width = width;
            self.height = height;

            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    self.effective_insert_after(),
                    client_x,
                    client_y,
                    width as i32,
                    height as i32,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = InvalidateRect(self.hwnd, None, true);
            }
        }

        /// Hides the wallpaper window without destroying it.
        pub fn hide(&self) {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }

        /// Shows the wallpaper window while preserving its Z-order behind desktop icons.
        pub fn show(&self) {
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    self.effective_insert_after(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }

        /// Renders a static raster image directly onto the Win32 window via a pre-scaled DIB,
        /// avoiding the memory and GPU overhead of spawning an MPV process.
        pub fn set_static_image(
            &mut self,
            path: &std::path::Path,
            scale_mode: wallpaper_core::WallpaperScaleMode,
            rotation: u32,
        ) -> Result<u64, WindowError> {
            let target_w = self.width.max(1);
            let target_h = self.height.max(1);

            let mut img = image::open(path).map_err(|e| {
                WindowError::ApiError(format!("failed to decode image '{}': {e}", path.display()))
            })?;
            let orig_dims = (img.width(), img.height());
            let effective_mode = wallpaper_core::resolve_effective_scale_mode(
                scale_mode,
                Some(orig_dims),
                rotation,
                (target_w, target_h),
            );
            img = match rotation % 360 {
                90 => img.rotate90(),
                180 => img.rotate180(),
                270 => img.rotate270(),
                _ => img,
            };

            let filter = image::imageops::FilterType::Lanczos3;
            let rgba = if img.width() == target_w && img.height() == target_h {
                // Exact 1:1 native match after lossless rotation: avoid resampling completely.
                img.to_rgba8()
            } else {
                match effective_mode {
                    wallpaper_core::WallpaperScaleMode::Fill => {
                        img.resize_to_fill(target_w, target_h, filter).to_rgba8()
                    }
                    wallpaper_core::WallpaperScaleMode::Fit
                    | wallpaper_core::WallpaperScaleMode::AutoFit => {
                        let fitted = img.resize(target_w, target_h, filter).to_rgba8();
                        let mut canvas = image::RgbaImage::from_pixel(
                            target_w,
                            target_h,
                            image::Rgba([10, 11, 14, 255]),
                        );
                        let x = (target_w.saturating_sub(fitted.width())) / 2;
                        let y = (target_h.saturating_sub(fitted.height())) / 2;
                        image::imageops::overlay(&mut canvas, &fitted, x as i64, y as i64);
                        canvas
                    }
                    wallpaper_core::WallpaperScaleMode::Stretch => {
                        img.resize_exact(target_w, target_h, filter).to_rgba8()
                    }
                }
            };

            let mut bgra = rgba.into_raw();
            for px in bgra.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }

            let mem_bytes = bgra.len() as u64;
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: target_w as i32,
                    biHeight: -(target_h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            unsafe {
                let screen_dc = GetDC(HWND::default());
                let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
                let dib_res =
                    CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0);
                let _ = ReleaseDC(HWND::default(), screen_dc);
                let hbitmap = dib_res
                    .map_err(|e| WindowError::ApiError(format!("CreateDIBSection failed: {e}")))?;
                if hbitmap.0.is_null() || bits_ptr.is_null() {
                    return Err(WindowError::ApiError(
                        "CreateDIBSection returned null bitmap".into(),
                    ));
                }
                std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits_ptr as *mut u8, bgra.len());

                let ptr = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut WindowCustomData;
                if !ptr.is_null() {
                    let data = &mut *ptr;
                    if let Some((old_bmp, _, _)) = data.static_bitmap.take() {
                        let _ = DeleteObject(old_bmp);
                    }
                    data.static_bitmap = Some((hbitmap, target_w as i32, target_h as i32));
                } else {
                    let _ = DeleteObject(hbitmap);
                }
                let _ = InvalidateRect(self.hwnd, None, false);
                let _ = UpdateWindow(self.hwnd);
            }

            Ok(mem_bytes)
        }

        /// Clears any static image DIB and restores the default background paint.
        pub fn clear_static_image(&mut self) {
            unsafe {
                let ptr = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut WindowCustomData;
                if !ptr.is_null() {
                    let data = &mut *ptr;
                    if let Some((old_bmp, _, _)) = data.static_bitmap.take() {
                        let _ = DeleteObject(old_bmp);
                    }
                }
                let _ = InvalidateRect(self.hwnd, None, false);
                let _ = UpdateWindow(self.hwnd);
            }
        }
    }

    impl Drop for WallpaperWindow {
        fn drop(&mut self) {
            self.destroy();
        }
    }
}

#[cfg(windows)]
pub use platform::WallpaperWindow;

#[cfg(not(windows))]
pub struct WallpaperWindow {
    pub hwnd: isize,
    pub device_name: String,
    pub client_x: i32,
    pub client_y: i32,
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
}

#[cfg(not(windows))]
impl WallpaperWindow {
    pub fn update_geometry(&mut self, client_x: i32, client_y: i32, width: u32, height: u32) {
        self.client_x = client_x;
        self.client_y = client_y;
        self.width = width;
        self.height = height;
    }

    pub fn attach_to_host(&self) -> Result<(), WindowError> {
        Ok(())
    }

    pub fn detach_from_host(&self) -> Result<(), WindowError> {
        Ok(())
    }

    pub fn get_style(&self) -> u32 {
        0
    }

    pub fn get_ex_style(&self) -> u32 {
        0
    }

    pub fn has_child_window(&self) -> bool {
        false
    }

    pub fn is_valid(&self) -> bool {
        false
    }

    pub fn destroy(&mut self) {}
    pub fn hide(&self) {}
    pub fn show(&self) {}
}
