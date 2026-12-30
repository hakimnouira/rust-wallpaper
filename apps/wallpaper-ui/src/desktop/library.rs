use super::*;

fn scene_settings_cache() -> &'static std::sync::Mutex<
    std::collections::HashMap<WallpaperId, wallpaper_core::SceneUserSettings>,
> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<WallpaperId, wallpaper_core::SceneUserSettings>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn wallpaper_playing_monitors<'a>(snapshot: &'a Snapshot, source: &str) -> Vec<&'a str> {
    let target_path = std::path::Path::new(source);
    snapshot
        .players
        .iter()
        .filter(|player| {
            player.source.as_deref().is_some_and(|src| {
                src.eq_ignore_ascii_case(source) || std::path::Path::new(src) == target_path
            })
        })
        .map(|p| p.monitor.as_str())
        .collect()
}

impl DesktopApp {
    fn render_active_displays_strip(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        if snapshot.monitors.is_empty() {
            return;
        }
        let dark = self.theme.dark_mode;
        let accent = accent_color(&self.theme);

        ui.label(
            egui::RichText::new("Active Displays")
                .size(13.0)
                .strong()
                .color(primary_text(&self.theme)),
        );
        ui.add_space(4.0);

        let cols = snapshot.monitors.len().clamp(1, 3);
        struct DisplayStripItem {
            device_name: String,
            width: u32,
            height: u32,
            title: String,
            thumb_path: Option<std::path::PathBuf>,
            player_suspended: Option<bool>,
            renderer: String,
            mem_mb: u64,
        }
        let strip_items: Vec<DisplayStripItem> = snapshot
            .monitors
            .iter()
            .take(cols)
            .map(|mon| {
                let player = snapshot
                    .players
                    .iter()
                    .find(|p| p.monitor == mon.device_name);
                let playing_wp = player.and_then(|p| {
                    p.source.as_deref().and_then(|src| {
                        let target_path = std::path::Path::new(src);
                        snapshot.wallpapers.iter().find(|w| {
                            w.source().eq_ignore_ascii_case(src)
                                || std::path::Path::new(w.source()) == target_path
                        })
                    })
                });
                let renderer = player
                    .map(|p| {
                        if !p.renderer.is_empty() {
                            p.renderer.clone()
                        } else if !p.active_decoder.is_empty() {
                            p.active_decoder.clone()
                        } else {
                            "auto".to_string()
                        }
                    })
                    .unwrap_or_default();
                DisplayStripItem {
                    device_name: mon.device_name.clone(),
                    width: mon.width,
                    height: mon.height,
                    title: playing_wp
                        .map(|w| w.title().to_string())
                        .unwrap_or_else(|| "No wallpaper assigned".to_string()),
                    thumb_path: playing_wp
                        .and_then(|w| w.metadata.thumbnail_path.as_ref())
                        .map(std::path::PathBuf::from),
                    player_suspended: player.map(|p| p.suspended),
                    renderer,
                    mem_mb: player.map(|p| p.memory_bytes / (1024 * 1024)).unwrap_or(0),
                }
            })
            .collect();

        ui.columns(cols, |columns| {
            for (idx, item) in strip_items.iter().enumerate() {
                let col_ui = &mut columns[idx];
                let is_targeted = self.selected_monitor.as_deref() == Some(&item.device_name);
                let tex_id = item
                    .thumb_path
                    .as_deref()
                    .and_then(|p| self.get_or_load_texture(p));

                let mut pause_req: Option<(String, bool)> = None;
                let mut mute_req: Option<(String, bool)> = None;
                let mut select_mon_req: Option<String> = None;

                let frame_resp = egui::Frame::none()
                    .fill(if dark {
                        egui::Color32::from_rgb(18, 20, 28)
                    } else {
                        egui::Color32::from_rgb(236, 241, 247)
                    })
                    .stroke(egui::Stroke::new(
                        if is_targeted { 1.5_f32 } else { 1.0_f32 },
                        if is_targeted {
                            accent
                        } else if dark {
                            egui::Color32::from_rgb(29, 33, 45)
                        } else {
                            egui::Color32::from_rgb(186, 198, 214)
                        },
                    ))
                    .rounding(egui::Rounding::same(10.0))
                    .inner_margin(egui::Margin::symmetric(12.0, 10.0))
                    .show(col_ui, |ui| {
                        ui.horizontal(|ui| {
                            // Mini 16:9 thumbnail
                            let thumb_size = egui::vec2(76.0, 44.0);
                            let (thumb_rect, _) =
                                ui.allocate_exact_size(thumb_size, egui::Sense::hover());
                            if let Some(id) = tex_id {
                                ui.painter().image(
                                    id,
                                    thumb_rect,
                                    egui::Rect::from_min_max(
                                        egui::pos2(0.0, 0.0),
                                        egui::pos2(1.0, 1.0),
                                    ),
                                    egui::Color32::WHITE,
                                );
                            } else {
                                ui.painter().rect_filled(
                                    thumb_rect,
                                    egui::Rounding::same(6.0),
                                    if dark {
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

                            ui.add_space(6.0);

                            // Display info + playing title
                            ui.vertical(|ui| {
                                let clean_name = item.device_name.trim_start_matches(r"\\.\");
                                let meta_line = if item.player_suspended.is_some() {
                                    format!(
                                        "{clean_name} · {}x{} · {} · {} MB",
                                        item.width, item.height, item.renderer, item.mem_mb
                                    )
                                } else {
                                    format!("{clean_name} · {}x{}", item.width, item.height)
                                };
                                ui.label(
                                    egui::RichText::new(meta_line)
                                        .size(11.0)
                                        .color(secondary_text(&self.theme)),
                                );

                                let (dot_col, state_label) = match item.player_suspended {
                                    Some(false) => (success_color(&self.theme), "Playing"),
                                    Some(true) => (warning_color(&self.theme), "Paused"),
                                    None => (secondary_text(&self.theme), "Idle"),
                                };
                                ui.horizontal(|ui| {
                                    let short_title = compact_wallpaper_title(&item.title, 22);
                                    ui.label(egui::RichText::new(&short_title).size(13.0).strong())
                                        .on_hover_text(&item.title);
                                    ui.colored_label(
                                        dot_col,
                                        egui::RichText::new(format!("· {state_label}")).size(11.5),
                                    );
                                });
                            });

                            // Inline Pause/Resume & Mute controls on the right
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if let Some(suspended) = item.player_suspended {
                                        let mute_lbl =
                                            if self.master_muted { "Unmute" } else { "Mute" };
                                        if ui
                                            .small_button(mute_lbl)
                                            .on_hover_text("Toggle audio for this display")
                                            .clicked()
                                        {
                                            mute_req = Some((
                                                item.device_name.clone(),
                                                !self.master_muted,
                                            ));
                                        }
                                        let pause_lbl = if suspended { "Play" } else { "Pause" };
                                        if ui
                                            .small_button(pause_lbl)
                                            .on_hover_text("Pause or resume playback")
                                            .clicked()
                                        {
                                            pause_req =
                                                Some((item.device_name.clone(), !suspended));
                                        }
                                    }
                                },
                            );
                        });
                    });

                let body_resp = col_ui.interact(
                    frame_resp.response.rect,
                    col_ui.id().with(("active_disp_card", &item.device_name)),
                    egui::Sense::click(),
                );
                if body_resp.clicked() && pause_req.is_none() && mute_req.is_none() {
                    select_mon_req = Some(item.device_name.clone());
                }

                if let Some((m, should_pause)) = pause_req {
                    if should_pause {
                        self.send(Command::Pause { monitor: Some(m) }, "Paused display…");
                    } else {
                        self.send(Command::Resume { monitor: Some(m) }, "Resumed display…");
                    }
                }
                if let Some((m, muted)) = mute_req {
                    self.master_muted = muted;
                    self.send(
                        Command::SetMute {
                            monitor: Some(m),
                            muted,
                        },
                        if muted {
                            "Muted display audio…"
                        } else {
                            "Unmuted display audio…"
                        },
                    );
                }
                if let Some(m) = select_mon_req {
                    if self.selected_monitor.as_deref() == Some(m.as_str()) {
                        self.selected_monitor = None;
                    } else {
                        self.selected_monitor = Some(m);
                    }
                }
            }
        });
        ui.add_space(10.0);
    }

    pub(super) fn render_library(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        if let Some(preview) = snapshot.pending_import_preview.clone() {
            let mut close_modal = false;
            egui::Window::new("Import Preview")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ui.ctx(), |ui| {
                    ui.set_min_width(380.0);
                    ui.strong(&preview.title);
                    ui.small(&preview.path);
                    ui.add_space(6.0);
                    egui::Grid::new("import_preview_grid")
                        .num_columns(2)
                        .spacing([12.0, 4.0])
                        .show(ui, |ui| {
                            ui.small("Detected Type:");
                            ui.label(format!("{:?}", preview.detected_kind));
                            ui.end_row();
                            ui.small("Source Size:");
                            ui.label(format_file_size(preview.file_size_bytes));
                            ui.end_row();
                            ui.small("Estimated Disk Use:");
                            ui.label(format_file_size(preview.estimated_disk_bytes));
                            ui.end_row();
                            if preview.entry_count > 1 {
                                ui.small("Archive Entries:");
                                ui.label(format!("{}", preview.entry_count));
                                ui.end_row();
                            }
                        });
                    if !preview.warnings.is_empty() {
                        ui.add_space(6.0);
                        for w in &preview.warnings {
                            ui.colored_label(warning_color(&self.theme), format!("⚠ {w}"));
                        }
                    }
                    if let Some(ref dup_title) = preview.duplicate_title {
                        ui.add_space(6.0);
                        ui.colored_label(
                            warning_color(&self.theme),
                            format!("Duplicate detected: already in library as \"{dup_title}\"."),
                        );
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Skip / Cancel").clicked() {
                            close_modal = true;
                        }
                        if preview.duplicate_wallpaper_id.is_some() {
                            if ui.button("Replace Existing").clicked() {
                                self.pending_apply_source = Some(preview.path.clone());
                                self.send(
                                    Command::ImportWallpaper {
                                        path: preview.path.clone(),
                                        title: Some(preview.title.clone()),
                                        replace_existing: true,
                                    },
                                    "Replacing existing wallpaper…",
                                );
                                close_modal = true;
                            }
                            if ui.button("Import as Copy").clicked() {
                                self.pending_apply_source = Some(preview.path.clone());
                                self.send(
                                    Command::ImportWallpaper {
                                        path: preview.path.clone(),
                                        title: Some(preview.title.clone()),
                                        replace_existing: false,
                                    },
                                    "Importing wallpaper copy…",
                                );
                                close_modal = true;
                            }
                        } else if ui.button("Import & Apply").clicked() {
                            self.pending_apply_source = Some(preview.path.clone());
                            self.send(
                                Command::ImportWallpaper {
                                    path: preview.path.clone(),
                                    title: Some(preview.title.clone()),
                                    replace_existing: false,
                                },
                                "Importing and applying wallpaper…",
                            );
                            close_modal = true;
                        }
                    });
                });
            if close_modal {
                if let Ok(mut state) = self.snapshot.lock() {
                    let mut next = (**state).clone();
                    next.pending_import_preview = None;
                    *state = Arc::new(next);
                }
            }
        }

        if self.library_subtab == LibrarySubtab::Wallpapers {
            self.render_active_displays_strip(ui, snapshot);
            if snapshot.monitors.len() > 1 {
                ui.horizontal_wrapped(|ui| {
                    ui.small("Assign Target:");
                    if ui
                        .selectable_label(self.selected_monitor.is_none(), "All Displays")
                        .clicked()
                    {
                        self.selected_monitor = None;
                    }
                    for (idx, mon) in snapshot.monitors.iter().enumerate() {
                        let clean = mon.device_name.trim_start_matches(r"\\.\");
                        let label = if mon.is_primary {
                            format!("Monitor {} ({clean} · Primary)", idx + 1)
                        } else {
                            format!("Monitor {} ({clean})", idx + 1)
                        };
                        let active =
                            self.selected_monitor.as_deref() == Some(mon.device_name.as_str());
                        if ui.selectable_label(active, label).clicked() {
                            self.selected_monitor = Some(mon.device_name.clone());
                        }
                    }
                    let is_span = self.selected_monitor.as_deref() == Some(r"\\.\SPAN");
                    if ui.selectable_label(is_span, "Panoramic Span").clicked() {
                        self.selected_monitor = Some(r"\\.\SPAN".to_string());
                    }
                });
                ui.add_space(4.0);
            }
        }

        // Sleek Subtab & Filter Strip
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(
                    self.library_subtab == LibrarySubtab::Wallpapers,
                    format!(
                        "{} ({})",
                        self.i18n.t("library.wallpapers"),
                        snapshot.wallpapers.len()
                    ),
                )
                .clicked()
            {
                self.library_subtab = LibrarySubtab::Wallpapers;
            }
            if ui
                .selectable_label(
                    self.library_subtab == LibrarySubtab::Playlists,
                    format!(
                        "{} ({})",
                        self.i18n.t("library.playlists"),
                        snapshot.playlists.len()
                    ),
                )
                .clicked()
            {
                self.library_subtab = LibrarySubtab::Playlists;
            }
            if ui
                .selectable_label(
                    self.library_subtab == LibrarySubtab::SceneCreator,
                    self.i18n.t("library.scene_creator"),
                )
                .clicked()
            {
                self.library_subtab = LibrarySubtab::SceneCreator;
            }
            let health_label = if snapshot.health_issue_count > 0 {
                format!(
                    "{} ({})",
                    self.i18n.t("library.health_repair"),
                    snapshot.health_issue_count
                )
            } else {
                self.i18n.t("library.health_repair").to_string()
            };
            if ui
                .selectable_label(self.library_subtab == LibrarySubtab::Health, health_label)
                .clicked()
            {
                self.library_subtab = LibrarySubtab::Health;
                self.send(Command::GetHealthIssues, "Checking wallpaper health…");
            }

            if self.library_subtab == LibrarySubtab::Wallpapers {
                ui.separator();

                // Quick filter chips
                if ui
                    .selectable_label(!self.query.is_filtered(), self.i18n.t("library.all"))
                    .clicked()
                {
                    self.query.reset_filters();
                    self.filter_orientation = FilterOrientation::All;
                }
                if ui
                    .selectable_label(self.query.resolution == ResolutionFilter::Uhd4k, "4K UHD")
                    .clicked()
                {
                    self.query.resolution = if self.query.resolution == ResolutionFilter::Uhd4k {
                        ResolutionFilter::All
                    } else {
                        ResolutionFilter::Uhd4k
                    };
                }
                if ui
                    .selectable_label(self.query.resolution == ResolutionFilter::Fhd1080p, "1080p")
                    .clicked()
                {
                    self.query.resolution = if self.query.resolution == ResolutionFilter::Fhd1080p {
                        ResolutionFilter::All
                    } else {
                        ResolutionFilter::Fhd1080p
                    };
                }
                if ui
                    .selectable_label(self.query.favorites_only, self.i18n.t("library.favorites"))
                    .clicked()
                {
                    self.query.favorites_only = !self.query.favorites_only;
                }
                if ui
                    .selectable_label(
                        self.query.recently_played_only,
                        self.i18n.t("library.recent"),
                    )
                    .clicked()
                {
                    self.query.recently_played_only = !self.query.recently_played_only;
                    if self.query.recently_played_only {
                        self.query.sort_key = SortKey::RecentlyPlayed;
                        self.query.sort_direction = SortDirection::Descending;
                    }
                }
                for (kind, label) in [
                    (wallpaper_core::filter::WallpaperKindFilter::Video, "Video"),
                    (wallpaper_core::filter::WallpaperKindFilter::Image, "Image"),
                    (wallpaper_core::filter::WallpaperKindFilter::Web, "Web"),
                    (wallpaper_core::filter::WallpaperKindFilter::Scene, "Scene"),
                ] {
                    if ui
                        .selectable_label(self.query.kind == kind, label)
                        .clicked()
                    {
                        self.query.kind = if self.query.kind == kind {
                            wallpaper_core::filter::WallpaperKindFilter::All
                        } else {
                            kind
                        };
                    }
                }
                let mut collections: Vec<String> = snapshot
                    .wallpapers
                    .iter()
                    .filter_map(|w| w.metadata.collection.clone())
                    .filter(|c| !c.trim().is_empty())
                    .collect();
                collections.sort();
                collections.dedup();
                if !collections.is_empty() {
                    let cur_col = self
                        .query
                        .collection
                        .as_deref()
                        .unwrap_or("All Collections");
                    egui::ComboBox::from_id_salt("collection_filter_combo")
                        .selected_text(format!("Collection: {cur_col}"))
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(
                                    self.query.collection.is_none(),
                                    "All Collections",
                                )
                                .clicked()
                            {
                                self.query.collection = None;
                            }
                            for col in collections {
                                let sel = self.query.collection.as_deref() == Some(col.as_str());
                                if ui.selectable_label(sel, &col).clicked() {
                                    self.query.collection = Some(col);
                                }
                            }
                        });
                }
                let mut all_tags: Vec<String> = snapshot
                    .wallpapers
                    .iter()
                    .flat_map(|w| w.metadata.tags.iter().cloned())
                    .filter(|t| !t.trim().is_empty())
                    .collect();
                all_tags.sort();
                all_tags.dedup();
                if !all_tags.is_empty() {
                    let cur_tag = self.query.tag.as_deref().unwrap_or("All Tags");
                    egui::ComboBox::from_id_salt("tag_filter_combo")
                        .selected_text(format!("Tag: {cur_tag}"))
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(self.query.tag.is_none(), "All Tags")
                                .clicked()
                            {
                                self.query.tag = None;
                            }
                            for tag in all_tags {
                                let sel = self.query.tag.as_deref() == Some(tag.as_str());
                                if ui.selectable_label(sel, &tag).clicked() {
                                    self.query.tag = Some(tag);
                                }
                            }
                        });
                }
                if ui
                    .selectable_label(
                        self.filter_orientation == FilterOrientation::Horizontal,
                        "Landscape",
                    )
                    .clicked()
                {
                    self.filter_orientation =
                        if self.filter_orientation == FilterOrientation::Horizontal {
                            FilterOrientation::All
                        } else {
                            FilterOrientation::Horizontal
                        };
                }
                if ui
                    .selectable_label(
                        self.filter_orientation == FilterOrientation::Vertical,
                        "Portrait",
                    )
                    .clicked()
                {
                    self.filter_orientation =
                        if self.filter_orientation == FilterOrientation::Vertical {
                            FilterOrientation::All
                        } else {
                            FilterOrientation::Vertical
                        };
                }

                ui.separator();

                egui::ComboBox::from_id_salt("sort_key_combo")
                    .selected_text(format!("Sort: {}", self.query.sort_key.label()))
                    .show_ui(ui, |ui| {
                        for key in SortKey::ALL {
                            ui.selectable_value(&mut self.query.sort_key, key, key.label());
                        }
                    });

                let dir_text = match self.query.sort_direction {
                    SortDirection::Ascending => "Asc",
                    SortDirection::Descending => "Desc",
                };
                if ui.button(dir_text).clicked() {
                    self.query.sort_direction = match self.query.sort_direction {
                        SortDirection::Ascending => SortDirection::Descending,
                        SortDirection::Descending => SortDirection::Ascending,
                    };
                }

                if ui
                    .selectable_label(self.view_mode == ViewMode::Grid, "Grid")
                    .clicked()
                    && self.view_mode != ViewMode::Grid
                {
                    self.view_mode = ViewMode::Grid;
                    self.save_prefs();
                }
                if ui
                    .selectable_label(self.view_mode == ViewMode::List, "List")
                    .clicked()
                    && self.view_mode != ViewMode::List
                {
                    self.view_mode = ViewMode::List;
                    self.save_prefs();
                }

                if (self.query.is_filtered() || self.filter_orientation != FilterOrientation::All)
                    && ui.button("Reset").clicked()
                {
                    self.query.reset_filters();
                    self.filter_orientation = FilterOrientation::All;
                }
            }
        });

        if self.library_subtab == LibrarySubtab::Playlists {
            self.render_playlists_subtab(ui, snapshot);
            return;
        }
        if self.library_subtab == LibrarySubtab::SceneCreator {
            self.render_scene_creator_subtab(ui, snapshot);
            return;
        }
        if self.library_subtab == LibrarySubtab::Health {
            self.render_health_subtab(ui, snapshot);
            return;
        }

        // Active Playlist Banner if currently playing
        if let Some(ref pl_id) = self.active_playlist_id {
            if let Some(pl) = snapshot.playlists.iter().find(|p| &p.id == pl_id) {
                egui::Frame::group(ui.style())
                    .fill(if self.theme.dark_mode {
                        egui::Color32::from_rgb(20, 32, 46)
                    } else {
                        egui::Color32::from_rgb(219, 234, 254)
                    })
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.colored_label(success_color(&self.theme), "Active Playlist:");
                            ui.strong(&pl.name);
                            ui.small(format!(
                                "({} wallpapers · every {}m)",
                                pl.wallpaper_ids.len(),
                                pl.interval_secs / 60
                            ));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button("Stop").clicked() {
                                        self.active_playlist_id = None;
                                        self.rotation_dirty_until =
                                            Some(Instant::now() + Duration::from_secs(2));
                                        self.send(
                                            Command::SetActivePlaylist { playlist_id: None },
                                            "Playlist stopped.",
                                        );
                                    }
                                    if ui.button("Next").clicked() {
                                        self.cycle_playlist_wallpaper(snapshot);
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(4.0);
            }
        }

        ui.add_space(6.0);

        // Cached filtered results
        let filtered_indices = self.filtered_wallpaper_indices(snapshot).to_vec();
        let filtered: Vec<&Wallpaper> = filtered_indices
            .iter()
            .filter_map(|&idx| snapshot.wallpapers.get(idx))
            .collect();

        // Multi-Selection and Bulk Actions Bar
        ui.horizontal(|ui| {
            ui.small(format!(
                "Showing {} of {} wallpapers",
                filtered.len(),
                snapshot.wallpapers.len()
            ));

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.selected_wallpapers.is_empty() {
                    let sel_count = self.selected_wallpapers.len();

                    if ui
                        .add_enabled(
                            snapshot.connected,
                            egui::Button::new(
                                egui::RichText::new("🗑 Remove Selected")
                                    .color(danger_color(&self.theme)),
                            ),
                        )
                        .clicked()
                    {
                        let to_remove: Vec<WallpaperId> =
                            self.selected_wallpapers.iter().copied().collect();
                        for id in to_remove {
                            self.send(
                                Command::RemoveWallpaper { wallpaper_id: id },
                                "Bulk removal requested…",
                            );
                        }
                        self.selected_wallpapers.clear();
                    }

                    if ui.button("Clear Selection").clicked() {
                        self.selected_wallpapers.clear();
                    }

                    if ui
                        .button(format!("📋 Create Playlist ({sel_count})"))
                        .on_hover_text("Create an auto-cycling playlist from these wallpapers")
                        .clicked()
                    {
                        let ids: Vec<WallpaperId> =
                            self.selected_wallpapers.iter().copied().collect();
                        let name = format!("Playlist ({sel_count} items)");
                        let pl = wallpaper_core::WallpaperPlaylist::new(
                            name,
                            ids,
                            (self.new_playlist_interval_mins as u64) * 60,
                            self.new_playlist_shuffle,
                        );
                        let pl_id = pl.id.clone();
                        self.send(Command::SavePlaylist { playlist: pl }, "Playlist created!");
                        self.active_playlist_id = Some(pl_id.clone());
                        self.active_playlist_index = 0;
                        self.rotation_dirty_until = Some(Instant::now() + Duration::from_secs(2));
                        self.send(
                            Command::SetActivePlaylist {
                                playlist_id: Some(pl_id),
                            },
                            &format!(
                                "Created and started playlist with {sel_count} wallpapers (cycles every {}m)",
                                self.new_playlist_interval_mins
                            ),
                        );
                        self.selected_wallpapers.clear();
                    }

                    if ui
                        .button("↕ Make Vertical (Auto-Fit)")
                        .on_hover_text("Rotate selected wallpapers into vertical (portrait) orientation with crisp Auto-Fit scaling")
                        .clicked()
                    {
                        let to_rotate: Vec<(WallpaperId, u32)> = self
                            .selected_wallpapers
                            .iter()
                            .copied()
                            .map(|id| {
                                let deg = snapshot
                                    .wallpapers
                                    .iter()
                                    .find(|w| w.id == id)
                                    .map(|w| w.rotation_for_target_orientation(true))
                                    .unwrap_or(90);
                                (id, deg)
                            })
                            .collect();
                        for (id, deg) in to_rotate {
                            self.send(
                                Command::SetWallpaperRotation {
                                    wallpaper_id: id,
                                    rotation: deg,
                                },
                                "Rotating to vertical (Auto-Fit)…",
                            );
                        }
                    }

                    if ui
                        .button("↔ Make Horizontal")
                        .on_hover_text("Orient all selected wallpapers horizontally (landscape)")
                        .clicked()
                    {
                        let to_rotate: Vec<(WallpaperId, u32)> = self
                            .selected_wallpapers
                            .iter()
                            .copied()
                            .map(|id| {
                                let deg = snapshot
                                    .wallpapers
                                    .iter()
                                    .find(|w| w.id == id)
                                    .map(|w| w.rotation_for_target_orientation(false))
                                    .unwrap_or(0);
                                (id, deg)
                            })
                            .collect();
                        for (id, deg) in to_rotate {
                            self.send(
                                Command::SetWallpaperRotation {
                                    wallpaper_id: id,
                                    rotation: deg,
                                },
                                "Orienting to horizontal…",
                            );
                        }
                    }

                    ui.label(format!("✓ {} selected", self.selected_wallpapers.len()));
                    let ids: Vec<WallpaperId> =
                        self.selected_wallpapers.iter().copied().collect();
                    if ui.small_button("★ Fav").clicked() {
                        self.send(
                            Command::BulkUpdateWallpapers {
                                wallpaper_ids: ids.clone(),
                                favorite: Some(true),
                                add_tags: Vec::new(),
                                set_collection: None,
                                delete: false,
                            },
                            "Favoriting selected wallpapers…",
                        );
                    }
                    if ui.small_button("☆ Unfav").clicked() {
                        self.send(
                            Command::BulkUpdateWallpapers {
                                wallpaper_ids: ids.clone(),
                                favorite: Some(false),
                                add_tags: Vec::new(),
                                set_collection: None,
                                delete: false,
                            },
                            "Unfavoriting selected wallpapers…",
                        );
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.bulk_tag_draft)
                            .hint_text("tag")
                            .desired_width(80.0),
                    );
                    if ui.small_button("+ Tag").clicked() {
                        let tag = self.bulk_tag_draft.trim().to_string();
                        if !tag.is_empty() {
                            self.send(
                                Command::BulkUpdateWallpapers {
                                    wallpaper_ids: ids.clone(),
                                    favorite: None,
                                    add_tags: vec![tag],
                                    set_collection: None,
                                    delete: false,
                                },
                                "Adding tag to selected wallpapers…",
                            );
                            self.bulk_tag_draft.clear();
                        }
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.bulk_collection_draft)
                            .hint_text("collection")
                            .desired_width(90.0),
                    );
                    if ui.small_button("Set Col").clicked() {
                        let col = self.bulk_collection_draft.trim().to_string();
                        let val = if col.is_empty() { None } else { Some(col) };
                        self.send(
                            Command::BulkUpdateWallpapers {
                                wallpaper_ids: ids.clone(),
                                favorite: None,
                                add_tags: Vec::new(),
                                set_collection: Some(val),
                                delete: false,
                            },
                            "Updating collection for selected wallpapers…",
                        );
                    }
                    if ui
                        .small_button(
                            egui::RichText::new("Delete Selected")
                                .color(egui::Color32::from_rgb(239, 68, 68)),
                        )
                        .clicked()
                    {
                        self.send(
                            Command::BulkUpdateWallpapers {
                                wallpaper_ids: ids,
                                favorite: None,
                                add_tags: Vec::new(),
                                set_collection: None,
                                delete: true,
                            },
                            "Deleting selected wallpapers…",
                        );
                        self.selected_wallpapers.clear();
                    }
                } else if !filtered.is_empty() && ui.button("Select All Visible").clicked() {
                    for wp in &filtered {
                        self.selected_wallpapers.insert(wp.id);
                    }
                }
            });
        });

        ui.separator();

        // Offline Library Recommendations strip
        if !snapshot.wallpapers.is_empty() {
            let target_aspect = snapshot.monitors.first().map(|m| (m.width, m.height));
            let recs = wallpaper_core::recommend_wallpapers(&snapshot.wallpapers, target_aspect, 4);
            if !recs.is_empty() {
                ui.collapsing("✨ Recommended for You (Offline)", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for rec in recs {
                            if let Some(wp) = snapshot
                                .wallpapers
                                .iter()
                                .find(|w| w.id == rec.wallpaper_id)
                            {
                                let label = format!(
                                    "{} — {}",
                                    compact_wallpaper_title(wp.title(), 22),
                                    rec.reason
                                );
                                if ui.small_button(label).clicked() {
                                    self.selected_wallpaper = Some(wp.id);
                                }
                            }
                        }
                    });
                });
                ui.add_space(4.0);
            }
        }

        // Empty & No-Results States
        if snapshot.wallpapers.is_empty() {
            ui.add_space(32.0);
            ui.vertical_centered(|ui| {
                ui.heading(format!("📂 {}", self.i18n.t("library.empty_title")));
                ui.label("Import an MP4, WebM, MKV or MOV video file to get started.");
                ui.add_space(8.0);
                if ui.button(self.i18n.t("library.browse_files")).clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter(
                            "Media, Web & ZIP Wallpapers",
                            &[
                                "mp4", "webm", "mkv", "mov", "gif", "jpg", "jpeg", "png", "webp",
                                "bmp", "html", "htm", "zip",
                            ],
                        )
                        .pick_file()
                    {
                        let path_str = path.display().to_string();
                        self.send(
                            Command::PreviewImport { path: path_str },
                            "Inspecting wallpaper before import…",
                        );
                    }
                }
            });
            return;
        }

        if filtered.is_empty() {
            ui.add_space(32.0);
            ui.vertical_centered(|ui| {
                ui.heading(format!("🔍 {}", self.i18n.t("library.no_matches")));
                ui.label("No wallpapers match the active search and filter criteria.");
                ui.add_space(8.0);
                if ui.button("Reset Filters").clicked() {
                    self.query.reset_filters();
                }
            });
            return;
        }

        // Virtualized Viewport Rendering
        let mut assign_req: Option<(WallpaperId, Option<String>)> = None;
        let mut select_req: Option<Option<WallpaperId>> = None;
        let mut retry_req = None;
        let mut remove_prompt_req: Option<(WallpaperId, String)> = None;
        let mut fav_req: Option<(WallpaperId, bool)> = None;
        let mut toggle_select_req = None;
        let mut rotate_req = None;
        type PlaybackUpdateReq = (
            WallpaperId,
            Option<u32>,
            Option<wallpaper_core::WallpaperScaleMode>,
            Option<u32>,
            Option<bool>,
        );
        let mut playback_req: Option<PlaybackUpdateReq> = None;
        let mut benchmark_req: Option<WallpaperId> = None;

        // Side Inspector Panel (opened on card click, collapsed by default for full-width 4-col gallery)
        if let Some(selected_id) = self.selected_wallpaper {
            if let Some(wp) = snapshot.wallpapers.iter().find(|w| w.id == selected_id) {
                let wp = wp.clone();
                egui::SidePanel::right("inspector_drawer")
                    .resizable(true)
                    .default_width(310.0)
                    .min_width(260.0)
                    .max_width(420.0)
                    .frame(
                        egui::Frame::none()
                            .fill(if self.theme.dark_mode {
                                egui::Color32::from_rgb(20, 22, 28)
                            } else {
                                egui::Color32::from_rgb(236, 241, 247)
                            })
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                if self.theme.dark_mode {
                                    egui::Color32::from_rgb(34, 36, 48)
                                } else {
                                    egui::Color32::from_rgb(186, 198, 214)
                                },
                            ))
                            .inner_margin(egui::Margin::same(14.0)),
                    )
                    .show_inside(ui, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            // Header + Close button
                            ui.horizontal(|ui| {
                                ui.strong(egui::RichText::new("Wallpaper Details").size(15.0));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("✖").clicked() {
                                            select_req = Some(None);
                                        }
                                    },
                                );
                            });
                            ui.separator();
                            ui.add_space(4.0);

                            // 16:9 Large preview
                            let preview_w = ui.available_width().max(200.0);
                            let preview_h = (preview_w * 9.0 / 16.0).round();
                            let preview_size = egui::vec2(preview_w, preview_h);
                            let thumb_path = wp
                                .metadata
                                .thumbnail_path
                                .as_ref()
                                .map(std::path::PathBuf::from);
                            let tex_id = thumb_path
                                .as_deref()
                                .and_then(|p| self.get_or_load_texture(p));

                            ui.allocate_ui(preview_size, |ui| {
                                ui.centered_and_justified(|ui| {
                                    if let Some(id) = tex_id {
                                        ui.add(
                                            egui::Image::new((id, preview_size))
                                                .max_size(preview_size)
                                                .rounding(6.0),
                                        );
                                    } else {
                                        ui.painter().rect_filled(
                                            ui.available_rect_before_wrap(),
                                            egui::Rounding::same(6.0),
                                            if self.theme.dark_mode {
                                                egui::Color32::from_rgb(16, 17, 22)
                                            } else {
                                                egui::Color32::from_rgb(214, 222, 234)
                                            },
                                        );
                                        ui.small("No Preview");
                                    }
                                });
                            });

                            ui.add_space(6.0);
                            let inspector_playing =
                                wallpaper_playing_monitors(snapshot, wp.source());
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(compact_wallpaper_title(wp.title(), 54))
                                        .strong()
                                        .size(14.0),
                                )
                                .on_hover_text(wp.title());
                            });
                            ui.horizontal(|ui| {
                                let fav_label = if wp.metadata.is_favorite {
                                    "★ Favorited"
                                } else {
                                    "☆ Favorite"
                                };
                                if ui
                                    .selectable_label(wp.metadata.is_favorite, fav_label)
                                    .clicked()
                                {
                                    fav_req = Some((wp.id, !wp.metadata.is_favorite));
                                }
                                if !inspector_playing.is_empty() {
                                    ui.colored_label(
                                        success_color(&self.theme),
                                        format!("▶ Playing on {}", inspector_playing.join(", ")),
                                    );
                                }
                            });

                            if self.org_editing_id != Some(wp.id) {
                                self.org_editing_id = Some(wp.id);
                                self.org_tags_draft = wp.metadata.tags.join(", ");
                                self.org_collection_draft =
                                    wp.metadata.collection.clone().unwrap_or_default();
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.small("Collection:");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.org_collection_draft)
                                        .hint_text("e.g. Cyberpunk")
                                        .desired_width(110.0),
                                );
                                ui.small("Tags:");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.org_tags_draft)
                                        .hint_text("neon, dark, 4k")
                                        .desired_width(140.0),
                                );
                                if ui.small_button("Save").clicked() {
                                    let tags: Vec<String> = self
                                        .org_tags_draft
                                        .split(',')
                                        .map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty())
                                        .collect();
                                    let col_trim = self.org_collection_draft.trim();
                                    let collection = if col_trim.is_empty() {
                                        None
                                    } else {
                                        Some(col_trim.to_string())
                                    };
                                    self.send(
                                        Command::SetWallpaperOrganization {
                                            wallpaper_id: wp.id,
                                            tags,
                                            collection,
                                        },
                                        "Saved wallpaper tags & collection.",
                                    );
                                }
                            });

                            ui.add_space(6.0);
                            // Primary Apply Button
                            let target_label = match self.selected_monitor.as_deref() {
                                Some(r"\\.\SPAN") => "▶  Set Panoramic Span".to_string(),
                                Some(dev) => {
                                    let idx_label = snapshot
                                        .monitors
                                        .iter()
                                        .position(|m| m.device_name == dev)
                                        .map(|i| format!("Monitor {} ({})", i + 1, dev.trim_start_matches(r"\\.\")))
                                        .unwrap_or_else(|| dev.trim_start_matches(r"\\.\").to_string());
                                    format!("▶  Set on {idx_label}")
                                }
                                None => "▶  Set on All Displays".to_string(),
                            };
                            let apply_btn = egui::Button::new(
                                egui::RichText::new(target_label)
                                    .strong()
                                    .size(13.5)
                                    .color(egui::Color32::WHITE),
                            )
                            .fill(accent_color(&self.theme))
                            .rounding(egui::Rounding::same(6.0));

                            if ui
                                .add_sized(egui::vec2(ui.available_width(), 36.0), apply_btn)
                                .clicked()
                            {
                                assign_req = Some((wp.id, self.selected_monitor.clone()));
                            }

                            if snapshot.monitors.len() > 1 {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.small("Quick assign:");
                                    for (idx, mon) in snapshot.monitors.iter().enumerate() {
                                        let is_sel = self.selected_monitor.as_deref()
                                            == Some(&mon.device_name);
                                        let clean = mon.device_name.trim_start_matches(r"\\.\");
                                        let label = if mon.is_primary {
                                            format!("🖥 M{} · {clean} (Primary)", idx + 1)
                                        } else {
                                            format!("🖥 M{} · {clean}", idx + 1)
                                        };
                                        if ui.selectable_label(is_sel, label).clicked() {
                                            self.selected_monitor = Some(mon.device_name.clone());
                                            assign_req =
                                                Some((wp.id, Some(mon.device_name.clone())));
                                        }
                                    }
                                });
                            }

                            ui.add_space(8.0);
                            ui.separator();

                            // Orientation & Rotation Controls
                            ui.strong("Screen Orientation");
                            let current_rot = wp.config.video_rotation.unwrap_or(0);
                            let is_vert = wp.is_effective_vertical();

                            ui.horizontal(|ui| {
                                let horiz_btn = egui::Button::new(
                                    egui::RichText::new("↔ Horizontal")
                                        .strong()
                                        .color(if !is_vert {
                                            primary_text(&self.theme)
                                        } else {
                                            secondary_text(&self.theme)
                                        }),
                                )
                                .fill(chip_fill(&self.theme, !is_vert))
                                .stroke(egui::Stroke::new(1.0_f32, chip_stroke(&self.theme, !is_vert)))
                                .rounding(egui::Rounding::same(5.0));

                                let vert_btn = egui::Button::new(
                                    egui::RichText::new("↕ Vertical (Auto-Fit)")
                                        .strong()
                                        .color(if is_vert {
                                            primary_text(&self.theme)
                                        } else {
                                            secondary_text(&self.theme)
                                        }),
                                )
                                .fill(chip_fill(&self.theme, is_vert))
                                .stroke(egui::Stroke::new(1.0_f32, chip_stroke(&self.theme, is_vert)))
                                .rounding(egui::Rounding::same(5.0));

                                let half_w = (ui.available_width() - 6.0) / 2.0;
                                if ui.add_sized(egui::vec2(half_w, 32.0), horiz_btn).clicked() {
                                    rotate_req =
                                        Some((wp.id, wp.rotation_for_target_orientation(false)));
                                }
                                if ui
                                    .add_sized(egui::vec2(half_w, 32.0), vert_btn)
                                    .on_hover_text("Lossless GPU/Lanczos3 vertical orientation with smart Auto-Fit (no quality loss)")
                                    .clicked()
                                {
                                    rotate_req =
                                        Some((wp.id, wp.rotation_for_target_orientation(true)));
                                }
                            });

                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.small("Angle:");
                                for deg in [0, 90, 180, 270] {
                                    let label = format!("{deg}°");
                                    if ui.selectable_label(current_rot == deg, label).clicked() {
                                        rotate_req = Some((wp.id, deg));
                                    }
                                }
                                if ui.button("🔄 +90°").on_hover_text("Rotate 90° clockwise").clicked() {
                                    rotate_req = Some((wp.id, (current_rot + 90) % 360));
                                }
                            });

                            let orient_desc = if is_vert {
                                "Portrait (Vertical) active — Auto-Fit preserves full native sharpness without stretching or blurry zoom."
                            } else {
                                "Landscape (Horizontal) active — fits standard widescreen monitors."
                            };
                            ui.small(orient_desc);

                            ui.add_space(8.0);
                            ui.separator();

                            // Per-Wallpaper Playback Speed, Fit Mode & Audio
                            ui.strong("Playback & Fit");
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.small("Fit:");
                                for mode in wallpaper_core::WallpaperScaleMode::ALL {
                                    if ui
                                        .selectable_label(wp.config.scale_mode == mode, mode.label())
                                        .clicked()
                                    {
                                        playback_req = Some((wp.id, None, Some(mode), None, None));
                                    }
                                }
                            });
                            if !wallpaper_core::is_static_image_path(std::path::Path::new(wp.source())) {
                                ui.horizontal_wrapped(|ui| {
                                    ui.small("Speed:");
                                    for pct in [50_u32, 75, 100, 125, 150, 200] {
                                        let lbl = format!("{:.2}x", pct as f32 / 100.0)
                                            .replace(".00x", "x")
                                            .replace("0x", "x");
                                        if ui
                                            .selectable_label(
                                                wp.config.playback_speed_pct == pct,
                                                lbl,
                                            )
                                            .clicked()
                                        {
                                            playback_req =
                                                Some((wp.id, Some(pct), None, None, None));
                                        }
                                    }
                                });
                                let mut wp_vol = wp.config.volume;
                                let mut wp_mute = wp.config.mute;
                                ui.horizontal(|ui| {
                                    if ui.checkbox(&mut wp_mute, "Mute").changed() {
                                        playback_req =
                                            Some((wp.id, None, None, None, Some(wp_mute)));
                                    }
                                    if ui
                                        .add_enabled(
                                            !wp_mute,
                                            egui::Slider::new(&mut wp_vol, 0..=100).text("Vol"),
                                        )
                                        .changed()
                                    {
                                        playback_req =
                                            Some((wp.id, None, None, Some(wp_vol), None));
                                    }
                                });
                            }

                            ui.add_space(8.0);
                            ui.separator();

                            let src_path = std::path::Path::new(wp.source());
                            let is_html_web = src_path.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
                                ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm")
                            });
                            if is_html_web {
                                if let Some(web_dir) = src_path.parent() {
                                    let mut web_cfg = wallpaper_core::SceneUserSettings::load_from_scene_dir(web_dir);
                                    let can_native = wallpaper_core::scene_pkg::is_desktophut_web_bundle(web_dir);
                                    let has_baked = web_dir.join("rw_baked.mp4").is_file();
                                    let mut mode_changed = false;
                                    ui.strong("⚡ Web Scene Playback Mode");
                                    ui.small("Choose whether to keep the original interactive Chromium scene or convert it to low-RAM playback:");
                                    ui.horizontal_wrapped(|ui| {
                                        if ui
                                            .selectable_label(
                                                web_cfg.web_render_mode == wallpaper_core::WebRenderMode::Browser,
                                                "Original (Interactive Web)",
                                            )
                                            .clicked()
                                        {
                                            web_cfg.web_render_mode = wallpaper_core::WebRenderMode::Browser;
                                            web_cfg.use_browser_fallback = true;
                                            mode_changed = true;
                                        }
                                        if ui
                                            .add_enabled(
                                                can_native,
                                                egui::SelectableLabel::new(
                                                    web_cfg.web_render_mode == wallpaper_core::WebRenderMode::NativeScene,
                                                    "Option B: Native OpenGL (~154 MB)",
                                                ),
                                            )
                                            .on_disabled_hover_text("Available for DesktopHut 2.5D WebGL bundles")
                                            .clicked()
                                        {
                                            web_cfg.web_render_mode = wallpaper_core::WebRenderMode::NativeScene;
                                            web_cfg.use_browser_fallback = false;
                                            mode_changed = true;
                                        }
                                        if ui
                                            .selectable_label(
                                                web_cfg.web_render_mode == wallpaper_core::WebRenderMode::BakedVideo,
                                                if has_baked {
                                                    "Option A: Baked Video (.mp4)"
                                                } else {
                                                    "Option A: Baked Video (Not baked)"
                                                },
                                            )
                                            .clicked()
                                        {
                                            web_cfg.web_render_mode = wallpaper_core::WebRenderMode::BakedVideo;
                                            web_cfg.use_browser_fallback = false;
                                            mode_changed = true;
                                        }
                                    });
                                    if !has_baked
                                        && web_cfg.web_render_mode == wallpaper_core::WebRenderMode::BakedVideo
                                        && ui
                                            .button("🎬 Bake to Looping .mp4 (10s)")
                                            .on_hover_text("Records 10s via Chromium + bundled ffmpeg.exe into rw_baked.mp4")
                                            .clicked()
                                    {
                                        let html = src_path.to_path_buf();
                                        self.notice = "Baking web scene to rw_baked.mp4 (takes ~15s)…".into();
                                        std::thread::spawn(move || {
                                            let _ = wallpaper_windows::web_player::bake_web_scene_to_mp4(
                                                &html, 10, 1920, 1080,
                                            );
                                        });
                                    }
                                    if mode_changed {
                                        let _ = web_cfg.save_to_scene_dir(web_dir);
                                        self.notice = "Saved playback mode. Re-apply wallpaper to switch renderer.".into();
                                    }
                                    ui.add_space(6.0);
                                    ui.separator();
                                }
                            }

                            let scene_dir_opt = std::path::Path::new(wp.source())
                                .parent()
                                .filter(|p| p.join("scene_bundle.json").is_file())
                                .map(std::path::Path::to_path_buf);
                            if let Some(scene_dir) = scene_dir_opt {
                                ui.strong("🎨 Scene & Visual Editor (Native OpenGL 3.3)");
                                ui.add_space(4.0);
                                let mut scene_cfg = scene_settings_cache()
                                    .lock()
                                    .ok()
                                    .map(|mut map| {
                                        map.entry(wp.id)
                                            .or_insert_with(|| {
                                                wallpaper_core::SceneUserSettings::load_from_scene_dir(&scene_dir)
                                            })
                                            .clone()
                                    })
                                    .unwrap_or_default();
                                let mut scene_changed = false;

                                ui.horizontal_wrapped(|ui| {
                                    ui.small("Presets:");
                                    for preset in wallpaper_core::SceneUserSettings::PRESETS {
                                        let active = scene_cfg.preset_name == preset;
                                        if ui.selectable_label(active, preset).clicked() {
                                            scene_cfg.apply_preset(preset);
                                            scene_changed = true;
                                        }
                                    }
                                });

                                // Live visual preview swatch reflecting color tint, brightness, saturation & contrast
                                let preview_r = (110.0 * scene_cfg.color_tint[0] * scene_cfg.brightness * scene_cfg.contrast).clamp(0.0, 255.0) as u8;
                                let preview_g = (145.0 * scene_cfg.color_tint[1] * scene_cfg.brightness * scene_cfg.contrast).clamp(0.0, 255.0) as u8;
                                let preview_b = (210.0 * scene_cfg.color_tint[2] * scene_cfg.brightness * scene_cfg.contrast).clamp(0.0, 255.0) as u8;
                                let glow_alpha = (scene_cfg.bloom_intensity * 90.0).clamp(15.0, 180.0) as u8;
                                egui::Frame::none()
                                    .fill(egui::Color32::from_rgb(preview_r / 2, preview_g / 2, preview_b / 2))
                                    .stroke(egui::Stroke::new(
                                        1.5_f32,
                                        egui::Color32::from_rgba_unmultiplied(preview_r, preview_g, preview_b, glow_alpha),
                                    ))
                                    .rounding(6.0)
                                    .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            let (rect, _) = ui.allocate_exact_size(
                                                egui::vec2(28.0, 18.0),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                rect,
                                                4.0,
                                                egui::Color32::from_rgb(preview_r, preview_g, preview_b),
                                            );
                                            ui.small(format!(
                                                "Preview · Bright {:.2} · Sat {:.2} · Bloom {:.2} · Scale {:.0}%",
                                                scene_cfg.brightness,
                                                scene_cfg.saturation,
                                                scene_cfg.bloom_intensity,
                                                scene_cfg.render_scale * 100.0
                                            ));
                                        });
                                    });
                                ui.add_space(4.0);

                                ui.horizontal(|ui| {
                                    ui.small("Tint R/G/B:");
                                    for c in &mut scene_cfg.color_tint {
                                        if ui
                                            .add(
                                                egui::DragValue::new(c)
                                                    .range(0.2..=2.0)
                                                    .speed(0.02)
                                                    .fixed_decimals(2),
                                            )
                                            .changed()
                                        {
                                            scene_cfg.preset_name = "Custom".into();
                                            scene_changed = true;
                                        }
                                    }
                                });
                                if ui
                                    .add(
                                        egui::Slider::new(&mut scene_cfg.brightness, 0.3..=2.0)
                                            .text("Brightness"),
                                    )
                                    .changed()
                                {
                                    scene_cfg.preset_name = "Custom".into();
                                    scene_changed = true;
                                }
                                if ui
                                    .add(
                                        egui::Slider::new(&mut scene_cfg.saturation, 0.0..=2.0)
                                            .text("Saturation"),
                                    )
                                    .changed()
                                {
                                    scene_cfg.preset_name = "Custom".into();
                                    scene_changed = true;
                                }
                                if ui
                                    .add(
                                        egui::Slider::new(&mut scene_cfg.contrast, 0.5..=2.0)
                                            .text("Contrast"),
                                    )
                                    .changed()
                                {
                                    scene_cfg.preset_name = "Custom".into();
                                    scene_changed = true;
                                }
                                if ui
                                    .add(
                                        egui::Slider::new(&mut scene_cfg.bloom_intensity, 0.0..=2.0)
                                            .text("Bloom Intensity"),
                                    )
                                    .changed()
                                {
                                    scene_cfg.preset_name = "Custom".into();
                                    scene_changed = true;
                                }

                                if ui
                                    .checkbox(&mut scene_cfg.hour_format_12h, "12-hour Clock Format (AM/PM)")
                                    .changed()
                                {
                                    scene_changed = true;
                                }
                                if ui
                                    .checkbox(&mut scene_cfg.parallax_enabled, "Cursor Parallax")
                                    .changed()
                                {
                                    scene_changed = true;
                                }
                                if ui
                                    .add(
                                        egui::Slider::new(&mut scene_cfg.effect_speed, 0.25..=2.5)
                                            .text("Effect Speed"),
                                    )
                                    .changed()
                                {
                                    scene_changed = true;
                                }
                                if ui
                                    .add(
                                        egui::Slider::new(&mut scene_cfg.effect_intensity, 0.0..=2.0)
                                            .text("Effect Intensity"),
                                    )
                                    .changed()
                                {
                                    scene_changed = true;
                                }
                                ui.horizontal_wrapped(|ui| {
                                    ui.small("FPS Cap:");
                                    for (lbl, val) in [
                                        ("Auto", None),
                                        ("30 fps", Some(30)),
                                        ("60 fps", Some(60)),
                                        ("120 fps", Some(120)),
                                    ] {
                                        if ui.selectable_label(scene_cfg.fps_cap == val, lbl).clicked() {
                                            scene_cfg.fps_cap = val;
                                            scene_changed = true;
                                        }
                                    }
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.small("Render Scale:");
                                    for (lbl, sc) in [
                                        ("75% (Eco)", 0.75f32),
                                        ("85%", 0.85f32),
                                        ("100% (4K)", 1.0f32),
                                    ] {
                                        let active = (scene_cfg.render_scale - sc).abs() < 0.03;
                                        if ui.selectable_label(active, lbl).clicked() {
                                            scene_cfg.render_scale = sc;
                                            scene_changed = true;
                                        }
                                    }
                                });
                                ui.horizontal(|ui| {
                                    if ui
                                        .checkbox(
                                            &mut scene_cfg.use_browser_fallback,
                                            "Use Browser Fallback (Chromium Kiosk)",
                                        )
                                        .changed()
                                    {
                                        scene_changed = true;
                                    }
                                    if ui.small_button("Reset Scene").clicked() {
                                        scene_cfg.apply_preset("Default");
                                        scene_changed = true;
                                    }
                                });
                                if scene_changed {
                                    if let Ok(mut map) = scene_settings_cache().lock() {
                                        map.insert(wp.id, scene_cfg.clone());
                                    }
                                    let _ = scene_cfg.save_to_scene_dir(&scene_dir);
                                    self.send(
                                        Command::SetSceneSettings {
                                            wallpaper_id: wp.id,
                                            settings: scene_cfg,
                                        },
                                        "Updating 4K scene settings…",
                                    );
                                }

                                ui.add_space(8.0);
                                ui.separator();
                            }

                            // Video Color Grading & A-B Loop Trim
                            if self.grading_editing_id != Some(wp.id) {
                                self.grading_editing_id = Some(wp.id);
                                self.grade_brightness = wp.config.brightness;
                                self.grade_contrast = wp.config.contrast;
                                self.grade_saturation = wp.config.saturation;
                                self.grade_gamma = wp.config.gamma;
                                self.trim_a_text = wp
                                    .config
                                    .ab_loop_a_secs
                                    .map(|v| format!("{v:.2}"))
                                    .unwrap_or_default();
                                self.trim_b_text = wp
                                    .config
                                    .ab_loop_b_secs
                                    .map(|v| format!("{v:.2}"))
                                    .unwrap_or_default();
                            }
                            ui.strong("🎨 Video Color Grading & A-B Loop Trim");
                            ui.add(
                                egui::Slider::new(&mut self.grade_brightness, -50..=50)
                                    .text("Brightness"),
                            );
                            ui.add(
                                egui::Slider::new(&mut self.grade_contrast, -50..=50)
                                    .text("Contrast"),
                            );
                            ui.add(
                                egui::Slider::new(&mut self.grade_saturation, -50..=50)
                                    .text("Saturation"),
                            );
                            ui.add(
                                egui::Slider::new(&mut self.grade_gamma, -50..=50).text("Gamma"),
                            );
                            ui.horizontal(|ui| {
                                ui.small("Loop Start (s):");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.trim_a_text)
                                        .hint_text("0.0")
                                        .desired_width(60.0),
                                );
                                ui.small("Loop End (s):");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.trim_b_text)
                                        .hint_text("end")
                                        .desired_width(60.0),
                                );
                            });
                            ui.horizontal(|ui| {
                                if ui.small_button("Apply Grading & Trim").clicked() {
                                    let ab_loop_a_secs = self
                                        .trim_a_text
                                        .trim()
                                        .parse::<f64>()
                                        .ok()
                                        .filter(|v| v.is_finite() && *v >= 0.0);
                                    let ab_loop_b_secs = self
                                        .trim_b_text
                                        .trim()
                                        .parse::<f64>()
                                        .ok()
                                        .filter(|v| v.is_finite() && *v >= 0.0);
                                    self.send(
                                        Command::SetWallpaperGrading {
                                            wallpaper_id: wp.id,
                                            brightness: self.grade_brightness,
                                            contrast: self.grade_contrast,
                                            saturation: self.grade_saturation,
                                            gamma: self.grade_gamma,
                                            ab_loop_a_secs,
                                            ab_loop_b_secs,
                                        },
                                        "Applied video color grading & A-B loop trim.",
                                    );
                                }
                                if ui.small_button("Reset Grading").clicked() {
                                    self.grade_brightness = 0;
                                    self.grade_contrast = 0;
                                    self.grade_saturation = 0;
                                    self.grade_gamma = 0;
                                    self.trim_a_text.clear();
                                    self.trim_b_text.clear();
                                    self.send(
                                        Command::SetWallpaperGrading {
                                            wallpaper_id: wp.id,
                                            brightness: 0,
                                            contrast: 0,
                                            saturation: 0,
                                            gamma: 0,
                                            ab_loop_a_secs: None,
                                            ab_loop_b_secs: None,
                                        },
                                        "Reset video color grading & A-B loop trim.",
                                    );
                                }
                            });
                            ui.add_space(6.0);
                            ui.separator();

                            // Per-Wallpaper Audio Rules & Shareable Pack Export
                            if self.audio_rules_editing_id != Some(wp.id) {
                                self.audio_rules_editing_id = Some(wp.id);
                                self.audio_volume_draft = wp.config.volume;
                                self.audio_mute_draft = wp.config.mute;
                                self.audio_mute_battery_draft = wp.config.mute_on_battery;
                                self.audio_mute_apps_draft = wp.config.mute_when_apps.join(", ");
                            }
                            ui.strong("🔊 Audio Rules & Pack Export");
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut self.audio_mute_draft, "Mute");
                                ui.add(
                                    egui::Slider::new(&mut self.audio_volume_draft, 0..=100)
                                        .text("Vol %"),
                                );
                            });
                            ui.checkbox(
                                &mut self.audio_mute_battery_draft,
                                "Mute when on battery",
                            );
                            ui.horizontal(|ui| {
                                ui.small("Mute when apps active:");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.audio_mute_apps_draft)
                                        .hint_text("zoom.exe, teams.exe")
                                        .desired_width(145.0),
                                );
                                if ui.small_button("Save Audio").clicked() {
                                    let apps: Vec<String> = self
                                        .audio_mute_apps_draft
                                        .split(',')
                                        .map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty())
                                        .collect();
                                    self.send(
                                        Command::SetWallpaperAudioRules {
                                            wallpaper_id: wp.id,
                                            volume: self.audio_volume_draft,
                                            mute: self.audio_mute_draft,
                                            mute_on_battery: self.audio_mute_battery_draft,
                                            mute_when_apps: apps,
                                        },
                                        "Saved per-wallpaper audio rules.",
                                    );
                                }
                            });
                            if ui.button("📦 Export Shareable Pack (.rwpack.zip)…").clicked() {
                                let default_name = format!(
                                    "{}.rwpack.zip",
                                    wp.title()
                                        .chars()
                                        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                                            c
                                        } else {
                                            '_'
                                        })
                                        .collect::<String>()
                                );
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_file_name(&default_name)
                                    .add_filter("RustWallpaper Pack", &["zip"])
                                    .save_file()
                                {
                                    self.send(
                                        Command::ExportWallpaperPack {
                                            wallpaper_id: wp.id,
                                            output_path: path.display().to_string(),
                                        },
                                        "Exporting shareable wallpaper pack…",
                                    );
                                }
                            }
                            ui.add_space(6.0);
                            ui.separator();

                            // Resource Usage & 10s Benchmark
                            ui.strong("⚡ Resource Usage (10s Benchmark)");
                            if let (Some(ram), Some(cpu)) =
                                (wp.metadata.peak_ram_mb, wp.metadata.peak_cpu_percent)
                            {
                                ui.colored_label(
                                    success_color(&self.theme),
                                    format!("Peak RAM: {ram} MB  •  Peak CPU: {cpu:.1}%"),
                                );
                                ui.small("GPU Acceleration: Active (Fluid playback)");
                                ui.small(
                                    "ℹ Profiler ran for first 10s, then automatically stopped.",
                                );
                                if ui.button("⚡ Re-Benchmark (10s)").clicked() {
                                    benchmark_req = Some(wp.id);
                                }
                            } else {
                                ui.colored_label(secondary_text(&self.theme), "Not measured yet");
                                ui.small("Measures peak usage for first 10s, then turns off.");
                                if ui.button("⚡ Measure Peak Usage (10s)").clicked() {
                                    benchmark_req = Some(wp.id);
                                }
                            }

                            ui.add_space(8.0);
                            ui.separator();

                            // Add to Playlist
                            ui.strong("Playlists");
                            if !snapshot.playlists.is_empty() {
                                egui::ComboBox::from_id_salt("inspector_add_pl")
                                    .selected_text("➕ Add to Playlist…")
                                    .show_ui(ui, |ui| {
                                        for pl in &snapshot.playlists {
                                            if !pl.wallpaper_ids.contains(&wp.id)
                                                && ui.button(&pl.name).clicked()
                                            {
                                                let mut updated = pl.clone();
                                                updated.wallpaper_ids.push(wp.id);
                                                self.send(
                                                    Command::SavePlaylist { playlist: updated },
                                                    "Added to playlist!",
                                                );
                                            }
                                        }
                                    });
                            } else {
                                ui.small("No playlists created yet.");
                            }

                            ui.add_space(10.0);
                            ui.separator();

                            // Actions: Open Explorer & Remove
                            ui.horizontal(|ui| {
                                if ui.button("📂 Open Folder").clicked() {
                                    let p = std::path::PathBuf::from(wp.source());
                                    if let Some(parent) = p.parent() {
                                        let _ = std::process::Command::new("explorer.exe")
                                            .arg(parent)
                                            .spawn();
                                    }
                                }
                                if ui
                                    .button(
                                        egui::RichText::new("🗑 Remove")
                                            .color(danger_color(&self.theme)),
                                    )
                                    .clicked()
                                {
                                    remove_prompt_req = Some((wp.id, wp.title().to_string()));
                                }
                            });
                        });
                    });
            }
        }

        match self.view_mode {
            ViewMode::List => {
                let row_height = 56.0;
                let total_items = filtered.len();

                egui::ScrollArea::vertical().show_rows(
                    ui,
                    row_height,
                    total_items,
                    |ui, row_range| {
                        for idx in row_range {
                            let wallpaper = filtered[idx];
                            let is_selected = self.selected_wallpapers.contains(&wallpaper.id);
                            let is_current = self.selected_wallpaper == Some(wallpaper.id);

                            ui.group(|ui| {
                                ui.horizontal(|ui| {
                                    // Checkbox for multi-selection
                                    let mut checked = is_selected;
                                    if ui.checkbox(&mut checked, "").changed() {
                                        toggle_select_req = Some((wallpaper.id, checked));
                                    }

                                    // Thumbnail small preview
                                    let thumb_size = egui::vec2(64.0, 36.0);
                                    let thumb_path = wallpaper
                                        .metadata
                                        .thumbnail_path
                                        .as_ref()
                                        .map(std::path::PathBuf::from);

                                    let tex_id = thumb_path
                                        .as_deref()
                                        .and_then(|p| self.get_or_load_texture(p));

                                    ui.allocate_ui(thumb_size, |ui| {
                                        ui.centered_and_justified(|ui| {
                                            if let Some(id) = tex_id {
                                                ui.add(
                                                    egui::Image::new((id, thumb_size))
                                                        .max_size(thumb_size)
                                                        .rounding(2.0),
                                                );
                                            } else if wallpaper.metadata.is_processing() {
                                                ui.spinner();
                                            } else {
                                                ui.small("No thumb");
                                            }
                                        });
                                    });

                                    ui.vertical(|ui| {
                                        ui.horizontal(|ui| {
                                            let star = if wallpaper.metadata.is_favorite {
                                                "★"
                                            } else {
                                                "☆"
                                            };
                                            let star_color = if wallpaper.metadata.is_favorite {
                                                warning_color(&self.theme)
                                            } else {
                                                secondary_text(&self.theme)
                                            };
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        egui::RichText::new(star).color(star_color),
                                                    )
                                                    .frame(false),
                                                )
                                                .on_hover_text("Toggle favorite")
                                                .clicked()
                                            {
                                                fav_req = Some((
                                                    wallpaper.id,
                                                    !wallpaper.metadata.is_favorite,
                                                ));
                                            }
                                            ui.strong(compact_wallpaper_title(
                                                wallpaper.title(),
                                                36,
                                            ))
                                            .on_hover_text(wallpaper.title());
                                            let row_playing = wallpaper_playing_monitors(
                                                snapshot,
                                                wallpaper.source(),
                                            );
                                            if !row_playing.is_empty() {
                                                ui.colored_label(
                                                    success_color(&self.theme),
                                                    format!(
                                                        "▶ Playing ({})",
                                                        row_playing.join(", ")
                                                    ),
                                                );
                                            }
                                            if let Some(ref cat) =
                                                wallpaper.metadata.resolution_category
                                            {
                                                ui.colored_label(
                                                    accent_color(&self.theme),
                                                    format!("[{}]", cat),
                                                );
                                            }
                                            if wallpaper.metadata.is_horizontal() {
                                                ui.colored_label(
                                                    accent_color(&self.theme),
                                                    "[Landscape]",
                                                );
                                            } else if wallpaper.metadata.is_vertical() {
                                                ui.colored_label(
                                                    if self.theme.dark_mode {
                                                        egui::Color32::from_rgb(200, 130, 240)
                                                    } else {
                                                        egui::Color32::from_rgb(126, 34, 206)
                                                    },
                                                    "[Portrait]",
                                                );
                                            }
                                            if let (Some(ram), Some(cpu)) = (
                                                wallpaper.metadata.peak_ram_mb,
                                                wallpaper.metadata.peak_cpu_percent,
                                            ) {
                                                ui.colored_label(
                                                    success_color(&self.theme),
                                                    format!("[⚡ {ram}MB • {cpu:.1}%]"),
                                                );
                                            }
                                            if let Some(d) = wallpaper.metadata.duration_secs {
                                                ui.colored_label(
                                                    secondary_text(&self.theme),
                                                    format_duration(d),
                                                );
                                            }
                                        });
                                        ui.small(compact_source_filename(wallpaper.source(), 44))
                                            .on_hover_text(wallpaper.source());
                                    });

                                    // Actions on the right
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .add_enabled(
                                                    snapshot.connected,
                                                    egui::Button::new("Assign"),
                                                )
                                                .clicked()
                                            {
                                                assign_req = Some((
                                                    wallpaper.id,
                                                    self.selected_monitor.clone(),
                                                ));
                                            }
                                            if snapshot.monitors.len() > 1 {
                                                for (m_idx, mon) in
                                                    snapshot.monitors.iter().take(3).enumerate()
                                                {
                                                    if ui
                                                        .add_enabled(
                                                            snapshot.connected,
                                                            egui::Button::new(format!(
                                                                "M{}",
                                                                m_idx + 1
                                                            )),
                                                        )
                                                        .on_hover_text(format!(
                                                            "Set on Monitor {} ({})",
                                                            m_idx + 1,
                                                            mon.device_name
                                                                .trim_start_matches(r"\\.\")
                                                        ))
                                                        .clicked()
                                                    {
                                                        assign_req = Some((
                                                            wallpaper.id,
                                                            Some(mon.device_name.clone()),
                                                        ));
                                                    }
                                                }
                                            }
                                            if ui.selectable_label(is_current, "Details").clicked()
                                            {
                                                select_req = Some(Some(wallpaper.id));
                                            }
                                            if wallpaper.is_effective_vertical() {
                                                if ui
                                                    .button("↔ Horizontal")
                                                    .on_hover_text("Switch to horizontal (landscape) orientation")
                                                    .clicked()
                                                {
                                                    rotate_req = Some((
                                                        wallpaper.id,
                                                        wallpaper.rotation_for_target_orientation(
                                                            false,
                                                        ),
                                                    ));
                                                }
                                            } else {
                                                if ui
                                                    .button("↕ Vertical")
                                                    .on_hover_text("Switch to vertical (portrait) with sharp Auto-Fit")
                                                    .clicked()
                                                {
                                                    rotate_req = Some((
                                                        wallpaper.id,
                                                        wallpaper.rotation_for_target_orientation(
                                                            true,
                                                        ),
                                                    ));
                                                }
                                            }
                                            if wallpaper.metadata.is_failed()
                                                && ui.button("Retry").clicked()
                                            {
                                                retry_req = Some(wallpaper.id);
                                            }
                                            if ui
                                                .add_enabled(
                                                    snapshot.connected,
                                                    egui::Button::new("Remove"),
                                                )
                                                .clicked()
                                            {
                                                remove_prompt_req = Some((
                                                    wallpaper.id,
                                                    wallpaper.title().to_string(),
                                                ));
                                            }
                                        },
                                    );
                                });
                            });
                        }
                    },
                );
            }
            ViewMode::Grid => {
                let avail_w = ui.available_width().max(260.0);
                let spacing = 16.0;
                let cols = if avail_w >= 920.0 {
                    4
                } else if avail_w >= 660.0 {
                    3
                } else if avail_w >= 420.0 {
                    2
                } else {
                    1
                };
                let card_width = ((avail_w - spacing * (cols as f32 - 1.0)) / cols as f32)
                    .floor()
                    .max(160.0);
                let thumb_h = (card_width * 9.0 / 16.0).round();
                let card_height = thumb_h + 44.0;
                let total_rows = filtered.len().div_ceil(cols);

                egui::ScrollArea::vertical().show_rows(
                    ui,
                    card_height + spacing,
                    total_rows,
                    |ui, row_range| {
                        for row_idx in row_range {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = spacing;
                                for col_idx in 0..cols {
                                    let item_idx = row_idx * cols + col_idx;
                                    if item_idx >= filtered.len() {
                                        break;
                                    }
                                    let wallpaper = filtered[item_idx];
                                    let is_selected =
                                        self.selected_wallpapers.contains(&wallpaper.id);
                                    let is_current = self.selected_wallpaper == Some(wallpaper.id);

                                    let (rect, response) = ui.allocate_exact_size(
                                        egui::vec2(card_width, card_height),
                                        egui::Sense::click(),
                                    );
                                    let card_hovered = ui.rect_contains_pointer(rect);
                                    let thumb_rect = egui::Rect::from_min_size(
                                        rect.min,
                                        egui::vec2(card_width, thumb_h),
                                    );

                                    // Context menu (Right-click)
                                    response.context_menu(|ui| {
                                        if ui.button("Set as Wallpaper").clicked() {
                                            assign_req =
                                                Some((wallpaper.id, self.selected_monitor.clone()));
                                            ui.close_menu();
                                        }
                                        if snapshot.monitors.len() > 1 {
                                            ui.menu_button("Set on Specific Monitor…", |ui| {
                                                for (m_idx, mon) in
                                                    snapshot.monitors.iter().enumerate()
                                                {
                                                    let clean =
                                                        mon.device_name.trim_start_matches(r"\\.\");
                                                    let label = if mon.is_primary {
                                                        format!(
                                                            "Monitor {} ({clean} · Primary)",
                                                            m_idx + 1
                                                        )
                                                    } else {
                                                        format!("Monitor {} ({clean})", m_idx + 1)
                                                    };
                                                    if ui.button(label).clicked() {
                                                        self.selected_monitor =
                                                            Some(mon.device_name.clone());
                                                        assign_req = Some((
                                                            wallpaper.id,
                                                            Some(mon.device_name.clone()),
                                                        ));
                                                        ui.close_menu();
                                                    }
                                                }
                                            });
                                        }
                                        let ctx_src = std::path::Path::new(wallpaper.source());
                                        let ctx_is_html_web = ctx_src
                                            .extension()
                                            .and_then(|e| e.to_str())
                                            .is_some_and(|ext| {
                                                ext.eq_ignore_ascii_case("html")
                                                    || ext.eq_ignore_ascii_case("htm")
                                            });
                                        if ctx_is_html_web {
                                            if let Some(web_dir) = ctx_src.parent() {
                                                ui.menu_button("⚡ Web Playback Mode…", |ui| {
                                                    let mut web_cfg = wallpaper_core::SceneUserSettings::load_from_scene_dir(web_dir);
                                                    let can_native = wallpaper_core::scene_pkg::is_desktophut_web_bundle(web_dir);
                                                    let has_baked = web_dir.join("rw_baked.mp4").is_file();
                                                    if ui
                                                        .selectable_label(
                                                            web_cfg.web_render_mode == wallpaper_core::WebRenderMode::Browser,
                                                            "Original (Interactive Web)",
                                                        )
                                                        .clicked()
                                                    {
                                                        web_cfg.web_render_mode = wallpaper_core::WebRenderMode::Browser;
                                                        web_cfg.use_browser_fallback = true;
                                                        let _ = web_cfg.save_to_scene_dir(web_dir);
                                                        assign_req = Some((wallpaper.id, self.selected_monitor.clone()));
                                                        self.notice = "Switched to Original Interactive Web mode.".into();
                                                        ui.close_menu();
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            can_native,
                                                            egui::SelectableLabel::new(
                                                                web_cfg.web_render_mode == wallpaper_core::WebRenderMode::NativeScene,
                                                                "Option B: Native OpenGL (~154 MB)",
                                                            ),
                                                        )
                                                        .on_disabled_hover_text("Available for DesktopHut 2.5D WebGL bundles")
                                                        .clicked()
                                                    {
                                                        web_cfg.web_render_mode = wallpaper_core::WebRenderMode::NativeScene;
                                                        web_cfg.use_browser_fallback = false;
                                                        let _ = web_cfg.save_to_scene_dir(web_dir);
                                                        assign_req = Some((wallpaper.id, self.selected_monitor.clone()));
                                                        self.notice = "Switched to Option B: Native OpenGL 3.3.".into();
                                                        ui.close_menu();
                                                    }
                                                    if ui
                                                        .selectable_label(
                                                            web_cfg.web_render_mode == wallpaper_core::WebRenderMode::BakedVideo,
                                                            if has_baked {
                                                                "Option A: Baked Video (.mp4)"
                                                            } else {
                                                                "Option A: Baked Video (Not baked)"
                                                            },
                                                        )
                                                        .clicked()
                                                    {
                                                        web_cfg.web_render_mode = wallpaper_core::WebRenderMode::BakedVideo;
                                                        web_cfg.use_browser_fallback = false;
                                                        let _ = web_cfg.save_to_scene_dir(web_dir);
                                                        if has_baked {
                                                            assign_req = Some((wallpaper.id, self.selected_monitor.clone()));
                                                            self.notice = "Switched to Option A: Baked Video (.mp4).".into();
                                                        } else {
                                                            self.notice = "Option A selected — click 'Bake to Looping .mp4 (10s)' below.".into();
                                                        }
                                                        ui.close_menu();
                                                    }
                                                    if !has_baked {
                                                        ui.separator();
                                                        if ui
                                                            .button("🎬 Bake to Looping .mp4 (10s)")
                                                            .on_hover_text("Records 10s via Chromium + bundled ffmpeg.exe into rw_baked.mp4")
                                                            .clicked()
                                                        {
                                                            let html = ctx_src.to_path_buf();
                                                            let dir_copy = web_dir.to_path_buf();
                                                            let mut cfg_copy = web_cfg;
                                                            cfg_copy.web_render_mode = wallpaper_core::WebRenderMode::BakedVideo;
                                                            cfg_copy.use_browser_fallback = false;
                                                            let _ = cfg_copy.save_to_scene_dir(&dir_copy);
                                                            self.notice = "Baking web scene to rw_baked.mp4 (~15s)…".into();
                                                            std::thread::spawn(move || {
                                                                let _ = wallpaper_windows::web_player::bake_web_scene_to_mp4(
                                                                    &html, 10, 1920, 1080,
                                                                );
                                                            });
                                                            ui.close_menu();
                                                        }
                                                    }
                                                });
                                            }
                                        }
                                        ui.separator();
                                        if wallpaper.is_effective_vertical() {
                                            if ui.button("Turn Horizontal").clicked() {
                                                rotate_req = Some((
                                                    wallpaper.id,
                                                    wallpaper
                                                        .rotation_for_target_orientation(false),
                                                ));
                                                ui.close_menu();
                                            }
                                        } else if ui.button("Turn Vertical (Auto-Fit)").clicked() {
                                            rotate_req = Some((
                                                wallpaper.id,
                                                wallpaper.rotation_for_target_orientation(true),
                                            ));
                                            ui.close_menu();
                                        }
                                        if ui.button("Rotate 90° Clockwise").clicked() {
                                            let cur = wallpaper.config.video_rotation.unwrap_or(0);
                                            rotate_req = Some((wallpaper.id, (cur + 90) % 360));
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        let fav_ctx_label = if wallpaper.metadata.is_favorite {
                                            "Remove from Favorites"
                                        } else {
                                            "Add to Favorites"
                                        };
                                        if ui.button(fav_ctx_label).clicked() {
                                            fav_req = Some((
                                                wallpaper.id,
                                                !wallpaper.metadata.is_favorite,
                                            ));
                                            ui.close_menu();
                                        }
                                        if ui.button("Run 10s Benchmark").clicked() {
                                            benchmark_req = Some(wallpaper.id);
                                            ui.close_menu();
                                        }
                                        if ui.button("Open File Location").clicked() {
                                            let p = std::path::PathBuf::from(wallpaper.source());
                                            if let Some(f) = p.parent() {
                                                let _ = std::process::Command::new("explorer.exe")
                                                    .arg(f)
                                                    .spawn();
                                            }
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui
                                            .button(
                                                egui::RichText::new("Remove Wallpaper")
                                                    .color(danger_color(&self.theme)),
                                            )
                                            .clicked()
                                        {
                                            remove_prompt_req =
                                                Some((wallpaper.id, wallpaper.title().to_string()));
                                            ui.close_menu();
                                        }
                                    });

                                    let card_playing =
                                        wallpaper_playing_monitors(snapshot, wallpaper.source());
                                    let is_playing = !card_playing.is_empty();

                                    // Borderless 16:9 thumbnail
                                    let thumb_path = wallpaper
                                        .metadata
                                        .thumbnail_path
                                        .as_ref()
                                        .map(std::path::PathBuf::from);
                                    let tex_id = thumb_path
                                        .as_deref()
                                        .and_then(|p| self.get_or_load_texture(p));

                                    if let Some(id) = tex_id {
                                        ui.painter().image(
                                            id,
                                            thumb_rect,
                                            egui::Rect::from_min_max(
                                                egui::pos2(0.0, 0.0),
                                                egui::pos2(1.0, 1.0),
                                            ),
                                            egui::Color32::WHITE,
                                        );
                                    } else {
                                        ui.painter().rect_filled(
                                            thumb_rect,
                                            egui::Rounding::same(8.0),
                                            if self.theme.dark_mode {
                                                egui::Color32::from_rgb(18, 20, 28)
                                            } else {
                                                egui::Color32::from_rgb(214, 222, 234)
                                            },
                                        );
                                    }

                                    let border_color = if is_current || card_hovered {
                                        accent_color(&self.theme)
                                    } else if is_playing {
                                        success_color(&self.theme)
                                    } else {
                                        chip_stroke(&self.theme, false)
                                    };
                                    ui.painter().rect_stroke(
                                        thumb_rect,
                                        egui::Rounding::same(8.0),
                                        egui::Stroke::new(
                                            if is_current || is_playing || card_hovered {
                                                1.5_f32
                                            } else {
                                                1.0_f32
                                            },
                                            border_color,
                                        ),
                                    );

                                    // Flicker-free hover Apply + per-monitor M1/M2 quick-assign pills
                                    let mut apply_btn_clicked = false;
                                    if card_hovered {
                                        let btn_size = egui::vec2(58.0, 26.0);
                                        let btn_rect = egui::Rect::from_min_size(
                                            thumb_rect.max - btn_size - egui::vec2(8.0, 8.0),
                                            btn_size,
                                        );
                                        let apply_btn_resp = ui.interact(
                                            btn_rect,
                                            ui.id().with(("card_apply_btn", wallpaper.id)),
                                            egui::Sense::click(),
                                        );
                                        if apply_btn_resp.clicked() {
                                            assign_req =
                                                Some((wallpaper.id, self.selected_monitor.clone()));
                                            apply_btn_clicked = true;
                                        }
                                        let btn_fill = if apply_btn_resp.hovered() {
                                            accent_color(&self.theme)
                                        } else {
                                            egui::Color32::from_rgba_unmultiplied(15, 18, 28, 230)
                                        };
                                        ui.painter().rect_filled(
                                            btn_rect,
                                            egui::Rounding::same(13.0),
                                            btn_fill,
                                        );
                                        ui.painter().rect_stroke(
                                            btn_rect,
                                            egui::Rounding::same(13.0),
                                            egui::Stroke::new(1.0_f32, accent_color(&self.theme)),
                                        );
                                        ui.painter().text(
                                            btn_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "Apply",
                                            egui::FontId::new(11.5, egui::FontFamily::Proportional),
                                            egui::Color32::WHITE,
                                        );

                                        if snapshot.monitors.len() > 1 {
                                            let pill_w = 30.0;
                                            let pill_gap = 4.0;
                                            let mon_count = snapshot.monitors.len().min(3);
                                            for m_idx in 0..mon_count {
                                                let mon = &snapshot.monitors[mon_count - 1 - m_idx];
                                                let actual_idx = mon_count - 1 - m_idx;
                                                let right_edge = btn_rect.min.x
                                                    - 6.0
                                                    - (m_idx as f32) * (pill_w + pill_gap);
                                                let pill_rect = egui::Rect::from_min_size(
                                                    egui::pos2(right_edge - pill_w, btn_rect.min.y),
                                                    egui::vec2(pill_w, 26.0),
                                                );
                                                let pill_resp = ui.interact(
                                                    pill_rect,
                                                    ui.id().with((
                                                        "card_mon_pill",
                                                        wallpaper.id,
                                                        actual_idx,
                                                    )),
                                                    egui::Sense::click(),
                                                );
                                                if pill_resp.clicked() {
                                                    self.selected_monitor =
                                                        Some(mon.device_name.clone());
                                                    assign_req = Some((
                                                        wallpaper.id,
                                                        Some(mon.device_name.clone()),
                                                    ));
                                                    apply_btn_clicked = true;
                                                }
                                                let pill_fill = if pill_resp.hovered() {
                                                    accent_color(&self.theme)
                                                } else {
                                                    egui::Color32::from_rgba_unmultiplied(
                                                        15, 18, 28, 225,
                                                    )
                                                };
                                                ui.painter().rect_filled(
                                                    pill_rect,
                                                    egui::Rounding::same(13.0),
                                                    pill_fill,
                                                );
                                                ui.painter().rect_stroke(
                                                    pill_rect,
                                                    egui::Rounding::same(13.0),
                                                    egui::Stroke::new(
                                                        1.0_f32,
                                                        egui::Color32::from_rgb(75, 85, 110),
                                                    ),
                                                );
                                                ui.painter().text(
                                                    pill_rect.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    format!("M{}", actual_idx + 1),
                                                    egui::FontId::new(
                                                        10.5,
                                                        egui::FontFamily::Proportional,
                                                    ),
                                                    egui::Color32::WHITE,
                                                );
                                            }
                                        }
                                    }

                                    // Double-click: Instant Apply! Single-click: Open Inspector
                                    if response.double_clicked() {
                                        assign_req =
                                            Some((wallpaper.id, self.selected_monitor.clone()));
                                    } else if response.clicked() && !apply_btn_clicked {
                                        select_req = Some(Some(wallpaper.id));
                                    }

                                    // Multi-selection check indicator only when selected
                                    if is_selected {
                                        let check_rect = egui::Rect::from_min_size(
                                            thumb_rect.min + egui::vec2(6.0, 6.0),
                                            egui::vec2(16.0, 16.0),
                                        );
                                        ui.painter().rect_filled(
                                            check_rect,
                                            egui::Rounding::same(4.0),
                                            accent_color(&self.theme),
                                        );
                                        ui.painter().text(
                                            check_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "✓",
                                            egui::FontId::new(11.0, egui::FontFamily::Proportional),
                                            egui::Color32::WHITE,
                                        );
                                    }

                                    // Clean single-line Title + Metadata below thumbnail (strictly clipped to card)
                                    let title_pos = rect.min + egui::vec2(2.0, thumb_h + 7.0);
                                    let max_title_chars =
                                        ((card_width - 8.0) / 7.2).floor().clamp(14.0, 36.0)
                                            as usize;
                                    let display_title =
                                        compact_wallpaper_title(wallpaper.title(), max_title_chars);
                                    let title_col = primary_text(&self.theme);
                                    let card_painter = ui.painter().with_clip_rect(rect);
                                    let title_galley = card_painter.layout_no_wrap(
                                        display_title,
                                        egui::FontId::new(13.5, egui::FontFamily::Proportional),
                                        title_col,
                                    );
                                    card_painter.galley(title_pos, title_galley, title_col);

                                    let res_part = wallpaper
                                        .metadata
                                        .resolution_category
                                        .as_deref()
                                        .unwrap_or("HD");
                                    let right_part = wallpaper
                                        .metadata
                                        .duration_secs
                                        .map(format_duration)
                                        .or_else(|| wallpaper.metadata.codec.clone())
                                        .unwrap_or_else(|| "Video".to_string());
                                    let meta_str = if is_playing {
                                        format!("{res_part} · {right_part} · Playing")
                                    } else {
                                        format!("{res_part} · {right_part}")
                                    };
                                    let meta_col = if is_playing {
                                        success_color(&self.theme)
                                    } else {
                                        secondary_text(&self.theme)
                                    };
                                    let meta_galley = card_painter.layout_no_wrap(
                                        meta_str,
                                        egui::FontId::new(11.5, egui::FontFamily::Proportional),
                                        meta_col,
                                    );
                                    card_painter.galley(
                                        title_pos + egui::vec2(0.0, 18.0),
                                        meta_galley,
                                        meta_col,
                                    );
                                    if wallpaper.title().chars().count() > max_title_chars {
                                        response.on_hover_text(wallpaper.title());
                                    }
                                }
                            });
                            ui.add_space(spacing);
                        }
                    },
                );
            }
        }

        // Apply queued actions
        if let Some((id, checked)) = toggle_select_req {
            if checked {
                self.selected_wallpapers.insert(id);
            } else {
                self.selected_wallpapers.remove(&id);
            }
        }

        if let Some((id, target_mon)) = assign_req {
            self.send(
                Command::ApplyWallpaper {
                    wallpaper_id: id,
                    monitor: target_mon,
                },
                "Wallpaper assignment requested…",
            );
        }

        if let Some(target) = select_req {
            self.selected_wallpaper = target;
        }

        if let Some((id, rot)) = rotate_req {
            self.send(
                Command::SetWallpaperRotation {
                    wallpaper_id: id,
                    rotation: rot,
                },
                &format!("Rotation updated to {rot}°"),
            );
        }

        if let Some((id, playback_speed_pct, scale_mode, volume, mute)) = playback_req {
            self.send(
                Command::SetWallpaperPlayback {
                    wallpaper_id: id,
                    playback_speed_pct,
                    scale_mode,
                    volume,
                    mute,
                },
                "Updated wallpaper playback settings",
            );
        }

        if let Some(id) = benchmark_req {
            self.send(
                Command::BenchmarkWallpaper {
                    wallpaper_id: id,
                    monitor: self.selected_monitor.clone(),
                },
                "10-second resource benchmark started…",
            );
        }

        if let Some(id) = retry_req {
            self.send(
                Command::RetryProcessing { wallpaper_id: id },
                "Retrying processing…",
            );
        }

        if let Some((id, favorite)) = fav_req {
            self.send(
                Command::SetFavorite {
                    wallpaper_id: id,
                    favorite,
                },
                if favorite {
                    "Added to favorites ⭐"
                } else {
                    "Removed from favorites"
                },
            );
        }

        if let Some((id, title)) = remove_prompt_req {
            self.pending_delete_wallpaper = Some((id, title));
        }

        // Delete Confirmation Modal
        if let Some((del_id, del_title)) = self.pending_delete_wallpaper.clone() {
            let mut close_modal = false;
            let mut confirmed_delete = false;
            egui::Window::new("Remove Wallpaper?")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ui.ctx(), |ui| {
                    ui.label(format!(
                        "Remove \"{del_title}\" from your Rust Wallpaper library?"
                    ));
                    ui.add_space(4.0);
                    ui.small("Original video/media file on your disk will NOT be deleted.");
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            close_modal = true;
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("🗑 Remove").color(egui::Color32::WHITE),
                                )
                                .fill(egui::Color32::from_rgb(220, 60, 60)),
                            )
                            .clicked()
                        {
                            confirmed_delete = true;
                            close_modal = true;
                        }
                    });
                });
            if confirmed_delete {
                if self.selected_wallpaper == Some(del_id) {
                    self.selected_wallpaper = None;
                }
                self.send(
                    Command::RemoveWallpaper {
                        wallpaper_id: del_id,
                    },
                    &format!("Removing '{del_title}' from library…"),
                );
            }
            if close_modal {
                self.pending_delete_wallpaper = None;
            }
        }
    }

    pub(super) fn render_playlists_subtab(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.heading("Wallpaper Playlists");
        ui.label(
            "Combine wallpapers into timed playlists that cycle automatically (e.g. change every 30 minutes).",
        );
        ui.add_space(8.0);

        // Form to create a new playlist
        card_frame(&self.theme).show(ui, |ui| {
            ui.strong("➕ Create New Playlist");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Name:");
                ui.text_edit_singleline(&mut self.new_playlist_name);

                ui.label("Change wallpaper every:");
                let current_mins_text = match self.new_playlist_interval_mins {
                    1 => "1 Minute (Demo / Test)",
                    5 => "5 Minutes",
                    15 => "15 Minutes",
                    30 => "30 Minutes",
                    60 => "1 Hour",
                    120 => "2 Hours",
                    1440 => "24 Hours (Daily)",
                    _ => "Custom",
                };
                egui::ComboBox::from_id_salt("pl_interval_combo")
                    .selected_text(current_mins_text)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.new_playlist_interval_mins,
                            1,
                            "1 Minute (Demo / Test)",
                        );
                        ui.selectable_value(
                            &mut self.new_playlist_interval_mins,
                            5,
                            "5 Minutes",
                        );
                        ui.selectable_value(
                            &mut self.new_playlist_interval_mins,
                            15,
                            "15 Minutes",
                        );
                        ui.selectable_value(
                            &mut self.new_playlist_interval_mins,
                            30,
                            "30 Minutes",
                        );
                        ui.selectable_value(&mut self.new_playlist_interval_mins, 60, "1 Hour");
                        ui.selectable_value(&mut self.new_playlist_interval_mins, 120, "2 Hours");
                        ui.selectable_value(
                            &mut self.new_playlist_interval_mins,
                            1440,
                            "24 Hours (Daily)",
                        );
                    });

                ui.checkbox(&mut self.new_playlist_shuffle, "Shuffle order");

                ui.label("Schedule:");
                egui::ComboBox::from_id_salt("pl_timeslot_combo")
                    .selected_text(self.new_playlist_time_slot.label())
                    .show_ui(ui, |ui| {
                        for slot in wallpaper_core::ScheduleTimeSlot::ALL {
                            ui.selectable_value(&mut self.new_playlist_time_slot, slot, slot.label());
                        }
                    });
            });

            ui.add_space(4.0);
            ui.label(format!(
                "Selected {} wallpapers from library to include in this playlist:",
                self.selected_wallpapers.len()
            ));
            if self.selected_wallpapers.is_empty() {
                ui.small("💡 Tip: Select wallpapers using checkboxes in the 'All Wallpapers' tab, or click 'Select All' below.");
            }

            ui.horizontal(|ui| {
                if ui.button("Select All Library Items").clicked() {
                    for wp in &snapshot.wallpapers {
                        self.selected_wallpapers.insert(wp.id);
                    }
                }
                if ui.button("Clear Selected").clicked() {
                    self.selected_wallpapers.clear();
                }

                let can_save = !self.new_playlist_name.trim().is_empty()
                    && !self.selected_wallpapers.is_empty();
                if ui
                    .add_enabled(can_save, egui::Button::new("💾 Save Playlist"))
                    .clicked()
                {
                    let ids: Vec<WallpaperId> =
                        self.selected_wallpapers.iter().copied().collect();
                    let mut pl = wallpaper_core::WallpaperPlaylist::new(
                        self.new_playlist_name.trim(),
                        ids,
                        (self.new_playlist_interval_mins as u64) * 60,
                        self.new_playlist_shuffle,
                    );
                    pl.time_slot = self.new_playlist_time_slot;
                    self.send(Command::SavePlaylist { playlist: pl }, "Playlist saved!");
                    self.selected_wallpapers.clear();
                    self.new_playlist_name = "My Playlist".into();
                }

                if ui
                    .add_enabled(can_save, egui::Button::new("▶ Save & Start Playing"))
                    .clicked()
                {
                    let ids: Vec<WallpaperId> =
                        self.selected_wallpapers.iter().copied().collect();
                    let mut pl = wallpaper_core::WallpaperPlaylist::new(
                        self.new_playlist_name.trim(),
                        ids,
                        (self.new_playlist_interval_mins as u64) * 60,
                        self.new_playlist_shuffle,
                    );
                    pl.time_slot = self.new_playlist_time_slot;
                    let pl_id = pl.id.clone();
                    self.send(
                        Command::SavePlaylist { playlist: pl },
                        "Playlist saved and started!",
                    );
                    self.active_playlist_id = Some(pl_id.clone());
                    self.active_playlist_index = 0;
                    self.rotation_dirty_until = Some(Instant::now() + Duration::from_secs(2));
                    self.send(
                        Command::SetActivePlaylist {
                            playlist_id: Some(pl_id),
                        },
                        "Playlist rotation enabled",
                    );
                    self.cycle_playlist_wallpaper(snapshot);
                    self.selected_wallpapers.clear();
                    self.new_playlist_name = "My Playlist".into();
                }
            });
        });

        ui.add_space(8.0);
        ui.heading("Saved Playlists");

        if snapshot.playlists.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                ui.heading("No playlists yet");
                ui.label("Select wallpapers using checkboxes and create a playlist above!");
            });
            return;
        }

        let mut delete_req = None;
        let mut start_req = None;

        for playlist in &snapshot.playlists {
            let is_active = self.active_playlist_id.as_deref() == Some(&playlist.id);
            card_frame(&self.theme).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.strong(&playlist.name);
                            if is_active {
                                ui.colored_label(success_color(&self.theme), "▶ Active / Playing");
                            }
                            if playlist.time_slot != wallpaper_core::ScheduleTimeSlot::AllDay {
                                let is_now = playlist.time_slot.is_active_now();
                                ui.colored_label(
                                    if is_now {
                                        accent_color(&self.theme)
                                    } else {
                                        secondary_text(&self.theme)
                                    },
                                    format!(
                                        "{} {}",
                                        playlist.time_slot.short_label(),
                                        if is_now { "• Active Now" } else { "" }
                                    ),
                                );
                            }
                        });
                        let interval_mins = playlist.interval_secs / 60;
                        ui.label(format!(
                            "{} wallpapers • Changes every {} minutes • {}",
                            playlist.wallpaper_ids.len(),
                            interval_mins,
                            if playlist.shuffle {
                                "Shuffle (Random)"
                            } else {
                                "In Order"
                            }
                        ));

                        // Thumbnail strip of wallpapers in playlist
                        ui.horizontal(|ui| {
                            for wp_id in playlist.wallpaper_ids.iter().take(6) {
                                if let Some(wp) =
                                    snapshot.wallpapers.iter().find(|w| &w.id == wp_id)
                                {
                                    let thumb_size = egui::vec2(48.0, 27.0);
                                    let thumb_path = wp
                                        .metadata
                                        .thumbnail_path
                                        .as_ref()
                                        .map(std::path::PathBuf::from);
                                    let tex_id = thumb_path
                                        .as_deref()
                                        .and_then(|p| self.get_or_load_texture(p));
                                    if let Some(id) = tex_id {
                                        ui.add(
                                            egui::Image::new((id, thumb_size))
                                                .max_size(thumb_size)
                                                .rounding(2.0),
                                        );
                                    }
                                }
                            }
                        });
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("🗑 Delete").clicked() {
                            delete_req = Some(playlist.id.clone());
                        }

                        if is_active {
                            if ui.button("⏹ Stop Playlist").clicked() {
                                self.active_playlist_id = None;
                                self.rotation_dirty_until =
                                    Some(Instant::now() + Duration::from_secs(2));
                                self.send(
                                    Command::SetActivePlaylist { playlist_id: None },
                                    "Playlist stopped.",
                                );
                            }
                            if ui.button("⏭ Next Wallpaper").clicked() {
                                self.cycle_playlist_wallpaper(snapshot);
                            }
                        } else if ui.button("▶ Start Playlist").clicked() {
                            start_req = Some(playlist.id.clone());
                        }
                    });
                });
            });
            ui.add_space(4.0);
        }

        if let Some(id) = delete_req {
            if self.active_playlist_id.as_deref() == Some(&id) {
                self.active_playlist_id = None;
                self.rotation_dirty_until = Some(Instant::now() + Duration::from_secs(2));
                self.send(
                    Command::SetActivePlaylist { playlist_id: None },
                    "Playlist cleared",
                );
            }
            self.send(
                Command::DeletePlaylist { playlist_id: id },
                "Deleted playlist",
            );
        }

        if let Some(id) = start_req {
            self.active_playlist_id = Some(id.clone());
            self.active_playlist_index = 0;
            self.rotation_dirty_until = Some(Instant::now() + Duration::from_secs(2));
            self.send(
                Command::SetActivePlaylist {
                    playlist_id: Some(id),
                },
                "Playlist started!",
            );
            self.cycle_playlist_wallpaper(snapshot);
        }
    }

    fn render_scene_creator_subtab(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.heading(self.i18n.t("library.scene_creator_heading"));
        ui.small("Design a procedural live scene with visual presets, colors, effects, and motion, then add it directly to your library.");
        ui.add_space(8.0);

        ui.columns(2, |cols| {
            // Left: live preview canvas
            cols[0].strong("Live Preview");
            cols[0].add_space(4.0);
            let (rect, _) = cols[0].allocate_exact_size(
                egui::vec2(cols[0].available_width().min(460.0), 260.0),
                egui::Sense::hover(),
            );
            let painter = cols[0].painter_at(rect);
            let spec = &self.scene_creator_spec;
            let t = cols[0].input(|i| i.time) as f32 * spec.effect_speed;
            let p_col = spec.primary_color;
            let s_col = spec.secondary_color;
            let scale_rgb = |c: [u8; 3], factor: f32| -> egui::Color32 {
                let b = spec.brightness * spec.contrast * factor;
                egui::Color32::from_rgb(
                    (c[0] as f32 * b).clamp(0.0, 255.0) as u8,
                    (c[1] as f32 * b).clamp(0.0, 255.0) as u8,
                    (c[2] as f32 * b).clamp(0.0, 255.0) as u8,
                )
            };
            painter.rect_filled(rect, 8.0, scale_rgb(s_col, 0.28));
            let primary = scale_rgb(p_col, 0.95);
            match spec.pattern {
                wallpaper_core::ScenePattern::Aurora => {
                    for band in 0..5 {
                        let y_off =
                            ((t * 0.8 + band as f32 * 0.7).sin() * 24.0) * spec.effect_intensity;
                        let cy = rect.top() + rect.height() * (0.28 + band as f32 * 0.12) + y_off;
                        painter.rect_filled(
                            egui::Rect::from_center_size(
                                egui::pos2(rect.center().x, cy),
                                egui::vec2(
                                    rect.width() * 0.92,
                                    22.0 * spec.bloom_intensity.max(0.4),
                                ),
                            ),
                            12.0,
                            egui::Color32::from_rgba_unmultiplied(
                                primary.r(),
                                primary.g(),
                                primary.b(),
                                75,
                            ),
                        );
                    }
                }
                wallpaper_core::ScenePattern::Starfield => {
                    for i in 0..40 {
                        let fx =
                            ((i * 73 % 97) as f32 / 97.0 + t * 0.02 * ((i % 3 + 1) as f32)).fract();
                        let fy = (i * 41 % 89) as f32 / 89.0;
                        let pos = egui::pos2(
                            rect.left() + fx * rect.width(),
                            rect.top() + fy * rect.height(),
                        );
                        painter.circle_filled(pos, 1.5 + (i % 3) as f32 * 0.7, primary);
                    }
                }
                wallpaper_core::ScenePattern::NeonGrid => {
                    let horizon = rect.top() + rect.height() * 0.55;
                    for row in 0..7 {
                        let y = horizon + (row as f32 / 6.0) * rect.height() * 0.42;
                        painter.line_segment(
                            [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                            egui::Stroke::new(1.0_f32, primary),
                        );
                    }
                    for col in 0..10 {
                        let x = rect.left() + (col as f32 / 9.0) * rect.width();
                        painter.line_segment(
                            [
                                egui::pos2(rect.center().x + (x - rect.center().x) * 0.3, horizon),
                                egui::pos2(x, rect.bottom()),
                            ],
                            egui::Stroke::new(1.0_f32, primary),
                        );
                    }
                }
                wallpaper_core::ScenePattern::SunsetGradient => {
                    let sun_pos = egui::pos2(rect.center().x, rect.center().y + (t.sin() * 4.0));
                    painter.circle_filled(
                        sun_pos,
                        48.0 * spec.bloom_intensity.clamp(0.6, 1.5),
                        primary,
                    );
                }
                wallpaper_core::ScenePattern::MinimalPulse => {
                    let pulse = 1.0 + (t * 1.5).sin() * 0.15 * spec.effect_intensity;
                    painter.circle_filled(rect.center(), 56.0 * pulse, primary);
                }
                wallpaper_core::ScenePattern::AudioVisualizer => {
                    let bar_count = 16usize;
                    let pad_x = 16.0;
                    let usable_w = (rect.width() - pad_x * 2.0).max(32.0);
                    let gap = 4.0;
                    let bar_w =
                        ((usable_w - gap * (bar_count as f32 - 1.0)) / bar_count as f32).max(2.0);
                    let base_y = rect.bottom() - 18.0;
                    let max_h = (rect.height() - 42.0).max(20.0);
                    for i in 0..bar_count {
                        let level = if let Some(&band) = snapshot.audio_bands.get(i) {
                            (band as f32 / 255.0).max(0.08)
                        } else {
                            let wave = (t * 3.2 + i as f32 * 0.55).sin() * 0.5 + 0.5;
                            (0.15 + wave * 0.75 * spec.effect_intensity.clamp(0.2, 1.5))
                                .clamp(0.08, 1.0)
                        };
                        let h = max_h * level;
                        let x = rect.left() + pad_x + i as f32 * (bar_w + gap);
                        let bar_rect = egui::Rect::from_min_max(
                            egui::pos2(x, base_y - h),
                            egui::pos2(x + bar_w, base_y),
                        );
                        painter.rect_filled(bar_rect, 3.0, primary);
                    }
                }
            }
            cols[0]
                .ctx()
                .request_repaint_after(Duration::from_millis(40));

            // Right: controls
            cols[1].horizontal(|ui| {
                ui.label("Title:");
                ui.text_edit_singleline(&mut self.scene_creator_spec.title);
            });
            cols[1].horizontal_wrapped(|ui| {
                ui.small("Pattern:");
                for pat in wallpaper_core::ScenePattern::ALL {
                    if ui
                        .selectable_label(self.scene_creator_spec.pattern == pat, pat.label())
                        .clicked()
                    {
                        self.scene_creator_spec.pattern = pat;
                    }
                }
            });
            cols[1].horizontal(|ui| {
                ui.small("Primary:");
                ui.color_edit_button_srgb(&mut self.scene_creator_spec.primary_color);
                ui.small("Secondary:");
                ui.color_edit_button_srgb(&mut self.scene_creator_spec.secondary_color);
            });
            cols[1].add(
                egui::Slider::new(&mut self.scene_creator_spec.brightness, 0.3..=2.0)
                    .text("Brightness"),
            );
            cols[1].add(
                egui::Slider::new(&mut self.scene_creator_spec.contrast, 0.5..=2.0)
                    .text("Contrast"),
            );
            cols[1].add(
                egui::Slider::new(&mut self.scene_creator_spec.bloom_intensity, 0.0..=2.0)
                    .text("Bloom"),
            );
            cols[1].add(
                egui::Slider::new(&mut self.scene_creator_spec.effect_speed, 0.25..=2.5)
                    .text("Motion Speed"),
            );
            cols[1].add(
                egui::Slider::new(&mut self.scene_creator_spec.effect_intensity, 0.0..=2.0)
                    .text("Effect Intensity"),
            );
            cols[1].checkbox(
                &mut self.scene_creator_spec.parallax_enabled,
                "Cursor Parallax",
            );
            cols[1].horizontal(|ui| {
                ui.checkbox(
                    &mut self.scene_creator_spec.include_clock,
                    "Include Live Clock",
                );
                ui.checkbox(
                    &mut self.scene_creator_spec.audio_reactive,
                    "Audio Reactive",
                );
            });
            cols[1].add_space(6.0);
            if cols[1]
                .add_enabled(
                    snapshot.connected,
                    egui::Button::new("✨ Create & Add to Library"),
                )
                .clicked()
            {
                self.send(
                    Command::CreateCustomScene {
                        spec: self.scene_creator_spec.clone(),
                    },
                    "Creating custom scene wallpaper…",
                );
                self.library_subtab = LibrarySubtab::Wallpapers;
            }
        });
    }

    fn render_health_subtab(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.horizontal(|ui| {
            ui.heading(self.i18n.t("library.health_heading"));
            if ui
                .add_enabled(
                    snapshot.connected,
                    egui::Button::new(self.i18n.t("library.health_refresh")),
                )
                .clicked()
            {
                self.send(Command::GetHealthIssues, "Scanning wallpaper health…");
            }
        });
        ui.small("Inspect missing files, failed metadata extraction, or player errors and repair them in place.");
        ui.add_space(8.0);

        if snapshot.health_issues.is_empty() {
            ui.colored_label(
                success_color(&self.theme),
                format!("✓ {}", self.i18n.t("library.health_ok")),
            );
            return;
        }

        for issue in &snapshot.health_issues {
            card_frame(&self.theme).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let kind_label = match issue.kind {
                        wallpaper_protocol::HealthIssueKind::MissingFile => "Missing File",
                        wallpaper_protocol::HealthIssueKind::ProcessingFailed => {
                            "Processing Failed"
                        }
                        wallpaper_protocol::HealthIssueKind::PlayerFault => "Player Fault",
                    };
                    ui.colored_label(warning_color(&self.theme), format!("[{kind_label}]"));
                    ui.strong(&issue.title);
                });
                ui.small(&issue.reason);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.small_button("Retry").clicked() {
                        self.send(
                            Command::RetryWallpaper {
                                wallpaper_id: issue.wallpaper_id,
                                monitor: issue.monitor.clone(),
                            },
                            "Retrying wallpaper…",
                        );
                    }
                    if let Some(id) = issue.wallpaper_id {
                        if ui.small_button("Locate Missing File…").clicked() {
                            if let Some(path) = rfd::FileDialog::new().pick_file() {
                                self.send(
                                    Command::RepairWallpaperPath {
                                        wallpaper_id: id,
                                        new_path: path.display().to_string(),
                                    },
                                    "Updating wallpaper file path…",
                                );
                            }
                        }
                        if ui.small_button("Reset Settings").clicked() {
                            self.send(
                                Command::ResetWallpaperSettings { wallpaper_id: id },
                                "Reset wallpaper settings to defaults.",
                            );
                        }
                    }
                });
            });
            ui.add_space(4.0);
        }
    }
}
