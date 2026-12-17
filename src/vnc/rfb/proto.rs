//! The bytes of the RFB protocol: the pixel format we ask the server for, and small
//! readers/writers over a stream. We ask for 32-bit true colour, 8 bits each, so the
//! decoders can copy pixels straight into RGBA.

use std::io::{self, Read, Write};

/// RFB message types, server → client.
pub const FRAMEBUFFER_UPDATE: u8 = 0;
pub const SET_COLOUR_MAP: u8 = 1;
pub const BELL: u8 = 2;
pub const SERVER_CUT_TEXT: u8 = 3;

/// Encodings we offer, best first. Negative numbers are pseudo-encodings.
pub const ENC_RAW: i32 = 0;
pub const ENC_COPY_RECT: i32 = 1;
pub const ENC_RRE: i32 = 2;
pub const ENC_HEXTILE: i32 = 5;
pub const ENC_ZRLE: i32 = 16;
pub const ENC_DESKTOP_SIZE: i32 = -223;
pub const ENC_LAST_RECT: i32 = -224;
pub const ENC_CURSOR: i32 = -239;
pub const ENC_X_CURSOR: i32 = -240;

/// The 16-byte PIXEL_FORMAT we set: 32 bpp, depth 24, little-endian, true colour,
/// red/green/blue max 255 at shifts 16/8/0 — i.e. BGRA in memory, which we turn to RGBA.
pub struct PixelFormat {
    pub bits_per_pixel: u8,
    pub depth: u8,
    pub big_endian: bool,
    pub true_colour: bool,
    pub red_max: u16,
    pub green_max: u16,
    pub blue_max: u16,
    pub red_shift: u8,
    pub green_shift: u8,
    pub blue_shift: u8,
}

impl PixelFormat {
    /// Our chosen format.
    pub fn ours() -> Self {
        PixelFormat {
            bits_per_pixel: 32,
            depth: 24,
            big_endian: false,
            true_colour: true,
            red_max: 255,
            green_max: 255,
            blue_max: 255,
            red_shift: 16,
            green_shift: 8,
            blue_shift: 0,
        }
    }

    pub fn bytes(&self) -> [u8; 16] {
        [
            self.bits_per_pixel,
            self.depth,
            self.big_endian as u8,
            self.true_colour as u8,
            (self.red_max >> 8) as u8,
            self.red_max as u8,
            (self.green_max >> 8) as u8,
            self.green_max as u8,
            (self.blue_max >> 8) as u8,
            self.blue_max as u8,
            self.red_shift,
            self.green_shift,
            self.blue_shift,
            0,
            0,
            0,
        ]
    }
}

/// Reads exactly `n` bytes.
pub fn read_vec(r: &mut impl Read, n: usize) -> io::Result<Vec<u8>> {
    let mut v = vec![0u8; n];
    r.read_exact(&mut v)?;
    Ok(v)
}

pub fn read_u8(r: &mut impl Read) -> io::Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}

pub fn read_u16(r: &mut impl Read) -> io::Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_be_bytes(b))
}

pub fn read_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_be_bytes(b))
}

pub fn read_i32(r: &mut impl Read) -> io::Result<i32> {
    Ok(read_u32(r)? as i32)
}

/// The three client messages we send.
pub fn set_pixel_format(w: &mut impl Write, pf: &PixelFormat) -> io::Result<()> {
    let mut msg = vec![0u8, 0, 0, 0];
    msg.extend_from_slice(&pf.bytes());
    w.write_all(&msg)
}

pub fn set_encodings(w: &mut impl Write, encs: &[i32]) -> io::Result<()> {
    let mut msg = vec![2u8, 0];
    msg.extend_from_slice(&(encs.len() as u16).to_be_bytes());
    for &e in encs {
        msg.extend_from_slice(&e.to_be_bytes());
    }
    w.write_all(&msg)
}

pub fn framebuffer_update_request(w: &mut impl Write, incremental: bool, width: u16, height: u16) -> io::Result<()> {
    let mut msg = vec![3u8, incremental as u8];
    msg.extend_from_slice(&0u16.to_be_bytes());
    msg.extend_from_slice(&0u16.to_be_bytes());
    msg.extend_from_slice(&width.to_be_bytes());
    msg.extend_from_slice(&height.to_be_bytes());
    w.write_all(&msg)
}

pub fn pointer_event(w: &mut impl Write, mask: u8, x: u16, y: u16) -> io::Result<()> {
    let mut msg = vec![5u8, mask];
    msg.extend_from_slice(&x.to_be_bytes());
    msg.extend_from_slice(&y.to_be_bytes());
    w.write_all(&msg)
}

pub fn key_event(w: &mut impl Write, down: bool, keysym: u32) -> io::Result<()> {
    let mut msg = vec![4u8, down as u8, 0, 0];
    msg.extend_from_slice(&keysym.to_be_bytes());
    w.write_all(&msg)
}

pub fn client_cut_text(w: &mut impl Write, text: &str) -> io::Result<()> {
    let bytes = text.as_bytes();
    let mut msg = vec![6u8, 0, 0, 0];
    msg.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    msg.extend_from_slice(bytes);
    w.write_all(&msg)
}
