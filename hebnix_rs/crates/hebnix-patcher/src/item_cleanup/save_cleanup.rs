//! Closed-game save cleanup. Preflight every file before installing any change.
use hebnix_sdk::save_file::bakkes_code;
use hebnix_sdk::save_file::item_cleanup::plan_cleanup;
use hebnix_sdk::save_file::{loadout_code, loadout_edit};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

fn require_closed() -> Result<(), String> {
    if hebnix_sdk::process::detector::rocket_league_running_checked()? {
        Err("Rocket League restarted; close it and Check Again to finish save cleanup".into())
    } else {
        Ok(())
    }
}
fn regular(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        #[cfg(target_os = "windows")]
use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            #[cfg(target_os = "windows")]
use std::os::windows::io::AsRawHandle;
            #[cfg(target_os = "windows")]
use windows::Win32::Foundation::HANDLE;
            #[cfg(target_os = "windows")]
use windows::Win32::Storage::FileSystem::{
                FILE_ATTRIBUTE_TAG_INFO, FileAttributeTagInfo, GetFileInformationByHandleEx,
            };
            // OneDrive Files On-Demand uses cloud reparse tags even for local
            // files. Allow those while continuing to reject links/junctions.
            let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
            let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
            unsafe {
                GetFileInformationByHandleEx(
                    HANDLE(file.as_raw_handle()),
                    FileAttributeTagInfo,
                    &mut info as *mut _ as *mut _,
                    std::mem::size_of_val(&info) as u32,
                )
            }
            .map_err(|e| e.to_string())?;
            if !is_cloud_reparse_tag(info.ReparseTag) {
                return Err("save path is a reparse point; refusing to follow it".into());
            }
        }
    }
    if !meta.is_file() || meta.len() > 64 * 1024 * 1024 {
        return Err("save is not a supported regular file".into());
    }
    Ok(())
}

fn is_cloud_reparse_tag(tag: u32) -> bool {
    // IO_REPARSE_TAG_CLOUD and CLOUD_1 through CLOUD_F use bits 12..15.
    tag & !0x0000_f000 == 0x9000_001a
}

fn account_filename(path: &Path) -> bool {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("save"))
    {
        return false;
    }
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let mut parts = stem.split('_');
    let base = parts.next().unwrap_or("");
    let valid = (base.len() == 32 && base.bytes().all(|b| b.is_ascii_hexdigit()))
        || ((10..=20).contains(&base.len()) && base.bytes().all(|b| b.is_ascii_digit()));
    valid
        && parts
            .next()
            .is_none_or(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
        && parts.next().is_none()
}
/// Every account save, rotating copies included.
pub(super) fn save_files() -> Result<Vec<PathBuf>, String> { discover() }
fn discover() -> Result<Vec<PathBuf>, String> {
    let docs = hebnix_sdk::utils::paths::documents_dir()
        .ok_or("Cannot locate Rocket League's Documents directory")?;
    let mut paths = Vec::new();
    for relative in [
        hebnix_sdk::utils::constants::SAVE_PATH_STEAM,
        hebnix_sdk::utils::constants::SAVE_PATH_EPIC,
    ] {
        let dir = docs.join(relative);
        if !dir.exists() {
            continue;
        }
        let root = std::fs::canonicalize(&dir).map_err(|e| e.to_string())?;
        for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if !account_filename(&path) {
                continue;
            }
            regular(&path)?;
            let resolved = std::fs::canonicalize(&path).map_err(|e| e.to_string())?;
            if resolved.parent() != Some(root.as_path()) {
                return Err("save escaped its expected directory".into());
            }
            paths.push(resolved);
        }
    }
    // Match exact tracked instance IDs across all accounts and rotations. The
    // global selector can point at an account other than the newest save.
    paths.sort();
    paths.dedup();
    Ok(paths)
}
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())
}
struct Prepared {
    path: PathBuf,
    before: Vec<u8>,
    after: Vec<u8>,
    backup: PathBuf,
    temp: PathBuf,
}
impl Drop for Prepared {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.temp);
    }
}

/// Plans each save with `planner` (`None` = unchanged), then backs up and installs the
/// changed ones. `tag` names the backups. Returns how many saves changed.
fn execute(
    paths: &[PathBuf],
    tag: &str,
    mut check: impl FnMut() -> Result<(), String>,
    mut planner: impl FnMut(&[u8]) -> Result<Option<Vec<u8>>, String>,
) -> Result<usize, String> {
    check()?;
    let mut prepared = Vec::new();
    for path in paths {
        regular(path)?;
        let before = std::fs::read(path).map_err(|e| e.to_string())?;
        let Some(after) = planner(&before).map_err(|e| format!("{}: {e}", path.display()))? else {
            continue;
        };
        let token = format!("{tag}-{:032x}", rand::random::<u128>());
        let name = path
            .file_name()
            .ok_or("invalid save filename")?
            .to_string_lossy();
        let backup = path.with_file_name(format!("{name}.hebnix-{token}.bak"));
        let temp = path.with_file_name(format!("{name}.hebnix-{token}.tmp"));
        prepared.push(Prepared {
            path: path.clone(),
            before,
            after,
            backup,
            temp,
        });
        check()?;
    }
    // Immutable backups and flushed replacement files exist before the first install.
    for p in &prepared {
        check()?;
        write_new(&p.backup, &p.before)?;
        write_new(&p.temp, &p.after)?;
        if std::fs::read(&p.backup).map_err(|e| e.to_string())? != p.before
            || std::fs::read(&p.temp).map_err(|e| e.to_string())? != p.after
        {
            return Err("save backup/staging verification failed".into());
        }
    }
    for p in &prepared {
        check()?;
        regular(&p.path)?;
        // Deny writers while validating the snapshot. Windows requires this
        // handle to close before MoveFileEx can replace the destination.
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            #[cfg(target_os = "windows")]
use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1 | 4);
        }
        let _lock = options
            .open(&p.path)
            .map_err(|e| format!("Save is busy; retry after closing other save editors: {e}"))?;
        if std::fs::read(&p.path).map_err(|e| e.to_string())? != p.before {
            return Err("Save changed during cleanup; originals backed up, Check Again".into());
        }
        check()?;
        drop(_lock);
        super::store::replace(&p.temp, &p.path)?;
        if std::fs::read(&p.path).map_err(|e| e.to_string())? != p.after {
            return Err("Installed save verification failed; recovery backup retained".into());
        }
        check()?;
    }
    check()?;
    Ok(prepared.len())
}
pub fn clear_saved_instances(
    targets: &BTreeSet<String>,
    generation: u64,
) -> Result<String, String> {
    require_closed()?;
    if targets.is_empty() {
        return Ok("No tracked instances require save cleanup.".into());
    }
    let paths = discover()?;
    if paths.is_empty() {
        return Err(
            "No Rocket League account saves found; cannot verify saved-item cleanup".into(),
        );
    }
    let (mut instances, mut slots) = (0, 0);
    let changed = execute(&paths, &format!("clear-{generation}"), require_closed, |raw| {
        let plan = plan_cleanup(raw, targets)?;
        instances += plan.report.inventory_instances;
        slots += plan.report.equipped_slots;
        Ok(plan.report.changed().then_some(plan.bytes))
    })?;
    Ok(format!(
        "Cleaned {changed} save files ({instances} inventory entries, {slots} equipped slots, including rotating copies). Original saves backed up beside each changed file."
    ))
}

/// Live Cosmetics keeps its working state in the game's saved UI values, which
/// the game writes into the account save. None of it is needed across sessions,
/// and older builds left tens of thousands of entries there, which slowed every
/// read in game and every save write. Removes them all from every account save,
/// backing each changed save up beside it. Returns the entries removed.
/// A session leaves a few hundred fixed keys, which the hooks clear at startup;
/// only a real pile-up is worth rewriting (and backing up) the save for.
pub fn clear_hebnix_saved_values() -> Result<usize, String> {
    const PILE_UP: usize = 2000;
    require_closed()?;
    let paths = discover()?;
    let mut removed = 0;
    execute(&paths, "hbxvalues", require_closed, |raw| {
        let plan = hebnix_sdk::save_file::item_cleanup::plan_saved_values_cleanup(raw, "Hbx")?;
        Ok(plan.filter(|(_, count)| *count >= PILE_UP).map(|(bytes, count)| { removed += count; bytes }))
    })?;
    Ok(removed)
}

pub fn loadout_export(path: &Path, position: usize) -> Result<String, String> {
    let raw = read_account_save(path)?;
    loadout_edit::export(&raw, position)
}

/// The account's save file as it is now. Rocket League rotates <id>.save,
/// <id>_1.save and <id>_2.save, so a path picked earlier can vanish: then this
/// is the newest save of the same account.
pub fn account_save(path: &Path) -> Result<PathBuf, String> {
    if path.is_file() { return Ok(path.to_owned()); }
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    let account = stem.split('_').next().unwrap_or(stem);
    path.parent().and_then(|dir| std::fs::read_dir(dir).ok()).into_iter().flatten().flatten()
        .map(|entry| entry.path())
        .filter(|p| p.extension().is_some_and(|e| e == "save") && p.file_stem().and_then(|s| s.to_str())
            .is_some_and(|s| s.split('_').next().unwrap_or(s).eq_ignore_ascii_case(account)))
        .max_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
        .ok_or_else(|| format!("Cannot find the Rocket League save {}.", path.display()))
}

fn read_account_save(path: &Path) -> Result<Vec<u8>, String> {
    let path = account_save(path)?;
    std::fs::read(&path).map_err(|e| format!("Cannot read {}: {e}", path.display()))
}

pub fn loadout_preset(path: &Path, position: usize) -> Result<loadout_code::Preset, String> {
    let raw = read_account_save(path)?;
    loadout_edit::export_preset(&raw, position)
}

pub fn loadout_owned_instances(path: &Path) -> Result<Vec<(i32, u64, u64, i64)>, String> {
    let raw = read_account_save(path)?;
    loadout_edit::owned_instances(&raw)
}

pub fn loadout_order(path: &Path) -> Result<Vec<u32>, String> {
    let raw = read_account_save(path)?;
    loadout_edit::preset_order(&raw)
}

pub fn loadout_export_bakkes(path: &Path, position: usize) -> Result<String, String> {
    let preset = loadout_preset(path, position)?;
    bakkes_code::encode(&bakkes_code::from_preset(&preset)?)
}

pub fn apply_loadout_edit(path: &Path, edit: &loadout_edit::Edit) -> Result<(), String> {
    if hebnix_sdk::process::detector::rocket_league_running_checked()? {
        // The game owns the save while it runs; Live Cosmetics makes the change in game.
        return super::delivery::live_loadout::apply(path, edit);
    }
    let path = account_save(path)?;
    let before = super::reequip::presets(&path);
    edit_closed(&path, edit)?;
    // The edit is saved: a failure here only means a spawned item may come back at login.
    if let Err(error) = before.and_then(|before| super::reequip::remember_edit(&path, &before, edit)) {
        tracing::warn!("items: cannot remember the edited preset: {error}");
    }
    Ok(())
}

/// Edits the save file itself, with the game closed.
pub(super) fn edit_closed(path: &Path, edit: &loadout_edit::Edit) -> Result<(), String> {
    execute(&[account_save(path)?], "loadout", require_closed, |raw| {
        loadout_edit::plan(raw, edit)
    })?;
    Ok(())
}

/// Backups made before adding items carry this tag, so Restore can find them again.
const ADDED_ITEMS_TAG: &str = "additems";

/// Adds the `(product, paint)` pairs the save does not hold yet. Returns how many were added.
/// `finishes` holds the catalog's paint finish product IDs, for their retention fallback.
pub fn add_missing_items(path: &Path, items: Vec<(i32, u8)>, finishes: &BTreeSet<i32>) -> Result<usize, String> {
    if hebnix_sdk::process::detector::rocket_league_running_checked()? {
        return Err(crate::i18n::t("loadouts-close-game"));
    }
    let count = loadout_edit::new_item_count(&std::fs::read(path).map_err(|e| e.to_string())?, &items)?;
    if count > 0 {
        let edit = loadout_edit::Edit::AddMissing(items);
        execute(&[path.to_owned()], ADDED_ITEMS_TAG, require_closed, |raw| loadout_edit::plan(raw, &edit))?;
    }
    // Also when nothing was new, so items added by an earlier build get their rules.
    write_added_item_rules(path, finishes)?;
    Ok(count)
}

/// Where the owning-client display rules for one save's added items are kept.
/// The native inventory session applies them in game, as it does for spawned items.
fn added_item_rules_path(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    super::delivery::folder(&crate::config::base_dir()).join(format!("savefile-rules-{stem}.txt"))
}

/// One `product fallback` line per product the save holds only as added instances.
/// Products the account really owns are left out, so other players keep seeing those.
fn write_added_item_rules(path: &Path, finishes: &BTreeSet<i32>) -> Result<(), String> {
    let owned = loadout_edit::owned_instances(&std::fs::read(path).map_err(|e| e.to_string())?)?;
    let real: BTreeSet<i32> = owned.iter()
        .filter(|(_, upper, lower, _)| *upper != 0 || *lower <= loadout_edit::ADDED_INSTANCE_BASE)
        .map(|(id, ..)| *id).collect();
    let added: BTreeSet<i32> = owned.iter()
        .filter(|(id, upper, lower, _)| *upper == 0 && *lower > loadout_edit::ADDED_INSTANCE_BASE && !real.contains(id))
        .map(|(id, ..)| *id).collect();
    let target = added_item_rules_path(path);
    if added.is_empty() {
        return match std::fs::remove_file(&target) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    let mut text = String::new();
    for id in added {
        let fallback = super::delivery::retention_fallback(i64::from(id), finishes.contains(&id));
        text.push_str(&format!("{id} {fallback}\n"));
    }
    std::fs::create_dir_all(target.parent().ok_or("invalid rules path")?).map_err(|e| e.to_string())?;
    let temp = target.with_extension("txt.tmp");
    std::fs::write(&temp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, &target).map_err(|e| e.to_string())
}

/// Puts back the save as it was before the first added item (the oldest `additems`
/// backup), keeping every backup. The current save is kept beside it first.
pub fn restore_before_added_items(path: &Path) -> Result<String, String> {
    require_closed()?;
    let dir = path.parent().ok_or("invalid save path")?;
    let name = path.file_name().ok_or("invalid save filename")?.to_string_lossy().into_owned();
    let prefix = format!("{name}.hebnix-{ADDED_ITEMS_TAG}-");
    let mut backups: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .filter(|entry| {
            let file = entry.file_name().to_string_lossy().into_owned();
            file.starts_with(&prefix) && file.ends_with(".bak")
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    backups.sort();
    let (_, backup) = backups.into_iter().next().ok_or("No backup from before added items was found next to this save.")?;
    let good = std::fs::read(&backup).map_err(|e| e.to_string())?;
    hebnix_sdk::save_file::load(&backup, false).map_err(|e| format!("The backup {} could not be read: {e}", backup.display()))?;
    regular(path)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // The game rotates `_1`/`_2` copies of the account save; stale edited ones would be picked up again.
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut targets = vec![path.to_owned()];
    targets.extend(["_1", "_2"].map(|n| path.with_file_name(format!("{stem}{n}.save"))).into_iter().filter(|p| p.is_file()));
    for target in &targets {
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        std::fs::copy(target, target.with_file_name(format!("{name}.hebnix-prerestore-{stamp}.bak"))).map_err(|e| e.to_string())?;
    }
    for target in &targets {
        let temp = target.with_extension("save.hebnix-restore.tmp");
        std::fs::write(&temp, &good).map_err(|e| e.to_string())?;
        std::fs::rename(&temp, target).map_err(|e| e.to_string())?;
    }
    match std::fs::remove_file(added_item_rules_path(path)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
        _ => {}
    }
    Ok(backup.display().to_string())
}

pub fn loadout_summaries(path: &Path) -> Result<Vec<(String, i64)>, String> {
    let save = hebnix_sdk::save_file::load(&account_save(path)?, false).map_err(|e| e.to_string())?;
    Ok(save.loadout_sets().into_iter().map(|set| (set.name, set.blue.body())).collect())
}
