//! Is a host reachable? A background check opens a TCP connection to each host's
//! SSH port (nothing is sent, no login is tried) and the host list shows a green or
//! red dot. Hosts behind a jump host can't be checked from here and get no dot.

use eframe::egui;
use std::collections::HashMap;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::model::{Host, Protocol};

/// How long one connection attempt may take (estimated: long enough for a slow
/// tunnel, short enough that a host that's off shows red quickly).
const TIMEOUT: Duration = Duration::from_millis(1500);
/// How often the list is checked again while it's on screen (estimated).
const EVERY: Duration = Duration::from_secs(30);

/// What the list's check last saw of a host: where it knocked, and what came of it.
#[derive(Clone)]
struct Seen {
    address: String,
    port: u16,
    /// The port was SSH's (a name from ~/.ssh/config then stands for its HostName and Port).
    ssh: bool,
    up: bool,
    at: Instant,
}

#[derive(Default)]
pub struct Reach {
    results: Arc<Mutex<HashMap<u64, Seen>>>,
    running: Arc<Mutex<bool>>,
    last: Option<Instant>,
}

impl Reach {
    /// Starts a new round of checks when the last one is older than `EVERY`.
    pub fn watch(&mut self, ctx: &egui::Context, hosts: &[Host], demo: bool) {
        if demo {
            // The preview shows both colours without touching the network.
            let mut r = self.results.lock().unwrap();
            for (i, h) in hosts.iter().enumerate().filter(|(_, h)| h.reach_port().is_some()) {
                r.entry(h.id).or_insert(Seen { address: String::new(), port: 0, ssh: false, up: i % 5 != 3, at: Instant::now() });
            }
            return;
        }
        if self.last.is_some_and(|t| t.elapsed() < EVERY) || *self.running.lock().unwrap() {
            ctx.request_repaint_after(EVERY);
            return;
        }
        self.last = Some(Instant::now());
        *self.running.lock().unwrap() = true;
        let targets: Vec<(u64, String, u16, bool)> = hosts
            .iter()
            .filter(|h| h.jump_host.trim().is_empty() && !h.address.trim().is_empty())
            .filter_map(|h| h.reach_port().map(|p| (h.id, h.address.trim().to_string(), p, h.ssh)))
            .collect();
        let (results, running, ctx) = (self.results.clone(), self.running.clone(), ctx.clone());
        std::thread::spawn(move || {
            // A few at a time, so a long list doesn't wait host after host.
            for chunk in targets.chunks(8) {
                let handles: Vec<_> = chunk
                    .iter()
                    .cloned()
                    .map(|(id, address, port, ssh)| {
                        std::thread::spawn(move || {
                            let up = open(&address, port, ssh);
                            (id, Seen { address, port, ssh, up, at: Instant::now() })
                        })
                    })
                    .collect();
                for h in handles {
                    if let Ok((id, seen)) = h.join() {
                        results.lock().unwrap().insert(id, seen);
                    }
                }
                ctx.request_repaint();
            }
            *running.lock().unwrap() = false;
        });
    }

    /// Learned elsewhere: the host answers now (it was just woken), or is asleep. The
    /// list shows it at once and looks again soon.
    pub fn note(&mut self, id: u64, up: bool) {
        let unknown = Seen { address: String::new(), port: 0, ssh: false, up, at: Instant::now() };
        self.results.lock().unwrap().entry(id).or_insert(unknown).up = up;
        self.last = None;
    }

    /// Some(true) reachable, Some(false) not, None not checked (yet).
    pub fn status(&self, id: u64) -> Option<bool> {
        self.results.lock().unwrap().get(&id).map(|s| s.up)
    }

    /// Has the list's check just seen this very place answer – the same address, the
    /// same port, for the same kind of connection? Only then a connection may skip its
    /// own knocking. (Until 2.2.10 any green dot did: SSH answering on the first
    /// address sent Remote Desktop there too, though only the second one had it.)
    pub fn saw_up(&self, id: u64, address: &str, port: u16, ssh: bool) -> bool {
        self.results.lock().unwrap().get(&id).is_some_and(|s| s.up && s.address == address.trim() && s.port == port && s.ssh == ssh && s.at.elapsed() < REMEMBER)
    }
}

/// How long an answer counts for the next connection (estimated: two rounds of the
/// list's check, short enough that a way that went down is noticed soon).
const REMEMBER: Duration = Duration::from_secs(60);

/// The address a connection of this kind to `h` should go to, and whether that is its
/// second one: the first address if it answers on that kind's port, the second if only
/// that one does. SSH behind a jump host, or a kind without a port of its own on the
/// host's address, keeps the first address. A server that answers with a changed
/// identity still *answers* – the second address is never a way around a host-key
/// warning. (The same rule as `Reach.route` in the iOS app.)
pub fn route(h: &Host, kind: Protocol) -> (String, bool) {
    let found = route_with(h, kind, open);
    if let Some(key) = memo_key(h, kind) {
        memo().lock().unwrap().insert(key, (found.1, Instant::now()));
    }
    found
}

/// As [`route`], but what was found out within the last minute for the same addresses,
/// port and kind of connection is taken as it is. For what connects again and again
/// (every step in the file browser), so a silent first address isn't waited for each time.
pub fn route_remembered(h: &Host, kind: Protocol) -> (String, bool) {
    if let Some(key) = memo_key(h, kind) {
        if let Some((second, at)) = memo().lock().unwrap().get(&key).copied() {
            if at.elapsed() < REMEMBER {
                return (if second { h.address2.trim() } else { h.address.trim() }.to_string(), second);
            }
        }
    }
    route(h, kind)
}

type MemoKey = (String, String, u16, bool);

fn memo() -> &'static Mutex<HashMap<MemoKey, (bool, Instant)>> {
    static MEMO: std::sync::OnceLock<Mutex<HashMap<MemoKey, (bool, Instant)>>> = std::sync::OnceLock::new();
    MEMO.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What a remembered way holds for: both addresses, the port, and whether it is SSH.
fn memo_key(h: &Host, kind: Protocol) -> Option<MemoKey> {
    let port = h.port_for(kind)?;
    Some((h.address.trim().to_string(), h.address2.trim().to_string(), port, kind == Protocol::Ssh))
}

/// `up(address, port, ssh)`: does that place answer?
pub fn route_with(h: &Host, kind: Protocol, up: impl Fn(&str, u16, bool) -> bool) -> (String, bool) {
    let (a, b) = (h.address.trim(), h.address2.trim());
    let Some(port) = h.port_for(kind) else { return (a.to_string(), false) };
    let ssh = kind == Protocol::Ssh;
    // Only SSH goes through the jump host; nothing of that can be knocked on from here.
    if a.is_empty() || b.is_empty() || (ssh && !h.jump_host.trim().is_empty()) {
        return (a.to_string(), false);
    }
    if !up(a, port, ssh) && up(b, port, ssh) { (b.to_string(), true) } else { (a.to_string(), false) }
}

/// What ssh makes of a name from ~/.ssh/config: HostName and Port.
pub fn alias(name: &str) -> Option<(String, u16)> {
    ssh_resolve(name)
}

fn open(addr: &str, port: u16, ssh: bool) -> bool {
    if knock(addr, port) {
        return true;
    }
    // A name from ~/.ssh/config (like "nas") isn't known to the network: ask ssh
    // where it really goes (`ssh -G`: HostName and Port) and knock there. The alias'
    // port is SSH's alone, and only while the host keeps the standard one.
    match ssh_resolve(addr) {
        Some((host, p)) if host != addr || (ssh && p != port) => knock(&host, if ssh && port == 22 { p } else { port }),
        _ => false,
    }
}

fn knock(addr: &str, port: u16) -> bool {
    let Ok(addrs) = (addr, port).to_socket_addrs() else { return false };
    addrs.into_iter().take(3).any(|a| TcpStream::connect_timeout(&a, TIMEOUT).is_ok())
}

/// HostName and Port ssh would use for `name`, from `ssh -G` (cached per run).
/// The machine an address stands for. Hosts taken from .ssh/config carry the alias as
/// their address; Remote Desktop, VNC and PowerShell need what the alias points to.
pub fn real_address(address: &str) -> String {
    let a = address.trim();
    if a.is_empty() || a.parse::<std::net::IpAddr>().is_ok() {
        return a.to_string();
    }
    match ssh_resolve(a) {
        Some((host, _)) if !host.trim().is_empty() => host,
        _ => a.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::route_with;
    use crate::model::{Host, Protocol};

    #[test]
    fn the_second_address_only_when_the_first_is_silent() {
        let mut h = Host { ssh: true, address: "198.51.100.36".into(), address2: "100.64.0.12".into(), ..Default::default() };
        let only = |up: &'static str| move |a: &str, _: u16, _: bool| a == up;
        assert_eq!(route_with(&h, Protocol::Ssh, |_, _, _| true), ("198.51.100.36".to_string(), false));
        assert_eq!(route_with(&h, Protocol::Ssh, only("100.64.0.12")), ("100.64.0.12".to_string(), true));
        // Nothing answers: stay with the first, so the error names the usual address.
        assert_eq!(route_with(&h, Protocol::Ssh, |_, _, _| false), ("198.51.100.36".to_string(), false));
        // Behind a jump host nothing can be knocked on from here.
        h.jump_host = "pve".into();
        assert_eq!(route_with(&h, Protocol::Ssh, only("100.64.0.12")).1, false);
        h.jump_host.clear();
        h.address2.clear();
        assert_eq!(route_with(&h, Protocol::Ssh, |_, _, _| false), ("198.51.100.36".to_string(), false));
    }

    /// Regression test: one host, SSH only at the first
    /// address, Remote Desktop only at the second.
    #[test]
    fn each_kind_of_connection_takes_its_own_way() {
        let mut h = Host { ssh: true, rdp: true, vnc: true, smb: true, address: "198.51.100.90".into(), address2: "100.64.0.40".into(), ..Default::default() };
        // What listens where: (address, port).
        let net = |open: &'static [(&'static str, u16)]| move |a: &str, p: u16, _: bool| open.contains(&(a, p));
        let split = net(&[("198.51.100.90", 22), ("100.64.0.40", 3389), ("100.64.0.40", 5900), ("198.51.100.90", 445), ("100.64.0.40", 445)]);
        assert_eq!(route_with(&h, Protocol::Ssh, split), ("198.51.100.90".to_string(), false));
        assert_eq!(route_with(&h, Protocol::Rdp, split), ("100.64.0.40".to_string(), true), "until 2.2.10 SSH's answer sent Remote Desktop to the first address");
        assert_eq!(route_with(&h, Protocol::Vnc, split), ("100.64.0.40".to_string(), true));
        // Both answer: the first.
        assert_eq!(route_with(&h, Protocol::Smb, split), ("198.51.100.90".to_string(), false));
        // WinRM listens nowhere: the first, so the error names the usual address.
        assert_eq!(route_with(&h, Protocol::PowerShell, split), ("198.51.100.90".to_string(), false));
        // The other way round.
        let turned = net(&[("100.64.0.40", 22), ("198.51.100.90", 3389)]);
        assert_eq!(route_with(&h, Protocol::Ssh, turned), ("100.64.0.40".to_string(), true));
        assert_eq!(route_with(&h, Protocol::Rdp, turned), ("198.51.100.90".to_string(), false));
        // Ports of the host's own: those are knocked on, not the usual ones.
        h.port = 2222;
        h.rdp_port = 3390;
        h.vnc_port = 5901;
        let own = net(&[("198.51.100.90", 22), ("100.64.0.40", 2222), ("198.51.100.90", 3389), ("100.64.0.40", 3390), ("198.51.100.90", 5900), ("100.64.0.40", 5901)]);
        for kind in [Protocol::Ssh, Protocol::Rdp, Protocol::Vnc] {
            assert_eq!(route_with(&h, kind, own), ("100.64.0.40".to_string(), true), "{kind:?}");
        }
        // Whether a name from .ssh/config stands for its HostName and Port: SSH alone.
        let asked = std::cell::RefCell::new(Vec::new());
        for kind in [Protocol::Ssh, Protocol::Rdp, Protocol::Smb] {
            route_with(&h, kind, |_, p, ssh| {
                asked.borrow_mut().push((p, ssh));
                true
            });
        }
        assert_eq!(*asked.borrow(), vec![(2222, true), (3390, false), (445, false)]);
        // A jump host carries SSH only: Remote Desktop still goes straight, and is knocked on.
        h.jump_host = "pve".into();
        assert_eq!(route_with(&h, Protocol::Ssh, own), ("198.51.100.90".to_string(), false));
        assert_eq!(route_with(&h, Protocol::Rdp, own), ("100.64.0.40".to_string(), true));
        // RustDesk, TeamViewer and web pages don't go to the host's address on a port of their own.
        for kind in [Protocol::RustDesk, Protocol::TeamViewer, Protocol::Web] {
            assert_eq!(route_with(&h, kind, |_, _, _| panic!("nothing to knock on")), ("198.51.100.90".to_string(), false));
        }
    }

    #[test]
    fn a_green_dot_counts_only_for_what_it_knocked_on() {
        use super::{Reach, Seen};
        use std::time::{Duration, Instant};
        let r = Reach::default();
        let seen = |up: bool, at: Instant| Seen { address: "198.51.100.90".into(), port: 22, ssh: true, up, at };
        r.results.lock().unwrap().insert(1, seen(true, Instant::now()));
        assert!(r.saw_up(1, " 198.51.100.90 ", 22, true));
        assert!(!r.saw_up(1, "198.51.100.90", 3389, false), "another port");
        assert!(!r.saw_up(1, "198.51.100.90", 22, false), "another kind of connection");
        assert!(!r.saw_up(1, "100.64.0.40", 22, true), "another address");
        assert!(!r.saw_up(2, "198.51.100.90", 22, true), "another host");
        if let Some(long_ago) = Instant::now().checked_sub(Duration::from_secs(600)) {
            r.results.lock().unwrap().insert(1, seen(true, long_ago));
            assert!(!r.saw_up(1, "198.51.100.90", 22, true), "seen too long ago");
            assert_eq!(r.status(1), Some(true), "the dot itself stays");
        }
        r.results.lock().unwrap().insert(1, seen(false, Instant::now()));
        assert!(!r.saw_up(1, "198.51.100.90", 22, true));
    }
}

/// What `ssh -G` said about a name, kept for the run.
fn resolved() -> &'static Mutex<HashMap<String, Option<(String, u16)>>> {
    static CACHE: std::sync::OnceLock<Mutex<HashMap<String, Option<(String, u16)>>>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// As [`real_address`], but without asking ssh now: None while a name hasn't been
/// asked about yet (see [`resolve_in_background`]). For what is drawn every frame.
pub fn real_address_known(address: &str) -> Option<String> {
    let a = address.trim();
    if a.is_empty() || a.parse::<std::net::IpAddr>().is_ok() {
        return Some(a.to_string());
    }
    resolved().lock().unwrap().get(a).map(|v| match v {
        Some((host, _)) if !host.trim().is_empty() => host.clone(),
        _ => a.to_string(),
    })
}

/// Asks ssh in the background what these names stand for (one after the other, once
/// at a time), then redraws.
pub fn resolve_in_background(ctx: &egui::Context, names: Vec<String>) {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if names.is_empty() || BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        for n in names {
            let _ = ssh_resolve(n.trim());
        }
        BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
        ctx.request_repaint();
    });
}

fn ssh_resolve(name: &str) -> Option<(String, u16)> {
    let cache = resolved();
    if let Some(v) = cache.lock().unwrap().get(name) {
        return v.clone();
    }
    let mut cmd = std::process::Command::new(crate::model::ssh_program("ssh"));
    cmd.args(["-G", "--", name]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let found = cmd.output().ok().filter(|o| o.status.success()).and_then(|o| {
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k).map(|v| v.trim().to_string()));
        let host = get("hostname ")?;
        let port = get("port ").and_then(|p| p.parse().ok()).unwrap_or(22);
        Some((host, port))
    });
    cache.lock().unwrap().insert(name.to_string(), found.clone());
    found
}
