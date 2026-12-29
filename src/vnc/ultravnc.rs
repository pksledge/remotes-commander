//! Starting a connection in the UltraVNC Viewer (free; RealVNC Connect costs money).
//! The viewer reads a connection file with `-config <file>`: an INI file whose
//! `[connection]` section has `host`, `port` and `password`, the password as the classic
//! VNC obscuring (DES with VNC's fixed key, 8 bytes, written as hex). A password never
//! goes on the command line; the file is deleted again after `CONFIG_LIFETIME`.

use crate::vnc::settings::VncSettings;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Duration;

/// How long the connection file stays on disk (the viewer reads it at start).
pub const CONFIG_LIFETIME: Duration = Duration::from_secs(30);

/// VNC's fixed key for stored passwords (vncauth.c `fixedkey`).
const FIXED_KEY: [u8; 8] = [23, 82, 107, 6, 35, 78, 88, 7];

const DEFAULT_PATHS: [&str; 3] = [
    r"C:\Program Files\uvnc bvba\UltraVNC\vncviewer.exe",
    r"C:\Program Files (x86)\uvnc bvba\UltraVNC\vncviewer.exe",
    r"C:\Program Files\UltraVNC\vncviewer.exe",
];

/// The UltraVNC Viewer, if installed in a usual place.
pub fn find() -> Option<PathBuf> {
    DEFAULT_PATHS.iter().map(PathBuf::from).find(|p| p.is_file())
}

/// A password as VNC viewers store it: the first 8 bytes, zero-padded, DES-encrypted with
/// the fixed key, as lowercase hex.
pub fn obscure(password: &str) -> String {
    let mut pw = password.as_bytes().to_vec();
    pw.resize(8, 0);
    let block: [u8; 8] = pw[..8].try_into().unwrap();
    let out = super::des::encrypt_block(super::des::vnc_key(&FIXED_KEY), block);
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// The connection file.
pub fn config_text(host: &str, s: &VncSettings) -> String {
    let port = if s.port == 0 { 5900 } else { s.port };
    let mut t = format!("[connection]\r\nhost={}\r\nport={port}\r\n", host.trim());
    if !s.password.is_empty() {
        t.push_str(&format!("password={}\r\n", obscure(&s.password)));
    }
    let b = |v: bool| if v { "1" } else { "0" };
    t.push_str(&format!(
        "[options]\r\nshared={}\r\nviewonly={}\r\nfullscreen={}\r\n",
        b(s.shared),
        b(s.view_only),
        b(s.full_screen)
    ));
    t
}

/// Starts the UltraVNC Viewer for this host. Returns the started process.
pub fn launch(host: &str, s: &VncSettings) -> Result<Child, String> {
    let exe = find().ok_or(t!("Der UltraVNC Viewer ist nicht installiert", "UltraVNC Viewer is not installed"))?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let file = std::env::temp_dir().join(format!("rc-ultravnc-{}-{stamp:x}.vnc", std::process::id()));
    std::fs::write(&file, config_text(host, s)).map_err(|e| tf!("Verbindungsdatei: {e}", "Connection file: {e}"))?;
    let mut cmd = Command::new(&exe);
    // It knows both directions or none.
    if s.clipboard != crate::safety::VncClipboard::Both {
        cmd.arg("-disableclipboard");
    }
    let child = cmd
        .arg("-config")
        .arg(&file)
        .spawn()
        .map_err(|e| tf!("UltraVNC startet nicht: {e}", "UltraVNC failed to start: {e}"))?;
    std::thread::spawn(move || {
        std::thread::sleep(CONFIG_LIFETIME);
        let _ = std::fs::remove_file(file);
    });
    Ok(child)
}

#[cfg(test)]
mod tests {
    #[test]
    fn known_obscured_password() {
        // "password" as VNC viewers store it (widely published test value).
        assert_eq!(super::obscure("password"), "dbd83cfd727a1458");
    }
}
