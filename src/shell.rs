//! The frame of version 2: a slim rail on the left, the session tabs on top, the
//! command line (Strg+K), and the tab that shows a host's web page.

use eframe::egui::{self, Align, Align2, FontId, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2};

use crate::app::App;
use crate::kit::{self, TabMark};
use crate::model::{self, Protocol};
use crate::term::Session;
use crate::theme;
use crate::widgets::Section;

/// The rail, top to bottom: (section, short name).
const RAIL: [(Section, &str); 7] = [
    (Section::Hosts, "Hosts"),
    (Section::Files, "Dateien"),
    (Section::Keychain, "Schlüssel"),
    (Section::Forwarding, "Tunnel"),
    (Section::Snippets, "Snippets"),
    (Section::KnownHosts, "Bekannt"),
    (Section::History, "Verlauf"),
];

/// What a session is, for the pictogram on its tab.
pub fn mark_of(s: &Session) -> TabMark {
    if s.rdp.is_some() {
        TabMark::Proto(Protocol::Rdp)
    } else if s.vnc.is_some() {
        TabMark::Proto(Protocol::Vnc)
    } else if s.rustdesk.is_some() {
        TabMark::Proto(Protocol::RustDesk)
    } else if s.web.is_some() {
        TabMark::Proto(Protocol::Web)
    } else if s.embed.is_some() {
        if s.title.contains("TeamViewer") {
            TabMark::Proto(Protocol::TeamViewer)
        } else if s.title.contains("RustDesk") {
            TabMark::Proto(Protocol::RustDesk)
        } else {
            TabMark::Proto(Protocol::Rdp)
        }
    } else if s.title.ends_with("PowerShell") {
        TabMark::Proto(Protocol::PowerShell)
    } else if s.host_id.is_some() || s.program.contains("ssh") {
        TabMark::Proto(Protocol::Ssh)
    } else {
        TabMark::Local
    }
}

impl App {
    pub fn frame(&mut self, ui: &mut egui::Ui) {
        // Windows shown inside tabs (Remote Desktop, RustDesk, web pages) sit above our
        // drawing: every one whose tab isn't shown is hidden – all of them while the
        // program is locked or something of ours has to be on top.
        let gated = self.lock_gate(ui);
        self.rustdesk_windows(ui.ctx(), gated);
        self.rdp_full_windows(ui.ctx(), gated);
        let covered = gated || self.palette.is_some() || self.confirm.is_some() || self.pending_run.is_some() || self.ws_edit.is_some();
        let shown: Vec<usize> = if covered { Vec::new() } else { self.shown_tabs() };
        let ctx = ui.ctx().clone();
        let parent = crate::web::parent();
        for (i, s) in self.sessions.iter_mut().enumerate() {
            if !shown.contains(&i) {
                if let Some(e) = &mut s.embed {
                    e.place(None);
                }
                if let Some(w) = &mut s.web {
                    w.drive(parent, None, &ctx);
                }
            }
        }
        self.hide_rdp_tabs(&shown);
        // What is shown now is drawn by us (terminal, overview, a dialog): our window
        // needs the keyboard, which the hidden page or Remote Desktop still held.
        let shown_child = shown.iter().copied().find(|&i| self.sessions.get(i).is_some_and(|s| s.embed.is_some() || s.rdp.is_some() || s.web.is_some()));
        if shown_child != self.shown_child {
            self.shown_child = shown_child;
            if shown_child.is_none() {
                crate::web::focus_main_window();
            }
        }
        if gated {
            return;
        }
        self.tab_shortcuts(&ctx);
        self.shell_shortcuts(&ctx);
        self.follow_scheme(&ctx);
        self.watch_ssh_config(&ctx);
        let mut stood = Vec::new();
        for s in &mut self.sessions {
            s.poll();
            stood.extend(s.settled());
        }
        for id in stood {
            if let Some(h) = self.vault.hosts.iter_mut().find(|h| h.id == id) {
                h.last_ok = model::now();
                self.dirty = true;
            }
        }
        self.poll_tunnels();
        self.poll_rustdesk_checks(&ctx);
        self.awake_tick(&ctx);
        if !self.tunnels.is_empty() || self.sessions.iter().any(|s| s.is_live()) {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }

        self.rail(ui);
        self.tab_bar(ui);
        let now_shown = self.shown_tabs();
        match self.active {
            Some(_) if now_shown.len() == 2 => self.split_view(ui, now_shown[0], now_shown[1], covered),
            Some(i) if i < self.sessions.len() => self.pane_view(ui, i, covered),
            _ => {
                self.active = None;
                if self.section == Section::Snippets && self.snippet_edit.is_some() && self.gather.is_none() {
                    self.snippet_editor(ui);
                }
                if self.section == Section::Hosts {
                    self.hosts_page(ui);
                } else {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::BG()).inner_margin(Margin::symmetric(28, 20)))
                        .show(ui, |ui| match self.section {
                            Section::Hosts => {}
                            Section::Files => self.files_view(ui),
                            Section::Keychain => self.keychain_view(ui),
                            Section::Forwarding => self.forwarding_view(ui),
                            Section::Snippets if self.gather.is_some() => self.gather_view(ui),
                            Section::Snippets => self.snippets_view(ui),
                            Section::KnownHosts => self.known_view(ui),
                            Section::History => self.history_view(ui),
                            Section::Data => self.data_view(ui),
                            Section::Settings => self.settings_view(ui),
                        });
                }
            }
        }
        self.host_editor(&ctx);
        self.workspace_editor(&ctx);
        self.tresor_wished(&ctx);
        self.tresor_ui(&ctx);
        self.askpass_ui(&ctx);
        self.palette_ui(&ctx);
        self.confirm_dialog(&ctx);
        self.pending_run_ui(&ctx);
        self.exchange_ui(&ctx);
        self.snippet_import_ui(&ctx);
        self.snippet_export_ui(&ctx);
        self.sync_tick(&ctx);
        self.agent_tick(&ctx);
        self.waking_ui(&ctx);
        self.toast_ui(&ctx);
        self.update_tick(&ctx);

        let now = ctx.input(|i| i.time);
        if self.dirty && now >= self.save_again {
            // A page added just now gets its number; a page renamed or moved to another
            // address takes the workspaces that show it along.
            self.vault.number_web_pages();
            self.dirty = !self.demo && !self.vault.save();
            if self.dirty {
                // Not written: tried again in a while, not in every frame.
                self.save_again = now + 30.0;
                ctx.request_repaint_after(std::time::Duration::from_secs(30));
            }
        }
        // Something could not be written (hosts, sync, security): the last good state is on
        // disk, and the person hears about it.
        if let Some(e) = crate::protect::take_error() {
            self.toast = Some((e, now + 20.0));
        }
    }

    pub(crate) fn go(&mut self, s: Section) {
        self.section = s;
        self.active = None;
    }

    /// Strg+K opens the command line, Strg+F the search of the host list, Strg+N a new host.
    fn shell_shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        let (mut pal, mut find, mut new) = (false, false, false);
        ctx.input_mut(|i| {
            pal = i.consume_key(Modifiers::COMMAND, Key::K);
            find = i.consume_key(Modifiers::COMMAND, Key::F);
            new = i.consume_key(Modifiers::COMMAND, Key::N);
        });
        if pal {
            self.palette = if self.palette.is_some() { None } else { Some((String::new(), 0)) };
        }
        if find {
            self.go(Section::Hosts);
            self.focus_search = true;
        }
        if new {
            self.go(Section::Hosts);
            self.new_host();
        }
    }

    fn rail(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("rail")
            .resizable(false)
            .exact_size(kit::RAIL_W)
            .frame(egui::Frame::new().fill(theme::SIDEBAR()).inner_margin(Margin::symmetric(0, 8)))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                // The entries share the height there is, so the last ones never run into
                // each other in a low window.
                let h = ((ui.available_height() - 58.0) / (RAIL.len() + 2) as f32 - 2.0).clamp(44.0, 64.0);
                // The mark of the program.
                let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::hover());
                let m = Rect::from_center_size(r.center(), Vec2::splat(34.0));
                ui.painter().rect_filled(m, 10.0, theme::ACCENT());
                ui.painter().text(m.center(), Align2::CENTER_CENTER, ">_", FontId::monospace(15.0), theme::ON_ACCENT());
                ui.add_space(6.0);
                for (s, name) in RAIL {
                    let name = crate::i18n::tr(name);
                    let badge = match s {
                        Section::Forwarding => self.tunnels.len(),
                        _ => 0,
                    };
                    let on = self.section == s && self.active.is_none();
                    if kit::rail_item(ui, s, name, on, badge, h).on_hover_text(s.name()).clicked() {
                        self.go(s);
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let on = self.section == Section::Settings && self.active.is_none();
                    if kit::rail_item(ui, Section::Settings, t!("Optionen", "Options"), on, 0, h).on_hover_text(t!("Einstellungen", "Settings")).clicked() {
                        self.go(Section::Settings);
                    }
                    let on = self.section == Section::Data && self.active.is_none();
                    if kit::rail_item(ui, Section::Data, "Sync", on, 0, h).on_hover_text(t!("Sicherung, Übertragen und Synchronisierung", "Backup, transfer and sync")).clicked() {
                        self.go(Section::Data);
                    }
                });
            });
    }

    /// One tab's content, whatever kind it is, in the space `ui` has (the whole area,
    /// or one half of a split).
    pub(crate) fn pane_view(&mut self, ui: &mut egui::Ui, i: usize, covered: bool) {
        let Some(s) = self.sessions.get(i) else { return };
        if s.embed.is_some() {
            self.window_view(ui, i)
        } else if s.vnc.is_some() {
            self.vnc_view(ui, i)
        } else if s.rustdesk.is_some() {
            self.rustdesk_view(ui, i)
        } else if s.rdp.as_ref().is_some_and(|t| t.full_window.is_some()) {
            // The session shows in its full-screen window.
            let back = ui
                .centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(ui.available_height() * 0.4);
                        ui.label(egui::RichText::new(t!("Diese Verbindung läuft im Vollbild.", "This connection is running in full screen.")).color(crate::theme::TERM_FG()));
                        ui.add_space(8.0);
                        ui.button(t!("Zurück in den Tab", "Back to the tab")).clicked()
                    })
                    .inner
                })
                .inner;
            if back {
                if let Some(t) = self.sessions[i].rdp.as_mut() {
                    t.full_window = None;
                }
            }
        } else if s.rdp.is_some() {
            self.rdp_view(ui, i)
        } else if s.web.is_some() {
            self.web_view(ui, i, covered)
        } else {
            self.terminal_view(ui, i)
        }
    }

    /// The bar on top: the overview tab, one tab per session, then the command line,
    /// the sync light and the lock.
    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let shown_now = self.shown_tabs();
        let (mut beside, mut unsplit, mut save_ws) = (None, false, false);
        let in_session = self.active.is_some_and(|i| i < self.sessions.len());
        let in_terminal = self.active.is_some_and(|i| {
            self.sessions.get(i).is_some_and(|s| s.embed.is_none() && s.rdp.is_none() && s.vnc.is_none() && s.rustdesk.is_none() && s.web.is_none())
        });
        egui::Panel::top("tabs")
            .exact_size(kit::TABS_H)
            .frame(egui::Frame::new().fill(theme::SIDEBAR()).inner_margin(Margin { left: 8, right: 10, top: 0, bottom: 0 }))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let (r, _) = kit::session_tab(ui, t!("Übersicht", "Overview"), TabMark::Home, true, !in_session, false);
                    if r.clicked() {
                        self.active = None;
                    }
                    // What stays on the right; the tabs scroll in what is left.
                    let wide = ui.available_width() > 760.0;
                    let update = matches!(self.update, crate::updates::State::Ready { .. } | crate::updates::State::Hint { .. });
                    let right_w = if wide { 220.0 } else { 44.0 }
                        + 48.0
                        + if self.lock.active() { 44.0 } else { 0.0 }
                        + if update { 110.0 } else { 0.0 }
                        + if in_terminal { 124.0 } else { 0.0 };
                    let tabs_w = (ui.available_width() - right_w).max(120.0);
                    let mut close = None;
                    let mut close_others = None;
                    let mut again = None;
                    ui.allocate_ui_with_layout(Vec2::new(tabs_w, 36.0), Layout::left_to_right(Align::Center), |ui| {
                        egui::ScrollArea::horizontal()
                            .id_salt("tabs_scroll")
                            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    for i in 0..self.sessions.len() {
                                        let s = &self.sessions[i];
                                        let live = s.is_live() || (s.program.is_empty() && s.embed.is_none() && s.rdp.is_none() && s.vnc.is_none() && s.rustdesk.is_none() && s.web.is_none());
                                        let on = shown_now.contains(&i);
                                        let (r, closed) = kit::session_tab(ui, &s.title, mark_of(s), live, on, true);
                                        if on && self.focus_terminal {
                                            r.scroll_to_me(None);
                                        }
                                        if r.clicked() && !closed {
                                            self.active = Some(i);
                                            self.last_session = Some(i);
                                            self.focus_terminal = true;
                                        }
                                        if closed {
                                            close = Some(i);
                                        }
                                        let host = s.host_id;
                                        r.context_menu(|ui| {
                                            if host.is_some() && ui.button(t!("Noch einmal öffnen", "Open once more")).clicked() {
                                                again = Some(i);
                                                ui.close();
                                            }
                                            if shown_now.len() == 2 && on {
                                                if host.is_some() && ui.button(t!("Als Arbeitsbereich speichern …", "Save as workspace …")).clicked() {
                                                    save_ws = true;
                                                    ui.close();
                                                }
                                                if ui.button(t!("Geteilte Ansicht beenden", "End split view")).clicked() {
                                                    unsplit = true;
                                                    ui.close();
                                                }
                                            } else if !on && shown_now.len() == 1 && ui.button(t!("Neben dem gezeigten Tab anzeigen", "Show next to the displayed tab")).clicked() {
                                                beside = Some(i);
                                                ui.close();
                                            }
                                            if ui.button(t!("Schließen", "Close")).clicked() {
                                                close = Some(i);
                                                ui.close();
                                            }
                                            if ui.button(t!("Alle anderen schließen", "Close all others")).clicked() {
                                                close_others = Some(i);
                                                ui.close();
                                            }
                                        });
                                    }
                                    let plus = kit::icon_button(ui, &tf!("Neues lokales Terminal ({})", "New local terminal ({})", kit::shortcut("L")), |p, c, col| {
                                        let s = Stroke::new(1.5, col);
                                        p.line_segment([c + Vec2::new(-5.0, 0.0), c + Vec2::new(5.0, 0.0)], s);
                                        p.line_segment([c + Vec2::new(0.0, -5.0), c + Vec2::new(0.0, 5.0)], s);
                                    });
                                    if plus.clicked() {
                                        self.local_terminal(&ctx);
                                    }
                                });
                            });
                    });
                    if let Some(i) = again {
                        self.open_again(&ctx, i);
                    }
                    if let Some(i) = beside {
                        self.show_beside(i);
                    }
                    if save_ws {
                        self.save_split_as_workspace(&ctx);
                    }
                    if unsplit {
                        self.split = None;
                    }
                    if let Some(keep) = close_others {
                        for i in (0..self.sessions.len()).rev() {
                            if i != keep {
                                self.close_session(i);
                            }
                        }
                    } else if let Some(i) = close {
                        self.close_session(i);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.add_space(0.0);
                        if self.lock.active() {
                            let b = kit::icon_button(ui, t!("Sperren – entsperren mit Windows Hello", "Lock – unlock with Windows Hello"), |p, c, col| {
                                let s = Stroke::new(1.5, col);
                                p.rect_stroke(Rect::from_center_size(c + Vec2::new(0.0, 2.5), Vec2::new(11.0, 8.0)), 2.0, s, egui::StrokeKind::Middle);
                                p.line_segment([c + Vec2::new(-3.5, -1.5), c + Vec2::new(-3.5, -4.0)], s);
                                p.line_segment([c + Vec2::new(3.5, -1.5), c + Vec2::new(3.5, -4.0)], s);
                                p.line_segment([c + Vec2::new(-3.5, -4.0), c + Vec2::new(-1.5, -6.0)], s);
                                p.line_segment([c + Vec2::new(3.5, -4.0), c + Vec2::new(1.5, -6.0)], s);
                                p.line_segment([c + Vec2::new(-1.5, -6.0), c + Vec2::new(1.5, -6.0)], s);
                            });
                            if b.clicked() {
                                self.lock_now();
                            }
                        }
                        self.sync_light(ui);
                        self.update_badge(ui);
                        // The command line; in a narrow window its magnifier alone.
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(if wide { 214.0 } else { 38.0 }, 36.0), Sense::click());
                        let p = ui.painter();
                        p.rect_filled(r, 10.0, if resp.hovered() { theme::SURFACE_HI() } else { theme::SURFACE() });
                        p.rect_stroke(r, 10.0, Stroke::new(1.0, theme::BORDER()), egui::StrokeKind::Inside);
                        let c = Pos2::new(r.left() + 18.0, r.center().y - 1.0);
                        p.circle_stroke(c, 5.0, Stroke::new(1.6, theme::TEXT_DIM()));
                        p.line_segment([c + Vec2::new(3.7, 3.7), c + Vec2::new(7.5, 7.5)], Stroke::new(1.6, theme::TEXT_DIM()));
                        if wide {
                            p.text(Pos2::new(r.left() + 34.0, r.center().y), Align2::LEFT_CENTER, t!("Verbinden mit …", "Connect to …"), FontId::proportional(15.0), theme::TEXT_DIM());
                            p.text(Pos2::new(r.right() - 11.0, r.center().y), Align2::RIGHT_CENTER, if cfg!(target_os = "macos") { "⌘K" } else { t!("Strg K", "Ctrl K") }, FontId::monospace(13.0), theme::TEXT_DIM());
                        }
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(t!("Host suchen und verbinden", "Search and connect to a host")).clicked() {
                            self.palette = Some((String::new(), 0));
                        }
                        if in_terminal {
                            let t = if self.term_panel { tf!("Snippet-Leiste ausblenden ({})", "Hide snippet bar ({})", kit::shortcut(".")) } else { tf!("Snippet-Leiste einblenden ({})", "Show snippet bar ({})", kit::shortcut(".")) };
                            if kit::choice(ui, self.term_panel, "{ } Snippets").on_hover_text(t).clicked() {
                                self.term_panel = !self.term_panel;
                            }
                        }
                    });
                });
            });
    }

    /// Starts the background check once and takes its answers (src/updates.rs). Not in
    /// the preview, the demo or with `RC_UPDATE=0`.
    fn update_tick(&mut self, ctx: &egui::Context) {
        // `RC_TEST_UPDATE=<fassung>` (preview): as if that version were loaded and checked.
        if self.update == crate::updates::State::Current && self.update_rx.is_none() {
            if let Ok(v) = std::env::var("RC_TEST_UPDATE") {
                self.update_ask = crate::updates::seen().as_deref() != Some(v.as_str());
                self.update = crate::updates::State::Ready { version: v, path: std::path::PathBuf::new() };
            }
        }
        if self.update_rx.is_none() && !self.demo && crate::updates::enabled() && !std::env::args().any(|a| a.starts_with("--screenshot") || a.ends_with("-test")) {
            self.update_rx = Some(crate::updates::watch(env!("CARGO_PKG_VERSION"), ctx.clone()));
        }
        if let Some(rx) = &self.update_rx {
            while let Ok(state) = rx.try_recv() {
                if let crate::updates::State::Failed(e) = &state {
                    // Not worth a message: offline, the Zentrale away … – asked again tomorrow.
                    eprintln!("Update-Zentrale: {e}");
                    continue;
                }
                // A new version asks once by itself, in the middle of the window; after
                // "Später" only the mark at the top stays until the next version.
                if let crate::updates::State::Ready { version, .. } | crate::updates::State::Hint { version, .. } = &state {
                    if crate::updates::seen().as_deref() != Some(version.as_str()) {
                        self.update_ask = true;
                    }
                }
                self.update = state;
            }
        }
        if !self.update_ask {
            return;
        }
        use crate::updates::State;
        let mut close = false;
        crate::kit::modal(ctx, "update_ask", |ui| {
            ui.set_width(480.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            match self.update.clone() {
                State::Ready { version, path } => {
                    ui.label(RichText::new(tf!("Remotes! Commander {version} ist da", "Remotes! Commander {version} is here")).font(crate::theme::heavy(19.0)));
                    ui.add_space(6.0);
                    ui.label(t!("Die neue Fassung ist geladen und geprüft: Signatur und Prüfsumme stimmen.", "The new version has been downloaded and verified: signature and checksum match."));
                    ui.label(if cfg!(windows) {
                        t!("Beim Aktualisieren schließt sich das Programm und startet gleich darauf neu. Offene Verbindungen werden dabei getrennt.", "When updating, the program closes and restarts right afterwards. Open connections are dropped.")
                    } else if cfg!(target_os = "macos") {
                        t!("Beim Aktualisieren schließt sich das Programm, wird ersetzt und startet gleich darauf neu. Offene Verbindungen werden dabei getrennt.", "When updating, the program closes, is replaced and restarts right afterwards. Open connections are dropped.")
                    } else {
                        t!("Das Einspielen fragt nach dem Kennwort des Rechners; die neue Fassung gilt ab dem nächsten Start.", "Installing asks for the computer's password; the new version applies from the next start.")
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(crate::widgets::accent_btn(t!("Jetzt aktualisieren", "Update now"))).clicked() {
                            match crate::updates::install(&path) {
                                Ok(msg) => {
                                    self.toast = Some((msg.clone(), ui.input(|i| i.time) + 8.0));
                                    // Mac: only when the package was merely opened does the old
                                    // version run on – then the mark stays.
                                    let restarts = cfg!(windows) || cfg!(target_os = "macos") && (msg.contains("startet gleich neu") || msg.contains("restarts shortly"));
                                    if !cfg!(target_os = "macos") || restarts {
                                        self.update = State::Current;
                                    }
                                    if restarts {
                                        // The setup (Windows) or the helper (Mac) waits for this window to go.
                                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                                    }
                                }
                                Err(e) => self.toast = Some((e, ui.input(|i| i.time) + 20.0)),
                            }
                            close = true;
                        }
                        if ui.button(t!("Später", "Later")).clicked() {
                            crate::updates::mark_seen(&version);
                            close = true;
                        }
                    });
                }
                State::Hint { version, page } => {
                    ui.label(RichText::new(tf!("Remotes! Commander {version} ist erschienen", "Remotes! Commander {version} has been released")).font(crate::theme::heavy(19.0)));
                    ui.add_space(6.0);
                    ui.label(if crate::updates::HINT_ONLY {
                        t!("Auf der Seite bei GitHub steht, was sich geändert hat, und dort liegen die Pakete. Geladen wurde nichts. Den Hinweis können Sie unter Einstellungen › Sicherheit und Freigaben abschalten.", "The page on GitHub says what has changed and holds the packages. Nothing has been downloaded. You can turn this notice off under Settings › Security and sharing.")
                    } else {
                        t!("Für den Mac liegt in dieser Fassung kein Paket in der Update-Zentrale. Die Seite zeigt, was es dort gibt.", "There is no Mac package in the update center for this version. The page shows what is available there.")
                    });
                    ui.add_space(4.0);
                    if cfg!(target_os = "macos") { ui.label(RichText::new(t!("Ein im Browser geladenes Paket ist nicht von Apple notarisiert: Meldet macOS beim Start, es könne die App nicht überprüfen, unter Systemeinstellungen › Datenschutz & Sicherheit auf „Dennoch öffnen“ klicken.", "A package downloaded in the browser isn't notarized by Apple: if macOS says at launch that it can't check the app, click “Open Anyway” under System Settings › Privacy & Security.")).small().weak()); }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(crate::widgets::accent_btn(t!("Seite öffnen", "Open page"))).clicked() {
                            let _ = crate::web::open_in_browser(&page);
                            close = true;
                        }
                        if ui.button(t!("Später", "Later")).clicked() {
                            crate::updates::mark_seen(&version);
                            close = true;
                        }
                    });
                }
                _ => close = true,
            }
        });
        if close {
            self.update_ask = false;
        }
    }

    /// A small "Update" mark next to the sync light once a newer version is there.
    fn update_badge(&mut self, ui: &mut egui::Ui) {
        let version = match &self.update {
            crate::updates::State::Ready { version, .. } | crate::updates::State::Hint { version, .. } => version.clone(),
            _ => return,
        };
        let b = ui
            .add(egui::Button::new(RichText::new(format!("Update {version}")).color(theme::ACCENT())).fill(theme::ACCENT_DARK()))
            .on_hover_text(t!("Eine neue Fassung von Remotes! Commander ist da", "A new version of Remotes! Commander is available"));
        if b.clicked() {
            self.update_ask = true;
        }
    }

    /// The state of the synchronisation as a shape: tick in step, two arrows while it
    /// works, triangle when the place isn't reached, dash when it isn't set up. A click
    /// opens its page.
    fn sync_light(&mut self, ui: &mut egui::Ui) {
        let (enabled, offline, running, status) = if self.demo { (true, false, false, None) } else { crate::sync::light() };
        let (state, text) = if !enabled {
            (Some(kit::State::Unknown), t!("Synchronisierung ist nicht eingerichtet", "Sync is not set up").to_string())
        } else if offline {
            (Some(kit::State::Attention), t!("Speicherort nicht erreichbar – es wird mit der Kopie auf diesem Gerät gearbeitet", "Storage location not reachable – working with the copy on this device").to_string())
        } else if running {
            (None, t!("Synchronisiert …", "Syncing …").to_string())
        } else {
            (Some(kit::State::Good), t!("Synchronisiert", "Synced").to_string())
        };
        let text = match status {
            Some(s) if !s.is_empty() => format!("{text}\n{s}"),
            _ => text,
        };
        let b = kit::icon_button(ui, &text, |p, c, col| match state {
            Some(s) => kit::state_shape(p, c, 18.0, s),
            None => crate::widgets::nav_icon(p, Section::Forwarding, c, col),
        });
        if b.clicked() {
            self.go(Section::Data);
        }
    }

    /// Opens the same connection a tab has once more.
    fn open_again(&mut self, ctx: &egui::Context, i: usize) {
        let Some(s) = self.sessions.get(i) else { return };
        let Some(id) = s.host_id else { return };
        match mark_of(s) {
            TabMark::Proto(Protocol::Web) => {
                let url = s.web.as_ref().map(|w| w.login.url.clone()).unwrap_or_default();
                let idx = self.vault.host(id).and_then(|h| h.web.iter().position(|w| w.url == url)).unwrap_or(0);
                self.connect_web(ctx, id, idx, false);
            }
            TabMark::Proto(p) => self.open_protocol(ctx, id, p, false),
            _ => {}
        }
    }

    // ── Web pages ───────────────────────────────────────────────────────

    /// Opens the host's web page number `index` in a tab, or (`browser`) in the
    /// system's browser, where nothing is filled in.
    pub(crate) fn connect_web(&mut self, ctx: &egui::Context, host_id: u64, index: usize, browser: bool) {
        let Some(host) = self.vault.host(host_id).cloned() else { return };
        let Some(login) = host.web.get(index).cloned() else {
            self.toast(ctx, t!("Für diesen Host ist keine Weboberfläche eingetragen", "No web interface is set for this host"));
            return;
        };
        if login.url.trim().is_empty() {
            self.toast(ctx, t!("Die Adresse der Weboberfläche fehlt (Host bearbeiten › Web)", "The web interface address is missing (Edit host › Web)"));
            return;
        }
        if self.not_in_preview(ctx) {
            return;
        }
        if let Some(h) = self.vault.hosts.iter_mut().find(|h| h.id == host_id) {
            h.last_connected = model::now();
        }
        self.vault.log(host.display_name(), &login.origin(), "Web");
        self.dirty = true;
        if browser || !crate::web::IN_TAB {
            match crate::web::open_in_browser(&login.full_url()) {
                Ok(_) => self.toast(ctx, t!("Im Browser geöffnet", "Opened in browser")),
                Err(e) => self.toast(ctx, tf!("Der Browser konnte nicht geöffnet werden: {e}", "The browser could not be opened: {e}")),
            }
            return;
        }
        let title = format!("{} · {}", host.display_name(), login.display_name());
        let tab = crate::web::WebTab::new(&login);
        // The certificate this device has seen for the page before, if any.
        tab.state.lock().unwrap().cert_known = self.vault.web_certs.get(&login.origin()).cloned();
        self.open_session(Session::web(title, Some(host.id), tab));
    }

    /// A web tab: back, forward, reload, home, the address, and the page below.
    fn web_view(&mut self, ui: &mut egui::Ui, i: usize, covered: bool) {
        let ctx = ui.ctx().clone();
        let Some(tab) = self.sessions[i].web.as_ref() else { return };
        let (url, loading, error) = (tab.url(), tab.loading(), tab.error.clone());
        let can_fill = !tab.login.username.is_empty() || !tab.login.password.is_empty();
        let own_cert = tab.login.self_signed;
        let origin = tab.login.origin();
        // What the page's certificate check reported since the last frame.
        let (cert_new, cert_changed, cert_known) = {
            let mut s = tab.state.lock().unwrap();
            (s.cert_new.take(), s.cert_changed.clone(), s.cert_known.clone())
        };
        if let Some(fp) = cert_new {
            self.vault.web_certs.insert(origin.clone(), fp);
            self.dirty = true;
            self.toast(&ctx, tf!("Zertifikat von {} gemerkt – ändert es sich, fragt die App nach", "Certificate of {} remembered – if it changes, the app will ask", origin.split("://").nth(1).unwrap_or(&origin)));
        }
        let own_tip = match &cert_known {
            Some(fp) => tf!("Verschlüsselt mit dem eigenen Zertifikat der Seite – dem, das dieses Gerät sich gemerkt hat (SHA-256 {} …)", "Encrypted with the site's own certificate – the one this device has remembered (SHA-256 {} …)", crate::web::fingerprint_groups(&fp[..fp.len().min(16)])),
            None => t!("Verschlüsselt mit dem eigenen Zertifikat der Seite (nicht von einer Stelle bestätigt)", "Encrypted with the site's own certificate (not confirmed by any authority)").to_string(),
        };
        let (mut accept_cert, mut close_tab) = (false, false);
        let (mut back, mut fwd, mut reload, mut home, mut fill, mut browser) = (false, false, false, false, false, false);
        egui::Panel::top("web_bar")
            .exact_size(kit::BAR_H)
            .frame(egui::Frame::new().fill(theme::SURFACE()).inner_margin(Margin::symmetric(10, 5)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let arrow = |p: &egui::Painter, c: Pos2, col, dir: f32| {
                        let s = Stroke::new(1.6, col);
                        p.line_segment([c + Vec2::new(-5.0 * dir, 0.0), c + Vec2::new(5.0 * dir, 0.0)], s);
                        p.line_segment([c + Vec2::new(-5.0 * dir, 0.0), c + Vec2::new(-1.0 * dir, -4.0)], s);
                        p.line_segment([c + Vec2::new(-5.0 * dir, 0.0), c + Vec2::new(-1.0 * dir, 4.0)], s);
                    };
                    back = kit::icon_button(ui, t!("Zurück", "Back"), |p, c, col| arrow(p, c, col, 1.0)).clicked();
                    fwd = kit::icon_button(ui, t!("Vor", "Forward"), |p, c, col| arrow(p, c, col, -1.0)).clicked();
                    reload = kit::icon_button(ui, t!("Neu laden", "Reload"), |p, c, col| {
                        let s = Stroke::new(1.6, col);
                        let pts: Vec<Pos2> = (0..=14).map(|k| {
                            let a = 0.6 + k as f32 / 14.0 * 5.0;
                            c + Vec2::new(a.cos() * 5.5, a.sin() * 5.5)
                        }).collect();
                        let end = pts[14];
                        p.add(egui::Shape::line(pts, s));
                        p.line_segment([end, end + Vec2::new(-4.0, -0.5)], s);
                        p.line_segment([end, end + Vec2::new(0.5, -4.0)], s);
                    }).clicked();
                    home = kit::icon_button(ui, t!("Zur gespeicherten Adresse", "To the saved address"), |p, c, col| {
                        let s = Stroke::new(1.6, col);
                        p.line_segment([c + Vec2::new(-6.0, 0.0), c + Vec2::new(0.0, -6.0)], s);
                        p.line_segment([c + Vec2::new(6.0, 0.0), c + Vec2::new(0.0, -6.0)], s);
                        p.rect_stroke(Rect::from_min_max(c + Vec2::new(-4.0, 0.0), c + Vec2::new(4.0, 6.0)), 1.0, s, egui::StrokeKind::Middle);
                    }).clicked();
                    ui.add_space(8.0);
                    let secure = url.starts_with("https://");
                    let (state, tip) = if error.is_some() {
                        (Some(kit::State::Broken), t!("Die Seite konnte nicht geöffnet werden", "The page could not be opened"))
                    } else if cert_changed.is_some() {
                        (Some(kit::State::Broken), t!("Das Zertifikat der Seite hat sich geändert – nichts wurde geladen", "The site's certificate has changed – nothing was loaded"))
                    } else if loading {
                        (None, t!("Lädt …", "Loading …"))
                    } else if secure && own_cert {
                        (Some(kit::State::Attention), own_tip.as_str())
                    } else if secure {
                        (Some(kit::State::Good), t!("Verschlüsselt (https)", "Encrypted (https)"))
                    } else {
                        (Some(kit::State::Unknown), t!("Unverschlüsselt (http) – nur im eigenen Netz verwenden", "Unencrypted (http) – use only on your own network"))
                    };
                    let (sr, sresp) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                    match state {
                        Some(s) => kit::state_shape(ui.painter(), sr.center(), 17.0, s),
                        None => egui::Spinner::new().size(16.0).paint_at(ui, sr.shrink(2.0)),
                    }
                    sresp.on_hover_text(tip);
                    ui.add_space(4.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        browser = ui.button(t!("Im Browser", "In browser")).on_hover_text(t!("Diese Adresse im Browser des Systems öffnen", "Open this address in the system browser")).clicked();
                        if can_fill {
                            fill = ui.button(t!("Anmeldung ausfüllen", "Fill in login")).on_hover_text(t!("Trägt Benutzer und Kennwort in das Anmeldeformular ein", "Fills in the user name and password in the login form")).clicked();
                        }
                        let w = ui.available_width();
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let shown = crate::widgets::fit(ui, &url, FontId::monospace(12.5), w - 8.0);
                            ui.label(RichText::new(shown).monospace().size(14.0).color(theme::TEXT_DIM()));
                        });
                    });
                });
            });
        let rect = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BG()))
            .show(ui, |ui| {
                let r = ui.max_rect();
                if let Some((known, shown)) = &cert_changed {
                    // The page itself is hidden while this is asked (see below).
                    ui.vertical_centered(|ui| {
                        ui.add_space((r.height() * 0.22).max(24.0));
                        ui.label(RichText::new(t!("Das Zertifikat dieser Seite hat sich geändert", "This site's certificate has changed")).font(crate::theme::heavy(18.0)).color(theme::DANGER()));
                        ui.add_space(8.0);
                        ui.label(RichText::new(tf!(
                            "{origin} zeigt ein anderes Zertifikat als das, das dieses Gerät sich gemerkt hat.\nDas kommt nach einer Neuinstallation oder Erneuerung des Zertifikats vor – oder wenn sich etwas\nzwischen dieses Gerät und die Seite geschoben hat. Die Seite wurde nicht geladen, die Anmeldung nicht ausgefüllt.", "{origin} presents a different certificate than the one this device remembered.\nThis happens after a reinstall or renewal of the certificate – or when something has\ncome between this device and the site. The page was not loaded, the sign-in was not filled in."
                        )).color(theme::TEXT_DIM()));
                        ui.add_space(12.0);
                        ui.label(RichText::new(tf!("Gemerkt:        {}", "Remembered:     {}", crate::web::fingerprint_groups(known))).monospace().size(13.5));
                        ui.label(RichText::new(tf!("Jetzt gezeigt:  {}", "Shown now:      {}", crate::web::fingerprint_groups(shown))).monospace().size(13.5));
                        ui.add_space(16.0);
                        ui.horizontal(|ui| {
                            ui.add_space((ui.available_width() - 330.0).max(0.0) / 2.0);
                            close_tab = ui.button(t!("Tab schließen", "Close tab")).clicked();
                            ui.add_space(8.0);
                            accept_cert = ui.button(t!("Neues Zertifikat annehmen und laden", "Accept new certificate and load")).clicked();
                        });
                    });
                } else {
                    ui.centered_and_justified(|ui| {
                        let text = match &error {
                            Some(e) => e.clone(),
                            None => t!("Die Seite wird geöffnet …", "Opening the page …").to_string(),
                        };
                        ui.label(RichText::new(text).color(theme::TEXT_DIM()));
                    });
                }
                r
            })
            .inner;
        let ppp = ctx.pixels_per_point();
        let px = (
            (rect.min.x * ppp).round() as i32,
            (rect.min.y * ppp).round() as i32,
            (rect.width() * ppp).round().max(1.0) as i32,
            (rect.height() * ppp).round().max(1.0) as i32,
        );
        let parent = crate::web::parent();
        let focus = self.focus_terminal;
        self.focus_terminal = false;
        if accept_cert {
            if let Some((_, shown)) = &cert_changed {
                self.vault.web_certs.insert(origin.clone(), shown.clone());
                self.dirty = true;
            }
        }
        if let Some(t) = self.sessions[i].web.as_mut() {
            if accept_cert {
                if let Some((_, shown)) = &cert_changed {
                    let mut s = t.state.lock().unwrap();
                    s.cert_known = Some(shown.clone());
                    s.cert_changed = None;
                }
                home = true;
            }
            // While the question about a changed certificate is up, the page stays hidden.
            let asking = cert_changed.is_some() && !accept_cert;
            t.drive(parent, if covered || asking { None } else { Some(px) }, &ctx);
            if back {
                t.back();
            }
            if fwd {
                t.forward();
            }
            if reload {
                t.reload();
            }
            if home {
                t.home();
            }
            if fill {
                t.fill_again();
            }
            if focus {
                t.focus();
            }
            if browser {
                let _ = crate::web::open_in_browser(&t.url());
            }
        }
        if close_tab {
            self.close_session(i);
        }
    }

    /// The steps of `--web-test <url> --focus-test`: a local terminal tab and a web tab;
    /// the page takes the keyboard, then the terminal tab is chosen again as with a
    /// click. Prints who has the keyboard before and after (Windows).
    pub fn focus_test_step(&mut self, ctx: &egui::Context, url: &str, frame: u32) -> Option<String> {
        match frame {
            3 => {
                self.local_terminal(ctx);
                let id = self.vault.new_id();
                self.vault.hosts.push(model::Host {
                    id,
                    label: t!("Fokustest", "Focus test").into(),
                    address: "127.0.0.1".into(),
                    ssh: false,
                    web: vec![model::WebLogin { label: "Test".into(), url: url.into(), ..Default::default() }],
                    ..Default::default()
                });
                self.connect_web(ctx, id, 0, false);
                None
            }
            // Keys only go to the window in front.
            200 => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                None
            }
            // The page is there: the click into it.
            240 => {
                if let Some(t) = self.sessions.iter().find_map(|s| s.web.as_ref()) {
                    t.focus();
                }
                None
            }
            300 => {
                self.focus_note = tf!("auf der Webseite: unser Fenster hat die Tastatur = {:?}", "on the web page: our window has the keyboard = {:?}", crate::web::main_window_has_focus());
                if std::env::var_os("RC_FOCUS_TRACE").is_some() {
                    eprintln!("[fokus] gate={} pal={} conf={} pend={} tabs={} web={} aktiv={:?} shown_child={:?} {}", self.lock.active(), self.palette.is_some(), self.confirm.is_some(), self.pending_run.is_some(), self.sessions.len(), self.sessions.iter().filter(|s| s.web.is_some()).count(), self.active, self.shown_child, crate::web::focus_state());
                }
                // The click on the terminal's tab.
                self.active = Some(0);
                self.last_session = Some(0);
                self.focus_terminal = true;
                None
            }
            360 => Some(tf!(
                "{} | zurück im Terminal: unser Fenster hat die Tastatur = {:?}", "{} | back in the terminal: our window has the keyboard = {:?}",
                self.focus_note,
                crate::web::main_window_has_focus()
            )),
            _ => None,
        }
    }

    /// The steps of `--web-test <url> --split-test`: a local terminal and a web page are
    /// saved as a workspace and opened through it. Prints where the page was placed.
    pub fn split_test_step(&mut self, ctx: &egui::Context, url: &str, frame: u32) -> Option<String> {
        match frame {
            3 => {
                let id = self.vault.new_id();
                self.vault.hosts.push(model::Host {
                    id,
                    label: "Splittest".into(),
                    address: "127.0.0.1".into(),
                    ssh: false,
                    web: vec![
                        model::WebLogin { label: t!("Andere", "Other").into(), url: "http://127.0.0.1:9/".into(), ..Default::default() },
                        model::WebLogin { label: "Test".into(), url: url.into(), ..Default::default() },
                    ],
                    ..Default::default()
                });
                // Two pages of the same host side by side: the workspace has to pick the right ones.
                let pane = |n: usize, h: &model::Host| {
                    let mut p = model::Pane { host_id: h.id, kind: model::Protocol::Web.key().into(), ..Default::default() };
                    p.point_at_web(h, n);
                    p
                };
                let h = self.vault.host(id).cloned().unwrap();
                self.vault.workspaces.push(model::Workspace { id: 77, name: "Test".into(), left: pane(1, &h), right: pane(1, &h) });
                self.vault.workspaces[0].left = pane(0, &h);
                self.open_workspace(ctx, 77);
                None
            }
            240 => {
                let win = ctx.input(|i| i.viewport_rect()).size() * ctx.pixels_per_point();
                let tabs: Vec<String> = self
                    .sessions
                    .iter()
                    .map(|s| format!("{} {:?}", s.web.as_ref().map(|w| w.login.label.clone()).unwrap_or_default(), s.web.as_ref().and_then(|w| w.placed())))
                    .collect();
                Some(format!("fenster={}x{} split={:?} gezeigt={:?} | {}", win.x as i32, win.y as i32, self.split, self.shown_tabs(), tabs.join(" | ")))
            }
            _ => None,
        }
    }

    /// The steps of `--web-test`: frame 3 opens the page with a test sign-in; from then
    /// on the page's title is watched. Returns the line to print when done.
    pub fn web_test_step(&mut self, ctx: &egui::Context, url: &str, frame: u32) -> Option<String> {
        if frame == 3 {
            let id = self.vault.new_id();
            self.vault.hosts.push(model::Host {
                id,
                label: "Webtest".into(),
                address: "127.0.0.1".into(),
                ssh: false,
                web: vec![model::WebLogin {
                    id: 0,
                    label: "Test".into(),
                    url: url.into(),
                    username: "tester".into(),
                    password: "geheim\"1".into(),
                    fill: true,
                    submit: std::env::args().any(|a| a == "--web-test-submit"),
                    // `--web-test-own-cert`: the page brings its own certificate.
                    self_signed: std::env::args().any(|a| a == "--web-test-own-cert"),
                }],
                ..Default::default()
            });
            // `RC_TEST_CERT_KNOWN`: the fingerprint this device "remembers" for the page.
            if let Ok(fp) = std::env::var("RC_TEST_CERT_KNOWN") {
                let origin = self.vault.hosts.last().map(|h| h.web[0].origin()).unwrap_or_default();
                self.vault.web_certs.insert(origin, fp);
            }
            self.connect_web(ctx, id, 0, false);
            return None;
        }
        let tab = self.sessions.iter().find_map(|s| s.web.as_ref())?;
        if let Some(e) = &tab.error {
            return Some(format!("FEHLER {e}"));
        }
        let st = tab.state.lock().unwrap();
        if let Some((known, shown)) = &st.cert_changed {
            return Some(format!("ZERTIFIKAT GEÄNDERT gemerkt={known} gezeigt={shown} titel={:?}", st.title));
        }
        let remembered = self.vault.web_certs.values().next().cloned().unwrap_or_default();
        let want_sent = std::env::args().any(|a| a == "--web-test-submit");
        if st.title.starts_with("SENT ") || (!want_sent && st.title.starts_with("OK ")) {
            return Some(format!("{} | {} | zertifikat={}", st.title, st.url, if remembered.is_empty() { "-" } else { &remembered }));
        }
        if frame > 3000 {
            return Some(format!("ZEIT ABGELAUFEN titel={:?} url={:?} lädt={}", st.title, st.url, st.loading));
        }
        None
    }

    /// The steps of `--rdp-test <address>`: opens Remote Desktop to that address in a tab
    /// and reports how far it got. With `RC_TEST_VAULT` naming a vault file, the host with
    /// that address (its user and password) is taken from there; nothing of it is printed.
    pub fn rdp_test_step(&mut self, ctx: &egui::Context, addr: &str, frame: u32) -> Option<String> {
        // `--rdp-test settings`: no connection, only what the control takes over.
        #[cfg(windows)]
        if addr == "settings" {
            if frame < 3 || crate::web::parent() == 0 {
                return None;
            }
            return Some(match crate::rdpax::EmbeddedSession::create(crate::web::parent()) {
                Ok(s) => {
                    let cred = crate::rdpax::EffectiveCredential { username: String::new(), password: String::new() };
                    s.configure("Test", &crate::rdpax::RdpSettings { server: "192.0.2.1".into(), ..Default::default() }, &cred, (1280, 800));
                    s.readback()
                }
                Err(e) => format!("FEHLER {e}"),
            });
        }
        if frame == 3 {
            // "host:port" (e.g. a test server on another port).
            let (address, port) = match addr.rsplit_once(':') {
                Some((h, p)) if p.parse::<u16>().is_ok() && !h.contains(':') => (h.to_string(), p.parse().unwrap_or(0)),
                _ => (addr.to_string(), 0),
            };
            let mut host = model::Host { address, rdp_port: port, label: "RDP-Test".into(), ssh: false, rdp: true, ..Default::default() };
            if let Ok(user) = std::env::var("RC_TEST_USER") {
                host.windows_user = user;
            }
            if let Some(path) = std::env::var_os("RC_TEST_VAULT") {
                let found = crate::protect::read(std::path::Path::new(&path))
                    .and_then(|t| serde_json::from_str::<model::Vault>(&t).ok())
                    .and_then(|v| v.hosts.into_iter().find(|h| h.rdp && h.address.trim().eq_ignore_ascii_case(addr)));
                match found {
                    Some(h) => {
                        println!("Host im Tresor gefunden: Benutzer {}, Kennwort {}", if h.windows_login().is_empty() { t!("fehlt", "missing") } else { "gesetzt" }, if h.windows_password.is_empty() { t!("fehlt", "missing") } else { "gesetzt" });
                        host = h;
                        if port != 0 {
                            host.rdp_port = port;
                        }
                    }
                    None => println!("Kein RDP-Host mit dieser Adresse im Tresor"),
                }
            }
            // `RC_TEST_PW` stands in for the password (a wrong one shows the refusal).
            if let Ok(pw) = std::env::var("RC_TEST_PW") {
                host.windows_password = pw;
            }
            host.id = self.vault.new_id();
            let id = host.id;
            self.vault.hosts.push(host);
            // `RC_TEST_VOLLBILD=1`: as "Vollbild" (on the own core a full-screen window).
            self.connect_rdp(ctx, id, std::env::var("RC_TEST_VOLLBILD").is_ok_and(|v| v == "1"));
            return None;
        }
        let tab = self.sessions.iter().find_map(|s| s.rdp.as_ref())?;
        if tab.connected() {
            // `RC_TEST_HOLD` keeps the session up for that many frames, to look at it.
            let hold: u32 = std::env::var("RC_TEST_HOLD").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
            static SINCE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let first = SINCE.load(std::sync::atomic::Ordering::Relaxed);
            if first == 0 {
                SINCE.store(frame, std::sync::atomic::Ordering::Relaxed);
            }
            if hold > 0 && (first == 0 || frame - first < hold) {
                return None;
            }
            // The native tab: only with its picture there.
            if tab.native.is_some() && !tab.logged_in() {
                return None;
            }
            if tab.native.as_ref().is_some_and(|n| !n.test_pointer_settled()) {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
                return None;
            }
            return Some(if tab.native.is_some() { "VERBUNDEN (eigener Kern, Bild da)".into() } else { "VERBUNDEN".into() });
        }
        if let Some(a) = &tab.ask {
            return Some(format!("ANMELDUNG GEFRAGT: {}", a.message.clone().unwrap_or_else(|| t!("kein Kennwort gespeichert", "no password saved").into())));
        }
        if !tab.is_live() {
            return Some(format!("GETRENNT: {}", tab.error.clone().unwrap_or_default()));
        }
        None
    }

    /// `--rd-test <id>`: the built-in RustDesk client against that ID, without a
    /// password (`RC_TEST_PW` gives one). Reports how far it got.
    pub fn rd_test_step(&mut self, ctx: &egui::Context, id: &str, frame: u32) -> Option<String> {
        if frame == 3 {
            let mut host = model::Host { label: "RustDesk-Test".into(), ssh: false, rustdesk: true, rustdesk_id: id.into(), ..Default::default() };
            if let Ok(pw) = std::env::var("RC_TEST_PW") {
                host.rustdesk_password = pw;
            }
            host.id = self.vault.new_id();
            let hid = host.id;
            self.vault.hosts.push(host);
            self.connect_rustdesk_builtin_for_test(ctx, hid);
            return None;
        }
        let tab = self.sessions.iter().find_map(|s| s.rustdesk.as_ref())?;
        let hold: u32 = std::env::var("RC_TEST_HOLD").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        static SINCE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let done = match &tab.status {
            crate::rustdesk_tab::Status::Password { .. } => Some("PASSWORT GEFRAGT".to_string()),
            crate::rustdesk_tab::Status::Unproven => Some("UNGEPRÜFT, NACHGEFRAGT".to_string()),
            crate::rustdesk_tab::Status::TwoFactor { .. } => Some("2FA GEFRAGT".to_string()),
            crate::rustdesk_tab::Status::Connected => Some("VERBUNDEN".to_string()),
            crate::rustdesk_tab::Status::Failed(m) => Some(format!("FEHLER: {m}")),
            crate::rustdesk_tab::Status::Connecting(_) => None,
        }?;
        let first = SINCE.load(std::sync::atomic::Ordering::Relaxed);
        if first == 0 {
            SINCE.store(frame, std::sync::atomic::Ordering::Relaxed);
            return None;
        }
        if frame.saturating_sub(first) < hold.max(30) {
            return None;
        }
        Some(done)
    }

    // ── The command line ────────────────────────────────────────────────

    /// Strg+K: type a few letters of a host, pick the kind of connection, Enter.
    /// Text that matches no host connects there by SSH (`benutzer@adresse -p 2222`).
    fn palette_ui(&mut self, ctx: &egui::Context) {
        let Some((mut text, mut row)) = self.palette.clone() else { return };
        // (host, kind, web page number, label, detail)
        let mut rows: Vec<(u64, Protocol, usize, String, String)> = Vec::new();
        let q = text.trim().to_lowercase();
        let mut hosts: Vec<&model::Host> = self.vault.hosts.iter().filter(|h| model::host_matches(h, &q)).collect();
        hosts.sort_by_key(|h| std::cmp::Reverse(h.last_connected));
        for h in hosts.iter().take(40) {
            for p in h.protocols() {
                if p == Protocol::Web {
                    for (n, w) in h.web.iter().enumerate() {
                        rows.push((h.id, p, n, h.display_name().to_string(), w.display_name()));
                    }
                } else {
                    rows.push((h.id, p, 0, h.display_name().to_string(), h.address.trim().to_string()));
                }
            }
        }
        rows.truncate(60);
        let quick = model::parse_quick(&text);
        let can_quick = rows.is_empty() && !quick.address.is_empty();
        let (mut close, mut run, mut alt) = (false, None, false);
        ctx.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                close = true;
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                row += 1;
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                row = row.saturating_sub(1);
            }
            if i.consume_key(egui::Modifiers::SHIFT, egui::Key::Enter) {
                run = Some(row);
                alt = true;
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
                run = Some(row);
            }
        });
        row = row.min(rows.len().saturating_sub(1));
        // A dim layer over the window; a click on it closes the command line.
        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::unique("palette_shade")).order(egui::Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(r, 0.0, egui::Color32::from_black_alpha(140));
            if resp.clicked() {
                close = true;
            }
        });
        egui::Window::new("palette")
            .title_bar(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .fixed_size([660.0_f32.min(screen.width() - 40.0), 110.0 + (rows.len().clamp(1, 10) as f32) * 45.0])
            .anchor(Align2::CENTER_TOP, [0.0, 90.0])
            .frame(egui::Frame::new().fill(theme::SURFACE()).stroke(Stroke::new(1.0, theme::BORDER())).corner_radius(12).inner_margin(Margin::same(14)))
            .show(ctx, |ui| {
                let before = text.clone();
                let r = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .hint_text(t!("Host suchen – oder benutzer@adresse für eine Schnellverbindung", "Search hosts – or user@address for a quick connect"))
                        .font(FontId::proportional(17.0))
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 8)),
                );
                r.request_focus();
                if text != before {
                    row = 0;
                }
                ui.add_space(6.0);
                if can_quick {
                    ui.horizontal(|ui| {
                        kit::chip(ui, "SSH", theme::PROTO(Protocol::Ssh));
                        ui.label(tf!("Schnellverbindung zu {}", "Quick connect to {}", quick.title()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new("Enter").monospace().small().color(theme::TEXT_DIM()));
                        });
                    });
                } else if rows.is_empty() {
                    ui.label(RichText::new(t!("Kein Host passt dazu.", "No host matches.")).color(theme::TEXT_DIM()));
                }
                egui::ScrollArea::vertical().max_height((rows.len().clamp(1, 10) as f32) * 45.0).auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    for (n, (_, p, _, name, detail)) in rows.iter().enumerate() {
                        let (rr, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::click());
                        let on = n == row;
                        if on {
                            ui.painter().rect_filled(rr, 10.0, theme::ACCENT_DARK());
                            if run.is_none() {
                                resp.scroll_to_me(None);
                            }
                        } else if resp.hovered() {
                            ui.painter().rect_filled(rr, 10.0, theme::SURFACE_HI());
                        }
                        let ir = Rect::from_center_size(Pos2::new(rr.left() + 22.0, rr.center().y), Vec2::splat(28.0));
                        ui.painter().rect_filled(ir, 8.0, theme::tint(theme::PROTO(*p), 0.16));
                        crate::widgets::protocol_icon(ui.painter(), *p, ir.center(), theme::PROTO(*p));
                        let half = rr.width() / 2.0 - 48.0;
                        let name = crate::widgets::fit(ui, name, FontId::proportional(16.0), half);
                        ui.painter().text(Pos2::new(rr.left() + 44.0, rr.center().y), Align2::LEFT_CENTER, name, FontId::proportional(16.0), theme::TEXT());
                        let what = crate::widgets::fit(ui, &format!("{} · {detail}", p.short()), FontId::proportional(14.0), half);
                        ui.painter().text(Pos2::new(rr.right() - 12.0, rr.center().y), Align2::RIGHT_CENTER, what, FontId::proportional(14.0), theme::TEXT_DIM());
                        if resp.clicked() {
                            run = Some(n);
                        } else if resp.secondary_clicked() {
                            run = Some(n);
                            alt = true;
                        }
                    }
                });
                ui.add_space(4.0);
                ui.label(
                    RichText::new(t!("↑ ↓ wählen · Enter öffnet im Tab · Umschalt+Enter im Vollbild oder Fenster", "↑ ↓ choose · Enter opens in a tab · Shift+Enter full screen or window"))
                        .small()
                        .color(theme::TEXT_DIM()),
                );
            });
        if let Some(n) = run {
            if let Some((id, p, web, _, _)) = rows.get(n).cloned() {
                self.palette = None;
                self.selected = Some(id);
                if p == Protocol::Web {
                    self.connect_web(ctx, id, web, alt);
                } else {
                    self.open_protocol(ctx, id, p, alt);
                }
                return;
            }
            if can_quick {
                self.palette = None;
                self.quick = text;
                self.quick_connect(ctx);
                return;
            }
        }
        self.palette = if close { None } else { Some((text, row)) };
    }
}
