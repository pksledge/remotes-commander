//! Snippets out of the app: all own ones or one category, as readable JSON (which the
//! import reads back), as Markdown for the notes, or sealed with a password like the
//! backup.
//!
//! A command can carry a password or a token. Before saving, the dialog names the
//! snippets that look like it and offers the sealed file.

use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::model::{Snippet, Vault};
use crate::theme;
use crate::widgets::*;

/// The format name inside the file (and of the sealed envelope).
pub const FORMAT: &str = "remotes-commander-snippets";
/// The sealed file's ending.
pub const SEALED: &str = "rcsnip";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    #[serde(default)]
    pub kategorie: String,
    pub befehl: String,
    /// The target hosts by name (ids mean nothing on another device).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ziele: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct File {
    pub format: String,
    pub fassung: u32,
    pub exportiert: String,
    pub snippets: Vec<Item>,
}

/// The own snippets to export – all, or those of one category ("" = Meine Snippets).
pub fn items(vault: &Vault, group: Option<&str>, with_targets: bool) -> Vec<Item> {
    let mut out: Vec<Item> = vault
        .snippets
        .iter()
        .filter(|s| group.is_none_or(|g| s.group.trim() == g))
        .map(|s| Item {
            name: s.name.trim().to_string(),
            kategorie: s.group.trim().to_string(),
            befehl: s.command.clone(),
            ziele: if with_targets { targets(vault, s) } else { Vec::new() },
        })
        .collect();
    out.sort_by(|a, b| crate::model::natural_cmp(&a.kategorie, &b.kategorie).then_with(|| crate::model::natural_cmp(&a.name, &b.name)));
    out
}

fn targets(vault: &Vault, s: &Snippet) -> Vec<String> {
    let ids = vault.snippet_targets.get(s.command.trim()).cloned().unwrap_or_default();
    let mut names: Vec<String> = ids.iter().filter_map(|id| vault.host(*id)).map(|h| h.display_name().to_string()).collect();
    names.sort();
    names.dedup();
    names
}

pub fn to_json(items: &[Item], day: &str) -> String {
    let file = File { format: FORMAT.into(), fassung: 1, exportiert: day.into(), snippets: items.to_vec() };
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

/// One heading per category, one per snippet with its command in a code block.
pub fn to_markdown(items: &[Item], day: &str) -> String {
    let mut out = tf!("# Snippets\n\nAus Remotes! Commander exportiert am {day} – {} Snippets.\n", "# Snippets\n\nExported from Remotes! Commander on {day} – {} snippets.\n", items.len());
    let mut group: Option<&str> = None;
    for it in items {
        if group != Some(it.kategorie.as_str()) {
            group = Some(it.kategorie.as_str());
            out.push_str(&format!("\n## {}\n", if it.kategorie.is_empty() { t!("Meine Snippets", "My snippets") } else { &it.kategorie }));
        }
        out.push_str(&format!("\n### {}\n\n", if it.name.is_empty() { t!("(ohne Namen)", "(unnamed)") } else { &it.name }));
        // A command with ``` in it gets a longer fence.
        let fence = if it.befehl.contains("```") { "````" } else { "```" };
        out.push_str(&format!("{fence}bash\n{}\n{fence}\n", it.befehl.trim_end()));
        if !it.ziele.is_empty() {
            out.push_str(&tf!("\nZiele: {}\n", "\nTargets: {}\n", it.ziele.join(", ")));
        }
    }
    out
}

/// The command looks as if it carries a password, a token or a key.
pub fn looks_secret(cmd: &str) -> bool {
    let l = cmd.to_lowercase();
    let words = [
        "password=", "passwd=", "pass=", "pwd=", "--password", "-p'", "-p\"", "sshpass", "token=", "token:", "--token", "api_key", "apikey", "api-key",
        "secret", "authorization:", "bearer ", "private key", "client_secret", "access_key", "aws_secret",
    ];
    if words.iter().any(|w| l.contains(w)) {
        return true;
    }
    // Typical shapes of keys: GitHub, AWS, Slack, OpenAI/Anthropic.
    ["ghp_", "github_pat_", "akia", "xoxb-", "xoxp-", "sk-ant-", "sk-proj-"].iter().any(|p| l.contains(p))
}

pub struct ExportPanel {
    /// None: all own snippets; Some(""): Meine Snippets; Some(g): that category.
    pub group: Option<String>,
    pub with_targets: bool,
    /// 0 JSON, 1 Markdown, 2 sealed.
    pub kind: u8,
    pub password: String,
    pub repeat: String,
}

impl App {
    pub(crate) fn snippet_export_open(&mut self) {
        // From inside a package: that package, to begin with.
        let group = self.snippet_filter.clone().filter(|g| self.vault.snippets.iter().any(|s| s.group.trim() == g));
        self.snippet_export = Some(ExportPanel { group, with_targets: true, kind: 0, password: String::new(), repeat: String::new() });
    }

    pub(crate) fn snippet_export_ui(&mut self, ctx: &egui::Context) {
        let Some(p) = &mut self.snippet_export else { return };
        let mut groups: Vec<String> = Vec::new();
        for s in &self.vault.snippets {
            let g = s.group.trim().to_string();
            if !groups.contains(&g) {
                groups.push(g);
            }
        }
        groups.sort_by(|a, b| crate::model::natural_cmp(a, b));
        let list = items(&self.vault, p.group.as_deref(), p.with_targets);
        let secret: Vec<&str> = list.iter().filter(|i| looks_secret(&i.befehl)).map(|i| i.name.as_str()).collect();
        let (mut save, mut close) = (false, false);
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(20)).corner_radius(10.0);
        egui::Modal::new(egui::Id::unique("snippet_export")).frame(frame).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading(t!("Snippets exportieren", "Export snippets"));
            ui.label(RichText::new(t!("Die eigenen Snippets als Datei – zum Aufheben, zum Vergleichen oder für ein anderes Gerät. Die eingebauten Pakete sind nicht dabei, die hat jede App.", "Your own snippets as a file – to keep, to compare or for another device. The built-in packs are not included; every app has those.")).color(theme::TEXT_DIM()));
            ui.add_space(10.0);
            ui.label(RichText::new(t!("Welche", "Which")).strong());
            ui.horizontal_wrapped(|ui| {
                if ui.selectable_label(p.group.is_none(), tf!("Alle eigenen ({})", "All own ({})", self.vault.snippets.len())).clicked() {
                    p.group = None;
                }
                for g in &groups {
                    let n = self.vault.snippets.iter().filter(|s| s.group.trim() == g).count();
                    let name = if g.is_empty() { t!("Meine Snippets", "My snippets") } else { g.as_str() };
                    if ui.selectable_label(p.group.as_deref() == Some(g.as_str()), format!("{name} ({n})")).clicked() {
                        p.group = Some(g.clone());
                    }
                }
            });
            ui.checkbox(&mut p.with_targets, t!("Ziel-Hosts mitnehmen (nach Namen)", "Include target hosts (by name)"));
            ui.add_space(8.0);
            ui.label(RichText::new(t!("Als", "As")).strong());
            ui.horizontal(|ui| {
                ui.radio_value(&mut p.kind, 0, t!("JSON – lesbar, lässt sich wieder importieren", "JSON – readable, can be imported again"));
            });
            ui.radio_value(&mut p.kind, 1, t!("Markdown – für den Vault, je Snippet Überschrift und Codeblock", "Markdown – for the vault, a heading and code block per snippet"));
            ui.radio_value(&mut p.kind, 2, t!("Verschlüsselt mit Passwort (.rcsnip) – lässt sich wieder importieren", "Encrypted with password (.rcsnip) – can be imported again"));
            if p.kind == 2 {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut p.password).password(true).hint_text(t!("Passwort", "Password")).desired_width(200.0));
                    ui.add(egui::TextEdit::singleline(&mut p.repeat).password(true).hint_text(t!("noch einmal", "once more")).desired_width(200.0));
                });
            }
            if !secret.is_empty() {
                ui.add_space(8.0);
                let names = secret.iter().take(6).copied().collect::<Vec<_>>().join(", ");
                let more = if secret.len() > 6 { tf!(" und {} weitere", " and {} more", secret.len() - 6) } else { String::new() };
                let warn = if p.kind == 2 {
                    tf!("{} Snippets sehen nach Passwort oder Token aus ({names}{more}) – in der verschlüsselten Datei sind sie geschützt.", "{} snippets look like a password or token ({names}{more}) – they are protected in the encrypted file.", secret.len())
                } else {
                    tf!("Achtung: {} Snippets sehen nach Passwort oder Token aus ({names}{more}). In dieser Datei stünden sie lesbar – besser verschlüsselt exportieren.", "Warning: {} snippets look like a password or token ({names}{more}). In this file they would be readable – better to export encrypted.", secret.len())
                };
                ui.label(RichText::new(warn).color(if p.kind == 2 { theme::TEXT_DIM() } else { theme::WARN() }));
            }
            ui.add_space(12.0);
            let pw_ok = p.kind != 2 || (p.password.chars().count() >= 8 && p.password == p.repeat);
            if p.kind == 2 && !pw_ok {
                ui.label(RichText::new(t!("Passwort: mindestens 8 Zeichen, zweimal gleich", "Password: at least 8 characters, entered twice identically")).small().color(theme::TEXT_DIM()));
            }
            ui.horizontal(|ui| {
                save = ui.add_enabled(!list.is_empty() && pw_ok, accent_btn(&tf!("{} Snippets speichern …", "Save {} snippets …", list.len()))).clicked();
                close = ui.button(t!("Abbrechen", "Cancel")).clicked();
            });
        });
        if close {
            self.snippet_export = None;
            return;
        }
        if !save {
            return;
        }
        let p = self.snippet_export.as_ref().unwrap();
        let day = crate::exchange::day_of(crate::model::now());
        let (text, ending, what) = match p.kind {
            1 => (Ok(to_markdown(&list, &day)), "md", "Markdown"),
            2 => (crate::crypto::seal_text(&to_json(&list, &day), &p.password, FORMAT), SEALED, t!("Snippets, verschlüsselt", "Snippets, encrypted")),
            _ => (Ok(to_json(&list, &day)), "json", "Snippets"),
        };
        let text = match text {
            Ok(t) => t,
            Err(e) => {
                self.toast(ctx, tf!("Nicht gespeichert: {e}", "Not saved: {e}"));
                return;
            }
        };
        let base = match &p.group {
            Some(g) if !g.is_empty() => format!("snippets-{}-{day}", g.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "-")),
            _ => format!("snippets-{day}"),
        };
        let Some(path) = rfd::FileDialog::new().set_title(t!("Snippets speichern", "Save snippets")).set_file_name(format!("{base}.{ending}")).add_filter(what, &[ending]).save_file() else {
            return;
        };
        match std::fs::write(&path, text) {
            Ok(()) => {
                self.toast(ctx, tf!("{} Snippets gespeichert: {}", "{} snippets saved: {}", list.len(), path.display()));
                self.snippet_export = None;
            }
            Err(e) => self.toast(ctx, tf!("Nicht gespeichert: {e}", "Not saved: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Host;

    fn vault() -> Vault {
        let mut v = Vault::default();
        v.hosts = vec![Host { id: 1, label: "Server 1".into(), address: "pve".into(), ..Default::default() }];
        v.snippets = vec![
            Snippet { id: 10, name: "Speicher".into(), command: "df -h".into(), group: String::new() },
            Snippet { id: 11, name: "Neustart".into(), command: "sudo systemctl restart nginx".into(), group: "Web".into() },
            Snippet { id: 12, name: "Anmelden".into(), command: "curl -H 'Authorization: Bearer x' https://a".into(), group: "Web".into() },
        ];
        v.snippet_targets.insert("df -h".into(), vec![1, 99]);
        v
    }

    #[test]
    fn export_reads_back_through_the_import() {
        let v = vault();
        let list = items(&v, None, true);
        assert_eq!(list.len(), 3);
        // Targets by name; a host that is gone is left out.
        assert_eq!(list.iter().find(|i| i.befehl == "df -h").unwrap().ziele, ["Server 1"]);
        let json = to_json(&list, "2026-11-27");
        let back = crate::snippet_import::parse(&json);
        assert_eq!(back.len(), 3, "{back:#?}");
        let n = back.iter().find(|p| p.name == "Neustart").unwrap();
        assert_eq!((n.group.as_str(), n.command.as_str()), ("Web", "sudo systemctl restart nginx"));
        assert_eq!(back.iter().find(|p| p.command == "df -h").unwrap().targets, ["Server 1"]);
    }

    #[test]
    fn one_category_and_markdown() {
        let v = vault();
        let web = items(&v, Some("Web"), false);
        assert_eq!(web.len(), 2);
        assert!(web.iter().all(|i| i.ziele.is_empty()));
        let md = to_markdown(&items(&v, None, true), "2026-11-27");
        assert!(md.contains("## Meine Snippets") && md.contains("## Web") && md.contains("### Neustart\n\n```bash\nsudo systemctl restart nginx\n```"));
        assert!(md.contains("Ziele: Server 1"));
    }

    #[test]
    fn secrets_are_noticed() {
        assert!(looks_secret("curl -H 'Authorization: Bearer abc' x"));
        assert!(looks_secret("mysql -u root -p'geheim'"));
        assert!(looks_secret("export GITHUB=ghp_abcdef"));
        assert!(looks_secret("sshpass -p x ssh host"));
        assert!(!looks_secret("df -h"));
        assert!(!looks_secret("docker compose pull && docker compose up -d"));
    }

    #[test]
    fn a_sealed_export_reads_back_only_with_its_password() {
        let list = items(&vault(), None, true);
        let sealed = crate::crypto::seal_text(&to_json(&list, "2026-11-27"), "lang-genug-1", FORMAT).unwrap();
        // Nothing of the commands is readable, and it is not taken for a backup.
        assert!(!sealed.contains("Bearer") && !sealed.contains("nginx"));
        assert!(crate::crypto::is_sealed(&sealed, FORMAT) && !crate::crypto::is_sealed(&sealed, crate::crypto::FORMAT));
        assert!(crate::crypto::open_text(&sealed, "falsch", FORMAT).is_err());
        let plain = crate::crypto::open_text(&sealed, "lang-genug-1", FORMAT).unwrap();
        assert_eq!(crate::snippet_import::parse(&plain).len(), 3);
    }
}
