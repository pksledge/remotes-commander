//! The connection thread: the RFB handshake, then a loop that reads server messages and
//! applies input the UI sends. The socket is set non-blocking-ish through a read timeout
//! so input is still handled while the server is quiet.

use super::decode::{self, Surface};
use super::proto::{self, PixelFormat};
use super::{Frame, Input, Shared, Status};
use crate::vnc::settings::{VncSettings, open_security_types, vnc_auth_response};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::Duration;

/// Starts a connection to `host` with these settings and returns the shared state and the
/// channel sender the UI posts input to.
pub fn spawn(host: String, settings: VncSettings) -> Arc<Shared> {
    let shared = Shared::new();
    let (tx, rx): (Sender<Input>, Receiver<Input>) = std::sync::mpsc::channel();
    *shared.tx.lock().unwrap() = Some(tx);
    let s = shared.clone();
    std::thread::Builder::new()
        .name("vnc".into())
        .spawn(move || {
            if let Err(e) = run(&s, &host, &settings, rx) {
                if !matches!(s.status(), Status::Closed(_)) {
                    s.set_status(Status::Error(e));
                }
            }
        })
        .expect("vnc thread");
    shared
}

fn run(shared: &Arc<Shared>, host: &str, settings: &VncSettings, rx: Receiver<Input>) -> Result<(), String> {
    shared.set_status(Status::Connecting);
    let (h, port) = settings.endpoint(host)?;
    let addr = if h.contains(':') { format!("[{h}]:{port}") } else { format!("{h}:{port}") };
    let mut stream =
        TcpStream::connect(&addr).map_err(|e| tf!("Keine Verbindung zu {addr}: {e}", "No connection to {addr}: {e}"))?;
    stream.set_nodelay(true).ok();

    handshake(&mut stream, settings, shared).map_err(|e| format!("Handshake: {e}"))?;

    // ServerInit: size, pixel format, name.
    let width = proto::read_u16(&mut stream).map_err(io_msg)?;
    let height = proto::read_u16(&mut stream).map_err(io_msg)?;
    let _server_pf = proto::read_vec(&mut stream, 16).map_err(io_msg)?;
    let name_len = proto::read_u32(&mut stream).map_err(io_msg)? as usize;
    let name = String::from_utf8_lossy(&proto::read_vec(&mut stream, name_len).map_err(io_msg)?).into_owned();

    proto::set_pixel_format(&mut stream, &PixelFormat::ours()).map_err(io_msg)?;
    proto::set_encodings(
        &mut stream,
        &[
            proto::ENC_ZRLE,
            proto::ENC_HEXTILE,
            proto::ENC_RRE,
            proto::ENC_COPY_RECT,
            proto::ENC_RAW,
            proto::ENC_DESKTOP_SIZE,
            proto::ENC_LAST_RECT,
            proto::ENC_CURSOR,
            proto::ENC_X_CURSOR,
        ],
    )
    .map_err(io_msg)?;

    let mut surface = Surface::new(width, height);
    {
        let mut f = shared.frame.lock().unwrap();
        *f = Frame { width, height, rgba: surface.rgba.clone(), name: name.clone(), damage: Default::default() };
        f.damage.set_full();
    }
    shared.mark_dirty();
    shared.set_status(Status::Connected);

    proto::framebuffer_update_request(&mut stream, false, width, height).map_err(io_msg)?;
    stream.set_read_timeout(Some(Duration::from_millis(20))).ok();

    let mut view_only = settings.view_only;
    let mut damage = super::Damage::default();
    let mut last_request = std::time::Instant::now();
    let connected_at = std::time::Instant::now();
    loop {
        match apply_input(&mut stream, &rx, &mut view_only) {
            Ok(false) => {
                shared.set_status(Status::Closed(t!("Beendet", "Ended").into()));
                return Ok(());
            }
            Ok(true) => {}
            Err(e) => return Err(io_msg(e)),
        }

        match read_message(&mut stream, &mut surface, shared, &mut damage) {
            Ok(true) => {
                publish(shared, &surface, &mut damage);
                proto::framebuffer_update_request(&mut stream, true, surface.width, surface.height).map_err(io_msg)?;
                last_request = std::time::Instant::now();
            }
            Ok(false) => {}
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut => {
                // Nudge the server for an update if it has gone quiet (some servers wait).
                if last_request.elapsed() > Duration::from_millis(500) {
                    proto::framebuffer_update_request(&mut stream, true, surface.width, surface.height)
                        .map_err(io_msg)?;
                    last_request = std::time::Instant::now();
                }
            }
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                let msg = if connected_at.elapsed() < Duration::from_secs(5) {
                    t!("Server hat die Verbindung gleich nach der Anmeldung geschlossen", "Server closed the connection right after login")
                } else {
                    t!("Server hat die Verbindung geschlossen", "Server closed the connection")
                };
                shared.set_status(Status::Closed(msg.into()));
                return Ok(());
            }
            Err(e) => return Err(io_msg(e)),
        }
    }
}

fn handshake(stream: &mut TcpStream, settings: &VncSettings, shared: &Arc<Shared>) -> io::Result<()> {
    // ProtocolVersion: "RFB 003.00x\n".
    let mut ver = [0u8; 12];
    stream.read_exact(&mut ver)?;
    let server_minor = std::str::from_utf8(&ver[8..11]).ok().and_then(|s| s.parse::<u32>().ok()).unwrap_or(3);
    let minor = server_minor.min(8).max(3);
    let use_minor = if minor >= 8 { 8 } else if minor >= 7 { 7 } else { 3 };
    stream.write_all(format!("RFB 003.{:03}\n", use_minor).as_bytes())?;

    shared.set_status(Status::Authenticating);
    let sec_type = if use_minor >= 7 {
        // Server lists security types; we pick None (1) or VncAuth (2).
        let n = proto::read_u8(stream)? as usize;
        if n == 0 {
            let reason = read_reason(stream)?;
            return Err(io::Error::new(io::ErrorKind::ConnectionRefused, reason));
        }
        let types = proto::read_vec(stream, n)?;
        // Our order from the Encryption setting (RealVNC's rules, settings::open_security_types).
        let mut ours = open_security_types(&settings.encryption, !settings.password.is_empty());
        // A Mac (Screen Sharing / Remote Management) signs in with its user name and
        // password (type 30); with a user name set, that comes first.
        // UltraVNC's sign-in with a Windows user (MS-Logon II, type 17) likewise. Without
        // a user name only the VNC password counts: servers differ in what they want.
        if !ours.is_empty() && !settings.username.trim().is_empty() {
            ours.insert(0, crate::vnc::mslogon::SECURITY_TYPE);
            ours.insert(0, crate::vnc::ard::SECURITY_TYPE);
        } else if !ours.is_empty() {
            ours.push(crate::vnc::ard::SECURITY_TYPE);
        }
        let picked = ours.iter().copied().find(|t| types.contains(t));
        crate::embed::log_line(&tf!("VNC: Server bietet {types:?}, gewählt {picked:?}", "VNC: server offers {types:?}, chosen {picked:?}"));
        if picked == Some(2) && settings.password.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                t!("Der Server verlangt ein VNC-Kennwort – im Host unter VNC eintragen", "The server requires a VNC password – enter it in the host under VNC"),
            ));
        }
        let Some(pick) = picked else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                t!("Server verlangt eine Verschlüsselung, die nur RealVNC Connect beherrscht.", "Server requires an encryption that only RealVNC Connect supports."),
            ));
        };
        stream.write_all(&[pick])?;
        pick
    } else {
        // Server dictates one security type (4 bytes).
        let t = proto::read_u32(stream)?;
        if t == 0 {
            return Err(io::Error::new(io::ErrorKind::ConnectionRefused, read_reason(stream)?));
        }
        t as u8
    };

    match sec_type {
        1 => {}
        2 => vnc_auth(stream, settings)?,
        30 => crate::vnc::ard::authenticate(stream, settings.username.trim(), &settings.password)?,
        17 => crate::vnc::mslogon::authenticate(stream, settings.username.trim(), &settings.password)?,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                t!("Server verlangt eine Verschlüsselung, die nur RealVNC Connect beherrscht.", "Server requires an encryption that only RealVNC Connect supports."),
            ));
        }
    }

    // SecurityResult (always present from 3.8; from 3.7 only after VncAuth).
    if use_minor >= 8 || sec_type == 2 || sec_type == 30 || sec_type == 17 {
        let result = proto::read_u32(stream)?;
        if result != 0 {
            let reason = if use_minor >= 8 { read_reason(stream)? } else { t!("Anmeldung abgelehnt", "Login rejected").into() };
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, reason));
        }
    }

    // ClientInit: shared flag.
    stream.write_all(&[settings.shared as u8])?;
    Ok(())
}

fn vnc_auth(stream: &mut TcpStream, settings: &VncSettings) -> io::Result<()> {
    let mut challenge = [0u8; 16];
    stream.read_exact(&mut challenge)?;
    let response = vnc_auth_response(&settings.password, &challenge);
    stream.write_all(&response)
}

fn read_reason(stream: &mut TcpStream) -> io::Result<String> {
    let len = proto::read_u32(stream)? as usize;
    Ok(String::from_utf8_lossy(&proto::read_vec(stream, len.min(4096))?).into_owned())
}

/// Reads one server message. Returns true when a framebuffer update was applied.
fn read_message(stream: &mut TcpStream, surface: &mut Surface, shared: &Arc<Shared>, damage: &mut super::Damage) -> io::Result<bool> {
    let msg = proto::read_u8(stream)?;
    // From here the message body must arrive, so drop the read timeout.
    stream.set_read_timeout(Some(Duration::from_secs(20)))?;
    let r = match msg {
        proto::FRAMEBUFFER_UPDATE => {
            framebuffer_update(stream, surface, damage, shared)?;
            Ok(true)
        }
        proto::SET_COLOUR_MAP => {
            let _ = proto::read_vec(stream, 1)?;
            let _first = proto::read_u16(stream)?;
            let n = proto::read_u16(stream)? as usize;
            proto::read_vec(stream, n * 6)?;
            Ok(false)
        }
        proto::BELL => Ok(false),
        proto::SERVER_CUT_TEXT => {
            proto::read_vec(stream, 3)?;
            let len = proto::read_u32(stream)? as usize;
            let text = String::from_utf8_lossy(&proto::read_vec(stream, len.min(1 << 20))?).into_owned();
            *shared.clipboard.lock().unwrap() = Some(text);
            Ok(false)
        }
        other => Err(io::Error::new(io::ErrorKind::InvalidData, format!("Unbekannte Servernachricht {other}"))),
    };
    stream.set_read_timeout(Some(Duration::from_millis(20)))?;
    r
}

fn framebuffer_update(stream: &mut TcpStream, surface: &mut Surface, damage: &mut super::Damage, shared: &Arc<Shared>) -> io::Result<()> {
    proto::read_vec(stream, 1)?; // padding
    let rects = proto::read_u16(stream)?;
    for _ in 0..rects {
        let rx = proto::read_u16(stream)?;
        let ry = proto::read_u16(stream)?;
        let rw = proto::read_u16(stream)?;
        let rh = proto::read_u16(stream)?;
        let enc = proto::read_i32(stream)?;
        match enc {
            proto::ENC_RAW => decode::raw(surface, stream, rx, ry, rw, rh)?,
            proto::ENC_COPY_RECT => decode::copy_rect(surface, stream, rx, ry, rw, rh)?,
            proto::ENC_RRE => decode::rre(surface, stream, rx, ry, rw, rh)?,
            proto::ENC_HEXTILE => decode::hextile(surface, stream, rx, ry, rw, rh)?,
            proto::ENC_ZRLE => decode::zrle(surface, stream, rx, ry, rw, rh)?,
            proto::ENC_DESKTOP_SIZE => {
                surface.resize(rw, rh);
                damage.set_full();
                continue;
            }
            proto::ENC_LAST_RECT => break,
            // The pointer: x/y are its hotspot, not a place on the screen.
            proto::ENC_CURSOR | proto::ENC_X_CURSOR => {
                let c = if enc == proto::ENC_CURSOR {
                    decode::rich_cursor(stream, rx, ry, rw, rh)?
                } else {
                    decode::x_cursor(stream, rx, ry, rw, rh)?
                };
                *shared.cursor.lock().unwrap() = Some(c);
                continue;
            }
            other => {
                return Err(io::Error::new(io::ErrorKind::InvalidData, format!("Unbekannte Kodierung {other}")));
            }
        }
        damage.add(clip(surface.width, surface.height, [rx, ry, rw, rh]));
    }
    Ok(())
}

/// A rectangle cut to the screen (a server may send one that reaches past the edge).
fn clip(width: u16, height: u16, [x, y, w, h]: [u16; 4]) -> [u16; 4] {
    let x = x.min(width);
    let y = y.min(height);
    [x, y, w.min(width - x), h.min(height - y)]
}

/// Applies any pending input from the UI. Returns false when the UI asked to close.
fn apply_input(stream: &mut TcpStream, rx: &Receiver<Input>, view_only: &mut bool) -> io::Result<bool> {
    loop {
        match rx.try_recv() {
            Ok(Input::Close) => return Ok(false),
            Ok(Input::Pointer { x, y, mask }) if !*view_only => proto::pointer_event(stream, mask, x, y)?,
            Ok(Input::Key { keysym, down }) if !*view_only => proto::key_event(stream, down, keysym)?,
            Ok(Input::Cut(text)) if !*view_only => proto::client_cut_text(stream, &text)?,
            Ok(_) => {}
            Err(TryRecvError::Empty) => return Ok(true),
            Err(TryRecvError::Disconnected) => return Ok(false),
        }
    }
}

/// Hands the changed parts of the screen to the UI. Only the changed rows are copied;
/// a whole 5K Retina screen is almost 60 MB, a moving cursor a few kilobytes.
fn publish(shared: &Arc<Shared>, surface: &Surface, damage: &mut super::Damage) {
    let mut f = shared.frame.lock().unwrap();
    let damage = damage.take();
    if f.width != surface.width || f.height != surface.height || damage.full || f.rgba.len() != surface.rgba.len() {
        f.width = surface.width;
        f.height = surface.height;
        f.rgba.clear();
        f.rgba.extend_from_slice(&surface.rgba);
        f.damage.set_full();
    } else {
        copy_rects(&mut f.rgba, &surface.rgba, surface.width, &damage.rects);
        for r in damage.rects {
            f.damage.add(r);
        }
    }
    shared.mark_dirty();
}

/// Copies the given rectangles row by row from `src` to `dst` (both RGBA, `width` wide).
fn copy_rects(dst: &mut [u8], src: &[u8], width: u16, rects: &[[u16; 4]]) {
    let stride = width as usize * 4;
    for &[x, y, w, h] in rects {
        for row in y as usize..(y as usize + h as usize) {
            let a = row * stride + x as usize * 4;
            let b = a + w as usize * 4;
            dst[a..b].copy_from_slice(&src[a..b]);
        }
    }
}

fn io_msg(e: io::Error) -> String {
    e.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_past_the_edge_are_cut_to_the_screen() {
        assert_eq!(clip(100, 50, [90, 40, 20, 20]), [90, 40, 10, 10]);
        assert_eq!(clip(100, 50, [120, 10, 5, 5]), [100, 10, 0, 5]);
        assert_eq!(clip(100, 50, [0, 0, 100, 50]), [0, 0, 100, 50]);
    }

    #[test]
    fn only_the_changed_rectangles_are_copied() {
        let (w, h) = (4u16, 3u16);
        let src: Vec<u8> = (0..(w as usize * h as usize * 4)).map(|i| i as u8).collect();
        let mut dst = vec![0u8; src.len()];
        copy_rects(&mut dst, &src, w, &[[1, 1, 2, 1]]);
        for (i, (&d, &s)) in dst.iter().zip(&src).enumerate() {
            let (px, py) = ((i / 4) % w as usize, (i / 4) / w as usize);
            let inside = py == 1 && (1..3).contains(&px);
            assert_eq!(d, if inside { s } else { 0 }, "pixel {px},{py}");
        }
    }

    #[test]
    fn too_many_rectangles_become_one_full_upload() {
        let mut d = super::super::Damage::default();
        for i in 0..super::super::Damage::MAX_RECTS {
            d.add([i as u16, 0, 1, 1]);
        }
        assert!(!d.full);
        d.add([0, 0, 1, 1]);
        assert!(d.full && d.rects.is_empty());
        d.add([0, 0, 0, 5]);
        assert!(d.take().full);
        assert_eq!(d, Default::default());
    }
}

#[cfg(test)]
mod live_check {
    /// `RC_VNC_TEST=127.0.0.1:5999 cargo test vnc_against_server -- --ignored --nocapture`:
    /// connects with the default settings and reports the state after a few seconds.
    #[test]
    #[ignore]
    fn vnc_against_server() {
        let addr = std::env::var("RC_VNC_TEST").expect("RC_VNC_TEST");
        let (host, port) = addr.rsplit_once(':').unwrap();
        let settings = crate::vnc::settings::VncSettings { port: port.parse().unwrap(), ..Default::default() };
        let shared = super::spawn(host.to_string(), settings);
        for _ in 0..16 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            println!("{:?}", shared.status());
        }
    }
}
