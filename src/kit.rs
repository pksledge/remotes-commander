//! The building blocks of version 2's interface: the rail, session tabs, the
//! connection pictograms, chips and switches.

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};

use crate::model::Protocol;
use crate::theme;
use crate::widgets::{Section, nav_icon, protocol_icon};

/// Width of the rail on the left.
pub const RAIL_W: f32 = 76.0;
/// Height of the bar with the session tabs.
pub const TABS_H: f32 = 44.0;
/// Height of the slim bar above a session.
pub const BAR_H: f32 = 36.0;

/// An entry of the rail: pictogram above a short name.
pub fn rail_item(ui: &mut egui::Ui, s: Section, name: &str, on: bool, badge: usize) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 54.0), Sense::click());
    let p = ui.painter();
    if on {
        p.rect_filled(r.shrink2(Vec2::new(6.0, 2.0)), 8.0, theme::ACCENT_DARK());
        p.rect_filled(Rect::from_min_size(Pos2::new(r.left(), r.top() + 14.0), Vec2::new(3.0, 26.0)), 2.0, theme::ACCENT());
    } else if resp.hovered() {
        p.rect_filled(r.shrink2(Vec2::new(6.0, 2.0)), 8.0, theme::SURFACE_HI());
    }
    let col = if on { theme::ACCENT() } else if resp.hovered() { theme::TEXT() } else { theme::TEXT_DIM() };
    nav_icon(p, s, Pos2::new(r.center().x, r.top() + 20.0), col);
    p.text(Pos2::new(r.center().x, r.top() + 41.0), Align2::CENTER_CENTER, name, FontId::proportional(10.5), col);
    if badge > 0 {
        let c = Pos2::new(r.center().x + 15.0, r.top() + 11.0);
        let t = if badge > 99 { "99+".to_string() } else { badge.to_string() };
        let g = p.layout_no_wrap(t, FontId::proportional(9.5), theme::ON_ACCENT());
        let br = Rect::from_center_size(c, Vec2::new((g.size().x + 8.0).max(15.0), 14.0));
        p.rect_filled(br, 7.0, theme::ACCENT());
        p.galley(br.center() - g.size() / 2.0, g, theme::ON_ACCENT());
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// What a session tab shows in front of its name.
#[derive(Clone, Copy, PartialEq)]
pub enum TabMark {
    Home,
    Proto(Protocol),
    Local,
}

/// A tab in the top bar. Returns (clicked, close clicked).
pub fn session_tab(ui: &mut egui::Ui, title: &str, mark: TabMark, live: bool, active: bool, closable: bool) -> (egui::Response, bool) {
    let title: String = if title.chars().count() > 24 { title.chars().take(23).collect::<String>() + "…" } else { title.to_string() };
    let g = ui.painter().layout_no_wrap(title, FontId::proportional(13.0), theme::TEXT());
    let w = 34.0 + g.size().x + 12.0 + if closable { 20.0 } else { 0.0 };
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    let p = ui.painter();
    let col = match mark {
        TabMark::Proto(pr) => theme::PROTO(pr),
        _ => theme::ACCENT(),
    };
    if active {
        p.rect_filled(r, egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, theme::BG());
        p.rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width(), 2.0)), 1.0, col);
    } else if resp.hovered() {
        p.rect_filled(r, egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, theme::SURFACE());
    }
    let ic = Pos2::new(r.left() + 18.0, r.center().y + 1.0);
    let icol = if !live { theme::TEXT_DIM() } else if active || resp.hovered() { col } else { col.gamma_multiply(0.75) };
    match mark {
        TabMark::Home => nav_icon(p, Section::Hosts, ic, icol),
        TabMark::Proto(pr) => protocol_icon(p, pr, ic, icol),
        TabMark::Local => protocol_icon(p, Protocol::PowerShell, ic, icol),
    }
    let tcol = if active { theme::TEXT() } else { theme::TEXT_DIM() };
    p.galley(Pos2::new(r.left() + 34.0, r.center().y + 1.0 - g.size().y / 2.0), g, tcol);
    let mut closed = false;
    if closable {
        let cr = Rect::from_center_size(Pos2::new(r.right() - 14.0, r.center().y + 1.0), Vec2::splat(16.0));
        let hover = ui.rect_contains_pointer(cr);
        if hover {
            p.rect_filled(cr, 4.0, theme::SURFACE_HI());
        }
        if active || resp.hovered() {
            let s = Stroke::new(1.3, if hover { theme::TEXT() } else { theme::TEXT_DIM() });
            let c = cr.center();
            p.line_segment([c + Vec2::new(-3.5, -3.5), c + Vec2::new(3.5, 3.5)], s);
            p.line_segment([c + Vec2::new(-3.5, 3.5), c + Vec2::new(3.5, -3.5)], s);
        }
        if (resp.clicked() && hover) || resp.middle_clicked() {
            closed = true;
        }
    }
    (resp, closed)
}

/// The system's file manager, by name, for texts.
pub fn file_manager() -> &'static str {
    if cfg!(windows) {
        "Explorer"
    } else if cfg!(target_os = "macos") {
        "Finder"
    } else {
        t!("Dateimanager", "File manager")
    }
}

/// A shortcut as the system writes it: "⌘N" on a Mac, "Strg+N" elsewhere.
pub fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") { format!("⌘{key}") } else { tf!("Strg+{key}", "Ctrl+{key}") }
}

/// What the other way of opening a connection is (right click).
pub fn alt_way(p: Protocol) -> &'static str {
    match p {
        Protocol::Rdp => t!("Vollbild", "Full screen"),
        Protocol::Vnc if cfg!(target_os = "macos") => t!("Bildschirmfreigabe des Mac", "Screen Sharing on the Mac"),
        Protocol::Vnc => "UltraVNC Viewer",
        Protocol::Web => "im Browser",
        Protocol::Smb => t!("ebenfalls im Dateimanager", "also in the file manager"),
        _ => t!("eigenes Fenster", "separate window"),
    }
}

/// A connection pictogram to click: left opens it in a tab, right the other way.
/// Returns Some(false) for a left click, Some(true) for a right click.
pub fn proto_button(ui: &mut egui::Ui, id: egui::Id, rect: Rect, proto: Protocol, hint: &str) -> Option<bool> {
    let resp = ui.interact(rect, id, Sense::click());
    let col = theme::PROTO(proto);
    let hot = resp.hovered();
    let p = ui.painter();
    p.rect_filled(rect, 7.0, theme::tint(col, if hot { 0.34 } else { 0.14 }));
    if hot {
        p.rect_stroke(rect, 7.0, Stroke::new(1.0, col), StrokeKind::Inside);
    }
    protocol_icon(p, proto, rect.center(), col);
    let tip = if proto == Protocol::Smb {
        tf!("{} · {hint}\nKlick: im Dateimanager öffnen", "{} · {hint}\nClick: open in file manager", proto.name())
    } else if hint.is_empty() {
        tf!("{} im Tab öffnen\nRechtsklick: {}", "Open {} in tab\nRight-click: {}", proto.name(), alt_way(proto))
    } else {
        tf!("{} · {hint}\nKlick: im Tab öffnen\nRechtsklick: {}", "{} · {hint}\nClick: open in tab\nRight-click: {}", proto.name(), alt_way(proto))
    };
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
    if resp.clicked() {
        Some(false)
    } else if resp.secondary_clicked() {
        Some(true)
    } else {
        None
    }
}

/// The picture of a machine by its kind, in a tinted square.
pub fn machine_glyph(p: &egui::Painter, r: Rect, kind: &str, col: Color32) {
    p.rect_filled(r, 8.0, theme::tint(col, 0.16));
    let c = r.center();
    let st = Stroke::new(1.6, col);
    let line = |a: (f32, f32), b: (f32, f32)| {
        p.line_segment([c + Vec2::new(a.0, a.1), c + Vec2::new(b.0, b.1)], st);
    };
    match kind {
        "windows" => {
            for (dx, dy) in [(-4.0, -4.0), (4.0, -4.0), (-4.0, 4.0), (4.0, 4.0)] {
                p.rect_filled(Rect::from_center_size(c + Vec2::new(dx, dy), Vec2::splat(6.0)), 1.0, col);
            }
        }
        "mac" => {
            p.rect_stroke(Rect::from_center_size(c + Vec2::new(0.0, -2.0), Vec2::new(18.0, 12.0)), 2.0, st, StrokeKind::Middle);
            line((-10.0, 7.0), (10.0, 7.0));
        }
        "router" => {
            p.rect_stroke(Rect::from_center_size(c + Vec2::new(0.0, 4.0), Vec2::new(18.0, 7.0)), 2.0, st, StrokeKind::Middle);
            line((-5.0, 0.5), (-5.0, -7.0));
            line((5.0, 0.5), (5.0, -7.0));
            p.circle_filled(c + Vec2::new(-4.0, 4.0), 1.2, col);
            p.circle_filled(c + Vec2::new(0.0, 4.0), 1.2, col);
        }
        "nas" => {
            p.rect_stroke(Rect::from_center_size(c, Vec2::new(14.0, 18.0)), 2.0, st, StrokeKind::Middle);
            line((-4.0, -4.0), (4.0, -4.0));
            line((-4.0, 0.0), (4.0, 0.0));
            p.circle_filled(c + Vec2::new(0.0, 5.0), 1.4, col);
        }
        "vm" => {
            p.rect_stroke(Rect::from_center_size(c + Vec2::new(-2.5, 2.5), Vec2::new(13.0, 11.0)), 2.0, st, StrokeKind::Middle);
            line((-3.0, -8.0), (9.0, -8.0));
            line((9.0, -8.0), (9.0, 2.0));
            line((-3.0, -8.0), (-3.0, -5.0));
            line((9.0, 2.0), (6.0, 2.0));
        }
        "cloud" => {
            p.circle_stroke(c + Vec2::new(-4.0, 1.0), 4.5, st);
            p.circle_stroke(c + Vec2::new(3.0, -1.5), 6.0, st);
            p.rect_filled(Rect::from_min_max(c + Vec2::new(-4.0, -1.0), c + Vec2::new(4.0, 4.5)), 0.0, theme::tint(col, 0.16));
            line((-5.0, 5.5), (5.0, 5.5));
        }
        _ => {
            for dy in [-5.0, 4.5] {
                let br = Rect::from_center_size(c + Vec2::new(0.0, dy), Vec2::new(18.0, 7.5));
                p.rect_stroke(br, 2.0, st, StrokeKind::Middle);
                p.circle_filled(Pos2::new(br.right() - 4.0, br.center().y), 1.3, col);
            }
        }
    }
}

/// The kinds of machine a host can be, with their names.
pub const KINDS: [(&str, &str); 8] = [
    ("", "Server"),
    ("linux", "Linux"),
    ("windows", "Windows"),
    ("mac", "Mac"),
    ("vm", "Wirt / VM"),
    ("nas", "Speicher"),
    ("router", "Netzgerät"),
    ("cloud", "Cloud"),
];

/// A small rounded label.
pub fn chip(ui: &mut egui::Ui, text: &str, col: Color32) {
    let g = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(11.5), col);
    let (r, _) = ui.allocate_exact_size(Vec2::new(g.size().x + 14.0, 20.0), Sense::hover());
    ui.painter().rect_filled(r, 10.0, theme::tint(col, 0.14));
    ui.painter().galley(r.center() - g.size() / 2.0, g, col);
}

/// An on/off switch. Returns true when it was flipped.
pub fn switch(ui: &mut egui::Ui, on: &mut bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(36.0, 20.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool(resp.id, *on);
    let p = ui.painter();
    let track = if *on { theme::ACCENT() } else { theme::BORDER() };
    p.rect_filled(r, 10.0, track);
    let x = egui::lerp((r.left() + 10.0)..=(r.right() - 10.0), t);
    p.circle_filled(Pos2::new(x, r.center().y), 7.0, if *on { theme::ON_ACCENT() } else { theme::TEXT_DIM() });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// A row of the filter column: name left, number right.
pub fn filter_row(ui: &mut egui::Ui, text: &str, count: usize, on: bool, dot: Option<Color32>) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
    let p = ui.painter();
    if on {
        p.rect_filled(r, 6.0, theme::ACCENT_DARK());
    } else if resp.hovered() {
        p.rect_filled(r, 6.0, theme::SURFACE_HI());
    }
    let mut x = r.left() + 10.0;
    if let Some(c) = dot {
        p.circle_filled(Pos2::new(x + 4.0, r.center().y), 4.0, c);
        x += 16.0;
    }
    let col = if on { theme::ACCENT() } else { theme::TEXT() };
    let shown = crate::widgets::fit(ui, text, FontId::proportional(13.5), r.right() - x - 34.0);
    p.text(Pos2::new(x, r.center().y), Align2::LEFT_CENTER, shown, FontId::proportional(13.5), col);
    p.text(Pos2::new(r.right() - 10.0, r.center().y), Align2::RIGHT_CENTER, count.to_string(), FontId::proportional(11.5), theme::TEXT_DIM());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A workspace in the side bar, as on the iPad: a split-window mark and the name in the
/// accent colour, its two sides below – so it is not taken for a group of hosts.
pub fn workspace_row(ui: &mut egui::Ui, name: &str, sides: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, 6.0, theme::SURFACE_HI());
    }
    // The mark: a window cut in two.
    let icon = Rect::from_center_size(Pos2::new(r.left() + 16.0, r.top() + 14.0), Vec2::new(14.0, 11.0));
    let s = Stroke::new(1.4, theme::ACCENT());
    p.rect_stroke(icon, 2.0, s, egui::StrokeKind::Inside);
    p.line_segment([Pos2::new(icon.center().x, icon.top() + 1.0), Pos2::new(icon.center().x, icon.bottom() - 1.0)], s);
    let x = r.left() + 30.0;
    let w = r.right() - x - 8.0;
    let shown = crate::widgets::fit(ui, name, FontId::proportional(13.5), w);
    p.text(Pos2::new(x, r.top() + 14.0), Align2::LEFT_CENTER, shown, FontId::proportional(13.5), theme::ACCENT());
    let below = crate::widgets::fit(ui, sides, FontId::proportional(10.5), w);
    p.text(Pos2::new(x, r.top() + 30.0), Align2::LEFT_CENTER, below, FontId::proportional(10.5), theme::TEXT_DIM());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The heading of the workspaces in the side bar: in the accent colour with the
/// split-window mark, so the block is told from the groups at a glance (as on the iPad).
pub fn workspace_eyebrow(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 16.0), Sense::hover());
    let p = ui.painter();
    let icon = Rect::from_center_size(Pos2::new(r.left() + 6.0, r.center().y), Vec2::new(11.0, 9.0));
    let s = Stroke::new(1.2, theme::ACCENT());
    p.rect_stroke(icon, 1.5, s, StrokeKind::Inside);
    p.line_segment([Pos2::new(icon.center().x, icon.top() + 1.0), Pos2::new(icon.center().x, icon.bottom() - 1.0)], s);
    p.text(Pos2::new(r.left() + 16.0, r.center().y), Align2::LEFT_CENTER, t!("// arbeitsbereiche", "// workspaces"), FontId::monospace(11.0), theme::ACCENT());
}

/// A small heading in capitals, as a section label.
pub fn eyebrow(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(format!("// {}", text.to_lowercase())).monospace().size(11.0).color(theme::TEXT_DIM()));
}

/// A star to mark a favourite. Returns true when clicked.
pub fn star(ui: &mut egui::Ui, rect: Rect, id: egui::Id, on: bool) -> bool {
    let resp = ui.interact(rect, id, Sense::click());
    let col = if on { theme::WARN() } else if resp.hovered() { theme::TEXT() } else { theme::BORDER() };
    let c = rect.center();
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        let rad = if i % 2 == 0 { 7.0 } else { 3.1 };
        pts.push(c + Vec2::new(a.cos() * rad, a.sin() * rad));
    }
    let p = ui.painter();
    if on {
        // A star isn't convex: draw it as triangles from the centre.
        for i in 0..10 {
            p.add(egui::Shape::convex_polygon(vec![c, pts[i], pts[(i + 1) % 10]], col, Stroke::NONE));
        }
    } else {
        p.add(egui::Shape::closed_line(pts, Stroke::new(1.3, col)));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if on { t!("Aus den Favoriten nehmen", "Remove from favorites") } else { t!("Zu den Favoriten", "Add to favorites") }).clicked()
}

/// A plain button with a pictogram drawn by `draw`, for the bars.
pub fn icon_button(ui: &mut egui::Ui, tip: &str, draw: impl FnOnce(&egui::Painter, Pos2, Color32)) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 6.0, theme::SURFACE_HI());
    }
    draw(ui.painter(), r.center(), if resp.hovered() { theme::TEXT() } else { theme::TEXT_DIM() });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip)
}
