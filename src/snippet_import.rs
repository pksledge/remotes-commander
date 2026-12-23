//! Bringing snippets in from another program: pasted text or a file.
//! Understands JSON exports, CSV/TSV tables and plain lists, and guesses names
//! where there are none.

use eframe::egui::{self, RichText};
use serde_json::Value;

use crate::app::App;
use crate::model::{ConfigEntry, Snippet};
use crate::theme;
use crate::widgets::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parsed {
    pub name: String,
    pub command: String,
    pub group: String,
    /// Target hosts by name (Remotes! Commander's own export, `ziele`).
    pub targets: Vec<String>,
    /// The source names a category, even an empty one ("Meine Snippets" in the own
    /// export) – then it is kept as it is instead of the dialog's fallback.
    pub group_given: bool,
}

pub struct Panel {
    pub text: String,
    pub group: String,
    pub keep_groups: bool,
    /// Snippets copied one by one (each clipboard text is one snippet, even multi-line).
    pub collected: Vec<Parsed>,
    /// Adds whatever is copied next while the dialog is open.
    pub watch: bool,
    pub last_clip: String,
    pub next_poll: f64,
    /// What happens with a snippet of the same name and category but another command.
    pub on_change: OnChange,
    /// A sealed export waiting for its password, and the password typed.
    pub sealed: Option<String>,
    pub password: String,
    pub sealed_error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnChange {
    Skip,
    Replace,
    Copy,
}

/// How a found snippet stands to what is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    New,
    /// The same command is there already (own or built in): left out.
    Same,
    /// An own snippet of that name in that category has another command.
    Changed,
}

const NAME_KEYS: [&str; 8] = ["name", "label", "title", "description", "alias", "key", "titel", "bezeichnung"];
const CMD_KEYS: [&str; 8] = ["command", "script", "content", "cmd", "value", "body", "snippet", "befehl"];
const GROUP_KEYS: [&str; 9] = ["group", "category", "folder", "tag", "tags", "package", "gruppe", "kategorie", "ordner"];

pub fn parse(text: &str) -> Vec<Parsed> {
    let t = text.trim_start_matches('\u{feff}').trim();
    if t.is_empty() {
        return Vec::new();
    }
    let mut out = if t.starts_with('[') || t.starts_with('{') {
        match serde_json::from_str::<Value>(t) {
            Ok(v) => {
                let mut v_out = Vec::new();
                from_json(&v, &mut v_out);
                v_out
            }
            Err(_) => from_lines(t),
        }
    } else if let Some(rows) = from_table(t) {
        rows
    } else {
        from_lines(t)
    };
    for p in &mut out {
        p.command = p.command.trim_end().to_string();
        p.name = p.name.trim().to_string();
        if p.name.is_empty() {
            p.name = guess_name(&p.command);
        }
    }
    out.retain(|p| !p.command.trim().is_empty());
    out
}

fn pick<'a>(obj: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    for k in keys {
        if let Some((_, v)) = obj.iter().find(|(name, _)| name.eq_ignore_ascii_case(k)) {
            if !v.is_null() {
                return Some(v);
            }
        }
    }
    None
}

fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(as_text).find(|s| !s.is_empty()).unwrap_or_default(),
        Value::Object(o) => pick(o, &["name", "label", "title"]).map(as_text).unwrap_or_default(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Walks any JSON shape and collects every object that carries a command.
fn from_json(v: &Value, out: &mut Vec<Parsed>) {
    match v {
        Value::Array(items) => items.iter().for_each(|i| from_json(i, out)),
        Value::Object(o) => {
            if let Some(cmd) = pick(o, &CMD_KEYS).filter(|c| c.is_string()) {
                let targets = pick(o, &["ziele", "targets"])
                    .and_then(|t| t.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str()).map(str::to_string).collect())
                    .unwrap_or_default();
                let group = pick(o, &GROUP_KEYS);
                out.push(Parsed {
                    name: pick(o, &NAME_KEYS).map(as_text).unwrap_or_default(),
                    command: as_text(cmd),
                    group_given: group.is_some(),
                    group: group.map(as_text).unwrap_or_default(),
                    targets,
                });
            } else {
                o.values().for_each(|i| from_json(i, out));
            }
        }
        _ => {}
    }
}

/// A CSV/TSV/semicolon table with a header row that names a command column.
fn from_table(t: &str) -> Option<Vec<Parsed>> {
    let first = t.lines().next()?;
    let sep = ['\t', ';', ','].into_iter().max_by_key(|c| first.matches(*c).count())?;
    if !first.contains(sep) {
        return None;
    }
    let rows = split_table(t, sep);
    let header: Vec<String> = rows.first()?.iter().map(|h| h.trim().to_lowercase()).collect();
    let col = |keys: &[&str]| header.iter().position(|h| keys.iter().any(|k| h == k));
    let cmd = col(&CMD_KEYS)?;
    let name = col(&NAME_KEYS);
    let group = col(&GROUP_KEYS);
    let get = |r: &Vec<String>, i: Option<usize>| i.and_then(|i| r.get(i)).cloned().unwrap_or_default();
    Some(
        rows.iter()
            .skip(1)
            .map(|r| Parsed { name: get(r, name), command: get(r, Some(cmd)), group: get(r, group), ..Default::default() })
            .collect(),
    )
}

// A common CSV layout for host lists has the columns
// Groups,Label,Tags,Hostname/IP,Protocol,Port,Username,Password ("hostname/ip" and
// "groups" below). The password column is never read.
const HOST_KEYS: [&str; 7] = ["hostname", "hostname/ip", "host", "address", "ip", "server", "addr"];
/// Group columns of a host table (tags are not groups there).
const HOST_GROUP_KEYS: [&str; 6] = ["groups", "group", "gruppe", "folder", "ordner", "category"];
const LABEL_KEYS: [&str; 4] = ["label", "name", "title", "alias"];
const USER_KEYS: [&str; 3] = ["username", "user", "login"];
// `identity` is another common field name for the key.
const IDENTITY_KEYS: [&str; 4] = ["identityfile", "identity_file", "key_path", "identity"];
const STARTUP_KEYS: [&str; 3] = ["startup_snippet", "startup_command", "startupcommand"];

/// The copy shortcut as this platform names it.
#[cfg(target_os = "macos")]
const COPY_KEYS: &str = "Cmd+C";
#[cfg(not(target_os = "macos"))]
const COPY_KEYS: &str = "Strg+C";

/// Hosts from an exported list – a JSON file (any shape) or a table with a header row
/// naming an address column. ssh-config text is read by `model::parse_ssh_entries`.
pub fn parse_hosts(text: &str) -> Vec<ConfigEntry> {
    let t = text.trim_start_matches('\u{feff}').trim();
    let mut out = Vec::new();
    if t.starts_with('[') || t.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<Value>(t) {
            hosts_from_json(&v, &mut out);
        }
    } else if let Some(first) = t.lines().next() {
        let sep = ['\t', ';', ','].into_iter().max_by_key(|c| first.matches(*c).count()).unwrap_or(',');
        let rows = split_table(t, sep);
        if let Some(head) = rows.first() {
            let header: Vec<String> = head.iter().map(|h| h.trim().to_lowercase()).collect();
            let col = |keys: &[&str]| keys.iter().find_map(|k| header.iter().position(|h| h == k));
            if let Some(addr) = col(&HOST_KEYS).filter(|_| col(&CMD_KEYS).is_none()) {
                let get = |r: &Vec<String>, i: Option<usize>| {
                    i.and_then(|i| r.get(i)).map(|s| s.trim().to_string()).unwrap_or_default()
                };
                for r in rows.iter().skip(1) {
                    out.extend(entry(
                        get(r, Some(addr)),
                        get(r, col(&LABEL_KEYS)),
                        get(r, col(&USER_KEYS)),
                        get(r, col(&["port"])),
                        get(r, col(&HOST_GROUP_KEYS)),
                        get(r, col(&IDENTITY_KEYS)),
                        get(r, col(&STARTUP_KEYS)),
                    ));
                }
            }
        }
    }
    out
}

fn hosts_from_json(v: &Value, out: &mut Vec<ConfigEntry>) {
    match v {
        Value::Array(items) => items.iter().for_each(|i| hosts_from_json(i, out)),
        Value::Object(o) => {
            let addr = pick(o, &HOST_KEYS).filter(|a| a.is_string());
            if let (Some(addr), None) = (addr, pick(o, &CMD_KEYS)) {
                let text = |keys: &[&str]| pick(o, keys).map(as_text).unwrap_or_default();
                out.extend(entry(
                    as_text(addr),
                    text(&LABEL_KEYS),
                    text(&USER_KEYS),
                    text(&["port"]),
                    text(&GROUP_KEYS),
                    text(&IDENTITY_KEYS),
                    text(&STARTUP_KEYS),
                ));
            } else {
                o.values().for_each(|i| hosts_from_json(i, out));
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn entry(
    addr: String,
    label: String,
    user: String,
    port: String,
    group: String,
    identity: String,
    startup: String,
) -> Option<ConfigEntry> {
    let addr = addr.trim().to_string();
    if addr.is_empty() || addr.contains(char::is_whitespace) {
        return None;
    }
    let label = if label.trim().is_empty() { addr.clone() } else { label.trim().to_string() };
    Some(ConfigEntry {
        names: vec![label],
        hostname: addr,
        user,
        port: port.trim().parse().unwrap_or(22),
        identity,
        group,
        startup: startup.trim().to_string(),
    })
}

/// Whether the text is a structured snippet export (JSON or a table with a command
/// column) – as opposed to plain lines, where every line would count as a snippet.
pub fn has_structured_snippets(text: &str) -> bool {
    let t = text.trim_start_matches('\u{feff}').trim();
    if t.starts_with('[') || t.starts_with('{') {
        let mut v_out = Vec::new();
        if let Ok(v) = serde_json::from_str::<Value>(t) {
            from_json(&v, &mut v_out);
        }
        return !v_out.is_empty();
    }
    from_table(t).is_some_and(|r| !r.is_empty())
}

/// Splits a delimited table, honouring "quoted" fields (which may span lines).
fn split_table(t: &str, sep: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' if field.is_empty() && !quoted => quoted = true,
            '"' if quoted => quoted = false,
            c if c == sep && !quoted => row.push(std::mem::take(&mut field)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut field));
                if row.iter().any(|f| !f.trim().is_empty()) {
                    rows.push(std::mem::take(&mut row));
                }
                row.clear();
            }
            c => field.push(c),
        }
    }
    row.push(field);
    if row.iter().any(|f| !f.trim().is_empty()) {
        rows.push(row);
    }
    rows
}

/// Plain text. A line "# Name" starts a named snippet whose command is the lines
/// below it (until a blank line or the next "#"). Otherwise each line is one
/// snippet; "Name<TAB>Befehl", "Name | Befehl" and "Name: Befehl" give it a name.
fn from_lines(t: &str) -> Vec<Parsed> {
    let mut out = Vec::new();
    let mut current: Option<Parsed> = None;
    let flush = |cur: &mut Option<Parsed>, out: &mut Vec<Parsed>| {
        if let Some(p) = cur.take() {
            out.push(p);
        }
    };
    for raw in t.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim();
        if let Some(title) = trimmed.strip_prefix('#').filter(|s| !s.starts_with('!')) {
            flush(&mut current, &mut out);
            current = Some(Parsed { name: title.trim().to_string(), ..Default::default() });
            continue;
        }
        if trimmed.is_empty() {
            flush(&mut current, &mut out);
            continue;
        }
        if let Some(p) = current.as_mut() {
            if !p.command.is_empty() {
                p.command.push('\n');
            }
            p.command.push_str(line);
            continue;
        }
        out.push(split_named(trimmed));
    }
    flush(&mut current, &mut out);
    out
}

fn split_named(line: &str) -> Parsed {
    let plain = |s: &str| {
        let s = s.trim();
        !s.is_empty()
            && s.chars().count() <= 40
            && !s.contains(['$', '/', '|', '>', '<', '&', ';', '=', '"', '\'', '`', '(', '{', '['])
    };
    for sep in ["\t", " | ", " :: ", ": "] {
        if let Some((a, b)) = line.split_once(sep) {
            if plain(a) && !b.trim().is_empty() {
                return Parsed { name: a.trim().to_string(), command: b.trim().to_string(), ..Default::default() };
            }
        }
    }
    Parsed { command: line.to_string(), ..Default::default() }
}

fn clipboard_text() -> Option<String> {
    arboard::Clipboard::new()
        .and_then(|mut c| c.get_text())
        .ok()
        .map(|t| t.trim_end().to_string())
        .filter(|t| !t.trim().is_empty())
}

/// A copied export (JSON or table) goes into the text field; anything else is one
/// snippet as it is, even over several lines.
fn add_copied(panel: &mut Panel, text: &str) {
    if has_structured_snippets(text) {
        if !panel.text.trim().is_empty() {
            panel.text.push_str("\n\n");
        }
        panel.text.push_str(text.trim());
    } else if !panel.collected.iter().any(|p| same_command(&p.command, text)) {
        let command = text.trim_matches('\n').to_string();
        panel.collected.push(Parsed { name: guess_name(&command), command, ..Default::default() });
    }
}

/// Collapses whitespace so `df  -h` and `df -h` count as the same command.
fn same_command(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

/// The category a found snippet goes into.
fn target_group(p: &Parsed, keep_groups: bool, group: &str) -> String {
    if keep_groups && (p.group_given || !p.group.trim().is_empty()) { p.group.trim().to_string() } else { group.trim().to_string() }
}

/// Each found snippet with how it stands: new, the same command as one there already
/// (or earlier in the list), or an own one of that name and category with another command.
pub fn classify(found: &[Parsed], existing: &[Snippet], keep_groups: bool, group: &str) -> Vec<(Parsed, Standing)> {
    let mut out: Vec<(Parsed, Standing)> = Vec::new();
    for p in found {
        let g = target_group(p, keep_groups, group);
        let same = existing.iter().any(|s| same_command(&s.command, &p.command))
            || crate::library::LIBRARY.iter().any(|(_, _, c)| same_command(c, &p.command))
            || out.iter().any(|(o, _)| same_command(&o.command, &p.command));
        let changed = !same && existing.iter().any(|s| s.group.trim() == g && s.name.trim().eq_ignore_ascii_case(p.name.trim()));
        out.push((p.clone(), if same { Standing::Same } else if changed { Standing::Changed } else { Standing::New }));
    }
    out
}

fn guess_name(cmd: &str) -> String {
    let first = cmd.lines().next().unwrap_or("").trim();
    let words: Vec<&str> = first.split_whitespace().filter(|w| *w != "sudo").take(3).collect();
    let mut s = words.join(" ");
    if s.chars().count() > 32 {
        s = s.chars().take(31).collect::<String>() + "…";
    }
    s
}

impl App {
    pub(crate) fn snippet_import_open(&mut self) {
        self.snippet_import_with(String::new());
    }

    /// Opens the import with text already in it (e.g. from files chosen elsewhere).
    pub(crate) fn snippet_import_with(&mut self, text: String) {
        self.snippet_import = Some(Panel {
            text,
            group: t!("Importiert", "Imported").into(),
            keep_groups: true,
            collected: Vec::new(),
            watch: false,
            last_clip: String::new(),
            next_poll: 0.0,
            on_change: OnChange::Skip,
            sealed: None,
            password: String::new(),
            sealed_error: None,
        });
    }

    pub(crate) fn snippet_import_ui(&mut self, ctx: &egui::Context) {
        let Some(panel) = &mut self.snippet_import else { return };
        if panel.watch {
            let now = ctx.input(|i| i.time);
            if now >= panel.next_poll {
                panel.next_poll = now + 0.5;
                if let Some(t) = clipboard_text().filter(|t| *t != panel.last_clip) {
                    panel.last_clip = t.clone();
                    add_copied(panel, &t);
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        let mut found = parse(&panel.text);
        found.extend(panel.collected.iter().cloned());
        let mut close = false;
        let mut take = false;
        let mut pick_file = false;
        let mut pasted_nothing = false;
        crate::kit::modal(ctx, "snippet_import", |ui| {
            ui.set_width(640.0);
            ui.heading(t!("Snippets importieren", "Import snippets"));
            crate::kit::explain(
                ui,
                &tf!(
                    "Export-Dateien (JSON, CSV) und Listen lassen sich wählen oder ins Feld einfügen. \
                     Lässt sich im bisherigen Programm nichts exportieren, geht es Snippet für Snippet: \
                     „Beim Kopieren sammeln“ einschalten, dort ein Snippet öffnen, den Befehl markieren und \
                     {COPY_KEYS} drücken – jedes Kopierte wird hier ein eigenes Snippet, auch mehrzeilige.", "Export files (JSON, CSV) and lists can be chosen or pasted into the field. If nothing can be exported from your previous program, go snippet by snippet: turn on “Collect on copy”, open a snippet there, select the command and press {COPY_KEYS} – each copied item becomes its own snippet here, including multi-line ones."
                ),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button(t!("Datei wählen …", "Choose file …")).clicked() {
                    pick_file = true;
                }
                if ui
                    .button(t!("Aus Zwischenablage einfügen", "Paste from clipboard"))
                    .on_hover_text(t!("Fügt den kopierten Text hinzu – eine Export-Liste oder ein einzelnes Snippet", "Adds the copied text – an export list or a single snippet"))
                    .clicked()
                {
                    match clipboard_text() {
                        Some(t) => {
                            panel.last_clip = t.clone();
                            add_copied(panel, &t);
                        }
                        None => pasted_nothing = true,
                    }
                }
                let was = panel.watch;
                crate::kit::check(ui, &mut panel.watch, t!("Beim Kopieren sammeln", "Collect on copy"))
                    .on_hover_text(t!("Alles, was Sie ab jetzt kopieren, wird als Snippet hinzugefügt", "Everything you copy from now on is added as a snippet"));
                if panel.watch && !was {
                    // What is already in the clipboard is not taken.
                    panel.last_clip = clipboard_text().unwrap_or_default();
                }
                if (!panel.text.is_empty() || !panel.collected.is_empty()) && ui.button(t!("Leeren", "Clear")).clicked() {
                    panel.text.clear();
                    panel.collected.clear();
                }
            });
            egui::ScrollArea::vertical().id_salt("import_text").max_height(180.0).show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut panel.text)
                        .font(egui::TextStyle::Monospace)
                        .hint_text(t!("# Webserver neu starten\nsudo systemctl restart nginx\n\nSpeicherplatz: df -h", "# Restart web server\nsudo systemctl restart nginx\n\nDisk space: df -h"))
                        .desired_rows(8)
                        .desired_width(f32::INFINITY),
                );
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(t!("Kategorie", "Category"));
                ui.add(egui::TextEdit::singleline(&mut panel.group).desired_width(180.0));
                crate::kit::check(ui, &mut panel.keep_groups, t!("Kategorien aus der Datei behalten", "Keep categories from the file"));
            });
            // A sealed export: the password first, then it reads like any other.
            if panel.sealed.is_some() {
                ui.add_space(6.0);
                ui.label(RichText::new(t!("Die Datei ist verschlüsselt.", "The file is encrypted.")).font(crate::theme::heavy(16.0)));
                ui.horizontal(|ui| {
                    let f = ui.add(egui::TextEdit::singleline(&mut panel.password).password(true).hint_text(t!("Passwort", "Password")).desired_width(220.0));
                    let enter = f.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.button(t!("Öffnen", "Open")).clicked() || enter {
                        match crate::crypto::open_text(panel.sealed.as_deref().unwrap_or(""), &panel.password, crate::snippet_export::FORMAT) {
                            Ok(plain) => {
                                panel.text = plain;
                                panel.sealed = None;
                                panel.sealed_error = None;
                            }
                            Err(e) => panel.sealed_error = Some(e),
                        }
                        panel.password.clear();
                    }
                });
                if let Some(e) = &panel.sealed_error {
                    ui.label(RichText::new(e).color(theme::WARN()));
                }
            }
            ui.add_space(6.0);
            let sorted = classify(&found, &self.vault.snippets, panel.keep_groups, &panel.group);
            let count = |w: Standing| sorted.iter().filter(|(_, s)| *s == w).count();
            let (new, same, changed) = (count(Standing::New), count(Standing::Same), count(Standing::Changed));
            ui.label(
                RichText::new(if found.is_empty() {
                    t!("Noch nichts erkannt.", "Nothing recognized yet.").to_string()
                } else {
                    let mut parts = vec![tf!("{new} neu", "{new} new")];
                    if same > 0 {
                        parts.push(tf!("{same} gibt es schon (werden übersprungen)", "{same} already exist (will be skipped)"));
                    }
                    if changed > 0 {
                        parts.push(tf!("{changed} geändert", "{changed} changed"));
                    }
                    tf!("{} Snippets erkannt: {}.", "{} snippets recognized: {}.", found.len(), parts.join(" · "))
                })
                .font(theme::heavy(16.0)),
            );
            if changed > 0 {
                ui.label(RichText::new(t!("Geänderte – gleicher Name in derselben Kategorie, anderer Befehl:", "Changed – same name in the same category, different command:")).small().color(theme::TEXT_DIM()));
                ui.horizontal(|ui| {
                    crate::kit::radio(ui, &mut panel.on_change, OnChange::Skip, t!("überspringen", "skip"));
                    crate::kit::radio(ui, &mut panel.on_change, OnChange::Replace, t!("ersetzen", "replace"));
                    crate::kit::radio(ui, &mut panel.on_change, OnChange::Copy, t!("als Kopie dazu", "add as copy"));
                });
            }
            if !found.is_empty() {
                egui::ScrollArea::vertical().id_salt("import_preview").max_height(170.0).show(ui, |ui| {
                    for (p, standing) in &sorted {
                        ui.horizontal(|ui| {
                            let (mark, col) = match standing {
                                Standing::New => (t!("neu", "new"), theme::ACCENT()),
                                Standing::Same => (t!("schon da", "already there"), theme::TEXT_DIM()),
                                Standing::Changed => (t!("geändert", "changed"), theme::WARN()),
                            };
                            ui.label(RichText::new(mark).small().color(col));
                            ui.label(RichText::new(&p.name).font(crate::theme::heavy(16.0)));
                            if !p.group.is_empty() && panel.keep_groups {
                                ui.label(RichText::new(&p.group).small().color(theme::ACCENT()));
                            }
                            if !p.targets.is_empty() {
                                ui.label(RichText::new(format!("→ {}", p.targets.join(", "))).small().color(theme::TEXT_DIM()));
                            }
                        });
                        let first = p.command.lines().next().unwrap_or("");
                        let more = if p.command.lines().count() > 1 { "  …" } else { "" };
                        ui.label(RichText::new(format!("{first}{more}")).monospace().small().color(theme::TEXT_DIM()));
                    }
                });
            }
            ui.add_space(10.0);
            let takes = new + if panel.on_change == OnChange::Skip { 0 } else { changed };
            ui.horizontal(|ui| {
                take = ui.add_enabled(takes > 0, accent_btn(t!("Übernehmen", "Import"))).clicked();
                close = ui.button(t!("Abbrechen", "Cancel")).clicked();
            });
        });
        if pasted_nothing {
            self.toast(ctx, t!("In der Zwischenablage steht kein Text", "There is no text on the clipboard"));
        }
        if pick_file {
            if let Some(path) = rfd::FileDialog::new()
                .set_title(t!("Snippets-Datei öffnen", "Open snippets file"))
                .add_filter("Snippets", &["json", crate::snippet_export::SEALED, "csv", "tsv", "txt", "sh", "md"])
                .add_filter(t!("Alle Dateien", "All files"), &["*"])
                .pick_file()
            {
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        if let Some(p) = &mut self.snippet_import {
                            let text = String::from_utf8_lossy(&bytes).into_owned();
                            if crate::crypto::is_sealed(&text, crate::snippet_export::FORMAT) {
                                p.sealed = Some(text);
                                p.sealed_error = None;
                            } else {
                                p.text = text;
                            }
                        }
                    }
                    Err(e) => self.toast(ctx, tf!("Datei konnte nicht gelesen werden: {e}", "File could not be read: {e}")),
                }
            }
        }
        if take {
            let panel = self.snippet_import.take().unwrap();
            let (mut added, mut replaced) = (0, 0);
            for (p, standing) in classify(&found, &self.vault.snippets, panel.keep_groups, &panel.group) {
                let group = target_group(&p, panel.keep_groups, &panel.group);
                match (standing, panel.on_change) {
                    (Standing::Same, _) | (Standing::Changed, OnChange::Skip) => continue,
                    (Standing::Changed, OnChange::Replace) => {
                        if let Some(s) = self.vault.snippets.iter_mut().find(|s| s.group.trim() == group && s.name.trim().eq_ignore_ascii_case(p.name.trim())) {
                            s.command = p.command.clone();
                            replaced += 1;
                        }
                    }
                    (Standing::Changed, OnChange::Copy) => {
                        let name = {
                            let names: Vec<&str> = self.vault.snippets.iter().map(|x| x.name.as_str()).collect();
                            crate::model::copy_name(&p.name, &names)
                        };
                        let id = self.vault.new_id();
                        self.vault.snippets.push(Snippet { id, name, command: p.command.clone(), group: group.clone() });
                        added += 1;
                    }
                    (Standing::New, _) => {
                        let id = self.vault.new_id();
                        self.vault.snippets.push(Snippet { id, name: p.name.clone(), command: p.command.clone(), group: group.clone() });
                        added += 1;
                    }
                }
                // Targets by name: the hosts of that name here.
                if !p.targets.is_empty() {
                    let ids: Vec<u64> = self.vault.hosts.iter().filter(|h| p.targets.iter().any(|t| t == h.display_name())).map(|h| h.id).collect();
                    if !ids.is_empty() {
                        let list = self.vault.snippet_targets.entry(p.command.trim().to_string()).or_default();
                        for id in ids {
                            if !list.contains(&id) {
                                list.push(id);
                            }
                        }
                    }
                }
            }
            if !panel.group.trim().is_empty() {
                self.snippet_filter = None;
            }
            self.dirty = true;
            let msg = if replaced > 0 { tf!("{added} Snippets übernommen, {replaced} ersetzt", "{added} snippets imported, {replaced} replaced") } else { tf!("{added} Snippets übernommen", "{added} snippets imported") };
            self.toast(ctx, msg);
        } else if close {
            self.snippet_import = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn host_table_with_group_and_label_columns_is_read() {
        // A host table with group, label and tag columns (password column ignored).
        let csv = "Groups,Label,Tags,Hostname/IP,Protocol,Port,Username,Password\n\
                   Project/Dev,Web Server,dev,192.168.1.1,ssh,2300,admin,password123\n\
                   ,Database,\"db,mysql\",db.example.com,ssh,4567,dbuser,\n";
        let h = super::parse_hosts(csv);
        assert_eq!(h.len(), 2);
        assert_eq!((h[0].hostname.as_str(), h[0].port, h[0].user.as_str()), ("192.168.1.1", 2300, "admin"));
        assert_eq!(h[0].group, "Project/Dev");
        assert_eq!((h[1].names[0].as_str(), h[1].hostname.as_str()), ("Database", "db.example.com"));
    }

    #[test]
    fn plain_lines_and_blocks() {
        let p = parse("Speicherplatz: df -h\nuptime\n\n# Neustart\nsudo systemctl restart nginx\nsystemctl status nginx\n");
        assert_eq!(p.len(), 3);
        assert_eq!((p[0].name.as_str(), p[0].command.as_str()), ("Speicherplatz", "df -h"));
        assert_eq!(p[1].command, "uptime");
        assert_eq!(p[2].name, "Neustart");
        assert_eq!(p[2].command, "sudo systemctl restart nginx\nsystemctl status nginx");
    }

    #[test]
    fn copied_snippets_stay_whole_and_single() {
        let mut p = super::Panel {
            text: String::new(),
            group: String::new(),
            keep_groups: true,
            collected: Vec::new(),
            watch: true,
            last_clip: String::new(),
            next_poll: 0.0,
            on_change: super::OnChange::Skip,
            sealed: None,
            password: String::new(),
            sealed_error: None,
        };
        super::add_copied(&mut p, "# Platte prüfen\ndf -h\n\nfree -m");
        super::add_copied(&mut p, "df -h");
        super::add_copied(&mut p, "# Platte prüfen\ndf -h\n\nfree -m");
        assert_eq!(p.collected.len(), 2);
        assert_eq!(p.collected[0].command, "# Platte prüfen\ndf -h\n\nfree -m");
    }

    #[test]
    fn german_table_headers() {
        let p = parse("Name;Befehl;Kategorie\nPlatz;df -h;System\n");
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].name.as_str(), p[0].command.as_str(), p[0].group.as_str()), ("Platz", "df -h", "System"));
    }

    #[test]
    fn commands_with_colons_stay_whole() {
        let p = parse("docker run -p 8080:80 nginx\nscp datei host:/tmp/");
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].command, "docker run -p 8080:80 nginx");
        assert_eq!(p[1].command, "scp datei host:/tmp/");
    }

    #[test]
    fn json_any_shape() {
        let p = parse(r#"{"snippets":[{"label":"Logs","script":"journalctl -f","tags":["System"]},{"name":"x","content":"ls -la"}]}"#);
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].name.as_str(), p[0].command.as_str(), p[0].group.as_str()), ("Logs", "journalctl -f", "System"));
        assert_eq!(p[1].command, "ls -la");
    }

    #[test]
    fn csv_with_quotes_and_lines() {
        let p = parse("Name,Script,Group\nUpdate,\"sudo apt update && sudo apt upgrade -y\",Pakete\nZwei,\"echo a\necho \"\"b\"\"\",\n");
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].group, "Pakete");
        assert_eq!(p[1].command, "echo a\necho \"b\"");
    }

    #[test]
    fn semicolon_table() {
        let p = parse("label;command\nDisk;df -h\n");
        assert_eq!((p[0].name.as_str(), p[0].command.as_str()), ("Disk", "df -h"));
    }
}

#[cfg(test)]
mod file_check {
    /// `RC_SNIPPET_FILE=<datei> cargo test snippet_file -- --ignored --nocapture`:
    /// how the import reads a file, name and first command line per snippet.
    #[test]
    #[ignore]
    fn snippet_file() {
        let path = std::env::var("RC_SNIPPET_FILE").expect("RC_SNIPPET_FILE");
        let text = std::fs::read_to_string(path).unwrap();
        let found = super::parse(&text);
        for p in &found {
            println!("{} | {} Zeilen | {}", p.name, p.command.lines().count(), p.command.lines().next().unwrap_or(""));
        }
        println!("GESAMT {}", found.len());
    }

    #[test]
    fn hash_headed_blocks() {
        let found = super::parse("#Eins
ls -l
pwd

#Zwei
df -h
");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "Eins");
        assert_eq!(found[0].command, "ls -l
pwd");
        assert_eq!(found[1].command, "df -h");
    }

    #[test]
    fn found_snippets_are_sorted_into_new_same_and_changed() {
        use super::{classify, parse, Standing};
        use crate::model::Snippet;
        let have = vec![
            Snippet { id: 1, name: "Speicher".into(), command: "df -h".into(), group: "System".into() },
            // An empty category in the own export is "Meine Snippets", not "none given".
            Snippet { id: 3, name: "Platz".into(), command: "du -sh .".into(), group: String::new() },
            Snippet { id: 2, name: "Neustart".into(), command: "systemctl restart nginx".into(), group: "Web".into() },
        ];
        let found = parse(r#"{"format":"remotes-commander-snippets","snippets":[
            {"name":"Speicher","kategorie":"System","befehl":"df  -h"},
            {"name":"Platz","kategorie":"","befehl":"du -sh *"},
            {"name":"neustart","kategorie":"Web","befehl":"systemctl restart apache2","ziele":["Server 1"]},
            {"name":"Neustart","kategorie":"Andere","befehl":"reboot now"},
            {"name":"Logs","kategorie":"Web","befehl":"journalctl -u nginx -n 50"}]}"#);
        let sorted = classify(&found, &have, true, "Importiert");
        let st: Vec<Standing> = sorted.iter().map(|(_, s)| *s).collect();
        // Same command (spaces don't count) · same name and category, other command ·
        // same name in another category is new · new.
        assert_eq!(st, [Standing::Same, Standing::Changed, Standing::Changed, Standing::New, Standing::New]);
        assert_eq!(sorted[2].0.targets, ["Server 1"]);
    }
}
