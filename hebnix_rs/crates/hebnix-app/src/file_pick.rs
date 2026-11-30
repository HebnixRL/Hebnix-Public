#![cfg_attr(not(target_os = "linux"), allow(dead_code))]
//! Native file and folder pickers that keep the window responsive.
//!
//! `rfd::FileDialog`'s blocking calls wait on the thread that draws the window.
//! On Linux the picker is a separate portal window, so while it is open Hebnix
//! stops answering the compositor and gets flagged as "not responding". Here the
//! picker runs on its own thread instead, and the caller asks again later:
//!
//! - A modern page action (`send_manage`) runs inside [`replaying`]. The first
//!   call opens the picker and returns `None`; once a path is chosen the same
//!   action is sent again, and that call returns the path.
//! - An egui button checks [`ready`] every frame next to its click, so the code
//!   under the button runs again once the picker has an answer.
//!
//! Only Linux needs this: Windows dialogs keep the window responsive on their
//! own, so there (and on other platforms) the picker still runs in place and the
//! path comes back from the first call.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// An answer nobody collected within this long is dropped, so a later click
/// opens a new picker rather than reusing an old path.
#[cfg(target_os = "linux")]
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
    matches!(slots.as_ref().and_then(|slots| slots.get(key)), Some(Slot::Done(..)))
}

pub fn file(key: &str, dialog: rfd::FileDialog) -> Option<PathBuf> {
    pick(key, dialog, Kind::File).and_then(|paths| paths.into_iter().next())
}

pub fn folder(key: &str, dialog: rfd::FileDialog) -> Option<PathBuf> {
    pick(key, dialog, Kind::Folder).and_then(|paths| paths.into_iter().next())
}

fn show(dialog: rfd::FileDialog, kind: Kind) -> Option<Vec<PathBuf>> {
    let dialog = crate::winutil::parent_file_dialog(dialog);
    match kind {
        Kind::File => dialog.pick_file().map(|path| vec![path]),
        Kind::Folder => dialog.pick_folder().map(|path| vec![path]),
    }
}

#[cfg(not(target_os = "linux"))]
fn pick(key: &str, dialog: rfd::FileDialog, kind: Kind) -> Option<Vec<PathBuf>> {
    let _ = key;
    show(dialog, kind)
}

#[cfg(target_os = "linux")]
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn finish(key: &str, path: &str, at: Instant) {
        SLOTS.lock().unwrap().get_or_insert_with(HashMap::new).insert(key.into(), Slot::Done(vec![path.into()], at));
    }

    #[test]
    fn a_finished_pick_is_collected_once() {
        finish("test:once", "/a", Instant::now());
        assert!(ready("test:once"));
        assert_eq!(file("test:once", rfd::FileDialog::new()), Some(PathBuf::from("/a")));
        assert!(!ready("test:once"));
    }

    #[test]
    fn replaying_restores_the_outer_message() {
        let outer = serde_json::json!({"type": "outer"});
        let inner = serde_json::json!({"type": "inner"});
        replaying(&outer, || {
            replaying(&inner, || assert_eq!(REPLAY.with(|s| s.borrow().clone()), Some(inner.clone())));
            assert_eq!(REPLAY.with(|s| s.borrow().clone()), Some(outer.clone()));
        });
        assert_eq!(REPLAY.with(|s| s.borrow().clone()), None);
    }

    #[test]
    fn an_open_picker_is_not_opened_twice() {
        SLOTS.lock().unwrap().get_or_insert_with(HashMap::new).insert("test:open".into(), Slot::Open);
        assert_eq!(file("test:open", rfd::FileDialog::new()), None);
        assert!(!ready("test:open"));
        assert!(matches!(SLOTS.lock().unwrap().as_ref().unwrap().get("test:open"), Some(Slot::Open)));
    }
}
