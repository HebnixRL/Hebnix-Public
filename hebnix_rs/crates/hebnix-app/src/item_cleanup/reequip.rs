//! Put spawned items back into presets after Rocket League stripped them.
//!
//! After a restart the game can validate loadouts before Hebnix has redelivered
//! the spawned items, and stock validation then swaps every equipped instance it
//! cannot find for a stock item. While the game is closed, compare each preset
//! with the spawned items it held at the previous check. When every remembered
//! spawned slot of a team loadout now holds a stock item, which is what the strip
//! does and a manual change rarely does, equip the spawned items again.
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
        for path in &paths {
            let save = read_save(path)?;
            for (position, repair) in stripped(&save, &remembered, &remembered_finishes) {
                let count = repair.slots.len() + repair.finishes.len();
                if !repair.slots.is_empty() {
                    save_cleanup::apply_loadout_edit(path, &Edit::Equip { position, changes: repair.slots })?;
                }
                if !repair.finishes.is_empty() {
                    save_cleanup::apply_loadout_edit(path, &Edit::Finishes { position, changes: repair.finishes })?;
                }
                tracing::info!(save = %path.display(), position, count, "items: re-equipped spawned items stripped by the game");
                repaired += count;
            }
        }
        let Some(newest) = paths.last() else { continue };
        let save = read_save(newest)?;
        let mut current = spawned_slots(&save, &spawned);
        // A stripped group whose items are not in the save yet stays remembered
        // for a later check; anything the player changed by hand is forgotten.
        for slot in &remembered {
            let Some(position) = locate(&save.presets, &slot.preset, slot.position) else { continue };
            if equipped(&save.presets[position], slot.team, slot.slot).is_none() && !save.owned.contains(&slot.instance)
                && !current.iter().any(|known| known.instance == slot.instance && known.team == slot.team && known.slot == slot.slot) {
                current.push(Slot { position, ..slot.clone() });
            }
        }
        let mut current_finishes = spawned_finishes(&save, &spawned_finish_products);
        for remembered in &remembered_finishes {
            let Some(position) = locate(&save.presets, &remembered.preset, remembered.position) else { continue };
            let preset = &save.presets[position];
            let reset = finish(preset, remembered.team, remembered.accent)
                .is_some_and(|current| current != remembered.product && !save.products.contains(&current));
            if reset && !save.products.contains(&remembered.product)
                && !current_finishes.iter().any(|known| known.team == remembered.team && known.accent == remembered.accent && known.position == position) {
                current_finishes.push(Finish { position, ..remembered.clone() });
            }
        }
        memory.accounts.insert(account.clone(), current);
        memory.finishes.insert(account, current_finishes);
    }
    memory.schema_version = SCHEMA;
    write_memory(base, &memory)?;
    Ok(repaired)
}
