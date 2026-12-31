//! Shared UI primitives for the Rust Wallpaper control panel.
//!
//! Every helper here is theme-aware (it reads colors from [`crate::desktop::theme`])
//! so a single preset change repaints the whole app consistently. The goal is to
//! remove the per-page hand-rolled `ui.small(...)` / `ui.strong(...)` / ad-hoc
//! `egui::Frame` patterns that had drifted apart across pages, and replace them
//! with a small vocabulary of consistent components.

use eframe::egui;

use super::icons::{self, Icon};
use super::theme::{
    accent_color, badge_fill, card_frame, chip_stroke, danger_color, primary_text, secondary_text,
    soft_accent, success_color, warning_color, UiTheme,
};

/// Visual weight of a status indicator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Error,
}

impl Status {
    fn color(self, theme: &UiTheme) -> egui::Color32 {
        match self {
            Status::Ok => success_color(theme),
            Status::Warn => warning_color(theme),
            Status::Error => danger_color(theme),
        }
    }

    fn surface(self, theme: &UiTheme) -> egui::Color32 {
        let color = self.color(theme);
        let dark = theme.colors().2;
        egui::Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            if dark { 26 } else { 30 },
        )
    }
}

/// A small colored dot used to signal state (online, paused, error…).
pub fn status_dot(ui: &mut egui::Ui, status: Status, theme: &UiTheme) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(9.0, 9.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.circle_filled(rect.center(), 4.5, status.surface(theme));
    painter.circle_stroke(
        rect.center(),
        4.0,
        egui::Stroke::new(1.5_f32, status.color(theme)),
    );
    resp
}

/// Rounded status chip with a label, e.g. `● Playing`.
pub fn status_pill(ui: &mut egui::Ui, status: Status, label: &str, theme: &UiTheme) -> egui::Response {
    let color = status.color(theme);
    egui::Frame::none()
        .fill(status.surface(theme))
        .stroke(egui::Stroke::new(
            1.0_f32,
            egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 70),
        ))
        .rounding(egui::Rounding::same(12.0))
        .inner_margin(egui::Margin::symmetric(9.0, 3.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                status_dot(ui, status, theme);
                ui.label(
                    egui::RichText::new(label)
                        .size(11.5)
                        .strong()
                        .color(color),
                );
            });
        })
        .response
}

/// Muted helper text under a control.
pub fn hint_text(ui: &mut egui::Ui, text: &str, theme: &UiTheme) {
    ui.label(
        egui::RichText::new(text)
            .size(11.0)
            .color(secondary_text(theme)),
    );
}

/// Full-width informational banner (warning / error / ok) with an icon.
pub fn banner(ui: &mut egui::Ui, status: Status, title: &str, body: &str, theme: &UiTheme) {
    let color = status.color(theme);
    egui::Frame::none()
        .fill(status.surface(theme))
        .stroke(egui::Stroke::new(
            1.0_f32,
            egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 80),
        ))
        .rounding(egui::Rounding::same(9.0))
        .inner_margin(egui::Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                icons::draw_icon(
                    ui,
                    match status {
                        Status::Ok => Icon::Check,
                        Status::Warn => Icon::Warning,
                        Status::Error => Icon::Close,
                    },
                    15.0,
                    color,
                );
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(title)
                            .size(12.5)
                            .strong()
                            .color(color),
                    );
                    if !body.is_empty() {
                        ui.label(
                            egui::RichText::new(body)
                                .size(11.5)
                                .color(primary_text(theme)),
                        );
                    }
                });
            });
        });
}

/// Metric tile used across Overview and Widgets pages.
///
/// Renders a title, a large accent value, an optional progress bar and a caption.
pub fn stat_tile(
    ui: &mut egui::Ui,
    title: &str,
    value: &str,
    caption: &str,
    progress: Option<f32>,
    theme: &UiTheme,
) {
    let accent = accent_color(theme);
    card_frame(theme).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(
            egui::RichText::new(title)
                .size(10.5)
                .strong()
                .color(secondary_text(theme)),
        );
        ui.add_space(2.0);
        ui.colored_label(
            accent,
            egui::RichText::new(value).size(21.0).strong(),
        );
        if let Some(fraction) = progress {
            let fraction = fraction.clamp(0.0, 1.0);
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 4.0), egui::Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(
                rect,
                2.0,
                egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 38),
            );
            painter.rect_filled(
                egui::Rect::from_min_max(
                    rect.left_top(),
                    egui::pos2(rect.left() + rect.width() * fraction, rect.bottom()),
                ),
                2.0,
                accent,
            );
            ui.add_space(4.0);
        } else {
            ui.add_space(8.0);
        }
        if !caption.is_empty() {
            ui.label(
                egui::RichText::new(caption)
                    .size(10.5)
                    .color(secondary_text(theme)),
            );
        }
    });
}

/// Neutral badge for counts and metadata (e.g. `7`, `4K UHD`, `mpv`).
pub fn badge(ui: &mut egui::Ui, text: &str, theme: &UiTheme) -> egui::Response {
    egui::Frame::none()
        .fill(badge_fill(theme))
        .stroke(egui::Stroke::new(1.0_f32, chip_stroke(theme, false)))
        .rounding(egui::Rounding::same(5.0))
        .inner_margin(egui::Margin::symmetric(6.0, 2.0))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(10.5)
                    .color(secondary_text(theme)),
            );
        })
        .response
}

/// Friendly placeholder shown when a list has nothing to display.
pub fn empty_state(ui: &mut egui::Ui, icon: Icon, title: &str, body: &str, theme: &UiTheme) {
    egui::Frame::none()
        .fill(badge_fill(theme))
        .stroke(egui::Stroke::new(1.0_f32, chip_stroke(theme, false)))
        .rounding(egui::Rounding::same(9.0))
        .inner_margin(egui::Margin::symmetric(16.0, 14.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.vertical_centered(|ui| {
                icons::draw_icon(ui, icon, 22.0, secondary_text(theme));
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(title)
                        .size(13.0)
                        .strong()
                        .color(primary_text(theme)),
                );
                if !body.is_empty() {
                    ui.label(
                        egui::RichText::new(body)
                            .size(11.5)
                            .color(secondary_text(theme)),
                    );
                }
            });
        });
}

/// Horizontal separator with the app's quiet border color.
pub fn divider(ui: &mut egui::Ui, theme: &UiTheme) {
    ui.add_space(6.0);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, chip_stroke(theme, false));
    ui.add_space(6.0);
}

/// Chevron glyph drawn next to a collapsible section header.
fn draw_chevron(painter: &egui::Painter, center: egui::Pos2, open: bool, color: egui::Color32) {
    if open {
        let w = 3.5_f32;
        let h = 2.0_f32;
        let a = egui::pos2(center.x - w, center.y - h);
        let tip = egui::pos2(center.x, center.y + h);
        let b = egui::pos2(center.x + w, center.y - h);
        painter.line_segment([a, tip], egui::Stroke::new(1.6_f32, color));
        painter.line_segment([tip, b], egui::Stroke::new(1.6_f32, color));
    } else {
        let w = 2.0_f32;
        let h = 3.5_f32;
        let a = egui::pos2(center.x - w, center.y - h);
        let tip = egui::pos2(center.x + w, center.y);
        let b = egui::pos2(center.x - w, center.y + h);
        painter.line_segment([a, tip], egui::Stroke::new(1.6_f32, color));
        painter.line_segment([tip, b], egui::Stroke::new(1.6_f32, color));
    }
}

/// Collapsible section used to group long settings pages.
///
/// The header is a clickable row with an icon, a title, an optional subtitle and
/// an optional trailing badge. When collapsed the body is skipped entirely so
/// long pages stay scannable.
#[allow(clippy::too_many_arguments)]
pub fn collapsible_section<R>(
    ui: &mut egui::Ui,
    id: &str,
    icon: Icon,
    title: &str,
    subtitle: Option<&str>,
    badge_text: Option<&str>,
    open: &mut bool,
    theme: &UiTheme,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let accent = accent_color(theme);
    let hover_id = egui::Id::new(("collapsible_hdr", id));
    let was_hovered = ui.ctx().memory(|m| m.data.get_temp::<bool>(hover_id)).unwrap_or(false);

    let header_bg = if *open {
        egui::Color32::from_rgba_unmultiplied(
            accent.r(),
            accent.g(),
            accent.b(),
            if was_hovered { 34 } else { 22 },
        )
    } else if was_hovered {
        soft_accent(theme)
    } else {
        badge_fill(theme)
    };

    let stroke_color = if *open {
        egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 85)
    } else if was_hovered {
        accent
    } else {
        chip_stroke(theme, false)
    };

    let header_inner = egui::Frame::none()
        .fill(header_bg)
        .stroke(egui::Stroke::new(1.0_f32, stroke_color))
        .rounding(if *open {
            egui::Rounding {
                nw: 9.0,
                ne: 9.0,
                sw: 0.0,
                se: 0.0,
            }
        } else {
            egui::Rounding::same(9.0)
        })
        .inner_margin(egui::Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (chevron_rect, _) =
                    ui.allocate_exact_size(egui::vec2(12.0, 14.0), egui::Sense::hover());
                draw_chevron(
                    ui.painter(),
                    chevron_rect.center(),
                    *open,
                    if *open { accent } else { secondary_text(theme) },
                );
                ui.add_space(2.0);
                icons::draw_icon(
                    ui,
                    icon,
                    15.0,
                    if *open { accent } else { secondary_text(theme) },
                );
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(title)
                            .size(13.0)
                            .strong()
                            .color(primary_text(theme)),
                    );
                    if let Some(subtitle) = subtitle {
                        ui.label(
                            egui::RichText::new(subtitle)
                                .size(11.0)
                                .color(secondary_text(theme)),
                        );
                    }
                });
                if let Some(badge_text) = badge_text {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        badge(ui, badge_text, theme);
                    });
                }
            });
        });

    let hdr_resp = ui
        .interact(header_inner.response.rect, hover_id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if *open {
            "Click to collapse section"
        } else {
            "Click to expand section"
        });
    let hovered = hdr_resp.hovered();
    ui.ctx().memory_mut(|m| m.data.insert_temp(hover_id, hovered));
    if hdr_resp.clicked() {
        *open = !*open;
    }

    if !*open {
        return None;
    }

    let mut out = None;
    egui::Frame::none()
        .fill(super::theme::card_fill(theme))
        .stroke(egui::Stroke::new(1.0_f32, chip_stroke(theme, false)))
        .rounding(egui::Rounding {
            nw: 0.0,
            ne: 0.0,
            sw: 9.0,
            se: 9.0,
        })
        .inner_margin(egui::Margin::symmetric(14.0, 12.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            out = Some(body(ui));
        });
    out
}

/// Horizontal filter bar used to narrow long lists of cards.
///
/// `options` is a list of `(id, label)` pairs; the selected id is highlighted.
/// Passing `""` as `selected` highlights the `"all"` option if present.
/// Returns the id of the newly selected option, if any.
pub fn filter_bar(
    ui: &mut egui::Ui,
    options: &[(String, String)],
    selected: &str,
    theme: &UiTheme,
) -> Option<String> {
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (id, label) in options {
            let is_active = id == selected || (selected.is_empty() && id == "all");
            let accent = accent_color(theme);
            let font_id = egui::FontId::proportional(11.5);
            let text_color = if is_active {
                accent
            } else {
                secondary_text(theme)
            };
            let galley = ui
                .painter()
                .layout_no_wrap(label.clone(), font_id, text_color);
            let size = egui::vec2(galley.size().x + 20.0, 26.0);
            let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let fill = if is_active {
                soft_accent(theme)
            } else if resp.hovered() {
                egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 18)
            } else {
                badge_fill(theme)
            };
            let stroke = if is_active || resp.hovered() {
                accent
            } else {
                chip_stroke(theme, false)
            };
            let painter = ui.painter();
            painter.rect_filled(rect, egui::Rounding::same(13.0), fill);
            painter.rect_stroke(
                rect,
                egui::Rounding::same(13.0),
                egui::Stroke::new(1.0_f32, stroke),
            );
            let text_pos = egui::pos2(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            );
            painter.galley(text_pos, galley, text_color);
            if resp.clicked() {
                picked = Some(id.clone());
            }
        }
    });
    picked
}

/// Compact search field with a leading magnifier icon and optional clear button.
pub fn search_field(
    ui: &mut egui::Ui,
    text: &mut String,
    placeholder: &str,
    theme: &UiTheme,
) -> bool {
    let mut changed = false;
    let width = ui.available_width().min(300.0);
    egui::Frame::none()
        .fill(badge_fill(theme))
        .stroke(egui::Stroke::new(1.0_f32, chip_stroke(theme, false)))
        .rounding(egui::Rounding::same(7.0))
        .inner_margin(egui::Margin::symmetric(8.0, 4.0))
        .show(ui, |ui| {
            ui.set_width((width - 16.0).max(120.0));
            ui.horizontal(|ui| {
                icons::draw_icon(ui, Icon::Search, 13.0, secondary_text(theme));
                ui.add_space(2.0);
                let text_w = (ui.available_width() - if text.is_empty() { 4.0 } else { 22.0 })
                    .max(60.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(text)
                        .frame(false)
                        .hint_text(egui::RichText::new(placeholder).size(11.5))
                        .desired_width(text_w),
                );
                if resp.changed() {
                    changed = true;
                }
                if !text.is_empty() {
                    let (crect, cresp) =
                        ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
                    let cresp = cresp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Clear search");
                    let color = if cresp.hovered() {
                        primary_text(theme)
                    } else {
                        secondary_text(theme)
                    };
                    icons::paint_icon(ui.painter(), crect, Icon::Close, color);
                    if cresp.clicked() {
                        text.clear();
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Toast-style notification strip anchored under the top bar.
///
/// Renders a floating card in the top-right corner with a left accent stripe,
/// status dot, message text, and a close button. Returns `(dismissed, hovered)`.
pub fn toast(
    ctx: &egui::Context,
    status: Status,
    message: &str,
    theme: &UiTheme,
) -> (bool, bool) {
    let color = status.color(theme);
    let mut dismissed = false;
    let mut hovered = false;
    egui::Area::new(egui::Id::new("rw_toast_area"))
        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-18.0, 108.0))
        .order(egui::Order::Foreground)
        .interactable(true)
        .show(ctx, |ui| {
            let max_w = 360.0_f32.min((ctx.screen_rect().width() - 40.0).max(200.0));
            ui.set_max_width(max_w);
            let inner = egui::Frame::none()
                .fill(super::theme::card_fill(theme))
                .stroke(egui::Stroke::new(
                    1.0_f32,
                    egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 125),
                ))
                .rounding(egui::Rounding::same(9.0))
                .shadow(egui::Shadow {
                    offset: egui::vec2(0.0, 6.0),
                    blur: 16.0,
                    spread: 0.0,
                    color: egui::Color32::from_black_alpha(110),
                })
                .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        status_dot(ui, status, theme);
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(message)
                                    .size(12.0)
                                    .color(primary_text(theme)),
                            )
                            .wrap(),
                        );
                        ui.add_space(6.0);
                        let (xrect, xresp) =
                            ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
                        let xresp = xresp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Dismiss");
                        icons::paint_icon(
                            ui.painter(),
                            xrect,
                            Icon::Close,
                            if xresp.hovered() {
                                primary_text(theme)
                            } else {
                                secondary_text(theme)
                            },
                        );
                        if xresp.clicked() {
                            dismissed = true;
                        }
                    });
                });
            let rect = inner.response.rect;
            // Left accent stripe
            let stripe = egui::Rect::from_min_max(
                rect.left_top(),
                egui::pos2(rect.left() + 3.0, rect.bottom()),
            );
            ui.painter()
                .rect_filled(stripe, egui::Rounding::same(2.0), color);
            let card_resp = ui.interact(rect, egui::Id::new("rw_toast_card"), egui::Sense::click());
            hovered = card_resp.hovered();
            if card_resp.clicked() {
                dismissed = true;
            }
        });
    (dismissed, hovered)
}
