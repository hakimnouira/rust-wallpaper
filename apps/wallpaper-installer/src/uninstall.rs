#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

const INSTALL_MANIFEST_FILE: &str = ".rustwallpaper-install.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct UninstallCliArgs {
    silent: bool,
}

fn parse_uninstall_args(args: &[String]) -> UninstallCliArgs {
    let silent = args.iter().skip(1).any(|a| {
        a.eq_ignore_ascii_case("/S")
            || a.eq_ignore_ascii_case("--silent")
            || a.eq_ignore_ascii_case("-s")
    });
    UninstallCliArgs { silent }
}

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
            return Err(format!(
                "Unsafe relative file path in manifest: '{rel_file}'"
            ));
        }
        let lower = rel_file.replace('/', "\\").to_ascii_lowercase();
        if defer_self_cleanup && (lower == "uninstall.exe" || lower == INSTALL_MANIFEST_FILE) {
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

fn validate_user_data_dir_with_env(local_app_data: Option<&str>) -> Result<PathBuf, String> {
    let raw = local_app_data
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "LOCALAPPDATA is not set; cannot locate user data directory.".to_string())?;
    let base = PathBuf::from(raw);
    if !base.is_absolute() {
        return Err("LOCALAPPDATA must be an absolute path.".into());
    }
    if base.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("LOCALAPPDATA must not contain '..' segments.".into());
    }
    if is_drive_root_or_prefix_only(&base) {
        return Err("LOCALAPPDATA cannot be a drive root.".into());
    }

    let candidate = base.join("RustWallpaper");
    let has_expected_name = candidate
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "RustWallpaper");
    if !has_expected_name {
        return Err("User data directory must be named 'RustWallpaper'.".into());
    }

    let expected_norm = format!(
        "{}\\rustwallpaper",
        normalize_path_for_compare(&base).trim_end_matches('\\')
    );
    if normalize_path_for_compare(&candidate) != expected_norm {
        return Err("User data directory must be directly under LOCALAPPDATA.".into());
    }

    Ok(candidate)
}

fn remove_user_data_dir_with_env(local_app_data: Option<&str>) -> Result<bool, String> {
    let data_dir = validate_user_data_dir_with_env(local_app_data)?;
    if !data_dir.exists() {
        return Ok(false);
    }
    if !data_dir.is_dir() {
        return Err(format!(
            "User data path '{}' is not a directory.",
            data_dir.display()
        ));
    }
    std::fs::remove_dir_all(&data_dir).map_err(|e| {
        format!(
            "Failed to remove user data directory '{}': {e}",
            data_dir.display()
        )
    })?;
    Ok(true)
}

#[derive(Debug, Clone)]
struct SelfCleanupPaths {
    exe_str: String,
    manifest_str: String,
    dir_str: String,
}

impl SelfCleanupPaths {
    fn spawn_cleanup(&self) {
        let mut del_cmd = std::process::Command::new(wallpaper_windows::system_tool("cmd.exe"));
        del_cmd.args([
            "/c",
            &format!(
                "timeout /t 1 /nobreak >nul & del /f /q \"{}\" & del /f /q \"{}\" & rmdir \"{}\"",
                self.exe_str, self.manifest_str, self.dir_str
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
}

fn resolve_validated_install_dir() -> Result<PathBuf, String> {
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Failed to determine uninstaller path: {e}"))?;
    let install_dir = current_exe
        .parent()
        .ok_or_else(|| "Uninstaller has no parent directory.".to_string())?;
    let env_vars = collect_system_env_vars();
    validate_uninstall_dir_with_env(install_dir, &env_vars)
}

fn stop_running_processes(install_dir: &Path) {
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
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        kill_cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = kill_cmd.output();

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let escaped_dir = install_dir.to_string_lossy().replace('\'', "''");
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
    }
    #[cfg(not(windows))]
    let _ = install_dir;
}

fn remove_shortcuts_and_registry() {
    // Remove desktop shortcut
    if let Ok(userprofile) = std::env::var("USERPROFILE") {
        let desktop_lnk = PathBuf::from(&userprofile)
            .join("Desktop")
            .join("Rust Wallpaper.lnk");
        let _ = std::fs::remove_file(desktop_lnk);
    }

    // Remove Start Menu shortcuts
    if let Ok(appdata) = std::env::var("APPDATA") {
        let programs_dir = PathBuf::from(&appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        let _ = std::fs::remove_file(programs_dir.join("Rust Wallpaper.lnk"));
        let _ = std::fs::remove_file(programs_dir.join("Uninstall RustWallpaper.lnk"));
    }

    // Remove Windows Registry entries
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
}

enum UninstallOutcome {
    Progress(f32, String),
    Done {
        cleanup: Option<SelfCleanupPaths>,
        removed_user_data: bool,
    },
    Failed(String),
}

fn execute_uninstall(
    delete_user_data: bool,
    tx: Option<&mpsc::Sender<UninstallOutcome>>,
) -> Result<(Option<SelfCleanupPaths>, bool), String> {
    let report = |pct: f32, msg: &str| {
        if let Some(sender) = tx {
            let _ = sender.send(UninstallOutcome::Progress(pct, msg.to_string()));
        }
    };

    report(0.10, "Restoring desktop icons and taskbar…");
    #[cfg(windows)]
    {
        let _ = wallpaper_windows::set_desktop_icons_hidden(false);
        wallpaper_windows::set_windows_taskbar_hidden(false);
    }

    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Failed to determine uninstaller path: {e}"))?;
    let install_dir = current_exe
        .parent()
        .ok_or_else(|| "Uninstaller has no parent directory.".to_string())?
        .to_path_buf();

    report(0.25, "Stopping running Rust Wallpaper processes…");
    stop_running_processes(&install_dir);

    report(0.45, "Removing shortcuts and registry entries…");
    remove_shortcuts_and_registry();

    report(0.65, "Removing application files…");
    let env_vars = collect_system_env_vars();
    perform_scoped_uninstall_with_env(&install_dir, true, &env_vars)?;

    let canonical_dir = std::fs::canonicalize(&install_dir)
        .map(|p| strip_verbatim_prefix(&p))
        .unwrap_or(install_dir);
    let cleanup = SelfCleanupPaths {
        exe_str: strip_verbatim_prefix(&current_exe)
            .to_string_lossy()
            .into_owned(),
        manifest_str: canonical_dir
            .join(INSTALL_MANIFEST_FILE)
            .to_string_lossy()
            .into_owned(),
        dir_str: canonical_dir.to_string_lossy().into_owned(),
    };

    let mut removed_user_data = false;
    if delete_user_data {
        report(0.85, "Removing wallpaper library, downloads & settings…");
        let local_app_data = std::env::var("LOCALAPPDATA").ok();
        removed_user_data = remove_user_data_dir_with_env(local_app_data.as_deref())?;
    }

    report(1.0, "Uninstall complete.");
    Ok((Some(cleanup), removed_user_data))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum UninstallStep {
    Confirm,
    Uninstalling,
    Finished,
    Failed,
}

struct UninstallApp {
    step: UninstallStep,
    install_dir_display: String,
    dir_validation_error: Option<String>,
    delete_user_data: bool,
    removed_user_data: bool,
    progress_pct: f32,
    progress_status: String,
    error_message: Option<String>,
    rx: Option<mpsc::Receiver<UninstallOutcome>>,
    pending_self_cleanup: Option<SelfCleanupPaths>,
}

impl Default for UninstallApp {
    fn default() -> Self {
        let (install_dir_display, dir_validation_error) = match resolve_validated_install_dir() {
            Ok(dir) => (dir.display().to_string(), None),
            Err(err) => (
                std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|d| d.display().to_string()))
                    .unwrap_or_else(|| "<unknown>".to_string()),
                Some(err),
            ),
        };
        Self {
            step: UninstallStep::Confirm,
            install_dir_display,
            dir_validation_error,
            delete_user_data: false,
            removed_user_data: false,
            progress_pct: 0.0,
            progress_status: "Ready to uninstall…".into(),
            error_message: None,
            rx: None,
            pending_self_cleanup: None,
        }
    }
}

impl eframe::App for UninstallApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(cleanup) = self.pending_self_cleanup.take() {
            cleanup.spawn_cleanup();
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(50));

        if let Some(ref rx) = self.rx {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    UninstallOutcome::Progress(pct, status) => {
                        self.progress_pct = pct;
                        self.progress_status = status;
                    }
                    UninstallOutcome::Done {
                        cleanup,
                        removed_user_data,
                    } => {
                        self.progress_pct = 1.0;
                        self.pending_self_cleanup = cleanup;
                        self.removed_user_data = removed_user_data;
                        self.step = UninstallStep::Finished;
                    }
                    UninstallOutcome::Failed(err) => {
                        self.error_message = Some(err);
                        self.step = UninstallStep::Failed;
                    }
                }
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(10.0);
            match self.step {
                UninstallStep::Confirm => {
                    let dark = ctx.style().visuals.dark_mode;
                    let card_bg = if dark {
                        egui::Color32::from_rgb(26, 30, 40)
                    } else {
                        egui::Color32::from_rgb(238, 241, 246)
                    };
                    let accent_err = if dark {
                        egui::Color32::LIGHT_RED
                    } else {
                        egui::Color32::from_rgb(185, 28, 28)
                    };
                    let uninstall_btn_col = if dark {
                        egui::Color32::from_rgb(255, 110, 110)
                    } else {
                        egui::Color32::from_rgb(185, 28, 28)
                    };

                    ui.heading(
                        egui::RichText::new("Uninstall Rust Wallpaper")
                            .size(22.0)
                            .strong(),
                    );
                    ui.add_space(8.0);
                    ui.label("Are you sure you want to remove Rust Wallpaper and all its application components?");
                    ui.add_space(10.0);

                    egui::Frame::group(ui.style())
                        .fill(card_bg)
                        .inner_margin(12.0)
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new("Install directory:").strong());
                            ui.label(&self.install_dir_display);
                        });

                    if let Some(ref err) = self.dir_validation_error {
                        ui.add_space(8.0);
                        ui.colored_label(accent_err, err);
                    }

                    ui.add_space(14.0);
                    ui.checkbox(
                        &mut self.delete_user_data,
                        "Also delete my wallpaper library, downloads & settings",
                    );

                    ui.with_layout(egui::Layout::bottom_up(egui::Align::RIGHT), |ui| {
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            let uninstall_btn = egui::Button::new(
                                egui::RichText::new("Uninstall")
                                    .color(uninstall_btn_col)
                                    .strong(),
                            );
                            if ui
                                .add_enabled(self.dir_validation_error.is_none(), uninstall_btn)
                                .clicked()
                            {
                                let delete_data = self.delete_user_data;
                                let (tx, rx) = mpsc::channel();
                                self.rx = Some(rx);
                                self.step = UninstallStep::Uninstalling;
                                std::thread::spawn(move || {
                                    match execute_uninstall(delete_data, Some(&tx)) {
                                        Ok((cleanup, removed_user_data)) => {
                                            let _ = tx.send(UninstallOutcome::Done {
                                                cleanup,
                                                removed_user_data,
                                            });
                                        }
                                        Err(err) => {
                                            let _ = tx.send(UninstallOutcome::Failed(err));
                                        }
                                    }
                                });
                            }
                        });
                        ui.separator();
                    });
                }
                UninstallStep::Uninstalling => {
                    ui.heading("Uninstalling Rust Wallpaper…");
                    ui.add_space(18.0);
                    ui.add(
                        egui::ProgressBar::new(self.progress_pct)
                            .show_percentage()
                            .animate(true),
                    );
                    ui.add_space(12.0);
                    ui.label(&self.progress_status);
                }
                UninstallStep::Finished => {
                    let accent_ok = if ctx.style().visuals.dark_mode {
                        egui::Color32::from_rgb(0, 255, 160)
                    } else {
                        egui::Color32::from_rgb(21, 128, 61)
                    };
                    ui.vertical_centered(|ui| {
                        ui.add_space(12.0);
                        ui.heading(
                            egui::RichText::new("✔ Rust Wallpaper Uninstalled")
                                .color(accent_ok)
                                .size(22.0)
                                .strong(),
                        );
                        ui.add_space(14.0);
                    });
                    ui.label("Rust Wallpaper was successfully removed from your computer.");
                    ui.add_space(6.0);
                    if self.removed_user_data {
                        ui.label("Your wallpaper library, downloads & settings were also deleted.");
                    } else {
                        ui.label("Your wallpaper library, downloads & settings were preserved.");
                    }
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::RIGHT), |ui| {
                        if ui.button("Close").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        ui.separator();
                    });
                }
                UninstallStep::Failed => {
                    let accent_err = if ctx.style().visuals.dark_mode {
                        egui::Color32::LIGHT_RED
                    } else {
                        egui::Color32::from_rgb(185, 28, 28)
                    };
                    ui.heading(
                        egui::RichText::new("Uninstall Failed")
                            .color(accent_err)
                            .size(22.0)
                            .strong(),
                    );
                    ui.add_space(12.0);
                    if let Some(ref err) = self.error_message {
                        ui.colored_label(accent_err, err);
                    }
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::RIGHT), |ui| {
                        if ui.button("Close").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        ui.separator();
                    });
                }
            }
        });
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cli = parse_uninstall_args(&args);

    if cli.silent {
        if let Ok((Some(cleanup), _)) = execute_uninstall(false, None) {
            cleanup.spawn_cleanup();
        }
        return;
    }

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
        .with_inner_size([520.0, 320.0])
        .with_resizable(false)
        .with_title("Rust Wallpaper Uninstall");

    if let Some(icon) = icon_data {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let _ = eframe::run_native(
        "Rust Wallpaper Uninstall",
        options,
        Box::new(|_cc| Ok(Box::new(UninstallApp::default()))),
    );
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
            (
                "LOCALAPPDATA".into(),
                r"C:\Users\Alice\AppData\Local".into(),
            ),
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

    #[test]
    fn parse_uninstall_args_handles_silent_flags() {
        use super::parse_uninstall_args;

        assert!(!parse_uninstall_args(&["uninstall.exe".into()]).silent);
        assert!(parse_uninstall_args(&["uninstall.exe".into(), "/S".into()]).silent);
        assert!(parse_uninstall_args(&["uninstall.exe".into(), "/s".into()]).silent);
        assert!(parse_uninstall_args(&["uninstall.exe".into(), "--silent".into()]).silent);
        assert!(parse_uninstall_args(&["uninstall.exe".into(), "-s".into()]).silent);
    }

    #[test]
    fn user_data_dir_validation_and_removal_is_scoped_to_localappdata_rustwallpaper() {
        use super::{remove_user_data_dir_with_env, validate_user_data_dir_with_env};
        use std::path::PathBuf;

        assert!(validate_user_data_dir_with_env(None).is_err());
        assert!(validate_user_data_dir_with_env(Some("")).is_err());
        assert!(validate_user_data_dir_with_env(Some(r"relative\Local")).is_err());
        assert!(validate_user_data_dir_with_env(Some(r"C:\")).is_err());
        assert!(validate_user_data_dir_with_env(Some(r"C:\Users\Alice\..\Local")).is_err());

        let valid = validate_user_data_dir_with_env(Some(r"C:\Users\Alice\AppData\Local")).unwrap();
        assert_eq!(
            valid,
            PathBuf::from(r"C:\Users\Alice\AppData\Local\RustWallpaper")
        );

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let fake_local = std::env::temp_dir().join(format!("rw-localappdata-test-{nanos}"));
        let data_dir = fake_local.join("RustWallpaper");
        let sibling_dir = fake_local.join("OtherApp");
        std::fs::create_dir_all(data_dir.join("wallpapers")).unwrap();
        std::fs::create_dir_all(&sibling_dir).unwrap();
        std::fs::write(data_dir.join("settings.json"), b"{}").unwrap();
        std::fs::write(sibling_dir.join("keep.txt"), b"keep").unwrap();

        let removed = remove_user_data_dir_with_env(fake_local.to_str()).unwrap();
        assert!(removed);
        assert!(!data_dir.exists());
        assert!(sibling_dir.join("keep.txt").is_file());

        // Second call when already absent returns Ok(false)
        assert!(!remove_user_data_dir_with_env(fake_local.to_str()).unwrap());

        let _ = std::fs::remove_dir_all(&fake_local);
    }
}
