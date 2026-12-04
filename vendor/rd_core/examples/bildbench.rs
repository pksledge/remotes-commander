//! How long the picture of a RustDesk session takes on this machine: decoding a VP9
//! or VP8 stream (libvpx) and turning it into pixels, with one thread and with what
//! the session uses.
//!
//!     cargo run --release --example bildbench -- <datei.ivf>
//!
//! A stream to try with: `ffmpeg -f lavfi -i testsrc2=size=1920x1080:rate=30 -t 10
//! -c:v libvpx-vp9 -deadline realtime -cpu-used 7 -b:v 4M -g 300 probe.ivf`

use rd_core::vpx::{Codec, Decoder};
use std::time::Instant;

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("bildbench <datei.ivf>");
        std::process::exit(2);
    };
    let data = std::fs::read(&path).expect("Datei lesen");
    assert!(data.len() > 32 && &data[..4] == b"DKIF", "keine IVF-Datei");
    let codec = match &data[8..12] {
        b"VP90" => Codec::Vp9,
        b"VP80" => Codec::Vp8,
        other => panic!("Codec {:?} kennt dieses Programm nicht", String::from_utf8_lossy(other)),
    };
    let (w, h) = (u16::from_le_bytes([data[12], data[13]]), u16::from_le_bytes([data[14], data[15]]));
    // The frames: 4 bytes length, 8 bytes time, then the frame.
    let mut frames = Vec::new();
    let mut at = u16::from_le_bytes([data[6], data[7]]) as usize;
    while at + 12 <= data.len() {
        let len = u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize;
        if at + 12 + len > data.len() {
            break;
        }
        frames.push(&data[at + 12..at + 12 + len]);
        at += 12 + len;
    }
    if !rd_core::vpx::available() {
        eprintln!("Dieses Programm wurde ohne libvpx gebaut.");
        std::process::exit(1);
    }
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    println!("{path}: {codec:?} {w}x{h}, {} Bilder, {} Byte je Bild im Mittel, {cores} Kerne", frames.len(), data.len() / frames.len().max(1));
    for threads in [1usize, 2, 4, 8].into_iter().filter(|t| *t <= cores) {
        let mut dec = Decoder::with_threads(codec, threads).expect("Decoder");
        let (mut worst, mut shown) = (0f64, 0usize);
        let start = Instant::now();
        for f in &frames {
            let t = Instant::now();
            if dec.decode(f).is_some() {
                shown += 1;
            }
            worst = worst.max(t.elapsed().as_secs_f64() * 1000.0);
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0 / frames.len().max(1) as f64;
        println!("  {threads} Faden/Fäden: {ms:.1} ms je Bild (längstes {worst:.1} ms), das reicht für {:.0} Bilder/s; {shown} Bilder gezeigt", 1000.0 / ms);
    }
}
