//! Protection of the SSH keys in the .ssh folder: is a key protected by a
//! passphrase, setting one, and the Windows OpenSSH agent, which keeps loaded
//! keys encrypted (Windows data protection) so they work without typing the
//! passphrase – in the terminal as well as for files and tunnels.

use base64::prelude::{BASE64_STANDARD, Engine as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::app::hidden;
use crate::model;

/// Some(true) = encrypted with a passphrase, Some(false) = readable as is.
pub fn key_is_protected(private: &Path) -> Option<bool> {
    let text = std::fs::read_to_string(private).ok()?;
    Some(text_is_protected(&text))
}

pub fn text_is_protected(text: &str) -> bool {
    // Old PEM keys: "Proc-Type: 4,ENCRYPTED" or "BEGIN ENCRYPTED PRIVATE KEY".
    if text.contains("ENCRYPTED") {
        return true;
    }
    let Some(start) = text.find("-----BEGIN OPENSSH PRIVATE KEY-----") else { return false };
    let body = &text[start + 35..];
    let body = body.split("-----END").next().unwrap_or("");
    let b64: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    let Ok(blob) = BASE64_STANDARD.decode(b64) else { return false };
    let magic = b"openssh-key-v1\0";
    if !blob.starts_with(magic) || blob.len() < magic.len() + 4 {
        return false;
    }
    let p = magic.len();
    let len = u32::from_be_bytes([blob[p], blob[p + 1], blob[p + 2], blob[p + 3]]) as usize;
    let cipher = blob.get(p + 4..p + 4 + len).unwrap_or(b"none");
    cipher != b"none"
}

/// Whether the Windows "OpenSSH Authentication Agent" service is running.
pub fn agent_running() -> bool {
    if !cfg!(windows) {
        return std::env::var_os("SSH_AUTH_SOCK").is_some();
    }
    let mut cmd = Command::new("sc.exe");
    cmd.args(["query", "ssh-agent"]).stdin(Stdio::null()).stderr(Stdio::null());
    hidden(&mut cmd);
    matches!(output_within(cmd, AGENT_LIMIT), Some(Ok(o)) if String::from_utf8_lossy(&o.stdout).contains("RUNNING"))
}

/// What the Keys view wants to know about the agent: is one there, and which keys does
/// it hold. Asked on a thread of its own (`App::reload_keys`), never on the window's.
pub struct AgentState {
    pub running: bool,
    pub fingerprints: Vec<String>,
    /// The agent did not answer in time: what to tell the person.
    pub silent: Option<String>,
}

pub fn agent_state() -> AgentState {
    if !agent_running() {
        return AgentState { running: false, fingerprints: Vec::new(), silent: None };
    }
    match agent_fingerprints() {
        Ok(fingerprints) => AgentState { running: true, fingerprints, silent: None },
        // Without an answer it is as good as off: nothing is offered that would wait for it.
        Err(text) => AgentState { running: false, fingerprints: Vec::new(), silent: Some(text) },
    }
}

/// How long the agent may take to answer `ssh-add -l`. A healthy agent answers at once.
pub const AGENT_LIMIT: Duration = Duration::from_secs(3);

/// Runs a helper program and returns what it printed – but never waits longer than
/// `limit`: then the program is ended and None comes back. `Command::output` alone
/// waits for ever; with the agent's socket open and no agent behind it (macOS starts
/// it on demand, and it may die at once) that froze the whole app at start.
pub fn output_within(mut cmd: Command, limit: Duration) -> Option<Result<std::process::Output, String>> {
    use std::io::Read;
    cmd.stdout(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Some(Err(e.to_string())),
    };
    let mut pipe = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(p) = pipe.as_mut() {
            let _ = p.read_to_end(&mut out);
        }
        out
    });
    let end = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = reader.join().unwrap_or_default();
                return Some(Ok(std::process::Output { status, stdout, stderr: Vec::new() }));
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                // Ending it closes its end of the pipe, so the reader comes back too.
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Some(Err(e.to_string()));
            }
        }
    }
}

/// SHA256 fingerprints of the keys the agent holds. Err: the agent did not answer in
/// time (`AGENT_LIMIT`) – with what to tell the person.
pub fn agent_fingerprints() -> Result<Vec<String>, String> {
    let mut cmd = Command::new(model::ssh_program("ssh-add"));
    cmd.arg("-l").stdin(Stdio::null()).stderr(Stdio::null());
    hidden(&mut cmd);
    match output_within(cmd, AGENT_LIMIT) {
        None => Err(agent_silent_message()),
        Some(Err(_)) => Ok(Vec::new()),
        Some(Ok(out)) => Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.split_whitespace().find(|w| w.starts_with("SHA256:")).map(str::to_string))
            .collect()),
    }
}

/// What to say when the agent stays silent, with the one cause that is known: OpenSSH
/// keeps the agent's sockets in ~/.ssh/agent, and without the right to enter that
/// folder (a `chmod 600 *` in ~/.ssh takes it away) the agent ends as soon as it starts.
fn agent_silent_message() -> String {
    let mut text = tf!(
        "Der SSH-Agent antwortet nicht (ssh-add -l, {} s). Die Schlüssel werden ohne Agent-Status gezeigt; alles andere läuft.", "The SSH agent is not responding (ssh-add -l, {} s). Keys are shown without agent status; everything else works.",
        AGENT_LIMIT.as_secs()
    );
    if let Some(dir) = model::ssh_dir().map(|d| d.join("agent")) {
        if folder_cannot_be_entered(&dir) {
            text.push_str(&tf!(
                " Ursache: Der Ordner {} lässt sich nicht betreten – der Agent kann so nicht starten. Abhilfe im Terminal: chmod 700 ~/.ssh/agent", " Cause: The folder {} cannot be entered – the agent cannot start this way. Fix in the terminal: chmod 700 ~/.ssh/agent",
                dir.display()
            ));
        }
    }
    text
}

/// A folder without the owner's right to enter it (mode without x).
fn folder_cannot_be_entered(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(dir).map(|m| m.is_dir() && m.permissions().mode() & 0o100 == 0).unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        false
    }
}

/// Encrypts an unprotected key with a passphrase (ssh-keygen -p).
pub fn set_passphrase(private: &Path, passphrase: &str) -> Result<(), String> {
    let mut cmd = Command::new(model::ssh_program("ssh-keygen"));
    cmd.arg("-p").arg("-f").arg(private).args(["-P", "", "-N", passphrase]);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    hidden(&mut cmd);
    let out = cmd.output().map_err(|e| tf!("ssh-keygen nicht gefunden: {e}", "ssh-keygen not found: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if e.is_empty() { t!("ssh-keygen konnte die Passphrase nicht setzen.", "ssh-keygen could not set the passphrase.").into() } else { e })
    }
}

/// The public half of a private key without a passphrase (ssh-keygen -y); None when the
/// key is protected or not readable – then the public key must come from its .pub file.
pub fn public_of(private: &Path) -> Option<String> {
    let mut cmd = Command::new(model::ssh_program("ssh-keygen"));
    cmd.arg("-y").args(["-P", ""]).arg("-f").arg(private);
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    hidden(&mut cmd);
    let out = cmd.output().ok().filter(|o| o.status.success())?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Switches the Windows SSH agent on (asks for administrator rights).
pub fn enable_agent() -> Result<(), String> {
    let script = "Set-Service -Name ssh-agent -StartupType Automatic; Start-Service ssh-agent";
    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-Command",
            &format!("Start-Process powershell -Verb RunAs -WindowStyle Hidden -ArgumentList '-NoProfile','-Command','{script}'"),
        ])
        .stdin(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    /// A helper that never answers is ended at the limit instead of holding the app.
    #[test]
    fn a_silent_helper_is_ended_at_the_limit() {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("powershell.exe");
            c.args(["-NoProfile", "-Command", "Start-Sleep 30"]);
            c
        } else {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };
        cmd.stdin(Stdio::null()).stderr(Stdio::null());
        let start = Instant::now();
        assert!(super::output_within(cmd, Duration::from_millis(400)).is_none());
        assert!(start.elapsed() < Duration::from_secs(5), "took {:?}", start.elapsed());
    }

    /// One that answers is read to the end.
    #[test]
    fn an_answering_helper_is_read() {
        use std::process::{Command, Stdio};
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("cmd.exe");
            c.args(["/C", "echo SHA256:abc"]);
            c
        } else {
            let mut c = Command::new("sh");
            c.args(["-c", "echo SHA256:abc"]);
            c
        };
        cmd.stdin(Stdio::null()).stderr(Stdio::null());
        let out = super::output_within(cmd, std::time::Duration::from_secs(10)).unwrap().unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("SHA256:abc"));
    }

    #[test]
    fn tells_protected_from_plain_keys() {
        use base64::prelude::{BASE64_STANDARD, Engine as _};
        let wrap = |cipher: &str| {
            let mut blob = b"openssh-key-v1\0".to_vec();
            blob.extend_from_slice(&(cipher.len() as u32).to_be_bytes());
            blob.extend_from_slice(cipher.as_bytes());
            blob.extend_from_slice(&[0, 0, 0, 0]);
            format!(
                "-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n",
                BASE64_STANDARD.encode(blob)
            )
        };
        assert!(!super::text_is_protected(&wrap("none")));
        assert!(super::text_is_protected(&wrap("aes256-ctr")));
        assert!(super::text_is_protected("-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\n"));
    }
}
