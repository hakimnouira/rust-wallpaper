//! Native Windows `IDesktopWallpaper` static image engine.
//!
//! Applies static raster wallpapers (PNG/JPG/JPEG/BMP/WebP) directly through
//! Explorer's `IDesktopWallpaper` COM interface so they composite cleanly behind
//! `SHELLDLL_DefView` on Windows 10 and Windows 11 24H2/25H2 Raised Desktop with
//! 0 MB daemon RAM and 0% GPU/CPU usage.

use std::path::{Path, PathBuf};
use wallpaper_core::WallpaperScaleMode;

/// Converts an RGB triple `(r, g, b)` to a Win32 `COLORREF` (`0x00BBGGRR`).
pub fn rgb_to_colorref(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// Returns `true` if the image can be passed directly to `IDesktopWallpaper` without
/// decoding or re-encoding (native Explorer format + Fill + 0° rotation).
pub fn is_fast_path_eligible(
    image_path: &Path,
    scale_mode: WallpaperScaleMode,
    rotation: u32,
) -> bool {
    if !rotation.is_multiple_of(360) || scale_mode != WallpaperScaleMode::Fill {
        return false;
    }
    image_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "bmp"
            )
        })
}

/// Strips the Windows `\\?\` verbatim path prefix if present, since Explorer's
/// `IDesktopWallpaper::SetWallpaper` rejects verbatim-prefixed paths.
pub fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

/// Sanitizes a Windows monitor device name (e.g. `\\.\DISPLAY1`) into a safe
/// lowercase filename suffix (`display1`).
pub fn sanitize_device_name_for_cache(device: &str) -> String {
    let stripped = device.trim_start_matches(r"\\.\").trim_start_matches('\\');
    let cleaned: String = stripped
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "monitor".to_string()
    } else {
        cleaned
    }
}

/// Matches a target `(x, y, width, height)` monitor rectangle against a list of
/// `(left, top, right, bottom)` rectangles returned by `IDesktopWallpaper::GetMonitorRECT`.
pub fn match_monitor_rect_index(
    target: (i32, i32, u32, u32),
    rects: &[(i32, i32, i32, i32)],
) -> Option<usize> {
    if rects.is_empty() {
        return None;
    }
    let (tx, ty, tw, th) = target;
    let tr = tx + tw as i32;
    let tb = ty + th as i32;

    if let Some(exact) = rects
        .iter()
        .position(|&(l, t, r, b)| l == tx && t == ty && r == tr && b == tb)
    {
        return Some(exact);
    }

    if rects.len() == 1 {
        return Some(0);
    }

    // Fallback: pick the rect with smallest Manhattan distance on origin + size
    rects
        .iter()
        .enumerate()
        .min_by_key(|(_, &(l, t, r, b))| {
            (l - tx).abs() + (t - ty).abs() + (r - tr).abs() + (b - tb).abs()
        })
        .map(|(idx, _)| idx)
}

fn transformed_cache_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("RustWallpaper").join("thumbnails");
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("failed to create static wallpaper cache directory: {e}"))?;
    Ok(dir)
}

/// Decodes, rotates, and composites `image_path` onto an exact `target_w x target_h`
/// RGB PNG at `output_path` according to `scale_mode`.
pub fn render_transformed_static_image(
    image_path: &Path,
    target_w: u32,
    target_h: u32,
    scale_mode: WallpaperScaleMode,
    rotation: u32,
    output_path: &Path,
) -> Result<PathBuf, String> {
    let w = target_w.max(1);
    let h = target_h.max(1);

    let mut img = image::open(image_path)
        .map_err(|e| format!("failed to decode image '{}': {e}", image_path.display()))?;
    let orig_dims = (img.width(), img.height());
    let effective_mode =
        wallpaper_core::resolve_effective_scale_mode(scale_mode, Some(orig_dims), rotation, (w, h));
    img = match rotation % 360 {
        90 => img.rotate90(),
        180 => img.rotate180(),
        270 => img.rotate270(),
        _ => img,
    };

    let filter = image::imageops::FilterType::Lanczos3;
    let rgb = if img.width() == w && img.height() == h {
        // Exact 1:1 native match after lossless rotation: avoid resampling completely.
        img.to_rgb8()
    } else {
        match effective_mode {
            WallpaperScaleMode::Fill => img.resize_to_fill(w, h, filter).to_rgb8(),
            WallpaperScaleMode::Fit | WallpaperScaleMode::AutoFit => {
                let fitted = img.resize(w, h, filter).to_rgb8();
                let mut canvas = image::RgbImage::from_pixel(w, h, image::Rgb([10, 11, 14]));
                let x = (w.saturating_sub(fitted.width())) / 2;
                let y = (h.saturating_sub(fitted.height())) / 2;
                image::imageops::overlay(&mut canvas, &fitted, x as i64, y as i64);
                canvas
            }
            WallpaperScaleMode::Stretch => img.resize_exact(w, h, filter).to_rgb8(),
        }
    };

    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create cache parent directory: {e}"))?;
    }

    rgb.save_with_format(output_path, image::ImageFormat::Png)
        .map_err(|e| {
            format!(
                "failed to save transformed static wallpaper '{}': {e}",
                output_path.display()
            )
        })?;

    Ok(output_path.to_path_buf())
}

fn prepare_wallpaper_file(
    cache_key: &str,
    monitor_rect: (i32, i32, u32, u32),
    image_path: &Path,
    scale_mode: WallpaperScaleMode,
    rotation: u32,
) -> Result<PathBuf, String> {
    if is_fast_path_eligible(image_path, scale_mode, rotation) {
        let resolved =
            std::fs::canonicalize(image_path).unwrap_or_else(|_| image_path.to_path_buf());
        return Ok(strip_verbatim_prefix(&resolved));
    }

    let cache_dir = transformed_cache_dir()?;
    let output_path = cache_dir.join(format!("static_{cache_key}.png"));
    render_transformed_static_image(
        image_path,
        monitor_rect.2,
        monitor_rect.3,
        scale_mode,
        rotation,
        &output_path,
    )
}

#[cfg(windows)]
mod platform {
    use super::{match_monitor_rect_index, prepare_wallpaper_file, sanitize_device_name_for_cache};
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use wallpaper_core::WallpaperScaleMode;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper, DWPOS_FILL, DWPOS_SPAN};

    struct ComInitGuard {
        should_uninit: bool,
    }

    impl ComInitGuard {
        fn new() -> Result<Self, String> {
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            // S_OK (0) or S_FALSE (1) means we initialized COM on this thread and must uninitialize.
            // RPC_E_CHANGED_MODE (0x80010106) means COM is already initialized on this thread with
            // a different concurrency model — we can still use IDesktopWallpaper without uninitializing.
            if hr.is_ok() {
                Ok(Self {
                    should_uninit: true,
                })
            } else if hr == windows::Win32::Foundation::RPC_E_CHANGED_MODE {
                Ok(Self {
                    should_uninit: false,
                })
            } else {
                Err(format!("CoInitializeEx failed: 0x{:08X}", hr.0 as u32))
            }
        }
    }

    impl Drop for ComInitGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    struct CoTaskMemPwstr(PWSTR);

    impl CoTaskMemPwstr {
        fn as_pcwstr(&self) -> PCWSTR {
            PCWSTR(self.0 .0)
        }

        fn to_string_lossy(&self) -> String {
            if self.0 .0.is_null() {
                return String::new();
            }
            unsafe { self.0.to_string().unwrap_or_default() }
        }
    }

    impl Drop for CoTaskMemPwstr {
        fn drop(&mut self) {
            if !self.0 .0.is_null() {
                unsafe {
                    CoTaskMemFree(Some(self.0 .0 as *const c_void));
                }
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn find_monitor_id(
        wp: &IDesktopWallpaper,
        monitor_rect: (i32, i32, u32, u32),
    ) -> Result<CoTaskMemPwstr, String> {
        let count = unsafe { wp.GetMonitorDevicePathCount() }
            .map_err(|e| format!("GetMonitorDevicePathCount failed: {e}"))?;
        if count == 0 {
            return Err("IDesktopWallpaper reported 0 monitors".to_string());
        }

        let mut ids = Vec::with_capacity(count as usize);
        let mut rects = Vec::with_capacity(count as usize);

        for i in 0..count {
            let id = unsafe { wp.GetMonitorDevicePathAt(i) }
                .map_err(|e| format!("GetMonitorDevicePathAt({i}) failed: {e}"))?;
            let id_guard = CoTaskMemPwstr(id);
            let rect = unsafe { wp.GetMonitorRECT(id_guard.as_pcwstr()) }
                .map_err(|e| format!("GetMonitorRECT({i}) failed: {e}"))?;
            rects.push((rect.left, rect.top, rect.right, rect.bottom));
            ids.push(id_guard);
        }

        let matched_idx = match_monitor_rect_index(monitor_rect, &rects)
            .ok_or_else(|| "could not match monitor rectangle in IDesktopWallpaper".to_string())?;

        Ok(ids.swap_remove(matched_idx))
    }

    /// Applies a static image wallpaper to a specific monitor using Windows' native
    /// `IDesktopWallpaper` COM interface.
    pub fn apply_static_desktop_wallpaper(
        device: &str,
        monitor_rect: (i32, i32, u32, u32),
        image_path: &Path,
        scale_mode: WallpaperScaleMode,
        rotation: u32,
    ) -> Result<PathBuf, String> {
        let cache_key = sanitize_device_name_for_cache(device);
        let applied_path =
            prepare_wallpaper_file(&cache_key, monitor_rect, image_path, scale_mode, rotation)?;

        let _com = ComInitGuard::new()?;
        let wp: IDesktopWallpaper =
            unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
                .map_err(|e| format!("CoCreateInstance(DesktopWallpaper) failed: {e}"))?;

        let monitor_id = find_monitor_id(&wp, monitor_rect)?;
        let path_str = applied_path.to_string_lossy();
        let wide_path = to_wide_null(&path_str);

        unsafe {
            wp.SetWallpaper(monitor_id.as_pcwstr(), PCWSTR(wide_path.as_ptr()))
                .map_err(|e| format!("IDesktopWallpaper::SetWallpaper failed: {e}"))?;
            wp.SetPosition(DWPOS_FILL)
                .map_err(|e| format!("IDesktopWallpaper::SetPosition(DWPOS_FILL) failed: {e}"))?;
        }

        Ok(applied_path)
    }

    /// Applies a static image wallpaper spanned across all monitors using `IDesktopWallpaper`.
    pub fn apply_static_desktop_wallpaper_span(
        image_path: &Path,
        total_rect: (i32, i32, u32, u32),
    ) -> Result<PathBuf, String> {
        let applied_path =
            prepare_wallpaper_file("span", total_rect, image_path, WallpaperScaleMode::Fill, 0)?;

        let _com = ComInitGuard::new()?;
        let wp: IDesktopWallpaper =
            unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
                .map_err(|e| format!("CoCreateInstance(DesktopWallpaper) failed: {e}"))?;

        let path_str = applied_path.to_string_lossy();
        let wide_path = to_wide_null(&path_str);

        unsafe {
            wp.SetWallpaper(PCWSTR::null(), PCWSTR(wide_path.as_ptr()))
                .map_err(|e| format!("IDesktopWallpaper::SetWallpaper(span) failed: {e}"))?;
            wp.SetPosition(DWPOS_SPAN)
                .map_err(|e| format!("IDesktopWallpaper::SetPosition(DWPOS_SPAN) failed: {e}"))?;
        }

        Ok(applied_path)
    }

    /// Queries the active Windows desktop wallpaper path for the monitor matching `monitor_rect`.
    pub fn query_monitor_desktop_wallpaper(
        monitor_rect: (i32, i32, u32, u32),
    ) -> Result<String, String> {
        let _com = ComInitGuard::new()?;
        let wp: IDesktopWallpaper =
            unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
                .map_err(|e| format!("CoCreateInstance(DesktopWallpaper) failed: {e}"))?;
        let monitor_id = find_monitor_id(&wp, monitor_rect)?;
        let current = unsafe { wp.GetWallpaper(monitor_id.as_pcwstr()) }
            .map_err(|e| format!("IDesktopWallpaper::GetWallpaper failed: {e}"))?;
        Ok(CoTaskMemPwstr(current).to_string_lossy())
    }

    /// Sets the desktop fallback background color behind aspect-fit static wallpapers
    /// via `IDesktopWallpaper::SetBackgroundColor` so transitions/letterboxes never flash white.
    pub fn apply_desktop_background_color(r: u8, g: u8, b: u8) -> Result<(), String> {
        let _com = ComInitGuard::new()?;
        let wp: IDesktopWallpaper =
            unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
                .map_err(|e| format!("CoCreateInstance(DesktopWallpaper) failed: {e}"))?;
        let color = windows::Win32::Foundation::COLORREF(super::rgb_to_colorref(r, g, b));
        unsafe {
            wp.SetBackgroundColor(color)
                .map_err(|e| format!("IDesktopWallpaper::SetBackgroundColor failed: {e}"))
        }
    }
}

#[cfg(windows)]
pub use platform::{
    apply_desktop_background_color, apply_static_desktop_wallpaper,
    apply_static_desktop_wallpaper_span, query_monitor_desktop_wallpaper,
};

#[cfg(not(windows))]
pub fn apply_static_desktop_wallpaper(
    _device: &str,
    _monitor_rect: (i32, i32, u32, u32),
    _image_path: &Path,
    _scale_mode: WallpaperScaleMode,
    _rotation: u32,
) -> Result<PathBuf, String> {
    Err("IDesktopWallpaper is only supported on Windows".to_string())
}

#[cfg(not(windows))]
pub fn apply_static_desktop_wallpaper_span(
    _image_path: &Path,
    _total_rect: (i32, i32, u32, u32),
) -> Result<PathBuf, String> {
    Err("IDesktopWallpaper is only supported on Windows".to_string())
}

#[cfg(not(windows))]
pub fn query_monitor_desktop_wallpaper(
    _monitor_rect: (i32, i32, u32, u32),
) -> Result<String, String> {
    Err("IDesktopWallpaper is only supported on Windows".to_string())
}

#[cfg(not(windows))]
pub fn apply_desktop_background_color(_r: u8, _g: u8, _b: u8) -> Result<(), String> {
    Err("IDesktopWallpaper is only supported on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_to_colorref_uses_bgr_layout() {
        assert_eq!(rgb_to_colorref(0x11, 0x22, 0x33), 0x0033_2211);
        assert_eq!(rgb_to_colorref(0, 0, 0), 0);
        assert_eq!(rgb_to_colorref(255, 0, 0), 0x0000_00FF);
    }

    #[test]
    fn fast_path_detection_rules() {
        assert!(is_fast_path_eligible(
            Path::new("wall.png"),
            WallpaperScaleMode::Fill,
            0
        ));
        assert!(is_fast_path_eligible(
            Path::new("wall.JPG"),
            WallpaperScaleMode::Fill,
            360
        ));
        assert!(is_fast_path_eligible(
            Path::new("wall.jpeg"),
            WallpaperScaleMode::Fill,
            0
        ));
        assert!(is_fast_path_eligible(
            Path::new("wall.bmp"),
            WallpaperScaleMode::Fill,
            0
        ));
        assert!(!is_fast_path_eligible(
            Path::new("wall.webp"),
            WallpaperScaleMode::Fill,
            0
        ));
        assert!(!is_fast_path_eligible(
            Path::new("wall.png"),
            WallpaperScaleMode::Fit,
            0
        ));
        assert!(!is_fast_path_eligible(
            Path::new("wall.png"),
            WallpaperScaleMode::Stretch,
            0
        ));
        assert!(!is_fast_path_eligible(
            Path::new("wall.png"),
            WallpaperScaleMode::Fill,
            90
        ));
    }

    #[test]
    fn strip_verbatim_prefix_works() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\C:\Users\test\wall.png")),
            PathBuf::from(r"C:\Users\test\wall.png")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"C:\Users\test\wall.png")),
            PathBuf::from(r"C:\Users\test\wall.png")
        );
    }

    #[test]
    fn sanitize_device_name_for_cache_works() {
        assert_eq!(sanitize_device_name_for_cache(r"\\.\DISPLAY1"), "display1");
        assert_eq!(sanitize_device_name_for_cache(r"\\.\DISPLAY2"), "display2");
    }

    #[test]
    fn match_monitor_rect_exact_and_single_fallback() {
        let rects = vec![(0, 0, 1920, 1080), (1920, 0, 3840, 1080)];
        assert_eq!(
            match_monitor_rect_index((1920, 0, 1920, 1080), &rects),
            Some(1)
        );
        assert_eq!(
            match_monitor_rect_index((0, 0, 1920, 1080), &rects),
            Some(0)
        );
        assert_eq!(
            match_monitor_rect_index((10, 10, 1280, 720), &[(0, 0, 2560, 1440)]),
            Some(0)
        );
        assert_eq!(match_monitor_rect_index((0, 0, 1920, 1080), &[]), None);
    }

    #[test]
    fn render_transformed_static_image_fit_and_rotate() {
        let tmp = std::env::temp_dir().join(format!(
            "rw-static-wp-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let src = tmp.join("src.png");
        let dst = tmp.join("out.png");

        let img = image::RgbImage::from_pixel(40, 20, image::Rgb([30, 120, 220]));
        img.save_with_format(&src, image::ImageFormat::Png).unwrap();

        let rendered =
            render_transformed_static_image(&src, 100, 100, WallpaperScaleMode::Fit, 90, &dst)
                .unwrap();
        assert_eq!(rendered, dst);
        let decoded = image::open(&dst).unwrap();
        assert_eq!(decoded.width(), 100);
        assert_eq!(decoded.height(), 100);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn render_transformed_static_image_auto_fit_rotated_preserves_sharpness() {
        let tmp = std::env::temp_dir().join(format!(
            "rw-static-wp-autofit-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let src = tmp.join("landscape.png");
        let dst_vert_mon = tmp.join("vert_mon.png");
        let dst_land_mon = tmp.join("land_mon.png");

        // 80x40 landscape image with distinct pixel value
        let img = image::RgbImage::from_pixel(80, 40, image::Rgb([40, 180, 90]));
        img.save_with_format(&src, image::ImageFormat::Png).unwrap();

        // Rotated 90° onto matching 40x80 vertical monitor -> exact 1:1 copy, no dark bars
        render_transformed_static_image(
            &src,
            40,
            80,
            WallpaperScaleMode::AutoFit,
            90,
            &dst_vert_mon,
        )
        .unwrap();
        let vert_out = image::open(&dst_vert_mon).unwrap().to_rgb8();
        assert_eq!(vert_out.dimensions(), (40, 80));
        assert_eq!(*vert_out.get_pixel(0, 0), image::Rgb([40, 180, 90]));

        // Rotated 90° onto 80x40 landscape monitor -> AutoFit uses Fit (clean pillarbox, no 4x zoom)
        render_transformed_static_image(
            &src,
            80,
            40,
            WallpaperScaleMode::AutoFit,
            90,
            &dst_land_mon,
        )
        .unwrap();
        let land_out = image::open(&dst_land_mon).unwrap().to_rgb8();
        assert_eq!(land_out.dimensions(), (80, 40));
        // Left edge is dark matte, center is the crisp rotated image
        assert_eq!(*land_out.get_pixel(0, 20), image::Rgb([10, 11, 14]));
        assert_eq!(*land_out.get_pixel(40, 20), image::Rgb([40, 180, 90]));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
