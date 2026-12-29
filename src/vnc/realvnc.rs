//! Starting a connection in RealVNC Connect itself. Its viewer is called as
//! `rvncconnect.exe [OPTION...] HOST[:DISPLAY]` (its usage text) and loads a
//! `.vnc` connection file with `-config <file>`: plain `Name=Value` lines with the
//! viewer's parameter names (`Host`, `UserName`, `Encryption`, `Scaling`, …).
//! A password never goes on the command line: it is written into a short-lived file
//! that is deleted again after `CONFIG_LIFETIME`, as `Password=` in hex, obscured
//! with the classic VNC password scheme (DES with the fixed VNC key, as documented
//! in TightVNC and libvncserver; see `settings::obscure`).

use crate::safety::VncClipboard;
use crate::vnc::settings::{VncSettings, obscure};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

/// How long the connection file stays on disk (our choice; RealVNC reads it at start).
pub const CONFIG_LIFETIME: Duration = Duration::from_secs(30);

/// Window class of RealVNC Connect's windows (a Flutter runner),
/// for Remotes! Commander's `embed::Embedded::launch` to adopt it into a tab.
pub const WINDOW_CLASS: &str = "FLUTTER_RUNNER_WIN32_WINDOW";

const DEFAULT_PATHS: [&str; 5] = [
    r"C:\Program Files\RealVNC\RealVNC Connect\rvncconnect.exe",
    r"C:\Program Files\RealVNC\VNC Viewer\vncviewer.exe",
    r"C:\Program Files (x86)\RealVNC\VNC Viewer\vncviewer.exe",
    "/Applications/RealVNC Connect.app/Contents/MacOS/RealVNC Connect",
    "/Applications/VNC Viewer.app/Contents/MacOS/vncviewer",
];

/// RealVNC's program: the one set for the host, else a usual install place.
pub fn find(custom: &str) -> Option<PathBuf> {
    let custom = custom.trim().trim_matches('"');
    if !custom.is_empty() {
        let p = PathBuf::from(custom);
        return p.is_file().then_some(p);
    }
    DEFAULT_PATHS.iter().map(PathBuf::from).find(|p| p.is_file())
}

/// The connection file's lines (`Name=Value`, parameter names as RealVNC spells them).
pub fn config_text(host: &str, s: &VncSettings) -> String {
    let b = |v: bool| if v { "1" } else { "0" };
    let mut lines = vec![
        ("ConnMethod", "tcp".to_string()),
        ("Host", s.realvnc_address(host)),
        ("Encryption", s.encryption.clone()),
        ("Quality", s.quality.clone()),
        ("Scaling", s.scaling.clone()),
        ("FullScreen", b(s.full_screen).into()),
        ("Shared", b(s.shared).into()),
        ("SendKeyEvents", b(!s.view_only).into()),
        ("SendPointerEvents", b(!s.view_only).into()),
        ("ClientCutText", b(s.clipboard == VncClipboard::Both).into()),
        ("ServerCutText", b(s.clipboard != VncClipboard::Off).into()),
    ];
    if !s.username.trim().is_empty() {
        lines.push(("UserName", s.username.trim().to_string()));
    }
    if !s.password.is_empty() {
        lines.push(("Password", obscure(&s.password)));
    }
    lines.iter().map(|(k, v)| format!("{k}={v}\r\n")).collect()
}

/// Arguments for RealVNC with the connection file at `config`.
pub fn args(config: &Path) -> Vec<String> {
    vec!["-config".into(), config.display().to_string()]
}

/// Starts RealVNC Connect for this host. Returns the started process.
pub fn launch(host: &str, s: &VncSettings) -> Result<Child, String> {
    let exe = find(&s.realvnc_path).ok_or(t!("RealVNC Connect ist nicht installiert (oder der Pfad stimmt nicht).", "RealVNC Connect is not installed (or the path is wrong)."))?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let file = std::env::temp_dir().join(format!("vnc-baustein-{}-{stamp:x}.vnc", std::process::id()));
    std::fs::write(&file, config_text(host, s)).map_err(|e| tf!("Verbindungsdatei: {e}", "Connection file: {e}"))?;
    let child = Command::new(&exe).args(args(&file)).spawn().map_err(|e| tf!("RealVNC startet nicht: {e}", "RealVNC failed to start: {e}"))?;
    std::thread::spawn(move || {
        std::thread::sleep(CONFIG_LIFETIME);
        let _ = std::fs::remove_file(file);
    });
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_has_no_plain_password() {
        let mut s = VncSettings::default();
        s.password = "geheim".into();
        s.port = 5901;
        let t = config_text("pc1", &s);
        assert!(t.contains("Host=pc1::5901\r\n"));
        assert!(!t.contains("geheim"));
        assert!(t.contains(&format!("Password={}", obscure("geheim"))));
    }
}
