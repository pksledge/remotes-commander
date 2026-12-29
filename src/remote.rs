//! The connections that aren't a terminal: Remote Desktop, RustDesk, TeamViewer and VNC.
//! Each opens in a tab of the program by default (the host's pictogram, a double click);
//! the second way (right click on the pictogram) is full screen or the program's own
//! window. Stored passwords are handed over the way each program takes them.

use crate::app::{App, windows_shell_path};
use crate::model::{self, Host, Protocol, TeamViewerWay};
use crate::safety::VncClipboard;
use crate::term::Session;
use eframe::egui;
use std::process::Command;

/// Checks a RustDesk host (on rd_core): are the ID and relay servers from the installed RustDesk's settings
/// up, and can the peer be reached through them? Stops at the peer's password question, so
/// nothing is logged in. The answer comes back as one line of text.
/// How long a password handed over through the clipboard stays there.
const SECRET_SECONDS: u64 = 45;

/// Puts a password on the clipboard for a short while: kept out of Windows' clipboard
/// history and cloud clipboard, and taken off again after `seconds` unless something
/// else was copied meanwhile.
pub fn copy_secret(secret: &str, seconds: u64) {
    let secret = secret.to_string();
    let put = |c: &mut arboard::Clipboard, text: &str| {
        #[cfg(windows)]
        {
            use arboard::SetExtWindows;
            c.set().exclude_from_history().exclude_from_cloud().text(text.to_string())
        }
        // The Mac's mark for "not into a clipboard history", which the usual ones follow.
        #[cfg(target_os = "macos")]
        {
            use arboard::SetExtApple;
            c.set().exclude_from_history().text(text.to_string())
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            c.set_text(text.to_string())
        }
    };
    let Ok(mut c) = arboard::Clipboard::new() else { return };
    if put(&mut c, &secret).is_err() {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(seconds));
        if let Ok(mut c) = arboard::Clipboard::new() {
            if c.get_text().is_ok_and(|t| t == secret) {
                let _ = c.clear();
            }
        }
    });
}

#[cfg(test)]
mod secret_tests {
    /// On the clipboard, and gone again after the time – unless something else was copied.
    /// Uses the real clipboard, so only with RC_CLIPBOARD_TEST=1.
    #[test]
    fn a_secret_leaves_the_clipboard_again() {
        if std::env::var_os("RC_CLIPBOARD_TEST").is_none() {
            return;
        }
        let mut c = arboard::Clipboard::new().unwrap();
        let before = c.get_text().ok();
        super::copy_secret("nur-ein-testwert-4711", 1);
        assert_eq!(c.get_text().unwrap(), "nur-ein-testwert-4711");
        std::thread::sleep(std::time::Duration::from_millis(1800));
        assert!(c.get_text().map(|t| t != "nur-ein-testwert-4711").unwrap_or(true));
        // Something copied meanwhile stays.
        super::copy_secret("nur-ein-testwert-4712", 1);
        c.set_text("etwas anderes").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1800));
        assert_eq!(c.get_text().unwrap(), "etwas anderes");
        if let Some(b) = before {
            let _ = c.set_text(b);
        }
    }
}

pub fn check_rustdesk(peer: String) -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let cfg = rd_core::Config::from_rustdesk().unwrap_or_default();
        let probes = rd_core::probe_servers(&cfg);
        if let Some(bad) = probes.iter().find(|r| !r.ok) {
            let _ = tx.send(tf!("RustDesk-Server nicht erreichbar – {}: {}", "RustDesk server not reachable – {}: {}", bad.role, bad.detail));
            return;
        }
        if probes.is_empty() {
            let _ = tx.send(t!("In RustDesk ist kein Server eingestellt.", "No server is set in RustDesk.").into());
            return;
        }
        let mut log = |_l: String| {};
        let result = rd_core::reach_peer(&cfg, &peer, rd_core::messages::ConnType::Default, rd_core::rendezvous::PEER_HELLO_WAIT, &mut log);
        let _ = tx.send(match result {
            Ok((link, h)) => tf!(
                "RustDesk {peer}: erreichbar{}{}{}{}", "RustDesk {peer}: reachable{}{}{}{}",
                if link.direct { t!(" (direkt)", " (direct)") } else { t!(" (über das Relay)", " (via the relay)") },
                if h.verified { t!(", Identität geprüft", ", identity verified") } else { "" },
                if h.encrypted { t!(", verschlüsselt", ", encrypted") } else { "" },
                if h.login_challenge.is_some() { t!(", wartet auf das Kennwort", ", waiting for the password") } else { "" }
            ),
            Err(f) => format!("RustDesk {peer}: {}", f.text()),
        });
    });
    rx
}

/// Where RustDesk, TeamViewer and RealVNC are installed.
/// RustDesk's own settings file on this computer.
fn rustdesk_local_config() -> Option<std::path::PathBuf> {
    if cfg!(windows) {
        dirs::config_dir().map(|d| d.join("RustDesk").join("config").join("RustDesk_local.toml"))
    } else if cfg!(target_os = "macos") {
        dirs::home_dir().map(|d| d.join("Library/Preferences/com.carriez.RustDesk/RustDesk_local.toml"))
    } else {
        dirs::config_dir().map(|d| d.join("rustdesk").join("RustDesk_local.toml"))
    }
}

/// RustDesk's setting "Neue Verbindungen in Tabs öffnen" (`enable-open-new-connections-in-tabs`,
/// flutter/lib/consts.dart `kOptionOpenNewConnInTabs`) puts every connection as a tab into
/// one RustDesk window; a tab of ours can only hold a whole window. This switches it off in
/// the text of RustDesk's settings file. Returns the new text when something changed.
pub fn rustdesk_separate_windows(text: &str) -> Option<String> {
    const KEY: &str = "enable-open-new-connections-in-tabs";
    let off = format!("{KEY} = 'N'");
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut in_options = false;
    let mut options_at = None;
    for (i, line) in lines.iter_mut().enumerate() {
        let t = line.trim();
        if t.starts_with('[') {
            in_options = t == "[options]";
            if in_options {
                options_at = Some(i);
            }
            continue;
        }
        if in_options && t.split('=').next().map(str::trim) == Some(KEY) {
            let value = t.split_once('=').map(|x| x.1.trim().trim_matches(['\'', '"'])).unwrap_or("");
            if value == "N" {
                return None;
            }
            *line = off;
            return Some(lines.join("
") + "
");
        }
    }
    match options_at {
        Some(i) => lines.insert(i + 1, off),
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[options]".into());
            lines.push(off);
        }
    }
    Some(lines.join("
") + "
")
}

/// Applies `rustdesk_separate_windows` to RustDesk's file. True when it was changed.
fn ensure_rustdesk_separate_windows() -> bool {
    let Some(path) = rustdesk_local_config() else { return false };
    let Ok(text) = std::fs::read_to_string(&path) else { return false };
    match rustdesk_separate_windows(&text) {
        Some(new) => std::fs::write(&path, new).is_ok(),
        None => false,
    }
}

pub fn teamviewer_program() -> String {
    if cfg!(windows) {
        let base = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".into());
        format!("{base}\\TeamViewer\\TeamViewer.exe")
    } else {
        "/Applications/TeamViewer.app/Contents/MacOS/TeamViewer".into()
    }
}

impl App {
    /// Opens `proto` to the host: in a tab (`alt` false) or the other way (`alt` true:
    /// full screen for Remote Desktop, the program's own window otherwise, RealVNC
    /// Connect for VNC).
    pub(crate) fn open_protocol(&mut self, ctx: &egui::Context, host_id: u64, proto: Protocol, alt: bool) {
        // In a terminal of its own ssh and PowerShell ask for the password themselves.
        let own_terminal = alt && matches!(proto, Protocol::Ssh | Protocol::PowerShell);
        let needs = [(host_id, proto)];
        self.with_passwords(ctx, if own_terminal { &[] } else { &needs }, move |app, ctx| app.open_protocol_now(ctx, host_id, proto, alt));
    }

    fn open_protocol_now(&mut self, ctx: &egui::Context, host_id: u64, proto: Protocol, alt: bool) {
        match proto {
            Protocol::Ssh | Protocol::PowerShell if alt && self.not_in_preview(ctx) => {}
            Protocol::Ssh if alt => {
                if let Some(mut h) = self.vault.host(host_id).cloned() {
                    self.take_route(ctx, &mut h, Protocol::Ssh);
                    self.pop_out(ctx, &model::ssh_program("ssh"), &h.ssh_args());
                }
            }
            Protocol::Ssh => self.connect(ctx, host_id),
            Protocol::PowerShell if alt => {
                if let Some(h) = self.vault.host(host_id).cloned() {
                    self.pop_out(ctx, &crate::app::powershell_program(), &h.powershell_args());
                }
            }
            Protocol::PowerShell => self.connect_powershell(ctx, host_id),
            Protocol::Rdp => self.connect_rdp(ctx, host_id, alt),
            Protocol::RustDesk => self.connect_rustdesk(ctx, host_id, alt, false),
            Protocol::TeamViewer => self.connect_teamviewer(ctx, host_id, alt, false),
            Protocol::Vnc => self.connect_vnc(ctx, host_id, alt),
            Protocol::Web => self.connect_web(ctx, host_id, 0, alt),
            Protocol::Smb => self.open_share(ctx, host_id),
        }
    }

    /// Opens the host's file share in the system's file manager (Explorer, Finder).
    /// The sign-in is the system's own: it uses what it has saved, or asks.
    pub(crate) fn open_share(&mut self, ctx: &egui::Context, host_id: u64) {
        let Some(mut host) = self.vault.host(host_id).cloned() else { return };
        if self.not_in_preview(ctx) {
            return;
        }
        self.take_route(ctx, &mut host, Protocol::Smb);
        let address = crate::reach::real_address(&host.address);
        if address.is_empty() {
            self.toast(ctx, t!("Für die Freigabe fehlt die Adresse des Hosts", "The host's address is missing for the share"));
            return;
        }
        #[cfg(windows)]
        let (shown, started) = {
            let unc = host.smb_unc(&address);
            (unc.clone(), Command::new(windows_shell_path("explorer.exe")).arg(&unc).spawn())
        };
        #[cfg(not(windows))]
        let (shown, started) = {
            let url = host.smb_url(&address);
            (url.clone(), Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(&url).spawn())
        };
        match started {
            Ok(_) => {
                if let Some(h) = self.vault.hosts.iter_mut().find(|h| h.id == host_id) {
                    h.last_connected = model::now();
                }
                self.vault.log(host.display_name(), &shown, t!("Freigabe", "Share"));
                self.dirty = true;
                self.toast(ctx, tf!("{shown} wird geöffnet", "{shown} is opening"));
            }
            Err(e) => self.toast(ctx, tf!("Die Freigabe konnte nicht geöffnet werden: {e}", "The share could not be opened: {e}")),
        }
    }

    /// Wake-on-LAN: sends the magic packet for the host's MAC address.
    pub(crate) fn wake_host(&mut self, ctx: &egui::Context, host_id: u64) {
        let Some(host) = self.vault.host(host_id).cloned() else { return };
        if self.not_in_preview(ctx) {
            return;
        }
        match crate::wol::wake(&host.mac, &host.address) {
            Ok(text) => {
                self.vault.log(host.display_name(), host.mac.trim(), t!("Aufwecken", "Wake"));
                self.dirty = true;
                self.toast(ctx, tf!("{text}. Bis der Rechner antwortet, kann es eine Minute dauern.", "{text}. It may take a minute until the computer responds."));
            }
            Err(e) => self.toast(ctx, e),
        }
    }

    /// Starts the RustDesk check for a host; the answer shows as a message when it comes.
    pub(crate) fn start_rustdesk_check(&mut self, ctx: &egui::Context, host_id: u64) {
        let Some(host) = self.vault.host(host_id).cloned() else { return };
        if self.not_in_preview(ctx) {
            return;
        }
        let peer = host.rustdesk_target();
        self.toast(ctx, tf!("RustDesk {peer} wird geprüft …", "Checking RustDesk {peer} …"));
        self.rustdesk_checks.push(check_rustdesk(peer));
    }

    /// Shows the answers of RustDesk checks that have come in.
    pub(crate) fn poll_rustdesk_checks(&mut self, ctx: &egui::Context) {
        let mut done = Vec::new();
        for (i, rx) in self.rustdesk_checks.iter().enumerate() {
            match rx.try_recv() {
                Ok(text) => done.push((i, Some(text))),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => done.push((i, None)),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        for (i, text) in done.into_iter().rev() {
            self.rustdesk_checks.remove(i);
            if let Some(t) = text {
                self.toast = Some((t, ctx.input(|i| i.time) + 10.0));
            }
        }
        if !self.rustdesk_checks.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
    }

    /// Size of the tab's area in pixels, for programs that start at a given size.
    fn tab_pixels(ctx: &egui::Context) -> (i32, i32) {
        let ppp = ctx.pixels_per_point();
        let screen = ctx.content_rect();
        let w = (((screen.width() - crate::kit::RAIL_W) * ppp) as i32).max(640);
        let h = (((screen.height() - crate::kit::TABS_H - 34.0) * ppp) as i32).max(480);
        (w, h)
    }

    pub(crate) fn not_in_preview(&mut self, ctx: &egui::Context) -> bool {
        if self.demo {
            self.toast(ctx, t!("In der Vorschau nicht verfügbar", "Not available in demo mode"));
        }
        self.demo
    }

    /// Remote Desktop through a connection file (Host::rdp_file: clipboard, drives,
    /// smart cards/YubiKey and USB devices come along). A stored password goes into
    /// Windows' credential store as TERMSRV/<address>, where mstsc looks for it.
    /// On a Mac the Windows App opens the same file.
    pub(crate) fn connect_rdp(&mut self, ctx: &egui::Context, host_id: u64, fullscreen: bool) {
        self.connect_rdp_with(ctx, host_id, fullscreen, true);
    }

    /// `control`: use Windows' RDP control in the tab; false sets mstsc itself into the tab
    /// (the way out when the control can't connect).
    pub(crate) fn connect_rdp_with(&mut self, ctx: &egui::Context, host_id: u64, fullscreen: bool, control: bool) {
        let Some(mut host) = self.host_to_open(host_id) else { return };
        self.take_route(ctx, &mut host, Protocol::Rdp);
        // An SSH alias as the address: Remote Desktop needs the machine it points to.
        host.address = crate::reach::real_address(&host.address);
        if self.not_in_preview(ctx) {
            return;
        }
        if self.refuse_odd(ctx, &host) {
            return;
        }
        let embed = cfg!(windows) && !fullscreen;
        let how = if fullscreen { t!("RDP (Vollbild)", "RDP (full screen)") } else { "RDP" };
        self.vault.log(host.display_name(), host.address.trim(), how);
        self.dirty = true;
        // On the own core (the Mac; Windows with RC_RDP=eigen): no .rdp file, no other
        // program – in the tab, or for full screen in a window of its own over the whole
        // screen (the tab stays and takes the session back when full screen ends).
        if control && crate::rdp_native::wanted() {
            let title = tf!("{} · Remotedesktop", "{} · Remote Desktop", host.display_name());
            let mut tab = crate::rdp_tab::RdpTab::new_native(&host);
            if fullscreen {
                tab.full_window = Some(egui::ViewportId::from_hash_of(("rdp-vollbild", host.id, crate::model::now())));
            }
            self.open_session(Session::rdp(title, Some(host.id), tab));
            return;
        }
        // In the program: Windows' Remote Desktop control in the tab; the
        // stored password goes to the control itself.
        #[cfg(windows)]
        if embed && control {
            let title = tf!("{} · Remotedesktop", "{} · Remote Desktop", host.display_name());
            self.open_session(Session::rdp(title, Some(host.id), crate::rdp_tab::RdpTab::new(&host)));
            return;
        }
        // Another program does it (mstsc, the Mac's Windows App): it takes the connection
        // from a file and the password from Windows' store.
        let (w, h) = Self::tab_pixels(ctx);
        let file = std::env::temp_dir().join(format!("{RDP_FILE}{}.rdp", host.id));
        if let Err(e) = std::fs::write(&file, host.rdp_file(!embed, w, h)) {
            self.toast(ctx, tf!("Verbindungsdatei konnte nicht geschrieben werden: {e}", "Connection file could not be written: {e}"));
            return;
        }
        if !host.windows_password.is_empty() {
            // A password from Vaultwarden never stays longer than until signing out of Windows.
            let own = self.vault.host(host_id).is_some_and(|h| !h.windows_password.is_empty());
            if let Err(e) = store_rdp_password(&host, own && self.vault.safety.rdp_password_stays) {
                self.toast(ctx, tf!("Kennwort konnte nicht hinterlegt werden: {e}", "Couldn't store the password: {e}"));
            }
        }
        let file_arg = file.to_string_lossy().into_owned();
        // Read at the start; after that nobody needs it.
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(20));
            let _ = std::fs::remove_file(file);
        });
        if embed {
            match crate::embed::Embedded::launch(&windows_shell_path("mstsc.exe"), &[file_arg], "TscShellContainerClass") {
                Ok(e) => {
                    let title = tf!("{} · Remotedesktop", "{} · Remote Desktop", host.display_name());
                    self.open_session(Session::window(title, Some(host.id), e));
                }
                Err(e) => self.toast(ctx, tf!("Remotedesktop konnte nicht gestartet werden: {e}", "Remote Desktop could not be started: {e}")),
            }
            return;
        }
        #[cfg(windows)]
        let started = Command::new(windows_shell_path("mstsc.exe")).arg(&file_arg).spawn();
        #[cfg(not(windows))]
        let started = Command::new("open").arg(&file_arg).spawn();
        match started {
            Ok(_) => self.toast(ctx, t!("Remotedesktop wird geöffnet", "Remote Desktop is opening")),
            Err(e) => self.toast(ctx, tf!("Remotedesktop konnte nicht gestartet werden: {e}", "Remote Desktop could not be started: {e}")),
        }
    }

    /// Windows: passwords for mstsc that earlier versions put into Windows' store for good
    /// go, beside the window – unless the person wants them to stay.
    pub(crate) fn sweep_rdp_passwords(&self) {
        #[cfg(windows)]
        if !self.demo && !self.vault.safety.rdp_password_stays {
            let hosts: Vec<Host> = self.vault.hosts.iter().filter(|h| h.rdp && !h.windows_password.is_empty()).cloned().collect();
            std::thread::spawn(move || {
                let n = sweep_rdp_passwords(&hosts);
                if n > 0 {
                    crate::startlog::note(&format!("Remotedesktop-Kennwörter aus der Windows-Anmeldeinformationsverwaltung entfernt: {n}"));
                }
            });
        }
    }

    /// A host whose address or user is no plain name is not handed to another program.
    pub(crate) fn refuse_odd(&mut self, ctx: &egui::Context, host: &Host) -> bool {
        let why = crate::safety::trouble_with(&host.address, &[&host.username, &host.windows_user], &host.jump_host);
        if let Some(why) = &why {
            self.toast(ctx, format!("{}: {why}", host.display_name()));
        }
        why.is_some()
    }

    /// RustDesk: `--connect` (or `--file-transfer`) with the ID; a stored password goes
    /// through the clipboard.
    /// RustDesk hands the request to an instance already running, so the tab finds the
    /// window by the ID in its title ("<ID> - RustDesk").
    pub(crate) fn connect_rustdesk(&mut self, ctx: &egui::Context, host_id: u64, own_window: bool, files: bool) {
        let Some(host) = self.vault.host(host_id).cloned() else { return };
        if self.not_in_preview(ctx) {
            return;
        }
        let program = crate::app::rustdesk_program();
        let target = host.rustdesk_target();
        if !host.rustdesk_id.trim().is_empty() && !model::valid_rustdesk_id(&host.rustdesk_id) {
            self.toast(ctx, t!("Ungültige RustDesk-ID: 6–16 Zeichen (a–z, 0–9, - oder _), mit einem Buchstaben vorn – oder nur Ziffern", "Invalid RustDesk ID: 6–16 characters (a–z, 0–9, - or _), starting with a letter – or digits only"));
            return;
        }
        // Built in: a tab of our own, no RustDesk needed. The installed RustDesk is only
        // used for its own window (right click), the file transfer, or a host reached by
        // its address instead of an ID.
        let installed = std::path::Path::new(&program).exists();
        let has_id = !host.rustdesk_id.trim().is_empty();
        if has_id {
            self.connect_rustdesk_builtin(ctx, &host, own_window, files);
            return;
        }
        if !installed {
            let why = if files {
                t!("Die RustDesk-Dateiübertragung braucht noch das installierte RustDesk", "RustDesk file transfer still needs the installed RustDesk")
            } else {
                t!("Ohne RustDesk-ID geht es nur mit dem installierten RustDesk (Host bearbeiten: RustDesk-ID eintragen)", "Without a RustDesk ID this only works with the installed RustDesk (edit host: enter RustDesk ID)")
            };
            self.toast(ctx, why);
            return;
        }
        if self.refuse_odd(ctx, &host) {
            return;
        }
        let args = host.rustdesk_args(files);
        let what = if files { "RustDesk-Dateien" } else { "RustDesk" };
        // One RustDesk window per connection, so each lands in a tab of its own.
        if !own_window && ensure_rustdesk_separate_windows() {
            self.toast(ctx, t!("RustDesk ist jetzt auf ein Fenster je Verbindung gestellt. Das gilt, sobald RustDesk einmal ganz beendet und neu gestartet wurde.", "RustDesk is now set to one window per connection. This takes effect once RustDesk has been fully quit and restarted."));
        }
        self.vault.log(host.display_name(), &target, what);
        self.dirty = true;
        if !host.rustdesk_password.is_empty() {
            copy_secret(&host.rustdesk_password, SECRET_SECONDS);
            self.toast = Some((
                tf!("{what} startet – das Kennwort liegt {SECRET_SECONDS} Sekunden in der Zwischenablage (im Kennwortfeld einfügen)", "{what} is starting – the password is on the clipboard for {SECRET_SECONDS} seconds (paste it into the password field)"),
                ctx.input(|i| i.time) + 10.0,
            ));
        }
        // RustDesk's session windows are of the class "RustdeskMultiWindow" (1.3/1.4);
        // older versions used Flutter's plain window class.
        self.launch_program(ctx, &host, &program, &args, own_window, "RustdeskMultiWindow|FLUTTER_RUNNER_WIN32_WINDOW", &target, what);
    }

    /// The built-in RustDesk client in a tab of its own.
    fn connect_rustdesk_builtin(&mut self, ctx: &egui::Context, host: &Host, own_window: bool, files: bool) {
        let (cfg, from_installed) = crate::rustdesk_tab::server_config(&self.vault.rustdesk_server);
        if from_installed {
            // Kept in the vault, so the other devices reach the same server without RustDesk.
            self.vault.rustdesk_server = crate::rustdesk_tab::to_stored(&cfg);
        }
        let target = host.rustdesk_target();
        self.vault.log(host.display_name(), &target, "RustDesk");
        self.dirty = true;
        let tab = crate::rustdesk_tab::RdTab::start(ctx, cfg, target, host.rustdesk_password.clone(), files);
        let title = format!("{} · {}", host.display_name(), if files { "RustDesk-Dateien" } else { "RustDesk" });
        if own_window {
            // A window of its own, maximised; F11 switches to full screen.
            let id = egui::ViewportId::from_hash_of(("rd-window", host.id, crate::model::now(), self.rd_windows.len()));
            self.rd_windows.push((id, title, tab));
            return;
        }
        self.open_session(Session::rustdesk(title, Some(host.id), tab));
    }

    /// The RustDesk sessions in windows of their own. Closing a window ends its session.
    pub(crate) fn rustdesk_windows(&mut self, ctx: &egui::Context, locked: bool) {
        let mut closed = Vec::new();
        for (i, (id, title, tab)) in self.rd_windows.iter_mut().enumerate() {
            let builder = egui::ViewportBuilder::default().with_title(title.as_str()).with_inner_size([1280.0, 800.0]).with_maximized(true);
            let close = ctx.show_viewport_immediate(*id, builder, |ui, _| {
                if locked {
                    ui.centered_and_justified(|ui| ui.label(t!("Remotes! Commander ist gesperrt", "Remotes! Commander is locked")));
                } else {
                    let _ = tab.ui(ui);
                }
                let (f11, full) = ui.input(|i| (i.key_pressed(egui::Key::F11), i.viewport().fullscreen.unwrap_or(false)));
                if f11 {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
                }
                ui.input(|i| i.viewport().close_requested())
            });
            if close {
                closed.push(i);
            }
        }
        for i in closed.into_iter().rev() {
            self.rd_windows.remove(i);
        }
    }

    /// For `--rd-test`: the built-in client even in the preview.
    pub(crate) fn connect_rustdesk_builtin_for_test(&mut self, ctx: &egui::Context, host_id: u64) {
        if let Some(host) = self.vault.host(host_id).cloned() {
            self.connect_rustdesk_builtin(ctx, &host, false, std::env::var_os("RC_TEST_FILES").is_some());
        }
    }

    /// The built-in RustDesk tab.
    pub(crate) fn rustdesk_view(&mut self, ui: &mut egui::Ui, i: usize) {
        let ctx = ui.ctx().clone();
        let host_id = self.sessions[i].host_id;
        let reconnect = self.sessions[i].rustdesk.as_mut().is_some_and(|t| t.ui(ui));
        if reconnect {
            self.close_session(i);
            if let Some(id) = host_id {
                self.connect_rustdesk(&ctx, id, false, false);
            }
        }
    }

    /// TeamViewer: `--id` with the ID (the stored password goes to the clipboard), and
    /// `--mode fileTransfer` for files. Its window is found by the ID in its title.
    pub(crate) fn connect_teamviewer(&mut self, ctx: &egui::Context, host_id: u64, own_window: bool, files: bool) {
        let Some(host) = self.vault.host(host_id).cloned() else { return };
        if self.not_in_preview(ctx) {
            return;
        }
        let program = teamviewer_program();
        let installed = std::path::Path::new(&program).exists();
        // A stored session link is the way when there is no partner ID, and without
        // TeamViewer installed. Files go through the installed TeamViewer and the ID only.
        if !files {
            match host.teamviewer_way(installed) {
                TeamViewerWay::App | TeamViewerWay::Web => {}
                TeamViewerWay::LinkToApp | TeamViewerWay::LinkInTab => return self.connect_teamviewer_link(ctx, host_id),
                TeamViewerWay::Nothing => {
                    self.toast(ctx, t!("Für TeamViewer fehlt eine gültige Partner-ID oder ein Sitzungslink (Host bearbeiten › TeamViewer)", "TeamViewer needs a valid partner ID or session link (Edit host › TeamViewer)"));
                    return;
                }
            }
        }
        let Some(id) = model::parse_partner_id(&host.teamviewer_id) else {
            self.toast(ctx, t!("Ungültige Partner-ID (Host bearbeiten: TeamViewer-ID)", "Invalid partner ID (edit host: TeamViewer ID)"));
            return;
        };
        let id = id.to_string();
        // TeamViewer's protocol is closed: without TeamViewer installed the only way is
        // its own web client (sign in with the TeamViewer account the device belongs to).
        if !installed {
            self.toast(ctx, t!("TeamViewer ist nicht installiert: Web-Client geöffnet, die Partner-ID liegt in der Zwischenablage", "TeamViewer is not installed: web client opened, the partner ID is on the clipboard"));
            self.connect_teamviewer_web(ctx, host_id);
            return;
        }
        let what = if files { "TeamViewer-Dateien" } else { "TeamViewer" };
        self.vault.log(host.display_name(), &id, what);
        self.dirty = true;
        // The password goes to the clipboard, not into TeamViewer's arguments.
        if !host.teamviewer_password.is_empty() {
            copy_secret(&host.teamviewer_password, SECRET_SECONDS);
            self.toast = Some((
                tf!("{what} startet – das Kennwort liegt {SECRET_SECONDS} Sekunden in der Zwischenablage (im Kennwortfeld einfügen)", "{what} is starting – the password is on the clipboard for {SECRET_SECONDS} seconds (paste it into the password field)"),
                ctx.input(|i| i.time) + 10.0,
            ));
        }
        // TeamViewer names its session window after the other computer, not after the ID:
        // the window is told by its class, and by being new.
        self.launch_program(ctx, &host, &program, &host.teamviewer_args(files), own_window, "TV_CClientWindowClass|sciter-frame", &id, what);
    }

    /// The stored session link. With TeamViewer installed it goes to the system: the
    /// browser hands it to TeamViewer, which is how TeamViewer means its links to be
    /// used. Without TeamViewer (or if no browser starts) it opens in a tab, where
    /// TeamViewer's pages offer the web client. The link stays out of the history: it
    /// can carry the session's token.
    pub(crate) fn connect_teamviewer_link(&mut self, ctx: &egui::Context, host_id: u64) {
        let Some(host) = self.vault.host(host_id).cloned() else { return };
        if self.not_in_preview(ctx) {
            return;
        }
        let Some(link) = model::teamviewer_link(&host.teamviewer_link) else {
            self.toast(ctx, t!("Kein gültiger Sitzungslink (Host bearbeiten › TeamViewer: nur https-Links von teamviewer.com)", "Invalid session link (Edit host › TeamViewer: only https links from teamviewer.com)"));
            return;
        };
        self.vault.log(host.display_name(), t!("Sitzungslink", "Session link"), "TeamViewer");
        self.dirty = true;
        let installed = std::path::Path::new(&teamviewer_program()).exists();
        if installed && crate::web::open_in_browser(&link).is_ok() {
            self.toast(ctx, t!("Sitzungslink im Browser geöffnet – von dort übernimmt das installierte TeamViewer", "Session link opened in the browser – the installed TeamViewer takes over from there"));
            return;
        }
        let why = if installed { t!("Der Browser ließ sich nicht starten", "The browser could not be started") } else { t!("TeamViewer ist nicht installiert", "TeamViewer is not installed") };
        self.toast(ctx, tf!("{why}: Sitzungslink in einem Tab geöffnet (TeamViewer Web, Anmeldung mit dem TeamViewer-Konto)", "{why}: session link opened in a tab (TeamViewer Web, sign in with the TeamViewer account)"));
        let login = model::WebLogin { label: t!("TeamViewer-Sitzung", "TeamViewer session").into(), url: link, ..Default::default() };
        let title = tf!("{} · TeamViewer-Sitzung", "{} · TeamViewer session", host.display_name());
        self.open_session(Session::web(title, Some(host.id), crate::web::WebTab::new(&login)));
    }

    /// TeamViewer's own web client in a tab: the way without TeamViewer installed, and
    /// the fallback when the installed one's window won't go into a tab. The partner ID
    /// goes to the clipboard, to paste there after signing in.
    pub(crate) fn connect_teamviewer_web(&mut self, ctx: &egui::Context, host_id: u64) {
        let Some(host) = self.vault.host(host_id).cloned() else { return };
        if self.not_in_preview(ctx) {
            return;
        }
        let id = model::parse_partner_id(&host.teamviewer_id).map(|i| i.to_string()).unwrap_or_default();
        let login = model::WebLogin { label: "TeamViewer Web".into(), url: "https://web.teamviewer.com".into(), ..Default::default() };
        self.vault.log(host.display_name(), &id, "TeamViewer Web");
        self.dirty = true;
        if !id.is_empty() {
            ctx.copy_text(id);
        }
        let title = format!("{} · TeamViewer Web", host.display_name());
        self.open_session(Session::web(title, Some(host.id), crate::web::WebTab::new(&login)));
    }

    #[allow(clippy::too_many_arguments)]
    fn launch_program(
        &mut self,
        ctx: &egui::Context,
        host: &Host,
        program: &str,
        args: &[String],
        own_window: bool,
        class: &'static str,
        title_part: &str,
        what: &str,
    ) {
        if cfg!(windows) && !own_window {
            match crate::embed::Embedded::launch_titled(program, args, class, title_part) {
                Ok(e) => {
                    let title = format!("{} · {what}", host.display_name());
                    self.open_session(Session::window(title, Some(host.id), e));
                }
                Err(e) => self.toast(ctx, tf!("{what} konnte nicht gestartet werden ({program}): {e}", "{what} could not be started ({program}): {e}")),
            }
            return;
        }
        match Command::new(program).args(args).spawn() {
            Ok(_) => self.toast(ctx, tf!("{what} wird geöffnet", "{what} is opening")),
            Err(e) => self.toast(ctx, tf!("{what} konnte nicht gestartet werden ({program}): {e}", "{what} could not be started ({program}): {e}")),
        }
    }

    /// VNC in the built-in viewer (a Mac signs in with its user name and password,
    /// Apple's type 30; other servers with the VNC password). The other way is RealVNC
    /// Connect when it's installed.
    pub(crate) fn connect_vnc(&mut self, ctx: &egui::Context, host_id: u64, realvnc: bool) {
        let Some(mut host) = self.host_to_open(host_id) else { return };
        self.take_route(ctx, &mut host, Protocol::Vnc);
        host.address = crate::reach::real_address(&host.address);
        if self.not_in_preview(ctx) {
            return;
        }
        if self.refuse_odd(ctx, &host) {
            return;
        }
        let settings = host.vnc_settings();
        self.vault.log(host.display_name(), host.address.trim(), "VNC");
        self.dirty = true;
        // On a Mac the other way is the Mac's own Screen Sharing (vnc:// link), which also
        // signs in to another Mac with its user name.
        #[cfg(target_os = "macos")]
        if realvnc {
            let port = if host.vnc_port == 0 { 5900 } else { host.vnc_port };
            let user = host.vnc_user.trim();
            let url = if user.is_empty() {
                format!("vnc://{}:{port}", host.address.trim())
            } else {
                format!("vnc://{user}@{}:{port}", host.address.trim())
            };
            match Command::new("open").arg(url).spawn() {
                Ok(_) => self.toast(ctx, t!("Bildschirmfreigabe wird geöffnet", "Opening Screen Sharing")),
                Err(e) => self.toast(ctx, tf!("Bildschirmfreigabe konnte nicht geöffnet werden: {e}", "Screen Sharing could not be opened: {e}")),
            }
            return;
        }
        if realvnc {
            match crate::vnc::ultravnc::launch(host.address.trim(), &settings) {
                Ok(_) => {
                    self.toast(ctx, t!("UltraVNC Viewer wird geöffnet", "UltraVNC Viewer is opening"));
                    return;
                }
                Err(e) => self.toast(ctx, tf!("{e} – der eingebaute Betrachter öffnet stattdessen", "{e} – the built-in viewer opens instead")),
            }
        }
        let shared = crate::vnc::rfb::spawn(host.address.trim().to_string(), settings);
        let set = host.vnc_settings();
        let mut viewer = crate::vnc::viewer::Viewer::new(shared, set.scaling);
        viewer.clipboard = set.clipboard;
        let title = format!("{} · VNC", host.display_name());
        self.open_session(Session::vnc(title, Some(host.id), viewer));
    }
}

impl App {
    /// A VNC tab: a slim bar (state, keys the local system would catch, RealVNC) and the
    /// remote screen. The clipboard goes the ways the person allows.
    pub(crate) fn vnc_view(&mut self, ui: &mut egui::Ui, i: usize) {
        use crate::vnc::rfb::{Input, Status};
        use eframe::egui::{Align, Layout, Margin, RichText};
        let ctx = ui.ctx().clone();
        let Some(viewer) = self.sessions[i].vnc.as_ref() else { return };
        let shared = viewer.shared.clone();
        let status = viewer.status();
        let host_id = self.sessions[i].host_id;
        let mut reconnect = false;
        let mut send_cad = false;
        let mut type_clip = false;
        egui::Panel::top("vnc_bar")
            .exact_size(34.0)
            .frame(egui::Frame::new().fill(crate::theme::TERM_PANEL()).inner_margin(Margin::symmetric(12, 6)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (txt, col) = match &status {
                        Status::Connected => (t!("Verbunden", "Connected").to_string(), crate::theme::ACCENT()),
                        Status::Connecting => (t!("Verbindet …", "Connecting …").to_string(), crate::theme::TERM_DIM()),
                        Status::Authenticating => (t!("Anmeldung …", "Login …").to_string(), crate::theme::TERM_DIM()),
                        Status::Closed(m) => (tf!("Beendet: {m}", "Ended: {m}"), crate::theme::TERM_DIM()),
                        Status::Error(m) => (tf!("Fehler: {m}", "Error: {m}"), crate::theme::DANGER()),
                    };
                    ui.label(RichText::new("●").color(col));
                    ui.label(RichText::new(txt).color(crate::theme::TERM_FG()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if matches!(status, Status::Closed(_) | Status::Error(_)) {
                            if ui.button(t!("Neu verbinden", "Reconnect")).clicked() {
                                reconnect = true;
                            }
                        } else if ui
                            .button(t!("Strg+Alt+Entf", "Ctrl+Alt+Del"))
                            .on_hover_text(t!("An den entfernten Rechner senden (Windows fängt die Tasten sonst selbst ab)", "Send to the remote computer (Windows otherwise intercepts the keys itself)"))
                            .clicked()
                        {
                            send_cad = true;
                        }
                        if matches!(status, Status::Connected)
                            && ui
                                .button(t!("Zwischenablage eintippen", "Type clipboard"))
                                .on_hover_text(t!(
                                    "Tippt den Text aus der Zwischenablage hier auf dem entfernten Rechner ein – für Server wie die Mac-Bildschirmfreigabe, die die Zwischenablage nicht übernehmen",
                                    "Types the text on the clipboard here on the remote computer – for servers like Mac Screen Sharing that do not take the clipboard"
                                ))
                                .clicked()
                        {
                            type_clip = true;
                        }
                    });
                });
            });
        let screen = egui::CentralPanel::default().frame(egui::Frame::new().fill(egui::Color32::BLACK)).show(ui, |ui| {
            if let Some(v) = self.sessions[i].vnc.as_mut() {
                v.ui(ui);
            }
        }).response.rect;
        // Clipboard: the remote side's text lands here; ours goes over by itself only where
        // both directions are wanted – looked at when the tab or the window comes to the
        // front or is clicked into, never by the clock.
        let clip = self.sessions[i].vnc.as_ref().map_or(VncClipboard::Off, |v| v.clipboard);
        if let Some(text) = shared.clipboard.lock().unwrap().take().filter(|_| clip != VncClipboard::Off) {
            self.vnc_clip = text.clone();
            ctx.copy_text(text);
        }
        if clip == VncClipboard::Both && matches!(status, Status::Connected) {
            let frame = ctx.cumulative_frame_nr();
            let to_front = self.vnc_shown.0 != i || frame > self.vnc_shown.1 + 1;
            self.vnc_shown = (i, frame);
            let looked = ctx.input(|n| {
                n.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true))) || (n.pointer.any_pressed() && n.pointer.interact_pos().is_some_and(|p| screen.contains(p)))
            });
            if to_front || looked {
                if let Ok(text) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                    if text != self.vnc_clip {
                        self.vnc_clip = text.clone();
                        shared.send(Input::Cut(text));
                    }
                }
            }
        }
        if type_clip {
            use crate::vnc::keysym;
            match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                Ok(text) if !text.is_empty() => {
                    let (keys, cut) = keysym::text_keysyms(&text);
                    for k in keys {
                        shared.send(Input::Key { keysym: k, down: true });
                        shared.send(Input::Key { keysym: k, down: false });
                    }
                    if cut {
                        let max = keysym::MAX_TYPED_CHARS;
                        self.toast(&ctx, tf!("Nur die ersten {max} Zeichen eingetippt", "Only the first {max} characters typed"));
                    }
                }
                _ => self.toast(&ctx, t!("Kein Text in der Zwischenablage", "No text on the clipboard")),
            }
        }
        if send_cad {
            use crate::vnc::keysym;
            for (k, d) in [(keysym::CTRL_L, true), (keysym::ALT_L, true), (0xffff, true), (0xffff, false), (keysym::ALT_L, false), (keysym::CTRL_L, false)] {
                shared.send(Input::Key { keysym: k, down: d });
            }
        }
        if reconnect {
            self.close_session(i);
            if let Some(id) = host_id {
                self.connect_vnc(&ctx, id, false);
            }
        }
    }
}

/// The connection files for mstsc in the temporary folder start with this.
const RDP_FILE: &str = "remotes-commander-";

/// Connection files an earlier version or an app that ended early left behind.
pub fn sweep_rdp_files() {
    let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let number = name.strip_prefix(RDP_FILE).and_then(|n| n.strip_suffix(".rdp"));
        if number.is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Marks the passwords this app put into Windows' store as its own.
#[cfg(windows)]
const OURS: &str = "Remotes! Commander";

/// Puts the stored Windows password where mstsc finds it: a generic credential named
/// TERMSRV/<address> (what `cmdkey /generic:TERMSRV/...` makes), without the password
/// ever being on a command line. It is gone when the person signs out of Windows,
/// unless `stays`.
#[cfg(windows)]
fn store_rdp_password(host: &Host, stays: bool) -> Result<(), String> {
    use windows::Win32::Security::Credentials::*;
    use windows::core::PWSTR;
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let mut target = wide(&format!("TERMSRV/{}", host.address.trim()));
    let mut user = wide(host.windows_login());
    let mut ours = wide(OURS);
    let blob: Vec<u8> = host.windows_password.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_mut_ptr()),
        Comment: PWSTR(ours.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_ptr() as *mut u8,
        Persist: if stays { CRED_PERSIST_LOCAL_MACHINE } else { CRED_PERSIST_SESSION },
        UserName: PWSTR(user.as_mut_ptr()),
        ..Default::default()
    };
    unsafe { CredWriteW(&cred, 0) }.map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn store_rdp_password(_host: &Host, _stays: bool) -> Result<(), String> {
    Ok(())
}

/// Takes the passwords of these hosts out of Windows' store that an earlier version left
/// there for good. Only what this app put there: marked as its own, or – the older ones
/// carry no mark – with exactly the user and the password the host has here. Anything
/// else under that name is somebody else's and stays. Returns how many went.
#[cfg(windows)]
fn sweep_rdp_passwords(hosts: &[Host]) -> usize {
    use windows::Win32::Security::Credentials::*;
    use windows::core::PCWSTR;
    let mut gone = 0;
    for h in hosts.iter().filter(|h| !h.windows_password.is_empty()) {
        let blob: Vec<u8> = h.windows_password.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        let real = crate::reach::real_address(&h.address);
        let mut names = vec![h.address.trim().to_string(), h.address2.trim().to_string(), real];
        names.sort();
        names.dedup();
        for name in names.iter().filter(|n| !n.is_empty()) {
            let target: Vec<u16> = format!("TERMSRV/{name}").encode_utf16().chain(std::iter::once(0)).collect();
            let mut found: *mut CREDENTIALW = std::ptr::null_mut();
            // SAFETY: Windows hands out one credential, read here and given back with CredFree.
            unsafe {
                if CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None, &mut found).is_err() || found.is_null() {
                    continue;
                }
                let c = &*found;
                let text = |p: windows::core::PWSTR| if p.is_null() { String::new() } else { p.to_string().unwrap_or_default() };
                let held = if c.CredentialBlob.is_null() { &[][..] } else { std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize) };
                let ours = text(c.Comment) == OURS || (text(c.UserName).eq_ignore_ascii_case(h.windows_login()) && held == blob);
                let stays = c.Persist != CRED_PERSIST_SESSION;
                CredFree(found as *const _);
                if ours && stays && CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None).is_ok() {
                    gone += 1;
                }
            }
        }
    }
    gone
}

#[cfg(test)]
mod tests {
    #[test]
    fn rustdesk_gets_one_window_per_connection() {
        use super::rustdesk_separate_windows as f;
        let key = "enable-open-new-connections-in-tabs";
        // No such line yet: it goes under [options], the rest stays.
        let out = f("a = 1
[options]
remote-menubar-drag-left = '0.5'
[ui]
x = 2
").unwrap();
        assert_eq!(out, format!("a = 1
[options]
{key} = 'N'
remote-menubar-drag-left = '0.5'
[ui]
x = 2
"));
        // Switched on: switched off. Already off: nothing to do.
        assert_eq!(f(&format!("[options]
{key} = 'Y'
")).unwrap(), format!("[options]
{key} = 'N'
"));
        assert!(f(&out).is_none());
        // No [options] at all.
        assert_eq!(f("a = 1
").unwrap(), format!("a = 1

[options]
{key} = 'N'
"));
        // The same name in another section doesn't count.
        assert!(f(&format!("[other]
{key} = 'N'
")).unwrap().ends_with(&format!("[options]
{key} = 'N'
")));
    }
}
