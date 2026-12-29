//! Encryption of the app's own files on this computer (hosts with their stored
//! passwords, snippets, settings, the last synced state).
//!
//! - Windows: AES-256-GCM with a key that Windows Hello releases – it is wrapped by a
//!   signature only this user's Hello key can make, and Windows makes it only after the
//!   PIN, the face or the finger ("hello mode", below). Until 2.2.10 the files were
//!   sealed with the Windows data protection (DPAPI) alone, which every program of the
//!   signed-in user opens; such files are converted after the first confirmation.
//! - macOS (and anything else): AES-256-GCM with a random key that lives in the
//!   system's keychain, under this user's account.
//!
//! A file is never written unprotected. If the protection fails (DPAPI error, keychain
//! locked or refused), nothing is written: the last protected state stays on disk and
//! the failure is reported (`take_error`). Older plain files are still read and are
//! written encrypted from then on.
//!
//! On disk: {"format":"ssh-commander-local","protection":"hello-aes256gcm"|"keychain-aes256gcm"|"master-aes256gcm"|"dpapi-user","data":"<base64>"}

use base64::prelude::{BASE64_STANDARD, Engine as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

const FORMAT: &str = "ssh-commander-local";
/// Extra input to the protection, so the blob is only meant for SSH Commander.
#[cfg(windows)]
const ENTROPY: &[u8] = b"SSH Commander lokale Daten v1";

static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

/// The last failed save, once (for a message on screen).
pub fn take_error() -> Option<String> {
    LAST_ERROR.lock().unwrap().take()
}

pub fn failed(what: String) -> std::io::Error {
    *LAST_ERROR.lock().unwrap() = Some(tf!("Speichern fehlgeschlagen – der letzte geschützte Stand bleibt erhalten. {what}", "Save failed – the last protected state is kept. {what}"));
    std::io::Error::other(what)
}

/// Whether files can be encrypted on this system right now.
pub fn available() -> bool {
    seal(b"probe").is_ok()
}

/// In plain words, how the files are protected here.
pub fn describe() -> &'static str {
    if !available() {
        t!("NICHT gespeichert, solange der Schutz nicht verfügbar ist (Schlüsselbund gesperrt oder verweigert).", "NOT saved while protection is unavailable (keychain locked or denied).")
    } else if master_mode() {
        t!("verschlüsselt (AES-256) mit einem Schlüssel aus dem Master-Kennwort; ohne das Kennwort lässt sich nichts öffnen.", "encrypted (AES-256) with a key derived from the master password; nothing can be opened without the password.")
    } else if hello_mode() {
        t!("verschlüsselt (AES-256); den Schlüssel gibt Windows erst nach der Bestätigung mit Windows Hello frei.", "encrypted (AES-256); Windows only releases the key after confirmation with Windows Hello.")
    } else {
        t!("verschlüsselt (AES-256); der Schlüssel liegt im Schlüsselbund Ihres Benutzerkontos.", "encrypted (AES-256); the key is stored in your user account's keychain.")
    }
}

pub fn write(path: &Path, plain: &str) -> std::io::Result<()> {
    // Locked: nothing can be sealed, and that is no failure to report – whatever wanted
    // to be saved is saved after the next confirmation.
    if locked() {
        return Err(std::io::Error::other(crate::i18n::tr(LOCKED)));
    }
    let (protection, blob) = seal(plain.as_bytes()).map_err(failed)?;
    let out = serde_json::json!({
        "format": FORMAT,
        "protection": protection,
        "data": BASE64_STANDARD.encode(blob),
    })
    .to_string();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| failed(e.to_string()))?;
    }
    // A protected file this computer can't open (copied from elsewhere, key gone) is
    // somebody's data: it is set aside, not overwritten.
    if is_protected(path) && read(path).is_none() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let mut aside = path.as_os_str().to_owned();
        aside.push(format!(".unlesbar-{stamp}"));
        let _ = std::fs::copy(path, aside);
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, out).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| failed(e.to_string()))
}

/// Reads an encrypted or (older) plain file.
pub fn read(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    if v.get("format").and_then(|f| f.as_str()) != Some(FORMAT) {
        // Plain JSON from an earlier version: read, but not while the app is locked – then
        // everything waits for the confirmation.
        return (!locked()).then_some(text);
    }
    let protection = v.get("protection").and_then(|p| p.as_str()).unwrap_or("dpapi-user");
    let blob = BASE64_STANDARD.decode(v.get("data")?.as_str()?).ok()?;
    String::from_utf8(open(protection, &blob)?).ok()
}

/// True if the file on disk is stored encrypted.
pub fn is_protected(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("format").and_then(|f| f.as_str()).map(|f| f == FORMAT))
        .unwrap_or(false)
}

#[cfg(test)]
thread_local! {
    /// Tests switch the protection off to see what a failing save does.
    static BROKEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests of the hello mode: `Some(Some(key))` – bound to Windows Hello and confirmed,
    /// with this key; `Some(None)` – bound and locked.
    static HELLO_TEST: std::cell::Cell<Option<Option<[u8; 32]>>> = const { std::cell::Cell::new(None) };
}

fn seal(plain: &[u8]) -> Result<(&'static str, Vec<u8>), String> {
    #[cfg(test)]
    if BROKEN.with(|b| b.get()) {
        return Err(t!("Der Schutz ist nicht verfügbar (Test).", "Protection is not available (test).").into());
    }
    seal_here(plain)
}

fn open(protection: &str, blob: &[u8]) -> Option<Vec<u8>> {
    match protection {
        // A file from before the hello mode: opened only once Windows Hello has
        // confirmed the person, like everything else (and converted then).
        #[cfg(windows)]
        "dpapi-user" if !locked() => dpapi_open(blob),
        "keychain-aes256gcm" | "master-aes256gcm" | "hello-aes256gcm" => aes_open(&local_key().ok()?, blob),
        _ => None,
    }
}

fn seal_here(plain: &[u8]) -> Result<(&'static str, Vec<u8>), String> {
    if master_mode() {
        return aes_seal(&local_key()?, plain).map(|b| ("master-aes256gcm", b));
    }
    if hello_mode() {
        return aes_seal(&local_key()?, plain).map(|b| ("hello-aes256gcm", b));
    }
    aes_seal(&local_key()?, plain).map(|b| ("keychain-aes256gcm", b))
}

/// The key of this session once it is known: from the system's keychain, from the
/// master password, or released by Windows Hello. In hello mode it is dropped again
/// when the app is locked (`lock`).
static KEY: Mutex<Option<[u8; 32]>> = Mutex::new(None);

fn key_now() -> Option<[u8; 32]> {
    *KEY.lock().unwrap()
}

fn set_key(k: [u8; 32]) {
    *KEY.lock().unwrap() = Some(k);
}

const LOCKED: &str = "Der Tresor ist gesperrt – erst mit Windows Hello bestätigen.";
/// There is no password store to keep the key in – a Linux system without Secret
/// Service, such as a Kasm container – or `RC_SCHUTZ=master` asks for it: the key comes
/// from the master password (`schutz.json` next to the data says how, and checks it).
static MASTER: AtomicBool = AtomicBool::new(false);

/// The files are protected by the master password (not by the system's password store).
pub fn master_mode() -> bool {
    MASTER.load(Ordering::Relaxed)
}

/// What the start needs before the app can open its files (`warm`).
pub enum Warm {
    Ready,
    /// Asks for the master password; `exists`: one was set before (else: set one now).
    NeedsMaster { exists: bool },
    /// Windows: the key is released by Windows Hello (`hello_unlock`); `exists`: the
    /// files are bound to it already (else: the first confirmation binds them).
    NeedsHello { exists: bool },
}

/// The key for this user's files: made once, kept in the system's keychain – or, in
/// master mode, the one the master password gave (`master_unlock`).
fn local_key() -> Result<[u8; 32], String> {
    #[cfg(test)]
    {
        // Tests don't touch the keychain (a build session has none to offer).
        match HELLO_TEST.with(|h| h.get()) {
            Some(Some(k)) => Ok(k),
            Some(None) => Err(crate::i18n::tr(LOCKED).into()),
            None => Ok(*b"remotes-commander-test-key-32bit"),
        }
    }
    #[cfg(not(test))]
    {
        if let Some(k) = key_now() {
            return Ok(k);
        }
        if master_mode() {
            return Err(t!("Das Master-Kennwort ist noch nicht eingegeben.", "The master password has not been entered yet.").into());
        }
        if hello_mode() {
            return Err(crate::i18n::tr(LOCKED).into());
        }
        let k = keychain_key()?;
        set_key(k);
        Ok(k)
    }
}

/// Fetches the key for the app's files ahead of time, on the thread that calls this.
/// On a Mac the keychain may ask the person first (after an update the app counts as
/// a new program) and answers only then – `main` does this beside the window, so the
/// window is there and says what it is waiting for. Windows: the key is released by
/// Windows Hello – the window asks for the confirmation, nothing is read before it.
/// A Linux system without a password store, or `RC_SCHUTZ=master`: the master
/// password is needed – the window asks for it.
pub fn warm() -> Warm {
    if std::env::var("RC_SCHUTZ").is_ok_and(|v| v.eq_ignore_ascii_case("master")) {
        MASTER.store(true, Ordering::Relaxed);
    }
    if hello_mode() {
        return match locked() {
            false => Warm::Ready,
            true => {
                let bound = hello_path().is_some_and(|p| p.exists());
                let password = remote_password_exists();
                // Over Remote Desktop Windows Hello is not there: the master password
                // opens the same files – once one is set, or where nothing is bound yet.
                if remote_way() && (password || !bound) {
                    Warm::NeedsMaster { exists: password }
                } else {
                    Warm::NeedsHello { exists: bound }
                }
            }
        };
    }
    #[cfg(not(test))]
    if !master_mode() {
        match local_key() {
            Ok(_) => return Warm::Ready,
            // On Linux no Secret Service is there (or it refused): the master password.
            Err(_) if cfg!(target_os = "linux") => MASTER.store(true, Ordering::Relaxed),
            // The Mac's keychain refused: saving says so later, as before.
            Err(_) => return Warm::Ready,
        }
    }
    if !master_mode() || key_now().is_some() {
        return Warm::Ready;
    }
    Warm::NeedsMaster { exists: master_path().is_some_and(|p| p.exists()) }
}

// ── The master password (master mode) ────────────────────────────────────

/// "schutz.json" next to the data: how the key is made from the master password, and a
/// check that tells a right password from a wrong one. Nothing in it is secret.
#[derive(serde::Serialize, serde::Deserialize)]
struct MasterFile {
    format: String,
    kdf: String,
    m: u32,
    t: u32,
    p: u32,
    salt: String,
    check: String,
}

const MASTER_FORMAT: &str = "remotes-commander-master";
const MASTER_CHECK: &[u8] = b"Remotes Commander: das Master-Kennwort stimmt";
/// The shortest master password taken.
pub const MASTER_MIN: usize = 8;

fn master_path() -> Option<PathBuf> {
    crate::model::data_dir().map(|d| d.join("schutz.json"))
}

/// Sets the master password the first time and takes its key for this session.
pub fn master_create(password: &str) -> Result<(), String> {
    if hello_mode() {
        return remote_create(password);
    }
    let path = master_path().ok_or(t!("Kein Datenordner.", "No data folder."))?;
    let k = master_create_in(&path, password)?;
    set_key(k);
    Ok(())
}

/// Checks the master password and takes its key for this session.
pub fn master_unlock(password: &str) -> Result<(), String> {
    if hello_mode() {
        return remote_unlock(password);
    }
    let path = master_path().ok_or(t!("Kein Datenordner.", "No data folder."))?;
    let k = master_unlock_in(&path, password)?;
    set_key(k);
    Ok(())
}

/// Argon2id with 64 MiB, three rounds: a second or so on a slow machine, and
/// expensive to try passwords against.
fn master_create_in(path: &Path, password: &str) -> Result<[u8; 32], String> {
    if password.chars().count() < MASTER_MIN {
        return Err(tf!("Das Master-Kennwort braucht mindestens {MASTER_MIN} Zeichen.", "The master password needs at least {MASTER_MIN} characters."));
    }
    if path.exists() {
        return Err(t!("Es gibt schon ein Master-Kennwort für diesen Datenordner.", "A master password already exists for this data folder.").into());
    }
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
    let (m, t, p) = (64 * 1024, 3, 1);
    let key = crate::crypto::derive_argon2(password, &salt, m, t, p)?;
    let file = MasterFile {
        format: MASTER_FORMAT.into(),
        kdf: "argon2id".into(),
        m,
        t,
        p,
        salt: BASE64_STANDARD.encode(salt),
        check: BASE64_STANDARD.encode(aes_seal(&key, MASTER_CHECK)?),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| tf!("schutz.json ließ sich nicht schreiben: {e}", "schutz.json could not be written: {e}"))?;
    Ok(key)
}

fn master_unlock_in(path: &Path, password: &str) -> Result<[u8; 32], String> {
    let text = std::fs::read_to_string(path).map_err(|_| t!("Es gibt noch kein Master-Kennwort.", "There is no master password yet.").to_string())?;
    let file: MasterFile = serde_json::from_str(&text).map_err(|_| t!("schutz.json ist beschädigt.", "schutz.json is damaged.").to_string())?;
    if file.format != MASTER_FORMAT || file.kdf != "argon2id" {
        return Err(t!("schutz.json hat ein unbekanntes Format.", "schutz.json has an unknown format.").into());
    }
    let salt = BASE64_STANDARD.decode(&file.salt).map_err(|_| t!("schutz.json ist beschädigt.", "schutz.json is damaged.").to_string())?;
    let check = BASE64_STANDARD.decode(&file.check).map_err(|_| t!("schutz.json ist beschädigt.", "schutz.json is damaged.").to_string())?;
    if !crate::crypto::argon2_sane(file.m, file.t, file.p) {
        return Err(t!("schutz.json ist beschädigt.", "schutz.json is damaged.").into());
    }
    let key = crate::crypto::derive_argon2(password, &salt, file.m, file.t, file.p)?;
    match aes_open(&key, &check) {
        Some(c) if c == MASTER_CHECK => Ok(key),
        _ => Err(t!("Das Master-Kennwort stimmt nicht.", "The master password is incorrect.").into()),
    }
}

// ── Windows Hello releases the key (hello mode) ──────────────────────────
//
// The files are sealed with a random key K. K itself lies in "hello.json", wrapped
// with a key made from a signature: Windows signs a fixed challenge with a key pair
// of this user's Windows Hello – and does so only after the PIN, the face or the
// finger. The signature (RSA, PKCS#1 v1.5) comes out the same every time, so it opens
// the wrapping again; without the confirmation nobody gets it, whatever runs under the
// Windows account. Nothing but the confirmation releases K: not this program's
// consent screen, not the Windows data protection.
//
// What that costs: when Windows discards the Hello key (the PIN is reset, Hello is
// set up anew), K is gone and with it this computer's copy of the data – the sync or
// a backup brings it back.

/// The files are bound to Windows Hello: every Windows installation that does not use
/// the master password.
pub fn hello_mode() -> bool {
    // Tests choose hello mode themselves (`Hello::set`); without it they run with the
    // test key as on a Mac – also on Windows, where no one confirms Windows Hello.
    #[cfg(test)]
    {
        HELLO_TEST.with(|h| h.get()).is_some()
    }
    #[cfg(not(test))]
    {
        cfg!(windows) && !master_mode()
    }
}

/// Hello mode, and Windows Hello has not released the key (not yet, or `lock` took it
/// back): nothing protected can be read or written.
pub fn locked() -> bool {
    #[cfg(test)]
    if let Some(state) = HELLO_TEST.with(|h| h.get()) {
        return state.is_none();
    }
    hello_mode() && key_now().is_none()
}

/// Forgets the key (hello mode only): from here on the files are closed until Windows
/// Hello confirms the person again.
pub fn lock() {
    if hello_mode() {
        *KEY.lock().unwrap() = None;
    }
}

/// "hello.json" next to the data: the challenge Windows Hello signs and the key of the
/// files, wrapped with what the signature gives. Useless without the signature.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
#[derive(serde::Serialize, serde::Deserialize)]
struct HelloFile {
    format: String,
    /// The name of the key pair in Windows Hello.
    credential: String,
    challenge: String,
    wrapped: String,
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
const HELLO_FORMAT: &str = "remotes-commander-hello";
/// One key pair per Windows user, whatever data folder is in use (each folder has its
/// own challenge and its own key).
#[allow(dead_code)]
pub const HELLO_CREDENTIAL: &str = "Remotes Commander Tresor";

fn hello_path() -> Option<PathBuf> {
    crate::model::data_dir().map(|d| d.join("hello.json"))
}

/// The key that wraps K, from the signature.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn hello_kek(signature: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"Remotes Commander: Schluessel aus der Windows-Hello-Signatur v1");
    h.update(signature);
    let mut k = [0u8; 32];
    k.copy_from_slice(&h.finalize());
    k
}

/// What signs the challenge: Windows Hello (hello.rs) – or a stand-in in the tests.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
type Signer<'a> = &'a dyn Fn(&[u8]) -> Result<Vec<u8>, String>;

/// Binds a data folder to Windows Hello: a fresh key for the files, wrapped by the
/// signature. Signs twice: only a signature that comes out the same both times can
/// open the wrapping again – otherwise nothing is set up (and nothing is lost).
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn hello_create_in(path: &Path, sign: Signer, existing: Option<[u8; 32]>) -> Result<[u8; 32], String> {
    if path.exists() {
        return Err(t!("Dieser Datenordner ist schon an Windows Hello gebunden.", "This data folder is already bound to Windows Hello.").into());
    }
    let mut challenge = [0u8; 32];
    getrandom::fill(&mut challenge).map_err(|e| e.to_string())?;
    let first = sign(&challenge)?;
    let second = sign(&challenge)?;
    if first.len() < 32 || first != second {
        return Err(t!("Windows Hello liefert auf diesem PC keine gleichbleibende Signatur – der Tresor lässt sich so nicht binden. Es wurde nichts verändert.", "Windows Hello does not provide a consistent signature on this PC – the vault cannot be bound this way. Nothing was changed.").into());
    }
    // A folder opened by the master password before (Remote Desktop) keeps its key.
    let key = match existing {
        Some(k) => k,
        None => {
            let mut k = [0u8; 32];
            getrandom::fill(&mut k).map_err(|e| e.to_string())?;
            k
        }
    };
    let file = HelloFile {
        format: HELLO_FORMAT.into(),
        credential: HELLO_CREDENTIAL.into(),
        challenge: BASE64_STANDARD.encode(challenge),
        wrapped: BASE64_STANDARD.encode(aes_seal(&hello_kek(&first), &key)?),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| tf!("hello.json ließ sich nicht schreiben: {e}", "hello.json could not be written: {e}"))?;
    Ok(key)
}

/// Has the challenge signed (Windows asks the person) and unwraps the key of the files.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn hello_unlock_in(path: &Path, sign: Signer) -> Result<[u8; 32], String> {
    let text = std::fs::read_to_string(path).map_err(|_| t!("Dieser Datenordner ist noch nicht an Windows Hello gebunden.", "This data folder isn't bound to Windows Hello yet.").to_string())?;
    let file: HelloFile = serde_json::from_str(&text).map_err(|_| t!("hello.json ist beschädigt.", "hello.json is damaged.").to_string())?;
    if file.format != HELLO_FORMAT {
        return Err(t!("hello.json hat ein unbekanntes Format.", "hello.json has an unknown format.").into());
    }
    let challenge = BASE64_STANDARD.decode(&file.challenge).map_err(|_| t!("hello.json ist beschädigt.", "hello.json is damaged.").to_string())?;
    let wrapped = BASE64_STANDARD.decode(&file.wrapped).map_err(|_| t!("hello.json ist beschädigt.", "hello.json is damaged.").to_string())?;
    let signature = sign(&challenge)?;
    aes_open(&hello_kek(&signature), &wrapped)
        .and_then(|k| <[u8; 32]>::try_from(k.as_slice()).ok())
        .ok_or_else(|| t!("Die Bestätigung passt nicht zu den Daten dieses PCs – der Windows-Hello-Schlüssel ist ein anderer als beim Einrichten.", "The confirmation does not match this PC's data – the Windows Hello key is a different one than at setup.").to_string())
}

/// Asks Windows Hello (its prompt comes up; call beside the window) and takes the key
/// of the files for this session. The first time it binds the data folder; files from
/// before (Windows data protection) are converted once the key is there.
#[cfg(windows)]
pub fn hello_unlock() -> Result<(), String> {
    let path = hello_path().ok_or(t!("Kein Datenordner.", "No data folder."))?;
    let sign = |challenge: &[u8]| crate::hello::sign(HELLO_CREDENTIAL, challenge);
    let key = if path.exists() {
        hello_unlock_in(&path, &sign)?
    } else {
        // Opened by the master password before: Windows Hello is bound to that key,
        // which only the master password can give.
        let existing = match (remote_password_exists(), key_now()) {
            (true, None) => return Err(t!("Dieser Datenordner wurde mit dem Master-Kennwort eingerichtet – erst damit öffnen, dann bindet sich Windows Hello daran.", "This data folder was set up with the master password – open it with that first, then Windows Hello binds to it.").into()),
            (true, k) => k,
            (false, _) => None,
        };
        crate::hello::ensure(HELLO_CREDENTIAL)?;
        hello_create_in(&path, &sign, existing)?
    };
    set_key(key);
    if let Some(dir) = path.parent() {
        let n = convert_in(dir, "dpapi-user", &dpapi_open);
        if n > 0 {
            crate::startlog::note(&tf!("{n} Datei(en) vom Windows-Datenschutz auf den Windows-Hello-Schlüssel umgestellt", "{n} file(s) switched from Windows data protection to the Windows Hello key"));
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn hello_unlock() -> Result<(), String> {
    Err(t!("Windows Hello gibt es nur unter Windows.", "Windows Hello is only available on Windows.").into())
}

// ── The master password beside Windows Hello (Remote Desktop) ─────────────
//
// Over Remote Desktop Windows has no Windows Hello to offer. So that the same files
// open there, their key K lies a second time in "fernzugang.json", wrapped with a key
// made from a master password (Argon2id, as in master mode). Windows Hello and the
// master password release the same K: what one saves, the other reads.
//
// What that costs: whoever knows the master password and has the files opens them
// without Windows Hello. It is set only by the person, and only while the files are open.

#[derive(serde::Serialize, serde::Deserialize)]
struct RemoteFile {
    format: String,
    kdf: String,
    m: u32,
    t: u32,
    p: u32,
    salt: String,
    wrapped: String,
}

const REMOTE_FORMAT: &str = "remotes-commander-fernzugang";

fn remote_path() -> Option<PathBuf> {
    crate::model::data_dir().map(|d| d.join("fernzugang.json"))
}

/// A master password for Remote Desktop is set for this data folder.
pub fn remote_password_exists() -> bool {
    remote_path().is_some_and(|p| p.exists())
}

/// Hello mode, and this start goes by the master password: the session is a Remote
/// Desktop one, or the folder was set up by the master password and Windows Hello is
/// not bound to it yet.
pub fn remote_way() -> bool {
    hello_mode() && (crate::hello::remote_session() || remote_password_exists() && !hello_path().is_some_and(|p| p.exists()))
}

/// Wraps `key` with the master password (a new one replaces the old).
fn remote_wrap_in(path: &Path, password: &str, key: &[u8; 32]) -> Result<(), String> {
    if password.chars().count() < MASTER_MIN {
        return Err(tf!("Das Master-Kennwort braucht mindestens {MASTER_MIN} Zeichen.", "The master password needs at least {MASTER_MIN} characters."));
    }
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
    let (m, t, p) = (64 * 1024, 3, 1);
    let kek = crate::crypto::derive_argon2(password, &salt, m, t, p)?;
    let file = RemoteFile {
        format: REMOTE_FORMAT.into(),
        kdf: "argon2id".into(),
        m,
        t,
        p,
        salt: BASE64_STANDARD.encode(salt),
        wrapped: BASE64_STANDARD.encode(aes_seal(&kek, key)?),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| tf!("fernzugang.json ließ sich nicht schreiben: {e}", "fernzugang.json could not be written: {e}"))
}

fn remote_unwrap_in(path: &Path, password: &str) -> Result<[u8; 32], String> {
    let text = std::fs::read_to_string(path).map_err(|_| t!("Für Remotedesktop ist noch kein Master-Kennwort festgelegt.", "No master password has been set for Remote Desktop yet.").to_string())?;
    let file: RemoteFile = serde_json::from_str(&text).map_err(|_| t!("fernzugang.json ist beschädigt.", "fernzugang.json is damaged.").to_string())?;
    if file.format != REMOTE_FORMAT || file.kdf != "argon2id" {
        return Err(t!("fernzugang.json hat ein unbekanntes Format.", "fernzugang.json has an unknown format.").into());
    }
    let salt = BASE64_STANDARD.decode(&file.salt).map_err(|_| t!("fernzugang.json ist beschädigt.", "fernzugang.json is damaged.").to_string())?;
    let wrapped = BASE64_STANDARD.decode(&file.wrapped).map_err(|_| t!("fernzugang.json ist beschädigt.", "fernzugang.json is damaged.").to_string())?;
    if !crate::crypto::argon2_sane(file.m, file.t, file.p) {
        return Err(t!("fernzugang.json ist beschädigt.", "fernzugang.json is damaged.").into());
    }
    let kek = crate::crypto::derive_argon2(password, &salt, file.m, file.t, file.p)?;
    aes_open(&kek, &wrapped).and_then(|k| <[u8; 32]>::try_from(k.as_slice()).ok()).ok_or_else(|| t!("Das Master-Kennwort stimmt nicht.", "The master password is incorrect.").to_string())
}

/// Sets (or changes) the master password for Remote Desktop. Only while the files are
/// open: the key it wraps is the one Windows Hello released.
pub fn remote_password_set(password: &str) -> Result<(), String> {
    if !hello_mode() {
        return Err(t!("Das gibt es nur, wo Windows Hello die Daten schützt.", "This is only available where Windows Hello protects the data.").into());
    }
    let key = key_now().ok_or(crate::i18n::tr(LOCKED))?;
    remote_wrap_in(&remote_path().ok_or(t!("Kein Datenordner.", "No data folder."))?, password, &key)
}

/// The key is there: files from before the hello mode are converted, as after Windows
/// Hello.
fn remote_took(_key: [u8; 32]) {
    set_key(_key);
    #[cfg(windows)]
    if let Some(path) = hello_path() {
        if let Some(dir) = path.parent() {
            let n = convert_in(dir, "dpapi-user", &dpapi_open);
            if n > 0 {
                crate::startlog::note(&tf!("{n} Datei(en) vom Windows-Datenschutz auf den Schlüssel des Tresors umgestellt (Master-Kennwort)", "{n} file(s) switched from Windows data protection to the vault key (master password)"));
            }
        }
        // At the PC itself, and Windows Hello is not bound yet: bind it to this key now.
        if !path.exists() && !crate::hello::remote_session() {
            let sign = |challenge: &[u8]| crate::hello::sign(HELLO_CREDENTIAL, challenge);
            let bound = crate::hello::ensure(HELLO_CREDENTIAL).and_then(|_| hello_create_in(&path, &sign, Some(_key)));
            if let Err(e) = bound {
                crate::startlog::note(&tf!("Windows Hello ließ sich nicht an den Tresor binden: {e}", "Windows Hello could not be bound to the vault: {e}"));
            }
        }
    }
}

/// A data folder nothing is bound to yet, in a Remote Desktop session: a fresh key,
/// wrapped by the master password. Windows Hello binds itself to it at the PC later.
fn remote_create(password: &str) -> Result<(), String> {
    let path = remote_path().ok_or(t!("Kein Datenordner.", "No data folder."))?;
    if path.exists() || hello_path().is_some_and(|p| p.exists()) {
        return Err(t!("Dieser Datenordner hat schon einen Schlüssel.", "This data folder already has a key.").into());
    }
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|e| e.to_string())?;
    remote_wrap_in(&path, password, &key)?;
    remote_took(key);
    Ok(())
}

/// Opens the files with the master password.
fn remote_unlock(password: &str) -> Result<(), String> {
    let key = remote_unwrap_in(&remote_path().ok_or(t!("Kein Datenordner.", "No data folder."))?, password)?;
    remote_took(key);
    Ok(())
}

/// Seals the files of `dir` that still carry the protection `from` with the key of
/// this session; `open_old` opens the old form. A file that does not open stays as it
/// is and is tried again the next time. Returns how many were converted.
#[allow(dead_code)]
fn convert_in(dir: &Path, from: &str, open_old: &dyn Fn(&[u8]) -> Option<Vec<u8>>) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut done = 0;
    for path in entries.flatten().map(|e| e.path()).filter(|p| p.is_file()) {
        let Some(v) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { continue };
        if v.get("format").and_then(|f| f.as_str()) != Some(FORMAT) || v.get("protection").and_then(|p| p.as_str()).unwrap_or("dpapi-user") != from {
            continue;
        }
        let plain = v.get("data").and_then(|d| d.as_str()).and_then(|d| BASE64_STANDARD.decode(d).ok()).and_then(|blob| open_old(&blob)).and_then(|b| String::from_utf8(b).ok());
        if let Some(plain) = plain {
            // Sealed anew and put in place in one step: never a moment without a
            // readable file.
            if let Ok((protection, blob)) = seal(plain.as_bytes()) {
                let out = serde_json::json!({ "format": FORMAT, "protection": protection, "data": BASE64_STANDARD.encode(blob) }).to_string();
                let tmp = path.with_extension("tmp");
                if std::fs::write(&tmp, out).and_then(|_| std::fs::rename(&tmp, &path)).is_ok() {
                    done += 1;
                }
            }
        }
    }
    done
}

/// `--tresor-check`: shows on this PC, with made-up content in a folder of its own
/// (`main` points RC_DATA_DIR there), that the files open through Windows Hello and
/// through nothing else. `tell` says what the person is to do next and waits. Returns
/// the findings, one per line, and whether all were as they must be.
#[cfg(windows)]
pub fn self_check(tell: &dyn Fn(&str)) -> (Vec<String>, bool) {
    let mut lines: Vec<String> = Vec::new();
    let mut good = true;
    let mut note = |ok: bool, what: &str| {
        good &= ok;
        lines.push(format!("{}  {what}", if ok { "OK    " } else { t!("FEHLER", "FAILED") }));
    };
    let Some(dir) = crate::model::data_dir() else {
        return (vec![t!("FEHLER  Kein Datenordner.", "FAILED  No data folder.").into()], false);
    };
    let (old, new) = (dir.join("alt.json"), dir.join("neu.json"));
    let secret = r#"{"password":"kein-echtes-kennwort"}"#;
    let raw = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    const SERVICE: &str = "Remotes Commander Tresorprüfung";

    match crate::hello::supported() {
        Ok(true) => note(true, t!("Windows Hello ist für dieses Konto eingerichtet", "Windows Hello is set up for this account")),
        Ok(false) => {
            note(false, crate::i18n::tr(crate::hello::NOT_SET_UP));
            return (lines, false);
        }
        Err(e) => {
            note(false, &e);
            return (lines, false);
        }
    }
    // A file as 2.2.10 wrote it: sealed with the Windows data protection only.
    let made = dpapi_seal(secret.as_bytes()).is_some_and(|blob| {
        let text = serde_json::json!({ "format": FORMAT, "protection": "dpapi-user", "data": BASE64_STANDARD.encode(blob) }).to_string();
        std::fs::write(&old, text).is_ok()
    });
    note(made, t!("Eine Datei im Schutz von 2.2.10 (nur Windows-Datenschutz) ist angelegt", "A file protected the 2.2.10 way (Windows data protection only) has been created"));
    note(read(&old).is_none(), t!("Vor der Bestätigung: die Datei im alten Schutz lässt sich nicht öffnen", "Before confirming: the file under the old protection cannot be opened"));
    note(matches!(warm(), Warm::NeedsHello { exists: false }), t!("Vor der Bestätigung: der Start verlangt Windows Hello", "Before confirming: startup requires Windows Hello"));
    note(write(&new, secret).is_err() && !new.exists(), t!("Vor der Bestätigung: es wird nichts geschrieben", "Before confirming: nothing is written"));

    tell(t!("Schritt 1 von 3\n\nWindows fragt jetzt nach PIN, Gesicht oder Finger.\nBitte BESTÄTIGEN – beim ersten Mal bis zu dreimal (Schlüssel anlegen, dann zweimal unterschreiben).", "Step 1 of 3\n\nWindows is now asking for PIN, face or fingerprint.\nPlease CONFIRM – on the first run up to three times (create key, then sign twice)."));
    if let Err(e) = hello_unlock() {
        note(false, &tf!("Die Bestätigung hat den Schlüssel nicht freigegeben: {e}", "Confirmation did not release the key: {e}"));
        return (lines, false);
    }
    note(!locked(), t!("Bestätigt: Windows Hello hat den Schlüssel freigegeben", "Confirmed: Windows Hello released the key"));
    note(read(&old).as_deref() == Some(secret) && raw(&old).contains("hello-aes256gcm"), t!("Die Datei im alten Schutz ist auf den Hello-Schlüssel umgestellt und lesbar", "The file under the old protection has been converted to the Hello key and is readable"));
    let written = write(&new, secret).is_ok();
    note(written && raw(&new).contains("hello-aes256gcm") && !raw(&new).contains("kein-echtes-kennwort") && read(&new).as_deref() == Some(secret), t!("Neue Dateien: mit dem Hello-Schlüssel verschlüsselt, auf der Platte unlesbar, zurückgelesen", "New files: encrypted with the Hello key, unreadable on disk, read back"));
    note(crate::secrets::set(SERVICE, "probe", "geheim-probe") && crate::secrets::get(SERVICE, "probe").as_deref() == Some("geheim-probe"), t!("Geheimnisse des Abgleichs liegen in der geschützten Datei, nicht in der Windows-Anmeldeinformationsverwaltung", "The sync secrets are kept in the protected file, not in Windows Credential Manager"));

    lock();
    note(read(&new).is_none() && read(&old).is_none(), t!("Gesperrt: keine Datei lässt sich öffnen", "Locked: no file can be opened"));
    note(write(&new, "x").is_err() && raw(&new).contains("hello-aes256gcm"), t!("Gesperrt: es wird nichts geschrieben, die Datei bleibt", "Locked: nothing is written, the file stays"));
    note(crate::secrets::get(SERVICE, "probe").is_none(), t!("Gesperrt: kein Geheimnis des Abgleichs wird herausgegeben", "Locked: no sync secret is released"));

    tell(t!("Schritt 2 von 3\n\nWindows fragt erneut.\nBitte diesmal ABBRECHEN.", "Step 2 of 3\n\nWindows is asking again.\nThis time please CANCEL."));
    match hello_unlock() {
        Err(_) => note(locked() && read(&new).is_none(), t!("Abgebrochen: es bleibt gesperrt", "Canceled: it stays locked")),
        Ok(()) => {
            note(false, t!("Die Abfrage wurde bestätigt statt abgebrochen – dieser Schritt ist nicht geprüft", "The prompt was confirmed instead of cancelled – this step is not verified"));
            lock();
        }
    }

    tell(t!("Schritt 3 von 3\n\nWindows fragt ein letztes Mal.\nBitte BESTÄTIGEN.", "Step 3 of 3\n\nWindows is asking one last time.\nPlease CONFIRM."));
    match hello_unlock() {
        Ok(()) => note(read(&new).as_deref() == Some(secret) && crate::secrets::get(SERVICE, "probe").as_deref() == Some("geheim-probe"), t!("Erneut bestätigt: Dateien und Geheimnisse sind wieder offen", "Confirmed again: files and secrets are open again")),
        Err(e) => note(false, &tf!("Die erneute Bestätigung hat nicht geöffnet: {e}", "The renewed confirmation did not open: {e}")),
    }
    lock();
    (lines, good)
}

#[cfg(not(windows))]
pub fn self_check(_tell: &dyn Fn(&str)) -> (Vec<String>, bool) {
    (vec![t!("Die Tresorprüfung gibt es nur unter Windows (dort gibt Windows Hello den Schlüssel frei).", "The vault check is only available on Windows (where Windows Hello releases the key).").into()], false)
}

#[allow(dead_code)]
/// Reads the key from the keychain, creating it on first use. The real thing; checked
/// by `remotes_commander --keychain-test`.
pub fn keychain_key() -> Result<[u8; 32], String> {
    let entry = keyring::Entry::new("Remotes Commander", "lokale-daten").map_err(|e| tf!("Der Schlüsselbund ist nicht erreichbar: {e}", "The keychain is not reachable: {e}"))?;
    let parse = |text: String| -> Result<[u8; 32], String> {
        let bytes = BASE64_STANDARD.decode(text.trim()).map_err(|_| t!("Der Schlüssel im Schlüsselbund ist beschädigt.", "The key in the keychain is damaged.").to_string())?;
        <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| t!("Der Schlüssel im Schlüsselbund ist beschädigt.", "The key in the keychain is damaged.").to_string())
    };
    match entry.get_password() {
        Ok(text) => parse(text),
        Err(keyring::Error::NoEntry) => {
            let mut k = [0u8; 32];
            getrandom::fill(&mut k).map_err(|e| e.to_string())?;
            entry.set_password(&BASE64_STANDARD.encode(k)).map_err(|e| tf!("Der Schlüsselbund nimmt den Schlüssel nicht an: {e}", "The keychain does not accept the key: {e}"))?;
            // Read it back: what counts is what the keychain really holds.
            parse(entry.get_password().map_err(|e| tf!("Der Schlüsselbund gibt den Schlüssel nicht zurück: {e}", "The keychain does not return the key: {e}"))?)
        }
        Err(e) => Err(tf!("Der Schlüsselbund gibt den Schlüssel nicht heraus: {e}", "The keychain does not release the key: {e}")),
    }
}

/// nonce (12 bytes) + ciphertext with tag.
#[allow(dead_code)]
fn aes_seal(key: &[u8; 32], plain: &[u8]) -> Result<Vec<u8>, String> {
    use aes_gcm::Aes256Gcm;
    use aes_gcm::aead::{Aead, KeyInit};
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?;
    let n = aes_gcm::Nonce::try_from(&nonce[..]).map_err(|_| "Nonce".to_string())?;
    let data = cipher.encrypt(&n, plain).map_err(|_| t!("Verschlüsselung fehlgeschlagen", "Encryption failed").to_string())?;
    Ok([nonce.as_slice(), data.as_slice()].concat())
}

fn aes_open(key: &[u8; 32], blob: &[u8]) -> Option<Vec<u8>> {
    use aes_gcm::Aes256Gcm;
    use aes_gcm::aead::{Aead, KeyInit};
    if blob.len() < 12 {
        return None;
    }
    let (nonce, data) = blob.split_at(12);
    let cipher = Aes256Gcm::new_from_slice(key).ok()?;
    let n = aes_gcm::Nonce::try_from(nonce).ok()?;
    cipher.decrypt(&n, data).ok()
}

/// Until 2.2.10 the Windows files were sealed like this; kept for `--tresor-check`,
/// which shows that such a file is no longer what the app writes.
#[cfg(windows)]
#[allow(dead_code)]
fn dpapi_seal(plain: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData};
    let input = CRYPT_INTEGER_BLOB { cbData: plain.len() as u32, pbData: plain.as_ptr() as *mut u8 };
    let entropy = CRYPT_INTEGER_BLOB { cbData: ENTROPY.len() as u32, pbData: ENTROPY.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(&input, windows::core::w!("SSH Commander"), Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut core::ffi::c_void)));
        Some(bytes)
    }
}

#[cfg(windows)]
fn dpapi_open(blob: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData};
    let input = CRYPT_INTEGER_BLOB { cbData: blob.len() as u32, pbData: blob.as_ptr() as *mut u8 };
    let entropy = CRYPT_INTEGER_BLOB { cbData: ENTROPY.len() as u32, pbData: ENTROPY.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&input, None, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut core::ffi::c_void)));
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The store of the last failed save is one for the whole program: the tests that
    /// look into it take turns, or one empties it under the other's hands.
    static ERROR_STORE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn error_store() -> std::sync::MutexGuard<'static, ()> {
        ERROR_STORE.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("rc-protect-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn round_trip_and_old_plain_files() {
        let d = dir("rund");
        let p = d.join("vault.json");
        write(&p, r#"{"hosts":[{"label":"geheim","password":"hunter2"}]}"#).unwrap();
        let raw = std::fs::read_to_string(&p).unwrap();
        assert!(!raw.contains("geheim") && !raw.contains("hunter2"), "must not be readable on disk");
        assert!(is_protected(&p));
        assert_eq!(read(&p).unwrap(), r#"{"hosts":[{"label":"geheim","password":"hunter2"}]}"#);
        // A plain file from an earlier version still opens – and is encrypted by the next save.
        std::fs::write(&p, r#"{"hosts":[]}"#).unwrap();
        assert_eq!(read(&p).unwrap(), r#"{"hosts":[]}"#);
        assert!(!is_protected(&p));
        write(&p, &read(&p).unwrap()).unwrap();
        assert!(is_protected(&p));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The protection fails: nothing is written in the clear, the last protected state
    /// is still there, and the failure is reported.
    #[test]
    fn a_failed_protection_keeps_the_last_protected_state() {
        let _turn = error_store();
        let d = dir("fehler");
        let p = d.join("vault.json");
        write(&p, r#"{"stand":"alt"}"#).unwrap();
        let before = std::fs::read_to_string(&p).unwrap();
        let _ = take_error();
        BROKEN.with(|b| b.set(true));
        assert!(write(&p, r#"{"stand":"neu","password":"hunter2"}"#).is_err());
        BROKEN.with(|b| b.set(false));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), before);
        assert_eq!(read(&p).unwrap(), r#"{"stand":"alt"}"#);
        assert!(take_error().unwrap().contains("letzte geschützte Stand"));
        assert!(take_error().is_none());
        // Nothing with the new content lies around, not even a temporary file.
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            assert!(!std::fs::read_to_string(e.path()).unwrap_or_default().contains("hunter2"), "{:?}", e.path());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The AES form (the Mac's): tampering is noticed, another key opens nothing.
    #[test]
    fn the_keychain_form_is_authenticated() {
        let key = *b"0123456789abcdef0123456789abcdef";
        let blob = aes_seal(&key, b"geheim").unwrap();
        assert_eq!(aes_open(&key, &blob).unwrap(), b"geheim");
        assert!(!blob.windows(6).any(|w| w == b"geheim"));
        let mut bad = blob.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(aes_open(&key, &bad).is_none());
        assert!(aes_open(b"ffffffffffffffffffffffffffffffff", &blob).is_none());
        assert!(aes_open(&key, b"kurz").is_none());
        // Two saves of the same text differ (fresh nonce).
        assert_ne!(aes_seal(&key, b"geheim").unwrap(), blob);
    }

    /// The master password: set once, then only the same one opens.
    #[test]
    fn the_master_password_gives_the_same_key_and_refuses_a_wrong_one() {
        let d = dir("master");
        let p = d.join("schutz.json");
        assert!(master_create_in(&p, "kurz").unwrap_err().contains("mindestens"));
        let k = master_create_in(&p, "richtig-langes-kennwort").unwrap();
        // Nothing of the password or the key is in the file.
        let raw = std::fs::read_to_string(&p).unwrap();
        assert!(!raw.contains("richtig") && !raw.contains(&BASE64_STANDARD.encode(k)));
        assert_eq!(master_unlock_in(&p, "richtig-langes-kennwort").unwrap(), k);
        assert_eq!(master_unlock_in(&p, "falsches-kennwort-1").unwrap_err(), "Das Master-Kennwort stimmt nicht.");
        // Set only once: a second one would leave the data of the first unreadable.
        assert!(master_create_in(&p, "noch-ein-kennwort").is_err());
        assert!(master_unlock_in(&d.join("fehlt.json"), "x").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A protected file this computer can't open is set aside before it is replaced.
    #[test]
    fn an_unreadable_protected_file_is_set_aside() {
        let d = dir("fremd");
        let p = d.join("vault.json");
        std::fs::write(&p, r#"{"format":"ssh-commander-local","protection":"unbekannt","data":"AAAA"}"#).unwrap();
        assert!(read(&p).is_none());
        write(&p, r#"{"neu":true}"#).unwrap();
        assert_eq!(read(&p).unwrap(), r#"{"neu":true}"#);
        let aside: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".unlesbar-")).collect();
        assert_eq!(aside.len(), 1);
        assert!(std::fs::read_to_string(aside[0].path()).unwrap().contains("unbekannt"));
        let _ = std::fs::remove_dir_all(&d);
    }

    // ── Hello mode ──────────────────────────────────────────────────────

    /// Stands in for Windows Hello: signs like a fixed key pair would (the same
    /// signature for the same challenge), counts how often it was asked.
    fn signer<'a>(secret: &'static [u8], asked: &'a std::cell::Cell<u32>) -> impl Fn(&[u8]) -> Result<Vec<u8>, String> + 'a {
        move |challenge: &[u8]| {
            use sha2::{Digest, Sha256};
            asked.set(asked.get() + 1);
            let mut h = Sha256::new();
            h.update(secret);
            h.update(challenge);
            Ok(h.finalize().to_vec())
        }
    }

    /// Sets the hello mode for this test thread and puts it back at the end.
    struct Hello;
    impl Hello {
        fn set(state: Option<[u8; 32]>) -> Hello {
            HELLO_TEST.with(|h| h.set(Some(state)));
            Hello
        }
    }
    impl Drop for Hello {
        fn drop(&mut self) {
            HELLO_TEST.with(|h| h.set(None));
        }
    }

    /// The key of the files comes back only through the signature of the same Hello
    /// key – and hello.json alone gives nothing away.
    #[test]
    fn only_the_same_hello_key_releases_the_file_key() {
        let d = dir("hello");
        let p = d.join("hello.json");
        let asked = std::cell::Cell::new(0);
        let k = hello_create_in(&p, &signer(b"rechner1", &asked), None).unwrap();
        assert_eq!(asked.get(), 2, "binding signs twice to see that the signature repeats");
        let raw = std::fs::read_to_string(&p).unwrap();
        assert!(!raw.contains(&BASE64_STANDARD.encode(k)), "the key is not in the file");
        assert_eq!(hello_unlock_in(&p, &signer(b"rechner1", &asked)).unwrap(), k);
        assert_eq!(asked.get(), 3, "every unlock asks Windows Hello once");
        // Another key pair (Hello set up anew, another PC, another user): nothing.
        assert!(hello_unlock_in(&p, &signer(b"anderer-pc", &asked)).unwrap_err().contains("passt nicht"));
        // Bound only once: a second binding would leave the files of the first closed.
        assert!(hello_create_in(&p, &signer(b"rechner1", &asked), None).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Cancelled, failed or not available: no key, and nothing is set up.
    #[test]
    fn without_the_confirmation_there_is_no_key() {
        let d = dir("hello-nein");
        let p = d.join("hello.json");
        let refused = |_: &[u8]| -> Result<Vec<u8>, String> { Err("Nicht bestätigt.".into()) };
        assert_eq!(hello_create_in(&p, &refused, None).unwrap_err(), "Nicht bestätigt.");
        assert!(!p.exists(), "a refused binding leaves nothing behind");
        let asked = std::cell::Cell::new(0);
        hello_create_in(&p, &signer(b"rechner1", &asked), None).unwrap();
        assert_eq!(hello_unlock_in(&p, &refused).unwrap_err(), "Nicht bestätigt.");
        // Someone edits the challenge in the file: the signature is another, no key.
        let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        v["challenge"] = BASE64_STANDARD.encode([7u8; 32]).into();
        std::fs::write(&p, v.to_string()).unwrap();
        assert!(hello_unlock_in(&p, &signer(b"rechner1", &asked)).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A signature that differs from one time to the next could never open the
    /// wrapping again: then nothing is bound, and the files stay as they were.
    #[test]
    fn a_signature_that_does_not_repeat_binds_nothing() {
        let d = dir("hello-wechsel");
        let p = d.join("hello.json");
        let n = std::cell::Cell::new(0u8);
        let changing = |_: &[u8]| -> Result<Vec<u8>, String> {
            n.set(n.get() + 1);
            Ok(vec![n.get(); 256])
        };
        assert!(hello_create_in(&p, &changing, None).unwrap_err().contains("gleichbleibende"));
        assert!(!p.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Locked: nothing protected is read, nothing is written, the file on disk stays –
    /// and no failure is reported for it. Confirmed again: all as before.
    #[test]
    fn locked_means_closed_in_both_directions() {
        let _turn = error_store();
        let d = dir("hello-zu");
        let p = d.join("vault.json");
        let key = *b"der-schluessel-den-hello-freigab";
        let hello = Hello::set(Some(key));
        assert!(hello_mode() && !locked());
        write(&p, r#"{"password":"hunter2"}"#).unwrap();
        let raw = std::fs::read_to_string(&p).unwrap();
        assert!(raw.contains("hello-aes256gcm") && !raw.contains("hunter2"));
        drop(hello);

        let hello = Hello::set(None);
        assert!(locked());
        assert!(read(&p).is_none(), "locked: the file does not open");
        assert!(!available());
        let _ = take_error();
        assert!(write(&p, r#"{"password":"neu"}"#).is_err());
        assert!(take_error().is_none(), "being locked is not a failed save");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), raw, "the file is untouched");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "nothing set aside, nothing temporary");
        assert!(matches!(warm(), Warm::NeedsHello { .. }));
        drop(hello);

        let _hello = Hello::set(Some(key));
        assert!(matches!(warm(), Warm::Ready));
        assert_eq!(read(&p).unwrap(), r#"{"password":"hunter2"}"#);
        // Another key (not the one Hello released for this folder) opens nothing.
        HELLO_TEST.with(|h| h.set(Some(Some(*b"ein-ganz-anderer-schluessel-32by"))));
        assert!(read(&p).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Files from before the hello mode are sealed with the released key – only those,
    /// and one that does not open stays as it is.
    #[test]
    fn older_files_are_converted_once_the_key_is_there() {
        let d = dir("hello-alt");
        let old = |text: &str| serde_json::json!({ "format": FORMAT, "protection": "alt", "data": BASE64_STANDARD.encode(text.as_bytes()) }).to_string();
        std::fs::write(d.join("vault.json"), old(r#"{"hosts":[1]}"#)).unwrap();
        std::fs::write(d.join("sync.json"), old(r#"{"enabled":true}"#)).unwrap();
        std::fs::write(d.join("kaputt.json"), old("geht nicht auf")).unwrap();
        std::fs::write(d.join("security.json"), r#"{"hello":true}"#).unwrap();
        let _hello = Hello::set(Some(*b"der-schluessel-den-hello-freigab"));
        write(&d.join("neu.json"), "schon neu").unwrap();
        let new_before = std::fs::read_to_string(d.join("neu.json")).unwrap();
        let open_old = |blob: &[u8]| (blob != b"geht nicht auf").then(|| blob.to_vec());
        assert_eq!(convert_in(&d, "alt", &open_old), 2);
        assert_eq!(read(&d.join("vault.json")).unwrap(), r#"{"hosts":[1]}"#);
        assert_eq!(read(&d.join("sync.json")).unwrap(), r#"{"enabled":true}"#);
        assert!(std::fs::read_to_string(d.join("vault.json")).unwrap().contains("hello-aes256gcm"));
        assert!(std::fs::read_to_string(d.join("kaputt.json")).unwrap().contains("\"alt\""), "kept for the next try");
        assert_eq!(std::fs::read_to_string(d.join("security.json")).unwrap(), r#"{"hello":true}"#);
        assert_eq!(std::fs::read_to_string(d.join("neu.json")).unwrap(), new_before);
        // A second run finds nothing left to do but the one that does not open.
        assert_eq!(convert_in(&d, "alt", &open_old), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_master_password_and_windows_hello_release_the_same_key() {
        let dir = std::env::temp_dir().join(format!("rc-fern-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (hello, remote) = (dir.join("hello.json"), dir.join("fernzugang.json"));
        let sign = |c: &[u8]| -> Result<Vec<u8>, String> { Ok([b"signatur von rechner1 ".as_slice(), c].concat()) };
        // Bound at the PC, then a master password set while open.
        let k = hello_create_in(&hello, &sign, None).unwrap();
        assert!(remote_wrap_in(&remote, "kurz", &k).is_err());
        remote_wrap_in(&remote, "ein langes kennwort", &k).unwrap();
        assert_eq!(remote_unwrap_in(&remote, "ein langes kennwort").unwrap(), k);
        assert_eq!(hello_unlock_in(&hello, &sign).unwrap(), k);
        assert_eq!(remote_unwrap_in(&remote, "ein falsches kennwort").unwrap_err(), "Das Master-Kennwort stimmt nicht.");
        // What one way sealed, the other opens.
        let sealed = aes_seal(&remote_unwrap_in(&remote, "ein langes kennwort").unwrap(), b"hosts").unwrap();
        assert_eq!(aes_open(&hello_unlock_in(&hello, &sign).unwrap(), &sealed).unwrap(), b"hosts");
        // A new password replaces the old one, the key stays.
        remote_wrap_in(&remote, "ein neues kennwort", &k).unwrap();
        assert!(remote_unwrap_in(&remote, "ein langes kennwort").is_err());
        assert_eq!(remote_unwrap_in(&remote, "ein neues kennwort").unwrap(), k);
        // The other order: set up by the master password, Windows Hello bound to that key later.
        std::fs::remove_file(&hello).unwrap();
        assert_eq!(hello_create_in(&hello, &sign, Some(k)).unwrap(), k);
        assert_eq!(hello_unlock_in(&hello, &sign).unwrap(), k);
        assert!(!std::fs::read_to_string(&remote).unwrap().contains("kennwort"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
