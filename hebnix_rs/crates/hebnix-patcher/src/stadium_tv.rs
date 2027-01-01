//! Stadium TV: the big screens outside Champions Field show a picture from this PC instead of an
//! advert, which `hebnix.tv` serves. The functions come from the external patch Hebnix carries,
//! ext-patches/stadium-tv.lua, installed through external_patch under the same id as a Dev patch
//! of that name, so the two share one receipt and the Dev patches window can still remove it.
use super::external_patch;
use std::path::Path;

const ID: &str = "stadium-tv";
const SOURCE: &str = include_str!("../../hebnix-app/ext-patches/stadium-tv.lua");

/// Where the patch looks for its pictures: `/screen.png` when a map loads, then `/frame.jpg`
/// over and over. Must match URL and FRAME_URL in the Lua file.
pub const PORT: u16 = 17896;

fn conflict(error: String) -> String {
    match error.split_once("already hooked by external:") {
        Some((_, other)) => format!("The Dev patch '{other}' already changes AdManager_TA's stadium screens. Remove it in the Dev patches window first."),
        None => error,
    }
}

/// Install the patch on first run, and put it back after a verify or a game update.
pub fn reapply(cooked: &Path) -> Result<(), String> {
    if !external_patch::recorded(cooked, ID) {
        return external_patch::install_any_build(cooked, ID, SOURCE, &[]).map(|_| ()).map_err(conflict);
    }
    external_patch::reapply_with(cooked, ID, SOURCE, &[], true)
}

pub fn installed(cooked: &Path) -> bool {
    external_patch::recorded(cooked, ID)
}

pub fn restore(cooked: &Path) -> Result<(), String> {
    external_patch::remove(cooked, ID).map(|_| ())
}
