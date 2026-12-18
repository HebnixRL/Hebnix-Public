//! Packages the game ships under hashed file names.
//!
//! Newer cosmetics are cooked into files named `p` + 20 hex digits
//! (`p2e0952cbed2da5a64be9_SF.upk`, with `_T_SF.upk` thumbnails beside them)
//! instead of `body_TwilightEagleT1_SF.upk`. Item catalogs still give the
//! package name, so a lookup by name finds nothing and the item looks
//! uninstalled. The package name survives inside each file as its top-level
//! export, so this reads those names from the (encrypted) headers and maps
//! them back to the hashed files.
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

/// A header is a few KiB; anything past this is not a package header.
const MAX_HEADER: u64 = 64 << 20;

#[derive(Clone, PartialEq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

#[derive(Default)]
struct DirIndex {
    modified: Option<SystemTime>,
    /// hashed file -> its stamp and top-level export names
    files: HashMap<OsString, (Stamp, Vec<String>)>,
    /// lowercase `<package>_sf.upk` -> hashed file
    by_name: HashMap<String, OsString>,
}

static INDEX: OnceLock<Mutex<HashMap<PathBuf, DirIndex>>> = OnceLock::new();

/// Whether `name` is a hashed package file: `p` + 20 hex digits, then `_SF.upk`
/// or another `_..._SF.upk` suffix such as `_T_SF.upk`.
fn is_hashed(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() > 21
        && bytes[0] == b'p'
        && bytes[1..21].iter().all(u8::is_ascii_hexdigit)
        && bytes[21] == b'_'
        && name.to_ascii_lowercase().ends_with("_sf.upk")
}

/// Whether a lookup of `name` may be answered by a hashed package: a bare
/// `<package>_SF.upk` file name.
pub(crate) fn applies(name: &Path) -> bool {
    let mut parts = name.components();
    let (Some(std::path::Component::Normal(only)), None) = (parts.next(), parts.next()) else {
        return false;
    };
    only.to_str()
        .is_some_and(|text| !is_hashed(text) && text.to_ascii_lowercase().ends_with("_sf.upk"))
}

/// The hashed file in `dir` that holds the package `name` (`body_X_SF.upk`), if any.
pub(crate) fn lookup(dir: &Path, name: &Path) -> Option<PathBuf> {
    let key = name.to_str()?.to_ascii_lowercase();
    let mut cache = INDEX.get_or_init(Default::default).lock().ok()?;
    let index = cache.entry(dir.to_path_buf()).or_default();
    // A directory's mtime changes whenever an entry is added, removed or
    // renamed, which is how a game update brings new hashed files.
    let modified = fs::metadata(dir).and_then(|meta| meta.modified()).ok();
    if modified.is_none() || index.modified != modified {
        refresh(dir, index);
        index.modified = modified;
    }
    index.by_name.get(&key).map(|file| dir.join(file))
}

fn refresh(dir: &Path, index: &mut DirIndex) {
    let started = std::time::Instant::now();
    let Ok(entries) = fs::read_dir(dir) else {
        *index = DirIndex::default();
        return;
    };
    let mut files = HashMap::new();
    let mut read = 0usize;
    for entry in entries.flatten() {
        let file = entry.file_name();
        if !file.to_str().is_some_and(is_hashed) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let stamp = Stamp { len: meta.len(), modified: meta.modified().ok() };
        let names = match index.files.remove(&file) {
            Some((old, names)) if old == stamp => names,
            _ => {
                read += 1;
                match package_names(&entry.path()) {
                    Ok(names) => names,
                    Err(error) => {
                        tracing::debug!(file = %entry.path().display(), %error, "unreadable hashed package");
                        Vec::new()
                    }
                }
            }
        };
        files.insert(file, (stamp, names));
    }
    // Sorted, so a name two files claim always resolves to the same one.
    let mut sorted: Vec<_> = files.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut by_name = HashMap::new();
    for (file, (_, names)) in &sorted {
        if let Some(name) = main_package(file, names, &files) {
            by_name
                .entry(format!("{}_sf.upk", name.to_ascii_lowercase()))
                .or_insert_with(|| (*file).clone());
        }
    }
    if read > 0 {
        tracing::info!(
            dir = %dir.display(),
            files = files.len(),
            read,
            names = by_name.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "indexed hashed game packages"
        );
    }
    index.files = files;
    index.by_name = by_name;
}

/// A file's own packages: its top-level exports less the seek-free referencer
/// and the export named after the file itself.
fn own_packages<'a>(file: &str, names: &'a [String]) -> Vec<&'a String> {
    let stem = file.strip_suffix(".upk").unwrap_or(file);
    names
        .iter()
        .filter(|name| {
            !name.eq_ignore_ascii_case("StandaloneSeekFreeReferencer")
                && !name.eq_ignore_ascii_case(stem)
        })
        .collect()
}

/// The package a hashed file was cooked for. A cooked package also carries
/// every package it depends on as a top-level export (a decal holds its
/// body), so the main one is told apart by the thumbnail beside it:
/// `pX_T_SF.upk` holds only `<main>_T`. A file with no such thumbnail counts
/// only if it holds a single package.
fn main_package(
    file: &OsString,
    names: &[String],
    files: &HashMap<OsString, (Stamp, Vec<String>)>,
) -> Option<String> {
    let file = file.to_str()?;
    let own = own_packages(file, names);
    if file.to_ascii_lowercase().ends_with("_t_sf.upk") {
        return match own.as_slice() {
            [only] => Some((*only).clone()),
            _ => None,
        };
    }
    let thumbnail = format!("{}_T_SF.upk", &file[..file.len() - "_SF.upk".len()]);
    let from_thumbnail: Option<String> = files
        .iter()
        .find(|(name, _)| name.to_str().is_some_and(|name| name.eq_ignore_ascii_case(&thumbnail)))
        .and_then(|(name, (_, names))| {
            let thumbnail_own = own_packages(name.to_str()?, names);
            let [only] = thumbnail_own.as_slice() else { return None };
            let lower = only.to_ascii_lowercase();
            let main = lower.strip_suffix("_t")?;
            own.iter().find(|name| name.eq_ignore_ascii_case(main)).map(|name| (*name).clone())
        });
    match (from_thumbnail, own.as_slice()) {
        (Some(main), _) => Some(main),
        (None, [only]) => Some((*only).clone()),
        _ => None,
    }
}

/// The top-level export names of the package at `path`, from its header.
pub(crate) fn package_names(path: &Path) -> Result<Vec<String>, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut start = [0u8; 12];
    file.read_exact(&mut start).map_err(|e| e.to_string())?;
    let total = u64::from(u32::from_le_bytes([start[8], start[9], start[10], start[11]]));
    if total > MAX_HEADER {
        return Err(format!("implausible header size {total}"));
    }
    // one extra AES block: an ECB-encrypted header is rounded up to 16 bytes
    let mut raw = start.to_vec();
    file.take(total + 16)
        .read_to_end(&mut raw)
        .map_err(|e| e.to_string())?;
    super::upk_package::top_level_export_names(&raw)
}

/// Every package name the hashed files in `dir` hold, with the file it is in.
/// For diagnostics.
pub(crate) fn names(dir: &Path) -> Vec<(String, PathBuf)> {
    lookup(dir, Path::new("_sf.upk"));
    let Some(cache) = INDEX.get().and_then(|index| index.lock().ok()) else {
        return Vec::new();
    };
    let mut out: Vec<_> = cache
        .get(dir)
        .into_iter()
        .flat_map(|index| index.by_name.iter())
        .map(|(name, file)| (name.clone(), dir.join(file)))
        .collect();
    out.sort();
    out
}
