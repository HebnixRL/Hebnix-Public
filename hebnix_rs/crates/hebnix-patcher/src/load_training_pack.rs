//! Load training pack: the Stats API command `LoadReplay` with `{TrainingCode}` opens a custom
//! training pack from its code, so plugins can launch one from any menu. The function comes from
//! the external patch Hebnix carries, ext-patches/load-training-pack.lua, installed through
//! external_patch under the same id as a Dev patch of that name, so the two share one receipt
//! and the Dev patches window can still remove it.
use super::external_patch;
use std::path::Path;

const ID: &str = "load-training-pack";
const SOURCE: &str = include_str!("../../hebnix-app/ext-patches/load-training-pack.lua");

fn conflict(error: String) -> String {
    match error.split_once("already hooked by external:") {
        Some((_, other)) => format!("The Dev patch '{other}' already changes SocketCommand_LoadReplay_TA.CanApply. Remove it in the Dev patches window first."),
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

pub fn restore(cooked: &Path) -> Result<(), String> {
    external_patch::remove(cooked, ID).map(|_| ())
}
