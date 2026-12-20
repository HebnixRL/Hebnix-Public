//! fixed package names for LAN custom maps. the engine only resolves a package
//! by a name it indexed at launch, so every PC keeps the same pool of hbx_slotNN
//! placeholders. the host loads a map under a slot name (leased from the
//! directory, see ui/workshop/hosted.rs) only while hosting it, the joiner
//! swaps that slot to the same map while the game runs.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const SLOTS: usize = 128;
const PREFIX: &str = "hbx_slot";
const HOST_DIR: &str = "HbxSlots";
// the slot each map this player hosts is in, slot -> map path
const STATE: &str = "slots.json";
// a small vanilla package, copied to make each placeholder
const PLACEHOLDER: &str = "Woods_SFX.upk";

pub fn slot_name(n: usize) -> String {
    format!("{PREFIX}{n:03}")
}

pub fn is_slot(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .filter(|n| n.len() == 3)
        .and_then(|n| n.parse::<usize>().ok())
        .is_some_and(|n| (1..=SLOTS).contains(&n))
}

fn host_dir(cooked: &Path) -> PathBuf {
    cooked.parent().unwrap_or(cooked).join(HOST_DIR)
}

fn read_state(dir: &Path) -> BTreeMap<String, String> {
    fs::read_to_string(dir.join(STATE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_state(dir: &Path, state: &BTreeMap<String, String>) -> Result<(), String> {
    let text = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
    fs::write(dir.join(STATE), text).map_err(|e| e.to_string())
}

/// same size and write time, which a copy or link keeps
fn same_file(a: &Path, b: &Path) -> bool {
    let (Ok(a), Ok(b)) = (fs::metadata(a), fs::metadata(b)) else {
        return false;
    };
    let close = match (a.modified(), b.modified()) {
        (Ok(a), Ok(b)) => a.duration_since(b).unwrap_or_else(|e| e.duration()) < Duration::from_millis(50),
        _ => false,
    };
    a.len() == b.len() && close
}

/// hardlink where the drive allows it (NTFS), else a copy with a progress card
fn link_or_copy(src: &Path, dst: &Path, key: &str, label: &str) -> Result<(), String> {
    if fs::hard_link(src, dst).is_ok() {
        return Ok(());
    }
    let result = (|| {
        let mut from = fs::File::open(src)?;
        let total = from.metadata()?.len().max(1);
        let mut to = fs::File::create(dst)?;
        let mut buffer = vec![0u8; 1 << 20];
        let (mut done, mut last) = (0u64, Instant::now() - Duration::from_secs(1));
        loop {
            let n = from.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            to.write_all(&buffer[..n])?;
            done += n as u64;
            if last.elapsed() > Duration::from_millis(250) {
                last = Instant::now();
                crate::toast::report(key, label, Some(done as f32 / total as f32), false);
            }
        }
        to.set_modified(from.metadata()?.modified()?)
    })();
    result.map_err(|e| {
        let _ = fs::remove_file(dst);
        format!("could not copy {}: {e}", src.display())
    })
}

/// the hosted file is a slot copy; the map it stands for
pub fn original(hosted: &Path) -> Option<PathBuf> {
    let dir = hosted.parent()?;
    if dir.file_name()? != HOST_DIR {
        return None;
    }
    let stem = hosted.file_stem()?.to_string_lossy().into_owned();
    read_state(dir).remove(&stem).map(PathBuf::from)
}

/// Joining moves a local map out of its slot for the session rather than
/// unticking it, so joining never requires an untick-driven menu refresh.
pub fn take_unticked() -> bool {
    false
}

/// put a map into `slot` to host it: the copy the game loads (HbxSlots) and the
/// one LAN resolves by bare package name (CookedPCConsole). the job's progress
/// goes to the toast `key`. returns the path to load.
pub fn host(cooked: &Path, map: &Path, title: &str, slot: &str, key: &str) -> Result<PathBuf, String> {
    if !is_slot(slot) {
        return Err(format!("{slot} is not a map slot"));
    }
    let dir = host_dir(cooked);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let host = dir.join(format!("{slot}.udk"));
    let copies = [(host.clone(), 1), (cooked.join(format!("{slot}.upk")), 2)];
    for (dest, n) in &copies {
        if same_file(dest, map) {
            continue;
        }
        if dest.exists() {
            fs::remove_file(dest).map_err(|e| format!("{slot} is in use by the game: {e}"))?;
        }
        link_or_copy(map, dest, key, &format!("[Workshop] Copying {title} into {slot} ({n}/2)"))?;
    }
    let mut state = read_state(&dir);
    state.insert(slot.to_string(), map.to_string_lossy().into_owned());
    write_state(&dir, &state)?;
    Ok(host)
}

/// put every slot this player hosted back to its placeholder, except the one
/// being hosted now. a slot the game still holds is kept for the next call.
pub fn end_host(cooked: &Path, hosting: Option<&Path>) {
    let dir = host_dir(cooked);
    let mut state = read_state(&dir);
    let before = state.len();
    let hosting = hosting.and_then(|path| fs::canonicalize(path).ok());
    state.retain(|slot, path| {
        let copy = dir.join(format!("{slot}.udk"));
        if hosting.is_some() && fs::canonicalize(&copy).ok() == hosting {
            return true;
        }
        // a guest session may have staged another host's map there since
        let upk = cooked.join(format!("{slot}.upk"));
        let mine = same_file(&upk, Path::new(path.as_str())) || same_file(&upk, &copy);
        if copy.exists() && fs::remove_file(&copy).is_err() {
            return true;
        }
        is_slot(slot) && mine && !release(cooked, slot)
    });
    if state.len() != before {
        let _ = write_state(&dir, &state);
    }
    sweep_orphans(cooked, &state);
}

/// Older versions dropped reservations without putting the slot back, leaving
/// maps under slot names nobody tracks. Once per run (until it succeeds), any
/// slot not hosted here and not staged by a guest session gets its placeholder.
fn sweep_orphans(cooked: &Path, state: &BTreeMap<String, String>) {
    static SWEPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if SWEPT.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let placeholder = cooked.join(PLACEHOLDER);
    let Ok(size) = fs::metadata(&placeholder).map(|m| m.len()) else { return };
    let staged = cooked.parent().unwrap_or(cooked).join("HbxLanTrial");
    let mut clean = true;
    for slot in (1..=SLOTS).map(slot_name) {
        let upk = cooked.join(format!("{slot}.upk"));
        let orphan = !state.contains_key(&slot)
            && !staged.join(format!("{slot}.staged")).exists()
            && fs::metadata(&upk).is_ok_and(|m| m.len() != size);
        if orphan && !release(cooked, &slot) {
            clean = false;
        }
    }
    SWEPT.store(clean, std::sync::atomic::Ordering::Relaxed);
}

/// make sure every slot has a placeholder before the game starts; how many were new
pub fn ensure_pool(cooked: &Path) -> usize {
    let source = cooked.join(PLACEHOLDER);
    if !source.is_file() {
        return 0;
    }
    (1..=SLOTS)
        .map(|n| cooked.join(format!("{}.upk", slot_name(n))))
        .filter(|dest| !dest.exists() && fs::copy(&source, dest).is_ok())
        .count()
}

pub enum Placed {
    /// The slot already contains the player's own ticked map.
    Own,
    Ready,
    Swapped,
    /// the slot did not exist when the game started
    Restart,
}

/// swap a slot to the host's map. fails while the game has the slot loaded.
pub fn place(cooked: &Path, slot: &str, map: &Path, title: &str) -> Result<Placed, String> {
    if !is_slot(slot) {
        return Err(format!("{slot} is not a map slot"));
    }
    // A different local map in this slot is moved out for the session; its
    // copy stays in HbxSlots and release() puts it back. Size/mtime is only a
    // copy freshness hint, not map identity, so compare the source paths.
    let local = local_host_map(cooked, slot);
    let own = local.clone().filter(|host| {
        let source = original(host).and_then(|p| fs::canonicalize(p).ok());
        source.is_some() && source == fs::canonicalize(map).ok()
    });
    let dest = cooked.join(format!("{slot}.upk"));
    let existed = dest.exists();
    if existed && (own.is_some() || local.is_none()) && same_file(&dest, map) {
        return Ok(if own.is_some() { Placed::Own } else { Placed::Ready });
    }
    let key = format!("slot-{slot}");
    let label = format!("Loading {title} into {slot}");
    crate::toast::report(&key, &label, None, false);
    if existed {
        fs::remove_file(&dest).map_err(|e| format!("{slot} is in use by the game: {e}"))?;
    }
    if let Err(e) = link_or_copy(map, &dest, &key, &label) {
        release(cooked, slot);
        crate::toast::report(&key, &format!("Could not load {title}: {e}"), None, true);
        return Err(e);
    }
    let text = if existed {
        String::new()
    } else {
        format!("Restart Rocket League once to play {title} over LAN")
    };
    crate::toast::report(&key, &text, None, true);
    Ok(if existed { Placed::Swapped } else { Placed::Restart })
}

fn local_host_map(cooked: &Path, slot: &str) -> Option<PathBuf> {
    let dir = host_dir(cooked);
    let state = read_state(&dir);
    let path = state.get(slot)?;
    let host = dir.join(format!("{slot}.udk"));
    (!path.is_empty() && host.is_file()).then_some(host)
}

/// Restore the local host map, or the placeholder, unless the game holds it.
/// Whether the slot holds it now.
pub fn release(cooked: &Path, slot: &str) -> bool {
    let source = local_host_map(cooked, slot).unwrap_or_else(|| cooked.join(PLACEHOLDER));
    let dest = cooked.join(format!("{slot}.upk"));
    if same_file(&source, &dest) {
        return true;
    }
    if dest.exists() && fs::remove_file(&dest).is_err() {
        return false;
    }
    link_or_copy(&source, &dest, &format!("slot-{slot}"), "Restoring LAN slot").is_ok()
}
