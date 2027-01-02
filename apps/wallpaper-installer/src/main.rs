#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct InstallerCliArgs {
    silent: bool,
    update_mode: bool,
    auto_update: bool,
    update_dir: Option<PathBuf>,
}

fn parse_installer_args(args: &[String]) -> InstallerCliArgs {
    let mut parsed = InstallerCliArgs::default();
    let mut i = 1;
    while i < args.len() {
        let arg = &args[i];
        if arg.eq_ignore_ascii_case("/S")
            || arg.eq_ignore_ascii_case("--silent")
            || arg.eq_ignore_ascii_case("-s")
        {
            parsed.silent = true;
        } else if arg.eq_ignore_ascii_case("--auto-update") {
            parsed.auto_update = true;
            parsed.update_mode = true;
        } else if arg.eq_ignore_ascii_case("--update") {
            parsed.update_mode = true;
            if let Some(next) = args.get(i + 1) {
                if !next.starts_with('-') && !next.starts_with('/') && !next.trim().is_empty() {
                    parsed.update_dir = Some(PathBuf::from(next));
                    i += 1;
                }
            }
        } else if let Some(dir) = arg.strip_prefix("--update=") {
            parsed.update_mode = true;
            if !dir.trim().is_empty() {
                parsed.update_dir = Some(PathBuf::from(dir));
            }
        }
        i += 1;
    }
    parsed
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InstallStep {
    Welcome,
    Options,
    Installing,
    Finished,
    Failed,
}

struct InstallerApp {
    step: InstallStep,
    is_update_mode: bool,
    auto_update: bool,
    install_dir: String,
    validation_error: Option<String>,
    create_desktop_shortcut: bool,
    create_start_menu_shortcut: bool,
    start_on_boot: bool,
    install_browser_extension: bool,
    launch_on_finish: bool,
    progress_status: String,
    progress_pct: f32,
    progress_rx: Option<mpsc::Receiver<(f32, String)>>,
}

impl InstallerApp {
    fn from_cli(cli: &InstallerCliArgs) -> Self {
        let detected = detect_existing_install();
        let is_update_mode = cli.update_mode || detected.is_some();
        let target_dir = cli
            .update_dir
            .clone()
            .or(detected)
            .unwrap_or_else(get_default_install_dir);
        let install_dir_str = target_dir.to_string_lossy().to_string();

        let mut app = Self {
            step: InstallStep::Welcome,
            is_update_mode,
            auto_update: cli.auto_update,
            install_dir: install_dir_str,
            validation_error: None,
            create_desktop_shortcut: true,
            create_start_menu_shortcut: true,
            start_on_boot: true,
            install_browser_extension: true,
            launch_on_finish: true,
            progress_status: if is_update_mode {
                "Ready to update…".into()
            } else {
                "Ready to install…".into()
            },
            progress_pct: 0.0,
            progress_rx: None,
        };

        if cli.auto_update {
            app.start_installation();
        }

        app
    }

    fn start_installation(&mut self) {
        match validate_install_dir(Path::new(self.install_dir.trim())) {
            Ok(target_path) => {
                self.validation_error = None;
                let desktop_sc = self.create_desktop_shortcut;
                let start_sc = self.create_start_menu_shortcut;
                let boot = self.start_on_boot;
                let ext = self.install_browser_extension;

                let (tx, rx) = mpsc::channel();
                self.progress_rx = Some(rx);
                self.step = InstallStep::Installing;
                self.progress_status = if self.is_update_mode {
                    "Starting update…".into()
                } else {
                    "Starting installation…".into()
                };

                std::thread::spawn(move || {
                    if let Err(e) = execute_installation(
                        target_path,
                        desktop_sc,
                        start_sc,
                        boot,
                        ext,
                        tx.clone(),
                    ) {
                        let _ = tx.send((0.99, format!("ERROR: {e}")));
                    }
                });
            }
            Err(err) => {
                self.validation_error = Some(err.clone());
                if self.auto_update {
                    self.progress_status = format!("ERROR: {err}");
                    self.step = InstallStep::Failed;
                }
            }
        }
    }
}

impl Default for InstallerApp {
    fn default() -> Self {
        Self::from_cli(&InstallerCliArgs::default())
    }
}

const INSTALL_MANIFEST_FILE: &str = ".rustwallpaper-install.json";
const SFX_MAGIC: &[u8; 8] = b"RWPACK01";

struct PayloadExtractGuard {
    stage_dir: PathBuf,
}

impl PayloadExtractGuard {
    fn package_dir(&self) -> PathBuf {
        self.stage_dir.join("pkg")
    }
}

impl Drop for PayloadExtractGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.stage_dir);
    }
}

fn read_sfx_trailer(exe_path: &Path) -> Result<Option<(u64, u64)>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(exe_path).map_err(|e| {
        format!(
            "Failed to open installer executable '{}': {e}",
            exe_path.display()
        )
    })?;
    let file_len = file
        .metadata()
        .map_err(|e| format!("Failed to read installer metadata: {e}"))?
        .len();
    if file_len < 16 {
        return Ok(None);
    }
    file.seek(SeekFrom::End(-16))
        .map_err(|e| format!("Failed to seek installer trailer: {e}"))?;
    let mut tail = [0u8; 16];
    file.read_exact(&mut tail)
        .map_err(|e| format!("Failed to read installer trailer: {e}"))?;
    if &tail[8..16] != SFX_MAGIC {
        return Ok(None);
    }
    let len_bytes: [u8; 8] = tail[0..8].try_into().unwrap();
    let zip_len = u64::from_le_bytes(len_bytes);
    if zip_len == 0 || zip_len + 16 >= file_len {
        return Err("Embedded setup payload trailer is corrupted.".into());
    }
    let offset = file_len - 16 - zip_len;
    Ok(Some((offset, zip_len)))
}

fn extract_embedded_payload(exe_path: &Path) -> Result<Option<PayloadExtractGuard>, String> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let Some((offset, zip_len)) = read_sfx_trailer(exe_path)? else {
        return Ok(None);
    };

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let stage_dir =
        std::env::temp_dir().join(format!("rw-sfx-stage-{}-{nanos}", std::process::id()));
    let pkg_dir = stage_dir.join("pkg");
    std::fs::create_dir_all(&pkg_dir)
        .map_err(|e| format!("Failed to create update staging directory: {e}"))?;
    let guard = PayloadExtractGuard {
        stage_dir: stage_dir.clone(),
    };

    let zip_path = stage_dir.join("package.zip");
    {
        let mut src = std::fs::File::open(exe_path)
            .map_err(|e| format!("Failed to open installer payload: {e}"))?;
        src.seek(SeekFrom::Start(offset))
            .map_err(|e| format!("Failed to seek to embedded package: {e}"))?;
        let dst = std::fs::File::create(&zip_path)
            .map_err(|e| format!("Failed to create temporary package zip: {e}"))?;
        let mut writer = std::io::BufWriter::new(dst);
        let mut buf = [0u8; 64 * 1024];
        let mut remaining = zip_len;
        while remaining > 0 {
            let to_read = remaining.min(buf.len() as u64) as usize;
            let n = src
                .read(&mut buf[..to_read])
                .map_err(|e| format!("Failed while reading embedded package: {e}"))?;
            if n == 0 {
                return Err("Unexpected EOF inside embedded setup package.".into());
            }
            writer
                .write_all(&buf[..n])
                .map_err(|e| format!("Failed while writing temporary package zip: {e}"))?;
            remaining -= n as u64;
        }
        writer
            .flush()
            .map_err(|e| format!("Failed to flush temporary package zip: {e}"))?;
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        let mut tar_cmd = std::process::Command::new(wallpaper_windows::system_tool("tar.exe"));
        tar_cmd.arg("-xf").arg(&zip_path).arg("-C").arg(&pkg_dir);
        tar_cmd.creation_flags(CREATE_NO_WINDOW);
        let tar_ok = tar_cmd.status().map(|s| s.success()).unwrap_or(false);

        if !tar_ok {
            let escaped_zip = zip_path.to_string_lossy().replace('\'', "''");
            let escaped_dst = pkg_dir.to_string_lossy().replace('\'', "''");
            let ps_script = format!(
                "Expand-Archive -LiteralPath '{escaped_zip}' -DestinationPath '{escaped_dst}' -Force"
            );
            let mut ps_cmd =
                std::process::Command::new(wallpaper_windows::system_tool("powershell"));
            ps_cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &ps_script,
            ]);
            ps_cmd.creation_flags(CREATE_NO_WINDOW);
            let status = ps_cmd
                .status()
                .map_err(|e| format!("Failed to extract embedded update archive: {e}"))?;
            if !status.success() {
                return Err(format!(
                    "Failed to extract embedded update archive (exit code {:?}).",
                    status.code()
                ));
            }
        }
    }

    let _ = std::fs::remove_file(&zip_path);
    Ok(Some(guard))
}

fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{stripped}"))
    } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

fn normalize_path_for_compare(path: &Path) -> String {
    let stripped = strip_verbatim_prefix(path);
    let mut s = stripped.to_string_lossy().replace('/', "\\");
    // Collapse trailing slashes unless it's a drive root like "C:\"
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    if s.len() == 2 && s.as_bytes()[1] == b':' {
        s.push('\\');
    }
    s.to_ascii_lowercase()
}

fn is_drive_root_or_prefix_only(path: &Path) -> bool {
    use std::path::Component;
    let mut has_normal = false;
    let mut has_prefix_or_root = false;
    for comp in path.components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            Component::Prefix(_) | Component::RootDir => has_prefix_or_root = true,
            Component::CurDir | Component::ParentDir => {}
        }
    }
    !has_normal && has_prefix_or_root
}

fn has_valid_install_marker(dir: &Path) -> bool {
    let marker_path = dir.join(INSTALL_MANIFEST_FILE);
    let Ok(contents) = std::fs::read_to_string(&marker_path) else {
        return false;
    };
    contents.contains("\"app\"") && contents.contains("\"RustWallpaper\"")
}

fn suggest_install_dir(selected: &Path) -> PathBuf {
    let is_already_app_dir = selected
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("RustWallpaper"));
    if is_already_app_dir || has_valid_install_marker(selected) {
        selected.to_path_buf()
    } else {
        selected.join("RustWallpaper")
    }
}

fn collect_system_env_vars() -> Vec<(String, String)> {
    [
        "SYSTEMROOT",
        "WINDIR",
        "PROGRAMFILES",
        "PROGRAMFILES(X86)",
        "PROGRAMW6432",
        "PROGRAMDATA",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
    ]
    .into_iter()
    .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_string(), v)))
    .collect()
}

fn validate_install_dir_with_env(
    path: &Path,
    env_vars: &[(String, String)],
) -> Result<PathBuf, String> {
    let raw = path.to_string_lossy().trim().to_string();
    if raw.is_empty() {
        return Err("Please enter an installation directory.".into());
    }
    let candidate = PathBuf::from(&raw);
    if !candidate.is_absolute() {
        return Err("Installation directory must be an absolute path.".into());
    }
    if candidate
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err("Installation directory must not contain '..' segments.".into());
    }
    if is_drive_root_or_prefix_only(&candidate) {
        return Err(
            "Cannot install directly into a drive root. Choose a dedicated subfolder such as 'RustWallpaper'."
                .into(),
        );
    }

    let norm = normalize_path_for_compare(&candidate);

    let find_env = |key: &str| -> Option<PathBuf> {
        env_vars
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| PathBuf::from(v))
    };

    // Reject Windows directory and anything inside it.
    for key in ["SYSTEMROOT", "WINDIR"] {
        if let Some(win_dir) = find_env(key) {
            let win_norm = normalize_path_for_compare(&win_dir);
            if norm == win_norm || norm.starts_with(&format!("{win_norm}\\")) {
                return Err("Cannot install inside the Windows system directory.".into());
            }
        }
    }

    // Reject drive-level Windows / Users / Program Files / ProgramData roots even without env vars.
    if let Some(drive_prefix) = norm.get(0..3) {
        if drive_prefix.ends_with(":\\") {
            let win_fallback = format!("{drive_prefix}windows");
            if norm == win_fallback || norm.starts_with(&format!("{win_fallback}\\")) {
                return Err("Cannot install inside the Windows system directory.".into());
            }
            for root_name in [
                "program files",
                "program files (x86)",
                "programdata",
                "users",
            ] {
                if norm == format!("{drive_prefix}{root_name}") {
                    return Err(format!(
                        "Cannot install directly into '{raw}'. Choose a dedicated 'RustWallpaper' subfolder."
                    ));
                }
            }
        }
    }

    // Reject exact Program Files, ProgramData, UserProfile, Desktop, Documents, Downloads, AppData roots.
    let mut forbidden_exact: Vec<PathBuf> = Vec::new();
    for key in [
        "PROGRAMFILES",
        "PROGRAMFILES(X86)",
        "PROGRAMW6432",
        "PROGRAMDATA",
        "APPDATA",
        "LOCALAPPDATA",
    ] {
        if let Some(p) = find_env(key) {
            forbidden_exact.push(p);
        }
    }
    if let Some(local_app_data) = find_env("LOCALAPPDATA") {
        forbidden_exact.push(local_app_data.join("Programs"));
    }
    if let Some(profile) = find_env("USERPROFILE") {
        forbidden_exact.push(profile.clone());
        for sub in [
            "Desktop",
            "Documents",
            "Downloads",
            "Pictures",
            "Videos",
            "Music",
            "AppData",
            r"AppData\Local",
            r"AppData\Roaming",
            r"AppData\LocalLow",
        ] {
            forbidden_exact.push(profile.join(sub));
        }
    }

    for forbidden in forbidden_exact {
        if norm == normalize_path_for_compare(&forbidden) {
            return Err(format!(
                "Cannot install directly into '{}'. Please choose a dedicated 'RustWallpaper' subfolder.",
                candidate.display()
            ));
        }
    }

    if candidate.exists() {
        if !candidate.is_dir() {
            return Err(format!(
                "Install target '{}' exists and is not a directory.",
                candidate.display()
            ));
        }
        let mut entries = std::fs::read_dir(&candidate).map_err(|e| {
            format!(
                "Cannot inspect install directory '{}': {e}",
                candidate.display()
            )
        })?;
        if entries.next().is_some() && !has_valid_install_marker(&candidate) {
            return Err(format!(
                "Directory '{}' is not empty and does not belong to an existing RustWallpaper installation. Choose an empty directory or a dedicated 'RustWallpaper' subfolder.",
                candidate.display()
            ));
        }
    }

    Ok(candidate)
}

fn validate_install_dir(path: &Path) -> Result<PathBuf, String> {
    validate_install_dir_with_env(path, &collect_system_env_vars())
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn write_install_manifest(
    target_dir: &Path,
    version: &str,
    files: &[String],
    directories: &[String],
) -> Result<(), String> {
    let canonical_root =
        std::fs::canonicalize(target_dir).unwrap_or_else(|_| target_dir.to_path_buf());
    let canonical_str = strip_verbatim_prefix(&canonical_root)
        .to_string_lossy()
        .into_owned();

    let mut json = String::new();
    json.push_str("{\n");
    json.push_str("  \"app\": \"RustWallpaper\",\n");
    json.push_str(&format!("  \"version\": \"{}\",\n", json_escape(version)));
    json.push_str(&format!(
        "  \"install_root\": \"{}\",\n",
        json_escape(&canonical_str)
    ));
    json.push_str("  \"files\": [\n");
    for (idx, file) in files.iter().enumerate() {
        let comma = if idx + 1 < files.len() { "," } else { "" };
        json.push_str(&format!("    \"{}\"{comma}\n", json_escape(file)));
    }
    json.push_str("  ],\n");
    json.push_str("  \"directories\": [\n");
    for (idx, dir) in directories.iter().enumerate() {
        let comma = if idx + 1 < directories.len() { "," } else { "" };
        json.push_str(&format!("    \"{}\"{comma}\n", json_escape(dir)));
    }
    json.push_str("  ]\n");
    json.push_str("}\n");

    let manifest_path = target_dir.join(INSTALL_MANIFEST_FILE);
    std::fs::write(&manifest_path, json).map_err(|e| {
        format!(
            "Failed to write install manifest '{}': {e}",
            manifest_path.display()
        )
    })
}

fn collect_relative_entries(
    base: &Path,
    current: &Path,
    files: &mut std::collections::BTreeSet<String>,
    dirs: &mut std::collections::BTreeSet<String>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(current)
        .map_err(|e| format!("Failed to read '{}': {e}", current.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Failed to read entry: {e}"))?;
        let path = entry.path();
        let rel = path
            .strip_prefix(base)
            .map_err(|e| format!("Failed to compute relative path: {e}"))?
            .to_string_lossy()
            .replace('/', "\\");
        if path.is_dir() {
            dirs.insert(rel);
            collect_relative_entries(base, &path, files, dirs)?;
        } else if path.is_file() {
            files.insert(rel);
        }
    }
    Ok(())
}

fn get_default_install_dir() -> PathBuf {
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(local_app_data)
            .join("Programs")
            .join("RustWallpaper")
    } else if let Ok(user_profile) = std::env::var("USERPROFILE") {
        PathBuf::from(user_profile).join("RustWallpaper")
    } else {
        PathBuf::from("C:\\RustWallpaper")
    }
}

#[cfg(windows)]
fn read_registry_install_location() -> Option<PathBuf> {
    use windows::core::w;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY_CURRENT_USER, KEY_READ, REG_SZ,
        REG_VALUE_TYPE,
    };

    unsafe {
        let mut hkey = windows::Win32::System::Registry::HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\RustWallpaper"),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }

        let mut data_type = REG_VALUE_TYPE::default();
        let mut byte_len: u32 = 0;
        let query_len = RegQueryValueExW(
            hkey,
            w!("InstallLocation"),
            None,
            Some(&mut data_type),
            None,
            Some(&mut byte_len),
        );
        if query_len.0 != 0 || byte_len == 0 || data_type != REG_SZ {
            let _ = RegCloseKey(hkey);
            return None;
        }

        let mut buf = vec![0u8; byte_len as usize];
        let query_val = RegQueryValueExW(
            hkey,
            w!("InstallLocation"),
            None,
            Some(&mut data_type),
            Some(buf.as_mut_ptr()),
            Some(&mut byte_len),
        );
        let _ = RegCloseKey(hkey);
        if query_val.0 != 0 {
            return None;
        }

        let u16_slice =
            std::slice::from_raw_parts(buf.as_ptr() as *const u16, (byte_len as usize) / 2);
        let end = u16_slice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(u16_slice.len());
        let path_str = String::from_utf16_lossy(&u16_slice[..end]);
        let trimmed = path_str.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(PathBuf::from(trimmed))
        }
    }
}

#[cfg(not(windows))]
fn read_registry_install_location() -> Option<PathBuf> {
    None
}

fn detect_existing_install() -> Option<PathBuf> {
    if let Some(reg_dir) = read_registry_install_location() {
        if reg_dir.is_dir()
            && (has_valid_install_marker(&reg_dir) || reg_dir.join("RustWallpaper.exe").is_file())
        {
            return Some(reg_dir);
        }
    }

    let default_dir = get_default_install_dir();
    if has_valid_install_marker(&default_dir) {
        return Some(default_dir);
    }

    None
}

fn create_shortcut(
    target: &Path,
    shortcut_path: &Path,
    icon_path: Option<&Path>,
    working_dir: &Path,
) -> Result<(), String> {
    if let Some(parent) = shortcut_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let script = format!(
        r#"$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut('{}'); $s.TargetPath = '{}'; $s.WorkingDirectory = '{}'; {}$s.Save()"#,
        shortcut_path.to_string_lossy().replace('\'', "''"),
        target.to_string_lossy().replace('\'', "''"),
        working_dir.to_string_lossy().replace('\'', "''"),
        if let Some(icon) = icon_path {
            format!(
                "$s.IconLocation = '{},0'; ",
                icon.to_string_lossy().replace('\'', "''")
            )
        } else {
            String::new()
        }
    );

    let mut cmd = std::process::Command::new(wallpaper_windows::system_tool("powershell"));
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-Command",
        &script,
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd
        .output()
        .map_err(|e| format!("Failed to create shortcut: {e}"))?;

    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).to_string())
    }
}

fn register_uninstaller(install_dir: &Path, version: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::System::Registry::{
            RegCreateKeyExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_WRITE, REG_SZ,
        };

        let subkey = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\RustWallpaper";
        let mut hkey = windows::Win32::System::Registry::HKEY::default();

        unsafe {
            let subkey_h = HSTRING::from(subkey);
            if RegCreateKeyExW(
                HKEY_CURRENT_USER,
                windows::core::PCWSTR(subkey_h.as_ptr()),
                0,
                None,
                windows::Win32::System::Registry::REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut hkey,
                None,
            )
            .is_err()
            {
                return Err("Failed to create uninstall registry key".into());
            }

            unsafe fn set_sz(
                hkey: windows::Win32::System::Registry::HKEY,
                name: &str,
                value: &str,
            ) -> Result<(), String> {
                let name_h = HSTRING::from(name);
                let val_wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
                let bytes =
                    std::slice::from_raw_parts(val_wide.as_ptr() as *const u8, val_wide.len() * 2);
                let status = RegSetValueExW(
                    hkey,
                    windows::core::PCWSTR(name_h.as_ptr()),
                    0,
                    REG_SZ,
                    Some(bytes),
                );
                if status.0 == 0 {
                    Ok(())
                } else {
                    Err(format!(
                        "Failed to write uninstall registry value '{name}': Windows error {}",
                        status.0
                    ))
                }
            }

            let exe_path = install_dir.join("RustWallpaper.exe");
            let uninstaller_path = install_dir.join("uninstall.exe");

            let values = [
                ("DisplayName", "Rust Wallpaper".to_string()),
                ("DisplayVersion", version.to_string()),
                ("Publisher", "Rust Wallpaper".to_string()),
                (
                    "InstallLocation",
                    install_dir.to_string_lossy().into_owned(),
                ),
                ("DisplayIcon", format!("{},0", exe_path.to_string_lossy())),
                (
                    "UninstallString",
                    format!("\"{}\"", uninstaller_path.to_string_lossy()),
                ),
                (
                    "QuietUninstallString",
                    format!("\"{}\" /S", uninstaller_path.to_string_lossy()),
                ),
            ];
            let write_result = values
                .iter()
                .try_for_each(|(name, value)| set_sz(hkey, name, value));
            let _ = windows::Win32::System::Registry::RegCloseKey(hkey);
            write_result?;
        }
    }
    Ok(())
}

fn candidate_roots(extra_root: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(root) = extra_root {
        roots.push(root.to_path_buf());
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            roots.push(parent.to_path_buf());
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.extend([
            cwd.clone(),
            cwd.join("dist"),
            cwd.join("target/release"),
            cwd.join("target/debug"),
        ]);
    }
    roots
}

fn find_file_candidate(names: &[&str], extra_root: Option<&Path>) -> Option<PathBuf> {
    candidate_roots(extra_root)
        .into_iter()
        .flat_map(|root| names.iter().map(move |name| root.join(name)))
        .find(|candidate| candidate.is_file())
}

fn find_dir_candidate(names: &[&str], extra_root: Option<&Path>) -> Option<PathBuf> {
    candidate_roots(extra_root)
        .into_iter()
        .flat_map(|root| names.iter().map(move |name| root.join(name)))
        .find(|candidate| candidate.is_dir())
}

fn copy_dir_recursive(src: &Path, dst: &Path, exclude_files: &[&str]) -> Result<(), String> {
    std::fs::create_dir_all(dst)
        .map_err(|e| format!("Failed to create directory '{}': {e}", dst.display()))?;
    let entries = std::fs::read_dir(src)
        .map_err(|e| format!("Failed to read directory '{}': {e}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Failed to read directory entry: {e}"))?;
        let path = entry.path();
        let file_name = entry.file_name();
        let name_str = file_name.to_string_lossy();
        if path.is_dir() {
            copy_dir_recursive(&path, &dst.join(&file_name), exclude_files)?;
        } else if path.is_file()
            && !exclude_files
                .iter()
                .any(|ex| name_str.eq_ignore_ascii_case(ex))
        {
            copy_required(&path, &dst.join(&file_name), &name_str)?;
        }
    }
    Ok(())
}

fn stop_running_app_processes(target_dir: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;

        let mut kill_cmd = std::process::Command::new(wallpaper_windows::system_tool("taskkill"));
        kill_cmd.args([
            "/F",
            "/IM",
            "RustWallpaper.exe",
            "/IM",
            "wallpaper-ui.exe",
            "/IM",
            "wallpaper-daemon.exe",
        ]);
        kill_cmd.creation_flags(CREATE_NO_WINDOW);
        let _ = kill_cmd.output();

        // Terminate only mpv.exe processes running from inside target_dir (never touch browsers or unrelated mpv).
        let escaped_dir = target_dir.to_string_lossy().replace('\'', "''");
        let ps_script = format!(
            "Get-CimInstance Win32_Process -Filter \"Name='mpv.exe'\" -ErrorAction SilentlyContinue | Where-Object {{ $_.ExecutablePath -and $_.ExecutablePath.StartsWith('{}', [System.StringComparison]::OrdinalIgnoreCase) }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}",
            escaped_dir
        );
        let mut mpv_cmd = std::process::Command::new(wallpaper_windows::system_tool("powershell"));
        mpv_cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &ps_script,
        ]);
        mpv_cmd.creation_flags(CREATE_NO_WINDOW);
        let _ = mpv_cmd.output();
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn copy_required(source: &Path, destination: &Path, description: &str) -> Result<(), String> {
    let mut last_err = None;
    for attempt in 0..15 {
        match std::fs::copy(source, destination) {
            Ok(_) => return Ok(()),
            Err(error) => {
                // Retry briefly when Windows is releasing locks on replaced executables during auto-update.
                let is_busy = error.kind() == std::io::ErrorKind::PermissionDenied
                    || matches!(error.raw_os_error(), Some(5 | 32 | 33));
                last_err = Some(error);
                if is_busy && attempt + 1 < 15 {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                break;
            }
        }
    }
    let error = last_err.unwrap_or_else(|| std::io::Error::other("unknown copy error"));
    Err(format!(
        "Failed to install {description} from '{}' to '{}': {error}",
        source.display(),
        destination.display()
    ))
}

fn execute_installation(
    target_dir: PathBuf,
    create_desktop: bool,
    create_start_menu: bool,
    start_on_boot: bool,
    install_browser_extension: bool,
    tx: mpsc::Sender<(f32, String)>,
) -> Result<PathBuf, String> {
    let target_dir = validate_install_dir(&target_dir)?;
    let mut owned_files = std::collections::BTreeSet::<String>::new();
    let mut owned_dirs = std::collections::BTreeSet::<String>::new();

    let _payload_guard = match std::env::current_exe() {
        Ok(exe_path) => {
            if read_sfx_trailer(&exe_path).ok().flatten().is_some() {
                let _ = tx.send((0.02, "Extracting installation package…".into()));
            }
            extract_embedded_payload(&exe_path)?
        }
        Err(_) => None,
    };
    let payload_dir = _payload_guard
        .as_ref()
        .map(PayloadExtractGuard::package_dir);
    let extra_root = payload_dir.as_deref();

    let _ = tx.send((
        0.05,
        "Stopping any running Rust Wallpaper processes…".into(),
    ));
    stop_running_app_processes(&target_dir);

    let _ = tx.send((0.10, "Creating destination folders…".into()));
    let bin_dir = target_dir.join("bin");
    let mpv_dir = bin_dir.join("mpv");
    let assets_dir = target_dir.join("assets");

    std::fs::create_dir_all(&target_dir)
        .map_err(|e| format!("Failed to create install directory: {e}"))?;
    std::fs::create_dir_all(&mpv_dir)
        .map_err(|e| format!("Failed to create bin directory: {e}"))?;
    std::fs::create_dir_all(&assets_dir)
        .map_err(|e| format!("Failed to create assets directory: {e}"))?;
    owned_dirs.insert("bin".into());
    owned_dirs.insert(r"bin\mpv".into());
    owned_dirs.insert("assets".into());

    // 1. Copy RustWallpaper.exe
    let _ = tx.send((0.25, "Installing Rust Wallpaper core executable…".into()));
    let main_exe = find_file_candidate(&["RustWallpaper.exe", "wallpaper-ui.exe"], extra_root)
        .ok_or_else(|| {
            "Could not find RustWallpaper.exe or wallpaper-ui.exe to install".to_string()
        })?;

    let dest_main_exe = target_dir.join("RustWallpaper.exe");
    copy_required(&main_exe, &dest_main_exe, "RustWallpaper.exe")?;
    owned_files.insert("RustWallpaper.exe".into());

    // 2. The installed UI starts this companion daemon beside itself.
    let _ = tx.send((0.40, "Installing daemon companion binary…".into()));
    let daemon_exe = find_file_candidate(&["wallpaper-daemon.exe"], extra_root)
        .ok_or_else(|| "Release package is missing wallpaper-daemon.exe".to_string())?;
    copy_required(
        &daemon_exe,
        &target_dir.join("wallpaper-daemon.exe"),
        "wallpaper daemon",
    )?;
    owned_files.insert("wallpaper-daemon.exe".into());

    // 3. The uninstaller is required for a complete Windows installation.
    let _ = tx.send((0.55, "Installing uninstaller…".into()));
    let uninstaller_exe = find_file_candidate(&["uninstall.exe"], extra_root)
        .ok_or_else(|| "Release package is missing uninstall.exe".to_string())?;
    let dest_uninstaller_exe = target_dir.join("uninstall.exe");
    copy_required(&uninstaller_exe, &dest_uninstaller_exe, "uninstaller")?;
    owned_files.insert("uninstall.exe".into());

    // 3b. Install CLI companion binary if present in the package.
    if let Some(cli_exe) = find_file_candidate(&["wallpaper-cli.exe"], extra_root) {
        copy_required(
            &cli_exe,
            &target_dir.join("wallpaper-cli.exe"),
            "wallpaper CLI",
        )?;
        owned_files.insert("wallpaper-cli.exe".into());
    }

    // 3c. Copy external translation files (locales/*.json) if present.
    if let Some(locales_src) = find_dir_candidate(&["locales"], extra_root) {
        let locales_dst = target_dir.join("locales");
        copy_dir_recursive(&locales_src, &locales_dst, &[])?;
        owned_dirs.insert("locales".into());
        if let Ok(entries) = std::fs::read_dir(&locales_dst) {
            for entry in entries.flatten() {
                if entry.path().is_file() {
                    if let Some(name) = entry.file_name().to_str() {
                        owned_files.insert(format!("locales\\{name}"));
                    }
                }
            }
        }
    }

    // 4. Copy packaged branding and demo wallpapers.
    let _ = tx.send((0.65, "Installing application assets…".into()));
    for asset in [
        "assets/icon.ico",
        "assets/icon.png",
        "assets/wallpapers/sample-nature.mp4",
        "assets/wallpapers/sample-abstract.webm",
    ] {
        if let Some(source) = find_file_candidate(&[asset], extra_root) {
            let destination = target_dir.join(asset);
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("Failed to create asset directory: {error}"))?;
            }
            copy_required(&source, &destination, asset)?;
            owned_files.insert(asset.replace('/', "\\"));
            if asset.contains("wallpapers/") {
                owned_dirs.insert(r"assets\wallpapers".into());
            }
        } else if asset.contains("wallpapers/") {
            return Err(format!(
                "Release package is missing required asset '{asset}'"
            ));
        }
    }

    // 5. Find and install the bundled MPV runtime, independent of the launch working directory.
    let _ = tx.send((
        0.75,
        "Configuring hardware-accelerated video engine (MPV)…".into(),
    ));
    let mpv_exe = find_file_candidate(&["bin/mpv/mpv.exe", "mpv.exe"], extra_root)
        .or_else(|| {
            std::env::var("USERPROFILE")
                .ok()
                .map(|profile| PathBuf::from(profile).join(".mpv/mpv.exe"))
                .filter(|path| path.is_file())
        })
        .ok_or_else(|| {
            "MPV is missing. Re-download the complete Rust Wallpaper release package.".to_string()
        })?;
    copy_required(&mpv_exe, &mpv_dir.join("mpv.exe"), "MPV player")?;
    owned_files.insert(r"bin\mpv\mpv.exe".into());
    if let Some(mpv_parent) = mpv_exe.parent() {
        for binary_name in ["ffmpeg.exe", "d3dcompiler_43.dll"] {
            let source = mpv_parent.join(binary_name);
            if source.is_file() {
                copy_required(&source, &mpv_dir.join(binary_name), binary_name)?;
                owned_files.insert(format!(r"bin\mpv\{binary_name}"));
            }
        }
    }

    // 6. Create Shortcuts
    let _ = tx.send((0.85, "Creating system shortcuts…".into()));
    let icon_dest = assets_dir.join("icon.ico");
    let icon_opt = if icon_dest.is_file() {
        Some(icon_dest.as_path())
    } else {
        None
    };

    if create_desktop {
        let userprofile = std::env::var("USERPROFILE")
            .map_err(|_| "USERPROFILE is not set; cannot create Desktop shortcut".to_string())?;
        let desktop_shortcut = PathBuf::from(userprofile)
            .join("Desktop")
            .join("Rust Wallpaper.lnk");
        create_shortcut(&dest_main_exe, &desktop_shortcut, icon_opt, &target_dir)?;
    }

    if create_start_menu {
        let appdata = std::env::var("APPDATA")
            .map_err(|_| "APPDATA is not set; cannot create Start Menu shortcut".to_string())?;
        let programs_dir = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        let start_menu_shortcut = programs_dir.join("Rust Wallpaper.lnk");
        create_shortcut(&dest_main_exe, &start_menu_shortcut, icon_opt, &target_dir)?;

        let uninstall_shortcut = programs_dir.join("Uninstall RustWallpaper.lnk");
        create_shortcut(
            &dest_uninstaller_exe,
            &uninstall_shortcut,
            icon_opt,
            &target_dir,
        )?;
    }

    // 7. Register Uninstaller in Windows Add/Remove Programs
    let _ = tx.send((0.92, "Registering application in Windows settings…".into()));
    register_uninstaller(&target_dir, env!("CARGO_PKG_VERSION"))?;

    // 8. Register autostart if requested
    #[cfg(windows)]
    {
        let status = if start_on_boot {
            "Enabling Windows startup launch…"
        } else {
            "Disabling Windows startup launch…"
        };
        let _ = tx.send((0.96, status.into()));
        if start_on_boot {
            wallpaper_windows::set_autostart_for(&dest_main_exe)
                .map_err(|error| format!("Could not enable Windows startup: {error}"))?;
        } else {
            wallpaper_windows::set_autostart(false)
                .map_err(|error| format!("Could not disable Windows startup: {error}"))?;
        }
    }

    // 9. Browser Extension Integration (Chrome, Edge, Brave)
    if install_browser_extension {
        let _ = tx.send((
            0.98,
            "Installing browser live wallpaper companion (Chrome, Edge, Brave)…".into(),
        ));
        let ext_dir = target_dir.join("extension");
        let ext_unpacked_dir = ext_dir.join("unpacked");
        std::fs::create_dir_all(&ext_unpacked_dir)
            .map_err(|error| format!("Could not create browser extension directory: {error}"))?;

        let unpacked_src = find_dir_candidate(
            &["extension/unpacked", "extension", "extensions/chrome"],
            extra_root,
        )
        .filter(|dir| dir.join("manifest.json").is_file())
        .ok_or_else(|| {
            "Release package is missing unpacked browser extension files (manifest.json)"
                .to_string()
        })?;
        copy_dir_recursive(&unpacked_src, &ext_unpacked_dir, &["chrome.crx"])?;

        if !ext_unpacked_dir.join("manifest.json").is_file()
            || !ext_unpacked_dir.join("icons").join("icon-16.png").is_file()
        {
            return Err(
                "Installed unpacked extension is incomplete (missing manifest.json or icons/icon-16.png)"
                    .to_string(),
            );
        }

        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            let canonical_unpacked = PathBuf::from(local_app_data)
                .join("RustWallpaper")
                .join("extension")
                .join("unpacked");
            copy_dir_recursive(&ext_unpacked_dir, &canonical_unpacked, &[])?;
        }

        owned_dirs.insert("extension".into());
        owned_dirs.insert(r"extension\unpacked".into());
        collect_relative_entries(&target_dir, &ext_dir, &mut owned_files, &mut owned_dirs)?;
        // Clean up what earlier versions registered automatically.
        wallpaper_windows::unregister_browser_extension();
    }

    owned_files.insert(INSTALL_MANIFEST_FILE.into());
    let file_list: Vec<String> = owned_files.into_iter().collect();
    let dir_list: Vec<String> = owned_dirs.into_iter().collect();
    write_install_manifest(
        &target_dir,
        env!("CARGO_PKG_VERSION"),
        &file_list,
        &dir_list,
    )?;

    let _ = tx.send((1.0, "Installation complete!".into()));
    Ok(dest_main_exe)
}

impl eframe::App for InstallerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(50));

        // Poll background installation worker
        if let Some(ref rx) = self.progress_rx {
            while let Ok((pct, status)) = rx.try_recv() {
                self.progress_pct = pct;
                let failed = status.starts_with("ERROR:");
                self.progress_status = status;
                if failed {
                    self.step = InstallStep::Failed;
                } else if pct >= 1.0 {
                    if self.auto_update {
                        let target_exe = PathBuf::from(&self.install_dir).join("RustWallpaper.exe");
                        if let Err(error) = std::process::Command::new(&target_exe).spawn() {
                            self.progress_status = format!(
                                "Updated, but could not relaunch RustWallpaper.exe: {error}"
                            );
                            self.step = InstallStep::Finished;
                        } else {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    } else {
                        self.step = InstallStep::Finished;
                    }
                }
            }
        }

        let dark = ctx.style().visuals.dark_mode;
        let accent_info = if dark {
            egui::Color32::from_rgb(100, 200, 255)
        } else {
            egui::Color32::from_rgb(29, 78, 216)
        };
        let accent_ok = if dark {
            egui::Color32::from_rgb(0, 255, 160)
        } else {
            egui::Color32::from_rgb(21, 128, 61)
        };
        let accent_err = if dark {
            egui::Color32::LIGHT_RED
        } else {
            egui::Color32::from_rgb(185, 28, 28)
        };
        let card_info_bg = if dark {
            egui::Color32::from_rgb(24, 34, 44)
        } else {
            egui::Color32::from_rgb(232, 241, 250)
        };
        let card_bg = if dark {
            egui::Color32::from_rgb(26, 30, 40)
        } else {
            egui::Color32::from_rgb(238, 241, 246)
        };
        let card_ok_bg = if dark {
            egui::Color32::from_rgb(24, 32, 28)
        } else {
            egui::Color32::from_rgb(230, 244, 236)
        };

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(10.0);

            match &self.step {
                InstallStep::Welcome => {
                    ui.vertical_centered(|ui| {
                        let title = if self.is_update_mode {
                            "Update RustWallpaper"
                        } else {
                            "Welcome to Rust Wallpaper Setup"
                        };
                        ui.heading(
                            egui::RichText::new(title)
                                .size(24.0)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                                .color(accent_info),
                        );
                        ui.add_space(16.0);
                    });

                    if self.is_update_mode {
                        egui::Frame::group(ui.style())
                            .fill(card_info_bg)
                            .inner_margin(16.0)
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new("Existing installation detected:").strong());
                                ui.add_space(6.0);
                                ui.label(format!("Install directory: {}", self.install_dir));
                                ui.add_space(6.0);
                                ui.label("• Running RustWallpaper and daemon processes will be stopped cleanly.");
                                ui.label("• Application binaries, CLI, and extension files will be upgraded in-place.");
                                ui.label("• Your wallpaper library, downloads, and settings (%LOCALAPPDATA%\\RustWallpaper) will be preserved.");
                            });
                    } else {
                        egui::Frame::group(ui.style())
                            .fill(card_bg)
                            .inner_margin(16.0)
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new("✨ Features & Highlights:").strong());
                                ui.add_space(6.0);
                                ui.label("• Hardware-accelerated MPV video, 0 MB native static images & OpenGL 4K scenes.");
                                ui.label("• Ultra-low RAM daemon + fast boot-up with Windows startup support.");
                                ui.label("• Multi-monitor support with independent per-display playback controls.");
                                ui.label("• Native Desktop Widgets, Mac/Windows Dock & custom Desktop Icon Packs.");
                                ui.label("• Browser Extension for DesktopHut, MotionBGs, MyLiveWallpapers, Wallhaven & Pixabay.");
                                ui.label("• Smart resource management: auto-pauses during full-screen games & apps.");
                            });
                    }

                    ui.add_space(20.0);
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::RIGHT), |ui| {
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            if ui
                                .button(egui::RichText::new("Next >").strong())
                                .clicked()
                            {
                                self.step = InstallStep::Options;
                            }
                        });
                        ui.separator();
                    });
                }

                InstallStep::Options => {
                    ui.heading(if self.is_update_mode {
                        "Update Options"
                    } else {
                        "Installation Options"
                    });
                    ui.add_space(10.0);

                    ui.label("Destination Folder:");
                    ui.horizontal(|ui| {
                        if ui.text_edit_singleline(&mut self.install_dir).changed() {
                            self.validation_error = None;
                        }
                        if ui.button("📁 Browse…").clicked() {
                            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                self.install_dir = suggest_install_dir(&folder).display().to_string();
                                self.validation_error = None;
                            }
                        }
                    });
                    ui.small("Rust Wallpaper will be installed into this directory.");
                    if let Some(ref err) = self.validation_error {
                        ui.add_space(4.0);
                        ui.colored_label(accent_err, err);
                    }

                    ui.add_space(16.0);
                    ui.separator();
                    ui.add_space(8.0);

                    ui.label(egui::RichText::new("Shortcuts & Integration:").strong());
                    ui.add_space(4.0);
                    ui.checkbox(&mut self.create_desktop_shortcut, "Create a Desktop shortcut");
                    ui.checkbox(
                        &mut self.create_start_menu_shortcut,
                        "Create a Start Menu shortcut",
                    );
                    ui.checkbox(
                        &mut self.start_on_boot,
                        "Start Rust Wallpaper automatically on Windows boot",
                    );
                    ui.checkbox(
                        &mut self.install_browser_extension,
                        "Integrate with web browsers (Chrome, Edge, Brave) for one-click wallpapers",
                    );

                    ui.with_layout(egui::Layout::bottom_up(egui::Align::RIGHT), |ui| {
                        ui.horizontal(|ui| {
                            if ui.button("< Back").clicked() {
                                self.step = InstallStep::Welcome;
                            }
                            let action_label = if self.is_update_mode {
                                "Update"
                            } else {
                                "Install"
                            };
                            if ui
                                .button(
                                    egui::RichText::new(action_label)
                                        .color(accent_ok)
                                        .strong(),
                                )
                                .clicked()
                            {
                                self.start_installation();
                            }
                        });
                        ui.separator();
                    });
                }

                InstallStep::Installing => {
                    ui.heading(if self.is_update_mode {
                        "Updating RustWallpaper…"
                    } else {
                        "Installing Rust Wallpaper…"
                    });
                    ui.add_space(20.0);

                    ui.add(
                        egui::ProgressBar::new(self.progress_pct)
                            .show_percentage()
                            .animate(true),
                    );

                    ui.add_space(12.0);
                    ui.label(&self.progress_status);

                    if self.progress_status.starts_with("ERROR:") {
                        ui.add_space(12.0);
                        ui.colored_label(accent_err, &self.progress_status);
                        if ui.button("Close").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                }

                InstallStep::Failed => {
                    ui.vertical_centered(|ui| {
                        ui.add_space(20.0);
                        ui.heading(
                            egui::RichText::new("Installation failed")
                                .color(accent_err)
                                .size(22.0)
                                .strong(),
                        );
                    });
                    ui.add_space(16.0);
                    ui.colored_label(accent_err, &self.progress_status);
                    ui.label("One or more required installation steps did not complete.");
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::RIGHT), |ui| {
                        if ui.button("Close").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                }

                InstallStep::Finished => {
                    ui.vertical_centered(|ui| {
                        ui.add_space(10.0);
                        ui.heading(
                            egui::RichText::new("✔ Installation Finished Successfully!")
                                .color(accent_ok)
                                .size(22.0)
                                .strong(),
                        );
                        ui.add_space(16.0);
                    });

                    egui::Frame::group(ui.style())
                        .fill(card_ok_bg)
                        .inner_margin(16.0)
                        .show(ui, |ui| {
                            ui.label("Rust Wallpaper has been successfully installed on your PC.");
                            ui.add_space(6.0);
                            ui.label(format!("Installed at: {}", self.install_dir));
                            if self.create_desktop_shortcut {
                                ui.label("✔ Desktop shortcut created.");
                            }
                            if self.create_start_menu_shortcut {
                                ui.label("✔ Start Menu shortcut created.");
                            }
                            if self.start_on_boot {
                                ui.label("✔ Windows autostart enabled.");
                            }
                            if self.install_browser_extension {
                                ui.label("✔ Companion browser extension installed (click 'Enable in Browser' in Browse/Settings to activate in 2 clicks).");
                            }
                        });

                    ui.add_space(16.0);
                    ui.checkbox(&mut self.launch_on_finish, "Launch Rust Wallpaper now");

                    ui.with_layout(egui::Layout::bottom_up(egui::Align::RIGHT), |ui| {
                        ui.horizontal(|ui| {
                            if ui
                                .button(
                                    egui::RichText::new("Finish")
                                        .color(egui::Color32::WHITE)
                                        .strong(),
                                )
                                .clicked()
                            {
                                if self.launch_on_finish {
                                    let target_exe =
                                        PathBuf::from(&self.install_dir).join("RustWallpaper.exe");
                                    if let Err(error) = std::process::Command::new(target_exe).spawn() {
                                        self.progress_status = format!("Installed, but could not launch the app: {error}");
                                    }
                                }
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                        ui.separator();
                    });
                }
            }
        });
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let cli = parse_installer_args(&args);

    if cli.silent {
        let (tx, _rx) = mpsc::channel();
        let target_dir = cli
            .update_dir
            .clone()
            .or_else(detect_existing_install)
            .unwrap_or_else(get_default_install_dir);
        match execute_installation(target_dir, true, true, true, true, tx) {
            Ok(exe) => {
                let _ = std::process::Command::new(exe).spawn();
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("Silent install failed: {e}");
                std::process::exit(1);
            }
        }
    }

    let app = InstallerApp::from_cli(&cli);
    let window_title = if app.is_update_mode {
        "Update RustWallpaper"
    } else {
        "Rust Wallpaper Setup"
    };

    let icon_data = image::load_from_memory(include_bytes!("../../../assets/icon.png"))
        .ok()
        .map(|img| {
            let rgba = img.to_rgba8();
            let (width, height) = rgba.dimensions();
            egui::IconData {
                rgba: rgba.into_raw(),
                width,
                height,
            }
        });

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([580.0, 420.0])
        .with_resizable(false)
        .with_title(window_title);

    if let Some(icon) = icon_data {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        window_title,
        options,
        Box::new(move |_cc| Ok(Box::new(app))),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        copy_dir_recursive, suggest_install_dir, validate_install_dir_with_env,
        write_install_manifest, INSTALL_MANIFEST_FILE,
    };
    use std::path::{Path, PathBuf};

    fn sample_env() -> Vec<(String, String)> {
        vec![
            ("SYSTEMROOT".into(), r"C:\Windows".into()),
            ("WINDIR".into(), r"C:\Windows".into()),
            ("PROGRAMFILES".into(), r"C:\Program Files".into()),
            ("PROGRAMFILES(X86)".into(), r"C:\Program Files (x86)".into()),
            ("PROGRAMDATA".into(), r"C:\ProgramData".into()),
            ("USERPROFILE".into(), r"C:\Users\Alice".into()),
            ("APPDATA".into(), r"C:\Users\Alice\AppData\Roaming".into()),
            (
                "LOCALAPPDATA".into(),
                r"C:\Users\Alice\AppData\Local".into(),
            ),
        ]
    }

    #[test]
    fn copy_dir_recursive_copies_nested_files_and_excludes_crx() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rw-installer-copy-test-{nanos}"));
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(src.join("icons")).unwrap();
        std::fs::write(src.join("manifest.json"), b"{}").unwrap();
        std::fs::write(src.join("icons").join("icon-16.png"), b"png").unwrap();
        std::fs::write(src.join("chrome.crx"), b"crx").unwrap();

        copy_dir_recursive(&src, &dst, &["chrome.crx"]).unwrap();

        assert!(dst.join("manifest.json").is_file());
        assert!(dst.join("icons").join("icon-16.png").is_file());
        assert!(!dst.join("chrome.crx").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn validate_install_dir_rejects_drive_roots_and_system_user_roots() {
        let env = sample_env();
        let forbidden = [
            r"C:\",
            r"D:\",
            r"C:\Windows",
            r"C:\Windows\System32",
            r"C:\Program Files",
            r"C:\Program Files (x86)",
            r"C:\ProgramData",
            r"C:\Users",
            r"C:\Users\Alice",
            r"C:\Users\Alice\Desktop",
            r"C:\Users\Alice\Documents",
            r"C:\Users\Alice\Downloads",
            r"C:\Users\Alice\AppData",
            r"C:\Users\Alice\AppData\Local",
            r"C:\Users\Alice\AppData\Roaming",
            r"C:\Users\Alice\AppData\Local\Programs",
            "relative\\RustWallpaper",
            "",
        ];
        for path in forbidden {
            assert!(
                validate_install_dir_with_env(Path::new(path), &env).is_err(),
                "expected '{path}' to be rejected"
            );
        }
    }

    #[test]
    fn validate_install_dir_accepts_dedicated_subfolder_and_rejects_nonempty_unowned_dir() {
        let env = sample_env();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rw-installer-val-test-{nanos}"));
        let unowned = root.join("unrelated");
        std::fs::create_dir_all(&unowned).unwrap();
        std::fs::write(unowned.join("notes.txt"), b"keep me").unwrap();

        assert!(validate_install_dir_with_env(&unowned, &env).is_err());

        let owned = root.join("RustWallpaper");
        std::fs::create_dir_all(&owned).unwrap();
        write_install_manifest(
            &owned,
            "0.1.0",
            &["RustWallpaper.exe".into(), INSTALL_MANIFEST_FILE.into()],
            &["bin".into()],
        )
        .unwrap();
        assert!(validate_install_dir_with_env(&owned, &env).is_ok());

        assert!(validate_install_dir_with_env(
            Path::new(r"C:\Users\Alice\AppData\Local\Programs\RustWallpaper"),
            &env
        )
        .is_ok());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn suggest_install_dir_appends_rustwallpaper_for_generic_parent() {
        assert_eq!(
            suggest_install_dir(Path::new(r"D:\Apps")),
            PathBuf::from(r"D:\Apps\RustWallpaper")
        );
        assert_eq!(
            suggest_install_dir(Path::new(r"D:\Apps\RustWallpaper")),
            PathBuf::from(r"D:\Apps\RustWallpaper")
        );
    }

    #[test]
    fn parse_installer_args_handles_update_and_auto_update_flags() {
        use super::{parse_installer_args, InstallerCliArgs};

        assert_eq!(
            parse_installer_args(&["setup.exe".into()]),
            InstallerCliArgs::default()
        );

        let update_only = parse_installer_args(&["setup.exe".into(), "--update".into()]);
        assert!(update_only.update_mode);
        assert!(!update_only.auto_update);
        assert_eq!(update_only.update_dir, None);

        let update_with_dir = parse_installer_args(&[
            "setup.exe".into(),
            "--update".into(),
            r"D:\Apps\RustWallpaper".into(),
        ]);
        assert!(update_with_dir.update_mode);
        assert!(!update_with_dir.auto_update);
        assert_eq!(
            update_with_dir.update_dir,
            Some(PathBuf::from(r"D:\Apps\RustWallpaper"))
        );

        let update_eq = parse_installer_args(&[
            "setup.exe".into(),
            r"--update=C:\Custom\RustWallpaper".into(),
        ]);
        assert!(update_eq.update_mode);
        assert_eq!(
            update_eq.update_dir,
            Some(PathBuf::from(r"C:\Custom\RustWallpaper"))
        );

        let auto = parse_installer_args(&["setup.exe".into(), "--auto-update".into()]);
        assert!(auto.update_mode);
        assert!(auto.auto_update);
        assert!(!auto.silent);

        let combined = parse_installer_args(&[
            "setup.exe".into(),
            "--auto-update".into(),
            "--update".into(),
            r"D:\Apps\RustWallpaper".into(),
        ]);
        assert!(combined.update_mode);
        assert!(combined.auto_update);
        assert_eq!(
            combined.update_dir,
            Some(PathBuf::from(r"D:\Apps\RustWallpaper"))
        );
    }

    #[test]
    fn read_sfx_trailer_detects_and_validates_embedded_payload() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rw-sfx-trailer-test-{nanos}"));
        std::fs::create_dir_all(&root).unwrap();

        let plain = root.join("plain.exe");
        std::fs::write(&plain, b"MZ-fake-executable-without-trailer").unwrap();
        assert_eq!(super::read_sfx_trailer(&plain).unwrap(), None);

        let fused = root.join("fused.exe");
        let stub = b"MZ-stub-header";
        let payload = b"PK\x03\x04fake-zip-payload";
        let mut bytes = Vec::new();
        bytes.extend_from_slice(stub);
        bytes.extend_from_slice(payload);
        bytes.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        bytes.extend_from_slice(super::SFX_MAGIC);
        std::fs::write(&fused, &bytes).unwrap();

        assert_eq!(
            super::read_sfx_trailer(&fused).unwrap(),
            Some((stub.len() as u64, payload.len() as u64))
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
