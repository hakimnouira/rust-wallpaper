//! Browser companion extension support for Chromium browsers.
//!
//! The application never installs the extension on the user's behalf. The user loads
//! it from the browser's own extensions page. The registry code here only *removes*
//! entries written by earlier versions.

use std::path::{Path, PathBuf};

#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use windows::core::PCWSTR;
#[cfg(windows)]
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteValueW, RegEnumValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
    KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};

pub const EXTENSION_ID: &str = "gemjknbkapmdcopknokbikcneknbpoij";
pub const EXTENSION_VERSION: &str = "1.5.4";
/// Current ID plus the retired one that early builds registered.
const OWNED_EXTENSION_IDS: [&str; 2] = [EXTENSION_ID, "lobmbbgchbehnkpnoljbllnnngbchjgk"];

const BROWSER_REG_KEYS: &[&str] = &[
    r"Software\Google\Chrome\Extensions",
    r"Software\Microsoft\Edge\Extensions",
    r"Software\BraveSoftware\Brave-Browser\Extensions",
    r"Software\BraveSoftware\Brave\Extensions",
    r"Software\Vivaldi\Extensions",
    r"Software\Opera Software\Opera Stable\Extensions",
    r"Software\Opera Software\Opera GX Stable\Extensions",
    r"Software\WOW6432Node\Google\Chrome\Extensions",
    r"Software\WOW6432Node\Microsoft\Edge\Extensions",
    r"Software\WOW6432Node\BraveSoftware\Brave-Browser\Extensions",
    r"Software\WOW6432Node\BraveSoftware\Brave\Extensions",
];

const BROWSER_POLICY_ROOTS: &[&str] = &[
    r"Software\Policies\Google\Chrome",
    r"Software\Policies\Microsoft\Edge",
    r"Software\Policies\BraveSoftware\Brave",
    r"Software\Policies\BraveSoftware\Brave-Browser",
];

fn dirs_fallback() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("AppData").join("Local"))
}

fn is_owned_forcelist_value(value: &str, extension_id: &str) -> bool {
    let trimmed = value.trim();
    trimmed == extension_id
        || trimmed
            .strip_prefix(extension_id)
            .is_some_and(|rest| rest.starts_with(';'))
}

fn filter_forcelist_removals(existing: &[(String, String)], extension_id: &str) -> Vec<String> {
    existing
        .iter()
        .filter(|(_, val)| is_owned_forcelist_value(val, extension_id))
        .map(|(name, _)| name.clone())
        .collect()
}

fn is_owned_install_source(value: &str) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    lower == "http://127.0.0.1:24242/*"
        || lower == "http://127.0.0.1:24242/extension/*"
        || (lower.starts_with("file:///") && lower.ends_with("/rustwallpaper/extension/chrome.crx"))
}

fn filter_install_source_removals(existing: &[(String, String)]) -> Vec<String> {
    existing
        .iter()
        .filter(|(_, val)| is_owned_install_source(val))
        .map(|(name, _)| name.clone())
        .collect()
}

/// Returns:
/// - `None` if `extension_id` was not present or JSON could not be parsed
/// - `Some(None)` if removing `extension_id` left the settings object empty (delete value)
/// - `Some(Some(new_json))` if other extension settings remain (write back updated JSON)
fn remove_from_extension_settings(
    existing_json: &str,
    extension_id: &str,
) -> Option<Option<String>> {
    let mut root = serde_json::from_str::<serde_json::Value>(existing_json)
        .ok()?
        .as_object()
        .cloned()?;
    root.remove(extension_id)?;
    if root.is_empty() {
        Some(None)
    } else {
        Some(Some(serde_json::Value::Object(root).to_string()))
    }
}

/// Checks whether the browser extension is registered in any supported browser registry.
pub fn is_browser_extension_registered() -> bool {
    #[cfg(windows)]
    {
        for base_key in BROWSER_REG_KEYS {
            let full_key = format!(r"{base_key}\{EXTENSION_ID}");
            let wide_key: Vec<u16> = std::ffi::OsStr::new(&full_key)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();

            let mut hkey = HKEY::default();
            unsafe {
                if RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(wide_key.as_ptr()),
                    0,
                    KEY_READ,
                    &mut hkey,
                )
                .is_ok()
                {
                    let _ = RegCloseKey(hkey);
                    return true;
                }

                if RegOpenKeyExW(
                    HKEY_LOCAL_MACHINE,
                    PCWSTR(wide_key.as_ptr()),
                    0,
                    KEY_READ,
                    &mut hkey,
                )
                .is_ok()
                {
                    let _ = RegCloseKey(hkey);
                    return true;
                }
            }
        }
        false
    }

    #[cfg(not(windows))]
    {
        false
    }
}

/// Removes registry keys and browser policies written by earlier versions.
///
/// Safe to call repeatedly. Keys under HKLM (and, on most PCs, `Software\\Policies`)
/// can only be removed by an elevated process; failures are ignored.
pub fn unregister_browser_extension() {
    #[cfg(windows)]
    {
        for (base_key, id) in BROWSER_REG_KEYS
            .iter()
            .flat_map(|key| OWNED_EXTENSION_IDS.iter().map(move |id| (key, id)))
        {
            let full_key = format!(r"{base_key}\{id}");
            let wide_key: Vec<u16> = std::ffi::OsStr::new(&full_key)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            unsafe {
                let _ = RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(wide_key.as_ptr()));
                let _ = RegDeleteKeyW(HKEY_LOCAL_MACHINE, PCWSTR(wide_key.as_ptr()));
            }
        }

        for policy_root in BROWSER_POLICY_ROOTS {
            let forcelist = format!(r"{policy_root}\ExtensionInstallForcelist");
            let sources = format!(r"{policy_root}\ExtensionInstallSources");

            for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
                let existing_forcelist = enum_reg_sz_values(root, &forcelist);
                for id in OWNED_EXTENSION_IDS {
                    for name in filter_forcelist_removals(&existing_forcelist, id) {
                        delete_reg_value(root, &forcelist, &name);
                    }
                }

                let existing_sources = enum_reg_sz_values(root, &sources);
                for name in filter_install_source_removals(&existing_sources) {
                    delete_reg_value(root, &sources, &name);
                }

                for id in OWNED_EXTENSION_IDS {
                    if let Some(existing_settings) =
                        read_reg_sz(root, policy_root, "ExtensionSettings")
                    {
                        match remove_from_extension_settings(&existing_settings, id) {
                            Some(None) => {
                                delete_reg_value(root, policy_root, "ExtensionSettings");
                            }
                            Some(Some(updated_json)) => {
                                let _ = set_reg_values(
                                    root,
                                    policy_root,
                                    &[("ExtensionSettings", &updated_json)],
                                );
                            }
                            None => {}
                        }
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
fn set_reg_values(root: HKEY, subkey: &str, values: &[(&str, &str)]) -> Result<(), String> {
    let wide_subkey: Vec<u16> = std::ffi::OsStr::new(subkey)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut hkey = HKEY::default();
    unsafe {
        if RegCreateKeyExW(
            root,
            PCWSTR(wide_subkey.as_ptr()),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .is_err()
        {
            return Err(format!("Failed to create registry key: {subkey}"));
        }

        for (val_name, val_data) in values {
            let wide_name: Vec<u16> = std::ffi::OsStr::new(val_name)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let wide_data: Vec<u16> = std::ffi::OsStr::new(val_data)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let bytes =
                std::slice::from_raw_parts(wide_data.as_ptr() as *const u8, wide_data.len() * 2);

            let status = RegSetValueExW(hkey, PCWSTR(wide_name.as_ptr()), 0, REG_SZ, Some(bytes));
            if status.0 != 0 {
                let _ = RegCloseKey(hkey);
                return Err(format!(
                    "Failed to write registry value '{val_name}': Windows error {}",
                    status.0
                ));
            }
        }

        let _ = RegCloseKey(hkey);
    }

    Ok(())
}

#[cfg(windows)]
fn delete_reg_value(root: HKEY, subkey: &str, value_name: &str) {
    let wide_subkey: Vec<u16> = std::ffi::OsStr::new(subkey)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let wide_name: Vec<u16> = std::ffi::OsStr::new(value_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut hkey = HKEY::default();
    unsafe {
        if RegOpenKeyExW(root, PCWSTR(wide_subkey.as_ptr()), 0, KEY_WRITE, &mut hkey).is_ok() {
            let _ = RegDeleteValueW(hkey, PCWSTR(wide_name.as_ptr()));
            let _ = RegCloseKey(hkey);
        }
    }
}

#[cfg(windows)]
fn read_reg_sz(root: HKEY, subkey: &str, value_name: &str) -> Option<String> {
    let wide_subkey: Vec<u16> = std::ffi::OsStr::new(subkey)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let wide_name: Vec<u16> = std::ffi::OsStr::new(value_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut hkey = HKEY::default();
    unsafe {
        if RegOpenKeyExW(root, PCWSTR(wide_subkey.as_ptr()), 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut data_len: u32 = 0;
        let status = RegQueryValueExW(
            hkey,
            PCWSTR(wide_name.as_ptr()),
            None,
            Some(&mut reg_type),
            None,
            Some(&mut data_len),
        );
        if status.0 != 0 || data_len == 0 {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u8; data_len as usize];
        let status = RegQueryValueExW(
            hkey,
            PCWSTR(wide_name.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(buf.as_mut_ptr()),
            Some(&mut data_len),
        );
        let _ = RegCloseKey(hkey);
        if status.0 != 0 || reg_type != REG_SZ {
            return None;
        }
        let wide_slice =
            std::slice::from_raw_parts(buf.as_ptr() as *const u16, (data_len as usize) / 2);
        let trimmed = wide_slice
            .iter()
            .position(|&c| c == 0)
            .map_or(wide_slice, |end| &wide_slice[..end]);
        Some(String::from_utf16_lossy(trimmed))
    }
}

#[cfg(windows)]
fn enum_reg_sz_values(root: HKEY, subkey: &str) -> Vec<(String, String)> {
    let wide_subkey: Vec<u16> = std::ffi::OsStr::new(subkey)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut hkey = HKEY::default();
    let mut results = Vec::new();
    unsafe {
        if RegOpenKeyExW(root, PCWSTR(wide_subkey.as_ptr()), 0, KEY_READ, &mut hkey).is_err() {
            return results;
        }
        let mut index: u32 = 0;
        loop {
            let mut name_buf = vec![0u16; 256];
            let mut name_len = name_buf.len() as u32;
            let mut reg_type: u32 = 0;
            let mut data_len: u32 = 0;
            let status = RegEnumValueW(
                hkey,
                index,
                windows::core::PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                Some(&mut reg_type),
                None,
                Some(&mut data_len),
            );
            if status.0 != 0 {
                break;
            }
            let mut data_buf = vec![0u8; data_len as usize];
            name_len = name_buf.len() as u32;
            let status = RegEnumValueW(
                hkey,
                index,
                windows::core::PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                Some(&mut reg_type),
                Some(data_buf.as_mut_ptr()),
                Some(&mut data_len),
            );
            if status.0 == 0 && reg_type == REG_SZ.0 {
                let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                let wide_slice = std::slice::from_raw_parts(
                    data_buf.as_ptr() as *const u16,
                    (data_len as usize) / 2,
                );
                let trimmed = wide_slice
                    .iter()
                    .position(|&c| c == 0)
                    .map_or(wide_slice, |end| &wide_slice[..end]);
                let val = String::from_utf16_lossy(trimmed);
                results.push((name, val));
            }
            index += 1;
        }
        let _ = RegCloseKey(hkey);
    }
    results
}

/// Returns the canonical unpacked extension directory (`%LOCALAPPDATA%\RustWallpaper\extension\unpacked`).
fn canonical_unpacked_dir() -> PathBuf {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs_fallback().unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\RustWallpaper"))
        });
    local_app_data
        .join("RustWallpaper")
        .join("extension")
        .join("unpacked")
}

/// Returns the isolated Chromium user-data-dir used when launching a browser with `--load-extension`.
pub fn isolated_browser_profile_dir() -> PathBuf {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs_fallback().unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\RustWallpaper"))
        });
    local_app_data
        .join("RustWallpaper")
        .join("extension")
        .join("browser-profile")
}

/// Returns the unpacked extension path for user copy-paste hints or manual loading.
pub fn copy_extension_path_hint() -> PathBuf {
    ensure_canonical_unpacked().unwrap_or_else(|_| canonical_unpacked_dir())
}

/// Finds a source directory containing the unpacked extension (`manifest.json`), excluding `target_dir`.
fn find_source_unpacked_candidate() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            for sub in [
                "extension/unpacked",
                "dist/extension/unpacked",
                "../../dist/extension/unpacked",
                "extensions/chrome",
                "extension",
                "dist/extension",
                "dist/extensions/chrome",
            ] {
                let p = parent.join(sub);
                if p.join("manifest.json").is_file() {
                    return std::fs::canonicalize(&p).ok().or(Some(p));
                }
            }
        }
    }

    for dir in [
        "extension/unpacked",
        "dist/extension/unpacked",
        "../../dist/extension/unpacked",
        "extensions/chrome",
        "../../extensions/chrome",
        "extension",
        "dist/extension",
        "../../dist/extension",
    ] {
        let p = PathBuf::from(dir);
        if p.join("manifest.json").is_file() {
            return std::fs::canonicalize(&p).ok().or(Some(p));
        }
    }

    None
}

/// Finds the candidate directory containing the unpacked extension (manifest.json).
pub fn find_unpacked_candidate() -> Option<PathBuf> {
    let canonical = canonical_unpacked_dir();
    if canonical.join("manifest.json").is_file() {
        return Some(canonical);
    }
    find_source_unpacked_candidate()
}

/// Recursively copies runtime extension files from `src` to `dst`,
/// skipping nested `unpacked`/`.git`/`store-assets` directories and non-runtime files.
fn copy_extension_tree(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst)
        .map_err(|e| format!("Failed to create directory {}: {e}", dst.display()))?;

    let entries = std::fs::read_dir(src)
        .map_err(|e| format!("Failed to read directory {}: {e}", src.display()))?;

    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = entry.file_name();
        let name_str = file_name.to_string_lossy();

        if path.is_dir() {
            if matches!(
                name_str.to_ascii_lowercase().as_str(),
                "unpacked" | ".git" | "store-assets"
            ) {
                continue;
            }
            copy_extension_tree(&path, &dst.join(&file_name))?;
        } else {
            let lower = name_str.to_ascii_lowercase();
            if lower == "readme.md"
                || lower.ends_with(".crx")
                || lower.ends_with(".pem")
                || lower.ends_with(".cmd")
                || lower.ends_with(".zip")
            {
                continue;
            }
            let _ = std::fs::copy(&path, dst.join(&file_name));
        }
    }

    Ok(())
}

/// Copies the unpacked extension from `extensions/chrome/*` (or bundled source) to `%LOCALAPPDATA%\RustWallpaper\extension\unpacked`.
pub fn ensure_canonical_unpacked() -> Result<PathBuf, String> {
    let target_dir = canonical_unpacked_dir();
    let _ = std::fs::create_dir_all(&target_dir);

    // Always clean any stale nested `unpacked` folder or non-extension files left by older builds.
    let stale_nested = target_dir.join("unpacked");
    if stale_nested.exists() {
        let _ = std::fs::remove_dir_all(&stale_nested);
    }
    for stale_file in ["chrome.crx", "register-browser-extension.cmd", "README.md"] {
        let p = target_dir.join(stale_file);
        if p.is_file() {
            let _ = std::fs::remove_file(&p);
        }
    }

    if let Some(source) = find_source_unpacked_candidate() {
        let canonical_target =
            std::fs::canonicalize(&target_dir).unwrap_or_else(|_| target_dir.clone());
        if source != canonical_target {
            let _ = copy_extension_tree(&source, &target_dir);
        }
    }

    if target_dir.join("manifest.json").is_file()
        && target_dir.join("icons").join("icon-16.png").is_file()
    {
        Ok(target_dir)
    } else {
        Err("Unpacked extension manifest.json or icons/icon-16.png not found".into())
    }
}

/// Finds the primary installed Chromium browser (Brave, Chrome, Edge).
pub fn find_installed_browser() -> Option<PathBuf> {
    let rel_candidates = [
        r"BraveSoftware\Brave-Browser\Application\brave.exe",
        r"Google\Chrome\Application\chrome.exe",
        r"Microsoft\Edge\Application\msedge.exe",
    ];
    let env_roots = ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"];
    for rel in rel_candidates {
        for var in env_roots {
            if let Some(base) = std::env::var_os(var) {
                let p = PathBuf::from(base).join(rel);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }

    None
}

/// Checks whether the given browser executable image is currently running.
pub fn is_browser_running(exe_path: &Path) -> bool {
    #[cfg(windows)]
    {
        let Some(image_name) = exe_path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        if image_name.is_empty() {
            return false;
        }
        let mut cmd = std::process::Command::new(wallpaper_core::system_tool("tasklist"));
        cmd.args(["/FI", &format!("IMAGENAME eq {image_name}"), "/NH"]);
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        match cmd.output() {
            Ok(out) => {
                let stdout = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
                stdout.contains(&image_name.to_ascii_lowercase())
            }
            Err(_) => false,
        }
    }

    #[cfg(not(windows))]
    {
        let _ = exe_path;
        false
    }
}

/// Returns the browser-specific extensions management URL for the given Chromium executable.
pub fn browser_extensions_url(exe_path: &Path) -> &'static str {
    let name = exe_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name.contains("brave") {
        "brave://extensions"
    } else if name.contains("msedge") || name.contains("edge") {
        "edge://extensions"
    } else if name.contains("vivaldi") {
        "vivaldi://extensions"
    } else if name.contains("opera") {
        "opera://extensions"
    } else {
        "chrome://extensions"
    }
}

/// Launches a Chromium browser in an isolated profile with the unpacked extension pre-loaded
/// and opens `start_url`.
///
/// Using `--user-data-dir` bypasses Chromium singleton IPC when the user's main browser
/// (e.g. Brave or Chrome) is already running.
pub fn launch_browser_with_extension_url(
    browser_exe: Option<&Path>,
    start_url: &str,
) -> Result<(), String> {
    let browser = match browser_exe {
        Some(p) => p.to_path_buf(),
        None => find_installed_browser()
            .ok_or_else(|| "No Chromium browser (Brave, Chrome, Edge) found".to_string())?,
    };
    let unpacked = ensure_canonical_unpacked()?;
    let profile_dir = isolated_browser_profile_dir();
    if let Err(e) = std::fs::create_dir_all(&profile_dir) {
        return Err(format!(
            "Failed to create isolated browser profile dir: {e}"
        ));
    }

    let mut cmd = std::process::Command::new(browser);
    cmd.arg(format!("--user-data-dir={}", profile_dir.display()));
    cmd.arg(format!("--load-extension={}", unpacked.display()));
    cmd.arg("--no-first-run");
    cmd.arg("--no-default-browser-check");
    cmd.arg(start_url);
    cmd.spawn()
        .map_err(|e| format!("Failed to spawn browser: {e}"))?;
    Ok(())
}

/// Syncs the canonical unpacked extension directory and opens the main browser's extensions page.
pub fn open_browser_extensions_page() -> Result<(PathBuf, &'static str), String> {
    let unpacked = ensure_canonical_unpacked()?;
    let browser = find_installed_browser()
        .ok_or_else(|| "No Chromium browser (Brave, Chrome, Edge) found".to_string())?;
    let url = browser_extensions_url(&browser);
    std::process::Command::new(&browser)
        .arg(url)
        .spawn()
        .map_err(|e| format!("Failed to open {url}: {e}"))?;
    Ok((unpacked, url))
}

fn find_cws_zip_in_dir(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.starts_with("RustWallpaper-ChromeWebStore-") && name.ends_with(".zip") {
                    return std::fs::canonicalize(&path).ok().or(Some(path));
                }
            }
        }
    }
    None
}

/// Searches next to the executable and in `dist/` for a Chrome Web Store submission ZIP.
pub fn find_cws_zip_candidate() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            for sub in [".", "extension", "dist"] {
                let dir = parent.join(sub);
                if let Some(found) = find_cws_zip_in_dir(&dir) {
                    return Some(found);
                }
            }
        }
    }

    for dir in ["dist", "../../dist", "."] {
        if let Some(found) = find_cws_zip_in_dir(Path::new(dir)) {
            return Some(found);
        }
    }

    None
}

/// Detection status for a single Chromium-based browser.
#[derive(Debug, Clone)]
pub struct BrowserDetection {
    pub name: String,
    pub exe_path: Option<String>,
    pub registered: bool,
}

/// Overall browser companion extension installation and registration status.
#[derive(Debug, Clone)]
pub struct ExtensionStatus {
    pub registered: bool,
    pub crx_available: bool,
    pub crx_path: Option<String>,
    pub unpacked_available: bool,
    pub browsers: Vec<BrowserDetection>,
    pub extension_id: String,
    pub version: String,
}

#[cfg(windows)]
fn is_reg_key_present(subkey: &str) -> bool {
    let wide_key: Vec<u16> = std::ffi::OsStr::new(subkey)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut hkey = HKEY::default();
    unsafe {
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            if RegOpenKeyExW(root, PCWSTR(wide_key.as_ptr()), 0, KEY_READ, &mut hkey).is_ok() {
                let _ = RegCloseKey(hkey);
                return true;
            }
        }
    }
    false
}

#[cfg(windows)]
fn find_browser_exe_in_roots(rel_path: &str) -> Option<String> {
    let roots = ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"];
    for var in roots {
        if let Some(base) = std::env::var_os(var) {
            let candidate = PathBuf::from(base).join(rel_path);
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    None
}

/// Returns the current browser companion extension status across supported browsers.
pub fn get_extension_status() -> ExtensionStatus {
    // No CRX package is shipped any more; the fields remain for IPC compatibility.
    let crx_available = false;
    let crx_path = None;
    let unpacked_available = find_unpacked_candidate().is_some();

    #[cfg(windows)]
    let browsers = {
        let specs = [
            (
                "Google Chrome",
                r"Google\Chrome\Application\chrome.exe",
                r"Software\Google\Chrome\Extensions",
            ),
            (
                "Microsoft Edge",
                r"Microsoft\Edge\Application\msedge.exe",
                r"Software\Microsoft\Edge\Extensions",
            ),
            (
                "Brave",
                r"BraveSoftware\Brave-Browser\Application\brave.exe",
                r"Software\BraveSoftware\Brave-Browser\Extensions",
            ),
        ];
        specs
            .into_iter()
            .map(|(name, exe_rel, reg_base)| {
                let full_key = format!(r"{reg_base}\{EXTENSION_ID}");
                BrowserDetection {
                    name: name.to_string(),
                    exe_path: find_browser_exe_in_roots(exe_rel),
                    registered: is_reg_key_present(&full_key),
                }
            })
            .collect::<Vec<_>>()
    };

    #[cfg(not(windows))]
    let browsers = Vec::new();

    ExtensionStatus {
        registered: is_browser_extension_registered(),
        crx_available,
        crx_path,
        unpacked_available,
        browsers,
        extension_id: EXTENSION_ID.to_string(),
        version: EXTENSION_VERSION.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_extensions_url_maps_known_chromium_browsers() {
        assert_eq!(
            browser_extensions_url(Path::new(
                r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe"
            )),
            "brave://extensions"
        );
        assert_eq!(
            browser_extensions_url(Path::new(
                r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
            )),
            "edge://extensions"
        );
        assert_eq!(
            browser_extensions_url(Path::new(r"C:\Program Files\Vivaldi\vivaldi.exe")),
            "vivaldi://extensions"
        );
        assert_eq!(
            browser_extensions_url(Path::new(r"C:\Program Files\Opera\opera.exe")),
            "opera://extensions"
        );
        assert_eq!(
            browser_extensions_url(Path::new(
                r"C:\Program Files\Google\Chrome\Application\chrome.exe"
            )),
            "chrome://extensions"
        );
    }

    #[test]
    fn isolated_browser_profile_dir_is_under_rustwallpaper_extension() {
        let dir = isolated_browser_profile_dir();
        let s = dir.to_string_lossy().replace('\\', "/");
        assert!(
            s.ends_with("RustWallpaper/extension/browser-profile"),
            "unexpected isolated profile dir: {s}"
        );
    }

    #[test]
    fn find_source_unpacked_candidate_locates_workspace_extension() {
        let candidate = find_source_unpacked_candidate();
        assert!(
            candidate.is_some(),
            "Should find unpacked extension manifest.json in workspace"
        );
        assert!(candidate.unwrap().join("manifest.json").is_file());
    }

    #[test]
    fn copy_extension_tree_copies_icons_and_skips_nested_unpacked() {
        let root = std::env::temp_dir().join(format!(
            "rw-ext-copy-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(src.join("icons")).unwrap();
        std::fs::create_dir_all(src.join("unpacked")).unwrap();
        std::fs::write(src.join("manifest.json"), "{}").unwrap();
        std::fs::write(src.join("icons").join("icon-16.png"), b"png").unwrap();
        std::fs::write(src.join("unpacked").join("manifest.json"), "{}").unwrap();
        std::fs::write(src.join("chrome.crx"), b"crx").unwrap();
        std::fs::write(src.join("register-browser-extension.cmd"), b"cmd").unwrap();
        std::fs::write(src.join("README.md"), b"readme").unwrap();

        copy_extension_tree(&src, &dst).unwrap();

        assert!(dst.join("manifest.json").is_file());
        assert!(dst.join("icons").join("icon-16.png").is_file());
        assert!(!dst.join("unpacked").exists());
        assert!(!dst.join("chrome.crx").exists());
        assert!(!dst.join("register-browser-extension.cmd").exists());
        assert!(!dst.join("README.md").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cleanup_only_selects_entries_owned_by_this_app() {
        let forcelist = vec![
            (
                "1".to_string(),
                "otherext;https://example.com/u.xml".to_string(),
            ),
            (
                "2".to_string(),
                format!("{EXTENSION_ID};file:///C:/x/chrome.crx"),
            ),
        ];
        assert_eq!(
            filter_forcelist_removals(&forcelist, EXTENSION_ID),
            vec!["2"]
        );

        let settings = format!(r#"{{"otherext":{{}},"{EXTENSION_ID}":{{}}}}"#);
        assert_eq!(
            remove_from_extension_settings(&settings, EXTENSION_ID),
            Some(Some(r#"{"otherext":{}}"#.to_string()))
        );
    }
}
