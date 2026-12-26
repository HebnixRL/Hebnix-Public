//! Put spawned items back into presets after Rocket League stripped them.
//!
//! After a restart the game can validate loadouts before Hebnix has redelivered
//! the spawned items, and stock validation then swaps every equipped instance it
//! cannot find for a stock item. While the game is closed, compare each preset
//! with the spawned items it held at the previous check. When every remembered
//! spawned slot of a team loadout now holds a stock item, which is what the strip
//! does, equip the spawned items again.
//!
//! A player who unequips the only spawned item of a preset leaves the same save as
//! the strip does. So each game launch is recorded once its presets have their items
//! back (`settled`): from then on, what the player leaves equipped is kept.
use super::{save_cleanup, store};
use hebnix_sdk::save_file::loadout_code::Preset;
use hebnix_sdk::save_file::loadout_edit::{self, Edit};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const SCHEMA: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Slot {
    preset: String,
    position: usize,
    team: usize,
    slot: usize,
    instance: String,
}

/// A paint finish is equipped by product ID in the team paint, not as an item
/// instance, so it is remembered apart from the item slots.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Finish {
    preset: String,
    position: usize,
    team: usize,
    /// `CustomFinishID` (accent) rather than `TeamFinishID` (primary).
    accent: bool,
    product: i32,
}

#[derive(Default, Serialize, Deserialize)]
struct Memory {
    schema_version: u32,
    /// Account ID from the save filename, to the spawned items its presets equip.
    accounts: BTreeMap<String, Vec<Slot>>,
    /// Account ID to the spawned paint finishes its presets equip.
    #[serde(default)]
    finishes: BTreeMap<String, Vec<Finish>>,
    /// Account ID to the game launch whose presets got their spawned items back.
    #[serde(default)]
    settled: BTreeMap<String, String>,
}

/// The game launch in a session token; the suffix after `#` changes at every inventory sync.
pub(super) fn launch(token: &str) -> &str { token.split_once('#').map_or(token, |(launch, _)| launch) }

/// The last launch that connected to the inventory, whether or not Hebnix was running.
fn last_launch(base: &Path) -> Option<String> {
    let frame = std::fs::read_to_string(super::delivery::folder(base).join("heartbeat.ini")).ok()?;
    frame.lines().nth(1).map(|token| launch(token).to_owned()).filter(|launch| !launch.is_empty())
}

fn memory_path(base: &Path) -> PathBuf { base.join("state/live-cosmetics/equipped-spawned.json") }

fn read_memory(base: &Path) -> Memory {
    std::fs::read(memory_path(base)).ok()
        .and_then(|bytes| serde_json::from_slice::<Memory>(&bytes).ok())
        .filter(|memory| memory.schema_version == SCHEMA)
        .unwrap_or_default()
}

fn write_memory(base: &Path, memory: &Memory) -> Result<(), String> {
    let path = memory_path(base);
    let directory = path.parent().ok_or("Invalid equipped-items path")?;
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let staged = directory.join(format!("equipped-spawned-{:032x}.pending", rand::random::<u128>()));
    let bytes = serde_json::to_vec_pretty(memory).map_err(|e| e.to_string())?;
    let result = std::fs::write(&staged, bytes).map_err(|e| e.to_string()).and_then(|_| store::replace(&staged, &path));
    let _ = std::fs::remove_file(staged);
    result
}

/// Forgets the spawned items remembered for a preset name on the save's account:
/// the preset was deleted, or a new preset takes its name.
pub fn forget_preset(save: &Path, name: &str) -> Result<(), String> {
    let Some(account) = account(save) else { return Ok(()) };
    let base = crate::config::base_dir();
    let mut memory = read_memory(&base);
    let slots = memory.accounts.get_mut(&account).map(|slots| { let before = slots.len(); slots.retain(|slot| slot.preset != name); before != slots.len() });
    let finishes = memory.finishes.get_mut(&account).map(|finishes| { let before = finishes.len(); finishes.retain(|finish| finish.preset != name); before != finishes.len() });
    if slots != Some(true) && finishes != Some(true) { return Ok(()); }
    write_memory(&base, &memory)
}

/// Moves the spawned items remembered for a preset to its new name.
pub fn rename_preset(save: &Path, old: &str, new: &str) -> Result<(), String> {
    let Some(account) = account(save) else { return Ok(()) };
    let base = crate::config::base_dir();
    let mut memory = read_memory(&base);
    let mut changed = false;
    for slot in memory.accounts.get_mut(&account).into_iter().flatten().filter(|slot| slot.preset == old) { slot.preset = new.to_owned(); changed = true; }
    for finish in memory.finishes.get_mut(&account).into_iter().flatten().filter(|finish| finish.preset == old) { finish.preset = new.to_owned(); changed = true; }
    if !changed { return Ok(()); }
    write_memory(&base, &memory)
}

fn account(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    Some(stem.split('_').next()?.to_ascii_lowercase())
}

fn scope(account: &str) -> Option<String> {
    if account.len() == 32 && account.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("Epic|{account}|0"))
    } else if (10..=20).contains(&account.len()) && account.bytes().all(|b| b.is_ascii_digit()) {
        Some(format!("Steam|{account}|0"))
    } else { None }
}

fn hex(upper: u64, lower: u64) -> String { format!("{upper:016x}{lower:016x}") }

fn split(instance: &str) -> Option<(u64, u64)> {
    if instance.len() != 32 { return None; }
    Some((u64::from_str_radix(&instance[..16], 16).ok()?, u64::from_str_radix(&instance[16..], 16).ok()?))
}

struct Save { presets: Vec<Preset>, owned: BTreeSet<String>, products: BTreeSet<i32> }

fn read_save(path: &Path) -> Result<Save, String> {
    let raw = std::fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let count = loadout_edit::preset_order(&raw)?.len();
    let presets = (0..count).map(|position| loadout_edit::export_preset(&raw, position)).collect::<Result<_, _>>()?;
    let instances = loadout_edit::owned_instances(&raw)?;
    let products = instances.iter().map(|(product, ..)| *product).collect();
    let owned = instances.into_iter().map(|(_, upper, lower, _)| hex(upper, lower)).collect();
    Ok(Save { presets, owned, products })
}

/// The paint finish a team equips, primary or accent.
fn finish(preset: &Preset, team: usize, accent: bool) -> Option<i32> {
    let team = preset.teams.get(team)?;
    Some(if accent { team.custom_finish } else { team.team_finish })
}

fn spawned_finishes(save: &Save, spawned: &BTreeSet<i32>) -> Vec<Finish> {
    let mut finishes = Vec::new();
    for (position, preset) in save.presets.iter().enumerate() {
        for team in 0..preset.teams.len() {
            for accent in [false, true] {
                if let Some(product) = finish(preset, team, accent).filter(|product| spawned.contains(product)) {
                    finishes.push(Finish { preset: preset.name.clone(), position, team, accent, product });
                }
            }
        }
    }
    finishes
}

/// A finish the game reset: it now holds a stock finish (one with no online
/// instance), while the spawned one is still owned.
fn finish_stripped(save: &Save, preset: &Preset, remembered: &Finish) -> bool {
    finish(preset, remembered.team, remembered.accent)
        .is_some_and(|current| current != remembered.product && !save.products.contains(&current))
        && save.products.contains(&remembered.product)
}

/// The instance equipped in one slot, as a lowercase hex ID, if it is an online instance.
fn equipped(preset: &Preset, team: usize, slot: usize) -> Option<String> {
    let item = &preset.items[preset.teams.get(team)?.items.get(slot).copied().flatten()?];
    (item.instance_upper != 0).then(|| hex(item.instance_upper, item.instance_lower))
}

fn spawned_slots(save: &Save, spawned: &BTreeSet<String>) -> Vec<Slot> {
    let mut slots = Vec::new();
    for (position, preset) in save.presets.iter().enumerate() {
        for team in 0..preset.teams.len() {
            for slot in 0..preset.teams[team].items.len() {
                if let Some(instance) = equipped(preset, team, slot).filter(|id| spawned.contains(id)) {
                    slots.push(Slot { preset: preset.name.clone(), position, team, slot, instance });
                }
            }
        }
    }
    slots
}

/// The preset a remembered slot belongs to: same position and name, else the
/// only preset with that name. Presets can be moved or renamed in the meantime.
fn locate(presets: &[Preset], name: &str, position: usize) -> Option<usize> {
    if presets.get(position).is_some_and(|preset| preset.name == name) { return Some(position); }
    let mut named = presets.iter().enumerate().filter(|(_, preset)| preset.name == name);
    let found = named.next()?.0;
    named.next().is_none().then_some(found)
}

/// Item slot and paint finish changes for one preset.
#[derive(Default)]
struct Repair { slots: Vec<(usize, usize, u64, u64)>, finishes: Vec<(usize, bool, i32)> }

/// Remembered groups, per preset position and team, that the game stripped.
fn stripped(save: &Save, remembered: &[Slot], finishes: &[Finish]) -> BTreeMap<usize, Repair> {
    let mut groups: BTreeMap<(usize, usize), (Vec<&Slot>, Vec<&Finish>)> = BTreeMap::new();
    for slot in remembered {
        if let Some(position) = locate(&save.presets, &slot.preset, slot.position) { groups.entry((position, slot.team)).or_default().0.push(slot); }
    }
    for finish in finishes {
        if let Some(position) = locate(&save.presets, &finish.preset, finish.position) { groups.entry((position, finish.team)).or_default().1.push(finish); }
    }
    let mut changes: BTreeMap<usize, Repair> = BTreeMap::new();
    for ((position, team), (slots, finishes)) in groups {
        let preset = &save.presets[position];
        // Every spawned slot and finish went stock at once, and each item is still owned.
        if !slots.iter().all(|slot| equipped(preset, team, slot.slot).is_none() && save.owned.contains(&slot.instance)) { continue; }
        if !finishes.iter().all(|finish| finish_stripped(save, preset, finish)) { continue; }
        for slot in slots {
            let Some((upper, lower)) = split(&slot.instance) else { continue };
            changes.entry(position).or_default().slots.push((team, slot.slot, upper, lower));
        }
        for finish in finishes {
            changes.entry(position).or_default().finishes.push((team, finish.accent, finish.product));
        }
    }
    changes
}

/// The spawned instances the account's presets need back after login (equipped
/// items and paint finishes), so delivery can send them first.
pub(super) fn needed(base: &Path, scope: &str) -> BTreeSet<String> {
    let Some(account) = scope.split('|').nth(1).map(str::to_ascii_lowercase) else { return BTreeSet::new() };
    let mut memory = read_memory(base);
    let mut needed: BTreeSet<String> = memory.accounts.remove(&account).unwrap_or_default().into_iter().map(|slot| slot.instance).collect();
    let finishes: BTreeSet<i32> = memory.finishes.remove(&account).unwrap_or_default().into_iter().map(|finish| finish.product).collect();
    if !finishes.is_empty() && let Ok(registry) = store::load(base) {
        needed.extend(registry.active.iter()
            .filter(|(_, item)| item.scope.eq_ignore_ascii_case(scope) && item.product["HebnixPaintFinish"] == true
                && item.product["ProductID"].as_i64().and_then(|id| i32::try_from(id).ok()).is_some_and(|id| finishes.contains(&id)))
            .map(|(id, _)| id.to_ascii_lowercase()));
    }
    needed
}

/// Run once a game session has all its spawned items. The login check strips them from
/// presets before they arrive, so equip the remembered ones, and spawned paint finishes,
/// again in game. Returns the slot count. `resumed` is a Hebnix that connected to a game
/// already running: if that launch has its items back, the presets are the player's.
pub(super) fn run_live(base: &Path, scope: &str, launch: &str, resumed: bool) -> Result<usize, String> {
    let account = scope.split('|').nth(1).ok_or("Invalid account scope")?.to_ascii_lowercase();
    let mut memory = read_memory(base);
    if resumed && memory.settled.get(&account).is_some_and(|settled| settled == launch) { return Ok(0); }
    // A new login strips the presets again, so an earlier mark no longer holds.
    if memory.settled.remove(&account).is_some() { write_memory(base, &memory)?; }
    let count = equip_remembered(base, scope, &account)?;
    let mut memory = read_memory(base);
    memory.schema_version = SCHEMA;
    memory.settled.insert(account, launch.to_owned());
    write_memory(base, &memory)?;
    Ok(count)
}

fn equip_remembered(base: &Path, scope: &str, account: &str) -> Result<usize, String> {
    let registry = store::load(base)?;
    let spawned: BTreeSet<String> = registry.active.iter()
        .filter(|(id, item)| item.scope.eq_ignore_ascii_case(scope) && !registry.tombstones.contains(*id) && item.product.get("DeliveryError").is_none())
        .map(|(id, _)| id.to_ascii_lowercase()).collect();
    // Spawned paint finishes by product: the save keeps a preset's finish as a product
    // ID, but the game equips it by instance in slot 7 (primary) or 12 (accent).
    let mut finish_instances: BTreeMap<i32, String> = BTreeMap::new();
    for (id, item) in &registry.active {
        if spawned.contains(&id.to_ascii_lowercase()) && item.product["HebnixPaintFinish"] == true
            && let Some(product) = item.product["ProductID"].as_i64().and_then(|id| i32::try_from(id).ok()) {
            finish_instances.entry(product).or_insert_with(|| id.to_ascii_lowercase());
        }
    }
    let mut memory = read_memory(base);
    let remembered: Vec<Slot> = memory.accounts.remove(account).unwrap_or_default()
        .into_iter().filter(|slot| spawned.contains(&slot.instance)).collect();
    let remembered_finishes: Vec<Finish> = memory.finishes.remove(account).unwrap_or_default()
        .into_iter().filter(|finish| finish_instances.contains_key(&finish.product)).collect();
    if remembered.is_empty() && remembered_finishes.is_empty() { return Ok(0); }
    // The save from the last close names the presets; the game doesn't reorder them at login.
    let mut paths: Vec<PathBuf> = save_cleanup::save_files()?.into_iter().filter(|path| self::account(path).as_deref() == Some(account)).collect();
    paths.sort_by_key(|path| std::fs::metadata(path).and_then(|meta| meta.modified()).ok());
    let save = paths.last().ok_or("No save file for the connected account")?;
    let presets = read_save(save)?.presets;
    let mut changes: BTreeMap<usize, Vec<(usize, usize, u64, u64)>> = BTreeMap::new();
    for slot in &remembered {
        let (Some(position), Some((upper, lower))) = (locate(&presets, &slot.preset, slot.position), split(&slot.instance)) else { continue };
        changes.entry(position).or_default().push((slot.team, slot.slot, upper, lower));
    }
    for finish in &remembered_finishes {
        let (Some(position), Some((upper, lower))) = (locate(&presets, &finish.preset, finish.position),
            finish_instances.get(&finish.product).and_then(|id| split(id))) else { continue };
        changes.entry(position).or_default().push((finish.team, if finish.accent { 12 } else { 7 }, upper, lower));
    }
    let (mut count, mut left_out) = (0, 0);
    for (position, changes) in changes {
        count += changes.len();
        left_out += super::delivery::live_loadout::apply_accepted(save, &Edit::Equip { position, changes })?.len();
    }
    // Trying again would be refused again, and rebuild the car each time.
    if left_out > 0 { crate::toast::console(format!("[Items] Rocket League wouldn't put {left_out} spawned items back on your presets.")); }
    Ok(count - left_out)
}

/// What to remember for an account from its newest save. A stripped group whose items
/// are not in the save yet stays remembered for a later check, unless the presets are
/// the player's own (`trusted`); anything the player changed by hand is forgotten.
fn remaining(save: &Save, spawned: &BTreeSet<String>, products: &BTreeSet<i32>, remembered: &[Slot], finishes: &[Finish], trusted: bool) -> (Vec<Slot>, Vec<Finish>) {
    let mut current = spawned_slots(save, spawned);
    let mut current_finishes = spawned_finishes(save, products);
    if trusted { return (current, current_finishes); }
    for slot in remembered {
        let Some(position) = locate(&save.presets, &slot.preset, slot.position) else { continue };
        if equipped(&save.presets[position], slot.team, slot.slot).is_none() && !save.owned.contains(&slot.instance)
            && !current.iter().any(|known| known.instance == slot.instance && known.team == slot.team && known.slot == slot.slot) {
            current.push(Slot { position, ..slot.clone() });
        }
    }
    for remembered in finishes {
        let Some(position) = locate(&save.presets, &remembered.preset, remembered.position) else { continue };
        let preset = &save.presets[position];
        let reset = finish(preset, remembered.team, remembered.accent)
            .is_some_and(|current| current != remembered.product && !save.products.contains(&current));
        if reset && !save.products.contains(&remembered.product)
            && !current_finishes.iter().any(|known| known.team == remembered.team && known.accent == remembered.accent && known.position == position) {
            current_finishes.push(Finish { position, ..remembered.clone() });
        }
    }
    (current, current_finishes)
}

/// The presets in a save, to compare a closed-game edit with.
pub(super) fn presets(path: &Path) -> Result<Vec<Preset>, String> { Ok(read_save(path)?.presets) }

/// Applies slot changes made on the preset at `position` to what is remembered for it.
fn update_slots(slots: &mut Vec<Slot>, finishes: &mut Vec<Finish>, before: &[Preset], position: usize,
    changes: &[(usize, usize, u64, u64)], spawned: &BTreeSet<String>) {
    let Some(preset) = before.get(position) else { return };
    for &(team, slot, upper, lower) in changes {
        slots.retain(|known| (known.team, known.slot) != (team, slot) || locate(before, &known.preset, known.position) != Some(position));
        finishes.retain(|known| (known.team, if known.accent { 12 } else { 7 }) != (team, slot)
            || locate(before, &known.preset, known.position) != Some(position));
        let instance = hex(upper, lower);
        if spawned.contains(&instance) { slots.push(Slot { preset: preset.name.clone(), position, team, slot, instance }); }
    }
}

/// After an edit made with the game closed: remembers the slots it changed as they are
/// now, so the next login doesn't put the old items back. `before` holds the presets
/// as they were; a renamed preset is moved to its new name by `rename_preset`.
pub(super) fn remember_edit(save: &Path, before: &[Preset], edit: &Edit) -> Result<(), String> {
    let (Edit::Equip { position, changes } | Edit::Update { position, changes, .. }) = edit else { return Ok(()) };
    let Some(account) = account(save).filter(|_| !changes.is_empty()) else { return Ok(()) };
    let Some(scope) = scope(&account) else { return Ok(()) };
    let base = crate::config::base_dir();
    let registry = store::load(&base)?;
    let spawned: BTreeSet<String> = registry.active.iter()
        .filter(|(id, item)| item.scope.eq_ignore_ascii_case(&scope) && !registry.tombstones.contains(*id))
        .map(|(id, _)| id.to_ascii_lowercase()).collect();
    let mut memory = read_memory(&base);
    memory.schema_version = SCHEMA;
    update_slots(memory.accounts.entry(account.clone()).or_default(), memory.finishes.entry(account).or_default(),
        before, *position, changes, &spawned);
    write_memory(&base, &memory)
}

/// Run while Rocket League is closed. Returns how many slots were re-equipped.
pub(super) fn run(base: &Path) -> Result<usize, String> {
    if hebnix_sdk::process::detector::rocket_league_running_checked()? { return Ok(0); }
    let registry = store::load(base)?;
    if registry.pending_clear || registry.clear_committed { return Ok(0); }
    let mut by_account: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for path in save_cleanup::save_files()? {
        if let Some(account) = account(&path) { by_account.entry(account).or_default().push(path); }
    }
    let mut memory = read_memory(base);
    let last_launch = last_launch(base);
    // Each mark counts for one check: after it, what is remembered is what is equipped.
    let settled = std::mem::take(&mut memory.settled);
    let mut repaired = 0;
    for (account, mut paths) in by_account {
        let Some(scope) = scope(&account) else { continue };
        let live = registry.active.iter()
            .filter(|(id, item)| item.scope.eq_ignore_ascii_case(&scope) && !registry.tombstones.contains(*id)
                && item.product.get("DeliveryError").is_none());
        let spawned: BTreeSet<String> = live.clone().map(|(id, _)| id.to_ascii_lowercase()).collect();
        let spawned_finish_products: BTreeSet<i32> = live
            .filter(|(_, item)| item.product["HebnixPaintFinish"] == true)
            .filter_map(|(_, item)| item.product["ProductID"].as_i64().and_then(|id| i32::try_from(id).ok()))
            .filter(|id| *id > 0).collect();
        if spawned.is_empty() { memory.accounts.remove(&account); memory.finishes.remove(&account); continue; }
        // Newest save last: it is the state the game wrote most recently.
        paths.sort_by_key(|path| std::fs::metadata(path).and_then(|meta| meta.modified()).ok());
        let remembered: Vec<Slot> = memory.accounts.get(&account).cloned().unwrap_or_default()
            .into_iter().filter(|slot| spawned.contains(&slot.instance)).collect();
        let remembered_finishes: Vec<Finish> = memory.finishes.get(&account).cloned().unwrap_or_default()
            .into_iter().filter(|finish| spawned_finish_products.contains(&finish.product)).collect();
        // The launch that wrote these saves had its items back, so a missing one was
        // taken off by the player.
        let trusted = last_launch.is_some() && settled.get(&account) == last_launch.as_ref();
        for path in paths.iter().filter(|_| !trusted) {
            let save = read_save(path)?;
            for (position, repair) in stripped(&save, &remembered, &remembered_finishes) {
                let count = repair.slots.len() + repair.finishes.len();
                if !repair.slots.is_empty() {
                    save_cleanup::edit_closed(path, &Edit::Equip { position, changes: repair.slots })?;
                }
                if !repair.finishes.is_empty() {
                    save_cleanup::edit_closed(path, &Edit::Finishes { position, changes: repair.finishes })?;
                }
                tracing::info!(save = %path.display(), position, count, "items: re-equipped spawned items stripped by the game");
                repaired += count;
            }
        }
        let Some(newest) = paths.last() else { continue };
        let save = read_save(newest)?;
        let (current, current_finishes) = remaining(&save, &spawned, &spawned_finish_products, &remembered, &remembered_finishes, trusted);
        memory.accounts.insert(account.clone(), current);
        memory.finishes.insert(account, current_finishes);
    }
    memory.schema_version = SCHEMA;
    write_memory(base, &memory)?;
    Ok(repaired)
}
