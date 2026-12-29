//! Runs one command on a host over SSH in the background and hands back what came of it:
//! exit code, output, errors. For what needs no terminal – putting a machine to sleep,
//! the maintenance look, one snippet on several hosts with the answers side by side.
//!
//! It never accepts a new host key: a host has to have been connected to once by hand.
//! A stored password is handed to ssh through its askpass, as for a terminal tab.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::model::{Host, Protocol};

/// More than this of an output isn't kept (the rest is read and dropped, so the command
/// on the other side doesn't stand still).
const KEEP: usize = 256 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// None: given up on (time over, or stopped).
    pub code: Option<i32>,
    pub out: String,
    pub err: String,
    /// The output was longer than what is kept.
    pub cut: bool,
}

impl Outcome {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }

    /// ssh itself failed (its own exit code is 255): nothing ran on the host.
    pub fn not_reached(&self) -> bool {
        self.code == Some(255)
    }
}

/// The arguments for ssh: the host's own, without its start command, and nothing that
/// could wait for somebody. `asks`: a password is stored and handed over by askpass.
/// `terminal`: the command gets one on the other side.
pub fn args(h: &Host, address: &str, command: &str, asks: bool, terminal: bool) -> Vec<String> {
    let mut h = h.clone();
    h.address = address.to_string();
    h.startup_command.clear();
    // The agent stays here: nothing in the background needs it on the other side.
    h.agent_forwarding = false;
    let mut a: Vec<String> = Vec::new();
    for o in ["ConnectTimeout=8", "StrictHostKeyChecking=yes", if asks { "NumberOfPasswordPrompts=1" } else { "BatchMode=yes" }] {
        a.push("-o".into());
        a.push(o.into());
    }
    a.push(if terminal { "-tt" } else { "-T" }.into());
    a.extend(h.ssh_args());
    a.push(command.to_string());
    a
}

/// Runs `command` on the host and waits for it, at most `limit`. `stop` ends it early.
pub fn run(h: &Host, command: &str, limit: Duration, stop: &Arc<AtomicBool>) -> Outcome {
    let (address, _) = crate::reach::route_remembered(h, Protocol::Ssh);
    let asks = !h.password.is_empty();
    let mut cmd = Command::new(crate::model::ssh_program("ssh"));
    cmd.args(args(h, &address, command, asks, false));
    let env = crate::askpass::env(&h.at(&address), false);
    cmd.envs(env.clone());
    let done = wait(cmd, limit, stop);
    crate::askpass::end(&env);
    done
}

/// A program with its arguments and its extra environment.
pub type Launch = (String, Vec<String>, Vec<(String, String)>);

/// ssh to run `command` in a terminal that a tab can go on with (`model::run_then_wait`).
/// None for a Windows computer: there the command runs without one.
pub fn in_terminal(h: &Host, command: &str) -> Option<Launch> {
    if h.kind == "windows" {
        return None;
    }
    let (address, _) = crate::reach::route_remembered(h, Protocol::Ssh);
    let args = args(h, &address, &crate::model::run_then_wait(command), !h.password.is_empty(), true);
    Some((crate::model::ssh_program("ssh"), args, crate::askpass::env(&h.at(&address), false)))
}

fn wait(mut cmd: Command, limit: Duration, stop: &Arc<AtomicBool>) -> Outcome {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    crate::app::hidden(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Outcome { code: Some(255), err: tf!("ssh konnte nicht gestartet werden: {e}", "ssh could not be started: {e}"), ..Default::default() },
    };
    // Both read at once: a full pipe would hold the command up.
    let out = child.stdout.take().map(collect);
    let err = child.stderr.take().map(collect);
    let end = Instant::now() + limit;
    let code = loop {
        match child.try_wait() {
            // Ended by a signal (no code of its own): not reached, not "still running".
            Ok(Some(st)) => break Some(st.code().unwrap_or(255)),
            Ok(None) if Instant::now() < end && !stop.load(Ordering::Relaxed) => std::thread::sleep(Duration::from_millis(60)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let (out, cut) = finish(out);
    let (err, _) = finish(err);
    Outcome { code, out, err, cut }
}

type Collected = std::sync::mpsc::Receiver<(Vec<u8>, bool)>;

fn collect(mut from: impl Read + Send + 'static) -> Collected {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut kept, mut cut, mut buf) = (Vec::new(), false, [0u8; 8192]);
        while let Ok(n) = from.read(&mut buf) {
            if n == 0 {
                break;
            }
            let room = KEEP.saturating_sub(kept.len()).min(n);
            kept.extend_from_slice(&buf[..room]);
            cut |= room < n;
        }
        let _ = tx.send((kept, cut));
    });
    rx
}

/// What was collected. A program left behind may hold the pipe open after ssh ended (a
/// ControlMaster does): then it isn't waited for.
fn finish(rx: Option<Collected>) -> (String, bool) {
    let Some((bytes, cut)) = rx.and_then(|rx| rx.recv_timeout(Duration::from_secs(2)).ok()) else { return (String::new(), false) };
    (plain(&String::from_utf8_lossy(&bytes)), cut)
}

/// Text without the colour and cursor codes programs write into a terminal.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' => match it.next() {
                // CSI: up to its closing letter.
                Some('[') => while it.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                // OSC (window title, links): up to BEL or ESC \.
                Some(']') => {
                    while let Some(c) = it.next() {
                        if c == '\u{7}' {
                            break;
                        }
                        if c == '\u{1b}' {
                            it.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            // A line end from Windows; a lone one draws a progress bar over itself.
            '\r' => {
                if it.peek() != Some(&'\n') {
                    let line = out.rfind('\n').map_or(0, |i| i + 1);
                    // The last state of the bar counts – unless it was the end of all.
                    if it.peek().is_some() {
                        out.truncate(line);
                    }
                }
            }
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Why nothing came of it, in plain words; None when the command ran and succeeded.
pub fn trouble(h: &Host, o: &Outcome) -> Option<String> {
    match o.code {
        Some(0) => None,
        None => Some(t!("nicht rechtzeitig fertig geworden", "did not finish in time").into()),
        Some(255) => Some(crate::check::ssh_verdict(Some(255), &o.err, false).1).map(|t| {
            if h.password.is_empty() || !o.err.to_lowercase().contains("permission denied") {
                t
            } else {
                t!("Die Anmeldung wird abgelehnt (Schlüssel und gespeichertes Kennwort)", "The login is rejected (key and saved password)").into()
            }
        }),
        Some(n) => Some(failed(n, &o.err)),
    }
}

/// The command ended with an error; the last line of what it said tells why.
pub fn failed(code: i32, said: &str) -> String {
    let last = said.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if last.is_empty() { tf!("mit Fehler {code} beendet", "ended with error {code}") } else { tf!("mit Fehler {code} beendet: {last}", "ended with error {code}: {last}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_and_progress_bars_leave_no_trace() {
        assert_eq!(plain("\u{1b}[31mrot\u{1b}[0m\r\nzwei\n"), "rot\nzwei\n");
        assert_eq!(plain("\u{1b}]0;Titel\u{7}da"), "da");
        assert_eq!(plain("oben\n 10%\r 50%\r100%\nunten"), "oben\n100%\nunten");
        assert_eq!(plain("Ende\r"), "Ende");
    }

    #[test]
    fn nothing_in_the_background_waits_for_somebody() {
        let h = Host { address: "pve".into(), username: "root".into(), startup_command: "htop".into(), agent_forwarding: true, ..Default::default() };
        let a = args(&h, "10.0.0.1", "uptime", false, false);
        assert!(a.contains(&"BatchMode=yes".to_string()) && a.contains(&"StrictHostKeyChecking=yes".to_string()));
        assert!(!a.contains(&"htop".to_string()) && !a.contains(&"-A".to_string()) && !a.contains(&"-t".to_string()));
        assert_eq!(a[a.len() - 2..], ["10.0.0.1".to_string(), "uptime".to_string()]);
        // With a stored password BatchMode would forbid askpass.
        let a = args(&h, "10.0.0.1", "uptime", true, false);
        assert!(!a.contains(&"BatchMode=yes".to_string()) && a.contains(&"NumberOfPasswordPrompts=1".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn a_command_is_waited_for_but_not_forever() {
        let go = Arc::new(AtomicBool::new(false));
        let sh = |c: &str| {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", c]);
            cmd
        };
        let o = wait(sh("echo eins; echo zwei >&2; exit 3"), Duration::from_secs(5), &go);
        assert_eq!((o.code, o.out.as_str(), o.err.as_str(), o.cut), (Some(3), "eins\n", "zwei\n", false));
        // More than the pipe holds, and more than is kept.
        let o = wait(sh("head -c 400000 /dev/zero | tr '\\0' x"), Duration::from_secs(10), &go);
        assert_eq!((o.code, o.out.len(), o.cut), (Some(0), KEEP, true));
        let t = Instant::now();
        assert_eq!(wait(sh("exec sleep 30"), Duration::from_millis(200), &go).code, None);
        assert!(t.elapsed() < Duration::from_secs(5));
        go.store(true, Ordering::Relaxed);
        assert_eq!(wait(sh("exec sleep 30"), Duration::from_secs(20), &go).code, None);
    }
}
