use super::*;

fn open_folder(path: Option<std::path::PathBuf>) {
    let Some(path) = path else {
        return;
    };
    let _ = std::fs::create_dir_all(&path);
    let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
}

fn sanitize_hotkey_input(value: &mut String) {
    if let Some(ch) = value.chars().rev().find(|c| c.is_ascii_alphanumeric()) {
        let upper = ch.to_ascii_uppercase();
        value.clear();
        value.push(upper);
    } else {
        value.clear();
    }
}

fn fullscreen_label(mode: FullscreenPauseMode) -> &'static str {
    match mode {
        FullscreenPauseMode::Never => "Never pause for windows",
        FullscreenPauseMode::ExclusiveOnly => "Exclusive fullscreen only",
        FullscreenPauseMode::Fullscreen => "Borderless + exclusive fullscreen",
        FullscreenPauseMode::MaximizedAndFullscreen => "Maximized windows + fullscreen",
    }
}

impl DesktopApp {
    pub(super) fn render_settings(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.heading("Settings & diagnostics");
        ui.add_space(8.0);

        ui.label("Connection");
        ui.label(if snapshot.connected {
            "Connected to local wallpaper daemon"
        } else {
            "Disconnected"
        });
        if let Some(error) = &snapshot.last_error {
            ui.colored_label(egui::Color32::LIGHT_RED, error);
        }
        ui.small("Closing the window (X) quits both the UI and wallpaper daemon. Click 'Tray' in the top bar to keep Rust Wallpaper running in the notification area.");
        ui.horizontal(|ui| {
            if ui.button("Open logs").clicked() {
                open_folder(wallpaper_daemon::logging::logs_dir());
            }
            if ui.button("Open data folder").clicked() {
                open_folder(wallpaper_daemon::logging::data_dir());
            }
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new("Quit Rust Wallpaper")
                            .strong()
                            .color(egui::Color32::WHITE),
                    )
                    .fill(egui::Color32::from_rgb(190, 48, 56)),
                )
                .on_hover_text("Stop the wallpaper daemon and exit the application completely")
                .clicked()
            {
                self.quitting = true;
                let tray = self.tray_icon.take();
                let restore = self.restore_icons_on_exit_flag.load(Ordering::Relaxed);
                initiate_full_shutdown(&self.shutdown_flag, tray, restore);
            }
        });
        if let Some(logs) = wallpaper_daemon::logging::logs_dir() {
            ui.small(format!("Logs: {}", logs.display()));
        }

        ui.add_space(6.0);
        ui.separator();
        ui.label("Resource Usage, Memory & Storage Cleanup");
        ui.small(
            "Monitor live RAM & GPU texture footprint, trim memory, and clean orphaned temp files.",
        );
        ui.add_space(4.0);
        card_frame(&self.theme).show(ui, |ui| {
            #[cfg(windows)]
            let ui_ram_bytes = wallpaper_windows::get_current_process_ram_bytes();
            #[cfg(not(windows))]
            let ui_ram_bytes = 0_u64;
            let players_ram_bytes: u64 = snapshot.players.iter().map(|p| p.memory_bytes).sum();

            ui.columns(4, |cols| {
                cols[0].small("Daemon RAM");
                cols[0].strong(format_file_size(snapshot.daemon_ram_bytes));

                cols[1].small("UI RAM");
                cols[1].strong(format_file_size(ui_ram_bytes));

                cols[2].small("Active Players RAM");
                cols[2].strong(format_file_size(players_ram_bytes));

                cols[3].small("Loaded GPU Textures");
                cols[3].strong(format!(
                    "{} ({})",
                    self.textures.len(),
                    format_file_size(self.current_cache_bytes as u64)
                ));
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .button("Trim RAM Now")
                    .on_hover_text("Flush UI GPU textures, clear icon cache, and trim UI + daemon working sets")
                    .clicked()
                {
                    self.textures.clear();
                    self.current_cache_bytes = 0;
                    self.visible_thumbnails.clear();
                    widgets::clear_icon_pack_preview_textures();
                    #[cfg(windows)]
                    {
                        wallpaper_windows::clear_icon_cache();
                        wallpaper_windows::trim_process_working_set();
                    }
                    if snapshot.connected {
                        self.send(Command::TrimMemory, "Trimmed UI & daemon memory…");
                    } else {
                        self.notice = "Trimmed UI memory and texture cache.".into();
                    }
                }
                if ui
                    .button("Clean Temp & Orphaned Files")
                    .on_hover_text(
                        "Safely remove orphaned thumbnails, unused download folders, stale streams, and logs older than 7 days (active library wallpapers are never touched)",
                    )
                    .clicked()
                {
                    if snapshot.connected {
                        self.send(Command::CleanupStorage, "Cleaning unused temp & orphaned files…");
                    } else {
                        self.notice = "Daemon is not connected.".into();
                    }
                }
                ui.small("Tip: Minimizing to Tray also flushes all UI GPU textures automatically.");
            });
        });
        ui.separator();
        ui.label("Performance profile (Fullscreen & Power Saving)");
        ui.horizontal(|ui| {
            for (profile, label) in [
                (PerformanceProfile::Eco, "Eco (Aggressive)"),
                (PerformanceProfile::Balanced, "Balanced (Recommended)"),
                (PerformanceProfile::Performance, "Performance (High Uptime)"),
            ] {
                if ui
                    .selectable_label(snapshot.profile == profile, label)
                    .clicked()
                {
                    self.send(
                        Command::SetProfile { profile },
                        "Performance profile updated…",
                    );
                }
            }
        });

        ui.add_space(6.0);
        ui.separator();
        ui.label("Playback automation");
        ui.small("Choose which situations pause your wallpapers. Changes apply to all monitors immediately.");
        ui.add_space(4.0);

        let mut automation = snapshot.playback_settings;
        ui.horizontal(|ui| {
            ui.label("Fullscreen policy:");
            egui::ComboBox::from_id_salt("fullscreen_pause_mode")
                .selected_text(fullscreen_label(automation.fullscreen_pause))
                .show_ui(ui, |ui| {
                    for mode in FullscreenPauseMode::ALL {
                        if ui
                            .selectable_label(
                                automation.fullscreen_pause == mode,
                                fullscreen_label(mode),
                            )
                            .clicked()
                        {
                            automation.fullscreen_pause = mode;
                        }
                    }
                });
        });
        let mut automation_changed = automation != snapshot.playback_settings;
        automation_changed |= ui
            .checkbox(
                &mut automation.pause_on_lock,
                "Pause when Windows is locked",
            )
            .changed();
        automation_changed |= ui
            .checkbox(
                &mut automation.pause_on_display_off,
                "Pause while the display is off / sleeping",
            )
            .changed();
        automation_changed |= ui
            .checkbox(
                &mut automation.pause_on_suspend,
                "Pause while the system is suspended",
            )
            .changed();
        automation_changed |= ui
            .checkbox(
                &mut automation.pause_on_battery,
                "Pause while running on battery power (Laptop Saver)",
            )
            .changed();
        if automation_changed {
            self.send(
                Command::SetPlaybackSettings(automation),
                "Playback automation updated…",
            );
        }

        ui.add_space(6.0);
        ui.separator();
        ui.label("Performance & Quality Presets");
        ui.add_space(4.0);

        let mut settings_changed = false;
        let mut target_fps = snapshot.target_fps;
        let mut ram_budget = snapshot.ram_budget_mb;
        let mut quality = snapshot.quality;

        ui.horizontal(|ui| {
            ui.label("Framerate Limit (FPS):");
            let current_fps_text = match target_fps {
                Some(15) => "15 FPS (Battery Saver)",
                Some(24) => "24 FPS (Cinematic)",
                Some(30) => "30 FPS (Balanced)",
                Some(45) => "45 FPS (Smooth)",
                Some(60) => "60 FPS (Ultra Smooth)",
                None | Some(0) => "Uncapped (Native)",
                Some(_) => "Custom",
            };
            egui::ComboBox::from_id_salt("fps_combo")
                .selected_text(current_fps_text)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_value(&mut target_fps, None, "Uncapped (Native)")
                        .clicked()
                    {
                        settings_changed = true;
                    }
                    if ui
                        .selectable_value(&mut target_fps, Some(15), "15 FPS (Battery Saver)")
                        .clicked()
                    {
                        settings_changed = true;
                    }
                    if ui
                        .selectable_value(&mut target_fps, Some(24), "24 FPS (Cinematic)")
                        .clicked()
                    {
                        settings_changed = true;
                    }
                    if ui
                        .selectable_value(&mut target_fps, Some(30), "30 FPS (Balanced)")
                        .clicked()
                    {
                        settings_changed = true;
                    }
                    if ui
                        .selectable_value(&mut target_fps, Some(45), "45 FPS (Smooth)")
                        .clicked()
                    {
                        settings_changed = true;
                    }
                    if ui
                        .selectable_value(&mut target_fps, Some(60), "60 FPS (Ultra Smooth)")
                        .clicked()
                    {
                        settings_changed = true;
                    }
                });
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Memory Usage (RAM Limit):");
            let current_ram_text = match ram_budget {
                Some(32) => "32 MB (Low Memory)",
                Some(64) => "64 MB (Balanced)",
                Some(128) => "128 MB (High Performance)",
                Some(256) => "256 MB (Instant Seeking)",
                None | Some(0) => "Default (Auto)",
                Some(_) => "Custom",
            };
            egui::ComboBox::from_id_salt("ram_combo")
                .selected_text(current_ram_text)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_value(&mut ram_budget, None, "Default (Auto)")
                        .clicked()
                    {
                        settings_changed = true;
                    }
                    if ui
                        .selectable_value(&mut ram_budget, Some(32), "32 MB (Low Memory)")
                        .clicked()
                    {
                        settings_changed = true;
                    }
                    if ui
                        .selectable_value(&mut ram_budget, Some(64), "64 MB (Balanced)")
                        .clicked()
                    {
                        settings_changed = true;
                    }
                    if ui
                        .selectable_value(&mut ram_budget, Some(128), "128 MB (High Performance)")
                        .clicked()
                    {
                        settings_changed = true;
                    }
                    if ui
                        .selectable_value(&mut ram_budget, Some(256), "256 MB (Instant Seeking)")
                        .clicked()
                    {
                        settings_changed = true;
                    }
                });
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Video Scaling Quality:");
            let current_q_text = match quality {
                wallpaper_core::VideoQuality::Fast => "Performance (Fast / Low GPU)",
                wallpaper_core::VideoQuality::Balanced => "Balanced (Sharp & Efficient)",
                wallpaper_core::VideoQuality::High => "Maximum Quality (Sharp Lanczos)",
            };
            egui::ComboBox::from_id_salt("quality_combo")
                .selected_text(current_q_text)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_value(
                            &mut quality,
                            wallpaper_core::VideoQuality::Fast,
                            "Performance (Fast / Low GPU)",
                        )
                        .clicked()
                    {
                        settings_changed = true;
                    }
                    if ui
                        .selectable_value(
                            &mut quality,
                            wallpaper_core::VideoQuality::Balanced,
                            "Balanced (Sharp & Efficient)",
                        )
                        .clicked()
                    {
                        settings_changed = true;
                    }
                    if ui
                        .selectable_value(
                            &mut quality,
                            wallpaper_core::VideoQuality::High,
                            "Maximum Quality (Sharp Lanczos)",
                        )
                        .clicked()
                    {
                        settings_changed = true;
                    }
                });
        });

        if settings_changed {
            self.send(
                Command::SetPerformanceSettings {
                    target_fps,
                    ram_budget_mb: ram_budget,
                    quality,
                },
                "Performance settings applied…",
            );
        }

        ui.add_space(6.0);
        ui.separator();
        ui.label("Wallpaper Rotation & Playlists (Auto-Cycle)");
        ui.small("Automatically switch desktop wallpapers on a timed interval.");
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            let prev_enabled = self.auto_cycle_enabled;
            let prev_interval = self.auto_cycle_interval_secs;
            let prev_shuffle = self.auto_cycle_shuffle;
            ui.checkbox(&mut self.auto_cycle_enabled, "Enable auto-cycle rotation");
            if self.auto_cycle_enabled {
                ui.label("· Every:");
                let current_interval_text = match self.auto_cycle_interval_secs {
                    60 => "1 Minute (Demo / Test)",
                    300 => "5 Minutes",
                    900 => "15 Minutes",
                    1800 => "30 Minutes",
                    3600 => "1 Hour",
                    86400 => "24 Hours (Daily)",
                    _ => "Custom",
                };
                egui::ComboBox::from_id_salt("auto_cycle_combo")
                    .selected_text(current_interval_text)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.auto_cycle_interval_secs,
                            60,
                            "1 Minute (Demo / Test)",
                        );
                        ui.selectable_value(&mut self.auto_cycle_interval_secs, 300, "5 Minutes");
                        ui.selectable_value(&mut self.auto_cycle_interval_secs, 900, "15 Minutes");
                        ui.selectable_value(&mut self.auto_cycle_interval_secs, 1800, "30 Minutes");
                        ui.selectable_value(&mut self.auto_cycle_interval_secs, 3600, "1 Hour");
                        ui.selectable_value(
                            &mut self.auto_cycle_interval_secs,
                            86400,
                            "24 Hours (Daily)",
                        );
                    });

                ui.checkbox(&mut self.auto_cycle_shuffle, "Shuffle (Random order)");
            }
            if self.auto_cycle_enabled != prev_enabled
                || self.auto_cycle_interval_secs != prev_interval
                || self.auto_cycle_shuffle != prev_shuffle
            {
                self.rotation_dirty_until = Some(Instant::now() + Duration::from_secs(2));
                self.send(
                    Command::SetAutoCycle {
                        enabled: self.auto_cycle_enabled,
                        interval_secs: self.auto_cycle_interval_secs,
                        shuffle: self.auto_cycle_shuffle,
                    },
                    "Auto-cycle rotation settings saved…",
                );
            }
        });

        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    snapshot.connected,
                    egui::Button::new("⏭ Rotate to Next Wallpaper Now"),
                )
                .on_hover_text("Rotate desktop to another wallpaper from your library")
                .clicked()
            {
                self.cycle_next_wallpaper(snapshot);
            }
            ui.small(format!("(Hotkey: Alt+{})", self.hotkey_next_char));
        });

        ui.add_space(6.0);
        ui.separator();
        ui.label("Audio & Ambient Sound");
        ui.small(
            "Master volume and mute control for wallpapers with audio or ambient soundtracks.",
        );
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            let mut vol = self.master_volume;
            if ui
                .add(egui::Slider::new(&mut vol, 0..=100).text("Master Volume"))
                .changed()
            {
                self.master_volume = vol;
                self.save_prefs();
                self.send(
                    Command::SetVolume {
                        monitor: None,
                        volume: vol,
                    },
                    "Master volume updated…",
                );
            }
            let mut muted = self.master_muted;
            if ui
                .checkbox(
                    &mut muted,
                    format!("Mute all audio (Hotkey: Alt+{})", self.hotkey_mute_char),
                )
                .changed()
            {
                self.master_muted = muted;
                self.save_prefs();
                self.send(
                    Command::SetMute {
                        monitor: None,
                        muted,
                    },
                    if muted {
                        "Muted all audio…"
                    } else {
                        "Unmuted all audio…"
                    },
                );
            }
        });

        ui.add_space(6.0);
        ui.separator();
        ui.label("⌨️ Global Keyboard Hotkeys");
        ui.small("Trigger playback actions system-wide using Alt + Key combinations:");
        ui.add_space(4.0);
        card_frame(&self.theme).show(ui, |ui| {
            ui.horizontal(|ui| {
                let mut hotkeys_changed = false;
                ui.label("Next Wallpaper:");
                ui.label("Alt +");
                let next_resp = ui.add(
                    egui::TextEdit::singleline(&mut self.hotkey_next_char).desired_width(24.0),
                );
                if next_resp.changed() {
                    sanitize_hotkey_input(&mut self.hotkey_next_char);
                    if !self.hotkey_next_char.is_empty() {
                        hotkeys_changed = true;
                    }
                }
                if next_resp.lost_focus() && self.hotkey_next_char.is_empty() {
                    self.hotkey_next_char = "N".into();
                    hotkeys_changed = true;
                }
                ui.add_space(12.0);

                ui.label("Pause / Resume:");
                ui.label("Alt +");
                let pause_resp = ui.add(
                    egui::TextEdit::singleline(&mut self.hotkey_pause_char).desired_width(24.0),
                );
                if pause_resp.changed() {
                    sanitize_hotkey_input(&mut self.hotkey_pause_char);
                    if !self.hotkey_pause_char.is_empty() {
                        hotkeys_changed = true;
                    }
                }
                if pause_resp.lost_focus() && self.hotkey_pause_char.is_empty() {
                    self.hotkey_pause_char = "W".into();
                    hotkeys_changed = true;
                }
                ui.add_space(12.0);

                ui.label("Mute / Unmute:");
                ui.label("Alt +");
                let mute_resp = ui.add(
                    egui::TextEdit::singleline(&mut self.hotkey_mute_char).desired_width(24.0),
                );
                if mute_resp.changed() {
                    sanitize_hotkey_input(&mut self.hotkey_mute_char);
                    if !self.hotkey_mute_char.is_empty() {
                        hotkeys_changed = true;
                    }
                }
                if mute_resp.lost_focus() && self.hotkey_mute_char.is_empty() {
                    self.hotkey_mute_char = "M".into();
                    hotkeys_changed = true;
                }
                ui.add_space(12.0);

                ui.label("Hide Icons:");
                ui.label("Alt +");
                let icons_resp = ui.add(
                    egui::TextEdit::singleline(&mut self.hotkey_icons_char).desired_width(24.0),
                );
                if icons_resp.changed() {
                    sanitize_hotkey_input(&mut self.hotkey_icons_char);
                    if !self.hotkey_icons_char.is_empty() {
                        hotkeys_changed = true;
                    }
                }
                if icons_resp.lost_focus() && self.hotkey_icons_char.is_empty() {
                    self.hotkey_icons_char = "H".into();
                    hotkeys_changed = true;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Reset to Defaults").clicked() {
                        self.hotkey_next_char = "N".into();
                        self.hotkey_pause_char = "W".into();
                        self.hotkey_mute_char = "M".into();
                        self.hotkey_icons_char = "H".into();
                        hotkeys_changed = true;
                    }
                });

                if hotkeys_changed {
                    self.save_prefs();
                    if let Some(ref tray) = self.tray_icon {
                        tray.update_hotkeys(
                            &self.hotkey_next_char,
                            &self.hotkey_pause_char,
                            &self.hotkey_mute_char,
                            &self.hotkey_icons_char,
                        );
                    }
                    self.notice = "Global hotkeys updated & saved.".into();
                }
            });
        });

        ui.add_space(6.0);
        ui.separator();
        ui.label("Windows Startup");
        ui.add_space(4.0);

        let mut autostart = self.autostart_enabled;
        if ui
            .checkbox(
                &mut autostart,
                "Start Rust Wallpaper automatically on Windows startup (--tray)",
            )
            .changed()
        {
            self.autostart_enabled = autostart;
            #[cfg(windows)]
            {
                match wallpaper_windows::set_autostart_with_options(
                    autostart,
                    self.autostart_delay_secs,
                ) {
                    Ok(()) => {
                        self.notice = if autostart {
                            "Startup enabled: Rust Wallpaper will start automatically on Windows boot".into()
                        } else {
                            "Startup disabled: Removed from Windows startup".into()
                        };
                    }
                    Err(e) => {
                        self.notice = format!("Failed to update Windows startup: {e}");
                    }
                }
            }
        }
        ui.horizontal(|ui| {
            ui.label("Startup Delay (0–30s):");
            let delay_changed = ui
                .add(egui::Slider::new(&mut self.autostart_delay_secs, 0..=30).suffix("s"))
                .changed();
            if delay_changed && self.autostart_enabled {
                #[cfg(windows)]
                {
                    let _ = wallpaper_windows::set_autostart_with_options(
                        true,
                        self.autostart_delay_secs,
                    );
                }
            }
        });
        if self.autostart_enabled {
            ui.small(format!(
                "✔ Active: Starts silently in System Tray on boot (delay: {}s).",
                self.autostart_delay_secs
            ));
        } else {
            ui.small("Disabled: Launch manually whenever you want live wallpapers.");
        }

        ui.add_space(6.0);
        ui.separator();
        ui.label("Desktop Icons (Clean Desktop Mode)");
        ui.add_space(4.0);
        let mut icons_hidden = snapshot.desktop_icons_hidden;
        if ui
            .checkbox(
                &mut icons_hidden,
                format!(
                    "Hide Windows Desktop Icons (Alt+{})",
                    self.hotkey_icons_char
                ),
            )
            .changed()
        {
            self.send(
                Command::SetDesktopIconsHidden {
                    hidden: icons_hidden,
                },
                if icons_hidden {
                    "Hiding desktop icons…"
                } else {
                    "Showing desktop icons…"
                },
            );
        }
        let mut auto_hide = snapshot.desktop_icons_auto_hide;
        let mut restore_exit = snapshot.desktop_icons_restore_on_exit;
        let mut policy_changed = false;
        policy_changed |= ui
            .checkbox(
                &mut auto_hide,
                "Auto-hide Desktop Icons when an active wallpaper is playing",
            )
            .changed();
        policy_changed |= ui
            .checkbox(
                &mut restore_exit,
                "Automatically restore Desktop Icons when Rust Wallpaper exits",
            )
            .changed();
        if policy_changed {
            self.send(
                Command::SetDesktopIconsPolicy {
                    auto_hide_when_active: auto_hide,
                    restore_on_exit: restore_exit,
                },
                "Updated desktop icon policy…",
            );
        }

        ui.separator();
        ui.label("About Rust Wallpaper");
        ui.small("High-performance live wallpaper engine for Windows. GPU accelerated video decoding ensures fluid playback with near-zero CPU and battery usage.");
        ui.add_space(4.0);
        ui.small("Browser extension management moved to the 'Extension' page in the sidebar.");
    }
}
