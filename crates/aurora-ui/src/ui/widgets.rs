//! GUI 基础组件（widgets.rs）（对应 Java 工程中的 `com.aurora.client.controller.gui.ui` 包）。

use egui::{ // 引入模块 egui::
    pos2, vec2, Align, Color32, FontId, Layout, Margin, Rect, Response, RichText, Sense, Stroke, // 执行语句
    TextEdit, Ui, // 构造或分支 TextEdit
}; // 结束代码块

use aurora_client_core::repository::settings_repository::{UiMaterial, UiSkin}; // 引入模块 aurora_client_core::repository::setti...
use crate::theme; // 引入模块 crate::theme

use super::icons::{self, Icon}; // 引入模块 super::icons::

pub fn primary_button(ui: &mut Ui, text: &str, width: f32, height: f32, enabled: bool) -> Response { // 定义公开函数 primary_button
    let width = if width <= 0.0 { // 绑定变量 width
        ui.available_width() // 执行语句
    } else { // 否则分支
        width // 执行语句
    }; // 结束代码块
    let (rect, response) = ui.allocate_exact_size( // 解构绑定变量
        vec2(width.max(80.0), height), // 调用 vec2
        if enabled { // 条件判断
            Sense::click() // 执行语句
        } else { // 否则分支
            Sense::hover() // 执行语句
        }, // 结束代码块
    ); // 执行语句
    let hovered = enabled && response.hovered(); // 绑定变量 hovered
    let pressed = enabled && response.is_pointer_button_down_on(); // 绑定变量 pressed
    let frost = theme::active_skin() == UiSkin::FrostGlass; // 绑定变量 frost
    let (mut start, mut end) = if enabled { // 解构绑定变量
        (theme::accent_blue(), theme::accent_teal()) // 执行语句
    } else if frost { // 否则若满足条件
        ( // 开始代码块
            Color32::from_rgb(226, 229, 234), // 执行语句
            Color32::from_rgb(233, 235, 239), // 执行语句
        ) // 结束代码块
    } else { // 否则分支
        (Color32::from_rgb(52, 67, 82), Color32::from_rgb(55, 79, 86)) // 执行语句
    }; // 结束代码块
    if hovered { // 条件判断
        start = theme::mix_color(start, Color32::WHITE, 0.08); // 赋值 start
        end = theme::mix_color(end, Color32::WHITE, 0.08); // 赋值 end
    } // 结束代码块
    if pressed { // 条件判断
        start = theme::mix_color(start, Color32::BLACK, 0.06); // 赋值 start
        end = theme::mix_color(end, Color32::BLACK, 0.04); // 赋值 end
    } // 结束代码块
    if enabled { // 条件判断
        for (spread, alpha) in [(8.0_f32, 5_u8), (5.0, 8), (2.0, 10)] { // 遍历循环
            ui.painter().rect_filled( // 执行语句
                rect.expand(spread), // 执行语句
                if frost { // 条件判断
                    rect.height() * 0.5 + spread // 执行语句
                } else { // 否则分支
                    theme::radius_sm() as f32 + spread // 字段/参数 theme
                }, // 结束代码块
                if frost { // 条件判断
                    Color32::from_rgba_unmultiplied(20, 26, 36, alpha / 2) // 执行语句
                } else { // 否则分支
                    Color32::from_rgba_unmultiplied( // 执行语句
                        theme::accent().r(), // 字段/参数 theme
                        theme::accent().g(), // 字段/参数 theme
                        theme::accent().b(), // 字段/参数 theme
                        alpha, // 传入或列举 alpha
                    ) // 结束代码块
                }, // 结束代码块
            ); // 执行语句
        } // 结束代码块
    } // 结束代码块
    let radius = if frost { // 绑定变量 radius
        rect.height() * 0.5 // 执行语句
    } else { // 否则分支
        theme::radius_sm() as f32 // 字段/参数 theme
    }; // 结束代码块
    theme::paint_gradient_rounded_rect(ui.painter(), rect, radius, start, end); // 字段/参数 theme
    ui.painter().line_segment( // 执行语句
        [ // 开始代码块
            rect.left_top() + vec2(9.0, 1.0), // 执行语句
            rect.right_top() + vec2(-9.0, 1.0), // 执行语句
        ], // 结束代码块
        Stroke::new( // 执行语句
            1.0_f32, // 执行语句
            Color32::from_rgba_unmultiplied(255, 255, 255, if enabled { 70 } else { 20 }), // 执行语句
        ), // 结束代码块
    ); // 执行语句

    let text_color = if enabled { // 绑定变量 text_color
        theme::on_primary() // 字段/参数 theme
    } else if frost { // 否则若满足条件
        theme::text_disabled() // 字段/参数 theme
    } else { // 否则分支
        Color32::from_rgb(16, 27, 34) // 执行语句
    }; // 结束代码块
    let font = FontId::proportional(13.5); // 绑定变量 font
    let galley = ui.fonts(|fonts| fonts.layout_no_wrap(text.to_owned(), font, text_color)); // 绑定变量 galley
    let icon_size = 15.0; // 绑定变量 icon_size
    let gap = 8.0; // 绑定变量 gap
    let total = galley.size().x + icon_size + gap; // 绑定变量 total
    let text_pos = rect.center() - vec2(total * 0.5, galley.size().y * 0.5); // 绑定变量 text_pos
    ui.painter().galley(text_pos, galley.clone(), text_color); // 执行语句
    let icon_rect = Rect::from_center_size( // 绑定变量 icon_rect
        pos2( // 调用 pos2
            text_pos.x + galley.size().x + gap + icon_size * 0.5, // 执行语句
            rect.center().y, // 执行语句
        ), // 结束代码块
        vec2(icon_size, icon_size), // 调用 vec2
    ); // 执行语句
    icons::paint(ui.painter(), icon_rect, Icon::ArrowRight, text_color, 1.65); // 字段/参数 icons

    if enabled { // 条件判断
        response.on_hover_cursor(egui::CursorIcon::PointingHand) // 执行语句
    } else { // 否则分支
        response // 执行语句
    } // 结束代码块
} // 结束代码块

pub fn icon_button(ui: &mut Ui, icon: Icon, size: f32) -> Response { // 定义公开函数 icon_button
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click()); // 解构绑定变量
    let hovered = response.hovered(); // 绑定变量 hovered
    ui.painter().rect_filled( // 执行语句
        rect, // 传入或列举 rect
        theme::radius_sm() as f32 * 0.7, // 字段/参数 theme
        if hovered { // 条件判断
            theme::glass_fill_hover() // 字段/参数 theme
        } else { // 否则分支
            theme::glass_fill(false) // 字段/参数 theme
        }, // 结束代码块
    ); // 执行语句
    ui.painter().rect_stroke( // 执行语句
        rect, // 传入或列举 rect
        theme::radius_sm() as f32 * 0.7, // 字段/参数 theme
        Stroke::new(1.0_f32, theme::glass_stroke_soft()), // 执行语句
        egui::StrokeKind::Inside, // 字段/参数 egui
    ); // 执行语句
    let icon_rect = Rect::from_center_size(rect.center(), vec2(size * 0.48, size * 0.48)); // 绑定变量 icon_rect
    icons::paint( // 字段/参数 icons
        ui.painter(), // 执行语句
        icon_rect, // 传入或列举 icon_rect
        icon, // 传入或列举 icon
        if hovered { // 条件判断
            theme::text_hi() // 字段/参数 theme
        } else { // 否则分支
            theme::text_low() // 字段/参数 theme
        }, // 结束代码块
        1.5, // 执行语句
    ); // 执行语句
    response.on_hover_cursor(egui::CursorIcon::PointingHand) // 执行语句
} // 结束代码块

pub fn text_input( // 定义公开函数 text_input
    ui: &mut Ui, // 字段/参数 ui
    text: &mut String, // 字段/参数 text
    hint: &str, // 字段/参数 hint
    width: f32, // 字段/参数 width
    font: FontId, // 字段/参数 font
    password: bool, // 字段/参数 password
) -> Response { // 执行语句
    let frame = egui::Frame::new() // 绑定变量 frame
        .fill(theme::input_fill()) // 调用方法 fill
        .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft())) // 调用方法 stroke
        .corner_radius(theme::radius_sm()) // 调用方法 corner_radius
        .inner_margin(Margin::symmetric(13, 9)); // 调用方法 inner_margin
    let output = frame.show(ui, |ui| { // 绑定变量 output
        ui.set_width((width - 26.0).max(40.0)); // 执行语句
        ui.add( // 执行语句
            TextEdit::singleline(text) // 执行语句
                .frame(false) // 调用方法 frame
                .password(password) // 调用方法 password
                .hint_text(hint) // 调用方法 hint_text
                .hint_text_font(font.clone()) // 调用方法 hint_text_font
                .font(font) // 调用方法 font
                .text_color(theme::text_hi()) // 调用方法 text_color
                .desired_width(f32::INFINITY) // 调用方法 desired_width
                .margin(Margin::ZERO), // 调用方法 margin
        ) // 结束代码块
    }); // 结束代码块
    if output.inner.has_focus() { // 条件判断
        ui.painter().rect_stroke( // 执行语句
            output.response.rect.expand(1.5), // 执行语句
            theme::radius_sm() as f32 + 1.5, // 字段/参数 theme
            Stroke::new( // 执行语句
                1.5_f32, // 执行语句
                Color32::from_rgba_unmultiplied( // 执行语句
                    theme::accent().r(), // 字段/参数 theme
                    theme::accent().g(), // 字段/参数 theme
                    theme::accent().b(), // 字段/参数 theme
                    130, // 执行语句
                ), // 结束代码块
            ), // 结束代码块
            egui::StrokeKind::Outside, // 字段/参数 egui
        ); // 执行语句
    } // 结束代码块
    output.inner // 执行语句
} // 结束代码块

pub fn secondary_button(ui: &mut Ui, text: &str, width: f32, height: f32) -> Response { // 定义公开函数 secondary_button
    secondary_button_enabled(ui, text, width, height, true) // 调用 secondary_button_enabled
} // 结束代码块

pub fn secondary_button_enabled( // 定义公开函数 secondary_button_enabled
    ui: &mut Ui, // 字段/参数 ui
    text: &str, // 字段/参数 text
    width: f32, // 字段/参数 width
    height: f32, // 字段/参数 height
    enabled: bool, // 字段/参数 enabled
) -> Response { // 执行语句
    let width = if width <= 0.0 { // 绑定变量 width
        ui.available_width() // 执行语句
    } else { // 否则分支
        width // 执行语句
    }; // 结束代码块
    let (rect, response) = ui.allocate_exact_size( // 解构绑定变量
        vec2(width.max(80.0), height), // 调用 vec2
        if enabled { // 条件判断
            Sense::click() // 执行语句
        } else { // 否则分支
            Sense::hover() // 执行语句
        }, // 结束代码块
    ); // 执行语句
    let hovered = enabled && response.hovered(); // 绑定变量 hovered
    ui.painter().rect_filled( // 执行语句
        rect, // 传入或列举 rect
        theme::radius_sm() as f32, // 字段/参数 theme
        if hovered { // 条件判断
            theme::glass_fill_hover() // 字段/参数 theme
        } else { // 否则分支
            theme::glass_fill(false) // 字段/参数 theme
        }, // 结束代码块
    ); // 执行语句
    ui.painter().rect_stroke( // 执行语句
        rect, // 传入或列举 rect
        theme::radius_sm() as f32, // 字段/参数 theme
        Stroke::new(1.0_f32, theme::glass_stroke()), // 执行语句
        egui::StrokeKind::Inside, // 字段/参数 egui
    ); // 执行语句
    ui.painter().text( // 执行语句
        rect.center(), // 执行语句
        egui::Align2::CENTER_CENTER, // 字段/参数 egui
        text, // 传入或列举 text
        FontId::proportional(12.5), // 执行语句
        if enabled { // 条件判断
            theme::text_hi() // 字段/参数 theme
        } else { // 否则分支
            theme::text_disabled() // 字段/参数 theme
        }, // 结束代码块
    ); // 执行语句
    if enabled { // 条件判断
        response.on_hover_cursor(egui::CursorIcon::PointingHand) // 执行语句
    } else { // 否则分支
        response // 执行语句
    } // 结束代码块
} // 结束代码块

pub fn danger_button(ui: &mut Ui, text: &str, width: f32, height: f32) -> Response { // 定义公开函数 danger_button
    let width = if width <= 0.0 { // 绑定变量 width
        ui.available_width() // 执行语句
    } else { // 否则分支
        width // 执行语句
    }; // 结束代码块
    let (rect, response) = ui.allocate_exact_size(vec2(width.max(70.0), height), Sense::click()); // 解构绑定变量
    let hovered = response.hovered(); // 绑定变量 hovered
    ui.painter().rect_filled( // 执行语句
        rect, // 传入或列举 rect
        theme::radius_sm() as f32, // 字段/参数 theme
        Color32::from_rgba_unmultiplied(255, 90, 112, if hovered { 26 } else { 15 }), // 执行语句
    ); // 执行语句
    ui.painter().rect_stroke( // 执行语句
        rect, // 传入或列举 rect
        theme::radius_sm() as f32, // 字段/参数 theme
        Stroke::new( // 执行语句
            1.0_f32, // 执行语句
            Color32::from_rgba_unmultiplied(255, 123, 143, if hovered { 92 } else { 58 }), // 执行语句
        ), // 结束代码块
        egui::StrokeKind::Inside, // 字段/参数 egui
    ); // 执行语句
    ui.painter().text( // 执行语句
        rect.center(), // 执行语句
        egui::Align2::CENTER_CENTER, // 字段/参数 egui
        text, // 传入或列举 text
        FontId::proportional(12.0), // 执行语句
        theme::danger(), // 字段/参数 theme
    ); // 执行语句
    response.on_hover_cursor(egui::CursorIcon::PointingHand) // 执行语句
} // 结束代码块

pub fn icon_text_button(ui: &mut Ui, icon: Icon, text: &str, height: f32) -> Response { // 定义公开函数 icon_text_button
    let font = FontId::proportional(11.5); // 绑定变量 font
    let galley = ui.fonts(|fonts| fonts.layout_no_wrap(text.to_owned(), font, theme::text_mid())); // 绑定变量 galley
    let width = galley.size().x + 50.0; // 绑定变量 width
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click()); // 解构绑定变量
    let hovered = response.hovered(); // 绑定变量 hovered
    if hovered { // 条件判断
        ui.painter() // 执行语句
            .rect_filled(rect, 9.0, theme::glass_fill_hover()); // 调用方法 rect_filled
    } // 结束代码块
    let icon_rect = // 绑定变量 icon_rect
        Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(15.0, 15.0)); // 执行语句
    icons::paint( // 字段/参数 icons
        ui.painter(), // 执行语句
        icon_rect, // 传入或列举 icon_rect
        icon, // 传入或列举 icon
        if hovered { // 条件判断
            theme::accent_ice() // 字段/参数 theme
        } else { // 否则分支
            theme::text_low() // 字段/参数 theme
        }, // 结束代码块
        1.45, // 执行语句
    ); // 执行语句
    ui.painter().galley( // 执行语句
        pos2(rect.left() + 30.0, rect.center().y - galley.size().y * 0.5), // 调用 pos2
        galley, // 传入或列举 galley
        theme::text_hi(), // 字段/参数 theme
    ); // 执行语句
    response.on_hover_cursor(egui::CursorIcon::PointingHand) // 执行语句
} // 结束代码块

pub fn capability_chip(ui: &mut Ui, icon: Icon, title: &str, detail: &str, width: f32) { // 定义公开函数 capability_chip
    let horizontal_padding = 24.0; // 绑定变量 horizontal_padding
    let frame = egui::Frame::new() // 绑定变量 frame
        .fill(theme::glass_fill(false)) // 调用方法 fill
        .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft())) // 调用方法 stroke
        .corner_radius(theme::radius_md()) // 调用方法 corner_radius
        .inner_margin(Margin::symmetric(12, 7)); // 调用方法 inner_margin
    frame.show(ui, |ui| { // 执行语句
        ui.set_width((width - horizontal_padding).max(96.0)); // 执行语句
        ui.horizontal(|ui| { // 执行语句
            let (icon_rect, _) = ui.allocate_exact_size(vec2(23.0, 23.0), Sense::hover()); // 解构绑定变量
            ui.painter().rect_filled( // 执行语句
                icon_rect, // 传入或列举 icon_rect
                8.0, // 执行语句
                Color32::from_rgba_unmultiplied( // 执行语句
                    theme::accent().r(), // 字段/参数 theme
                    theme::accent().g(), // 字段/参数 theme
                    theme::accent().b(), // 字段/参数 theme
                    16, // 执行语句
                ), // 结束代码块
            ); // 执行语句
            icons::paint( // 字段/参数 icons
                ui.painter(), // 执行语句
                Rect::from_center_size(icon_rect.center(), vec2(14.0, 14.0)), // 执行语句
                icon, // 传入或列举 icon
                theme::accent(), // 字段/参数 theme
                1.4, // 执行语句
            ); // 执行语句
            ui.vertical(|ui| { // 执行语句
                ui.label(RichText::new(title).size(11.5).color(theme::text_hi())); // 执行语句
                ui.label(RichText::new(detail).size(9.5).color(theme::text_low())); // 执行语句
            }); // 结束代码块
        }); // 结束代码块
    }); // 结束代码块
} // 结束代码块

pub fn nav_tab(ui: &mut Ui, icon: Icon, label: &str, selected: bool) -> Response { // 定义公开函数 nav_tab
    let font = FontId::proportional(13.0); // 绑定变量 font
    let galley = ui.fonts(|fonts| { // 绑定变量 galley
        fonts.layout_no_wrap( // 执行语句
            label.to_owned(), // 执行语句
            font, // 传入或列举 font
            if selected { // 条件判断
                theme::text_hi() // 字段/参数 theme
            } else { // 否则分支
                theme::text_low() // 字段/参数 theme
            }, // 结束代码块
        ) // 结束代码块
    }); // 结束代码块
    let width = galley.size().x + 42.0; // 绑定变量 width
    let (rect, response) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click()); // 解构绑定变量
    let hovered = response.hovered(); // 绑定变量 hovered
    if selected || hovered { // 条件判断
        ui.painter().rect_filled( // 执行语句
            rect, // 传入或列举 rect
            theme::radius_sm() as f32, // 字段/参数 theme
            if selected { // 条件判断
                theme::glass_fill(true) // 字段/参数 theme
            } else { // 否则分支
                theme::glass_fill(false) // 字段/参数 theme
            }, // 结束代码块
        ); // 执行语句
        ui.painter().rect_stroke( // 执行语句
            rect, // 传入或列举 rect
            theme::radius_sm() as f32, // 字段/参数 theme
            Stroke::new( // 执行语句
                1.0_f32, // 执行语句
                if selected { // 条件判断
                    theme::glass_stroke() // 字段/参数 theme
                } else { // 否则分支
                    theme::glass_stroke_soft() // 字段/参数 theme
                }, // 结束代码块
            ), // 结束代码块
            egui::StrokeKind::Inside, // 字段/参数 egui
        ); // 执行语句
    } // 结束代码块
    let icon_rect = // 绑定变量 icon_rect
        Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(16.0, 16.0)); // 执行语句
    icons::paint( // 字段/参数 icons
        ui.painter(), // 执行语句
        icon_rect, // 传入或列举 icon_rect
        icon, // 传入或列举 icon
        if selected { // 条件判断
            theme::accent() // 字段/参数 theme
        } else { // 否则分支
            theme::text_low() // 字段/参数 theme
        }, // 结束代码块
        1.45, // 执行语句
    ); // 执行语句
    let text_pos = pos2(rect.left() + 31.0, rect.center().y - galley.size().y * 0.5); // 绑定变量 text_pos
    ui.painter().galley(text_pos, galley, theme::text_hi()); // 执行语句
    if selected { // 条件判断
        ui.painter().line_segment( // 执行语句
            [ // 开始代码块
                pos2(rect.left() + 10.0, rect.bottom() - 1.0), // 调用 pos2
                pos2(rect.right() - 10.0, rect.bottom() - 1.0), // 调用 pos2
            ], // 结束代码块
            Stroke::new( // 执行语句
                1.0_f32, // 执行语句
                Color32::from_rgba_unmultiplied( // 执行语句
                    theme::accent().r(), // 字段/参数 theme
                    theme::accent().g(), // 字段/参数 theme
                    theme::accent().b(), // 字段/参数 theme
                    160, // 执行语句
                ), // 结束代码块
            ), // 结束代码块
        ); // 执行语句
    } // 结束代码块
    response.on_hover_cursor(egui::CursorIcon::PointingHand) // 执行语句
} // 结束代码块

pub fn pill(ui: &mut Ui, label: &str, color: Color32, dot: bool) -> Response { // 定义公开函数 pill
    let font = FontId::proportional(10.5); // 绑定变量 font
    let galley = ui.fonts(|fonts| fonts.layout_no_wrap(label.to_owned(), font, color)); // 绑定变量 galley
    let width = galley.size().x + if dot { 28.0 } else { 18.0 }; // 绑定变量 width
    let (rect, response) = ui.allocate_exact_size(vec2(width, 25.0), Sense::hover()); // 解构绑定变量
    ui.painter().rect_filled( // 执行语句
        rect, // 传入或列举 rect
        99.0, // 执行语句
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 14), // 执行语句
    ); // 执行语句
    ui.painter().rect_stroke( // 执行语句
        rect, // 传入或列举 rect
        99.0, // 执行语句
        Stroke::new( // 执行语句
            1.0_f32, // 执行语句
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 35), // 执行语句
        ), // 结束代码块
        egui::StrokeKind::Inside, // 字段/参数 egui
    ); // 执行语句
    let text_x = if dot { // 绑定变量 text_x
        ui.painter() // 执行语句
            .circle_filled(pos2(rect.left() + 11.0, rect.center().y), 3.0, color); // 调用方法 circle_filled
        rect.left() + 19.0 // 执行语句
    } else { // 否则分支
        rect.left() + 9.0 // 执行语句
    }; // 结束代码块
    ui.painter().galley( // 执行语句
        pos2(text_x, rect.center().y - galley.size().y * 0.5), // 调用 pos2
        galley, // 传入或列举 galley
        color, // 传入或列举 color
    ); // 执行语句
    response // 执行语句
} // 结束代码块

pub fn toggle(ui: &mut Ui, value: &mut bool) -> Response { // 定义公开函数 toggle
    let (rect, mut response) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click()); // 解构绑定变量
    if response.clicked() { // 条件判断
        *value = !*value; // 赋值 *value
        response.mark_changed(); // 执行语句
    } // 结束代码块
    let t = ui.ctx().animate_bool(response.id, *value); // 绑定变量 t
    let track = if t > 0.0 { // 绑定变量 track
        theme::mix_color( // 字段/参数 theme
            Color32::from_rgba_unmultiplied(156, 179, 202, 38), // 执行语句
            theme::accent_teal(), // 字段/参数 theme
            t, // 传入或列举 t
        ) // 结束代码块
    } else { // 否则分支
        Color32::from_rgba_unmultiplied(156, 179, 202, 38) // 执行语句
    }; // 结束代码块
    ui.painter().rect_filled(rect, 99.0, track); // 执行语句
    ui.painter().rect_stroke( // 执行语句
        rect, // 传入或列举 rect
        99.0, // 执行语句
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(205, 232, 255, 26)), // 执行语句
        egui::StrokeKind::Inside, // 字段/参数 egui
    ); // 执行语句
    let knob_x = rect.left() + 9.5 + (rect.width() - 19.0) * t; // 绑定变量 knob_x
    let knob_color = if t > 0.01 { // 绑定变量 knob_color
        theme::mix_color( // 字段/参数 theme
            Color32::from_rgb(157, 174, 194), // 执行语句
            Color32::from_rgb(240, 254, 255), // 执行语句
            t, // 传入或列举 t
        ) // 结束代码块
    } else { // 否则分支
        Color32::from_rgb(157, 174, 194) // 执行语句
    }; // 结束代码块
    ui.painter() // 执行语句
        .circle_filled(pos2(knob_x, rect.center().y), 6.5, knob_color); // 调用方法 circle_filled
    response.on_hover_cursor(egui::CursorIcon::PointingHand) // 执行语句
} // 结束代码块

pub fn material_selector(ui: &mut Ui, current: &mut UiMaterial) -> bool { // 定义公开函数 material_selector
    let mut changed = false; // 声明可变变量 changed
    egui::Frame::new() // 字段/参数 egui
        .fill(theme::tokens().input_fill) // 调用方法 fill
        .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft())) // 调用方法 stroke
        .corner_radius(8) // 调用方法 corner_radius
        .inner_margin(egui::Margin::same(2)) // 调用方法 inner_margin
        .show(ui, |ui| { // 调用方法 show
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| { // 执行语句
                ui.spacing_mut().item_spacing.x = 2.0; // 赋值 ui.spacing_mut().item...
                for material in UiMaterial::ALL { // 遍历循环
                    let selected = *current == material; // 绑定变量 selected
                    let response = ui.add( // 绑定变量 response
                        egui::Button::new(RichText::new(material.label()).size(9.5).color( // 字段/参数 egui
                            if selected { // 条件判断
                                theme::accent_ice() // 字段/参数 theme
                            } else { // 否则分支
                                theme::text_low() // 字段/参数 theme
                            }, // 结束代码块
                        )) // 执行语句
                        .fill(if selected { // 调用方法 fill
                            Color32::from_rgba_unmultiplied( // 执行语句
                                theme::accent().r(), // 字段/参数 theme
                                theme::accent().g(), // 字段/参数 theme
                                theme::accent().b(), // 字段/参数 theme
                                28, // 执行语句
                            ) // 结束代码块
                        } else { // 否则分支
                            Color32::TRANSPARENT // 执行语句
                        }) // 结束代码块
                        .stroke(if selected { // 调用方法 stroke
                            Stroke::new( // 执行语句
                                1.0_f32, // 执行语句
                                Color32::from_rgba_unmultiplied( // 执行语句
                                    theme::accent().r(), // 字段/参数 theme
                                    theme::accent().g(), // 字段/参数 theme
                                    theme::accent().b(), // 字段/参数 theme
                                    52, // 执行语句
                                ), // 结束代码块
                            ) // 结束代码块
                        } else { // 否则分支
                            Stroke::NONE // 执行语句
                        }) // 结束代码块
                        .corner_radius(6) // 调用方法 corner_radius
                        .min_size(vec2(42.0, 25.0)), // 调用方法 min_size
                    ); // 执行语句
                    if response.clicked() && !selected { // 条件判断
                        *current = material; // 赋值 *current
                        changed = true; // 赋值 changed
                    } // 结束代码块
                } // 结束代码块
            }); // 结束代码块
        }); // 结束代码块
    changed // 执行语句
} // 结束代码块

pub fn skin_selector(ui: &mut Ui, current: &mut UiSkin, compact: bool) -> bool { // 定义公开函数 skin_selector
    let mut changed = false; // 声明可变变量 changed
    egui::Frame::new() // 字段/参数 egui
        .fill(theme::tokens().input_fill) // 调用方法 fill
        .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft())) // 调用方法 stroke
        .corner_radius(if compact { 8 } else { 9 }) // 调用方法 corner_radius
        .inner_margin(egui::Margin::same(2)) // 调用方法 inner_margin
        .show(ui, |ui| { // 调用方法 show
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| { // 执行语句
                ui.spacing_mut().item_spacing.x = 2.0; // 赋值 ui.spacing_mut().item...
                for skin in UiSkin::ALL { // 遍历循环
                    let selected = *current == skin; // 绑定变量 selected
                    let response = ui // 绑定变量 response
                        .add( // 调用方法 add
                            egui::Button::new( // 字段/参数 egui
                                RichText::new(if compact { // 执行语句
                                    skin.short_label() // 执行语句
                                } else { // 否则分支
                                    skin.label() // 执行语句
                                }) // 结束代码块
                                .size(if compact { 9.5 } else { 10.5 }) // 调用方法 size
                                .color(if selected { // 调用方法 color
                                    theme::accent_ice() // 字段/参数 theme
                                } else { // 否则分支
                                    theme::text_low() // 字段/参数 theme
                                }), // 执行语句
                            ) // 结束代码块
                            .fill(if selected { // 调用方法 fill
                                Color32::from_rgba_unmultiplied( // 执行语句
                                    theme::accent().r(), // 字段/参数 theme
                                    theme::accent().g(), // 字段/参数 theme
                                    theme::accent().b(), // 字段/参数 theme
                                    30, // 执行语句
                                ) // 结束代码块
                            } else { // 否则分支
                                Color32::TRANSPARENT // 执行语句
                            }) // 结束代码块
                            .stroke(if selected { // 调用方法 stroke
                                Stroke::new( // 执行语句
                                    1.0_f32, // 执行语句
                                    Color32::from_rgba_unmultiplied( // 执行语句
                                        theme::accent().r(), // 字段/参数 theme
                                        theme::accent().g(), // 字段/参数 theme
                                        theme::accent().b(), // 字段/参数 theme
                                        58, // 执行语句
                                    ), // 结束代码块
                                ) // 结束代码块
                            } else { // 否则分支
                                Stroke::NONE // 执行语句
                            }) // 结束代码块
                            .corner_radius(6) // 调用方法 corner_radius
                            .min_size(vec2(if compact { 46.0 } else { 86.0 }, 25.0)), // 调用方法 min_size
                        ) // 结束代码块
                        .on_hover_text(skin.detail()); // 调用方法 on_hover_text
                    if response.clicked() && !selected { // 条件判断
                        *current = skin; // 赋值 *current
                        changed = true; // 赋值 changed
                    } // 结束代码块
                } // 结束代码块
            }); // 结束代码块
        }); // 结束代码块
    changed // 执行语句
} // 结束代码块

pub fn radar(ui: &mut Ui, size: f32, color: Color32, scanning: bool) -> Response { // 定义公开函数 radar
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::hover()); // 解构绑定变量
    let painter = ui.painter(); // 绑定变量 painter
    let center = rect.center(); // 绑定变量 center
    let radius = size * 0.5 - 2.0; // 绑定变量 radius
    let frost = theme::active_skin() == UiSkin::FrostGlass; // 绑定变量 frost
    let line = Color32::from_rgba_unmultiplied( // 绑定变量 line
        color.r(), // 执行语句
        color.g(), // 执行语句
        color.b(), // 执行语句
        if frost { 62 } else { 34 }, // 条件判断
    ); // 执行语句
    let soft = Color32::from_rgba_unmultiplied( // 绑定变量 soft
        color.r(), // 执行语句
        color.g(), // 执行语句
        color.b(), // 执行语句
        if frost { 36 } else { 21 }, // 条件判断
    ); // 执行语句
    for factor in [0.42_f32, 0.70, 1.0] { // 遍历循环
        painter.circle_stroke(center, radius * factor, Stroke::new(1.0_f32, line)); // 执行语句
    } // 结束代码块
    painter.line_segment( // 执行语句
        [ // 开始代码块
            pos2(center.x - radius, center.y), // 调用 pos2
            pos2(center.x + radius, center.y), // 调用 pos2
        ], // 结束代码块
        Stroke::new(1.0_f32, soft), // 执行语句
    ); // 执行语句
    painter.line_segment( // 执行语句
        [ // 开始代码块
            pos2(center.x, center.y - radius), // 调用 pos2
            pos2(center.x, center.y + radius), // 调用 pos2
        ], // 结束代码块
        Stroke::new(1.0_f32, soft), // 执行语句
    ); // 执行语句

    let angle = ui.input(|input| input.time as f32 * 0.62); // 绑定变量 angle
    if scanning { // 条件判断
        for i in 0..22 { // 遍历循环
            let a0 = angle + i as f32 * 0.018; // 绑定变量 a0
            let a1 = a0 + 0.022; // 绑定变量 a1
            let alpha = (i as f32 / 22.0 * 80.0) as u8; // 绑定变量 alpha
            painter.line_segment( // 执行语句
                [center, center + vec2(radius * a0.cos(), radius * a0.sin())], // 执行语句
                Stroke::new( // 执行语句
                    1.2_f32, // 执行语句
                    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha), // 执行语句
                ), // 结束代码块
            ); // 执行语句
            let _ = a1; // 绑定变量 _
        } // 结束代码块
        ui.ctx() // 执行语句
            .request_repaint_after(std::time::Duration::from_millis(50)); // 调用方法 request_repaint_after
    } // 结束代码块
    painter.circle_filled(center + vec2(-radius * 0.45, radius * 0.18), 2.5, color); // 执行语句
    painter.circle_filled(center + vec2(radius * 0.35, radius * 0.38), 1.8, color); // 执行语句

    let core = Rect::from_center_size(center, vec2(54.0, 54.0)); // 绑定变量 core
    painter.rect_filled( // 执行语句
        core, // 传入或列举 core
        17.0, // 执行语句
        Color32::from_rgba_unmultiplied( // 执行语句
            theme::accent().r(), // 字段/参数 theme
            theme::accent().g(), // 字段/参数 theme
            theme::accent().b(), // 字段/参数 theme
            32, // 执行语句
        ), // 结束代码块
    ); // 执行语句
    painter.rect_stroke( // 执行语句
        core, // 传入或列举 core
        17.0, // 执行语句
        Stroke::new( // 执行语句
            1.0_f32, // 执行语句
            Color32::from_rgba_unmultiplied( // 执行语句
                theme::accent_ice().r(), // 字段/参数 theme
                theme::accent_ice().g(), // 字段/参数 theme
                theme::accent_ice().b(), // 字段/参数 theme
                62, // 执行语句
            ), // 结束代码块
        ), // 结束代码块
        egui::StrokeKind::Inside, // 字段/参数 egui
    ); // 执行语句
    icons::paint( // 字段/参数 icons
        ui.painter(), // 执行语句
        Rect::from_center_size(center, vec2(24.0, 24.0)), // 执行语句
        Icon::Monitor, // 执行语句
        if frost { // 条件判断
            theme::accent() // 字段/参数 theme
        } else { // 否则分支
            Color32::from_rgb(170, 230, 255) // 执行语句
        }, // 结束代码块
        1.55, // 执行语句
    ); // 执行语句
    response // 执行语句
} // 结束代码块

pub fn metric_row(ui: &mut Ui, label: &str, value: &str, accent: Option<Color32>) { // 定义公开函数 metric_row
    ui.horizontal(|ui| { // 执行语句
        ui.label(RichText::new(label).size(10.5).color(theme::text_low())); // 执行语句
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
            if let Some(color) = accent { // 模式匹配条件分支
                ui.label(RichText::new(value).size(10.5).color(color)); // 执行语句
            } else { // 否则分支
                ui.label(RichText::new(value).size(10.5).color(theme::text_mid())); // 执行语句
            } // 结束代码块
        }); // 结束代码块
    }); // 结束代码块
} // 结束代码块

pub fn section_label(ui: &mut Ui, text: &str) { // 定义公开函数 section_label
    ui.label( // 执行语句
        RichText::new(text) // 执行语句
            .size(9.5) // 调用方法 size
            .strong() // 调用方法 strong
            .color(Color32::from_rgba_unmultiplied( // 调用方法 color
                theme::accent().r(), // 字段/参数 theme
                theme::accent().g(), // 字段/参数 theme
                theme::accent().b(), // 字段/参数 theme
                205, // 执行语句
            )), // 执行语句
    ); // 执行语句
} // 结束代码块

pub fn step_badge(ui: &mut Ui, number: &str) { // 定义公开函数 step_badge
    let (rect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover()); // 解构绑定变量
    ui.painter().rect_filled(rect, 9.0, theme::glass_fill(true)); // 执行语句
    ui.painter().rect_stroke( // 执行语句
        rect, // 传入或列举 rect
        9.0, // 执行语句
        Stroke::new(1.0_f32, theme::glass_stroke()), // 执行语句
        egui::StrokeKind::Inside, // 字段/参数 egui
    ); // 执行语句
    ui.painter().text( // 执行语句
        rect.center(), // 执行语句
        egui::Align2::CENTER_CENTER, // 字段/参数 egui
        number, // 传入或列举 number
        FontId::monospace(11.5), // 执行语句
        theme::accent(), // 字段/参数 theme
    ); // 执行语句
} // 结束代码块

pub fn option_row(ui: &mut Ui, title: &str, detail: &str, value: &mut bool) -> bool { // 定义公开函数 option_row
    let mut changed = false; // 声明可变变量 changed
    ui.horizontal(|ui| { // 执行语句
        ui.vertical(|ui| { // 执行语句
            ui.label(RichText::new(title).size(12.0).color(theme::text_hi())); // 执行语句
            ui.label(RichText::new(detail).size(10.0).color(theme::text_low())); // 执行语句
        }); // 结束代码块
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| { // 执行语句
            if toggle(ui, value).changed() { // 条件判断
                changed = true; // 赋值 changed
            } // 结束代码块
        }); // 结束代码块
    }); // 结束代码块
    changed // 执行语句
} // 结束代码块

pub fn divider(ui: &mut Ui) { // 定义公开函数 divider
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover()); // 解构绑定变量
    let mut mesh = egui::Mesh::default(); // 声明可变变量 mesh
    let transparent = Color32::TRANSPARENT; // 绑定变量 transparent
    let line = theme::glass_stroke(); // 绑定变量 line
    mesh.colored_vertex(rect.left_top(), transparent); // 执行语句
    mesh.colored_vertex(rect.right_top(), transparent); // 执行语句
    mesh.colored_vertex(rect.left_bottom(), line); // 执行语句
    mesh.colored_vertex(rect.right_bottom(), line); // 执行语句
    mesh.add_triangle(0, 1, 2); // 执行语句
    mesh.add_triangle(1, 3, 2); // 执行语句
    ui.painter().add(egui::Shape::mesh(mesh)); // 执行语句
} // 结束代码块
