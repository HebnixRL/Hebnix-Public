//! Bagged Suspension's toggle and its key binding. The live hooks don't see
//! keyboard presses, and see nothing in menus, so Hebnix reads the bound key or
//! controller button itself and writes whether the car is bagged.
use super::*;
use crate::forfeit_command::{KEYS, PAD_BUTTONS};
use hebnix_sdk::input;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Whether the toggle is on; `Bagged::encode` writes it for the game.
pub(super) static ACTIVE: AtomicBool = AtomicBool::new(false);
static CAPTURING: AtomicBool = AtomicBool::new(false);
static GAME: Mutex<Option<PathBuf>> = Mutex::new(None);

pub(super) fn listen(cooked: &Path) {
    *GAME.lock().unwrap_or_else(|e| e.into_inner()) = Some(cooked.to_path_buf());
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| { std::thread::spawn(run); });
}

fn current() -> Option<Bagged> {
    SETTINGS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|s| s.bagged.clone())
}

/// Change the saved settings and rewrite the file the game reads.
fn publish(change: impl FnOnce(&mut Settings)) {
    let Some(cooked) = GAME.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return };
    let _write = SETTINGS_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let mut settings = values();
    change(&mut settings);
    if let Err(error) = write_settings(&cooked, settings) {
        tracing::warn!("Bagged suspension: {error}");
    }
}

fn held(bag: &Bagged) -> bool {
    let key = input::rl_keys::from_rl(&bag.key).is_some_and(|key| input::is_key_pressed(&key));
    if key { return true; }
    let Some((_, icon)) = PAD_BUTTONS.iter().find(|(name, _)| *name == bag.pad) else { return false };
    input::get_dinput_inputs().iter().any(|held| held == icon)
        || input::dinput_name_to_xinput_mask(icon).is_some_and(|mask| {
            (0..4).any(|i| input::get_xinput_state(i).is_some_and(|pad| pad.is_pressed(mask)))
        })
}

fn run() {
    // A file left bagged by an earlier run would not match the toggle.
    if current().is_some_and(|bag| bag.enabled) { publish(|_| {}); }
    let mut down = true;
    loop {
        let bag = current().filter(|bag| bag.enabled && hebnix_sdk::process::is_rocket_league_running());
        let Some(bag) = bag else {
            // A new game starts at normal height.
            if ACTIVE.swap(false, Ordering::Relaxed) { publish(|_| {}); }
            down = true;
            std::thread::sleep(Duration::from_millis(500));
            continue;
        };
        std::thread::sleep(Duration::from_millis(15));
        if CAPTURING.load(Ordering::Relaxed) { down = true; continue; }
        let now = held(&bag);
        if now && !down && hebnix_sdk::process::is_rocket_league_focused() {
            ACTIVE.fetch_xor(true, Ordering::Relaxed);
            publish(|_| {});
        }
        down = now;
    }
}

/// Whether "Set key" is waiting for a press.
pub fn bag_capturing() -> bool { CAPTURING.load(Ordering::Relaxed) }

/// Bind the next key or controller button pressed. Escape, a key the game has no
/// name for, or six seconds of nothing keep the old binding.
pub fn bag_capture_start(ctx: &eframe::egui::Context) {
    if CAPTURING.swap(true, Ordering::Relaxed) { return; }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let bind = input::detect_any_hotkey(Some(Duration::from_secs(6))).and_then(|bind| {
            if bind.is_controller {
                let icon = crate::gamepad_icons::dinput_name_for(&bind)?;
                let (name, _) = PAD_BUTTONS.iter().find(|(_, item)| *item == icon)?;
                Some((String::new(), (*name).to_owned()))
            } else {
                if matches!(bind.hotkey.as_str(), "esc" | "escape") { return None; }
                let key = input::rl_keys::to_rl(&bind.hotkey).filter(|key| KEYS.contains(&key.as_str()))?;
                Some((key, String::new()))
            }
        });
        if let Some((key, pad)) = bind {
            publish(|settings| { settings.bagged.key = key; settings.bagged.pad = pad; });
        }
        CAPTURING.store(false, Ordering::Relaxed);
        ctx.request_repaint();
    });
}

pub fn bag_clear_binding() {
    publish(|settings| { settings.bagged.key.clear(); settings.bagged.pad.clear(); });
}
