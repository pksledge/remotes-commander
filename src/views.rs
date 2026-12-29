//! The vault sections besides Hosts: keychain, port forwarding, snippets,
//! known hosts and history, plus the confirm dialog and the toast.

use eframe::egui::{self, Align, Align2, Layout, Margin, RichText, Stroke, Vec2};
use std::process::{Command, Stdio};

use crate::app::{App, Confirm, KeyInfo, KnownHost, hidden};
use crate::kit;
use crate::library;
use crate::model::{self, Forward, ForwardKind, Protocol, Snippet, Vault};

const MINE: &str = "Meine Snippets";
use crate::term::Session;
use crate::theme;
use crate::widgets::*;

impl App {
    // ── Files in ~/.ssh ─────────────────────────────────────────────────

    pub(crate) fn reload_keys(&mut self) {
        self.keys.clear();
        // The agent is asked beside the window (`agent_tick` takes the answer): `ssh-add -l`
        // waits on the agent's socket, and on 19.11.2026 that held the whole app at start
        // on a Mac whose agent could not come up.
        self.agent_running = false;
        self.agent_note = None;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::keyguard::agent_state());
        });
        self.agent_query = Some(rx);
        let Some(dir) = model::ssh_dir() else { return };
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("pub") {
                continue;
            }
            let private = p.with_extension("");
            let public = std::fs::read_to_string(&p).unwrap_or_default().trim().to_string();
            let mut parts = public.split_whitespace();
            let kind = parts.next().unwrap_or("").to_string();
            let _ = parts.next();
            let comment = parts.collect::<Vec<_>>().join(" ");
            // Worked out here; only a file in another form goes to ssh-keygen.
            let mut fp = crate::keymarks::fingerprint(&public);
            if fp.is_empty() {
                fp = fingerprint(&p);
            }
            self.keys.push(KeyInfo {
                name: private.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                protected: crate::keyguard::key_is_protected(&private),
                in_agent: false,
                fingerprint: fp,
                path: private,
                public,
                kind,
                comment,
            });
        }
        self.keys.sort_by(|a, b| a.name.cmp(&b.name));
    }

    /// Takes the agent's answer once it is there (every frame, costs nothing while
    /// nothing is asked). A silent agent is said on screen, not waited for.
    pub(crate) fn agent_tick(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.agent_query else { return };
        match rx.try_recv() {
            Ok(state) => {
                self.agent_query = None;
                self.agent_running = state.running;
                for k in &mut self.keys {
                    k.in_agent = !k.fingerprint.is_empty() && state.fingerprints.contains(&k.fingerprint);
                }
                if let Some(text) = state.silent {
                    self.toast = Some((text.clone(), ctx.input(|i| i.time) + 20.0));
                    self.agent_note = Some(text);
                }
                ctx.request_repaint();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.agent_query = None,
        }
    }

    pub(crate) fn reload_known(&mut self) {
        self.known.clear();
        let Some(path) = model::ssh_dir().map(|d| d.join("known_hosts")) else { return };
        let text = std::fs::read_to_string(path).unwrap_or_default();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.split_whitespace();
            let mut hosts = parts.next().unwrap_or("").to_string();
            if hosts.starts_with('@') {
                hosts = parts.next().unwrap_or("").to_string();
            }
            let kind = parts.next().unwrap_or("").to_string();
            let key: Vec<char> = parts.next().unwrap_or("").chars().collect();
            let key_tail = key[key.len().saturating_sub(16)..].iter().collect();
            if hosts.starts_with("|1|") {
                hosts = t!("(verschlüsselter Hostname)", "(encrypted hostname)").into();
            }
            self.known.push(KnownHost { line_no: i, hosts, kind, key_tail });
        }
    }

    fn remove_known(&mut self, line_no: usize) {
        let Some(path) = model::ssh_dir().map(|d| d.join("known_hosts")) else { return };
        let Ok(text) = std::fs::read_to_string(&path) else { return };
        let _ = std::fs::write(path.with_extension("bak"), &text);
        let kept: Vec<&str> =
            text.lines().enumerate().filter(|(i, _)| *i != line_no).map(|(_, l)| l).collect();
        let mut out = kept.join("\n");
        out.push('\n');
        let _ = std::fs::write(&path, out);
        self.reload_known();
    }

    fn generate_key(&mut self, ctx: &egui::Context) {
        let Some(dir) = model::ssh_dir() else { return };
        let name = self.keygen.name.trim().to_string();
        if name.is_empty() || name.contains(['/', '\\', ':']) {
            self.toast(ctx, t!("Geben Sie dem Schlüssel einen einfachen Dateinamen", "Give the key a simple file name"));
            return;
        }
        let path = dir.join(&name);
        if path.exists() {
            self.toast(ctx, t!("Ein Schlüssel mit diesem Namen existiert bereits", "A key with this name already exists"));
            return;
        }
        let _ = std::fs::create_dir_all(&dir);
        let (t, bits) = [("ed25519", ""), ("rsa", "4096"), ("ecdsa", "521")][self.keygen.kind];
        let mut cmd = Command::new(model::ssh_program("ssh-keygen"));
        cmd.args(["-q", "-t", t]);
        if !bits.is_empty() {
            cmd.args(["-b", bits]);
        }
        cmd.arg("-f").arg(&path).arg("-N").arg(&self.keygen.passphrase);
        if !self.keygen.comment.trim().is_empty() {
            cmd.args(["-C", self.keygen.comment.trim()]);
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        hidden(&mut cmd);
        match cmd.status() {
            Ok(s) if s.success() => {
                self.toast(ctx, tf!("Schlüssel {name} erstellt", "Key {name} created"));
                self.keygen.passphrase.clear();
                self.reload_keys();
            }
            _ => self.toast(ctx, t!("ssh-keygen konnte den Schlüssel nicht erzeugen", "ssh-keygen could not create the key")),
        }
    }

    // ── Keychain ────────────────────────────────────────────────────────

    pub(crate) fn keychain_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let new_open = egui::Id::unique("neuer_schluessel");
        let mut making = self.keys.is_empty() || ui.data(|d| d.get_temp::<bool>(new_open).unwrap_or(false));
        ui.horizontal(|ui| {
            ui.heading(t!("Schlüssel", "Keys"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if accent_button(ui, t!("+  Neuer Schlüssel", "+  New key")).clicked() {
                    making = !making;
                    ui.data_mut(|d| d.insert_temp(new_open, making));
                }
                if ui.button(t!("Aktualisieren", "Refresh")).clicked() {
                    self.reload_keys();
                }
            });
        });
        ui.add_space(8.0);
        let unprotected = self.keys.iter().filter(|k| k.protected == Some(false)).count();
        let mut enable_agent = false;
        let (state, sentence, line) = if self.keys.is_empty() {
            (kit::State::Unknown, t!("Auf diesem Gerät liegt noch kein Schlüssel", "There is no key on this device yet").to_string(), t!("Ein Schlüssel ersetzt das Kennwort beim Anmelden per SSH.", "A key replaces the password when logging in over SSH."))
        } else if unprotected > 0 {
            (
                kit::State::Attention,
                if unprotected == 1 { t!("1 Schlüssel ist ungeschützt", "1 key is unprotected").to_string() } else { tf!("{unprotected} Schlüssel sind ungeschützt", "{unprotected} keys are unprotected") },
                t!("Wer an diesen Rechner kommt, kann ungeschützte Schlüssel benutzen. „Mit Passphrase schützen“ verschlüsselt sie.", "Anyone with access to this computer can use unprotected keys. “Protect with passphrase” encrypts them."),
            )
        } else {
            (kit::State::Good, t!("Alle Schlüssel sind geschützt", "All keys are protected").to_string(), t!("Verschlüsselt mit einer Passphrase.", "Encrypted with a passphrase."))
        };
        kit::situation(ui, state, &sentence, line, |_| {});
        ui.add_space(6.0);
        if let Some(note) = &self.agent_note {
            kit::state_line(ui, kit::State::Attention, note);
        }
        if self.agent_running {
            kit::state_line(ui, kit::State::Good, t!("Der SSH-Agent läuft: geladene Schlüssel funktionieren ohne Passphrase, auch für Dateien und Tunnel.", "The SSH agent is running: loaded keys work without a passphrase, also for files and tunnels."));
        } else {
            kit::state_line(ui, kit::State::Unknown, t!("Der SSH-Agent ist aus. Mit ihm geben Sie die Passphrase nicht bei jeder Verbindung ein.", "The SSH agent is off. With it you don't enter the passphrase on every connection."));
            if cfg!(windows) {
                enable_agent = ui
                    .button(t!("SSH-Agent einschalten …", "Turn on SSH agent …"))
                    .on_hover_text(t!("Fragt nach Administratorrechten und startet den Dienst „OpenSSH Authentication Agent“", "Asks for administrator rights and starts the “OpenSSH Authentication Agent” service"))
                    .clicked();
            }
        }
        ui.add_space(12.0);
        if enable_agent {
            match crate::keyguard::enable_agent() {
                Ok(()) => self.toast(&ctx, t!("Bitte die Windows-Abfrage bestätigen, dann „Aktualisieren“", "Please confirm the Windows prompt, then “Refresh”")),
                Err(e) => self.toast(&ctx, tf!("Konnte nicht gestartet werden: {e}", "Couldn't be started: {e}")),
            }
        }
        let hosts: Vec<(u64, String)> =
            self.vault.hosts.iter().map(|h| (h.id, h.display_name().to_string())).collect();
        let mut install: Option<String> = None;
        let mut generate = false;
        let mut copied = None;
        let mut protect: Option<(String, std::path::PathBuf)> = None;
        let mut to_agent: Option<std::path::PathBuf> = None;
        // Sharing and retiring: (name, fingerprint, share?) and (fingerprint, name).
        let mut share: Option<(String, String, bool)> = None;
        let mut retire: Option<Vec<(String, String)>> = None;
        let shared: Vec<String> = self.vault.shared_keys.clone().unwrap_or_default();
        let marks = self.vault.key_marks.clone();
        let (device, _) = crate::sync::this_device();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if making {
            card(ui, |ui| {
                kit::eyebrow(ui, t!("Neuen Schlüssel erzeugen", "Generate new key"));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    kit::before(ui, "Name");
                    ui.add(egui::TextEdit::singleline(&mut self.keygen.name).desired_width(230.0));
                    ui.label(t!("Typ", "Type"));
                    egui::ComboBox::from_id_salt("ktype")
                        .selected_text(["Ed25519", "RSA 4096", "ECDSA 521"][self.keygen.kind])
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.keygen.kind, 0, "Ed25519");
                            ui.selectable_value(&mut self.keygen.kind, 1, "RSA 4096");
                            ui.selectable_value(&mut self.keygen.kind, 2, "ECDSA 521");
                        });
                });
                ui.horizontal(|ui| {
                    kit::before(ui, t!("Kommentar", "Comment"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.keygen.comment)
                            .hint_text("ich@laptop")
                            .desired_width(230.0),
                    );
                });
                ui.horizontal(|ui| {
                    kit::before(ui, "Passphrase");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.keygen.passphrase)
                            .password(true)
                            .hint_text("optional")
                            .desired_width(230.0),
                    );
                    generate = ui.button(t!("Erzeugen", "Generate")).clicked();
                });
            });
            ui.add_space(12.0);
            }
            if self.keys.is_empty() {
                empty_state(ui, t!("Keine Schlüssel gefunden", "No keys found"), t!("Erzeugen Sie oben einen oder legen Sie Ihr Schlüsselpaar in den Ordner .ssh.", "Generate one above or put your key pair in the .ssh folder."));
            }
            for k in &self.keys {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        icon_square(ui, Section::Keychain, theme::SYMBOL());
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&k.name).font(theme::heavy(16.0)));
                            let c = if k.comment.is_empty() { t!("kein Kommentar", "no comment") } else { &k.comment };
                            ui.label(RichText::new(format!("{}  ·  {}", k.kind, c)).small().color(theme::TEXT_DIM()));
                            if !k.fingerprint.is_empty() {
                                ui.label(RichText::new(&k.fingerprint).monospace().size(13.0).color(theme::TEXT_DIM()));
                            }
                            ui.horizontal(|ui| {
                                match k.protected {
                                    Some(true) => kit::state_line(ui, kit::State::Good, t!("Mit Passphrase geschützt", "Protected with a passphrase")),
                                    Some(false) => kit::state_line(ui, kit::State::Attention, t!("Ungeschützt", "Unprotected")),
                                    None => kit::state_line(ui, kit::State::Unknown, t!("Privater Schlüssel nicht lesbar", "Private key not readable")),
                                };
                                if k.in_agent {
                                    ui.label(RichText::new(t!("· im SSH-Agent geladen", "· loaded in the SSH agent")).small().color(theme::TEXT_DIM()));
                                }
                            });
                            let fp = crate::keymarks::fingerprint(&k.public);
                            let (text, color) = match crate::keymarks::verdict(&marks, &fp, &device) {
                                crate::keymarks::Verdict::HomeHere => (t!("Bleibt nur auf diesem Gerät – wird nicht geteilt", "Stays on this device only – not shared"), theme::TEXT_DIM()),
                                crate::keymarks::Verdict::Retired => (t!("Veraltet – wird beim nächsten Abgleich entfernt", "Obsolete – will be removed at the next sync"), theme::WARN()),
                                crate::keymarks::Verdict::Elsewhere => (t!("Gehört zu einem anderen Gerät – wird beim nächsten Abgleich entfernt", "Belongs to another device – will be removed at the next sync"), theme::WARN()),
                                crate::keymarks::Verdict::Free if shared.contains(&fp) => (t!("Wird mit Ihren Geräten geteilt", "Shared with your devices"), theme::TEXT_DIM()),
                                crate::keymarks::Verdict::Free => (t!("Nur auf diesem Gerät", "Only on this device"), theme::TEXT_DIM()),
                            };
                            ui.label(RichText::new(text).small().color(color));
                        });
                    });
                    // Actions on their own line, so nothing overlaps the details.
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        {
                            if k.protected == Some(false) && ui.button(t!("Mit Passphrase schützen …", "Protect with passphrase …")).clicked() {
                                protect = Some((k.name.clone(), k.path.clone()));
                            }
                            if self.agent_running && !k.in_agent && ui.button(t!("In SSH-Agent laden", "Load into SSH agent")).clicked() {
                                to_agent = Some(k.path.clone());
                            }
                            if ui.button(t!("Öffentlichen Schlüssel kopieren", "Copy public key")).clicked() {
                                copied = Some(k.public.clone());
                            }
                            if ui
                                .button(t!("Schlüssel auf Server eintragen", "Add key to server"))
                                .on_hover_text(
                                    t!("Trägt diesen öffentlichen Schlüssel in authorized_keys des Hosts ein – nur wenn er \
                                     dort noch fehlt – und entfernt doppelte Einträge. Die alte Datei bleibt als \
                                     authorized_keys.vorher liegen.", "Adds this public key to the host's authorized_keys – only if it is not there yet – and removes duplicate entries. The old file is kept as authorized_keys.vorher."),
                                )
                                .clicked()
                            {
                                install = Some(k.public.clone());
                            }
                            let sel = self
                                .install_target
                                .and_then(|id| hosts.iter().find(|h| h.0 == id))
                                .map(|h| h.1.clone())
                                .unwrap_or_else(|| t!("Host wählen", "Choose host").into());
                            egui::ComboBox::from_id_salt(("inst", &k.name)).selected_text(sel).show_ui(ui, |ui| {
                                for (id, name) in &hosts {
                                    ui.selectable_value(&mut self.install_target, Some(*id), name);
                                }
                            });
                            let fp = crate::keymarks::fingerprint(&k.public);
                            if !fp.is_empty() && crate::keymarks::verdict(&marks, &fp, &device) != crate::keymarks::Verdict::Retired {
                                let is_shared = shared.contains(&fp) && crate::keymarks::verdict(&marks, &fp, &device) == crate::keymarks::Verdict::Free;
                                if is_shared {
                                    if ui
                                        .button(t!("Nicht mehr teilen", "Stop sharing"))
                                        .on_hover_text(
                                            t!("Der Schlüssel bleibt nur auf diesem Gerät. Die anderen Geräte entfernen ihre Kopie beim \
                                             nächsten Abgleich. Lässt sich mit „Mit meinen Geräten teilen“ zurücknehmen.", "The key stays on this device only. The other devices remove their copy at the next sync. Can be undone with “Share with my devices”."),
                                        )
                                        .clicked()
                                    {
                                        share = Some((k.name.clone(), fp.clone(), false));
                                    }
                                } else if ui
                                    .button(t!("Mit meinen Geräten teilen", "Share with my devices"))
                                    .on_hover_text(t!("Gibt den Schlüssel (auch den privaten, verschlüsselt) beim Abgleich an Ihre anderen Geräte.", "Passes the key (including the private one, encrypted) to your other devices during sync."))
                                    .clicked()
                                {
                                    share = Some((k.name.clone(), fp.clone(), true));
                                }
                                if ui
                                    .button(t!("Als veraltet markieren …", "Mark as obsolete …"))
                                    .on_hover_text(t!("Der Schlüssel wird auf allen Geräten entfernt und von keinem wieder übernommen.", "The key is removed on all devices and taken back by none."))
                                    .clicked()
                                {
                                    retire = Some(vec![(fp, k.name.clone())]);
                                }
                            }
                        }
                    });
                });
                ui.add_space(8.0);
            }
            // The marks every device follows, and the way to retire a key that is no
            // longer on this device.
            card(ui, |ui| {
                kit::eyebrow(ui, t!("Veraltete Schlüssel", "Obsolete keys"));
                kit::explain(
                    ui,
                        t!("Ein veralteter Schlüssel wird von keinem Gerät mehr übernommen und überall entfernt – auch von einem \
                         Gerät, das lange nicht abgeglichen hat. Die Markierung bleibt bestehen.", "An outdated key is no longer adopted by any device and is removed everywhere – even from a device that hasn't synced in a long time. The mark stays in place."),
                );
                let when = |at: u64| crate::exchange::day_of(at);
                for m in marks.iter().filter(|m| m.state == crate::keymarks::RETIRED) {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(if m.name.is_empty() { t!("ohne Namen", "unnamed") } else { &m.name }).font(crate::theme::heavy(16.0)));
                        ui.label(RichText::new(&m.fingerprint).monospace().size(13.0).color(theme::TEXT_DIM()));
                        ui.label(RichText::new(format!("· {} · {}", when(m.at), if m.by.is_empty() { t!("unbekanntes Gerät", "unknown device") } else { &m.by })).small().color(theme::TEXT_DIM()));
                    });
                }
                let elsewhere: Vec<&crate::keymarks::KeyMark> = marks.iter().filter(|m| m.state == crate::keymarks::LOCAL).collect();
                if !elsewhere.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(t!("Nur auf einem Gerät (nicht geteilt)", "Only on one device (not shared)")).font(crate::theme::heavy(16.0)));
                    for m in elsewhere {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(if m.name.is_empty() { t!("ohne Namen", "unnamed") } else { &m.name }).font(crate::theme::heavy(16.0)));
                            ui.label(RichText::new(&m.fingerprint).monospace().size(13.0).color(theme::TEXT_DIM()));
                            let place = if m.home == device && !device.is_empty() { t!("dieses Gerät", "this device").to_string() } else if m.by.is_empty() { t!("ein anderes Gerät", "another device").to_string() } else { m.by.clone() };
                            ui.label(RichText::new(tf!("· bleibt auf: {place}", "· stays on: {place}")).small().color(theme::TEXT_DIM()));
                        });
                    }
                }
                ui.add_space(6.0);
                ui.label(RichText::new(t!("Schlüssel eintragen, die es auf diesem Gerät nicht mehr gibt – eine Zeile je Schlüssel: Fingerabdruck (SHA256:…) und Name.", "Add keys that no longer exist on this device – one line per key: fingerprint (SHA256:…) and name.")).small());
                ui.add(
                    egui::TextEdit::multiline(&mut self.retire_text)
                        .hint_text("SHA256:…  id_ed25519_alt")
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
                let (listed, bad) = crate::keymarks::parse_list(&self.retire_text);
                if !bad.is_empty() {
                    ui.label(RichText::new(tf!("Keine Fingerabdrücke: {}", "No fingerprints: {}", bad.join(" · "))).small().color(theme::WARN()));
                }
                if ui.add_enabled(!listed.is_empty(), egui::Button::new(tf!("Als veraltet eintragen … ({})", "Mark as outdated … ({})", listed.len()))).clicked() {
                    retire = Some(listed);
                }
            });
            ui.add_space(8.0);
        });
        if let Some((name, fp, on)) = share {
            self.share_key(&name, &fp, on);
            self.toast(&ctx, if on { tf!("„{name}“ wird mit Ihren Geräten geteilt", "“{name}” is shared with your devices") } else { tf!("„{name}“ bleibt nur auf diesem Gerät", "“{name}” stays on this device only") });
        }
        if retire.is_some() {
            self.key_retire = retire;
        }
        self.key_retire_dialog(&ctx);
        if generate {
            if self.demo {
                self.toast(&ctx, t!("In der Vorschau nicht verfügbar", "Not available in demo mode"));
            } else {
                self.generate_key(&ctx);
            }
        }
        if let Some(public) = copied {
            ctx.copy_text(public);
            self.toast(&ctx, t!("Öffentlicher Schlüssel kopiert", "Public key copied"));
        }
        if let Some((name, path)) = protect {
            self.key_pass = Some(crate::app::KeyPass { name, path, pw1: String::new(), pw2: String::new(), error: None });
        }
        if let Some(path) = to_agent {
            // In a terminal tab, so ssh-add can ask for the passphrase.
            let s = Session::spawn(
                &ctx,
                t!("Schlüssel in den SSH-Agent laden", "Load key into SSH agent").into(),
                None,
                model::ssh_program("ssh-add"),
                vec![path.to_string_lossy().into_owned()],
            );
            self.open_session(s);
        }
        self.key_pass_dialog(&ctx);
        if let Some(public) = install {
            match self.install_target {
                Some(id) => self.install_key_on(&ctx, id, &public),
                None => self.toast(&ctx, t!("Wählen Sie zuerst den Host", "Choose the host first")),
            }
        }
    }

    // ── Port forwarding ─────────────────────────────────────────────────

    pub(crate) fn forwarding_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.heading(t!("Portweiterleitung", "Port forwarding"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if accent_button(ui, t!("+  Neue Regel", "+  New rule")).clicked() {
                    let id = self.vault.new_id();
                    self.forward_edit = Some(Forward {
                        id,
                        label: t!("Neuer Tunnel", "New tunnel").into(),
                        host_id: self.vault.hosts.first().map(|h| h.id).unwrap_or(0),
                        kind: ForwardKind::Local,
                        bind_port: 8080,
                        dest_host: "localhost".into(),
                        dest_port: 80,
                    });
                }
            });
        });
        ui.add_space(8.0);
        if !self.vault.forwards.is_empty() {
            let running = self.vault.forwards.iter().filter(|f| self.tunnels.contains_key(&f.id)).count();
            let failed = self.vault.forwards.iter().filter(|f| !self.tunnels.contains_key(&f.id) && self.tunnel_errors.contains_key(&f.id)).count();
            let (state, sentence) = match (failed, running) {
                (1, _) => (kit::State::Broken, t!("1 Tunnel ist abgebrochen", "1 tunnel has failed").to_string()),
                (n, _) if n > 1 => (kit::State::Broken, tf!("{n} Tunnel sind abgebrochen", "{n} tunnels have failed")),
                (_, 0) => (kit::State::Unknown, t!("Kein Tunnel läuft", "No tunnel is running").to_string()),
                (_, 1) => (kit::State::Good, t!("1 Tunnel läuft", "1 tunnel is running").to_string()),
                (_, n) => (kit::State::Good, tf!("{n} Tunnel laufen", "{n} tunnels are running")),
            };
            kit::situation(ui, state, &sentence, t!("„Starten“ braucht eine Anmeldung per Schlüssel. Verlangt der Host ein Kennwort: „Im Tab starten“.", "“Start” needs key-based login. If the host asks for a password: “Start in tab”."), |_| {});
            ui.add_space(12.0);
        }

        let hosts: Vec<(u64, String)> =
            self.vault.hosts.iter().map(|h| (h.id, h.display_name().to_string())).collect();
        if let Some(f) = &mut self.forward_edit {
            let mut done = None;
            card(ui, |ui| {
                kit::eyebrow(ui, t!("Regel", "Rule"));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut f.label).desired_width(160.0));
                    ui.label(t!("Typ", "Type"));
                    egui::ComboBox::from_id_salt("fkind").selected_text(f.kind.name()).show_ui(ui, |ui| {
                        for k in [ForwardKind::Local, ForwardKind::Remote, ForwardKind::Dynamic] {
                            ui.selectable_value(&mut f.kind, k, k.name());
                        }
                    });
                    ui.label(t!("Über Host", "Via host"));
                    let sel = hosts
                        .iter()
                        .find(|h| h.0 == f.host_id)
                        .map(|h| h.1.clone())
                        .unwrap_or_else(|| t!("Auswählen", "Select").into());
                    egui::ComboBox::from_id_salt("fhost").selected_text(sel).show_ui(ui, |ui| {
                        for (id, name) in &hosts {
                            ui.selectable_value(&mut f.host_id, *id, name);
                        }
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(if f.kind == ForwardKind::Remote { t!("Entfernter Port", "Remote port") } else { t!("Lokaler Port", "Local port") });
                    ui.add(egui::DragValue::new(&mut f.bind_port).range(1..=65535));
                    if f.kind != ForwardKind::Dynamic {
                        ui.label(t!("→  Ziel", "→  Target"));
                        ui.add(egui::TextEdit::singleline(&mut f.dest_host).desired_width(160.0));
                        ui.label(":");
                        ui.add(egui::DragValue::new(&mut f.dest_port).range(1..=65535));
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button(t!("Regel speichern", "Save rule")).clicked() {
                        done = Some(true);
                    }
                    if ui.button(t!("Abbrechen", "Cancel")).clicked() {
                        done = Some(false);
                    }
                });
            });
            ui.add_space(12.0);
            if let Some(keep) = done {
                let f = self.forward_edit.take().unwrap();
                if keep {
                    match self.vault.forwards.iter_mut().find(|x| x.id == f.id) {
                        Some(e) => *e = f,
                        None => self.vault.forwards.push(f),
                    }
                    self.dirty = true;
                }
            }
        }

        if self.vault.forwards.is_empty() {
            empty_state(ui, t!("Noch keine Regeln", "No rules yet"), t!("Eine Regel macht einen Port auf einem Rechner über SSH von einem anderen aus erreichbar.", "A rule makes a port on one computer reachable from another over SSH."));
            return;
        }
        let mut act: Option<(Forward, &str)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for f in &self.vault.forwards {
                let running = self.tunnels.contains_key(&f.id);
                card(ui, |ui| {
                    let wide = ui.available_width() > 780.0;
                    let mut buttons = |ui: &mut egui::Ui| {
                        if running {
                            if ui.button(t!("Stoppen", "Stop")).clicked() {
                                act = Some((f.clone(), "stop"));
                            }
                        } else if ui.button(t!("Starten", "Start")).clicked() {
                            act = Some((f.clone(), "start"));
                        }
                        if ui.button(t!("Im Tab starten", "Start in tab")).clicked() {
                            act = Some((f.clone(), "tab"));
                        }
                        if ui.button(t!("Bearbeiten", "Edit")).clicked() {
                            act = Some((f.clone(), "edit"));
                        }
                        if kit::danger_button(ui, t!("Löschen", "Delete")).clicked() {
                            act = Some((f.clone(), "delete"));
                        }
                    };
                    ui.horizontal(|ui| {
                        icon_square(ui, Section::Forwarding, theme::SYMBOL());
                        ui.vertical(|ui| {
                            ui.set_max_width(ui.available_width() - if wide { 480.0 } else { 0.0 });
                            ui.label(RichText::new(&f.label).font(theme::heavy(16.0)));
                            let host = hosts.iter().find(|h| h.0 == f.host_id).map(|h| h.1.as_str()).unwrap_or(t!("kein Host", "no host"));
                            ui.add(egui::Label::new(RichText::new(tf!("{} über {}", "{} via {}", f.kind.name(), host)).small().color(theme::TEXT_DIM())).wrap());
                            ui.add(egui::Label::new(RichText::new(f.describe()).monospace().size(13.0).color(theme::TEXT_DIM())).wrap());
                            if running {
                                kit::state_line(ui, kit::State::Good, t!("Läuft", "Running"));
                            } else if let Some(e) = self.tunnel_errors.get(&f.id) {
                                kit::state_line(ui, kit::State::Broken, e);
                            }
                        });
                        if wide {
                            let w = ui.available_width();
                            ui.allocate_ui_with_layout(Vec2::new(w, 42.0), Layout::left_to_right(Align::Center), |ui| {
                                ui.add_space((w - 470.0).max(0.0));
                                buttons(ui)
                            });
                        }
                    });
                    if !wide {
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| buttons(ui));
                    }
                });
                ui.add_space(8.0);
            }
        });
        if let Some((f, what)) = act {
            match what {
                "start" | "tab" if self.demo => self.toast(&ctx, t!("In der Vorschau nicht verfügbar", "Not available in demo mode")),
                "start" => self.start_tunnel(&ctx, &f),
                "stop" => {
                    if let Some(mut c) = self.tunnels.remove(&f.id) {
                        let _ = c.kill();
                    }
                    self.tunnel_errors.remove(&f.id);
                }
                "tab" => match self.tunnel_args(&ctx, &f) {
                    Some(args) => {
                        let s = Session::spawn(
                            &ctx,
                            format!("Tunnel: {}", f.label),
                            Some(f.host_id),
                            model::ssh_program("ssh"),
                            args,
                        );
                        self.open_session(s);
                        self.vault.log(&f.label, &f.describe(), "Tunnel");
                        self.dirty = true;
                    }
                    None => self.toast(&ctx, t!("Wählen Sie zuerst einen Host für diese Regel", "Choose a host for this rule first")),
                },
                "edit" => self.forward_edit = Some(f),
                "delete" => self.confirm = Some(Confirm::DeleteForward(f.id)),
                _ => {}
            }
        }
    }

    // ── Snippets ────────────────────────────────────────────────────────

    /// The panel on the right of the snippet page: edit a snippet, and run it on
    /// ticked hosts (the original's "Add targets").
    pub(crate) fn snippet_editor(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut run_on: Option<(Vec<u64>, String, bool)> = None;
        let mut store_cmd: Option<String> = None;
        // A newly opened snippet starts with its saved targets ticked.
        let open_id = self.snippet_edit.as_ref().map(|s| s.id);
        if open_id != self.targets_for {
            self.targets_for = open_id;
            let cmd = self.snippet_edit.as_ref().map(|s| s.command.clone()).unwrap_or_default();
            self.snippet_targets = self.saved_targets(&cmd).into_iter().collect();
        }
        egui::Panel::right("snippet_editor")
            .resizable(false)
            .exact_size(372.0)
            .frame(egui::Frame::new().fill(theme::SURFACE()).inner_margin(Margin::same(14)))
            .show(ui, |ui| {
                let Some(sn) = &mut self.snippet_edit else { return };
                let mut done = None;
                let mut delete = false;
                let is_own = self.vault.snippets.iter().any(|x| x.id == sn.id);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("←").size(20.0)).frame(false)).on_hover_text(t!("Schließen", "Close")).clicked() {
                        done = Some(false);
                    }
                    ui.label(RichText::new(if is_own { t!("Snippet bearbeiten", "Edit snippet") } else { t!("Neues Snippet", "New snippet") }).font(theme::heavy(20.0)));
                });
                ui.add_space(8.0);
                // Leave room for the buttons at the bottom.
                let list_h = (ui.available_height() - 166.0).max(120.0);
                egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(list_h).show(ui, |ui| {
                ui.label("Name");
                ui.add(
                    egui::TextEdit::singleline(&mut sn.name)
                        .hint_text(t!("Webserver neu starten", "Restart web server"))
                        .desired_width(f32::INFINITY),
                );
                ui.label(t!("Kategorie", "Category"));
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut sn.group)
                            .hint_text(t!("leer = Meine Snippets", "empty = My snippets"))
                            .desired_width((ui.available_width() - 142.0).max(80.0)),
                    );
                    egui::ComboBox::from_id_salt("snipcat").selected_text(t!("Wählen", "Choose")).width(110.0).show_ui(ui, |ui| {
                        if ui.selectable_label(sn.group.is_empty(), crate::i18n::tr(MINE)).clicked() {
                            sn.group.clear();
                        }
                        for c in library::categories() {
                            if ui.selectable_label(sn.group == c, crate::i18n::tr(c)).clicked() {
                                sn.group = c.to_string();
                            }
                        }
                    });
                });
                ui.label(t!("Befehl", "Command"));
                ui.add(
                    egui::TextEdit::multiline(&mut sn.command)
                        .font(egui::TextStyle::Monospace)
                        .hint_text("sudo systemctl restart nginx")
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
                let ph = model::placeholders(&sn.command);
                let ph_hint = if ph.is_empty() {
                    t!("Tipp: {{Dienst}} im Befehl wird beim Ausführen abgefragt.", "Tip: {{service}} in the command is asked for when it runs.").to_string()
                } else {
                    tf!("Wird beim Ausführen abgefragt: {}", "Asked when running: {}", ph.join(", "))
                };
                ui.label(RichText::new(ph_hint).small().color(theme::TEXT_DIM()));
                ui.add_space(12.0);
                // Targets: groups and hosts to run the command on.
                kit::eyebrow(ui, t!("Ziele", "Targets"));
                let groups = self.vault.groups();
                if !groups.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(t!("Gruppen", "Groups")).small().color(theme::TEXT_DIM()));
                    for g in &groups {
                        let ids: Vec<u64> =
                            self.vault.hosts.iter().filter(|h| h.group.trim() == g).map(|h| h.id).collect();
                        let mut all = !ids.is_empty() && ids.iter().all(|i| self.snippet_targets.contains(i));
                        let n = ids.len();
                        if crate::kit::check(ui, &mut all, if n == 1 { tf!("{g} · 1 Host", "{g} · 1 host") } else { tf!("{g} · {n} Hosts", "{g} · {n} hosts") }).changed() {
                            store_cmd = Some(sn.command.clone());
                            for i in ids {
                                if all {
                                    self.snippet_targets.insert(i);
                                } else {
                                    self.snippet_targets.remove(&i);
                                }
                            }
                        }
                    }
                }
                ui.add_space(4.0);
                ui.label(RichText::new("Hosts").small().color(theme::TEXT_DIM()));
                let mut hosts: Vec<(u64, String)> =
                    self.vault.hosts.iter().map(|h| (h.id, h.display_name().to_string())).collect();
                hosts.sort_by_key(|h| h.1.to_lowercase());
                for (id, name) in hosts {
                    let mut on = self.snippet_targets.contains(&id);
                    let mark = match self.reach.status(id) {
                        Some(false) => RichText::new(tf!("{name} – antwortet nicht", "{name} – not responding")).color(theme::WARN()),
                        _ => RichText::new(name),
                    };
                    if crate::kit::check(ui, &mut on, mark).changed() {
                        store_cmd = Some(sn.command.clone());
                        if on {
                            self.snippet_targets.insert(id);
                        } else {
                            self.snippet_targets.remove(&id);
                        }
                    }
                }
                });
                ui.add_space(8.0);
                // What becomes of the answers.
                let mut tabs = self.gather_tabs.unwrap_or(self.snippet_targets.len() < 2 || crate::gather::wants_terminal(&sn.command));
                let before = tabs;
                kit::radio(ui, &mut tabs, false, t!("Ergebnisse in einer Liste", "Results in one list"))
                    .on_hover_text(t!("Läuft im Hintergrund auf allen Hosts zugleich. Jede Sitzung lässt sich aus der Liste in einen Tab holen, auch um eine Frage zu beantworten.", "Runs in the background on all hosts at once. Every session can be taken from the list into a tab, also to answer a question."));
                kit::radio(ui, &mut tabs, true, t!("Je Host ein Tab", "One tab per host"))
                    .on_hover_text(t!("Öffnet sofort alle Sitzungen. Nötig für Befehle, die den ganzen Bildschirm nutzen (top, nano).", "Opens all sessions at once. Needed for commands that use the whole screen (top, nano)."));
                if tabs != before {
                    self.gather_tabs = Some(tabs);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let n = self.snippet_targets.len();
                    let label = if n == 1 { t!("Auf 1 Host ausführen", "Run on 1 host").to_string() } else { tf!("Auf {n} Hosts ausführen", "Run on {n} hosts") };
                    if ui
                        .add_enabled(n > 0 && !sn.command.trim().is_empty(), accent_btn(&label))
                        .on_hover_text(if tabs { t!("Öffnet für jeden gewählten Host ein Terminal und führt den Befehl dort aus", "Opens a terminal for each selected host and runs the command there") } else { t!("Führt den Befehl auf allen gewählten Hosts aus und zeigt die Ausgaben in einer Liste", "Runs the command on all chosen hosts and shows the output in one list") })
                        .clicked()
                    {
                        let mut ids: Vec<u64> = self.snippet_targets.iter().copied().collect();
                        ids.sort();
                        store_cmd = Some(sn.command.clone());
                        run_on = Some((ids, sn.command.clone(), tabs));
                    }
                    if ui.add_enabled(!sn.command.trim().is_empty(), egui::Button::new(t!("Speichern", "Save"))).clicked() {
                        done = Some(true);
                    }
                });
                // Delete here too, as with a host.
                if is_own {
                    ui.add_space(4.0);
                    delete = kit::danger_button(ui, t!("Snippet löschen", "Delete snippet")).clicked();
                }
                if delete {
                    self.confirm = Some(Confirm::DeleteSnippet(sn.id));
                    return;
                }
                if let Some(keep) = done {
                    let mut sn = self.snippet_edit.take().unwrap();
                    if keep {
                        // The ticked hosts are kept with the snippet.
                        store_cmd = Some(sn.command.clone());
                        if sn.name.trim().is_empty() {
                            sn.name = sn.command.lines().next().unwrap_or("").chars().take(30).collect();
                        }
                        match self.vault.snippets.iter_mut().find(|x| x.id == sn.id) {
                            Some(e) => *e = sn,
                            None => self.vault.snippets.push(sn),
                        }
                        self.dirty = true;
                    }
                }
            });
        if let Some(cmd) = store_cmd {
            self.store_targets(&cmd);
        }
        match run_on {
            Some((ids, cmd, true)) => self.run_on_hosts(&ctx, ids, &cmd),
            Some((ids, cmd, false)) => self.gather_on(&ctx, ids, &cmd),
            None => {}
        }
    }

    /// The hosts saved as a snippet's targets that still exist.
    pub(crate) fn saved_targets(&self, cmd: &str) -> Vec<u64> {
        self.vault
            .snippet_targets
            .get(cmd.trim())
            .map(|v| v.iter().copied().filter(|id| self.vault.host(*id).is_some()).collect())
            .unwrap_or_default()
    }

    /// Keeps the ticked hosts as the snippet's targets.
    fn store_targets(&mut self, cmd: &str) {
        let key = cmd.trim().to_string();
        if key.is_empty() {
            return;
        }
        let mut ids: Vec<u64> = self.snippet_targets.iter().copied().collect();
        ids.sort();
        if ids.is_empty() {
            self.vault.snippet_targets.remove(&key);
        } else {
            self.vault.snippet_targets.insert(key, ids);
        }
        self.dirty = true;
    }

    pub(crate) fn snippets_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // Beside the open editor there is no room for heading and buttons in one line.
        let narrow = ui.available_width() < 400.0;
        if narrow {
            ui.heading("Snippets");
        }
        ui.horizontal(|ui| {
            if !narrow {
                ui.heading("Snippets");
            }
            ui.with_layout(if narrow { Layout::left_to_right(Align::Center) } else { Layout::right_to_left(Align::Center) }, |ui| {
                if accent_button(ui, t!("+  Neues Snippet", "+  New snippet")).clicked() {
                    let id = self.vault.new_id();
                    let group = self.snippet_filter.clone().unwrap_or_default();
                    self.snippet_edit = Some(Snippet { id, group, ..Default::default() });
                }
                ui.menu_button(t!("Datei  ▾", "File  ▾"), |ui| {
                    if ui.button(t!("Importieren …", "Import …")).on_hover_text(t!("Snippets aus einer Datei, einer Liste oder der Zwischenablage übernehmen", "Import snippets from a file, a list, or the clipboard")).clicked() {
                        self.snippet_import_open();
                        ui.close();
                    }
                    if ui.button(t!("Exportieren …", "Export …")).on_hover_text(t!("Die eigenen Snippets als Datei speichern – JSON, Markdown oder verschlüsselt", "Save your own snippets as a file – JSON, Markdown or encrypted")).clicked() {
                        self.snippet_export_open();
                        ui.close();
                    }
                });
            });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.host_sort_menu(ui);
                ui.add(
                    egui::TextEdit::singleline(&mut self.snippet_search)
                        .hint_text(t!("Befehle suchen, z. B. docker, log", "Search commands, e.g. docker, log"))
                        .desired_width(ui.available_width())
                        .margin(Margin::symmetric(12, 8)),
                );
            });
        });
        ui.add_space(4.0);
        ui.label(RichText::new(t!("Klick: bearbeiten · Doppelklick: Hosts wählen und dort ausführen", "Click: edit · Double-click: choose hosts and run there")).small().color(theme::TEXT_DIM()));
        ui.add_space(10.0);
        // Packages: own groups first, then the library's categories.
        let mut cats: Vec<String> = Vec::new();
        for s in &self.vault.snippets {
            let g = s.group.trim().to_string();
            if !g.is_empty() && !cats.contains(&g) {
                cats.push(g);
            }
        }
        for c in library::categories() {
            if !cats.iter().any(|x| x == c) {
                cats.push(c.to_string());
            }
        }
        // Entries: (category, name, command, own snippet if it is one).
        let q = self.snippet_search.to_lowercase();
        let mut entries: Vec<(String, String, String, Option<Snippet>)> = Vec::new();
        for s in &self.vault.snippets {
            entries.push((s.group.trim().to_string(), s.name.clone(), s.command.clone(), Some(s.clone())));
        }
        for (c, n, cmd) in library::LIBRARY {
            entries.push((c.to_string(), crate::i18n::tr(n).to_string(), cmd.to_string(), None));
        }
        let filter = self.snippet_filter.clone();
        let searching = !q.is_empty();
        // Search by name or command. Inside a package its snippets; on the top level all
        // while searching, else only the snippets outside every package.
        entries.retain(|(c, n, cmd, _)| {
            let found = !searching || n.to_lowercase().contains(&q) || cmd.to_lowercase().contains(&q);
            // A search looks through every category, also from inside a package – the
            // result says so.
            let place = match &filter {
                Some(f) => searching || c == f,
                None => searching || c.is_empty(),
            };
            found && place
        });
        // `sortSnippets`: by `label || script`; by date the newest first (own snippets'
        // ids grow with creation time; built-in ones have none and count as oldest).
        let (by_name, reverse) = model::sort_mode(&self.vault.list_sort);
        if by_name {
            entries.sort_by(|a, b| {
                let ka = if a.1.is_empty() { &a.2 } else { &a.1 };
                let kb = if b.1.is_empty() { &b.2 } else { &b.1 };
                model::natural_cmp(ka, kb)
            });
        } else {
            entries.sort_by_key(|e| e.3.as_ref().map(|s| s.id).unwrap_or(0));
        }
        if reverse {
            entries.reverse();
        }
        // Package cards: top level only, matched by name
        // while searching, each with its number of snippets.
        let mut packages: Vec<(String, usize)> = if filter.is_none() {
            cats.iter()
                .filter(|c| !searching || c.to_lowercase().contains(&q))
                .map(|c| {
                    let n = self.vault.snippets.iter().filter(|s| s.group.trim() == c).count()
                        + library::LIBRARY.iter().filter(|e| e.0 == c).count();
                    (c.clone(), n)
                })
                .collect()
        } else {
            Vec::new()
        };
        if by_name {
            packages.sort_by(|a, b| model::natural_cmp(&a.0, &b.0));
        }
        if reverse {
            packages.reverse();
        }
        let editing = self.snippet_edit.as_ref().map(|s| s.id);

        let mut act: Option<(String, String, String, Option<Snippet>, &str)> = None;
        let mut open: Option<Option<String>> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            const GAP: f32 = 9.0;
            let w = card_width(ui.available_width(), 240.0, GAP);
            if let (Some(f), false) = (&filter, searching) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if ui.link(RichText::new(t!("Alle Snippets", "All snippets")).color(theme::ACCENT())).clicked() {
                        open = Some(None);
                    }
                    ui.label(RichText::new("›").color(theme::TEXT_DIM()));
                    ui.label(RichText::new(crate::i18n::tr(if f.is_empty() { MINE } else { f.as_str() })).font(crate::theme::heavy(16.0)));
                });
                ui.add_space(10.0);
            }
            if !packages.is_empty() {
                kit::eyebrow(ui, t!("Pakete", "Packages"));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(GAP, GAP);
                    for (p, n) in &packages {
                        if group_card(ui, crate::i18n::tr(p), &tf!("{n} Snippets", "{n} snippets"), w).on_hover_text(t!("Paket öffnen", "Open package")).clicked() {
                            open = Some(Some(p.clone()));
                        }
                    }
                });
                ui.add_space(16.0);
            }
            kit::eyebrow(ui, if searching { t!("Suchergebnis aus allen Kategorien", "Search results from all categories") } else { "Snippets" });
            ui.add_space(4.0);
            if entries.is_empty() {
                let hint = if searching {
                    t!("Keine Treffer – versuchen Sie einen anderen Suchbegriff.", "No results – try a different search term.")
                } else {
                    t!("Noch keine eigenen Snippets. „+ Neues Snippet“ legt eins an; die Pakete oben bringen fertige Befehle mit.", "No snippets of your own yet. “+ New snippet” creates one; the packages above bring ready-made commands.")
                };
                ui.label(RichText::new(hint).color(theme::TEXT_DIM()));
                return;
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(GAP, GAP);
                for (c, n, cmd, own) in &entries {
                    let sel = own.as_ref().is_some_and(|s| Some(s.id) == editing);
                    let r = snippet_card(ui, n, cmd, w, sel);
                    let pick = |what: &'static str| Some((c.clone(), n.clone(), cmd.clone(), own.clone(), what));
                    if r.double_clicked() {
                        // A double click opens the target list.
                        act = pick("targets");
                    } else if r.clicked() {
                        act = pick(if own.is_some() { "edit" } else { "adopt" });
                    }
                    r.context_menu(|ui| {
                        if ui.button(t!("Auf Zielen ausführen", "Run on targets")).clicked() {
                            act = pick("targets");
                            ui.close();
                        }
                        if ui.button(t!("Im Terminal ausführen", "Run in terminal")).clicked() {
                            act = pick("run");
                            ui.close();
                        }
                        if ui.button(t!("Befehl kopieren", "Copy command")).clicked() {
                            act = pick("copy");
                            ui.close();
                        }
                        let edit = if own.is_some() { (t!("Bearbeiten", "Edit"), "edit") } else { (t!("Als eigenes anpassen", "Customize as own"), "adopt") };
                        if ui.button(edit.0).clicked() {
                            act = pick(edit.1);
                            ui.close();
                        }
                        if own.is_some() {
                            // Snippet menu: Run, …, Duplicate, Remove.
                            if ui.button(t!("Duplizieren", "Duplicate")).clicked() {
                                act = pick("duplicate");
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(RichText::new(t!("Löschen", "Delete")).color(theme::DANGER_TEXT())).clicked() {
                                act = pick("delete");
                                ui.close();
                            }
                        }
                    });
                    r.on_hover_text(RichText::new(cmd).monospace())
                        .on_hover_text(t!("Klick: bearbeiten · Doppelklick: auf den Ziel-Hosts ausführen · Rechtsklick: mehr", "Click: edit · Double-click: run on the target hosts · Right-click: more"));
                }
            });
        });
        if let Some(f) = open {
            self.snippet_filter = f;
        }
        if let Some((cat, name, cmd, own, what)) = act {
            match what {
                "run" => self.run_snippet(&ctx, &cmd),
                "targets" => {
                    // The target list opens on the right
                    // (saved targets already ticked), and "Ausführen" starts it there.
                    self.snippet_edit = match own {
                        Some(s) => Some(s),
                        None => Some(Snippet { id: self.vault.new_id(), name, command: cmd, group: cat }),
                    };
                    self.toast(&ctx, t!("Hosts rechts unter „Ziele“ ankreuzen, dann „Ausführen“", "Check hosts on the right under “Targets”, then “Run”"));
                }
                "copy" => {
                    ctx.copy_text(cmd);
                    self.toast(&ctx, t!("Befehl kopiert", "Command copied"));
                }
                "edit" => self.snippet_edit = own,
                "duplicate" => {
                    if let Some(sn) = own {
                        let name = {
                            let names: Vec<&str> = self.vault.snippets.iter().map(|x| x.name.as_str()).collect();
                            model::copy_name(&sn.name, &names)
                        };
                        let copy = Snippet { id: self.vault.new_id(), name, ..sn };
                        self.vault.snippets.push(copy);
                        self.dirty = true;
                    }
                }
                "adopt" => {
                    let id = self.vault.new_id();
                    self.snippet_edit = Some(Snippet { id, name, command: cmd, group: cat });
                }
                "delete" => {
                    if let Some(sn) = own {
                        self.confirm = Some(Confirm::DeleteSnippet(sn.id));
                    }
                }
                _ => {}
            }
        }
    }

    // ── Settings ────────────────────────────────────────────────────────

    /// Puts the saved settings into effect (interface size, keep-alive).
    pub(crate) fn apply_settings(&self, ctx: &egui::Context) {
        self.follow_scheme(ctx);
        let zoom = if self.vault.ui_zoom < 0.5 { 1.0 } else { self.vault.ui_zoom };
        if (ctx.zoom_factor() - zoom).abs() > 0.001 {
            ctx.set_zoom_factor(zoom);
        }
        model::KEEPALIVE_SECS.store(self.vault.keepalive(), std::sync::atomic::Ordering::Relaxed);
        crate::safety::set(&self.vault.safety);
        crate::term::COPY_PASTE.store(!self.vault.no_copy_on_select, std::sync::atomic::Ordering::Relaxed);
    }

    /// Puts the colour choice into effect. "Automatisch"
    /// follows the system's colour
    /// mode and changes along with it; called every frame, it only restyles on a change.
    pub(crate) fn follow_scheme(&self, ctx: &egui::Context) {
        // Empty (never chosen) = the classic dark look the person asked to keep.
        let dark = match self.vault.ui_scheme.as_str() {
            "hell" => false,
            "auto" => ctx.system_theme() != Some(egui::Theme::Light),
            _ => true,
        };
        theme::set_scheme(ctx, dark);
    }

    pub(crate) fn settings_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.heading(t!("Einstellungen", "Settings"));
        ui.label(RichText::new(t!("Änderungen gelten sofort und werden automatisch gespeichert.", "Changes take effect immediately and are saved automatically.")).color(theme::TEXT_DIM()));
        ui.add_space(12.0);
        let before = (
            self.vault.terminal_font_size,
            self.vault.ui_zoom,
            self.vault.ui_scheme.clone(),
            self.vault.local_shell.clone(),
            self.vault.keepalive_secs,
            self.vault.history_off,
            self.vault.no_copy_on_select,
            self.vault.no_auto_import,
            self.vault.rustdesk_server.clone(),
        );
        let mut open_folder = false;
        let mut exchange_act: Option<bool> = None;
        let mut clear_history = false;
        let mut ssh_config_now = false;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let row = |ui: &mut egui::Ui, title: &str, hint: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() * 0.45).clamp(260.0, 420.0));
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(RichText::new(title));
                        if !hint.is_empty() {
                            ui.label(RichText::new(hint).small().color(theme::TEXT_DIM()));
                        }
                    });
                    add(ui);
                });
                ui.add_space(10.0);
            };

            settings_group(ui, t!("Darstellung", "Appearance"), |ui| {
                // Both words, so that it can be found in either language.
                row(ui, "Sprache · Language", t!("Gilt nur für dieses Gerät", "Applies to this device only"), &mut |ui| {
                    ui.horizontal(|ui| {
                        let now = crate::i18n::choice();
                        for c in [crate::i18n::Choice::System, crate::i18n::Choice::German, crate::i18n::Choice::English] {
                            if kit::choice(ui, now == c, c.label()).clicked() && now != c {
                                crate::i18n::set(c);
                            }
                        }
                    });
                });
                row(ui, t!("Farben", "Colors"), t!("Dunkel ist die klassische Darstellung; Automatisch folgt dem System", "Dark is the classic look; Automatic follows the system"), &mut |ui| {
                    ui.horizontal(|ui| {
                        let current = if self.vault.ui_scheme == "dunkel" { "" } else { self.vault.ui_scheme.as_str() };
                        let current = current.to_string();
                        for (key, label) in [("", t!("Dunkel (klassisch)", "Dark (classic)")), ("hell", t!("Hell", "Light")), ("auto", t!("Automatisch", "Automatic"))] {
                            if kit::choice(ui, current == key, label).clicked() {
                                self.vault.ui_scheme = key.to_string();
                            }
                        }
                    });
                });
                row(ui, t!("Größe der Oberfläche", "Interface size"), t!("Alles im Fenster größer oder kleiner", "Everything in the window larger or smaller"), &mut |ui| {
                    let mut z = if self.vault.ui_zoom < 0.5 { 1.0 } else { self.vault.ui_zoom };
                    egui::ComboBox::from_id_salt("zoom")
                        .selected_text(format!("{:.0} %", z * 100.0))
                        .show_ui(ui, |ui| {
                            for v in [0.8f32, 0.9, 1.0, 1.1, 1.25, 1.5] {
                                ui.selectable_value(&mut z, v, format!("{:.0} %", v * 100.0));
                            }
                        });
                    self.vault.ui_zoom = z;
                });
            });

            settings_group(ui, "Terminal", |ui| {
                row(ui, t!("Schriftgröße", "Font size"), t!("Größe der Schrift in den Terminal-Tabs", "Font size in the terminal tabs"), &mut |ui| {
                    ui.add(
                        egui::Slider::new(&mut self.vault.terminal_font_size, 9.0..=28.0)
                            .step_by(1.0)
                            .fixed_decimals(0)
                            .suffix(" pt"),
                    );
                });
                row(ui, t!("Zeilenpuffer", "Scrollback"), t!("Zeilen, die ein Tab zum Zurückscrollen behält; 0 = Maximum (20 000). Gilt für neue Tabs.", "Lines a tab keeps for scrolling back; 0 = maximum (20,000). Applies to new tabs."), &mut |ui| {
                    let mut rows = self.vault.scrollback_rows.unwrap_or(crate::term::SCROLLBACK_DEFAULT as u32);
                    if ui
                        .add(egui::DragValue::new(&mut rows).range(0..=crate::term::SCROLLBACK_MAX as u32).speed(100).suffix(t!(" Zeilen", " lines")))
                        .changed()
                    {
                        self.vault.scrollback_rows = Some(rows);
                    }
                });
                row(ui, t!("Lokales Terminal", "Local terminal"), t!("Programm für „Lokales Terminal“", "Program for “Local terminal”"), &mut |ui| {
                    let shells: &[(&str, &str)] = if cfg!(windows) {
                        &[
                            ("", "Windows PowerShell"),
                            ("pwsh.exe", "PowerShell 7"),
                            ("cmd.exe", t!("Eingabeaufforderung", "Command Prompt")),
                            ("wsl.exe", "Linux (WSL)"),
                        ]
                    } else {
                        &[("", t!("Standard-Shell", "Default shell")), ("/bin/zsh", "zsh"), ("/bin/bash", "bash")]
                    };
                    let current = shells
                        .iter()
                        .find(|s| s.0 == self.vault.local_shell.trim())
                        .map(|s| s.1)
                        .unwrap_or(shells[0].1);
                    egui::ComboBox::from_id_salt("shell").selected_text(current).width(200.0).show_ui(ui, |ui| {
                        for &(value, label) in shells {
                            if ui.selectable_label(self.vault.local_shell.trim() == value, label).clicked() {
                                self.vault.local_shell = value.to_string();
                            }
                        }
                    });
                });
            });

            settings_group(ui, t!("Verbindungen", "Connections"), |ui| {
                row(
                    ui,
                    t!("Verbindung wach halten", "Keep connection alive"),
                    t!("Sendet regelmäßig ein Lebenszeichen, damit ruhende Sitzungen nicht getrennt werden", "Sends a keepalive at regular intervals so idle sessions are not disconnected"),
                    &mut |ui| {
                        let label = |s: u32| {
                            if s == 0 {
                                t!("Aus", "Off").to_string()
                            } else if s == model::DEFAULT_KEEPALIVE_SECS {
                                tf!("alle {s} Sekunden (Vorgabe)", "every {s} seconds (default)")
                            } else {
                                tf!("alle {s} Sekunden", "every {s} seconds")
                            }
                        };
                        let mut v = self.vault.keepalive();
                        egui::ComboBox::from_id_salt("keepalive").selected_text(label(v)).width(240.0).show_ui(ui, |ui| {
                            for s in [0u32, 15, 30, 60, 120] {
                                ui.selectable_value(&mut v, s, label(s));
                            }
                        });
                        if v != self.vault.keepalive() {
                            self.vault.keepalive_secs = v;
                            self.vault.keepalive_chosen = true;
                        }
                    },
                );
                row(
                    ui,
                    t!("Hosts aus .ssh/config", "Hosts from .ssh/config"),
                    t!("Neue Einträge der SSH-Konfiguration dieses PCs automatisch als Hosts übernehmen (gelöschte bleiben gelöscht)", "Automatically adopt new entries from this PC's SSH configuration as hosts (deleted ones stay deleted)"),
                    &mut |ui| {
                        let mut on = !self.vault.no_auto_import;
                        let label = if on { t!("Automatisch", "Automatic") } else { t!("Aus", "Off") };
                        kit::switch(ui, &mut on);
                        ui.label(label);
                        self.vault.no_auto_import = !on;
                        if ui.button(t!("Jetzt übernehmen", "Apply now")).on_hover_text(t!("Übernimmt neue Hosts aus .ssh/config sofort", "Imports new hosts from .ssh/config immediately")).clicked() {
                            ssh_config_now = true;
                        }
                    },
                );
                row(
                    ui,
                    t!("Markieren kopiert, Rechtsklick fügt ein", "Selecting copies, right-click pastes"),
                    t!("Im Terminal: Text mit der Maus markieren kopiert ihn, ein Rechtsklick fügt ein", "In the terminal: selecting text with the mouse copies it, a right click pastes"),
                    &mut |ui| {
                        let mut on = !self.vault.no_copy_on_select;
                        let label = if on { t!("An", "On") } else { t!("Aus", "Off") };
                        kit::switch(ui, &mut on);
                        ui.label(label);
                        self.vault.no_copy_on_select = !on;
                    },
                );
                row(ui, t!("Verlauf führen", "Keep history"), t!("Geöffnete Verbindungen im Verlauf merken", "Remember opened connections in History"), &mut |ui| {
                    let mut on = !self.vault.history_off;
                    let label = if on { t!("An", "On") } else { t!("Aus", "Off") };
                    kit::switch(ui, &mut on);
                        ui.label(label);
                    self.vault.history_off = !on;
                    if ui.button(t!("Verlauf leeren", "Clear history")).clicked() {
                        clear_history = true;
                    }
                });
            });

            settings_group(ui, "RustDesk", |ui| self.rustdesk_settings(ui));

            settings_group(ui, "Vaultwarden", |ui| self.tresor_settings(ui));

            // For the pictures: `--view sicherheit` shows this part.
            if self.demo && std::env::args().any(|a| a == "sicherheit") {
                ui.scroll_to_cursor_animation(Some(egui::Align::TOP), egui::style::ScrollAnimation::none());
            }
            settings_group(ui, t!("Sicherheit und Freigaben", "Security and sharing"), |ui| {
                self.safety_settings(ui);
                ui.separator();
                ui.add_space(6.0);
                self.security_settings(ui);
            });

            settings_group(ui, t!("Daten", "Data"), |ui| {
                let path = Vault::path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                row(ui, t!("Speicherort", "Storage location"), t!("Hosts, Snippets, Regeln und Einstellungen", "Hosts, snippets, rules and settings"), &mut |ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&path).monospace().small().color(theme::TEXT_DIM()));
                        if ui.button(t!("Ordner öffnen", "Open folder")).clicked() {
                            open_folder = true;
                        }
                    });
                });
                row(
                    ui,
                    t!("Verschlüsseltes Backup", "Encrypted backup"),
                    t!("Hosts, Snippets, Einstellungen, Verlauf, SSH-Schlüssel und SSH-Konfiguration in einer passwortgeschützten Datei – zum Sichern und für ein weiteres Gerät", "Hosts, snippets, settings, history, SSH keys and SSH configuration in one password-protected file – for backup and for another device"),
                    &mut |ui| {
                        if ui.button(t!("Backup erstellen …", "Create backup …")).clicked() {
                            exchange_act = Some(true);
                        }
                        if ui.button(t!("Backup einlesen …", "Import backup …")).clicked() {
                            exchange_act = Some(false);
                        }
                    },
                );
                row(ui, t!("SSH-Programm", "SSH program"), t!("Wird für alle Verbindungen verwendet", "Used for all connections"), &mut |ui| {
                    ui.label(RichText::new(model::ssh_program("ssh")).monospace().small().color(theme::TEXT_DIM()));
                });
            });

            settings_group(ui, t!("Über", "About"), |ui| {
                ui.label(RichText::new(tf!("Remotes! Commander {} (früher SSH Commander)", "Remotes! Commander {} (formerly SSH Commander)", env!("CARGO_PKG_VERSION"))).font(crate::theme::heavy(16.0)));
                ui.label(RichText::new(tf!("Stand {} · {}", "Build {} · {}", env!("RC_COMMIT"), crate::updates::platform())).small().color(theme::TEXT_DIM()))
                    .on_hover_text(t!("Der Commit, aus dem diese Fassung gebaut ist – auf allen Geräten gleich, wenn sie gleich sind", "The commit this version was built from – identical on all devices if they match"));
                ui.label(
                    RichText::new(t!("Kennwörter für Server speichert die App nur verschlüsselt; Schlüssel bleiben in Ihrem Ordner .ssh.", "The app stores passwords for servers only in encrypted form; keys stay in your .ssh folder."))
                        .color(theme::TEXT_DIM()),
                );
            });
        });
        let after = (
            self.vault.terminal_font_size,
            self.vault.ui_zoom,
            self.vault.ui_scheme.clone(),
            self.vault.local_shell.clone(),
            self.vault.keepalive_secs,
            self.vault.history_off,
            self.vault.no_copy_on_select,
            self.vault.no_auto_import,
            self.vault.rustdesk_server.clone(),
        );
        if before != after {
            self.dirty = true;
            self.apply_settings(&ctx);
        }
        if ssh_config_now {
            let n = if self.demo { 0 } else { self.vault.import_ssh_config() };
            self.dirty |= n > 0;
            let msg = if n == 0 { t!("Keine neuen Hosts in .ssh/config gefunden", "No new hosts found in .ssh/config").to_string() } else { tf!("{n} Hosts übernommen", "{n} hosts imported") };
            self.toast(&ctx, msg);
        }
        if clear_history {
            self.confirm = Some(Confirm::ClearHistory);
        }
        match exchange_act {
            Some(true) => self.request_export(&ctx),
            Some(false) => self.exchange_start_import(&ctx),
            None => {}
        }
        if open_folder {
            if let Some(dir) = Vault::path().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
                let _ = std::fs::create_dir_all(&dir);
                model::open_folder(&dir);
            }
        }
    }

    // ── Known hosts ─────────────────────────────────────────────────────

    pub(crate) fn known_view(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(t!("Bekannte Hosts", "Known hosts"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(t!("Aktualisieren", "Refresh")).clicked() {
                    self.reload_known();
                }
            });
        });
        ui.label(
            RichText::new(t!("Server, deren Identität Sie auf diesem Rechner schon bestätigt haben.", "Servers whose identity you have already confirmed on this computer."))
                .color(theme::TEXT_DIM()),
        );
        ui.add_space(12.0);
        if self.known.is_empty() {
            empty_state(ui, t!("Keine bekannten Hosts", "No known hosts"), t!("Sie erscheinen nach Ihrer ersten Verbindung zu einem Server.", "They appear after your first connection to a server."));
            return;
        }
        let mut remove = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let shown = kit::first_ones(ui, "bekannte", self.known.len(), 20);
            for k in self.known.iter().take(shown) {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        icon_square(ui, Section::KnownHosts, theme::SYMBOL());
                        ui.vertical(|ui| {
                            ui.set_max_width(ui.available_width() - 130.0);
                            ui.add(egui::Label::new(RichText::new(&k.hosts).font(theme::heavy(16.0))).wrap());
                            ui.label(
                                RichText::new(format!("{}  ·  …{}", k.kind, k.key_tail))
                                    .monospace()
                                    .size(13.0)
                                    .color(theme::TEXT_DIM()),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .button(t!("Vergessen", "Forget"))
                                .on_hover_text(t!("Beim nächsten Mal werden Sie erneut gefragt, ob Sie dem Server vertrauen", "Next time you will be asked again whether you trust the server"))
                                .clicked()
                            {
                                remove = Some((k.line_no, k.hosts.clone()));
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
            kit::more_link(ui, "bekannte", self.known.len(), 20);
            ui.add_space(12.0);
        });
        if let Some((l, h)) = remove {
            self.confirm = Some(Confirm::DeleteKnown(l, h));
        }
    }

    // ── History ─────────────────────────────────────────────────────────

    pub(crate) fn history_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.heading(t!("Verlauf", "History"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !self.vault.history.is_empty() && ui.button(t!("Verlauf leeren …", "Clear history …")).clicked() {
                    self.confirm = Some(Confirm::ClearHistory);
                }
            });
        });
        ui.add_space(4.0);
        if self.vault.history.is_empty() {
            empty_state(ui, t!("Noch nichts", "Nothing yet"), t!("Ihre Verbindungen erscheinen hier.", "Your connections appear here."));
            return;
        }
        let mut again: Option<(String, String)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let shown = kit::first_ones(ui, "verlauf", self.vault.history.len(), 12);
            let mut part = "";
            for e in self.vault.history.iter().take(shown) {
                // By age, not by calendar day: that needs no time zone.
                let p = match model::now().saturating_sub(e.time) {
                    0..=86399 => t!("Letzte 24 Stunden", "Last 24 hours"),
                    86400..=604799 => t!("Letzte 7 Tage", "Last 7 days"),
                    _ => t!("Früher", "Earlier"),
                };
                if p != part {
                    ui.add_space(12.0);
                    kit::eyebrow(ui, p);
                    ui.add_space(4.0);
                    part = p;
                }
                let kind = if e.kind == "Schnellverbindung" { t!("Schnellverbindung", "Quick connection") } else { e.kind.as_str() };
                ui.horizontal(|ui| {
                    ui.set_min_height(52.0);
                    let proto = Protocol::ALL.into_iter().find(|p| e.kind.starts_with(p.short()));
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(42.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, 10.0, proto.map_or(theme::SURFACE_HI(), |p| theme::tint(theme::PROTO(p), 0.16)));
                    match proto {
                        Some(p) => protocol_icon(ui.painter(), p, r.center(), theme::PROTO(p)),
                        None => nav_icon(ui.painter(), Section::History, r.center(), theme::SYMBOL()),
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let can = e.kind.starts_with("SSH") || e.kind == "Schnellverbindung";
                        if can && ui.button(t!("Erneut verbinden", "Reconnect")).clicked() {
                            again = Some((e.host_label.clone(), e.target.clone()));
                        }
                        ui.label(RichText::new(model::ago(e.time)).small().color(theme::TEXT_DIM()));
                        let w = ui.available_width();
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.add_space(5.0);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(RichText::new(fit(ui, &e.host_label, theme::heavy(16.0), w)).font(theme::heavy(16.0)));
                            let line = format!("{kind} · {}", e.target);
                            ui.label(RichText::new(fit(ui, &line, egui::FontId::proportional(14.0), w)).small().color(theme::TEXT_DIM()));
                        });
                    });
                });
            }
            ui.add_space(6.0);
            kit::more_link(ui, "verlauf", self.vault.history.len(), 12);
            ui.add_space(12.0);
        });
        if let Some((label, target)) = again {
            match self.vault.hosts.iter().find(|h| h.display_name() == label).map(|h| h.id) {
                Some(id) => self.connect(&ctx, id),
                None => {
                    self.quick = target;
                    self.quick_connect(&ctx);
                }
            }
        }
    }

    // ── Overlays ────────────────────────────────────────────────────────

    pub(crate) fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.confirm else { return };
        let (title, text, yes_label) = match c {
            Confirm::DeleteHost(id) => (
                t!("Host löschen?", "Delete host?"),
                {
                    let name = self.vault.host(*id).map(|h| h.display_name().to_string()).unwrap_or_default();
                    if crate::sync::is_on() {
                        tf!("„{name}“ wird mit allen Verbindungen und gespeicherten Kennwörtern gelöscht – beim nächsten Abgleich auch auf Ihren anderen Geräten.", "“{name}” is deleted with all connections and saved passwords – at the next sync also on your other devices.")
                    } else {
                        tf!("„{name}“ wird mit allen Verbindungen und gespeicherten Kennwörtern gelöscht.", "“{name}” is deleted with all connections and saved passwords.")
                    }
                },
                t!("Löschen", "Delete"),
            ),
            Confirm::DeleteSnippet(id) => (
                t!("Snippet löschen?", "Delete snippet?"),
                tf!("„{}“ wird gelöscht.", "“{}” will be deleted.", self.vault.snippets.iter().find(|s| s.id == *id).map(|s| s.name.clone()).unwrap_or_default()),
                t!("Löschen", "Delete"),
            ),
            Confirm::DeleteForward(id) => (
                t!("Regel löschen?", "Delete rule?"),
                tf!("„{}“ wird gelöscht. Läuft der Tunnel, wird er beendet.", "“{}” will be deleted. If the tunnel is running, it is stopped.", self.vault.forwards.iter().find(|f| f.id == *id).map(|f| f.label.clone()).unwrap_or_default()),
                t!("Löschen", "Delete"),
            ),
            Confirm::DeleteWorkspace(id) => (
                t!("Arbeitsbereich löschen?", "Delete workspace?"),
                tf!("„{}“ wird gelöscht. Die Hosts darin bleiben.", "“{}” will be deleted. The hosts in it stay.", self.vault.workspaces.iter().find(|w| w.id == *id).map(|w| w.name.clone()).unwrap_or_default()),
                t!("Löschen", "Delete"),
            ),
            Confirm::ClearHistory => (
                t!("Verlauf leeren?", "Clear history?"),
                t!("Alle Einträge im Verlauf werden gelöscht. Hosts und Verbindungen bleiben.", "All entries in the history are deleted. Hosts and connections stay.").to_string(),
                t!("Leeren", "Clear"),
            ),
            Confirm::SyncOff => (
                t!("Dieses Gerät trennen?", "Disconnect this device?"),
                t!("Es gleicht nicht mehr ab. Die Daten hier und am gemeinsamen Speicherort bleiben erhalten. Zum erneuten Verbinden brauchen Sie das Sync-Passwort.", "It no longer syncs. The data here and in the shared location is kept. To connect again you need the sync password.").to_string(),
                t!("Trennen", "Disconnect"),
            ),
            Confirm::SyncDevice(_, name) => (
                t!("Gerät entfernen?", "Remove device?"),
                tf!("„{name}“ verschwindet aus der Liste. Wird es noch benutzt, meldet es sich beim nächsten Abgleich von selbst wieder an.", "“{name}” disappears from the list. If it is still in use, it registers itself again at the next sync."),
                t!("Entfernen", "Remove"),
            ),
            Confirm::Sleep(id, left) => (
                if *left { t!("Wieder schlafen legen?", "Put back to sleep?") } else { t!("Schlafen legen?", "Put to sleep?") },
                {
                    let name = self.vault.host(*id).map(|h| h.display_name().to_string()).unwrap_or_default();
                    if *left {
                        tf!("„{name}“ wurde für diese Verbindung geweckt, und der letzte Tab dazu ist zu.", "“{name}” was woken for this connection, and its last tab is closed.")
                    } else {
                        tf!("„{name}“ geht in den Ruhezustand. Offene Verbindungen dorthin brechen ab.", "“{name}” goes to sleep. Open connections to it break off.")
                    }
                },
                t!("Schlafen legen", "Put to sleep"),
            ),
            Confirm::DeleteKnown(_, h) => (
                t!("Diesen Server vergessen?", "Forget this server?"),
                tf!("{h} wird aus known_hosts entfernt. Eine Sicherungskopie bleibt daneben liegen.", "{h} will be removed from known_hosts. A backup copy is kept next to it."),
                t!("Vergessen", "Forget"),
            ),
        };
        let mut answer = None;
        // Nothing is lost by going to sleep: no red button, and the other answer says what it does.
        let harmless = matches!(c, Confirm::Sleep(..));
        let no_label = if matches!(c, Confirm::Sleep(_, true)) { t!("Wach lassen", "Leave awake") } else { t!("Abbrechen", "Cancel") };
        crate::kit::modal(ctx, "confirm", |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(title).font(theme::heavy(20.0)));
            ui.add_space(6.0);
            ui.label(text);
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let yes = if harmless {
                    crate::widgets::accent_button(ui, yes_label)
                } else {
                    ui.add(egui::Button::new(RichText::new(yes_label).font(theme::heavy(15.5)).color(theme::DANGER_TEXT())).fill(theme::DANGER_BG()).stroke(Stroke::new(1.0, theme::DANGER_LINE())))
                };
                if yes.clicked() {
                    answer = Some(true);
                }
                if ui.button(no_label).clicked() {
                    answer = Some(false);
                }
            });
        });
        if let Some(yes) = answer {
            let c = self.confirm.take().unwrap();
            if yes {
                match c {
                    Confirm::DeleteHost(id) => {
                        self.vault.hosts.retain(|h| h.id != id);
                        if self.editor.as_ref().map(|e| e.0.id) == Some(id) {
                            self.editor = None;
                        }
                        self.selected = None;
                        self.dirty = true;
                    }
                    Confirm::DeleteSnippet(id) => {
                        self.vault.snippets.retain(|x| x.id != id);
                        if self.snippet_edit.as_ref().is_some_and(|s| s.id == id) {
                            self.snippet_edit = None;
                        }
                        self.dirty = true;
                    }
                    Confirm::DeleteForward(id) => {
                        if let Some(mut c) = self.tunnels.remove(&id) {
                            let _ = c.kill();
                        }
                        self.tunnel_errors.remove(&id);
                        self.vault.forwards.retain(|x| x.id != id);
                        self.dirty = true;
                    }
                    Confirm::DeleteWorkspace(id) => {
                        self.vault.workspaces.retain(|w| w.id != id);
                        self.ws_edit = None;
                        self.dirty = true;
                    }
                    Confirm::ClearHistory => {
                        self.vault.clear_history();
                        self.dirty = true;
                        self.toast(ctx, t!("Verlauf geleert", "History cleared"));
                    }
                    Confirm::SyncOff => self.sync_disconnect(ctx),
                    Confirm::Sleep(id, _) => self.put_to_sleep(ctx, id),
                    Confirm::SyncDevice(id, _) => self.sync_remove_device(ctx, &id),
                    Confirm::DeleteKnown(line, _) => {
                        if !self.demo {
                            self.remove_known(line);
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn toast_ui(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let Some((msg, until)) = &self.toast else { return };
        if now > *until {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
        egui::Area::new(egui::Id::unique("toast"))
            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-20.0, -20.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(theme::SURFACE_HI())
                    .stroke(Stroke::new(1.0, theme::BORDER()))
                    .corner_radius(12)
                    .inner_margin(Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        ui.label(msg.as_str());
                    });
            });
    }
}

fn fingerprint(pub_path: &std::path::Path) -> String {
    let mut cmd = Command::new(model::ssh_program("ssh-keygen"));
    cmd.arg("-lf").arg(pub_path).stdin(Stdio::null()).stderr(Stdio::null());
    hidden(&mut cmd);
    crate::keyguard::output_within(cmd, crate::keyguard::AGENT_LIMIT)
        .and_then(Result::ok)
        .map(|o| {
            String::from_utf8_lossy(&o.stdout).split_whitespace().nth(1).unwrap_or("").to_string()
        })
        .unwrap_or_default()
}

impl App {
    /// The server the built-in RustDesk client uses. Kept in the vault and synced, so
    /// every device reaches the same server without RustDesk installed.
    fn rustdesk_settings(&mut self, ui: &mut egui::Ui) {
        use rd_core::config::{OPT_CUSTOM_RENDEZVOUS, OPT_KEY, OPT_RELAY};
        let edit = |ui: &mut egui::Ui, map: &mut std::collections::BTreeMap<String, String>, key: &str, title: &str, hint: &str, secret: bool| {
            ui.label(RichText::new(title).font(crate::theme::heavy(16.0)));
            let mut v = map.get(key).cloned().unwrap_or_default();
            let old = v.clone();
            if secret {
                crate::app::password_field(ui, &mut v);
            } else {
                ui.add(egui::TextEdit::singleline(&mut v).hint_text(hint).desired_width(360.0));
            }
            if !secret || !hint.is_empty() {
                ui.label(RichText::new(hint).small().color(theme::TEXT_DIM()));
            }
            if v != old {
                if v.trim().is_empty() {
                    map.remove(key);
                } else {
                    map.insert(key.to_string(), v.trim().to_string());
                }
            }
            ui.add_space(8.0);
        };
        let map = &mut self.vault.rustdesk_server;
        edit(ui, map, OPT_CUSTOM_RENDEZVOUS, "ID-Server", t!("z. B. rustdesk.example.de – leer = RustDesks öffentlicher Server", "e.g. rustdesk.example.de – empty = RustDesk's public server"), false);
        edit(ui, map, OPT_RELAY, t!("Relay-Server", "Relay server"), t!("leer = derselbe Rechner wie der ID-Server", "empty = same computer as the ID server"), false);
        edit(ui, map, OPT_KEY, t!("Schlüssel des Servers", "Server key"), t!("der öffentliche Schlüssel (id_ed25519.pub auf dem Server)", "the public key (id_ed25519.pub on the server)"), true);
        let (cfg, _) = crate::rustdesk_tab::server_config(&self.vault.rustdesk_server);
        let server = cfg.rendezvous_servers().first().map(|s| s.to_string()).unwrap_or_default();
        let key = match cfg.key_status() {
            "kein Schlüssel" => t!("kein Schlüssel", "no key"),
            "Schlüssel gesetzt" => t!("Schlüssel gesetzt", "key set"),
            _ => t!("Schlüssel ungültig", "key invalid"),
        };
        ui.label(RichText::new(tf!("Wird benutzt: {server} · Relay {} · {}", "In use: {server} · Relay {} · {}", cfg.relay_server(), key)).small().color(theme::TEXT_DIM()));
        ui.horizontal(|ui| {
            let installed = rd_core::Config::from_rustdesk().filter(|c| !c.get(OPT_CUSTOM_RENDEZVOUS).is_empty());
            if ui
                .add_enabled(installed.is_some(), egui::Button::new(t!("Vom installierten RustDesk übernehmen", "Import from installed RustDesk")))
                .on_hover_text(t!("ID-Server, Relay und Schlüssel aus den Einstellungen des RustDesk auf diesem PC", "ID server, relay and key from the settings of RustDesk on this PC"))
                .on_disabled_hover_text(t!("Das RustDesk auf diesem PC hat keinen eigenen Server eingetragen", "The RustDesk on this PC has no server of its own configured"))
                .clicked()
            {
                if let Some(c) = installed {
                    self.vault.rustdesk_server = crate::rustdesk_tab::to_stored(&c);
                }
            }
            if ui.button(t!("Öffentlichen Server nutzen", "Use public server")).on_hover_text(t!("Eigene Einträge leeren", "Clear custom entries")).clicked() {
                self.vault.rustdesk_server.clear();
            }
        });
    }
}

fn settings_group(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    kit::eyebrow(ui, title);
    ui.add_space(4.0);
    card(ui, |ui| {
        ui.add_space(4.0);
        add(ui);
    });
    ui.add_space(14.0);
}

impl App {
    /// "Als veraltet markieren": says what happens, and only then does it.
    fn key_retire_dialog(&mut self, ctx: &egui::Context) {
        let Some(keys) = self.key_retire.clone() else { return };
        let (mut go, mut close) = (false, false);
        crate::kit::modal(ctx, "key_retire", |ui| {
            ui.set_width(520.0);
            ui.heading(if keys.len() == 1 { t!("Schlüssel als veraltet markieren", "Mark key as obsolete").to_string() } else { tf!("{} Schlüssel als veraltet markieren", "Mark {} keys as outdated", keys.len()) });
            ui.label(
                RichText::new(
                    t!("Kein Gerät übernimmt diese Schlüssel mehr, und jedes entfernt seine Kopie beim nächsten Abgleich – dieses \
                     Gerät sofort, aus dem Ordner .ssh. Das lässt sich nicht zurücknehmen.", "No device adopts these keys any more, and each removes its copy at the next sync – this device immediately, from the .ssh folder. This cannot be undone."),
                )
                .color(theme::TEXT_DIM()),
            );
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for (fp, name) in &keys {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(if name.is_empty() { t!("ohne Namen", "unnamed") } else { name }).font(crate::theme::heavy(16.0)));
                        ui.label(RichText::new(fp).small().monospace().color(theme::TEXT_DIM()));
                    });
                }
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(t!("Auf den Servern bleibt der öffentliche Teil eingetragen, bis er dort ausgetragen wird (authorized_keys).", "The public part stays on the servers until it is removed there (authorized_keys)."))
                    .small()
                    .color(theme::WARN()),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                go = ui.button(RichText::new(t!("Als veraltet markieren", "Mark as obsolete")).color(theme::DANGER())).clicked();
                close = ui.button(t!("Abbrechen", "Cancel")).clicked();
            });
        });
        if go {
            let removed = self.retire_keys(&keys);
            self.key_retire = None;
            self.retire_text.clear();
            let n = keys.len();
            self.toast(
                ctx,
                if removed.is_empty() {
                    tf!("{n} Schlüssel als veraltet markiert", "{n} keys marked as outdated")
                } else {
                    tf!("{n} Schlüssel als veraltet markiert, hier entfernt: {}", "{n} keys marked as outdated, removed here: {}", removed.join(", "))
                },
            );
        } else if close {
            self.key_retire = None;
        }
    }

    fn key_pass_dialog(&mut self, ctx: &egui::Context) {
        let Some(kp) = &mut self.key_pass else { return };
        let mut close = false;
        let mut go = false;
        crate::kit::modal(ctx, "key_pass", |ui| {
            ui.set_width(420.0);
            ui.heading(tf!("„{}“ mit Passphrase schützen", "Protect “{}” with passphrase", kp.name));
            ui.label(
                RichText::new(
                    t!("Der private Schlüssel wird damit verschlüsselt. Bei jeder Verbindung fragt ssh danach – \
                     außer der Schlüssel ist im SSH-Agent geladen. Die Passphrase lässt sich nicht wiederherstellen.", "The private key is encrypted with it. ssh asks for it on every connection – unless the key is loaded in the SSH agent. The passphrase cannot be recovered."),
                )
                .color(theme::TEXT_DIM()),
            );
            ui.add_space(8.0);
            ui.label("Passphrase");
            ui.add(egui::TextEdit::singleline(&mut kp.pw1).password(true).desired_width(f32::INFINITY));
            ui.label(t!("Passphrase wiederholen", "Repeat passphrase"));
            ui.add(egui::TextEdit::singleline(&mut kp.pw2).password(true).desired_width(f32::INFINITY));
            let short = kp.pw1.chars().count() < 8;
            let differ = kp.pw1 != kp.pw2;
            let hint = if short {
                t!("Mindestens 8 Zeichen.", "At least 8 characters.")
            } else if differ {
                t!("Die Eingaben stimmen nicht überein.", "The entries do not match.")
            } else {
                t!("Bereit.", "Ready.")
            };
            ui.label(RichText::new(hint).small().color(if short || differ { theme::WARN() } else { theme::TEXT_DIM() }));
            if let Some(e) = &kp.error {
                ui.label(RichText::new(e).small().color(theme::DANGER()));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                go = ui.add_enabled(!short && !differ, accent_btn(t!("Verschlüsseln", "Encrypt"))).clicked();
                close = ui.button(t!("Abbrechen", "Cancel")).clicked();
            });
        });
        if close {
            self.key_pass = None;
            return;
        }
        if go {
            let (path, pw) = (kp.path.clone(), kp.pw1.clone());
            match crate::keyguard::set_passphrase(&path, &pw) {
                Ok(()) => {
                    self.key_pass = None;
                    self.reload_keys();
                    self.toast(ctx, t!("Schlüssel ist jetzt mit Passphrase verschlüsselt", "Key is now encrypted with a passphrase"));
                }
                Err(e) => {
                    if let Some(k) = &mut self.key_pass {
                        k.error = Some(e);
                    }
                }
            }
        }
    }
}
