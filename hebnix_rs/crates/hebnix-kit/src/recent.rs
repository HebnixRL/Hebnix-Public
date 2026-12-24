//! Disk questions asked every frame, answered from memory for a second.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

type Seen = Mutex<Option<HashMap<PathBuf, (Instant, bool)>>>;

fn recent(seen: &Seen, path: &Path, look: fn(&Path) -> bool) -> bool {
    let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_default();
    if let Some((at, answer)) = seen.get(path) && at.elapsed() < Duration::from_secs(1) {
        return *answer;
    }
    let answer = look(path);
    seen.insert(path.to_owned(), (Instant::now(), answer));
    answer
}

/// `path.is_dir()`, at most a second old.
pub fn is_dir(path: &Path) -> bool {
    static SEEN: Seen = Mutex::new(None);
    recent(&SEEN, path, Path::is_dir)
}

/// `path.is_file()`, at most a second old.
pub fn is_file(path: &Path) -> bool {
    static SEEN: Seen = Mutex::new(None);
    recent(&SEEN, path, Path::is_file)
}
