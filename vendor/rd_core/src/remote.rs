//! A controlling session with a peer over the relay: password login, the
//! video stream (VP8/VP9), and mouse and keyboard input. Message layout from
//! the public RustDesk source (AGPL-3.0; 1.5.3, libs/base/protos/message.proto), see
//! HERKUNFT.md.

use crate::codec::{is_timeout, FrameReader, FrameWriter};
use crate::options::SessionOptions;
use crate::proto::{self, Writer};
use crate::rendezvous::{RelayLink, CLIENT_VERSION};
use crate::session::Failure;
use crate::vpx::{self, Codec, Decoder, Picture};
use sha2::{Digest, Sha256};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Fields of the peer-to-peer Message.
pub mod msg {
    pub const TEST_DELAY: u32 = 5;
    pub const VIDEO_FRAME: u32 = 6;
    pub const LOGIN_REQUEST: u32 = 7;
    pub const LOGIN_RESPONSE: u32 = 8;
    pub const MOUSE_EVENT: u32 = 10;
    pub const CURSOR_DATA: u32 = 12;
    pub const CURSOR_POSITION: u32 = 13;
    pub const CURSOR_ID: u32 = 14;
    pub const KEY_EVENT: u32 = 15;
    pub const CLIPBOARD: u32 = 16;
    pub const MISC: u32 = 19;
    pub const AUTH_2FA: u32 = 27;
}

/// Misc fields.
mod misc {
    pub const CHAT_MESSAGE: u32 = 4;
    pub const SWITCH_DISPLAY: u32 = 5;
    pub const OPTION: u32 = 7;
    pub const CLOSE_REASON: u32 = 9;
    pub const REFRESH_VIDEO: u32 = 10;
    pub const RESTART_REMOTE_DEVICE: u32 = 14;
}

/// OptionMessage field for blocking the peer's own mouse and keyboard.
const OPTION_BLOCK_INPUT: u32 = 5;

/// RustDesk compresses clipboard text and pointer images with zstd.
fn unpack(data: &[u8]) -> Option<Vec<u8>> {
    zstd::stream::decode_all(data).ok()
}

/// RustDesk's ControlKey numbers for the keys this client sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlKey {
    Alt = 1,
    Backspace = 2,
    CapsLock = 3,
    Control = 4,
    Delete = 5,
    DownArrow = 6,
    End = 7,
    Escape = 8,
    F1 = 9,
    F2 = 10,
    F3 = 11,
    F4 = 12,
    F5 = 13,
    F6 = 14,
    F7 = 15,
    F8 = 16,
    F9 = 17,
    F10 = 18,
    F11 = 19,
    F12 = 20,
    Home = 21,
    LeftArrow = 22,
    Meta = 23,
    PageDown = 25,
    PageUp = 26,
    Return = 27,
    RightArrow = 28,
    Shift = 29,
    Space = 30,
    Tab = 31,
    UpArrow = 32,
    Insert = 58,
    CtrlAltDel = 100,
    LockScreen = 101,
}

#[derive(Clone, Debug, Default)]
pub struct DisplayInfo {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct PeerInfo {
    pub username: String,
    pub hostname: String,
    pub platform: String,
    pub version: String,
    pub displays: Vec<DisplayInfo>,
    pub current_display: usize,
}

impl PeerInfo {
    fn parse(b: &[u8]) -> Option<Self> {
        let f = proto::parse(b)?;
        let displays = f
            .all_bytes(4)
            .into_iter()
            .filter_map(|d| {
                let d = proto::parse(d)?;
                Some(DisplayInfo {
                    x: d.sint(1),
                    y: d.sint(2),
                    width: d.varint(3) as i32,
                    height: d.varint(4) as i32,
                    name: d.string(5),
                })
            })
            .collect();
        Some(Self {
            username: f.string(1),
            hostname: f.string(2),
            platform: f.string(3),
            version: f.string(7),
            displays,
            current_display: f.varint(5) as usize,
        })
    }

    pub fn display(&self) -> DisplayInfo {
        self.displays.get(self.current_display).cloned().unwrap_or_default()
    }
}

/// sha256(sha256(password + salt) + challenge), as RustDesk hashes it.
pub fn password_hash(password: &str, salt: &str, challenge: &str) -> Vec<u8> {
    let first = Sha256::new().chain_update(password.as_bytes()).chain_update(salt.as_bytes()).finalize();
    Sha256::new().chain_update(first).chain_update(challenge.as_bytes()).finalize().to_vec()
}

fn message(field: u32, inner: &Writer) -> Vec<u8> {
    let mut m = Writer::new();
    m.always_bytes(field, &inner.buf);
    m.buf
}

fn fail_io(e: std::io::Error) -> Failure {
    if is_timeout(&e) {
        Failure::Timeout
    } else {
        Failure::RelayFailed
    }
}

/// What a login ends with: the session, or the peer asking for its second factor.
pub enum LoginOutcome {
    /// The last one: what the peer handed over so this device is let in without the
    /// 2FA code next time (only after a login that asked for it).
    Ok(PeerInfo, FrameReader, Controller, Option<TrustToken>),
    /// The password was right; the peer wants the 2FA code (`wrong`: the last code wasn't).
    Need2fa(Pending2fa, bool),
}

/// What a peer hands a device it was told to trust (RustDesk 1.5.1 and later, "trusted
/// device V2"): shown at the next login, it lets the device in without the 2FA code,
/// for as long as the peer's setting says (1, 7, 30 or 90 days, or without end).
///
/// It belongs to one peer: it is kept with that peer's long-term key and shown only to
/// a peer that proved to hold this key, over the encrypted link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustToken {
    pub peer_pk: [u8; 32],
    pub token: [u8; 32],
}

impl TrustToken {
    /// As the app keeps it: the peer's key and the token, in hex, with a colon between.
    pub fn text(&self) -> String {
        let hex = |b: &[u8; 32]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        format!("{}:{}", hex(&self.peer_pk), hex(&self.token))
    }

    pub fn parse(text: &str) -> Option<TrustToken> {
        fn unhex(s: &str) -> Option<[u8; 32]> {
            let s = s.trim();
            if s.len() != 64 || !s.is_ascii() {
                return None;
            }
            let mut out = [0u8; 32];
            for (i, b) in out.iter_mut().enumerate() {
                *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
            }
            Some(out)
        }
        let (pk, token) = text.split_once(':')?;
        Some(TrustToken { peer_pk: unhex(pk)?, token: unhex(token)? })
    }
}

/// The trust part of a login request: that this client knows the token scheme (field
/// 19), and the token kept for this very peer (field 18). Nothing of it without a peer
/// whose key was checked – the peer wouldn't take it, and the token would travel in
/// the clear.
fn trust_fields(req: &mut Writer, peer_pk: Option<[u8; 32]>, kept: Option<&TrustToken>) {
    let Some(pk) = peer_pk else { return };
    if let Some(t) = kept.filter(|t| t.peer_pk == pk) {
        req.bytes(18, &t.token);
    }
    req.bool(19, true);
}

/// The token in a login response (field 5), tied to the peer it came from.
fn issued_token(response: &proto::Fields, peer_pk: Option<[u8; 32]>) -> Option<TrustToken> {
    let token: [u8; 32] = response.bytes(5)?.try_into().ok()?;
    Some(TrustToken { peer_pk: peer_pk?, token })
}

/// `Auth2FA`: the code, and whether the peer should trust this device from now on.
/// Peers before 1.5.1 read the wish off the device id being there (field 2), later ones
/// off the flag (field 3).
fn auth_2fa(code: &str, hwid: &[u8], trust: bool) -> Writer {
    let mut a = Writer::new();
    a.string(1, code.trim());
    if trust {
        a.bytes(2, hwid);
    }
    a.bool(3, trust);
    a
}

/// A login waiting for its 2FA code; the link stays open meanwhile.
pub struct Pending2fa {
    reader: FrameReader,
    writer: FrameWriter,
    hwid: Vec<u8>,
    flags: (bool, bool, bool),
    peer_pk: Option<[u8; 32]>,
}

impl Pending2fa {
    /// Sends the code. With `trust` the peer is asked to let this device in without the
    /// code from now on; what it hands over for that comes back with the login.
    pub fn submit(mut self, code: &str, trust: bool) -> Result<LoginOutcome, Failure> {
        let a = auth_2fa(code, &self.hwid, trust);
        self.writer.send(&message(msg::AUTH_2FA, &a)).map_err(fail_io)?;
        await_login(self.reader, self.writer, self.hwid, self.flags, self.peer_pk)
    }
}

/// Logs in with the password. A device the peer was told to trust (after a 2FA login)
/// is let in without the code: `trust` is the token kept from that login (peers from
/// 1.5.1 on), `hwid` identifies the device to older peers.
#[allow(clippy::too_many_arguments)]
pub fn login(
    link: RelayLink,
    challenge: &(String, String),
    password: &str,
    opts: &SessionOptions,
    my_name: &str,
    hwid: &[u8],
    trust: Option<&TrustToken>,
    file_transfer: bool,
) -> Result<LoginOutcome, Failure> {
    let peer_id = link.peer_id.clone();
    // The peer's key counts only once the link is encrypted with it.
    let peer_pk = link.peer_pk.filter(|_| link.stream.is_secured());
    let (reader, mut writer) = link.stream.split().map_err(|_| Failure::RelayFailed)?;
    let option = opts.option_message(vpx::available(), vpx::available());
    let mut req = Writer::new();
    req.string(1, &peer_id)
        .bytes(2, &password_hash(password, &challenge.0, &challenge.1))
        .string(4, &crate::rendezvous::own_id())
        .string(5, my_name)
        .always_bytes(6, &option.buf)
        .string(11, CLIENT_VERSION)
        .string(13, crate::config::platform_name())
        .bytes(14, hwid);
    trust_fields(&mut req, peer_pk, trust);
    if file_transfer {
        // LoginRequest.file_transfer (FileTransfer { dir, show_hidden }): a file session.
        let mut ft = Writer::new();
        ft.bool(2, true);
        req.always_bytes(7, &ft.buf);
    }
    writer.send(&message(msg::LOGIN_REQUEST, &req)).map_err(fail_io)?;
    let flags = (opts.on("view_only"), opts.on("swap-left-right-mouse"), opts.on("reverse_mouse_wheel"));
    await_login(reader, writer, hwid.to_vec(), flags, peer_pk)
}

fn await_login(
    mut reader: FrameReader,
    writer: FrameWriter,
    hwid: Vec<u8>,
    flags: (bool, bool, bool),
    peer_pk: Option<[u8; 32]>,
) -> Result<LoginOutcome, Failure> {
    for _ in 0..50 {
        let b = reader.recv(Some(Duration::from_secs(30))).map_err(fail_io)?;
        let Some(f) = proto::parse(&b) else { continue };
        if let Some(resp) = f.bytes(msg::LOGIN_RESPONSE) {
            let r = proto::parse(resp).ok_or(Failure::Handshake)?;
            if let Some(pi) = r.bytes(2) {
                let info = PeerInfo::parse(pi).ok_or(Failure::Handshake)?;
                let ctl = Controller {
                    writer: Arc::new(Mutex::new(writer)),
                    view_only: flags.0,
                    swap_buttons: flags.1,
                    reverse_wheel: flags.2,
                };
                return Ok(LoginOutcome::Ok(info, reader, ctl, issued_token(&r, peer_pk)));
            }
            let err = r.string(1);
            // RustDesk's texts (src/client.rs REQUIRE_2FA, LOGIN_MSG_2FA_WRONG).
            if err == "2FA Required" || err.contains("2FA") {
                let wrong = err != "2FA Required";
                return Ok(LoginOutcome::Need2fa(Pending2fa { reader, writer, hwid, flags, peer_pk }, wrong));
            }
            return Err(match err.as_str() {
                "Wrong Password" => Failure::WrongPassword,
                "" => Failure::Handshake,
                _ => Failure::Other(err),
            });
        }
    }
    Err(Failure::Timeout)
}

/// A pointer image the peer sent (colours as RGBA, estimated channel order).
pub struct CursorImage {
    pub id: u64,
    pub hot: (i32, i32),
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// What the session reports while it runs.
pub enum RemoteEvent {
    Frame(Picture),
    Clipboard(String),
    Display(DisplayInfo),
    /// A new pointer image; it also becomes the current one.
    Cursor(CursorImage),
    /// Switch to a pointer image sent earlier.
    CursorId(u64),
    /// Where the remote pointer is, in remote screen coordinates.
    CursorPos(i32, i32),
    Chat(String),
    /// Codec name, frames per second.
    Stats(&'static str, f32),
    Notice(String),
    Closed(String),
}

/// Reads the peer's messages until the link ends; decodes video, answers the
/// delay test and forwards clipboard text.
pub fn run(mut reader: FrameReader, ctl: Controller, events: Sender<RemoteEvent>, repaint: impl Fn() + Send + 'static) {
    let mut decoder: Option<Decoder> = None;
    let mut warned = false;
    let mut frames = 0u32;
    let mut since = std::time::Instant::now();
    loop {
        let b = match reader.recv(Some(Duration::from_secs(60))) {
            Ok(b) => b,
            Err(e) => {
                let why = if is_timeout(&e) { "Zeitüberschreitung".to_string() } else { "Verbindung beendet".to_string() };
                let _ = events.send(RemoteEvent::Closed(why));
                repaint();
                return;
            }
        };
        let Some(f) = proto::parse(&b) else { continue };
        if f.bytes(msg::TEST_DELAY).is_some() {
            ctl.send_raw(&b);
        } else if let Some(vf) = f.bytes(msg::VIDEO_FRAME) {
            let Some(v) = proto::parse(vf) else { continue };
            let (codec, list) = match (v.bytes(6), v.bytes(12)) {
                (Some(l), _) => (Codec::Vp9, l),
                (_, Some(l)) => (Codec::Vp8, l),
                _ => {
                    if !warned {
                        warned = true;
                        let _ = events.send(RemoteEvent::Notice("Die Gegenstelle sendet einen Codec, den diese Version nicht anzeigen kann".into()));
                        repaint();
                    }
                    continue;
                }
            };
            if decoder.as_ref().map(|d| d.codec) != Some(codec) {
                decoder = Decoder::new(codec);
                if decoder.is_none() && !warned {
                    warned = true;
                    let _ = events.send(RemoteEvent::Notice("Videodecoder fehlt in diesem Build".into()));
                    repaint();
                }
            }
            let Some(dec) = decoder.as_mut() else { continue };
            let mut last = None;
            if let Some(list) = proto::parse(list) {
                for fr in list.all_bytes(1) {
                    if let Some(fr) = proto::parse(fr) {
                        if let Some(p) = dec.decode(fr.bytes(1).unwrap_or_default()) {
                            last = Some(p);
                        }
                    }
                }
            }
            if let Some(p) = last {
                frames += 1;
                let _ = events.send(RemoteEvent::Frame(p));
                if since.elapsed() >= Duration::from_secs(1) {
                    let name = if codec == Codec::Vp9 { "VP9" } else { "VP8" };
                    let _ = events.send(RemoteEvent::Stats(name, frames as f32 / since.elapsed().as_secs_f32()));
                    frames = 0;
                    since = std::time::Instant::now();
                }
                repaint();
            }
        } else if let Some(cb) = f.bytes(msg::CLIPBOARD) {
            if let Some(c) = proto::parse(cb) {
                let raw = c.bytes(2).unwrap_or_default();
                let text = if c.varint(1) != 0 { unpack(raw) } else { Some(raw.to_vec()) };
                if let Some(t) = text {
                    let _ = events.send(RemoteEvent::Clipboard(String::from_utf8_lossy(&t).into_owned()));
                    repaint();
                }
            }
        } else if let Some(cd) = f.bytes(msg::CURSOR_DATA) {
            if let Some(c) = proto::parse(cd) {
                let (w, h) = (c.varint(4) as usize, c.varint(5) as usize);
                if let Some(rgba) = unpack(c.bytes(6).unwrap_or_default()).filter(|p| p.len() == w * h * 4) {
                    let img = CursorImage { id: c.varint(1), hot: (c.sint(2), c.sint(3)), width: w, height: h, rgba };
                    let _ = events.send(RemoteEvent::Cursor(img));
                    repaint();
                }
            }
        } else if f.0.iter().any(|(n, _)| *n == msg::CURSOR_ID) {
            let _ = events.send(RemoteEvent::CursorId(f.varint(msg::CURSOR_ID)));
            repaint();
        } else if let Some(cp) = f.bytes(msg::CURSOR_POSITION) {
            if let Some(c) = proto::parse(cp) {
                let _ = events.send(RemoteEvent::CursorPos(c.sint(1), c.sint(2)));
                repaint();
            }
        } else if let Some(m) = f.bytes(msg::MISC) {
            let Some(m) = proto::parse(m) else { continue };
            if let Some(chat) = m.bytes(misc::CHAT_MESSAGE).and_then(proto::parse) {
                let _ = events.send(RemoteEvent::Chat(chat.string(1)));
                repaint();
            }
            if let Some(sd) = m.bytes(misc::SWITCH_DISPLAY).and_then(proto::parse) {
                let d = DisplayInfo { x: sd.sint(2), y: sd.sint(3), width: sd.varint(4) as i32, height: sd.varint(5) as i32, name: String::new() };
                let _ = events.send(RemoteEvent::Display(d));
            }
            let reason = m.string(misc::CLOSE_REASON);
            if !reason.is_empty() {
                let _ = events.send(RemoteEvent::Closed(reason));
                repaint();
                return;
            }
        }
    }
}

/// Mouse buttons as RustDesk numbers them (shifted left by 3 in the mask).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left = 1,
    Right = 2,
    Middle = 4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseKind {
    Move = 0,
    Down = 1,
    Up = 2,
    Wheel = 3,
}

/// Sends input and commands to the peer; cheap to clone.
#[derive(Clone)]
pub struct Controller {
    writer: Arc<Mutex<FrameWriter>>,
    pub view_only: bool,
    pub swap_buttons: bool,
    pub reverse_wheel: bool,
}

impl Controller {
    pub(crate) fn send_raw(&self, b: &[u8]) {
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.send(b);
        }
    }

    pub(crate) fn send(&self, field: u32, inner: &Writer) {
        self.send_raw(&message(field, inner));
    }

    pub fn mouse(&self, kind: MouseKind, button: Option<Button>, x: i32, y: i32, modifiers: &[ControlKey]) {
        if self.view_only {
            return;
        }
        let button = button.map(|b| match (self.swap_buttons, b) {
            (true, Button::Left) => Button::Right,
            (true, Button::Right) => Button::Left,
            (_, b) => b,
        });
        let mask = kind as i32 | ((button.map(|b| b as i32).unwrap_or(0)) << 3);
        let mut m = Writer::new();
        m.uint(1, mask as u64).sint(2, x).sint(3, y).packed(4, &modifiers.iter().map(|k| *k as u64).collect::<Vec<_>>());
        self.send(msg::MOUSE_EVENT, &m);
    }

    /// One wheel step (positive = up / left).
    pub fn wheel(&self, dx: i32, dy: i32) {
        let s = if self.reverse_wheel { -1 } else { 1 };
        self.mouse(MouseKind::Wheel, None, dx * s, dy * s, &[]);
    }

    fn key(&self, down: Option<bool>, body: impl FnOnce(&mut Writer), modifiers: &[ControlKey]) {
        if self.view_only {
            return;
        }
        let mut k = Writer::new();
        match down {
            Some(d) => k.bool(1, d),
            None => k.bool(2, true),
        };
        body(&mut k);
        k.packed(8, &modifiers.iter().map(|m| *m as u64).collect::<Vec<_>>());
        self.send(msg::KEY_EVENT, &k);
    }

    pub fn control_key(&self, key: ControlKey, down: bool, modifiers: &[ControlKey]) {
        self.key(Some(down), |k| {
            k.uint(3, key as u64);
        }, modifiers);
    }

    /// Presses and releases a special key.
    pub fn tap(&self, key: ControlKey, modifiers: &[ControlKey]) {
        self.key(None, |k| {
            k.uint(3, key as u64);
        }, modifiers);
    }

    /// A character key with modifiers (e.g. Ctrl+C).
    pub fn chr(&self, c: char, modifiers: &[ControlKey]) {
        self.key(None, |k| {
            k.uint(4, c as u64);
        }, modifiers);
    }

    /// Types text as it is.
    pub fn text(&self, s: &str) {
        if self.view_only {
            return;
        }
        let mut k = Writer::new();
        k.string(6, s);
        self.send(msg::KEY_EVENT, &k);
    }

    pub fn ctrl_alt_del(&self) {
        self.tap(ControlKey::CtrlAltDel, &[]);
    }

    pub fn lock_screen(&self) {
        self.tap(ControlKey::LockScreen, &[]);
    }

    pub fn refresh(&self) {
        let mut m = Writer::new();
        m.bool(misc::REFRESH_VIDEO, true);
        self.send(msg::MISC, &m);
    }

    /// Sends changed session settings while connected.
    pub fn apply_options(&self, opts: &SessionOptions) {
        let mut m = Writer::new();
        m.always_bytes(misc::OPTION, &opts.option_message(vpx::available(), vpx::available()).buf);
        self.send(msg::MISC, &m);
    }

    pub fn chat(&self, text: &str) {
        let mut c = Writer::new();
        c.string(1, text);
        let mut m = Writer::new();
        m.always_bytes(misc::CHAT_MESSAGE, &c.buf);
        self.send(msg::MISC, &m);
    }

    /// Shows another of the peer's screens (index into PeerInfo.displays).
    pub fn switch_display(&self, index: usize) {
        let mut s = Writer::new();
        s.uint(1, index as u64);
        let mut m = Writer::new();
        m.always_bytes(misc::SWITCH_DISPLAY, &s.buf);
        self.send(msg::MISC, &m);
    }

    /// Blocks or frees the mouse and keyboard at the peer itself.
    pub fn block_input(&self, on: bool) {
        let mut o = Writer::new();
        o.uint(OPTION_BLOCK_INPUT, if on { 2 } else { 1 });
        let mut m = Writer::new();
        m.always_bytes(misc::OPTION, &o.buf);
        self.send(msg::MISC, &m);
    }

    pub fn restart_remote(&self) {
        let mut m = Writer::new();
        m.bool(misc::RESTART_REMOTE_DEVICE, true);
        self.send(msg::MISC, &m);
    }

    pub fn clipboard(&self, text: &str) {
        let mut c = Writer::new();
        c.bytes(2, text.as_bytes());
        self.send(msg::CLIPBOARD, &c);
    }

    pub fn close(&self) {
        if let Ok(w) = self.writer.lock() {
            w.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hash_shape() {
        let h = password_hash("pw", "salt", "chal");
        assert_eq!(h.len(), 32);
        assert_ne!(h, password_hash("pw2", "salt", "chal"));
    }

    #[test]
    fn a_trust_token_survives_being_kept_as_text() {
        let t = TrustToken { peer_pk: [0xab; 32], token: [0x01; 32] };
        let text = t.text();
        assert_eq!(text.len(), 129);
        assert_eq!(TrustToken::parse(&text), Some(t.clone()));
        assert_eq!(TrustToken::parse(&format!("  {text}")).map(|x| x.token), Some([0x01; 32]), "blanks around the key don't matter");
        assert_eq!(TrustToken::parse(""), None);
        assert_eq!(TrustToken::parse(&text[..100]), None, "cut short");
        assert_eq!(TrustToken::parse(&text.replace(':', "")), None);
        assert_eq!(TrustToken::parse(&text.replace("ab", "zz")), None, "not hex");
    }

    #[test]
    fn the_token_goes_only_to_the_peer_it_came_from_and_only_encrypted() {
        let kept = TrustToken { peer_pk: [7; 32], token: [9; 32] };
        let fields = |pk: Option<[u8; 32]>, kept: Option<&TrustToken>| {
            let mut w = Writer::new();
            trust_fields(&mut w, pk, kept);
            w.buf
        };
        // No checked key (no server key set, or the link isn't encrypted): nothing at all.
        assert!(fields(None, Some(&kept)).is_empty());
        // The peer the token belongs to: the token, and "I know the scheme".
        let sent = fields(Some([7; 32]), Some(&kept));
        let f = proto::parse(&sent).unwrap();
        assert_eq!(f.bytes(18), Some(&[9u8; 32][..]));
        assert_eq!(f.varint(19), 1);
        // Another peer under the same ID: only "I know the scheme", never the token.
        let other = fields(Some([8; 32]), Some(&kept));
        let f = proto::parse(&other).unwrap();
        assert_eq!(f.bytes(18), None);
        assert_eq!(f.varint(19), 1);
        // Nothing kept yet: the same.
        let first = fields(Some([7; 32]), None);
        assert_eq!(proto::parse(&first).unwrap().bytes(18), None);
        assert_eq!(proto::parse(&first).unwrap().varint(19), 1);
    }

    #[test]
    fn a_token_in_the_login_response_is_tied_to_the_peer() {
        let mut r = Writer::new();
        r.always_bytes(2, &[]).bool(4, true).bytes(5, &[3; 32]);
        let f = proto::parse(&r.buf).unwrap();
        assert_eq!(issued_token(&f, Some([7; 32])), Some(TrustToken { peer_pk: [7; 32], token: [3; 32] }));
        assert_eq!(issued_token(&f, None), None, "without a checked key there is nobody to tie it to");
        let mut short = Writer::new();
        short.always_bytes(2, &[]).bytes(5, &[3; 16]);
        assert_eq!(issued_token(&proto::parse(&short.buf).unwrap(), Some([7; 32])), None);
        let mut none = Writer::new();
        none.always_bytes(2, &[]);
        assert_eq!(issued_token(&proto::parse(&none.buf).unwrap(), Some([7; 32])), None);
    }

    #[test]
    fn the_code_asks_for_trust_only_when_wanted() {
        let yes = auth_2fa(" 123456 ", &[5; 32], true);
        let f = proto::parse(&yes.buf).unwrap();
        assert_eq!(f.string(1), "123456");
        assert_eq!(f.bytes(2), Some(&[5u8; 32][..]));
        assert_eq!(f.varint(3), 1);
        // Not wanted: no device id either – an older peer would read that as "trust me".
        let no = auth_2fa("123456", &[5; 32], false);
        let f = proto::parse(&no.buf).unwrap();
        assert_eq!(f.string(1), "123456");
        assert_eq!(f.bytes(2), None);
        assert_eq!(f.varint(3), 0);
    }
}
