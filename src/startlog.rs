//! What went wrong before there was a window to say it in.
//!
//! The Windows build has no console, so a start that fails left no trace at all (2.2.0
//! on a PC without OpenGL 2.0: the window flashed and was gone). Such failures are now
//! written to `start.log` in the data folder and, on Windows, shown in a message box.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

/// Previews write nothing into the person's data folder.
static QUIET: AtomicBool = AtomicBool::new(false);

/// Sets up the log: panics go there too (and on to the usual handler).
pub fn init(preview: bool) {
    QUIET.store(preview, Ordering::Relaxed);
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let text = format!("Abbruch: {info}");
        note(&text);
        // The window's thread ending takes the app with it: say so instead of vanishing.
        if !preview && std::thread::current().name() == Some("main") {
            show(&tf!("Remotes! Commander wurde unerwartet beendet.\n\n{text}", "Remotes! Commander quit unexpectedly.\n\n{text}"));
        }
        usual(info);
    }));
}

/// Where the log is, when there is a data folder.
pub fn path() -> Option<std::path::PathBuf> {
    crate::model::data_dir().map(|d| d.join("start.log"))
}

/// One line: time (UTC), version, text. The file starts afresh above 64 KiB.
pub fn note(text: &str) {
    eprintln!("{text}");
    if QUIET.load(Ordering::Relaxed) {
        return;
    }
    let Some(p) = path() else { return };
    let big = std::fs::metadata(&p).is_ok_and(|m| m.len() > 64 * 1024);
    let mut how = std::fs::OpenOptions::new();
    how.create(true);
    if big {
        how.write(true).truncate(true);
    } else {
        how.append(true);
    }
    if let Ok(mut f) = how.open(&p) {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{} {} {}", utc(secs), env!("CARGO_PKG_VERSION"), text.replace('\n', " | "));
    }
}

/// `2026-11-19 12:30:05Z` from seconds since 1970 (days to a date after Howard Hinnant).
pub fn utc(secs: u64) -> String {
    let (days, rest) = (secs / 86_400, secs % 86_400);
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z", rest / 3_600, rest % 3_600 / 60, rest % 60)
}

/// Says something in a box of its own and waits for "OK" (Windows; elsewhere the
/// terminal has it) – the steps of `--tresor-check`.
pub fn tell(text: &str) {
    println!("{text}");
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
        use windows::core::HSTRING;
        unsafe {
            MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(t!("Remotes! Commander – Tresorprüfung", "Remotes! Commander – vault check")), MB_OK | MB_ICONINFORMATION);
        }
    }
}

/// Says a failed start in a box of its own (Windows; elsewhere the terminal has it).
pub fn show(text: &str) {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        use windows::core::HSTRING;
        let mut all = text.to_owned();
        if let Some(p) = path().filter(|_| !QUIET.load(Ordering::Relaxed)) {
            all.push_str(&format!("\n\nFestgehalten in:\n{}", p.display()));
        }
        unsafe {
            MessageBoxW(None, &HSTRING::from(all), &HSTRING::from("Remotes! Commander"), MB_OK | MB_ICONERROR);
        }
    }
    #[cfg(not(windows))]
    let _ = text;
}

#[cfg(test)]
mod tests {
    use super::utc;

    #[test]
    fn dates_from_seconds() {
        assert_eq!(utc(0), "1970-01-01 00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29 00:00:00Z");
        assert_eq!(utc(1_795_091_405), "2026-11-19 12:30:05Z");
        assert_eq!(utc(1_798_761_599), "2026-12-31 23:59:59Z");
    }
}
