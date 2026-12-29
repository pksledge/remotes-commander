//! Remotes! Commander: a session of the RustDesk client without the Flutter UI, behind
//! the C interface of the iOS app (ios/rdkern/include/rdkern.h).
//!
//! This file is put into RustDesk's source as `src/rc.rs` by ios/rustdesk-unterbau/bauen.sh
//! – it has to live inside the crate, because the session interface isn't public.
//!
//! RustDesk's connection part talks to its UI through the trait `InvokeUiSession`
//! (Sciter and Flutter implement it). This file is a third implementation: it keeps
//! the newest picture and the session's state where the app's `rdk_*` calls fetch them.
//! With that the app's screen (RustDeskScreen.swift) stays as it is; what changes is
//! everything underneath – connecting (direct where possible), signing in, 2FA and
//! trusted devices, decoding – which is now RustDesk's own code.

use crate::{
    client::*,
    ui_session_interface::{io_loop, InvokeUiSession, Session},
};
use base::message_proto::*;
use hbb_common::{config::Config, log, protobuf::Enum, rendezvous_proto::ConnType, serde_json};
use std::{
    collections::HashMap,
    ffi::{c_char, CStr},
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering},
        Arc, Condvar, Mutex, RwLock,
    },
    time::Duration,
};

const CONNECTING: i32 = 0;
const NEED_PASSWORD: i32 = 1;
const NEED_2FA: i32 = 2;
const NEED_2FA_AGAIN: i32 = 3;
const CONNECTED: i32 = 4;
const FAILED: i32 = 5;
const CLOSED: i32 = 6;

#[derive(Default)]
struct State {
    status: i32,
    text: String,
    /// The newest picture: blue, green, red, 255; row by row without padding.
    frame: Vec<u8>,
    width: usize,
    height: usize,
    generation: u64,
    displays: Vec<(i32, i32, i32, i32)>,
    current: usize,
    peer: String,
    quality: String,
    /// "direkt" or "Relay", once known.
    way: String,
    /// The peer's identity was vouched for by the ID server and the link is encrypted with
    /// it; None until the link stands. RustDesk has the one only together with the other.
    secured: Option<bool>,
    /// It isn't, and nothing goes to the peer until the app says so (`rdk_go_on`).
    waits: bool,
    clipboard: Option<String>,
    was_connected: bool,
    /// The file session's side (`rdk_files_*`): the newest folder listing and the jobs.
    files: Files,
    /// The peer's pointer (`rdk_cursor`): None = the usual arrow; a number that grows
    /// with every change; the shapes seen so far by the peer's number for them (the
    /// peer sends a shape once and then only says which one).
    cursor: Option<Arc<Cursor>>,
    cursor_generation: u64,
    cursors: HashMap<u64, Arc<Cursor>>,
}

/// One pointer shape of the peer: RGBA (not premultiplied), row by row, and the point
/// in it that clicks.
struct Cursor {
    width: i32,
    height: i32,
    hot_x: i32,
    hot_y: i32,
    rgba: Vec<u8>,
}

impl Cursor {
    /// From RustDesk's decoded cursor data; None if size and bytes don't fit.
    fn from_data(cd: &CursorData) -> Option<Cursor> {
        let (w, h) = (cd.width, cd.height);
        if w <= 0 || h <= 0 || cd.colors.len() < (w as usize) * (h as usize) * 4 {
            return None;
        }
        Some(Cursor { width: w, height: h, hot_x: cd.hotx.clamp(0, w - 1), hot_y: cd.hoty.clamp(0, h - 1), rgba: cd.colors.to_vec() })
    }
}

/// What a file session reports. The peer answers asynchronously; the app asks for the
/// answers by number (listings) and by job id (transfers, new folders, deletions).
#[derive(Default)]
struct Files {
    /// Grows with every listing or listing error the peer sent.
    generation: u64,
    path: String,
    entries: Vec<FileEntry>,
    /// The last listing failed (folder not there, no right to read it).
    error: Option<String>,
    jobs: HashMap<i32, FileJob>,
}

#[derive(Default, Clone)]
struct FileJob {
    /// Bytes in all, once the peer said how large the file is.
    total: u64,
    done: u64,
    finished: bool,
    error: Option<String>,
    /// The other side asks whether to overwrite (file number, upload).
    confirm: Option<(i32, bool)>,
    /// What to answer to that: decided by the app before the upload started.
    replace: bool,
}

/// Lets the app's picture thread sleep until there is a newer picture.
#[derive(Default)]
struct Bell {
    state: Mutex<(u64, bool)>,
    rung: Condvar,
}

impl Bell {
    fn ring(&self, generation: u64) {
        self.state.lock().unwrap().0 = generation;
        self.rung.notify_all();
    }

    fn close(&self) {
        self.state.lock().unwrap().1 = true;
        self.rung.notify_all();
    }

    fn wait(&self, after: u64, timeout: Duration) -> u64 {
        let guard = self.state.lock().unwrap();
        let (guard, _) = self.rung.wait_timeout_while(guard, timeout, |s| s.0 <= after && !s.1).unwrap();
        guard.0
    }
}

#[derive(Clone, Default)]
pub struct RcHandler {
    state: Arc<Mutex<State>>,
    bell: Arc<Bell>,
}

impl RcHandler {
    fn set(&self, status: i32, text: impl Into<String>) {
        let mut s = self.state.lock().unwrap();
        // A session the app closed stays closed.
        if s.status == CLOSED && status != CLOSED {
            return;
        }
        s.status = status;
        s.text = text.into();
    }
}

impl InvokeUiSession for RcHandler {
    fn set_cursor_data(&self, cd: CursorData) {
        let mut s = self.state.lock().unwrap();
        let shape = Cursor::from_data(&cd).map(Arc::new);
        if let Some(c) = &shape {
            // A peer that changes shapes all the time doesn't fill the memory.
            if s.cursors.len() >= 128 {
                s.cursors.clear();
            }
            s.cursors.insert(cd.id, c.clone());
        }
        s.cursor = shape;
        s.cursor_generation += 1;
    }
    fn set_cursor_id(&self, id: String) {
        let mut s = self.state.lock().unwrap();
        // A shape not known here (or rejected by RustDesk): the usual arrow.
        let shape = id.parse::<u64>().ok().and_then(|n| s.cursors.get(&n).cloned());
        let same = match (&s.cursor, &shape) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            s.cursor = shape;
            s.cursor_generation += 1;
        }
    }
    fn set_cursor_position(&self, _cp: CursorPosition) {}
    fn set_display(&self, _x: i32, _y: i32, _w: i32, _h: i32, _cursor_embedded: bool, _scale: f64) {}

    fn switch_display(&self, display: &SwitchDisplay) {
        let mut s = self.state.lock().unwrap();
        let i = display.display as usize;
        if i < s.displays.len() {
            s.displays[i] = (display.x, display.y, display.width, display.height);
            s.current = i;
        }
    }

    fn set_peer_info(&self, pi: &PeerInfo) {
        let mut s = self.state.lock().unwrap();
        s.peer = format!("{}@{} · {} {}", pi.username, pi.hostname, pi.platform, pi.version);
        s.displays = pi.displays.iter().map(|d| (d.x, d.y, d.width, d.height)).collect();
        s.current = pi.current_display as usize;
    }

    fn set_displays(&self, displays: &Vec<DisplayInfo>) {
        self.state.lock().unwrap().displays = displays.iter().map(|d| (d.x, d.y, d.width, d.height)).collect();
    }

    fn set_platform_additions(&self, _data: &str) {}

    fn on_connected(&self, _conn_type: ConnType) {
        let mut s = self.state.lock().unwrap();
        if s.status != CLOSED {
            s.status = CONNECTED;
            s.text.clear();
            s.was_connected = true;
        }
    }

    fn update_privacy_mode(&self) {}
    fn set_permission(&self, _name: &str, _value: bool) {}
    fn close_success(&self) {}

    fn update_quality_status(&self, qs: QualityStatus) {
        let mut parts: Vec<String> = Vec::new();
        if let Some(c) = qs.codec_format {
            parts.push(format!("{c:?}"));
        }
        if let Some(fps) = qs.fps.values().next() {
            parts.push(format!("{fps} Bilder/s"));
        }
        if let Some(d) = qs.delay {
            parts.push(format!("{d} ms"));
        }
        self.state.lock().unwrap().quality = parts.join(" · ");
    }

    fn set_connection_type(&self, is_secured: bool, direct: bool, _stream_type: &str) {
        let mut s = self.state.lock().unwrap();
        s.way = if direct { "direkt".into() } else { "Relay".into() };
        s.secured = Some(is_secured);
    }

    fn set_fingerprint(&self, _fingerprint: String) {}

    // The file session (rdk_files_*). Job 0 is the folder listing: an error there is
    // a listing that failed.
    fn job_error(&self, id: i32, err: String, _file_num: i32) {
        let mut s = self.state.lock().unwrap();
        if id == 0 {
            s.files.error = Some(err);
            s.files.generation += 1;
        } else {
            let j = s.files.jobs.entry(id).or_default();
            j.error = Some(err);
            j.finished = true;
        }
    }

    fn job_done(&self, id: i32, _file_num: i32) {
        let mut s = self.state.lock().unwrap();
        let j = s.files.jobs.entry(id).or_default();
        j.finished = true;
        if j.total > 0 {
            j.done = j.total;
        }
    }
    fn clear_all_jobs(&self) {}
    fn new_message(&self, _msg: String) {}
    fn update_transfer_list(&self) {}
    fn load_last_job(&self, _cnt: i32, _job_json: &str, _auto_start: bool) {}
    fn update_folder_files(&self, id: i32, entries: &Vec<FileEntry>, path: String, is_local: bool, only_count: bool) {
        if is_local || only_count {
            return;
        }
        let mut s = self.state.lock().unwrap();
        if id == 0 {
            // A folder listing (the peer sends its home folder on its own after signing in).
            s.files.path = path;
            s.files.entries = entries.clone();
            s.files.error = None;
            s.files.generation += 1;
        } else {
            // The files of a transfer: how large it is.
            s.files.jobs.entry(id).or_default().total = entries.iter().map(|e| e.size).sum();
        }
    }

    fn confirm_delete_files(&self, _id: i32, _i: i32, _name: String) {}

    fn override_file_confirm(&self, id: i32, file_num: i32, _to: String, is_upload: bool, _is_identical: bool) {
        self.state.lock().unwrap().files.jobs.entry(id).or_default().confirm = Some((file_num, is_upload));
    }

    fn update_block_input_state(&self, _on: bool) {}

    fn job_progress(&self, id: i32, _file_num: i32, _speed: f64, finished_size: f64) {
        let mut s = self.state.lock().unwrap();
        let j = s.files.jobs.entry(id).or_default();
        j.done = j.done.max(finished_size.max(0.0) as u64);
    }
    fn adapt_size(&self) {}

    fn on_rgba(&self, _display: usize, rgba: &mut scrap::ImageRgb) {
        let (w, h) = (rgba.w, rgba.h);
        if w == 0 || h == 0 {
            return;
        }
        let stride = rgba.raw.len() / h;
        if stride < w * 4 {
            return;
        }
        let generation = {
            let mut s = self.state.lock().unwrap();
            if s.status == CLOSED {
                return;
            }
            if stride == w * 4 {
                // Nothing to straighten: the buffers change hands, so no picture is copied.
                std::mem::swap(&mut s.frame, &mut rgba.raw);
            } else {
                s.frame.clear();
                for row in rgba.raw.chunks_exact(stride) {
                    s.frame.extend_from_slice(&row[..w * 4]);
                }
            }
            s.width = w;
            s.height = h;
            s.generation += 1;
            if s.status != CONNECTED {
                s.status = CONNECTED;
                s.text.clear();
                s.was_connected = true;
            }
            s.generation
        };
        self.bell.ring(generation);
    }

    fn msgbox(&self, msgtype: &str, title: &str, text: &str, _link: &str, _retry: bool) {
        log::info!("rc msgbox: {msgtype} / {title} / {text}");
        let said = crate::lang::translate_locale(text.to_owned(), "de");
        match msgtype {
            // The title is what the peer answered: "2FA Required" or "Wrong 2FA Code".
            "input-2fa" => self.set(if title == LOGIN_MSG_2FA_WRONG { NEED_2FA_AGAIN } else { NEED_2FA }, "Code der Zwei-Faktor-Anmeldung"),
            // RustDesk stops here by itself until it is told to go on; no sign-in before.
            "insecure-connection-nocancel-hasclose" => self.state.lock().unwrap().waits = true,
            "input-password" => self.set(NEED_PASSWORD, "Passwort der Gegenstelle"),
            "re-input-password" => self.set(NEED_PASSWORD, "Falsches Passwort"),
            // Only the plain error ends the session; "custom-error" and the like are
            // notes about a running one (privacy mode, elevation).
            "error" => {
                let was = self.state.lock().unwrap().was_connected;
                let head = crate::lang::translate_locale(title.to_owned(), "de");
                let why = match (head.is_empty(), said.is_empty()) {
                    (false, false) => format!("{head}: {said}"),
                    (false, true) => head,
                    _ => said,
                };
                self.set(if was { CLOSED } else { FAILED }, why);
                self.bell.close();
            }
            "restarting" | "restarting-show" | "connecting" => {
                if self.state.lock().unwrap().status != CONNECTED {
                    self.set(CONNECTING, if said.is_empty() { "Verbindet …".to_string() } else { said });
                }
            }
            _ => {}
        }
    }

    fn clipboard(&self, content: String) {
        self.state.lock().unwrap().clipboard = Some(content);
    }

    fn cancel_msgbox(&self, _tag: &str) {}
    fn switch_back(&self, _id: &str) {}
    fn portable_service_running(&self, _running: bool) {}
    fn on_voice_call_started(&self) {}
    fn on_voice_call_closed(&self, _reason: &str) {}
    fn on_voice_call_waiting(&self) {}
    fn on_voice_call_incoming(&self) {}

    fn get_rgba(&self, _display: usize) -> *const u8 {
        std::ptr::null()
    }

    fn next_rgba(&self, _display: usize) {}
    fn set_multiple_windows_session(&self, _sessions: Vec<WindowsSession>) {}

    fn set_current_display(&self, disp_idx: i32) {
        if disp_idx >= 0 {
            self.state.lock().unwrap().current = disp_idx as usize;
        }
    }

    fn is_multi_ui_session(&self) -> bool {
        false
    }

    fn update_record_status(&self, _start: bool) {}
    fn printer_request(&self, _id: i32, _path: String) {}
    fn handle_screenshot_resp(&self, _sid: String, _msg: String) {}
    fn handle_terminal_response(&self, _response: TerminalResponse) {}
}

/// What the app holds: the session and where its state is kept.
pub struct RcSession {
    session: Session<RcHandler>,
    handler: RcHandler,
    /// Not even started yet (a peer given by its address, see `start`).
    held: AtomicBool,
}

unsafe fn text(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(p) }.to_str().unwrap_or("").to_string()
}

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

unsafe fn rc<'a>(p: *const RcSession) -> Option<&'a RcSession> {
    unsafe { p.as_ref() }
}

/// The server settings, then – once per process – RustDesk's own start-up.
///
/// In this order: the start-up probes the network through the rendezvous server right
/// away. Without the app's server set first, that probe would go to RustDesk's public
/// servers.
fn init(rendezvous: &str, relay: &str, key: &str) {
    static PLACE: std::sync::Once = std::sync::Once::new();
    static START: std::sync::Once = std::sync::Once::new();
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let dir = format!("{home}/Library/Application Support/RustDeskKern");
    PLACE.call_once(|| {
        let _ = std::fs::create_dir_all(&dir);
        *hbb_common::config::APP_DIR.write().unwrap() = dir.clone();
    });
    // RustDesk keeps its server settings for the whole process.
    Config::set_option("custom-rendezvous-server".into(), rendezvous.trim().into());
    Config::set_option("relay-server".into(), relay.trim().into());
    Config::set_option("key".into(), key.trim().into());
    START.call_once(|| crate::flutter_ffi::main_init(dir, String::new()));
}

#[no_mangle]
pub extern "C" fn rdk_has_video() -> bool {
    true
}

/// # Safety
/// The pointers must be null or valid zero-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn rdk_start(
    rendezvous: *const c_char,
    relay: *const c_char,
    key: *const c_char,
    peer: *const c_char,
    password: *const c_char,
    name: *const c_char,
    _hwid: *const u8,
    _hwid_len: i32,
    _trust: *const c_char,
) -> *mut RcSession {
    unsafe { start(rendezvous, relay, key, peer, password, name, ConnType::DEFAULT_CONN) }
}

/// A file session to the peer (RustDesk's file manager connection): no picture, the
/// peer's folders and transfers in both directions (`rdk_files_*`). Signing in works
/// as with `rdk_start` (`rdk_status`, `rdk_password`, `rdk_code`); a device the peer
/// trusts after a 2FA login with "trust" is let in without the code. Free with `rdk_free`.
///
/// # Safety
/// The pointers must be null or valid zero-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn rdk_files_start(
    rendezvous: *const c_char,
    relay: *const c_char,
    key: *const c_char,
    peer: *const c_char,
    password: *const c_char,
    name: *const c_char,
) -> *mut RcSession {
    unsafe { start(rendezvous, relay, key, peer, password, name, ConnType::FILE_TRANSFER) }
}

unsafe fn start(
    rendezvous: *const c_char,
    relay: *const c_char,
    key: *const c_char,
    peer: *const c_char,
    password: *const c_char,
    name: *const c_char,
    conn: ConnType,
) -> *mut RcSession {
    let (rendezvous, relay, key) = unsafe { (text(rendezvous), text(relay), text(key)) };
    init(&rendezvous, &relay, &key);
    let name = unsafe { text(name) };
    if !name.trim().is_empty() {
        crate::flutter_ffi::main_device_name(name);
    }
    let handler = RcHandler::default();
    handler.set(CONNECTING, "Verbindet …");
    let session: Session<RcHandler> = Session {
        password: unsafe { text(password) },
        server_keyboard_enabled: Arc::new(RwLock::new(true)),
        server_file_transfer_enabled: Arc::new(RwLock::new(true)),
        server_clipboard_enabled: Arc::new(RwLock::new(true)),
        reconnect_count: Arc::new(AtomicUsize::new(0)),
        ui_handler: handler.clone(),
        ..Default::default()
    };
    let peer = unsafe { text(peer) }.trim().to_owned();
    let direct = crate::common::is_direct_ip_access(&peer);
    session.lc.write().unwrap().initialize(peer, conn, None, false, None, None, None, "");
    // A peer reached by its address is never vouched for, and RustDesk doesn't ask then:
    // such a session doesn't even start before the app says so.
    if direct {
        let mut s = handler.state.lock().unwrap();
        s.secured = Some(false);
        s.waits = true;
    } else {
        run(&session);
    }
    Box::into_raw(Box::new(RcSession { session, handler, held: AtomicBool::new(direct) }))
}

fn run(session: &Session<RcHandler>) {
    let run = session.clone();
    std::thread::spawn(move || {
        let round = run.connection_round_state.lock().unwrap().new_round();
        io_loop(run, round);
    });
}

/// No test pattern in this build.
#[no_mangle]
pub extern "C" fn rdk_start_pattern(_width: i32, _height: i32, _fps: i32) -> *mut RcSession {
    std::ptr::null_mut()
}

/// # Safety
/// `s` from `rdk_start`, not freed; `buf` holds `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn rdk_status(s: *const RcSession, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { rc(s) }) else { return FAILED };
    let st = s.handler.state.lock().unwrap();
    unsafe { put(&st.text, buf, cap) };
    st.status
}

/// See rdkern.h: 0 not known yet, 1 verified and encrypted, 2 not and waiting for
/// `rdk_go_on`, 3 not.
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_secured(s: *const RcSession) -> i32 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let st = s.handler.state.lock().unwrap();
    match (st.secured, st.waits) {
        (_, true) => 2,
        (None, _) => 0,
        (Some(true), _) => 1,
        (Some(false), _) => 3,
    }
}

/// Goes on although the peer could not be checked.
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_go_on(s: *const RcSession) {
    let Some(s) = (unsafe { rc(s) }) else { return };
    if !std::mem::take(&mut s.handler.state.lock().unwrap().waits) {
        return;
    }
    if s.held.swap(false, Ordering::SeqCst) {
        run(&s.session);
    } else {
        s.session.continue_insecure_connection(true);
    }
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_password(s: *const RcSession, password: *const c_char) {
    if let Some(s) = unsafe { rc(s) } {
        s.handler.set(CONNECTING, "Anmeldung …");
        s.session.login(String::new(), String::new(), unsafe { text(password) }, false);
    }
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_code(s: *const RcSession, code: *const c_char, trust: bool) {
    if let Some(s) = unsafe { rc(s) } {
        s.handler.set(CONNECTING, "Code wird geprüft …");
        s.session.send2fa(unsafe { text(code) }.trim().to_owned(), trust);
    }
}

/// RustDesk keeps what a trusting peer handed over by itself.
#[no_mangle]
pub extern "C" fn rdk_trust_take(_s: *const RcSession, _buf: *mut c_char, _cap: i32) -> i32 {
    0
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_frame_info(s: *const RcSession, width: *mut i32, height: *mut i32) -> u64 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let st = s.handler.state.lock().unwrap();
    unsafe {
        if !width.is_null() {
            *width = st.width as i32;
        }
        if !height.is_null() {
            *height = st.height as i32;
        }
    }
    st.generation
}

/// The peer's pointer: returns the number of its look (grows with every change, 0 =
/// nothing heard yet). `kind`: 0 = the usual arrow, 2 = a shape of the peer's – then
/// `width`, `height` and the click point are set and the RGBA (not premultiplied) is
/// copied into `dst` when `cap` holds width × height × 4 bytes. (1, hidden, is what
/// Remote Desktop can say; RustDesk doesn't.)
///
/// # Safety
/// As `rdk_status`; the int pointers valid or null, `dst` holds `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn rdk_cursor(
    s: *const RcSession,
    kind: *mut i32,
    width: *mut i32,
    height: *mut i32,
    hot_x: *mut i32,
    hot_y: *mut i32,
    dst: *mut u8,
    cap: i32,
) -> u64 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let st = s.handler.state.lock().unwrap();
    let set = |out: *mut i32, v: i32| {
        if !out.is_null() {
            unsafe { *out = v };
        }
    };
    match &st.cursor {
        None => set(kind, 0),
        Some(c) => {
            set(kind, 2);
            set(width, c.width);
            set(height, c.height);
            set(hot_x, c.hot_x);
            set(hot_y, c.hot_y);
            if !dst.is_null() && cap > 0 && cap as usize >= c.rgba.len() {
                unsafe { std::ptr::copy_nonoverlapping(c.rgba.as_ptr(), dst, c.rgba.len()) };
            }
        }
    }
    st.cursor_generation
}

/// # Safety
/// As `rdk_status`; `dst` holds `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn rdk_frame_copy(s: *const RcSession, dst: *mut u8, cap: i32) -> u64 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let st = s.handler.state.lock().unwrap();
    let n = st.width * st.height * 4;
    if dst.is_null() || n == 0 || (cap as usize) < n || st.frame.len() < n {
        return 0;
    }
    unsafe { std::ptr::copy_nonoverlapping(st.frame.as_ptr(), dst, n) };
    st.generation
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_frame_wait(s: *const RcSession, after: u64, timeout_ms: i32) -> u64 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    s.handler.bell.wait(after, Duration::from_millis(timeout_ms.clamp(0, 5000) as u64))
}

/// # Safety
/// As `rdk_status`; the four pointers must be valid.
#[no_mangle]
pub unsafe extern "C" fn rdk_display(s: *const RcSession, x: *mut i32, y: *mut i32, width: *mut i32, height: *mut i32) {
    let Some(s) = (unsafe { rc(s) }) else { return };
    let st = s.handler.state.lock().unwrap();
    let d = st.displays.get(st.current).copied().unwrap_or((0, 0, st.width as i32, st.height as i32));
    unsafe {
        *x = d.0;
        *y = d.1;
        *width = d.2;
        *height = d.3;
    }
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_displays(s: *const RcSession, current: *mut i32) -> i32 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let st = s.handler.state.lock().unwrap();
    if !current.is_null() {
        unsafe { *current = st.current as i32 };
    }
    st.displays.len() as i32
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_switch_display(s: *const RcSession, index: i32) {
    if let Some(s) = unsafe { rc(s) } {
        if index >= 0 {
            s.session.switch_display(index);
        }
    }
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_peer(s: *const RcSession, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let st = s.handler.state.lock().unwrap();
    unsafe { put(&st.peer, buf, cap) }
}

/// Codec, frame rate and delay as RustDesk measures them, and the way the connection takes.
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_stats(s: *const RcSession, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let st = s.handler.state.lock().unwrap();
    let all: Vec<&str> = [st.quality.as_str(), st.way.as_str()].into_iter().filter(|p| !p.is_empty()).collect();
    unsafe { put(&all.join(" · "), buf, cap) }
}

fn held(mods: i32) -> (bool, bool, bool, bool) {
    // (alt, ctrl, shift, command) from the app's bits: 1 Shift, 2 Control, 4 Alt, 8 Meta.
    (mods & 4 != 0, mods & 2 != 0, mods & 1 != 0, mods & 8 != 0)
}

/// kind: 0 move, 1 button down, 2 button up; button: 1 left, 2 right, 4 middle.
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_mouse(s: *const RcSession, kind: i32, button: i32, x: i32, y: i32, mods: i32) {
    if let Some(s) = unsafe { rc(s) } {
        let (alt, ctrl, shift, command) = held(mods);
        s.session.send_mouse(kind | (button << 3), x, y, alt, ctrl, shift, command);
    }
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_wheel(s: *const RcSession, dx: i32, dy: i32) {
    if let Some(s) = unsafe { rc(s) } {
        s.session.send_mouse(crate::input::MOUSE_TYPE_WHEEL, dx, dy, false, false, false, false);
    }
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_text(s: *const RcSession, utf8: *const c_char) {
    if let Some(s) = unsafe { rc(s) } {
        let t = unsafe { text(utf8) };
        if !t.is_empty() {
            s.session.input_string(&t);
        }
    }
}

fn key_event(mods: i32) -> KeyEvent {
    let mut e = KeyEvent::new();
    e.press = true;
    for (bit, key) in [(1, ControlKey::Shift), (2, ControlKey::Control), (4, ControlKey::Alt), (8, ControlKey::Meta)] {
        if mods & bit != 0 {
            e.modifiers.push(key.into());
        }
    }
    e
}

/// A special key by RustDesk's own number (the app uses the same ones).
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_key(s: *const RcSession, key: i32, mods: i32) {
    if let Some(s) = unsafe { rc(s) } {
        if let Some(k) = ControlKey::from_i32(key) {
            let mut e = key_event(mods);
            e.set_control_key(k);
            s.session.send_key_event(&e);
        }
    }
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_char(s: *const RcSession, ch: u32, mods: i32) {
    if let Some(s) = unsafe { rc(s) } {
        let mut e = key_event(mods);
        e.set_chr(ch);
        s.session.send_key_event(&e);
    }
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_ctrl_alt_del(s: *const RcSession) {
    if let Some(s) = unsafe { rc(s) } {
        s.session.ctrl_alt_del();
    }
}

/// Puts text on the peer's clipboard.
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_clipboard_send(s: *const RcSession, utf8: *const c_char) {
    let Some(s) = (unsafe { rc(s) }) else { return };
    let t = unsafe { text(utf8) };
    if t.is_empty() {
        return;
    }
    let mut clip = Clipboard::new();
    clip.content = t.into_bytes().into();
    clip.format = ClipboardFormat::Text.into();
    let mut msg = Message::new();
    msg.set_clipboard(clip);
    s.session.send(Data::Message(msg));
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_clipboard_take(s: *const RcSession, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let Some(t) = s.handler.state.lock().unwrap().clipboard.take() else { return 0 };
    unsafe { put(&t, buf, cap) }
}

/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_close(s: *const RcSession) {
    if let Some(s) = unsafe { rc(s) } {
        s.handler.set(CLOSED, "Getrennt");
        s.handler.bell.close();
        s.session.close();
    }
}

/// # Safety
/// `s` from `rdk_start`, freed only once.
#[no_mangle]
pub unsafe extern "C" fn rdk_free(s: *mut RcSession) {
    if s.is_null() {
        return;
    }
    let s = unsafe { Box::from_raw(s) };
    s.handler.set(CLOSED, "Getrennt");
    s.handler.bell.close();
    s.session.close();
}

// ─────────────────────────────────────────────────────────────────────────────
// The file session (rdk_files_start). Everything the peer does comes back by number:
// the app sends a request and asks for its answer (listing, job) until it is there.

/// Numbers for transfers and file actions; 0 is the folder listing.
static FILE_JOB: AtomicI32 = AtomicI32::new(1);

fn next_job(s: &RcSession) -> i32 {
    let id = FILE_JOB.fetch_add(1, Ordering::SeqCst);
    s.handler.state.lock().unwrap().files.jobs.insert(id, FileJob::default());
    id
}

/// Asks the peer for a folder's entries ("/" on Windows: the drives). The answer comes
/// as the next listing (`rdk_files_listing`).
///
/// # Safety
/// As `rdk_status`; `path` a zero-terminated string.
#[no_mangle]
pub unsafe extern "C" fn rdk_files_list(s: *const RcSession, path: *const c_char) {
    if let Some(s) = unsafe { rc(s) } {
        s.session.read_remote_dir(unsafe { text(path) }, true);
    }
}

/// The newest listing as JSON: {"n": number, "path": …, "error": …, "entries": [{"name",
/// "type" (0 folder, 2 folder link, 3 drive, 4 file, 5 file link), "hidden", "size",
/// "time" (seconds since 1970)}]}. Returns the JSON's length; when that is not less than
/// `cap`, the buffer was too small and the call is to be made again with a larger one.
///
/// # Safety
/// As `rdk_status`; `buf` must hold `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn rdk_files_listing(s: *const RcSession, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let json = {
        let st = s.handler.state.lock().unwrap();
        let f = &st.files;
        serde_json::json!({
            "n": f.generation,
            "path": f.path,
            "error": f.error,
            "entries": f.entries.iter().map(|e| serde_json::json!({
                "name": e.name,
                "type": e.entry_type.value(),
                "hidden": e.is_hidden,
                "size": e.size,
                "time": e.modified_time,
            })).collect::<Vec<_>>(),
        })
        .to_string()
    };
    if (json.len() as i64) < cap as i64 {
        unsafe { put(&json, buf, cap) };
    }
    json.len() as i32
}

/// Fetches the peer's file `remote` into the local file `local` (full paths). Returns
/// the job's number for `rdk_files_job`.
///
/// # Safety
/// As `rdk_status`; the paths zero-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn rdk_files_download(s: *const RcSession, remote: *const c_char, local: *const c_char) -> i32 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let id = next_job(s);
    s.session.send_files(id, base::fs::JobType::Generic.into(), unsafe { text(remote) }, unsafe { text(local) }, 0, true, true);
    id
}

/// Sends the local file `local` to the peer as `remote` (full paths). If the peer has
/// a file of that name, `replace` decides. Returns the job's number.
///
/// # Safety
/// As `rdk_download`.
#[no_mangle]
pub unsafe extern "C" fn rdk_files_upload(s: *const RcSession, local: *const c_char, remote: *const c_char, replace: bool) -> i32 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let id = next_job(s);
    s.handler.state.lock().unwrap().files.jobs.entry(id).or_default().replace = replace;
    s.session.send_files(id, base::fs::JobType::Generic.into(), unsafe { text(local) }, unsafe { text(remote) }, 0, true, false);
    id
}

/// Where job `id` stands: 0 running, 1 done, 2 failed (the reason in `buf`). `done` and
/// `total` get the bytes (total 0 = not known yet). Answers the peer's question about
/// overwriting the way the job was started.
///
/// # Safety
/// As `rdk_status`; `done` and `total` valid or null, `buf` holds `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn rdk_files_job(s: *const RcSession, id: i32, done: *mut u64, total: *mut u64, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { rc(s) }) else { return 2 };
    let (job, ask) = {
        let mut st = s.handler.state.lock().unwrap();
        let Some(j) = st.files.jobs.get_mut(&id) else { return 2 };
        let ask = j.confirm.take().map(|(n, up)| (n, up, j.replace));
        (j.clone(), ask)
    };
    if let Some((file_num, is_upload, replace)) = ask {
        s.session.set_confirm_override_file(id, file_num, replace, false, is_upload);
        if !replace {
            let mut st = s.handler.state.lock().unwrap();
            if let Some(j) = st.files.jobs.get_mut(&id) {
                j.finished = true;
                j.error = Some("Dort liegt schon eine Datei mit diesem Namen.".into());
            }
        }
    }
    unsafe {
        if !done.is_null() {
            *done = job.done;
        }
        if !total.is_null() {
            *total = job.total;
        }
    }
    match (&job.error, job.finished) {
        (Some(e), _) => {
            unsafe { put(e, buf, cap) };
            2
        }
        (None, true) => 1,
        (None, false) => 0,
    }
}

/// Stops a transfer.
///
/// # Safety
/// As `rdk_status`.
#[no_mangle]
pub unsafe extern "C" fn rdk_files_cancel(s: *const RcSession, id: i32) {
    if let Some(s) = unsafe { rc(s) } {
        s.session.cancel_job(id);
        let mut st = s.handler.state.lock().unwrap();
        if let Some(j) = st.files.jobs.get_mut(&id) {
            j.finished = true;
            j.error.get_or_insert_with(|| "Abgebrochen".into());
        }
    }
}

/// Makes the folder `path` on the peer. Returns the job's number (`rdk_files_job`).
///
/// # Safety
/// As `rdk_files_list`.
#[no_mangle]
pub unsafe extern "C" fn rdk_files_mkdir(s: *const RcSession, path: *const c_char) -> i32 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let id = next_job(s);
    s.session.create_dir(id, unsafe { text(path) }, true);
    id
}

/// Deletes a file, or an empty folder (`folder`), on the peer. Returns the job's number.
///
/// # Safety
/// As `rdk_files_list`.
#[no_mangle]
pub unsafe extern "C" fn rdk_files_remove(s: *const RcSession, path: *const c_char, folder: bool) -> i32 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let id = next_job(s);
    let path = unsafe { text(path) };
    if folder {
        s.session.remove_dir(id, path, true);
    } else {
        s.session.remove_file(id, path, 0, true);
    }
    id
}

/// Gives `path` on the peer the new name `name` (in the same folder). Returns the job's number.
///
/// # Safety
/// As `rdk_files_list`; `name` a zero-terminated string.
#[no_mangle]
pub unsafe extern "C" fn rdk_files_rename(s: *const RcSession, path: *const c_char, name: *const c_char) -> i32 {
    let Some(s) = (unsafe { rc(s) }) else { return 0 };
    let id = next_job(s);
    s.session.rename_file(id, unsafe { text(path) }, unsafe { text(name) }, true);
    id
}

// ─────────────────────────────────────────────────────────────────────────────
// Remote Desktop (vendor/rdp_core) lives in the same library: an app can link only one
// Rust runtime. bauen.sh copies ios/rdkern/src/rdp.rs here as rc_rdp.rs; it brings the
// `rdp_*` calls and uses `text` and `put` of this file.

#[path = "rc_rdp.rs"]
pub mod rdp;

// Argon2id for Vaultwarden accounts, copied the same way from ios/rdkern/src/kdf.rs.
#[path = "rc_kdf.rs"]
pub mod kdf;
