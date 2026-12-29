//! Windows Hello lock: SSH Commander asks for the face, fingerprint or PIN
//! at start, after a while without use, on "Sperren" and before a backup with
//! private keys is written. The setting belongs to this device only
//! (security.json next to vault.json), it is not synced.
//!
//! On Windows the lock is more than this screen: the key of the app's files is
//! released by Windows Hello and by nothing else (protect.rs, hello mode). Locking
//! gives the key back – from then on neither the files nor the sync's secrets can be
//! opened, whatever this screen does – and unlocking is Windows signing with the Hello
//! key. There the lock cannot be switched off, and a PC without Windows Hello stays
//! locked. The start asks before the app reads anything (main.rs).

use eframe::egui::{self, Align2, FontId, RichText, Sense, Vec2};
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{Receiver, channel};

use crate::app::App;
use crate::model::Vault;
use crate::theme;
use crate::widgets::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Security {
    /// Protect the app with Windows Hello.
    pub hello: bool,
    /// Lock after this many minutes without input; 0 = never.
    pub idle_minutes: u32,
    /// Ask again before a backup is exported.
    pub confirm_export: bool,
}

impl Default for Security {
    fn default() -> Self {
        Security { hello: true, idle_minutes: 15, confirm_export: true }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Availability {
    Checking,
    Ready,
    /// Windows Hello exists but isn't set up, or is switched off.
    Missing(String),
}

/// What to do once the person is confirmed.
#[derive(Clone, Copy, PartialEq)]
pub enum After {
    Unlock,
    Export,
}

pub struct Lock {
    pub security: Security,
    pub availability: Availability,
    pub locked: bool,
    /// The files are bound to Windows Hello (hello mode): the lock is always on, and
    /// locking closes the files, not just the window.
    bound: bool,
    /// The app was built while the files were still closed: what it holds is not the
    /// data on disk, and is read anew after the first confirmation.
    reload: bool,
    pub hwnd: isize,
    last_activity: f64,
    started: bool,
    asked_at_start: bool,
    check: Option<Receiver<Availability>>,
    pending: Option<(After, Receiver<Result<bool, String>>)>,
    pub message: Option<String>,
    /// Remote Desktop: the master password typed on the lock screen.
    password: String,
    /// Settings: a (new) master password for Remote Desktop, typed twice; what came of it.
    new_password: (String, String),
    password_note: Option<String>,
    /// Remote Desktop: the backup waits for the master password on the lock screen.
    export_after: bool,
}

fn security_path() -> Option<std::path::PathBuf> {
    Vault::path().map(|p| p.with_file_name("security.json"))
}

impl Lock {
    pub fn new(demo: bool) -> Lock {
        let security: Security = if demo {
            Security { hello: false, ..Security::default() }
        } else {
            security_path()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default()
        };
        let bound = !demo && crate::protect::hello_mode();
        // Bound: the start has asked already (main.rs) – locked only if it did not.
        let locked = if bound { crate::protect::locked() } else { security.hello && !demo };
        let check = (!demo).then(|| {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(availability());
            });
            rx
        });
        Lock {
            security,
            availability: if demo { Availability::Missing(t!("Vorschau", "Demo mode").into()) } else { Availability::Checking },
            locked,
            bound,
            reload: bound && locked,
            hwnd: 0,
            last_activity: 0.0,
            started: false,
            asked_at_start: false,
            check,
            pending: None,
            message: None,
            password: String::new(),
            new_password: (String::new(), String::new()),
            password_note: None,
            export_after: false,
        }
    }

    pub fn preview_locked(&mut self) {
        self.availability = Availability::Ready;
        self.security.hello = true;
        self.locked = true;
        self.asked_at_start = true;
        self.check = None;
    }

    pub fn save(&self) {
        if let Some(p) = security_path() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(t) = serde_json::to_string_pretty(&self.security) {
                if let Err(e) = std::fs::write(p, t) {
                    let _ = crate::protect::failed(e.to_string());
                }
            }
        }
    }

    pub fn active(&self) -> bool {
        self.bound || self.security.hello && self.availability == Availability::Ready
    }

    fn ask(&mut self, ctx: &egui::Context, after: After, text: &str) {
        if self.pending.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let hwnd = self.hwnd;
        let text = text.to_string();
        let c = ctx.clone();
        // Bound: unlocking is Windows Hello releasing the key – a yes from the consent
        // prompt would open nothing.
        let release = self.bound && after == After::Unlock;
        std::thread::spawn(move || {
            let answer = if release {
                match crate::protect::hello_unlock() {
                    Ok(()) => Ok(true),
                    Err(e) if e == crate::hello::CANCELED || e == crate::i18n::tr(crate::hello::CANCELED) => Ok(false),
                    Err(e) => Err(e),
                }
            } else {
                verify(hwnd, &text)
            };
            let _ = tx.send(answer);
            c.request_repaint();
        });
        self.pending = Some((after, rx));
        self.message = None;
    }

    /// Remote Desktop: the master password releases the key (Argon2 takes a moment).
    fn ask_password(&mut self, ctx: &egui::Context) {
        if self.pending.is_some() || self.password.is_empty() {
            return;
        }
        let (tx, rx) = channel();
        let password = std::mem::take(&mut self.password);
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::protect::master_unlock(&password).map(|_| true));
            c.request_repaint();
        });
        self.pending = Some((After::Unlock, rx));
        self.message = None;
    }
}

impl App {
    /// Runs first every frame. Returns true while the lock screen is shown.
    pub(crate) fn lock_gate(&mut self, ui: &mut egui::Ui) -> bool {
        let ctx = ui.ctx().clone();
        let t = ctx.input(|i| i.time);
        if !self.lock.started {
            self.lock.started = true;
            self.lock.last_activity = t;
        }

        // Is Windows Hello set up on this PC?
        if let Some(a) = self.lock.check.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.lock.check = None;
            self.lock.availability = a;
            if self.lock.locked && !self.lock.active() {
                // Switched on, but Windows Hello is gone: don't lock the person out.
                self.lock.locked = false;
                // Only on Windows: elsewhere there is no Windows Hello to miss – the setting
                // came along with the synced options, and saying so at every start is noise.
                if cfg!(windows) && self.lock.security.hello {
                    if let Availability::Missing(why) = &self.lock.availability {
                        let msg = tf!("Windows Hello nicht verfügbar ({why}) – Remotes! Commander ist ungesperrt.", "Windows Hello not available ({why}) – Remotes! Commander is unlocked.");
                        self.toast(&ctx, msg);
                    }
                }
            }
        }
        if self.lock.check.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        // Answer from Windows Hello.
        if let Some((after, res)) = self.lock.pending.as_ref().and_then(|(a, rx)| rx.try_recv().ok().map(|r| (*a, r))) {
            self.lock.pending = None;
            match res {
                Ok(true) => {
                    self.lock.last_activity = t;
                    match after {
                        After::Unlock => {
                            self.lock.locked = false;
                            if self.lock.bound {
                                self.after_release();
                            }
                            if std::mem::take(&mut self.lock.export_after) {
                                self.exchange_start_export();
                            }
                        }
                        After::Export => self.exchange_start_export(),
                    }
                }
                Ok(false) => self.lock.message = Some(t!("Nicht bestätigt.", "Not confirmed.").into()),
                Err(e) => self.lock.message = Some(e),
            }
        }

        // Lock after a while without input.
        let busy = ctx.input(|i| !i.events.is_empty() || i.pointer.is_moving());
        if busy {
            self.lock.last_activity = t;
        }
        let idle = self.lock.security.idle_minutes;
        if self.lock.active() && !self.lock.locked && idle > 0 && t - self.lock.last_activity > idle as f64 * 60.0 {
            self.lock.locked = true;
            self.lock.asked_at_start = true; // the person may be away: wait for a click
            self.close_vault();
        }
        if self.lock.active() && !self.lock.locked && idle > 0 {
            ctx.request_repaint_after(std::time::Duration::from_secs(30));
        }

        if !self.lock.locked {
            return false;
        }
        if self.lock.check.is_some() {
            // Still finding out whether Windows Hello is there.
            egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG())).show(ui, |_| {});
            return true;
        }
        if !self.lock.asked_at_start && self.lock.hwnd != 0 && !(self.lock.bound && crate::protect::remote_way()) {
            self.lock.asked_at_start = true;
            self.lock.ask(&ctx, After::Unlock, t!("Remotes! Commander entsperren", "Unlock Remotes! Commander"));
        }
        self.lock_screen(ui, &ctx);
        true
    }

    fn lock_screen(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let waiting = self.lock.pending.is_some();
        let mut go = false;
        // Over Remote Desktop there is no Windows Hello: the master password opens the
        // same files, if one was set at the PC.
        let remote = self.lock.bound && crate::protect::remote_way();
        let by_password = remote && crate::protect::remote_password_exists();
        let mut go_password = false;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::SIDEBAR())).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() / 2.0 - 170.0).max(20.0));
                let (r, _) = ui.allocate_exact_size(Vec2::splat(84.0), Sense::hover());
                ui.painter().rect_filled(r, 22.0, theme::ACCENT());
                ui.painter().text(r.center(), Align2::CENTER_CENTER, ">_", FontId::monospace(40.0), theme::SIDEBAR());
                ui.add_space(22.0);
                ui.label(RichText::new(t!("Remotes! Commander ist gesperrt", "Remotes! Commander is locked")).font(crate::theme::heavy(24.0)));
                ui.add_space(6.0);
                ui.label(
                    RichText::new(if by_password {
                        t!("Über Remotedesktop gibt es kein Windows Hello – hier öffnet das Master-Kennwort.", "There is no Windows Hello over Remote Desktop – here the master password opens it.")
                    } else if remote {
                        crate::i18n::tr(crate::hello::REMOTE)
                    } else {
                        t!("Bestätigen Sie mit Windows Hello – Gesicht, Fingerabdruck oder PIN.", "Confirm with Windows Hello – face, fingerprint or PIN.")
                    })
                    .color(theme::TEXT_DIM()),
                );
                ui.add_space(20.0);
                if self.lock.bound {
                    ui.label(
                        RichText::new(t!("Gespeicherte Kennwörter und der Abgleich sind bis dahin verschlossen.", "Saved passwords and sync stay locked until then."))
                            .color(theme::TEXT_DIM()),
                    );
                    ui.add_space(8.0);
                }
                if waiting {
                    ui.spinner();
                    ui.label(RichText::new(if by_password { t!("prüft …", "checking …") } else { t!("Warte auf Windows Hello …", "Waiting for Windows Hello …") }).color(theme::TEXT_DIM()));
                } else if by_password {
                    let field = ui.add(egui::TextEdit::singleline(&mut self.lock.password).password(true).hint_text(t!("Master-Kennwort", "Master password")).desired_width(260.0));
                    if self.lock.password.is_empty() && !field.has_focus() && ui.memory(|m| m.focused().is_none()) {
                        field.request_focus();
                    }
                    ui.add_space(8.0);
                    go_password = ui.add_enabled(!self.lock.password.is_empty(), accent_btn(t!("Entsperren", "Unlock")).min_size(Vec2::new(260.0, 40.0))).clicked()
                        || field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                } else if remote {
                    // Nothing to press: neither Windows Hello nor a master password is there.
                } else {
                    go = ui
                        .add(accent_btn(t!("Mit Windows Hello entsperren", "Unlock with Windows Hello")).min_size(Vec2::new(260.0, 40.0)))
                        .clicked();
                }
                if let Some(m) = &self.lock.message {
                    ui.add_space(10.0);
                    ui.label(RichText::new(m).color(theme::WARN()));
                }
                ui.add_space(30.0);
                ui.label(
                    RichText::new(t!("Laufende Verbindungen bleiben offen, solange gesperrt ist.", "Open connections stay open while locked."))
                        .small()
                        .color(theme::TEXT_DIM()),
                );
            });
        });
        if go_password {
            self.lock.ask_password(ctx);
        } else if !remote && (go || ctx.input(|i| i.key_pressed(egui::Key::Enter)) && !waiting) {
            self.lock.ask(ctx, After::Unlock, t!("Remotes! Commander entsperren", "Unlock Remotes! Commander"));
        }
    }

    /// "Sperren" in the sidebar.
    pub(crate) fn lock_now(&mut self) {
        if self.lock.active() {
            self.lock.locked = true;
            self.lock.asked_at_start = true;
            self.close_vault();
        }
    }

    /// Locking where the files are bound to Windows Hello: what is not saved yet is
    /// saved, the sync lets go of its secrets, and the key of the files is given back.
    /// From here on only Windows Hello opens them again.
    fn close_vault(&mut self) {
        self.tresor.lock();
        if !self.lock.bound {
            return;
        }
        if self.dirty && !self.demo {
            self.vault.number_web_pages();
            // Not written: it stays marked as changed, is said, and is tried again after unlocking.
            self.dirty = !self.vault.save();
        }
        self.sync_lock();
        crate::protect::lock();
    }

    /// Windows Hello has released the key again.
    fn after_release(&mut self) {
        if self.lock.reload {
            // Built while the files were closed: take the data from disk before
            // anything of the empty start could be saved.
            self.lock.reload = false;
            if let Some(v) = Vault::load() {
                self.vault = v;
                self.dirty = false;
                self.sweep_rdp_passwords();
            }
        }
        self.sync_unlock();
    }

    /// Before a backup is written: confirm with Windows Hello if switched on.
    pub(crate) fn request_export(&mut self, ctx: &egui::Context) {
        if self.lock.bound && self.lock.security.confirm_export && crate::protect::remote_way() {
            // Over Remote Desktop Windows Hello cannot confirm: the app locks, and the
            // master password that opens it again is the confirmation.
            if crate::protect::remote_password_exists() {
                self.lock.export_after = true;
                self.lock_now();
                self.lock.message = Some(t!("Backup mit SSH-Schlüsseln: bitte mit dem Master-Kennwort bestätigen.", "Backup with SSH keys: please confirm with the master password.").into());
            } else {
                self.toast(ctx, t!("Über Remotedesktop lässt sich das Backup nicht bestätigen: kein Windows Hello, und ein Master-Kennwort ist nicht festgelegt.", "The backup cannot be confirmed over Remote Desktop: no Windows Hello, and no master password is set."));
            }
        } else if self.lock.active() && self.lock.security.confirm_export {
            self.lock.ask(ctx, After::Export, t!("Backup mit SSH-Schlüsseln erstellen", "Create backup with SSH keys"));
            self.toast(ctx, t!("Bitte mit Windows Hello bestätigen", "Please confirm with Windows Hello"));
        } else {
            self.exchange_start_export();
        }
    }

    /// The "Sicherheit" group in the settings.
    pub(crate) fn security_settings(&mut self, ui: &mut egui::Ui) {
        let before = self.lock.security.clone();
        let ready = self.lock.availability == Availability::Ready;
        let bound = self.lock.bound;
        let ready = ready || bound;
        ui.horizontal(|ui| {
            if bound {
                // Not a choice here: the files open through Windows Hello only.
                let mut on = true;
                ui.add_enabled(false, egui::Checkbox::new(&mut on, t!("Mit Windows Hello geschützt", "Protected with Windows Hello")));
            } else {
                ui.add_enabled(ready, egui::Checkbox::new(&mut self.lock.security.hello, t!("Mit Windows Hello schützen", "Protect with Windows Hello")));
            }
            match &self.lock.availability {
                Availability::Checking => {
                    ui.label(RichText::new(t!("wird geprüft …", "checking …")).small().color(theme::TEXT_DIM()));
                }
                Availability::Ready => {
                    ui.label(RichText::new(t!("eingerichtet", "set up")).small().color(theme::TEXT_DIM()));
                }
                Availability::Missing(why) => {
                    ui.label(RichText::new(tf!("nicht verfügbar: {why}", "not available: {why}")).small().color(theme::WARN()));
                }
            }
        });
        ui.add_enabled_ui(ready && (bound || self.lock.security.hello), |ui| {
            ui.horizontal(|ui| {
                ui.label(t!("Automatisch sperren nach", "Lock automatically after"));
                let label = |m: u32| if m == 0 { t!("nie", "never").to_string() } else { tf!("{m} Minuten", "{m} minutes") };
                egui::ComboBox::from_id_salt("idle_lock")
                    .selected_text(label(self.lock.security.idle_minutes))
                    .show_ui(ui, |ui| {
                        for m in [0u32, 5, 15, 30, 60] {
                            ui.selectable_value(&mut self.lock.security.idle_minutes, m, label(m));
                        }
                    });
            });
            crate::kit::check(ui, &mut self.lock.security.confirm_export, t!("Vor dem Erstellen eines Backups erneut bestätigen", "Confirm again before creating a backup"));
        });
        crate::kit::explain(
            ui,
                if bound {
                    t!("Gilt nur für diesen PC. Hosts, Kennwörter und die Geheimnisse des Abgleichs sind mit einem Schlüssel verschlüsselt, \
                     den Windows erst nach Gesicht, Fingerabdruck oder PIN freigibt – beim Start, nach der gewählten Zeit ohne Benutzung \
                     und nach „Sperren“. Wird die PIN in Windows zurückgesetzt, sind die Daten dieses PCs verloren; der Abgleich oder ein \
                     Backup bringt sie zurück.", "Applies to this PC only. Hosts, passwords and the sync secrets are encrypted with a key that Windows releases only after face, fingerprint or PIN – at startup, after the chosen idle time and after “Lock”. If the PIN is reset in Windows, this PC's data is lost; sync or a backup brings it back.")
                } else {
                    t!("Gilt nur für diesen PC. Fragt beim Start, nach der gewählten Zeit ohne Benutzung und bei „Sperren“ \
                     nach Gesicht, Fingerabdruck oder PIN.", "Applies to this PC only. Asks at startup, after the chosen idle time and on “Lock” for face, fingerprint or PIN.")
                },
        );
        if bound {
            self.remote_password_settings(ui);
        }
        if self.lock.security != before {
            self.lock.save();
        }
    }

    /// Settings, where the files are bound to Windows Hello: a master password for
    /// Remote Desktop sessions, in which Windows has no Windows Hello to offer.
    fn remote_password_settings(&mut self, ui: &mut egui::Ui) {
        let exists = crate::protect::remote_password_exists();
        ui.add_space(8.0);
        ui.label(RichText::new(t!("Master-Kennwort für Remotedesktop", "Master password for Remote Desktop")).font(crate::theme::heavy(16.0)));
        ui.label(
            RichText::new(if exists {
                t!("Festgelegt. Über Remotedesktop öffnet es dieselben Daten wie Windows Hello am PC. Hier lässt es sich ändern.", "Set. Via Remote Desktop it opens the same data as Windows Hello on the PC. It can be changed here.")
            } else {
                t!("Über Remotedesktop gibt es kein Windows Hello. Mit einem Master-Kennwort lassen sich dieselben Daten auch dort öffnen. \
                 Wer es kennt und an die Dateien dieses PCs kommt, öffnet sie ohne Windows Hello – ohne Kennwort bleibt es bei Windows Hello allein.", "There is no Windows Hello over Remote Desktop. With a master password the same data can be opened there too. Anyone who knows it and can reach this PC's files opens them without Windows Hello – without a password, Windows Hello alone applies.")
            })
            .small()
            .color(theme::TEXT_DIM()),
        );
        let (a, b) = &mut self.lock.new_password;
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(a).password(true).hint_text(if exists { t!("neues Master-Kennwort", "new master password") } else { t!("Master-Kennwort", "Master password") }).desired_width(200.0));
            ui.add(egui::TextEdit::singleline(b).password(true).hint_text(t!("noch einmal", "once more")).desired_width(200.0));
            let ok = a.chars().count() >= crate::protect::MASTER_MIN && a == b;
            if ui.add_enabled(ok, egui::Button::new(if exists { t!("Ändern", "Change") } else { t!("Festlegen", "Set") })).clicked() {
                self.lock.password_note = Some(match crate::protect::remote_password_set(a) {
                    Ok(()) => t!("Das Master-Kennwort für Remotedesktop ist festgelegt.", "The master password for Remote Desktop has been set.").into(),
                    Err(e) => e,
                });
                a.clear();
                b.clear();
            }
        });
        if !a.is_empty() && a.chars().count() < crate::protect::MASTER_MIN {
            ui.label(RichText::new(tf!("Mindestens {} Zeichen.", "At least {} characters.", crate::protect::MASTER_MIN)).small().color(theme::TEXT_DIM()));
        } else if !b.is_empty() && a != b {
            ui.label(RichText::new(t!("Die beiden Eingaben sind verschieden.", "The two entries differ.")).small().color(theme::TEXT_DIM()));
        }
        if let Some(note) = &self.lock.password_note {
            ui.label(RichText::new(note).small().color(theme::ACCENT()));
        }
    }
}

/// For `--hello-check`: what Windows Hello says on this PC.
pub fn describe_availability() -> String {
    match availability() {
        Availability::Ready => t!("Windows Hello: eingerichtet", "Windows Hello: set up").into(),
        Availability::Missing(why) => tf!("Windows Hello: nicht verfügbar – {why}", "Windows Hello: not available – {why}"),
        Availability::Checking => t!("Windows Hello: unbekannt", "Windows Hello: unknown").into(),
    }
}

#[cfg(windows)]
fn availability() -> Availability {
    use windows::Security::Credentials::UI::{UserConsentVerifier, UserConsentVerifierAvailability as A};
    // What counts where the files are bound: can Windows Hello keep and use a key.
    if crate::protect::hello_mode() {
        return match crate::hello::supported() {
            Ok(true) => Availability::Ready,
            Ok(false) if crate::hello::remote_session() => Availability::Missing(t!("über Remotedesktop gibt es kein Windows Hello", "there is no Windows Hello over Remote Desktop").into()),
            Ok(false) => Availability::Missing(t!("in Windows nicht eingerichtet", "not set up in Windows").into()),
            Err(e) => Availability::Missing(e),
        };
    }
    let result = UserConsentVerifier::CheckAvailabilityAsync().and_then(|op| op.join());
    match result {
        Ok(A::Available) => Availability::Ready,
        Ok(A::DeviceNotPresent) => Availability::Missing(t!("kein Gerät dafür", "no device for it").into()),
        Ok(A::NotConfiguredForUser) => Availability::Missing(t!("in Windows nicht eingerichtet", "not set up in Windows").into()),
        Ok(A::DisabledByPolicy) => Availability::Missing(t!("per Richtlinie abgeschaltet", "disabled by policy").into()),
        Ok(A::DeviceBusy) => Availability::Missing(t!("gerade belegt", "currently busy").into()),
        Ok(_) => Availability::Missing(t!("unbekannter Zustand", "unknown state").into()),
        Err(e) => Availability::Missing(e.message().to_string()),
    }
}

#[cfg(not(windows))]
fn availability() -> Availability {
    Availability::Missing(t!("nur unter Windows", "only on Windows").into())
}

/// Shows the Windows Hello prompt over our window and waits for the answer.
#[cfg(windows)]
fn verify(hwnd: isize, message: &str) -> Result<bool, String> {
    use windows::Security::Credentials::UI::{UserConsentVerificationResult as R, UserConsentVerifier};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::{IUserConsentVerifierInterop, RO_INIT_MULTITHREADED, RoInitialize};
    use windows::core::HSTRING;
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let text = HSTRING::from(message);
    let op: windows_future::IAsyncOperation<R> = if hwnd != 0 {
        let interop = windows::core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>()
            .map_err(|e| tf!("Windows Hello nicht erreichbar: {}", "Windows Hello not reachable: {}", e.message()))?;
        unsafe { interop.RequestVerificationForWindowAsync(HWND(hwnd as *mut core::ffi::c_void), &text) }
            .map_err(|e| tf!("Windows Hello nicht erreichbar: {}", "Windows Hello not reachable: {}", e.message()))?
    } else {
        UserConsentVerifier::RequestVerificationAsync(&text).map_err(|e| e.message().to_string())?
    };
    match op.join().map_err(|e| e.message().to_string())? {
        R::Verified => Ok(true),
        R::Canceled => Ok(false),
        R::RetriesExhausted => Err(t!("Zu viele Versuche – bitte kurz warten.", "Too many attempts – please wait a moment.").into()),
        R::DeviceNotPresent | R::NotConfiguredForUser => Err(t!("Windows Hello ist nicht eingerichtet.", "Windows Hello is not set up.").into()),
        R::DisabledByPolicy => Err(t!("Windows Hello ist per Richtlinie abgeschaltet.", "Windows Hello is turned off by policy.").into()),
        R::DeviceBusy => Err(t!("Windows Hello ist gerade belegt.", "Windows Hello is busy right now.").into()),
        _ => Ok(false),
    }
}

#[cfg(not(windows))]
fn verify(_hwnd: isize, _message: &str) -> Result<bool, String> {
    Ok(true)
}
