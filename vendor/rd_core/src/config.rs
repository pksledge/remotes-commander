//! Server selection, following RustDesk's order (RustDesk 1.5.3,
//! libs/hbb_common/src/config.rs: `Config::get_rendezvous_server`).

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

pub const DEFAULT_RENDEZVOUS_SERVER: &str = "rs-ny.rustdesk.com";
/// RustDesk's own default (hbb_common/src/config.rs `RENDEZVOUS_PORT`).
pub const RENDEZVOUS_PORT: u16 = 21116;
pub const RELAY_PORT: u16 = RENDEZVOUS_PORT + 1;
pub const NAT_TEST_PORT: u16 = RENDEZVOUS_PORT - 1;

pub const OPT_CUSTOM_RENDEZVOUS: &str = "custom-rendezvous-server";
pub const OPT_RENDEZVOUS_SERVERS: &str = "rendezvous-servers";
pub const OPT_RELAY: &str = "relay-server";
pub const OPT_KEY: &str = "key";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerAddr {
    pub host: String,
    pub port: u16,
}

impl ServerAddr {
    /// Parses `host`, `host:port` or `[v6]:port`; a missing port gets `default_port`.
    pub fn parse(text: &str, default_port: u16) -> Option<Self> {
        let t = text.trim();
        if t.is_empty() {
            return None;
        }
        if let Some(rest) = t.strip_prefix('[') {
            let (host, tail) = rest.split_once(']')?;
            let port = match tail.strip_prefix(':') {
                Some(p) => p.parse().ok()?,
                None => default_port,
            };
            return Some(Self { host: host.to_string(), port });
        }
        match t.rsplit_once(':') {
            Some((h, p)) if !h.contains(':') => Some(Self { host: h.to_string(), port: p.parse().ok()? }),
            _ => Some(Self { host: t.to_string(), port: default_port }),
        }
    }
}

impl fmt::Display for ServerAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.host.contains(':') {
            write!(f, "[{}]:{}", self.host, self.port)
        } else {
            write!(f, "{}:{}", self.host, self.port)
        }
    }
}

/// Options by RustDesk's own names, plus a build-time override.
/// The `key` option is the server's *public* key; it is never printed.
#[derive(Clone, Default)]
pub struct Config {
    pub builtin_server: Option<String>,
    pub options: BTreeMap<String, String>,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown: BTreeMap<_, _> = self
            .options
            .iter()
            .map(|(k, v)| (k.as_str(), if k == OPT_KEY { "<gesetzt>" } else { v.as_str() }))
            .collect();
        f.debug_struct("Config").field("builtin_server", &self.builtin_server).field("options", &shown).finish()
    }
}

/// Where RustDesk keeps its settings for the signed-in user.
pub fn rustdesk_config_path() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Preferences/com.carriez.RustDesk/RustDesk2.toml"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("RustDesk").join("config").join("RustDesk2.toml"))
    } else {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/rustdesk/RustDesk2.toml"))
    }
}

/// Where this program keeps its own files.
pub fn app_data_dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/RemotesCommander"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("RemotesCommander"))
    } else {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/remotes-commander"))
    }
}

/// The platform name RustDesk peers expect.
pub fn platform_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "Mac OS"
    } else if cfg!(windows) {
        "Windows"
    } else {
        "Linux"
    }
}

impl Config {
    /// Reads the server settings (ID server, relay, key) of the installed
    /// RustDesk; `RD_CORE_KEY` in the environment overrides the key.
    pub fn from_rustdesk() -> Option<Self> {
        let text = std::fs::read_to_string(rustdesk_config_path()?).ok()?;
        let mut c = Self::default();
        c.load_options_toml(&text);
        if let Ok(k) = std::env::var("RD_CORE_KEY") {
            c.set(OPT_KEY, &k);
        }
        Some(c)
    }

    /// Whether a server key is set, without revealing it.
    pub fn key_status(&self) -> &'static str {
        match self.key() {
            "" => "kein Schlüssel",
            k if crate::rendezvous::server_public_key(k).is_some() => "Schlüssel gesetzt",
            _ => "Schlüssel ungültig",
        }
    }

    pub fn set(&mut self, key: &str, value: &str) {
        if value.trim().is_empty() {
            self.options.remove(key);
        } else {
            self.options.insert(key.to_string(), value.trim().to_string());
        }
    }

    pub fn get(&self, key: &str) -> &str {
        self.options.get(key).map(String::as_str).unwrap_or("")
    }

    /// The ID servers to try, in order.
    pub fn rendezvous_servers(&self) -> Vec<ServerAddr> {
        let parse_one = |s: &str| ServerAddr::parse(s, RENDEZVOUS_PORT);
        if let Some(s) = self.builtin_server.as_deref().and_then(parse_one) {
            return vec![s];
        }
        if let Some(s) = parse_one(self.get(OPT_CUSTOM_RENDEZVOUS)) {
            return vec![s];
        }
        let list: Vec<_> = self.get(OPT_RENDEZVOUS_SERVERS).split(',').filter_map(parse_one).collect();
        if !list.is_empty() {
            return list;
        }
        vec![ServerAddr { host: DEFAULT_RENDEZVOUS_SERVER.into(), port: RENDEZVOUS_PORT }]
    }

    /// The relay: the `relay-server` option, else the first ID server's host on the relay port.
    pub fn relay_server(&self) -> ServerAddr {
        if let Some(r) = ServerAddr::parse(self.get(OPT_RELAY), RELAY_PORT) {
            return r;
        }
        let first = &self.rendezvous_servers()[0];
        ServerAddr { host: first.host.clone(), port: first.port.wrapping_add(1) }
    }

    pub fn key(&self) -> &str {
        self.get(OPT_KEY)
    }

    /// Reads `key = 'value'` / `key = "value"` lines (a RustDesk2.toml `[options]` table).
    pub fn load_options_toml(&mut self, text: &str) {
        let mut in_options = false;
        for line in text.lines() {
            let l = line.trim();
            if l.starts_with('[') {
                in_options = l == "[options]";
                continue;
            }
            if !in_options {
                continue;
            }
            if let Some((k, v)) = l.split_once('=') {
                let v = v.trim().trim_matches(|c| c == '\'' || c == '"');
                self.set(k.trim().trim_matches(|c| c == '\'' || c == '"'), v);
            }
        }
    }

    pub fn to_options_toml(&self) -> String {
        let mut s = String::from("[options]\n");
        for (k, v) in &self.options {
            s.push_str(&format!("{k} = '{}'\n", v.replace('\'', "")));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order() {
        let mut c = Config::default();
        assert_eq!(c.rendezvous_servers()[0].host, DEFAULT_RENDEZVOUS_SERVER);
        c.set(OPT_RENDEZVOUS_SERVERS, "a.example, b.example:1234");
        assert_eq!(c.rendezvous_servers().len(), 2);
        assert_eq!(c.rendezvous_servers()[1].port, 1234);
        c.set(OPT_CUSTOM_RENDEZVOUS, "rustdesk.example.com");
        assert_eq!(c.rendezvous_servers()[0].to_string(), "rustdesk.example.com:21116");
        assert_eq!(c.relay_server().to_string(), "rustdesk.example.com:21117");
    }
}
