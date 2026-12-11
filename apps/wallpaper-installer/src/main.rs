#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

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
    install_dir: String,
    create_desktop_shortcut: bool,
    create_start_menu_shortcut: bool,
    start_on_boot: bool,
    install_browser_extension: bool,
    launch_on_finish: bool,
    progress_status: String,
    progress_pct: f32,
    progress_rx: Option<mpsc::Receiver<(f32, String)>>,
}

impl Default for InstallerApp {
    fn default() -> Self {
        let default_dir = get_default_install_dir();
        Self {
            step: InstallStep::Welcome,
            install_dir: default_dir.to_string_lossy().to_string(),
            create_desktop_shortcut: true,
            create_start_menu_shortcut: true,
            start_on_boot: true,
            install_browser_extension: true,
            launch_on_finish: true,
            progress_status: "Ready to install…".into(),
            progress_pct: 0.0,
            progress_rx: None,
        }
    }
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

    let mut cmd = std::process::Command::new("powershell");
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

fn candidate_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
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

fn find_file_candidate(names: &[&str]) -> Option<PathBuf> {
    candidate_roots()
        .into_iter()
        .flat_map(|root| names.iter().map(move |name| root.join(name)))
        .find(|candidate| candidate.is_file())
}

fn find_dir_candidate(names: &[&str]) -> Option<PathBuf> {
    candidate_roots()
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
        kill_cmd.creation_flags(CREATE_NO_WINDOW);
        let _ = kill_cmd.output();

        // Terminate only mpv.exe processes running from inside target_dir (never touch browsers or unrelated mpv).
        let escaped_dir = target_dir.to_string_lossy().replace('\'', "''");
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
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn copy_required(source: &Path, destination: &Path, description: &str) -> Result<(), String> {
    std::fs::copy(source, destination)
        .map(|_| ())
        .map_err(|error| {
            format!(
                "Failed to install {description} from '{}' to '{}': {error}",
                source.display(),
                destination.display()
            )
        })
}

fn execute_installation(
    target_dir: PathBuf,
    create_desktop: bool,
    create_start_menu: bool,
    start_on_boot: bool,
    install_browser_extension: bool,
    tx: mpsc::Sender<(f32, String)>,
) -> Result<PathBuf, String> {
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

    // 1. Copy RustWallpaper.exe
    let _ = tx.send((0.25, "Installing Rust Wallpaper core executable…".into()));
    let main_exe =
        find_file_candidate(&["RustWallpaper.exe", "wallpaper-ui.exe"]).ok_or_else(|| {
            "Could not find RustWallpaper.exe or wallpaper-ui.exe to install".to_string()
        })?;

    let dest_main_exe = target_dir.join("RustWallpaper.exe");
    std::fs::copy(&main_exe, &dest_main_exe)
        .map_err(|e| format!("Failed to copy RustWallpaper.exe: {e}"))?;

    // 2. The installed UI starts this companion daemon beside itself.
    let _ = tx.send((0.40, "Installing daemon companion binary…".into()));
    let daemon_exe = find_file_candidate(&["wallpaper-daemon.exe"])
        .ok_or_else(|| "Release package is missing wallpaper-daemon.exe".to_string())?;
    copy_required(
        &daemon_exe,
        &target_dir.join("wallpaper-daemon.exe"),
        "wallpaper daemon",
    )?;

    // 3. The uninstaller is required for a complete Windows installation.
    let _ = tx.send((0.55, "Installing uninstaller…".into()));
    let uninstaller_exe = find_file_candidate(&["uninstall.exe"])
        .ok_or_else(|| "Release package is missing uninstall.exe".to_string())?;
    copy_required(
        &uninstaller_exe,
        &target_dir.join("uninstall.exe"),
        "uninstaller",
    )?;

    // 4. Copy packaged branding and demo wallpapers.
    let _ = tx.send((0.65, "Installing application assets…".into()));
    for asset in [
        "assets/icon.ico",
        "assets/icon.png",
        "assets/wallpapers/sample-nature.mp4",
        "assets/wallpapers/sample-abstract.webm",
    ] {
        if let Some(source) = find_file_candidate(&[asset]) {
            let destination = target_dir.join(asset);
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("Failed to create asset directory: {error}"))?;
            }
            copy_required(&source, &destination, asset)?;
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
    let mpv_exe = find_file_candidate(&["bin/mpv/mpv.exe", "mpv.exe"])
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
    if let Some(mpv_parent) = mpv_exe.parent() {
        for binary_name in ["ffmpeg.exe", "d3dcompiler_43.dll"] {
            let source = mpv_parent.join(binary_name);
            if source.is_file() {
                copy_required(&source, &mpv_dir.join(binary_name), binary_name)?;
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
        let start_menu_shortcut = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Rust Wallpaper.lnk");
        create_shortcut(&dest_main_exe, &start_menu_shortcut, icon_opt, &target_dir)?;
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

        let unpacked_src =
            find_dir_candidate(&["extension/unpacked", "extension", "extensions/chrome"])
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

        let crx_candidate = find_file_candidate(&[
            "extension/chrome.crx",
            "chrome.crx",
            "RustWallpaper-Extension.crx",
        ])
        .ok_or_else(|| {
            "Release package is missing the signed browser extension package".to_string()
        })?;
        let target_crx = ext_dir.join("chrome.crx");
        copy_required(&crx_candidate, &target_crx, "browser extension")?;
        wallpaper_windows::register_browser_extension(Some(&target_crx))
            .map_err(|error| format!("Could not register the browser extension: {error}"))?;
    }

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
                    self.step = InstallStep::Finished;
                }
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(10.0);

            match &self.step {
                InstallStep::Welcome => {
                    ui.vertical_centered(|ui| {
                        ui.heading(
                            egui::RichText::new("Welcome to Rust Wallpaper Setup")
                                .size(24.0)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                                .color(egui::Color32::from_rgb(100, 200, 255)),
                        );
                        ui.add_space(16.0);
                    });

                    egui::Frame::group(ui.style())
                        .fill(egui::Color32::from_rgb(26, 30, 40))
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
                    ui.heading("Installation Options");
                    ui.add_space(10.0);

                    ui.label("Destination Folder:");
                    ui.horizontal(|ui| {
                        ui.text_edit_singleline(&mut self.install_dir);
                        if ui.button("📁 Browse…").clicked() {
                            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                self.install_dir = folder.display().to_string();
                            }
                        }
                    });
                    ui.small("Rust Wallpaper will be installed into this directory.");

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
                            if ui
                                .button(
                                    egui::RichText::new("Install")
                                        .color(egui::Color32::from_rgb(0, 255, 160))
                                        .strong(),
                                )
                                .clicked()
                            {
                                let target_path = PathBuf::from(self.install_dir.trim());
                                let desktop_sc = self.create_desktop_shortcut;
                                let start_sc = self.create_start_menu_shortcut;
                                let boot = self.start_on_boot;
                                let ext = self.install_browser_extension;

                                let (tx, rx) = mpsc::channel();
                                self.progress_rx = Some(rx);
                                self.step = InstallStep::Installing;

                                std::thread::spawn(move || {
                                    match execute_installation(
                                        target_path,
                                        desktop_sc,
                                        start_sc,
                                        boot,
                                        ext,
                                        tx.clone(),
                                    ) {
                                        Ok(_) => {}
                                        Err(e) => {
                                            let _ = tx.send((0.99, format!("ERROR: {e}")));
                                        }
                                    }
                                });
                            }
                        });
                        ui.separator();
                    });
                }

                InstallStep::Installing => {
                    ui.heading("Installing Rust Wallpaper…");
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
                        ui.colored_label(egui::Color32::LIGHT_RED, &self.progress_status);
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
                                .color(egui::Color32::LIGHT_RED)
                                .size(22.0)
                                .strong(),
                        );
                    });
                    ui.add_space(16.0);
                    ui.colored_label(egui::Color32::LIGHT_RED, &self.progress_status);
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
                                .color(egui::Color32::from_rgb(0, 255, 160))
                                .size(22.0)
                                .strong(),
                        );
                        ui.add_space(16.0);
                    });

                    egui::Frame::group(ui.style())
                        .fill(egui::Color32::from_rgb(24, 32, 28))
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
    let is_silent = args
        .iter()
        .any(|a| a == "/S" || a == "--silent" || a == "-s");

    if is_silent {
        let (tx, _rx) = mpsc::channel();
        let target_dir = get_default_install_dir();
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
        .with_title("Rust Wallpaper Setup");

    if let Some(icon) = icon_data {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Rust Wallpaper Setup",
        options,
        Box::new(|_cc| Ok(Box::new(InstallerApp::default()))),
    )
}

#[cfg(test)]
mod tests {
    use super::copy_dir_recursive;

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
}
