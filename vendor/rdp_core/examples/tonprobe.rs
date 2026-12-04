//! Live check of the sound channel: connects with `audio`, takes the sound out for a
//! while as a loudspeaker at 48 kHz stereo would, and says how loud it was and which
//! pitch (zero crossings) – a test tone of 440 Hz should come out as about 440.
//! `cargo run --example tonprobe -- <host> <port> <user> <password file>`

use std::time::{Duration, Instant};

use rdp_core::{Session, Status, Target};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let password = std::fs::read_to_string(&a[3]).expect("Kennwortdatei").trim().to_string();
    let session = Session::start(Target { host: a[0].clone(), port: a[1].parse().unwrap(), user: a[2].clone(), password, width: std::env::var("RC_W").ok().and_then(|v| v.parse().ok()).unwrap_or(1024), height: std::env::var("RC_H").ok().and_then(|v| v.parse().ok()).unwrap_or(768), client_name: "rc-ton".into(), audio: true, scale: std::env::var("RC_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(0), ..Default::default() });
    // RC_SCALE=200: as a Retina screen asks (the size then in its pixels).
    let _ = session.audio();
    let t = Instant::now();
    loop {
        match session.status() {
            Status::Connected => break,
            Status::Failed(f) => panic!("{}", f.text()),
            Status::Closed(w) => panic!("{w}"),
            _ if t.elapsed() > Duration::from_secs(30) => panic!("keine Verbindung"),
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    println!("verbunden nach {:?}, Bild {:?}", t.elapsed(), { std::thread::sleep(Duration::from_millis(800)); session.frame_info() });
    // RC_RESIZE=BxH: then ask for another size while the session runs (as a tablet does).
    if let Some((w, h)) = std::env::var("RC_RESIZE").ok().and_then(|v| v.split_once('x').map(|(a, b)| (a.parse().unwrap_or(0), b.parse().unwrap_or(0)))) {
        let t = Instant::now();
        while !session.resizable() && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        session.resize(w, h);
        std::thread::sleep(Duration::from_secs(3));
        println!("nach Größenwechsel: Bild {:?}, Stand {:?}", session.frame_info(), session.status());
    }
    let audio = session.audio();
    let (rate, ch) = (48_000u32, 2usize);
    let mut buf = vec![0f32; 2400 * ch];
    let (mut played, mut sum_sq, mut crossings, mut last) = (0usize, 0f64, 0usize, 0f32);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(12) {
        std::thread::sleep(Duration::from_millis(50));
        let n = audio.pull(&mut buf, rate, ch);
        played += n;
        for f in 0..buf.len() / ch {
            let v = buf[f * ch];
            sum_sq += (v as f64).powi(2);
            if (v >= 0.0) != (last >= 0.0) && v != 0.0 {
                crossings += 1;
            }
            if v != 0.0 {
                last = v;
            }
        }
    }
    let secs = played as f64 / rate as f64;
    let rms = if played > 0 { (sum_sq / played as f64).sqrt() } else { 0.0 };
    let hz = if secs > 0.0 { crossings as f64 / 2.0 / secs } else { 0.0 };
    println!("Ton: {secs:.1} s gehört, Pegel (RMS) {rms:.3}, Tonhöhe ≈ {hz:.0} Hz");
    session.close();
}
