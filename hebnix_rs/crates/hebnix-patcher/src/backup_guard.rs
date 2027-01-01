use std::path::Path;
use std::{fs, io::Read};

const INSTALL_MARKER: &str = "hebnix-install-build.sha256";
/// The digest-style build name of an older release, and the package ID it became.
const LEGACY_BUILD: &str = "hebnix-legacy-build.txt";
/// Where backups of files the game has since replaced are moved.
const STALE_DIR: &str = "Stale";
pub const STALE_RESTORE_MESSAGE: &str = "Rocket League files changed. Close Rocket League and run repatch in the Hebnix Console.";

/// The installed game build: the package ID in TAGame.upk's header. The game
/// cooks a new one for every update and Hebnix's script edits keep it. An install
/// without a readable TAGame.upk is told apart by the executable's size and date.
pub fn build_id(cooked_pc: &Path) -> Result<String, String> {
    let root = cooked_pc
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| "Invalid Rocket League CookedPCConsole path".to_string())?;
    let exe = [
        root.join("TAGame")
            .join("Binaries")
            .join("Win64")
            .join("RocketLeague.exe"),
        root.join("Binaries").join("Win64").join("RocketLeague.exe"),
    ]
    .into_iter()
    .find(|path| path.is_file())
    .ok_or_else(|| format!("Could not find RocketLeague.exe below {}", root.display()))?;
    let id = match package_id(&cooked_pc.join("TAGame.upk")) {
        Some((_, guid)) => hex::encode(guid),
        None => {
            let meta = fs::metadata(&exe).map_err(|e| format!("Could not read {}: {e}", exe.display()))?;
            let modified = meta.modified().ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |time| time.as_nanos());
            format!("{:x}-{modified:x}", meta.len())
        }
    };
    adopt_legacy_build(cooked_pc, &exe, &id);
    Ok(id)
}

/// Older releases named a build with a 64 digit digest of the executable. Records
/// made under it still describe this install when the game has not been updated
/// since they were written, so they are carried over to the package ID.
fn adopt_legacy_build(cooked: &Path, exe: &Path, id: &str) {
    let backups = cooked.join("Backups");
    let marker = backups.join(INSTALL_MARKER);
    let Ok(old) = fs::read_to_string(&marker) else { return };
    let old = old.trim().to_owned();
    if old.len() != 64 || !old.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return;
    }
    let modified = |path: &Path| fs::metadata(path).and_then(|meta| meta.modified()).ok();
    if !matches!((modified(exe), modified(&marker)), (Some(exe), Some(saved)) if exe <= saved) {
        return;
    }
    let history = backups.join(super::upk_history::DIR);
    if history.join(&old).is_dir() && !history.join(id).exists()
        && fs::rename(history.join(&old), history.join(id)).is_err()
    {
        return;
    }
    if fs::write(backups.join(LEGACY_BUILD), format!("{old} {id}")).is_ok() {
        let _ = fs::write(&marker, id);
    }
}

/// Whether a saved record was made for the installed build.
pub fn same_build(cooked: &Path, recorded: &str) -> bool {
    let recorded = recorded.trim();
    let Ok(current) = build_id(cooked) else { return false };
    recorded == current
        || fs::read_to_string(cooked.join("Backups").join(LEGACY_BUILD))
            .is_ok_and(|pair| pair.trim().split_once(' ') == Some((recorded, current.as_str())))
}
fn backup_root<'a>(backups_dir: &'a Path) -> &'a Path {
    backups_dir
        .ancestors()
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case("Backups"))
        })
        .unwrap_or(backups_dir)
}

/// Deletes the whole Backups folder and every patch record kept outside it. Patched
/// files stay patched, but Hebnix can no longer restore them, so the game needs
/// Verify game files to get clean ones.
pub fn delete_backups(cooked_pc: &Path) -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() {
        return Err("Close Rocket League before deleting backups.".into());
    }
    delete_records(cooked_pc, &crate::config::base_dir())
}

/// A record left in any of these places describes the old files, and the next
/// patch refuses to run ("changed outside Hebnix") or moves it back into use.
fn delete_records(cooked: &Path, base: &Path) -> Result<(), String> {
    let mut paths = vec![cooked.join("Backups")];
    for feature in ["live-cosmetics", "title_upk", "rank_upk", "slot-ledger"] {
        paths.push(super::shared_state::folder(cooked, feature));
    }
    // Older builds kept these in Hebnix's own folder and adopt them on launch.
    paths.extend([base.join("title_upk"), base.join("rank_upk")]);
    // runtime.ini and inventory/ in the old live-cosmetics folder are live state, not records.
    let old_journal = base.join("state/live-cosmetics");
    if let Ok(entries) = fs::read_dir(&old_journal) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "transaction.json" || name.starts_with("payload-") || name.ends_with(".upk") {
                paths.push(entry.path());
            }
        }
    }
    for path in paths {
        let removed = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
        match removed {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Could not delete {}: {e}", path.display())),
        }
    }
    Ok(())
}

pub(super) fn recorded_build(backups: &Path) -> Result<Option<String>, String> {
    let marker = backups.join(INSTALL_MARKER);
    match fs::read_to_string(&marker) {
        Ok(build) => {
            let build = build.trim();
            if build.is_empty() || !build.bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b'-') {
                return Ok(None);
            }
            Ok(Some(build.to_owned()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Could not read {}: {e}", marker.display())),
    }
}

pub(super) fn initialize_install(cooked: &Path, backups: &Path, build: &str) -> Result<(), String> {
    if !same_build(cooked, build) {
        return Err(STALE_RESTORE_MESSAGE.into());
    }
    let build = build_id(cooked)?;
    fs::create_dir_all(backups)
        .map_err(|e| format!("Could not create {}: {e}", backups.display()))?;
    super::upk_history::replace(&backups.join(INSTALL_MARKER), build.as_bytes())
}

/// A package's version and ID, from its header. None when it can't be read.
pub(super) fn package_id(path: &Path) -> Option<([u8; 4], [u8; 16])> {
    let mut header = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(4096).read_to_end(&mut header))
        .ok()?;
    if !header.starts_with(&[0xc1, 0x83, 0x2a, 0x9e]) {
        return None;
    }
    let guid = super::colours::package_guid(&header).ok()?;
    Some((header[4..8].try_into().ok()?, guid))
}

/// Whether the installed package is neither the one backed up nor anything
/// Hebnix wrote there, so the game replaced it. Hebnix's swaps keep the
/// target's ID; whole custom packages are in the history.
fn is_stale(backup: &Path, live: &Path, written: &[std::path::PathBuf]) -> bool {
    let (Some(saved), Some(installed)) = (package_id(backup), package_id(live)) else {
        return false;
    };
    saved != installed && !written.iter().any(|path| package_id(path) == Some(installed))
}

/// The texture cache and offset a saved region was cut from, from its file name.
fn region_of(name: &str) -> Option<(String, u64)> {
    let stem = name.strip_suffix(".bin")?;
    if let Some(stem) = stem.strip_suffix("_tfc") {
        let (cache, offset) = stem.rsplit_once('_')?;
        return Some((format!("{cache}.tfc"), offset.parse().ok()?));
    }
    let (cache, offset) = stem.rsplit_once('_')?;
    cache.to_ascii_lowercase().ends_with(".tfc").then_some(())?;
    Some((cache.to_owned(), offset.parse().ok()?))
}

/// A cache chunk's magic and unpacked size. A replaced texture keeps both, so a
/// cache which no longer has them at the saved offset was rebuilt by the game.
fn chunk_at(path: &Path, offset: u64) -> Option<([u8; 4], [u8; 4])> {
    use std::io::{Seek, SeekFrom};
    let mut header = [0; 16];
    let mut file = fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.read_exact(&mut header).ok()?;
    Some((header[..4].try_into().ok()?, header[12..].try_into().ok()?))
}

fn region_is_stale(backup: &Path, cache: &Path, offset: u64) -> bool {
    match chunk_at(backup, 0) {
        Some(saved) if saved.0 == [0xc1, 0x83, 0x2a, 0x9e] => cache.is_file() && chunk_at(cache, offset) != Some(saved),
        _ => false,
    }
}

/// Whether the game was updated after `backup` was made.
fn updated_since(cooked: &Path, backup: &Path) -> bool {
    let exe = cooked.parent().and_then(Path::parent).and_then(|root| {
        [root.join("TAGame/Binaries/Win64/RocketLeague.exe"), root.join("Binaries/Win64/RocketLeague.exe")]
            .into_iter()
            .find_map(|path| fs::metadata(path).and_then(|meta| meta.modified()).ok())
    });
    // when the copy was made, not the source's date which a copy keeps
    let made = fs::metadata(backup).and_then(|meta| meta.created().or_else(|_| meta.modified())).ok();
    matches!((exe, made), (Some(exe), Some(made)) if exe > made)
}

/// Sound banks and whole texture caches don't say whether the game replaced them.
/// Their backup is used only while it matches the file or predates no update.
pub(super) fn require_fitting(cooked: &Path, backup: &Path, live: &Path) -> Result<(), String> {
    if !backup.is_file() || !updated_since(cooked, backup) {
        return Ok(());
    }
    if fs::read(backup).ok().zip(fs::read(live).ok()).is_some_and(|(saved, installed)| saved == installed) {
        return Ok(());
    }
    Err(format!(
        "Rocket League was updated after {} was made, and that file can't show whether it still fits. Verify the game files, then delete it.",
        backup.display()
    ))
}

/// Move a backup which no longer fits into this run's folder under Stale.
fn set_aside(root: &Path, to: &Path, path: &Path, what: &str) -> Result<(), String> {
    let moved = to.join(path.strip_prefix(root).map_err(|e| e.to_string())?);
    fs::create_dir_all(moved.parent().unwrap_or(to))
        .and_then(|()| fs::rename(path, &moved))
        .map_err(|e| format!("Could not set aside the old backup {}: {e}", path.display()))?;
    crate::toast::console(format!("[Backups] The game replaced {what}; its old backup was moved to Backups\\{STALE_DIR}"));
    Ok(())
}

fn stale_run(root: &Path) -> std::path::PathBuf {
    root.join(STALE_DIR).join(time::OffsetDateTime::now_utc().unix_timestamp().to_string())
}

/// Set aside a backup its own patch found the game had replaced.
pub(super) fn retire(backups_dir: &Path, path: &Path) -> Result<(), String> {
    let root = backup_root(backups_dir);
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    set_aside(root, &stale_run(root), path, &name)
}

/// Whether anything at all has been set aside.
pub(super) fn any_retired(backups_dir: &Path) -> bool {
    backup_root(backups_dir).join(STALE_DIR).is_dir()
}

/// Move the backups of files the game has replaced out of the way, so they are
/// never written over the new files and each patch takes a new one.
fn retire_stale(cooked: &Path, root: &Path) -> Result<(), String> {
    fn walk(cooked: &Path, root: &Path, dir: &Path, to: &Path) -> Result<(), String> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("Could not inspect {}: {e}", dir.display())),
        };
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                if name != STALE_DIR && name != super::upk_history::DIR {
                    walk(cooked, root, &path, to)?;
                }
                continue;
            }
            if let Some((cache, offset)) = region_of(&name) {
                if region_is_stale(&path, &super::game_path::resolve(cooked, &cache), offset) {
                    set_aside(root, to, &path, &cache)?;
                }
                continue;
            }
            // Dropping a saved length only leaves unused bytes in the cache, while
            // cutting an updated cache to it would destroy game data. Hbx caches are ours.
            if name.ends_with("_APPENDLEN.txt") {
                if !name.starts_with("Hbx") && updated_since(cooked, &path) {
                    set_aside(root, to, &path, &name.replace("_APPENDLEN.txt", ".tfc"))?;
                }
                continue;
            }
            let Some(package) = [".heatseeker-glow.bak", ".bak"]
                .iter()
                .find_map(|suffix| name.strip_suffix(suffix))
                .filter(|package| package.to_ascii_lowercase().ends_with(".upk"))
            else {
                continue;
            };
            let live = super::game_path::resolve(cooked, package);
            // headers only; the history is read for the few which differ
            if !is_stale(&path, &live, &[])
                || !is_stale(&path, &live, &super::upk_history::written_packages(root, package)?)
            {
                continue;
            }
            set_aside(root, to, &path, package)?;
        }
        Ok(())
    }
    let to = stale_run(root);
    walk(cooked, root, root, &to)?;
    super::item_name::retire_replaced(cooked, root, &to)
}

/// Whether `relative` (a path under Backups) was set aside, so the game's file
/// is the original again.
pub(super) fn was_retired(backups_dir: &Path, relative: &Path) -> bool {
    let root = backup_root(backups_dir);
    let inside = backups_dir.strip_prefix(root).unwrap_or(Path::new(""));
    fs::read_dir(root.join(STALE_DIR)).is_ok_and(|runs| {
        runs.flatten().any(|run| run.path().join(inside).join(relative).is_file())
    })
}

fn has_backups(root: &Path) -> Result<bool, String> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("Could not inspect {}: {e}", root.display())),
    };
    for entry in entries {
        let name = entry.map_err(|e| e.to_string())?.file_name();
        if name != INSTALL_MARKER && name != LEGACY_BUILD && name != STALE_DIR {
            return Ok(true);
        }
    }
    Ok(false)
}

/// For patches which read their state from TAGame.upk's UnrealScript and restore
/// nothing from backups, so another build's backups don't stop them. Records the
/// build only while there are no backups, so their own state isn't taken for an
/// old install's.
pub(super) fn claim_if_empty(cooked: &Path, backups_dir: &Path) -> Result<(), String> {
    let root = backup_root(backups_dir);
    if !has_backups(root)? {
        initialize_install(cooked, root, &build_id(cooked)?)?;
    }
    Ok(())
}

fn upk_version(path: &Path) -> Result<Option<[u8; 4]>, String> {
    let mut header = [0; 8];
    let result = fs::File::open(path).and_then(|mut file| file.read_exact(&mut header));
    match result {
        Ok(()) if header[..4] == [0xc1, 0x83, 0x2a, 0x9e] => {
            Ok(Some(header[4..].try_into().unwrap()))
        }
        Ok(()) => Ok(None),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::UnexpectedEof
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(format!("Could not read {}: {error}", path.display())),
    }
}

pub(super) fn different_version(backup: &Path, live: &Path) -> Result<bool, String> {
    let (Some(saved), Some(installed)) = (upk_version(backup)?, upk_version(live)?) else {
        return Ok(false);
    };
    if saved != installed {
        return Ok(true);
    }
    // TAGame patches modify exports in place and retain the package GUID.
    // Cosmetic replacements can legitimately substitute the donor's GUID.
    if live
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("TAGame.upk"))
    {
        fn guid(path: &Path) -> Result<Option<[u8; 16]>, String> {
            let mut header = Vec::new();
            fs::File::open(path)
                .and_then(|file| file.take(4096).read_to_end(&mut header))
                .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
            Ok(super::colours::package_guid(&header).ok())
        }
        return Ok(
            matches!((guid(backup)?, guid(live)?), (Some(saved), Some(installed)) if saved != installed),
        );
    }
    Ok(false)
}

fn changed_backup_versions(
    cooked: &Path,
    dir: &Path,
    tracked: &std::collections::HashSet<String>,
) -> Result<usize, String> {
    let mut changed = 0;
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_dir() && name != super::upk_history::DIR && name != STALE_DIR {
            changed += changed_backup_versions(cooked, &entry.path(), tracked)?;
        } else if kind.is_file() {
            let lower = name.to_ascii_lowercase();
            let package = if lower.ends_with(".upk.bak") {
                &name[..name.len() - ".bak".len()]
            } else if lower.ends_with(".upk") {
                &name
            } else {
                continue;
            };
            if !tracked.contains(&package.to_ascii_lowercase())
                && different_version(&entry.path(), &super::game_path::resolve(cooked, package))?
            {
                changed += 1;
            }
        }
    }
    Ok(changed)
}

/// Check package history even when the executable is unchanged, such as after
/// a launcher verifies files or ships a content-only update.
pub fn update_required(cooked: &Path) -> Result<bool, String> {
    let root = cooked.join("Backups");
    if !has_backups(&root)? {
        return Ok(false);
    }
    let Some(recorded) = recorded_build(&root)? else {
        return Ok(true);
    };
    if !same_build(cooked, &recorded) {
        return Ok(true);
    }
    let (tracked, replaced) = super::upk_history::replaced_packages(cooked, &root, &build_id(cooked)?)?;
    Ok(replaced > 0 || changed_backup_versions(cooked, &root, &tracked)? > 0)
}

/// Set aside whatever backups the game has made stale. The rest still fit, so a
/// patch is never refused for the game version its neighbours were backed up on.
pub fn check_install(cooked: &Path, backups_dir: &Path) -> Result<(), String> {
    retire_stale(cooked, backup_root(backups_dir))?;
    claim_if_empty(cooked, backups_dir)
}

/// Ready a feature's backup folder. Its marker only records that the feature has
/// backed something up; whether a backup still fits is read from the files.
pub fn check(
    cooked_pc: &Path,
    backups_dir: &Path,
    marker_name: &str,
    _has_backups: impl Fn(&str) -> bool,
) -> Result<(), String> {
    check_install(cooked_pc, backups_dir)?;
    fs::create_dir_all(backups_dir)
        .map_err(|e| format!("Could not create {}: {e}", backups_dir.display()))?;
    let marker = backups_dir.join(marker_name);
    fs::write(&marker, build_id(cooked_pc)?)
        .map_err(|e| format!("Could not write {}: {e}", marker.display()))
}

pub fn prepare(
    cooked_pc: &Path,
    backups_dir: &Path,
    marker_name: &str,
    has_backups: impl Fn(&str) -> bool,
) -> Result<(), String> {
    check(cooked_pc, backups_dir, marker_name, has_backups)
}
