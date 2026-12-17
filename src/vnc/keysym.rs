//! egui keys and typed text → X11 keysyms, the numbers RFB key events carry.

use eframe::egui::Key;

/// A printable character as its keysym. Latin-1 and ASCII map to their code point;
/// anything else uses the X11 "Unicode plus 0x01000000" form, which modern servers accept.
pub fn char_keysym(c: char) -> u32 {
    let u = c as u32;
    if u <= 0xff { u } else { 0x0100_0000 + u }
}

/// The most characters "type the clipboard" sends at once.
pub const MAX_TYPED_CHARS: usize = 20_000;

/// Text to type on the remote screen, as keysyms: line breaks become Return, tabs Tab,
/// other control characters are left out. Stops after `MAX_TYPED_CHARS` characters;
/// the flag says whether it had to. For servers that do not take the clipboard
/// (Apple's Screen Sharing ignores RFB cut text).
pub fn text_keysyms(text: &str) -> (Vec<u32>, bool) {
    let mut out = Vec::new();
    for c in text.chars().filter(|c| *c != '\r') {
        if out.len() == MAX_TYPED_CHARS {
            return (out, true);
        }
        match c {
            '\n' => out.push(0xff0d),
            '\t' => out.push(0xff09),
            c if c.is_control() => {}
            c => out.push(char_keysym(c)),
        }
    }
    (out, false)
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

/// A key pressed together with Ctrl or ⌘, where egui sends no text: letters, digits
/// and punctuation as the keysym of the unshifted character (lower-case letters), so
/// Ctrl+C or ⌘A reach the server as such. None for keys `key_keysym` already covers.
pub fn shortcut_keysym(key: Key) -> Option<u32> {
    if key_keysym(key).is_some() {
        return None;
    }
    // Punctuation by hand: egui names some of them with typographic signs (Minus is "−").
    let punct = match key {
        Key::Minus => Some('-'),
        Key::Plus => Some('+'),
        Key::Equals => Some('='),
        Key::Comma => Some(','),
        Key::Period => Some('.'),
        Key::Colon => Some(':'),
        Key::Semicolon => Some(';'),
        Key::Slash => Some('/'),
        Key::Backslash => Some('\\'),
        Key::Pipe => Some('|'),
        Key::Questionmark => Some('?'),
        Key::Exclamationmark => Some('!'),
        Key::OpenBracket => Some('['),
        Key::CloseBracket => Some(']'),
        Key::OpenCurlyBracket => Some('{'),
        Key::CloseCurlyBracket => Some('}'),
        Key::Backtick => Some('`'),
        Key::Quote => Some('\''),
        _ => None,
    };
    if let Some(c) = punct {
        return Some(c as u32);
    }
    let s = key.name();
    let mut chars = s.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_graphic() => Some(c.to_ascii_lowercase() as u32),
        _ => None,
    }
}

/// Keysyms for the modifier keys. The VNC viewer holds them down on the server while
/// they are held here, so Shift+arrow, Ctrl+C or ⌘Tab arrive as one combination.
pub const SHIFT_L: u32 = 0xffe1;
pub const CTRL_L: u32 = 0xffe3;
pub const ALT_L: u32 = 0xffe9;
/// The Mac's Command key (⌘). A Mac's Screen Sharing reads it as Command; on Windows and
/// Linux it is the Windows (Super) key, as in RealVNC and TigerVNC.
pub const SUPER_L: u32 = 0xffeb;

/// Modifier state as the server should see it, in the order they are pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub cmd: bool,
}

impl Held {
    pub fn from_modifiers(m: eframe::egui::Modifiers) -> Self {
        Held { shift: m.shift, ctrl: m.ctrl, alt: m.alt, cmd: m.mac_cmd }
    }

    fn list(self) -> [(bool, u32); 4] {
        [(self.ctrl, CTRL_L), (self.alt, ALT_L), (self.cmd, SUPER_L), (self.shift, SHIFT_L)]
    }

    /// The key events that take the server from `self` to `next`: releases first (in
    /// reverse order), then presses.
    pub fn changes_to(self, next: Held) -> Vec<(u32, bool)> {
        let (now, want) = (self.list(), next.list());
        let mut out = Vec::new();
        for i in (0..4).rev() {
            if now[i].0 && !want[i].0 {
                out.push((now[i].1, false));
            }
        }
        for i in 0..4 {
            if !now[i].0 && want[i].0 {
                out.push((want[i].1, true));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_text_becomes_keys() {
        let (keys, cut) = text_keysyms("Hä\r\n\tx\u{7}");
        assert_eq!(keys, vec!['H' as u32, 0xe4, 0xff0d, 0xff09, 'x' as u32]);
        assert!(!cut);
        let long = "a".repeat(MAX_TYPED_CHARS + 1);
        let (keys, cut) = text_keysyms(&long);
        assert_eq!(keys.len(), MAX_TYPED_CHARS);
        assert!(cut);
        assert!(!text_keysyms(&long[1..]).1);
    }

    #[test]
    fn shortcut_keys_are_lower_case_characters() {
        assert_eq!(shortcut_keysym(Key::C), Some('c' as u32));
        assert_eq!(shortcut_keysym(Key::Num5), Some('5' as u32));
        assert_eq!(shortcut_keysym(Key::Minus), Some('-' as u32));
        assert_eq!(shortcut_keysym(Key::Comma), Some(',' as u32));
        assert_eq!(shortcut_keysym(Key::Quote), Some('\'' as u32));
        assert_eq!(shortcut_keysym(Key::Z), Some('z' as u32));
        // Keys with their own keysym are not doubled here.
        assert_eq!(shortcut_keysym(Key::Enter), None);
        assert_eq!(shortcut_keysym(Key::Space), None);
        assert_eq!(shortcut_keysym(Key::F5), None);
    }

    #[test]
    fn modifier_changes_release_before_pressing() {
        let none = Held::default();
        let cmd_shift = Held { shift: true, cmd: true, ..none };
        assert_eq!(none.changes_to(cmd_shift), vec![(SUPER_L, true), (SHIFT_L, true)]);
        assert_eq!(cmd_shift.changes_to(none), vec![(SHIFT_L, false), (SUPER_L, false)]);
        let ctrl = Held { ctrl: true, ..none };
        assert_eq!(cmd_shift.changes_to(ctrl), vec![(SHIFT_L, false), (SUPER_L, false), (CTRL_L, true)]);
        assert!(ctrl.changes_to(ctrl).is_empty());
    }
}
