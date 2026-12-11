use super::extension::open_url_in_default_browser;
use super::theme::{muted_color, subtle_frame};
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum BrowseCategory {
    #[default]
    All,
    LiveWallpapers,
    Static4K,
    IconPacks,
}

struct BrowseSite {
    name: &'static str,
    url: &'static str,
    category: BrowseCategory,
    badge: &'static str,
    description: &'static str,
    import_hint: &'static str,
}

const BROWSE_SITES: &[BrowseSite] = &[
    BrowseSite {
        name: "DesktopHut",
        url: "https://www.desktophut.com/",
        category: BrowseCategory::LiveWallpapers,
        badge: "4K Scenes & MP4",
        description: "Interactive 4K web scenes with live clocks/effects and looping HD MP4 wallpapers.",
        import_hint: "1-click 'Set in RustWallpaper' button + auto-import .zip / .mp4",
    },
    BrowseSite {
        name: "MotionBGs",
        url: "https://motionbgs.com/",
        category: BrowseCategory::LiveWallpapers,
        badge: "4K & HD MP4",
        description: "High-bitrate 4K (3840x2160) and 1080p animated backgrounds across anime, gaming, and abstract.",
        import_hint: "1-click 'Set 4K in RustWallpaper' + auto-import .mp4 downloads",
    },
    BrowseSite {
        name: "MyLiveWallpapers",
        url: "https://mylivewallpapers.com/",
        category: BrowseCategory::LiveWallpapers,
        badge: "4K ZIP & MP4",
        description: "Curated 4K desktop live wallpaper archives and mobile loops with zero watermark.",
        import_hint: "1-click 'Set 4K in RustWallpaper' + auto-extract desktop .zip",
    },
    BrowseSite {
        name: "MoeWalls",
        url: "https://moewalls.com/",
        category: BrowseCategory::LiveWallpapers,
        badge: "Anime & Gaming MP4",
        description: "Popular anime, cyberpunk, and fantasy live wallpaper collection ready for desktop playback.",
        import_hint: "1-click 'Set in RustWallpaper' + auto-import .mp4 / .zip",
    },
    BrowseSite {
        name: "Steam Workshop",
        url: "https://steamcommunity.com/workshop/browse/?appid=431960",
        category: BrowseCategory::LiveWallpapers,
        badge: "Workshop Previews",
        description: "Browse Wallpaper Engine Workshop items and send video/image previews straight to your desktop.",
        import_hint: "1-click card badge & item-page 'Set as Wallpaper' button",
    },
    BrowseSite {
        name: "Wallhaven",
        url: "https://wallhaven.cc/toplist",
        category: BrowseCategory::Static4K,
        badge: "4K / 8K Static",
        description: "Crisp ultra-high-resolution static wallpapers with clean tagging and zero compression.",
        import_hint: "1-click full-resolution import on any wallpaper page",
    },
    BrowseSite {
        name: "Pixabay Videos",
        url: "https://pixabay.com/videos/search/wallpaper/",
        category: BrowseCategory::Static4K,
        badge: "Royalty-Free Loops",
        description: "Free 4K & HD nature, space, and abstract motion loops without account sign-in.",
        import_hint: "Hover any video for 'Set as Wallpaper' badge",
    },
    BrowseSite {
        name: "Pinterest",
        url: "https://www.pinterest.com/search/pins/?q=4k%20live%20wallpaper",
        category: BrowseCategory::LiveWallpapers,
        badge: "Pins & Video Loops",
        description: "Discover aesthetic vertical and widescreen video pins and high-res artwork.",
        import_hint: "Hover any pin for exact-pin 'Set as Wallpaper' import",
    },
    BrowseSite {
        name: "VSThemes Icon Packs",
        url: "https://vsthemes.org/en/icon/",
        category: BrowseCategory::IconPacks,
        badge: ".ico / .png Archives",
        description: "Custom Windows desktop & folder icon packs (.zip / .rar / .7z) ready for 1-click theming.",
        import_hint: "1-click 'Import Icon Pack' + auto-import downloaded archives",
    },
];

impl DesktopApp {
    pub(super) fn render_browse(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        let dark = self.theme.dark_mode;
        let accent = accent_color(&self.theme);
        let muted = muted_color(&self.theme);

        ui.horizontal(|ui| {
            ui.heading("Browse Wallpapers & Icon Packs");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("Extension Setup")
                    .on_hover_text("Open Browser Companion Extension setup & status")
                    .clicked()
                {
                    self.page = Page::Extension;
                }
                if snapshot.extension_status.registered {
                    ui.colored_label(egui::Color32::from_rgb(34, 197, 94), "● Extension Ready");
                } else {
                    ui.colored_label(
                        egui::Color32::from_rgb(245, 158, 11),
                        "● Extension Not Registered",
                    );
                }
            });
        });
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(
                "Zero embedded browser RAM: pick a supported site to open in your browser and 1-click import directly into RustWallpaper.",
            )
            .small()
            .color(muted),
        );
        ui.add_space(8.0);

        // Category filter pills + Browser launch mode toggle
        card_frame(&self.theme).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (cat, label) in [
                    (BrowseCategory::All, "All Sites"),
                    (BrowseCategory::LiveWallpapers, "Live Wallpapers"),
                    (BrowseCategory::Static4K, "4K Static & Video"),
                    (BrowseCategory::IconPacks, "Icon Packs"),
                ] {
                    if ui
                        .selectable_label(self.browse_category == cat, label)
                        .clicked()
                    {
                        self.browse_category = cat;
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.checkbox(
                        &mut self.browse_use_isolated,
                        "Open in Isolated Extension Browser",
                    )
                    .on_hover_text(
                        "When checked, opens sites in a dedicated Chromium profile with the extension pre-loaded instead of your default browser.",
                    );
                });
            });
        });

        ui.add_space(8.0);

        // Scrollable 2-column site directory cards
        let filtered: Vec<&BrowseSite> = BROWSE_SITES
            .iter()
            .filter(|s| {
                self.browse_category == BrowseCategory::All || s.category == self.browse_category
            })
            .collect();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for pair in filtered.chunks(2) {
                    ui.columns(2, |cols| {
                        for (idx, site) in pair.iter().enumerate() {
                            let col_ui = &mut cols[idx];
                            card_frame(&self.theme).show(col_ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(site.name).strong().size(14.5));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            egui::Frame::none()
                                                .fill(soft_accent(&self.theme))
                                                .rounding(egui::Rounding::same(6.0))
                                                .inner_margin(egui::Margin::symmetric(7.0, 2.0))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        egui::RichText::new(site.badge)
                                                            .small()
                                                            .strong()
                                                            .color(accent),
                                                    );
                                                });
                                        },
                                    );
                                });
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new(site.description).small());
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(site.import_hint)
                                        .small()
                                        .color(muted),
                                );
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("Open Site ↗")
                                                    .color(egui::Color32::WHITE)
                                                    .strong(),
                                            )
                                            .fill(accent),
                                        )
                                        .clicked()
                                    {
                                        self.open_browse_url(site.name, site.url);
                                    }

                                    if ui
                                        .button("Copy URL")
                                        .on_hover_text(site.url)
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(site.url.to_string());
                                        self.notice = format!("Copied {} URL to clipboard.", site.name);
                                    }
                                });
                            });
                            col_ui.add_space(6.0);
                        }
                    });
                }

                ui.add_space(6.0);
                subtle_frame(&self.theme).show(ui, |ui| {
                    ui.label(egui::RichText::new("Direct Wallpaper URL Import").strong());
                    ui.small(
                        "Paste a direct .mp4 / .zip / image URL or a DesktopHut, MotionBGs, or MyLiveWallpapers page link:",
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.direct_url_input)
                                .desired_width((ui.available_width() - 210.0).max(200.0))
                                .hint_text("https://motionbgs.com/... or https://www.desktophut.com/..."),
                        );
                        let enter_pressed =
                            resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("Download & Apply")
                                        .color(egui::Color32::WHITE),
                                )
                                .fill(accent),
                            )
                            .clicked()
                            || enter_pressed
                        {
                            self.start_direct_url_download(true);
                        }
                        if ui.button("Save Only").clicked() {
                            self.start_direct_url_download(false);
                        }
                    });
                });

                if !dark {
                    ui.add_space(4.0);
                }
            });
    }

    fn open_browse_url(&mut self, name: &str, url: &str) {
        if self.browse_use_isolated {
            match wallpaper_windows::launch_browser_with_extension_url(None, url) {
                Ok(()) => {
                    self.notice = format!("Opened {name} in isolated extension browser.");
                }
                Err(e) => {
                    self.notice = format!("Failed to launch isolated browser: {e}");
                }
            }
        } else {
            open_url_in_default_browser(url);
            self.notice = format!("Opened {name} in your default browser.");
        }
    }
}
