//! Pointer shapes from a real server: signs in, moves the mouse between a few places and
//! says which shape the server sends for each (and saves them as pictures).
//!
//!     cargo run --example zeigerprobe -- <host:port> <user> <password-file> <out-dir> x,y [x,y …]
//!
//! The password is read from a file (first line), never from the command line.

use std::time::{Duration, Instant};

use rdp_core::{Pointer, Session, Status, Target};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 5 {
        eprintln!("zeigerprobe <host:port> <user> <password-file> <out-dir> x,y [x,y …]");
        std::process::exit(2);
    }
    let password = std::fs::read_to_string(&args[2]).map(|s| s.lines().next().unwrap_or("").to_string()).unwrap_or_default();
    let (host, port) = match args[0].rsplit_once(':') {
        Some((h, p)) if p.parse::<u16>().is_ok() => (h.to_string(), p.parse().unwrap()),
        _ => (args[0].clone(), 0),
    };
    let places: Vec<(u16, u16)> = args[4..]
        .iter()
        .filter_map(|a| {
            let (x, y) = a.split_once(',')?;
            Some((x.parse().ok()?, y.parse().ok()?))
        })
        .collect();
    let session = Session::start(Target { host, port, user: args[1].clone(), password, width: 1280, height: 800, client_name: "rc-zeiger".into(), ..Default::default() });
    let started = Instant::now();
    while session.status() != Status::Connected || session.frame_info().0 == 0 {
        if let Status::Failed(f) = session.status() {
            println!("FEHLGESCHLAGEN: {}", f.text());
            std::process::exit(1);
        }
        if started.elapsed() > Duration::from_secs(30) {
            println!("kein Bild nach 30 s");
            std::process::exit(1);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_secs(3));
    // RC_PROBE_GROESSE=BxH: first another desktop size (as the iPad asks for), then the moves.
    if let Some((w, h)) = std::env::var("RC_PROBE_GROESSE").ok().and_then(|v| {
        let (w, h) = v.split_once('x')?;
        Some((w.parse::<u16>().ok()?, h.parse::<u16>().ok()?))
    }) {
        let t = Instant::now();
        while !session.resizable() && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        session.resize(w, h);
        let t = Instant::now();
        while session.frame_info().1 != w && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let (_, fw, fh) = session.frame_info();
        println!("Größe jetzt {fw}x{fh} (gewünscht {w}x{h})");
        std::thread::sleep(Duration::from_secs(2));
    }
    let mut n = 0;
    for (x, y) in places {
        // A few small steps, as a hand would move it.
        for d in 0..5u16 {
            session.mouse_move(x + d, y + d);
            std::thread::sleep(Duration::from_millis(60));
        }
        std::thread::sleep(Duration::from_millis(1500));
        let (g, p) = session.pointer();
        let what = match p {
            Pointer::Default => "Standard".to_string(),
            Pointer::Hidden => "versteckt".to_string(),
            Pointer::Shape { width, height, hot_x, hot_y, rgba } => {
                n += 1;
                let path = format!("{}/zeiger-{n}-{x}-{y}.png", args[3]);
                let _ = image::RgbaImage::from_raw(u32::from(width), u32::from(height), rgba.to_vec()).map(|i| i.save(&path));
                let seen = rgba.chunks(4).filter(|px| px[3] > 0).count();
                format!("Form {width}x{height}, Klickpunkt {hot_x},{hot_y}, {seen} sichtbare Punkte → {path}")
            }
        };
        println!("bei {x},{y}: Stand {g}: {what}");
    }
    session.close();
    std::thread::sleep(Duration::from_millis(300));
}
