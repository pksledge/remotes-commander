//! The main window: sidebar, tab bar, the host list and the terminal tabs.
//! The other vault sections live in views.rs.

use eframe::egui::{self, Align, Align2, FontId, Layout, Margin, RichText, Sense, Vec2};
use std::collections::HashMap;
use std::io::Read;
use std::process::{Child, Command, Stdio};

use crate::model::{self, Forward, Host, Snippet, Vault};
use crate::term::Session;
use crate::theme;
use crate::widgets::*;

pub struct KeyInfo {
    pub name: String,
    pub path: std::path::PathBuf,
    pub public: String,
    pub kind: String,
    pub comment: String,
    pub fingerprint: String,
    /// Some(true): encrypted with a passphrase; None: unreadable.
    pub protected: Option<bool>,
    /// Loaded into the SSH agent.
    pub in_agent: bool,
}

/// The "set a passphrase" dialog.
pub struct KeyPass {
    pub name: String,
    pub path: std::path::PathBuf,
    pub pw1: String,
    pub pw2: String,
    pub error: Option<String>,
}

pub struct KnownHost {
    pub line_no: usize,
    pub hosts: String,
    pub kind: String,
    pub key_tail: String,
}

pub struct KeyGen {
    pub name: String,
    pub kind: usize,
    pub comment: String,
    pub passphrase: String,
}

/// Where a snippet runs once its placeholders are filled in.
pub enum RunTarget {
    Terminal,
    /// One tab each.
    Hosts(Vec<u64>),
    /// In the background, the answers in one list.
    Gather(Vec<u64>),
}

pub struct PendingRun {
    pub command: String,
    pub names: Vec<String>,
    pub values: Vec<String>,
    pub target: RunTarget,
}

pub enum Confirm {
    DeleteHost(u64),
    DeleteKnown(usize, String),
    DeleteSnippet(u64),
    DeleteForward(u64),
    DeleteWorkspace(u64),
    ClearHistory,
    /// This device leaves the shared storage location.
    SyncOff,
    /// Another device is taken off the sync server's list: (id, name).
    SyncDevice(String, String),
    /// Put a machine to sleep. `true`: its last tab was just closed, and the app had woken it.
    Sleep(u64, bool),
}

pub struct App {
    pub(crate) vault: Vault,
    pub(crate) demo: bool,
    pub(crate) dirty: bool,
    pub(crate) section: Section,
    pub(crate) sessions: Vec<Session>,
    /// The clipboard text last exchanged with a VNC screen.
    pub(crate) vnc_clip: String,
    /// RustDesk checks running (remote::check_rustdesk).
    pub(crate) rustdesk_checks: Vec<std::sync::mpsc::Receiver<String>>,
    /// The VNC tab drawn last, and in which frame: how a tab coming to the front shows.
    pub(crate) vnc_shown: (usize, u64),
    /// Built-in RustDesk sessions in windows of their own (right click): title, session.
    pub(crate) rd_windows: Vec<(egui::ViewportId, String, crate::rustdesk_tab::RdTab)>,
    /// The snippet import dialog, while it is open.
    pub(crate) snippet_import: Option<crate::snippet_import::Panel>,
    pub(crate) active: Option<usize>,
    pub(crate) last_session: Option<usize>,
    pub(crate) focus_terminal: bool,
    /// Two tabs shown side by side (left, right); shown whenever one of them is chosen.
    pub(crate) split: Option<(usize, usize)>,
    /// The workspace dialog, while it is open (id 0 = a new one).
    pub(crate) ws_edit: Option<model::Workspace>,
    /// The shown tab whose content is a window of its own (web page, Remote Desktop,
    /// another program); when it changes to none, our window takes the keyboard back.
    pub(crate) shown_child: Option<usize>,
    /// First half of the line `--focus-test` prints.
    pub(crate) focus_note: String,
    pub(crate) search: String,
    pub(crate) quick: String,
    pub(crate) selected: Option<u64>,
    pub(crate) editor: Option<(Host, bool)>,
    pub(crate) snippet_edit: Option<Snippet>,
    pub(crate) snippet_search: String,
    /// The "Snippets exportieren" dialog (src/snippet_export.rs).
    pub(crate) snippet_export: Option<crate::snippet_export::ExportPanel>,
    pub(crate) files: crate::sftp::Files,
    /// When a save that failed is tried again (egui time).
    pub(crate) save_again: f64,
    /// What is typed for ssh's question: the question's number and the text.
    pub(crate) askpass_text: (u64, String),
    pub(crate) exchange: crate::exchange::Exchange,
    pub(crate) lock: crate::lock::Lock,
    pub(crate) key_pass: Option<KeyPass>,
    /// Keys about to be marked as retired (fingerprint, name), waiting for the "yes".
    pub(crate) key_retire: Option<Vec<(String, String)>>,
    /// The pasted list of fingerprints in "Veraltete Schlüssel".
    pub(crate) retire_text: String,
    pub(crate) agent_running: bool,
    /// The question to the agent that is under way (asked beside the window).
    pub(crate) agent_query: Option<std::sync::mpsc::Receiver<crate::keyguard::AgentState>>,
    /// The agent did not answer: said in the Keys view until the next look.
    pub(crate) agent_note: Option<String>,
    pub(crate) ssh_config_seen: Option<(std::time::SystemTime, u64)>,
    pub(crate) next_config_check: f64,
    pub(crate) snippet_filter: Option<String>,
    pub(crate) forward_edit: Option<Forward>,
    pub(crate) tunnels: HashMap<u64, Child>,
    pub(crate) tunnel_errors: HashMap<u64, String>,
    pub(crate) keys: Vec<KeyInfo>,
    pub(crate) keygen: KeyGen,
    pub(crate) install_target: Option<u64>,
    pub(crate) known: Vec<KnownHost>,
    pub(crate) confirm: Option<Confirm>,
    pub(crate) toast: Option<(String, f64)>,
    /// The Update-Zentrale's answer from the background (started with the first frame).
    pub(crate) update_rx: Option<std::sync::mpsc::Receiver<crate::updates::State>>,
    pub(crate) update: crate::updates::State,
    /// The question "Jetzt aktualisieren?" is open.
    pub(crate) update_ask: bool,
    /// Sort host cards A–Z instead of the saved order.
    /// The snippet panel beside the terminal.
    pub(crate) term_panel: bool,
    /// Its chosen package (None: own snippets).
    pub(crate) term_pkg: Option<String>,
    pub(crate) term_search: String,
    /// Hosts ticked in the snippet panel to run it on.
    pub(crate) snippet_targets: std::collections::HashSet<u64>,
    /// The snippet whose saved targets are loaded into `snippet_targets`.
    pub(crate) targets_for: Option<u64>,
    /// Green/red dots in the host list.
    pub(crate) reach: crate::reach::Reach,
    /// "Wecken und verbinden" under way, the machines woken that way, and one being put
    /// to sleep: (host, the answer).
    pub(crate) waking: Option<crate::awake::Waking>,
    pub(crate) woken: Vec<crate::awake::Woken>,
    pub(crate) sleeping: Option<(u64, std::sync::mpsc::Receiver<(String, bool)>)>,
    /// The last "Verbindung prüfen" report, shown in its host's detail panel.
    pub(crate) check: Option<std::sync::Arc<std::sync::Mutex<crate::check::Report>>>,
    /// "Alle prüfen": the reports of all hosts checked at once, listed in place of the hosts.
    pub(crate) check_all: Option<crate::check::Batch>,
    /// A command's answers from several hosts, shown in place of the snippets.
    pub(crate) gather: Option<crate::gather::Gather>,
    /// Snippet editor: a tab per host (true) or the result list; None: the list as soon
    /// as there is more than one host and the command needs no terminal.
    pub(crate) gather_tabs: Option<bool>,
    /// Passwords from Vaultwarden.
    pub(crate) tresor: crate::tresor::Tresor,
    /// The machines that are in the host list more than once: the address their
    /// entries share, and the entries' ids (brought up to date by the host page).
    pub(crate) duplicates: Vec<(String, Vec<u64>)>,
    /// A snippet waiting for its {{placeholders}} to be filled in.
    pub(crate) pending_run: Option<PendingRun>,
    /// Which hosts the list shows.
    pub(crate) filter: crate::hosts::HostFilter,
    /// The page of the host editor that is open.
    pub(crate) editor_page: crate::editor::Page,
    /// The command line (Strg+K): what was typed, and the chosen row.
    pub(crate) palette: Option<(String, usize)>,
    /// Set for one frame so the search box takes the keyboard.
    pub(crate) focus_search: bool,
}

/// A program in Windows' system folder by its full path, the way local shells are
/// found: `%WINDIR%\System32\…`, or
/// `%WINDIR%\Sysnative\…` when a 32-bit process runs on 64-bit Windows
/// (`PROCESSOR_ARCHITEW6432` set). Falls back to the bare name.
/// Where RustDesk is installed: Program Files on Windows, Applications on a Mac.
pub fn rustdesk_program() -> String {
    if cfg!(windows) {
        let base = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".into());
        format!("{base}\\RustDesk\\RustDesk.exe")
    } else if cfg!(target_os = "macos") {
        "/Applications/RustDesk.app/Contents/MacOS/RustDesk".into()
    } else {
        "rustdesk".into()
    }
}

/// A password box: dots, with a button to show it.
pub(crate) fn password_field(ui: &mut egui::Ui, value: &mut String) {
    let id = ui.next_auto_id().with("pw");
    let mut show = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(value)
                .password(!show)
                .hint_text(t!("nicht gespeichert", "not saved"))
                .desired_width((ui.available_width() - 104.0).max(80.0)),
        );
        if ui.add(egui::Button::new(if show { t!("Verbergen", "Hide") } else { t!("Zeigen", "Show") }).wrap_mode(egui::TextWrapMode::Extend)).clicked() {
            show = !show;
        }
    });
    ui.data_mut(|d| d.insert_temp(id, show));
}

/// Windows' own PowerShell; elsewhere PowerShell 7 (`pwsh`) if installed.
pub fn powershell_program() -> String {
    if cfg!(windows) {
        windows_shell_path("WindowsPowerShell\\v1.0\\powershell.exe")
    } else {
        "pwsh".to_string()
    }
}

pub fn windows_shell_path(rel: &str) -> String {
    let Ok(windir) = std::env::var("windir").or_else(|_| std::env::var("WINDIR")) else {
        return rel.rsplit('\\').next().unwrap_or(rel).to_string();
    };
    let sys = if std::env::var_os("PROCESSOR_ARCHITEW6432").is_some() { "Sysnative" } else { "System32" };
    let p = std::path::Path::new(&windir).join(sys).join(rel);
    if p.exists() { p.to_string_lossy().into_owned() } else { rel.rsplit('\\').next().unwrap_or(rel).to_string() }
}

pub fn hidden(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let _ = cmd;
}

impl App {
    pub fn new(ctx: &egui::Context, demo: bool) -> App {
        theme::apply(ctx);
        let vault = if demo {
            Vault::demo()
        } else {
            Vault::load().unwrap_or_else(|| {
                let v = Vault::starter();
                v.save();
                v
            })
        };
        let mut app = App {
            vault,
            demo,
            dirty: false,
            section: Section::Hosts,
            sessions: Vec::new(),
            vnc_clip: String::new(),
            rustdesk_checks: Vec::new(),
            vnc_shown: (usize::MAX, 0),
            rd_windows: Vec::new(),
            snippet_import: None,
            active: None,
            last_session: None,
            focus_terminal: false,
            split: None,
            ws_edit: None,
            check: None,
            check_all: None,
            gather: None,
            gather_tabs: None,
            tresor: Default::default(),
            askpass_text: (0, String::new()),
            save_again: 0.0,
            duplicates: Vec::new(),
            shown_child: None,
            focus_note: String::new(),
            search: String::new(),
            quick: String::new(),
            selected: None,
            editor: None,
            snippet_edit: None,
            snippet_search: String::new(),
            snippet_export: None,
            files: crate::sftp::Files::new(demo),
            exchange: Default::default(),
            lock: crate::lock::Lock::new(demo),
            key_pass: None,
            key_retire: None,
            retire_text: String::new(),
            agent_running: false,
            agent_query: None,
            agent_note: None,
            ssh_config_seen: None,
            next_config_check: 0.0,
            snippet_filter: None,
            forward_edit: None,
            tunnels: HashMap::new(),
            tunnel_errors: HashMap::new(),
            keys: Vec::new(),
            keygen: KeyGen {
                name: "id_ed25519".into(),
                kind: 0,
                comment: String::new(),
                passphrase: String::new(),
            },
            install_target: None,
            known: Vec::new(),
            confirm: None,
            toast: None,
            update_rx: None,
            update: crate::updates::State::Current,
            update_ask: false,
            term_panel: true,
            term_pkg: None,
            term_search: String::new(),
            snippet_targets: Default::default(),
            targets_for: None,
            reach: Default::default(),
            waking: None,
            woken: Vec::new(),
            sleeping: None,
            pending_run: None,
            filter: Default::default(),
            editor_page: Default::default(),
            palette: None,
            focus_search: false,
        };
        app.vault.schema = model::SCHEMA;
        // Saved by a version before schema 9: the web pages get their numbers, and the
        // workspaces that name exactly one page are tied to it.
        if app.vault.number_web_pages() {
            app.dirty = true;
        }
        crate::term::SCROLLBACK.store(
            crate::term::scrollback_rows(app.vault.scrollback_rows),
            std::sync::atomic::Ordering::Relaxed,
        );
        if app.vault.terminal_font_size < 8.0 {
            app.vault.terminal_font_size = 14.0;
        }
        app.apply_settings(ctx);
        if demo {
            app.sessions.push(Session::preview(
                t!("Webserver", "Web server").into(),
                "deploy@web:~$ uptime\n 10:42:17 up 41 days,  load average: 0.08, 0.11, 0.09\ndeploy@web:~$ ",
            ));
            app.sessions.push(Session::preview(t!("Server 1 · Proxmox", "Host 1 · Proxmox").into(), "root@server1:~# "));
            // Example keys for the preview: one protected and loaded, one not.
            app.agent_running = true;
            // Two public keys made for the preview, used nowhere.
            for (name, kind, protected, agent, public) in [
                ("id_ed25519", "ssh-ed25519", true, true, "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl vorschau"),
                ("server_alt", "ssh-ed25519", false, false, "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJ0mN4yX3V0c0n8nO1cQdWvG1b2yq0v0rJmM0pVwq1Zk vorschau"),
            ] {
                app.keys.push(KeyInfo {
                    name: name.into(),
                    path: std::path::PathBuf::from(name),
                    public: public.into(),
                    kind: kind.into(),
                    comment: "vorschau".into(),
                    fingerprint: crate::keymarks::fingerprint(public),
                    protected: Some(protected),
                    in_agent: agent,
                });
            }
            // The first one is shared; an earlier key was retired on another device.
            app.vault.shared_keys = Some(vec![app.keys[0].fingerprint.clone()]);
            crate::keymarks::set(
                &mut app.vault.key_marks,
                crate::keymarks::KeyMark {
                    fingerprint: "SHA256:Qm9F2c7wQ1zTn5r3pL8kD0aYx4vB6sE9hJ2uG7oN1cM".into(),
                    name: "id_ed25519_alt".into(),
                    state: crate::keymarks::RETIRED.into(),
                    home: String::new(),
                    at: 1_795_000_000,
                    by: t!("Büro-PC", "Office PC").into(),
                },
            );
        } else {
            app.reload_keys();
            app.reload_known();
            crate::remote::sweep_rdp_files();
            app.sweep_rdp_passwords();
            #[cfg(unix)]
            if !app.vault.ssh_rights_closed {
                if let Some(dir) = model::ssh_dir() {
                    let keys: Vec<_> = app.keys.iter().map(|k| k.path.clone()).collect();
                    let n = model::close_ssh_rights(&dir, &keys);
                    if n > 0 {
                        crate::startlog::note(&format!("SSH-Schlüssel nur noch für dieses Konto lesbar: {n}"));
                    }
                }
                app.vault.ssh_rights_closed = true;
                app.dirty = true;
            }
        }
        crate::askpass::attach(ctx);
        app
    }

    /// Opens a section by name; "editor" opens the first host's edit panel.
    pub fn show_view(&mut self, name: &str) {
        let name = name.to_lowercase();
        if name == "lock" {
            // Shows the lock screen in the preview (without asking Windows Hello).
            self.lock.preview_locked();
            return;
        }
        if name == "export" {
            self.section = Section::Settings;
            self.exchange_start_export();
            return;
        }
        if name == "neuer-server" {
            self.askpass_preview();
            return;
        }
        if name == "einlesen" {
            self.section = Section::Settings;
            self.overview_preview();
            return;
        }
        if name.starts_with("settings") || name.starts_with("einst") || name == "sicherheit" {
            self.section = Section::Settings;
            return;
        }
        if name.starts_with("term") {
            if !self.sessions.is_empty() {
                self.active = Some(0);
                self.last_session = Some(0);
            }
            return;
        }
        if name == "snippet-export" {
            self.section = Section::Snippets;
            self.snippet_export_open();
            return;
        }
        if name == "snippet-import" {
            // A file of the own format: one there already, one changed, one new.
            self.section = Section::Snippets;
            self.snippet_import_with(
                r#"{"format":"remotes-commander-snippets","fassung":1,"snippets":[
                  {"name":"Laufende Container","kategorie":"","befehl":"docker ps"},
                  {"name":"Speicherplatz","kategorie":"","befehl":"df -hT -x tmpfs"},
                  {"name":"Nginx-Log","kategorie":"Web","befehl":"tail -f /var/log/nginx/error.log","ziele":["Webserver"]}]}"#
                    .into(),
            );
            return;
        }
        if name == "tresor" {
            self.tresor_demo(true);
            return;
        }
        if name == "tresor-eintrag" {
            self.tresor_demo(false);
            if let Some(mut h) = self.vault.hosts.iter().find(|h| h.kind == "windows").cloned() {
                h.vault_item = t!("Büro-PC", "Office PC").into();
                self.selected = Some(h.id);
                self.editor = Some((h, false));
            }
            return;
        }
        if name == "tresor-einstellungen" {
            self.section = Section::Settings;
            self.tresor_demo(false);
            return;
        }
        if name == "sammelbefehl" {
            self.show_gather();
            return;
        }
        if name == "snippet-editor" {
            self.section = Section::Snippets;
            self.snippet_edit = self.vault.snippets.first().cloned();
            if let Some(s) = &self.snippet_edit {
                let ids = self.vault.hosts.iter().take(2).map(|h| h.id).collect();
                self.vault.snippet_targets.insert(s.command.trim().to_string(), ids);
            }
            return;
        }
        if name == "details" {
            self.selected = self.vault.hosts.first().map(|h| h.id);
            return;
        }
        if name == "wecken" || name == "schlafen" {
            // The card while a machine is being woken; the question when it was left.
            let Some(id) = self.vault.hosts.iter().find(|h| h.kind == "windows" && !h.mac.is_empty()).map(|h| h.id) else { return };
            self.selected = Some(id);
            if name == "wecken" {
                self.reach.note(id, false);
                self.show_waking(id, crate::awake::Then::Open(model::Protocol::Rdp, false));
            } else {
                self.confirm = Some(Confirm::Sleep(id, true));
            }
            return;
        }
        if name == "split" {
            // Two tabs side by side and a saved workspace in the list (preview).
            if self.sessions.len() >= 2 {
                self.split = Some((0, 1));
                self.active = Some(0);
            }
            return;
        }
        if name == "workspace" {
            let host = self.vault.hosts.first().cloned().unwrap_or_default();
            let mut right = model::Pane { host_id: host.id, kind: model::Protocol::Web.key().into(), ..Default::default() };
            right.point_at_web(&host, 0);
            let left = model::Pane { host_id: host.id, kind: model::Protocol::Ssh.key().into(), ..Default::default() };
            self.vault.workspaces.push(model::Workspace { id: 1, name: t!("Server 1 · Proxmox", "Host 1 · Proxmox").into(), left, right });
            // The dialog shows a new one on the Docker host, as its name says.
            let docker = self.vault.hosts.iter().find(|h| h.web.iter().any(|w| w.label == "Portainer")).cloned().unwrap_or(host);
            let mut right = model::Pane { host_id: docker.id, kind: model::Protocol::Web.key().into(), ..Default::default() };
            right.point_at_web(&docker, 0);
            let left = model::Pane { host_id: docker.id, kind: model::Protocol::Ssh.key().into(), ..Default::default() };
            self.ws_edit = Some(model::Workspace { id: 0, name: t!("Docker · Terminal und Portainer", "Docker · Terminal and Portainer").into(), left, right });
            return;
        }
        if name == "workspace-fehlt" || name == "workspace-unklar" {
            // "Arbeitsbereich bearbeiten" for a workspace whose web page was deleted, or
            // (saved before schema 9) fits two pages of one name: the dialog asks.
            let Some(h) = self.vault.hosts.iter_mut().find(|h| !h.web.is_empty()) else { return };
            let twin = model::WebLogin { id: 0, url: "https://server2:9443".into(), ..h.web[0].clone() };
            h.web.push(twin);
            let host = h.clone();
            self.vault.number_web_pages();
            let mut right = model::Pane { host_id: host.id, kind: model::Protocol::Web.key().into(), ..Default::default() };
            if name == "workspace-fehlt" {
                right.web_id = 4711;
                right.web_label = "Grafana".into();
                right.web_url = "https://grafana:3000".into();
            } else {
                right.web_label = host.web[0].label.clone();
                right.web_url = "https://alt:8006".into();
            }
            let left = model::Pane { host_id: host.id, kind: model::Protocol::Ssh.key().into(), ..Default::default() };
            let ws = model::Workspace { id: 1, name: t!("Server 1 · Überwachung", "Host 1 · Monitoring").into(), left, right };
            self.vault.workspaces.push(ws.clone());
            self.ws_edit = Some(ws);
            return;
        }
        if name == "check" {
            // The detail panel with a connection check's report (preview: made up).
            if let Some(h) = self.vault.hosts.first_mut() {
                h.address2 = "pve.tailnet.example.net".into();
                h.last_connected = model::now() - 300;
                h.last_ok = h.last_connected - 4000;
                let h = h.clone();
                self.selected = Some(h.id);
                self.check = Some(crate::check::start(&egui::Context::default(), h, true));
            }
            return;
        }
        if name == "doppelt" {
            // "Mehrfach eingetragen": two more entries for machines that are there already.
            let mut again = Vec::new();
            for (i, label) in [(0usize, "pve (zweiter Eintrag)"), (2, "docker-test")] {
                if let Some(mut h) = self.vault.hosts.get(i).cloned() {
                    h.id = self.vault.new_id() + again.len() as u64;
                    h.label = label.into();
                    again.push(h);
                }
            }
            self.vault.hosts.extend(again);
            self.filter = crate::hosts::HostFilter::Duplicates(Vec::new());
            // Filled by the host page; until then the filter must not fall back.
            if let crate::hosts::HostFilter::Duplicates(ids) = &mut self.filter {
                *ids = model::duplicate_hosts(&self.vault.hosts, &|a| a.trim().to_string()).iter().flat_map(|g| g.1.iter().copied()).collect();
            }
            return;
        }
        if name == "check-alle" || name == "wartung" {
            // "Alle prüfen" with the preview's made-up answers; the first host that is
            // not in order shows its lines.
            let mut batch = crate::check::Batch::start(self.vault.hosts.clone(), true, std::sync::Arc::new(|| {}));
            let since = std::time::Instant::now();
            while !batch.done() && since.elapsed() < std::time::Duration::from_secs(2) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let wanted = if name == "wartung" { crate::check::Mark::Warn } else { crate::check::Mark::Fail };
            batch.open = batch.reports.iter().map(|r| r.lock().unwrap().clone()).find(|r| r.verdict().mark == wanted && (name != "wartung" || r.upkeep.is_some())).map(|r| r.host_id);
            self.check_all = Some(batch);
            return;
        }
        if name == "kacheln" {
            self.vault.host_layout = "kacheln".into();
            self.selected = self.vault.hosts.get(2).map(|h| h.id);
            return;
        }
        if name == "palette" {
            self.palette = Some(("pro".into(), 1));
            return;
        }
        if let Some(page) = name.strip_prefix("editor-") {
            use crate::model::Protocol::*;
            let (n, p) = match page {
                "powershell" => (5, PowerShell),
                "smb" => (1, Smb),
                "web" => (2, Web),
                "rdp" => (5, Rdp),
                "vnc" => (6, Vnc),
                "rustdesk" => (5, RustDesk),
                _ => (0, Ssh),
            };
            if let Some(h) = self.vault.hosts.get(n).cloned() {
                self.selected = Some(h.id);
                self.editor = Some((h, false));
                self.editor_page = crate::editor::Page::Proto(p);
            }
            return;
        }
        // The question of a new version, as it looks once one is loaded (preview only).
        if name == "update" && self.demo {
            self.update = crate::updates::State::Ready { version: "9.9.9".into(), path: Default::default() };
            self.update_ask = true;
            return;
        }
        if name == "editor" {
            if let Some(h) = self.vault.hosts.first().cloned() {
                self.selected = Some(h.id);
                self.editor = Some((h, false));
            }
            return;
        }
        let keys = ["hosts", "files", "keychain", "port", "snippets", "known", "history", "data"];
        if let Some(i) = keys.iter().position(|k| k.starts_with(name.as_str()) || name.starts_with(k)) {
            self.section = Section::ALL[i];
        }
    }

    pub(crate) fn toast(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        self.toast = Some((msg.into(), ctx.input(|i| i.time) + 4.0));
    }

    // ── Connecting ──────────────────────────────────────────────────────

    /// Puts the address a connection should go to into `host`: the second one when
    /// only that answers (said in a toast). The list's own check saves the knocking
    /// when it has just seen the host.
    ///
    /// `kind` is the connection asked for: its port is the one knocked on. SSH answering
    /// at the first address says nothing about Remote Desktop there.
    pub(crate) fn take_route(&mut self, ctx: &egui::Context, host: &mut Host, kind: model::Protocol) {
        if host.address2.trim().is_empty() || self.demo {
            return;
        }
        let Some(port) = host.port_for(kind) else { return };
        if self.reach.saw_up(host.id, &host.address, port, kind == model::Protocol::Ssh) {
            return;
        }
        let (address, second) = crate::reach::route(host, kind);
        if second {
            self.toast(ctx, tf!("{} antwortet für {} nicht – verbinde über die zweite Adresse {address}", "{} does not respond for {} – connecting via the second address {address}", host.address.trim(), kind.name()));
            host.address = address;
        }
    }

    pub(crate) fn connect(&mut self, ctx: &egui::Context, host_id: u64) {
        self.connect_with(ctx, host_id, None);
    }

    /// A PowerShell remote session (WinRM) to the host's address, in a terminal tab. On
    /// Windows with its own PowerShell; elsewhere with PowerShell 7 (`pwsh`) if installed.
    pub(crate) fn connect_powershell(&mut self, ctx: &egui::Context, host_id: u64) {
        let Some(mut host) = self.host_to_open(host_id) else { return };
        if self.not_in_preview(ctx) {
            return;
        }
        self.take_route(ctx, &mut host, model::Protocol::PowerShell);
        host.address = crate::reach::real_address(&host.address);
        let program = powershell_program();
        let title = format!("{} · PowerShell", host.display_name());
        let mut env = Vec::new();
        if !host.windows_password.is_empty() {
            env.push((model::POWERSHELL_SECRET_ENV.to_string(), host.windows_password.clone()));
        }
        let s = Session::spawn_env(ctx, title, Some(host.id), program, host.powershell_args(), env);
        self.open_session(s);
        self.vault.log(host.display_name(), host.address.trim(), "PowerShell");
        self.dirty = true;
    }

    /// Connects and, with `command`, runs it right after logging in (the shell stays open).
    pub(crate) fn connect_with(&mut self, ctx: &egui::Context, host_id: u64, command: Option<&str>) {
        let Some(mut host) = self.host_to_open(host_id) else { return };
        if self.not_in_preview(ctx) || self.refuse_odd(ctx, &host) {
            return;
        }
        self.take_route(ctx, &mut host, model::Protocol::Ssh);
        let args = match command {
            Some(c) => host.ssh_args_running(c),
            None => host.ssh_args(),
        };
        let env = crate::askpass::env(&host, true);
        let s = Session::spawn_env(ctx, host.display_name().to_string(), Some(host.id), model::ssh_program("ssh"), args, env);
        self.open_session(s);
        if let Some(h) = self.vault.hosts.iter_mut().find(|h| h.id == host_id) {
            h.last_connected = model::now();
        }
        self.vault.log(host.display_name(), &host.target(), "SSH");
        self.dirty = true;
    }

    /// Quick connect: parse the line with the quick-connect rules, connect,
    /// then clear the line. Nothing happens while no address can be read from it.
    pub(crate) fn quick_connect(&mut self, ctx: &egui::Context) {
        let t = model::parse_quick(&self.quick);
        if t.address.is_empty() || self.not_in_preview(ctx) {
            return;
        }
        if let Some(why) = crate::safety::trouble_with(&t.address, &[t.username.as_deref().unwrap_or("")], "") {
            return self.toast(ctx, why);
        }
        let title = t.title();
        let s = Session::spawn(ctx, title.clone(), None, model::ssh_program("ssh"), t.ssh_args());
        self.open_session(s);
        self.vault.log(&title, &title, "Schnellverbindung");
        self.dirty = true;
        self.quick.clear();
    }

    pub(crate) fn local_terminal(&mut self, ctx: &egui::Context) {
        let (prog, args) = if cfg!(windows) {
            match std::env::var("SSHC_LOCAL_SHELL") {
                Ok(s) => (s, vec![]),
                Err(_) => match self.vault.local_shell.trim() {
                    "" | "powershell.exe" => (windows_shell_path("WindowsPowerShell\\v1.0\\powershell.exe"), vec!["-NoLogo".to_string()]),
                    "cmd.exe" => (windows_shell_path("cmd.exe"), vec![]),
                    "pwsh.exe" => ("pwsh.exe".to_string(), vec!["-NoLogo".to_string()]),
                    other => (other.to_string(), vec![]),
                },
            }
        } else {
            let shell = match self.vault.local_shell.trim() {
                "" => std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into()),
                other => other.to_string(),
            };
            (shell, vec!["-l".to_string()])
        };
        let s = Session::spawn(ctx, t!("Lokales Terminal", "Local terminal").into(), None, prog, args);
        self.open_session(s);
    }

    pub(crate) fn open_session(&mut self, s: Session) {
        self.sessions.push(s);
        self.active = Some(self.sessions.len() - 1);
        self.last_session = self.active;
        self.focus_terminal = true;
    }

    pub(crate) fn pop_out(&mut self, ctx: &egui::Context, program: &str, args: &[String]) {
        // On a Mac the connection opens in a new Terminal.app window.
        #[cfg(target_os = "macos")]
        {
            let line = std::iter::once(program.to_string())
                .chain(args.iter().map(|a| model::sh_quote(a)))
                .collect::<Vec<_>>()
                .join(" ");
            let script = format!(
                "tell application \"Terminal\" to do script \"{}\"\ntell application \"Terminal\" to activate",
                line.replace('\\', "\\\\").replace('"', "\\\"")
            );
            match Command::new("osascript").arg("-e").arg(script).spawn() {
                Ok(_) => self.toast(ctx, t!("Im Terminal geöffnet", "Opened in terminal")),
                Err(e) => self.toast(ctx, tf!("Terminal konnte nicht geöffnet werden: {e}", "Terminal could not be opened: {e}")),
            }
            return;
        }
        #[allow(unreachable_code)]
        let mut cmd = Command::new(program);
        cmd.args(args);
        if let Some(home) = dirs::home_dir() {
            cmd.current_dir(home);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0000_0010); // its own console window
        }
        match cmd.spawn() {
            Ok(_) => self.toast(ctx, t!("In eigenem Fenster geöffnet", "Opened in its own window")),
            Err(e) => self.toast(ctx, tf!("Fenster konnte nicht geöffnet werden: {e}", "Couldn't open window: {e}")),
        }
    }

    /// Runs a snippet in the open terminal; asks for its {{placeholders}} first.
    pub(crate) fn run_snippet(&mut self, ctx: &egui::Context, command: &str) {
        if self.ask_placeholders(command, RunTarget::Terminal) {
            return;
        }
        self.run_snippet_now(ctx, command);
    }

    /// Runs a snippet on several hosts at once: one tab each, the command runs right
    /// after logging in and the session stays open afterwards ("Ausführen" after
    /// choosing targets). Asks for its {{placeholders}} first.
    pub(crate) fn run_on_hosts(&mut self, ctx: &egui::Context, ids: Vec<u64>, command: &str) {
        if self.ask_placeholders(command, RunTarget::Hosts(ids.clone())) {
            return;
        }
        self.run_on_hosts_now(ctx, ids, command);
    }

    fn run_on_hosts_now(&mut self, ctx: &egui::Context, ids: Vec<u64>, command: &str) {
        let hosts: Vec<_> = ids.iter().map(|id| (*id, model::Protocol::Ssh)).collect();
        let command = command.to_string();
        self.with_passwords(ctx, &hosts, move |app, ctx| {
            for id in ids {
                app.connect_with(ctx, id, Some(&command));
            }
        });
    }

    /// Opens the placeholder dialog when the command has any. True if it did.
    pub(crate) fn ask_placeholders(&mut self, command: &str, target: RunTarget) -> bool {
        let names = model::placeholders(command);
        if names.is_empty() {
            return false;
        }
        let values = vec![String::new(); names.len()];
        self.pending_run = Some(PendingRun { command: command.to_string(), names, values, target });
        true
    }

    /// The dialog that asks for a snippet's placeholders, then runs it.
    pub(crate) fn pending_run_ui(&mut self, ctx: &egui::Context) {
        let Some(p) = &mut self.pending_run else { return };
        let mut go = false;
        let mut cancel = false;
        egui::Window::new(t!("Werte für das Snippet", "Values for the snippet"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(RichText::new(p.command.lines().next().unwrap_or("")).monospace().color(theme::TEXT_DIM()));
                ui.add_space(6.0);
                let n = p.names.len();
                for i in 0..n {
                    ui.label(RichText::new(&p.names[i]).font(crate::theme::heavy(16.0)));
                    let r = ui.add(egui::TextEdit::singleline(&mut p.values[i]).desired_width(320.0));
                    if i == 0 && p.values.iter().all(|v| v.is_empty()) && !ui.memory(|m| m.focused().is_some()) {
                        r.request_focus();
                    }
                    if i + 1 == n && r.lost_focus() && ui.input(|k| k.key_pressed(egui::Key::Enter)) {
                        go = true;
                    }
                }
                ui.add_space(8.0);
                let pairs: Vec<(String, String)> = p.names.iter().cloned().zip(p.values.iter().cloned()).collect();
                let filled = model::fill_placeholders(&p.command, &pairs);
                ui.label(RichText::new(format!("$ {}", filled.lines().next().unwrap_or(""))).monospace().small());
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let label = match &p.target {
                        RunTarget::Terminal => t!("Ausführen", "Run").to_string(),
                        RunTarget::Hosts(ids) | RunTarget::Gather(ids) if ids.len() == 1 => t!("Auf 1 Host ausführen", "Run on 1 host").to_string(),
                        RunTarget::Hosts(ids) | RunTarget::Gather(ids) => tf!("Auf {} Hosts ausführen", "Run on {} hosts", ids.len()),
                    };
                    go |= ui.add(accent_btn(&label)).clicked();
                    cancel = ui.button(t!("Abbrechen", "Cancel")).clicked();
                });
            });
        if cancel {
            self.pending_run = None;
        } else if go {
            let p = self.pending_run.take().unwrap();
            let pairs: Vec<(String, String)> = p.names.into_iter().zip(p.values).collect();
            let command = model::fill_placeholders(&p.command, &pairs);
            match p.target {
                RunTarget::Terminal => self.run_snippet_now(ctx, &command),
                RunTarget::Gather(ids) => self.gather_now(ctx, ids, &command),
                RunTarget::Hosts(ids) => self.run_on_hosts_now(ctx, ids, &command),
            }
        }
    }

    /// Puts a public key on a host's authorized_keys without doubling it, and
    /// removes keys that are there twice (a copy of the old file stays beside it).
    pub(crate) fn install_key_on(&mut self, ctx: &egui::Context, host_id: u64, public: &str) {
        let Some(script) = model::key_install_script(public) else {
            self.toast(ctx, t!("Das ist kein öffentlicher SSH-Schlüssel", "This is not a public SSH key"));
            return;
        };
        let Some(mut h) = self.vault.host(host_id).cloned() else { return };
        if self.not_in_preview(ctx) {
            return;
        }
        self.take_route(ctx, &mut h, model::Protocol::Ssh);
        let args = h.ssh_args_running(&model::as_remote_script(&script));
        let s = Session::spawn(ctx, tf!("Schlüssel eintragen → {}", "Add key → {}", h.display_name()), Some(h.id), model::ssh_program("ssh"), args);
        self.open_session(s);
    }

    pub(crate) fn run_snippet_now(&mut self, ctx: &egui::Context, command: &str) {
        let target = self
            .active
            .or(self.last_session)
            .filter(|&i| i < self.sessions.len() && self.sessions[i].is_live());
        match target {
            Some(i) => {
                // A snippet is sent as it is: the command,
                // then Enter only if it doesn't end in one. Snippets don't clear the line
                // first.
                self.sessions[i].send_text(command);
                if !command.ends_with('\r') && !command.ends_with('\n') {
                    self.sessions[i].write(b"\r");
                }
                self.active = Some(i);
                self.focus_terminal = true;
            }
            None => self.toast(ctx, t!("Öffnen Sie zuerst ein Terminal – das Snippet läuft darin", "Open a terminal first – the snippet runs in it")),
        }
    }

    // ── Tunnels ─────────────────────────────────────────────────────────

    pub(crate) fn tunnel_args(&mut self, ctx: &egui::Context, f: &Forward) -> Option<Vec<String>> {
        let mut h = self.vault.host(f.host_id)?.clone();
        // A tunnel is an SSH connection: it takes the way SSH takes.
        self.take_route(ctx, &mut h, model::Protocol::Ssh);
        h.startup_command.clear();
        let (flag, spec) = f.spec();
        let mut args =
            vec!["-N".to_string(), flag, spec, "-o".into(), "ExitOnForwardFailure=yes".into()];
        args.extend(h.ssh_args());
        Some(args)
    }

    pub(crate) fn start_tunnel(&mut self, ctx: &egui::Context, f: &Forward) {
        if self.vault.host(f.host_id).cloned().is_some_and(|h| self.refuse_odd(ctx, &h)) {
            return;
        }
        let Some(mut args) = self.tunnel_args(ctx, f) else {
            self.toast(ctx, t!("Wählen Sie zuerst einen Host für diese Regel", "Choose a host for this rule first"));
            return;
        };
        args.splice(0..0, ["-o".to_string(), "BatchMode=yes".to_string()]);
        let mut cmd = Command::new(model::ssh_program("ssh"));
        cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        hidden(&mut cmd);
        match cmd.spawn() {
            Ok(child) => {
                self.tunnel_errors.remove(&f.id);
                self.tunnels.insert(f.id, child);
                self.vault.log(&f.label, &f.describe(), "Tunnel");
                self.dirty = true;
            }
            Err(e) => {
                self.tunnel_errors.insert(f.id, e.to_string());
            }
        }
    }

    pub(crate) fn poll_tunnels(&mut self) {
        let mut ended = Vec::new();
        for (id, child) in self.tunnels.iter_mut() {
            if let Ok(Some(status)) = child.try_wait() {
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    let _ = e.read_to_string(&mut err);
                }
                let last = err.trim().lines().last().unwrap_or("").to_string();
                let msg = if last.is_empty() {
                    format!("Gestoppt (Code {})", status.code().unwrap_or(-1))
                } else {
                    last
                };
                ended.push((*id, msg));
            }
        }
        for (id, msg) in ended {
            self.tunnels.remove(&id);
            self.tunnel_errors.insert(id, msg);
        }
    }

    pub(crate) fn close_session(&mut self, i: usize) {
        self.sessions.remove(i);
        let fix = |v: Option<usize>| match v {
            Some(a) if a == i => None,
            Some(a) if a > i => Some(a - 1),
            other => other,
        };
        let was_active = self.active == Some(i);
        self.active = fix(self.active);
        self.last_session = fix(self.last_session);
        // A pair lives only as long as both of its tabs.
        self.split = match self.split {
            Some((l, r)) if l == i || r == i => None,
            Some((l, r)) => Some((if l > i { l - 1 } else { l }, if r > i { r - 1 } else { r })),
            None => None,
        };
        if was_active && !self.sessions.is_empty() {
            let n = i.min(self.sessions.len() - 1);
            self.active = Some(n);
            self.last_session = Some(n);
        }
    }

    /// Tab keys (Windows and Mac): Ctrl/Cmd+1 Tresor,
    /// +2 Dateien, +3…8 the tabs, +9 the last tab; Alt+→/← (Mac Cmd+Shift+]/[) next and
    /// previous tab with wrap-around; Ctrl+Shift+W (Mac Cmd+W) closes the shown tab.
    pub(crate) fn tab_shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        let mac = cfg!(target_os = "macos");
        let nums = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
        let (next, prev, close) = if mac {
            (
                (Modifiers::MAC_CMD | Modifiers::SHIFT, Key::CloseBracket),
                (Modifiers::MAC_CMD | Modifiers::SHIFT, Key::OpenBracket),
                (Modifiers::MAC_CMD, Key::W),
            )
        } else {
            ((Modifiers::ALT, Key::ArrowRight), (Modifiers::ALT, Key::ArrowLeft), (Modifiers::CTRL | Modifiers::SHIFT, Key::W))
        };
        let len = self.sessions.len();
        let mut target: Option<model::TabTarget> = None;
        // The remaining tab keys (Mac: Cmd).
        let cmd = Modifiers::COMMAND;
        let mut jump: Option<Section> = None;
        let mut local = false;
        let mut side = false;
        ctx.input_mut(|i| {
            if i.consume_key(cmd | Modifiers::SHIFT, Key::S) {
                jump = Some(Section::Snippets); // switchToSnippets ctrl+shift+s
            }
            if i.consume_key(cmd, Key::P) {
                jump = Some(Section::Forwarding); // switchToPortForwarding ctrl+p
            }
            if i.consume_key(cmd, Key::T) {
                jump = Some(Section::Hosts); // openNewTab ctrl+t: the host list to pick from
            }
            if i.consume_key(cmd, Key::L) {
                local = true; // openLocalTerminal ctrl+l
            }
            if i.consume_key(cmd, Key::Period) {
                side = true; // toggleSidepanel ctrl+.
            }
        });
        if let Some(sec) = jump {
            self.active = None;
            self.section = sec;
            ctx.request_repaint();
        }
        if local {
            self.local_terminal(ctx);
        }
        if side && self.active.is_some() {
            self.term_panel = !self.term_panel;
        }
        ctx.input_mut(|i| {
            for (n, k) in nums.iter().enumerate() {
                if i.consume_key(Modifiers::COMMAND, *k) {
                    target = Some(model::tab_by_number(n as u8 + 1, len));
                }
            }
            if i.consume_key(next.0, next.1) {
                target = Some(model::tab_by_offset(self.active, 1, len));
            }
            if i.consume_key(prev.0, prev.1) {
                target = Some(model::tab_by_offset(self.active, -1, len));
            }
            if i.consume_key(close.0, close.1) {
                target = Some(model::TabTarget::Close);
            }
        });
        match target {
            None | Some(model::TabTarget::Stay) => return,
            Some(model::TabTarget::Home) => {
                self.active = None;
                self.section = Section::Hosts;
            }
            Some(model::TabTarget::Files) => {
                self.active = None;
                self.section = Section::Files;
            }
            Some(model::TabTarget::Session(i)) => {
                self.active = Some(i);
                self.last_session = Some(i);
                self.focus_terminal = true;
            }
            Some(model::TabTarget::Close) => {
                if let Some(i) = self.active.filter(|&i| i < len) {
                    self.close_session(i);
                }
            }
        }
        ctx.request_repaint();
    }

    // ── Program window in a tab (Remote Desktop) ─────────────────────────

    pub(crate) fn window_view(&mut self, ui: &mut egui::Ui, i: usize) {
        let ctx = ui.ctx().clone();
        let mut reconnect = false;
        let mut fullscreen = false;
        let live = self.sessions[i].is_live();
        let attached = self.sessions[i].embed.as_ref().is_some_and(|e| e.attached());
        let lost = self.sessions[i].embed.as_ref().is_some_and(|e| e.not_found());
        let rustdesk = self.sessions[i].title.contains("RustDesk");
        let teamviewer = self.sessions[i].title.contains("TeamViewer");
        let mut web_client = false;
        egui::Panel::top("window_bar")
            .exact_size(crate::kit::BAR_H)
            .frame(egui::Frame::new().fill(theme::TERM_PANEL()).inner_margin(Margin::symmetric(12, 5)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (state, txt) = if !live {
                        (Some(crate::kit::State::Unknown), t!("Verbindung beendet", "Connection ended"))
                    } else if attached {
                        (Some(crate::kit::State::Good), t!("Verbunden", "Connected"))
                    } else if lost {
                        (Some(crate::kit::State::Attention), t!("Das Fenster wurde nicht gefunden – die Verbindung läuft im eigenen Fenster", "The window was not found – the connection is running in its own window"))
                    } else {
                        (None, t!("Verbindet … (Anmeldung erscheint im eigenen Fenster)", "Connecting … (login appears in its own window)"))
                    };
                    crate::kit::session_state(ui, state, txt);
                    if rustdesk && attached {
                        ui.label(RichText::new(t!("·  mehrere Reiter im Fenster?", "·  multiple tabs in the window?")).small().color(theme::TERM_DIM())).on_hover_text(
                            t!("RustDesk legt neue Verbindungen als Reiter in ein Fenster. Für einen eigenen Tab je Verbindung in RustDesk unter Einstellungen › Anzeige „Neue Verbindungen in Tabs öffnen“ ausschalten.", "RustDesk opens new connections as tabs in one window. For a separate tab per connection, turn off “Open new connections in tabs” in RustDesk under Settings › Display."),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if teamviewer
                            && ui.button(t!("Web-Client", "Web client")).on_hover_text(t!("Notweg: TeamViewers Web-Client in einem Tab (die Partner-ID liegt dann in der Zwischenablage)", "Fallback: TeamViewer's web client in a tab (the partner ID is then on the clipboard)")).clicked()
                        {
                            web_client = true;
                        }
                        if live {
                            if ui
                                .button(t!("Vollbild", "Full screen"))
                                .on_hover_text(t!("Aus dem Tab lösen und auf dem ganzen Bildschirm zeigen", "Detach from the tab and show on the whole screen"))
                                .clicked()
                            {
                                fullscreen = true;
                            }
                        } else if ui.button(t!("Neu verbinden", "Reconnect")).clicked() {
                            reconnect = true;
                        }
                    });
                });
            });
        let rect = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::TERM_BG()))
            .show(ui, |ui| {
                let r = ui.max_rect();
                if !live {
                    ui.centered_and_justified(|ui| {
                        ui.label(RichText::new(if rustdesk { t!("Die RustDesk-Sitzung wurde beendet.", "The RustDesk session has ended.") } else { t!("Die Remotedesktop-Sitzung wurde beendet.", "The Remote Desktop session has ended.") }).color(theme::TERM_FG()));
                    });
                }
                r
            })
            .inner;
        let ppp = ctx.pixels_per_point();
        let px = [
            (rect.min.x * ppp).round() as i32,
            (rect.min.y * ppp).round() as i32,
            (rect.width() * ppp).round() as i32,
            (rect.height() * ppp).round() as i32,
        ];
        if let Some(e) = &mut self.sessions[i].embed {
            e.place(Some(px));
        }
        if live {
            // Watch for the window to appear, and follow size changes.
            ctx.request_repaint_after(std::time::Duration::from_millis(if attached { 400 } else { 150 }));
        }
        if web_client {
            if let Some(id) = self.sessions[i].host_id {
                self.connect_teamviewer_web(&ctx, id);
            }
        } else if fullscreen {
            if let Some(e) = &mut self.sessions[i].embed {
                e.release();
            }
            self.close_session(i);
        } else if reconnect {
            let host = self.sessions[i].host_id;
            self.close_session(i);
            if let Some(id) = host {
                if teamviewer {
                    self.connect_teamviewer(&ctx, id, false, false);
                } else if rustdesk {
                    self.connect_rustdesk(&ctx, id, false, false);
                } else {
                    self.connect_rdp(&ctx, id, false);
                }
            }
        }
    }

    // ── Terminal ────────────────────────────────────────────────────────

    pub(crate) fn terminal_view(&mut self, ui: &mut egui::Ui, i: usize) {
        let ctx = ui.ctx().clone();
        let mut reconnect = false;
        let mut popout = false;
        let mut files_for: Option<u64> = None;
        let mut run = None;
        let mut new_snippet = false;
        // Beside another tab the terminal needs its half for itself (snippets: Strg+K).
        if self.term_panel && self.shown_tabs().len() < 2 {
            egui::Panel::right("term_side")
                .resizable(false)
                .exact_size(300.0)
                .frame(egui::Frame::new().fill(theme::TERM_PANEL()).inner_margin(Margin::symmetric(10, 12)))
                .show(ui, |ui| {
                    // The panel is dark like the terminal beside it.
                    let mut v = egui::Visuals::dark();
                    v.override_text_color = Some(theme::TERM_FG());
                    v.extreme_bg_color = theme::TERM_BG();
                    v.widgets.inactive.weak_bg_fill = theme::TERM_PANEL_HI();
                    v.widgets.inactive.bg_fill = theme::TERM_PANEL_HI();
                    v.widgets.hovered.weak_bg_fill = theme::TERM_TAB();
                    v.widgets.hovered.bg_fill = theme::TERM_TAB();
                    v.selection.bg_fill = theme::TERM_TAB();
                    *ui.visuals_mut() = v;

                    let s = &self.sessions[i];
                    let (state, txt) = if s.is_live() || s.program.is_empty() {
                        (crate::kit::State::Good, t!("Verbunden", "Connected"))
                    } else if s.error.is_some() {
                        (crate::kit::State::Broken, t!("Fehlgeschlagen", "Failed"))
                    } else {
                        (crate::kit::State::Unknown, t!("Beendet", "Ended"))
                    };
                    ui.horizontal(|ui| crate::kit::session_state(ui, Some(state), txt));
                    ui.add_space(2.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        let b = |t: &str| egui::Button::new(RichText::new(t).small());
                        reconnect = ui.add(b(t!("Neu verbinden", "Reconnect"))).clicked();
                        popout = ui
                            .add(b(t!("Eigenes Fenster", "Own window")))
                            .on_hover_text(t!("Dieselbe Verbindung in einem eigenen Konsolenfenster öffnen", "Open the same connection in a console window of its own"))
                            .clicked();
                        if let Some(hid) = self.sessions[i].host_id {
                            if ui.add(b(t!("Dateien", "Files"))).on_hover_text(t!("Dateien dieses Hosts per SFTP übertragen", "Transfer this host's files via SFTP")).clicked() {
                                files_for = Some(hid);
                            }
                        }
                        if ui.add(b(t!("Text kopieren", "Copy text"))).on_hover_text(t!("Bildschirmtext kopieren", "Copy screen text")).clicked() {
                            ctx.copy_text(self.sessions[i].screen_text());
                            self.toast = Some((t!("Bildschirmtext kopiert", "Screen text copied").into(), ctx.input(|t| t.time) + 3.0));
                        }
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        new_snippet = ui
                            .add(egui::Button::new(RichText::new(t!("+  Snippet", "+  Snippet")).small()))
                            .clicked();
                        ui.add(
                            egui::TextEdit::singleline(&mut self.term_search)
                                .hint_text(t!("Suchen", "Search"))
                                .desired_width(ui.available_width()),
                        );
                    });
                    ui.add_space(8.0);

                    // Package picker: own snippets or one library category.
                    let mut pkgs: Vec<String> = Vec::new();
                    for s in &self.vault.snippets {
                        let g = s.group.trim().to_string();
                        if !g.is_empty() && !pkgs.contains(&g) {
                            pkgs.push(g);
                        }
                    }
                    for c in crate::library::categories() {
                        if !pkgs.iter().any(|x| x == c) {
                            pkgs.push(c.to_string());
                        }
                    }
                    let q = self.term_search.to_lowercase();
                    let mut rows: Vec<(String, String)> = Vec::new();
                    let pkg = self.term_pkg.clone();
                    let wanted = |g: &str| match &pkg {
                        None => g.is_empty(),
                        Some(p) => g == p,
                    };
                    for sn in &self.vault.snippets {
                        if (q.is_empty() && wanted(sn.group.trim()))
                            || (!q.is_empty()
                                && (sn.name.to_lowercase().contains(&q) || sn.command.to_lowercase().contains(&q)))
                        {
                            rows.push((sn.name.clone(), sn.command.clone()));
                        }
                    }
                    for (c, n, cmd) in crate::library::LIBRARY {
                        if (q.is_empty() && wanted(c))
                            || (!q.is_empty() && (n.to_lowercase().contains(&q) || cmd.to_lowercase().contains(&q)))
                        {
                            rows.push((crate::i18n::tr(n).to_string(), cmd.to_string()));
                        }
                    }
                    ui.horizontal(|ui| {
                        let title = if !q.is_empty() {
                            t!("Suchergebnis", "Search result").to_string()
                        } else {
                            self.term_pkg.as_deref().map(|p| crate::i18n::tr(p).to_string()).unwrap_or_else(|| t!("Meine Snippets", "My snippets").into())
                        };
                        ui.label(RichText::new(title).font(theme::heavy(15.5)));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            egui::ComboBox::from_id_salt("term_pkg")
                                .selected_text(RichText::new(format!("{} Snippets", rows.len())).small())
                                .width(110.0)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(self.term_pkg.is_none(), t!("Meine Snippets", "My snippets")).clicked() {
                                        self.term_pkg = None;
                                    }
                                    for p in &pkgs {
                                        if ui.selectable_label(self.term_pkg.as_ref() == Some(p), crate::i18n::tr(p)).clicked() {
                                            self.term_pkg = Some(p.clone());
                                        }
                                    }
                                });
                        });
                    });
                    ui.add_space(4.0);
                    if rows.is_empty() {
                        ui.label(
                            RichText::new(t!("Noch keine eigenen Snippets. Wählen Sie oben ein Paket aus der Bibliothek.", "No snippets of your own yet. Choose a package from the library above."))
                                .small()
                                .color(theme::TERM_DIM()),
                        );
                    }
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        for (name, cmd) in &rows {
                            let (r, resp) =
                                ui.allocate_exact_size(Vec2::new(ui.available_width(), 54.0), Sense::click());
                            let p = ui.painter();
                            if resp.hovered() {
                                p.rect_filled(r, 10.0, theme::TERM_PANEL_HI());
                            }
                            let w = r.width() - 16.0;
                            braces(p, egui::pos2(r.left() + 16.0, r.top() + 17.0), theme::TERM_DIM(), 13.0);
                            let t = fit(ui, name, FontId::proportional(15.0), w - 30.0);
                            p.text(
                                egui::pos2(r.left() + 34.0, r.top() + 17.0),
                                Align2::LEFT_CENTER,
                                t,
                                FontId::proportional(15.0),
                                theme::TERM_FG(),
                            );
                            let c = fit(ui, cmd.lines().next().unwrap_or(""), FontId::monospace(12.5), w);
                            p.text(
                                egui::pos2(r.left() + 8.0, r.top() + 39.0),
                                Align2::LEFT_CENTER,
                                c,
                                FontId::monospace(12.5),
                                theme::TERM_DIM(),
                            );
                            if resp
                                .on_hover_text(RichText::new(cmd).monospace())
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                run = Some(cmd.clone());
                            }
                        }
                    });
                });
        }
        if new_snippet {
            let id = self.vault.new_id();
            self.snippet_edit = Some(Snippet { id, ..Default::default() });
            self.go(Section::Snippets);
            return;
        }
        if let Some(hid) = files_for {
            self.open_files(&ctx, hid);
            return;
        }
        if popout {
            let (p, a) = (self.sessions[i].program.clone(), self.sessions[i].args.clone());
            self.pop_out(&ctx, &p, &a);
        }
        if let Some(cmd) = run {
            self.active = Some(i);
            self.last_session = Some(i);
            self.run_snippet(&ctx, &cmd);
        }
        let font_size = self.vault.terminal_font_size;
        crate::term::SCROLLBACK.store(
            crate::term::scrollback_rows(self.vault.scrollback_rows),
            std::sync::atomic::Ordering::Relaxed,
        );
        let focus = std::mem::take(&mut self.focus_terminal);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::TERM_BG())).show(ui, |ui| {
            if self.sessions[i].ui(ui, font_size, focus) {
                reconnect = true;
            }
        });
        if reconnect && !self.sessions[i].program.is_empty() {
            let s = &mut self.sessions[i];
            s.kill();
            s.start(&ctx);
            self.focus_terminal = true;
        }
    }

    // ── Hosts ───────────────────────────────────────────────────────────

}

impl Drop for App {
    fn drop(&mut self) {
        for child in self.tunnels.values_mut() {
            let _ = child.kill();
        }
    }
}

impl App {
    /// The hosts come from this computer: new entries in .ssh/config are taken
    /// over by themselves (checked every few seconds), then synced like any host.
    pub(crate) fn watch_ssh_config(&mut self, ctx: &egui::Context) {
        if self.demo || self.vault.no_auto_import {
            return;
        }
        let t = ctx.input(|i| i.time);
        if t < self.next_config_check {
            return;
        }
        self.next_config_check = t + 5.0;
        ctx.request_repaint_after(std::time::Duration::from_secs(5));
        let Some(path) = model::ssh_dir().map(|d| d.join("config")) else { return };
        let stamp = std::fs::metadata(&path).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        if stamp.is_none() || stamp == self.ssh_config_seen {
            return;
        }
        self.ssh_config_seen = stamp;
        let n = self.vault.import_from_ssh_config(true);
        // Remember what was seen, even when nothing new came.
        self.dirty = true;
        if n > 0 {
            self.toast(ctx, tf!("{n} neue Hosts aus .ssh/config übernommen", "{n} new hosts imported from .ssh/config"));
        }
    }
}
