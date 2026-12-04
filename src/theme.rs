//! Colours and the egui style: "Terminal Mint", the person's house style.
//!
//! Dark is the default (near-black ground, one mint accent, thin lines); the light
//! scheme uses the same pattern with dark text and a darker mint. The colours are
//! functions so a change of scheme takes effect on the next frame.

#![allow(non_snake_case)]

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::model::Protocol;

static DARK: AtomicBool = AtomicBool::new(true);

pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn pick(light: Color32, dark: Color32) -> Color32 {
    if is_dark() { dark } else { light }
}

/// The rail and the bars around the content.
pub fn SIDEBAR() -> Color32 { pick(rgb(0xf1, 0xf4, 0xf6), rgb(0x06, 0x0a, 0x0e)) }
/// The ground of the content.
pub fn BG() -> Color32 { pick(rgb(0xff, 0xff, 0xff), rgb(0x09, 0x0d, 0x12)) }
/// Cards and panels.
pub fn SURFACE() -> Color32 { pick(rgb(0xf6, 0xf8, 0xf9), rgb(0x0c, 0x11, 0x17)) }
/// Hovered or chosen rows, buttons.
pub fn SURFACE_HI() -> Color32 { pick(rgb(0xe7, 0xec, 0xef), rgb(0x16, 0x1d, 0x25)) }
pub fn BORDER() -> Color32 { pick(rgb(0xd6, 0xdc, 0xe1), rgb(0x21, 0x27, 0x2e)) }
pub fn TEXT() -> Color32 { pick(rgb(0x06, 0x0a, 0x0e), rgb(0xe3, 0xe9, 0xed)) }
pub fn TEXT_DIM() -> Color32 { pick(rgb(0x5d, 0x69, 0x73), rgb(0x88, 0x94, 0x9d)) }
/// The one accent.
pub fn ACCENT() -> Color32 { pick(rgb(0x0f, 0x7a, 0x45), rgb(0x4f, 0xf8, 0x90)) }
/// A mint-tinted surface (selection, the chosen filter).
pub fn ACCENT_DARK() -> Color32 { pick(rgb(0xd9, 0xf2, 0xe3), rgb(0x0f, 0x25, 0x16)) }
/// Text on the accent.
pub fn ON_ACCENT() -> Color32 { pick(rgb(0xff, 0xff, 0xff), rgb(0x03, 0x0f, 0x05)) }

pub fn ONLINE() -> Color32 { pick(rgb(0x0f, 0x7a, 0x45), rgb(0x4f, 0xf8, 0x90)) }
pub fn DANGER() -> Color32 { pick(rgb(0xc9, 0x2a, 0x2a), rgb(0xf8, 0x4b, 0x4b)) }
pub fn WARN() -> Color32 { pick(rgb(0x9a, 0x6f, 0x00), rgb(0xd6, 0xa6, 0x2e)) }

pub fn FOLDER() -> Color32 { pick(rgb(0x0b, 0x5f, 0x9e), rgb(0x12, 0x3a, 0x5c)) }

pub fn TERM_BG() -> Color32 { pick(rgb(0x0c, 0x11, 0x17), rgb(0x04, 0x07, 0x0a)) }
pub fn TERM_FG() -> Color32 { rgb(0xe3, 0xe9, 0xed) }
pub fn TERM_PANEL() -> Color32 { rgb(0x0c, 0x11, 0x17) }
pub fn TERM_PANEL_HI() -> Color32 { rgb(0x16, 0x1d, 0x25) }
pub fn TERM_DIM() -> Color32 { rgb(0x88, 0x94, 0x9d) }
pub fn TERM_TAB() -> Color32 { rgb(0x0f, 0x25, 0x16) }

/// One colour per kind of connection, so a pictogram is recognised before it is read.
pub fn PROTO(p: Protocol) -> Color32 {
    match p {
        Protocol::Ssh => pick(rgb(0x0f, 0x7a, 0x45), rgb(0x4f, 0xf8, 0x90)),
        Protocol::Rdp => pick(rgb(0x0b, 0x6f, 0xc4), rgb(0x3d, 0xa5, 0xf9)),
        Protocol::Vnc => pick(rgb(0x7a, 0x3f, 0xc8), rgb(0xb8, 0x8c, 0xf7)),
        Protocol::RustDesk => pick(rgb(0xb8, 0x56, 0x0d), rgb(0xf5, 0x9a, 0x4a)),
        Protocol::TeamViewer => pick(rgb(0x00, 0x7f, 0x86), rgb(0x1f, 0xc8, 0xd0)),
        Protocol::Web => pick(rgb(0x8a, 0x66, 0x00), rgb(0xe3, 0xb8, 0x3c)),
        Protocol::PowerShell => pick(rgb(0x4c, 0x55, 0xc9), rgb(0x8e, 0x98, 0xf8)),
        Protocol::Smb => pick(rgb(0xb0, 0x3a, 0x6e), rgb(0xf0, 0x7a, 0xb0)),
    }
}

const HOST_LIGHT: [Color32; 8] = [
    rgb(0x0f, 0x7a, 0x45),
    rgb(0x00, 0x7f, 0x86),
    rgb(0x9a, 0x6f, 0x00),
    rgb(0x0b, 0x6f, 0xc4),
    rgb(0xc2, 0x3b, 0x3f),
    rgb(0x7a, 0x3f, 0xc8),
    rgb(0xb8, 0x56, 0x0d),
    rgb(0x4c, 0x55, 0xc9),
];

const HOST_DARK: [Color32; 8] = [
    rgb(0x4f, 0xf8, 0x90),
    rgb(0x00, 0xb4, 0xbb),
    rgb(0xd6, 0xa6, 0x2e),
    rgb(0x0f, 0x92, 0xf7),
    rgb(0xed, 0x74, 0x77),
    rgb(0xb8, 0x8c, 0xf7),
    rgb(0xf5, 0x9a, 0x4a),
    rgb(0x8e, 0x98, 0xf8),
];

pub fn HOST_COLORS() -> &'static [Color32; 8] {
    if is_dark() { &HOST_DARK } else { &HOST_LIGHT }
}

/// Ink on a coloured square.
pub fn ICON_INK() -> Color32 {
    pick(Color32::WHITE, rgb(0x03, 0x0f, 0x05))
}

/// A colour laid thinly over the ground: the tinted square behind a pictogram.
pub fn tint(c: Color32, strength: f32) -> Color32 {
    let bg = SURFACE();
    let mix = |a: u8, b: u8| (a as f32 * strength + b as f32 * (1.0 - strength)).round() as u8;
    rgb(mix(c.r(), bg.r()), mix(c.g(), bg.g()), mix(c.b(), bg.b()))
}

pub fn set_scheme(ctx: &egui::Context, dark: bool) {
    let changed = DARK.swap(dark, Ordering::Relaxed) != dark;
    if changed {
        apply(ctx);
    }
}

pub fn apply(ctx: &egui::Context) {
    let dark = is_dark();
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = BG();
    v.window_fill = SURFACE();
    v.window_stroke = Stroke::new(1.0, BORDER());
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.extreme_bg_color = pick(rgb(0xff, 0xff, 0xff), rgb(0x04, 0x07, 0x0a));
    v.faint_bg_color = SURFACE();
    v.selection.bg_fill = pick(rgb(0xbf, 0xe8, 0xd0), rgb(0x1a, 0x4a, 0x2c));
    v.selection.stroke = Stroke::new(1.0, ACCENT());
    v.hyperlink_color = ACCENT();
    v.override_text_color = Some(TEXT());
    let r = CornerRadius::same(6);
    let hover = pick(rgb(0xdb, 0xe2, 0xe6), rgb(0x1f, 0x28, 0x32));
    v.widgets.noninteractive.bg_fill = SURFACE();
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER());
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT());
    v.widgets.inactive.bg_fill = SURFACE_HI();
    v.widgets.inactive.weak_bg_fill = SURFACE_HI();
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER());
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT());
    v.widgets.inactive.corner_radius = r;
    v.widgets.hovered.bg_fill = hover;
    v.widgets.hovered.weak_bg_fill = hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, TEXT_DIM());
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT());
    v.widgets.hovered.corner_radius = r;
    v.widgets.active.bg_fill = ACCENT_DARK();
    v.widgets.active.weak_bg_fill = ACCENT_DARK();
    v.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT());
    v.widgets.active.fg_stroke = Stroke::new(1.0, TEXT());
    v.widgets.active.corner_radius = r;
    v.widgets.open.corner_radius = r;
    v.widgets.open.bg_stroke = Stroke::new(1.0, ACCENT());
    let theme = if dark { egui::Theme::Dark } else { egui::Theme::Light };
    ctx.set_theme(theme);
    ctx.set_visuals_of(theme, v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        s.text_styles.insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(14.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Heading, FontId::new(20.0, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Small, FontId::new(12.0, FontFamily::Proportional));
    });
}
