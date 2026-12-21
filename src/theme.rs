//! Colours, after rustyfiles' default look on a solid background (Windows 11 dark and light).

use eframe::egui::{self, Color32, CornerRadius, Stroke, Theme, Visuals};

#[derive(Clone, Copy)]
pub struct Palette {
    pub window: Color32,
    pub content: Color32,
    pub field: Color32,
    pub tab_active: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    pub border: Color32,
    pub divider: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub text3: Color32,
    pub accent: Color32,
    pub danger: Color32,
    pub shadow: Color32,
    pub dark: bool,
}

const fn white(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(a, a, a, a)
}

const fn black(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(0, 0, 0, a)
}

pub const DARK: Palette = Palette {
    window: Color32::from_rgb(0x20, 0x20, 0x20),
    content: Color32::from_rgb(0x17, 0x17, 0x17),
    field: white(0x0D),
    tab_active: white(0x10),
    hover: white(0x0F),
    pressed: white(0x1A),
    border: white(0x15),
    divider: white(0x12),
    text: Color32::from_rgb(0xF0, 0xF0, 0xF0),
    text2: Color32::from_rgb(0xB3, 0xB3, 0xB3),
    text3: Color32::from_rgb(0x80, 0x80, 0x80),
    accent: Color32::from_rgb(0x60, 0xCD, 0xFF),
    danger: Color32::from_rgb(0xC4, 0x2B, 0x1C),
    shadow: black(0x70),
    dark: true,
};

pub const LIGHT: Palette = Palette {
    window: Color32::from_rgb(0xF3, 0xF3, 0xF3),
    content: Color32::from_rgb(0xE6, 0xE6, 0xE6),
    field: black(0x08),
    tab_active: Color32::WHITE,
    hover: black(0x0A),
    pressed: black(0x14),
    border: black(0x14),
    divider: black(0x10),
    text: Color32::from_rgb(0x1A, 0x1A, 0x1A),
    text2: Color32::from_rgb(0x55, 0x55, 0x55),
    text3: Color32::from_rgb(0x88, 0x88, 0x88),
    accent: Color32::from_rgb(0x00, 0x5F, 0xB8),
    danger: Color32::from_rgb(0xC4, 0x2B, 0x1C),
    shadow: black(0x30),
    dark: false,
};

pub fn palette(ctx: &egui::Context) -> &'static Palette {
    match ctx.theme() {
        Theme::Dark => &DARK,
        Theme::Light => &LIGHT,
    }
}

fn visuals(p: &Palette) -> Visuals {
    let mut v = if p.dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = p.window;
    v.window_fill = p.window;
    v.extreme_bg_color = p.content;
    v.faint_bg_color = p.field;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(8);
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.hyperlink_color = p.accent;
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(6);
        w.fg_stroke = Stroke::new(1.0, p.text);
        w.bg_stroke = Stroke::NONE;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.divider);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text2);
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.bg_fill = p.field;
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.active.weak_bg_fill = p.pressed;
    v.widgets.active.bg_fill = p.pressed;
    v.widgets.open.weak_bg_fill = p.pressed;
    v
}

/// Pixels scrolled per notch of the mouse wheel.
pub const WHEEL_STEP: f32 = 60.0;

/// Both themes; egui follows Windows' light or dark setting.
pub fn install(ctx: &egui::Context) {
    ctx.set_visuals_of(Theme::Dark, visuals(&DARK));
    ctx.set_visuals_of(Theme::Light, visuals(&LIGHT));
    ctx.options_mut(|o| {
        o.theme_preference = egui::ThemePreference::System;
        // Ctrl +/- zooms the document, not the whole interface
        o.zoom_with_keyboard = false;
        // a notch of the wheel moves 60 px instead of egui's 40
        o.input_options.line_scroll_speed = WHEEL_STEP;
    });
    ctx.all_styles_mut(|s| {
        s.spacing.scroll.fade.strength = 0.0;
        // no bounce at the ends: egui measures them on the previous frame, so a jump made as the
        // document gets taller (opening, two pages, rotation) was taken for one and slid away
        s.spacing.scroll.kinetic.rubber_band = false;
    });
    install_fonts(ctx);
}

/// Segoe UI, the Windows interface font, and the Windows icon font, when the system has them.
fn install_fonts(ctx: &egui::Context) {
    let dir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
    let dir = dir.join("Fonts");
    let Ok(bytes) = std::fs::read(dir.join("segoeui.ttf")) else { return };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("segoe".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        family.insert(0, "segoe".into());
    }
    // Windows 11 has the first one, Windows 10 the second, with the same characters
    if let Some(bytes) = ["SegoeIcons.ttf", "segmdl2.ttf"].iter().find_map(|f| std::fs::read(dir.join(f)).ok()) {
        fonts.font_data.insert(crate::icons::FAMILY.into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        fonts.families.insert(egui::FontFamily::Name(crate::icons::FAMILY.into()), vec![crate::icons::FAMILY.into()]);
    }
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|s| {
        use egui::{FontFamily::Proportional, FontId, TextStyle};
        s.text_styles.insert(TextStyle::Body, FontId::new(14.0, Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.0, Proportional));
        s.text_styles.insert(TextStyle::Small, FontId::new(12.0, Proportional));
        s.spacing.button_padding = egui::vec2(8.0, 4.0);
    });
}
