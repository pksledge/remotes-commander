//! A small egui window that drives the rd_core library: server settings and
//! key (read from the installed RustDesk), an address book with online status,
//! and a real connection attempt through the ID server and relay.
//!
//! `--screenshot <file.png>`: draw ~120 frames, save the window as a PNG, exit.

use eframe::egui;
use rd_core::config::{OPT_CUSTOM_RENDEZVOUS, OPT_RELAY};
use rd_core::id::{self, validate_id};
use rd_core::messages::ConnType;
use rd_core::rendezvous::PEER_HELLO_WAIT;
use rd_core::session::ProbeResult;
use rd_core::{AddressBook, Config, Peer, Session, State};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};

fn main() -> eframe::Result<()> {
    let mut screenshot: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--screenshot" {
            screenshot = args.next();
        }
    }

    let mut builder = egui::ViewportBuilder::default()
        .with_inner_size([900.0, 620.0])
        .with_title("Remotes! Commander — RustDesk-Kern");
    if screenshot.is_some() {
        builder = builder.with_active(false);
        #[cfg(target_os = "windows")]
        {
            builder = builder.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }

    let options = eframe::NativeOptions { viewport: builder, ..Default::default() };
    eframe::run_native("rd_core_demo", options, Box::new(|cc| Ok(Box::new(App::new(cc, screenshot)))))
}

enum Ev {
    Probes(Vec<ProbeResult>),
    Online(Result<Vec<(String, bool)>, String>),
    Log(String),
    State(State),
}

struct App {
    cfg: Config,
    cfg_source: &'static str,
    book: AddressBook,
    online: HashMap<String, bool>,
    online_note: String,
    peer_input: String,
    id_error: Option<String>,
    session: Option<Session>,
    busy: bool,
    probes: Vec<ProbeResult>,
    custom_server: String,
    relay_server: String,
    tx: Sender<Ev>,
    rx: Receiver<Ev>,
    ctx: egui::Context,
    screenshot: Option<String>,
    frame: u32,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, screenshot: Option<String>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = egui::Color32::from_rgb(0x18, 0x1c, 0x24);
        visuals.window_fill = egui::Color32::from_rgb(0x1e, 0x23, 0x2d);
        cc.egui_ctx.set_visuals_of(egui::Theme::Dark, visuals);
        cc.egui_ctx.set_theme(egui::ThemePreference::Dark);

        let (cfg, cfg_source) = match Config::from_rustdesk() {
            Some(c) if !c.rendezvous_servers().is_empty() && !c.get(OPT_CUSTOM_RENDEZVOUS).is_empty() => {
                (c, "aus den RustDesk-Einstellungen")
            }
            _ => {
                let mut c = Config::default();
                c.set(OPT_CUSTOM_RENDEZVOUS, "rustdesk.example.com");
                (c, "Voreinstellung")
            }
        };
        let mut book = AddressBook::default();
        for (i, (pid, alias)) in [("123456789", "Büro-PC"), ("987654321", "Laptop")].iter().enumerate() {
            book.peers.push(Peer { id: pid.to_string(), alias: alias.to_string(), favourite: i == 0 });
        }
        let (tx, rx) = channel();
        let app = Self {
            custom_server: cfg.get(OPT_CUSTOM_RENDEZVOUS).to_string(),
            relay_server: cfg.get(OPT_RELAY).to_string(),
            cfg,
            cfg_source,
            book,
            online: HashMap::new(),
            online_note: String::new(),
            peer_input: "123 456 789".to_string(),
            id_error: None,
            session: None,
            busy: false,
            probes: Vec::new(),
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
            screenshot,
            frame: 0,
        };
        app.check_servers();
        app
    }

    fn spawn(&self, job: impl FnOnce(&Sender<Ev>) + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            job(&tx);
            ctx.request_repaint();
        });
    }

    fn check_servers(&self) {
        let cfg = self.cfg.clone();
        let ids: Vec<String> = self.book.peers.iter().map(|p| p.id.clone()).collect();
        self.spawn(move |tx| {
            let _ = tx.send(Ev::Probes(rd_core::probe_servers(&cfg)));
            let res = rd_core::online_states(&cfg, &ids)
                .map(|states| ids.into_iter().zip(states).collect())
                .map_err(|f| f.text());
            let _ = tx.send(Ev::Online(res));
        });
    }

    fn try_connect(&mut self, raw: &str) {
        if self.busy {
            return;
        }
        let peer = match validate_id(raw) {
            Ok(p) => p,
            Err(e) => {
                self.id_error = Some(e.to_string());
                return;
            }
        };
        self.id_error = None;
        self.book.touch(&peer);
        let mut s = Session::new(&peer);
        s.start();
        self.session = Some(s);
        self.busy = true;
        let cfg = self.cfg.clone();
        let ctx = self.ctx.clone();
        self.spawn(move |tx| {
            let mut log = |line: String| {
                let _ = tx.send(Ev::Log(line));
                ctx.request_repaint();
            };
            let state = match rd_core::connect_relay(&cfg, &peer, ConnType::Default, &mut log) {
                Err(f) => State::Failed(f),
                Ok(mut link) => {
                    let _ = tx.send(Ev::State(State::Relaying));
                    match link.await_peer(PEER_HELLO_WAIT) {
                        Ok(h) => {
                            log(if h.encrypted { "Verbindung zur Gegenstelle verschlüsselt" } else { "Verbindung zur Gegenstelle unverschlüsselt" }.into());
                            if h.login_challenge.is_some() {
                                log("Gegenstelle fragt nach dem Passwort (Anmeldung folgt im nächsten Schritt)".into());
                            }
                            State::PeerReached { verified: h.verified }
                        }
                        Err(f) => State::Failed(f),
                    }
                }
            };
            let _ = tx.send(Ev::State(state));
        });
    }

    fn drain(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Ev::Probes(p) => self.probes = p,
                Ev::Online(Ok(list)) => {
                    self.online = list.into_iter().collect();
                    self.online_note.clear();
                }
                Ev::Online(Err(e)) => self.online_note = e,
                Ev::Log(line) => {
                    if let Some(s) = &mut self.session {
                        s.log.push(line);
                    }
                }
                Ev::State(st) => {
                    if !matches!(st, State::Relaying) {
                        self.busy = false;
                    }
                    if let Some(s) = &mut self.session {
                        s.set(st);
                    }
                }
            }
        }
    }
}

const GREEN: egui::Color32 = egui::Color32::from_rgb(0x3c, 0xd0, 0x7a);
const RED: egui::Color32 = egui::Color32::from_rgb(0xd0, 0x5a, 0x4a);
const GREY: egui::Color32 = egui::Color32::from_rgb(0x80, 0x86, 0x90);

/// A small filled status circle.
fn dot(ui: &mut egui::Ui, color: egui::Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 5.0, color);
    resp
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain();
        let accent = egui::Color32::from_rgb(0x2e, 0xa0, 0x6b);

        egui::TopBottomPanel::top("bar").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading(egui::RichText::new("Remotes! Commander").color(accent).strong());
                ui.label(egui::RichText::new("· RustDesk-Kern").weak());
            });
            ui.add_space(4.0);
        });

        egui::SidePanel::left("peers").min_width(250.0).show(ctx, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.strong("Adressbuch");
                if ui.small_button("Online prüfen").clicked() {
                    self.check_servers();
                }
            });
            ui.separator();
            let ids: Vec<(String, String, bool)> =
                self.book.peers.iter().map(|p| (p.id.clone(), p.alias.clone(), p.favourite)).collect();
            for (pid, alias, fav) in ids {
                ui.horizontal(|ui| {
                    let (col, tip) = match self.online.get(&pid) {
                        Some(true) => (GREEN, "online"),
                        Some(false) => (RED, "offline"),
                        None => (GREY, "unbekannt"),
                    };
                    dot(ui, col).on_hover_text(tip);
                    if fav {
                        ui.colored_label(accent, "★");
                    }
                    let label = if alias.is_empty() { id::display(&pid) } else { format!("{alias} ({})", id::display(&pid)) };
                    if ui.button(label).clicked() {
                        self.peer_input = id::display(&pid);
                        self.try_connect(&pid);
                    }
                });
            }
            if !self.online_note.is_empty() {
                ui.label(egui::RichText::new(format!("Online-Status: {}", self.online_note)).small().weak());
            }
            ui.add_space(10.0);
            ui.strong("Server");
            ui.separator();
            if self.probes.is_empty() {
                ui.label(egui::RichText::new("wird geprüft …").weak());
            }
            for p in &self.probes {
                ui.horizontal(|ui| {
                    dot(ui, if p.ok { GREEN } else { RED }).on_hover_text(&p.detail);
                    ui.label(format!("{}: {}", p.role, p.addr));
                });
            }
            ui.horizontal(|ui| {
                let ok = self.cfg.key_status() == "Schlüssel gesetzt";
                dot(ui, if ok { GREEN } else { GREY });
                ui.label(self.cfg.key_status());
            });
            ui.label(egui::RichText::new(format!("Einstellungen {}", self.cfg_source)).small().weak());
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(8.0);
            ui.strong("Mit einem Gerät verbinden");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("ID:");
                let resp = ui.add(egui::TextEdit::singleline(&mut self.peer_input).desired_width(200.0));
                let button = egui::Button::new(egui::RichText::new("Verbinden").color(egui::Color32::WHITE)).fill(accent);
                let go = ui.add_enabled(!self.busy, button).clicked();
                if go || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                    let raw = self.peer_input.clone();
                    self.try_connect(&raw);
                }
                if self.busy {
                    ui.spinner();
                }
            });
            if let Some(e) = &self.id_error {
                ui.colored_label(egui::Color32::from_rgb(0xe0, 0x7a, 0x5a), format!("Ungültige ID: {e}"));
            }

            ui.add_space(14.0);
            ui.collapsing("Server-Konfiguration", |ui| {
                egui::Grid::new("cfg").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label("ID-/Vermittlungsserver");
                    if ui.text_edit_singleline(&mut self.custom_server).changed() {
                        self.cfg.set(OPT_CUSTOM_RENDEZVOUS, &self.custom_server);
                    }
                    ui.end_row();
                    ui.label("Relay-Server");
                    if ui.text_edit_singleline(&mut self.relay_server).changed() {
                        self.cfg.set(OPT_RELAY, &self.relay_server);
                    }
                    ui.end_row();
                    ui.label("Schlüssel");
                    ui.label(format!("{} (wird nie angezeigt)", self.cfg.key_status()));
                    ui.end_row();
                });
                ui.add_space(4.0);
                for s in self.cfg.rendezvous_servers() {
                    ui.label(format!("→ wird benutzt: {s}"));
                }
                ui.label(format!("→ Relay: {}", self.cfg.relay_server()));
                if ui.button("Server prüfen").clicked() {
                    self.check_servers();
                }
            });

            ui.add_space(14.0);
            ui.strong("Sitzung");
            ui.separator();
            egui::Frame::group(ui.style()).show(ui, |ui| match &self.session {
                None => {
                    ui.label("Noch keine Sitzung. Oben eine ID eingeben und auf Verbinden klicken.");
                }
                Some(s) => {
                    ui.horizontal(|ui| {
                        ui.label("Gerät:");
                        ui.strong(id::display(&s.peer_id));
                    });
                    let col = match &s.state {
                        State::PeerReached { .. } | State::Connected(_) => GREEN,
                        State::Failed(_) => RED,
                        _ => GREY,
                    };
                    ui.horizontal(|ui| {
                        ui.label("Status:");
                        ui.colored_label(col, s.state.text());
                    });
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("Verlauf:").weak());
                    for line in &s.log {
                        ui.label(format!("· {line}"));
                    }
                }
            });
        });

        if self.screenshot.is_some() {
            self.frame += 1;
            ctx.request_repaint();
            if self.frame == 118 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
            if self.frame >= 120 {
                let image = ctx.input(|i| {
                    i.events.iter().rev().find_map(|e| match e {
                        egui::Event::Screenshot { image, .. } => Some(image.clone()),
                        _ => None,
                    })
                });
                if let Some(img) = image {
                    let path = self.screenshot.clone().unwrap_or_default();
                    if let Some(dir) = std::path::Path::new(&path).parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = image::save_buffer(&path, img.as_raw(), img.width() as u32, img.height() as u32, image::ColorType::Rgba8);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else if self.frame >= 240 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }
}
