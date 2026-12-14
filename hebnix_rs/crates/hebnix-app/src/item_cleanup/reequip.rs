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

#[derive(Default, Serialize, Deserialize)]
struct Memory {
    schema_version: u32,
    /// Account ID from the save filename, to the spawned items its presets equip.
    accounts: BTreeMap<String, Vec<Slot>>,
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

struct Save { presets: Vec<Preset>, owned: BTreeSet<String> }

fn read_save(path: &Path) -> Result<Save, String> {
    let raw = std::fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let count = loadout_edit::preset_order(&raw)?.len();
    let presets = (0..count).map(|position| loadout_edit::export_preset(&raw, position)).collect::<Result<_, _>>()?;
    let owned = loadout_edit::owned_instances(&raw)?.into_iter().map(|(_, upper, lower, _)| hex(upper, lower)).collect();
    Ok(Save { presets, owned })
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
fn locate(presets: &[Preset], slot: &Slot) -> Option<usize> {
    if presets.get(slot.position).is_some_and(|preset| preset.name == slot.preset) { return Some(slot.position); }
    let mut named = presets.iter().enumerate().filter(|(_, preset)| preset.name == slot.preset);
    let found = named.next()?.0;
    named.next().is_none().then_some(found)
}

/// Remembered groups, per preset position and team, that the game stripped.
fn stripped(save: &Save, remembered: &[Slot]) -> BTreeMap<usize, Vec<(usize, usize, u64, u64)>> {
    let mut groups: BTreeMap<(usize, usize), Vec<&Slot>> = BTreeMap::new();
    for slot in remembered {
        if let Some(position) = locate(&save.presets, slot) { groups.entry((position, slot.team)).or_default().push(slot); }
    }
    let mut changes: BTreeMap<usize, Vec<(usize, usize, u64, u64)>> = BTreeMap::new();
    for ((position, team), slots) in groups {
        let preset = &save.presets[position];
        // Every spawned slot went stock at once, and each item is still owned.
        if !slots.iter().all(|slot| equipped(preset, team, slot.slot).is_none() && save.owned.contains(&slot.instance)) { continue; }
        for slot in slots {
            let Some((upper, lower)) = split(&slot.instance) else { continue };
            changes.entry(position).or_default().push((team, slot.slot, upper, lower));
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
        let spawned: BTreeSet<String> = registry.active.iter()
            .filter(|(id, item)| item.scope.eq_ignore_ascii_case(&scope) && !registry.tombstones.contains(*id)
                && item.product.get("DeliveryError").is_none())
            .map(|(id, _)| id.to_ascii_lowercase()).collect();
        if spawned.is_empty() { memory.accounts.remove(&account); continue; }
        // Newest save last: it is the state the game wrote most recently.
        paths.sort_by_key(|path| std::fs::metadata(path).and_then(|meta| meta.modified()).ok());
        let remembered: Vec<Slot> = memory.accounts.get(&account).cloned().unwrap_or_default()
            .into_iter().filter(|slot| spawned.contains(&slot.instance)).collect();
        for path in &paths {
            let save = read_save(path)?;
            for (position, changes) in stripped(&save, &remembered) {
                let count = changes.len();
                save_cleanup::apply_loadout_edit(path, &Edit::Equip { position, changes })?;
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
            let Some(position) = locate(&save.presets, slot) else { continue };
            if equipped(&save.presets[position], slot.team, slot.slot).is_none() && !save.owned.contains(&slot.instance)
                && !current.iter().any(|known| known.instance == slot.instance && known.team == slot.team && known.slot == slot.slot) {
                current.push(Slot { position, ..slot.clone() });
            }
        }
        memory.accounts.insert(account, current);
    }
    memory.schema_version = SCHEMA;
    write_memory(base, &memory)?;
    Ok(repaired)
}
