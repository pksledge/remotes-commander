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
    /// What a file brings, before anything of it is taken in.
    Overview(Box<Overview>),
}

/// The file waiting to be taken in.
pub enum Incoming {
    Backup(Box<Contents>, bool),
    /// Hosts out of a file in the ssh-config format.
    Hosts(Vec<model::Host>),
}

pub struct Overview {
    file: Incoming,
    /// The parts of it: what it is, which ones, whether it is taken.
    parts: Vec<(Part, String, String, bool)>,
    /// Blocks for .ssh/config that can start programs or apply to other hosts too: each
    /// is agreed to on its own, whatever the settings say.
    special: Vec<(String, bool)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Data,
    Keys,
    Config,
    Known,
}

impl Overview {
    fn takes(&self, p: Part) -> bool {
        self.parts.iter().any(|(q, _, _, on)| *q == p && *on)
    }

    fn agreed(&self) -> String {
        self.special.iter().filter(|(_, on)| *on).map(|(b, _)| format!("{}\n", b.trim_end())).collect()
    }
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
    /// What could not be written into the folder .ssh, to be said.
    pub trouble: Option<String>,
    /// The last one that was said.
    told: String,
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
        model::make_ssh_dir(&dir);
        let mut written = 0;
        let mut trouble = None;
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
                        let done = model::write_private(&p, &k.private);
                        if let Err(e) = &done {
                            trouble = Some(tf!("Schlüssel „{name}“ konnte nicht gespeichert werden: {e}", "Key “{name}” could not be saved: {e}"));
                        }
                        if done.is_ok() {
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
        if trouble.is_some() {
            self.exchange.trouble = trouble;
        }
        written
    }

    /// Brings in ~/.ssh/config and known_hosts from a backup without losing anything:
    /// Host blocks that don't exist yet are appended (the old file is kept as config.bak),
    /// known servers that are missing are added. Returns (host blocks, known servers) added.
    pub(crate) fn import_ssh_files(&mut self, config: Option<&str>, known: Option<&str>) -> (usize, usize) {
        let Some(dir) = model::ssh_dir() else { return (0, 0) };
        model::make_ssh_dir(&dir);
        let mut blocks_added = 0;
        let mut trouble = None;
        if let Some(incoming) = config.filter(|c| !c.trim().is_empty()) {
            let path = dir.join("config");
            match std::fs::read_to_string(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => match model::write_private(&path, incoming) {
                    Ok(()) => blocks_added = config_blocks(incoming).iter().filter(|b| !b.0.is_empty()).count(),
                    Err(e) => trouble = Some(tf!("Die SSH-Konfiguration konnte nicht geschrieben werden: {e}", "The SSH configuration could not be written: {e}")),
                },
                // There, but not readable as text: it is not written over.
                Err(e) => trouble = Some(tf!("Die SSH-Konfiguration ist nicht lesbar und bleibt, wie sie ist: {e}", "The SSH configuration cannot be read and stays as it is: {e}")),
                Ok(existing) => {
                    let (out, n) = merge_config(&existing, incoming);
                    if n > 0 {
                        // Without the copy of the old file the new one is not written.
                        match std::fs::write(dir.join("config.bak"), &existing) {
                            Err(e) => trouble = Some(tf!("Die SSH-Konfiguration bleibt unverändert, weil sich keine Sicherung (config.bak) anlegen ließ: {e}", "The SSH configuration stays unchanged because no backup (config.bak) could be created: {e}")),
                            Ok(()) => match std::fs::write(&path, out) {
                                Ok(()) => blocks_added = n,
                                Err(e) => trouble = Some(tf!("Die SSH-Konfiguration konnte nicht geschrieben werden: {e}", "The SSH configuration could not be written: {e}")),
                            },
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
            if known_added > 0 {
                if let Err(e) = std::fs::write(&path, out) {
                    trouble = Some(tf!("Die bekannten Server konnten nicht gespeichert werden: {e}", "The known servers could not be saved: {e}"));
                    known_added = 0;
                }
            }
        }
        if known_added > 0 {
            self.reload_known();
        }
        if trouble.is_some() {
            self.exchange.trouble = trouble;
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
                    // New on this device: what Remote Desktop shares is as for any new host.
                    if h.rdp && h.rdp_share.is_none() {
                        h.rdp_share = Some(self.vault.safety.rdp_share_new);
                    }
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
                let o = self.overview_of(contents, replace);
                self.look_or_take(ctx, o);
            }
        }
    }

    /// What a decrypted backup would add here.
    fn overview_of(&self, mut c: Box<Contents>, replace: bool) -> Overview {
        let mut parts = Vec::new();
        let v = &c.vault;
        let new: Vec<&model::Host> = v
            .hosts
            .iter()
            .filter(|h| replace || !self.vault.hosts.iter().any(|e| e.address.eq_ignore_ascii_case(&h.address) && e.username == h.username && e.port == h.port))
            .collect();
        let title = if replace {
            tf!("Alle Daten ersetzen: {} Hosts, {} Snippets, {} Regeln", "Replace all data: {} hosts, {} snippets, {} rules", v.hosts.len(), v.snippets.len(), v.forwards.len())
        } else {
            tf!("Neue Hosts: {}, dazu Snippets und Regeln, die hier fehlen", "New hosts: {}, plus snippets and rules missing here", new.len())
        };
        parts.push((Part::Data, title, names(new.iter().map(|h| h.display_name().to_string())), true));
        if !c.keys.is_empty() {
            parts.push((Part::Keys, tf!("SSH-Schlüssel in den Ordner .ssh: {}", "SSH keys into the .ssh folder: {}", c.keys.len()), names(c.keys.iter().map(|k| k.name.clone())), true));
        }
        let mut special = Vec::new();
        if let Some(text) = c.ssh_config.take() {
            let (plain, odd) = sort_config(read_ssh_file("config").as_deref(), &text);
            let hosts: Vec<String> = config_blocks(&plain).into_iter().filter(|b| !b.0.is_empty()).map(|b| b.0.join(" ")).collect();
            if !hosts.is_empty() {
                parts.push((Part::Config, tf!("{} Einträge für die SSH-Konfiguration", "{} entries for the SSH configuration", hosts.len()), names(hosts.into_iter()), true));
            }
            special = odd.into_iter().map(|b| (b, false)).collect();
            c.ssh_config = Some(plain);
        }
        if let Some(text) = &c.known_hosts {
            let have = read_ssh_file("known_hosts").unwrap_or_default();
            let have: std::collections::HashSet<&str> = have.lines().map(str::trim).collect();
            let new: Vec<String> = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#') && !have.contains(l))
                .map(|l| l.split_whitespace().next().filter(|n| !n.starts_with('|')).unwrap_or(t!("(Name unkenntlich)", "(name hidden)")).to_string())
                .collect();
            if !new.is_empty() {
                let mut shown = new.clone();
                shown.dedup();
                parts.push((Part::Known, tf!("Bekannte Server: {} – ihnen vertraut SSH danach ohne Rückfrage", "Known servers: {} – SSH then trusts them without asking", new.len()), names(shown.into_iter()), true));
            }
        }
        Overview { file: Incoming::Backup(c, replace), parts, special }
    }

    /// Hosts out of a file in the ssh-config format: shown first as well.
    pub(crate) fn import_hosts_text(&mut self, ctx: &egui::Context, text: &str) {
        let hosts = self.vault.hosts_in_file(text);
        if hosts.is_empty() {
            return self.toast(ctx, t!("Keine neuen Hosts in der Datei", "No new hosts in the file"));
        }
        let what = names(hosts.iter().map(|h| if h.startup_command.is_empty() { h.display_name().to_string() } else { format!("{} ({})", h.display_name(), h.startup_command) }));
        let o = Overview { parts: vec![(Part::Data, tf!("{} neue Hosts", "{} new hosts", hosts.len()), what, true)], file: Incoming::Hosts(hosts), special: Vec::new() };
        self.look_or_take(ctx, o);
    }

    /// Shows what is coming – unless the settings say not to and nothing in it needs a yes.
    fn look_or_take(&mut self, ctx: &egui::Context, o: Overview) {
        if self.vault.safety.import_overview_off && o.special.is_empty() {
            self.exchange.dialog = None;
            self.take_in(ctx, o);
        } else {
            self.exchange.dialog = Some(Dialog::Overview(Box::new(o)));
        }
    }

    fn take_in(&mut self, ctx: &egui::Context, o: Overview) {
        let (data, keys, config, known) = (o.takes(Part::Data), o.takes(Part::Keys), o.takes(Part::Config), o.takes(Part::Known));
        let agreed = o.agreed();
        match o.file {
            Incoming::Hosts(hosts) => {
                let n = if data { self.vault.add_hosts(hosts) } else { 0 };
                self.dirty |= n > 0;
                self.toast(ctx, tf!("{n} Hosts übernommen", "{n} hosts imported"));
            }
            Incoming::Backup(contents, replace) => {
                let contents = *contents;
                let keys = if keys { self.import_keys(&contents.keys) } else { 0 };
                let mut text = contents.ssh_config.filter(|_| config).unwrap_or_default();
                text.push_str(&agreed);
                let (cfg, known) = self.import_ssh_files(Some(&text), contents.known_hosts.as_deref().filter(|_| known));
                let ssh_note = match (cfg, known) {
                    (0, 0) => String::new(),
                    (c, k) => tf!(", {c} Einträge in der SSH-Konfiguration, {k} bekannte Server", ", {c} entries in the SSH config, {k} known servers"),
                };
                let msg = if !data {
                    tf!("Backup eingelesen: {keys} Schlüssel neu{ssh_note}", "Backup imported: {keys} new keys{ssh_note}")
                } else if replace {
                    let mut v = contents.vault;
                    // What this device allows is decided here, not by a file.
                    v.safety = self.vault.safety.clone();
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
                let trouble = self.exchange.trouble.take();
                self.toast(ctx, trouble.map_or(msg.clone(), |t| format!("{msg} – {t}")));
            }
        }
    }

    pub(crate) fn exchange_ui(&mut self, ctx: &egui::Context) {
        self.exchange_poll(ctx);
        // What the sync could not write is said once, not at every round.
        if let Some(t) = self.exchange.trouble.take().filter(|t| *t != self.exchange.told) {
            self.exchange.told = t.clone();
            self.toast(ctx, t);
        }
        let busy = self.exchange.job.as_ref().map(|j| j.0.clone());
        if busy.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        let Some(dialog) = &mut self.exchange.dialog else { return };
        let mut close = false;
        let mut go = false;
        crate::kit::modal(ctx, "exchange", |ui| {
            ui.set_width(if matches!(dialog, Dialog::Overview(_)) { 560.0 } else { 440.0 });
            match dialog {
                Dialog::Export { pw1, pw2, with_keys, with_config } => {
                    ui.heading(t!("Verschlüsseltes Backup erstellen", "Create encrypted backup"));
                    ui.label(
                        RichText::new(t!("Hosts, Snippets, Portweiterleitungen, Einstellungen und der Verbindungsverlauf kommen in eine Datei, die nur mit diesem Passwort zu öffnen ist. Ein anderes Gerät liest sie unter „Sync“ wieder ein.", "Hosts, snippets, port forwarding, settings and connection history go into a file that can only be opened with this password. Another device reads it back in under “Sync”."))
                            .color(theme::TEXT_DIM()),
                    );
                    ui.add_space(8.0);
                    ui.label(t!("Passwort", "Password"));
                    ui.add(egui::TextEdit::singleline(pw1).password(true).desired_width(f32::INFINITY));
                    ui.label(t!("Passwort wiederholen", "Repeat password"));
                    ui.add(egui::TextEdit::singleline(pw2).password(true).desired_width(f32::INFINITY));
                    ui.add_space(4.0);
                    crate::kit::check(ui, with_keys, t!("SSH-Schlüssel einschließen (auch die privaten)", "Include SSH keys (including private ones)"));
                    crate::kit::check(ui, with_config, t!("SSH-Konfiguration und bekannte Server einschließen (.ssh/config, known_hosts)", "Include SSH configuration and known servers (.ssh/config, known_hosts)"));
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
                    crate::kit::radio(ui, replace, false, t!("Zusammenführen – nur Neues hinzufügen", "Merge – add only what is new"));
                    crate::kit::radio(ui, replace, true, t!("Ersetzen – die jetzigen Daten durch die der Datei ersetzen", "Replace – replace the current data with the file's"));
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
                Dialog::Overview(o) => (go, close) = overview_ui(ui, o),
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
        if matches!(self.exchange.dialog, Some(Dialog::Overview(_))) {
            if let Some(Dialog::Overview(o)) = self.exchange.dialog.take() {
                self.take_in(ctx, *o);
            }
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
            Some(Dialog::Overview(_)) | None => {}
        }
    }

    /// For the pictures: a backup with a bit of everything.
    pub(crate) fn overview_preview(&mut self) {
        let part = |p, title: String, what: &str| (p, title, what.to_string(), true);
        let o = Overview {
            file: Incoming::Hosts(Vec::new()),
            parts: vec![
                part(Part::Data, tf!("Neue Hosts: {}, dazu Snippets und Regeln, die hier fehlen", "New hosts: {}, plus snippets and rules missing here", 3), "NAS, Router, Webserver"),
                part(Part::Keys, tf!("SSH-Schlüssel in den Ordner .ssh: {}", "SSH keys into the .ssh folder: {}", 1), "id_ed25519"),
                part(Part::Known, tf!("Bekannte Server: {} – ihnen vertraut SSH danach ohne Rückfrage", "Known servers: {} – SSH then trusts them without asking", 2), "192.168.1.20, web.example.org"),
            ],
            special: vec![("Host *\n  ForwardAgent yes\n".into(), false), ("Host firma\n  HostName 10.20.0.4\n  ProxyCommand connect -S proxy.example.org:1080 %h %p\n".into(), false)],
        };
        self.exchange.dialog = Some(Dialog::Overview(Box::new(o)));
    }
}

/// (take, cancel)
fn overview_ui(ui: &mut egui::Ui, o: &mut Overview) -> (bool, bool) {
    ui.heading(t!("Das kommt dazu", "This will be added"));
    ui.label(RichText::new(t!("Noch ist nichts übernommen. Wählen Sie ab, was Sie nicht möchten.", "Nothing has been imported yet. Clear whatever you don't want.")).color(theme::TEXT_DIM()));
    ui.add_space(8.0);
    for (_, title, what, on) in &mut o.parts {
        crate::kit::check(ui, on, title.as_str());
        if !what.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(29.0);
                ui.add(egui::Label::new(RichText::new(what.as_str()).small().color(theme::TEXT_DIM())).wrap());
            });
        }
        ui.add_space(4.0);
    }
    if !o.special.is_empty() {
        ui.add_space(6.0);
        ui.label(RichText::new(t!("Einzeln bestätigen", "Confirm one by one")).font(theme::heavy(16.0)));
        ui.label(
            RichText::new(t!("Diese Einträge der SSH-Konfiguration können Programme auf diesem Rechner starten oder gelten auch für andere Hosts. Übernehmen Sie nur, was Sie kennen.", "These SSH configuration entries can start programs on this computer or apply to other hosts too. Only import what you recognise."))
                .small()
                .color(theme::WARN()),
        );
        for (block, on) in &mut o.special {
            ui.add_space(4.0);
            let first = block.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
            crate::kit::check(ui, on, first);
            ui.horizontal(|ui| {
                ui.add_space(29.0);
                ui.add(egui::Label::new(RichText::new(block.trim_end()).monospace().small().color(theme::TEXT_DIM())).wrap());
            });
        }
    }
    ui.add_space(12.0);
    let any = o.parts.iter().any(|p| p.3) || o.special.iter().any(|s| s.1);
    let (mut go, mut close) = (false, false);
    ui.horizontal(|ui| {
        go = ui.add_enabled(any, accent_btn(t!("Übernehmen", "Import"))).clicked();
        close = ui.button(t!("Abbrechen", "Cancel")).clicked();
    });
    (go, close)
}

/// Names in a row, the first ones of a long list.
fn names(all: impl Iterator<Item = String>) -> String {
    const MOST: usize = 15;
    let all: Vec<String> = all.collect();
    let shown = all.iter().take(MOST).cloned().collect::<Vec<_>>().join(", ");
    if all.len() > MOST { tf!("{shown} und {} weitere", "{shown} and {} more", all.len() - MOST) } else { shown }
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

/// The word an ssh config line starts with, and the rest. ssh takes it in quotes, too.
fn keyword(line: &str) -> (String, &str) {
    let s = line.trim_start_matches(|c: char| c.is_whitespace() || c == '"');
    let end = s.find(|c: char| c.is_whitespace() || c == '=' || c == '"').unwrap_or(s.len());
    (s[..end].to_ascii_lowercase(), s[end..].trim_start_matches(|c: char| c.is_whitespace() || c == '=' || c == '"'))
}

/// What in a block starts a program here, takes in another file or turns ssh's check of
/// the server off.
const FAR_REACHING: [&str; 11] = [
    "proxycommand",
    "localcommand",
    "permitlocalcommand",
    "include",
    "knownhostscommand",
    "pkcs11provider",
    "securitykeyprovider",
    "xauthlocation",
    "stricthostkeychecking",
    "userknownhostsfile",
    "globalknownhostsfile",
];

/// Splits what would be new in `existing` into the ordinary blocks and those that need a
/// yes of their own (`Host *` and other patterns, `Match`, FAR_REACHING).
fn sort_config(existing: Option<&str>, incoming: &str) -> (String, Vec<String>) {
    let have: std::collections::HashSet<String> = config_blocks(existing.unwrap_or("")).into_iter().flat_map(|b| b.0).collect();
    let (mut plain, mut special) = (String::new(), Vec::new());
    for (names, block) in config_blocks(incoming) {
        let says = block.lines().any(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'));
        if names.is_empty() {
            // Before the first Host line: applies to every host. Only a new file takes it.
            if says && existing.is_none() {
                special.push(format!("Host *\n{}", block.trim_start_matches('\n')));
            }
            continue;
        }
        if names.iter().any(|n| have.contains(n)) {
            continue;
        }
        let wide = names.iter().any(|n| n.starts_with("match ") || n.contains(['*', '?', '!']));
        if wide || block.lines().any(|l| FAR_REACHING.contains(&keyword(l).0.as_str())) {
            special.push(block);
        } else {
            plain.push_str(&block);
        }
    }
    (plain, special)
}

/// Splits an ssh config into blocks: (lower-case host names, text). The part before
/// the first Host/Match line has no names.
fn config_blocks(text: &str) -> Vec<(Vec<String>, String)> {
    let mut out: Vec<(Vec<String>, String)> = vec![(Vec::new(), String::new())];
    for line in text.lines() {
        let (keyword, rest) = keyword(line);
        if keyword == "host" || keyword == "match" {
            let names = if keyword == "host" {
                rest.split_whitespace().map(|n| n.trim_matches('"').to_lowercase()).collect()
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
    fn far_reaching_blocks_need_a_yes_of_their_own() {
        let incoming = "# Kopf\nForwardAgent yes\nHost nas\n  HostName 10.0.0.2\nHost *\n  User x\nHost a b*\n  Port 2\nMatch exec \"rm x\"\n  User y\nHost p\n\tProxyCommand=nc %h %p\nHost q\n  \"LocalCommand\" touch x\nHost r\n  Include evil\n\"Host\" s*\n  User z\nHost docker\n  HostName 10.0.0.9\n";
        let (plain, special) = super::sort_config(Some("Host docker\n  HostName 10.0.0.3\n"), incoming);
        assert_eq!(plain, "Host nas\n  HostName 10.0.0.2\n");
        assert_eq!(special.len(), 7, "{special:?}");
        assert!(!special.iter().any(|b| b.contains("docker") || b.contains("ForwardAgent")));
        // No config here yet: what stands before the first Host would apply to all of them.
        let (_, special) = super::sort_config(None, incoming);
        assert!(special[0].starts_with("Host *\n") && special[0].contains("ForwardAgent yes"), "{special:?}");
        // Only comments at the top are nothing to ask about.
        assert!(super::sort_config(None, "# nur Text\n\nHost nas\n  User x\n").1.is_empty());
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
