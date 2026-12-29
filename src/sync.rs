//! Shared storage point ("Gemeinsamer Speicherort"): every SSH Commander that is
//! registered with the same storage and password keeps hosts, groups, snippets, rules,
//! history, SSH keys, ssh config and known servers in step, automatically.
//!
//! The storage is either the SSH Commander sync server (a Docker container on the
//! Docker host, port 8797, reached in the home network or over the host's own
//! Tailscale; see app/server) or a shared folder kept in step by Syncthing.
//! No cloud drive (OneDrive): the person doesn't want one. Everything is encrypted on the device; the server only
//! keeps the encrypted file. Offline the app works from its own copy and shares the
//! changes as soon as the storage can be reached again.
//!
//! The folder holds one encrypted file, SSH-Commander-Sync.sshc, in the backup format
//! (EXPORT-FORMAT.md) plus a `sync` section with a revision and the registered devices.
//! Each device remembers the last state it synced ("base") and merges three ways:
//! what changed only here wins, what changed only there wins, a change on both sides
//! takes the shared version, and deletions travel too.

use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::app::App;
use crate::crypto::{self, Contents, Device, KeyCache, KeyFile, SyncInfo};
use crate::exchange::{merge_config, read_ssh_file};
use crate::http;
use crate::model::{self, Forward, HistoryEntry, Host, Snippet, Vault, WebLogin, Workspace};
use crate::kit::State;
use crate::theme;
use crate::widgets::*;

pub const FILE_NAME: &str = "SSH-Commander-Sync.sshc";
const KEYRING_SERVICE: &str = "SSH Commander";
const KEYRING_USER: &str = "sync";
const KEYRING_TOKEN: &str = "sync-token";

// ── What is synced ──────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Snapshot {
    pub hosts: Vec<Host>,
    pub snippets: Vec<Snippet>,
    pub forwards: Vec<Forward>,
    pub history: Vec<HistoryEntry>,
    /// When the history was last cleared, on any device (schema 5).
    #[serde(skip_serializing_if = "model::is_zero_u64")]
    pub history_cleared: u64,
    /// Saved pairs of connections (schema 6).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub workspaces: Vec<Workspace>,
    /// The built-in RustDesk client's server (schema 4): one setting for all devices.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub rustdesk_server: std::collections::BTreeMap<String, String>,
    /// Marks on SSH keys (schema 8): retired, or belonging to one device.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub key_marks: Vec<crate::keymarks::KeyMark>,
}

impl Snapshot {
    pub fn of(v: &Vault) -> Snapshot {
        Snapshot {
            hosts: v.hosts.clone(),
            snippets: v.snippets.clone(),
            forwards: v.forwards.clone(),
            history: v.history.clone(),
            history_cleared: v.history_cleared,
            workspaces: v.workspaces.clone(),
            rustdesk_server: v.rustdesk_server.clone(),
            key_marks: v.key_marks.clone(),
        }
    }

    fn apply_to(&self, v: &mut Vault) {
        v.rustdesk_server = self.rustdesk_server.clone();
        v.key_marks = self.key_marks.clone();
        v.hosts = self.hosts.clone();
        v.snippets = self.snippets.clone();
        v.forwards = self.forwards.clone();
        v.history = self.history.clone();
        v.history_cleared = self.history_cleared;
        v.workspaces = self.workspaces.clone();
        let max = self.hosts.iter().map(|h| h.id)
            .chain(self.workspaces.iter().map(|w| w.id))
            .chain(self.snippets.iter().map(|s| s.id))
            .chain(self.forwards.iter().map(|f| f.id))
            .max()
            .unwrap_or(0);
        v.next_id = v.next_id.max(max);
    }
}

trait Item: Clone + PartialEq + Serialize + for<'de> Deserialize<'de> {
    /// What kind of entry it is, as a conflict names it (`Conflict::what`).
    const WHAT: &'static str;
    fn id(&self) -> u64;
    fn set_id(&mut self, id: u64);
    /// Identifies "the same thing" across devices before they first synced.
    fn natural_key(&self) -> String;
    /// How the person knows it.
    fn title(&self) -> String;
}

impl Item for Host {
    const WHAT: &'static str = "host";
    fn id(&self) -> u64 { self.id }
    fn set_id(&mut self, id: u64) { self.id = id }
    fn natural_key(&self) -> String {
        format!("{}|{}|{}", self.address.to_lowercase(), self.username, self.port)
    }
    fn title(&self) -> String {
        if self.label.trim().is_empty() { self.address.clone() } else { self.label.clone() }
    }
}

impl Item for Snippet {
    const WHAT: &'static str = "snippet";
    fn id(&self) -> u64 { self.id }
    fn set_id(&mut self, id: u64) { self.id = id }
    fn natural_key(&self) -> String {
        format!("{}|{}", self.name, self.command)
    }
    fn title(&self) -> String { self.name.clone() }
}

impl Item for Workspace {
    const WHAT: &'static str = "workspace";
    fn id(&self) -> u64 { self.id }
    fn set_id(&mut self, id: u64) { self.id = id }
    fn natural_key(&self) -> String {
        format!("{}|{}:{}|{}:{}", self.name, self.left.host_id, self.left.kind, self.right.host_id, self.right.kind)
    }
    fn title(&self) -> String { self.name.clone() }
}

impl Item for Forward {
    const WHAT: &'static str = "forward";
    fn id(&self) -> u64 { self.id }
    fn set_id(&mut self, id: u64) { self.id = id }
    fn natural_key(&self) -> String {
        format!("{}|{}", self.label, self.bind_port)
    }
    fn title(&self) -> String { self.label.clone() }
}

/// One field of one entry that two devices changed differently since they last
/// synced. The shared version stands; this is the note of what stood here.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Conflict {
    pub time: u64,
    /// "host", "snippet", "forward" or "workspace".
    pub what: String,
    pub title: String,
    /// The field as the file names it ("group", "address2").
    pub field: String,
    /// What stands now and what stood here. Empty for passwords, notes, commands and
    /// anything longer than a line: those are named, never copied.
    pub kept: String,
    pub dropped: String,
}

impl Conflict {
    /// "Host „pve“: Gruppe".
    pub fn headline(&self) -> String {
        let what = match self.what.as_str() {
            "host" => "Host",
            "snippet" => "Snippet",
            "forward" => t!("Portweiterleitung", "Port forwarding"),
            "workspace" => t!("Arbeitsbereich", "Workspace"),
            other => other,
        };
        format!("{what} „{}“: {}", self.title, field_name(&self.field))
    }

    /// "übernommen „Server“, hier stand „Labor“" – or only that it differed.
    pub fn detail(&self) -> String {
        if self.kept.is_empty() && self.dropped.is_empty() {
            t!("auf zwei Geräten unterschiedlich geändert; es gilt der Stand vom gemeinsamen Speicherort", "changed differently on two devices; the version from the shared storage location applies").into()
        } else {
            tf!("übernommen {}, hier stand {}", "kept {}, here it was {}", quoted(&self.kept), quoted(&self.dropped))
        }
    }
}

fn quoted(s: &str) -> String {
    if s.is_empty() { "nichts".into() } else { format!("„{s}“") }
}

/// A field's name as the editor shows it.
pub fn field_name(key: &str) -> &str {
    match key {
        "label" => "Name",
        "name" => "Name",
        "address" => t!("Adresse", "Address"),
        "address2" => t!("Zweite Adresse", "Second address"),
        "port" => "Port",
        "username" => t!("Benutzer", "User"),
        "identity_file" => t!("SSH-Schlüssel", "SSH key"),
        "group" => t!("Gruppe", "Group"),
        "tags" => "Tags",
        "color" => t!("Farbe", "Color"),
        "startup_command" => t!("Startbefehl", "Startup command"),
        "agent_forwarding" => t!("Agent-Weiterleitung", "Agent forwarding"),
        "jump_host" => t!("Sprung-Host", "Jump host"),
        "ssh" => "SSH",
        "powershell" => "PowerShell",
        "rdp" => t!("Remotedesktop", "Remote Desktop"),
        "rdp_port" => "RDP-Port",
        "windows_user" => t!("Windows-Benutzer", "Windows user"),
        "rustdesk" => "RustDesk",
        "rustdesk_id" => "RustDesk-ID",
        "password" => t!("Kennwort", "Password"),
        "windows_password" => t!("Windows-Kennwort", "Windows password"),
        "rustdesk_password" => t!("RustDesk-Kennwort", "RustDesk password"),
        "teamviewer" => "TeamViewer",
        "teamviewer_id" => "TeamViewer-ID",
        "teamviewer_password" => t!("TeamViewer-Kennwort", "TeamViewer password"),
        "teamviewer_link" => t!("TeamViewer-Sitzungslink", "TeamViewer session link"),
        "sleep_command" => t!("Befehl zum Schlafenlegen", "Sleep command"),
        "vault_item" => t!("Vaultwarden-Eintrag", "Vaultwarden entry"),
        "vnc" => "VNC",
        "vnc_port" => "VNC-Port",
        "vnc_user" => t!("VNC-Benutzer", "VNC user"),
        "vnc_password" => t!("VNC-Kennwort", "VNC password"),
        "vnc_view_only" => t!("VNC nur ansehen", "VNC view only"),
        "vnc_scaling" => t!("VNC-Skalierung", "VNC scaling"),
        "web" => t!("Webseiten", "Web pages"),
        "notes" => t!("Notizen", "Notes"),
        "favorite" => t!("Favorit", "Favorite"),
        "kind" => t!("Art", "Type"),
        "mac" => t!("MAC-Adresse", "MAC address"),
        "smb" => t!("Dateifreigabe", "File share"),
        "smb_share" => t!("Freigabe", "Share"),
        "command" => t!("Befehl", "Command"),
        "host_id" => "Host",
        "bind_port" => t!("Lokaler Port", "Local port"),
        "dest_host" => t!("Zielrechner", "Destination computer"),
        "dest_port" => t!("Zielport", "Destination port"),
        "left" => t!("linke Seite", "left side"),
        "right" => t!("rechte Seite", "right side"),
        other => other,
    }
}

/// A value as a conflict may show it: one short line, and nothing that is a secret
/// or could carry one.
fn shown(key: &str, v: Option<&serde_json::Value>) -> Option<String> {
    if key.contains("password") || matches!(key, "teamviewer_link" | "notes" | "command" | "startup_command" | "sleep_command") {
        return None;
    }
    let text = match v {
        None | Some(serde_json::Value::Null) => String::new(),
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Bool(b)) => if *b { "an".into() } else { t!("aus", "off").into() },
        Some(serde_json::Value::Number(n)) => n.to_string(),
        Some(_) => return None,
    };
    (text.chars().count() <= 60 && !text.contains('\n')).then_some(text)
}

/// The same entry changed on both sides: field by field. What only one side
/// changed is taken from there. A field both changed differently keeps the shared
/// version and is noted – except the two "last used" marks, where the later counts.
fn merge_fields<T: Item>(base: &T, local: &T, remote: &T, conflicts: &mut Vec<Conflict>) -> T {
    use serde_json::Value;
    let (Ok(Value::Object(b)), Ok(Value::Object(l)), Ok(Value::Object(mut out))) =
        (serde_json::to_value(base), serde_json::to_value(local), serde_json::to_value(remote))
    else {
        return remote.clone();
    };
    let keys: std::collections::BTreeSet<String> = b.keys().chain(l.keys()).chain(out.keys()).cloned().collect();
    for k in keys {
        let (bf, lf, rf) = (b.get(&k), l.get(&k), out.get(&k).cloned());
        if lf == bf || lf == rf.as_ref() {
            continue;
        }
        if rf.as_ref() == bf {
            match lf {
                Some(v) => out.insert(k, v.clone()),
                None => out.remove(&k),
            };
            continue;
        }
        if matches!(k.as_str(), "last_connected" | "last_ok") {
            let later = lf.and_then(Value::as_u64).unwrap_or(0).max(rf.as_ref().and_then(Value::as_u64).unwrap_or(0));
            out.insert(k, Value::from(later));
            continue;
        }
        let (kept, dropped) = match (shown(&k, rf.as_ref()), shown(&k, lf)) {
            (Some(a), Some(b)) => (a, b),
            _ => (String::new(), String::new()),
        };
        conflicts.push(Conflict { time: model::now(), what: T::WHAT.into(), title: remote.title(), field: k, kept, dropped });
    }
    serde_json::from_value(Value::Object(out)).unwrap_or_else(|_| remote.clone())
}

/// Three-way merge of one list. Remote order first, then what is new here.
fn merge_list<T: Item>(base: Option<&[T]>, local: &[T], remote: &[T], fresh_id: &mut dyn FnMut() -> u64, conflicts: &mut Vec<Conflict>) -> Vec<T> {
    // Before the first sync there is no common past: the same entry on both sides
    // (by its natural key) counts once, the shared copy wins.
    let local: Vec<T> = match base {
        Some(_) => local.to_vec(),
        None => {
            let remote_keys: HashSet<String> = remote.iter().map(|r| r.natural_key()).collect();
            local.iter().filter(|l| !remote_keys.contains(&l.natural_key())).cloned().collect()
        }
    };
    let b: HashMap<u64, &T> = base.unwrap_or(&[]).iter().map(|x| (x.id(), x)).collect();
    let l: HashMap<u64, &T> = local.iter().map(|x| (x.id(), x)).collect();
    let r_ids: HashSet<u64> = remote.iter().map(|x| x.id()).collect();
    let mut out = Vec::new();
    let mut renumber = Vec::new();
    for r in remote {
        match (b.get(&r.id()), l.get(&r.id())) {
            // Kept on both sides: whoever changed it wins; both changed → field by field.
            (Some(bi), Some(li)) => {
                if *li == *bi || *li == r {
                    out.push(r.clone())
                } else if r == *bi {
                    out.push((*li).clone())
                } else {
                    out.push(merge_fields(*bi, *li, r, conflicts))
                }
            }
            // Deleted here: gone, unless it was changed there meanwhile.
            (Some(bi), None) => {
                if r != *bi { out.push(r.clone()) }
            }
            // New on both sides with the same id: keep both.
            (None, Some(li)) => {
                out.push(r.clone());
                if *li != r { renumber.push((*li).clone()) }
            }
            (None, None) => out.push(r.clone()),
        }
    }
    for li in &local {
        if r_ids.contains(&li.id()) {
            continue;
        }
        match b.get(&li.id()) {
            // Deleted there: gone, unless it was changed here meanwhile.
            Some(bi) => {
                if li != *bi { out.push(li.clone()) }
            }
            None => out.push(li.clone()),
        }
    }
    for mut x in renumber {
        x.set_id(fresh_id());
        out.push(x);
    }
    out
}

/// Both histories in one, newest first. Entries from before `cleared` ("Verlauf
/// leeren" on any device) stay out, whichever side still carries them.
fn merge_history(local: &[HistoryEntry], remote: &[HistoryEntry], cleared: u64) -> Vec<HistoryEntry> {
    let mut seen = HashSet::new();
    let mut all: Vec<HistoryEntry> = remote
        .iter()
        .chain(local.iter())
        .filter(|e| e.time > cleared)
        .filter(|e| seen.insert((e.time, e.host_label.clone(), e.target.clone(), e.kind.clone())))
        .cloned()
        .collect();
    all.sort_by(|a, b| b.time.cmp(&a.time));
    all.truncate(200);
    all
}

/// Gives the hosts of `remote` the version-2 fields this device has for them.
pub fn keep_v2_fields(remote: &mut Snapshot, local: &Snapshot) {
    for h in &mut remote.hosts {
        if h.has_v2_fields() {
            continue;
        }
        if let Some(mine) = local.hosts.iter().find(|l| l.id == h.id) {
            h.take_v2_fields(mine);
        }
    }
}

/// The same for the fields of schema 3 (Wake-on-LAN, file shares).
pub fn keep_v3_fields(remote: &mut Snapshot, local: &Snapshot) {
    for h in &mut remote.hosts {
        if h.has_v3_fields() {
            continue;
        }
        if let Some(mine) = local.hosts.iter().find(|l| l.id == h.id) {
            h.take_v3_fields(mine);
        }
    }
}

/// The same for the fields of schema 6 (second address, last successful session).
pub fn keep_v6_fields(remote: &mut Snapshot, local: &Snapshot) {
    for h in &mut remote.hosts {
        if h.has_v6_fields() {
            continue;
        }
        if let Some(mine) = local.hosts.iter().find(|l| l.id == h.id) {
            h.take_v6_fields(mine);
        }
    }
}

/// The same for the field of schema 7 (TeamViewer session link).
pub fn keep_v7_fields(remote: &mut Snapshot, local: &Snapshot) {
    for h in &mut remote.hosts {
        if h.has_v7_fields() {
            continue;
        }
        if let Some(mine) = local.hosts.iter().find(|l| l.id == h.id) {
            h.take_v7_fields(mine);
        }
    }
}

/// The same for the fields of schema 10 (sleep command, entry in the password vault).
pub fn keep_v10_fields(remote: &mut Snapshot, local: &Snapshot) {
    for h in &mut remote.hosts {
        if h.has_v10_fields() {
            continue;
        }
        if let Some(mine) = local.hosts.iter().find(|l| l.id == h.id) {
            h.take_v10_fields(mine);
        }
    }
}

/// The same for the fields of schema 11 (Remote Desktop's sharing, VNC's clipboard).
pub fn keep_v11_fields(remote: &mut Snapshot, local: &Snapshot) {
    for h in &mut remote.hosts {
        if h.has_v11_fields() {
            continue;
        }
        if let Some(mine) = local.hosts.iter().find(|l| l.id == h.id) {
            h.take_v11_fields(mine);
        }
    }
}

/// The same for the numbers of schema 9: an older app drops the number of each web
/// page and the number a workspace names its page by. Both are taken from this
/// device's copy – a page is the one here with the same address and label; of the
/// rest, the only one left with that address, then the only one left with that label
/// (the older app renamed it or gave it another address). A side of a workspace gets
/// its number back if the older app left that side as it is here.
pub fn keep_v9_fields(remote: &mut Snapshot, local: &Snapshot) {
    for h in &mut remote.hosts {
        let Some(mine) = local.hosts.iter().find(|l| l.id == h.id) else { continue };
        type Fits = fn(&WebLogin, &WebLogin) -> bool;
        let mut free: Vec<&WebLogin> = mine.web.iter().filter(|m| m.id != 0 && !h.web.iter().any(|w| w.id == m.id)).collect();
        // The same address and label: that page – of several alike, in their order.
        for i in 0..h.web.len() {
            if h.web[i].id != 0 {
                continue;
            }
            if let Some(k) = free.iter().position(|m| m.url == h.web[i].url && m.label == h.web[i].label) {
                h.web[i].id = free.remove(k).id;
            }
        }
        // Renamed or moved to another address by the older app: only if there is no doubt.
        let loose: [Fits; 2] = [|a, b| a.url == b.url, |a, b| a.label == b.label];
        for fits in loose {
            for i in 0..h.web.len() {
                if h.web[i].id != 0 {
                    continue;
                }
                let here = h.web.iter().filter(|w| w.id == 0 && fits(w, &h.web[i])).count();
                let there: Vec<usize> = free.iter().enumerate().filter(|(_, m)| fits(&h.web[i], m)).map(|(k, _)| k).collect();
                if here == 1 && there.len() == 1 {
                    h.web[i].id = free.remove(there[0]).id;
                }
            }
        }
    }
    for ws in &mut remote.workspaces {
        let Some(mine) = local.workspaces.iter().find(|l| l.id == ws.id) else { continue };
        for (pane, old) in [(&mut ws.left, &mine.left), (&mut ws.right, &mine.right)] {
            if pane.web_id == 0 && old.web_id != 0 && pane.host_id == old.host_id && pane.kind == old.kind && pane.web_url == old.web_url && pane.web_label == old.web_label {
                pane.web_id = old.web_id;
            }
        }
    }
}

/// A merge and what it did besides: which hosts of this device now go by another
/// id, and which fields two devices changed differently.
#[derive(Clone, Debug, Default)]
pub struct Merged {
    pub snapshot: Snapshot,
    /// This device's host id → the id the same host has from now on.
    pub moves: HashMap<u64, u64>,
    pub conflicts: Vec<Conflict>,
}

impl Snapshot {
    /// Gives hosts their new ids – their own and wherever something points at them
    /// (both sides of a workspace, a port forwarding). All at once: 10 → 20 and
    /// 20 → 30 in one go leaves no host standing where another one was.
    pub fn move_hosts(&mut self, moves: &HashMap<u64, u64>) {
        if moves.is_empty() {
            return;
        }
        let to = |id: &mut u64| {
            if let Some(n) = moves.get(id) {
                *id = *n;
            }
        };
        for h in &mut self.hosts {
            to(&mut h.id);
        }
        for f in &mut self.forwards {
            to(&mut f.host_id);
        }
        for w in &mut self.workspaces {
            to(&mut w.left.host_id);
            to(&mut w.right.host_id);
        }
    }
}

/// Which of this device's hosts carry another id once merged. Before the first sync
/// a host that the shared storage has too (same address, user and port) takes the
/// id it has there. A host that is new here and whose id means a different host
/// there gets a fresh one. Without this the host itself was sorted out correctly,
/// but workspaces and port forwardings of this device kept pointing at the old id.
fn host_moves(base: Option<&Snapshot>, local: &Snapshot, remote: &Snapshot, fresh_id: &mut dyn FnMut() -> u64) -> HashMap<u64, u64> {
    let known: HashSet<u64> = base.map(|b| b.hosts.iter().map(|h| h.id).collect()).unwrap_or_default();
    let there: HashMap<u64, &Host> = remote.hosts.iter().map(|h| (h.id, h)).collect();
    // The first of several with the same key, as `merge_list` lists them.
    let twins: HashMap<String, u64> = match base {
        Some(_) => HashMap::new(),
        None => remote.hosts.iter().rev().map(|h| (h.natural_key(), h.id)).collect(),
    };
    let mut moves = HashMap::new();
    for l in &local.hosts {
        if known.contains(&l.id) {
            continue;
        }
        if let Some(&id) = twins.get(&l.natural_key()) {
            if id != l.id {
                moves.insert(l.id, id);
            }
        } else if there.get(&l.id).is_some_and(|r| *r != l) {
            moves.insert(l.id, fresh_id());
        }
    }
    moves
}

pub fn merge(base: Option<&Snapshot>, local: &Snapshot, remote: &Snapshot) -> Snapshot {
    merge_all(base, local, remote).snapshot
}

pub fn merge_all(base: Option<&Snapshot>, local: &Snapshot, remote: &Snapshot) -> Merged {
    let mut counter = 0u64;
    let mut fresh = || {
        counter += 1;
        let mut v = Vault::default();
        v.new_id() + counter
    };
    // First this device's hosts get the ids they will have, and everything here that
    // points at them follows. Then the lists are merged as usual.
    let moves = host_moves(base, local, remote, &mut fresh);
    let mut mine = local.clone();
    mine.move_hosts(&moves);
    let local = &mine;
    // A base from before schema 9 has no numbers for the web pages. It gets the ones
    // every device works out for itself, so numbering alone doesn't count as a change
    // here (and then clash with a real change from another device).
    let unnumbered: Option<HashSet<u64>> = base.map(|b| b.hosts.iter().filter(|h| h.web.iter().any(|w| w.id == 0)).map(|h| h.id).collect());
    let numbered = base.map(|b| {
        let mut b = b.clone();
        crate::model::number_web_pages(&mut b.hosts, &mut b.workspaces);
        b
    });
    let base = numbered.as_ref();
    let mut conflicts = Vec::new();
    // The latest clearing counts. An older app doesn't write the mark (it reads as 0),
    // so the one known here stays in force and its old entries are dropped again.
    let cleared = local.history_cleared.max(remote.history_cleared);
    let snapshot = Snapshot {
        hosts: merge_list(base.map(|b| b.hosts.as_slice()), &local.hosts, &remote.hosts, &mut fresh, &mut conflicts),
        snippets: merge_list(base.map(|b| b.snippets.as_slice()), &local.snippets, &remote.snippets, &mut fresh, &mut conflicts),
        forwards: merge_list(base.map(|b| b.forwards.as_slice()), &local.forwards, &remote.forwards, &mut fresh, &mut conflicts),
        workspaces: merge_list(base.map(|b| b.workspaces.as_slice()), &local.workspaces, &remote.workspaces, &mut fresh, &mut conflicts),
        history: merge_history(&local.history, &remote.history, cleared),
        history_cleared: cleared,
        // Changed here since the last sync: ours; otherwise the other devices'.
        rustdesk_server: match base {
            Some(b) if local.rustdesk_server == b.rustdesk_server => remote.rustdesk_server.clone(),
            None if remote.rustdesk_server.is_empty() => local.rustdesk_server.clone(),
            None => remote.rustdesk_server.clone(),
            Some(_) => local.rustdesk_server.clone(),
        },
        // Every mark any device knows. A device that doesn't carry one (an older app
        // dropped it, or it was offline since) doesn't take it back that way.
        key_marks: crate::keymarks::merge(&local.key_marks, &remote.key_marks),
    };
    let mut snapshot = snapshot;
    // Web pages that came without a number get one. A workspace whose page number is
    // not among its host's pages any more: was the host numbered on two devices apart
    // (no common state yet, or one from before schema 9), the side is looked up once
    // more the old way, by address and label. Otherwise the page was deleted, and the
    // side says so instead of showing another one.
    crate::model::number_web_pages(&mut snapshot.hosts, &mut snapshot.workspaces);
    let hosts = &snapshot.hosts;
    for ws in &mut snapshot.workspaces {
        for pane in [&mut ws.left, &mut ws.right] {
            let apart = unnumbered.as_ref().is_none_or(|u| u.contains(&pane.host_id) || !base.is_some_and(|b| b.hosts.iter().any(|h| h.id == pane.host_id)));
            let Some(h) = hosts.iter().find(|h| h.id == pane.host_id) else { continue };
            if apart && pane.web_id != 0 && pane.web_page(h) == crate::model::WebPage::Gone {
                pane.web_id = 0;
            }
        }
    }
    crate::model::number_web_pages(&mut snapshot.hosts, &mut snapshot.workspaces);
    Merged { snapshot, moves, conflicts }
}

/// The names of keys, to tell whether two lists of keys are the same.
fn key_names(keys: &[KeyFile]) -> Vec<&str> {
    let mut names: Vec<&str> = keys.iter().map(|k| k.name.as_str()).collect();
    names.sort_unstable();
    names
}

fn merge_lines(a: &str, b: &str) -> String {
    let mut out = a.to_string();
    let have: HashSet<&str> = a.lines().map(str::trim).collect();
    for line in b.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || have.contains(line) {
            continue;
        }
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

// ── Local settings of the sync ──────────────────────────────────────────

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    enabled: bool,
    folder: String,
    /// Address of the sync server; when set, it is used instead of the folder.
    server: String,
    device_id: String,
    device_name: String,
    include_keys: bool,
}

fn local_dir() -> Option<PathBuf> {
    Vault::path().and_then(|p| p.parent().map(Path::to_path_buf))
}

pub(crate) fn load_json<T: for<'de> Deserialize<'de>>(name: &str) -> Option<T> {
    serde_json::from_str(&crate::protect::read(&local_dir()?.join(name))?).ok()
}

pub(crate) fn save_json<T: Serialize>(name: &str, value: &T) {
    if let Some(dir) = local_dir() {
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(text) = serde_json::to_string_pretty(value) {
            let _ = crate::protect::write(&dir.join(name), &text);
        }
    }
}

/// The hosts are written before the shared state is remembered, and it is remembered only
/// if that worked. The other way round, an app that ends in between starts with old hosts
/// and a new shared state: the old values then look like a change made here and overwrite
/// what the other devices changed.
fn hosts_before_base(saved: bool, save: impl FnOnce() -> bool) -> bool {
    saved || save()
}

fn remove_local(name: &str) {
    if let Some(dir) = local_dir() {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

/// The sync password and the server token, fetched ahead of time (`preload_secrets`).
static PRELOADED: std::sync::Mutex<Option<(Option<String>, Option<String>)>> = std::sync::Mutex::new(None);

fn read_secrets(config: &Config) -> (Option<String>, Option<String>) {
    let password = if config.enabled { crate::secrets::get(KEYRING_SERVICE, KEYRING_USER) } else { None };
    let token = if config.uses_server() { crate::secrets::get(KEYRING_SERVICE, KEYRING_TOKEN) } else { None };
    (password, token)
}

/// Reads the sync password and the token from the keychain on the calling thread
/// (`main` does it beside the window). On a Mac each of the two may bring up the
/// keychain's question; read on the window's thread, the app stood still meanwhile,
/// was taken for hung and closed – and an "always allow" given after that is lost.
pub fn preload_secrets() {
    let config: Config = load_json("sync.json").unwrap_or_default();
    // Windows: whatever an earlier version left in Windows' credentials moves into the
    // protected file now (secrets.rs), also when the sync is switched off here.
    if crate::protect::hello_mode() {
        let _ = crate::secrets::get(KEYRING_SERVICE, KEYRING_USER);
        let _ = crate::secrets::get(KEYRING_SERVICE, KEYRING_TOKEN);
    }
    let secrets = read_secrets(&config);
    *PRELOADED.lock().unwrap() = Some(secrets);
}


impl Config {
    fn uses_server(&self) -> bool {
        !self.server.trim().is_empty()
    }
}

// ── Where the shared file lives ─────────────────────────────────────────

#[derive(Clone)]
enum Target {
    Folder(PathBuf),
    Server { url: String, token: String },
}

enum Written {
    Done(Stamp),
    /// Someone else wrote in between.
    Conflict,
}

/// Second copies of the sync file that synced folders create on a clash, e.g.
/// "SSH-Commander-Sync.sync-conflict-20261109-101500-ABCDEFG.sshc" (Syncthing),
/// "SSH-Commander-Sync-BUERO-PC.sshc" or "SSH-Commander-Sync 2.sshc".
fn conflict_copies(main: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(main_name)) = (main.parent(), main.file_name()) else { return Vec::new() };
    let stem = FILE_NAME.trim_end_matches(".sshc");
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let Some(name) = p.file_name() else { return false };
            let n = name.to_string_lossy();
            name != main_name && n.starts_with(stem) && n.ends_with(".sshc") && p.is_file()
        })
        .collect();
    out.sort();
    out
}

/// The server's revision, stored in the same shape as a file stamp.
fn server_stamp(rev: u64) -> Stamp {
    Some((UNIX_EPOCH, rev))
}

fn stamp_rev(s: &Stamp) -> u64 {
    s.map(|(_, n)| n).unwrap_or(0)
}

const WAIT: Duration = Duration::from_secs(25);
const QUICK: Duration = Duration::from_secs(10);

/// Pause before the next try after a failure (at least 1000 ms, at most 20000 ms):
/// `floor((1 − 0.5·random) · min(20 s, 1 s · 2^(attempt+1)))`; the count starts at 0
/// again after a success.
pub const RETRY_MIN_MS: f64 = 1000.0;
pub const RETRY_MAX_MS: f64 = 20000.0;

pub fn retry_delay(attempt: u32, random01: f64) -> Duration {
    let cap = RETRY_MAX_MS.min(RETRY_MIN_MS * 2f64.powi(attempt.min(30) as i32 + 1));
    Duration::from_millis(((1.0 - 0.5 * random01.clamp(0.0, 1.0)) * cap).floor() as u64)
}

/// A random number in 0..1 for the retry jitter.
fn random01() -> f64 {
    let mut b = [0u8; 4];
    let _ = getrandom::fill(&mut b);
    u32::from_le_bytes(b) as f64 / u32::MAX as f64
}

fn read_remote(target: &Target) -> Result<(Stamp, Option<String>), String> {
    match target {
        Target::Folder(path) => {
            let before = stamp(path);
            let text = match before {
                Some(_) => Some(std::fs::read_to_string(path).map_err(|e| tf!("Sync-Datei nicht lesbar: {e}", "Sync file not readable: {e}"))?),
                None => None,
            };
            Ok((before, text))
        }
        Target::Server { url, token } => {
            let r = http::request("GET", url, "/api/v1/vault", token, None, QUICK)?;
            match r.status {
                200 => {
                    let v = r.json();
                    let rev = v["revision"].as_u64().unwrap_or(0);
                    Ok((server_stamp(rev), v["data"].as_str().map(str::to_string)))
                }
                404 if r.json()["revision"].is_u64() => Ok((server_stamp(0), None)),
                _ => Err(http::explain(&r)),
            }
        }
    }
}

fn write_remote(target: &Target, before: &Stamp, text: &str, device_id: &str) -> Result<Written, String> {
    match target {
        Target::Folder(path) => {
            if stamp(path) != *before {
                return Ok(Written::Conflict);
            }
            let tmp = path.with_file_name(format!(".{FILE_NAME}.{device_id}.tmp"));
            std::fs::write(&tmp, text).map_err(|e| tf!("Sync-Ordner nicht beschreibbar: {e}", "Sync folder not writable: {e}"))?;
            std::fs::rename(&tmp, path).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                tf!("Sync-Datei konnte nicht ersetzt werden: {e}", "Sync file could not be replaced: {e}")
            })?;
            Ok(Written::Done(stamp(path)))
        }
        Target::Server { url, token } => {
            let body = serde_json::json!({ "base_revision": stamp_rev(before), "device_id": device_id, "data": text });
            let r = http::request("PUT", url, "/api/v1/vault", token, Some(body.to_string().as_bytes()), QUICK)?;
            match r.status {
                200 => Ok(Written::Done(server_stamp(r.json()["revision"].as_u64().unwrap_or(0)))),
                409 => Ok(Written::Conflict),
                _ => Err(http::explain(&r)),
            }
        }
    }
}

/// Registers this device with the server (or refreshes it); returns all devices.
fn register(target: &Target, device: &Device) -> Result<Option<Vec<Device>>, String> {
    let Target::Server { url, token } = target else { return Ok(None) };
    let body = serde_json::json!({
        "id": device.id,
        "name": device.name,
        "platform": device.platform,
        "app_version": env!("CARGO_PKG_VERSION"),
    });
    let r = http::request("POST", url, "/api/v1/devices", token, Some(body.to_string().as_bytes()), QUICK)?;
    if r.status != 200 {
        return Err(http::explain(&r));
    }
    let devices = serde_json::from_value::<Vec<Device>>(r.json()["devices"].clone()).unwrap_or_default();
    Ok(Some(devices))
}

/// Checks a server address and key; Ok(true) when data is stored there already.
fn probe_server(url: &str, token: &str) -> Result<bool, String> {
    let r = http::request("GET", url, "/health", token, None, QUICK)?;
    if r.status != 200 || r.json()["name"].as_str() != Some("SSH Commander Sync") {
        return Err(t!("Unter dieser Adresse läuft kein Sync-Server von Remotes! Commander.", "No Remotes! Commander sync server is running at this address.").into());
    }
    let s = http::request("GET", url, "/api/v1/state", token, None, QUICK)?;
    if s.status != 200 {
        return Err(http::explain(&s));
    }
    Ok(s.json()["revision"].as_u64().unwrap_or(0) > 0)
}

/// A registered device is given another address or key for its server (the move to
/// https, a renewed key). Taken only if that is the same shared place: a sync server of
/// this app that accepts the key and whose data opens with this device's sync password.
/// An empty or foreign server would make this device write its copy over whatever
/// comes later – or hand its data to the wrong place.
fn check_new_access(url: &str, token: &str, password: Option<&str>, synced_before: bool) -> Result<(), String> {
    let r = http::request("GET", url, "/health", token, None, QUICK)?;
    if r.status != 200 || r.json()["name"].as_str() != Some("SSH Commander Sync") {
        return Err(t!("Unter dieser Adresse läuft kein Sync-Server von Remotes! Commander.", "No Remotes! Commander sync server is running at this address.").into());
    }
    let (_, text) = read_remote(&Target::Server { url: url.to_string(), token: token.to_string() })?;
    new_access_fits(text.as_deref(), password, synced_before)
}

fn new_access_fits(stored: Option<&str>, password: Option<&str>, synced_before: bool) -> Result<(), String> {
    match (stored, password) {
        (None, _) if synced_before => {
            Err(t!("Unter dieser Adresse liegt noch kein gemeinsamer Stand – das ist ein anderer, leerer Server. Nichts geändert.", "There is no shared state at this address yet – this is a different, empty server. Nothing was changed.").into())
        }
        (None, _) => Ok(()),
        (Some(text), Some(pw)) => crypto::decrypt(text, pw).map(|_| ()).map_err(|_| {
            t!("Die Daten unter dieser Adresse lassen sich mit dem Sync-Passwort dieses Geräts nicht öffnen – das ist nicht derselbe Speicherort. Nichts geändert.", "The data at this address cannot be opened with this device's sync password – this is not the same storage location. Nothing changed.")
                .to_string()
        }),
        // No password at hand (it is asked for again after a restart): the key was accepted.
        (Some(_), None) => Ok(()),
    }
}

/// Long-polls the server and notes the newest revision, so changes from other
/// devices arrive within a second or two.
struct Watch {
    latest: AtomicU64,
    online: AtomicBool,
    stop: AtomicBool,
}

fn spawn_watch(url: String, token: String, since: u64, ctx: egui::Context) -> Arc<Watch> {
    let w = Arc::new(Watch { latest: AtomicU64::new(since), online: AtomicBool::new(true), stop: AtomicBool::new(false) });
    let watch = w.clone();
    std::thread::spawn(move || {
        let mut since = since;
        let mut fails = 0u32;
        while !watch.stop.load(Ordering::Relaxed) {
            let path = format!("/api/v1/wait?since={since}&timeout={}", WAIT.as_secs());
            match http::request("GET", &url, &path, &token, None, WAIT) {
                Ok(r) if r.status == 200 => {
                    fails = 0;
                    let was_offline = !watch.online.swap(true, Ordering::Relaxed);
                    let rev = r.json()["revision"].as_u64().unwrap_or(since);
                    if rev != since || was_offline {
                        since = rev;
                        watch.latest.store(rev, Ordering::Relaxed);
                        ctx.request_repaint();
                    }
                }
                _ => {
                    if watch.online.swap(false, Ordering::Relaxed) {
                        ctx.request_repaint();
                    }
                    std::thread::sleep(retry_delay(fails, random01()));
                    fails = fails.saturating_add(1);
                }
            }
        }
    });
    w
}

fn platform() -> String {
    std::env::consts::OS.to_string()
}

fn platform_name(p: &str) -> &str {
    match p {
        "windows" => "Windows",
        "macos" => "macOS",
        "ios" => "iPhone/iPad",
        "linux" => "Linux",
        other => other,
    }
}

type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let md = std::fs::metadata(path).ok()?;
    Some((md.modified().ok()?, md.len()))
}

// ── The background job ──────────────────────────────────────────────────

struct Job {
    target: Target,
    password: String,
    cache: Option<KeyCache>,
    local: Snapshot,
    base: Option<Snapshot>,
    settings: Vault,
    keys: Option<Vec<KeyFile>>,
    cfg: Option<String>,
    known: Option<String>,
    device: Device,
}

struct Done {
    merged: Snapshot,
    /// This device's host ids that changed with the merge (`Merged::moves`).
    moves: HashMap<u64, u64>,
    conflicts: Vec<Conflict>,
    keys: Vec<KeyFile>,
    cfg: Option<String>,
    known: Option<String>,
    info: SyncInfo,
    stamp: Stamp,
    wrote: bool,
    server_devices: Option<Vec<Device>>,
}

type JobResult = (Result<Done, String>, Option<KeyCache>);

fn run(mut job: Job) -> JobResult {
    let result = (|| {
        let server_devices = register(&job.target, &job.device)?;
        for _ in 0..4 {
            let (before, text) = read_remote(&job.target)?;
            let remote = match text {
                Some(text) => Some(crypto::open_cached(&text, &job.password, &mut job.cache)?),
                None => None,
            };
            let remote_snap = remote.as_ref().map(|r| {
                let mut snap = Snapshot::of(&r.vault);
                // Written by an older app (SSH Commander, the iPhone app): it dropped the
                // fields only version 2 knows. They are taken from this device's copy, so
                // a web sign-in or a note isn't lost through the other device.
                if r.vault.schema < 2 {
                    keep_v2_fields(&mut snap, &job.local);
                }
                if r.vault.schema < 3 {
                    keep_v3_fields(&mut snap, &job.local);
                }
                if r.vault.schema < 6 {
                    keep_v6_fields(&mut snap, &job.local);
                    // It doesn't know workspaces either: they are as they were.
                    snap.workspaces = job.base.as_ref().map(|b| b.workspaces.clone()).unwrap_or_else(|| job.local.workspaces.clone());
                }
                if r.vault.schema < 7 {
                    keep_v7_fields(&mut snap, &job.local);
                }
                if r.vault.schema < 9 {
                    keep_v9_fields(&mut snap, &job.local);
                }
                if r.vault.schema < 10 {
                    keep_v10_fields(&mut snap, &job.local);
                }
                if r.vault.schema < 11 {
                    keep_v11_fields(&mut snap, &job.local);
                }
                // Older writers don't carry the RustDesk server: it isn't gone.
                if r.vault.schema < 4 {
                    snap.rustdesk_server = job.base.as_ref().map(|b| b.rustdesk_server.clone()).unwrap_or_else(|| job.local.rustdesk_server.clone());
                }
                snap
            });
            let (mut merged, moves, mut conflicts) = match &remote_snap {
                Some(r) => {
                    let m = merge_all(job.base.as_ref(), &job.local, r);
                    (m.snapshot, m.moves, m.conflicts)
                }
                None => (job.local.clone(), HashMap::new(), Vec::new()),
            };

            // Syncthing (and similar) keeps a second copy when two devices
            // write at the same moment. Its changes are folded in, then it is set aside.
            let mut absorbed: Vec<PathBuf> = Vec::new();
            let mut copy_keys: Vec<KeyFile> = Vec::new();
            let mut copy_cfg: Option<String> = None;
            let mut copy_known: Option<String> = None;
            if let Target::Folder(path) = &job.target {
                for copy in conflict_copies(path) {
                    let Ok(text) = std::fs::read_to_string(&copy) else { continue };
                    // A copy from another storage point (other password) is left alone.
                    let Ok(c) = crypto::open_cached(&text, &job.password, &mut job.cache) else { continue };
                    let m = merge_all(job.base.as_ref(), &Snapshot::of(&c.vault), &merged);
                    merged = m.snapshot;
                    conflicts.extend(m.conflicts);
                    copy_keys.extend(c.keys);
                    copy_cfg = match (copy_cfg, c.ssh_config) {
                        (Some(a), Some(b)) => Some(merge_config(&a, &b).0),
                        (a, b) => a.or(b),
                    };
                    copy_known = match (copy_known, c.known_hosts) {
                        (Some(a), Some(b)) => Some(merge_lines(&a, &b)),
                        (a, b) => a.or(b),
                    };
                    absorbed.push(copy);
                }
            }

            // Keys: everything known on either side (by name; nothing is overwritten).
            let mut keys: Vec<KeyFile> = remote.as_ref().map(|r| r.keys.clone()).unwrap_or_default();
            for k in copy_keys {
                if !keys.iter().any(|r| r.name == k.name) {
                    keys.push(k);
                }
            }
            if let Some(local_keys) = &job.keys {
                for k in local_keys {
                    if !keys.iter().any(|r| r.name == k.name) {
                        keys.push(k.clone());
                    }
                }
            }
            // A retired key and one that belongs to a single device leave the shared
            // keys – every time, whoever put them there again (a device with an older
            // app, one that was offline for long).
            let keys = crate::keymarks::shared_only(keys, &merged.key_marks);
            let remote_cfg = remote.as_ref().and_then(|r| r.ssh_config.clone());
            let remote_known = remote.as_ref().and_then(|r| r.known_hosts.clone());
            let cfg = match (&remote_cfg, &job.cfg) {
                (Some(r), Some(l)) => Some(merge_config(r, l).0),
                (r, l) => r.clone().or(l.clone()),
            };
            let cfg = match (cfg, copy_cfg) {
                (Some(a), Some(b)) => Some(merge_config(&a, &b).0),
                (a, b) => a.or(b),
            };
            let known = match (&remote_known, &job.known) {
                (Some(r), Some(l)) => Some(merge_lines(r, l)),
                (r, l) => r.clone().or(l.clone()),
            };
            let known = match (known, copy_known) {
                (Some(a), Some(b)) => Some(merge_lines(&a, &b)),
                (a, b) => a.or(b),
            };

            let mut info = remote.as_ref().and_then(|r| r.sync.clone()).unwrap_or_default();
            let now = model::now();
            let me_stale = match info.devices.iter().find(|d| d.id == job.device.id) {
                Some(d) => now.saturating_sub(d.last_seen) > 600 || d.name != job.device.name,
                None => true,
            };
            let changed = remote.is_none()
                || !absorbed.is_empty()
                || Some(&merged) != remote_snap.as_ref()
                || key_names(&keys) != remote.as_ref().map(|r| key_names(&r.keys)).unwrap_or_default()
                || cfg != remote_cfg
                || known != remote_known
                || me_stale;
            if !changed {
                return Ok(Done { merged, moves, conflicts, keys, cfg, known, info, stamp: before, wrote: false, server_devices });
            }

            info.devices.retain(|d| d.id != job.device.id);
            info.devices.push(Device { last_seen: now, ..job.device.clone() });
            info.devices.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
            info.revision += 1;
            info.writer = job.device.id.clone();
            let mut vault = job.settings.clone();
            vault.schema = model::SCHEMA;
            merged.apply_to(&mut vault);
            let contents = Contents {
                app: "SSH Commander".into(),
                version: 1,
                created: now,
                vault,
                keys: keys.clone(),
                ssh_config: cfg.clone(),
                known_hosts: known.clone(),
                sync: Some(info.clone()),
            };
            let text = crypto::seal_cached(&contents, &job.password, &mut job.cache)?;
            match write_remote(&job.target, &before, &text, &job.device.id)? {
                // Someone else wrote meanwhile: start over with their version.
                Written::Conflict => continue,
                Written::Done(stamp) => {
                    // Now part of the main file: keep the copy, but out of the way.
                    for copy in absorbed {
                        let mut done = copy.clone().into_os_string();
                        done.push(".zusammengefuehrt");
                        let _ = std::fs::rename(&copy, PathBuf::from(done));
                    }
                    return Ok(Done { merged, moves, conflicts, keys, cfg, known, info, stamp, wrote: true, server_devices });
                }
            }
        }
        Err(t!("Andere Geräte schreiben gerade – es wird gleich noch einmal versucht.", "Other devices are writing right now – trying again shortly.").to_string())
    })();
    (result, job.cache)
}

// ── State on the window's thread ────────────────────────────────────────

#[derive(Default)]
struct Runtime {
    loaded: bool,
    config: Config,
    password: Option<String>,
    password_saved: bool,
    token: Option<String>,
    watch: Option<Arc<Watch>>,
    retry_at: Option<f64>,
    /// Failed tries in a row (for the growing pause, see `retry_delay`).
    retries: u32,
    offline: bool,
    form_server_mode: bool,
    form_server: String,
    form_token: String,
    probe: Option<Receiver<Result<bool, String>>>,
    probed: Option<Result<bool, String>>,
    /// "Adresse oder Zugangsschlüssel ändern" of a registered device: the form is open,
    /// the check of the new values is running, what it said.
    access_open: bool,
    access_job: Option<Receiver<Result<(String, String), String>>>,
    access_error: Option<String>,
    cache: Option<KeyCache>,
    base: Option<Snapshot>,
    /// Fields two devices changed differently, newest first (`sync_conflicts.json`).
    conflicts: Vec<Conflict>,
    job: Option<Receiver<JobResult>>,
    job_local: Option<Snapshot>,
    joining: bool,
    want_now: bool,
    next_local_check: f64,
    next_remote_check: f64,
    next_heartbeat: f64,
    local_changed_at: Option<f64>,
    remote_stamp: Stamp,
    status: Option<(String, bool, u64)>,
    info: Option<SyncInfo>,
    form_folder: String,
    form_pw1: String,
    form_pw2: String,
    form_name: String,
    form_keys: bool,
    unlock_pw: String,
}

thread_local! {
    static RT: RefCell<Runtime> = RefCell::new(Runtime::default());
}

fn rt<R>(f: impl FnOnce(&mut Runtime) -> R) -> R {
    RT.with(|r| f(&mut r.borrow_mut()))
}

/// How many differently changed fields are kept for looking at.
const CONFLICTS_KEPT: usize = 30;

/// Puts new conflicts on top of the list and writes it down.
fn note_conflicts(new: Vec<Conflict>, save: bool) {
    let list = rt(|r| {
        let mut all = new;
        all.extend(std::mem::take(&mut r.conflicts));
        all.truncate(CONFLICTS_KEPT);
        r.conflicts = all.clone();
        all
    });
    if save {
        save_json("sync_conflicts.json", &list);
    }
}

/// This device as the sync knows it: its id and its name.
pub(crate) fn this_device() -> (String, String) {
    rt(|r| (r.config.device_id.clone(), r.config.device_name.clone()))
}

fn sync_path(cfg: &Config) -> PathBuf {
    PathBuf::from(cfg.folder.trim()).join(FILE_NAME)
}

/// The sync server on the Docker host (198.51.100.27), published on port 8797.
/// If the host itself is in a tailnet, the same port answers over Tailscale too.
pub const DEFAULT_SERVER: &str = "https://sync.example.com";

/// "Sync\SSH Commander" in the home folder, if Syncthing's default folder "Sync" exists.
fn syncthing_folder() -> Option<String> {
    let root = dirs::home_dir()?.join("Sync");
    root.is_dir().then(|| root.join("SSH Commander").to_string_lossy().into_owned())
}

fn target_of(cfg: &Config, token: &Option<String>) -> Target {
    if cfg.uses_server() {
        Target::Server { url: cfg.server.trim().to_string(), token: token.clone().unwrap_or_default() }
    } else {
        Target::Folder(sync_path(cfg))
    }
}

fn where_text(cfg: &Config) -> String {
    if cfg.uses_server() { format!("Server {}", cfg.server.trim()) } else { sync_path(cfg).to_string_lossy().into_owned() }
}

/// The sentence the sync card starts with.
fn headline(ui: &mut egui::Ui, s: State, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        crate::kit::state_mark(ui, s, 24.0);
        ui.add(egui::Label::new(RichText::new(text).font(theme::heavy(19.0))).wrap());
    });
}

/// Is this device registered at a shared place?
pub(crate) fn is_on() -> bool {
    rt(|r| r.config.enabled)
}

/// For the light in the top bar: (set up, unreachable, working, last message).
pub(crate) fn light() -> (bool, bool, bool, Option<String>) {
    rt(|r| (r.config.enabled, r.offline, r.job.is_some(), r.status.as_ref().map(|s| s.0.clone())))
}

fn stop_watch(r: &mut Runtime) {
    if let Some(w) = r.watch.take() {
        w.stop.store(true, Ordering::Relaxed);
    }
}

impl App {
    /// The app is being locked and the key of the files is given back (protect.rs, hello
    /// mode): the watch on the server stops, and the sync password, the server's key and
    /// the key made from the password leave memory. Nothing is synchronised while
    /// locked – `sync_tick` does not run then.
    pub(crate) fn sync_lock(&mut self) {
        rt(|r| {
            stop_watch(r);
            r.password = None;
            r.token = None;
            r.cache = None;
            r.form_token.clear();
            r.form_pw1.clear();
            r.form_pw2.clear();
        });
        *PRELOADED.lock().unwrap() = None;
    }

    /// Confirmed again: the secrets come back from the protected file, and the sync
    /// catches up.
    pub(crate) fn sync_unlock(&mut self) {
        if self.demo || !rt(|r| r.loaded) {
            return;
        }
        let config = rt(|r| r.config.clone());
        let (password, token) = read_secrets(&config);
        rt(|r| {
            r.password_saved = password.is_some();
            r.password = password;
            r.form_token = token.clone().unwrap_or_default();
            r.token = token;
            r.want_now = true;
        });
    }

    /// The server's address and key of a registered device: says when the way there is
    /// open to read, and lets both be changed without registering anew.
    fn sync_access(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, cfg: &Config, running: bool) {
        if http::plain_outside_a_tunnel(&cfg.server) {
            ui.label(
                RichText::new(
                    t!("Unverschlüsselter Weg (http) außerhalb von Tailscale: Der Zugangsschlüssel ist unterwegs lesbar. \
                     Besser die https-Adresse des Servers eintragen.", "Unencrypted route (http) outside Tailscale: the access key is readable in transit. Better to enter the server's https address."),
                )
                .small()
                .color(theme::WARN()),
            );
        }
        // The check of new values has answered.
        if let Some(res) = rt(|r| r.access_job.as_ref().and_then(|rx| rx.try_recv().ok())) {
            rt(|r| r.access_job = None);
            match res {
                Ok((url, token)) => {
                    let kept = crate::secrets::set(KEYRING_SERVICE, KEYRING_TOKEN, &token);
                    rt(|r| {
                        stop_watch(r);
                        r.config.server = url.clone();
                        r.token = Some(token.clone());
                        r.form_server = url;
                        r.form_token = token;
                        r.access_open = false;
                        r.access_error = None;
                        r.retries = 0;
                        r.retry_at = None;
                        r.want_now = true;
                    });
                    let c = rt(|r| r.config.clone());
                    save_json("sync.json", &c);
                    self.toast(
                        ctx,
                        if kept {
                            t!("Zugang zum Sync-Server geändert", "Sync server access changed")
                        } else {
                            t!("Zugang geändert – der Schlüssel ließ sich nicht im System speichern und wird nach einem Neustart erneut gebraucht", "Access changed – the key could not be stored in the system and will be needed again after a restart")
                        },
                    );
                }
                Err(e) => rt(|r| r.access_error = Some(e)),
            }
        }
        let checking = rt(|r| r.access_job.is_some());
        if checking {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        if !rt(|r| r.access_open) {
            if ui
                .small_button(t!("Adresse oder Zugangsschlüssel ändern …", "Change address or access key …"))
                .on_hover_text(t!("Für den Umzug auf https oder einen erneuerten Schlüssel. Das Gerät bleibt registriert, es wird nichts neu angelegt.", "For moving to https or a renewed key. The device stays registered; nothing is created anew."))
                .clicked()
            {
                rt(|r| {
                    r.access_open = true;
                    r.access_error = None;
                    r.form_server = r.config.server.clone();
                    r.form_token = r.token.clone().unwrap_or_default();
                });
            }
            return;
        }
        let (mut go, mut cancel) = (false, false);
        rt(|r| {
            ui.horizontal(|ui| {
                crate::kit::before(ui, t!("Server-Adresse", "Server address"));
                ui.add(egui::TextEdit::singleline(&mut r.form_server).hint_text("https://…").desired_width(300.0));
            });
            ui.horizontal(|ui| {
                crate::kit::before(ui, t!("Zugangsschlüssel", "Access key"));
                ui.add(egui::TextEdit::singleline(&mut r.form_token).password(true).desired_width(300.0));
            });
            if http::plain_outside_a_tunnel(&r.form_server) && !r.form_server.trim().is_empty() {
                ui.label(RichText::new(t!("http ohne Tailscale: unverschlüsselt.", "http without Tailscale: unencrypted.")).small().color(theme::WARN()));
            }
            ui.horizontal(|ui| {
                let ready = !checking && !running && !r.form_server.trim().is_empty() && !r.form_token.trim().is_empty();
                go = ui.add_enabled(ready, accent_btn(t!("Prüfen und übernehmen", "Check and apply"))).clicked();
                cancel = ui.add_enabled(!checking, egui::Button::new(t!("Abbrechen", "Cancel"))).clicked();
                if checking {
                    ui.spinner();
                }
            });
            if let Some(e) = &r.access_error {
                ui.label(RichText::new(e).small().color(theme::WARN()));
            }
        });
        if cancel {
            rt(|r| {
                r.access_open = false;
                r.access_error = None;
            });
        }
        if go && self.demo {
            self.toast(ctx, t!("In der Vorschau nicht verfügbar", "Not available in demo mode"));
        } else if go {
            let (url, token, password, synced) =
                rt(|r| (r.form_server.trim().to_string(), r.form_token.trim().to_string(), r.password.clone(), r.base.is_some()));
            let (tx, rx) = channel();
            let c = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(check_new_access(&url, &token, password.as_deref(), synced).map(|_| (url, token)));
                c.request_repaint();
            });
            rt(|r| {
                r.access_job = Some(rx);
                r.access_error = None;
            });
        }
    }

    fn sync_load(&mut self) {
        if rt(|r| r.loaded) {
            return;
        }
        let config: Config = if self.demo { Config::default() } else { load_json("sync.json").unwrap_or_default() };
        let base: Option<Snapshot> = if self.demo { None } else { load_json("sync_base.json") };
        let conflicts: Vec<Conflict> = if self.demo { Vec::new() } else { load_json("sync_conflicts.json").unwrap_or_default() };
        let fetched = PRELOADED.lock().unwrap().take();
        let (password, token) = fetched.unwrap_or_else(|| read_secrets(&config));
        // The preview shows no real computer name.
        let name = if self.demo { None } else { hostname::get().ok().map(|h| h.to_string_lossy().into_owned()) }.unwrap_or_else(|| t!("Mein PC", "My PC").into());
        rt(|r| {
            r.loaded = true;
            r.password_saved = password.is_some();
            r.password = password;
            r.form_name = if config.device_name.is_empty() { name } else { config.device_name.clone() };
            r.form_folder = if config.folder.is_empty() { syncthing_folder().unwrap_or_default() } else { config.folder.clone() };
            r.form_server = if config.server.is_empty() { DEFAULT_SERVER.into() } else { config.server.clone() };
            // Nothing set up yet: the server is the suggestion.
            r.form_server_mode = config.uses_server() || config.folder.trim().is_empty();
            r.form_token = token.clone().unwrap_or_default();
            r.token = token;
            r.form_keys = if config.device_id.is_empty() { true } else { config.include_keys };
            r.config = config;
            r.base = base;
            r.conflicts = conflicts;
            r.want_now = true;
        });
    }

    /// Hosts that go by another id since the merge: whatever this device keeps about
    /// them outside the synced lists follows – the selection, open tabs, the hosts
    /// last ticked for a snippet.
    fn follow_host_moves(&mut self, moves: &HashMap<u64, u64>) {
        if moves.is_empty() {
            return;
        }
        let to = |id: u64| moves.get(&id).copied().unwrap_or(id);
        self.selected = self.selected.map(to);
        self.install_target = self.install_target.map(to);
        for s in &mut self.sessions {
            s.host_id = s.host_id.map(to);
        }
        self.snippet_targets = self.snippet_targets.iter().map(|id| to(*id)).collect();
        for ids in self.vault.snippet_targets.values_mut() {
            for id in ids.iter_mut() {
                *id = to(*id);
            }
            let mut seen = HashSet::new();
            ids.retain(|id| seen.insert(*id));
        }
        self.dirty = true;
    }

    fn sync_start(&mut self) {
        self.shared_keys_migrate();
        let Some(job) = rt(|r| {
            let password = r.password.clone()?;
            let target = target_of(&r.config, &r.token);
            Some((r.config.clone(), password, r.cache.take(), r.base.clone(), target))
        })
        .map(|(cfg, password, cache, base, target)| Job {
            target,
            password,
            cache,
            local: Snapshot::of(&self.vault),
            base,
            settings: self.vault.clone(),
            keys: cfg.include_keys.then(|| self.export_shared_keys(&cfg.device_id)),
            cfg: read_ssh_file("config"),
            known: read_ssh_file("known_hosts"),
            device: Device { id: cfg.device_id.clone(), name: cfg.device_name.clone(), platform: platform(), last_seen: 0 },
        }) else {
            return;
        };
        let local = job.local.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(run(job));
        });
        rt(|r| {
            r.job = Some(rx);
            r.job_local = Some(local);
            r.want_now = false;
            r.local_changed_at = None;
        });
    }

    fn sync_finish(&mut self, ctx: &egui::Context, (result, cache): JobResult) {
        let joining = rt(|r| {
            r.cache = cache;
            r.job = None;
            std::mem::take(&mut r.joining)
        });
        match result {
            Err(e) => {
                if joining {
                    // A wrong password or an unusable folder: don't register.
                    rt(|r| {
                        r.config.enabled = false;
                        r.password = None;
                    });
                }
                // The texts come from http.rs, in the language of the interface.
                let unreachable = e.contains("nicht erreichbar") || e.contains("nicht gefunden") || e.contains("Keine Antwort")
                    || e.contains("not reachable") || e.contains("not found") || e.contains("No response") || e.contains("unreachable");
                let text = if !joining && unreachable {
                    tf!("Offline – {e}. Änderungen bleiben auf diesem Gerät und werden nachgereicht.", "Offline – {e}. Changes stay on this device and will be synced later.")
                } else {
                    e
                };
                let t = ctx.input(|i| i.time);
                rt(|r| {
                    r.offline = !joining && unreachable;
                    let pause = retry_delay(r.retries, random01()).as_secs_f64();
                    r.retries = r.retries.saturating_add(1);
                    r.retry_at = (!joining).then_some(t + pause);
                    r.status = Some((text, true, model::now()));
                });
            }
            Ok(mut done) => {
                let mut job_local = rt(|r| r.job_local.take()).unwrap_or_default();
                let now_local = Snapshot::of(&self.vault);
                let mut moves = std::mem::take(&mut done.moves);
                let mut conflicts = std::mem::take(&mut done.conflicts);
                // Edits made while the job ran are laid over the merged result – with
                // the hosts under the ids the job gave them.
                let result = if now_local == job_local {
                    done.merged.clone()
                } else {
                    rt(|r| r.want_now = true);
                    let mut mine = now_local.clone();
                    mine.move_hosts(&moves);
                    job_local.move_hosts(&moves);
                    let m = merge_all(Some(&job_local), &mine, &done.merged);
                    moves.extend(m.moves);
                    conflicts.extend(m.conflicts);
                    m.snapshot
                };
                if result != now_local {
                    result.apply_to(&mut self.vault);
                    self.dirty = true;
                }
                self.follow_host_moves(&moves);
                if !conflicts.is_empty() {
                    let n = conflicts.len();
                    note_conflicts(conflicts, !self.demo);
                    let what = if n == 1 { t!("1 Feld wurde", "1 field was").to_string() } else { tf!("{n} Felder wurden", "{n} fields were") };
                    self.toast(ctx, tf!("Abgleich: {what} auf zwei Geräten unterschiedlich geändert – Einzelheiten unter Einstellungen › Gemeinsamer Speicherort", "Sync: {what} changed differently on two devices – details under Settings › Shared storage location"));
                }
                // First what the marks say goes, then what is shared comes in.
                let removed = self.follow_key_marks();
                let keys = self.import_keys(&done.keys);
                self.note_shared(&done.keys);
                let _ = self.import_ssh_files(done.cfg.as_deref(), done.known.as_deref());
                if !removed.is_empty() {
                    self.toast(ctx, tf!("Aus dem Ordner .ssh entfernt (veraltet oder nicht mehr geteilt): {}", "Removed from the .ssh folder (obsolete or no longer shared): {}", removed.join(", ")));
                } else if keys > 0 {
                    self.toast(ctx, tf!("{keys} SSH-Schlüssel vom gemeinsamen Speicherort übernommen", "{keys} SSH keys imported from the shared storage location"));
                }
                if !self.demo && hosts_before_base(!self.dirty, || {
                    self.vault.number_web_pages();
                    self.vault.save()
                }) {
                    save_json("sync_base.json", &done.merged);
                }
                let first = joining;
                rt(|r| {
                    r.base = Some(done.merged);
                    r.remote_stamp = done.stamp;
                    r.offline = false;
                    r.retry_at = None;
                    r.retries = 0;
                    let mut info = done.info;
                    if let Some(devices) = done.server_devices {
                        info.devices = devices;
                        info.devices.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
                    }
                    r.info = Some(info);
                    let text = if done.wrote { t!("Änderungen geteilt", "Changes shared") } else { t!("Auf dem neuesten Stand", "Up to date") };
                    r.status = Some((text.into(), false, model::now()));
                    if first {
                        r.config.enabled = true;
                    }
                });
                if first {
                    let (cfg, pw, token) = rt(|r| (r.config.clone(), r.password.clone(), r.token.clone()));
                    save_json("sync.json", &cfg);
                    let mut saved = pw.is_some_and(|p| crate::secrets::set(KEYRING_SERVICE, KEYRING_USER, &p));
                    if cfg.uses_server() {
                        saved &= token.is_some_and(|tk| crate::secrets::set(KEYRING_SERVICE, KEYRING_TOKEN, &tk));
                    }
                    rt(|r| r.password_saved = saved);
                    self.toast(ctx, t!("Mit dem gemeinsamen Speicherort verbunden", "Connected to the shared storage location"));
                }
            }
        }
    }

    /// Runs every frame: picks up results, notices changes here and there.
    pub(crate) fn sync_tick(&mut self, ctx: &egui::Context) {
        // Loading only fills in defaults in the preview (it reads nothing there).
        self.sync_load();
        if self.demo {
            return;
        }
        if let Some(res) = rt(|r| r.job.as_ref().and_then(|rx| rx.try_recv().ok())) {
            self.sync_finish(ctx, res);
        }
        let (active, running) = rt(|r| (r.config.enabled && r.password.is_some() || r.joining, r.job.is_some()));
        if !active {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        if running {
            return;
        }
        let t = ctx.input(|i| i.time);
        let mut go = rt(|r| r.want_now);
        if t >= rt(|r| r.next_local_check) {
            let changed = rt(|r| r.base.clone()).map(|b| b != Snapshot::of(&self.vault)).unwrap_or(true);
            rt(|r| {
                r.next_local_check = t + 1.0;
                if changed {
                    let since = *r.local_changed_at.get_or_insert(t);
                    // Wait for a short pause in typing before sharing.
                    if t - since >= 1.5 {
                        go = true;
                    }
                } else {
                    r.local_changed_at = None;
                }
            });
        }
        if rt(|r| r.retry_at.is_some_and(|at| t >= at)) {
            rt(|r| r.retry_at = None);
            go = true;
        }
        if rt(|r| r.config.uses_server()) {
            // Changes arrive through the waiting request; (re)start it when needed.
            let need = rt(|r| r.config.enabled && r.token.is_some() && r.watch.is_none() && r.base.is_some());
            if need {
                let (url, token, since) =
                    rt(|r| (r.config.server.trim().to_string(), r.token.clone().unwrap_or_default(), stamp_rev(&r.remote_stamp)));
                let w = spawn_watch(url, token, since, ctx.clone());
                rt(|r| r.watch = Some(w));
            }
            rt(|r| {
                if let Some(w) = &r.watch {
                    let latest = w.latest.load(Ordering::Relaxed);
                    let online = w.online.load(Ordering::Relaxed);
                    if online && (latest != stamp_rev(&r.remote_stamp) || r.offline) {
                        go = true;
                    }
                }
            });
        } else if t >= rt(|r| r.next_remote_check) {
            let path = rt(|r| sync_path(&r.config));
            let s = stamp(&path);
            rt(|r| {
                r.next_remote_check = t + 4.0;
                if s != r.remote_stamp {
                    go = true;
                }
            });
        }
        if t >= rt(|r| r.next_heartbeat) {
            rt(|r| r.next_heartbeat = t + 600.0);
            go = true;
        }
        if go {
            self.sync_start();
        }
    }

    /// This device leaves the shared place; its data stays here and there.
    pub(crate) fn sync_disconnect(&mut self, ctx: &egui::Context) {
        if self.demo {
            self.toast(ctx, t!("In der Vorschau nicht verfügbar", "Not available in demo mode"));
            return;
        }
        crate::secrets::delete(KEYRING_SERVICE, KEYRING_USER);
        crate::secrets::delete(KEYRING_SERVICE, KEYRING_TOKEN);
        remove_local("sync_base.json");
        remove_local("sync_conflicts.json");
        rt(|r| {
            r.conflicts.clear();
            stop_watch(r);
            r.config.enabled = false;
            r.password = None;
            r.token = None;
            r.base = None;
            r.info = None;
            r.status = None;
        });
        let c = rt(|r| r.config.clone());
        save_json("sync.json", &c);
        self.toast(ctx, t!("Vom gemeinsamen Speicherort getrennt", "Disconnected from the shared storage location"));
    }

    /// Takes another device off the sync server's list.
    pub(crate) fn sync_remove_device(&mut self, ctx: &egui::Context, id: &str) {
        if self.demo {
            self.toast(ctx, t!("In der Vorschau nicht verfügbar", "Not available in demo mode"));
            return;
        }
        let (server, token) = rt(|r| (r.config.server.clone(), r.token.clone().unwrap_or_default()));
        match http::request("DELETE", server.trim(), &format!("/api/v1/devices/{id}"), &token, None, QUICK) {
            Ok(r) if r.status == 200 || r.status == 404 => {
                let devices = serde_json::from_value::<Vec<Device>>(r.json()["devices"].clone()).unwrap_or_default();
                rt(|rt| {
                    if let Some(i) = rt.info.as_mut() {
                        i.devices = devices;
                        i.devices.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
                    }
                });
            }
            Ok(r) => self.toast(ctx, http::explain(&r)),
            Err(e) => self.toast(ctx, tf!("Gerät nicht entfernt: {e}", "Device not removed: {e}")),
        }
    }

    /// The sync controls, shown on the page "Sync und Sicherung".
    pub(crate) fn sync_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.sync_tick(&ctx);
        let (enabled, has_pw, running, joining) =
            rt(|r| (r.config.enabled, r.password.is_some(), r.job.is_some(), r.joining));
        const ABOUT: fn() -> &'static str = || {
            t!("Ihre Geräte teilen Hosts, Gruppen, Snippets, Tunnel, Verlauf, SSH-Schlüssel und bekannte Server. Änderungen erscheinen \
             nach wenigen Sekunden überall. Verschlüsselt wird auf dem Gerät – der gemeinsame Ort (ein eigener Sync-Server oder ein \
             Ordner, den Syncthing überall gleich hält) sieht nur eine verschlüsselte Datei. Ohne Verbindung arbeiten Sie mit der Kopie \
             auf diesem Gerät weiter; Änderungen werden nachgereicht.", "Your devices share hosts, groups, snippets, tunnels, history, SSH keys and known servers. Changes appear everywhere within a few seconds. Encryption happens on the device – the shared place (your own sync server or a folder that Syncthing keeps identical everywhere) only sees an encrypted file. Without a connection you keep working with the copy on this device; changes are delivered later.")
        };
        if enabled && !has_pw {
            // Registered, but the password couldn't be read back from the system.
            headline(ui, State::Attention, t!("Bitte das Sync-Passwort eingeben", "Please enter the sync password"));
            ui.label(RichText::new(t!("Dann läuft der Abgleich weiter.", "Then syncing continues.")).small().color(theme::TEXT_DIM()));
            let mut go = false;
            ui.horizontal(|ui| {
                rt(|r| {
                    let resp = ui.add(egui::TextEdit::singleline(&mut r.unlock_pw).password(true).desired_width(220.0));
                    go = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                });
                go |= accent_button(ui, t!("Entsperren", "Unlock")).clicked();
            });
            if go {
                rt(|r| {
                    r.password = Some(std::mem::take(&mut r.unlock_pw));
                    r.want_now = true;
                });
            }
            return;
        }

        if enabled {
            let (cfg, status, info, saved) =
                rt(|r| (r.config.clone(), r.status.clone(), r.info.clone(), r.password_saved));
            match (&status, running) {
                (_, true) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(t!("Gleicht gerade ab …", "Syncing …")).font(theme::heavy(19.0)));
                    });
                }
                (Some((s, true, when)), _) => {
                    headline(ui, State::Attention, t!("Der Abgleich ist unterbrochen", "Syncing is interrupted"));
                    ui.label(RichText::new(format!("{s} · {}", model::ago(*when))).color(theme::WARN()));
                }
                (Some((s, false, when)), _) => {
                    headline(ui, State::Good, t!("Alles ist abgeglichen", "Everything is in sync"));
                    ui.label(RichText::new(format!("{s} · {}", model::ago(*when))).small().color(theme::TEXT_DIM()));
                }
                (None, _) => headline(ui, State::Unknown, t!("Noch nicht abgeglichen", "Not synced yet")),
            }
            ui.label(RichText::new(where_text(&cfg)).monospace().size(13.0).color(theme::TEXT_DIM()));
            ui.add_space(6.0);
            if cfg.uses_server() {
                self.sync_access(ui, &ctx, &cfg, running);
            }
            if !saved {
                ui.label(
                    RichText::new(t!("Das Passwort konnte nicht im System gespeichert werden; nach einem Neustart wird es erneut abgefragt.", "The password could not be saved in the system; it will be asked for again after a restart."))
                        .small()
                        .color(theme::WARN()),
                );
            }
            ui.add_space(10.0);
            if let Some(info) = info {
                crate::kit::eyebrow(ui, &tf!("{} Geräte", "{} devices", info.devices.len()));
                let mut remove: Option<(String, String)> = None;
                let shown = crate::kit::first_ones(ui, "geraete", info.devices.len(), 6);
                for d in info.devices.iter().take(shown) {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&d.name).color(theme::TEXT()));
                        ui.label(RichText::new(platform_name(&d.platform)).small().color(theme::TEXT_DIM()));
                        ui.label(RichText::new(tf!("zuletzt {}", "last seen {}", model::ago(d.last_seen))).small().color(theme::TEXT_DIM()));
                        if d.id == cfg.device_id {
                            ui.label(RichText::new(t!("· dieses Gerät", "· this device")).small().color(theme::TEXT_DIM()));
                        } else if cfg.uses_server()
                            && ui
                                .small_button(t!("Entfernen", "Remove"))
                                .on_hover_text(t!("Aus der Liste des Servers austragen. Ein noch benutztes Gerät meldet sich beim nächsten Abgleich von selbst wieder an.", "Remove from the server's list. A device that is still in use registers itself again at the next sync."))
                                .clicked()
                        {
                            remove = Some((d.id.clone(), d.name.clone()));
                        }
                    });
                }
                crate::kit::more_link(ui, "geraete", info.devices.len(), 6);
                if let Some((id, name)) = remove {
                    self.confirm = Some(crate::app::Confirm::SyncDevice(id, name));
                }
            }
            let conflicts = rt(|r| r.conflicts.clone());
            if !conflicts.is_empty() {
                ui.add_space(8.0);
                crate::kit::state_line(ui, State::Attention, &tf!("Unterschiedlich geändert: {}", "Changed differently: {}", conflicts.len()));
                ui.label(
                    RichText::new(
                        t!("Diese Felder wurden auf zwei Geräten verschieden geändert, bevor sie sich abgleichen konnten. \
                         Es gilt der Stand vom gemeinsamen Speicherort; was hier stand, steht daneben – außer bei \
                         Kennwörtern, Notizen und Befehlen, die nur genannt werden.", "These fields were changed differently on two devices before they could sync. The state from the shared storage location applies; what was here is listed next to it – except for passwords, notes and commands, which are only named."),
                    )
                    .small()
                    .color(theme::TEXT_DIM()),
                );
                let shown = crate::kit::first_ones(ui, "konflikte", conflicts.len(), 5);
                for c in conflicts.iter().take(shown) {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(c.headline()).color(theme::TEXT()));
                        ui.label(RichText::new(format!("{} · {}", c.detail(), model::ago(c.time))).small().color(theme::TEXT_DIM()));
                    });
                }
                crate::kit::more_link(ui, "konflikte", conflicts.len(), 5);
                if ui.small_button(t!("Liste leeren", "Clear list")).on_hover_text(t!("Nur die Liste; an den Hosts ändert sich nichts.", "Only the list; nothing changes on the hosts.")).clicked() {
                    rt(|r| r.conflicts.clear());
                    remove_local("sync_conflicts.json");
                }
            }
            ui.add_space(8.0);
            let mut disconnect = false;
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!running, egui::Button::new(t!("Jetzt synchronisieren", "Sync now"))).clicked() {
                    rt(|r| r.want_now = true);
                }
                let mut keys = cfg.include_keys;
                if crate::kit::check(ui, &mut keys, t!("SSH-Schlüssel mit teilen", "Also share SSH keys")).changed() {
                    rt(|r| {
                        r.config.include_keys = keys;
                        r.want_now = true;
                    });
                    let c = rt(|r| r.config.clone());
                    save_json("sync.json", &c);
                }
                disconnect = crate::kit::danger_button(ui, t!("Trennen …", "Disconnect …"))
                    .on_hover_text(t!("Dieses Gerät synchronisiert nicht mehr; die Daten hier und im Ordner bleiben erhalten.", "This device no longer syncs; the data here and in the folder is kept."))
                    .clicked();
            });
            if disconnect {
                self.confirm = Some(crate::app::Confirm::SyncOff);
            }
            ui.add_space(4.0);
            crate::kit::explain(ui, ABOUT());
            return;
        }

        headline(ui, State::Unknown, t!("Dieses Gerät gleicht noch nicht ab", "This device does not sync yet"));
        crate::kit::explain(ui, ABOUT());
        ui.add_space(10.0);

        // Not registered yet: the form.
        let mut pick = false;
        let mut connect = false;
        let mut probe = false;
        if let Some(res) = rt(|r| r.probe.as_ref().and_then(|rx| rx.try_recv().ok())) {
            rt(|r| {
                r.probe = None;
                r.probed = Some(res);
            });
        }
        if rt(|r| r.probe.is_some()) {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        let server_mode = rt(|r| r.form_server_mode);
        let exists = rt(|r| {
            if r.form_server_mode {
                matches!(r.probed, Some(Ok(true)))
            } else {
                let folder = r.form_folder.trim();
                !folder.is_empty() && Path::new(folder).join(FILE_NAME).exists()
            }
        });
        rt(|r| {
            ui.horizontal(|ui| {
                if crate::kit::choice(ui, r.form_server_mode, t!("Sync-Server", "Sync server")).clicked() {
                    r.form_server_mode = true;
                }
                if crate::kit::choice(ui, !r.form_server_mode, t!("Gemeinsamer Ordner (Syncthing)", "Shared folder (Syncthing)")).clicked() {
                    r.form_server_mode = false;
                }
            });
            ui.add_space(4.0);
            if r.form_server_mode {
                ui.horizontal(|ui| {
                    crate::kit::before(ui, t!("Server-Adresse", "Server address"));
                    if ui
                        .add(egui::TextEdit::singleline(&mut r.form_server).hint_text(DEFAULT_SERVER).desired_width(300.0))
                        .changed()
                    {
                        r.probed = None;
                    }
                });
                ui.horizontal(|ui| {
                    crate::kit::before(ui, t!("Zugangsschlüssel", "Access key"));
                    if ui
                        .add(egui::TextEdit::singleline(&mut r.form_token).password(true).hint_text(t!("Zugangsschlüssel des Servers", "Server access key")).desired_width(300.0))
                        .changed()
                    {
                        r.probed = None;
                    }
                });
                ui.horizontal(|ui| {
                    crate::kit::before(ui, "");
                    probe = ui
                        .add_enabled(r.probe.is_none() && !r.form_server.trim().is_empty() && !r.form_token.trim().is_empty(), egui::Button::new(t!("Verbindung prüfen", "Check connection")))
                        .clicked();
                });
                match &r.probed {
                    Some(Ok(true)) => {
                        crate::kit::state_line(ui, State::Good, t!("Server erreicht – dort liegen schon Daten.", "Server reached – data already exists there."));
                    }
                    Some(Ok(false)) => {
                        crate::kit::state_line(ui, State::Good, t!("Server erreicht – noch leer, Ihre Daten werden dort angelegt.", "Server reached – still empty, your data will be created there."));
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(e).small().color(theme::WARN()));
                    }
                    None if r.probe.is_some() => {
                        ui.label(RichText::new(t!("Prüfe …", "Checking …")).small().color(theme::TEXT_DIM()));
                    }
                    None => {}
                }
            } else {
                ui.horizontal(|ui| {
                    crate::kit::before(ui, t!("Ordner", "Folder"));
                    ui.add(
                        egui::TextEdit::singleline(&mut r.form_folder)
                            .hint_text(t!("von Syncthing geteilter Ordner", "folder shared by Syncthing"))
                            .desired_width(380.0),
                    );
                    pick = ui.button(t!("Wählen …", "Choose …")).clicked();
                });
            }
            ui.horizontal(|ui| {
                crate::kit::before(ui, t!("Gerätename", "Device name"));
                ui.add(egui::TextEdit::singleline(&mut r.form_name).desired_width(200.0));
            });
            ui.horizontal(|ui| {
                crate::kit::before(ui, if exists { t!("Sync-Passwort", "Sync password") } else { t!("Neues Sync-Passwort", "New sync password") });
                ui.add(egui::TextEdit::singleline(&mut r.form_pw1).password(true).desired_width(200.0));
            });
            ui.horizontal(|ui| {
                if !exists {
                    crate::kit::before(ui, t!("Noch einmal", "Once more"));
                    ui.add(egui::TextEdit::singleline(&mut r.form_pw2).password(true).desired_width(200.0));
                }
            });
            crate::kit::check(ui, &mut r.form_keys, t!("SSH-Schlüssel mit teilen (auch die privaten, verschlüsselt)", "Also share SSH keys (including private ones, encrypted)"));
            let short = r.form_pw1.chars().count() < 8;
            let differ = !exists && r.form_pw1 != r.form_pw2;
            let place_missing = if r.form_server_mode {
                r.form_server.trim().is_empty() || r.form_token.trim().is_empty()
            } else {
                r.form_folder.trim().is_empty()
            };
            let hint = if place_missing {
                if r.form_server_mode {
                    t!("Adresse und Zugangsschlüssel des Servers eingeben. Den Schlüssel legt fest, wer den Server betreibt.", "Enter the server's address and access key. The key is set by whoever runs the server.")
                } else {
                    t!("Wählen Sie einen Ordner, den alle Geräte erreichen.", "Choose a folder that all devices can reach.")
                }
            } else if r.form_server_mode && r.probed.is_none() {
                t!("Bitte zuerst „Verbindung prüfen“.", "Please “Check connection” first.")
            } else if exists {
                t!("Hier gibt es schon einen Speicherort – mit dessen Passwort registrieren Sie dieses Gerät.", "A storage location already exists here – register this device with its password.")
            } else if short {
                t!("Neuer Speicherort: Passwort mit mindestens 8 Zeichen wählen.", "New storage location: choose a password of at least 8 characters.")
            } else if differ {
                t!("Die Passwörter stimmen nicht überein.", "The passwords do not match.")
            } else {
                t!("Neuer Speicherort: Ihre jetzigen Daten werden dort angelegt.", "New storage location: your current data is created there.")
            };
            let warn = !place_missing && (short || differ);
            ui.label(RichText::new(hint).small().color(if warn { theme::WARN() } else { theme::TEXT_DIM() }));
            if let Some((s, true, _)) = &r.status {
                ui.label(RichText::new(s).small().color(theme::WARN()));
            }
            ui.add_space(6.0);
            let probed_ok = !r.form_server_mode || matches!(r.probed, Some(Ok(_)));
            let ok = !place_missing && probed_ok && !short && !differ && !joining && !running;
            connect = ui
                .add_enabled(ok, accent_btn(if exists { t!("Gerät registrieren", "Register device") } else { t!("Speicherort anlegen", "Create storage location") }))
                .clicked();
            if joining || running {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t!("Verbinde …", "Connecting …"));
                });
            }
        });
        if probe && self.demo {
            self.toast(&ctx, t!("In der Vorschau nicht verfügbar", "Not available in demo mode"));
        } else if probe {
            let (url, token) = rt(|r| (r.form_server.trim().to_string(), r.form_token.trim().to_string()));
            let (tx, rx) = channel();
            let c = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(probe_server(&url, &token));
                c.request_repaint();
            });
            rt(|r| {
                r.probe = Some(rx);
                r.probed = None;
            });
        }
        if pick {
            if let Some(dir) = rfd::FileDialog::new().set_title(t!("Gemeinsamen Speicherort wählen", "Choose shared storage location")).pick_folder() {
                rt(|r| r.form_folder = dir.to_string_lossy().into_owned());
            }
        }
        if connect && self.demo {
            self.toast(&ctx, t!("In der Vorschau nicht verfügbar", "Not available in demo mode"));
        } else if connect {
            // A new "SSH Commander" folder inside the Syncthing folder is created on the spot.
            let folder_ok = server_mode
                || rt(|r| {
                    let f = Path::new(r.form_folder.trim());
                    f.is_dir() || (f.parent().is_some_and(|p| p.is_dir()) && std::fs::create_dir_all(f).is_ok())
                });
            if !folder_ok {
                rt(|r| r.status = Some((t!("Diesen Ordner gibt es nicht oder er ist nicht erreichbar.", "That folder doesn't exist or isn't reachable.").into(), true, model::now())));
                return;
            }
            rt(|r| {
                if r.config.device_id.is_empty() {
                    let mut b = [0u8; 8];
                    let _ = getrandom::fill(&mut b);
                    r.config.device_id = b.iter().map(|x| format!("{x:02x}")).collect();
                }
                if r.form_server_mode {
                    r.config.server = r.form_server.trim().to_string();
                    r.config.folder.clear();
                    r.token = Some(r.form_token.trim().to_string());
                } else {
                    r.config.folder = r.form_folder.trim().to_string();
                    r.config.server.clear();
                    r.token = None;
                }
                stop_watch(r);
                r.config.device_name = r.form_name.trim().to_string();
                r.config.include_keys = r.form_keys;
                r.password = Some(std::mem::take(&mut r.form_pw1));
                r.form_pw2.clear();
                r.base = None;
                r.cache = None;
                r.status = None;
                r.joining = true;
            });
            self.sync_start();
        }
    }
}

#[cfg(test)]
mod tests {
    /// "Adresse oder Zugangsschlüssel ändern": only the same shared place is taken.
    #[test]
    fn a_new_server_address_must_be_the_same_place() {
        let contents = Contents { app: "SSH Commander".into(), version: 1, created: 1, vault: Vault::default(), keys: Vec::new(), ssh_config: None, known_hosts: None, sync: None };
        let stored = crypto::encrypt(&contents, "sync-passwort").unwrap();
        // The data there opens with this device's password: the same place.
        assert!(new_access_fits(Some(&stored), Some("sync-passwort"), true).is_ok());
        // Somebody else's server (or an old copy under another password).
        let e = new_access_fits(Some(&stored), Some("anderes-passwort"), true).unwrap_err();
        assert!(e.contains("nicht derselbe Speicherort") && e.contains("Nichts geändert"), "{e}");
        // An empty server, and this device has synced before: it would start over there.
        assert!(new_access_fits(None, Some("sync-passwort"), true).unwrap_err().contains("leerer Server"));
        // Never synced: nothing to lose.
        assert!(new_access_fits(None, Some("sync-passwort"), false).is_ok());
        // The password is not at hand right now: the accepted key has to do.
        assert!(new_access_fits(Some(&stored), None, true).is_ok());
    }

    use super::*;

    #[test]
    fn an_older_app_cannot_drop_web_pages_and_notes() {
        let web = crate::model::WebLogin { label: "Proxmox".into(), url: "https://10.0.0.1:8006".into(), fill: true, ..Default::default() };
        let mine = Host { id: 7, address: "10.0.0.1".into(), web: vec![web.clone()], notes: "USV".into(), favorite: true, ..Default::default() };
        let base = Snapshot { hosts: vec![mine.clone()], ..Default::default() };
        // The iPhone app renamed the host and wrote it back without the fields it doesn't know.
        let theirs = Host { id: 7, address: "10.0.0.1".into(), label: "Wirt".into(), ..Default::default() };
        let mut remote = Snapshot { hosts: vec![theirs], ..Default::default() };
        keep_v2_fields(&mut remote, &base);
        let m = merge(Some(&base), &base, &remote);
        assert_eq!(m.hosts.len(), 1);
        assert_eq!((m.hosts[0].label.as_str(), m.hosts[0].notes.as_str(), m.hosts[0].favorite), ("Wirt", "USV", true));
        // The page is there as it was – and has its number now (schema 9).
        assert_eq!(m.hosts[0].web.len(), 1);
        assert_eq!(crate::model::WebLogin { id: 0, ..m.hosts[0].web[0].clone() }, web);
        assert_ne!(m.hosts[0].web[0].id, 0);
    }

    /// A host with numbered web pages and a workspace that shows page `n` on the right.
    fn web_setup(pages: &[(&str, &str)], n: usize) -> Snapshot {
        let web = pages.iter().map(|(label, url)| WebLogin { label: label.to_string(), url: url.to_string(), ..Default::default() }).collect();
        let mut s = Snapshot { hosts: vec![Host { id: 7, address: "10.0.0.1".into(), ssh: true, web, ..Default::default() }], ..Default::default() };
        model::number_web_pages(&mut s.hosts, &mut s.workspaces);
        let mut right = pane(7, "web");
        right.point_at_web(&s.hosts[0], n);
        s.workspaces.push(Workspace { id: 70, name: "Wirt".into(), left: pane(7, "ssh"), right });
        s
    }

    /// What an app before schema 9 writes back: the same, without the numbers.
    fn as_schema_8(s: &Snapshot) -> Snapshot {
        let mut s = s.clone();
        s.hosts.iter_mut().flat_map(|h| h.web.iter_mut()).for_each(|w| w.id = 0);
        for ws in &mut s.workspaces {
            ws.left.web_id = 0;
            ws.right.web_id = 0;
        }
        s
    }

    #[test]
    fn an_older_app_does_not_cost_the_page_numbers() {
        let mine = web_setup(&[("Proxmox VE", "https://pve:8006"), ("Backup", "https://pbs:8007"), ("Portainer", "https://d1:9443")], 1);
        let ids: Vec<u64> = mine.hosts[0].web.iter().map(|w| w.id).collect();
        // The older app wrote everything back: nothing changes here.
        let mut remote = as_schema_8(&mine);
        keep_v9_fields(&mut remote, &mine);
        assert_eq!(remote, mine);
        // It renamed one page, gave another a new address and put the list in another
        // order: each page keeps its number, the workspace its page.
        let mut remote = as_schema_8(&mine);
        remote.hosts[0].web[1].label = "PBS".into();
        remote.hosts[0].web[2].url = "https://server:9443".into();
        remote.hosts[0].web.swap(0, 2);
        keep_v9_fields(&mut remote, &mine);
        assert_eq!(remote.hosts[0].web.iter().map(|w| w.id).collect::<Vec<_>>(), vec![ids[2], ids[1], ids[0]]);
        let m = merge_all(Some(&mine), &mine, &remote);
        assert!(m.conflicts.is_empty());
        let (h, side) = (&m.snapshot.hosts[0], &m.snapshot.workspaces[0].right);
        assert_eq!(side.web_page(h), model::WebPage::Found(1));
        assert_eq!((side.web_id, side.web_label.as_str()), (ids[1], "PBS"));
        // It deleted the page and made another of the same name: that is another page.
        let mut remote = as_schema_8(&mine);
        remote.hosts[0].web[1] = WebLogin { label: "Backup".into(), url: "https://backup2:8007".into(), ..Default::default() };
        remote.hosts[0].web.push(WebLogin { label: "Backup".into(), url: "https://pbs3:8007".into(), ..Default::default() });
        keep_v9_fields(&mut remote, &mine);
        let m = merge_all(Some(&mine), &mine, &remote);
        let h = &m.snapshot.hosts[0];
        assert!(h.web.iter().all(|w| w.id != 0 && w.id != ids[1]));
        assert_eq!(m.snapshot.workspaces[0].right.web_page(h), model::WebPage::Gone);
        // It pointed the workspace at another page (by address and label, as it does):
        // that side is tied to the page it names now.
        let mut remote = as_schema_8(&mine);
        remote.workspaces[0].right.web_url = "https://d1:9443".into();
        remote.workspaces[0].right.web_label = "Portainer".into();
        keep_v9_fields(&mut remote, &mine);
        assert_eq!(remote.workspaces[0].right.web_id, 0);
        let m = merge_all(Some(&mine), &mine, &remote);
        assert_eq!(m.snapshot.workspaces[0].right.web_id, ids[2]);
    }

    #[test]
    fn two_updated_devices_number_alike_and_do_not_clash() {
        // Both devices synced last with a version before schema 9, then both updated.
        let numbered = web_setup(&[("Proxmox VE", "https://pve:8006"), ("Backup", "https://pbs:8007")], 1);
        let base = as_schema_8(&numbered);
        // The other device changed a sign-in besides; this one only got its numbers.
        let mut remote = numbered.clone();
        remote.hosts[0].web[0].username = "root@pam".into();
        let m = merge_all(Some(&base), &numbered, &remote);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(m.snapshot, remote);
        // And the other way round.
        let m = merge_all(Some(&base), &remote, &numbered);
        assert!(m.conflicts.is_empty());
        assert_eq!(m.snapshot, remote);
    }

    #[test]
    fn a_page_renamed_before_the_update_keeps_its_workspace() {
        // Before either device updated, the other one renamed the page (unsynced). Then
        // both update and number the page for themselves – from different labels.
        let here = web_setup(&[("Proxmox VE", "https://pve:8006"), ("Backup", "https://pbs:8007")], 1);
        let base = as_schema_8(&here);
        let mut there = base.clone();
        there.hosts[0].web[1].label = "PBS".into();
        model::number_web_pages(&mut there.hosts, &mut there.workspaces);
        assert_ne!(there.hosts[0].web[1].id, here.hosts[0].web[1].id);
        for (local, remote) in [(&here, &there), (&there, &here)] {
            let m = merge_all(Some(&base), local, remote);
            let (h, side) = (&m.snapshot.hosts[0], &m.snapshot.workspaces[0].right);
            assert_eq!(h.web[1].label, "PBS");
            assert_eq!(side.web_page(h), model::WebPage::Found(1));
            assert_eq!(side.web_id, h.web[1].id, "tied to the page as it is numbered now");
        }
    }

    #[test]
    fn a_page_deleted_elsewhere_leaves_its_workspace_empty() {
        let base = web_setup(&[("Proxmox VE", "https://pve:8006"), ("Backup", "https://pbs:8007")], 1);
        // The other device deleted "Backup" and made a new page of that name.
        let mut remote = base.clone();
        remote.hosts[0].web.remove(1);
        remote.hosts[0].web.push(WebLogin { label: "Backup".into(), url: "https://pbs-neu:8007".into(), ..Default::default() });
        model::number_web_pages(&mut remote.hosts, &mut remote.workspaces);
        // Here the workspace was renamed meanwhile, so it is this device's copy that counts.
        let mut local = base.clone();
        local.workspaces[0].name = "Server 1".into();
        let m = merge_all(Some(&base), &local, &remote);
        let (h, ws) = (&m.snapshot.hosts[0], &m.snapshot.workspaces[0]);
        assert_eq!(ws.name, "Server 1");
        assert_eq!(ws.right.web_page(h), model::WebPage::Gone);
        assert_eq!(ws.right.web_label, "Backup");
    }

    #[test]
    fn the_first_sync_ties_workspaces_to_the_pages_that_stay() {
        // Two devices set up alone: the same host under two ids, its pages numbered apart.
        let mut local = web_setup(&[("Proxmox VE", "https://pve:8006"), ("Backup", "https://pbs:8007")], 1);
        local.hosts[0].id = 5;
        local.hosts[0].web.iter_mut().for_each(|w| w.id = 0);
        local.workspaces.clear();
        model::number_web_pages(&mut local.hosts, &mut local.workspaces);
        let mut right = pane(5, "web");
        right.point_at_web(&local.hosts[0], 1);
        local.workspaces.push(Workspace { id: 50, name: "Sicherung".into(), left: pane(5, "ssh"), right });
        let remote = web_setup(&[("Backup", "https://pbs:8007"), ("Proxmox VE", "https://pve:8006")], 0);
        assert_ne!(local.hosts[0].web[1].id, remote.hosts[0].web[0].id);
        let m = merge_all(None, &local, &remote);
        assert_eq!(m.snapshot.hosts.len(), 1);
        let h = &m.snapshot.hosts[0];
        let mine = m.snapshot.workspaces.iter().find(|w| w.name == "Sicherung").unwrap();
        assert_eq!(mine.right.host_id, h.id);
        let model::WebPage::Found(i) = mine.right.web_page(h) else { panic!("page not found") };
        assert_eq!((h.web[i].label.as_str(), mine.right.web_id), ("Backup", h.web[i].id));
    }

    #[test]
    fn workspaces_travel_like_hosts() {
        use crate::model::Pane;
        let ws = |id: u64, name: &str| Workspace {
            id,
            name: name.into(),
            left: Pane { host_id: 1, kind: "ssh".into(), ..Default::default() },
            right: Pane { host_id: 1, kind: "web".into(), web_url: "https://pve:8006".into(), web_label: "Proxmox VE".into(), ..Default::default() },
        };
        let base = Snapshot { workspaces: vec![ws(10, "Server 1 · Proxmox")], ..Default::default() };
        // Here a second one was added, there the first was renamed.
        let mut local = base.clone();
        local.workspaces.push(ws(11, "Docker"));
        let mut remote = base.clone();
        remote.workspaces[0].name = "Server 1".into();
        let m = merge(Some(&base), &local, &remote);
        assert_eq!(m.workspaces.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), vec!["Server 1", "Docker"]);
        // Deleted there: gone here too.
        let gone = Snapshot::default();
        assert!(merge(Some(&base), &base, &gone).workspaces.is_empty());
        // The vault keeps them through a save.
        let mut v = Vault::default();
        m.apply_to(&mut v);
        let back: Vault = serde_json::from_str(&serde_json::to_string(&v).unwrap()).unwrap();
        assert_eq!(Snapshot::of(&back).workspaces, m.workspaces);
        assert!(back.next_id >= 11);
    }

    #[test]
    fn an_older_app_cannot_drop_the_session_link() {
        let mut mine = host(1, "büro", "");
        mine.teamviewer = true;
        mine.teamviewer_link = "https://get.teamviewer.com/s12345678".into();
        let base = Snapshot { hosts: vec![mine.clone()], ..Default::default() };
        // An app of schema 6 (TestFlight build 9) renamed the host; it doesn't know the link.
        let mut renamed = host(1, "Büro-PC", "");
        renamed.teamviewer = true;
        let mut remote = Snapshot { hosts: vec![renamed], ..Default::default() };
        keep_v7_fields(&mut remote, &base);
        let m = merge(Some(&base), &base, &remote);
        assert_eq!(m.hosts[0].label, "Büro-PC");
        assert_eq!(m.hosts[0].teamviewer_link, "https://get.teamviewer.com/s12345678");
        // An app that knows the field can clear it.
        let mut cleared = mine.clone();
        cleared.teamviewer_link.clear();
        let m = merge(Some(&base), &base, &Snapshot { hosts: vec![cleared], ..Default::default() });
        assert!(m.hosts[0].teamviewer_link.is_empty());
    }

    #[test]
    fn an_older_app_cannot_drop_the_second_address() {
        let mut mine = host(1, "server2", "198.51.100.36");
        mine.address2 = "server2.tailnet.example.net".into();
        mine.last_ok = 1000;
        let base = Snapshot { hosts: vec![mine.clone()], ..Default::default() };
        // An app of schema 5 renamed the host; it knows neither field.
        let mut remote = Snapshot { hosts: vec![host(1, "Docker 2", "198.51.100.36")], ..Default::default() };
        keep_v6_fields(&mut remote, &base);
        let m = merge(Some(&base), &base, &remote);
        assert_eq!(m.hosts[0].label, "Docker 2");
        assert_eq!(m.hosts[0].address2, "server2.tailnet.example.net");
        assert_eq!(m.hosts[0].last_ok, 1000);
    }

    #[test]
    fn an_app_of_schema_9_cannot_drop_sleep_command_and_vault_item() {
        let mine = Host { id: 7, address: "10.0.0.1".into(), sleep_command: "pmset sleepnow".into(), vault_item: "imac".into(), notes: "alt".into(), ..Default::default() };
        let base = Snapshot { hosts: vec![mine.clone()], ..Default::default() };
        let theirs = Host { id: 7, address: "10.0.0.1".into(), notes: "neu".into(), ..Default::default() };
        let mut remote = Snapshot { hosts: vec![theirs], ..Default::default() };
        keep_v10_fields(&mut remote, &base);
        let m = merge(Some(&base), &base, &remote);
        assert_eq!((m.hosts[0].notes.as_str(), m.hosts[0].sleep_command.as_str(), m.hosts[0].vault_item.as_str()), ("neu", "pmset sleepnow", "imac"));
        // An app of schema 10 that emptied them really did.
        let mut cleared = Snapshot { hosts: vec![mine], ..Default::default() };
        cleared.hosts[0].sleep_command.clear();
        cleared.hosts[0].vault_item.clear();
        let m = merge(Some(&base), &base, &cleared);
        assert!(!m.hosts[0].has_v10_fields());
    }

    #[test]
    fn an_app_of_schema_10_cannot_drop_what_remote_desktop_shares() {
        let careful = crate::safety::RdpShare::default();
        let mine = Host { id: 7, address: "10.0.0.1".into(), rdp: true, rdp_share: Some(careful), vnc_clipboard: "off".into(), notes: "alt".into(), ..Default::default() };
        let base = Snapshot { hosts: vec![mine.clone()], ..Default::default() };
        let theirs = Host { id: 7, address: "10.0.0.1".into(), rdp: true, notes: "neu".into(), ..Default::default() };
        let mut remote = Snapshot { hosts: vec![theirs], ..Default::default() };
        keep_v11_fields(&mut remote, &base);
        let m = merge(Some(&base), &base, &remote);
        assert_eq!((m.hosts[0].notes.as_str(), m.hosts[0].rdp_shares(), m.hosts[0].vnc_clipboard.as_str()), ("neu", careful, "off"));
        // A host nobody has decided about keeps everything, also over the file format.
        let old: Host = serde_json::from_str(r#"{"id":8,"rdp":true}"#).unwrap();
        assert_eq!(old.rdp_shares(), crate::safety::RdpShare::ALL);
        assert!(!serde_json::to_string(&old).unwrap().contains("rdp_share"));
    }

    #[test]
    fn an_app_of_schema_2_cannot_drop_mac_and_share() {
        let mine = Host { id: 7, address: "10.0.0.1".into(), mac: "aa:bb:cc:dd:ee:ff".into(), smb: true, smb_share: "Daten".into(), notes: "alt".into(), ..Default::default() };
        let base = Snapshot { hosts: vec![mine.clone()], ..Default::default() };
        // The iPhone app of schema 2 changed the note; it knows notes but neither MAC nor share.
        let theirs = Host { id: 7, address: "10.0.0.1".into(), notes: "neu".into(), ..Default::default() };
        let mut remote = Snapshot { hosts: vec![theirs], ..Default::default() };
        keep_v3_fields(&mut remote, &base);
        let m = merge(Some(&base), &base, &remote);
        assert_eq!((m.hosts[0].notes.as_str(), m.hosts[0].mac.as_str(), m.hosts[0].smb, m.hosts[0].smb_share.as_str()), ("neu", "aa:bb:cc:dd:ee:ff", true, "Daten"));
    }

    #[test]
    fn web_fields_survive_the_file_format() {
        let h = Host { id: 1, web: vec![crate::model::WebLogin { url: "http://fritz.box".into(), password: "x".into(), ..Default::default() }], ..Default::default() };
        let text = serde_json::to_string(&h).unwrap();
        assert_eq!(serde_json::from_str::<Host>(&text).unwrap(), h);
        // A host without the new fields is written exactly as before.
        let plain = serde_json::to_string(&Host { id: 1, ..Default::default() }).unwrap();
        assert!(!plain.contains("web") && !plain.contains("notes") && !plain.contains("favorite") && !plain.contains("kind"));
        assert!(!plain.contains("mac") && !plain.contains("smb"));
    }

    fn host(id: u64, label: &str, addr: &str) -> Host {
        Host { id, label: label.into(), address: addr.into(), port: 22, ..Default::default() }
    }

    #[test]
    fn the_rustdesk_server_follows_the_last_change() {
        let mut base = Snapshot::default();
        base.rustdesk_server.insert("custom-rendezvous-server".into(), "alt.example".into());
        // Changed on another device only: theirs.
        let mut remote = base.clone();
        remote.rustdesk_server.insert("custom-rendezvous-server".into(), "neu.example".into());
        assert_eq!(merge(Some(&base), &base, &remote).rustdesk_server, remote.rustdesk_server);
        // Changed here: ours.
        let mut local = base.clone();
        local.rustdesk_server.clear();
        assert!(merge(Some(&base), &local, &base).rustdesk_server.is_empty());
    }

    fn snap(hosts: Vec<Host>) -> Snapshot {
        Snapshot { hosts, ..Default::default() }
    }

    /// Old hosts beside a newer shared state (the app ended in between) would push the old
    /// address over the one changed elsewhere. So the hosts come first, and without them the
    /// old shared state stays – then the other device's change arrives as it should.
    #[test]
    fn old_hosts_never_stand_beside_a_newer_shared_state() {
        let old = snap(vec![host(1, "PC", "192.0.2.1")]);
        let new = snap(vec![host(1, "PC", "192.0.2.2")]);
        assert_eq!(merge(Some(&new), &old, &new).hosts[0].address, "192.0.2.1", "what the order prevents");
        assert_eq!(merge(Some(&old), &old, &new).hosts[0].address, "192.0.2.2");
        assert_eq!(merge(Some(&old), &new, &new).hosts[0].address, "192.0.2.2");
        let mut tried = false;
        assert!(!hosts_before_base(false, || { tried = true; false }), "not saved: the shared state is not remembered");
        assert!(tried);
        assert!(hosts_before_base(false, || true));
        assert!(hosts_before_base(true, || unreachable!()));
    }

    #[test]
    fn changes_on_each_side_meet() {
        let base = snap(vec![host(1, "A", "a"), host(2, "B", "b"), host(3, "C", "c")]);
        // Here: A renamed, C deleted, D added.
        let local = snap(vec![host(1, "A neu", "a"), host(2, "B", "b"), host(4, "D", "d")]);
        // There: B renamed, E added.
        let remote = snap(vec![host(1, "A", "a"), host(2, "B neu", "b"), host(3, "C", "c"), host(5, "E", "e")]);
        let m = merge(Some(&base), &local, &remote);
        let labels: Vec<&str> = m.hosts.iter().map(|h| h.label.as_str()).collect();
        assert_eq!(labels, vec!["A neu", "B neu", "E", "D"]);
    }

    #[test]
    fn retry_pause_doubles_up_to_20_seconds() {
        // No jitter: 2 s, 4 s, 8 s, 16 s, then capped at 20 s.
        let ms = |a| retry_delay(a, 0.0).as_millis();
        assert_eq!([ms(0), ms(1), ms(2), ms(3), ms(4), ms(9)], [2000, 4000, 8000, 16000, 20000, 20000]);
        // Full jitter halves it.
        assert_eq!(retry_delay(0, 1.0).as_millis(), 1000);
    }

    #[test]
    fn deletion_loses_against_a_change() {
        let base = snap(vec![host(1, "A", "a")]);
        let local = snap(vec![]);
        let remote = snap(vec![host(1, "A geändert", "a")]);
        assert_eq!(merge(Some(&base), &local, &remote).hosts.len(), 1);
        assert_eq!(merge(Some(&base), &remote, &local).hosts.len(), 1);
    }

    #[test]
    fn first_join_does_not_duplicate() {
        let local = snap(vec![host(10, "pve", "pve"), host(11, "Nur hier", "x")]);
        let remote = snap(vec![host(1, "pve", "pve")]);
        let m = merge(None, &local, &remote);
        assert_eq!(m.hosts.len(), 2);
        assert_eq!(m.hosts[0].id, 1);
    }

    fn pane(host_id: u64, kind: &str) -> crate::model::Pane {
        use crate::model::Pane;
        Pane { host_id, kind: kind.into(), ..Default::default() }
    }

    /// Regression test: two devices set up on their own carry the same
    /// host under different ids. The first sync keeps the shared one – and what this
    /// device has that points at its own one must point at the shared one afterwards.
    #[test]
    fn the_first_sync_takes_workspaces_and_forwards_along() {
        let mut here = host(10, "pve (hier)", "198.51.100.43");
        here.username = "root".into();
        let mut there = host(20, "pve", "198.51.100.43");
        there.username = "root".into();
        let other = host(11, "docker", "198.51.100.27");
        let local = Snapshot {
            hosts: vec![here, other.clone()],
            workspaces: vec![Workspace { id: 100, name: "Server 1".into(), left: pane(10, "ssh"), right: pane(11, "ssh") }],
            forwards: vec![Forward { id: 200, label: "Datenbank".into(), host_id: 10, bind_port: 5432, ..Default::default() }],
            ..Default::default()
        };
        let remote = Snapshot { hosts: vec![there.clone()], ..Default::default() };
        let m = merge_all(None, &local, &remote);
        assert_eq!(m.moves, HashMap::from([(10, 20)]));
        let s = &m.snapshot;
        assert_eq!(s.hosts.iter().map(|h| h.id).collect::<Vec<_>>(), vec![20, 11]);
        assert_eq!(s.hosts[0], there, "the shared copy wins");
        assert_eq!((s.workspaces[0].left.host_id, s.workspaces[0].right.host_id), (20, 11));
        assert_eq!(s.forwards[0].host_id, 20);
        // Nothing points at a host that is gone.
        let ids: HashSet<u64> = s.hosts.iter().map(|h| h.id).collect();
        assert!(s.workspaces.iter().all(|w| ids.contains(&w.left.host_id) && ids.contains(&w.right.host_id)));
        assert!(s.forwards.iter().all(|f| ids.contains(&f.host_id)));

        // The other device takes that in as it is; a second round changes nothing.
        let on_other = merge_all(Some(&remote), &remote, s);
        assert_eq!(on_other.snapshot, *s);
        assert!(on_other.moves.is_empty());
        let again = merge_all(Some(s), s, s);
        assert_eq!(again.snapshot, *s);
        assert!(again.moves.is_empty() && again.conflicts.is_empty());
    }

    /// The same pair saved on both devices before they met, each with its own host
    /// ids: once the ids agree it is one workspace, not two.
    #[test]
    fn the_same_workspace_on_both_devices_counts_once() {
        let local = Snapshot {
            hosts: vec![host(10, "pve", "198.51.100.43"), host(11, "docker", "198.51.100.27")],
            workspaces: vec![Workspace { id: 100, name: "Paar".into(), left: pane(10, "ssh"), right: pane(11, "ssh") }],
            ..Default::default()
        };
        let remote = Snapshot {
            hosts: vec![host(20, "pve", "198.51.100.43"), host(21, "docker", "198.51.100.27")],
            workspaces: vec![Workspace { id: 300, name: "Paar".into(), left: pane(20, "ssh"), right: pane(21, "ssh") }],
            ..Default::default()
        };
        let m = merge_all(None, &local, &remote);
        assert_eq!(m.snapshot.workspaces, remote.workspaces);
        assert_eq!(m.snapshot.hosts, remote.hosts);
    }

    /// A host that is new on both sides under the same id: both stay, this device's
    /// one under a fresh id – and this device's workspace and forwarding go with it,
    /// while the other device's keep meaning its host.
    #[test]
    fn a_renumbered_host_takes_its_references_along() {
        let base = Snapshot::default();
        let local = Snapshot {
            hosts: vec![host(5, "A", "a.example")],
            workspaces: vec![Workspace { id: 100, name: "Meiner".into(), left: pane(5, "ssh"), right: pane(5, "sftp") }],
            forwards: vec![Forward { id: 200, label: "Hier".into(), host_id: 5, bind_port: 8080, ..Default::default() }],
            ..Default::default()
        };
        let remote = Snapshot {
            hosts: vec![host(5, "B", "b.example")],
            workspaces: vec![Workspace { id: 300, name: "Seiner".into(), left: pane(5, "ssh"), right: pane(5, "rdp") }],
            forwards: vec![Forward { id: 400, label: "Dort".into(), host_id: 5, bind_port: 9090, ..Default::default() }],
            ..Default::default()
        };
        for b in [Some(&base), None] {
            let m = merge_all(b, &local, &remote);
            let s = &m.snapshot;
            let a = s.hosts.iter().find(|h| h.label == "A").expect("A stays");
            let bb = s.hosts.iter().find(|h| h.label == "B").expect("B stays");
            assert_eq!(bb.id, 5);
            assert_ne!(a.id, 5);
            assert_eq!(m.moves, HashMap::from([(5, a.id)]));
            let w = |n: &str| s.workspaces.iter().find(|w| w.name == n).unwrap();
            assert_eq!((w("Meiner").left.host_id, w("Meiner").right.host_id), (a.id, a.id));
            assert_eq!((w("Seiner").left.host_id, w("Seiner").right.host_id), (5, 5));
            let f = |n: &str| s.forwards.iter().find(|f| f.label == n).unwrap().host_id;
            assert_eq!((f("Hier"), f("Dort")), (a.id, 5));
        }
    }

    /// 10 → 20 while this device's own 20 has to make room: one step, not two.
    #[test]
    fn moves_happen_at_once() {
        let local = Snapshot {
            hosts: vec![host(10, "pve", "198.51.100.43"), host(20, "nas", "198.51.100.150")],
            workspaces: vec![Workspace { id: 100, name: "Paar".into(), left: pane(10, "ssh"), right: pane(20, "smb") }],
            ..Default::default()
        };
        let remote = Snapshot { hosts: vec![host(20, "pve", "198.51.100.43")], ..Default::default() };
        let m = merge_all(None, &local, &remote);
        let s = &m.snapshot;
        let nas = s.hosts.iter().find(|h| h.label == "nas").unwrap().id;
        assert_ne!(nas, 20);
        assert_eq!(s.hosts.iter().find(|h| h.address == "198.51.100.43").unwrap().id, 20);
        assert_eq!((s.workspaces[0].left.host_id, s.workspaces[0].right.host_id), (20, nas));
    }

    /// Regression test: the group changed here, the second address there. Both
    /// changes stay, on both devices.
    #[test]
    fn different_fields_of_one_host_both_survive() {
        let h = host(1, "pve", "198.51.100.43");
        let base = snap(vec![h.clone()]);
        let mut mine = h.clone();
        mine.group = "Server".into();
        mine.last_connected = 500;
        let mut theirs = h.clone();
        theirs.address2 = "pve.tailnet.example".into();
        theirs.last_connected = 900;
        theirs.favorite = true;
        let m = merge_all(Some(&base), &snap(vec![mine.clone()]), &snap(vec![theirs.clone()]));
        let got = &m.snapshot.hosts[0];
        assert_eq!(got.group, "Server");
        assert_eq!(got.address2, "pve.tailnet.example");
        assert!(got.favorite);
        assert_eq!(got.last_connected, 900, "the later visit counts");
        assert!(m.conflicts.is_empty());
        // The other way round (the other device merging) ends the same.
        let back = merge_all(Some(&base), &snap(vec![theirs]), &snap(vec![mine]));
        let mut b = back.snapshot.hosts[0].clone();
        b.last_connected = got.last_connected;
        assert_eq!(&b, got);
        // And the device that wrote first takes the merged host in whole.
        let last = merge_all(Some(&snap(vec![h])), &m.snapshot, &m.snapshot);
        assert_eq!(last.snapshot, m.snapshot);
    }

    /// The same field changed differently: the shared version stands, and it is said
    /// which field of which host, with what stood here.
    #[test]
    fn the_same_field_changed_twice_is_reported() {
        let h = host(1, "pve", "198.51.100.43");
        let base = snap(vec![h.clone()]);
        let mut mine = h.clone();
        mine.group = "Labor".into();
        mine.password = "hier-geheim".into();
        mine.notes = "nur hier".into();
        let mut theirs = h.clone();
        theirs.group = "Server".into();
        theirs.password = "dort-geheim".into();
        let m = merge_all(Some(&base), &snap(vec![mine]), &snap(vec![theirs]));
        let got = &m.snapshot.hosts[0];
        assert_eq!(got.group, "Server");
        assert_eq!(got.password, "dort-geheim");
        assert_eq!(got.notes, "nur hier");
        assert_eq!(m.conflicts.len(), 2);
        let group = m.conflicts.iter().find(|c| c.field == "group").unwrap();
        assert_eq!((group.what.as_str(), group.title.as_str(), group.kept.as_str(), group.dropped.as_str()), ("host", "pve", "Server", "Labor"));
        assert_eq!(group.headline(), "Host „pve“: Gruppe");
        assert_eq!(group.detail(), "übernommen „Server“, hier stand „Labor“");
        // A password is named, never copied into the note.
        let pw = m.conflicts.iter().find(|c| c.field == "password").unwrap();
        assert!(pw.kept.is_empty() && pw.dropped.is_empty());
        assert_eq!(pw.headline(), "Host „pve“: Kennwort");
        let all = serde_json::to_string(&m.conflicts).unwrap();
        assert!(!all.contains("geheim"));
    }

    /// The same change on both sides is no conflict, and neither is a field one side
    /// set back to nothing.
    #[test]
    fn equal_changes_and_cleared_fields_merge_quietly() {
        let mut h = host(1, "pve", "198.51.100.43");
        h.mac = "00:11:22:33:44:66".into();
        h.rdp = true;
        let base = snap(vec![h.clone()]);
        let mut mine = h.clone();
        mine.group = "Server".into();
        mine.mac.clear();
        mine.ssh = false;
        let mut theirs = h.clone();
        theirs.group = "Server".into();
        theirs.rdp = false;
        let m = merge_all(Some(&base), &snap(vec![mine]), &snap(vec![theirs]));
        let got = &m.snapshot.hosts[0];
        assert!(m.conflicts.is_empty());
        assert_eq!(got.group, "Server");
        assert!(got.mac.is_empty() && !got.ssh && !got.rdp);
    }

    /// Snippets, forwardings and workspaces merge the same way.
    #[test]
    fn other_entries_merge_field_by_field_too() {
        let w = Workspace { id: 1, name: "Paar".into(), left: pane(1, "ssh"), right: pane(2, "ssh") };
        let base = Snapshot { workspaces: vec![w.clone()], ..Default::default() };
        let mut mine = base.clone();
        mine.workspaces[0].left = pane(3, "rdp");
        let mut theirs = base.clone();
        theirs.workspaces[0].name = "Server 1".into();
        theirs.workspaces[0].right = pane(4, "vnc");
        let m = merge_all(Some(&base), &mine, &theirs);
        assert_eq!(m.snapshot.workspaces[0], Workspace { id: 1, name: "Server 1".into(), left: pane(3, "rdp"), right: pane(4, "vnc") });
        assert!(m.conflicts.is_empty());
    }

    /// A client of the earlier build (it takes the shared host whole) and one of this
    /// build end up with the same data, whichever writes first.
    #[test]
    fn an_earlier_build_and_this_one_agree() {
        /// How 2.2.10 merged one host that both changed.
        fn earlier(_base: &Host, _local: &Host, remote: &Host) -> Host {
            remote.clone()
        }
        let h = host(1, "pve", "198.51.100.43");
        let mut new_side = h.clone();
        new_side.group = "Server".into();
        let mut old_side = h.clone();
        old_side.address2 = "pve.tailnet.example".into();
        // The earlier build wrote first; this one merges and writes; the earlier takes it.
        let merged = merge_all(Some(&snap(vec![h.clone()])), &snap(vec![new_side.clone()]), &snap(vec![old_side.clone()])).snapshot;
        assert_eq!((merged.hosts[0].group.as_str(), merged.hosts[0].address2.as_str()), ("Server", "pve.tailnet.example"));
        let on_old = merge(Some(&snap(vec![old_side.clone()])), &snap(vec![old_side.clone()]), &merged);
        assert_eq!(on_old, merged);
        // This build wrote first; the earlier one merges its way (ours whole); this one takes that.
        let by_old = snap(vec![earlier(&h, &old_side, &new_side)]);
        let on_new = merge_all(Some(&snap(vec![new_side.clone()])), &snap(vec![new_side]), &by_old);
        assert_eq!(on_new.snapshot, by_old);
        assert!(on_new.conflicts.is_empty());
    }

    #[test]
    fn same_id_new_on_both_sides_keeps_both() {
        let local = snap(vec![host(7, "Hier", "h")]);
        let remote = snap(vec![host(7, "Dort", "d")]);
        let m = merge(Some(&Snapshot::default()), &local, &remote);
        assert_eq!(m.hosts.len(), 2);
        assert_ne!(m.hosts[0].id, m.hosts[1].id);
    }

    #[test]
    fn folds_in_a_onedrive_conflict_copy() {
        let dir = std::env::temp_dir().join(format!("sshc-conflict-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(FILE_NAME);
        let dev = |id: &str| Device { id: id.into(), name: id.into(), platform: "windows".into(), last_seen: 0 };
        let job = |id: &str, local: Snapshot, base: Option<Snapshot>| Job {
            target: Target::Folder(path.clone()),
            password: "gemeinsam1".into(),
            cache: None,
            local,
            base,
            settings: Vault::default(),
            keys: None,
            cfg: None,
            known: None,
            device: dev(id),
        };
        // Both PCs start from the same state.
        let start = run(job("pc1", snap(vec![host(1, "pve", "pve")]), None)).0.unwrap();
        // PC 2 adds "docker" and writes …
        let mut with_docker = start.merged.clone();
        with_docker.hosts.push(host(2, "docker", "docker"));
        run(job("pc2", with_docker, Some(start.merged.clone()))).0.unwrap();
        // … OneDrive turns that write into a copy, and the main file goes back to PC 1's version.
        std::fs::rename(&path, dir.join("SSH-Commander-Sync-PC2.sshc")).unwrap();
        let mut pc1_edit = start.merged.clone();
        pc1_edit.hosts.push(host(3, "nas", "nas"));
        let d = run(job("pc1", pc1_edit, Some(start.merged.clone()))).0.unwrap();
        let mut labels: Vec<&str> = d.merged.hosts.iter().map(|h| h.label.as_str()).collect();
        labels.sort();
        assert_eq!(labels, vec!["docker", "nas", "pve"]);
        assert!(!dir.join("SSH-Commander-Sync-PC2.sshc").exists());
        assert!(dir.join("SSH-Commander-Sync-PC2.sshc.zusammengefuehrt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The PC joins a OneDrive folder the iPhone set up (file written the iOS way).
    /// Runs only with SSHC_IOS_FOLDER=<folder> and SSHC_IOS_PASSWORD set.
    #[test]
    fn joins_a_folder_written_by_the_iphone() {
        let (Ok(folder), Ok(pw)) = (std::env::var("SSHC_IOS_FOLDER"), std::env::var("SSHC_IOS_PASSWORD")) else {
            return;
        };
        let job = Job {
            target: Target::Folder(PathBuf::from(folder).join(FILE_NAME)),
            password: pw,
            cache: None,
            local: snap(vec![host(5, "PC-Host", "pc")]),
            base: None,
            settings: Vault::default(),
            keys: Some(vec![KeyFile { name: "pc_key".into(), private: "P".into(), public: "ssh-ed25519 AAAApc".into() }]),
            cfg: None,
            known: None,
            device: Device { id: "pc01".into(), name: "PC".into(), platform: "windows".into(), last_seen: 0 },
        };
        let d = run(job).0.unwrap();
        assert!(d.wrote);
        let labels: Vec<&str> = d.merged.hosts.iter().map(|h| h.label.as_str()).collect();
        assert!(labels.contains(&"NAS (iPhone)") && labels.contains(&"PC-Host"), "{labels:?}");
        assert_eq!(d.merged.hosts.iter().find(|h| h.label == "NAS (iPhone)").unwrap().identity_file, "-");
        assert!(d.keys.iter().any(|k| k.name == "iphone_ed25519"));
        assert_eq!(d.info.revision, 2);
        assert_eq!(d.info.devices.len(), 2);
        assert!(d.cfg.unwrap().contains("Host nas"));
    }

    #[test]
    fn two_devices_through_a_folder() {
        let dir = std::env::temp_dir().join(format!("sshc-sync-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(FILE_NAME);
        let _ = std::fs::remove_file(&path);
        let dev = |id: &str| Device { id: id.into(), name: id.into(), platform: "windows".into(), last_seen: 0 };
        let job = |id: &str, local: Snapshot, base: Option<Snapshot>| Job {
            target: Target::Folder(path.clone()),
            password: "gemeinsam1".into(),
            cache: None,
            local,
            base,
            settings: Vault::default(),
            keys: None,
            cfg: None,
            known: None,
            device: dev(id),
        };
        // PC 1 creates the storage point.
        let (r1, _) = run(job("pc1", snap(vec![host(1, "pve", "pve")]), None));
        let d1 = r1.unwrap();
        assert!(d1.wrote);
        // PC 2 registers with its own host.
        let (r2, _) = run(job("pc2", snap(vec![host(2, "docker", "docker")]), None));
        let d2 = r2.unwrap();
        assert_eq!(d2.merged.hosts.len(), 2);
        assert_eq!(d2.info.devices.len(), 2);
        // PC 1 deletes pve; afterwards PC 2 sees it gone.
        let (r3, _) = run(job("pc1", snap(vec![]), Some(d1.merged.clone())));
        let d3 = r3.unwrap();
        assert_eq!(d3.merged.hosts.iter().map(|h| h.label.as_str()).collect::<Vec<_>>(), vec!["docker"]);
        let (r4, _) = run(job("pc2", d2.merged.clone(), Some(d2.merged.clone())));
        assert_eq!(r4.unwrap().merged.hosts.len(), 1);
        // A wrong password is refused.
        let mut bad = job("pc3", Snapshot::default(), None);
        bad.password = "falsch".into();
        assert!(run(bad).0.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Two public keys made for these tests, used nowhere.
    const OLD_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl alt";
    const GOOD_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJ0mN4yX3V0c0n8nO1cQdWvG1b2yq0v0rJmM0pVwq1Zk gut";

    /// Regressionstest durch die echte Datei: zwei für sich eingerichtete
    /// Geräte, danach parallele Änderungen, danach "Neustart" (der Stand kommt aus
    /// dem, was `sync_finish` als Basis ablegt, einmal durch JSON).
    #[test]
    fn two_devices_set_up_alone_end_up_alike() {
        let dir = std::env::temp_dir().join(format!("sshc-sync-test-ids-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(FILE_NAME);
        let dev = |id: &str| Device { id: id.into(), name: id.into(), platform: "windows".into(), last_seen: 0 };
        let job = |id: &str, local: Snapshot, base: Option<Snapshot>| Job {
            target: Target::Folder(path.clone()),
            password: "gemeinsam1".into(),
            cache: None,
            local,
            base,
            settings: Vault::default(),
            keys: None,
            cfg: None,
            known: None,
            device: dev(id),
        };
        // What a device has after a restart: its base, read back from disk.
        let restart = |s: &Snapshot| -> Snapshot { serde_json::from_str(&serde_json::to_string_pretty(s).unwrap()).unwrap() };
        let sound = |s: &Snapshot| {
            let ids: HashSet<u64> = s.hosts.iter().map(|h| h.id).collect();
            assert_eq!(ids.len(), s.hosts.len(), "no id twice");
            for w in &s.workspaces {
                assert!(ids.contains(&w.left.host_id) && ids.contains(&w.right.host_id), "workspace {} points nowhere", w.name);
            }
            for f in &s.forwards {
                assert!(ids.contains(&f.host_id), "forward {} points nowhere", f.label);
            }
        };

        // The Mac: pve as 20, docker as 21, a workspace of its own.
        let mac = Snapshot {
            hosts: vec![host(20, "pve", "198.51.100.43"), host(21, "docker", "198.51.100.27")],
            workspaces: vec![Workspace { id: 300, name: "Mac-Paar".into(), left: pane(20, "ssh"), right: pane(21, "ssh") }],
            ..Default::default()
        };
        let d_mac = run(job("mac", mac, None)).0.unwrap();
        // The PC, set up alone: pve as 10, a NAS under the id the Mac uses for docker,
        // a workspace and a forwarding on its own numbers.
        let pc = Snapshot {
            hosts: vec![host(10, "pve", "198.51.100.43"), host(21, "nas", "198.51.100.58")],
            workspaces: vec![Workspace { id: 100, name: "PC-Paar".into(), left: pane(10, "ssh"), right: pane(21, "smb") }],
            forwards: vec![Forward { id: 200, label: "Proxmox".into(), host_id: 10, bind_port: 8006, ..Default::default() }],
            ..Default::default()
        };
        let d_pc = run(job("pc", pc, None)).0.unwrap();
        let nas = d_pc.merged.hosts.iter().find(|h| h.label == "nas").unwrap().id;
        assert_ne!(nas, 21);
        assert_eq!(d_pc.moves, HashMap::from([(10, 20), (21, nas)]));
        sound(&d_pc.merged);
        let pair = d_pc.merged.workspaces.iter().find(|w| w.name == "PC-Paar").unwrap();
        assert_eq!((pair.left.host_id, pair.right.host_id), (20, nas));
        assert_eq!(d_pc.merged.forwards[0].host_id, 20);
        let theirs = d_pc.merged.workspaces.iter().find(|w| w.name == "Mac-Paar").unwrap();
        assert_eq!((theirs.left.host_id, theirs.right.host_id), (20, 21));

        // The Mac syncs again and has the same.
        let mac_base = restart(&d_mac.merged);
        let d_mac = run(job("mac", mac_base.clone(), Some(mac_base))).0.unwrap();
        assert_eq!(d_mac.merged, d_pc.merged);
        assert!(d_mac.moves.is_empty());

        // Both change pve before they meet again: the group here, the second address
        // there – and both the tags, differently.
        let mut on_pc = restart(&d_pc.merged);
        let pc_base = on_pc.clone();
        let p = on_pc.hosts.iter_mut().find(|h| h.id == 20).unwrap();
        p.group = "Server".into();
        p.tags = "pc".into();
        let mut on_mac = restart(&d_mac.merged);
        let mac_base = on_mac.clone();
        let p = on_mac.hosts.iter_mut().find(|h| h.id == 20).unwrap();
        p.address2 = "pve.tailnet.example".into();
        p.tags = "mac".into();
        let d_mac = run(job("mac", on_mac, Some(mac_base))).0.unwrap();
        let d_pc = run(job("pc", on_pc, Some(pc_base))).0.unwrap();
        let p = d_pc.merged.hosts.iter().find(|h| h.id == 20).unwrap();
        assert_eq!((p.group.as_str(), p.address2.as_str(), p.tags.as_str()), ("Server", "pve.tailnet.example", "mac"));
        assert_eq!(d_pc.conflicts.len(), 1);
        assert_eq!(d_pc.conflicts[0].headline(), "Host „pve“: Tags");
        assert_eq!((d_pc.conflicts[0].kept.as_str(), d_pc.conflicts[0].dropped.as_str()), ("mac", "pc"));

        // After a restart of both and another round they are alike, and it stays so.
        let mac_base = restart(&d_mac.merged);
        let d_mac = run(job("mac", mac_base.clone(), Some(mac_base))).0.unwrap();
        assert_eq!(d_mac.merged, d_pc.merged);
        assert!(d_mac.conflicts.is_empty());
        let pc_base = restart(&d_pc.merged);
        let d_pc2 = run(job("pc", pc_base.clone(), Some(pc_base))).0.unwrap();
        assert_eq!(d_pc2.merged, d_mac.merged);
        assert!(!d_pc2.wrote || d_pc2.merged == d_mac.merged);
        sound(&d_pc2.merged);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn key_job(path: &Path, id: &str, local: Snapshot, base: Option<Snapshot>, keys: Vec<KeyFile>) -> Job {
        Job {
            target: Target::Folder(path.to_path_buf()),
            password: "gemeinsam1".into(),
            cache: None,
            local,
            base,
            settings: Vault::default(),
            keys: Some(keys),
            cfg: None,
            known: None,
            device: Device { id: id.into(), name: id.into(), platform: "windows".into(), last_seen: 0 },
        }
    }

    fn names(keys: &[KeyFile]) -> Vec<&str> {
        key_names(keys)
    }

    #[test]
    fn a_retired_key_does_not_come_back_through_the_sync() {
        use crate::keymarks::{self, KeyMark};
        let dir = std::env::temp_dir().join(format!("sshc-sync-marks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        let key = |name: &str, public: &str| KeyFile { name: name.into(), private: format!("PRIVAT {name}"), public: public.into() };
        let old_fp = keymarks::fingerprint(OLD_KEY);

        // The PC shares an old key and a good one.
        let d1 = run(key_job(&path, "pc", Snapshot::default(), None, vec![key("id_alt", OLD_KEY), key("id_gut", GOOD_KEY)])).0.unwrap();
        assert_eq!(names(&d1.keys), vec!["id_alt", "id_gut"]);

        // The old key is retired on the PC (and deleted there).
        let mut pc = d1.merged.clone();
        keymarks::set(&mut pc.key_marks, KeyMark { fingerprint: old_fp.clone(), name: "id_alt".into(), state: keymarks::RETIRED.into(), home: String::new(), at: 100, by: "PC".into() });
        let d2 = run(key_job(&path, "pc", pc, Some(d1.merged.clone()), vec![key("id_gut", GOOD_KEY)])).0.unwrap();
        assert!(d2.wrote, "the shared keys changed although their number might not have");
        assert_eq!(names(&d2.keys), vec!["id_gut"]);
        assert_eq!(d2.merged.key_marks.len(), 1);

        // A device with an older app syncs: it knows no marks, writes none, and puts the
        // key it still has back – under the name it carries there.
        let stale = |path: &Path| {
            let text = std::fs::read_to_string(path).unwrap();
            let mut c = crypto::open_cached(&text, "gemeinsam1", &mut None).unwrap();
            c.vault.key_marks.clear();
            c.vault.schema = 7;
            c.keys.push(key("id_alt_import", OLD_KEY));
            std::fs::write(path, crypto::seal_cached(&c, "gemeinsam1", &mut None).unwrap()).unwrap();
        };
        stale(&path);

        // The PC's next sync: the key is not handed to it, it leaves the shared keys
        // again, and the mark is back in the shared state.
        let d3 = run(key_job(&path, "pc", d2.merged.clone(), Some(d2.merged.clone()), vec![key("id_gut", GOOD_KEY)])).0.unwrap();
        assert!(d3.wrote);
        assert_eq!(names(&d3.keys), vec!["id_gut"], "never handed to a device again");
        let on_disk = crypto::open_cached(&std::fs::read_to_string(&path).unwrap(), "gemeinsam1", &mut None).unwrap();
        assert_eq!(names(&on_disk.keys), vec!["id_gut"]);
        assert_eq!(on_disk.vault.key_marks.len(), 1);
        assert_eq!(on_disk.vault.key_marks[0].state, keymarks::RETIRED);
        assert_eq!(on_disk.vault.schema, model::SCHEMA);

        // And it stays quiet: nothing to write when nobody put the key back.
        let d4 = run(key_job(&path, "pc", d3.merged.clone(), Some(d3.merged.clone()), vec![key("id_gut", GOOD_KEY)])).0.unwrap();
        assert!(!d4.wrote);

        // A device with the new app that was offline all the while still has the key
        // and offers it: it learns the mark instead, and the key stays out.
        let d5 = run(key_job(&path, "mac", Snapshot::default(), None, vec![key("id_alt", OLD_KEY), key("id_gut", GOOD_KEY)])).0.unwrap();
        assert_eq!(names(&d5.keys), vec!["id_gut"]);
        assert_eq!(keymarks::verdict(&d5.merged.key_marks, &old_fp, "mac"), keymarks::Verdict::Retired);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_key_that_stays_on_one_device_leaves_the_shared_keys() {
        use crate::keymarks::{self, KeyMark};
        let dir = std::env::temp_dir().join(format!("sshc-sync-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        let key = |name: &str, public: &str| KeyFile { name: name.into(), private: "P".into(), public: public.into() };
        let fp = keymarks::fingerprint(OLD_KEY);
        // The PC shared a technical key by accident; the iPad took it.
        let d1 = run(key_job(&path, "pc", Snapshot::default(), None, vec![key("id_technik", OLD_KEY), key("id_gut", GOOD_KEY)])).0.unwrap();
        let ipad1 = run(key_job(&path, "ipad", Snapshot::default(), None, vec![])).0.unwrap();
        assert_eq!(names(&ipad1.keys), vec!["id_gut", "id_technik"]);

        // "Nicht mehr teilen" on the PC: the key stays there and is no longer offered.
        let mut pc = d1.merged.clone();
        keymarks::set(&mut pc.key_marks, KeyMark { fingerprint: fp.clone(), name: "id_technik".into(), state: keymarks::LOCAL.into(), home: "pc".into(), at: 100, by: "PC".into() });
        let d2 = run(key_job(&path, "pc", pc, Some(d1.merged.clone()), vec![key("id_gut", GOOD_KEY)])).0.unwrap();
        assert_eq!(names(&d2.keys), vec!["id_gut"]);
        assert_eq!(keymarks::verdict(&d2.merged.key_marks, &fp, "pc"), keymarks::Verdict::HomeHere);

        // The iPad still has its copy and would share it: it is told to let it go.
        let ipad2 = run(key_job(&path, "ipad", ipad1.merged.clone(), Some(ipad1.merged.clone()), vec![key("id_technik", OLD_KEY), key("id_gut", GOOD_KEY)])).0.unwrap();
        assert_eq!(names(&ipad2.keys), vec!["id_gut"]);
        assert_eq!(keymarks::verdict(&ipad2.merged.key_marks, &fp, "ipad"), keymarks::Verdict::Elsewhere);

        // Shared again later: it comes back to everyone.
        let mut pc = d2.merged.clone();
        keymarks::set(&mut pc.key_marks, KeyMark { fingerprint: fp.clone(), name: "id_technik".into(), state: keymarks::SHARED.into(), home: String::new(), at: 200, by: "PC".into() });
        let d3 = run(key_job(&path, "pc", pc, Some(d2.merged.clone()), vec![key("id_technik", OLD_KEY), key("id_gut", GOOD_KEY)])).0.unwrap();
        assert_eq!(names(&d3.keys), vec!["id_gut", "id_technik"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn visit(time: u64, label: &str) -> HistoryEntry {
        HistoryEntry { time, host_label: label.into(), target: label.into(), kind: "SSH".into() }
    }

    #[test]
    fn a_cleared_history_stays_cleared() {
        let old = vec![visit(100, "pve"), visit(200, "docker")];
        let base = Snapshot { history: old.clone(), ..Default::default() };
        // Cleared here at 300; the other device still carries everything and visited "nas" at 400.
        let local = Snapshot { history_cleared: 300, ..Default::default() };
        let mut remote = base.clone();
        remote.history.insert(0, visit(400, "nas"));
        let m = merge(Some(&base), &local, &remote);
        assert_eq!(m.history, vec![visit(400, "nas")]);
        assert_eq!(m.history_cleared, 300);
        // The other way round: the clearing arrives, the entries kept here go.
        let m = merge(Some(&base), &base, &local);
        assert!(m.history.is_empty());
        assert_eq!(m.history_cleared, 300);
        // An app that doesn't know the mark writes the old entries back (mark reads as 0):
        // they are dropped again and the mark stays.
        let by_old_app = Snapshot { history: old.clone(), ..Default::default() };
        let m = merge(Some(&local), &local, &by_old_app);
        assert!(m.history.is_empty());
        assert_eq!(m.history_cleared, 300);
        // Without a clearing both histories are still put together.
        let m = merge(None, &Snapshot { history: vec![visit(100, "pve")], ..Default::default() }, &Snapshot { history: vec![visit(200, "docker")], ..Default::default() });
        assert_eq!(m.history.len(), 2);
    }

    #[test]
    fn a_visit_right_after_clearing_is_kept() {
        let mut v = Vault::default();
        v.log("pve", "root@server1", "SSH");
        v.clear_history();
        assert!(v.history.is_empty() && v.history_cleared > 0);
        // Same second as the clearing: must not fall under it.
        v.log("docker", "root@docker", "SSH");
        let s = Snapshot::of(&v);
        let m = merge(Some(&s), &s, &s);
        assert_eq!(m.history.len(), 1);
    }

    /// "Verlauf leeren" on A, then B syncs, then A again: empty on both and in the file.
    #[test]
    fn clearing_the_history_reaches_the_other_device() {
        let dir = std::env::temp_dir().join(format!("sshc-history-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(FILE_NAME);
        let _ = std::fs::remove_file(&path);
        let dev = |id: &str| Device { id: id.into(), name: id.into(), platform: "windows".into(), last_seen: 0 };
        let job = |id: &str, local: Snapshot, base: Option<Snapshot>| Job {
            target: Target::Folder(path.clone()),
            password: "gemeinsam1".into(),
            cache: None,
            local,
            base,
            settings: Vault::default(),
            keys: None,
            cfg: None,
            known: None,
            device: dev(id),
        };
        // A and B each visited something and have synced.
        let a0 = Snapshot { history: vec![visit(100, "pve")], ..Default::default() };
        let b0 = Snapshot { history: vec![visit(200, "docker")], ..Default::default() };
        let a1 = run(job("a", a0, None)).0.unwrap().merged;
        let b1 = run(job("b", b0, None)).0.unwrap().merged;
        let a2 = run(job("a", a1.clone(), Some(a1))).0.unwrap().merged;
        assert_eq!((a2.history.len(), b1.history.len()), (2, 2));
        // A clears (as the button does) and syncs.
        let mut va = Vault::default();
        a2.apply_to(&mut va);
        va.history_cleared = 250; // a fixed moment instead of the clock
        va.history.clear();
        let a3 = run(job("a", Snapshot::of(&va), Some(a2))).0.unwrap();
        assert!(a3.wrote && a3.merged.history.is_empty());
        // B syncs with its full copy: empty afterwards, and nothing is written back.
        let b2 = run(job("b", b1.clone(), Some(b1))).0.unwrap();
        assert!(b2.merged.history.is_empty(), "{:?}", b2.merged.history);
        assert_eq!(b2.merged.history_cleared, 250);
        // A syncs once more: stays empty.
        let a4 = run(job("a", a3.merged.clone(), Some(a3.merged))).0.unwrap();
        assert!(a4.merged.history.is_empty());
        // A later visit on B travels as usual.
        let mut b3 = b2.merged.clone();
        b3.history.insert(0, visit(300, "nas"));
        run(job("b", b3, Some(b2.merged))).0.unwrap();
        let a5 = run(job("a", a4.merged.clone(), Some(a4.merged))).0.unwrap();
        assert_eq!(a5.merged.history, vec![visit(300, "nas")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two devices through a running sync server (app/server).
    /// Runs only with SSHC_TEST_SERVER=http://127.0.0.1:PORT and SSHC_TEST_TOKEN set.
    #[test]
    fn two_devices_through_the_server() {
        let (Ok(url), Ok(token)) = (std::env::var("SSHC_TEST_SERVER"), std::env::var("SSHC_TEST_TOKEN")) else {
            return;
        };
        let target = Target::Server { url: url.clone(), token: token.clone() };
        let dev = |id: &str| Device { id: id.into(), name: id.into(), platform: "windows".into(), last_seen: 0 };
        let job = |id: &str, local: Snapshot, base: Option<Snapshot>| Job {
            target: target.clone(),
            password: "gemeinsam1".into(),
            cache: None,
            local,
            base,
            settings: Vault::default(),
            keys: Some(vec![KeyFile { name: format!("key_{id}"), private: "P".into(), public: "ssh-ed25519 AAAA".into() }]),
            cfg: None,
            known: None,
            device: dev(id),
        };
        assert!(!probe_server(&url, &token).unwrap(), "server should start empty");
        assert!(probe_server(&url, "falscher-schluessel-123").is_err());
        let d1 = run(job("pc1", snap(vec![host(1, "pve", "pve")]), None)).0.unwrap();
        assert!(d1.wrote);
        assert_eq!(stamp_rev(&d1.stamp), 1);
        // Something waits for news from revision 1 …
        let w = spawn_watch(url.clone(), token.clone(), 1, egui::Context::default());
        let d2 = run(job("mac", snap(vec![host(2, "docker", "docker")]), None)).0.unwrap();
        assert_eq!(d2.merged.hosts.len(), 2);
        assert_eq!(d2.keys.len(), 2);
        assert_eq!(d2.server_devices.as_ref().unwrap().len(), 2);
        // … and hears about revision 2 right away.
        let started = std::time::Instant::now();
        while w.latest.load(Ordering::Relaxed) < 2 && started.elapsed().as_secs() < 10 {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(w.latest.load(Ordering::Relaxed), 2);
        w.stop.store(true, Ordering::Relaxed);
        // pc1 was offline meanwhile and changed something; it still merges cleanly.
        let mut offline_edit = d1.merged.clone();
        offline_edit.hosts[0].label = "pve (offline geändert)".into();
        let d3 = run(job("pc1", offline_edit, Some(d1.merged.clone()))).0.unwrap();
        let labels: Vec<&str> = d3.merged.hosts.iter().map(|h| h.label.as_str()).collect();
        assert!(labels.contains(&"pve (offline geändert)") && labels.contains(&"docker"), "{labels:?}");
        // A stale write is refused by the server (409) instead of overwriting.
        assert!(matches!(write_remote(&target, &server_stamp(1), "{\"format\":\"ssh-commander-export\"}", "x"), Ok(Written::Conflict)));
        // Unreachable server: a clear message, nothing lost locally.
        let gone = Target::Server { url: "http://127.0.0.1:9".into(), token: token.clone() };
        let mut j = job("pc1", d3.merged.clone(), Some(d3.merged.clone()));
        j.target = gone;
        let err = run(j).0.err().unwrap();
        assert!(err.contains("nicht erreichbar"), "{err}");
    }
}
