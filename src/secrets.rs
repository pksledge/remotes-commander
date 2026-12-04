//! Small secrets of the app – the sync password and the server token – in the system's
//! password store (macOS keychain, Windows' credentials, Secret Service on Linux).
//!
//! Where the app's files are protected by the master password instead (a Linux
//! container without Secret Service, protect.rs), there is no password store to put
//! them in: then they live in a protected file of their own next to the data, sealed
//! with the same key as everything else.
//!
//! Windows keeps them in that file too: Windows' credentials hand a secret to every
//! program of the signed-in user, the file opens only with the key Windows Hello
//! releases (protect.rs, hello mode). What an earlier version put into Windows'
//! credentials moves into the file the first time it is read, and is removed there.

use std::collections::BTreeMap;

const FILE: &str = "geheimnisse.json";

fn path() -> Option<std::path::PathBuf> {
    crate::model::data_dir().map(|d| d.join(FILE))
}

fn id(service: &str, user: &str) -> String {
    format!("{service}/{user}")
}

fn all() -> BTreeMap<String, String> {
    path().and_then(|p| crate::protect::read(&p)).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save(m: &BTreeMap<String, String>) -> bool {
    let Some(p) = path() else { return false };
    serde_json::to_string(m).is_ok_and(|t| crate::protect::write(&p, &t).is_ok())
}

/// The secrets live in the protected file (not in the system's password store).
fn in_file() -> bool {
    crate::protect::master_mode() || crate::protect::hello_mode()
}

pub fn get(service: &str, user: &str) -> Option<String> {
    if in_file() {
        // Locked: nothing is handed out, and nothing is looked for elsewhere.
        if crate::protect::locked() {
            return None;
        }
        if let Some(v) = all().get(&id(service, user)) {
            return Some(v.clone());
        }
        return if crate::protect::hello_mode() { take_over(service, user) } else { None };
    }
    keyring::Entry::new(service, user).ok()?.get_password().ok()
}

/// Hello mode: a secret an earlier version left in Windows' credentials moves into the
/// protected file – and leaves the credentials only once it is safely in the file.
fn take_over(service: &str, user: &str) -> Option<String> {
    let entry = keyring::Entry::new(service, user).ok()?;
    let value = entry.get_password().ok()?;
    let mut m = all();
    m.insert(id(service, user), value.clone());
    if save(&m) {
        let _ = entry.delete_credential();
    }
    Some(value)
}

/// Keeps a secret; false when it could not be kept.
pub fn set(service: &str, user: &str, value: &str) -> bool {
    if in_file() {
        let mut m = all();
        m.insert(id(service, user), value.to_string());
        return save(&m);
    }
    keyring::Entry::new(service, user).is_ok_and(|e| e.set_password(value).is_ok())
}

pub fn delete(service: &str, user: &str) {
    if in_file() {
        let mut m = all();
        if m.remove(&id(service, user)).is_some() {
            save(&m);
        }
        // Hello mode: what an earlier version left in Windows' credentials goes too.
        if crate::protect::hello_mode() && !crate::protect::locked() {
            if let Ok(e) = keyring::Entry::new(service, user) {
                let _ = e.delete_credential();
            }
        }
        return;
    }
    if let Ok(e) = keyring::Entry::new(service, user) {
        let _ = e.delete_credential();
    }
}
