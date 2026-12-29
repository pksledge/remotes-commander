//! File transfer: a two-pane browser, this PC on the left and a host on the right.
//! Each step runs the system `sftp` program in batch mode in the background, so
//! SSH aliases, keys and known hosts work exactly as in the terminal.

use eframe::egui::{self, Margin, RichText, Sense, Vec2};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};

use crate::app::{App, hidden};
use crate::model::{self, Host};
use crate::theme;
use crate::widgets::*;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: String,
}

enum Outcome {
    Listing { path: String, entries: Vec<Entry>, note: Option<String> },
    Failed(String),
}

#[derive(PartialEq)]
enum Edit {
    None,
    NewFolder(String),
    Rename(String, String),
    ConfirmDelete(String, bool),
}

pub struct Files {
    demo: bool,
    pub host_id: Option<u64>,
    remote_path: String,
    remote_entries: Vec<Entry>,
    remote_sel: Option<String>,
    remote_edit: Edit,
    busy: Option<String>,
    job: Option<Receiver<Outcome>>,
    status: Option<(String, bool)>,
    local_path: PathBuf,
    local_path_text: String,
    local_entries: Vec<Entry>,
    local_sel: Option<String>,
}

impl Files {
    pub fn new(demo: bool) -> Files {
        let start = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("C:\\"));
        let mut f = Files {
            demo,
            host_id: None,
            remote_path: String::new(),
            remote_entries: Vec::new(),
            remote_sel: None,
            remote_edit: Edit::None,
            busy: None,
            job: None,
            status: None,
            local_path_text: start.to_string_lossy().into_owned(),
            local_path: start,
            local_entries: Vec::new(),
            local_sel: None,
        };
        if demo {
            f.local_path = PathBuf::from(if cfg!(windows) { r"C:\Users\Sie\Downloads" } else { "~/Downloads" });
            f.local_path_text = f.local_path.to_string_lossy().into_owned();
            f.local_entries = demo_entries(&[
                (t!("Fotos", "Photos"), true, 0),
                ("Backups", true, 0),
                (t!("bericht.pdf", "report.pdf"), false, 482_113),
                ("nginx.conf", false, 2_311),
                ("setup.sh", false, 918),
            ]);
            f.remote_path = "/home/deploy".into();
            f.remote_entries = demo_entries(&[
                (".ssh", true, 0),
                ("app", true, 0),
                ("logs", true, 0),
                ("docker-compose.yml", false, 1_204),
                ("backup-2026-11-01.tar.gz", false, 73_400_320),
                (t!("notizen.txt", "notes.txt"), false, 5_120),
            ]);
            f.host_id = Some(1);
            f.status = Some((t!("Verbunden · 6 Einträge", "Connected · 6 entries").into(), false));
        } else {
            f.reload_local();
        }
        f
    }

    fn reload_local(&mut self) {
        let mut out = Vec::new();
        match std::fs::read_dir(&self.local_path) {
            Ok(rd) => {
                for e in rd.flatten() {
                    let Ok(meta) = e.metadata() else { continue };
                    let name = e.file_name().to_string_lossy().into_owned();
                    let modified = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| model::ago(d.as_secs()))
                        .unwrap_or_default();
                    out.push(Entry { name, is_dir: meta.is_dir(), size: meta.len(), modified });
                }
            }
            Err(e) => self.status = Some((tf!("Ordner nicht lesbar: {e}", "Folder not readable: {e}"), true)),
        }
        sort_entries(&mut out);
        self.local_entries = out;
        self.local_path_text = self.local_path.to_string_lossy().into_owned();
        if self.local_sel.as_ref().is_some_and(|s| !self.local_entries.iter().any(|e| &e.name == s)) {
            self.local_sel = None;
        }
    }

    fn set_local(&mut self, p: PathBuf) {
        self.local_path = p;
        self.local_sel = None;
        self.reload_local();
    }
}

fn demo_entries(rows: &[(&str, bool, u64)]) -> Vec<Entry> {
    rows.iter()
        .map(|(n, d, s)| Entry { name: n.to_string(), is_dir: *d, size: *s, modified: t!("vor 2 Tagen", "2 days ago").into() })
        .collect()
}

fn sort_entries(v: &mut [Entry]) {
    v.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
}

/// Quotes a path for an sftp batch line.
fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Local paths go to sftp with forward slashes.
fn ql(p: &Path) -> String {
    q(&p.to_string_lossy().replace('\\', "/"))
}

fn join_remote(dir: &str, name: &str) -> String {
    if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") }
}

fn parent_remote(dir: &str) -> String {
    let t = dir.trim_end_matches('/');
    match t.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => t[..i].to_string(),
    }
}

fn sftp_args(h: &Host) -> Vec<String> {
    // With a stored password sftp signs in like the terminal does: ssh asks this program
    // for it (askpass). The switch must stand BEFORE "-b": sftp adds
    // "BatchMode yes" for a command file, and ssh keeps the first value it is given.
    // Without a stored password nothing may ask (there is no one to answer): keys only.
    let first: &[&str] = if h.password.is_empty() {
        &["-o", "BatchMode=yes"]
    } else {
        &["-o", "BatchMode=no", "-o", "NumberOfPasswordPrompts=1", "-o", "PreferredAuthentications=publickey,password,keyboard-interactive"]
    };
    let mut a: Vec<String> = first.iter().chain(["-b", "-", "-o", "ConnectTimeout=10"].iter()).map(|s| s.to_string()).collect();
    a.extend(model::keepalive_args());
    if h.port != 0 && h.port != 22 {
        a.push("-P".into());
        a.push(h.port.to_string());
    }
    if !h.identity_file.trim().is_empty() && h.identity_file.trim() != "-" {
        a.push("-o".into());
        a.push("IdentitiesOnly=yes".into());
        a.push("-i".into());
        a.push(model::key_path(h.identity_file.trim()));
    }
    if !h.jump_host.trim().is_empty() {
        a.push("-J".into());
        a.push(h.jump_host.trim().to_string());
    }
    a.push("--".into());
    a.push(h.target());
    a
}

/// Skips `n` whitespace-separated fields and returns the rest of the line unchanged.
fn after_fields(line: &str, n: usize) -> Option<&str> {
    let mut rest = line.trim_start();
    for _ in 0..n {
        let end = rest.find(char::is_whitespace)?;
        rest = rest[end..].trim_start();
    }
    (!rest.is_empty()).then_some(rest)
}

fn parse_listing(stdout: &str) -> (String, Vec<Entry>) {
    let mut path = String::new();
    let mut entries = Vec::new();
    let mut in_ls = false;
    for line in stdout.lines() {
        if let Some(p) = line.strip_prefix("Remote working directory: ") {
            path = p.trim().to_string();
            continue;
        }
        if line.starts_with("sftp>") {
            in_ls = line.trim_start_matches("sftp>").trim_start().starts_with("ls");
            continue;
        }
        if !in_ls {
            continue;
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 9 || f[0].len() < 10 {
            continue;
        }
        let Some(mut name) = after_fields(line, 8) else { continue };
        if let Some(i) = name.find(" -> ") {
            name = &name[..i];
        }
        if name == "." || name == ".." {
            continue;
        }
        let perms = f[0];
        entries.push(Entry {
            name: name.to_string(),
            is_dir: perms.starts_with('d') || perms.starts_with('l'),
            size: f[4].parse().unwrap_or(0),
            modified: format!("{} {} {}", f[5], f[6], f[7]),
        });
    }
    sort_entries(&mut entries);
    (path, entries)
}

fn explain(stderr: &str) -> String {
    let s = stderr.trim();
    let lower = s.to_lowercase();
    if lower.contains("permission denied (") || lower.contains("too many authentication failures") {
        t!("Anmeldung abgelehnt. Entweder das SSH-Kennwort im Host eintragen (Host bearbeiten › SSH) oder einen Schlüssel einrichten (Schlüsselbund › „Auf Host installieren“).", "Login rejected. Either enter the SSH password in the host (Edit host › SSH) or set up a key (Keychain › “Install on host”).").into()
    } else if lower.contains("host key verification failed") {
        t!("Der Server ist noch nicht bekannt. Verbinden Sie sich einmal im Terminal und bestätigen Sie ihn, dann klappt es hier.", "The server is not known yet. Connect once in the terminal and confirm it, then it will work here.").into()
    } else if lower.contains("could not resolve hostname") {
        t!("Die Adresse des Hosts wurde nicht gefunden.", "The host's address was not found.").into()
    } else if lower.contains("connection refused") || lower.contains("timed out") {
        t!("Der Server antwortet nicht.", "The server is not responding.").into()
    } else if lower.contains("subsystem request failed") {
        t!("Auf diesem Server ist SFTP nicht eingeschaltet.", "SFTP is not enabled on this server.").into()
    } else if lower.contains("no such file") || lower.contains("not found") {
        tf!("Nicht gefunden: {}", "Not found: {}", s.lines().last().unwrap_or(s))
    } else if lower.contains("permission denied") {
        tf!("Keine Berechtigung: {}", "Permission denied: {}", s.lines().last().unwrap_or(s))
    } else if s.is_empty() {
        t!("Die Verbindung ist fehlgeschlagen.", "The connection failed.").into()
    } else {
        s.lines().last().unwrap_or(s).to_string()
    }
}

impl App {
    pub(crate) fn open_files(&mut self, ctx: &egui::Context, host_id: u64) {
        self.with_passwords(ctx, &[(host_id, model::Protocol::Ssh)], move |app, ctx| app.open_files_now(ctx, host_id));
    }

    fn open_files_now(&mut self, ctx: &egui::Context, host_id: u64) {
        self.section = Section::Files;
        self.active = None;
        if self.files.host_id != Some(host_id) || self.files.remote_entries.is_empty() {
            self.files.host_id = Some(host_id);
            self.files.remote_path.clear();
            self.files.remote_entries.clear();
            self.files.remote_sel = None;
            self.sftp_run(ctx, Vec::new(), t!("Verbinde …", "Connecting …"), None);
        }
    }

    /// Runs `ops` on the host, then lists the current folder again.
    fn sftp_run(&mut self, ctx: &egui::Context, ops: Vec<String>, busy: &str, note: Option<String>) {
        let Some(host) = self.files.host_id.and_then(|id| self.host_to_open(id)) else { return };
        if self.refuse_odd(ctx, &host) {
            return;
        }
        if self.files.demo {
            self.files.status = Some((t!("In der Vorschau werden keine Dateien übertragen", "No files are transferred in demo mode").into(), false));
            return;
        }
        let mut script = String::new();
        if !self.files.remote_path.is_empty() {
            script.push_str(&format!("cd {}\n", q(&self.files.remote_path)));
        }
        for op in ops {
            script.push_str(&op);
            script.push('\n');
        }
        script.push_str("pwd\nls -la\n");
        let (tx, rx) = channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            // SFTP is SSH: it takes the way SSH takes – the second address when only
            // that one answers on the SSH port. Found out here, off the window's
            // thread, and kept for a minute, so not every step knocks again.
            let mut host = host;
            host.address = crate::reach::route_remembered(&host, model::Protocol::Ssh).0;
            let args = sftp_args(&host);
            let askpass = crate::askpass::env(&host, true);
            let mut cmd = Command::new(model::ssh_program("sftp"));
            cmd.args(&args).envs(askpass.clone()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
            if let Some(home) = dirs::home_dir() {
                cmd.current_dir(home);
            }
            hidden(&mut cmd);
            let outcome = match cmd.spawn() {
                Err(e) => Outcome::Failed(tf!("sftp konnte nicht gestartet werden: {e}", "sftp could not be started: {e}")),
                Ok(mut child) => {
                    if let Some(mut stdin) = child.stdin.take() {
                        use std::io::Write;
                        let _ = stdin.write_all(script.as_bytes());
                    }
                    match child.wait_with_output() {
                        Err(e) => Outcome::Failed(e.to_string()),
                        Ok(out) => {
                            let stdout = String::from_utf8_lossy(&out.stdout);
                            if out.status.success() {
                                let (path, entries) = parse_listing(&stdout);
                                Outcome::Listing { path, entries, note }
                            } else {
                                Outcome::Failed(explain(&String::from_utf8_lossy(&out.stderr)))
                            }
                        }
                    }
                }
            };
            crate::askpass::end(&askpass);
            let _ = tx.send(outcome);
            ctx2.request_repaint();
        });
        self.files.job = Some(rx);
        self.files.busy = Some(busy.to_string());
        self.files.status = None;
    }

    fn poll_files(&mut self) {
        let Some(rx) = &self.files.job else { return };
        let Ok(outcome) = rx.try_recv() else { return };
        self.files.job = None;
        self.files.busy = None;
        match outcome {
            Outcome::Listing { path, entries, note } => {
                self.files.remote_path = path;
                let n = entries.len();
                self.files.remote_entries = entries;
                if self.files.remote_sel.as_ref().is_some_and(|s| !self.files.remote_entries.iter().any(|e| &e.name == s)) {
                    self.files.remote_sel = None;
                }
                self.files.status = Some((note.unwrap_or_else(|| tf!("Verbunden · {n} Einträge", "Connected · {n} entries")), false));
                self.files.reload_local();
            }
            Outcome::Failed(msg) => self.files.status = Some((msg, true)),
        }
    }

    fn upload(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let names: Vec<String> =
            paths.iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
        let ops = paths.iter().map(|p| if p.is_dir() { format!("put -r {}", ql(p)) } else { format!("put {}", ql(p)) }).collect();
        let note = tf!("Hochgeladen: {}", "Uploaded: {}", names.join(", "));
        self.sftp_run(ctx, ops, t!("Lade hoch …", "Uploading …"), Some(note));
    }

    pub(crate) fn files_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.poll_files();
        if self.files.busy.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        // Header: host picker.
        let hosts: Vec<(u64, String)> =
            self.vault.hosts.iter().map(|h| (h.id, h.display_name().to_string())).collect();
        let mut pick = None;
        ui.horizontal(|ui| {
            ui.heading(t!("Dateien", "Files"));
            ui.add_space(12.0);
            let sel = self
                .files
                .host_id
                .and_then(|id| hosts.iter().find(|h| h.0 == id))
                .map(|h| h.1.clone())
                .unwrap_or_else(|| t!("Host wählen", "Choose host").into());
            egui::ComboBox::from_id_salt("sftp_host").selected_text(sel).width(220.0).show_ui(ui, |ui| {
                for (id, name) in &hosts {
                    if ui.selectable_label(self.files.host_id == Some(*id), name).clicked() {
                        pick = Some(*id);
                    }
                }
            });
            if let Some(b) = &self.files.busy {
                ui.spinner();
                ui.label(RichText::new(b).color(theme::TEXT_DIM()));
            } else if let Some((msg, err)) = &self.files.status {
                crate::kit::state_line(ui, if *err { crate::kit::State::Attention } else { crate::kit::State::Good }, msg);
            }
        });
        if let Some(id) = pick {
            self.files.host_id = None;
            self.open_files(&ctx, id);
        }
        // The same host's other ways to move files: RustDesk's and TeamViewer's own
        // file transfer, each in a window of its own.
        let others = self.files.host_id.and_then(|id| self.vault.host(id)).map(|h| (h.id, h.rustdesk, h.teamviewer));
        if let Some((id, rd, tv)) = others.filter(|o| o.1 || o.2) {
            ui.horizontal(|ui| {
                ui.label(RichText::new(t!("Auch für diesen Host:", "Also for this host:")).color(theme::TEXT_DIM()));
                if rd && ui.button(t!("RustDesk-Dateien", "RustDesk files")).on_hover_text(t!("RustDesks Dateiübertragung in einem eigenen Fenster", "RustDesk's file transfer in a separate window")).clicked() {
                    self.connect_rustdesk(&ctx, id, true, true);
                }
                if tv && ui.button(t!("TeamViewer-Dateien", "TeamViewer files")).on_hover_text(t!("TeamViewers Dateiübertragung in einem eigenen Fenster", "TeamViewer's file transfer in a separate window")).clicked() {
                    self.connect_teamviewer(&ctx, id, true, true);
                }
            });
        }
        ui.label(RichText::new(tf!("Doppelklick öffnet Ordner. Dateien können Sie auch aus dem {} auf das Fenster ziehen.", "Double-click opens folders. You can also drag files from the {} onto the window.", crate::kit::file_manager())).small().color(theme::TEXT_DIM()));
        ui.add_space(10.0);

        // Files dropped from Explorer go to the host's current folder.
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if !dropped.is_empty() && self.files.host_id.is_some() && self.files.busy.is_none() {
            self.upload(&ctx, dropped);
        }

        let host_name = self.files.host_id.and_then(|id| self.vault.host(id)).map(|h| h.display_name().to_string()).unwrap_or_else(|| "Host".into());
        let connected = self.files.host_id.is_some() && !self.files.remote_path.is_empty();
        let busy = self.files.busy.is_some();
        let w = (ui.available_width() - 16.0) / 2.0;
        let h = ui.available_height();
        let mut local_act: Option<&str> = None;
        let mut remote_act: Option<&str> = None;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            // ── This PC ──
            pane(ui, w, h, |ui| {
                crate::kit::eyebrow(ui, t!("Dieser Rechner", "This computer"));
                ui.horizontal_wrapped(|ui| {
                    let can = connected && !busy && self.files.local_sel.is_some();
                    if ui.add_enabled(can, accent_btn(t!("Hochladen  →", "Upload  →"))).on_hover_text(t!("Ausgewähltes zum Host übertragen", "Transfer selection to the host")).clicked() {
                        local_act = Some("upload");
                    }
                    if ui.button(tf!("Im {} öffnen", "Open in {}", crate::kit::file_manager())).clicked() {
                        local_act = Some("explorer");
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("↑").on_hover_text(t!("Übergeordneter Ordner", "Parent folder")).clicked() {
                        local_act = Some("up");
                    }
                    let r = ui.add(egui::TextEdit::singleline(&mut self.files.local_path_text).desired_width(ui.available_width() - 4.0));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        local_act = Some("goto");
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for (label, dir) in [
                        ("Downloads", dirs::download_dir()),
                        (t!("Dokumente", "Documents"), dirs::document_dir()),
                        ("Desktop", dirs::desktop_dir()),
                        (t!("Persönlich", "Personal"), dirs::home_dir()),
                    ] {
                        if let Some(d) = dir {
                            if ui.small_button(label).clicked() && !self.files.demo {
                                self.files.set_local(d);
                            }
                        }
                    }
                });
                ui.add_space(4.0);
                let entries = self.files.local_entries.clone();
                if let Some(open) = list(ui, "local", &entries, &mut self.files.local_sel) {
                    if !self.files.demo {
                        let p = self.files.local_path.join(open);
                        self.files.set_local(p);
                    }
                }
            });
            // ── Host ──
            pane(ui, w, h, |ui| {
                crate::kit::eyebrow(ui, &host_name);
                ui.horizontal_wrapped(|ui| {
                    let can = connected && !busy && self.files.remote_sel.is_some();
                    if ui.add_enabled(can, accent_btn(t!("←  Herunterladen", "←  Download"))).on_hover_text(t!("Ausgewähltes in den linken Ordner übertragen", "Transfer selection to the left folder")).clicked() {
                        remote_act = Some("download");
                    }
                    if ui.add_enabled(connected && !busy, egui::Button::new(t!("Neuer Ordner", "New folder"))).clicked() {
                        remote_act = Some("mkdir");
                    }
                    if ui.add_enabled(can, egui::Button::new(t!("Umbenennen", "Rename"))).clicked() {
                        remote_act = Some("rename");
                    }
                    if ui.add_enabled(can, egui::Button::new(RichText::new(t!("Löschen", "Delete")).color(theme::DANGER_TEXT()))).clicked() {
                        remote_act = Some("delete");
                    }
                    if ui.add_enabled(self.files.host_id.is_some() && !busy, egui::Button::new(t!("Neu laden", "Reload"))).clicked() {
                        remote_act = Some("reload");
                    }
                });
                ui.horizontal(|ui| {
                    if ui.add_enabled(connected && !busy, egui::Button::new("↑")).on_hover_text(t!("Übergeordneter Ordner", "Parent folder")).clicked() {
                        remote_act = Some("up");
                    }
                    let shown = if self.files.remote_path.is_empty() { "—".to_string() } else { self.files.remote_path.clone() };
                    ui.label(RichText::new(shown).monospace());
                });
                // Inline prompts for new folder, rename and delete.
                let mut close_edit = false;
                let mut commit: Option<Vec<String>> = None;
                match &mut self.files.remote_edit {
                    Edit::None => {}
                    Edit::NewFolder(name) => {
                        ui.horizontal(|ui| {
                            ui.label(t!("Ordnername", "Folder name"));
                            ui.add(egui::TextEdit::singleline(name).desired_width(200.0));
                            if ui.add_enabled(!name.trim().is_empty(), accent_btn(t!("Anlegen", "Create"))).clicked() {
                                commit = Some(vec![format!("mkdir {}", q(name.trim()))]);
                            }
                            close_edit |= ui.button(t!("Abbrechen", "Cancel")).clicked();
                        });
                    }
                    Edit::Rename(from, to) => {
                        ui.horizontal(|ui| {
                            ui.label(t!("Neuer Name", "New name"));
                            ui.add(egui::TextEdit::singleline(to).desired_width(200.0));
                            if ui.add_enabled(!to.trim().is_empty() && to.trim() != from, accent_btn(t!("Umbenennen", "Rename"))).clicked() {
                                commit = Some(vec![format!("rename {} {}", q(from), q(to.trim()))]);
                            }
                            close_edit |= ui.button(t!("Abbrechen", "Cancel")).clicked();
                        });
                    }
                    Edit::ConfirmDelete(name, is_dir) => {
                        ui.horizontal(|ui| {
                            let what = if *is_dir { t!("Ordner", "Folder") } else { t!("Datei", "File") };
                            ui.label(RichText::new(tf!("{what} „{name}“ auf dem Host löschen?", "Delete {what} “{name}” on the host?")).color(theme::WARN()));
                            if crate::kit::danger_button(ui, t!("Löschen", "Delete")).clicked() {
                                let cmd = if *is_dir { "rmdir" } else { "rm" };
                                commit = Some(vec![format!("{cmd} {}", q(name))]);
                            }
                            close_edit |= ui.button(t!("Abbrechen", "Cancel")).clicked();
                        });
                        if *is_dir {
                            ui.label(RichText::new(t!("Ordner lassen sich nur löschen, wenn sie leer sind.", "Folders can only be deleted when they are empty.")).small().color(theme::TEXT_DIM()));
                        }
                    }
                }
                if let Some(ops) = commit {
                    self.files.remote_edit = Edit::None;
                    self.sftp_run(&ctx, ops, t!("Arbeite …", "Working …"), None);
                } else if close_edit {
                    self.files.remote_edit = Edit::None;
                }
                ui.add_space(4.0);
                if self.files.host_id.is_none() {
                    empty_state(ui, t!("Kein Host gewählt", "No host selected"), t!("Wählen Sie oben einen Host oder öffnen Sie „Dateien“ aus einem Terminal.", "Choose a host above or open “Files” from a terminal."));
                } else if !connected && !busy {
                    empty_state(ui, t!("Nicht verbunden", "Not connected"), t!("Mit „Neu laden“ erneut versuchen.", "Try again with “Reload”."));
                } else {
                    let entries = self.files.remote_entries.clone();
                    if let Some(open) = list(ui, "remote", &entries, &mut self.files.remote_sel) {
                        if !busy {
                            self.files.remote_path = join_remote(&self.files.remote_path, &open);
                            self.files.remote_sel = None;
                            self.sftp_run(&ctx, Vec::new(), t!("Öffne …", "Opening …"), None);
                        }
                    }
                }
            });
        });

        match local_act {
            Some("up") => {
                if let Some(p) = self.files.local_path.parent().map(Path::to_path_buf) {
                    self.files.set_local(p);
                }
            }
            Some("goto") => {
                let p = PathBuf::from(self.files.local_path_text.trim());
                if p.is_dir() {
                    self.files.set_local(p);
                } else {
                    self.files.status = Some((t!("Diesen Ordner gibt es nicht.", "That folder doesn't exist.").into(), true));
                }
            }
            Some("explorer") => {
                model::open_folder(&self.files.local_path);
            }
            Some("upload") => {
                if let Some(name) = self.files.local_sel.clone() {
                    let p = self.files.local_path.join(name);
                    self.upload(&ctx, vec![p]);
                }
            }
            _ => {}
        }
        let sel = self.files.remote_sel.clone();
        let sel_dir = sel.as_ref().and_then(|s| self.files.remote_entries.iter().find(|e| &e.name == s)).map(|e| e.is_dir);
        match remote_act {
            Some("reload") => {
                if self.files.remote_path.is_empty() {
                    if let Some(id) = self.files.host_id {
                        self.files.host_id = None;
                        self.open_files(&ctx, id);
                    }
                } else {
                    self.sftp_run(&ctx, Vec::new(), t!("Lade …", "Loading …"), None);
                }
            }
            Some("up") => {
                self.files.remote_path = parent_remote(&self.files.remote_path);
                self.files.remote_sel = None;
                self.sftp_run(&ctx, Vec::new(), t!("Öffne …", "Opening …"), None);
            }
            Some("mkdir") => self.files.remote_edit = Edit::NewFolder(String::new()),
            Some("rename") => {
                if let Some(s) = sel {
                    self.files.remote_edit = Edit::Rename(s.clone(), s);
                }
            }
            Some("delete") => {
                if let Some(s) = sel {
                    self.files.remote_edit = Edit::ConfirmDelete(s, sel_dir.unwrap_or(false));
                }
            }
            Some("download") => {
                if let Some(s) = sel {
                    let get = if sel_dir.unwrap_or(false) { "get -r" } else { "get" };
                    let ops = vec![format!("lcd {}", ql(&self.files.local_path)), format!("{get} {}", q(&s))];
                    self.sftp_run(&ctx, ops, t!("Lade herunter …", "Downloading …"), Some(tf!("Heruntergeladen: {s}", "Downloaded: {s}")));
                }
            }
            _ => {}
        }
    }
}

fn pane(ui: &mut egui::Ui, w: f32, h: f32, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(theme::SURFACE())
        .stroke(egui::Stroke::new(1.0, theme::BORDER()))
        .corner_radius(12)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(w - 24.0);
            ui.set_height(h - 24.0);
            ui.vertical(|ui| add(ui));
        });
}

/// The file list of a pane. Returns the folder name that was double-clicked.
fn list(ui: &mut egui::Ui, id: &str, entries: &[Entry], sel: &mut Option<String>) -> Option<String> {
    let mut open = None;
    if entries.is_empty() {
        ui.label(RichText::new(t!("Leerer Ordner", "Empty folder")).color(theme::TEXT_DIM()));
        return None;
    }
    egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
        for e in entries {
            let selected = sel.as_deref() == Some(e.name.as_str());
            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::click());
            let p = ui.painter();
            if selected {
                p.rect_filled(r, 8.0, theme::ACCENT_DARK());
            } else if resp.hovered() {
                p.rect_filled(r, 8.0, theme::SURFACE_HI());
            }
            let icon_c = if e.is_dir { theme::SYMBOL() } else { theme::UNKNOWN() };
            let ic = egui::Pos2::new(r.left() + 16.0, r.center().y);
            if e.is_dir {
                let body = egui::Rect::from_center_size(ic + Vec2::new(0.0, 1.0), Vec2::new(16.0, 11.0));
                p.rect_filled(body, 2.0, icon_c);
                p.rect_filled(egui::Rect::from_min_size(body.min - Vec2::new(0.0, 3.0), Vec2::new(7.0, 4.0)), 1.5, icon_c);
            } else {
                let page = egui::Rect::from_center_size(ic, Vec2::new(11.0, 14.0));
                p.rect_stroke(page, 1.5, (1.4, icon_c), egui::StrokeKind::Middle);
            }
            let font = egui::FontId::proportional(16.0);
            let size_text = if e.is_dir { String::new() } else { human_size(e.size) };
            let right = format!("{size_text}   {}", e.modified);
            let gr = p.layout_no_wrap(right, egui::FontId::proportional(14.0), theme::TEXT_DIM());
            let name_w = r.width() - 44.0 - gr.size().x - 12.0;
            let clip = egui::Rect::from_min_size(egui::Pos2::new(r.left() + 32.0, r.top()), Vec2::new(name_w.max(40.0), r.height()));
            ui.painter_at(clip).text(egui::Pos2::new(clip.left(), r.center().y), egui::Align2::LEFT_CENTER, &e.name, font, theme::TEXT());
            p.galley(egui::Pos2::new(r.right() - 10.0 - gr.size().x, r.center().y - gr.size().y / 2.0), gr, theme::TEXT_DIM());
            if resp.clicked() {
                *sel = Some(e.name.clone());
            }
            if resp.double_clicked() && e.is_dir {
                open = Some(e.name.clone());
            }
        }
    });
    open
}

fn human_size(b: u64) -> String {
    let b = b as f64;
    if b < 1024.0 {
        format!("{b:.0} B")
    } else if b < 1024.0 * 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", b / 1024.0 / 1024.0)
    } else {
        format!("{:.1} GB", b / 1024.0 / 1024.0 / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sftp_listing() {
        let out = "sftp> pwd\nRemote working directory: /home/me\nsftp> ls -la\n\
drwxr-xr-x    5 me       me           4096 Nov  4 10:00 .\n\
drwxr-xr-x    3 root     root         4096 Jan  1  2025 ..\n\
-rw-r--r--    1 me       me            220 Nov  4 10:00 my file.txt\n\
lrwxrwxrwx    1 me       me              9 Nov  4 10:00 data -> /srv/data\n";
        let (path, e) = parse_listing(out);
        assert_eq!(path, "/home/me");
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].name, "data");
        assert!(e[0].is_dir);
        assert_eq!(e[1].name, "my file.txt");
        assert_eq!(e[1].size, 220);
    }

    #[test]
    fn remote_paths() {
        assert_eq!(parent_remote("/home/me"), "/home");
        assert_eq!(parent_remote("/home"), "/");
        assert_eq!(join_remote("/", "etc"), "/etc");
        assert_eq!(q(r#"a "b""#), r#""a \"b\"""#);
    }
}
