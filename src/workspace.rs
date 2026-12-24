//! Arbeitsbereiche: two connections side by side under one name – "Server 1 · Proxmox"
//! is the host's terminal on the left and its web page on the right. A workspace only
//! says *which* connections (host, kind, and for a web page which one); signing in is
//! done by the host's own profile, and nothing of a running session is stored.

use eframe::egui::{self, RichText};

use crate::app::App;
use crate::model::{Host, Pane, Protocol, WebPage, Workspace};
use crate::term::Session;
use crate::theme;
use crate::widgets::*;

/// The kinds of connection that live in a tab (a file share opens in Explorer).
const IN_TAB: [Protocol; 7] =
    [Protocol::Ssh, Protocol::PowerShell, Protocol::Rdp, Protocol::RustDesk, Protocol::TeamViewer, Protocol::Vnc, Protocol::Web];

/// Which kind of connection a tab is, as a workspace names it.
fn tab_kind(s: &Session) -> Option<Protocol> {
    if s.web.is_some() {
        Some(Protocol::Web)
    } else if s.rdp.is_some() {
        Some(Protocol::Rdp)
    } else if s.vnc.is_some() {
        Some(Protocol::Vnc)
    } else if s.rustdesk.is_some() {
        Some(Protocol::RustDesk)
    } else if s.embed.is_some() {
        Some(if s.title.contains("TeamViewer") { Protocol::TeamViewer } else if s.title.contains("RustDesk") { Protocol::RustDesk } else { Protocol::Rdp })
    } else if s.title.ends_with("PowerShell") {
        Some(Protocol::PowerShell)
    } else if s.host_id.is_some() {
        Some(Protocol::Ssh)
    } else {
        None
    }
}

impl App {
    /// The tabs shown right now: the two of a split when one of them is chosen,
    /// otherwise the chosen one.
    pub(crate) fn shown_tabs(&self) -> Vec<usize> {
        match (self.active, self.split) {
            (Some(a), Some((l, r))) if (a == l || a == r) && l < self.sessions.len() && r < self.sessions.len() => vec![l, r],
            (Some(a), _) if a < self.sessions.len() => vec![a],
            _ => Vec::new(),
        }
    }

    /// Two tabs side by side, each in its half.
    pub(crate) fn split_view(&mut self, ui: &mut egui::Ui, l: usize, r: usize, covered: bool) {
        let half = (ui.available_width() / 2.0).floor();
        egui::Panel::left("ws_left")
            .resizable(false)
            .exact_size(half)
            .frame(egui::Frame::new().fill(theme::BG()))
            .show(ui, |ui| self.pane_view(ui, l, covered));
        // The left side may have closed a tab (a reconnect does): then the pair is gone.
        if self.split != Some((l, r)) {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG())).show(ui, |_| {});
            return;
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG())).show(ui, |ui| {
            // A thin line between the halves.
            let rect = ui.max_rect();
            ui.painter().vline(rect.left(), rect.y_range(), egui::Stroke::new(1.0, theme::BORDER()));
            self.pane_view(ui, r, covered);
        });
    }

    /// The pair of the tab bar's context menu: this tab beside the one shown.
    pub(crate) fn show_beside(&mut self, i: usize) {
        match self.active {
            Some(a) if a != i && a < self.sessions.len() => {
                self.split = Some((a, i));
                self.focus_terminal = true;
            }
            _ => {}
        }
    }

    /// What a tab is, as one side of a workspace.
    fn pane_of(&self, i: usize) -> Option<Pane> {
        let s = self.sessions.get(i)?;
        let kind = tab_kind(s)?;
        let mut p = Pane { host_id: s.host_id?, kind: kind.key().into(), ..Default::default() };
        if let Some(w) = &s.web {
            p.web_id = w.login.id;
            p.web_url = w.login.url.clone();
            p.web_label = w.login.label.clone();
        }
        Some(p)
    }

    /// "Als Arbeitsbereich speichern": the dialog, filled with the two tabs shown.
    pub(crate) fn save_split_as_workspace(&mut self, ctx: &egui::Context) {
        let Some((l, r)) = self.split else { return };
        match (self.pane_of(l), self.pane_of(r)) {
            (Some(left), Some(right)) => {
                let name = self.vault.host(left.host_id).map(|h| h.display_name().to_string()).unwrap_or_default();
                self.ws_edit = Some(Workspace { id: 0, name, left, right });
            }
            _ => self.toast(ctx, t!("Nur Verbindungen zu gespeicherten Hosts lassen sich als Arbeitsbereich merken", "Only connections to saved hosts can be saved as a workspace")),
        }
    }

    /// Opens a workspace: each side takes an open tab of that connection if there is
    /// one, otherwise the connection is opened as from the host list.
    pub(crate) fn open_workspace(&mut self, ctx: &egui::Context, id: u64) {
        let Some(ws) = self.vault.workspaces.iter().find(|w| w.id == id) else { return };
        // Both sides are opened in one go: what they need is fetched before.
        let sides: Vec<_> = [&ws.left, &ws.right].iter().filter_map(|p| Some((p.host_id, Protocol::from_key(&p.kind)?))).collect();
        self.with_passwords(ctx, &sides, move |app, ctx| app.open_workspace_now(ctx, id));
    }

    fn open_workspace_now(&mut self, ctx: &egui::Context, id: u64) {
        let Some(ws) = self.vault.workspaces.iter().find(|w| w.id == id).cloned() else { return };
        let mut tabs: [Option<usize>; 2] = [None, None];
        for (n, pane) in [&ws.left, &ws.right].into_iter().enumerate() {
            let Some(host) = self.vault.host(pane.host_id).cloned() else {
                self.toast(ctx, tf!("„{}“: Ein Host dieses Arbeitsbereichs wurde gelöscht – bitte bearbeiten", "“{}”: A host of this workspace was deleted – please edit", ws.name));
                return;
            };
            let Some(proto) = Protocol::from_key(&pane.kind).filter(|p| host.has(*p)) else {
                self.toast(ctx, tf!("„{}“: {} hat diese Verbindungsart nicht mehr – bitte bearbeiten", "“{}”: {} no longer has this connection type – please edit", ws.name, host.display_name()));
                return;
            };
            let web = if proto == Protocol::Web {
                match pane.web_page(&host) {
                    WebPage::Found(i) => Some(i),
                    missing => {
                        // Never another page in its place: the dialog asks which one.
                        let page = pane.web_hint();
                        self.toast(ctx, match missing {
                            WebPage::Unclear => tf!("„{}“: Die Webseite „{page}“ von {} ist nicht mehr eindeutig – bitte die richtige wählen", "“{}”: The web page “{page}” of {} is no longer unambiguous – please choose the right one", ws.name, host.display_name()),
                            _ => tf!("„{}“: Die Webseite „{page}“ von {} gibt es nicht mehr – bitte eine wählen", "“{}”: The web page “{page}” of {} no longer exists – please choose one", ws.name, host.display_name()),
                        });
                        self.ws_edit = Some(ws.clone());
                        return;
                    }
                }
            } else {
                None
            };
            let other = tabs[0];
            let open = self.sessions.iter().position(|s| {
                s.host_id == Some(host.id)
                    && s.is_live()
                    && tab_kind(s) == Some(proto)
                    && web.is_none_or(|i| s.web.as_ref().is_some_and(|w| w.login.url == host.web[i].url))
            });
            tabs[n] = match open.filter(|i| Some(*i) != other) {
                Some(i) => Some(i),
                None => {
                    let before = self.sessions.len();
                    match web {
                        Some(i) => self.connect_web(ctx, host.id, i, false),
                        None => self.open_protocol(ctx, host.id, proto, false),
                    }
                    (self.sessions.len() > before).then(|| self.sessions.len() - 1)
                }
            };
            if tabs[n].is_none() {
                // The connection said why itself (a toast); don't show half a workspace.
                return;
            }
        }
        if let [Some(l), Some(r)] = tabs {
            self.split = Some((l, r));
            self.active = Some(l);
            self.last_session = Some(l);
            self.focus_terminal = true;
        }
    }

    /// The dialog for a new or an existing workspace.
    pub(crate) fn workspace_editor(&mut self, ctx: &egui::Context) {
        let Some(mut ws) = self.ws_edit.clone() else { return };
        let hosts: Vec<Host> = self.vault.hosts.iter().filter(|h| IN_TAB.iter().any(|p| h.has(*p))).cloned().collect();
        let (mut save, mut cancel, mut delete) = (false, false, false);
        crate::kit::modal(ctx, "workspace", |ui| {
            ui.set_width(520.0);
            ui.heading(if ws.id == 0 { t!("Neuer Arbeitsbereich", "New workspace") } else { t!("Arbeitsbereich bearbeiten", "Edit workspace") });
            ui.label(RichText::new(t!("Zwei Verbindungen nebeneinander, mit einem Klick wieder geöffnet. Angemeldet wird wie sonst über den Host; fragt eine Seite nach dem zweiten Faktor, geben Sie ihn dort ein.", "Two connections side by side, reopened with one click. Sign-in works as usual via the host; if a page asks for the second factor, enter it there.")).small().color(theme::TEXT_DIM()));
            ui.add_space(10.0);
            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut ws.name).hint_text(t!("Server 1 · Proxmox", "Host machine 1 · Proxmox")).desired_width(f32::INFINITY));
            for (n, (title, pane)) in [(t!("Links", "Left"), &mut ws.left), (t!("Rechts", "Right"), &mut ws.right)].into_iter().enumerate() {
                ui.add_space(10.0);
                crate::kit::eyebrow(ui, title);
                pane_picker(ui, n, pane, &hosts);
            }
            ui.add_space(14.0);
            let ready = !ws.name.trim().is_empty() && pane_ready(&ws.left, &hosts) && pane_ready(&ws.right, &hosts);
            ui.horizontal(|ui| {
                if ui.add_enabled(ready, accent_btn(t!("Speichern", "Save"))).clicked() {
                    save = true;
                }
                if ui.button(t!("Abbrechen", "Cancel")).clicked() {
                    cancel = true;
                }
                if ws.id != 0 {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::kit::danger_button(ui, t!("Löschen", "Delete")).clicked() {
                            delete = true;
                        }
                    });
                }
            });
            if hosts.is_empty() {
                ui.label(RichText::new(t!("Noch kein Host mit einer Verbindung, die in einem Tab läuft.", "No host yet with a connection that runs in a tab.")).small().color(theme::WARN()));
            }
        });
        if save {
            ws.name = ws.name.trim().to_string();
            if ws.id == 0 {
                ws.id = self.vault.new_id();
                self.vault.workspaces.push(ws);
            } else if let Some(w) = self.vault.workspaces.iter_mut().find(|w| w.id == ws.id) {
                *w = ws;
            }
            self.dirty = true;
            self.ws_edit = None;
        } else if delete {
            self.confirm = Some(crate::app::Confirm::DeleteWorkspace(ws.id));
            self.ws_edit = None;
        } else if cancel {
            self.ws_edit = None;
        } else {
            self.ws_edit = Some(ws);
        }
    }
}

fn pane_ready(p: &Pane, hosts: &[Host]) -> bool {
    hosts.iter().find(|h| h.id == p.host_id).is_some_and(|h| {
        Protocol::from_key(&p.kind).is_some_and(|k| IN_TAB.contains(&k) && h.has(k) && (k != Protocol::Web || p.web_index(h).is_some()))
    })
}

/// Host, kind of connection and – for a web page – which one, for one side.
fn pane_picker(ui: &mut egui::Ui, n: usize, pane: &mut Pane, hosts: &[Host]) {
    let host = hosts.iter().find(|h| h.id == pane.host_id);
    // The host list opens inside the dialog, not as a popup: a ComboBox in a Modal opened
    // behind the dialog the second time (egui raises the Modal again). With a search, as
    // there are some thirty hosts.
    let list_id = ui.make_persistent_id(("ws_host_list", n));
    // `RC_TEST_WS_LISTE=1` (preview): the left list open from the start.
    let (mut open, mut search) = ui
        .data_mut(|d| d.get_temp::<(bool, String)>(list_id))
        .unwrap_or_else(|| (n == 0 && std::env::var("RC_TEST_WS_LISTE").is_ok(), String::new()));
    ui.horizontal_wrapped(|ui| {
        let label = host.map(|h| h.display_name().to_string()).unwrap_or_else(|| t!("Host wählen …", "Choose host …").into());
        if ui.add_sized([210.0, 22.0], egui::Button::new(format!("{label}  {}", if open { "▴" } else { "▾" }))).clicked() {
            open = !open;
            search.clear();
        }
        // The kinds of connection as buttons side by side (no popup, see above).
        let Some(h) = host else { return };
        let kind = Protocol::from_key(&pane.kind);
        for p in IN_TAB.iter().copied().filter(|p| h.has(*p)) {
            if ui.selectable_label(kind == Some(p), p.name()).clicked() && kind != Some(p) {
                pane.kind = p.key().into();
                pane.point_at_web(h, 0);
            }
        }
    });
    if open {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            let field = ui.add(egui::TextEdit::singleline(&mut search).hint_text(t!("Suchen …", "Search …")).desired_width(f32::INFINITY));
            if search.is_empty() && !field.has_focus() {
                field.request_focus();
            }
            let q = search.trim().to_lowercase();
            egui::ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut shown = 0;
                for h in hosts.iter().filter(|h| q.is_empty() || h.display_name().to_lowercase().contains(&q) || h.address.to_lowercase().contains(&q)) {
                    shown += 1;
                    if ui.selectable_label(pane.host_id == h.id, h.display_name()).clicked() {
                        if pane.host_id != h.id {
                            // Another host: its first kind of connection, to begin with.
                            let first = IN_TAB.iter().copied().find(|p| h.has(*p));
                            *pane = Pane { host_id: h.id, kind: first.map(|p| p.key().to_string()).unwrap_or_default(), ..Default::default() };
                            pane.point_at_web(h, 0);
                        }
                        open = false;
                    }
                }
                if shown == 0 {
                    ui.label(RichText::new(t!("Kein Host passt", "No host matches")).small().color(theme::TEXT_DIM()));
                }
            });
        });
    }
    ui.data_mut(|d| d.insert_temp(list_id, (open, search)));
    let host = hosts.iter().find(|h| h.id == pane.host_id);
    let Some(h) = host else { return };
    if Protocol::from_key(&pane.kind) != Some(Protocol::Web) || h.web.is_empty() {
        return;
    }
    let page = pane.web_page(h);
    // What the side pointed at is gone, or no longer one page: say so and ask, instead
    // of quietly showing another page.
    match page {
        WebPage::Found(_) => {}
        WebPage::Gone => {
            ui.label(RichText::new(tf!("Die Webseite „{}“ gibt es bei {} nicht mehr. Bitte wählen Sie eine.", "The web page “{}” no longer exists at {}. Please choose one.", pane.web_hint(), h.display_name())).small().color(theme::WARN()));
        }
        WebPage::Unclear => {
            ui.label(RichText::new(tf!("„{}“ passt auf mehrere Webseiten von {}. Bitte wählen Sie die richtige.", "“{}” matches several web pages of {}. Please choose the right one.", pane.web_hint(), h.display_name())).small().color(theme::WARN()));
        }
    }
    if h.web.len() > 1 || !matches!(page, WebPage::Found(_)) {
        // Which page: a short list in the dialog itself (no popup).
        let now = pane.web_index(h);
        ui.label(RichText::new(t!("Webseite", "Web page")).small().color(theme::TEXT_DIM()));
        egui::ScrollArea::vertical().id_salt(("ws_web", n)).max_height(120.0).auto_shrink([false, true]).show(ui, |ui| {
            for (i, w) in h.web.iter().enumerate() {
                // Two pages of one name: the address tells them apart.
                let twice = h.web.iter().filter(|o| o.display_name() == w.display_name()).count() > 1;
                let name = if twice { format!("{}  ·  {}", w.display_name(), w.url) } else { w.display_name() };
                if ui.selectable_label(now == Some(i), name).clicked() {
                    pane.point_at_web(h, i);
                }
            }
        });
    }
}
