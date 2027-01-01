//! The plugin overlay as the game draws it itself (Fullscreen compatibility mode and
//! Prioritize game-drawn overlays), for Linux: the list `patcher::chat_test`'s
//! `HebnixDraw` takes. Some compositors and drivers won't show the layer-shell or X11
//! overlay over Rocket League, but the game always shows what it draws.
//!
//! The encoding matches `native::game_list` on Windows. Rects (gradients as their first
//! colour), text, lines, images and input rects; circles and polygons have no game
//! equivalent yet.

use std::cell::RefCell;

use super::Rgba;

/// one draw call, as much of it as the game can draw
pub(super) enum GameCmd {
    Rect { x: f32, y: f32, w: f32, h: f32, fill: Rgba, border: Rgba, width: f32, filled: bool },
    Gradient(f32, f32, f32, f32, Rgba),
    Line(f32, f32, f32, f32, Rgba, f32),
    Text { x: f32, y: f32, s: String, color: Rgba, size: f32, halign: String, clip: Option<(f32, f32)> },
    Image(String, f32, f32, f32, f32, f32),
    Input { kind: char, key: String, arg: f32, x: f32, y: f32, w: f32, h: f32, color: Rgba },
}

thread_local! {
    /// Some while `NativeOverlay::frame_for_game` records a frame
    static RECORDING: RefCell<Option<Vec<GameCmd>>> = const { RefCell::new(None) };
    static GAME: RefCell<GameList> = RefCell::new(GameList::default());
}

#[derive(Default)]
struct GameList {
    latest: String,
    sent: Option<String>,
    at: Option<std::time::Instant>,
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

/// keep `cmd` if a game frame is being recorded
pub(super) fn record(cmd: impl FnOnce() -> GameCmd) {
    RECORDING.with(|r| {
        if let Some(cmds) = r.borrow_mut().as_mut() {
            cmds.push(cmd());
        }
    });
}

pub(super) fn recording() -> bool {
    RECORDING.with(|r| r.borrow().is_some())
}

/// what `draw_fn` draws, given the game's size, becomes the list for the game
pub(super) fn record_frame(width: f32, height: f32, draw_fn: impl FnOnce(f32, f32)) {
    RECORDING.with(|r| *r.borrow_mut() = Some(Vec::new()));
    draw_fn(width, height);
    let cmds = RECORDING.with(|r| r.borrow_mut().take()).unwrap_or_default();
    GAME.with(|g| g.borrow_mut().latest = build(&cmds));
}

pub(super) fn clear_latest() {
    GAME.with(|g| g.borrow_mut().latest.clear());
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

fn build(cmds: &[GameCmd]) -> String {
    use crate::patcher::chat_test::{DRAW_RECORD, IMAGE_KEY};
    let number = |v: f32| format!("{:06}", (v.round() as i64).clamp(-99_999, 999_999));
    // kind, a to d, colour, e, g, and where in the text its words (c) or its key (f) start
    let mut records: Vec<(char, [f32; 4], Rgba, f32, f32, Option<usize>)> = Vec::new();
    let mut text: Vec<u16> = Vec::new();
    let rect = |records: &mut Vec<_>, x: f32, y: f32, w: f32, h: f32, color: Rgba| records.push(('R', [x, y, w, h], color, 0.0, 0.0, None));
    for cmd in cmds {
        match cmd {
            GameCmd::Rect { x, y, w, h, fill, border, width, filled } => {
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
            GameCmd::Gradient(x, y, w, h, c1) => rect(&mut records, *x, *y, *w, *h, *c1),
            // straight ones are exact as a rect, the game draws the rest as dots
            GameCmd::Line(x1, y1, x2, y2, color, width) if x1 == x2 || y1 == y2 => {
                let half = width.max(1.0) / 2.0;
                let (x, y) = (x1.min(*x2) - half, y1.min(*y2) - half);
                rect(&mut records, x, y, (x1 - x2).abs() + 2.0 * half, (y1 - y2).abs() + 2.0 * half, *color);
            }
            GameCmd::Line(x1, y1, x2, y2, color, width) => records.push(('L', [*x1, *y1, *x2, *y2], *color, width.max(1.0), 0.0, None)),
            GameCmd::Text { x, y, s, color, size, halign, clip } => {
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
            GameCmd::Image(path, x, y, w, h, opacity) => {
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
            GameCmd::Input { kind, key, arg, x, y, w, h, color } => {
                let units: Vec<u16> = key.encode_utf16().collect();
                if text.len() + units.len() > GAME_TEXT {
                    continue;
                }
                let (g, at) = if *kind == 'K' { (units.len() as f32, Some(text.len())) } else { (*arg, None) };
                records.push((*kind, [*x, *y, *w, *h], *color, 0.0, g, at));
                text.extend(units);
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_only_while_recording() {
        record(|| GameCmd::Gradient(0.0, 0.0, 1.0, 1.0, Rgba(1, 2, 3, 4)));
        assert!(!recording());
        record_frame(1920.0, 1080.0, |w, h| {
            assert_eq!((w, h), (1920.0, 1080.0));
            assert!(recording());
            record(|| GameCmd::Rect { x: 10.0, y: 20.0, w: 30.0, h: 40.0, fill: Rgba(255, 0, 0, 128), border: Rgba(255, 0, 0, 128), width: 0.0, filled: true });
            record(|| GameCmd::Text { x: 5.0, y: 6.0, s: "Hi".into(), color: Rgba(0, 0, 0, 255), size: 24.0, halign: "left".into(), clip: None });
        });
        assert!(!recording());
        let list = GAME.with(|g| g.borrow().latest.clone());
        let header = 4 + 2 * crate::patcher::chat_test::DRAW_RECORD;
        assert_eq!(&list[..4], "0002");
        assert_eq!(list.len(), header + 2);
        assert!(list[4..].starts_with("R000010000020000030000040255000000128000000000000000"));
        assert_eq!(&list[header..], "Hi");
        // sent once, then not again until it changes
        assert_eq!(game_list_due(true).as_deref(), Some(list.as_str()));
        game_list_sent(list);
        assert_eq!(game_list_due(true), None);
        clear_latest();
    }
}
