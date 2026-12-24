//! The host page: on the left what to show (favourites, groups, kinds of connection,
//! tags), in the middle the hosts as a list or as tiles with their connection
//! pictograms, on the right everything about the chosen host.

use eframe::egui::{self, Align, Align2, FontId, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};

use crate::app::{App, Confirm};
use crate::awake::Then;
use crate::kit::{self, RowMark};
use crate::model::{self, Host, Protocol};
use crate::theme;
use crate::widgets::{accent_button, empty_state, fit, protocol_icon};

/// Widths of the column on the left, the details on the right, and the least the list
/// in the middle needs.
const FILTER_W: f32 = 236.0;
const DETAILS_W: f32 = 372.0;
const LIST_MIN: f32 = 500.0;
/// Size of a connection's pictogram and the gap between two.
const PIC: f32 = 38.0;
const GAP: f32 = 7.0;

#[derive(Clone, Default, PartialEq)]
pub enum HostFilter {
    #[default]
    All,
    Favorites,
    Recent,
    Group(String),
    NoGroup,
    Proto(Protocol),
    Tag(String),
    /// The hosts that stand for a machine that is in the list more than once; their
    /// ids, brought up to date every frame.
    Duplicates(Vec<u64>),
}

impl HostFilter {
    fn title(&self) -> String {
        match self {
            HostFilter::All => t!("Alle Hosts", "All hosts").into(),
            HostFilter::Favorites => t!("Favoriten", "Favorites").into(),
            HostFilter::Recent => t!("Zuletzt verbunden", "Recently connected").into(),
            HostFilter::Group(g) => g.clone(),
            HostFilter::NoGroup => t!("Ohne Gruppe", "No group").into(),
            HostFilter::Proto(p) => p.name().to_string(),
            HostFilter::Tag(t) => format!("#{t}"),
            HostFilter::Duplicates(_) => t!("Mehrfach eingetragen", "Entered multiple times").into(),
        }
    }

    /// As the column on the left has room for it: „VNC“ for „VNC / Bildschirmfreigabe“.
    fn short(&self) -> String {
        let t = self.title();
        match self {
            HostFilter::Proto(_) => t.split(['(', '/']).next().unwrap_or(&t).trim().to_string(),
            _ => t,
        }
    }

    fn keeps(&self, h: &Host) -> bool {
        match self {
            HostFilter::All => true,
            HostFilter::Favorites => h.favorite,
            HostFilter::Recent => h.last_connected > 0,
            HostFilter::Group(g) => h.group.trim() == g,
            HostFilter::NoGroup => h.group.trim().is_empty(),
            HostFilter::Proto(p) => h.has(*p),
            HostFilter::Tag(t) => h.tag_list().iter().any(|x| x.eq_ignore_ascii_case(t)),
            HostFilter::Duplicates(ids) => ids.contains(&h.id),
        }
    }
}

/// What a click in the page asks for; carried out after drawing.
enum Act {
    Select(u64),
    Open(u64, Protocol, bool),
    OpenWeb(u64, usize, bool),
    Default(u64),
    Files(u64, Protocol),
    CheckRustDesk(u64),
    Check(u64),
    TeamViewerWeb(u64),
    TeamViewerLink(u64),
    Wake(u64),
    /// Wake it, wait until it answers, then open its first kind of connection.
    WakeConnect(u64),
    Sleep(u64),
    Edit(u64),
    Duplicate(u64),
    Delete(u64),
    Favorite(u64),
    InstallKey(u64, String),
    New,
}

/// The line under a host's name: who and where.
fn where_line(h: &Host) -> String {
    let user = if h.ssh { h.username.trim() } else { h.windows_login() };
    let addr = h.address.trim();
    match (user.is_empty(), addr.is_empty()) {
        (false, false) => format!("{user}@{addr}"),
        (true, false) => addr.to_string(),
        _ => h.rustdesk_id.trim().to_string(),
    }
}

/// What a connection of this kind goes to, for hints and the detail panel.
fn target_of(h: &Host, p: Protocol) -> String {
    let addr = h.address.trim();
    let port = |p: u16, std: u16| if p == 0 || p == std { String::new() } else { format!(":{p}") };
    match p {
        Protocol::Ssh => format!("{}{}", h.target(), port(h.port, 22)),
        Protocol::Rdp => format!("{addr}{}", port(h.rdp_port, 3389)),
        Protocol::Vnc => format!("{addr}{}", port(h.vnc_port, 5900)),
        Protocol::RustDesk => h.rustdesk_target(),
        // The link itself is not shown: it can carry the session's token.
        Protocol::TeamViewer => match (h.teamviewer_id.trim(), model::teamviewer_link(&h.teamviewer_link)) {
            ("", Some(_)) => t!("Sitzungslink", "Session link").to_string(),
            (id, _) => id.to_string(),
        },
        Protocol::PowerShell => format!("{}{}", if h.windows_login().is_empty() { String::new() } else { format!("{}@", h.windows_login()) }, addr),
        Protocol::Web => h.web.first().map(|w| w.display_name()).unwrap_or_default(),
        Protocol::Smb => h.smb_unc(addr),
    }
}

impl App {
    pub(crate) fn new_host(&mut self) {
        let id = self.vault.new_id();
        let group = match &self.filter {
            HostFilter::Group(g) => g.clone(),
            _ => String::new(),
        };
        self.editor = Some((Host { id, port: 22, group, ..Default::default() }, true));
        self.editor_page = Default::default();
    }

    pub(crate) fn hosts_page(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.reach.watch(&ctx, &self.vault.hosts, self.demo);
        let mut act: Option<Act> = None;
        // The machines that are in the list more than once. Names from .ssh/config are
        // asked about in the background; until then a name stands for itself.
        let unknown: Vec<String> = self.vault.hosts.iter().map(|h| h.address.trim().to_string()).filter(|a| crate::reach::real_address_known(a).is_none()).collect();
        if !self.demo {
            crate::reach::resolve_in_background(&ctx, unknown);
        }
        self.duplicates = model::duplicate_hosts(&self.vault.hosts, &|a| crate::reach::real_address_known(a).unwrap_or_else(|| a.trim().to_string()));
        let twice: Vec<u64> = self.duplicates.iter().flat_map(|g| g.1.iter().copied()).collect();
        if let HostFilter::Duplicates(ids) = &mut self.filter {
            if twice.is_empty() {
                // The last one was tidied away: back to the whole list.
                self.filter = HostFilter::All;
            } else {
                *ids = twice.clone();
            }
        }
        // The list keeps the room it needs: in a narrow window the column on the left goes
        // into a button, in a very narrow one the details take the place of the list.
        let room = ui.available_width();
        let chosen = if self.vault.details_hidden { None } else { self.selected.and_then(|id| self.vault.host(id)).cloned() };
        let details_w = if chosen.is_some() { DETAILS_W } else { 0.0 };
        let column = room >= FILTER_W + LIST_MIN + details_w;
        if column {
            egui::Panel::left("host_filter")
                .resizable(false)
                .exact_size(FILTER_W)
                .frame(egui::Frame::new().fill(theme::SIDEBAR()).inner_margin(Margin::symmetric(10, 14)))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.filter_column(ui, &twice));
                });
        }
        match chosen {
            Some(h) if room < LIST_MIN + DETAILS_W => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::BG()).inner_margin(Margin::same(18)))
                    .show(ui, |ui| self.details_panel(ui, &h, &mut act));
            }
            chosen => {
                if let Some(h) = chosen {
                    egui::Panel::right("host_details")
                        .resizable(false)
                        .exact_size(DETAILS_W)
                        .frame(egui::Frame::new().fill(theme::SURFACE()).inner_margin(Margin::same(18)))
                        .show(ui, |ui| self.details_panel(ui, &h, &mut act));
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::BG()).inner_margin(Margin { left: 22, right: 22, top: 16, bottom: 0 }))
                    .show(ui, |ui| self.host_list(ui, &mut act, (!column).then_some(&twice)));
            }
        }
        if let Some(a) = act {
            self.do_act(&ctx, a);
        }
    }

    fn do_act(&mut self, ctx: &egui::Context, a: Act) {
        match a {
            Act::Select(id) => self.selected = if self.selected == Some(id) && self.vault.details_hidden { None } else { Some(id) },
            Act::Open(id, p, alt) => {
                self.selected = Some(id);
                self.open_or_wake(ctx, id, Then::Open(p, alt));
            }
            Act::OpenWeb(id, n, alt) => {
                self.selected = Some(id);
                self.open_or_wake(ctx, id, Then::Web(n, alt));
            }
            Act::Default(id) => {
                self.selected = Some(id);
                match self.vault.host(id).and_then(|h| h.protocols().first().copied()) {
                    Some(p) => self.open_or_wake(ctx, id, if p == Protocol::Web { Then::Web(0, false) } else { Then::Open(p, false) }),
                    None => self.toast(ctx, t!("Für diesen Host ist noch keine Verbindung eingerichtet", "No connection has been set up for this host yet")),
                }
            }
            Act::Files(id, p) => self.open_or_wake(ctx, id, Then::Files(p)),
            Act::CheckRustDesk(id) => self.start_rustdesk_check(ctx, id),
            Act::Check(id) => {
                self.with_passwords(ctx, &[(id, Protocol::Ssh)], move |app, ctx| {
                    if let Some(h) = app.host_to_open(id) {
                        app.check = Some(crate::check::start(ctx, h, app.demo));
                    }
                });
            }
            Act::TeamViewerWeb(id) => self.connect_teamviewer_web(ctx, id),
            Act::TeamViewerLink(id) => self.connect_teamviewer_link(ctx, id),
            Act::Wake(id) => self.wake_host(ctx, id),
            Act::WakeConnect(id) => {
                self.selected = Some(id);
                if let Some(then) = self.vault.host(id).and_then(crate::awake::first) {
                    self.wake_and(ctx, id, then);
                }
            }
            Act::Sleep(id) => self.confirm = Some(Confirm::Sleep(id, false)),
            Act::Edit(id) => {
                self.selected = Some(id);
                self.editor = self.vault.host(id).cloned().map(|h| (h, false));
                self.editor_page = Default::default();
            }
            Act::Duplicate(id) => {
                if let Some(mut h) = self.vault.host(id).cloned() {
                    h.id = self.vault.new_id();
                    let names: Vec<&str> = self.vault.hosts.iter().map(|x| x.display_name()).collect();
                    h.label = model::copy_name(h.display_name(), &names);
                    h.last_connected = 0;
                    self.editor = Some((h, true));
                    self.editor_page = Default::default();
                }
            }
            Act::Delete(id) => self.confirm = Some(Confirm::DeleteHost(id)),
            Act::Favorite(id) => {
                if let Some(h) = self.vault.hosts.iter_mut().find(|h| h.id == id) {
                    h.favorite = !h.favorite;
                    self.dirty = true;
                }
            }
            Act::InstallKey(id, public) => {
                if self.demo {
                    self.toast(ctx, t!("In der Vorschau nicht verfügbar", "Not available in demo mode"));
                } else {
                    self.install_key_on(ctx, id, &public);
                }
            }
            Act::New => self.new_host(),
        }
    }

    /// Opens it – or, if the list just found the machine silent and knows how to wake it,
    /// wakes it first.
    fn open_or_wake(&mut self, ctx: &egui::Context, id: u64, then: Then) {
        if self.should_wake(id) {
            return self.wake_and(ctx, id, then);
        }
        match then {
            Then::Open(p, alt) => self.open_protocol(ctx, id, p, alt),
            Then::Web(n, alt) => self.connect_web(ctx, id, n, alt),
            Then::Files(p) => self.open_host_files(ctx, id, p),
        }
    }

    pub(crate) fn open_host_files(&mut self, ctx: &egui::Context, id: u64, p: Protocol) {
        match p {
            Protocol::RustDesk => self.connect_rustdesk(ctx, id, true, true),
            Protocol::TeamViewer => self.connect_teamviewer(ctx, id, true, true),
            _ => self.open_files(ctx, id),
        }
    }

    // ── Left: what to show ──────────────────────────────────────────────

    fn filter_column(&mut self, ui: &mut egui::Ui, twice: &[u64]) {
        let hosts = &self.vault.hosts;
        let count = |f: &HostFilter| hosts.iter().filter(|h| f.keeps(h)).count();
        let groups = self.vault.groups();
        let mut tags: Vec<(String, usize)> = Vec::new();
        for h in hosts {
            for t in h.tag_list() {
                match tags.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(&t)) {
                    Some(e) => e.1 += 1,
                    None => tags.push((t, 1)),
                }
            }
        }
        tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
        let mut pick: Option<HostFilter> = None;
        // Each workspace with its two sides in words ("Docker 2 · SSH | Docker 2 · Portainer").
        let side = |pane: &model::Pane| -> String {
            let Some(h) = self.vault.host(pane.host_id) else { return "–".into() };
            let what = match model::Protocol::from_key(&pane.kind) {
                Some(model::Protocol::Web) => match pane.web_page(h) {
                    model::WebPage::Found(i) => h.web[i].display_name(),
                    model::WebPage::Gone => t!("Webseite fehlt", "Web page missing").into(),
                    model::WebPage::Unclear => t!("Webseite nicht eindeutig", "Web page unclear").into(),
                },
                Some(p) => p.name().to_string(),
                None => "–".into(),
            };
            format!("{} · {what}", h.display_name())
        };
        let workspaces: Vec<(u64, String, String)> =
            self.vault.workspaces.iter().map(|w| (w.id, w.name.clone(), format!("{} | {}", side(&w.left), side(&w.right)))).collect();
        let (mut ws_open, mut ws_edit, mut ws_new) = (None, None, false);
        {
            {
                {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let mut row = |ui: &mut egui::Ui, f: HostFilter, mark: RowMark| {
                        let n = count(&f);
                        if kit::filter_row(ui, &f.short(), n, self.filter == f, mark).clicked() {
                            pick = Some(f);
                        }
                    };
                    row(ui, HostFilter::All, RowMark::None);
                    row(ui, HostFilter::Favorites, RowMark::None);
                    row(ui, HostFilter::Recent, RowMark::None);
                    if !twice.is_empty() {
                        row(ui, HostFilter::Duplicates(twice.to_vec()), RowMark::State(kit::State::Attention));
                    }
                    ui.add_space(16.0);
                    kit::eyebrow(ui, t!("Arbeitsbereiche", "Workspaces"));
                    ui.add_space(3.0);
                    for (id, name, sides) in &workspaces {
                        // As on the iPad: a mark of its own, not taken for a group of hosts.
                        let r = kit::workspace_row(ui, name, sides)
                            .on_hover_text(tf!("Öffnet 2 Verbindungen nebeneinander: {sides}\nRechtsklick: bearbeiten", "Opens 2 connections side by side: {sides}\nRight-click: edit"));
                        if r.clicked() {
                            ws_open = Some(*id);
                        }
                        r.context_menu(|ui| {
                            if ui.button(t!("Öffnen", "Open")).clicked() {
                                ws_open = Some(*id);
                                ui.close();
                            }
                            if ui.button(t!("Bearbeiten …", "Edit …")).clicked() {
                                ws_edit = Some(*id);
                                ui.close();
                            }
                        });
                    }
                    if ui.add(egui::Button::new(RichText::new(t!("+  Arbeitsbereich", "+  Workspace")).color(theme::ACCENT())).frame(false)).on_hover_text(t!("Zwei Verbindungen nebeneinander unter einem Namen", "Two connections side by side under one name")).clicked() {
                        ws_new = true;
                    }
                    ui.add_space(16.0);
                    kit::eyebrow(ui, t!("Gruppen", "Groups"));
                    ui.add_space(3.0);
                    for g in &groups {
                        row(ui, HostFilter::Group(g.clone()), RowMark::None);
                    }
                    if hosts.iter().any(|h| h.group.trim().is_empty()) && !groups.is_empty() {
                        row(ui, HostFilter::NoGroup, RowMark::None);
                    }
                    if groups.is_empty() {
                        ui.label(RichText::new(t!("Noch keine Gruppen – im Host eintragen", "No groups yet – enter one in the host")).small().color(theme::TEXT_DIM()));
                    }
                    ui.add_space(16.0);
                    kit::eyebrow(ui, t!("Verbindungsart", "Connection type"));
                    ui.add_space(3.0);
                    for p in Protocol::ALL {
                        if hosts.iter().any(|h| h.has(p)) {
                            row(ui, HostFilter::Proto(p), RowMark::Proto(p));
                        }
                    }
                    if !tags.is_empty() {
                        ui.add_space(16.0);
                        kit::eyebrow(ui, "Tags");
                        ui.add_space(3.0);
                        // The most used ones first; every tag can be reached.
                        let shown = kit::first_ones(ui, "alle_tags", tags.len(), 6);
                        for (t, _) in tags.iter().take(shown) {
                            row(ui, HostFilter::Tag(t.clone()), RowMark::None);
                        }
                        kit::more_link(ui, "alle_tags", tags.len(), 6);
                    }
                }
            }
        }
        if let Some(f) = pick {
            self.filter = f;
        }
        let ctx = ui.ctx().clone();
        if let Some(id) = ws_open {
            self.open_workspace(&ctx, id);
        }
        if let Some(id) = ws_edit {
            self.ws_edit = self.vault.workspaces.iter().find(|w| w.id == id).cloned();
        }
        if ws_new {
            self.ws_edit = Some(model::Workspace::default());
        }
    }

    // ── Middle: the hosts ───────────────────────────────────────────────

    fn host_list(&mut self, ui: &mut egui::Ui, act: &mut Option<Act>, filter_button: Option<&Vec<u64>>) {
        let ctx = ui.ctx().clone();
        let tiles = self.vault.host_layout == "kacheln";
        // Head: what is shown and the one main button; below it searching and the view.
        ui.horizontal(|ui| {
            let n = self.vault.hosts.iter().filter(|h| self.filter.keeps(h) && model::host_matches(h, &self.search)).count();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if accent_button(ui, t!("+  Neuer Host", "+  New host")).on_hover_text(crate::kit::shortcut("N")).clicked() {
                    *act = Some(Act::New);
                }
                let details = !self.vault.details_hidden;
                if kit::choice(ui, details, "Details").on_hover_text(t!("Den Bereich rechts mit allem zum gewählten Host ein- oder ausblenden", "Show or hide the pane on the right with everything about the selected host")).clicked() {
                    self.vault.details_hidden = details;
                    self.dirty = true;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if let Some(twice) = filter_button {
                        let b = ui.button(format!("{}  ▾", fit(ui, &self.filter.title(), FontId::proportional(15.5), (ui.available_width() - 90.0).max(60.0)))).on_hover_text(t!("Ansicht, Arbeitsbereiche, Gruppen, Verbindungsart, Tags", "View, workspaces, groups, connection type, tags"));
                        egui::Popup::menu(&b).show(|ui| {
                            ui.set_width(FILTER_W);
                            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() - 190.0).show(ui, |ui| self.filter_column(ui, twice));
                        });
                    } else {
                        let title = fit(ui, &self.filter.title(), theme::heavy(26.0), (ui.available_width() - 40.0).max(60.0));
                        ui.label(RichText::new(title).font(theme::heavy(26.0)));
                    }
                    ui.label(RichText::new(n.to_string()).color(theme::TEXT_DIM()));
                });
            });
        });
        ui.add_space(8.0);
        if self.check_all.is_none() {
            self.hosts_situation(ui);
        }
        // One line for searching and for a quick connection.
        let quick = model::parse_quick(&self.search);
        let any_match = self.vault.hosts.iter().any(|h| model::host_matches(h, &self.search));
        let can_quick = !self.search.trim().is_empty() && !any_match && !quick.address.is_empty();
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut go = false;
                if can_quick {
                    go = accent_button(ui, t!("Per SSH verbinden", "Connect via SSH")).clicked();
                } else if !self.vault.hosts.is_empty() && self.check_all.is_none() {
                    for (key, label, tip) in [("kacheln", t!("Kacheln", "Tiles"), t!("Hosts als Kacheln", "Hosts as tiles")), ("", t!("Liste", "List"), t!("Hosts als Liste", "Hosts as list"))] {
                        let on = (key == "kacheln") == tiles;
                        if kit::choice(ui, on, label).on_hover_text(tip).clicked() && !on {
                            self.vault.host_layout = key.to_string();
                            self.dirty = true;
                        }
                    }
                    self.host_sort_menu(ui);
                }
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text(t!("Suchen – oder benutzer@adresse", "Search – or user@address"))
                        .desired_width(ui.available_width())
                        .margin(Margin::symmetric(12, 8)),
                );
                if self.focus_search {
                    self.focus_search = false;
                    r.request_focus();
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                r.on_hover_text(t!("Sucht in Name, Adresse, Gruppe, Tag und Notiz. Mit benutzer@adresse entsteht eine Schnellverbindung per SSH.", "Searches name, address, group, tag and note. user@address makes a quick connection over SSH."));
                if can_quick && (go || enter) {
                    self.quick = self.search.clone();
                    self.search.clear();
                    self.quick_connect(&ctx);
                }
            });
        });
        ui.add_space(12.0);

        if self.check_all.is_some() {
            self.check_all_list(ui);
            return;
        }
        if self.vault.hosts.is_empty() {
            empty_state(ui, t!("Noch keine Hosts", "No hosts yet"), t!("Mit „Neuer Host“ einen Rechner anlegen und eintragen, wie er zu erreichen ist: SSH, Remotedesktop, VNC, RustDesk, TeamViewer oder seine Weboberfläche.", "Use “New host” to create a computer and enter how to reach it: SSH, Remote Desktop, VNC, RustDesk, TeamViewer or its web interface."));
            return;
        }
        let mut shown: Vec<Host> =
            self.vault.hosts.iter().filter(|h| self.filter.keeps(h) && model::host_matches(h, &self.search)).cloned().collect();
        if shown.is_empty() {
            empty_state(ui, t!("Keine Treffer", "No results"), if can_quick { t!("Enter verbindet per SSH mit der eingegebenen Adresse.", "Enter connects over SSH to the address you typed.") } else { t!("Anderen Suchbegriff oder eine andere Ansicht links wählen.", "Choose a different search term or another view on the left.") });
            return;
        }
        if self.filter == HostFilter::Recent {
            shown.sort_by_key(|h| std::cmp::Reverse(h.last_connected));
        } else {
            model::sort_hosts(&mut shown, &self.vault.list_sort);
        }
        // Grouped by their group, unless one group (or the recent ones) is shown anyway.
        let grouped = matches!(self.filter, HostFilter::All | HostFilter::Favorites | HostFilter::Proto(_) | HostFilter::Tag(_));
        let mut blocks: Vec<(String, Vec<Host>)> = Vec::new();
        if grouped {
            let mut names: Vec<String> = Vec::new();
            for h in &shown {
                let g = h.group.trim().to_string();
                if !names.contains(&g) {
                    names.push(g);
                }
            }
            names.sort_by(|a, b| match (a.is_empty(), b.is_empty()) {
                (true, false) => std::cmp::Ordering::Greater,
                (false, true) => std::cmp::Ordering::Less,
                _ => model::natural_cmp(a, b),
            });
            let single = names.len() == 1 && names[0].is_empty();
            for g in names {
                let hs: Vec<Host> = shown.iter().filter(|h| h.group.trim() == g).cloned().collect();
                let title = if single { String::new() } else if g.is_empty() { t!("Ohne Gruppe", "No group").to_string() } else { g };
                blocks.push((title, hs));
            }
        } else if matches!(self.filter, HostFilter::Duplicates(_)) {
            // One block per machine, under the address its entries share.
            for (address, ids) in &self.duplicates {
                let hs: Vec<Host> = shown.iter().filter(|h| ids.contains(&h.id)).cloned().collect();
                if !hs.is_empty() {
                    blocks.push((address.clone(), hs));
                }
            }
        } else {
            blocks.push((String::new(), shown));
        }
        let keys: Vec<(String, String)> = self.keys.iter().map(|k| (k.name.clone(), k.public.clone())).collect();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (title, hosts) in &blocks {
                if !title.is_empty() {
                    ui.horizontal(|ui| {
                        kit::eyebrow(ui, title);
                        ui.label(RichText::new(hosts.len().to_string()).small().color(theme::TEXT_DIM()));
                    });
                    ui.add_space(2.0);
                }
                if tiles {
                    let w = crate::widgets::card_width(ui.available_width(), 290.0, 10.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                        for h in hosts {
                            self.host_tile(ui, h, w, &keys, act);
                        }
                    });
                } else {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for h in hosts {
                        self.host_row(ui, h, &keys, act);
                    }
                }
                ui.add_space(16.0);
            }
        });
    }

    /// The first line of the page: do the hosts answer? Which ones don't, by name.
    fn hosts_situation(&mut self, ui: &mut egui::Ui) {
        let total = self.vault.hosts.len();
        if total == 0 {
            return;
        }
        let (mut up, mut down) = (0, Vec::new());
        for h in &self.vault.hosts {
            match self.reach.status(h.id) {
                Some(true) => up += 1,
                Some(false) => down.push(h.display_name().to_string()),
                None => {}
            }
        }
        let open = total - up - down.len();
        let mut line: Vec<String> = Vec::new();
        let (state, sentence) = match down.len() {
            0 if up == 0 => (kit::State::Unknown, if total == 1 { t!("1 Host bereit", "1 host ready").to_string() } else { tf!("{total} Hosts bereit", "{total} hosts ready") }),
            0 if open == 0 => (kit::State::Good, if total == 1 { t!("Der Host antwortet", "The host responds").to_string() } else { tf!("Alle {total} Hosts antworten", "All {total} hosts respond") }),
            0 => (kit::State::Good, tf!("{up} von {total} Hosts antworten", "{up} of {total} hosts respond")),
            1 => (kit::State::Attention, tf!("„{}“ antwortet nicht", "“{}” does not respond", down[0])),
            n => (kit::State::Attention, tf!("{n} Hosts antworten nicht", "{n} hosts do not respond")),
        };
        if down.len() > 1 {
            let mut names = down.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
            if down.len() > 3 {
                names.push_str(&tf!(" und {} weitere", " and {} more", down.len() - 3));
            }
            line.push(names);
        }
        if !down.is_empty() && up > 0 {
            line.push(tf!("{up} antworten", "{up} respond"));
        }
        if open > 0 {
            line.push(if up + down.len() == 0 { t!("Noch nicht geprüft", "Not checked yet").to_string() } else { tf!("{open} nicht geprüft", "{open} not checked") });
        }
        let ctx = ui.ctx().clone();
        let mut check = false;
        kit::situation(ui, state, &sentence, &line.join(" · "), |ui| {
            check = ui
                .button(t!("Alle prüfen", "Check all"))
                .on_hover_text(t!("Prüft alle hier gezeigten Hosts auf einmal: Adresse, Ports, SSH-Anmeldung, Webseiten. Es wird nichts verändert.", "Checks all hosts shown here at once: address, ports, SSH login, web pages. Nothing is changed."))
                .clicked();
        });
        ui.add_space(10.0);
        if check {
            self.start_check_all(&ctx);
        }
    }

    /// "Alle prüfen": the hosts the list shows right now are checked at once.
    fn start_check_all(&mut self, ctx: &egui::Context) {
        let hosts: Vec<Host> = self.vault.hosts.iter().filter(|h| self.filter.keeps(h) && model::host_matches(h, &self.search)).cloned().collect();
        if hosts.is_empty() {
            self.toast(ctx, t!("Hier ist kein Host zu prüfen", "There is no host to check here"));
            return;
        }
        let ssh: Vec<_> = hosts.iter().map(|h| (h.id, Protocol::Ssh)).collect();
        self.with_passwords(ctx, &ssh, move |app, ctx| {
            let c = ctx.clone();
            let hosts = hosts.iter().map(crate::vaultwarden::filled).collect();
            app.check_all = Some(crate::check::Batch::start(hosts, app.demo, std::sync::Arc::new(move || c.request_repaint())));
        });
    }

    /// The reports of "Alle prüfen" in place of the host list: one row per host with
    /// what its check came to; a click shows the lines.
    fn check_all_list(&mut self, ui: &mut egui::Ui) {
        use crate::check::{Mark, Report};
        let ctx = ui.ctx().clone();
        let Some(batch) = &self.check_all else { return };
        let counts = batch.counts();
        let done = counts.running == 0;
        let (mut problems_only, mut open) = (batch.problems_only, batch.open);
        // One row per host that is still there and matches the search line.
        let mut rows: Vec<(Host, Report, std::sync::Arc<std::sync::Mutex<Report>>)> = batch
            .reports
            .iter()
            .filter_map(|r| {
                let report = r.lock().unwrap().clone();
                self.vault.host(report.host_id).filter(|h| model::host_matches(h, &self.search)).cloned().map(|h| (h, report, r.clone()))
            })
            .collect();
        // While it runs the rows stay where they are; then what needs a look comes first.
        let rank = |r: &Report| match r.verdict().mark {
            Mark::Fail => 0,
            Mark::Warn => 1,
            Mark::Ok => 2,
            Mark::Info => 3,
        };
        rows.sort_by(|a, b| {
            let by_rank = if done { rank(&a.1).cmp(&rank(&b.1)) } else { std::cmp::Ordering::Equal };
            by_rank.then_with(|| model::natural_cmp(a.0.display_name(), b.0.display_name()))
        });
        let (mut again, mut close) = (false, false);
        let (state, sentence) = if !done {
            (kit::State::Unknown, tf!("{} von {} Hosts geprüft", "{} of {} hosts checked", batch.reports.len() - counts.running, batch.reports.len()))
        } else if counts.fail == 1 {
            (kit::State::Broken, t!("1 Host ist nicht in Ordnung", "1 host is not OK").to_string())
        } else if counts.fail > 1 {
            (kit::State::Broken, tf!("{} Hosts sind nicht in Ordnung", "{} hosts are not OK", counts.fail))
        } else if counts.warn > 0 {
            (kit::State::Attention, if counts.warn == 1 { t!("1 Host hat einen Hinweis", "1 host has a note").to_string() } else { tf!("{} Hosts haben einen Hinweis", "{} hosts have a note", counts.warn) })
        } else if counts.ok > 0 {
            (kit::State::Good, t!("Alles in Ordnung", "Everything is OK").to_string())
        } else {
            (kit::State::Unknown, t!("Nichts zu prüfen", "Nothing to check").to_string())
        };
        let parts = [(kit::State::Good, counts.ok), (kit::State::Attention, counts.warn), (kit::State::Broken, counts.fail), (kit::State::Unknown, counts.nothing + counts.running)];
        let upkeep = batch.upkeep_text();
        let summary = if upkeep.is_empty() { counts.text() } else { format!("{}\n{upkeep}", counts.text()) };
        kit::situation(ui, state, &sentence, &summary, |ui| {
            kit::segment_ring(ui, &parts, &(if done { counts.ok } else { batch.reports.len() - counts.running }).to_string(), 64.0);
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if kit::choice(ui, problems_only, t!("Nur Auffälliges", "Problems only"))
                .on_hover_text(t!("Nur die Hosts zeigen, bei denen etwas nicht in Ordnung ist oder einen Hinweis hat", "Show only hosts that have a problem or a note"))
                .clicked()
            {
                problems_only = !problems_only;
            }
            if ui.add_enabled(done, egui::Button::new(t!("Erneut prüfen", "Check again"))).clicked() {
                again = true;
            }
            if ui.button(t!("Zurück zur Liste", "Back to the list")).clicked() {
                close = true;
            }
            if !done {
                ui.spinner();
            }
        });
        ui.add_space(6.0);
        let mut select: Option<(u64, std::sync::Arc<std::sync::Mutex<Report>>)> = None;
        let mut shown = 0;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (h, report, shared) in &rows {
                let v = report.verdict();
                if problems_only && report.done && !matches!(v.mark, Mark::Warn | Mark::Fail) {
                    continue;
                }
                shown += 1;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::click());
                let is_open = open == Some(h.id);
                let p = ui.painter();
                if is_open {
                    p.rect_filled(r, 10.0, theme::ACCENT_DARK());
                } else if resp.hovered() {
                    p.rect_filled(r, 10.0, theme::SURFACE());
                }
                let text = if report.done {
                    v.text.clone()
                } else if report.lines.is_empty() {
                    t!("wartet …", "waiting …").to_string()
                } else {
                    t!("prüft …", "checking …").to_string()
                };
                let state = if report.done { v.mark.state() } else { kit::State::Unknown };
                kit::state_shape(p, Pos2::new(r.left() + 20.0, r.center().y), 20.0, state);
                let name_w = (r.width() * 0.28).clamp(150.0, 300.0);
                let text_x = r.left() + 42.0;
                let name = fit(ui, h.display_name(), theme::heavy(16.0), name_w);
                let sub = fit(ui, &where_line(h), FontId::monospace(13.0), name_w);
                let rest_x = text_x + name_w + 16.0;
                let rest = fit(ui, &text, FontId::proportional(14.5), r.right() - 12.0 - rest_x);
                let p = ui.painter();
                p.text(Pos2::new(text_x, r.center().y - 11.0), Align2::LEFT_CENTER, name, theme::heavy(16.0), theme::TEXT());
                p.text(Pos2::new(text_x, r.center().y + 12.0), Align2::LEFT_CENTER, sub, FontId::monospace(13.0), theme::TEXT_DIM());
                let rest_col = if report.done && v.mark == Mark::Ok { theme::TEXT() } else { state.text() };
                match report.upkeep.as_ref().map(|u| (u.short(), u.wants_attention())).filter(|(t, _)| !t.is_empty()) {
                    // The connection above, the machine's state below.
                    Some((state_of, wants)) => {
                        let below = fit(ui, &state_of, FontId::proportional(13.5), r.right() - 12.0 - rest_x);
                        let p = ui.painter();
                        p.text(Pos2::new(rest_x, r.center().y - 11.0), Align2::LEFT_CENTER, rest, FontId::proportional(14.5), theme::TEXT());
                        p.text(Pos2::new(rest_x, r.center().y + 12.0), Align2::LEFT_CENTER, below, FontId::proportional(13.5), if wants { kit::State::Attention.text() } else { theme::TEXT_DIM() });
                    }
                    None => {
                        p.text(Pos2::new(rest_x, r.center().y), Align2::LEFT_CENTER, rest, FontId::proportional(14.5), rest_col);
                    }
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(t!("Zeigt, was im Einzelnen geprüft wurde", "Shows what was checked in detail")).clicked() {
                    open = if is_open { None } else { Some(h.id) };
                    select = Some((h.id, shared.clone()));
                }
                if is_open {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add_space(42.0);
                        ui.vertical(|ui| {
                            for l in &report.all() {
                                check_line(ui, l);
                            }
                            if !report.done {
                                ui.label(RichText::new(t!("prüft …", "checking …")).small().color(theme::TEXT_DIM()));
                            }
                        });
                    });
                    ui.add_space(6.0);
                }
            }
            if shown == 0 {
                ui.add_space(24.0);
                let text = if rows.is_empty() { t!("Kein geprüfter Host passt zur Suche.", "No checked host matches the search.") } else { t!("Nichts Auffälliges: alle geprüften Hosts sind in Ordnung.", "Nothing unusual: all checked hosts are fine.") };
                ui.vertical_centered(|ui| ui.label(RichText::new(text).color(theme::TEXT_DIM())));
            }
            ui.add_space(16.0);
        });
        if let Some(b) = &mut self.check_all {
            b.problems_only = problems_only;
            b.open = open;
        }
        // The chosen host is the selected one, and its detail panel shows the same report.
        if let Some((id, shared)) = select {
            self.selected = Some(id);
            self.check = Some(shared);
        }
        if close {
            self.check_all = None;
        } else if again {
            self.start_check_all(&ctx);
        }
    }

    pub(crate) fn host_sort_menu(&mut self, ui: &mut egui::Ui) {
        let key = if self.vault.list_sort.is_empty() { model::DEFAULT_SORT } else { self.vault.list_sort.as_str() };
        let current = model::SORT_ITEMS.iter().find(|s| s.0 == key).map(|s| crate::i18n::tr(s.1)).unwrap_or(t!("Neueste zuerst", "Newest first"));
        let b = ui.add(egui::Button::new(format!("{current}  ▾")).fill(theme::SURFACE())).on_hover_text(t!("Reihenfolge", "Sort order"));
        egui::Popup::menu(&b).show(|ui| {
            for (key, label, _, _) in model::SORT_ITEMS.iter() {
                if ui.selectable_label(current == crate::i18n::tr(label), crate::i18n::tr(label)).clicked() {
                    self.vault.list_sort = key.to_string();
                    self.dirty = true;
                    ui.close();
                }
            }
        });
    }

    /// The pictograms of a host, laid out leftwards from `right`. Web pages get one
    /// pictogram each (up to three), so every page is one click away.
    fn pictograms(&self, ui: &mut egui::Ui, h: &Host, right: Pos2, size: f32, act: &mut Option<Act>) -> f32 {
        let mut items: Vec<(Protocol, usize, String)> = Vec::new();
        for p in h.protocols() {
            if p == Protocol::Web {
                for (n, w) in h.web.iter().enumerate().take(3) {
                    items.push((p, n, w.display_name()));
                }
            } else {
                items.push((p, 0, target_of(h, p)));
            }
        }
        let gap = GAP;
        let total = items.len() as f32 * (size + gap) - if items.is_empty() { 0.0 } else { gap };
        let mut x = right.x - total;
        for (p, n, hint) in items {
            let r = Rect::from_min_size(Pos2::new(x, right.y - size / 2.0), Vec2::splat(size));
            let id = ui.scope_id().with(("pic", h.id, p as u8, n));
            if let Some(alt) = kit::proto_button(ui, id, r, p, &hint) {
                *act = Some(if p == Protocol::Web { Act::OpenWeb(h.id, n, alt) } else { Act::Open(h.id, p, alt) });
            }
            x += size + gap;
        }
        total
    }

    fn host_row(&self, ui: &mut egui::Ui, h: &Host, keys: &[(String, String)], act: &mut Option<Act>) {
        let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 62.0), Sense::click());
        let selected = self.selected == Some(h.id);
        let p = ui.painter();
        if selected {
            p.rect_filled(r, 12.0, theme::ACCENT_DARK());
            p.rect_stroke(r, 12.0, Stroke::new(1.0, theme::ACCENT().gamma_multiply(0.45)), StrokeKind::Inside);
        } else if resp.hovered() {
            p.rect_filled(r, 12.0, theme::SURFACE());
        }
        let col = theme::HOST_COLORS()[h.color % theme::HOST_COLORS().len()];
        let star_r = Rect::from_center_size(Pos2::new(r.left() + 20.0, r.center().y), Vec2::splat(30.0));
        let gr = Rect::from_center_size(Pos2::new(r.left() + 60.0, r.center().y), Vec2::splat(40.0));
        kit::machine_glyph(p, gr, &h.kind, col);
        self.reach_dot(ui, h, Pos2::new(gr.right() - 1.0, gr.top() + 1.0));
        // Right side first, so the text knows how much room is left.
        let used = self.pictograms(ui, h, Pos2::new(r.right() - 12.0, r.center().y), PIC, act);
        let text_x = gr.right() + 13.0;
        // The labels start in one line down the list, whatever the pictograms take.
        let text_right = r.right() - 12.0 - used - 14.0;
        let labels_right = r.right() - 12.0 - used.max(3.0 * (PIC + GAP) - GAP) - 14.0;
        let name_w = (r.width() * 0.32).clamp(170.0, 330.0).min(text_right - text_x).max(20.0);
        let p = ui.painter();
        let name = fit(ui, h.display_name(), theme::heavy(16.0), name_w);
        p.text(Pos2::new(text_x, r.center().y - 11.0), Align2::LEFT_CENTER, name, theme::heavy(16.0), theme::TEXT());
        let sub = fit(ui, &where_line(h), FontId::monospace(13.0), name_w);
        p.text(Pos2::new(text_x, r.center().y + 12.0), Align2::LEFT_CENTER, sub, FontId::monospace(13.0), theme::TEXT_DIM());
        // What needs a look, then group, tags and when it was last used, as far as there is room.
        let mut x = text_x + name_w + 14.0;
        let mut labels: Vec<(String, egui::Color32)> = Vec::new();
        if self.reach.status(h.id) == Some(false) {
            labels.push((t!("antwortet nicht", "not responding").to_string(), theme::WARN()));
        }
        if h.last_connected > 0 {
            labels.push((model::ago(h.last_connected), theme::TEXT_DIM()));
        }
        // Under a group's own heading its name would only be said twice.
        if !h.group.trim().is_empty() && matches!(self.filter, HostFilter::Recent | HostFilter::Duplicates(_)) {
            labels.push((h.group.trim().to_string(), theme::TEXT_DIM()));
        }
        for t in h.tag_list().into_iter().take(3) {
            labels.push((format!("#{t}"), theme::TEXT_DIM()));
        }
        for (t, c) in labels {
            let g = p.layout_no_wrap(t, FontId::proportional(14.0), c);
            let w = g.size().x;
            if x + w > labels_right {
                break;
            }
            p.galley(Pos2::new(x, r.center().y - g.size().y / 2.0), g, c);
            x += w + 16.0;
        }
        if kit::star(ui, star_r, ui.scope_id().with(("star", h.id)), h.favorite) {
            *act = Some(Act::Favorite(h.id));
        }
        self.host_clicks(resp, h, keys, act);
    }

    fn host_tile(&self, ui: &mut egui::Ui, h: &Host, w: f32, keys: &[(String, String)], act: &mut Option<Act>) {
        let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 124.0), Sense::click());
        let selected = self.selected == Some(h.id);
        let p = ui.painter();
        p.rect_filled(r, 12.0, if selected { theme::ACCENT_DARK() } else if resp.hovered() { theme::SURFACE_HI() } else { theme::SURFACE() });
        p.rect_stroke(r, 12.0, Stroke::new(1.0, if selected { theme::ACCENT().gamma_multiply(0.45) } else { theme::BORDER() }), StrokeKind::Inside);
        let col = theme::HOST_COLORS()[h.color % theme::HOST_COLORS().len()];
        let gr = Rect::from_min_size(r.min + Vec2::new(14.0, 14.0), Vec2::splat(42.0));
        kit::machine_glyph(p, gr, &h.kind, col);
        self.reach_dot(ui, h, Pos2::new(gr.right() - 1.0, gr.top() + 1.0));
        let text_x = gr.right() + 11.0;
        let tw = r.right() - 36.0 - text_x;
        let p = ui.painter();
        let name = fit(ui, h.display_name(), theme::heavy(16.0), tw);
        p.text(Pos2::new(text_x, r.top() + 25.0), Align2::LEFT_CENTER, name, theme::heavy(16.0), theme::TEXT());
        let sub = fit(ui, &where_line(h), FontId::monospace(13.0), tw + 24.0);
        p.text(Pos2::new(text_x, r.top() + 47.0), Align2::LEFT_CENTER, sub, FontId::monospace(13.0), theme::TEXT_DIM());
        // The pictograms sit on the left of the bottom line.
        let mut probe = None;
        let used = {
            let mut n = 0;
            for p in h.protocols() {
                n += if p == Protocol::Web { h.web.len().min(3) } else { 1 };
            }
            n as f32 * (PIC + GAP) - if n > 0 { GAP } else { 0.0 }
        };
        // Beside them, where there is room, what the triangle on the picture means.
        if self.reach.status(h.id) == Some(false) {
            let g = ui.painter().layout_no_wrap(t!("antwortet nicht", "not responding").to_string(), FontId::proportional(14.0), theme::WARN());
            let at = Pos2::new(r.right() - 14.0 - g.size().x, r.top() + 91.0 - g.size().y / 2.0);
            if at.x > r.left() + 14.0 + used + 10.0 {
                ui.painter().galley(at, g, theme::WARN());
            }
        }
        self.pictograms(ui, h, Pos2::new(r.left() + 14.0 + used, r.top() + 91.0), PIC, &mut probe);
        if probe.is_some() {
            *act = probe;
        }
        if h.protocols().is_empty() {
            ui.painter().text(Pos2::new(r.left() + 14.0, r.top() + 91.0), Align2::LEFT_CENTER, t!("keine Verbindung eingerichtet", "no connection set up"), FontId::proportional(14.0), theme::TEXT_DIM());
        }
        let star_r = Rect::from_center_size(Pos2::new(r.right() - 22.0, r.top() + 25.0), Vec2::splat(30.0));
        if kit::star(ui, star_r, ui.scope_id().with(("star", h.id)), h.favorite) {
            *act = Some(Act::Favorite(h.id));
        }
        self.host_clicks(resp, h, keys, act);
    }

    /// Whether the host answers, as a small shape on the corner of its picture.
    fn reach_dot(&self, ui: &egui::Ui, h: &Host, c: Pos2) {
        if let Some(up) = self.reach.status(h.id) {
            ui.painter().circle_filled(c, 9.0, theme::BG());
            kit::state_shape(ui.painter(), c, 14.0, if up { kit::State::Good } else { kit::State::Attention });
        }
    }

    /// Click selects, double click opens the first kind of connection, right click the menu.
    fn host_clicks(&self, resp: egui::Response, h: &Host, keys: &[(String, String)], act: &mut Option<Act>) {
        if act.is_none() {
            if resp.double_clicked() {
                *act = Some(Act::Default(h.id));
            } else if resp.clicked() {
                *act = Some(Act::Select(h.id));
            }
        }
        resp.context_menu(|ui| {
            for p in h.protocols() {
                if p == Protocol::Web {
                    for (n, w) in h.web.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui.button(format!("Web: {}", w.display_name())).clicked() {
                                *act = Some(Act::OpenWeb(h.id, n, false));
                                ui.close();
                            }
                            if ui.small_button("Browser").clicked() {
                                *act = Some(Act::OpenWeb(h.id, n, true));
                                ui.close();
                            }
                        });
                    }
                    continue;
                }
                ui.horizontal(|ui| {
                    if ui.button(tf!("{} im Tab", "{} in tab", p.short())).clicked() {
                        *act = Some(Act::Open(h.id, p, false));
                        ui.close();
                    }
                    if ui.small_button(kit::alt_way(p)).clicked() {
                        *act = Some(Act::Open(h.id, p, true));
                        ui.close();
                    }
                });
            }
            if !h.protocols().is_empty() {
                ui.separator();
            }
            if h.ssh && ui.button(t!("Dateien (SFTP)", "Files (SFTP)")).clicked() {
                *act = Some(Act::Files(h.id, Protocol::Ssh));
                ui.close();
            }
            if h.rustdesk {
                if ui.button(t!("RustDesk: Dateien übertragen", "RustDesk: transfer files")).clicked() {
                    *act = Some(Act::Files(h.id, Protocol::RustDesk));
                    ui.close();
                }
                if ui.button(t!("RustDesk: Erreichbarkeit prüfen", "RustDesk: check reachability")).clicked() {
                    *act = Some(Act::CheckRustDesk(h.id));
                    ui.close();
                }
            }
            if h.teamviewer && ui.button(t!("TeamViewer: Dateien übertragen", "TeamViewer: transfer files")).clicked() {
                *act = Some(Act::Files(h.id, Protocol::TeamViewer));
                ui.close();
            }
            if h.teamviewer && ui.button(t!("TeamViewer: Web-Client (Notweg)", "TeamViewer: Web client (fallback)")).clicked() {
                *act = Some(Act::TeamViewerWeb(h.id));
                ui.close();
            }
            if h.teamviewer && model::teamviewer_link(&h.teamviewer_link).is_some() && ui.button(t!("TeamViewer: Sitzungslink öffnen", "TeamViewer: open session link")).clicked() {
                *act = Some(Act::TeamViewerLink(h.id));
                ui.close();
            }
            if !h.mac.trim().is_empty() {
                if !h.protocols().is_empty() && ui.button(t!("Wecken und verbinden", "Wake and connect")).clicked() {
                    *act = Some(Act::WakeConnect(h.id));
                    ui.close();
                }
                if ui.button(t!("Aufwecken (Wake-on-LAN)", "Wake (Wake-on-LAN)")).clicked() {
                    *act = Some(Act::Wake(h.id));
                    ui.close();
                }
            }
            if crate::awake::can_sleep(h) && ui.button(t!("Schlafen legen", "Put to sleep")).clicked() {
                *act = Some(Act::Sleep(h.id));
                ui.close();
            }
            if h.ssh {
                ui.menu_button(t!("Schlüssel auf dem Server eintragen", "Add key to the server"), |ui| {
                    if keys.is_empty() {
                        ui.label(RichText::new(t!("Keine Schlüssel im Schlüsselbund", "No keys in the keychain")).color(theme::TEXT_DIM()));
                    }
                    for (name, public) in keys {
                        if ui.button(name).on_hover_text(t!("Nur eintragen, wenn er fehlt", "Only add if missing")).clicked() {
                            *act = Some(Act::InstallKey(h.id, public.clone()));
                            ui.close();
                        }
                    }
                });
            }
            ui.separator();
            if ui.button(if h.favorite { t!("Aus den Favoriten nehmen", "Remove from favorites") } else { t!("Zu den Favoriten", "Add to favorites") }).clicked() {
                *act = Some(Act::Favorite(h.id));
                ui.close();
            }
            if ui.button(t!("Bearbeiten", "Edit")).clicked() {
                *act = Some(Act::Edit(h.id));
                ui.close();
            }
            if ui.button(t!("Duplizieren", "Duplicate")).clicked() {
                *act = Some(Act::Duplicate(h.id));
                ui.close();
            }
            if ui.button(RichText::new(t!("Löschen", "Delete")).color(theme::DANGER())).clicked() {
                *act = Some(Act::Delete(h.id));
                ui.close();
            }
        });
    }

    // ── Right: everything about the chosen host ─────────────────────────

    fn details_panel(&mut self, ui: &mut egui::Ui, h: &Host, act: &mut Option<Act>) {
        let online = self.reach.status(h.id);
        {
            {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                let col = theme::HOST_COLORS()[h.color % theme::HOST_COLORS().len()];
                ui.horizontal(|ui| {
                    let (gr, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
                    kit::machine_glyph(ui.painter(), gr, &h.kind, col);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.set_max_width(ui.available_width() - 44.0);
                        ui.label(RichText::new(h.display_name()).font(theme::heavy(20.0)));
                        ui.label(RichText::new(where_line(h)).monospace().size(13.5).color(theme::TEXT_DIM()));
                        let (s, t) = match online {
                            Some(true) => (kit::State::Good, t!("erreichbar", "reachable")),
                            Some(false) => (kit::State::Attention, t!("antwortet nicht", "not responding")),
                            None => (kit::State::Unknown, t!("nicht geprüft", "not checked")),
                        };
                        kit::state_line(ui, s, t);
                    });
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        let b = kit::icon_button(ui, t!("Bereich schließen", "Close pane"), |p, c, col| {
                            let s = Stroke::new(1.4, col);
                            p.line_segment([c + Vec2::new(-4.0, -4.0), c + Vec2::new(4.0, 4.0)], s);
                            p.line_segment([c + Vec2::new(-4.0, 4.0), c + Vec2::new(4.0, -4.0)], s);
                        });
                        if b.clicked() {
                            self.selected = None;
                        }
                    });
                });
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button(t!("Bearbeiten", "Edit")).clicked() {
                        *act = Some(Act::Edit(h.id));
                    }
                    if ui.button(t!("Duplizieren", "Duplicate")).clicked() {
                        *act = Some(Act::Duplicate(h.id));
                    }
                    if kit::danger_button(ui, t!("Löschen", "Delete")).clicked() {
                        *act = Some(Act::Delete(h.id));
                    }
                });
                // Silent, but it can be woken: that is what one wants here.
                if online == Some(false) && !h.mac.trim().is_empty() && !h.protocols().is_empty() {
                    ui.add_space(12.0);
                    if accent_button(ui, t!("Wecken und verbinden", "Wake and connect")).clicked() {
                        *act = Some(Act::WakeConnect(h.id));
                    }
                    let what = match crate::awake::first(h) {
                        Some(Then::Open(p, _)) => p.name(),
                        _ => t!("die Weboberfläche", "the web interface"),
                    };
                    ui.label(RichText::new(tf!("Weckt den Rechner, wartet auf seine Antwort und öffnet {what}. Eine andere Verbindung unten anklicken geht genauso.", "Wakes the computer, waits for its response and opens {what}. Clicking another connection below works the same way.")).size(13.5).color(theme::TEXT_DIM()));
                }
                ui.add_space(14.0);
                // Each host its own scroll position: shared, a host with a long list left the next
                // one scrolled down – its heading and first ways out of sight (seen on Windows,
                // where the panel is lower).
                egui::ScrollArea::vertical().id_salt(("host_detail", h.id)).auto_shrink([false, false]).show(ui, |ui| {
                    kit::eyebrow(ui, t!("Verbindungen", "Connections"));
                    ui.add_space(4.0);
                    if h.protocols().is_empty() {
                        ui.label(RichText::new(t!("Noch keine eingerichtet – unter „Bearbeiten“ einschalten.", "None set up yet – turn them on under “Edit”.")).color(theme::TEXT_DIM()));
                    }
                    for p in h.protocols() {
                        if p == Protocol::Web {
                            for (n, w) in h.web.iter().enumerate() {
                                let signin = if w.fill && (!w.username.is_empty() || !w.password.is_empty()) { t!("Anmeldung wird ausgefüllt", "Login is filled in") } else { t!("ohne Anmeldung", "no login") };
                                if let Some(alt) = connection_row(ui, (h.id, p as u8, n), p, &w.display_name(), &format!("{}  ·  {signin}", w.origin()), t!("Im Browser", "In browser")) {
                                    *act = Some(Act::OpenWeb(h.id, n, alt));
                                }
                            }
                            continue;
                        }
                        let alt_label = match p {
                            Protocol::Rdp => t!("Vollbild", "Full screen"),
                            Protocol::Vnc => "UltraVNC",
                            Protocol::Smb => t!("Öffnen", "Open"),
                            _ => t!("Fenster", "Window"),
                        };
                        if let Some(alt) = connection_row(ui, (h.id, p as u8, 0), p, p.name(), &target_of(h, p), alt_label) {
                            *act = Some(Act::Open(h.id, p, alt));
                        }
                    }
                    let mut extras: Vec<(&str, Act)> = Vec::new();
                    if !h.address.trim().is_empty() || !h.web.is_empty() {
                        extras.push((t!("Verbindung prüfen", "Check connection"), Act::Check(h.id)));
                    }
                    if h.ssh {
                        extras.push((t!("Dateien (SFTP)", "Files (SFTP)"), Act::Files(h.id, Protocol::Ssh)));
                    }
                    if h.rustdesk {
                        extras.push((t!("RustDesk-Dateien", "RustDesk files"), Act::Files(h.id, Protocol::RustDesk)));
                        extras.push((t!("RustDesk prüfen", "Check RustDesk"), Act::CheckRustDesk(h.id)));
                    }
                    if h.teamviewer {
                        extras.push((t!("TeamViewer-Dateien", "TeamViewer files"), Act::Files(h.id, Protocol::TeamViewer)));
                        extras.push(("TeamViewer Web", Act::TeamViewerWeb(h.id)));
                        if model::teamviewer_link(&h.teamviewer_link).is_some() {
                            extras.push((t!("TeamViewer-Sitzungslink", "TeamViewer session link"), Act::TeamViewerLink(h.id)));
                        }
                    }
                    if !h.mac.trim().is_empty() {
                        extras.push((t!("Aufwecken", "Wake"), Act::Wake(h.id)));
                    }
                    if crate::awake::can_sleep(h) {
                        extras.push((t!("Schlafen legen", "Put to sleep"), Act::Sleep(h.id)));
                    }
                    if !extras.is_empty() {
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            for (label, a) in extras {
                                if ui.button(label).clicked() {
                                    *act = Some(a);
                                }
                            }
                        });
                    }
                    let report = self.check.as_ref().map(|c| c.lock().unwrap().clone()).filter(|r| r.host_id == h.id);
                    if let Some(r) = report {
                        ui.add_space(16.0);
                        kit::eyebrow(ui, t!("Verbindungsprüfung", "Connection check"));
                        ui.add_space(4.0);
                        for l in &r.all() {
                            check_line(ui, l);
                        }
                        if !r.done {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new(t!("prüft …", "checking …")).small().color(theme::TEXT_DIM()));
                            });
                        }
                    }
                    ui.add_space(16.0);
                    kit::eyebrow(ui, t!("Angaben", "Details"));
                    ui.add_space(4.0);
                    let fact = |ui: &mut egui::Ui, k: &str, v: String| {
                        if v.trim().is_empty() {
                            return;
                        }
                        ui.horizontal_top(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::new(122.0, 22.0), Sense::hover());
                            ui.painter().text(r.left_center(), Align2::LEFT_CENTER, k, FontId::proportional(14.0), theme::TEXT_DIM());
                            ui.label(RichText::new(v).size(15.0));
                        });
                    };
                    fact(ui, t!("Art", "Type"), kit::KINDS.iter().find(|k| k.0 == h.kind).map(|k| crate::i18n::tr(k.1)).unwrap_or("Server").to_string());
                    fact(ui, t!("Gruppe", "Group"), h.group.clone());
                    fact(ui, "Tags", h.tag_list().join(", "));
                    fact(ui, t!("Sprung-Host", "Jump host"), h.jump_host.clone());
                    fact(ui, t!("MAC-Adresse", "MAC address"), h.mac.clone());
                    fact(ui, t!("Schlüssel", "Key"), model::key_name(&h.identity_file));
                    fact(ui, t!("Zweite Adresse", "Second address"), h.address2.clone());
                    // An attempt is not a session: both are told apart.
                    let (attempt, session) = last_lines(h, model::now());
                    fact(ui, t!("Letzte Sitzung", "Last session"), session);
                    fact(ui, t!("Letzter Versuch", "Last attempt"), attempt);
                    if !h.notes.trim().is_empty() {
                        ui.add_space(16.0);
                        kit::eyebrow(ui, t!("Notizen", "Notes"));
                        ui.add_space(4.0);
                        ui.label(RichText::new(h.notes.trim()));
                    }
                    ui.add_space(16.0);
                    kit::explain(ui, t!("Ein Klick öffnet die Verbindung im Tab, ein Rechtsklick im Vollbild oder im eigenen Fenster.", "A click opens the connection in the tab, a right-click in full screen or its own window."));
                });
            }
        }
    }
}

/// "Letzter Versuch" and "Letzte Sitzung" of the detail panel. An attempt that led to
/// a session is only shown as the session.
fn last_lines(h: &Host, now: u64) -> (String, String) {
    let session = if h.last_ok > 0 { model::ago(h.last_ok) } else { String::new() };
    let attempt = if h.last_connected == 0 {
        t!("noch nie", "never").to_string()
    } else if h.last_ok >= h.last_connected {
        String::new()
    } else if now.saturating_sub(h.last_connected) < 15 {
        tf!("{} – wird aufgebaut", "{} – connecting", model::ago(h.last_connected))
    } else {
        tf!("{} – ohne Sitzung", "{} – no session", model::ago(h.last_connected))
    };
    (attempt, session)
}

/// One line of the connection check: a coloured mark, what was checked, what came out.
fn check_line(ui: &mut egui::Ui, l: &crate::check::Line) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if l.mark == crate::check::Mark::Info {
            // Not a state: something the check found out on the way.
            let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            let (c, s) = (r.center(), Stroke::new(1.5, theme::TEXT_DIM()));
            ui.painter().line_segment([c - Vec2::new(5.0, 0.0), c + Vec2::new(5.0, 0.0)], s);
            ui.painter().line_segment([c + Vec2::new(1.0, -4.0), c + Vec2::new(5.0, 0.0)], s);
            ui.painter().line_segment([c + Vec2::new(1.0, 4.0), c + Vec2::new(5.0, 0.0)], s);
        } else {
            kit::state_mark(ui, l.mark.state(), 16.0);
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(&l.what).size(15.0));
            ui.label(RichText::new(&l.detail).small().color(if l.mark == crate::check::Mark::Fail { theme::DANGER_TEXT() } else { theme::TEXT_DIM() }));
        });
    });
    ui.add_space(5.0);
}

/// One connection in the detail panel: pictogram, name and target; a click on the
/// row opens it in a tab, the small button on the right the other way.
fn connection_row(ui: &mut egui::Ui, key: (u64, u8, usize), p: Protocol, name: &str, target: &str, alt_label: &str) -> Option<bool> {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 60.0), Sense::click());
    let hot = resp.hovered();
    let painter = ui.painter();
    painter.rect_filled(r, 12.0, if hot { theme::SURFACE_HI() } else { theme::BG() });
    painter.rect_stroke(r, 12.0, Stroke::new(1.0, if hot { theme::PROTO(p).gamma_multiply(0.7) } else { theme::BORDER() }), StrokeKind::Inside);
    let col = theme::PROTO(p);
    let ir = Rect::from_center_size(Pos2::new(r.left() + 26.0, r.center().y), Vec2::splat(34.0));
    painter.rect_filled(ir, 9.0, theme::tint(col, 0.16));
    protocol_icon(painter, p, ir.center(), col);
    let alt_w = painter.layout_no_wrap(alt_label.to_string(), FontId::proportional(14.0), theme::TEXT()).size().x + 20.0;
    let tw = r.width() - 52.0 - alt_w - 18.0;
    let n = fit(ui, name, FontId::proportional(16.0), tw);
    let t = fit(ui, target, FontId::monospace(12.5), tw);
    let painter = ui.painter();
    painter.text(Pos2::new(r.left() + 52.0, r.center().y - 11.0), Align2::LEFT_CENTER, n, FontId::proportional(16.0), theme::TEXT());
    painter.text(Pos2::new(r.left() + 52.0, r.center().y + 12.0), Align2::LEFT_CENTER, t, FontId::monospace(12.5), theme::TEXT_DIM());
    let ar = Rect::from_min_size(Pos2::new(r.right() - alt_w - 9.0, r.center().y - 16.0), Vec2::new(alt_w, 32.0));
    let alt = ui.interact(ar, ui.scope_id().with(("alt", key)), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(ar, 10.0, if alt.hovered() { theme::ACCENT_DARK() } else { theme::SURFACE_HI() });
    painter.rect_stroke(ar, 10.0, Stroke::new(1.0, theme::BORDER()), StrokeKind::Inside);
    painter.text(ar.center(), Align2::CENTER_CENTER, alt_label, FontId::proportional(14.0), if alt.hovered() { theme::ACCENT() } else { theme::TEXT() });
    let alt = alt.on_hover_cursor(egui::CursorIcon::PointingHand);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(t!("Im Tab öffnen", "Open in tab"));
    if alt.clicked() || resp.secondary_clicked() {
        Some(true)
    } else if resp.clicked() {
        Some(false)
    } else {
        None
    }
}
