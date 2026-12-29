//! One command on several hosts, the answers in one list: a snippet runs on every ticked
//! host in the background (`sshrun`), and instead of a tab each there is one row each –
//! how it went, the last line of the answer, and the whole answer behind a click.
//!
//! On each host the command runs in a terminal nobody sees. „Terminal öffnen“ takes that
//! very session into a tab: with all it has written, while the command still runs (to
//! answer what it asks) or afterwards, when a login shell goes on in it. A Windows computer
//! has no `sh` to do that with; there the command runs without a terminal, and the tab is a
//! new session below the text. What fills the screen (top) is for the tabs
//! (`App::run_on_hosts`).

use std::collections::{BTreeSet, VecDeque};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, FontId, Pos2, RichText, Sense, Vec2};

use crate::app::{App, RunTarget};
use crate::kit;
use crate::model::Host;
use crate::sshrun::{failed, trouble, Launch, Outcome};
use crate::term::{self, Running, Screen};
use crate::theme;

const AT_ONCE: usize = 8;
/// Installing updates takes its time. Without a terminal it is then given up; in one it
/// goes on, but the next host begins.
const LIMIT: Duration = Duration::from_secs(15 * 60);
/// The terminals nobody sees; a tab writes the screen anew in its own size.
const SIZE: (u16, u16) = (40, 120);

#[derive(Clone, Debug)]
pub enum State {
    Waiting,
    Running(Instant),
    /// It waits for an answer to this line.
    Asking(Instant, String),
    /// What came of it, and how many seconds it took. `cut`: what is missing of a long answer.
    Done { out: String, cut: Option<&'static str>, trouble: Option<String>, secs: u64 },
}

pub struct Part {
    pub host_id: u64,
    pub name: String,
    state: Arc<Mutex<State>>,
    held: Arc<Mutex<Held>>,
}

/// The session on one host.
#[derive(Default)]
struct Held {
    /// Here until a tab takes it over.
    run: Option<Running>,
    screen: Option<Screen>,
    /// The command is through; a line end now starts the login shell.
    finished: bool,
    taken: bool,
}

impl Part {
    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }

    /// The screen of its session, also after a tab has taken it over.
    fn screen(&self) -> Option<Screen> {
        self.held.lock().unwrap().screen.clone()
    }

    /// Hands the session over, and whether its command is through. None when there is none
    /// (any more) to go on with.
    fn take(&self) -> Option<(Running, bool)> {
        let mut h = self.held.lock().unwrap();
        if h.run.as_mut()?.ended().is_some() {
            return None;
        }
        h.taken = true;
        Some((h.run.take()?, h.finished))
    }
}

type Ask = dyn Fn(&Host, &str, &Arc<AtomicBool>) -> Outcome + Send + Sync;
type Open = dyn Fn(&Host, &str) -> Option<Launch> + Send + Sync;

/// What the threads share.
struct Work {
    command: String,
    rest: Mutex<VecDeque<(Host, Arc<Mutex<State>>, Arc<Mutex<Held>>)>>,
    stop: Arc<AtomicBool>,
    ask: Arc<Ask>,
    open: Arc<Open>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Work {
    /// One host after the other. Who waits for a person lets another thread go on with the
    /// rest and stays with its host.
    fn go_on(self: Arc<Self>) {
        let mut relieved = false;
        while !relieved {
            let next = self.rest.lock().unwrap().pop_front();
            let Some((host, state, held)) = next else { break };
            let since = Instant::now();
            let done = if self.stop.load(Ordering::Relaxed) {
                State::Done { out: String::new(), cut: None, trouble: Some(t!("nicht mehr gestartet", "not started any more").into()), secs: 0 }
            } else {
                *state.lock().unwrap() = State::Running(since);
                (self.wake)();
                self.in_terminal(&host, &state, &held, since, &mut relieved).unwrap_or_else(|| self.without_terminal(&host, since))
            };
            *state.lock().unwrap() = done;
            (self.wake)();
        }
    }

    fn without_terminal(&self, host: &Host, since: Instant) -> State {
        let mut o = (self.ask)(host, &self.command, &self.stop);
        (o.out, o.err) = (without_apt_note(&o.out), without_apt_note(&o.err));
        // Stopped by hand is not "did not finish in time".
        let why = if o.code.is_none() && self.stop.load(Ordering::Relaxed) { Some(t!("abgebrochen", "stopped").to_string()) } else { trouble(host, &o) };
        let cut = o.cut.then(|| t!("Die Ausgabe war länger; gezeigt wird der Anfang.", "The output was longer; its beginning is shown."));
        State::Done { out: both(&o), cut, trouble: why, secs: since.elapsed().as_secs() }
    }

    /// None: nothing ran, the other side has no `sh` to run it with.
    fn in_terminal(self: &Arc<Self>, host: &Host, state: &Mutex<State>, held: &Mutex<Held>, since: Instant, relieved: &mut bool) -> Option<State> {
        let (program, args, env) = (self.open)(host, &self.command)?;
        let wake = self.wake.clone();
        let run = match Running::open(&program, &args, &env, SIZE, term::new_screen(SIZE), move || wake()) {
            Ok(r) => r,
            Err(e) => return Some(State::Done { out: String::new(), cut: None, trouble: Some(e), secs: 0 }),
        };
        let (screen, writer) = (run.screen.clone(), run.writer.clone());
        {
            let mut h = held.lock().unwrap();
            h.screen = Some(screen.clone());
            h.run = Some(run);
        }
        let done = |trouble: Option<String>| {
            let (out, cut, _) = answer(&mut screen.lock().unwrap(), &self.command);
            State::Done { out, cut, trouble, secs: since.elapsed().as_secs() }
        };
        let (mut line, mut silent) = (None, Instant::now());
        loop {
            std::thread::sleep(Duration::from_millis(80));
            let mut h = held.lock().unwrap();
            // A tab that has the session goes on without the list.
            if self.stop.load(Ordering::Relaxed) && !h.taken {
                let run = h.run.take();
                drop(h);
                drop(run);
                return Some(done(Some(t!("abgebrochen", "stopped").into())));
            }
            let ended = if h.taken { writer.lock().unwrap().is_none().then_some(0) } else { h.run.as_mut().and_then(Running::ended) };
            if ended.is_some() {
                // The last of its output may still be on the way.
                drop(h);
                std::thread::sleep(Duration::from_millis(150));
                h = held.lock().unwrap();
            }
            let code = finished(&mut screen.lock().unwrap());
            if let Some(code) = code {
                h.finished = true;
                if h.taken {
                    if let Some(w) = writer.lock().unwrap().as_mut() {
                        let _ = w.write_all(b"\r").and_then(|_| w.flush());
                    }
                }
                drop(h);
                let mut d = done(None);
                if let State::Done { out, trouble, .. } = &mut d {
                    *trouble = (code != 0).then(|| failed(code, out));
                }
                return Some(d);
            }
            if let Some(code) = ended {
                let (_, _, begun) = answer(&mut screen.lock().unwrap(), &self.command);
                if h.taken {
                    return Some(done(Some(t!("im Terminal beendet, bevor der Befehl fertig war", "ended in the terminal before the command was finished").into())));
                } else if begun {
                    return Some(done(Some(t!("Die Verbindung brach ab, bevor der Befehl fertig war", "The connection broke before the command was finished").into())));
                } else if code == 255 {
                    // ssh's own words: it never got there.
                    let err = term::all_text(&mut screen.lock().unwrap());
                    return Some(State::Done { out: String::new(), cut: None, trouble: trouble(host, &Outcome { code: Some(255), err, ..Default::default() }), secs: since.elapsed().as_secs() });
                }
                (h.run, h.screen) = (None, None);
                return None;
            }
            let now = term::open_line(&mut screen.lock().unwrap());
            if now != line {
                (line, silent) = (now, Instant::now());
            }
            let asks = line.clone().filter(|l| patience(l).is_some_and(|t| silent.elapsed() > t));
            if !*relieved && (asks.is_some() || h.taken || since.elapsed() > LIMIT) {
                *relieved = true;
                let me = self.clone();
                std::thread::spawn(move || me.go_on());
            }
            drop(h);
            let mut s = state.lock().unwrap();
            if matches!(&*s, State::Asking(..)) != asks.is_some() {
                *s = asks.map_or(State::Running(since), |l| State::Asking(since, l));
                (self.wake)();
            }
        }
    }
}

/// How long the command may be silent behind this unfinished line until it counts as a
/// question. Never for a progress display („0% [Working]“ of apt).
fn patience(line: &str) -> Option<Duration> {
    if line.contains('%') {
        return None;
    }
    Some(Duration::from_secs(if line.ends_with([':', '?', ']', ')', '>']) { 4 } else { 30 }))
}

/// The exit code once the line that tells it stands on the screen.
fn finished(p: &mut vt100::Parser) -> Option<i32> {
    // Somebody may have scrolled up in the tab.
    let view = p.screen().scrollback();
    p.screen_mut().set_scrollback(0);
    let cols = p.screen().size().1.get();
    let code = p.screen().rows(0, cols).filter_map(|l| crate::model::finished_code(&l)).last();
    p.screen_mut().set_scrollback(view);
    code
}

/// What the command wrote: between the line that shows it and the one that says it is
/// through; what is missing of it; and whether it had begun at all.
fn answer(p: &mut vt100::Parser, command: &str) -> (String, Option<&'static str>, bool) {
    let full = p.screen().scrollback_len() >= p.screen().scrollback_capacity();
    let text = term::all_text(p);
    let lines: Vec<&str> = text.lines().collect();
    let shown = crate::model::shown_command(command);
    let from = lines.iter().position(|l| l.trim_end() == shown);
    let to = lines.iter().rposition(|l| crate::model::finished_code(l).is_some()).unwrap_or(lines.len());
    let from_line = from.map_or(0, |i| i + 1).min(to);
    let out = without_apt_note(lines[from_line..to].join("\n").trim_end());
    let cut = (from.is_none() && full).then(|| t!("Die Ausgabe war länger; gezeigt wird das Ende.", "The output was longer; its end is shown."));
    (out.trim_end().to_string(), cut, from.is_some() || full)
}

pub struct Gather {
    pub command: String,
    pub parts: Vec<Part>,
    stop: Arc<AtomicBool>,
    pub troubled_only: bool,
    pub open: BTreeSet<u64>,
}

impl Gather {
    /// Runs the command on every host, a few at a time: in the terminal `open` tells how to
    /// start, by `ask` where there is none. `wake` after each change.
    pub fn start(hosts: Vec<Host>, command: &str, open: Arc<Open>, ask: Arc<Ask>, wake: Arc<dyn Fn() + Send + Sync>) -> Gather {
        let stop = Arc::new(AtomicBool::new(false));
        let parts: Vec<Part> = hosts.iter().map(|h| Part { host_id: h.id, name: h.display_name().to_string(), state: Arc::new(Mutex::new(State::Waiting)), held: Default::default() }).collect();
        let rest = hosts.into_iter().zip(&parts).map(|(h, p)| (h, p.state.clone(), p.held.clone())).collect();
        let work = Arc::new(Work { command: command.to_string(), rest: Mutex::new(rest), stop: stop.clone(), ask, open, wake });
        for _ in 0..AT_ONCE.min(parts.len()) {
            let work = work.clone();
            std::thread::spawn(move || work.go_on());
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
        // Ending a session takes a moment each; the window doesn't wait for it.
        let kept: Vec<Running> = self.parts.iter().filter_map(|p| p.held.lock().unwrap().run.take()).collect();
        if !kept.is_empty() {
            std::thread::spawn(move || drop(kept));
        }
    }
}

/// `apt` tells every script that its output may change some day. That goes to the messages
/// and so came last, in place of the line that says what was done. Only this note goes, with
/// the blank lines around it. (The iOS app does the same, Gather.swift.)
fn without_apt_note(text: &str) -> String {
    const NOTE: &str = "does not have a stable CLI interface. Use with caution in scripts.";
    let is_note = |l: &str| l.trim().starts_with("WARNING: ") && l.trim().ends_with(NOTE);
    if !text.lines().any(is_note) {
        return text.to_string();
    }
    let mut kept: Vec<&str> = Vec::new();
    let mut after_note = false;
    for l in text.lines() {
        if is_note(l) {
            while kept.last().is_some_and(|k| k.trim().is_empty()) {
                kept.pop();
            }
            after_note = true;
        } else if !(after_note && l.trim().is_empty()) {
            after_note = false;
            kept.push(l);
        }
    }
    kept.join("\n")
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
        self.gather = Some(Gather::start(hosts, command, Arc::new(crate::sshrun::in_terminal), Arc::new(|h, cmd, stop| crate::sshrun::run(h, cmd, LIMIT, stop)), Arc::new(move || c.request_repaint())));
        self.go(crate::widgets::Section::Snippets);
    }

    /// The session of this row in a tab.
    fn gather_terminal(&mut self, ctx: &egui::Context, id: u64) {
        let Some((g, p)) = self.gather.as_ref().and_then(|g| Some((g, g.parts.iter().find(|p| p.host_id == id)?))) else { return };
        if let Some(i) = p.screen().and_then(|t| self.sessions.iter().position(|s| Arc::ptr_eq(s.screen(), &t))) {
            self.active = Some(i);
            self.last_session = self.active;
            self.focus_terminal = true;
            return;
        }
        if let Some((mut host, (run, finished))) = self.host_to_open(id).and_then(|h| Some((h, p.take()?))) {
            // For connecting again later: a session as always, without the command.
            host.address = crate::reach::route_remembered(&host, crate::model::Protocol::Ssh).0;
            let env = crate::askpass::env(&host, true);
            let s = term::Session::adopt(host.display_name().to_string(), Some(id), crate::model::ssh_program("ssh"), host.ssh_args(), env, run, finished);
            self.open_session(s);
            if let Some(h) = self.vault.hosts.iter_mut().find(|h| h.id == id) {
                h.last_connected = crate::model::now();
            }
            self.dirty = true;
            return;
        }
        let State::Done { out, trouble, .. } = p.state() else { return };
        let mut text = format!("{}\n", crate::model::shown_command(&g.command));
        for part in [out, trouble.map(|t| format!("({t})")).unwrap_or_default()] {
            if !part.trim().is_empty() {
                text.push_str(part.trim_end());
                text.push('\n');
            }
        }
        text.push_str(t!("\n── bis hier aus der Ergebnisliste, ab hier eine neue Sitzung ──\n\n", "\n── up to here from the result list, from here on a new session ──\n\n"));
        let tabs = self.sessions.len();
        self.open_protocol(ctx, id, crate::model::Protocol::Ssh, false);
        if self.sessions.len() > tabs {
            self.sessions[tabs].put_before(text);
        }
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
        let g = Gather::start(hosts, "df -h /; uptime -p", Arc::new(|_, _| None), Arc::new(ask), Arc::new(|| {}));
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
        let asking = g.parts.iter().filter(|p| matches!(p.state(), State::Asking(..))).count();
        if rest > asking {
            parts.push(tf!("{} in Arbeit", "{} in progress", rest - asking));
        }
        if asking > 0 {
            parts.push(tf!("{asking} mit Rückfrage", "{asking} asking something"));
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
                .on_hover_text(t!("Trennt die laufenden Verbindungen, der Befehl endet dort in der Regel mit. Was in einem Tab geöffnet ist, läuft weiter.", "Closes the running connections, which as a rule ends the command there. What is open in a tab goes on."))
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
                    State::Asking(since, l) => (kit::State::Attention, tf!("wartet auf eine Antwort: {l}", "waiting for an answer: {l}"), format!("{} s", since.elapsed().as_secs())),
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
                paint.text(Pos2::new(x, r.center().y), Align2::LEFT_CENTER, line, FontId::monospace(13.5), if matches!(mark, kit::State::Broken | kit::State::Attention) { mark.text() } else { theme::TEXT_DIM() });
                paint.text(Pos2::new(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, time, FontId::proportional(13.0), theme::TEXT_DIM());
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(t!("Zeigt die ganze Ausgabe", "Shows the whole output")).clicked() && !g.open.remove(&p.host_id) {
                    g.open.insert(p.host_id);
                }
                if !is_open {
                    continue;
                }
                // Not finished: what its terminal shows right now.
                let screen = p.screen();
                let (out, cut, trouble) = match (&s, &screen) {
                    (State::Done { out, cut, trouble, .. }, _) => (out.clone(), *cut, trouble.clone()),
                    (_, Some(t)) => (t.lock().unwrap().screen().contents(), None, None),
                    _ => continue,
                };
                let finished = matches!(s, State::Done { .. });
                ui.horizontal_top(|ui| {
                    ui.add_space(42.0);
                    ui.vertical(|ui| {
                        egui::Frame::new().fill(theme::SURFACE()).corner_radius(8).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if let Some(t) = &trouble {
                                ui.label(RichText::new(t).color(theme::DANGER_TEXT()));
                            }
                            if !out.trim().is_empty() {
                                egui::ScrollArea::both().id_salt(("ausgabe", p.host_id)).max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                                    ui.add(egui::Label::new(RichText::new(out.trim_end()).font(FontId::monospace(13.5))).extend().selectable(true));
                                });
                            } else if trouble.is_none() && finished {
                                ui.label(RichText::new(t!("Der Befehl hat nichts ausgegeben.", "The command printed nothing.")).color(theme::TEXT_DIM()));
                            }
                            if let Some(t) = cut {
                                ui.label(RichText::new(t).small().color(theme::TEXT_DIM()));
                            }
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.button(t!("Kopieren", "Copy")).clicked() {
                                ctx.copy_text(out.clone());
                            }
                            let hint = if screen.is_some() {
                                t!("Holt diese Sitzung mit ihrer Ausgabe in einen Tab, zum Weiterarbeiten. Der Befehl läuft nicht noch einmal.", "Takes this session with its output into a tab to go on working in it. The command doesn't run again.")
                            } else {
                                t!("Öffnet eine Sitzung auf diesem Host unter der bisherigen Ausgabe, ohne den Befehl zu wiederholen", "Opens a session on this host below the output so far without repeating the command")
                            };
                            if ui.button(t!("Terminal öffnen", "Open terminal")).on_hover_text(hint).clicked() {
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
            self.gather_terminal(&ctx, id);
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
        let g = Gather::start(hosts(12), "ls /x", Arc::new(|_, _| None), Arc::new(ask), Arc::new(|| {}));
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
        let g = Gather::start(hosts(20), "sleep 99", Arc::new(|_, _| None), Arc::new(ask), Arc::new(|| {}));
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(g.counts(), (0, 0, 20));
        g.stop.store(true, Ordering::Relaxed);
        wait(&g);
        let said: Vec<String> = g.parts.iter().filter_map(|p| match p.state() { State::Done { trouble, .. } => trouble, _ => None }).collect();
        assert_eq!(said.iter().filter(|s| *s == "abgebrochen").count(), AT_ONCE);
        assert_eq!(said.iter().filter(|s| *s == "nicht mehr gestartet").count(), 20 - AT_ONCE);
    }

    /// Runs the command as a host would, only here.
    #[cfg(unix)]
    fn here(hosts: Vec<Host>, command: &str) -> Gather {
        let open = |_: &Host, c: &str| Some(("/bin/sh".to_string(), vec!["-c".to_string(), crate::model::run_then_wait(c)], vec![("SHELL".to_string(), "/bin/sh".to_string())]));
        Gather::start(hosts, command, Arc::new(open), Arc::new(|_, _, _| panic!("not without a terminal")), Arc::new(|| {}))
    }

    #[cfg(unix)]
    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let t = Instant::now();
        while !ok() {
            assert!(t.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    fn tab(p: &Part) -> term::Session {
        let (run, finished) = p.take().unwrap();
        term::Session::adopt("h".into(), None, "/bin/sh".into(), vec![], vec![], run, finished)
    }

    #[cfg(unix)]
    fn written(p: &Part) -> String {
        term::all_text(&mut p.screen().unwrap().lock().unwrap())
    }

    #[cfg(unix)]
    #[test]
    fn a_terminal_gives_the_same_answer() {
        let long = "x".repeat(300);
        let g = here(hosts(2), &format!("printf '%s\\n' 'größer; \"$HOME\" \\n'\n[ -t 1 ] && echo {long}\nprintf 'Grund' >&2; exit 7"));
        wait(&g);
        let State::Done { out, cut, trouble, .. } = g.parts[1].state() else { panic!() };
        assert_eq!(out, format!("größer; \"$HOME\" \\n\n{long}\nGrund"));
        assert_eq!((cut, trouble.as_deref()), (None, Some("mit Fehler 7 beendet: Grund")));
        // The code of a command is never taken for ssh's own 255.
        let g = here(hosts(1), "exit 255");
        wait(&g);
        assert!(matches!(g.parts[0].state(), State::Done { trouble: Some(t), .. } if t == "mit Fehler 255 beendet"));
        let g = here(hosts(1), "true");
        wait(&g);
        assert!(matches!(g.parts[0].state(), State::Done { trouble: None, out, .. } if out.is_empty()));
    }

    #[cfg(unix)]
    #[test]
    fn a_tab_goes_on_with_the_same_session() {
        let long = "abc ".repeat(40);
        let g = here(hosts(1), &format!("echo '{long}ende'; echo zwei"));
        wait(&g);
        let p = &g.parts[0];
        let mut s = tab(p);
        assert!(Arc::ptr_eq(s.screen(), &p.screen().unwrap()) && p.take().is_none());
        // A narrower tab cuts nothing off, and the shell answers below the old text.
        s.resize(20, 50);
        s.write(b"echo weiter $((6*7))\r");
        until("the shell answers", || written(p).contains("weiter 42"));
        let all = written(p);
        assert!(all.starts_with("$ echo 'abc") && all.contains(&format!("\n{long}ende\nzwei\n\n── fertig (Code 0) ──\n")), "{all}");
        // The tab outlives the list.
        let screen = p.screen().unwrap();
        drop(g);
        s.write(b"echo noch $((6*8))\r");
        until("the tab is still there", || term::all_text(&mut screen.lock().unwrap()).contains("noch 48"));
        assert!(s.is_live());
    }

    #[cfg(unix)]
    #[test]
    fn a_question_is_seen_and_answered_in_the_tab() {
        let g = here(hosts(10), "printf 'Name: '; read n; echo \"Hallo $n\"");
        // Ten ask, though only eight run at a time: who waits doesn't hold up the others.
        until("all ask", || g.parts.iter().all(|p| matches!(p.state(), State::Asking(_, l) if l == "Name:")));
        let p = &g.parts[9];
        let mut s = tab(p);
        s.resize(30, 90);
        assert!(written(p).ends_with("Name: "), "{:?}", written(p));
        s.write(b"Anna\r");
        until("the row is finished", || matches!(p.state(), State::Done { trouble: None, out, .. } if out == "Name: Anna\nHallo Anna"));
        s.write(b"echo weiter $((6*7))\r");
        until("the shell answers", || written(p).contains("weiter 42"));
        // Stopping ends the others and leaves the tab alone.
        g.stop.store(true, Ordering::Relaxed);
        wait(&g);
        assert_eq!(g.counts(), (1, 9, 0));
        assert!(s.is_live() && !s.poll());
        // A tab closed too early says so in its row.
        let g = here(hosts(1), "printf 'Name: '; read n");
        until("it runs", || g.parts[0].screen().is_some_and(|t| t.lock().unwrap().screen().contents().contains("Name:")));
        drop(tab(&g.parts[0]));
        wait(&g);
        assert!(matches!(g.parts[0].state(), State::Done { trouble: Some(t), .. } if t.contains("im Terminal beendet")));
    }

    #[cfg(unix)]
    #[test]
    fn without_sh_it_runs_once_without_a_terminal() {
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = asked.clone();
        let ask = move |_: &Host, _: &str, _: &Arc<AtomicBool>| {
            n.fetch_add(1, Ordering::Relaxed);
            Outcome { code: Some(0), out: "da\n".into(), ..Default::default() }
        };
        // 1: no sh there; 2: ssh never got there; 3: the connection breaks on the way.
        let open = |h: &Host, c: &str| {
            let script = match h.id {
                1 => "echo \"'exec' is not recognized\"; exit 1".to_string(),
                2 => "echo 'ssh: connect to host h2 port 22: Connection refused' >&2; exit 255".to_string(),
                _ => format!("echo '{}'; echo halb; exit 255", crate::model::shown_command(c)),
            };
            Some(("/bin/sh".to_string(), vec!["-c".to_string(), script], vec![]))
        };
        let g = Gather::start(hosts(3), "uptime", Arc::new(open), Arc::new(ask), Arc::new(|| {}));
        wait(&g);
        let done = |i: usize| match g.parts[i].state() { State::Done { out, trouble, .. } => (out, trouble.unwrap_or_default()), s => panic!("{s:?}") };
        assert_eq!((done(0), asked.load(Ordering::Relaxed)), (("da".into(), String::new()), 1));
        assert!(g.parts[0].take().is_none());
        assert!(done(1).0.is_empty() && done(1).1.contains("abgelehnt"), "{:?}", done(1));
        assert!(done(2).0 == "halb" && done(2).1.contains("brach ab"), "{:?}", done(2));
    }

    #[cfg(unix)]
    #[test]
    fn of_a_very_long_answer_the_end_is_shown() {
        let g = here(hosts(1), "i=0; while [ $i -lt 6000 ]; do echo zeile $i; i=$((i+1)); done");
        wait(&g);
        let State::Done { out, cut, .. } = g.parts[0].state() else { panic!() };
        assert!(out.ends_with("zeile 5999") && !out.contains("zeile 0\n"));
        assert!(cut.unwrap().contains("Ende"));
    }

    /// RC_LIVE_HOSTS="docker pc": the names or addresses to try; RC_LIVE_COMMAND: something
    /// harmless.
    #[test]
    #[ignore = "asks real machines over SSH"]
    fn live_sessions_go_on_in_a_tab() {
        let names = std::env::var("RC_LIVE_HOSTS").unwrap_or_default();
        let hosts: Vec<Host> = names.split_whitespace().zip(1..).map(|(n, id)| Host { id, label: n.into(), address: n.into(), ssh: true, ..Default::default() }).collect();
        let command = std::env::var("RC_LIVE_COMMAND").unwrap_or("hostname".into());
        let g = Gather::start(hosts, &command, Arc::new(crate::sshrun::in_terminal), Arc::new(|h, c, s| crate::sshrun::run(h, c, LIMIT, s)), Arc::new(|| {}));
        let t = Instant::now();
        while !g.done() && t.elapsed() < Duration::from_secs(40) {
            std::thread::sleep(Duration::from_millis(50));
        }
        println!("{}", g.text());
        for p in &g.parts {
            // The session itself, and a new one below the old text.
            let mut tabs = Vec::new();
            match p.take() {
                Some((run, finished)) => tabs.push(term::Session::adopt(p.name.clone(), None, String::new(), vec![], vec![], run, finished)),
                None => println!("── {}: kein Terminal zum Fortsetzen", p.name),
            }
            let h = Host { address: p.name.clone(), ssh: true, ..Default::default() };
            let mut new = term::Session::spawn(&egui::Context::default(), p.name.clone(), None, crate::model::ssh_program("ssh"), h.ssh_args());
            new.put_before(format!("alt eins\n{}\nalt drei\n", "alt zwei ".repeat(15)));
            tabs.push(new);
            let size = std::env::var("RC_LIVE_SIZE").unwrap_or("30x100".into());
            let (rows, cols) = size.split_once('x').map(|(r, c)| (r.parse().unwrap(), c.parse().unwrap())).unwrap();
            tabs.iter_mut().for_each(|s| s.resize(rows, cols));
            std::thread::sleep(Duration::from_secs(3));
            tabs.iter_mut().for_each(|s| s.write(b"echo weiter 42\r"));
            std::thread::sleep(Duration::from_secs(2));
            for s in tabs {
                let all = term::all_text(&mut s.screen().lock().unwrap());
                println!("── {} im Tab ──\n{all}\n── davon zu sehen ──\n{}", p.name, s.screen_text());
            }
        }
    }

    #[test]
    fn a_question_is_no_progress_display() {
        for l in ["[sudo] password for anna:", "Do you want to continue? [Y/n]", "*** foo.conf (Y/I/N/O/D/Z) [default=N] ?", "(END)"] {
            assert_eq!(patience(l), Some(Duration::from_secs(4)), "{l}");
        }
        assert_eq!(patience("Reading package lists..."), Some(Duration::from_secs(30)));
        assert_eq!(patience("0% [Connecting to deb.debian.org]"), None);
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

    /// The row says what apt did, not that apt is no interface for scripts; a real warning
    /// and the reason of a failure stay.
    #[test]
    fn apts_note_to_scripts_is_left_out() {
        const NOTE: &str = "\nWARNING: apt does not have a stable CLI interface. Use with caution in scripts.\n\n";
        let ask = |h: &Host, _: &str, _: &Arc<AtomicBool>| match h.id {
            1 => Outcome { code: Some(0), out: "Reading package lists...\n0 upgraded, 0 newly installed.\n".into(), err: NOTE.repeat(2), ..Default::default() },
            2 => Outcome { code: Some(100), err: format!("{NOTE}E: Could not get lock\n"), ..Default::default() },
            3 => Outcome { code: Some(100), err: NOTE.into(), ..Default::default() },
            _ => Outcome { code: Some(0), out: "fertig\n".into(), err: format!("{NOTE}W: Target Packages is configured multiple times\n"), ..Default::default() },
        };
        let g = Gather::start(hosts(4), "apt upgrade -y", Arc::new(|_, _| None), Arc::new(ask), Arc::new(|| {}));
        wait(&g);
        let done = |i: usize| match g.parts[i].state() { State::Done { out, trouble, .. } => (out, trouble), s => panic!("{s:?}") };
        assert_eq!(last_line(&done(0).0), "0 upgraded, 0 newly installed.");
        assert_eq!(done(1), ("E: Could not get lock".into(), Some("mit Fehler 100 beendet: E: Could not get lock".into())));
        assert_eq!(done(2), ("".into(), Some("mit Fehler 100 beendet".into())));
        assert_eq!(done(3).0, "fertig\nW: Target Packages is configured multiple times");
        assert!(!g.text().contains("stable CLI"));
        assert_eq!(without_apt_note("a\n\nb\n"), "a\n\nb\n");
        assert_eq!(without_apt_note("a\n\nWARNING: apt does not have a stable CLI interface. Use with caution in scripts.\n\nb"), "a\nb");
    }

    #[test]
    fn the_last_line_stands_for_the_answer() {
        assert_eq!(last_line("eins\n  zwei \n\n"), "zwei");
        assert_eq!(last_line(""), "");
    }
}
