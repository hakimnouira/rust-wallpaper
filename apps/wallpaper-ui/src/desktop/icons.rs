//! Minimalist geometric vector icons drawn with `egui::Painter`.
//! Ensures crisp, DPI-independent rendering without relying on OS emoji fonts.

use eframe::egui;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Icon {
    Play,
    Pause,
    Volume,
    VolumeMute,
    Monitor,
    Folder,
    Plus,
    Trash,
    Star,
    StarFilled,
    Rotate,
    Speed,
    AspectFill,
    Search,
    Refresh,
    Check,
    Close,
    Bolt,
    Puzzle,
    Palette,
    Settings,
    Next,
}

/// Allocates a square `size x size` rect and paints `icon` in `color`.
pub fn draw_icon(ui: &mut egui::Ui, icon: Icon, size: f32, color: egui::Color32) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    paint_icon(ui.painter(), rect, icon, color);
    rect
}

/// Paints `icon` centered inside `rect` with `color`.
pub fn paint_icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: egui::Color32) {
    let c = rect.center();
    let r = (rect.width().min(rect.height()) * 0.38).max(2.0);
    let stroke = egui::Stroke::new((r * 0.24).clamp(1.2, 2.0), color);

    match icon {
        Icon::Play => {
            let pts = vec![
                egui::pos2(c.x - r * 0.55, c.y - r * 0.75),
                egui::pos2(c.x + r * 0.85, c.y),
                egui::pos2(c.x - r * 0.55, c.y + r * 0.75),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
        }
        Icon::Pause => {
            let bar_w = (r * 0.42).max(2.0);
            let bar_h = r * 1.45;
            let left = egui::Rect::from_center_size(
                egui::pos2(c.x - r * 0.42, c.y),
                egui::vec2(bar_w, bar_h),
            );
            let right = egui::Rect::from_center_size(
                egui::pos2(c.x + r * 0.42, c.y),
                egui::vec2(bar_w, bar_h),
            );
            painter.rect_filled(left, 1.0, color);
            painter.rect_filled(right, 1.0, color);
        }
        Icon::Volume => {
            let speaker = vec![
                egui::pos2(c.x - r * 0.85, c.y - r * 0.35),
                egui::pos2(c.x - r * 0.35, c.y - r * 0.35),
                egui::pos2(c.x + r * 0.15, c.y - r * 0.8),
                egui::pos2(c.x + r * 0.15, c.y + r * 0.8),
                egui::pos2(c.x - r * 0.35, c.y + r * 0.35),
                egui::pos2(c.x - r * 0.85, c.y + r * 0.35),
            ];
            painter.add(egui::Shape::convex_polygon(
                speaker,
                color,
                egui::Stroke::NONE,
            ));
            painter.line_segment(
                [
                    egui::pos2(c.x + r * 0.48, c.y - r * 0.38),
                    egui::pos2(c.x + r * 0.48, c.y + r * 0.38),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x + r * 0.82, c.y - r * 0.65),
                    egui::pos2(c.x + r * 0.82, c.y + r * 0.65),
                ],
                stroke,
            );
        }
        Icon::VolumeMute => {
            let speaker = vec![
                egui::pos2(c.x - r * 0.85, c.y - r * 0.35),
                egui::pos2(c.x - r * 0.35, c.y - r * 0.35),
                egui::pos2(c.x + r * 0.1, c.y - r * 0.75),
                egui::pos2(c.x + r * 0.1, c.y + r * 0.75),
                egui::pos2(c.x - r * 0.35, c.y + r * 0.35),
                egui::pos2(c.x - r * 0.85, c.y + r * 0.35),
            ];
            painter.add(egui::Shape::convex_polygon(
                speaker,
                color,
                egui::Stroke::NONE,
            ));
            painter.line_segment(
                [
                    egui::pos2(c.x + r * 0.35, c.y - r * 0.38),
                    egui::pos2(c.x + r * 0.9, c.y + r * 0.38),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x + r * 0.9, c.y - r * 0.38),
                    egui::pos2(c.x + r * 0.35, c.y + r * 0.38),
                ],
                stroke,
            );
        }
        Icon::Monitor => {
            let screen = egui::Rect::from_center_size(
                egui::pos2(c.x, c.y - r * 0.15),
                egui::vec2(r * 1.85, r * 1.25),
            );
            painter.rect_stroke(screen, 2.0, stroke);
            painter.line_segment(
                [
                    egui::pos2(c.x, screen.bottom()),
                    egui::pos2(c.x, c.y + r * 0.82),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x - r * 0.48, c.y + r * 0.82),
                    egui::pos2(c.x + r * 0.48, c.y + r * 0.82),
                ],
                stroke,
            );
        }
        Icon::Folder => {
            let body = egui::Rect::from_min_max(
                egui::pos2(c.x - r * 0.9, c.y - r * 0.45),
                egui::pos2(c.x + r * 0.9, c.y + r * 0.72),
            );
            painter.rect_stroke(body, 2.0, stroke);
            painter.line_segment(
                [
                    egui::pos2(c.x - r * 0.9, c.y - r * 0.45),
                    egui::pos2(c.x - r * 0.65, c.y - r * 0.72),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x - r * 0.65, c.y - r * 0.72),
                    egui::pos2(c.x - r * 0.1, c.y - r * 0.72),
                ],
                stroke,
            );
        }
        Icon::Plus => {
            painter.line_segment(
                [
                    egui::pos2(c.x - r * 0.75, c.y),
                    egui::pos2(c.x + r * 0.75, c.y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x, c.y - r * 0.75),
                    egui::pos2(c.x, c.y + r * 0.75),
                ],
                stroke,
            );
        }
        Icon::Trash => {
            let bin = egui::Rect::from_center_size(
                egui::pos2(c.x, c.y + r * 0.15),
                egui::vec2(r * 1.15, r * 1.25),
            );
            painter.rect_stroke(bin, 1.5, stroke);
            painter.line_segment(
                [
                    egui::pos2(c.x - r * 0.8, c.y - r * 0.48),
                    egui::pos2(c.x + r * 0.8, c.y - r * 0.48),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x - r * 0.3, c.y - r * 0.75),
                    egui::pos2(c.x + r * 0.3, c.y - r * 0.75),
                ],
                stroke,
            );
        }
        Icon::Star | Icon::StarFilled => {
            let mut pts = Vec::with_capacity(10);
            for i in 0..10 {
                let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 5.0;
                let rad = if i % 2 == 0 { r * 0.92 } else { r * 0.42 };
                pts.push(egui::pos2(c.x + rad * angle.cos(), c.y + rad * angle.sin()));
            }
            if icon == Icon::StarFilled {
                painter.add(egui::Shape::closed_line(pts.clone(), stroke));
                painter.circle_filled(c, r * 0.36, color);
            } else {
                painter.add(egui::Shape::closed_line(pts, stroke));
            }
        }
        Icon::Rotate => {
            painter.circle_stroke(c, r * 0.7, stroke);
            painter.line_segment(
                [
                    egui::pos2(c.x + r * 0.4, c.y - r * 0.85),
                    egui::pos2(c.x + r * 0.8, c.y - r * 0.45),
                ],
                stroke,
            );
        }
        Icon::Speed => {
            painter.circle_stroke(c, r * 0.78, stroke);
            painter.line_segment([c, egui::pos2(c.x + r * 0.45, c.y - r * 0.45)], stroke);
        }
        Icon::AspectFill => {
            let box_rect = egui::Rect::from_center_size(c, egui::vec2(r * 1.65, r * 1.25));
            painter.rect_stroke(box_rect, 1.5, stroke);
            let inner = box_rect.shrink(r * 0.32);
            painter.rect_filled(inner, 1.0, color);
        }
        Icon::Search => {
            let glass = egui::pos2(c.x - r * 0.15, c.y - r * 0.15);
            painter.circle_stroke(glass, r * 0.55, stroke);
            painter.line_segment(
                [
                    egui::pos2(glass.x + r * 0.38, glass.y + r * 0.38),
                    egui::pos2(c.x + r * 0.82, c.y + r * 0.82),
                ],
                stroke,
            );
        }
        Icon::Refresh => {
            painter.circle_stroke(c, r * 0.72, stroke);
            painter.circle_filled(egui::pos2(c.x + r * 0.72, c.y), r * 0.22, color);
        }
        Icon::Check => {
            painter.line_segment(
                [
                    egui::pos2(c.x - r * 0.72, c.y + r * 0.05),
                    egui::pos2(c.x - r * 0.15, c.y + r * 0.6),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x - r * 0.15, c.y + r * 0.6),
                    egui::pos2(c.x + r * 0.78, c.y - r * 0.55),
                ],
                stroke,
            );
        }
        Icon::Close => {
            painter.line_segment(
                [
                    egui::pos2(c.x - r * 0.65, c.y - r * 0.65),
                    egui::pos2(c.x + r * 0.65, c.y + r * 0.65),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x + r * 0.65, c.y - r * 0.65),
                    egui::pos2(c.x - r * 0.65, c.y + r * 0.65),
                ],
                stroke,
            );
        }
        Icon::Bolt => {
            let pts = vec![
                egui::pos2(c.x + r * 0.25, c.y - r * 0.85),
                egui::pos2(c.x - r * 0.45, c.y + r * 0.08),
                egui::pos2(c.x + r * 0.05, c.y + r * 0.08),
                egui::pos2(c.x - r * 0.25, c.y + r * 0.85),
                egui::pos2(c.x + r * 0.45, c.y - r * 0.08),
                egui::pos2(c.x - r * 0.05, c.y - r * 0.08),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
        Icon::Puzzle | Icon::Palette | Icon::Settings => {
            let outer = egui::Rect::from_center_size(c, egui::vec2(r * 1.5, r * 1.5));
            painter.rect_stroke(outer, 3.0, stroke);
            painter.circle_filled(c, r * 0.28, color);
        }
        Icon::Next => {
            let pts = vec![
                egui::pos2(c.x - r * 0.7, c.y - r * 0.65),
                egui::pos2(c.x + r * 0.25, c.y),
                egui::pos2(c.x - r * 0.7, c.y + r * 0.65),
            ];
            painter.add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
            painter.line_segment(
                [
                    egui::pos2(c.x + r * 0.58, c.y - r * 0.65),
                    egui::pos2(c.x + r * 0.58, c.y + r * 0.65),
                ],
                stroke,
            );
        }
    }
}
