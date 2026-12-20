//! The map this player is hosting a LAN match on right now, announced to the
//! other players so they can download it into their Workshop menu.
//!
//! The game logs the hosted file's path (`hebnix_sdk::log::hosted_map`). Maps
//! Hebnix installed sit in a `hebnix_<id>` folder and keep that id; any other
//! map (Steam workshop, hand-made) is shared as `local_<hash>`, the same id an
//! imported map gets, so peers verify the download against its own name.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::multiplayer_lan::{SlotMap, hash_file, is_local_map_id, local_map_id, valid_map_id};

use super::ingame_menu::META;

/// `SlotMap::slot` of the hosted map. Not a map slot, so older versions ignore it.
pub const HOSTING_SLOT: &str = "Hosting";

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
    let id = folder
        .file_name()?
        .to_str()?
        .strip_prefix(crate::patcher::workshop_menu::MAP_DIR_PREFIX)
        .filter(|id| valid_map_id(id) && !is_local_map_id(id))
        .map(str::to_string)
        .or_else(|| hash_file(file).ok().map(|hash| local_map_id(&hash)))?;
    let cached = cache_dir.join(format!("{id}.upk"));
    if !cached.is_file() {
        std::fs::create_dir_all(cache_dir).ok()?;
        std::fs::copy(file, &cached).ok()?;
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
