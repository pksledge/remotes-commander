//! RustDesk built in: the app speaks RustDesk's protocol itself (vendor/rd_core,
//! after the public RustDesk source), so a host can be reached without RustDesk
//! being installed. ID server, relay and key come from the vault (synced), filled
//! once from an installed RustDesk if there is one.
//!
//! What runs here: reaching the peer (directly where it can be, else through the relay), logging in with the stored
//! password (or one typed into the tab), the picture (VP9/VP8 through libvpx),
//! mouse, keyboard, clipboard, screen choice and the peer's pointer.

use eframe::egui::{self, Color32, RichText, TextureHandle, TextureOptions, Vec2};
use rd_core::messages::ConnType;
use rd_core::options::SessionOptions;
use rd_core::remote::{self, Button, ControlKey, Controller, DisplayInfo, LoginOutcome, MouseKind, Pending2fa, PeerInfo, RemoteEvent};
use rd_core::rendezvous::PEER_HELLO_WAIT;
use rd_core::files;
use rd_core::{Config, RelayLink};
use crate::safety::Unproven;
use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::{channel, Receiver, Sender};

/// The vault keys the RustDesk server settings are kept under.
pub const SERVER_KEYS: [&str; 3] = [
    rd_core::config::OPT_CUSTOM_RENDEZVOUS,
    rd_core::config::OPT_RELAY,
    rd_core::config::OPT_KEY,
];

/// The public key of RustDesk's own servers (hbb_common `RS_PUB_KEY`), which the
/// official client uses when no own server is set.
pub const PUBLIC_KEY: &str = "OeVuKk5nlHiXp+APNn0Y3pC1Iwpwn44JGqrQCsWqmBw=";

/// The server settings to use: the vault's, else those of an installed RustDesk,
/// else RustDesk's public servers. The second value is true when they came from the
/// installed RustDesk (and should be kept in the vault from then on).
pub fn server_config(stored: &BTreeMap<String, String>) -> (Config, bool) {
    use rd_core::config::{OPT_CUSTOM_RENDEZVOUS, OPT_KEY};
    let mut c = Config::default();
    let mut from_installed = false;
    if stored.get(OPT_CUSTOM_RENDEZVOUS).is_some_and(|s| !s.trim().is_empty()) {
        for (k, v) in stored {
            c.set(k, v);
        }
    } else if let Some(installed) = Config::from_rustdesk().filter(|i| !i.get(OPT_CUSTOM_RENDEZVOUS).is_empty()) {
        c = installed;
        from_installed = true;
    }
    if c.get(OPT_CUSTOM_RENDEZVOUS).is_empty() && c.key().is_empty() {
        c.set(OPT_KEY, PUBLIC_KEY);
    }
    (c, from_installed)
}

/// The server settings worth keeping in the vault.
pub fn to_stored(c: &Config) -> BTreeMap<String, String> {
    SERVER_KEYS.iter().filter(|k| !c.get(k).is_empty()).map(|k| (k.to_string(), c.get(k).to_string())).collect()
}

enum Ev {
    Step(String),
    Failed(String),
    NeedPassword(Box<RelayLink>, (String, String), bool),
    /// Who answers could not be checked, or the link is open: the person decides.
    Unproven(Box<RelayLink>, (String, String), String),
    Need2fa(Box<Pending2fa>, bool),
    LoggedIn(PeerInfo, Controller, Receiver<RemoteEvent>),
    FilesReady(Sender<files::Command>, Receiver<files::Event>),
}

pub enum Status {
    Connecting(String),
    /// Goes on only when the person says so.
    Unproven,
    Password { wrong: bool },
    /// The peer wants its second factor (the code from the authenticator app).
    TwoFactor { wrong: bool },
    Connected,
    Failed(String),
}

struct Live {
    ctl: Controller,
    info: PeerInfo,
    display: DisplayInfo,
    events: Receiver<RemoteEvent>,
    texture: Option<TextureHandle>,
    size: [usize; 2],
    stats: String,
    notice: String,
    last_pos: Option<(i32, i32)>,
    wheel: Vec2,
    closed: Option<String>,
    cursors: HashMap<u64, (TextureHandle, (i32, i32), [usize; 2])>,
    cursor: Option<u64>,
    cursor_pos: Option<(i32, i32)>,
    last_clip: String,
    clip_checked: f64,
}

pub struct RdTab {
    pub peer: String,
    pub status: Status,
    rx: Receiver<Ev>,
    tx: Sender<Ev>,
    ctx: egui::Context,
    live: Option<Live>,
    pending: Option<(Box<RelayLink>, (String, String))>,
    /// Waiting for the person's word on an unchecked peer, with the stored password.
    unproven: Option<(Box<RelayLink>, (String, String), String)>,
    pending_2fa: Option<Box<Pending2fa>>,
    password: String,
    code: String,
    trust: bool,
    pub opts: SessionOptions,
    fit: bool,
    view_only: bool,
    /// A file session instead of the screen.
    files_mode: bool,
    fs: Option<Fs>,
}

/// The file browser of a RustDesk file session.
struct Fs {
    cmds: Sender<files::Command>,
    events: Receiver<files::Event>,
    path: String,
    path_text: String,
    entries: Vec<files::Entry>,
    selected: Option<usize>,
    local_dir: std::path::PathBuf,
    progress: Option<(i32, u64, u64)>,
    message: Option<(String, bool)>,
    new_folder: Option<String>,
    confirm_delete: bool,
    closed: Option<String>,
    asked_home: bool,
}

impl RdTab {
    /// Starts reaching `peer`; with a stored password it logs in straight away.
    pub fn start(ctx: &egui::Context, cfg: Config, peer: String, password: String, files_mode: bool) -> Self {
        let (tx, rx) = channel();
        let mut opts = SessionOptions::load();
        // The tab decides the picture size; the peer sends it unscaled.
        opts.set("view_style", "original");
        let tab = Self {
            peer: peer.clone(),
            status: Status::Connecting(t!("Verbindet …", "Connecting …").into()),
            rx,
            tx: tx.clone(),
            ctx: ctx.clone(),
            live: None,
            pending: None,
            unproven: None,
            pending_2fa: None,
            password: String::new(),
            code: String::new(),
            trust: true,
            opts: opts.clone(),
            fit: true,
            view_only: false,
            files_mode,
            fs: None,
        };
        let ctx = ctx.clone();
        let unproven = crate::safety::now().unproven(!cfg.key().is_empty());
        std::thread::spawn(move || {
            let mut log = |line: String| {
                let _ = tx.send(Ev::Step(line));
                ctx.request_repaint();
            };
            let kind = if files_mode { ConnType::FileTransfer } else { ConnType::Default };
            // Directly where the peer can be reached so (same network), else over the relay.
            let res = rd_core::reach_peer(&cfg, &peer, kind, PEER_HELLO_WAIT, &mut log);
            match res {
                Err(f) => {
                    let _ = tx.send(Ev::Failed(f.text()));
                }
                Ok((link, hello)) => match hello.login_challenge {
                    None => {
                        let _ = tx.send(Ev::Failed(t!("Die Gegenstelle hat keine Anmeldung angeboten", "The remote side offered no login").into()));
                    }
                    // Before any password goes out: is it who it says, and does nobody listen?
                    Some(_) if !(hello.verified && hello.encrypted) && unproven == Unproven::Abort => {
                        let _ = tx.send(Ev::Failed(t!("Abgebrochen: Die Gegenstelle ließ sich nicht prüfen, die Verbindung wäre unverschlüsselt. Bitte den Schlüssel unter Einstellungen › RustDesk prüfen. Was in diesem Fall geschieht, legen Sie unter „Sicherheit und Freigaben“ fest.", "Stopped: the remote side could not be verified, the connection would be unencrypted. Please check the key under Settings › RustDesk. What happens in this case is set under “Security and sharing”.").into()));
                    }
                    Some(ch) if !(hello.verified && hello.encrypted) && unproven == Unproven::Ask => {
                        let _ = tx.send(Ev::Unproven(Box::new(link), ch, password));
                    }
                    Some(ch) if password.is_empty() => {
                        let _ = tx.send(Ev::NeedPassword(Box::new(link), ch, false));
                    }
                    Some(ch) => login(link, ch, password, opts, tx.clone(), ctx.clone(), files_mode),
                },
            }
            ctx.request_repaint();
        });
        tab
    }

    pub fn is_live(&self) -> bool {
        match &self.status {
            Status::Failed(_) => false,
            Status::Connected if self.files_mode => self.fs.as_ref().is_some_and(|f| f.closed.is_none()),
            Status::Connected => self.live.as_ref().is_some_and(|l| l.closed.is_none()),
            _ => true,
        }
    }

    fn drain(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Ev::Step(s) => {
                    if matches!(self.status, Status::Connecting(_)) {
                        self.status = Status::Connecting(s);
                    }
                }
                Ev::Failed(why) => self.status = Status::Failed(why),
                Ev::NeedPassword(link, ch, wrong) => {
                    self.pending = Some((link, ch));
                    self.status = Status::Password { wrong };
                }
                Ev::Unproven(link, ch, password) => {
                    self.unproven = Some((link, ch, password));
                    self.status = Status::Unproven;
                }
                Ev::Need2fa(p, wrong) => {
                    self.pending_2fa = Some(p);
                    self.code.clear();
                    self.status = Status::TwoFactor { wrong };
                }
                Ev::FilesReady(cmds, events) => {
                    self.status = Status::Connected;
                    self.fs = Some(Fs {
                        cmds,
                        events,
                        path: String::new(),
                        path_text: String::new(),
                        entries: Vec::new(),
                        selected: None,
                        local_dir: dirs::download_dir().unwrap_or_else(std::env::temp_dir),
                        progress: None,
                        message: None,
                        new_folder: None,
                        confirm_delete: false,
                        closed: None,
                        asked_home: false,
                    });
                }
                Ev::LoggedIn(info, ctl, events) => {
                    let display = info.display();
                    self.status = Status::Connected;
                    self.live = Some(Live {
                        ctl,
                        info,
                        display,
                        events,
                        texture: None,
                        size: [0, 0],
                        stats: String::new(),
                        notice: String::new(),
                        last_pos: None,
                        wheel: Vec2::ZERO,
                        closed: None,
                        cursors: HashMap::new(),
                        cursor: None,
                        cursor_pos: None,
                        last_clip: String::new(),
                        clip_checked: 0.0,
                    });
                }
            }
        }
        if let Some(fs) = &mut self.fs {
            while let Ok(ev) = fs.events.try_recv() {
                match ev {
                    files::Event::Dir { path, mut entries } => {
                        entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
                        fs.path_text = path.clone();
                        fs.path = path;
                        fs.entries = entries;
                        fs.selected = None;
                    }
                    files::Event::Progress(id, done, total) => fs.progress = Some((id, done, total)),
                    files::Event::Done(_) => {
                        fs.progress = None;
                        fs.message = Some((t!("Übertragung abgeschlossen", "Transfer complete").into(), false));
                        let _ = fs.cmds.send(files::Command::ReadDir(fs.path.clone()));
                    }
                    files::Event::Error(e) => {
                        fs.progress = None;
                        fs.message = Some((e, true));
                    }
                    files::Event::Closed(why) => fs.closed = Some(why),
                }
            }
        }
        let Some(l) = &mut self.live else { return };
        let mut latest = None;
        while let Ok(ev) = l.events.try_recv() {
            match ev {
                RemoteEvent::Frame(p) => latest = Some(p),
                RemoteEvent::Clipboard(t) => {
                    l.last_clip = t.clone();
                    self.ctx.copy_text(t);
                }
                RemoteEvent::Display(d) => l.display = d,
                RemoteEvent::Cursor(c) => {
                    let img = egui::ColorImage::from_rgba_unmultiplied([c.width, c.height], &c.rgba);
                    let tex = self.ctx.load_texture(format!("rd-cursor-{}", c.id), img, TextureOptions::LINEAR);
                    l.cursors.insert(c.id, (tex, c.hot, [c.width, c.height]));
                    l.cursor = Some(c.id);
                }
                RemoteEvent::CursorId(id) => l.cursor = Some(id),
                RemoteEvent::CursorPos(x, y) => l.cursor_pos = Some((x, y)),
                RemoteEvent::Chat(_) => {}
                RemoteEvent::Stats(codec, fps) => l.stats = tf!("{codec} · {fps:.0} Bilder/s", "{codec} · {fps:.0} fps"),
                RemoteEvent::Notice(n) => l.notice = n,
                RemoteEvent::Closed(why) => l.closed = Some(why),
            }
        }
        if let Some(p) = latest {
            let img = egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.rgba);
            l.size = [p.width, p.height];
            match &mut l.texture {
                Some(t) => t.set(img, TextureOptions::LINEAR),
                None => l.texture = Some(self.ctx.load_texture("rd-remote", img, TextureOptions::LINEAR)),
            }
        }
    }

    /// The person goes on although the peer could not be checked.
    fn go_on_unproven(&mut self) {
        let Some((link, ch, password)) = self.unproven.take() else { return };
        self.pending = Some((link, ch));
        if password.is_empty() {
            self.status = Status::Password { wrong: false };
        } else {
            self.password = password;
            self.submit_password();
        }
    }

    fn submit_password(&mut self) {
        let Some((link, ch)) = self.pending.take() else { return };
        let password = std::mem::take(&mut self.password);
        self.status = Status::Connecting(t!("Anmeldung …", "Login …").into());
        let (opts, tx, ctx) = (self.opts.clone(), self.tx.clone(), self.ctx.clone());
        let files_mode = self.files_mode;
        std::thread::spawn(move || login(*link, ch, password, opts, tx, ctx, files_mode));
    }

    fn submit_code(&mut self) {
        let Some(p) = self.pending_2fa.take() else { return };
        let code = std::mem::take(&mut self.code);
        let trust = self.trust;
        self.status = Status::Connecting(t!("Code wird geprüft …", "Checking code …").into());
        let (tx, ctx, files_mode, peer) = (self.tx.clone(), self.ctx.clone(), self.files_mode, self.peer.clone());
        std::thread::spawn(move || {
            let r = p.submit(&code, trust);
            outcome(r, &peer, tx, ctx, files_mode);
        });
    }

    /// The tab: a slim bar and the remote screen. Returns true when "Neu verbinden"
    /// was clicked.
    pub fn ui(&mut self, ui: &mut egui::Ui) -> bool {
        use egui::{Align, Layout, Margin};
        self.drain();
        let mut reconnect = false;
        egui::Panel::top("rd_bar")
            .exact_size(crate::kit::BAR_H)
            .frame(egui::Frame::new().fill(crate::theme::TERM_PANEL()).inner_margin(Margin::symmetric(12, 5)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let closed = self.live.as_ref().and_then(|l| l.closed.clone());
                    use crate::kit::State;
                    let (state, txt) = match (&self.status, &closed) {
                        (_, Some(why)) => (Some(State::Unknown), tf!("Beendet: {why}", "Ended: {why}")),
                        (Status::Connected, None) => {
                            let l = self.live.as_ref().unwrap();
                            let name = if l.info.hostname.is_empty() { self.peer.clone() } else { l.info.hostname.clone() };
                            (Some(State::Good), tf!("Verbunden mit {name} ({})", "Connected to {name} ({})", l.info.platform))
                        }
                        (Status::Connecting(s), _) => (None, s.clone()),
                        (Status::Unproven, _) => (Some(State::Attention), t!("Gegenstelle nicht geprüft", "Remote side not verified").into()),
                        (Status::Password { .. }, _) => (Some(State::Attention), t!("Passwort nötig", "Password required").into()),
                        (Status::TwoFactor { .. }, _) => (Some(State::Attention), t!("Zwei-Faktor-Code nötig", "Two-factor code required").into()),
                        (Status::Failed(m), _) => (Some(State::Broken), tf!("Fehler: {m}", "Error: {m}")),
                    };
                    crate::kit::session_state(ui, state, &txt);
                    if let Some(l) = &self.live {
                        if !l.stats.is_empty() {
                            ui.label(RichText::new(&l.stats).color(crate::theme::TERM_DIM()).small());
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !self.is_live() {
                            if ui.button(t!("Neu verbinden", "Reconnect")).clicked() {
                                reconnect = true;
                            }
                            return;
                        }
                        let Some(l) = &mut self.live else { return };
                        if ui.button(t!("Strg+Alt+Entf", "Ctrl+Alt+Del")).on_hover_text(t!("An den entfernten Rechner senden", "Send to the remote computer")).clicked() {
                            l.ctl.ctrl_alt_del();
                        }
                        if ui.button(t!("Sperren", "Lock")).on_hover_text(t!("Den entfernten Rechner sperren", "Lock the remote computer")).clicked() {
                            l.ctl.lock_screen();
                        }
                        if ui.button(t!("Aktualisieren", "Refresh")).on_hover_text(t!("Bild neu anfordern", "Request a new image")).clicked() {
                            l.ctl.refresh();
                        }
                        if crate::kit::choice(ui, self.fit, t!("Einpassen", "Fit")).on_hover_text(t!("Bild an den Tab anpassen oder in Originalgröße", "Fit the image to the tab or show it at original size")).clicked() {
                            self.fit = !self.fit;
                        }
                        if crate::kit::choice(ui, self.view_only, t!("Nur ansehen", "View only")).clicked() {
                            self.view_only = !self.view_only;
                            l.ctl.view_only = self.view_only;
                        }
                        if l.info.displays.len() > 1 {
                            let cur = l.info.current_display;
                            egui::ComboBox::from_id_salt("rd_disp").selected_text(tf!("Bildschirm {}", "Screen {}", cur + 1)).show_ui(ui, |ui| {
                                for (i, d) in l.info.displays.clone().iter().enumerate() {
                                    if ui.selectable_label(i == cur, tf!("Bildschirm {} ({}×{})", "Screen {} ({}×{})", i + 1, d.width, d.height)).clicked() {
                                        l.ctl.switch_display(i);
                                        l.info.current_display = i;
                                        l.display = d.clone();
                                    }
                                }
                            });
                        }
                    });
                });
            });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(ui, |ui| {
            if matches!(self.status, Status::Unproven) {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.25);
                    ui.set_max_width(520.0);
                    ui.label(RichText::new(t!("Trotzdem anmelden?", "Sign in anyway?")).font(crate::theme::heavy(18.0)).color(crate::theme::TERM_FG()));
                    ui.label(RichText::new(tf!("Ob hinter {} wirklich Ihr Rechner steht, ließ sich nicht prüfen. Die Verbindung ist nicht verschlüsselt: Kennwort und Bild könnten unterwegs mitgelesen werden.", "It could not be verified that {} really is your computer. The connection is not encrypted: password and picture could be read along the way.", self.peer)).color(crate::theme::TERM_DIM()));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.add_space(110.0);
                        if ui.button(t!("Trotzdem anmelden", "Sign in anyway")).clicked() {
                            self.go_on_unproven();
                        }
                        if ui.add(crate::widgets::accent_btn(t!("Abbrechen", "Cancel"))).clicked() {
                            self.unproven = None;
                            self.status = Status::Failed(t!("Abgebrochen: Gegenstelle nicht geprüft", "Stopped: remote side not verified").into());
                        }
                    });
                });
                return;
            }
            if let Status::Password { wrong } = self.status {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.25);
                    ui.set_max_width(400.0);
                    ui.label(RichText::new(tf!("Passwort für {}", "Password for {}", self.peer)).font(crate::theme::heavy(18.0)).color(crate::theme::TERM_FG()));
                    if wrong {
                        ui.label(RichText::new(t!("Falsches Passwort – bitte noch einmal eingeben", "Wrong password – please enter it again")).color(crate::theme::DANGER_TEXT()));
                    }
                    ui.add_space(8.0);
                    let r = ui.add(egui::TextEdit::singleline(&mut self.password).password(true).desired_width(240.0));
                    r.request_focus();
                    ui.add_space(8.0);
                    let go = ui.add(crate::widgets::accent_btn(t!("Anmelden", "Sign in"))).clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    if go && !self.password.is_empty() {
                        self.submit_password();
                    }
                });
                return;
            }
            if let Status::TwoFactor { wrong } = self.status {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.25);
                    ui.set_max_width(400.0);
                    ui.label(RichText::new(tf!("Zwei-Faktor-Code für RustDesk-ID {}", "Two-factor code for RustDesk ID {}", self.peer)).font(crate::theme::heavy(18.0)).color(crate::theme::TERM_FG()));
                    ui.label(RichText::new(t!("aus der Authenticator-App (6 Ziffern)", "from the authenticator app (6 digits)")).small().color(crate::theme::TERM_DIM()));
                    if wrong {
                        ui.label(RichText::new(t!("Falscher Code – bitte den aktuellen eingeben", "Wrong code – please enter the current one")).color(crate::theme::DANGER_TEXT()));
                    }
                    ui.add_space(8.0);
                    let r = ui.add(egui::TextEdit::singleline(&mut self.code).desired_width(160.0).hint_text("123456"));
                    r.request_focus();
                    crate::kit::check(ui, &mut self.trust, t!("Diesem Gerät vertrauen (künftig ohne Code)", "Trust this device (no code needed in future)"))
                        .on_hover_text(t!("Die Gegenstelle merkt sich dieses Gerät, so lange wie dort eingestellt (RustDesk › Sicherheit › vertrauenswürdige Geräte). Gilt nur bei Anmeldung mit dem festen Passwort.", "The remote side remembers this device for as long as set there (RustDesk › Security › trusted devices). Only applies when logging in with the permanent password."));
                    ui.add_space(8.0);
                    let go = ui.add(crate::widgets::accent_btn(t!("Bestätigen", "Confirm"))).clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    if go && !self.code.trim().is_empty() {
                        self.submit_code();
                    }
                });
                return;
            }
            if let Some(fs) = &mut self.fs {
                files_ui(ui, fs);
                return;
            }
            let Some(l) = &mut self.live else {
                let msg = match &self.status {
                    Status::Failed(m) => m.clone(),
                    Status::Connecting(s) => s.clone(),
                    _ => String::new(),
                };
                ui.centered_and_justified(|ui| ui.label(RichText::new(msg).color(crate::theme::TERM_DIM())));
                return;
            };
            if let Some(why) = &l.closed {
                ui.centered_and_justified(|ui| ui.label(RichText::new(tf!("Sitzung beendet: {why}", "Session ended: {why}")).color(crate::theme::TERM_DIM())));
                return;
            }
            let Some(tex) = l.texture.clone() else {
                let msg = if l.notice.is_empty() { t!("Verbunden, warte auf das Bild …", "Connected, waiting for the image …").to_string() } else { l.notice.clone() };
                ui.centered_and_justified(|ui| ui.label(RichText::new(msg).color(crate::theme::TERM_DIM())));
                return;
            };
            let ppp = ui.ctx().pixels_per_point();
            let natural = egui::vec2(l.size[0] as f32 / ppp, l.size[1] as f32 / ppp);
            let draw = |ui: &mut egui::Ui, size: Vec2| ui.add(egui::Image::new((tex.id(), size)).sense(egui::Sense::click_and_drag()));
            let resp = if self.fit {
                let avail = ui.available_size();
                let s = (avail.x / natural.x).min(avail.y / natural.y);
                let size = natural * s;
                ui.centered_and_justified(|ui| draw(ui, size)).inner
            } else {
                egui::ScrollArea::both().show(ui, |ui| draw(ui, natural)).inner
            };
            if resp.clicked() || resp.drag_started() {
                resp.request_focus();
            }
            handle_input(ui, &resp, l);
            if let (Some((x, y)), Some((ctex, hot, size))) = (l.cursor_pos, l.cursor.and_then(|id| l.cursors.get(&id))) {
                let d = &l.display;
                let dw = if d.width > 0 { d.width as f32 } else { l.size[0] as f32 };
                let scale = resp.rect.width() / dw;
                let p = resp.rect.min + egui::vec2((x - d.x - hot.0) as f32 * scale, (y - d.y - hot.1) as f32 * scale);
                let rect = egui::Rect::from_min_size(p, egui::vec2(size[0] as f32, size[1] as f32) * scale.max(0.5));
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter_at(resp.rect).image(ctex.id(), rect, uv, Color32::WHITE);
            }
            // Our clipboard goes over when it changes (checked once a second).
            let now = ui.input(|i| i.time);
            if now - l.clip_checked > 1.0 {
                l.clip_checked = now;
                if let Ok(text) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                    if text != l.last_clip {
                        l.ctl.clipboard(&text);
                        l.last_clip = text;
                    }
                }
            }
        });
        reconnect
    }
}

impl Drop for RdTab {
    fn drop(&mut self) {
        if let Some(l) = &self.live {
            l.ctl.close();
        }
    }
}

fn login(link: RelayLink, ch: (String, String), password: String, opts: SessionOptions, tx: Sender<Ev>, ctx: egui::Context, files_mode: bool) {
    let _ = tx.send(Ev::Step(t!("Anmeldung …", "Login …").into()));
    ctx.request_repaint();
    let name = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_else(|_| "Remotes! Commander".into());
    let peer = link.peer_id.clone();
    let r = remote::login(link, &ch, &password, &opts, &name, &device_id(), kept_trust(&peer).as_ref(), files_mode);
    outcome(r, &peer, tx, ctx, files_mode);
}

/// Hands a login's result to the tab; a running session keeps this thread.
fn outcome(r: Result<LoginOutcome, rd_core::Failure>, peer: &str, tx: Sender<Ev>, ctx: egui::Context, files_mode: bool) {
    // The peer was told to trust this device: what it handed over is kept for next time.
    if let Ok(LoginOutcome::Ok(_, _, _, Some(token))) = &r {
        keep_trust(peer, token);
    }
    match r {
        Ok(LoginOutcome::Ok(_, reader, ctl, _)) if files_mode => {
            let (ctx_tx, cmd_rx) = channel();
            let (ev_tx, ev_rx) = channel();
            let _ = tx.send(Ev::FilesReady(ctx_tx, ev_rx));
            ctx.request_repaint();
            let c2 = ctx.clone();
            files::run(reader, ctl, cmd_rx, ev_tx, move || c2.request_repaint());
        }
        Ok(LoginOutcome::Ok(info, reader, ctl, _)) => {
            let (etx, erx) = channel();
            let _ = tx.send(Ev::LoggedIn(info, ctl.clone(), erx));
            ctx.request_repaint();
            let c2 = ctx.clone();
            remote::run(reader, ctl, etx, move || c2.request_repaint());
        }
        Ok(LoginOutcome::Need2fa(p, wrong)) => {
            let _ = tx.send(Ev::Need2fa(Box::new(p), wrong));
        }
        Err(rd_core::Failure::WrongPassword) => {
            // The peer closes the link after a wrong password; start over for the next try.
            let _ = tx.send(Ev::Failed(t!("Falsches Passwort – im Host das RustDesk-Passwort prüfen und neu verbinden", "Wrong password – check the RustDesk password on the host and reconnect").into()));
        }
        Err(f) => {
            let _ = tx.send(Ev::Failed(f.text()));
        }
    }
    ctx.request_repaint();
}

/// The tokens of the peers that were told to trust this device (after a 2FA login with
/// "Diesem Gerät vertrauen"): peer ID → token, in a file of its own next to the vault,
/// protected the same way. Kept per device and never synced – trust is this device's.
fn trust_file() -> Option<std::path::PathBuf> {
    crate::model::data_dir().map(|d| d.join("rustdesk-trust.json"))
}

/// The token kept for `peer` in the file's text.
fn trust_in(text: &str, peer: &str) -> Option<remote::TrustToken> {
    let all: std::collections::BTreeMap<String, String> = serde_json::from_str(text).ok()?;
    remote::TrustToken::parse(all.get(peer)?)
}

/// The file's text with the token for `peer` put in (anything unreadable starts afresh).
fn trust_with(text: &str, peer: &str, token: &remote::TrustToken) -> String {
    let mut all: std::collections::BTreeMap<String, String> = serde_json::from_str(text).unwrap_or_default();
    all.insert(peer.to_string(), token.text());
    serde_json::to_string(&all).unwrap_or_default()
}

fn kept_trust(peer: &str) -> Option<remote::TrustToken> {
    trust_in(&crate::protect::read(&trust_file()?)?, peer)
}

fn keep_trust(peer: &str, token: &remote::TrustToken) {
    let Some(path) = trust_file() else { return };
    let text = crate::protect::read(&path).unwrap_or_default();
    // Not written when the protection isn't available: then the code is asked again.
    let _ = crate::protect::write(&path, &trust_with(&text, peer, token));
}

/// This device's id towards RustDesk peers: random once, then kept, so a peer that was
/// told to trust it (after a 2FA login) recognises it again.
fn device_id() -> Vec<u8> {
    let Some(path) = crate::model::data_dir().map(|d| d.join("rustdesk-device-id")) else { return Vec::new() };
    if let Ok(b) = std::fs::read(&path) {
        if b.len() == 32 {
            return b;
        }
    }
    let mut b = vec![0u8; 32];
    if getrandom::fill(&mut b).is_err() {
        return Vec::new();
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, &b);
    b
}

fn control_key(key: egui::Key) -> Option<ControlKey> {
    use egui::Key as K;
    Some(match key {
        K::Enter => ControlKey::Return,
        K::Backspace => ControlKey::Backspace,
        K::Tab => ControlKey::Tab,
        K::Escape => ControlKey::Escape,
        K::Delete => ControlKey::Delete,
        K::Insert => ControlKey::Insert,
        K::Home => ControlKey::Home,
        K::End => ControlKey::End,
        K::PageUp => ControlKey::PageUp,
        K::PageDown => ControlKey::PageDown,
        K::ArrowLeft => ControlKey::LeftArrow,
        K::ArrowRight => ControlKey::RightArrow,
        K::ArrowUp => ControlKey::UpArrow,
        K::ArrowDown => ControlKey::DownArrow,
        K::F1 => ControlKey::F1,
        K::F2 => ControlKey::F2,
        K::F3 => ControlKey::F3,
        K::F4 => ControlKey::F4,
        K::F5 => ControlKey::F5,
        K::F6 => ControlKey::F6,
        K::F7 => ControlKey::F7,
        K::F8 => ControlKey::F8,
        K::F9 => ControlKey::F9,
        K::F10 => ControlKey::F10,
        K::F11 => ControlKey::F11,
        K::F12 => ControlKey::F12,
        _ => return None,
    })
}

fn modifier_keys(m: egui::Modifiers) -> Vec<ControlKey> {
    let mut v = Vec::new();
    if m.ctrl {
        v.push(ControlKey::Control);
    }
    if m.alt {
        v.push(ControlKey::Alt);
    }
    if m.shift {
        v.push(ControlKey::Shift);
    }
    if m.mac_cmd {
        v.push(ControlKey::Meta);
    }
    v
}

/// Mouse while the pointer is over the remote screen; keyboard while the screen has
/// the focus (a click into it gives it the focus).
fn handle_input(ui: &egui::Ui, resp: &egui::Response, l: &mut Live) {
    let rect = resp.rect;
    let d = l.display.clone();
    let (dw, dh) = if d.width > 0 { (d.width as f32, d.height as f32) } else { (l.size[0] as f32, l.size[1] as f32) };
    let to_remote = |p: egui::Pos2| {
        let x = d.x + ((p.x - rect.min.x) / rect.width() * dw).round() as i32;
        let y = d.y + ((p.y - rect.min.y) / rect.height() * dh).round() as i32;
        (x, y)
    };
    ui.input(|i| {
        let mods = modifier_keys(i.modifiers);
        if let Some(p) = i.pointer.hover_pos().filter(|p| rect.contains(*p)) {
            let pos = to_remote(p);
            if l.last_pos != Some(pos) {
                l.ctl.mouse(MouseKind::Move, None, pos.0, pos.1, &mods);
                l.last_pos = Some(pos);
            }
            for ev in &i.events {
                if let egui::Event::PointerButton { button, pressed, .. } = ev {
                    let b = match button {
                        egui::PointerButton::Primary => Button::Left,
                        egui::PointerButton::Secondary => Button::Right,
                        egui::PointerButton::Middle => Button::Middle,
                        _ => continue,
                    };
                    let kind = if *pressed { MouseKind::Down } else { MouseKind::Up };
                    l.ctl.mouse(kind, Some(b), pos.0, pos.1, &mods);
                }
            }
            l.wheel += i.smooth_scroll_delta;
            let steps = egui::vec2((l.wheel.x / 50.0).trunc(), (l.wheel.y / 50.0).trunc());
            if steps != Vec2::ZERO {
                l.ctl.wheel(steps.x as i32, steps.y as i32);
                l.wheel -= steps * 50.0;
            }
        }
        if !resp.has_focus() {
            return;
        }
        let shortcut = i.modifiers.ctrl || i.modifiers.alt || i.modifiers.command;
        for ev in &i.events {
            match ev {
                egui::Event::Key { key, pressed, modifiers, .. } => {
                    if let Some(ck) = control_key(*key) {
                        l.ctl.control_key(ck, *pressed, &modifier_keys(*modifiers));
                    } else if *pressed && shortcut {
                        if let Some(c) = key.name().chars().next().filter(|_| key.name().len() == 1) {
                            l.ctl.chr(c.to_ascii_lowercase(), &modifier_keys(*modifiers));
                        }
                    }
                }
                egui::Event::Text(t) if !shortcut => l.ctl.text(t),
                egui::Event::Copy => l.ctl.chr('c', &[ControlKey::Control]),
                egui::Event::Cut => l.ctl.chr('x', &[ControlKey::Control]),
                egui::Event::Paste(text) => {
                    l.ctl.clipboard(text);
                    l.last_clip = text.clone();
                    l.ctl.chr('v', &[ControlKey::Control]);
                }
                _ => {}
            }
        }
    });
    // Tab and arrows stay with the remote screen instead of moving egui's focus.
    if resp.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                resp.id,
                egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true },
            )
        });
    }
}

/// The remote side of a RustDesk file session: the peer's folder, transfers both ways.
fn files_ui(ui: &mut egui::Ui, fs: &mut Fs) {
    use egui::{RichText, ScrollArea};
    let fg = crate::theme::TERM_FG();
    let dim = crate::theme::TERM_DIM();
    if let Some(why) = &fs.closed {
        ui.centered_and_justified(|ui| ui.label(RichText::new(why).color(dim)));
        return;
    }
    if !fs.asked_home {
        fs.asked_home = true;
        let _ = fs.cmds.send(files::Command::ReadDir(String::new()));
    }
    let send = |fs: &Fs, c: files::Command| {
        let _ = fs.cmds.send(c);
    };
    egui::Frame::new().inner_margin(egui::Margin::same(12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            if ui.button("↑").on_hover_text(t!("Übergeordneter Ordner", "Parent folder")).clicked() {
                let p = fs.path.trim_end_matches(['/', '\\']);
                let up = match p.rfind(['/', '\\']) {
                    Some(0) => "/".to_string(),
                    Some(i) => p[..i].to_string(),
                    None => String::new(),
                };
                let up = if up.len() == 2 && up.ends_with(':') { format!("{up}\\") } else { up };
                send(fs, files::Command::ReadDir(up));
            }
            let r = ui.add(egui::TextEdit::singleline(&mut fs.path_text).desired_width(ui.available_width() - 110.0));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                send(fs, files::Command::ReadDir(fs.path_text.clone()));
            }
            if ui.button(t!("↻ Neu laden", "↻ Reload")).clicked() {
                send(fs, files::Command::ReadDir(fs.path.clone()));
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let sel = fs.selected.and_then(|i| fs.entries.get(i)).cloned();
            if ui.add_enabled(sel.is_some() && fs.progress.is_none(), egui::Button::new(t!("←  Herunterladen", "←  Download"))).on_hover_text(t!("In den Zielordner auf diesem PC", "Into the target folder on this PC")).clicked() {
                if let Some(e) = &sel {
                    send(fs, files::Command::Download { remote: files::join_remote(&fs.path, &e.name), local_dir: fs.local_dir.clone() });
                }
            }
            if ui.add_enabled(fs.progress.is_none(), egui::Button::new(t!("Hochladen …", "Upload …"))).clicked() {
                if let Some(list) = rfd::FileDialog::new().set_title(t!("Dateien zum Hochladen", "Files to upload")).pick_files() {
                    send(fs, files::Command::Upload { local: list, remote_dir: fs.path.clone() });
                }
            }
            if ui.add_enabled(fs.progress.is_none(), egui::Button::new(t!("Ordner hochladen …", "Upload folder …"))).clicked() {
                if let Some(dir) = rfd::FileDialog::new().set_title(t!("Ordner zum Hochladen", "Folder to upload")).pick_folder() {
                    send(fs, files::Command::Upload { local: vec![dir], remote_dir: fs.path.clone() });
                }
            }
            if ui.button(t!("Neuer Ordner", "New folder")).clicked() {
                fs.new_folder = Some(String::new());
            }
            let del = if fs.confirm_delete { t!("Wirklich löschen?", "Really delete?") } else { t!("Löschen", "Delete") };
            if ui.add_enabled(sel.is_some(), egui::Button::new(RichText::new(del).color(crate::theme::DANGER()))).clicked() {
                if fs.confirm_delete {
                    if let Some(e) = &sel {
                        let path = files::join_remote(&fs.path, &e.name);
                        send(fs, if e.is_dir { files::Command::RemoveDir(path) } else { files::Command::RemoveFile(path) });
                        let _ = fs.cmds.send(files::Command::ReadDir(fs.path.clone()));
                    }
                    fs.confirm_delete = false;
                } else {
                    fs.confirm_delete = true;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new(tf!("Zielordner hier: {}", "Target folder here: {}", fs.local_dir.display())).small().color(dim));
            if ui.small_button(t!("Ändern", "Change")).clicked() {
                if let Some(d) = rfd::FileDialog::new().set_directory(&fs.local_dir).pick_folder() {
                    fs.local_dir = d;
                }
            }
            if ui.small_button(t!("Öffnen", "Open")).clicked() {
                let _ = std::process::Command::new(if cfg!(windows) { "explorer" } else { "open" }).arg(&fs.local_dir).spawn();
            }
        });
        if let Some(name) = fs.new_folder.as_mut() {
            let mut done = None;
            ui.horizontal(|ui| {
                ui.label(RichText::new(t!("Name des neuen Ordners:", "Name of the new folder:")).color(fg));
                let r = ui.add(egui::TextEdit::singleline(name).desired_width(220.0));
                r.request_focus();
                if (ui.button(t!("Anlegen", "Create")).clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))) && !name.trim().is_empty() {
                    done = Some(Some(name.trim().to_string()));
                }
                if ui.button(t!("Abbrechen", "Cancel")).clicked() {
                    done = Some(None);
                }
            });
            if let Some(d) = done {
                fs.new_folder = None;
                if let Some(n) = d {
                    let path = files::join_remote(&fs.path, &n);
                    send(fs, files::Command::Mkdir(path));
                    send(fs, files::Command::ReadDir(fs.path.clone()));
                }
            }
        }
        if let Some((id, done, total)) = fs.progress {
            ui.horizontal(|ui| {
                let frac = if total > 0 { done as f32 / total as f32 } else { 0.0 };
                ui.add(egui::ProgressBar::new(frac).desired_width(300.0).text(tf!("{} von {}", "{} of {}", human(done), human(total))));
                if ui.button(t!("Abbrechen", "Cancel")).clicked() {
                    send(fs, files::Command::Cancel(id));
                    fs.progress = None;
                }
            });
        } else if let Some((m, err)) = &fs.message {
            ui.label(RichText::new(m).color(if *err { crate::theme::DANGER() } else { dim }));
        }
        ui.add_space(6.0);
        // Files dropped from Explorer go into the peer's folder shown.
        let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if !dropped.is_empty() && fs.progress.is_none() {
            send(fs, files::Command::Upload { local: dropped, remote_dir: fs.path.clone() });
        }
        let mut open = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (i, e) in fs.entries.iter().enumerate() {
                let icon = if e.is_dir { "📁" } else { "📄" };
                let size = if e.is_dir { String::new() } else { human(e.size) };
                let text = RichText::new(format!("{icon}  {}", e.name)).color(fg);
                ui.horizontal(|ui| {
                    let r = ui.selectable_label(fs.selected == Some(i), text);
                    if r.clicked() {
                        fs.selected = Some(i);
                        fs.confirm_delete = false;
                    }
                    if r.double_clicked() && e.is_dir {
                        open = Some(files::join_remote(&fs.path, &e.name));
                    }
                    ui.label(RichText::new(size).small().color(dim));
                });
            }
            if fs.entries.is_empty() {
                ui.label(RichText::new(t!("Ordner leer oder noch nicht gelesen", "Folder empty or not read yet")).color(dim));
            }
        });
        if let Some(p) = open {
            send(fs, files::Command::ReadDir(p));
        }
    });
}

fn human(b: u64) -> String {
    const U: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 3 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{b} B") } else { format!("{v:.1} {}", U[i]) }
}

#[cfg(test)]
mod trust_tests {
    use super::*;

    #[test]
    fn tokens_are_kept_per_peer() {
        let a = remote::TrustToken { peer_pk: [1; 32], token: [2; 32] };
        let b = remote::TrustToken { peer_pk: [3; 32], token: [4; 32] };
        let text = trust_with("", "123456789", &a);
        let text = trust_with(&text, "987654321", &b);
        assert_eq!(trust_in(&text, "123456789"), Some(a.clone()));
        assert_eq!(trust_in(&text, "987654321"), Some(b.clone()));
        assert_eq!(trust_in(&text, "111111111"), None);
        // A new token for a peer replaces the old one and leaves the others.
        let text = trust_with(&text, "123456789", &b);
        assert_eq!(trust_in(&text, "123456789"), Some(b.clone()));
        assert_eq!(trust_in(&text, "987654321"), Some(b));
        // A broken file is no reason to fail: nothing is known, the next token starts afresh.
        assert_eq!(trust_in("kaputt", "123456789"), None);
        assert_eq!(trust_in(&trust_with("kaputt", "123456789", &a), "123456789"), Some(a));
    }
}
