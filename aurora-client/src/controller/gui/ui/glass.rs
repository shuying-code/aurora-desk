//! GUI 基础组件（glass.rs）（对应 Java 工程中的 `com.aurora.client.controller.gui.ui` 包）。

use egui::{InnerResponse, Ui};

use crate::controller::gui::theme;

pub fn panel<R>(
    ui: &mut Ui,
    strong: bool,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<R> {
    let response = theme::glass_frame(strong).show(ui, add_contents);
    theme::paint_card_highlight(ui, response.response.rect);
    theme::paint_corner_brackets(ui, response.response.rect);
    response
}

pub fn inset<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    theme::inset_frame().show(ui, add_contents)
}
