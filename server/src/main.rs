//! The sync server of Remotes! Commander ("Speicherpunkt"), once called SSH Commander
//! Sync. The name in its answers ("SSH Commander Sync") and the file format
//! ("ssh-commander-export") stay as they are: every device checks them.
//!
//! Keeps one encrypted data file for all registered devices. The file is
//! encrypted on the devices (AES-256-GCM, see EXPORT-FORMAT.md); this server
//! never sees the password or the contents, it only stores and hands out the
//! envelope, counts revisions and wakes waiting devices when something changes.
//!
//! One state = the data of a revision plus meta.json naming that revision. The data
//! is written first, under its revision's own name (history/rev-N.sshc, never changed
//! afterwards); only then meta.json says "the state is N". A reader takes the revision
//! from meta.json and reads exactly that revision's file, so it can never pair a
//! revision with other data; a crash between the two writes leaves the old state in
//! force. If saving fails the device is told so and the revision does not move. At
//! start a missing or broken current revision falls back to the newest good one.
//!
//! Settings (environment):
//!   SSHC_TOKEN_FILE  file holding the access token every device must send – a Docker
//!                    secret, readable by the service only. Preferred: the token then
//!                    stands in no environment, no `docker inspect` and no .env file.
//!   SSHC_TOKEN       the access token itself (the older way; one of the two is required)
//!   SSHC_DATA    folder for the data (default /data)
//!   SSHC_PORT    port (default 8787)
//!   SSHC_BIND    address to listen on (default 0.0.0.0; 127.0.0.1 for a local test)
//!   SSHC_KEEP    how many old revisions to keep (default 30)
//!
//! API (JSON, header "Authorization: Bearer <token>"):
//!   GET    /health                      no token needed
//!   GET    /api/v1/state                revision, last change, devices
//!   GET    /api/v1/vault                {revision, updated, writer, data}
//!   PUT    /api/v1/vault                {base_revision, device_id, data} → {revision} | 409
//!   GET    /api/v1/wait?since=N         waits up to 25 s for a revision other than N
//!   POST   /api/v1/devices              {id, name, platform, app_version} → {devices}
//!   DELETE /api/v1/devices/<id>

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tiny_http::{Header, Method, Request, Response, Server};

const MAX_BODY: u64 = 64 * 1024 * 1024;
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Device {
    id: String,
    name: String,
    platform: String,
    app_version: String,
    registered: u64,
    last_seen: u64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Meta {
    revision: u64,
    updated: u64,
    writer: String,
    devices: Vec<Device>,
}

struct State {
    dir: PathBuf,
    token: String,
    keep: usize,
    meta: Mutex<Meta>,
    changed: Condvar,
}

#[derive(Deserialize)]
struct PutBody {
    base_revision: u64,
    #[serde(default)]
    device_id: String,
    data: String,
}

#[derive(Deserialize)]
struct DeviceBody {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    platform: String,
    #[serde(default)]
    app_version: String,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn log(msg: &str) {
    println!("[{}] {msg}", now());
}

/// Writes through a temporary file so a reader never sees half a file.
fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

/// What a device gets for an upload.
#[derive(Debug, PartialEq)]
enum Put {
    Stored(u64),
    /// Someone else wrote meanwhile; the revision in force.
    Conflict(u64),
    Failed(String),
}

/// Only what looks like an encrypted SSH Commander file is kept.
fn looks_encrypted(data: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(data)
        .ok()
        .and_then(|v| v.get("format").and_then(|f| f.as_str()).map(|f| f == "ssh-commander-export"))
        .unwrap_or(false)
}

fn rev_path(dir: &Path, revision: u64) -> PathBuf {
    dir.join("history").join(format!("rev-{revision:08}.sshc"))
}

/// The revisions that have a file, oldest first.
fn revisions_on_disk(dir: &Path) -> Vec<u64> {
    let mut revs: Vec<u64> = std::fs::read_dir(dir.join("history"))
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().to_string_lossy().strip_prefix("rev-")?.strip_suffix(".sshc")?.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    revs.sort_unstable();
    revs
}

/// Brings meta.json and the data files into agreement when the server starts.
/// Returns the meta to run with and what was done, for the log.
fn recover(dir: &Path, mut meta: Meta) -> (Meta, Vec<String>) {
    let mut notes = Vec::new();
    let _ = std::fs::create_dir_all(dir.join("history"));
    // A data file newer than meta.json knows: an upload that died before it counted.
    for r in revisions_on_disk(dir).into_iter().filter(|r| *r > meta.revision) {
        let _ = std::fs::remove_file(rev_path(dir, r));
        notes.push(format!("Unvollständiger Schreibvorgang für Stand {r} verworfen – Stand {} gilt weiter", meta.revision));
    }
    if meta.revision == 0 {
        return (meta, notes);
    }
    let good = |r: u64| std::fs::read_to_string(rev_path(dir, r)).map(|d| looks_encrypted(&d)).unwrap_or(false);
    if good(meta.revision) {
        return (meta, notes);
    }
    // Before this version the current data lived in vault.sshc: take it over once.
    if let Ok(old) = std::fs::read_to_string(dir.join("vault.sshc")) {
        if looks_encrypted(&old) && write_atomic(&rev_path(dir, meta.revision), old.as_bytes()).is_ok() {
            notes.push(format!("Stand {} aus vault.sshc übernommen", meta.revision));
            return (meta, notes);
        }
    }
    // The current revision's data is missing or broken: the newest good one counts.
    let fallback = revisions_on_disk(dir).into_iter().rev().find(|r| good(*r)).unwrap_or(0);
    notes.push(format!("Stand {} fehlt oder ist beschädigt – zurück auf den letzten gültigen Stand {fallback}", meta.revision));
    // What lies above the fallback is kept for a look, under a name that isn't a revision.
    for r in revisions_on_disk(dir).into_iter().filter(|r| *r > fallback) {
        let from = rev_path(dir, r);
        let _ = std::fs::rename(&from, from.with_extension("beschaedigt"));
    }
    meta.revision = fallback;
    meta.updated = now();
    meta.writer = String::new();
    let _ = serde_json::to_vec_pretty(&meta).map(|t| write_atomic(&dir.join("meta.json"), &t));
    (meta, notes)
}

impl State {
    fn save_meta(&self, meta: &Meta) -> Result<(), String> {
        let text = serde_json::to_vec_pretty(meta).map_err(|e| e.to_string())?;
        write_atomic(&self.dir.join("meta.json"), &text).map_err(|e| {
            log(&format!("meta.json konnte nicht geschrieben werden: {e}"));
            format!("Speichern fehlgeschlagen: {e}")
        })
    }

    /// The data of a revision.
    fn load(&self, revision: u64) -> Option<String> {
        std::fs::read_to_string(rev_path(&self.dir, revision)).ok()
    }

    /// Stores `data` as the next state, if the device built on the one in force.
    /// `m` is the locked meta; it only changes when both writes succeeded.
    fn put(&self, m: &mut Meta, base_revision: u64, device_id: &str, data: &str) -> Put {
        if base_revision != m.revision {
            return Put::Conflict(m.revision);
        }
        let rev = m.revision + 1;
        let _ = std::fs::create_dir_all(self.dir.join("history"));
        if let Err(e) = write_atomic(&rev_path(&self.dir, rev), data.as_bytes()) {
            return Put::Failed(format!("Speichern fehlgeschlagen: {e}"));
        }
        let mut next = m.clone();
        next.revision = rev;
        next.updated = now();
        next.writer = device_id.to_string();
        if let Some(d) = next.devices.iter_mut().find(|d| d.id == device_id) {
            d.last_seen = next.updated;
        }
        if let Err(e) = self.save_meta(&next) {
            // Not a state: the data file without its meta.json is taken away again.
            let _ = std::fs::remove_file(rev_path(&self.dir, rev));
            return Put::Failed(e);
        }
        *m = next;
        // A copy where earlier versions of this server look, so going back to one works.
        let _ = write_atomic(&self.dir.join("vault.sshc"), data.as_bytes());
        // Old revisions go; the one in force is the newest and always stays.
        let revs = revisions_on_disk(&self.dir);
        let keep = self.keep.max(1);
        for r in revs.iter().take(revs.len().saturating_sub(keep)) {
            let _ = std::fs::remove_file(rev_path(&self.dir, *r));
        }
        Put::Stored(rev)
    }
}

fn constant_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn json(status: u16, value: serde_json::Value) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = serde_json::to_vec(&value).unwrap_or_default();
    Response::from_data(body)
        .with_status_code(status)
        .with_header(Header::from_bytes("Content-Type", "application/json; charset=utf-8").unwrap())
        .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap())
}

fn error(status: u16, text: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    json(status, serde_json::json!({ "error": text }))
}

/// How long the answer to a wrong key takes, and how many of them wait at once.
const WRONG_WAIT: Duration = Duration::from_millis(1500);
const WRONG_AT_ONCE: usize = 8;
/// Requests served at once; every device waiting for a change holds one open.
const AT_ONCE: usize = 128;
static WRONG: AtomicUsize = AtomicUsize::new(0);
static OPEN: AtomicUsize = AtomicUsize::new(0);

/// One more of something, until it goes out of scope.
struct Counted {
    of: &'static AtomicUsize,
    number: usize,
}

impl Counted {
    fn new(of: &'static AtomicUsize) -> Counted {
        Counted { of, number: of.fetch_add(1, Ordering::SeqCst) + 1 }
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.of.fetch_sub(1, Ordering::SeqCst);
    }
}

fn authorized(state: &State, req: &Request) -> bool {
    req.headers().iter().any(|h| {
        let field = h.field.as_str().as_str();
        let value = h.value.as_str();
        (field.eq_ignore_ascii_case("authorization")
            && value.strip_prefix("Bearer ").is_some_and(|t| constant_eq(t.trim(), &state.token)))
            || (field.eq_ignore_ascii_case("x-sshc-token") && constant_eq(value.trim(), &state.token))
    })
}

fn read_body(req: &mut Request) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    req.as_reader()
        .take(MAX_BODY + 1)
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    if body.len() as u64 > MAX_BODY {
        return Err("Daten zu groß".into());
    }
    Ok(body)
}

fn query(url: &str, key: &str) -> Option<String> {
    let q = url.split_once('?')?.1;
    q.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| v.to_string())
    })
}

fn handle(state: &State, mut req: Request) {
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("").trim_end_matches('/').to_string();
    let method = req.method().clone();

    if path == "/health" || path.is_empty() {
        let _ = req.respond(json(200, serde_json::json!({ "ok": true, "name": "SSH Commander Sync", "version": VERSION })));
        return;
    }
    if !authorized(state, &req) {
        // Trying keys out is slow: each wrong one waits, and only a few wait at a time.
        // Devices with the right key are not held up by it.
        let waiting = Counted::new(&WRONG);
        if waiting.number > WRONG_AT_ONCE {
            let _ = req.respond(error(429, "Zu viele Anfragen mit falschem Zugangsschlüssel"));
            return;
        }
        std::thread::sleep(WRONG_WAIT);
        let _ = req.respond(error(401, "Zugangsschlüssel fehlt oder ist falsch"));
        return;
    }

    let response = match (method, path.as_str()) {
        (Method::Get, "/api/v1/state") => {
            let m = state.meta.lock().unwrap().clone();
            json(200, serde_json::json!({ "revision": m.revision, "updated": m.updated, "writer": m.writer, "devices": m.devices }))
        }
        (Method::Get, "/api/v1/vault") => {
            // Revision and data are one state: the file read is the one of exactly
            // the revision reported (it never changes once written).
            let m = state.meta.lock().unwrap().clone();
            match state.load(m.revision) {
                Some(data) if m.revision > 0 => json(
                    200,
                    serde_json::json!({ "revision": m.revision, "updated": m.updated, "writer": m.writer, "data": data }),
                ),
                None if m.revision > 0 => error(500, "Der gespeicherte Stand ist nicht lesbar"),
                _ => json(404, serde_json::json!({ "revision": 0, "error": "Noch keine Daten gespeichert" })),
            }
        }
        (Method::Put, "/api/v1/vault") => match read_body(&mut req) {
            Err(e) => error(413, &e),
            Ok(body) => match serde_json::from_slice::<PutBody>(&body) {
                Err(_) => error(400, "Ungültige Anfrage"),
                Ok(put) => {
                    if !looks_encrypted(&put.data) {
                        error(400, "Das sind keine verschlüsselten SSH-Commander-Daten")
                    } else {
                        let mut m = state.meta.lock().unwrap();
                        let result = state.put(&mut m, put.base_revision, &put.device_id, &put.data);
                        drop(m);
                        match result {
                            Put::Conflict(rev) => json(409, serde_json::json!({ "revision": rev, "error": "Inzwischen geändert" })),
                            // The device learns that nothing was stored and tries again.
                            Put::Failed(e) => error(500, &e),
                            Put::Stored(rev) => {
                                state.changed.notify_all();
                                log(&format!("Stand {rev} von Gerät {}", put.device_id));
                                json(200, serde_json::json!({ "revision": rev }))
                            }
                        }
                    }
                }
            },
        },
        (Method::Get, "/api/v1/wait") => {
            let since: u64 = query(&url, "since").and_then(|s| s.parse().ok()).unwrap_or(0);
            let secs: u64 = query(&url, "timeout").and_then(|s| s.parse().ok()).unwrap_or(25).clamp(1, 55);
            let m = state.meta.lock().unwrap();
            let (m, _) = state
                .changed
                .wait_timeout_while(m, Duration::from_secs(secs), |m| m.revision == since)
                .unwrap();
            json(200, serde_json::json!({ "revision": m.revision, "updated": m.updated, "writer": m.writer }))
        }
        (Method::Post, "/api/v1/devices") => match read_body(&mut req).ok().and_then(|b| serde_json::from_slice::<DeviceBody>(&b).ok()) {
            None => error(400, "Ungültige Anfrage"),
            Some(d) if d.id.trim().is_empty() => error(400, "Geräte-ID fehlt"),
            Some(d) => {
                let mut guard = state.meta.lock().unwrap();
                let mut m = guard.clone();
                let t = now();
                match m.devices.iter_mut().find(|x| x.id == d.id) {
                    Some(x) => {
                        x.name = d.name;
                        x.platform = d.platform;
                        x.app_version = d.app_version;
                        x.last_seen = t;
                    }
                    None => {
                        log(&format!("Neues Gerät registriert: {} ({})", d.name, d.platform));
                        m.devices.push(Device {
                            id: d.id,
                            name: d.name,
                            platform: d.platform,
                            app_version: d.app_version,
                            registered: t,
                            last_seen: t,
                        });
                    }
                }
                match state.save_meta(&m) {
                    Ok(()) => {
                        *guard = m;
                        json(200, serde_json::json!({ "revision": guard.revision, "devices": guard.devices }))
                    }
                    Err(e) => error(500, &e),
                }
            }
        },
        (Method::Delete, p) if p.starts_with("/api/v1/devices/") => {
            let id = &p["/api/v1/devices/".len()..];
            let mut guard = state.meta.lock().unwrap();
            let mut m = guard.clone();
            let before = m.devices.len();
            m.devices.retain(|d| d.id != id);
            let removed = before != m.devices.len();
            match state.save_meta(&m) {
                Ok(()) => {
                    *guard = m;
                    json(if removed { 200 } else { 404 }, serde_json::json!({ "devices": guard.devices }))
                }
                Err(e) => error(500, &e),
            }
        }
        _ => error(404, "Unbekannte Adresse"),
    };
    let _ = req.respond(response);
}

/// The access token: from the file `SSHC_TOKEN_FILE` names, else from `SSHC_TOKEN`.
/// A file that is named but can't be used ends the start – falling back to the
/// environment would quietly keep an old token in force after a renewal.
fn read_token(file: Option<&str>, env: Option<&str>) -> Result<(String, &'static str), String> {
    let long_enough = |t: &str, from: &str| {
        if t.len() < 16 { Err(format!("{from} ist kürzer als 16 Zeichen. Bitte einen langen Zugangsschlüssel setzen.")) } else { Ok(t.to_string()) }
    };
    match (file.map(str::trim).filter(|f| !f.is_empty()), env.map(str::trim).filter(|t| !t.is_empty())) {
        (Some(path), _) => {
            let text = std::fs::read_to_string(path).map_err(|e| format!("SSHC_TOKEN_FILE ({path}) nicht lesbar: {e}"))?;
            long_enough(text.trim(), "Der Zugangsschlüssel in SSHC_TOKEN_FILE").map(|t| (t, "Datei"))
        }
        (None, Some(t)) => long_enough(t, "SSHC_TOKEN").map(|t| (t, "Umgebung")),
        (None, None) => Err("Kein Zugangsschlüssel: SSHC_TOKEN_FILE (Datei, empfohlen) oder SSHC_TOKEN setzen.".into()),
    }
}

fn main() {
    let (token, token_from) = match read_token(std::env::var("SSHC_TOKEN_FILE").ok().as_deref(), std::env::var("SSHC_TOKEN").ok().as_deref()) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let dir = PathBuf::from(std::env::var("SSHC_DATA").unwrap_or_else(|_| "/data".into()));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("Datenordner {} nicht nutzbar: {e}", dir.display());
        std::process::exit(2);
    }
    let port: u16 = std::env::var("SSHC_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8787);
    let keep: usize = std::env::var("SSHC_KEEP").ok().and_then(|k| k.parse().ok()).unwrap_or(30);
    let meta: Meta = std::fs::read(dir.join("meta.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let (meta, notes) = recover(&dir, meta);
    for n in notes {
        log(&n);
    }

    let state = Arc::new(State { dir, token, keep, meta: Mutex::new(meta), changed: Condvar::new() });
    let bind = std::env::var("SSHC_BIND").unwrap_or_else(|_| "0.0.0.0".into());
    let server = match Server::http((bind.as_str(), port)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Port {port} nicht verfügbar: {e}");
            std::process::exit(2);
        }
    };
    {
        let m = state.meta.lock().unwrap();
        log(&format!(
            "Remotes! Commander Sync-Server {VERSION} auf Port {port}, Zugangsschlüssel aus {token_from}, Daten in {}, Stand {}, {} Geräte",
            state.dir.display(),
            m.revision,
            m.devices.len()
        ));
    }
    for req in server.incoming_requests() {
        let st = state.clone();
        let open = Counted::new(&OPEN);
        if open.number > AT_ONCE {
            let _ = req.respond(error(503, "Zu viele Anfragen auf einmal – bitte gleich noch einmal versuchen"));
            continue;
        }
        // Waiting devices hold their request open, so each one gets its own thread.
        std::thread::spawn(move || {
            let _open = open;
            handle(&st, req);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str) -> State {
        let dir = std::env::temp_dir().join(format!("sshc-server-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        State { dir, token: "x".repeat(32), keep: 3, meta: Mutex::new(Meta::default()), changed: Condvar::new() }
    }

    fn file(n: u32) -> String {
        format!(r#"{{"format":"ssh-commander-export","data":"stand-{n}"}}"#)
    }

    #[test]
    fn the_token_comes_from_the_file_first() {
        let dir = std::env::temp_dir().join(format!("sshc-server-token-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("token");
        std::fs::write(&file, format!("{}\n", "f".repeat(40))).unwrap();
        let path = file.to_string_lossy().into_owned();
        // The file wins, its line end doesn't count.
        assert_eq!(read_token(Some(&path), Some(&"e".repeat(40))).unwrap(), ("f".repeat(40), "Datei"));
        assert_eq!(read_token(None, Some(&"e".repeat(40))).unwrap(), ("e".repeat(40), "Umgebung"));
        assert_eq!(read_token(Some("  "), Some(&"e".repeat(40))).unwrap().1, "Umgebung");
        // A named file that can't be used ends the start, even with a token in the environment.
        assert!(read_token(Some(&dir.join("fehlt").to_string_lossy()), Some(&"e".repeat(40))).unwrap_err().contains("nicht lesbar"));
        std::fs::write(&file, "kurz").unwrap();
        assert!(read_token(Some(&path), Some(&"e".repeat(40))).unwrap_err().contains("kürzer als 16"));
        assert!(read_token(None, Some("kurz")).is_err());
        assert!(read_token(None, None).unwrap_err().contains("SSHC_TOKEN_FILE"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// As after a restart: meta.json from disk, then `recover`.
    fn restart(st: &State) -> (Meta, Vec<String>) {
        let meta: Meta = std::fs::read(st.dir.join("meta.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        recover(&st.dir, meta)
    }

    #[test]
    fn revision_and_data_are_one_state() {
        let st = state("paar");
        let mut m = st.meta.lock().unwrap();
        assert_eq!(st.put(&mut m, 0, "pc", &file(1)), Put::Stored(1));
        assert_eq!(st.put(&mut m, 1, "pc", &file(2)), Put::Stored(2));
        // Built on an old state: refused, nothing changes.
        assert_eq!(st.put(&mut m, 1, "ipad", &file(99)), Put::Conflict(2));
        assert_eq!(st.load(m.revision).unwrap(), file(2));
        // What a reader that took revision 1 a moment ago gets is still revision 1's data.
        assert_eq!(st.load(1).unwrap(), file(1));
        // After a restart the same state is back.
        let (meta, notes) = restart(&st);
        assert_eq!((meta.revision, notes.len()), (2, 0));
        let _ = std::fs::remove_dir_all(&st.dir);
    }

    #[test]
    fn a_failed_save_is_reported_and_changes_nothing() {
        let st = state("fehler");
        let mut m = st.meta.lock().unwrap();
        assert_eq!(st.put(&mut m, 0, "pc", &file(1)), Put::Stored(1));
        // meta.json can't be replaced (a folder sits where its temporary file goes).
        std::fs::create_dir_all(st.dir.join("meta.tmp").join("x")).unwrap();
        let r = st.put(&mut m, 1, "pc", &file(2));
        assert!(matches!(r, Put::Failed(_)), "{r:?}");
        assert_eq!(m.revision, 1);
        assert_eq!(st.load(1).unwrap(), file(1));
        assert!(st.load(2).is_none(), "no data file without its meta.json");
        let (meta, _) = restart(&st);
        assert_eq!(meta.revision, 1);
        // Once saving works again the same upload goes through.
        std::fs::remove_dir_all(st.dir.join("meta.tmp")).unwrap();
        assert_eq!(st.put(&mut m, 1, "pc", &file(2)), Put::Stored(2));
        let _ = std::fs::remove_dir_all(&st.dir);
    }

    #[test]
    fn a_write_that_died_halfway_is_dropped_at_start() {
        let st = state("halb");
        let mut m = st.meta.lock().unwrap();
        assert_eq!(st.put(&mut m, 0, "pc", &file(1)), Put::Stored(1));
        // The data of revision 2 reached the disk, meta.json didn't (power cut).
        std::fs::write(rev_path(&st.dir, 2), file(2)).unwrap();
        let (meta, notes) = restart(&st);
        assert_eq!(meta.revision, 1);
        assert!(notes[0].contains("Unvollständiger Schreibvorgang"), "{notes:?}");
        assert!(!rev_path(&st.dir, 2).exists());
        assert_eq!(st.load(1).unwrap(), file(1));
        let _ = std::fs::remove_dir_all(&st.dir);
    }

    #[test]
    fn a_broken_current_state_falls_back_to_the_last_good_one() {
        let st = state("kaputt");
        let mut m = st.meta.lock().unwrap();
        for n in 1..=3 {
            assert_eq!(st.put(&mut m, n - 1, "pc", &file(n as u32)), Put::Stored(n));
        }
        // Revision 3's file is damaged, and the copy for older servers is gone too.
        std::fs::write(rev_path(&st.dir, 3), "abgeschnitten").unwrap();
        std::fs::remove_file(st.dir.join("vault.sshc")).unwrap();
        let (meta, notes) = restart(&st);
        assert_eq!(meta.revision, 2);
        assert!(notes[0].contains("zurück auf den letzten gültigen Stand 2"), "{notes:?}");
        assert_eq!(st.load(meta.revision).unwrap(), file(2));
        // A device that still builds on 3 gets a conflict and merges again.
        let mut m2 = meta.clone();
        assert_eq!(st.put(&mut m2, 3, "pc", &file(4)), Put::Conflict(2));
        // The fallback was written down: the next start agrees without notes.
        assert_eq!(restart(&st).1.len(), 0);
        let _ = std::fs::remove_dir_all(&st.dir);
    }

    #[test]
    fn the_data_of_an_older_server_version_is_taken_over() {
        let st = state("alt");
        // Layout of 1.3/1.4: meta.json with the revision, the data in vault.sshc, an
        // old history without the current revision.
        std::fs::write(st.dir.join("meta.json"), r#"{"revision":5,"updated":1,"writer":"pc","devices":[{"id":"pc","name":"PC"}]}"#).unwrap();
        std::fs::write(st.dir.join("vault.sshc"), file(5)).unwrap();
        let (meta, notes) = restart(&st);
        assert_eq!(meta.revision, 5);
        assert_eq!(meta.devices.len(), 1);
        assert!(notes[0].contains("aus vault.sshc übernommen"), "{notes:?}");
        assert_eq!(st.load(5).unwrap(), file(5));
        let _ = std::fs::remove_dir_all(&st.dir);
    }

    #[test]
    fn old_revisions_go_but_never_the_one_in_force() {
        let st = state("alt-weg");
        let mut m = st.meta.lock().unwrap();
        for n in 1..=6 {
            assert_eq!(st.put(&mut m, n - 1, "pc", &file(n as u32)), Put::Stored(n));
        }
        assert_eq!(revisions_on_disk(&st.dir), vec![4, 5, 6]);
        assert_eq!(st.load(m.revision).unwrap(), file(6));
        // The copy for older server versions follows.
        assert_eq!(std::fs::read_to_string(st.dir.join("vault.sshc")).unwrap(), file(6));
        let _ = std::fs::remove_dir_all(&st.dir);
    }

    #[test]
    fn what_is_counted_is_given_back() {
        static N: AtomicUsize = AtomicUsize::new(0);
        let a = Counted::new(&N);
        let b = Counted::new(&N);
        assert_eq!((a.number, b.number), (1, 2));
        drop(a);
        assert_eq!(Counted::new(&N).number, 2);
        drop(b);
        assert_eq!(N.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn only_encrypted_files_are_kept() {
        assert!(looks_encrypted(&file(1)));
        assert!(!looks_encrypted(r#"{"hosts":[]}"#));
        assert!(!looks_encrypted("kein json"));
    }
}
