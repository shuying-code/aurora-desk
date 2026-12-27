//! GUI 基础组件（widgets.rs）（对应 Java 工程中的 `com.aurora.client.controller.gui.ui` 包）。

use egui::{
    pos2, vec2, Align, Color32, FontId, Layout, Margin, Rect, Response, RichText, Sense, Stroke,
    TextEdit, Ui,
};

use crate::repository::settings_repository::{UiMaterial, UiSkin};
use crate::controller::gui::theme;

use super::icons::{self, Icon};

pub fn primary_button(ui: &mut Ui, text: &str, width: f32, height: f32, enabled: bool) -> Response {
    let width = if width <= 0.0 {
        ui.available_width()
    } else {
        width
    };
    let (rect, response) = ui.allocate_exact_size(
        vec2(width.max(80.0), height),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let hovered = enabled && response.hovered();
    let pressed = enabled && response.is_pointer_button_down_on();
    let frost = theme::active_skin() == UiSkin::FrostGlass;
    let (mut start, mut end) = if enabled {
        (theme::accent_blue(), theme::accent_teal())
    } else if frost {
        (
            Color32::from_rgb(226, 229, 234),
            Color32::from_rgb(233, 235, 239),
        )
    } else {
        (Color32::from_rgb(52, 67, 82), Color32::from_rgb(55, 79, 86))
    };
    if hovered {
        start = theme::mix_color(start, Color32::WHITE, 0.08);
        end = theme::mix_color(end, Color32::WHITE, 0.08);
    }
    if pressed {
        start = theme::mix_color(start, Color32::BLACK, 0.06);
        end = theme::mix_color(end, Color32::BLACK, 0.04);
    }
    if enabled {
        for (spread, alpha) in [(8.0_f32, 5_u8), (5.0, 8), (2.0, 10)] {
            ui.painter().rect_filled(
                rect.expand(spread),
                if frost {
                    rect.height() * 0.5 + spread
                } else {
                    theme::radius_sm() as f32 + spread
                },
                if frost {
                    Color32::from_rgba_unmultiplied(20, 26, 36, alpha / 2)
                } else {
                    Color32::from_rgba_unmultiplied(
                        theme::accent().r(),
                        theme::accent().g(),
                        theme::accent().b(),
                        alpha,
                    )
                },
            );
        }
    }
    let radius = if frost {
        rect.height() * 0.5
    } else {
        theme::radius_sm() as f32
    };
    theme::paint_gradient_rounded_rect(ui.painter(), rect, radius, start, end);
    ui.painter().line_segment(
        [
            rect.left_top() + vec2(9.0, 1.0),
            rect.right_top() + vec2(-9.0, 1.0),
        ],
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(255, 255, 255, if enabled { 70 } else { 20 }),
        ),
    );

    let text_color = if enabled {
        theme::on_primary()
    } else if frost {
        theme::text_disabled()
    } else {
        Color32::from_rgb(16, 27, 34)
    };
    let font = FontId::proportional(13.5);
    let galley = ui.fonts(|fonts| fonts.layout_no_wrap(text.to_owned(), font, text_color));
    let icon_size = 15.0;
    let gap = 8.0;
    let total = galley.size().x + icon_size + gap;
    let text_pos = rect.center() - vec2(total * 0.5, galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley.clone(), text_color);
    let icon_rect = Rect::from_center_size(
        pos2(
            text_pos.x + galley.size().x + gap + icon_size * 0.5,
            rect.center().y,
        ),
        vec2(icon_size, icon_size),
    );
    icons::paint(ui.painter(), icon_rect, Icon::ArrowRight, text_color, 1.65);

    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

pub fn icon_button(ui: &mut Ui, icon: Icon, size: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let hovered = response.hovered();
    ui.painter().rect_filled(
        rect,
        theme::radius_sm() as f32 * 0.7,
        if hovered {
            theme::glass_fill_hover()
        } else {
            theme::glass_fill(false)
        },
    );
    ui.painter().rect_stroke(
        rect,
        theme::radius_sm() as f32 * 0.7,
        Stroke::new(1.0_f32, theme::glass_stroke_soft()),
        egui::StrokeKind::Inside,
    );
    let icon_rect = Rect::from_center_size(rect.center(), vec2(size * 0.48, size * 0.48));
    icons::paint(
        ui.painter(),
        icon_rect,
        icon,
        if hovered {
            theme::text_hi()
        } else {
            theme::text_low()
        },
        1.5,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn text_input(
    ui: &mut Ui,
    text: &mut String,
    hint: &str,
    width: f32,
    font: FontId,
    password: bool,
) -> Response {
    let frame = egui::Frame::new()
        .fill(theme::input_fill())
        .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft()))
        .corner_radius(theme::radius_sm())
        .inner_margin(Margin::symmetric(13, 9));
    let output = frame.show(ui, |ui| {
        ui.set_width((width - 26.0).max(40.0));
        ui.add(
            TextEdit::singleline(text)
                .frame(false)
                .password(password)
                .hint_text(hint)
                .hint_text_font(font.clone())
                .font(font)
                .text_color(theme::text_hi())
                .desired_width(f32::INFINITY)
                .margin(Margin::ZERO),
        )
    });
    if output.inner.has_focus() {
        ui.painter().rect_stroke(
            output.response.rect.expand(1.5),
            theme::radius_sm() as f32 + 1.5,
            Stroke::new(
                1.5_f32,
                Color32::from_rgba_unmultiplied(
                    theme::accent().r(),
                    theme::accent().g(),
                    theme::accent().b(),
                    130,
                ),
            ),
            egui::StrokeKind::Outside,
        );
    }
    output.inner
}

pub fn secondary_button(ui: &mut Ui, text: &str, width: f32, height: f32) -> Response {
    secondary_button_enabled(ui, text, width, height, true)
}

pub fn secondary_button_enabled(
    ui: &mut Ui,
    text: &str,
    width: f32,
    height: f32,
    enabled: bool,
) -> Response {
    let width = if width <= 0.0 {
        ui.available_width()
    } else {
        width
    };
    let (rect, response) = ui.allocate_exact_size(
        vec2(width.max(80.0), height),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let hovered = enabled && response.hovered();
    ui.painter().rect_filled(
        rect,
        theme::radius_sm() as f32,
        if hovered {
            theme::glass_fill_hover()
        } else {
            theme::glass_fill(false)
        },
    );
    ui.painter().rect_stroke(
        rect,
        theme::radius_sm() as f32,
        Stroke::new(1.0_f32, theme::glass_stroke()),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        FontId::proportional(12.5),
        if enabled {
            theme::text_hi()
        } else {
            theme::text_disabled()
        },
    );
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

pub fn danger_button(ui: &mut Ui, text: &str, width: f32, height: f32) -> Response {
    let width = if width <= 0.0 {
        ui.available_width()
    } else {
        width
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width.max(70.0), height), Sense::click());
    let hovered = response.hovered();
    ui.painter().rect_filled(
        rect,
        theme::radius_sm() as f32,
        Color32::from_rgba_unmultiplied(255, 90, 112, if hovered { 26 } else { 15 }),
    );
    ui.painter().rect_stroke(
        rect,
        theme::radius_sm() as f32,
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(255, 123, 143, if hovered { 92 } else { 58 }),
        ),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        FontId::proportional(12.0),
        theme::danger(),
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn icon_text_button(ui: &mut Ui, icon: Icon, text: &str, height: f32) -> Response {
    let font = FontId::proportional(11.5);
    let galley = ui.fonts(|fonts| fonts.layout_no_wrap(text.to_owned(), font, theme::text_mid()));
    let width = galley.size().x + 50.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter()
            .rect_filled(rect, 9.0, theme::glass_fill_hover());
    }
    let icon_rect =
        Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(15.0, 15.0));
    icons::paint(
        ui.painter(),
        icon_rect,
        icon,
        if hovered {
            theme::accent_ice()
        } else {
            theme::text_low()
        },
        1.45,
    );
    ui.painter().galley(
        pos2(rect.left() + 30.0, rect.center().y - galley.size().y * 0.5),
        galley,
        theme::text_hi(),
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn capability_chip(ui: &mut Ui, icon: Icon, title: &str, detail: &str, width: f32) {
    let horizontal_padding = 24.0;
    let frame = egui::Frame::new()
        .fill(theme::glass_fill(false))
        .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft()))
        .corner_radius(theme::radius_md())
        .inner_margin(Margin::symmetric(12, 7));
    frame.show(ui, |ui| {
        ui.set_width((width - horizontal_padding).max(96.0));
        ui.horizontal(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(vec2(23.0, 23.0), Sense::hover());
            ui.painter().rect_filled(
                icon_rect,
                8.0,
                Color32::from_rgba_unmultiplied(
                    theme::accent().r(),
                    theme::accent().g(),
                    theme::accent().b(),
                    16,
                ),
            );
            icons::paint(
                ui.painter(),
                Rect::from_center_size(icon_rect.center(), vec2(14.0, 14.0)),
                icon,
                theme::accent(),
                1.4,
            );
            ui.vertical(|ui| {
                ui.label(RichText::new(title).size(11.5).color(theme::text_hi()));
                ui.label(RichText::new(detail).size(9.5).color(theme::text_low()));
            });
        });
    });
}

pub fn nav_tab(ui: &mut Ui, icon: Icon, label: &str, selected: bool) -> Response {
    let font = FontId::proportional(13.0);
    let galley = ui.fonts(|fonts| {
        fonts.layout_no_wrap(
            label.to_owned(),
            font,
            if selected {
                theme::text_hi()
            } else {
                theme::text_low()
            },
        )
    });
    let width = galley.size().x + 42.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click());
    let hovered = response.hovered();
    if selected || hovered {
        ui.painter().rect_filled(
            rect,
            theme::radius_sm() as f32,
            if selected {
                theme::glass_fill(true)
            } else {
                theme::glass_fill(false)
            },
        );
        ui.painter().rect_stroke(
            rect,
            theme::radius_sm() as f32,
            Stroke::new(
                1.0_f32,
                if selected {
                    theme::glass_stroke()
                } else {
                    theme::glass_stroke_soft()
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
    let icon_rect =
        Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(16.0, 16.0));
    icons::paint(
        ui.painter(),
        icon_rect,
        icon,
        if selected {
            theme::accent()
        } else {
            theme::text_low()
        },
        1.45,
    );
    let text_pos = pos2(rect.left() + 31.0, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(text_pos, galley, theme::text_hi());
    if selected {
        ui.painter().line_segment(
            [
                pos2(rect.left() + 10.0, rect.bottom() - 1.0),
                pos2(rect.right() - 10.0, rect.bottom() - 1.0),
            ],
            Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(
                    theme::accent().r(),
                    theme::accent().g(),
                    theme::accent().b(),
                    160,
                ),
            ),
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn pill(ui: &mut Ui, label: &str, color: Color32, dot: bool) -> Response {
    let font = FontId::proportional(10.5);
    let galley = ui.fonts(|fonts| fonts.layout_no_wrap(label.to_owned(), font, color));
    let width = galley.size().x + if dot { 28.0 } else { 18.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 25.0), Sense::hover());
    ui.painter().rect_filled(
        rect,
        99.0,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 14),
    );
    ui.painter().rect_stroke(
        rect,
        99.0,
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 35),
        ),
        egui::StrokeKind::Inside,
    );
    let text_x = if dot {
        ui.painter()
            .circle_filled(pos2(rect.left() + 11.0, rect.center().y), 3.0, color);
        rect.left() + 19.0
    } else {
        rect.left() + 9.0
    };
    ui.painter().galley(
        pos2(text_x, rect.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
    response
}

pub fn toggle(ui: &mut Ui, value: &mut bool) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool(response.id, *value);
    let track = if t > 0.0 {
        theme::mix_color(
            Color32::from_rgba_unmultiplied(156, 179, 202, 38),
            theme::accent_teal(),
            t,
        )
    } else {
        Color32::from_rgba_unmultiplied(156, 179, 202, 38)
    };
    ui.painter().rect_filled(rect, 99.0, track);
    ui.painter().rect_stroke(
        rect,
        99.0,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(205, 232, 255, 26)),
        egui::StrokeKind::Inside,
    );
    let knob_x = rect.left() + 9.5 + (rect.width() - 19.0) * t;
    let knob_color = if t > 0.01 {
        theme::mix_color(
            Color32::from_rgb(157, 174, 194),
            Color32::from_rgb(240, 254, 255),
            t,
        )
    } else {
        Color32::from_rgb(157, 174, 194)
    };
    ui.painter()
        .circle_filled(pos2(knob_x, rect.center().y), 6.5, knob_color);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn material_selector(ui: &mut Ui, current: &mut UiMaterial) -> bool {
    let mut changed = false;
    egui::Frame::new()
        .fill(theme::tokens().input_fill)
        .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft()))
        .corner_radius(8)
        .inner_margin(egui::Margin::same(2))
        .show(ui, |ui| {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for material in UiMaterial::ALL {
                    let selected = *current == material;
                    let response = ui.add(
                        egui::Button::new(RichText::new(material.label()).size(9.5).color(
                            if selected {
                                theme::accent_ice()
                            } else {
                                theme::text_low()
                            },
                        ))
                        .fill(if selected {
                            Color32::from_rgba_unmultiplied(
                                theme::accent().r(),
                                theme::accent().g(),
                                theme::accent().b(),
                                28,
                            )
                        } else {
                            Color32::TRANSPARENT
                        })
                        .stroke(if selected {
                            Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(
                                    theme::accent().r(),
                                    theme::accent().g(),
                                    theme::accent().b(),
                                    52,
                                ),
                            )
                        } else {
                            Stroke::NONE
                        })
                        .corner_radius(6)
                        .min_size(vec2(42.0, 25.0)),
                    );
                    if response.clicked() && !selected {
                        *current = material;
                        changed = true;
                    }
                }
            });
        });
    changed
}

pub fn skin_selector(ui: &mut Ui, current: &mut UiSkin, compact: bool) -> bool {
    let mut changed = false;
    egui::Frame::new()
        .fill(theme::tokens().input_fill)
        .stroke(Stroke::new(1.0_f32, theme::glass_stroke_soft()))
        .corner_radius(if compact { 8 } else { 9 })
        .inner_margin(egui::Margin::same(2))
        .show(ui, |ui| {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for skin in UiSkin::ALL {
                    let selected = *current == skin;
                    let response = ui
                        .add(
                            egui::Button::new(
                                RichText::new(if compact {
                                    skin.short_label()
                                } else {
                                    skin.label()
                                })
                                .size(if compact { 9.5 } else { 10.5 })
                                .color(if selected {
                                    theme::accent_ice()
                                } else {
                                    theme::text_low()
                                }),
                            )
                            .fill(if selected {
                                Color32::from_rgba_unmultiplied(
                                    theme::accent().r(),
                                    theme::accent().g(),
                                    theme::accent().b(),
                                    30,
                                )
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(if selected {
                                Stroke::new(
                                    1.0_f32,
                                    Color32::from_rgba_unmultiplied(
                                        theme::accent().r(),
                                        theme::accent().g(),
                                        theme::accent().b(),
                                        58,
                                    ),
                                )
                            } else {
                                Stroke::NONE
                            })
                            .corner_radius(6)
                            .min_size(vec2(if compact { 46.0 } else { 86.0 }, 25.0)),
                        )
                        .on_hover_text(skin.detail());
                    if response.clicked() && !selected {
                        *current = skin;
                        changed = true;
                    }
                }
            });
        });
    changed
}

pub fn radar(ui: &mut Ui, size: f32, color: Color32, scanning: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let painter = ui.painter();
    let center = rect.center();
    let radius = size * 0.5 - 2.0;
    let frost = theme::active_skin() == UiSkin::FrostGlass;
    let line = Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        if frost { 62 } else { 34 },
    );
    let soft = Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        if frost { 36 } else { 21 },
    );
    for factor in [0.42_f32, 0.70, 1.0] {
        painter.circle_stroke(center, radius * factor, Stroke::new(1.0_f32, line));
    }
    painter.line_segment(
        [
            pos2(center.x - radius, center.y),
            pos2(center.x + radius, center.y),
        ],
        Stroke::new(1.0_f32, soft),
    );
    painter.line_segment(
        [
            pos2(center.x, center.y - radius),
            pos2(center.x, center.y + radius),
        ],
        Stroke::new(1.0_f32, soft),
    );

    let angle = ui.input(|input| input.time as f32 * 0.62);
    if scanning {
        for i in 0..22 {
            let a0 = angle + i as f32 * 0.018;
            let a1 = a0 + 0.022;
            let alpha = (i as f32 / 22.0 * 80.0) as u8;
            painter.line_segment(
                [center, center + vec2(radius * a0.cos(), radius * a0.sin())],
                Stroke::new(
                    1.2_f32,
                    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha),
                ),
            );
            let _ = a1;
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(50));
    }
    painter.circle_filled(center + vec2(-radius * 0.45, radius * 0.18), 2.5, color);
    painter.circle_filled(center + vec2(radius * 0.35, radius * 0.38), 1.8, color);

    let core = Rect::from_center_size(center, vec2(54.0, 54.0));
    painter.rect_filled(
        core,
        17.0,
        Color32::from_rgba_unmultiplied(
            theme::accent().r(),
            theme::accent().g(),
            theme::accent().b(),
            32,
        ),
    );
    painter.rect_stroke(
        core,
        17.0,
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(
                theme::accent_ice().r(),
                theme::accent_ice().g(),
                theme::accent_ice().b(),
                62,
            ),
        ),
        egui::StrokeKind::Inside,
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(center, vec2(24.0, 24.0)),
        Icon::Monitor,
        if frost {
            theme::accent()
        } else {
            Color32::from_rgb(170, 230, 255)
        },
        1.55,
    );
    response
}

pub fn metric_row(ui: &mut Ui, label: &str, value: &str, accent: Option<Color32>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(10.5).color(theme::text_low()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(color) = accent {
                ui.label(RichText::new(value).size(10.5).color(color));
            } else {
                ui.label(RichText::new(value).size(10.5).color(theme::text_mid()));
            }
        });
    });
}

pub fn section_label(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(9.5)
            .strong()
            .color(Color32::from_rgba_unmultiplied(
                theme::accent().r(),
                theme::accent().g(),
                theme::accent().b(),
                205,
            )),
    );
}

pub fn step_badge(ui: &mut Ui, number: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
    ui.painter().rect_filled(rect, 9.0, theme::glass_fill(true));
    ui.painter().rect_stroke(
        rect,
        9.0,
        Stroke::new(1.0_f32, theme::glass_stroke()),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        number,
        FontId::monospace(11.5),
        theme::accent(),
    );
}

pub fn option_row(ui: &mut Ui, title: &str, detail: &str, value: &mut bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(title).size(12.0).color(theme::text_hi()));
            ui.label(RichText::new(detail).size(10.0).color(theme::text_low()));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if toggle(ui, value).changed() {
                changed = true;
            }
        });
    });
    changed
}

pub fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    let mut mesh = egui::Mesh::default();
    let transparent = Color32::TRANSPARENT;
    let line = theme::glass_stroke();
    mesh.colored_vertex(rect.left_top(), transparent);
    mesh.colored_vertex(rect.right_top(), transparent);
    mesh.colored_vertex(rect.left_bottom(), line);
    mesh.colored_vertex(rect.right_bottom(), line);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    ui.painter().add(egui::Shape::mesh(mesh));
}
