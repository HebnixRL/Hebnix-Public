//! finds and downloads rocket league workshop maps from the steam workshop,
//! straight from the client, so a player can grab maps that aren't in the
//! hebnix catalog:
//!
//!  1. search goes through the hebnix workshop api (it holds the steam web
//!     api key), or the player pastes a workshop link/id,
//!  2. steam's public web api says what the item is (and that it really is
//!     a rocket league item -- nothing else is ever downloaded),
//!  3. the hebnix workshop api hands back the depot manifest and key, and
//!     the files come straight from steam's CDN (see steam_cdn.rs) -- no
//!     api key, steam login or .net runtime needed,
//!  4. the biggest non-boilerplate file is the map, it goes through the
//!     same import as a hand-picked map (see local_import.rs).

use crate::i18n::t;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use super::steam_cdn;

const STEAM_DETAILS_URL: &str =
    "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/";
const RL_APPID: &str = "252950";

/// files the rocket league SDK bundles into every workshop map -- never the
/// map itself, however big they are
const BOILERPLATE: [&str; 3] = [
    "maptemplates.upk",
    "editorlandscaperesources.upk",
    "workshopiteminfo.json",
];
const IMAGE_EXTS: [&str; 6] = ["jpg", "jpeg", "jfif", "png", "webp", "bmp"];

// pure helpers

/// a workshop id from a bare number or a steam workshop url
pub fn parse_workshop_id(text: &str) -> Option<String> {
    let text = text.trim();
    if !text.is_empty() && text.len() <= 20 && text.chars().all(|c| c.is_ascii_digit()) {
        return Some(text.to_string());
    }
    let start = text.find("?id=").or_else(|| text.find("&id="))? + 4;
    let digits: String = text[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    (!digits.is_empty() && digits.len() <= 20).then_some(digits)
}

#[derive(Debug, PartialEq, Eq)]
pub struct WorkshopDetails {
    pub title: String,
    pub creator: String,
    pub description: String,
    pub preview_url: String,
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// reads steam's GetPublishedFileDetails reply, refusing anything that isn't
/// a rocket league workshop item
pub fn parse_details(reply: &Value, wid: &str) -> Result<WorkshopDetails, String> {
    let details = reply
        .pointer("/response/publishedfiledetails/0")
        .ok_or("Steam sent back nothing for that id.")?;
    if details.get("result").map(text_of).as_deref() != Some("1") {
        return Err("Steam has no workshop item with that id.".to_string());
    }
    let app = details
        .get("consumer_app_id")
        .map(text_of)
        .unwrap_or_default();
    if app != RL_APPID {
        return Err("That workshop item isn't for Rocket League.".to_string());
    }
    let field = |key: &str| details.get(key).map(text_of).unwrap_or_default();
    let title = field("title");
    Ok(WorkshopDetails {
        title: if title.trim().is_empty() {
            format!("Workshop Item {wid}")
        } else {
            title
        },
        creator: field("creator"),
        description: strip_bbcode(&field("description")),
        preview_url: field("preview_url"),
    })
}

/// steam descriptions use bbcode ([h1], [b], [url=..]); drop the tags
pub fn strip_bbcode(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find(']') {
            Some(close)
                if after[..close]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "=\"'.:/_ -".contains(c))
                    && !after[..close].is_empty() =>
            {
                rest = &after[close + 1..];
            }
            _ => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extension_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

fn walk_files(dir: &Path, out: &mut Vec<(PathBuf, u64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_files(&path, out);
        } else if let Ok(meta) = entry.metadata() {
            out.push((path, meta.len()));
        }
    }
}

/// the map inside a downloaded workshop item: the biggest file that isn't an
/// image or SDK boilerplate, preferring real .upk/.udk files
pub fn find_map_file(dir: &Path) -> Option<PathBuf> {
    let mut files = Vec::new();
    walk_files(dir, &mut files);
    files.retain(|(path, _)| {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        !IMAGE_EXTS.contains(&extension_of(path).as_str()) && !BOILERPLATE.contains(&name.as_str())
    });
    let biggest = |candidates: Vec<&(PathBuf, u64)>| {
        candidates
            .into_iter()
            .max_by_key(|(_, size)| *size)
            .map(|(path, _)| path.clone())
    };
    let packages: Vec<_> = files
        .iter()
        .filter(|(path, _)| matches!(extension_of(path).as_str(), "upk" | "udk"))
        .collect();
    biggest(packages).or_else(|| biggest(files.iter().collect()))
}

/// a preview image that came inside the download, preferring one named
/// "preview", then the biggest. tiny icons are skipped.
pub fn find_bundled_preview(dir: &Path) -> Option<PathBuf> {
    let mut files = Vec::new();
    walk_files(dir, &mut files);
    files
        .into_iter()
        .filter(|(path, size)| *size > 1024 && IMAGE_EXTS.contains(&extension_of(path).as_str()))
        .max_by_key(|(path, size)| {
            let named = path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().contains("preview"));
            (named, *size)
        })
        .map(|(path, _)| path)
}

// download

/// the title/author/description from the WorkshopItemInfo.json the SDK puts
/// in every workshop upload
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ItemInfo {
    pub title: String,
    pub author: String,
    pub description: String,
}

fn json_text(object: &Value, key: &str) -> String {
    object
        .as_object()
        .and_then(|map| map.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)))
        .map(|(_, v)| text_of(v))
        .unwrap_or_default()
}

/// reads a WorkshopItemInfo.json (keys in any letter case); None if it has
/// nothing useful in it
pub fn parse_item_info(text: &str) -> Option<ItemInfo> {
    let json: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let info = ItemInfo {
        title: json_text(&json, "title"),
        author: json_text(&json, "author"),
        description: strip_bbcode(&json_text(&json, "description")),
    };
    (info != ItemInfo::default()).then_some(info)
}

pub(super) fn read_item_info(dir: &Path) -> Option<ItemInfo> {
    let mut files = Vec::new();
    walk_files(dir, &mut files);
    files
        .into_iter()
        .filter(|(path, size)| {
            *size < 1024 * 1024
                && path.file_name().is_some_and(|n| {
                    n.to_string_lossy()
                        .eq_ignore_ascii_case("workshopiteminfo.json")
                })
        })
        .find_map(|(path, _)| parse_item_info(&std::fs::read_to_string(path).ok()?))
}

pub(super) fn fetch_details(wid: &str) -> Result<WorkshopDetails, String> {
    let response = ureq::post(STEAM_DETAILS_URL)
        .timeout(Duration::from_secs(15))
        .send_form(&[("itemcount", "1"), ("publishedfileids[0]", wid)])
        .map_err(|e| format!("Steam lookup failed: {e}"))?;
    let mut body = String::new();
    response
        .into_reader()
        .take(2 * 1024 * 1024)
        .read_to_string(&mut body)
        .map_err(|e| e.to_string())?;
    let reply: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    parse_details(&reply, wid)
}

// search

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchSort {
    Popular,
}

impl SearchSort {
    fn api_value(self) -> &'static str {
        match self {
            SearchSort::Popular => "popular",
        }
    }

}

/// one search result from the workshop api
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct SearchItem {
    pub wid: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub file_size: u64,
    #[serde(default)]
    pub subscriptions: u64,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub preview_url: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SearchPage {
    pub items: Vec<SearchItem>,
    pub total: u64,
    /// pass back to get the next page; None on the last one
    pub next_cursor: Option<String>,
}

/// reads the workshop api's search reply, dropping anything without a valid
/// workshop id
pub fn parse_search(reply: &Value) -> Result<SearchPage, String> {
    let items: Vec<SearchItem> = reply
        .get("items")
        .and_then(Value::as_array)
        .ok_or("The search reply had no results list.")?
        .iter()
        .filter_map(|item| serde_json::from_value::<SearchItem>(item.clone()).ok())
        .filter(|item| parse_workshop_id(&item.wid).as_deref() == Some(item.wid.as_str()))
        .map(|mut item| {
            if item.title.trim().is_empty() {
                item.title = format!("Workshop Item {}", item.wid);
            }
            item
        })
        .collect();
    Ok(SearchPage {
        total: reply.get("total").and_then(Value::as_u64).unwrap_or(items.len() as u64),
        next_cursor: reply
            .get("next_cursor")
            .and_then(Value::as_str)
            .filter(|cursor| !cursor.is_empty())
            .map(str::to_string),
        items,
    })
}

fn encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

pub(super) fn search(query: &str, sort: SearchSort, cursor: Option<&str>) -> Result<SearchPage, String> {
    let mut path = format!("/search?q={}&sort={}", encode(query.trim()), sort.api_value());
    if let Some(cursor) = cursor {
        path.push_str(&format!("&cursor={}", encode(cursor)));
    }
    parse_search(&steam_cdn::api_get(&path)?)
}
