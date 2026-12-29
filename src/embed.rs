//! Another program's window shown inside a tab: Remote Desktop (mstsc) today,
//! later RustDesk, VNC and TeamViewer. The program is started as usual; as soon
//! as its main window appears it becomes a borderless child of our window and
//! follows the tab's area. A hidden tab hides it; closing the tab ends it.
//! Only on Windows: elsewhere the program opens in its own window.

use std::process::{Child, Command};

pub struct Embedded {
    child: Child,
    /// Window class of the program's main window (mstsc: TscShellContainerClass).
    class: &'static str,
    /// The adopted window, as a raw handle (0 = not found yet).
    hwnd: isize,
    /// Set once the window was handed back to the desktop (Vollbild).
    released: bool,
    pub exited: bool,
    /// For programs that hand the connection to an instance already running (RustDesk):
    /// the window is found by this text in its title, in any process, and the tab lives
    /// as long as that window does.
    title: Option<String>,
    started: std::time::Instant,
    /// Windows of the wanted class that already existed at the start (RustDesk's main
    /// window, other sessions): a window that's new since then is ours even when its
    /// title doesn't carry the ID.
    before: Vec<isize>,
    logged: bool,
    /// The window couldn't become our child; it is kept over the tab instead.
    overlay: bool,
}

/// How long a program that handed over to a running instance gets to show its window.
const HANDOVER_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

impl Embedded {
    pub fn launch(program: &str, args: &[String], class: &'static str) -> std::io::Result<Self> {
        Self::start(program, args, class, None)
    }

    /// Like `launch`, but the window is the one whose title contains `title`, whichever
    /// process shows it.
    pub fn launch_titled(program: &str, args: &[String], class: &'static str, title: &str) -> std::io::Result<Self> {
        Self::start(program, args, class, Some(title.to_string()))
    }

    fn start(program: &str, args: &[String], class: &'static str, title: Option<String>) -> std::io::Result<Self> {
        let before = if title.is_some() && !class.is_empty() { imp::windows_of(class) } else { Vec::new() };
        let child = Command::new(program).args(args).spawn()?;
        log_line(&tf!("Gestartet: {program} {:?}", "Started: {program} {:?}", masked(args)));
        Ok(Self {
            child,
            class,
            hwnd: 0,
            released: false,
            exited: false,
            title,
            started: std::time::Instant::now(),
            overlay: false,
            before,
            logged: false,
        })
    }

    /// Checks whether the program ended. Returns true the moment it does.
    pub fn poll(&mut self) -> bool {
        if self.exited {
            return false;
        }
        let gone = if self.title.is_some() {
            if self.hwnd != 0 {
                !imp::alive(self.hwnd)
            } else {
                let ended = matches!(self.child.try_wait(), Ok(Some(_)));
                ended && self.started.elapsed() > HANDOVER_WAIT
            }
        } else {
            matches!(self.child.try_wait(), Ok(Some(_)))
        };
        if gone {
            self.exited = true;
        }
        gone
    }

    /// Whether the window wasn't found in time and the program shows it on its own.
    pub fn not_found(&self) -> bool {
        self.hwnd == 0 && self.started.elapsed() > HANDOVER_WAIT
    }

    pub fn is_live(&self) -> bool {
        !self.exited
    }

    /// Whether the program's window is shown in the tab yet.
    pub fn attached(&self) -> bool {
        self.hwnd != 0 && !self.released
    }

    pub fn kill(&mut self) {
        if self.title.is_some() && self.hwnd != 0 && !self.exited {
            // The window belongs to a shared instance: close only this window.
            imp::close(self.hwnd);
        }
        let _ = self.child.kill();
        self.exited = true;
    }

    /// Places the window over `rect` (physical pixels in our client area), adopting it
    /// first if it has appeared. `None` hides it (the tab isn't shown).
    pub fn place(&mut self, rect: Option<[i32; 4]>) {
        self.poll();
        if self.released || self.exited {
            return;
        }
        imp::place(self, rect);
    }

    /// Hands the window back to the desktop, maximised: the "Vollbild" choice from the tab.
    pub fn release(&mut self) {
        if self.attached() {
            imp::release(self.hwnd);
        }
        self.released = true;
    }
}

impl Drop for Embedded {
    fn drop(&mut self) {
        if !self.released {
            self.kill();
        }
    }
}

/// The arguments for the log, with the value after a password switch hidden.
fn masked(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut hide = false;
    for a in args {
        out.push(if hide { "<verborgen>".to_string() } else { a.clone() });
        hide = a.to_ascii_lowercase().contains("password");
    }
    out
}

/// A line in %TEMP%\remotes-commander-embed.log.
pub fn log_line(line: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("remotes-commander-embed.log");
    // Starts afresh above 64 KiB, like start.log.
    let big = std::fs::metadata(&path).is_ok_and(|m| m.len() > 64 * 1024);
    let mut how = std::fs::OpenOptions::new();
    how.create(true).write(true).truncate(big).append(!big);
    if let Ok(mut f) = how.open(path) {
        let _ = writeln!(f, "{:?} {line}", std::time::SystemTime::now());
    }
}

#[cfg(windows)]
mod imp {
    use super::Embedded;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::BOOL;

    struct Search {
        pid: u32,
        class: Option<&'static str>,
        /// Text the title must contain (spaces ignored); then any process will do.
        title: Option<String>,
        /// Windows to pass over, and whether a new window of the class counts too.
        skip: Vec<isize>,
        new_counts: bool,
        found: isize,
        area: i64,
        /// Every visible window of the class seen, for the log.
        seen: Vec<(isize, String)>,
    }

    unsafe extern "system" fn visit(hwnd: HWND, lp: LPARAM) -> BOOL {
        let s = unsafe { &mut *(lp.0 as *mut Search) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        // mstsc creates its container window hidden and shows it once connected: take it
        // while still hidden, so it never shows up outside. Others must be visible.
        let hidden_ok = s.title.is_none() && s.class.is_some();
        if (s.title.is_none() && pid != s.pid) || (!hidden_ok && !unsafe { IsWindowVisible(hwnd) }.as_bool()) {
            return BOOL(1);
        }
        match s.class {
            Some(want) => {
                let mut buf = [0u16; 128];
                let n = unsafe { GetClassNameW(hwnd, &mut buf) }.max(0) as usize;
                // Several class names may be given, separated by "|".
                let have = String::from_utf16_lossy(&buf[..n]);
                let class_ok = want.is_empty() || want.split('|').any(|w| w == have);
                let title_ok = match &s.title {
                    None => true,
                    Some(t) => {
                        let mut tb = [0u16; 512];
                        let m = unsafe { GetWindowTextW(hwnd, &mut tb) }.max(0) as usize;
                        let raw = String::from_utf16_lossy(&tb[..m]);
                        let text: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
                        let me = hwnd.0 as isize;
                        if class_ok && !want.is_empty() && pid != std::process::id() {
                            s.seen.push((me, raw));
                        }
                        // A window that carries the ID in its title is the one, even if it was
                        // there before (RustDesk puts a new connection into a window it has
                        // open already). Without the ID only a new window counts.
                        pid != std::process::id()
                            && (text.contains(t.as_str()) || (s.new_counts && !want.is_empty() && !s.skip.contains(&me)))
                    }
                };
                if title_ok && class_ok {
                    s.found = hwnd.0 as isize;
                    return BOOL(0);
                }
            }
            None => {
                // Our own window: the biggest visible one of this process.
                let mut r = Default::default();
                if unsafe { GetWindowRect(hwnd, &mut r) }.is_ok() {
                    let a = (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
                    if a > s.area {
                        s.area = a;
                        s.found = hwnd.0 as isize;
                    }
                }
            }
        }
        BOOL(1)
    }

    fn find(pid: u32, class: Option<&'static str>, title: Option<String>) -> isize {
        search(pid, class, title, Vec::new(), false).found
    }

    fn search(pid: u32, class: Option<&'static str>, title: Option<String>, skip: Vec<isize>, new_counts: bool) -> Search {
        let mut s = Search { pid, class, title, skip, new_counts, found: 0, area: 0, seen: Vec::new() };
        let _ = unsafe { EnumWindows(Some(visit), LPARAM(&mut s as *mut Search as isize)) };
        s
    }

    /// The visible windows of a class right now (any process but ours).
    pub fn windows_of(class: &'static str) -> Vec<isize> {
        search(0, Some(class), Some(String::from("<<kein Titel>>")), Vec::new(), false).seen.into_iter().map(|(h, _)| h).collect()
    }

    fn own_window() -> isize {
        use std::sync::atomic::{AtomicIsize, Ordering};
        static OWN: AtomicIsize = AtomicIsize::new(0);
        let cur = OWN.load(Ordering::Relaxed);
        if cur != 0 && unsafe { IsWindow(Some(HWND(cur as _))) }.as_bool() {
            return cur;
        }
        let w = find(std::process::id(), None, None);
        OWN.store(w, Ordering::Relaxed);
        w
    }

    pub fn place(e: &mut Embedded, rect: Option<[i32; 4]>) {
        if e.hwnd != 0 && !unsafe { IsWindow(Some(HWND(e.hwnd as _))) }.as_bool() {
            e.hwnd = 0;
        }
        if e.hwnd == 0 {
            let Some(_) = rect else { return };
            // A title match first; failing that, after 2 s a window of the class that wasn't
            // there before the start (RustDesk's remote window when its title lacks the ID).
            let late = e.started.elapsed() > std::time::Duration::from_secs(2);
            let mut found = search(e.child.id(), Some(e.class), e.title.clone(), e.before.clone(), false);
            if found.found == 0 && e.title.is_some() && late {
                found = search(e.child.id(), Some(e.class), e.title.clone(), e.before.clone(), true);
            }
            if found.found == 0 && !e.logged && e.started.elapsed() > std::time::Duration::from_secs(8) {
                e.logged = true;
                log(&tf!("Kein Fenster gefunden (Klasse {}, Titel mit {:?}); sichtbar: {:?}", "No window found (class {}, title with {:?}); visible: {:?}", e.class, e.title, found.seen));
            }
            let w = found.found;
            let parent = own_window();
            if w == 0 || parent == 0 {
                return;
            }
            let hwnd = HWND(w as _);
            unsafe {
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let plain = (style & !((WS_CAPTION.0 | WS_THICKFRAME.0 | WS_POPUP.0 | WS_SYSMENU.0) as isize))
                    | WS_CHILD.0 as isize;
                SetWindowLongPtrW(hwnd, GWL_STYLE, plain);
                // Our own drawing must leave the child's area alone.
                let p = HWND(parent as _);
                let ps = GetWindowLongPtrW(p, GWL_STYLE);
                SetWindowLongPtrW(p, GWL_STYLE, ps | WS_CLIPCHILDREN.0 as isize);
                let done = SetParent(hwnd, Some(p));
                log(&tf!(
                    "Fenster {w:#x} ({}) übernommen: {}", "Window {w:#x} ({}) adopted: {}",
                    e.class,
                    match &done {
                        Ok(_) => "ok".to_string(),
                        Err(err) => tf!("SetParent fehlgeschlagen: {err}", "SetParent failed: {err}"),
                    }
                ));
                if done.is_err() {
                    // Another program's window we may not adopt (it runs with higher
                    // rights): keep it over the tab as a window owned by ours instead.
                    SetWindowLongPtrW(hwnd, GWL_STYLE, style);
                    SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, parent);
                    e.overlay = true;
                }
            }
            e.hwnd = w;
        }
        let hwnd = HWND(e.hwnd as _);
        unsafe {
            match rect {
                Some([x, y, w, h]) if e.overlay => {
                    let mut pt = windows::Win32::Foundation::POINT { x, y };
                    let _ = windows::Win32::Graphics::Gdi::ClientToScreen(HWND(own_window() as _), &mut pt);
                    let _ = SetWindowPos(hwnd, Some(HWND_TOP), pt.x, pt.y, w.max(1), h.max(1), SWP_SHOWWINDOW | SWP_NOACTIVATE);
                }
                Some([x, y, w, h]) => {
                    let _ = SetWindowPos(hwnd, Some(HWND_TOP), x, y, w.max(1), h.max(1), SWP_SHOWWINDOW | SWP_NOACTIVATE);
                }
                None => {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
        }
    }

    /// A line in %TEMP%\remotes-commander-embed.log, to see what happened when a window
    /// didn't land in its tab.
    pub fn log(line: &str) {
        use std::io::Write;
        let path = std::env::temp_dir().join("remotes-commander-embed.log");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{:?} {line}", std::time::SystemTime::now());
        }
    }

    pub fn alive(w: isize) -> bool {
        unsafe { IsWindow(Some(HWND(w as _))) }.as_bool()
    }

    pub fn close(w: isize) {
        let _ = unsafe { PostMessageW(Some(HWND(w as _)), WM_CLOSE, Default::default(), Default::default()) };
    }

    pub fn release(w: isize) {
        let hwnd = HWND(w as _);
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let framed = (style & !(WS_CHILD.0 as isize)) | WS_OVERLAPPEDWINDOW.0 as isize;
            SetWindowLongPtrW(hwnd, GWL_STYLE, framed);
            let _ = SetParent(hwnd, None);
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Embedded;
    pub fn place(_e: &mut Embedded, _rect: Option<[i32; 4]>) {}
    pub fn alive(_w: isize) -> bool {
        false
    }
    pub fn close(_w: isize) {}
    pub fn windows_of(_class: &'static str) -> Vec<isize> {
        Vec::new()
    }
    pub fn release(_w: isize) {}
}
