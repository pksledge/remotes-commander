//! What a host keeps for VNC: the options of RealVNC Connect's viewer that matter for
//! one connection (its parameter names and defaults), plus
//! which viewer starts it. The struct is meant to sit inside a Remotes! Commander
//! host as one field (`vnc: VncSettings`), next to its RDP and RustDesk fields.

use crate::vnc::des;
use serde::{Deserialize, Serialize};

/// RFB's base port: display N listens on 5900 + N (`HOST[:DISPLAY]`).
pub const BASE_PORT: u16 = 5900;

/// `host:N` means display N (port 5900 + N) only below this; from here on N is a port
/// (RealVNC's viewer treats `host:N` the same way).
pub const DISPLAY_LIMIT: u32 = 100;

/// The classic fixed VNC key ({23,82,107,6,35,78,88,7}, `vncauth.c` in TightVNC and
/// libvncserver), used to obscure passwords stored in VNC connection files.
pub const PASSWORD_KEY: [u8; 8] = [0x17, 0x52, 0x6B, 0x06, 0x23, 0x4E, 0x58, 0x07];

/// RealVNC's `Encryption` parameter: the five choices its viewer offers,
/// "Server" first as the default.
pub const ENCRYPTION: [(&str, &str); 5] = [
    ("Server", "Wie der Server es vorgibt"),
    ("AlwaysMaximum", "Immer maximal (256 Bit)"),
    ("AlwaysOn", "Immer an (128 Bit)"),
    ("PreferOn", "Wenn möglich an"),
    ("PreferOff", "Wenn möglich aus"),
];

/// `Quality` (default "Auto").
pub const QUALITY: [(&str, &str); 4] =
    [("Auto", "Automatisch"), ("High", "Hoch"), ("Medium", "Mittel"), ("Low", "Niedrig")];

/// `Scaling` (default "FitAutoAspect").
pub const SCALING: [(&str, &str); 3] =
    [("FitAutoAspect", "An Fenster anpassen"), ("Fit", "Strecken"), ("None", "Originalgröße (100 %)")];

/// Which program opens the connection on a double click.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Launcher {
    /// RealVNC Connect itself (speaks RealVNC's own encryption); falls back to the
    /// built-in viewer when it isn't installed.
    #[default]
    RealVnc,
    /// The viewer inside the tab (unencrypted VNC, see `crate::vnc::rfb`).
    BuiltIn,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VncSettings {
    /// VNC is offered for this host.
    pub enabled: bool,
    /// Port; 0 = 5900.
    pub port: u16,
    /// `UserName` (RealVNC system authentication); empty = VNC password only.
    pub username: String,
    /// The password. Remotes! Commander keeps it in its encrypted vault; it is only
    /// obscured (`obscure`) when handed to RealVNC in a connection file.
    pub password: String,
    pub encryption: String,
    pub quality: String,
    pub scaling: String,
    pub full_screen: bool,
    /// `Shared` (default 1): others stay connected while we are.
    pub shared: bool,
    /// View only: SendKeyEvents = SendPointerEvents = 0.
    pub view_only: bool,
    /// ClientCutText / ServerCutText.
    #[serde(skip)]
    pub clipboard: crate::safety::VncClipboard,
    pub launcher: Launcher,
    /// RealVNC Connect's program; empty = found by itself.
    pub realvnc_path: String,
}

impl Default for VncSettings {
    fn default() -> Self {
        VncSettings {
            enabled: true,
            port: 0,
            username: String::new(),
            password: String::new(),
            encryption: "Server".into(),
            quality: "Auto".into(),
            scaling: "FitAutoAspect".into(),
            full_screen: false,
            shared: true,
            view_only: false,
            clipboard: crate::safety::VncClipboard::In,
            launcher: Launcher::RealVnc,
            realvnc_path: String::new(),
        }
    }
}

impl VncSettings {
    pub fn port(&self) -> u16 {
        if self.port == 0 { BASE_PORT } else { self.port }
    }

    /// Where to connect: host and port from the address field by RealVNC's endpoint
    /// rules (`parse_endpoint`); without a port in the address, the port field (0 = 5900).
    pub fn endpoint(&self, address: &str) -> Result<(String, u16), String> {
        parse_endpoint(address.trim(), self.port())
    }

    /// RealVNC's address form for the connection file: `host` for 5900, `host::port`
    /// otherwise (a single colon would mean a display number), IPv6 in brackets.
    pub fn realvnc_address(&self, address: &str) -> String {
        let (host, port) = self.endpoint(address).unwrap_or_else(|_| (address.trim().to_string(), self.port()));
        let host = if host.contains(':') { format!("[{host}]") } else { host };
        if port == BASE_PORT { host } else { format!("{host}::{port}") }
    }

    /// The built-in viewer can only talk unencrypted VNC; these settings forbid that.
    pub fn needs_realvnc_encryption(&self) -> bool {
        matches!(encryption_mode(&self.encryption), Some(EncMode::AlwaysMaximum | EncMode::AlwaysOn))
    }
}

/// How an address is read, as RealVNC's viewer reads it:
/// - `[addr]` brackets an IPv6 address; a missing `]` or empty brackets is an error;
/// - `host::N` is port N; `host:N` is display N (port 5900 + N) when N < 100, else port N;
/// - no port gives `default_port`; an empty host is `localhost`;
/// - the port must be 1..=65535.
pub fn parse_endpoint(text: &str, default_port: u16) -> Result<(String, u16), String> {
    let (host, rest) = if let Some(inner) = text.strip_prefix('[') {
        let close = inner.find(']').ok_or(t!("Adresse: schließende Klammer ] fehlt", "Address: closing bracket ] is missing"))?;
        if close == 0 {
            return Err(t!("Adresse ist leer", "Address is empty").into());
        }
        (inner[..close].to_string(), &inner[close + 1..])
    } else {
        match text.find(':') {
            Some(i) => (text[..i].to_string(), &text[i..]),
            None => (text.to_string(), ""),
        }
    };
    let port: i64 = if let Some(after) = rest.strip_prefix(':') {
        let literal = after.starts_with(':');
        let digits = if literal { &after[1..] } else { after };
        if digits.is_empty() {
            default_port as i64
        } else {
            let n: i64 = digits.parse().map_err(|_| tf!("Ungültiger Port „{digits}“", "Invalid port “{digits}”"))?;
            if !literal && (0..DISPLAY_LIMIT as i64).contains(&n) { BASE_PORT as i64 + n } else { n }
        }
    } else if rest.is_empty() {
        default_port as i64
    } else {
        return Err(t!("Ungültige Adresse", "Invalid address").into());
    };
    if !(1..=65535).contains(&port) {
        return Err(tf!("Port {port} liegt nicht zwischen 1 und 65535", "Port {port} is not between 1 and 65535"));
    }
    let host = if host.is_empty() { "localhost".to_string() } else { host };
    Ok((host, port as u16))
}

/// RealVNC's encryption modes. "Server" isn't one of them:
/// the viewer then sends no list of its own and takes what the server offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncMode {
    AlwaysMaximum,
    AlwaysOn,
    PreferOn,
    PreferOff,
    AlwaysOff,
}

pub fn encryption_mode(name: &str) -> Option<EncMode> {
    Some(match name {
        "AlwaysMaximum" => EncMode::AlwaysMaximum,
        "AlwaysOn" => EncMode::AlwaysOn,
        "PreferOn" => EncMode::PreferOn,
        "PreferOff" => EncMode::PreferOff,
        "AlwaysOff" => EncMode::AlwaysOff,
        _ => return None,
    })
}

/// The open RFB security types the built-in viewer accepts, best first. Per mode:
/// AlwaysMaximum → RA2:256+ only, AlwaysOn →
/// RA2:128+ only, PreferOn → encrypted then unencrypted, PreferOff → unencrypted then
/// encrypted, AlwaysOff → unencrypted only; the unencrypted part adds type 1 for "None"
/// and type 2 for "VncAuth". Of all that the viewer can only speak 1 and 2.
pub fn open_security_types(encryption: &str, have_password: bool) -> Vec<u8> {
    match encryption_mode(encryption) {
        Some(EncMode::AlwaysMaximum | EncMode::AlwaysOn) => vec![],
        _ if have_password => vec![2, 1],
        _ => vec![1, 2],
    }
}

/// How RealVNC stores a password in a connection file: UTF-8, zero-padded to a multiple
/// of 8 (at least 8), each block DES-encrypted with the fixed key (key bits read lowest
/// first, as in classic VNC). A password with a byte >= 0x80 gets the four bytes
/// "UTF8" after the blocks; the whole buffer is then written as lowercase hex,
/// so the marker shows as "55544638".
pub fn obscure(plain: &str) -> String {
    let mut bytes = plain.as_bytes().to_vec();
    let len = bytes.len().max(1).div_ceil(8) * 8;
    bytes.resize(len, 0);
    let key = des::vnc_key(&PASSWORD_KEY);
    let mut out = Vec::with_capacity(len + 4);
    for chunk in bytes.chunks(8) {
        out.extend_from_slice(&des::encrypt_block(key, chunk.try_into().unwrap()));
    }
    if plain.bytes().any(|b| b >= 0x80) {
        out.extend_from_slice(b"UTF8");
    }
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// The password as the RFB VNC-authentication key: its first 8 bytes, zero-padded.
pub fn vnc_auth_response(password: &str, challenge: &[u8; 16]) -> [u8; 16] {
    let mut pw = password.as_bytes().to_vec();
    pw.resize(8, 0);
    let key = des::vnc_key(&pw);
    let mut out = [0u8; 16];
    for i in 0..2 {
        let block: [u8; 8] = challenge[i * 8..i * 8 + 8].try_into().unwrap();
        out[i * 8..i * 8 + 8].copy_from_slice(&des::encrypt_block(key, block));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obscure_utf8_marker() {
        assert!(obscure("ä").ends_with("55544638"));
        assert_eq!(obscure("ä").len(), 16 + 8);
        assert_eq!(obscure("").len(), 16);
    }

    #[test]
    fn known_vnc_password_file() {
        // The widely documented VNC password-file bytes for "password".
        assert_eq!(obscure("password"), "dbd83cfd727a1458");
    }

    #[test]
    fn addresses() {
        let mut s = VncSettings::default();
        assert_eq!(s.realvnc_address("pc1"), "pc1");
        assert_eq!(s.realvnc_address("pc1:1"), "pc1::5901");
        s.port = 5901;
        assert_eq!(s.realvnc_address("198.51.100.120"), "198.51.100.120::5901");
    }

    #[test]
    fn endpoint_rules() {
        assert_eq!(parse_endpoint("pc", 5900).unwrap(), ("pc".into(), 5900));
        assert_eq!(parse_endpoint("pc:2", 5900).unwrap(), ("pc".into(), 5902));
        assert_eq!(parse_endpoint("pc:99", 5900).unwrap(), ("pc".into(), 5999));
        assert_eq!(parse_endpoint("pc:100", 5900).unwrap(), ("pc".into(), 100));
        assert_eq!(parse_endpoint("pc::5", 5900).unwrap(), ("pc".into(), 5));
        assert_eq!(parse_endpoint("[fe80::1]::5901", 5900).unwrap(), ("fe80::1".into(), 5901));
        assert_eq!(parse_endpoint("", 5900).unwrap(), ("localhost".into(), 5900));
        assert!(parse_endpoint("[fe80::1", 5900).is_err());
        assert!(parse_endpoint("pc::0", 5900).is_err());
        assert!(parse_endpoint("pc:x", 5900).is_err());
    }

    #[test]
    fn security_order() {
        assert!(open_security_types("AlwaysOn", true).is_empty());
        assert_eq!(open_security_types("PreferOff", true), vec![2, 1]);
        assert_eq!(open_security_types("Server", false), vec![1, 2]);
    }
}
