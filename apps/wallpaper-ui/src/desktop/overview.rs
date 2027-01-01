use super::icons::Icon;
use super::ui_kit::Status;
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
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.render_overview_body(ui, snapshot);
            });
    }

    fn render_overview_body(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        let accent = accent_color(&self.theme);

        // --- Page header -------------------------------------------------
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(self.i18n.t("overview.heading"))
                    .size(21.0)
                    .strong()
                    .color(primary_text(&self.theme)),
            );
            ui.label(
                egui::RichText::new(
                    "Everything your desktop wallpaper engine is doing, in one place.",
                )
                .small()
                .color(secondary_text(&self.theme)),
            );
        });
        ui.add_space(10.0);

        let playing = snapshot
            .players
            .iter()
            .filter(|p| matches!(p.state, wallpaper_core::PlaybackState::Playing))
            .count();
        let paused = snapshot.players.iter().filter(|p| p.suspended).count();
        let total_mem_mb: u64 = snapshot
            .players
            .iter()
            .map(|p| p.memory_bytes / (1024 * 1024))
            .sum();

        // --- Contextual banner -------------------------------------------
        // Only shown when there is something the user should act on.
        if !snapshot.connected {
            ui_kit::banner(
                ui,
                Status::Error,
                "Wallpaper daemon is not running",
                "Start it from the system tray, or restart Rust Wallpaper to reconnect automatically.",
                &self.theme,
            );
            ui.add_space(8.0);
        } else if paused > 0 && playing == 0 {
            ui_kit::banner(
                ui,
                Status::Warn,
                "All wallpapers are paused",
                "Resume playback from the buttons below, or check the fullscreen / battery policy in Settings.",
                &self.theme,
            );
            ui.add_space(8.0);
        } else if snapshot.adaptive_active {
            ui_kit::banner(
                ui,
                Status::Warn,
                "Adaptive quality is throttling playback",
                &format!(
                    "{} · {} FPS · {:.0}% render scale",
                    snapshot.adaptive_reason.as_deref().unwrap_or("Throttled"),
                    snapshot.effective_fps_cap.unwrap_or(60),
                    snapshot.effective_render_scale * 100.0
                ),
                &self.theme,
            );
            ui.add_space(8.0);
        }

        // --- Hero card ----------------------------------------------------
        card_frame(&self.theme).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        super::icons::draw_icon(ui, Icon::Layers, 16.0, accent);
                        ui.label(
                            egui::RichText::new("Live wallpaper engine")
                                .size(14.0)
                                .strong()
                                .color(primary_text(&self.theme)),
                        );
                    });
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
                    ui.horizontal_wrapped(|ui| {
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

        // --- Stat tiles ---------------------------------------------------
        let ram_budget = snapshot.total_ram_budget_mb.unwrap_or(0).max(1);
        let ram_fraction = if snapshot.total_ram_budget_mb.is_some() {
            Some((total_mem_mb as f32 / ram_budget as f32).clamp(0.0, 1.0))
        } else {
            None
        };
        ui.columns(4, |columns| {
            let tiles = [
                (
                    "Displays",
                    snapshot.monitors.len().to_string(),
                    "connected",
                    None,
                ),
                (
                    "Playing",
                    playing.to_string(),
                    if paused > 0 {
                        "· paused"
                    } else {
                        "active players"
                    },
                    None,
                ),
                (
                    "Engine RAM",
                    format!("{total_mem_mb} MB"),
                    if snapshot.total_ram_budget_mb.is_some() {
                        "of shared budget"
                    } else {
                        "working set"
                    },
                    ram_fraction,
                ),
                (
                    "Library",
                    snapshot.wallpapers.len().to_string(),
                    "wallpapers",
                    None,
                ),
            ];
            for (column, (title, value, caption, progress)) in columns.iter_mut().zip(tiles) {
                ui_kit::stat_tile(column, title, &value, caption, progress, &self.theme);
            }
        });

        ui.add_space(6.0);

        // --- Policy + shortcuts -------------------------------------------
        ui.columns(2, |columns| {
            card_frame(&self.theme).show(&mut columns[0], |ui| {
                ui.horizontal(|ui| {
                    super::icons::draw_icon(ui, Icon::Speed, 15.0, accent);
                    ui.label(
                        egui::RichText::new("Playback policy")
                            .size(13.5)
                            .strong()
                            .color(primary_text(&self.theme)),
                    );
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Profile");
                    ui_kit::badge(ui, &format!("{:?}", snapshot.profile), &self.theme);
                });
                ui.horizontal(|ui| {
                    ui.label("Fullscreen");
                    ui_kit::badge(
                        ui,
                        fullscreen_text(snapshot.playback_settings.fullscreen_pause),
                        &self.theme,
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("FPS limit");
                    ui_kit::badge(
                        ui,
                        &snapshot
                            .target_fps
                            .map(|fps| format!("{fps} FPS"))
                            .unwrap_or_else(|| "Uncapped".into()),
                        &self.theme,
                    );
                });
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

            // Actionable shortcuts replace the previous static tip list.
            card_frame(&self.theme).show(&mut columns[1], |ui| {
                ui.horizontal(|ui| {
                    super::icons::draw_icon(ui, Icon::Bolt, 15.0, accent);
                    ui.label(
                        egui::RichText::new("Shortcuts & next steps")
                            .size(13.5)
                            .strong()
                            .color(primary_text(&self.theme)),
                    );
                });
                ui.add_space(4.0);
                let mut action: Option<Page> = None;
                if snapshot.wallpapers.is_empty() {
                    ui.label(
                        egui::RichText::new(
                            "Your library is empty — import a video or image to begin.",
                        )
                        .size(11.5)
                        .color(secondary_text(&self.theme)),
                    );
                    ui.add_space(4.0);
                }
                let shortcuts = [
                    (Icon::Grid, "Browse the community gallery", Page::Browse),
                    (Icon::Folder, "Import a local video or image", Page::Library),
                    (Icon::Window, "Design your desktop overlays", Page::Widgets),
                    (
                        Icon::Monitor,
                        "Map wallpapers to each display",
                        Page::Monitors,
                    ),
                    (
                        Icon::Settings,
                        "Tune performance and power policy",
                        Page::Settings,
                    ),
                ];
                for (icon, label, page) in shortcuts {
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 22.0),
                        egui::Sense::click(),
                    );
                    let painter = ui.painter();
                    painter.rect_filled(
                        rect,
                        5.0,
                        if resp.hovered() {
                            egui::Color32::from_rgba_unmultiplied(
                                accent.r(),
                                accent.g(),
                                accent.b(),
                                22,
                            )
                        } else {
                            egui::Color32::TRANSPARENT
                        },
                    );
                    super::icons::paint_icon(
                        painter,
                        egui::Rect::from_min_size(
                            egui::pos2(rect.left() + 2.0, rect.center().y - 6.5),
                            egui::vec2(13.0, 13.0),
                        ),
                        icon,
                        secondary_text(&self.theme),
                    );
                    painter.text(
                        egui::pos2(rect.left() + 22.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        label,
                        egui::FontId::proportional(11.5),
                        primary_text(&self.theme),
                    );
                    if resp.clicked() {
                        action = Some(page);
                    }
                }
                ui.add_space(4.0);
                ui_kit::divider(ui, &self.theme);
                ui.label(
                    egui::RichText::new("Ctrl+1…8  Jump between pages   ·   Ctrl+K  Search")
                        .size(10.5)
                        .color(secondary_text(&self.theme)),
                );
                if let Some(page) = action {
                    self.page = page;
                }
            });
        });

        ui.add_space(6.0);

        // --- Displays -----------------------------------------------------
        card_frame(&self.theme).show(ui, |ui| {
            ui.horizontal(|ui| {
                super::icons::draw_icon(ui, Icon::Monitor, 15.0, accent);
                ui.label(
                    egui::RichText::new("Displays at a glance")
                        .size(13.5)
                        .strong()
                        .color(primary_text(&self.theme)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui_kit::badge(
                        ui,
                        &format!("{} display(s)", snapshot.monitors.len()),
                        &self.theme,
                    );
                });
            });
            ui.add_space(4.0);
            if snapshot.players.is_empty() {
                ui_kit::empty_state(
                    ui,
                    Icon::Monitor,
                    "No active players yet",
                    "Assign a video from the library to a display to get started.",
                    &self.theme,
                );
            } else {
                for player in snapshot.players.iter().take(5) {
                    ui.horizontal(|ui| {
                        let (status_text, status) = if player.suspended {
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
                            (reason, Status::Warn)
                        } else {
                            ("Playing", Status::Ok)
                        };
                        ui_kit::status_dot(ui, status, &self.theme);
                        ui.label(
                            egui::RichText::new(player.monitor.trim_start_matches(r"\\.\"))
                                .size(12.0)
                                .strong()
                                .color(primary_text(&self.theme)),
                        );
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
                        ui_kit::status_pill(ui, status, status_text, &self.theme);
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
            }
        });

        ui.add_space(6.0);

        // --- Power diagnostics --------------------------------------------
        card_frame(&self.theme).show(ui, |ui| {
            ui.horizontal(|ui| {
                super::icons::draw_icon(ui, Icon::Power, 15.0, accent);
                ui.label(
                    egui::RichText::new("Engine & Power Diagnostics")
                        .size(13.5)
                        .strong()
                        .color(primary_text(&self.theme)),
                );
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if let Some((on_battery, percent)) = wallpaper_windows::query_power_status() {
                    let (status, badge_text) = if on_battery {
                        (
                            Status::Warn,
                            format!("On Battery ({percent}%) · Battery Saver Active"),
                        )
                    } else {
                        (
                            Status::Ok,
                            format!("AC Power ({percent}%) · Full GPU Acceleration"),
                        )
                    };
                    ui_kit::status_dot(ui, status, &self.theme);
                    ui.small(badge_text);
                } else {
                    ui_kit::status_dot(ui, Status::Ok, &self.theme);
                    ui.small("Desktop AC Power · Unthrottled");
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui_kit::badge(
                        ui,
                        &format!("Total Working Set RAM: {total_mem_mb} MB"),
                        &self.theme,
                    );
                });
            });
        });
    }
}
