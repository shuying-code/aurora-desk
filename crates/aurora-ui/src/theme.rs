//! 客户端界面主题与配色方案（对应 Java 工程中的 `com.aurora.client.controller.gui` 包）。

use std::sync::atomic::{AtomicU8, Ordering}; // 引入模块 std::sync::atomic::
use std::sync::Arc; // 引入模块 std::sync::Arc

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Vec2}; // 引入模块 egui::

use aurora_client_core::repository::settings_repository::{UiMaterial, UiSkin}; // 引入模块 aurora_client_core::repository::setti...

pub const SPACE_BASE: Color32 = Color32::from_rgb(5, 8, 13); // 定义常量 SPACE_BASE
pub const SPACE_DEEP: Color32 = Color32::from_rgb(7, 12, 20); // 定义常量 SPACE_DEEP
pub const SPACE_ELEVATED: Color32 = Color32::from_rgb(11, 17, 27); // 定义常量 SPACE_ELEVATED
pub const SPACE_RAISED: Color32 = Color32::from_rgb(15, 23, 36); // 定义常量 SPACE_RAISED

pub const TEXT_HI: Color32 = Color32::from_rgb(237, 246, 255); // 定义常量 TEXT_HI
pub const TEXT_MID: Color32 = Color32::from_rgb(168, 184, 204); // 定义常量 TEXT_MID
pub const TEXT_LOW: Color32 = Color32::from_rgb(125, 143, 165); // 定义常量 TEXT_LOW
pub const TEXT_DISABLED: Color32 = Color32::from_rgb(88, 106, 127); // 定义常量 TEXT_DISABLED

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 { // 定义常量 fn
    Color32::from_rgba_premultiplied( // 执行语句
        (r as u16 * a as u16 / 255) as u8, // 执行语句
        (g as u16 * a as u16 / 255) as u8, // 执行语句
        (b as u16 * a as u16 / 255) as u8, // 执行语句
        a, // 传入或列举 a
    ) // 结束代码块
} // 结束代码块

pub const SUCCESS: Color32 = Color32::from_rgb(79, 227, 176); // 定义常量 SUCCESS
pub const WARNING: Color32 = Color32::from_rgb(255, 197, 110); // 定义常量 WARNING
pub const DANGER: Color32 = Color32::from_rgb(255, 123, 143); // 定义常量 DANGER

// 文本色与语义色由两套皮肤共享：切换视觉语言绝不能降低状态文案的可读性。
pub const TEXT: Color32 = TEXT_HI; // 定义常量 TEXT
pub const MUTED: Color32 = TEXT_MID; // 定义常量 MUTED
pub const TEAL: Color32 = SUCCESS; // 定义常量 TEAL
pub const WARN: Color32 = WARNING; // 定义常量 WARN
pub const CODE_FONT: f32 = 15.0; // 定义常量 CODE_FONT

// 为已不再从当前导航可达的旧版页面实现保留冻结的 StarMist 别名。
// 新 UI 必须使用下方函数，以跟随当前激活的皮肤。
pub const PANEL: Color32 = SPACE_ELEVATED; // 定义常量 PANEL
pub const CARD: Color32 = SPACE_RAISED; // 定义常量 CARD
pub const CARD_HOVER: Color32 = Color32::from_rgb(23, 34, 50); // 定义常量 CARD_HOVER
pub const BORDER: Color32 = Color32::from_rgb(38, 52, 71); // 定义常量 BORDER
pub const ACCENT: Color32 = Color32::from_rgb(92, 215, 255); // 定义常量 ACCENT
pub const ACCENT_CYAN: Color32 = Color32::from_rgb(92, 215, 255); // 定义常量 ACCENT_CYAN
pub const ACCENT_ICE: Color32 = Color32::from_rgb(168, 240, 255); // 定义常量 ACCENT_ICE
pub const ACCENT_VIOLET: Color32 = Color32::from_rgb(141, 124, 255); // 定义常量 ACCENT_VIOLET
pub const ACCENT_DARK: Color32 = Color32::from_rgb(48, 105, 190); // 定义常量 ACCENT_DARK
pub const GLASS_STROKE: Color32 = rgba(218, 240, 255, 38); // 定义常量 GLASS_STROKE
pub const GLASS_STROKE_SOFT: Color32 = rgba(218, 240, 255, 20); // 定义常量 GLASS_STROKE_SOFT
pub const MODAL_FILL: Color32 = rgba(10, 16, 26, 246); // 定义常量 MODAL_FILL

#[derive(Clone, Copy)] // 派生常用特征实现
pub struct SkinTokens { // 定义结构体 SkinTokens
    pub space_base: Color32, // 字段/参数 space_base
    pub space_deep: Color32, // 字段/参数 space_deep
    pub space_elevated: Color32, // 字段/参数 space_elevated
    pub space_raised: Color32, // 字段/参数 space_raised
    pub text_hi: Color32, // 字段/参数 text_hi
    pub text_mid: Color32, // 字段/参数 text_mid
    pub text_low: Color32, // 字段/参数 text_low
    pub text_disabled: Color32, // 字段/参数 text_disabled
    pub success: Color32, // 字段/参数 success
    pub warning: Color32, // 字段/参数 warning
    pub danger: Color32, // 字段/参数 danger
    pub on_primary: Color32, // 字段/参数 on_primary
    pub panel: Color32, // 字段/参数 panel
    pub card: Color32, // 字段/参数 card
    pub card_hover: Color32, // 字段/参数 card_hover
    pub border: Color32, // 字段/参数 border
    pub glass_fill: Color32, // 字段/参数 glass_fill
    pub glass_fill_strong: Color32, // 字段/参数 glass_fill_strong
    pub glass_fill_hover: Color32, // 字段/参数 glass_fill_hover
    pub glass_stroke: Color32, // 字段/参数 glass_stroke
    pub glass_stroke_soft: Color32, // 字段/参数 glass_stroke_soft
    pub input_fill: Color32, // 字段/参数 input_fill
    pub top_bar_fill: Color32, // 字段/参数 top_bar_fill
    pub modal_fill: Color32, // 字段/参数 modal_fill
    pub accent: Color32, // 字段/参数 accent
    pub accent_ice: Color32, // 字段/参数 accent_ice
    pub accent_violet: Color32, // 字段/参数 accent_violet
    pub accent_blue: Color32, // 字段/参数 accent_blue
    pub accent_teal: Color32, // 字段/参数 accent_teal
    pub accent_dark: Color32, // 字段/参数 accent_dark
    pub radius_sm: u8, // 字段/参数 radius_sm
    pub radius_md: u8, // 字段/参数 radius_md
    pub radius_lg: u8, // 字段/参数 radius_lg
    pub radius_modal: u8, // 字段/参数 radius_modal
    pub highlight_alpha: u8, // 字段/参数 highlight_alpha
    pub shadow_offset: i8, // 字段/参数 shadow_offset
    pub shadow_blur: u8, // 字段/参数 shadow_blur
    pub shadow_alpha: u8, // 字段/参数 shadow_alpha
} // 结束代码块

pub const STAR_MIST_TOKENS: SkinTokens = SkinTokens { // 定义常量 STAR_MIST_TOKENS
    space_base: SPACE_BASE, // 字段/参数 space_base
    space_deep: SPACE_DEEP, // 字段/参数 space_deep
    space_elevated: SPACE_ELEVATED, // 字段/参数 space_elevated
    space_raised: SPACE_RAISED, // 字段/参数 space_raised
    text_hi: TEXT_HI, // 字段/参数 text_hi
    text_mid: TEXT_MID, // 字段/参数 text_mid
    text_low: TEXT_LOW, // 字段/参数 text_low
    text_disabled: TEXT_DISABLED, // 字段/参数 text_disabled
    success: SUCCESS, // 字段/参数 success
    warning: WARNING, // 字段/参数 warning
    danger: DANGER, // 字段/参数 danger
    on_primary: Color32::from_rgb(4, 17, 29), // 字段/参数 on_primary
    panel: SPACE_ELEVATED, // 字段/参数 panel
    card: SPACE_RAISED, // 字段/参数 card
    card_hover: Color32::from_rgb(23, 34, 50), // 字段/参数 card_hover
    border: Color32::from_rgb(38, 52, 71), // 字段/参数 border
    glass_fill: rgba(218, 240, 255, 18), // 字段/参数 glass_fill
    glass_fill_strong: rgba(218, 240, 255, 30), // 字段/参数 glass_fill_strong
    glass_fill_hover: rgba(218, 240, 255, 27), // 字段/参数 glass_fill_hover
    glass_stroke: rgba(218, 240, 255, 38), // 字段/参数 glass_stroke
    glass_stroke_soft: rgba(218, 240, 255, 20), // 字段/参数 glass_stroke_soft
    input_fill: rgba(2, 7, 13, 150), // 字段/参数 input_fill
    top_bar_fill: rgba(8, 14, 23, 132), // 字段/参数 top_bar_fill
    modal_fill: rgba(10, 16, 26, 246), // 字段/参数 modal_fill
    accent: Color32::from_rgb(92, 215, 255), // 字段/参数 accent
    accent_ice: Color32::from_rgb(168, 240, 255), // 字段/参数 accent_ice
    accent_violet: Color32::from_rgb(141, 124, 255), // 字段/参数 accent_violet
    accent_blue: Color32::from_rgb(75, 137, 255), // 字段/参数 accent_blue
    accent_teal: Color32::from_rgb(68, 229, 207), // 字段/参数 accent_teal
    accent_dark: Color32::from_rgb(48, 105, 190), // 字段/参数 accent_dark
    radius_sm: 10, // 字段/参数 radius_sm
    radius_md: 14, // 字段/参数 radius_md
    radius_lg: 19, // 字段/参数 radius_lg
    radius_modal: 24, // 字段/参数 radius_modal
    highlight_alpha: 48, // 字段/参数 highlight_alpha
    shadow_offset: 18, // 字段/参数 shadow_offset
    shadow_blur: 50, // 字段/参数 shadow_blur
    shadow_alpha: 118, // 字段/参数 shadow_alpha
}; // 结束代码块

/// FrostGlass 遵循 ATK Gear 参考风格：银白日光画布、半透明白玻璃、
/// 石墨墨色以及克制的拉丝金属点缀。
pub const FROST_GLASS_TOKENS: SkinTokens = SkinTokens { // 定义常量 FROST_GLASS_TOKENS
    space_base: Color32::from_rgb(235, 238, 242), // 字段/参数 space_base
    space_deep: Color32::from_rgb(244, 246, 249), // 字段/参数 space_deep
    space_elevated: Color32::from_rgb(249, 250, 252), // 字段/参数 space_elevated
    space_raised: Color32::from_rgb(253, 254, 255), // 字段/参数 space_raised
    text_hi: Color32::from_rgb(23, 26, 31), // 字段/参数 text_hi
    text_mid: Color32::from_rgb(75, 81, 90), // 字段/参数 text_mid
    text_low: Color32::from_rgb(112, 119, 129), // 字段/参数 text_low
    text_disabled: Color32::from_rgb(158, 164, 173), // 字段/参数 text_disabled
    success: Color32::from_rgb(31, 143, 98), // 字段/参数 success
    warning: Color32::from_rgb(176, 116, 18), // 字段/参数 warning
    danger: Color32::from_rgb(198, 60, 80), // 字段/参数 danger
    on_primary: Color32::from_rgb(250, 252, 255), // 字段/参数 on_primary
    panel: rgba(255, 255, 255, 238), // 字段/参数 panel
    card: rgba(255, 255, 255, 246), // 字段/参数 card
    card_hover: rgba(255, 255, 255, 252), // 字段/参数 card_hover
    border: rgba(36, 45, 56, 42), // 字段/参数 border
    glass_fill: rgba(255, 255, 255, 182), // 字段/参数 glass_fill
    glass_fill_strong: rgba(255, 255, 255, 208), // 字段/参数 glass_fill_strong
    glass_fill_hover: rgba(255, 255, 255, 226), // 字段/参数 glass_fill_hover
    glass_stroke: rgba(44, 54, 67, 38), // 字段/参数 glass_stroke
    glass_stroke_soft: rgba(44, 54, 67, 22), // 字段/参数 glass_stroke_soft
    input_fill: rgba(255, 255, 255, 216), // 字段/参数 input_fill
    top_bar_fill: rgba(250, 252, 254, 224), // 字段/参数 top_bar_fill
    modal_fill: rgba(249, 250, 252, 246), // 字段/参数 modal_fill
    accent: Color32::from_rgb(44, 100, 178), // 字段/参数 accent
    accent_ice: Color32::from_rgb(34, 74, 132), // 字段/参数 accent_ice
    accent_violet: Color32::from_rgb(104, 118, 136), // 字段/参数 accent_violet
    accent_blue: Color32::from_rgb(32, 36, 43), // 字段/参数 accent_blue
    accent_teal: Color32::from_rgb(70, 78, 90), // 字段/参数 accent_teal
    accent_dark: Color32::from_rgb(42, 83, 144), // 字段/参数 accent_dark
    radius_sm: 10, // 字段/参数 radius_sm
    radius_md: 16, // 字段/参数 radius_md
    radius_lg: 24, // 字段/参数 radius_lg
    radius_modal: 28, // 字段/参数 radius_modal
    highlight_alpha: 150, // 字段/参数 highlight_alpha
    shadow_offset: 9, // 字段/参数 shadow_offset
    shadow_blur: 30, // 字段/参数 shadow_blur
    shadow_alpha: 30, // 字段/参数 shadow_alpha
}; // 结束代码块

static ACTIVE_SKIN: AtomicU8 = AtomicU8::new(1); // 定义静态变量 ACTIVE_SKIN

pub fn active_skin() -> UiSkin { // 定义公开函数 active_skin
    match ACTIVE_SKIN.load(Ordering::Relaxed) { // 模式匹配分支
        1 => UiSkin::FrostGlass, // 匹配分支处理
        _ => UiSkin::StarMist, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

pub fn set_active_skin(skin: UiSkin) { // 定义公开函数 set_active_skin
    ACTIVE_SKIN.store( // 执行语句
        match skin { // 模式匹配分支
            UiSkin::StarMist => 0, // 匹配分支处理
            UiSkin::FrostGlass => 1, // 匹配分支处理
        }, // 结束代码块
        Ordering::Relaxed, // 执行语句
    ); // 执行语句
} // 结束代码块

pub fn tokens() -> &'static SkinTokens { // 定义公开函数 tokens
    match active_skin() { // 模式匹配分支
        UiSkin::StarMist => &STAR_MIST_TOKENS, // 匹配分支处理
        UiSkin::FrostGlass => &FROST_GLASS_TOKENS, // 匹配分支处理
    } // 结束代码块
} // 结束代码块

pub fn space_deep() -> Color32 { // 定义公开函数 space_deep
    tokens().space_deep // 调用 tokens
} // 结束代码块

pub fn text_hi() -> Color32 { // 定义公开函数 text_hi
    tokens().text_hi // 调用 tokens
} // 结束代码块

pub fn text_mid() -> Color32 { // 定义公开函数 text_mid
    tokens().text_mid // 调用 tokens
} // 结束代码块

pub fn text_low() -> Color32 { // 定义公开函数 text_low
    tokens().text_low // 调用 tokens
} // 结束代码块

pub fn text_disabled() -> Color32 { // 定义公开函数 text_disabled
    tokens().text_disabled // 调用 tokens
} // 结束代码块

pub fn success() -> Color32 { // 定义公开函数 success
    tokens().success // 调用 tokens
} // 结束代码块

pub fn warning() -> Color32 { // 定义公开函数 warning
    tokens().warning // 调用 tokens
} // 结束代码块

pub fn danger() -> Color32 { // 定义公开函数 danger
    tokens().danger // 调用 tokens
} // 结束代码块

pub fn on_primary() -> Color32 { // 定义公开函数 on_primary
    tokens().on_primary // 调用 tokens
} // 结束代码块

pub fn panel() -> Color32 { // 定义公开函数 panel
    tokens().panel // 调用 tokens
} // 结束代码块

pub fn card() -> Color32 { // 定义公开函数 card
    tokens().card // 调用 tokens
} // 结束代码块

pub fn card_hover() -> Color32 { // 定义公开函数 card_hover
    tokens().card_hover // 调用 tokens
} // 结束代码块

pub fn border() -> Color32 { // 定义公开函数 border
    tokens().border // 调用 tokens
} // 结束代码块

pub fn glass_fill(strong: bool) -> Color32 { // 定义公开函数 glass_fill
    if strong { // 条件判断
        tokens().glass_fill_strong // 调用 tokens
    } else { // 否则分支
        tokens().glass_fill // 调用 tokens
    } // 结束代码块
} // 结束代码块

pub fn glass_fill_hover() -> Color32 { // 定义公开函数 glass_fill_hover
    tokens().glass_fill_hover // 调用 tokens
} // 结束代码块

pub fn glass_stroke() -> Color32 { // 定义公开函数 glass_stroke
    tokens().glass_stroke // 调用 tokens
} // 结束代码块

pub fn glass_stroke_soft() -> Color32 { // 定义公开函数 glass_stroke_soft
    tokens().glass_stroke_soft // 调用 tokens
} // 结束代码块

pub fn input_fill() -> Color32 { // 定义公开函数 input_fill
    tokens().input_fill // 调用 tokens
} // 结束代码块

pub fn top_bar_fill() -> Color32 { // 定义公开函数 top_bar_fill
    tokens().top_bar_fill // 调用 tokens
} // 结束代码块

pub fn modal_fill() -> Color32 { // 定义公开函数 modal_fill
    tokens().modal_fill // 调用 tokens
} // 结束代码块

pub fn accent() -> Color32 { // 定义公开函数 accent
    tokens().accent // 调用 tokens
} // 结束代码块

pub fn accent_ice() -> Color32 { // 定义公开函数 accent_ice
    tokens().accent_ice // 调用 tokens
} // 结束代码块

pub fn accent_violet() -> Color32 { // 定义公开函数 accent_violet
    tokens().accent_violet // 调用 tokens
} // 结束代码块

pub fn accent_blue() -> Color32 { // 定义公开函数 accent_blue
    tokens().accent_blue // 调用 tokens
} // 结束代码块

pub fn accent_teal() -> Color32 { // 定义公开函数 accent_teal
    tokens().accent_teal // 调用 tokens
} // 结束代码块

pub fn accent_dark() -> Color32 { // 定义公开函数 accent_dark
    tokens().accent_dark // 调用 tokens
} // 结束代码块

pub fn radius_sm() -> u8 { // 定义公开函数 radius_sm
    tokens().radius_sm // 调用 tokens
} // 结束代码块

pub fn radius_md() -> u8 { // 定义公开函数 radius_md
    tokens().radius_md // 调用 tokens
} // 结束代码块

pub fn radius_lg() -> u8 { // 定义公开函数 radius_lg
    tokens().radius_lg // 调用 tokens
} // 结束代码块

pub fn radius_modal() -> u8 { // 定义公开函数 radius_modal
    tokens().radius_modal // 调用 tokens
} // 结束代码块

pub fn apply(ctx: &egui::Context, skin: UiSkin) { // 定义公开函数 apply
    set_active_skin(skin); // 调用 set_active_skin
    install_fonts(ctx); // 调用 install_fonts
    apply_style(ctx); // 调用 apply_style
} // 结束代码块

/// 在热切换皮肤后重新应用 egui 样式。刻意保留字体不变，使切换即时生效
/// 且无需重新上传 CJK 字体数据。
pub fn set_active_skin_and_refresh(ctx: &egui::Context, skin: UiSkin) { // 定义公开函数 set_active_skin_and_refresh
    if active_skin() == skin { // 条件判断
        return; // 返回结果
    } // 结束代码块
    set_active_skin(skin); // 调用 set_active_skin
    apply_style(ctx); // 调用 apply_style
} // 结束代码块

fn apply_style(ctx: &egui::Context) { // 定义函数 apply_style
    let t = tokens(); // 绑定变量 t
    let frost = active_skin() == UiSkin::FrostGlass; // 绑定变量 frost
    ctx.set_theme(if frost { // 执行语句
        egui::ThemePreference::Light // 字段/参数 egui
    } else { // 否则分支
        egui::ThemePreference::Dark // 字段/参数 egui
    }); // 结束代码块
    let mut style = (*ctx.style()).clone(); // 声明可变变量 style
    style.visuals = if frost { // 赋值 style.visuals
        egui::Visuals::light() // 字段/参数 egui
    } else { // 否则分支
        egui::Visuals::dark() // 字段/参数 egui
    }; // 结束代码块
    style.visuals.panel_fill = Color32::TRANSPARENT; // 赋值 style.visuals.panel_fill
    style.visuals.window_fill = t.modal_fill; // 赋值 style.visuals.window_...
    style.visuals.extreme_bg_color = t.space_base; // 赋值 style.visuals.extreme...
    style.visuals.faint_bg_color = // 赋值 style.visuals.faint_b...
        Color32::from_rgba_unmultiplied(t.accent.r(), t.accent.g(), t.accent.b(), 10); // 执行语句
    style.visuals.override_text_color = None; // 赋值 style.visuals.overrid...
    style.visuals.selection.bg_fill = mix_color(t.accent_blue, Color32::BLACK, 0.48); // 赋值 style.visuals.selecti...
    style.visuals.selection.stroke = Stroke::new(1.0_f32, t.accent); // 赋值 style.visuals.selecti...
    style.visuals.hyperlink_color = t.accent; // 赋值 style.visuals.hyperli...
    style.visuals.window_stroke = Stroke::new(1.0_f32, t.glass_stroke); // 赋值 style.visuals.window_...
    style.visuals.window_corner_radius = t.radius_modal.into(); // 赋值 style.visuals.window_...
    style.visuals.menu_corner_radius = t.radius_md.into(); // 赋值 style.visuals.menu_co...
    style.visuals.slider_trailing_fill = true; // 赋值 style.visuals.slider_...
    style.visuals.window_shadow = egui::epaint::Shadow { // 赋值 style.visuals.window_...
        offset: [0, t.shadow_offset as i8], // 字段/参数 offset
        blur: t.shadow_blur as u8, // 字段/参数 blur
        spread: 0, // 字段/参数 spread
        color: Color32::from_black_alpha(if frost { 60 } else { 170 }), // 字段/参数 color
    }; // 结束代码块

    style.visuals.widgets.noninteractive.bg_fill = t.space_elevated; // 赋值 style.visuals.widgets...
    style.visuals.widgets.noninteractive.weak_bg_fill = t.space_elevated; // 赋值 style.visuals.widgets...
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, t.glass_stroke_soft); // 赋值 style.visuals.widgets...
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, t.text_hi); // 赋值 style.visuals.widgets...
    style.visuals.widgets.noninteractive.corner_radius = t.radius_sm.into(); // 赋值 style.visuals.widgets...

    style.visuals.widgets.inactive.bg_fill = t.glass_fill; // 赋值 style.visuals.widgets...
    style.visuals.widgets.inactive.weak_bg_fill = // 赋值 style.visuals.widgets...
        Color32::from_rgba_unmultiplied(t.accent.r(), t.accent.g(), t.accent.b(), 10); // 执行语句
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, t.glass_stroke_soft); // 赋值 style.visuals.widgets...
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, t.text_mid); // 赋值 style.visuals.widgets...
    style.visuals.widgets.inactive.corner_radius = t.radius_sm.into(); // 赋值 style.visuals.widgets...

    style.visuals.widgets.hovered.bg_fill = t.glass_fill_hover; // 赋值 style.visuals.widgets...
    style.visuals.widgets.hovered.weak_bg_fill = t.glass_fill_strong; // 赋值 style.visuals.widgets...
    style.visuals.widgets.hovered.bg_stroke = Stroke::new( // 赋值 style.visuals.widgets...
        1.0_f32, // 执行语句
        Color32::from_rgba_unmultiplied(t.accent_ice.r(), t.accent_ice.g(), t.accent_ice.b(), 54), // 执行语句
    ); // 执行语句
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, t.text_hi); // 赋值 style.visuals.widgets...
    style.visuals.widgets.hovered.corner_radius = t.radius_sm.into(); // 赋值 style.visuals.widgets...

    style.visuals.widgets.active.bg_fill = Color32::from_rgba_unmultiplied( // 赋值 style.visuals.widgets...
        t.accent_blue.r(), // 执行语句
        t.accent_blue.g(), // 执行语句
        t.accent_blue.b(), // 执行语句
        46, // 执行语句
    ); // 执行语句
    style.visuals.widgets.active.weak_bg_fill = style.visuals.widgets.active.bg_fill; // 赋值 style.visuals.widgets...
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, t.accent); // 赋值 style.visuals.widgets...
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, t.text_hi); // 赋值 style.visuals.widgets...
    style.visuals.widgets.active.corner_radius = t.radius_sm.into(); // 赋值 style.visuals.widgets...

    style.visuals.widgets.open.bg_fill = t.space_raised; // 赋值 style.visuals.widgets...
    style.visuals.widgets.open.weak_bg_fill = t.space_raised; // 赋值 style.visuals.widgets...
    style.visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, t.glass_stroke); // 赋值 style.visuals.widgets...
    style.visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, t.text_hi); // 赋值 style.visuals.widgets...
    style.visuals.widgets.open.corner_radius = t.radius_sm.into(); // 赋值 style.visuals.widgets...

    style.spacing.item_spacing = Vec2::new(8.0, 4.0); // 赋值 style.spacing.item_sp...
    style.spacing.button_padding = Vec2::new(14.0, 9.0); // 赋值 style.spacing.button_...
    style.spacing.interact_size = Vec2::new(40.0, 40.0); // 赋值 style.spacing.interac...
    style.spacing.slider_width = 150.0; // 赋值 style.spacing.slider_...
    style.spacing.text_edit_width = 240.0; // 赋值 style.spacing.text_ed...
    style.spacing.scroll.bar_width = 8.0; // 赋值 style.spacing.scroll....
    style.spacing.scroll.floating = true; // 赋值 style.spacing.scroll....

    style.text_styles.insert( // 执行语句
        TextStyle::Heading, // 执行语句
        FontId::new(30.0, FontFamily::Proportional), // 执行语句
    ); // 执行语句
    style // 执行语句
        .text_styles // 调用方法 text_styles
        .insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)); // 插入键值元素
    style.text_styles.insert( // 执行语句
        TextStyle::Button, // 执行语句
        FontId::new(13.5, FontFamily::Proportional), // 执行语句
    ); // 执行语句
    style.text_styles.insert( // 执行语句
        TextStyle::Small, // 执行语句
        FontId::new(11.5, FontFamily::Proportional), // 执行语句
    ); // 执行语句
    style.text_styles.insert( // 执行语句
        TextStyle::Monospace, // 执行语句
        FontId::new(CODE_FONT, FontFamily::Monospace), // 执行语句
    ); // 执行语句
    ctx.set_style(style); // 执行语句
} // 结束代码块

pub fn glass_frame(strong: bool) -> egui::Frame { // 定义公开函数 glass_frame
    let t = tokens(); // 绑定变量 t
    egui::Frame::new() // 字段/参数 egui
        .fill(glass_fill(strong)) // 调用方法 fill
        .stroke(Stroke::new(1.0_f32, t.glass_stroke)) // 调用方法 stroke
        .corner_radius(t.radius_lg) // 调用方法 corner_radius
        .inner_margin(egui::Margin::same(16)) // 调用方法 inner_margin
        .shadow(egui::epaint::Shadow { // 调用方法 shadow
            offset: [0, t.shadow_offset], // 字段/参数 offset
            blur: t.shadow_blur, // 字段/参数 blur
            spread: 0, // 字段/参数 spread
            color: Color32::from_black_alpha(t.shadow_alpha), // 字段/参数 color
        }) // 结束代码块
} // 结束代码块

pub fn inset_frame() -> egui::Frame { // 定义公开函数 inset_frame
    let t = tokens(); // 绑定变量 t
    egui::Frame::new() // 字段/参数 egui
        .fill(t.input_fill) // 调用方法 fill
        .stroke(Stroke::new(1.0_f32, t.glass_stroke_soft)) // 调用方法 stroke
        .corner_radius(t.radius_sm) // 调用方法 corner_radius
        .inner_margin(egui::Margin::symmetric(12, 6)) // 调用方法 inner_margin
} // 结束代码块

pub fn paint_card_highlight(ui: &egui::Ui, rect: egui::Rect) { // 定义公开函数 paint_card_highlight
    let t = tokens(); // 绑定变量 t
    let top = egui::Rect::from_min_max(rect.left_top(), egui::pos2(rect.right(), rect.top() + 1.0)); // 绑定变量 top
    let mut mesh = egui::Mesh::default(); // 声明可变变量 mesh
    let left = Color32::TRANSPARENT; // 绑定变量 left
    let mid = Color32::from_rgba_unmultiplied(255, 255, 255, t.highlight_alpha); // 绑定变量 mid
    mesh.colored_vertex(top.left_top(), left); // 执行语句
    mesh.colored_vertex(top.right_top(), left); // 执行语句
    mesh.colored_vertex(top.right_bottom(), mid); // 执行语句
    mesh.colored_vertex(top.left_bottom(), mid); // 执行语句
    mesh.add_triangle(0, 1, 2); // 执行语句
    mesh.add_triangle(0, 2, 3); // 执行语句
    ui.painter().add(egui::Shape::mesh(mesh)); // 执行语句
} // 结束代码块

/// 极细角标线是 FrostGlass 为卡片添加的唯一额外装饰。
/// 它们绘制在内容区域外侧，绝不拦截输入事件。
pub fn paint_corner_brackets(ui: &egui::Ui, rect: egui::Rect) { // 定义公开函数 paint_corner_brackets
    if active_skin() != UiSkin::FrostGlass { // 条件判断
        return; // 返回结果
    } // 结束代码块
    let accent = tokens().accent; // 绑定变量 accent
    let color = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 54); // 绑定变量 color
    let stroke = Stroke::new(1.0_f32, color); // 绑定变量 stroke
    let inset = 1.5_f32; // 绑定变量 inset
    let len = 10.0_f32; // 绑定变量 len
    let left = rect.left() + inset; // 绑定变量 left
    let right = rect.right() - inset; // 绑定变量 right
    let top = rect.top() + inset; // 绑定变量 top
    let bottom = rect.bottom() - inset; // 绑定变量 bottom
    let painter = ui.painter(); // 绑定变量 painter
    for (corner, dir_x, dir_y) in [ // 遍历循环
        (egui::pos2(left, top), 1.0_f32, 1.0_f32), // 执行语句
        (egui::pos2(right, top), -1.0, 1.0), // 执行语句
        (egui::pos2(left, bottom), 1.0, -1.0), // 执行语句
        (egui::pos2(right, bottom), -1.0, -1.0), // 执行语句
    ] { // 执行语句
        painter.line_segment([corner, corner + egui::vec2(len * dir_x, 0.0)], stroke); // 执行语句
        painter.line_segment([corner, corner + egui::vec2(0.0, len * dir_y)], stroke); // 执行语句
    } // 结束代码块
} // 结束代码块

pub fn paint_gradient_rounded_rect( // 定义公开函数 paint_gradient_rounded_rect
    painter: &egui::Painter, // 字段/参数 painter
    rect: egui::Rect, // 字段/参数 rect
    radius: f32, // 字段/参数 radius
    left: Color32, // 字段/参数 left
    right: Color32, // 字段/参数 right
) { // 执行语句
    let radius = radius.min(rect.height() * 0.5).max(0.0); // 绑定变量 radius
    let mut points = Vec::with_capacity(36); // 声明可变变量 points
    let corners = [ // 绑定变量 corners
        (rect.right() - radius, rect.top() + radius, -90.0_f32), // 执行语句
        (rect.right() - radius, rect.bottom() - radius, 0.0), // 执行语句
        (rect.left() + radius, rect.bottom() - radius, 90.0), // 执行语句
        (rect.left() + radius, rect.top() + radius, 180.0), // 执行语句
    ]; // 执行语句
    for (cx, cy, start) in corners { // 遍历循环
        for i in 0..=8 { // 遍历循环
            let angle = (start + i as f32 * 11.25).to_radians(); // 绑定变量 angle
            points.push(egui::pos2( // 执行语句
                cx + radius * angle.cos(), // 执行语句
                cy + radius * angle.sin(), // 执行语句
            )); // 执行语句
        } // 结束代码块
    } // 结束代码块
    let center = rect.center(); // 绑定变量 center
    let center_color = mix_color(left, right, 0.5); // 绑定变量 center_color
    let mut mesh = egui::Mesh::default(); // 声明可变变量 mesh
    mesh.colored_vertex(center, center_color); // 执行语句
    for point in &points { // 遍历循环
        let t = ((point.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0); // 绑定变量 t
        mesh.colored_vertex(*point, mix_color(left, right, t)); // 执行语句
    } // 结束代码块
    for i in 0..points.len() { // 遍历循环
        let next = (i + 1) % points.len(); // 绑定变量 next
        mesh.add_triangle(0, i as u32 + 1, next as u32 + 1); // 执行语句
    } // 结束代码块
    painter.add(egui::Shape::mesh(mesh)); // 执行语句
} // 结束代码块

pub fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 { // 定义公开函数 mix_color
    let t = t.clamp(0.0, 1.0); // 绑定变量 t
    Color32::from_rgba_unmultiplied( // 执行语句
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t).round() as u8, // 执行语句
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t).round() as u8, // 执行语句
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t).round() as u8, // 执行语句
        (a.a() as f32 + (b.a() as f32 - a.a() as f32) * t).round() as u8, // 执行语句
    ) // 结束代码块
} // 结束代码块

#[cfg(target_os = "windows")] // 条件编译属性
pub fn apply_window_material( // 定义公开函数 apply_window_material
    cc: &eframe::CreationContext<'_>, // 字段/参数 cc
    material: UiMaterial, // 字段/参数 material
    skin: UiSkin, // 字段/参数 skin
) -> Option<isize> { // 执行语句
    use raw_window_handle::{HasWindowHandle, RawWindowHandle}; // 引入模块 raw_window_handle::

    let handle = cc.window_handle().ok()?; // 绑定变量 handle
    let RawWindowHandle::Win32(raw) = handle.as_raw() else { // 绑定变量 RawWindowHandle
        return None; // 返回结果
    }; // 结束代码块
    let hwnd = raw.hwnd.get(); // 绑定变量 hwnd
    set_window_material(hwnd, material, skin); // 调用 set_window_material
    Some(hwnd) // 构造有值选项
} // 结束代码块

#[cfg(not(target_os = "windows"))] // 条件编译属性
pub fn apply_window_material( // 定义公开函数 apply_window_material
    _cc: &eframe::CreationContext<'_>, // 字段/参数 _cc
    _material: UiMaterial, // 字段/参数 _material
    _skin: UiSkin, // 字段/参数 _skin
) -> Option<isize> { // 执行语句
    None // 空选项值
} // 结束代码块

#[cfg(target_os = "windows")] // 条件编译属性
pub fn set_window_material(hwnd: isize, material: UiMaterial, skin: UiSkin) { // 定义公开函数 set_window_material
    use windows_sys::Win32::Foundation::HWND; // 引入模块 windows_sys::Win32::Foundation::HWND
    use windows_sys::Win32::Graphics::Dwm::{ // 引入模块 windows_sys::Win32::Graphics::Dwm::
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_NONE, // 构造或分支 DwmExtendFrameIntoClientArea
        DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, // 构造或分支 DWMSBT_TRANSIENTWINDOW
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, // 构造或分支 DWMWA_WINDOW_CORNER_PREFERENCE
    }; // 结束代码块
    use windows_sys::Win32::UI::Controls::MARGINS; // 引入模块 windows_sys::Win32::UI::Controls::MAR...

    let hwnd = hwnd as HWND; // 绑定变量 hwnd
    unsafe { // 不安全代码块
        let dark: i32 = if skin == UiSkin::FrostGlass { 0 } else { 1 }; // 绑定变量 dark
        let _ = DwmSetWindowAttribute( // 绑定变量 _
            hwnd, // 传入或列举 hwnd
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32, // 执行语句
            &dark as *const _ as _, // 执行语句
            std::mem::size_of::<i32>() as u32, // 字段/参数 std
        ); // 执行语句
        let corner: i32 = DWMWCP_ROUND; // 绑定变量 corner
        let _ = DwmSetWindowAttribute( // 绑定变量 _
            hwnd, // 传入或列举 hwnd
            DWMWA_WINDOW_CORNER_PREFERENCE as u32, // 执行语句
            &corner as *const _ as _, // 执行语句
            std::mem::size_of::<i32>() as u32, // 字段/参数 std
        ); // 执行语句

        let acrylic = skin == UiSkin::FrostGlass && material != UiMaterial::Solid; // 绑定变量 acrylic
        let backdrop: i32 = if acrylic { // 绑定变量 backdrop
            DWMSBT_TRANSIENTWINDOW // 执行语句
        } else if material == UiMaterial::Mica { // 否则若满足条件
            DWMSBT_MAINWINDOW // 执行语句
        } else { // 否则分支
            DWMSBT_NONE // 执行语句
        }; // 结束代码块
        let _ = DwmSetWindowAttribute( // 绑定变量 _
            hwnd, // 传入或列举 hwnd
            DWMWA_SYSTEMBACKDROP_TYPE as u32, // 执行语句
            &backdrop as *const _ as _, // 执行语句
            std::mem::size_of::<i32>() as u32, // 字段/参数 std
        ); // 执行语句

        let margins = if acrylic || material == UiMaterial::Mica { // 绑定变量 margins
            MARGINS { // 构造或分支 MARGINS
                cxLeftWidth: -1, // 执行语句
                cxRightWidth: -1, // 执行语句
                cyTopHeight: -1, // 执行语句
                cyBottomHeight: -1, // 执行语句
            } // 结束代码块
        } else { // 否则分支
            MARGINS { // 构造或分支 MARGINS
                cxLeftWidth: 0, // 执行语句
                cxRightWidth: 0, // 执行语句
                cyTopHeight: 0, // 执行语句
                cyBottomHeight: 0, // 执行语句
            } // 结束代码块
        }; // 结束代码块
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins); // 绑定变量 _
    } // 结束代码块
} // 结束代码块

#[cfg(not(target_os = "windows"))] // 条件编译属性
pub fn set_window_material(_hwnd: isize, _material: UiMaterial, _skin: UiSkin) {} // 定义公开函数 set_window_material

fn install_fonts(ctx: &egui::Context) { // 定义函数 install_fonts
    let mut fonts = FontDefinitions::default(); // 声明可变变量 fonts
    let mut proportional = Vec::new(); // 声明可变变量 proportional
    let mut monospace = Vec::new(); // 声明可变变量 monospace
    for (key, candidates) in [ // 遍历循环
        ("ui", ui_font_candidates()), // 执行语句
        ("cjk", cjk_font_candidates()), // 执行语句
        ("mono", mono_font_candidates()), // 执行语句
    ] { // 执行语句
        for path in candidates { // 遍历循环
            let Ok(bytes) = std::fs::read(&path) else { // 绑定变量 Ok
                continue; // 跳过本轮继续循环
            }; // 结束代码块
            fonts // 执行语句
                .font_data // 调用方法 font_data
                .insert(key.to_string(), Arc::new(FontData::from_owned(bytes))); // 插入键值元素
            match key { // 模式匹配分支
                "mono" => monospace.push(key.to_string()), // 匹配分支处理
                _ => proportional.push(key.to_string()), // 匹配分支处理
            } // 结束代码块
            break; // 跳出循环
        } // 结束代码块
    } // 结束代码块
    if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) { // 模式匹配条件分支
        for key in proportional.iter().rev() { // 遍历循环
            family.insert(0, key.clone()); // 执行语句
        } // 结束代码块
    } // 结束代码块
    if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) { // 模式匹配条件分支
        for key in monospace.iter().rev() { // 遍历循环
            family.insert(0, key.clone()); // 执行语句
        } // 结束代码块
        for key in proportional.iter().filter(|key| key.as_str() == "cjk") { // 遍历循环
            family.push(key.clone()); // 执行语句
        } // 结束代码块
    } // 结束代码块
    ctx.set_fonts(fonts); // 执行语句
} // 结束代码块

fn ui_font_candidates() -> Vec<String> { // 定义函数 ui_font_candidates
    if cfg!(target_os = "windows") { // 条件判断
        vec![ // 执行语句
            r"C:\Windows\Fonts\SegUIVar.ttf".into(), // 执行语句
            r"C:\Windows\Fonts\segoeui.ttf".into(), // 执行语句
        ] // 结束代码块
    } else if cfg!(target_os = "macos") { // 否则若满足条件
        vec![ // 执行语句
            "/System/Library/Fonts/SFNS.ttf".into(), // 执行语句
            "/System/Library/Fonts/Helvetica.ttc".into(), // 执行语句
        ] // 结束代码块
    } else { // 否则分支
        vec![ // 执行语句
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf".into(), // 执行语句
            "/usr/share/fonts/TTF/DejaVuSans.ttf".into(), // 执行语句
        ] // 结束代码块
    } // 结束代码块
} // 结束代码块

fn cjk_font_candidates() -> Vec<String> { // 定义函数 cjk_font_candidates
    if cfg!(target_os = "windows") { // 条件判断
        vec![ // 执行语句
            r"C:\Windows\Fonts\msyh.ttc".into(), // 执行语句
            r"C:\Windows\Fonts\simhei.ttf".into(), // 执行语句
            r"C:\Windows\Fonts\simsun.ttc".into(), // 执行语句
        ] // 结束代码块
    } else if cfg!(target_os = "macos") { // 否则若满足条件
        vec![ // 执行语句
            "/System/Library/Fonts/PingFang.ttc".into(), // 执行语句
            "/System/Library/Fonts/STHeiti Light.ttc".into(), // 执行语句
        ] // 结束代码块
    } else { // 否则分支
        vec![ // 执行语句
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc".into(), // 执行语句
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc".into(), // 执行语句
            "/usr/share/fonts/opentype/noto/NotoSansSC-Regular.otf".into(), // 执行语句
        ] // 结束代码块
    } // 结束代码块
} // 结束代码块

fn mono_font_candidates() -> Vec<String> { // 定义函数 mono_font_candidates
    if cfg!(target_os = "windows") { // 条件判断
        vec![ // 执行语句
            r"C:\Windows\Fonts\CascadiaCode.ttf".into(), // 执行语句
            r"C:\Windows\Fonts\consola.ttf".into(), // 执行语句
            r"C:\Windows\Fonts\lucon.ttf".into(), // 执行语句
        ] // 结束代码块
    } else if cfg!(target_os = "macos") { // 否则若满足条件
        vec!["/System/Library/Fonts/SFNSMono.ttf".into()] // 执行语句
    } else { // 否则分支
        vec![ // 执行语句
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf".into(), // 执行语句
            "/usr/share/fonts/TTF/DejaVuSansMono.ttf".into(), // 执行语句
        ] // 结束代码块
    } // 结束代码块
} // 结束代码块
