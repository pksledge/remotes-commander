//! rdkern – rd_core behind a C interface, for the iPhone/iPad app.
//!
//! One session = one connection to a RustDesk peer through the relay. The app starts
//! it, asks for its status a few times a second, hands over a password or a 2FA code
//! when asked, copies the newest picture and sends mouse and keys. Everything that
//! blocks runs on threads of this library; no call here waits for the network.
//!
//! The same steps as the Windows/Mac app takes in `src/rustdesk_tab.rs`.

pub mod kdf;
pub mod rdp;

use std::ffi::{c_char, CStr};
use std::sync::mpsc::channel;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use rd_core::messages::ConnType;
use rd_core::options::SessionOptions;
use rd_core::remote::{self, Button, ControlKey, Controller, LoginOutcome, MouseKind, Pending2fa, PeerInfo, RemoteEvent, TrustToken};
use rd_core::rendezvous::PEER_HELLO_WAIT;
use rd_core::vpx::Picture;
use rd_core::{Config, RelayLink};

/// Where a session stands. The numbers are part of the C interface (rdkern.h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Status {
    Connecting = 0,
    NeedPassword = 1,
    Need2fa = 2,
    /// The last 2FA code was wrong; the peer waits for another one.
    Need2faAgain = 3,
    Connected = 4,
    Failed = 5,
    /// Was connected, then the link ended.
    Closed = 6,
}

/// Lets a thread sleep until there is a newer picture than the one it has, instead of
/// asking again and again. Closing wakes everyone for good.
#[derive(Default)]
pub struct Bell {
    state: Mutex<(u64, bool)>,
    rung: Condvar,
}

impl Bell {
    /// There is picture number `generation` now.
    pub fn ring(&self, generation: u64) {
        self.state.lock().unwrap().0 = generation;
        self.rung.notify_all();
    }

    /// Nothing more will come.
    pub fn close(&self) {
        self.state.lock().unwrap().1 = true;
        self.rung.notify_all();
    }

    /// Waits until the picture's number is above `after`, the session ended or the time
    /// is up; returns the number as it is then.
    pub fn wait(&self, after: u64, timeout: Duration) -> u64 {
        let guard = self.state.lock().unwrap();
        let (guard, _) = self.rung.wait_timeout_while(guard, timeout, |s| s.0 <= after && !s.1).unwrap();
        guard.0
    }
}

#[derive(Default)]
struct Shared {
    /// Rings with every new picture, see `rdk_frame_wait`.
    bell: Arc<Bell>,
    status: Option<Status>,
    /// The step being taken, why it failed or why it ended.
    text: String,
    pending: Option<(Box<RelayLink>, (String, String))>,
    pending_2fa: Option<Box<Pending2fa>>,
    /// The peer's identity checked out and the link is encrypted; None until it answered.
    secured: Option<bool>,
    /// It isn't, and the password (if there is one) waits until the app says to go on.
    unproven: Option<(Box<RelayLink>, (String, String), String)>,
    ctl: Option<Controller>,
    info: Option<PeerInfo>,
    /// Where the shown display sits among the peer's displays, and its size.
    display: (i32, i32, i32, i32),
    frame: Option<Picture>,
    generation: u64,
    stats: String,
    notice: String,
    /// Text the peer put on its clipboard, until the app fetched it.
    clipboard: Option<String>,
    /// What the peer handed over so this device is let in without the 2FA code next
    /// time, until the app fetched it to keep it.
    trust: Option<String>,
}

pub struct Session {
    shared: Arc<Mutex<Shared>>,
    name: String,
    hwid: Vec<u8>,
    opts: SessionOptions,
    /// The trust token the app kept for this peer from an earlier login.
    kept: Option<TrustToken>,
}

fn set(shared: &Arc<Mutex<Shared>>, status: Status, text: impl Into<String>) {
    let mut s = shared.lock().unwrap();
    // A session the app closed stays closed, whatever a thread still reports.
    if s.status == Some(Status::Closed) && status != Status::Closed {
        return;
    }
    s.status = Some(status);
    s.text = text.into();
}

impl Session {
    /// Starts reaching `peer`. With a password it signs in straight away, without one
    /// it stops at `NeedPassword`.
    pub fn start(cfg: Config, peer: String, password: String, name: String, hwid: Vec<u8>, kept: Option<TrustToken>) -> Session {
        let mut opts = SessionOptions::default();
        // The app decides the picture size; the peer sends it unscaled.
        opts.set("view_style", "original");
        let session = Session { shared: Arc::new(Mutex::new(Shared::default())), name, hwid, opts, kept: kept.clone() };
        set(&session.shared, Status::Connecting, "Verbindet …");
        let (shared, opts, name, hwid) = (session.shared.clone(), session.opts.clone(), session.name.clone(), session.hwid.clone());
        std::thread::spawn(move || {
            let steps = shared.clone();
            let mut log = move |line: String| set(&steps, Status::Connecting, line);
            let res = rd_core::connect_relay(&cfg, &peer, ConnType::Default, &mut log).and_then(|mut link| {
                log("Gegenstelle erreicht, warte auf Antwort …".into());
                link.await_peer(PEER_HELLO_WAIT).map(|h| (link, h))
            });
            if let Ok((_, hello)) = &res {
                shared.lock().unwrap().secured = Some(hello.verified && hello.encrypted);
            }
            match res {
                Err(f) => set(&shared, Status::Failed, f.text()),
                Ok((link, hello)) => match hello.login_challenge {
                    None => set(&shared, Status::Failed, "Die Gegenstelle hat keine Anmeldung angeboten"),
                    Some(ch) if !(hello.verified && hello.encrypted) => {
                        let mut s = shared.lock().unwrap();
                        if s.status != Some(Status::Closed) {
                            s.unproven = Some((Box::new(link), ch, password));
                        }
                    }
                    Some(ch) if password.is_empty() => {
                        let mut s = shared.lock().unwrap();
                        if s.status != Some(Status::Closed) {
                            s.pending = Some((Box::new(link), ch));
                            s.status = Some(Status::NeedPassword);
                            s.text = "Passwort der Gegenstelle".into();
                        }
                    }
                    Some(ch) => login(link, ch, password, opts, name, hwid, kept, shared),
                },
            }
        });
        session
    }

    pub fn status(&self) -> (Status, String) {
        let s = self.shared.lock().unwrap();
        (s.status.unwrap_or(Status::Connecting), s.text.clone())
    }

    /// Goes on although the peer could not be checked.
    pub fn go_on(&self) {
        let mut s = self.shared.lock().unwrap();
        let Some((link, ch, password)) = s.unproven.take() else { return };
        if password.is_empty() {
            s.pending = Some((link, ch));
            s.status = Some(Status::NeedPassword);
            s.text = "Passwort der Gegenstelle".into();
            return;
        }
        drop(s);
        let (opts, name, hwid, kept, shared) = (self.opts.clone(), self.name.clone(), self.hwid.clone(), self.kept.clone(), self.shared.clone());
        std::thread::spawn(move || login(*link, ch, password, opts, name, hwid, kept, shared));
    }

    /// The password the app asked the person for.
    pub fn submit_password(&self, password: String) {
        let Some((link, ch)) = self.shared.lock().unwrap().pending.take() else { return };
        set(&self.shared, Status::Connecting, "Anmeldung …");
        let (opts, name, hwid, kept, shared) = (self.opts.clone(), self.name.clone(), self.hwid.clone(), self.kept.clone(), self.shared.clone());
        std::thread::spawn(move || login(*link, ch, password, opts, name, hwid, kept, shared));
    }

    /// The code from the authenticator app; `trust`: the peer skips it for this device from now on.
    pub fn submit_code(&self, code: String, trust: bool) {
        let Some(p) = self.shared.lock().unwrap().pending_2fa.take() else { return };
        set(&self.shared, Status::Connecting, "Code wird geprüft …");
        let shared = self.shared.clone();
        std::thread::spawn(move || outcome(p.submit(&code, trust), shared));
    }

    fn ctl(&self) -> Option<Controller> {
        self.shared.lock().unwrap().ctl.clone()
    }

    /// Ends the session; threads still running notice the closed link and stop.
    pub fn close(&self) {
        let ctl = {
            let mut s = self.shared.lock().unwrap();
            s.status = Some(Status::Closed);
            s.text = "Getrennt".into();
            s.unproven = None;
            s.pending = None;
            s.pending_2fa = None;
            s.frame = None;
            s.bell.close();
            s.ctl.take()
        };
        if let Some(c) = ctl {
            c.close();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn login(
    link: RelayLink,
    ch: (String, String),
    password: String,
    opts: SessionOptions,
    name: String,
    hwid: Vec<u8>,
    kept: Option<TrustToken>,
    shared: Arc<Mutex<Shared>>,
) {
    set(&shared, Status::Connecting, "Anmeldung …");
    outcome(remote::login(link, &ch, &password, &opts, &name, &hwid, kept.as_ref(), false), shared);
}

/// Takes a login's result; a running session keeps this thread until the link ends.
fn outcome(r: Result<LoginOutcome, rd_core::Failure>, shared: Arc<Mutex<Shared>>) {
    match r {
        Ok(LoginOutcome::Ok(info, reader, ctl, token)) => {
            let (tx, rx) = channel();
            {
                let mut s = shared.lock().unwrap();
                // Kept even if the app closed meanwhile: the peer trusts this device now.
                if let Some(t) = token {
                    s.trust = Some(t.text());
                }
                if s.status == Some(Status::Closed) {
                    ctl.close();
                    return;
                }
                let d = info.display();
                s.display = (d.x, d.y, d.width, d.height);
                s.info = Some(info);
                s.ctl = Some(ctl.clone());
                s.status = Some(Status::Connected);
                s.text = String::new();
            }
            let sink = shared.clone();
            std::thread::spawn(move || {
                for ev in rx {
                    apply(&sink, ev);
                }
            });
            remote::run(reader, ctl, tx, || {});
        }
        Ok(LoginOutcome::Need2fa(p, wrong)) => {
            let mut s = shared.lock().unwrap();
            if s.status != Some(Status::Closed) {
                s.pending_2fa = Some(Box::new(p));
                s.status = Some(if wrong { Status::Need2faAgain } else { Status::Need2fa });
                s.text = "Code der Zwei-Faktor-Anmeldung".into();
            }
        }
        // The peer closes the link after a wrong password; the next try starts over.
        Err(rd_core::Failure::WrongPassword) => set(&shared, Status::Failed, "Falsches Passwort – im Host das RustDesk-Passwort prüfen und neu verbinden"),
        Err(f) => set(&shared, Status::Failed, f.text()),
    }
}

fn apply(shared: &Arc<Mutex<Shared>>, ev: RemoteEvent) {
    let mut s = shared.lock().unwrap();
    match ev {
        RemoteEvent::Frame(p) => {
            s.frame = Some(p);
            s.generation += 1;
            s.bell.ring(s.generation);
        }
        RemoteEvent::Clipboard(t) => s.clipboard = Some(t),
        RemoteEvent::Display(d) => s.display = (d.x, d.y, d.width, d.height),
        RemoteEvent::Stats(codec, fps) => s.stats = format!("{codec} · {fps:.0} Bilder/s"),
        RemoteEvent::Notice(n) => s.notice = n,
        RemoteEvent::Closed(why) => {
            if s.status != Some(Status::Closed) {
                s.status = Some(Status::Closed);
                s.text = why;
            }
            s.bell.close();
            s.ctl = None;
        }
        // The pointer is drawn by the peer into the picture for a touch screen's purposes.
        RemoteEvent::Cursor(_) | RemoteEvent::CursorId(_) | RemoteEvent::CursorPos(..) | RemoteEvent::Chat(_) => {}
    }
}

/// RustDesk's number for a special key, if it is one this client sends.
pub fn control_key(n: i32) -> Option<ControlKey> {
    use ControlKey::*;
    Some(match n {
        1 => Alt,
        2 => Backspace,
        3 => CapsLock,
        4 => Control,
        5 => Delete,
        6 => DownArrow,
        7 => End,
        8 => Escape,
        9 => F1,
        10 => F2,
        11 => F3,
        12 => F4,
        13 => F5,
        14 => F6,
        15 => F7,
        16 => F8,
        17 => F9,
        18 => F10,
        19 => F11,
        20 => F12,
        21 => Home,
        22 => LeftArrow,
        23 => Meta,
        25 => PageDown,
        26 => PageUp,
        27 => Return,
        28 => RightArrow,
        29 => Shift,
        30 => Space,
        31 => Tab,
        32 => UpArrow,
        58 => Insert,
        _ => return None,
    })
}

/// The modifier keys in a bit mask: 1 Shift, 2 Control, 4 Alt, 8 Meta (Windows/Command).
pub fn modifiers(mask: i32) -> Vec<ControlKey> {
    let mut v = Vec::new();
    if mask & 1 != 0 {
        v.push(ControlKey::Shift);
    }
    if mask & 2 != 0 {
        v.push(ControlKey::Control);
    }
    if mask & 4 != 0 {
        v.push(ControlKey::Alt);
    }
    if mask & 8 != 0 {
        v.push(ControlKey::Meta);
    }
    v
}

// ───────────────────────────────────────────────────────────── the C interface

/// Text from the app; a null pointer or broken UTF-8 reads as empty.
unsafe fn text(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(p) }.to_str().unwrap_or("").to_string()
}

/// Copies `s` into the app's buffer, cut at a character border and closed with a zero.
/// Returns the bytes written without the zero.
unsafe fn put(s: &str, buf: *mut c_char, cap: i32) -> i32 {
    if buf.is_null() || cap <= 0 {
        return 0;
    }
    let mut n = s.len().min(cap as usize - 1);
    while n > 0 && !s.is_char_boundary(n) {
        n -= 1;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(s.as_ptr(), buf as *mut u8, n);
        *buf.add(n) = 0;
    }
    n as i32
}

unsafe fn session<'a>(p: *const Session) -> Option<&'a Session> {
    unsafe { p.as_ref() }
}

/// Whether this build can show the picture (the video decoder is linked in).
#[no_mangle]
pub extern "C" fn rdk_has_video() -> bool {
    rd_core::vpx::available()
}

/// Starts a session. `rendezvous`, `relay` and `key` are the server settings (empty
/// rendezvous: RustDesk's public servers with `key`), `peer` the peer's ID or address,
/// `password` may be empty, `name` is shown to the peer, `hwid` (`hwid_len` bytes)
/// identifies this device for the 2FA trust of peers before 1.5.1, `trust` is what
/// `rdk_trust_take` gave after an earlier login to this peer (empty = nothing kept).
/// Free with `rdk_free`.
///
/// # Safety
/// The pointers must be null or valid zero-terminated strings; `hwid` must point at
/// `hwid_len` bytes or be null.
#[no_mangle]
pub unsafe extern "C" fn rdk_start(
    rendezvous: *const c_char,
    relay: *const c_char,
    key: *const c_char,
    peer: *const c_char,
    password: *const c_char,
    name: *const c_char,
    hwid: *const u8,
    hwid_len: i32,
    trust: *const c_char,
) -> *mut Session {
    use rd_core::config::{OPT_CUSTOM_RENDEZVOUS, OPT_KEY, OPT_RELAY};
    let (rendezvous, relay, key) = unsafe { (text(rendezvous), text(relay), text(key)) };
    let mut cfg = Config::default();
    if !rendezvous.trim().is_empty() {
        cfg.set(OPT_CUSTOM_RENDEZVOUS, rendezvous.trim());
    }
    if !relay.trim().is_empty() {
        cfg.set(OPT_RELAY, relay.trim());
    }
    if !key.trim().is_empty() {
        cfg.set(OPT_KEY, key.trim());
    }
    let hwid = if hwid.is_null() || hwid_len <= 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(hwid, hwid_len as usize) }.to_vec() };
    let name = unsafe { text(name) };
    let name = if name.trim().is_empty() { "Remotes! Commander".to_string() } else { name };
    // An iPhone/iPad puts blue-green-red on screen as it is; red-green-blue it would
    // have to convert once more, picture by picture.
    rd_core::vpx::set_bgra(true);
    let kept = TrustToken::parse(&unsafe { text(trust) });
    let s = Session::start(cfg, unsafe { text(peer) }.trim().to_string(), unsafe { text(password) }, name, hwid, kept);
    Box::into_raw(Box::new(s))
}

/// The status (see rdkern.h) and its text, copied into `buf`.
///
/// # Safety
/// `s` must come from `rdk_start` and not be freed; `buf` must hold `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn rdk_status(s: *const Session, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { session(s) }) else { return Status::Failed as i32 };
    let (status, text) = s.status();
    unsafe { put(&text, buf, cap) };
    status as i32
}

/// See rdkern.h: 0 not known yet, 1 verified and encrypted, 2 not and waiting for
/// `rdk_go_on`, 3 not.
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_secured(s: *const Session) -> i32 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    let sh = s.shared.lock().unwrap();
    match (sh.secured, sh.unproven.is_some()) {
        (_, true) => 2,
        (None, _) => 0,
        (Some(true), _) => 1,
        (Some(false), _) => 3,
    }
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_go_on(s: *const Session) {
    if let Some(s) = unsafe { session(s) } {
        s.go_on();
    }
}

/// # Safety
/// As `rdk_status`; `password` a zero-terminated string.
#[no_mangle]
pub unsafe extern "C" fn rdk_password(s: *const Session, password: *const c_char) {
    if let Some(s) = unsafe { session(s) } {
        s.submit_password(unsafe { text(password) });
    }
}

/// # Safety
/// As `rdk_status`; `code` a zero-terminated string.
#[no_mangle]
pub unsafe extern "C" fn rdk_code(s: *const Session, code: *const c_char, trust: bool) {
    if let Some(s) = unsafe { session(s) } {
        s.submit_code(unsafe { text(code) }, trust);
    }
}

/// The newest picture's number (it grows with every picture; 0 = none yet) and size.
///
/// # Safety
/// As `rdk_status`; `width` and `height` must be valid or null.
#[no_mangle]
pub unsafe extern "C" fn rdk_frame_info(s: *const Session, width: *mut i32, height: *mut i32) -> u64 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    let sh = s.shared.lock().unwrap();
    let (w, h) = sh.frame.as_ref().map(|f| (f.width as i32, f.height as i32)).unwrap_or((0, 0));
    unsafe {
        if !width.is_null() {
            *width = w;
        }
        if !height.is_null() {
            *height = h;
        }
    }
    sh.generation
}

/// Waits until there is a newer picture than number `after`, the session ended or
/// `timeout_ms` passed; returns the newest picture's number as it is then. Meant for a
/// thread of its own that shows the pictures – never for the main thread.
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_frame_wait(s: *const Session, after: u64, timeout_ms: i32) -> u64 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    let bell = s.shared.lock().unwrap().bell.clone();
    bell.wait(after, Duration::from_millis(timeout_ms.clamp(0, 5000) as u64))
}

/// A session that needs no peer: it shows a moving test pattern of that size at that
/// rate, made the way a real picture is (colour conversion included). For trying the
/// display in the simulator. Free with `rdk_free`.
#[no_mangle]
pub extern "C" fn rdk_start_pattern(width: i32, height: i32, fps: i32) -> *mut Session {
    rd_core::vpx::set_bgra(true);
    let (w, h) = (width.clamp(16, 7680) as usize & !1, height.clamp(16, 4320) as usize & !1);
    let pause = Duration::from_secs_f64(1.0 / f64::from(fps.clamp(1, 120)));
    let session = Session { shared: Arc::new(Mutex::new(Shared::default())), name: String::new(), hwid: Vec::new(), opts: SessionOptions::default(), kept: None };
    {
        let mut s = session.shared.lock().unwrap();
        s.status = Some(Status::Connected);
        s.display = (0, 0, w as i32, h as i32);
    }
    let shared = session.shared.clone();
    std::thread::spawn(move || {
        let (cw, ch) = (w / 2, h / 2);
        let (mut y, mut u, mut v) = (vec![0u8; w * h], vec![128u8; cw * ch], vec![128u8; cw * ch]);
        let (mut n, mut shown, mut since) = (0usize, 0u32, std::time::Instant::now());
        loop {
            let started = std::time::Instant::now();
            if shared.lock().unwrap().status == Some(Status::Closed) {
                return;
            }
            // Stripes that wander, so a picture that stands still or tears is seen.
            for (row, line) in y.chunks_mut(w).enumerate() {
                for (col, px) in line.iter_mut().enumerate() {
                    *px = 16 + (((col + n * 8) / 32 + row / 64) % 2 * 180 + (col * 40 / w)) as u8;
                }
            }
            for (i, (cu, cv)) in u.iter_mut().zip(v.iter_mut()).enumerate() {
                *cu = (64 + (i % cw) * 128 / cw) as u8;
                *cv = (64 + (i / cw) * 128 / ch) as u8;
            }
            let planes = rd_core::vpx::Planes { y: &y, u: &u, v: &v, y_stride: w, c_stride: cw, width: w, height: h, x_shift: 1, y_shift: 1 };
            let mut rgba = vec![0u8; w * h * 4];
            rd_core::vpx::convert(&planes, &mut rgba, true);
            apply(&shared, RemoteEvent::Frame(Picture { width: w, height: h, rgba }));
            n += 1;
            shown += 1;
            if since.elapsed() >= Duration::from_secs(1) {
                apply(&shared, RemoteEvent::Stats("Muster", shown as f32 / since.elapsed().as_secs_f32()));
                shown = 0;
                since = std::time::Instant::now();
            }
            std::thread::sleep(pause.saturating_sub(started.elapsed()));
        }
    });
    Box::into_raw(Box::new(session))
}

/// Copies the newest picture (4 bytes a pixel: blue, green, red, 255; row by row) into
/// `dst`. Returns its number, or 0 when there is none or `cap` is too small.
///
/// # Safety
/// As `rdk_status`; `dst` must hold `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn rdk_frame_copy(s: *const Session, dst: *mut u8, cap: i32) -> u64 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    let sh = s.shared.lock().unwrap();
    let Some(f) = sh.frame.as_ref() else { return 0 };
    if dst.is_null() || (cap as usize) < f.rgba.len() {
        return 0;
    }
    unsafe { std::ptr::copy_nonoverlapping(f.rgba.as_ptr(), dst, f.rgba.len()) };
    sh.generation
}

/// The shown display: its place among the peer's displays and its size. Mouse
/// positions are in these coordinates (x from `x` to `x + width`).
///
/// # Safety
/// As `rdk_status`; the four pointers must be valid.
#[no_mangle]
pub unsafe extern "C" fn rdk_display(s: *const Session, x: *mut i32, y: *mut i32, width: *mut i32, height: *mut i32) {
    let Some(s) = (unsafe { session(s) }) else { return };
    let d = s.shared.lock().unwrap().display;
    unsafe {
        *x = d.0;
        *y = d.1;
        *width = d.2;
        *height = d.3;
    }
}

/// How many displays the peer has, and which one is shown (`current`).
///
/// # Safety
/// As `rdk_status`; `current` valid or null.
#[no_mangle]
pub unsafe extern "C" fn rdk_displays(s: *const Session, current: *mut i32) -> i32 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    let sh = s.shared.lock().unwrap();
    let Some(info) = sh.info.as_ref() else { return 0 };
    if !current.is_null() {
        unsafe { *current = info.current_display as i32 };
    }
    info.displays.len() as i32
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_switch_display(s: *const Session, index: i32) {
    let Some(s) = (unsafe { session(s) }) else { return };
    if index < 0 {
        return;
    }
    if let Some(c) = s.ctl() {
        c.switch_display(index as usize);
    }
    if let Some(info) = s.shared.lock().unwrap().info.as_mut() {
        if (index as usize) < info.displays.len() {
            info.current_display = index as usize;
        }
    }
}

/// Who the peer is: "user@host · platform version", copied into `buf`.
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_peer(s: *const Session, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    let sh = s.shared.lock().unwrap();
    let text = sh.info.as_ref().map(|i| format!("{}@{} · {} {}", i.username, i.hostname, i.platform, i.version)).unwrap_or_default();
    unsafe { put(&text, buf, cap) }
}

/// Codec and frame rate, then a note of the peer if there is one.
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_stats(s: *const Session, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    let sh = s.shared.lock().unwrap();
    let text = if sh.notice.is_empty() { sh.stats.clone() } else { format!("{} · {}", sh.stats, sh.notice) };
    unsafe { put(&text, buf, cap) }
}

/// Mouse: `kind` 0 move, 1 button down, 2 button up; `button` 1 left, 2 right, 4 middle
/// (0 with move); `x`, `y` in the peer's coordinates; `mods` as in `rdk_key`.
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_mouse(s: *const Session, kind: i32, button: i32, x: i32, y: i32, mods: i32) {
    let Some(c) = (unsafe { session(s) }).and_then(|s| s.ctl()) else { return };
    let kind = match kind {
        1 => MouseKind::Down,
        2 => MouseKind::Up,
        _ => MouseKind::Move,
    };
    let button = match button {
        1 => Some(Button::Left),
        2 => Some(Button::Right),
        4 => Some(Button::Middle),
        _ => None,
    };
    c.mouse(kind, button, x, y, &modifiers(mods));
}

/// Wheel steps (positive = up / left).
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_wheel(s: *const Session, dx: i32, dy: i32) {
    if let Some(c) = (unsafe { session(s) }).and_then(|s| s.ctl()) {
        c.wheel(dx, dy);
    }
}

/// Typed text, as the keyboard produced it.
///
/// # Safety
/// As `rdk_status`; `utf8` a zero-terminated string.
#[no_mangle]
pub unsafe extern "C" fn rdk_text(s: *const Session, utf8: *const c_char) {
    let t = unsafe { text(utf8) };
    if t.is_empty() {
        return;
    }
    if let Some(c) = (unsafe { session(s) }).and_then(|s| s.ctl()) {
        c.text(&t);
    }
}

/// A special key pressed and released (`key`: RustDesk's number, see rdkern.h), with
/// modifiers (1 Shift, 2 Control, 4 Alt, 8 Meta).
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_key(s: *const Session, key: i32, mods: i32) {
    let (Some(c), Some(k)) = ((unsafe { session(s) }).and_then(|s| s.ctl()), control_key(key)) else { return };
    c.tap(k, &modifiers(mods));
}

/// A letter or digit with modifiers, for shortcuts like Ctrl+C (`ch`: Unicode number).
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_char(s: *const Session, ch: u32, mods: i32) {
    let (Some(c), Some(ch)) = ((unsafe { session(s) }).and_then(|s| s.ctl()), char::from_u32(ch)) else { return };
    c.chr(ch, &modifiers(mods));
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_ctrl_alt_del(s: *const Session) {
    if let Some(c) = (unsafe { session(s) }).and_then(|s| s.ctl()) {
        c.ctrl_alt_del();
    }
}

/// Puts text on the peer's clipboard.
///
/// # Safety
/// As `rdk_status`; `utf8` a zero-terminated string.
#[no_mangle]
pub unsafe extern "C" fn rdk_clipboard_send(s: *const Session, utf8: *const c_char) {
    let t = unsafe { text(utf8) };
    if let Some(c) = (unsafe { session(s) }).and_then(|s| s.ctl()) {
        c.clipboard(&t);
    }
}

/// Text the peer put on its clipboard since the last call; returns its length, 0 for
/// none. A text longer than the buffer is cut.
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_clipboard_take(s: *const Session, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    let Some(t) = s.shared.lock().unwrap().clipboard.take() else { return 0 };
    unsafe { put(&t, buf, cap) }
}

/// What the peer handed over so this device is let in without the 2FA code next time:
/// a text to keep safely and pass to `rdk_start` for this peer. Returns its length, 0
/// when there is nothing (new). Given out once.
///
/// # Safety
/// As `rdk_status`; `buf` should hold at least 160 bytes.
#[no_mangle]
pub unsafe extern "C" fn rdk_trust_take(s: *const Session, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    let mut sh = s.shared.lock().unwrap();
    // Only handed out whole: a cut token would be worthless and the real one gone.
    match sh.trust.as_ref() {
        Some(t) if !buf.is_null() && cap as usize > t.len() => {
            let t = sh.trust.take().unwrap_or_default();
            unsafe { put(&t, buf, cap) }
        }
        _ => 0,
    }
}

/// The own core knows no pointer shapes of the peer: always the usual arrow (kind 0).
///
/// # Safety
/// `kind` valid or null.
#[no_mangle]
pub unsafe extern "C" fn rdk_cursor(
    _s: *const Session,
    kind: *mut i32,
    _width: *mut i32,
    _height: *mut i32,
    _hot_x: *mut i32,
    _hot_y: *mut i32,
    _dst: *mut u8,
    _cap: i32,
) -> u64 {
    if !kind.is_null() {
        unsafe { *kind = 0 };
    }
    0
}

// ── The file session exists only with RustDesk's own library (ios/rustdesk-unterbau):
// here the calls are there so the app links, and say "not available".

/// No file session with the own core: always null.
#[no_mangle]
pub extern "C" fn rdk_files_start(
    _rendezvous: *const c_char,
    _relay: *const c_char,
    _key: *const c_char,
    _peer: *const c_char,
    _password: *const c_char,
    _name: *const c_char,
) -> *mut Session {
    std::ptr::null_mut()
}

#[no_mangle]
pub extern "C" fn rdk_files_list(_s: *const Session, _path: *const c_char) {}

#[no_mangle]
pub extern "C" fn rdk_files_listing(_s: *const Session, _buf: *mut c_char, _cap: i32) -> i32 {
    0
}

#[no_mangle]
pub extern "C" fn rdk_files_download(_s: *const Session, _remote: *const c_char, _local: *const c_char) -> i32 {
    0
}

#[no_mangle]
pub extern "C" fn rdk_files_upload(_s: *const Session, _local: *const c_char, _remote: *const c_char, _replace: bool) -> i32 {
    0
}

#[no_mangle]
pub extern "C" fn rdk_files_mkdir(_s: *const Session, _path: *const c_char) -> i32 {
    0
}

#[no_mangle]
pub extern "C" fn rdk_files_remove(_s: *const Session, _path: *const c_char, _folder: bool) -> i32 {
    0
}

#[no_mangle]
pub extern "C" fn rdk_files_rename(_s: *const Session, _path: *const c_char, _name: *const c_char) -> i32 {
    0
}

#[no_mangle]
pub extern "C" fn rdk_files_job(_s: *const Session, _id: i32, _done: *mut u64, _total: *mut u64, _buf: *mut c_char, _cap: i32) -> i32 {
    2
}

#[no_mangle]
pub extern "C" fn rdk_files_cancel(_s: *const Session, _id: i32) {}

/// Ends the session; the handle stays valid until `rdk_free`.
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_close(s: *const Session) {
    if let Some(s) = unsafe { session(s) } {
        s.close();
    }
}

/// Ends the session and gives the handle back. It must not be used afterwards.
///
/// # Safety
/// `s` must come from `rdk_start` and be freed only once.
#[no_mangle]
pub unsafe extern "C" fn rdk_free(s: *mut Session) {
    if s.is_null() {
        return;
    }
    let s = unsafe { Box::from_raw(s) };
    s.close();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    fn wait(s: *const Session, want: Status) -> (i32, String) {
        let mut buf = vec![0i8; 400];
        let mut last = (0, String::new());
        for _ in 0..300 {
            let st = unsafe { rdk_status(s, buf.as_mut_ptr() as *mut c_char, buf.len() as i32) };
            let text = unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char) }.to_string_lossy().into_owned();
            last = (st, text);
            if st == want as i32 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        last
    }

    #[test]
    fn a_server_that_is_not_there_ends_as_failed_with_a_text() {
        // A port on this machine with nothing behind it: no network is touched.
        let rendezvous = CString::new("127.0.0.1:9").unwrap();
        let peer = CString::new("123456789").unwrap();
        let empty = CString::new("").unwrap();
        let s = unsafe { rdk_start(rendezvous.as_ptr(), empty.as_ptr(), empty.as_ptr(), peer.as_ptr(), empty.as_ptr(), empty.as_ptr(), std::ptr::null(), 0, empty.as_ptr()) };
        let (st, text) = wait(s, Status::Failed);
        assert_eq!(st, Status::Failed as i32, "{text}");
        assert!(!text.is_empty());
        // Nothing to show, and input into a session that isn't connected does nothing.
        let (mut w, mut h) = (1, 1);
        assert_eq!(unsafe { rdk_frame_info(s, &mut w, &mut h) }, 0);
        assert_eq!((w, h), (0, 0));
        unsafe {
            rdk_mouse(s, 1, 1, 10, 10, 0);
            rdk_text(s, peer.as_ptr());
            rdk_key(s, 27, 0);
            rdk_close(s);
        }
        assert_eq!(wait(s, Status::Closed).0, Status::Closed as i32);
        unsafe { rdk_free(s) };
    }

    #[test]
    fn a_trust_token_is_handed_out_once_and_only_whole() {
        let s = Session { shared: Arc::new(Mutex::new(Shared::default())), name: String::new(), hwid: Vec::new(), opts: SessionOptions::default(), kept: None };
        let p = &s as *const Session;
        let mut buf = vec![0u8; 200];
        assert_eq!(unsafe { rdk_trust_take(p, buf.as_mut_ptr() as *mut c_char, 200) }, 0, "nothing yet");
        let token = TrustToken { peer_pk: [0xaa; 32], token: [0x11; 32] };
        s.shared.lock().unwrap().trust = Some(token.text());
        // A buffer too small leaves it where it is.
        assert_eq!(unsafe { rdk_trust_take(p, buf.as_mut_ptr() as *mut c_char, 100) }, 0);
        assert_eq!(unsafe { rdk_trust_take(p, buf.as_mut_ptr() as *mut c_char, 200) }, 129);
        let text = unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char) }.to_str().unwrap().to_string();
        assert_eq!(TrustToken::parse(&text), Some(token));
        assert_eq!(unsafe { rdk_trust_take(p, buf.as_mut_ptr() as *mut c_char, 200) }, 0, "given out once");
    }

    #[test]
    fn waiting_for_a_picture_ends_with_the_picture_the_end_or_the_time() {
        let bell = Arc::new(Bell::default());
        // Nothing comes: back after the time, with the number as it was.
        let started = std::time::Instant::now();
        assert_eq!(bell.wait(0, Duration::from_millis(60)), 0);
        assert!(started.elapsed() >= Duration::from_millis(50));
        // A picture comes while waiting.
        let ringer = bell.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            ringer.ring(3);
        });
        let started = std::time::Instant::now();
        assert_eq!(bell.wait(0, Duration::from_secs(5)), 3);
        assert!(started.elapsed() < Duration::from_secs(2));
        t.join().unwrap();
        // A newer one is already there: no waiting at all.
        assert_eq!(bell.wait(2, Duration::from_secs(5)), 3);
        // The session ended: everyone is woken, also later callers.
        let closer = bell.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            closer.close();
        });
        let started = std::time::Instant::now();
        assert_eq!(bell.wait(3, Duration::from_secs(5)), 3);
        assert!(started.elapsed() < Duration::from_secs(2));
        t.join().unwrap();
        assert_eq!(bell.wait(3, Duration::from_secs(5)), 3);
    }

    #[test]
    fn the_test_pattern_delivers_pictures_until_it_is_closed() {
        let s = rdk_start_pattern(320, 200, 60);
        let first = unsafe { rdk_frame_wait(s, 0, 2000) };
        assert!(first >= 1);
        let second = unsafe { rdk_frame_wait(s, first, 2000) };
        assert!(second > first);
        let (mut w, mut h) = (0, 0);
        assert!(unsafe { rdk_frame_info(s, &mut w, &mut h) } >= second);
        assert_eq!((w, h), (320, 200));
        let mut buf = vec![0u8; 320 * 200 * 4];
        assert!(unsafe { rdk_frame_copy(s, buf.as_mut_ptr(), buf.len() as i32) } >= second);
        assert!(buf.chunks(4).all(|p| p[3] == 255), "every pixel is opaque");
        assert!(buf.chunks(4).any(|p| p[0] != p[2]), "the pattern has colour");
        unsafe { rdk_close(s) };
        // Closed: a waiter comes back at once instead of sleeping out its time.
        let started = std::time::Instant::now();
        unsafe { rdk_frame_wait(s, u64::MAX - 1, 5000) };
        assert!(started.elapsed() < Duration::from_secs(2));
        unsafe { rdk_free(s) };
    }

    #[test]
    fn a_closed_session_stays_closed() {
        let shared = Arc::new(Mutex::new(Shared::default()));
        set(&shared, Status::Closed, "Getrennt");
        set(&shared, Status::Connecting, "kommt zu spät");
        set(&shared, Status::Failed, "auch zu spät");
        assert_eq!(shared.lock().unwrap().status, Some(Status::Closed));
        assert_eq!(shared.lock().unwrap().text, "Getrennt");
    }

    #[test]
    fn texts_are_cut_at_a_character_and_closed_with_a_zero() {
        let mut buf = [0x7fi8; 6];
        // "häää": h + three two-byte letters; five bytes fit, so two of the letters.
        let n = unsafe { put("häää", buf.as_mut_ptr() as *mut c_char, buf.len() as i32) };
        assert_eq!(n, 5);
        assert_eq!(unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char) }.to_str().unwrap(), "hää");
        let mut small = [0x7fi8; 3];
        let n = unsafe { put("hä", small.as_mut_ptr() as *mut c_char, 3) };
        assert_eq!(n, 1, "the two-byte letter doesn't fit whole");
        assert_eq!(small[1], 0);
        assert_eq!(unsafe { put("x", std::ptr::null_mut(), 10) }, 0);
    }

    #[test]
    fn keys_and_modifiers() {
        assert_eq!(control_key(27), Some(ControlKey::Return));
        assert_eq!(control_key(8), Some(ControlKey::Escape));
        assert_eq!(control_key(24), None);
        assert_eq!(control_key(100), None, "Ctrl+Alt+Del has its own call");
        assert_eq!(modifiers(0), vec![]);
        assert_eq!(modifiers(1 | 2 | 4 | 8), vec![ControlKey::Shift, ControlKey::Control, ControlKey::Alt, ControlKey::Meta]);
    }
}
