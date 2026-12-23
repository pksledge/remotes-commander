//! Small drawing helpers shared by the views.

use eframe::egui::{
    self, Align2, Color32, FontId, Margin, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Vec2,
};

use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Hosts,
    Files,
    Keychain,
    Forwarding,
    Snippets,
    KnownHosts,
    History,
    Data,
    Settings,
}

impl Section {
    pub const ALL: [Section; 8] = [
        Section::Hosts,
        Section::Files,
        Section::Keychain,
        Section::Forwarding,
        Section::Snippets,
        Section::KnownHosts,
        Section::History,
        Section::Data,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Section::Hosts => "Hosts",
            Section::Files => t!("Dateien (SFTP)", "Files (SFTP)"),
            Section::Keychain => t!("Schlüsselbund", "Keychain"),
            Section::Forwarding => t!("Portweiterleitung", "Port forwarding"),
            Section::Snippets => "Snippets",
            Section::KnownHosts => t!("Bekannte Hosts", "Known hosts"),
            Section::History => t!("Verlauf", "History"),
            Section::Data => t!("Sicherung & Sync", "Backup & sync"),
            Section::Settings => t!("Einstellungen", "Settings"),
        }
    }
}

/// Sidebar entries, top to bottom (SSH Commander's own order, the person's preferred style).
pub const NAV: [Section; 8] = [
    Section::Hosts,
    Section::Files,
    Section::Keychain,
    Section::Forwarding,
    Section::Snippets,
    Section::KnownHosts,
    Section::History,
    Section::Data,
];

/// Simple line icons drawn with shapes, so they look the same everywhere.
pub fn nav_icon(p: &egui::Painter, s: Section, c: Pos2, col: Color32) {
    let st = Stroke::new(1.6, col);
    let line = |a: (f32, f32), b: (f32, f32)| {
        p.line_segment([c + Vec2::new(a.0, a.1), c + Vec2::new(b.0, b.1)], st);
    };
    match s {
        Section::Hosts => {
            for dy in [-4.5, 3.5] {
                let r = Rect::from_center_size(c + Vec2::new(0.0, dy), Vec2::new(16.0, 6.5));
                p.rect_stroke(r, 2.0, st, StrokeKind::Middle);
                p.circle_filled(Pos2::new(r.right() - 3.5, r.center().y), 1.2, col);
            }
        }
        Section::Keychain => {
            p.circle_stroke(c + Vec2::new(-4.0, 0.0), 4.0, st);
            line((0.0, 0.0), (8.0, 0.0));
            line((5.0, 0.0), (5.0, 3.5));
            line((8.0, 0.0), (8.0, 3.5));
        }
        Section::Forwarding => {
            line((-7.0, -3.0), (7.0, -3.0));
            line((4.0, -6.0), (7.0, -3.0));
            line((-7.0, 3.5), (7.0, 3.5));
            line((-4.0, 6.5), (-7.0, 3.5));
        }
        Section::Snippets => {
            let r = Rect::from_center_size(c, Vec2::new(16.0, 13.0));
            p.rect_stroke(r, 2.5, st, StrokeKind::Middle);
            line((-5.0, -2.5), (-2.0, 0.0));
            line((-2.0, 0.0), (-5.0, 2.5));
            line((0.0, 3.0), (4.5, 3.0));
        }
        Section::KnownHosts => {
            let pts = [(0.0, -7.5), (6.5, -4.5), (5.5, 3.0), (0.0, 7.5), (-5.5, 3.0), (-6.5, -4.5)]
                .iter()
                .map(|(x, y)| c + Vec2::new(*x, *y))
                .collect();
            p.add(egui::Shape::closed_line(pts, st));
            line((-2.5, 0.0), (-0.5, 2.5));
            line((-0.5, 2.5), (3.0, -2.0));
        }
        Section::Files => {
            let pts = [(-8.0, -5.5), (-2.5, -5.5), (-0.5, -3.5), (8.0, -3.5), (8.0, 6.0), (-8.0, 6.0)]
                .iter()
                .map(|(x, y)| c + Vec2::new(*x, *y))
                .collect();
            p.add(egui::Shape::closed_line(pts, st));
            line((-8.0, -1.0), (8.0, -1.0));
        }
        Section::Settings => {
            p.circle_stroke(c, 2.6, st);
            p.circle_stroke(c, 6.0, st);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let dir = Vec2::new(a.cos(), a.sin());
                p.line_segment([c + dir * 6.0, c + dir * 8.5], Stroke::new(2.2, col));
            }
        }
        Section::Data => {
            // Arrow down into a tray (import) and arrow up out of it (export).
            line((-4.0, -7.0), (-4.0, 1.0));
            line((-6.5, -1.5), (-4.0, 1.0));
            line((-1.5, -1.5), (-4.0, 1.0));
            line((4.0, 1.0), (4.0, -7.0));
            line((1.5, -4.5), (4.0, -7.0));
            line((6.5, -4.5), (4.0, -7.0));
            line((-8.0, 3.5), (-8.0, 7.0));
            line((-8.0, 7.0), (8.0, 7.0));
            line((8.0, 7.0), (8.0, 3.5));
        }
        Section::History => {
            p.circle_stroke(c, 7.0, st);
            line((0.0, 0.0), (0.0, -4.5));
            line((0.0, 0.0), (3.5, 2.0));
        }
    }
}

/// Width of a card so `min_w`-wide cards fill the row evenly.
pub fn card_width(avail: f32, min_w: f32, gap: f32) -> f32 {
    let cols = ((avail + gap) / (min_w + gap)).floor().max(1.0);
    ((avail - (cols - 1.0) * gap) / cols).floor()
}

/// The white card shared by hosts, groups and snippets: a coloured square
/// icon, a title and a dim second line.
fn plain_card(
    ui: &mut egui::Ui,
    w: f32,
    selected: bool,
    icon: Color32,
    title: &str,
    sub: &str,
    mono_sub: bool,
    glyph: impl FnOnce(&egui::Painter, Rect),
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 76.0), Sense::click());
    let p = ui.painter();
    let fill = if selected || resp.hovered() { theme::SURFACE_HI() } else { theme::SURFACE() };
    p.rect_filled(r, 12.0, fill);
    p.rect_stroke(r, 12.0, Stroke::new(1.0, if selected { theme::ACCENT() } else { theme::BORDER() }), StrokeKind::Inside);
    let ir = Rect::from_min_size(r.min + Vec2::new(14.0, 18.0), Vec2::splat(40.0));
    p.rect_filled(ir, 10.0, icon);
    glyph(p, ir);
    let text_x = ir.right() + 12.0;
    let clip = Rect::from_min_max(Pos2::new(text_x, r.top()), Pos2::new(r.right() - 10.0, r.bottom()));
    let cp = ui.painter_at(clip);
    let tf = theme::heavy(16.0);
    let title = fit(ui, title, tf.clone(), clip.width());
    cp.text(Pos2::new(text_x, r.top() + 17.0), Align2::LEFT_TOP, title, tf, theme::TEXT());
    let sf = if mono_sub { FontId::monospace(13.0) } else { FontId::proportional(14.0) };
    let sub = fit(ui, sub, sf.clone(), clip.width());
    cp.text(Pos2::new(text_x, r.top() + 40.0), Align2::LEFT_TOP, sub, sf, theme::TEXT_DIM());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A small pictogram per kind of connection: SSH a prompt, PowerShell a prompt in a
/// window, RDP a monitor, RustDesk two screens linked, TeamViewer two arrows, VNC a
/// watched screen.
pub fn protocol_icon(p: &egui::Painter, proto: crate::model::Protocol, c: Pos2, col: Color32) {
    let st = Stroke::new(1.5, col);
    match proto {
        crate::model::Protocol::Ssh => {
            p.line_segment([c + Vec2::new(-5.0, -4.0), c + Vec2::new(-1.0, 0.0)], st);
            p.line_segment([c + Vec2::new(-1.0, 0.0), c + Vec2::new(-5.0, 4.0)], st);
            p.line_segment([c + Vec2::new(1.0, 4.0), c + Vec2::new(5.5, 4.0)], st);
        }
        crate::model::Protocol::PowerShell => {
            p.rect_stroke(Rect::from_center_size(c, Vec2::new(14.0, 11.0)), 2.0, st, StrokeKind::Middle);
            p.line_segment([c + Vec2::new(-4.0, -2.5), c + Vec2::new(-1.0, 0.0)], st);
            p.line_segment([c + Vec2::new(-1.0, 0.0), c + Vec2::new(-4.0, 2.5)], st);
            p.line_segment([c + Vec2::new(0.5, 2.5), c + Vec2::new(4.0, 2.5)], st);
        }
        crate::model::Protocol::Rdp => {
            p.rect_stroke(Rect::from_center_size(c + Vec2::new(0.0, -1.5), Vec2::new(14.0, 9.0)), 1.5, st, StrokeKind::Middle);
            p.line_segment([c + Vec2::new(0.0, 3.0), c + Vec2::new(0.0, 5.5)], st);
            p.line_segment([c + Vec2::new(-3.5, 5.5), c + Vec2::new(3.5, 5.5)], st);
        }
        crate::model::Protocol::RustDesk => {
            p.rect_stroke(Rect::from_center_size(c + Vec2::new(-3.0, -2.5), Vec2::new(8.0, 6.0)), 1.0, st, StrokeKind::Middle);
            p.rect_stroke(Rect::from_center_size(c + Vec2::new(3.0, 2.5), Vec2::new(8.0, 6.0)), 1.0, st, StrokeKind::Middle);
            p.line_segment([c + Vec2::new(1.0, -2.5), c + Vec2::new(4.0, -2.5)], st);
            p.line_segment([c + Vec2::new(4.0, -2.5), c + Vec2::new(4.0, -0.5)], st);
        }
        crate::model::Protocol::TeamViewer => {
            // Two arrows pointing at each other in a circle.
            p.circle_stroke(c, 6.5, st);
            p.line_segment([c + Vec2::new(-4.0, 0.0), c + Vec2::new(4.0, 0.0)], st);
            p.line_segment([c + Vec2::new(-4.0, 0.0), c + Vec2::new(-1.5, -2.5)], st);
            p.line_segment([c + Vec2::new(-4.0, 0.0), c + Vec2::new(-1.5, 2.5)], st);
            p.line_segment([c + Vec2::new(4.0, 0.0), c + Vec2::new(1.5, -2.5)], st);
            p.line_segment([c + Vec2::new(4.0, 0.0), c + Vec2::new(1.5, 2.5)], st);
        }
        crate::model::Protocol::Vnc => {
            // A screen with an eye-like circle: watching another desktop.
            p.rect_stroke(Rect::from_center_size(c + Vec2::new(0.0, -1.0), Vec2::new(14.0, 10.0)), 1.5, st, StrokeKind::Middle);
            p.circle_filled(c + Vec2::new(0.0, -1.0), 2.0, col);
            p.line_segment([c + Vec2::new(-3.0, 5.5), c + Vec2::new(3.0, 5.5)], st);
        }
        crate::model::Protocol::Smb => {
            // A folder.
            let pts = [(-7.0, -5.0), (-2.5, -5.0), (-0.5, -3.0), (7.0, -3.0), (7.0, 5.5), (-7.0, 5.5)]
                .iter()
                .map(|(x, y)| c + Vec2::new(*x, *y))
                .collect();
            p.add(egui::Shape::closed_line(pts, st));
            p.line_segment([c + Vec2::new(-7.0, -0.5), c + Vec2::new(7.0, -0.5)], st);
        }
        crate::model::Protocol::Web => {
            // A globe.
            p.circle_stroke(c, 6.5, st);
            p.line_segment([c + Vec2::new(-6.5, 0.0), c + Vec2::new(6.5, 0.0)], st);
            let n = 10;
            for side in [-1.0f32, 1.0] {
                let pts: Vec<Pos2> = (0..=n)
                    .map(|i| {
                        let t = i as f32 / n as f32 * std::f32::consts::PI;
                        c + Vec2::new(side * 3.0 * t.sin(), -6.5 * t.cos())
                    })
                    .collect();
                p.add(egui::Shape::line(pts, st));
            }
        }
    }
}

/// A group (or snippet package) card: a grey square with four tiles.
pub fn group_card(ui: &mut egui::Ui, name: &str, sub: &str, w: f32) -> egui::Response {
    plain_card(ui, w, false, theme::SURFACE_HI(), name, sub, false, |p, ir| {
        let c = ir.center();
        let t = 6.0;
        for (dx, dy, full) in [(-3.5, -3.5, true), (3.5, -3.5, false), (-3.5, 3.5, true), (3.5, 3.5, true)] {
            let tr = Rect::from_center_size(c + Vec2::new(dx, dy), Vec2::splat(t));
            if full {
                p.rect_filled(tr, 1.0, theme::SYMBOL());
            } else {
                p.rect_stroke(tr, 1.0, Stroke::new(1.2, theme::SYMBOL()), StrokeKind::Inside);
            }
        }
    })
}

/// A snippet card: `{ }` icon, name and the command in small type.
pub fn snippet_card(ui: &mut egui::Ui, name: &str, cmd: &str, w: f32, selected: bool) -> egui::Response {
    let first = cmd.lines().next().unwrap_or("");
    plain_card(ui, w, selected, theme::SURFACE_HI(), name, first, false, |p, ir| {
        braces(p, ir.center(), theme::SYMBOL(), 16.0);
    })
}

/// Draws `{ }` centred on `c`.
pub fn braces(p: &egui::Painter, c: Pos2, col: Color32, size: f32) {
    p.text(c, Align2::CENTER_CENTER, "{ }", FontId::monospace(size), col);
}

/// Shortens text with "…" until it fits the width.
pub fn fit(ui: &egui::Ui, text: &str, font: FontId, max_w: f32) -> String {
    let width = |t: &str| ui.painter().layout_no_wrap(t.to_string(), font.clone(), theme::TEXT()).size().x;
    if width(text) <= max_w {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let cand = format!("{}…", chars.iter().collect::<String>().trim_end());
        if width(&cand) <= max_w {
            return cand;
        }
    }
    "…".into()
}

pub fn icon_square(ui: &mut egui::Ui, s: Section, col: Color32) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::hover());
    ui.painter().rect_filled(r, 10.0, theme::SURFACE_HI());
    nav_icon(ui.painter(), s, r.center(), col);
}

pub fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(theme::SURFACE())
        .stroke(Stroke::new(1.0, theme::BORDER()))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}


pub fn empty_state(ui: &mut egui::Ui, title: &str, sub: &str) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).font(theme::heavy(20.0)));
        ui.label(RichText::new(sub).color(theme::TEXT_DIM()));
    });
}

pub fn field(ui: &mut egui::Ui, name: &str, hint: &str) {
    ui.add_space(6.0);
    // The hint stands beside the name; where it doesn't fit it gets its own line.
    let wide = |t: &str, f: FontId| ui.painter().layout_no_wrap(t.to_string(), f, theme::TEXT()).size().x;
    let fits = wide(name, theme::heavy(15.0)) + wide(hint, FontId::proportional(14.0)) + 12.0 <= ui.available_width();
    let show = |ui: &mut egui::Ui| {
        ui.label(RichText::new(name).font(theme::heavy(15.0)));
        if !hint.is_empty() {
            ui.add(egui::Label::new(RichText::new(hint).small().color(theme::TEXT_DIM())).wrap());
        }
    };
    if fits {
        ui.horizontal(show);
    } else {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            show(ui);
        });
    }
}

pub fn accent_btn(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).font(theme::heavy(15.5)).color(theme::ON_ACCENT())).fill(theme::ACCENT())
}

pub fn accent_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(accent_btn(text))
}
