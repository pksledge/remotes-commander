//! Probe for rdp_core against a real machine: signs in, waits for the picture, sends a
//! little input and saves what the screen shows.
//!
//!     cargo run --example probe -- <host> <user> <password-file> <out.png> [known-cert] [--menu]
//!
//! The password is read from a file (first line), never from the command line. With
//! `--menu` the Windows key is pressed before the second picture (`<out>-2.png`), to
//! see that keys arrive; Escape closes the menu again. Nothing is printed of the password.
//! With `--zeiger` the mouse goes to a few places instead, and every pointer shape the
//! server sends is saved next to the picture (`<out>-zeiger-N.png`).

use std::time::{Duration, Instant};

use rdp_core::{scan, Failure, Pointer, Session, Status, Target};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let menu = args.iter().any(|a| a == "--menu");
    // `--enter`: the Enter key instead; `--click=x,y`: a left click there instead.
    let enter = args.iter().any(|a| a == "--enter");
    let zeiger = args.iter().any(|a| a == "--zeiger");
    let click: Option<(u16, u16)> = args.iter().find_map(|a| a.strip_prefix("--click=")).and_then(|v| {
        let (x, y) = v.split_once(',')?;
        Some((x.parse().ok()?, y.parse().ok()?))
    });
    let args: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    if args.len() < 4 {
        eprintln!("probe <host> <user> <password-file> <out.png> [known-cert] [--menu]");
        std::process::exit(2);
    }
    let password = std::fs::read_to_string(args[2]).map(|s| s.lines().next().unwrap_or("").to_string()).unwrap_or_default();
    let (host, port) = match args[0].rsplit_once(':') {
        Some((h, p)) if p.parse::<u16>().is_ok() => (h.to_string(), p.parse().unwrap()),
        _ => (args[0].to_string(), 0),
    };
    let target = Target {
        host,
        port,
        user: args[1].to_string(),
        password,
        width: 1280,
        height: 800,
        known_cert: args.get(4).map(|s| s.to_string()),
        client_name: "rc-probe".into(),
        ..Default::default()
    };
    let out = args[3].to_string();
    let started = Instant::now();
    let session = Session::start(target);
    let mut last = String::new();
    let mut first_frame: Option<Duration> = None;
    let mut saved = 0;
    let mut pointer_seen = 0u64;
    let mut shapes = 0;
    loop {
        let (g, p) = session.pointer();
        if g != pointer_seen {
            pointer_seen = g;
            match p {
                Pointer::Default => println!("[{:5.1}s] zeiger: Standard", started.elapsed().as_secs_f32()),
                Pointer::Hidden => println!("[{:5.1}s] zeiger: versteckt", started.elapsed().as_secs_f32()),
                Pointer::Shape { width, height, hot_x, hot_y, rgba } => {
                    shapes += 1;
                    let seen = rgba.chunks(4).filter(|px| px[3] > 0).count();
                    let path = out.replace(".png", &format!("-zeiger-{shapes}.png"));
                    let saved_to = image::RgbaImage::from_raw(u32::from(width), u32::from(height), rgba.to_vec())
                        .and_then(|img| img.save(&path).ok())
                        .map(|_| path)
                        .unwrap_or_else(|| "nicht gesichert".into());
                    println!("[{:5.1}s] zeiger: Form {width}x{height}, Klickpunkt {hot_x},{hot_y}, {seen} sichtbare Punkte → {saved_to}", started.elapsed().as_secs_f32());
                }
            }
        }
        let status = session.status();
        let text = match &status {
            Status::Connecting(s) => format!("verbindet: {s}"),
            Status::Connected => "verbunden".to_string(),
            Status::Failed(f) => format!("FEHLGESCHLAGEN: {}", f.text()),
            Status::Closed(why) => format!("BEENDET: {why}"),
        };
        if text != last {
            println!("[{:5.1}s] {text}", started.elapsed().as_secs_f32());
            last = text;
        }
        match status {
            Status::Failed(f) => {
                if let Failure::CertificateChanged { known, shown } = f {
                    println!("gemerkt: {known}\ngezeigt: {shown}");
                }
                println!("zertifikat: {}", session.certificate().unwrap_or_default());
                std::process::exit(1);
            }
            Status::Closed(_) => break,
            Status::Connecting(_) => {}
            Status::Connected => {
                let (number, w, h) = session.frame_info();
                if number > 0 && first_frame.is_none() {
                    first_frame = Some(started.elapsed());
                    println!("[{:5.1}s] erstes Bild {w}x{h}", started.elapsed().as_secs_f32());
                }
                if let Some(t) = first_frame {
                    let since = started.elapsed() - t;
                    // Let the desktop settle, then take the first picture.
                    if saved == 0 && since > Duration::from_secs(8) {
                        save(&session, &out);
                        saved = 1;
                        if let Some((x, y)) = click {
                            session.mouse_move(x, y);
                            session.mouse_button(rdp_core::MouseButton::Left, true);
                            session.mouse_button(rdp_core::MouseButton::Left, false);
                        } else if zeiger {
                            // Into the xterm of the test server, then onto the bare desktop.
                            session.mouse_move(150, 200);
                        } else if enter {
                            session.tap(scan::ENTER, &[]);
                        } else if menu {
                            session.mouse_move(200, 200);
                            session.tap(scan::WINDOWS, &[]);
                        } else {
                            break;
                        }
                    }
                    if zeiger && saved == 1 && since > Duration::from_secs(10) {
                        session.mouse_move(900, 600);
                        saved = 2;
                    }
                    if saved >= 1 && since > Duration::from_secs(12) {
                        save(&session, &out.replace(".png", "-2.png"));
                        if menu {
                            session.tap(scan::ESCAPE, &[]);
                            std::thread::sleep(Duration::from_millis(600));
                        }
                        break;
                    }
                }
                if started.elapsed() > Duration::from_secs(60) {
                    println!("nach 60 s kein Bild");
                    break;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let (number, w, h) = session.frame_info();
    println!("bilder: {number}, groesse: {w}x{h}");
    println!("zertifikat: {}", session.certificate().unwrap_or_default());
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
    let dark = buf.chunks(4).filter(|p| p[0] < 8 && p[1] < 8 && p[2] < 8).count() * 100 / (buf.len() / 4).max(1);
    match image::RgbaImage::from_raw(u32::from(w), u32::from(h), buf) {
        Some(img) => match img.save(path) {
            Ok(()) => println!("gesichert: {path} (Bild {number}, {dark} % schwarz)"),
            Err(e) => println!("nicht gesichert: {e}"),
        },
        None => println!("Bildgröße passt nicht"),
    }
}
