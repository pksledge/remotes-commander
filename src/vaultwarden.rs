//! Passwords from Vaultwarden: a host names an entry, the password is fetched when a
//! connection is opened. Speaks the Bitwarden protocol itself (no `bw` needed): signs in
//! with e-mail and master password, takes the encrypted entries (/api/sync) and opens
//! them here.
//!
//! What stays where: server and e-mail in `vaultwarden.json` on this device; the master
//! password only if the person wants it kept, in the system's password store (secrets.rs).
//! The entries and the key live in memory until the app is locked or closed. Nothing of
//! it is synced – a host carries only the entry's name.
//!
//! The way of the keys (Bitwarden Security Whitepaper): master password → master key
//! (PBKDF2 or Argon2id, salt: the e-mail) → stretched (HKDF-Expand) → opens the account
//! key → opens entries, and the RSA key that opens the keys of organisations.

use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cose;
use crate::model::Host;

// ── Keys ────────────────────────────────────────────────────────────────

#[derive(Clone, PartialEq)]
pub enum Key {
    /// An AES key and the key of the check sum.
    Pair { enc: [u8; 32], mac: [u8; 32] },
    /// The one key of newer accounts and entries (cose.rs).
    Cose(cose::Key),
}

impl Key {
    fn from(b: &[u8]) -> Option<Key> {
        match b.len() {
            64 => Some(Key::Pair { enc: b[..32].try_into().unwrap(), mac: b[32..].try_into().unwrap() }),
            _ => cose::Key::read(b).map(Key::Cose),
        }
    }
}

/// How the master key is made of the master password; the server says it per account.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kdf {
    Pbkdf2 { rounds: u32 },
    Argon2id { rounds: u32, mib: u32, lanes: u32 },
}

impl Kdf {
    fn read(v: &Value) -> Result<Kdf, String> {
        let n = |k: &str, standard: u32| get(v, k).as_u64().map_or(standard, |n| n.min(u32::MAX as u64) as u32);
        // A server could otherwise ask for a key that is made in one round, or for all memory.
        let bad = || t!("Der Server nennt unzulässige Werte für den Schlüssel", "The server names inadmissible values for the key").to_string();
        match get(v, "kdf").as_u64().unwrap_or(0) {
            0 => {
                let rounds = n("kdfIterations", 600_000);
                if !(5_000..=10_000_000).contains(&rounds) {
                    Err(bad())
                } else if rounds < 100_000 && !crate::safety::now().weak_vault_ok {
                    Err(tf!("Das Konto schützt sein Master-Kennwort nur mit {rounds} Runden. Bitte im Web-Tresor unter Einstellungen › Sicherheit › Schlüssel mindestens 600.000 einstellen. Zulassen lässt es sich unter „Sicherheit und Freigaben“.", "The account protects its master password with only {rounds} rounds. Please set at least 600,000 in the web vault under Settings › Security › Keys. It can be allowed under “Security and sharing”."))
                } else {
                    Ok(Kdf::Pbkdf2 { rounds })
                }
            }
            1 => {
                let (rounds, mib, lanes) = (n("kdfIterations", 3), n("kdfMemory", 64), n("kdfParallelism", 4));
                // The same limits as on iPhone and iPad: a single pass needs more memory.
                let weak = mib < if rounds < 2 { 46 } else { 16 };
                if !((1..=20).contains(&rounds) && (15..=1024).contains(&mib) && (1..=16).contains(&lanes)) {
                    Err(bad())
                } else if weak && !crate::safety::now().weak_vault_ok {
                    Err(tf!("Das Konto schützt sein Master-Kennwort nur schwach (Argon2 mit {mib} MiB, Runden: {rounds}). Bitte im Web-Tresor unter Einstellungen › Sicherheit › Schlüssel erhöhen. Zulassen lässt es sich unter „Sicherheit und Freigaben“.", "The account protects its master password only weakly (Argon2 with {mib} MiB, rounds: {rounds}). Please raise it in the web vault under Settings › Security › Keys. It can be allowed under “Security and sharing”."))
                } else {
                    Ok(Kdf::Argon2id { rounds, mib, lanes })
                }
            }
            _ => Err(bad()),
        }
    }

    pub fn master_key(self, password: &str, email: &str) -> Result<[u8; 32], String> {
        let email = email.trim().to_lowercase();
        match self {
            Kdf::Pbkdf2 { rounds } => Ok(pbkdf2_32(password.as_bytes(), email.as_bytes(), rounds)),
            Kdf::Argon2id { rounds, mib, lanes } => {
                use sha2::Digest;
                crate::crypto::derive_argon2(password, &sha2::Sha256::digest(email.as_bytes()), mib * 1024, rounds, lanes)
            }
        }
    }
}

fn pbkdf2_32(password: &[u8], salt: &[u8], rounds: u32) -> [u8; 32] {
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password, salt, rounds, &mut out);
    out
}

fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    use hmac::{Hmac, KeyInit, Mac};
    let mut m = Hmac::<sha2::Sha256>::new_from_slice(key).expect("any length");
    parts.iter().for_each(|p| m.update(p));
    m.finalize().into_bytes().into()
}

/// What the server gets instead of the master password.
pub fn password_hash(master: &[u8; 32], password: &str) -> String {
    STANDARD.encode(pbkdf2_32(master, password.as_bytes(), 1))
}

/// HKDF-Expand for one block each: the key that opens the account key.
pub fn stretch(master: &[u8; 32]) -> Key {
    Key::Pair { enc: hmac(master, &[b"enc", &[1]]), mac: hmac(master, &[b"mac", &[1]]) }
}

/// Opens "2.iv|data|sum" (AES-256-CBC, HMAC-SHA256) or "7.data" (cose.rs), whichever the
/// key is for. The older kind without a check sum is not taken: nobody could tell whether
/// it was changed.
pub fn open(text: &str, key: &Key) -> Option<Vec<u8>> {
    use aes::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
    let (enc, mac) = match key {
        Key::Pair { enc, mac } => (enc, mac),
        Key::Cose(k) => return cose::open(&STANDARD.decode(text.strip_prefix("7.")?).ok()?, k),
    };
    let mut parts = text.strip_prefix("2.")?.split('|');
    let (iv, data, sum) = (STANDARD.decode(parts.next()?).ok()?, STANDARD.decode(parts.next()?).ok()?, STANDARD.decode(parts.next()?).ok()?);
    let ours = hmac(mac, &[&iv, &data]);
    if iv.len() != 16 || sum.len() != 32 || ours.iter().zip(&sum).fold(0, |d, (a, b)| d | (a ^ b)) != 0 {
        return None;
    }
    cbc::Decryptor::<aes::Aes256>::new_from_slices(enc, &iv).ok()?.decrypt_padded_vec::<Pkcs7>(&data).ok()
}

/// Closes something the way `open` opens it: for the pictures and the tests only, the
/// app never writes into the vault.
fn seal(plain: &[u8], key: &Key) -> String {
    use aes::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
    let Key::Pair { enc, mac } = key else { return String::new() };
    let iv = [7u8; 16];
    let data = cbc::Encryptor::<aes::Aes256>::new_from_slices(enc, &iv).unwrap().encrypt_padded_vec::<Pkcs7>(plain);
    let sum = hmac(mac, &[&iv, &data]);
    format!("2.{}|{}|{}", STANDARD.encode(iv), STANDARD.encode(data), STANDARD.encode(sum))
}

fn open_text(v: &Value, key: &Key) -> Option<String> {
    String::from_utf8(open(v.as_str()?, key)?).ok()
}

/// Opens "4.data" (RSA-OAEP with SHA-1) or "3.data" (SHA-256): the key of an organisation.
fn open_rsa(text: &str, private: &rsa::RsaPrivateKey) -> Option<Vec<u8>> {
    let (kind, data) = text.split_once('.')?;
    let data = STANDARD.decode(data.split('|').next()?).ok()?;
    match kind {
        "4" => private.decrypt(rsa::Oaep::<sha1::Sha1>::new(), &data).ok(),
        "3" => private.decrypt(rsa::Oaep::<sha2::Sha256>::new(), &data).ok(),
        _ => None,
    }
}

// ── Entries ─────────────────────────────────────────────────────────────

/// An entry: its name is open, the rest is opened when it is needed.
#[derive(Clone)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub user: String,
    key: Key,
    closed: Closed,
}

/// What an entry keeps closed, as the server sent it.
#[derive(Clone)]
enum Closed {
    /// The password of a login; the hidden fields, name and closed value.
    Fields { password: Option<String>, hidden: Vec<(String, String)> },
    /// Newer entries are one closed piece.
    Whole(String),
}

/// What is in such a piece, as far as it is needed here.
struct Inside {
    name: String,
    user: String,
    password: Option<String>,
    hidden: Vec<(String, String)>,
}

impl Inside {
    /// {"format_version", "wrapped_cek", "envelope"}: the entry's key opens the one key of
    /// this piece, and that opens it.
    fn open(whole: &str, key: &Key) -> Option<Inside> {
        let v: Value = serde_json::from_str(whole).ok()?;
        if v["format_version"].as_u64() != Some(1) {
            return None;
        }
        let Key::Cose(own) = Key::from(&open(v["wrapped_cek"].as_str()?, key)?)? else { return None };
        let c = cose::open_entry(&STANDARD.decode(v["envelope"].as_str()?).ok()?, &own)?;
        let text = |c: &cose::Cbor| c.text().map(str::to_string);
        let login = Some(c.get("typeData")).filter(|d| d.get("type").text() == Some("login"));
        let hidden = c.get("fields").list().iter().filter(|f| f.get("type").int() == Some(1));
        Some(Inside {
            name: text(c.get("name"))?,
            user: login.and_then(|l| text(l.get("username"))).unwrap_or_default(),
            password: login.and_then(|l| text(l.get("password"))),
            hidden: hidden.filter_map(|f| Some((text(f.get("name")).unwrap_or_default(), text(f.get("value"))?))).collect(),
        })
    }
}

impl Entry {
    /// The password of a login; otherwise the hidden field that is meant: one of the usual
    /// names, or the only one there is.
    pub fn password(&self) -> Option<String> {
        let text = |c: &str| open(c, &self.key).and_then(|b| String::from_utf8(b).ok());
        let (password, hidden) = match &self.closed {
            Closed::Fields { password, hidden } => (password.as_deref().and_then(text), hidden.iter().map(|(n, c)| (n.clone(), text(c).unwrap_or_default())).collect()),
            Closed::Whole(w) => Inside::open(w, &self.key).map(|i| (i.password, i.hidden))?,
        };
        if let Some(p) = password.filter(|p| !p.is_empty()) {
            return Some(p);
        }
        const USUAL: [&str; 6] = ["wert", "value", "kennwort", "passwort", "password", "secret"];
        let named = hidden.iter().find(|(n, _)| USUAL.contains(&n.trim().to_lowercase().as_str()));
        named.or(if hidden.len() == 1 { hidden.first() } else { None }).map(|(_, p)| p.clone()).filter(|p| !p.is_empty())
    }
}

/// `v[key]`, also where the server still writes the names with a capital first.
fn get<'a>(v: &'a Value, key: &str) -> &'a Value {
    match &v[key] {
        Value::Null => &v[format!("{}{}", key[..1].to_uppercase(), &key[1..])],
        found => found,
    }
}

/// The entries of what /api/sync answered. Those in the bin, and what can't be opened,
/// are left out.
fn read_entries(sync: &Value, account: &Key) -> Vec<Entry> {
    use rsa::pkcs8::DecodePrivateKey;
    let profile = get(sync, "profile");
    let private = get(profile, "privateKey").as_str().and_then(|k| open(k, account)).and_then(|der| rsa::RsaPrivateKey::from_pkcs8_der(&der).ok());
    let mut shared: Vec<(String, Key)> = Vec::new();
    for o in get(profile, "organizations").as_array().into_iter().flatten() {
        let (Some(id), Some(k), Some(p)) = (get(o, "id").as_str(), get(o, "key").as_str(), &private) else { continue };
        if let Some(k) = open_rsa(k, p).and_then(|b| Key::from(&b)) {
            shared.push((id.to_string(), k));
        }
    }
    let mut out: Vec<Entry> = Vec::new();
    for c in get(sync, "ciphers").as_array().into_iter().flatten() {
        if !get(c, "deletedDate").is_null() {
            continue;
        }
        let mut key = match get(c, "organizationId").as_str() {
            Some(o) => match shared.iter().find(|(id, _)| id == o) {
                Some((_, k)) => k.clone(),
                None => continue,
            },
            None => account.clone(),
        };
        // Newer entries have a key of their own.
        if let Some(own) = get(c, "key").as_str() {
            match open(own, &key).and_then(|b| Key::from(&b)) {
                Some(k) => key = k,
                None => continue,
            }
        }
        let id = get(c, "id").as_str().unwrap_or("").to_string();
        if let Some(whole) = get(c, "data").as_str().filter(|d| d.contains("format_version")) {
            if let Some(i) = Inside::open(whole, &key) {
                out.push(Entry { id, name: i.name, user: i.user, key, closed: Closed::Whole(whole.to_string()) });
            }
            continue;
        }
        let Some(name) = open_text(get(c, "name"), &key) else { continue };
        let login = get(c, "login");
        let hidden = get(c, "fields").as_array().into_iter().flatten().filter(|f| get(f, "type").as_u64() == Some(1));
        out.push(Entry {
            id,
            user: open_text(get(login, "username"), &key).unwrap_or_default(),
            closed: Closed::Fields {
                password: get(login, "password").as_str().map(str::to_string),
                hidden: hidden.filter_map(|f| Some((open_text(get(f, "name"), &key).unwrap_or_default(), get(f, "value").as_str()?.to_string()))).collect(),
            },
            name,
            key,
        });
    }
    out.sort_by_key(|e| e.name.to_lowercase());
    out
}

/// Which entry a host means: the name as it is written, or the entry's id.
pub fn find<'a>(entries: &'a [Entry], wanted: &str) -> Result<&'a Entry, String> {
    let w = wanted.trim();
    if let Some(e) = entries.iter().find(|e| e.id.eq_ignore_ascii_case(w)) {
        return Ok(e);
    }
    let low = w.to_lowercase();
    let mut same = entries.iter().filter(|e| e.name.trim().to_lowercase() == low);
    match (same.next(), same.next()) {
        (Some(e), None) => Ok(e),
        (Some(_), Some(_)) => Err(tf!("„{w}“ gibt es in Vaultwarden mehrmals", "“{w}” exists more than once in Vaultwarden")),
        _ => Err(tf!("„{w}“ gibt es in Vaultwarden nicht", "“{w}” does not exist in Vaultwarden")),
    }
}

/// Puts `password` where a host has none of its own. Not RustDesk and TeamViewer: their
/// passwords are other ones than the machine's.
pub fn put(h: &mut Host, password: &str) {
    let key = !h.identity_file.trim().is_empty() && h.identity_file.trim() != "-";
    if h.ssh && h.password.is_empty() && !key {
        h.password = password.to_string();
    }
    if (h.rdp || h.powershell) && h.windows_password.is_empty() {
        h.windows_password = password.to_string();
    }
    if h.vnc && h.vnc_password.is_empty() {
        h.vnc_password = password.to_string();
    }
}

/// The entry has something to add to what the host has itself.
pub fn needed(h: &Host) -> bool {
    if h.vault_item.trim().is_empty() {
        return false;
    }
    let mut with = h.clone();
    put(&mut with, "x");
    with.password != h.password || with.windows_password != h.windows_password || with.vnc_password != h.vnc_password
}

// ── The server ──────────────────────────────────────────────────────────

/// How this device signs in; `vaultwarden.json`.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub server: String,
    pub email: String,
    /// Names this device to the server; made once.
    pub device: String,
    /// The master password is in the system's password store.
    pub kept: bool,
}

impl Account {
    pub fn set_up(&self) -> bool {
        !self.server.trim().is_empty() && !self.email.trim().is_empty()
    }
}

/// Why signing in did not work.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// The account asks for the code of the authenticator app; with a text: the last one was wrong.
    Code(bool),
    Failed(String),
}

impl From<String> for Refused {
    fn from(s: String) -> Refused {
        Refused::Failed(s)
    }
}

/// The address without what a browser puts behind it. Only https – the hash of the master
/// password goes over it; http only on this very machine.
pub fn base_url(server: &str) -> Result<String, String> {
    let s = server.trim().split('#').next().unwrap_or("").trim_end_matches('/');
    let s = if s.contains("://") { s.to_string() } else { format!("https://{s}") };
    let a = crate::http::parse_url(&s)?;
    if !a.tls && !["localhost", "127.0.0.1", "::1"].contains(&a.host.as_str()) {
        return Err(t!("Vaultwarden nur über https:// – sonst ginge die Anmeldung offen über das Netz", "Vaultwarden only via https:// – otherwise the login would cross the network in the open").into());
    }
    Ok(s)
}

enum Send<'a> {
    Get(&'a str),
    Json(Value),
    Form(Vec<(&'a str, String)>),
}

fn ask(base: &str, path: &str, what: Send) -> Result<(u16, Value), String> {
    use ureq::tls::{TlsConfig, TlsProvider};
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(TlsConfig::builder().provider(TlsProvider::Rustls).build())
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(8)))
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into();
    let url = format!("{base}{path}");
    // The server leaves out newer kinds of entries for clients that don't say their version,
    // and lets nobody into an account of the newer form (cose.rs) below this one.
    const VERSION: (&str, &str) = ("Bitwarden-Client-Version", "2026.10.2");
    let sent = match what {
        Send::Get(token) => agent.get(&url).header(VERSION.0, VERSION.1).header("Authorization", format!("Bearer {token}")).call(),
        Send::Json(v) => agent.post(&url).header(VERSION.0, VERSION.1).content_type("application/json").send(v.to_string()),
        Send::Form(f) => agent.post(&url).header(VERSION.0, VERSION.1).send_form(f),
    };
    let mut r = sent.map_err(|e| match crate::http::parse_url(base) {
        Ok(a) => crate::http::tls_error(&a, e),
        Err(why) => why,
    })?;
    let mut body = Vec::new();
    r.body_mut().as_reader().take(64 << 20).read_to_end(&mut body).map_err(|e| tf!("Keine Antwort vom Server: {e}", "No response from server: {e}"))?;
    Ok((r.status().as_u16(), serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

/// What the server said, in its own words where it has some.
fn refusal(status: u16, v: &Value) -> String {
    let own = [&get(v, "errorModel")["message"], &get(v, "errorModel")["Message"], get(v, "message"), &v["error_description"]].into_iter().find_map(|m| m.as_str().filter(|s| !s.is_empty()));
    match (own, status) {
        (Some(m), _) => tf!("Vaultwarden lehnt ab: {m}", "Vaultwarden refuses: {m}"),
        (None, 404) => t!("Unter dieser Adresse antwortet kein Vaultwarden", "No Vaultwarden answers at this address").into(),
        (None, 429) => t!("Zu viele Versuche – Vaultwarden nimmt gerade keine Anmeldung an", "Too many attempts – Vaultwarden is not accepting logins right now").into(),
        _ => tf!("Vaultwarden antwortet mit {status}", "Vaultwarden responds with {status}"),
    }
}

/// An open vault: the entries and what reads them anew.
pub struct Opened {
    pub entries: Vec<Entry>,
    base: String,
    token: String,
    key: Key,
}

pub struct SignIn {
    pub account: Account,
    pub password: String,
    /// The code of the authenticator app, when the server asked for one.
    pub code: Option<String>,
    /// What the server gave this device after an earlier code: no new one is needed.
    pub trusted: Option<String>,
}

/// Signs in and opens the entries; also what makes further codes unnecessary here.
/// Takes a moment (the key is slow to make on purpose): not on the window's thread.
pub fn sign_in(s: &SignIn) -> Result<(Opened, Option<String>), Refused> {
    let base = base_url(&s.account.server)?;
    let email = s.account.email.trim().to_lowercase();
    let mail = serde_json::json!({ "email": email });
    let (mut status, mut pre) = ask(&base, "/identity/accounts/prelogin", Send::Json(mail.clone()))?;
    if status == 404 {
        (status, pre) = ask(&base, "/api/accounts/prelogin", Send::Json(mail))?;
    }
    if status != 200 || !pre.is_object() {
        return Err(refusal(status, &pre).into());
    }
    let master = Kdf::read(&pre)?.master_key(&s.password, &email)?;
    let mut form = vec![
        ("grant_type", "password".to_string()),
        ("username", email.clone()),
        ("password", password_hash(&master, &s.password)),
        ("scope", "api offline_access".into()),
        ("client_id", "desktop".into()),
        ("deviceType", if cfg!(windows) { "6" } else if cfg!(target_os = "macos") { "7" } else { "8" }.into()),
        ("deviceIdentifier", s.account.device.clone()),
        ("deviceName", "Remotes! Commander".into()),
    ];
    // 0: the authenticator app; 5: this device was trusted after an earlier code.
    let second = match (&s.code, &s.trusted) {
        (Some(c), _) => Some(("0", c.chars().filter(|c| !c.is_whitespace()).collect::<String>())),
        (None, Some(t)) => Some(("5", t.clone())),
        _ => None,
    };
    if let Some((kind, value)) = second {
        form.extend([("twoFactorProvider", kind.to_string()), ("twoFactorToken", value), ("twoFactorRemember", "1".into())]);
    }
    let (status, v) = ask(&base, "/identity/connect/token", Send::Form(form))?;
    let Some(token) = v["access_token"].as_str().filter(|_| status == 200).map(str::to_string) else {
        return Err(second_step(status, &v, s.code.is_some()));
    };
    let unreadable = || Refused::Failed(t!("Der Schlüssel des Kontos lässt sich nicht öffnen", "The account's key cannot be opened").into());
    let key = get(&v, "key").as_str().and_then(|k| open(k, &stretch(&master))).and_then(|b| Key::from(&b)).ok_or_else(unreadable)?;
    let trusted = get(&v, "twoFactorToken").as_str().map(str::to_string);
    let mut o = Opened { entries: Vec::new(), base, token, key };
    o.entries = o.read()?;
    Ok((o, trusted))
}

/// A refused sign-in: is a code wanted, and one that can be typed?
fn second_step(status: u16, v: &Value, had_code: bool) -> Refused {
    let ways: Vec<String> = match get(v, "twoFactorProviders") {
        Value::Array(a) => a.iter().map(|p| p.as_str().map_or_else(|| p.to_string(), str::to_string)).collect(),
        // A wrong code is refused in words only, with the server's time and our address in them.
        _ => {
            let why = refusal(status, v);
            let low = why.to_lowercase();
            let the_code = had_code && (low.contains("totp code") || low.contains("two-step token"));
            return if the_code { Refused::Code(true) } else { Refused::Failed(why) };
        }
    };
    if ways.iter().any(|w| w == "0") {
        return Refused::Code(had_code);
    }
    Refused::Failed(t!("Das Konto verlangt eine zweite Anmeldestufe, die hier nicht geht (nur Codes einer Authenticator-App)", "The account requires a second login step that is not possible here (only codes from an authenticator app)").into())
}

impl Opened {
    fn read(&self) -> Result<Vec<Entry>, String> {
        let (status, v) = ask(&self.base, "/api/sync?excludeDomains=true", Send::Get(&self.token))?;
        if status != 200 || !get(&v, "ciphers").is_array() {
            return Err(refusal(status, &v));
        }
        Ok(read_entries(&v, &self.key))
    }
}

// ── The open vault of this app ──────────────────────────────────────────

static OPEN: Mutex<Option<Arc<Opened>>> = Mutex::new(None);

pub fn is_open() -> bool {
    OPEN.lock().unwrap().is_some()
}

/// Forgets key and entries (the app is locked, or the person says so).
pub fn close() {
    *OPEN.lock().unwrap() = None;
}

pub fn set_open(o: Opened) {
    *OPEN.lock().unwrap() = Some(Arc::new(o));
}

/// Name and user of every entry, for choosing one.
pub fn names() -> Vec<(String, String)> {
    OPEN.lock().unwrap().as_ref().map(|o| o.entries.iter().map(|e| (e.name.clone(), e.user.clone())).collect()).unwrap_or_default()
}

/// Fetches the entries again: something was changed or added on the server.
pub fn read_again() -> Result<(), String> {
    let Some(o) = OPEN.lock().unwrap().clone() else { return Ok(()) };
    let entries = o.read()?;
    let mut now = OPEN.lock().unwrap();
    // Locked meanwhile: it stays locked.
    if now.is_some() {
        *now = Some(Arc::new(Opened { entries, base: o.base.clone(), token: o.token.clone(), key: o.key.clone() }));
    }
    Ok(())
}

/// The password for the host's entry, from the open vault.
fn password_for(h: &Host) -> Result<String, String> {
    let open = OPEN.lock().unwrap().clone().ok_or_else(|| t!("Vaultwarden ist gesperrt", "Vaultwarden is locked").to_string())?;
    let e = find(&open.entries, &h.vault_item)?;
    e.password().ok_or_else(|| tf!("„{}“ enthält kein Kennwort", "“{}” contains no password", e.name))
}

/// Why the entry gives no password, if one is needed and the vault is open.
pub fn trouble(h: &Host) -> Option<String> {
    (needed(h) && is_open()).then(|| password_for(h).err()).flatten()
}

/// The host as it is to be connected to: with the password of its entry. Only for
/// connecting – what comes out of here is never saved.
pub fn filled(h: &Host) -> Host {
    let mut h = h.clone();
    if needed(&h) {
        if let Ok(p) = password_for(&h) {
            put(&mut h, &p);
        }
    }
    h
}

impl Opened {
    /// For the pictures: made-up entries.
    pub fn demo() -> Opened {
        let key = Key::Pair { enc: [0; 32], mac: [0; 32] };
        let e = |name: &str, user: &str| Entry { id: String::new(), name: name.into(), user: user.into(), key: key.clone(), closed: Closed::Fields { password: Some(seal(b"beispiel", &key)), hidden: Vec::new() } };
        let entries = vec![e(t!("Büro-PC", "Office PC"), "user"), e(t!("Datenbank", "Database"), "admin"), e("NAS", "admin"), e(t!("Webserver", "Web server"), "deploy")];
        Opened { entries, base: String::new(), token: String::new(), key }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn key(n: u8) -> Key {
        Key::Pair { enc: [n; 32], mac: [n + 1; 32] }
    }

    fn raw(k: &Key) -> Vec<u8> {
        let Key::Pair { enc, mac } = k else { panic!() };
        [*enc, *mac].concat()
    }

    #[test]
    fn the_hash_is_the_one_bitwarden_makes() {
        // Bitwarden's own test values (SDK, crypto and auth: "test@bitwarden.com", "asdfasdf", 100000).
        let master = Kdf::Pbkdf2 { rounds: 100_000 }.master_key("asdfasdf", " Test@Bitwarden.com ").unwrap();
        assert_eq!(password_hash(&master, "asdfasdf"), "wmyadRMyBZOH7P/a/ucTCbSghKgdzDpPqUnu/DAVtSw=");
    }

    #[test]
    fn argon2_uses_the_hash_of_the_address_as_salt() {
        // Bitwarden's own test value (SDK, "67t9b5g67$%Dh89n", salt "test_key", 4 rounds, 32 MiB, 2 lanes).
        let master = Kdf::Argon2id { rounds: 4, mib: 32, lanes: 2 }.master_key("67t9b5g67$%Dh89n", "test_key").unwrap();
        assert_eq!(master, [207, 240, 225, 177, 162, 19, 163, 76, 98, 106, 179, 175, 224, 9, 17, 240, 20, 147, 237, 47, 246, 150, 141, 184, 62, 225, 131, 242, 51, 53, 225, 242]);
    }

    #[test]
    fn what_was_changed_does_not_open() {
        let k = key(1);
        let text = seal(b"geheim", &k);
        assert_eq!(open(&text, &k).unwrap(), b"geheim");
        assert_eq!(open(&text, &key(5)), None);
        assert_eq!(open(&text.replacen("2.B", "2.C", 1), &k), None);
        assert_eq!(open("0.AAAA|BBBB", &k), None);
    }

    #[test]
    fn a_server_cannot_ask_for_a_weak_or_an_endless_key() {
        let k = |v: Value| Kdf::read(&v);
        assert_eq!(k(serde_json::json!({"kdf": 0, "kdfIterations": 600000})), Ok(Kdf::Pbkdf2 { rounds: 600_000 }));
        assert_eq!(k(serde_json::json!({"Kdf": 1, "KdfIterations": 3, "KdfMemory": 64, "KdfParallelism": 4})), Ok(Kdf::Argon2id { rounds: 3, mib: 64, lanes: 4 }));
        assert!(k(serde_json::json!({"kdf": 0, "kdfIterations": 1})).is_err());
        assert!(k(serde_json::json!({"kdf": 0, "kdfIterations": 50000})).unwrap_err().contains("50000"), "weak: only when the person allows it");
        assert!(k(serde_json::json!({"kdf": 1, "kdfIterations": 1, "kdfMemory": 32, "kdfParallelism": 4})).unwrap_err().contains("32 MiB"));
        assert!(k(serde_json::json!({"kdf": 1, "kdfIterations": 2, "kdfMemory": 19, "kdfParallelism": 1})).is_ok());
        assert!(k(serde_json::json!({"kdf": 1, "kdfIterations": 3, "kdfMemory": 900000, "kdfParallelism": 4})).is_err());
        assert!(k(serde_json::json!({"kdf": 7})).is_err());
    }

    /// A vault as the server answers it: an own entry, one of an organisation, one with a
    /// key of its own, one in the bin.
    fn answer(account: &Key) -> Value {
        use rsa::pkcs8::EncodePrivateKey;
        let private = rsa::RsaPrivateKey::new(&mut rsa::rand_core::UnwrapErr(getrandom::SysRng), 2048).unwrap();
        let org = key(40);
        let own = key(60);
        let org_key = private.to_public_key().encrypt(&mut rsa::rand_core::UnwrapErr(getrandom::SysRng), rsa::Oaep::<sha1::Sha1>::new(), &raw(&org)).unwrap();
        let s = |t: &str, k: &Key| seal(t.as_bytes(), k);
        serde_json::json!({
            "profile": {
                "privateKey": seal(private.to_pkcs8_der().unwrap().as_bytes(), account),
                "organizations": [{ "id": "o1", "key": format!("4.{}", STANDARD.encode(org_key)) }, { "id": "o2", "key": "4.AAAA" }],
            },
            "ciphers": [
                { "id": "c1", "type": 1, "name": s("Büro-PC", account), "login": { "username": s("user", account), "password": s("eigen", account) } },
                { "id": "c2", "type": 2, "organizationId": "o1", "name": s("server - ssh", &org), "fields": [
                    { "type": 0, "name": s("wo", &org), "value": s("Datei", &org) },
                    { "type": 1, "name": s("alt", &org), "value": s("falsch", &org) },
                    { "type": 1, "name": s("Wert", &org), "value": s("aus-der-organisation", &org) } ] },
                { "id": "c3", "type": 1, "key": seal(&raw(&own), account), "name": s("Mac", &own), "login": { "password": s("mac-kennwort", &own) } },
                { "id": "c4", "type": 1, "deletedDate": "2026-01-01T00:00:00Z", "name": s("Büro-PC", account), "login": { "password": s("weg", account) } },
                { "id": "c5", "type": 1, "organizationId": "o2", "name": s("fremd", account) },
                { "id": "c6", "type": 2, "name": s("leer", account) },
                { "id": "c7", "type": 1, "name": s("Zwilling", account) },
                { "id": "c8", "type": 1, "name": s("zwilling", account) },
            ],
        })
    }

    #[test]
    fn entries_are_read_and_found() {
        let account = key(20);
        let e = read_entries(&answer(&account), &account);
        assert_eq!(e.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Büro-PC", "leer", "Mac", "server - ssh", "Zwilling", "zwilling"]);
        let pw = |n: &str| find(&e, n).map(|e| e.password());
        assert_eq!(pw(" büro-pc "), Ok(Some("eigen".into())));
        assert_eq!(pw("server - ssh"), Ok(Some("aus-der-organisation".into())));
        assert_eq!(pw("C3"), Ok(Some("mac-kennwort".into())));
        assert_eq!(pw("leer"), Ok(None));
        assert!(pw("Zwilling").is_err() && pw("fremd").is_err());
        // The older spelling of the server's names.
        assert_eq!(get(&serde_json::json!({"Ciphers": [1]}), "ciphers"), &serde_json::json!([1]));
    }

    /// An entry of the newer form, closed by Bitwarden itself (their test values), with its
    /// one key closed by ours.
    #[test]
    fn an_entry_in_one_piece_is_read() {
        let account = key(20);
        let whole = |k: &Key| serde_json::json!({"format_version": 1, "wrapped_cek": seal(&STANDARD.decode(cose::tests::KEY).unwrap(), k), "envelope": cose::tests::LOGIN}).to_string();
        let c = |id: &str, k: &Key| serde_json::json!({"id": id, "type": 1, "name": null, "data": whole(k)});
        let e = read_entries(&serde_json::json!({"ciphers": [c("c1", &account), c("c2", &key(90))]}), &account);
        assert_eq!(e.iter().map(|e| (e.id.as_str(), e.name.as_str(), e.user.as_str())).collect::<Vec<_>>(), [("c1", "Test Login", "testuser@example.com")]);
        assert_eq!(e[0].password().as_deref(), Some("p@ssw0rd123"));
    }

    #[test]
    fn an_entry_fills_only_what_is_empty() {
        let mut h = Host { ssh: true, rdp: true, vnc: true, vnc_password: "eigenes".into(), vault_item: "x".into(), rustdesk: true, ..Default::default() };
        assert!(needed(&h));
        put(&mut h, "p");
        assert_eq!((h.password.as_str(), h.windows_password.as_str(), h.vnc_password.as_str(), h.rustdesk_password.as_str()), ("p", "p", "eigenes", ""));
        // With a key SSH needs no password; without an entry nothing is needed.
        assert!(!needed(&Host { ssh: true, identity_file: "~/.ssh/id".into(), vault_item: "x".into(), ..Default::default() }));
        assert!(!needed(&Host { ssh: true, ..Default::default() }));
    }

    #[test]
    fn only_https_except_on_this_machine() {
        assert_eq!(base_url(" vault.example.org/ ").unwrap(), "https://vault.example.org");
        assert_eq!(base_url("https://example.org/tresor/#/login").unwrap(), "https://example.org/tresor");
        assert!(base_url("http://192.0.2.7").is_err());
        assert!(base_url("http://127.0.0.1:8080").is_ok());
    }

    #[test]
    fn a_code_is_asked_for_only_if_it_can_be_typed() {
        let v = |p: Value| serde_json::json!({"error": "invalid_grant", "TwoFactorProviders": p});
        assert_eq!(second_step(400, &v(serde_json::json!(["0", "7"])), false), Refused::Code(false));
        assert_eq!(second_step(400, &v(serde_json::json!([0])), true), Refused::Code(true));
        assert!(matches!(second_step(400, &v(serde_json::json!(["1"])), false), Refused::Failed(_)));
        let wrong = serde_json::json!({"ErrorModel": {"Message": "Username or password is incorrect."}});
        assert!(matches!(second_step(400, &wrong, false), Refused::Failed(t) if t.contains("incorrect")));
        assert!(matches!(second_step(400, &wrong, true), Refused::Failed(_)));
        // As a real server says it.
        let code = serde_json::json!({"errorModel": {"message": "Invalid TOTP code! Server time: 2026-12-24 08:48:58 UTC IP: 192.0.2.7"}});
        assert_eq!(second_step(400, &code, true), Refused::Code(true));
    }

    /// A small server that answers like Vaultwarden: the account wants a code once, and
    /// afterwards trusts the device.
    pub(crate) fn server(password: &'static str, kdf: Kdf, port: u16) -> String {
        use std::io::{BufRead, BufReader, Write};
        let l = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let master = kdf.master_key(password, "a@example.org").unwrap();
        let how = match kdf {
            Kdf::Pbkdf2 { rounds } => serde_json::json!({"kdf": 0, "kdfIterations": rounds}),
            Kdf::Argon2id { rounds, mib, lanes } => serde_json::json!({"kdf": 1, "kdfIterations": rounds, "kdfMemory": mib, "kdfParallelism": lanes}),
        };
        let account = key(20);
        let (hash, sealed) = (password_hash(&master, password), seal(&raw(&account), &stretch(&master)));
        let sync = answer(&account);
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut r = BufReader::new(c.try_clone().unwrap());
                let (mut first, mut long, mut token) = (String::new(), 0, false);
                r.read_line(&mut first).unwrap();
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    let low = line.trim().to_lowercase();
                    if low.is_empty() {
                        break;
                    }
                    long = low.strip_prefix("content-length:").map_or(long, |n| n.trim().parse().unwrap());
                    token |= low == "authorization: bearer zugang";
                }
                let mut body = vec![0; long];
                r.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                let has = |k: &str, v: &str| {
                    let v: String = v.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
                    body.split('&').any(|p| p == format!("{k}={v}"))
                };
                let (status, v) = match first.split_whitespace().nth(1).unwrap() {
                    "/identity/accounts/prelogin" => (200, how.clone()),
                    "/identity/connect/token" if !has("password", &hash) => (400, serde_json::json!({"errorModel": {"message": "Falsch"}})),
                    "/identity/connect/token" if has("twoFactorToken", "123456") && has("twoFactorProvider", "0") => (200, serde_json::json!({"access_token": "zugang", "Key": sealed, "TwoFactorToken": "vertraut"})),
                    "/identity/connect/token" if has("twoFactorToken", "vertraut") && has("twoFactorProvider", "5") => (200, serde_json::json!({"access_token": "zugang", "Key": sealed})),
                    "/identity/connect/token" => (400, serde_json::json!({"TwoFactorProviders": ["0"]})),
                    "/api/sync?excludeDomains=true" if token => (200, sync.clone()),
                    _ => (404, Value::Null),
                };
                let v = v.to_string();
                let _ = write!(c, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{v}", v.len());
            }
        });
        at
    }

    /// Not a test: the small server stays up for trying the apps against it (a@example.org,
    /// "richtig & lang", code 123456). Port 18081 with PBKDF2, 18082 with Argon2id.
    #[test]
    #[ignore]
    fn serve() {
        // RC_SERVE_PW: an easier one to type on a simulator's keyboard.
        let password: &'static str = std::env::var("RC_SERVE_PW").map_or("richtig & lang", |p| p.leak());
        server(password, Kdf::Pbkdf2 { rounds: 600_000 }, 18081);
        server(password, Kdf::Argon2id { rounds: 3, mib: 64, lanes: 4 }, 18082);
        std::thread::sleep(std::time::Duration::from_secs(std::env::var("RC_SERVE").ok().and_then(|s| s.parse().ok()).unwrap_or(600)));
    }

    /// Against a real Vaultwarden, only on request; the account is made for it beforehand:
    /// `RC_VAULT_PROBE="server|e-mail|password file|code or empty|trust file" cargo test real_vaultwarden -- --ignored --nocapture`.
    /// Says for every entry whether its password opens, not what it is, except for `wanted`
    /// lines "entry=password" after the first line of the password file.
    #[test]
    #[ignore]
    fn a_real_vaultwarden_signs_in_and_opens_its_entries() {
        let said = std::env::var("RC_VAULT_PROBE").expect("RC_VAULT_PROBE=server|e-mail|password file|code|trust file");
        let part: Vec<&str> = said.split('|').collect();
        let file = std::fs::read_to_string(part[2]).unwrap();
        let mut lines = file.lines();
        let password = lines.next().unwrap().to_string();
        let account = Account { server: part[0].into(), email: part[1].into(), device: "0b7a4f6e-1111-4222-8333-444455556666".into(), kept: false };
        let s = |password: &str, code: &str, trusted: Option<String>| SignIn { account: account.clone(), password: password.into(), code: (!code.is_empty()).then(|| code.to_string()), trusted };
        println!("wrong password: {:?}", sign_in(&s("falsch", "", None)).err());
        let kept = std::fs::read_to_string(part[4]).ok();
        println!("trusted before: {}", kept.is_some());
        let (o, trusted) = match sign_in(&s(&password, part[3], kept)) {
            Ok(x) => x,
            Err(e) => return println!("refused: {e:?}"),
        };
        if let Some(t) = trusted {
            println!("trusted from now on");
            std::fs::write(part[4], t).unwrap();
        }
        for e in &o.entries {
            println!("entry: {} | {} | password opens: {}", e.name, e.user, e.password().is_some());
        }
        set_open(o);
        read_again().unwrap();
        for l in lines.filter(|l| !l.is_empty()) {
            let (name, wanted) = l.split_once('=').unwrap();
            let h = Host { ssh: true, rdp: true, vault_item: name.into(), ..Default::default() };
            let f = filled(&h);
            println!("{name}: ssh {} rdp {} trouble {:?}", f.password == wanted, f.windows_password == wanted, trouble(&h));
        }
        close();
        assert!(!is_open());
    }

    #[test]
    fn signing_in_from_the_first_code_to_the_password() {
        let account = Account { server: server("richtig & lang", Kdf::Pbkdf2 { rounds: 100_000 }, 0), email: " A@Example.org ".into(), device: "d".into(), kept: false };
        let s = |password: &str, code: Option<&str>, trusted: Option<&str>| SignIn { account: account.clone(), password: password.into(), code: code.map(str::to_string), trusted: trusted.map(str::to_string) };
        assert!(matches!(sign_in(&s("falsch", None, None)).err(), Some(Refused::Failed(t)) if t.contains("Falsch")));
        assert_eq!(sign_in(&s("richtig & lang", None, None)).err(), Some(Refused::Code(false)));
        assert_eq!(sign_in(&s("richtig & lang", Some("999999"), None)).err(), Some(Refused::Code(true)));
        let (o, trusted) = sign_in(&s("richtig & lang", Some("123 456"), None)).ok().unwrap();
        assert_eq!((o.entries.len(), trusted.as_deref()), (6, Some("vertraut")));
        let (o, _) = sign_in(&s("richtig & lang", None, Some("vertraut"))).ok().unwrap();
        assert_eq!(find(&o.entries, "server - ssh").unwrap().password().as_deref(), Some("aus-der-organisation"));
        assert_eq!(o.read().unwrap().len(), 6);
    }
}
