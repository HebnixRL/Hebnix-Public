#![cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
//! Native file and folder pickers that keep the window responsive.
//!
//! `rfd::FileDialog`'s blocking calls wait on the thread that draws the window.
//! On Linux the picker is a separate portal window, so while it is open Hebnix
//! stops answering the compositor and gets flagged as "not responding". On
//! Windows the dialog's modal loop runs inside winit's event handler, where
//! winit keeps re-posting `WM_PAINT` for the main window; that starves the
//! dialog's `WM_TIMER`s, so shell folders that fill their view on a timer
//! (Downloads, for one) sit on "Loading..." forever. Here the picker runs on
//! its own thread instead, and the caller asks again later:
//!
//! - A modern page action (`send_manage`) runs inside [`replaying`]. The first
//!   call opens the picker and returns `None`; once a path is chosen the same
//!   action is sent again, and that call returns the path.
//! - An egui button checks [`ready`] every frame next to its click, so the code
//!   under the button runs again once the picker has an answer.
//!
//! On other platforms (macOS panels must stay on the main thread) the picker
//! still runs in place and the path comes back from the first call.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// An answer nobody collected within this long is dropped, so a later click
/// opens a new picker rather than reusing an old path.
const STALE: Duration = Duration::from_secs(10);

enum Slot {
    Open,
    Done(Vec<PathBuf>, Instant),
}

static SLOTS: Mutex<Option<HashMap<String, Slot>>> = Mutex::new(None);
static REPLAYS: Mutex<Vec<serde_json::Value>> = Mutex::new(Vec::new());
static CONTEXT: std::sync::OnceLock<eframe::egui::Context> = std::sync::OnceLock::new();

thread_local! {
    static REPLAY: std::cell::RefCell<Option<serde_json::Value>> = const { std::cell::RefCell::new(None) };
}

#[derive(Clone, Copy)]
enum Kind {
    File,
    Files,
    Folder,
}

/// Remembers the context so a finished picker can wake the UI.
pub fn set_context(ctx: &eframe::egui::Context) {
    let _ = CONTEXT.set(ctx.clone());
}

/// Runs `f` as the handler of modern page action `message`, so a picker opened
/// inside it sends `message` again once it has a path.
pub fn replaying<T>(message: &serde_json::Value, f: impl FnOnce() -> T) -> T {
    let previous = REPLAY.with(|slot| slot.replace(Some(message.clone())));
    let result = f();
    REPLAY.with(|slot| *slot.borrow_mut() = previous);
    result
}

/// Page actions whose picker has finished, to be sent again.
pub fn take_replays() -> Vec<serde_json::Value> {
    std::mem::take(&mut *REPLAYS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Whether the picker under `key` has an answer waiting. Egui buttons check this
/// beside their click so the code under them runs again to collect it.
pub fn ready(key: &str) -> bool {
    let slots = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    matches!(slots.as_ref().and_then(|slots| slots.get(key)), Some(Slot::Done(_, at)) if at.elapsed() < STALE)
}

pub fn file(key: &str, dialog: rfd::FileDialog) -> Option<PathBuf> {
    pick(key, dialog, Kind::File).and_then(|paths| paths.into_iter().next())
}

/// Several files at once. None until the picker has an answer.
pub fn files(key: &str, dialog: rfd::FileDialog) -> Option<Vec<PathBuf>> {
    pick(key, dialog, Kind::Files)
}

pub fn folder(key: &str, dialog: rfd::FileDialog) -> Option<PathBuf> {
    pick(key, dialog, Kind::Folder).and_then(|paths| paths.into_iter().next())
}

fn show(dialog: rfd::FileDialog, kind: Kind) -> Option<Vec<PathBuf>> {
    let dialog = crate::winutil::parent_file_dialog(dialog);
    match kind {
        Kind::File => dialog.pick_file().map(|path| vec![path]),
        Kind::Files => dialog.pick_files(),
        Kind::Folder => dialog.pick_folder().map(|path| vec![path]),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn pick(key: &str, dialog: rfd::FileDialog, kind: Kind) -> Option<Vec<PathBuf>> {
    let _ = key;
    show(dialog, kind)
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn pick(key: &str, dialog: rfd::FileDialog, kind: Kind) -> Option<Vec<PathBuf>> {
    let mut guard = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    let slots = guard.get_or_insert_with(HashMap::new);
    match slots.remove(key) {
        Some(Slot::Done(paths, at)) if at.elapsed() < STALE => return Some(paths),
        Some(Slot::Open) => {
            // one picker per button; a second click while it is open does nothing
            slots.insert(key.to_string(), Slot::Open);
            return None;
        }
        _ => {}
    }
    slots.insert(key.to_string(), Slot::Open);
    drop(guard);
    let key = key.to_string();
    let replay = REPLAY.with(|slot| slot.borrow().clone());
    std::thread::spawn(move || {
        let picked = show(dialog, kind).filter(|paths| !paths.is_empty());
        let mut guard = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
        let slots = guard.get_or_insert_with(HashMap::new);
        match picked {
            Some(paths) => {
                slots.insert(key, Slot::Done(paths, Instant::now()));
                drop(guard);
                if let Some(message) = replay {
                    REPLAYS.lock().unwrap_or_else(|e| e.into_inner()).push(message);
                }
            }
            // cancelled: nothing to collect, nothing to send again
            None => {
                slots.remove(&key);
            }
        }
        if let Some(ctx) = CONTEXT.get() {
            ctx.request_repaint();
        }
    });
    None
}
