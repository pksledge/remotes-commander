//! The live VNC view as an egui widget: it uploads the framebuffer to a texture, scales
//! it into the tab, and turns egui's pointer and keyboard input into RFB events. This is
//! the view Remotes! Commander shows in a tab for a VNC host whose launcher is the
//! built-in viewer.

use crate::vnc::keysym;
use crate::vnc::rfb::{Button, Input, Shared, Status};
use crate::theme;
use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, Sense, TextureHandle, TextureOptions, Vec2};
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub struct Viewer {
    pub shared: Arc<Shared>,
    tex: Option<TextureHandle>,
    tex_size: [usize; 2],
    pub scaling: String,
    last_mask: u8,
}

impl Viewer {
    pub fn new(shared: Arc<Shared>, scaling: String) -> Self {
        Viewer { shared, tex: None, tex_size: [0, 0], scaling, last_mask: 0 }
    }

    /// The desktop name, for the tab title.
    pub fn title(&self) -> String {
        let f = self.shared.frame.lock().unwrap();
        if f.name.is_empty() { "VNC".into() } else { f.name.clone() }
    }

    pub fn status(&self) -> Status {
        self.shared.status()
    }

    fn upload(&mut self, ctx: &egui::Context) {
        if !self.shared.dirty.swap(false, Ordering::Relaxed) && self.tex.is_some() {
            return;
        }
        let f = self.shared.frame.lock().unwrap();
        let (w, h) = (f.width as usize, f.height as usize);
        if w == 0 || h == 0 || f.rgba.len() < w * h * 4 {
            return;
        }
        let img = ColorImage::from_rgba_unmultiplied([w, h], &f.rgba);
        match &mut self.tex {
            Some(t) if self.tex_size == [w, h] => t.set(img, TextureOptions::LINEAR),
            _ => {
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
        let draw = self.fit(avail, fw, fh);
        let (rect, response) = ui.allocate_exact_size(avail, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::BLACK);
        let img_rect = Rect::from_center_size(rect.center(), draw);
        painter.image(tex.id(), img_rect, Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);

        self.handle_input(ui, &response, img_rect, fw, fh);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
    }

    /// The size to draw the framebuffer at inside `avail`, by the scaling choice.
    fn fit(&self, avail: Vec2, fw: f32, fh: f32) -> Vec2 {
        match self.scaling.as_str() {
            "None" => Vec2::new(fw, fh),
            "Fit" => avail,
            _ => {
                // FitAutoAspect: largest that keeps the aspect ratio, never upscaling past 1:1.
                let scale = (avail.x / fw).min(avail.y / fh).min(1.0).max(0.01);
                Vec2::new(fw * scale, fh * scale)
            }
        }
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
                // Wheel: a press-and-release of the wheel button.
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll.abs() > 0.5 {
                    let b = if scroll > 0.0 { Button::WheelUp } else { Button::WheelDown } as u8;
                    self.shared.send(Input::Pointer { x, y, mask: mask | b });
                    self.shared.send(Input::Pointer { x, y, mask });
                }
            }
        }

        if response.hovered() || response.has_focus() {
            self.keyboard(ui);
        }
    }

    fn keyboard(&self, ui: &mut egui::Ui) {
        let events = ui.input(|i| i.events.clone());
        for e in events {
            match e {
                egui::Event::Text(t) => {
                    for c in t.chars() {
                        let ks = keysym::char_keysym(c);
                        self.shared.send(Input::Key { keysym: ks, down: true });
                        self.shared.send(Input::Key { keysym: ks, down: false });
                    }
                }
                egui::Event::Key { key, pressed, modifiers, .. } => {
                    if let Some(ks) = keysym::key_keysym(key) {
                        // Ctrl/Alt combinations: wrap with the modifier so shortcuts reach the server.
                        if pressed && (modifiers.ctrl || modifiers.alt) {
                            if modifiers.ctrl {
                                self.shared.send(Input::Key { keysym: keysym::CTRL_L, down: true });
                            }
                            if modifiers.alt {
                                self.shared.send(Input::Key { keysym: keysym::ALT_L, down: true });
                            }
                            self.shared.send(Input::Key { keysym: ks, down: true });
                            self.shared.send(Input::Key { keysym: ks, down: false });
                            if modifiers.alt {
                                self.shared.send(Input::Key { keysym: keysym::ALT_L, down: false });
                            }
                            if modifiers.ctrl {
                                self.shared.send(Input::Key { keysym: keysym::CTRL_L, down: false });
                            }
                        } else {
                            self.shared.send(Input::Key { keysym: ks, down: pressed });
                        }
                    }
                }
                _ => {}
            }
        }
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

impl Drop for Viewer {
    fn drop(&mut self) {
        self.shared.send(Input::Close);
    }
}
