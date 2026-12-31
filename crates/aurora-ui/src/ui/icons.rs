//! GUI 基础组件（icons.rs）（对应 Java 工程中的 `com.aurora.client.controller.gui.ui` 包）。

use egui::{pos2, vec2, Align2, Color32, FontId, Painter, Rect, Shape, Stroke, Ui}; // 引入模块 egui::

use crate::theme; // 引入模块 crate::theme

#[derive(Clone, Copy, Debug, PartialEq, Eq)] // 派生常用特征实现
pub enum Icon { // 定义枚举 Icon
    Link, // 构造或分支 Link
    Broadcast, // 构造或分支 Broadcast
    Sliders, // 构造或分支 Sliders
    Lock, // 构造或分支 Lock
    Shield, // 构造或分支 Shield
    Monitor, // 构造或分支 Monitor
    Network, // 构造或分支 Network
    ArrowRight, // 构造或分支 ArrowRight
    Eye, // 构造或分支 Eye
    Copy, // 构造或分支 Copy
    Check, // 构造或分支 Check
    Refresh, // 构造或分支 Refresh
    Info, // 构造或分支 Info
    File, // 构造或分支 File
    Folder, // 构造或分支 Folder
    Keyboard, // 构造或分支 Keyboard
    Clipboard, // 构造或分支 Clipboard
    Spark, // 构造或分支 Spark
    Globe, // 构造或分支 Globe
    ChevronDown, // 构造或分支 ChevronDown
    Close, // 构造或分支 Close
    Disconnect, // 构造或分支 Disconnect
    Fullscreen, // 构造或分支 Fullscreen
    FullscreenExit, // 构造或分支 FullscreenExit
} // 结束代码块

pub fn icon(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> egui::Response { // 定义公开函数 icon
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover()); // 解构绑定变量
    paint(ui.painter(), rect, icon, color, 1.55); // 调用 paint
    response // 执行语句
} // 结束代码块

pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32, width: f32) { // 定义公开函数 paint
    let r = rect.size().min_elem() * 0.5; // 绑定变量 r
    let c = rect.center(); // 绑定变量 c
    let p = |x: f32, y: f32| pos2(c.x + x * r, c.y + y * r); // 绑定变量 p
    let stroke = Stroke::new(width, color); // 绑定变量 stroke
    match icon { // 模式匹配分支
        Icon::Link => { // 匹配分支处理
            painter.line_segment([p(-0.56, 0.34), p(-0.08, 0.04)], stroke); // 执行语句
            painter.line_segment([p(0.08, -0.04), p(0.56, -0.34)], stroke); // 执行语句
            painter.circle_stroke(p(-0.58, 0.38), r * 0.30, stroke); // 执行语句
            painter.circle_stroke(p(0.58, -0.38), r * 0.30, stroke); // 执行语句
        } // 结束代码块
        Icon::Broadcast => { // 匹配分支处理
            painter.circle_stroke(c, r * 0.17, stroke); // 执行语句
            for radius in [0.42_f32, 0.68] { // 遍历循环
                let points = arc(c, r * radius, -55.0, 55.0, 14); // 绑定变量 points
                painter.add(Shape::line(points.clone(), stroke)); // 执行语句
                let points = arc(c, r * radius, 125.0, 235.0, 14); // 绑定变量 points
                painter.add(Shape::line(points, stroke)); // 执行语句
            } // 结束代码块
        } // 结束代码块
        Icon::Sliders => { // 匹配分支处理
            painter.line_segment([p(-0.72, -0.36), p(0.72, -0.36)], stroke); // 执行语句
            painter.line_segment([p(-0.72, 0.36), p(0.72, 0.36)], stroke); // 执行语句
            painter.circle_filled(p(0.28, -0.36), r * 0.13, color); // 执行语句
            painter.circle_filled(p(-0.30, 0.36), r * 0.13, color); // 执行语句
        } // 结束代码块
        Icon::Lock => { // 匹配分支处理
            painter.rect_stroke( // 执行语句
                Rect::from_center_size(c + vec2(0.0, r * 0.20), vec2(r * 1.08, r * 0.86)), // 执行语句
                r * 0.16, // 执行语句
                stroke, // 传入或列举 stroke
                egui::StrokeKind::Inside, // 字段/参数 egui
            ); // 执行语句
            let points = arc(c + vec2(0.0, r * 0.08), r * 0.34, 180.0, 360.0, 14); // 绑定变量 points
            painter.add(Shape::line(points, stroke)); // 执行语句
            painter.circle_filled(c + vec2(0.0, r * 0.22), r * 0.08, color); // 执行语句
        } // 结束代码块
        Icon::Shield => { // 匹配分支处理
            let points = vec![ // 绑定变量 points
                p(0.0, -0.78), // 调用 p
                p(0.68, -0.52), // 调用 p
                p(0.60, 0.18), // 调用 p
                p(0.0, 0.78), // 调用 p
                p(-0.60, 0.18), // 调用 p
                p(-0.68, -0.52), // 调用 p
            ]; // 执行语句
            painter.add(Shape::closed_line(points, stroke)); // 执行语句
            painter.add(Shape::line( // 执行语句
                vec![p(-0.34, 0.02), p(-0.08, 0.28), p(0.40, -0.30)], // 执行语句
                stroke, // 传入或列举 stroke
            )); // 执行语句
        } // 结束代码块
        Icon::Monitor => { // 匹配分支处理
            painter.rect_stroke( // 执行语句
                Rect::from_center_size(c + vec2(0.0, -r * 0.10), vec2(r * 1.55, r * 1.06)), // 执行语句
                r * 0.15, // 执行语句
                stroke, // 传入或列举 stroke
                egui::StrokeKind::Inside, // 字段/参数 egui
            ); // 执行语句
            painter.line_segment([p(-0.30, 0.62), p(0.30, 0.62)], stroke); // 执行语句
            painter.line_segment([p(0.0, 0.42), p(0.0, 0.62)], stroke); // 执行语句
        } // 结束代码块
        Icon::Network => { // 匹配分支处理
            for point in [p(0.0, -0.62), p(-0.64, 0.54), p(0.64, 0.54)] { // 遍历循环
                painter.circle_stroke(point, r * 0.18, stroke); // 执行语句
            } // 结束代码块
            painter.line_segment([p(-0.08, -0.46), p(-0.52, 0.35)], stroke); // 执行语句
            painter.line_segment([p(0.08, -0.46), p(0.52, 0.35)], stroke); // 执行语句
            painter.line_segment([p(-0.44, 0.54), p(0.44, 0.54)], stroke); // 执行语句
        } // 结束代码块
        Icon::ArrowRight => { // 匹配分支处理
            painter.line_segment([p(-0.66, 0.0), p(0.60, 0.0)], stroke); // 执行语句
            painter.add(Shape::line( // 执行语句
                vec![p(0.20, -0.38), p(0.60, 0.0), p(0.20, 0.38)], // 执行语句
                stroke, // 传入或列举 stroke
            )); // 执行语句
        } // 结束代码块
        Icon::Eye => { // 匹配分支处理
            painter.add(Shape::line( // 执行语句
                vec![ // 执行语句
                    p(-0.78, 0.0), // 调用 p
                    p(-0.46, -0.36), // 调用 p
                    p(0.0, -0.48), // 调用 p
                    p(0.46, -0.36), // 调用 p
                    p(0.78, 0.0), // 调用 p
                    p(0.46, 0.36), // 调用 p
                    p(0.0, 0.48), // 调用 p
                    p(-0.46, 0.36), // 调用 p
                    p(-0.78, 0.0), // 调用 p
                ], // 结束代码块
                stroke, // 传入或列举 stroke
            )); // 执行语句
            painter.circle_stroke(c, r * 0.22, stroke); // 执行语句
        } // 结束代码块
        Icon::Copy => { // 匹配分支处理
            painter.rect_stroke( // 执行语句
                Rect::from_center_size(c + vec2(-r * 0.12, r * 0.12), vec2(r * 1.05, r * 1.05)), // 执行语句
                r * 0.12, // 执行语句
                stroke, // 传入或列举 stroke
                egui::StrokeKind::Inside, // 字段/参数 egui
            ); // 执行语句
            painter.add(Shape::line( // 执行语句
                vec![ // 执行语句
                    p(-0.24, -0.30), // 调用 p
                    p(-0.24, -0.56), // 调用 p
                    p(0.56, -0.56), // 调用 p
                    p(0.56, 0.22), // 调用 p
                    p(0.32, 0.22), // 调用 p
                ], // 结束代码块
                stroke, // 传入或列举 stroke
            )); // 执行语句
        } // 结束代码块
        Icon::Check => { // 匹配分支处理
            painter.add(Shape::line( // 执行语句
                vec![p(-0.66, 0.02), p(-0.18, 0.50), p(0.68, -0.48)], // 执行语句
                stroke, // 传入或列举 stroke
            )); // 执行语句
        } // 结束代码块
        Icon::Refresh => { // 匹配分支处理
            let points = arc(c, r * 0.62, -45.0, 245.0, 24); // 绑定变量 points
            painter.add(Shape::line(points, stroke)); // 执行语句
            painter.add(Shape::line( // 执行语句
                vec![p(0.30, -0.54), p(0.64, -0.54), p(0.64, -0.20)], // 执行语句
                stroke, // 传入或列举 stroke
            )); // 执行语句
        } // 结束代码块
        Icon::Info => { // 匹配分支处理
            painter.circle_stroke(c, r * 0.76, stroke); // 执行语句
            painter.line_segment([p(0.0, -0.10), p(0.0, 0.38)], stroke); // 执行语句
            painter.circle_filled(p(0.0, -0.42), r * 0.075, color); // 执行语句
        } // 结束代码块
        Icon::File => { // 匹配分支处理
            painter.add(Shape::closed_line( // 执行语句
                vec![ // 执行语句
                    p(-0.54, -0.74), // 调用 p
                    p(0.10, -0.74), // 调用 p
                    p(0.56, -0.28), // 调用 p
                    p(0.56, 0.74), // 调用 p
                    p(-0.54, 0.74), // 调用 p
                ], // 结束代码块
                stroke, // 传入或列举 stroke
            )); // 执行语句
            painter.add(Shape::line( // 执行语句
                vec![p(0.10, -0.74), p(0.10, -0.28), p(0.56, -0.28)], // 执行语句
                stroke, // 传入或列举 stroke
            )); // 执行语句
            painter.line_segment([p(-0.30, 0.18), p(0.30, 0.18)], stroke); // 执行语句
            painter.line_segment([p(-0.30, 0.46), p(0.10, 0.46)], stroke); // 执行语句
        } // 结束代码块
        Icon::Folder => { // 匹配分支处理
            painter.add(Shape::closed_line( // 执行语句
                vec![ // 执行语句
                    p(-0.78, -0.48), // 调用 p
                    p(-0.20, -0.48), // 调用 p
                    p(0.02, -0.26), // 调用 p
                    p(0.76, -0.26), // 调用 p
                    p(0.76, 0.58), // 调用 p
                    p(-0.78, 0.58), // 调用 p
                ], // 结束代码块
                stroke, // 传入或列举 stroke
            )); // 执行语句
            painter.line_segment([p(-0.78, 0.02), p(0.76, 0.02)], stroke); // 执行语句
        } // 结束代码块
        Icon::Keyboard => { // 匹配分支处理
            painter.rect_stroke( // 执行语句
                Rect::from_center_size(c, vec2(r * 1.62, r * 1.10)), // 执行语句
                r * 0.16, // 执行语句
                stroke, // 传入或列举 stroke
                egui::StrokeKind::Inside, // 字段/参数 egui
            ); // 执行语句
            for x in [-0.46_f32, -0.15, 0.16, 0.47] { // 遍历循环
                painter.circle_filled(p(x, -0.20), r * 0.055, color); // 执行语句
            } // 结束代码块
            painter.line_segment([p(-0.30, 0.25), p(0.30, 0.25)], stroke); // 执行语句
        } // 结束代码块
        Icon::Clipboard => { // 匹配分支处理
            painter.rect_stroke( // 执行语句
                Rect::from_center_size(c + vec2(0.0, r * 0.12), vec2(r * 1.08, r * 1.36)), // 执行语句
                r * 0.13, // 执行语句
                stroke, // 传入或列举 stroke
                egui::StrokeKind::Inside, // 字段/参数 egui
            ); // 执行语句
            painter.rect_stroke( // 执行语句
                Rect::from_center_size(c + vec2(0.0, -r * 0.62), vec2(r * 0.52, r * 0.24)), // 执行语句
                r * 0.07, // 执行语句
                stroke, // 传入或列举 stroke
                egui::StrokeKind::Inside, // 字段/参数 egui
            ); // 执行语句
            for y in [-0.05_f32, 0.28] { // 遍历循环
                painter.line_segment([p(-0.28, y), p(0.30, y)], stroke); // 执行语句
            } // 结束代码块
        } // 结束代码块
        Icon::Spark => { // 匹配分支处理
            let points = vec![ // 绑定变量 points
                p(0.0, -0.82), // 调用 p
                p(0.12, -0.14), // 调用 p
                p(0.80, 0.0), // 调用 p
                p(0.12, 0.14), // 调用 p
                p(0.0, 0.82), // 调用 p
                p(-0.12, 0.14), // 调用 p
                p(-0.80, 0.0), // 调用 p
                p(-0.12, -0.14), // 调用 p
            ]; // 执行语句
            painter.add(Shape::closed_line(points, stroke)); // 执行语句
        } // 结束代码块
        Icon::Globe => { // 匹配分支处理
            painter.circle_stroke(c, r * 0.74, stroke); // 执行语句
            painter.line_segment([p(-0.74, 0.0), p(0.74, 0.0)], stroke); // 执行语句
            painter.add(Shape::line(arc(c, r * 0.38, -90.0, 90.0, 16), stroke)); // 执行语句
            painter.add(Shape::line(arc(c, r * 0.38, 90.0, 270.0, 16), stroke)); // 执行语句
        } // 结束代码块
        Icon::ChevronDown => { // 匹配分支处理
            painter.add(Shape::line( // 执行语句
                vec![p(-0.42, -0.18), p(0.0, 0.24), p(0.42, -0.18)], // 执行语句
                stroke, // 传入或列举 stroke
            )); // 执行语句
        } // 结束代码块
        Icon::Close => { // 匹配分支处理
            painter.line_segment([p(-0.55, -0.55), p(0.55, 0.55)], stroke); // 执行语句
            painter.line_segment([p(0.55, -0.55), p(-0.55, 0.55)], stroke); // 执行语句
        } // 结束代码块
        Icon::Disconnect => { // 匹配分支处理
            painter.circle_stroke(c, r * 0.72, stroke); // 执行语句
            painter.line_segment([p(0.0, -0.52), p(0.0, -0.04)], stroke); // 执行语句
        } // 结束代码块
        Icon::Fullscreen => { // 匹配分支处理
            for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] { // 遍历循环
                painter.add(Shape::line( // 执行语句
                    vec![ // 执行语句
                        p(sx * 0.74, sy * 0.36), // 调用 p
                        p(sx * 0.74, sy * 0.74), // 调用 p
                        p(sx * 0.36, sy * 0.74), // 调用 p
                    ], // 结束代码块
                    stroke, // 传入或列举 stroke
                )); // 执行语句
            } // 结束代码块
        } // 结束代码块
        Icon::FullscreenExit => { // 匹配分支处理
            for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] { // 遍历循环
                painter.line_segment([p(sx * 0.36, sy * 0.36), p(sx * 0.74, sy * 0.36)], stroke); // 执行语句
                painter.line_segment([p(sx * 0.36, sy * 0.36), p(sx * 0.36, sy * 0.74)], stroke); // 执行语句
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

pub fn paint_logo(ui: &Ui, rect: Rect) { // 定义公开函数 paint_logo
    let painter = ui.painter(); // 绑定变量 painter
    let c = rect.center(); // 绑定变量 c
    let r = rect.width() * 0.5; // 绑定变量 r
    painter.circle_stroke(c, r * 0.68, Stroke::new(1.5_f32, theme::accent())); // 执行语句
    painter.circle_stroke( // 执行语句
        c + vec2(r * 0.06, -r * 0.06), // 执行语句
        r * 0.46, // 执行语句
        Stroke::new(1.0_f32, theme::accent_violet()), // 执行语句
    ); // 执行语句
    painter.line_segment( // 执行语句
        [c + vec2(-r * 0.50, r * 0.42), c + vec2(r * 0.44, -r * 0.52)], // 执行语句
        Stroke::new(1.2_f32, theme::accent_ice()), // 执行语句
    ); // 执行语句
    painter.circle_filled(c + vec2(r * 0.42, -r * 0.46), r * 0.11, theme::accent_ice()); // 执行语句
    painter.circle_filled( // 执行语句
        c + vec2(-r * 0.48, r * 0.46), // 执行语句
        r * 0.055, // 执行语句
        theme::accent_violet(), // 字段/参数 theme
    ); // 执行语句
} // 结束代码块

pub fn centered_text(painter: &Painter, center: egui::Pos2, text: &str, size: f32, color: Color32) { // 定义公开函数 centered_text
    painter.text( // 执行语句
        center, // 传入或列举 center
        Align2::CENTER_CENTER, // 执行语句
        text, // 传入或列举 text
        FontId::proportional(size), // 执行语句
        color, // 传入或列举 color
    ); // 执行语句
} // 结束代码块

fn arc( // 定义函数 arc
    center: egui::Pos2, // 字段/参数 center
    radius: f32, // 字段/参数 radius
    start_deg: f32, // 字段/参数 start_deg
    end_deg: f32, // 字段/参数 end_deg
    segments: usize, // 字段/参数 segments
) -> Vec<egui::Pos2> { // 执行语句
    let mut points = Vec::with_capacity(segments + 1); // 声明可变变量 points
    for i in 0..=segments { // 遍历循环
        let t = i as f32 / segments as f32; // 绑定变量 t
        let angle = (start_deg + (end_deg - start_deg) * t).to_radians(); // 绑定变量 angle
        points.push(center + vec2(radius * angle.cos(), radius * angle.sin())); // 执行语句
    } // 结束代码块
    points // 执行语句
} // 结束代码块
