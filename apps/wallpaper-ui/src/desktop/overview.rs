use super::*;

fn fullscreen_text(mode: FullscreenPauseMode) -> &'static str {
    match mode {
        FullscreenPauseMode::Never => "Never",
        FullscreenPauseMode::ExclusiveOnly => "Exclusive fullscreen",
        FullscreenPauseMode::Fullscreen => "Borderless + exclusive",
        FullscreenPauseMode::MaximizedAndFullscreen => "Maximized + fullscreen",
    }
}

impl DesktopApp {
    pub(super) fn render_overview(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.heading("Overview");
        ui.label(
            egui::RichText::new("Everything your desktop wallpaper engine is doing, in one place.")
                .small()
                .color(secondary_text(&self.theme)),
        );
        ui.add_space(10.0);

        let playing = snapshot
            .players
            .iter()
            .filter(|p| matches!(p.state, wallpaper_core::PlaybackState::Playing))
            .count();
        let paused = snapshot.players.iter().filter(|p| p.suspended).count();
        let accent = accent_color(&self.theme);

        card_frame(&self.theme).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.strong("Live wallpaper engine");
                    ui.label(if snapshot.connected {
                        format!(
                            "Running smoothly across {} display{}.",
                            snapshot.monitors.len(),
                            if snapshot.monitors.len() == 1 {
                                ""
                            } else {
                                "s"
                            }
                        )
                    } else {
                        "Waiting for the local daemon to connect…".to_string()
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Open library").clicked() {
                            self.page = Page::Library;
                        }
                        if ui.button("Desktop widgets").clicked() {
                            self.page = Page::Widgets;
                        }
                        if ui.button("Customize").clicked() {
                            self.page = Page::Appearance;
                        }
                        if ui
                            .add_enabled(snapshot.connected, egui::Button::new("Next Wallpaper"))
                            .on_hover_text("Rotate desktop to another wallpaper from your library")
                            .clicked()
                        {
                            self.cycle_next_wallpaper(snapshot);
                        }
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.colored_label(
                        accent,
                        egui::RichText::new(format!("{playing}"))
                            .size(34.0)
                            .strong(),
                    );
                    ui.small("playing now");
                });
            });
        });

        ui.add_space(6.0);
        let total_mem_mb: u64 = snapshot
            .players
            .iter()
            .map(|p| p.memory_bytes / (1024 * 1024))
            .sum();
        let stat_items = [
            ("Displays", snapshot.monitors.len().to_string(), "connected"),
            ("Playing", playing.to_string(), "active players"),
            (
                "Engine RAM (Meas.)",
                format!("{total_mem_mb} MB"),
                if snapshot.total_ram_budget_mb.is_some() {
                    "of shared budget"
                } else {
                    "working set"
                },
            ),
            (
                "Library",
                snapshot.wallpapers.len().to_string(),
                "wallpapers",
            ),
        ];
        ui.columns(4, |columns| {
            for (index, column) in columns.iter_mut().enumerate() {
                let (title, value, hint) = &stat_items[index];
                card_frame(&self.theme).show(column, |ui| {
                    ui.small(*title);
                    ui.colored_label(
                        accent,
                        egui::RichText::new(value.as_str()).size(20.0).strong(),
                    );
                    ui.small(*hint);
                });
            }
        });

        ui.add_space(6.0);
        let policy_frame = card_frame(&self.theme);
        let tips_frame = card_frame(&self.theme);
        ui.columns(2, |columns| {
            policy_frame.show(&mut columns[0], |ui| {
                ui.strong("Playback policy");
                ui.add_space(4.0);
                ui.label(format!("Profile: {:?}", snapshot.profile));
                if snapshot.adaptive_active {
                    ui.colored_label(
                        warning_color(&self.theme),
                        format!(
                            "Adaptive: {} ({} FPS · {:.0}% scale)",
                            snapshot.adaptive_reason.as_deref().unwrap_or("Throttled"),
                            snapshot.effective_fps_cap.unwrap_or(60),
                            snapshot.effective_render_scale * 100.0
                        ),
                    );
                }
                ui.label(format!(
                    "Fullscreen: {}",
                    fullscreen_text(snapshot.playback_settings.fullscreen_pause)
                ));
                ui.label(format!(
                    "FPS limit: {}",
                    snapshot
                        .target_fps
                        .map(|fps| format!("{fps} FPS"))
                        .unwrap_or_else(|| "Uncapped".into())
                ));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Pause all").clicked() {
                        self.send(Command::Pause { monitor: None }, "All wallpapers paused…");
                    }
                    if ui.button("Resume all").clicked() {
                        self.send(Command::Resume { monitor: None }, "All wallpapers resumed…");
                    }
                    if ui.small_button("Tune…").clicked() {
                        self.page = Page::Settings;
                    }
                });
            });

            tips_frame.show(&mut columns[1], |ui| {
                ui.strong("Quick tips");
                ui.add_space(4.0);
                ui.small("• Closing the window keeps the engine in the tray.");
                ui.small("• Double-click a library card to assign it to the selected display.");
                ui.small("• Use Appearance to recolor the whole panel instantly.");
                ui.small("• Set fullscreen policy to avoid pausing in borderless games.");
            });
        });

        ui.add_space(6.0);
        card_frame(&self.theme).show(ui, |ui| {
            ui.strong("Displays at a glance");
            ui.add_space(4.0);
            if snapshot.players.is_empty() {
                ui.small("No active players yet. Assign a video from the library to get started.");
            }
            let _ = paused;
            for player in snapshot.players.iter().take(5) {
                ui.horizontal(|ui| {
                    let dot = if player.suspended {
                        warning_color(&self.theme)
                    } else {
                        success_color(&self.theme)
                    };
                    let (dot_rect, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 3.5, dot);
                    ui.label(player.monitor.trim_start_matches(r"\\.\"));
                    if let Some(src) = player.source.as_deref() {
                        let target_path = std::path::Path::new(src);
                        if let Some(wp) = snapshot.wallpapers.iter().find(|w| {
                            w.source().eq_ignore_ascii_case(src)
                                || std::path::Path::new(w.source()) == target_path
                        }) {
                            ui.small(compact_wallpaper_title(wp.title(), 26))
                                .on_hover_text(wp.title());
                        }
                    }
                    let (status_text, status_color) = if player.suspended {
                        let reason = if player
                            .suspension_reasons
                            .iter()
                            .any(|r| r.contains("Fullscreen") || r.contains("Game"))
                        {
                            "Paused (Fullscreen app)"
                        } else if player
                            .suspension_reasons
                            .iter()
                            .any(|r| r.contains("Battery"))
                        {
                            "Paused (Battery saver)"
                        } else if player.suspension_reasons.iter().any(|r| r.contains("Lock")) {
                            "Paused (Locked)"
                        } else {
                            "Paused"
                        };
                        (reason, warning_color(&self.theme))
                    } else {
                        ("Playing", success_color(&self.theme))
                    };
                    ui.colored_label(status_color, status_text);
                    let mem_mb = player.memory_bytes / (1024 * 1024);
                    let renderer = if !player.renderer.is_empty() {
                        &player.renderer
                    } else if !player.active_decoder.is_empty() {
                        &player.active_decoder
                    } else {
                        "auto"
                    };
                    ui.small(format!("· {mem_mb} MB · {renderer}"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Manage").clicked() {
                            self.selected_monitor = Some(player.monitor.clone());
                            self.page = Page::Monitors;
                        }
                    });
                });
            }
        });

        ui.add_space(6.0);
        card_frame(&self.theme).show(ui, |ui| {
            ui.horizontal(|ui| {
                super::icons::draw_icon(ui, super::icons::Icon::Bolt, 14.0, accent);
                ui.strong("Engine & Power Diagnostics");
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if let Some((on_battery, percent)) = wallpaper_windows::query_power_status() {
                    let (badge_color, badge_text) = if on_battery {
                        (
                            warning_color(&self.theme),
                            format!("On Battery ({percent}%) · Battery Saver Active"),
                        )
                    } else {
                        (
                            success_color(&self.theme),
                            format!("AC Power ({percent}%) · Full GPU Acceleration"),
                        )
                    };
                    let (dot_rect, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter()
                        .circle_filled(dot_rect.center(), 3.5, badge_color);
                    ui.small(badge_text);
                } else {
                    let (dot_rect, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter().circle_filled(
                        dot_rect.center(),
                        3.5,
                        success_color(&self.theme),
                    );
                    ui.small("Desktop AC Power · Unthrottled");
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.small(format!("Total Working Set RAM: {total_mem_mb} MB"));
                });
            });
        });
    }
}
