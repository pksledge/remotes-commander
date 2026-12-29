//! A terminal session: a program (ssh or a local shell) running in a pseudo console,
//! its output parsed into a screen grid, drawn with egui.

use eframe::egui::{self, Color32, FontId, Key, Pos2, Rect, Sense, Vec2};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};

use crate::theme;

pub struct Session {
    pub title: String,
    pub host_id: Option<u64>,
    pub program: String,
    pub args: Vec<String>,
    parser: Screen,
    writer: Input,
    master: Option<Box<dyn MasterPty + Send>>,
    child: Option<Box<dyn Child + Send + Sync>>,
    pub exited: bool,
    pub error: Option<String>,
    size: (u16, u16),
    scroll_accum: f32,
    /// The scroll bar's handle is held: how far below its top edge the pointer took it.
    bar_grab: Option<f32>,
    /// Marked text: (anchor, end) as (row, column) on the visible screen.
    sel: Option<((u16, u16), (u16, u16))>,
    /// The mouse button held down inside a program that asked for the mouse (mc, htop,
    /// tmux), and the cell last reported to it.
    mouse_held: Option<u8>,
    mouse_cell: Option<(u16, u16)>,
    /// When the tab was opened, and whether its host has been told the session stands.
    opened: std::time::Instant,
    ok_noted: bool,
    /// Another program's window shown in this tab instead of a terminal (Remote Desktop).
    pub embed: Option<crate::embed::Embedded>,
    /// The built-in VNC viewer shown in this tab instead of a terminal.
    pub vnc: Option<crate::vnc::viewer::Viewer>,
    /// Windows' Remote Desktop control shown in this tab.
    pub rdp: Option<crate::rdp_tab::RdpTab>,
    /// A web page of the host shown in this tab.
    pub web: Option<crate::web::WebTab>,
    /// The built-in RustDesk client shown in this tab.
    pub rustdesk: Option<crate::rustdesk_tab::RdTab>,
    /// Extra environment for the program (a stored password for ssh's askpass or
    /// PowerShell), kept so a reconnect has it again.
    env: Vec<(String, String)>,
    /// To be written anew once the tab's size is known, below this text.
    before: Option<String>,
    /// The program waits for a line end to start the login shell.
    start_shell: bool,
    /// There is text above the screen to be seen as long as there is room (`look_above`).
    above: Option<u16>,
}

/// A plain-language hint for the usual reasons ssh gives up, shown under the
/// closing line.
fn failure_hint(screen: &str) -> &'static str {
    if screen.contains("Permission denied (publickey") {
        t!("\x1b[33mDer Server hat keinen angebotenen Schlüssel angenommen. Häufige Ursache: Der Schlüssel steht in \
         authorized_keys mit from=\"IP\" und ist damit an einen anderen Rechner gebunden (im Server-Protokoll \
         „Refused by key options“). Im Host unter „Schlüssel“ einen anderen Schlüssel wählen – dann wird nur \
         dieser angeboten.\x1b[0m\r\n", "\u{1b}[33mThe server accepted none of the offered keys. Common cause: the key is listed in authorized_keys with from=\"IP\" and is therefore bound to a different computer (in the server log “Refused by key options”). In the host, choose a different key under “Key” – then only that one is offered.\u{1b}[0m\r\n")
    } else if screen.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        t!("\x1b[33mDer Server meldet sich mit einem anderen Host-Schlüssel als beim letzten Mal. Ist er neu \
         aufgesetzt, unter „Bekannte Hosts“ den alten Eintrag löschen.\x1b[0m\r\n", "\u{1b}[33mThe server presents a different host key than last time. If it was set up anew, delete the old entry under “Known hosts”.\u{1b}[0m\r\n")
    } else if screen.contains("Too many authentication failures") {
        t!("\x1b[33mZu viele Schlüssel angeboten. Im Host einen bestimmten Schlüssel wählen, dann wird nur \
         dieser verwendet.\x1b[0m\r\n", "\u{1b}[33mToo many keys offered. Choose a specific key in the host, then only that one is used.\u{1b}[0m\r\n")
    } else {
        ""
    }
}

/// The terminal's last line is still one of ssh's questions.
fn still_signing_in(screen: &str) -> bool {
    let last = screen.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_lowercase();
    last.is_empty()
        || ["password", "passwort", "kennwort", "passphrase", "(yes/no", "fingerprint"].iter().any(|w| last.contains(w))
}

/// Width of the strip at the terminal's right edge that holds the scroll bar.
const BAR_WIDTH: f32 = 12.0;

/// Where the scroll bar's handle sits. `offset` counts rows back from the live screen
/// (0 = the newest output, `len` = the oldest), so the handle is at the bottom for 0.
struct BarGeometry {
    track: Rect,
    thumb: Rect,
    len: usize,
}

impl BarGeometry {
    /// None while there is no earlier output to go back to.
    fn of(bar: Rect, rows: usize, len: usize, offset: usize) -> Option<BarGeometry> {
        if len == 0 {
            return None;
        }
        let track = bar.shrink2(Vec2::new(3.0, 4.0));
        let share = rows.max(1) as f32 / (rows.max(1) + len) as f32;
        let height = (track.height() * share).max(28.0).min(track.height());
        let travel = track.height() - height;
        let top = track.top() + travel * (1.0 - offset.min(len) as f32 / len as f32);
        let thumb = Rect::from_min_size(Pos2::new(track.left(), top), Vec2::new(track.width(), height));
        Some(BarGeometry { track, thumb, len })
    }

    /// The rows back from the live screen for a handle whose top edge is at `top`.
    fn offset_at(&self, top: f32) -> usize {
        let travel = self.track.height() - self.thumb.height();
        if travel <= 0.0 {
            return 0;
        }
        let down = ((top - self.track.top()) / travel).clamp(0.0, 1.0);
        ((1.0 - down) * self.len as f32).round() as usize
    }
}

#[cfg(test)]
mod scrollbar_tests {
    use super::BarGeometry;
    use eframe::egui::{Pos2, Rect};

    fn bar() -> Rect {
        Rect::from_min_max(Pos2::new(788.0, 0.0), Pos2::new(800.0, 608.0))
    }

    #[test]
    fn no_handle_without_earlier_output() {
        assert!(BarGeometry::of(bar(), 30, 0, 0).is_none());
    }

    #[test]
    fn the_handle_follows_the_view() {
        let live = BarGeometry::of(bar(), 30, 300, 0).unwrap();
        let oldest = BarGeometry::of(bar(), 30, 300, 300).unwrap();
        let middle = BarGeometry::of(bar(), 30, 300, 150).unwrap();
        // Newest output: at the bottom. Oldest: at the top. Its size is the share shown.
        assert!((live.thumb.bottom() - live.track.bottom()).abs() < 0.01);
        assert!((oldest.thumb.top() - oldest.track.top()).abs() < 0.01);
        assert!(middle.thumb.top() > oldest.thumb.top() && middle.thumb.top() < live.thumb.top());
        assert!((live.thumb.height() - 600.0 * 30.0 / 330.0).abs() < 0.01);
    }

    #[test]
    fn dragging_the_handle_gives_the_rows_back() {
        let g = BarGeometry::of(bar(), 30, 300, 120).unwrap();
        // Where it stands is where it is.
        assert_eq!(g.offset_at(g.thumb.top()), 120);
        // All the way up is the oldest row, all the way down (and beyond) the live screen.
        assert_eq!(g.offset_at(-50.0), 300);
        assert_eq!(g.offset_at(g.track.top()), 300);
        assert_eq!(g.offset_at(5000.0), 0);
    }

    /// With very much earlier output the handle stays large enough to take hold of.
    #[test]
    fn the_handle_never_gets_too_small() {
        let g = BarGeometry::of(bar(), 30, 20_000, 0).unwrap();
        assert!(g.thumb.height() >= 28.0);
        assert_eq!(g.offset_at(g.track.top()), 20_000);
    }
}

/// Rows of scrollback for new tabs (set from the settings).
pub static SCROLLBACK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(SCROLLBACK_DEFAULT);
pub const SCROLLBACK_DEFAULT: usize = 5000;
/// Marking copies, a right click pastes (Einstellungen › Terminal).
pub static COPY_PASTE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// What "0 = maximum" means here; more would cost hundreds of MB per tab.
pub const SCROLLBACK_MAX: usize = 20_000;

/// 0 means the maximum, anything else is capped at it.
pub fn scrollback_rows(setting: Option<u32>) -> usize {
    match setting {
        None => SCROLLBACK_DEFAULT,
        Some(0) => SCROLLBACK_MAX,
        Some(n) => (n as usize).min(SCROLLBACK_MAX),
    }
}

fn scrollback() -> usize {
    SCROLLBACK.load(std::sync::atomic::Ordering::Relaxed)
}

fn nz(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v.max(1)).unwrap()
}

/// A terminal's screen, with what has scrolled away.
pub type Screen = Arc<Mutex<vt100::Parser>>;
type Input = Arc<Mutex<Option<Box<dyn Write + Send>>>>;

/// An empty screen of that size.
pub fn new_screen(size: (u16, u16)) -> Screen {
    Arc::new(Mutex::new(vt100::Parser::new(nz(size.0), nz(size.1), scrollback())))
}

/// A program running in a pseudo console, and the screen its output is parsed into. A tab
/// holds one; the batch list holds one per host that nobody sees until it is opened.
pub struct Running {
    pub screen: Screen,
    pub writer: Input,
    master: Option<Box<dyn MasterPty + Send>>,
    child: Option<Box<dyn Child + Send + Sync>>,
    size: (u16, u16),
}

impl Running {
    /// Starts the program on an emptied `screen`; `wake` after each piece of output.
    pub fn open(program: &str, args: &[String], env: &[(String, String)], size: (u16, u16), screen: Screen, wake: impl Fn() + Send + 'static) -> Result<Running, String> {
        *screen.lock().unwrap() = vt100::Parser::new(nz(size.0), nz(size.1), scrollback());
        // The pseudo console and the program are created on a helper thread,
        // away from the window's own thread.
        let (program, args, env) = (program.to_string(), args.to_vec(), env.to_vec());
        let made = std::thread::spawn(move || {
            let pair = native_pty_system()
                .openpty(PtySize { rows: size.0, cols: size.1, pixel_width: 0, pixel_height: 0 })
                .map_err(|e| tf!("Terminal konnte nicht geöffnet werden: {e}", "Terminal could not be opened: {e}"))?;
            let mut cmd = CommandBuilder::new(&program);
            cmd.args(&args);
            if let Some(home) = dirs::home_dir() {
                cmd.cwd(home);
            }
            cmd.env("TERM", "xterm-256color");
            for (k, v) in &env {
                cmd.env(k, v);
            }
            let child = pair
                .slave
                .spawn_command(cmd)
                .map_err(|e| tf!("{program} konnte nicht gestartet werden: {e}", "{program} could not be started: {e}"))?;
            drop(pair.slave);
            Ok::<_, String>((pair.master, child))
        })
        .join()
        .unwrap_or_else(|_| Err(t!("Das Terminal konnte nicht gestartet werden", "The terminal could not be started").into()));
        let (master, child) = made?;
        let reader = master.try_clone_reader();
        let writer = Arc::new(Mutex::new(master.take_writer().ok()));
        if let Ok(mut reader) = reader {
            let parser = screen.clone();
            let writer = writer.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let bytes = &buf[..n];
                            if std::env::var_os("SSHC_TRACE").is_some() {
                                eprintln!("[pty {n}] {:?}", String::from_utf8_lossy(bytes));
                            }
                            let mut p = parser.lock().unwrap();
                            p.process(bytes);
                            // Answer "where is the cursor?"; the Windows console waits for it.
                            if bytes.windows(4).any(|w| w == b"\x1b[6n") {
                                let (r, c) = p.screen().cursor_position();
                                if let Some(w) = writer.lock().unwrap().as_mut() {
                                    // One single write: the console doesn't recognise a reply split in pieces.
                                    let reply = format!("\x1b[{};{}R", r + 1, c + 1);
                                    let res = w.write_all(reply.as_bytes()).and_then(|_| w.flush());
                                    if std::env::var_os("SSHC_TRACE").is_some() {
                                        eprintln!("[dsr reply {r},{c}] {res:?}");
                                    }
                                }
                            }
                            drop(p);
                            wake();
                        }
                    }
                }
                wake();
            });
        }
        Ok(Running { screen, writer, master: Some(master), child: Some(child), size })
    }

    /// Its exit code once it has ended.
    pub fn ended(&mut self) -> Option<u32> {
        let child = self.child.as_mut()?;
        child.try_wait().ok().flatten().map(|s| s.exit_code())
    }
}

impl Drop for Running {
    /// Unless a tab has taken it over, the program goes with it.
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            *self.writer.lock().unwrap() = None;
        }
    }
}

/// Everything written to the screen up to the cursor, the part scrolled away included.
/// A line broken at the right edge is one line again.
pub fn all_text(p: &mut vt100::Parser) -> String {
    joined(&all_rows(p).0)
}

/// The rows up to the cursor, each with whether it goes on in the next one; and how many of
/// them have scrolled away.
fn all_rows(p: &mut vt100::Parser) -> (Vec<(String, bool)>, usize) {
    let s = p.screen_mut();
    let (rows, cols) = (usize::from(s.size().0.get()), s.size().1.get());
    let (row, col) = (usize::from(s.cursor_position().0), usize::from(s.cursor_position().1));
    let (view, len) = (s.scrollback(), s.scrollback_len());
    let mut lines: Vec<(String, bool)> = Vec::new();
    let mut at = 0;
    while at < len {
        s.set_scrollback(len - at);
        let n = rows.min(len - at);
        let part: Vec<String> = s.rows(0, cols).take(n).collect();
        lines.extend(part.into_iter().enumerate().map(|(i, t)| (t, s.row_wrapped(i as u16))));
        at += n;
    }
    s.set_scrollback(0);
    let mut now: Vec<String> = s.rows(0, cols).collect();
    let last = now.iter().rposition(|t| !t.is_empty()).unwrap_or(0).max(row);
    now.truncate(last + 1);
    // The blanks before the cursor belong to a question ("Password: ").
    if last == row {
        let blanks = col.saturating_sub(now[row].chars().count());
        now[row].push_str(&" ".repeat(blanks));
    }
    lines.extend(now.into_iter().enumerate().map(|(i, t)| (t, s.row_wrapped(i as u16))));
    s.set_scrollback(view);
    (lines, len)
}

fn joined(rows: &[(String, bool)]) -> String {
    let mut out = String::new();
    for (i, (t, goes_on)) in rows.iter().enumerate() {
        out.push_str(t);
        if !goes_on && i + 1 < rows.len() {
            out.push('\n');
        }
    }
    out
}

/// The line the cursor stands in, and whether the cursor is behind something in it.
pub fn open_line(p: &mut vt100::Parser) -> Option<String> {
    let s = p.screen();
    let (row, col) = s.cursor_position();
    let text = s.rows(0, s.size().1.get()).nth(usize::from(row)).unwrap_or_default();
    (col > 0 && !text.trim().is_empty()).then(|| text.trim().to_string())
}

/// Writes the screen anew in another size, no line cut off at the new right edge. `before`
/// comes above it, out of the screen: a Windows computer clears that when it signs in, and
/// draws by position. `console`: so does the Windows console on this side; it only knows of
/// what is on the screen, so the rest stays above too. True if there is something above.
fn write_anew(p: &mut vt100::Parser, before: &str, (rows, cols): (u16, u16), console: bool) -> bool {
    // What fills the whole screen draws itself anew.
    if p.screen().alternate_screen() {
        p.screen_mut().set_size(nz(rows), nz(cols));
        return false;
    }
    let modes = p.screen().input_mode_formatted();
    let (had, gone) = all_rows(p);
    let (gone, had) = had.split_at(if console { gone } else { 0 });
    let above: Vec<String> = [before.trim_end().to_string(), joined(gone)].into_iter().filter(|t| !t.is_empty()).collect();
    *p = vt100::Parser::new(nz(rows), nz(cols), scrollback());
    let mut write = |t: &str| p.process(t.replace('\n', "\r\n").as_bytes());
    if !above.is_empty() {
        write(&above.join("\n"));
        write(&"\n".repeat(rows.into()));
        write("\x1b[H");
    }
    write(&joined(had));
    write(&modes);
    !above.is_empty()
}

/// Moves the view up as far as the cursor stays in it, so that what is above the screen can
/// be read together with it. `lowest`: how far down the cursor has been. False when that is
/// over: no room any more, or the screen was cleared or handed to a program.
fn look_above(p: &mut vt100::Parser, lowest: &mut u16) -> bool {
    let s = p.screen_mut();
    if s.hide_cursor() && !s.alternate_screen() {
        // The Windows console is drawing: the cursor is anywhere.
        return true;
    }
    let row = s.cursor_position().0;
    *lowest = row.max(*lowest);
    let room = if s.alternate_screen() || row + 3 < *lowest { 0 } else { s.size().0.get() - 1 - row };
    s.set_scrollback(room.into());
    room > 0
}

impl Session {
    pub fn spawn(
        ctx: &egui::Context,
        title: String,
        host_id: Option<u64>,
        program: String,
        args: Vec<String>,
    ) -> Session {
        Session::spawn_env(ctx, title, host_id, program, args, Vec::new())
    }

    /// Like `spawn`, with extra environment variables for the program.
    pub fn spawn_env(
        ctx: &egui::Context,
        title: String,
        host_id: Option<u64>,
        program: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
    ) -> Session {
        let mut s = Session::window_like(title, host_id);
        s.program = program;
        s.args = args;
        s.env = env;
        s.parser = Arc::new(Mutex::new(vt100::Parser::new(nz(s.size.0), nz(s.size.1), scrollback())));
        s.start(ctx);
        s
    }

    /// A tab with Windows' Remote Desktop control.
    pub fn rdp(title: String, host_id: Option<u64>, tab: crate::rdp_tab::RdpTab) -> Session {
        let mut s = Session::window_like(title, host_id);
        s.rdp = Some(tab);
        s
    }

    /// A tab with a web page of the host.
    pub fn web(title: String, host_id: Option<u64>, tab: crate::web::WebTab) -> Session {
        let mut s = Session::window_like(title, host_id);
        s.web = Some(tab);
        s
    }

    /// A tab with the built-in RustDesk client.
    pub fn rustdesk(title: String, host_id: Option<u64>, tab: crate::rustdesk_tab::RdTab) -> Session {
        let mut s = Session::window_like(title, host_id);
        s.rustdesk = Some(tab);
        s
    }

    /// A tab with the built-in VNC viewer.
    pub fn vnc(title: String, host_id: Option<u64>, viewer: crate::vnc::viewer::Viewer) -> Session {
        let mut s = Session::window_like(title, host_id);
        s.vnc = Some(viewer);
        s
    }

    fn window_like(title: String, host_id: Option<u64>) -> Session {
        let size = (24u16, 80u16);
        Session {
            title,
            host_id,
            program: String::new(),
            args: Vec::new(),
            parser: Arc::new(Mutex::new(vt100::Parser::new(nz(size.0), nz(size.1), 0))),
            writer: Arc::new(Mutex::new(None)),
            master: None,
            child: None,
            exited: false,
            error: None,
            size,
            scroll_accum: 0.0,
            bar_grab: None,
            sel: None,
            mouse_held: None,
            mouse_cell: None,
            opened: std::time::Instant::now(),
            ok_noted: false,
            embed: None,
            vnc: None,
            rustdesk: None,
            rdp: None,
            web: None,
            env: Vec::new(),
            before: None,
            start_shell: false,
            above: None,
        }
    }

    /// A tab that shows another program's window (Remote Desktop) instead of a terminal.
    pub fn window(title: String, host_id: Option<u64>, embed: crate::embed::Embedded) -> Session {
        let mut s = Session::window_like(title, host_id);
        s.embed = Some(embed);
        s
    }

    /// Display-only session with fixed text, used for the screenshot preview.
    pub fn preview(title: String, text: &str) -> Session {
        let parser = Arc::new(Mutex::new(vt100::Parser::new(nz(30), nz(110), 1000)));
        // `SSHC_PREVIEW_SCROLL=<lines>`: that many lines of earlier output above the text,
        // and the view half way up – shows the scroll bar in the preview.
        let earlier = std::env::var("SSHC_PREVIEW_SCROLL").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
        {
            let mut p = parser.lock().unwrap();
            for n in 1..=earlier {
                p.process(format!("Zeile {n} der früheren Ausgabe\r\n").as_bytes());
            }
            p.process(text.replace('\n', "\r\n").as_bytes());
            let len = p.screen().scrollback_len();
            p.screen_mut().set_scrollback(if earlier > 0 { len / 2 } else { 0 });
        }
        let mut s = Session::window_like(title, None);
        s.parser = parser;
        s.size = (30, 110);
        s
    }

    /// Goes on with a program that has been running without a tab (`gather`). `args` are
    /// for connecting again later. `finished`: its command is through and a line end starts
    /// the login shell (`model::run_then_wait`).
    pub fn adopt(title: String, host_id: Option<u64>, program: String, args: Vec<String>, env: Vec<(String, String)>, running: Running, finished: bool) -> Session {
        let mut s = Session::window_like(title, host_id);
        (s.program, s.args, s.env) = (program, args, env);
        crate::askpass::hold(&s.env);
        s.before = Some(String::new());
        s.start_shell = finished;
        s.hold(running);
        s
    }

    /// Shows `text` above everything this session writes.
    pub fn put_before(&mut self, text: String) {
        self.before = Some(text);
    }

    pub fn screen(&self) -> &Screen {
        &self.parser
    }

    fn hold(&mut self, mut r: Running) {
        self.parser = r.screen.clone();
        self.writer = r.writer.clone();
        self.master = r.master.take();
        self.child = r.child.take();
        self.size = r.size;
    }

    pub fn start(&mut self, ctx: &egui::Context) {
        self.exited = false;
        self.error = None;
        crate::askpass::begin(&self.env);
        let ctx = ctx.clone();
        match Running::open(&self.program, &self.args, &self.env, self.size, self.parser.clone(), move || ctx.request_repaint()) {
            Ok(r) => self.hold(r),
            Err(e) => self.fail(e),
        }
    }

    fn fail(&mut self, msg: String) {
        self.parser
            .lock()
            .unwrap()
            .process(format!("\x1b[31m{msg}\x1b[0m\r\n").as_bytes());
        self.error = Some(msg);
        self.exited = true;
    }

    pub fn is_live(&self) -> bool {
        if let Some(e) = &self.embed {
            return e.is_live();
        }
        if let Some(r) = &self.rdp {
            return r.is_live();
        }
        if let Some(w) = &self.web {
            return w.is_live();
        }
        if let Some(r) = &self.rustdesk {
            return r.is_live();
        }
        if let Some(v) = &self.vnc {
            return !matches!(v.status(), crate::vnc::rfb::Status::Closed(_) | crate::vnc::rfb::Status::Error(_));
        }
        self.child.is_some() && !self.exited
    }

    /// Once per tab: the host's id when the session has stood for a few seconds – it is
    /// alive and no longer asking for a password, a passphrase or a host key.
    pub fn settled(&mut self) -> Option<u64> {
        let id = self.host_id?;
        if self.ok_noted || self.opened.elapsed() < std::time::Duration::from_secs(8) || !self.is_live() {
            return None;
        }
        if !self.program.is_empty() && still_signing_in(&self.screen_text()) {
            return None;
        }
        self.ok_noted = true;
        Some(id)
    }

    /// Checks whether the program ended. Returns true the moment it does.
    pub fn poll(&mut self) -> bool {
        if let Some(e) = &mut self.embed {
            return e.poll();
        }
        if self.exited {
            return false;
        }
        if let Some(child) = &mut self.child {
            if let Ok(Some(status)) = child.try_wait() {
                self.exited = true;
                let msg = if status.success() {
                    t!("\r\n\x1b[90m── Sitzung beendet. Enter drücken zum Neuverbinden. ──\x1b[0m\r\n", "\r\n\u{1b}[90m── Session ended. Press Enter to reconnect. ──\u{1b}[0m\r\n").to_string()
                } else {
                    let shown = self.parser.lock().unwrap().screen().contents();
                    tf!(
                        "\r\n\x1b[33m── Verbindung geschlossen (Code {}). Enter drücken zum Neuverbinden. ──\x1b[0m\r\n{}", "\r\n\u{1b}[33m── Connection closed (code {}). Press Enter to reconnect. ──\u{1b}[0m\r\n{}",
                        status.exit_code(),
                        failure_hint(&shown)
                    )
                };
                self.parser.lock().unwrap().process(msg.as_bytes());
                *self.writer.lock().unwrap() = None;
                self.master = None;
                return true;
            }
        }
        false
    }

    pub fn kill(&mut self) {
        if let Some(e) = &mut self.embed {
            e.kill();
        }
        if let Some(c) = &mut self.child {
            let _ = c.kill();
        }
        *self.writer.lock().unwrap() = None;
        self.master = None;
        self.child = None;
        self.exited = true;
    }

    pub fn write(&mut self, bytes: &[u8]) {
        if std::env::var_os("SSHC_TRACE").is_some() {
            eprintln!("[write] {:?}", String::from_utf8_lossy(bytes));
        }
        if let Some(w) = self.writer.lock().unwrap().as_mut() {
            let _ = w.write_all(bytes);
            let _ = w.flush();
        }
        // Typing jumps back to the live screen.
        self.parser.lock().unwrap().screen_mut().set_scrollback(0);
    }

    pub fn send_text(&mut self, text: &str) {
        let bracketed = self.parser.lock().unwrap().screen().bracketed_paste();
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if bracketed {
            self.write(format!("\x1b[200~{text}\x1b[201~").as_bytes());
        } else {
            self.write(text.as_bytes());
        }
    }

    pub(crate) fn resize(&mut self, rows: u16, cols: u16) {
        if rows < 2 || cols < 10 || ((rows, cols) == self.size && self.before.is_none()) {
            return;
        }
        self.size = (rows, cols);
        {
            let mut p = self.parser.lock().unwrap();
            match self.before.take() {
                Some(text) => self.above = write_anew(&mut p, &text, (rows, cols), cfg!(windows)).then_some(0),
                None => p.screen_mut().set_size(nz(rows), nz(cols)),
            }
        }
        if let Some(m) = &self.master {
            let res = m.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
            if std::env::var_os("SSHC_TRACE").is_some() {
                eprintln!("[resize {rows}x{cols}] {res:?}");
            }
        }
        if std::mem::take(&mut self.start_shell) {
            self.write(b"\r");
        }
    }

    /// The marked cells, first before last; None when nothing is marked.
    fn ordered_sel(&self) -> Option<((u16, u16), (u16, u16))> {
        let (a, b) = self.sel?;
        if a == b {
            return None;
        }
        Some(if a <= b { (a, b) } else { (b, a) })
    }

    /// The marked text (empty when nothing is marked).
    pub fn selected_text(&self) -> String {
        match self.ordered_sel() {
            Some((s, e)) => self.parser.lock().unwrap().screen().contents_between(s.0, s.1, e.0, e.1 + 1),
            None => String::new(),
        }
    }

    pub fn screen_text(&self) -> String {
        self.parser.lock().unwrap().screen().contents()
    }

    /// Draws the terminal into the remaining space and handles keyboard input.
    /// Returns true if the person pressed Enter on an ended session (asks to reconnect).
    pub fn ui(&mut self, ui: &mut egui::Ui, font_size: f32, focus: bool) -> bool {
        let font = FontId::monospace(font_size);
        let (cw, ch) = ui.ctx().fonts_mut(|f| (f.glyph_width(&font, 'M'), f.row_height(&font)));
        let avail = ui.available_size();
        let (rect, response) = ui.allocate_exact_size(avail, Sense::click_and_drag());
        let id = response.id;
        if response.clicked() || focus {
            ui.memory_mut(|m| m.request_focus(id));
        }
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            )
        });
        let has_focus = ui.memory(|m| m.has_focus(id));

        let pad = 8.0;
        let cols = (((rect.width() - pad * 2.0 - BAR_WIDTH) / cw).floor() as u16).max(10);
        let rows = (((rect.height() - pad * 2.0) / ch).floor() as u16).max(2);
        if self.master.is_some() {
            self.resize(rows, cols);
        }

        let mut reconnect = false;
        if has_focus {
            reconnect = self.handle_input(ui);
        }

        // Dragging marks text
        // and copies it when the mouse is let go; a right click pastes.
        let origin = rect.min + Vec2::splat(pad);
        let cell_at = |p: Pos2| -> (u16, u16) {
            let c = ((p.x - origin.x) / cw).floor().clamp(0.0, (cols - 1) as f32) as u16;
            let r = ((p.y - origin.y) / ch).floor().clamp(0.0, (rows - 1) as f32) as u16;
            (r, c)
        };
        // A program that asked for the mouse (mc, htop, tmux …) gets the clicks, as in
        // xterm; holding Shift keeps them here for marking and pasting.
        let bar = Rect::from_min_max(Pos2::new(rect.right() - BAR_WIDTH, rect.top()), rect.max);
        let to_program = self.handle_mouse(ui, &response, ch, &cell_at, bar);
        let copy_paste = COPY_PASTE.load(std::sync::atomic::Ordering::Relaxed) && !to_program;
        if to_program {
            self.sel = None;
        } else if !copy_paste {
            self.sel = None;
        } else if response.drag_started_by(egui::PointerButton::Primary) {
            if let Some(p) = response.interact_pointer_pos() {
                let c = cell_at(p);
                self.sel = Some((c, c));
            }
        } else if response.dragged_by(egui::PointerButton::Primary) {
            if let (Some(p), Some((a, _))) = (response.interact_pointer_pos(), self.sel) {
                self.sel = Some((a, cell_at(p)));
            }
        }
        if copy_paste && response.drag_stopped_by(egui::PointerButton::Primary) {
            let text = self.selected_text();
            if !text.trim().is_empty() {
                ui.ctx().copy_text(text);
            }
        } else if response.clicked() {
            self.sel = None;
        }
        if copy_paste && response.secondary_clicked() {
            if let Ok(text) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                if !text.is_empty() && !self.exited {
                    self.send_text(&text);
                }
            }
            ui.memory_mut(|m| m.request_focus(id));
        }

        // The bar at the right edge shows where the view stands in the earlier output;
        // its handle is dragged, a click beside it brings the handle there.
        let bar_response = ui.interact(bar, id.with("scrollbar"), Sense::click_and_drag());
        {
            let mut p = self.parser.lock().unwrap();
            let len = p.screen().scrollback_len();
            let held = bar_response.is_pointer_button_down_on();
            if let (true, Some(g), Some(pos)) = (held, BarGeometry::of(bar, rows as usize, len, p.screen().scrollback()), bar_response.interact_pointer_pos()) {
                let grab = *self.bar_grab.get_or_insert(if g.thumb.contains(pos) { pos.y - g.thumb.top() } else { g.thumb.height() / 2.0 });
                p.screen_mut().set_scrollback(g.offset_at(pos.y - grab));
                self.above = None;
            }
            if !held {
                self.bar_grab = None;
            }
        }

        // Mouse wheel scrolls through earlier output.
        if (response.hovered() && !to_program) || bar_response.hovered() {
            let dy = ui.input(|i| i.smooth_scroll_delta.y);
            if dy != 0.0 {
                self.scroll_accum += dy / ch;
                let lines = self.scroll_accum.trunc() as i64;
                if lines != 0 {
                    self.scroll_accum -= lines as f32;
                    let mut p = self.parser.lock().unwrap();
                    let cur = p.screen().scrollback() as i64;
                    p.screen_mut().set_scrollback((cur + lines).max(0) as usize);
                    self.above = None;
                }
            }
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme::TERM_BG());
        let mut parser = self.parser.lock().unwrap();
        self.above = self.above.and_then(|mut lowest| look_above(&mut parser, &mut lowest).then_some(lowest));
        let screen = parser.screen();
        let (srows, scols) = screen.size();
        let (srows, scols) = (srows.get(), scols.get());
        let above = if self.above.is_some() { screen.scrollback() as u16 } else { 0 };
        let scrolled = screen.scrollback() > 0 && self.above.is_none();
        for r in 0..srows {
            let y = origin.y + r as f32 * ch;
            let mut run = String::new();
            let mut run_start = 0u16;
            let mut run_color = theme::TERM_FG();
            let flush = |run: &mut String, start: u16, color: Color32| {
                if !run.trim().is_empty() {
                    painter.text(
                        Pos2::new(origin.x + start as f32 * cw, y),
                        egui::Align2::LEFT_TOP,
                        run.as_str(),
                        font.clone(),
                        color,
                    );
                }
                run.clear();
            };
            for c in 0..scols {
                let Some(cell) = screen.cell(r, c) else { continue };
                if cell.is_wide_continuation() {
                    continue;
                }
                let (mut fg, mut bg) = (
                    color(cell.fgcolor(), true, cell.bold()),
                    color(cell.bgcolor(), false, false),
                );
                if cell.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                    if bg == Color32::TRANSPARENT {
                        bg = theme::TERM_FG();
                    }
                    if fg == Color32::TRANSPARENT {
                        fg = theme::TERM_BG();
                    }
                }
                if cell.dim() {
                    fg = fg.gamma_multiply(0.6);
                }
                let w = if cell.is_wide() { 2.0 } else { 1.0 };
                if bg != Color32::TRANSPARENT {
                    painter.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(origin.x + c as f32 * cw, y),
                            Vec2::new(cw * w, ch),
                        ),
                        0.0,
                        bg,
                    );
                }
                let text = if cell.has_contents() { cell.contents() } else { " " };
                if fg != run_color || cell.is_wide() || run.is_empty() {
                    flush(&mut run, run_start, run_color);
                    run_start = c;
                    run_color = fg;
                }
                run.push_str(text);
                if cell.is_wide() {
                    flush(&mut run, run_start, run_color);
                    run_start = c + 2;
                }
                if cell.underline() {
                    let yy = y + ch - 2.0;
                    painter.line_segment(
                        [
                            Pos2::new(origin.x + c as f32 * cw, yy),
                            Pos2::new(origin.x + (c as f32 + w) * cw, yy),
                        ],
                        (1.0, fg),
                    );
                }
            }
            flush(&mut run, run_start, run_color);
        }

        // The marked text, row by row.
        if let Some((s, e)) = self.ordered_sel() {
            for r in s.0..=e.0 {
                let c0 = if r == s.0 { s.1 } else { 0 };
                let c1 = if r == e.0 { e.1 } else { scols.saturating_sub(1) };
                let mr = Rect::from_min_size(
                    Pos2::new(origin.x + c0 as f32 * cw, origin.y + r as f32 * ch),
                    Vec2::new((c1.saturating_sub(c0) + 1) as f32 * cw, ch),
                );
                painter.rect_filled(mr, 0.0, theme::ACCENT().gamma_multiply(0.35));
            }
        }

        if !screen.hide_cursor() && !scrolled && !self.exited {
            let (cr, cc) = screen.cursor_position();
            let cr = cr + above;
            let crect = Rect::from_min_size(
                Pos2::new(origin.x + cc as f32 * cw, origin.y + cr as f32 * ch),
                Vec2::new(cw, ch),
            );
            if has_focus {
                painter.rect_filled(crect, 1.0, theme::ACCENT().gamma_multiply(0.75));
                if let Some(cell) = screen.cell(cr, cc) {
                    if cell.has_contents() {
                        painter.text(crect.min, egui::Align2::LEFT_TOP, cell.contents(), font.clone(), theme::TERM_BG());
                    }
                }
            } else {
                painter.rect_stroke(crect, 1.0, (1.0, theme::ACCENT()), egui::StrokeKind::Inside);
            }
        }
        // The scroll bar: a faint track, and the handle once there is earlier output.
        let track = bar.shrink2(Vec2::new(3.0, 4.0));
        painter.rect_filled(track, 3.0, theme::SURFACE_HI().gamma_multiply(0.6));
        if let Some(g) = BarGeometry::of(bar, srows as usize, screen.scrollback_len(), screen.scrollback()) {
            let active = bar_response.hovered() || self.bar_grab.is_some();
            painter.rect_filled(g.thumb, 3.0, if active { theme::ACCENT() } else { theme::TEXT_DIM() });
        }
        if scrolled {
            let label = tf!("↑ {} Zeilen zurück – tippen oder nach unten scrollen", "↑ {} lines back – type or scroll down", screen.scrollback());
            let pos = Pos2::new(rect.right() - 12.0 - BAR_WIDTH, rect.top() + 10.0);
            let g = painter.layout_no_wrap(label, FontId::proportional(12.0), theme::TEXT());
            let bg = Rect::from_min_size(pos - Vec2::new(g.size().x + 10.0, 4.0), g.size() + Vec2::new(16.0, 8.0));
            painter.rect_filled(bg, 6.0, theme::SURFACE_HI());
            painter.galley(bg.min + Vec2::new(8.0, 4.0), g, theme::TEXT());
        }
        reconnect
    }

    /// Passes clicks, drags and the wheel to the program in the terminal when it asked
    /// for them (xterm mouse modes 9, 1000, 1002, 1003; encodings X10, 1005, 1006).
    /// Returns true while the mouse belongs to that program.
    fn handle_mouse(&mut self, ui: &egui::Ui, response: &egui::Response, row_h: f32, cell_at: &dyn Fn(Pos2) -> (u16, u16), bar: Rect) -> bool {
        let (mode, enc, scrolled) = {
            let p = self.parser.lock().unwrap();
            let s = p.screen();
            (s.mouse_protocol_mode(), s.mouse_protocol_encoding(), s.scrollback() > 0)
        };
        let shift = ui.input(|i| i.modifiers.shift);
        if mode == vt100::MouseProtocolMode::None || shift || scrolled || self.exited {
            self.mouse_held = None;
            self.mouse_cell = None;
            return false;
        }
        let over = response.contains_pointer();
        let events = ui.input(|i| i.events.clone());
        let mut out: Vec<u8> = Vec::new();
        for ev in events {
            match ev {
                egui::Event::PointerButton { pos, button, pressed, modifiers } => {
                    let b = match button {
                        egui::PointerButton::Primary => 0u8,
                        egui::PointerButton::Middle => 1,
                        egui::PointerButton::Secondary => 2,
                        _ => continue,
                    };
                    let (r, c) = cell_at(pos);
                    if pressed {
                        if !over || !response.rect.contains(pos) || bar.contains(pos) {
                            continue;
                        }
                        self.mouse_held = Some(b);
                        self.mouse_cell = Some((r, c));
                        out.extend(mouse_report(mode, enc, MouseKind::Press, b, r, c, modifiers.alt, modifiers.ctrl));
                    } else if self.mouse_held == Some(b) {
                        self.mouse_held = None;
                        out.extend(mouse_report(mode, enc, MouseKind::Release, b, r, c, modifiers.alt, modifiers.ctrl));
                    }
                }
                egui::Event::PointerMoved(pos) => {
                    if self.mouse_held.is_none() && !(over && response.rect.contains(pos)) {
                        continue;
                    }
                    let (r, c) = cell_at(pos);
                    if self.mouse_cell == Some((r, c)) {
                        continue;
                    }
                    self.mouse_cell = Some((r, c));
                    let m = ui.input(|i| i.modifiers);
                    // 3 = no button, the way xterm reports plain movement.
                    out.extend(mouse_report(mode, enc, MouseKind::Motion, self.mouse_held.unwrap_or(3), r, c, m.alt, m.ctrl));
                }
                _ => {}
            }
        }
        // The wheel: one report per line, buttons 64 (up) and 65 (down).
        if over {
            let (dy, pos, m) = ui.input(|i| (i.smooth_scroll_delta.y, i.pointer.hover_pos(), i.modifiers));
            if let (true, Some(pos)) = (dy != 0.0 && !bar.contains(pos.unwrap_or_default()), pos) {
                self.scroll_accum += dy / row_h.max(1.0);
                let lines = self.scroll_accum.trunc() as i32;
                self.scroll_accum -= lines as f32;
                let (r, c) = cell_at(pos);
                for _ in 0..lines.unsigned_abs().min(12) {
                    out.extend(mouse_report(mode, enc, MouseKind::Press, if lines > 0 { 64 } else { 65 }, r, c, m.alt, m.ctrl));
                }
            }
        }
        if !out.is_empty() {
            self.write(&out);
        }
        true
    }

    fn handle_input(&mut self, ui: &egui::Ui) -> bool {
        let app_cursor = self.parser.lock().unwrap().screen().application_cursor();
        let events = ui.input(|i| i.events.clone());
        let mut out: Vec<u8> = Vec::new();
        let mut reconnect = false;
        for ev in events {
            match ev {
                egui::Event::Text(t) => out.extend_from_slice(t.as_bytes()),
                egui::Event::Paste(t) => {
                    if !out.is_empty() {
                        self.write(&std::mem::take(&mut out));
                    }
                    self.send_text(&t);
                }
                // Ctrl+Shift+C copies the marked text,
                // Ctrl+Shift+V pastes; plain Ctrl+C stays the interrupt.
                egui::Event::Key { key: Key::C, pressed: true, modifiers, .. }
                    if !cfg!(target_os = "macos") && modifiers.ctrl && modifiers.shift =>
                {
                    let text = self.selected_text();
                    if !text.is_empty() {
                        ui.ctx().copy_text(text);
                    }
                }
                egui::Event::Key { key: Key::V, pressed: true, modifiers, .. }
                    if !cfg!(target_os = "macos") && modifiers.ctrl && modifiers.shift =>
                {
                    if let Ok(text) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                        if !out.is_empty() {
                            self.write(&std::mem::take(&mut out));
                        }
                        self.send_text(&text);
                    }
                }
                egui::Event::Copy if !cfg!(target_os = "macos") => out.push(0x03),
                egui::Event::Cut if !cfg!(target_os = "macos") => out.push(0x18),
                egui::Event::Key { key, pressed: true, modifiers, .. } => {
                    if self.exited && key == Key::Enter {
                        reconnect = true;
                        continue;
                    }
                    if let Some(b) = key_bytes(key, modifiers, app_cursor) {
                        out.extend_from_slice(&b);
                    }
                }
                _ => {}
            }
        }
        if !out.is_empty() && !self.exited {
            self.write(&out);
        }
        reconnect
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        crate::askpass::end(&self.env);
        self.kill();
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum MouseKind {
    Press,
    Release,
    Motion,
}

/// One mouse event as the bytes a program in the terminal expects (xterm "mouse
/// tracking"). `button`: 0 left, 1 middle, 2 right, 3 none (movement without a button),
/// 64/65 wheel up/down. `row`/`col` count from 0. Empty when the mode the program set
/// doesn't want this event, or the old encoding can't express the position.
#[allow(clippy::too_many_arguments)]
pub(crate) fn mouse_report(
    mode: vt100::MouseProtocolMode,
    enc: vt100::MouseProtocolEncoding,
    kind: MouseKind,
    button: u8,
    row: u16,
    col: u16,
    alt: bool,
    ctrl: bool,
) -> Vec<u8> {
    use vt100::{MouseProtocolEncoding as E, MouseProtocolMode as M};
    let wheel = button >= 64;
    let wanted = match (mode, kind) {
        (M::None, _) => false,
        // X10 (mode 9): button presses only.
        (M::Press, k) => k == MouseKind::Press && !wheel,
        (M::PressRelease, k) => k != MouseKind::Motion,
        (M::ButtonMotion, k) => k != MouseKind::Motion || button != 3,
        (M::AnyMotion, _) => true,
    };
    if !wanted {
        return Vec::new();
    }
    let mods = if mode == M::Press { 0 } else { (alt as u8) * 8 + (ctrl as u8) * 16 };
    let motion = if kind == MouseKind::Motion { 32 } else { 0 };
    let (x, y) = (col as u32 + 1, row as u32 + 1);
    match enc {
        E::Sgr => {
            let end = if kind == MouseKind::Release { 'm' } else { 'M' };
            format!("\x1b[<{};{};{}{}", button + motion + mods, x, y, end).into_bytes()
        }
        E::Default | E::Utf8 => {
            // Here a release doesn't say which button: it is "button 3".
            let b = if kind == MouseKind::Release { 3 } else { button };
            let cb = 32 + (b + motion + mods) as u32;
            let mut out = b"\x1b[M".to_vec();
            if enc == E::Utf8 {
                if x + 32 > 2047 || y + 32 > 2047 {
                    return Vec::new();
                }
                let mut buf = [0u8; 4];
                for v in [cb, x + 32, y + 32] {
                    out.extend_from_slice(char::from_u32(v).unwrap_or(' ').encode_utf8(&mut buf).as_bytes());
                }
            } else {
                // One byte per value: positions beyond column/row 223 don't fit.
                if x + 32 > 255 || y + 32 > 255 {
                    return Vec::new();
                }
                out.extend_from_slice(&[cb as u8, (x + 32) as u8, (y + 32) as u8]);
            }
            out
        }
    }
}

fn key_bytes(key: Key, m: egui::Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    let arrow = |c: u8| -> Vec<u8> {
        if m.ctrl {
            vec![0x1b, b'[', b'1', b';', b'5', c]
        } else if app_cursor {
            vec![0x1b, b'O', c]
        } else {
            vec![0x1b, b'[', c]
        }
    };
    let s = |x: &str| Some(x.as_bytes().to_vec());
    match key {
        Key::Enter => s("\r"),
        Key::Backspace => {
            if m.ctrl { Some(vec![0x08]) } else { Some(vec![0x7f]) }
        }
        Key::Tab => {
            if m.shift { s("\x1b[Z") } else { s("\t") }
        }
        Key::Escape => s("\x1b"),
        Key::ArrowUp => Some(arrow(b'A')),
        Key::ArrowDown => Some(arrow(b'B')),
        Key::ArrowRight => Some(arrow(b'C')),
        Key::ArrowLeft => Some(arrow(b'D')),
        Key::Home => s("\x1b[H"),
        Key::End => s("\x1b[F"),
        Key::PageUp => s("\x1b[5~"),
        Key::PageDown => s("\x1b[6~"),
        Key::Insert => s("\x1b[2~"),
        Key::Delete => s("\x1b[3~"),
        Key::F1 => s("\x1bOP"),
        Key::F2 => s("\x1bOQ"),
        Key::F3 => s("\x1bOR"),
        Key::F4 => s("\x1bOS"),
        Key::F5 => s("\x1b[15~"),
        Key::F6 => s("\x1b[17~"),
        Key::F7 => s("\x1b[18~"),
        Key::F8 => s("\x1b[19~"),
        Key::F9 => s("\x1b[20~"),
        Key::F10 => s("\x1b[21~"),
        Key::F11 => s("\x1b[23~"),
        Key::F12 => s("\x1b[24~"),
        // Ctrl+C / X / V also arrive as Copy / Cut / Paste events, handled there.
        Key::C | Key::X | Key::V if m.ctrl && !cfg!(target_os = "macos") => None,
        _ if m.ctrl && !m.alt => {
            let name = key.name();
            let mut chars = name.chars();
            let c = chars.next()?;
            if chars.next().is_none() && c.is_ascii_alphabetic() {
                Some(vec![(c.to_ascii_uppercase() as u8) - b'A' + 1])
            } else {
                match key {
                    Key::OpenBracket => Some(vec![0x1b]),
                    Key::Backslash => Some(vec![0x1c]),
                    Key::CloseBracket => Some(vec![0x1d]),
                    Key::Space => Some(vec![0x00]),
                    _ => None,
                }
            }
        }
        _ => None,
    }
}

fn color(c: vt100::Color, fg: bool, bold: bool) -> Color32 {
    match c {
        vt100::Color::Default => {
            if fg { theme::TERM_FG() } else { Color32::TRANSPARENT }
        }
        vt100::Color::Idx(i) => {
            let i = if fg && bold && i < 8 { i + 8 } else { i };
            idx_color(i)
        }
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
    }
}

fn idx_color(i: u8) -> Color32 {
    const BASE: [(u8, u8, u8); 16] = [
        (0x1d, 0x1f, 0x28),
        (0xf0, 0x6c, 0x75),
        (0x7e, 0xd3, 0x8f),
        (0xf2, 0xc9, 0x6b),
        (0x6c, 0x9e, 0xf8),
        (0xc6, 0x8c, 0xf2),
        (0x5f, 0xd4, 0xd0),
        (0xc8, 0xcd, 0xd8),
        (0x5c, 0x63, 0x70),
        (0xff, 0x85, 0x8d),
        (0x98, 0xe6, 0xa6),
        (0xff, 0xdb, 0x86),
        (0x8a, 0xb4, 0xff),
        (0xd8, 0xa6, 0xff),
        (0x7f, 0xe6, 0xe2),
        (0xf4, 0xf6, 0xfa),
    ];
    match i {
        0..=15 => {
            let (r, g, b) = BASE[i as usize];
            Color32::from_rgb(r, g, b)
        }
        16..=231 => {
            let i = i - 16;
            let lv = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Color32::from_rgb(lv(i / 36), lv((i / 6) % 6), lv(i % 6))
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            Color32::from_rgb(v, v, v)
        }
    }
}

#[cfg(test)]
mod settled_tests {
    use super::still_signing_in;

    #[test]
    fn a_prompt_is_a_session_and_a_question_is_not() {
        assert!(still_signing_in(""));
        assert!(still_signing_in("root@198.51.100.36's password: "));
        assert!(still_signing_in("Are you sure you want to continue connecting (yes/no/[fingerprint])? "));
        assert!(still_signing_in("Enter passphrase for key 'C:/Users/x/.ssh/id_ed25519': "));
        assert!(!still_signing_in("Last login: Tue Nov 17\nroot@server2:~# "));
    }
}

#[cfg(test)]
mod mouse_tests {
    use super::{MouseKind as K, mouse_report};
    use vt100::{MouseProtocolEncoding as E, MouseProtocolMode as M};

    fn modes(seq: &str) -> (M, E) {
        let mut p = vt100::Parser::new(super::nz(24), super::nz(80), 0);
        p.process(seq.as_bytes());
        (p.screen().mouse_protocol_mode(), p.screen().mouse_protocol_encoding())
    }

    #[test]
    fn what_mc_asks_for_is_understood() {
        // Midnight Commander switches on "1000 + 1002 + 1006" and off again on exit.
        assert_eq!(modes("\x1b[?1000h\x1b[?1002h\x1b[?1006h"), (M::ButtonMotion, E::Sgr));
        assert_eq!(modes("\x1b[?1000;1006h"), (M::PressRelease, E::Sgr));
        assert_eq!(modes("\x1b[?1000h\x1b[?1006h\x1b[?1006l\x1b[?1000l"), (M::None, E::Default));
    }

    #[test]
    fn clicks_in_the_sgr_form() {
        // Left click on row 24, column 3 (the "1Help" key of mc): press and release.
        assert_eq!(mouse_report(M::PressRelease, E::Sgr, K::Press, 0, 23, 2, false, false), b"\x1b[<0;3;24M");
        assert_eq!(mouse_report(M::PressRelease, E::Sgr, K::Release, 0, 23, 2, false, false), b"\x1b[<0;3;24m");
        // Right button, with Ctrl; the wheel; a drag with the left button.
        assert_eq!(mouse_report(M::PressRelease, E::Sgr, K::Press, 2, 0, 0, false, true), b"\x1b[<18;1;1M");
        assert_eq!(mouse_report(M::PressRelease, E::Sgr, K::Press, 64, 4, 9, false, false), b"\x1b[<64;10;5M");
        assert_eq!(mouse_report(M::ButtonMotion, E::Sgr, K::Motion, 0, 4, 9, false, false), b"\x1b[<32;10;5M");
        // Far to the right is no problem in this form.
        assert_eq!(mouse_report(M::PressRelease, E::Sgr, K::Press, 0, 0, 299, false, false), b"\x1b[<0;300;1M");
    }

    #[test]
    fn clicks_in_the_old_form() {
        assert_eq!(mouse_report(M::PressRelease, E::Default, K::Press, 0, 0, 0, false, false), b"\x1b[M !!");
        // A release is "button 3" there.
        assert_eq!(mouse_report(M::PressRelease, E::Default, K::Release, 0, 1, 2, false, false), b"\x1b[M##\"");
        // Beyond column 223 one byte isn't enough: nothing is sent rather than nonsense.
        assert!(mouse_report(M::PressRelease, E::Default, K::Press, 0, 0, 230, false, false).is_empty());
        assert_eq!(mouse_report(M::PressRelease, E::Utf8, K::Press, 0, 0, 230, false, false), "\x1b[M \u{107}!".as_bytes());
    }

    #[test]
    fn only_what_the_mode_wants() {
        // No mouse mode: nothing. X10: presses only. 1000: no movement. 1002: movement with a button.
        assert!(mouse_report(M::None, E::Sgr, K::Press, 0, 0, 0, false, false).is_empty());
        assert!(mouse_report(M::Press, E::Default, K::Release, 0, 0, 0, false, false).is_empty());
        assert!(mouse_report(M::Press, E::Default, K::Press, 64, 0, 0, false, false).is_empty());
        assert!(mouse_report(M::PressRelease, E::Sgr, K::Motion, 0, 0, 0, false, false).is_empty());
        assert!(mouse_report(M::ButtonMotion, E::Sgr, K::Motion, 3, 0, 0, false, false).is_empty());
        assert_eq!(mouse_report(M::AnyMotion, E::Sgr, K::Motion, 3, 0, 0, false, false), b"\x1b[<35;1;1M");
    }
}

/// The whole way: a program in the pseudo console asks for the mouse, our terminal
/// notices, sends a click, and the program receives it. Runs only with RC_PTY_TEST=1
/// (needs python on the PATH; the second test needs WSL with tmux).
#[cfg(all(test, windows))]
mod mouse_pty_tests {
    use super::{MouseKind as K, Session, mouse_report};
    use std::time::{Duration, Instant};

    fn wait(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "Zeit abgelaufen: {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn modes(s: &Session) -> (vt100::MouseProtocolMode, vt100::MouseProtocolEncoding) {
        let p = s.parser.lock().unwrap();
        (p.screen().mouse_protocol_mode(), p.screen().mouse_protocol_encoding())
    }

    /// A console program that reads its input raw, as ssh.exe does.
    #[test]
    fn a_click_reaches_a_console_program() {
        if std::env::var_os("RC_PTY_TEST").is_none() {
            return;
        }
        let script = r#"
import ctypes, os, sys
k = ctypes.windll.kernel32
k.SetConsoleMode(k.GetStdHandle(-10), 0x200)
k.SetConsoleMode(k.GetStdHandle(-11), 0x1 | 0x4)
sys.stdout.write("\x1b[?1000h\x1b[?1006h"); sys.stdout.flush()
buf = b""
while not (b"<" in buf and buf[-1:] in (b"M", b"m")):
    buf += os.read(0, 1)
sys.stdout.write("\x1b[?1006l\x1b[?1000l GOT " + buf[buf.index(b"<"):].decode() + " END\r\n"); sys.stdout.flush()
import time; time.sleep(1)
"#;
        let ctx = eframe::egui::Context::default();
        let mut s = Session::spawn(&ctx, "Maus".into(), None, "python".into(), vec!["-c".into(), script.into()]);
        assert!(s.error.is_none(), "{:?}", s.error);
        wait("das Programm verlangt die Maus", || modes(&s).0 != vt100::MouseProtocolMode::None);
        wait("SGR-Form", || modes(&s).1 == vt100::MouseProtocolEncoding::Sgr);
        let (m, e) = modes(&s);
        s.write(&mouse_report(m, e, K::Press, 0, 23, 2, false, false));
        wait("der Klick kommt an", || s.screen_text().contains("END"));
        let text = s.screen_text();
        assert!(text.contains("GOT <0;3;24M END"), "{text}");
        // The program switched the mouse off again: clicks stay with us from now on.
        wait("Maus wieder aus", || modes(&s).0 == vt100::MouseProtocolMode::None);
    }

    /// A real full-screen program on Linux: a click into the other half of tmux makes
    /// that half the active one.
    #[test]
    fn a_click_moves_tmux_to_the_other_pane() {
        if std::env::var_os("RC_PTY_TEST").is_none() {
            return;
        }
        let tmux = |args: &[&str]| -> String {
            let out = std::process::Command::new("wsl.exe").args(["-d", "Ubuntu", "--", "tmux", "-L", "rcmaus"]).args(args).output();
            out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
        };
        tmux(&["kill-server"]);
        let ctx = eframe::egui::Context::default();
        let args = ["-d", "Ubuntu", "--", "tmux", "-L", "rcmaus", "-f", "/dev/null", "new-session", "\\;", "set", "-g", "mouse", "on", "\\;", "split-window", "-h", "\\;", "select-pane", "-t", "0"];
        let mut s = Session::spawn(&ctx, "tmux".into(), None, "wsl.exe".into(), args.iter().map(|a| a.to_string()).collect());
        assert!(s.error.is_none(), "{:?}", s.error);
        wait("tmux verlangt die Maus", || modes(&s).0 != vt100::MouseProtocolMode::None);
        wait("linke Hälfte aktiv", || tmux(&["display-message", "-p", "'#{pane_index}'"]) == "0");
        let (m, e) = modes(&s);
        // Row 6, column 61: inside the right half of an 80-column screen.
        s.write(&mouse_report(m, e, K::Press, 0, 5, 60, false, false));
        s.write(&mouse_report(m, e, K::Release, 0, 5, 60, false, false));
        wait("rechte Hälfte aktiv", || tmux(&["display-message", "-p", "'#{pane_index}'"]) == "1");
        tmux(&["kill-server"]);
    }
}

#[cfg(test)]
mod scrollback_tests {
    use super::{SCROLLBACK_DEFAULT, SCROLLBACK_MAX, scrollback_rows};

    #[test]
    fn zero_scrollback_means_maximum() {
        assert_eq!(scrollback_rows(None), SCROLLBACK_DEFAULT);
        assert_eq!(scrollback_rows(Some(0)), SCROLLBACK_MAX);
        assert_eq!(scrollback_rows(Some(800)), 800);
        assert_eq!(scrollback_rows(Some(1_000_000)), SCROLLBACK_MAX);
    }
}

#[cfg(test)]
mod carry_tests {
    use super::*;

    fn screen(rows: u16, cols: u16) -> vt100::Parser {
        vt100::Parser::new(nz(rows), nz(cols), 1000)
    }

    /// Text and blanks survive any change of the width, scrolled away or not.
    #[test]
    fn a_new_size_cuts_nothing_off() {
        let lines: Vec<String> = (0..50).map(|n| format!("{n} {} ende{n}", "x".repeat(130))).collect();
        let mut p = screen(20, 120);
        p.process(lines.join("\r\n").as_bytes());
        p.process(b"\r\n\r\nPassword: ");
        let text = format!("{}\n\nPassword: ", lines.join("\n"));
        assert_eq!(all_text(&mut p), text);
        for size in [(10, 40), (30, 100), (60, 200)] {
            assert!(!write_anew(&mut p, "", size, false));
            assert_eq!(all_text(&mut p), text, "{size:?}");
        }
        assert_eq!(open_line(&mut p).as_deref(), Some("Password:"));
        // With the Windows console: what was on its screen is on the new one, from the top,
        // so that it draws over the same; the rest is above.
        let mut p = screen(20, 160);
        p.process((0..50).map(|n| format!("zeile {n}")).collect::<Vec<_>>().join("\r\n").as_bytes());
        assert!(write_anew(&mut p, "", (30, 100), true));
        assert!(p.screen().contents().starts_with("zeile 30\n") && p.screen().cursor_position().0 == 19);
        assert_eq!(all_text(&mut p).lines().filter(|l| l.starts_with("zeile ")).count(), 50);
        assert!(look_above(&mut p, &mut 0) && p.screen().contents().starts_with("zeile 20\n"));
    }

    /// A Windows computer clears the screen when it signs in: the old text stays, and is
    /// seen above the new prompt until there is no room for it.
    #[test]
    fn what_was_before_outlives_a_cleared_screen() {
        let mut p = screen(24, 80);
        write_anew(&mut p, "alt eins\nalt zwei\n", (8, 40), false);
        p.process(b"\x1b[2J\x1b[H\x1b[?25hC:\\>");
        assert_eq!(all_text(&mut p), "alt eins\nalt zwei\nC:\\>");
        let mut lowest = 0;
        assert!(look_above(&mut p, &mut lowest));
        assert_eq!(p.screen().contents(), "alt eins\nalt zwei\nC:\\>");
        for n in 0..6 {
            p.process(format!("\r\n{n}").as_bytes());
            assert!(look_above(&mut p, &mut lowest));
            assert!(p.screen().contents().ends_with(&n.to_string()), "the cursor stays in view");
        }
        p.process(b"\r\n6");
        assert!(!look_above(&mut p, &mut lowest) && p.screen().scrollback() == 0);
        // Cleared by hand: the old text doesn't come back into view.
        let mut p = screen(24, 80);
        write_anew(&mut p, "alt", (8, 40), false);
        p.process(b"1\r\n2\r\n3\r\n4\r\n5");
        assert!(look_above(&mut p, &mut { 0 }));
        let mut lowest = 4;
        p.process(b"\x1b[2J\x1b[H$ ");
        assert!(!look_above(&mut p, &mut lowest) && !p.screen().contents().contains("alt"));
    }
}
