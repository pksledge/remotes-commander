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
                "Alles sichern oder auf ein anderes Gerät übertragen – und die Synchronisierung einrichten.",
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

            ui.label(RichText::new("ALLES AUF EINMAL").small().strong().color(theme::TEXT_DIM()));
            ui.add_space(4.0);
            entry(
                ui,
                Section::Data,
                "Export – verschlüsseltes Backup erstellen",
                "Hosts mit Gruppen, Snippets, Portweiterleitungen, Einstellungen, Verlauf, SSH-Schlüssel und \
                 SSH-Konfiguration in einer Datei mit Passwort.",
                &[("Backup erstellen …", "export", true)],
                &mut act,
            );
            entry(
                ui,
                Section::Data,
                "Import – Backup einlesen",
                "Eine Backup-Datei von diesem oder einem anderen Gerät öffnen. Vorhandenes wird ergänzt, \
                 nicht überschrieben – oder auf Wunsch ersetzt.",
                &[("Backup einlesen …", "import", true)],
                &mut act,
            );

            ui.add_space(6.0);
            ui.label(
                RichText::new("GEMEINSAMER SPEICHERORT – SERVER ODER SYNCTHING-ORDNER (SYNCHRONISIERUNG)")
                    .small()
                    .strong()
                    .color(theme::TEXT_DIM()),
            );
            ui.add_space(4.0);
            card(ui, |ui| self.sync_ui(ui));
            ui.add_space(10.0);
            ui.add_space(6.0);
            ui.label(RichText::new("SPEICHERORTE").small().strong().color(theme::TEXT_DIM()));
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
                let protection = if self.demo { "verschlüsselt (AES-256) – Vorschau, nichts wird gelesen." } else { crate::protect::describe() };
                let data_hint = format!("Hosts, Gruppen, Snippets, Regeln, Einstellungen und Verlauf (vault.json) – {protection}");
                let rows: [(&str, &str, String, Option<std::path::PathBuf>); 4] = [
                    (
                        "Backups (Export)",
                        "Hier schlägt „Backup erstellen“ das Speichern vor – Sie können im Dialog auch einen anderen Ort wählen.",
                        shown(&model::backup_dir()),
                        Some(model::backup_dir()),
                    ),
                    (
                        "Letztes Backup",
                        "Zuletzt auf diesem Gerät erstellt oder eingelesen.",
                        last.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "noch keins".into()),
                        last.as_ref().and_then(|p| p.parent().map(|d| d.to_path_buf())),
                    ),
                    (
                        "Daten der App (Import landet hier)",
                        data_hint.as_str(),
                        data_shown,
                        Some(data),
                    ),
                    (
                        "SSH-Schlüssel und -Konfiguration",
                        "Normale OpenSSH-Dateien, damit ssh sie nutzen kann. Verschlüsselt nur mit Passphrase – Status \
                         und „Mit Passphrase schützen“ unter Schlüsselbund.",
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
                                if ui.button("Ordner öffnen").clicked() {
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
            ui.label(RichText::new("EINZELNES ÜBERNEHMEN").small().strong().color(theme::TEXT_DIM()));
            ui.add_space(4.0);
            entry(
                ui,
                Section::Hosts,
                "Hosts aus der SSH-Konfiguration",
                "Übernimmt die Einträge aus .ssh/config dieses Geräts – oder aus einer anderen Datei im \
                 ssh-config-Format. Vorhandene Hosts werden nicht doppelt angelegt.",
                &[("Übernehmen", "sshconfig", false), ("Aus Datei …", "hostsfile", false)],
                &mut act,
            );

            entry(
                ui,
                Section::Snippets,
                "Snippets exportieren und importieren",
                "Nur die eigenen Snippets: als lesbare JSON-Datei, als Markdown für die Notizen oder verschlüsselt. \
                 Beim Import zeigt eine Vorschau, was neu, schon da oder geändert ist.",
                &[("Exportieren …", "snipexport", false), ("Importieren …", "snipimport", false)],
                &mut act,
            );

            ui.label(
                RichText::new(
                    "Die Backup-Datei (.sshc) ist mit AES-256 verschlüsselt. Ohne das Passwort lässt sie sich nicht öffnen – \
                     Kennwörter für Server stehen darin wie auf diesem Gerät nur verschlüsselt.",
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
                    "Keine neuen Hosts in .ssh/config gefunden".to_string()
                } else {
                    format!("{n} Hosts übernommen")
                };
                self.toast(&ctx, msg);
            }
            Some("hostsfile") => {
                let Some(path) = rfd::FileDialog::new()
                    .set_title("Hosts-Datei öffnen (ssh-config-Format)")
                    .add_filter("SSH-Konfiguration", &["config", "conf", "txt"])
                    .add_filter("Alle Dateien", &["*"])
                    .pick_file()
                else {
                    return;
                };
                let msg = match std::fs::read(&path) {
                    Ok(bytes) => {
                        let n = self.vault.import_hosts_file(&String::from_utf8_lossy(&bytes));
                        self.dirty |= n > 0;
                        if n == 0 { "Keine neuen Hosts in der Datei".to_string() } else { format!("{n} Hosts übernommen") }
                    }
                    Err(e) => format!("Datei konnte nicht gelesen werden: {e}"),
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
