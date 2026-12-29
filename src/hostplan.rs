//! `--hostplan <datei>`: tidying the host list by a written plan instead of by hand –
//! delete entries that are there twice, correct some, add what is missing.
//!
//! The plan is a small JSON file somebody can read before it is carried out. Without
//! `--anwenden` nothing is changed: the app says step by step what it would do. Every
//! step names its host by name and address (and the SSH user where two entries share
//! both); a step that fits no entry or more than one stops the whole plan – either all
//! of it is carried out or none. Before the changed list is saved, the files as they
//! were are copied aside. The other devices get the changes with the next sync, as
//! with changes made in the window.

use serde::Deserialize;

use crate::model::{Host, Vault, WebLogin};

/// Which entry a step means.
#[derive(Clone, Debug, Deserialize)]
pub struct Sel {
    pub name: String,
    pub adresse: String,
    /// The SSH user, where name and address are not enough to tell two entries apart.
    #[serde(default)]
    pub benutzer: Option<String>,
}

/// A page of a new host.
#[derive(Clone, Debug, Deserialize)]
pub struct Seite {
    pub name: String,
    pub adresse: String,
}

/// A host to add.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Neu {
    pub name: String,
    pub adresse: String,
    pub zweite_adresse: String,
    pub gruppe: String,
    pub tags: String,
    /// `kit::KINDS`: "", linux, windows, mac, vm, nas, router, cloud.
    pub art: String,
    pub ssh: bool,
    pub benutzer: String,
    pub rdp: bool,
    pub webseiten: Vec<Seite>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// The entry goes.
    Loeschen(Sel),
    /// The VNC settings of one entry go to another (before the first is deleted).
    VncUebernehmen { von: Sel, nach: Sel },
    /// Only what is named is changed.
    Aendern {
        host: Sel,
        #[serde(default)]
        adresse: Option<String>,
        #[serde(default)]
        benutzer: Option<String>,
        #[serde(default)]
        schluessel: Option<String>,
        #[serde(default)]
        tags: Option<String>,
        #[serde(default)]
        gruppe: Option<String>,
        /// The address for when the first doesn't answer (e.g. Tailscale, away from home).
        #[serde(default)]
        zweite_adresse: Option<String>,
        /// Pages added to the host's web pages; one already there (same origin) stays as it is.
        #[serde(default)]
        webseiten_dazu: Vec<Seite>,
        /// RustDesk on or off; the ID (empty: the address, for direct access).
        #[serde(default)]
        rustdesk: Option<bool>,
        #[serde(default)]
        rustdesk_id: Option<String>,
        #[serde(default)]
        rdp: Option<bool>,
    },
    /// A web page (with its stored sign-in) moves from one host to a new one.
    WebseiteVerschieben { von: Sel, adresse: String, nach_neu: Neu },
    Anlegen(Neu),
}

#[derive(Clone, Debug, Deserialize)]
pub struct Plan {
    #[serde(default)]
    pub titel: String,
    pub schritte: Vec<Step>,
}

fn pick(v: &Vault, s: &Sel) -> Result<usize, String> {
    let hits: Vec<usize> = v
        .hosts
        .iter()
        .enumerate()
        .filter(|(_, h)| h.display_name() == s.name.trim() && h.address.trim() == s.adresse.trim())
        .filter(|(_, h)| s.benutzer.as_ref().is_none_or(|u| h.username.trim() == u.trim()))
        .map(|(i, _)| i)
        .collect();
    let who = match &s.benutzer {
        Some(u) => tf!("„{}“ ({}, Benutzer {u})", "“{}” ({}, user {u})", s.name, s.adresse),
        None => format!("„{}“ ({})", s.name, s.adresse),
    };
    match hits.len() {
        1 => Ok(hits[0]),
        0 => Err(tf!("{who}: kein solcher Eintrag", "{who}: no such entry")),
        n => Err(tf!("{who}: {n} Einträge passen – den SSH-Benutzer dazu nennen", "{who}: {n} entries match – also specify the SSH user")),
    }
}

fn new_host(v: &mut Vault, n: &Neu) -> Result<Host, String> {
    if n.name.trim().is_empty() {
        return Err(t!("Ein neuer Host braucht einen Namen", "A new host needs a name").into());
    }
    if v.hosts.iter().any(|h| h.display_name() == n.name.trim() && h.address.trim() == n.adresse.trim()) {
        return Err(tf!("„{}“ ({}) gibt es schon", "“{}” ({}) already exists", n.name, n.adresse));
    }
    let id = v.new_id();
    Ok(Host {
        id,
        label: n.name.trim().to_string(),
        address: n.adresse.trim().to_string(),
        address2: n.zweite_adresse.trim().to_string(),
        group: n.gruppe.trim().to_string(),
        tags: n.tags.trim().to_string(),
        kind: n.art.trim().to_string(),
        port: 22,
        color: id as usize % crate::theme::HOST_COLORS().len().max(1),
        ssh: n.ssh,
        username: n.benutzer.trim().to_string(),
        rdp: n.rdp,
        rdp_share: n.rdp.then_some(v.safety.rdp_share_new),
        web: n.webseiten.iter().map(|s| WebLogin { label: s.name.trim().to_string(), url: s.adresse.trim().to_string(), ..Default::default() }).collect(),
        ..Default::default()
    })
}

/// Carries the plan out on `v`. Ok: what was done, line by line. Err: what doesn't fit
/// (then `v` must be thrown away – the caller works on a copy).
pub fn apply(v: &mut Vault, plan: &Plan) -> Result<Vec<String>, Vec<String>> {
    let (mut done, mut wrong) = (Vec::new(), Vec::new());
    for step in &plan.schritte {
        let result: Result<String, String> = (|| match step {
            Step::Loeschen(s) => {
                let i = pick(v, s)?;
                let id = v.hosts[i].id;
                if let Some(f) = v.forwards.iter().find(|f| f.host_id == id) {
                    return Err(tf!("„{}“ ({}) wird noch von der Portweiterleitung „{}“ gebraucht", "“{}” ({}) is still used by the port forwarding “{}”", s.name, s.adresse, f.label));
                }
                if let Some(w) = v.workspaces.iter().find(|w| w.left.host_id == id || w.right.host_id == id) {
                    return Err(tf!("„{}“ ({}) wird noch vom Arbeitsbereich „{}“ gebraucht", "“{}” ({}) is still used by the workspace “{}”", s.name, s.adresse, w.name));
                }
                v.hosts.remove(i);
                Ok(match &s.benutzer {
                    Some(u) => tf!("gelöscht: „{}“ ({}, Benutzer {u})", "deleted: “{}” ({}, user {u})", s.name, s.adresse),
                    None => tf!("gelöscht: „{}“ ({})", "deleted: “{}” ({})", s.name, s.adresse),
                })
            }
            Step::VncUebernehmen { von, nach } => {
                let (a, b) = (pick(v, von)?, pick(v, nach)?);
                if a == b {
                    return Err(tf!("„{}“: VNC von sich selbst übernehmen geht nicht", "“{}”: copying VNC from itself is not possible", von.name));
                }
                if !v.hosts[a].vnc {
                    return Err(tf!("„{}“ ({}) hat kein VNC eingerichtet", "“{}” ({}) has no VNC set up", von.name, von.adresse));
                }
                let from = v.hosts[a].clone();
                let to = &mut v.hosts[b];
                to.vnc = true;
                to.vnc_port = from.vnc_port;
                to.vnc_user = from.vnc_user;
                to.vnc_password = from.vnc_password;
                to.vnc_view_only = from.vnc_view_only;
                to.vnc_scaling = from.vnc_scaling;
                Ok(tf!("VNC von „{}“ ({}) nach „{}“ ({}) übernommen", "VNC copied from “{}” ({}) to “{}” ({})", von.name, von.adresse, nach.name, nach.adresse))
            }
            Step::Aendern { host, adresse, benutzer, schluessel, tags, gruppe, zweite_adresse, webseiten_dazu, rustdesk, rustdesk_id, rdp } => {
                let i = pick(v, host)?;
                let share = v.safety.rdp_share_new;
                let h = &mut v.hosts[i];
                if *rdp == Some(true) && !h.rdp && h.rdp_share.is_none() {
                    h.rdp_share = Some(share);
                }
                let mut what = Vec::new();
                let mut set = |field: &mut String, new: &Option<String>, label: &str| {
                    if let Some(n) = new {
                        if field.trim() != n.trim() {
                            what.push(format!("{label}: {} → {}", if field.trim().is_empty() { "–" } else { field.trim() }, if n.trim().is_empty() { "–" } else { n.trim() }));
                            *field = n.trim().to_string();
                        }
                    }
                };
                set(&mut h.address, adresse, t!("Adresse", "Address"));
                set(&mut h.username, benutzer, t!("Benutzer", "User"));
                set(&mut h.identity_file, schluessel, t!("Schlüssel", "Key"));
                set(&mut h.tags, tags, "Tags");
                set(&mut h.group, gruppe, t!("Gruppe", "Group"));
                set(&mut h.address2, zweite_adresse, t!("Zweite Adresse", "Second address"));
                set(&mut h.rustdesk_id, rustdesk_id, "RustDesk-ID");
                for (field, new, label) in [(&mut h.rustdesk, rustdesk, "RustDesk"), (&mut h.rdp, rdp, t!("Remotedesktop", "Remote Desktop"))] {
                    if let Some(n) = new {
                        if *field != *n {
                            what.push(format!("{label}: {}", if *n { "an" } else { t!("aus", "off") }));
                            *field = *n;
                        }
                    }
                }
                for page in webseiten_dazu {
                    let page = WebLogin { label: page.name.trim().to_string(), url: page.adresse.trim().to_string(), ..Default::default() };
                    if h.web.iter().any(|w| w.origin() == page.origin()) {
                        continue;
                    }
                    what.push(tf!("Webseite dazu: {}", "Related web page: {}", page.origin()));
                    h.web.push(page);
                }
                if what.is_empty() {
                    return Ok(tf!("unverändert: „{}“ ({}) – steht schon so da", "unchanged: “{}” ({}) – already set that way", host.name, host.adresse));
                }
                Ok(tf!("geändert: „{}“ ({}) – {}", "changed: “{}” ({}) – {}", host.name, host.adresse, what.join("; ")))
            }
            Step::WebseiteVerschieben { von, adresse, nach_neu } => {
                let i = pick(v, von)?;
                let want = adresse.trim().trim_end_matches('/').to_lowercase();
                let pages: Vec<usize> = v.hosts[i].web.iter().enumerate().filter(|(_, w)| w.origin() == want).map(|(n, _)| n).collect();
                if pages.len() != 1 {
                    return Err(tf!("„{}“ ({}): {} Webseiten unter {adresse}, genau eine erwartet", "“{}” ({}): {} web pages at {adresse}, exactly one expected", von.name, von.adresse, pages.len()));
                }
                let id = v.hosts[i].id;
                if v.workspaces.iter().any(|w| [&w.left, &w.right].iter().any(|p| p.host_id == id && p.kind == "web")) {
                    return Err(tf!("„{}“ ({}): ein Arbeitsbereich zeigt eine Webseite dieses Hosts – bitte in der App verschieben", "“{}” ({}): a workspace shows a web page of this host – please move it in the app", von.name, von.adresse));
                }
                let mut host = new_host(v, nach_neu)?;
                let page = v.hosts[i].web.remove(pages[0]);
                host.web.insert(0, page);
                let line = tf!("Webseite {adresse} von „{}“ ({}) zum neuen Host „{}“ ({}) verschoben", "Web page {adresse} moved from “{}” ({}) to the new host “{}” ({})", von.name, von.adresse, host.label, host.address);
                v.hosts.push(host);
                Ok(line)
            }
            Step::Anlegen(n) => {
                let host = new_host(v, n)?;
                let mut kinds = Vec::new();
                if host.ssh {
                    kinds.push("SSH".to_string());
                }
                if host.rdp {
                    kinds.push(t!("Remotedesktop", "Remote Desktop").to_string());
                }
                kinds.extend(host.web.iter().map(|w| format!("Web {}", w.origin())));
                let line = tf!("angelegt: „{}“ ({}){}", "created: “{}” ({}){}", host.label, host.address, if kinds.is_empty() { String::new() } else { format!(" – {}", kinds.join(", ")) });
                v.hosts.push(host);
                Ok(line)
            }
        })();
        match result {
            Ok(l) => done.push(l),
            Err(e) => wrong.push(e),
        }
    }
    if wrong.is_empty() { Ok(done) } else { Err(wrong) }
}

/// Copies the files the plan changes aside, as they are, into a folder of their own
/// in the data folder; returns that folder.
fn backup() -> Result<std::path::PathBuf, String> {
    let dir = crate::model::data_dir().ok_or(t!("Kein Datenordner", "No data folder"))?;
    let target = dir.join(format!("sicherung-vor-hostplan-{}", crate::model::now()));
    std::fs::create_dir_all(&target).map_err(|e| tf!("Sicherungsordner ließ sich nicht anlegen: {e}", "Backup folder could not be created: {e}"))?;
    let mut copied = 0;
    for f in ["vault.json", "sync_base.json"] {
        let from = dir.join(f);
        if from.exists() {
            std::fs::copy(&from, target.join(f)).map_err(|e| tf!("{f} ließ sich nicht sichern: {e}", "{f} could not be backed up: {e}"))?;
            copied += 1;
        }
    }
    if copied == 0 {
        return Err(t!("Nichts zu sichern gefunden (vault.json fehlt)", "Nothing to back up found (vault.json is missing)").into());
    }
    Ok(target)
}

/// The command line's side: reads the plan, shows what it does and – with `write` –
/// saves the result after a backup. Returns the exit code.
pub fn run(file: &str, mut vault: Vault, write: bool, demo: bool) -> i32 {
    let plan: Plan = match std::fs::read_to_string(file).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())) {
        Ok(p) => p,
        Err(e) => {
            println!("Der Plan {file} ließ sich nicht lesen: {e}");
            return 2;
        }
    };
    if !plan.titel.trim().is_empty() {
        println!("Plan: {}", plan.titel.trim());
    }
    let before = vault.hosts.len();
    match apply(&mut vault, &plan) {
        Err(wrong) => {
            println!("Der Plan passt nicht zur Hostliste – es wurde NICHTS geändert:");
            for w in wrong {
                println!("  ✗ {w}");
            }
            1
        }
        Ok(done) => {
            for d in &done {
                println!("  • {d}");
            }
            println!("{} Schritte; Hosts vorher {before}, nachher {}.", done.len(), vault.hosts.len());
            let twice = crate::model::duplicates_text(&vault.hosts, &|a| if demo { a.trim().to_string() } else { crate::reach::real_address(a) });
            if twice.is_empty() {
                println!("Danach ist kein Rechner mehr mehrfach eingetragen.");
            } else {
                print!("{twice}");
            }
            if !write || demo {
                println!("\nDas war nur die Probe – geändert wurde nichts. Mit --anwenden wird der Plan ausgeführt (vorher die App schließen).");
                return 0;
            }
            match backup() {
                Err(e) => {
                    println!("\nNICHTS geändert: {e}");
                    2
                }
                Ok(dir) => {
                    vault.save();
                    println!("\nGespeichert. Sicherung des Stands davor: {}", dir.display());
                    println!("Die anderen Geräte bekommen die Änderungen beim nächsten Abgleich (App öffnen).");
                    0
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Forward, Pane, Workspace};

    fn host(id: u64, label: &str, address: &str, user: &str) -> Host {
        Host { id, label: label.into(), address: address.into(), username: user.into(), ssh: true, ..Default::default() }
    }

    fn vault() -> Vault {
        let mut v = Vault::default();
        let mut desk = host(1, "Büro", "192.0.2.40", "");
        desk.ssh = false;
        desk.vnc = true;
        desk.vnc_port = 5901;
        desk.vnc_password = "vnc-geheim".into();
        let mut vm = host(6, "vm", "vm", "user");
        vm.web = vec![WebLogin { label: "Router".into(), url: "http://192.0.2.1/".into(), username: "admin".into(), password: "web-geheim".into(), fill: true, ..Default::default() }];
        v.hosts = vec![desk, host(2, "büro", "buero", "user"), host(3, "pve", "pve", "root"), host(4, "pve", "pve", "gast"), host(5, "alt", "alt", "root"), vm];
        v
    }

    fn plan(json: &str) -> Plan {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn a_plan_tidies_the_list() {
        let mut v = vault();
        let p = plan(
            r#"{"titel":"Aufräumen","schritte":[
              {"vnc_uebernehmen":{"von":{"name":"Büro","adresse":"192.0.2.40"},"nach":{"name":"büro","adresse":"buero"}}},
              {"loeschen":{"name":"Büro","adresse":"192.0.2.40"}},
              {"loeschen":{"name":"pve","adresse":"pve","benutzer":"gast"}},
              {"loeschen":{"name":"alt","adresse":"alt"}},
              {"aendern":{"host":{"name":"büro","adresse":"buero"},"adresse":"192.0.2.41","benutzer":"admin","schluessel":"~/.ssh/id_ed25519_x","tags":"192.0.2.41"}},
              {"webseite_verschieben":{"von":{"name":"vm","adresse":"vm"},"adresse":"http://192.0.2.1","nach_neu":{"name":"Router","adresse":"192.0.2.1","gruppe":"Netz","art":"router"}}},
              {"anlegen":{"name":"Haus","adresse":"192.0.2.88","zweite_adresse":"100.64.0.8","gruppe":"Smart Home","webseiten":[{"name":"Haus","adresse":"http://192.0.2.88:8123"}]}},
              {"anlegen":{"name":"Laptop","adresse":"100.64.0.9","art":"windows","rdp":true}}
            ]}"#,
        );
        let done = apply(&mut v, &p).unwrap();
        assert_eq!(done.len(), 8, "{done:#?}");
        let names: Vec<&str> = v.hosts.iter().map(|h| h.display_name()).collect();
        assert_eq!(names, ["büro", "pve", "vm", "Router", "Haus", "Laptop"]);
        // The entry kept has the other one's VNC, with its password, and the new values.
        let b = &v.hosts[0];
        assert!(b.vnc && b.vnc_port == 5901 && b.vnc_password == "vnc-geheim");
        assert_eq!((b.address.as_str(), b.username.as_str(), b.identity_file.as_str(), b.tags.as_str()), ("192.0.2.41", "admin", "~/.ssh/id_ed25519_x", "192.0.2.41"));
        // Of the two "pve" the one named by its user went.
        assert_eq!(v.hosts[1].username, "root");
        // The page moved with its sign-in; the old host has none left.
        assert!(v.hosts[2].web.is_empty());
        let r = &v.hosts[3];
        assert_eq!((r.web.len(), r.web[0].password.as_str(), r.ssh, r.kind.as_str()), (1, "web-geheim", false, "router"));
        // New hosts: no SSH unless asked for, ids of their own.
        let (h, l) = (&v.hosts[4], &v.hosts[5]);
        assert!(!h.ssh && h.address2 == "100.64.0.8" && h.web[0].origin() == "http://192.0.2.88:8123");
        assert!(l.rdp && !l.ssh && l.id != h.id && l.id != r.id && l.id > 6);
        // Nothing secret in what is printed.
        assert!(!done.join("\n").contains("geheim"));
    }

    #[test]
    fn a_plan_that_does_not_fit_changes_nothing_and_says_why() {
        let mut v = vault();
        v.forwards.push(Forward { id: 9, label: "Datenbank".into(), host_id: 5, ..Default::default() });
        v.workspaces.push(Workspace { id: 10, name: "Paar".into(), left: Pane { host_id: 2, kind: "ssh".into(), ..Default::default() }, right: Pane { host_id: 3, kind: "ssh".into(), ..Default::default() } });
        let p = plan(
            r#"{"schritte":[
              {"loeschen":{"name":"pve","adresse":"pve"}},
              {"loeschen":{"name":"gibt es nicht","adresse":"x"}},
              {"loeschen":{"name":"alt","adresse":"alt"}},
              {"loeschen":{"name":"büro","adresse":"buero"}},
              {"vnc_uebernehmen":{"von":{"name":"alt","adresse":"alt"},"nach":{"name":"büro","adresse":"buero"}}},
              {"webseite_verschieben":{"von":{"name":"vm","adresse":"vm"},"adresse":"http://192.0.2.9","nach_neu":{"name":"R","adresse":"192.0.2.9"}}},
              {"anlegen":{"name":"vm","adresse":"vm"}}
            ]}"#,
        );
        let wrong = apply(&mut v.clone(), &p).unwrap_err();
        assert_eq!(wrong.len(), 7, "{wrong:#?}");
        assert!(wrong[0].contains("2 Einträge passen"));
        assert!(wrong[1].contains("kein solcher Eintrag"));
        assert!(wrong[2].contains("Portweiterleitung „Datenbank“"));
        assert!(wrong[3].contains("Arbeitsbereich „Paar“"));
        assert!(wrong[4].contains("kein VNC"));
        assert!(wrong[5].contains("0 Webseiten"));
        assert!(wrong[6].contains("gibt es schon"));
    }

    #[test]
    fn a_step_that_is_done_already_says_so() {
        let mut v = vault();
        let p = plan(r#"{"schritte":[{"aendern":{"host":{"name":"alt","adresse":"alt"},"benutzer":"root"}}]}"#);
        assert!(apply(&mut v, &p).unwrap()[0].starts_with("unverändert"));
    }

    #[test]
    fn a_change_adds_a_second_address_pages_and_rustdesk() {
        let mut v = vault();
        let p = plan(
            r#"{"schritte":[
              {"aendern":{"host":{"name":"vm","adresse":"vm"},"zweite_adresse":"100.64.0.6","rustdesk":true,
                "webseiten_dazu":[{"name":"Router","adresse":"http://192.0.2.1"},{"name":"Proxmox","adresse":"https://192.0.2.6:8006"}]}}
            ]}"#,
        );
        let done = apply(&mut v, &p).unwrap();
        let h = &v.hosts[5];
        assert_eq!(h.address2, "100.64.0.6");
        assert!(h.rustdesk && h.rustdesk_id.is_empty());
        // The page that was there keeps its sign-in; only the new one is added.
        assert_eq!(h.web.len(), 2);
        assert_eq!(h.web[0].password, "web-geheim");
        assert_eq!(h.web[1].origin(), "https://192.0.2.6:8006");
        assert!(done[0].contains("Zweite Adresse") && done[0].contains("RustDesk: an") && !done[0].contains("192.0.2.1"), "{done:?}");
        // A second run finds everything in place.
        assert!(apply(&mut v, &p).unwrap()[0].starts_with("unverändert"));
    }
}
