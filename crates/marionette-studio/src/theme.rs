//! The studio's look as data: one token set per theme, an 8 px spacing grid, five type sizes,
//! flat fills with hairline borders (no gradients, glow or drop shadows; decision 0131).
//! Light follows the light main-screen mockup (slate blue accent), dark the dark one (teal).

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, Visuals};
use std::sync::Arc;

/// Spacing grid (points). Inside a group: `S1`/`S2`; between groups: `S3`/`S4`.
pub const S1: f32 = 8.0;
pub const S2: f32 = 16.0;
pub const S3: f32 = 24.0;
pub const S4: f32 = 32.0;

/// Type scale (points).
pub const T_SMALL: f32 = 13.0;
pub const T_BODY: f32 = 15.0;
pub const T_LEAD: f32 = 17.0;
pub const T_HEAD: f32 = 21.0;
pub const T_TITLE: f32 = 28.0;

/// Corner radii: cards and the game view, controls (pills are fully round).
pub const R_CARD: u8 = 12;
pub const R_CONTROL: u8 = 10;

/// Hover and press fades (egui's one animation knob), in seconds.
pub const MOTION: f32 = 0.15;

#[derive(Debug, Clone, Copy)]
pub struct Tokens {
    /// Behind everything (right side of the main screen, focus mode).
    pub bg: Color32,
    /// The chat column.
    pub panel: Color32,
    /// Cards, inputs, tab strip.
    pub surface: Color32,
    /// Pressed or selected surface.
    pub surface_hi: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_press: Color32,
    /// Text on an accent fill.
    pub on_accent: Color32,
    pub success: Color32,
    pub danger: Color32,
    /// Tinted fill behind a problem card.
    pub danger_bg: Color32,
    /// Pills drawn over the game picture.
    pub overlay: Color32,
    pub on_overlay: Color32,
    pub focus: Color32,
}

pub const LIGHT: Tokens = Tokens {
    bg: Color32::from_rgb(0xdc, 0xe1, 0xe7),
    panel: Color32::from_rgb(0xec, 0xee, 0xf1),
    surface: Color32::from_rgb(0xf8, 0xf9, 0xfa),
    surface_hi: Color32::from_rgb(0xe3, 0xe7, 0xec),
    border: Color32::from_rgb(0xcc, 0xd3, 0xdb),
    text: Color32::from_rgb(0x1c, 0x21, 0x27),
    muted: Color32::from_rgb(0x58, 0x62, 0x6e),
    faint: Color32::from_rgb(0x6e, 0x77, 0x82),
    accent: Color32::from_rgb(0x55, 0x6f, 0x8b),
    accent_hover: Color32::from_rgb(0x4a, 0x63, 0x7e),
    accent_press: Color32::from_rgb(0x40, 0x57, 0x70),
    on_accent: Color32::from_rgb(0xf5, 0xf7, 0xf9),
    success: Color32::from_rgb(0x2e, 0x9a, 0x58),
    danger: Color32::from_rgb(0xb9, 0x45, 0x3c),
    danger_bg: Color32::from_rgb(0xf6, 0xe9, 0xe7),
    overlay: Color32::from_rgba_premultiplied(0x1a, 0x1e, 0x23, 0xd9),
    on_overlay: Color32::from_rgb(0xee, 0xf0, 0xf2),
    focus: Color32::from_rgb(0x3d, 0x7b, 0xc4),
};

pub const DARK: Tokens = Tokens {
    bg: Color32::from_rgb(0x26, 0x2a, 0x2f),
    panel: Color32::from_rgb(0x2e, 0x33, 0x39),
    surface: Color32::from_rgb(0x38, 0x3e, 0x45),
    surface_hi: Color32::from_rgb(0x43, 0x4a, 0x52),
    border: Color32::from_rgb(0x4a, 0x52, 0x5a),
    text: Color32::from_rgb(0xe7, 0xea, 0xed),
    muted: Color32::from_rgb(0xa3, 0xac, 0xb5),
    faint: Color32::from_rgb(0x97, 0xa1, 0xab),
    accent: Color32::from_rgb(0x80, 0xc4, 0xb4),
    accent_hover: Color32::from_rgb(0x91, 0xcf, 0xc0),
    accent_press: Color32::from_rgb(0x6f, 0xb4, 0xa4),
    on_accent: Color32::from_rgb(0x17, 0x26, 0x23),
    success: Color32::from_rgb(0x5f, 0xc2, 0x8b),
    danger: Color32::from_rgb(0xe2, 0x7a, 0x70),
    danger_bg: Color32::from_rgb(0x45, 0x33, 0x33),
    overlay: Color32::from_rgba_premultiplied(0x14, 0x17, 0x1a, 0xd9),
    on_overlay: Color32::from_rgb(0xee, 0xf0, 0xf2),
    focus: Color32::from_rgb(0x8c, 0xb8, 0xf0),
};

pub fn tokens(dark: bool) -> &'static Tokens {
    if dark { &DARK } else { &LIGHT }
}

/// Name of the semibold family (regular is `FontFamily::Proportional`).
pub const BOLD: &str = "semibold";

pub fn body(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

/// Inter (SIL Open Font License, `fonts/OFL.txt`), cut to Latin; egui's own fonts stay as
/// fallbacks for anything else.
pub fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::default();
    f.font_data.insert(
        "inter".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../fonts/Inter-Regular.otf"
        ))),
    );
    f.font_data.insert(
        "inter-semibold".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../fonts/Inter-SemiBold.otf"
        ))),
    );
    let fallbacks = f
        .families
        .get(&FontFamily::Proportional)
        // Font names are copied into two family lists (startup only).
        .cloned()
        .unwrap_or_default(); // copied into two families
    let mut regular = vec!["inter".to_string()];
    regular.extend(fallbacks.iter().cloned());
    let mut semibold = vec!["inter-semibold".to_string()];
    semibold.extend(fallbacks);
    f.families.insert(FontFamily::Proportional, regular);
    f.families.insert(FontFamily::Name(BOLD.into()), semibold);
    f
}

/// egui's own widget colors from the tokens, for the few stock widgets the studio uses
/// (scroll bars, text fields, selection).
pub fn visuals(t: &Tokens, dark: bool) -> Visuals {
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = t.bg;
    v.window_fill = t.surface;
    v.extreme_bg_color = t.surface;
    v.faint_bg_color = t.panel;
    v.override_text_color = Some(t.text);
    v.hyperlink_color = t.accent;
    v.selection.bg_fill = t.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, t.focus);
    v.text_cursor.stroke = Stroke::new(2.0, t.text);
    v.window_shadow = egui::epaint::Shadow::NONE;
    v.popup_shadow = egui::epaint::Shadow::NONE;
    v.window_stroke = Stroke::new(1.0, t.border);
    let radius = CornerRadius::same(R_CONTROL);
    for (w, fill, stroke) in [
        (&mut v.widgets.noninteractive, t.panel, t.border),
        (&mut v.widgets.inactive, t.surface, t.border),
        (&mut v.widgets.hovered, t.surface_hi, t.muted),
        (&mut v.widgets.active, t.surface_hi, t.accent),
        (&mut v.widgets.open, t.surface_hi, t.border),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0, stroke);
        w.fg_stroke = Stroke::new(1.0, t.text);
        w.corner_radius = radius;
        w.expansion = 0.0;
    }
    v
}

pub fn apply(ctx: &egui::Context, dark: bool) {
    let t = tokens(dark);
    ctx.set_visuals(visuals(t, dark));
    ctx.global_style_mut(|s| {
        s.animation_time = MOTION;
        s.spacing.item_spacing = egui::vec2(S1, S1);
        s.spacing.button_padding = egui::vec2(S2, S1);
        s.spacing.scroll.bar_width = 6.0;
        s.text_styles.insert(egui::TextStyle::Body, body(T_BODY));
        s.text_styles.insert(egui::TextStyle::Button, body(T_BODY));
        s.text_styles.insert(egui::TextStyle::Small, body(T_SMALL));
        s.text_styles.insert(egui::TextStyle::Heading, bold(T_HEAD));
    });
}
