#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// First: its macros t! and tf! are used by every module below.
#[macro_use]
mod i18n;
mod app;
mod awake;
mod check;
mod cose;
mod crypto;
mod data_view;
mod editor;
mod embed;
mod exchange;
mod gather;
mod hello;
mod hostplan;
mod updates;
mod snippet_export;
mod hosts;
mod http;
mod icon;
mod keyguard;
mod keymarks;
mod kit;
mod library;
mod lock;
mod model;
mod protect;
#[cfg(windows)]
mod rdpax;
mod rdp_native;
mod rdp_tab;
mod rustdesk_tab;
mod reach;
mod remote;
mod sftp;
mod shell;
mod single;
mod snippet_import;
mod sshrun;
mod startlog;
mod secrets;
mod sync;
mod term;
mod theme;
mod views;
mod upkeep;
mod tresor;
mod vaultwarden;
mod vnc;
mod web;
mod widgets;
mod workspace;
mod wol;

use eframe::egui;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Wraps the app with the `--screenshot <file.png>` mode: draw ~120 frames,
/// save the window's picture and exit.
struct Runner {
    app: app::App,
    shot_path: Option<PathBuf>,
    frames: u32,
    requested: bool,
    image: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
    /// `--web-test <url>`: open this page in a web tab with a test sign-in, print the
    /// page's title once it has one, and leave.
    web_test: Option<String>,
}

impl eframe::App for Runner {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // Web pages in tabs become children of this window (Windows and Mac; on Linux
        // they open in the system's browser).
        #[cfg(any(windows, target_os = "macos"))]
        if crate::web::parent() == 0 {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = frame.window_handle() {
                let p = match h.as_raw() {
                    RawWindowHandle::Win32(w) => w.hwnd.get(),
                    RawWindowHandle::AppKit(a) => a.ns_view.as_ptr() as isize,
                    _ => 0,
                };
                crate::web::PARENT.store(p, std::sync::atomic::Ordering::Relaxed);
            }
        }
        // The Windows Hello prompt is shown over this window.
        #[cfg(windows)]
        if self.app.lock.hwnd == 0 {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = frame.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    self.app.lock.hwnd = w.hwnd.get();
                }
            }
        }
        let _ = &frame;
        self.app.frame(ui);
        if let Some(addr) = std::env::args().position(|a| a == "--rdp-test").and_then(|i| std::env::args().nth(i + 1)) {
            self.frames += 1;
            ui.ctx().request_repaint();
            // With `--screenshot` the picture is taken once the test has its answer.
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if let Some(line) = self.app.rdp_test_step(ui.ctx(), &addr, self.frames) {
                if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    println!("{line}");
                }
                if self.shot_path.is_none() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                if !self.requested {
                    self.frames = shot_frames();
                }
            } else {
                return;
            }
        }
        if let Some(id) = std::env::args().position(|a| a == "--rd-test").and_then(|i| std::env::args().nth(i + 1)) {
            self.frames += 1;
            ui.ctx().request_repaint();
            if let Some(line) = self.app.rd_test_step(ui.ctx(), &id, self.frames) {
                println!("{line}");
                if self.shot_path.is_none() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                self.frames = shot_frames();
            } else {
                return;
            }
        }
        if let Some(url) = self.web_test.clone() {
            self.frames += 1;
            ui.ctx().request_repaint();
            let line = if std::env::args().any(|a| a == "--split-test") {
                self.app.split_test_step(ui.ctx(), &url, self.frames)
            } else if std::env::args().any(|a| a == "--focus-test") {
                self.app.focus_test_step(ui.ctx(), &url, self.frames)
            } else {
                self.app.web_test_step(ui.ctx(), &url, self.frames)
            };
            if let Some(line) = line {
                println!("{line}");
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        let Some(path) = self.shot_path.clone() else { return };
        let ctx = ui.ctx().clone();
        self.frames += 1;
        ctx.request_repaint();
        if self.frames >= shot_frames() && !self.requested {
            self.requested = true;
            let slot = self.image.clone();
            let c2 = ctx.clone();
            ctx.request_screenshot(move |img| {
                *slot.lock().unwrap() = Some(img);
                c2.request_repaint();
            });
        }
        let taken = self.image.lock().unwrap().take();
        if let Some(img) = taken {
            if let Err(e) = save_png(&path, &img) {
                eprintln!("could not save screenshot: {e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.frames > shot_frames() + 480 {
            eprintln!("screenshot did not arrive");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// What the app needs from the keychain before it can open its files and sync: the key
/// for the files, the sync password, the server token. Read here, beside the window.
fn fetch_from_keychain() -> StartState {
    match protect::warm() {
        protect::Warm::Ready => {
            sync::preload_secrets();
            StartState::Ready
        }
        // `--rdp-test` with RC_TEST_MASTER: the test password, so the test can run in a
        // container without a password store (never outside the test modes).
        protect::Warm::NeedsMaster { exists } if std::env::args().any(|a| a == "--rdp-test") && std::env::var("RC_TEST_MASTER").is_ok() => {
            let pw = std::env::var("RC_TEST_MASTER").unwrap_or_default();
            let result = if exists { protect::master_unlock(&pw) } else { protect::master_create(&pw) };
            match result {
                Ok(()) => {
                    sync::preload_secrets();
                    StartState::Ready
                }
                Err(e) => {
                    println!("FEHLER Master-Kennwort: {e}");
                    StartState::NeedsMaster { exists }
                }
            }
        }
        // No password store (a Linux container): the window asks for the master password.
        protect::Warm::NeedsMaster { exists } => StartState::NeedsMaster { exists },
        // Windows: the window asks for Windows Hello; nothing is read before.
        protect::Warm::NeedsHello { exists } => StartState::NeedsHello { exists },
    }
}

/// Asks the keychain beside the window. `slow`: only waits this long (`--start-test`).
fn ask_keychain(slow: Option<u64>) -> std::sync::mpsc::Receiver<StartState> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let state = match slow {
            Some(secs) => {
                std::thread::sleep(std::time::Duration::from_secs(secs));
                StartState::Ready
            }
            None => fetch_from_keychain(),
        };
        let _ = tx.send(state);
    });
    rx
}

/// Opens the protection for a command that runs without the window. False: it stays
/// closed, and why is said.
fn cli_unlock() -> bool {
    match protect::warm() {
        protect::Warm::Ready => true,
        protect::Warm::NeedsMaster { exists } => {
            let unlocked = exists && std::env::var("RC_TEST_MASTER").is_ok_and(|pw| protect::master_unlock(&pw).is_ok());
            if !unlocked {
                println!("Der Tresor ist mit dem Master-Kennwort geschützt – ohne Fenster nicht zu öffnen.");
            }
            unlocked
        }
        protect::Warm::NeedsHello { .. } => {
            println!("Windows Hello fragt nach der Bestätigung …");
            match protect::hello_unlock() {
                Ok(()) => true,
                Err(e) => {
                    println!("Der Tresor bleibt gesperrt: {e}");
                    false
                }
            }
        }
    }
}

/// What the start thread found.
enum StartState {
    Ready,
    NeedsMaster { exists: bool },
    NeedsHello { exists: bool },
}

/// The screen that waits for Windows Hello before the app opens its files (protect.rs,
/// hello mode).
struct HelloForm {
    /// The data folder is bound to Windows Hello already; else this confirmation binds it.
    exists: bool,
    error: Option<String>,
    working: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    /// Asked once by itself at the start; after that the button asks.
    asked: bool,
}

impl HelloForm {
    fn new(exists: bool) -> HelloForm {
        HelloForm { exists, error: None, working: None, asked: false }
    }
}

/// Draws the screen that waits for Windows Hello; true once the key is released. Until
/// then nothing of the app exists: no host, no password, no sync.
/// The mark of the program above a screen that asks for something before the app opens.
fn screen_mark(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(64.0), egui::Sense::hover());
    ui.painter().rect_filled(r, 16.0, theme::ACCENT());
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ">_", egui::FontId::monospace(27.0), theme::ON_ACCENT());
    ui.add_space(16.0);
}

/// Another copy has the data folder and does not answer. `Some(true)`: open all the same,
/// `Some(false)`: quit.
fn busy_screen(ui: &mut egui::Ui) -> Option<bool> {
    let mut answer = None;
    egui::CentralPanel::default().show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.16).max(24.0));
            ui.set_max_width(480.0);
            screen_mark(ui);
            ui.heading(t!("Remotes! Commander läuft schon", "Remotes! Commander is already running"));
            ui.add_space(8.0);
            ui.label(t!("Eine andere Remotes!-Commander-App benutzt denselben Datenordner und antwortet nicht – vielleicht in einer anderen \
                 Sitzung. Laufen beide zugleich, kann die eine Änderungen der anderen überschreiben. Sobald die andere beendet ist, geht es \
                 hier von selbst weiter.", "Another Remotes! Commander uses the same data folder and does not respond – perhaps in another session. If both run at once, one can overwrite the other's changes. As soon as the other one has quit, this one continues by itself."));
            ui.add_space(14.0);
            if ui.add(widgets::accent_btn(t!("Beenden", "Quit")).min_size(egui::vec2(260.0, 42.0))).clicked() {
                answer = Some(false);
            }
            ui.add_space(6.0);
            if ui.add(egui::Button::new(t!("Trotzdem öffnen", "Open anyway")).min_size(egui::vec2(260.0, 36.0))).clicked() {
                answer = Some(true);
            }
            // In the preview an example: pictures don't show this computer's folders.
            let demo = std::env::args().any(|a| a == "--demo");
            if let Some(dir) = if demo { Some("~/Remotes Commander".into()) } else { model::data_dir() } {
                ui.add_space(12.0);
                ui.label(egui::RichText::new(tf!("Daten: {}", "Data: {}", dir.display())).small().color(theme::TEXT_DIM()));
            }
        });
    });
    answer
}

fn hello_screen(ui: &mut egui::Ui, f: &mut HelloForm) -> bool {
    if let Some(rx) = &f.working {
        match rx.try_recv() {
            Ok(Ok(())) => return true,
            Ok(Err(e)) => {
                f.error = Some(e);
                f.working = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => f.working = None,
        }
    }
    // An installation that is bound asks at once, as the lock always did; the first
    // binding waits for the button – it says first what is about to happen.
    let mut go = f.exists && !f.asked;
    egui::CentralPanel::default().show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.16).max(24.0));
            ui.set_max_width(480.0);
            screen_mark(ui);
            ui.heading(t!("Remotes! Commander ist gesperrt", "Remotes! Commander is locked"));
            ui.add_space(8.0);
            ui.label(if f.exists {
                t!("Bestätigen Sie mit Windows Hello – Gesicht, Fingerabdruck oder PIN. Erst danach werden Hosts, Kennwörter und der \
                 Abgleich geöffnet.", "Confirm with Windows Hello – face, fingerprint or PIN. Only then are hosts, passwords and sync opened.")
            } else {
                t!("Ab dieser Fassung gibt Windows den Schlüssel zu Hosts, Kennwörtern und den Geheimnissen des Abgleichs erst nach der \
                 Bestätigung mit Windows Hello frei – Gesicht, Fingerabdruck oder PIN. Zum Einrichten fragt Windows jetzt bis zu dreimal \
                 (Schlüssel anlegen, zweimal unterschreiben), danach einmal je Start. Vorhandene Daten bleiben erhalten und werden \
                 umgestellt.\n\nWird die PIN in Windows später zurückgesetzt, lassen sich die Daten dieses PCs nicht mehr öffnen – \
                 der Abgleich oder ein Backup bringt sie zurück.", "From this version on, Windows releases the key to hosts, passwords and the sync secrets only after confirmation with Windows Hello – face, fingerprint or PIN. For setup, Windows now asks up to three times (create key, sign twice), then once per start. Existing data is kept and migrated.\n\nIf the PIN is reset in Windows later, the data on this PC can no longer be opened – the sync or a backup brings it back.")
            });
            ui.add_space(14.0);
            if f.working.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t!("Warte auf Windows Hello …", "Waiting for Windows Hello …"));
                });
            } else if ui.add(widgets::accent_btn(if f.exists { t!("Mit Windows Hello entsperren", "Unlock with Windows Hello") } else { t!("Mit Windows Hello einrichten", "Set up with Windows Hello") }).min_size(egui::vec2(260.0, 42.0))).clicked()
                || ui.input(|i| i.key_pressed(egui::Key::Enter))
            {
                go = true;
            }
            if let Some(e) = &f.error {
                ui.add_space(8.0);
                ui.label(egui::RichText::new(e).color(theme::WARN()));
            }
        });
    });
    if go && f.working.is_none() {
        f.asked = true;
        f.error = None;
        let (tx, rx) = std::sync::mpsc::channel();
        f.working = Some(rx);
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let result = protect::hello_unlock();
            if result.is_ok() {
                sync::preload_secrets();
            }
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    false
}

/// The form asking for the master password (protect.rs, master mode).
struct MasterForm {
    /// One was set before: enter it. Otherwise: set one now (typed twice).
    exists: bool,
    first: String,
    second: String,
    error: Option<String>,
    /// Checking (Argon2 takes a moment): the answer comes here.
    working: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
}

impl MasterForm {
    fn new(exists: bool) -> MasterForm {
        MasterForm { exists, first: String::new(), second: String::new(), error: None, working: None }
    }
}

/// Draws the master password form; true once the password is taken.
fn master_screen(ui: &mut egui::Ui, f: &mut MasterForm) -> bool {
    if let Some(rx) = &f.working {
        match rx.try_recv() {
            Ok(Ok(())) => return true,
            Ok(Err(e)) => {
                f.error = Some(e);
                f.working = None;
                f.first.clear();
                f.second.clear();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => f.working = None,
        }
    }
    let mut go = false;
    egui::CentralPanel::default().show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.16).max(24.0));
            ui.set_max_width(440.0);
            screen_mark(ui);
            ui.heading(if f.exists { t!("Master-Kennwort eingeben", "Enter master password") } else { t!("Master-Kennwort festlegen", "Set master password") });
            ui.add_space(8.0);
            ui.label(if protect::hello_mode() && f.exists {
                t!("Über Remotedesktop gibt es kein Windows Hello – hier öffnet das Master-Kennwort dieselben Daten wie Windows Hello am PC.", "There is no Windows Hello over Remote Desktop – here the master password opens the same data as Windows Hello at the PC.")
            } else if protect::hello_mode() {
                t!("Über Remotedesktop gibt es kein Windows Hello. Remotes! Commander verschlüsselt Hosts und Kennwörter dieses PCs deshalb \
                 mit einem Master-Kennwort, das Sie jetzt festlegen. Am PC selbst bindet sich später Windows Hello an dieselben Daten: \
                 dort einmal das Master-Kennwort eingeben, danach genügt Windows Hello.", "There is no Windows Hello over Remote Desktop. Remotes! Commander therefore encrypts this PC's hosts and passwords with a master password, which you set now. At the PC itself, Windows Hello later binds to the same data: enter the master password there once, after that Windows Hello is enough.")
            } else if f.exists {
                t!("Remotes! Commander schützt Hosts und Kennwörter auf diesem Rechner mit Ihrem Master-Kennwort.", "Remotes! Commander protects hosts and passwords on this computer with your master password.")
            } else {
                t!("Auf diesem Rechner gibt es keinen Kennwortspeicher (etwa in einem Kasm-Container). Remotes! Commander \
                 verschlüsselt Hosts und Kennwörter deshalb mit einem Master-Kennwort, das Sie jetzt festlegen. Es lässt sich \
                 nicht wiederherstellen – ist der Abgleich eingerichtet, kommen die Daten von dort zurück.", "This computer has no password store (for example in a Kasm container). Remotes! Commander therefore encrypts hosts and passwords with a master password that you set now. It cannot be recovered – if sync is set up, the data comes back from there.")
            });
            ui.add_space(12.0);
            let busy = f.working.is_some();
            let a = ui.add_enabled(!busy, egui::TextEdit::singleline(&mut f.first).password(true).hint_text(t!("Master-Kennwort", "Master password")).desired_width(360.0));
            if !busy && f.first.is_empty() && !a.has_focus() && ui.memory(|m| m.focused().is_none()) {
                a.request_focus();
            }
            let mut enter = a.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if !f.exists {
                ui.add_space(4.0);
                let b = ui.add_enabled(!busy, egui::TextEdit::singleline(&mut f.second).password(true).hint_text(t!("noch einmal", "once more")).desired_width(360.0));
                enter = b.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            }
            let long = f.first.chars().count() >= protect::MASTER_MIN;
            let ok = long && (f.exists || f.first == f.second);
            ui.add_space(10.0);
            if !f.exists && !f.first.is_empty() && !long {
                ui.label(egui::RichText::new(tf!("Mindestens {} Zeichen.", "At least {} characters.", protect::MASTER_MIN)).small().color(theme::TEXT_DIM()));
            } else if !f.exists && !f.second.is_empty() && f.first != f.second {
                ui.label(egui::RichText::new(t!("Die beiden Eingaben sind verschieden.", "The two entries differ.")).small().color(theme::TEXT_DIM()));
            }
            if busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t!("prüft …", "checking …"));
                });
            } else if (ui.add_enabled(ok, widgets::accent_btn(if f.exists { t!("Entsperren", "Unlock") } else { t!("Festlegen", "Set") }).min_size(egui::vec2(260.0, 42.0))).clicked() || enter) && ok {
                go = true;
            }
            if let Some(e) = &f.error {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(e).color(theme::WARN()));
            }
            ui.add_space(14.0);
            if let Some(dir) = model::data_dir() {
                ui.label(
                    egui::RichText::new(tf!(
                        "Daten: {} – vergessen, dann lässt sich dieser Ordner nur noch umbenennen und neu beginnen.", "Data: {} – if forgotten, this folder can only be renamed and started over.",
                        dir.display()
                    ))
                    .small()
                    .color(theme::TEXT_DIM()),
                );
            }
        });
    });
    if go {
        let (tx, rx) = std::sync::mpsc::channel();
        let (password, exists) = (f.first.clone(), f.exists);
        f.error = None;
        f.working = Some(rx);
        std::thread::spawn(move || {
            let result = if exists { protect::master_unlock(&password) } else { protect::master_create(&password) };
            if result.is_ok() {
                sync::preload_secrets();
            }
            let _ = tx.send(result);
        });
    }
    false
}

/// Shows the window at once and builds the app when the keychain has answered. Until
/// 2.2.0 the app read the keychain (and asked the SSH agent) on the window's thread
/// before the window existed: whatever did not answer left an app without a window
/// that macOS offered to reopen.
struct Starter {
    waiting: Option<std::sync::mpsc::Receiver<StartState>>,
    /// Another copy has the data folder and did not answer (single.rs).
    busy: bool,
    /// The master password is asked for (no password store on this system).
    master: Option<MasterForm>,
    /// Windows Hello is asked for (Windows: it releases the key of the files).
    hello: Option<HelloForm>,
    since: std::time::Instant,
    make: Option<Box<dyn FnOnce(&egui::Context) -> Runner>>,
    runner: Option<Runner>,
    /// `--start-test <seconds> --screenshot <file.png>` with more than 5 seconds: the
    /// picture is taken of the waiting window itself.
    shot: Option<PathBuf>,
    image: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
    requested: bool,
}

impl eframe::App for Starter {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // Another start called: this window comes to the front.
        if single::called() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if let Some(runner) = self.runner.as_mut() {
            return runner.ui(ui, frame);
        }
        if self.busy {
            match busy_screen(ui) {
                None => {
                    // The other copy may end in the meantime: then this one goes on by itself.
                    if self.shot.is_some() || !single::free_now() {
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(if self.shot.is_some() { 100 } else { 700 }));
                        self.shot_tick(ui.ctx());
                        return;
                    }
                }
                Some(false) => {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                Some(true) => startlog::note(t!("Zweite App auf demselben Datenordner, auf Wunsch geöffnet", "Second app on the same data folder, opened on request")),
            }
            self.busy = false;
            single::listen(ui.ctx().clone());
            self.waiting = Some(ask_keychain(None));
        }
        if let Some(form) = self.master.as_mut() {
            if !master_screen(ui, form) {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                self.shot_tick(ui.ctx());
                return;
            }
            self.master = None;
        } else if let Some(form) = self.hello.as_mut() {
            if !hello_screen(ui, form) {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                self.shot_tick(ui.ctx());
                return;
            }
            self.hello = None;
        } else if let Some(rx) = &self.waiting {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    starting_screen(ui, self.since.elapsed());
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    self.shot_tick(ui.ctx());
                    return;
                }
                Ok(StartState::NeedsMaster { exists }) => {
                    self.waiting = None;
                    self.master = Some(MasterForm::new(exists));
                    ui.ctx().request_repaint();
                    return;
                }
                Ok(StartState::NeedsHello { exists }) => {
                    self.waiting = None;
                    self.hello = Some(HelloForm::new(exists));
                    ui.ctx().request_repaint();
                    return;
                }
                Ok(StartState::Ready) | Err(std::sync::mpsc::TryRecvError::Disconnected) => self.waiting = None,
            }
        }
        if let Some(make) = self.make.take() {
            // Built now, drawn from the next frame on (its fonts and colours count from then).
            self.runner = Some(make(ui.ctx()));
            ui.ctx().request_repaint();
        }
    }
}

impl Starter {
    /// With a picture asked for (`--start-test` over 5 s, `--master-vorschau`): taken of
    /// the window as it is after three seconds, then the window closes.
    fn shot_tick(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot.clone() else { return };
        if self.since.elapsed().as_secs() >= 3 && !self.requested {
            self.requested = true;
            let slot = self.image.clone();
            let c2 = ctx.clone();
            ctx.request_screenshot(move |img| {
                *slot.lock().unwrap() = Some(img);
                c2.request_repaint();
            });
        }
        let taken = self.image.lock().unwrap().take();
        if let Some(img) = taken {
            if let Err(e) = save_png(&path, &img) {
                eprintln!("could not save screenshot: {e}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// What the window shows while the keychain has not answered.
fn starting_screen(ui: &mut egui::Ui, waited: std::time::Duration) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.28).max(40.0));
            screen_mark(ui);
            ui.heading(t!("Remotes! Commander startet …", "Remotes! Commander is starting …"));
            ui.add_space(10.0);
            if waited.as_secs() >= 2 {
                ui.label(starting_note(waited.as_secs()));
            }
        });
    });
}

fn starting_note(secs: u64) -> String {
    let what = if cfg!(target_os = "macos") {
        t!("Wartet auf den Schlüsselbund von macOS. Fragt macOS nach der Erlaubnis: Kennwort eingeben und „Immer erlauben“ wählen – \
         dann fragt es bei dieser Fassung nicht wieder. Liegt die Abfrage hinter einem anderen Fenster, zeigt sie Mission Control.", "Waiting for the macOS keychain. If macOS asks for permission: enter your password and choose “Always Allow” – then it won't ask again for this version. If the prompt is behind another window, Mission Control shows it.")
    } else {
        t!("Wartet auf den Kennwortspeicher des Systems.", "Waiting for the system password store.")
    };
    tf!("{what}\n\nSeit {secs} s.", "{what}\n\nFor {secs} s.")
}

fn save_png(path: &PathBuf, img: &egui::ColorImage) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
    }
    let [w, h] = img.size;
    let mut bytes = Vec::with_capacity(w * h * 4);
    for p in &img.pixels {
        bytes.extend_from_slice(&[p.r(), p.g(), p.b(), 255]);
    }
    image::save_buffer(path, &bytes, w as u32, h as u32, image::ExtendedColorType::Rgba8)
        .map_err(|e| e.to_string())
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    i18n::init();
    let shot_path = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    // Started by ssh as its askpass (remote::askpass_env): answer and leave.
    if std::env::var_os("RC_ASKPASS").is_some() && shot_path.is_none() {
        match remote::answer_askpass(args.get(1).map(String::as_str).unwrap_or("")) {
            Some(a) => {
                println!("{a}");
                return Ok(());
            }
            None => std::process::exit(1),
        }
    }
    // `--rdp-test` with `--screenshot` connects for real (with RC_DATA_DIR for a data
    // folder of its own): the preview data would not let it.
    let demo = (shot_path.is_some() && !args.iter().any(|a| a == "--rdp-test")) || args.iter().any(|a| a == "--demo");
    // The Remote Desktop control (rdpax) needs COM on this window thread.
    #[cfg(windows)]
    rdpax::init_com();
    // `--keychain-test` checks the protection of the app's files with the real keychain
    // or DPAPI: a made-up file in a temporary folder is written, looked at and read back.
    if args.iter().any(|a| a == "--keychain-test") {
        let dir = std::env::temp_dir().join(format!("rc-keychain-test-{}", std::process::id()));
        let file = dir.join("probe.json");
        let text = r#"{"probe":"nur ein Test","password":"kein-echtes-kennwort"}"#;
        // Master mode (no password store, or RC_SCHUTZ=master): RC_TEST_MASTER gives the
        // test password, set the first time and checked from then on.
        match protect::warm() {
            protect::Warm::Ready => {}
            protect::Warm::NeedsMaster { exists } => {
                let Ok(pw) = std::env::var("RC_TEST_MASTER") else {
                    println!("MASTER-KENNWORT NÖTIG (schon festgelegt: {exists}) – RC_TEST_MASTER gibt eines für den Test");
                    return Ok(());
                };
                let result = if exists { protect::master_unlock(&pw) } else { protect::master_create(&pw) };
                match result {
                    Ok(()) => println!("Master-Kennwort {}", if exists { "angenommen" } else { "festgelegt" }),
                    Err(e) => {
                        println!("FEHLER Master-Kennwort: {e}");
                        return Ok(());
                    }
                }
            }
            // Windows: the key comes from Windows Hello (`--tresor-check` looks closer).
            protect::Warm::NeedsHello { .. } => {
                if let Err(e) = protect::hello_unlock() {
                    println!("FEHLER Windows Hello: {e}");
                    return Ok(());
                }
            }
        }
        let line = match protect::write(&file, text) {
            Err(e) => tf!("FEHLER beim Schreiben: {e}", "ERROR while writing: {e}"),
            Ok(()) => {
                let raw = std::fs::read_to_string(&file).unwrap_or_default();
                let kind = serde_json::from_str::<serde_json::Value>(&raw).ok().and_then(|v| v.get("protection").and_then(|p| p.as_str()).map(String::from)).unwrap_or_default();
                let hidden = !raw.contains("kein-echtes-kennwort");
                let back = protect::read(&file).as_deref() == Some(text);
                format!("Schutz={kind} auf_der_Platte_unlesbar={hidden} zurueckgelesen={back} | {}", protect::describe())
            }
        };
        let _ = std::fs::remove_dir_all(&dir);
        println!("{line}");
        if let Some(out) = args.iter().position(|a| a == "--keychain-test").and_then(|i| args.get(i + 1)) {
            let _ = std::fs::write(out, &line);
        }
        return Ok(());
    }
    // `--tresor-check [datei]` (Windows): shows that the app's files open through
    // Windows Hello only – with made-up content in a folder of its own, the real data
    // is not touched. Says each step in a box and what it found at the end.
    if let Some(i) = args.iter().position(|a| a == "--tresor-check") {
        let dir = std::env::temp_dir().join(format!("rc-tresor-check-{}", std::process::id()));
        // Nothing else runs yet: no other thread reads the environment.
        unsafe { std::env::set_var("RC_DATA_DIR", &dir) };
        let (lines, good) = protect::self_check(&startlog::tell);
        let _ = std::fs::remove_dir_all(&dir);
        let verdict = if good { t!("ERGEBNIS: bestanden – die Dateien öffnet nur Windows Hello.", "RESULT: passed – the files open only with Windows Hello.") } else { t!("ERGEBNIS: NICHT bestanden.", "RESULT: NOT passed.") };
        let text = tf!("Remotes! Commander {} (Stand {}) – Tresorprüfung\n\n{}\n\n{verdict}", "Remotes! Commander {} (build {}) – vault check\n\n{}\n\n{verdict}", env!("CARGO_PKG_VERSION"), env!("RC_COMMIT"), lines.join("\n"));
        if let Some(out) = args.get(i + 1).filter(|a| !a.starts_with("--")) {
            let _ = std::fs::write(out, &text);
        }
        startlog::tell(&text);
        std::process::exit(if good { 0 } else { 1 });
    }
    // `--inventory` says what the data folder holds (numbers and names only) and leaves:
    // nothing is changed or synchronised.
    if args.iter().any(|a| a == "--inventory") {
        let dir = model::data_dir();
        println!("Datenordner: {}", dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default());
        if !cli_unlock() {
            std::process::exit(2);
        }
        match model::Vault::load() {
            Some(v) => {
                println!("Hosts: {}", v.hosts.len());
                for p in model::Protocol::ALL {
                    println!("  {}: {}", p.short(), v.hosts.iter().filter(|h| h.has(p)).count());
                }
                println!("Gruppen: {}", v.groups().join(", "));
                println!("Eigene Snippets: {}", v.snippets.len());
                println!("Portweiterleitungen: {}", v.forwards.len());
                println!("Verlaufseinträge: {}", v.history.len());
            }
            None => println!("Kein lesbarer Tresor (vault.json) im Datenordner."),
        }
        let keys = model::ssh_dir()
            .and_then(|d| std::fs::read_dir(d).ok())
            .map(|rd| rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "pub")).count())
            .unwrap_or(0);
        println!("SSH-Schlüssel in .ssh (öffentliche Teile): {keys}");
        if let Some(d) = dir {
            for f in ["sync.json", "sync_base.json", "security.json"] {
                println!("{f}: {}", if d.join(f).exists() { "vorhanden" } else { t!("fehlt", "missing") });
            }
        }
        return Ok(());
    }
    // `--pruefe-alle` and `--hostliste` work on the hosts of the vault without the window.
    // Nothing is changed or synchronised. With `--demo`: the preview's hosts.
    let cli_hosts = || -> Vec<model::Host> {
        if args.iter().any(|a| a == "--demo") {
            return model::Vault::demo().hosts;
        }
        if !cli_unlock() {
            std::process::exit(2);
        }
        match model::Vault::load() {
            Some(v) => v.hosts,
            None => {
                println!("Kein lesbarer Tresor (vault.json) im Datenordner.");
                std::process::exit(2);
            }
        }
    };
    // `--pruefe-alle` checks every host as "Alle prüfen" does: one line per host, and the
    // report's lines where something is not in order. Ends with 1 when a host is not in
    // order. (With `--demo` the answers are made up.)
    if args.iter().any(|a| a == "--pruefe-alle") {
        let demo = args.iter().any(|a| a == "--demo");
        std::process::exit(if check::print_all(cli_hosts(), demo) { 0 } else { 1 });
    }
    // `--hostplan <datei> [--anwenden]` tidies the host list by a written plan (delete
    // what is there twice, correct, add – src/hostplan.rs). Without `--anwenden` it only
    // says what it would do; with it the files as they were are copied aside first.
    // `--fassung`: version and the commit it is built from.
    if args.iter().any(|a| a == "--fassung" || a == "--version") {
        println!("Remotes! Commander {} (Stand {}, {})", env!("CARGO_PKG_VERSION"), env!("RC_COMMIT"), updates::platform());
        return Ok(());
    }
    // `--update-probe [fassung]` asks the Update-Zentrale as that version (else this one)
    // would, loads the package and checks signature and checksum – puts nothing in place.
    if let Some(i) = args.iter().position(|a| a == "--update-probe") {
        let current = args.get(i + 1).filter(|a| !a.starts_with("--")).cloned().unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
        std::process::exit(updates::probe(&current));
    }
    // `--mac-tausch-test <paket.dmg> <ziel.app>`: the Mac update's swap against a copy –
    // the app in the package takes the place of <ziel.app> once this process has ended;
    // nothing is started.
    if let Some(i) = args.iter().position(|a| a == "--mac-tausch-test") {
        let (Some(dmg), Some(target)) = (args.get(i + 1), args.get(i + 2)) else {
            eprintln!("--mac-tausch-test <paket.dmg> <ziel.app>");
            std::process::exit(2);
        };
        let target = std::path::Path::new(target);
        match updates::mac_prepare(std::path::Path::new(dmg), target, None).and_then(|staged| updates::mac_swap_after_exit(target, &staged, std::process::id(), false)) {
            Ok(()) => {
                println!("vorbereitet, der Helfer tauscht nach dem Ende dieses Prozesses");
                std::process::exit(0);
            }
            Err(e) => {
                println!("FEHLER {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(file) = args.iter().position(|a| a == "--hostplan").and_then(|i| args.get(i + 1)) {
        let demo = args.iter().any(|a| a == "--demo");
        let vault = if demo {
            model::Vault::demo()
        } else {
            // Unlocks the vault as for the other commands; the hosts themselves are read below.
            let _ = cli_hosts();
            match model::Vault::load() {
                Some(v) => v,
                None => {
                    println!("Kein lesbarer Tresor (vault.json) im Datenordner.");
                    std::process::exit(2);
                }
            }
        };
        std::process::exit(hostplan::run(file, vault, args.iter().any(|a| a == "--anwenden"), demo));
    }
    // `--hostliste [datei]` writes the hosts as a table – names, addresses, users, key
    // names, kinds of connection, nothing secret – to compare them with what really
    // exists. Onto the screen, or into the file.
    if let Some(i) = args.iter().position(|a| a == "--hostliste") {
        let hosts = cli_hosts();
        let table = format!("{}{}", model::host_table(&hosts), model::duplicates_text(&hosts, &|a| reach::real_address(a)));
        match args.get(i + 1).filter(|a| !a.starts_with("--")) {
            Some(file) => match std::fs::write(file, &table) {
                Ok(()) => println!("Hostliste geschrieben: {file}"),
                Err(e) => {
                    println!("Die Hostliste ließ sich nicht schreiben: {e}");
                    std::process::exit(2);
                }
            },
            None => print!("{table}"),
        }
        return Ok(());
    }
    if args.iter().any(|a| a == "--hello-check") {
        println!("{}", lock::describe_availability());
        return Ok(());
    }
    // `--write-icon <file.png>` saves the app icon (used to build the Mac app).
    if let Some(p) = args.iter().position(|a| a == "--write-icon").and_then(|i| args.get(i + 1)) {
        let px = icon::pixels(1024);
        if let Err(e) = image::save_buffer(p, &px, 1024, 1024, image::ExtendedColorType::Rgba8) {
            eprintln!("could not save icon: {e}");
        }
        return Ok(());
    }

    // One app per data folder: a second start brings the first one to the front.
    let busy = !demo
        && match single::enter(std::time::Duration::from_secs(4)) {
            single::Entry::Mine => false,
            single::Entry::Handed => return Ok(()),
            single::Entry::Busy => true,
        };
    startlog::init(demo);
    // Windows draws with OpenGL: it leaves the program windows set into tabs (Remote
    // Desktop, RustDesk) alone, where the Direct3D path painted over them. A PC without
    // OpenGL 2.0 (a virtual machine with a display-only driver) can't do that; there the
    // app falls back to Direct3D, which also runs without a graphics card, and says so.
    #[cfg(windows)]
    {
        use std::sync::atomic::Ordering::Relaxed;
        // `RC_RENDERER=d3d` takes the fallback at once (to try it on any PC).
        if !std::env::var("RC_RENDERER").is_ok_and(|v| v == "d3d") {
            match run_window(demo, busy, shot_path.clone(), Some(eframe::Renderer::Glow)) {
                // Failed before the app existed: nothing is lost by trying again.
                Err(e) if !APP_CREATED.load(Relaxed) => startlog::note(&tf!("OpenGL nicht nutzbar ({e}) – weiter mit Direct3D", "OpenGL is not usable ({e}) – continuing with Direct3D")),
                other => return said(other, shot_path.is_some()),
            }
        }
        NO_OPENGL.store(true, Relaxed);
        said(run_window(demo, busy, shot_path.clone(), Some(eframe::Renderer::Wgpu)), shot_path.is_some())
    }
    #[cfg(not(windows))]
    {
        let preview = shot_path.is_some();
        said(run_window(demo, busy, shot_path, None), preview)
    }
}

/// Set once the window's drawing surface exists and the app is being made.
static APP_CREATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// This PC has no usable OpenGL: the app draws with Direct3D (said once in the window).
static NO_OPENGL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A start that failed is written down and, outside previews, said in a box – the
/// Windows build has no console to say it in.
fn said(result: eframe::Result, preview: bool) -> eframe::Result {
    if let Err(e) = &result {
        let text = tf!("Remotes! Commander konnte nicht starten:\n{e}", "Remotes! Commander could not start:\n{e}");
        startlog::note(&text);
        if !preview {
            startlog::show(&text);
        }
    }
    result
}

/// Opens the window and runs the app until it is closed. `renderer`: what to draw with
/// (`None`: eframe's choice). `busy`: another copy has the data folder (single.rs).
fn run_window(demo: bool, busy: bool, shot_path: Option<PathBuf>, renderer: Option<eframe::Renderer>) -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Remotes! Commander")
        .with_inner_size(shot_size())
        .with_min_inner_size([820.0, 520.0])
        // The person wants it to open filling the screen.
        .with_maximized(shot_path.is_none())
        .with_icon(egui::IconData { rgba: icon::pixels(64), width: 64, height: 64 });
    if shot_path.is_some() {
        // A check must never take focus from the person: open without activating,
        // and on Windows behind other windows (it still draws there).
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    if let Some(r) = renderer {
        options.renderer = r;
    }
    #[cfg(target_os = "macos")]
    if shot_path.is_some() {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_activate_ignoring_other_apps(false);
        }));
    }
    eframe::run_native(
        "Remotes Commander",
        options,
        Box::new(move |cc| {
            APP_CREATED.store(true, std::sync::atomic::Ordering::Relaxed);
            let shot_for_start = shot_path.clone();
            let make = move |ctx: &egui::Context| {
                let mut app = app::App::new(ctx, demo);
                if NO_OPENGL.load(std::sync::atomic::Ordering::Relaxed) {
                    let until = ctx.input(|i| i.time) + 20.0;
                    app.toast = Some((t!("Dieser PC hat kein OpenGL 2.0 – die App zeichnet mit Direct3D. Eingebettete Fenster (Remotedesktop, RustDesk) können überdeckt sein.", "This PC has no OpenGL 2.0 – the app renders with Direct3D. Embedded windows (Remote Desktop, RustDesk) may be covered.").into(), until));
                }
                // `--local` starts with a local terminal tab open.
                if std::env::args().any(|a| a == "--local") {
                    app.local_terminal(ctx);
                }
                // `--view <section>` starts on another section, e.g. `--view snippets`.
                let args: Vec<String> = std::env::args().collect();
                // `--dark` starts with the earlier dark colours (for previews).
                if args.iter().any(|a| a == "--dark") {
                    app.vault.ui_scheme = "dunkel".into();
                    app.apply_settings(ctx);
                }
                if args.iter().any(|a| a == "--light") {
                    app.vault.ui_scheme = "hell".into();
                    app.apply_settings(ctx);
                }
                if let Some(v) = args.iter().position(|a| a == "--view").and_then(|i| args.get(i + 1)) {
                    app.show_view(v);
                }
                Runner {
                    app,
                    shot_path,
                    frames: 0,
                    requested: false,
                    image: Arc::new(Mutex::new(None)),
                    web_test: std::env::args().position(|a| a == "--web-test").and_then(|i| std::env::args().nth(i + 1)),
                }
            };
            let since = std::time::Instant::now();
            let starter = |waiting, make, runner, shot| Starter { waiting, busy: false, master: None, hello: None, since, make, runner, shot, image: Arc::new(Mutex::new(None)), requested: false };
            // `--master-vorschau --screenshot <file.png>`: the master password form as it
            // looks the first time (nothing is read or written).
            if std::env::args().any(|a| a == "--master-vorschau") {
                let mut s = starter(None, Some(Box::new(make)), None, shot_for_start.clone());
                s.master = Some(MasterForm::new(false));
                theme::apply(&cc.egui_ctx);
                return Ok(Box::new(s));
            }
            // `--hello-vorschau [neu] --screenshot <file.png>`: the screen that waits for
            // Windows Hello, as it looks at a start (`neu`: before the first binding).
            // Nothing is read, written or asked.
            if let Some(i) = std::env::args().position(|a| a == "--hello-vorschau") {
                let mut s = starter(None, Some(Box::new(make)), None, shot_for_start.clone());
                let mut form = HelloForm::new(std::env::args().nth(i + 1).as_deref() != Some("neu"));
                form.asked = true;
                s.hello = Some(form);
                theme::apply(&cc.egui_ctx);
                return Ok(Box::new(s));
            }
            // `--zweiter-start-vorschau --screenshot <file.png>`: what a second start shows
            // when the first copy does not answer. Nothing is read or written.
            let busy_preview = std::env::args().any(|a| a == "--zweiter-start-vorschau");
            if busy || busy_preview {
                let mut s = starter(None, Some(Box::new(make)), None, shot_for_start.clone().filter(|_| busy_preview));
                s.busy = true;
                theme::apply(&cc.egui_ctx);
                return Ok(Box::new(s));
            }
            if !demo {
                single::listen(cc.egui_ctx.clone());
            }
            // `--start-test <seconds>`: a keychain that takes this long to answer (nothing
            // is read) – shows the waiting window and the change to the app in the preview.
            let slow = std::env::args().position(|a| a == "--start-test").and_then(|i| std::env::args().nth(i + 1)).and_then(|s| s.parse::<u64>().ok());
            // The preview reads nothing: it is there at once.
            if demo && slow.is_none() {
                return Ok(Box::new(starter(None, None, Some(make(&cc.egui_ctx)), None)));
            }
            theme::apply(&cc.egui_ctx);
            let rx = ask_keychain(slow);
            // Normally the answer is there in a moment: then the app starts as before.
            // This is the only wait on the window's thread, and it ends by itself.
            match rx.recv_timeout(std::time::Duration::from_millis(150)) {
                Ok(StartState::Ready) => return Ok(Box::new(starter(None, None, Some(make(&cc.egui_ctx)), None))),
                Ok(StartState::NeedsMaster { exists }) => {
                    let mut s = starter(None, Some(Box::new(make)), None, None);
                    s.master = Some(MasterForm::new(exists));
                    return Ok(Box::new(s));
                }
                Ok(StartState::NeedsHello { exists }) => {
                    let mut s = starter(None, Some(Box::new(make)), None, None);
                    s.hello = Some(HelloForm::new(exists));
                    return Ok(Box::new(s));
                }
                Err(_) => {}
            }
            let shot = slow.filter(|s| *s > 5).and(shot_for_start);
            Ok(Box::new(starter(Some(rx), Some(Box::new(make)), None, shot)))
        }),
    )
}

/// The window's first size; `RC_SHOT_SIZE=1600x1000` makes it larger for screenshots.
fn shot_size() -> [f32; 2] {
    std::env::var("RC_SHOT_SIZE")
        .ok()
        .and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some([w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?])
        })
        .filter(|[w, h]| *w >= 820.0 && *h >= 520.0)
        .unwrap_or([1280.0, 800.0])
}

/// Frames to draw before the screenshot; `SSHC_SHOT_FRAMES` overrides the default 120.
fn shot_frames() -> u32 {
    std::env::var("SSHC_SHOT_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(120)
}
