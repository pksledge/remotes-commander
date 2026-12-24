//! "Wecken und verbinden": one click wakes a sleeping machine, waits until it answers and
//! opens the connection. When the last tab to a machine woken this way is closed, the app
//! asks whether it should sleep again and runs the host's own command for that over SSH.
//!
//! The command is the host's (`Host::sleep_command`), because there is no one way: Linux
//! has `systemctl suspend`, a Mac `pmset sleepnow`, and Windows ignores the request from
//! an SSH session without a word – there it takes a scheduled task.

use eframe::egui;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::app::{App, Confirm};
use crate::model::{Host, Protocol};

/// How long a machine may take (estimated: a cold start of a slow PC, not only standby).
const PATIENCE: Duration = Duration::from_secs(180);
/// How often the packet goes out again while waiting – one may get lost.
const AGAIN: Duration = Duration::from_secs(15);
const KNOCK: Duration = Duration::from_millis(1200);
/// How long a machine may take to fall asleep before the app says it didn't.
const FALLS_ASLEEP: Duration = Duration::from_secs(45);

/// What is opened once the machine answers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Then {
    Open(Protocol, bool),
    Web(usize, bool),
    Files(Protocol),
}

impl Then {
    fn protocol(self) -> Protocol {
        match self {
            Then::Open(p, _) | Then::Files(p) => p,
            Then::Web(..) => Protocol::Web,
        }
    }
}

enum News {
    /// Answered. `woken`: it had not before the packet went out.
    Up { woken: bool },
    Failed(String),
    GaveUp,
}

pub struct Waking {
    pub host_id: u64,
    pub then: Then,
    since: Instant,
    rx: Receiver<News>,
    stop: Arc<AtomicBool>,
    /// Pictures only: seconds that seem to have passed.
    shown: Option<u64>,
}

impl Drop for Waking {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A machine this app woke, and whether a tab to it has been open since.
pub struct Woken {
    pub host_id: u64,
    pub seen: bool,
}

/// The places whose answer says that the machine is there for `then`: the connection's
/// own port, a web page's address, or – for RustDesk and TeamViewer, which go through
/// their relays – any port a computer usually has.
pub fn places(h: &Host, then: Then) -> Vec<(String, u16)> {
    let mut hosts = vec![crate::reach::real_address(&h.address)];
    if !h.address2.trim().is_empty() {
        hosts.push(crate::reach::real_address(&h.address2));
    }
    hosts.retain(|a| !a.trim().is_empty());
    let on = |ports: &[u16]| hosts.iter().flat_map(|a| ports.iter().map(move |p| (a.clone(), *p))).collect::<Vec<_>>();
    if let Then::Web(n, _) = then {
        return h.web.get(n).and_then(|w| crate::check::web_target(&w.origin())).into_iter().collect();
    }
    match h.port_for(then.protocol()).or_else(|| h.reach_port()) {
        // An alias from .ssh/config may carry SSH's port.
        Some(22) if then.protocol() == Protocol::Ssh => {
            let p = crate::reach::alias(h.address.trim()).map_or(22, |a| a.1);
            on(&[p])
        }
        Some(p) => on(&[p]),
        None => on(&[445, 3389, 22, 5900, 135]),
    }
}

/// Does one of these places answer? For the unspecific ones a refusal counts too: it
/// comes from a machine that is up.
fn answers(places: &[(String, u16)], refusal_counts: bool) -> bool {
    let tries: Vec<_> = places
        .iter()
        .cloned()
        .map(|(host, port)| {
            std::thread::spawn(move || {
                let Some(a) = (host.as_str(), port).to_socket_addrs().ok().and_then(|mut a| a.next()) else { return false };
                match TcpStream::connect_timeout(&SocketAddr::new(a.ip(), port), KNOCK) {
                    Ok(_) => true,
                    Err(e) => refusal_counts && e.kind() == std::io::ErrorKind::ConnectionRefused,
                }
            })
        })
        .collect();
    // All are waited for: none may be left knocking.
    tries.into_iter().fold(false, |up, t| t.join().unwrap_or(false) || up)
}

/// Is there a port of its own to wait for?
fn exact(h: &Host, then: Then) -> bool {
    matches!(then, Then::Web(..)) || h.port_for(then.protocol()).is_some()
}

/// The waiting itself, away from the window: `up` knocks, `send` wakes.
fn wait_for(up: impl Fn() -> bool, send: impl Fn() -> Result<(), String>, stop: &AtomicBool, patience: Duration, again: Duration, pause: Duration) -> Option<News> {
    if up() {
        return Some(News::Up { woken: false });
    }
    let begin = Instant::now();
    let mut sent: Option<Instant> = None;
    while !stop.load(Ordering::Relaxed) {
        if sent.is_none_or(|t| t.elapsed() >= again) {
            // The first one has to go out; later ones only help.
            match send() {
                Err(e) if sent.is_none() => return Some(News::Failed(e)),
                _ => sent = Some(Instant::now()),
            }
        }
        std::thread::sleep(pause);
        if up() {
            return Some(News::Up { woken: true });
        }
        if begin.elapsed() >= patience {
            return Some(News::GaveUp);
        }
    }
    None
}

impl App {
    /// Whether opening a connection should wake the machine first: it has a MAC address,
    /// and the list's check just found it silent.
    pub(crate) fn should_wake(&self, host_id: u64) -> bool {
        self.reach.status(host_id) == Some(false) && self.vault.host(host_id).is_some_and(|h| crate::wol::parse_mac(&h.mac).is_some())
    }

    /// "Wecken und verbinden".
    pub(crate) fn wake_and(&mut self, ctx: &egui::Context, host_id: u64, then: Then) {
        let Some(host) = self.vault.host(host_id).cloned() else { return };
        if self.not_in_preview(ctx) {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.vault.log(host.display_name(), host.mac.trim(), t!("Wecken und verbinden", "Wake and connect"));
        self.dirty = true;
        self.waking = Some(Waking { host_id, then, since: Instant::now(), rx, stop: stop.clone(), shown: None });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let (places, exact) = (places(&host, then), exact(&host, then));
            let news = wait_for(
                || answers(&places, !exact),
                || crate::wol::wake(&host.mac, &host.address).map(|_| ()),
                &stop,
                PATIENCE,
                AGAIN,
                Duration::from_millis(800),
            );
            if let Some(n) = news {
                let _ = tx.send(n);
            }
            ctx.request_repaint();
        });
    }

    fn open_then(&mut self, ctx: &egui::Context, host_id: u64, then: Then) {
        match then {
            Then::Open(p, alt) => self.open_protocol(ctx, host_id, p, alt),
            Then::Web(n, alt) => self.connect_web(ctx, host_id, n, alt),
            Then::Files(p) => self.open_host_files(ctx, host_id, p),
        }
    }

    /// Every frame: news about a machine being woken, and whether the last tab to one
    /// that was has been closed.
    pub(crate) fn awake_tick(&mut self, ctx: &egui::Context) {
        if let Some(w) = &self.waking {
            let (id, then) = (w.host_id, w.then);
            match w.rx.try_recv() {
                Ok(News::Up { woken }) => {
                    self.waking = None;
                    self.reach.note(id, true);
                    if woken && !self.woken.iter().any(|w| w.host_id == id) {
                        self.woken.push(Woken { host_id: id, seen: false });
                    }
                    self.open_then(ctx, id, then);
                }
                Ok(News::Failed(e)) => {
                    self.waking = None;
                    self.toast(ctx, e);
                }
                Ok(News::GaveUp) => {
                    self.waking = None;
                    let name = self.vault.host(id).map(|h| h.display_name().to_string()).unwrap_or_default();
                    self.toast = Some((
                        tf!(
                            "{name} antwortet nach drei Minuten noch nicht. Ist das Wecken über das Netz im BIOS und an der Netzwerkkarte eingeschaltet, und steht der Rechner im selben Netz?",
                            "{name} still does not respond after three minutes. Is waking over the network switched on in the BIOS and on the network card, and is the computer on the same network?"
                        ),
                        ctx.input(|i| i.time) + 15.0,
                    ));
                }
                Err(TryRecvError::Disconnected) if w.shown.is_none() => self.waking = None,
                Err(_) => ctx.request_repaint_after(Duration::from_millis(400)),
            }
        }
        // The question comes when the tabs are gone, not when a session broke off: it may
        // be opened again. (Reconnecting closes and opens within one frame.)
        let open: Vec<u64> = self.sessions.iter().filter_map(|s| s.host_id).collect();
        let (mut ask, free) = (None, self.confirm.is_none());
        self.woken.retain_mut(|w| {
            let here = open.contains(&w.host_id);
            w.seen |= here;
            if w.seen && !here && ask.is_none() && free {
                ask = Some(w.host_id);
                return false;
            }
            true
        });
        if let Some(id) = ask {
            if self.vault.host(id).is_some_and(can_sleep) {
                self.confirm = Some(Confirm::Sleep(id, true));
            }
        }
        if let Some((_, rx)) = &self.sleeping {
            match rx.try_recv() {
                Ok((text, asleep)) => {
                    let id = self.sleeping.take().map(|s| s.0).unwrap_or_default();
                    if asleep {
                        self.reach.note(id, false);
                    }
                    self.toast = Some((text, ctx.input(|i| i.time) + if asleep { 5.0 } else { 15.0 }));
                }
                Err(TryRecvError::Disconnected) => self.sleeping = None,
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(500)),
            }
        }
    }

    /// Runs the host's sleep command and looks whether the machine really went quiet.
    pub(crate) fn put_to_sleep(&mut self, ctx: &egui::Context, host_id: u64) {
        self.with_passwords(ctx, &[(host_id, crate::model::Protocol::Ssh)], move |app, ctx| app.put_to_sleep_now(ctx, host_id));
    }

    fn put_to_sleep_now(&mut self, ctx: &egui::Context, host_id: u64) {
        let Some(host) = self.host_to_open(host_id) else { return };
        if self.not_in_preview(ctx) || !can_sleep(&host) {
            return;
        }
        let name = host.display_name().to_string();
        self.vault.log(&name, &host.target(), t!("Schlafen legen", "Put to sleep"));
        self.dirty = true;
        self.woken.retain(|w| w.host_id != host_id);
        self.toast(ctx, tf!("{name} wird schlafen gelegt …", "Putting {name} to sleep …"));
        let (tx, rx) = std::sync::mpsc::channel();
        self.sleeping = Some((host_id, rx));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let o = crate::sshrun::run(&host, host.sleep_command.trim(), Duration::from_secs(20), &Arc::new(AtomicBool::new(false)));
            // A machine that falls asleep takes the SSH connection with it: broken off or
            // left hanging, that is no failure. A refused sign-in or command is.
            let broke_off = o.code.is_none() || (o.not_reached() && !o.err.to_lowercase().contains("denied") && !o.err.to_lowercase().contains("verification"));
            let said = if o.ok() || broke_off { None } else { crate::sshrun::trouble(&host, &o) };
            let answer = match said {
                Some(why) => (tf!("{name} schläft nicht: {why}", "{name} is not asleep: {why}"), false),
                None => {
                    let there = places(&host, Then::Open(Protocol::Ssh, false));
                    let end = Instant::now() + FALLS_ASLEEP;
                    // Silent twice in a row: once may be a lost packet.
                    let mut quiet = 0;
                    while quiet < 2 && Instant::now() < end {
                        std::thread::sleep(Duration::from_secs(1));
                        quiet = if answers(&there, true) { 0 } else { quiet + 1 };
                    }
                    if quiet >= 2 {
                        (tf!("{name} schläft", "{name} is asleep"), true)
                    } else {
                        (
                            tf!("{name} hat den Befehl angenommen, antwortet aber weiter. Hält ihn etwas wach, etwa eine laufende Sicherung?", "{name} accepted the command but still responds. Is something keeping it awake, such as a running backup?"),
                            false,
                        )
                    }
                }
            };
            let _ = tx.send(answer);
            ctx.request_repaint();
        });
    }

    /// The card at the lower right while a machine is being woken.
    pub(crate) fn waking_ui(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.waking else { return };
        let (id, then, since) = (w.host_id, w.then, w.shown.unwrap_or(w.since.elapsed().as_secs()));
        let Some(h) = self.vault.host(id) else {
            self.waking = None;
            return;
        };
        let name = h.display_name().to_string();
        let what = match then {
            Then::Web(n, _) => h.web.get(n).map(|w| w.display_name()).unwrap_or_else(|| "Web".into()),
            Then::Files(_) => t!("Dateien", "Files").to_string(),
            Then::Open(p, _) => p.name().to_string(),
        };
        ctx.request_repaint_after(Duration::from_millis(500));
        let (mut cancel, mut now) = (false, false);
        egui::Area::new(egui::Id::unique("waking")).anchor(egui::Align2::RIGHT_BOTTOM, egui::Vec2::new(-20.0, -20.0)).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::new()
                .fill(crate::theme::SURFACE_HI())
                .stroke(egui::Stroke::new(1.0, crate::theme::BORDER()))
                .corner_radius(12)
                .inner_margin(egui::Margin::same(18))
                .show(ui, |ui| {
                    ui.set_width(330.0);
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(20.0).color(crate::theme::ACCENT()));
                        ui.label(egui::RichText::new(tf!("{name} wird geweckt", "Waking {name}")).font(crate::theme::heavy(17.0)));
                    });
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(tf!("Sobald der Rechner antwortet, öffnet sich {what}.", "{what} opens as soon as the computer responds.")).color(crate::theme::TEXT_DIM()));
                    ui.label(egui::RichText::new(tf!("Seit {since} Sekunden", "{since} seconds so far")).color(crate::theme::TEXT_DIM()));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        now = ui.button(t!("Jetzt verbinden", "Connect now")).on_hover_text(t!("Nicht weiter warten, sondern die Verbindung gleich versuchen", "Stop waiting and try the connection right away")).clicked();
                        cancel = ui.button(t!("Abbrechen", "Cancel")).clicked();
                    });
                });
        });
        if now {
            self.waking = None;
            // The packet went out: if the connection stands, the question at its end is due.
            if !self.woken.iter().any(|w| w.host_id == id) {
                self.woken.push(Woken { host_id: id, seen: false });
            }
            self.open_then(ctx, id, then);
        } else if cancel {
            self.waking = None;
        }
    }

    /// For the pictures: the card as it looks after some seconds.
    pub(crate) fn show_waking(&mut self, host_id: u64, then: Then) {
        let (_, rx) = std::sync::mpsc::channel();
        self.waking = Some(Waking { host_id, then, since: Instant::now(), rx, stop: Default::default(), shown: Some(12) });
    }
}

/// The host says how it is put to sleep, and there is SSH to say it.
pub fn can_sleep(h: &Host) -> bool {
    h.ssh && !h.sleep_command.trim().is_empty()
}

/// What "Wecken und verbinden" opens: the screen of a Windows machine, otherwise the
/// host's first kind of connection.
pub fn first(h: &Host) -> Option<Then> {
    let all = h.protocols();
    let p = if h.kind == "windows" && h.rdp { Protocol::Rdp } else { *all.first()? };
    Some(if p == Protocol::Web { Then::Web(0, false) } else { Then::Open(p, false) })
}

/// An example for the editor's field, by the kind of machine.
pub fn example(kind: &str) -> &'static str {
    match kind {
        "windows" => t!(r#"schtasks /run /tn "Schlafen""#, r#"schtasks /run /tn "Sleep""#),
        "mac" => "pmset sleepnow",
        _ => "sudo systemctl suspend",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const SHORT: Duration = Duration::from_millis(5);

    #[test]
    fn a_machine_that_answers_is_not_woken() {
        let sent = Cell::new(0);
        let n = wait_for(|| true, || { sent.set(sent.get() + 1); Ok(()) }, &AtomicBool::new(false), PATIENCE, AGAIN, SHORT);
        assert!(matches!(n, Some(News::Up { woken: false })));
        assert_eq!(sent.get(), 0);
    }

    #[test]
    fn a_sleeping_one_is_woken_waited_for_and_the_packet_repeated() {
        let (knocks, sent) = (Cell::new(0), Cell::new(0));
        let up = || { knocks.set(knocks.get() + 1); knocks.get() > 6 };
        let n = wait_for(up, || { sent.set(sent.get() + 1); Ok(()) }, &AtomicBool::new(false), PATIENCE, Duration::ZERO, SHORT);
        assert!(matches!(n, Some(News::Up { woken: true })));
        assert!(sent.get() > 1);
    }

    #[test]
    fn waiting_ends() {
        let stop = AtomicBool::new(false);
        assert!(matches!(wait_for(|| false, || Ok(()), &stop, Duration::from_millis(20), AGAIN, SHORT), Some(News::GaveUp)));
        assert!(matches!(wait_for(|| false, || Err("kein Netz".into()), &stop, PATIENCE, AGAIN, SHORT), Some(News::Failed(_))));
        stop.store(true, Ordering::Relaxed);
        assert!(wait_for(|| false, || Ok(()), &stop, PATIENCE, AGAIN, SHORT).is_none());
    }

    #[test]
    fn what_is_waited_for_is_what_gets_opened() {
        let mut h = Host { address: "192.0.2.40".into(), rdp: true, rdp_port: 3390, rustdesk: true, ssh: false, ..Default::default() };
        let at = |p: &[u16]| p.iter().map(|p| ("192.0.2.40".to_string(), *p)).collect::<Vec<_>>();
        assert_eq!(places(&h, Then::Open(Protocol::Rdp, false)), at(&[3390]));
        // RustDesk has no port of its own: the host's usual one, and any answer will do.
        assert_eq!(places(&h, Then::Open(Protocol::RustDesk, false)), at(&[3390]));
        assert!(!exact(&h, Then::Open(Protocol::RustDesk, false)));
        h.rdp = false;
        assert_eq!(places(&h, Then::Open(Protocol::RustDesk, false)).len(), 5);
        h.address2 = "100.64.0.40".into();
        assert_eq!(places(&h, Then::Open(Protocol::Vnc, false)), [("192.0.2.40".to_string(), 5900), ("100.64.0.40".to_string(), 5900)]);
        h.web = vec![crate::model::WebLogin { url: "https://192.0.2.99:8006".into(), ..Default::default() }];
        assert_eq!(places(&h, Then::Web(0, false)), [("192.0.2.99".to_string(), 8006)]);
    }

    #[test]
    fn a_windows_machine_is_woken_for_its_screen() {
        let mut h = Host { ssh: true, rdp: true, ..Default::default() };
        assert_eq!(first(&h), Some(Then::Open(Protocol::Ssh, false)));
        h.kind = "windows".into();
        assert_eq!(first(&h), Some(Then::Open(Protocol::Rdp, false)));
        assert_eq!(first(&Host { ssh: false, ..Default::default() }), None);
    }

    #[test]
    fn sleep_is_only_offered_with_a_command_and_ssh() {
        let mut h = Host { sleep_command: " ".into(), ..Default::default() };
        assert!(!can_sleep(&h));
        h.sleep_command = example("mac").into();
        assert!(can_sleep(&h));
        h.ssh = false;
        assert!(!can_sleep(&h));
    }

    /// The whole way with a real machine: put to sleep, wake, connect, and the question once
    /// the tab is closed. It really goes to sleep, so only on request:
    /// `RC_WAKE_PROBE="address|mac|sleep command" cargo test real_machine -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn a_real_machine_sleeps_wakes_and_connects() {
        let said = std::env::var("RC_WAKE_PROBE").expect("RC_WAKE_PROBE=address|mac|command");
        let part: Vec<&str> = said.split('|').collect();
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, true);
        let id = app.vault.hosts[0].id;
        {
            let h = app.vault.hosts.iter_mut().find(|h| h.id == id).unwrap();
            *h = Host { id, label: "Probe".into(), address: part[0].into(), port: 22, mac: part[1].into(), sleep_command: part[2].into(), ssh: true, ..Default::default() };
        }
        app.demo = false;
        app.put_to_sleep(&ctx, id);
        let since = Instant::now();
        while app.sleeping.is_some() && since.elapsed() < Duration::from_secs(90) {
            app.awake_tick(&ctx);
            std::thread::sleep(Duration::from_millis(100));
        }
        let asleep = app.reach.status(id) == Some(false);
        println!("asleep: {asleep} after {} s – {:?}", since.elapsed().as_secs(), app.toast.as_ref().map(|t| &t.0));
        // Give it time to be really down. Woken in any case: it must not stay asleep.
        std::thread::sleep(Duration::from_secs(20));
        app.wake_and(&ctx, id, Then::Open(Protocol::Ssh, false));
        let since = Instant::now();
        while app.waking.is_some() && since.elapsed() < PATIENCE + Duration::from_secs(10) {
            app.awake_tick(&ctx);
            std::thread::sleep(Duration::from_millis(100));
        }
        println!("answered after {} s, tabs: {}, woken: {}", since.elapsed().as_secs(), app.sessions.len(), app.woken.len());
        assert!(asleep && app.woken.iter().any(|w| w.host_id == id));
        let tab = app.sessions.iter().position(|s| s.host_id == Some(id)).expect("no tab to the machine");
        app.awake_tick(&ctx);
        app.close_session(tab);
        app.awake_tick(&ctx);
        assert!(matches!(app.confirm, Some(Confirm::Sleep(n, true)) if n == id));
    }
}
