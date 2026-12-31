//! Minimalist geometric vector icons drawn with `egui::Painter`.
//! Ensures crisp, DPI-independent rendering without relying on OS emoji fonts.

use eframe::egui;

/// Poly-line approximation of a curve, built from straight segments.
///
/// `egui::Shape::QuadraticBezier` requires `epaint` types that `egui` does not
/// re-export, so curves here are drawn as short line segments instead. At icon
/// sizes (12–22 px) the difference is imperceptible.
fn polyline(painter: &egui::Painter, points: &[egui::Pos2], stroke: egui::Stroke) {
    for pair in points.windows(2) {
        painter.line_segment([pair[0], pair[1]], stroke);
    }
}

/// Quadratic Bézier flattened into line segments.
fn quadratic(
    painter: &egui::Painter,
    start: egui::Pos2,
    control: egui::Pos2,
    end: egui::Pos2,
    stroke: egui::Stroke,
) {
    const STEPS: usize = 12;
    let mut points = Vec::with_capacity(STEPS + 1);
    for i in 0..=STEPS {
        let t = i as f32 / STEPS as f32;
        let inv = 1.0 - t;
        let x = inv * inv * start.x + 2.0 * inv * t * control.x + t * t * end.x;
        let y = inv * inv * start.y + 2.0 * inv * t * control.y + t * t * end.y;
        points.push(egui::pos2(x, y));
    }
    polyline(painter, &points, stroke);
}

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
    /// Library / grid of wallpapers.
    Grid,
    /// Globe / online source.
    Globe,
    /// Layered panels (overlays, widgets).
    Layers,
    /// Stacked window cards (macOS layout).
    Window,
    /// Sparkline chart.
    Chart,
    /// Vertical sliders (audio / brightness).
    Sliders,
    /// Microphone.
    Mic,
    /// Sun (brightness).
    Sun,
    /// Keyboard.
    Keyboard,
    /// Picture-in-picture pill (dynamic island).
    Island,
    /// Multiple desktops.
    DesktopStack,
    /// Power plug.
    Power,
    /// Upward arrow (import / add).
    ArrowUp,
    /// Downward arrow (download).
    ArrowDown,
    /// Information glyph.
    Info,
    /// Warning triangle.
    Warning,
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
        Icon::Grid => {
            let side = r * 0.78;
            let gap = r * 0.22;
            for row in 0..2 {
                for col in 0..2 {
                    let x = c.x - side - gap * 0.5 + (col as f32) * (side + gap);
                    let y = c.y - side - gap * 0.5 + (row as f32) * (side + gap);
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(x, y),
                            egui::pos2(x + side, y + side),
                        ),
                        1.5,
                        color,
                    );
                }
            }
        }
        Icon::Globe => {
            painter.circle_stroke(c, r * 0.82, stroke);
            // Vertical meridian approximated with two quadratic arcs.
            let half_w = r * 0.42;
            let top = egui::pos2(c.x, c.y - r * 0.82);
            let bottom = egui::pos2(c.x, c.y + r * 0.82);
            quadratic(
                painter,
                top,
                egui::pos2(c.x + half_w, c.y),
                bottom,
                stroke,
            );
            quadratic(
                painter,
                top,
                egui::pos2(c.x - half_w, c.y),
                bottom,
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x - r * 0.82, c.y),
                    egui::pos2(c.x + r * 0.82, c.y),
                ],
                stroke,
            );
        }
        Icon::Layers => {
            for (i, offset) in [0.0_f32, 0.42, 0.84].iter().enumerate() {
                let y = c.y + r * (offset - 0.42);
                let pts = vec![
                    egui::pos2(c.x, y - r * 0.42),
                    egui::pos2(c.x + r * 0.85, y),
                    egui::pos2(c.x, y + r * 0.42),
                    egui::pos2(c.x - r * 0.85, y),
                ];
                if i == 2 {
                    painter.add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
                } else {
                    painter.add(egui::Shape::closed_line(pts, stroke));
                }
            }
        }
        Icon::Window => {
            let outer = egui::Rect::from_center_size(c, egui::vec2(r * 1.7, r * 1.3));
            painter.rect_stroke(outer, 1.5, stroke);
            let header = egui::Rect::from_min_max(
                outer.left_top(),
                egui::pos2(outer.right(), outer.top() + r * 0.42),
            );
            painter.rect_filled(header, 1.0, color);
        }
        Icon::Chart => {
            let pts = vec![
                egui::pos2(c.x - r * 0.85, c.y + r * 0.6),
                egui::pos2(c.x - r * 0.3, c.y - r * 0.1),
                egui::pos2(c.x + r * 0.1, c.y + r * 0.25),
                egui::pos2(c.x + r * 0.85, c.y - r * 0.65),
            ];
            painter.add(egui::Shape::line(pts.clone(), stroke));
            painter.circle_filled(pts[3], r * 0.16, color);
        }
        Icon::Sliders => {
            for (i, y) in [c.y - r * 0.55, c.y, c.y + r * 0.55].iter().enumerate() {
                painter.line_segment(
                    [egui::pos2(c.x - r * 0.85, *y), egui::pos2(c.x + r * 0.85, *y)],
                    stroke,
                );
                let knob_x = c.x + [-r * 0.35, r * 0.4, -r * 0.1][i];
                painter.circle_filled(egui::pos2(knob_x, *y), r * 0.22, color);
            }
        }
        Icon::Mic => {
            let capsule = egui::Rect::from_center_size(
                egui::pos2(c.x, c.y - r * 0.2),
                egui::vec2(r * 0.62, r * 1.0),
            );
            painter.rect_stroke(capsule, 1.8, stroke);
            // U-shaped cradle approximated with a quadratic bezier.
            quadratic(
                painter,
                egui::pos2(c.x - r * 0.58, c.y + r * 0.1),
                egui::pos2(c.x, c.y + r * 0.95),
                egui::pos2(c.x + r * 0.58, c.y + r * 0.1),
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x, c.y + r * 0.68),
                    egui::pos2(c.x, c.y + r * 0.98),
                ],
                stroke,
            );
        }
        Icon::Sun => {
            painter.circle_filled(c, r * 0.44, color);
            for i in 0..8 {
                let angle = (i as f32) * std::f32::consts::TAU / 8.0;
                let from = egui::pos2(c.x + angle.cos() * r * 0.68, c.y + angle.sin() * r * 0.68);
                let to = egui::pos2(c.x + angle.cos() * r * 0.95, c.y + angle.sin() * r * 0.95);
                painter.line_segment([from, to], stroke);
            }
        }
        Icon::Keyboard => {
            let body = egui::Rect::from_center_size(c, egui::vec2(r * 1.8, r * 1.05));
            painter.rect_stroke(body, 1.6, stroke);
            for (i, x) in [-0.6, -0.2, 0.2, 0.6].iter().enumerate() {
                let _ = i;
                painter.circle_filled(
                    egui::pos2(c.x + r * x, c.y - r * 0.2),
                    r * 0.11,
                    color,
                );
            }
            painter.line_segment(
                [
                    egui::pos2(c.x - r * 0.55, c.y + r * 0.26),
                    egui::pos2(c.x + r * 0.55, c.y + r * 0.26),
                ],
                stroke,
            );
        }
        Icon::Island => {
            let pill = egui::Rect::from_center_size(c, egui::vec2(r * 1.9, r * 0.72));
            painter.rect_filled(pill, r * 0.36, color);
            painter.circle_filled(egui::pos2(c.x + r * 0.5, c.y), r * 0.16, egui::Color32::WHITE);
        }
        Icon::DesktopStack => {
            for (i, y) in [c.y - r * 0.45, c.y + r * 0.1].iter().enumerate() {
                let rect = egui::Rect::from_center_size(
                    egui::pos2(c.x, *y),
                    egui::vec2(r * 1.6, r * 0.72),
                );
                painter.rect_stroke(rect, 1.5, stroke);
                if i == 1 {
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(rect.left(), rect.center().y - r * 0.12),
                            egui::pos2(rect.right(), rect.center().y + r * 0.12),
                        ),
                        0.0,
                        color,
                    );
                }
            }
        }
        Icon::Power => {
            // Open ring drawn as a quadratic bezier leaving a gap at the top.
            quadratic(
                painter,
                egui::pos2(c.x - r * 0.62, c.y - r * 0.72),
                egui::pos2(c.x, c.y + r * 0.95),
                egui::pos2(c.x + r * 0.62, c.y - r * 0.72),
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x, c.y - r * 0.9), egui::pos2(c.x, c.y)],
                stroke,
            );
        }
        Icon::ArrowUp => {
            painter.line_segment(
                [
                    egui::pos2(c.x, c.y + r * 0.8),
                    egui::pos2(c.x, c.y - r * 0.7),
                ],
                stroke,
            );
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(c.x, c.y - r * 0.9),
                    egui::pos2(c.x - r * 0.5, c.y - r * 0.35),
                    egui::pos2(c.x + r * 0.5, c.y - r * 0.35),
                ],
                color,
                egui::Stroke::NONE,
            ));
        }
        Icon::ArrowDown => {
            painter.line_segment(
                [
                    egui::pos2(c.x, c.y - r * 0.8),
                    egui::pos2(c.x, c.y + r * 0.7),
                ],
                stroke,
            );
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(c.x, c.y + r * 0.9),
                    egui::pos2(c.x - r * 0.5, c.y + r * 0.35),
                    egui::pos2(c.x + r * 0.5, c.y + r * 0.35),
                ],
                color,
                egui::Stroke::NONE,
            ));
        }
        Icon::Info => {
            painter.circle_stroke(c, r * 0.85, stroke);
            painter.circle_filled(egui::pos2(c.x, c.y - r * 0.42), r * 0.14, color);
            painter.line_segment(
                [
                    egui::pos2(c.x, c.y - r * 0.1),
                    egui::pos2(c.x, c.y + r * 0.48),
                ],
                stroke,
            );
        }
        Icon::Warning => {
            let pts = vec![
                egui::pos2(c.x, c.y - r * 0.88),
                egui::pos2(c.x + r * 0.92, c.y + r * 0.72),
                egui::pos2(c.x - r * 0.92, c.y + r * 0.72),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
            painter.line_segment(
                [
                    egui::pos2(c.x, c.y - r * 0.28),
                    egui::pos2(c.x, c.y + r * 0.22),
                ],
                stroke,
            );
            painter.circle_filled(egui::pos2(c.x, c.y + r * 0.46), r * 0.12, color);
        }
    }
}
