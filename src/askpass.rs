//! What ssh asks while it signs in, answered by the running app.
//!
//! ssh starts this program again as its askpass (`client`) with the question as the
//! argument. The answer is not in ssh's surroundings, where every program of the person
//! could read it for as long as the session lasts: the helper gets it from the app, over
//! a connection on this computer and with a token that is good for one sign-in.
//!
//! What gets which answer (`reply`):
//! - the password question of the host itself: the stored password, once;
//! - a server ssh has never seen: shown with its fingerprint, unless the settings say to
//!   take it. A server whose key has *changed* never comes here: ssh refuses it by itself;
//! - everything else – the password of a host on the way, the passphrase of a key, a
//!   second factor, a refused password: the person, in a window of the app. Where nobody
//!   is watching (batch run, checks) there is no answer.

use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::app::App;
use crate::model::Host;
use crate::theme;

const ENV: &str = "RC_ASKPASS";
/// How long after the start, or after the last question, a sign-in may still be asked for.
const WINDOW: Duration = Duration::from_secs(180);

/// The sign-in ssh is started for.
#[derive(Clone)]
struct Job {
    host: Host,
    /// Somebody is there to answer.
    watched: bool,
}

struct Open {
    job: Job,
    since: Instant,
    /// The stored password was given in this sign-in.
    given: bool,
    /// Belongs to a tab: stays until the tab closes, to connect again with.
    held: bool,
}

/// Who the stored password is for, as ssh itself names it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Target {
    user: String,
    names: Vec<String>,
    /// Other machines may ask on the way there.
    hop: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    /// `other`: this computer knows the server, but by a key of another kind.
    Server { host: String, key: String, fingerprint: String, other: bool },
    /// A server question in words this app does not know.
    Unread(String),
    Secret { what: String, note: String },
}

#[derive(Debug, PartialEq)]
enum Reply {
    Say(String),
    /// The stored password of the host.
    Password,
    Ask(Kind),
    No,
}

struct Question {
    id: u64,
    token: String,
    title: String,
    kind: Kind,
    answer: Sender<Option<String>>,
}

#[derive(Default)]
struct Desk {
    open: Mutex<HashMap<String, Open>>,
    asked: Mutex<Vec<Question>>,
    /// Keys the person went on without: not asked about again until the app is restarted.
    without: Mutex<HashSet<String>>,
    ctx: OnceLock<egui::Context>,
}

#[derive(Serialize, Deserialize)]
struct Ask {
    token: String,
    prompt: String,
}

fn desk() -> &'static Desk {
    static DESK: OnceLock<Desk> = OnceLock::new();
    DESK.get_or_init(Desk::default)
}

/// The port the helper reaches the app on; None when this computer gives none.
fn port() -> Option<u16> {
    static PORT: OnceLock<Option<u16>> = OnceLock::new();
    *PORT.get_or_init(|| {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
        let port = l.local_addr().ok()?.port();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                std::thread::spawn(move || serve(s));
            }
        });
        Some(port)
    })
}

/// So that a question shows up at once.
pub fn attach(ctx: &egui::Context) {
    let _ = desk().ctx.set(ctx.clone());
}

fn wake() {
    if let Some(c) = desk().ctx.get() {
        c.request_repaint();
    }
}

/// The surroundings ssh is started with to sign in at `host` (as it is connected to: with
/// the address taken). Empty when no password is stored: then ssh asks in its terminal,
/// for a new server as well.
pub fn env(host: &Host, watched: bool) -> Vec<(String, String)> {
    if host.password.is_empty() {
        return Vec::new();
    }
    let (Some(port), Ok(me)) = (port(), std::env::current_exe()) else { return Vec::new() };
    let mut b = [0u8; 24];
    if getrandom::fill(&mut b).is_err() {
        return Vec::new();
    }
    let token: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let mut open = desk().open.lock().unwrap();
    open.retain(|_, o| o.held || o.since.elapsed() < WINDOW);
    open.insert(token.clone(), Open { job: Job { host: host.clone(), watched }, since: Instant::now(), given: false, held: false });
    vec![
        ("SSH_ASKPASS".into(), me.to_string_lossy().into_owned()),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
        (ENV.into(), format!("{port}:{token}")),
    ]
}

fn token(env: &[(String, String)]) -> Option<&str> {
    env.iter().find(|(k, _)| k == ENV)?.1.split_once(':').map(|(_, t)| t)
}

/// A tab keeps this sign-in, to connect again later.
pub fn hold(env: &[(String, String)]) {
    with(env, |o| (o.held, o.job.watched) = (true, true));
}

/// A tab starts to sign in (again).
pub fn begin(env: &[(String, String)]) {
    with(env, |o| {
        (o.held, o.job.watched) = (true, true);
        o.given = false;
        o.since = Instant::now();
    });
}

fn with(env: &[(String, String)], f: impl FnOnce(&mut Open)) {
    if let Some(t) = token(env) {
        if let Some(o) = desk().open.lock().unwrap().get_mut(t) {
            f(o);
        }
    }
}

/// The sign-in is over: no answer for it any more.
pub fn end(env: &[(String, String)]) {
    if let Some(t) = token(env) {
        desk().open.lock().unwrap().remove(t);
        desk().asked.lock().unwrap().retain(|q| q.token != t);
    }
}

/// Run as ssh's askpass: hands the question to the app and gives back its answer.
pub fn client(prompt: &str) -> Option<String> {
    // Only a note to touch a security key, or the agent asking for leave: nothing to say.
    if std::env::var_os("SSH_ASKPASS_PROMPT").is_some() {
        return None;
    }
    ask_app(&std::env::var(ENV).ok()?, prompt)
}

/// This process was started by ssh with a question.
pub fn is_client() -> bool {
    std::env::var_os(ENV).is_some()
}

fn ask_app(way: &str, prompt: &str) -> Option<String> {
    let (port, token) = way.split_once(':')?;
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port.parse::<u16>().ok()?)).ok()?;
    let line = serde_json::to_string(&Ask { token: token.into(), prompt: prompt.into() }).ok()?;
    s.write_all(line.as_bytes()).and_then(|_| s.write_all(b"\n")).ok()?;
    let mut back = String::new();
    BufReader::new(s).read_line(&mut back).ok()?;
    serde_json::from_str::<Option<String>>(&back).ok()?
}

fn serve(s: TcpStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(copy) = s.try_clone() else { return };
    let mut line = String::new();
    if BufReader::new(copy.take(64 * 1024)).read_line(&mut line).is_err() {
        return;
    }
    let Ok(ask) = serde_json::from_str::<Ask>(&line) else { return };
    let answer = answer(&ask, &s);
    let mut s = s;
    let _ = s.write_all(format!("{}\n", serde_json::to_string(&answer).unwrap_or_else(|_| "null".into())).as_bytes());
}

fn answer(ask: &Ask, s: &TcpStream) -> Option<String> {
    let (job, given) = {
        let mut open = desk().open.lock().unwrap();
        let o = open.get_mut(&ask.token).filter(|o| o.since.elapsed() < WINDOW)?;
        o.since = Instant::now();
        (o.job.clone(), o.given)
    };
    // Asked of ssh only when a question names somebody; it can take a moment.
    let target = || target(&job.host);
    let r = match reply(&ask.prompt, given, crate::safety::now().accepts_new_servers(), target) {
        Reply::Say(a) => Some(a),
        Reply::Password => {
            desk().open.lock().unwrap().get_mut(&ask.token)?.given = true;
            Some(job.host.password.clone())
        }
        Reply::Ask(kind) if job.watched => put_to_person(ask, &job, kind, s),
        Reply::Ask(_) | Reply::No => None,
    };
    if let Some(o) = desk().open.lock().unwrap().get_mut(&ask.token) {
        o.since = Instant::now();
    }
    r
}

/// Waits for the person – until the tab closes or ssh gives up.
fn put_to_person(ask: &Ask, job: &Job, kind: Kind, s: &TcpStream) -> Option<String> {
    let key = match &kind {
        Kind::Secret { what, .. } => what.clone(),
        _ => String::new(),
    };
    let passphrase = of_a_key(&ask.prompt);
    if passphrase && desk().without.lock().unwrap().contains(&key) {
        return None;
    }
    let (tx, rx) = channel();
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    let id = u64::from_le_bytes(b);
    desk().asked.lock().unwrap().push(Question { id, token: ask.token.clone(), title: job.host.display_name().to_string(), kind, answer: tx });
    wake();
    let _ = s.set_read_timeout(Some(Duration::from_millis(1)));
    let r = loop {
        match rx.recv_timeout(Duration::from_millis(300)) {
            Ok(a) => {
                if passphrase && a.is_none() {
                    desk().without.lock().unwrap().insert(key);
                }
                break a;
            }
            Err(RecvTimeoutError::Disconnected) => break None,
            // The helper is gone (its ssh was ended): nobody waits for this any more.
            Err(RecvTimeoutError::Timeout) if matches!(s.peek(&mut [0u8; 1]), Ok(0)) => break None,
            Err(RecvTimeoutError::Timeout) => {}
        }
    };
    desk().asked.lock().unwrap().retain(|q| q.id != id);
    wake();
    r
}

/// ssh itself asks for the passphrase of a key (a server's question starts with its name).
fn of_a_key(prompt: &str) -> bool {
    !prompt.starts_with('(') && prompt.to_lowercase().contains("passphrase")
}

/// The user and the names ssh uses for this host, after its own configuration.
fn target(h: &Host) -> Target {
    let mut t = Target { user: h.username.trim().to_string(), names: vec![h.address.trim().to_string()], hop: !h.jump_host.trim().is_empty() };
    let mut plain = h.clone();
    plain.startup_command.clear();
    let mut cmd = std::process::Command::new(crate::model::ssh_program("ssh"));
    cmd.arg("-G").args(plain.ssh_args());
    crate::app::hidden(&mut cmd);
    if let Some(o) = cmd.output().ok().filter(|o| o.status.success()) {
        read_config(&String::from_utf8_lossy(&o.stdout), &mut t);
    }
    t
}

fn read_config(text: &str, t: &mut Target) {
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(' ').map(|v| v.trim().to_string())).filter(|v| !v.is_empty() && v != "none");
    if let Some(u) = get("user") {
        t.user = u;
    }
    // With a HostKeyAlias ssh asks under that name.
    if let Some(n) = get("hostkeyalias").or_else(|| get("hostname")) {
        t.names = vec![n];
    }
    t.hop |= get("proxyjump").is_some() || get("proxycommand").is_some();
}

/// `user@host` of a question that ssh itself has marked with it, and what is asked:
/// "user@host's password: " or "(user@host) Verification code: ".
fn named(prompt: &str) -> Option<(&str, &str, &str)> {
    let (who, rest) = match prompt.strip_prefix('(') {
        Some(p) => p.split_once(") ")?,
        None => {
            let (who, rest) = prompt.split_once("'s ")?;
            (who, rest)
        }
    };
    let (user, host) = who.rsplit_once('@')?;
    (!user.is_empty() && !host.is_empty() && !host.contains(char::is_whitespace)).then_some((user, host, rest))
}

/// ssh cuts long names in its question.
fn same(asked: &str, ours: &str, most: usize) -> bool {
    let cut = |s: &str| s.to_lowercase().bytes().take(most).collect::<Vec<u8>>();
    cut(asked) == cut(ours)
}

/// The question is for the password that is stored, not for a new one or a one-time code.
fn wants_password(rest: &str) -> bool {
    let r = rest.to_lowercase();
    ["password", "passwort", "kennwort"].iter().any(|w| r.contains(w)) && !["new ", "neues", "one-time", "one time", "otp", "retype", "again", "code"].iter().any(|w| r.contains(w))
}

fn reply(prompt: &str, given: bool, accept: bool, target: impl FnOnce() -> Target) -> Reply {
    let p = prompt.to_lowercase();
    if p.contains("authenticity of host") || p.contains("(yes/no") || p.contains("type 'yes'") {
        if p.contains("changed") || p.contains("warning") {
            return Reply::No;
        }
        // Asked again: the first answer was not understood. Not a third time.
        if p.contains("type 'yes'") {
            return Reply::No;
        }
        return if accept && !other_kind(&p) { Reply::Say("yes".into()) } else { Reply::Ask(server(prompt)) };
    }
    if p.contains("changed") || p.contains("warning") {
        return Reply::No;
    }
    if of_a_key(prompt) {
        let key = prompt.split('\'').nth(1).unwrap_or("").to_string();
        let what = if key.is_empty() { t!("Passphrase des SSH-Schlüssels", "Passphrase of the SSH key").to_string() } else { tf!("Passphrase für den Schlüssel {key}", "Passphrase for the key {key}") };
        return Reply::Ask(Kind::Secret { what, note: t!("„Abbrechen“ geht ohne diesen Schlüssel weiter.", "“Cancel” continues without this key.").into() });
    }
    let shown = prompt.trim().trim_end_matches(':').to_string();
    let t = target();
    let (ours, rest) = match named(prompt) {
        Some((user, host, rest)) => (same(user, &t.user, 30) && t.names.iter().any(|n| same(host, n, 128)), rest),
        // Older versions of ssh don't say who asks: only safe where nobody else can.
        None => (!t.hop, prompt),
    };
    if ours && wants_password(rest) {
        if !given {
            return Reply::Password;
        }
        return Reply::Ask(Kind::Secret { what: shown, note: t!("Das gespeicherte Kennwort wurde abgelehnt, oder der Server fragt ein zweites Mal.", "The stored password was rejected, or the server is asking a second time.").into() });
    }
    let note = if ours { String::new() } else { t!("Diese Frage kommt nicht vom Zielrechner. Das gespeicherte Kennwort des Hosts wird dafür nicht verwendet.", "This question does not come from the target computer. The host's stored password is not used for it.").to_string() };
    Reply::Ask(Kind::Secret { what: shown, note })
}

/// "The authenticity of host 'pve (192.0.2.23)' can't be established. ED25519 key
/// fingerprint is SHA256:…"
fn server(prompt: &str) -> Kind {
    let other = other_kind(&prompt.to_lowercase());
    let host = prompt.split('\'').nth(1).unwrap_or("").to_string();
    let line = prompt.lines().find(|l| l.contains("fingerprint is"));
    let key = line.and_then(|l| l.split_whitespace().next()).unwrap_or("").to_string();
    let fingerprint = line.and_then(|l| l.split_whitespace().find(|w| w.starts_with("SHA256:") || w.starts_with("MD5:"))).map(|w| w.trim_end_matches('.').to_string()).unwrap_or_default();
    if host.is_empty() || fingerprint.is_empty() {
        return Kind::Unread(prompt.trim().to_string());
    }
    Kind::Server { host, key, fingerprint, other }
}

/// ssh says that it knows the server by a key of another kind: that is no first contact,
/// and nothing to take silently.
fn other_kind(prompt: &str) -> bool {
    prompt.contains("different type are already known")
}

impl App {
    /// The question ssh is waiting with, one at a time.
    pub(crate) fn askpass_ui(&mut self, ctx: &egui::Context) {
        let Some((id, title, kind)) = desk().asked.lock().unwrap().first().map(|q| (q.id, q.title.clone(), q.kind.clone())) else {
            self.askpass_text.1.clear();
            return;
        };
        if self.askpass_text.0 != id {
            self.askpass_text = (id, String::new());
        }
        let (mut yes, mut no) = (false, false);
        crate::kit::modal(ctx, "askpass", |ui| {
            ui.set_width(540.0);
            (yes, no) = question(ui, &title, &kind, &mut self.askpass_text.1);
        });
        no |= ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if !(yes || no) {
            return;
        }
        let answer = yes.then(|| if matches!(kind, Kind::Secret { .. }) { std::mem::take(&mut self.askpass_text.1) } else { "yes".into() });
        self.askpass_text.1.clear();
        let mut asked = desk().asked.lock().unwrap();
        // Two connections to the same new server are one question.
        asked.retain(|q| {
            let this = q.id == id || (yes && matches!(kind, Kind::Server { .. }) && q.kind == kind);
            if this {
                let _ = q.answer.send(answer.clone());
            }
            !this
        });
        ctx.request_repaint();
    }

    /// For the pictures: the question as it looks for a new server.
    pub(crate) fn askpass_preview(&mut self) {
        let (tx, rx) = channel();
        std::mem::forget(rx);
        let kind = Kind::Server { host: "nas (192.0.2.20)".into(), key: "ED25519".into(), fingerprint: "SHA256:2qk5ZyT0c8Vw1mB4uXr7N9eLhJ3sKdPfGa6RtYvCxQo".into(), other: false };
        desk().asked.lock().unwrap().push(Question { id: 1, token: String::new(), title: "NAS".into(), kind, answer: tx });
    }
}

/// (go on, cancel)
fn question(ui: &mut egui::Ui, title: &str, kind: &Kind, text: &mut String) -> (bool, bool) {
    let (mut yes, mut no) = (false, false);
    match kind {
        Kind::Server { host, key, fingerprint, other: true } => {
            ui.heading(t!("Bekannter Server mit einem anderen Schlüssel", "Known server with a different key"));
            ui.label(RichText::new(tf!("„{title}“ ist auf diesem Gerät bekannt, weist sich jetzt aber mit einer anderen Schlüsselart aus ({key}). Das ist nach einem Umbau des Servers üblich – oder es antwortet jemand anderes.", "This device knows “{title}”, but it now identifies itself with a different kind of key ({key}). That is common after the server was rebuilt – or somebody else is answering.")).color(theme::WARN()));
            ui.add_space(8.0);
            ui.label(host);
            ui.add(egui::Label::new(RichText::new(fingerprint).monospace()).wrap());
            ui.add_space(8.0);
            ui.label(RichText::new(tf!("Vergleichen Sie den Fingerabdruck am Server selbst (dort: ssh-keygen -lf /etc/ssh/ssh_host_{}_key.pub).", "Compare the fingerprint on the server itself (there: ssh-keygen -lf /etc/ssh/ssh_host_{}_key.pub).", key.to_lowercase())).small().color(theme::TEXT_DIM()));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                yes = ui.button(t!("Vertrauen und verbinden", "Trust and connect")).clicked();
                no = ui.button(t!("Abbrechen", "Cancel")).clicked();
            });
        }
        Kind::Server { host, key, fingerprint, .. } => {
            ui.heading(t!("Neuer Server – ist er der richtige?", "New server – is it the right one?"));
            ui.label(RichText::new(tf!("Zu „{title}“ besteht von diesem Gerät aus noch keine Verbindung. Der Server weist sich mit diesem Fingerabdruck aus:", "This device has not connected to “{title}” before. The server identifies itself with this fingerprint:")).color(theme::TEXT_DIM()));
            ui.add_space(8.0);
            egui::Grid::new("askpass_server").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                ui.label(RichText::new("Server").color(theme::TEXT_DIM()));
                ui.label(host);
                ui.end_row();
                ui.label(RichText::new(t!("Schlüsselart", "Key type")).color(theme::TEXT_DIM()));
                ui.label(key);
                ui.end_row();
            });
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(fingerprint).monospace()).wrap());
            ui.add_space(8.0);
            let kind = key.to_lowercase();
            ui.label(RichText::new(tf!("Vergleichen Sie ihn mit dem Fingerabdruck am Server selbst (dort: ssh-keygen -lf /etc/ssh/ssh_host_{kind}_key.pub). Passt er nicht, brechen Sie ab: Dann antwortet jemand anderes. Nach „Vertrauen“ wird nicht mehr gefragt, solange der Schlüssel gleich bleibt.", "Compare it with the fingerprint on the server itself (there: ssh-keygen -lf /etc/ssh/ssh_host_{kind}_key.pub). If it does not match, cancel: somebody else is answering. After “Trust” you will not be asked again as long as the key stays the same.")).small().color(theme::TEXT_DIM()));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                yes = ui.button(t!("Vertrauen und verbinden", "Trust and connect")).clicked();
                no = ui.button(t!("Abbrechen", "Cancel")).clicked();
            });
        }
        Kind::Unread(what) => {
            ui.heading(t!("Neuer Server – ist er der richtige?", "New server – is it the right one?"));
            ui.add(egui::Label::new(RichText::new(what).monospace()).wrap());
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                yes = ui.button(t!("Vertrauen und verbinden", "Trust and connect")).clicked();
                no = ui.button(t!("Abbrechen", "Cancel")).clicked();
            });
        }
        Kind::Secret { what, note } => {
            ui.heading(tf!("Anmeldung an „{title}“", "Sign in to “{title}”"));
            ui.label(what);
            if !note.is_empty() {
                ui.label(RichText::new(note).small().color(theme::TEXT_DIM()));
            }
            ui.add_space(6.0);
            let r = ui.add(egui::TextEdit::singleline(text).password(true).desired_width(f32::INFINITY));
            if !r.has_focus() && !r.lost_focus() {
                r.request_focus();
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                yes = ui.add_enabled(!text.is_empty(), egui::Button::new(t!("Weiter", "Continue"))).clicked() || (enter && !text.is_empty());
                no = ui.button(t!("Abbrechen", "Cancel")).clicked();
            });
        }
    }
    (yes, no)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: &str = "The authenticity of host 'pve (192.0.2.23)' can't be established.\nED25519 key fingerprint is SHA256:abcDEF123+/x.\nThis key is not known by any other names.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";

    fn pve() -> Target {
        Target { user: "anna".into(), names: vec!["192.0.2.23".into()], hop: false }
    }

    fn behind() -> Target {
        Target { hop: true, ..pve() }
    }

    #[test]
    fn a_new_server_is_shown_and_a_changed_one_never_taken() {
        let shown = Kind::Server { host: "pve (192.0.2.23)".into(), key: "ED25519".into(), fingerprint: "SHA256:abcDEF123+/x".into(), other: false };
        assert_eq!(reply(NEW, false, false, pve), Reply::Ask(shown));
        assert_eq!(reply(NEW, false, true, pve), Reply::Say("yes".into()));
        for accept in [false, true] {
            assert_eq!(reply("WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED", false, accept, pve), Reply::No);
            assert_eq!(reply("Please type 'yes', 'no' or the fingerprint: ", false, accept, pve), Reply::No);
        }
        assert!(matches!(reply("Weiter verbinden (yes/no)? ", false, false, pve), Reply::Ask(Kind::Unread(_))));
        // Known by a key of another kind: asked about, whatever the settings say.
        let other = NEW.replace("can't be established.", "can't be established,\nbut keys of different type are already known for this host.");
        for accept in [false, true] {
            assert!(matches!(reply(&other, false, accept, pve), Reply::Ask(Kind::Server { other: true, .. })));
        }
    }

    #[test]
    fn the_password_goes_to_the_host_and_nowhere_else() {
        let gets = |prompt: &str, t: fn() -> Target| reply(prompt, false, true, t) == Reply::Password;
        assert!(gets("anna@192.0.2.23's password: ", pve));
        assert!(gets("anna@192.0.2.23's password: ", behind));
        assert!(gets("(anna@192.0.2.23) Password: ", behind));
        assert!(gets("(anna@192.0.2.23) Passwort: ", pve));
        // A host on the way, another user, the passphrase of a key, a code, a new password.
        for other in ["anna@sprung's password: ", "(anna@sprung) Password: ", "root@192.0.2.23's password: ", "Enter passphrase for key '/home/p/.ssh/id': ", "(anna@192.0.2.23) Verification code: ", "(anna@192.0.2.23) New password: ", "(anna@192.0.2.23) One-time password (OATH) for `anna': "] {
            assert!(!gets(other, pve), "{other}");
            assert!(!gets(other, behind), "{other}");
        }
        // What a host on the way writes itself comes after the name ssh puts in front.
        assert!(!gets("(anna@sprung) (anna@192.0.2.23) Password: ", behind));
        assert!(!gets("(anna@sprung) anna@192.0.2.23's password: ", behind));
        // An older ssh names nobody: only where nobody else can ask.
        assert!(gets("Password: ", pve));
        assert!(!gets("Password: ", behind));
    }

    #[test]
    fn a_refused_password_is_not_sent_again() {
        assert!(matches!(reply("anna@192.0.2.23's password: ", true, false, pve), Reply::Ask(Kind::Secret { .. })));
    }

    #[test]
    fn names_as_ssh_writes_them() {
        assert_eq!(named("a@b@pve's password: "), Some(("a@b", "pve", "password: ")));
        assert_eq!(named("Password: "), None);
        assert!(same("PVE.Fritz.Box", "pve.fritz.box", 128));
        assert!(same(&"u".repeat(30), &"u".repeat(40), 30));
        assert!(!same("pve", "pve2", 128));
        let mut t = Target { user: "x".into(), names: vec!["docker".into()], hop: false };
        read_config("user root\nhostname 192.0.2.14\nport 22\nproxyjump none\n", &mut t);
        assert_eq!(t, Target { user: "root".into(), names: vec!["192.0.2.14".into()], hop: false });
        read_config("user root\nhostname 192.0.2.14\nhostkeyalias dock\nproxycommand ssh -W %h:%p pve\n", &mut t);
        assert_eq!(t, Target { user: "root".into(), names: vec!["dock".into()], hop: true });
    }

    /// The whole way: helper, connection, answer – and nothing after the end.
    #[test]
    fn the_helper_gets_its_answer_from_the_app() {
        let host = Host { username: "anna".into(), address: "192.0.2.7".into(), password: "geheim".into(), ..Default::default() };
        let e = env(&host, false);
        let way = e.iter().find(|(k, _)| k == ENV).unwrap().1.clone();
        assert!(!e.iter().any(|(_, v)| v.contains("geheim")), "nothing secret in the surroundings");
        let port = way.split_once(':').unwrap().0;
        assert_eq!(ask_app(&format!("{port}:falsch"), "anna@192.0.2.7's password: "), None);
        // Nobody watches: a question for the person has no answer, and the password goes once.
        assert_eq!(ask_app(&way, "anna@anderswo's password: "), None);
        assert_eq!(ask_app(&way, "anna@192.0.2.7's password: ").as_deref(), Some("geheim"));
        assert_eq!(ask_app(&way, "anna@192.0.2.7's password: "), None);
        begin(&e);
        assert_eq!(ask_app(&way, "anna@192.0.2.7's password: ").as_deref(), Some("geheim"));
        end(&e);
        assert_eq!(ask_app(&way, "anna@192.0.2.7's password: "), None);
        assert!(env(&Host::default(), true).is_empty(), "no password stored: ssh asks in its terminal");
    }

    /// A question put to the person: answered in the window, or dropped when the tab closes.
    #[test]
    fn a_question_waits_for_the_person_and_ends_with_the_tab() {
        let host = Host { username: "p".into(), address: "192.0.2.8".into(), password: "x".into(), ..Default::default() };
        let e = env(&host, true);
        let way = e.iter().find(|(k, _)| k == ENV).unwrap().1.clone();
        let mine = token(&e).unwrap().to_string();
        let waiting = |way: String| std::thread::spawn(move || ask_app(&way, "p@anderswo's password: "));
        let find = || loop {
            if let Some(q) = desk().asked.lock().unwrap().iter().find(|q| q.token == mine) {
                break q.answer.clone();
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let t = waiting(way.clone());
        find().send(Some("eingegeben".into())).unwrap();
        assert_eq!(t.join().unwrap().as_deref(), Some("eingegeben"));
        std::thread::sleep(Duration::from_millis(50));
        let t = waiting(way);
        drop(find());
        end(&e);
        assert_eq!(t.join().unwrap(), None);
    }

    /// With a real ssh and a real server (user `anna`, a password): a new server is asked
    /// about, a known one is not, a changed key never, and nobody watching means no.
    ///   RC_SSH_PROBE=<port>:<password> RC_ASKPASS_BIN=<the built program> \\
    ///     cargo test --release real_ssh -- --ignored
    #[test]
    #[ignore = "braucht einen Wegwerf-SSH-Server"]
    fn real_ssh_asks_about_a_new_server() {
        let probe = std::env::var("RC_SSH_PROBE").expect("RC_SSH_PROBE");
        let (port, password) = probe.split_once(':').unwrap();
        let host = Host { ssh: true, address: "127.0.0.1".into(), port: port.parse().unwrap(), username: "anna".into(), password: password.into(), ..Default::default() };
        let known = std::env::temp_dir().join(format!("rc-known-{}", std::process::id()));
        let _ = std::fs::remove_file(&known);
        // Runs ssh; what was asked, whether it was answered with `yes`, and what came out.
        let run = |watched: bool, say: &str| {
            let env = env(&host, watched);
            assert!(env.iter().all(|(_, v)| !v.contains(password)), "the password is not in ssh's surroundings");
            let mut cmd = std::process::Command::new(crate::model::ssh_program("ssh"));
            cmd.args(["-F", "/dev/null", "-o", &format!("UserKnownHostsFile={}", known.display()), "-o", "GlobalKnownHostsFile=/dev/null", "-o", "PubkeyAuthentication=no", "-o", "ConnectTimeout=5"]);
            cmd.args(host.ssh_args()).arg("echo angemeldet");
            cmd.envs(env.iter().cloned()).env("SSH_ASKPASS", std::env::var("RC_ASKPASS_BIN").expect("RC_ASKPASS_BIN"));
            let done = std::thread::spawn(move || cmd.stdin(std::process::Stdio::null()).output().unwrap());
            let mut asked = Vec::new();
            while !done.is_finished() {
                std::thread::sleep(Duration::from_millis(20));
                for q in desk().asked.lock().unwrap().drain(..) {
                    asked.push(q.kind.clone());
                    let _ = q.answer.send(Some(say.to_string()));
                }
            }
            let o = done.join().unwrap();
            end(&env);
            (asked, String::from_utf8_lossy(&o.stdout).trim().to_string(), String::from_utf8_lossy(&o.stderr).into_owned())
        };
        let new_server = |a: &[Kind]| matches!(a, [Kind::Server { fingerprint, .. }] if fingerprint.starts_with("SHA256:"));

        let (asked, out, err) = run(false, "yes");
        assert!(asked.is_empty() && out.is_empty(), "nobody watching: not trusted, not signed in – {err}");
        let (asked, out, err) = run(true, "no");
        assert!(new_server(&asked) && out.is_empty(), "{asked:?} {err}");
        assert!(std::fs::read_to_string(&known).unwrap_or_default().is_empty(), "refused: not remembered");
        let (asked, out, err) = run(true, "yes");
        assert!(new_server(&asked) && out == "angemeldet", "{asked:?} {out} {err}");
        let (asked, out, err) = run(false, "yes");
        assert!(asked.is_empty() && out == "angemeldet", "known: straight in – {asked:?} {err}");

        // Another server answers there: ssh refuses, whatever the settings say.
        let line = std::fs::read_to_string(&known).unwrap();
        let of = line.split_whitespace().next().unwrap().to_string();
        std::fs::write(&known, format!("{of} ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ\n")).unwrap();
        crate::safety::set(&crate::safety::Safety { ssh_new_hosts: "accept".into(), ..Default::default() });
        let (asked, out, err) = run(true, "yes");
        assert!(asked.is_empty() && out.is_empty() && err.contains("CHANGED"), "{asked:?} {out} {err}");
        // "Still annehmen": a new one is taken without a question.
        std::fs::remove_file(&known).unwrap();
        let (asked, out, err) = run(true, "no");
        crate::safety::set(&crate::safety::Safety::default());
        assert!(asked.is_empty() && out == "angemeldet", "{asked:?} {out} {err}");
        let _ = std::fs::remove_file(&known);
    }
}
