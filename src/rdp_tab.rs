//! A Remote Desktop tab: Windows' own RDP control (rdpax.rs) set into the tab as a child
//! window, created once the tab has
//! a size, polled for its state, resized with the tab, hidden with it.

use crate::app::App;
use crate::model::Host;
use eframe::egui;

/// How often the tab asks the control for its state, and how long a new tab size must hold
/// before the remote resolution follows (both estimated).
const POLL: std::time::Duration = std::time::Duration::from_millis(400);
const RESIZE_SETTLE: std::time::Duration = std::time::Duration::from_millis(600);

pub struct RdpTab {
    pub name: String,
    #[cfg(windows)]
    settings: crate::rdpax::RdpSettings,
    #[cfg(windows)]
    cred: crate::rdpax::EffectiveCredential,
    #[cfg(windows)]
    session: Option<crate::rdpax::EmbeddedSession>,
    pending: bool,
    /// The control failed before it ever connected: offer mstsc in the tab instead.
    pub never_connected: bool,
    connected: bool,
    connecting: bool,
    /// Windows asks in its own dialog whether to trust the computer (the control only).
    question: bool,
    pub error: Option<String>,
    last_poll: std::time::Instant,
    area: (i32, i32),
    resize_at: Option<std::time::Instant>,
    /// When Connect was called: the control takes a moment before it reports "connecting".
    started: Option<std::time::Instant>,
    /// The sign-in is asked for in the tab: no password is stored, or it was refused.
    pub ask: Option<Ask>,
    /// Remote Desktop on the own core (the Mac; Windows with RC_RDP=eigen) instead of
    /// Windows' control: rdp_native.rs.
    pub native: Option<crate::rdp_native::Native>,
    /// The sign-in the native tab starts with, once it has a size.
    native_start: Option<(String, String)>,
    /// The own core's session shows in a window of its own, in full screen (the Mac's
    /// "Vollbild"); the tab says so meanwhile. Leaving full screen brings it back.
    pub full_window: Option<eframe::egui::ViewportId>,
}

/// The sign-in form of a Remote Desktop tab.
#[derive(Clone, Default)]
pub struct Ask {
    pub user: String,
    pub password: String,
    pub remember: bool,
    pub message: Option<String>,
}

impl RdpTab {
    pub fn new(host: &Host) -> RdpTab {
        let port = if host.rdp_port == 0 { 3389 } else { host.rdp_port };
        let share = host.rdp_shares();
        let _ = (port, share);
        RdpTab {
            name: host.display_name().to_string(),
            #[cfg(windows)]
            settings: crate::rdpax::RdpSettings::for_test(crate::rdpax::RdpSettings {
                server: host.address.trim().to_string(),
                port,
                redirect_clipboard: share.clipboard,
                redirect_smartcards: share.smartcards,
                redirect_drives: share.drives,
                redirect_devices: share.devices,
                ..Default::default()
            }),
            #[cfg(windows)]
            cred: crate::rdpax::EffectiveCredential {
                username: host.windows_login().to_string(),
                password: host.windows_password.clone(),
            },
            #[cfg(windows)]
            session: None,
            pending: true,
            never_connected: false,
            connected: false,
            connecting: true,
            question: false,
            error: None,
            last_poll: std::time::Instant::now(),
            area: (0, 0),
            resize_at: None,
            started: None,
            // The tab's own sign-in form opens from the bar ("Anmeldung …") or when a stored
            // password is refused. Without a stored password Windows uses the sign-in it has
            // saved for the computer, or asks with its own dialog.
            ask: None,
            native: None,
            native_start: None,
            full_window: None,
        }
    }

    /// The tab on the own core. Without a stored password it asks first: nothing else
    /// on this side could ask for it.
    pub fn new_native(host: &Host) -> RdpTab {
        let mut t = RdpTab::new(host);
        let mut n = crate::rdp_native::Native::new(host.address.trim(), host.rdp_port);
        n.clipboard = host.rdp_shares().clipboard;
        t.native = Some(n);
        t.pending = false;
        let user = host.windows_login().to_string();
        if user.is_empty() || host.windows_password.is_empty() {
            t.connecting = false;
            t.ask = Some(Ask { user, remember: true, ..Default::default() });
        } else {
            t.native_start = Some((user, host.windows_password.clone()));
        }
        t
    }

    /// The native tab: starts when the tab has a size, then follows the session.
    pub fn native_tick(&mut self, ctx: &eframe::egui::Context) {
        use rdp_core::{Failure, Status};
        let Some(n) = self.native.as_mut() else { return };
        // Started once the tab has drawn and knows its size.
        if n.has_area() {
            if let Some((u, p)) = self.native_start.take() {
                n.start(ctx, &u, &p);
            }
        } else if self.native_start.is_some() {
            ctx.request_repaint();
        }
        n.tick(ctx);
        // Not started yet (the tab has no size so far, or the form is open): nothing to follow.
        if self.ask.is_some() || !n.started() {
            return;
        }
        let status = n.status();
        self.connected = status == Status::Connected;
        self.connecting = matches!(status, Status::Connecting(_));
        match status {
            Status::Failed(Failure::SignIn(why)) => {
                // Refused: ask again in the tab, with the reason.
                self.ask = Some(Ask { user: n_user(n), remember: true, message: Some(tf!("Anmeldung abgelehnt: {why}", "Login rejected: {why}")), ..Default::default() });
                n.stop();
            }
            Status::Failed(f) => {
                self.never_connected = true;
                self.error = Some(f.text());
            }
            Status::Closed(why) => self.error = Some(why),
            _ => self.error = None,
        }
    }

    pub fn connected(&self) -> bool {
        self.connected
    }

    /// The sign-in on the remote computer went through (the desktop is there).
    pub fn logged_in(&self) -> bool {
        if let Some(n) = &self.native {
            return self.connected && n.has_picture();
        }
        #[cfg(windows)]
        if let Some(s) = &self.session {
            return s.events.lock().map(|e| e.login_complete).unwrap_or(false) || !s.listening;
        }
        false
    }

    pub fn is_live(&self) -> bool {
        self.ask.is_some() || self.pending || self.connecting || self.connected
    }

    /// Takes the sign-in from the form and connects with it.
    pub fn sign_in(&mut self, user: &str, password: &str) {
        self.ask = None;
        self.error = None;
        #[cfg(windows)]
        {
            self.cred = crate::rdpax::EffectiveCredential { username: user.trim().to_string(), password: password.to_string() };
            self.session = None;
        }
        let _ = (user, password);
        if self.native.is_some() {
            self.native_start = Some((user.trim().to_string(), password.to_string()));
            self.connecting = true;
            self.connected = false;
            self.never_connected = false;
            return;
        }
        self.pending = true;
        self.connecting = true;
        self.connected = false;
        self.never_connected = false;
    }

    /// Creates, connects, polls and places the control. `rect` is the tab's area in pixels,
    /// None when the tab isn't shown.
    #[cfg(windows)]
    pub fn drive(&mut self, parent: isize, rect: Option<(i32, i32, i32, i32)>) {
        use crate::rdpax::{EmbeddedSession, State};
        if self.ask.is_some() || self.native.is_some() {
            return;
        }
        if self.pending {
            let Some(r) = rect else { return };
            if parent == 0 {
                return;
            }
            self.pending = false;
            crate::rdpax::prepare_parent(parent);
            match EmbeddedSession::create(parent) {
                Ok(mut s) => {
                    // Shown before connecting: the control drops the connection at once
                    // when it wants to ask something and its window isn't visible.
                    s.place(r, true);
                    s.configure(&self.name, &self.settings, &self.cred, (r.2, r.3));
                    // With a stored password the control must not ask on its own.
                    s.settle_dialogs(parent, self.cred.password.is_empty());
                    if s.connect() {
                        self.started = Some(std::time::Instant::now());
                        self.connecting = true;
                        self.area = (r.2, r.3);
                    } else {
                        self.connecting = false;
                        self.error = Some(t!("Die Verbindung konnte nicht gestartet werden.", "The connection could not be started.").into());
                    }
                    self.session = Some(s);
                }
                Err(e) => {
                    self.connecting = false;
                    self.never_connected = true;
                    self.error = Some(e);
                }
            }
        }
        let Some(s) = self.session.as_mut() else { return };
        self.question = s.question_shown(parent);
        if self.last_poll.elapsed() >= POLL {
            self.last_poll = std::time::Instant::now();
            let was_up = self.connected || self.connecting;
            let st = s.state();
            // Connect only starts the work: right after it the control still says
            // "disconnected". It counts as failed once the control's event says so, or
            // when it never left that state for a while.
            let told = s.events.lock().map(|e| e.disconnected.is_some() || e.fatal.is_some()).unwrap_or(true);
            let waiting = st == State::Disconnected
                && !s.ever_connected
                && !told
                && self.started.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(if s.listening { 45 } else { 8 }));
            self.connected = st == State::Connected;
            self.connecting = st == State::Connecting || waiting;
            if st == State::Disconnected && was_up && !waiting {
                let reason = s.disconnect_reason();
                self.never_connected = !s.ever_connected;
                // The sign-in was refused: ask again in the tab instead of giving up.
                if s.last_code.is_some_and(crate::rdpax::is_sign_in_reason) {
                    self.ask = Some(Ask {
                        user: self.cred.username.clone(),
                        remember: true,
                        message: reason.clone().or(Some(t!("Die Anmeldung wurde nicht angenommen.", "The login was not accepted.").into())),
                        ..Default::default()
                    });
                    s.place((0, 0, 1, 1), false);
                    self.connected = false;
                    self.connecting = false;
                    return;
                }
                self.error = Some(match (reason, s.ever_connected) {
                    (Some(r), _) => r,
                    (None, true) => t!("Die Sitzung wurde beendet.", "The session has ended.").into(),
                    (None, false) => t!("Die Verbindung konnte nicht hergestellt werden. Einzelheiten stehen in %TEMP%\\remotes-commander-embed.log.", "The connection could not be established. Details are in %TEMP%\\remotes-commander-embed.log.").into(),
                });
            }
        }
        match rect {
            Some(r) if self.connected || self.connecting => {
                s.place(r, true);
                let size = (r.2, r.3);
                if size != self.area {
                    self.area = size;
                    self.resize_at = Some(std::time::Instant::now());
                }
                if let Some(at) = self.resize_at {
                    if at.elapsed() >= RESIZE_SETTLE && self.connected {
                        self.resize_at = None;
                        if !s.update_resolution(size.0, size.1) {
                            s.reconnect_with_size(size.0, size.1);
                        }
                    }
                }
            }
            _ => s.place((0, 0, 1, 1), false),
        }
    }

    /// The control's own full screen (its connection bar brings it back).
    #[cfg(windows)]
    pub fn full_screen(&self) {
        if let Some(s) = &self.session {
            s.full_screen(true);
        }
    }
}

/// The user the native tab signed in with (for the form after a refusal).
fn n_user(n: &crate::rdp_native::Native) -> String {
    n.user().to_string()
}

impl App {
    /// A Remote Desktop tab: a slim bar, and Windows' RDP control over the rest.
    pub(crate) fn rdp_view(&mut self, ui: &mut egui::Ui, i: usize) {
        use eframe::egui::{Align, Layout, Margin, RichText};
        let ctx = ui.ctx().clone();
        if let Some(t) = self.sessions[i].rdp.as_mut() {
            t.native_tick(&ctx);
        }
        let Some(tab) = self.sessions[i].rdp.as_ref() else { return };
        let (live, connected, error) = (tab.is_live(), tab.connected, tab.error.clone());
        let native = tab.native.is_some();
        let question = live && tab.question;
        let clip_note = tab.native.as_ref().and_then(|n| n.clip_note.as_ref().map(|c| c.0.clone()));
        let cert_changed = match (&tab.native, &tab.error) {
            (Some(n), Some(_)) if !live && !n.shown_cert.is_empty() && !n.known_cert.is_empty() && !n.shown_cert.eq_ignore_ascii_case(&n.known_cert) => {
                Some((n.known_cert.clone(), n.shown_cert.clone()))
            }
            _ => None,
        };
        let mut take_cert = false;
        let mut cad = false;
        let logged_in = tab.logged_in();
        let mut ask = tab.ask.clone();
        let asking = ask.is_some();
        let mut sign_in = false;
        let failed_early = !live && tab.never_connected;
        let mut use_mstsc = false;
        let host_id = self.sessions[i].host_id;
        let (mut reconnect, mut full) = (false, false);
        let mut ask_again = false;
        // Drawn in the full-screen window (not in the tab).
        let in_full = tab.full_window == Some(ctx.viewport_id());
        let mut back_to_tab = false;
        egui::Panel::top("rdp_bar")
            .exact_size(crate::kit::BAR_H)
            .frame(egui::Frame::new().fill(crate::theme::TERM_PANEL()).inner_margin(Margin::symmetric(12, 5)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    use crate::kit::State;
                    let (state, txt) = if asking {
                        (Some(State::Attention), t!("Bitte anmelden", "Please log in").to_string())
                    } else if question {
                        // No moving ring here: it would keep Windows from showing its dialog.
                        (Some(State::Attention), t!("Windows fragt, ob diesem Rechner vertraut wird", "Windows is asking whether to trust this computer").to_string())
                    } else if connected && !logged_in {
                        (None, t!("Verbunden – Anmeldung läuft …", "Connected – logging in …").to_string())
                    } else if connected {
                        (Some(State::Good), t!("Verbunden", "Connected").to_string())
                    } else if live {
                        (None, t!("Verbindet …", "Connecting …").to_string())
                    } else {
                        (Some(if error.is_some() { State::Broken } else { State::Unknown }), error.clone().unwrap_or_else(|| t!("Getrennt", "Disconnected").into()))
                    };
                    crate::kit::session_state(ui, state, &txt);
                    if let Some(note) = &clip_note {
                        ui.label(RichText::new(format!("· {note}")).small().color(crate::theme::TERM_DIM()));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if failed_early {
                            use_mstsc = ui
                                .button(t!("Mit Windows-Remotedesktop im Tab öffnen", "Open in a tab with Windows Remote Desktop"))
                                .on_hover_text(t!("mstsc mit Verbindungsdatei (Zwischenablage, Laufwerke, Smartcards) in diesem Tab", "mstsc with connection file (clipboard, drives, smart cards) in this tab"))
                                .clicked();
                        }
                        if !live {
                            reconnect = ui.button(t!("Neu verbinden", "Reconnect")).clicked();
                        }
                        if !asking && !(connected && logged_in) {
                            ask_again = ui.button(t!("Anmeldung …", "Login …")).on_hover_text(t!("Benutzer und Kennwort hier eingeben und im Tresor speichern, damit sie auf allen Geräten da sind", "Enter user and password here and save them in the vault so they are available on all devices")).clicked();
                        }
                        else if connected && native {
                            if in_full {
                                back_to_tab = ui.button(t!("Vollbild beenden", "Exit full screen")).on_hover_text(t!("Zurück in den Tab (auch: Fenster schließen)", "Back to the tab (also: close the window)")).clicked();
                            } else {
                                full = ui.button(t!("Vollbild", "Full screen")).on_hover_text(t!("Der entfernte Desktop über den ganzen Bildschirm, in einem Fenster für sich", "The remote desktop across the whole screen, in a window of its own")).clicked();
                            }
                            cad = ui.button(t!("Strg+Alt+Entf", "Ctrl+Alt+Del")).clicked();
                            ui.label(
                                RichText::new(t!("Einfügen: ⌘V / Strg+V schickt die Zwischenablage mit", "Paste: ⌘V / Ctrl+V sends the clipboard along"))
                                    .small()
                                    .color(crate::theme::TERM_DIM()),
                            );
                        } else if connected {
                            full = ui
                                .button(t!("Vollbild", "Full screen"))
                                .on_hover_text(t!("Ganzer Bildschirm; über die Verbindungsleiste oben zurück", "Full screen; use the connection bar at the top to go back"))
                                .clicked();
                        }
                    });
                });
            });
        let host_label = self.sessions[i].title.clone();
        let mut native_tab = self.sessions[i].rdp.as_mut().and_then(|t| t.native.as_mut());
        let rect = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(crate::theme::TERM_BG()))
            .show(ui, |ui| {
                let r = ui.max_rect();
                if let (Some((known, shown)), None) = (&cert_changed, &ask) {
                    take_cert = crate::rdp_native::certificate_changed_ui(ui, &host_label, known, shown);
                } else if let (Some(n), true, None) = (native_tab.as_mut(), live, &ask) {
                    n.ui(ui);
                } else if let Some(a) = &mut ask {
                    ui.vertical_centered(|ui| {
                        ui.add_space((r.height() * 0.22).max(20.0));
                        ui.set_max_width(380.0);
                        ui.label(RichText::new(t!("Anmeldung am entfernten Rechner", "Login to the remote computer")).font(crate::theme::heavy(18.0)).color(crate::theme::TERM_FG()));
                        ui.add_space(4.0);
                        if let Some(m) = &a.message {
                            ui.label(RichText::new(m).color(crate::theme::WARN()));
                        }
                        ui.add_space(10.0);
                        ui.add(egui::TextEdit::singleline(&mut a.user).hint_text(t!("Benutzer, z. B. RECHNERNAME\\benutzer", "User, e.g. COMPUTERNAME\\user")).desired_width(360.0));
                        ui.add_space(4.0);
                        let pw = ui.add(egui::TextEdit::singleline(&mut a.password).password(true).hint_text(t!("Kennwort", "Password")).desired_width(360.0));
                        if a.password.is_empty() && !a.user.is_empty() && !pw.has_focus() && ui.memory(|m| m.focused().is_none()) {
                            pw.request_focus();
                        }
                        let enter = pw.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.add_space(6.0);
                        crate::kit::check(ui, &mut a.remember, t!("Im Tresor speichern (verschlüsselt, wird mit synchronisiert)", "Save in vault (encrypted, synced too)"));
                        ui.add_space(10.0);
                        let ok = !a.user.trim().is_empty() && !a.password.is_empty();
                        if (ui.add_enabled(ok, crate::widgets::accent_btn(t!("Verbinden", "Connect"))).clicked() || enter) && ok {
                            sign_in = true;
                        }
                    });
                } else if !live {
                    ui.centered_and_justified(|ui| {
                        ui.label(RichText::new(error.clone().unwrap_or_else(|| t!("Getrennt", "Disconnected").into())).color(crate::theme::TERM_FG()));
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
        #[cfg(windows)]
        {
            let parent = self.lock.hwnd;
            if let Some(t) = self.sessions[i].rdp.as_mut() {
                t.drive(parent, Some(px));
                if full {
                    t.full_screen();
                }
            }
        }
        let _ = (px, full);
        // The own core: full screen is a window of its own (rdp_full_windows).
        if native {
            if let Some(t) = self.sessions[i].rdp.as_mut() {
                if full {
                    t.full_window = Some(egui::ViewportId::from_hash_of(("rdp-vollbild", host_id, i, crate::model::now())));
                }
                if back_to_tab {
                    t.full_window = None;
                }
            }
        }
        if let Some(a) = ask {
            if sign_in {
                if a.remember && !self.demo {
                    if let Some(h) = host_id.and_then(|id| self.vault.hosts.iter_mut().find(|h| h.id == id)) {
                        h.windows_user = a.user.trim().to_string();
                        h.windows_password = a.password.clone();
                        self.dirty = true;
                    }
                }
                if let Some(t) = self.sessions[i].rdp.as_mut() {
                    t.sign_in(&a.user, &a.password);
                }
            } else if let Some(t) = self.sessions[i].rdp.as_mut() {
                // Keep what was typed for the next frame.
                if t.ask.is_some() {
                    t.ask = Some(a);
                }
            }
        }
        if let Some(n) = self.sessions[i].rdp.as_mut().and_then(|t| t.native.as_mut()) {
            if take_cert {
                n.accept_certificate(&ctx);
            }
            if cad {
                n.ctrl_alt_del();
            }
        }
        if let (true, Some(t)) = (take_cert, self.sessions[i].rdp.as_mut()) {
            t.error = None;
            t.never_connected = false;
        }
        if live {
            ctx.request_repaint_after(POLL);
        }
        if ask_again {
            let user = host_id.and_then(|id| self.vault.host(id)).map(|h| h.windows_login().to_string()).unwrap_or_default();
            if let Some(t) = self.sessions[i].rdp.as_mut() {
                t.ask = Some(Ask { user, remember: true, ..Default::default() });
            }
            return;
        }
        if use_mstsc {
            self.close_session(i);
            if let Some(id) = host_id {
                self.connect_rdp_with(&ctx, id, false, false);
            }
        } else if reconnect {
            self.close_session(i);
            if let Some(id) = host_id {
                self.connect_rdp(&ctx, id, false);
            }
        }
    }

    /// The own core's sessions in full screen: each in a window of its own over the whole
    /// screen, with the same bar and picture as in the tab. Closing the window or leaving
    /// full screen (green button, ⌃⌘F) brings the session back into its tab; it goes on.
    pub(crate) fn rdp_full_windows(&mut self, ctx: &egui::Context, locked: bool) {
        let open: Vec<(usize, egui::ViewportId, String)> = self
            .sessions
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.rdp.as_ref().and_then(|t| t.full_window).map(|id| (i, id, s.title.clone())))
            .collect();
        for (i, id, title) in open {
            let builder = egui::ViewportBuilder::default().with_title(title.as_str()).with_inner_size([1280.0, 800.0]).with_fullscreen(true);
            let back = ctx.show_viewport_immediate(id, builder, |ui, _| {
                if locked {
                    ui.centered_and_justified(|ui| ui.label(t!("Remotes! Commander ist gesperrt", "Remotes! Commander is locked")));
                } else {
                    self.rdp_view(ui, i);
                }
                // Asked to close, or taken out of full screen by the system: back to the tab.
                let (close, full) = ui.input(|inp| (inp.viewport().close_requested(), inp.viewport().fullscreen));
                close || full == Some(false)
            });
            if back {
                if let Some(t) = self.sessions.get_mut(i).and_then(|s| s.rdp.as_mut()) {
                    t.full_window = None;
                }
            }
        }
    }

    /// Hides the Remote Desktop controls of the tabs that aren't shown.
    pub(crate) fn hide_rdp_tabs(&mut self, shown: &[usize]) {
        #[cfg(windows)]
        {
            let parent = self.lock.hwnd;
            for (i, s) in self.sessions.iter_mut().enumerate() {
                if !shown.contains(&i) {
                    if let Some(t) = s.rdp.as_mut() {
                        t.drive(parent, None);
                    }
                }
            }
        }
        let _ = shown;
    }
}
