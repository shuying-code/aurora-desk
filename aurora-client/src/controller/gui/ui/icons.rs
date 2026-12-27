//! GUI 基础组件（icons.rs）（对应 Java 工程中的 `com.aurora.client.controller.gui.ui` 包）。

use egui::{pos2, vec2, Align2, Color32, FontId, Painter, Rect, Shape, Stroke, Ui};

use crate::controller::gui::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Link,
    Broadcast,
    Sliders,
    Lock,
    Shield,
    Monitor,
    Network,
    ArrowRight,
    Eye,
    Copy,
    Check,
    Refresh,
    Info,
    File,
    Folder,
    Keyboard,
    Clipboard,
    Spark,
    Globe,
    ChevronDown,
    Close,
    Disconnect,
    Fullscreen,
    FullscreenExit,
}

pub fn icon(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    paint(ui.painter(), rect, icon, color, 1.55);
    response
}

pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32, width: f32) {
    let r = rect.size().min_elem() * 0.5;
    let c = rect.center();
    let p = |x: f32, y: f32| pos2(c.x + x * r, c.y + y * r);
    let stroke = Stroke::new(width, color);
    match icon {
        Icon::Link => {
            painter.line_segment([p(-0.56, 0.34), p(-0.08, 0.04)], stroke);
            painter.line_segment([p(0.08, -0.04), p(0.56, -0.34)], stroke);
            painter.circle_stroke(p(-0.58, 0.38), r * 0.30, stroke);
            painter.circle_stroke(p(0.58, -0.38), r * 0.30, stroke);
        }
        Icon::Broadcast => {
            painter.circle_stroke(c, r * 0.17, stroke);
            for radius in [0.42_f32, 0.68] {
                let points = arc(c, r * radius, -55.0, 55.0, 14);
                painter.add(Shape::line(points.clone(), stroke));
                let points = arc(c, r * radius, 125.0, 235.0, 14);
                painter.add(Shape::line(points, stroke));
            }
        }
        Icon::Sliders => {
            painter.line_segment([p(-0.72, -0.36), p(0.72, -0.36)], stroke);
            painter.line_segment([p(-0.72, 0.36), p(0.72, 0.36)], stroke);
            painter.circle_filled(p(0.28, -0.36), r * 0.13, color);
            painter.circle_filled(p(-0.30, 0.36), r * 0.13, color);
        }
        Icon::Lock => {
            painter.rect_stroke(
                Rect::from_center_size(c + vec2(0.0, r * 0.20), vec2(r * 1.08, r * 0.86)),
                r * 0.16,
                stroke,
                egui::StrokeKind::Inside,
            );
            let points = arc(c + vec2(0.0, r * 0.08), r * 0.34, 180.0, 360.0, 14);
            painter.add(Shape::line(points, stroke));
            painter.circle_filled(c + vec2(0.0, r * 0.22), r * 0.08, color);
        }
        Icon::Shield => {
            let points = vec![
                p(0.0, -0.78),
                p(0.68, -0.52),
                p(0.60, 0.18),
                p(0.0, 0.78),
                p(-0.60, 0.18),
                p(-0.68, -0.52),
            ];
            painter.add(Shape::closed_line(points, stroke));
            painter.add(Shape::line(
                vec![p(-0.34, 0.02), p(-0.08, 0.28), p(0.40, -0.30)],
                stroke,
            ));
        }
        Icon::Monitor => {
            painter.rect_stroke(
                Rect::from_center_size(c + vec2(0.0, -r * 0.10), vec2(r * 1.55, r * 1.06)),
                r * 0.15,
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([p(-0.30, 0.62), p(0.30, 0.62)], stroke);
            painter.line_segment([p(0.0, 0.42), p(0.0, 0.62)], stroke);
        }
        Icon::Network => {
            for point in [p(0.0, -0.62), p(-0.64, 0.54), p(0.64, 0.54)] {
                painter.circle_stroke(point, r * 0.18, stroke);
            }
            painter.line_segment([p(-0.08, -0.46), p(-0.52, 0.35)], stroke);
            painter.line_segment([p(0.08, -0.46), p(0.52, 0.35)], stroke);
            painter.line_segment([p(-0.44, 0.54), p(0.44, 0.54)], stroke);
        }
        Icon::ArrowRight => {
            painter.line_segment([p(-0.66, 0.0), p(0.60, 0.0)], stroke);
            painter.add(Shape::line(
                vec![p(0.20, -0.38), p(0.60, 0.0), p(0.20, 0.38)],
                stroke,
            ));
        }
        Icon::Eye => {
            painter.add(Shape::line(
                vec![
                    p(-0.78, 0.0),
                    p(-0.46, -0.36),
                    p(0.0, -0.48),
                    p(0.46, -0.36),
                    p(0.78, 0.0),
                    p(0.46, 0.36),
                    p(0.0, 0.48),
                    p(-0.46, 0.36),
                    p(-0.78, 0.0),
                ],
                stroke,
            ));
            painter.circle_stroke(c, r * 0.22, stroke);
        }
        Icon::Copy => {
            painter.rect_stroke(
                Rect::from_center_size(c + vec2(-r * 0.12, r * 0.12), vec2(r * 1.05, r * 1.05)),
                r * 0.12,
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.add(Shape::line(
                vec![
                    p(-0.24, -0.30),
                    p(-0.24, -0.56),
                    p(0.56, -0.56),
                    p(0.56, 0.22),
                    p(0.32, 0.22),
                ],
                stroke,
            ));
        }
        Icon::Check => {
            painter.add(Shape::line(
                vec![p(-0.66, 0.02), p(-0.18, 0.50), p(0.68, -0.48)],
                stroke,
            ));
        }
        Icon::Refresh => {
            let points = arc(c, r * 0.62, -45.0, 245.0, 24);
            painter.add(Shape::line(points, stroke));
            painter.add(Shape::line(
                vec![p(0.30, -0.54), p(0.64, -0.54), p(0.64, -0.20)],
                stroke,
            ));
        }
        Icon::Info => {
            painter.circle_stroke(c, r * 0.76, stroke);
            painter.line_segment([p(0.0, -0.10), p(0.0, 0.38)], stroke);
            painter.circle_filled(p(0.0, -0.42), r * 0.075, color);
        }
        Icon::File => {
            painter.add(Shape::closed_line(
                vec![
                    p(-0.54, -0.74),
                    p(0.10, -0.74),
                    p(0.56, -0.28),
                    p(0.56, 0.74),
                    p(-0.54, 0.74),
                ],
                stroke,
            ));
            painter.add(Shape::line(
                vec![p(0.10, -0.74), p(0.10, -0.28), p(0.56, -0.28)],
                stroke,
            ));
            painter.line_segment([p(-0.30, 0.18), p(0.30, 0.18)], stroke);
            painter.line_segment([p(-0.30, 0.46), p(0.10, 0.46)], stroke);
        }
        Icon::Folder => {
            painter.add(Shape::closed_line(
                vec![
                    p(-0.78, -0.48),
                    p(-0.20, -0.48),
                    p(0.02, -0.26),
                    p(0.76, -0.26),
                    p(0.76, 0.58),
                    p(-0.78, 0.58),
                ],
                stroke,
            ));
            painter.line_segment([p(-0.78, 0.02), p(0.76, 0.02)], stroke);
        }
        Icon::Keyboard => {
            painter.rect_stroke(
                Rect::from_center_size(c, vec2(r * 1.62, r * 1.10)),
                r * 0.16,
                stroke,
                egui::StrokeKind::Inside,
            );
            for x in [-0.46_f32, -0.15, 0.16, 0.47] {
                painter.circle_filled(p(x, -0.20), r * 0.055, color);
            }
            painter.line_segment([p(-0.30, 0.25), p(0.30, 0.25)], stroke);
        }
        Icon::Clipboard => {
            painter.rect_stroke(
                Rect::from_center_size(c + vec2(0.0, r * 0.12), vec2(r * 1.08, r * 1.36)),
                r * 0.13,
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.rect_stroke(
                Rect::from_center_size(c + vec2(0.0, -r * 0.62), vec2(r * 0.52, r * 0.24)),
                r * 0.07,
                stroke,
                egui::StrokeKind::Inside,
            );
            for y in [-0.05_f32, 0.28] {
                painter.line_segment([p(-0.28, y), p(0.30, y)], stroke);
            }
        }
        Icon::Spark => {
            let points = vec![
                p(0.0, -0.82),
                p(0.12, -0.14),
                p(0.80, 0.0),
                p(0.12, 0.14),
                p(0.0, 0.82),
                p(-0.12, 0.14),
                p(-0.80, 0.0),
                p(-0.12, -0.14),
            ];
            painter.add(Shape::closed_line(points, stroke));
        }
        Icon::Globe => {
            painter.circle_stroke(c, r * 0.74, stroke);
            painter.line_segment([p(-0.74, 0.0), p(0.74, 0.0)], stroke);
            painter.add(Shape::line(arc(c, r * 0.38, -90.0, 90.0, 16), stroke));
            painter.add(Shape::line(arc(c, r * 0.38, 90.0, 270.0, 16), stroke));
        }
        Icon::ChevronDown => {
            painter.add(Shape::line(
                vec![p(-0.42, -0.18), p(0.0, 0.24), p(0.42, -0.18)],
                stroke,
            ));
        }
        Icon::Close => {
            painter.line_segment([p(-0.55, -0.55), p(0.55, 0.55)], stroke);
            painter.line_segment([p(0.55, -0.55), p(-0.55, 0.55)], stroke);
        }
        Icon::Disconnect => {
            painter.circle_stroke(c, r * 0.72, stroke);
            painter.line_segment([p(0.0, -0.52), p(0.0, -0.04)], stroke);
        }
        Icon::Fullscreen => {
            for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                painter.add(Shape::line(
                    vec![
                        p(sx * 0.74, sy * 0.36),
                        p(sx * 0.74, sy * 0.74),
                        p(sx * 0.36, sy * 0.74),
                    ],
                    stroke,
                ));
            }
        }
        Icon::FullscreenExit => {
            for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                painter.line_segment([p(sx * 0.36, sy * 0.36), p(sx * 0.74, sy * 0.36)], stroke);
                painter.line_segment([p(sx * 0.36, sy * 0.36), p(sx * 0.36, sy * 0.74)], stroke);
            }
        }
    }
}

pub fn paint_logo(ui: &Ui, rect: Rect) {
    let painter = ui.painter();
    let c = rect.center();
    let r = rect.width() * 0.5;
    painter.circle_stroke(c, r * 0.68, Stroke::new(1.5_f32, theme::accent()));
    painter.circle_stroke(
        c + vec2(r * 0.06, -r * 0.06),
        r * 0.46,
        Stroke::new(1.0_f32, theme::accent_violet()),
    );
    painter.line_segment(
        [c + vec2(-r * 0.50, r * 0.42), c + vec2(r * 0.44, -r * 0.52)],
        Stroke::new(1.2_f32, theme::accent_ice()),
    );
    painter.circle_filled(c + vec2(r * 0.42, -r * 0.46), r * 0.11, theme::accent_ice());
    painter.circle_filled(
        c + vec2(-r * 0.48, r * 0.46),
        r * 0.055,
        theme::accent_violet(),
    );
}

pub fn centered_text(painter: &Painter, center: egui::Pos2, text: &str, size: f32, color: Color32) {
    painter.text(
        center,
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(size),
        color,
    );
}

fn arc(
    center: egui::Pos2,
    radius: f32,
    start_deg: f32,
    end_deg: f32,
    segments: usize,
) -> Vec<egui::Pos2> {
    let mut points = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let t = i as f32 / segments as f32;
        let angle = (start_deg + (end_deg - start_deg) * t).to_radians();
        points.push(center + vec2(radius * angle.cos(), radius * angle.sin()));
    }
    points
}
