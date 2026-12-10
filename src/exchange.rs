//! Encrypted export and import of all app data (hosts, snippets, rules, settings,
//! history) and, if wanted, the SSH key pairs. The heavy password step runs in the
//! background; the dialogs are shown from Settings › Daten.

use eframe::egui::{self, RichText};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

use crate::app::App;
use crate::crypto::{self, Contents, KeyFile};
use crate::model::{self, Vault};
use crate::theme;
use crate::widgets::*;

pub enum Dialog {
    Export { pw1: String, pw2: String, with_keys: bool, with_config: bool },
    Import { path: PathBuf, text: String, pw: String, replace: bool },
}

pub enum Done {
    Exported(PathBuf),
    Decrypted(Box<Contents>, bool),
    Failed(String),
}

#[derive(Default)]
pub struct Exchange {
    pub dialog: Option<Dialog>,
    pub job: Option<(String, Receiver<Done>)>,
}

impl App {
    pub(crate) fn exchange_start_export(&mut self) {
        self.exchange.dialog = Some(Dialog::Export { pw1: String::new(), pw2: String::new(), with_keys: true, with_config: true });
    }

    pub(crate) fn exchange_start_import(&mut self, ctx: &egui::Context) {
        let start = model::last_backup()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .filter(|d| d.is_dir())
            .unwrap_or_else(model::backup_dir);
        let Some(path) = rfd::FileDialog::new()
            .set_title(t!("Backup öffnen", "Open backup"))
            .set_directory(&start)
            .add_filter("Remotes-Commander-Backup", &[crypto::EXTENSION])
            .pick_file()
        else {
            return;
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                model::remember_backup(&path);
                self.exchange.dialog = Some(Dialog::Import { path, text, pw: String::new(), replace: false })
            }
            Err(e) => self.toast(ctx, tf!("Datei konnte nicht gelesen werden: {e}", "File could not be read: {e}")),
        }
    }

    fn exchange_job(&mut self, ctx: &egui::Context, what: &str, job: impl FnOnce() -> Done + Send + 'static) {
        let (tx, rx) = channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            c.request_repaint();
        });
        self.exchange.job = Some((what.to_string(), rx));
    }

    pub(crate) fn export_keys(&self) -> Vec<KeyFile> {
        self.keys
            .iter()
            .filter_map(|k| {
                Some(KeyFile {
                    name: k.name.clone(),
                    private: std::fs::read_to_string(&k.path).ok()?,
                    public: k.public.clone(),
                })
            })
            .collect()
    }

    /// The first sync after an earlier version: that one shared every key in .ssh. This
    /// is written down as it was, so nothing changes by itself – from now on a key is
    /// shared because it is on the list, not because it lies in the folder.
    pub(crate) fn shared_keys_migrate(&mut self) {
        if self.vault.shared_keys.is_some() {
            return;
        }
        let all: Vec<String> = self.keys.iter().map(|k| crate::keymarks::fingerprint(&k.public)).filter(|f| !f.is_empty()).collect();
        self.vault.shared_keys = Some(all);
        self.dirty = true;
    }

    pub(crate) fn key_is_shared(&self, fingerprint: &str) -> bool {
        self.vault.shared_keys.as_ref().is_some_and(|s| s.iter().any(|f| f == fingerprint))
    }

    /// The keys this device gives to the others: the ones on its list, without those a
    /// mark keeps back (retired, or staying on one device).
    pub(crate) fn export_shared_keys(&self, device_id: &str) -> Vec<KeyFile> {
        self.keys
            .iter()
            .filter(|k| {
                let fp = crate::keymarks::fingerprint(&k.public);
                self.key_is_shared(&fp) && crate::keymarks::verdict(&self.vault.key_marks, &fp, device_id) == crate::keymarks::Verdict::Free
            })
            .filter_map(|k| Some(KeyFile { name: k.name.clone(), private: std::fs::read_to_string(&k.path).ok()?, public: k.public.clone() }))
            .collect()
    }

    /// Does what the marks say on this device: key pairs that are retired or belong to
    /// another device leave the folder .ssh. Returns their names.
    pub(crate) fn follow_key_marks(&mut self) -> Vec<String> {
        // The preview never touches the real folder; a folder named for it is fair game.
        if self.vault.key_marks.is_empty() || (self.demo && std::env::var_os("RC_SSH_DIR").is_none()) {
            return Vec::new();
        }
        let Some(dir) = model::ssh_dir() else { return Vec::new() };
        let (device, _) = crate::sync::this_device();
        let removed = crate::keymarks::remove_here(&dir, &self.vault.key_marks, &device);
        // What a mark keeps back is no longer on this device's list either.
        let marks = self.vault.key_marks.clone();
        if let Some(shared) = self.vault.shared_keys.as_mut() {
            let before = shared.len();
            shared.retain(|f| crate::keymarks::verdict(&marks, f, &device) == crate::keymarks::Verdict::Free);
            if shared.len() != before {
                self.dirty = true;
            }
        }
        if !removed.is_empty() {
            self.reload_keys();
        }
        removed
    }

    /// The keys that came from the shared storage are shared: they show as such here.
    pub(crate) fn note_shared(&mut self, keys: &[KeyFile]) {
        let shared = self.vault.shared_keys.get_or_insert_with(Vec::new);
        let mut changed = false;
        for fp in keys.iter().map(|k| crate::keymarks::fingerprint(&k.public)).filter(|f| !f.is_empty()) {
            if !shared.contains(&fp) {
                shared.push(fp);
                changed = true;
            }
        }
        if changed {
            self.dirty = true;
        }
    }

    /// "Mit meinen Geräten teilen" / "Nicht mehr teilen" for a key of this device. Not
    /// sharing any more makes this device the key's home: it stays here, the other
    /// devices remove their copy.
    pub(crate) fn share_key(&mut self, name: &str, fingerprint: &str, on: bool) {
        let (device, device_name) = crate::sync::this_device();
        let shared = self.vault.shared_keys.get_or_insert_with(Vec::new);
        shared.retain(|f| f != fingerprint);
        if on {
            shared.push(fingerprint.to_string());
        }
        let marked = self.vault.key_marks.iter().any(|m| m.fingerprint == fingerprint);
        // Sharing a key that was never marked needs no mark; taking a mark back does.
        // Without the sync set up this device has no id to be the key's home with: then
        // only its own list changes.
        if (!on && !device.is_empty()) || (on && marked) {
            crate::keymarks::set(
                &mut self.vault.key_marks,
                crate::keymarks::KeyMark {
                    fingerprint: fingerprint.to_string(),
                    name: name.to_string(),
                    state: if on { crate::keymarks::SHARED } else { crate::keymarks::LOCAL }.to_string(),
                    home: if on { String::new() } else { device },
                    at: model::now(),
                    by: device_name,
                },
            );
        }
        self.dirty = true;
    }

    /// Marks keys as retired (fingerprint, name) and removes them here at once.
    /// Returns the names of the key pairs that left the folder .ssh.
    pub(crate) fn retire_keys(&mut self, keys: &[(String, String)]) -> Vec<String> {
        let (_, device_name) = crate::sync::this_device();
        for (fingerprint, name) in keys {
            // The name the key has on this device, if it is here.
            let name = self
                .keys
                .iter()
                .find(|k| crate::keymarks::fingerprint(&k.public) == *fingerprint)
                .map(|k| k.name.clone())
                .unwrap_or_else(|| name.clone());
            crate::keymarks::set(
                &mut self.vault.key_marks,
                crate::keymarks::KeyMark {
                    fingerprint: fingerprint.clone(),
                    name,
                    state: crate::keymarks::RETIRED.to_string(),
                    home: String::new(),
                    at: model::now(),
                    by: device_name.clone(),
                },
            );
        }
        self.dirty = true;
        self.follow_key_marks()
    }

    /// Writes imported key pairs into ~/.ssh without ever overwriting one. A retired
    /// key is not taken in again, wherever it comes from (the sync, a backup).
    pub(crate) fn import_keys(&mut self, keys: &[KeyFile]) -> usize {
        let Some(dir) = model::ssh_dir() else { return 0 };
        let keys: Vec<KeyFile> = keys
            .iter()
            .filter(|k| crate::keymarks::verdict(&self.vault.key_marks, &crate::keymarks::fingerprint(&k.public), "") != crate::keymarks::Verdict::Retired)
            .cloned()
            .collect();
        let keys = &keys[..];
        let _ = std::fs::create_dir_all(&dir);
        let mut written = 0;
        // The same key under another file name is not written a second time.
        let existing: Vec<String> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_none_or(|x| x != "pub"))
            .filter(|e| e.metadata().map(|m| m.is_file() && m.len() < 64 * 1024).unwrap_or(false))
            .filter_map(|e| std::fs::read_to_string(e.path()).ok())
            .map(|s| s.trim().to_string())
            .collect();
        for k in keys {
            let base: String = k.name.chars().filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c)).collect();
            if base.is_empty() || existing.iter().any(|e| *e == k.private.trim()) {
                continue;
            }
            let mut name = base.clone();
            let mut n = 1;
            loop {
                let p = dir.join(&name);
                match std::fs::read_to_string(&p) {
                    Ok(existing) if existing.trim() == k.private.trim() => break,
                    Ok(_) => {
                        name = format!("{base}_import{}", if n == 1 { String::new() } else { n.to_string() });
                        n += 1;
                    }
                    Err(_) => {
                        if std::fs::write(&p, &k.private).is_ok() {
                            let public = Some(k.public.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .or_else(|| crate::keyguard::public_of(&p));
                            if let Some(public) = public {
                                let _ = std::fs::write(dir.join(format!("{name}.pub")), format!("{public}\n"));
                            }
                            written += 1;
                        }
                        break;
                    }
                }
            }
        }
        if written > 0 {
            self.reload_keys();
        }
        written
    }

    /// Brings in ~/.ssh/config and known_hosts from a backup without losing anything:
    /// Host blocks that don't exist yet are appended (the old file is kept as config.bak),
    /// known servers that are missing are added. Returns (host blocks, known servers) added.
    pub(crate) fn import_ssh_files(&mut self, config: Option<&str>, known: Option<&str>) -> (usize, usize) {
        let Some(dir) = model::ssh_dir() else { return (0, 0) };
        let _ = std::fs::create_dir_all(&dir);
        let mut blocks_added = 0;
        if let Some(incoming) = config.filter(|c| !c.trim().is_empty()) {
            let path = dir.join("config");
            match std::fs::read_to_string(&path) {
                Err(_) => {
                    if std::fs::write(&path, incoming).is_ok() {
                        blocks_added = config_blocks(incoming).iter().filter(|b| !b.0.is_empty()).count();
                    }
                }
                Ok(existing) => {
                    let (out, n) = merge_config(&existing, incoming);
                    if n > 0 {
                        let _ = std::fs::write(dir.join("config.bak"), &existing);
                        if std::fs::write(&path, out).is_ok() {
                            blocks_added = n;
                        }
                    }
                }
            }
        }
        let mut known_added = 0;
        if let Some(incoming) = known {
            let path = dir.join("known_hosts");
            let existing = std::fs::read_to_string(&path).unwrap_or_default();
            let have: std::collections::HashSet<&str> = existing.lines().map(str::trim).collect();
            let mut out = existing.clone();
            for line in incoming.lines().map(str::trim) {
                if line.is_empty() || line.starts_with('#') || have.contains(line) {
                    continue;
                }
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(line);
                out.push('\n');
                known_added += 1;
            }
            if known_added > 0 && std::fs::write(&path, out).is_err() {
                known_added = 0;
            }
        }
        if known_added > 0 {
            self.reload_known();
        }
        (blocks_added, known_added)
    }

    /// Adds what's new from an imported vault; returns (hosts, snippets, rules) added.
    fn merge_vault(&mut self, other: Vault) -> (usize, usize, usize) {
        let mut ids: HashMap<u64, u64> = HashMap::new();
        let mut added = (0, 0, 0);
        for mut h in other.hosts {
            let same = self.vault.hosts.iter().find(|e| {
                e.address.eq_ignore_ascii_case(&h.address) && e.username == h.username && e.port == h.port
            });
            match same {
                Some(e) => {
                    ids.insert(h.id, e.id);
                }
                None => {
                    let id = self.vault.new_id();
                    ids.insert(h.id, id);
                    h.id = id;
                    self.vault.hosts.push(h);
                    added.0 += 1;
                }
            }
        }
        for mut s in other.snippets {
            if self.vault.snippets.iter().any(|e| e.command == s.command && e.name == s.name) {
                continue;
            }
            s.id = self.vault.new_id();
            self.vault.snippets.push(s);
            added.1 += 1;
        }
        for mut f in other.forwards {
            let host_id = ids.get(&f.host_id).copied().unwrap_or(0);
            if self.vault.forwards.iter().any(|e| e.label == f.label && e.bind_port == f.bind_port) {
                continue;
            }
            f.id = self.vault.new_id();
            f.host_id = host_id;
            self.vault.forwards.push(f);
            added.2 += 1;
        }
        added
    }

    fn exchange_poll(&mut self, ctx: &egui::Context) {
        let Some((_, rx)) = &self.exchange.job else { return };
        let Ok(done) = rx.try_recv() else { return };
        self.exchange.job = None;
        match done {
            Done::Exported(path) => {
                self.exchange.dialog = None;
                model::remember_backup(&path);
                self.toast(ctx, tf!("Backup gespeichert: {}", "Backup saved: {}", path.display()));
            }
            Done::Failed(e) => self.toast(ctx, e),
            Done::Decrypted(contents, replace) => {
                self.exchange.dialog = None;
                let keys = self.import_keys(&contents.keys);
                let (cfg, known) = self.import_ssh_files(contents.ssh_config.as_deref(), contents.known_hosts.as_deref());
                let ssh_note = match (cfg, known) {
                    (0, 0) => String::new(),
                    (c, k) => tf!(", {c} Einträge in der SSH-Konfiguration, {k} bekannte Server", ", {c} entries in the SSH config, {k} known servers"),
                };
                let msg = if replace {
                    let mut v = contents.vault;
                    let max = v.hosts.iter().map(|h| h.id)
                        .chain(v.snippets.iter().map(|s| s.id))
                        .chain(v.forwards.iter().map(|f| f.id))
                        .max()
                        .unwrap_or(0);
                    v.next_id = v.next_id.max(max);
                    let (h, s) = (v.hosts.len(), v.snippets.len());
                    self.vault = v;
                    self.apply_settings(ctx);
                    tf!("Backup eingelesen und ersetzt: {h} Hosts, {s} Snippets, {keys} Schlüssel{ssh_note}", "Backup imported and replaced: {h} hosts, {s} snippets, {keys} keys{ssh_note}")
                } else {
                    let (h, s, f) = self.merge_vault(contents.vault);
                    tf!("Backup eingelesen: {h} Hosts, {s} Snippets, {f} Regeln, {keys} Schlüssel neu{ssh_note}", "Backup imported: {h} hosts, {s} snippets, {f} rules, {keys} new keys{ssh_note}")
                };
                self.selected = None;
                self.editor = None;
                self.dirty = true;
                self.toast(ctx, msg);
            }
        }
    }

    pub(crate) fn exchange_ui(&mut self, ctx: &egui::Context) {
        self.exchange_poll(ctx);
        let busy = self.exchange.job.as_ref().map(|j| j.0.clone());
        if busy.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        let Some(dialog) = &mut self.exchange.dialog else { return };
        let mut close = false;
        let mut go = false;
        egui::Modal::new(egui::Id::unique("exchange")).show(ctx, |ui| {
            ui.set_width(440.0);
            match dialog {
                Dialog::Export { pw1, pw2, with_keys, with_config } => {
                    ui.heading(t!("Verschlüsseltes Backup erstellen", "Create encrypted backup"));
                    ui.label(
                        RichText::new(t!("Hosts, Snippets, Portweiterleitungen, Einstellungen und der Verbindungsverlauf kommen in eine Datei, die nur mit diesem Passwort zu öffnen ist. Ein anderer SSH Commander liest sie unter Einstellungen › Daten wieder ein.", "Hosts, snippets, port forwarding, settings and connection history go into a file that can only be opened with this password. Another SSH Commander reads it back in under Settings › Data."))
                            .color(theme::TEXT_DIM()),
                    );
                    ui.add_space(8.0);
                    ui.label(t!("Passwort", "Password"));
                    ui.add(egui::TextEdit::singleline(pw1).password(true).desired_width(f32::INFINITY));
                    ui.label(t!("Passwort wiederholen", "Repeat password"));
                    ui.add(egui::TextEdit::singleline(pw2).password(true).desired_width(f32::INFINITY));
                    ui.add_space(4.0);
                    ui.checkbox(with_keys, t!("SSH-Schlüssel einschließen (auch die privaten)", "Include SSH keys (including private ones)"));
                    ui.checkbox(with_config, t!("SSH-Konfiguration und bekannte Server einschließen (.ssh/config, known_hosts)", "Include SSH configuration and known servers (.ssh/config, known_hosts)"));
                    let short = pw1.chars().count() < 8;
                    let differ = pw1 != pw2;
                    let hint = if short {
                        t!("Mindestens 8 Zeichen.", "At least 8 characters.")
                    } else if differ {
                        t!("Die Passwörter stimmen nicht überein.", "The passwords do not match.")
                    } else {
                        t!("Ohne dieses Passwort lässt sich die Datei nicht mehr öffnen – gut aufbewahren.", "Without this password the file can no longer be opened – keep it safe.")
                    };
                    ui.label(RichText::new(hint).small().color(if short || differ { theme::WARN() } else { theme::TEXT_DIM() }));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if busy.is_none() && ui.add_enabled(!short && !differ, accent_btn(t!("Speichern unter …", "Save as …"))).clicked() {
                            go = true;
                        }
                        if busy.is_none() && ui.button(t!("Abbrechen", "Cancel")).clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::Import { path, pw, replace, .. } => {
                    ui.heading(t!("Backup einlesen", "Import backup"));
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    ui.label(RichText::new(name).monospace().color(theme::TEXT_DIM()));
                    ui.add_space(8.0);
                    ui.label(t!("Passwort der Datei", "File password"));
                    let r = ui.add(egui::TextEdit::singleline(pw).password(true).desired_width(f32::INFINITY));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !pw.is_empty() {
                        go = true;
                    }
                    ui.add_space(6.0);
                    ui.radio_value(replace, false, t!("Zusammenführen – nur Neues hinzufügen", "Merge – add only what is new"));
                    ui.radio_value(replace, true, t!("Ersetzen – die jetzigen Daten durch die der Datei ersetzen", "Replace – replace the current data with the file's"));
                    ui.label(
                        RichText::new(t!("Schlüssel, SSH-Konfiguration und bekannte Server werden in den Ordner .ssh übernommen – Vorhandenes wird nie überschrieben, nur ergänzt.", "Keys, SSH configuration and known servers are imported into the .ssh folder – existing items are never overwritten, only added to."))
                            .small()
                            .color(theme::TEXT_DIM()),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if busy.is_none() && ui.add_enabled(!pw.is_empty(), accent_btn(t!("Einlesen", "Import"))).clicked() {
                            go = true;
                        }
                        if busy.is_none() && ui.button(t!("Abbrechen", "Cancel")).clicked() {
                            close = true;
                        }
                    });
                }
            }
            if let Some(b) = &busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(b);
                });
            }
        });
        if close {
            self.exchange.dialog = None;
            return;
        }
        if !go || busy.is_some() {
            return;
        }
        match self.exchange.dialog.as_ref() {
            Some(Dialog::Export { pw1, with_keys, with_config, .. }) => {
                if self.demo {
                    self.toast(ctx, t!("In der Vorschau nicht verfügbar", "Not available in demo mode"));
                    return;
                }
                let dir = model::backup_dir();
                let _ = std::fs::create_dir_all(&dir);
                let Some(path) = rfd::FileDialog::new()
                    .set_title(t!("Verschlüsseltes Backup speichern", "Save encrypted backup"))
                    .set_directory(&dir)
                    .add_filter("Remotes-Commander-Backup", &[crypto::EXTENSION])
                    .set_file_name(format!("Remotes-Commander-Backup-{}.{}", today(), crypto::EXTENSION))
                    .save_file()
                else {
                    return;
                };
                let contents = Contents {
                    app: "SSH Commander".into(),
                    version: 1,
                    created: model::now(),
                    vault: self.vault.clone(),
                    keys: if *with_keys { self.export_keys() } else { Vec::new() },
                    ssh_config: with_config.then(|| read_ssh_file("config")).flatten(),
                    known_hosts: with_config.then(|| read_ssh_file("known_hosts")).flatten(),
                    sync: None,
                };
                let pw = pw1.clone();
                self.exchange_job(ctx, t!("Wird verschlüsselt …", "Encrypting …"), move || {
                    match crypto::encrypt(&contents, &pw).and_then(|t| std::fs::write(&path, t).map_err(|e| e.to_string())) {
                        Ok(()) => Done::Exported(path),
                        Err(e) => Done::Failed(tf!("Export fehlgeschlagen: {e}", "Export failed: {e}")),
                    }
                });
            }
            Some(Dialog::Import { text, pw, replace, .. }) => {
                let (text, pw, replace) = (text.clone(), pw.clone(), *replace);
                self.exchange_job(ctx, t!("Wird entschlüsselt …", "Decrypting …"), move || match crypto::decrypt(&text, &pw) {
                    Ok(c) => Done::Decrypted(Box::new(c), replace),
                    Err(e) => Done::Failed(e),
                });
            }
            None => {}
        }
    }
}

pub(crate) fn read_ssh_file(name: &str) -> Option<String> {
    std::fs::read_to_string(model::ssh_dir()?.join(name)).ok().filter(|t| !t.trim().is_empty())
}

/// Today's date as JJJJ-MM-TT, for the backup's file name.
fn today() -> String {
    day_of(model::now())
}

/// The day of a moment (Unix seconds, UTC) as JJJJ-MM-TT.
pub(crate) fn day_of(secs: u64) -> String {
    let days = (secs / 86400) as i64 + 719468;
    let era = days.div_euclid(146097);
    let doe = days - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

/// The existing config plus the incoming Host/Match blocks whose names it doesn't
/// have yet; returns the new text and how many blocks were added.
pub(crate) fn merge_config(existing: &str, incoming: &str) -> (String, usize) {
    let have: std::collections::HashSet<String> =
        config_blocks(existing).into_iter().flat_map(|b| b.0).collect();
    let mut extra = String::new();
    let mut added = 0;
    for (names, block) in config_blocks(incoming) {
        if !names.is_empty() && !names.iter().any(|n| have.contains(n)) {
            if !extra.is_empty() {
                extra.push('\n');
            }
            extra.push_str(block.trim_end());
            extra.push('\n');
            added += 1;
        }
    }
    if added == 0 {
        return (existing.to_string(), 0);
    }
    let mut out = existing.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(t!("\n# Aus SSH-Commander-Backup übernommen\n", "\n# Imported from SSH Commander backup\n"));
    out.push_str(&extra);
    (out, added)
}

/// Splits an ssh config into blocks: (lower-case host names, text). The part before
/// the first Host/Match line has no names.
fn config_blocks(text: &str) -> Vec<(Vec<String>, String)> {
    let mut out: Vec<(Vec<String>, String)> = vec![(Vec::new(), String::new())];
    for line in text.lines() {
        let trimmed = line.trim_start();
        let lower = trimmed.to_lowercase();
        let keyword = lower.split(|c: char| c.is_whitespace() || c == '=').next().unwrap_or("");
        if keyword == "host" || keyword == "match" {
            let rest = trimmed[keyword.len()..].trim_start_matches(|c: char| c.is_whitespace() || c == '=');
            let names = if keyword == "host" {
                rest.split_whitespace().map(|n| n.to_lowercase()).collect()
            } else {
                vec![format!("match {}", rest.to_lowercase())]
            };
            out.push((names, String::new()));
        }
        let block = &mut out.last_mut().unwrap().1;
        block.push_str(line);
        block.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn splits_ssh_config() {
        let b = super::config_blocks("# top\nHost a b\n  User x\nMatch host c\n  Port 2\n");
        assert_eq!(b.len(), 3);
        assert!(b[0].0.is_empty());
        assert_eq!(b[1].0, vec!["a", "b"]);
        assert!(b[1].1.contains("User x"));
        assert_eq!(b[2].0, vec!["match host c"]);
    }

    #[test]
    fn merges_only_new_hosts() {
        let existing = "Host pve\n  HostName 198.51.100.43\n";
        let incoming = "Host pve\n  HostName 10.0.0.1\nHost docker\n  HostName 198.51.100.27\n  User root\n";
        let (out, n) = super::merge_config(existing, incoming);
        assert_eq!(n, 1);
        assert!(out.starts_with(existing));
        assert!(out.contains("Host docker\n  HostName 198.51.100.27\n  User root\n"));
        assert!(!out.contains("10.0.0.1"));
        assert_eq!(super::merge_config(&out, incoming).1, 0);
    }
}
