use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Vec2};

use crate::settings::{UiMaterial, UiSkin};

pub const SPACE_BASE: Color32 = Color32::from_rgb(5, 8, 13);
pub const SPACE_DEEP: Color32 = Color32::from_rgb(7, 12, 20);
pub const SPACE_ELEVATED: Color32 = Color32::from_rgb(11, 17, 27);
pub const SPACE_RAISED: Color32 = Color32::from_rgb(15, 23, 36);

pub const TEXT_HI: Color32 = Color32::from_rgb(237, 246, 255);
pub const TEXT_MID: Color32 = Color32::from_rgb(168, 184, 204);
pub const TEXT_LOW: Color32 = Color32::from_rgb(125, 143, 165);
pub const TEXT_DISABLED: Color32 = Color32::from_rgb(88, 106, 127);

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(
        (r as u16 * a as u16 / 255) as u8,
        (g as u16 * a as u16 / 255) as u8,
        (b as u16 * a as u16 / 255) as u8,
        a,
    )
}

pub const SUCCESS: Color32 = Color32::from_rgb(79, 227, 176);
pub const WARNING: Color32 = Color32::from_rgb(255, 197, 110);
pub const DANGER: Color32 = Color32::from_rgb(255, 123, 143);

// Text and semantic colors are shared by both skins: a visual language change
// must never lower the readability of status copy.
pub const TEXT: Color32 = TEXT_HI;
pub const MUTED: Color32 = TEXT_MID;
pub const TEAL: Color32 = SUCCESS;
pub const WARN: Color32 = WARNING;
pub const CODE_FONT: f32 = 15.0;

// Frozen StarMist aliases kept for legacy page implementations that are no
// longer reachable from the current navigation. New UI must use the functions
// below so it follows the active skin.
pub const PANEL: Color32 = SPACE_ELEVATED;
pub const CARD: Color32 = SPACE_RAISED;
pub const CARD_HOVER: Color32 = Color32::from_rgb(23, 34, 50);
pub const BORDER: Color32 = Color32::from_rgb(38, 52, 71);
pub const ACCENT: Color32 = Color32::from_rgb(92, 215, 255);
pub const ACCENT_CYAN: Color32 = Color32::from_rgb(92, 215, 255);
pub const ACCENT_ICE: Color32 = Color32::from_rgb(168, 240, 255);
pub const ACCENT_VIOLET: Color32 = Color32::from_rgb(141, 124, 255);
pub const ACCENT_DARK: Color32 = Color32::from_rgb(48, 105, 190);
pub const GLASS_STROKE: Color32 = rgba(218, 240, 255, 38);
pub const GLASS_STROKE_SOFT: Color32 = rgba(218, 240, 255, 20);
pub const MODAL_FILL: Color32 = rgba(10, 16, 26, 246);

#[derive(Clone, Copy)]
pub struct SkinTokens {
    pub space_base: Color32,
    pub space_deep: Color32,
    pub space_elevated: Color32,
    pub space_raised: Color32,
    pub text_hi: Color32,
    pub text_mid: Color32,
    pub text_low: Color32,
    pub text_disabled: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub on_primary: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub border: Color32,
    pub glass_fill: Color32,
    pub glass_fill_strong: Color32,
    pub glass_fill_hover: Color32,
    pub glass_stroke: Color32,
    pub glass_stroke_soft: Color32,
    pub input_fill: Color32,
    pub top_bar_fill: Color32,
    pub modal_fill: Color32,
    pub accent: Color32,
    pub accent_ice: Color32,
    pub accent_violet: Color32,
    pub accent_blue: Color32,
    pub accent_teal: Color32,
    pub accent_dark: Color32,
    pub radius_sm: u8,
    pub radius_md: u8,
    pub radius_lg: u8,
    pub radius_modal: u8,
    pub highlight_alpha: u8,
    pub shadow_offset: i8,
    pub shadow_blur: u8,
    pub shadow_alpha: u8,
}

pub const STAR_MIST_TOKENS: SkinTokens = SkinTokens {
    space_base: SPACE_BASE,
    space_deep: SPACE_DEEP,
    space_elevated: SPACE_ELEVATED,
    space_raised: SPACE_RAISED,
    text_hi: TEXT_HI,
    text_mid: TEXT_MID,
    text_low: TEXT_LOW,
    text_disabled: TEXT_DISABLED,
    success: SUCCESS,
    warning: WARNING,
    danger: DANGER,
    on_primary: Color32::from_rgb(4, 17, 29),
    panel: SPACE_ELEVATED,
    card: SPACE_RAISED,
    card_hover: Color32::from_rgb(23, 34, 50),
    border: Color32::from_rgb(38, 52, 71),
    glass_fill: rgba(218, 240, 255, 18),
    glass_fill_strong: rgba(218, 240, 255, 30),
    glass_fill_hover: rgba(218, 240, 255, 27),
    glass_stroke: rgba(218, 240, 255, 38),
    glass_stroke_soft: rgba(218, 240, 255, 20),
    input_fill: rgba(2, 7, 13, 150),
    top_bar_fill: rgba(8, 14, 23, 132),
    modal_fill: rgba(10, 16, 26, 246),
    accent: Color32::from_rgb(92, 215, 255),
    accent_ice: Color32::from_rgb(168, 240, 255),
    accent_violet: Color32::from_rgb(141, 124, 255),
    accent_blue: Color32::from_rgb(75, 137, 255),
    accent_teal: Color32::from_rgb(68, 229, 207),
    accent_dark: Color32::from_rgb(48, 105, 190),
    radius_sm: 10,
    radius_md: 14,
    radius_lg: 19,
    radius_modal: 24,
    highlight_alpha: 48,
    shadow_offset: 18,
    shadow_blur: 50,
    shadow_alpha: 118,
};

/// FrostGlass follows the ATK Gear reference: a silver-white daylight canvas,
/// translucent white glass, graphite ink and quiet brushed-metal accents.
pub const FROST_GLASS_TOKENS: SkinTokens = SkinTokens {
    space_base: Color32::from_rgb(235, 238, 242),
    space_deep: Color32::from_rgb(244, 246, 249),
    space_elevated: Color32::from_rgb(249, 250, 252),
    space_raised: Color32::from_rgb(253, 254, 255),
    text_hi: Color32::from_rgb(23, 26, 31),
    text_mid: Color32::from_rgb(75, 81, 90),
    text_low: Color32::from_rgb(112, 119, 129),
    text_disabled: Color32::from_rgb(158, 164, 173),
    success: Color32::from_rgb(31, 143, 98),
    warning: Color32::from_rgb(176, 116, 18),
    danger: Color32::from_rgb(198, 60, 80),
    on_primary: Color32::from_rgb(250, 252, 255),
    panel: rgba(255, 255, 255, 238),
    card: rgba(255, 255, 255, 246),
    card_hover: rgba(255, 255, 255, 252),
    border: rgba(36, 45, 56, 42),
    glass_fill: rgba(255, 255, 255, 182),
    glass_fill_strong: rgba(255, 255, 255, 208),
    glass_fill_hover: rgba(255, 255, 255, 226),
    glass_stroke: rgba(44, 54, 67, 38),
    glass_stroke_soft: rgba(44, 54, 67, 22),
    input_fill: rgba(255, 255, 255, 216),
    top_bar_fill: rgba(250, 252, 254, 224),
    modal_fill: rgba(249, 250, 252, 246),
    accent: Color32::from_rgb(44, 100, 178),
    accent_ice: Color32::from_rgb(34, 74, 132),
    accent_violet: Color32::from_rgb(104, 118, 136),
    accent_blue: Color32::from_rgb(32, 36, 43),
    accent_teal: Color32::from_rgb(70, 78, 90),
    accent_dark: Color32::from_rgb(42, 83, 144),
    radius_sm: 10,
    radius_md: 16,
    radius_lg: 24,
    radius_modal: 28,
    highlight_alpha: 150,
    shadow_offset: 9,
    shadow_blur: 30,
    shadow_alpha: 30,
};

static ACTIVE_SKIN: AtomicU8 = AtomicU8::new(0);

pub fn active_skin() -> UiSkin {
    match ACTIVE_SKIN.load(Ordering::Relaxed) {
        1 => UiSkin::FrostGlass,
        _ => UiSkin::StarMist,
    }
}

pub fn set_active_skin(skin: UiSkin) {
    ACTIVE_SKIN.store(
        match skin {
            UiSkin::StarMist => 0,
            UiSkin::FrostGlass => 1,
        },
        Ordering::Relaxed,
    );
}

pub fn tokens() -> &'static SkinTokens {
    match active_skin() {
        UiSkin::StarMist => &STAR_MIST_TOKENS,
        UiSkin::FrostGlass => &FROST_GLASS_TOKENS,
    }
}

pub fn space_deep() -> Color32 {
    tokens().space_deep
}

pub fn text_hi() -> Color32 {
    tokens().text_hi
}

pub fn text_mid() -> Color32 {
    tokens().text_mid
}

pub fn text_low() -> Color32 {
    tokens().text_low
}

pub fn text_disabled() -> Color32 {
    tokens().text_disabled
}

pub fn success() -> Color32 {
    tokens().success
}

pub fn warning() -> Color32 {
    tokens().warning
}

pub fn danger() -> Color32 {
    tokens().danger
}

pub fn on_primary() -> Color32 {
    tokens().on_primary
}

pub fn panel() -> Color32 {
    tokens().panel
}

pub fn card() -> Color32 {
    tokens().card
}

pub fn card_hover() -> Color32 {
    tokens().card_hover
}

pub fn border() -> Color32 {
    tokens().border
}

pub fn glass_fill(strong: bool) -> Color32 {
    if strong {
        tokens().glass_fill_strong
    } else {
        tokens().glass_fill
    }
}

pub fn glass_fill_hover() -> Color32 {
    tokens().glass_fill_hover
}

pub fn glass_stroke() -> Color32 {
    tokens().glass_stroke
}

pub fn glass_stroke_soft() -> Color32 {
    tokens().glass_stroke_soft
}

pub fn input_fill() -> Color32 {
    tokens().input_fill
}

pub fn top_bar_fill() -> Color32 {
    tokens().top_bar_fill
}

pub fn modal_fill() -> Color32 {
    tokens().modal_fill
}

pub fn accent() -> Color32 {
    tokens().accent
}

pub fn accent_ice() -> Color32 {
    tokens().accent_ice
}

pub fn accent_violet() -> Color32 {
    tokens().accent_violet
}

pub fn accent_blue() -> Color32 {
    tokens().accent_blue
}

pub fn accent_teal() -> Color32 {
    tokens().accent_teal
}

pub fn accent_dark() -> Color32 {
    tokens().accent_dark
}

pub fn radius_sm() -> u8 {
    tokens().radius_sm
}

pub fn radius_md() -> u8 {
    tokens().radius_md
}

pub fn radius_lg() -> u8 {
    tokens().radius_lg
}

pub fn radius_modal() -> u8 {
    tokens().radius_modal
}

pub fn apply(ctx: &egui::Context, skin: UiSkin) {
    set_active_skin(skin);
    install_fonts(ctx);
    apply_style(ctx);
}

/// Re-applies the egui style after a hot skin switch. Fonts are intentionally
/// left untouched so switching feels instant and does not re-upload CJK data.
pub fn set_active_skin_and_refresh(ctx: &egui::Context, skin: UiSkin) {
    if active_skin() == skin {
        return;
    }
    set_active_skin(skin);
    apply_style(ctx);
}

fn apply_style(ctx: &egui::Context) {
    let t = tokens();
    let frost = active_skin() == UiSkin::FrostGlass;
    ctx.set_theme(if frost {
        egui::ThemePreference::Light
    } else {
        egui::ThemePreference::Dark
    });
    let mut style = (*ctx.style()).clone();
    style.visuals = if frost {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    style.visuals.panel_fill = Color32::TRANSPARENT;
    style.visuals.window_fill = t.modal_fill;
    style.visuals.extreme_bg_color = t.space_base;
    style.visuals.faint_bg_color =
        Color32::from_rgba_unmultiplied(t.accent.r(), t.accent.g(), t.accent.b(), 10);
    style.visuals.override_text_color = None;
    style.visuals.selection.bg_fill = mix_color(t.accent_blue, Color32::BLACK, 0.48);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, t.accent);
    style.visuals.hyperlink_color = t.accent;
    style.visuals.window_stroke = Stroke::new(1.0_f32, t.glass_stroke);
    style.visuals.window_corner_radius = t.radius_modal.into();
    style.visuals.menu_corner_radius = t.radius_md.into();
    style.visuals.slider_trailing_fill = true;
    style.visuals.window_shadow = egui::epaint::Shadow {
        offset: [0, t.shadow_offset as i8],
        blur: t.shadow_blur as u8,
        spread: 0,
        color: Color32::from_black_alpha(if frost { 60 } else { 170 }),
    };

    style.visuals.widgets.noninteractive.bg_fill = t.space_elevated;
    style.visuals.widgets.noninteractive.weak_bg_fill = t.space_elevated;
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, t.glass_stroke_soft);
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, t.text_hi);
    style.visuals.widgets.noninteractive.corner_radius = t.radius_sm.into();

    style.visuals.widgets.inactive.bg_fill = t.glass_fill;
    style.visuals.widgets.inactive.weak_bg_fill =
        Color32::from_rgba_unmultiplied(t.accent.r(), t.accent.g(), t.accent.b(), 10);
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, t.glass_stroke_soft);
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, t.text_mid);
    style.visuals.widgets.inactive.corner_radius = t.radius_sm.into();

    style.visuals.widgets.hovered.bg_fill = t.glass_fill_hover;
    style.visuals.widgets.hovered.weak_bg_fill = t.glass_fill_strong;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(
        1.0_f32,
        Color32::from_rgba_unmultiplied(t.accent_ice.r(), t.accent_ice.g(), t.accent_ice.b(), 54),
    );
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, t.text_hi);
    style.visuals.widgets.hovered.corner_radius = t.radius_sm.into();

    style.visuals.widgets.active.bg_fill = Color32::from_rgba_unmultiplied(
        t.accent_blue.r(),
        t.accent_blue.g(),
        t.accent_blue.b(),
        46,
    );
    style.visuals.widgets.active.weak_bg_fill = style.visuals.widgets.active.bg_fill;
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, t.accent);
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, t.text_hi);
    style.visuals.widgets.active.corner_radius = t.radius_sm.into();

    style.visuals.widgets.open.bg_fill = t.space_raised;
    style.visuals.widgets.open.weak_bg_fill = t.space_raised;
    style.visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, t.glass_stroke);
    style.visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, t.text_hi);
    style.visuals.widgets.open.corner_radius = t.radius_sm.into();

    style.spacing.item_spacing = Vec2::new(8.0, 4.0);
    style.spacing.button_padding = Vec2::new(14.0, 9.0);
    style.spacing.interact_size = Vec2::new(40.0, 40.0);
    style.spacing.slider_width = 150.0;
    style.spacing.text_edit_width = 240.0;
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.floating = true;

    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(30.0, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(13.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(11.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(CODE_FONT, FontFamily::Monospace),
    );
    ctx.set_style(style);
}

pub fn glass_frame(strong: bool) -> egui::Frame {
    let t = tokens();
    egui::Frame::new()
        .fill(glass_fill(strong))
        .stroke(Stroke::new(1.0_f32, t.glass_stroke))
        .corner_radius(t.radius_lg)
        .inner_margin(egui::Margin::same(16))
        .shadow(egui::epaint::Shadow {
            offset: [0, t.shadow_offset],
            blur: t.shadow_blur,
            spread: 0,
            color: Color32::from_black_alpha(t.shadow_alpha),
        })
}

pub fn inset_frame() -> egui::Frame {
    let t = tokens();
    egui::Frame::new()
        .fill(t.input_fill)
        .stroke(Stroke::new(1.0_f32, t.glass_stroke_soft))
        .corner_radius(t.radius_sm)
        .inner_margin(egui::Margin::symmetric(12, 6))
}

pub fn paint_card_highlight(ui: &egui::Ui, rect: egui::Rect) {
    let t = tokens();
    let top = egui::Rect::from_min_max(rect.left_top(), egui::pos2(rect.right(), rect.top() + 1.0));
    let mut mesh = egui::Mesh::default();
    let left = Color32::TRANSPARENT;
    let mid = Color32::from_rgba_unmultiplied(255, 255, 255, t.highlight_alpha);
    mesh.colored_vertex(top.left_top(), left);
    mesh.colored_vertex(top.right_top(), left);
    mesh.colored_vertex(top.right_bottom(), mid);
    mesh.colored_vertex(top.left_bottom(), mid);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// Hairline corner brackets are the only extra ornament FrostGlass adds to a
/// card. They are drawn outside the content and never intercept input.
pub fn paint_corner_brackets(ui: &egui::Ui, rect: egui::Rect) {
    if active_skin() != UiSkin::FrostGlass {
        return;
    }
    let accent = tokens().accent;
    let color = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 54);
    let stroke = Stroke::new(1.0_f32, color);
    let inset = 1.5_f32;
    let len = 10.0_f32;
    let left = rect.left() + inset;
    let right = rect.right() - inset;
    let top = rect.top() + inset;
    let bottom = rect.bottom() - inset;
    let painter = ui.painter();
    for (corner, dir_x, dir_y) in [
        (egui::pos2(left, top), 1.0_f32, 1.0_f32),
        (egui::pos2(right, top), -1.0, 1.0),
        (egui::pos2(left, bottom), 1.0, -1.0),
        (egui::pos2(right, bottom), -1.0, -1.0),
    ] {
        painter.line_segment([corner, corner + egui::vec2(len * dir_x, 0.0)], stroke);
        painter.line_segment([corner, corner + egui::vec2(0.0, len * dir_y)], stroke);
    }
}

pub fn paint_gradient_rounded_rect(
    painter: &egui::Painter,
    rect: egui::Rect,
    radius: f32,
    left: Color32,
    right: Color32,
) {
    let radius = radius.min(rect.height() * 0.5).max(0.0);
    let mut points = Vec::with_capacity(36);
    let corners = [
        (rect.right() - radius, rect.top() + radius, -90.0_f32),
        (rect.right() - radius, rect.bottom() - radius, 0.0),
        (rect.left() + radius, rect.bottom() - radius, 90.0),
        (rect.left() + radius, rect.top() + radius, 180.0),
    ];
    for (cx, cy, start) in corners {
        for i in 0..=8 {
            let angle = (start + i as f32 * 11.25).to_radians();
            points.push(egui::pos2(
                cx + radius * angle.cos(),
                cy + radius * angle.sin(),
            ));
        }
    }
    let center = rect.center();
    let center_color = mix_color(left, right, 0.5);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, center_color);
    for point in &points {
        let t = ((point.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
        mesh.colored_vertex(*point, mix_color(left, right, t));
    }
    for i in 0..points.len() {
        let next = (i + 1) % points.len();
        mesh.add_triangle(0, i as u32 + 1, next as u32 + 1);
    }
    painter.add(egui::Shape::mesh(mesh));
}

pub fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t).round() as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t).round() as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t).round() as u8,
        (a.a() as f32 + (b.a() as f32 - a.a() as f32) * t).round() as u8,
    )
}

#[cfg(target_os = "windows")]
pub fn apply_window_material(
    cc: &eframe::CreationContext<'_>,
    material: UiMaterial,
    skin: UiSkin,
) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = cc.window_handle().ok()?;
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return None;
    };
    let hwnd = raw.hwnd.get();
    set_window_material(hwnd, material, skin);
    Some(hwnd)
}

#[cfg(not(target_os = "windows"))]
pub fn apply_window_material(
    _cc: &eframe::CreationContext<'_>,
    _material: UiMaterial,
    _skin: UiSkin,
) -> Option<isize> {
    None
}

#[cfg(target_os = "windows")]
pub fn set_window_material(hwnd: isize, material: UiMaterial, skin: UiSkin) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_NONE,
        DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    use windows_sys::Win32::UI::Controls::MARGINS;

    let hwnd = hwnd as HWND;
    unsafe {
        let dark: i32 = if skin == UiSkin::FrostGlass { 0 } else { 1 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark as *const _ as _,
            std::mem::size_of::<i32>() as u32,
        );
        let corner: i32 = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &corner as *const _ as _,
            std::mem::size_of::<i32>() as u32,
        );

        let acrylic = skin == UiSkin::FrostGlass && material != UiMaterial::Solid;
        let backdrop: i32 = if acrylic {
            DWMSBT_TRANSIENTWINDOW
        } else if material == UiMaterial::Mica {
            DWMSBT_MAINWINDOW
        } else {
            DWMSBT_NONE
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            &backdrop as *const _ as _,
            std::mem::size_of::<i32>() as u32,
        );

        let margins = if acrylic || material == UiMaterial::Mica {
            MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            }
        } else {
            MARGINS {
                cxLeftWidth: 0,
                cxRightWidth: 0,
                cyTopHeight: 0,
                cyBottomHeight: 0,
            }
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

#[cfg(not(target_os = "windows"))]
pub fn set_window_material(_hwnd: isize, _material: UiMaterial, _skin: UiSkin) {}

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
            r"C:\Windows\Fonts\SegUIVar.ttf".into(),
            r"C:\Windows\Fonts\segoeui.ttf".into(),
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
            r"C:\Windows\Fonts\CascadiaCode.ttf".into(),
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
