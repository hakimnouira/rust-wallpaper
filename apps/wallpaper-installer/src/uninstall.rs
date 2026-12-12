#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Component, Path, PathBuf};

const INSTALL_MANIFEST_FILE: &str = ".rustwallpaper-install.json";

#[derive(Debug, PartialEq, Eq)]
struct InstallManifest {
    app: String,
    install_root: String,
    files: Vec<String>,
    directories: Vec<String>,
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
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    if s.len() == 2 && s.as_bytes()[1] == b':' {
        s.push('\\');
    }
    s.to_ascii_lowercase()
}

fn is_drive_root_or_prefix_only(path: &Path) -> bool {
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

fn validate_uninstall_dir_with_env(
    install_dir: &Path,
    env_vars: &[(String, String)],
) -> Result<PathBuf, String> {
    if !install_dir.is_absolute() {
        return Err("Uninstall directory must be an absolute path.".into());
    }
    if is_drive_root_or_prefix_only(install_dir) {
        return Err("Refusing to uninstall from a drive root.".into());
    }

    let norm = normalize_path_for_compare(install_dir);
    let find_env = |key: &str| -> Option<PathBuf> {
        env_vars
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| PathBuf::from(v))
    };

    for key in ["SYSTEMROOT", "WINDIR"] {
        if let Some(win_dir) = find_env(key) {
            let win_norm = normalize_path_for_compare(&win_dir);
            if norm == win_norm || norm.starts_with(&format!("{win_norm}\\")) {
                return Err("Refusing to uninstall inside the Windows system directory.".into());
            }
        }
    }

    if let Some(drive_prefix) = norm.get(0..3) {
        if drive_prefix.ends_with(":\\") {
            let win_fallback = format!("{drive_prefix}windows");
            if norm == win_fallback || norm.starts_with(&format!("{win_fallback}\\")) {
                return Err("Refusing to uninstall inside the Windows system directory.".into());
            }
            for root_name in [
                "program files",
                "program files (x86)",
                "programdata",
                "users",
            ] {
                if norm == format!("{drive_prefix}{root_name}") {
                    return Err(format!(
                        "Refusing to uninstall from protected system directory '{}'.",
                        install_dir.display()
                    ));
                }
            }
        }
    }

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
                "Refusing to uninstall from protected directory '{}'.",
                install_dir.display()
            ));
        }
    }

    std::fs::canonicalize(install_dir)
        .map(|p| strip_verbatim_prefix(&p))
        .map_err(|e| format!("Failed to canonicalize install directory: {e}"))
}

fn parse_json_string(chars: &[char], idx: &mut usize) -> Result<String, String> {
    if chars.get(*idx) != Some(&'"') {
        return Err("Expected JSON string".into());
    }
    *idx += 1;
    let mut out = String::new();
    while *idx < chars.len() {
        let ch = chars[*idx];
        *idx += 1;
        match ch {
            '"' => return Ok(out),
            '\\' => {
                let esc = *chars.get(*idx).ok_or("Unexpected EOF in JSON escape")?;
                *idx += 1;
                match esc {
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => out.push(other),
                }
            }
            other => out.push(other),
        }
    }
    Err("Unterminated JSON string".into())
}

fn skip_ws(chars: &[char], idx: &mut usize) {
    while *idx < chars.len() && chars[*idx].is_whitespace() {
        *idx += 1;
    }
}

fn parse_json_string_array(chars: &[char], idx: &mut usize) -> Result<Vec<String>, String> {
    skip_ws(chars, idx);
    if chars.get(*idx) != Some(&'[') {
        return Err("Expected '['".into());
    }
    *idx += 1;
    let mut items = Vec::new();
    loop {
        skip_ws(chars, idx);
        if chars.get(*idx) == Some(&']') {
            *idx += 1;
            return Ok(items);
        }
        items.push(parse_json_string(chars, idx)?);
        skip_ws(chars, idx);
        match chars.get(*idx) {
            Some(&',') => *idx += 1,
            Some(&']') => {
                *idx += 1;
                return Ok(items);
            }
            _ => return Err("Expected ',' or ']' in array".into()),
        }
    }
}

fn parse_install_manifest(raw: &str) -> Result<InstallManifest, String> {
    let chars: Vec<char> = raw.chars().collect();
    let mut idx = 0;
    skip_ws(&chars, &mut idx);
    if chars.get(idx) != Some(&'{') {
        return Err("Manifest is not a JSON object".into());
    }
    idx += 1;

    let mut app = None;
    let mut install_root = None;
    let mut files = None;
    let mut directories = None;

    loop {
        skip_ws(&chars, &mut idx);
        if chars.get(idx) == Some(&'}') {
            break;
        }
        let key = parse_json_string(&chars, &mut idx)?;
        skip_ws(&chars, &mut idx);
        if chars.get(idx) != Some(&':') {
            return Err("Expected ':' after key".into());
        }
        idx += 1;
        skip_ws(&chars, &mut idx);
        match key.as_str() {
            "app" => app = Some(parse_json_string(&chars, &mut idx)?),
            "install_root" => install_root = Some(parse_json_string(&chars, &mut idx)?),
            "files" => files = Some(parse_json_string_array(&chars, &mut idx)?),
            "directories" => directories = Some(parse_json_string_array(&chars, &mut idx)?),
            _ => {
                if chars.get(idx) == Some(&'"') {
                    let _ = parse_json_string(&chars, &mut idx)?;
                } else if chars.get(idx) == Some(&'[') {
                    let _ = parse_json_string_array(&chars, &mut idx)?;
                } else {
                    return Err(format!("Unsupported JSON value for key '{key}'"));
                }
            }
        }
        skip_ws(&chars, &mut idx);
        match chars.get(idx) {
            Some(&',') => idx += 1,
            Some(&'}') => break,
            _ => return Err("Expected ',' or '}' in object".into()),
        }
    }

    Ok(InstallManifest {
        app: app.ok_or("Manifest missing 'app' field")?,
        install_root: install_root.ok_or("Manifest missing 'install_root' field")?,
        files: files.ok_or("Manifest missing 'files' field")?,
        directories: directories.unwrap_or_default(),
    })
}

fn is_safe_relative_path(rel: &str) -> bool {
    if rel.trim().is_empty() {
        return false;
    }
    let p = Path::new(rel);
    if p.is_absolute() {
        return false;
    }
    p.components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

#[derive(Debug, Default)]
struct ScopedUninstallReport {
    removed_files: usize,
    removed_dirs: usize,
    root_removed: bool,
}

fn perform_scoped_uninstall_with_env(
    install_dir: &Path,
    defer_self_cleanup: bool,
    env_vars: &[(String, String)],
) -> Result<ScopedUninstallReport, String> {
    let canonical_dir = validate_uninstall_dir_with_env(install_dir, env_vars)?;
    let manifest_path = canonical_dir.join(INSTALL_MANIFEST_FILE);
    let raw_manifest = std::fs::read_to_string(&manifest_path).map_err(|e| {
        format!(
            "Missing or unreadable RustWallpaper install manifest '{}': {e}",
            manifest_path.display()
        )
    })?;
    let manifest = parse_install_manifest(&raw_manifest)?;

    if manifest.app != "RustWallpaper" {
        return Err("Install manifest does not belong to RustWallpaper.".into());
    }
    if normalize_path_for_compare(Path::new(&manifest.install_root))
        != normalize_path_for_compare(&canonical_dir)
    {
        return Err(format!(
            "Install manifest root '{}' does not match current directory '{}'.",
            manifest.install_root,
            canonical_dir.display()
        ));
    }

    let mut report = ScopedUninstallReport::default();

    for rel_file in &manifest.files {
        if !is_safe_relative_path(rel_file) {
            return Err(format!("Unsafe relative file path in manifest: '{rel_file}'"));
        }
        let lower = rel_file.replace('/', "\\").to_ascii_lowercase();
        if defer_self_cleanup
            && (lower == "uninstall.exe" || lower == INSTALL_MANIFEST_FILE)
        {
            continue;
        }
        let target = canonical_dir.join(rel_file);
        if target.is_file() && std::fs::remove_file(&target).is_ok() {
            report.removed_files += 1;
        }
    }

    // Remove tracked subdirectories deepest-first; remove_dir only deletes empty directories.
    let mut dirs = manifest.directories.clone();
    dirs.sort_by_key(|d| std::cmp::Reverse(Path::new(d).components().count()));
    for rel_dir in dirs {
        if !is_safe_relative_path(&rel_dir) {
            return Err(format!(
                "Unsafe relative directory path in manifest: '{rel_dir}'"
            ));
        }
        let target = canonical_dir.join(&rel_dir);
        if target.is_dir() && std::fs::remove_dir(&target).is_ok() {
            report.removed_dirs += 1;
        }
    }

    if !defer_self_cleanup {
        let _ = std::fs::remove_file(&manifest_path);
        if std::fs::remove_dir(&canonical_dir).is_ok() {
            report.root_removed = true;
        }
    }

    Ok(report)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let is_silent = args
        .iter()
        .any(|a| a == "/S" || a == "--silent" || a == "-s");

    if !is_silent {
        #[cfg(windows)]
        {
            use windows::core::w;
            use windows::Win32::UI::WindowsAndMessaging::{
                MessageBoxW, IDYES, MB_ICONQUESTION, MB_YESNO,
            };
            let ret = unsafe {
                MessageBoxW(
                    None,
                    w!("Are you sure you want to completely remove Rust Wallpaper and all its components?"),
                    w!("Rust Wallpaper Uninstall"),
                    MB_YESNO | MB_ICONQUESTION,
                )
            };
            if ret != IDYES {
                return;
            }
        }
    }

    // 0. Restore desktop icons and Windows taskbar if hidden by Rust Wallpaper
    #[cfg(windows)]
    {
        let _ = wallpaper_windows::set_desktop_icons_hidden(false);
        wallpaper_windows::set_windows_taskbar_hidden(false);
    }

    // 1. Terminate running application processes if any
    let mut kill_cmd = std::process::Command::new("taskkill");
    kill_cmd.args([
        "/F",
        "/IM",
        "RustWallpaper.exe",
        "/IM",
        "wallpaper-ui.exe",
        "/IM",
        "wallpaper-daemon.exe",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        kill_cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = kill_cmd.output();

    #[cfg(windows)]
    if let Ok(current_exe) = std::env::current_exe() {
        if let Some(install_dir) = current_exe.parent() {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            let escaped_dir = install_dir.to_string_lossy().replace('\'', "''");
            let ps_script = format!(
                "Get-CimInstance Win32_Process -Filter \"Name='mpv.exe'\" -ErrorAction SilentlyContinue | Where-Object {{ $_.ExecutablePath -and $_.ExecutablePath.StartsWith('{}', [System.StringComparison]::OrdinalIgnoreCase) }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}",
                escaped_dir
            );
            let mut mpv_cmd = std::process::Command::new("powershell");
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
        }
    }

    // 2. Remove desktop shortcut
    if let Ok(userprofile) = std::env::var("USERPROFILE") {
        let desktop_lnk = PathBuf::from(&userprofile)
            .join("Desktop")
            .join("Rust Wallpaper.lnk");
        let _ = std::fs::remove_file(desktop_lnk);
    }

    // 3. Remove Start Menu shortcut
    if let Ok(appdata) = std::env::var("APPDATA") {
        let start_lnk = PathBuf::from(&appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Rust Wallpaper.lnk");
        let _ = std::fs::remove_file(start_lnk);
    }

    // 4. Remove Windows Registry entries
    #[cfg(windows)]
    {
        use windows::core::w;
        use windows::Win32::System::Registry::{
            RegDeleteKeyW, RegDeleteValueW, RegOpenKeyExW, HKEY_CURRENT_USER, KEY_SET_VALUE,
        };

        // Remove from Run key
        unsafe {
            let mut hkey = windows::Win32::System::Registry::HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            )
            .is_ok()
            {
                let _ = RegDeleteValueW(hkey, w!("RustWallpaper"));
                let _ = windows::Win32::System::Registry::RegCloseKey(hkey);
            }
        }

        // Remove from Uninstall key
        unsafe {
            let mut hkey_uninstall = windows::Win32::System::Registry::HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
                0,
                KEY_SET_VALUE,
                &mut hkey_uninstall,
            )
            .is_ok()
            {
                let _ = RegDeleteKeyW(hkey_uninstall, w!("RustWallpaper"));
                let _ = windows::Win32::System::Registry::RegCloseKey(hkey_uninstall);
            }
        }

        // Unregister browser extension keys
        wallpaper_windows::unregister_browser_extension();
    }

    // 5. Remove manifest-tracked files and schedule self-cleanup on exit (never rmdir /s /q).
    let mut uninstall_error: Option<String> = None;
    if let Ok(current_exe) = std::env::current_exe() {
        if let Some(install_dir) = current_exe.parent() {
            let env_vars = collect_system_env_vars();
            match perform_scoped_uninstall_with_env(install_dir, true, &env_vars) {
                Ok(_) => {
                    let canonical_dir = std::fs::canonicalize(install_dir)
                        .map(|p| strip_verbatim_prefix(&p))
                        .unwrap_or_else(|_| install_dir.to_path_buf());
                    let exe_str = strip_verbatim_prefix(&current_exe)
                        .to_string_lossy()
                        .into_owned();
                    let manifest_str = canonical_dir
                        .join(INSTALL_MANIFEST_FILE)
                        .to_string_lossy()
                        .into_owned();
                    let dir_str = canonical_dir.to_string_lossy().into_owned();
                    let mut del_cmd = std::process::Command::new("cmd.exe");
                    del_cmd.args([
                        "/c",
                        &format!(
                            "timeout /t 1 /nobreak >nul & del /f /q \"{}\" & del /f /q \"{}\" & rmdir \"{}\"",
                            exe_str, manifest_str, dir_str
                        ),
                    ]);
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        const CREATE_NO_WINDOW: u32 = 0x08000000;
                        del_cmd.creation_flags(CREATE_NO_WINDOW);
                    }
                    let _ = del_cmd.spawn();
                }
                Err(err) => {
                    uninstall_error = Some(err);
                }
            }
        }
    }

    if !is_silent {
        #[cfg(windows)]
        {
            use windows::core::{w, HSTRING};
            use windows::Win32::UI::WindowsAndMessaging::{
                MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK,
            };
            unsafe {
                if let Some(err) = uninstall_error {
                    let msg = HSTRING::from(format!(
                        "Could not safely remove application files:\n{err}"
                    ));
                    MessageBoxW(
                        None,
                        windows::core::PCWSTR(msg.as_ptr()),
                        w!("Rust Wallpaper Uninstall"),
                        MB_OK | MB_ICONERROR,
                    );
                } else {
                    MessageBoxW(
                        None,
                        w!("Rust Wallpaper was successfully removed from your computer."),
                        w!("Rust Wallpaper Uninstall"),
                        MB_OK | MB_ICONINFORMATION,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        perform_scoped_uninstall_with_env, strip_verbatim_prefix, validate_uninstall_dir_with_env,
        INSTALL_MANIFEST_FILE,
    };
    use std::path::Path;

    fn sample_env() -> Vec<(String, String)> {
        vec![
            ("SYSTEMROOT".into(), r"C:\Windows".into()),
            ("WINDIR".into(), r"C:\Windows".into()),
            ("PROGRAMFILES".into(), r"C:\Program Files".into()),
            ("PROGRAMFILES(X86)".into(), r"C:\Program Files (x86)".into()),
            ("PROGRAMDATA".into(), r"C:\ProgramData".into()),
            ("USERPROFILE".into(), r"C:\Users\Alice".into()),
            ("APPDATA".into(), r"C:\Users\Alice\AppData\Roaming".into()),
            ("LOCALAPPDATA".into(), r"C:\Users\Alice\AppData\Local".into()),
        ]
    }

    fn write_test_manifest(dir: &Path, root_override: Option<&Path>) {
        let canonical = strip_verbatim_prefix(&std::fs::canonicalize(dir).unwrap());
        let root_str = root_override
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| canonical.to_string_lossy().into_owned())
            .replace('\\', "\\\\");
        let json = format!(
            "{{\n  \"app\": \"RustWallpaper\",\n  \"version\": \"0.1.0\",\n  \"install_root\": \"{root_str}\",\n  \"files\": [\n    \"RustWallpaper.exe\",\n    \"bin\\\\mpv\\\\mpv.exe\",\n    \"{INSTALL_MANIFEST_FILE}\"\n  ],\n  \"directories\": [\n    \"bin\",\n    \"bin\\\\mpv\"\n  ]\n}}\n"
        );
        std::fs::write(dir.join(INSTALL_MANIFEST_FILE), json).unwrap();
    }

    #[test]
    fn uninstall_rejects_unsafe_roots_and_missing_or_mismatched_manifest() {
        let env = sample_env();
        for unsafe_dir in [
            r"C:\",
            r"C:\Windows",
            r"C:\Program Files",
            r"C:\Users\Alice",
            r"C:\Users\Alice\Desktop",
            r"C:\Users\Alice\AppData\Local",
        ] {
            assert!(
                validate_uninstall_dir_with_env(Path::new(unsafe_dir), &env).is_err(),
                "expected '{unsafe_dir}' to be rejected"
            );
        }

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rw-uninstall-guard-{nanos}"));
        std::fs::create_dir_all(&root).unwrap();

        // Missing manifest
        assert!(perform_scoped_uninstall_with_env(&root, false, &env).is_err());

        // Mismatched install_root
        write_test_manifest(&root, Some(Path::new(r"C:\Somewhere\Else")));
        assert!(perform_scoped_uninstall_with_env(&root, false, &env).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn uninstall_removes_only_tracked_files_and_preserves_unrelated_user_files() {
        let env = sample_env();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rw-uninstall-scoped-{nanos}"));
        let app_dir = root.join("RustWallpaper");
        std::fs::create_dir_all(app_dir.join("bin").join("mpv")).unwrap();
        std::fs::write(app_dir.join("RustWallpaper.exe"), b"exe").unwrap();
        std::fs::write(app_dir.join("bin").join("mpv").join("mpv.exe"), b"mpv").unwrap();
        std::fs::write(app_dir.join("user-notes.txt"), b"do not delete").unwrap();
        write_test_manifest(&app_dir, None);

        let report = perform_scoped_uninstall_with_env(&app_dir, false, &env).unwrap();
        assert_eq!(report.removed_files, 3);
        assert_eq!(report.removed_dirs, 2);
        assert!(!report.root_removed);
        assert!(!app_dir.join("RustWallpaper.exe").exists());
        assert!(!app_dir.join("bin").exists());
        assert!(app_dir.join("user-notes.txt").is_file());

        // Now remove the unrelated file and test clean root removal
        std::fs::remove_file(app_dir.join("user-notes.txt")).unwrap();
        std::fs::create_dir_all(app_dir.join("bin").join("mpv")).unwrap();
        std::fs::write(app_dir.join("RustWallpaper.exe"), b"exe").unwrap();
        std::fs::write(app_dir.join("bin").join("mpv").join("mpv.exe"), b"mpv").unwrap();
        write_test_manifest(&app_dir, None);

        let report2 = perform_scoped_uninstall_with_env(&app_dir, false, &env).unwrap();
        assert!(report2.root_removed);
        assert!(!app_dir.exists());

        let _ = std::fs::remove_dir_all(&root);
    }
}
