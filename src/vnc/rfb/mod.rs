//! The viewer inside the tab: a small RFB (VNC) client that speaks the open part of
//! the protocol, so a connection shows without RealVNC installed. It handles
//! RFB 3.3/3.7/3.8, security None and VncAuth (RFB security types 1 and 2 — the
//! encrypted RealVNC types RA2 are RealVNC's own and not supported), and the
//! Raw, CopyRect, RRE, Hextile and ZRLE pixel encodings, the ones every server offers.
//!
//! It runs on its own thread and talks to the UI through a shared `Shared`: the thread
//! writes the framebuffer and status, the UI reads them and posts key and pointer
//! events back. Nothing here blocks the UI.

mod conn;
mod decode;
mod proto;

pub use conn::spawn;

use std::sync::{Arc, Mutex};

/// A pointer button, as RFB numbers its mask bits.
#[derive(Clone, Copy)]
pub enum Button {
    Left = 1,
    Middle = 2,
    Right = 4,
    WheelUp = 8,
    WheelDown = 16,
    /// Buttons 6 and 7: sideways scrolling (trackpads, tilt wheels).
    WheelLeft = 32,
    WheelRight = 64,
}

/// What the UI sends to the connection thread.
pub enum Input {
    Pointer { x: u16, y: u16, mask: u8 },
    Key { keysym: u32, down: bool },
    /// Clipboard text to push to the server (ClientCutText).
    Cut(String),
    Close,
}

/// The connection's state, shared between the thread and the UI.
pub struct Shared {
    pub status: Mutex<Status>,
    /// The screen: width, height, and RGBA pixels (4 bytes each), top-left first.
    pub frame: Mutex<Frame>,
    /// Set by the thread each time the frame changed, cleared by the UI once it uploaded.
    pub dirty: std::sync::atomic::AtomicBool,
    /// Text the server put on its clipboard (ServerCutText).
    pub clipboard: Mutex<Option<String>>,
    /// A new pointer shape from the server, until the UI takes it.
    pub cursor: Mutex<Option<Cursor>>,
    pub tx: Mutex<Option<std::sync::mpsc::Sender<Input>>>,
}

#[derive(Default)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
    /// The desktop's name from the server, for the tab's title.
    pub name: String,
    /// What changed since the UI last uploaded: rectangles (x, y, w, h), or the whole
    /// screen. The UI then sends only these parts to the graphics card.
    pub damage: Damage,
}

/// The server's mouse pointer (Cursor pseudo-encoding): RGBA with transparency, and the
/// hotspot, the pixel that clicks. The viewer draws it itself where the local mouse is,
/// so it moves without delay. A Mac's Screen Sharing never draws the pointer into the
/// picture; it only ever sends it this way. Zero size means the pointer is hidden.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Cursor {
    pub width: u16,
    pub height: u16,
    pub hot_x: u16,
    pub hot_y: u16,
    pub rgba: Vec<u8>,
}

/// Changed parts of the frame, collected until the UI takes them.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Damage {
    pub full: bool,
    pub rects: Vec<[u16; 4]>,
}

impl Damage {
    /// Beyond this many rectangles one upload of the whole screen is cheaper.
    pub const MAX_RECTS: usize = 32;

    pub fn add(&mut self, r: [u16; 4]) {
        if self.full || r[2] == 0 || r[3] == 0 {
            return;
        }
        if self.rects.len() >= Self::MAX_RECTS {
            self.set_full();
        } else {
            self.rects.push(r);
        }
    }

    pub fn set_full(&mut self) {
        self.full = true;
        self.rects.clear();
    }

    pub fn take(&mut self) -> Damage {
        std::mem::take(self)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Connecting,
    Authenticating,
    Connected,
    Closed(String),
    Error(String),
}

impl Default for Status {
    fn default() -> Self {
        Status::Connecting
    }
}

impl Shared {
    pub fn new() -> Arc<Self> {
        Arc::new(Shared {
            status: Mutex::new(Status::Connecting),
            frame: Mutex::new(Frame::default()),
            dirty: std::sync::atomic::AtomicBool::new(false),
            clipboard: Mutex::new(None),
            cursor: Mutex::new(None),
            tx: Mutex::new(None),
        })
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    pub fn send(&self, input: Input) {
        if let Some(tx) = self.tx.lock().unwrap().as_ref() {
            let _ = tx.send(input);
        }
    }

    fn set_status(&self, s: Status) {
        *self.status.lock().unwrap() = s;
    }

    fn mark_dirty(&self) {
        self.dirty.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
