use super::theme::{color_to_hex, ThemePreset};
use super::*;

impl DesktopApp {
    pub(super) fn render_appearance(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.heading(self.i18n.t("appearance.heading"));
        ui.label(
            egui::RichText::new(
                "Saved locally in the UI process. Changing the theme never restarts playback.",
            )
            .small()
            .color(secondary_text(&self.theme)),
        );
        if snapshot.auto_accent_sync {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(
                    "Auto-accent sync is enabled in Settings — active wallpaper colors override the accent color while playing.",
                )
                .small()
                .color(warning_color(&self.theme)),
            );
        }
        ui.add_space(10.0);

        let mut user_theme = self
            .auto_accent_base_theme
            .clone()
            .unwrap_or_else(|| self.theme.clone());
        let theme_before = user_theme.clone();
        let (accent, background, dark) = user_theme.colors();

        card_frame(&self.theme).show(ui, |ui| {
            ui.strong("Theme presets");
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for preset in ThemePreset::ALL {
                    let preview_theme = UiTheme {
                        preset,
                        ..user_theme.clone()
                    };
                    let (p_acc, p_bg, p_dark) = preview_theme.colors();
                    let active = user_theme.preset == preset;
                    let card_resp = egui::Frame::none()
                        .fill(p_bg)
                        .stroke(egui::Stroke::new(
                            if active { 2.0_f32 } else { 1.0_f32 },
                            if active {
                                p_acc
                            } else if p_dark {
                                egui::Color32::from_rgb(45, 50, 66)
                            } else {
                                egui::Color32::from_rgb(186, 198, 214)
                            },
                        ))
                        .rounding(egui::Rounding::same(8.0))
                        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (swatch_rect, _) = ui.allocate_exact_size(
                                    egui::vec2(12.0, 12.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().circle_filled(swatch_rect.center(), 5.5, p_acc);
                                ui.label(
                                    egui::RichText::new(preset.label())
                                        .size(12.0)
                                        .color(primary_text(&preview_theme)),
                                );
                            });
                        })
                        .response
                        .interact(egui::Sense::click());
                    if card_resp.clicked() {
                        user_theme.preset = preset;
                        user_theme.sync_from_preset();
                    }
                }
            });
            ui.add_space(6.0);
            if ui.button("Reset to default").clicked() {
                user_theme = UiTheme::default();
            }
        });

        ui.add_space(6.0);

        card_frame(&self.theme).show(ui, |ui| {
            ui.strong("Colors");
            ui.add_space(4.0);
            let mut accent_edit = accent;
            let mut background_edit = background;
            ui.horizontal(|ui| {
                ui.label("Accent");
                if ui.color_edit_button_srgba(&mut accent_edit).changed() {
                    user_theme.preset = ThemePreset::Custom;
                    user_theme.accent = color_to_hex(accent_edit);
                }
                ui.label("Background");
                if ui.color_edit_button_srgba(&mut background_edit).changed() {
                    user_theme.preset = ThemePreset::Custom;
                    user_theme.background = color_to_hex(background_edit);
                }
            });
            let mut dark_edit = dark;
            if ui.checkbox(&mut dark_edit, "Dark theme").changed() {
                user_theme.preset = ThemePreset::Custom;
                user_theme.dark_mode = dark_edit;
                // Keep the background readable when flipping polarity.
                let bg = background_edit;
                let bg_lum =
                    0.2126 * (bg.r() as f32) + 0.7152 * (bg.g() as f32) + 0.0722 * (bg.b() as f32);
                if dark_edit && bg_lum > 140.0 {
                    user_theme.background = "#0A0B0E".into();
                } else if !dark_edit && bg_lum < 120.0 {
                    user_theme.background = "#DCE4EE".into();
                }
            }
        });

        ui.add_space(6.0);

        card_frame(&self.theme).show(ui, |ui| {
            ui.strong("Layout");
            ui.add_space(4.0);
            let mut scale = user_theme.scale;
            if ui
                .add(egui::Slider::new(&mut scale, 0.85..=1.25).text("UI scale"))
                .changed()
            {
                user_theme.scale = scale;
            }
            ui.small("Compact for small laptops, larger for high-DPI displays.");
        });

        ui.add_space(6.0);

        card_frame(&self.theme).show(ui, |ui| {
            ui.strong("Preview");
            ui.add_space(6.0);
            let mut preview_volume = 65_u32;
            ui.horizontal(|ui| {
                let _ = ui.add(
                    egui::Button::new(
                        egui::RichText::new("Primary button")
                            .strong()
                            .color(egui::Color32::WHITE),
                    )
                    .fill(accent),
                );
                let _ = ui.button("Secondary");
                egui::Frame::none()
                    .fill(badge_fill(&self.theme))
                    .rounding(egui::Rounding::same(6.0))
                    .inner_margin(egui::Margin::symmetric(8.0, 3.0))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new("● Active")
                                .small()
                                .strong()
                                .color(success_color(&self.theme)),
                        );
                    });
                ui.add(egui::Slider::new(&mut preview_volume, 0..=100).text("Volume"));
            });
            ui.add_space(4.0);
            ui.label("Sample text uses the active theme colors.");
            ui.label(
                egui::RichText::new("Secondary muted helper text for contrast verification.")
                    .small()
                    .color(secondary_text(&self.theme)),
            );
        });

        if user_theme != theme_before {
            user_theme.save();
            self.theme = user_theme;
            // Clear cached auto-accent base so future wallpaper tints build on the
            // newly saved user theme instead of reverting to the old one.
            self.auto_accent_base_theme = None;
            self.last_auto_accent_rgb = None;
            self.theme.apply(ui.ctx());
        }
    }
}
