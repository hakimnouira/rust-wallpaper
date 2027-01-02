use super::*;

impl DesktopApp {
    pub(super) fn render_monitors(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.heading(self.i18n.t("monitors.heading"));
        ui.label(
            egui::RichText::new(self.i18n.t("monitors.subtitle"))
                .small()
                .color(secondary_text(&self.theme)),
        );
        ui.add_space(10.0);
        if snapshot.monitors.is_empty() {
            ui.label("No monitors reported yet.");
            return;
        }

        card_frame(&self.theme).show(ui, |ui| {
            ui.strong(self.i18n.t("monitors.display_layout"));
            ui.small("Click a screen to make it the assignment target.");
            let min_x = snapshot.monitors.iter().map(|m| m.x).min().unwrap_or(0);
            let min_y = snapshot.monitors.iter().map(|m| m.y).min().unwrap_or(0);
            let max_x = snapshot
                .monitors
                .iter()
                .map(|m| m.x.saturating_add(m.width as i32))
                .max()
                .unwrap_or(1);
            let max_y = snapshot
                .monitors
                .iter()
                .map(|m| m.y.saturating_add(m.height as i32))
                .max()
                .unwrap_or(1);
            let desktop_width = (max_x - min_x).max(1) as f32;
            let desktop_height = (max_y - min_y).max(1) as f32;
            let (layout_response, painter) = ui.allocate_painter(
                egui::vec2(ui.available_width(), 190.0),
                egui::Sense::click(),
            );
            let bounds = layout_response.rect.shrink(12.0);
            let scale =
                ((bounds.width() / desktop_width).min(bounds.height() / desktop_height)).max(0.01);
            let rendered_size = egui::vec2(desktop_width * scale, desktop_height * scale);
            let origin = bounds.center() - rendered_size * 0.5;
            let pointer = layout_response.interact_pointer_pos();
            for monitor in &snapshot.monitors {
                let position = egui::pos2(
                    origin.x + (monitor.x - min_x) as f32 * scale,
                    origin.y + (monitor.y - min_y) as f32 * scale,
                );
                let size = egui::vec2(
                    (monitor.width as f32 * scale).max(28.0),
                    (monitor.height as f32 * scale).max(24.0),
                );
                let monitor_rect = egui::Rect::from_min_size(position, size);
                let selected =
                    self.selected_monitor.as_deref() == Some(monitor.device_name.as_str());
                let fill = monitor_fill(&self.theme, selected, monitor.is_primary);
                painter.rect_filled(monitor_rect, 8.0, fill);
                painter.rect_stroke(
                    monitor_rect,
                    8.0,
                    egui::Stroke::new(1.0_f32, soft_accent(&self.theme)),
                );
                let text_color = primary_text(&self.theme);
                let label_text = format!(
                    "{}\n{}x{}",
                    monitor.device_name.trim_start_matches(r"\\.\"),
                    monitor.width,
                    monitor.height
                );
                painter.text(
                    monitor_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    label_text,
                    egui::FontId::proportional(12.0),
                    text_color,
                );
                if layout_response.clicked()
                    && pointer.is_some_and(|position| monitor_rect.contains(position))
                {
                    self.selected_monitor = Some(monitor.device_name.clone());
                }
            }
        });

        ui.add_space(8.0);
        for (mon_idx, monitor) in snapshot.monitors.iter().enumerate() {
            let device = monitor.device_name.clone();
            let clean_dev = monitor.device_name.trim_start_matches(r"\\.\");
            let status = snapshot
                .players
                .iter()
                .find(|player| player.monitor == device);
            let playing_wp = status.and_then(|p| {
                p.source.as_deref().and_then(|src| {
                    let target_path = std::path::Path::new(src);
                    snapshot.wallpapers.iter().find(|w| {
                        w.source().eq_ignore_ascii_case(src)
                            || std::path::Path::new(w.source()) == target_path
                    })
                })
            });
            let active_thumb = playing_wp
                .and_then(|w| w.metadata.thumbnail_path.as_ref())
                .map(std::path::PathBuf::from);
            let active_tex = active_thumb
                .as_deref()
                .and_then(|p| self.get_or_load_texture(p));

            card_frame(&self.theme).show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Mini 16:9 preview of the wallpaper currently playing on this display
                    let thumb_size = egui::vec2(88.0, 50.0);
                    let (thumb_rect, _) = ui.allocate_exact_size(thumb_size, egui::Sense::hover());
                    if let Some(tex_id) = active_tex {
                        ui.painter().image(
                            tex_id,
                            thumb_rect,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    } else {
                        ui.painter().rect_filled(
                            thumb_rect,
                            egui::Rounding::same(6.0),
                            if self.theme.colors().2 {
                                egui::Color32::from_rgb(12, 14, 20)
                            } else {
                                egui::Color32::from_rgb(214, 222, 234)
                            },
                        );
                    }
                    ui.painter().rect_stroke(
                        thumb_rect,
                        egui::Rounding::same(6.0),
                        egui::Stroke::new(1.0_f32, chip_stroke(&self.theme, false)),
                    );
                    ui.add_space(8.0);

                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            super::icons::draw_icon(
                                ui,
                                super::icons::Icon::Monitor,
                                15.0,
                                accent_color(&self.theme),
                            );
                            ui.strong(format!("Monitor {} · {clean_dev}", mon_idx + 1));
                            if monitor.is_primary {
                                ui.colored_label(accent_color(&self.theme), "Primary");
                            }
                            ui.small(format!("({} × {})", monitor.width, monitor.height));
                        });
                        if let Some(wp) = playing_wp {
                            ui.label(
                                egui::RichText::new(compact_wallpaper_title(wp.title(), 32))
                                    .strong()
                                    .size(13.0),
                            )
                            .on_hover_text(wp.title());
                        } else {
                            ui.small("No wallpaper assigned");
                        }

                        if let Some(player) = status {
                            let mem_mb = player.memory_bytes / (1024 * 1024);
                            let renderer = if !player.renderer.is_empty() {
                                player.renderer.as_str()
                            } else if !player.active_decoder.is_empty() {
                                player.active_decoder.as_str()
                            } else {
                                "auto"
                            };
                            ui.horizontal(|ui| {
                                if player.suspended {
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
                                    } else {
                                        "Paused"
                                    };
                                    ui.colored_label(
                                        warning_color(&self.theme),
                                        format!("{reason} · {renderer} · {mem_mb} MB"),
                                    );
                                } else {
                                    ui.colored_label(
                                        success_color(&self.theme),
                                        format!("Playing · {renderer} · {mem_mb} MB"),
                                    );
                                }
                            });
                        } else {
                            ui.colored_label(
                                secondary_text(&self.theme),
                                "Idle (No wallpaper playing)",
                            );
                        }
                        if !snapshot.wallpapers.is_empty() {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.small("Wallpaper:");
                                let selected_label = playing_wp
                                    .map(|w| compact_wallpaper_title(w.title(), 28))
                                    .unwrap_or_else(|| "Choose wallpaper…".to_string());
                                egui::ComboBox::from_id_salt(("mon_wp_picker", &device))
                                    .selected_text(selected_label)
                                    .width(230.0)
                                    .show_ui(ui, |ui| {
                                        for wp in &snapshot.wallpapers {
                                            let is_active =
                                                playing_wp.is_some_and(|aw| aw.id == wp.id);
                                            let res_tag = wp
                                                .metadata
                                                .resolution_category
                                                .as_deref()
                                                .unwrap_or("Media");
                                            let item_lbl = format!(
                                                "{} ({res_tag})",
                                                compact_wallpaper_title(wp.title(), 28)
                                            );
                                            if ui
                                                .selectable_label(is_active, item_lbl)
                                                .on_hover_text(wp.title())
                                                .clicked()
                                            {
                                                self.send(
                                                    Command::ApplyWallpaper {
                                                        wallpaper_id: wp.id,
                                                        monitor: Some(device.clone()),
                                                    },
                                                    &format!(
                                                        "Applying to Monitor {}…",
                                                        mon_idx + 1
                                                    ),
                                                );
                                            }
                                        }
                                    });
                                if ui.small_button("Browse Library…").clicked() {
                                    self.selected_monitor = Some(device.clone());
                                    self.page = Page::Library;
                                }
                            });
                        }
                        ui.horizontal(|ui| {
                            let mut volume = self.volumes.get(&device).copied().unwrap_or(100);
                            if ui
                                .add(egui::Slider::new(&mut volume, 0..=100).text("Volume"))
                                .changed()
                            {
                                self.volumes.insert(device.clone(), volume);
                                self.send(
                                    Command::SetVolume {
                                        monitor: Some(device.clone()),
                                        volume,
                                    },
                                    "Volume updated…",
                                );
                            }
                            if ui.button("Mute").clicked() {
                                self.send(
                                    Command::SetMute {
                                        monitor: Some(device.clone()),
                                        muted: true,
                                    },
                                    "Mute enabled…",
                                );
                            }
                            if ui.button("Unmute").clicked() {
                                self.send(
                                    Command::SetMute {
                                        monitor: Some(device.clone()),
                                        muted: false,
                                    },
                                    "Mute disabled…",
                                );
                            }
                        });
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(snapshot.connected, egui::Button::new("Resume"))
                            .clicked()
                        {
                            self.send(
                                Command::Resume {
                                    monitor: Some(device.clone()),
                                },
                                "Resume requested…",
                            );
                        }
                        if ui
                            .add_enabled(snapshot.connected, egui::Button::new("Pause"))
                            .clicked()
                        {
                            self.send(
                                Command::Pause {
                                    monitor: Some(device.clone()),
                                },
                                "Pause requested…",
                            );
                        }
                        if ui
                            .selectable_label(
                                self.selected_monitor.as_deref() == Some(device.as_str()),
                                "Target",
                            )
                            .clicked()
                        {
                            self.selected_monitor = Some(device.clone());
                        }
                        if ui.button("Default").clicked() {
                            self.send(
                                Command::UnassignWallpaper {
                                    monitor: device.clone(),
                                },
                                "Restoring default assignment…",
                            );
                        }
                    });
                });
            });
            ui.add_space(6.0);
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    snapshot.connected,
                    egui::Button::new(self.i18n.t("monitors.pause_all")),
                )
                .clicked()
            {
                self.send(Command::Pause { monitor: None }, "Pause all requested…");
            }
            if ui
                .add_enabled(
                    snapshot.connected,
                    egui::Button::new(self.i18n.t("monitors.resume_all")),
                )
                .clicked()
            {
                self.send(Command::Resume { monitor: None }, "Resume all requested…");
            }
            if snapshot.monitors.len() > 1 {
                let is_span = self.selected_monitor.as_deref() == Some(r"\\.\SPAN");
                if ui
                    .selectable_label(is_span, self.i18n.t("monitors.span"))
                    .clicked()
                {
                    self.selected_monitor = Some(r"\\.\SPAN".to_string());
                }
            }
        });

        ui.add_space(12.0);
        card_frame(&self.theme).show(ui, |ui| {
            ui.strong(self.i18n.t("monitors.layout_profiles"));
            ui.small("Save display assignments and auto-restore them when you dock, undock, or reconnect displays.");
            if !snapshot.active_topology_signature.is_empty() {
                ui.small(format!(
                    "Current topology: {}",
                    snapshot.active_topology_signature
                ));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Profile name:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_layout_profile_name)
                        .desired_width(160.0),
                );
                ui.checkbox(&mut self.new_layout_profile_auto, "Auto-apply on match");
                if ui
                    .add_enabled(
                        snapshot.connected,
                        egui::Button::new(self.i18n.t("monitors.save_layout")),
                    )
                    .clicked()
                {
                    let name = self.new_layout_profile_name.trim().to_string();
                    if !name.is_empty() {
                        self.send(
                            Command::SaveLayoutProfile {
                                name,
                                auto_apply: self.new_layout_profile_auto,
                            },
                            "Saved monitor layout profile.",
                        );
                    }
                }
            });
            ui.add_space(6.0);
            if snapshot.layout_profiles.is_empty() {
                ui.small("No saved layout profiles yet.");
            } else {
                for profile in &snapshot.layout_profiles {
                    ui.horizontal(|ui| {
                        let matches_now =
                            profile.topology_signature == snapshot.active_topology_signature;
                        let badge = if matches_now { " [Active]" } else { "" };
                        ui.strong(format!("{}{badge}", profile.name));
                        ui.small(format!(
                            "({} displays{})",
                            profile.monitor_assignments.len(),
                            if profile.auto_apply { ", auto" } else { "" }
                        ));
                        if ui.small_button("Apply").clicked() {
                            self.send(
                                Command::ApplyLayoutProfile {
                                    id: profile.id.clone(),
                                },
                                &format!("Applying layout '{}'…", profile.name),
                            );
                        }
                        if ui.small_button("Delete").clicked() {
                            self.send(
                                Command::DeleteLayoutProfile {
                                    id: profile.id.clone(),
                                },
                                &format!("Deleted layout '{}'.", profile.name),
                            );
                        }
                    });
                }
            }
        });
    }
}
