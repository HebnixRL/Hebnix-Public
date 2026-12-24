use super::{Rgba, dcomp, gdi};
use crate::plugins::window_capture::CapturedFrame;
use std::cell::RefCell;
use std::sync::Arc;

enum Canvas {
    Gdi(windows::Win32::Graphics::Gdi::HDC),
    D2d(dcomp::D2dCanvas),
}

/// one recorded draw call. a frame is recorded first and only painted and
/// presented when it differs from the last one, so a static overlay costs dwm
/// nothing per tick, and an empty one hides the window so the game can go
/// back to flipping straight to the screen.
#[derive(Clone, PartialEq)]
pub enum Cmd {
    Line(f32, f32, f32, f32, Rgba, f32),
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fill: Rgba,
        border: Rgba,
        width: f32,
        filled: bool,
        radius: f32,
    },
    Gradient(f32, f32, f32, f32, Rgba, Rgba, f32, f32),
    Circle(f32, f32, f32, Rgba, f32, bool),
    Text {
        x: f32,
        y: f32,
        s: String,
        color: Rgba,
        size: f32,
        halign: String,
        font: String,
        bold: bool,
        clip: Option<(f32, f32)>,
    },
    Polygon(Vec<(f32, f32)>, Rgba),
    Image(String, f32, f32, f32, f32, f32, f32),
    /// A rect the game draws from its own input (K, S or B, see `chat_test::DRAW_RECORD`),
    /// `arg` its g. `live` is where this window draws it, from the plugin's reading of the pad.
    Input {
        kind: char,
        key: String,
        arg: f32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Rgba,
        live: Option<(f32, f32, f32, f32)>,
    },
    Capture {
        handle: u64,
        serial: u64,
        frame: Arc<CapturedFrame>,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        opacity: f32,
    },
}

impl PartialEq for CapturedFrame {
    fn eq(&self, other: &Self) -> bool {
        self.serial == other.serial
    }
}

impl Cmd {
    /// gifs pick their frame from the wall clock, so they change without the
    /// recorded calls changing
    fn animates(&self) -> bool {
        matches!(self, Cmd::Image(path, ..) if path.to_ascii_lowercase().ends_with(".gif"))
    }

    /// false when an image couldn't be loaded yet, so the frame is incomplete
    fn paint(&self, canvas: &Canvas) -> bool {
        match (self, canvas) {
            (Cmd::Line(x1, y1, x2, y2, color, width), Canvas::Gdi(hdc)) => gdi::line(
                *hdc,
                *x1 as i32,
                *y1 as i32,
                *x2 as i32,
                *y2 as i32,
                *color,
                *width as i32,
            ),
            (Cmd::Line(x1, y1, x2, y2, color, width), Canvas::D2d(c)) => {
                c.line(*x1, *y1, *x2, *y2, *color, *width)
            }
            (
                Cmd::Rect {
                    x,
                    y,
                    w,
                    h,
                    fill,
                    border,
                    width,
                    filled,
                    radius,
                },
                canvas,
            ) => match canvas {
                Canvas::Gdi(hdc) => gdi::rect(
                    *hdc,
                    *x as i32,
                    *y as i32,
                    *w as i32,
                    *h as i32,
                    *fill,
                    *border,
                    *width as i32,
                    *filled,
                    *radius as i32,
                ),
                Canvas::D2d(c) => c.rect(*x, *y, *w, *h, *fill, *border, *width, *filled, *radius),
            },
            // gdi has no gradient, it fills with the first colour
            (Cmd::Gradient(x, y, w, h, c1, _, radius, _), Canvas::Gdi(hdc)) => gdi::rect(
                *hdc,
                *x as i32,
                *y as i32,
                *w as i32,
                *h as i32,
                *c1,
                *c1,
                0,
                true,
                *radius as i32,
            ),
            (Cmd::Gradient(x, y, w, h, c1, c2, radius, angle), Canvas::D2d(c)) => {
                c.gradient(*x, *y, *w, *h, *c1, *c2, *radius, *angle)
            }
            (Cmd::Circle(x, y, radius, color, width, filled), Canvas::Gdi(hdc)) => gdi::circle(
                *hdc,
                *x as i32,
                *y as i32,
                *radius as i32,
                *color,
                *width as i32,
                *filled,
            ),
            (Cmd::Circle(x, y, radius, color, width, filled), Canvas::D2d(c)) => {
                c.circle(*x, *y, *radius, *color, *width, *filled)
            }
            (
                Cmd::Text {
                    x,
                    y,
                    s,
                    color,
                    size,
                    halign,
                    font,
                    bold,
                    clip,
                },
                canvas,
            ) => match canvas {
                // gdi keeps its own font, no bold or clip
                Canvas::Gdi(hdc) => {
                    gdi::text(*hdc, *x as i32, *y as i32, s, *color, *size as i32, halign)
                }
                Canvas::D2d(c) => c.text(*x, *y, s, *color, *size, halign, font, *bold, *clip),
            },
            (Cmd::Polygon(points, color), Canvas::Gdi(hdc)) => {
                let pts: Vec<(i32, i32)> =
                    points.iter().map(|&(x, y)| (x as i32, y as i32)).collect();
                gdi::polygon(*hdc, &pts, *color);
            }
            (Cmd::Polygon(points, color), Canvas::D2d(c)) => c.polygon(points, *color),
            // gdi can't round, it just ignores the radius
            (Cmd::Image(path, x, y, w, h, opacity, _), Canvas::Gdi(hdc)) => {
                return gdi::image(
                    *hdc, path, *x as i32, *y as i32, *w as i32, *h as i32, *opacity,
                );
            }
            (Cmd::Image(path, x, y, w, h, opacity, radius), Canvas::D2d(c)) => {
                return c.image(path, *x, *y, *w, *h, *opacity, *radius);
            }
            (Cmd::Input { live: Some((x, y, w, h)), color, .. }, canvas) => {
                let (x, y, w, h, fill) = (*x, *y, *w, *h, *color);
                return Cmd::Rect { x, y, w, h, fill, border: fill, width: 0.0, filled: true, radius: 0.0 }.paint(canvas);
            }
            (Cmd::Input { live: None, .. }, _) => {}
            (
                Cmd::Capture {
                    handle,
                    frame,
                    x,
                    y,
                    w,
                    h,
                    opacity,
                    ..
                },
                canvas,
            ) => match canvas {
                Canvas::Gdi(hdc) => gdi::capture_image(
                    *hdc, frame, *x as i32, *y as i32, *w as i32, *h as i32, *opacity,
                ),
                Canvas::D2d(c) => c.capture_image(*handle, frame, *x, *y, *w, *h, *opacity),
            },
        }
        true
    }
}

/// left, top, right, bottom
pub type Bounds = (f32, f32, f32, f32);

impl Cmd {
    /// where it lands, for the box `hebnix.draw.move` shows around a plugin
    fn bounds(&self) -> Option<Bounds> {
        let rect = |x: f32, y: f32, w: f32, h: f32| Some((x, y, x + w, y + h));
        match self {
            Cmd::Line(x1, y1, x2, y2, _, width) => {
                let half = width.max(1.0) / 2.0;
                Some((
                    x1.min(*x2) - half,
                    y1.min(*y2) - half,
                    x1.max(*x2) + half,
                    y1.max(*y2) + half,
                ))
            }
            Cmd::Rect { x, y, w, h, .. } => rect(*x, *y, *w, *h),
            Cmd::Gradient(x, y, w, h, ..) => rect(*x, *y, *w, *h),
            Cmd::Circle(x, y, r, ..) => rect(x - r, y - r, r * 2.0, r * 2.0),
            Cmd::Text { x, y, s, size, halign, bold, clip, .. } => {
                let width = match clip {
                    Some((_, clip_w)) => *clip_w,
                    None => super::measure_text(s, *size, *bold),
                };
                let left = match (clip, halign.as_str()) {
                    (Some((clip_x, _)), _) => *clip_x,
                    (None, "center") => x - width / 2.0,
                    (None, "right") => x - width,
                    _ => *x,
                };
                rect(left, *y, width, size * 1.25)
            }
            Cmd::Polygon(points, _) => points.iter().fold(None, |acc: Option<Bounds>, &(px, py)| {
                Some(acc.map_or((px, py, px, py), |(l, t, r, b)| {
                    (l.min(px), t.min(py), r.max(px), b.max(py))
                }))
            }),
            Cmd::Image(_, x, y, w, h, ..) => rect(*x, *y, *w, *h),
            Cmd::Input { x, y, w, h, .. } => rect(*x, *y, *w, *h),
            Cmd::Capture { x, y, w, h, .. } => rect(*x, *y, *w, *h),
        }
    }

    /// move and scale about `origin`, what `hebnix.draw.move` saved
    fn place(&mut self, origin: (f32, f32), dx: f32, dy: f32, s: f32) {
        let (ox, oy) = origin;
        let map = |x: f32, y: f32| (ox + dx + (x - ox) * s, oy + dy + (y - oy) * s);
        match self {
            Cmd::Line(x1, y1, x2, y2, _, width) => {
                (*x1, *y1) = map(*x1, *y1);
                (*x2, *y2) = map(*x2, *y2);
                *width *= s;
            }
            Cmd::Rect { x, y, w, h, width, radius, .. } => {
                (*x, *y) = map(*x, *y);
                *w *= s;
                *h *= s;
                *width *= s;
                *radius *= s;
            }
            Cmd::Gradient(x, y, w, h, _, _, radius, _) => {
                (*x, *y) = map(*x, *y);
                *w *= s;
                *h *= s;
                *radius *= s;
            }
            Cmd::Circle(x, y, r, _, width, _) => {
                (*x, *y) = map(*x, *y);
                *r *= s;
                *width *= s;
            }
            Cmd::Text { x, y, size, clip, .. } => {
                (*x, *y) = map(*x, *y);
                *size *= s;
                if let Some((clip_x, clip_w)) = clip {
                    *clip_x = map(*clip_x, 0.0).0;
                    *clip_w *= s;
                }
            }
            Cmd::Polygon(points, _) => {
                for point in points {
                    *point = map(point.0, point.1);
                }
            }
            Cmd::Image(_, x, y, w, h, _, radius) => {
                (*x, *y) = map(*x, *y);
                *w *= s;
                *h *= s;
                *radius *= s;
            }
            Cmd::Input { kind, arg, x, y, w, h, live, .. } => {
                (*x, *y) = map(*x, *y);
                *w *= s;
                *h *= s;
                // a stick's range is pixels, a trigger's arg is which side
                if matches!(*kind, 'S' | 'C') {
                    *arg *= s;
                }
                if let Some((lx, ly, lw, lh)) = live {
                    (*lx, *ly) = map(*lx, *ly);
                    *lw *= s;
                    *lh *= s;
                }
            }
            Cmd::Capture { x, y, w, h, .. } => {
                (*x, *y) = map(*x, *y);
                *w *= s;
                *h *= s;
            }
        }
    }
}

/// the recording so far, to hand to `layer_finish` once one plugin has drawn
pub fn layer_start() -> usize {
    RECORDING.with(|r| r.borrow().as_ref().map_or(0, Vec::len))
}

/// everything recorded since `start` is one plugin's. Returns where it was drawn,
/// then moves and scales it by that plugin's saved layout.
pub fn layer_finish(start: usize, layout: crate::plugins::layout::Layout) -> Option<Bounds> {
    RECORDING.with(|r| {
        let mut recording = r.borrow_mut();
        let layer = recording.as_mut()?.get_mut(start..)?;
        let bounds = layer
            .iter()
            .filter_map(Cmd::bounds)
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))?;
        if !layout.is_default() {
            for cmd in layer {
                cmd.place((bounds.0, bounds.1), layout.dx, layout.dy, layout.scale);
            }
        }
        Some(bounds)
    })
}

thread_local! {
    static RECORDING: RefCell<Option<Vec<Cmd>>> = const { RefCell::new(None) };
    /// set while a frame is recorded for the game to draw (Fullscreen compatibility mode)
    static GAME_FRAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// true while the frame being drawn goes to the game, not the overlay window
pub fn game_frame() -> bool {
    GAME_FRAME.with(std::cell::Cell::get)
}

fn record(cmd: Cmd) {
    RECORDING.with(|r| {
        if let Some(cmds) = r.borrow_mut().as_mut() {
            cmds.push(cmd);
        }
    });
}

// Drawing primitives called from the Lua `draw` table. Recorded, then painted
// by frame(). No-ops outside a frame.

pub fn line(x1: f32, y1: f32, x2: f32, y2: f32, color: Rgba, width: f32) {
    record(Cmd::Line(x1, y1, x2, y2, color, width));
}

pub fn rect(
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
    record(Cmd::Rect {
        x,
        y,
        w,
        h,
        fill,
        border,
        width,
        filled,
        radius,
    });
}

#[allow(clippy::too_many_arguments)]
pub fn gradient(x: f32, y: f32, w: f32, h: f32, c1: Rgba, c2: Rgba, radius: f32, angle: f32) {
    record(Cmd::Gradient(x, y, w, h, c1, c2, radius, angle));
}

pub fn circle(x: f32, y: f32, radius: f32, color: Rgba, width: f32, filled: bool) {
    record(Cmd::Circle(x, y, radius, color, width, filled));
}

#[allow(clippy::too_many_arguments)]
pub fn text(
    x: f32,
    y: f32,
    s: &str,
    color: Rgba,
    size: f32,
    halign: &str,
    font: &str,
    bold: bool,
    clip: Option<(f32, f32)>,
) {
    record(Cmd::Text {
        x,
        y,
        s: s.to_owned(),
        color,
        size,
        halign: halign.to_owned(),
        font: font.to_owned(),
        bold,
        clip,
    });
}

pub fn polygon(points: &[(f32, f32)], color: Rgba) {
    if points.len() < 3 {
        return;
    }
    record(Cmd::Polygon(points.to_vec(), color));
}

pub fn image(path: &str, x: f32, y: f32, w: f32, h: f32, opacity: f32, radius: f32) {
    record(Cmd::Image(path.to_owned(), x, y, w, h, opacity, radius));
}

#[allow(clippy::too_many_arguments)]
pub fn input_rect(kind: char, key: &str, arg: f32, (x, y, w, h): (f32, f32, f32, f32), color: Rgba, live: Option<(f32, f32, f32, f32)>) {
    record(Cmd::Input { kind, key: key.to_owned(), arg, x, y, w, h, color, live });
}

pub fn capture_image(
    handle: u64,
    frame: Arc<CapturedFrame>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    opacity: f32,
) {
    record(Cmd::Capture {
        handle,
        serial: frame.serial,
        frame,
        x,
        y,
        w,
        h,
        opacity,
    });
}

/// What `draw_fn` draws, kept rather than painted. `for_game` is what `draw.game_drawn()`
/// reports meanwhile.
pub fn record_layer(size: (u32, u32), for_game: bool, draw_fn: impl FnOnce(f32, f32)) -> Vec<Cmd> {
    GAME_FRAME.with(|g| g.set(for_game));
    let cmds = recorded((0, 0, size.0 as i32, size.1 as i32), draw_fn);
    GAME_FRAME.with(|g| g.set(false));
    cmds
}

/// put commands recorded earlier into the frame being recorded now
pub fn replay(cmds: Vec<Cmd>) {
    for cmd in cmds {
        record(cmd);
    }
}

/// left, top, right, bottom of everything in `cmds`
pub fn bounds(cmds: &[Cmd]) -> Option<Bounds> {
    cmds.iter()
        .filter_map(Cmd::bounds)
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
}

/// the same commands as the OBS page's canvas draws them
pub fn obs_ops(cmds: &[Cmd]) -> Vec<serde_json::Value> {
    use serde_json::json;
    let css = |c: &Rgba| format!("rgba({},{},{},{:.3})", c.0, c.1, c.2, f32::from(c.3) / 255.0);
    cmds.iter()
        .filter_map(|cmd| {
            Some(match cmd {
                Cmd::Line(x1, y1, x2, y2, color, width) => {
                    json!({"op": "line", "x1": x1, "y1": y1, "x2": x2, "y2": y2, "color": css(color), "width": width})
                }
                Cmd::Rect { x, y, w, h, fill, border, width, filled, radius } => {
                    json!({"op": "rect", "x": x, "y": y, "w": w, "h": h, "fill": css(fill), "border": css(border),
                        "width": width, "filled": filled, "radius": radius})
                }
                Cmd::Gradient(x, y, w, h, c1, c2, radius, angle) => {
                    json!({"op": "gradient", "x": x, "y": y, "w": w, "h": h, "c1": css(c1), "c2": css(c2),
                        "radius": radius, "angle": angle})
                }
                Cmd::Circle(x, y, r, color, width, filled) => {
                    json!({"op": "circle", "x": x, "y": y, "r": r, "color": css(color), "width": width, "filled": filled})
                }
                Cmd::Text { x, y, s, color, size, halign, font, bold, clip } => {
                    json!({"op": "text", "x": x, "y": y, "text": s, "color": css(color), "size": size, "halign": halign,
                        "face": crate::patcher::rl_font::face_for(font), "bold": bold, "clip": clip})
                }
                Cmd::Polygon(points, color) => json!({"op": "polygon", "points": points, "color": css(color)}),
                Cmd::Image(path, x, y, w, h, opacity, radius) => {
                    json!({"op": "image", "url": crate::obs::image_url(path)?, "x": x, "y": y, "w": w, "h": h,
                        "opacity": opacity, "radius": radius})
                }
                Cmd::Input { live: Some((x, y, w, h)), color, .. } => {
                    let fill = css(color);
                    json!({"op": "rect", "x": x, "y": y, "w": w, "h": h, "fill": fill, "border": fill,
                        "width": 0, "filled": true, "radius": 0})
                }
                Cmd::Input { live: None, .. } => return None,
                Cmd::Capture { handle, frame, x, y, w, h, opacity, .. } => {
                    json!({"op": "capture", "handle": handle, "url": crate::obs::capture_url(*handle, frame),
                        "x": x, "y": y, "w": w, "h": h, "opacity": opacity, "radius": 0})
                }
            })
        })
        .collect()
}

/// The overlay as the game draws it itself, for exclusive fullscreen where this window
/// can't show: the list `patcher::chat_test`'s `HebnixDraw` takes. Rects (gradients as
/// their first colour), text, lines, images and input rects; the rest has no game equivalent yet.
#[derive(Default)]
struct GameList {
    latest: String,
    sent: Option<String>,
    at: Option<std::time::Instant>,
}

thread_local! {
    static GAME: RefCell<GameList> = RefCell::new(GameList::default());
}

/// Shared by every plugin's overlay. Each record re-reads the whole list in script, so
/// more costs the game frame time.
const GAME_RECORDS: usize = 128;
/// UTF-16 units of text, as the game's Mid counts them.
const GAME_TEXT: usize = 1500;
/// The game's Canvas font is about this tall at scale 1.
const GAME_FONT: f32 = 12.0;
/// At most one list every this long: each one goes through the Stats API socket.
static GAME_INTERVAL_MS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(66);

/// Settings > Plugins: how often a list may go, clamped to 16 to 200 ms.
pub fn set_game_interval(ms: u32) {
    GAME_INTERVAL_MS.store(ms.clamp(16, 200), std::sync::atomic::Ordering::Relaxed);
}

fn game_list(cmds: &[Cmd]) -> String {
    use crate::patcher::chat_test::{DRAW_RECORD, IMAGE_KEY};
    let number = |v: f32| format!("{:06}", (v.round() as i64).clamp(-99_999, 999_999));
    // kind, a to d, colour, e, g, and where in the text its words (c) or its key (f) start
    let mut records: Vec<(char, [f32; 4], Rgba, f32, f32, Option<usize>)> = Vec::new();
    let mut text: Vec<u16> = Vec::new();
    let rect = |records: &mut Vec<_>, x: f32, y: f32, w: f32, h: f32, color: Rgba| records.push(('R', [x, y, w, h], color, 0.0, 0.0, None));
    for cmd in cmds {
        match cmd {
            Cmd::Rect { x, y, w, h, fill, border, width, filled, .. } => {
                if *filled {
                    rect(&mut records, *x, *y, *w, *h, *fill);
                }
                if *width > 0.0 && (!*filled || border != fill) {
                    let b = width.min(*w / 2.0).min(*h / 2.0);
                    rect(&mut records, *x, *y, *w, b, *border);
                    rect(&mut records, *x, *y + *h - b, *w, b, *border);
                    rect(&mut records, *x, *y, b, *h, *border);
                    rect(&mut records, *x + *w - b, *y, b, *h, *border);
                }
            }
            Cmd::Gradient(x, y, w, h, c1, ..) => rect(&mut records, *x, *y, *w, *h, *c1),
            // straight ones are exact as a rect, the game draws the rest as dots
            Cmd::Line(x1, y1, x2, y2, color, width) if x1 == x2 || y1 == y2 => {
                let half = width.max(1.0) / 2.0;
                let (x, y) = (x1.min(*x2) - half, y1.min(*y2) - half);
                rect(&mut records, x, y, (x1 - x2).abs() + 2.0 * half, (y1 - y2).abs() + 2.0 * half, *color);
            }
            Cmd::Line(x1, y1, x2, y2, color, width) => records.push(('L', [*x1, *y1, *x2, *y2], *color, width.max(1.0), 0.0, None)),
            Cmd::Text { x, y, s, color, size, halign, clip, .. } => {
                // the game's JSON parser aborts the process on a character past Latin-1 in the list
                // ("Bad Json escaped char", a CJK or Hangul song title), so those draw as ?
                let mut units: Vec<u16> = s.encode_utf16().map(|unit| if unit > 0xFF { u16::from(b'?') } else { unit }).collect();
                // shortcut: the width is a guess from the size, the game's font isn't measured
                let char_width = size * 0.55;
                let width = units.len() as f32 * char_width;
                let mut x = match halign.as_str() {
                    "center" => x - width / 2.0,
                    "right" => x - width,
                    _ => *x,
                };
                // the game's Canvas can't clip, so a clip window (a marquee, a karaoke fill)
                // keeps only the characters wholly inside it
                if let Some((clip_x, clip_w)) = clip {
                    let first = ((clip_x - x) / char_width).ceil().max(0.0) as usize;
                    let last = (((clip_x + clip_w - x) / char_width).floor().max(0.0) as usize).min(units.len());
                    if first >= last {
                        continue;
                    }
                    units = units[first..last].to_vec();
                    x += first as f32 * char_width;
                }
                if text.len() + units.len() > GAME_TEXT {
                    continue;
                }
                records.push(('T', [x, *y, 0.0, units.len() as f32], *color, size / GAME_FONT, 0.0, Some(text.len())));
                text.extend(units);
            }
            // the key changes with the file, so the game downloads an edited image again
            Cmd::Image(path, x, y, w, h, opacity, _) => {
                let Ok(meta) = std::fs::metadata(path) else { continue };
                let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
                let key = format!("HbxImg{:08x}", crc32fast::hash(format!("{path}|{}|{modified}", meta.len()).as_bytes()));
                let url = crate::preview_server::overlay_url(&key, std::path::Path::new(path));
                if key.len() != IMAGE_KEY || text.len() + key.len() + url.len() > GAME_TEXT {
                    continue;
                }
                let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
                records.push(('I', [*x, *y, *w, *h], Rgba(255, 255, 255, alpha), 0.0, url.len() as f32, Some(text.len())));
                text.extend(key.encode_utf16().chain(url.encode_utf16()));
            }
            // a K record's key name goes in the text, f where it starts and g its length
            Cmd::Input { kind, key, arg, x, y, w, h, color, .. } => {
                let units: Vec<u16> = key.encode_utf16().collect();
                if text.len() + units.len() > GAME_TEXT {
                    continue;
                }
                let (g, at) = if *kind == 'K' { (units.len() as f32, Some(text.len())) } else { (*arg, None) };
                records.push((*kind, [*x, *y, *w, *h], *color, 0.0, g, at));
                text.extend(units);
            }
            _ => {}
        }
    }
    records.truncate(GAME_RECORDS);
    let start = 4 + records.len() * DRAW_RECORD;
    let mut list = format!("{:04}", records.len());
    for (kind, [a, b, mut c, d], Rgba(red, green, blue, alpha), e, g, at) in records {
        let mut f = 0.0;
        match (kind, at) {
            ('I' | 'K', Some(at)) => f = (start + at) as f32,
            (_, Some(at)) => c = (start + at) as f32,
            _ => {}
        }
        let e = (e * 10.0).round().clamp(0.0, 999.0) as u16;
        list.push_str(&format!("{kind}{}{}{}{}{red:03}{green:03}{blue:03}{alpha:03}{e:03}{}{}", number(a), number(b), number(c), number(d), number(f), number(g)));
    }
    list.push_str(&String::from_utf16_lossy(&text));
    if list == "0000" { String::new() } else { list }
}

/// The game drawn list to send now: the latest frame's, or none when `fullscreen` is off.
/// None when the game already has it or one went too recently. Call `game_list_sent` once
/// it went, and `game_list_forget` when the game restarts with nothing.
pub fn game_list_due(fullscreen: bool) -> Option<String> {
    GAME.with(|g| {
        let g = g.borrow();
        let wanted = if fullscreen { g.latest.clone() } else { String::new() };
        let recent = g.at.is_some_and(|at| at.elapsed().as_millis() < u128::from(GAME_INTERVAL_MS.load(std::sync::atomic::Ordering::Relaxed)));
        // never sent counts as unknown: the game can still hold an old Hebnix's list
        (g.sent.as_deref() != Some(wanted.as_str()) && !recent).then_some(wanted)
    })
}

pub fn game_list_sent(list: String) {
    GAME.with(|g| {
        let mut g = g.borrow_mut();
        g.sent = Some(list);
        g.at = Some(std::time::Instant::now());
    });
}

pub fn game_list_forget() {
    GAME.with(|g| g.borrow_mut().sent = None);
}

/// what `draw_fn` draws over `rect`, given the overlay size in pixels
fn recorded(rect: (i32, i32, i32, i32), draw_fn: impl FnOnce(f32, f32)) -> Vec<Cmd> {
    let (left, top, right, bottom) = rect;
    RECORDING.with(|r| *r.borrow_mut() = Some(Vec::new()));
    draw_fn((right - left).max(1) as f32, (bottom - top).max(1) as f32);
    RECORDING.with(|r| r.borrow_mut().take()).unwrap_or_default()
}

/// the overlay window, whichever backend the machine supports
pub enum NativeOverlay {
    /// nothing drawn since the game opened: the graphics device is only made for a frame
    Idle,
    Dcomp(dcomp::DcompOverlay),
    Gdi(gdi::GdiOverlay),
}

/// what was last put on screen, to skip presenting identical frames
#[derive(Default)]
struct Shown {
    rect: Option<(i32, i32, i32, i32)>,
    cmds: Vec<Cmd>,
}

thread_local! {
    static SHOWN: RefCell<Shown> = RefCell::new(Shown::default());
}

impl NativeOverlay {
    pub fn new() -> Self {
        NativeOverlay::Idle
    }

    fn create() -> Self {
        match dcomp::DcompOverlay::new() {
            Ok(o) => {
                tracing::info!("game overlay: DirectComposition backend");
                NativeOverlay::Dcomp(o)
            }
            Err(e) => {
                tracing::warn!("DirectComposition overlay unavailable ({e}); using GDI fallback");
                NativeOverlay::Gdi(gdi::GdiOverlay::new())
            }
        }
    }

    /// position over rect, let draw_fn record, then paint and present only if
    /// the frame changed. nothing drawn hides the window. draw_fn gets the
    /// overlay size in pixels.
    pub fn frame(&mut self, rect: (i32, i32, i32, i32), draw_fn: impl FnOnce(f32, f32)) {
        let cmds = recorded(rect, draw_fn);
        if cmds.is_empty() {
            self.hide();
            return;
        }

        let unchanged = SHOWN.with(|s| {
            let s = s.borrow();
            s.rect == Some(rect) && s.cmds == cmds && !cmds.iter().any(Cmd::animates)
        });
        // the monitor thread can hide the window behind our back, so a frame
        // that didn't change still has to go up if the window isn't showing
        if unchanged && self.is_visible() {
            return;
        }

        if matches!(self, NativeOverlay::Idle) {
            *self = Self::create();
        }

        let mut complete = true;
        let mut paint = |canvas: Canvas| {
            for cmd in &cmds {
                complete &= cmd.paint(&canvas);
            }
        };
        match self {
            NativeOverlay::Idle => {}
            NativeOverlay::Dcomp(o) => o.frame(rect, |canvas, _, _| paint(Canvas::D2d(canvas))),
            NativeOverlay::Gdi(o) => o.frame(rect, |hdc, _, _| paint(Canvas::Gdi(hdc))),
        }
        // a picture still loading (half-downloaded avatar) gets retried next tick
        let shown = if complete {
            Shown {
                rect: Some(rect),
                cmds,
            }
        } else {
            Shown::default()
        };
        SHOWN.with(|s| *s.borrow_mut() = shown);
    }

    /// Exclusive fullscreen with Fullscreen compatibility mode: the window can't show over
    /// the game, so the frame is only recorded for the game to draw, never painted.
    pub fn frame_for_game(&mut self, rect: (i32, i32, i32, i32), draw_fn: impl FnOnce(f32, f32)) {
        GAME_FRAME.with(|g| g.set(true));
        let cmds = recorded(rect, draw_fn);
        GAME_FRAME.with(|g| g.set(false));
        if self.is_visible() {
            self.hide();
        }
        GAME.with(|g| g.borrow_mut().latest = game_list(&cmds));
    }

    fn is_visible(&self) -> bool {
        match self {
            NativeOverlay::Idle => false,
            NativeOverlay::Dcomp(o) => o.is_visible(),
            NativeOverlay::Gdi(o) => o.is_visible(),
        }
    }

    /// hide, and give the window and its graphics device back until the next frame
    pub fn release(&mut self) {
        self.hide();
        *self = NativeOverlay::Idle;
    }

    pub fn hide(&mut self) {
        match self {
            NativeOverlay::Idle => {}
            NativeOverlay::Dcomp(o) => o.hide(),
            NativeOverlay::Gdi(o) => o.hide(),
        }
        // force a repaint next time it shows
        SHOWN.with(|s| *s.borrow_mut() = Shown::default());
        GAME.with(|g| g.borrow_mut().latest.clear());
    }
}
