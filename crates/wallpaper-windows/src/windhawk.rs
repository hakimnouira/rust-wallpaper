//! Official Windhawk installation detection and `windhawk-cli.exe` bridge.
//!
//! Strictly delegates mod installation, enabling, disabling, and removal to the
//! official Windhawk application/CLI (triggering standard Windows UAC elevation
//! when required). Never performs any DLL injection of its own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use wallpaper_core::windhawk::{is_valid_mod_id, mod_source_url};

/// Detected Windhawk installation state on this PC.
#[derive(Debug, Clone, Default)]
pub struct WindhawkStatus {
    pub installed: bool,
    pub exe_path: Option<PathBuf>,
    pub cli_path: Option<PathBuf>,
    pub version: Option<String>,
    /// True when the `windhawk://` protocol handler is registered (Windhawk 2.0+).
    pub uri_registered: bool,
    /// Map of installed `mod_id -> enabled`.
    pub installed_mods: HashMap<String, bool>,
}

/// Detects whether Windhawk (and its official CLI) is installed, plus any installed mods.
pub fn detect_windhawk() -> WindhawkStatus {
    let mut status = WindhawkStatus::default();
    let mut roots: Vec<PathBuf> = vec![PathBuf::from(r"C:\Program Files\Windhawk")];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let lp = PathBuf::from(local);
        roots.push(lp.join("Programs").join("Windhawk"));
        roots.push(lp.join("Windhawk"));
    }
    if let Some(pf86) = std::env::var_os("ProgramFiles(x86)") {
        roots.push(PathBuf::from(pf86).join("Windhawk"));
    }

    #[cfg(windows)]
    if let Some((install_dir, ver)) = query_windhawk_registry_install() {
        status.version = ver;
        roots.insert(0, install_dir);
    }

    for root in roots {
        let exe = root.join("windhawk.exe");
        let cli = root.join("windhawk-cli.exe");
        if exe.is_file() || cli.is_file() {
            status.installed = true;
            if exe.is_file() {
                status.exe_path = Some(exe);
            }
            if cli.is_file() {
                status.cli_path = Some(cli);
            }
            break;
        }
    }

    if status.installed {
        #[cfg(windows)]
        {
            status.uri_registered = is_windhawk_uri_registered();
        }
        status.installed_mods = list_installed_mods(&status);
    }
    status
}

#[cfg(windows)]
fn is_windhawk_uri_registered() -> bool {
    use std::os::windows::process::CommandExt;
    for key in [r"HKCR\windhawk", r"HKCU\Software\Classes\windhawk"] {
        if let Ok(out) = std::process::Command::new(wallpaper_core::system_tool("reg.exe"))
            .args(["query", key])
            .creation_flags(0x0800_0000)
            .output()
        {
            if out.status.success() {
                return true;
            }
        }
    }
    false
}

#[cfg(windows)]
fn query_windhawk_registry_install() -> Option<(PathBuf, Option<String>)> {
    use std::os::windows::process::CommandExt;
    let keys = [
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Windhawk",
        r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Windhawk",
        r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Windhawk",
    ];
    for key in keys {
        let Ok(output) = std::process::Command::new(wallpaper_core::system_tool("reg.exe"))
            .args(["query", key])
            .creation_flags(0x0800_0000)
            .output()
        else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut dir = None;
        let mut ver = None;
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("InstallLocation") {
                let val = rest
                    .split("REG_SZ")
                    .nth(1)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if let Some(v) = val {
                    dir = Some(PathBuf::from(v.trim_matches('"')));
                }
            } else if let Some(rest) = trimmed.strip_prefix("DisplayVersion") {
                ver = rest
                    .split("REG_SZ")
                    .nth(1)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
        }
        if let Some(d) = dir {
            return Some((d, ver));
        }
    }
    None
}

/// Lists installed Windhawk mods (`mod_id -> enabled`) via `windhawk-cli.exe` when available,
/// falling back to a read-only registry check of `HKLM\SOFTWARE\Windhawk\Engine\Mods`.
pub fn list_installed_mods(status: &WindhawkStatus) -> HashMap<String, bool> {
    let mut out = HashMap::new();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Some(cli) = status.cli_path.as_ref() {
            if let Ok(res) = std::process::Command::new(cli)
                .args(["--json", "mod", "list"])
                .creation_flags(0x0800_0000)
                .output()
            {
                if res.status.success() {
                    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&res.stdout) {
                        if let Some(arr) = val
                            .as_array()
                            .or_else(|| val.get("mods").and_then(|m| m.as_array()))
                        {
                            for item in arr {
                                let id =
                                    item.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
                                if is_valid_mod_id(id) {
                                    let enabled = item
                                        .get("enabled")
                                        .and_then(|v| v.as_bool())
                                        .unwrap_or_else(|| {
                                            !item
                                                .get("disabled")
                                                .and_then(|v| v.as_bool())
                                                .unwrap_or(false)
                                        });
                                    out.insert(id.to_string(), enabled);
                                }
                            }
                            if !out.is_empty() {
                                return out;
                            }
                        }
                    }
                }
            }
        }
        // Fallback: read-only registry inspection (Windhawk 1.x / missing CLI)
        if let Ok(res) = std::process::Command::new(wallpaper_core::system_tool("reg.exe"))
            .args(["query", r"HKLM\SOFTWARE\Windhawk\Engine\Mods"])
            .creation_flags(0x0800_0000)
            .output()
        {
            if res.status.success() {
                let text = String::from_utf8_lossy(&res.stdout);
                for line in text.lines() {
                    let trimmed = line.trim();
                    if let Some(id) = trimmed.rsplit('\\').next() {
                        let clean = id.trim();
                        if is_valid_mod_id(clean) && trimmed.contains("Engine\\Mods\\") {
                            let disabled =
                                std::process::Command::new(wallpaper_core::system_tool("reg.exe"))
                                    .args([
                                        "query",
                                        &format!(r"HKLM\SOFTWARE\Windhawk\Engine\Mods\{clean}"),
                                        "/v",
                                        "Disabled",
                                    ])
                                    .creation_flags(0x0800_0000)
                                    .output()
                                    .ok()
                                    .map(|o| {
                                        let s = String::from_utf8_lossy(&o.stdout);
                                        s.contains("0x1")
                                    })
                                    .unwrap_or(false);
                            out.insert(clean.to_string(), !disabled);
                        }
                    }
                }
            }
        }
    }
    #[cfg(not(windows))]
    let _ = status;
    out
}

/// Launches the official Windhawk installer via `winget` in a visible terminal window
/// so the user explicitly approves UAC and sees installation progress.
pub fn launch_windhawk_winget_install() -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new(wallpaper_core::system_tool("cmd.exe"))
            .args([
                "/C",
                "start",
                "Install Windhawk",
                "cmd.exe",
                "/K",
                "winget install --id RamenSoftware.Windhawk -e --source winget",
            ])
            .spawn()
            .map_err(|e| format!("Failed to launch winget install: {e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    Err("Windhawk is only available on Windows".into())
}

/// Fetches the latest official Windhawk 2.0 release (`windhawk-cli.exe` + `windhawk://`)
/// from GitHub (`ramensoftware/windhawk`), downloads `windhawk_setup.exe`, and launches
/// it so the user explicitly approves UAC and runs the official installer.
pub fn download_and_launch_windhawk_2_installer() -> Result<String, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const FALLBACK_URL: &str = "https://github.com/ramensoftware/windhawk/releases/download/2.0.0-beta.1/windhawk_setup.exe";
        const RELEASES_API: &str =
            "https://api.github.com/repos/ramensoftware/windhawk/releases?per_page=10";
        const ALLOWED_PREFIX: &str = "https://github.com/ramensoftware/windhawk/releases/download/";

        let mut setup_url = FALLBACK_URL.to_string();
        let mut tag_label = "2.0.0-beta.1".to_string();

        if let Ok(api_out) = std::process::Command::new(wallpaper_core::system_tool("curl.exe"))
            .args([
                "-fsSL",
                "--max-time",
                "12",
                "-H",
                "User-Agent: RustWallpaper/2.1",
                RELEASES_API,
            ])
            .creation_flags(0x0800_0000)
            .output()
        {
            if api_out.status.success() {
                if let Ok(serde_json::Value::Array(arr)) =
                    serde_json::from_slice::<serde_json::Value>(&api_out.stdout)
                {
                    for rel in arr {
                        let tag = rel
                            .get("tag_name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim();
                        if !tag.starts_with('2') && !tag.starts_with("v2") {
                            continue;
                        }
                        if let Some(assets) = rel.get("assets").and_then(|a| a.as_array()) {
                            if let Some(url) = assets.iter().find_map(|asset| {
                                let name = asset.get("name").and_then(|n| n.as_str())?;
                                if name.eq_ignore_ascii_case("windhawk_setup.exe") {
                                    asset.get("browser_download_url").and_then(|u| u.as_str())
                                } else {
                                    None
                                }
                            }) {
                                if url.starts_with(ALLOWED_PREFIX) {
                                    setup_url = url.to_string();
                                    tag_label = tag.to_string();
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }

        if !setup_url.starts_with(ALLOWED_PREFIX) {
            return Err("Refused unexpected Windhawk installer URL.".into());
        }

        let tmp_dir = std::env::temp_dir().join("rustwallpaper-windhawk");
        std::fs::create_dir_all(&tmp_dir)
            .map_err(|e| format!("Failed to create temp directory: {e}"))?;
        let installer_path = tmp_dir.join("windhawk_2_setup.exe");

        let dl = std::process::Command::new(wallpaper_core::system_tool("curl.exe"))
            .args([
                "-fSL",
                "--max-time",
                "120",
                "-H",
                "User-Agent: RustWallpaper/2.1",
                "-o",
                &installer_path.to_string_lossy(),
                &setup_url,
            ])
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| format!("Failed to download Windhawk 2.0 installer: {e}"))?;
        if !dl.status.success() {
            return Err(format!(
                "Could not download Windhawk 2.0 setup ({}): {}",
                dl.status,
                String::from_utf8_lossy(&dl.stderr).trim()
            ));
        }

        std::process::Command::new(&installer_path)
            .spawn()
            .map_err(|e| format!("Failed to launch Windhawk 2.0 installer: {e}"))?;
        Ok(format!(
            "Launched official Windhawk {tag_label} installer (adds windhawk-cli.exe & windhawk://). Click 'Refresh Installed' after setup finishes."
        ))
    }
    #[cfg(not(windows))]
    Err("Windhawk is only available on Windows".into())
}

/// Opens the installed Windhawk desktop application.
pub fn open_windhawk_app(status: &WindhawkStatus) -> Result<(), String> {
    let exe = status
        .exe_path
        .as_ref()
        .ok_or_else(|| "Windhawk executable not found".to_string())?;
    std::process::Command::new(exe)
        .spawn()
        .map_err(|e| format!("Failed to launch Windhawk: {e}"))?;
    Ok(())
}

/// Opens a specific mod directly inside the installed Windhawk desktop app via the
/// official `windhawk://mods/<mod-id>` URI handler (supported in Windhawk 1.x & 2.x).
pub fn open_mod_in_windhawk(mod_id: &str) -> Result<(), String> {
    if !is_valid_mod_id(mod_id) {
        return Err("Invalid Windhawk mod id".into());
    }
    #[cfg(windows)]
    {
        let uri = format!("windhawk://mods/{mod_id}");
        std::process::Command::new(wallpaper_core::system_tool("cmd.exe"))
            .args(["/C", "start", "", &uri])
            .spawn()
            .map_err(|e| format!("Failed to open {uri}: {e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    Err("Windhawk is only available on Windows".into())
}

/// Downloads a `.wh.cpp` mod source file from `ramensoftware/windhawk-mods` and
/// invokes the official `windhawk-cli.exe` with UAC elevation if needed.
pub fn install_mod(status: &WindhawkStatus, mod_id: &str) -> Result<String, String> {
    if !is_valid_mod_id(mod_id) {
        return Err("Invalid Windhawk mod id".into());
    }
    let cli = status.cli_path.as_ref().ok_or_else(|| {
        "windhawk-cli.exe not found. Update Windhawk to 2.0+ or install mods directly inside the Windhawk app.".to_string()
    })?;

    let tmp_dir = std::env::temp_dir().join("rustwallpaper-windhawk");
    std::fs::create_dir_all(&tmp_dir)
        .map_err(|e| format!("Failed to create temp directory: {e}"))?;
    let cpp_path = tmp_dir.join(format!("{mod_id}.wh.cpp"));
    let url = mod_source_url(mod_id);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let dl = std::process::Command::new(wallpaper_core::system_tool("curl.exe"))
            .args([
                "-fsSL",
                "--max-time",
                "20",
                "-o",
                &cpp_path.to_string_lossy(),
                &url,
            ])
            .creation_flags(0x0800_0000)
            .output()
            .map_err(|e| format!("Failed to download mod source: {e}"))?;
        if !dl.status.success() {
            return Err(format!(
                "Could not download {mod_id}.wh.cpp from GitHub: {}",
                String::from_utf8_lossy(&dl.stderr).trim()
            ));
        }
        run_cli_elevated(
            cli,
            &["mod", "install", "--file", &cpp_path.to_string_lossy()],
        )?;
        Ok(format!("Requested install of '{mod_id}' via Windhawk CLI."))
    }
    #[cfg(not(windows))]
    {
        let _ = (cli, cpp_path, url);
        Err("Windhawk is only available on Windows".into())
    }
}

/// Runs `windhawk-cli.exe mod enable|disable|remove <mod_id>` with explicit UAC elevation.
pub fn manage_mod(status: &WindhawkStatus, action: &str, mod_id: &str) -> Result<String, String> {
    if !is_valid_mod_id(mod_id) {
        return Err("Invalid Windhawk mod id".into());
    }
    if !matches!(action, "enable" | "disable" | "remove") {
        return Err("Unsupported Windhawk CLI action".into());
    }
    let cli = status.cli_path.as_ref().ok_or_else(|| {
        "windhawk-cli.exe not found. Update Windhawk to 2.0+ or manage this mod inside Windhawk.".to_string()
    })?;
    #[cfg(windows)]
    {
        run_cli_elevated(cli, &["mod", action, mod_id])?;
        Ok(format!(
            "Requested '{action}' for '{mod_id}' via Windhawk CLI."
        ))
    }
    #[cfg(not(windows))]
    {
        let _ = cli;
        Err("Windhawk is only available on Windows".into())
    }
}

#[cfg(windows)]
fn run_cli_elevated(cli: &Path, args: &[&str]) -> Result<(), String> {
    // PowerShell single-quote escaping prevents injection even for paths with spaces.
    let ps_quote = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let arg_list = args
        .iter()
        .map(|a| ps_quote(a))
        .collect::<Vec<_>>()
        .join(",");
    let script = format!(
        "Start-Process -FilePath {} -ArgumentList @({}) -Verb RunAs -Wait",
        ps_quote(&cli.to_string_lossy()),
        arg_list
    );
    let out = std::process::Command::new(wallpaper_core::system_tool("powershell.exe"))
        .args(["-NoProfile", "-Command", &script])
        .output()
        .map_err(|e| format!("Failed to invoke Windhawk CLI: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(if err.trim().is_empty() {
            "Elevation cancelled or Windhawk CLI failed.".into()
        } else {
            err.trim().to_string()
        });
    }
    Ok(())
}
