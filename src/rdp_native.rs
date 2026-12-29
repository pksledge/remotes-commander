//! Remote Desktop in a tab without Windows' RDP control – the Mac's way, and on Windows
//! with `RC_RDP=eigen` (to try it next to the control). The connection is the same core
//! as on the iPad: vendor/rdp_core (IronRDP). Here: the picture as a texture, mouse and
//! keyboard into it, the clipboard (text) in both directions, the remote desktop
//! taking the tab's size when the tab changes, and the other side's pointer shapes
//! (text cursor, hand, arrows for resizing …) in place of the Mac's arrow.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, TextureHandle, TextureOptions, Vec2};
use rdp_core::{scan, Failure, MouseButton, Pointer, Session, Status, Target};

/// How long a new tab size must hold before the remote desktop follows.
const RESIZE_SETTLE: Duration = Duration::from_millis(600);
/// How long after "send the clipboard" Ctrl+V goes: the other side first takes the text.
const PASTE_DELAY: Duration = Duration::from_millis(180);

/// Whether Remote Desktop runs on this core here (instead of Windows' control).
pub fn wanted() -> bool {
    cfg!(not(windows)) || std::env::var("RC_RDP").is_ok_and(|v| v.eq_ignore_ascii_case("eigen"))
}

/// The certificates of Remote Desktop machines as this computer first saw them:
/// "host:port" → SHA-256. Kept on this computer only, not synced (like the iPad's).
mod certs {
    use std::collections::BTreeMap;

    fn path() -> Option<std::path::PathBuf> {
        crate::model::data_dir().map(|d| d.join("rdp-zertifikate.json"))
    }

    fn all() -> BTreeMap<String, String> {
        path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn id(host: &str, port: u16) -> String {
        format!("{}:{port}", host.trim().to_lowercase())
    }

    pub fn known(host: &str, port: u16) -> Option<String> {
        all().get(&id(host, port)).cloned()
    }

    pub fn remember(fingerprint: &str, host: &str, port: u16) {
        if fingerprint.is_empty() {
            return;
        }
        let Some(p) = path() else { return };
        let mut m = all();
        m.insert(id(host, port), fingerprint.to_lowercase());
        if let Ok(t) = serde_json::to_string_pretty(&m) {
            let _ = std::fs::write(p, t);
        }
    }
}

/// One Remote Desktop connection drawn in a tab.
pub struct Native {
    host: String,
    port: u16,
    client_name: String,
    /// What was signed in with (kept for "connect again" within the tab).
    user: String,
    password: String,
    session: Option<Arc<Session>>,
    texture: Option<TextureHandle>,
    frame_no: u64,
    size: (u16, u16),
    buf: Vec<u8>,
    /// The tab's size in points, and since when it is that size (for the remote desktop's).
    area: (u16, u16),
    /// Screen pixels per point (2 on Retina): the desktop is asked for in pixels.
    ppp: f32,
    area_since: Option<Instant>,
    /// What the tab last asked the machine for, so a size is asked for once.
    asked_size: Option<(u16, u16)>,
    last_pos: Option<(u16, u16)>,
    held: [bool; 3],
    wheel: f32,
    paste_at: Option<Instant>,
    /// The clipboard is shared with this machine.
    pub clipboard: bool,
    /// The certificate this computer remembers and the one the machine showed.
    pub known_cert: String,
    pub shown_cert: String,
    /// The first certificate of this machine was just remembered.
    pub remembered: bool,
    /// Text copied over there arrived here (shown briefly in the bar).
    pub clip_note: Option<(String, Instant)>,
    /// The other side's pointer: which change was taken over, and how it looks here.
    pointer_no: u64,
    pointer: Look,
    /// `RC_TEST_ZEIGER=x,y` (desktop pixels): the mouse stands there, for a preview
    /// picture of the pointer – a preview has no mouse of its own.
    test_pointer: Option<(u16, u16)>,
    /// When the test pointer went to the corner first (a mouse only changes its shape on
    /// the way into a window, not when it is put where it already was).
    test_corner_at: Option<Instant>,
    /// The other side's sound on this computer's loudspeaker (None: no loudspeaker).
    player: Option<sound::Player>,
}

/// The other side's pointer as the tab draws it.
enum Look {
    /// The Mac's own arrow (nothing heard yet, or the server's "usual arrow").
    System,
    /// None at all over the picture.
    Hidden,
    /// The server's shape: picture, its size and the point that clicks (in its pixels).
    Shape { tex: TextureHandle, size: (u16, u16), hot: (u16, u16) },
}

impl Native {
    pub fn new(host: &str, port: u16) -> Native {
        Native {
            host: host.trim().to_string(),
            port: if port == 0 { 3389 } else { port },
            client_name: hostname::get().ok().map(|h| h.to_string_lossy().into_owned()).unwrap_or_else(|| "Remotes-Commander".into()),
            user: String::new(),
            password: String::new(),
            session: None,
            texture: None,
            frame_no: 0,
            size: (0, 0),
            buf: Vec::new(),
            area: (0, 0),
            ppp: 1.0,
            area_since: None,
            asked_size: None,
            last_pos: None,
            held: [false; 3],
            wheel: 0.0,
            paste_at: None,
            clipboard: true,
            known_cert: String::new(),
            shown_cert: String::new(),
            remembered: false,
            clip_note: None,
            pointer_no: 0,
            pointer: Look::System,
            test_pointer: std::env::var("RC_TEST_ZEIGER").ok().and_then(|v| {
                let (x, y) = v.split_once(',')?;
                Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
            }),
            test_corner_at: None,
            player: None,
        }
    }

    /// With `RC_TEST_ZEIGER`: the test pointer has reached its place and the other side
    /// had a moment to answer with its shape (for the preview picture). Otherwise true.
    pub fn test_pointer_settled(&self) -> bool {
        match self.test_pointer {
            None => true,
            Some(p) => self.last_pos == Some(p) && self.test_corner_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(2000)),
        }
    }

    /// Connects (again) with this sign-in. The desktop takes the tab's size, if known.
    pub fn start(&mut self, ctx: &egui::Context, user: &str, password: &str) {
        self.stop();
        self.user = user.trim().to_string();
        self.password = password.to_string();
        let (domain, name) = split_user(&self.user);
        self.known_cert = certs::known(&self.host, self.port).unwrap_or_default();
        self.shown_cert.clear();
        self.remembered = false;
        let (w, h) = if self.area.0 >= 200 { self.pixels(self.area) } else { (1280, 800) };
        let s = Arc::new(Session::start(Target {
            host: self.host.clone(),
            port: self.port,
            user: name,
            password: self.password.clone(),
            domain,
            width: w,
            height: h,
            known_cert: Some(self.known_cert.clone()).filter(|k| !k.is_empty()),
            client_name: self.client_name.clone(),
            scale: self.scale(),
            // The sound comes here – unless switched off (RC_RDP_TON=0).
            audio: sound::wanted(),
        }));
        self.player = sound::wanted().then(|| sound::Player::start(s.audio())).flatten();
        self.asked_size = Some((w, h));
        // A thread waits for each new picture and wakes the window, so nothing is drawn
        // while the remote screen stands still.
        let (waker, ctx) = (s.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut last = 0;
            loop {
                let n = waker.wait_frame(last, Duration::from_millis(500));
                if n != last {
                    last = n;
                    ctx.request_repaint();
                }
                match waker.status() {
                    Status::Failed(_) | Status::Closed(_) => {
                        ctx.request_repaint();
                        break;
                    }
                    _ => {}
                }
            }
        });
        self.session = Some(s);
    }

    pub fn stop(&mut self) {
        self.player = None;
        if let Some(s) = self.session.take() {
            s.close();
        }
        self.texture = None;
        self.frame_no = 0;
        self.size = (0, 0);
        self.held = [false; 3];
        self.paste_at = None;
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    /// Whether the tab has drawn once and knows its size (the desktop is asked for that size).
    pub fn has_area(&self) -> bool {
        self.area.0 >= 200 && self.area.1 >= 200
    }

    pub fn status(&self) -> Status {
        self.session.as_ref().map(|s| s.status()).unwrap_or(Status::Closed(t!("Getrennt", "Disconnected").into()))
    }

    /// Whether a connection was started (it may have ended since).
    pub fn started(&self) -> bool {
        self.session.is_some()
    }

    pub fn has_picture(&self) -> bool {
        self.frame_no > 0
    }

    /// The person took the machine's new certificate: remembered, connected again.
    pub fn accept_certificate(&mut self, ctx: &egui::Context) {
        certs::remember(&self.shown_cert, &self.host, self.port);
        let (u, p) = (self.user.clone(), self.password.clone());
        self.start(ctx, &u, &p);
    }

    /// The things that happen without the person: certificate, clipboard, picture, size.
    pub fn tick(&mut self, ctx: &egui::Context) {
        let Some(s) = self.session.clone() else { return };
        let status = s.status();
        if self.shown_cert.is_empty() || matches!(status, Status::Failed(Failure::CertificateChanged { .. })) {
            if let Some(c) = s.certificate() {
                self.shown_cert = c;
            }
        }
        if status != Status::Connected {
            return;
        }
        if self.known_cert.is_empty() && !self.shown_cert.is_empty() {
            // Signed in for the first time: this is the machine's certificate from now on.
            certs::remember(&self.shown_cert, &self.host, self.port);
            self.known_cert = self.shown_cert.clone();
            self.remembered = true;
        }
        if let Some(text) = s.take_clipboard().filter(|_| self.clipboard) {
            ctx.copy_text(text);
            self.clip_note = Some((t!("Text von drüben ist in der Zwischenablage", "Text from the remote side is on the clipboard").into(), Instant::now()));
        }
        if self.paste_at.is_some_and(|t| t.elapsed() >= PASTE_DELAY) {
            self.paste_at = None;
            if let Some(v) = scan::letter('v') {
                s.tap(v, &[scan::CONTROL]);
            }
        }
        if self.clip_note.as_ref().is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(4)) {
            self.clip_note = None;
        }
        let (pn, p) = s.pointer();
        if pn != self.pointer_no {
            if self.test_pointer.is_some() {
                eprintln!("zeiger-test: Stand {pn}: {}", match &p { Pointer::Default => t!("Standard", "Default").into(), Pointer::Hidden => "versteckt".into(), Pointer::Shape { hot_x, hot_y, .. } => format!("Form, Klickpunkt {hot_x},{hot_y}") });
            }
            self.pointer_no = pn;
            self.pointer = match p {
                Pointer::Default => Look::System,
                Pointer::Hidden => Look::Hidden,
                Pointer::Shape { width, height, hot_x, hot_y, rgba } => {
                    let img = egui::ColorImage::from_rgba_unmultiplied([usize::from(width), usize::from(height)], &rgba);
                    Look::Shape { tex: ctx.load_texture("rdp-zeiger", img, TextureOptions::NEAREST), size: (width, height), hot: (hot_x, hot_y) }
                }
            };
            ctx.request_repaint();
        }
        let (n, w, h) = s.frame_info();
        if n != self.frame_no && w > 0 && h > 0 {
            let len = usize::from(w) * usize::from(h) * 4;
            if self.buf.len() != len {
                self.buf = vec![0; len];
            }
            let got = s.copy_frame(&mut self.buf);
            if got != 0 {
                self.frame_no = got;
                if self.size != (w, h) {
                    // A desktop laid out anew forgets where the mouse was: tell it again.
                    self.last_pos = None;
                }
                self.size = (w, h);
                let img = egui::ColorImage::from_rgba_unmultiplied([usize::from(w), usize::from(h)], &self.buf);
                match &mut self.texture {
                    Some(t) => t.set(img, TextureOptions::LINEAR),
                    None => self.texture = Some(ctx.load_texture("rdp-remote", img, TextureOptions::LINEAR)),
                }
            }
        }
        // The tab got another size: the remote desktop follows once it holds.
        if let Some(since) = self.area_since {
            if since.elapsed() >= RESIZE_SETTLE && s.resizable() {
                self.area_since = None;
                let want = self.pixels(self.area);
                let close = |a: (u16, u16), b: (u16, u16)| a.0.abs_diff(b.0) <= 4 && a.1.abs_diff(b.1) <= 4;
                if self.area.0 >= 200 && !close(want, self.size) && self.asked_size != Some(want) {
                    self.asked_size = Some(want);
                    s.resize(want.0, want.1);
                }
            } else if since.elapsed() >= RESIZE_SETTLE {
                // Not (yet) taken: asked again on the next frame, as long as the tab stays.
                ctx.request_repaint_after(Duration::from_millis(300));
            } else {
                ctx.request_repaint_after(RESIZE_SETTLE);
            }
        }
    }

    /// Asks in real pixels on a sharper screen – unless `RC_RDP_SCHARF=0` (then in points,
    /// as before: softer, but on xrdp, which ignores the scale, text keeps its size).
    fn sharp(&self) -> bool {
        self.ppp > 1.01 && !std::env::var("RC_RDP_SCHARF").is_ok_and(|v| v == "0")
    }

    /// The desktop size for a size in points.
    fn pixels(&self, area: (u16, u16)) -> (u16, u16) {
        if !self.sharp() {
            return area;
        }
        let f = |v: u16| (f32::from(v) * self.ppp).round().min(8192.0) as u16;
        (f(area.0) & !1, f(area.1))
    }

    /// Percent the machine draws larger (200 on Retina); 0 = as usual.
    fn scale(&self) -> u32 {
        if self.sharp() { (self.ppp * 100.0).round() as u32 } else { 0 }
    }

    pub fn ctrl_alt_del(&self) {
        if let Some(s) = &self.session {
            s.tap(scan::DELETE, &[scan::CONTROL, scan::ALT]);
        }
    }

    /// Draws the picture into the rest of the tab and takes mouse and keyboard there.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let room = ui.max_rect();
        // The tab's size in points; the machine is asked for it in this screen's pixels
        // (Retina: twice as many) with the matching scale, so text there is as large as
        // usual but sharp (`pixels`, `scale`).
        let area = ((room.width().round() as u16) & !1, room.height().round() as u16);
        let ppp = ui.ctx().pixels_per_point();
        if (ppp - self.ppp).abs() > 0.01 {
            // Moved to a screen of another kind: the desktop follows.
            self.ppp = ppp;
            if self.session.is_some() {
                self.area_since = Some(Instant::now());
            }
        }
        if area != self.area {
            let first = self.area == (0, 0);
            self.area = area;
            // The first size is the one the session starts with; later ones are asked for.
            self.area_since = if first && self.session.is_none() { None } else { Some(Instant::now()) };
            ui.ctx().request_repaint();
        }
        let resp = ui.allocate_rect(room, Sense::click_and_drag());
        let painter = ui.painter_at(room);
        painter.rect_filled(room, 0.0, crate::theme::TERM_BG());
        let Some(tex) = &self.texture else {
            let text = match self.status() {
                Status::Connected => t!("Angemeldet, warte auf das Bild …", "Signed in, waiting for the picture …").to_string(),
                Status::Connecting(step) => step,
                _ => t!("Verbindet …", "Connecting …").to_string(),
            };
            painter.text(room.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(15.0), crate::theme::TERM_DIM());
            return;
        };
        let pic = fit(room, self.size);
        painter.image(tex.id(), pic, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        if resp.clicked() || resp.drag_started() || resp.secondary_clicked() {
            resp.request_focus();
        }
        if let Some(s) = self.session.clone() {
            self.input(ui, &resp, pic, &s);
        }
        let test_at = self.test_pointer.filter(|_| self.size.0 > 0).map(|(x, y)| {
            if let Some(s) = &self.session {
                let corner = *self.test_corner_at.get_or_insert_with(|| {
                    s.mouse_move(1, 1);
                    Instant::now()
                });
                if corner.elapsed() >= Duration::from_millis(500) && self.last_pos != Some((x, y)) {
                    s.mouse_move(x, y);
                    self.last_pos = Some((x, y));
                }
            }
            Pos2::new(pic.min.x + f32::from(x) * pic.width() / f32::from(self.size.0), pic.min.y + f32::from(y) * pic.height() / f32::from(self.size.1))
        });
        // Over the picture the pointer looks as over there.
        if let Some(at) = ui.input(|i| i.pointer.hover_pos()).or(test_at).filter(|p| pic.contains(*p)) {
            match &self.pointer {
                Look::System => {}
                Look::Hidden => ui.ctx().set_cursor_icon(egui::CursorIcon::None),
                Look::Shape { tex, size, hot } => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::None);
                    let r = pointer_rect(at, pic, self.size, *size, *hot);
                    ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("rdp-zeiger"))).image(
                        tex.id(),
                        r,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
            }
        }
    }

    fn input(&mut self, ui: &egui::Ui, resp: &egui::Response, pic: Rect, s: &Session) {
        let (w, h) = (f32::from(self.size.0), f32::from(self.size.1));
        let to_remote = |p: Pos2| -> (u16, u16) {
            let x = ((p.x - pic.min.x) / pic.width() * w).clamp(0.0, w - 1.0);
            let y = ((p.y - pic.min.y) / pic.height() * h).clamp(0.0, h - 1.0);
            (x as u16, y as u16)
        };
        let focused = resp.has_focus();
        let mut send_clip: Option<String> = None;
        ui.input(|i| {
            if let Some(p) = i.pointer.hover_pos().filter(|p| pic.contains(*p)) {
                let pos = to_remote(p);
                if self.last_pos != Some(pos) {
                    s.mouse_move(pos.0, pos.1);
                    self.last_pos = Some(pos);
                }
                for ev in &i.events {
                    if let egui::Event::PointerButton { button, pressed, .. } = ev {
                        let (b, k) = match button {
                            egui::PointerButton::Primary => (MouseButton::Left, 0),
                            egui::PointerButton::Secondary => (MouseButton::Right, 1),
                            egui::PointerButton::Middle => (MouseButton::Middle, 2),
                            _ => continue,
                        };
                        self.held[k] = *pressed;
                        s.mouse_button(b, *pressed);
                    }
                }
                self.wheel += i.smooth_scroll_delta.y;
                let steps = (self.wheel / 40.0).trunc();
                if steps != 0.0 {
                    s.wheel(true, steps as i16);
                    self.wheel -= steps * 40.0;
                }
            } else {
                // Let go outside the picture: the machine must not think a button is still held.
                for (k, b) in [(0, MouseButton::Left), (1, MouseButton::Right), (2, MouseButton::Middle)] {
                    if self.held[k] && !i.pointer.any_down() {
                        self.held[k] = false;
                        s.mouse_button(b, false);
                    }
                }
            }
            if !focused {
                return;
            }
            for ev in &i.events {
                match ev {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => {
                        let mods = modifiers_of(*modifiers);
                        if let Some(code) = control_scan(*key) {
                            s.tap(code, &mods);
                        } else if modifiers.ctrl || modifiers.alt || modifiers.command {
                            // Shortcuts (Ctrl+A, Cmd+S …) by the key's US position.
                            let name = key.name();
                            if let Some(code) = name.chars().next().filter(|_| name.chars().count() == 1).and_then(scan::letter) {
                                s.tap(code, &mods);
                            }
                        }
                    }
                    egui::Event::Text(t) if !(i.modifiers.ctrl || i.modifiers.command) => s.text(t),
                    egui::Event::Copy => tap_letter(s, 'c'),
                    egui::Event::Cut => tap_letter(s, 'x'),
                    egui::Event::Paste(text) => send_clip = Some(text.clone()),
                    _ => {}
                }
            }
        });
        // Paste: the text here goes over first, then Ctrl+V a moment later.
        if let Some(text) = send_clip {
            if self.clipboard {
                s.set_clipboard(&text);
            }
            self.paste_at = Some(Instant::now());
            ui.ctx().request_repaint_after(PASTE_DELAY);
        }
        if focused {
            // Tab, arrows and Escape stay with the remote desktop.
            ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
        }
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        self.stop();
    }
}

fn tap_letter(s: &Session, c: char) {
    if let Some(code) = scan::letter(c) {
        s.tap(code, &[scan::CONTROL]);
    }
}

/// "DOMÄNE\benutzer" → (domain, user); anything else is the user alone.
pub fn split_user(typed: &str) -> (Option<String>, String) {
    let t = typed.trim();
    match t.split_once('\\') {
        Some((d, u)) if !d.trim().is_empty() => (Some(d.trim().to_string()), u.trim().to_string()),
        Some((_, u)) => (None, u.trim().to_string()),
        None => (None, t.to_string()),
    }
}

/// The picture in the room: as large as fits, the sides kept in proportion, centred.
pub fn fit(room: Rect, size: (u16, u16)) -> Rect {
    if size.0 == 0 || size.1 == 0 {
        return room;
    }
    let (w, h) = (f32::from(size.0), f32::from(size.1));
    let scale = (room.width() / w).min(room.height() / h);
    Rect::from_center_size(room.center(), Vec2::new(w * scale, h * scale))
}

/// Where the other side's pointer shape goes: its click point on the mouse, drawn at
/// the picture's scale (one pixel over there = as many points as the picture has here).
pub fn pointer_rect(at: Pos2, pic: Rect, desktop: (u16, u16), shape: (u16, u16), hot: (u16, u16)) -> Rect {
    let scale = if desktop.0 == 0 { 1.0 } else { pic.width() / f32::from(desktop.0) };
    let min = Pos2::new(at.x - f32::from(hot.0) * scale, at.y - f32::from(hot.1) * scale);
    Rect::from_min_size(min, Vec2::new(f32::from(shape.0) * scale, f32::from(shape.1) * scale))
}

/// The modifier keys held, as scan codes. Cmd on the Mac is Ctrl over there, as in
/// Microsoft's Windows App.
fn modifiers_of(m: egui::Modifiers) -> Vec<u16> {
    let mut v = Vec::new();
    if m.shift {
        v.push(scan::SHIFT);
    }
    if m.ctrl || m.command {
        v.push(scan::CONTROL);
    }
    if m.alt {
        v.push(scan::ALT);
    }
    v
}

/// Keys that are not text, as scan codes.
fn control_scan(key: egui::Key) -> Option<u16> {
    use egui::Key as K;
    Some(match key {
        K::Enter => scan::ENTER,
        K::Backspace => scan::BACKSPACE,
        K::Tab => scan::TAB,
        K::Escape => scan::ESCAPE,
        K::Delete => scan::DELETE,
        K::Insert => scan::INSERT,
        K::Home => scan::HOME,
        K::End => scan::END,
        K::PageUp => scan::PAGE_UP,
        K::PageDown => scan::PAGE_DOWN,
        K::ArrowLeft => scan::LEFT,
        K::ArrowRight => scan::RIGHT,
        K::ArrowUp => scan::UP,
        K::ArrowDown => scan::DOWN,
        K::F1 => scan::F1,
        K::F2 => scan::F1 + 1,
        K::F3 => scan::F1 + 2,
        K::F4 => scan::F1 + 3,
        K::F5 => scan::F1 + 4,
        K::F6 => scan::F1 + 5,
        K::F7 => scan::F1 + 6,
        K::F8 => scan::F1 + 7,
        K::F9 => scan::F1 + 8,
        K::F10 => scan::F1 + 9,
        K::F11 => scan::F11,
        K::F12 => scan::F12,
        _ => return None,
    })
}

/// The certificate's fingerprint in groups of four, for reading it out.
pub fn groups(fp: &str) -> String {
    fp.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ")
}

/// The panel shown when the machine's certificate changed; true when the person takes it.
pub fn certificate_changed_ui(ui: &mut egui::Ui, host: &str, known: &str, shown: &str) -> bool {
    let mut take = false;
    ui.vertical_centered(|ui| {
        ui.add_space(40.0);
        ui.set_max_width(560.0);
        ui.label(RichText::new(t!("Das Zertifikat dieses Rechners hat sich geändert", "This computer's certificate has changed")).font(crate::theme::heavy(18.0)).color(crate::theme::WARN()));
        ui.add_space(6.0);
        ui.label(
            RichText::new(tf!(
                "{host} zeigt ein anderes Zertifikat als das, das sich dieser Computer gemerkt hat. Das kommt nach einer \
                 Neuinstallation oder Erneuerung des Zertifikats vor – oder wenn sich etwas dazwischengeschoben hat. \
                 Es wurde nichts angemeldet.", "{host} presents a different certificate than the one this computer remembered. This happens after a reinstall or renewal of the certificate – or when something has come in between. Nothing was signed in."
            ))
            .color(crate::theme::TERM_FG()),
        );
        ui.add_space(10.0);
        ui.label(RichText::new(t!("Gemerkt", "Remembered")).small().color(crate::theme::TERM_DIM()));
        ui.label(RichText::new(groups(known)).monospace().color(crate::theme::TERM_FG()));
        ui.label(RichText::new(t!("Jetzt gezeigt", "Shown now")).small().color(crate::theme::TERM_DIM()));
        ui.label(RichText::new(groups(shown)).monospace().color(crate::theme::TERM_FG()));
        ui.add_space(12.0);
        take = ui.add_enabled(!shown.is_empty(), egui::Button::new(t!("Neues Zertifikat annehmen und verbinden", "Accept new certificate and connect"))).clicked();
    });
    take
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_and_domain() {
        assert_eq!(split_user("FIRMA\\user"), (Some("FIRMA".into()), "user".into()));
        assert_eq!(split_user(" user "), (None, "user".into()));
        assert_eq!(split_user("user@firma.de"), (None, "user@firma.de".into()));
        assert_eq!(split_user("\\user"), (None, "user".into()));
    }

    #[test]
    fn the_picture_keeps_its_proportions() {
        let room = Rect::from_min_size(Pos2::new(0.0, 34.0), Vec2::new(1000.0, 500.0));
        // A 4:3 picture in a wide room: full height, centred.
        let r = fit(room, (1024, 768));
        assert!((r.height() - 500.0).abs() < 0.01);
        assert!((r.width() - 500.0 * 1024.0 / 768.0).abs() < 0.01);
        assert!((r.center().x - 500.0).abs() < 0.01);
        // The same size as the room: exactly the room.
        assert_eq!(fit(room, (1000, 500)), room);
        assert_eq!(fit(room, (0, 0)), room);
    }

    #[test]
    fn the_pointer_shape_sits_with_its_click_point_on_the_mouse() {
        // The desktop as large as the picture: one pixel = one point.
        let pic = Rect::from_min_size(Pos2::new(76.0, 78.0), Vec2::new(1204.0, 722.0));
        let r = pointer_rect(Pos2::new(300.0, 200.0), pic, (1204, 722), (32, 32), (4, 8));
        assert_eq!(r.min, Pos2::new(296.0, 192.0));
        assert_eq!(r.size(), Vec2::new(32.0, 32.0));
        // A desktop twice as large, shown at half size: the shape shrinks with it.
        let r = pointer_rect(Pos2::new(300.0, 200.0), pic, (2408, 1444), (32, 32), (4, 8));
        assert_eq!(r.min, Pos2::new(298.0, 196.0));
        assert_eq!(r.size(), Vec2::new(16.0, 16.0));
    }

    #[test]
    fn keys_and_modifiers_as_scan_codes() {
        assert_eq!(control_scan(egui::Key::Enter), Some(0x1C));
        assert_eq!(control_scan(egui::Key::F10), Some(0x44));
        assert_eq!(control_scan(egui::Key::ArrowUp), Some(0xE048));
        assert_eq!(control_scan(egui::Key::A), None);
        let cmd = egui::Modifiers { command: true, mac_cmd: true, ..Default::default() };
        assert_eq!(modifiers_of(cmd), vec![scan::CONTROL]);
        let all = egui::Modifiers { shift: true, ctrl: true, alt: true, ..Default::default() };
        assert_eq!(modifiers_of(all), vec![scan::SHIFT, scan::CONTROL, scan::ALT]);
        assert_eq!(groups("aabbccdd11"), "aabb ccdd 11");
    }
}

/// The loudspeaker for a session's sound (cpal: Core Audio, WASAPI, ALSA).
mod sound {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    /// Sound from the other side, unless `RC_RDP_TON=0`.
    pub fn wanted() -> bool {
        !std::env::var("RC_RDP_TON").is_ok_and(|v| v == "0")
    }

    /// Plays as long as it lives.
    pub struct Player {
        _stream: cpal::Stream,
    }

    impl Player {
        /// None when there is no loudspeaker or it can't be opened (then the sound is
        /// simply not heard; the session goes on).
        pub fn start(audio: rdp_core::Audio) -> Option<Player> {
            let device = cpal::default_host().default_output_device()?;
            let supported = device.default_output_config().ok()?;
            let config: cpal::StreamConfig = supported.into();
            let (rate, channels) = (config.sample_rate, config.channels as usize);
            let stream = device
                .build_output_stream(
                    config,
                    move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                        audio.pull(out, rate, channels);
                    },
                    |e| eprintln!("RDP-Ton: {e}"),
                    None,
                )
                .ok()?;
            stream.play().ok()?;
            Some(Player { _stream: stream })
        }
    }
}
