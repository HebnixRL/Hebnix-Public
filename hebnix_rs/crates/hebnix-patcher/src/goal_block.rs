//! Goal block for Freeplay and Workshop Heatseeker: a goal the ball can't score in. The functions come
//! from the external patch Hebnix carries, ext-patches/goal-block.lua, installed through
//! external_patch under its own id. It runs only on the host of the match, only for a
//! Heatseeker ball, and reads which goals to block from the live settings
//! (HbxLive.goal-block.blue / .orange), so it can change while the game runs. It needs Live
//! Cosmetics; without them every goal scores as usual. The same patch fills the goal list on
//! Workshop maps that leave it empty, which Heatseeker needs to spawn anything at all.
use super::external_patch;
use std::path::Path;

/// The checkbox for the ring left where a blocked goal would have scored.
pub const MARKER_LABEL: &str = "Show where it would have scored";
const ID: &str = "goal-block";
const SOURCE: &str = include_str!("../../hebnix-app/ext-patches/goal-block.lua");
/// The markers of the features that offer goal blocking.
const USERS: [&str; 2] = ["Freeplay.enabled", "WorkshopMenu.enabled"];

fn wanted(cooked: &Path) -> bool {
    USERS.iter().any(|marker| cooked.join("Backups").join(marker).is_file())
}

/// Which goals are blocked.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Block {
    #[default]
    None,
    Blue,
    Orange,
    Both,
}

impl Block {
    pub const ALL: [Block; 4] = [Block::None, Block::Blue, Block::Orange, Block::Both];

    pub fn label(self) -> &'static str {
        match self {
            Block::None => "None",
            Block::Blue => "Blue goal",
            Block::Orange => "Orange goal",
            Block::Both => "Both goals",
        }
    }

    pub fn blue(self) -> bool {
        matches!(self, Block::Blue | Block::Both)
    }

    pub fn orange(self) -> bool {
        matches!(self, Block::Orange | Block::Both)
    }

    pub fn from_index(index: u8) -> Block {
        Self::ALL.get(index as usize).copied().unwrap_or_default()
    }

    pub fn index(self) -> u8 {
        Self::ALL.iter().position(|block| *block == self).unwrap_or(0) as u8
    }
}

pub fn enabled(cooked: &Path) -> bool {
    external_patch::recorded(cooked, ID)
}

pub fn enable(cooked: &Path) -> Result<(), String> {
    external_patch::install_any_build(cooked, ID, SOURCE, &[]).map(|_| ()).map_err(|error| {
        match error.split_once("already hooked by external:") {
            Some((_, other)) => format!("The Dev patch '{other}' already changes Ball_TA.OnHitGoal. Remove it in the Dev patches window first."),
            None => error,
        }
    })
}

pub fn restore(cooked: &Path) -> Result<(), String> {
    external_patch::remove(cooked, ID).map(|_| ())
}

/// Take the patch out once neither Freeplay Mutators nor the Workshop menu is on.
pub fn release(cooked: &Path) -> Result<(), String> {
    if wanted(cooked) { Ok(()) } else { restore(cooked) }
}

/// Put the patch back after a verify or another feature rewrote TAGame.upk, and move it to the
/// patch this build carries. Freeplay Mutators or the Workshop menu being on is what installs it,
/// so one enabled before this existed gets it here too.
pub fn reapply(cooked: &Path) -> Result<(), String> {
    if !enabled(cooked) && wanted(cooked) {
        return enable(cooked);
    }
    external_patch::reapply_with(cooked, ID, SOURCE, &[], true)
}
