use super::theme::{muted_color, subtle_frame};
use super::*;
use std::path::Path;
use std::time::{Duration, Instant};

fn browser_exe_name(browser_name: &str) -> &'static str {
    let lower = browser_name.to_ascii_lowercase();
    if lower.contains("brave") {
        "brave.exe"
    } else if lower.contains("edge") {
        "msedge.exe"
    } else if lower.contains("vivaldi") {
        "vivaldi.exe"
    } else if lower.contains("opera") {
        "opera.exe"
    } else {
        "chrome.exe"
    }
}

pub(super) fn open_url_in_default_browser(url: &str) {
    let mut cmd = std::process::Command::new("rundll32");
    cmd.args(["url.dll,FileProtocolHandler", url]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd.spawn();
}

fn cached_browser_running(ctx: &egui::Context, browser_name: &str) -> bool {
    let key = egui::Id::new(("ext_browser_running", browser_name));
    let now = Instant::now();
    if let Some((checked_at, running)) = ctx.data(|d| d.get_temp::<(Instant, bool)>(key)) {
        if now.duration_since(checked_at) < Duration::from_secs(3) {
            return running;
        }
    }
    let exe_name = browser_exe_name(browser_name);
    let running = wallpaper_windows::browser_extension::is_browser_running(Path::new(exe_name));
    ctx.data_mut(|d| d.insert_temp(key, (now, running)));
    running
}

impl DesktopApp {
    pub(super) fn render_extension(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        let accent = accent_color(&self.theme);
        let muted = muted_color(&self.theme);

        ui.horizontal(|ui| {
            ui.heading("Browser Companion Extension");
            let ext_ver = if snapshot.extension_status.version.is_empty() {
                wallpaper_windows::EXTENSION_VERSION
            } else {
                &snapshot.extension_status.version
            };
            ui.add_space(6.0);
            egui::Frame::none()
                .fill(soft_accent(&self.theme))
                .rounding(egui::Rounding::same(6.0))
                .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(format!("v{ext_ver}"))
                            .small()
                            .strong()
                            .color(accent),
                    );
                });
        });
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(
                "One-click send web videos, GIFs, and wallpapers from Chrome, Edge, or Brave.",
            )
            .small()
            .color(muted),
        );
        ui.add_space(10.0);

        let ext = &snapshot.extension_status;
        if !ext.fetched {
            ui.label("Loading extension status...");
            return;
        }

        // --- 1. Status Header Card ---
        let enabled = ext.registered;
        let toggle_label = if enabled {
            "Disable Extension"
        } else {
            "Enable Extension"
        };
        let toggle_color = if enabled {
            egui::Color32::from_rgb(220, 80, 80)
        } else {
            accent
        };

        card_frame(&self.theme).show(ui, |ui| {
            ui.horizontal(|ui| {
                let (dot_color, status_text) = if enabled {
                    (egui::Color32::from_rgb(34, 197, 94), "Extension Active")
                } else {
                    (egui::Color32::from_rgb(138, 147, 166), "Extension Disabled")
                };
                let (dot_rect, _) =
                    ui.allocate_exact_size(egui::vec2(9.0, 9.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 4.0, dot_color);
                ui.label(egui::RichText::new(status_text).strong());

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(toggle_label).color(egui::Color32::WHITE),
                            )
                            .fill(toggle_color),
                        )
                        .clicked()
                    {
                        let msg = if enabled {
                            "Disabling browser extension..."
                        } else {
                            "Enabling browser extension..."
                        };
                        self.send(Command::SetExtensionEnabled { enabled: !enabled }, msg);
                    }
                });
            });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);

            ui.label(
                egui::RichText::new("Detected Browsers")
                    .small()
                    .strong()
                    .color(muted),
            );
            ui.add_space(4.0);
            if ext.browsers.is_empty() {
                ui.small("No supported Chromium browsers detected.");
            } else {
                for browser in &ext.browsers {
                    let is_running =
                        browser.installed && cached_browser_running(ui.ctx(), &browser.name);
                    ui.horizontal(|ui| {
                        super::icons::draw_icon(ui, super::icons::Icon::Puzzle, 14.0, accent);
                        ui.label(&browser.name);

                        if browser.installed {
                            ui.colored_label(egui::Color32::from_rgb(34, 197, 94), "Installed");
                        } else {
                            ui.colored_label(egui::Color32::from_rgb(156, 163, 175), "Not found");
                        }

                        if is_running {
                            ui.separator();
                            ui.colored_label(egui::Color32::from_rgb(56, 189, 248), "● Running");
                        }

                        ui.separator();
                        if browser.registered {
                            ui.colored_label(egui::Color32::from_rgb(34, 197, 94), "Registered");
                        } else {
                            ui.colored_label(
                                egui::Color32::from_rgb(245, 158, 11),
                                "Not registered",
                            );
                        }
                    });
                }
            }
        });

        ui.add_space(8.0);

        // --- 2. Install & Launch Card ---
        let guide_id = egui::Id::new("ext_show_install_guide");
        let show_guide = ui
            .ctx()
            .data(|d| d.get_temp::<bool>(guide_id).unwrap_or(false));

        card_frame(&self.theme).show(ui, |ui| {
            ui.label(egui::RichText::new("Install & Launch").strong());
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(
                    "Launch an isolated browser session immediately, or load the unpacked extension into your main browser.",
                )
                .small()
                .color(muted),
            );
            ui.add_space(8.0);

            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("Launch Isolated Browser with Extension")
                                .color(egui::Color32::WHITE)
                                .strong(),
                        )
                        .fill(accent),
                    )
                    .on_hover_text(
                        "Launches a dedicated browser profile with the extension pre-loaded (works even while Brave/Chrome is already open)",
                    )
                    .clicked()
                {
                    match wallpaper_windows::launch_browser_with_extension(None) {
                        Ok(()) => {
                            self.notice =
                                "Launched isolated browser with RustWallpaper Companion loaded!"
                                    .into();
                        }
                        Err(e) => {
                            self.notice = format!("Launch failed: {e}");
                        }
                    }
                }

                if ui
                    .button("Install in Main Browser (2 Clicks)")
                    .on_hover_text(
                        "Opens your main browser's extensions page and copies the unpacked folder path to your clipboard",
                    )
                    .clicked()
                {
                    match wallpaper_windows::browser_extension::open_browser_extensions_page() {
                        Ok((unpacked, url)) => {
                            ui.ctx().copy_text(unpacked.to_string_lossy().into_owned());
                            ui.ctx().data_mut(|d| d.insert_temp(guide_id, true));
                            self.notice = format!(
                                "Opened {url} and copied unpacked path to clipboard!"
                            );
                        }
                        Err(e) => {
                            self.notice = format!("Failed to open extensions page: {e}");
                        }
                    }
                }
            });

            if show_guide {
                ui.add_space(8.0);
                subtle_frame(&self.theme).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("3-Step Main Browser Setup (Path Copied)")
                                .small()
                                .strong()
                                .color(accent),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Hide").clicked() {
                                ui.ctx().data_mut(|d| d.insert_temp(guide_id, false));
                            }
                        });
                    });
                    ui.add_space(2.0);
                    ui.small("1. Enable Developer mode (top-right toggle on extensions page)");
                    ui.small("2. Click Load unpacked");
                    ui.small("3. Press Ctrl+V and Enter in the folder dialog");
                });
            }

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("Copy Path")
                    .on_hover_text("Copies the unpacked extension directory path to clipboard")
                    .clicked()
                {
                    let unpacked_dir = wallpaper_windows::copy_extension_path_hint();
                    ui.ctx()
                        .copy_text(unpacked_dir.to_string_lossy().into_owned());
                    self.notice = format!("Copied unpacked path: {}", unpacked_dir.display());
                }

                if ui
                    .button("Open Unpacked Folder")
                    .on_hover_text("Opens the unpacked extension folder in File Explorer")
                    .clicked()
                {
                    let unpacked_dir = wallpaper_windows::copy_extension_path_hint();
                    let _ = std::process::Command::new("explorer.exe")
                        .arg(&unpacked_dir)
                        .spawn();
                }

                if ui
                    .button("Open Setup & Test Page")
                    .on_hover_text("Opens http://127.0.0.1:24242/extension/install in your browser")
                    .clicked()
                {
                    open_url_in_default_browser("http://127.0.0.1:24242/extension/install");
                }
            });
        });

        ui.add_space(8.0);

        // --- 2b. Extension Pairing Card ---
        let pairing_code_id = egui::Id::new("ext_pairing_code_info");
        let pairing_info = ui
            .ctx()
            .data(|d| d.get_temp::<wallpaper_daemon::web_api::PairingCodeInfo>(pairing_code_id));
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        card_frame(&self.theme).show(ui, |ui| {
            ui.label(egui::RichText::new("Extension Pairing").strong());
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(
                    "Generate a short-lived one-time pairing code and enter it in the browser extension popup.",
                )
                .small()
                .color(muted),
            );
            ui.add_space(8.0);

            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("Generate Pairing Code")
                                .color(egui::Color32::WHITE)
                                .strong(),
                        )
                        .fill(accent),
                    )
                    .clicked()
                {
                    match wallpaper_daemon::web_api::create_pairing_code() {
                        Ok(info) => {
                            ui.ctx().copy_text(info.code.clone());
                            ui.ctx().data_mut(|d| d.insert_temp(pairing_code_id, info));
                            self.notice = "Generated one-time pairing code and copied to clipboard.".into();
                        }
                        Err(e) => {
                            self.notice = format!("Failed to generate pairing code: {e}");
                        }
                    }
                }

                if let Some(ref info) = pairing_info {
                    if info.expires_at_unix > now_unix {
                        let remaining = info.expires_at_unix - now_unix;
                        ui.label(
                            egui::RichText::new(&info.code)
                                .monospace()
                                .strong()
                                .color(egui::Color32::from_rgb(52, 211, 153)),
                        );
                        if ui.button("Copy Code").clicked() {
                            ui.ctx().copy_text(info.code.clone());
                            self.notice = "Pairing code copied to clipboard.".into();
                        }
                        ui.label(
                            egui::RichText::new(format!("Expires in {remaining}s"))
                                .small()
                                .color(muted),
                        );
                    } else {
                        ui.colored_label(
                            egui::Color32::from_rgb(245, 158, 11),
                            "Pairing code expired — generate a new one.",
                        );
                    }
                }
            });
        });

        ui.add_space(8.0);

        // --- 3. Chrome Web Store Publishing Card ---
        let cws_zip = wallpaper_windows::browser_extension::find_cws_zip_candidate();
        card_frame(&self.theme).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Chrome Web Store Publishing").strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(ref zip_path) = cws_zip {
                        let name = zip_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("Package Ready");
                        ui.colored_label(egui::Color32::from_rgb(34, 197, 94), format!("● {name}"));
                    } else {
                        ui.colored_label(
                            egui::Color32::from_rgb(245, 158, 11),
                            "● CWS ZIP not found",
                        );
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(
                    "Store-signed builds use dynamic CORS and automatic Bearer token auth.",
                )
                .small()
                .color(muted),
            );
            ui.add_space(6.0);

            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        cws_zip.is_some(),
                        egui::Button::new("Open CWS Package Folder"),
                    )
                    .on_disabled_hover_text(
                        "No RustWallpaper-ChromeWebStore-*.zip found next to exe or in dist/",
                    )
                    .clicked()
                {
                    if let Some(zip_path) = &cws_zip {
                        if let Some(parent) = zip_path.parent() {
                            let _ = std::process::Command::new("explorer.exe")
                                .arg(parent)
                                .spawn();
                        }
                    }
                }

                if ui
                    .button("Open Chrome Developer Console")
                    .on_hover_text("Opens the Chrome Web Store Developer Dashboard")
                    .clicked()
                {
                    open_url_in_default_browser("https://chrome.google.com/webstore/devconsole");
                }
            });
        });

        ui.add_space(8.0);

        // --- 4. Compact Package & Connection Status ---
        card_frame(&self.theme).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Package:").small().color(muted));
                if ext.unpacked_available {
                    ui.colored_label(egui::Color32::from_rgb(34, 197, 94), "Unpacked Ready");
                } else {
                    ui.colored_label(egui::Color32::from_rgb(245, 158, 11), "Unpacked Missing");
                }

                ui.separator();
                if ext.crx_available {
                    ui.colored_label(egui::Color32::from_rgb(34, 197, 94), "CRX Ready");
                } else {
                    ui.colored_label(egui::Color32::from_rgb(156, 163, 175), "CRX Missing");
                }

                ui.separator();
                ui.label(
                    egui::RichText::new(format!("ID: {}", ext.extension_id))
                        .small()
                        .color(muted),
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if snapshot.connected {
                        ui.colored_label(
                            egui::Color32::from_rgb(52, 211, 153),
                            "● Daemon Connected",
                        );
                    } else {
                        ui.colored_label(
                            egui::Color32::from_rgb(239, 68, 68),
                            "● Daemon Disconnected",
                        );
                    }
                });
            });
        });
    }
}
