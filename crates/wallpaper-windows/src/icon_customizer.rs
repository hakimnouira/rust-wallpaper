//! Native Windows icon extractor, `.ico` converter, built-in icon packs,
//! desktop `.lnk` shortcut scanner/customizer, and Windows system icon swapper.

use image::imageops::FilterType;
use image::{ImageEncoder, RgbaImage};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use wallpaper_core::{match_icon_for_name, ImportedIconPack, WidgetOverlaySettings};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconPackTheme {
    MacOsGlass,
    MinimalWhite,
    NeonDark,
}

impl IconPackTheme {
    pub const ALL: [Self; 3] = [Self::MacOsGlass, Self::MinimalWhite, Self::NeonDark];

    pub fn id(self) -> &'static str {
        match self {
            Self::MacOsGlass => "macos_glass",
            Self::MinimalWhite => "minimal_white",
            Self::NeonDark => "neon_dark",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MacOsGlass => "macOS Glass",
            Self::MinimalWhite => "Minimal White",
            Self::NeonDark => "Neon Dark",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SystemIconKind {
    ThisPc,
    RecycleBinEmpty,
    RecycleBinFull,
    UserFolder,
}

impl SystemIconKind {
    pub const ALL: [Self; 4] = [
        Self::ThisPc,
        Self::RecycleBinEmpty,
        Self::RecycleBinFull,
        Self::UserFolder,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ThisPc => "This PC",
            Self::RecycleBinEmpty => "Recycle Bin (Empty)",
            Self::RecycleBinFull => "Recycle Bin (Full)",
            Self::UserFolder => "User Folder",
        }
    }

    fn clsid(self) -> &'static str {
        match self {
            Self::ThisPc => "{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
            Self::RecycleBinEmpty | Self::RecycleBinFull => {
                "{645FF040-5081-101B-9F08-00AA002F954E}"
            }
            Self::UserFolder => "{59031a47-3f72-44a7-89c5-5595fe6b30ee}",
        }
    }

    fn reg_value_name(self) -> &'static str {
        match self {
            Self::RecycleBinEmpty => "empty",
            Self::RecycleBinFull => "full",
            Self::ThisPc | Self::UserFolder => "",
        }
    }

    fn file_stem(self) -> &'static str {
        match self {
            Self::ThisPc => "this_pc",
            Self::RecycleBinEmpty => "recycle_empty",
            Self::RecycleBinFull => "recycle_full",
            Self::UserFolder => "user_folder",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopIconSize {
    Small,
    Medium,
    Large,
}

impl DesktopIconSize {
    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Medium => "Medium",
            Self::Large => "Large",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopShortcutInfo {
    pub name: String,
    pub lnk_path: PathBuf,
    pub target_path: String,
}

const ICON_CACHE_MAX_ENTRIES: usize = 64;
const ICON_CACHE_CANONICAL_SIZE: u32 = 64;

type IconCacheMap = HashMap<String, (u32, u32, Vec<u8>)>;

fn icon_cache() -> &'static Mutex<IconCacheMap> {
    static CACHE: OnceLock<Mutex<IconCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn clear_icon_cache() {
    if let Ok(mut g) = icon_cache().lock() {
        g.clear();
    }
}

/// Trims the current process's working set via Win32 `K32EmptyWorkingSet`.
#[cfg(windows)]
pub fn trim_process_working_set() {
    use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

#[cfg(not(windows))]
pub fn trim_process_working_set() {}

/// Returns the current process working set size in bytes via Win32 `K32GetProcessMemoryInfo`.
#[cfg(windows)]
pub fn get_current_process_ram_bytes() -> u64 {
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut pmc = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        if K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut pmc,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
        .as_bool()
        {
            pmc.WorkingSetSize as u64
        } else {
            0
        }
    }
}

#[cfg(not(windows))]
pub fn get_current_process_ram_bytes() -> u64 {
    0
}

/// Encodes an RGBA image buffer as a valid Windows `.ico` file containing a lossless PNG frame.
pub fn encode_rgba_as_ico(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || rgba.len() != (width * height * 4) as usize {
        return Err("Invalid RGBA buffer dimensions for ICO".into());
    }
    let mut png_bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png_bytes)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("PNG encode failed: {e}"))?;

    let mut out = Vec::with_capacity(22 + png_bytes.len());
    // ICONDIR (6 bytes)
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (icon)
    out.extend_from_slice(&1u16.to_le_bytes()); // count = 1
                                                // ICONDIRENTRY (16 bytes)
    let w_byte = if width >= 256 { 0 } else { width as u8 };
    let h_byte = if height >= 256 { 0 } else { height as u8 };
    out.push(w_byte);
    out.push(h_byte);
    out.push(0); // color count
    out.push(0); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bpp
    out.extend_from_slice(&(png_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes()); // offset
    out.extend_from_slice(&png_bytes);
    Ok(out)
}

/// Converts any PNG/JPG/WebP/ICO image file into a 256x256 (or <=256) `.ico` file on disk.
pub fn convert_image_to_ico(src: &Path, dest_ico: &Path) -> Result<(), String> {
    if let Some(parent) = dest_ico.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if src
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ico"))
    {
        fs::copy(src, dest_ico).map_err(|e| e.to_string())?;
        return Ok(());
    }
    let img = image::open(src)
        .map_err(|e| format!("Failed to open image '{}': {e}", src.display()))?
        .resize_exact(256, 256, FilterType::Lanczos3)
        .to_rgba8();
    let ico = encode_rgba_as_ico(256, 256, img.as_raw())?;
    fs::write(dest_ico, ico).map_err(|e| e.to_string())
}

fn render_squircle_icon(
    size: u32,
    top_rgb: [u8; 3],
    bot_rgb: [u8; 3],
    border_rgb: [u8; 3],
    glyph_kind: u8,
    fg_rgb: [u8; 3],
) -> Vec<u8> {
    let mut img = RgbaImage::new(size, size);
    let sz = size as f32;
    let pad = sz * 0.08;
    let w = sz - pad * 2.0;
    let rad = w * 0.24;

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5 - pad - w * 0.5;
            let fy = y as f32 + 0.5 - pad - w * 0.5;
            let qx = fx.abs() - (w * 0.5 - rad);
            let qy = fy.abs() - (w * 0.5 - rad);
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad;
            if d > 0.8 {
                continue;
            }
            let cov = (0.8 - d).clamp(0.0, 1.0);
            let ty = (y as f32 / sz).clamp(0.0, 1.0);
            let mut r = top_rgb[0] as f32 * (1.0 - ty) + bot_rgb[0] as f32 * ty;
            let mut g = top_rgb[1] as f32 * (1.0 - ty) + bot_rgb[1] as f32 * ty;
            let mut b = top_rgb[2] as f32 * (1.0 - ty) + bot_rgb[2] as f32 * ty;
            if d > -2.5 {
                let bt = ((d + 2.5) / 2.5).clamp(0.0, 1.0);
                r = r * (1.0 - bt) + border_rgb[0] as f32 * bt;
                g = g * (1.0 - bt) + border_rgb[1] as f32 * bt;
                b = b * (1.0 - bt) + border_rgb[2] as f32 * bt;
            }
            // Inner geometric symbol (screen / bin / folder / star)
            let nx = (x as f32 / sz) - 0.5;
            let ny = (y as f32 / sz) - 0.5;
            let in_glyph = match glyph_kind {
                0 => {
                    // Monitor / This PC
                    (nx.abs() < 0.22 && ny > -0.18 && ny < 0.10)
                        || (nx.abs() < 0.12 && (0.10..0.19).contains(&ny))
                }
                1 | 2 => {
                    // Recycle Bin (trapezoid + lid)
                    (nx.abs() < 0.16 && ny > -0.10 && ny < 0.20)
                        || (nx.abs() < 0.21 && (-0.17..=-0.12).contains(&ny))
                }
                3 => {
                    // Folder
                    (nx.abs() < 0.22 && ny > -0.08 && ny < 0.18)
                        || (nx > -0.22 && nx < -0.02 && (-0.16..=-0.08).contains(&ny))
                }
                _ => {
                    // App diamond / orb
                    (nx * nx + ny * ny).sqrt() < 0.18
                }
            };
            if in_glyph {
                r = fg_rgb[0] as f32;
                g = fg_rgb[1] as f32;
                b = fg_rgb[2] as f32;
            }
            img.put_pixel(
                x,
                y,
                image::Rgba([
                    r.round().clamp(0.0, 255.0) as u8,
                    g.round().clamp(0.0, 255.0) as u8,
                    b.round().clamp(0.0, 255.0) as u8,
                    (cov * 255.0).round() as u8,
                ]),
            );
        }
    }
    img.into_raw()
}

fn app_data_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join("RustWallpaper")
}

/// Generates a built-in squircle `.ico` pack into `%LOCALAPPDATA%\RustWallpaper\icon_packs\<theme>`.
pub fn generate_icon_pack_files(
    theme: IconPackTheme,
) -> Result<HashMap<SystemIconKind, PathBuf>, String> {
    let dir = app_data_root().join("icon_packs").join(theme.id());
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (top, bot, border, fg) = match theme {
        IconPackTheme::MacOsGlass => (
            [45, 115, 225],
            [22, 58, 138],
            [160, 210, 255],
            [248, 252, 255],
        ),
        IconPackTheme::MinimalWhite => (
            [245, 247, 252],
            [218, 224, 236],
            [190, 200, 218],
            [30, 41, 59],
        ),
        IconPackTheme::NeonDark => ([16, 22, 36], [8, 12, 20], [56, 189, 248], [56, 189, 248]),
    };
    let mut map = HashMap::new();
    for (idx, kind) in SystemIconKind::ALL.into_iter().enumerate() {
        let rgba = render_squircle_icon(128, top, bot, border, idx as u8, fg);
        let ico = encode_rgba_as_ico(128, 128, &rgba)?;
        let path = dir.join(format!("{}.ico", kind.file_stem()));
        fs::write(&path, ico).map_err(|e| e.to_string())?;
        map.insert(kind, path);
    }
    Ok(map)
}

/// Extracts a 32-bit RGBA icon for an `.exe`, `.lnk`, folder, or custom image override.
///
/// Internally caches at a single canonical 64x64 size (capped at 64 entries) so animated
/// dock magnification never explodes the cache across per-pixel sizes.
pub fn extract_file_icon_rgba(
    target_path: &str,
    custom_icon: Option<&str>,
    size: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    let sz = size.clamp(16, 128);
    let key = format!("{}|{}", target_path, custom_icon.unwrap_or(""));

    let canonical = if let Ok(g) = icon_cache().lock() {
        g.get(&key).cloned()
    } else {
        None
    };

    let (cw, ch, cbytes) = match canonical {
        Some(cached) => cached,
        None => {
            let mut result: Option<(u32, u32, Vec<u8>)> = None;
            if let Some(custom) = custom_icon.filter(|s| !s.trim().is_empty()) {
                if let Ok(img) = image::open(custom) {
                    let rgba = img
                        .resize_exact(
                            ICON_CACHE_CANONICAL_SIZE,
                            ICON_CACHE_CANONICAL_SIZE,
                            FilterType::Lanczos3,
                        )
                        .to_rgba8();
                    result = Some((
                        ICON_CACHE_CANONICAL_SIZE,
                        ICON_CACHE_CANONICAL_SIZE,
                        rgba.into_raw(),
                    ));
                }
            }

            #[cfg(windows)]
            if result.is_none() {
                result = extract_win32_shgetfileinfo(target_path, ICON_CACHE_CANONICAL_SIZE);
            }

            if result.is_none() {
                // Fallback crisp squircle icon (e.g. ms-settings: or URI targets)
                let rgba = render_squircle_icon(
                    ICON_CACHE_CANONICAL_SIZE,
                    [56, 189, 248],
                    [37, 99, 235],
                    [147, 197, 253],
                    4,
                    [248, 250, 252],
                );
                result = Some((ICON_CACHE_CANONICAL_SIZE, ICON_CACHE_CANONICAL_SIZE, rgba));
            }

            let val = result?;
            if let Ok(mut g) = icon_cache().lock() {
                if g.len() >= ICON_CACHE_MAX_ENTRIES {
                    g.clear();
                }
                g.insert(key, val.clone());
            }
            val
        }
    };

    if sz == cw && sz == ch {
        Some((cw, ch, cbytes))
    } else if let Some(img) = RgbaImage::from_raw(cw, ch, cbytes) {
        let resized = image::imageops::resize(&img, sz, sz, FilterType::Triangle);
        Some((sz, sz, resized.into_raw()))
    } else {
        None
    }
}

#[cfg(windows)]
fn extract_win32_shgetfileinfo(target_path: &str, size: u32) -> Option<(u32, u32, Vec<u8>)> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, SelectObject, BITMAP,
        BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

    if target_path.contains(':')
        && !Path::new(target_path).exists()
        && !target_path.starts_with("\\\\")
    {
        return None;
    }
    // `SHGetFileInfoW` may load shell extensions that expect COM to be initialized on the
    // calling thread. Initialise STA here and balance it via the guard; if COM was already
    // initialised with another model, leave it alone.
    struct StaGuard {
        should_uninit: bool,
    }
    impl Drop for StaGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _com = StaGuard {
        should_uninit: com_hr.is_ok(),
    };
    let wide: Vec<u16> = std::ffi::OsStr::new(target_path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let mut shfi = SHFILEINFOW::default();
        let ok = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut shfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ok == 0 || shfi.hIcon.0.is_null() {
            return None;
        }
        let mut ii = ICONINFO::default();
        if GetIconInfo(shfi.hIcon, &mut ii).is_err() {
            let _ = DestroyIcon(shfi.hIcon);
            return None;
        }

        let mut bmp = BITMAP::default();
        let has_color = !ii.hbmColor.0.is_null()
            && GetObjectW(
                HGDIOBJ(ii.hbmColor.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bmp as *mut _ as *mut std::ffi::c_void),
            ) != 0;

        let out = if has_color && bmp.bmWidth > 0 && bmp.bmHeight > 0 {
            let w = bmp.bmWidth as u32;
            let h = bmp.bmHeight as u32;
            let mut bgra = vec![0u8; (w * h * 4) as usize];
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let hdc = CreateCompatibleDC(None);
            let old = SelectObject(hdc, HGDIOBJ(ii.hbmColor.0));
            let lines = GetDIBits(
                hdc,
                ii.hbmColor,
                0,
                h,
                Some(bgra.as_mut_ptr() as *mut std::ffi::c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            SelectObject(hdc, old);
            let _ = DeleteDC(hdc);
            if lines > 0 {
                let any_alpha = bgra.iter().skip(3).step_by(4).any(|&a| a != 0);
                for px in bgra.as_chunks_mut::<4>().0 {
                    px.swap(0, 2); // BGRA -> RGBA
                    if !any_alpha && (px[0] != 0 || px[1] != 0 || px[2] != 0) {
                        px[3] = 255;
                    }
                }
                RgbaImage::from_raw(w, h, bgra).map(|img| {
                    if w != size || h != size {
                        let resized =
                            image::imageops::resize(&img, size, size, FilterType::Lanczos3);
                        (size, size, resized.into_raw())
                    } else {
                        (w, h, img.into_raw())
                    }
                })
            } else {
                None
            }
        } else {
            None
        };

        if !ii.hbmColor.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
        }
        if !ii.hbmMask.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
        }
        let _ = DestroyIcon(shfi.hIcon);
        out
    }
}

/// Launches a Windows `.exe`, `.lnk`, folder, or `ms-settings:` URI via `ShellExecuteW`.
#[cfg(windows)]
pub fn launch_shortcut(target: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide: Vec<u16> = std::ffi::OsStr::new(target)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        return Err(format!("Failed to launch '{target}'"));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn launch_shortcut(_target: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
fn notify_shell_icons_changed() {
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

#[cfg(windows)]
pub fn set_system_icon(kind: SystemIconKind, image_or_ico: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let custom_dir = app_data_root().join("custom_icons");
    let dest_ico = custom_dir.join(format!("{}.ico", kind.file_stem()));
    convert_image_to_ico(image_or_ico, &dest_ico)?;

    let subkey = format!(
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID\{}\DefaultIcon",
        kind.clsid()
    );
    let val_name = kind.reg_value_name();

    // Backup original value once before modifying
    let backup_path = app_data_root().join("icon_backup.json");
    let mut backup: HashMap<String, Option<String>> = fs::read(&backup_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let bkey = format!("{}|{}", kind.clsid(), val_name);
    if let std::collections::hash_map::Entry::Vacant(entry) = backup.entry(bkey) {
        let wide_sub: Vec<u16> = std::ffi::OsStr::new(&subkey)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let wide_val: Vec<u16> = std::ffi::OsStr::new(val_name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut hkey = HKEY::default();
        let mut orig: Option<String> = None;
        unsafe {
            if RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(wide_sub.as_ptr()),
                0,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_READ,
                None,
                &mut hkey,
                None,
            )
            .is_ok()
            {
                let mut buf = [0u16; 1024];
                let mut len = (buf.len() * 2) as u32;
                let mut ty = REG_SZ;
                if RegQueryValueExW(
                    hkey,
                    PCWSTR(wide_val.as_ptr()),
                    None,
                    Some(&mut ty),
                    Some(buf.as_mut_ptr() as *mut u8),
                    Some(&mut len),
                )
                .is_ok()
                {
                    let n = (len / 2) as usize;
                    let s = &buf[..n.saturating_sub(1)];
                    orig = Some(String::from_utf16_lossy(s));
                }
                let _ = RegCloseKey(hkey);
            }
        }
        entry.insert(orig);
        if let Ok(json) = serde_json::to_vec_pretty(&backup) {
            let _ = fs::write(&backup_path, json);
        }
    }

    let wide_sub: Vec<u16> = std::ffi::OsStr::new(&subkey)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let wide_val: Vec<u16> = std::ffi::OsStr::new(val_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let icon_val = format!("{},0", dest_ico.display());
    let wide_data: Vec<u16> = std::ffi::OsStr::new(&icon_val)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let mut hkey = HKEY::default();
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wide_sub.as_ptr()),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .map_err(|e| e.to_string())?;
        let bytes =
            std::slice::from_raw_parts(wide_data.as_ptr() as *const u8, wide_data.len() * 2);
        let res = RegSetValueExW(hkey, PCWSTR(wide_val.as_ptr()), 0, REG_SZ, Some(bytes));
        let _ = RegCloseKey(hkey);
        res.ok().map_err(|e| e.to_string())?;
    }
    notify_shell_icons_changed();
    Ok(())
}

#[cfg(not(windows))]
pub fn set_system_icon(_kind: SystemIconKind, _image_or_ico: &Path) -> Result<(), String> {
    Ok(())
}

pub fn apply_icon_pack(theme: IconPackTheme) -> Result<String, String> {
    let files = generate_icon_pack_files(theme)?;
    for (kind, path) in files {
        set_system_icon(kind, &path)?;
    }
    Ok(format!("Applied '{}' desktop icon pack.", theme.label()))
}

#[cfg(windows)]
pub fn restore_default_system_icons() -> Result<String, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_WRITE, REG_SZ,
    };

    let backup_path = app_data_root().join("icon_backup.json");
    let backup: HashMap<String, Option<String>> = fs::read(&backup_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();

    for kind in SystemIconKind::ALL {
        let subkey = format!(
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID\{}\DefaultIcon",
            kind.clsid()
        );
        let val_name = kind.reg_value_name();
        let bkey = format!("{}|{}", kind.clsid(), val_name);
        let wide_sub: Vec<u16> = std::ffi::OsStr::new(&subkey)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let wide_val: Vec<u16> = std::ffi::OsStr::new(val_name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(wide_sub.as_ptr()),
                0,
                KEY_WRITE,
                &mut hkey,
            )
            .is_ok()
            {
                match backup.get(&bkey).and_then(|o| o.as_ref()) {
                    Some(orig) => {
                        let wide_data: Vec<u16> = std::ffi::OsStr::new(orig)
                            .encode_wide()
                            .chain(std::iter::once(0))
                            .collect();
                        let bytes = std::slice::from_raw_parts(
                            wide_data.as_ptr() as *const u8,
                            wide_data.len() * 2,
                        );
                        let _ =
                            RegSetValueExW(hkey, PCWSTR(wide_val.as_ptr()), 0, REG_SZ, Some(bytes));
                    }
                    None => {
                        let _ = RegDeleteValueW(hkey, PCWSTR(wide_val.as_ptr()));
                    }
                }
                let _ = RegCloseKey(hkey);
            }
        }
    }
    notify_shell_icons_changed();
    Ok("Restored default Windows system icons.".into())
}

#[cfg(not(windows))]
pub fn restore_default_system_icons() -> Result<String, String> {
    Ok("Restored.".into())
}

/// Scans `%USERPROFILE%\Desktop` and `%PUBLIC%\Desktop` for `.lnk` shortcuts.
pub fn scan_desktop_shortcuts() -> Vec<DesktopShortcutInfo> {
    let mut dirs = Vec::new();
    if let Some(up) = std::env::var_os("USERPROFILE") {
        dirs.push(PathBuf::from(up).join("Desktop"));
    }
    if let Some(pub_dir) = std::env::var_os("PUBLIC") {
        dirs.push(PathBuf::from(pub_dir).join("Desktop"));
    }
    let mut lnk_paths = Vec::new();
    for dir in dirs {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
                {
                    lnk_paths.push(p);
                }
            }
        }
    }
    lnk_paths.sort();
    lnk_paths
        .into_iter()
        .map(|p| {
            let name = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("App")
                .to_string();
            let target_path = p.to_string_lossy().to_string();
            DesktopShortcutInfo {
                name,
                lnk_path: p,
                target_path,
            }
        })
        .collect()
}

/// Changes a `.lnk` desktop shortcut's icon (auto-converting PNG/JPG to `.ico`),
/// backing up the original `IconLocation` once to `%LOCALAPPDATA%\RustWallpaper\shortcut_icon_backup.json`.
#[cfg(windows)]
pub fn set_shortcut_icon(lnk_path: &Path, image_or_ico: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let backup_path = app_data_root().join("shortcut_icon_backup.json");
    let mut backup: HashMap<String, String> = fs::read(&backup_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let lnk_key = lnk_path.to_string_lossy().to_string();
    let lnk_esc = lnk_key.replace('\'', "''");

    if !backup.contains_key(&lnk_key) {
        let read_ps = format!(
            "$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut('{lnk_esc}'); Write-Output $s.IconLocation"
        );
        if let Ok(read_out) = std::process::Command::new(wallpaper_core::system_tool("powershell"))
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &read_ps])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            if read_out.status.success() {
                let orig = String::from_utf8_lossy(&read_out.stdout).trim().to_string();
                backup.insert(lnk_key.clone(), orig);
                if let Some(parent) = backup_path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                if let Ok(json) = serde_json::to_vec_pretty(&backup) {
                    let _ = fs::write(&backup_path, json);
                }
            }
        }
    }

    let stem = lnk_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("shortcut");
    let safe: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let dest_ico = app_data_root()
        .join("custom_icons")
        .join(format!("lnk_{safe}.ico"));
    convert_image_to_ico(image_or_ico, &dest_ico)?;

    let ico_esc = dest_ico.to_string_lossy().replace('\'', "''");
    let ps = format!(
        "$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut('{lnk_esc}'); $s.IconLocation = '{ico_esc},0'; $s.Save()"
    );
    let out = std::process::Command::new(wallpaper_core::system_tool("powershell"))
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).to_string());
    }
    clear_icon_cache();
    notify_shell_icons_changed();
    Ok(())
}

#[cfg(not(windows))]
pub fn set_shortcut_icon(_lnk_path: &Path, _image_or_ico: &Path) -> Result<(), String> {
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ApplyIconPackReport {
    pub system_matched: usize,
    pub shortcuts_matched: usize,
    pub dock_matched: usize,
    pub groups_matched: usize,
}

/// Applies an imported icon pack across Windows System Icons, Desktop `.lnk` shortcuts,
/// Mac Dock items, and App Group widget items.
pub fn apply_imported_icon_pack(
    pack: &ImportedIconPack,
    widgets: &mut WidgetOverlaySettings,
) -> Result<ApplyIconPackReport, String> {
    let mut report = ApplyIconPackReport::default();

    for kind in SystemIconKind::ALL {
        if let Some(entry) = match_icon_for_name(pack, kind.label()) {
            set_system_icon(kind, Path::new(&entry.file_path))?;
            report.system_matched += 1;
        }
    }

    for sc in scan_desktop_shortcuts() {
        if let Some(entry) = match_icon_for_name(pack, &sc.name) {
            set_shortcut_icon(&sc.lnk_path, Path::new(&entry.file_path))?;
            report.shortcuts_matched += 1;
        }
    }

    for item in &mut widgets.mac_dock.items {
        if let Some(entry) =
            match_icon_for_name(pack, &item.name).or_else(|| match_icon_for_name(pack, &item.id))
        {
            item.custom_icon_path = Some(entry.file_path.clone());
            report.dock_matched += 1;
        }
    }

    for group in &mut widgets.app_groups {
        for item in &mut group.items {
            if let Some(entry) = match_icon_for_name(pack, &item.name)
                .or_else(|| match_icon_for_name(pack, &item.id))
            {
                item.custom_icon_path = Some(entry.file_path.clone());
                report.groups_matched += 1;
            }
        }
    }

    clear_icon_cache();
    Ok(report)
}

/// Restores Windows System Icons, backed-up Desktop `.lnk` shortcuts, and clears
/// imported `icon_packs` paths from Mac Dock & App Groups.
/// Returns `(system_restored, shortcuts_restored)`.
pub fn restore_all_icons(widgets: &mut WidgetOverlaySettings) -> Result<(usize, usize), String> {
    restore_default_system_icons()?;
    let system_restored = SystemIconKind::ALL.len();
    let mut shortcuts_restored = 0usize;

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let backup_path = app_data_root().join("shortcut_icon_backup.json");
        if let Ok(bytes) = fs::read(&backup_path) {
            if let Ok(backup) = serde_json::from_slice::<HashMap<String, String>>(&bytes) {
                for (lnk_str, orig_loc) in backup {
                    if !Path::new(&lnk_str).exists() {
                        continue;
                    }
                    let lnk_esc = lnk_str.replace('\'', "''");
                    let loc_esc = orig_loc.replace('\'', "''");
                    let ps = format!(
                        "$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut('{lnk_esc}'); $s.IconLocation = '{loc_esc}'; $s.Save()"
                    );
                    if let Ok(out) =
                        std::process::Command::new(wallpaper_core::system_tool("powershell"))
                            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
                            .creation_flags(CREATE_NO_WINDOW)
                            .output()
                    {
                        if out.status.success() {
                            shortcuts_restored += 1;
                        }
                    }
                }
            }
            let _ = fs::remove_file(&backup_path);
        }
        notify_shell_icons_changed();
    }

    for item in &mut widgets.mac_dock.items {
        if item
            .custom_icon_path
            .as_deref()
            .is_some_and(|p| p.contains("icon_packs"))
        {
            item.custom_icon_path = None;
        }
    }

    for group in &mut widgets.app_groups {
        for item in &mut group.items {
            if item
                .custom_icon_path
                .as_deref()
                .is_some_and(|p| p.contains("icon_packs"))
            {
                item.custom_icon_path = None;
            }
        }
    }

    clear_icon_cache();
    Ok((system_restored, shortcuts_restored))
}

/// Changes Windows Explorer desktop icon size (`Small`, `Medium`, `Large`) natively.
#[cfg(windows)]
pub fn set_desktop_icon_size(size: DesktopIconSize) -> Result<(), String> {
    use windows::core::w;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowExW, FindWindowW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_COMMAND,
    };

    unsafe extern "system" fn find_dv(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let out = &mut *(lparam.0 as *mut Option<HWND>);
        if let Ok(dv) = FindWindowExW(hwnd, HWND::default(), w!("SHELLDLL_DefView"), None) {
            if !dv.0.is_null() {
                *out = Some(dv);
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    let mut defview: Option<HWND> = None;
    unsafe {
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
            let _ = EnumWindows(Some(find_dv), LPARAM(ptr));
        }
        let Some(dv) = defview else {
            return Err("Could not locate SHELLDLL_DefView".into());
        };
        let cmd: usize = match size {
            DesktopIconSize::Small => 0x7050,
            DesktopIconSize::Medium => 0x704E,
            DesktopIconSize::Large => 0x704F,
        };
        let _ = SendMessageTimeoutW(
            dv,
            WM_COMMAND,
            WPARAM(cmd),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            500,
            None,
        );
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn set_desktop_icon_size(_size: DesktopIconSize) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_valid_ico_header_and_png_payload() {
        let rgba = vec![255u8; 16 * 16 * 4];
        let ico = encode_rgba_as_ico(16, 16, &rgba).expect("encode ico");
        assert!(ico.len() > 30);
        // ICO header: 00 00 01 00 01 00
        assert_eq!(&ico[0..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(ico[6], 16);
        assert_eq!(ico[7], 16);
        // Embedded PNG magic at offset 22
        assert_eq!(&ico[22..26], b"\x89PNG");
    }

    #[test]
    fn generates_squircle_icon_pack_buffers() {
        let rgba = render_squircle_icon(
            64,
            [45, 115, 225],
            [22, 58, 138],
            [160, 210, 255],
            0,
            [255, 255, 255],
        );
        assert_eq!(rgba.len(), 64 * 64 * 4);
        let center = (32 * 64 + 32) * 4;
        assert_eq!(rgba[center + 3], 255);
    }
}
