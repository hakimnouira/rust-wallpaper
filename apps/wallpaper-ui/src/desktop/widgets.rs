use super::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wallpaper_core::telemetry::{SystemStats, TelemetrySampler};
use wallpaper_core::widgets::{
    ensure_widget_file, get_builtin_widgets, AppGroupWidgetConfig, AppShortcutEntry,
    DesktopWidgetKind, TodoItem, WidgetOverlaySettings, WidgetThemePreset,
};

fn parse_hex_rgb_u8(hex: &str) -> [u8; 3] {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() >= 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&clean[0..2], 16),
            u8::from_str_radix(&clean[2..4], 16),
            u8::from_str_radix(&clean[4..6], 16),
        ) {
            return [r, g, b];
        }
    }
    [56, 189, 248]
}

struct WidgetsTabState {
    sampler: TelemetrySampler,
    stats: SystemStats,
    last_sample: Instant,
    settings: WidgetOverlaySettings,
    new_todo_text: String,
    desktop_shortcuts: Vec<wallpaper_windows::DesktopShortcutInfo>,
    shortcuts_loaded: bool,
    imported_packs: Vec<wallpaper_core::ImportedIconPack>,
    packs_loaded: bool,
    packs_refresh_at: Option<Instant>,
    expanded_pack_id: Option<String>,
    pack_page: usize,
    selected_pack_icon: Option<wallpaper_core::ImportedIconEntry>,
    pack_preview_textures: HashMap<PathBuf, egui::TextureHandle>,
    pack_preview_failed: HashSet<PathBuf>,
}

impl WidgetsTabState {
    fn new() -> Self {
        let settings = WidgetOverlaySettings::load();
        let mut sampler = TelemetrySampler::new();
        if let Some(weather) = settings.get(DesktopWidgetKind::Weather) {
            if !weather.weather_city.trim().is_empty() {
                sampler.set_weather_city(Some(weather.weather_city.clone()));
            }
        }
        let stats = sampler.sample();
        Self {
            sampler,
            stats,
            last_sample: Instant::now(),
            settings,
            new_todo_text: String::new(),
            desktop_shortcuts: Vec::new(),
            shortcuts_loaded: false,
            imported_packs: Vec::new(),
            packs_loaded: false,
            packs_refresh_at: None,
            expanded_pack_id: None,
            pack_page: 0,
            selected_pack_icon: None,
            pack_preview_textures: HashMap::new(),
            pack_preview_failed: HashSet::new(),
        }
    }

    fn refresh_if_due(&mut self) {
        if self.last_sample.elapsed() >= Duration::from_secs(1) {
            self.stats = self.sampler.sample();
            self.last_sample = Instant::now();
        }
    }
}

fn tab_state() -> &'static Mutex<WidgetsTabState> {
    static STATE: OnceLock<Mutex<WidgetsTabState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(WidgetsTabState::new()))
}

pub(super) fn clear_icon_pack_preview_textures() {
    if let Ok(mut state) = tab_state().try_lock() {
        if !state.pack_preview_textures.is_empty() || !state.pack_preview_failed.is_empty() {
            state.pack_preview_textures.clear();
            state.pack_preview_failed.clear();
        }
    }
}

fn load_icon_preview_texture(ctx: &egui::Context, path: &Path) -> Option<egui::TextureHandle> {
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let thumb = if img.width() > 48 || img.height() > 48 {
        img.thumbnail(48, 48)
    } else {
        img
    };
    let rgba = thumb.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    let tex_name = format!("icon_pack_preview:{}", path.display());
    Some(ctx.load_texture(tex_name, color_image, egui::TextureOptions::LINEAR))
}

fn open_preview_url(url: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = url;
    }
}

impl DesktopApp {
    pub(super) fn render_widgets(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.ctx().request_repaint_after(Duration::from_secs(1));

        let Ok(mut state) = tab_state().lock() else {
            ui.label("Unable to lock widget telemetry state.");
            return;
        };
        if !snapshot.connected {
            state.refresh_if_due();
        } else {
            for remote in &snapshot.widgets_config.widgets {
                if let Some(local) = state
                    .settings
                    .widgets
                    .iter_mut()
                    .find(|w| w.kind == remote.kind)
                {
                    local.x = remote.x;
                    local.y = remote.y;
                    local.locked = remote.locked;
                }
            }
            state.settings.auto_hide_clock_on_scene_clock =
                snapshot.widgets_config.auto_hide_clock_on_scene_clock;
            state.settings.theme_preset = snapshot.widgets_config.theme_preset;
            state.settings.light_mode = snapshot.widgets_config.light_mode;
            state.settings.snap_to_grid = snapshot.widgets_config.snap_to_grid;
            for remote_grp in &snapshot.widgets_config.app_groups {
                if let Some(local_grp) = state
                    .settings
                    .app_groups
                    .iter_mut()
                    .find(|g| g.id == remote_grp.id)
                {
                    local_grp.x = remote_grp.x;
                    local_grp.y = remote_grp.y;
                }
            }
        }
        if !state.shortcuts_loaded {
            state.shortcuts_loaded = true;
            #[cfg(windows)]
            {
                state.desktop_shortcuts = wallpaper_windows::scan_desktop_shortcuts();
            }
        }
        if !state.packs_loaded
            || state
                .packs_refresh_at
                .is_some_and(|at| Instant::now() >= at)
        {
            state.packs_loaded = true;
            state.packs_refresh_at = None;
            state.imported_packs = wallpaper_core::list_imported_icon_packs();
        }

        let accent = accent_color(&self.theme);
        let stats = if snapshot.connected && snapshot.system_stats.cpu_cores > 0 {
            snapshot.system_stats.clone()
        } else {
            state.stats.clone()
        };

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.heading(self.i18n.t("widgets.heading"));
                ui.small(
                    "Minimalist Rainmeter-style transparent overlays & interactive HTML5 HUDs.",
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Reset Positions").clicked() {
                    state.settings.reset_positions();
                    let _ = state.settings.save();
                    if snapshot.connected {
                        self.send(
                            Command::SetWidgetsConfig(state.settings.clone()),
                            "Resetting widget overlay positions…",
                        );
                    }
                    self.notice = "Widget positions reset to defaults.".to_string();
                }
                if ui.button("Reset All Defaults").clicked() {
                    state.settings.reset_defaults();
                    state.sampler.set_weather_city(None);
                    let _ = state.settings.save();
                    if snapshot.connected {
                        self.send(
                            Command::SetWidgetsConfig(state.settings.clone()),
                            "Resetting widget overlay settings…",
                        );
                    }
                    self.notice = "Widget settings reset to defaults.".to_string();
                }
                let all_locked = state.settings.widgets.iter().all(|w| w.locked);
                let lock_label = if all_locked {
                    "🔓 Unlock All"
                } else {
                    "🔒 Lock All"
                };
                if ui.button(lock_label).clicked() {
                    let target = !all_locked;
                    for w in &mut state.settings.widgets {
                        w.locked = target;
                    }
                    let _ = state.settings.save();
                    if snapshot.connected {
                        self.send(
                            Command::SetWidgetsConfig(state.settings.clone()),
                            if target {
                                "Locking all desktop widgets…"
                            } else {
                                "Unlocking all desktop widgets…"
                            },
                        );
                    }
                    self.notice = if target {
                        "All desktop widgets locked.".to_string()
                    } else {
                        "All desktop widgets unlocked — drag them on your desktop to reposition."
                            .to_string()
                    };
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            let mut global_changed = false;
            ui.label("Style:");
            for preset in WidgetThemePreset::ALL {
                if ui
                    .selectable_label(state.settings.theme_preset == preset, preset.label())
                    .clicked()
                {
                    state.settings.theme_preset = preset;
                    global_changed = true;
                }
            }
            ui.separator();
            global_changed |= ui
                .checkbox(&mut state.settings.light_mode, "Light Mode")
                .changed();
            global_changed |= ui
                .checkbox(&mut state.settings.snap_to_grid, "Snap to Grid (16px)")
                .changed();
            global_changed |= ui
                .checkbox(
                    &mut state.settings.auto_hide_clock_on_scene_clock,
                    "Auto-hide Clock on 4K Scene",
                )
                .changed();
            if global_changed {
                let _ = state.settings.save();
                if snapshot.connected {
                    self.send(
                        Command::SetWidgetsConfig(state.settings.clone()),
                        "Updating widget theme & layout…",
                    );
                }
            }
            ui.separator();
            let icons_btn_lbl = if snapshot.desktop_icons_hidden {
                "👁 Show Desktop Icons"
            } else {
                "🙈 Hide Desktop Icons"
            };
            if ui.button(icons_btn_lbl).clicked() {
                let next = !snapshot.desktop_icons_hidden;
                self.send(
                    Command::SetDesktopIconsHidden { hidden: next },
                    if next {
                        "Hiding desktop icons…"
                    } else {
                        "Showing desktop icons…"
                    },
                );
            }
        });
        ui.add_space(10.0);

        egui::ScrollArea::vertical().show(ui, |ui| {
            // --- Live Telemetry Summary Cards ---
            ui.label(egui::RichText::new("Live System Telemetry").strong());
            ui.add_space(4.0);
            ui.columns(4, |cols| {
                card_frame(&self.theme).show(&mut cols[0], |ui| {
                    ui.small("CPU");
                    ui.label(
                        egui::RichText::new(format!("{:.1}%", stats.cpu_usage_pct))
                            .size(20.0)
                            .strong()
                            .color(accent),
                    );
                    ui.small(format!("{} cores", stats.cpu_cores));
                });
                card_frame(&self.theme).show(&mut cols[1], |ui| {
                    ui.small("MEMORY");
                    ui.label(
                        egui::RichText::new(format!("{:.1}%", stats.ram_pct))
                            .size(20.0)
                            .strong()
                            .color(accent),
                    );
                    ui.small(format!(
                        "{:.1} / {:.1} GB",
                        stats.ram_used_gb, stats.ram_total_gb
                    ));
                });
                card_frame(&self.theme).show(&mut cols[2], |ui| {
                    ui.small("GPU & DISK");
                    let gpu_text = stats
                        .gpu_usage_pct
                        .map(|g| format!("{:.1}%", g))
                        .unwrap_or_else(|| "N/A".to_string());
                    ui.label(
                        egui::RichText::new(gpu_text)
                            .size(20.0)
                            .strong()
                            .color(accent),
                    );
                    ui.small(format!("Disk {:.0}% used", stats.disk_pct));
                });
                card_frame(&self.theme).show(&mut cols[3], |ui| {
                    ui.small("NETWORK & POWER");
                    ui.label(
                        egui::RichText::new(format!("↓ {:.0} KB/s", stats.net_down_kbps))
                            .size(16.0)
                            .strong()
                            .color(accent),
                    );
                    let power = match (stats.battery_pct, stats.on_battery) {
                        (Some(pct), Some(true)) => {
                            format!("↑ {:.0} KB/s · {}% Bat", stats.net_up_kbps, pct)
                        }
                        (Some(pct), _) => format!("↑ {:.0} KB/s · {}% AC", stats.net_up_kbps, pct),
                        _ => format!("↑ {:.0} KB/s · AC", stats.net_up_kbps),
                    };
                    ui.small(power);
                });
            });

            if let Some(w) = &stats.weather {
                ui.add_space(4.0);
                ui.small(format!(
                    "Weather: {:.1}°C · {} · {}   |   Uptime: {}h {:02}m",
                    w.temp_c,
                    w.condition,
                    w.city,
                    stats.uptime_secs / 3600,
                    (stats.uptime_secs % 3600) / 60
                ));
            }

            ui.add_space(12.0);
            ui.separator();
            ui.add_space(8.0);

            // --- Floating Desktop Overlays ---
            ui.label(egui::RichText::new("Floating Desktop Overlays").strong());
            ui.small(
                "Drag any unlocked widget to move it, or drag its bottom-right corner grip / scroll the mouse wheel to resize it live on the desktop.",
            );
            ui.add_space(6.0);

            let mut changed = false;
            let mut city_changed: Option<String> = None;
            let mut new_todo_text = std::mem::take(&mut state.new_todo_text);

            for widget in &mut state.settings.widgets {
                card_frame(&self.theme).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        changed |= ui
                            .checkbox(
                                &mut widget.enabled,
                                egui::RichText::new(widget.kind.label()).strong(),
                            )
                            .changed();
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("↺ Reset").on_hover_text("Reset size, opacity, accent, and position").clicked() {
                                let (dx, dy) = widget.kind.default_position();
                                widget.x = dx;
                                widget.y = dy;
                                widget.scale = 1.0;
                                widget.opacity = 0.90;
                                widget.accent_hex = "#38BDF8".to_string();
                                changed = true;
                            }
                            changed |= ui
                                .checkbox(&mut widget.locked, "Lock Click-Through")
                                .changed();
                            changed |= ui
                                .add(egui::DragValue::new(&mut widget.y).speed(2.0).prefix("Y "))
                                .changed();
                            changed |= ui
                                .add(egui::DragValue::new(&mut widget.x).speed(2.0).prefix("X "))
                                .changed();
                        });
                    });

                    ui.add_space(4.0);
                    let (bw, bh) = wallpaper_windows::widget_base_dimensions(widget);
                    let cur_w = (bw * widget.scale.clamp(0.5, 2.5)).round() as u32;
                    let cur_h = (bh * widget.scale.clamp(0.5, 2.5)).round() as u32;
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Size:");
                        changed |= ui
                            .add(egui::Slider::new(&mut widget.scale, 0.50..=2.50).step_by(0.05))
                            .changed();
                        for (lbl, preset_scale) in [("S", 0.75_f32), ("M", 1.0), ("L", 1.3), ("XL", 1.65)] {
                            if ui
                                .selectable_label((widget.scale - preset_scale).abs() < 0.03, lbl)
                                .clicked()
                            {
                                widget.scale = preset_scale;
                                changed = true;
                            }
                        }
                        ui.small(format!("{cur_w}×{cur_h} px"));
                        ui.add_space(8.0);
                        ui.label("Opacity:");
                        changed |= ui
                            .add(egui::Slider::new(&mut widget.opacity, 0.2..=1.0).step_by(0.05))
                            .changed();
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Accent:");
                        let mut rgb = parse_hex_rgb_u8(&widget.accent_hex);
                        if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() {
                            widget.accent_hex = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                            changed = true;
                        }
                        for (cname, hex) in [
                            ("Sky", "#38BDF8"),
                            ("Violet", "#A855F7"),
                            ("Mint", "#22C55E"),
                            ("Amber", "#F97316"),
                            ("Rose", "#EC4899"),
                            ("Snow", "#F8FAFC"),
                        ] {
                            if ui
                                .selectable_label(widget.accent_hex.eq_ignore_ascii_case(hex), cname)
                                .clicked()
                            {
                                widget.accent_hex = hex.to_string();
                                changed = true;
                            }
                        }
                    });

                    match widget.kind {
                        DesktopWidgetKind::Clock => {
                            ui.horizontal(|ui| {
                                changed |=
                                    ui.checkbox(&mut widget.use_24h, "24-Hour Format").changed();
                                changed |= ui
                                    .checkbox(&mut widget.analog_clock, "Analog Clock")
                                    .changed();
                            });
                        }
                        DesktopWidgetKind::Weather => {
                            ui.horizontal(|ui| {
                                ui.label("Weather City (blank = auto IP):");
                                let resp = ui.text_edit_singleline(&mut widget.weather_city);
                                if resp.changed() {
                                    changed = true;
                                    city_changed = Some(widget.weather_city.clone());
                                }
                            });
                        }
                        DesktopWidgetKind::SystemMonitor | DesktopWidgetKind::UptimeBattery => {}
                        DesktopWidgetKind::StorageNetwork => {
                            ui.horizontal(|ui| {
                                ui.label("Drive Filter (blank = all, e.g. C:, D:):");
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.drive_filter)
                                            .desired_width(140.0),
                                    )
                                    .changed();
                            });
                        }
                        DesktopWidgetKind::MediaPlayer => {
                            changed |= ui
                                .checkbox(
                                    &mut widget.media_compact,
                                    "Compact Dynamic Pill Mode (336×74)",
                                )
                                .changed();
                            ui.horizontal(|ui| {
                                ui.small("Transport:");
                                if ui.button("⏮ Prev").clicked() {
                                    self.send(
                                        Command::MediaControl {
                                            action: "prev".into(),
                                        },
                                        "Previous track",
                                    );
                                }
                                if ui.button("⏯ Play/Pause").clicked() {
                                    self.send(
                                        Command::MediaControl {
                                            action: "play_pause".into(),
                                        },
                                        "Toggled media playback",
                                    );
                                }
                                if ui.button("⏭ Next").clicked() {
                                    self.send(
                                        Command::MediaControl {
                                            action: "next".into(),
                                        },
                                        "Next track",
                                    );
                                }
                            });
                        }
                        DesktopWidgetKind::AudioVisualizer => {
                            changed |= ui
                                .checkbox(
                                    &mut widget.visualizer_circular,
                                    "Circular Radial Equalizer (uncheck for 24-Bar Spectrum)",
                                )
                                .changed();
                        }
                        DesktopWidgetKind::MiniCalendar => {
                            changed |= ui
                                .checkbox(&mut widget.week_starts_monday, "Week Starts on Monday")
                                .changed();
                        }
                        DesktopWidgetKind::QuickNotes => {
                            ui.label("Pinned Note:");
                            if ui
                                .add(
                                    egui::TextEdit::multiline(&mut widget.notes_text)
                                        .desired_rows(2)
                                        .desired_width(f32::INFINITY),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            ui.add_space(4.0);
                            let mut remove_idx: Option<usize> = None;
                            for (idx, todo) in widget.todos.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    changed |= ui.checkbox(&mut todo.done, &todo.text).changed();
                                    if ui.small_button("✕").clicked() {
                                        remove_idx = Some(idx);
                                    }
                                });
                            }
                            if let Some(idx) = remove_idx {
                                widget.todos.remove(idx);
                                changed = true;
                            }
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut new_todo_text)
                                        .hint_text("New to-do item…")
                                        .desired_width(180.0),
                                );
                                if ui.button("+ Add").clicked() && !new_todo_text.trim().is_empty()
                                {
                                    widget.todos.push(TodoItem {
                                        text: new_todo_text.trim().to_string(),
                                        done: false,
                                    });
                                    new_todo_text.clear();
                                    changed = true;
                                }
                            });
                        }
                        DesktopWidgetKind::PomodoroTimer => {
                            ui.horizontal(|ui| {
                                ui.label("Focus (m):");
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut widget.pomodoro_work_mins)
                                            .range(1..=120),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.label("Break (m):");
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut widget.pomodoro_break_mins)
                                            .range(1..=60),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                let tog_lbl = if widget.pomodoro_running {
                                    "⏸ Pause"
                                } else {
                                    "▶ Start"
                                };
                                if ui.button(tog_lbl).clicked() {
                                    widget.pomodoro_running = !widget.pomodoro_running;
                                    changed = true;
                                }
                                if ui.button("↺ Reset").clicked() {
                                    widget.pomodoro_running = false;
                                    widget.pomodoro_is_break = false;
                                    widget.pomodoro_remaining_secs =
                                        widget.pomodoro_work_mins.max(1) * 60;
                                    changed = true;
                                }
                            });
                        }
                        DesktopWidgetKind::Greeting => {
                            ui.horizontal(|ui| {
                                ui.label("Display Name (optional):");
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.greeting_name)
                                            .hint_text("e.g. Hakim")
                                            .desired_width(160.0),
                                    )
                                    .changed();
                            });
                        }
                        DesktopWidgetKind::QuickSearch => {
                            ui.horizontal_wrapped(|ui| {
                                ui.label("Search Engine:");
                                for (code, label) in [
                                    ("google", "Google"),
                                    ("duckduckgo", "DuckDuckGo"),
                                    ("bing", "Bing"),
                                    ("brave", "Brave"),
                                ] {
                                    if ui
                                        .selectable_label(
                                            widget.search_engine.eq_ignore_ascii_case(code),
                                            label,
                                        )
                                        .clicked()
                                    {
                                        widget.search_engine = code.to_string();
                                        changed = true;
                                    }
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("Custom URL ({q}):");
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.search_engine)
                                            .desired_width(220.0),
                                    )
                                    .changed();
                            });
                        }
                        DesktopWidgetKind::StocksTicker => {
                            let mut joined = widget.stocks_symbols.join(", ");
                            ui.horizontal(|ui| {
                                ui.label("Tickers (comma-sep):");
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut joined)
                                            .hint_text("AAPL, NVDA, BTC-USD")
                                            .desired_width(200.0),
                                    )
                                    .changed()
                                {
                                    widget.stocks_symbols = joined
                                        .split(',')
                                        .map(|s| s.trim().to_ascii_uppercase())
                                        .filter(|s| !s.is_empty())
                                        .take(6)
                                        .collect();
                                    changed = true;
                                }
                                changed |= ui
                                    .checkbox(&mut widget.stocks_show_percent, "Show % Change")
                                    .changed();
                            });
                        }
                        DesktopWidgetKind::CustomApi => {
                            ui.horizontal_wrapped(|ui| {
                                ui.small("Presets:");
                                if ui.small_button("GitHub Repo").clicked() {
                                    widget.custom_api_label = "GitHub Repo".to_string();
                                    widget.custom_api_url =
                                        "https://api.github.com/repos/hakimnouira/rust-wallpaper"
                                            .to_string();
                                    widget.custom_api_fields = vec![
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "Stars".into(),
                                            json_path: "stargazers_count".into(),
                                            suffix: String::new(),
                                        },
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "Forks".into(),
                                            json_path: "forks_count".into(),
                                            suffix: String::new(),
                                        },
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "Issues".into(),
                                            json_path: "open_issues_count".into(),
                                            suffix: String::new(),
                                        },
                                    ];
                                    changed = true;
                                }
                                if ui.small_button("Home Assistant").clicked() {
                                    widget.custom_api_label = "Home Assistant".to_string();
                                    widget.custom_api_url =
                                        "http://homeassistant.local:8123/api/states/sensor.temperature"
                                            .to_string();
                                    widget.custom_api_fields = vec![
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "Sensor".into(),
                                            json_path: "attributes.friendly_name".into(),
                                            suffix: String::new(),
                                        },
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "State".into(),
                                            json_path: "state".into(),
                                            suffix: String::new(),
                                        },
                                    ];
                                    changed = true;
                                }
                                if ui.small_button("Glances").clicked() {
                                    widget.custom_api_label = "Glances".to_string();
                                    widget.custom_api_url =
                                        "http://localhost:61208/api/4/quicklook".to_string();
                                    widget.custom_api_fields = vec![
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "CPU".into(),
                                            json_path: "cpu".into(),
                                            suffix: "%".into(),
                                        },
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "RAM".into(),
                                            json_path: "mem".into(),
                                            suffix: "%".into(),
                                        },
                                    ];
                                    changed = true;
                                }
                                if ui.small_button("qBittorrent").clicked() {
                                    widget.custom_api_label = "qBittorrent".to_string();
                                    widget.custom_api_url =
                                        "http://localhost:8080/api/v2/transfer/info".to_string();
                                    widget.custom_api_fields = vec![
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "DL B/s".into(),
                                            json_path: "dl_info_speed".into(),
                                            suffix: String::new(),
                                        },
                                        wallpaper_core::widgets::CustomApiField {
                                            label: "UL B/s".into(),
                                            json_path: "up_info_speed".into(),
                                            suffix: String::new(),
                                        },
                                    ];
                                    changed = true;
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("Label:");
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.custom_api_label)
                                            .desired_width(120.0),
                                    )
                                    .changed();
                                ui.label("Refresh (s):");
                                changed |= ui
                                    .add(
                                        egui::DragValue::new(&mut widget.custom_api_refresh_secs)
                                            .range(5..=3600),
                                    )
                                    .changed();
                            });
                            ui.horizontal(|ui| {
                                ui.label("JSON URL:");
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.custom_api_url)
                                            .hint_text("https://api.example.com/status.json")
                                            .desired_width(260.0),
                                    )
                                    .changed();
                            });
                            let mut remove_idx: Option<usize> = None;
                            for (idx, field) in widget.custom_api_fields.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::singleline(&mut field.label)
                                                .hint_text("Label")
                                                .desired_width(90.0),
                                        )
                                        .changed();
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::singleline(&mut field.json_path)
                                                .hint_text("data.items[0].value")
                                                .desired_width(150.0),
                                        )
                                        .changed();
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::singleline(&mut field.suffix)
                                                .hint_text("unit")
                                                .desired_width(48.0),
                                        )
                                        .changed();
                                    if ui.small_button("✕").clicked() {
                                        remove_idx = Some(idx);
                                    }
                                });
                            }
                            if let Some(idx) = remove_idx {
                                widget.custom_api_fields.remove(idx);
                                changed = true;
                            }
                            if widget.custom_api_fields.len() < 6
                                && ui.small_button("+ Add Field").clicked()
                            {
                                widget
                                    .custom_api_fields
                                    .push(wallpaper_core::widgets::CustomApiField {
                                        label: "Metric".to_string(),
                                        json_path: "value".to_string(),
                                        suffix: String::new(),
                                    });
                                changed = true;
                            }
                        }
                        DesktopWidgetKind::ServiceMonitor => {
                            let mut remove_idx: Option<usize> = None;
                            for (idx, svc) in widget.monitored_services.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::singleline(&mut svc.name)
                                                .hint_text("Name")
                                                .desired_width(100.0),
                                        )
                                        .changed();
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::singleline(&mut svc.url)
                                                .hint_text("https://example.com")
                                                .desired_width(210.0),
                                        )
                                        .changed();
                                    if ui.small_button("✕").clicked() {
                                        remove_idx = Some(idx);
                                    }
                                });
                            }
                            if let Some(idx) = remove_idx {
                                widget.monitored_services.remove(idx);
                                changed = true;
                            }
                            if widget.monitored_services.len() < 6
                                && ui.small_button("+ Add Service").clicked()
                            {
                                widget
                                    .monitored_services
                                    .push(wallpaper_core::widgets::MonitoredService {
                                        name: "Service".to_string(),
                                        url: "https://".to_string(),
                                    });
                                changed = true;
                            }
                        }
                        DesktopWidgetKind::RssFeed => {
                            ui.horizontal(|ui| {
                                ui.label("Title:");
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.rss_feed_title)
                                            .desired_width(120.0),
                                    )
                                    .changed();
                                ui.label("Feed URL:");
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.rss_feed_url)
                                            .hint_text("https://news.ycombinator.com/rss")
                                            .desired_width(220.0),
                                    )
                                    .changed();
                            });
                        }
                        DesktopWidgetKind::CalendarEvents => {
                            ui.horizontal(|ui| {
                                ui.label("iCal (.ics) URL:");
                                changed |= ui
                                    .add(
                                        egui::TextEdit::singleline(&mut widget.ical_url)
                                            .hint_text("https://example.com/calendar.ics")
                                            .desired_width(260.0),
                                    )
                                    .changed();
                            });
                        }
                    }
                });
                ui.add_space(6.0);
            }
            state.new_todo_text = new_todo_text;

            if let Some(city) = city_changed {
                state.sampler.set_weather_city(Some(city));
            }
            if changed {
                let _ = state.settings.save();
                if snapshot.connected {
                    self.send(
                        Command::SetWidgetsConfig(state.settings.clone()),
                        "Updating widget overlays…",
                    );
                }
            }

            // --- macOS Desktop Layout Mode ---
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("🍎 macOS Desktop Layout Mode").strong());
                let mac_active =
                    state.settings.mac_dock.enabled && state.settings.mac_top_bar.enabled;
                if ui
                    .button(if mac_active {
                        "Disable macOS Layout"
                    } else {
                        "Enable macOS Layout Preset"
                    })
                    .clicked()
                {
                    let next = !mac_active;
                    state.settings.mac_dock.enabled = next;
                    state.settings.mac_top_bar.enabled = next;
                    state.settings.mac_dock.hide_windows_taskbar = next;
                    if next {
                        state.settings.mac_dock.position = wallpaper_core::MacDockPosition::Top;
                    }
                    let _ = state.settings.save();
                    if snapshot.connected {
                        self.send(
                            Command::ApplyMacLayoutPreset { enabled: next },
                            if next {
                                "Enabled macOS Dock & Top Menu Bar!"
                            } else {
                                "Restored standard Windows desktop layout."
                            },
                        );
                    }
                }
            });
            ui.small("Floating frosted macOS Glass Dock, Top Menu Bar, and optional safe Windows Taskbar hide.");
            ui.add_space(6.0);

            let mut mac_changed = false;
            card_frame(&self.theme).show(ui, |ui| {
                ui.horizontal(|ui| {
                    mac_changed |= ui
                        .checkbox(&mut state.settings.mac_dock.enabled, "macOS Glass Dock")
                        .changed();
                    mac_changed |= ui
                        .checkbox(&mut state.settings.mac_top_bar.enabled, "macOS Top Menu Bar")
                        .changed();
                    mac_changed |= ui
                        .checkbox(
                            &mut state.settings.mac_dock.magnification,
                            "Hover Magnification",
                        )
                        .changed();
                });
                ui.horizontal(|ui| {
                    ui.label("Dock Position:");
                    mac_changed |= ui
                        .selectable_value(
                            &mut state.settings.mac_dock.position,
                            wallpaper_core::MacDockPosition::Top,
                            "Top (Default)",
                        )
                        .changed();
                    mac_changed |= ui
                        .selectable_value(
                            &mut state.settings.mac_dock.position,
                            wallpaper_core::MacDockPosition::Bottom,
                            "Bottom",
                        )
                        .changed();
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Dock Icon Size:");
                    mac_changed |= ui
                        .add(
                            egui::Slider::new(&mut state.settings.mac_dock.icon_size, 32..=68)
                                .suffix("px"),
                        )
                        .changed();
                    ui.label("Dock Opacity:");
                    mac_changed |= ui
                        .add(
                            egui::Slider::new(&mut state.settings.mac_dock.opacity, 0.30..=1.0)
                                .step_by(0.05),
                        )
                        .changed();
                    mac_changed |= ui
                        .checkbox(
                            &mut state.settings.mac_dock.hide_windows_taskbar,
                            "Hide Windows Taskbar (auto-restored on exit)",
                        )
                        .changed();
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Top Bar Height:");
                    mac_changed |= ui
                        .add(
                            egui::Slider::new(&mut state.settings.mac_top_bar.height, 24..=40)
                                .suffix("px"),
                        )
                        .changed();
                    ui.label("Opacity:");
                    mac_changed |= ui
                        .add(
                            egui::Slider::new(&mut state.settings.mac_top_bar.opacity, 0.30..=1.0)
                                .step_by(0.05),
                        )
                        .changed();
                    mac_changed |= ui
                        .checkbox(&mut state.settings.mac_top_bar.show_cpu_ram, "CPU/RAM")
                        .changed();
                    mac_changed |= ui
                        .checkbox(&mut state.settings.mac_top_bar.show_battery, "Battery")
                        .changed();
                    mac_changed |= ui
                        .checkbox(&mut state.settings.mac_top_bar.show_clock, "Clock")
                        .changed();
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.button("+ Add App to Dock…").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Apps & Shortcuts", &["exe", "lnk", "url"])
                            .pick_file()
                        {
                            let name = path
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("App")
                                .to_string();
                            state.settings.mac_dock.items.push(AppShortcutEntry {
                                id: format!("dock_{}", uuid::Uuid::new_v4()),
                                name,
                                target_path: path.to_string_lossy().to_string(),
                                custom_icon_path: None,
                            });
                            mac_changed = true;
                        }
                    }
                    if ui.button("↺ Reset Default Dock Apps").clicked() {
                        state.settings.mac_dock.items = wallpaper_core::default_mac_dock_items();
                        mac_changed = true;
                    }
                });
                let mut remove_dock_idx: Option<usize> = None;
                for (idx, item) in state.settings.mac_dock.items.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.small(&item.name);
                        if ui.small_button("Change Icon…").clicked() {
                            if let Some(img) = rfd::FileDialog::new()
                                .add_filter("Images & Icons", &["png", "jpg", "jpeg", "ico"])
                                .pick_file()
                            {
                                item.custom_icon_path = Some(img.to_string_lossy().to_string());
                                wallpaper_windows::clear_icon_cache();
                                mac_changed = true;
                            }
                        }
                        if ui.small_button("✕").clicked() {
                            remove_dock_idx = Some(idx);
                        }
                    });
                }
                if let Some(idx) = remove_dock_idx {
                    state.settings.mac_dock.items.remove(idx);
                    mac_changed = true;
                }
            });

            // --- Custom Desktop App Group Widgets ---
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("📁 Desktop App Group Widgets (Fences / App Library)").strong());
                if ui.button("+ New App Group").clicked() {
                    let count = state.settings.app_groups.len() + 1;
                    state.settings.app_groups.push(AppGroupWidgetConfig {
                        id: format!("grp_{}", uuid::Uuid::new_v4()),
                        title: format!("App Group {count}"),
                        enabled: true,
                        x: 700 + ((count as i32 - 1) * 32),
                        y: 64 + ((count as i32 - 1) * 32),
                        ..Default::default()
                    });
                    mac_changed = true;
                }
                if ui.button("📥 Import Desktop Shortcuts").clicked() {
                    #[cfg(windows)]
                    {
                        let shortcuts = wallpaper_windows::scan_desktop_shortcuts();
                        let items: Vec<AppShortcutEntry> = shortcuts
                            .iter()
                            .take(12)
                            .map(|s| AppShortcutEntry {
                                id: format!("lnk_{}", uuid::Uuid::new_v4()),
                                name: s.name.clone(),
                                target_path: s.target_path.clone(),
                                custom_icon_path: None,
                            })
                            .collect();
                        state.settings.app_groups.push(AppGroupWidgetConfig {
                            id: format!("grp_desktop_{}", uuid::Uuid::new_v4()),
                            title: "Desktop Apps".into(),
                            enabled: true,
                            x: 720,
                            y: 64,
                            columns: 4,
                            items,
                            ..Default::default()
                        });
                        mac_changed = true;
                    }
                }
            });
            ui.small("Group apps into floating desktop folders with real extracted icons and click-to-launch.");
            ui.add_space(6.0);

            let mut delete_grp_idx: Option<usize> = None;
            for (g_idx, grp) in state.settings.app_groups.iter_mut().enumerate() {
                card_frame(&self.theme).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        mac_changed |= ui.checkbox(&mut grp.enabled, "Show").changed();
                        mac_changed |= ui
                            .add(egui::TextEdit::singleline(&mut grp.title).desired_width(140.0))
                            .changed();
                        ui.label("Cols:");
                        mac_changed |= ui
                            .add(egui::DragValue::new(&mut grp.columns).range(2..=6))
                            .changed();
                        mac_changed |= ui.checkbox(&mut grp.locked, "Lock").changed();
                        if ui.small_button("🗑 Delete Group").clicked() {
                            delete_grp_idx = Some(g_idx);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Size:");
                        mac_changed |= ui
                            .add(egui::Slider::new(&mut grp.scale, 0.50..=2.20).step_by(0.05))
                            .changed();
                        for (lbl, ps) in [("S", 0.75_f32), ("M", 1.0), ("L", 1.3), ("XL", 1.6)] {
                            if ui.selectable_label((grp.scale - ps).abs() < 0.03, lbl).clicked() {
                                grp.scale = ps;
                                mac_changed = true;
                            }
                        }
                        ui.label("Opacity:");
                        mac_changed |= ui
                            .add(egui::Slider::new(&mut grp.opacity, 0.25..=1.0).step_by(0.05))
                            .changed();
                        let mut rgb = parse_hex_rgb_u8(&grp.accent_hex);
                        if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() {
                            grp.accent_hex = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                            mac_changed = true;
                        }
                        mac_changed |= ui
                            .add(egui::DragValue::new(&mut grp.x).speed(2.0).prefix("X "))
                            .changed();
                        mac_changed |= ui
                            .add(egui::DragValue::new(&mut grp.y).speed(2.0).prefix("Y "))
                            .changed();
                        if ui.button("+ Add App / Shortcut…").clicked() {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Apps & Shortcuts", &["exe", "lnk", "url"])
                                .pick_file()
                            {
                                let name = path
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("App")
                                    .to_string();
                                grp.items.push(AppShortcutEntry {
                                    id: format!("app_{}", uuid::Uuid::new_v4()),
                                    name,
                                    target_path: path.to_string_lossy().to_string(),
                                    custom_icon_path: None,
                                });
                                mac_changed = true;
                            }
                        }
                    });
                    let mut remove_item_idx: Option<usize> = None;
                    for (i_idx, item) in grp.items.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.small(&item.name);
                            if ui.small_button("Change Icon…").clicked() {
                                if let Some(img) = rfd::FileDialog::new()
                                    .add_filter("Images & Icons", &["png", "jpg", "jpeg", "ico"])
                                    .pick_file()
                                {
                                    item.custom_icon_path = Some(img.to_string_lossy().to_string());
                                    wallpaper_windows::clear_icon_cache();
                                    mac_changed = true;
                                }
                            }
                            if ui.small_button("✕").clicked() {
                                remove_item_idx = Some(i_idx);
                            }
                        });
                    }
                    if let Some(idx) = remove_item_idx {
                        grp.items.remove(idx);
                        mac_changed = true;
                    }
                });
                ui.add_space(4.0);
            }
            if let Some(idx) = delete_grp_idx {
                state.settings.app_groups.remove(idx);
                mac_changed = true;
            }

            if mac_changed {
                let _ = state.settings.save();
                if snapshot.connected {
                    self.send(
                        Command::SetWidgetsConfig(state.settings.clone()),
                        "Updated macOS layout & app groups…",
                    );
                }
            }

            // --- Desktop Icons Customizer ---
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);
            ui.label(egui::RichText::new("🎨 Desktop Icons Customizer").strong());
            ui.small("Swap Windows system icons & desktop shortcuts, apply built-in icon packs, or resize Explorer icons.");
            ui.add_space(6.0);

            card_frame(&self.theme).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Desktop Icon Size:");
                    for sz in [
                        wallpaper_windows::DesktopIconSize::Small,
                        wallpaper_windows::DesktopIconSize::Medium,
                        wallpaper_windows::DesktopIconSize::Large,
                    ] {
                        if ui.button(sz.label()).clicked() {
                            #[cfg(windows)]
                            {
                                match wallpaper_windows::set_desktop_icon_size(sz) {
                                    Ok(()) => {
                                        self.notice = format!("Set desktop icons to {}.", sz.label());
                                    }
                                    Err(e) => {
                                        self.notice = format!("Icon size error: {e}");
                                    }
                                }
                            }
                        }
                    }
                    ui.separator();
                    ui.label("Icon Packs:");
                    for pack in wallpaper_windows::IconPackTheme::ALL {
                        if ui.button(pack.label()).clicked() {
                            #[cfg(windows)]
                            {
                                match wallpaper_windows::apply_icon_pack(pack) {
                                    Ok(msg) => self.notice = msg,
                                    Err(e) => self.notice = format!("Icon pack error: {e}"),
                                }
                            }
                        }
                    }
                    if ui.button("↺ Restore Windows Defaults").clicked() {
                        #[cfg(windows)]
                        {
                            match wallpaper_windows::restore_default_system_icons() {
                                Ok(msg) => self.notice = msg,
                                Err(e) => self.notice = format!("Restore error: {e}"),
                            }
                        }
                    }
                });

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.small("System Icons:");
                    for kind in wallpaper_windows::SystemIconKind::ALL {
                        if ui.button(format!("Change {}…", kind.label())).clicked() {
                            if let Some(img) = rfd::FileDialog::new()
                                .add_filter("Images & Icons", &["png", "jpg", "jpeg", "ico"])
                                .pick_file()
                            {
                                #[cfg(windows)]
                                {
                                    match wallpaper_windows::set_system_icon(kind, &img) {
                                        Ok(()) => {
                                            self.notice =
                                                format!("Updated {} desktop icon!", kind.label());
                                        }
                                        Err(e) => {
                                            self.notice = format!("Failed to set icon: {e}");
                                        }
                                    }
                                }
                            }
                        }
                    }
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.small(format!(
                        "Desktop Shortcuts ({} .lnk found):",
                        state.desktop_shortcuts.len()
                    ));
                    if ui.small_button("🔄 Refresh").clicked() {
                        #[cfg(windows)]
                        {
                            state.desktop_shortcuts = wallpaper_windows::scan_desktop_shortcuts();
                        }
                    }
                });
                for sc in state.desktop_shortcuts.iter().take(10) {
                    ui.horizontal(|ui| {
                        ui.small(&sc.name);
                        if ui.small_button("Change Icon…").clicked() {
                            if let Some(img) = rfd::FileDialog::new()
                                .add_filter("Images & Icons", &["png", "jpg", "jpeg", "ico"])
                                .pick_file()
                            {
                                #[cfg(windows)]
                                {
                                    match wallpaper_windows::set_shortcut_icon(&sc.lnk_path, &img) {
                                        Ok(()) => {
                                            self.notice =
                                                format!("Updated '{}' shortcut icon!", sc.name);
                                        }
                                        Err(e) => {
                                            self.notice = format!("Failed to update shortcut: {e}");
                                        }
                                    }
                                }
                            }
                        }
                    });
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("Imported Icon Pack Library (VSThemes / .zip / .rar / .7z)")
                        .strong(),
                );
                ui.small("Tip: Download icon packs from vsthemes.org with the Browser Companion Extension — .zip, .rar, and .7z icon packs are auto-imported here.");
                ui.add_space(4.0);

                ui.horizontal_wrapped(|ui| {
                    if ui.button("+ Import Icon Pack (.zip/.rar/.7z)…").clicked() {
                        if let Some(archive) = rfd::FileDialog::new()
                            .add_filter("Icon Pack Archives", &["zip", "rar", "7z"])
                            .pick_file()
                        {
                            let path_str = archive.to_string_lossy().to_string();
                            if snapshot.connected {
                                self.send(
                                    Command::ImportIconPack {
                                        path: path_str,
                                        name: None,
                                        source_url: None,
                                    },
                                    "Importing icon pack archive…",
                                );
                                state.packs_refresh_at =
                                    Some(Instant::now() + Duration::from_millis(900));
                            } else {
                                match wallpaper_core::import_icon_pack_archive(&archive, None, None, false) {
                                    Ok(Some(pack)) => {
                                        state.imported_packs =
                                            wallpaper_core::list_imported_icon_packs();
                                        self.notice = format!(
                                            "Imported icon pack '{}' ({} icons).",
                                            pack.name, pack.icon_count
                                        );
                                    }
                                    Ok(None) => {
                                        self.notice =
                                            "Archive contained no supported icons.".into();
                                    }
                                    Err(e) => {
                                        self.notice = format!("Icon pack import failed: {e}");
                                    }
                                }
                            }
                        }
                    }
                    if ui.button("🔄 Refresh Packs").clicked() {
                        state.imported_packs = wallpaper_core::list_imported_icon_packs();
                        self.notice = format!(
                            "Refreshed icon packs ({} available).",
                            state.imported_packs.len()
                        );
                    }
                    if ui.button("↺ Restore All Windows Defaults").clicked() {
                        if snapshot.connected {
                            self.send(
                                Command::RestoreAllIcons,
                                "Restoring all Windows system & shortcut icons to defaults…",
                            );
                        } else {
                            #[cfg(windows)]
                            {
                                match wallpaper_windows::restore_all_icons(&mut state.settings) {
                                    Ok((shortcuts, widgets_restored)) => {
                                        let _ = state.settings.save();
                                        self.notice = format!(
                                            "Restored Windows system icons, {shortcuts} shortcuts, and {widgets_restored} dock/group icons."
                                        );
                                    }
                                    Err(e) => self.notice = format!("Restore error: {e}"),
                                }
                            }
                        }
                    }
                });

                ui.add_space(6.0);
                if state.imported_packs.is_empty() {
                    ui.small("No imported icon packs yet. Click '+ Import Icon Pack' or download one via the browser extension.");
                } else {
                    const PAGE_SIZE: usize = 24;
                    let packs_snapshot = state.imported_packs.clone();
                    let mut pack_to_delete: Option<String> = None;

                    for pack in &packs_snapshot {
                        let is_expanded = state.expanded_pack_id.as_deref() == Some(&pack.id);
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(&pack.name);
                            ui.small(format!("({} icons)", pack.icon_count));
                            if ui.small_button("Auto-Match & Apply").clicked() {
                                if snapshot.connected {
                                    self.send(
                                        Command::ApplyIconPack {
                                            pack_id: pack.id.clone(),
                                        },
                                        &format!("Auto-matching & applying '{}'…", pack.name),
                                    );
                                } else {
                                    #[cfg(windows)]
                                    {
                                        match wallpaper_windows::apply_imported_icon_pack(
                                            pack,
                                            &mut state.settings,
                                        ) {
                                            Ok(report) => {
                                                let _ = state.settings.save();
                                                self.notice = format!(
                                                    "Applied '{}': {} system, {} shortcuts.",
                                                    pack.name,
                                                    report.system_matched,
                                                    report.shortcuts_matched
                                                );
                                            }
                                            Err(e) => {
                                                self.notice = format!("Apply failed: {e}");
                                            }
                                        }
                                    }
                                }
                            }
                            let browse_lbl = if is_expanded {
                                "Collapse"
                            } else {
                                "Browse & Pick"
                            };
                            if ui.small_button(browse_lbl).clicked() {
                                state.pack_preview_textures.clear();
                                state.pack_preview_failed.clear();
                                state.selected_pack_icon = None;
                                state.pack_page = 0;
                                if is_expanded {
                                    state.expanded_pack_id = None;
                                } else {
                                    state.expanded_pack_id = Some(pack.id.clone());
                                }
                            }
                            if ui.small_button("Delete").clicked() {
                                pack_to_delete = Some(pack.id.clone());
                            }
                        });

                        if state.expanded_pack_id.as_deref() == Some(&pack.id) {
                            let total_icons = pack.icons.len();
                            let total_pages = total_icons.div_ceil(PAGE_SIZE).max(1);
                            if state.pack_page >= total_pages {
                                state.pack_page = total_pages - 1;
                            }
                            let start = state.pack_page * PAGE_SIZE;
                            let end = (start + PAGE_SIZE).min(total_icons);
                            let page_entries = &pack.icons[start..end];

                            // Lazy-load up to 4 thumbnails per frame for the active page only.
                            let mut decoded_this_frame = 0usize;
                            let mut any_pending = false;
                            for entry in page_entries {
                                let p = PathBuf::from(&entry.file_path);
                                if !state.pack_preview_textures.contains_key(&p)
                                    && !state.pack_preview_failed.contains(&p)
                                {
                                    if decoded_this_frame < 4 {
                                        decoded_this_frame += 1;
                                        if let Some(tex) =
                                            load_icon_preview_texture(ui.ctx(), &p)
                                        {
                                            state.pack_preview_textures.insert(p, tex);
                                        } else {
                                            state.pack_preview_failed.insert(p);
                                        }
                                    } else {
                                        any_pending = true;
                                    }
                                }
                            }
                            if any_pending {
                                ui.ctx().request_repaint();
                            }

                            ui.indent(format!("pack_gallery_{}", pack.id), |ui| {
                                ui.horizontal(|ui| {
                                    if ui
                                        .add_enabled(state.pack_page > 0, egui::Button::new("◀ Prev"))
                                        .clicked()
                                    {
                                        state.pack_page -= 1;
                                        state.pack_preview_textures.clear();
                                        state.pack_preview_failed.clear();
                                    }
                                    ui.small(format!(
                                        "Page {} / {} ({}–{} of {})",
                                        state.pack_page + 1,
                                        total_pages,
                                        start + 1,
                                        end,
                                        total_icons
                                    ));
                                    if ui
                                        .add_enabled(
                                            state.pack_page + 1 < total_pages,
                                            egui::Button::new("Next ▶"),
                                        )
                                        .clicked()
                                    {
                                        state.pack_page += 1;
                                        state.pack_preview_textures.clear();
                                        state.pack_preview_failed.clear();
                                    }
                                });

                                ui.horizontal_wrapped(|ui| {
                                    for entry in page_entries {
                                        let p = PathBuf::from(&entry.file_path);
                                        let selected = state
                                            .selected_pack_icon
                                            .as_ref()
                                            .is_some_and(|s| s.file_path == entry.file_path);
                                        let btn_resp = if let Some(tex) =
                                            state.pack_preview_textures.get(&p)
                                        {
                                            ui.add(
                                                egui::Button::image_and_text(
                                                    egui::load::SizedTexture::new(
                                                        tex.id(),
                                                        egui::vec2(32.0, 32.0),
                                                    ),
                                                    &entry.name,
                                                )
                                                .selected(selected),
                                            )
                                        } else {
                                            ui.add(
                                                egui::Button::new(&entry.name).selected(selected),
                                            )
                                        };
                                        if btn_resp
                                            .on_hover_text("Click to assign to a System Icon or Desktop Shortcut")
                                            .clicked()
                                        {
                                            state.selected_pack_icon = Some(entry.clone());
                                        }
                                    }
                                });

                                if let Some(chosen) = state.selected_pack_icon.clone() {
                                    ui.add_space(4.0);
                                    card_frame(&self.theme).show(ui, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.strong(format!("Assign '{}':", chosen.name));
                                            for kind in wallpaper_windows::SystemIconKind::ALL {
                                                if ui.small_button(kind.label()).clicked() {
                                                    #[cfg(windows)]
                                                    {
                                                        match wallpaper_windows::set_system_icon(
                                                            kind,
                                                            Path::new(&chosen.file_path),
                                                        ) {
                                                            Ok(()) => {
                                                                self.notice = format!(
                                                                    "Assigned '{}' to {}!",
                                                                    chosen.name,
                                                                    kind.label()
                                                                );
                                                                state.selected_pack_icon = None;
                                                            }
                                                            Err(e) => {
                                                                self.notice = format!(
                                                                    "Failed to set system icon: {e}"
                                                                );
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            if !state.desktop_shortcuts.is_empty() {
                                                let mut clear_selected = false;
                                                egui::ComboBox::from_id_salt("assign_pack_icon_sc")
                                                    .selected_text("Assign to Shortcut…")
                                                    .show_ui(ui, |ui| {
                                                        for sc in &state.desktop_shortcuts {
                                                            if ui.selectable_label(false, &sc.name).clicked() {
                                                                #[cfg(windows)]
                                                                {
                                                                    match wallpaper_windows::set_shortcut_icon(
                                                                        &sc.lnk_path,
                                                                        Path::new(&chosen.file_path),
                                                                    ) {
                                                                        Ok(()) => {
                                                                            self.notice = format!(
                                                                                "Assigned '{}' to '{}'!",
                                                                                chosen.name, sc.name
                                                                            );
                                                                            clear_selected = true;
                                                                        }
                                                                        Err(e) => {
                                                                            self.notice = format!(
                                                                                "Failed to update shortcut: {e}"
                                                                            );
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    });
                                                if clear_selected {
                                                    state.selected_pack_icon = None;
                                                }
                                            }
                                            if ui.small_button("Cancel").clicked() {
                                                state.selected_pack_icon = None;
                                            }
                                        });
                                    });
                                }
                            });
                        }
                    }

                    if let Some(del_id) = pack_to_delete {
                        if state.expanded_pack_id.as_deref() == Some(del_id.as_str()) {
                            state.expanded_pack_id = None;
                            state.pack_preview_textures.clear();
                            state.pack_preview_failed.clear();
                            state.selected_pack_icon = None;
                        }
                        if snapshot.connected {
                            self.send(
                                Command::DeleteIconPack {
                                    pack_id: del_id.clone(),
                                },
                                "Deleting icon pack…",
                            );
                            state.imported_packs.retain(|p| p.id != del_id);
                            state.packs_refresh_at =
                                Some(Instant::now() + Duration::from_millis(600));
                        } else if let Err(e) = wallpaper_core::delete_imported_icon_pack(&del_id) {
                            self.notice = format!("Delete failed: {e}");
                        } else {
                            state.imported_packs.retain(|p| p.id != del_id);
                            self.notice = "Deleted icon pack.".into();
                        }
                    }
                }
            });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);

            // --- Standalone HTML5 Interactive Wallpapers ---
            ui.label(egui::RichText::new("Standalone HTML5 Interactive Widgets").strong());
            ui.small(
                "Full-screen interactive Web/Canvas wallpapers rendered behind your desktop icons.",
            );
            ui.add_space(6.0);

            for html_widget in get_builtin_widgets() {
                card_frame(&self.theme).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(&html_widget.title).strong());
                                ui.small(&html_widget.badge);
                            });
                            ui.small(&html_widget.description);
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("Apply Wallpaper")
                                            .color(egui::Color32::WHITE),
                                    )
                                    .fill(accent),
                                )
                                .clicked()
                            {
                                if let Ok(path) = ensure_widget_file(&html_widget) {
                                    let source = if snapshot.connected {
                                        path.file_name()
                                            .map(|n| {
                                                format!(
                                                    "http://127.0.0.1:24242/web/widgets/{}",
                                                    n.to_string_lossy()
                                                )
                                            })
                                            .unwrap_or_else(|| path.to_string_lossy().to_string())
                                    } else {
                                        path.to_string_lossy().to_string()
                                    };
                                    self.pending_apply_source = Some(source.clone());
                                    self.send(
                                        Command::ImportWallpaper {
                                            path: source,
                                            title: Some(html_widget.title.clone()),
                                            replace_existing: false,
                                        },
                                        &format!("Applying '{}'…", html_widget.title),
                                    );
                                }
                            }
                            if ui.button("Preview").clicked() {
                                if let Ok(path) = ensure_widget_file(&html_widget) {
                                    let url = if snapshot.connected {
                                        path.file_name()
                                            .map(|n| {
                                                format!(
                                                    "http://127.0.0.1:24242/web/widgets/{}",
                                                    n.to_string_lossy()
                                                )
                                            })
                                            .unwrap_or_else(|| {
                                                format!(
                                                    "file:///{}",
                                                    path.to_string_lossy().replace('\\', "/")
                                                )
                                            })
                                    } else {
                                        format!(
                                            "file:///{}",
                                            path.to_string_lossy().replace('\\', "/")
                                        )
                                    };
                                    open_preview_url(&url);
                                }
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
        });
    }
}
