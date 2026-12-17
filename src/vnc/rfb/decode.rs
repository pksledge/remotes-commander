//! Turning the server's rectangles into RGBA pixels. The framebuffer is one RGBA
//! buffer; each decoder writes a rectangle into it. We always ask for 32-bit pixels
//! (proto::PixelFormat::ours), so a pixel is 4 bytes B,G,R,x that we store as R,G,B,255.

use super::proto::*;
use flate2::{Decompress, FlushDecompress};
use std::io::{self, Read};

/// The framebuffer plus the ZRLE zlib stream, which is shared across all ZRLE rectangles
/// of a connection and must never be reset.
pub struct Surface {
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
    /// One inflater for the whole connection: each ZRLE rectangle continues the stream
    /// (sync-flushed, never finished), so only the new bytes are inflated each time.
    zlib: Decompress,
}

impl Surface {
    pub fn new(width: u16, height: u16) -> Self {
        Surface { width, height, rgba: vec![0u8; width as usize * height as usize * 4], zlib: Decompress::new(true) }
    }

    /// Inflates the next piece of the ZRLE stream.
    fn inflate(&mut self, input: &[u8]) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(input.len() * 4 + 4096);
        let mut pos = 0usize;
        loop {
            if out.capacity() - out.len() < 16 * 1024 {
                out.reserve(64 * 1024);
            }
            let (in0, out0) = (self.zlib.total_in(), self.zlib.total_out());
            self.zlib
                .decompress_vec(&input[pos..], &mut out, FlushDecompress::Sync)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("ZRLE: {e}")))?;
            pos += (self.zlib.total_in() - in0) as usize;
            let progressed = self.zlib.total_in() != in0 || self.zlib.total_out() != out0;
            // Done once all input is taken and the output buffer wasn't filled up.
            if (pos >= input.len() && out.len() < out.capacity()) || !progressed {
                break;
            }
        }
        Ok(out)
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        self.width = width;
        self.height = height;
        self.rgba = vec![0u8; width as usize * height as usize * 4];
    }

    fn put(&mut self, x: usize, y: usize, px: [u8; 4]) {
        if x < self.width as usize && y < self.height as usize {
            let i = (y * self.width as usize + x) * 4;
            self.rgba[i..i + 4].copy_from_slice(&px);
        }
    }

    fn fill(&mut self, rx: usize, ry: usize, rw: usize, rh: usize, px: [u8; 4]) {
        for y in ry..ry + rh {
            for x in rx..rx + rw {
                self.put(x, y, px);
            }
        }
    }
}

/// One 32-bit server pixel (B,G,R,x in our format) as RGBA.
fn pixel32(b: &[u8]) -> [u8; 4] {
    [b[2], b[1], b[0], 255]
}

/// A compressed pixel in ZRLE/Hextile "CPIXEL" form: 3 bytes R?,G?,B? — for our format
/// the three least-significant bytes, i.e. B,G,R.
fn cpixel(b: &[u8]) -> [u8; 4] {
    [b[2], b[1], b[0], 255]
}

pub fn raw(s: &mut Surface, r: &mut impl Read, rx: u16, ry: u16, rw: u16, rh: u16) -> io::Result<()> {
    let data = read_vec(r, rw as usize * rh as usize * 4)?;
    for y in 0..rh as usize {
        for x in 0..rw as usize {
            let i = (y * rw as usize + x) * 4;
            s.put(rx as usize + x, ry as usize + y, pixel32(&data[i..i + 4]));
        }
    }
    Ok(())
}

pub fn copy_rect(s: &mut Surface, r: &mut impl Read, rx: u16, ry: u16, rw: u16, rh: u16) -> io::Result<()> {
    let sx = read_u16(r)? as usize;
    let sy = read_u16(r)? as usize;
    // Copy into a scratch first, so overlapping source and destination are safe.
    let mut buf = vec![0u8; rw as usize * rh as usize * 4];
    for y in 0..rh as usize {
        for x in 0..rw as usize {
            if sx + x < s.width as usize && sy + y < s.height as usize {
                let si = ((sy + y) * s.width as usize + (sx + x)) * 4;
                buf[(y * rw as usize + x) * 4..][..4].copy_from_slice(&s.rgba[si..si + 4]);
            }
        }
    }
    for y in 0..rh as usize {
        for x in 0..rw as usize {
            let bi = (y * rw as usize + x) * 4;
            s.put(rx as usize + x, ry as usize + y, buf[bi..bi + 4].try_into().unwrap());
        }
    }
    Ok(())
}

pub fn rre(s: &mut Surface, r: &mut impl Read, rx: u16, ry: u16, rw: u16, rh: u16) -> io::Result<()> {
    let count = read_u32(r)?;
    let bg = pixel32(&read_vec(r, 4)?);
    s.fill(rx as usize, ry as usize, rw as usize, rh as usize, bg);
    for _ in 0..count {
        let px = pixel32(&read_vec(r, 4)?);
        let sx = read_u16(r)?;
        let sy = read_u16(r)?;
        let sw = read_u16(r)?;
        let sh = read_u16(r)?;
        s.fill((rx + sx) as usize, (ry + sy) as usize, sw as usize, sh as usize, px);
    }
    Ok(())
}

pub fn hextile(s: &mut Surface, r: &mut impl Read, rx: u16, ry: u16, rw: u16, rh: u16) -> io::Result<()> {
    let mut bg = [0u8, 0, 0, 255];
    let mut fg = [255u8, 255, 255, 255];
    let mut ty = ry;
    while ty < ry + rh {
        let th = 16.min(ry + rh - ty);
        let mut tx = rx;
        while tx < rx + rw {
            let tw = 16.min(rx + rw - tx);
            let flags = read_u8(r)?;
            if flags & 1 != 0 {
                raw(s, r, tx, ty, tw, th)?;
            } else {
                if flags & 2 != 0 {
                    bg = pixel32(&read_vec(r, 4)?);
                }
                if flags & 4 != 0 {
                    fg = pixel32(&read_vec(r, 4)?);
                }
                s.fill(tx as usize, ty as usize, tw as usize, th as usize, bg);
                if flags & 8 != 0 {
                    let n = read_u8(r)?;
                    for _ in 0..n {
                        let colour = if flags & 16 != 0 { pixel32(&read_vec(r, 4)?) } else { fg };
                        let xy = read_u8(r)?;
                        let wh = read_u8(r)?;
                        let sx = (xy >> 4) as u16;
                        let sy = (xy & 0x0f) as u16;
                        let sw = (wh >> 4) as u16 + 1;
                        let sh = (wh & 0x0f) as u16 + 1;
                        s.fill((tx + sx) as usize, (ty + sy) as usize, sw as usize, sh as usize, colour);
                    }
                }
            }
            tx += tw;
        }
        ty += th;
    }
    Ok(())
}

pub fn zrle(s: &mut Surface, r: &mut impl Read, rx: u16, ry: u16, rw: u16, rh: u16) -> io::Result<()> {
    let len = read_u32(r)? as usize;
    let chunk = read_vec(r, len)?;
    let out = s.inflate(&chunk)?;
    let mut rd = &out[..];
    // Each tile is 64x64, left to right, top to bottom.
    let mut ty = ry;
    while ty < ry + rh {
        let th = 64.min(ry + rh - ty);
        let mut tx = rx;
        while tx < rx + rw {
            let tw = 64.min(rx + rw - tx);
            zrle_tile(s, &mut rd, tx, ty, tw, th)?;
            tx += tw;
        }
        ty += th;
    }
    Ok(())
}

fn read_run(r: &mut &[u8]) -> io::Result<usize> {
    let mut run = 1usize;
    let mut b = read_u8(r)?;
    run += b as usize;
    while b == 255 {
        b = read_u8(r)?;
        run += b as usize;
    }
    Ok(run)
}

/// One ZRLE tile. The sub-encoding byte decides the form (RFB ZRLE):
/// 0 raw, 1 solid, 2..=16 packed palette, 128 plain RLE, 130..=255 palette RLE.
fn zrle_tile(s: &mut Surface, r: &mut &[u8], tx: u16, ty: u16, tw: u16, th: u16) -> io::Result<()> {
    let sub = read_u8(r)?;
    let count = tw as usize * th as usize;
    match sub {
        0 => {
            for i in 0..count {
                let px = cpixel(&read_vec(r, 3)?);
                put_tile(s, tx, ty, tw, i, px);
            }
        }
        1 => {
            let px = cpixel(&read_vec(r, 3)?);
            for i in 0..count {
                put_tile(s, tx, ty, tw, i, px);
            }
        }
        2..=16 => {
            let size = sub as usize;
            let palette: Vec<[u8; 4]> = (0..size).map(|_| cpixel(&read_vec(r, 3).unwrap_or_default())).collect();
            let bits = if size > 4 { 4 } else if size > 2 { 2 } else { 1 };
            for y in 0..th as usize {
                let mut bitbuf = 0u32;
                let mut nbits = 0;
                for x in 0..tw as usize {
                    if nbits < bits {
                        bitbuf = (bitbuf << 8) | read_u8(r)? as u32;
                        nbits += 8;
                    }
                    nbits -= bits;
                    let idx = ((bitbuf >> nbits) & ((1 << bits) - 1)) as usize;
                    put_tile(s, tx, ty, tw, y * tw as usize + x, palette[idx.min(size - 1)]);
                }
            }
        }
        128 => {
            let mut idx = 0;
            while idx < count {
                let px = cpixel(&read_vec(r, 3)?);
                let run = read_run(r)?;
                for _ in 0..run.min(count - idx) {
                    put_tile(s, tx, ty, tw, idx, px);
                    idx += 1;
                }
            }
        }
        130..=255 => {
            let size = (sub - 128) as usize;
            let palette: Vec<[u8; 4]> = (0..size).map(|_| cpixel(&read_vec(r, 3).unwrap_or_default())).collect();
            let mut idx = 0;
            while idx < count {
                let pi = read_u8(r)? as usize;
                let colour = palette[(pi & 0x7f).min(size - 1)];
                let run = if pi & 0x80 != 0 { read_run(r)? } else { 1 };
                for _ in 0..run.min(count - idx) {
                    put_tile(s, tx, ty, tw, idx, colour);
                    idx += 1;
                }
            }
        }
        _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "ZRLE-Teilcode 17..127 ungenutzt")),
    }
    Ok(())
}

fn put_tile(s: &mut Surface, tx: u16, ty: u16, tw: u16, i: usize, px: [u8; 4]) {
    let x = tx as usize + i % tw as usize;
    let y = ty as usize + i / tw as usize;
    s.put(x, y, px);
}

/// The Cursor pseudo-encoding (RichCursor, -239): `w`×`h` pixels in our format, then a
/// bitmask, one bit per pixel (rows padded to whole bytes, highest bit first), 1 = shown.
pub fn rich_cursor(r: &mut impl Read, hot_x: u16, hot_y: u16, w: u16, h: u16) -> io::Result<super::Cursor> {
    let (wu, hu) = (w as usize, h as usize);
    let pixels = read_vec(r, wu * hu * 4)?;
    let mask = read_vec(r, (wu + 7) / 8 * hu)?;
    let mut rgba = Vec::with_capacity(wu * hu * 4);
    for y in 0..hu {
        for x in 0..wu {
            let i = (y * wu + x) * 4;
            let mut px = pixel32(&pixels[i..i + 4]);
            px[3] = if bit(&mask, wu, x, y) { 255 } else { 0 };
            rgba.extend_from_slice(&px);
        }
    }
    Ok(super::Cursor { width: w, height: h, hot_x, hot_y, rgba })
}

/// The XCursor pseudo-encoding (-240): two colours (R,G,B each), a bitmap choosing
/// between them and a bitmask as in `rich_cursor`. Nothing follows when the size is zero.
pub fn x_cursor(r: &mut impl Read, hot_x: u16, hot_y: u16, w: u16, h: u16) -> io::Result<super::Cursor> {
    let (wu, hu) = (w as usize, h as usize);
    if wu == 0 || hu == 0 {
        return Ok(super::Cursor { width: 0, height: 0, hot_x, hot_y, rgba: Vec::new() });
    }
    let colours = read_vec(r, 6)?;
    let bits = read_vec(r, (wu + 7) / 8 * hu)?;
    let mask = read_vec(r, (wu + 7) / 8 * hu)?;
    let mut rgba = Vec::with_capacity(wu * hu * 4);
    for y in 0..hu {
        for x in 0..wu {
            let c = if bit(&bits, wu, x, y) { &colours[0..3] } else { &colours[3..6] };
            let a = if bit(&mask, wu, x, y) { 255 } else { 0 };
            rgba.extend_from_slice(&[c[0], c[1], c[2], a]);
        }
    }
    Ok(super::Cursor { width: w, height: h, hot_x, hot_y, rgba })
}

/// Bit (x, y) of a bitmap whose rows are padded to whole bytes, highest bit first.
fn bit(bits: &[u8], width: usize, x: usize, y: usize) -> bool {
    bits[y * ((width + 7) / 8) + x / 8] & (0x80 >> (x % 8)) != 0
}

#[cfg(test)]
mod cursor_tests {
    use super::*;

    #[test]
    fn rich_cursor_takes_colours_and_mask() {
        // 2×2: pixels in B,G,R,x; mask 10 / 01.
        let mut data = vec![];
        for (b, g, r) in [(1, 2, 3), (4, 5, 6), (7, 8, 9), (10, 11, 12)] {
            data.extend_from_slice(&[b, g, r, 0]);
        }
        data.extend_from_slice(&[0b1000_0000, 0b0100_0000]);
        let c = rich_cursor(&mut &data[..], 1, 0, 2, 2).unwrap();
        assert_eq!((c.width, c.height, c.hot_x, c.hot_y), (2, 2, 1, 0));
        assert_eq!(&c.rgba[0..4], &[3, 2, 1, 255]);
        assert_eq!(&c.rgba[4..8], &[6, 5, 4, 0]);
        assert_eq!(&c.rgba[8..12], &[9, 8, 7, 0]);
        assert_eq!(&c.rgba[12..16], &[12, 11, 10, 255]);
    }

    #[test]
    fn x_cursor_picks_foreground_or_background() {
        // 9 wide: rows take two bytes. Bitmap: first pixel foreground; mask: first and ninth shown.
        let mut data = vec![255, 255, 255, 0, 0, 0];
        data.extend_from_slice(&[0b1000_0000, 0]);
        data.extend_from_slice(&[0b1000_0000, 0b1000_0000]);
        let c = x_cursor(&mut &data[..], 0, 0, 9, 1).unwrap();
        assert_eq!(&c.rgba[0..4], &[255, 255, 255, 255]);
        assert_eq!(&c.rgba[4..8], &[0, 0, 0, 0]);
        assert_eq!(&c.rgba[32..36], &[0, 0, 0, 255]);
        // Zero size: hidden, and no bytes are read.
        let hidden = x_cursor(&mut &[][..], 0, 0, 0, 0).unwrap();
        assert_eq!(hidden.width, 0);
    }
}
