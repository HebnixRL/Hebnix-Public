//! The map this player is hosting a LAN match on right now, announced to the
//! other players so they can download it into their Workshop menu.
//!
//! The game logs the hosted file's path (`hebnix_sdk::log::hosted_map`). Maps
//! Hebnix installed sit in a `hebnix_<id>` folder and keep that id; any other
//! map (Steam workshop, hand-made) is shared as `local_<hash>`, the same id an
//! imported map gets, so peers verify the download against its own name.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::multiplayer_lan::{PeerOffer, SlotMap, hash_file_with, is_local_map_id, local_map_id, valid_map_id};
use crate::patcher::workshop_slots::{self, SLOTS, slot_name};

use super::ingame_menu::META;

/// `SlotMap::slot` of the hosted map. Not a map slot, so older versions ignore it.
pub const HOSTING_SLOT: &str = "Hosting";

/// The id peers know a map file by: the catalogue id of a map Hebnix installed
/// (its `hebnix_<id>` folder), else `local_<hash>` of the file.
pub fn map_id(file: &Path, progress: impl FnMut(f32)) -> Option<String> {
    let folder_id = file
        .parent()?
        .file_name()?
        .to_str()?
        .strip_prefix(crate::patcher::workshop_menu::MAP_DIR_PREFIX)
        .filter(|id| valid_map_id(id) && !is_local_map_id(id))
        .map(str::to_string);
    if folder_id.is_some() {
        return folder_id;
    }
    // hosting hashes the map, then describe() asks again for the same file
    static LAST: Mutex<Option<(PathBuf, u64, SystemTime, String)>> = Mutex::new(None);
    let meta = std::fs::metadata(file).ok()?;
    let stamp = (meta.len(), meta.modified().ok()?);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((path, len, modified, id)) = last.as_ref() {
        if path == file && (*len, *modified) == stamp {
            return Some(id.clone());
        }
    }
    let id = local_map_id(&hash_file_with(file, progress).ok()?);
    *last = Some((file.to_path_buf(), stamp.0, stamp.1, id.clone()));
    Some(id)
}

/// Slot numbers online peers host their maps in, with each map's id.
pub fn advertised(offers: &[PeerOffer]) -> Vec<(usize, String)> {
    offers
        .iter()
        .flat_map(|offer| &offer.maps)
        .filter(|map| map.slot == HOSTING_SLOT)
        .filter_map(|map| Some((slot_number(&map.package)?, map.id.clone())))
        .collect()
}

pub(super) fn slot_number(package: &str) -> Option<usize> {
    workshop_slots::is_slot(package).then(|| package.strip_prefix("hbx_slot")?.parse().ok()).flatten()
}

/// Without the directory: the slot a peer already hosts this map in, else
/// one no online host uses.
fn pick_free(map_id: &str, advertised: &[(usize, String)]) -> Option<usize> {
    advertised
        .iter()
        .find(|(_, id)| id == map_id)
        .map(|(n, _)| *n)
        .or_else(|| (1..=SLOTS).find(|n| !advertised.iter().any(|(m, _)| m == n)))
}

/// this player's directory node id, the one its sidecar announces
fn node_id() -> String {
    super::multiplayer_node_id()
}

struct Lease {
    map_id: String,
    slot: usize,
    started: Instant,
    renewed: Instant,
}

/// the slot lease of the map this player hosts
static LEASE: Mutex<Option<Lease>> = Mutex::new(None);
const RENEW_EVERY: Duration = Duration::from_secs(40);
/// a hosted map's LoadMap line shows up within this of starting the host
const START_GRACE: Duration = Duration::from_secs(30);

/// The slot to host `map_id` in: leased from the directory, else picked
/// so no online host clashes (with a warning). Holds it until hosting ends.
pub fn start_lease(map_id: &str, advertised: &[(usize, String)]) -> Result<String, String> {
    // an older host never leases, so the directory must not hand out its slot
    let avoid: Vec<usize> = advertised.iter().filter(|(_, id)| id != map_id).map(|(n, _)| *n).collect();
    let previous = LEASE.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(previous) = previous.filter(|p| p.map_id != map_id) {
        std::thread::spawn(move || crate::multiplayer_lan::release_slot(&node_id(), &previous.map_id));
    }
    let slot = match crate::multiplayer_lan::lease_slot(&node_id(), map_id, None, &avoid) {
        Ok(slot) => slot,
        Err(error) => {
            tracing::warn!("lan host: slot lease failed: {error}");
            if error.contains("in use") {
                return Err(error);
            }
            crate::toast::report(
                "lan-slot-warn",
                "[Workshop] Slot server unreachable, picked a LAN slot no online host uses. Guests on older Hebnix may clash.",
                None,
                true,
            );
            pick_free(map_id, advertised).ok_or(format!("all {SLOTS} LAN map slots are in use"))?
        }
    };
    let now = Instant::now();
    *LEASE.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(Lease { map_id: map_id.to_string(), slot, started: now, renewed: now });
    Ok(slot_name(slot))
}

/// Give the lease up and wait for the directory, so the next `start_lease` for the
/// same map is handed another slot instead of this one back.
pub fn drop_lease_now() {
    if let Some(lease) = LEASE.lock().unwrap_or_else(|e| e.into_inner()).take() {
        crate::multiplayer_lan::release_slot(&node_id(), &lease.map_id);
    }
}

/// Give the lease up, as when hosting could not start.
pub fn drop_lease() {
    if let Some(lease) = LEASE.lock().unwrap_or_else(|e| e.into_inner()).take() {
        std::thread::spawn(move || crate::multiplayer_lan::release_slot(&node_id(), &lease.map_id));
    }
}

/// Renew the lease while its map is hosted; once hosting ends give it up and
/// put the slots back. Call often: it runs at most every few seconds, off the
/// calling thread.
pub fn keep_lease(cooked: &Path) {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|at| at.elapsed() < Duration::from_secs(5)) || RUNNING.swap(true, Ordering::SeqCst) {
            return;
        }
        *last = Some(Instant::now());
    }
    let cooked = cooked.to_path_buf();
    std::thread::spawn(move || {
        let hosting = hebnix_sdk::log::hosted_map(None).map(PathBuf::from);
        let hosted_slot = hosting.as_deref().and_then(Path::file_stem).and_then(|s| slot_number(&s.to_string_lossy()));
        let mut lease = LEASE.lock().unwrap_or_else(|e| e.into_inner());
        match lease.as_mut() {
            Some(held) if hosted_slot == Some(held.slot) => {
                if held.renewed.elapsed() >= RENEW_EVERY {
                    held.renewed = Instant::now();
                    let (map_id, slot) = (held.map_id.clone(), held.slot);
                    drop(lease);
                    // a directory restart forgets leases, so ask to keep the slot in use
                    match crate::multiplayer_lan::lease_slot(&node_id(), &map_id, Some(slot), &[]) {
                        Ok(got) if got != slot => crate::toast::report_failed(
                            "lan-slot-warn",
                            &format!("[Workshop] LAN slot conflict: another host took {}, guests may not be able to join.", slot_name(slot)),
                        ),
                        Ok(_) => {}
                        Err(error) => tracing::warn!("lan host: slot renewal failed: {error}"),
                    }
                }
            }
            Some(held) if held.started.elapsed() < START_GRACE => {}
            Some(_) => {
                let ended = lease.take();
                drop(lease);
                if let Some(ended) = ended {
                    tracing::info!("lan host: hosting ended, giving up {}", slot_name(ended.slot));
                    crate::multiplayer_lan::release_slot(&node_id(), &ended.map_id);
                }
                workshop_slots::end_host(&cooked, hosting.as_deref());
            }
            None => {
                drop(lease);
                workshop_slots::end_host(&cooked, hosting.as_deref());
            }
        }
        RUNNING.store(false, Ordering::SeqCst);
    });
}

#[derive(Default)]
struct State {
    path: Option<String>,
    map: Option<SlotMap>,
}

/// Looks the hosted map up once per hosted file; hashing and copying a big map
/// into the cache happens on a worker so replying to a peer never waits on it.
#[derive(Clone)]
pub struct HostedMap {
    state: Arc<Mutex<State>>,
    cache_dir: PathBuf,
    list: PathBuf,
}

impl HostedMap {
    pub fn new(cache_dir: PathBuf, cooked: &Path) -> Self {
        Self { state: Arc::default(), cache_dir, list: cooked.parent().unwrap_or(cooked).join("HbxWS.json") }
    }

    /// The map being hosted, once it is ready to be served.
    pub fn current(&self) -> Option<SlotMap> {
        let path = hebnix_sdk::log::hosted_map(None);
        let mut state = self.state.lock().ok()?;
        if state.path != path {
            state.path = path.clone();
            state.map = None;
            if let Some(path) = path {
                let (me, cache_dir, list) = (self.state.clone(), self.cache_dir.clone(), self.list.clone());
                std::thread::spawn(move || {
                    let map = describe(Path::new(&path), &cache_dir, &list);
                    if let Ok(mut state) = me.lock() {
                        if state.path.as_deref() == Some(path.as_str()) {
                            state.map = map;
                        }
                    }
                });
            }
        }
        state.map.clone()
    }
}

/// Name the hosted file for peers and make sure the cache can serve it.
fn describe(hosted: &Path, cache_dir: &Path, list: &Path) -> Option<SlotMap> {
    // a slot copy stands for the installed map, which names the id, title and file
    let original = crate::patcher::workshop_slots::original(hosted);
    let file = original.as_deref().unwrap_or(hosted);
    let package = if original.is_some() { hosted.file_stem()?.to_string_lossy().to_string() } else { String::new() };
    let folder = file.parent()?;
    let id = map_id(file, |_| ())?;
    let cached = cache_dir.join(format!("{id}.upk"));
    if !cached.is_file() {
        std::fs::create_dir_all(cache_dir).ok()?;
        super::local_import::copy_map(file, &cached).ok()?;
    }
    let meta: serde_json::Value = std::fs::read_to_string(folder.join(META))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let loader: serde_json::Value = std::fs::read_to_string(list).ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|list| list["Items"].as_array()?.iter().find(|item| {
            let Some(path) = item["FullPath"].as_str() else { return false; };
            let path = crate::patcher::game_path::from_game(path);
            let path = path.as_path();
            match (std::fs::canonicalize(path), std::fs::canonicalize(hosted)) {
                (Ok(a), Ok(b)) => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
                _ => Path::new(path) == hosted,
            }
        }).cloned()).unwrap_or_default();
    let text = |key: &str| {
        let loader_key = match key { "title" => "Title", "author" => "AuthorName", _ => "Description" };
        meta[key].as_str().filter(|text| !text.is_empty())
            .or_else(|| loader[loader_key].as_str()).unwrap_or_default().to_string()
    };
    let stem = file.file_stem()?.to_string_lossy().to_string();
    // a local preview-server address or an imported banner means peers get the image itself instead
    let preview_url = [meta["preview_url"].as_str(), loader["PreviewURL"].as_str()]
        .into_iter()
        .flatten()
        .filter(|url| !super::is_local_banner(url))
        .map(crate::multiplayer_lan::clean_preview_url)
        .find(|url| !url.is_empty())
        .unwrap_or_default();
    Some(SlotMap {
        slot: HOSTING_SLOT.to_string(),
        file: stem.clone(),
        package,
        local: is_local_map_id(&id),
        name: Some(text("title")).filter(|t| !t.is_empty()).unwrap_or(stem),
        author: text("author"),
        description: text("description"),
        preview_url,
        id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_free_shares_a_peers_slot_for_the_same_map_and_skips_taken_ones() {
        let advertised = vec![(1, "253".to_string()), (2, "local_abc".to_string())];
        assert_eq!(pick_free("local_abc", &advertised), Some(2));
        assert_eq!(pick_free("999", &advertised), Some(3));
        assert_eq!(slot_number("hbx_slot007"), Some(7));
        assert_eq!(slot_number("LethWhirlyTanks2"), None);
    }
}
