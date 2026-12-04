//! Probe for the clipboard and the desktop size of rdp_core against a real server:
//! signs in, offers a text as this side's clipboard, reports every text copied on the
//! other side, then asks for another desktop size and saves the picture before and after.
//!
//!     cargo run --example kanalprobe -- <host[:port]> <user> <password-file> <out-prefix> [seconds]
//!
//! The password is read from a file (first line), never from the command line. What is
//! copied over there is printed (it is test text). Pictures: <out-prefix>-1.png (start)
//! and <out-prefix>-2.png (after the new size).

use std::time::{Duration, Instant};

use rdp_core::{Session, Status, Target};

/// What this side offers as its clipboard (with umlauts and two lines, on purpose).
const HERE: &str = "Hallo von Remotes Commander – äöü ß\nzweite Zeile";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 4 {
        eprintln!("kanalprobe <host[:port]> <user> <password-file> <out-prefix> [seconds]");
        std::process::exit(2);
    }
    let password = std::fs::read_to_string(&args[2]).map(|s| s.lines().next().unwrap_or("").to_string()).unwrap_or_default();
    let (host, port) = match args[0].rsplit_once(':') {
        Some((h, p)) if p.parse::<u16>().is_ok() => (h.to_string(), p.parse().unwrap()),
        _ => (args[0].to_string(), 0),
    };
    let out = args[3].clone();
    let total = Duration::from_secs(args.get(4).and_then(|s| s.parse().ok()).unwrap_or(45));
    let session = Session::start(Target {
        host,
        port,
        user: args[1].clone(),
        password,
        width: 1280,
        height: 800,
        client_name: "rc-kanalprobe".into(),
        ..Default::default()
    });
    let started = Instant::now();
    let t = || format!("[{:5.1}s]", started.elapsed().as_secs_f32());
    let mut last_status = String::new();
    let mut first: Option<Instant> = None;
    let mut size = (0u16, 0u16);
    let mut clip_seen = 0u64;
    let (mut offered, mut asked, mut saved_after) = (false, false, false);
    while started.elapsed() < total {
        let status = session.status();
        let text = format!("{status:?}");
        if text != last_status {
            println!("{} status: {text}", t());
            last_status = text;
        }
        match status {
            Status::Failed(_) | Status::Closed(_) => break,
            Status::Connecting(_) => {}
            Status::Connected => {
                let (number, w, h) = session.frame_info();
                if number > 0 && first.is_none() {
                    first = Some(Instant::now());
                    println!("{} ERSTES BILD {w}x{h}", t());
                }
                if number > 0 && (w, h) != size {
                    if size != (0, 0) {
                        println!("{} NEUE GROESSE {w}x{h} (vorher {}x{})", t(), size.0, size.1);
                    }
                    size = (w, h);
                }
                let (generation, text) = session.clipboard();
                if generation != clip_seen {
                    clip_seen = generation;
                    println!("{} DRUEBEN KOPIERT ({generation}): {text:?}", t());
                }
                if let Some(f) = first {
                    let since = f.elapsed();
                    if !offered && since > Duration::from_secs(6) {
                        save(&session, &format!("{out}-1.png"));
                        session.set_clipboard(HERE);
                        offered = true;
                        println!("{} HIER ANGEBOTEN: {HERE:?}", t());
                    }
                    if !asked && since > Duration::from_secs(20) {
                        println!("{} groessenaenderung moeglich: {}", t(), session.resizable());
                        session.resize(1024, 768);
                        asked = true;
                        println!("{} GROESSE ANGEFRAGT 1024x768", t());
                    }
                    if asked && !saved_after && size == (1024, 768) && since > Duration::from_secs(26) {
                        save(&session, &format!("{out}-2.png"));
                        saved_after = true;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let (number, w, h) = session.frame_info();
    println!("{} ENDE: bilder {number}, groesse {w}x{h}, groessenaenderung moeglich: {}", t(), session.resizable());
    session.close();
    std::thread::sleep(Duration::from_millis(500));
    println!("status am ende: {:?}", session.status());
}

fn save(session: &Session, path: &str) {
    let (number, w, h) = session.frame_info();
    let mut buf = vec![0u8; usize::from(w) * usize::from(h) * 4];
    if session.copy_frame(&mut buf) == 0 {
        println!("kein Bild zum Sichern");
        return;
    }
    match image::RgbaImage::from_raw(u32::from(w), u32::from(h), buf) {
        Some(img) => match img.save(path) {
            Ok(()) => println!("gesichert: {path} (Bild {number}, {w}x{h})"),
            Err(e) => println!("nicht gesichert: {e}"),
        },
        None => println!("Bildgröße passt nicht"),
    }
}
