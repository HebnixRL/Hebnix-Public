//! Names indexed at launch, consumed once until the next closed-game reconcile.
use super::*;
use std::collections::BTreeSet;
use std::io::Write;
const COUNT: usize = 128;
static LOCK: Mutex<()> = Mutex::new(());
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
        if path.exists() && !pool.owned.contains(&slot) { return Err(format!("Live decal slot {slot} belongs to another file")); }
        if !path.exists() {
            // Record ownership before creation, so an interrupted install can resume.
            pool.owned.insert(slot.clone()); save(cooked, &pool)?;
            let mut file = fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| e.to_string())?;
            file.write_all(&placeholder).and_then(|_| file.sync_all()).map_err(|e| e.to_string())?;
        }
    }
    // Latest revisions remain addressable across launches. Old revisions can
    // now be reused because the previous game process no longer holds them.
    pool.used = values().decal_assets.values().filter_map(|path| path.split('.').next())
        .filter(|root| pool.owned.contains(*root)).map(str::to_owned).collect();
    save(cooked, &pool)
}

#[cfg(test)]
#[test]
fn live_decal_slots_are_persistently_single_use_and_bounded() {
    let cooked = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/live-decal-slot-test-{:016x}/CookedPCConsole", rand::random::<u64>()));
    fs::create_dir_all(&cooked).unwrap();
    let mut pool = Pool::default();
    for index in 1..=COUNT {
        let slot = name(index);
        pool.owned.insert(slot.clone());
        fs::write(cooked.join(format!("{slot}.upk")), b"placeholder").unwrap();
        if index > 2 { pool.used.insert(slot); }
    }
    save(&cooked, &pool).unwrap();
    assert_eq!(reserve(&cooked).unwrap(), name(1));
    assert!(read(&cooked).unwrap().used.contains(&name(1)));
    assert_eq!(reserve(&cooked).unwrap(), name(2));
    assert!(reserve(&cooked).unwrap_err().contains("exhausted"));
    fs::remove_file(cooked.join(format!("{}.upk", name(5)))).unwrap();
    assert!(require(&cooked).unwrap_err().contains("incomplete"));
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
