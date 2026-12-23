//! The building blocks of version 2's interface: the rail, session tabs, the
//! connection pictograms, chips and switches.

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};

use crate::model::Protocol;
use crate::theme;
use crate::widgets::{Section, nav_icon, protocol_icon};

/// Width of the rail on the left.
pub const RAIL_W: f32 = 92.0;
/// Height of the bar with the session tabs.
pub const TABS_H: f32 = 52.0;
/// Height of the slim bar above a session.
pub const BAR_H: f32 = 46.0;

/// How something is, said by shape and colour together.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Good,
    Attention,
    Broken,
    Unknown,
}

impl State {
    pub fn color(self) -> Color32 {
        match self {
            State::Good => theme::ONLINE(),
            State::Attention => theme::WARN(),
            State::Broken => theme::DANGER(),
            State::Unknown => theme::UNKNOWN(),
        }
    }

    /// The colour of a line of text that goes with the shape.
    pub fn text(self) -> Color32 {
        match self {
            State::Good => theme::ACCENT(),
            State::Attention => theme::WARN(),
            State::Broken => theme::DANGER_TEXT(),
            State::Unknown => theme::TEXT_DIM(),
        }
    }
}

/// The shape of a state: circle with a tick, triangle, octagon with a cross, circle
/// with a dash. `size` is its width.
pub fn state_shape(p: &egui::Painter, c: Pos2, size: f32, s: State) {
    let (r, col, ink) = (size / 2.0, s.color(), theme::BG());
    let st = Stroke::new((size * 0.11).max(1.3), ink);
    let at = |x: f32, y: f32| c + Vec2::new(x * r, y * r);
    match s {
        State::Good => {
            p.circle_filled(c, r, col);
            p.line_segment([at(-0.42, 0.04), at(-0.1, 0.36)], st);
            p.line_segment([at(-0.1, 0.36), at(0.45, -0.3)], st);
        }
        State::Attention => {
            let pts = vec![at(0.0, -1.0), at(1.08, 0.88), at(-1.08, 0.88)];
            p.add(egui::Shape::convex_polygon(pts, col, Stroke::new(1.0, col)));
            p.line_segment([at(0.0, -0.36), at(0.0, 0.3)], st);
            p.circle_filled(at(0.0, 0.6), st.width * 0.62, ink);
        }
        State::Broken => {
            let pts = (0..8)
                .map(|i| {
                    let a = std::f32::consts::PI * (0.125 + i as f32 * 0.25);
                    at(a.cos() * 1.05, a.sin() * 1.05)
                })
                .collect();
            p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
            p.line_segment([at(-0.36, -0.36), at(0.36, 0.36)], st);
            p.line_segment([at(-0.36, 0.36), at(0.36, -0.36)], st);
        }
        State::Unknown => {
            p.circle_filled(c, r, col);
            p.line_segment([at(-0.42, 0.0), at(0.42, 0.0)], st);
        }
    }
}

/// The shape as a piece of a line of text.
pub fn state_mark(ui: &mut egui::Ui, s: State, size: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(size + 2.0, size + 4.0), Sense::hover());
    state_shape(ui.painter(), r.center(), size, s);
}

/// A state in a line: the shape and one plain phrase.
pub fn state_line(ui: &mut egui::Ui, s: State, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        state_mark(ui, s, 15.0);
        ui.add(egui::Label::new(RichText::new(text).small().color(s.text())).wrap());
    });
}

/// How many are in which state, as a ring in parts with the number in the middle.
pub fn segment_ring(ui: &mut egui::Ui, parts: &[(State, usize)], number: &str, size: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let (c, rad, w) = (r.center(), size / 2.0 - 5.0, 7.0);
    let total: usize = parts.iter().map(|x| x.1).sum();
    if total == 0 {
        p.circle_stroke(c, rad, Stroke::new(w, theme::BORDER()));
    } else {
        let used = parts.iter().filter(|x| x.1 > 0).count();
        let gap = if used > 1 { 0.09 } else { 0.0 };
        let mut from = -std::f32::consts::FRAC_PI_2;
        for (s, n) in parts.iter().filter(|x| x.1 > 0) {
            let span = *n as f32 / total as f32 * std::f32::consts::TAU;
            let (a, b) = (from + gap / 2.0, from + span - gap / 2.0);
            let steps = ((b - a).abs() * 24.0).ceil().max(2.0) as usize;
            let pts = (0..=steps)
                .map(|i| {
                    let x = a + (b - a) * i as f32 / steps as f32;
                    c + Vec2::new(x.cos(), x.sin()) * rad
                })
                .collect();
            p.add(egui::Shape::line(pts, Stroke::new(w, s.color())));
            from += span;
        }
    }
    p.text(c, Align2::CENTER_CENTER, number, theme::heavy(size * 0.3), theme::TEXT());
}

/// The first thing on a page: one plain sentence with its shape, below it a quiet line,
/// at the right what there is to do. Yellow and red tint the card.
pub fn situation(ui: &mut egui::Ui, s: State, sentence: &str, line: &str, right: impl FnOnce(&mut egui::Ui)) {
    let (fill, border) = match s {
        State::Attention => (theme::WARN_BG(), theme::WARN_LINE()),
        State::Broken => (theme::DANGER_BG(), theme::DANGER_LINE()),
        _ => (theme::SURFACE(), theme::BORDER()),
    };
    egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, border)).corner_radius(12).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        // As tall as the text was in the last frame: so the mark and the buttons stand
        // in the middle beside it.
        let id = ui.next_auto_id().with("lage");
        let high = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(46.0);
        ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), high.max(34.0)), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            state_mark(ui, s, 24.0);
            // The buttons take their place first; the sentence wraps in what is left.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                right(ui);
                let text = ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(egui::Label::new(RichText::new(sentence).font(theme::heavy(19.0))).wrap());
                    if !line.is_empty() {
                        ui.add(egui::Label::new(RichText::new(line).small().color(theme::TEXT_DIM())).wrap());
                    }
                    ui.min_rect().height()
                });
                if (text.inner - high).abs() > 0.5 {
                    ui.data_mut(|d| d.insert_temp(id, text.inner));
                    ui.ctx().request_repaint();
                }
            });
        });
    });
}

/// An explanation: short ones stand there, long ones show their first sentence and open.
pub fn explain(ui: &mut egui::Ui, text: &str) {
    let dim = |t: &str| RichText::new(t).small().color(theme::TEXT_DIM());
    let cut = text.char_indices().skip(40).find(|(i, c)| (*c == '.' || *c == ':') && text[i + 1..].starts_with(' ')).map(|(i, _)| i + 1);
    let Some(cut) = cut.filter(|_| text.chars().count() > 170) else {
        ui.add(egui::Label::new(dim(text)).wrap());
        return;
    };
    let id = ui.make_persistent_id(("erklaerung", &text[..cut]));
    let open = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    ui.add(egui::Label::new(dim(if open { text } else { text[..cut].trim_end_matches(':') })).wrap());
    if ui.link(RichText::new(if open { t!("Weniger", "Less") } else { t!("Mehr dazu", "More") }).small().color(theme::ACCENT())).clicked() {
        ui.data_mut(|d| d.insert_temp(id, !open));
    }
}

/// How many of a long list are shown: the first `few`, or all once "Weitere" was clicked.
pub fn first_ones(ui: &egui::Ui, key: &str, total: usize, few: usize) -> usize {
    let open = ui.data(|d| d.get_temp::<bool>(egui::Id::unique(("mehr", key))).unwrap_or(false));
    if open || total <= few + 1 { total } else { few }
}

/// The link under such a list.
pub fn more_link(ui: &mut egui::Ui, key: &str, total: usize, few: usize) {
    if total <= few + 1 {
        return;
    }
    let id = egui::Id::unique(("mehr", key));
    let open = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    let text = if open { t!("Weniger zeigen", "Show less").to_string() } else { tf!("Weitere {} zeigen", "Show {} more", total - few) };
    if ui.link(RichText::new(text).small().color(theme::ACCENT())).clicked() {
        ui.data_mut(|d| d.insert_temp(id, !open));
    }
}

/// One of several choices side by side; the chosen one is mint.
pub fn choice(ui: &mut egui::Ui, on: bool, text: &str) -> egui::Response {
    let b = egui::Button::new(RichText::new(text).color(if on { theme::ACCENT() } else { theme::TEXT() }));
    ui.add(if on { b.fill(theme::ACCENT_DARK()).stroke(Stroke::new(1.0, theme::ACCENT().gamma_multiply(0.45))) } else { b.fill(theme::SURFACE()) })
}

/// How a session is doing, in its bar on the dark ground: shape and words; None: under way.
pub fn session_state(ui: &mut egui::Ui, s: Option<State>, text: &str) {
    match s {
        Some(s) => state_mark(ui, s, 18.0),
        None => {
            ui.add(egui::Spinner::new().size(16.0).color(theme::TERM_DIM()));
        }
    }
    ui.label(RichText::new(text).color(theme::TERM_FG()));
}

/// The label in front of an input, all as wide as each other so the inputs line up.
pub fn before(ui: &mut egui::Ui, text: &str) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(172.0, 30.0), Sense::hover());
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, text, FontId::proportional(15.5), theme::TEXT());
}

/// A button that takes something away: red words on the quiet ground.
pub fn danger_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.button(RichText::new(text).color(theme::DANGER_TEXT()))
}

/// An entry of the rail: pictogram above a short name.
pub fn rail_item(ui: &mut egui::Ui, s: Section, name: &str, on: bool, badge: usize, h: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    let p = ui.painter();
    let tile = r.shrink2(Vec2::new(6.0, 1.0));
    if on {
        p.rect_filled(tile, 10.0, theme::ACCENT_DARK());
    } else if resp.hovered() {
        p.rect_filled(tile, 10.0, theme::SURFACE_HI());
    }
    let col = if on { theme::ACCENT() } else if resp.hovered() { theme::TEXT() } else { theme::TEXT_DIM() };
    nav_icon(p, s, Pos2::new(r.center().x, r.center().y - 10.0), col);
    p.text(Pos2::new(r.center().x, r.center().y + 14.0), Align2::CENTER_CENTER, name, FontId::proportional(13.5), col);
    if badge > 0 {
        let c = Pos2::new(r.center().x + 18.0, r.center().y - 18.0);
        let t = if badge > 99 { "99+".to_string() } else { badge.to_string() };
        let g = p.layout_no_wrap(t, theme::heavy(12.0), theme::ON_ACCENT());
        let br = Rect::from_center_size(c, Vec2::new((g.size().x + 9.0).max(18.0), 18.0));
        p.rect_filled(br, 9.0, theme::ACCENT());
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
    let tcol = if active { theme::TEXT() } else { theme::TEXT_DIM() };
    let g = ui.painter().layout_no_wrap(title, FontId::proportional(15.0), tcol);
    let w = 36.0 + g.size().x + 14.0 + if closable { 24.0 } else { 0.0 };
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 36.0), Sense::click());
    let p = ui.painter();
    if active {
        p.rect_filled(r, 10.0, theme::ACCENT_DARK());
        p.rect_stroke(r, 10.0, Stroke::new(1.0, theme::ACCENT().gamma_multiply(0.45)), StrokeKind::Inside);
    } else if resp.hovered() {
        p.rect_filled(r, 10.0, theme::SURFACE_HI());
    }
    let ic = Pos2::new(r.left() + 20.0, r.center().y);
    let icol = if active { theme::ACCENT() } else if live { theme::SYMBOL() } else { theme::UNKNOWN() };
    match mark {
        TabMark::Home => nav_icon(p, Section::Hosts, ic, icol),
        TabMark::Proto(pr) => protocol_icon(p, pr, ic, icol),
        TabMark::Local => protocol_icon(p, Protocol::PowerShell, ic, icol),
    }
    p.galley(Pos2::new(r.left() + 36.0, r.center().y - g.size().y / 2.0), g, tcol);
    let mut closed = false;
    if closable {
        let cr = Rect::from_center_size(Pos2::new(r.right() - 17.0, r.center().y), Vec2::splat(24.0));
        let hover = ui.rect_contains_pointer(cr);
        if hover {
            p.rect_filled(cr, 7.0, theme::SURFACE_HI());
        }
        let s = Stroke::new(1.5, if hover { theme::TEXT() } else { theme::TEXT_DIM() });
        let c = cr.center();
        p.line_segment([c + Vec2::new(-4.0, -4.0), c + Vec2::new(4.0, 4.0)], s);
        p.line_segment([c + Vec2::new(-4.0, 4.0), c + Vec2::new(4.0, -4.0)], s);
        if (resp.clicked() && hover) || resp.middle_clicked() {
            closed = true;
        }
    }
    (resp.on_hover_cursor(egui::CursorIcon::PointingHand), closed)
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
        Protocol::Web => t!("im Browser", "in the browser"),
        Protocol::Smb => t!("ebenfalls im Dateimanager", "also in the file manager"),
        _ => t!("eigenes Fenster", "separate window"),
    }
}

/// A connection pictogram to click: left opens it in a tab, right the other way.
/// Returns Some(false) for a left click, Some(true) for a right click.
pub fn proto_button(ui: &mut egui::Ui, id: egui::Id, rect: Rect, proto: Protocol, hint: &str) -> Option<bool> {
    let resp = ui.interact(rect, id, Sense::click());
    let hot = resp.hovered();
    let p = ui.painter();
    p.rect_filled(rect, 10.0, if hot { theme::ACCENT_DARK() } else { theme::SURFACE_HI() });
    p.rect_stroke(rect, 10.0, Stroke::new(1.0, if hot { theme::ACCENT() } else { theme::BORDER() }), StrokeKind::Inside);
    protocol_icon(p, proto, rect.center(), if hot { theme::ACCENT() } else { theme::SYMBOL() });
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
    p.rect_filled(r, 10.0, theme::SURFACE_HI());
    p.rect_stroke(r, 10.0, Stroke::new(1.0, theme::BORDER()), StrokeKind::Inside);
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
            p.rect_filled(Rect::from_min_max(c + Vec2::new(-4.0, -1.0), c + Vec2::new(4.0, 4.5)), 0.0, theme::SURFACE_HI());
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
    let g = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(14.0), col);
    let (r, _) = ui.allocate_exact_size(Vec2::new(g.size().x + 18.0, 26.0), Sense::hover());
    ui.painter().rect_filled(r, 13.0, theme::SURFACE_HI());
    ui.painter().galley(r.center() - g.size() / 2.0, g, col);
}

/// An on/off switch. Returns true when it was flipped.
pub fn switch(ui: &mut egui::Ui, on: &mut bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(46.0, 26.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool(resp.id, *on);
    let p = ui.painter();
    let track = if *on { theme::ACCENT() } else { theme::BORDER() };
    p.rect_filled(r, 13.0, track);
    let x = egui::lerp((r.left() + 13.0)..=(r.right() - 13.0), t);
    p.circle_filled(Pos2::new(x, r.center().y), 9.5, if *on { theme::ON_ACCENT() } else { theme::TEXT_DIM() });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// A box to tick, filled in the accent colour when on.
pub fn check(ui: &mut egui::Ui, on: &mut bool, text: impl Into<egui::WidgetText>) -> egui::Response {
    mark_choice(ui, on, text.into(), false)
}

/// One of several, only one of which can be on.
pub fn radio<T: PartialEq>(ui: &mut egui::Ui, now: &mut T, this: T, text: impl Into<egui::WidgetText>) -> egui::Response {
    let mut on = *now == this;
    let r = mark_choice(ui, &mut on, text.into(), true);
    if r.changed() {
        *now = this;
    }
    r
}

fn mark_choice(ui: &mut egui::Ui, on: &mut bool, text: egui::WidgetText, round: bool) -> egui::Response {
    const BOX: f32 = 20.0;
    let font = egui::TextStyle::Body;
    let g = text.into_galley(ui, None, (ui.available_width() - BOX - 9.0).max(40.0), font);
    let size = Vec2::new(BOX + 9.0 + g.size().x, g.size().y.max(BOX).max(28.0));
    let (r, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() && !(round && *on) {
        *on = !*on;
        resp.mark_changed();
    }
    let (state, enabled) = (*on, ui.is_enabled());
    resp.widget_info(|| egui::WidgetInfo::selected(if round { egui::WidgetType::RadioButton } else { egui::WidgetType::CheckBox }, enabled, state, g.text()));
    let b = Rect::from_center_size(Pos2::new(r.left() + BOX / 2.0, r.center().y), Vec2::splat(BOX));
    let rounding = if round { BOX / 2.0 } else { 6.0 };
    let p = ui.painter();
    if *on {
        p.rect_filled(b, rounding, theme::ACCENT());
        if round {
            p.circle_filled(b.center(), 4.0, theme::ON_ACCENT());
        } else {
            let c = b.center();
            p.add(egui::Shape::line(vec![c + Vec2::new(-4.6, 0.4), c + Vec2::new(-1.4, 3.6), c + Vec2::new(4.8, -3.4)], Stroke::new(2.2, theme::ON_ACCENT())));
        }
    } else {
        p.rect_filled(b, rounding, theme::BG());
        p.rect_stroke(b, rounding, Stroke::new(1.5, if resp.hovered() || resp.has_focus() { theme::TEXT() } else { theme::UNKNOWN() }), StrokeKind::Inside);
    }
    p.galley(Pos2::new(b.right() + 9.0, r.center().y - g.size().y / 2.0), g, theme::TEXT());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A dialog over the darkened window, with room around its content. What is taller than
/// the window scrolls inside it.
pub fn modal<R>(ctx: &egui::Context, id: &'static str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let high = (ctx.content_rect().height() - 24.0 - 2.0 * 22.0).max(160.0);
    egui::Modal::new(egui::Id::unique(id))
        .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(22)).corner_radius(14))
        .show(ctx, |ui| egui::ScrollArea::vertical().id_salt(id).max_height(high).min_scrolled_height(high).show(ui, add).inner)
        .inner
}

/// What stands in front of a row of the filter column.
#[derive(Clone, Copy)]
pub enum RowMark {
    None,
    Proto(Protocol),
    State(State),
}

/// A row of the filter column: name left, number right.
pub fn filter_row(ui: &mut egui::Ui, text: &str, count: usize, on: bool, mark: RowMark) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    let p = ui.painter();
    if on {
        p.rect_filled(r, 10.0, theme::ACCENT_DARK());
    } else if resp.hovered() {
        p.rect_filled(r, 10.0, theme::SURFACE_HI());
    }
    let col = if on { theme::ACCENT() } else { theme::TEXT() };
    let mut x = r.left() + 11.0;
    match mark {
        RowMark::None => {}
        RowMark::Proto(pr) => {
            protocol_icon(p, pr, Pos2::new(x + 8.0, r.center().y), if on { theme::ACCENT() } else { theme::TEXT_DIM() });
            x += 26.0;
        }
        RowMark::State(s) => {
            state_shape(p, Pos2::new(x + 8.0, r.center().y), 15.0, s);
            x += 26.0;
        }
    }
    let shown = crate::widgets::fit(ui, text, FontId::proportional(15.5), r.right() - x - 38.0);
    let cut = shown != text;
    p.text(Pos2::new(x, r.center().y), Align2::LEFT_CENTER, shown, FontId::proportional(15.5), col);
    p.text(Pos2::new(r.right() - 11.0, r.center().y), Align2::RIGHT_CENTER, count.to_string(), FontId::proportional(14.0), theme::TEXT_DIM());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if cut { resp.on_hover_text(text) } else { resp }
}

/// The mark of a workspace: a window cut in two.
pub fn split_mark(p: &egui::Painter, c: Pos2, col: Color32) {
    let icon = Rect::from_center_size(c, Vec2::new(17.0, 13.0));
    let s = Stroke::new(1.6, col);
    p.rect_stroke(icon, 2.5, s, StrokeKind::Middle);
    p.line_segment([icon.center_top(), icon.center_bottom()], s);
}

/// A workspace in the side bar, as on the iPad: a split-window mark and the name, its
/// two sides below – so it is not taken for a group of hosts.
pub fn workspace_row(ui: &mut egui::Ui, name: &str, sides: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 52.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, 10.0, theme::SURFACE_HI());
    }
    split_mark(p, Pos2::new(r.left() + 19.0, r.center().y), theme::SYMBOL());
    let x = r.left() + 37.0;
    let w = r.right() - x - 8.0;
    let shown = crate::widgets::fit(ui, name, FontId::proportional(15.5), w);
    p.text(Pos2::new(x, r.center().y - 10.0), Align2::LEFT_CENTER, shown, FontId::proportional(15.5), theme::TEXT());
    let below = crate::widgets::fit(ui, sides, FontId::proportional(13.5), w);
    p.text(Pos2::new(x, r.center().y + 11.0), Align2::LEFT_CENTER, below, FontId::proportional(13.5), theme::TEXT_DIM());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The heading of a part of a page, in plain words.
pub fn eyebrow(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::heavy(15.5)).color(theme::TEXT()));
}

/// A star to mark a favourite. Returns true when clicked.
pub fn star(ui: &mut egui::Ui, rect: Rect, id: egui::Id, on: bool) -> bool {
    let resp = ui.interact(rect, id, Sense::click());
    let col = if on { theme::ACCENT() } else if resp.hovered() { theme::TEXT() } else { theme::UNKNOWN() };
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
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 10.0, theme::SURFACE_HI());
    }
    draw(ui.painter(), r.center(), if resp.hovered() { theme::TEXT() } else { theme::TEXT_DIM() });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip)
}
