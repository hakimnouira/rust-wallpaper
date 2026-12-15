//! Browser extension registry integration for Chromium browsers (Chrome, Edge, Brave, Opera, Vivaldi).
//!
//! Configures the Windows Registry so that when users launch their browser,
//! Chromium detects the external extension and displays the native prompt:
//! "'RustWallpaper Companion' was added by another program on your computer. [Enable extension]"

use std::path::{Path, PathBuf};
use tracing::{info, warn};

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
pub const EXTENSION_VERSION: &str = "1.5.2";
/// The update URL used in HKCU/HKLM External Extensions keys.
/// NOTE: for the policy ExtensionInstallForcelist we use a file:// URL that points
/// directly to the CRX so Chrome/Brave accept it without a live HTTP server.
pub const UPDATE_URL: &str = "http://127.0.0.1:24242/extension/update.xml";
pub const UPDATE_URL_FALLBACK: &str = "https://clients2.google.com/service/update2/crx";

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

/// Copies the CRX to canonical LocalAppData and prepares the local update.xml manifest.
/// Returns the canonical CRX path.
pub fn ensure_canonical_crx(source_crx: &Path) -> Result<PathBuf, String> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs_fallback().unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\RustWallpaper"))
        });

    let target_dir = local_app_data.join("RustWallpaper").join("extension");
    if let Err(e) = std::fs::create_dir_all(&target_dir) {
        warn!(%e, "Could not create canonical extension directory, using source directly");
        return Ok(source_crx.to_path_buf());
    }

    let target_crx = target_dir.join("chrome.crx");
    if source_crx != target_crx {
        if let Err(e) = std::fs::copy(source_crx, &target_crx) {
            warn!(%e, "Failed to copy CRX to canonical path, falling back to source");
            return Ok(source_crx.to_path_buf());
        }
    }

    // Write local update.xml for the HTTP bridge (used by HKCU External Extensions keys only)
    let update_xml = format!(
        "<?xml version='1.0' encoding='UTF-8'?>\n\
<gupdate xmlns='http://www.google.com/update2/response' protocol='2.0'>\n  \
  <app appid='{EXTENSION_ID}'>\n    \
    <updatecheck codebase='http://127.0.0.1:24242/extension/rust-wallpaper.crx' version='{EXTENSION_VERSION}' />\n  \
  </app>\n\
</gupdate>\n"
    );
    let target_xml = target_dir.join("update.xml");
    let _ = std::fs::write(target_xml, update_xml);

    Ok(target_crx)
}

/// Builds a `file:///` update URL from a CRX path.
/// Chrome/Brave accept file:// URLs in ExtensionInstallForcelist when no web store is used.
fn file_update_url(crx_path: &Path) -> String {
    // Convert Windows path to file:// URI:  C:\foo\bar.crx → file:///C:/foo/bar.crx
    let forward = crx_path.to_string_lossy().replace('\\', "/");
    // Strip \\?\ prefix added by canonicalize
    let forward = forward.trim_start_matches("//?/");
    format!("file:///{forward}")
}

fn dirs_fallback() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("AppData").join("Local"))
}

fn next_available_policy_index(existing: &[(String, String)], extra_used: &[String]) -> usize {
    let mut used = std::collections::HashSet::<usize>::new();
    for (name, _) in existing {
        if let Ok(idx) = name.trim().parse::<usize>() {
            if idx > 0 {
                used.insert(idx);
            }
        }
    }
    for name in extra_used {
        if let Ok(idx) = name.trim().parse::<usize>() {
            if idx > 0 {
                used.insert(idx);
            }
        }
    }
    let mut candidate = 1usize;
    while used.contains(&candidate) {
        candidate += 1;
    }
    candidate
}

fn is_owned_forcelist_value(value: &str, extension_id: &str) -> bool {
    let trimmed = value.trim();
    trimmed == extension_id
        || trimmed
            .strip_prefix(extension_id)
            .is_some_and(|rest| rest.starts_with(';'))
}

fn merge_forcelist_entries(
    existing: &[(String, String)],
    extension_id: &str,
    update_url: &str,
) -> (Vec<(String, String)>, Vec<String>) {
    let desired = format!("{extension_id};{update_url}");
    let mut to_set = Vec::new();
    let mut to_delete = Vec::new();
    let mut kept_name: Option<String> = None;

    for (name, val) in existing {
        if is_owned_forcelist_value(val, extension_id) {
            if kept_name.is_none() {
                kept_name = Some(name.clone());
                if val != &desired {
                    to_set.push((name.clone(), desired.clone()));
                }
            } else {
                to_delete.push(name.clone());
            }
        }
    }

    if kept_name.is_none() {
        let idx = next_available_policy_index(existing, &[]);
        to_set.push((idx.to_string(), desired));
    }

    (to_set, to_delete)
}

fn filter_forcelist_removals(existing: &[(String, String)], extension_id: &str) -> Vec<String> {
    existing
        .iter()
        .filter(|(_, val)| is_owned_forcelist_value(val, extension_id))
        .map(|(name, _)| name.clone())
        .collect()
}

fn scoped_install_sources(policy_update_url: &str) -> Vec<String> {
    vec![
        policy_update_url.to_string(),
        "http://127.0.0.1:24242/*".to_string(),
    ]
}

fn merge_install_sources(
    existing: &[(String, String)],
    required_sources: &[String],
) -> Vec<(String, String)> {
    let mut to_set = Vec::new();
    let mut extra_used = Vec::new();

    for req in required_sources {
        let already_present = existing
            .iter()
            .any(|(_, val)| val.trim().eq_ignore_ascii_case(req));
        if !already_present {
            let idx = next_available_policy_index(existing, &extra_used).to_string();
            extra_used.push(idx.clone());
            to_set.push((idx, req.clone()));
        }
    }

    to_set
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

fn merge_extension_settings(
    existing_json: Option<&str>,
    extension_id: &str,
    update_url: &str,
) -> String {
    let mut root = existing_json
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();

    root.insert(
        extension_id.to_string(),
        serde_json::json!({
            "installation_mode": "normal_installed",
            "update_url": update_url,
        }),
    );

    serde_json::Value::Object(root).to_string()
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

/// Registers the RustWallpaper Companion extension in both current user and machine registry.
pub fn register_browser_extension(custom_crx_path: Option<&Path>) -> Result<(), String> {
    #[cfg(windows)]
    {
        let raw_crx = match custom_crx_path {
            Some(p) if p.is_file() => std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()),
            _ => find_crx_candidate().ok_or_else(|| {
                "Could not find chrome.crx package to register with browsers".to_string()
            })?,
        };

        let crx_path = ensure_canonical_crx(&raw_crx).unwrap_or(raw_crx);
        let _ = ensure_canonical_unpacked();

        let mut crx_str = crx_path.to_string_lossy().to_string();
        if let Some(stripped) = crx_str.strip_prefix(r"\\?\") {
            crx_str = stripped.to_string();
        }

        // Build the file:// URL for policy-based forced installation.
        // Chrome/Brave reject localhost update_urls in ExtensionInstallForcelist;
        // a file:// pointing directly to the CRX is accepted without a live server.
        let policy_update_url = file_update_url(&crx_path);

        let mut registered_browsers = 0;
        let mut errors = Vec::new();

        // 1. Register in standard Chromium External Extensions (both HKCU and HKLM).
        //    Chromium rejects keys that contain BOTH "path" and "update_url", so write
        //    ONLY "path" + "version" for local CRX and remove any stale "update_url".
        for base_key in BROWSER_REG_KEYS {
            let full_key = format!(r"{base_key}\{EXTENSION_ID}");

            // Try HKCU
            delete_reg_value(HKEY_CURRENT_USER, &full_key, "update_url");
            match set_reg_values(
                HKEY_CURRENT_USER,
                &full_key,
                &[("path", &crx_str), ("version", EXTENSION_VERSION)],
            ) {
                Ok(()) => {
                    registered_browsers += 1;
                    info!(%full_key, "Successfully registered browser external extension in HKCU");
                }
                Err(error) => {
                    warn!(%full_key, %error, "Failed to write browser external extension key in HKCU");
                    errors.push(format!("HKCU\\{full_key}: {error}"));
                }
            }

            // Try HKLM (succeeds when running with Administrator privileges or in installer)
            delete_reg_value(HKEY_LOCAL_MACHINE, &full_key, "update_url");
            let _ = set_reg_values(
                HKEY_LOCAL_MACHINE,
                &full_key,
                &[("path", &crx_str), ("version", EXTENSION_VERSION)],
            );
        }

        // 2. Configure Chromium Enterprise Policies (ExtensionSettings, Forcelist, Sources)
        // CRITICAL: Use file:// URL in policy keys — Chrome/Brave reject localhost update URLs
        // in ExtensionInstallForcelist. file:// points directly to the CRX on disk.
        let required_sources = scoped_install_sources(&policy_update_url);

        for policy_root in BROWSER_POLICY_ROOTS {
            for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
                // ExtensionSettings JSON — merge with any existing extension policies
                let existing_settings = read_reg_sz(root, policy_root, "ExtensionSettings");
                let merged_settings = merge_extension_settings(
                    existing_settings.as_deref(),
                    EXTENSION_ID,
                    &policy_update_url,
                );
                let _ = set_reg_values(
                    root,
                    policy_root,
                    &[("ExtensionSettings", &merged_settings)],
                );

                // ExtensionInstallForcelist — preserve unrelated entries & existing indices
                let forcelist_key = format!(r"{policy_root}\ExtensionInstallForcelist");
                let existing_forcelist = enum_reg_sz_values(root, &forcelist_key);
                let (to_set, to_delete) =
                    merge_forcelist_entries(&existing_forcelist, EXTENSION_ID, &policy_update_url);
                for name in to_delete {
                    delete_reg_value(root, &forcelist_key, &name);
                }
                if !to_set.is_empty() {
                    let refs: Vec<(&str, &str)> = to_set
                        .iter()
                        .map(|(k, v)| (k.as_str(), v.as_str()))
                        .collect();
                    let _ = set_reg_values(root, &forcelist_key, &refs);
                }

                // ExtensionInstallSources: whitelist only RustWallpaper's own CRX / local bridge
                let sources_key = format!(r"{policy_root}\ExtensionInstallSources");
                let existing_sources = enum_reg_sz_values(root, &sources_key);
                let sources_to_set = merge_install_sources(&existing_sources, &required_sources);
                if !sources_to_set.is_empty() {
                    let refs: Vec<(&str, &str)> = sources_to_set
                        .iter()
                        .map(|(k, v)| (k.as_str(), v.as_str()))
                        .collect();
                    let _ = set_reg_values(root, &sources_key, &refs);
                }
            }
        }

        if registered_browsers == 0 {
            return Err(format!(
                "Could not register the extension in any supported browser: {}",
                errors.join("; ")
            ));
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        Err("Browser extension registration is only supported on Windows".into())
    }
}

/// Triggers elevated registration via UAC so machine-wide HKLM keys and enterprise policies are applied.
pub fn register_browser_extension_elevated() -> Result<(), String> {
    #[cfg(windows)]
    {
        // First register current user keys
        let _ = register_browser_extension(None);

        let crx = find_crx_candidate()
            .map(|p| ensure_canonical_crx(&p).unwrap_or(p))
            .ok_or_else(|| "Could not locate chrome.crx package".to_string())?;

        let crx_str = crx.to_string_lossy().replace('\\', "\\\\");

        let script = format!(
            r#"$extId = '{EXTENSION_ID}'; $crx = '{crx_str}'; $upd = '{UPDATE_URL}';
$hklmPaths = @('Software\Google\Chrome\Extensions', 'Software\Microsoft\Edge\Extensions', 'Software\BraveSoftware\Brave-Browser\Extensions', 'Software\BraveSoftware\Brave\Extensions', 'Software\WOW6432Node\Google\Chrome\Extensions', 'Software\WOW6432Node\Microsoft\Edge\Extensions', 'Software\WOW6432Node\BraveSoftware\Brave-Browser\Extensions', 'Software\WOW6432Node\BraveSoftware\Brave\Extensions');
foreach ($p in $hklmPaths) {{
    $k = "HKLM:\$p\$extId";
    New-Item -Path $k -Force | Out-Null;
    Set-ItemProperty -Path $k -Name 'path' -Value $crx;
    Set-ItemProperty -Path $k -Name 'version' -Value '{EXTENSION_VERSION}';
    Remove-ItemProperty -Path $k -Name 'update_url' -ErrorAction SilentlyContinue;
}}
$policyRoots = @('Software\Policies\Google\Chrome', 'Software\Policies\Microsoft\Edge', 'Software\Policies\BraveSoftware\Brave', 'Software\Policies\BraveSoftware\Brave-Browser');
foreach ($pr in $policyRoots) {{
    $fk = "HKLM:\$pr\ExtensionInstallForcelist";
    New-Item -Path $fk -Force | Out-Null;
    $existingFk = Get-ItemProperty -Path $fk -ErrorAction SilentlyContinue;
    $nextFk = 1;
    $foundFk = $false;
    if ($existingFk) {{
        foreach ($prop in $existingFk.PSObject.Properties) {{
            if ($prop.Name -notmatch '^PS') {{
                if ($prop.Value -like "$extId;*") {{ Set-ItemProperty -Path $fk -Name $prop.Name -Value "$extId;$upd"; $foundFk = $true; }}
                if ($prop.Name -match '^\d+$' -and [int]$prop.Name -ge $nextFk) {{ $nextFk = [int]$prop.Name + 1; }}
            }}
        }}
    }}
    if (-not $foundFk) {{ Set-ItemProperty -Path $fk -Name "$nextFk" -Value "$extId;$upd"; }}
    $sk = "HKLM:\$pr\ExtensionInstallSources";
    New-Item -Path $sk -Force | Out-Null;
    $existingSk = Get-ItemProperty -Path $sk -ErrorAction SilentlyContinue;
    $hasLocal = $false; $nextSk = 1;
    if ($existingSk) {{
        foreach ($prop in $existingSk.PSObject.Properties) {{
            if ($prop.Name -notmatch '^PS') {{
                if ($prop.Value -eq 'http://127.0.0.1:24242/*') {{ $hasLocal = $true; }}
                if ($prop.Name -match '^\d+$' -and [int]$prop.Name -ge $nextSk) {{ $nextSk = [int]$prop.Name + 1; }}
            }}
        }}
    }}
    if (-not $hasLocal) {{ Set-ItemProperty -Path $sk -Name "$nextSk" -Value 'http://127.0.0.1:24242/*'; }}
    New-Item -Path "HKLM:\$pr" -Force | Out-Null;
    $es = (Get-ItemProperty -Path "HKLM:\$pr" -Name 'ExtensionSettings' -ErrorAction SilentlyContinue).ExtensionSettings;
    $obj = @{{}};
    if ($es) {{ try {{ $parsed = $es | ConvertFrom-Json -AsHashtable; if ($parsed) {{ $obj = $parsed; }} }} catch {{}} }}
    $obj[$extId] = @{{ installation_mode = 'normal_installed'; update_url = $upd }};
    Set-ItemProperty -Path "HKLM:\$pr" -Name 'ExtensionSettings' -Value ($obj | ConvertTo-Json -Compress);
}}
"#
        );

        let mut cmd = std::process::Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &format!(
                "Start-Process powershell -WindowStyle Hidden -Verb RunAs -ArgumentList '-NoProfile -Command \"{}\"'",
                script.replace('"', "\\\"")
            ),
        ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let status = cmd
            .status()
            .map_err(|e| format!("Failed to spawn elevated PowerShell: {e}"))?;

        if status.success() {
            Ok(())
        } else {
            Err("Elevation request was rejected or failed".into())
        }
    }

    #[cfg(not(windows))]
    {
        Err("Elevated registration is only supported on Windows".into())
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

/// Unregisters the browser extension from all supported browser registry keys.
pub fn unregister_browser_extension() {
    #[cfg(windows)]
    {
        for base_key in BROWSER_REG_KEYS {
            let full_key = format!(r"{base_key}\{EXTENSION_ID}");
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
                for name in filter_forcelist_removals(&existing_forcelist, EXTENSION_ID) {
                    delete_reg_value(root, &forcelist, &name);
                }

                let existing_sources = enum_reg_sz_values(root, &sources);
                for name in filter_install_source_removals(&existing_sources) {
                    delete_reg_value(root, &sources, &name);
                }

                if let Some(existing_settings) = read_reg_sz(root, policy_root, "ExtensionSettings")
                {
                    match remove_from_extension_settings(&existing_settings, EXTENSION_ID) {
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

/// Attempts to locate the bundled or installed `chrome.crx` package.
pub fn find_crx_candidate() -> Option<PathBuf> {
    // 1. Next to current executable
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            for sub in [
                "extension/chrome.crx",
                "chrome.crx",
                "RustWallpaper-Extension.crx",
                "extensions/chrome.crx",
            ] {
                let p = parent.join(sub);
                if p.is_file() {
                    return std::fs::canonicalize(&p).ok().or(Some(p));
                }
            }
        }
    }

    // 2. Canonical LocalAppData path
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let p = PathBuf::from(local_app_data)
            .join("RustWallpaper")
            .join("extension")
            .join("chrome.crx");
        if p.is_file() {
            return std::fs::canonicalize(&p).ok().or(Some(p));
        }
    }

    // 3. Relative to working directory (development & test paths)
    for dir in [
        "extensions",
        "../../extensions",
        "dist/extension",
        "../../dist/extension",
        "dist/extensions",
        "dist",
        "../../dist",
        "target/release/extension",
        "target/debug/extension",
    ] {
        let p = PathBuf::from(dir).join("chrome.crx");
        if p.is_file() {
            return std::fs::canonicalize(&p).ok().or(Some(p));
        }
    }

    None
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

/// Injects `--load-extension="<unpacked_path>"` into all user browser shortcuts (Desktop, Taskbar, Start Menu).
pub fn enable_browser_shortcut_integration() -> Result<usize, String> {
    #[cfg(windows)]
    {
        let unpacked = ensure_canonical_unpacked()?;
        let unpacked_str = unpacked.to_string_lossy().replace('\'', "''");

        let ps_script = format!(
            r#"$extPath = '{unpacked_str}';
$sh = New-Object -ComObject WScript.Shell;
$count = 0;
$searchDirs = @(
    "$([Environment]::GetFolderPath('Desktop'))",
    "$env:PUBLIC\Desktop",
    "$env:APPDATA\Microsoft\Windows\Start Menu\Programs",
    "$env:PROGRAMDATA\Microsoft\Windows\Start Menu\Programs",
    "$env:APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"
);
foreach ($dir in $searchDirs) {{
    if (Test-Path $dir) {{
        Get-ChildItem -Path $dir -Filter '*.lnk' -Recurse -ErrorAction SilentlyContinue | ForEach-Object {{
            try {{
                $sc = $sh.CreateShortcut($_.FullName);
                $target = $sc.TargetPath;
                if ($target -match '(brave|chrome|msedge)\.exe$') {{
                    $args = $sc.Arguments;
                    if ($args -notmatch '--load-extension') {{
                        $sc.Arguments = "$args --load-extension=`"$extPath`"".Trim();
                        $sc.Save();
                        $count++;
                    }}
                }}
            }} catch {{}}
        }}
    }}
}}
Write-Output $count
"#
        );

        let mut cmd = std::process::Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &ps_script,
        ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let output = cmd
            .output()
            .map_err(|e| format!("Failed to execute PowerShell shortcut injector: {e}"))?;

        let out_str = String::from_utf8_lossy(&output.stdout);
        let count: usize = out_str
            .trim()
            .lines()
            .last()
            .unwrap_or("0")
            .parse()
            .unwrap_or(0);
        Ok(count)
    }

    #[cfg(not(windows))]
    {
        Err("Shortcut integration is only supported on Windows".into())
    }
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
        let mut cmd = std::process::Command::new("tasklist");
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

/// Returns `true` when the canonical unpacked extension matches `EXTENSION_VERSION`
/// and the browser extension registry keys are already present.
pub fn is_canonical_extension_up_to_date() -> bool {
    if !is_browser_extension_registered() {
        return false;
    }
    let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") else {
        return false;
    };
    let manifest_path = PathBuf::from(local_app_data)
        .join("RustWallpaper")
        .join("extension")
        .join("unpacked")
        .join("manifest.json");
    let Ok(text) = std::fs::read_to_string(manifest_path) else {
        return false;
    };
    text.contains(&format!("\"{EXTENSION_VERSION}\""))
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

/// Launches a Chromium browser in an isolated profile with the unpacked extension pre-loaded.
pub fn launch_browser_with_extension(browser_exe: Option<&Path>) -> Result<(), String> {
    launch_browser_with_extension_url(browser_exe, "http://127.0.0.1:24242/extension/install")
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
    let crx = find_crx_candidate();
    let crx_available = crx.is_some();
    let crx_path = crx.map(|p| p.to_string_lossy().into_owned());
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

/// Enables and registers the browser companion extension, returning the number of browsers registered.
pub fn enable_extension() -> Result<usize, String> {
    register_browser_extension(None)?;
    let status = get_extension_status();
    let count = status.browsers.iter().filter(|b| b.registered).count();
    Ok(count.max(usize::from(status.registered)))
}

/// Disables and unregisters the browser companion extension from all supported browsers.
pub fn disable_extension() {
    unregister_browser_extension();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_browser_extension_lifecycle() {
        let crx = find_crx_candidate();
        assert!(crx.is_some(), "CRX candidate should be found in workspace");

        let res = register_browser_extension(None);
        assert!(res.is_ok(), "Registration should succeed: {:?}", res.err());

        assert!(
            is_browser_extension_registered(),
            "Extension should be detected as registered"
        );

        let unpacked = copy_extension_path_hint();
        assert!(
            unpacked.join("manifest.json").is_file(),
            "copy_extension_path_hint should point to unpacked manifest.json"
        );
        let manifest_text = std::fs::read_to_string(unpacked.join("manifest.json")).unwrap();
        assert!(
            manifest_text.contains("\"version\""),
            "Unpacked manifest.json should contain a version field"
        );
    }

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
    fn forcelist_merge_and_removal_preserves_unrelated_entries() {
        let existing = vec![
            (
                "1".to_string(),
                "otherext123;https://clients2.google.com/service/update2/crx".to_string(),
            ),
            (
                "3".to_string(),
                "anotherext;https://example.com/u".to_string(),
            ),
        ];

        let (to_set, to_delete) = merge_forcelist_entries(
            &existing,
            EXTENSION_ID,
            "file:///C:/Users/Alice/AppData/Local/RustWallpaper/extension/chrome.crx",
        );
        assert!(to_delete.is_empty());
        assert_eq!(
            to_set,
            vec![(
                "2".to_string(),
                format!(
                    "{EXTENSION_ID};file:///C:/Users/Alice/AppData/Local/RustWallpaper/extension/chrome.crx"
                )
            )]
        );

        let after_register = vec![existing[0].clone(), to_set[0].clone(), existing[1].clone()];
        let removals = filter_forcelist_removals(&after_register, EXTENSION_ID);
        assert_eq!(removals, vec!["2".to_string()]);
    }

    #[test]
    fn install_sources_merge_and_removal_excludes_all_urls_and_preserves_others() {
        let existing = vec![
            ("1".to_string(), "https://corp.example.com/*".to_string()),
            ("2".to_string(), "<all_urls>".to_string()),
        ];
        let required = scoped_install_sources(
            "file:///C:/Users/Alice/AppData/Local/RustWallpaper/extension/chrome.crx",
        );
        assert!(!required
            .iter()
            .any(|s| s == "<all_urls>" || s == "file:///*"));

        let to_set = merge_install_sources(&existing, &required);
        assert_eq!(to_set.len(), 2);
        assert_eq!(to_set[0].0, "3");
        assert_eq!(to_set[1].0, "4");

        let mut combined = existing.clone();
        combined.extend(to_set);
        let removals = filter_install_source_removals(&combined);
        assert_eq!(removals, vec!["3".to_string(), "4".to_string()]);
    }

    #[test]
    fn extension_settings_merge_and_removal_preserves_other_extensions() {
        let existing = r#"{"otherext":{"installation_mode":"force_installed"}}"#;
        let merged = merge_extension_settings(
            Some(existing),
            EXTENSION_ID,
            "file:///C:/Users/Alice/AppData/Local/RustWallpaper/extension/chrome.crx",
        );
        let parsed: serde_json::Value = serde_json::from_str(&merged).unwrap();
        assert!(parsed.get("otherext").is_some());
        assert!(parsed.get(EXTENSION_ID).is_some());

        // Removing RustWallpaper leaves otherext intact
        let after_remove = remove_from_extension_settings(&merged, EXTENSION_ID);
        let Some(Some(remaining_json)) = after_remove else {
            panic!("expected remaining ExtensionSettings JSON");
        };
        let remaining: serde_json::Value = serde_json::from_str(&remaining_json).unwrap();
        assert!(remaining.get("otherext").is_some());
        assert!(remaining.get(EXTENSION_ID).is_none());

        // Removing the last entry returns Some(None) so the value is deleted
        assert_eq!(
            remove_from_extension_settings(&remaining_json, "otherext"),
            Some(None)
        );
    }
}
