//! decrypt + read RL .save files. the property tree is a serde_json::Value
//! with typed accessors on top via SaveData.

pub mod accessors;
pub mod bakkes_code;
pub mod binary_parser;
pub mod binary_serializer;
pub mod configuration;
pub mod crypto;
pub mod file_io;
pub mod item_cleanup;
pub mod loadout_code;
pub mod loadout_edit;
pub mod models;

pub use accessors::SaveData;
pub use configuration::{
    ConfigurationEditorKind, ConfigurationValue, list_configuration, restore_configuration,
    update_configuration, validate_configuration,
};
pub use file_io::{RawSave, assemble_savedata, parse_savedata};
pub use models::*;

use std::path::{Path, PathBuf};

use crate::utils::constants::{SAVE_PATH_EPIC, SAVE_PATH_STEAM};

/// decrypt + parse a .save into a typed SaveData
pub fn load(filepath: &Path, check_crc: bool) -> Result<SaveData, crypto::SaveError> {
    let raw = parse_savedata(filepath, check_crc)?;
    Ok(SaveData::from_raw(raw, filepath.to_path_buf()))
}

/// stem of an account save, with or without the rotation suffix
fn is_account_save_stem(stem: &str) -> bool {
    let base = match stem.split_once('_') {
        Some((base, suffix))
            if !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_digit()) =>
        {
            base
        }
        Some(_) => return false,
        None => stem,
    };
    let hex32 = base.len() == 32 && base.chars().all(|c| c.is_ascii_hexdigit());
    let numeric = (10..=20).contains(&base.len()) && base.chars().all(|c| c.is_ascii_digit());
    hex32 || numeric
}

/// newest account *.save in the DBE_Production dir
pub fn find_save_file(save_data_path: Option<&Path>) -> Option<PathBuf> {
    let dir = match save_data_path {
        Some(p) => p.to_path_buf(),
        None => detect_save_data_path()?,
    };
    account_save_files(&dir)
        .into_iter()
        .next()
        .map(|(_, path)| path)
}

/// Shared chronological ordering for default selection and account discovery.
fn account_save_files(dir: &Path) -> Vec<(std::time::SystemTime, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut saves: Vec<_> = entries
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .map(|ext| ext.eq_ignore_ascii_case("save"))
                .unwrap_or(false)
        })
        .filter(|e| {
            e.path()
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(is_account_save_stem)
        })
        .filter_map(|e| {
            let metadata = e.metadata().ok()?;
            if !metadata.is_file() {
                return None;
            }
            let mtime = metadata.modified().unwrap_or(std::time::UNIX_EPOCH);
            Some((mtime, e.path()))
        })
        .collect();
    saves.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    saves
}

/// The newest local save for one Rocket League account.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SaveAccount {
    pub account_id: String,
    pub display_name: String,
    pub path: PathBuf,
}

/// A launch log's `-epicusername` value, or None when it is empty. Some
/// launchers pass it as `\"\"`, which would otherwise become the name and stop
/// older logs with the real name from being read.
fn log_name(raw: &str) -> Option<String> {
    let name = raw.trim().trim_matches(|c| c == '"' || c == '\\').trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// How much of a launch log is searched for the account name. The game logs its command
/// line in the first lines, and the rest can be hundreds of MB.
const LOG_HEAD: u64 = 256 * 1024;

/// `(account id, name)` pairs from the start of one launch log, first name per id. This
/// runs on every account lookup, on the ui thread for plugins, so a log is only read
/// again when its size or modified time changes.
fn log_accounts(path: &Path) -> Vec<(String, String)> {
    type Stamp = (u64, Option<std::time::SystemTime>);
    static CACHE: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, (Stamp, Vec<(String, String)>)>>> =
        std::sync::Mutex::new(None);
    let stamp: Stamp = match std::fs::metadata(path) {
        Ok(meta) => (meta.len(), meta.modified().ok()),
        Err(_) => return Vec::new(),
    };
    if stamp.1.is_some() {
        let hit = CACHE.lock().ok().and_then(|c| c.as_ref()?.get(path).cloned());
        if let Some((cached, found)) = hit {
            if cached == stamp {
                return found;
            }
        }
    }
    let id_re = regex::Regex::new(r"-epicuserid=([0-9a-fA-F]{32})").expect("valid epic id regex");
    let name_re =
        regex::Regex::new(r#"-epicusername=(?:"([^"]+)"|(\S+))"#).expect("valid epic name regex");
    let mut found: Vec<(String, String)> = Vec::new();
    if let Ok(file) = std::fs::File::open(path) {
        use std::io::{BufRead, Read};
        let mut reader = std::io::BufReader::new(file.take(LOG_HEAD));
        let mut raw = Vec::new();
        while matches!(reader.read_until(b'\n', &mut raw), Ok(n) if n > 0) {
            let line = String::from_utf8_lossy(&raw);
            if line.contains("-epicuserid=") {
                if let Some(id) = id_re
                    .captures(&line)
                    .and_then(|capture| capture.get(1))
                    .map(|value| value.as_str().to_ascii_lowercase())
                {
                    if !found.iter().any(|(known, _)| *known == id) {
                        if let Some(name) = name_re
                            .captures(&line)
                            .and_then(|capture| capture.get(1).or_else(|| capture.get(2)))
                            .and_then(|value| log_name(value.as_str()))
                        {
                            found.push((id, name));
                        }
                    }
                }
            }
            raw.clear();
        }
    }
    if let Ok(mut cache) = CACHE.lock() {
        cache.get_or_insert_with(Default::default).insert(path.to_path_buf(), (stamp, found.clone()));
    }
    found
}

fn account_display_names(save_dir: &Path) -> std::collections::HashMap<String, String> {
    let mut names = std::collections::HashMap::new();
    let Some(tagame) = save_dir.parent().and_then(Path::parent) else {
        return names;
    };
    let logs = tagame.join("Logs");
    let Ok(entries) = std::fs::read_dir(logs) else {
        return names;
    };
    let mut logs: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("log"))
        })
        .collect();
    logs.sort_by_key(|path| {
        std::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
    });
    logs.reverse();
    for path in logs {
        for (id, name) in log_accounts(&path) {
            names.entry(id).or_insert(name);
        }
    }
    names
}

/// Return the newest save per account, ordered from newest to oldest.
/// Names from launch logs are optional labels, never a requirement for discovery.
/// Generic profile names and historical tournament creator names are not used.
/// With no path, accounts from both the Steam and Epic folders are returned,
/// the detected folder's first.
pub fn find_save_accounts(save_data_path: Option<&Path>) -> Vec<SaveAccount> {
    let dirs = match save_data_path {
        Some(path) => vec![path.to_path_buf()],
        None => {
            let mut dirs: Vec<PathBuf> = detect_save_data_path().into_iter().collect();
            if let Some(docs) = crate::utils::paths::documents_dir() {
                for rel in [SAVE_PATH_STEAM, SAVE_PATH_EPIC] {
                    let dir = docs.join(rel);
                    if !dirs.contains(&dir) {
                        dirs.push(dir);
                    }
                }
            }
            dirs
        }
    };
    let mut seen = std::collections::HashSet::new();
    let mut accounts = Vec::new();
    for dir in dirs {
        let names = account_display_names(&dir);
        for (_, path) in account_save_files(&dir) {
            let stem = path
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or_default();
            let account_id = stem.split('_').next().unwrap_or(stem).to_ascii_lowercase();
            if !seen.insert(account_id.clone()) {
                continue;
            }
            let display_name = names
                .get(&account_id)
                .map(|name| name.trim())
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Account ({account_id})"));
            accounts.push(SaveAccount {
                account_id,
                display_name,
                path,
            });
        }
    }
    accounts
}

/// find the right save data path (steam or epic). tries the running game
/// first, else picks whichever path has the newest .save.
pub fn detect_save_data_path() -> Option<PathBuf> {
    let docs = crate::utils::paths::documents_dir()?;
    preferred_save_data_path(
        &docs,
        crate::process::find_rocket_league().map(|rl| rl.save_data_path),
    )
}

fn preferred_save_data_path(docs: &Path, preferred: Option<PathBuf>) -> Option<PathBuf> {
    preferred
        .filter(|path| find_save_file(Some(path)).is_some())
        .or_else(|| newest_save_data_path(docs))
}

fn newest_save_data_path(docs: &Path) -> Option<PathBuf> {
    let mut best_path: Option<PathBuf> = None;
    let mut best_mtime: Option<std::time::SystemTime> = None;

    for rel in [SAVE_PATH_STEAM, SAVE_PATH_EPIC] {
        let candidate = docs.join(rel);
        if !candidate.is_dir() {
            continue;
        }
        if let Some(latest) = find_save_file(Some(&candidate)) {
            if let Ok(mtime) = latest.metadata().and_then(|m| m.modified()) {
                if best_mtime.map(|b| mtime > b).unwrap_or(true) {
                    best_mtime = Some(mtime);
                    best_path = Some(candidate);
                }
            }
        }
    }
    best_path
}
