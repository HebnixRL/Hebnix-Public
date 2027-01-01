//! click-through game overlay: wlr-layer-shell on Wayland (`wayland.rs`), an
//! ARGB window on X11 (`x11.rs`).
//!
//! plugins draw via the free fns here (line, rect, ..) which paint onto a
//! tiny-skia pixmap that's shared with the compositor over wl_shm. all on
//! the main thread.
//!
//! Renders fine over RL in either Borderless Windowed or the game's own
//! real fullscreen (F11) -- confirmed live on Hyprland. An earlier version
//! of this comment claimed exclusive fullscreen couldn't be overlaid at
//! all; that was wrong (or described some other compositor's behavior) and
//! led to a since-reverted "force RL out of fullscreen" workaround here
//! that broke Hyprland's native hide-bars-during-fullscreen behavior for
//! no reason. Layer-shell's `NativeOverlay` layer sits above `top` (where bars
//! like waybar live) specifically so it stays visible regardless of what
//! else the compositor is hiding.

mod area;
mod game_list;
pub mod gif;
mod wayland;
mod x11;

use std::cell::RefCell;

use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

use game_list::{GameCmd, record};

/// rgba color, straight (non-premultiplied) alpha 0-255
#[derive(Clone, Copy, PartialEq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    fn to_color(self) -> Color {
        Color::from_rgba8(self.0, self.1, self.2, self.3)
    }
}

thread_local! {
    static CANVAS: RefCell<Option<Pixmap>> = const { RefCell::new(None) };
    /// set by any draw call during a frame, so an empty frame can hide the
    /// surface instead of presenting a fully transparent one
    static DREW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// physical pixels per unit plugins draw in
    static SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}

/// the monitor an overlay covers
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Screen {
    /// its size as plugins see it: the desktop's, after scaling
    pub width: u32,
    pub height: u32,
    /// the canvas: all of its physical pixels
    pub pixels: (u32, u32),
    pub scale: f32,
}

impl Screen {
    /// `mode` is the monitor's physical size, None to leave it unscaled
    fn new((width, height): (u32, u32), mode: Option<(u32, u32)>) -> Self {
        // the size after scaling was rounded; compositors scale in 120ths
        let scale = mode.map_or(1.0, |(w, _)| (w as f32 / width as f32 * 120.0).round() / 120.0);
        match mode {
            Some(pixels) if scale > 0.0 && scale != 1.0 => Screen { width, height, pixels, scale },
            _ => Screen { width, height, pixels: (width, height), scale: 1.0 },
        }
    }

    /// `area` of the canvas with its edges moved outward to multiples of
    /// `grid` units, or to the edge of the screen
    fn snapped(&self, area: &area::Area, grid: u32) -> area::Area {
        let down = |at: u32| {
            let units = (at as f32 / self.scale / grid as f32).floor() * grid as f32;
            (units * self.scale).round() as u32
        };
        let up = |at: u32, end: u32| {
            let units = (at as f32 / self.scale / grid as f32).ceil() * grid as f32;
            ((units * self.scale).round() as u32).min(end)
        };
        area::Area {
            left: down(area.left),
            top: down(area.top),
            right: up(area.right, self.pixels.0),
            bottom: up(area.bottom, self.pixels.1),
        }
    }

    /// a place on the canvas in the desktop's units
    fn logical(&self, x: u32, y: u32) -> (u32, u32) {
        let unit = |at: u32, end: u32, size: u32| {
            if at >= end { size } else { (at as f32 / self.scale).round() as u32 }
        };
        (unit(x, self.pixels.0, self.width), unit(y, self.pixels.1, self.height))
    }
}

/// from the units plugins draw in to the canvas's pixels
fn scaled() -> Transform {
    let scale = SCALE.with(|scale| scale.get());
    Transform::from_scale(scale, scale)
}

fn with_canvas(f: impl FnOnce(&mut Pixmap)) {
    CANVAS.with(|c| {
        if let Some(pixmap) = c.borrow_mut().as_mut() {
            DREW.with(|drew| drew.set(true));
            f(pixmap);
        }
    });
}

fn paint_for(color: Rgba) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color.to_color());
    paint.anti_alias = true;
    paint
}

// Drawing primitives called from the Lua `draw` table. No-ops outside a
// frame (canvas unset, i.e. overlay not configured yet / hidden).

pub fn line(x1: f32, y1: f32, x2: f32, y2: f32, color: Rgba, width: f32) {
    record(|| GameCmd::Line(x1, y1, x2, y2, color, width));
    with_canvas(|canvas| {
        let mut pb = PathBuilder::new();
        pb.move_to(x1, y1);
        pb.line_to(x2, y2);
        let Some(path) = pb.finish() else { return };
        let paint = paint_for(color);
        let stroke = Stroke {
            width: width.max(1.0),
            ..Default::default()
        };
        canvas.stroke_path(&path, &paint, &stroke, scaled(), None);
    });
}

pub fn rect(x: f32, y: f32, w: f32, h: f32, color: Rgba, width: f32, filled: bool) {
    let border = if filled { 0.0 } else { width.max(1.0) };
    record(|| GameCmd::Rect { x, y, w, h, fill: color, border: color, width: border, filled });
    with_canvas(|canvas| {
        let Some(r) = tiny_skia::Rect::from_xywh(x, y, w, h) else {
            return;
        };
        let paint = paint_for(color);
        if filled {
            canvas.fill_rect(r, &paint, scaled(), None);
        } else {
            let pb = PathBuilder::from_rect(r);
            let stroke = Stroke {
                width: width.max(1.0),
                ..Default::default()
            };
            canvas.stroke_path(&pb, &paint, &stroke, scaled(), None);
        }
    });
}

/// rounded-rectangle outline; `radius` is clamped to half the shorter side
fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<tiny_skia::Path> {
    let r = radius.max(0.0).min(w.abs().min(h.abs()) / 2.0);
    let mut pb = PathBuilder::new();
    if r <= 0.0 {
        pb.push_rect(tiny_skia::Rect::from_xywh(x, y, w, h)?);
        return pb.finish();
    }
    // cubic approximation of a quarter circle
    let k = r * 0.552_284_75;
    let (right, bottom) = (x + w, y + h);
    pb.move_to(x + r, y);
    pb.line_to(right - r, y);
    pb.cubic_to(right - r + k, y, right, y + r - k, right, y + r);
    pb.line_to(right, bottom - r);
    pb.cubic_to(right, bottom - r + k, right - r + k, bottom, right - r, bottom);
    pb.line_to(x + r, bottom);
    pb.cubic_to(x + r - k, bottom, x, bottom - r + k, x, bottom - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// linear gradient from `c1` to `c2` across the box at `angle` degrees
/// (0 = left to right), optionally with rounded corners

/// filled and/or bordered rectangle with rounded corners (the toasts use it).
/// `width` 0 means no border.
#[allow(clippy::too_many_arguments)]
pub fn rect_styled(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    fill: Rgba,
    border: Rgba,
    width: f32,
    filled: bool,
    radius: f32,
) {
    record(|| GameCmd::Rect { x, y, w, h, fill, border, width, filled });
    with_canvas(|canvas| {
        let Some(path) = rounded_rect_path(x, y, w, h, radius) else {
            return;
        };
        if filled {
            canvas.fill_path(&path, &paint_for(fill), FillRule::Winding, scaled(), None);
        }
        if width > 0.0 {
            let stroke = Stroke {
                width,
                ..Default::default()
            };
            canvas.stroke_path(&path, &paint_for(border), &stroke, scaled(), None);
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub fn gradient(x: f32, y: f32, w: f32, h: f32, c1: Rgba, c2: Rgba, radius: f32, angle: f32) {
    record(|| GameCmd::Gradient(x, y, w, h, c1));
    with_canvas(|canvas| {
        let Some(path) = rounded_rect_path(x, y, w, h, radius) else {
            return;
        };
        let rad = angle.to_radians();
        let (dx, dy) = (rad.cos(), rad.sin());
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        let half = (w.abs() * dx.abs() + h.abs() * dy.abs()) / 2.0;
        let Some(shader) = tiny_skia::LinearGradient::new(
            tiny_skia::Point::from_xy(cx - dx * half, cy - dy * half),
            tiny_skia::Point::from_xy(cx + dx * half, cy + dy * half),
            vec![
                tiny_skia::GradientStop::new(0.0, c1.to_color()),
                tiny_skia::GradientStop::new(1.0, c2.to_color()),
            ],
            tiny_skia::SpreadMode::Pad,
            Transform::identity(),
        ) else {
            return;
        };
        let mut paint = Paint::default();
        paint.shader = shader;
        paint.anti_alias = true;
        canvas.fill_path(&path, &paint, FillRule::Winding, scaled(), None);
    });
}

pub fn circle(x: f32, y: f32, radius: f32, color: Rgba, width: f32, filled: bool) {
    with_canvas(|canvas| {
        let mut pb = PathBuilder::new();
        pb.push_circle(x, y, radius.max(0.1));
        let Some(path) = pb.finish() else { return };
        let paint = paint_for(color);
        if filled {
            canvas.fill_path(&path, &paint, FillRule::Winding, scaled(), None);
        } else {
            let stroke = Stroke {
                width: width.max(1.0),
                ..Default::default()
            };
            canvas.stroke_path(&path, &paint, &stroke, scaled(), None);
        }
    });
}

/// tiny-skia has no text/glyph rendering built in; glyphs are rasterized
/// with ab_glyph and blitted into the pixmap as coverage masks tinted by
/// `color`. The font is the one picked under Settings > Interface (a file in
/// the fonts folder, see `set_font`), else the bundled DejaVu Sans (see
/// assets/DejaVuSans-LICENSE.txt), which also covers any glyph the picked
/// font doesn't have.
fn default_font() -> &'static ab_glyph::FontArc {
    use std::sync::OnceLock;
    static FONT: OnceLock<ab_glyph::FontArc> = OnceLock::new();
    FONT.get_or_init(|| {
        ab_glyph::FontArc::try_from_slice(include_bytes!("../../../hebnix-app/assets/DejaVuSans.ttf"))
            .expect("bundled DejaVuSans.ttf is a valid font")
    })
}

/// a font from the fonts folder. `bold` is set for variable fonts with a
/// weight axis, so bold text uses the real weight instead of a faked one
struct CustomFont {
    regular: ab_glyph::FontArc,
    bold: Option<ab_glyph::FontArc>,
}

static CUSTOM_FONT: std::sync::Mutex<Option<std::sync::Arc<CustomFont>>> =
    std::sync::Mutex::new(None);

fn custom_font() -> Option<std::sync::Arc<CustomFont>> {
    CUSTOM_FONT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// switch the overlay text font to a .ttf/.otf file, or back to the bundled
/// font with None (or when the file can't be loaded). `weight` and
/// `bold_weight` (100-900) apply to variable fonts with a weight axis:
/// regular and bold text respectively.
pub fn set_font(path: Option<&std::path::Path>, weight: f32, bold_weight: f32) {
    let loaded = path.and_then(|path| match load_custom_font(path, weight, bold_weight) {
        Ok(font) => Some(std::sync::Arc::new(font)),
        Err(e) => {
            tracing::warn!("overlay font {}: {e}", path.display());
            None
        }
    });
    *CUSTOM_FONT.lock().unwrap_or_else(|e| e.into_inner()) = loaded;
}

fn load_custom_font(
    path: &std::path::Path,
    weight: f32,
    bold_weight: f32,
) -> Result<CustomFont, String> {
    use ab_glyph::VariableFont;

    let weight = weight.clamp(100.0, 900.0);
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut regular = ab_glyph::FontVec::try_from_vec(bytes.clone()).map_err(|e| e.to_string())?;
    let mut bold = ab_glyph::FontVec::try_from_vec(bytes).map_err(|e| e.to_string())?;
    let variable = bold.set_variation(b"wght", bold_weight.clamp(100.0, 900.0));
    if variable {
        regular.set_variation(b"wght", weight);
    }
    Ok(CustomFont {
        regular: ab_glyph::FontArc::new(regular),
        bold: variable.then(|| ab_glyph::FontArc::new(bold)),
    })
}

/// extra advance added for synthetic bold (fonts with a single weight get
/// bold faked by drawing each glyph twice, offset)
fn bold_extra(size: f32, bold: bool) -> f32 {
    if bold { (size * 0.04).max(0.5) } else { 0.0 }
}

struct LaidGlyph {
    font: ab_glyph::FontArc,
    id: ab_glyph::GlyphId,
    scale: ab_glyph::PxScale,
    /// pen offset from the start of the line
    x: f32,
    synthetic_bold: bool,
}

struct Line {
    glyphs: Vec<LaidGlyph>,
    width: f32,
    ascent: f32,
    bold_extra: f32,
}

fn layout(s: &str, size: f32, bold: bool) -> Line {
    use ab_glyph::{Font, ScaleFont};

    let fallback = default_font();
    let custom = custom_font();
    let (primary, primary_synthetic) = match &custom {
        Some(c) => match (&c.bold, bold) {
            (Some(b), true) => (b, false),
            _ => (&c.regular, bold),
        },
        None => (fallback, bold),
    };
    let px = |font: &ab_glyph::FontArc| {
        font.pt_to_px_scale(size).unwrap_or(ab_glyph::PxScale::from(size))
    };
    let primary_scale = px(primary);
    let ascent = primary.as_scaled(primary_scale).ascent();

    let mut glyphs = Vec::with_capacity(s.len());
    let mut pen = 0.0;
    for c in s.chars() {
        let mut font = primary;
        let mut scale = primary_scale;
        let mut synthetic_bold = primary_synthetic;
        let mut id = primary.glyph_id(c);
        if id.0 == 0 && custom.is_some() && !c.is_whitespace() {
            let fallback_id = fallback.glyph_id(c);
            if fallback_id.0 != 0 {
                font = fallback;
                scale = px(fallback);
                synthetic_bold = bold;
                id = fallback_id;
            }
        }
        glyphs.push(LaidGlyph { font: font.clone(), id, scale, x: pen, synthetic_bold });
        pen += font.as_scaled(scale).h_advance(id);
    }
    let extra = if glyphs.iter().any(|g| g.synthetic_bold) { bold_extra(size, true) } else { 0.0 };
    Line { glyphs, width: pen + extra, ascent, bold_extra: extra }
}

/// pixel width of a string in the overlay font, for text layout without a
/// live canvas
pub fn measure_text(s: &str, size: f32, bold: bool) -> f32 {
    layout(s, size, bold).width
}

/// `font` is accepted for API parity with the Windows overlay, where it picks
/// one of Rocket League's fonts; here the Settings choice is used instead.
/// `clip` is a fixed (x, width) window like the Windows overlay's: glyph
/// pixels left or right of it are dropped. Where the line runs past an edge
/// of the window (a scrolling marquee), the text fades out toward that edge
/// instead of being cut off hard.
#[allow(clippy::too_many_arguments)]
pub fn text(
    x: f32,
    y: f32,
    s: &str,
    color: Rgba,
    size: f32,
    halign: &str,
    _font: &str,
    bold: bool,
    clip: Option<(f32, f32)>,
) {
    use ab_glyph::Font;

    if game_list::recording() {
        record(|| GameCmd::Text { x, y, s: s.to_owned(), color, size, halign: halign.to_owned(), clip });
        return;
    }

    let line = layout(s, size, bold);
    let start_x = match halign {
        "center" => x - line.width / 2.0,
        "right" => x - line.width,
        _ => x,
    };
    let baseline_y = y + line.ascent;
    // laid out in the plugin's units, rasterized at the canvas's own size
    let scale = SCALE.with(|scale| scale.get());
    // (left, right, fade width, fade left edge, fade right edge)
    let clip = clip.map(|(left, width)| {
        let right = left + width.max(0.0);
        let fade = (size * 0.9).min(width / 4.0).max(1.0);
        (
            left * scale,
            right * scale,
            fade * scale,
            start_x < left - 0.5,
            start_x + line.width > right + 0.5,
        )
    });

    with_canvas(|canvas| {
        for g in &line.glyphs {
            let passes: &[f32] = if g.synthetic_bold { &[0.0, line.bold_extra] } else { &[0.0] };
            for dx in passes {
                let px = ab_glyph::PxScale { x: g.scale.x * scale, y: g.scale.y * scale };
                let at = ab_glyph::point((start_x + g.x + dx) * scale, baseline_y * scale);
                let glyph = g.id.with_scale_and_position(px, at);
                let Some(outlined) = g.font.outline_glyph(glyph) else {
                    continue;
                };
                let bounds = outlined.px_bounds();
                let ox = bounds.min.x as i32;
                let oy = bounds.min.y as i32;
                outlined.draw(|gx, gy, coverage| {
                    if coverage <= 0.0 {
                        return;
                    }
                    let px = ox + gx as i32;
                    let py = oy + gy as i32;
                    if px < 0 || py < 0 || px as u32 >= canvas.width() || py as u32 >= canvas.height() {
                        return;
                    }
                    let mut coverage = coverage.min(1.0);
                    if let Some((left, right, fade, fade_left, fade_right)) = clip {
                        let fx = px as f32 + 0.5;
                        if fx < left || fx >= right {
                            return;
                        }
                        let smooth = |t: f32| {
                            let t = t.clamp(0.0, 1.0);
                            t * t * (3.0 - 2.0 * t)
                        };
                        if fade_left {
                            coverage *= smooth((fx - left) / fade);
                        }
                        if fade_right {
                            coverage *= smooth((right - fx) / fade);
                        }
                    }
                    let a = (color.3 as f32 * coverage) as u8;
                    if a == 0 {
                        return;
                    }
                    // src-over compositing done directly in premultiplied
                    // space (tiny-skia's native pixel format): out = src +
                    // dst*(1-sa), where dst's channels are already
                    // premultiplied by its own alpha.
                    let idx = (py as u32 * canvas.width() + px as u32) as usize;
                    let dst = &mut canvas.pixels_mut()[idx];
                    let (dr, dg, db, da) = (
                        dst.red() as f32,
                        dst.green() as f32,
                        dst.blue() as f32,
                        dst.alpha() as f32,
                    );
                    let sa = a as f32 / 255.0;
                    let inv_sa = 1.0 - sa;
                    let blend = |s: u8, d: f32| -> u8 {
                        (s as f32 * sa + d * inv_sa).round().clamp(0.0, 255.0) as u8
                    };
                    let out_a = (a as f32 + da * inv_sa).round().clamp(0.0, 255.0) as u8;
                    let Some(px_color) = tiny_skia::PremultipliedColorU8::from_rgba(
                        blend(color.0, dr),
                        blend(color.1, dg),
                        blend(color.2, db),
                        out_a,
                    ) else {
                        return;
                    };
                    *dst = px_color;
                });
            }
        }
    });
}

/// moving and resizing a plugin's overlay is Windows only for now: the box is
/// drawn by the webview overlay, which Linux does not run the same way
pub fn layer_start() -> usize {
    0
}

pub fn layer_finish(
    _start: usize,
    _layout: crate::plugins::layout::Layout,
) -> Option<(f32, f32, f32, f32)> {
    None
}

pub fn polygon(points: &[(f32, f32)], color: Rgba) {
    if points.len() < 3 {
        return;
    }
    with_canvas(|canvas| {
        let mut pb = PathBuilder::new();
        pb.move_to(points[0].0, points[0].1);
        for &(x, y) in &points[1..] {
            pb.line_to(x, y);
        }
        pb.close();
        let Some(path) = pb.finish() else { return };
        let paint = paint_for(color);
        canvas.fill_path(&path, &paint, FillRule::Winding, scaled(), None);
    });
}

/// a decoded image file: one frame, or every frame of an animated gif
struct Decoded {
    frames: Vec<Pixmap>,
    delays_ms: Vec<u32>,
    total_ms: u64,
}

/// draws an image file scaled into the (x, y, w, h) box. decoded once per
/// a rect the game draws from its own input (K, S or B, see `chat_test::DRAW_RECORD`) when
/// it draws the overlay; otherwise the overlay draws it at `live`
/// true while the frame being drawn goes to the game (Fullscreen compatibility mode)
pub fn game_frame() -> bool {
    game_list::recording()
}

pub fn input_rect(kind: char, key: &str, arg: f32, (x, y, w, h): (f32, f32, f32, f32), color: Rgba, live: Option<(f32, f32, f32, f32)>) {
    if game_list::recording() {
        record(|| GameCmd::Input { kind, key: key.to_owned(), arg, x, y, w, h, color });
        return;
    }
    if let Some((x, y, w, h)) = live {
        rect(x, y, w, h, color, 0.0, true);
    }
}

/// path and cached for the process lifetime (plugin overlays tend to draw
/// the same handful of icons every frame). animated gifs pick their frame
/// from a shared clock, so every copy on screen stays in step.
pub fn image(path: &str, x: f32, y: f32, w: f32, h: f32, opacity: f32, radius: f32) {
    if game_list::recording() {
        record(|| GameCmd::Image(path.to_owned(), x, y, w, h, opacity));
        return;
    }
    thread_local! {
        static CACHE: RefCell<std::collections::HashMap<String, Option<std::rc::Rc<Decoded>>>> =
            RefCell::new(std::collections::HashMap::new());
    }

    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let decoded = cache
            .entry(path.to_string())
            .or_insert_with(|| decode_image(path).map(std::rc::Rc::new))
            .clone();
        let Some(decoded) = decoded else { return };
        let index = if decoded.frames.len() > 1 {
            gif::index_at(&decoded.delays_ms, decoded.total_ms, gif::clock_ms())
        } else {
            0
        };
        let Some(src) = decoded.frames.get(index) else { return };
        with_canvas(|canvas| {
            if src.width() == 0 || src.height() == 0 {
                return;
            }
            let sx = w / src.width() as f32;
            let sy = h / src.height() as f32;
            let transform = Transform::from_scale(sx, sy).post_translate(x, y).post_concat(scaled());
            let paint = tiny_skia::PixmapPaint {
                opacity: opacity.clamp(0.0, 1.0),
                ..Default::default()
            };
            // rounded corners: clip the draw with a mask of the rounded box
            let mask = if radius > 0.0 {
                rounded_rect_path(x, y, w, h, radius).and_then(|path| {
                    let mut mask = tiny_skia::Mask::new(canvas.width(), canvas.height())?;
                    mask.fill_path(&path, FillRule::Winding, true, scaled());
                    Some(mask)
                })
            } else {
                None
            };
            canvas.draw_pixmap(0, 0, src.as_ref(), &paint, transform, mask.as_ref());
        });
    });
}

fn decode_image(path: &str) -> Option<Decoded> {
    let loaded = gif::load(path)?;
    let frames = loaded
        .images
        .iter()
        .map(to_pixmap)
        .collect::<Option<Vec<Pixmap>>>()?;
    if frames.is_empty() {
        return None;
    }
    Some(Decoded {
        frames,
        delays_ms: loaded.delays_ms,
        total_ms: loaded.total_ms,
    })
}

fn to_pixmap(img: &::image::RgbaImage) -> Option<Pixmap> {
    let (w, h) = img.dimensions();
    let mut pixmap = Pixmap::new(w, h)?;
    // tiny-skia wants premultiplied RGBA8; `image`'s buffer is straight alpha.
    for (dst, px) in pixmap.data_mut().chunks_exact_mut(4).zip(img.pixels()) {
        let [r, g, b, a] = px.0;
        let af = a as f32 / 255.0;
        dst[0] = (r as f32 * af).round() as u8;
        dst[1] = (g as f32 * af).round() as u8;
        dst[2] = (b as f32 * af).round() as u8;
        dst[3] = a;
    }
    Some(pixmap)
}

/// `draw.capture_image`: the newest frame of a window capture. Not drawn while the game
/// draws the overlay itself, which only knows image files.
pub fn capture_image(
    handle: u64,
    frame: std::sync::Arc<crate::plugins::window_capture::CapturedFrame>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    opacity: f32,
) {
    thread_local! {
        /// the newest frame of each capture, converted once however often it is drawn
        static CACHE: RefCell<std::collections::HashMap<u64, (u64, Pixmap)>> =
            RefCell::new(std::collections::HashMap::new());
    }
    if game_list::recording() || frame.width == 0 || frame.height == 0 {
        return;
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.get(&handle).is_none_or(|(serial, _)| *serial != frame.serial) {
            let Some(mut pixmap) = Pixmap::new(frame.width, frame.height) else { return };
            // opaque, so BGRA to premultiplied RGBA is only a swap
            for (dst, src) in pixmap.data_mut().chunks_exact_mut(4).zip(frame.pixels.chunks_exact(4)) {
                dst.copy_from_slice(&[src[2], src[1], src[0], 255]);
            }
            // handles are never reused: drop the frames of captures that have ended
            if cache.len() >= 8 {
                cache.clear();
            }
            cache.insert(handle, (frame.serial, pixmap));
        }
        let Some((_, src)) = cache.get(&handle) else { return };
        with_canvas(|canvas| {
            let transform = Transform::from_scale(w / src.width() as f32, h / src.height() as f32)
                .post_translate(x, y)
                .post_concat(scaled());
            let paint = tiny_skia::PixmapPaint {
                opacity: opacity.clamp(0.0, 1.0),
                quality: tiny_skia::FilterQuality::Bilinear,
                ..Default::default()
            };
            canvas.draw_pixmap(0, 0, src.as_ref(), &paint, transform, None);
        });
    });
}

/// the platform backend: wlr-layer-shell on Wayland, an ARGB window on X11
enum Backend {
    Wayland(wayland::WaylandOverlay),
    X11(x11::X11Overlay),
}

impl Backend {
    fn is_closed(&self) -> bool {
        match self {
            Backend::Wayland(o) => o.is_closed(),
            Backend::X11(o) => o.is_closed(),
        }
    }

    /// false once the Wayland surface was destroyed behind our back (the
    /// game moved to another monitor), so an unchanged frame is presented
    /// again rather than skipped
    fn is_shown(&self) -> bool {
        match self {
            Backend::Wayland(o) => o.is_shown(),
            Backend::X11(_) => true,
        }
    }

    fn poll_screen(&mut self) -> Option<Screen> {
        match self {
            Backend::Wayland(o) => o.poll_screen(),
            Backend::X11(o) => o.poll_size().map(|size| Screen::new(size, None)),
        }
    }

    /// false when the frame wasn't put on screen (Wayland: surface not
    /// configured yet, or no free buffer)
    fn present(&mut self, pixmap: &Pixmap, changed: area::Area, drawn: area::Area) -> bool {
        match self {
            Backend::Wayland(o) => o.present(pixmap, changed, drawn),
            Backend::X11(o) => {
                o.present(pixmap);
                true
            }
        }
    }

    fn hide(&mut self) {
        match self {
            Backend::Wayland(o) => o.hide(),
            Backend::X11(o) => o.hide(),
        }
    }

    /// Wayland session -> layer-shell, otherwise X11 if there is a display
    fn create() -> Result<Self, String> {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        if wayland {
            return wayland::WaylandOverlay::new().map(Backend::Wayland);
        }
        if std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty()) {
            return x11::X11Overlay::new().map(Backend::X11);
        }
        Err("no WAYLAND_DISPLAY or DISPLAY set".to_string())
    }
}

/// the overlay window
pub struct NativeOverlay {
    backend: Option<Backend>,
    last_reconnect: Option<std::time::Instant>,
    /// the last presented frame, None while hidden
    last_frame: Option<Pixmap>,
}

impl NativeOverlay {
    pub fn new() -> Self {
        match Backend::create() {
            Ok(backend) => {
                tracing::info!(
                    "game overlay: {} backend",
                    match backend {
                        Backend::Wayland(_) => "wlr-layer-shell",
                        Backend::X11(_) => "X11",
                    }
                );
                NativeOverlay { backend: Some(backend), last_reconnect: None, last_frame: None }
            }
            Err(e) => {
                tracing::warn!(
                    "overlay unavailable ({e}); drawing calls will be no-ops. This needs a \
                     Wayland compositor with wlr-layer-shell (Hyprland, Sway, ...), or an X11 \
                     session with a compositing manager (Cinnamon, XFCE, i3 + picom, ...)."
                );
                NativeOverlay {
                    backend: None,
                    last_reconnect: Some(std::time::Instant::now()),
                    last_frame: None,
                }
            }
        }
    }

    /// Fullscreen compatibility mode: the game draws the overlay itself, so the surface
    /// stays down and the frame only becomes the list for the game (`native::game_list_due`)
    pub fn frame_for_game(&mut self, rect: (i32, i32, i32, i32), draw_fn: impl FnOnce(f32, f32)) {
        self.last_frame = None;
        if let Some(backend) = self.backend.as_mut() {
            backend.hide();
        }
        let (left, top, right, bottom) = rect;
        game_list::record_frame((right - left).max(1) as f32, (bottom - top).max(1) as f32, draw_fn);
    }

    /// paint one frame. `rect` is the RL window (left, top, right, bottom):
    /// the overlay always covers the whole monitor, and on Wayland `rect`
    /// picks which monitor that is (see wayland.rs).
    pub fn frame(&mut self, rect: (i32, i32, i32, i32), draw_fn: impl FnOnce(f32, f32)) {
        // the wayland connection can die mid-session. The known causes were
        // remapping the layer surface after hide() unmapped it: before a
        // fresh configure ("layerSurface was not configured, but a buffer
        // was attached" on Hyprland, a fatal protocol error on KWin) and
        // without resending its anchors (KWin's invalid_size). hide() now
        // destroys the surface instead. Should it still happen,
        // rebuild the connection so the overlay self-heals within about a
        // second instead of staying dark for the rest of the session. Rate-limited so a
        // connection that dies immediately on every reconnect (should the
        // trigger ever fire on every tick) can't turn into a tight loop.
        if self.backend.as_ref().is_some_and(|b| b.is_closed()) {
            let cooldown_elapsed = self
                .last_reconnect
                .map(|t| t.elapsed() > std::time::Duration::from_secs(1))
                .unwrap_or(true);
            if cooldown_elapsed {
                tracing::warn!("game overlay: connection died, reconnecting");
                self.last_reconnect = Some(std::time::Instant::now());
                self.backend = Backend::create().ok();
                self.last_frame = None;
            } else {
                return;
            }
        }
        // X11: the compositing manager may be started after Hebnix, so keep
        // trying now and then when it was missing at startup
        if self.backend.is_none()
            && std::env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty())
            && self
                .last_reconnect
                .is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(10))
        {
            self.last_reconnect = Some(std::time::Instant::now());
            self.backend = Backend::create().ok();
            self.last_frame = None;
        }
        let Some(backend) = self.backend.as_mut() else {
            return;
        };
        if let Backend::Wayland(overlay) = backend {
            overlay.set_target(Some(rect));
        }
        let Some(screen) = backend.poll_screen() else {
            return;
        };
        // transparent to begin with
        let Some(pixmap) = Pixmap::new(screen.pixels.0, screen.pixels.1) else {
            return;
        };

        DREW.with(|drew| drew.set(false));
        CANVAS.with(|c| *c.borrow_mut() = Some(pixmap));
        SCALE.with(|scale| scale.set(screen.scale));
        draw_fn(screen.width as f32, screen.height as f32);
        SCALE.with(|scale| scale.set(1.0));
        let pixmap = CANVAS.with(|c| c.borrow_mut().take());
        let drew = DREW.with(|drew| drew.get());

        let Some(pixmap) = pixmap else { return };
        // a mapped surface over a fullscreen game keeps the compositor from
        // scanning the game out directly, so: nothing drawn hides it, and an
        // unchanged frame isn't committed again
        let last = self.last_frame.as_ref().filter(|_| drew && backend.is_shown());
        let changed = match last {
            Some(last) => match area::changed(last, &pixmap) {
                Some(changed) => changed,
                None => return,
            },
            None => area::Area::of(pixmap.width(), pixmap.height()),
        };
        let drawn = if drew { area::drawn(&pixmap) } else { None };
        let Some(drawn) = drawn else {
            self.hide();
            return;
        };
        // a frame that didn't make it on screen is tried again next tick
        self.last_frame = backend.present(&pixmap, changed, drawn).then_some(pixmap);
    }

    pub fn hide(&mut self) {
        self.last_frame = None;
        if let Some(backend) = self.backend.as_mut() {
            backend.hide();
        }
        game_list::clear_latest();
    }
}

impl Default for NativeOverlay {
    fn default() -> Self {
        Self::new()
    }
}

/// hide the overlay now if it's visible. Safe from any thread on Windows
/// (raw HWND + ShowWindow); on Linux the overlay backend lives on the main
/// thread only, so this just delegates to the same `NativeOverlay::hide` path via
/// a flag the main loop checks, keeping the call site (monitor.rs) unchanged.
static FORCE_HIDE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn enforce_hidden() {
    FORCE_HIDE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// consumed by the main loop each tick; true means `NativeOverlay::hide()` should
/// be called (and the flag is cleared).
#[doc(hidden)]
pub fn take_force_hide() -> bool {
    FORCE_HIDE.swap(false, std::sync::atomic::Ordering::Relaxed)
}

pub mod native {
    pub use super::NativeOverlay;

    pub use super::game_list::{game_list_due, game_list_forget, game_list_sent, set_game_interval};
}

/// Windows hosts the HTML plugin overlays in a DirectComposition window. The
/// Linux HTML overlay is `WebviewOverlay` (webview_linux.rs), which owns its
/// own layer-shell window, so this only reports a placeholder target.
pub struct Overlay;

impl Overlay {
    pub fn new() -> Self {
        Self
    }

    pub fn webview_target(&self) -> Option<((), ())> {
        Some(((), ()))
    }

    pub fn commit(&self) {}

    pub fn place(&mut self, _rect: (i32, i32, i32, i32)) -> bool {
        false
    }

    pub fn hide(&mut self) {}
}

impl Default for Overlay {
    fn default() -> Self {
        Self::new()
    }
}

pub fn set_webview_clickable(_clickable: bool) {}

pub fn set_allow_draw_on_hebnix_focus(_allow: bool) {}

pub fn has_render_focus() -> bool {
    hebnix_sdk::process::is_rocket_league_focused()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// what `draw` leaves on a canvas for `screen`
    fn painted(screen: Screen, draw: impl FnOnce()) -> area::Area {
        CANVAS.with(|c| *c.borrow_mut() = Pixmap::new(screen.pixels.0, screen.pixels.1));
        SCALE.with(|scale| scale.set(screen.scale));
        draw();
        SCALE.with(|scale| scale.set(1.0));
        let canvas = CANVAS.with(|c| c.borrow_mut().take()).unwrap();
        area::drawn(&canvas).expect("something drawn")
    }

    #[test]
    fn a_scaled_monitor_is_drawn_with_all_of_its_pixels() {
        let plain = Screen::new((1920, 1080), Some((1920, 1080)));
        assert_eq!((plain.pixels, plain.scale), ((1920, 1080), 1.0));
        // Hyprland's logical size of a 2560x1440 monitor at 1.5
        let screen = Screen::new((1707, 960), Some((2560, 1440)));
        assert_eq!((screen.pixels, screen.scale), ((2560, 1440), 1.5));

        let white = Rgba(255, 255, 255, 255);
        let boxed = painted(screen, || rect(100.0, 40.0, 20.0, 10.0, white, 0.0, true));
        assert_eq!(boxed, area::Area { left: 150, top: 60, right: 180, bottom: 75 });

        let words = || text(200.0, 100.0, "Boost 100", white, 20.0, "left", "", false, None);
        let (small, large) = (painted(plain, words), painted(screen, words));
        for (small, large) in [
            (small.left, large.left),
            (small.top, large.top),
            (small.right, large.right),
            (small.bottom, large.bottom),
        ] {
            assert!((small as f32 * 1.5 - large as f32).abs() <= 2.0, "{small} {large}");
        }
    }

    #[test]
    fn the_picture_keeps_whole_pixels_at_any_scale() {
        for (logical, scale) in [
            ((2560, 1440), 1.0),
            ((2048, 1152), 1.25),
            ((1707, 960), 1.5),
            ((1600, 900), 1.6),
            ((1280, 720), 2.0),
        ] {
            let screen = Screen::new(logical, Some((2560, 1440)));
            assert!((screen.scale - scale).abs() < 0.001);
            let drawn = area::Area { left: 333, top: 777, right: 901, bottom: 1003 };
            let area = screen.snapped(&drawn, 120);
            assert!(area.contains(&drawn));
            let (left, top) = screen.logical(area.left, area.top);
            assert_eq!((left as f32 * scale, top as f32 * scale), (area.left as f32, area.top as f32));
            // up to the monitor's own edge, not past it
            let all = area::Area::of(2560, 1440);
            assert_eq!(screen.snapped(&all, 120), all);
            assert_eq!(screen.logical(2560, 1440), logical);
        }
    }
}
