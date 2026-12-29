//! Vaultwarden in the window: the dialog that opens it when a connection needs a password
//! from it, its settings, and the entry's field in the host editor. The protocol is in
//! vaultwarden.rs.

use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};

use crate::app::App;
use crate::kit::{self, State};
use crate::model::{Host, Protocol};
use crate::theme;
use crate::vaultwarden::{self as vw, Account, Refused, SignIn};
use crate::widgets::{accent_btn, field};

const FILE: &str = "vaultwarden.json";
const STORE: &str = "Remotes Commander Vaultwarden";
/// Not oftener than this are the entries fetched anew because one was not found.
const AGAIN: Duration = Duration::from_secs(60);

/// What goes on once the vault is open – or without it, if the person says so.
type Then = Box<dyn FnOnce(&mut App, &egui::Context)>;

enum Answer {
    Opened(vw::Opened, Option<String>),
    Refused(Refused),
    Read(Result<(), String>),
}

/// The dialog.
#[derive(Default)]
struct Ask {
    /// "Büro-PC": for which connection; empty from the settings.
    what: String,
    password: String,
    code: String,
    wants_code: bool,
    keep: bool,
    error: Option<String>,
    /// Signing in with the kept password: only a line, no fields.
    quiet: bool,
}

#[derive(Default)]
pub struct Tresor {
    account: Option<Account>,
    ask: Option<Ask>,
    job: Option<Receiver<Answer>>,
    then: Vec<Then>,
    /// The person chose "Ohne Vaultwarden": what runs now is not held up again.
    pass: bool,
    read_at: Option<Instant>,
    note: Option<(String, bool)>,
}

impl Tresor {
    fn account(&mut self, demo: bool) -> &mut Account {
        self.account.get_or_insert_with(|| {
            if demo {
                return Account { server: "https://vault.example.org".into(), email: "admin@example.org".into(), device: String::new(), kept: false };
            }
            load()
        })
    }

    /// The app is locked: nothing of the vault stays, and nothing waits for it.
    pub fn lock(&mut self) {
        vw::close();
        self.ask = None;
        self.job = None;
        self.then.clear();
        self.note = None;
        // Read anew once the files can be read again.
        self.account = None;
    }
}

// What stays on this device. The tests leave the real one alone.

fn load() -> Account {
    if cfg!(test) { Account::default() } else { crate::sync::load_json(FILE).unwrap_or_default() }
}

fn save(a: &Account) {
    if !cfg!(test) {
        crate::sync::save_json(FILE, a);
    }
}

fn secret(name: &str) -> Option<String> {
    if cfg!(test) { None } else { crate::secrets::get(STORE, name) }
}

fn keep(name: &str, value: &str) -> bool {
    !cfg!(test) && crate::secrets::set(STORE, name, value)
}

fn forget(name: &str) {
    if !cfg!(test) {
        crate::secrets::delete(STORE, name);
    }
}

/// Is a password from the vault needed to open `p` to this host?
fn needed_for(h: &Host, p: Protocol) -> bool {
    let mut only = h.clone();
    only.ssh = h.ssh && p == Protocol::Ssh;
    only.vnc = h.vnc && p == Protocol::Vnc;
    only.rdp = h.rdp && p == Protocol::Rdp;
    only.powershell = h.powershell && p == Protocol::PowerShell;
    vw::needed(&only)
}

impl App {
    /// The host as it is to be connected to: with the password of its Vaultwarden entry,
    /// where it has none of its own and the vault is open.
    pub(crate) fn host_to_open(&self, id: u64) -> Option<Host> {
        self.vault.host(id).map(vw::filled)
    }

    /// Runs `then` once the passwords of these hosts can be had: at once if none is needed
    /// or the vault is open, otherwise after the person has opened it.
    pub(crate) fn with_passwords(&mut self, ctx: &egui::Context, hosts: &[(u64, Protocol)], then: impl FnOnce(&mut App, &egui::Context) + 'static) {
        let needs: Vec<Host> = hosts.iter().filter_map(|(id, p)| self.vault.host(*id).filter(|h| needed_for(h, *p))).cloned().collect();
        if needs.is_empty() || self.demo || self.tresor.pass {
            return then(self, ctx);
        }
        if vw::is_open() {
            // Perhaps the entry was only just made or renamed: look once more.
            let trouble = needs.iter().find_map(vw::trouble);
            let lately = self.tresor.read_at.is_some_and(|t| t.elapsed() < AGAIN);
            if trouble.is_some() && !lately && self.tresor.job.is_none() {
                self.tresor.then.push(Box::new(then));
                return self.tresor_read(ctx);
            }
            if let Some(why) = trouble {
                self.toast(ctx, why);
            }
            return then(self, ctx);
        }
        if !self.tresor.account(false).set_up() {
            self.toast(ctx, t!("Vaultwarden ist auf diesem Gerät nicht eingerichtet (Einstellungen › Vaultwarden)", "Vaultwarden is not set up on this device (Settings › Vaultwarden)"));
            return then(self, ctx);
        }
        let mut names: Vec<&str> = needs.iter().map(|h| h.display_name()).collect();
        names.dedup();
        let what = match names.as_slice() {
            [a] => a.to_string(),
            [a, rest @ ..] => tf!("{a} und {} weitere", "{a} and {} more", rest.len()),
            [] => String::new(),
        };
        self.tresor.then.push(Box::new(then));
        self.tresor_ask(ctx, what);
    }

    /// Opens the dialog; with a kept password it signs in by itself.
    fn tresor_ask(&mut self, ctx: &egui::Context, what: String) {
        if self.tresor.ask.is_some() {
            return;
        }
        let kept = self.tresor.account(self.demo).kept;
        let mut ask = Ask { what, keep: kept, ..Default::default() };
        if let Some(p) = kept.then(|| secret("kennwort")).flatten() {
            ask.password = p;
            ask.quiet = true;
        }
        let quiet = ask.quiet;
        self.tresor.ask = Some(ask);
        if quiet {
            self.tresor_sign_in(ctx);
        }
    }

    fn tresor_sign_in(&mut self, ctx: &egui::Context) {
        let account = self.tresor.account(self.demo);
        if account.device.is_empty() {
            let mut b = [0u8; 16];
            let _ = getrandom::fill(&mut b);
            let h: String = b.iter().map(|b| format!("{b:02x}")).collect();
            account.device = format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]);
            save(account);
        }
        let account = account.clone();
        let Some(a) = &mut self.tresor.ask else { return };
        a.error = None;
        let code = Some(a.code.trim().to_string()).filter(|c| a.wants_code && !c.is_empty());
        let s = SignIn { account, password: a.password.clone(), code, trusted: secret("geraet") };
        let (tx, rx) = channel();
        self.tresor.job = Some(rx);
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(match vw::sign_in(&s) {
                Ok((o, trusted)) => Answer::Opened(o, trusted),
                Err(e) => Answer::Refused(e),
            });
            c.request_repaint();
        });
    }

    fn tresor_read(&mut self, ctx: &egui::Context) {
        self.tresor.read_at = Some(Instant::now());
        let (tx, rx) = channel();
        self.tresor.job = Some(rx);
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Answer::Read(vw::read_again()));
            c.request_repaint();
        });
    }

    fn tresor_go_on(&mut self, ctx: &egui::Context, pass: bool) {
        self.tresor.pass = pass;
        for then in std::mem::take(&mut self.tresor.then) {
            then(self, ctx);
        }
        self.tresor.pass = false;
    }

    fn tresor_poll(&mut self, ctx: &egui::Context) {
        let Some(answer) = self.tresor.job.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.tresor.job = None;
        match answer {
            Answer::Opened(o, trusted) => {
                let Some(ask) = self.tresor.ask.take() else { return }; // cancelled meanwhile
                vw::set_open(o);
                self.tresor.read_at = Some(Instant::now());
                self.tresor.note = None;
                if let Some(t) = trusted {
                    keep("geraet", &t);
                }
                let kept = ask.keep && keep("kennwort", &ask.password);
                if !ask.keep && self.tresor.account(false).kept {
                    forget("kennwort");
                }
                if self.tresor.account(false).kept != kept {
                    let a = self.tresor.account(false);
                    a.kept = kept;
                    save(a);
                }
                self.tresor_go_on(ctx, false);
            }
            Answer::Refused(why) => {
                let Some(a) = &mut self.tresor.ask else { return };
                a.quiet = false;
                match why {
                    Refused::Code(wrong) => {
                        a.wants_code = true;
                        a.code.clear();
                        a.error = wrong.then(|| t!("Der Code stimmt nicht oder ist abgelaufen", "The code is wrong or has expired").to_string());
                    }
                    Refused::Failed(e) => a.error = Some(e),
                }
            }
            Answer::Read(r) => {
                self.tresor.note = r.err().map(|e| (e, true));
                self.tresor_go_on(ctx, false);
            }
        }
    }

    /// The dialog "Vaultwarden entsperren".
    pub(crate) fn tresor_ui(&mut self, ctx: &egui::Context) {
        self.tresor_poll(ctx);
        let busy = self.tresor.job.is_some();
        let account = self.tresor.account(self.demo).clone();
        let Some(a) = &mut self.tresor.ask else { return };
        let (mut go, mut without, mut cancel) = (false, false, false);
        kit::modal(ctx, "tresor", |ui| {
            ui.set_width(490.0);
            ui.heading(t!("Vaultwarden entsperren", "Unlock Vaultwarden"));
            let why = if a.what.is_empty() { String::new() } else { tf!("Das Kennwort für {} kommt aus Vaultwarden.", "The password for {} comes from Vaultwarden.", a.what) };
            if !why.is_empty() {
                ui.label(why);
            }
            ui.label(RichText::new(format!("{} · {}", account.email.trim(), account.server.trim().trim_start_matches("https://"))).small().color(theme::TEXT_DIM()));
            ui.add_space(8.0);
            if !a.quiet {
                ui.add_enabled_ui(!busy, |ui| {
                    field(ui, t!("Master-Kennwort", "Master password"), "");
                    let pw = ui.add(egui::TextEdit::singleline(&mut a.password).password(true).desired_width(f32::INFINITY));
                    let mut last = pw.clone();
                    if a.wants_code {
                        field(ui, t!("Code der Authenticator-App", "Authenticator app code"), t!("sechs Ziffern; dieses Gerät braucht danach keinen mehr", "six digits; this device needs no further one afterwards"));
                        last = ui.add(egui::TextEdit::singleline(&mut a.code).font(egui::TextStyle::Monospace).desired_width(140.0));
                        if a.code.is_empty() && ui.memory(|m| m.focused().is_none()) {
                            last.request_focus();
                        }
                    } else if a.password.is_empty() && ui.memory(|m| m.focused().is_none()) {
                        pw.request_focus();
                    }
                    go |= last.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.add_space(6.0);
                    kit::check(ui, &mut a.keep, t!("Auf diesem Gerät merken", "Remember on this device"));
                    ui.label(RichText::new(t!("Sonst wird nach jedem Start der App einmal gefragt.", "Otherwise you are asked once after each start of the app.")).small().color(theme::TEXT_DIM()));
                });
            }
            if let Some(e) = &a.error {
                ui.add_space(4.0);
                kit::state_line(ui, State::Broken, e);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let ready = !busy && !a.password.is_empty() && (!a.wants_code || !a.code.trim().is_empty());
                if !a.quiet {
                    go = ui.add_enabled(ready, accent_btn(t!("Entsperren", "Unlock"))).clicked() || (go && ready);
                }
                if busy {
                    ui.spinner();
                }
                if !a.what.is_empty() {
                    without = ui.button(t!("Ohne Vaultwarden verbinden", "Connect without Vaultwarden")).clicked();
                }
                cancel = ui.button(t!("Abbrechen", "Cancel")).clicked();
            });
        });
        if go && !self.demo {
            self.tresor_sign_in(ctx);
        } else if without || cancel || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.tresor.ask = None;
            self.tresor.job = None;
            if without {
                self.tresor_go_on(ctx, true);
            } else {
                self.tresor.then.clear();
            }
        }
    }

    /// The group "Vaultwarden" in the settings.
    pub(crate) fn tresor_settings(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let demo = self.demo;
        let a = self.tresor.account(demo);
        let before = (a.server.clone(), a.email.clone());
        show_here(ui);
        ui.label(RichText::new(t!("Ein Host nennt nur den Eintrag; das Kennwort holt die App beim Verbinden. Gilt für dieses Gerät.", "A host names only the entry; the app fetches the password when connecting. Applies to this device.")).small().color(theme::TEXT_DIM()));
        field(ui, "Server", "");
        ui.add(egui::TextEdit::singleline(&mut a.server).hint_text("https://vault.example.org").desired_width(360.0));
        field(ui, t!("E-Mail-Adresse des Kontos", "Email address of the account"), "");
        ui.add(egui::TextEdit::singleline(&mut a.email).desired_width(360.0));
        if before != (a.server.clone(), a.email.clone()) && !demo {
            // Another account: what was kept belongs to the old one.
            vw::close();
            if a.kept {
                a.kept = false;
                forget("kennwort");
            }
            forget("geraet");
            save(a);
        }
        let (ready, kept) = (a.set_up(), a.kept);
        let wrong = if a.server.trim().is_empty() { None } else { vw::base_url(&a.server).err() };
        ui.add_space(8.0);
        let busy = self.tresor.job.is_some();
        let (mut open, mut read, mut close, mut drop_it) = (false, false, false, false);
        if let Some(e) = &wrong {
            kit::state_line(ui, State::Broken, e);
        } else if vw::is_open() {
            kit::state_line(ui, State::Good, &tf!("Offen · {} Einträge", "Open · {} entries", vw::names().len()));
        } else {
            kit::state_line(ui, State::Unknown, if ready { t!("Gesperrt", "Locked") } else { t!("Nicht eingerichtet", "Not set up") });
        }
        if let Some((n, bad)) = &self.tresor.note {
            kit::state_line(ui, if *bad { State::Broken } else { State::Good }, n);
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if vw::is_open() {
                read = ui.add_enabled(!busy, egui::Button::new(t!("Einträge neu laden", "Reload entries"))).clicked();
                close = ui.button(t!("Sperren", "Lock")).clicked();
            } else {
                open = ui.add_enabled(ready && wrong.is_none() && !busy, egui::Button::new(t!("Entsperren …", "Unlock …"))).clicked();
            }
            if kept {
                drop_it = ui.button(t!("Gemerktes Kennwort vergessen", "Forget remembered password")).clicked();
            }
            if busy {
                ui.spinner();
            }
        });
        if open {
            self.tresor_ask(&ctx, String::new());
        }
        if read && !demo {
            self.tresor_read(&ctx);
        }
        if close {
            vw::close();
        }
        if drop_it && !demo {
            forget("kennwort");
            let a = self.tresor.account(false);
            a.kept = false;
            save(a);
        }
    }

    /// For the pictures: the dialog, or an open vault with made-up entries.
    pub(crate) fn tresor_demo(&mut self, dialog: bool) {
        if dialog {
            self.tresor.ask = Some(Ask { what: t!("Büro-PC", "Office PC").into(), ..Default::default() });
        } else {
            vw::set_open(vw::Opened::demo());
        }
    }

    /// Wished for in the host editor ("Entsperren …" beside the entry).
    pub(crate) fn tresor_wished(&mut self, ctx: &egui::Context) {
        if ctx.data_mut(|d| d.remove_temp::<bool>(wish_id())).is_some() {
            if self.tresor.account(self.demo).set_up() {
                self.tresor_ask(ctx, String::new());
            } else {
                self.toast(ctx, t!("Zuerst Server und E-Mail-Adresse eintragen (Einstellungen › Vaultwarden)", "First enter server and email address (Settings › Vaultwarden)"));
            }
        }
    }
}

fn wish_id() -> egui::Id {
    egui::Id::unique("tresor-wunsch")
}

/// For the pictures: brings this place into sight.
fn show_here(ui: &egui::Ui) {
    if std::env::var_os("RC_SHOT_TRESOR").is_some() {
        ui.scroll_to_cursor(Some(egui::Align::Center));
    }
}

/// The entry's field in the host editor, with a choice from the open vault.
pub fn entry_field(ui: &mut egui::Ui, h: &mut Host) {
    show_here(ui);
    field(
        ui,
        t!("Kennwort aus Vaultwarden", "Password from Vaultwarden"),
        t!("Name des Eintrags. Gilt für SSH, Remotedesktop, PowerShell und VNC, wo hier kein Kennwort steht", "Name of the entry. Applies to SSH, Remote Desktop, PowerShell and VNC where no password is entered here"),
    );
    let names = vw::names();
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut h.vault_item).hint_text(t!("leer = nicht benutzen", "empty = do not use")).desired_width(ui.available_width() - 130.0));
        if names.is_empty() {
            if ui.button(t!("Entsperren …", "Unlock …")).clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(wish_id(), true));
            }
            return;
        }
        // Typing narrows the list; an entry chosen already shows all again.
        let typed = h.vault_item.trim().to_lowercase();
        let whole = typed.is_empty() || names.iter().any(|(n, _)| n.trim().to_lowercase() == typed);
        egui::ComboBox::from_id_salt("tresor-wahl").selected_text(t!("Wählen", "Choose")).width(110.0).height(320.0).show_ui(ui, |ui| {
            ui.set_min_width(300.0);
            for (n, user) in names.iter().filter(|(n, _)| whole || n.to_lowercase().contains(&typed)) {
                let text = if user.is_empty() { n.clone() } else { format!("{n}  ·  {user}") };
                if ui.selectable_label(n.trim().to_lowercase() == typed, text).clicked() {
                    h.vault_item = n.clone();
                }
            }
        });
    });
    if !names.is_empty() && !h.vault_item.trim().is_empty() {
        let mut only = h.clone();
        (only.ssh, only.identity_file, only.password) = (true, String::new(), String::new());
        match vw::trouble(&only) {
            Some(why) => ui.label(RichText::new(why).small().color(theme::WARN())),
            None => ui.label(RichText::new(t!("Eintrag gefunden, Kennwort vorhanden.", "Entry found, password present.")).small().color(theme::ONLINE())),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn wait(app: &mut App, ctx: &egui::Context) {
        for _ in 0..200 {
            app.tresor_poll(ctx);
            if app.tresor.job.is_none() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("keine Antwort");
    }

    /// The whole way in the app: a connection waits for the dialog, gets the password once
    /// the vault is open, and nothing of it is written into the host.
    #[test]
    fn a_connection_waits_for_the_vault_and_gets_its_password() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, true);
        let id = app.vault.hosts[0].id;
        {
            let h = app.vault.hosts.iter_mut().find(|h| h.id == id).unwrap();
            (h.rdp, h.vault_item) = (true, "büro-pc".into());
            (h.windows_password, h.password) = (String::new(), String::new());
        }
        app.demo = false;
        app.tresor.account = Some(Account { server: vw::tests::server("richtig", vw::Kdf::Pbkdf2 { rounds: 100_000 }, 0), email: "a@example.org".into(), device: "d".into(), kept: false });
        let seen: Rc<RefCell<Vec<String>>> = Default::default();
        let open = |app: &mut App| {
            let s = seen.clone();
            app.with_passwords(&ctx, &[(id, Protocol::Rdp)], move |app, _| s.borrow_mut().push(app.host_to_open(id).unwrap().windows_password));
        };
        open(&mut app);
        assert!(seen.borrow().is_empty() && app.tresor.ask.is_some());
        app.tresor.ask.as_mut().unwrap().password = "falsch".into();
        app.tresor_sign_in(&ctx);
        wait(&mut app, &ctx);
        assert!(app.tresor.ask.as_ref().unwrap().error.is_some() && seen.borrow().is_empty());
        app.tresor.ask.as_mut().unwrap().password = "richtig".into();
        app.tresor_sign_in(&ctx);
        wait(&mut app, &ctx);
        assert!(app.tresor.ask.as_ref().unwrap().wants_code);
        app.tresor.ask.as_mut().unwrap().code = "123456".into();
        app.tresor_sign_in(&ctx);
        wait(&mut app, &ctx);
        assert_eq!((seen.borrow().as_slice(), app.tresor.ask.is_none()), (&["eigen".to_string()][..], true));
        assert_eq!(app.vault.host(id).unwrap().windows_password, "");
        // Open: no question any more. Another way that needs nothing goes at once, too.
        open(&mut app);
        assert_eq!(seen.borrow().len(), 2);
        // Locked: asked again; "Ohne Vaultwarden" goes on without the password.
        app.tresor.lock();
        app.tresor.account = Some(Account { server: "https://vault.example.org".into(), email: "a@example.org".into(), device: "d".into(), kept: false });
        open(&mut app);
        assert_eq!(seen.borrow().len(), 2);
        app.tresor.ask = None;
        app.tresor_go_on(&ctx, true);
        assert_eq!(seen.borrow().last().unwrap(), "");
    }
}
