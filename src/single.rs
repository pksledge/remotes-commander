//! One running app per data folder.
//!
//! Two copies on the same folder each keep the hosts in memory and write all of them: the
//! one saving last undoes what the other changed, and the sync then carries that on. So the
//! first copy holds a lock on `app.lock` for as long as it runs. The system lets go of it
//! when the process ends, also after a crash – there is no stale lock to clear by hand.
//!
//! A second start leaves a request (`app.call`) and ends when the first copy has taken it
//! and come to the front. Without an answer the window says so and lets the person decide
//! (a Kasm session that is still open elsewhere, for example).

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Held until the process ends.
static HELD: Mutex<Option<File>> = Mutex::new(None);
/// Another start asked for this window.
static CALLED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Entry {
    /// This copy has the folder.
    Mine,
    /// The other copy came to the front: nothing left to do here.
    Handed,
    /// Another copy has the folder and does not answer.
    Busy,
}

fn lock_file(dir: &Path) -> PathBuf {
    dir.join("app.lock")
}

fn call_file(dir: &Path) -> PathBuf {
    dir.join("app.call")
}

/// Takes the lock. `None`: another copy has it. A file system without locks (some network
/// folders) does not keep the app from starting: `Some(None)`.
fn take(dir: &Path) -> Option<Option<File>> {
    let Ok(f) = OpenOptions::new().create(true).truncate(false).write(true).open(lock_file(dir)) else { return Some(None) };
    match f.try_lock() {
        Ok(()) => Some(Some(f)),
        Err(TryLockError::WouldBlock) => None,
        Err(TryLockError::Error(_)) => Some(None),
    }
}

fn enter_in(dir: &Path, patience: Duration) -> (Entry, Option<File>) {
    let call = call_file(dir);
    let mut asked = false;
    let since = Instant::now();
    loop {
        // Also the way after an update: the copy before is still closing.
        if let Some(f) = take(dir) {
            let _ = std::fs::remove_file(&call);
            return (Entry::Mine, f);
        }
        if !asked {
            asked = std::fs::write(&call, b"").is_ok();
        } else if !call.exists() {
            return (Entry::Handed, None);
        }
        if since.elapsed() >= patience {
            let _ = std::fs::remove_file(&call);
            return (Entry::Busy, None);
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}

/// Takes the data folder for this copy, or calls the one that has it.
pub fn enter(patience: Duration) -> Entry {
    let Some(dir) = crate::model::data_dir() else { return Entry::Mine };
    let (entry, file) = enter_in(&dir, patience);
    if file.is_some() {
        *HELD.lock().unwrap() = file;
    }
    entry
}

/// The folder has become free in the meantime (asked again and again, so without a call).
pub fn free_now() -> bool {
    let Some(file) = crate::model::data_dir().and_then(|d| take(&d)) else { return false };
    *HELD.lock().unwrap() = file;
    true
}

/// Looks for a call of another start, beside the window. The window itself answers
/// (`called`), so a copy that hangs or is closing does not pretend to be there.
pub fn listen(ctx: eframe::egui::Context) {
    let Some(call) = crate::model::data_dir().map(|d| call_file(&d)) else { return };
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(400));
            if HELD.lock().unwrap().is_some() && call.exists() {
                CALLED.store(true, Ordering::Relaxed);
                ctx.request_repaint();
            }
        }
    });
}

/// True once per call. The request is taken away: the other start ends.
pub fn called() -> bool {
    if !CALLED.swap(false, Ordering::Relaxed) {
        return false;
    }
    crate::model::data_dir().is_some_and(|d| std::fs::remove_file(call_file(&d)).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rc-single-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_second_copy_does_not_get_the_folder() {
        let d = folder("two");
        let (first, held) = enter_in(&d, Duration::ZERO);
        assert_eq!(first, Entry::Mine);
        assert!(held.is_some());
        assert_eq!(enter_in(&d, Duration::from_millis(150)).0, Entry::Busy);
        assert!(!call_file(&d).exists(), "the request is not left behind");
        // The first one ends (or crashes): the folder is free at once. (Here a program that
        // another test starts right now may hold the lock until it runs.)
        drop(held);
        assert_eq!(enter_in(&d, Duration::from_secs(2)).0, Entry::Mine);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_first_copy_answers_the_call() {
        let d = folder("call");
        let (_, _held) = enter_in(&d, Duration::ZERO);
        let call = call_file(&d);
        let answer = std::thread::spawn(move || {
            let since = Instant::now();
            while since.elapsed() < Duration::from_secs(5) {
                if std::fs::remove_file(&call).is_ok() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        });
        assert_eq!(enter_in(&d, Duration::from_secs(5)).0, Entry::Handed);
        assert!(answer.join().unwrap());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// After an update the new copy starts while the old one is still closing.
    #[test]
    fn a_copy_that_is_closing_is_waited_for() {
        let d = folder("closing");
        let (_, held) = enter_in(&d, Duration::ZERO);
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        assert_eq!(enter_in(&d, Duration::from_secs(5)).0, Entry::Mine);
        t.join().unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }
}
