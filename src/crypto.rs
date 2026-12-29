//! Encrypted exchange file (".sshc"): all app data, optionally the SSH key pairs.
//! Password → PBKDF2-HMAC-SHA256 (600 000 rounds) → 256-bit key → AES-256-GCM.
//! Both steps are built into iOS (CommonCrypto, CryptoKit), so the planned iOS
//! version can read the file without extra libraries; see EXPORT-FORMAT.md.
//! Files written with Argon2id (early test builds) can still be opened.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::Aes256Gcm;
use base64::prelude::{BASE64_STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::model::Vault;

pub const FORMAT: &str = "ssh-commander-export";
pub const EXTENSION: &str = "sshc";
pub const ROUNDS: u32 = 600_000;

#[derive(Clone, Serialize, Deserialize)]
pub struct KeyFile {
    pub name: String,
    pub private: String,
    pub public: String,
}

/// What sits inside the encryption.
#[derive(Serialize, Deserialize)]
pub struct Contents {
    pub app: String,
    pub version: u32,
    pub created: u64,
    pub vault: Vault,
    #[serde(default)]
    pub keys: Vec<KeyFile>,
    /// Contents of ~/.ssh/config, if included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_config: Option<String>,
    /// Contents of ~/.ssh/known_hosts, if included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_hosts: Option<String>,
    /// Only in the shared sync file: revision and the registered devices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<SyncInfo>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SyncInfo {
    /// Goes up by one with every write.
    pub revision: u64,
    /// Device id of the last writer.
    pub writer: String,
    pub devices: Vec<Device>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// "windows", "macos", "ios", …
    pub platform: String,
    pub last_seen: u64,
}

/// The derived key of a sync file, so the slow password step runs once, not on every write.
#[derive(Clone)]
pub struct KeyCache {
    password: String,
    salt: Vec<u8>,
    rounds: u32,
    key: [u8; 32],
}

impl KeyCache {
    fn get(cache: &mut Option<KeyCache>, password: &str, salt: &[u8], rounds: u32) -> [u8; 32] {
        if let Some(c) = cache {
            if c.password == password && c.salt == salt && c.rounds == rounds {
                return c.key;
            }
        }
        let key = derive_pbkdf2(password, salt, rounds);
        *cache = Some(KeyCache { password: password.to_string(), salt: salt.to_vec(), rounds, key });
        key
    }
}

/// Like `encrypt`, but reuses the salt and key of `cache` (a fresh nonce every time).
pub fn seal_cached(contents: &Contents, password: &str, cache: &mut Option<KeyCache>) -> Result<String, String> {
    let (salt, rounds) = match cache {
        Some(c) if c.password == password => (c.salt.clone(), c.rounds),
        _ => {
            let mut s = [0u8; 16];
            getrandom::fill(&mut s).map_err(|e| e.to_string())?;
            (s.to_vec(), ROUNDS)
        }
    };
    let key = KeyCache::get(cache, password, &salt, rounds);
    seal(contents, &key, &salt, rounds)
}

/// Like `decrypt`, but keeps the derived key for the next time.
pub fn open_cached(text: &str, password: &str, cache: &mut Option<KeyCache>) -> Result<Contents, String> {
    let env: Envelope = serde_json::from_str(text)
        .map_err(|_| t!("Die Sync-Datei ist keine Datei von Remotes! Commander.", "The sync file is not a file from Remotes! Commander.").to_string())?;
    if env.format != FORMAT || env.cipher != "aes-256-gcm" || env.kdf != "pbkdf2-sha256" || env.version > 1 {
        return decrypt(text, password);
    }
    let b = |s: &str| BASE64_STANDARD.decode(s).map_err(|_| t!("Die Datei ist beschädigt.", "The file is damaged.").to_string());
    let (salt, nonce, data) = (b(&env.salt)?, b(&env.nonce)?, b(&env.data)?);
    let rounds = env.rounds.filter(|r| (1_000..=10_000_000).contains(r)).ok_or(t!("Die Datei ist beschädigt.", "The file is damaged."))?;
    let key = KeyCache::get(cache, password, &salt, rounds);
    open_with(&key, &nonce, &data)
}

fn seal(contents: &Contents, key: &[u8; 32], salt: &[u8], rounds: u32) -> Result<String, String> {
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?;
    let plain = serde_json::to_vec(contents).map_err(|e| e.to_string())?;
    let n = aes_gcm::Nonce::try_from(&nonce[..]).map_err(|_| "Nonce".to_string())?;
    let data = cipher.encrypt(&n, plain.as_slice()).map_err(|_| t!("Verschlüsselung fehlgeschlagen", "Encryption failed").to_string())?;
    let env = Envelope {
        format: FORMAT.into(),
        version: 1,
        kdf: "pbkdf2-sha256".into(),
        rounds: Some(rounds),
        m_cost: None,
        t_cost: None,
        p_cost: None,
        salt: BASE64_STANDARD.encode(salt),
        cipher: "aes-256-gcm".into(),
        nonce: BASE64_STANDARD.encode(nonce),
        data: BASE64_STANDARD.encode(data),
    };
    serde_json::to_string_pretty(&env).map_err(|e| e.to_string())
}

fn open_with(key: &[u8; 32], nonce: &[u8], data: &[u8]) -> Result<Contents, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?;
    let n = aes_gcm::Nonce::try_from(nonce).map_err(|_| t!("Die Datei ist beschädigt.", "The file is damaged.").to_string())?;
    let plain = cipher
        .decrypt(&n, data)
        .map_err(|_| t!("Falsches Passwort – oder die Datei wurde verändert.", "Wrong password – or the file was modified.").to_string())?;
    serde_json::from_slice(&plain).map_err(|_| t!("Der Inhalt der Datei ist unlesbar.", "The file's content is unreadable.").to_string())
}

/// The file as stored.
#[derive(Serialize, Deserialize)]
struct Envelope {
    format: String,
    version: u32,
    kdf: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rounds: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    m_cost: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    t_cost: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    p_cost: Option<u32>,
    salt: String,
    cipher: String,
    nonce: String,
    data: String,
}

/// The cost a file may ask for: a changed one can't make the app hang or take all memory.
pub fn argon2_sane(m: u32, t: u32, p: u32) -> bool {
    m <= 1 << 21 && (1..=20).contains(&t) && (1..=16).contains(&p)
}

fn derive_pbkdf2(password: &str, salt: &[u8], rounds: u32) -> [u8; 32] {
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), salt, rounds, &mut key);
    key
}

pub(crate) fn derive_argon2(password: &str, salt: &[u8], m: u32, t: u32, p: u32) -> Result<[u8; 32], String> {
    let params = argon2::Params::new(m, t, p, Some(32)).map_err(|e| e.to_string())?;
    let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut key = [0u8; 32];
    a.hash_password_into(password.as_bytes(), salt, &mut key).map_err(|e| e.to_string())?;
    Ok(key)
}

pub fn encrypt(contents: &Contents, password: &str) -> Result<String, String> {
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let key = derive_pbkdf2(password, &salt, ROUNDS);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?;
    let plain = serde_json::to_vec(contents).map_err(|e| e.to_string())?;
    let n = aes_gcm::Nonce::try_from(&nonce[..]).map_err(|_| "Nonce".to_string())?;
    let data = cipher.encrypt(&n, plain.as_slice()).map_err(|_| t!("Verschlüsselung fehlgeschlagen", "Encryption failed").to_string())?;
    let env = Envelope {
        format: FORMAT.into(),
        version: 1,
        kdf: "pbkdf2-sha256".into(),
        rounds: Some(ROUNDS),
        m_cost: None,
        t_cost: None,
        p_cost: None,
        salt: BASE64_STANDARD.encode(salt),
        cipher: "aes-256-gcm".into(),
        nonce: BASE64_STANDARD.encode(nonce),
        data: BASE64_STANDARD.encode(data),
    };
    serde_json::to_string_pretty(&env).map_err(|e| e.to_string())
}

pub fn decrypt(text: &str, password: &str) -> Result<Contents, String> {
    let env: Envelope = serde_json::from_str(text)
        .map_err(|_| t!("Das ist keine Exportdatei von Remotes! Commander.", "This is not an export file from Remotes! Commander.").to_string())?;
    if env.format != FORMAT || env.cipher != "aes-256-gcm" {
        return Err(t!("Das ist keine Exportdatei von Remotes! Commander.", "This is not an export file from Remotes! Commander.").into());
    }
    if env.version > 1 {
        return Err(t!("Diese Datei stammt aus einer neueren Version. Bitte Remotes! Commander aktualisieren.", "This file comes from a newer version. Please update Remotes! Commander.").into());
    }
    let b = |s: &str| BASE64_STANDARD.decode(s).map_err(|_| t!("Die Datei ist beschädigt.", "The file is damaged.").to_string());
    let (salt, nonce, data) = (b(&env.salt)?, b(&env.nonce)?, b(&env.data)?);
    let broken = || t!("Die Datei ist beschädigt.", "The file is damaged.").to_string();
    // Costs are capped so a foreign file can't make the app hang.
    let key = match env.kdf.as_str() {
        "pbkdf2-sha256" => {
            let r = env.rounds.ok_or_else(broken)?;
            if !(1_000..=10_000_000).contains(&r) {
                return Err(broken());
            }
            derive_pbkdf2(password, &salt, r)
        }
        "argon2id" => {
            let (m, t, p) = (env.m_cost.ok_or_else(broken)?, env.t_cost.ok_or_else(broken)?, env.p_cost.ok_or_else(broken)?);
            if !argon2_sane(m, t, p) {
                return Err(broken());
            }
            derive_argon2(password, &salt, m, t, p)?
        }
        _ => return Err(t!("Das ist keine Exportdatei von Remotes! Commander.", "This is not an export file from Remotes! Commander.").into()),
    };
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?;
    let n = aes_gcm::Nonce::try_from(&nonce[..]).map_err(|_| t!("Die Datei ist beschädigt.", "The file is damaged.").to_string())?;
    let plain = cipher
        .decrypt(&n, data.as_slice())
        .map_err(|_| t!("Falsches Passwort – oder die Datei wurde verändert.", "Wrong password – or the file was modified.").to_string())?;
    serde_json::from_slice(&plain).map_err(|_| t!("Der Inhalt der Datei ist unlesbar.", "The file's content is unreadable.").to_string())
}

/// Seals any text under a format name of its own (the snippet export, say), with the
/// backup's method: PBKDF2-HMAC-SHA256 and AES-256-GCM. A file sealed so is never
/// taken for a backup, nor the other way round.
pub fn seal_text(plain: &str, password: &str, format: &str) -> Result<String, String> {
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let key = derive_pbkdf2(password, &salt, ROUNDS);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?;
    let n = aes_gcm::Nonce::try_from(&nonce[..]).map_err(|_| "Nonce".to_string())?;
    let data = cipher.encrypt(&n, plain.as_bytes()).map_err(|_| t!("Verschlüsselung fehlgeschlagen", "Encryption failed").to_string())?;
    let env = Envelope {
        format: format.into(),
        version: 1,
        kdf: "pbkdf2-sha256".into(),
        rounds: Some(ROUNDS),
        m_cost: None,
        t_cost: None,
        p_cost: None,
        salt: BASE64_STANDARD.encode(salt),
        cipher: "aes-256-gcm".into(),
        nonce: BASE64_STANDARD.encode(nonce),
        data: BASE64_STANDARD.encode(data),
    };
    serde_json::to_string_pretty(&env).map_err(|e| e.to_string())
}

/// The text is sealed with `seal_text` under this format name.
pub fn is_sealed(text: &str, format: &str) -> bool {
    serde_json::from_str::<Envelope>(text.trim()).is_ok_and(|e| e.format == format)
}

pub fn open_text(text: &str, password: &str, format: &str) -> Result<String, String> {
    let env: Envelope = serde_json::from_str(text.trim()).map_err(|_| t!("Die Datei ist beschädigt.", "The file is damaged.").to_string())?;
    if env.format != format || env.cipher != "aes-256-gcm" || env.kdf != "pbkdf2-sha256" {
        return Err(t!("Diese Datei ist anders verschlüsselt.", "This file is encrypted differently.").into());
    }
    let broken = || t!("Die Datei ist beschädigt.", "The file is damaged.").to_string();
    let b = |s: &str| BASE64_STANDARD.decode(s).map_err(|_| broken());
    let (salt, nonce, data) = (b(&env.salt)?, b(&env.nonce)?, b(&env.data)?);
    let rounds = env.rounds.filter(|r| (1_000..=10_000_000).contains(r)).ok_or_else(broken)?;
    let key = derive_pbkdf2(password, &salt, rounds);
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?;
    let n = aes_gcm::Nonce::try_from(&nonce[..]).map_err(|_| broken())?;
    let plain = cipher.decrypt(&n, data.as_slice()).map_err(|_| t!("Falsches Passwort – oder die Datei wurde verändert.", "Wrong password – or the file was modified.").to_string())?;
    String::from_utf8(plain).map_err(|_| broken())
}

#[cfg(test)]
mod tests {
    #[test]
    fn sealed_text_opens_only_with_its_password_and_format() {
        let sealed = super::seal_text("geheim und mehrzeilig\nzweite Zeile", "pw-1", "probe-format").unwrap();
        assert!(super::is_sealed(&sealed, "probe-format") && !super::is_sealed(&sealed, super::FORMAT));
        assert_eq!(super::open_text(&sealed, "pw-1", "probe-format").unwrap(), "geheim und mehrzeilig\nzweite Zeile");
        assert!(super::open_text(&sealed, "falsch", "probe-format").unwrap_err().contains("Falsches Passwort"));
        assert!(super::open_text(&sealed, "pw-1", "anderes").is_err());
        assert!(!sealed.contains("geheim"));
    }

    #[test]
    fn round_trip() {
        let c = super::Contents {
            app: "SSH Commander".into(),
            version: 1,
            created: 0,
            vault: crate::model::Vault::demo(),
            keys: vec![super::KeyFile { name: "k".into(), private: "p".into(), public: "q".into() }],
            ssh_config: Some("Host a\n  HostName 192.0.2.1\n".into()),
            known_hosts: None,
            sync: None,
        };
        let text = super::encrypt(&c, "geheim").unwrap();
        let back = super::decrypt(&text, "geheim").unwrap();
        assert_eq!(back.vault.hosts.len(), c.vault.hosts.len());
        assert_eq!(back.keys[0].private, "p");
        assert_eq!(back.ssh_config.as_deref(), Some("Host a\n  HostName 192.0.2.1\n"));
        assert!(back.known_hosts.is_none());
        assert!(super::decrypt(&text, "falsch").is_err());
        assert!(text.contains("\"kdf\": \"pbkdf2-sha256\""));
    }

    #[test]
    fn pbkdf2_known_answer() {
        // RFC 7914 §11 test vector: PBKDF2-HMAC-SHA256("passwd", "salt", 1).
        let k = super::derive_pbkdf2("passwd", b"salt", 1);
        assert_eq!(k[..4], [0x55, 0xac, 0x04, 0x6e]);
    }

    /// The fixed test vector from docs/testvector (see docs/ONEDRIVE-DATEIFORMAT.md).
    #[test]
    fn opens_the_documented_test_vector() {
        let text = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/testvector/testvector.sshc"));
        let c = super::decrypt(text, "Testpasswort-123").unwrap();
        assert_eq!(c.vault.hosts[0].label, "Proxmox");
        assert_eq!(c.vault.hosts[0].id, 1793900000000001);
        assert_eq!(c.vault.snippets[0].command, "df -h");
        assert_eq!(c.sync.as_ref().unwrap().devices[0].name, "BUERO-PC");
        assert!(c.ssh_config.unwrap().contains("HostName 198.51.100.43"));
        assert!(super::decrypt(text, "falsch").is_err());
        let k = super::derive_pbkdf2("Testpasswort-123", &(0u8..16).collect::<Vec<u8>>(), 600_000);
        assert_eq!(k[..4], [0x19, 0x5b, 0x9b, 0x2e]);
    }

    /// Opens a backup written by another program from EXPORT-FORMAT.md alone.
    /// Runs only with SSHC_FOREIGN_BACKUP=<file> and SSHC_FOREIGN_PASSWORD set.
    #[test]
    fn opens_foreign_backup() {
        let (Ok(path), Ok(pw)) = (std::env::var("SSHC_FOREIGN_BACKUP"), std::env::var("SSHC_FOREIGN_PASSWORD"))
        else {
            return;
        };
        let text = std::fs::read_to_string(path).unwrap();
        let c = super::decrypt(&text, &pw).unwrap();
        assert_eq!(c.vault.hosts[0].label, "Von iOS");
        assert_eq!(c.vault.snippets[0].command, "uptime");
        assert_eq!(c.keys[0].name, "id_test");
        assert!(c.ssh_config.unwrap().contains("HostName 198.51.100.43"));
        assert!(super::decrypt(&text, "falsch").is_err());
    }
}
