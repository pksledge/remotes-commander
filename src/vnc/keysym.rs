//! egui keys and typed text → X11 keysyms, the numbers RFB key events carry.

use eframe::egui::Key;

/// A printable character as its keysym. Latin-1 and ASCII map to their code point;
/// anything else uses the X11 "Unicode plus 0x01000000" form, which modern servers accept.
pub fn char_keysym(c: char) -> u32 {
    let u = c as u32;
    if u <= 0xff { u } else { 0x0100_0000 + u }
}

/// A non-text key (arrows, function keys, modifiers) as its keysym, or None.
pub fn key_keysym(key: Key) -> Option<u32> {
    Some(match key {
        Key::Backspace => 0xff08,
        Key::Tab => 0xff09,
        Key::Enter => 0xff0d,
        Key::Escape => 0xff1b,
        Key::Delete => 0xffff,
        Key::Home => 0xff50,
        Key::End => 0xff57,
        Key::PageUp => 0xff55,
        Key::PageDown => 0xff56,
        Key::ArrowLeft => 0xff51,
        Key::ArrowUp => 0xff52,
        Key::ArrowRight => 0xff53,
        Key::ArrowDown => 0xff54,
        Key::Insert => 0xff63,
        Key::F1 => 0xffbe,
        Key::F2 => 0xffbf,
        Key::F3 => 0xffc0,
        Key::F4 => 0xffc1,
        Key::F5 => 0xffc2,
        Key::F6 => 0xffc3,
        Key::F7 => 0xffc4,
        Key::F8 => 0xffc5,
        Key::F9 => 0xffc6,
        Key::F10 => 0xffc7,
        Key::F11 => 0xffc8,
        Key::F12 => 0xffc9,
        Key::Space => 0x20,
        _ => return None,
    })
}

/// Keysyms for the modifier keys, pressed around other keys.
pub const SHIFT_L: u32 = 0xffe1;
pub const CTRL_L: u32 = 0xffe3;
pub const ALT_L: u32 = 0xffe9;
