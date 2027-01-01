//! Arena changes. Each host arena can carry two layers, both built from clean copies of the
//! game's packages every time anything about the host changes:
//!
//! 1. a complete map swap: another arena's package stands in for the host's file, keeping the
//!    host's key, GUID and network identity (see `map_swap`), and
//! 2. a background mix: for each scenery group (sky, fog, trees...) the map it comes from. The
//!    host hides its own items of those groups; a filtered copy of every source package that
//!    holds them streams in beside it (see `arena_scenery`).
//!
//! A host's clean package is its `.hbnx_mapbak` backup once Hebnix has changed it, else the
//! oldest version the UPK history recorded, else the live file. Sources are read clean the same
//! way, so a map that is itself changed still lends its original scenery. Host sublevels are
//! never edited in place: when they hold scenery to hide, the host streams a private copy.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};


use serde::{Deserialize, Serialize};

use super::arena_scenery::{self as scenery, Group, Plan};
use super::upk_package::{UpkPackage, strip};

const BACKUP_SUFFIX: &str = ".hbnx_mapbak";
const MANIFEST: &str = "arena_changes.json";
/// Older builds' state: one donor per host, sublevels edited in place.
const LEGACY_MANIFEST: &str = "background_swaps.json";
const CATALOG: &str = "arena_catalog.json";
const GENERATED_PREFIX: &str = "HBNX_";
pub const CUSTOM_DONOR_PREFIX: &str = "custom:";
pub use super::map_swap::ARENA_DONOR_PREFIX;
/// Older builds' complete map swap entries (`full-map:Park_P`).
pub const FULL_MAP_DONOR_PREFIX: &str = "full-map:";
const SHARE_PREFIX: &str = "HBX1.";

pub(super) type Patch = (usize, Vec<u8>);
static BACKGROUND_EDIT: &super::patch_queue::PatchQueue = &super::patch_queue::PATCHES;

/// Packages named like arenas that are parts of other maps or menus, never arenas themselves.
fn excluded_package(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("menu_")
        || n.starts_with(&GENERATED_PREFIX.to_ascii_lowercase())
        || n.ends_with("_vfx_p")
        || n.ends_with("_fx_p")
        || n.contains("_art")
        || n.contains("_oob")
        || n.contains("_forest_p")
        || n.contains("_signs")
}

/// Whether a package name looks like a playable arena's (`*_P`, not a scenery or menu package).
pub fn arena_package_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with("_p") && !n.starts_with("bg_") && !excluded_package(name)
}

const ARENA_NAMES: &[(&str, &str)] = &[
    ("Stadium_P", "DFH Stadium"),
    ("Stadium_Day_P", "DFH Stadium (Day)"),
    ("Stadium_Foggy_P", "DFH Stadium (Stormy)"),
    ("Stadium_Winter_P", "DFH Stadium (Snowy)"),
    ("Stadium_10A_P", "DFH Stadium (10th Anniversary)"),
    ("Stadium_Race_Day_P", "DFH Stadium (Circuit)"),
    ("EuroStadium_P", "Mannfield"),
    ("EuroStadium_Night_P", "Mannfield (Night)"),
    ("EuroStadium_Dusk_P", "Mannfield (Dusk)"),
    ("EuroStadium_Rainy_P", "Mannfield (Stormy)"),
    ("EuroStadium_SnowNight_P", "Mannfield (Snowy)"),
    ("UtopiaStadium_P", "Utopia Coliseum"),
    ("UtopiaStadium_Dusk_P", "Utopia Coliseum (Dusk)"),
    ("UtopiaStadium_Snow_P", "Utopia Coliseum (Snowy)"),
    ("UtopiaStadium_Lux_P", "Utopia Coliseum (Gilded)"),
    ("TrainStation_P", "Urban Central"),
    ("TrainStation_Night_P", "Urban Central (Night)"),
    ("TrainStation_Dawn_P", "Urban Central (Dawn)"),
    ("Haunted_TrainStation_P", "Urban Central (Haunted)"),
    ("Park_P", "Beckwith Park"),
    ("Park_Night_P", "Beckwith Park (Midnight)"),
    ("Park_Rainy_P", "Beckwith Park (Stormy)"),
    ("Park_Snowy_P", "Beckwith Park (Snowy)"),
    ("Park_Bman_P", "Beckwith Park (Gotham Night)"),
    ("Outlaw_P", "Deadeye Canyon"),
    ("Outlaw_Oasis_P", "Deadeye Canyon (Oasis)"),
    ("UF_Day_P", "Futura Garden (Day)"),
    ("UF_Night_P", "Futura Garden (Night)"),
    ("Street_P", "Sovereign Heights"),
    ("Farm_P", "Farmstead"),
    ("Farm_Night_P", "Farmstead (Night)"),
    ("Farm_GRS_P", "Farmstead (Pitched)"),
    ("Farm_HW_P", "Farmstead (Spooky)"),
    ("Paname_Dusk_P", "Parc de Paris"),
    ("CS_P", "Champions Field"),
    ("CS_Day_P", "Champions Field (Day)"),
    ("CS_HW_P", "Champions Field (Spooky)"),
    ("Beach_P", "Salty Shores"),
    ("Beach_Night_P", "Salty Shores (Night)"),
    ("Beach_Night_GRS_P", "Salty Shores (Salty Fest)"),
    ("NeoTokyo_Standard_P", "Neo Tokyo"),
    ("NeoTokyo_P", "Neo Tokyo (Original)"),
    ("NeoTokyo_Arcade_P", "Neo Tokyo (Arcade)"),
    ("NeoTokyo_Hax_P", "Neo Tokyo (Hacked)"),
    ("NeoTokyo_Toon_P", "Neo Tokyo (Comic)"),
    ("Underwater_P", "AquaDome"),
    ("Underwater_GRS_P", "AquaDome (Salty Shallows)"),
    ("Wasteland_P", "Wasteland (Original)"),
    ("Wasteland_S_P", "Wasteland"),
    ("Wasteland_Night_P", "Wasteland (Original, Night)"),
    ("Wasteland_Night_S_P", "Wasteland (Night)"),
    ("Wasteland_GRS_P", "Wasteland (Pitched)"),
    ("CHN_Stadium_P", "Forbidden Temple"),
    ("CHN_Stadium_Day_P", "Forbidden Temple (Day)"),
    ("FNI_Stadium_P", "Forbidden Temple (Fire & Ice)"),
    ("ARC_Standard_P", "Starbase ARC"),
    ("ARC_P", "Starbase ARC (Original)"),
    ("ARC_Darc_P", "Starbase ARC (Aftermath)"),
    ("Music_P", "Neon Fields"),
    ("Woods_P", "Drift Woods"),
    ("Woods_Night_P", "Drift Woods (Night)"),
    ("Mall_Day_P", "Boostfield Mall"),
    ("FF_Dusk_P", "Estadio Vida"),
    ("HoopsStadium_P", "Dunk House"),
    ("HoopsStreet_P", "The Block"),
    ("ShatterShot_P", "Core 707"),
    ("ThrowbackStadium_P", "Throwback Stadium"),
    ("ThrowbackHockey_P", "Throwback Stadium (Snowy)"),
    ("Swoosh_P", "Swoosh"),
    ("KO_Calavera_P", "Calavera"),
    ("KO_Carbon_P", "Carbon"),
    ("KO_Quadron_P", "Quadron"),
    ("BB_P", "Barricade"),
    ("BG_Stadium_10A_P", "DFH Stadium (10th Anniversary) scenery"),
    ("BG_Mall_Day_P", "Boostfield Mall scenery"),
    ("BG_UF_Day_P", "Futura Garden (Day) scenery"),
    ("BG_UF_Night_P", "Futura Garden (Night) scenery"),
    ("BG_Woods_Day_P", "Drift Woods (Day) scenery"),
    ("BG_Woods_Night_P", "Drift Woods (Night) scenery"),
];

/// A readable name for a map or custom background id.
pub fn display_name(id: &str) -> String {
    if let Some(file) = id.strip_prefix(CUSTOM_DONOR_PREFIX) {
        let stem = Path::new(file).file_stem().and_then(|s| s.to_str()).unwrap_or(file);
        return format!("{} (custom)", stem.replace(['_', '-'], " "));
    }
    if let Some((_, name)) = ARENA_NAMES.iter().find(|(known, _)| known.eq_ignore_ascii_case(id)) {
        return (*name).to_string();
    }
    let base = id.strip_suffix("_P").or_else(|| id.strip_suffix("_p")).unwrap_or(id);
    let (base, labs) = match base.strip_prefix("Labs_").or_else(|| base.strip_prefix("labs_")) {
        Some(rest) => (rest, true),
        None => (base, false),
    };
    let words: Vec<String> = base
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            chars.next().map(|c| c.to_ascii_uppercase().to_string() + chars.as_str()).unwrap_or_default()
        })
        .collect();
    let name = words.join(" ");
    if labs { format!("Rocket Labs: {name}") } else { name }
}

/// The changes Hebnix keeps for one host arena.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HostChange {
    /// The arena whose complete map this host loads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map: Option<String>,
    /// For each replaced scenery group, the map it comes from.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub background: Plan,
    /// The map swap could not take the host's whole network identity.
    #[serde(default)]
    pub offline_only: bool,
    /// Rocket League was updated: the host is back to its original and needs applying again.
    #[serde(default)]
    pub stale: bool,
    /// Older builds' change that can only be restored. Never saved.
    #[serde(skip)]
    pub legacy: Option<String>,
    /// Files written for this host, without extension.
    #[serde(default)]
    generated: Vec<String>,
    /// The package ID of the host file as Hebnix installed it.
    #[serde(default)]
    installed_id: Option<[u8; 16]>,
}

impl HostChange {
    pub fn is_empty(&self) -> bool {
        self.map.is_none() && self.background.is_empty()
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Manifest {
    #[serde(default)]
    hosts: BTreeMap<String, HostChange>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct LegacySwap {
    donor: String,
    copy_name: String,
    patched_sub_levels: Vec<String>,
    #[serde(default)]
    extra_copies: Vec<String>,
}

type LegacyState = HashMap<String, LegacySwap>;

/// Every host change, sorted by host. Older builds' changes appear with `legacy` set.
pub fn changes(state_dir: &Path) -> Vec<(String, HostChange)> {
    let mut rows: Vec<(String, HostChange)> = load_manifest(state_dir).unwrap_or_default().hosts.into_iter().collect();
    for (host, swap) in load_legacy(state_dir).unwrap_or_default() {
        if rows.iter().any(|(known, _)| known.eq_ignore_ascii_case(&host)) {
            continue;
        }
        let label = match swap.donor.strip_prefix(FULL_MAP_DONOR_PREFIX) {
            Some(map) => format!("Loads {}", display_name(map)),
            None => match swap.donor.strip_prefix(ARENA_DONOR_PREFIX) {
                Some(map) => format!("Looks like {}", display_name(map)),
                None if swap.donor.starts_with("__") => "No background".to_string(),
                None => format!("Background from {}", display_name(&swap.donor)),
            },
        };
        rows.push((host, HostChange { legacy: Some(label), ..HostChange::default() }));
    }
    rows.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
    rows
}

/// Holds the edit lock with the manifest loaded, the game closed, older state migrated and
/// stale changes from a previous Rocket League build dealt with.
struct Session {
    cooked: PathBuf,
    state_dir: PathBuf,
    manifest: Manifest,
    notes: Vec<String>,
    _lock: super::patch_queue::Turn<'static>,
}

impl Session {
    fn begin(cooked: &Path, state_dir: &Path, action: &str) -> Result<Self, String> {
        let lock = BACKGROUND_EDIT.lock().map_err(|e| e.to_string())?;
        if !cooked.is_dir() {
            return Err("The configured Rocket League folder does not contain TAGame\\CookedPCConsole.".into());
        }
        std::fs::create_dir_all(state_dir).map_err(|e| format!("Could not create the arena state folder: {e}"))?;
        ensure_game_closed(action)?;
        // Every install below goes through the UPK history, which refuses while a repatch is
        // pending. Refuse here too, before anything is built, written or marked stale.
        super::backup_guard::check_install(cooked, &cooked.join("Backups"))?;
        let mut session = Self {
            cooked: cooked.to_path_buf(),
            state_dir: state_dir.to_path_buf(),
            manifest: load_manifest(state_dir)?,
            notes: Vec::new(),
            _lock: lock,
        };
        if !session.synchronize_build()? {
            session.migrate_legacy()?;
        }
        session.adopt_stray_backups()?;
        Ok(session)
    }

    fn save(&self) -> Result<(), String> {
        save_json(&self.state_dir.join(MANIFEST), &self.manifest)
    }

    /// After a Rocket League update the game's files are the new originals. Hosts it left alone
    /// go back to their backups, which are still their originals; every change is kept as stale.
    fn synchronize_build(&mut self) -> Result<bool, String> {
        let backup_root = self.cooked.join("Backups");
        std::fs::create_dir_all(&backup_root).map_err(|e| format!("Could not create {}: {e}", backup_root.display()))?;
        let marker = backup_root.join("background-build.sha256");
        let current = super::backup_guard::build_id(&self.cooked)?;
        let recorded = std::fs::read_to_string(&marker).unwrap_or_default();
        if super::backup_guard::same_build(&self.cooked, &recorded) {
            return Ok(false);
        }
        let first_run = recorded.trim().is_empty();
        let mut changed = 0;
        for (host, change) in self.manifest.hosts.iter_mut() {
            let live = map_path(&self.cooked, host);
            let backup = backup_path(&live);
            if backup.is_file() {
                // The game ships a new package ID with a replaced arena.
                let ours = change.installed_id.or_else(|| super::backup_guard::package_id(&backup).map(|id| id.1));
                let untouched = ours.is_some()
                    && super::backup_guard::package_id(&live).map(|id| id.1) == ours;
                if untouched {
                    // written outside the UPK history, which starts over with the new build
                    let original = std::fs::read(&backup).map_err(|e| format!("Could not read {}: {e}", backup.display()))?;
                    super::upk_history::replace(&live, &original)?;
                }
                std::fs::remove_file(&backup).map_err(|e| format!("Could not remove {}: {e}", backup.display()))?;
            }
            remove_generated(&self.cooked, &change.generated)?;
            change.generated.clear();
            change.installed_id = None;
            change.stale = true;
            changed += 1;
        }
        // Any other backup or generated package belongs to the previous game version: restoring
        // it would put old files in the new game, so it goes.
        for path in matching_files(&self.cooked, |name| name.ends_with(BACKUP_SUFFIX)) {
            let _ = std::fs::remove_file(path);
        }
        for path in matching_files(&self.cooked, |name| generated_name(name) && name.to_ascii_lowercase().ends_with(".upk")) {
            let _ = std::fs::remove_file(path);
        }
        if self.state_dir.join(LEGACY_MANIFEST).is_file() {
            let _ = std::fs::remove_file(self.state_dir.join(LEGACY_MANIFEST));
            self.notes.push("Rocket League was updated, so older background changes were discarded.".into());
        }
        self.save()?;
        std::fs::write(&marker, current).map_err(|e| format!("Could not write {}: {e}", marker.display()))?;
        if changed > 0 && !first_run {
            self.notes.push(format!(
                "Rocket League was updated: {changed} arena change{} went back to the original and can be applied again.",
                if changed == 1 { "" } else { "s" }
            ));
        }
        Ok(true)
    }

    /// Restores older builds' changes from their backups. Complete map swaps carry over as stale
    /// changes, ready to apply again; other background changes are only restored.
    fn migrate_legacy(&mut self) -> Result<(), String> {
        let path = self.state_dir.join(LEGACY_MANIFEST);
        if !path.is_file() {
            return Ok(());
        }
        let mut legacy = load_legacy(&self.state_dir)?;
        let hosts: Vec<String> = legacy.keys().cloned().collect();
        let mut kept = 0;
        for host in hosts {
            let donor = legacy.get(&host).map(|swap| swap.donor.clone()).unwrap_or_default();
            legacy_undo(&self.cooked, &mut legacy, &host)?;
            save_json(&path, &legacy)?;
            if let Some(map) = donor.strip_prefix(FULL_MAP_DONOR_PREFIX) {
                if validate_name(map).is_ok() && !self.manifest.hosts.contains_key(&host) {
                    self.manifest
                        .hosts
                        .insert(host, HostChange { map: Some(map.to_string()), stale: true, ..HostChange::default() });
                    kept += 1;
                }
            }
        }
        self.save()?;
        std::fs::remove_file(&path).map_err(|e| format!("Could not remove {}: {e}", path.display()))?;
        self.notes.push(if kept > 0 {
            format!("Older arena changes were restored; {kept} map swap{} can be applied again.", if kept == 1 { "" } else { "s" })
        } else {
            "Older arena background changes were restored.".into()
        });
        Ok(())
    }

    /// A backup no change owns is left from an interrupted run: it holds the original, so the
    /// live file gets it back.
    fn adopt_stray_backups(&mut self) -> Result<(), String> {
        for backup in matching_files(&self.cooked, |name| name.to_ascii_lowercase().ends_with(&format!(".upk{BACKUP_SUFFIX}"))) {
            let live = PathBuf::from(backup.to_string_lossy().trim_end_matches(BACKUP_SUFFIX));
            let Some(name) = live.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if self.manifest.hosts.keys().any(|host| host.eq_ignore_ascii_case(name)) {
                continue;
            }
            let bytes = std::fs::read(&backup).map_err(|e| format!("Could not read {}: {e}", backup.display()))?;
            if UpkPackage::from_bytes(bytes.clone()).is_err() {
                continue;
            }
            if std::fs::read(&live).ok().as_deref() != Some(bytes.as_slice()) {
                super::upk_history::install_linked(&self.cooked, &live, &bytes, "Restore arena")?;
            }
            std::fs::remove_file(&backup).map_err(|e| format!("Could not remove {}: {e}", backup.display()))?;
            self.notes.push(format!("Restored {} from a leftover backup.", display_name(name)));
        }
        Ok(())
    }

    fn host_key(&self, host: &str) -> Option<String> {
        self.manifest.hosts.keys().find(|known| known.eq_ignore_ascii_case(host)).cloned()
    }

    /// Builds the host's file from its clean original and the change, then installs it with the
    /// files it streams. Nothing in the game folder changes unless everything built.
    fn install(&mut self, host: &str, mut change: HostChange) -> Result<HostChange, String> {
        let key = self.host_key(host).unwrap_or_else(|| host.to_string());
        let old = self.manifest.hosts.get(&key).cloned().unwrap_or_default();
        if change.is_empty() {
            self.restore_host(&key, &old)?;
            self.manifest.hosts.remove(&key);
            self.save()?;
            return Ok(change);
        }
        let live = map_path(&self.cooked, &key);
        // the same check install_linked makes, before any package is written
        if live.is_file() {
            super::upk_history::check_live_package(&self.cooked, &live)?;
        }
        let built = render(&self.cooked, &key, &change)?;
        ensure_game_closed("changing an arena")?;
        let backup = backup_path(&live);
        let new_backup = !backup.is_file();
        if new_backup {
            super::upk_history::replace(&backup, &built.clean)?;
            // the catalog's stamp moves to the backup; keeping the time keeps the cache valid
            copy_modified(&backup, &live);
        }
        let mut written = Vec::new();
        let result = (|| {
            for (name, bytes) in &built.files {
                let path = map_path(&self.cooked, name);
                super::upk_history::replace(&path, bytes)?;
                written.push(name.clone());
            }
            super::upk_history::install_linked(&self.cooked, &live, &built.host, "Arena change")
        })();
        if let Err(error) = result {
            let _ = remove_generated(&self.cooked, &written);
            if new_backup {
                let _ = std::fs::remove_file(&backup);
            }
            return Err(error);
        }
        let leftover: Vec<String> = old
            .generated
            .iter()
            .filter(|name| !written.iter().any(|new| new.eq_ignore_ascii_case(name)))
            .cloned()
            .collect();
        remove_generated(&self.cooked, &leftover)?;
        change.generated = written;
        change.installed_id = super::backup_guard::package_id(&live).map(|id| id.1);
        change.offline_only = built.offline_only;
        change.stale = false;
        change.legacy = None;
        self.manifest.hosts.insert(key, change.clone());
        self.save()?;
        Ok(change)
    }

    fn restore_host(&mut self, host: &str, change: &HostChange) -> Result<(), String> {
        let live = map_path(&self.cooked, host);
        let backup = backup_path(&live);
        if backup.is_file() {
            let bytes = std::fs::read(&backup).map_err(|e| format!("Could not read {}: {e}", backup.display()))?;
            super::upk_history::install_linked(&self.cooked, &live, &bytes, "Restore arena")?;
            copy_modified(&live, &backup);
            std::fs::remove_file(&backup).map_err(|e| format!("Could not remove {}: {e}", backup.display()))?;
        } else if !change.stale && live.is_file() {
            if let Some(bytes) = super::upk_history::original_bytes(&self.cooked, &live)? {
                super::upk_history::install_linked(&self.cooked, &live, &bytes, "Restore arena")?;
            }
        }
        remove_generated(&self.cooked, &change.generated)
    }

    fn finish(self, message: String) -> String {
        if self.notes.is_empty() {
            message
        } else {
            format!("{} {message}", self.notes.join(" ")).trim().to_string()
        }
    }
}

/// What `render` produced: the host's new file, the files it streams and its clean original.
struct Built {
    host: Vec<u8>,
    files: Vec<(String, Vec<u8>)>,
    clean: Vec<u8>,
    offline_only: bool,
}

fn render(cooked: &Path, host: &str, change: &HostChange) -> Result<Built, String> {
    validate_name(host)?;
    let clean = clean_bytes(cooked, host)?;
    let original = UpkPackage::from_bytes(clean.clone()).map_err(|e| format!("{} could not be read: {e}", display_name(host)))?;
    let key = original.key_id().ok_or("This arena has no encrypted header to match")?;
    let (mut level, offline_only) = match &change.map {
        Some(map) if map.eq_ignore_ascii_case(host) => return Err("Pick a different arena to load.".into()),
        Some(map) => swapped(cooked, &original, host, map)?,
        None => (original, false),
    };
    let files = if change.background.is_empty() {
        Vec::new()
    } else {
        mix(cooked, &mut level, host, &change.background)?
    };
    let bytes = level.repacked_fast()?;
    UpkPackage::require_key_id(bytes.clone(), Some(key))?;
    if !files.is_empty() {
        let check = UpkPackage::from_bytes(bytes.clone()).map_err(|e| format!("The changed arena failed validation: {e}"))?;
        let streamed = scenery::streamed_packages(&check)?;
        for (name, _) in &files {
            if !streamed.iter().any(|s| s.eq_ignore_ascii_case(name)) {
                return Err(format!("The changed arena does not stream {name}"));
            }
        }
    }
    Ok(Built { host: bytes, files, clean, offline_only })
}

/// The donor arena's clean package under the host's key and identity. When it cannot take the
/// host's network identity it still loads, offline only.
fn swapped(cooked: &Path, host: &UpkPackage, host_name: &str, donor: &str) -> Result<(UpkPackage, bool), String> {
    validate_name(donor)?;
    let bytes = clean_bytes(cooked, donor)?;
    let key = host.key_id().ok_or("This arena has no encrypted header to match")?;
    let keyed = |bytes: Vec<u8>| -> Result<UpkPackage, String> {
        let mut package = UpkPackage::from_bytes(bytes).map_err(|e| format!("{} could not be read: {e}", display_name(donor)))?;
        // the game opens the file with the host's key and the server checks the host's GUID
        package.set_key_id(key)?;
        package.set_guid(host.guid()?)?;
        Ok(package)
    };
    let mut package = keyed(bytes.clone())?;
    match super::map_swap::adopt_host_network(&mut package, host, donor, host_name) {
        Ok(online) => Ok((package, !online)),
        Err(_) => Ok((keyed(bytes)?, true)),
    }
}

/// Applies a background plan to `level` and returns the packages it now streams.
fn mix(cooked: &Path, level: &mut UpkPackage, host: &str, plan: &Plan) -> Result<Vec<(String, Vec<u8>)>, String> {
    let replaced: BTreeSet<Group> = plan.keys().copied().filter(|g| g.streamed()).collect();
    let mut by_source: BTreeMap<&str, BTreeSet<Group>> = BTreeMap::new();
    for (group, source) in plan {
        if source.eq_ignore_ascii_case(host) {
            return Err(format!("{} cannot come from the arena itself.", group.label()));
        }
        if group.streamed() {
            by_source.entry(source.as_str()).or_default().insert(*group);
        }
    }

    // filtered copies of every source package holding a chosen group
    let mut copies = Vec::new();
    for (source, groups) in &by_source {
        let mut found = BTreeSet::new();
        for package in source_packages(cooked, source)? {
            let mut copy = load_source(cooked, &package)?;
            let counts = scenery::group_counts(&copy)?;
            let keep: BTreeSet<Group> = groups.iter().copied().filter(|g| counts.contains_key(g)).collect();
            if keep.is_empty() {
                continue;
            }
            found.extend(keep.iter().copied());
            let mut patches = scenery::keep_patches(&copy, &keep)?;
            patches.extend(
                super::map_swap::strip_gameplay(&copy)
                    .map_err(|e| format!("{} could not be made scenery only: {e}", display_name(source)))?,
            );
            apply_patches(&mut copy, patches)?;
            copies.push(copy);
        }
        let missing: Vec<&str> = groups.difference(&found).map(|g| g.label()).collect();
        if !missing.is_empty() {
            return Err(format!("{} has no {} to bring over.", display_name(source), missing.join(", ")));
        }
    }

    // the level's own sublevels that hold replaced scenery stream private, hidden copies
    let slots = scenery::slots(level);
    let mut private: Vec<(scenery::Slot, UpkPackage)> = Vec::new();
    let mut seen = HashSet::new();
    for slot in slots.iter().filter(|s| s.always_loaded) {
        let name = slot.package(level);
        if !scenery::visible_slot(&name) || generated_name(&name) || !map_path(cooked, &name).is_file() {
            continue;
        }
        if !seen.insert(name.to_ascii_lowercase()) {
            continue;
        }
        let mut sub = load_source(cooked, &name)?;
        let hide = scenery::hide_patches(&sub, &replaced)?;
        if hide.is_empty() {
            continue;
        }
        apply_patches(&mut sub, hide)?;
        private.push((slot.clone(), sub));
    }

    let mut patches = scenery::hide_patches(level, &replaced)?;
    if let Some(source) = plan.get(&Group::Grading) {
        let source_level = load_source(cooked, source)?;
        let grading = scenery::grading_patches(level, &source_level)?;
        if grading.is_empty() {
            return Err(format!("{}'s colour grading does not fit this arena.", display_name(source)));
        }
        patches.extend(grading);
    }
    apply_patches(level, patches)?;
    if copies.is_empty() {
        return Ok(Vec::new());
    }

    // One name entry becomes the base name every stream loads by: "<base>" through its own
    // slot, "<base>_<k>" through re-pointed and added slots. The sound slot gives it up first;
    // it costs the arena its ambient sound and nothing it shows.
    let audio = slots
        .iter()
        .filter(|s| scenery::audio_slot(&s.package(level)))
        .max_by_key(|s| s.always_loaded)
        .cloned();
    let (base_slot, mut first) = match audio.filter(|s| s.always_loaded || private.is_empty()) {
        Some(slot) => (slot, None),
        None => {
            if private.is_empty() {
                // a visible slot gives up its name and streams its own unchanged copy
                let slot = slots
                    .iter()
                    .filter(|s| s.always_loaded)
                    .find(|s| {
                        let name = s.package(level);
                        scenery::visible_slot(&name) && !generated_name(&name) && map_path(cooked, &name).is_file()
                    })
                    .cloned()
                    .ok_or_else(|| format!("{} has no streaming slot a background can use.", display_name(host)))?;
                let copy = load_source(cooked, &slot.package(level))?;
                private.push((slot, copy));
            }
            let (slot, copy) = private.remove(0);
            (slot, Some(copy))
        }
    };
    let streams_needed = copies.len() - usize::from(first.is_none());
    let room = scenery::extra_stream_capacity(level);
    if streams_needed > room {
        return Err(format!(
            "This mix needs {} scenery packages, but {} can only load {} alongside the arena. Take fewer groups from different maps.",
            copies.len(),
            display_name(host),
            room + usize::from(first.is_none())
        ));
    }
    let total = 1 + private.len() + streams_needed;
    let base_len = level.names[base_slot.name_index].len();
    let base = free_base(cooked, host, base_len, total)?;
    let file = |k: usize| if k == 0 { base.clone() } else { format!("{base}_{}", k - 1) };

    let mut files = Vec::new();
    let mut copies = copies.into_iter();
    let base_content = match first.take() {
        Some(copy) => copy,
        None => copies.next().ok_or("Nothing to stream")?,
    };
    files.push((file(0), finish_copy(base_content)?));
    let base_index = i32::try_from(base_slot.name_index).map_err(|_| "Name index too large")?;
    level.patch_i32(base_slot.value_at + 4, 0)?;
    let mut k = 1;
    for (slot, copy) in private {
        level.patch_i32(slot.value_at, base_index)?;
        level.patch_i32(slot.value_at + 4, k as i32)?;
        files.push((file(k), finish_copy(copy)?));
        k += 1;
    }
    level.rename_name(base_slot.name_index, &base)?;
    // added slots move WorldInfo, so they come last
    for copy in copies {
        scenery::add_stream(level, base_slot.name_index, k as i32)?;
        files.push((file(k), finish_copy(copy)?));
        k += 1;
    }
    Ok(files)
}

/// A generated package opens with the default key: the game only knows other keys by file name.
fn finish_copy(mut package: UpkPackage) -> Result<Vec<u8>, String> {
    if package.key_id().is_some_and(|key| key != 0) {
        package.set_key_id(0)?;
    }
    let bytes = package.repacked_fast()?;
    UpkPackage::from_bytes(bytes.clone()).map_err(|e| format!("A scenery package failed validation: {e}"))?;
    Ok(bytes)
}

/// A base name of exactly `len` characters with `count` free files: base, base_0, base_1...
fn free_base(cooked: &Path, host: &str, len: usize, count: usize) -> Result<String, String> {
    let label: String = host
        .strip_suffix("_P")
        .or_else(|| host.strip_suffix("_p"))
        .unwrap_or(host)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let preferred = make_copy_name(&label, len)?;
    let free = |base: &str| {
        (0..count).all(|k| {
            let name = if k == 0 { base.to_string() } else { format!("{base}_{}", k - 1) };
            !map_path(cooked, &name).exists()
        })
    };
    if free(&preferred) {
        return Ok(preferred);
    }
    let digits = (preferred.len() - GENERATED_PREFIX.len()).min(4);
    let prefix = &preferred[..preferred.len() - digits];
    for index in 0..(1usize << (4 * digits)) {
        let candidate = format!("{prefix}{index:0digits$x}");
        if free(&candidate) {
            return Ok(candidate);
        }
    }
    Err("No unused scenery package name fits this arena's streaming slot.".into())
}

pub(super) fn make_copy_name(label: &str, len: usize) -> Result<String, String> {
    if len < GENERATED_PREFIX.len() + 1 {
        return Err("This arena's streaming slot name is too short to reuse.".into());
    }
    let mut name = format!("{GENERATED_PREFIX}{label}");
    if name.len() < len {
        name.push_str(&"_".repeat(len - name.len()));
    }
    name.truncate(len);
    Ok(name)
}

fn generated_name(name: &str) -> bool {
    name.to_ascii_uppercase().starts_with(GENERATED_PREFIX)
}

/// The packages a map shows: its own file and its always-loaded visible sublevels.
fn source_packages(cooked: &Path, source: &str) -> Result<Vec<String>, String> {
    if source.starts_with(CUSTOM_DONOR_PREFIX) {
        return Ok(vec![source.to_string()]);
    }
    let level = load_source(cooked, source)?;
    let mut packages = vec![source.to_string()];
    for slot in scenery::slots(&level).into_iter().filter(|s| s.always_loaded) {
        let name = slot.package(&level);
        if scenery::visible_slot(&name)
            && !generated_name(&name)
            && map_path(cooked, &name).is_file()
            && !packages.iter().any(|known| known.eq_ignore_ascii_case(&name))
        {
            packages.push(name);
        }
    }
    Ok(packages)
}

fn load_source(cooked: &Path, id: &str) -> Result<UpkPackage, String> {
    let bytes = if id.starts_with(CUSTOM_DONOR_PREFIX) {
        let path = custom_donor_path(id)?;
        std::fs::read(&path).map_err(|e| format!("Could not read {}: {e}", path.display()))?
    } else {
        validate_name(id)?;
        clean_bytes(cooked, id)?
    };
    UpkPackage::from_bytes(bytes).map_err(|e| format!("{} could not be read: {e}", display_name(id)))
}

/// The package as the game shipped it: Hebnix's backup, else the oldest version the UPK
/// history recorded, else the live file.
fn clean_bytes(cooked: &Path, name: &str) -> Result<Vec<u8>, String> {
    let live = map_path(cooked, name);
    let backup = backup_path(&live);
    if backup.is_file() {
        return std::fs::read(&backup).map_err(|e| format!("Could not read {}: {e}", backup.display()));
    }
    if live.is_file() {
        if let Some(bytes) = super::upk_history::original_bytes(cooked, &live)? {
            return Ok(bytes);
        }
    }
    std::fs::read(&live).map_err(|_| format!("{name}.upk is missing from the game folder."))
}

/// Changes one host. `map`: None keeps the current swap, Some(None) removes it. `background`:
/// None keeps the current mix, an empty plan removes it.
pub fn change(
    cooked: &Path,
    state_dir: &Path,
    host: &str,
    map: Option<Option<String>>,
    background: Option<Plan>,
) -> Result<String, String> {
    validate_name(host)?;
    let mut session = Session::begin(cooked, state_dir, "changing an arena")?;
    let key = session.host_key(host);
    let mut next = key.as_ref().and_then(|k| session.manifest.hosts.get(k)).cloned().unwrap_or_default();
    if let Some(map) = map {
        next.map = map;
    }
    if let Some(background) = background {
        next.background = background;
    }
    let done = session.install(host, next)?;
    let message = describe(host, &done);
    Ok(session.finish(message))
}

fn describe(host: &str, change: &HostChange) -> String {
    let name = display_name(host);
    if change.is_empty() {
        return format!("Restored {name}.");
    }
    let mut parts = Vec::new();
    if let Some(map) = &change.map {
        parts.push(format!("loads {}", display_name(map)));
    }
    if !change.background.is_empty() {
        let groups: Vec<String> = change
            .background
            .iter()
            .map(|(group, source)| format!("{} from {}", group.label().to_lowercase(), display_name(source)))
            .collect();
        parts.push(format!("uses {}", groups.join(", ")));
    }
    let offline = if change.offline_only {
        " The map swap only works offline: online servers cannot reach all of it."
    } else {
        ""
    };
    format!("{name} now {}.{offline}", parts.join(" and "))
}

pub fn restore(cooked: &Path, state_dir: &Path, host: &str) -> Result<String, String> {
    validate_name(host)?;
    let mut session = Session::begin(cooked, state_dir, "restoring an arena")?;
    let Some(key) = session.host_key(host) else {
        // migration may just have restored it
        return Ok(session.finish(format!("{} has no arena change.", display_name(host))));
    };
    let old = session.manifest.hosts.get(&key).cloned().unwrap_or_default();
    session.restore_host(&key, &old)?;
    session.manifest.hosts.remove(&key);
    session.save()?;
    Ok(session.finish(format!("Restored {}.", display_name(host))))
}

pub fn reset(cooked: &Path, state_dir: &Path) -> Result<String, String> {
    let mut session = Session::begin(cooked, state_dir, "restoring arenas")?;
    let hosts: Vec<(String, HostChange)> = session.manifest.hosts.clone().into_iter().collect();
    let count = hosts.len();
    for (host, change) in hosts {
        session.restore_host(&host, &change)?;
        session.manifest.hosts.remove(&host);
        session.save()?;
    }
    Ok(session.finish(if count == 0 {
        "No arenas needed restoring.".into()
    } else {
        format!("Restored {count} arena{}.", if count == 1 { "" } else { "s" })
    }))
}

/// Applies every stale change again.
pub fn reapply(
    cooked: &Path,
    state_dir: &Path,
    mut progress: impl FnMut(&str, Result<String, String>),
) -> Result<String, String> {
    let mut session = Session::begin(cooked, state_dir, "applying arena changes")?;
    let stale: Vec<(String, HostChange)> =
        session.manifest.hosts.iter().filter(|(_, c)| c.stale).map(|(h, c)| (h.clone(), c.clone())).collect();
    let (mut done, mut failed) = (0, 0);
    for (host, change) in stale {
        let result = session.install(&host, change).map(|change| describe(&host, &change));
        if result.is_ok() { done += 1 } else { failed += 1 }
        progress(&host, result);
    }
    Ok(session.finish(format!("Applied {done} arena change{} again; {failed} failed.", if done == 1 { "" } else { "s" })))
}

/// Gives every host in `hosts` the complete map `map`, keeping their background mixes.
pub fn apply_all(
    cooked: &Path,
    state_dir: &Path,
    hosts: &[String],
    map: &str,
    mut progress: impl FnMut(usize, &str, Result<bool, String>),
) -> Result<(), String> {
    validate_name(map)?;
    let mut session = Session::begin(cooked, state_dir, "swapping maps")?;
    for (index, host) in hosts.iter().enumerate() {
        if host.eq_ignore_ascii_case(map) {
            progress(index, host, Ok(false));
            continue;
        }
        let result = (|| {
            validate_name(host)?;
            ensure_game_closed("swapping maps")?;
            let key = session.host_key(host);
            let mut next = key.and_then(|k| session.manifest.hosts.get(&k).cloned()).unwrap_or_default();
            if next.map.is_some() && !next.stale {
                return Ok(false);
            }
            next.map = Some(map.to_string());
            session.install(host, next).map(|_| true)
        })();
        progress(index, host, result);
    }
    Ok(())
}

/// Commands kept for callers outside the arena pages: `reset` restores every arena and
/// `undo` one host.
pub fn run(command: &str, cooked: &Path, state_dir: &Path, host: Option<&str>, _donor: Option<&str>) -> Result<String, String> {
    match command {
        "reset" => reset(cooked, state_dir),
        "undo" => restore(cooked, state_dir, host.ok_or("Missing host arena")?),
        _ => Err("Invalid background changer command".into()),
    }
}

// ---------------------------------------------------------------------------------------------
// Catalog: which maps exist and what each holds, cached per game build.

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PackageInfo {
    pub groups: BTreeMap<Group, u32>,
    stamp: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MapInfo {
    /// Its own package first, then the sublevels that always load with it.
    pub packages: Vec<String>,
    /// A playable arena (it has goals or spawn points), so it can be a host.
    pub arena: bool,
    /// Scenery packages it can stream when it is a host: 0 when it cannot take a background.
    pub streams: usize,
    /// Colour grading values, see `arena_scenery::grading_properties`.
    pub grading: Vec<String>,
    stamp: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Catalog {
    build: String,
    pub maps: BTreeMap<String, MapInfo>,
    pub packages: BTreeMap<String, PackageInfo>,
}

impl Catalog {
    /// How many of `group`'s items `map` has across its packages.
    pub fn count(&self, map: &str, group: Group) -> u32 {
        self.maps
            .get(map)
            .map(|info| {
                info.packages
                    .iter()
                    .filter_map(|p| self.packages.get(p))
                    .map(|p| p.groups.get(&group).copied().unwrap_or(0))
                    .sum()
            })
            .unwrap_or(0)
    }

    /// The packages a choice streams: each package of the source map holding a picked group.
    pub fn streamed_packages(&self, plan: &Plan) -> BTreeSet<String> {
        let mut packages = BTreeSet::new();
        for (group, source) in plan {
            if !group.streamed() {
                continue;
            }
            if let Some(info) = self.maps.get(source) {
                for package in &info.packages {
                    if self.packages.get(package).is_some_and(|p| p.groups.contains_key(group)) {
                        packages.insert(package.to_ascii_lowercase());
                    }
                }
            }
        }
        packages
    }

    /// Maps that can supply `group` to `level` (the map the host loads), best stocked first.
    pub fn sources(&self, level: &str, host: &str, group: Group) -> Vec<String> {
        let level_grading = self.maps.get(level).map(|m| m.grading.clone()).unwrap_or_default();
        let mut sources: Vec<(u32, String)> = self
            .maps
            .iter()
            .filter(|(id, _)| !id.eq_ignore_ascii_case(level) && !id.eq_ignore_ascii_case(host))
            .filter_map(|(id, info)| {
                if group.streamed() {
                    let count = self.count(id, group);
                    (count > 0).then(|| (count, id.clone()))
                } else {
                    let shared = info.grading.iter().filter(|key| level_grading.contains(key)).count() as u32;
                    (shared > 0).then(|| (shared, id.clone()))
                }
            })
            .collect();
        sources.sort_by(|a, b| display_name(&a.1).cmp(&display_name(&b.1)));
        sources.into_iter().map(|(_, id)| id).collect()
    }

    /// Whether `plan` can be applied to `host` (loading `level`), and why not.
    pub fn check(&self, host: &str, level: &str, plan: &Plan) -> Result<(), String> {
        let info = self.maps.get(level).ok_or_else(|| format!("{} is not installed.", display_name(level)))?;
        for (group, source) in plan {
            if !self.sources(level, host, *group).iter().any(|s| s.eq_ignore_ascii_case(source)) {
                return Err(format!("{} cannot come from {}.", group.label(), display_name(source)));
            }
        }
        let needed = self.streamed_packages(plan).len();
        if needed > info.streams {
            return Err(format!(
                "This mix needs {needed} scenery packages, but {} can only load {} alongside the arena. \
                 Set {} back to Original, or take more groups from the same map.",
                display_name(level),
                info.streams,
                if needed - info.streams == 1 { "a group" } else { "a few groups" },
            ));
        }
        Ok(())
    }
}

/// Size and modification time of the file a package's clean bytes come from. Installs keep it:
/// a backup takes the live file's time, and a restored file takes the backup's.
fn stamp(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    Some(format!("{}:{modified}", meta.len()))
}

fn source_stamp(cooked: &Path, id: &str) -> Option<String> {
    if id.starts_with(CUSTOM_DONOR_PREFIX) {
        return stamp(&custom_donor_path(id).ok()?);
    }
    let live = map_path(cooked, id);
    let backup = backup_path(&live);
    if backup.is_file() { stamp(&backup) } else { stamp(&live) }
}

/// Gives `path` the modification time of `like`, so the catalog still knows the bytes.
fn copy_modified(path: &Path, like: &Path) {
    let time = std::fs::metadata(like).and_then(|meta| meta.modified());
    if let Ok(time) = time {
        if let Ok(file) = std::fs::File::options().write(true).open(path) {
            let _ = file.set_modified(time);
        }
    }
}

/// Scenery packages a host level can stream, see `mix`.
fn stream_budget(level: &UpkPackage) -> usize {
    let slots = scenery::slots(level);
    let extra = scenery::extra_stream_capacity(level);
    if slots.iter().any(|s| scenery::audio_slot(&s.package(level))) {
        1 + extra
    } else if slots.iter().any(|s| s.always_loaded && scenery::visible_slot(&s.package(level))) {
        extra
    } else {
        0
    }
}

/// Playable arenas in the game folder, by file name alone. Nothing is read.
pub fn installed_arenas(cooked: &Path) -> Vec<String> {
    let mut ids: Vec<String> = matching_files(cooked, |name| name.to_ascii_lowercase().ends_with(".upk"))
        .into_iter()
        .filter_map(|path| path.file_stem().and_then(|s| s.to_str()).map(str::to_string))
        .filter(|name| arena_package_name(name))
        .collect();
    ids.sort_by_key(|id| display_name(id).to_ascii_lowercase());
    ids
}

/// The catalog as last saved. Entries whose files changed since are refreshed by `analyze`.
pub fn cached_catalog(state_dir: &Path) -> Option<Catalog> {
    serde_json::from_slice(&std::fs::read(state_dir.join(CATALOG)).ok()?).ok()
}

/// Reads a package for the catalog: like `load_source`, but with the history's file list read
/// once for the whole scan.
fn scan_load(cooked: &Path, id: &str, history: &HashSet<String>) -> Result<UpkPackage, String> {
    if id.starts_with(CUSTOM_DONOR_PREFIX) {
        return load_source(cooked, id);
    }
    let live = map_path(cooked, id);
    let backup = backup_path(&live);
    let bytes = if backup.is_file() {
        std::fs::read(&backup).map_err(|e| e.to_string())?
    } else if history.contains(&format!("{id}.upk").to_ascii_lowercase()) {
        clean_bytes(cooked, id)?
    } else {
        std::fs::read(&live).map_err(|e| e.to_string())?
    };
    UpkPackage::from_bytes(bytes)
}

/// What one read of a map's own package finds.
struct MainScan {
    groups: BTreeMap<Group, u32>,
    arena: bool,
    streams: usize,
    grading: Vec<String>,
    sublevels: Vec<String>,
}

fn scan_main(cooked: &Path, id: &str, history: &HashSet<String>) -> Option<MainScan> {
    let level = scan_load(cooked, id, history).ok()?;
    let custom = id.starts_with(CUSTOM_DONOR_PREFIX);
    let arena = !custom
        && level.exports.iter().any(|e| {
            let class = level.class_of(e);
            let class = strip(&class).to_ascii_lowercase();
            class.contains("goal") || class.contains("playerstart")
        });
    let mut sublevels: Vec<String> = Vec::new();
    if !custom {
        for slot in scenery::slots(&level).into_iter().filter(|s| s.always_loaded) {
            let name = slot.package(&level);
            if scenery::visible_slot(&name)
                && !generated_name(&name)
                && !name.eq_ignore_ascii_case(id)
                && !sublevels.iter().any(|known| known.eq_ignore_ascii_case(&name))
                && map_path(cooked, &name).is_file()
            {
                sublevels.push(name);
            }
        }
    }
    Some(MainScan {
        groups: scenery::group_counts(&level).unwrap_or_default(),
        arena,
        streams: if arena { stream_budget(&level) } else { 0 },
        grading: scenery::grading_properties(&level),
        sublevels,
    })
}

/// Runs `work` over `items` on a few threads; `done` sees each result on the calling thread.
fn parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync, mut done: impl FnMut(&T, R)) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    if items.is_empty() {
        return;
    }
    // each read holds a whole decompressed map, so memory caps the thread count
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(1, 6).min(items.len());
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::channel();
        for _ in 0..threads {
            let (tx, next, work) = (tx.clone(), &next, &work);
            scope.spawn(move || {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else {
                        break;
                    };
                    if tx.send((index, work(item))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for (index, result) in rx {
            done(&items[index], result);
        }
    });
}

/// Reads every map in the game folder and the custom backgrounds folder. Packages whose file
/// is unchanged since the last scan come from the cache, so after the first scan only new or
/// changed files are read, even across Rocket League updates.
pub fn analyze(cooked: &Path, state_dir: &Path, mut progress: impl FnMut(usize, usize, &str)) -> Result<Catalog, String> {
    if !cooked.is_dir() {
        return Err("The configured Rocket League folder does not contain TAGame\\CookedPCConsole.".into());
    }
    let old = cached_catalog(state_dir).unwrap_or_default();
    let mut ids: Vec<String> = matching_files(cooked, |name| name.to_ascii_lowercase().ends_with("_p.upk"))
        .into_iter()
        .filter_map(|path| path.file_stem().and_then(|s| s.to_str()).map(str::to_string))
        .filter(|name| !excluded_package(name))
        .collect();
    if let Ok(dir) = custom_backgrounds_dir() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
            if path.is_file() && (ext == "upk" || ext == "udk") {
                if let Some(file) = path.file_name().and_then(|n| n.to_str()) {
                    ids.push(format!("{CUSTOM_DONOR_PREFIX}{file}"));
                }
            }
        }
    }
    ids.sort_by_key(|id| id.to_ascii_lowercase());

    let mut catalog = Catalog { build: super::backup_guard::build_id(cooked).unwrap_or_default(), ..Catalog::default() };
    let stamps: HashMap<String, Option<String>> = ids.iter().map(|id| (id.clone(), source_stamp(cooked, id))).collect();
    let fresh_package = |name: &str| -> Option<PackageInfo> {
        let known = old.packages.get(name)?;
        (Some(&known.stamp) == source_stamp(cooked, name).as_ref()).then(|| known.clone())
    };

    // maps whose own file and sublevels are unchanged come straight from the cache
    let mut stale = Vec::new();
    for id in &ids {
        let Some(stamp) = stamps[id].clone() else {
            continue;
        };
        let cached = old.maps.get(id).filter(|info| info.stamp == stamp).and_then(|info| {
            let packages: Option<Vec<(String, PackageInfo)>> =
                info.packages.iter().map(|p| fresh_package(p).map(|known| (p.clone(), known))).collect();
            packages.map(|packages| (info.clone(), packages))
        });
        match cached {
            Some((info, packages)) => {
                catalog.packages.extend(packages);
                catalog.maps.insert(id.clone(), info);
            }
            None => stale.push(id.clone()),
        }
    }
    if stale.is_empty() {
        progress(1, 1, "");
        if old.maps.len() != catalog.maps.len() {
            let _ = save_json(&state_dir.join(CATALOG), &catalog);
        }
        return Ok(catalog);
    }

    let history = super::upk_history::changed_files(cooked).unwrap_or_default();
    // An estimate: about one sublevel per map still to read.
    let mut total = stale.len() * 2;
    let mut done = 0;
    progress(done, total, "");
    let mut scanned: Vec<(String, MainScan)> = Vec::new();
    parallel(&stale, |id| scan_main(cooked, id, &history), |id, scan| {
        done += 1;
        progress(done, total, id);
        if let Some(scan) = scan {
            scanned.push((id.clone(), scan));
        }
    });

    // sublevels: shared ones are read once, unchanged ones come from the cache
    let mut wanted: Vec<String> = Vec::new();
    for (_, scan) in &scanned {
        for name in &scan.sublevels {
            if catalog.packages.contains_key(name) || wanted.iter().any(|w| w.eq_ignore_ascii_case(name)) {
                continue;
            }
            match fresh_package(name) {
                Some(known) => {
                    catalog.packages.insert(name.clone(), known);
                }
                None => wanted.push(name.clone()),
            }
        }
    }
    total = done + wanted.len();
    parallel(
        &wanted,
        |name| {
            let stamp = source_stamp(cooked, name)?;
            let package = scan_load(cooked, name, &history).ok()?;
            Some(PackageInfo { groups: scenery::group_counts(&package).unwrap_or_default(), stamp })
        },
        |name, info| {
            done += 1;
            progress(done, total, name);
            if let Some(info) = info {
                catalog.packages.insert(name.clone(), info);
            }
        },
    );

    for (id, scan) in scanned {
        let Some(stamp) = stamps[&id].clone() else {
            continue;
        };
        let mut packages = vec![id.clone()];
        packages.extend(scan.sublevels.into_iter().filter(|name| catalog.packages.contains_key(name)));
        catalog.packages.insert(id.clone(), PackageInfo { groups: scan.groups, stamp: stamp.clone() });
        catalog
            .maps
            .insert(id, MapInfo { packages, arena: scan.arena, streams: scan.streams, grading: scan.grading, stamp });
    }
    progress(total, total, "");
    let _ = save_json(&state_dir.join(CATALOG), &catalog);
    Ok(catalog)
}

// ---------------------------------------------------------------------------------------------
// Share codes: "HBX1." + base64url("h=Host;x=Map;s=Source;...") + "." + CRC-32.

/// A change carried by a share code.
#[derive(Clone, Debug, PartialEq)]
pub struct Shared {
    pub host: String,
    pub map: Option<String>,
    pub background: Plan,
}

pub fn share_code(host: &str, change: &HostChange) -> String {
    use base64::Engine as _;
    let mut parts = vec![format!("h={host}")];
    if let Some(map) = &change.map {
        parts.push(format!("x={map}"));
    }
    for (group, source) in &change.background {
        parts.push(format!("{}={source}", group.code()));
    }
    let payload = parts.join(";");
    format!(
        "{SHARE_PREFIX}{}.{:08x}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload.as_bytes()),
        crc32fast::hash(payload.as_bytes())
    )
}

fn valid_source(id: &str) -> bool {
    match id.strip_prefix(CUSTOM_DONOR_PREFIX) {
        Some(_) => custom_donor_path(id).is_ok(),
        None => validate_name(id).is_ok(),
    }
}

pub fn parse_share_code(code: &str) -> Result<Shared, String> {
    use base64::Engine as _;
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let body = code
        .get(..SHARE_PREFIX.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(SHARE_PREFIX))
        .map(|_| &code[SHARE_PREFIX.len()..])
        .ok_or("That is not a Hebnix arena code. Codes start with HBX1.")?;
    let (data, check) = body.rsplit_once('.').ok_or("The code is incomplete.")?;
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(data)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or("The code is damaged.")?;
    if u32::from_str_radix(check, 16).ok() != Some(crc32fast::hash(payload.as_bytes())) {
        return Err("The code is damaged or incomplete. Copy it again.".into());
    }
    let mut shared = Shared { host: String::new(), map: None, background: Plan::new() };
    for part in payload.split(';').filter(|p| !p.is_empty()) {
        let (key, value) = part.split_once('=').ok_or("The code is damaged.")?;
        match key {
            "h" if validate_name(value).is_ok() => shared.host = value.to_string(),
            "x" if validate_name(value).is_ok() => shared.map = Some(value.to_string()),
            _ => {
                let mut chars = key.chars();
                let group = chars.next().filter(|_| chars.next().is_none()).and_then(Group::from_code);
                // later versions may add groups; unknown ones are skipped
                if let Some(group) = group {
                    if !valid_source(value) {
                        return Err("The code names an invalid map.".into());
                    }
                    shared.background.insert(group, value.to_string());
                }
            }
        }
    }
    if shared.host.is_empty() {
        return Err("The code does not name an arena.".into());
    }
    if shared.map.is_none() && shared.background.is_empty() {
        return Err("The code holds no changes.".into());
    }
    Ok(shared)
}

// ---------------------------------------------------------------------------------------------
// Older builds' changes: restored from their backups, never created.

fn load_legacy(state_dir: &Path) -> Result<LegacyState, String> {
    let path = state_dir.join(LEGACY_MANIFEST);
    if !path.is_file() {
        return Ok(LegacyState::new());
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("Could not read the older background state: {e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("The older background state is invalid: {e}"))
}

fn legacy_undo(cooked: &Path, state: &mut LegacyState, host: &str) -> Result<(), String> {
    let Some(swap) = state.remove(host) else {
        return Ok(());
    };
    // a sublevel two arenas patched comes back once, from whichever backup remains
    for name in std::iter::once(host).chain(swap.patched_sub_levels.iter().map(String::as_str)) {
        let live = map_path(cooked, name);
        let backup = backup_path(&live);
        if backup.is_file() {
            let bytes = std::fs::read(&backup).map_err(|e| e.to_string())?;
            super::upk_history::install_linked(cooked, &live, &bytes, "Restore arena background")
                .map_err(|e| format!("Could not restore {}: {e}", live.display()))?;
            std::fs::remove_file(&backup).map_err(|e| format!("Could not remove backup {}: {e}", backup.display()))?;
        }
    }
    for name in std::iter::once(&swap.copy_name).chain(&swap.extra_copies).filter(|n| !n.is_empty()) {
        let still_needed = state.values().any(|other| {
            other.copy_name.eq_ignore_ascii_case(name) || other.extra_copies.iter().any(|n| n.eq_ignore_ascii_case(name))
        });
        if !still_needed {
            remove_generated(cooked, std::slice::from_ref(name))?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Shared helpers.

pub(super) fn is_gameplay_actor_class(class: &str) -> bool {
    let n = class.to_ascii_lowercase();
    [
        "gameevent", "gameinfo", "goal", "pylon_soccar", "playerstart", "spawnpoint", "spectatorvolume", "trigger",
        "vehiclepickup", "boostpickup",
    ]
    .iter()
    .any(|hint| n.contains(hint))
}

pub(super) fn apply_patches(package: &mut UpkPackage, patches: Vec<Patch>) -> Result<(), String> {
    for (offset, data) in patches {
        package.patch(offset, &data)?;
    }
    Ok(())
}

fn remove_generated(cooked: &Path, names: &[String]) -> Result<(), String> {
    for name in names.iter().filter(|n| generated_name(n) && validate_name(n).is_ok()) {
        let path = map_path(cooked, name);
        if path.exists() {
            std::fs::remove_file(&path).map_err(|e| format!("Could not remove {}: {e}", path.display()))?;
        }
    }
    Ok(())
}

pub fn custom_backgrounds_dir() -> Result<PathBuf, String> {
    let executable = std::env::current_exe().map_err(|e| format!("Could not locate the Hebnix executable: {e}"))?;
    let parent = executable.parent().ok_or("The Hebnix executable has no parent folder")?;
    Ok(parent.join("backgrounds"))
}

fn custom_donor_path(donor: &str) -> Result<PathBuf, String> {
    let file_name = donor.strip_prefix(CUSTOM_DONOR_PREFIX).ok_or("Invalid custom background identifier")?;
    let candidate = Path::new(file_name);
    if candidate.file_name().and_then(|name| name.to_str()) != Some(file_name) || file_name.contains([';', '=']) {
        return Err("Invalid custom background filename.".into());
    }
    let extension = candidate.extension().and_then(|value| value.to_str()).unwrap_or_default();
    if !extension.eq_ignore_ascii_case("upk") && !extension.eq_ignore_ascii_case("udk") {
        return Err("Custom backgrounds must be .upk or .udk files.".into());
    }
    Ok(custom_backgrounds_dir()?.join(candidate))
}

fn load_manifest(state_dir: &Path) -> Result<Manifest, String> {
    let path = state_dir.join(MANIFEST);
    if !path.is_file() {
        return Ok(Manifest::default());
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("Could not read the arena state: {e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("The arena state is invalid: {e}"))
}

fn save_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Could not create the state folder: {e}"))?;
    }
    let temp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| format!("Could not save the arena state: {e}"))?;
    std::fs::write(&temp, bytes).map_err(|e| format!("Could not write the arena state: {e}"))?;
    if path.exists() {
        std::fs::remove_file(path).map_err(|e| format!("Could not replace the arena state: {e}"))?;
    }
    std::fs::rename(&temp, path).map_err(|e| format!("Could not finish the arena state update: {e}"))
}

fn ensure_game_closed(action: &str) -> Result<(), String> {
    if hebnix_sdk::process::detector::rocket_league_running_checked()
        .map_err(|error| format!("Could not verify Rocket League is closed: {error}"))?
    {
        Err(format!("Close Rocket League before {action}."))
    } else {
        Ok(())
    }
}

fn matching_files(cooked: &Path, predicate: impl Fn(&str) -> bool) -> HashSet<PathBuf> {
    std::fs::read_dir(cooked)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.file_name().and_then(|name| name.to_str()).is_some_and(&predicate))
        .collect()
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 96 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        Err("Invalid arena package name.".into())
    } else {
        Ok(())
    }
}

fn map_path(cooked: &Path, name: &str) -> PathBuf {
    crate::game_path::resolve(cooked, format!("{name}.upk"))
}

fn backup_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}{BACKUP_SUFFIX}", path.display()))
}
