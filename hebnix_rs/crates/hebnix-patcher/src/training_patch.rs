//! Freeplay training shots' game side: the external patch Hebnix carries,
//! ext-patches/training-shots.lua, installed through external_patch under its own id. While
//! TAGame\HbxTraining.ini holds a shot, the game puts the ball and car there and the HUD
//! draws the ball's velocity. It needs the file loader Live Cosmetics brings.
use super::external_patch;
use super::upk_package::UpkPackage;
use std::path::Path;

const ID: &str = "training-shots";
const SOURCE: &str = include_str!("../../hebnix-app/ext-patches/training-shots.lua");
const FREEPLAY_ENABLED: &str = "Freeplay.enabled";

/// Whether the package's freeplay tick is this patch, which calls the file loader by name,
/// so the loader must keep its name when the features that renamed it are removed.
pub(super) fn has_native_bridge(upk: &UpkPackage) -> bool {
    tick_has(upk, b"HbxTraining.ini")
}

/// Whether freeplay's tick has these bytes in it.
fn tick_has(upk: &UpkPackage, part: &[u8]) -> bool {
    upk.find_object("GameEvent_Tutorial_FreePlay_TA.Active.Tick")
        .and_then(|index| usize::try_from(index).ok()?.checked_sub(1))
        .and_then(|index| upk.exports.get(index))
        .is_some_and(|export| upk.image[export.serial_offset..export.serial_offset + export.serial_size]
            .windows(part.len()).any(|bytes| bytes == part))
}

/// Whether the patch in the game's own package holds a played shot until you drive. An older
/// one doesn't know such a shot. Reads all of TAGame.upk, so not for every frame.
pub fn waits_for_driver(cooked: &Path) -> bool {
    UpkPackage::load(&super::game_path::resolve(cooked, "TAGame.upk")).is_ok_and(|upk| tick_has(&upk, b"HbxShot2"))
}

pub fn enabled(cooked: &Path) -> bool {
    external_patch::recorded(cooked, ID)
}

pub fn enable(cooked: &Path) -> Result<(), String> {
    external_patch::install_any_build(cooked, ID, SOURCE, &[]).map(|_| ()).map_err(|error| {
        if error.contains("Turn on Live Cosmetics") {
            return "Turn on Live Cosmetics first, then install Training.".to_string();
        }
        match error.split_once("already hooked by external:") {
            Some((_, other)) => format!("The Dev patch '{other}' already changes these functions. Remove it in the Dev patches window first."),
            None => error,
        }
    })
}

pub fn restore(cooked: &Path) -> Result<(), String> {
    external_patch::remove(cooked, ID).map(|_| ())
}

/// Put the patch back after a verify or another feature rewrote TAGame.upk, and move it to the
/// patch this build carries. A Freeplay patch enabled before this existed gets it here.
pub fn reapply(cooked: &Path) -> Result<(), String> {
    if !enabled(cooked) && cooked.join("Backups").join(FREEPLAY_ENABLED).is_file() {
        return enable(cooked);
    }
    external_patch::reapply_with(cooked, ID, SOURCE, &[], true)
}
