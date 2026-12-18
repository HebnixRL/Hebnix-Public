//! Case-insensitive lookup of game files.
//!
//! Package names in item catalogs and inside UPK streaming references do not
//! always match the on-disk casing (`park_sfx` vs `Park_SFX.upk`). Windows does
//! not care, but Linux filesystems are case-sensitive, so every lookup of a
//! file inside the game folder goes through [`resolve`].
//!
//! Some packages also ship under hashed file names (see
//! [`super::hashed_packages`]): when `<package>_SF.upk` is not on disk,
//! [`resolve`] returns the hashed file that holds that package.
use std::path::{Path, PathBuf};

/// `resolved` if it exists, else the hashed file holding the package `name`,
/// else `resolved` (so a new file keeps the requested name).
fn or_hashed(dir: &Path, name: &Path, resolved: PathBuf) -> PathBuf {
    if !super::hashed_packages::applies(name) || resolved.exists() {
        return resolved;
    }
    super::hashed_packages::lookup(dir, name).unwrap_or(resolved)
}

/// Windows filesystems are case-insensitive, so a plain join is enough.
#[cfg(target_os = "windows")]
pub fn resolve(dir: &Path, name: impl AsRef<Path>) -> PathBuf {
    let name = name.as_ref();
    or_hashed(dir, name, dir.join(name))
}

#[cfg(target_os = "linux")]
pub use linux::resolve;

/// A path as the game sees it. Under Proton the game is a Windows program,
/// so an absolute Linux path is handed over through Wine's Z: drive (which
/// maps to /); the game cannot open a path that starts with '/'.
#[cfg(target_os = "linux")]
pub fn for_game(path: &Path) -> String {
    let text = path.to_string_lossy();
    if text.starts_with('/') {
        format!("Z:{}", text.replace('/', "\\"))
    } else {
        text.into_owned()
    }
}

#[cfg(not(target_os = "linux"))]
pub fn for_game(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The file behind a path written for the game with [`for_game`].
#[cfg(target_os = "linux")]
pub fn from_game(path: &str) -> PathBuf {
    match path.strip_prefix("Z:").or_else(|| path.strip_prefix("z:")) {
        Some(rest) if rest.starts_with('\\') => PathBuf::from(rest.replace('\\', "/")),
        _ => PathBuf::from(path),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn from_game(path: &str) -> PathBuf {
    PathBuf::from(path)
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::fs;
    use std::path::{Component, Path, PathBuf};
    use std::sync::{Mutex, OnceLock};
    use std::time::SystemTime;

    struct DirIndex {
        modified: SystemTime,
        files: HashMap<String, OsString>,
    }

    static INDEX: OnceLock<Mutex<HashMap<PathBuf, DirIndex>>> = OnceLock::new();

    /// Return the existing file in `dir` whose name matches `name` ignoring ASCII
    /// case. An exact match is preferred; when nothing matches, `dir.join(name)`
    /// is returned so new files keep the requested name.
    pub fn resolve(dir: &Path, name: impl AsRef<Path>) -> PathBuf {
        let name = name.as_ref();
        let exact = dir.join(name);
        if exact.exists() {
            return exact;
        }
        let mut resolved = dir.to_path_buf();
        for component in name.components() {
            let Component::Normal(part) = component else {
                return exact;
            };
            resolved = match lookup(&resolved, part.to_str()) {
                Some(found) => resolved.join(found),
                None => resolved.join(part),
            };
        }
        super::or_hashed(dir, name, resolved)
    }

    fn lookup(dir: &Path, name: Option<&str>) -> Option<OsString> {
        let key = name?.to_ascii_lowercase();
        // The directory's mtime changes whenever an entry is added, removed or
        // renamed, so a cached listing stays valid until then.
        let modified = fs::metadata(dir).and_then(|m| m.modified()).ok()?;
        let mut cache = INDEX.get_or_init(Default::default).lock().ok()?;
        let stale = cache
            .get(dir)
            .is_none_or(|index| index.modified != modified);
        if stale {
            let mut files = HashMap::new();
            for entry in fs::read_dir(dir).ok()?.flatten() {
                let file_name = entry.file_name();
                if let Some(text) = file_name.to_str() {
                    files.entry(text.to_ascii_lowercase()).or_insert(file_name);
                }
            }
            cache.insert(dir.to_path_buf(), DirIndex { modified, files });
        }
        cache.get(dir)?.files.get(&key).cloned()
    }

}
