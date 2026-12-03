//! Native profile picture hooks. The built-in GFx callback host is created
//! directly; no Workshop menu, map, package, JSON list or feature is required.
use super::upk_package::UpkPackage as RawPackage;
use super::slot_ledger::{Ledger, PROFILE_PICTURES};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    ops::{Deref, DerefMut},
    path::Path,
    time::Instant,
};
const CALLBACK: &str = "GFxData_Workshop_TA.OnEventImageDownloaded";
const PATCH_VERSION: u32 = 6;
#[path = "profile_pictures/native.rs"]
mod native;
#[path = "scoreboard.rs"]
pub(crate) mod scoreboard;
#[path = "name_bridge.rs"]
pub(crate) mod name_bridge;
pub(crate) static PACKAGE_EDIT: std::sync::Mutex<()> = std::sync::Mutex::new(());

// This patch changes payload locations and unused name slots, never object
// identities. Build its symbol table once instead of walking all 135k exports
// for every bytecode operand. Keep the cache local to this patch operation.
struct UpkPackage {
    inner: RawPackage,
    objects: HashMap<String, i32>,
}
impl UpkPackage {
    fn load(path: &Path) -> Result<Self, String> {
        Ok(Self::from_inner(RawPackage::load(path)?))
    }
    fn from_inner(inner: RawPackage) -> Self {
        let import_count = inner.import_debug().len();
        let mut objects = HashMap::with_capacity(inner.exports.len() + import_count);
        for index in (1..=inner.exports.len() as i32).chain((1..=import_count as i32).map(|i| -i)) {
            objects
                .entry(inner.asset_path(index).to_ascii_lowercase())
                .or_insert(index);
        }
        Self { inner, objects }
    }
    fn find_object(&self, path: &str) -> Option<i32> {
        self.objects.get(&path.to_ascii_lowercase()).copied()
    }
}
impl Deref for UpkPackage {
    type Target = RawPackage;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}
impl DerefMut for UpkPackage {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

fn timing(stage: &str, started: Instant) {
    tracing::debug!(
        stage,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "Native avatar patch"
    );
    #[cfg(test)]
    eprintln!(
        "Native avatar patch {stage}: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}

#[derive(Clone, Serialize, Deserialize)]
struct ExportSnapshot {
    path: String,
    original: Vec<u8>,
    patched: Vec<u8>,
}
#[derive(Clone, Serialize, Deserialize)]
struct NameSnapshot {
    index: usize,
    original: String,
    patched: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Receipt {
    version: u32,
    build: String,
    source: String,
    exports: Vec<ExportSnapshot>,
    names: Vec<NameSnapshot>,
    #[serde(default)]
    enabled_sha256: Option<String>,
    #[serde(default)]
    disabled_sha256: Option<String>,
    #[serde(default)]
    active: Option<bool>,
}

pub(crate) fn file_digest(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 128 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(hex::encode(digest.finalize()))
}

fn cooked(game: &Path) -> std::path::PathBuf {
    game.join("TAGame/CookedPCConsole")
}
/// The receipt keeps the package path it was saved with. A Rocket League folder
/// shared between Windows and Linux shows up as `D:\...` on one and `/mnt/...` on
/// the other, so the same build counts as the same package when the file matches.
fn same_package(saved: &str, source: &Path) -> bool {
    if Path::new(saved) == source {
        return true;
    }
    let file = |path: &str| path.rsplit(['/', '\\']).next().unwrap_or_default().to_ascii_lowercase();
    file(saved) == file(&source.to_string_lossy())
}
fn receipt_path(game: &Path) -> std::path::PathBuf {
    cooked(game).join("Backups/ProfilePictures/receipt.json")
}
fn bytes<'a>(package: &'a UpkPackage, path: &str) -> Result<(usize, &'a [u8]), String> {
    let index = object(package, path)? as usize - 1;
    let e = &package.exports[index];
    Ok((
        index,
        &package.image[e.serial_offset..e.serial_offset + e.serial_size],
    ))
}
fn matches(package: &UpkPackage, receipt: &Receipt, on: bool) -> bool {
    receipt
        .names
        .iter()
        .all(|n| package.names.get(n.index) == Some(if on { &n.patched } else { &n.original }))
        && receipt.exports.iter().all(|e| {
            bytes(package, &e.path)
                .is_ok_and(|(_, b)| b == if on { &e.patched } else { &e.original })
        })
}
fn hooks_match(package: &UpkPackage, receipt: &Receipt, on: bool) -> bool {
    receipt.exports.iter().all(|e| {
        bytes(package, &e.path).is_ok_and(|(_, b)| b == if on { &e.patched } else { &e.original })
    })
}
/// Whether a saved name slot now holds another patch's name, or another patch
/// claims it: the saved hooks can no longer be put back as they are.
fn slots_taken(package: &UpkPackage, ledger: &Ledger, receipt: &Receipt) -> bool {
    receipt.names.iter().any(|n| {
        let current = package.names.get(n.index);
        (current != Some(&n.original) && current != Some(&n.patched))
            || ledger.names.iter().any(|c| c.index == n.index && !c.owners.iter().any(|o| o == PROFILE_PICTURES))
    })
}
/// Record what this patch holds once `package` is in its `on` or off state.
fn claim(ledger: &mut Ledger, package: &UpkPackage, receipt: &Receipt, on: bool) -> Result<(), String> {
    if !on {
        ledger.release_names(PROFILE_PICTURES);
        ledger.release_owner(PROFILE_PICTURES);
        return Ok(());
    }
    let names: Vec<_> = receipt.names.iter().map(|n| (n.index, n.original.clone(), n.patched.clone())).collect();
    ledger.record_names(&package.names, PROFILE_PICTURES, &names);
    for e in &receipt.exports {
        ledger.claim_export(&e.path, PROFILE_PICTURES)?;
    }
    Ok(())
}
/// Name what differs so a report shows which patch owns it.
fn foreign_edit(package: &UpkPackage, receipt: &Receipt) -> String {
    let mut drift = Vec::new();
    for n in &receipt.names {
        let current = package.names.get(n.index);
        if current != Some(&n.original) && current != Some(&n.patched) {
            drift.push(format!("name {} is {:?}", n.index, current));
        }
    }
    for e in &receipt.exports {
        if !bytes(package, &e.path).is_ok_and(|(_, b)| b == e.original || b == e.patched) {
            drift.push(format!("{} was edited", e.path));
        }
    }
    let detail = if drift.is_empty() { "the functions are a mix of patched and original code".to_string() } else { drift.join(", ") };
    format!("The profile picture UI functions were changed by another patch ({detail}). Refusing to overwrite them.")
}
fn live_restored_baseline(package: &UpkPackage, receipt: &Receipt) -> bool {
    if !receipt.exports.iter().all(|e| bytes(package, &e.path).is_ok_and(|(_, b)| b == e.original)) { return false; }
    let path = crate::config::base_dir().join("state/live-cosmetics/transaction.json");
    let Some(journal) = fs::read(path).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { return false; };
    receipt.names.iter().all(|name| {
        let Some(current) = package.names.get(name.index) else { return false; };
        current == &name.original || journal["names"].as_array().is_some_and(|names| names.iter().any(|edit|
            edit[0].as_u64() == Some(name.index as u64) && edit[1].as_str() == Some(name.original.as_str()) && edit[2].as_str() == Some(current.as_str())))
    })
}

// Workshop's author-name fix shares our callback host. A package restored by
// another Hebnix feature can have that fix toggled since this receipt was made.
// Accept only an otherwise completely restored avatar patch, and prove the
// entire differing payload equals the saved original after that known edit.
fn restored_workshop_variant(package: &UpkPackage, receipt: &Receipt) -> bool {
    if !receipt
        .names
        .iter()
        .all(|n| package.names.get(n.index) == Some(&n.original))
    {
        return false;
    }
    receipt.exports.iter().all(|export| {
        let Ok((index, actual)) = bytes(package, &export.path) else {
            return false;
        };
        if actual == export.original {
            return true;
        }
        if export.path != "GFxData_Workshop_TA.OnAvatarPersonaHandler" {
            return false;
        }
        let start = package.exports[index].serial_offset;
        [false, true].into_iter().any(|on| {
            let Ok(changes) = super::workshop_menu::avatar_name(package, on) else {
                return false;
            };
            let mut normalized = actual.to_vec();
            for (offset, value) in changes {
                let Some(relative) = offset.checked_sub(start) else {
                    return false;
                };
                let Some(destination) = normalized.get_mut(relative..relative + value.len()) else {
                    return false;
                };
                destination.copy_from_slice(&value);
            }
            normalized == export.original
        })
    })
}
/// Renamed names and hooks (path, patched bytes) in this game's receipt. Only reads;
/// the slot ledger seeds from it.
pub(crate) fn legacy_claims(cooked: &Path) -> Result<Option<(Vec<(usize, String, String)>, Vec<(String, Vec<u8>)>)>, String> {
    let saved: Receipt = match fs::read(cooked.join("Backups/ProfilePictures/receipt.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let names = saved.names.into_iter().map(|n| (n.index, n.original, n.patched)).collect();
    Ok(Some((names, saved.exports.into_iter().map(|e| (e.path, e.patched)).collect())))
}
fn read_receipt(game: &Path) -> Result<Receipt, String> {
    serde_json::from_slice(&fs::read(receipt_path(game)).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}
pub(crate) fn status(game: &Path) -> Result<(bool, bool), String> {
    let source = super::game_path::resolve(&cooked(game), "TAGame.upk");
    let package = UpkPackage::load(&source)?;
    if let Ok(receipt) = read_receipt(game)
        && !receipt.exports.is_empty()
    {
        let on = matches(&package, &receipt, true);
        return Ok((on, on && receipt.version < PATCH_VERSION));
    }
    Ok((native::installed(&package)?, false))
}

pub(super) fn recover_after_update(cooked: &Path, archive: &Path) -> Result<(), String> {
    let source = archive.join("ProfilePictures/receipt.json");
    let destination = cooked.join("Backups/ProfilePictures/receipt.json");
    if destination.is_file() || !source.is_file() {
        return Ok(());
    }
    let saved: Receipt = serde_json::from_slice(&fs::read(source).map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())?;
    let live = super::game_path::resolve(cooked, "TAGame.upk");
    let package = UpkPackage::load(&live)?;
    let live_enabled = matches(&package, &saved, true);
    if live_enabled || matches(&package, &saved, false)
        || restored_workshop_variant(&package, &saved)
    {
        let mut saved = saved;
        saved.build = super::backup_guard::build_id(cooked)?;
        saved.source = live.to_string_lossy().into_owned();
        saved.enabled_sha256 = None;
        saved.disabled_sha256 = None;
        saved.active = Some(live_enabled);
        fs::create_dir_all(destination.parent().unwrap()).map_err(|error| error.to_string())?;
        let bytes = serde_json::to_vec(&saved).map_err(|error| error.to_string())?;
        return super::upk_history::replace(&destination, &bytes);
    }
    if native::installed(&package)? {
        return Err("The installed avatar hooks do not match their archived restore data.".into());
    }
    let was_enabled = saved.active.unwrap_or_else(|| {
        saved.enabled_sha256.is_some() && saved.disabled_sha256.is_none()
    });
    drop(package);
    if was_enabled {
        let game = cooked.parent().and_then(Path::parent).ok_or("Invalid Rocket League path")?;
        set_enabled(game, true)?;
    }
    Ok(())
}

#[cfg(test)]
fn installed(game: &Path) -> Result<bool, String> {
    status(game).map(|(on, _)| on)
}

fn restore_snapshot(package: &mut UpkPackage, saved: &Receipt) -> Result<(), String> {
    for item in &saved.exports {
        let (index, _) = bytes(package, &item.path)?;
        package.replace_export_payload(index, &item.original)?;
    }
    package.rename_names_same_size(
        &saved
            .names
            .iter()
            .map(|n| (n.index, n.original.clone()))
            .collect::<Vec<_>>(),
    )
}
fn create_receipt(
    package: &mut UpkPackage,
    ledger: &mut Ledger,
    build: String,
    source: String,
) -> Result<Receipt, String> {
    let originals = native::TARGETS
        .iter()
        .map(|path| {
            let (index, payload) = bytes(&package, path)?;
            Ok((index, payload.to_vec()))
        })
        .collect::<Result<HashMap<_, _>, String>>()?;
    let changes = native::patch(package, ledger)?;
    let exports = changes
        .exports
        .iter()
        .map(|index| {
            let path = package.asset_path(*index as i32 + 1);
            Ok(ExportSnapshot {
                original: originals
                    .get(index)
                    .ok_or("Unexpected profile picture patch target")?
                    .clone(),
                patched: bytes(&package, &path)?.1.to_vec(),
                path,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let names = changes
        .renamed
        .iter()
        .map(|(old, new)| NameSnapshot {
            index: package
                .names
                .iter()
                .position(|n| n == new)
                .expect("renamed name exists"),
            original: old.clone(),
            patched: new.clone(),
        })
        .collect();
    Ok(Receipt {
        version: PATCH_VERSION,
        build,
        source,
        exports,
        names,
        enabled_sha256: None,
        disabled_sha256: None,
        active: None,
    })
}
fn check_closed() -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() {
        Err("Close Rocket League before changing native profile pictures.".into())
    } else {
        Ok(())
    }
}

type WorkshopValues = fn(&RawPackage, bool) -> Result<Vec<(usize, Vec<u8>)>, String>;

// Both features use OnAvatarPersonaHandler. Workshop must inspect/edit its
// original payload, not the avatar request dispatcher that replaces it.
fn workshop_baseline(directory: &Path) -> Result<(UpkPackage, Option<(Receipt, bool)>), String> {
    let source = super::game_path::resolve(directory, "TAGame.upk");
    let mut package = UpkPackage::load(&source)?;
    let path = directory.join("Backups/ProfilePictures/receipt.json");
    if !path.is_file() {
        return Ok((package, None));
    }
    let saved: Receipt = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if !(1..=PATCH_VERSION).contains(&saved.version) || Path::new(&saved.source) != source {
        return Err("The avatar snapshot does not belong to this game package.".into());
    }
    let enabled = matches(&package, &saved, true);
    if enabled {
        restore_snapshot(&mut package, &saved)?;
    } else if !matches(&package, &saved, false) && !restored_workshop_variant(&package, &saved) && !live_restored_baseline(&package, &saved) {
        return Err(foreign_edit(&package, &saved));
    }
    Ok((package, Some((saved, enabled))))
}

#[cfg(test)]
fn workshop_status(directory: &Path, values: WorkshopValues) -> Result<bool, String> {
    let (package, _) = workshop_baseline(directory)?;
    Ok(values(&package, true)?
        .iter()
        .all(|(at, value)| package.image.get(*at..*at + value.len()) == Some(value.as_slice())))
}

pub(super) fn edit_workshop(
    directory: &Path,
    values: WorkshopValues,
    on: bool,
) -> Result<(), String> {
    edit_workshop_with_lan(directory, values, on, None).map(|_| ())
}

/// Like `edit_workshop`, and also sets the Workshop LAN mode in the same
/// TAGame.upk write, so the package is loaded and saved once. A LAN mode that
/// cannot be applied does not stop the Workshop edit; its error is returned
/// as `Ok(Some(error))`.
pub(super) fn edit_workshop_with_lan(
    directory: &Path,
    values: WorkshopValues,
    on: bool,
    lan_mode: Option<&str>,
) -> Result<Option<String>, String> {
    let _lock = PACKAGE_EDIT.lock().map_err(|e| e.to_string())?;
    edit_workshop_checked(directory, values, on, lan_mode, check_closed)
}

fn edit_workshop_checked(
    directory: &Path,
    values: WorkshopValues,
    on: bool,
    lan_mode: Option<&str>,
    ensure_closed: impl Fn() -> Result<(), String>,
) -> Result<Option<String>, String> {
    ensure_closed()?;
    let source = super::game_path::resolve(directory, "TAGame.upk");
    let source_digest = file_digest(&source)?;
    let (mut package, previous) = workshop_baseline(directory)?;
    let mut ledger = super::slot_ledger::open(directory, &package)?;
    if let Some((saved, _)) = &previous {
        if saved.build != super::backup_guard::build_id(directory)? {
            return Err("Rocket League changed since the avatar snapshot was saved.".into());
        }
    }
    let freeplay = super::workshop_menu::read_solo_preferences(directory).0;
    let freeplay_changed = super::workshop_host::edit_freeplay_bundle(&mut package, on, freeplay)?;
    // Shared loader names depend on the final hook set, including removal.
    let changes = values(&package, on)?;
    let workshop_changed = changes
        .iter()
        .any(|(at, value)| package.image.get(*at..*at + value.len()) != Some(value.as_slice()));
    let credentials_changed = super::workshop_host::edit_lan_credentials(&mut package, on)?;
    let menu_changed = workshop_changed || freeplay_changed || credentials_changed;
    if menu_changed {
        // Keep the parsed name table in sync before native bytecode is generated.
        super::workshop_menu::rename_names(&mut package, on)?;
        for (at, value) in changes {
            package.patch(at, &value)?;
        }
    }
    // The LAN functions are edited after the menu, as a separate set_mode
    // call would see them. stage_mode leaves the package alone on error.
    let mut lan_error = None;
    let lan = match lan_mode {
        Some(mode) => super::workshop_lan_trial::stage_mode(&mut package, directory, mode)
            .unwrap_or_else(|error| {
                lan_error = Some(error);
                None
            }),
        None => None,
    };
    if !menu_changed && lan.is_none() {
        return Ok(lan_error);
    }
    let mut updated = if let Some((saved, enabled)) = previous {
        let receipt = create_receipt(&mut package, &mut ledger, saved.build, saved.source)?;
        if !enabled {
            restore_snapshot(&mut package, &receipt)?;
        }
        claim(&mut ledger, &package, &receipt, enabled)?;
        Some((receipt, enabled))
    } else {
        None
    };
    let expected_names = package.names.clone();
    let fingerprints: Vec<[u8; 32]> = package
        .exports
        .iter()
        .map(|e| {
            Sha256::digest(&package.image[e.serial_offset..e.serial_offset + e.serial_size]).into()
        })
        .collect();
    let temporary = source.with_extension("workshop.tmp");
    package.save_fast(&temporary)?;
    drop(package);
    let mut check = UpkPackage::load(&temporary)?;
    if check.names != expected_names
        || check.exports.len() != fingerprints.len()
        || check
            .exports
            .iter()
            .zip(&fingerprints)
            .any(|(e, expected)| {
                let actual: [u8; 32] =
                    Sha256::digest(&check.image[e.serial_offset..e.serial_offset + e.serial_size])
                        .into();
                &actual != expected
            })
    {
        let _ = fs::remove_file(&temporary);
        return Err("Workshop/avatar package validation failed.".into());
    }
    if let Some((saved, enabled)) = &updated {
        if !matches(&check, saved, *enabled) {
            return Err("Avatar hooks failed Workshop staging validation.".into());
        }
        if *enabled {
            restore_snapshot(&mut check, saved)?;
        }
    }
    if super::workshop_host::edit_freeplay_bundle(&mut check, on, freeplay)?
        || super::workshop_host::edit_lan_credentials(&mut check, on)?
        || !values(&check, on)?
        .iter()
        .all(|(at, value)| check.image.get(*at..*at + value.len()) == Some(value.as_slice()))
    {
        return Err("Workshop settings failed avatar staging validation.".into());
    }
    drop(check);
    if let Some(lan) = &lan {
        // persist the LAN originals before writing the game package
        lan.persist_originals()?;
    }
    let staged_digest = file_digest(&temporary)?;
    ensure_closed()?;
    if file_digest(&source)? != source_digest {
        return Err("Another operation changed TAGame.upk. Try again.".into());
    }
    if let Some((saved, enabled)) = &mut updated {
        saved.active = Some(*enabled);
        if *enabled {
            saved.enabled_sha256 = Some(staged_digest);
        } else {
            saved.disabled_sha256 = Some(staged_digest);
        }
        fs::write(
            directory.join("Backups/ProfilePictures/receipt.json"),
            serde_json::to_vec_pretty(saved).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    }
    ledger.save(directory)?;
    fs::rename(&temporary, &source).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(temporary);
    if let Some(lan) = lan {
        lan.commit()?;
    }
    Ok(lan_error)
}
pub fn set_enabled(game: &Path, on: bool) -> Result<String, String> {
    let _lock = PACKAGE_EDIT.lock().map_err(|e| e.to_string())?;
    set_enabled_checked(game, on, check_closed)
}
fn set_enabled_checked(
    game: &Path,
    on: bool,
    ensure_closed: impl Fn() -> Result<(), String>,
) -> Result<String, String> {
    let started = Instant::now();
    ensure_closed()?;
    let directory = cooked(game);
    let source = super::game_path::resolve(&directory, "TAGame.upk");
    let build = super::backup_guard::build_id(&directory)?;
    let source_digest = file_digest(&source)?;
    let receipt = if receipt_path(game).exists() {
        Some(read_receipt(game)?)
    } else {
        None
    };
    let mut upgrading = on && receipt.as_ref().is_some_and(|r| r.version < PATCH_VERSION);
    if let Some(saved) = &receipt {
        if !(1..=PATCH_VERSION).contains(&saved.version)
            || saved.build != build
            || !same_package(&saved.source, &source)
        {
            return Err("Rocket League changed since this profile picture patch was saved. Its old backup will not be restored.".into());
        }
        let known_digest = if on {
            &saved.enabled_sha256
        } else {
            &saved.disabled_sha256
        };
        if !upgrading && known_digest.as_ref() == Some(&source_digest) {
            timing("verified unchanged package", started);
            return Ok(if on {
                "Native profile pictures are enabled."
            } else {
                "Native profile pictures are disabled."
            }
            .into());
        }
    }
    let cache_scope = format!("profile-pictures-v{PATCH_VERSION}-{on}");
    if !upgrading {
        if let Some(saved) = &receipt {
            let wanted = if on { &saved.enabled_sha256 } else { &saved.disabled_sha256 };
            if let Some(bytes) = super::package_cache::get(&cache_scope, &source_digest)
                .filter(|bytes| wanted.as_ref().is_some_and(|wanted| hex::encode(Sha256::digest(bytes)) == *wanted)) {
                ensure_closed()?;
                if file_digest(&source)? != source_digest { return Err("Game package changed during cached avatar preparation".into()); }
                let mut saved = saved.clone(); saved.active = Some(on);
                super::upk_history::replace(&receipt_path(game), &serde_json::to_vec_pretty(&saved).map_err(|e| e.to_string())?)?;
                ensure_closed()?;
                super::upk_history::replace(&source, &bytes)?;
                timing("restored verified cached package", started);
                return Ok(if on { "Native profile pictures enabled." } else { "Native profile pictures disabled." }.into());
            }
        }
    }
    let mut package = UpkPackage::load(&source)?;
    timing("load and index", started);
    let mut ledger = super::slot_ledger::open(&directory, &package)?;
    if let Some(saved) = &receipt {
        if matches(&package, saved, on) && !upgrading {
            return Ok(if on {
                "Native profile pictures are enabled."
            } else {
                "Native profile pictures are disabled."
            }
            .into());
        }
        if on && !upgrading && hooks_match(&package, saved, false) && slots_taken(&package, &ledger, saved) {
            // Another patch took one of our name slots while we were off. Our hooks
            // call names by slot index, so plan new slots and rebuild the hooks.
            upgrading = true;
        } else if !matches(&package, saved, !on) && !(upgrading && matches(&package, saved, true)) {
            if restored_workshop_variant(&package, saved) || live_restored_baseline(&package, saved) {
                if !on {
                    return Ok("Native profile pictures are disabled.".into());
                }
                // Generate a fresh receipt from the current restored package,
                // preserving its current Workshop author-name setting on undo.
                upgrading = true;
            } else {
                return Err(foreign_edit(&package, saved));
            }
        }
    } else {
        if native::installed(&package)? {
            // An existing patch only needs the runtime on enable. Restoring
            // its original code still requires the installation's snapshot.
            if on {
                return Ok("Native profile pictures are already enabled.".into());
            }
            return Err("The avatar patch is active, but its recovery snapshot is missing.".into());
        }
        if !on {
            return Ok("Native profile pictures are disabled.".into());
        }
    }
    // Fingerprint unchanged payloads once, rather than retaining/reloading a
    // second decompressed package. Validation still checks every export.
    let fingerprints: Vec<[u8; 32]> = package
        .exports
        .iter()
        .map(|entry| {
            Sha256::digest(
                &package.image[entry.serial_offset..entry.serial_offset + entry.serial_size],
            )
            .into()
        })
        .collect();
    if upgrading {
        let previous = receipt.as_ref().ok_or("Missing previous avatar receipt")?;
        if matches(&package, previous, true) {
            restore_snapshot(&mut package, previous)?;
        }
    }
    let mut saved = if on && receipt.is_some() && !upgrading {
        let saved = receipt.expect("receipt checked");
        package.rename_names_same_size(
            &saved
                .names
                .iter()
                .map(|n| (n.index, n.patched.clone()))
                .collect::<Vec<_>>(),
        )?;
        for item in &saved.exports {
            let (index, _) = bytes(&package, &item.path)?;
            package.replace_export_payload(index, &item.patched)?;
        }
        saved
    } else if on {
        create_receipt(&mut package, &mut ledger, build, source.to_string_lossy().into())?
    } else {
        let saved = receipt.ok_or("No profile picture snapshot exists")?;
        for item in &saved.exports {
            let (index, _) = bytes(&package, &item.path)?;
            package.replace_export_payload(index, &item.original)?;
        }
        package.rename_names_same_size(
            &saved
                .names
                .iter()
                .map(|n| (n.index, n.original.clone()))
                .collect::<Vec<_>>(),
        )?;
        saved
    };
    claim(&mut ledger, &package, &saved, on)?;
    timing("prepare hooks", started);
    let temporary = source.with_extension("profile-pictures.tmp");
    package.save_fast(&temporary)?;
    timing("save package", started);
    let targets: HashSet<_> = saved
        .exports
        .iter()
        .map(|e| object(&package, &e.path).map(|i| i as usize - 1))
        .collect::<Result<_, _>>()?;
    drop(package);
    let check = UpkPackage::load(&temporary)?;
    if !matches(&check, &saved, on) {
        let _ = fs::remove_file(&temporary);
        return Err("Profile picture package validation failed.".into());
    }
    // Every untouched export must survive. Name-table edits are restricted to
    // unused slots and preserve indices and the total serialized table size.
    if check.exports.len() != fingerprints.len() {
        let _ = fs::remove_file(&temporary);
        return Err("Profile picture staging changed the export count.".into());
    }
    for (index, expected) in fingerprints.iter().enumerate() {
        if targets.contains(&index) {
            continue;
        }
        let after = &check.exports[index];
        let actual: [u8; 32] = Sha256::digest(
            &check.image[after.serial_offset..after.serial_offset + after.serial_size],
        )
        .into();
        if *expected != actual {
            let _ = fs::remove_file(&temporary);
            return Err(format!(
                "Profile picture staging changed unrelated export {}",
                check.asset_path(index as i32 + 1)
            ));
        }
    }
    timing("validate every export", started);
    drop(check);
    let staged_digest = file_digest(&temporary)?;
    if on {
        saved.enabled_sha256 = Some(staged_digest);
    } else {
        saved.disabled_sha256 = Some(staged_digest);
    }
    saved.active = Some(on);
    ensure_closed()?;
    if file_digest(&source)? != source_digest {
        let _ = fs::remove_file(&temporary);
        return Err("Another operation changed the game package while profile pictures were being prepared. Try again.".into());
    }
    ledger.save(&directory)?;
    let path = receipt_path(game);
    fs::create_dir_all(path.parent().ok_or("Invalid receipt path")?).map_err(|e| e.to_string())?;
    super::upk_history::replace(&path, &serde_json::to_vec_pretty(&saved).map_err(|e| e.to_string())?)?;
    let staged = fs::read(&temporary).map_err(|e| e.to_string())?;
    super::package_cache::remember(&cache_scope, &source_digest, &staged);
    ensure_closed()?;
    if file_digest(&source)? != source_digest { return Err("Game package changed while caching avatar preparation".into()); }
    super::upk_history::replace(&source, &staged)?;
    let _ = fs::remove_file(temporary);
    timing("complete", started);
    Ok(if on {
        "Native profile pictures enabled. Start Rocket League to load player pictures."
    } else {
        "Native profile pictures disabled. Other game patches were preserved."
    }
    .into())
}
#[derive(Clone, Default)]
struct Code {
    bytes: Vec<u8>,
    refs: usize,
}
impl Code {
    fn raw(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.to_vec(),
            refs: 0,
        }
    }
    fn reference(mut self, value: i32) -> Self {
        self.bytes.extend(value.to_le_bytes());
        self.refs += 1;
        self
    }
    fn then(mut self, other: Self) -> Self {
        self.bytes.extend(other.bytes);
        self.refs += other.refs;
        self
    }
    fn memory(&self) -> usize {
        self.bytes.len() + 4 * self.refs
    }
}

fn object(package: &UpkPackage, path: &str) -> Result<i32, String> {
    package
        .find_object(path)
        .ok_or_else(|| format!("Missing object: {path}"))
}
fn variable(package: &UpkPackage, token: u8, path: &str) -> Result<Code, String> {
    Ok(Code::raw(&[token]).reference(object(package, path)?))
}
fn context(receiver: Code, expression: Code, return_property: i32) -> Result<Code, String> {
    let skip = u16::try_from(expression.memory()).map_err(|_| "Context too large")?;
    Ok(Code::raw(&[0x5e, 0x19, 0x00])
        .then(receiver)
        .then(Code::raw(&skip.to_le_bytes()))
        .reference(return_property)
        .then(Code::raw(&[0x00]))
        .then(expression))
}
fn static_context(
    package: &UpkPackage,
    class: &str,
    expression: Code,
    return_property: i32,
) -> Result<Code, String> {
    let skip = u16::try_from(expression.memory()).map_err(|_| "Static context too large")?;
    Ok(Code::raw(&[0x5e, 0x12, 0x00, 0x20])
        .reference(object(package, class)?)
        .then(Code::raw(&skip.to_le_bytes()))
        .reference(return_property)
        .then(Code::raw(&[0]))
        .then(expression))
}
fn image_texture(package: &UpkPackage) -> Result<Code, String> {
    Ok(Code::raw(&[0x35])
        .reference(object(
            package,
            "IpDrv.OnlineImageDownloaderWeb.OnlineImageDownload.Texture",
        )?)
        .reference(object(
            package,
            "IpDrv.OnlineImageDownloaderWeb.OnlineImageDownload",
        )?)
        .then(Code::raw(&[0x00, 0x00]))
        .then(variable(package, 0x2b, &format!("{CALLBACK}.Image"))?))
}
fn field(package: &UpkPackage, receiver: Code, path: &str) -> Result<Code, String> {
    context(
        receiver,
        variable(package, 0x01, path)?,
        object(package, path)?,
    )
}
fn data_row(package: &UpkPackage, class: &str) -> Result<Code, String> {
    let store = field(
        package,
        variable(package, 0x01, "ProjectX.GFxDataRow_X.Shell")?,
        "ProjectX.GFxShell_X.DataStore",
    )?;
    let get = Code::raw(&[0x1c])
        .reference(object(package, "ProjectX.GFxDataStore_X.GetObject")?)
        .then(Code::raw(&[0x20]).reference(object(package, class)?))
        .then(Code::raw(&[0x48, 0x16]));
    Ok(Code::raw(&[0x2e])
        .reference(object(package, class)?)
        .then(context(
            store,
            get,
            object(package, "ProjectX.GFxDataStore_X.GetObject.ReturnValue")?,
        )?))
}
fn validate(code: &Code) -> Result<(), String> {
    struct Parser<'a> {
        b: &'a [u8],
        at: usize,
        refs: usize,
    }
    impl Parser<'_> {
        fn take(&mut self, n: usize) -> Result<&[u8], String> {
            let end = self.at.checked_add(n).ok_or("Bytecode overflow")?;
            let result = self
                .b
                .get(self.at..end)
                .ok_or_else(|| format!("Truncated bytecode at {}", self.at))?;
            self.at = end;
            Ok(result)
        }
        fn reference(&mut self) -> Result<(), String> {
            self.take(4)?;
            self.refs += 1;
            Ok(())
        }
        fn parameters(&mut self, depth: usize) -> Result<(), String> {
            loop {
                match self.b.get(self.at) {
                    Some(0x16) => {
                        self.at += 1;
                        return Ok(());
                    }
                    None => return Err("Unterminated function parameters".into()),
                    _ => self.expression(depth + 1)?,
                }
            }
        }
        fn expression(&mut self, depth: usize) -> Result<(), String> {
            if depth > 64 {
                return Err("Bytecode nesting exceeds limit".into());
            }
            let token = self.take(1)?[0];
            match token {
                0x01 | 0x20 | 0x2b => self.reference()?,
                0x04 | 0x5e => self.expression(depth + 1)?,
                0x0f => {
                    self.expression(depth + 1)?;
                    self.expression(depth + 1)?;
                }
                0x12 | 0x19 => {
                    self.take(1)?;
                    self.expression(depth + 1)?;
                    let skip = u16::from_le_bytes(self.take(2)?.try_into().unwrap()) as usize;
                    self.reference()?;
                    self.take(1)?;
                    let start = self.at;
                    let refs = self.refs;
                    self.expression(depth + 1)?;
                    if self.at - start + 4 * (self.refs - refs) != skip {
                        return Err("Context skip/memory size mismatch".into());
                    }
                }
                0x1b => {
                    self.take(8)?;
                    self.parameters(depth + 1)?;
                }
                0x1c => {
                    self.reference()?;
                    self.parameters(depth + 1)?;
                }
                0x1f => while self.take(1)?[0] != 0 {},
                0x2e => {
                    self.reference()?;
                    self.expression(depth + 1)?;
                }
                0x35 => {
                    self.reference()?;
                    self.reference()?;
                    self.take(2)?;
                    self.expression(depth + 1)?;
                }
                0x38 => {
                    self.take(1)?;
                    self.expression(depth + 1)?;
                }
                0x43 => {
                    self.take(8)?;
                    self.reference()?;
                }
                0x45 => {
                    self.expression(depth + 1)?;
                    let yes_skip = u16::from_le_bytes(self.take(2)?.try_into().unwrap()) as usize;
                    let start = self.at;
                    let refs = self.refs;
                    self.expression(depth + 1)?;
                    if self.at - start + 4 * (self.refs - refs) != yes_skip {
                        return Err("Conditional true skip/memory size mismatch".into());
                    }
                    let no_skip = u16::from_le_bytes(self.take(2)?.try_into().unwrap()) as usize;
                    let start = self.at;
                    let refs = self.refs;
                    self.expression(depth + 1)?;
                    if self.at - start + 4 * (self.refs - refs) != no_skip {
                        return Err("Conditional false skip/memory size mismatch".into());
                    }
                }
                0x57 => {
                    match self.take(1)?[0] {
                        0x00 => {
                            if self.take(1)?[0] != 0 { return Err("Unsupported array element mode".into()); }
                            self.expression(depth + 1)?;
                            self.expression(depth + 1)?;
                        }
                        0x01 => self.expression(depth + 1)?,
                        0x28 => {
                            self.expression(depth + 1)?;
                            self.take(2)?;
                            self.parameters(depth + 1)?;
                        }
                        _ => return Err("Unsupported array token".into()),
                    }
                }
                0x2a => (),
                0x2c => {
                    self.take(1)?;
                }
                0x1d => {
                    self.take(4)?;
                }
                0x0b | 0x17 | 0x25 | 0x27 | 0x28 | 0x48 | 0x4c => (),
                0x80..=0xff => self.parameters(depth + 1)?,
                _ => {
                    return Err(format!(
                        "Unsupported proof token {token:02x} at {}",
                        self.at - 1
                    ));
                }
            }
            Ok(())
        }
    }
    let mut parser = Parser {
        b: &code.bytes,
        at: 0,
        refs: 0,
    };
    while parser.at < parser.b.len() {
        parser.expression(0)?;
    }
    if parser.refs != code.refs {
        return Err("Bytecode reference count mismatch".into());
    }
    Ok(())
}

fn name(package: &UpkPackage, value: &str) -> Result<Code, String> {
    let index = package
        .names
        .iter()
        .position(|n| n == value)
        .ok_or_else(|| format!("Missing name: {value}"))?;
    Ok(Code::raw(&[(index as u32).to_le_bytes(), [0; 4]].concat()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reported failure: disabling hands our slots back, Live Cosmetics takes
    /// them, and re-enabling refused with "changed by another patch". It must plan
    /// new slots and leave Live Cosmetics' names alone.
    #[test]
    #[ignore = "requires HEBNIX_UPK_TEST_SOURCE pointing to an unpatched TAGame.upk"]
    fn reenable_after_live_cosmetics_took_slots() {
        let root = std::env::temp_dir().join(format!("hebnix-native-avatar-{}-{}", std::process::id(), rand::random::<u64>()));
        let directory = cooked(&root);
        fs::create_dir_all(&directory).unwrap();
        fs::create_dir_all(root.join("Binaries/Win64")).unwrap();
        fs::write(root.join("Binaries/Win64/RocketLeague.exe"), b"test build fingerprint").unwrap();
        let live = directory.join("TAGame.upk");
        fs::copy(std::env::var_os("HEBNIX_UPK_TEST_SOURCE").expect("test package path"), &live).unwrap();
        set_copy_enabled(&root, true).unwrap();
        let first = read_receipt(&root).unwrap();
        set_copy_enabled(&root, false).unwrap();
        // Live Cosmetics installs its names while Profile Pictures is off.
        let mut package = UpkPackage::load(&live).unwrap();
        let mut ledger = super::super::slot_ledger::open(&directory, &package).unwrap();
        let theirs = crate::patcher::live_cosmetics::prepare_names_for_test(&mut package, &mut ledger).unwrap();
        assert!(theirs.iter().any(|(i, ..)| first.names.iter().any(|n| n.index == *i)), "the freed slots were taken, as reported");
        ledger.save(&directory).unwrap();
        package.save_fast(&live).unwrap();
        drop(package);
        set_copy_enabled(&root, true).unwrap();
        let package = UpkPackage::load(&live).unwrap();
        let again = read_receipt(&root).unwrap();
        assert!(matches(&package, &again, true));
        assert!(theirs.iter().all(|(i, _, name)| package.names[*i] == *name), "Live Cosmetics' names are untouched");
        assert!(again.names.iter().all(|n| !theirs.iter().any(|(i, ..)| *i == n.index)));
        drop(package);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires HEBNIX_AVATAR_TEST_PACKAGE pointing to an already patched TAGame.upk"]
    fn enable_already_patched_package_without_receipt() {
        let source = std::env::var_os("HEBNIX_AVATAR_TEST_PACKAGE").unwrap();
        let root = std::env::temp_dir().join(format!(
            "hebnix-native-avatar-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let directory = cooked(&root);
        fs::create_dir_all(&directory).unwrap();
        fs::create_dir_all(root.join("Binaries/Win64")).unwrap();
        fs::write(
            root.join("Binaries/Win64/RocketLeague.exe"),
            b"test build fingerprint",
        )
        .unwrap();
        let package = directory.join("TAGame.upk");
        fs::copy(source, &package).unwrap();
        let before = file_digest(&package).unwrap();

        assert!(installed(&root).unwrap());
        set_copy_enabled(&root, true).unwrap();
        assert!(
            set_copy_enabled(&root, false)
                .unwrap_err()
                .contains("snapshot is missing")
        );
        assert_eq!(file_digest(&package).unwrap(), before);
        assert!(!receipt_path(&root).exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires HEBNIX_AVATAR_INSPECT_GAME with enabled avatars; operates only on a temporary copy"]
    fn workshop_and_enabled_avatars_round_trip() {
        let source_root = std::env::var_os("HEBNIX_AVATAR_INSPECT_GAME").expect("game path");
        let source_root = Path::new(&source_root);
        let root = std::env::temp_dir().join(format!(
            "hebnix-native-avatar-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let directory = cooked(&root);
        fs::create_dir_all(receipt_path(&root).parent().unwrap()).unwrap();
        fs::create_dir_all(root.join("Binaries/Win64")).unwrap();
        fs::write(
            root.join("Binaries/Win64/RocketLeague.exe"),
            b"test build fingerprint",
        )
        .unwrap();
        let source = directory.join("TAGame.upk");
        fs::copy(
            super::super::game_path::resolve(&cooked(source_root), "TAGame.upk"),
            &source,
        )
        .unwrap();
        let mut saved = read_receipt(source_root).unwrap();
        saved.source = source.to_string_lossy().into();
        saved.build = super::super::backup_guard::build_id(&directory).unwrap();
        saved.enabled_sha256 = None;
        saved.disabled_sha256 = None;
        fs::write(receipt_path(&root), serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(installed(&root).unwrap());
        let values = super::super::workshop_menu::tagame_values;
        let (baseline, previous) = workshop_baseline(&directory).unwrap();
        assert!(previous.unwrap().1);
        let names_before = baseline.names.clone();
        let before: Vec<[u8; 32]> = baseline
            .exports
            .iter()
            .map(|e| {
                Sha256::digest(&baseline.image[e.serial_offset..e.serial_offset + e.serial_size])
                    .into()
            })
            .collect();
        drop(baseline);
        let initial = workshop_status(&directory, values).unwrap();
        // Reproduce the old allocator's TargetFind collision, when present.
        if saved.names.iter().any(|n| n.original == "TargetFind") {
            let raw = RawPackage::load(&source).unwrap();
            assert!(values(&raw, true).unwrap_err().contains("TargetFind"));
        }
        for on in [!initial, initial] {
            edit_workshop_checked(&directory, values, on, None, || Ok(())).unwrap();
            assert!(installed(&root).unwrap());
            assert_eq!(workshop_status(&directory, values).unwrap(), on);
            let updated = read_receipt(&root).unwrap();
            assert!(!updated.names.iter().any(|n| [
                "TargetFind",
                "TransformedLeftX",
                "ImportJSON",
                "LoadFileToString"
            ]
            .contains(&n.original.as_str())));
        }
        set_copy_enabled(&root, false).unwrap();
        assert_eq!(workshop_status(&directory, values).unwrap(), initial);
        let restored = UpkPackage::load(&source).unwrap();
        assert_eq!(names_before, restored.names);
        for (e, expected) in restored.exports.iter().zip(before) {
            let actual: [u8; 32] =
                Sha256::digest(&restored.image[e.serial_offset..e.serial_offset + e.serial_size])
                    .into();
            assert_eq!(actual, expected);
        }
        drop(restored);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires HEBNIX_AVATAR_INSPECT_GAME with a restored Workshop variant and avatar receipt; writes only to a temporary copy"]
    fn restored_workshop_variant_round_trip() {
        let root = std::env::var_os("HEBNIX_AVATAR_INSPECT_GAME").expect("game path");
        let root = Path::new(&root);
        let saved = read_receipt(root).unwrap();
        let package = UpkPackage::load(&super::super::game_path::resolve(
            &cooked(root),
            "TAGame.upk",
        ))
        .unwrap();
        assert!(!matches(&package, &saved, false));
        assert!(restored_workshop_variant(&package, &saved));
        let original_names = package.names.clone();
        let originals: Vec<_> = saved
            .exports
            .iter()
            .map(|e| (e.path.clone(), bytes(&package, &e.path).unwrap().1.to_vec()))
            .collect();
        drop(package);
        let fixture = std::env::temp_dir().join(format!(
            "hebnix-native-avatar-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let target = cooked(&fixture).join("TAGame.upk");
        fs::create_dir_all(receipt_path(&fixture).parent().unwrap()).unwrap();
        fs::create_dir_all(fixture.join("Binaries/Win64")).unwrap();
        fs::write(
            fixture.join("Binaries/Win64/RocketLeague.exe"),
            b"test build fingerprint",
        )
        .unwrap();
        fs::copy(
            super::super::game_path::resolve(&cooked(root), "TAGame.upk"),
            &target,
        )
        .unwrap();
        let mut saved = saved;
        saved.source = target.to_string_lossy().into();
        saved.build = super::super::backup_guard::build_id(&cooked(&fixture)).unwrap();
        saved.enabled_sha256 = None;
        saved.disabled_sha256 = None;
        fs::write(receipt_path(&fixture), serde_json::to_vec(&saved).unwrap()).unwrap();
        let digest = file_digest(&target).unwrap();
        set_copy_enabled(&fixture, false).unwrap();
        assert_eq!(file_digest(&target).unwrap(), digest);
        // The known Workshop variant must not mask an additional unknown edit.
        let mut changed = UpkPackage::load(&target).unwrap();
        let path = "GFxData_Workshop_TA.OnAvatarPersonaHandler";
        let (index, body) = bytes(&changed, path).unwrap();
        let mut bad = body.to_vec();
        *bad.last_mut().unwrap() ^= 1;
        changed.replace_export_payload(index, &bad).unwrap();
        assert!(!restored_workshop_variant(&changed, &saved));
        drop(changed);
        set_copy_enabled(&fixture, true).unwrap();
        assert!(installed(&fixture).unwrap());
        set_copy_enabled(&fixture, false).unwrap();
        let restored = UpkPackage::load(&target).unwrap();
        assert_eq!(restored.names, original_names);
        for (path, original) in originals {
            assert_eq!(bytes(&restored, &path).unwrap().1, original);
        }
        drop(restored);
        fs::remove_dir_all(&fixture).unwrap();
    }

    #[test]
    fn older_receipts_load_without_fingerprints() {
        let saved: Receipt = serde_json::from_value(serde_json::json!({
            "version": 5, "build": "test", "source": "TAGame.upk", "exports": [], "names": []
        }))
        .unwrap();
        assert!(saved.enabled_sha256.is_none() && saved.disabled_sha256.is_none());
    }

    fn set_copy_enabled(root: &Path, on: bool) -> Result<String, String> {
        // Only the isolated fixture may bypass the live-process guard.
        assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
        assert!(root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("hebnix-native-avatar-"));
        assert_eq!(
            fs::read(root.join("Binaries/Win64/RocketLeague.exe")).unwrap(),
            b"test build fingerprint"
        );
        set_enabled_checked(root, on, || Ok(()))
    }

    /// Uses a caller-supplied package copy; never writes to a game install.
    #[test]
    #[ignore = "requires HEBNIX_AVATAR_TEST_PACKAGE pointing to an unpatched TAGame.upk"]
    fn native_patch_round_trip_without_workshop_files() {
        let source = std::env::var_os("HEBNIX_AVATAR_TEST_PACKAGE").expect("test package path");
        let root = std::env::temp_dir().join(format!(
            "hebnix-native-avatar-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let directory = cooked(&root);
        fs::create_dir_all(&directory).unwrap();
        // Only a build fingerprint fixture. No installed executable is edited.
        fs::create_dir_all(root.join("Binaries/Win64")).unwrap();
        fs::write(
            root.join("Binaries/Win64/RocketLeague.exe"),
            b"test build fingerprint",
        )
        .unwrap();
        fs::copy(source, directory.join("TAGame.upk")).unwrap();
        let before = UpkPackage::load(&directory.join("TAGame.upk")).unwrap();
        assert!(!root.join("TAGame/HbxWS.json").exists());
        assert!(!installed(&root).unwrap());
        set_copy_enabled(&root, true).unwrap();
        assert!(installed(&root).unwrap());
        let enabled_digest = file_digest(&directory.join("TAGame.upk")).unwrap();
        let enabled_modified = fs::metadata(directory.join("TAGame.upk"))
            .unwrap()
            .modified()
            .unwrap();
        set_copy_enabled(&root, true).unwrap();
        assert_eq!(
            enabled_digest,
            file_digest(&directory.join("TAGame.upk")).unwrap()
        );
        assert_eq!(
            enabled_modified,
            fs::metadata(directory.join("TAGame.upk"))
                .unwrap()
                .modified()
                .unwrap()
        );
        // A cached hash must never accept a conflicting edit to a target.
        let enabled_receipt = read_receipt(&root).unwrap();
        let target = &enabled_receipt.exports[0];
        let mut changed = UpkPackage::load(&directory.join("TAGame.upk")).unwrap();
        let (index, _) = bytes(&changed, &target.path).unwrap();
        let mut conflicting = target.patched.clone();
        *conflicting.last_mut().unwrap() ^= 1;
        changed.replace_export_payload(index, &conflicting).unwrap();
        changed.save_fast(&directory.join("TAGame.upk")).unwrap();
        assert!(!installed(&root).unwrap());
        let conflicting_digest = file_digest(&directory.join("TAGame.upk")).unwrap();
        assert!(set_copy_enabled(&root, true)
            .unwrap_err()
            .contains("another patch"));
        assert_eq!(
            conflicting_digest,
            file_digest(&directory.join("TAGame.upk")).unwrap()
        );
        changed
            .replace_export_payload(index, &target.patched)
            .unwrap();
        changed.save_fast(&directory.join("TAGame.upk")).unwrap();
        drop(changed);
        assert!(installed(&root).unwrap());
        let patched = UpkPackage::load(&directory.join("TAGame.upk")).unwrap();
        native::assert_friend_call_safety(&patched);
        drop(patched);
        // Upgrade all older receipts. Friends were untouched before version 3;
        // the match-row fallback was also absent in version 1.
        for version in [1, 2, 3, 4, 5] {
            let mut legacy = read_receipt(&root).unwrap();
            let omitted: Vec<_> = legacy
                .exports
                .iter()
                .filter(|e| {
                    (version < 3 && e.path.starts_with("GFxData_Persona_TA."))
                        || (version == 1 && e.path == "GFxData_PRI_TA.UpdatePlayerAvatar")
                })
                .cloned()
                .collect();
            let mut legacy_package = UpkPackage::load(&directory.join("TAGame.upk")).unwrap();
            for export in &omitted {
                let (index, _) = bytes(&legacy_package, &export.path).unwrap();
                legacy_package
                    .replace_export_payload(index, &export.original)
                    .unwrap();
            }
            legacy_package.save(&directory.join("TAGame.upk")).unwrap();
            legacy.version = version;
            legacy.enabled_sha256 = None;
            legacy.disabled_sha256 = None;
            legacy
                .exports
                .retain(|e| !omitted.iter().any(|old| old.path == e.path));
            fs::write(receipt_path(&root), serde_json::to_vec(&legacy).unwrap()).unwrap();
            assert_eq!(status(&root).unwrap(), (true, true));
            set_copy_enabled(&root, true).unwrap();
            assert!(installed(&root).unwrap());
            assert_eq!(
                read_receipt(&root).unwrap().exports.len(),
                native::TARGETS.len()
            );
        }
        set_copy_enabled(&root, false).unwrap();
        assert!(!installed(&root).unwrap());
        let after = UpkPackage::load(&directory.join("TAGame.upk")).unwrap();
        assert_eq!(before.names, after.names);
        for (index, export) in before.exports.iter().enumerate() {
            let restored = &after.exports[index];
            assert_eq!(
                before.image[export.serial_offset..export.serial_offset + export.serial_size],
                after.image[restored.serial_offset..restored.serial_offset + restored.serial_size],
                "{}",
                before.asset_path(index as i32 + 1)
            );
        }
        // Re-enabling must replay the receipt rather than consume more names.
        set_copy_enabled(&root, true).unwrap();
        assert!(installed(&root).unwrap());
        set_copy_enabled(&root, false).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}
