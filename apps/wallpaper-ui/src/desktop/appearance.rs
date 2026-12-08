use super::theme::{color_to_hex, ThemePreset};
use super::*;

impl DesktopApp {
    pub(super) fn render_appearance(&mut self, ui: &mut egui::Ui) {
        ui.heading("Appearance");
        ui.small("Saved locally in the UI process. Changing the theme never restarts playback.");
        ui.add_space(6.0);

        let theme_before = self.theme.clone();
        let (accent, background, dark) = self.theme.colors();

        card_frame(&self.theme).show(ui, |ui| {
            ui.strong("Theme presets");
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for preset in ThemePreset::ALL {
                    let preview_theme = UiTheme {
                        preset,
                        ..self.theme.clone()
                    };
                    let (p_acc, p_bg, _) = preview_theme.colors();
                    let active = self.theme.preset == preset;
                    let card_resp = egui::Frame::none()
                        .fill(p_bg)
                        .stroke(egui::Stroke::new(
                            if active { 2.0_f32 } else { 1.0_f32 },
                            if active {
                                p_acc
                            } else {
                                egui::Color32::from_rgb(45, 50, 66)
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
                                        .color(if preview_theme.colors().2 {
                                            egui::Color32::from_rgb(236, 239, 245)
                                        } else {
                                            egui::Color32::from_rgb(20, 24, 34)
                                        }),
                                );
                            });
                        })
                        .response
                        .interact(egui::Sense::click());
                    if card_resp.clicked() {
                        self.theme.preset = preset;
                    }
                }
            });
            ui.add_space(6.0);
            if ui.button("Reset to default").clicked() {
                self.theme = UiTheme::default();
            }
        });

        card_frame(&self.theme).show(ui, |ui| {
            ui.strong("Colors");
            ui.add_space(4.0);
            let mut accent_edit = accent;
            let mut background_edit = background;
            ui.horizontal(|ui| {
                ui.label("Accent");
                if ui.color_edit_button_srgba(&mut accent_edit).changed() {
                    self.theme.preset = ThemePreset::Custom;
                    self.theme.accent = color_to_hex(accent_edit);
                }
                ui.label("Background");
                if ui.color_edit_button_srgba(&mut background_edit).changed() {
                    self.theme.preset = ThemePreset::Custom;
                    self.theme.background = color_to_hex(background_edit);
                }
            });
            let mut dark_edit = dark;
            if ui.checkbox(&mut dark_edit, "Dark theme").changed() {
                self.theme.preset = ThemePreset::Custom;
                self.theme.dark_mode = dark_edit;
            }
        });

        card_frame(&self.theme).show(ui, |ui| {
            ui.strong("Layout");
            ui.add_space(4.0);
            let mut scale = self.theme.scale;
            if ui
                .add(egui::Slider::new(&mut scale, 0.85..=1.25).text("UI scale"))
                .changed()
            {
                self.theme.scale = scale;
            }
            ui.small("Compact for small laptops, larger for high-DPI displays.");
        });

        card_frame(&self.theme).show(ui, |ui| {
            ui.strong("Preview");
            ui.add_space(6.0);
            let mut preview_volume = 65_u32;
            ui.horizontal(|ui| {
                let _ = ui.button("Primary button");
                let _ = ui.button("Secondary");
                ui.add(egui::Slider::new(&mut preview_volume, 0..=100).text("Volume"));
            });
            ui.label("Sample text uses the active theme colors.");
        });

        if self.theme != theme_before {
            self.theme.apply(ui.ctx());
            self.theme.save();
        }
    }
}
