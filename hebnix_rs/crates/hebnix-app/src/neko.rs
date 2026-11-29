//! The oneko cat that chases the mouse, ported from oneko.js
//! (https://github.com/adryd325/oneko.js). Sprite from the original Neko.

use eframe::egui;
use std::time::{Duration, Instant};

const SPEED: f32 = 10.0;
const TICK: Duration = Duration::from_millis(100);
const SIZE: f32 = 32.0;

/// Frames as (column, row) in the 8x4 sheet of 32 px cells.
fn frames(name: &str) -> &'static [(u8, u8)] {
    match name {
        "alert" => &[(7, 3)],
        "scratchSelf" => &[(5, 0), (6, 0), (7, 0)],
        "scratchWallN" => &[(0, 0), (0, 1)],
        "scratchWallS" => &[(7, 1), (6, 2)],
        "scratchWallE" => &[(2, 2), (2, 3)],
        "scratchWallW" => &[(4, 0), (4, 1)],
        "tired" => &[(3, 2)],
        "sleeping" => &[(2, 0), (2, 1)],
        "N" => &[(1, 2), (1, 3)],
        "NE" => &[(0, 2), (0, 3)],
        "E" => &[(3, 0), (3, 1)],
        "SE" => &[(5, 1), (5, 2)],
        "S" => &[(6, 3), (7, 2)],
        "SW" => &[(5, 3), (6, 1)],
        "W" => &[(4, 2), (4, 3)],
        "NW" => &[(1, 0), (1, 1)],
        _ => &[(3, 3)],
    }
}

pub(crate) struct Neko {
    texture: Option<egui::TextureHandle>,
    pos: egui::Pos2,
    mouse: egui::Pos2,
    frame_count: usize,
    idle_time: u32,
    idle_animation: Option<&'static str>,
    idle_frame: usize,
    sprite: (u8, u8),
    next_tick: Option<Instant>,
}

impl Default for Neko {
    fn default() -> Self {
        Self {
            texture: None,
            pos: egui::pos2(32.0, 32.0),
            mouse: egui::Pos2::ZERO,
            frame_count: 0,
            idle_time: 0,
            idle_animation: None,
            idle_frame: 0,
            sprite: (3, 3),
            next_tick: None,
        }
    }
}

pub(crate) fn sheet() -> Option<egui::ColorImage> {
    let image = image::load_from_memory(include_bytes!("../assets/onboarding/oneko.gif")).ok()?.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()))
}

impl Neko {
    /// Draws the cat above everything; call once per frame while it is on.
    pub(crate) fn show(&mut self, ctx: &egui::Context) {
        let texture = self.texture.get_or_insert_with(|| {
            ctx.load_texture("oneko", sheet().unwrap_or_default(), egui::TextureOptions::NEAREST)
        }).clone();
        let bounds = ctx.content_rect();
        if let Some(pointer) = ctx.input(|i| i.pointer.hover_pos()) {
            self.mouse = pointer;
        }
        let now = Instant::now();
        let next = self.next_tick.get_or_insert(now);
        if now >= *next {
            // catch up at most one tick: a hidden window should not fast-forward the cat
            *next = now + TICK;
            self.frame(bounds);
        }
        let (column, row) = self.sprite;
        let uv = egui::Rect::from_min_size(egui::pos2(column as f32 / 8.0, row as f32 / 4.0), egui::vec2(1.0 / 8.0, 1.0 / 4.0));
        let rect = egui::Rect::from_center_size(self.pos, egui::vec2(SIZE, SIZE));
        ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("oneko")))
            .image(texture.id(), rect, uv, egui::Color32::WHITE);
        ctx.request_repaint_after(TICK);
    }

    fn set(&mut self, name: &str, frame: usize) {
        let set = frames(name);
        self.sprite = set[frame % set.len()];
    }

    fn frame(&mut self, bounds: egui::Rect) {
        self.frame_count += 1;
        let diff = self.pos - self.mouse;
        let distance = diff.length();
        if distance < SPEED || distance < 48.0 {
            self.idle(bounds);
            return;
        }
        self.idle_animation = None;
        self.idle_frame = 0;
        if self.idle_time > 1 {
            self.set("alert", 0);
            // count down after being alerted before moving
            self.idle_time = self.idle_time.min(7) - 1;
            return;
        }
        let unit = diff / distance;
        let mut direction = String::new();
        if unit.y > 0.5 { direction.push('N'); }
        if unit.y < -0.5 { direction.push('S'); }
        if unit.x > 0.5 { direction.push('W'); }
        if unit.x < -0.5 { direction.push('E'); }
        self.set(&direction, self.frame_count);
        let half = SIZE / 2.0;
        self.pos -= unit * SPEED;
        self.pos.x = self.pos.x.clamp(bounds.min.x + half, (bounds.max.x - half).max(bounds.min.x + half));
        self.pos.y = self.pos.y.clamp(bounds.min.y + half, (bounds.max.y - half).max(bounds.min.y + half));
    }

    fn idle(&mut self, bounds: egui::Rect) {
        self.idle_time += 1;
        // every ~20 seconds
        if self.idle_time > 10 && rand::random::<u32>() % 200 == 0 && self.idle_animation.is_none() {
            let mut choices = vec!["sleeping", "scratchSelf"];
            if self.pos.x < bounds.min.x + 32.0 { choices.push("scratchWallW"); }
            if self.pos.y < bounds.min.y + 32.0 { choices.push("scratchWallN"); }
            if self.pos.x > bounds.max.x - 32.0 { choices.push("scratchWallE"); }
            if self.pos.y > bounds.max.y - 32.0 { choices.push("scratchWallS"); }
            self.idle_animation = Some(choices[rand::random::<usize>() % choices.len()]);
        }
        match self.idle_animation {
            Some("sleeping") => {
                if self.idle_frame < 8 {
                    self.set("tired", 0);
                } else {
                    self.set("sleeping", self.idle_frame / 4);
                    if self.idle_frame > 192 { self.idle_animation = None; self.idle_frame = 0; }
                }
            }
            Some(name) => {
                self.set(name, self.idle_frame);
                if self.idle_frame > 9 { self.idle_animation = None; self.idle_frame = 0; }
            }
            None => {
                self.set("idle", 0);
                return;
            }
        }
        self.idle_frame += 1;
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui;

    #[test]
    fn sheet_is_transparent_8x4() {
        let sheet = super::sheet().unwrap();
        assert_eq!(sheet.size, [256, 128]);
        assert_eq!(sheet.pixels[0].a(), 0, "the cat needs a see-through background");
    }

    #[test]
    fn chases_then_sleeps() {
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let mut cat = super::Neko { mouse: egui::pos2(400.0, 32.0), ..Default::default() };
        for _ in 0..60 { cat.frame(bounds); }
        assert!((cat.pos - cat.mouse).length() < 48.0, "cat reached the mouse");
        assert_eq!(cat.sprite, (3, 3), "idle sprite once there");
    }
}
