use std::sync::Arc;

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};

pub const BG: Color32 = Color32::from_rgb(9, 12, 18);
pub const PANEL: Color32 = Color32::from_rgb(15, 20, 29);
pub const CARD: Color32 = Color32::from_rgb(18, 24, 35);
pub const CARD_HOVER: Color32 = Color32::from_rgb(24, 32, 46);
pub const BORDER: Color32 = Color32::from_rgb(35, 46, 64);
pub const TEXT: Color32 = Color32::from_rgb(229, 235, 246);
pub const MUTED: Color32 = Color32::from_rgb(137, 149, 170);
pub const ACCENT: Color32 = Color32::from_rgb(86, 138, 255);
pub const ACCENT_DARK: Color32 = Color32::from_rgb(53, 96, 200);
pub const TEAL: Color32 = Color32::from_rgb(52, 211, 176);
pub const WARN: Color32 = Color32::from_rgb(245, 178, 82);
pub const DANGER: Color32 = Color32::from_rgb(240, 92, 104);
pub const CODE_FONT: f32 = 15.0;

pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = BG;
    style.visuals.window_fill = PANEL;
    style.visuals.extreme_bg_color = Color32::from_rgb(11, 15, 23);
    style.visuals.faint_bg_color = CARD;
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.selection.bg_fill = Color32::from_rgb(45, 76, 150);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    style.visuals.hyperlink_color = ACCENT;
    style.visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    style.visuals.widgets.noninteractive.bg_fill = CARD;
    style.visuals.widgets.noninteractive.weak_bg_fill = CARD;
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    style.visuals.widgets.inactive.bg_fill = CARD;
    style.visuals.widgets.inactive.weak_bg_fill = CARD;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    style.visuals.widgets.hovered.bg_fill = CARD_HOVER;
    style.visuals.widgets.hovered.weak_bg_fill = CARD_HOVER;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT_DARK);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    style.visuals.widgets.active.bg_fill = Color32::from_rgb(35, 52, 82);
    style.visuals.widgets.active.weak_bg_fill = Color32::from_rgb(35, 52, 82);
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    style.visuals.widgets.open.bg_fill = CARD_HOVER;
    style.visuals.widgets.open.weak_bg_fill = CARD_HOVER;
    style.visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, BORDER);
    style.visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, TEXT);
    style.visuals.window_corner_radius = 14.into();
    style.visuals.menu_corner_radius = 10.into();

    style.spacing.item_spacing = egui::vec2(10.0, 10.0);
    style.spacing.button_padding = egui::vec2(14.0, 9.0);
    style.spacing.interact_size = egui::vec2(40.0, 36.0);
    style.spacing.slider_width = 180.0;
    style.spacing.text_edit_width = 240.0;
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.floating = true;

    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(24.0, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(14.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(12.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(CODE_FONT, FontFamily::Monospace),
    );
    ctx.set_style(style);
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut proportional = Vec::new();
    let mut monospace = Vec::new();
    for (key, candidates) in [
        ("ui", ui_font_candidates()),
        ("cjk", cjk_font_candidates()),
        ("mono", mono_font_candidates()),
    ] {
        for path in candidates {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            fonts
                .font_data
                .insert(key.to_string(), Arc::new(FontData::from_owned(bytes)));
            match key {
                "mono" => monospace.push(key.to_string()),
                _ => proportional.push(key.to_string()),
            }
            break;
        }
    }
    if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
        for key in proportional.iter().rev() {
            family.insert(0, key.clone());
        }
    }
    if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
        for key in monospace.iter().rev() {
            family.insert(0, key.clone());
        }
        for key in proportional.iter().filter(|key| key.as_str() == "cjk") {
            family.push(key.clone());
        }
    }
    ctx.set_fonts(fonts);
}

fn ui_font_candidates() -> Vec<String> {
    if cfg!(target_os = "windows") {
        vec![
            r"C:\Windows\Fonts\segoeui.ttf".into(),
            r"C:\Windows\Fonts\SegoeUI.ttf".into(),
        ]
    } else if cfg!(target_os = "macos") {
        vec![
            "/System/Library/Fonts/SFNS.ttf".into(),
            "/System/Library/Fonts/Helvetica.ttc".into(),
        ]
    } else {
        vec![
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf".into(),
            "/usr/share/fonts/TTF/DejaVuSans.ttf".into(),
        ]
    }
}

fn cjk_font_candidates() -> Vec<String> {
    if cfg!(target_os = "windows") {
        vec![
            r"C:\Windows\Fonts\msyh.ttc".into(),
            r"C:\Windows\Fonts\simhei.ttf".into(),
            r"C:\Windows\Fonts\simsun.ttc".into(),
        ]
    } else if cfg!(target_os = "macos") {
        vec![
            "/System/Library/Fonts/PingFang.ttc".into(),
            "/System/Library/Fonts/STHeiti Light.ttc".into(),
        ]
    } else {
        vec![
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc".into(),
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc".into(),
            "/usr/share/fonts/opentype/noto/NotoSansSC-Regular.otf".into(),
        ]
    }
}

fn mono_font_candidates() -> Vec<String> {
    if cfg!(target_os = "windows") {
        vec![
            r"C:\Windows\Fonts\consola.ttf".into(),
            r"C:\Windows\Fonts\lucon.ttf".into(),
        ]
    } else if cfg!(target_os = "macos") {
        vec!["/System/Library/Fonts/SFNSMono.ttf".into()]
    } else {
        vec![
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf".into(),
            "/usr/share/fonts/TTF/DejaVuSansMono.ttf".into(),
        ]
    }
}
