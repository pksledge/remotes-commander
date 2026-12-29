//! The live VNC view as an egui widget: it uploads the framebuffer to a texture, scales
//! it into the tab, and turns egui's pointer and keyboard input into RFB events. This is
//! the view Remotes! Commander shows in a tab for a VNC host whose launcher is the
//! built-in viewer.

use crate::vnc::keysym;
use crate::vnc::rfb::{Button, Input, Shared, Status};
use crate::theme;
use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, Sense, TextureHandle, TextureOptions, Vec2};
use eframe::emath::GuiRounding;
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub struct Viewer {
    pub shared: Arc<Shared>,
    tex: Option<TextureHandle>,
    tex_size: [usize; 2],
    pub scaling: String,
    last_mask: u8,
    /// Modifier keys the server currently holds down for us.
    held: keysym::Held,
    /// Scroll movement not yet sent as wheel clicks (trackpads move in small steps).
    scroll: Vec2,
    /// The server's pointer, once it sent one: hotspot, size and picture (None while
    /// hidden). Until then the local pointer shows.
    pointer: Option<RemotePointer>,
    /// Which way the clipboard goes.
    pub clipboard: crate::safety::VncClipboard,
}

struct RemotePointer {
    hot: Vec2,
    size: Vec2,
    tex: Option<TextureHandle>,
}

/// How far a trackpad has to move (in points) for one wheel click on the server.
const SCROLL_STEP_POINTS: f32 = 30.0;
/// At most this many wheel clicks per frame and direction, so a flick doesn't flood.
const MAX_CLICKS_PER_FRAME: i32 = 10;

impl Viewer {
    pub fn new(shared: Arc<Shared>, scaling: String) -> Self {
        Viewer { shared, tex: None, tex_size: [0, 0], scaling, last_mask: 0, held: keysym::Held::default(), scroll: Vec2::ZERO, pointer: None, clipboard: crate::safety::VncClipboard::In }
    }

    /// The desktop name, for the tab title.
    pub fn title(&self) -> String {
        let f = self.shared.frame.lock().unwrap();
        if f.name.is_empty() { "VNC".into() } else { f.name.clone() }
    }

    pub fn status(&self) -> Status {
        self.shared.status()
    }

    /// Sends the changed parts of the screen to the graphics card. Only the rectangles the
    /// server changed are uploaded; the whole screen only on the first image, a resize or
    /// a burst of many small changes.
    fn upload(&mut self, ctx: &egui::Context) {
        if !self.shared.dirty.swap(false, Ordering::Relaxed) && self.tex.is_some() {
            return;
        }
        let mut f = self.shared.frame.lock().unwrap();
        let damage = f.damage.take();
        let (w, h) = (f.width as usize, f.height as usize);
        if w == 0 || h == 0 || f.rgba.len() < w * h * 4 {
            return;
        }
        match &mut self.tex {
            Some(t) if self.tex_size == [w, h] && !damage.full => {
                for r in &damage.rects {
                    let (pos, img) = sub_image(&f.rgba, w, *r);
                    t.set_partial(pos, img, TextureOptions::LINEAR);
                }
            }
            Some(t) if self.tex_size == [w, h] => {
                t.set(ColorImage::from_rgba_unmultiplied([w, h], &f.rgba), TextureOptions::LINEAR);
            }
            _ => {
                let img = ColorImage::from_rgba_unmultiplied([w, h], &f.rgba);
                self.tex = Some(ctx.load_texture("vnc", img, TextureOptions::LINEAR));
                self.tex_size = [w, h];
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        self.upload(ui.ctx());
        match self.status() {
            Status::Connected => {}
            Status::Connecting => {
                self.centre(ui, t!("Verbindung wird aufgebaut …", "Establishing connection …"), theme::TEXT_DIM());
                ui.ctx().request_repaint();
                return;
            }
            Status::Authenticating => {
                self.centre(ui, t!("Anmeldung …", "Login …"), theme::TEXT_DIM());
                ui.ctx().request_repaint();
                return;
            }
            Status::Closed(m) => {
                self.centre(ui, &tf!("Verbindung beendet: {m}", "Connection ended: {m}"), theme::TEXT_DIM());
                return;
            }
            Status::Error(m) => {
                self.centre(ui, &tf!("Fehler: {m}", "Error: {m}"), theme::DANGER());
                return;
            }
        }
        let Some(tex) = self.tex.clone() else {
            self.centre(ui, t!("Warten auf das erste Bild …", "Waiting for the first image …"), theme::TEXT_DIM());
            ui.ctx().request_repaint();
            return;
        };

        let avail = ui.available_size();
        let (fw, fh) = (self.tex_size[0] as f32, self.tex_size[1] as f32);
        let ppp = ui.ctx().pixels_per_point();
        let draw = fit(&self.scaling, avail, fw, fh, ppp);
        let (rect, response) = ui.allocate_exact_size(avail, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::BLACK);
        // On the screen's pixel grid, so a 1:1 image stays sharp on Retina displays too.
        let img_rect = Rect::from_center_size(rect.center(), draw).round_to_pixels(ppp);
        painter.image(tex.id(), img_rect, Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);

        self.handle_input(ui, &response, img_rect, fw, fh);
        self.draw_pointer(ui, &painter, &response, img_rect, fw);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
    }

    fn handle_input(&mut self, ui: &mut egui::Ui, response: &egui::Response, img_rect: Rect, fw: f32, fh: f32) {
        let to_frame = |p: Pos2| -> Option<(u16, u16)> {
            if !img_rect.contains(p) {
                return None;
            }
            let x = ((p.x - img_rect.left()) / img_rect.width() * fw).clamp(0.0, fw - 1.0);
            let y = ((p.y - img_rect.top()) / img_rect.height() * fh).clamp(0.0, fh - 1.0);
            Some((x as u16, y as u16))
        };

        if let Some(pos) = response.hover_pos().or_else(|| response.interact_pointer_pos()) {
            if let Some((x, y)) = to_frame(pos) {
                let mut mask = 0u8;
                ui.input(|i| {
                    if i.pointer.primary_down() {
                        mask |= Button::Left as u8;
                    }
                    if i.pointer.middle_down() {
                        mask |= Button::Middle as u8;
                    }
                    if i.pointer.secondary_down() {
                        mask |= Button::Right as u8;
                    }
                });
                if mask != self.last_mask || response.hovered() {
                    self.shared.send(Input::Pointer { x, y, mask });
                    self.last_mask = mask;
                }
                // Wheel: trackpad movement is summed up and sent as whole wheel clicks
                // (each a press and release of the wheel button), wheels click by click.
                self.scroll += ui.input(|i| {
                    i.events
                        .iter()
                        .map(|e| match e {
                            egui::Event::MouseWheel { unit, delta, .. } => wheel_steps(*unit, *delta),
                            _ => Vec2::ZERO,
                        })
                        .fold(Vec2::ZERO, |a, b| a + b)
                });
                let (clicks, rest) = wheel_clicks(self.scroll);
                self.scroll = rest;
                for b in clicks {
                    self.shared.send(Input::Pointer { x, y, mask: mask | b as u8 });
                    self.shared.send(Input::Pointer { x, y, mask });
                }
            }
        }

        let window_focused = ui.input(|i| i.focused);
        if window_focused && (response.hovered() || response.has_focus()) {
            self.keyboard(ui);
        } else {
            // Leaving the view (or the window): let go of every modifier on the server, so
            // nothing stays stuck down there.
            self.sync_modifiers(keysym::Held::default());
            self.scroll = Vec2::ZERO;
        }
    }

    /// The server's pointer, drawn here at the local mouse position (so it moves without
    /// delay) in the shape the server gave it: an I-beam over text, a hand over links.
    fn draw_pointer(&mut self, ui: &egui::Ui, painter: &egui::Painter, response: &egui::Response, img_rect: Rect, fw: f32) {
        if let Some(c) = self.shared.cursor.lock().unwrap().take() {
            let tex = (c.width > 0 && c.height > 0).then(|| {
                let img = ColorImage::from_rgba_unmultiplied([c.width as usize, c.height as usize], &c.rgba);
                ui.ctx().load_texture("vnc-pointer", img, TextureOptions::LINEAR)
            });
            self.pointer = Some(RemotePointer {
                hot: Vec2::new(c.hot_x as f32, c.hot_y as f32),
                size: Vec2::new(c.width as f32, c.height as f32),
                tex,
            });
        }
        let Some(p) = &self.pointer else { return };
        let Some(pos) = response.hover_pos().filter(|pos| img_rect.contains(*pos)) else { return };
        ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        if let Some(tex) = &p.tex {
            // Scaled like the picture, so it has the size it has on the remote screen.
            let scale = img_rect.width() / fw;
            let rect = Rect::from_min_size(pos - p.hot * scale, p.size * scale);
            painter.image(tex.id(), rect, Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
    }

    /// Presses and releases modifier keys on the server until it holds `want`.
    fn sync_modifiers(&mut self, want: keysym::Held) {
        for (ks, down) in self.held.changes_to(want) {
            self.shared.send(Input::Key { keysym: ks, down });
        }
        self.held = want;
    }

    fn tap(&self, ks: u32) {
        self.shared.send(Input::Key { keysym: ks, down: true });
        self.shared.send(Input::Key { keysym: ks, down: false });
    }

    /// Keys go over with the modifiers held as they are here: Shift+arrow, Ctrl+C or
    /// ⌘A arrive as one combination. ⌘ is sent as its own key (Command on a Mac).
    /// Typed text goes over as characters, without modifiers, as the local keyboard
    /// layout produced it (Option+L on a German Mac is "@").
    fn keyboard(&mut self, ui: &mut egui::Ui) {
        let (events, now) = ui.input(|i| (i.events.clone(), i.modifiers));
        for e in events {
            match e {
                egui::Event::Text(t) => {
                    let before = self.held;
                    self.sync_modifiers(keysym::Held::default());
                    for c in t.chars() {
                        self.tap(keysym::char_keysym(c));
                    }
                    self.sync_modifiers(before);
                }
                egui::Event::Key { key, pressed, modifiers, .. } => {
                    let shortcut = modifiers.ctrl || modifiers.mac_cmd;
                    let ks = keysym::key_keysym(key).or_else(|| if shortcut { keysym::shortcut_keysym(key) } else { None });
                    if let Some(ks) = ks {
                        self.sync_modifiers(keysym::Held::from_modifiers(modifiers));
                        self.shared.send(Input::Key { keysym: ks, down: pressed });
                    }
                }
                // egui turns ⌘C/⌘X/⌘V (Ctrl on Windows and Linux) into clipboard events;
                // here they belong to the remote screen.
                egui::Event::Copy => {
                    self.sync_modifiers(keysym::Held::from_modifiers(now));
                    self.tap('c' as u32);
                }
                egui::Event::Cut => {
                    self.sync_modifiers(keysym::Held::from_modifiers(now));
                    self.tap('x' as u32);
                }
                egui::Event::Paste(text) => {
                    // Our clipboard first, so the server pastes what was copied here.
                    if self.clipboard != crate::safety::VncClipboard::Off {
                        self.shared.send(Input::Cut(text));
                    }
                    self.sync_modifiers(keysym::Held::from_modifiers(now));
                    self.tap('v' as u32);
                }
                _ => {}
            }
        }
        // A modifier held on its own (⌘-click, Shift-click) reaches the server too.
        self.sync_modifiers(keysym::Held::from_modifiers(now));
    }

    fn centre(&self, ui: &mut egui::Ui, text: &str, colour: Color32) {
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 0.0, theme::SIDEBAR());
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(15.0),
            colour,
        );
    }
}

/// The size to draw a `fw`×`fh` pixel framebuffer at inside `avail` (in points), by the
/// scaling choice. "None" and the upper limit of FitAutoAspect are one screen pixel per
/// remote pixel, so a Retina display (2 pixels per point) shows the remote screen sharp
/// instead of doubled and blurred.
fn fit(scaling: &str, avail: Vec2, fw: f32, fh: f32, pixels_per_point: f32) -> Vec2 {
    let one_to_one = 1.0 / pixels_per_point.max(0.1);
    match scaling {
        "None" => Vec2::new(fw * one_to_one, fh * one_to_one),
        "Fit" => avail,
        _ => {
            // FitAutoAspect: largest that keeps the aspect ratio, never past 1:1.
            let scale = (avail.x / fw).min(avail.y / fh).min(one_to_one).max(0.01);
            Vec2::new(fw * scale, fh * scale)
        }
    }
}

/// One rectangle of the RGBA frame as its own image, with its position.
fn sub_image(rgba: &[u8], width: usize, [x, y, w, h]: [u16; 4]) -> ([usize; 2], ColorImage) {
    let (x, y, w, h) = (x as usize, y as usize, w as usize, h as usize);
    let mut px = Vec::with_capacity(w * h * 4);
    for row in y..y + h {
        let a = (row * width + x) * 4;
        px.extend_from_slice(&rgba[a..a + w * 4]);
    }
    ([x, y], ColorImage::from_rgba_unmultiplied([w, h], &px))
}

/// A wheel event in wheel clicks: a mouse wheel's lines count one each, a trackpad's
/// points one per `SCROLL_STEP_POINTS`.
fn wheel_steps(unit: egui::MouseWheelUnit, delta: Vec2) -> Vec2 {
    match unit {
        egui::MouseWheelUnit::Line => delta,
        egui::MouseWheelUnit::Point => delta / SCROLL_STEP_POINTS,
        egui::MouseWheelUnit::Page => delta * 10.0,
    }
}

/// Whole wheel clicks in the summed movement, and what is left over. egui's direction
/// is that of the content: down (positive y) means wheel up, right means wheel left.
fn wheel_clicks(acc: Vec2) -> (Vec<Button>, Vec2) {
    let mut out = Vec::new();
    let mut rest = acc;
    let mut axis = |v: &mut f32, pos: Button, neg: Button| {
        let n = (v.trunc() as i32).clamp(-MAX_CLICKS_PER_FRAME, MAX_CLICKS_PER_FRAME);
        let b = if n > 0 { pos } else { neg };
        for _ in 0..n.abs() {
            out.push(b);
        }
        *v -= n as f32;
        // Whatever a flick had beyond the limit is dropped, not saved up.
        if v.abs() >= 1.0 {
            *v = v.fract();
        }
    };
    axis(&mut rest.y, Button::WheelUp, Button::WheelDown);
    axis(&mut rest.x, Button::WheelLeft, Button::WheelRight);
    (out, rest)
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.shared.send(Input::Close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retina_shows_one_pixel_per_pixel() {
        let big = Vec2::new(4000.0, 4000.0);
        // 1920×1080 on a Retina display: 960×540 points, i.e. 1920×1080 screen pixels.
        assert_eq!(fit("None", big, 1920.0, 1080.0, 2.0), Vec2::new(960.0, 540.0));
        assert_eq!(fit("FitAutoAspect", big, 1920.0, 1080.0, 2.0), Vec2::new(960.0, 540.0));
        // Non-Retina stays as before.
        assert_eq!(fit("None", big, 1920.0, 1080.0, 1.0), Vec2::new(1920.0, 1080.0));
        // Smaller window: shrink to fit, aspect kept.
        assert_eq!(fit("FitAutoAspect", Vec2::new(480.0, 1000.0), 1920.0, 1080.0, 2.0), Vec2::new(480.0, 270.0));
        assert_eq!(fit("Fit", Vec2::new(300.0, 200.0), 1920.0, 1080.0, 2.0), Vec2::new(300.0, 200.0));
    }

    #[test]
    fn a_rectangle_is_cut_out_row_by_row() {
        // 3×2 frame, every pixel's red channel its index.
        let rgba: Vec<u8> = (0..6u8).flat_map(|i| [i, 0, 0, 255]).collect();
        let (pos, img) = sub_image(&rgba, 3, [1, 0, 2, 2]);
        assert_eq!(pos, [1, 0]);
        assert_eq!(img.size, [2, 2]);
        let reds: Vec<u8> = img.pixels.iter().map(|c| c.r()).collect();
        assert_eq!(reds, vec![1, 2, 4, 5]);
    }

    #[test]
    fn trackpad_movement_adds_up_to_wheel_clicks() {
        // Small trackpad steps: nothing until a whole click has gathered.
        let step = wheel_steps(egui::MouseWheelUnit::Point, Vec2::new(0.0, 12.0));
        let (c, rest) = wheel_clicks(step);
        assert!(c.is_empty());
        let (c, rest) = wheel_clicks(rest + step + step);
        assert_eq!(c.len(), 1);
        assert!(matches!(c[0], Button::WheelUp));
        assert!((rest.y - (36.0 / SCROLL_STEP_POINTS - 1.0)).abs() < 1e-4);
        // A mouse wheel: three lines down are three clicks.
        let (c, _) = wheel_clicks(wheel_steps(egui::MouseWheelUnit::Line, Vec2::new(0.0, -3.0)));
        assert_eq!(c.len(), 3);
        assert!(c.iter().all(|b| matches!(b, Button::WheelDown)));
        // Sideways, and a flick is capped.
        let (c, rest) = wheel_clicks(Vec2::new(-25.5, 0.0));
        assert_eq!(c.len(), MAX_CLICKS_PER_FRAME as usize);
        assert!(c.iter().all(|b| matches!(b, Button::WheelRight)));
        assert!(rest.x.abs() < 1.0);
    }
}
