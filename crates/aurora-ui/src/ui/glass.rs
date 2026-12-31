//! GUI 基础组件（glass.rs）（对应 Java 工程中的 `com.aurora.client.controller.gui.ui` 包）。

use egui::{InnerResponse, Ui}; // 引入模块 egui::

use crate::theme; // 引入模块 crate::theme

pub fn panel<R>( // 定义公开函数 panel
    ui: &mut Ui, // 字段/参数 ui
    strong: bool, // 字段/参数 strong
    add_contents: impl FnOnce(&mut Ui) -> R, // 字段/参数 add_contents
) -> InnerResponse<R> { // 执行语句
    let response = theme::glass_frame(strong).show(ui, add_contents); // 绑定变量 response
    theme::paint_card_highlight(ui, response.response.rect); // 字段/参数 theme
    theme::paint_corner_brackets(ui, response.response.rect); // 字段/参数 theme
    response // 执行语句
} // 结束代码块

pub fn inset<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> { // 定义公开函数 inset
    theme::inset_frame().show(ui, add_contents) // 字段/参数 theme
} // 结束代码块
