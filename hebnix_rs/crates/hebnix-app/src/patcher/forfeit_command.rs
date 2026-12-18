//! Forfeit command. Rocket League's forfeit button runs
//! GFxShell_TA.VoteToForfeit, which is
//!
//!     PRI_TA(Player.Actor.PlayerReplicationInfo).ServerVoteToForfeit();
//!
//! Hebnix runs a copy of that statement as a block of the dispatcher
//! (dispatcher.rs) and adds a key action for it (actions.rs), so a key bound to
//! that action starts the vote. Builds before the dispatcher rewrote
//! PlayerController_TA.ShowControllerApplet instead (and, before that,
//! TargetSelectNext); their payload is in Backups/ForfeitCommand and is put back.
use super::script_patch::Script;
use super::upk_package::UpkPackage;
use super::{actions, backup_guard, dispatcher, game_path};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const PACKAGE: &str = "TAGame.upk";
/// The function builds before the dispatcher rewrote.
const LEGACY_DONOR: &str = "PlayerController_TA.ShowControllerApplet";
/// Where builds before the key action fix put the command, renamed.
const LEGACY_COMMAND: &str = "PlayerController_TA.Forfeit";
const PRI_CLASS: &str = "PRI_TA";
const PRI_VARIABLE: &str = "Engine.Controller.PlayerReplicationInfo";
const VOTE: &str = "PRI_TA.ServerVoteToForfeit";
const LOG_MARKER: &str = "HBXFORFEIT";
/// The key action slot (see actions.rs), also the dispatcher block id.
const SLOT: u32 = 1;
/// An export entry is class, super, outer, then the name.
const NAME_FIELD: usize = 12;

/// `PRI_TA(PlayerReplicationInfo).ServerVoteToForfeit()`, in the shape of
/// GFxShell_TA.VoteToForfeit: Context, no fail flag, a cast of the instance
/// variable, skip size of the call, no return property, the final-function call.
fn body(pri_class: i32, pri_variable: i32, vote: i32) -> Script {
    let mut call = Script::new();
    call.raw(&[0x1c]).object(vote).raw(&[0x16]);
    let mut out = Script::new();
    // LogInternal("HBXFORFEIT"), a ScriptLog line that shows the command ran.
    out.raw(&[0xe7, 0x1f]).raw(LOG_MARKER.as_bytes()).raw(&[0x00, 0x48, 0x48, 0x16]);
    out.raw(&[0x5e, 0x19, 0x00, 0x2e]).object(pri_class).raw(&[0x01]).object(pri_variable);
    out.raw(&(call.mem_size() as u16).to_le_bytes());
    out.object(0).raw(&[0x00]).append(&call);
    out
}

fn object(upk: &UpkPackage, path: &str) -> Result<i32, String> {
    upk.find_object(path).ok_or_else(|| format!("{path} was not found"))
}

fn payload(upk: &UpkPackage, index: usize) -> Vec<u8> {
    let export = &upk.exports[index];
    upk.image[export.serial_offset..export.serial_offset + export.serial_size].to_vec()
}

/// The old donor's payload carries the log marker only once it is rewritten.
fn legacy_donor_rewritten(upk: &UpkPackage) -> bool {
    upk.find_object(LEGACY_DONOR).is_some_and(|index| {
        let marker = LOG_MARKER.as_bytes();
        payload(upk, index as usize - 1).windows(marker.len()).any(|w| w == marker)
    })
}

/// The command is whole once its block and key action exist and no old
/// rewrite is left.
fn is_patched(upk: &UpkPackage) -> bool {
    dispatcher::has(upk, SLOT as u8) && actions::has(upk, SLOT) && !legacy_donor_rewritten(upk)
}

/// Add the dispatcher block and the key action that runs it.
pub fn apply(upk: &mut UpkPackage, backups: &Path, build: &str) -> Result<(), String> {
    let script = live_body(upk)?;
    dispatcher::install(upk, backups, build, SLOT as u8, &script, &[])?;
    actions::remove(upk, SLOT)?;
    actions::add(upk, SLOT, &format!("{} {SLOT}", dispatcher::COMMAND))
}
pub(super) fn live_body(upk: &UpkPackage) -> Result<Script, String> {
    Ok(body(object(upk, PRI_CLASS)?, object(upk, PRI_VARIABLE)?, object(upk, VOTE)?))
}

/// The Action name TAInput.ini binds the key to.
pub fn action() -> String {
    actions::action_name(SLOT)
}

/// Undo what earlier builds did: the command lived in TargetSelectNext,
/// renamed Forfeit, and after that in ShowControllerApplet. Put the saved
/// payload (and name) back.
fn undo_legacy(upk: &mut UpkPackage, saved: &Saved) -> Result<(), String> {
    if let Some(index) = upk.find_object(LEGACY_COMMAND) {
        let index = index as usize - 1;
        restore_original(upk, index, &saved.original)?;
        rename(upk, index, saved.name_index, saved.instance)?;
    }
    if legacy_donor_rewritten(upk) {
        let donor = object(upk, LEGACY_DONOR)? as usize - 1;
        restore_original(upk, donor, &saved.original)?;
    }
    Ok(())
}

fn restore_original(upk: &mut UpkPackage, index: usize, original: &[u8]) -> Result<(), String> {
    let export = &upk.exports[index];
    if !super::script_patch::same_function(&upk.image[export.serial_offset..export.serial_offset + export.serial_size], original) {
        return Err("The saved copy of the forfeit function doesn't fit this game version. Verify the game files.".into());
    }
    upk.replace_export_payload(index, original)
}

fn rename(upk: &mut UpkPackage, export: usize, name_index: usize, instance: i32) -> Result<(), String> {
    let mut field = (name_index as i32).to_le_bytes().to_vec();
    // The reader stores the file's instance number minus one.
    field.extend_from_slice(&(instance + 1).to_le_bytes());
    upk.patch(upk.exports[export].entry_offset + NAME_FIELD, &field)?;
    upk.exports[export].object_name.name_index = name_index;
    upk.exports[export].object_name.instance = instance;
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Saved {
    build: String,
    /// What an earlier build rewrote, before its patch. Empty from the
    /// dispatcher on, which keeps its own backup.
    original: Vec<u8>,
    /// Only set by builds before the key action fix, which renamed the donor.
    #[serde(default)]
    name_index: usize,
    #[serde(default)]
    instance: i32,
}

fn saved_path(backups: &Path) -> PathBuf {
    backups.join("ForfeitCommand").join("state.json")
}

fn read_saved(backups: &Path) -> Option<Saved> {
    serde_json::from_slice(&std::fs::read(saved_path(backups)).ok()?).ok()
}

pub fn enabled(backups: &Path) -> bool {
    if super::live_cosmetics::managed() { return super::live_cosmetics::mod_enabled("forfeit"); }
    read_saved(backups).is_some()
}

fn ensure_closed() -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() {
        Err("Close Rocket League before changing the forfeit command.".into())
    } else {
        Ok(())
    }
}

/// Write `upk` over the live package after proving the staged copy loads and
/// has (or lacks) the command.
fn install(cooked: &Path, live: &Path, upk: &UpkPackage, patched: bool) -> Result<(), String> {
    let temp = cooked.join("TAGame.upk.forfeit.tmp");
    upk.save_fast(&temp)?;
    let check = UpkPackage::load(&temp).map(|saved| is_patched(&saved));
    if check != Ok(patched) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("Staged {PACKAGE} failed validation: {check:?}"));
    }
    let copied = std::fs::copy(&temp, live);
    let _ = std::fs::remove_file(&temp);
    copied.map(|_| ()).map_err(|e| format!("Could not write {PACKAGE}: {e}"))
}

/// Turn the command on.
pub fn enable(cooked: &Path, backups: &Path) -> Result<(), String> {
    ensure_closed()?;
    backup_guard::claim_if_empty(cooked, backups)?;
    let live = game_path::resolve(cooked, PACKAGE);
    let mut upk = UpkPackage::load(&live)?;
    if let Some(old) = read_saved(backups) {
        undo_legacy(&mut upk, &old)?;
    }
    let build = backup_guard::build_id(cooked)?;
    if !is_patched(&upk) {
        apply(&mut upk, backups, &build)?;
        install(cooked, &live, &upk, true)?;
    }
    let saved = Saved { build, original: Vec::new(), name_index: 0, instance: 0 };
    let path = saved_path(backups);
    std::fs::create_dir_all(path.parent().unwrap_or(backups)).map_err(|e| e.to_string())?;
    std::fs::write(path, serde_json::to_vec(&saved).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

/// Turn the command off.
pub fn restore(cooked: &Path, backups: &Path) -> Result<(), String> {
    let Some(saved) = read_saved(backups) else {
        return Ok(());
    };
    ensure_closed()?;
    let live = game_path::resolve(cooked, PACKAGE);
    let mut upk = UpkPackage::load(&live)?;
    let touched = upk.find_object(LEGACY_COMMAND).is_some()
        || legacy_donor_rewritten(&upk)
        || actions::has(&upk, SLOT)
        || dispatcher::has(&upk, SLOT as u8);
    if touched {
        undo_legacy(&mut upk, &saved)?;
        actions::remove(&mut upk, SLOT)?;
        dispatcher::remove(&mut upk, backups, SLOT as u8)?;
        install(cooked, &live, &upk, false)?;
    }
    let _ = std::fs::remove_dir_all(backups.join("ForfeitCommand"));
    Ok(())
}

/// Put the command back after another feature rewrote TAGame.upk from a backup.
pub fn reapply(cooked: &Path, backups: &Path) -> Result<(), String> {
    if !enabled(backups) {
        return Ok(());
    }
    let live = game_path::resolve(cooked, PACKAGE);
    let mut upk = UpkPackage::load(&live)?;
    if is_patched(&upk) {
        return Ok(());
    }
    ensure_closed()?;
    if let Some(saved) = read_saved(backups) {
        undo_legacy(&mut upk, &saved)?;
    }
    apply(&mut upk, backups, &backup_guard::build_id(cooked)?)?;
    install(cooked, &live, &upk, true)
}

/// Keys the page offers, by Rocket League's names. Not Escape, Tab, Enter, Space, Backspace,
/// F1, F10 or the left and right mouse buttons, which the game or the menus already use.
pub const KEYS: [&str; 92] = [
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
    "Zero", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine",
    "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F11", "F12", "Home", "End", "Insert", "Delete", "PageUp", "PageDown",
    "Up", "Down", "Left", "Right",
    "LeftShift", "RightShift", "LeftControl", "RightControl", "LeftAlt", "RightAlt", "CapsLock",
    "NumPadZero", "NumPadOne", "NumPadTwo", "NumPadThree", "NumPadFour", "NumPadFive", "NumPadSix", "NumPadSeven", "NumPadEight", "NumPadNine",
    "Multiply", "Add", "Subtract", "Decimal", "Divide",
    "Semicolon", "Equals", "Comma", "Underscore", "Period", "Slash", "Tilde", "LeftBracket", "Backslash", "RightBracket", "Quote",
    "MiddleMouseButton", "ThumbMouseButton", "ThumbMouseButton2",
];
pub const DEFAULT_KEY: &str = "J";
/// The binding goes next to ReadyUp, a PlayerController_TA exec function bound
/// the same way, in every control preset that has it.
const NEIGHBOUR: &str = "Action=\"ReadyUp\"";
/// Actions earlier builds bound: the donor's own action, then one the game has no command for.
pub const LEGACY: [&str; 2] = ["ShowControllerApplet", "Forfeit"];

/// Controller buttons a command can be bound to: (Rocket League's XboxTypeS_ name, dinput icon name).
pub const PAD_BUTTONS: [(&str, &str); 16] = [
    ("A", "south"), ("B", "east"), ("X", "west"), ("Y", "north"),
    ("LeftShoulder", "l1"), ("RightShoulder", "r1"), ("LeftTrigger", "l2"), ("RightTrigger", "r2"),
    ("LeftThumbStick", "l3"), ("RightThumbStick", "r3"), ("Back", "select"), ("Start", "start"),
    ("DPad_Up", "dpad_up"), ("DPad_Down", "dpad_down"), ("DPad_Left", "dpad_left"), ("DPad_Right", "dpad_right"),
];

/// `ini` with the command bound to `key` and the controller button `pad`, or
/// without each one that is None.
fn with_binding(ini: &str, action: &str, legacy: &[&str], key: Option<&str>, pad: Option<&str>) -> String {
    let tag = format!("Action=\"{action}\"");
    let nl = if ini.contains("
") { "
" } else { "
" };
    let mut out = Vec::new();
    let mut added = false;
    // the controller presets list the same action under both of these
    let mut pad_added = [false; 2];
    for line in ini.lines() {
        if line.trim_start().starts_with('[') {
            added = false;
            pad_added = [false; 2];
        }
        if line.contains(&tag) || legacy.iter().any(|old| line.contains(&format!("Action=\"{old}\""))) {
            continue;
        }
        out.push(line.to_string());
        if let Some(key) = key.filter(|_| !added && line.trim_start().starts_with("PCBindings") && line.contains(NEIGHBOUR)) {
            out.push(format!("PCBindings=( {tag}, Key=\"{key}\" )"));
            added = true;
        }
        for (done, prefix) in pad_added.iter_mut().zip(["GamepadBindings", "SteamInputBindings"]) {
            if let Some(pad) = pad.filter(|_| !*done && line.trim_start().starts_with(prefix) && line.contains(NEIGHBOUR)) {
                out.push(format!("{prefix}=( {tag}, Key=\"XboxTypeS_{pad}\" )"));
                *done = true;
            }
        }
    }
    let mut text = out.join(nl);
    if ini.ends_with('\n') {
        text.push_str(nl);
    }
    text
}

/// Remove the key binding.
pub fn unbind() -> Result<(), String> {
    set_binding(&action(), &LEGACY, None, None)
}

/// Bind the command to `key` and the controller button `pad` in TAInput.ini; None unbinds each.
pub fn set_binding(action: &str, legacy: &[&str], key: Option<&str>, pad: Option<&str>) -> Result<(), String> {
    let path = hebnix_sdk::utils::paths::documents_dir()
        .map(|d| d.join("My Games/Rocket League/TAGame/Config/TAInput.ini"))
        .ok_or("Could not find the Documents folder")?;
    let Ok(ini) = std::fs::read_to_string(&path) else {
        return Ok(());
    };
    let updated = with_binding(&ini, action, legacy, key, pad);
    if updated == ini {
        return Ok(());
    }
    std::fs::write(&path, updated).map_err(|e| format!("Could not write TAInput.ini: {e}"))
}

/// What a picker waits for: a controller button or a keyboard key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Capture { Pad, Key }

impl Capture {
    /// The setting a capture of this kind fills: "pad" or "keyboard".
    pub(crate) fn setting(self) -> &'static str {
        match self { Capture::Pad => "pad", Capture::Key => "keyboard" }
    }
}

/// The picker waiting for a press (its id and what it waits for) and, once pressed, the
/// PAD_BUTTONS or KEYS name; None inside when the press was not one the page takes.
static CAPTURE: std::sync::Mutex<Option<(String, Capture, Option<Option<String>>)>> = std::sync::Mutex::new(None);
/// The key picker whose last wait ended without a key the page takes (or any key at all).
static REFUSED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The key picker to show "can't use that key" under, if any.
pub(crate) fn refused_key() -> Option<String> {
    REFUSED.lock().unwrap_or_else(|error| error.into_inner()).clone()
}

/// Wait for the press `kind` wants. A key comes back by Rocket League's name, if KEYS has it;
/// Escape cancels.
fn wait_for(kind: Capture) -> Option<String> {
    let timeout = Some(std::time::Duration::from_secs(6));
    match kind {
        Capture::Pad => hebnix_sdk::input::detect_any_hotkey(timeout)
            .filter(|bind| bind.is_controller)
            .and_then(|bind| crate::plugins::gamepad_icons::dinput_name_for(&bind))
            .and_then(|icon| PAD_BUTTONS.iter().find(|(_, item)| *item == icon))
            .map(|(name, _)| (*name).to_owned()),
        Capture::Key => hebnix_sdk::input::detect_hotkey(timeout)
            .filter(|key| !matches!(key.as_str(), "esc" | "escape"))
            .and_then(|key| hebnix_sdk::input::rl_keys::to_rl(&key))
            .filter(|key| KEYS.contains(&key.as_str())),
    }
}

/// Start waiting for picker `id`'s press, unless a picker is already waiting.
pub(crate) fn web_capture_start(id: &str, kind: Capture, ctx: &eframe::egui::Context) {
    let mut capture = CAPTURE.lock().unwrap_or_else(|error| error.into_inner());
    if capture.is_some() { return; }
    *capture = Some((id.to_owned(), kind, None));
    *REFUSED.lock().unwrap_or_else(|error| error.into_inner()) = None;
    let (id, ctx) = (id.to_owned(), ctx.clone());
    std::thread::spawn(move || {
        let pressed = wait_for(kind);
        if kind == Capture::Key && pressed.is_none() {
            *REFUSED.lock().unwrap_or_else(|error| error.into_inner()) = Some(id.clone());
        }
        if let Ok(mut capture) = CAPTURE.lock() { *capture = Some((id, kind, Some(pressed))); }
        ctx.request_repaint();
    });
}

/// (the picker waiting and what for, a finished press: picker, what it filled, the name).
pub(crate) fn web_capture_poll() -> (Option<(String, Capture)>, Option<(String, Capture, String)>) {
    let mut capture = CAPTURE.lock().unwrap_or_else(|error| error.into_inner());
    match capture.as_ref() {
        Some((id, kind, None)) => (Some((id.clone(), *kind)), None),
        Some((_, _, Some(_))) => (None, capture.take().and_then(|(id, kind, result)| result.flatten().map(|name| (id, kind, name)))),
        None => (None, None),
    }
}

/// A finished press for a picker `owns`, taken: (picker, what it filled, the name). None while
/// waiting, for a press with no name the page takes, or for another page's picker.
pub(crate) fn capture_take(owns: impl Fn(&str) -> bool) -> Option<(String, Capture, String)> {
    let mut capture = CAPTURE.lock().unwrap_or_else(|error| error.into_inner());
    if !capture.as_ref().is_some_and(|(id, _, done)| done.is_some() && owns(id)) { return None; }
    capture.take().and_then(|(id, kind, result)| result.flatten().map(|name| (id, kind, name)))
}

/// The picker waiting for a press, and what for.
pub(crate) fn capture_waiting() -> Option<(String, Capture)> {
    let capture = CAPTURE.lock().unwrap_or_else(|error| error.into_inner());
    capture.as_ref().filter(|(_, _, done)| done.is_none()).map(|(id, kind, _)| (id.clone(), *kind))
}

/// Picker `id`'s finished press, taken, and whether it is still waiting.
fn take_result(id: &str, kind: Capture) -> (Option<Option<String>>, bool, bool) {
    let mut capture = CAPTURE.lock().unwrap_or_else(|e| e.into_inner());
    let result = match capture.as_ref() {
        Some((owner, k, Some(_))) if owner == id && *k == kind => capture.take().and_then(|(_, _, result)| result),
        _ => None,
    };
    let waiting = capture.as_ref().is_some_and(|(owner, k, _)| owner == id && *k == kind);
    (result, waiting, capture.is_none())
}

/// `pad` as the setting the binding takes: None for no button.
pub fn pad_setting(pad: &str) -> Option<&str> {
    Some(pad).filter(|pad| !pad.is_empty())
}

/// Controller button picker: press "Bind controller" and then a button, shown with its
/// prompt icon. Returns true when `pad` changed. `pad` holds a PAD_BUTTONS name, empty for none.
pub fn pad_picker(ui: &mut eframe::egui::Ui, id: &str, pad: &mut String) -> bool {
    use crate::i18n::t;
    let mut changed = false;
    let (result, waiting, idle) = take_result(id, Capture::Pad);
    if let Some(Some(button)) = result {
        changed = *pad != button;
        *pad = button;
    }
    ui.horizontal(|ui| {
        ui.label(t("game-mod-controller-button"));
        if waiting {
            ui.spinner();
            ui.label(t("game-mod-press-a-button"));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        match PAD_BUTTONS.iter().find(|(name, _)| *name == pad.as_str()) {
            Some((name, icon)) => {
                if !crate::plugins::gamepad_icons::prompt_icon(ui, icon, 22.0) {
                    ui.label(*name);
                }
            }
            None => {
                ui.weak(t("game-mod-no-controller-button"));
            }
        }
        if ui.add_enabled(idle, eframe::egui::Button::new(t("game-mod-bind-controller"))).clicked() {
            web_capture_start(id, Capture::Pad, ui.ctx());
        }
        if !pad.is_empty() && ui.button(t("game-mod-clear-controller")).clicked() {
            pad.clear();
            changed = true;
        }
    });
    changed
}

/// Keyboard key picker: press "Bind key" and then a key. `label` names the row, `key` holds a
/// KEYS name. With `none` (the name for no key) a Clear button sets it. Returns true when
/// `key` changed.
pub fn key_picker(ui: &mut eframe::egui::Ui, id: &str, label: &str, key: &mut String, none: Option<&str>) -> bool {
    use crate::i18n::t;
    let mut changed = false;
    let (result, waiting, idle) = take_result(id, Capture::Key);
    if let Some(Some(pressed)) = result {
        changed = *key != pressed;
        *key = pressed;
    }
    ui.horizontal(|ui| {
        ui.label(label);
        if waiting {
            ui.spinner();
            ui.label(t("game-mod-press-a-key"));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        let unset = key.is_empty() || none.is_some_and(|none| none == key.as_str());
        if unset { ui.weak(t("game-mod-no-key")); } else { ui.strong(key.as_str()); }
        if ui.add_enabled(idle, eframe::egui::Button::new(t("game-mod-bind-key"))).clicked() {
            web_capture_start(id, Capture::Key, ui.ctx());
        }
        if let Some(none) = none.filter(|_| !unset) {
            if ui.button(t("game-mod-clear-key")).clicked() {
                *key = none.to_owned();
                changed = true;
            }
        }
        if refused_key().as_deref() == Some(id) {
            ui.weak(t("game-mod-key-not-available"));
        }
    });
    changed
}

/// Page state: the job writing the package.
#[derive(Default)]
pub struct State {
    job: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    status: String,
}

impl State {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Draw the toggle and key picker. Returns true when `key` changed.
    fn poll(&mut self, ctx: &eframe::egui::Context) {
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok(result) => {
                    self.status = result.unwrap_or_else(|e| e);
                    self.job = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.job = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint(),
            }
        }
    }

    pub(crate) fn set_enabled(&mut self, cooked: &Path, backups: &Path, want: bool, key: String, pad: String) {
        if super::live_cosmetics::managed() {
            self.status = super::live_cosmetics::set_mod(cooked, "forfeit", want, Some((&key, &pad))).map(|()| String::new()).unwrap_or_else(|e| e);
            return;
        }
        use crate::i18n::t;
        if self.busy() { return; }
        let (cooked, backups, key, pad) = (cooked.to_path_buf(), backups.to_path_buf(), key.clone(), pad.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        self.job = Some(rx);
        self.status.clear();
        std::thread::spawn(move || {
            let result = if !want {
                restore(&cooked, &backups).and_then(|_| unbind()).map(|_| t("game-mod-forfeit-off"))
            } else {
                enable(&cooked, &backups).and_then(|_| set_binding(&action(), &LEGACY, Some(&key), pad_setting(&pad))).map(|_| t("game-mod-forfeit-on"))
            };
            let _ = tx.send(result);
        });
    }

    pub(crate) fn web_snapshot(&mut self, ctx: &eframe::egui::Context, backups: &Path, key: &str, pad: &str) -> serde_json::Value {
        use crate::i18n::t;
        self.poll(ctx);
        let on = enabled(backups);
        serde_json::json!({
            "id": "forfeit", "enabled": on, "busy": self.busy(), "status": self.status,
            "label": t("game-mod-forfeit"), "description": t("game-mod-forfeit-description"), "keyboard": if key.is_empty() { DEFAULT_KEY } else { key }, "pad": pad, "keys": KEYS.as_slice(), "keyboardLabel": t("game-mod-forfeit-key"),
        })
    }

    pub fn render(&mut self, ui: &mut eframe::egui::Ui, cooked: &Path, backups: &Path, key: &mut String, pad: &mut String) -> bool {
        use crate::i18n::t;
        self.poll(ui.ctx());
        if key.is_empty() {
            *key = DEFAULT_KEY.into();
        }
        let on = enabled(backups);
        let mut want = on;
        let mut key_changed = false;
        ui.add_enabled_ui(!self.busy(), |ui| {
            ui.checkbox(&mut want, t("game-mod-forfeit")).on_hover_text(t("game-mod-forfeit-description"));
            ui.separator();
            ui.label(t("game-mod-forfeit-description"));
            key_changed |= key_picker(ui, "forfeit_key", &t("game-mod-forfeit-key"), key, None);
            key_changed |= pad_picker(ui, "forfeit_pad", pad);
        });
        if want != on || (key_changed && on) {
            self.set_enabled(cooked, backups, want, key.clone(), pad.clone());
        }
        if self.busy() {
            ui.spinner();
        } else if !self.status.is_empty() {
            ui.label(&self.status);
        }
        key_changed
    }
}
