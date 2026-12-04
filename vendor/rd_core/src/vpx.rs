//! VP8/VP9 decoding through libvpx (the decoder RustDesk ships), plus the
//! YUV to RGBA conversion for display.

#[cfg(has_vpx)]
use std::ffi::{c_char, c_int, c_long, c_uint, c_void};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Vp8,
    Vp9,
}

/// A decoded picture, 4 bytes a pixel, row by row: red, green, blue, 255 – or blue,
/// green, red, 255 where `set_bgra(true)` asked for that order.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// The byte order of the pictures: false (default) = RGBA, as the Windows/Mac app's
/// drawing takes it; true = BGRA, the order an iPhone/iPad puts on screen without
/// converting every picture once more.
static BGRA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_bgra(on: bool) {
    BGRA.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// How many threads a job on pictures may use: the machine's, but not more than `most`.
fn threads(most: usize) -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, most)
}

/// One picture's planes as the decoder hands them out.
pub struct Planes<'a> {
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub y_stride: usize,
    pub c_stride: usize,
    pub width: usize,
    pub height: usize,
    /// 1 where the colour planes have half the resolution in that direction (4:2:0
    /// has both), 0 where they have the full one (4:4:4).
    pub x_shift: u32,
    pub y_shift: u32,
}

/// YUV (BT.601, limited range) to 4 bytes a pixel, into `out` (width × height × 4).
/// Large pictures are done in bands on several threads: at full HD and above this is
/// what otherwise costs more than the decoding itself.
pub fn convert(p: &Planes, out: &mut [u8], bgra: bool) {
    let (w, h) = (p.width, p.height);
    if w == 0 || h == 0 || out.len() < w * h * 4 {
        return;
    }
    let out = &mut out[..w * h * 4];
    let bands = if w * h >= 640 * 480 { threads(4).min(h) } else { 1 };
    if bands <= 1 {
        convert_rows(p, 0, out, bgra);
        return;
    }
    let rows = h.div_ceil(bands);
    std::thread::scope(|scope| {
        for (i, band) in out.chunks_mut(rows * w * 4).enumerate() {
            scope.spawn(move || convert_rows(p, i * rows, band, bgra));
        }
    });
}

/// The rows from `first` on that fit into `out`.
fn convert_rows(p: &Planes, first: usize, out: &mut [u8], bgra: bool) {
    let w = p.width;
    let cw = (w + p.x_shift as usize) >> p.x_shift;
    let clamp = |x: i32| (x >> 8).clamp(0, 255) as u8;
    for (i, line) in out.chunks_exact_mut(w * 4).enumerate() {
        let row = first + i;
        let y = &p.y[row * p.y_stride..][..w];
        let c = (row >> p.y_shift) * p.c_stride;
        let (u, v) = (&p.u[c..][..cw], &p.v[c..][..cw]);
        // The colour part is the same for the pixels that share a colour sample.
        let step = 1usize << p.x_shift;
        for ((px, ys), (&u, &v)) in line.chunks_mut(4 * step).zip(y.chunks(step)).zip(u.iter().zip(v)) {
            let (d, e) = (i32::from(u) - 128, i32::from(v) - 128);
            let (r_add, g_add, b_add) = (409 * e + 128, -100 * d - 208 * e + 128, 516 * d + 128);
            for (o, &y) in px.chunks_exact_mut(4).zip(ys) {
                let l = (i32::from(y) - 16).max(0) * 298;
                let (r, g, b) = (clamp(l + r_add), clamp(l + g_add), clamp(l + b_add));
                o.copy_from_slice(&if bgra { [b, g, r, 255] } else { [r, g, b, 255] });
            }
        }
    }
}

#[cfg(has_vpx)]
mod ffi {
    use super::*;
    pub const DECODER_ABI_VERSION: c_int = 3 + 4 + 5;
    pub const IMG_FMT_I420: c_int = 0x102;
    pub const IMG_FMT_I444: c_int = 0x106;

    #[repr(C)]
    pub struct CodecCtx {
        pub name: *const c_char,
        pub iface: *const c_void,
        pub err: c_int,
        pub err_detail: *const c_char,
        pub init_flags: c_long,
        pub config: *const c_void,
        pub priv_: *mut c_void,
    }

    #[repr(C)]
    pub struct Image {
        pub fmt: c_int,
        pub cs: c_int,
        pub range: c_int,
        pub w: c_uint,
        pub h: c_uint,
        pub bit_depth: c_uint,
        pub d_w: c_uint,
        pub d_h: c_uint,
        pub r_w: c_uint,
        pub r_h: c_uint,
        pub x_chroma_shift: c_uint,
        pub y_chroma_shift: c_uint,
        pub planes: [*const u8; 4],
        pub stride: [c_int; 4],
        pub bps: c_int,
        pub user_priv: *mut c_void,
        pub img_data: *mut u8,
        pub img_data_owner: c_int,
        pub self_allocd: c_int,
        pub fb_priv: *mut c_void,
    }

    /// vpx_codec_dec_cfg_t.
    #[repr(C)]
    pub struct DecCfg {
        pub threads: c_uint,
        pub w: c_uint,
        pub h: c_uint,
    }

    extern "C" {
        pub fn vpx_codec_vp8_dx() -> *const c_void;
        pub fn vpx_codec_vp9_dx() -> *const c_void;
        pub fn vpx_codec_dec_init_ver(ctx: *mut CodecCtx, iface: *const c_void, cfg: *const DecCfg, flags: c_long, ver: c_int) -> c_int;
        pub fn vpx_codec_decode(ctx: *mut CodecCtx, data: *const u8, size: c_uint, user_priv: *mut c_void, deadline: c_long) -> c_int;
        pub fn vpx_codec_get_frame(ctx: *mut CodecCtx, iter: *mut *const c_void) -> *const Image;
        pub fn vpx_codec_destroy(ctx: *mut CodecCtx) -> c_int;
    }
}

pub fn available() -> bool {
    cfg!(has_vpx)
}

pub struct Decoder {
    pub codec: Codec,
    #[cfg(has_vpx)]
    ctx: Box<ffi::CodecCtx>,
}

// The decoder is only ever used from one thread at a time.
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new(codec: Codec) -> Option<Self> {
        // Measured with examples/bildbench: on Apple's chips up to four threads make
        // decoding a little faster at every size; on a Windows PC they made a 4K
        // stream more than twice as slow. So only there.
        let threads = if cfg!(any(target_os = "ios", target_os = "macos")) { threads(4) } else { 1 };
        Self::with_threads(codec, threads)
    }

    /// A decoder that uses that many threads.
    #[cfg(has_vpx)]
    pub fn with_threads(codec: Codec, threads: usize) -> Option<Self> {
        let mut ctx = Box::new(ffi::CodecCtx {
            name: std::ptr::null(),
            iface: std::ptr::null(),
            err: 0,
            err_detail: std::ptr::null(),
            init_flags: 0,
            config: std::ptr::null(),
            priv_: std::ptr::null_mut(),
        });
        // SAFETY: ctx is a valid, zeroed context; the interface comes from libvpx.
        let rc = unsafe {
            let iface = match codec {
                Codec::Vp8 => ffi::vpx_codec_vp8_dx(),
                Codec::Vp9 => ffi::vpx_codec_vp9_dx(),
            };
            let cfg = ffi::DecCfg { threads: threads.max(1) as c_uint, w: 0, h: 0 };
            ffi::vpx_codec_dec_init_ver(&mut *ctx, iface, &cfg, 0, ffi::DECODER_ABI_VERSION)
        };
        (rc == 0).then_some(Self { codec, ctx })
    }

    #[cfg(not(has_vpx))]
    pub fn with_threads(_codec: Codec, _threads: usize) -> Option<Self> {
        None
    }

    /// Decodes one compressed frame; returns the last picture it produced.
    #[cfg(has_vpx)]
    pub fn decode(&mut self, data: &[u8]) -> Option<Picture> {
        // SAFETY: data outlives the call; images returned stay valid until the next decode.
        unsafe {
            if ffi::vpx_codec_decode(&mut *self.ctx, data.as_ptr(), data.len() as c_uint, std::ptr::null_mut(), 0) != 0 {
                return None;
            }
            let mut iter: *const c_void = std::ptr::null();
            let mut last = None;
            loop {
                let img = ffi::vpx_codec_get_frame(&mut *self.ctx, &mut iter);
                if img.is_null() {
                    break;
                }
                last = to_rgba(&*img);
            }
            last
        }
    }

    #[cfg(not(has_vpx))]
    pub fn decode(&mut self, _data: &[u8]) -> Option<Picture> {
        None
    }
}

#[cfg(has_vpx)]
impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: the context was initialised in new().
        unsafe {
            ffi::vpx_codec_destroy(&mut *self.ctx);
        }
    }
}

#[cfg(has_vpx)]
unsafe fn to_rgba(img: &ffi::Image) -> Option<Picture> {
    if img.fmt != ffi::IMG_FMT_I420 && img.fmt != ffi::IMG_FMT_I444 {
        return None;
    }
    let (w, h) = (img.d_w as usize, img.d_h as usize);
    let (xs, ys) = (img.x_chroma_shift, img.y_chroma_shift);
    let plane = |i: usize, rows: usize| {
        std::slice::from_raw_parts(img.planes[i], img.stride[i] as usize * rows)
    };
    let ch = (h + ys as usize) >> ys;
    if w == 0 || h == 0 || img.stride[0] <= 0 || img.stride[1] <= 0 || img.stride[2] != img.stride[1] {
        return None;
    }
    let planes = Planes {
        y: plane(0, h),
        u: plane(1, ch),
        v: plane(2, ch),
        y_stride: img.stride[0] as usize,
        c_stride: img.stride[1] as usize,
        width: w,
        height: h,
        x_shift: xs,
        y_shift: ys,
    };
    // Every byte is written by `convert`; filling the picture with zeros first would
    // touch the memory twice.
    let mut rgba = Vec::with_capacity(w * h * 4);
    #[allow(clippy::uninit_vec)]
    rgba.set_len(w * h * 4);
    convert(&planes, &mut rgba, BGRA.load(std::sync::atomic::Ordering::Relaxed));
    Some(Picture { width: w, height: h, rgba })
}

/// BT.601, limited range (what the RustDesk host encodes with).
pub fn yuv_to_rgb(y: i32, u: i32, v: i32) -> [u8; 3] {
    let c = (y - 16).max(0) * 298;
    let d = u - 128;
    let e = v - 128;
    let clamp = |x: i32| ((x + 128) >> 8).clamp(0, 255) as u8;
    [clamp(c + 409 * e), clamp(c - 100 * d - 208 * e), clamp(c + 516 * d)]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colours() {
        assert_eq!(yuv_to_rgb(16, 128, 128), [0, 0, 0]);
        assert_eq!(yuv_to_rgb(235, 128, 128), [255, 255, 255]);
    }

    /// Planes filled with a pattern that walks through all values.
    fn pattern(w: usize, h: usize, xs: u32, ys: u32, pad: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>, usize, usize) {
        let (cw, ch) = ((w + xs as usize) >> xs, (h + ys as usize) >> ys);
        let (ystride, cstride) = (w + pad, cw + pad);
        let fill = |stride: usize, rows: usize, mul: usize, add: usize| (0..stride * rows).map(|i| ((i * mul + add) % 256) as u8).collect::<Vec<u8>>();
        (fill(ystride, h, 7, 3), fill(cstride, ch, 13, 40), fill(cstride, ch, 29, 90), ystride, cstride)
    }

    /// The conversion as it was before: pixel by pixel, straight from the formula.
    fn plain(p: &Planes) -> Vec<u8> {
        let mut out = vec![0u8; p.width * p.height * 4];
        for row in 0..p.height {
            for col in 0..p.width {
                let ci = (row >> p.y_shift) * p.c_stride + (col >> p.x_shift);
                let [r, g, b] = yuv_to_rgb(p.y[row * p.y_stride + col] as i32, p.u[ci] as i32, p.v[ci] as i32);
                out[(row * p.width + col) * 4..][..4].copy_from_slice(&[r, g, b, 255]);
            }
        }
        out
    }

    #[test]
    fn the_fast_conversion_gives_the_same_picture() {
        // Small and large (several threads), odd sizes, 4:2:0 and 4:4:4, padded rows.
        for (w, h, xs, ys, pad) in [(2, 2, 1, 1, 0), (7, 5, 1, 1, 3), (64, 48, 1, 1, 0), (641, 481, 1, 1, 5), (800, 600, 0, 0, 2), (1281, 721, 1, 1, 7)] {
            let (y, u, v, y_stride, c_stride) = pattern(w, h, xs, ys, pad);
            let p = Planes { y: &y, u: &u, v: &v, y_stride, c_stride, width: w, height: h, x_shift: xs, y_shift: ys };
            let want = plain(&p);
            let mut got = vec![0u8; w * h * 4];
            convert(&p, &mut got, false);
            assert!(got == want, "RGBA differs at {w}x{h} shift {xs}/{ys}");
            // BGRA is the same picture with red and blue swapped.
            let mut bgra = vec![0u8; w * h * 4];
            convert(&p, &mut bgra, true);
            assert!(bgra.chunks(4).zip(want.chunks(4)).all(|(b, r)| b[0] == r[2] && b[1] == r[1] && b[2] == r[0] && b[3] == 255), "BGRA differs at {w}x{h}");
        }
    }

    #[test]
    fn a_buffer_too_small_is_left_alone() {
        let (y, u, v, y_stride, c_stride) = pattern(8, 8, 1, 1, 0);
        let p = Planes { y: &y, u: &u, v: &v, y_stride, c_stride, width: 8, height: 8, x_shift: 1, y_shift: 1 };
        let mut small = vec![7u8; 8 * 8 * 4 - 1];
        convert(&p, &mut small, false);
        assert!(small.iter().all(|b| *b == 7));
    }

    /// How long a full-HD and a 4K picture take: `cargo test --release speed -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn speed_of_the_conversion() {
        for (w, h) in [(1920usize, 1080usize), (2560, 1440), (3840, 2160)] {
            let (y, u, v, y_stride, c_stride) = pattern(w, h, 1, 1, 0);
            let p = Planes { y: &y, u: &u, v: &v, y_stride, c_stride, width: w, height: h, x_shift: 1, y_shift: 1 };
            let mut out = vec![0u8; w * h * 4];
            let time = |f: &mut dyn FnMut()| {
                let start = std::time::Instant::now();
                for _ in 0..20 {
                    f();
                }
                start.elapsed().as_secs_f64() * 1000.0 / 20.0
            };
            let before = time(&mut || {
                std::hint::black_box(plain(&p));
            });
            let one = time(&mut || convert_rows(&p, 0, &mut out, true));
            let all = time(&mut || convert(&p, &mut out, true));
            println!("{w}x{h}: vorher {before:.1} ms · jetzt ein Faden {one:.1} ms · jetzt {} Fäden {all:.1} ms", threads(4));
        }
    }

    #[cfg(has_vpx)]
    #[test]
    fn decoders_open() {
        assert!(Decoder::new(Codec::Vp9).is_some());
        assert!(Decoder::new(Codec::Vp8).is_some());
    }
}
