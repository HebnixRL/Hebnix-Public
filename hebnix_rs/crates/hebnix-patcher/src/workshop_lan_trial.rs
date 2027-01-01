//! opt-in LAN title and package preload experiment, independent of map swapping
use super::upk_package::UpkPackage;
use std::{
    collections::{HashMap, HashSet},
    fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
};

const TITLE: &str = "GFxData_LanServer_TA.GetLocalizedMapName";
const JOIN: &str = "GFxData_LanServer_TA.GetJoinOptions";
const RECEIPT: &str = "WorkshopLanTrial.json";
const BRIDGE: &str = "HbxLanTrial";
// object name forms tried in order: absolute, game-relative, bare stem, absolute with extension
const CANDIDATES: [&str; 1] = [".object"];

#[derive(Clone, Default)]
struct Code {
    bytes: Vec<u8>,
    refs: usize,
}
impl Code {
    fn raw(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.into(),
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
        self.bytes.len() + self.refs * 4
    }
}
fn object(p: &UpkPackage, path: &str) -> Result<i32, String> {
    p.find_object(path)
        .ok_or_else(|| format!("missing object: {path}"))
}
fn variable(p: &UpkPackage, token: u8, path: &str) -> Result<Code, String> {
    Ok(Code::raw(&[token]).reference(object(p, path)?))
}
fn text(value: &str) -> Code {
    Code::raw(&[0x1f])
        .then(Code::raw(value.as_bytes()))
        .then(Code::raw(&[0]))
}
fn concat(a: Code, b: Code) -> Code {
    Code::raw(&[0xf8]).then(a).then(b).then(Code::raw(&[0x16]))
}
fn bridge_file(p: &UpkPackage, extension: &str) -> Result<Code, String> {
    // sidecar peers appear to the game as 127.10.0.n:7777
    let key = Code::raw(&[0xc9])
        .then(variable(p, 0x01, "GFxData_LanServer_TA.ServerId")?)
        .then(text(":"))
        .then(text("_"))
        .then(Code::raw(&[0x48, 0x16]));
    Ok(concat(
        concat(text(r"..\..\TAGame\HbxLanTrial\"), key),
        text(extension),
    ))
}
fn read_file(p: &UpkPackage, extension: &str, destination: Code) -> Result<Code, String> {
    let index =
        p.names
            .iter()
            .position(|n| n == "LoadFileToString")
            .ok_or("enable the in-game Workshop menu before staging this trial")? as i32;
    let call = Code::raw(&[0x1b])
        .then(Code::raw(&index.to_le_bytes()))
        .then(Code::raw(&[0; 4]))
        .then(bridge_file(p, extension)?)
        .then(destination)
        .then(Code::raw(&[0x16]));
    let skip = u16::try_from(call.memory()).map_err(|e| e.to_string())?;
    Ok(Code::raw(&[0x5e, 0x12, 0, 0x20])
        .reference(object(p, "Core.FileSystem")?)
        .then(Code::raw(&skip.to_le_bytes()))
        .reference(0)
        .then(Code::raw(&[0]))
        .then(call))
}
fn guarded(condition: Code, body: Code, start: usize) -> Result<Code, String> {
    let end =
        u16::try_from(start + 3 + condition.memory() + body.memory()).map_err(|e| e.to_string())?;
    Ok(Code::raw(&[0x07])
        .then(Code::raw(&end.to_le_bytes()))
        .then(condition)
        .then(body))
}
fn prefix(p: &UpkPackage, path: &str) -> Result<Code, String> {
    let destination = variable(p, 0x2b, &format!("{path}.ReturnValue"))?;
    if path == TITLE {
        return guarded(
            read_file(p, ".title", destination.clone())?,
            Code::raw(&[0x04]).then(destination),
            0,
        );
    }
    // each candidate name form is tried and logged, so the log shows which one
    // the engine resolves; loading TheWorld asks it to find the custom package
    let request = Code::raw(&[0xe7])
        .then(concat(
            text("HBX LAN join preparation: "),
            variable(p, 0x01, "GFxData_LanServer_TA.ServerId")?,
        ))
        .then(Code::raw(&[0x48, 0x48, 0x16]));
    let mut offset = request.memory();
    let mut code = request;
    for (n, extension) in CANDIDATES.iter().enumerate() {
        let load = Code::raw(&[0x1c])
            .reference(object(p, "Core.Object.DynamicLoadObject")?)
            .then(destination.clone())
            .then(Code::raw(&[0x20]).reference(object(p, "Core.Object")?))
            .then(Code::raw(&[0x27, 0x16]));
        let message = concat(
            concat(text(&format!("HBX LAN preload {}: ", n + 1)), destination.clone()),
            concat(text(" = "), Code::raw(&[0x38, 0x56]).then(load)),
        );
        let log = Code::raw(&[0xe7])
            .then(message)
            .then(Code::raw(&[0x48, 0x48, 0x16]));
        let guard = guarded(read_file(p, extension, destination.clone())?, log, offset)?;
        offset += guard.memory();
        code = code.then(guard);
    }
    Ok(code)
}
fn payload(p: &UpkPackage, path: &str) -> Result<Vec<u8>, String> {
    let index = object(p, path)? as usize - 1;
    let e = &p.exports[index];
    Ok(p.image[e.serial_offset..e.serial_offset + e.serial_size].to_vec())
}
fn expected_sizes(path: &str) -> (i32, i32) {
    if path == TITLE { (99, 63) } else { (255, 183) }
}
/// An unpatched game function: it still has the stock memory and byte sizes.
fn is_stock(path: &str, bytes: &[u8]) -> bool {
    let expected = expected_sizes(path);
    bytes.len() >= 48 && bytes[40..44] == expected.0.to_le_bytes() && bytes[44..48] == expected.1.to_le_bytes()
}
/// A hook written by this module (possibly by an older build): the saved original
/// with a prefix inserted after its 48-byte header.
fn is_ours(bytes: &[u8], original: &[u8]) -> bool {
    original.len() >= 48
        && bytes.len() > original.len()
        && bytes[..40] == original[..40]
        && bytes.ends_with(&original[48..])
}
fn patched(p: &UpkPackage, path: &str, original: &[u8]) -> Result<Vec<u8>, String> {
    let expected = expected_sizes(path);
    if original.len() < 48
        || original[40..44] != expected.0.to_le_bytes()
        || original[44..48] != expected.1.to_le_bytes()
    {
        return Err(format!("{path} changed layout; refusing to patch"));
    }
    // both originals contain straight-line return expressions, with no jumps
    let code = prefix(p, path)?;
    let mut result = original[..48].to_vec();
    result[40..44].copy_from_slice(&(expected.0 + code.memory() as i32).to_le_bytes());
    result[44..48].copy_from_slice(&(expected.1 + code.bytes.len() as i32).to_le_bytes());
    result.extend(code.bytes);
    result.extend(&original[48..]);
    Ok(result)
}

/// A LAN mode change made to a package in memory. The receipt still has to be
/// written around the package write: `persist_originals` before it replaces
/// TAGame.upk and `commit` after.
pub(super) struct StagedMode {
    receipt: serde_json::Value,
    path: PathBuf,
    mode: String,
}

impl StagedMode {
    /// Save the original function bodies before the game package is written.
    pub(super) fn persist_originals(&self) -> Result<(), String> {
        fs::create_dir_all(self.path.parent().unwrap()).map_err(|e| e.to_string())?;
        super::upk_history::replace(&self.path, self.receipt.to_string().as_bytes())
    }

    /// Record the new mode once the package is in place.
    pub(super) fn commit(mut self) -> Result<(), String> {
        let old_mode = self.receipt["mode"].clone();
        self.receipt["mode"] = self.mode.into();
        super::upk_history::replace(&self.path, self.receipt.to_string().as_bytes()).map_err(|error| {
            format!("package saved but trial mode could not be recorded (was {old_mode}): {error}")
        })
    }
}

/// Apply `mode` to the two LAN functions of a loaded TAGame.upk. Returns None
/// when nothing needs writing. Every check runs before the package is changed,
/// so an error leaves `p` untouched.
pub(super) fn stage_mode(
    p: &mut UpkPackage,
    cooked: &Path,
    mode: &str,
) -> Result<Option<StagedMode>, String> {
    if !["off", "labels", "join"].contains(&mode) {
        return Err("mode must be off, labels or join".into());
    }
    let receipt_path = cooked.join("Backups").join(RECEIPT);
    let mut receipt = if receipt_path.exists() {
        serde_json::from_slice::<serde_json::Value>(
            &fs::read(&receipt_path).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?
    } else {
        if mode == "off" {
            return Ok(None);
        }
        let mut exports = serde_json::Map::new();
        for path in [TITLE, JOIN] {
            let original = payload(p, path)?;
            let changed = patched(p, path, &original)?;
            exports.insert(
                path.into(),
                serde_json::json!({"original": original, "patched": changed}),
            );
        }
        serde_json::json!({"version": 1, "mode": "off", "exports": exports})
    };
    let mut needs_write = false;
    let mut replacements = Vec::new();
    for path in [TITLE, JOIN] {
        let mut original: Vec<u8> =
            serde_json::from_value(receipt["exports"][path]["original"].clone())
                .map_err(|e| e.to_string())?;
        let stored: Vec<u8> = serde_json::from_value(receipt["exports"][path]["patched"].clone())
            .map_err(|e| e.to_string())?;
        let current = payload(p, path)?;
        // rebuild so a newer build replaces the code an older build saved in the receipt
        let mut changed = patched(p, path, &original)?;
        if current != original && current != stored && current != changed {
            if is_stock(path, &current) {
                // the game function is unpatched but not what the receipt saved
                // (a game update or a verify): take it as the new original
                original = current.clone();
                changed = patched(p, path, &original)?;
                receipt["exports"][path]["original"] = serde_json::json!(original);
                needs_write = true;
            } else if !is_ours(&current, &original) {
                return Err(format!(
                    "{path} is edited by something other than Hebnix, so the Workshop LAN trial was not applied. Use Restore on the Workshop menu, or verify the game files, to reset it"
                ));
            }
            // otherwise it is a hook an older build wrote: replaced below
        }
        if stored != changed {
            receipt["exports"][path]["patched"] = serde_json::json!(changed);
            needs_write = true;
        }
        let enabled = mode != "off" && (path == TITLE || mode == "join");
        let bytes = if enabled { changed } else { original };
        if current != bytes {
            replacements.push((object(p, path)? as usize - 1, bytes));
            needs_write = true;
        }
    }
    if !needs_write && receipt["mode"] == mode {
        return Ok(None);
    }
    for (index, bytes) in replacements {
        p.replace_export_payload(index, &bytes)?;
    }
    Ok(Some(StagedMode { receipt, path: receipt_path, mode: mode.into() }))
}

/// patch only the two LAN functions, preserving all other uncommitted features
pub fn set_mode(cooked: &Path, mode: &str) -> Result<(), String> {
    if !["off", "labels", "join"].contains(&mode) {
        return Err("mode must be off, labels or join".into());
    }
    let _guard = super::profile_pictures::PACKAGE_EDIT.lock().map_err(|error| error.to_string())?;
    if hebnix_sdk::process::is_rocket_league_running() {
        return Err("Close Rocket League before changing the Workshop LAN patch.".into());
    }
    let live = cooked.join("TAGame.upk");
    let mut p = UpkPackage::load(&live)?;
    let Some(staged) = stage_mode(&mut p, cooked, mode)? else {
        return Ok(());
    };
    // persist the originals before writing the game package
    staged.persist_originals()?;
    let temp = cooked.join("TAGame.lan-trial.tmp");
    p.save_fast(&temp)?;
    let check = UpkPackage::load(&temp)?;
    for path in [TITLE, JOIN] {
        if payload(&check, path)? != payload(&p, path)? {
            return Err(format!("saved {path} failed verification"));
        }
    }
    fs::rename(&temp, &live).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(temp);
    staged.commit()
}

pub fn enabled(cooked: &Path) -> bool {
    fs::read(cooked.join("Backups").join(RECEIPT))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .is_some_and(|r| r["mode"] == "labels" || r["mode"] == "join")
}

/// The recorded LAN mode when it is on ("labels" or "join").
pub(super) fn enabled_mode(cooked: &Path) -> Option<String> {
    fs::read(cooked.join("Backups").join(RECEIPT))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|receipt| receipt["mode"].as_str().map(str::to_owned))
        .filter(|mode| mode == "labels" || mode == "join")
}

pub fn reapply(cooked: &Path) -> Result<(), String> {
    match enabled_mode(cooked) {
        Some(mode) => set_mode(cooked, &mode),
        None => Ok(()),
    }
}

pub(super) fn recover_after_update(cooked: &Path, archive: &Path) -> Result<(), String> {
    let source = archive.join(RECEIPT);
    if !source.is_file() {
        return Ok(());
    }
    let bytes = fs::read(&source).map_err(|error| error.to_string())?;
    let saved: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    let Some(mode @ ("labels" | "join")) = saved["mode"].as_str() else { return Ok(()) };
    let live = UpkPackage::load(&cooked.join("TAGame.upk"))?;
    let installed = [TITLE, JOIN].into_iter().all(|path| {
        let key = if path == TITLE || mode == "join" { "patched" } else { "original" };
        serde_json::from_value::<Vec<u8>>(saved["exports"][path][key].clone())
            .is_ok_and(|expected| payload(&live, path).is_ok_and(|actual| actual == expected))
    });
    if installed {
        super::upk_history::replace(&cooked.join("Backups").join(RECEIPT), &bytes)?;
    }
    set_mode(cooked, mode)
}

pub struct Offer {
    pub ip: Ipv4Addr,
    pub title: String,
    pub map: Option<PathBuf>,
    /// package name the host loaded the map under, a map slot or empty
    pub package: String,
}

/// find an existing custom map by package name, independent of its catalog id
pub fn find_local_map(roots: &[PathBuf], stem: &str) -> Option<PathBuf> {
    if stem.is_empty() {
        return None;
    }
    let mut pending: Vec<_> = roots.iter().cloned().map(|path| (path, 0usize)).collect();
    let mut visited = HashSet::new();
    let mut found = None;
    let mut entries_seen = 0;
    while let Some((folder, depth)) = pending.pop() {
        let Ok(folder) = fs::canonicalize(folder) else {
            continue;
        };
        if !visited.insert(folder.clone()) {
            continue;
        }
        if visited.len() > 256 {
            return None;
        }
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.flatten() {
            entries_seen += 1;
            if entries_seen > 4096 {
                return None;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() && depth < 4 {
                pending.push((path, depth + 1));
            } else if kind.is_file()
                && path
                    .file_stem()
                    .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(stem))
                && path.extension().is_some_and(|s| {
                    ["udk", "upk", "umap"]
                        .iter()
                        .any(|ext| s.to_string_lossy().eq_ignore_ascii_case(ext))
                })
            {
                let path = fs::canonicalize(path).ok()?;
                if found.as_ref().is_some_and(|previous| previous != &path) {
                    return None;
                }
                found = Some(path);
            }
        }
    }
    found
}
fn unicode_file(path: &Path, value: &str) -> Result<(), String> {
    let bytes: Vec<u8> = std::iter::once(0xfeffu16)
        .chain(value.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    if fs::read(path).ok().as_deref() == Some(&bytes) {
        return Ok(());
    }
    let temp = path.with_extension("tmp");
    fs::write(&temp, bytes).map_err(|e| e.to_string())?;
    // Windows rename cannot replace an existing destination
    if path.exists() {
        fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    fs::rename(temp, path).map_err(|e| e.to_string())
}

/// put the map in the engine's package cache as <name>.upk (hardlink, else copy);
/// false when a different package already holds the name
fn stage_package(cooked: &Path, map: &Path, name: &str, marker: &Path) -> Result<bool, String> {
    let dest = cooked.join(format!("{name}.upk"));
    if dest.exists() {
        let same = |a: &Path, b: &Path| {
            matches!((fs::metadata(a), fs::metadata(b)), (Ok(a), Ok(b)) if a.len() == b.len())
        };
        // only a package Hebnix placed, or an identical one, may be reused. The marker gets a file
        // deleted later, so one that was here already doesn't get it
        if !marker.exists() {
            return Ok(same(&dest, map));
        }
    } else if fs::hard_link(map, &dest).is_err() {
        fs::copy(map, &dest).map_err(|e| e.to_string())?;
    }
    fs::write(marker, b"").map_err(|e| e.to_string())?;
    Ok(true)
}

/// Whether `name` belongs to a package of the game itself, which a map called the same would hide
/// from the game. Slots, packages Hebnix put there and `map` itself don't count.
pub fn is_game_package(cooked: &Path, name: &str, map: &Path) -> bool {
    let staged = cooked.parent().unwrap_or(cooked).join(BRIDGE).join(format!("{name}.staged"));
    let Ok(taken) = fs::metadata(super::game_path::resolve(cooked, format!("{name}.upk"))) else { return false };
    !super::workshop_slots::is_slot(name)
        && !staged.exists()
        && !fs::metadata(map).is_ok_and(|map| map.len() == taken.len())
}

/// one line per synced peer title, with whether its map is ready to join
pub fn offer_status(cooked: &Path) -> Vec<String> {
    let Some(folder) = cooked.parent().map(|game| game.join(BRIDGE)) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&folder) else {
        return Vec::new();
    };
    let mut lines: Vec<String> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "title"))
        .filter_map(|p| {
            let bytes = fs::read(&p).ok()?;
            let units: Vec<u16> = bytes
                .get(2..)?
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect();
            let object = fs::read(p.with_extension("object")).ok().map(|b| {
                let units: Vec<u16> = b.get(2..).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                String::from_utf16_lossy(&units)
            });
            let state = match object.as_deref().and_then(|o| o.strip_suffix(".TheWorld")) {
                Some(name) if super::workshop_slots::is_slot(name) => format!("ready to join ({name})"),
                Some(_) => "ready to join".to_string(),
                None => "not on this PC yet".to_string(),
            };
            Some(format!("{} - {state}", String::from_utf16_lossy(&units)))
        })
        .collect();
    lines.sort();
    lines
}

/// bounded peer metadata crosses into the game through local data files only
pub fn sync_offers(cooked: &Path, offers: &[Offer]) -> Result<(), String> {
    if !enabled(cooked) {
        return Ok(());
    }
    let folder = cooked.parent().ok_or("missing TAGame folder")?.join(BRIDGE);
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let mut keep = HashSet::new();
    // two hosts can use the same slot for different maps, the first one gets it
    let mut claimed: HashMap<String, PathBuf> = HashMap::new();
    for offer in offers.iter().take(32) {
        let key = format!("{}_7777", offer.ip);
        let title = folder.join(format!("{key}.title"));
        unicode_file(
            &title,
            &offer
                .title
                .chars()
                .filter(|c| !c.is_control())
                .take(128)
                .collect::<String>(),
        )?;
        keep.insert(title);
        if let Some(map) = &offer.map {
            let map = fs::canonicalize(map).map_err(|e| e.to_string())?;
            let name = map
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let marker;
            if super::workshop_slots::is_slot(&offer.package) {
                let name = offer.package.clone();
                if claimed.get(&name).is_some_and(|other| *other != map) {
                    continue;
                }
                claimed.insert(name.clone(), map.clone());
                let placed = match super::workshop_slots::place(cooked, &name, &map, &offer.title) {
                    Ok(placed) => placed,
                    Err(error) => {
                        crate::toast::report_failed(&format!("slot-{name}"), &error);
                        continue;
                    }
                };
                // the player's own copy of the map is not ours to put back
                if !matches!(placed, super::workshop_slots::Placed::Own) {
                    let marker = folder.join(format!("{name}.staged"));
                    fs::write(&marker, b"").map_err(|e| e.to_string())?;
                    keep.insert(marker);
                }
                let path = folder.join(format!("{key}.object"));
                unicode_file(&path, &format!("{name}.TheWorld"))?;
                keep.insert(path);
                continue;
            }
            // the engine finds a package by bare name, and only indexes .upk files
            marker = folder.join(format!("{name}.staged"));
            if !stage_package(cooked, &map, &name, &marker)? {
                continue;
            }
            keep.insert(marker);
            let path = folder.join(format!("{key}.object"));
            unicode_file(&path, &format!("{name}.TheWorld"))?;
            keep.insert(path);
        }
    }
    for entry in fs::read_dir(&folder).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("title" | "object" | "staged")
        ) && !keep.contains(&path)
        {
            if path.extension().is_some_and(|e| e == "staged") {
                if let Some(stem) = path.file_stem() {
                    // a slot goes back to its placeholder, anything else was only ours to stage
                    if super::workshop_slots::is_slot(&stem.to_string_lossy()) {
                        super::workshop_slots::release(cooked, &stem.to_string_lossy());
                    } else {
                        let _ = fs::remove_file(cooked.join(format!("{}.upk", stem.to_string_lossy())));
                    }
                }
            }
            fs::remove_file(path).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
