//! Names indexed at launch, consumed once until the next closed-game reconcile.
use super::*;
use std::collections::BTreeSet;
use std::io::{Read, Write};
const COUNT: usize = 128;
static LOCK: &super::super::patch_queue::PatchQueue = &super::super::patch_queue::PATCHES;
#[derive(Default, Serialize, Deserialize)]
struct Pool { owned: BTreeSet<String>, used: BTreeSet<String> }
fn name(index: usize) -> String { format!("hbx_decal{index:03}") }
fn state(cooked: &Path) -> PathBuf { super::super::shared_state::folder(cooked, "live-decal-slots").join("pool.json") }
fn read(cooked: &Path) -> Result<Pool, String> {
    serde_json::from_slice(&fs::read(state(cooked)).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}
fn save(cooked: &Path, pool: &Pool) -> Result<(), String> {
    let path = state(cooked);
    fs::create_dir_all(path.parent().ok_or("Missing decal slot directory")?).map_err(|e| e.to_string())?;
    super::super::upk_history::replace(&path, &serde_json::to_vec(pool).map_err(|e| e.to_string())?)
}
pub(super) fn prepare(cooked: &Path) -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() { return Err("Close Rocket League to prepare live decal slots".into()); }
    let _lock = LOCK.lock().map_err(|e| e.to_string())?;
    let mut pool = if state(cooked).is_file() { read(cooked)? } else { Pool::default() };
    let placeholder = fs::read(super::super::game_path::resolve(cooked, "Woods_SFX.upk")).map_err(|e| format!("Cannot prepare decal slots: {e}"))?;
    for index in 1..=COUNT {
        let slot = name(index);
        let path = cooked.join(format!("{slot}.upk"));
        if path.exists() && !pool.owned.contains(&slot) {
            // The record in HebnixState can be lost while the slot files stay in the
            // game folder. Only Hebnix uses these names, so take a package back.
            let mut magic = [0u8; 4];
            let package = fs::File::open(&path).and_then(|mut file| file.read_exact(&mut magic)).is_ok() && magic == [0xc1, 0x83, 0x2a, 0x9e];
            if !package { return Err(format!("Live decal slot {slot} belongs to another file")); }
            pool.owned.insert(slot.clone());
        }
        if !path.exists() {
            // Record ownership before creation, so an interrupted install can resume.
            pool.owned.insert(slot.clone()); save(cooked, &pool)?;
            let mut file = fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| e.to_string())?;
            file.write_all(&placeholder).and_then(|_| file.sync_all()).map_err(|e| e.to_string())?;
        }
    }
    // Latest revisions remain addressable across launches. Old revisions can
    // now be reused because the previous game process no longer holds them.
    let settings = values();
    // Ball textures share this already-indexed asset pool. Keep their current
    // carrier reserved across launches as well as all current decal carriers.
    pool.used = settings.decal_assets.values().chain(settings.ball_texture.iter()).chain(settings.boost_meter_texture.iter()).chain(settings.banner_texture.iter()).chain(settings.border_texture.iter()).filter_map(|path| path.split('.').next())
        .filter(|root| pool.owned.contains(*root)).map(str::to_owned).collect();
    save(cooked, &pool)
}

pub(super) fn require(cooked: &Path) -> Result<(), String> {
    let pool = read(cooked).map_err(|_| "Close Rocket League and reinstall Live Cosmetics to prepare live decal slots".to_string())?;
    if (1..=COUNT).any(|i| !pool.owned.contains(&name(i)) || !cooked.join(format!("{}.upk", name(i))).is_file()) {
        return Err("Live decal slots are incomplete. Close Rocket League and reinstall Live Cosmetics".into());
    }
    Ok(())
}
pub(super) fn reserve(cooked: &Path) -> Result<String, String> {
    let _lock = LOCK.lock().map_err(|e| e.to_string())?;
    require(cooked)?;
    let mut pool = read(cooked)?;
    let slot = (1..=COUNT).map(name).find(|slot| !pool.used.contains(slot))
        .ok_or("Live decal slots are exhausted. Close Rocket League and restart Hebnix before making more edits")?;
    pool.used.insert(slot.clone());
    // Even failed publications consume a slot: the engine may have attempted it.
    save(cooked, &pool)?;
    Ok(slot)
}
