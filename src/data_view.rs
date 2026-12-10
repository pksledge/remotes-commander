//! "Import / Export": one place for moving data in and out – encrypted backup,
//! reading a backup, bringing in snippets and hosts from elsewhere.

use eframe::egui::{self, Align, Layout, RichText};

use crate::app::App;
use crate::model::{self, Vault};
use crate::theme;
use crate::widgets::*;

impl App {
    pub(crate) fn data_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.heading("Import / Export");
        ui.label(
            RichText::new(
                t!("Alles sichern oder auf ein anderes Gerät übertragen – und die Synchronisierung einrichten.", "Back up everything or transfer it to another device – and set up syncing."),
            )
            .color(theme::TEXT_DIM()),
        );
        ui.add_space(14.0);

        let mut act: Option<&str> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let entry = |ui: &mut egui::Ui, section: Section, title: &str, text: &str, buttons: &[(&'static str, &'static str, bool)], act: &mut Option<&'static str>| {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        icon_square(ui, section, theme::ACCENT());
                        ui.vertical(|ui| {
                            ui.set_max_width(ui.available_width() - 330.0);
                            ui.label(RichText::new(title).strong());
                            ui.label(RichText::new(text).color(theme::TEXT_DIM()));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            for &(label, what, primary) in buttons.iter().rev() {
                                let clicked = if primary {
                                    accent_button(ui, label).clicked()
                                } else {
                                    ui.button(label).clicked()
                                };
                                if clicked {
                                    *act = Some(what);
                                }
                            }
                        });
                    });
                });
                ui.add_space(10.0);
            };

            ui.label(RichText::new(t!("ALLES AUF EINMAL", "ALL AT ONCE")).small().strong().color(theme::TEXT_DIM()));
            ui.add_space(4.0);
            entry(
                ui,
                Section::Data,
                t!("Export – verschlüsseltes Backup erstellen", "Export – create encrypted backup"),
                t!("Hosts mit Gruppen, Snippets, Portweiterleitungen, Einstellungen, Verlauf, SSH-Schlüssel und \
                 SSH-Konfiguration in einer Datei mit Passwort.", "Hosts with groups, snippets, port forwarding, settings, history, SSH keys and SSH configuration in one file with a password."),
                &[(t!("Backup erstellen …", "Create backup …"), "export", true)],
                &mut act,
            );
            entry(
                ui,
                Section::Data,
                t!("Import – Backup einlesen", "Import – read backup"),
                t!("Eine Backup-Datei von diesem oder einem anderen Gerät öffnen. Vorhandenes wird ergänzt, \
                 nicht überschrieben – oder auf Wunsch ersetzt.", "Open a backup file from this or another device. Existing items are added, not overwritten – or replaced on request."),
                &[(t!("Backup einlesen …", "Import backup …"), "import", true)],
                &mut act,
            );

            ui.add_space(6.0);
            ui.label(
                RichText::new(t!("GEMEINSAMER SPEICHERORT – SERVER ODER SYNCTHING-ORDNER (SYNCHRONISIERUNG)", "SHARED STORAGE LOCATION – SERVER OR SYNCTHING FOLDER (SYNC)"))
                    .small()
                    .strong()
                    .color(theme::TEXT_DIM()),
            );
            ui.add_space(4.0);
            card(ui, |ui| self.sync_ui(ui));
            ui.add_space(10.0);
            ui.add_space(6.0);
            ui.label(RichText::new(t!("SPEICHERORTE", "STORAGE LOCATIONS")).small().strong().color(theme::TEXT_DIM()));
            ui.add_space(4.0);
            card(ui, |ui| {
                let ssh = model::ssh_dir().unwrap_or_default();
                let data = Vault::path().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
                // The preview shows no real user folder and no real last backup.
                let last = if self.demo { None } else { model::last_backup() };
                let shown = |p: &std::path::Path| if self.demo { preview_path(p) } else { p.display().to_string() };
                let data_shown = if self.demo {
                    dirs::config_dir().map(|d| preview_path(&d.join("Remotes Commander").join("vault.json"))).unwrap_or_default()
                } else {
                    Vault::path().map(|p| p.display().to_string()).unwrap_or_default()
                };
                // The preview asks no keychain: describe() would read the real key.
                let protection = if self.demo { t!("verschlüsselt (AES-256) – Vorschau, nichts wird gelesen.", "encrypted (AES-256) – demo mode, nothing is read.") } else { crate::protect::describe() };
                let data_hint = tf!("Hosts, Gruppen, Snippets, Regeln, Einstellungen und Verlauf (vault.json) – {protection}", "Hosts, groups, snippets, rules, settings and history (vault.json) – {protection}");
                let rows: [(&str, &str, String, Option<std::path::PathBuf>); 4] = [
                    (
                        t!("Backups (Export)", "Backups (export)"),
                        t!("Hier schlägt „Backup erstellen“ das Speichern vor – Sie können im Dialog auch einen anderen Ort wählen.", "“Create backup” suggests saving here – you can also choose another location in the dialog."),
                        shown(&model::backup_dir()),
                        Some(model::backup_dir()),
                    ),
                    (
                        t!("Letztes Backup", "Last backup"),
                        t!("Zuletzt auf diesem Gerät erstellt oder eingelesen.", "Last created or imported on this device."),
                        last.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| t!("noch keins", "none yet").into()),
                        last.as_ref().and_then(|p| p.parent().map(|d| d.to_path_buf())),
                    ),
                    (
                        t!("Daten der App (Import landet hier)", "App data (import ends up here)"),
                        data_hint.as_str(),
                        data_shown,
                        Some(data),
                    ),
                    (
                        t!("SSH-Schlüssel und -Konfiguration", "SSH keys and configuration"),
                        t!("Normale OpenSSH-Dateien, damit ssh sie nutzen kann. Verschlüsselt nur mit Passphrase – Status \
                         und „Mit Passphrase schützen“ unter Schlüsselbund.", "Normal OpenSSH files so that ssh can use them. Encrypted only with a passphrase – status and “Protect with passphrase” under Keychain."),
                        shown(&ssh),
                        Some(ssh.clone()),
                    ),
                ];
                for (title, hint, shown, folder) in rows {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_max_width(ui.available_width() - 150.0);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(RichText::new(title).strong());
                            ui.label(RichText::new(shown).monospace().small().color(theme::TEXT()));
                            ui.label(RichText::new(hint).small().color(theme::TEXT_DIM()));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if let Some(f) = folder {
                                if ui.button(t!("Ordner öffnen", "Open folder")).clicked() {
                                    let _ = std::fs::create_dir_all(&f);
                                    model::open_folder(&f);
                                }
                            }
                        });
                    });
                    ui.add_space(8.0);
                }
            });
            ui.add_space(10.0);
            ui.label(RichText::new(t!("EINZELNES ÜBERNEHMEN", "IMPORT INDIVIDUAL ITEMS")).small().strong().color(theme::TEXT_DIM()));
            ui.add_space(4.0);
            entry(
                ui,
                Section::Hosts,
                t!("Hosts aus der SSH-Konfiguration", "Hosts from the SSH configuration"),
                t!("Übernimmt die Einträge aus .ssh/config dieses Geräts – oder aus einer anderen Datei im \
                 ssh-config-Format. Vorhandene Hosts werden nicht doppelt angelegt.", "Imports the entries from this device's .ssh/config – or from another file in ssh-config format. Existing hosts are not created twice."),
                &[(t!("Übernehmen", "Import"), "sshconfig", false), (t!("Aus Datei …", "From file …"), "hostsfile", false)],
                &mut act,
            );

            entry(
                ui,
                Section::Snippets,
                t!("Snippets exportieren und importieren", "Export and import snippets"),
                t!("Nur die eigenen Snippets: als lesbare JSON-Datei, als Markdown für die Notizen oder verschlüsselt. \
                 Beim Import zeigt eine Vorschau, was neu, schon da oder geändert ist.", "Only your own snippets: as a readable JSON file, as Markdown for notes, or encrypted. When importing, a preview shows what is new, already present, or changed."),
                &[(t!("Exportieren …", "Export …"), "snipexport", false), (t!("Importieren …", "Import …"), "snipimport", false)],
                &mut act,
            );

            ui.label(
                RichText::new(
                    t!("Die Backup-Datei (.sshc) ist mit AES-256 verschlüsselt. Ohne das Passwort lässt sie sich nicht öffnen – \
                     Kennwörter für Server stehen darin wie auf diesem Gerät nur verschlüsselt.", "The backup file (.sshc) is encrypted with AES-256. Without the password it cannot be opened – server passwords are stored in it, as on this device, only encrypted."),
                )
                .small()
                .color(theme::TEXT_DIM()),
            );
        });

        match act {
            Some("export") => self.request_export(&ctx),
            Some("snipexport") => self.snippet_export_open(),
            Some("snipimport") => self.snippet_import_open(),
            Some("import") => self.exchange_start_import(&ctx),
            Some("sshconfig") => {
                let n = if self.demo { 0 } else { self.vault.import_ssh_config() };
                self.dirty |= n > 0;
                let msg = if n == 0 {
                    t!("Keine neuen Hosts in .ssh/config gefunden", "No new hosts found in .ssh/config").to_string()
                } else {
                    tf!("{n} Hosts übernommen", "{n} hosts imported")
                };
                self.toast(&ctx, msg);
            }
            Some("hostsfile") => {
                let Some(path) = rfd::FileDialog::new()
                    .set_title(t!("Hosts-Datei öffnen (ssh-config-Format)", "Open hosts file (ssh-config format)"))
                    .add_filter(t!("SSH-Konfiguration", "SSH configuration"), &["config", "conf", "txt"])
                    .add_filter("Alle Dateien", &["*"])
                    .pick_file()
                else {
                    return;
                };
                let msg = match std::fs::read(&path) {
                    Ok(bytes) => {
                        let n = self.vault.import_hosts_file(&String::from_utf8_lossy(&bytes));
                        self.dirty |= n > 0;
                        if n == 0 { t!("Keine neuen Hosts in der Datei", "No new hosts in the file").to_string() } else { tf!("{n} Hosts übernommen", "{n} hosts imported") }
                    }
                    Err(e) => tf!("Datei konnte nicht gelesen werden: {e}", "File could not be read: {e}"),
                };
                self.toast(&ctx, msg);
            }
            _ => {}
        }
    }
}

/// A path for the preview's screenshots: the home folder as `~`, so no real user name shows.
fn preview_path(p: &std::path::Path) -> String {
    match dirs::home_dir().and_then(|h| p.strip_prefix(h).ok().map(|r| r.to_path_buf())) {
        Some(rest) => std::path::Path::new("~").join(rest).display().to_string(),
        None => p.display().to_string(),
    }
}
