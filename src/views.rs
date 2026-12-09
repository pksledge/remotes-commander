//! The vault sections besides Hosts: keychain, port forwarding, snippets,
//! known hosts and history, plus the confirm dialog and the toast.

use eframe::egui::{self, Align, Align2, Color32, Layout, Margin, RichText, Stroke, Vec2};
use std::process::{Command, Stdio};

use crate::app::{App, Confirm, KeyInfo, KnownHost, hidden};
use crate::library;
use crate::model::{self, Forward, ForwardKind, Snippet, Vault};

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
                hosts = "(verschlüsselter Hostname)".into();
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
            self.toast(ctx, "Geben Sie dem Schlüssel einen einfachen Dateinamen");
            return;
        }
        let path = dir.join(&name);
        if path.exists() {
            self.toast(ctx, "Ein Schlüssel mit diesem Namen existiert bereits");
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
                self.toast(ctx, format!("Schlüssel {name} erstellt"));
                self.keygen.passphrase.clear();
                self.reload_keys();
            }
            _ => self.toast(ctx, "ssh-keygen konnte den Schlüssel nicht erzeugen"),
        }
    }

    // ── Keychain ────────────────────────────────────────────────────────

    pub(crate) fn keychain_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.heading("Schlüsselbund");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("↻  Aktualisieren").clicked() {
                    self.reload_keys();
                }
            });
        });
        ui.label(
            RichText::new("SSH-Schlüssel in Ihrem Ordner .ssh. Nur öffentliche Schlüssel werden angezeigt oder kopiert.")
                .color(theme::TEXT_DIM()),
        );
        ui.add_space(12.0);
        let unprotected = self.keys.iter().filter(|k| k.protected == Some(false)).count();
        let mut enable_agent = false;
        card(ui, |ui| {
            ui.label(RichText::new("Schutz der Schlüssel").strong());
            if unprotected > 0 {
                ui.label(
                    RichText::new(format!(
                        "{unprotected} Schlüssel ohne Passphrase: Sie liegen unverschlüsselt im Ordner .ssh. Mit einer \
                         Passphrase sind sie verschlüsselt – „Mit Passphrase schützen“ bei dem jeweiligen Schlüssel."
                    ))
                    .color(theme::WARN()),
                );
            } else if !self.keys.is_empty() {
                ui.label(RichText::new("Alle Schlüssel sind mit einer Passphrase verschlüsselt.").color(theme::ACCENT()));
            }
            if let Some(note) = &self.agent_note {
                ui.label(RichText::new(note).color(theme::WARN()));
            }
            ui.horizontal(|ui| {
                if self.agent_running {
                    ui.label(
                        RichText::new(if cfg!(windows) {
                            "Windows-SSH-Agent läuft: geladene Schlüssel liegen dort verschlüsselt (Windows-Datenschutz) \
                             und funktionieren ohne Passphrase-Eingabe – auch für Dateien und Tunnel."
                            } else {
                            "SSH-Agent läuft: geladene Schlüssel funktionieren ohne Passphrase-Eingabe – auch für Dateien und Tunnel."
                            })
                        .small()
                        .color(theme::TEXT_DIM()),
                    );
                } else {
                    ui.label(
                        RichText::new(if cfg!(windows) { "Der Windows-SSH-Agent ist aus. Mit ihm muss die Passphrase nicht bei jeder Verbindung eingegeben werden." } else { "Der SSH-Agent ist aus. Mit ihm muss die Passphrase nicht bei jeder Verbindung eingegeben werden." })
                            .small()
                            .color(theme::TEXT_DIM()),
                    );
                    if cfg!(windows) {
                        enable_agent = ui
                            .button("SSH-Agent einschalten …")
                            .on_hover_text("Fragt nach Administratorrechten und startet den Dienst „OpenSSH Authentication Agent“")
                            .clicked();
                    }
                }
            });
        });
        ui.add_space(12.0);
        if enable_agent {
            match crate::keyguard::enable_agent() {
                Ok(()) => self.toast(&ctx, "Bitte die Windows-Abfrage bestätigen, dann „Aktualisieren“"),
                Err(e) => self.toast(&ctx, format!("Konnte nicht gestartet werden: {e}")),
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
            card(ui, |ui| {
                ui.label(RichText::new("Neuen Schlüssel erzeugen").strong());
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut self.keygen.name).desired_width(150.0));
                    ui.label("Typ");
                    egui::ComboBox::from_id_salt("ktype")
                        .selected_text(["Ed25519", "RSA 4096", "ECDSA 521"][self.keygen.kind])
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.keygen.kind, 0, "Ed25519");
                            ui.selectable_value(&mut self.keygen.kind, 1, "RSA 4096");
                            ui.selectable_value(&mut self.keygen.kind, 2, "ECDSA 521");
                        });
                });
                ui.horizontal(|ui| {
                    ui.label("Kommentar");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.keygen.comment)
                            .hint_text("ich@laptop")
                            .desired_width(150.0),
                    );
                    ui.label("Passphrase");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.keygen.passphrase)
                            .password(true)
                            .hint_text("optional")
                            .desired_width(150.0),
                    );
                    generate = accent_button(ui, "Erzeugen").clicked();
                });
            });
            ui.add_space(12.0);
            if self.keys.is_empty() {
                empty_state(ui, "Keine Schlüssel gefunden", "Erzeugen Sie oben einen oder legen Sie Ihr Schlüsselpaar in den Ordner .ssh.");
            }
            for k in &self.keys {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        icon_square(ui, Section::Keychain, theme::HOST_COLORS()[5]);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&k.name).strong());
                            let c = if k.comment.is_empty() { "kein Kommentar" } else { &k.comment };
                            ui.label(RichText::new(format!("{}  ·  {}", k.kind, c)).small().color(theme::TEXT_DIM()));
                            if !k.fingerprint.is_empty() {
                                ui.label(RichText::new(&k.fingerprint).small().monospace().color(theme::TEXT_DIM()));
                            }
                            ui.horizontal(|ui| {
                                match k.protected {
                                    Some(true) => ui.label(RichText::new("Mit Passphrase verschlüsselt").small().color(theme::ACCENT())),
                                    Some(false) => ui.label(RichText::new("Ungeschützt – liegt lesbar im Ordner .ssh").small().color(theme::WARN())),
                                    None => ui.label(RichText::new("Privater Schlüssel nicht lesbar").small().color(theme::TEXT_DIM())),
                                };
                                if k.in_agent {
                                    ui.label(RichText::new("· im SSH-Agent").small().color(theme::ACCENT()));
                                }
                            });
                            let fp = crate::keymarks::fingerprint(&k.public);
                            let (text, color) = match crate::keymarks::verdict(&marks, &fp, &device) {
                                crate::keymarks::Verdict::HomeHere => ("Bleibt nur auf diesem Gerät – wird nicht geteilt", theme::TEXT_DIM()),
                                crate::keymarks::Verdict::Retired => ("Veraltet – wird beim nächsten Abgleich entfernt", theme::WARN()),
                                crate::keymarks::Verdict::Elsewhere => ("Gehört zu einem anderen Gerät – wird beim nächsten Abgleich entfernt", theme::WARN()),
                                crate::keymarks::Verdict::Free if shared.contains(&fp) => ("Wird mit Ihren Geräten geteilt", theme::ACCENT()),
                                crate::keymarks::Verdict::Free => ("Nur auf diesem Gerät", theme::TEXT_DIM()),
                            };
                            ui.label(RichText::new(text).small().color(color));
                        });
                    });
                    // Actions on their own line, so nothing overlaps the details.
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        {
                            if k.protected == Some(false) && accent_button(ui, "Mit Passphrase schützen …").clicked() {
                                protect = Some((k.name.clone(), k.path.clone()));
                            }
                            if self.agent_running && !k.in_agent && ui.button("In SSH-Agent laden").clicked() {
                                to_agent = Some(k.path.clone());
                            }
                            if ui.button("Öffentlichen Schlüssel kopieren").clicked() {
                                copied = Some(k.public.clone());
                            }
                            if ui
                                .button("Schlüssel auf Server eintragen")
                                .on_hover_text(
                                    "Trägt diesen öffentlichen Schlüssel in authorized_keys des Hosts ein – nur wenn er \
                                     dort noch fehlt – und entfernt doppelte Einträge. Die alte Datei bleibt als \
                                     authorized_keys.vorher liegen.",
                                )
                                .clicked()
                            {
                                install = Some(k.public.clone());
                            }
                            let sel = self
                                .install_target
                                .and_then(|id| hosts.iter().find(|h| h.0 == id))
                                .map(|h| h.1.clone())
                                .unwrap_or_else(|| "Host wählen".into());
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
                                        .button("Nicht mehr teilen")
                                        .on_hover_text(
                                            "Der Schlüssel bleibt nur auf diesem Gerät. Die anderen Geräte entfernen ihre Kopie beim \
                                             nächsten Abgleich. Lässt sich mit „Mit meinen Geräten teilen“ zurücknehmen.",
                                        )
                                        .clicked()
                                    {
                                        share = Some((k.name.clone(), fp.clone(), false));
                                    }
                                } else if ui
                                    .button("Mit meinen Geräten teilen")
                                    .on_hover_text("Gibt den Schlüssel (auch den privaten, verschlüsselt) beim Abgleich an Ihre anderen Geräte.")
                                    .clicked()
                                {
                                    share = Some((k.name.clone(), fp.clone(), true));
                                }
                                if ui
                                    .button("Als veraltet markieren …")
                                    .on_hover_text("Der Schlüssel wird auf allen Geräten entfernt und von keinem wieder übernommen.")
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
                ui.label(RichText::new("Veraltete Schlüssel").strong());
                ui.label(
                    RichText::new(
                        "Ein veralteter Schlüssel wird von keinem Gerät mehr übernommen und überall entfernt – auch von einem \
                         Gerät, das lange nicht abgeglichen hat. Die Markierung bleibt bestehen.",
                    )
                    .small()
                    .color(theme::TEXT_DIM()),
                );
                let when = |at: u64| crate::exchange::day_of(at);
                for m in marks.iter().filter(|m| m.state == crate::keymarks::RETIRED) {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(if m.name.is_empty() { "ohne Namen" } else { &m.name }).strong());
                        ui.label(RichText::new(&m.fingerprint).small().monospace().color(theme::TEXT_DIM()));
                        ui.label(RichText::new(format!("· {} · {}", when(m.at), if m.by.is_empty() { "unbekanntes Gerät" } else { &m.by })).small().color(theme::TEXT_DIM()));
                    });
                }
                let elsewhere: Vec<&crate::keymarks::KeyMark> = marks.iter().filter(|m| m.state == crate::keymarks::LOCAL).collect();
                if !elsewhere.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new("Nur auf einem Gerät (nicht geteilt)").strong());
                    for m in elsewhere {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(if m.name.is_empty() { "ohne Namen" } else { &m.name }).strong());
                            ui.label(RichText::new(&m.fingerprint).small().monospace().color(theme::TEXT_DIM()));
                            let place = if m.home == device && !device.is_empty() { "dieses Gerät".to_string() } else if m.by.is_empty() { "ein anderes Gerät".to_string() } else { m.by.clone() };
                            ui.label(RichText::new(format!("· bleibt auf: {place}")).small().color(theme::TEXT_DIM()));
                        });
                    }
                }
                ui.add_space(6.0);
                ui.label(RichText::new("Schlüssel eintragen, die es auf diesem Gerät nicht mehr gibt – eine Zeile je Schlüssel: Fingerabdruck (SHA256:…) und Name.").small());
                ui.add(
                    egui::TextEdit::multiline(&mut self.retire_text)
                        .hint_text("SHA256:…  id_ed25519_alt")
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
                let (listed, bad) = crate::keymarks::parse_list(&self.retire_text);
                if !bad.is_empty() {
                    ui.label(RichText::new(format!("Keine Fingerabdrücke: {}", bad.join(" · "))).small().color(theme::WARN()));
                }
                if ui.add_enabled(!listed.is_empty(), egui::Button::new(format!("Als veraltet eintragen … ({})", listed.len()))).clicked() {
                    retire = Some(listed);
                }
            });
            ui.add_space(8.0);
        });
        if let Some((name, fp, on)) = share {
            self.share_key(&name, &fp, on);
            self.toast(&ctx, if on { format!("„{name}“ wird mit Ihren Geräten geteilt") } else { format!("„{name}“ bleibt nur auf diesem Gerät") });
        }
        if retire.is_some() {
            self.key_retire = retire;
        }
        self.key_retire_dialog(&ctx);
        if generate {
            if self.demo {
                self.toast(&ctx, "In der Vorschau nicht verfügbar");
            } else {
                self.generate_key(&ctx);
            }
        }
        if let Some(public) = copied {
            ctx.copy_text(public);
            self.toast(&ctx, "Öffentlicher Schlüssel kopiert");
        }
        if let Some((name, path)) = protect {
            self.key_pass = Some(crate::app::KeyPass { name, path, pw1: String::new(), pw2: String::new(), error: None });
        }
        if let Some(path) = to_agent {
            // In a terminal tab, so ssh-add can ask for the passphrase.
            let s = Session::spawn(
                &ctx,
                "Schlüssel in den SSH-Agent laden".into(),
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
                None => self.toast(&ctx, "Wählen Sie zuerst den Host"),
            }
        }
    }

    // ── Port forwarding ─────────────────────────────────────────────────

    pub(crate) fn forwarding_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.heading("Portweiterleitung");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if accent_button(ui, "+  Neue Regel").clicked() {
                    let id = self.vault.new_id();
                    self.forward_edit = Some(Forward {
                        id,
                        label: "Neuer Tunnel".into(),
                        host_id: self.vault.hosts.first().map(|h| h.id).unwrap_or(0),
                        kind: ForwardKind::Local,
                        bind_port: 8080,
                        dest_host: "localhost".into(),
                        dest_port: 80,
                    });
                }
            });
        });
        ui.label(
            RichText::new(
                "Tunnel laufen im Hintergrund und brauchen eine Anmeldung per Schlüssel. Nutzen Sie „Im Tab starten“, wenn der Host ein Passwort verlangt.",
            )
            .color(theme::TEXT_DIM()),
        );
        ui.add_space(12.0);

        let hosts: Vec<(u64, String)> =
            self.vault.hosts.iter().map(|h| (h.id, h.display_name().to_string())).collect();
        if let Some(f) = &mut self.forward_edit {
            let mut done = None;
            card(ui, |ui| {
                ui.label(RichText::new("Regel").strong());
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut f.label).desired_width(160.0));
                    ui.label("Typ");
                    egui::ComboBox::from_id_salt("fkind").selected_text(f.kind.name()).show_ui(ui, |ui| {
                        for k in [ForwardKind::Local, ForwardKind::Remote, ForwardKind::Dynamic] {
                            ui.selectable_value(&mut f.kind, k, k.name());
                        }
                    });
                    ui.label("Über Host");
                    let sel = hosts
                        .iter()
                        .find(|h| h.0 == f.host_id)
                        .map(|h| h.1.clone())
                        .unwrap_or_else(|| "Auswählen".into());
                    egui::ComboBox::from_id_salt("fhost").selected_text(sel).show_ui(ui, |ui| {
                        for (id, name) in &hosts {
                            ui.selectable_value(&mut f.host_id, *id, name);
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.label(if f.kind == ForwardKind::Remote { "Entfernter Port" } else { "Lokaler Port" });
                    ui.add(egui::DragValue::new(&mut f.bind_port).range(1..=65535));
                    if f.kind != ForwardKind::Dynamic {
                        ui.label("→  Ziel");
                        ui.add(egui::TextEdit::singleline(&mut f.dest_host).desired_width(160.0));
                        ui.label(":");
                        ui.add(egui::DragValue::new(&mut f.dest_port).range(1..=65535));
                    }
                });
                ui.horizontal(|ui| {
                    if accent_button(ui, "Regel speichern").clicked() {
                        done = Some(true);
                    }
                    if ui.button("Abbrechen").clicked() {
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
            empty_state(ui, "Noch keine Regeln", "Eine Regel macht einen Port auf einem Rechner über SSH von einem anderen aus erreichbar.");
            return;
        }
        let mut act: Option<(Forward, &str)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for f in &self.vault.forwards {
                let running = self.tunnels.contains_key(&f.id);
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        icon_square(ui, Section::Forwarding, if running { theme::ACCENT() } else { theme::HOST_COLORS()[1] });
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&f.label).strong());
                            let host = hosts.iter().find(|h| h.0 == f.host_id).map(|h| h.1.as_str()).unwrap_or("kein Host");
                            ui.label(
                                RichText::new(format!("{}  ·  {}  ·  über {}", f.kind.name(), f.describe(), host))
                                    .small()
                                    .color(theme::TEXT_DIM()),
                            );
                            if running {
                                ui.label(RichText::new("● Läuft").small().color(theme::ACCENT()));
                            } else if let Some(e) = self.tunnel_errors.get(&f.id) {
                                ui.label(RichText::new(e).small().color(theme::WARN()));
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(RichText::new("Löschen").color(theme::DANGER())).clicked() {
                                act = Some((f.clone(), "delete"));
                            }
                            if ui.button("Bearbeiten").clicked() {
                                act = Some((f.clone(), "edit"));
                            }
                            if ui.button("Im Tab starten").clicked() {
                                act = Some((f.clone(), "tab"));
                            }
                            if running {
                                if ui.button("Stoppen").clicked() {
                                    act = Some((f.clone(), "stop"));
                                }
                            } else if accent_button(ui, "Starten").clicked() {
                                act = Some((f.clone(), "start"));
                            }
                        });
                    });
                });
                ui.add_space(8.0);
            }
        });
        if let Some((f, what)) = act {
            match what {
                "start" | "tab" if self.demo => self.toast(&ctx, "In der Vorschau nicht verfügbar"),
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
                    None => self.toast(&ctx, "Wählen Sie zuerst einen Host für diese Regel"),
                },
                "edit" => self.forward_edit = Some(f),
                "delete" => {
                    if let Some(mut c) = self.tunnels.remove(&f.id) {
                        let _ = c.kill();
                    }
                    self.vault.forwards.retain(|x| x.id != f.id);
                    self.dirty = true;
                }
                _ => {}
            }
        }
    }

    // ── Snippets ────────────────────────────────────────────────────────

    /// The panel on the right of the snippet page: edit a snippet, and run it on
    /// ticked hosts (the original's "Add targets").
    pub(crate) fn snippet_editor(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut run_on: Option<(Vec<u64>, String)> = None;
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
            .exact_size(330.0)
            .frame(egui::Frame::new().fill(theme::SIDEBAR()).inner_margin(Margin::same(14)))
            .show(ui, |ui| {
                let Some(sn) = &mut self.snippet_edit else { return };
                let mut done = None;
                let mut delete = false;
                let is_own = self.vault.snippets.iter().any(|x| x.id == sn.id);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new("←").frame(false)).on_hover_text("Schließen").clicked() {
                        done = Some(false);
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new(if is_own { "Snippet bearbeiten" } else { "Neues Snippet" }).strong());
                        ui.label(RichText::new("Eigener Tresor").small().color(theme::TEXT_DIM()));
                    });
                });
                ui.add_space(8.0);
                // Leave room for the buttons at the bottom.
                let list_h = (ui.available_height() - 80.0).max(120.0);
                egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(list_h).show(ui, |ui| {
                ui.label("Name");
                ui.add(
                    egui::TextEdit::singleline(&mut sn.name)
                        .hint_text("Webserver neu starten")
                        .desired_width(f32::INFINITY),
                );
                ui.label("Kategorie");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut sn.group)
                            .hint_text("leer = Meine Snippets")
                            .desired_width((ui.available_width() - 100.0).max(80.0)),
                    );
                    egui::ComboBox::from_id_salt("snipcat").selected_text("Wählen").width(90.0).show_ui(ui, |ui| {
                        if ui.selectable_label(sn.group.is_empty(), MINE).clicked() {
                            sn.group.clear();
                        }
                        for c in library::categories() {
                            if ui.selectable_label(sn.group == c, c).clicked() {
                                sn.group = c.to_string();
                            }
                        }
                    });
                });
                ui.label("Befehl");
                ui.add(
                    egui::TextEdit::multiline(&mut sn.command)
                        .font(egui::TextStyle::Monospace)
                        .hint_text("sudo systemctl restart nginx")
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
                let ph = model::placeholders(&sn.command);
                let ph_hint = if ph.is_empty() {
                    "Tipp: {{Dienst}} im Befehl wird beim Ausführen abgefragt.".to_string()
                } else {
                    format!("Wird beim Ausführen abgefragt: {}", ph.join(", "))
                };
                ui.label(RichText::new(ph_hint).small().color(theme::TEXT_DIM()));
                ui.add_space(12.0);
                // Targets: groups and hosts to run the command on.
                ui.label(RichText::new("Ziele").strong());
                ui.label(
                    RichText::new("Jeder gewählte Host bekommt einen eigenen Tab; die Sitzung bleibt nach dem Befehl offen.")
                        .small()
                        .color(theme::TEXT_DIM()),
                );
                let groups = self.vault.groups();
                if !groups.is_empty() {
                    ui.label(RichText::new("Gruppen").small().strong().color(theme::TEXT_DIM()));
                    for g in &groups {
                        let ids: Vec<u64> =
                            self.vault.hosts.iter().filter(|h| h.group.trim() == g).map(|h| h.id).collect();
                        let mut all = !ids.is_empty() && ids.iter().all(|i| self.snippet_targets.contains(i));
                        let n = ids.len();
                        if ui.checkbox(&mut all, format!("{g}  ·  {n} Hosts")).changed() {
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
                ui.label(RichText::new("Hosts").small().strong().color(theme::TEXT_DIM()));
                let mut hosts: Vec<(u64, String)> =
                    self.vault.hosts.iter().map(|h| (h.id, h.display_name().to_string())).collect();
                hosts.sort_by_key(|h| h.1.to_lowercase());
                for (id, name) in hosts {
                    let mut on = self.snippet_targets.contains(&id);
                    let mark = match self.reach.status(id) {
                        Some(true) => RichText::new(format!("{name}  ●")).color(theme::TEXT()),
                        Some(false) => RichText::new(format!("{name}  ● nicht erreichbar")).color(theme::TEXT_DIM()),
                        None => RichText::new(name),
                    };
                    if ui.checkbox(&mut on, mark).changed() {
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
                ui.horizontal(|ui| {
                    let n = self.snippet_targets.len();
                    let label = if n == 1 { "Auf 1 Host ausführen".to_string() } else { format!("Auf {n} Hosts ausführen") };
                    if ui
                        .add_enabled(n > 0 && !sn.command.trim().is_empty(), accent_btn(&label))
                        .on_hover_text("Öffnet für jeden gewählten Host ein Terminal und führt den Befehl dort aus")
                        .clicked()
                    {
                        let mut ids: Vec<u64> = self.snippet_targets.iter().copied().collect();
                        ids.sort();
                        store_cmd = Some(sn.command.clone());
                        run_on = Some((ids, sn.command.clone()));
                    }
                    if ui.add_enabled(!sn.command.trim().is_empty(), egui::Button::new("Speichern")).clicked() {
                        done = Some(true);
                    }
                });
                // Delete here too, as with a host – with a second click to be sure.
                if is_own {
                    let ask_id = egui::Id::unique(("snippet_delete_ask", sn.id));
                    let asking = ui.data(|d| d.get_temp::<bool>(ask_id)).unwrap_or(false);
                    ui.add_space(4.0);
                    let text = if asking { "Wirklich löschen? Noch einmal klicken" } else { "Snippet löschen" };
                    let b = ui.add(egui::Button::new(RichText::new(text).color(theme::DANGER())).frame(false));
                    if b.clicked() {
                        if asking {
                            delete = true;
                        } else {
                            ui.data_mut(|d| d.insert_temp(ask_id, true));
                        }
                    } else if asking && b.clicked_elsewhere() {
                        ui.data_mut(|d| d.remove::<bool>(ask_id));
                    }
                }
                if delete {
                    let id = sn.id;
                    self.vault.snippets.retain(|x| x.id != id);
                    self.snippet_edit = None;
                    self.dirty = true;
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
        if let Some((ids, cmd)) = run_on {
            self.run_on_hosts(&ctx, ids, &cmd);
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
        ui.horizontal(|ui| {
            ui.heading("Snippets");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if accent_button(ui, "+  Neues Snippet").clicked() {
                    let id = self.vault.new_id();
                    let group = self.snippet_filter.clone().unwrap_or_default();
                    self.snippet_edit = Some(Snippet { id, group, ..Default::default() });
                }
                if ui.button("Exportieren …").on_hover_text("Die eigenen Snippets als Datei speichern – JSON, Markdown oder verschlüsselt").clicked() {
                    self.snippet_export_open();
                }
                if ui.button("Importieren …").on_hover_text("Snippets aus einer Datei, einer Liste oder der Zwischenablage übernehmen").clicked() {
                    self.snippet_import_open();
                }
                self.host_sort_menu(ui);
                ui.add(
                    egui::TextEdit::singleline(&mut self.snippet_search)
                        .hint_text("Befehle suchen, z. B. docker, log")
                        .desired_width(240.0),
                );
            });
        });
        ui.label(
            RichText::new(
                "Doppelklick: Hosts wählen und dort ausführen (Sitzung bleibt offen) · Klick: bearbeiten · \
                 {{Platzhalter}} werden beim Ausführen abgefragt.",
            )
            .color(theme::TEXT_DIM()),
        );
        ui.add_space(12.0);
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
            entries.push((c.to_string(), n.to_string(), cmd.to_string(), None));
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
                    if ui.link(RichText::new("Alle Snippets").color(theme::ACCENT())).clicked() {
                        open = Some(None);
                    }
                    ui.label(RichText::new("›").color(theme::TEXT_DIM()));
                    ui.label(RichText::new(if f.is_empty() { MINE } else { f.as_str() }).strong());
                });
                ui.add_space(10.0);
            }
            if !packages.is_empty() {
                ui.label(RichText::new("Pakete").strong().size(12.5));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(GAP, GAP);
                    for (p, n) in &packages {
                        if group_card(ui, p, &format!("{n} Snippets"), w).on_hover_text("Paket öffnen").clicked() {
                            open = Some(Some(p.clone()));
                        }
                    }
                });
                ui.add_space(16.0);
            }
            ui.label(RichText::new(if searching { "Suchergebnis aus allen Kategorien" } else { "Snippets" }).strong().size(12.5));
            ui.add_space(4.0);
            if entries.is_empty() {
                let hint = if searching {
                    "Keine Treffer – versuchen Sie einen anderen Suchbegriff."
                } else {
                    "Noch keine eigenen Snippets. „+ Neues Snippet“ legt eins an; die Pakete oben bringen fertige Befehle mit."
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
                        if ui.button("Auf Zielen ausführen").clicked() {
                            act = pick("targets");
                            ui.close();
                        }
                        if ui.button("Im Terminal ausführen").clicked() {
                            act = pick("run");
                            ui.close();
                        }
                        if ui.button("Befehl kopieren").clicked() {
                            act = pick("copy");
                            ui.close();
                        }
                        let edit = if own.is_some() { ("Bearbeiten", "edit") } else { ("Als eigenes anpassen", "adopt") };
                        if ui.button(edit.0).clicked() {
                            act = pick(edit.1);
                            ui.close();
                        }
                        if own.is_some() {
                            // Snippet menu: Run, …, Duplicate, Remove.
                            if ui.button("Duplizieren").clicked() {
                                act = pick("duplicate");
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(RichText::new("Löschen").color(theme::DANGER())).clicked() {
                                act = pick("delete");
                                ui.close();
                            }
                        }
                    });
                    r.on_hover_text(RichText::new(cmd).monospace())
                        .on_hover_text("Klick: bearbeiten · Doppelklick: auf den Ziel-Hosts ausführen · Rechtsklick: mehr");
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
                    self.toast(&ctx, "Hosts rechts unter „Ziele“ ankreuzen, dann „Ausführen“");
                }
                "copy" => {
                    ctx.copy_text(cmd);
                    self.toast(&ctx, "Befehl kopiert");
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
                        self.vault.snippets.retain(|x| x.id != sn.id);
                        self.dirty = true;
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
        ui.heading("Einstellungen");
        ui.label(RichText::new("Änderungen gelten sofort und werden automatisch gespeichert.").color(theme::TEXT_DIM()));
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
                        ui.set_width(300.0);
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(RichText::new(title).strong());
                        if !hint.is_empty() {
                            ui.label(RichText::new(hint).small().color(theme::TEXT_DIM()));
                        }
                    });
                    add(ui);
                });
                ui.add_space(10.0);
            };

            settings_group(ui, "Darstellung", |ui| {
                row(ui, "Farben", "Dunkel ist die klassische Darstellung; Automatisch folgt dem System", &mut |ui| {
                    ui.horizontal(|ui| {
                        let current = if self.vault.ui_scheme == "dunkel" { "" } else { self.vault.ui_scheme.as_str() };
                        let current = current.to_string();
                        for (key, label) in [("", "Dunkel (klassisch)"), ("hell", "Hell"), ("auto", "Automatisch")] {
                            if ui.selectable_label(current == key, label).clicked() {
                                self.vault.ui_scheme = key.to_string();
                            }
                        }
                    });
                });
                row(ui, "Größe der Oberfläche", "Alles im Fenster größer oder kleiner", &mut |ui| {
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
                row(ui, "Schriftgröße", "Größe der Schrift in den Terminal-Tabs", &mut |ui| {
                    ui.add(
                        egui::Slider::new(&mut self.vault.terminal_font_size, 9.0..=28.0)
                            .step_by(1.0)
                            .fixed_decimals(0)
                            .suffix(" pt"),
                    );
                });
                row(ui, "Zeilenpuffer", "Zeilen, die ein Tab zum Zurückscrollen behält; 0 = Maximum (20 000). Gilt für neue Tabs.", &mut |ui| {
                    let mut rows = self.vault.scrollback_rows.unwrap_or(crate::term::SCROLLBACK_DEFAULT as u32);
                    if ui
                        .add(egui::DragValue::new(&mut rows).range(0..=crate::term::SCROLLBACK_MAX as u32).speed(100).suffix(" Zeilen"))
                        .changed()
                    {
                        self.vault.scrollback_rows = Some(rows);
                    }
                });
                row(ui, "Lokales Terminal", "Programm für „Lokales Terminal“", &mut |ui| {
                    let shells: &[(&str, &str)] = if cfg!(windows) {
                        &[
                            ("", "Windows PowerShell"),
                            ("pwsh.exe", "PowerShell 7"),
                            ("cmd.exe", "Eingabeaufforderung"),
                            ("wsl.exe", "Linux (WSL)"),
                        ]
                    } else {
                        &[("", "Standard-Shell"), ("/bin/zsh", "zsh"), ("/bin/bash", "bash")]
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

            settings_group(ui, "Verbindungen", |ui| {
                row(
                    ui,
                    "Verbindung wach halten",
                    "Sendet regelmäßig ein Lebenszeichen, damit ruhende Sitzungen nicht getrennt werden",
                    &mut |ui| {
                        let label = |s: u32| {
                            if s == 0 {
                                "Aus".to_string()
                            } else if s == model::DEFAULT_KEEPALIVE_SECS {
                                format!("alle {s} Sekunden (Vorgabe)")
                            } else {
                                format!("alle {s} Sekunden")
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
                    "Hosts aus .ssh/config",
                    "Neue Einträge der SSH-Konfiguration dieses PCs automatisch als Hosts übernehmen (gelöschte bleiben gelöscht)",
                    &mut |ui| {
                        let mut on = !self.vault.no_auto_import;
                        let label = if on { "Automatisch" } else { "Aus" };
                        ui.checkbox(&mut on, label);
                        self.vault.no_auto_import = !on;
                        if ui.button("Jetzt übernehmen").on_hover_text("Übernimmt neue Hosts aus .ssh/config sofort").clicked() {
                            ssh_config_now = true;
                        }
                    },
                );
                row(
                    ui,
                    "Markieren kopiert, Rechtsklick fügt ein",
                    "Im Terminal: Text mit der Maus markieren kopiert ihn, ein Rechtsklick fügt ein",
                    &mut |ui| {
                        let mut on = !self.vault.no_copy_on_select;
                        let label = if on { "An" } else { "Aus" };
                        ui.checkbox(&mut on, label);
                        self.vault.no_copy_on_select = !on;
                    },
                );
                row(ui, "Verlauf führen", "Geöffnete Verbindungen im Verlauf merken", &mut |ui| {
                    let mut on = !self.vault.history_off;
                    let label = if on { "An" } else { "Aus" };
                    ui.checkbox(&mut on, label);
                    self.vault.history_off = !on;
                    if ui.button("Verlauf leeren").clicked() {
                        clear_history = true;
                    }
                });
            });

            settings_group(ui, "RustDesk", |ui| self.rustdesk_settings(ui));

            settings_group(ui, "Sicherheit", |ui| self.security_settings(ui));

            settings_group(ui, "Daten", |ui| {
                let path = Vault::path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                row(ui, "Speicherort", "Hosts, Snippets, Regeln und Einstellungen", &mut |ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&path).monospace().small().color(theme::TEXT_DIM()));
                        if ui.button("Ordner öffnen").clicked() {
                            open_folder = true;
                        }
                    });
                });
                row(
                    ui,
                    "Verschlüsseltes Backup",
                    "Hosts, Snippets, Einstellungen, Verlauf, SSH-Schlüssel und SSH-Konfiguration in einer passwortgeschützten Datei – zum Sichern und für einen weiteren SSH Commander",
                    &mut |ui| {
                        if accent_button(ui, "Backup erstellen …").clicked() {
                            exchange_act = Some(true);
                        }
                        if ui.button("Backup einlesen …").clicked() {
                            exchange_act = Some(false);
                        }
                    },
                );
                row(ui, "SSH-Programm", "Wird für alle Verbindungen verwendet", &mut |ui| {
                    ui.label(RichText::new(model::ssh_program("ssh")).monospace().small().color(theme::TEXT_DIM()));
                });
            });

            settings_group(ui, "Über", |ui| {
                ui.label(RichText::new(format!("Remotes! Commander {} (früher SSH Commander)", env!("CARGO_PKG_VERSION"))).strong());
                ui.label(RichText::new(format!("Stand {} · {}", env!("RC_COMMIT"), crate::updates::platform())).small().color(theme::TEXT_DIM()))
                    .on_hover_text("Der Commit, aus dem diese Fassung gebaut ist – auf allen Geräten gleich, wenn sie gleich sind");
                ui.label(
                    RichText::new("Kennwörter für Server speichert die App nur verschlüsselt; Schlüssel bleiben in Ihrem Ordner .ssh.")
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
            let msg = if n == 0 { "Keine neuen Hosts in .ssh/config gefunden".to_string() } else { format!("{n} Hosts übernommen") };
            self.toast(&ctx, msg);
        }
        if clear_history {
            self.vault.clear_history();
            self.dirty = true;
            self.toast(&ctx, "Verlauf geleert");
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
            ui.heading("Bekannte Hosts");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("↻  Aktualisieren").clicked() {
                    self.reload_known();
                }
            });
        });
        ui.label(
            RichText::new("Servers whose identity this PC has already accepted (from .ssh/known_hosts).")
                .color(theme::TEXT_DIM()),
        );
        ui.add_space(12.0);
        if self.known.is_empty() {
            empty_state(ui, "Keine bekannten Hosts", "Sie erscheinen nach Ihrer ersten Verbindung zu einem Server.");
            return;
        }
        let mut remove = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for k in &self.known {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        icon_square(ui, Section::KnownHosts, theme::HOST_COLORS()[6]);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&k.hosts).strong());
                            ui.label(
                                RichText::new(format!("{}  ·  …{}", k.kind, k.key_tail))
                                    .small()
                                    .monospace()
                                    .color(theme::TEXT_DIM()),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .button(RichText::new("Vergessen").color(theme::DANGER()))
                                .on_hover_text("Beim nächsten Mal werden Sie erneut gefragt, ob Sie dem Server vertrauen")
                                .clicked()
                            {
                                remove = Some((k.line_no, k.hosts.clone()));
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
        });
        if let Some((l, h)) = remove {
            self.confirm = Some(Confirm::DeleteKnown(l, h));
        }
    }

    // ── History ─────────────────────────────────────────────────────────

    pub(crate) fn history_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.heading("Verlauf");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !self.vault.history.is_empty() && ui.button("Verlauf leeren").clicked() {
                    self.vault.clear_history();
                    self.dirty = true;
                }
            });
        });
        ui.label(RichText::new("Ihre letzten Verbindungen.").color(theme::TEXT_DIM()));
        ui.add_space(12.0);
        if self.vault.history.is_empty() {
            empty_state(ui, "Noch nichts", "Ihre Verbindungen erscheinen hier.");
            return;
        }
        let mut again: Option<(String, String)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for e in &self.vault.history {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        icon_square(ui, Section::History, theme::HOST_COLORS()[7]);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&e.host_label).strong());
                            ui.label(
                                RichText::new(format!("{}  ·  {}  ·  {}", e.kind, e.target, model::ago(e.time)))
                                    .small()
                                    .color(theme::TEXT_DIM()),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let can = e.kind.starts_with("SSH") || e.kind == "Schnellverbindung";
                            if can && ui.button("Erneut verbinden").clicked() {
                                again = Some((e.host_label.clone(), e.target.clone()));
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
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
                "Host löschen?",
                format!(
                    "„{}“ wird aus Ihrer Liste entfernt.",
                    self.vault.host(*id).map(|h| h.display_name().to_string()).unwrap_or_default()
                ),
                "Löschen",
            ),
            Confirm::DeleteKnown(_, h) => (
                "Diesen Server vergessen?",
                format!("{h} wird aus known_hosts entfernt. Eine Sicherungskopie bleibt daneben liegen."),
                "Vergessen",
            ),
        };
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading(title);
            ui.add_space(6.0);
            ui.label(text);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui
                    .add(egui::Button::new(RichText::new(yes_label).color(Color32::WHITE)).fill(theme::DANGER()))
                    .clicked()
                {
                    answer = Some(true);
                }
                if ui.button("Abbrechen").clicked() {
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
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(14, 10))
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
            ui.label(RichText::new(title).strong());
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
        edit(ui, map, OPT_CUSTOM_RENDEZVOUS, "ID-Server", "z. B. rustdesk.example.de – leer = RustDesks öffentlicher Server", false);
        edit(ui, map, OPT_RELAY, "Relay-Server", "leer = derselbe Rechner wie der ID-Server", false);
        edit(ui, map, OPT_KEY, "Schlüssel des Servers", "der öffentliche Schlüssel (id_ed25519.pub auf dem Server)", true);
        let (cfg, _) = crate::rustdesk_tab::server_config(&self.vault.rustdesk_server);
        let server = cfg.rendezvous_servers().first().map(|s| s.to_string()).unwrap_or_default();
        ui.label(RichText::new(format!("Wird benutzt: {server} · Relay {} · {}", cfg.relay_server(), cfg.key_status())).small().color(theme::TEXT_DIM()));
        ui.horizontal(|ui| {
            let installed = rd_core::Config::from_rustdesk().filter(|c| !c.get(OPT_CUSTOM_RENDEZVOUS).is_empty());
            if ui
                .add_enabled(installed.is_some(), egui::Button::new("Vom installierten RustDesk übernehmen"))
                .on_hover_text("ID-Server, Relay und Schlüssel aus den Einstellungen des RustDesk auf diesem PC")
                .on_disabled_hover_text("Das RustDesk auf diesem PC hat keinen eigenen Server eingetragen")
                .clicked()
            {
                if let Some(c) = installed {
                    self.vault.rustdesk_server = crate::rustdesk_tab::to_stored(&c);
                }
            }
            if ui.button("Öffentlichen Server nutzen").on_hover_text("Eigene Einträge leeren").clicked() {
                self.vault.rustdesk_server.clear();
            }
        });
    }
}

fn settings_group(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.label(RichText::new(title.to_uppercase()).small().strong().color(theme::TEXT_DIM()));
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
        egui::Modal::new(egui::Id::unique("key_retire")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading(if keys.len() == 1 { "Schlüssel als veraltet markieren".to_string() } else { format!("{} Schlüssel als veraltet markieren", keys.len()) });
            ui.label(
                RichText::new(
                    "Kein Gerät übernimmt diese Schlüssel mehr, und jedes entfernt seine Kopie beim nächsten Abgleich – dieses \
                     Gerät sofort, aus dem Ordner .ssh. Das lässt sich nicht zurücknehmen.",
                )
                .color(theme::TEXT_DIM()),
            );
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for (fp, name) in &keys {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(if name.is_empty() { "ohne Namen" } else { name }).strong());
                        ui.label(RichText::new(fp).small().monospace().color(theme::TEXT_DIM()));
                    });
                }
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new("Auf den Servern bleibt der öffentliche Teil eingetragen, bis er dort ausgetragen wird (authorized_keys).")
                    .small()
                    .color(theme::WARN()),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                go = ui.button(RichText::new("Als veraltet markieren").color(theme::DANGER())).clicked();
                close = ui.button("Abbrechen").clicked();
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
                    format!("{n} Schlüssel als veraltet markiert")
                } else {
                    format!("{n} Schlüssel als veraltet markiert, hier entfernt: {}", removed.join(", "))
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
        egui::Modal::new(egui::Id::unique("key_pass")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading(format!("„{}“ mit Passphrase schützen", kp.name));
            ui.label(
                RichText::new(
                    "Der private Schlüssel wird damit verschlüsselt. Bei jeder Verbindung fragt ssh danach – \
                     außer der Schlüssel ist im SSH-Agent geladen. Die Passphrase lässt sich nicht wiederherstellen.",
                )
                .color(theme::TEXT_DIM()),
            );
            ui.add_space(8.0);
            ui.label("Passphrase");
            ui.add(egui::TextEdit::singleline(&mut kp.pw1).password(true).desired_width(f32::INFINITY));
            ui.label("Passphrase wiederholen");
            ui.add(egui::TextEdit::singleline(&mut kp.pw2).password(true).desired_width(f32::INFINITY));
            let short = kp.pw1.chars().count() < 8;
            let differ = kp.pw1 != kp.pw2;
            let hint = if short {
                "Mindestens 8 Zeichen."
            } else if differ {
                "Die Eingaben stimmen nicht überein."
            } else {
                "Bereit."
            };
            ui.label(RichText::new(hint).small().color(if short || differ { theme::WARN() } else { theme::TEXT_DIM() }));
            if let Some(e) = &kp.error {
                ui.label(RichText::new(e).small().color(theme::DANGER()));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                go = ui.add_enabled(!short && !differ, accent_btn("Verschlüsseln")).clicked();
                close = ui.button("Abbrechen").clicked();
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
                    self.toast(ctx, "Schlüssel ist jetzt mit Passphrase verschlüsselt");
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
