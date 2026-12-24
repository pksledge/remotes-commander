//! One command on several hosts, the answers in one list: a snippet runs on every ticked
//! host in the background (`sshrun`), and instead of a tab each there is one row each –
//! how it went, the last line of the answer, and the whole answer behind a click.
//!
//! For commands that finish by themselves. What asks something or keeps drawing (top, a
//! sudo password) needs a terminal: for that the tabs remain (`App::run_on_hosts`).

use std::collections::{BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, FontId, Pos2, RichText, Sense, Vec2};

use crate::app::{App, RunTarget};
use crate::kit;
use crate::model::Host;
use crate::sshrun::{trouble, Outcome};
use crate::theme;

const AT_ONCE: usize = 8;
/// Installing updates takes its time; what takes longer belongs in a terminal.
const LIMIT: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Debug)]
pub enum State {
    Waiting,
    Running(Instant),
    /// What came of it, and how many seconds it took.
    Done { out: String, cut: bool, trouble: Option<String>, secs: u64 },
}

pub struct Part {
    pub host_id: u64,
    pub name: String,
    state: Arc<Mutex<State>>,
}

impl Part {
    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }
}

pub struct Gather {
    pub command: String,
    pub parts: Vec<Part>,
    stop: Arc<AtomicBool>,
    pub troubled_only: bool,
    pub open: BTreeSet<u64>,
}

impl Gather {
    /// Runs `ask` for every host, a few at a time; `wake` after each change.
    pub fn start(hosts: Vec<Host>, command: &str, ask: Arc<dyn Fn(&Host, &str, &Arc<AtomicBool>) -> Outcome + Send + Sync>, wake: Arc<dyn Fn() + Send + Sync>) -> Gather {
        let stop = Arc::new(AtomicBool::new(false));
        let parts: Vec<Part> = hosts.iter().map(|h| Part { host_id: h.id, name: h.display_name().to_string(), state: Arc::new(Mutex::new(State::Waiting)) }).collect();
        let queue: Arc<Mutex<VecDeque<(Host, Arc<Mutex<State>>)>>> = Arc::new(Mutex::new(hosts.into_iter().zip(parts.iter().map(|p| p.state.clone())).collect()));
        for _ in 0..AT_ONCE.min(parts.len()) {
            let (queue, stop, ask, wake, command) = (queue.clone(), stop.clone(), ask.clone(), wake.clone(), command.to_string());
            std::thread::spawn(move || loop {
                let next = queue.lock().unwrap().pop_front();
                let Some((host, state)) = next else { break };
                let since = Instant::now();
                let done = if stop.load(Ordering::Relaxed) {
                    State::Done { out: String::new(), cut: false, trouble: Some(t!("nicht mehr gestartet", "not started any more").into()), secs: 0 }
                } else {
                    *state.lock().unwrap() = State::Running(since);
                    wake();
                    let o = ask(&host, &command, &stop);
                    // Stopped by hand is not "did not finish in time".
                    let why = if o.code.is_none() && stop.load(Ordering::Relaxed) { Some(t!("abgebrochen", "stopped").to_string()) } else { trouble(&host, &o) };
                    State::Done { out: both(&o), cut: o.cut, trouble: why, secs: since.elapsed().as_secs() }
                };
                *state.lock().unwrap() = done;
                wake();
            });
        }
        Gather { command: command.to_string(), parts, stop, troubled_only: false, open: BTreeSet::new() }
    }

    pub fn done(&self) -> bool {
        self.parts.iter().all(|p| matches!(p.state(), State::Done { .. }))
    }

    /// (finished well, finished with trouble, not finished)
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut c = (0, 0, 0);
        for p in &self.parts {
            match p.state() {
                State::Done { trouble: None, .. } => c.0 += 1,
                State::Done { .. } => c.1 += 1,
                _ => c.2 += 1,
            }
        }
        c
    }

    /// Everything as text, for the clipboard.
    pub fn text(&self) -> String {
        let mut s = format!("$ {}\n", self.command.trim());
        for p in &self.parts {
            s.push_str(&format!("\n── {} ──\n", p.name));
            if let State::Done { out, trouble, .. } = p.state() {
                if !out.trim().is_empty() {
                    s.push_str(out.trim_end());
                    s.push('\n');
                }
                if let Some(t) = trouble {
                    s.push_str(&format!("({t})\n"));
                }
            }
        }
        s
    }
}

impl Drop for Gather {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Answer and messages of the command. ssh's own words (it never got there) are not the
/// command's: they are told as trouble.
fn both(o: &Outcome) -> String {
    let mut s = o.out.trim_end().to_string();
    if !o.not_reached() && !o.err.trim().is_empty() {
        if !s.is_empty() {
            s.push('\n');
        }
        s.push_str(o.err.trim_end());
    }
    s
}

/// The command draws on a screen or never ends by itself: it is suggested to run in a
/// tab. (The iOS app has the same list, Gather.swift.)
pub fn wants_terminal(command: &str) -> bool {
    const SCREEN: [&str; 17] = ["top", "htop", "btop", "atop", "iotop", "nano", "vi", "vim", "nvim", "emacs", "less", "more", "man", "watch", "tmux", "screen", "mc"];
    command.split(['|', ';', '&', '\n']).any(|part| {
        let mut words = part.split_whitespace().skip_while(|w| *w == "sudo" || w.contains('='));
        let Some(first) = words.next() else { return false };
        let name = first.rsplit('/').next().unwrap_or(first);
        let follows = ["tail", "journalctl", "docker", "dmesg", "kubectl", "podman"].contains(&name) && words.any(|w| w == "-f" || w == "-F" || w == "--follow");
        SCREEN.contains(&name) || follows
    })
}

/// The line that stands for an answer: the last one with something in it.
fn last_line(out: &str) -> &str {
    out.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("")
}

impl App {
    /// Runs a command on the hosts and shows the answers in one list; asks for its
    /// {{placeholders}} first.
    pub(crate) fn gather_on(&mut self, ctx: &egui::Context, ids: Vec<u64>, command: &str) {
        if !self.ask_placeholders(command, RunTarget::Gather(ids.clone())) {
            self.gather_now(ctx, ids, command);
        }
    }

    pub(crate) fn gather_now(&mut self, ctx: &egui::Context, ids: Vec<u64>, command: &str) {
        if self.not_in_preview(ctx) {
            return;
        }
        let hosts: Vec<_> = ids.iter().map(|id| (*id, crate::model::Protocol::Ssh)).collect();
        let command = command.to_string();
        self.with_passwords(ctx, &hosts, move |app, ctx| app.gather_ready(ctx, ids, &command));
    }

    fn gather_ready(&mut self, ctx: &egui::Context, ids: Vec<u64>, command: &str) {
        let hosts: Vec<Host> = ids.iter().filter_map(|id| self.host_to_open(*id)).filter(|h| h.ssh).collect();
        if hosts.is_empty() {
            self.toast(ctx, t!("Für keinen der gewählten Hosts ist SSH eingerichtet", "SSH is not set up for any of the chosen hosts"));
            return;
        }
        for h in &hosts {
            self.vault.log(h.display_name(), &h.target(), t!("Befehl in der Ergebnisliste", "Command in the result list"));
        }
        self.dirty = true;
        let c = ctx.clone();
        self.gather = Some(Gather::start(hosts, command, Arc::new(|h, cmd, stop| crate::sshrun::run(h, cmd, LIMIT, stop)), Arc::new(move || c.request_repaint())));
        self.go(crate::widgets::Section::Snippets);
    }

    /// For the pictures: made-up answers, nothing touches the network.
    pub(crate) fn show_gather(&mut self) {
        let hosts: Vec<Host> = self.vault.hosts.iter().filter(|h| h.ssh && h.kind != "windows").take(6).cloned().collect();
        let first = hosts.first().map(|h| h.id);
        let bad = hosts.get(3).map(|h| h.id);
        let ids: Vec<u64> = hosts.iter().map(|h| h.id).collect();
        let ask = move |h: &Host, _: &str, _: &Arc<AtomicBool>| {
            if Some(h.id) == bad {
                return Outcome { code: Some(127), err: "sh: 1: uptime: not found".into(), ..Default::default() };
            }
            let n = ids.iter().position(|id| *id == h.id).unwrap_or(0);
            let used = 21 + n * 11;
            Outcome { code: Some(0), out: format!("Filesystem      Size  Used Avail Use% Mounted on\n/dev/sda1       100G   {used}G   {}G  {used}% /\nup {} weeks, {} days", 100 - used, n + 2, (n * 3) % 5 + 2), ..Default::default() }
        };
        let g = Gather::start(hosts, "df -h /; uptime -p", Arc::new(ask), Arc::new(|| {}));
        while !g.done() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut g = g;
        g.open.extend(first);
        self.gather = Some(g);
        self.section = crate::widgets::Section::Snippets;
    }

    /// The answers, in place of the snippet list.
    pub(crate) fn gather_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let Some(g) = &mut self.gather else { return };
        let (good, bad, rest) = g.counts();
        let done = rest == 0;
        ui.heading(t!("Ergebnisse", "Results"));
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(format!("$ {}", g.command.trim())).monospace().color(theme::TEXT_DIM())).truncate());
        ui.add_space(8.0);
        let total = g.parts.len();
        let (state, sentence) = if !done {
            (kit::State::Unknown, tf!("{} von {} Hosts fertig", "{} of {} hosts finished", good + bad, total))
        } else if bad > 0 {
            (kit::State::Broken, if bad == 1 { t!("Auf 1 Host gab es ein Problem", "There was a problem on 1 host").to_string() } else { tf!("Auf {bad} Hosts gab es ein Problem", "There was a problem on {bad} hosts") })
        } else {
            (kit::State::Good, if total == 1 { t!("Ausgeführt", "Done").to_string() } else { tf!("Auf allen {total} Hosts ausgeführt", "Done on all {total} hosts") })
        };
        let mut parts = vec![tf!("{good} ohne Fehler", "{good} without errors")];
        if bad > 0 {
            parts.push(tf!("{bad} mit Fehler", "{bad} with errors"));
        }
        if rest > 0 {
            parts.push(tf!("{rest} in Arbeit", "{rest} in progress"));
        }
        kit::situation(ui, state, &sentence, &parts.join(" · "), |ui| {
            kit::segment_ring(ui, &[(kit::State::Good, good), (kit::State::Broken, bad), (kit::State::Unknown, rest)], &good.to_string(), 64.0);
        });
        ui.add_space(8.0);
        let (mut again, mut close, mut terminal) = (false, false, None);
        ui.horizontal_wrapped(|ui| {
            if kit::choice(ui, g.troubled_only, t!("Nur mit Fehler", "Errors only")).clicked() {
                g.troubled_only = !g.troubled_only;
            }
            let all_open = g.open.len() == total;
            if ui.button(if all_open { t!("Alle zuklappen", "Collapse all") } else { t!("Alle aufklappen", "Expand all") }).clicked() {
                g.open = if all_open { BTreeSet::new() } else { g.parts.iter().map(|p| p.host_id).collect() };
            }
            if ui.button(t!("Alles kopieren", "Copy all")).clicked() {
                ctx.copy_text(g.text());
            }
            if done {
                again = ui.button(t!("Erneut ausführen", "Run again")).on_hover_text(t!("Führt denselben Befehl noch einmal auf denselben Hosts aus", "Runs the same command on the same hosts once more")).clicked();
            } else if ui
                .add_enabled(!g.stop.load(Ordering::Relaxed), egui::Button::new(t!("Abbrechen", "Cancel")))
                .on_hover_text(t!("Trennt die laufenden Verbindungen. Was auf einem Host schon läuft, kann dort zu Ende laufen.", "Closes the running connections. What is already running on a host may finish there."))
                .clicked()
            {
                g.stop.store(true, Ordering::Relaxed);
            }
            close = ui.button(t!("Zurück zu den Snippets", "Back to the snippets")).clicked();
            if !done {
                ui.spinner();
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let mut shown = 0;
            for p in &g.parts {
                let s = p.state();
                let fine = matches!(s, State::Done { trouble: None, .. });
                if g.troubled_only && fine {
                    continue;
                }
                shown += 1;
                let (mark, line, time) = match &s {
                    State::Waiting => (kit::State::Unknown, t!("wartet …", "waiting …").to_string(), String::new()),
                    State::Running(since) => (kit::State::Unknown, t!("läuft …", "running …").to_string(), format!("{} s", since.elapsed().as_secs())),
                    State::Done { trouble: Some(t), secs, .. } => (kit::State::Broken, t.clone(), format!("{secs} s")),
                    State::Done { out, secs, .. } => {
                        let l = last_line(out);
                        (kit::State::Good, if l.is_empty() { t!("ohne Ausgabe", "no output").to_string() } else { l.to_string() }, format!("{secs} s"))
                    }
                };
                let is_open = g.open.contains(&p.host_id);
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::click());
                if is_open || resp.hovered() {
                    ui.painter().rect_filled(r, 10.0, if is_open { theme::ACCENT_DARK() } else { theme::SURFACE() });
                }
                kit::state_shape(ui.painter(), Pos2::new(r.left() + 20.0, r.center().y), 20.0, mark);
                let name_w = (r.width() * 0.28).clamp(120.0, 260.0);
                let name = crate::widgets::fit(ui, &p.name, theme::heavy(16.0), name_w);
                let x = r.left() + 42.0 + name_w + 14.0;
                let line = crate::widgets::fit(ui, &line, FontId::monospace(13.5), r.right() - 64.0 - x);
                let paint = ui.painter();
                paint.text(Pos2::new(r.left() + 42.0, r.center().y), Align2::LEFT_CENTER, name, theme::heavy(16.0), theme::TEXT());
                paint.text(Pos2::new(x, r.center().y), Align2::LEFT_CENTER, line, FontId::monospace(13.5), if mark == kit::State::Broken { mark.text() } else { theme::TEXT_DIM() });
                paint.text(Pos2::new(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, time, FontId::proportional(13.0), theme::TEXT_DIM());
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(t!("Zeigt die ganze Ausgabe", "Shows the whole output")).clicked() && !g.open.remove(&p.host_id) {
                    g.open.insert(p.host_id);
                }
                if !is_open {
                    continue;
                }
                let State::Done { out, cut, trouble, .. } = &s else { continue };
                ui.horizontal_top(|ui| {
                    ui.add_space(42.0);
                    ui.vertical(|ui| {
                        egui::Frame::new().fill(theme::SURFACE()).corner_radius(8).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if let Some(t) = trouble {
                                ui.label(RichText::new(t).color(theme::DANGER_TEXT()));
                            }
                            if !out.trim().is_empty() {
                                egui::ScrollArea::both().id_salt(("ausgabe", p.host_id)).max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                                    ui.add(egui::Label::new(RichText::new(out.trim_end()).font(FontId::monospace(13.5))).extend().selectable(true));
                                });
                            } else if trouble.is_none() {
                                ui.label(RichText::new(t!("Der Befehl hat nichts ausgegeben.", "The command printed nothing.")).color(theme::TEXT_DIM()));
                            }
                            if *cut {
                                ui.label(RichText::new(t!("Die Ausgabe war länger; gezeigt wird der Anfang.", "The output was longer; its beginning is shown.")).small().color(theme::TEXT_DIM()));
                            }
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.button(t!("Kopieren", "Copy")).clicked() {
                                ctx.copy_text(out.clone());
                            }
                            if ui.button(t!("Terminal öffnen", "Open terminal")).on_hover_text(t!("Öffnet eine Sitzung auf diesem Host, ohne den Befehl zu wiederholen", "Opens a session on this host without repeating the command")).clicked() {
                                terminal = Some(p.host_id);
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
            if shown == 0 {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| ui.label(RichText::new(t!("Kein Host mit Fehler.", "No host with errors.")).color(theme::TEXT_DIM())));
            }
            ui.add_space(16.0);
        });
        if let Some(id) = terminal {
            self.open_protocol(&ctx, id, crate::model::Protocol::Ssh, false);
        } else if close {
            self.gather = None;
        } else if again {
            let (ids, command) = (g.parts.iter().map(|p| p.host_id).collect(), g.command.clone());
            self.gather_now(&ctx, ids, &command);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts(n: u64) -> Vec<Host> {
        (1..=n).map(|id| Host { id, label: format!("h{id}"), ssh: true, address: "192.0.2.1".into(), ..Default::default() }).collect()
    }

    fn wait(g: &Gather) {
        let t = Instant::now();
        while !g.done() && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    #[test]
    fn every_host_answers_in_its_own_row() {
        let ask = |h: &Host, c: &str, _: &Arc<AtomicBool>| match h.id {
            3 => Outcome { code: Some(2), err: "ls: /x: nope\n".into(), ..Default::default() },
            4 => Outcome { code: Some(255), err: "ssh: connect to host: Connection refused".into(), ..Default::default() },
            n => Outcome { code: Some(0), out: format!("{c} {n}\n"), ..Default::default() },
        };
        let g = Gather::start(hosts(12), "ls /x", Arc::new(ask), Arc::new(|| {}));
        wait(&g);
        assert_eq!(g.counts(), (10, 2, 0));
        let done = |i: usize| match g.parts[i].state() { State::Done { out, trouble, .. } => (out, trouble), s => panic!("{s:?}") };
        assert_eq!(done(0), ("ls /x 1".into(), None));
        assert_eq!(done(2), ("ls: /x: nope".into(), Some("mit Fehler 2 beendet: ls: /x: nope".into())));
        // Never got there: ssh's words are the trouble, not the answer.
        assert_eq!(done(3).0, "");
        assert!(done(3).1.unwrap().contains("abgelehnt"));
        assert!(g.text().starts_with("$ ls /x\n\n── h1 ──\nls /x 1\n"), "{}", g.text());
    }

    #[test]
    fn stopping_ends_the_running_and_starts_no_more() {
        let ask = |_: &Host, _: &str, stop: &Arc<AtomicBool>| {
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(2));
            }
            Outcome::default()
        };
        let g = Gather::start(hosts(20), "sleep 99", Arc::new(ask), Arc::new(|| {}));
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(g.counts(), (0, 0, 20));
        g.stop.store(true, Ordering::Relaxed);
        wait(&g);
        let said: Vec<String> = g.parts.iter().filter_map(|p| match p.state() { State::Done { trouble, .. } => trouble, _ => None }).collect();
        assert_eq!(said.iter().filter(|s| *s == "abgebrochen").count(), AT_ONCE);
        assert_eq!(said.iter().filter(|s| *s == "nicht mehr gestartet").count(), 20 - AT_ONCE);
    }

    #[test]
    fn what_needs_a_screen_is_known() {
        for c in ["htop || top", "journalctl -f", "docker logs --tail 100 -f web", "sudo nano /etc/hosts", "cd /srv && docker compose logs -f", "LANG=C top"] {
            assert!(wants_terminal(c), "{c}");
        }
        for c in ["df -h", "docker ps", "rm -f /tmp/x", "tail -n 20 /var/log/syslog", "systemctl stop nginx", "echo top"] {
            assert!(!wants_terminal(c), "{c}");
        }
    }

    #[test]
    fn the_last_line_stands_for_the_answer() {
        assert_eq!(last_line("eins\n  zwei \n\n"), "zwei");
        assert_eq!(last_line(""), "");
    }
}
