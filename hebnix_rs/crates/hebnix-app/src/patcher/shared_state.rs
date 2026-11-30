//! Patch records that belong to a Rocket League folder rather than to one Hebnix
//! install. Windows and Linux can share the same game folder (`D:\...` on one,
//! `/mnt/...` on the other), so records kept in Hebnix's own folder go stale when
//! the other OS patches the game. They live in `TAGame/HebnixState` instead: next
//! to the game, but outside `Backups`, which a game update archives and deletes.
use std::fs;
use std::path::{Path, PathBuf};

/// `TAGame/HebnixState/<name>` for the game whose packages are in `cooked`.
pub(crate) fn folder(cooked: &Path, name: &str) -> PathBuf {
    cooked.parent().unwrap_or(cooked).join("HebnixState").join(name)
}

/// Move the records in `old` into `new` once. Nothing happens when `new` already has
/// `marker`, or `old` has none. Files that `keep` rejects stay where they are. The
/// marker is copied last, so a move that stops halfway is retried from `old`.
pub(crate) fn adopt(old: &Path, new: &Path, marker: &str, keep: impl Fn(&Path) -> bool) -> Result<bool, String> {
    if new.join(marker).exists() || !old.join(marker).is_file() {
        return Ok(false);
    }
    let mut files = Vec::new();
    collect(old, old, &mut files)?;
    files.retain(|relative| relative != Path::new(marker) && keep(relative));
    for relative in files.iter().map(PathBuf::as_path).chain([Path::new(marker)]) {
        let destination = new.join(relative);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::copy(old.join(relative), &destination).map_err(|e| format!("{}: {e}", destination.display()))?;
    }
    for relative in files.iter().map(PathBuf::as_path).chain([Path::new(marker)]) {
        let _ = fs::remove_file(old.join(relative));
    }
    remove_empty(old);
    Ok(true)
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_dir() {
            collect(root, &path, out)?;
        } else if let Ok(relative) = path.strip_prefix(root) {
            out.push(relative.to_path_buf());
        }
    }
    Ok(())
}

fn remove_empty(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                remove_empty(&entry.path());
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopt_moves_records_once_and_marker_last() {
        let root = std::env::temp_dir().join(format!("hebnix-shared-state-{:016x}", rand::random::<u64>()));
        let old = root.join("old");
        let new = root.join("new");
        fs::create_dir_all(old.join("exports")).unwrap();
        fs::write(old.join("manifest.json"), b"{}").unwrap();
        fs::write(old.join("exports/abc"), b"payload").unwrap();
        fs::write(old.join("runtime.ini"), b"per-os").unwrap();
        assert!(adopt(&old, &new, "manifest.json", |path| path != Path::new("runtime.ini")).unwrap());
        assert_eq!(fs::read(new.join("exports/abc")).unwrap(), b"payload");
        assert!(new.join("manifest.json").is_file());
        assert!(!new.join("runtime.ini").exists());
        assert!(old.join("runtime.ini").is_file(), "rejected files stay behind");
        assert!(!old.join("manifest.json").exists());
        // a second call leaves the adopted records alone
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("manifest.json"), b"stale").unwrap();
        assert!(!adopt(&old, &new, "manifest.json", |_| true).unwrap());
        assert_eq!(fs::read(new.join("manifest.json")).unwrap(), b"{}");
        fs::remove_dir_all(root).unwrap();
    }
}
