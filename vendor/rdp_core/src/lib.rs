//! rdp_core – the Remote Desktop connection core, as a plain library without UI.
//!
//! One [`Session`] = one connection to a Windows machine: TCP, TLS, sign-in with
//! Network Level Authentication (CredSSP/NTLM), then the picture and the input. It
//! runs on a thread of its own; the program using it asks for the status, copies the
//! newest picture and sends mouse and keys. No call here waits for the network.
//!
//! The protocol itself is IronRDP's. What is added here:
//! - the server's certificate is not checked against the public authorities (Windows
//!   machines sign their own) but remembered: the caller gets its fingerprint and can
//!   hand in the one it saw before – another one ends the connection *before* the
//!   password is sent;
//! - reasons for a failed connection in plain German;
//! - the clipboard, text only and in both directions (channel "cliprdr"): what is
//!   copied over there arrives here by itself, what is here goes over when the caller
//!   says so ([`Session::set_clipboard`]) – a touch device asks before it reads its own;
//! - another size of the desktop while the session runs ([`Session::resize`], Display
//!   Control channel): the server lays the desktop out anew instead of the picture
//!   being stretched – turning a tablet no longer needs a new connection.
//! - the shape of the other side's mouse pointer ([`Session::pointer`]): the arrow, the
//!   text cursor, the hand over a link … as a picture with its click point, for the
//!   program to draw where its pointer is (Windows never draws it into the picture).
//! - the other side's sound ([`Session::audio`], channel "rdpsnd", with [`Target::audio`]):
//!   plain PCM in a short buffer the program's loudspeaker takes from.

use std::io::Write as _;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use ironrdp_cliprdr::backend::CliprdrBackend;
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest, FileContentsResponse, FormatDataRequest,
    FormatDataResponse, LockDataId, OwnedFormatDataResponse,
};
use ironrdp_cliprdr::CliprdrClient;
use ironrdp_connector::connection_activation::{ConnectionActivationSequence, ConnectionActivationState};
use ironrdp_connector::sspi::generator::NetworkRequest;
use ironrdp_connector::sspi::network_client::NetworkClient;
use ironrdp_connector::{ClientConnector, ConnectionResult, Credentials, DesktopSize, Sequence as _};
use ironrdp_core::WriteBuf;
use ironrdp_displaycontrol::client::DisplayControlClient;
use ironrdp_displaycontrol::pdu::MonitorLayoutEntry;
use ironrdp_dvc::DrdynvcClient;
use ironrdp_graphics::image_processing::PixelFormat;
use ironrdp_input::{Database, MousePosition, Operation, Scancode, WheelRotations};
use ironrdp_pdu::gcc::KeyboardType;
use ironrdp_pdu::rdp::capability_sets::MajorPlatformType;
use ironrdp_pdu::rdp::client_info::{PerformanceFlags, TimezoneInfo};
use ironrdp_session::image::DecodedImage;
use ironrdp_session::{ActiveStageBuilder, ActiveStageOutput};
use sha2::{Digest, Sha256};

mod audio;
pub use audio::Audio;

pub use ironrdp_input::MouseButton;

/// Where to connect and as whom.
#[derive(Clone, Debug, Default)]
pub struct Target {
    pub host: String,
    /// 0 = 3389.
    pub port: u16,
    pub user: String,
    pub password: String,
    /// The Windows domain, if the account is a domain account.
    pub domain: Option<String>,
    /// The size of the remote desktop to ask for, in pixels.
    pub width: u16,
    pub height: u16,
    /// The certificate this device saw for the machine before (SHA-256 in hex). A
    /// machine showing another one is not signed in to.
    pub known_cert: Option<String>,
    /// How this device calls itself towards the server.
    pub client_name: String,
    /// The sound plays here, not over there ([`Session::audio`]).
    pub audio: bool,
    /// How much larger than usual the machine draws (percent; 0 or 100 = as usual). On a
    /// Retina screen the size is asked for in its real pixels and this at 200: the
    /// picture comes sharp, and text over there as large as usual (Windows; xrdp
    /// ignores it, there everything comes smaller).
    pub scale: u32,
}

/// The scale factor as the protocol takes it: 100 to 500 percent, else none (0).
pub fn scale_factor(percent: u32) -> u32 {
    if percent > 100 { percent.min(500) } else { 0 }
}

/// Why a connection didn't come about or ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Name not found, nothing answers, refused.
    Unreachable(String),
    /// The machine answers, but not as a Remote Desktop server this client can talk to.
    Handshake(String),
    /// The machine shows another certificate than the remembered one.
    CertificateChanged { known: String, shown: String },
    /// User or password not accepted, or the account may not sign in remotely.
    SignIn(String),
    /// The session ended (signed off, taken over, network gone).
    Ended(String),
}

impl Failure {
    pub fn text(&self) -> String {
        match self {
            Failure::Unreachable(why) => format!("Der Rechner ist nicht erreichbar: {why}"),
            Failure::Handshake(why) => format!("Der Rechner antwortet nicht als Remotedesktop-Server: {why}"),
            Failure::CertificateChanged { .. } => {
                "Der Rechner zeigt ein anderes Zertifikat als das gemerkte. Es wurde nichts angemeldet.".to_string()
            }
            Failure::SignIn(why) => format!("Anmeldung abgelehnt: {why}"),
            Failure::Ended(why) => why.clone(),
        }
    }
}

/// What the other side's mouse pointer looks like.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pointer {
    /// The usual arrow: no shape sent yet, or the server said "the system's own".
    Default,
    /// No pointer to be seen (some programs hide it, e.g. while typing).
    Hidden,
    /// A shape of the server's: RGBA (not premultiplied), row by row, and the point
    /// in it that clicks.
    Shape { width: u16, height: u16, hot_x: u16, hot_y: u16, rgba: Arc<Vec<u8>> },
}

impl Pointer {
    fn from_decoded(p: &ironrdp_graphics::pointer::DecodedPointer) -> Pointer {
        let (w, h) = (p.width, p.height);
        if w == 0 || h == 0 || p.bitmap_data.len() < usize::from(w) * usize::from(h) * 4 {
            return Pointer::Hidden;
        }
        Pointer::Shape { width: w, height: h, hot_x: p.hotspot_x.min(w - 1), hot_y: p.hotspot_y.min(h - 1), rgba: Arc::new(p.bitmap_data.clone()) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// With the step being taken.
    Connecting(String),
    Connected,
    Failed(Failure),
    /// Was connected, then the session ended; with the reason.
    Closed(String),
}

enum Command {
    Input(Vec<Operation>),
    /// The text that is in the clipboard here: offered to the other side.
    Clipboard(String),
    /// Another size for the remote desktop.
    Resize(u16, u16),
    Close,
}

/// What the clipboard channel reports while the server's data is worked through; the
/// answers are sent by the session's loop (the channel itself only takes notes).
#[derive(Debug)]
enum ClipEvent {
    /// The channel stands: the server may be told what is in the clipboard here.
    Ready,
    /// The server wants to know (again) what is on offer here.
    WantsFormats,
    /// Something was copied over there, in these formats.
    RemoteCopy(Vec<ClipboardFormat>),
    /// The server asks for the clipboard here in this format (someone pastes there).
    DataRequest(ClipboardFormatId),
    /// The text that was copied over there (None: the server had none after all).
    Data(Option<String>),
}

/// The clipboard channel's side towards this program.
#[derive(Debug)]
struct ClipNotes(Sender<ClipEvent>);

ironrdp_core::impl_as_any!(ClipNotes);

impl CliprdrBackend for ClipNotes {
    fn temporary_directory(&self) -> &str {
        // Files are not exchanged, so nothing is ever put there.
        ".cliprdr"
    }

    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::empty()
    }

    fn on_ready(&mut self) {
        let _ = self.0.send(ClipEvent::Ready);
    }

    fn on_request_format_list(&mut self) {
        let _ = self.0.send(ClipEvent::WantsFormats);
    }

    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}

    fn on_remote_copy(&mut self, available_formats: &[ClipboardFormat]) {
        let _ = self.0.send(ClipEvent::RemoteCopy(available_formats.to_vec()));
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        let _ = self.0.send(ClipEvent::DataRequest(request.format));
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        let text = if response.is_error() { None } else { response.to_unicode_string().ok() };
        let _ = self.0.send(ClipEvent::Data(text));
    }

    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}

    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}

    fn on_lock(&mut self, _: LockDataId) {}

    fn on_unlock(&mut self, _: LockDataId) {}
}

/// Text as it goes into a clipboard here: Windows ends lines with CR LF and the text
/// with a zero.
pub fn text_from_windows(text: &str) -> String {
    text.trim_end_matches('\0').replace("\r\n", "\n")
}

/// Text as Windows wants it in its clipboard: lines end with CR LF.
pub fn text_for_windows(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

struct Shared {
    status: Status,
    /// The certificate the machine showed (SHA-256 in hex), as soon as it is known.
    cert: Option<String>,
    size: (u16, u16),
    /// The newest picture: RGBA, 4 bytes a pixel, row by row.
    frame: Vec<u8>,
    /// Grows with every new picture; 0 = none yet.
    generation: u64,
    /// The text last copied on the other side, and a number that grows with each one.
    clip_text: String,
    clip_generation: u64,
    /// The number of the text `take_clipboard` handed out last.
    clip_taken: u64,
    /// The server takes another desktop size while the session runs.
    resizable: bool,
    /// The other side's pointer, and a number that grows with each change.
    pointer: Pointer,
    pointer_generation: u64,
}

/// Lets a thread sleep until there is a newer picture than the one it has, instead of
/// asking again and again. Closing wakes everyone for good.
#[derive(Default)]
struct Bell {
    state: Mutex<(u64, bool)>,
    rung: Condvar,
}

impl Bell {
    /// There is picture number `generation` now.
    fn ring(&self, generation: u64) {
        self.state.lock().unwrap().0 = generation;
        self.rung.notify_all();
    }

    /// Nothing more will come.
    fn close(&self) {
        self.state.lock().unwrap().1 = true;
        self.rung.notify_all();
    }

    /// Waits until the picture's number is above `after`, the session ended or the time
    /// is up; returns the number as it is then.
    fn wait(&self, after: u64, timeout: Duration) -> u64 {
        let guard = self.state.lock().unwrap();
        let (guard, _) = self.rung.wait_timeout_while(guard, timeout, |s| s.0 <= after && !s.1).unwrap();
        guard.0
    }
}

/// A running (or ended) connection. Dropping it ends the connection.
pub struct Session {
    shared: Arc<Mutex<Shared>>,
    commands: Sender<Command>,
    bell: Arc<Bell>,
    audio: Audio,
}

impl Session {
    /// Starts connecting; returns at once.
    pub fn start(target: Target) -> Session {
        let shared = Arc::new(Mutex::new(Shared {
            status: Status::Connecting("Verbindet …".into()),
            cert: None,
            size: (0, 0),
            frame: Vec::new(),
            generation: 0,
            clip_text: String::new(),
            clip_generation: 0,
            clip_taken: 0,
            resizable: false,
            pointer: Pointer::Default,
            pointer_generation: 0,
        }));
        let (tx, rx) = channel();
        let s = shared.clone();
        let bell = Arc::new(Bell::default());
        let ring = bell.clone();
        let audio = Audio::default();
        let sound = audio.clone();
        std::thread::spawn(move || {
            let result = run(&target, &s, rx, &ring, sound);
            // Whoever waits for a picture is told that none comes any more.
            ring.close();
            let end = match result {
                Ok(why) => Status::Closed(why),
                Err(f) => {
                    let was_connected = s.lock().unwrap().status == Status::Connected;
                    if was_connected {
                        Status::Closed(f.text())
                    } else {
                        Status::Failed(f)
                    }
                }
            };
            let mut sh = s.lock().unwrap();
            // A session the caller closed keeps saying so.
            if !matches!(sh.status, Status::Closed(_)) {
                sh.status = end;
            }
        });
        Session { shared, commands: tx, bell, audio }
    }

    /// The other side's sound, for the loudspeaker to take from ([`Audio::pull`]).
    /// Stays silent unless [`Target::audio`] was set.
    pub fn audio(&self) -> Audio {
        self.audio.clone()
    }

    /// Waits until there is a newer picture than number `after`, the session ended or
    /// the time is up; returns the newest picture's number as it is then.
    pub fn wait_frame(&self, after: u64, timeout: Duration) -> u64 {
        self.bell.wait(after, timeout)
    }

    pub fn status(&self) -> Status {
        self.shared.lock().unwrap().status.clone()
    }

    /// The certificate the machine showed (SHA-256 in hex); to be remembered once the
    /// sign-in went through.
    pub fn certificate(&self) -> Option<String> {
        self.shared.lock().unwrap().cert.clone()
    }

    /// The newest picture's number (0 = none yet) and its size.
    pub fn frame_info(&self) -> (u64, u16, u16) {
        let s = self.shared.lock().unwrap();
        (s.generation, s.size.0, s.size.1)
    }

    /// Copies the newest picture into `dst` (RGBA); returns its number, or 0 if there
    /// is none or `dst` is too small.
    pub fn copy_frame(&self, dst: &mut [u8]) -> u64 {
        let s = self.shared.lock().unwrap();
        if s.generation == 0 || dst.len() < s.frame.len() {
            return 0;
        }
        dst[..s.frame.len()].copy_from_slice(&s.frame);
        s.generation
    }

    fn send(&self, ops: Vec<Operation>) {
        let _ = self.commands.send(Command::Input(ops));
    }

    pub fn mouse_move(&self, x: u16, y: u16) {
        self.send(vec![Operation::MouseMove(MousePosition { x, y })]);
    }

    pub fn mouse_button(&self, button: MouseButton, down: bool) {
        self.send(vec![if down { Operation::MouseButtonPressed(button) } else { Operation::MouseButtonReleased(button) }]);
    }

    /// Wheel steps: positive = up (vertical) or right (horizontal).
    pub fn wheel(&self, vertical: bool, steps: i16) {
        self.send(vec![Operation::WheelRotations(WheelRotations { is_vertical: vertical, rotation_units: steps.saturating_mul(120) })]);
    }

    /// A key by its scan code (set 1; extended keys with 0xE000 added), pressed or released.
    pub fn key(&self, scancode: u16, down: bool) {
        let code = Scancode::from_u16(scancode);
        self.send(vec![if down { Operation::KeyPressed(code) } else { Operation::KeyReleased(code) }]);
    }

    /// A key pressed and released, with the modifiers held around it.
    pub fn tap(&self, scancode: u16, modifiers: &[u16]) {
        let mut ops: Vec<Operation> = modifiers.iter().map(|m| Operation::KeyPressed(Scancode::from_u16(*m))).collect();
        ops.push(Operation::KeyPressed(Scancode::from_u16(scancode)));
        ops.push(Operation::KeyReleased(Scancode::from_u16(scancode)));
        ops.extend(modifiers.iter().rev().map(|m| Operation::KeyReleased(Scancode::from_u16(*m))));
        self.send(ops);
    }

    /// Typed text, character by character, whatever the keyboard layout over there.
    pub fn text(&self, text: &str) {
        let mut ops = Vec::new();
        for c in text.chars() {
            match c {
                '\n' | '\r' => {
                    ops.push(Operation::KeyPressed(Scancode::from_u16(scan::ENTER)));
                    ops.push(Operation::KeyReleased(Scancode::from_u16(scan::ENTER)));
                }
                c => {
                    ops.push(Operation::UnicodeKeyPressed(c));
                    ops.push(Operation::UnicodeKeyReleased(c));
                }
            }
        }
        if !ops.is_empty() {
            self.send(ops);
        }
    }

    /// Offers this text to the other side as the clipboard's content: whoever pastes
    /// there gets it. An empty text takes the offer back.
    pub fn set_clipboard(&self, text: &str) {
        let _ = self.commands.send(Command::Clipboard(text.to_string()));
    }

    /// The number of the text last copied on the other side (0 = none yet); it grows
    /// with every copy there.
    pub fn clipboard_generation(&self) -> u64 {
        self.shared.lock().unwrap().clip_generation
    }

    /// The text last copied on the other side, with its number.
    pub fn clipboard(&self) -> (u64, String) {
        let s = self.shared.lock().unwrap();
        (s.clip_generation, s.clip_text.clone())
    }

    /// The text copied on the other side since the last call, once; None when there is
    /// nothing new.
    pub fn take_clipboard(&self) -> Option<String> {
        let mut s = self.shared.lock().unwrap();
        if s.clip_generation == s.clip_taken {
            return None;
        }
        s.clip_taken = s.clip_generation;
        Some(s.clip_text.clone())
    }

    /// The other side's pointer as it looks now, with a number that grows with every
    /// change (0 = nothing heard yet: the usual arrow).
    pub fn pointer(&self) -> (u64, Pointer) {
        let s = self.shared.lock().unwrap();
        (s.pointer_generation, s.pointer.clone())
    }

    /// Whether the server takes another desktop size while the session runs (known a
    /// moment after connecting). Without it `resize` does nothing.
    pub fn resizable(&self) -> bool {
        self.shared.lock().unwrap().resizable
    }

    /// Asks for another size of the remote desktop (pixels). The picture's size
    /// (`frame_info`) follows once the server has laid the desktop out anew.
    pub fn resize(&self, width: u16, height: u16) {
        let _ = self.commands.send(Command::Resize(width, height));
    }

    /// Ends the session.
    pub fn close(&self) {
        {
            let mut s = self.shared.lock().unwrap();
            if !matches!(s.status, Status::Closed(_) | Status::Failed(_)) {
                s.status = Status::Closed("Getrennt".into());
            }
        }
        let _ = self.commands.send(Command::Close);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close);
    }
}

/// Scan codes (set 1) of the keys a touch device needs besides text.
pub mod scan {
    pub const ESCAPE: u16 = 0x01;
    pub const BACKSPACE: u16 = 0x0E;
    pub const TAB: u16 = 0x0F;
    pub const ENTER: u16 = 0x1C;
    pub const CONTROL: u16 = 0x1D;
    pub const SHIFT: u16 = 0x2A;
    pub const ALT: u16 = 0x38;
    pub const SPACE: u16 = 0x39;
    pub const F1: u16 = 0x3B; // F2 … F10 follow: 0x3C … 0x44
    pub const F11: u16 = 0x57;
    pub const F12: u16 = 0x58;
    pub const HOME: u16 = 0xE047;
    pub const UP: u16 = 0xE048;
    pub const PAGE_UP: u16 = 0xE049;
    pub const LEFT: u16 = 0xE04B;
    pub const RIGHT: u16 = 0xE04D;
    pub const END: u16 = 0xE04F;
    pub const DOWN: u16 = 0xE050;
    pub const PAGE_DOWN: u16 = 0xE051;
    pub const INSERT: u16 = 0xE052;
    pub const DELETE: u16 = 0xE053;
    pub const WINDOWS: u16 = 0xE05B;

    /// The key a letter or digit sits on (US positions), for shortcuts like Ctrl+C. A
    /// machine with a German layout has Y and Z the other way round.
    pub fn letter(ch: char) -> Option<u16> {
        const ROWS: [(&str, u16); 4] = [("1234567890", 0x02), ("qwertyuiop", 0x10), ("asdfghjkl", 0x1E), ("zxcvbnm", 0x2C)];
        let ch = ch.to_ascii_lowercase();
        ROWS.iter().find_map(|(row, first)| row.find(ch).map(|i| first + i as u16))
    }
}

fn step(shared: &Arc<Mutex<Shared>>, text: &str) {
    let mut s = shared.lock().unwrap();
    if matches!(s.status, Status::Connecting(_)) {
        s.status = Status::Connecting(text.into());
    }
}

fn closed_by_caller(shared: &Arc<Mutex<Shared>>) -> bool {
    matches!(shared.lock().unwrap().status, Status::Closed(_))
}

/// SHA-256 of a certificate (DER), in hex.
pub fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der).iter().map(|b| format!("{b:02x}")).collect()
}

/// The decision about the machine's certificate: the first one is taken (and
/// reported, to be remembered), the remembered one is fine, another one is not.
pub fn certificate_verdict(known: Option<&str>, shown: &str) -> Result<(), Failure> {
    match known.map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) if !k.eq_ignore_ascii_case(shown) => Err(Failure::CertificateChanged { known: k.to_lowercase(), shown: shown.to_string() }),
        _ => Ok(()),
    }
}

/// A desktop size the protocol takes: within its limits, the width a multiple of four.
pub fn desktop_size(width: u16, height: u16) -> (u16, u16) {
    let w = if width == 0 { 1280 } else { width }.clamp(640, 4096) & !3;
    let h = if height == 0 { 800 } else { height }.clamp(480, 2304) & !1;
    (w, h)
}

/// Kerberos would need to ask a domain controller over the network; this client signs
/// in with NTLM only, which never does.
struct NoNetwork;

impl NetworkClient for NoNetwork {
    fn send(&self, _request: &NetworkRequest) -> ironrdp_connector::sspi::Result<Vec<u8>> {
        Err(ironrdp_connector::sspi::Error::new(
            ironrdp_connector::sspi::ErrorKind::NoAuthenticatingAuthority,
            "Kerberos is not supported by this client",
        ))
    }
}

/// How this device calls itself towards the server (at most 15 characters).
fn client_name(t: &Target) -> String {
    if t.client_name.trim().is_empty() { "Remotes-Commander".into() } else { t.client_name.chars().take(15).collect() }
}

fn config(t: &Target) -> ironrdp_connector::Config {
    let (width, height) = desktop_size(t.width, t.height);
    ironrdp_connector::Config {
        desktop_size: DesktopSize { width, height },
        monitor_layout: None,
        desktop_scale_factor: scale_factor(t.scale),
        desktop_physical_size: None,
        desktop_orientation: None,
        // The device factor knows only three steps.
        device_scale_factor: match scale_factor(t.scale) {
            0 => None,
            f if f < 120 => Some(100),
            f if f < 160 => Some(140),
            _ => Some(180),
        },
        monitor_extended_layout: None,
        relative_mouse_input: false,
        // With CredSSP the sign-in happens before the session (NLA); plain TLS is
        // the fallback a server may choose if it doesn't ask for NLA.
        enable_tls: true,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        credentials: Credentials::UsernamePassword { username: t.user.clone(), password: t.password.clone() },
        domain: t.domain.clone().filter(|d| !d.trim().is_empty()),
        client_build: 0,
        client_name: client_name(t),
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_functional_keys_count: 12,
        keyboard_layout: 0,
        connection_type: ironrdp_pdu::gcc::ConnectionType::Lan,
        ime_file_name: String::new(),
        bitmap: None,
        dig_product_id: String::new(),
        client_dir: "C:\\Windows\\System32\\mstscax.dll".to_owned(),
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: ironrdp_pdu::rdp::capability_sets::RailSupportLevel::empty(),
        platform: platform(),
        hardware_id: None,
        request_data: None,
        // Sign in with the account given, without the server's own sign-in screen: with NLA
        // the server has the credentials already, without it (xrdp, older machines) it takes
        // them from here – as mstsc does when the password is known. Over TLS only.
        autologon: true,
        // The server sends its sound here (rdpsnd) instead of playing it over there.
        enable_audio_playback: t.audio,
        enable_audio_capture: false,
        performance_flags: PerformanceFlags::default(),
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        compression_type: None,
        // The server's pointer shapes come as pictures of their own (Session::pointer):
        // the program draws them where its pointer is, not baked into the desktop.
        enable_server_pointer: true,
        pointer_software_rendering: false,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
    }
}

/// A new look of the other side's pointer; the same one again changes nothing.
fn set_pointer(shared: &Mutex<Shared>, pointer: Pointer) {
    let mut s = shared.lock().unwrap();
    if s.pointer != pointer {
        s.pointer = pointer;
        s.pointer_generation += 1;
    }
}

fn platform() -> MajorPlatformType {
    if cfg!(target_os = "ios") {
        MajorPlatformType::IOS
    } else if cfg!(target_os = "macos") {
        MajorPlatformType::MACINTOSH
    } else if cfg!(windows) {
        MajorPlatformType::WINDOWS
    } else {
        MajorPlatformType::UNIX
    }
}

type Tls = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;
type Framed = ironrdp_blocking::Framed<Tls>;

fn unreachable(e: &std::io::Error) -> Failure {
    use std::io::ErrorKind as K;
    Failure::Unreachable(match e.kind() {
        K::TimedOut | K::WouldBlock => "keine Antwort (Zeitüberschreitung)".into(),
        K::ConnectionRefused => "abgelehnt – auf dem Port lauscht kein Dienst".into(),
        _ => e.to_string(),
    })
}

/// What a failed sign-in or handshake means, from IronRDP's error.
fn connect_failure(e: &ironrdp_connector::ConnectorError) -> Failure {
    let text = format!("{e:?}").to_lowercase();
    let denied = ["logon_failure", "logonfailure", "logon failure", "access denied", "accessdenied", "account", "unknown_credentials", "credssp", "ntlm", "sspi"];
    if denied.iter().any(|d| text.contains(d)) {
        Failure::SignIn("Benutzer oder Kennwort stimmt nicht, oder das Konto darf sich nicht per Remotedesktop anmelden.".into())
    } else {
        Failure::Handshake(format!("{e}"))
    }
}

fn connect(t: &Target, shared: &Arc<Mutex<Shared>>, clip: Sender<ClipEvent>, audio: Audio) -> Result<(ConnectionResult, Framed), Failure> {
    let port = if t.port == 0 { 3389 } else { t.port };
    let host = t.host.trim().to_string();
    step(shared, &format!("Verbindet mit {host} …"));
    let addr = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|_| Failure::Unreachable(format!("{host} lässt sich nicht auflösen")))?
        .next()
        .ok_or_else(|| Failure::Unreachable(format!("{host} lässt sich nicht auflösen")))?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(8)).map_err(|e| unreachable(&e))?;
    let _ = tcp.set_nodelay(true);
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(15)));
    let local = tcp.local_addr().map_err(|e| unreachable(&e))?;

    let mut framed = ironrdp_blocking::Framed::new(tcp);
    let mut connector = ClientConnector::new(config(t), local)
        // The clipboard.
        .with_static_channel(CliprdrClient::new(Box::new(ClipNotes(clip))))
        // Dynamic channels, of which this client opens one: the size of the desktop.
        .with_static_channel(DrdynvcClient::new().with_dynamic_channel(DisplayControlClient::new(|_| Ok(Vec::new()))));
    // The sound, when it is to play here.
    if t.audio {
        connector = connector.with_static_channel(ironrdp_rdpsnd::client::Rdpsnd::new(Box::new(audio::SoundSink::new(audio))));
        // Without "rdpdr" Windows answers with "Kein Audiogerät installiert": it makes its
        // Remote Audio device only for a client that also announces device redirection
        // (FreeRDP and IronRDP's own client load it for sound, too). No drives, no smart
        // cards – the channel is just there.
        connector = connector.with_static_channel(ironrdp_rdpdr::Rdpdr::new(Box::new(ironrdp_rdpdr::NoopRdpdrBackend), client_name(t)));
    }
    let upgrade = ironrdp_blocking::connect_begin(&mut framed, &mut connector).map_err(|e| connect_failure(&e))?;

    step(shared, "Sichert die Verbindung …");
    let tcp = framed.into_inner_no_leftover();
    let (tls, cert_der, public_key) = tls_upgrade(tcp, &host)?;
    let shown = fingerprint(&cert_der);
    shared.lock().unwrap().cert = Some(shown.clone());
    // Before anything about the account goes over the line.
    certificate_verdict(t.known_cert.as_deref(), &shown)?;

    step(shared, "Anmeldung …");
    let upgraded = ironrdp_blocking::mark_as_upgraded(upgrade, &mut connector);
    let mut framed = ironrdp_blocking::Framed::new(tls);
    let outcome = ironrdp_blocking::connect_finalize(upgraded, connector, &mut framed, &mut NoNetwork, host.into(), public_key, None)
        .map_err(|e| connect_failure(&e))?;
    let result = outcome.into_connected().map_err(|e| Failure::Handshake(format!("{e}")))?;
    Ok((result, framed))
}

fn tls_upgrade(stream: TcpStream, host: &str) -> Result<(Tls, Vec<u8>, Vec<u8>), Failure> {
    let bad = |what: &str| Failure::Handshake(format!("TLS: {what}"));
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| bad(&e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(danger::AnyCertificate))
        .with_no_client_auth();
    // CredSSP ties the sign-in to this very TLS session; resumption is not supported.
    config.resumption = rustls::client::Resumption::disabled();
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|_| bad("der Name des Rechners ist kein gültiger Servername"))?;
    let client = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| bad(&e.to_string()))?;
    let mut tls = rustls::StreamOwned::new(client, stream);
    // Moves the handshake forward so the certificate is there.
    tls.flush().map_err(|e| bad(&e.to_string()))?;
    let cert = tls.conn.peer_certificates().and_then(|c| c.first()).ok_or_else(|| bad("der Rechner hat kein Zertifikat gezeigt"))?.to_vec();
    let key = public_key(&cert).ok_or_else(|| bad("das Zertifikat ist nicht lesbar"))?;
    Ok((tls, cert, key))
}

/// The server's public key out of its certificate: CredSSP signs it into the sign-in,
/// so nobody in between can pass the sign-in on.
fn public_key(cert: &[u8]) -> Option<Vec<u8>> {
    use x509_cert::der::Decode as _;
    let cert = x509_cert::Certificate::from_der(cert).ok()?;
    Some(cert.tbs_certificate.subject_public_key_info.subject_public_key.as_bytes()?.to_owned())
}

/// Connects, then pumps the session until it ends. Ok = ended in an orderly way.
fn run(t: &Target, shared: &Arc<Mutex<Shared>>, commands: Receiver<Command>, bell: &Bell, audio: Audio) -> Result<String, Failure> {
    let (clip_tx, clip_events) = channel();
    let (result, mut framed) = connect(t, shared, clip_tx, audio)?;
    if closed_by_caller(shared) {
        return Ok("Getrennt".into());
    }
    let (width, height) = (result.desktop_size.width, result.desktop_size.height);
    let mut image = DecodedImage::new(PixelFormat::RgbA32, width, height);
    let mut stage = ActiveStageBuilder {
        static_channels: result.static_channels,
        user_channel_id: result.user_channel_id,
        io_channel_id: result.io_channel_id,
        message_channel_id: result.message_channel_id,
        share_id: result.share_id,
        compression_type: result.compression_type,
        enable_server_pointer: result.enable_server_pointer,
        pointer_software_rendering: result.pointer_software_rendering,
    }
    .build();
    {
        let mut s = shared.lock().unwrap();
        s.size = (width, height);
        if matches!(s.status, Status::Connecting(_)) {
            s.status = Status::Connected;
        }
    }
    // Short waits from here on, so input goes out between the server's updates.
    let _ = framed.get_inner_mut().0.sock.set_read_timeout(Some(Duration::from_millis(15)));

    let lost = |e: &dyn std::fmt::Display| Failure::Ended(format!("Die Verbindung wurde getrennt ({e})."));
    let (io_channel_id, user_channel_id) = (result.io_channel_id, result.user_channel_id);
    // The clipboard here as the other side knows it, and whether its channel stands.
    let mut clip_text = String::new();
    let mut clip_ready = false;
    // A size asked for before the server said it takes sizes.
    let mut wanted_size: Option<(u16, u16)> = None;
    let mut size_asked_at = Instant::now();
    let mut input = Database::new();
    let mut dirty = false;
    let mut published = Instant::now() - Duration::from_secs(1);
    loop {
        // What the caller wants sent.
        loop {
            match commands.try_recv() {
                Ok(Command::Input(ops)) => {
                    let events = input.apply(ops);
                    for out in stage.process_fastpath_input(&mut image, &events).map_err(|e| lost(&e))? {
                        match out {
                            ActiveStageOutput::ResponseFrame(frame) => framed.write_all(&frame).map_err(|e| lost(&e))?,
                            ActiveStageOutput::GraphicsUpdate(_) => dirty = true,
                            _ => {}
                        }
                    }
                }
                Ok(Command::Clipboard(text)) => {
                    clip_text = text_for_windows(&text);
                    if clip_ready {
                        offer_clipboard(&mut stage, &mut framed, &clip_text).map_err(|e| lost(&e))?;
                    }
                }
                Ok(Command::Resize(w, h)) => {
                    wanted_size = Some((w, h));
                    size_asked_at = Instant::now();
                }
                Ok(Command::Close) | Err(TryRecvError::Disconnected) => {
                    if let Ok(outs) = stage.graceful_shutdown() {
                        for out in outs {
                            if let ActiveStageOutput::ResponseFrame(frame) = out {
                                let _ = framed.write_all(&frame);
                            }
                        }
                    }
                    // End TLS properly too, so the server sees an orderly goodbye.
                    let tls = framed.get_inner_mut().0;
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                    return Ok("Getrennt".into());
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        // What the server sends.
        match framed.read_pdu() {
            Ok((action, payload)) => {
                for out in stage.process(&mut image, action, &payload, None).map_err(|e| lost(&e))? {
                    match out {
                        ActiveStageOutput::ResponseFrame(frame) => framed.write_all(&frame).map_err(|e| lost(&e))?,
                        ActiveStageOutput::GraphicsUpdate(_) => dirty = true,
                        ActiveStageOutput::Terminate(reason) => return Ok(format!("Die Sitzung wurde beendet: {}", reason.description())),
                        ActiveStageOutput::PointerDefault => set_pointer(shared, Pointer::Default),
                        ActiveStageOutput::PointerHidden => set_pointer(shared, Pointer::Hidden),
                        ActiveStageOutput::PointerBitmap(p) => set_pointer(shared, Pointer::from_decoded(&p)),
                        // The server lays the desktop out anew (another size): the session
                        // is set up again on the same connection, with a picture of that size.
                        ActiveStageOutput::DeactivateAll => {
                            let size = reactivate(t, &mut stage, &mut framed, io_channel_id, user_channel_id).map_err(|e| lost(&e))?;
                            image = DecodedImage::new(PixelFormat::RgbA32, size.0, size.1);
                            let mut s = shared.lock().unwrap();
                            s.size = size;
                            s.frame.clear();
                            s.frame.extend_from_slice(image.data());
                            s.generation += 1;
                            bell.ring(s.generation);
                            dirty = false;
                        }
                        _ => {}
                    }
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(lost(&e)),
        }
        // What the clipboard channel noted while that was worked through.
        while let Ok(event) = clip_events.try_recv() {
            match event {
                ClipEvent::Ready => {
                    clip_ready = true;
                    offer_clipboard(&mut stage, &mut framed, &clip_text).map_err(|e| lost(&e))?;
                }
                ClipEvent::WantsFormats => offer_clipboard(&mut stage, &mut framed, &clip_text).map_err(|e| lost(&e))?,
                // Text copied over there is fetched at once, so it is here when wanted.
                ClipEvent::RemoteCopy(formats) => {
                    if formats.iter().any(|f| f.id == ClipboardFormatId::CF_UNICODETEXT) {
                        clip_send(&mut stage, &mut framed, |c| c.initiate_paste(ClipboardFormatId::CF_UNICODETEXT)).map_err(|e| lost(&e))?;
                    }
                }
                ClipEvent::DataRequest(format) => {
                    let answer = if format == ClipboardFormatId::CF_UNICODETEXT && !clip_text.is_empty() {
                        OwnedFormatDataResponse::new_unicode_string(&clip_text)
                    } else {
                        OwnedFormatDataResponse::new_error()
                    };
                    clip_send(&mut stage, &mut framed, |c| c.submit_format_data(answer)).map_err(|e| lost(&e))?;
                }
                ClipEvent::Data(Some(text)) => {
                    let mut s = shared.lock().unwrap();
                    s.clip_text = text_from_windows(&text);
                    s.clip_generation += 1;
                }
                ClipEvent::Data(None) => {}
            }
        }
        // Another size, as soon as the server takes sizes (it says so a moment after
        // the session stands; a server that never does is not asked for ever).
        match stage.display_control_ready() {
            Some(true) => {
                shared.lock().unwrap().resizable = true;
                if let Some((w, h)) = wanted_size.take() {
                    let (w, h) = resize_size(w, h);
                    let scale = Some(scale_factor(t.scale)).filter(|f| *f > 0);
                    if let Some(frame) = stage.encode_resize(w, h, scale, None) {
                        framed.write_all(&frame.map_err(|e| lost(&e))?).map_err(|e| lost(&e))?;
                    }
                }
            }
            _ if wanted_size.is_some() && size_asked_at.elapsed() > Duration::from_secs(20) => wanted_size = None,
            _ => {}
        }
        // The picture, at most about thirty times a second.
        if dirty && published.elapsed() >= Duration::from_millis(33) {
            let mut s = shared.lock().unwrap();
            s.frame.clear();
            s.frame.extend_from_slice(image.data());
            s.generation += 1;
            bell.ring(s.generation);
            dirty = false;
            published = Instant::now();
        }
    }
}

/// The size asked of the server: what the Display Control channel takes (200 to 8192,
/// the width even).
pub fn resize_size(width: u16, height: u16) -> (u32, u32) {
    MonitorLayoutEntry::adjust_display_size(u32::from(width), u32::from(height))
}

/// Tells the server what the clipboard here holds: text, or nothing.
fn offer_clipboard(stage: &mut ironrdp_session::ActiveStage, framed: &mut Framed, text: &str) -> Result<(), String> {
    let formats: &[ClipboardFormat] = if text.is_empty() { &[] } else { &[ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)] };
    clip_send(stage, framed, |c| c.initiate_copy(formats))
}

/// One step on the clipboard channel, and what it wants sent.
fn clip_send<F>(stage: &mut ironrdp_session::ActiveStage, framed: &mut Framed, step: F) -> Result<(), String>
where
    F: FnOnce(&mut CliprdrClient) -> ironrdp_pdu::PduResult<ironrdp_cliprdr::CliprdrSvcMessages<ironrdp_cliprdr::Client>>,
{
    // A server without the channel: nothing to do.
    let Some(clip) = stage.get_svc_processor_mut::<CliprdrClient>() else { return Ok(()) };
    let messages = step(clip).map_err(|e| e.to_string())?;
    let frame = stage.process_svc_processor_messages(messages).map_err(|e| e.to_string())?;
    framed.write_all(&frame).map_err(|e| e.to_string())
}

/// The server took the session apart to lay the desktop out anew (Deactivation-
/// Reactivation): capabilities and finalization run again on the same connection.
/// Returns the desktop's new size.
fn reactivate(t: &Target, stage: &mut ironrdp_session::ActiveStage, framed: &mut Framed, io_channel_id: u16, user_channel_id: u16) -> Result<(u16, u16), String> {
    let mut sequence = ConnectionActivationSequence::new(config(t), io_channel_id, user_channel_id);
    let mut buf = WriteBuf::new();
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        if let ConnectionActivationState::Finalized { desktop_size, share_id, static_channel_chunk_size, enable_server_pointer, pointer_software_rendering, .. } =
            sequence.connection_activation_state()
        {
            if !stage.reactivate(io_channel_id, user_channel_id, share_id, enable_server_pointer, pointer_software_rendering, static_channel_chunk_size) {
                return Err("der Server nennt eine unbrauchbare Kanalgröße".into());
            }
            return Ok((desktop_size.width, desktop_size.height));
        }
        buf.clear();
        let written = match sequence.next_pdu_hint() {
            Some(hint) => {
                // The socket waits only briefly (so input goes out in between): ask again
                // until the server's part is there.
                let pdu = loop {
                    match framed.read_by_hint(hint) {
                        Ok(pdu) => break pdu,
                        Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                            if Instant::now() > end {
                                return Err("der Server hat die neue Größe nicht zu Ende ausgehandelt".into());
                            }
                        }
                        Err(e) => return Err(e.to_string()),
                    }
                };
                sequence.step(&pdu, framed.last_read_at(), &mut buf).map_err(|e| e.to_string())?
            }
            None => sequence.step_no_input(&mut buf).map_err(|e| e.to_string())?,
        };
        if let Some(len) = written.size() {
            framed.write_all(&buf[..len]).map_err(|e| e.to_string())?;
        }
    }
}

mod danger {
    //! Windows machines sign their own certificates, so the public authorities have
    //! nothing to say about them. Trust comes from remembering the certificate
    //! (`certificate_verdict`), which is checked right after the handshake.
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{DigitallySignedStruct, Error, SignatureScheme};

    #[derive(Debug)]
    pub(super) struct AnyCertificate;

    impl ServerCertVerifier for AnyCertificate {
        fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, Error> {
            Ok(ServerCertVerified::assertion())
        }

        fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
            rustls::crypto::verify_tls12_signature(message, cert, dss, &rustls::crypto::ring::default_provider().signature_verification_algorithms)
        }

        fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
            rustls::crypto::verify_tls13_signature(message, cert, dss, &rustls::crypto::ring::default_provider().signature_verification_algorithms)
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            rustls::crypto::ring::default_provider().signature_verification_algorithms.supported_schemes()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pointer_shape_is_taken_with_its_click_point() {
        use ironrdp_graphics::pointer::DecodedPointer;
        let p = DecodedPointer { width: 2, height: 3, hotspot_x: 1, hotspot_y: 9, bitmap_data: vec![7; 2 * 3 * 4] };
        match Pointer::from_decoded(&p) {
            Pointer::Shape { width: 2, height: 3, hot_x: 1, hot_y: 2, rgba } => assert_eq!(rgba.len(), 24),
            other => panic!("{other:?}"),
        }
        // Too few bytes or no size: nothing to draw.
        assert_eq!(Pointer::from_decoded(&DecodedPointer { width: 4, height: 4, hotspot_x: 0, hotspot_y: 0, bitmap_data: vec![0; 8] }), Pointer::Hidden);
        assert_eq!(Pointer::from_decoded(&DecodedPointer { width: 0, height: 4, hotspot_x: 0, hotspot_y: 0, bitmap_data: vec![] }), Pointer::Hidden);
    }

    #[test]
    fn the_first_certificate_is_taken_and_another_one_is_not() {
        assert_eq!(certificate_verdict(None, "aa11"), Ok(()));
        assert_eq!(certificate_verdict(Some(""), "aa11"), Ok(()));
        assert_eq!(certificate_verdict(Some("AA11"), "aa11"), Ok(()));
        assert_eq!(certificate_verdict(Some("aa11"), "bb22"), Err(Failure::CertificateChanged { known: "aa11".into(), shown: "bb22".into() }));
    }

    #[test]
    fn the_fingerprint_is_the_sha256() {
        assert_eq!(fingerprint(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn scale_factors_the_protocol_takes() {
        assert_eq!([0, 100, 99, 150, 200, 900].map(scale_factor), [0, 0, 0, 150, 200, 500]);
        let c = config(&Target { scale: 200, ..Default::default() });
        assert_eq!((c.desktop_scale_factor, c.device_scale_factor), (200, Some(180)));
        let c = config(&Target::default());
        assert_eq!((c.desktop_scale_factor, c.device_scale_factor), (0, None));
    }

    #[test]
    fn desktop_sizes_the_protocol_takes() {
        assert_eq!(desktop_size(0, 0), (1280, 800));
        assert_eq!(desktop_size(1366, 1023), (1364, 1022));
        assert_eq!(desktop_size(100, 100), (640, 480));
        assert_eq!(desktop_size(9000, 9000), (4096, 2304));
    }

    #[test]
    fn clipboard_text_between_here_and_windows() {
        assert_eq!(text_for_windows("eins\nzwei"), "eins\r\nzwei");
        // Text that already has Windows' line ends is not doubled.
        assert_eq!(text_for_windows("eins\r\nzwei\n"), "eins\r\nzwei\r\n");
        assert_eq!(text_from_windows("eins\r\nzwei\0"), "eins\nzwei");
        assert_eq!(text_from_windows(""), "");
    }

    #[test]
    fn letters_by_their_key() {
        assert_eq!(scan::letter('c'), Some(0x2E));
        assert_eq!(scan::letter('V'), Some(0x2F));
        assert_eq!(scan::letter('1'), Some(0x02));
        assert_eq!(scan::letter('ä'), None);
    }

    #[test]
    fn sizes_the_display_channel_takes() {
        assert_eq!(resize_size(1024, 768), (1024, 768));
        // Odd widths are not allowed, and nothing under 200.
        assert_eq!(resize_size(1025, 768), (1024, 768));
        assert_eq!(resize_size(10, 10), (200, 200));
    }

    #[test]
    fn a_machine_that_is_not_there_fails_with_a_reason_and_no_picture() {
        // A port on this computer with nothing behind it: no network is touched.
        let s = Session::start(Target { host: "127.0.0.1".into(), port: 9, user: "x".into(), password: "y".into(), ..Default::default() });
        let mut last = s.status();
        for _ in 0..150 {
            last = s.status();
            if matches!(last, Status::Failed(_)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(matches!(last, Status::Failed(Failure::Unreachable(_))), "{last:?}");
        assert_eq!(s.frame_info(), (0, 0, 0));
        assert_eq!(s.copy_frame(&mut [0u8; 16]), 0);
        // Input into a session that isn't connected is dropped without harm.
        s.mouse_move(10, 10);
        s.text("abc\n");
        s.set_clipboard("kommt nicht an");
        s.resize(1024, 768);
        assert_eq!(s.clipboard(), (0, String::new()));
        assert_eq!(s.take_clipboard(), None);
        assert!(!s.resizable());
        s.close();
    }
}
