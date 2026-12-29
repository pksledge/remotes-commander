//! The host editor: a window with one page per kind of connection. Each page has a
//! switch, so it is plain what the host offers and what belongs to which connection.

use eframe::egui::{self, Align, Align2, FontId, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2};

use crate::app::{App, Confirm, password_field};
use crate::kit;
use crate::model::{self, Host, Protocol, WebLogin};
use crate::theme;
use crate::widgets::{accent_btn, field, protocol_icon};

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Page {
    #[default]
    General,
    Proto(Protocol),
}

const PAGES: [Page; 9] = [
    Page::General,
    Page::Proto(Protocol::Ssh),
    Page::Proto(Protocol::Rdp),
    Page::Proto(Protocol::Vnc),
    Page::Proto(Protocol::RustDesk),
    Page::Proto(Protocol::TeamViewer),
    Page::Proto(Protocol::Web),
    Page::Proto(Protocol::Smb),
    Page::Proto(Protocol::PowerShell),
];

/// Ready-made web pages: (name, scheme, port or "", user, own certificate).
const WEB_TEMPLATES: [(&str, &str, &str, &str, bool); 8] = [
    ("Proxmox VE", "https", "8006", "root@pam", true),
    ("Proxmox Backup Server", "https", "8007", "root@pam", true),
    ("FRITZ!Box / Router", "http", "", "", false),
    ("Unraid", "http", "", "root", false),
    ("Portainer", "https", "9443", "admin", true),
    ("Synology DSM", "https", "5001", "", true),
    ("Home Assistant", "http", "8123", "", false),
    ("Eigene Seite (https)", "https", "", "", false),
];

/// A port box that always shows a number: an unset port is filled in with the
/// standard one, and an emptied box falls back to it once it loses the focus.
fn port_field(ui: &mut egui::Ui, value: &mut u16, standard: u16) {
    if *value == 0 {
        *value = standard;
    }
    let id = ui.next_auto_id().with("port");
    let mut p = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| value.to_string());
    let r = ui.add(egui::TextEdit::singleline(&mut p).hint_text(standard.to_string()).desired_width(80.0));
    if r.changed() {
        *value = p.trim().parse().unwrap_or(0);
    }
    if r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, p));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
        if *value == 0 {
            *value = standard;
        }
    }
}

fn text(ui: &mut egui::Ui, value: &mut String, hint: &str) {
    ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(f32::INFINITY));
}

fn note(ui: &mut egui::Ui, t: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(t).small().color(theme::TEXT_DIM()));
}

/// The head of a connection page: pictogram, name, what it is, and its switch.
fn page_head(ui: &mut egui::Ui, p: Protocol, about: &str, on: Option<&mut bool>) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
        ui.painter().rect_filled(r, 10.0, theme::tint(theme::PROTO(p), 0.16));
        protocol_icon(ui.painter(), p, r.center(), theme::PROTO(p));
        // Room for the switch and its word first, so a long description wraps
        // instead of squeezing "eingeschaltet" onto two lines.
        let reserve = if on.is_some() {
            let font = egui::TextStyle::Small.resolve(ui.style());
            let word = ui.painter().layout_no_wrap(t!("eingeschaltet", "enabled").into(), font, theme::TEXT()).size().x;
            word + 46.0 + 3.0 * ui.spacing().item_spacing.x
        } else {
            0.0
        };
        ui.vertical(|ui| {
            ui.set_max_width((ui.available_width() - reserve).max(120.0));
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(p.name()).font(theme::heavy(20.0)));
            ui.label(RichText::new(about).small().color(theme::TEXT_DIM()));
        });
        if let Some(on) = on {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                kit::switch(ui, on);
                let word = RichText::new(if *on { t!("eingeschaltet", "enabled") } else { t!("aus", "off") }).small().color(if *on { theme::ACCENT() } else { theme::TEXT_DIM() });
                ui.add(egui::Label::new(word).wrap_mode(egui::TextWrapMode::Extend));
            });
        }
    });
    ui.add_space(6.0);
    ui.separator();
}

impl App {
    pub(crate) fn host_editor(&mut self, ctx: &egui::Context) {
        if self.editor.is_none() {
            return;
        }
        let groups = self.vault.groups();
        let keys: Vec<String> = self.keys.iter().map(|k| k.path.to_string_lossy().into_owned()).collect();
        let (mut save, mut close, mut connect, mut delete) = (false, false, false, false);
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            close = true;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
            save = true;
        }
        // A dim layer behind the window.
        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::unique("editor_shade")).order(egui::Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
            let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(r, 0.0, egui::Color32::from_black_alpha(150));
        });
        let size = Vec2::new((screen.width() - 40.0).min(940.0), (screen.height() - 40.0).min(740.0));
        let mut page = self.editor_page;
        // The preview makes no connections, not even to look a MAC address up.
        let demo = self.demo;
        let Some((h, is_new)) = &mut self.editor else { return };
        let is_new = *is_new;
        let had_rdp = self.vault.hosts.iter().any(|e| e.id == h.id && e.rdp);
        egui::Window::new("host_editor")
            .title_bar(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .fixed_size(size)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(egui::Frame::new().fill(theme::BG()).stroke(Stroke::new(1.0, theme::BORDER())).corner_radius(12).inner_margin(Margin::same(0)))
            .show(ctx, |ui| {
                ui.set_min_size(size);
                // Left: the pages.
                let left = Rect::from_min_size(ui.max_rect().min, Vec2::new(214.0, size.y));
                ui.painter().rect_filled(left, egui::CornerRadius { nw: 12, sw: 12, ne: 0, se: 0 }, theme::SURFACE());
                let mut lui = ui.new_child(egui::UiBuilder::new().max_rect(left.shrink(12.0)));
                lui.spacing_mut().item_spacing.y = 2.0;
                lui.label(RichText::new(if is_new { t!("Neuer Host", "New host") } else { t!("Host bearbeiten", "Edit host") }).font(theme::heavy(20.0)));
                let shown = if h.display_name().trim().is_empty() { t!("noch ohne Namen", "no name yet") } else { h.display_name() };
                lui.label(RichText::new(shown).small().color(theme::TEXT_DIM()));
                lui.add_space(12.0);
                for pg in PAGES {
                    let (r, resp) = lui.allocate_exact_size(Vec2::new(lui.available_width(), ((size.y - 170.0) / PAGES.len() as f32 - 2.0).clamp(32.0, 44.0)), Sense::click());
                    let on = page == pg;
                    let p = lui.painter();
                    if on {
                        p.rect_filled(r, 10.0, theme::ACCENT_DARK());
                    } else if resp.hovered() {
                        p.rect_filled(r, 10.0, theme::SURFACE_HI());
                    }
                    let ic = Pos2::new(r.left() + 18.0, r.center().y);
                    let (name, enabled) = match pg {
                        Page::General => {
                            crate::widgets::nav_icon(p, crate::widgets::Section::Hosts, ic, if on { theme::ACCENT() } else { theme::TEXT_DIM() });
                            (t!("Allgemein", "General"), None)
                        }
                        Page::Proto(pr) => {
                            let is_on = h.has(pr);
                            protocol_icon(p, pr, ic, if is_on { theme::PROTO(pr) } else { theme::UNKNOWN() });
                            (pr.short(), Some(is_on))
                        }
                    };
                    let col = if on || enabled != Some(false) { theme::TEXT() } else { theme::TEXT_DIM() };
                    p.text(Pos2::new(r.left() + 38.0, r.center().y), Align2::LEFT_CENTER, name, FontId::proportional(16.0), col);
                    if enabled == Some(true) {
                        kit::state_shape(p, Pos2::new(r.right() - 16.0, r.center().y), 15.0, kit::State::Good);
                    }
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        page = pg;
                    }
                }
                lui.add_space(10.0);
                lui.label(RichText::new(t!("Ein Haken zeigt, was für diesen Host eingeschaltet ist.", "A tick shows what is enabled for this host.")).small().color(theme::TEXT_DIM()));

                // Right: the page, with the buttons at the bottom.
                let right = Rect::from_min_max(Pos2::new(left.right(), left.top()), ui.max_rect().min + size);
                let foot_h = 64.0;
                let body = Rect::from_min_max(right.min + Vec2::new(24.0, 20.0), Pos2::new(right.right() - 24.0, right.bottom() - foot_h));
                let mut bui = ui.new_child(egui::UiBuilder::new().max_rect(body));
                bui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                egui::ScrollArea::vertical().id_salt(("editor_page", page.as_u8())).auto_shrink([false, false]).show(&mut bui, |ui| {
                    ui.set_max_width(ui.available_width() - 6.0);
                    match page {
                        Page::General => general_page(ui, h, &groups, demo),
                        Page::Proto(Protocol::Ssh) => ssh_page(ui, h, &keys),
                        Page::Proto(Protocol::Rdp) => rdp_page(ui, h, had_rdp),
                        Page::Proto(Protocol::Vnc) => vnc_page(ui, h),
                        Page::Proto(Protocol::RustDesk) => rustdesk_page(ui, h),
                        Page::Proto(Protocol::TeamViewer) => teamviewer_page(ui, h),
                        Page::Proto(Protocol::PowerShell) => powershell_page(ui, h),
                        Page::Proto(Protocol::Web) => web_page(ui, h),
                        Page::Proto(Protocol::Smb) => smb_page(ui, h),
                    }
                    ui.add_space(12.0);
                });
                let foot = Rect::from_min_max(Pos2::new(right.left(), right.bottom() - foot_h), right.max);
                ui.painter().line_segment([foot.left_top(), foot.right_top()], Stroke::new(1.0, theme::BORDER()));
                let mut fui = ui.new_child(egui::UiBuilder::new().max_rect(foot.shrink2(Vec2::new(24.0, 13.0))).layout(Layout::right_to_left(Align::Center)));
                let ok = !h.address.trim().is_empty() || h.has(Protocol::RustDesk) || h.has(Protocol::TeamViewer) || h.has(Protocol::Web);
                if fui.add_enabled(ok, accent_btn(t!("Speichern", "Save"))).on_hover_text(crate::kit::shortcut("S")).clicked() {
                    save = true;
                }
                if fui.add_enabled(ok, egui::Button::new(t!("Speichern & verbinden", "Save & connect"))).clicked() {
                    save = true;
                    connect = true;
                }
                if fui.button(t!("Abbrechen", "Cancel")).on_hover_text("Esc").clicked() {
                    close = true;
                }
                if !ok {
                    fui.label(RichText::new(t!("Es fehlt noch die Adresse.", "The address is still missing.")).small().color(theme::WARN()));
                }
                let mut dui = ui.new_child(egui::UiBuilder::new().max_rect(foot.shrink2(Vec2::new(24.0, 13.0))).layout(Layout::left_to_right(Align::Center)));
                if !is_new && kit::danger_button(&mut dui, t!("Host löschen", "Delete host")).clicked() {
                    delete = true;
                }
            });
        self.editor_page = page;
        if save {
            if let Some((mut h, _)) = self.editor.take() {
                h.web.retain(|w| !w.url.trim().is_empty());
                let id = h.id;
                match self.vault.hosts.iter_mut().find(|x| x.id == id) {
                    Some(existing) => *existing = h,
                    None => self.vault.hosts.push(h),
                }
                self.selected = Some(id);
                self.dirty = true;
                if connect {
                    match self.vault.host(id).and_then(|h| h.protocols().first().copied()) {
                        Some(p) => self.open_protocol(ctx, id, p, false),
                        None => self.toast(ctx, t!("Host gespeichert – es ist noch keine Verbindung eingeschaltet", "Host saved – no connection is enabled yet")),
                    }
                } else {
                    self.toast(ctx, t!("Host gespeichert", "Host saved"));
                }
            }
        } else if delete {
            if let Some((h, _)) = self.editor.take() {
                self.confirm = Some(Confirm::DeleteHost(h.id));
            }
        } else if close {
            self.editor = None;
        }
    }
}

trait AsU8 {
    fn as_u8(self) -> u8;
}

impl AsU8 for Page {
    fn as_u8(self) -> u8 {
        match self {
            Page::General => 0,
            Page::Proto(p) => 1 + p as u8,
        }
    }
}

// The pages are free functions: they only need the host being edited.

/// What the editor knows about the host's MAC address from the network. The lookup
/// starts by itself once the address has stood for a moment, in the background.
#[derive(Clone, Default)]
struct MacWatch {
    /// The host and the address the lookup is for.
    key: (u64, String),
    /// When that address was first seen in the field.
    since: f64,
    started: bool,
    /// Asked for with the button: then a failure is said too, and the field is replaced.
    manual: bool,
    /// The suggestion was entered once: a field emptied afterwards stays empty.
    filled: bool,
    found: Option<String>,
    error: Option<String>,
    result: std::sync::Arc<std::sync::Mutex<Option<Result<String, String>>>>,
}

impl MacWatch {
    fn start(&mut self, ctx: &egui::Context, manual: bool) {
        self.started = true;
        self.manual = manual;
        self.error = None;
        let (address, slot, ctx) = (self.key.1.clone(), self.result.clone(), ctx.clone());
        *slot.lock().unwrap() = None;
        // `RC_TEST_MAC` stands in for the network (previews and probes): its value is
        // what was "found", "-" means nothing was.
        if let Ok(fake) = std::env::var("RC_TEST_MAC") {
            *slot.lock().unwrap() = Some(if fake == "-" { Err(t!("Nicht gefunden.", "Not found.").to_string()) } else { Ok(fake) });
            return;
        }
        std::thread::spawn(move || {
            let r = crate::wol::lookup_mac(&address);
            *slot.lock().unwrap() = Some(r);
            ctx.request_repaint();
        });
    }

    fn searching(&self) -> bool {
        self.started && self.found.is_none() && self.error.is_none()
    }

    /// Takes in what the lookup brought. What was found goes into the field as a
    /// suggestion: once, and only into an empty field (the button replaces what is
    /// there). It counts when the host is saved.
    fn settle(&mut self, entered: &mut String) {
        if let Some(r) = self.result.lock().unwrap().take() {
            match r {
                Ok(mac) => {
                    if self.manual {
                        *entered = mac.clone();
                    }
                    self.found = Some(mac);
                }
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(found) = &self.found {
            if !self.filled && mac_advice(entered, found) == MacAdvice::Fill {
                *entered = found.clone();
                self.filled = true;
            }
        }
    }
}

/// What to do with the MAC address the network reported, given what is entered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacAdvice {
    /// Nothing entered: the found one is the suggestion.
    Fill,
    /// The entered one is the one the machine has.
    Same,
    /// Something else is entered (another card, a typo): say so, change nothing.
    Differs,
}

pub fn mac_advice(entered: &str, found: &str) -> MacAdvice {
    if entered.trim().is_empty() {
        return MacAdvice::Fill;
    }
    match (crate::wol::parse_mac(entered), crate::wol::parse_mac(found)) {
        (Some(a), Some(b)) if a == b => MacAdvice::Same,
        _ => MacAdvice::Differs,
    }
}

fn general_page(ui: &mut egui::Ui, h: &mut Host, groups: &[String], demo: bool) {
    ui.label(RichText::new(t!("Allgemein", "General")).font(theme::heavy(20.0)));
    ui.label(RichText::new(t!("Wie der Host heißt, wo er steht und wie er einsortiert ist.", "What the host is called, where it is and how it is filed.")).small().color(theme::TEXT_DIM()));
    ui.add_space(4.0);
    ui.separator();
    field(ui, t!("Bezeichnung", "Label"), "");
    text(ui, &mut h.label, t!("Mein Server", "My server"));
    field(ui, t!("Adresse", "Address"), t!("IP, Hostname oder SSH-Alias – gilt für alle Verbindungen dieses Hosts", "IP, hostname or SSH alias – applies to all connections of this host"));
    text(ui, &mut h.address, "192.168.1.10");
    field(ui, t!("Zweite Adresse", "Second address"), t!("optional – z. B. der Tailscale-Name; wird genommen, wenn die erste nicht antwortet", "optional – e.g. the Tailscale name; used if the first one does not respond"));
    text(ui, &mut h.address2, t!("rechner.tailnet.example.net", "computer.tailnet.example.net"));
    field(ui, t!("Art", "Type"), t!("bestimmt das Bild in der Liste", "determines the icon in the list"));
    ui.horizontal_wrapped(|ui| {
        for (key, name) in kit::KINDS {
            let on = h.kind == key;
            if ui.add(egui::Button::new(crate::i18n::tr(name)).fill(if on { theme::ACCENT_DARK() } else { theme::SURFACE_HI() })).clicked() {
                h.kind = key.to_string();
            }
        }
    });
    field(ui, t!("Gruppe", "Group"), "");
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut h.group).hint_text(t!("Zuhause", "Home")).desired_width(ui.available_width() - 172.0));
        egui::ComboBox::from_id_salt("grouppick").selected_text(t!("Vorhandene", "Existing")).width(140.0).show_ui(ui, |ui| {
            for g in groups {
                if ui.selectable_label(&h.group == g, g).clicked() {
                    h.group = g.clone();
                }
            }
        });
    });
    field(ui, "Tags", t!("durch Komma getrennt", "comma-separated"));
    text(ui, &mut h.tags, "web, nginx");
    field(ui, t!("Farbe", "Color"), "");
    ui.horizontal(|ui| {
        for (ci, c) in theme::HOST_COLORS().iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
            ui.painter().circle_filled(r.center(), 8.5, *c);
            if h.color == ci {
                ui.painter().circle_stroke(r.center(), 11.0, Stroke::new(2.0, theme::TEXT()));
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                h.color = ci;
            }
        }
        ui.add_space(10.0);
        crate::kit::check(ui, &mut h.favorite, t!("Favorit", "Favorite"));
    });
    field(ui, t!("MAC-Adresse", "MAC address"), t!("für Wake-on-LAN: den ausgeschalteten Rechner aus der Liste heraus aufwecken", "for Wake-on-LAN: wake the powered-off computer from the list"));
    let id = ui.scope_id().with("mac_watch");
    let now = ui.input(|i| i.time);
    let mut w: MacWatch = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let key = (h.id, h.address.trim().to_string());
    if w.key != key {
        w = MacWatch { key, since: now, ..Default::default() };
    }
    let can = !w.key.1.is_empty() && (!demo || std::env::var_os("RC_TEST_MAC").is_some());
    // While the machine is on, its MAC address is read by itself and suggested: once
    // the address has stood for a moment, so not at every keystroke.
    if can && !w.started {
        if now - w.since > 0.8 {
            w.start(ui.ctx(), false);
        } else {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        }
    }
    w.settle(&mut h.mac);
    let mut take = false;
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut h.mac).hint_text("aa:bb:cc:dd:ee:ff").font(egui::TextStyle::Monospace).desired_width(220.0));
        if ui.add_enabled(can && !w.searching(), egui::Button::new(t!("Aus dem Netz lesen", "Read from network"))).on_hover_text(t!("Liest die Adresse aus, solange der Rechner eingeschaltet ist und im selben Netz steht", "Reads the address as long as the computer is on and on the same network")).clicked() {
            w.found = None;
            w.start(ui.ctx(), true);
        }
        if w.searching() {
            ui.spinner();
        }
    });
    let small = |ui: &mut egui::Ui, t: &str, c| {
        ui.label(RichText::new(t).small().color(c));
    };
    if !h.mac.trim().is_empty() && crate::wol::parse_mac(&h.mac).is_none() {
        small(ui, t!("So ist das keine MAC-Adresse (sechs Paare aus 0–9 und a–f).", "That is not a MAC address (six pairs of 0–9 and a–f)."), theme::DANGER());
    } else if let Some(found) = w.found.clone() {
        match mac_advice(&h.mac, &found) {
            // Emptied again after the suggestion: it is offered, not entered a second time.
            MacAdvice::Fill => {
                ui.horizontal(|ui| {
                    small(ui, &tf!("Im Netz gefunden: {found}", "Found on the network: {found}"), theme::TEXT_DIM());
                    take = ui.small_button(t!("Eintragen", "Apply")).clicked();
                });
            }
            MacAdvice::Same if w.filled => small(ui, t!("Aus dem Netz gelesen und als Vorschlag eingetragen – gilt mit „Speichern“.", "Read from the network and entered as a suggestion – takes effect with “Save”."), theme::ONLINE()),
            MacAdvice::Same => small(ui, t!("Stimmt mit dem überein, was der Rechner im Netz meldet.", "Matches what the computer reports on the network."), theme::TEXT_DIM()),
            MacAdvice::Differs => {
                ui.horizontal(|ui| {
                    small(ui, &tf!("Im Netz meldet sich der Rechner mit {found} – eingetragen ist eine andere.", "On the network the computer reports {found} – a different one is entered."), theme::WARN());
                    take = ui.small_button(t!("Übernehmen", "Import")).clicked();
                });
            }
        }
        if take {
            h.mac = found;
        }
    } else if w.manual {
        if let Some(e) = &w.error {
            small(ui, e, theme::TEXT_DIM());
        }
    }
    ui.data_mut(|d| d.insert_temp(id, w));
    if h.ssh {
        field(ui, t!("Schlafen legen", "Put to sleep"), t!("Befehl, der den Rechner in den Ruhezustand schickt. Die App fragt danach, wenn sie ihn für eine Verbindung geweckt hat und der letzte Tab zu ist", "Command that sends the computer to sleep. The app offers it after waking the computer for a connection, once its last tab is closed"));
        ui.add(egui::TextEdit::singleline(&mut h.sleep_command).hint_text(crate::awake::example(&h.kind)).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
        if h.kind == "windows" {
            ui.label(RichText::new(t!("Windows überhört den direkten Befehl aus einer SSH-Sitzung. Es braucht eine Aufgabe in der Aufgabenplanung, die hier gestartet wird.", "Windows ignores the direct command from an SSH session. It takes a task in the Task Scheduler, which is started here.")).small().color(theme::TEXT_DIM()));
        }
    }
    crate::tresor::entry_field(ui, h);
    field(ui, t!("Notizen", "Notes"), "");
    ui.add(egui::TextEdit::multiline(&mut h.notes).hint_text(t!("Standort, Ansprechpartner, Besonderheiten …", "Location, contact person, special features …")).desired_rows(4).desired_width(f32::INFINITY));
    note(ui, t!("Kennwörter liegen verschlüsselt im Tresor und werden beim Synchronisieren Ende-zu-Ende verschlüsselt übertragen. Leer gelassen wird beim Verbinden gefragt.", "Passwords are stored encrypted in the vault and transmitted end-to-end encrypted when syncing. If left empty, you are asked when connecting."));
}

fn ssh_page(ui: &mut egui::Ui, h: &mut Host, keys: &[String]) {
    page_head(ui, Protocol::Ssh, t!("Terminal im Tab, Dateien über SFTP, Tunnel und Snippets", "Terminal in a tab, files via SFTP, tunnels and snippets"), Some(&mut h.ssh));
    ui.add_enabled_ui(h.ssh, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                field(ui, t!("Benutzername", "Username"), "");
                ui.add(egui::TextEdit::singleline(&mut h.username).hint_text("root").desired_width(280.0));
            });
            ui.vertical(|ui| {
                field(ui, "Port", "");
                port_field(ui, &mut h.port, 22);
            });
        });
        field(ui, t!("Schlüssel", "Key"), t!("leer = Ihre Standardschlüssel", "empty = your default keys"));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut h.identity_file).hint_text("~/.ssh/id_ed25519").desired_width(ui.available_width() - 150.0));
            egui::ComboBox::from_id_salt("keypick").selected_text(t!("Schlüsselbund", "Keychain")).width(130.0).show_ui(ui, |ui| {
                if ui.selectable_label(h.identity_file.is_empty(), t!("Standard", "Default")).clicked() {
                    h.identity_file.clear();
                }
                for k in keys {
                    let name = std::path::Path::new(k).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if ui.selectable_label(&h.identity_file == k, name).clicked() {
                        h.identity_file = k.clone();
                    }
                }
            });
        });
        field(ui, t!("Kennwort", "Password"), t!("nur nötig ohne Schlüssel", "only needed without a key"));
        password_field(ui, &mut h.password);
        field(ui, t!("Sprung-Host", "Jump host"), t!("erst über diesen Rechner verbinden (ProxyJump), z. B. root@sprung-host", "connect via this computer first (ProxyJump), e.g. root@jump-host"));
        text(ui, &mut h.jump_host, t!("leer = direkt verbinden", "empty = connect directly"));
        field(ui, t!("Nach der Anmeldung ausführen", "Run after login"), t!("optionaler Befehl", "optional command"));
        ui.add(egui::TextEdit::singleline(&mut h.startup_command).hint_text("htop").font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
        ui.add_space(6.0);
        crate::kit::check(ui, &mut h.agent_forwarding, t!("SSH-Agent weiterleiten (Schlüssel auf dem Server weiter nutzen)", "Forward SSH agent (keep using keys on the server)"));
    });
}

fn windows_account(ui: &mut egui::Ui, h: &mut Host) {
    field(ui, t!("Windows-Benutzer", "Windows user"), t!("lokales Konto: RECHNERNAME\\benutzer · Microsoft-Konto: die E-Mail-Adresse", "local account: COMPUTERNAME\\user · Microsoft account: the email address"));
    text(ui, &mut h.windows_user, "test-vm\\user");
    field(ui, t!("Windows-Kennwort", "Windows password"), t!("bei einem Microsoft-Konto das Kontokennwort, nicht die PIN", "for a Microsoft account, the account password, not the PIN"));
    password_field(ui, &mut h.windows_password);
    note(ui, t!("Benutzer und Kennwort gelten für Remotedesktop und PowerShell gemeinsam.", "User and password apply to Remote Desktop and PowerShell together."));
}

fn rdp_page(ui: &mut egui::Ui, h: &mut Host, had_rdp: bool) {
    page_head(ui, Protocol::Rdp, t!("Der Bildschirm eines Windows-Rechners, im Tab oder im Vollbild", "The screen of a Windows computer, in a tab or full screen"), Some(&mut h.rdp));
    // Switched on just now: it starts with what the settings give new hosts.
    if h.rdp && !had_rdp && h.rdp_share.is_none() {
        h.rdp_share = Some(crate::safety::now().rdp_share_new);
    }
    ui.add_enabled_ui(h.rdp, |ui| {
        field(ui, "Port", t!("Standard 3389", "Default 3389"));
        port_field(ui, &mut h.rdp_port, 3389);
        windows_account(ui, h);
        field(ui, t!("Freigaben", "Sharing"), t!("Was der entfernte Rechner von diesem Gerät benutzen darf", "What the remote computer may use of this device"));
        let mut share = h.rdp_shares();
        crate::safety::share_switches(ui, &mut share);
        if share != h.rdp_shares() {
            h.rdp_share = Some(share);
        }
        if cfg!(not(windows)) {
            note(ui, t!("Im Tab wird hier nur die Zwischenablage geteilt; der Rest gilt für die Windows-App und auf Windows-Rechnern.", "In the tab only the clipboard is shared here; the rest applies to the Windows App and on Windows computers."));
        }
        note(ui, t!("Im Tab passt sich die Auflösung dem Fenster an. Rechtsklick auf das Zeichen öffnet die Sitzung im Vollbild.", "In the tab the resolution adapts to the window. Right-clicking the icon opens the session full screen."));
    });
}

fn vnc_page(ui: &mut egui::Ui, h: &mut Host) {
    page_head(ui, Protocol::Vnc, t!("Bildschirmfreigabe eines Mac oder ein anderer VNC-Server, im eingebauten Betrachter", "Screen Sharing of a Mac or another VNC server, in the built-in viewer"), Some(&mut h.vnc));
    ui.add_enabled_ui(h.vnc, |ui| {
        field(ui, "Port", t!("Standard 5900", "Default 5900"));
        port_field(ui, &mut h.vnc_port, 5900);
        field(ui, t!("Benutzer", "User"), t!("Anmeldung am Mac; leer = nur VNC-Kennwort", "Login on the Mac; empty = VNC password only"));
        text(ui, &mut h.vnc_user, "user");
        field(ui, t!("Kennwort", "Password"), t!("Mac- bzw. VNC-Kennwort", "Mac or VNC password"));
        password_field(ui, &mut h.vnc_password);
        field(ui, t!("Skalierung", "Scaling"), "");
        let cur = if h.vnc_scaling.is_empty() { "FitAutoAspect".to_string() } else { h.vnc_scaling.clone() };
        let shown = crate::vnc::settings::SCALING.iter().find(|(k, _)| *k == cur.as_str()).map(|(_, v)| crate::i18n::tr(v)).unwrap_or(t!("An Fenster anpassen", "Fit to window"));
        egui::ComboBox::from_id_salt("vncscale").selected_text(shown).show_ui(ui, |ui| {
            for (k, v) in crate::vnc::settings::SCALING {
                if ui.selectable_label(cur.as_str() == k, crate::i18n::tr(v)).clicked() {
                    h.vnc_scaling = if k == "FitAutoAspect" { String::new() } else { k.to_string() };
                }
            }
        });
        field(ui, t!("Zwischenablage", "Clipboard"), "");
        let s = crate::safety::now();
        let standard = tf!("Wie in den Einstellungen ({})", "As in the settings ({})", s.vnc_clipboard("").label());
        let shown = if h.vnc_clipboard.is_empty() { standard.clone() } else { s.vnc_clipboard(&h.vnc_clipboard).label().to_string() };
        egui::ComboBox::from_id_salt("vncclip").selected_text(shown).width(320.0).show_ui(ui, |ui| {
            ui.selectable_value(&mut h.vnc_clipboard, String::new(), standard);
            for (v, key) in crate::safety::VncClipboard::ALL {
                ui.selectable_value(&mut h.vnc_clipboard, key.to_string(), v.label());
            }
        });
        ui.add_space(6.0);
        crate::kit::check(ui, &mut h.vnc_view_only, t!("Nur ansehen (keine Maus- und Tastatureingaben senden)", "View only (do not send mouse and keyboard input)"));
        note(ui, t!("VNC überträgt unverschlüsselt. Außerhalb des eigenen Netzes hilft ein Tunnel über SSH (links unter „Tunnel“).", "VNC is not encrypted. Outside your own network, a tunnel over SSH helps (“Tunnel” on the left)."));
        note(ui, t!("Rechtsklick auf das Zeichen öffnet die Verbindung im UltraVNC Viewer, wenn er installiert ist (kostenlos).", "Right-clicking the icon opens the connection in UltraVNC Viewer if it is installed (free)."));
    });
}

fn rustdesk_page(ui: &mut egui::Ui, h: &mut Host) {
    page_head(ui, Protocol::RustDesk, t!("Fernsteuerung über RustDesk, auch durch Router hindurch", "Remote control via RustDesk, even through routers"), Some(&mut h.rustdesk));
    ui.add_enabled_ui(h.rustdesk, |ui| {
        field(ui, "RustDesk-ID", t!("leer = die Adresse des Hosts (direkter IP-Zugriff)", "empty = the host's address (direct IP access)"));
        text(ui, &mut h.rustdesk_id, "123 456 789");
        if !h.rustdesk_id.trim().is_empty() && !model::valid_rustdesk_id(&h.rustdesk_id) {
            ui.label(RichText::new(t!("So nimmt RustDesk die ID nicht an: 6–16 Zeichen (a–z, 0–9, - oder _), vorn ein Buchstabe – oder nur Ziffern.", "RustDesk does not accept this ID: 6–16 characters (a–z, 0–9, - or _), starting with a letter – or digits only.")).small().color(theme::DANGER()));
        }
        field(ui, t!("Kennwort", "Password"), t!("leer = RustDesk fragt", "empty = RustDesk asks"));
        password_field(ui, &mut h.rustdesk_password);
        note(ui, t!("Mit RustDesk-ID ist RustDesk eingebaut, installiert sein muss es nur für einen Host ohne ID. Die Sitzung erscheint im Tab; Rechtsklick öffnet sie im eigenen Fenster. Dateiübertragung und Erreichbarkeitsprüfung stehen im Kontextmenü des Hosts.", "With a RustDesk ID, RustDesk is built in; it only needs to be installed for a host without an ID. The session appears in the tab; right-click opens it in its own window. File transfer and reachability check are in the host's context menu."));
        note(ui, t!("Für das installierte RustDesk: Damit jede Verbindung ihren eigenen Tab bekommt, in RustDesk unter Einstellungen › Anzeige „Neue Verbindungen in Tabs öffnen“ ausschalten. Sonst legt RustDesk alle Verbindungen als Reiter in ein einziges Fenster.", "For the installed RustDesk: so that each connection gets its own tab, turn off “Open new connections in tabs” in RustDesk under Settings › Display. Otherwise RustDesk puts all connections as tabs into a single window."));
    });
}

fn teamviewer_page(ui: &mut egui::Ui, h: &mut Host) {
    page_head(ui, Protocol::TeamViewer, t!("Fernsteuerung über TeamViewer", "Remote control via TeamViewer"), Some(&mut h.teamviewer));
    ui.add_enabled_ui(h.teamviewer, |ui| {
        field(ui, "TeamViewer-ID", t!("auch „Name (123 456 789)“ geht", "“Name (123 456 789)” also works"));
        text(ui, &mut h.teamviewer_id, "1 234 567 890");
        if !h.teamviewer_id.trim().is_empty() && model::parse_partner_id(&h.teamviewer_id).is_none() {
            ui.label(RichText::new(t!("Das ist keine Partner-ID.", "This is not a partner ID.")).small().color(theme::DANGER()));
        }
        field(ui, t!("Kennwort", "Password"), t!("leer = TeamViewer fragt", "empty = TeamViewer asks"));
        password_field(ui, &mut h.teamviewer_password);
        field(ui, t!("Sitzungslink", "Session link"), t!("optional – ein https-Link von teamviewer.com", "optional – an https link from teamviewer.com"));
        text(ui, &mut h.teamviewer_link, "https://get.teamviewer.com/…");
        if !h.teamviewer_link.trim().is_empty() && model::teamviewer_link(&h.teamviewer_link).is_none() {
            ui.label(RichText::new(t!("Geöffnet werden nur https-Links von teamviewer.com.", "Only https links from teamviewer.com are opened.")).small().color(theme::DANGER()));
        }
        note(ui, t!("TeamViewer muss auf diesem Gerät installiert sein. Die Sitzung erscheint im Tab; Rechtsklick öffnet sie im eigenen Fenster.", "TeamViewer must be installed on this device. The session appears in the tab; right-click opens it in its own window."));
        note(ui, t!("Mit Sitzungslink: Ist TeamViewer installiert, öffnet ihn der Browser und übergibt an TeamViewer; sonst öffnet er sich hier in einem Tab (TeamViewer Web). Ohne Partner-ID ist der Link der Weg der Verbindung, mit ihr steht er im Kontextmenü des Hosts. Im Verlauf steht der Link nie.", "With a session link: if TeamViewer is installed, the browser opens it and hands over to TeamViewer; otherwise it opens here in a tab (TeamViewer Web). Without a partner ID the link is the way of connecting; with one it is in the host's context menu. The link never appears in History."));
    });
}

/// The set-up script for PowerShell remoting, carried in the program so it can be
/// saved wherever it is needed (werkzeuge/powershell-fernzugriff.ps1).
const PS_SETUP_SCRIPT: &[u8] = include_bytes!("../werkzeuge/powershell-fernzugriff.ps1");
const PS_SETUP_NAME: &str = "powershell-fernzugriff.ps1";

/// A command in a box with a button that copies it.
fn command_line(ui: &mut egui::Ui, command: &str) {
    egui::Frame::new().fill(theme::TERM_BG()).corner_radius(6).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button(t!("Kopieren", "Copy")).clicked() {
                    ui.ctx().copy_text(command.to_string());
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(command).monospace().size(14.0).color(theme::TERM_FG())).wrap_mode(egui::TextWrapMode::Truncate).selectable(true));
                });
            });
        });
    });
}

fn powershell_page(ui: &mut egui::Ui, h: &mut Host) {
    page_head(ui, Protocol::PowerShell, t!("Eine PowerShell auf dem entfernten Windows-Rechner (WinRM)", "A PowerShell on the remote Windows computer (WinRM)"), Some(&mut h.powershell));
    ui.add_enabled_ui(h.powershell, |ui| {
        windows_account(ui, h);
    });

    // Setting it up: Windows keeps remoting switched off, on both ends.
    ui.add_space(14.0);
    ui.label(RichText::new(t!("Einrichten", "Set up")).font(crate::theme::heavy(16.0)));
    note(ui, t!("Windows sperrt den PowerShell-Fernzugriff ab Werk. Er wird einmal auf beiden Seiten freigeschaltet – mit dem Skript, das dieses Programm mitbringt. Beide Schritte brauchen eine PowerShell „Als Administrator“.", "Windows blocks PowerShell remote access by default. It is enabled once on both sides – with the script this program ships with. Both steps need a PowerShell “Run as administrator”."));
    ui.add_space(6.0);
    let id = ui.scope_id().with("ps_setup_saved");
    let mut saved: Option<String> = ui.data(|d| d.get_temp(id));
    ui.horizontal(|ui| {
        if ui.add(accent_btn(t!("Skript speichern …", "Save script …"))).on_hover_text(t!("Speichert powershell-fernzugriff.ps1, z. B. auf einen Stick oder eine Freigabe für den Ziel-PC", "Saves powershell-fernzugriff.ps1, e.g. to a USB stick or a share for the target PC")).clicked() {
            if let Some(path) = rfd::FileDialog::new().set_title(t!("Einrichtungsskript speichern", "Save setup script")).set_file_name(PS_SETUP_NAME).add_filter(t!("PowerShell-Skript", "PowerShell script"), &["ps1"]).save_file() {
                saved = Some(match std::fs::write(&path, PS_SETUP_SCRIPT) {
                    Ok(_) => tf!("Gespeichert: {}", "Saved: {}", path.display()),
                    Err(e) => tf!("Speichern fehlgeschlagen: {e}", "Save failed: {e}"),
                });
            }
        }
        if ui.button(t!("Zustand dieses PCs prüfen", "Check this PC's state")).on_hover_text(t!("Zeigt in einem Fenster, was auf diesem PC eingerichtet ist. Ändert nichts.", "Shows in a window what is set up on this PC. Changes nothing.")).clicked() {
            saved = Some(match run_setup_check() {
                Ok(_) => t!("Die Prüfung läuft in einem eigenen Fenster.", "The check is running in a window of its own.").to_string(),
                Err(e) => tf!("Die Prüfung konnte nicht gestartet werden: {e}", "The check could not be started: {e}"),
            });
        }
    });
    if let Some(m) = &saved {
        ui.label(RichText::new(m).small().color(theme::TEXT_DIM()));
    }
    if let Some(m) = &saved {
        ui.data_mut(|d| {
            d.insert_temp(id, m.clone());
        });
    }

    let addr = if h.address.trim().is_empty() { t!("<Adresse>", "<address>").to_string() } else { crate::reach::real_address(&h.address) };
    ui.add_space(10.0);
    field(ui, t!("1 · Auf dem Ziel-PC", "1 · On the target PC"), t!("schaltet den Fernzugriff ein, Firewall nur für das eigene Netz", "enables remote access, firewall only for the local network"));
    command_line(ui, &format!(".\\{PS_SETUP_NAME} -Ziel"));
    field(ui, t!("2 · Auf diesem PC", "2 · On this PC"), t!("trägt den Ziel-PC als vertrauenswürdig ein und prüft Port 5985", "adds the target PC as trusted and checks port 5985"));
    command_line(ui, &format!(".\\{PS_SETUP_NAME} -Zugreifer -Adresse {addr}"));
    field(ui, t!("Bei „Zugriff verweigert“ mit einem lokalen Administratorkonto", "On “Access denied”, with a local administrator account"), t!("auf dem Ziel-PC", "on the target PC"));
    command_line(ui, &format!(".\\{PS_SETUP_NAME} -Ziel -LokaleAdmins"));
    field(ui, t!("Wieder abschalten", "Turn off again"), t!("mit -Ziel oder -Zugreifer -Adresse …", "with -Target or -Accessor -Address …"));
    command_line(ui, &format!(".\\{PS_SETUP_NAME} -Ziel -Zurueck"));
    note(
        ui,
        t!("Blockiert Windows das Skript („… kann nicht geladen werden“), so starten: powershell -ExecutionPolicy Bypass -File .\\powershell-fernzugriff.ps1 -Ziel. \
         Benutzer oben als RECHNERNAME\\benutzer eintragen, bei einem Microsoft-Konto die E-Mail-Adresse. \
         -LokaleAdmins lockert eine Windows-Schutzeinstellung für alle Fernzugriffe mit lokalen Administratorkonten auf dem Ziel-PC – nur setzen, wenn es gebraucht wird.", "If Windows blocks the script (“… cannot be loaded”), start it like this: powershell -ExecutionPolicy Bypass -File .\\powershell-fernzugriff.ps1 -Ziel. Enter the user above as COMPUTERNAME\\user, for a Microsoft account the email address. -LokaleAdmins relaxes a Windows security setting for all remote access with local administrator accounts on the target PC – only set it if needed."),
    );
}

/// Runs the script's read-only check (`-Pruefen`) in a console window of its own.
fn run_setup_check() -> std::io::Result<()> {
    let path = std::env::temp_dir().join(PS_SETUP_NAME);
    std::fs::write(&path, PS_SETUP_SCRIPT)?;
    let mut cmd = std::process::Command::new(crate::app::powershell_program());
    cmd.args(["-NoProfile", "-NoExit", "-ExecutionPolicy", "Bypass", "-File"]).arg(&path).arg("-Pruefen");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_0010); // its own console window
    }
    cmd.spawn().map(|_| ())
}

fn smb_page(ui: &mut egui::Ui, h: &mut Host) {
    page_head(ui, Protocol::Smb, if cfg!(windows) { t!("Die Freigaben des Rechners im Explorer öffnen", "Open the computer's shares in Explorer") } else if cfg!(target_os = "macos") { t!("Die Freigaben des Rechners im Finder öffnen", "Open the computer's shares in Finder") } else { t!("Die Freigaben des Rechners im Dateimanager öffnen", "Open the computer's shares in the file manager") }, Some(&mut h.smb));
    ui.add_enabled_ui(h.smb, |ui| {
        field(ui, t!("Freigabe", "Share"), t!("leer = die Liste aller Freigaben des Rechners", "empty = the list of all shares on the computer"));
        text(ui, &mut h.smb_share, t!("Daten   oder   Daten/Bilder", "Data   or   Data/Pictures"));
        let addr = if h.address.trim().is_empty() { "<adresse>".to_string() } else { h.address.trim().to_string() };
        ui.add_space(4.0);
        ui.label(RichText::new(if cfg!(windows) { h.smb_unc(&addr) } else { h.smb_url(&addr) }).monospace().size(14.0).color(theme::TEXT_DIM()));
        note(ui, t!("Geöffnet wird im Dateimanager des Systems, nicht in einem Tab. Die Anmeldung übernimmt das System: Es verwendet die dort gespeicherten Zugangsdaten oder fragt danach. Ist die Adresse ein SSH-Alias, wird die echte Adresse eingesetzt.", "Opens in the system's file manager, not in a tab. The system handles sign-in: it uses the credentials stored there or asks for them. If the address is an SSH alias, the real address is substituted."));
    });
}

fn web_page(ui: &mut egui::Ui, h: &mut Host) {
    page_head(ui, Protocol::Web, t!("Konfigurationsseiten im Tab, mit ausgefüllter Anmeldung – Proxmox, PBS, Router, NAS …", "Configuration pages in a tab, with the login filled in – Proxmox, PBS, routers, NAS …"), None);
    let addr = h.address.trim().to_string();
    let mut remove = None;
    for (n, w) in h.web.iter_mut().enumerate() {
        ui.add_space(8.0);
        egui::Frame::new().fill(theme::SURFACE()).stroke(Stroke::new(1.0, theme::BORDER())).corner_radius(10).inner_margin(Margin::same(14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(tf!("Seite {}", "Page {}", n + 1)).font(crate::theme::heavy(16.0)));
                ui.label(RichText::new(w.origin()).monospace().small().color(theme::TEXT_DIM()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(RichText::new(t!("Entfernen", "Remove")).small().color(theme::DANGER())).clicked() {
                        remove = Some(n);
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    field(ui, "Name", "");
                    ui.add(egui::TextEdit::singleline(&mut w.label).hint_text("Proxmox VE").desired_width(180.0));
                });
                ui.vertical(|ui| {
                    field(ui, t!("Adresse", "Address"), t!("ohne Angabe wird https angenommen", "https is assumed if not specified"));
                    ui.add(egui::TextEdit::singleline(&mut w.url).hint_text("https://192.168.1.10:8006").font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
                });
            });
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    field(ui, t!("Benutzer", "User"), "");
                    ui.add(egui::TextEdit::singleline(&mut w.username).hint_text("root@pam").desired_width(180.0));
                });
                ui.vertical(|ui| {
                    field(ui, t!("Kennwort", "Password"), "");
                    password_field(ui, &mut w.password);
                });
            });
            ui.add_space(6.0);
            crate::kit::check(ui, &mut w.fill, t!("Anmeldung auf der Seite ausfüllen", "Fill in the login on the page"));
            ui.add_enabled_ui(w.fill, |ui| {
                crate::kit::check(ui, &mut w.submit, t!("… und gleich anmelden (einmal je Tab, damit ein falsches Kennwort das Konto nicht sperrt)", "… and sign in right away (once per tab, so a wrong password does not lock the account)"));
            });
            crate::kit::check(ui, &mut w.self_signed, t!("Eigenes Zertifikat der Seite annehmen (Proxmox, PBS, viele Geräte im Heimnetz)", "Accept the site's own certificate (Proxmox, PBS, many devices on a home network)"))
                .on_hover_text(t!("Gilt nur für diese Seite. Das Zertifikat wird beim ersten Öffnen gemerkt; zeigt die Seite später ein anderes, lädt die App sie nicht und fragt nach.", "Applies to this site only. The certificate is remembered the first time it is opened; if the site later presents a different one, the app doesn't load it and asks."));
            if w.url.trim().starts_with("http://") && !w.password.is_empty() && w.fill {
                ui.label(RichText::new(t!("Unverschlüsselte Seite: Das Kennwort geht im Klartext durchs Netz. Nur im eigenen Netz verwenden.", "Unencrypted page: the password travels over the network in plain text. Use only on your own network.")).small().color(theme::WARN()));
            }
        });
    }
    if let Some(n) = remove {
        h.web.remove(n);
    }
    ui.add_space(12.0);
    ui.label(RichText::new(t!("Seite hinzufügen", "Add page")).font(crate::theme::heavy(16.0)));
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        for (name, scheme, port, user, own) in WEB_TEMPLATES {
            if ui.button(crate::i18n::tr(name)).clicked() {
                let host = if addr.is_empty() { "adresse".to_string() } else { addr.clone() };
                let url = if port.is_empty() { format!("{scheme}://{host}") } else { format!("{scheme}://{host}:{port}") };
                let generic = name.starts_with("Eigene");
                h.web.push(WebLogin {
                    // Numbered when the vault is saved (`number_web_pages`).
                    id: 0,
                    label: if generic { String::new() } else { name.to_string() },
                    url,
                    username: user.to_string(),
                    password: String::new(),
                    fill: true,
                    submit: false,
                    self_signed: own,
                });
            }
        }
    });
    note(
        ui,
        t!("Die Anmeldung wird nur auf genau der gespeicherten Adresse (gleiches Protokoll, gleicher Rechner, gleicher Port) eingetragen – auf \
         keiner anderen Seite, zu der ein Link führt. Die Seiten laufen im Webbetrachter des Systems mit eigenem Profil; Rechtsklick auf das \
         Zeichen öffnet die Seite im normalen Browser, dort ohne Anmeldung. Ein eigenes Zertifikat merkt sich jedes Gerät beim ersten Öffnen; ändert es sich, fragt die App nach.", "Login is filled in only on exactly the stored address (same protocol, same computer, same port) – on no other page that a link leads to. The pages run in the system's web viewer with a profile of their own; right-clicking the icon opens the page in the normal browser, without login there. Each device remembers a custom certificate when first opened; if it changes, the app asks."),
    );
}

#[cfg(test)]
mod mac_tests {
    use super::{MacAdvice, MacWatch, mac_advice};

    const FOUND: &str = "bc:24:11:0a:0b:0c";

    fn watch(result: Result<&str, &str>, manual: bool) -> MacWatch {
        let w = MacWatch { started: true, manual, ..Default::default() };
        *w.result.lock().unwrap() = Some(result.map(str::to_string).map_err(str::to_string));
        w
    }

    #[test]
    fn the_suggestion_goes_into_an_empty_field_once() {
        let mut w = watch(Ok(FOUND), false);
        let mut mac = String::new();
        w.settle(&mut mac);
        assert_eq!(mac, FOUND);
        assert!(w.filled && !w.searching());
        // Emptied by the person afterwards: it stays empty, the find is only offered.
        mac.clear();
        w.settle(&mut mac);
        assert_eq!(mac, "");
        assert_eq!(mac_advice(&mac, w.found.as_deref().unwrap()), MacAdvice::Fill);
    }

    #[test]
    fn what_is_entered_is_not_replaced_by_itself() {
        for entered in ["aa:bb:cc:dd:ee:ff", "tippfehler"] {
            let mut w = watch(Ok(FOUND), false);
            let mut mac = entered.to_string();
            w.settle(&mut mac);
            assert_eq!(mac, entered);
            assert!(!w.filled);
            assert_eq!(w.found.as_deref(), Some(FOUND));
        }
    }

    #[test]
    fn the_button_replaces_and_a_miss_changes_nothing() {
        let mut w = watch(Ok(FOUND), true);
        let mut mac = "aa:bb:cc:dd:ee:ff".to_string();
        w.settle(&mut mac);
        assert_eq!(mac, FOUND);
        let mut w = watch(Err("Nicht gefunden."), false);
        let mut mac = String::new();
        w.settle(&mut mac);
        assert_eq!(mac, "");
        assert_eq!(w.error.as_deref(), Some("Nicht gefunden."));
        assert!(!w.searching());
    }

    #[test]
    fn a_found_mac_is_suggested_and_never_overwrites() {
        // Nothing entered: the found one is the suggestion.
        assert_eq!(mac_advice("", "bc:24:11:0a:0b:0c"), MacAdvice::Fill);
        assert_eq!(mac_advice("   ", "bc:24:11:0a:0b:0c"), MacAdvice::Fill);
        // The same card, however it is written.
        assert_eq!(mac_advice("BC-24-11-0A-0B-0C", "bc:24:11:0a:0b:0c"), MacAdvice::Same);
        assert_eq!(mac_advice("bc24.110a.0b0c", "bc:24:11:0a:0b:0c"), MacAdvice::Same);
        // Another card or a typo: said, not replaced.
        assert_eq!(mac_advice("bc:24:11:0a:0b:0d", "bc:24:11:0a:0b:0c"), MacAdvice::Differs);
        assert_eq!(mac_advice("keine adresse", "bc:24:11:0a:0b:0c"), MacAdvice::Differs);
    }
}
