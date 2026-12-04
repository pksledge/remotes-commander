//! Runs a program in a pseudo console and prints what comes out (a check for the terminal).
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};

fn main() {
    let prog = std::env::args().nth(1).unwrap_or_else(|| "cmd.exe".into());
    let pty = native_pty_system();
    let pair = pty.openpty(PtySize { rows: 24, cols: 80, pixel_width: 0, pixel_height: 0 }).unwrap();
    let mut cmd = CommandBuilder::new(&prog);
    for a in std::env::args().skip(2) {
        cmd.arg(a);
    }
    if let Some(h) = dirs::home_dir() {
        cmd.cwd(h);
    }
    if std::env::var_os("SETTERM").is_some() {
        cmd.env("TERM", "xterm-256color");
    }
    let mut child = pair.slave.spawn_command(cmd).unwrap();
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().unwrap();
    let mut writer = pair.master.take_writer().unwrap();
    let master = std::sync::Arc::new(std::sync::Mutex::new(pair.master));
    let m2 = master.clone();
    let t = std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            let s = String::from_utf8_lossy(&buf[..n]).to_string();
            println!("[{n}] {s:?}");
            if s.contains("\x1b[6n") {
                println!("(answering cursor query)");
                let _ = writer.write_all(b"\x1b[1;1R");
                let _ = writer.flush();
                if std::env::var_os("RESIZE_AFTER").is_some() {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    m2.lock().unwrap().resize(PtySize { rows: 42, cols: 123, pixel_width: 0, pixel_height: 0 }).unwrap();
                    println!("(resized after dsr)");
                }
            }
        }
    });
    if std::env::var_os("RESIZE").is_some() {
        std::thread::sleep(std::time::Duration::from_millis(std::env::var("RESIZE").unwrap().parse().unwrap()));
        master.lock().unwrap().resize(PtySize { rows: 60, cols: 200, pixel_width: 0, pixel_height: 0 }).unwrap();
        println!("(resized)");
    }
    std::thread::sleep(std::time::Duration::from_secs(4));
    println!("child exited: {:?}", child.try_wait());
    let _ = child.kill();
    drop(master);
    let _ = t;
}
