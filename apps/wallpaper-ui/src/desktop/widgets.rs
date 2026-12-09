use super::*;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use wallpaper_core::telemetry::{SystemStats, TelemetrySampler};
use wallpaper_core::widgets::{
    ensure_widget_file, get_builtin_widgets, DesktopWidgetKind, WidgetOverlaySettings,
};

struct WidgetsTabState {
    sampler: TelemetrySampler,
    stats: SystemStats,
    last_sample: Instant,
    settings: WidgetOverlaySettings,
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
                }
            }
        }

        let accent = accent_color(&self.theme);
        let stats = if snapshot.connected && snapshot.system_stats.cpu_cores > 0 {
            snapshot.system_stats.clone()
        } else {
            state.stats.clone()
        };

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.heading("Desktop Widgets & Live Telemetry");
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
            });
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

            // --- Floating Desktop Overlays (4 widgets) ---
            ui.label(egui::RichText::new("Floating Desktop Overlays").strong());
            ui.small(
                "Transparent, always-on-desktop cards. Unlock to drag anywhere on your screen.",
            );
            ui.add_space(6.0);

            let mut changed = false;
            let mut city_changed: Option<String> = None;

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
                            changed |= ui
                                .checkbox(&mut widget.locked, "Lock Click-Through")
                                .changed();
                            ui.small(format!("Pos ({}, {})", widget.x, widget.y));
                        });
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Scale");
                        changed |= ui
                            .add(egui::Slider::new(&mut widget.scale, 0.6..=2.0).step_by(0.05))
                            .changed();
                        ui.add_space(12.0);
                        ui.label("Opacity");
                        changed |= ui
                            .add(egui::Slider::new(&mut widget.opacity, 0.2..=1.0).step_by(0.05))
                            .changed();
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
                    }
                });
                ui.add_space(6.0);
            }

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
