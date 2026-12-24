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

/// The command that opens the pack with `code`, for `hebnix.training.load`.
pub fn open(cooked: &Path, code: &str) -> Result<hebnix_sdk::stats::WsCommand, String> {
    let code = code.trim().to_ascii_uppercase();
    let groups: Vec<&str> = code.split('-').collect();
    if groups.len() != 4 || groups.iter().any(|g| g.len() != 4 || !g.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err("a training pack code looks like XXXX-XXXX-XXXX-XXXX, with 0-9 and A-F".into());
    }
    if !external_patch::recorded(cooked, ID) {
        return Err("The Load training pack patch isn't installed. Turn on Live Cosmetics, then close Rocket League so Hebnix can install it.".into());
    }
    hebnix_sdk::stats::WsCommand::with_data("LoadReplay", serde_json::json!({ "TrainingCode": code })).map_err(|e| e.to_string())
}

pub fn restore(cooked: &Path) -> Result<(), String> {
    external_patch::remove(cooked, ID).map(|_| ())
}
