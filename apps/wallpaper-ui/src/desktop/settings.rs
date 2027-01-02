use super::*;

fn open_folder(path: Option<std::path::PathBuf>) {
    let Some(path) = path else {
        return;
    };
    let _ = std::fs::create_dir_all(&path);
    let _ = std::process::Command::new(wallpaper_windows::system_tool("explorer.exe"))
        .arg(path)
        .spawn();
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

/// The collapsible groups that make up the Settings page.
///
/// Each variant maps 1:1 to a `settings_*` body method on [`DesktopApp`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsSection {
    Language,
    Connection,
    Updates,
    Diagnostics,
    Performance,
    Automation,
    Quality,
    Comparison,
    Rotation,
    Audio,
    Hotkeys,
    Startup,
    DesktopIcons,
    Backup,
    AutomationRules,
    Transitions,
    Accessibility,
    Visualizer,
    About,
}

impl SettingsSection {
    pub(super) const ALL: &'static [SettingsSection] = &[
        SettingsSection::Language,
        SettingsSection::Connection,
        SettingsSection::Updates,
        SettingsSection::Diagnostics,
        SettingsSection::Performance,
        SettingsSection::Automation,
        SettingsSection::Quality,
        SettingsSection::Comparison,
        SettingsSection::Rotation,
        SettingsSection::Audio,
        SettingsSection::Hotkeys,
        SettingsSection::Startup,
        SettingsSection::DesktopIcons,
        SettingsSection::Backup,
        SettingsSection::AutomationRules,
        SettingsSection::Transitions,
        SettingsSection::Accessibility,
        SettingsSection::Visualizer,
        SettingsSection::About,
    ];

    /// Stable id used for persistence and filter matching.
    pub(super) fn id(self) -> &'static str {
        match self {
            SettingsSection::Language => "language",
            SettingsSection::Connection => "connection",
            SettingsSection::Updates => "updates",
            SettingsSection::Diagnostics => "diagnostics",
            SettingsSection::Performance => "performance",
            SettingsSection::Automation => "automation",
            SettingsSection::Quality => "quality",
            SettingsSection::Comparison => "comparison",
            SettingsSection::Rotation => "rotation",
            SettingsSection::Audio => "audio",
            SettingsSection::Hotkeys => "hotkeys",
            SettingsSection::Startup => "startup",
            SettingsSection::DesktopIcons => "desktop_icons",
            SettingsSection::Backup => "backup",
            SettingsSection::AutomationRules => "automation_rules",
            SettingsSection::Transitions => "transitions",
            SettingsSection::Accessibility => "accessibility",
            SettingsSection::Visualizer => "visualizer",
            SettingsSection::About => "about",
        }
    }

    /// Human readable title shown in the collapsible header.
    pub(super) fn title(self) -> &'static str {
        match self {
            SettingsSection::Language => "Language & Translations",
            SettingsSection::Connection => "Connection & Daemon",
            SettingsSection::Updates => "Software Updates",
            SettingsSection::Diagnostics => "Diagnostics & Storage Cleanup",
            SettingsSection::Performance => "Performance Profile",
            SettingsSection::Automation => "Playback Automation",
            SettingsSection::Quality => "Quality & Resource Budgets",
            SettingsSection::Comparison => "Profile Comparison",
            SettingsSection::Rotation => "Rotation & Playlists",
            SettingsSection::Audio => "Audio & Ambient Sound",
            SettingsSection::Hotkeys => "Global Keyboard Hotkeys",
            SettingsSection::Startup => "Startup & Autostart",
            SettingsSection::DesktopIcons => "Desktop Icons",
            SettingsSection::Backup => "Backup & Restore",
            SettingsSection::AutomationRules => "Automation Rules",
            SettingsSection::Transitions => "Transitions",
            SettingsSection::Accessibility => "Accessibility",
            SettingsSection::Visualizer => "Audio Visualizer & Accent Sync",
            SettingsSection::About => "About",
        }
    }

    /// Short blurb shown under the section title.
    pub(super) fn subtitle(self) -> &'static str {
        match self {
            SettingsSection::Language => "Interface language and translations",
            SettingsSection::Connection => "Daemon status, logs and shutdown",
            SettingsSection::Updates => "Check GitHub Releases for new versions",
            SettingsSection::Diagnostics => "Memory, GPU footprint and cleanup tools",
            SettingsSection::Performance => "Eco, balanced, performance or custom",
            SettingsSection::Automation => "Pause rules for fullscreen, lock and battery",
            SettingsSection::Quality => "FPS, cache, VRAM and scaling quality",
            SettingsSection::Comparison => "Benchmark two profiles side by side",
            SettingsSection::Rotation => "Auto-cycle wallpapers on a timer",
            SettingsSection::Audio => "Master volume and mute for ambient sound",
            SettingsSection::Hotkeys => "Alt + key shortcuts that work anywhere",
            SettingsSection::Startup => "Launch automatically with Windows",
            SettingsSection::DesktopIcons => "Hide or auto-hide Windows icons",
            SettingsSection::Backup => "Export and restore your setup",
            SettingsSection::AutomationRules => "Per-app playback rules",
            SettingsSection::Transitions => "How wallpapers fade into each other",
            SettingsSection::Accessibility => "Motion, contrast and quick pause",
            SettingsSection::Visualizer => "Reactive scenes and UI accent tinting",
            SettingsSection::About => "Version and project information",
        }
    }

    /// Category used to keep the Settings filter bar compact.
    pub(super) fn category(self) -> &'static str {
        match self {
            SettingsSection::Language
            | SettingsSection::Updates
            | SettingsSection::Backup
            | SettingsSection::About => "general",
            SettingsSection::Performance
            | SettingsSection::Automation
            | SettingsSection::Quality
            | SettingsSection::Comparison
            | SettingsSection::Rotation
            | SettingsSection::Transitions
            | SettingsSection::AutomationRules => "playback",
            SettingsSection::Audio | SettingsSection::Hotkeys | SettingsSection::Visualizer => {
                "audio_input"
            }
            SettingsSection::Connection
            | SettingsSection::Diagnostics
            | SettingsSection::Startup
            | SettingsSection::DesktopIcons
            | SettingsSection::Accessibility => "system",
        }
    }

    /// Icon shown in the collapsible header.
    pub(super) fn icon(self) -> icons::Icon {
        match self {
            SettingsSection::Language => icons::Icon::Globe,
            SettingsSection::Connection => icons::Icon::Bolt,
            SettingsSection::Updates => icons::Icon::ArrowUp,
            SettingsSection::Diagnostics => icons::Icon::Chart,
            SettingsSection::Performance => icons::Icon::Bolt,
            SettingsSection::Automation => icons::Icon::Sliders,
            SettingsSection::Quality => icons::Icon::Chart,
            SettingsSection::Comparison => icons::Icon::Layers,
            SettingsSection::Rotation => icons::Icon::Refresh,
            SettingsSection::Audio => icons::Icon::Mic,
            SettingsSection::Hotkeys => icons::Icon::Keyboard,
            SettingsSection::Startup => icons::Icon::Power,
            SettingsSection::DesktopIcons => icons::Icon::Monitor,
            SettingsSection::Backup => icons::Icon::Layers,
            SettingsSection::AutomationRules => icons::Icon::Sliders,
            SettingsSection::Transitions => icons::Icon::Refresh,
            SettingsSection::Accessibility => icons::Icon::Sun,
            SettingsSection::Visualizer => icons::Icon::Chart,
            SettingsSection::About => icons::Icon::Info,
        }
    }
}

/// Renders a collapsible Settings group and persists its open/closed state.
///
/// This is a free function rather than a method so the body closure can borrow
/// the app mutably while the shared open/closed map is reached through an
/// independent `Rc` handle.
fn render_settings_section<F>(
    app: &mut DesktopApp,
    ui: &mut egui::Ui,
    section: SettingsSection,
    badge: Option<&str>,
    body: F,
) where
    F: FnOnce(&mut egui::Ui, &mut DesktopApp),
{
    let state = std::rc::Rc::clone(&app.settings_sections);
    let theme = app.theme.clone();
    let default_open = matches!(
        section,
        SettingsSection::Language
            | SettingsSection::Connection
            | SettingsSection::Performance
            | SettingsSection::Quality
    );
    let mut open = state
        .borrow()
        .get(section.id())
        .copied()
        .unwrap_or(default_open);

    // Auto-expand matching sections while actively searching so hits are immediately visible.
    if !app.settings_search.trim().is_empty() {
        open = true;
    }

    ui_kit::collapsible_section(
        ui,
        section.id(),
        section.icon(),
        section.title(),
        Some(section.subtitle()),
        badge,
        &mut open,
        &theme,
        |body_ui| body(body_ui, app),
    );

    if app.settings_search.trim().is_empty() {
        state.borrow_mut().insert(section.id().to_string(), open);
    }
    ui.add_space(6.0);
}

impl DesktopApp {
    /// Returns `true` when the given Settings group passes the active filter.
    fn settings_section_visible(&self, section: SettingsSection) -> bool {
        if !self.settings_filter.is_empty() && self.settings_filter != section.category() {
            return false;
        }
        let needle = self.settings_search.trim().to_lowercase();
        if needle.is_empty() {
            return true;
        }
        let haystack = format!(
            "{} {} {} {}",
            section.title(),
            section.subtitle(),
            section.id().replace('_', " "),
            section.category().replace('_', " "),
        )
        .to_lowercase();
        haystack.contains(&needle)
    }

    /// Renders the compact group filter bar (5 category chips + search + expand/collapse).
    fn render_settings_filter(&mut self, ui: &mut egui::Ui) {
        let options: Vec<(String, String)> = vec![
            ("all".to_string(), "All".to_string()),
            ("general".to_string(), "General".to_string()),
            ("playback".to_string(), "Playback".to_string()),
            ("audio_input".to_string(), "Audio & Input".to_string()),
            ("system".to_string(), "System".to_string()),
        ];

        ui.horizontal_wrapped(|ui| {
            let picked = ui_kit::filter_bar(ui, &options, &self.settings_filter, &self.theme);
            if let Some(id) = picked {
                self.settings_filter = if id == "all" { String::new() } else { id };
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("Collapse all")
                    .on_hover_text("Collapse every Settings group")
                    .clicked()
                {
                    let mut map = self.settings_sections.borrow_mut();
                    for s in SettingsSection::ALL {
                        map.insert(s.id().to_string(), false);
                    }
                }
                if ui
                    .small_button("Expand all")
                    .on_hover_text("Expand every Settings group")
                    .clicked()
                {
                    let mut map = self.settings_sections.borrow_mut();
                    for s in SettingsSection::ALL {
                        map.insert(s.id().to_string(), true);
                    }
                }
            });
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let mut search = std::mem::take(&mut self.settings_search);
            ui_kit::search_field(ui, &mut search, "Search settings…", &self.theme);
            self.settings_search = search;

            let visible = SettingsSection::ALL
                .iter()
                .filter(|s| self.settings_section_visible(**s))
                .count();
            if visible < SettingsSection::ALL.len() {
                ui_kit::hint_text(
                    ui,
                    &format!("Showing {visible} of {} groups", SettingsSection::ALL.len()),
                    &self.theme,
                );
            }
        });
    }

    pub(super) fn render_settings(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        egui::ScrollArea::vertical()
            .id_salt("settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // --- Page header -------------------------------------------------------
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(self.i18n.t("settings.heading"))
                            .size(21.0)
                            .strong()
                            .color(primary_text(&self.theme)),
                    );
                    ui.label(
                        egui::RichText::new("Tune playback, performance and system integration.")
                            .size(11.5)
                            .color(secondary_text(&self.theme)),
                    );
                });
                ui.add_space(8.0);

                // --- Filter bar --------------------------------------------------------
                self.render_settings_filter(ui);
                ui.add_space(8.0);

                let visible_count = SettingsSection::ALL
                    .iter()
                    .filter(|s| self.settings_section_visible(**s))
                    .count();
                if visible_count == 0 {
                    ui_kit::empty_state(
                        ui,
                        icons::Icon::Search,
                        "No matching settings",
                        "Try a different keyword or switch the category filter back to All.",
                        &self.theme,
                    );
                    ui.add_space(6.0);
                    ui.vertical_centered(|ui| {
                        if ui.button("Clear filters").clicked() {
                            self.settings_filter.clear();
                            self.settings_search.clear();
                        }
                    });
                    return;
                }

                let lang_badge = self.i18n.current_code().to_uppercase();
                let conn_badge = if snapshot.connected {
                    "Online"
                } else {
                    "Offline"
                };
                let update_badge = self
                    .update_result
                    .as_ref()
                    .filter(|r| r.update_available)
                    .map(|r| format!("v{} available", r.latest.version));
                let profile_badge = format!("{:?}", snapshot.profile);
                let fps_badge = snapshot
                    .target_fps
                    .map(|fps| format!("{fps} FPS"))
                    .unwrap_or_else(|| "Uncapped".into());
                let rules_badge = (!snapshot.automation_rules.is_empty())
                    .then(|| format!("{} rules", snapshot.automation_rules.len()));
                let version_badge = format!("v{}", env!("CARGO_PKG_VERSION"));

                // Language & Translations (built-in + auto-discovered external locales/*.json)
                if self.settings_section_visible(SettingsSection::Language) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Language,
                        Some(&lang_badge),
                        |ui, app: &mut Self| {
                            ui.small(app.i18n.t("settings.language_desc"));
                            ui.add_space(6.0);
                            let available = app.i18n.available_locales();
                            let current_code = app.i18n.current_code().to_string();
                            let current_label = app
                                .i18n
                                .current_meta()
                                .map(|m| format!("{} ({})", m.native_name, m.name))
                                .unwrap_or_else(|| current_code.clone());
                            let mut chosen_code: Option<String> = None;
                            ui.horizontal_wrapped(|ui| {
                                ui.label(app.i18n.t("settings.language_label"));
                                egui::ComboBox::from_id_salt("ui_language_selector")
                                    .selected_text(current_label)
                                    .show_ui(ui, |ui| {
                                        for loc in &available {
                                            let label =
                                                format!("{} ({})", loc.native_name, loc.name);
                                            if ui
                                                .selectable_label(loc.code == current_code, label)
                                                .clicked()
                                            {
                                                chosen_code = Some(loc.code.clone());
                                            }
                                        }
                                    });
                                if ui.button(app.i18n.t("settings.reload_locales")).clicked() {
                                    let count = app.i18n.reload_external();
                                    app.notice = format!(
                        "Reloaded translations ({} languages available, {count} external).",
                        app.i18n.available_locales().len()
                    );
                                }
                                if ui
                                    .button(app.i18n.t("settings.open_locales_folder"))
                                    .clicked()
                                {
                                    let user_locales = std::env::var_os("LOCALAPPDATA")
                                        .or_else(|| std::env::var_os("APPDATA"))
                                        .map(|d| {
                                            std::path::PathBuf::from(d)
                                                .join("RustWallpaper")
                                                .join("locales")
                                        });
                                    open_folder(user_locales);
                                }
                            });
                            if let Some(code) = chosen_code {
                                if app.i18n.set_language(&code) {
                                    configure_fonts(ui.ctx(), &code);
                                    app.save_prefs();
                                    app.notice = format!("Language switched to {code}.");
                                }
                            }
                        },
                    );
                }

                if self.settings_section_visible(SettingsSection::Connection) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Connection,
                        Some(conn_badge),
                        |ui, app: &mut Self| app.settings_connection(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Updates) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Updates,
                        update_badge.as_deref(),
                        |ui, app: &mut Self| app.settings_updates(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Diagnostics) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Diagnostics,
                        None,
                        |ui, app: &mut Self| app.settings_diagnostics(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Performance) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Performance,
                        Some(&profile_badge),
                        |ui, app: &mut Self| app.settings_performance(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Automation) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Automation,
                        None,
                        |ui, app: &mut Self| app.settings_automation(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Quality) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Quality,
                        Some(&fps_badge),
                        |ui, app: &mut Self| app.settings_quality(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Comparison) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Comparison,
                        None,
                        |ui, app: &mut Self| app.settings_comparison(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Rotation) {
                    let rot_badge = if self.auto_cycle_enabled { "On" } else { "Off" };
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Rotation,
                        Some(rot_badge),
                        |ui, app: &mut Self| app.settings_rotation(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Audio) {
                    let audio_badge = format!("{}%", self.master_volume);
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Audio,
                        Some(&audio_badge),
                        |ui, app: &mut Self| app.settings_audio(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Hotkeys) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Hotkeys,
                        None,
                        |ui, app: &mut Self| app.settings_hotkeys(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Startup) {
                    let boot_badge = if self.autostart_enabled { "On" } else { "Off" };
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Startup,
                        Some(boot_badge),
                        |ui, app: &mut Self| app.settings_startup(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::DesktopIcons) {
                    let icons_badge = if snapshot.desktop_icons_hidden {
                        "Hidden"
                    } else {
                        "Shown"
                    };
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::DesktopIcons,
                        Some(icons_badge),
                        |ui, app: &mut Self| app.settings_desktop_icons(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Backup) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Backup,
                        None,
                        |ui, app: &mut Self| app.settings_backup(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::AutomationRules) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::AutomationRules,
                        rules_badge.as_deref(),
                        |ui, app: &mut Self| app.settings_automation_rules(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Transitions) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Transitions,
                        None,
                        |ui, app: &mut Self| app.settings_transitions(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Accessibility) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Accessibility,
                        None,
                        |ui, app: &mut Self| app.settings_accessibility(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::Visualizer) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::Visualizer,
                        None,
                        |ui, app: &mut Self| app.settings_visualizer(ui, snapshot),
                    );
                }
                if self.settings_section_visible(SettingsSection::About) {
                    render_settings_section(
                        self,
                        ui,
                        SettingsSection::About,
                        Some(&version_badge),
                        |ui, app: &mut Self| app.settings_about(ui, snapshot),
                    );
                }
            });
    }

    /// Body of the `Connection` Settings group.
    fn settings_connection(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.horizontal(|ui| {
            if snapshot.connected {
                ui_kit::status_pill(
                    ui,
                    ui_kit::Status::Ok,
                    self.i18n.t("settings.connected_daemon"),
                    &self.theme,
                );
            } else {
                ui_kit::status_pill(
                    ui,
                    ui_kit::Status::Error,
                    self.i18n.t("settings.disconnected"),
                    &self.theme,
                );
            }
        });
        if let Some(error) = &snapshot.last_error {
            ui.colored_label(danger_color(&self.theme), error);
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
    }

    /// Body of the `Updates` Settings group.
    fn settings_updates(&mut self, ui: &mut egui::Ui, _snapshot: &Snapshot) {
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Current version:").color(secondary_text(&self.theme)),
                );
                egui::Frame::none()
                    .fill(badge_fill(&self.theme))
                    .stroke(egui::Stroke::new(1.0_f32, chip_stroke(&self.theme, false)))
                    .rounding(egui::Rounding::same(6.0))
                    .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .strong()
                                .color(primary_text(&self.theme)),
                        );
                    });
            });

            ui.add_space(4.0);
            let update_snapshot = self.update_result.clone();
            match &self.update_status {
                UpdateUiState::Idle => {
                    ui.label(
                        egui::RichText::new("Status: Not checked yet.")
                            .color(secondary_text(&self.theme)),
                    );
                }
                UpdateUiState::Checking { .. } => {
                    ui.label(
                        egui::RichText::new("Status: Checking GitHub Releases for updates…")
                            .color(secondary_text(&self.theme)),
                    );
                }
                UpdateUiState::UpToDate => {
                    ui.label(
                        egui::RichText::new("Status: You are up to date.")
                            .color(success_color(&self.theme)),
                    );
                }
                UpdateUiState::UpdateAvailable => {
                    let ver = update_snapshot
                        .as_ref()
                        .map(|r| r.latest.version.as_str())
                        .unwrap_or("?");
                    ui.label(
                        egui::RichText::new(format!("Status: Update v{ver} is available!"))
                            .strong()
                            .color(warning_color(&self.theme)),
                    );
                }
                UpdateUiState::Downloading => {
                    ui.label(
                        egui::RichText::new("Status: Downloading update installer…")
                            .color(accent_color(&self.theme)),
                    );
                }
                UpdateUiState::Installing => {
                    ui.label(
                        egui::RichText::new("Status: Launching installer and closing app…")
                            .color(accent_color(&self.theme)),
                    );
                }
                UpdateUiState::Error => {
                    let msg = self
                        .update_error
                        .as_deref()
                        .unwrap_or("Unknown update error");
                    ui.label(
                        egui::RichText::new(format!("Status: {msg}"))
                            .color(danger_color(&self.theme)),
                    );
                }
            }

            if let Some(ref result) = update_snapshot {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!(
                        "Latest release: v{} ({})",
                        result.latest.version, result.latest.tag_name
                    ))
                    .color(primary_text(&self.theme)),
                );
                let notes = result.latest.release_notes.trim();
                if !notes.is_empty() {
                    let summary: String = notes.lines().take(6).collect::<Vec<_>>().join("\n");
                    let truncated = if summary.chars().count() > 400 {
                        let mut s: String = summary.chars().take(399).collect();
                        s.push('…');
                        s
                    } else if notes.lines().count() > 6 {
                        format!("{summary}\n…")
                    } else {
                        summary
                    };
                    subtle_frame(&self.theme).show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(truncated)
                                .small()
                                .color(secondary_text(&self.theme)),
                        );
                    });
                }
            }

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let busy = self.update_checking || self.update_downloading;
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new(
                            egui::RichText::new(if self.update_checking {
                                "Checking…"
                            } else {
                                "Check for Updates"
                            })
                            .color(primary_text(&self.theme)),
                        )
                        .fill(chip_fill(&self.theme, false))
                        .stroke(egui::Stroke::new(1.0_f32, chip_stroke(&self.theme, false))),
                    )
                    .clicked()
                {
                    self.start_update_check(true);
                }

                if let Some(ref result) = update_snapshot {
                    if result.update_available {
                        if let Some(ref asset_url) = result.latest.setup_asset_url {
                            let accent = accent_color(&self.theme);
                            if ui
                                .add_enabled(
                                    !busy,
                                    egui::Button::new(
                                        egui::RichText::new(if self.update_downloading {
                                            "Downloading…"
                                        } else {
                                            "Download & Update Now"
                                        })
                                        .strong()
                                        .color(accent),
                                    )
                                    .fill(soft_accent(&self.theme))
                                    .stroke(egui::Stroke::new(1.0_f32, accent)),
                                )
                                .clicked()
                            {
                                self.start_update_download_and_install(asset_url.clone());
                            }
                        }
                    }

                    let html_url = result.latest.html_url.trim();
                    if !html_url.is_empty()
                        && wallpaper_core::updater::is_allowed_update_url(html_url)
                        && ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("Open Release Page")
                                        .color(primary_text(&self.theme)),
                                )
                                .fill(chip_fill(&self.theme, false))
                                .stroke(egui::Stroke::new(
                                    1.0_f32,
                                    chip_stroke(&self.theme, false),
                                )),
                            )
                            .clicked()
                    {
                        let _ = std::process::Command::new(wallpaper_windows::system_tool(
                            "explorer.exe",
                        ))
                        .arg(html_url)
                        .spawn();
                    }
                }
            });
        });
    }

    /// Body of the `Diagnostics` Settings group.
    fn settings_diagnostics(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.vertical(|ui| {
        #[cfg(windows)]
        let ui_ram_bytes = wallpaper_windows::get_current_process_ram_bytes();
        #[cfg(not(windows))]
        let ui_ram_bytes = 0_u64;
        let players_ram_bytes: u64 = snapshot.players.iter().map(|p| p.memory_bytes).sum();
        let players_gpu_tex_bytes: u64 = snapshot
            .players
            .iter()
            .map(|p| p.estimated_gpu_texture_bytes)
            .sum();
        let players_gpu_fb_bytes: u64 = snapshot
            .players
            .iter()
            .map(|p| p.estimated_gpu_framebuffer_bytes)
            .sum();

        ui.columns(4, |cols| {
            cols[0].small("Daemon RAM (Measured)");
            cols[0].strong(format_file_size(snapshot.daemon_ram_bytes));

            cols[1].small("UI RAM (Measured)");
            cols[1].strong(format_file_size(ui_ram_bytes));

            cols[2].small("Players RAM (Measured)");
            let budget_suffix = snapshot
                .total_ram_budget_mb
                .map(|b| format!(" / {b} MB"))
                .unwrap_or_default();
            cols[2].strong(format!(
                "{}{}",
                format_file_size(players_ram_bytes),
                budget_suffix
            ));

            cols[3].small("GPU Cost (Estimated)");
            cols[3].strong(format!(
                "Tex {} · FB {}",
                format_file_size(players_gpu_tex_bytes + self.current_cache_bytes as u64),
                format_file_size(players_gpu_fb_bytes)
            ));
        });

        if !snapshot.players.is_empty() {
            ui.add_space(6.0);
            ui.small("Per-Wallpaper Resource Breakdown:");
            egui::Grid::new("per_wallpaper_diag_grid")
                .striped(true)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    ui.small("Display");
                    ui.small("Renderer");
                    ui.small("RAM (Meas.)");
                    ui.small("CPU (Meas.)");
                    ui.small("FPS (Meas.)");
                    ui.small("GPU Tex (Est.)");
                    ui.small("Framebuffer (Est.)");
                    ui.small("Adaptive");
                    ui.end_row();

                    for p in &snapshot.players {
                        ui.label(p.monitor.trim_start_matches(r"\\.\"));
                        ui.label(if p.renderer.is_empty() {
                            &p.active_decoder
                        } else {
                            &p.renderer
                        });
                        ui.label(format_file_size(p.memory_bytes));
                        ui.label(format!("{:.1}%", p.cpu_percent));
                        ui.label(
                            p.measured_fps
                                .map(|f| format!("{f:.1}"))
                                .unwrap_or_else(|| "—".into()),
                        );
                        ui.label(format_file_size(p.estimated_gpu_texture_bytes));
                        ui.label(format_file_size(p.estimated_gpu_framebuffer_bytes));
                        if p.adaptive_throttled {
                            ui.colored_label(
                                warning_color(&self.theme),
                                format!(
                                    "{} FPS",
                                    p.effective_fps_cap.unwrap_or(30)
                                ),
                            )
                            .on_hover_text(
                                p.adaptive_reason
                                    .as_deref()
                                    .unwrap_or("Per-monitor adaptive throttle"),
                            );
                        } else {
                            ui.small("Normal");
                        }
                        ui.end_row();
                    }
                });
        }

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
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
            if ui
                .add_enabled(
                    snapshot.connected,
                    egui::Button::new("Export Diagnostics / Support Bundle (.zip)…"),
                )
                .on_hover_text("Export logs, configuration, and system diagnostics into a ZIP bundle")
                .clicked()
            {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("rustwallpaper-diagnostics.zip")
                    .add_filter("ZIP Archive", &["zip"])
                    .save_file()
                {
                    self.send(
                        Command::ExportDiagnosticsBundle {
                            output_path: path.display().to_string(),
                        },
                        "Exporting diagnostics bundle…",
                    );
                }
            }
            ui.small("Tip: Minimizing to Tray also flushes all UI GPU textures automatically.");
        });
    });
    }

    /// Body of the `Performance` Settings group.
    fn settings_performance(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.horizontal(|ui| {
            for (profile, label) in [
                (PerformanceProfile::Eco, "Eco (Aggressive)"),
                (PerformanceProfile::Balanced, "Balanced (Recommended)"),
                (PerformanceProfile::Performance, "Performance (High Uptime)"),
                (PerformanceProfile::Custom, "Custom (Manual Tuning)"),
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
    }

    /// Body of the `Automation` Settings group.
    fn settings_automation(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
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
        automation_changed |= ui
        .checkbox(
            &mut automation.adaptive_resource_mode,
            "Adaptive Resource Mode (lower FPS & scene render scale on battery, busy apps, or frame drops)",
        )
        .on_hover_text(
            "Reduces FPS and scene render scale under pressure instead of pausing outright, then restores quality after cooldown.",
        )
        .changed();
        if snapshot.adaptive_active {
            ui.colored_label(
                warning_color(&self.theme),
                format!(
                    "Adaptive active: {} ({} FPS · {:.0}% scale)",
                    snapshot.adaptive_reason.as_deref().unwrap_or("Throttled"),
                    snapshot.effective_fps_cap.unwrap_or(60),
                    snapshot.effective_render_scale * 100.0
                ),
            );
        }
        if automation_changed {
            self.send(
                Command::SetPlaybackSettings(automation),
                "Playback automation updated…",
            );
        }

        ui.add_space(6.0);
    }

    /// Body of the `Quality` Settings group.
    fn settings_quality(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        let mut settings_changed = false;
        let mut target_fps = snapshot.target_fps;
        let mut ram_budget = snapshot.ram_budget_mb;
        let mut total_ram_budget = snapshot.total_ram_budget_mb;
        let mut gpu_vram_budget = snapshot.gpu_vram_budget_mb;
        let mut quality = snapshot.quality;
        let mut scene_render_scale = snapshot.scene_render_scale;
        let mut switch_to_custom = false;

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
            ui.label("Video Cache Budget (MPV Demuxer, Per Player):");
            let current_ram_text = match ram_budget {
                Some(32) => "32 MB (Low Cache)",
                Some(64) => "64 MB (Balanced)",
                Some(128) => "128 MB (High Performance)",
                Some(256) => "256 MB (Instant Seeking)",
                None | Some(0) => "Default (Auto)",
                Some(v) => {
                    let _ = v;
                    "Custom"
                }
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
                        .selectable_value(&mut ram_budget, Some(32), "32 MB (Low Cache)")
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
        })
        .response
        .on_hover_text(
            "Controls MPV's per-player --demuxer-max-bytes video buffer, not total process RAM.",
        );

        ui.add_space(4.0);
        ui.horizontal(|ui| {
        ui.label("Total Wallpaper RAM Budget (Best-Effort, Shared):");
        let total_text = match total_ram_budget {
            None | Some(0) => "Unlimited (Auto)".to_string(),
            Some(256) => "256 MB (Best-Effort)".to_string(),
            Some(512) => "512 MB (Best-Effort)".to_string(),
            Some(768) => "768 MB (Best-Effort)".to_string(),
            Some(1024) => "1024 MB (Best-Effort)".to_string(),
            Some(v) => format!("{v} MB (Custom)"),
        };
        egui::ComboBox::from_id_salt("total_ram_combo")
            .selected_text(total_text)
            .show_ui(ui, |ui| {
                for (val, label) in [
                    (None, "Unlimited (Auto)"),
                    (Some(256), "256 MB (Best-Effort)"),
                    (Some(512), "512 MB (Best-Effort)"),
                    (Some(768), "768 MB (Best-Effort)"),
                    (Some(1024), "1024 MB (Best-Effort)"),
                ] {
                    if ui
                        .selectable_value(&mut total_ram_budget, val, label)
                        .clicked()
                    {
                        settings_changed = true;
                    }
                }
            });
    })
    .response
    .on_hover_text(
        "Best-effort shared budget: dynamically reallocates MPV demuxer caches across active video players and trims process working sets (not a hard OS kill cap).",
    );

        ui.add_space(4.0);
        ui.horizontal(|ui| {
        ui.label("GPU-Conscious VRAM Budget (Estimated):");
        let gpu_text = match gpu_vram_budget {
            None | Some(0) => "Unlimited (Off)".to_string(),
            Some(256) => "256 MB (Estimated)".to_string(),
            Some(512) => "512 MB (Estimated)".to_string(),
            Some(1024) => "1024 MB (Estimated)".to_string(),
            Some(2048) => "2048 MB (Estimated)".to_string(),
            Some(v) => format!("{v} MB (Custom Est.)"),
        };
        egui::ComboBox::from_id_salt("gpu_vram_combo")
            .selected_text(gpu_text)
            .show_ui(ui, |ui| {
                for (val, label) in [
                    (None, "Unlimited (Off)"),
                    (Some(256), "256 MB (Estimated)"),
                    (Some(512), "512 MB (Estimated)"),
                    (Some(1024), "1024 MB (Estimated)"),
                    (Some(2048), "2048 MB (Estimated)"),
                ] {
                    if ui
                        .selectable_value(&mut gpu_vram_budget, val, label)
                        .clicked()
                    {
                        settings_changed = true;
                    }
                }
            });
    })
    .response
    .on_hover_text(
        "Lowers scene render scale when estimated texture + framebuffer VRAM across active displays exceeds this threshold.",
    );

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

        ui.add_space(6.0);
        ui.collapsing(
            "Custom Tuning Controls (FPS, Cache, Global RAM & Scene Render Scale)",
            |ui| {
                ui.horizontal(|ui| {
                    let mut uncapped = target_fps.is_none();
                    if ui.checkbox(&mut uncapped, "Uncapped FPS").changed() {
                        target_fps = if uncapped { None } else { Some(30) };
                        settings_changed = true;
                        switch_to_custom = true;
                    }
                    if let Some(mut fps_val) = target_fps {
                        if ui
                            .add(egui::Slider::new(&mut fps_val, 10..=144).text("FPS"))
                            .changed()
                        {
                            target_fps = Some(fps_val);
                            settings_changed = true;
                            switch_to_custom = true;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let mut auto_cache = ram_budget.is_none();
                    if ui.checkbox(&mut auto_cache, "Auto Video Cache").changed() {
                        ram_budget = if auto_cache { None } else { Some(64) };
                        settings_changed = true;
                        switch_to_custom = true;
                    }
                    if let Some(mut cache_val) = ram_budget {
                        if ui
                            .add(egui::Slider::new(&mut cache_val, 16..=512).text("MB Video Cache"))
                            .changed()
                        {
                            ram_budget = Some(cache_val);
                            settings_changed = true;
                            switch_to_custom = true;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let mut unlimited = total_ram_budget.is_none();
                    if ui.checkbox(&mut unlimited, "Unlimited Total RAM").changed() {
                        total_ram_budget = if unlimited { None } else { Some(512) };
                        settings_changed = true;
                        switch_to_custom = true;
                    }
                    if let Some(mut total_val) = total_ram_budget {
                        if ui
                            .add(egui::Slider::new(&mut total_val, 128..=4096).text("MB Total RAM"))
                            .changed()
                        {
                            total_ram_budget = Some(total_val);
                            settings_changed = true;
                            switch_to_custom = true;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let mut scale = scene_render_scale.unwrap_or(snapshot.effective_render_scale);
                    if ui
                        .add(
                            egui::Slider::new(&mut scale, 0.50..=1.00)
                                .step_by(0.05)
                                .text("Scene Render Scale"),
                        )
                        .changed()
                    {
                        scene_render_scale = Some(scale.clamp(0.5, 1.0));
                        settings_changed = true;
                        switch_to_custom = true;
                    }
                });
            },
        );

        if settings_changed {
            if switch_to_custom && snapshot.profile != PerformanceProfile::Custom {
                self.send(
                    Command::SetProfile {
                        profile: PerformanceProfile::Custom,
                    },
                    "Switched to Custom profile…",
                );
            }
            self.send(
                Command::SetPerformanceSettings {
                    target_fps,
                    ram_budget_mb: ram_budget,
                    quality,
                    total_ram_budget_mb: total_ram_budget,
                    scene_render_scale,
                    gpu_vram_budget_mb: gpu_vram_budget,
                },
                "Performance settings applied…",
            );
        }

        ui.add_space(6.0);
    }

    /// Body of the `Comparison` Settings group.
    fn settings_comparison(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.vertical(|ui| {
            if self.compare_wallpaper_id.is_none() {
                self.compare_wallpaper_id = snapshot.wallpapers.first().map(|w| w.id);
            }
            let selected_title = self
                .compare_wallpaper_id
                .and_then(|id| snapshot.wallpapers.iter().find(|w| w.id == id))
                .map(|w| compact_wallpaper_title(w.title(), 32))
                .unwrap_or_else(|| "Select wallpaper…".into());
            ui.horizontal(|ui| {
                ui.label("Wallpaper:");
                egui::ComboBox::from_id_salt("cmp_wp_combo")
                    .selected_text(selected_title)
                    .show_ui(ui, |ui| {
                        for wp in &snapshot.wallpapers {
                            ui.selectable_value(
                                &mut self.compare_wallpaper_id,
                                Some(wp.id),
                                compact_wallpaper_title(wp.title(), 36),
                            );
                        }
                    });
                ui.label("Duration:");
                egui::ComboBox::from_id_salt("cmp_dur_combo")
                    .selected_text(format!("{}s / profile", self.compare_duration_secs))
                    .show_ui(ui, |ui| {
                        for secs in [3_u64, 5, 8] {
                            ui.selectable_value(
                                &mut self.compare_duration_secs,
                                secs,
                                format!("{secs}s / profile"),
                            );
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.label("Mode:");
                egui::ComboBox::from_id_salt("cmp_mode_combo")
                    .selected_text(match self.compare_mode {
                        wallpaper_protocol::ComparisonMode::RenderQuality => {
                            "Render Quality / Resource"
                        }
                        wallpaper_protocol::ComparisonMode::PlaybackPolicy => "Playback Policy",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.compare_mode,
                            wallpaper_protocol::ComparisonMode::RenderQuality,
                            "Render Quality / Resource",
                        );
                        ui.selectable_value(
                            &mut self.compare_mode,
                            wallpaper_protocol::ComparisonMode::PlaybackPolicy,
                            "Playback Policy",
                        );
                    });
                ui.label("Warmup:");
                egui::ComboBox::from_id_salt("cmp_warmup_combo")
                    .selected_text(format!("{}s", self.compare_warmup_secs))
                    .show_ui(ui, |ui| {
                        for w in [0_u64, 1, 2] {
                            ui.selectable_value(
                                &mut self.compare_warmup_secs,
                                w,
                                format!("{w}s warmup"),
                            );
                        }
                    });
                ui.label("Repeats:");
                egui::ComboBox::from_id_salt("cmp_repeats_combo")
                    .selected_text(format!("{}x", self.compare_repeats))
                    .show_ui(ui, |ui| {
                        for r in [1_u32, 2, 3] {
                            ui.selectable_value(&mut self.compare_repeats, r, format!("{r}x"));
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.label("Profile A:");
                egui::ComboBox::from_id_salt("cmp_pa_combo")
                    .selected_text(format!("{:?}", self.compare_profile_a))
                    .show_ui(ui, |ui| {
                        for p in [
                            PerformanceProfile::Eco,
                            PerformanceProfile::Balanced,
                            PerformanceProfile::Performance,
                            PerformanceProfile::Custom,
                        ] {
                            ui.selectable_value(&mut self.compare_profile_a, p, format!("{p:?}"));
                        }
                    });
                ui.label("Profile B:");
                egui::ComboBox::from_id_salt("cmp_pb_combo")
                    .selected_text(format!("{:?}", self.compare_profile_b))
                    .show_ui(ui, |ui| {
                        for p in [
                            PerformanceProfile::Eco,
                            PerformanceProfile::Balanced,
                            PerformanceProfile::Performance,
                            PerformanceProfile::Custom,
                        ] {
                            ui.selectable_value(&mut self.compare_profile_b, p, format!("{p:?}"));
                        }
                    });
                let running = snapshot
                    .profile_comparison
                    .as_ref()
                    .is_some_and(|c| c.in_progress);
                if ui
                    .add_enabled(
                        !running && self.compare_wallpaper_id.is_some() && snapshot.connected,
                        egui::Button::new(if running {
                            "Comparing…"
                        } else {
                            "Compare Profiles"
                        }),
                    )
                    .clicked()
                {
                    if let Some(wp_id) = self.compare_wallpaper_id {
                        self.send(
                            Command::CompareProfiles {
                                wallpaper_id: wp_id,
                                monitor: self.selected_monitor.clone(),
                                profile_a: self.compare_profile_a,
                                profile_b: self.compare_profile_b,
                                duration_secs: Some(self.compare_duration_secs),
                                mode: self.compare_mode,
                                warmup_secs: Some(self.compare_warmup_secs),
                                repeats: Some(self.compare_repeats),
                            },
                            "Running lightweight profile comparison…",
                        );
                    }
                }
            });

            if let Some(cmp) = &snapshot.profile_comparison {
                ui.add_space(4.0);
                ui.small(&cmp.status_text);
                if let (Some(a), Some(b)) = (&cmp.profile_a, &cmp.profile_b) {
                    egui::Grid::new("cmp_results_grid")
                        .striped(true)
                        .spacing([14.0, 4.0])
                        .show(ui, |ui| {
                            ui.small("Metric (Median / P95)");
                            ui.strong(format!("{:?}", a.profile));
                            ui.strong(format!("{:?}", b.profile));
                            ui.end_row();

                            ui.label("Median FPS (Meas.)");
                            ui.label(
                                a.median_fps
                                    .or(a.avg_fps)
                                    .map(|f| format!("{f:.1}"))
                                    .unwrap_or_else(|| "—".into()),
                            );
                            ui.label(
                                b.median_fps
                                    .or(b.avg_fps)
                                    .map(|f| format!("{f:.1}"))
                                    .unwrap_or_else(|| "—".into()),
                            );
                            ui.end_row();

                            ui.label("P95 / Peak CPU (Meas.)");
                            ui.label(format!(
                                "{:.1}% / {:.1}%",
                                a.p95_cpu_percent, a.peak_cpu_percent
                            ));
                            ui.label(format!(
                                "{:.1}% / {:.1}%",
                                b.p95_cpu_percent, b.peak_cpu_percent
                            ));
                            ui.end_row();

                            ui.label("Median / Peak RAM (Meas.)");
                            ui.label(format!("{} MB / {} MB", a.median_ram_mb, a.peak_ram_mb));
                            ui.label(format!("{} MB / {} MB", b.median_ram_mb, b.peak_ram_mb));
                            ui.end_row();

                            ui.label("Median Startup (Meas.)");
                            ui.label(format!(
                                "{} ms ({}x)",
                                a.median_startup_ms,
                                a.repeats.max(1)
                            ));
                            ui.label(format!(
                                "{} ms ({}x)",
                                b.median_startup_ms,
                                b.repeats.max(1)
                            ));
                            ui.end_row();
                        });
                }
            }
        });
    }

    /// Body of the `Rotation` Settings group.
    fn settings_rotation(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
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
    }

    /// Body of the `Audio` Settings group.
    fn settings_audio(&mut self, ui: &mut egui::Ui, _snapshot: &Snapshot) {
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
    }

    /// Body of the `Hotkeys` Settings group.
    fn settings_hotkeys(&mut self, ui: &mut egui::Ui, _snapshot: &Snapshot) {
        ui.vertical(|ui| {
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
                ui.add_space(12.0);

                ui.label("Cycle Profile:");
                ui.label("Alt +");
                let profile_resp = ui.add(
                    egui::TextEdit::singleline(&mut self.hotkey_profile_char).desired_width(24.0),
                );
                if profile_resp.changed() {
                    sanitize_hotkey_input(&mut self.hotkey_profile_char);
                    if !self.hotkey_profile_char.is_empty() {
                        hotkeys_changed = true;
                    }
                }
                if profile_resp.lost_focus() && self.hotkey_profile_char.is_empty() {
                    self.hotkey_profile_char = "P".into();
                    hotkeys_changed = true;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Reset to Defaults").clicked() {
                        self.hotkey_next_char = "N".into();
                        self.hotkey_pause_char = "W".into();
                        self.hotkey_mute_char = "M".into();
                        self.hotkey_icons_char = "H".into();
                        self.hotkey_profile_char = "P".into();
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
                            &self.hotkey_profile_char,
                        );
                    }
                    self.notice = "Global hotkeys updated & saved.".into();
                }
            });
        });
    }

    /// Body of the `Startup` Settings group.
    fn settings_startup(&mut self, ui: &mut egui::Ui, _snapshot: &Snapshot) {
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
    }

    /// Body of the `DesktopIcons` Settings group.
    fn settings_desktop_icons(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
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
    }

    /// Body of the `Backup` Settings group.
    fn settings_backup(&mut self, ui: &mut egui::Ui, _snapshot: &Snapshot) {
        ui.horizontal(|ui| {
            if ui.button(self.i18n.t("settings.export_setup")).clicked() {
                self.send(Command::ExportSetup, "Generating portable setup backup…");
            }
            if ui.button(self.i18n.t("settings.restore_setup")).clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Setup Backup JSON", &["json"])
                    .pick_file()
                {
                    match std::fs::read_to_string(&path) {
                        Ok(json) => {
                            self.send(
                                Command::RestoreSetup { json },
                                "Restoring setup from backup…",
                            );
                        }
                        Err(err) => {
                            self.notice = format!("Failed to read setup backup: {err}");
                        }
                    }
                }
            }
        });

        ui.add_space(6.0);
    }

    /// Body of the `AutomationRules` Settings group.
    fn settings_automation_rules(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        if let Some(ref active) = snapshot.active_automation_rule {
            egui::Frame::none()
                .fill(if self.theme.colors().2 {
                    egui::Color32::from_rgb(28, 42, 34)
                } else {
                    egui::Color32::from_rgb(214, 240, 224)
                })
                .rounding(6.0)
                .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.colored_label(
                            success_color(&self.theme),
                            format!("Active rule: {active}"),
                        );
                    });
                });
            ui.add_space(4.0);
        }

        let mut rules = snapshot.automation_rules.clone();
        let mut rules_dirty = false;
        let next_id = |prefix: &str, existing: &[wallpaper_core::AutomationRule]| -> String {
            let mut idx = existing.len() + 1;
            loop {
                let candidate = format!("{prefix}-{idx}");
                if !existing.iter().any(|r| r.id == candidate) {
                    return candidate;
                }
                idx += 1;
            }
        };
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("+ Evening Eco (21:00–07:00)").clicked() {
                let id = next_id("evening-eco", &rules);
                rules.push(wallpaper_core::AutomationRule {
                    id,
                    name: "Evening Eco".into(),
                    enabled: true,
                    trigger: wallpaper_core::AutomationTrigger::TimeWindow {
                        start_hour: 21,
                        end_hour: 7,
                    },
                    action: wallpaper_core::AutomationAction::SetProfile {
                        profile: PerformanceProfile::Eco,
                    },
                    cooldown_secs: 300,
                });
                rules_dirty = true;
            }
            if ui.small_button("+ Battery Saver").clicked() {
                let id = next_id("battery-eco", &rules);
                rules.push(wallpaper_core::AutomationRule {
                    id,
                    name: "Quiet on Battery".into(),
                    enabled: true,
                    trigger: wallpaper_core::AutomationTrigger::OnBattery,
                    action: wallpaper_core::AutomationAction::SetProfile {
                        profile: PerformanceProfile::Eco,
                    },
                    cooldown_secs: 60,
                });
                rules_dirty = true;
            }
            if ui.small_button("+ AC Performance").clicked() {
                let id = next_id("ac-perf", &rules);
                rules.push(wallpaper_core::AutomationRule {
                    id,
                    name: "Performance on AC".into(),
                    enabled: true,
                    trigger: wallpaper_core::AutomationTrigger::OnAcPower,
                    action: wallpaper_core::AutomationAction::SetProfile {
                        profile: PerformanceProfile::Performance,
                    },
                    cooldown_secs: 60,
                });
                rules_dirty = true;
            }
            if ui
                .small_button("+ Morning Balanced (07:00–12:00)")
                .clicked()
            {
                let id = next_id("morning-bal", &rules);
                rules.push(wallpaper_core::AutomationRule {
                    id,
                    name: "Morning Balanced".into(),
                    enabled: true,
                    trigger: wallpaper_core::AutomationTrigger::TimeWindow {
                        start_hour: 7,
                        end_hour: 12,
                    },
                    action: wallpaper_core::AutomationAction::SetProfile {
                        profile: PerformanceProfile::Balanced,
                    },
                    cooldown_secs: 300,
                });
                rules_dirty = true;
            }
        });
        ui.horizontal(|ui| {
            ui.small("App-specific quiet rule:");
            ui.add(
                egui::TextEdit::singleline(&mut self.new_app_rule_process)
                    .hint_text("e.g. powerpnt.exe or obs64.exe")
                    .desired_width(180.0),
            );
            if ui.small_button("+ Quiet when App Active").clicked() {
                let proc_name = self.new_app_rule_process.trim().to_string();
                if !proc_name.is_empty() {
                    let id = next_id("app-quiet", &rules);
                    rules.push(wallpaper_core::AutomationRule {
                        id,
                        name: format!("Quiet for {proc_name}"),
                        enabled: true,
                        trigger: wallpaper_core::AutomationTrigger::ForegroundApp {
                            process_name: proc_name,
                        },
                        action: wallpaper_core::AutomationAction::QuietMode {
                            mute: true,
                            target_fps: Some(15),
                        },
                        cooldown_secs: 30,
                    });
                    self.new_app_rule_process.clear();
                    rules_dirty = true;
                }
            }
        });

        let mut delete_idx: Option<usize> = None;
        for (idx, rule) in rules.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                if ui.checkbox(&mut rule.enabled, &rule.name).changed() {
                    rules_dirty = true;
                }
                let trigger_desc = match &rule.trigger {
                    wallpaper_core::AutomationTrigger::TimeWindow {
                        start_hour,
                        end_hour,
                    } => format!("{start_hour:02}:00–{end_hour:02}:00"),
                    wallpaper_core::AutomationTrigger::OnBattery => "On Battery".into(),
                    wallpaper_core::AutomationTrigger::OnAcPower => "On AC Power".into(),
                    wallpaper_core::AutomationTrigger::ForegroundApp { process_name } => {
                        format!("App: {process_name}")
                    }
                };
                let action_desc = match &rule.action {
                    wallpaper_core::AutomationAction::SetProfile { profile } => {
                        format!("Profile -> {profile:?}")
                    }
                    wallpaper_core::AutomationAction::ApplyPlaylist {
                        playlist_id,
                        monitor,
                    } => format!(
                        "Playlist {playlist_id}{}",
                        monitor
                            .as_ref()
                            .map(|m| format!(" on {m}"))
                            .unwrap_or_default()
                    ),
                    wallpaper_core::AutomationAction::QuietMode { mute, target_fps } => {
                        format!(
                            "Quiet Mode (mute={mute}{})",
                            target_fps.map(|f| format!(", {f} fps")).unwrap_or_default()
                        )
                    }
                };
                ui.small(format!("{trigger_desc}  |  {action_desc}"));
                ui.label("Cooldown:");
                if ui
                    .add(
                        egui::DragValue::new(&mut rule.cooldown_secs)
                            .range(10..=86_400)
                            .speed(10.0)
                            .suffix("s"),
                    )
                    .changed()
                {
                    rules_dirty = true;
                }
                if ui.small_button("Delete").clicked() {
                    delete_idx = Some(idx);
                }
            });
        }
        if let Some(idx) = delete_idx {
            rules.remove(idx);
            rules_dirty = true;
        }
        if rules_dirty {
            self.send(
                Command::SaveAutomationRules { rules },
                "Saved automation rules.",
            );
        }
    }

    /// Body of the `Transitions` Settings group.
    fn settings_transitions(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        let mut tr = snapshot.transition;
        let mut tr_ms = snapshot.transition_duration_ms;
        let mut tr_changed = false;
        ui.horizontal_wrapped(|ui| {
            for mode in wallpaper_core::WallpaperTransition::ALL {
                if ui.selectable_label(tr == mode, mode.label()).clicked() {
                    tr = mode;
                    tr_changed = true;
                }
            }
        });
        if tr != wallpaper_core::WallpaperTransition::None
            && ui
                .add(egui::Slider::new(&mut tr_ms, 80..=1500).text("Duration (ms)"))
                .changed()
        {
            tr_changed = true;
        }
        if tr_changed {
            self.send(
                Command::SetTransitionSettings {
                    transition: tr,
                    duration_ms: tr_ms,
                },
                "Updated wallpaper transition settings.",
            );
        }

        ui.add_space(6.0);
    }

    /// Body of the `Accessibility` Settings group.
    fn settings_accessibility(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        let mut acc = snapshot.accessibility;
        let mut acc_changed = false;
        ui.horizontal_wrapped(|ui| {
            let pause_label = if acc.quick_pause_all {
                format!("▶ {}", self.i18n.t("settings.resume_all"))
            } else {
                format!("⏸ {}", self.i18n.t("settings.quick_pause_all"))
            };
            if ui.button(pause_label).clicked() {
                acc.quick_pause_all = !acc.quick_pause_all;
                acc_changed = true;
            }
            if ui
                .checkbox(
                    &mut acc.reduced_motion,
                    self.i18n.t("settings.reduced_motion"),
                )
                .changed()
            {
                acc_changed = true;
            }
            if ui
                .checkbox(
                    &mut acc.lower_contrast,
                    self.i18n.t("settings.lower_contrast"),
                )
                .changed()
            {
                acc_changed = true;
            }
        });
        if ui
            .add(egui::Slider::new(&mut acc.motion_intensity, 0.2..=1.0).text("Motion Intensity"))
            .changed()
        {
            acc_changed = true;
        }
        if acc_changed {
            self.send(
                Command::SetAccessibilitySettings { settings: acc },
                "Updated accessibility settings.",
            );
        }

        ui.add_space(6.0);
    }

    /// Body of the `Visualizer` Settings group.
    fn settings_visualizer(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        let mut vis_enabled = snapshot.audio_visualizer_enabled;
        if ui
            .checkbox(&mut vis_enabled, "Audio-Reactive Visualizer")
            .changed()
        {
            self.send(
                Command::SetAudioVisualizerEnabled {
                    enabled: vis_enabled,
                },
                if vis_enabled {
                    "Enabled audio-reactive visualizer."
                } else {
                    "Disabled audio-reactive visualizer."
                },
            );
        }
        if snapshot.audio_visualizer_enabled {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(220.0, 36.0), egui::Sense::hover());
            let painter = ui.painter_at(rect);
            painter.rect_filled(
                rect,
                4.0,
                if self.theme.colors().2 {
                    egui::Color32::from_rgb(18, 20, 26)
                } else {
                    egui::Color32::from_rgb(226, 233, 242)
                },
            );
            let bar_count = 16usize;
            let pad = 4.0;
            let gap = 2.0;
            let bar_w = ((rect.width() - pad * 2.0 - gap * (bar_count as f32 - 1.0))
                / bar_count as f32)
                .max(2.0);
            let max_h = (rect.height() - pad * 2.0).max(4.0);
            let accent = accent_color(&self.theme);
            for i in 0..bar_count {
                let level = snapshot.audio_bands.get(i).copied().unwrap_or(0) as f32 / 255.0;
                let h = (max_h * level).max(2.0);
                let x = rect.left() + pad + i as f32 * (bar_w + gap);
                let bar_rect = egui::Rect::from_min_max(
                    egui::pos2(x, rect.bottom() - pad - h),
                    egui::pos2(x + bar_w, rect.bottom() - pad),
                );
                painter.rect_filled(bar_rect, 1.5, accent);
            }
            ui.ctx().request_repaint_after(Duration::from_millis(80));
        }

        ui.horizontal(|ui| {
            let mut accent_sync = snapshot.auto_accent_sync;
            if ui
                .checkbox(&mut accent_sync, "Auto-Accent UI Theme Sync")
                .changed()
            {
                self.send(
                    Command::SetAutoAccentSync {
                        enabled: accent_sync,
                    },
                    if accent_sync {
                        "Enabled auto-accent UI theme sync."
                    } else {
                        "Disabled auto-accent UI theme sync."
                    },
                );
            }
            if let Some([r, g, b]) = snapshot.active_accent_rgb {
                let (swatch_rect, _) =
                    ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
                ui.painter()
                    .rect_filled(swatch_rect, 4.0, egui::Color32::from_rgb(r, g, b));
                ui.small(format!("#{r:02X}{g:02X}{b:02X}"));
            }
        });
    }

    /// Body of the `About` Settings group.
    fn settings_about(&mut self, ui: &mut egui::Ui, _snapshot: &Snapshot) {
        ui.small("High-performance live wallpaper engine for Windows. GPU accelerated video decoding ensures fluid playback with near-zero CPU and battery usage.");
        ui.add_space(4.0);
        ui.small("Browser extension management moved to the 'Extension' page in the sidebar.");
    }
}
