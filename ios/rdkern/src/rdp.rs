//! Remote Desktop (vendor/rdp_core) behind the same kind of C interface as RustDesk.
//!
//! One session = one connection to a Windows machine. The sign-in happens while
//! connecting (NLA), so there is no step that asks for a password: the app hands user
//! and password over at the start. The machine's certificate is pinned by the app – it
//! passes the remembered fingerprint in and reads the shown one back.

use std::ffi::c_char;

use rdp_core::{scan, Failure, MouseButton, Pointer, Session, Status, Target};

use super::{put, text};

/// Where a session stands. The numbers are part of the C interface (rdkern.h).
pub const CONNECTING: i32 = 0;
pub const CONNECTED: i32 = 1;
pub const FAILED: i32 = 2;
/// The machine shows another certificate than the remembered one; nothing was signed in.
pub const CERT_CHANGED: i32 = 3;
/// User or password refused, or the account may not sign in remotely.
pub const SIGN_IN: i32 = 4;
/// Was connected, then the session ended.
pub const CLOSED: i32 = 5;

fn status(s: &Session) -> (i32, String) {
    match s.status() {
        Status::Connecting(step) => (CONNECTING, step),
        Status::Connected => (CONNECTED, String::new()),
        Status::Failed(f) => {
            let code = match f {
                Failure::CertificateChanged { .. } => CERT_CHANGED,
                Failure::SignIn(_) => SIGN_IN,
                _ => FAILED,
            };
            (code, f.text())
        }
        Status::Closed(why) => (CLOSED, why),
    }
}

/// The modifier keys of a bit mask (1 Shift, 2 Control, 4 Alt, 8 Windows), as scan codes.
fn modifiers(mask: i32) -> Vec<u16> {
    let mut v = Vec::new();
    for (bit, code) in [(1, scan::SHIFT), (2, scan::CONTROL), (4, scan::ALT), (8, scan::WINDOWS)] {
        if mask & bit != 0 {
            v.push(code);
        }
    }
    v
}

/// The key a letter or digit sits on (scan code set 1, US positions). A machine with a
/// German layout has Y and Z the other way round; the app knows which one it means.
fn letter_key(ch: char) -> Option<u16> {
    const ROWS: [(&str, u16); 4] = [("1234567890", 0x02), ("qwertyuiop", 0x10), ("asdfghjkl", 0x1E), ("zxcvbnm", 0x2C)];
    let ch = ch.to_ascii_lowercase();
    ROWS.iter().find_map(|(row, first)| row.find(ch).map(|i| first + i as u16))
}

fn clamp(v: i32) -> u16 {
    v.clamp(0, i32::from(u16::MAX)) as u16
}

unsafe fn session<'a>(p: *const Session) -> Option<&'a Session> {
    unsafe { p.as_ref() }
}

/// Starts a session. `port` 0 = 3389, `domain` may be empty, `width`/`height` are the
/// desktop size to ask for, `known_cert` the remembered fingerprint (empty = none yet),
/// `name` how this device calls itself. Free with `rdp_free`.
///
/// # Safety
/// The pointers must be null or valid zero-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn rdp_start(
    host: *const c_char,
    port: i32,
    user: *const c_char,
    password: *const c_char,
    domain: *const c_char,
    width: i32,
    height: i32,
    known_cert: *const c_char,
    name: *const c_char,
) -> *mut Session {
    unsafe { rdp_start2(host, port, user, password, domain, width, height, known_cert, name, 0, 0) }
}

/// As `rdp_start`, and: `scale` how much larger the machine draws, in percent (200 when
/// `width`/`height` are a Retina screen's real pixels; 0 = as usual), `audio` 1 = the
/// sound comes here (take it with `rdp_audio_pull`).
///
/// # Safety
/// As `rdp_start`.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn rdp_start2(
    host: *const c_char,
    port: i32,
    user: *const c_char,
    password: *const c_char,
    domain: *const c_char,
    width: i32,
    height: i32,
    known_cert: *const c_char,
    name: *const c_char,
    scale: i32,
    audio: i32,
) -> *mut Session {
    let (domain, known) = unsafe { (text(domain), text(known_cert)) };
    let target = Target {
        host: unsafe { text(host) }.trim().to_string(),
        port: clamp(port),
        user: unsafe { text(user) }.trim().to_string(),
        password: unsafe { text(password) },
        domain: Some(domain.trim().to_string()).filter(|d| !d.is_empty()),
        width: clamp(width),
        height: clamp(height),
        known_cert: Some(known.trim().to_string()).filter(|k| !k.is_empty()),
        client_name: unsafe { text(name) },
        audio: audio != 0,
        scale: scale.max(0) as u32,
    };
    Box::into_raw(Box::new(Session::start(target)))
}

/// Fills `out` with `frames` frames of the other side's sound (float, interleaved,
/// `channels` per frame, at `rate`), silence where there is none. Returns how many
/// frames had sound. Called from the loudspeaker's own thread.
///
/// # Safety
/// `s` as for the others; `out` must hold `frames * channels` floats.
#[no_mangle]
pub unsafe extern "C" fn rdp_audio_pull(s: *const Session, out: *mut f32, frames: i32, rate: i32, channels: i32) -> i32 {
    let (Some(s), false) = (unsafe { session(s) }, out.is_null()) else { return 0 };
    let channels = channels.max(1) as usize;
    let buf = unsafe { std::slice::from_raw_parts_mut(out, frames.max(0) as usize * channels) };
    s.audio().pull(buf, rate.max(1) as u32, channels) as i32
}

/// The status (see rdkern.h) and its text, copied into `buf`.
///
/// # Safety
/// `s` must come from `rdp_start` and not be freed; `buf` must hold `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn rdp_status(s: *const Session, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { session(s) }) else { return FAILED };
    let (code, text) = status(s);
    unsafe { put(&text, buf, cap) };
    code
}

/// The certificate the machine showed (SHA-256 in hex), as soon as it is known.
///
/// # Safety
/// As `rdp_status`.
#[no_mangle]
pub unsafe extern "C" fn rdp_certificate(s: *const Session, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    unsafe { put(&s.certificate().unwrap_or_default(), buf, cap) }
}

/// The newest picture's number (0 = none yet) and the desktop's size.
///
/// # Safety
/// As `rdp_status`; `width` and `height` must be valid or null.
#[no_mangle]
pub unsafe extern "C" fn rdp_frame_info(s: *const Session, width: *mut i32, height: *mut i32) -> u64 {
    let (n, w, h) = unsafe { session(s) }.map(|s| s.frame_info()).unwrap_or((0, 0, 0));
    unsafe {
        if !width.is_null() {
            *width = i32::from(w);
        }
        if !height.is_null() {
            *height = i32::from(h);
        }
    }
    n
}

/// Copies the newest picture (RGBA) into `dst`; 0 when there is none or `cap` is too small.
///
/// # Safety
/// As `rdp_status`; `dst` must hold `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn rdp_frame_copy(s: *const Session, dst: *mut u8, cap: i32) -> u64 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    if dst.is_null() || cap <= 0 {
        return 0;
    }
    s.copy_frame(unsafe { std::slice::from_raw_parts_mut(dst, cap as usize) })
}

/// The other side's mouse pointer: returns the number of its look (grows with every
/// change, 0 = nothing heard yet). `kind`: 0 = the usual arrow, 1 = hidden, 2 = a shape
/// of the server's – then `width`, `height` and the click point `hot_x`/`hot_y` (pixels
/// of the shape) are set, and its RGBA (not premultiplied) is copied into `dst` when
/// `cap` holds width × height × 4 bytes.
///
/// # Safety
/// As `rdp_status`; the int pointers must be valid or null, `dst` must hold `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn rdp_pointer(
    s: *const Session,
    kind: *mut i32,
    width: *mut i32,
    height: *mut i32,
    hot_x: *mut i32,
    hot_y: *mut i32,
    dst: *mut u8,
    cap: i32,
) -> u64 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    let (n, p) = s.pointer();
    let set = |out: *mut i32, v: i32| {
        if !out.is_null() {
            unsafe { *out = v };
        }
    };
    match p {
        Pointer::Default => set(kind, 0),
        Pointer::Hidden => set(kind, 1),
        Pointer::Shape { width: w, height: h, hot_x: x, hot_y: y, rgba } => {
            set(kind, 2);
            set(width, i32::from(w));
            set(height, i32::from(h));
            set(hot_x, i32::from(x));
            set(hot_y, i32::from(y));
            if !dst.is_null() && cap > 0 && cap as usize >= rgba.len() {
                unsafe { std::ptr::copy_nonoverlapping(rgba.as_ptr(), dst, rgba.len()) };
            }
        }
    }
    n
}

/// Waits until there is a newer picture than number `after`, the session ended or
/// `timeout_ms` passed; returns the newest picture's number as it is then.
///
/// # Safety
/// As `rdp_status`.
#[no_mangle]
pub unsafe extern "C" fn rdp_frame_wait(s: *const Session, after: u64, timeout_ms: i32) -> u64 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    s.wait_frame(after, std::time::Duration::from_millis(timeout_ms.clamp(0, 5000) as u64))
}

/// kind: 0 move, 1 button down, 2 button up; button: 1 left, 2 right, 4 middle.
///
/// # Safety
/// As `rdp_status`.
#[no_mangle]
pub unsafe extern "C" fn rdp_mouse(s: *const Session, kind: i32, button: i32, x: i32, y: i32) {
    let Some(s) = (unsafe { session(s) }) else { return };
    s.mouse_move(clamp(x), clamp(y));
    let button = match button {
        1 => MouseButton::Left,
        2 => MouseButton::Right,
        4 => MouseButton::Middle,
        _ => return,
    };
    match kind {
        1 => s.mouse_button(button, true),
        2 => s.mouse_button(button, false),
        _ => {}
    }
}

/// Wheel steps: `dy` positive = up, `dx` positive = right.
///
/// # Safety
/// As `rdp_status`.
#[no_mangle]
pub unsafe extern "C" fn rdp_wheel(s: *const Session, dx: i32, dy: i32) {
    let Some(s) = (unsafe { session(s) }) else { return };
    if dy != 0 {
        s.wheel(true, dy.clamp(-20, 20) as i16);
    }
    if dx != 0 {
        s.wheel(false, dx.clamp(-20, 20) as i16);
    }
}

/// Typed text, character by character, whatever keyboard layout the machine has.
///
/// # Safety
/// As `rdp_status`; `utf8` a zero-terminated string.
#[no_mangle]
pub unsafe extern "C" fn rdp_text(s: *const Session, utf8: *const c_char) {
    if let Some(s) = unsafe { session(s) } {
        s.text(&unsafe { text(utf8) });
    }
}

/// A key by its scan code (see RDP_KEY_… in rdkern.h), pressed and released with the
/// modifiers of `mods` held.
///
/// # Safety
/// As `rdp_status`.
#[no_mangle]
pub unsafe extern "C" fn rdp_key(s: *const Session, scancode: i32, mods: i32) {
    if let Some(s) = unsafe { session(s) } {
        s.tap(clamp(scancode), &modifiers(mods));
    }
}

/// A letter or digit with modifiers, for shortcuts like Ctrl+C.
///
/// # Safety
/// As `rdp_status`.
#[no_mangle]
pub unsafe extern "C" fn rdp_char(s: *const Session, ch: u32, mods: i32) {
    let Some(s) = (unsafe { session(s) }) else { return };
    if let Some(code) = char::from_u32(ch).and_then(letter_key) {
        s.tap(code, &modifiers(mods));
    }
}

/// # Safety
/// As `rdp_status`.
#[no_mangle]
pub unsafe extern "C" fn rdp_ctrl_alt_del(s: *const Session) {
    if let Some(s) = unsafe { session(s) } {
        s.tap(scan::DELETE, &[scan::CONTROL, scan::ALT]);
    }
}

/// Offers this text to the machine as the clipboard's content: whoever pastes there
/// gets it. Empty takes the offer back.
///
/// # Safety
/// As `rdp_status`; `utf8` a zero-terminated string.
#[no_mangle]
pub unsafe extern "C" fn rdp_clipboard_send(s: *const Session, utf8: *const c_char) {
    if let Some(s) = unsafe { session(s) } {
        s.set_clipboard(&unsafe { text(utf8) });
    }
}

/// Text copied on the machine since the last call; returns its length, 0 for none. A
/// text longer than the buffer is cut.
///
/// # Safety
/// As `rdp_status`; `buf` must hold `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn rdp_clipboard_take(s: *const Session, buf: *mut c_char, cap: i32) -> i32 {
    let Some(s) = (unsafe { session(s) }) else { return 0 };
    let Some(t) = s.take_clipboard() else { return 0 };
    unsafe { put(&t, buf, cap) }
}

/// 1 when the machine takes another desktop size while the session runs (known a moment
/// after connecting), else 0.
///
/// # Safety
/// As `rdp_status`.
#[no_mangle]
pub unsafe extern "C" fn rdp_resizable(s: *const Session) -> i32 {
    unsafe { session(s) }.map(|s| i32::from(s.resizable())).unwrap_or(0)
}

/// Asks for another desktop size (pixels). The picture's size (`rdp_frame_info`)
/// follows once the machine has laid the desktop out anew.
///
/// # Safety
/// As `rdp_status`.
#[no_mangle]
pub unsafe extern "C" fn rdp_resize(s: *const Session, width: i32, height: i32) {
    if let Some(s) = unsafe { session(s) } {
        s.resize(clamp(width), clamp(height));
    }
}

/// Ends the session; the handle stays valid until `rdp_free`.
///
/// # Safety
/// As `rdp_status`.
#[no_mangle]
pub unsafe extern "C" fn rdp_close(s: *const Session) {
    if let Some(s) = unsafe { session(s) } {
        s.close();
    }
}

/// Ends the session and gives the handle back. It must not be used afterwards.
///
/// # Safety
/// `s` must come from `rdp_start` and be freed only once.
#[no_mangle]
pub unsafe extern "C" fn rdp_free(s: *mut Session) {
    if s.is_null() {
        return;
    }
    let s = unsafe { Box::from_raw(s) };
    s.close();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::{CStr, CString};

    #[test]
    fn a_machine_that_is_not_there_ends_as_failed_with_a_text() {
        // A port on this machine with nothing behind it: no network is touched.
        let host = CString::new("127.0.0.1").unwrap();
        let empty = CString::new("").unwrap();
        let s = unsafe { rdp_start(host.as_ptr(), 9, empty.as_ptr(), empty.as_ptr(), empty.as_ptr(), 1280, 800, empty.as_ptr(), empty.as_ptr()) };
        let mut buf = vec![0u8; 400];
        let mut last = (CONNECTING, String::new());
        for _ in 0..150 {
            let st = unsafe { rdp_status(s, buf.as_mut_ptr() as *mut c_char, buf.len() as i32) };
            last = (st, unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char) }.to_string_lossy().into_owned());
            if st != CONNECTING {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(last.0, FAILED, "{}", last.1);
        assert!(last.1.contains("nicht erreichbar"), "{}", last.1);
        // Nothing to show, no certificate seen, and input into it does nothing.
        let (mut w, mut h) = (1, 1);
        assert_eq!(unsafe { rdp_frame_info(s, &mut w, &mut h) }, 0);
        assert_eq!((w, h), (0, 0));
        assert_eq!(unsafe { rdp_certificate(s, buf.as_mut_ptr() as *mut c_char, buf.len() as i32) }, 0);
        unsafe {
            rdp_mouse(s, 1, 1, 10, 10);
            rdp_text(s, host.as_ptr());
            rdp_key(s, 0x1C, 0);
            rdp_ctrl_alt_del(s);
            rdp_clipboard_send(s, host.as_ptr());
            assert_eq!(rdp_clipboard_take(s, buf.as_mut_ptr() as *mut c_char, buf.len() as i32), 0);
            assert_eq!(rdp_resizable(s), 0);
            rdp_resize(s, 1024, 768);
            rdp_close(s);
            // A failure stays a failure: the reason is still there after closing.
            assert_eq!(rdp_status(s, buf.as_mut_ptr() as *mut c_char, buf.len() as i32), FAILED);
            rdp_free(s);
        }
    }

    #[test]
    fn letters_digits_and_modifiers_as_scan_codes() {
        assert_eq!(letter_key('c'), Some(0x2E));
        assert_eq!(letter_key('C'), Some(0x2E));
        assert_eq!(letter_key('a'), Some(0x1E));
        assert_eq!(letter_key('q'), Some(0x10));
        assert_eq!(letter_key('p'), Some(0x19));
        assert_eq!(letter_key('l'), Some(0x26));
        assert_eq!(letter_key('m'), Some(0x32));
        assert_eq!(letter_key('1'), Some(0x02));
        assert_eq!(letter_key('0'), Some(0x0B));
        assert_eq!(letter_key('ä'), None);
        assert_eq!(modifiers(0), Vec::<u16>::new());
        assert_eq!(modifiers(1 | 2 | 4 | 8), vec![scan::SHIFT, scan::CONTROL, scan::ALT, scan::WINDOWS]);
    }

    #[test]
    fn null_handles_do_nothing() {
        unsafe {
            assert_eq!(rdp_status(std::ptr::null(), std::ptr::null_mut(), 0), FAILED);
            assert_eq!(rdp_frame_copy(std::ptr::null(), std::ptr::null_mut(), 0), 0);
            rdp_mouse(std::ptr::null(), 0, 0, 0, 0);
            assert_eq!(rdp_clipboard_take(std::ptr::null(), std::ptr::null_mut(), 0), 0);
            assert_eq!(rdp_resizable(std::ptr::null()), 0);
            rdp_resize(std::ptr::null(), 800, 600);
            rdp_close(std::ptr::null());
            rdp_free(std::ptr::null_mut());
        }
    }
}
