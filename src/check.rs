//! "Verbindung prüfen": what happens on the way to a host, step by step – which
//! address a name stands for, whether the port answers, and for SSH whether the
//! server is the known one and lets us in. A host can have a second address (its
//! Tailscale name, say); both ways are checked and the report says which one the
//! app will take.
//!
//! Nothing is changed by a check: the SSH step signs in with the host's key in batch
//! mode and leaves at once; it never accepts a new or changed host key. Where that
//! sign-in works, the maintenance look follows ([`crate::upkeep`]): free storage, pending
//! updates and a needed restart, only read.
//!
//! "Alle prüfen" runs the same check for many hosts at once ([`Batch`]) and sums each
//! report up in one line ([`verdict`]): in order, something to look at, or not reachable.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::model::{Host, Protocol};

/// How long a port may take to answer (longer than the list's dot: this is asked for).
const TCP_WAIT: Duration = Duration::from_secs(3);
/// How long the SSH sign-in may take before it is given up.
const SSH_WAIT: Duration = Duration::from_secs(14);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark {
    Ok,
    /// Works, but something is worth knowing (an unknown host key, a slow answer).
    Warn,
    Fail,
    /// Just a fact: what a name was resolved to, which way is taken.
    Info,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub mark: Mark,
    pub what: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub host_id: u64,
    /// The connection check itself.
    pub lines: Vec<Line>,
    /// The maintenance look; None where the host can't be asked over SSH.
    pub upkeep: Option<crate::upkeep::Upkeep>,
    pub done: bool,
}

impl Report {
    /// Every line of the report: the connection's, then the maintenance look's.
    pub fn all(&self) -> Vec<Line> {
        let mut v = self.lines.clone();
        v.extend(self.upkeep.iter().flat_map(|u| u.lines()));
        v
    }

    /// What it comes to: the connection in a line – and worth a look, too, when the
    /// connection is fine but the machine wants a hand.
    pub fn verdict(&self) -> Verdict {
        let mut v = verdict(&self.lines);
        if v.mark == Mark::Ok && self.upkeep.as_ref().is_some_and(|u| u.wants_attention()) {
            v.mark = Mark::Warn;
        }
        v
    }
}

/// One port to knock on.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub name: &'static str,
    pub port: u16,
    pub ssh: bool,
    /// The kind of connection that goes to this port.
    pub kind: Protocol,
}

/// The ports of the connections set up for this host, in the order of the detail panel.
/// The same ports a connection of that kind goes to (`Host::port_for`).
pub fn probes(h: &Host) -> Vec<Probe> {
    [
        (h.ssh, Protocol::Ssh, "SSH"),
        (h.rdp, Protocol::Rdp, "Remote Desktop"),
        (h.vnc, Protocol::Vnc, "VNC"),
        (h.powershell, Protocol::PowerShell, "PowerShell (WinRM)"),
        (h.smb, Protocol::Smb, t!("Dateifreigabe (SMB)", "File share (SMB)")),
    ]
    .into_iter()
    .filter(|(set, _, _)| *set)
    .filter_map(|(_, kind, name)| Some(Probe { name, port: h.port_for(kind)?, ssh: kind == Protocol::Ssh, kind }))
    .collect()
}

/// The ways to the host: its address, and the second one if there is one.
pub fn ways(h: &Host) -> Vec<(&'static str, String)> {
    let mut v = Vec::new();
    let (a, b) = (h.address.trim(), h.address2.trim());
    if !a.is_empty() {
        v.push((if b.is_empty() { t!("Adresse", "Address") } else { t!("Erste Adresse", "First address") }, a.to_string()));
    }
    if !b.is_empty() {
        v.push((t!("Zweite Adresse", "Second address"), b.to_string()));
    }
    v
}

/// Host and port of a web page's address ("https://pve:8006/…" → pve, 8006).
pub fn web_target(origin: &str) -> Option<(String, u16)> {
    let (scheme, rest) = origin.split_once("://")?;
    let hostport = rest.split('/').next()?;
    let default = if scheme.eq_ignore_ascii_case("http") { 80 } else { 443 };
    // An IPv6 address is in brackets: [::1]:8006.
    if let Some(end) = hostport.rfind(']') {
        let host = hostport[..=end].trim_matches(['[', ']']).to_string();
        let port = hostport[end + 1..].strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(default);
        return Some((host, port));
    }
    match hostport.rsplit_once(':') {
        Some((h, p)) => Some((h.to_string(), p.parse().ok()?)),
        None => Some((hostport.to_string(), default)),
    }
}

/// Why a port didn't answer, in plain words.
fn tcp_failure(e: &std::io::Error) -> String {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::TimedOut | K::WouldBlock => t!("keine Antwort (Zeitüberschreitung) – Rechner aus, Firewall dazwischen oder falscher Weg", "no response (timed out) – computer off, firewall in between or wrong route").into(),
        // macOS answers a port that was just closed now and then with a reset instead of
        // a refusal; for a connection attempt both mean: nothing listens there.
        K::ConnectionRefused | K::ConnectionReset => t!("abgelehnt – der Rechner antwortet, aber auf dem Port lauscht kein Dienst", "refused – the computer responds, but no service is listening on the port").into(),
        K::NetworkUnreachable | K::HostUnreachable => t!("kein Weg dorthin (Netz nicht erreichbar – VPN/Tailscale an?)", "no route there (network unreachable – is VPN/Tailscale on?)").into(),
        _ => tf!("fehlgeschlagen: {e}", "failed: {e}"),
    }
}

fn knock(addr: SocketAddr) -> Result<Duration, std::io::Error> {
    let t = Instant::now();
    TcpStream::connect_timeout(&addr, TCP_WAIT).map(|_| t.elapsed())
}

/// What ssh's sign-in attempt in batch mode tells: (mark, text). `password` = the host
/// has a stored password or asks for one, so a refused key isn't the end.
pub fn ssh_verdict(code: Option<i32>, stderr: &str, password: bool) -> (Mark, String) {
    let s = stderr.to_lowercase();
    if code == Some(0) {
        return (Mark::Ok, t!("Hostschlüssel bekannt, Anmeldung mit Schlüssel klappt", "Host key known, key login works").into());
    }
    if s.contains("remote host identification has changed") {
        return (
            Mark::Fail,
            t!("Der Server meldet sich mit einem anderen Hostschlüssel als bisher. Es wird nicht automatisch weiterverbunden – erst klären (neu aufgesetzt?), dann den alten Eintrag unter „Bekannte Hosts“ löschen.", "The server presents a different host key than before. It will not reconnect automatically – clarify first (set up anew?), then delete the old entry under “Known hosts”.").into(),
        );
    }
    if s.contains("host key verification failed") || s.contains("host key is known for") {
        return (Mark::Warn, t!("Hostschlüssel noch nicht bekannt – beim ersten Verbinden wird der Fingerabdruck zur Bestätigung gezeigt", "Host key not known yet – the fingerprint is shown for confirmation on first connect").into());
    }
    if s.contains("too many authentication failures") {
        return (Mark::Fail, t!("Zu viele Schlüssel angeboten – im Host einen bestimmten Schlüssel wählen", "Too many keys offered – choose a specific key in the host").into());
    }
    if s.contains("permission denied") {
        return if password {
            (Mark::Warn, t!("Hostschlüssel bekannt; kein Schlüssel wird angenommen – beim Verbinden gilt das Kennwort", "Host key known; no key is accepted – the password applies when connecting").into())
        } else {
            (Mark::Fail, t!("Hostschlüssel bekannt, aber die Anmeldung wird abgelehnt: kein angebotener Schlüssel wird angenommen und kein Kennwort ist gespeichert", "Host key known, but login is rejected: no offered key is accepted and no password is saved").into())
        };
    }
    if s.contains("could not resolve hostname") {
        return (Mark::Fail, t!("ssh kann den Namen nicht auflösen", "ssh cannot resolve the name").into());
    }
    if s.contains("timed out") || code.is_none() {
        return (Mark::Fail, t!("keine Antwort vom SSH-Dienst (Zeitüberschreitung)", "no response from the SSH service (timed out)").into());
    }
    if s.contains("connection refused") {
        return (Mark::Fail, t!("abgelehnt – auf dem Port lauscht kein SSH-Dienst", "refused – no SSH service is listening on the port").into());
    }
    if s.contains("connection closed") || s.contains("connection reset") || s.contains("kex_exchange_identification") {
        return (Mark::Fail, t!("Der Server beendet die Verbindung, bevor die Anmeldung beginnt (Sperrliste, MaxStartups oder kein SSH auf dem Port)", "The server closes the connection before login begins (block list, MaxStartups or no SSH on the port)").into());
    }
    let last = stderr.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or(t!("ohne Meldung", "no message"));
    (Mark::Fail, tf!("fehlgeschlagen: {last}", "failed: {last}"))
}

/// Signs in with ssh in batch mode and leaves at once. Returns exit code (None: gave
/// up waiting) and what ssh wrote.
fn ssh_try(h: &Host, address: &str) -> (Option<i32>, String) {
    let mut probe = h.clone();
    probe.address = address.to_string();
    probe.startup_command.clear();
    let mut cmd = std::process::Command::new(crate::model::ssh_program("ssh"));
    cmd.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=6", "-o", "StrictHostKeyChecking=yes", "-o", "NumberOfPasswordPrompts=0"]);
    cmd.args(probe.ssh_args()).arg("exit");
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let Ok(mut child) = cmd.spawn() else { return (Some(-1), t!("ssh konnte nicht gestartet werden", "ssh could not be started").into()) };
    let end = Instant::now() + SSH_WAIT;
    let code = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.code(),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(80)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        use std::io::Read;
        let _ = e.read_to_string(&mut err);
    }
    (code, err)
}

/// Starts the check in the background; the report fills line by line.
pub fn start(ctx: &eframe::egui::Context, host: Host, demo: bool) -> Arc<Mutex<Report>> {
    let report = Arc::new(Mutex::new(Report { host_id: host.id, ..Default::default() }));
    let (out, ctx) = (report.clone(), ctx.clone());
    std::thread::spawn(move || {
        let push = |mark: Mark, what: String, detail: String| {
            out.lock().unwrap().lines.push(Line { mark, what, detail });
            ctx.request_repaint();
        };
        if demo {
            // The preview shows what a report looks like without touching the network.
            for l in demo_lines(&host) {
                push(l.mark, l.what, l.detail);
            }
            out.lock().unwrap().upkeep = host.ssh.then(|| crate::upkeep::Upkeep::demo(1, &host));
        } else if run(&host, &push) {
            look_after(&host, &out);
        }
        out.lock().unwrap().done = true;
        ctx.request_repaint();
    });
    report
}

/// The maintenance look, after a check that got in over SSH.
fn look_after(h: &Host, out: &Mutex<Report>) {
    let found = crate::upkeep::look(h);
    let mut r = out.lock().unwrap();
    match found {
        Ok(u) => r.upkeep = Some(u),
        // No fault of the connection: a router or a NAS without a shell, say.
        Err(why) => r.lines.push(Line { mark: Mark::Info, what: t!("Wartungsblick", "Maintenance").into(), detail: why }),
    }
}

/// Checks the host line by line. Returns whether a sign-in over SSH works without
/// anybody typing: with a key, or with the stored password.
fn run(h: &Host, push: &dyn Fn(Mark, String, String)) -> bool {
    let mut gets_in = false;
    let lets_in = |code: Option<i32>, err: &str| code == Some(0) || (!h.password.is_empty() && err.to_lowercase().contains("permission denied"));
    let probes = probes(h);
    let via_jump = !h.jump_host.trim().is_empty();
    let password = !h.password.is_empty() || h.identity_file.trim() == "-";
    // For each kind of connection the first way that answers on its port: the one a
    // connection of that kind takes (`reach::route`, which knocks on the same port).
    let mut taken: Vec<Option<(&str, String)>> = vec![None; probes.len()];
    for (way, (label, address)) in ways(h).into_iter().enumerate() {
        if via_jump {
            // Only SSH goes through the jump host; the other kinds go straight and are
            // knocked on below.
            push(Mark::Info, label.to_string(), tf!("{address} – über den Sprung-Host {}: von hier aus nicht direkt prüfbar", "{address} – via the jump host {}: cannot be checked directly from here", h.jump_host.trim()));
            if let Some(n) = probes.iter().position(|p| p.ssh) {
                let (code, err) = ssh_try(h, &address);
                gets_in |= lets_in(code, &err);
                let (m, t) = ssh_verdict(code, &err, password);
                push(m, tf!("{label} · SSH-Anmeldung", "{label} · SSH login"), t);
                // Through a jump host the app always goes to the first address.
                if way == 0 && m != Mark::Fail {
                    taken[n] = Some((label, address.clone()));
                }
            }
            if probes.iter().all(|p| p.ssh) {
                continue;
            }
        }
        // A name from .ssh/config stands for something else: say what.
        let (mut name, mut ssh_port) = (address.clone(), None);
        if address.parse::<std::net::IpAddr>().is_err() {
            if let Some((real, p)) = crate::reach::alias(&address) {
                if real != address {
                    push(Mark::Info, format!("{label} · SSH-Alias"), tf!("{address} steht in .ssh/config für {real}, Port {p}", "{address} is listed in .ssh/config for {real}, port {p}"));
                    name = real;
                    ssh_port = Some(p);
                }
            }
        }
        let ip = match (name.as_str(), 0).to_socket_addrs() {
            Ok(mut a) => match a.next() {
                Some(a) => a.ip(),
                None => {
                    push(Mark::Fail, format!("{label} · Name"), tf!("{name} lässt sich nicht auflösen (DNS)", "{name} cannot be resolved (DNS)"));
                    continue;
                }
            },
            Err(_) => {
                push(Mark::Fail, format!("{label} · Name"), tf!("{name} lässt sich nicht auflösen (DNS) – Tippfehler, oder der Name gilt nur in einem anderen Netz", "{name} cannot be resolved (DNS) – typo, or the name only works in another network"));
                continue;
            }
        };
        if name.parse::<std::net::IpAddr>().is_err() {
            push(Mark::Info, format!("{label} · Name"), format!("{name} → {ip}"));
        }
        if probes.is_empty() {
            push(Mark::Info, label.to_string(), tf!("{ip} – für diesen Host ist keine Verbindung mit eigenem Port eingerichtet", "{ip} – no connection with its own port is set up for this host"));
        }
        for (n, p) in probes.iter().enumerate() {
            if p.ssh && via_jump {
                continue;
            }
            // The alias' port counts for SSH when the host keeps the standard one.
            let port = if p.ssh && p.port == 22 { ssh_port.unwrap_or(22) } else { p.port };
            match knock(SocketAddr::new(ip, port)) {
                Ok(d) => {
                    push(Mark::Ok, format!("{label} · {}", p.name), tf!("{ip}:{port} antwortet ({} ms)", "{ip}:{port} responds ({} ms)", d.as_millis()));
                    if taken[n].is_none() {
                        taken[n] = Some((label, address.clone()));
                    }
                    if p.ssh {
                        let (code, err) = ssh_try(h, &address);
                        gets_in |= lets_in(code, &err);
                        let (m, t) = ssh_verdict(code, &err, password);
                        push(m, tf!("{label} · SSH-Anmeldung", "{label} · SSH login"), t);
                    }
                }
                Err(e) => push(Mark::Fail, format!("{label} · {}", p.name), format!("{ip}:{port} {}", tcp_failure(&e))),
            }
        }
    }
    // Web pages have addresses of their own.
    for w in &h.web {
        let Some((host, port)) = web_target(&w.origin()) else { continue };
        let what = format!("Web · {}", w.display_name());
        match (host.as_str(), port).to_socket_addrs().ok().and_then(|mut a| a.next()) {
            None => push(Mark::Fail, what, tf!("{host} lässt sich nicht auflösen (DNS)", "{host} cannot be resolved (DNS)")),
            Some(a) => match knock(a) {
                Ok(d) => push(Mark::Ok, what, tf!("{a} antwortet ({} ms)", "{a} responds ({} ms)", d.as_millis())),
                Err(e) => push(Mark::Fail, what, format!("{a} {}", tcp_failure(&e))),
            },
        }
    }
    if !h.address.trim().is_empty() {
        for l in way_lines(&probes, &taken) {
            push(l.mark, l.what, l.detail);
        }
    }
    let installed = std::path::Path::new(&crate::remote::teamviewer_program()).exists();
    if let Some(l) = teamviewer_line(h, installed) {
        push(l.mark, l.what, l.detail);
    }
    gets_in
}

/// "Weg der App": where a connection goes. One line when every kind of connection set
/// up for the host takes the same way (or none finds one); otherwise one line per
/// kind – SSH may answer at the first address and Remote Desktop only at the second.
pub fn way_lines(probes: &[Probe], taken: &[Option<(&str, String)>]) -> Vec<Line> {
    let none = t!("Keine Adresse antwortet – eine Verbindung käme nicht zustande", "No address responds – a connection would not be established");
    let way = way();
    let Some(first) = taken.first() else { return Vec::new() };
    if taken.iter().all(|t| t == first) {
        return vec![match first {
            Some((label, address)) => Line { mark: Mark::Info, what: way.into(), detail: format!("{label}: {address}") },
            None => Line { mark: Mark::Fail, what: way.into(), detail: none.into() },
        }];
    }
    probes
        .iter()
        .zip(taken)
        .map(|(p, t)| match t {
            Some((label, address)) => Line { mark: Mark::Info, what: format!("{way} · {}", p.name), detail: format!("{label}: {address}") },
            None => Line { mark: Mark::Fail, what: format!("{way} · {}", p.name), detail: none.into() },
        })
        .collect()
}

/// TeamViewer has no port to knock on: what can be said beforehand is which way the
/// app will take – the installed TeamViewer, the session link or TeamViewer Web.
pub fn teamviewer_line(h: &Host, installed: bool) -> Option<Line> {
    use crate::model::TeamViewerWay as W;
    if !h.teamviewer {
        return None;
    }
    let way = h.teamviewer_way(installed);
    let mark = match way {
        W::App | W::LinkToApp => Mark::Ok,
        W::LinkInTab | W::Web => Mark::Warn,
        W::Nothing => Mark::Fail,
    };
    let mut detail = way.describe().to_string();
    if !h.teamviewer_link.trim().is_empty() && crate::model::teamviewer_link(&h.teamviewer_link).is_none() {
        detail.push_str(t!(". Der hinterlegte Sitzungslink wird nicht geöffnet: nur https-Links von teamviewer.com", ". The stored session link is not opened: only https links from teamviewer.com"));
    }
    Some(Line { mark, what: "TeamViewer".into(), detail })
}

fn demo_lines(h: &Host) -> Vec<Line> {
    let l = |mark, what: &str, detail: &str| Line { mark, what: what.into(), detail: detail.into() };
    let mut v = vec![
        l(Mark::Info, t!("Erste Adresse · SSH-Alias", "First address · SSH alias"), &tf!("{} steht in .ssh/config für 192.0.2.12, Port 22", "{} is listed in .ssh/config for 192.0.2.12, port 22", h.address.trim())),
        l(Mark::Ok, t!("Erste Adresse · SSH", "First address · SSH"), t!("192.0.2.12:22 antwortet (3 ms)", "192.0.2.12:22 responds (3 ms)")),
        l(Mark::Ok, t!("Erste Adresse · SSH-Anmeldung", "First address · SSH login"), t!("Hostschlüssel bekannt, Anmeldung mit Schlüssel klappt", "Host key known, key login works")),
        l(Mark::Fail, t!("Zweite Adresse · SSH", "Second address · SSH"), t!("100.64.0.12:22 keine Antwort (Zeitüberschreitung) – Rechner aus, Firewall dazwischen oder falscher Weg", "100.64.0.12:22 no response (timeout) – computer off, firewall in between or wrong route")),
    ];
    v.push(l(Mark::Info, t!("Weg der App", "Route taken by the app"), &tf!("Erste Adresse: {}", "First address: {}", h.address.trim())));
    v
}

// ── All hosts at once ───────────────────────────────────────────────────────

/// How many hosts are checked at the same time.
const BATCH_WORKERS: usize = 6;

/// "Alle prüfen": one report per host, filled by a few workers in the background.
pub struct Batch {
    pub reports: Vec<Arc<Mutex<Report>>>,
    /// Only the hosts with something to look at are listed.
    pub problems_only: bool,
    /// The host whose lines are shown under its row.
    pub open: Option<u64>,
}

impl Batch {
    /// Starts checking these hosts; `wake` is called whenever a report got a line (the
    /// window redraws then). In the preview nothing touches the network.
    pub fn start(hosts: Vec<Host>, demo: bool, wake: Arc<dyn Fn() + Send + Sync>) -> Batch {
        let reports: Vec<Arc<Mutex<Report>>> = hosts.iter().map(|h| Arc::new(Mutex::new(Report { host_id: h.id, ..Default::default() }))).collect();
        let queue: Arc<Mutex<std::collections::VecDeque<(usize, Host, Arc<Mutex<Report>>)>>> =
            Arc::new(Mutex::new(hosts.into_iter().zip(reports.iter().cloned()).enumerate().map(|(i, (h, r))| (i, h, r)).collect()));
        let workers = BATCH_WORKERS.min(reports.len());
        for _ in 0..workers {
            let (queue, wake) = (queue.clone(), wake.clone());
            std::thread::spawn(move || loop {
                let next = queue.lock().unwrap().pop_front();
                let Some((index, host, out)) = next else { break };
                if demo {
                    let lines = demo_batch_lines(index, &host);
                    let fine = host.ssh && lines.iter().all(|l| l.mark != Mark::Fail) && index % 5 != 1;
                    let mut r = out.lock().unwrap();
                    r.lines = lines;
                    r.upkeep = fine.then(|| crate::upkeep::Upkeep::demo(index, &host));
                } else {
                    let push = |mark: Mark, what: String, detail: String| {
                        out.lock().unwrap().lines.push(Line { mark, what, detail });
                        wake();
                    };
                    if run(&host, &push) {
                        look_after(&host, &out);
                    }
                }
                out.lock().unwrap().done = true;
                wake();
            });
        }
        Batch { reports, problems_only: false, open: None }
    }

    pub fn done(&self) -> bool {
        self.reports.iter().all(|r| r.lock().unwrap().done)
    }

    /// How many hosts are in order, have something to look at, failed, had nothing to
    /// check, and are still being checked.
    pub fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for r in &self.reports {
            let r = r.lock().unwrap();
            if !r.done {
                c.running += 1;
                continue;
            }
            match r.verdict().mark {
                Mark::Ok => c.ok += 1,
                Mark::Warn => c.warn += 1,
                Mark::Fail => c.fail += 1,
                Mark::Info => c.nothing += 1,
            }
        }
        c
    }

    /// What the maintenance looks add up to: "Neustart nötig: 2 · 15 Updates auf 3
    /// Hosts · wenig Platz: 1". Empty when nobody wants anything.
    pub fn upkeep_text(&self) -> String {
        let all: Vec<crate::upkeep::Upkeep> = self.reports.iter().filter_map(|r| r.lock().unwrap().upkeep.clone()).collect();
        let mut parts = Vec::new();
        let restart = all.iter().filter(|u| u.reboot == Some(true)).count();
        if restart > 0 {
            parts.push(tf!("Neustart nötig: {restart}", "Restart needed: {restart}"));
        }
        let waiting: Vec<u32> = all.iter().filter_map(|u| u.updates).filter(|n| *n > 0).collect();
        match (waiting.iter().sum::<u32>(), waiting.len()) {
            (0, _) => {}
            (1, _) => parts.push(t!("1 Update", "1 update").into()),
            (n, 1) => parts.push(tf!("{n} Updates auf 1 Host", "{n} updates on 1 host")),
            (n, hosts) => parts.push(tf!("{n} Updates auf {hosts} Hosts", "{n} updates on {hosts} hosts")),
        }
        let full = all.iter().filter(|u| u.disks.iter().any(|d| d.tight())).count();
        if full > 0 {
            parts.push(tf!("wenig Platz: {full}", "low storage: {full}"));
        }
        parts.join(" · ")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counts {
    pub ok: usize,
    pub warn: usize,
    pub fail: usize,
    pub nothing: usize,
    pub running: usize,
}

impl Counts {
    /// "7 in Ordnung · 2 mit Hinweis · 1 nicht in Ordnung".
    pub fn text(&self) -> String {
        let mut parts = Vec::new();
        if self.ok > 0 {
            parts.push(tf!("{} in Ordnung", "{} OK", self.ok));
        }
        if self.warn > 0 {
            parts.push(tf!("{} mit Hinweis", "{} with warning", self.warn));
        }
        if self.fail > 0 {
            parts.push(tf!("{} nicht in Ordnung", "{} not OK", self.fail));
        }
        if self.nothing > 0 {
            parts.push(tf!("{} ohne prüfbaren Port", "{} without a checkable port", self.nothing));
        }
        if self.running > 0 {
            parts.push(tf!("{} in Arbeit", "{} in progress", self.running));
        }
        parts.join(" · ")
    }
}

impl Mark {
    /// The shape and colour a mark is shown with.
    pub fn state(self) -> crate::kit::State {
        match self {
            Mark::Ok => crate::kit::State::Good,
            Mark::Warn => crate::kit::State::Attention,
            Mark::Fail => crate::kit::State::Broken,
            Mark::Info => crate::kit::State::Unknown,
        }
    }
}

/// A finished report in one line.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    /// Ok: everything set up for the host answers. Warn: a connection would come about,
    /// but something is worth a look (the second address is silent, an unknown host
    /// key). Fail: something set up for the host doesn't work on the way the app takes,
    /// or no way answers at all. Info: nothing with a port of its own to check.
    pub mark: Mark,
    pub text: String,
}

/// The way labels a line's "what" can start with (see [`ways`]).
// In the language of the interface: they are matched against the lines check() wrote.
fn way_labels() -> [&'static str; 3] {
    [t!("Erste Adresse", "First address"), t!("Zweite Adresse", "Second address"), t!("Adresse", "Address")]
}

fn way_of(what: &str) -> Option<&'static str> {
    way_labels().into_iter().find(|w| what == *w || what.starts_with(&format!("{w} ·")))
}

/// What the lines about the way a connection takes are called (see [`way_lines`]).
fn way() -> &'static str {
    t!("Weg der App", "Route taken by the app")
}

/// The kind of connection a "Weg der App" line speaks of; None: of every kind.
fn way_line(l: &Line) -> Option<Option<&str>> {
    if l.what == way() {
        Some(None)
    } else {
        l.what.strip_prefix(way()).and_then(|r| r.strip_prefix(" · ")).map(Some)
    }
}

pub fn verdict(lines: &[Line]) -> Verdict {
    // The way each kind of connection takes ("Weg der App": "Erste Adresse: pve", or
    // "Weg der App · Remote Desktop": "Zweite Adresse: …" when the kinds differ).
    let taken: Vec<(Option<&str>, &str)> =
        lines.iter().filter(|l| l.mark == Mark::Info).filter_map(|l| Some((way_line(l)?, way_of(l.detail.split(':').next().unwrap_or(""))?))).collect();
    // Kinds of connection no way answers for.
    let dead: Vec<&str> = lines.iter().filter(|l| l.mark == Mark::Fail).filter_map(|l| way_line(l).flatten()).collect();
    let line = |l: &Line| format!("{}: {}", l.what, l.detail);
    let fails: Vec<&Line> = lines.iter().filter(|l| l.mark == Mark::Fail).collect();
    // A silent way is no failure as long as the connection it is about takes the other one.
    let elsewhere = |l: &Line| {
        let Some(way) = way_of(&l.what) else { return false };
        let rest = l.what.split_once(" · ").map(|(_, r)| r).unwrap_or("");
        // "SSH-Anmeldung" ("SSH login") belongs to SSH.
        let kind = rest.strip_suffix("-Anmeldung").or_else(|| rest.strip_suffix(" login")).unwrap_or(rest);
        if dead.contains(&kind) {
            return false;
        }
        match taken.iter().find(|(k, _)| *k == Some(kind)).or(taken.iter().find(|(k, _)| k.is_none())) {
            Some((_, t)) => *t != way,
            // About the way itself (its name doesn't resolve): unused if every
            // connection that finds a way takes another one.
            None => !taken.is_empty() && taken.iter().all(|(_, t)| *t != way),
        }
    };
    let about_way = |l: &Line| way_line(l).is_some();
    let serious: Vec<&Line> = fails.iter().copied().filter(|l| !elsewhere(l)).collect();
    if let Some(first) = serious.iter().find(|l| !about_way(l)).or(serious.first()) {
        let more = serious.iter().filter(|l| !about_way(l)).count().saturating_sub(1);
        let text = if more > 0 { tf!("{} (und {more} weitere)", "{} (and {more} more)", line(first)) } else { line(first) };
        return Verdict { mark: Mark::Fail, text };
    }
    if let Some(first) = fails.first() {
        return Verdict { mark: Mark::Warn, text: tf!("{} – nur ein Ausweichweg, die App nimmt den anderen", "{} – only a fallback route, the app uses the other one", line(first)) };
    }
    if let Some(first) = lines.iter().find(|l| l.mark == Mark::Warn) {
        return Verdict { mark: Mark::Warn, text: line(first) };
    }
    let ok: Vec<&str> = lines.iter().filter(|l| l.mark == Mark::Ok).map(|l| l.what.split_once(" · ").map(|(way, rest)| if way_of(way).is_some() { rest } else { l.what.as_str() }).unwrap_or(l.what.as_str())).collect();
    if ok.is_empty() {
        return Verdict { mark: Mark::Info, text: t!("Nichts mit eigenem Port zu prüfen", "Nothing with its own port to check").into() };
    }
    let mut names: Vec<&str> = Vec::new();
    for n in ok {
        if !names.contains(&n) {
            names.push(n);
        }
    }
    Verdict { mark: Mark::Ok, text: names.join(", ") }
}

/// The preview's reports: made up from what is set up for the host, a few of them
/// with something to look at, so every colour shows. Nothing touches the network.
fn demo_batch_lines(index: usize, h: &Host) -> Vec<Line> {
    let l = |mark, what: String, detail: String| Line { mark, what, detail };
    let probes = probes(h);
    let address = h.address.trim().to_string();
    let mut v = Vec::new();
    if probes.is_empty() && h.web.is_empty() {
        v.push(l(Mark::Info, t!("Adresse", "Address").into(), tf!("{address} – für diesen Host ist keine Verbindung mit eigenem Port eingerichtet", "{address} – no connection with its own port is set up for this host")));
        return v;
    }
    let down = index % 5 == 3;
    for p in &probes {
        if down {
            v.push(l(Mark::Fail, tf!("Adresse · {}", "Address · {}", p.name), tf!("{address}:{} keine Antwort (Zeitüberschreitung) – Rechner aus, Firewall dazwischen oder falscher Weg", "{address}:{} no response (timed out) – computer off, firewall in between or wrong route", p.port)));
            continue;
        }
        v.push(l(Mark::Ok, tf!("Adresse · {}", "Address · {}", p.name), tf!("{address}:{} antwortet ({} ms)", "{address}:{} responds ({} ms)", p.port, 2 + index % 7)));
        if p.ssh {
            if index % 5 == 1 {
                v.push(l(Mark::Warn, t!("Adresse · SSH-Anmeldung", "Address · SSH login").into(), t!("Hostschlüssel noch nicht bekannt – beim ersten Verbinden wird der Fingerabdruck zur Bestätigung gezeigt", "Host key not known yet – the fingerprint is shown for confirmation on first connect").into()));
            } else {
                v.push(l(Mark::Ok, t!("Adresse · SSH-Anmeldung", "Address · SSH login").into(), t!("Hostschlüssel bekannt, Anmeldung mit Schlüssel klappt", "Host key known, key login works").into()));
            }
        }
    }
    for w in &h.web {
        let mark = if down { Mark::Fail } else { Mark::Ok };
        let detail = if down { t!("keine Antwort (Zeitüberschreitung) – Rechner aus, Firewall dazwischen oder falscher Weg", "no response (timed out) – computer off, firewall in between or wrong route").to_string() } else { tf!("antwortet ({} ms)", "responds ({} ms)", 4 + index % 9) };
        v.push(l(mark, format!("Web · {}", w.display_name()), detail));
    }
    if !probes.is_empty() {
        if down {
            v.push(l(Mark::Fail, t!("Weg der App", "Route taken by the app").into(), t!("Keine Adresse antwortet – eine Verbindung käme nicht zustande", "No address responds – a connection would not be established").into()));
        } else {
            v.push(l(Mark::Info, t!("Weg der App", "Route taken by the app").into(), tf!("Adresse: {address}", "Address: {address}")));
        }
    }
    v
}

/// `--pruefe-alle`: checks every host without the window and prints one line per host
/// (with the lines of its report where something is not in order). Returns whether
/// nothing failed.
pub fn print_all(hosts: Vec<Host>, demo: bool) -> bool {
    if hosts.is_empty() {
        println!("Keine Hosts im Tresor.");
        return true;
    }
    let names: Vec<(u64, String, String)> = hosts.iter().map(|h| (h.id, h.display_name().to_string(), h.address.trim().to_string())).collect();
    let batch = Batch::start(hosts, demo, Arc::new(|| {}));
    while !batch.done() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let width = names.iter().map(|n| n.1.chars().count()).max().unwrap_or(0).min(32);
    for (r, (_, name, address)) in batch.reports.iter().zip(&names) {
        let r = r.lock().unwrap();
        let v = r.verdict();
        let tag = match v.mark {
            Mark::Ok => "[ OK ]",
            Mark::Warn => "[HINW]",
            Mark::Fail => "[FEHL]",
            Mark::Info => "[ -- ]",
        };
        let upkeep = r.upkeep.as_ref().map(|u| format!("  |  {}", u.short())).unwrap_or_default();
        println!("{tag} {name:<width$}  {address}  –  {}{upkeep}", v.text);
        if matches!(v.mark, Mark::Warn | Mark::Fail) {
            for l in r.all().iter().filter(|l| l.mark != Mark::Ok) {
                let sign = match l.mark {
                    Mark::Fail => "✗",
                    Mark::Warn => "!",
                    _ => "→",
                };
                println!("         {sign} {}: {}", l.what, l.detail);
            }
        }
    }
    let c = batch.counts();
    println!("{} Hosts: {}", names.len(), c.text());
    let upkeep = batch.upkeep_text();
    if !upkeep.is_empty() {
        println!("{upkeep}");
    }
    c.fail == 0
}

#[cfg(test)]
mod batch_tests {
    use super::*;

    fn l(mark: Mark, what: &str, detail: &str) -> Line {
        Line { mark, what: what.into(), detail: detail.into() }
    }

    #[test]
    fn a_report_comes_down_to_one_line() {
        // Everything answers: in order, and it says what was looked at (each thing once).
        let v = verdict(&[
            l(Mark::Info, "Erste Adresse · SSH-Alias", "pve steht in .ssh/config für 198.51.100.43, Port 22"),
            l(Mark::Ok, "Erste Adresse · SSH", "198.51.100.43:22 antwortet (2 ms)"),
            l(Mark::Ok, "Erste Adresse · SSH-Anmeldung", "Hostschlüssel bekannt, Anmeldung mit Schlüssel klappt"),
            l(Mark::Ok, "Zweite Adresse · SSH", "100.64.0.10:22 antwortet (30 ms)"),
            l(Mark::Ok, "Web · Proxmox", "198.51.100.43:8006 antwortet (3 ms)"),
            l(Mark::Info, "Weg der App", "Erste Adresse: pve"),
        ]);
        assert_eq!(v, Verdict { mark: Mark::Ok, text: "SSH, SSH-Anmeldung, Web · Proxmox".into() });
        // The second address is silent, the first one is taken: worth a look, no failure.
        let v = verdict(&[
            l(Mark::Ok, "Erste Adresse · SSH", "198.51.100.36:22 antwortet (3 ms)"),
            l(Mark::Fail, "Zweite Adresse · SSH", "100.64.0.12:22 keine Antwort"),
            l(Mark::Info, "Weg der App", "Erste Adresse: server2"),
        ]);
        assert_eq!(v.mark, Mark::Warn);
        assert!(v.text.starts_with("Zweite Adresse · SSH") && v.text.contains("Ausweichweg"), "{}", v.text);
        // The other way round – only the second address answers – is the same.
        let v = verdict(&[
            l(Mark::Fail, "Erste Adresse · Name", "pve.fritz.box lässt sich nicht auflösen (DNS)"),
            l(Mark::Ok, "Zweite Adresse · SSH", "100.64.0.10:22 antwortet (30 ms)"),
            l(Mark::Info, "Weg der App", "Zweite Adresse: pve.tailnet.example.net"),
        ]);
        assert_eq!(v.mark, Mark::Warn);
        // Something set up doesn't work on the way taken: not in order.
        let v = verdict(&[
            l(Mark::Ok, "Adresse · SSH", "198.51.100.90:22 antwortet (1 ms)"),
            l(Mark::Fail, "Adresse · SSH-Anmeldung", "Anmeldung abgelehnt"),
            l(Mark::Fail, "Adresse · Remote Desktop", "198.51.100.90:3389 abgelehnt"),
            l(Mark::Info, "Weg der App", "Adresse: 198.51.100.90"),
        ]);
        assert_eq!(v.mark, Mark::Fail);
        assert!(v.text.starts_with("Adresse · SSH-Anmeldung") && v.text.ends_with("(und 1 weitere)"), "{}", v.text);
        // No way answers: the port's line says why, not the summing-up line.
        let v = verdict(&[l(Mark::Fail, "Adresse · SSH", "198.51.100.199:22 keine Antwort"), l(Mark::Fail, "Weg der App", "Keine Adresse antwortet")]);
        assert_eq!(v, Verdict { mark: Mark::Fail, text: "Adresse · SSH: 198.51.100.199:22 keine Antwort".into() });
        // A web page that doesn't answer counts, whatever way is taken.
        let v = verdict(&[l(Mark::Ok, "Adresse · SSH", "…"), l(Mark::Fail, "Web · Router", "198.51.100.1:443 abgelehnt"), l(Mark::Info, "Weg der App", "Adresse: x")]);
        assert_eq!(v.mark, Mark::Fail);
        // An unknown host key is a hint.
        let v = verdict(&[l(Mark::Ok, "Adresse · SSH", "…"), l(Mark::Warn, "Adresse · SSH-Anmeldung", "Hostschlüssel noch nicht bekannt"), l(Mark::Info, "Weg der App", "Adresse: x")]);
        assert_eq!(v.mark, Mark::Warn);
        // Only RustDesk or TeamViewer: nothing to knock on.
        assert_eq!(verdict(&[l(Mark::Info, "Adresse", "… keine Verbindung mit eigenem Port eingerichtet")]).mark, Mark::Info);
        assert_eq!(verdict(&[]).mark, Mark::Info);
    }

    /// The whole batch against this machine: a port that listens, one that doesn't, a
    /// name nobody knows – more hosts than workers, every report finished.
    #[test]
    fn all_hosts_are_checked_and_counted() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let open = listener.local_addr().unwrap().port();
        let host = |id: u64, address: &str, port: u16| Host { id, ssh: false, rdp: true, rdp_port: port, address: address.into(), label: format!("h{id}"), ..Default::default() };
        let mut hosts: Vec<Host> = (1..=8).map(|id| host(id, "127.0.0.1", open)).collect();
        hosts.push(host(9, "gibt-es-nicht.invalid", open));
        hosts.push(Host { id: 10, label: "nur RustDesk".into(), rustdesk_id: "123456789".into(), ..Default::default() });
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let w = woken.clone();
        let batch = Batch::start(hosts, false, Arc::new(move || {
            w.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }));
        let t = Instant::now();
        while !batch.done() && t.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(batch.done());
        let c = batch.counts();
        assert_eq!((c.ok, c.fail, c.running), (8, 1, 0), "{c:?}");
        assert_eq!(c.ok + c.warn + c.fail + c.nothing, 10);
        assert!(woken.load(std::sync::atomic::Ordering::Relaxed) >= 10);
        assert_eq!(batch.reports[8].lock().unwrap().host_id, 9);
        assert!(c.text().contains("8 in Ordnung") && c.text().contains("1 nicht in Ordnung"), "{}", c.text());
        drop(listener);
    }

    #[test]
    fn the_preview_shows_every_colour_without_the_network() {
        let hosts: Vec<Host> = (0..10u64).map(|id| Host { id: id + 1, ssh: true, port: 22, address: format!("192.0.2.{id}"), label: format!("h{id}"), ..Default::default() }).collect();
        let batch = Batch::start(hosts, true, Arc::new(|| {}));
        let t = Instant::now();
        while !batch.done() && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let c = batch.counts();
        // Two with an unknown host key, one whose machine wants a restart, one nearly full.
        assert_eq!((c.ok, c.warn, c.fail, c.running), (4, 4, 2, 0), "{c:?}");
        assert_eq!(batch.upkeep_text(), "Neustart nötig: 1 · 17 Updates auf 3 Hosts · wenig Platz: 1");
    }
}

#[cfg(test)]
mod teamviewer_tests {
    use super::*;

    #[test]
    fn the_check_says_which_way_teamviewer_takes() {
        let mut h = Host { teamviewer: true, teamviewer_link: "https://get.teamviewer.com/s1".into(), ..Default::default() };
        assert_eq!(teamviewer_line(&Host::default(), true), None);
        let l = teamviewer_line(&h, true).unwrap();
        assert_eq!((l.mark, l.what.as_str()), (Mark::Ok, "TeamViewer"));
        assert!(l.detail.contains("Browser"));
        let l = teamviewer_line(&h, false).unwrap();
        assert_eq!(l.mark, Mark::Warn);
        assert!(l.detail.contains("nicht installiert") && l.detail.contains("Tab"));
        // A link to somewhere else is named, and nothing would be opened.
        h.teamviewer_link = "https://example.org/s1".into();
        let l = teamviewer_line(&h, true).unwrap();
        assert_eq!(l.mark, Mark::Fail);
        assert!(l.detail.contains("wird nicht geöffnet"));
        // The link never appears in the report.
        h.teamviewer_link = "https://get.teamviewer.com/v15/s1-geheim".into();
        assert!(!teamviewer_line(&h, true).unwrap().detail.contains("geheim"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ports_of_what_is_set_up() {
        let h = Host { ssh: true, port: 2222, rdp: true, vnc: true, vnc_port: 5901, smb: true, ..Default::default() };
        let p: Vec<(&str, u16)> = probes(&h).iter().map(|p| (p.name, p.port)).collect();
        assert_eq!(p, vec![("SSH", 2222), ("Remote Desktop", 3389), ("VNC", 5901), ("Dateifreigabe (SMB)", 445)]);
        assert!(probes(&Host { ssh: false, rustdesk: true, ..Default::default() }).is_empty());
    }

    #[test]
    fn both_addresses_are_ways() {
        let mut h = Host { address: " server2 ".into(), ..Default::default() };
        assert_eq!(ways(&h), vec![("Adresse", "server2".to_string())]);
        h.address2 = "server2.tailnet.example.net".into();
        assert_eq!(ways(&h).iter().map(|w| w.0).collect::<Vec<_>>(), vec!["Erste Adresse", "Zweite Adresse"]);
    }

    #[test]
    fn where_a_web_page_lives() {
        assert_eq!(web_target("https://198.51.100.43:8006"), Some(("198.51.100.43".into(), 8006)));
        assert_eq!(web_target("http://router"), Some(("router".into(), 80)));
        assert_eq!(web_target("https://pbs.example/path"), Some(("pbs.example".into(), 443)));
        assert_eq!(web_target("https://[fd7a::1]:8443"), Some(("fd7a::1".into(), 8443)));
        assert_eq!(web_target("kein-schema"), None);
    }

    #[test]
    fn what_ssh_says_is_put_in_plain_words() {
        assert_eq!(ssh_verdict(Some(0), "", false).0, Mark::Ok);
        // A changed identity is never waved through.
        let (m, t) = ssh_verdict(Some(255), "@@@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @@@\nHost key verification failed.", true);
        assert_eq!(m, Mark::Fail);
        assert!(t.contains("nicht automatisch weiterverbunden"));
        // A server never seen before is a hint, not a fault.
        assert_eq!(ssh_verdict(Some(255), "No ED25519 host key is known for server2 and you have requested strict checking.\nHost key verification failed.", false).0, Mark::Warn);
        // Refused key: fatal without a password, a hint with one.
        let denied = "root@198.51.100.36: Permission denied (publickey,password).";
        assert_eq!(ssh_verdict(Some(255), denied, false).0, Mark::Fail);
        assert_eq!(ssh_verdict(Some(255), denied, true).0, Mark::Warn);
        assert!(ssh_verdict(None, "", false).1.contains("Zeitüberschreitung"));
        assert!(ssh_verdict(Some(255), "ssh: connect to host x port 22: Connection timed out", false).1.contains("Zeitüberschreitung"));
        assert!(ssh_verdict(Some(255), "ssh: Could not resolve hostname docker: Name or service not known", false).1.contains("auflösen"));
    }

    /// The port step against a real listener and a closed port on this machine.
    #[test]
    fn a_listening_port_answers_and_a_closed_one_is_refused() {
        // A freed port can be handed straight to a test running alongside (seen on macOS),
        // which then answers on it. That says nothing about knock: try another port.
        for _ in 0..10 {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let open = l.local_addr().unwrap();
            assert!(knock(open).is_ok());
            drop(l);
            if let Err(e) = knock(open) {
                assert!(tcp_failure(&e).contains("abgelehnt") || tcp_failure(&e).contains("keine Antwort"), "{e}");
                return;
            }
        }
        panic!("every freed port was taken again at once");
    }

    /// Regression test against this machine: one kind
    /// of connection answers only at the first address, another only at the second.
    /// What the check reports as "Weg der App" is where a connection of that kind goes.
    #[test]
    fn the_report_names_the_way_of_each_kind_of_connection() {
        // A test running alongside may be handed one of the two ports on the other
        // address, which then answers there as well: try other ports.
        for _ in 0..10 {
            if one_way_each() {
                return;
            }
        }
        panic!("the ports were taken again every time");
    }

    /// False: somebody else listens on one of the ports.
    fn one_way_each() -> bool {
        // The two addresses: this machine under IPv4 and under IPv6.
        let Ok(four) = std::net::TcpListener::bind("127.0.0.1:0") else { return true };
        let Ok(six) = std::net::TcpListener::bind("[::1]:0") else { return true };
        let (vnc, rdp) = (four.local_addr().unwrap().port(), six.local_addr().unwrap().port());
        if std::net::TcpListener::bind(("::1", vnc)).is_err() || std::net::TcpListener::bind(("127.0.0.1", rdp)).is_err() {
            // (Bound just now and dropped again: nobody else listens there.)
            return false;
        }
        let h = Host { ssh: false, rdp: true, rdp_port: rdp, vnc: true, vnc_port: vnc, address: "127.0.0.1".into(), address2: "::1".into(), ..Default::default() };
        let lines = Mutex::new(Vec::new());
        run(&h, &|m, w, d| lines.lock().unwrap().push(Line { mark: m, what: w, detail: d }));
        let lines = lines.into_inner().unwrap();
        if lines.iter().any(|l| l.what == "Weg der App") {
            return false;
        }
        let way = |kind: &str| lines.iter().find(|l| l.what == format!("Weg der App · {kind}")).map(|l| (l.mark, l.detail.clone()));
        assert_eq!(way("Remote Desktop"), Some((Mark::Info, "Zweite Adresse: ::1".into())), "{lines:#?}");
        assert_eq!(way("VNC"), Some((Mark::Info, "Erste Adresse: 127.0.0.1".into())), "{lines:#?}");
        assert!(!lines.iter().any(|l| l.what == "Weg der App"), "no single way when the kinds differ");
        // The connection itself decides the same.
        assert_eq!(crate::reach::route(&h, Protocol::Rdp), ("::1".to_string(), true));
        assert_eq!(crate::reach::route(&h, Protocol::Vnc), ("127.0.0.1".to_string(), false));
        // And what was just found out is kept for the same addresses, port and kind only.
        assert_eq!(crate::reach::route_remembered(&h, Protocol::Rdp), ("::1".to_string(), true));
        drop(six);
        assert_eq!(crate::reach::route_remembered(&h, Protocol::Rdp), ("::1".to_string(), true), "remembered for a minute");
        // (A program another test starts right now holds the port open until it runs.)
        if crate::reach::route(&h, Protocol::Rdp).1 {
            return false;
        }
        assert_eq!(crate::reach::route(&h, Protocol::Rdp), ("127.0.0.1".to_string(), false), "asked anew: nothing answers, the first address");
        // Each silent port is only the way the other kind doesn't take: worth a look, no failure.
        let v = verdict(&lines);
        assert_eq!(v.mark, Mark::Warn, "{v:?}");
        true
    }

    #[test]
    fn the_way_is_one_line_or_one_per_kind() {
        let p = |h: &Host| probes(h);
        let h = Host { ssh: true, rdp: true, smb: true, ..Default::default() };
        let first = Some(("Erste Adresse", "pve".to_string()));
        let second = Some(("Zweite Adresse", "pve.tailnet.example.net".to_string()));
        let l = |mark, what: &str, detail: &str| Line { mark, what: what.into(), detail: detail.into() };
        // Everything takes the same way: one line, as before.
        assert_eq!(way_lines(&p(&h), &[first.clone(), first.clone(), first.clone()]), vec![l(Mark::Info, "Weg der App", "Erste Adresse: pve")]);
        // Nothing answers anywhere: one line.
        assert_eq!(way_lines(&p(&h), &[None, None, None]).len(), 1);
        assert_eq!(way_lines(&p(&h), &[None, None, None])[0].mark, Mark::Fail);
        // SSH at the first address, Remote Desktop at the second, the share nowhere.
        let lines = way_lines(&p(&h), &[first.clone(), second.clone(), None]);
        assert_eq!(
            lines,
            vec![
                l(Mark::Info, "Weg der App · SSH", "Erste Adresse: pve"),
                l(Mark::Info, "Weg der App · Remote Desktop", "Zweite Adresse: pve.tailnet.example.net"),
                l(Mark::Fail, "Weg der App · Dateifreigabe (SMB)", "Keine Adresse antwortet – eine Verbindung käme nicht zustande"),
            ]
        );
        // No connection with a port of its own: nothing to say.
        assert!(way_lines(&[], &[]).is_empty());

        // The summing-up: a silent port counts only on the way its own kind takes.
        let report = |extra: &[Line]| {
            let mut v = vec![
                l(Mark::Ok, "Erste Adresse · SSH", "198.51.100.90:22 antwortet (2 ms)"),
                l(Mark::Ok, "Erste Adresse · SSH-Anmeldung", "Hostschlüssel bekannt, Anmeldung mit Schlüssel klappt"),
                l(Mark::Fail, "Erste Adresse · Remote Desktop", "198.51.100.90:3389 keine Antwort"),
                l(Mark::Fail, "Zweite Adresse · SSH", "100.64.0.40:22 keine Antwort"),
                l(Mark::Ok, "Zweite Adresse · Remote Desktop", "100.64.0.40:3389 antwortet (30 ms)"),
            ];
            v.extend_from_slice(extra);
            v
        };
        let split = [l(Mark::Info, "Weg der App · SSH", "Erste Adresse: 198.51.100.90"), l(Mark::Info, "Weg der App · Remote Desktop", "Zweite Adresse: 100.64.0.40")];
        let v = verdict(&report(&split));
        assert_eq!(v.mark, Mark::Warn, "{v:?}");
        assert!(v.text.contains("Ausweichweg"), "{}", v.text);
        // Until 2.2.10 the report said "Erste Adresse" for everything – and Remote
        // Desktop, which the app would then have sent there, counted as broken.
        assert_eq!(verdict(&report(&[l(Mark::Info, "Weg der App", "Erste Adresse: 198.51.100.90")])).mark, Mark::Fail);
        // The sign-in fails on the way SSH takes: that is a failure, whatever Remote Desktop does.
        let mut broken = report(&split);
        broken[1] = l(Mark::Fail, "Erste Adresse · SSH-Anmeldung", "Anmeldung abgelehnt");
        let v = verdict(&broken);
        assert_eq!(v.mark, Mark::Fail);
        assert!(v.text.starts_with("Erste Adresse · SSH-Anmeldung"), "{}", v.text);
        // A kind no address answers for: a failure, named by its port's line.
        let dead = [
            l(Mark::Ok, "Erste Adresse · SSH", "…"),
            l(Mark::Fail, "Erste Adresse · VNC", "198.51.100.90:5900 abgelehnt"),
            l(Mark::Fail, "Zweite Adresse · SSH", "100.64.0.40:22 keine Antwort"),
            l(Mark::Fail, "Zweite Adresse · VNC", "100.64.0.40:5900 abgelehnt"),
            l(Mark::Info, "Weg der App · SSH", "Erste Adresse: 198.51.100.90"),
            l(Mark::Fail, "Weg der App · VNC", "Keine Adresse antwortet – eine Verbindung käme nicht zustande"),
        ];
        let v = verdict(&dead);
        assert_eq!(v.mark, Mark::Fail);
        assert!(v.text.starts_with("Erste Adresse · VNC") && v.text.ends_with("(und 1 weitere)"), "{}", v.text);
        // The first address' name doesn't resolve and every kind takes the second: a hint.
        let named = [
            l(Mark::Fail, "Erste Adresse · Name", "pve.fritz.box lässt sich nicht auflösen (DNS)"),
            l(Mark::Ok, "Zweite Adresse · SSH", "…"),
            l(Mark::Fail, "Zweite Adresse · Remote Desktop", "100.64.0.10:3389 abgelehnt"),
            l(Mark::Info, "Weg der App · SSH", "Zweite Adresse: pve.tailnet.example.net"),
            l(Mark::Fail, "Weg der App · Remote Desktop", "Keine Adresse antwortet – eine Verbindung käme nicht zustande"),
        ];
        let v = verdict(&named);
        assert_eq!(v.mark, Mark::Fail);
        assert!(v.text.starts_with("Zweite Adresse · Remote Desktop"), "{}", v.text);
    }

    /// The whole run against this machine: an address that answers on a port we listen on.
    #[test]
    fn a_run_reports_the_way_taken() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        // "Remote Desktop" on our listener's port; the first address is a name nobody knows.
        let h = Host { ssh: false, rdp: true, rdp_port: port, address: "gibt-es-nicht.invalid".into(), address2: "127.0.0.1".into(), ..Default::default() };
        let lines = Mutex::new(Vec::new());
        run(&h, &|m, w, d| lines.lock().unwrap().push(Line { mark: m, what: w, detail: d }));
        let lines = lines.into_inner().unwrap();
        assert!(lines.iter().any(|l| l.mark == Mark::Fail && l.what == "Erste Adresse · Name"), "{lines:#?}");
        assert!(lines.iter().any(|l| l.mark == Mark::Ok && l.what == "Zweite Adresse · Remote Desktop"), "{lines:#?}");
        assert_eq!(lines.last().unwrap(), &Line { mark: Mark::Info, what: "Weg der App".into(), detail: "Zweite Adresse: 127.0.0.1".into() });
    }
}
