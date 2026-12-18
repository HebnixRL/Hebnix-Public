//! Experimental: keeps Psyonix's inventory sync from replacing items added to
//! the save. Two in-place edits to TAGame.upk, neither changing any export
//! length nor adding names: `SaveData_TA.HandleOnlineProductsReceived` returns
//! at once, and `ProductDatabase_TA.IsDefaultProduct` is always true. The edited
//! bytes are specific to one game build, so a build that differs is refused.
//! Every write goes through `upk_history`, like the other TAGame.upk patches.
use super::upk_package::UpkPackage;
use super::{backup_guard, game_path};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const PACKAGE: &str = "TAGame.upk";
const LABEL: &str = "Inventory sync block";
const HANDLER: &str = "SaveData_TA.HandleOnlineProductsReceived";
const DEFAULT_PRODUCT: &str = "ProductDatabase_TA.IsDefaultProduct";

/// `IsDefaultProduct` body that decides default status; replaced by 28 `True` tokens.
const DEFAULT_CHECK: [u8; 28] = [
    0x9A, 0x38, 0x3A, 0x5E, 0x19, 0x00, 0x2B, 0xC4, 0x61, 0x00, 0x00, 0x09, 0x00, 0x37, 0x9C, 0x00,
    0x00, 0x00, 0x01, 0x37, 0x9C, 0x00, 0x00, 0x38, 0x3A, 0x24, 0x00, 0x16,
];
const TRUE: u8 = 0x27;
/// The 3 object references in the replaced span took 4 extra bytes each in memory.
const MEMORY_SIZE_AT: usize = 40;
const MEMORY_SIZE_ORIGINAL: u32 = 0x45;
const MEMORY_SIZE_PATCHED: u32 = MEMORY_SIZE_ORIGINAL - 12;
/// `Let` in the handler's first statement, which becomes `Return`.
const HANDLER_BYTE_AT: usize = 48;
const LET: u8 = 0x0F;
const RETURN: u8 = 0x04;

static PATCH_LOCK: &super::patch_queue::PatchQueue = &super::patch_queue::PATCHES;

struct Spots {
    default_export: usize,
    default_offset: usize,
    handler_byte: usize,
}

fn export_bytes<'a>(upk: &'a UpkPackage, path: &str) -> Result<(usize, &'a [u8]), String> {
    let index = upk.find_object(path).filter(|i| *i > 0).ok_or_else(|| format!("{path} was not found"))?;
    let export = upk.exports.get(index as usize - 1).ok_or_else(|| format!("{path} is not an export"))?;
    let bytes = upk.image.get(export.serial_offset..export.serial_offset + export.serial_size)
        .ok_or_else(|| format!("{path} is truncated"))?;
    Ok((export.serial_offset, bytes))
}

/// `Some(true)` patched, `Some(false)` original, `None` for an unknown build.
fn state(upk: &UpkPackage) -> Option<(bool, Spots)> {
    let (handler_start, handler) = export_bytes(upk, HANDLER).ok()?;
    let (default_start, default) = export_bytes(upk, DEFAULT_PRODUCT).ok()?;
    let memory = u32::from_le_bytes(default.get(MEMORY_SIZE_AT..MEMORY_SIZE_AT + 4)?.try_into().ok()?);
    let handler_byte = *handler.get(HANDLER_BYTE_AT)?;
    let original = default.windows(28).position(|w| w == DEFAULT_CHECK);
    let patched = default.windows(28).position(|w| w.iter().all(|b| *b == TRUE));
    let spots = |at| Spots {
        default_export: default_start,
        default_offset: at,
        handler_byte: handler_start + HANDLER_BYTE_AT,
    };
    match (original, patched) {
        (Some(at), _) if memory == MEMORY_SIZE_ORIGINAL && handler_byte == LET => Some((false, spots(at))),
        (_, Some(at)) if memory == MEMORY_SIZE_PATCHED && handler_byte == RETURN => Some((true, spots(at))),
        _ => None,
    }
}

const UNKNOWN_BUILD: &str = "This game build does not match the sync block, so it was not applied. Hebnix needs an update for this Rocket League version.";

fn set_patched(upk: &mut UpkPackage, on: bool) -> Result<bool, String> {
    let (patched, spots) = state(upk).ok_or(UNKNOWN_BUILD)?;
    if patched == on {
        return Ok(false);
    }
    let (check, byte, memory) = if on {
        ([TRUE; 28], RETURN, MEMORY_SIZE_PATCHED)
    } else {
        (DEFAULT_CHECK, LET, MEMORY_SIZE_ORIGINAL)
    };
    upk.patch(spots.default_export + spots.default_offset, &check)?;
    upk.patch(spots.default_export + MEMORY_SIZE_AT, &memory.to_le_bytes())?;
    upk.patch(spots.handler_byte, &[byte])?;
    Ok(true)
}

#[derive(Serialize, Deserialize)]
struct Saved {
    build: String,
}

fn saved_path(backups: &Path) -> PathBuf {
    backups.join("SyncBlock").join("state.json")
}

/// Whether the user turned the block on (it may still be missing from the package).
pub fn enabled(backups: &Path) -> bool {
    saved_path(backups).is_file()
}

/// Whether the live package currently has the block.
pub fn active(cooked: &Path) -> bool {
    UpkPackage::load(&game_path::resolve(cooked, PACKAGE)).ok().and_then(|upk| state(&upk)).is_some_and(|(on, _)| on)
}

fn ensure_closed() -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() {
        Err("Close Rocket League before changing the inventory sync block.".into())
    } else {
        Ok(())
    }
}

/// Write `upk` over the live package through the restore-point history, after
/// proving the staged copy loads with the wanted state.
fn install(cooked: &Path, live: &Path, before: &[u8], upk: &UpkPackage, on: bool) -> Result<(), String> {
    let temp = cooked.join(format!("TAGame.upk.sync-block-{:016x}.tmp", rand::random::<u64>()));
    upk.save_fast(&temp)?;
    let check = UpkPackage::load(&temp).ok().and_then(|saved| state(&saved)).map(|(now, _)| now);
    if check != Some(on) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("Staged {PACKAGE} failed validation."));
    }
    let result = std::fs::read(&temp).map_err(|e| e.to_string())
        .and_then(|after| super::upk_history::install_linked_from(cooked, live, before, &after, LABEL));
    let _ = std::fs::remove_file(&temp);
    result.map_err(|e| format!("Could not write {PACKAGE}: {e}"))
}

pub fn enable(cooked: &Path, backups: &Path) -> Result<(), String> {
    let _guard = PATCH_LOCK.lock().map_err(|_| "Sync block lock unavailable")?;
    ensure_closed()?;
    backup_guard::claim_if_empty(cooked, backups)?;
    let live = game_path::resolve(cooked, PACKAGE);
    let before = std::fs::read(&live).map_err(|e| e.to_string())?;
    let mut upk = UpkPackage::from_bytes(before.clone())?;
    let changed = set_patched(&mut upk, true)?;
    let path = saved_path(backups);
    std::fs::create_dir_all(path.parent().unwrap_or(backups)).map_err(|e| e.to_string())?;
    let previous = std::fs::read(&path).ok();
    let saved = Saved { build: backup_guard::build_id(cooked)? };
    super::upk_history::replace(&path, &serde_json::to_vec(&saved).map_err(|e| e.to_string())?)?;
    if changed && let Err(error) = install(cooked, &live, &before, &upk, true) {
        match previous {
            Some(previous) => super::upk_history::replace(&path, &previous)?,
            None => { let _ = std::fs::remove_file(&path); }
        }
        return Err(error);
    }
    Ok(())
}

pub fn disable(cooked: &Path, backups: &Path) -> Result<(), String> {
    let _guard = PATCH_LOCK.lock().map_err(|_| "Sync block lock unavailable")?;
    ensure_closed()?;
    let live = game_path::resolve(cooked, PACKAGE);
    let before = std::fs::read(&live).map_err(|e| e.to_string())?;
    let mut upk = UpkPackage::from_bytes(before.clone())?;
    // An unknown build cannot hold our bytes, so there is nothing to take out.
    if state(&upk).is_some() && set_patched(&mut upk, false)? {
        install(cooked, &live, &before, &upk, false)?;
    }
    let _ = std::fs::remove_dir_all(backups.join("SyncBlock"));
    Ok(())
}

/// Another TAGame.upk rewrite (a Live Cosmetics reconcile, a verify) drops the
/// block while state.json stays. Put it back; an unknown build is left alone.
pub fn reapply_if_missing(cooked: &Path) -> Result<(), String> {
    let backups = cooked.join("Backups");
    if !enabled(&backups) || hebnix_sdk::process::is_rocket_league_running() {
        return Ok(());
    }
    let upk = UpkPackage::load(&game_path::resolve(cooked, PACKAGE))?;
    match state(&upk) {
        Some((true, _)) => Ok(()),
        Some((false, _)) => { drop(upk); enable(cooked, &backups) }
        None => Err(UNKNOWN_BUILD.into()),
    }
}

/// After a game update the new build is usually unknown; keep the user's choice
/// in the archive state but never fail the rest of the recovery over it.
pub(super) fn recover_after_update(cooked: &Path, archive: &Path) -> Result<(), String> {
    let backups = cooked.join("Backups");
    if enabled(archive) && !enabled(&backups) {
        if let Err(error) = enable(cooked, &backups) {
            tracing::warn!("Inventory sync block after update: {error}");
            crate::toast::console(format!("[Sync block] Not reapplied after the game update: {error}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a real install: set HEBNIX_TEST_COOKED to the CookedPCConsole folder.
    #[test]
    fn reads_the_state_of_an_installed_package() {
        let Ok(cooked) = std::env::var("HEBNIX_TEST_COOKED") else { return };
        let upk = UpkPackage::load(&game_path::resolve(Path::new(&cooked), PACKAGE)).unwrap();
        println!("sync block state: {:?}", state(&upk).map(|(on, _)| on));
    }

    /// Patch and unpatch a real package: the name table and the decompressed
    /// size never change, and taking the block out gives back the original image.
    /// (The file itself is recompressed on save, so its length may differ.)
    #[test]
    fn round_trips_an_installed_package() {
        let Ok(cooked) = std::env::var("HEBNIX_TEST_COOKED") else { return };
        let original = std::fs::read(game_path::resolve(Path::new(&cooked), PACKAGE)).unwrap();
        let temp = std::env::temp_dir().join(format!("sync-block-test-{:016x}.upk", rand::random::<u64>()));
        let mut upk = UpkPackage::from_bytes(original.clone()).unwrap();
        let (names, image) = (upk.names.clone(), upk.image.clone());
        assert!(set_patched(&mut upk, true).unwrap());
        upk.save_fast(&temp).unwrap();
        let patched = std::fs::read(&temp).unwrap();
        let mut reloaded = UpkPackage::from_bytes(patched.clone()).unwrap();
        assert_eq!(state(&reloaded).map(|(on, _)| on), Some(true));
        assert_eq!(reloaded.names, names);
        assert_eq!(reloaded.image.len(), image.len());
        assert!(set_patched(&mut reloaded, false).unwrap());
        reloaded.save_fast(&temp).unwrap();
        let restored = UpkPackage::from_bytes(std::fs::read(&temp).unwrap()).unwrap();
        let _ = std::fs::remove_file(&temp);
        assert_eq!(restored.names, names);
        assert!(restored.image == image, "unpatched package differs from the original");
    }
}
