//! Restore points for live game packages. Backup blobs are shared by content.
use super::{backup_guard, painted_swap, wheel_alignment};
use crate::i18n::{t, t_args};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, mpsc},
};

pub(super) const DIR: &str = "UPKHistory";

static INSTALL: &super::patch_queue::PatchQueue = &super::patch_queue::PATCHES;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Recipe {
    pub baseline: String,
    #[serde(default)]
    pub caption: String,
    pub donor: String,
    pub paint: painted_swap::SwapPaint,
    pub alignment: Option<wheel_alignment::Settings>,
    pub owned_paint: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SwapPoint {
    pub active: Option<super::swapper::ActiveSwap>,
    pub sidecars: Vec<(String, String)>,
    pub backups: Vec<(String, String)>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SwapTransition {
    pub before: SwapPoint,
    pub after: SwapPoint,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    file: String,
    label: String,
    before: String,
    after: String,
    #[serde(default)]
    recipe: Option<Recipe>,
    #[serde(default)]
    swap: Option<SwapTransition>,
    #[serde(default)]
    linked: bool,
    #[serde(default)]
    unix_seconds: i64,
    #[serde(default)]
    cleared: bool,
}

fn root(cooked: &Path) -> Result<PathBuf, String> {
    Ok(cooked
        .join("Backups")
        .join(DIR)
        .join(backup_guard::build_id(cooked)?))
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Write a file that is really on the disk once this returns. Without it a power cut can leave
/// the new name on an empty file.
pub(crate) fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = fs::File::create(path)?;
    std::io::Write::write_all(&mut file, bytes)?;
    file.sync_all()
}

/// Put the finished `staged` file in the place of `path`. A crash leaves the old one or the new
/// one there, never half of one as copying over it could.
pub(super) fn move_over(staged: &Path, path: &Path) -> Result<(), String> {
    let result = fs::rename(staged, path);
    if result.is_err() {
        let _ = fs::remove_file(staged);
    }
    result.map_err(|e| format!("Could not write {}: {e}", path.display()))
}

fn swap_in(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temporary = path.with_extension(format!("{}.pending", rand::random::<u64>()));
    let result = write_synced(&temporary, bytes).and_then(|()| fs::rename(&temporary, path));
    let _ = fs::remove_file(temporary);
    result
}

/// Copy a file over another in one step, for backups and what is put back from them.
pub(crate) fn copy_over(source: &Path, path: &Path) -> Result<(), String> {
    swap_in(path, &read(source)?).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn replace(path: &Path, bytes: &[u8]) -> Result<(), String> {
    // only game-sized packages are worth a console line; settings files stay quiet
    let large = bytes.len() > 1 << 20;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if large { super::job_progress::finishing("writing the game package"); }
    if large { crate::toast::console(format!("[Patcher] Writing {name} ({:.1} MB)…", bytes.len() as f64 / 1048576.0)); }
    let result = swap_in(path, bytes);
    if let Err(error) = &result {
        crate::toast::console(format!("[Patcher] Could not write {name}: {error}. Close Rocket League and check antivirus or file permissions"));
    }
    result.map_err(|e| format!("{}: {e}", path.display()))
}

fn valid_file(file: &str) -> bool {
    !file.contains(['/', '\\', ':'])
        && file.to_ascii_lowercase().ends_with(".upk")
        && !file.eq_ignore_ascii_case("TAGame.upk")
}

fn location(cooked: &Path, live: &Path) -> Option<String> {
    let relative = live.strip_prefix(cooked).ok()?;
    let file = relative.file_name()?.to_str()?;
    (valid_file(file)
        && !relative.components().any(|part| {
            let part = part.as_os_str().to_string_lossy();
            part.eq_ignore_ascii_case("Backups") || part.starts_with('.')
        }))
    .then(|| relative.to_string_lossy().into_owned())
}

fn blob_path(store: &Path, id: &str) -> Result<PathBuf, String> {
    if !matches!(id.len(), 32 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid UPK restore point".into());
    }
    Ok(store.join("blobs").join(format!("{id}.upk.bak")))
}

/// The name of the file in `folder` ending in `suffix` which holds exactly `bytes`.
/// Only files of the same length are read.
pub(super) fn find_copy(folder: &Path, prefix: &str, suffix: &str, bytes: &[u8]) -> Option<String> {
    fs::read_dir(folder).ok()?.flatten().find_map(|entry| {
        let name = entry.file_name().into_string().ok()?;
        let id = name.strip_prefix(prefix)?.strip_suffix(suffix)?;
        (entry.metadata().ok()?.len() == bytes.len() as u64
            && fs::read(entry.path()).is_ok_and(|saved| saved == bytes))
        .then(|| id.to_owned())
    })
}

/// A new name for a kept copy. It only identifies the file, it describes nothing.
pub(super) fn new_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

pub(super) fn store_blob(store: &Path, bytes: &[u8]) -> Result<String, String> {
    let folder = store.join("blobs");
    if let Some(id) = find_copy(&folder, "", ".upk.bak", bytes) {
        return Ok(id);
    }
    let id = new_id();
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    replace(&blob_path(store, &id)?, bytes)?;
    Ok(id)
}

fn load_blob(store: &Path, id: &str) -> Result<Vec<u8>, String> {
    read(&blob_path(store, id)?)
}

pub(super) fn baseline(cooked: &Path, bytes: &[u8]) -> Result<String, String> {
    store_blob(&root(cooked)?, bytes)
}

pub(super) fn swap_point(
    cooked: &Path,
    backups: &Path,
    file: &str,
    sidecars: &[String],
    active: Option<super::swapper::ActiveSwap>,
) -> Result<SwapPoint, String> {
    let store = root(cooked)?;
    let files = sidecars
        .iter()
        .map(|name| {
            Ok((
                name.clone(),
                store_blob(&store, &read(&cooked.join(name))?)?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut saved = Vec::new();
    if active.is_some() {
        for name in std::iter::once(file).chain(sidecars.iter().map(String::as_str)) {
            let backup = backups.join(format!("{name}.bak"));
            if backup.is_file() {
                saved.push((name.to_owned(), store_blob(&store, &read(&backup)?)?));
            }
        }
    }
    Ok(SwapPoint {
        active,
        sidecars: files,
        backups: saved,
    })
}

pub(super) fn recover_swap_point(
    cooked: &Path,
    backups: &Path,
    point: &SwapPoint,
) -> Result<(), String> {
    let store = root(cooked)?;
    for (name, id) in &point.sidecars {
        replace(&cooked.join(name), &load_blob(&store, id)?)?;
    }
    for (name, id) in &point.backups {
        replace(
            &backups.join(format!("{name}.bak")),
            &load_blob(&store, id)?,
        )?;
    }
    Ok(())
}

pub(super) fn record_swap(
    cooked: &Path,
    live: &Path,
    before: &[u8],
    label: &str,
    recipe: Option<Recipe>,
    swap: SwapTransition,
) -> Result<(), String> {
    let after = read(live)?;
    commit(
        cooked,
        live,
        before,
        &after,
        label,
        recipe,
        Some(swap),
        false,
        false,
    )
}

fn entries(store: &Path) -> Result<Vec<Entry>, String> {
    let mut files = match fs::read_dir(store.join("events")) {
        Ok(files) => files
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    files.sort_unstable_by_key(|file| std::cmp::Reverse(file.file_name()));
    let mut cleared = std::collections::HashSet::new();
    let mut entries = Vec::new();
    for file in files
        .into_iter()
        .filter(|file| file.path().extension().is_some_and(|ext| ext == "json"))
    {
        let entry: Entry =
            serde_json::from_slice(&read(&file.path())?).map_err(|e| e.to_string())?;
        let key = entry.file.to_ascii_lowercase();
        if entry.cleared {
            cleared.insert(key);
        } else if !cleared.contains(&key) {
            entries.push(entry);
        }
    }
    Ok(entries)
}

pub(super) fn current_recipe(cooked: &Path, live: &Path) -> Result<Option<Recipe>, String> {
    let Some(file) = location(cooked, live) else {
        return Ok(None);
    };
    let entry = entries(&root(cooked)?)?
        .into_iter()
        .find(|entry| entry.file.eq_ignore_ascii_case(&file));
    match entry {
        Some(entry) if installed_as(&root(cooked)?, cooked, &file, &entry.after)? => Ok(entry.recipe),
        _ => Ok(None),
    }
}

/// The package as it was before Hebnix first changed it in this build: the oldest recorded
/// change's input. None when Hebnix has no record of changing it.
pub(super) fn original_bytes(cooked: &Path, live: &Path) -> Result<Option<Vec<u8>>, String> {
    let Some(file) = location(cooked, live) else {
        return Ok(None);
    };
    let store = root(cooked)?;
    // rows are newest first and stop at the last restore to the original
    let first = entries(&store)?
        .into_iter()
        .filter(|entry| entry.file.eq_ignore_ascii_case(&file))
        .last();
    match first {
        Some(entry) => load_blob(&store, &entry.before).map(Some),
        None => Ok(None),
    }
}

/// The game files (lowercase, relative to the cooked folder) the history has changes for in
/// this build. Read once, it spares a history scan per file when most have none.
pub(super) fn changed_files(cooked: &Path) -> Result<std::collections::HashSet<String>, String> {
    let store = root(cooked)?;
    Ok(entries(&store)?.into_iter().map(|entry| entry.file.to_ascii_lowercase()).collect())
}

pub(super) fn recipe_input(cooked: &Path, recipe: &Recipe) -> Result<Vec<u8>, String> {
    load_blob(&root(cooked)?, &recipe.baseline)
}

pub(super) fn render_recipe(cooked: &Path, recipe: &Recipe) -> Result<Vec<u8>, String> {
    let store = root(cooked)?;
    fs::create_dir_all(&store).map_err(|e| e.to_string())?;
    let stage = store.join(format!("recipe-{}.upk.bak", rand::random::<u64>()));
    let result = (|| {
        let input = blob_path(&store, &recipe.baseline)?;
        let bytes = load_blob(&store, &recipe.baseline)?;
        if let Some(alignment) = recipe
            .alignment
            .filter(|value| *value != wheel_alignment::Settings::default())
        {
            wheel_alignment::build(&input, &stage, alignment)?;
        } else {
            replace(&stage, &bytes)?;
        }
        if recipe.donor.is_empty() {
            return Err("Missing UPK asset identity".into());
        }
        if recipe.paint != painted_swap::SwapPaint::Default {
            if recipe.owned_paint {
                painted_swap::bake_owned(&stage, &recipe.donor, recipe.paint)?;
            } else {
                painted_swap::bake(&stage, &recipe.donor, recipe.paint)?;
            }
        }
        read(&stage)
    })();
    let _ = fs::remove_file(stage);
    result
}

/// The packages Hebnix has recorded writing to `file`, in any build's history.
pub(super) fn written_packages(backups: &Path, file: &str) -> Result<Vec<PathBuf>, String> {
    let builds = match fs::read_dir(backups.join(DIR)) {
        Ok(builds) => builds,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut written = Vec::new();
    for build in builds.flatten() {
        let store = build.path();
        for entry in entries(&store)? {
            if entry.file.eq_ignore_ascii_case(file) {
                written.push(blob_path(&store, &entry.after)?);
            }
        }
    }
    Ok(written)
}

/// Install a staged payload and keep both sides of the change.
pub(super) fn install(
    cooked: &Path,
    live: &Path,
    after: &[u8],
    label: &str,
    recipe: Option<Recipe>,
) -> Result<(), String> {
    check_live_package(cooked, live)?;
    let before = read(live)?;
    commit(
        cooked, live, &before, after, label, recipe, None, true, false,
    )
}

pub(super) fn install_copy(
    cooked: &Path,
    source: &Path,
    live: &Path,
    label: &str,
) -> Result<(), String> {
    install(cooked, live, &read(source)?, label, None)
}

/// Record operations which already have their own transaction and verification.
pub(super) fn record(
    cooked: &Path,
    live: &Path,
    before: &[u8],
    label: &str,
    recipe: Option<Recipe>,
) -> Result<(), String> {
    let after = read(live)?;
    commit(
        cooked, live, before, &after, label, recipe, None, false, false,
    )
}

pub(super) fn install_linked(
    cooked: &Path,
    live: &Path,
    after: &[u8],
    label: &str,
) -> Result<(), String> {
    check_live_package(cooked, live)?;
    let before = read(live)?;
    commit(cooked, live, &before, after, label, None, None, true, true)
}

pub(super) fn record_linked(
    cooked: &Path,
    live: &Path,
    before: &[u8],
    label: &str,
) -> Result<(), String> {
    let after = read(live)?;
    commit(cooked, live, before, &after, label, None, None, false, true)
}

/// Commit a feature's staged package against the exact input it edited.
pub(super) fn install_linked_from(
    cooked: &Path,
    live: &Path,
    before: &[u8],
    after: &[u8],
    label: &str,
) -> Result<(), String> {
    commit(cooked, live, before, after, label, None, None, true, true)
}

fn commit(
    cooked: &Path,
    live: &Path,
    before: &[u8],
    after: &[u8],
    label: &str,
    recipe: Option<Recipe>,
    swap: Option<SwapTransition>,
    install: bool,
    linked: bool,
) -> Result<(), String> {
    let _guard = INSTALL.lock().map_err(|e| e.to_string())?;
    commit_locked(
        cooked, live, before, after, label, recipe, swap, install, linked,
    )
}

fn commit_locked(
    cooked: &Path,
    live: &Path,
    before: &[u8],
    after: &[u8],
    label: &str,
    recipe: Option<Recipe>,
    swap: Option<SwapTransition>,
    install: bool,
    linked: bool,
) -> Result<(), String> {
    if read(live)? != if install { before } else { after } {
        return Err("The package changed while preparing the restore point".into());
    }
    if before == after && swap.is_none() {
        return Ok(());
    }
    let Some(file) = location(cooked, live) else {
        return if install {
            replace(live, after)
        } else {
            Ok(())
        };
    };
    let backups = cooked.join("Backups");
    if !backups.join("hebnix-install-build.sha256").exists()
        && (!backups.exists()
            || fs::read_dir(&backups)
                .map_err(|error| error.to_string())?
                .all(|entry| entry.is_ok_and(|entry| entry.file_name() == DIR)))
    {
        backup_guard::check_install(cooked, &backups)?;
    }
    let store = root(cooked)?;
    let rows = entries(&store)?;
    let history: Vec<_> = rows
        .iter()
        .filter(|row| row.file.eq_ignore_ascii_case(&file))
        .collect();
    let before_id = store_blob(&store, before)?;
    let after_id = store_blob(&store, after)?;
    let cleared = restored_original(cooked, &history, &after_id, swap.as_ref());
    let entry = Entry {
        file,
        label: label.into(),
        before: before_id,
        after: after_id,
        recipe,
        swap,
        linked,
        unix_seconds: time::OffsetDateTime::now_utc().unix_timestamp(),
        cleared,
    };
    let dir = store.join("events");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let now = time::OffsetDateTime::now_utc().unix_timestamp_nanos();
    let event = dir.join(format!("{now:020}-{}.json", rand::random::<u64>()));
    replace(
        &event,
        &serde_json::to_vec(&entry).map_err(|e| e.to_string())?,
    )?;
    if install {
        if let Err(error) = replace(live, after) {
            let _ = fs::remove_file(event);
            return Err(error);
        }
    }
    Ok(())
}

// Rows are newest first. A swap can still be active when the main UPK is
// byte-identical to its baseline, so also check its state and attachments.
fn restored_original(
    cooked: &Path,
    history: &[&Entry],
    after: &str,
    swap: Option<&SwapTransition>,
) -> bool {
    let Some(first) = history.last() else {
        return false;
    };
    if first.before != after {
        return false;
    }
    let transitions = swap
        .into_iter()
        .chain(history.iter().filter_map(|row| row.swap.as_ref()));
    if transitions
        .clone()
        .next()
        .is_some_and(|swap| swap.after.active.is_some())
    {
        return false;
    }
    let mut original = HashMap::new();
    for (index, swap) in history
        .iter()
        .rev()
        .filter_map(|row| row.swap.as_ref())
        .chain(swap)
        .enumerate()
    {
        if index == 0 && swap.before.active.is_some() {
            return false;
        }
        for (name, digest) in &swap.before.sidecars {
            original.entry(name).or_insert(digest);
        }
    }
    original.into_iter().all(|(name, digest)| {
        valid_sidecar(name) && root(cooked).is_ok_and(|store| read(&cooked.join(name)).is_ok_and(|bytes| holds(&store, digest, &bytes)))
    })
}

impl Entry {
    fn active_swap(&self) -> Option<&super::swapper::ActiveSwap> {
        self.swap.as_ref()?.after.active.as_ref()
    }

    fn related_swap(&self) -> Option<&super::swapper::ActiveSwap> {
        let swap = self.swap.as_ref()?;
        swap.after.active.as_ref().or(swap.before.active.as_ref())
    }

    fn item_file(&self) -> &str {
        self.recipe
            .as_ref()
            .map(|recipe| recipe.donor.as_str())
            .filter(|file| !file.is_empty())
            .or_else(|| self.related_swap().map(|swap| swap.source_upk.as_str()))
            .unwrap_or(&self.file)
    }

    fn removed_swap(&self) -> bool {
        self.active_swap().is_none()
            && self
                .related_swap()
                .is_some_and(|swap| !swap.source_upk.eq_ignore_ascii_case(&swap.target_upk))
    }
}

#[derive(Clone, Copy)]
struct HistoryPoint<'a> {
    index: usize,
    entry: &'a Entry,
    current: &'a Entry,
    original: &'a Entry,
    has_linked: bool,
    swap: Option<&'a super::swapper::ActiveSwap>,
}

impl HistoryPoint<'_> {
    fn latest(self) -> bool {
        std::ptr::eq(self.entry, self.current)
    }

    fn priority(self) -> u8 {
        match (self.latest(), self.entry.removed_swap(), self.swap) {
            (true, false, Some(swap))
                if !swap.source_upk.eq_ignore_ascii_case(&swap.target_upk) =>
            {
                3
            }
            (true, false, _) => 2,
            (true, true, _) => 1,
            _ => 0,
        }
    }
}

fn rank_display_entry(entry: &Entry) -> bool {
    entry.linked && matches!(entry.label.as_str(), "Rank display" | "Restore Rank display")
}

fn group_entries(rows: &[Entry]) -> Vec<(&str, Vec<HistoryPoint<'_>>)> {
    let mut current = HashMap::new();
    let mut active_swaps = HashMap::new();
    let mut originals = HashMap::new();
    let mut linked = std::collections::HashSet::new();
    let mut groups = Vec::<(&str, Vec<HistoryPoint<'_>>)>::new();
    let mut group_indexes = HashMap::new();
    // Walk oldest first to associate recipe-only edits with their last swap state.
    let swaps: Vec<_> = rows
        .iter()
        .rev()
        .map(|entry| {
            let file = entry.file.to_ascii_lowercase();
            originals.entry(file.clone()).or_insert(entry);
            if entry.linked {
                linked.insert(file.clone());
            }
            if let Some(swap) = &entry.swap {
                active_swaps.insert(file.clone(), swap.after.active.as_ref());
            }
            active_swaps.get(&file).copied().flatten()
        })
        .collect();
    for (index, (entry, swap)) in rows.iter().zip(swaps.into_iter().rev()).enumerate() {
        let current = *current
            .entry(entry.file.to_ascii_lowercase())
            .or_insert(entry);
        // Keep legacy rank checkpoints in the chain for restore safety.
        if rank_display_entry(entry) {
            continue;
        }
        let item = if entry.linked {
            entry.label.strip_prefix("Restore ").unwrap_or(&entry.label)
        } else {
            swap.map_or_else(|| entry.item_file(), |swap| swap.source_upk.as_str())
        };
        let group_index = *group_indexes
            .entry((entry.linked, item.to_ascii_lowercase()))
            .or_insert_with(|| {
                groups.push((item, Vec::new()));
                groups.len() - 1
            });
        groups[group_index].1.push(HistoryPoint {
            index,
            entry,
            current,
            original: originals[&entry.file.to_ascii_lowercase()],
            has_linked: linked.contains(&entry.file.to_ascii_lowercase()),
            swap,
        });
    }
    groups
}

enum Action {
    Original,
    Before,
    After,
    Edit(Recipe),
}

#[derive(Default)]
pub struct History {
    cooked: PathBuf,
    entries: Vec<Entry>,
    filter: String,
    status: String,
    editors: std::collections::HashMap<usize, Recipe>,
    job: Option<mpsc::Receiver<Result<(), String>>>,
}

impl History {
    pub fn enter(&mut self) {
        self.cooked.clear();
    }

    fn refresh(&mut self, cooked: &Path) {
        self.status.clear();
        match root(cooked).and_then(|store| entries(&store)) {
            Ok(entries) => {
                let mut by_file = HashMap::<_, Vec<_>>::new();
                for row in &entries {
                    by_file
                        .entry(row.file.to_ascii_lowercase())
                        .or_default()
                        .push(row);
                }
                let restored: std::collections::HashSet<_> = by_file
                    .into_iter()
                    .filter_map(|(file, rows)| {
                        let latest = rows[0];
                        (latest.after == rows.last()?.before
                            && read(&cooked.join(&latest.file))
                                .is_ok_and(|bytes| root(cooked).is_ok_and(|store| holds(&store, &latest.after, &bytes)))
                            && restored_original(cooked, &rows, &latest.after, None))
                        .then_some(file)
                    })
                    .collect();
                self.entries = entries
                    .into_iter()
                    .filter(|row| !restored.contains(&row.file.to_ascii_lowercase()))
                    .collect();
            }
            Err(error) => {
                self.entries.clear();
                if cooked.is_dir() {
                    self.status = error;
                }
            }
        }
        self.editors.clear();
    }

    fn update(&mut self, cooked: &Path) {
        if self.cooked != cooked {
            self.cooked = cooked.to_owned();
            self.refresh(cooked);
        }
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok(result) => {
                    self.job = None;
                    self.refresh(cooked);
                    self.status = result
                        .err()
                        .unwrap_or_else(|| t("upk-history-saved").into());
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.status = t("upk-history-stopped").into();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    pub fn web_snapshot(&mut self, cooked: &Path, swapper: &super::swapper::SwapperState) -> serde_json::Value {
        use serde_json::json;
        self.update(cooked);
        let running = hebnix_sdk::process::is_rocket_league_running();
        let groups = group_entries(&self.entries).into_iter().filter_map(|(item, points)| {
            let primary = points.iter().copied().max_by_key(|point| (point.priority(), std::cmp::Reverse(point.index)))?;
            let name = points.iter().find_map(|point| point.entry.related_swap().map(|swap| swap.source_name.as_str()))
                .or_else(|| swapper.history_item_name(item)).unwrap_or(&primary.entry.label).replace('→', "-");
            let rows = std::iter::once(primary).chain(points.iter().copied().filter(|point| point.index != primary.index))
                .map(|point| {
                    let entry = point.entry;
                    let first = point.index == primary.index;
                    let date = time::OffsetDateTime::from_unix_timestamp(entry.unix_seconds).ok().map(|utc| {
                        let local = time::UtcOffset::local_offset_at(utc).map_or(utc, |offset| utc.to_offset(offset));
                        format!("{} {:02}:{:02}", local.date(), local.hour(), local.minute())
                    });
                    let label = if entry.linked { t("upk-history-linked").to_string() }
                        else if let Some(swap) = point.swap.filter(|swap| !swap.source_upk.eq_ignore_ascii_case(&swap.target_upk)) {
                            t_args("upk-history-swapped-with", &[("item", swap.target_name.as_str().into())]).to_string()
                        } else { entry.label.replace('→', "-") };
                    let (restore, command) = if first && point.latest() && !point.has_linked {
                        ("upk-history-restore-original", "original")
                    } else if first && point.latest() { ("upk-history-revert", "before") }
                    else { ("upk-history-before", "before") };
                    let recipe = entry.recipe.as_ref();
                    json!({
                        "index": point.index, "file": entry.file, "date": date, "label": label,
                        "disabled": entry.linked || point.current.linked, "linked": entry.linked,
                        "restore": t(restore), "command": command, "after": !point.latest(),
                        "colour": recipe.filter(|r| r.paint != painted_swap::SwapPaint::Default).map(|r| r.paint.description()),
                        "alignment": recipe.and_then(|r| r.alignment).filter(|a| *a != wheel_alignment::Settings::default()).map(|a| a.description()),
                        "edit": recipe.filter(|_| point.latest()).map(|r| json!({"paint": r.paint, "alignment": r.alignment})),
                    })
                }).collect::<Vec<_>>();
            Some(json!({"name": name, "rows": rows}))
        }).collect::<Vec<_>>();
        let paints = painted_swap::SwapPaint::ALL.iter().map(|paint| (paint.label(), paint)).collect::<Vec<_>>();
        json!({
            "page": "upk-history", "groups": groups, "paints": paints, "busy": self.job.is_some(), "running": running,
            "status": self.status, "labels": {
                "refresh": t("upk-history-refresh"), "search": t("upk-history-search"), "empty": t("upk-history-empty"),
                "close": t("upk-history-close-game"), "checkpoints": t("upk-history-checkpoints"),
                "after": t("upk-history-after"), "edit": t("upk-history-edit"), "editColour": t("upk-history-edit-colour"),
                "apply": t("upk-history-apply"), "reset": t("upk-history-reset-alignment"),
            }
        })
    }

    pub fn web_action(&mut self, cooked: &Path, key: &str, index: Option<usize>, value: serde_json::Value, ctx: &egui::Context) {
        if self.job.is_some() {
            return;
        }
        if key == "refresh" {
            self.refresh(cooked);
            return;
        }
        if hebnix_sdk::process::is_rocket_league_running() || self.cooked != cooked {
            return;
        }
        let Some((point, primary)) = group_entries(&self.entries).into_iter().find_map(|(_, points)| {
            let point = points.iter().copied().find(|point| Some(point.index) == index)?;
            let primary = points.iter().max_by_key(|row| (row.priority(), std::cmp::Reverse(row.index)))?;
            Some((point, primary.index == point.index))
        }) else { return };
        if point.current.linked || point.entry.linked {
            return;
        }
        let action = match key {
            "original" if primary && point.latest() && !point.has_linked => Action::Original,
            "before" => Action::Before,
            "after" if !point.latest() => Action::After,
            "edit" if point.latest() => {
                let Some(mut recipe) = point.entry.recipe.clone() else { return };
                let Ok(paint) = serde_json::from_value::<painted_swap::SwapPaint>(value["paint"].clone()) else { return };
                if !matches!(paint, painted_swap::SwapPaint::Custom(_)) && !painted_swap::SwapPaint::ALL.contains(&paint) && paint != painted_swap::SwapPaint::Red {
                    return;
                }
                recipe.paint = paint;
                if recipe.alignment.is_some() {
                    let Ok(alignment) = serde_json::from_value::<wheel_alignment::Settings>(value["alignment"].clone()) else { return };
                    if alignment.validate().is_err() { return; }
                    recipe.alignment = Some(alignment);
                }
                Action::Edit(recipe)
            }
            _ => return,
        };
        let entry = if matches!(action, Action::Original) { point.original } else { point.entry }.clone();
        let current = point.current.after.clone();
        let cooked = cooked.to_owned();
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(restore(&cooked, &entry, &current, action));
            ctx.request_repaint();
        });
    }

    pub fn render(
        &mut self,
        ui: &mut egui::Ui,
        cooked: &Path,
        swapper: &super::swapper::SwapperState,
    ) {
        self.update(cooked);
        let running = hebnix_sdk::process::is_rocket_league_running();
        let enabled = !running && self.job.is_none();
        egui::ScrollArea::vertical()
            .id_salt("upk_history")
            .show(ui, |ui| {
                crate::i18n::layout::bordered_panel(ui, |ui| {
                    ui.heading(t("upk-history"));
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.filter)
                                .hint_text(t("upk-history-search")),
                        );
                        if ui.button(t("upk-history-refresh")).clicked() {
                            self.refresh(cooked);
                        }
                        if self.job.is_some() {
                            ui.spinner();
                        }
                    });
                    if running {
                        ui.weak(t("upk-history-close-game"));
                    }
                    if !self.status.is_empty() {
                        ui.label(&self.status);
                    }
                    if self.entries.iter().all(rank_display_entry) {
                        ui.weak(t("upk-history-empty"));
                    }
                });
                let filter = self.filter.trim().to_lowercase();
                let mut action = None;
                for (item, points) in group_entries(&self.entries) {
                    let primary = points
                        .iter()
                        .copied()
                        .max_by_key(|point| (point.priority(), std::cmp::Reverse(point.index)))
                        .expect("each history group has at least one point");
                    let name = if primary.entry.linked {
                        item
                    } else {
                        points
                            .iter()
                            .find_map(|point| {
                                point
                                    .entry
                                    .related_swap()
                                    .map(|swap| swap.source_name.as_str())
                            })
                            .or_else(|| swapper.history_item_name(item))
                            .unwrap_or(&primary.entry.label)
                    };
                    if !name.to_lowercase().contains(&filter)
                        && !points.iter().any(|point| {
                            point.entry.file.to_lowercase().contains(&filter)
                                || point.entry.label.to_lowercase().contains(&filter)
                        })
                    {
                        continue;
                    }
                    ui.push_id((primary.entry.linked, item.to_ascii_lowercase()), |ui| {
                        crate::i18n::layout::bordered_panel(ui, |ui| {
                            ui.label(egui::RichText::new(name.replace('\u{2192}', "-")).strong());
                            action = render_point(ui, primary, &mut self.editors, enabled, true)
                                .or(action.take());
                            if points.len() > 1 {
                                egui::CollapsingHeader::new(t("upk-history-checkpoints")).show(
                                    ui,
                                    |ui| {
                                        for point in points
                                            .iter()
                                            .copied()
                                            .filter(|point| point.index != primary.index)
                                        {
                                            ui.separator();
                                            action = render_point(
                                                ui,
                                                point,
                                                &mut self.editors,
                                                enabled,
                                                false,
                                            )
                                            .or(action.take());
                                        }
                                    },
                                );
                            }
                        });
                    });
                }
                if let Some((entry, current, action)) = action {
                    let cooked = cooked.to_owned();
                    let (tx, rx) = mpsc::channel();
                    self.job = Some(rx);
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(restore(&cooked, &entry, &current, action));
                        ctx.request_repaint();
                    });
                }
            });
    }
}

fn render_point(
    ui: &mut egui::Ui,
    point: HistoryPoint<'_>,
    editors: &mut HashMap<usize, Recipe>,
    enabled: bool,
    primary: bool,
) -> Option<(Entry, String, Action)> {
    let entry = point.entry;
    let latest = point.latest();
    let enabled = enabled && !point.current.linked;
    ui.push_id(point.index, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.weak(&entry.file);
            if let Ok(utc) = time::OffsetDateTime::from_unix_timestamp(entry.unix_seconds) {
                let date = time::UtcOffset::local_offset_at(utc)
                    .map_or(utc, |offset| utc.to_offset(offset));
                ui.weak(format!(
                    "{} {:02}:{:02}",
                    date.date(),
                    date.hour(),
                    date.minute()
                ));
            }
        });
        if entry.linked {
            ui.weak(t("upk-history-linked"));
            return None;
        }
        if let Some(swap) = point
            .swap
            .filter(|swap| !swap.source_upk.eq_ignore_ascii_case(&swap.target_upk))
        {
            ui.label(t_args(
                "upk-history-swapped-with",
                &[("item", swap.target_name.as_str().into())],
            ));
        } else if !primary || entry.recipe.is_none() && entry.swap.is_some() {
            ui.label(entry.label.replace('\u{2192}', "-"));
        }
        if let Some(recipe) = &entry.recipe {
            if recipe.paint != painted_swap::SwapPaint::Default {
                ui.label(t_args(
                    "upk-history-colour",
                    &[("value", recipe.paint.description().into())],
                ));
            }
            if let Some(alignment) = recipe
                .alignment
                .filter(|value| *value != wheel_alignment::Settings::default())
            {
                ui.label(t_args(
                    "upk-history-alignment",
                    &[("value", alignment.description().into())],
                ));
            }
        }
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            let restore_original = primary && latest && !point.has_linked;
            let revert = if restore_original {
                "upk-history-restore-original"
            } else if primary && latest {
                "upk-history-revert"
            } else {
                "upk-history-before"
            };
            if ui
                .add_enabled(enabled, egui::Button::new(t(revert)))
                .clicked()
            {
                action = Some(if restore_original {
                    Action::Original
                } else {
                    Action::Before
                });
            }
            if !latest
                && ui
                    .add_enabled(enabled, egui::Button::new(t("upk-history-after")))
                    .clicked()
            {
                action = Some(Action::After);
            }
        });
        if latest && let Some(recipe) = &entry.recipe {
            let edit_label = if recipe.alignment.is_some() {
                "upk-history-edit"
            } else {
                "upk-history-edit-colour"
            };
            egui::CollapsingHeader::new(t(edit_label)).show(ui, |ui| {
                let edit = editors.entry(point.index).or_insert_with(|| recipe.clone());
                painted_swap::controls(ui, &mut edit.paint);
                if let Some(alignment) = &mut edit.alignment {
                    alignment.history_controls(ui);
                    if ui.button(t("upk-history-reset-alignment")).clicked() {
                        *alignment = wheel_alignment::Settings::default();
                    }
                }
                if ui
                    .add_enabled(enabled, egui::Button::new(t("upk-history-apply")))
                    .clicked()
                {
                    action = Some(Action::Edit(edit.clone()));
                }
            });
        }
        action.map(|action| {
            let checkpoint = if matches!(action, Action::Original) {
                point.original
            } else {
                entry
            };
            (checkpoint.clone(), point.current.after.clone(), action)
        })
    })
    .inner
}

pub(super) fn edit_current(cooked: &Path, file: &str, recipe: Recipe) -> Result<(), String> {
    let row = entries(&root(cooked)?)?
        .into_iter()
        .find(|row| row.file.eq_ignore_ascii_case(file))
        .ok_or("No history for this package")?;
    restore(cooked, &row, &row.after, Action::Edit(recipe))
}

fn restore(cooked: &Path, entry: &Entry, expected: &str, action: Action) -> Result<(), String> {
    backup_guard::check_install(cooked, &cooked.join("Backups"))?;
    let _guard = INSTALL.lock().map_err(|e| e.to_string())?;
    let live = cooked.join(&entry.file);
    if location(cooked, &live).as_deref() != Some(entry.file.as_str())
        || Path::new(&entry.file)
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Err("Invalid history package path".into());
    }
    let store = root(cooked)?;
    let before = read(&live)?;
    if !holds(&store, expected, &before) {
        return Err(t("upk-history-conflict").into());
    }
    let rows = entries(&store)?;
    let current_row = rows
        .iter()
        .find(|row| row.file.eq_ignore_ascii_case(&entry.file));
    if entry.linked || current_row.is_none_or(|row| row.linked || row.after != expected) {
        return Err(t("upk-history-conflict"));
    }
    if matches!(action, Action::Original)
        && rows
            .iter()
            .any(|row| row.file.eq_ignore_ascii_case(&entry.file) && row.linked)
    {
        return Err(t("upk-history-linked"));
    }
    let prior = rows
        .iter()
        .find(|row| row.file.eq_ignore_ascii_case(&entry.file) && row.after == entry.before);
    let last_swap = rows
        .iter()
        .filter(|row| row.file.eq_ignore_ascii_case(&entry.file))
        .find_map(|row| row.swap.as_ref());
    let current = last_swap.map(|swap| &swap.after);
    let (after, label, recipe, destination) = match action {
        Action::Edit(recipe) => (
            render_recipe(cooked, &recipe)?,
            t("upk-history-edited"),
            Some(recipe),
            current,
        ),
        Action::Original => (
            load_blob(&store, &entry.before)?,
            t("upk-history-restored"),
            None,
            rows.iter()
                .rev()
                .filter(|row| row.file.eq_ignore_ascii_case(&entry.file))
                .find_map(|row| row.swap.as_ref().map(|swap| &swap.before)),
        ),
        Action::Before => (
            load_blob(&store, &entry.before)?,
            t("upk-history-restored"),
            prior.and_then(|row| row.recipe.clone()),
            entry
                .swap
                .as_ref()
                .map(|swap| &swap.before)
                .or_else(|| {
                    prior
                        .and_then(|row| row.swap.as_ref())
                        .map(|swap| &swap.after)
                })
                .or_else(|| last_swap.map(|swap| &swap.before)),
        ),
        Action::After => (
            load_blob(&store, &entry.after)?,
            t("upk-history-restored"),
            entry.recipe.clone(),
            entry
                .swap
                .as_ref()
                .map(|swap| &swap.after)
                .or_else(|| last_swap.map(|swap| &swap.before)),
        ),
    };
    if hebnix_sdk::process::is_rocket_league_running() {
        return Err(t("upk-history-close-game"));
    }
    let caption = recipe
        .as_ref()
        .or(entry.recipe.as_ref())
        .map(|recipe| recipe.caption.as_str())
        .unwrap_or_default();
    let label = if caption.is_empty() {
        label
    } else {
        format!("{caption} · {label}")
    };
    let mut transition = None;
    if let (Some(current), Some(destination)) = (current, destination) {
        let mut destination = destination.clone();
        if let (Some(active), Some(recipe)) = (&mut destination.active, &recipe) {
            active.paint = recipe.paint;
        }
        let backups = cooked.join("Backups");
        let mut replacements = Vec::new();
        for (name, id) in &destination.sidecars {
            if !valid_sidecar(name) {
                return Err("Invalid swap attachment".into());
            }
            let path = cooked.join(name);
            let original = read(&path)?;
            let expected = current
                .sidecars
                .iter()
                .find(|(file, _)| file == name)
                .map(|(_, id)| id.as_str())
                .unwrap_or(id);
            if !holds(&store, expected, &original) {
                return Err(t("upk-history-conflict"));
            }
            let desired = load_blob(&store, id)?;
            if desired != original {
                replacements.push((path, Some(original), Some(desired)));
            }
        }
        for (name, id) in &destination.backups {
            if !valid_sidecar(name) {
                return Err("Invalid swap backup".into());
            }
            let path = backups.join(format!("{name}.bak"));
            let original = match fs::read(&path) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.to_string()),
            };
            let desired = load_blob(&store, id)?;
            if original.as_deref() != Some(&desired) {
                replacements.push((path, original, Some(desired)));
            }
        }
        for (name, id) in &current.backups {
            if !valid_sidecar(name) {
                return Err("Invalid swap backup".into());
            }
            if destination.backups.iter().any(|(file, _)| file == name) {
                continue;
            }
            let path = backups.join(format!("{name}.bak"));
            if path.is_file() {
                let original = read(&path)?;
                if !holds(&store, id, &original) {
                    return Err(t("upk-history-conflict"));
                }
                replacements.push((path, Some(original), None));
            }
        }
        let (path, old, new) =
            super::swapper::history_manifest(&backups, &entry.file, destination.active.clone())?;
        replacements.push((path, old, Some(new)));
        transition = Some(SwapTransition {
            before: current.clone(),
            after: destination,
        });
        for (index, (path, _, bytes)) in replacements.iter().enumerate() {
            if let Err(error) = replace_optional(path, bytes.as_deref()) {
                rollback(&replacements[..index]);
                return Err(error);
            }
        }
        let result = commit_locked(
            cooked, &live, &before, &after, &label, recipe, transition, true, false,
        );
        if result.is_err() {
            rollback(&replacements);
        }
        return result;
    }
    commit_locked(
        cooked, &live, &before, &after, &label, recipe, transition, true, false,
    )
}

fn valid_sidecar(name: &str) -> bool {
    valid_file(name)
        || (!name.contains(['/', '\\', ':']) && name.to_ascii_lowercase().ends_with(".bnk"))
}

type Replacement = (PathBuf, Option<Vec<u8>>, Option<Vec<u8>>);

fn replace_optional(path: &Path, bytes: Option<&[u8]>) -> Result<(), String> {
    match bytes {
        Some(bytes) => replace(path, bytes),
        None => fs::remove_file(path).map_err(|error| error.to_string()),
    }
}

fn rollback(replacements: &[Replacement]) {
    for (path, old, _) in replacements.iter().rev() {
        if let Err(error) = replace_optional(path, old.as_deref()) {
            tracing::error!("Could not roll back {}: {error}", path.display());
        }
    }
}

/// Ready a package for patching or restoring. A file the game replaced is a fine
/// input: its old backup is set aside, so nothing old can be written over it.
pub(super) fn check_live_package(cooked: &Path, _live: &Path) -> Result<(), String> {
    backup_guard::check_install(cooked, &cooked.join("Backups"))
}

fn package_expectations(store: &Path) -> Result<Vec<(String, String, bool)>, String> {
    let mut seen = std::collections::HashSet::new();
    let mut expected = Vec::new();
    for row in entries(store)? {
        if seen.insert(row.file.to_ascii_lowercase()) {
            let patched = row.before != row.after;
            expected.push((row.file, row.after, patched));
        }
        if let Some(swap) = row.swap {
            for (name, hash) in swap.after.sidecars {
                if valid_sidecar(&name) && seen.insert(name.to_ascii_lowercase()) {
                    let patched = swap.before.sidecars.iter().any(|(file, before)| file == &name && before != &hash);
                    expected.push((name, hash, patched));
                }
            }
        }
    }
    Ok(expected)
}

pub(super) fn tracked_items(cooked: &Path) -> Result<std::collections::HashSet<String>, String> {
    Ok(entries(&root(cooked)?)?.into_iter()
        .filter(|row| row.swap.is_some() || matches!(row.label.as_str(),
            "Ball textures" | "Custom decal" | "Decal variant"))
        .map(|row| row.file.to_ascii_lowercase())
        .collect())
}

/// Compare against the last bytes Hebnix wrote, since a vanilla backup
/// alone cannot distinguish a normal patch from a launcher replacement.
pub(super) fn replaced_packages(
    cooked: &Path,
    backups: &Path,
    build: &str,
) -> Result<(std::collections::HashSet<String>, usize), String> {
    let mut tracked = std::collections::HashSet::new();
    let mut changed = 0;
    let store = backups.join(DIR).join(build);
    for (file, expected, _) in package_expectations(&store)? {
        tracked.insert(file.to_ascii_lowercase());
        if !installed_as(&store, cooked, &file, &expected)? {
            changed += 1;
        }
    }
    Ok((tracked, changed))
}

/// Packages from the active item history that still contain our bytes but
/// could not be reset to a verified input. Never promote these to new stock.
pub(super) fn remaining_repatch_item(
    cooked: &Path,
    backups: &Path,
    build: &str,
) -> Result<Option<String>, String> {
    let store = backups.join(DIR).join(build);
    let rows = entries(&store)?;
    let mut skipped = std::collections::HashSet::new();
    for row in &rows {
        let direct_item = matches!(row.label.as_str(), "Ball textures" | "Custom decal" | "Decal variant");
        if direct_item && row.before != row.after && installed_as(&store, cooked, &row.file, &row.after)? {
            // A decal skin is a copy Hebnix made, not a game file. When its clean copy cannot be
            // proven, leave it and carry on: the decal is rebuilt from the game files afterwards.
            if row.file.to_ascii_lowercase().starts_with("hebnix_skin_") {
                if skipped.insert(row.file.to_ascii_lowercase()) {
                    tracing::warn!("Repatch left {} as it is: no clean copy to restore", row.file);
                    crate::toast::console(format!("[Recovery] Skipped {}: no verified clean copy. It is rebuilt when its decal is applied again.", row.file));
                }
                continue;
            }
            return Ok(Some(row.file.clone()));
        }
        if let Some(swap) = &row.swap {
            if row.before != row.after && installed_as(&store, cooked, &row.file, &row.after)? {
                return Ok(Some(row.file.clone()));
            }
            for (name, expected) in &swap.after.sidecars {
                if valid_sidecar(name)
                    && swap.before.sidecars.iter().any(|(file, before)| file == name && before != expected)
                    && installed_as(&store, cooked, name, expected)?
                {
                    return Ok(Some(name.clone()));
                }
            }
        }
    }
    Ok(None)
}

/// Whether `bytes` are exactly the kept copy `id`.
fn holds(store: &Path, id: &str, bytes: &[u8]) -> bool {
    blob_path(store, id).is_ok_and(|path| fs::read(path).is_ok_and(|saved| saved == bytes))
}

/// Whether the installed `file` is exactly the kept copy `id`, byte for byte.
fn installed_as(store: &Path, cooked: &Path, file: &str, id: &str) -> Result<bool, String> {
    let live = super::game_path::resolve(cooked, file);
    if Path::new(file).components().any(|part| !matches!(part, std::path::Component::Normal(_)))
        || (location(cooked, &live).is_none() && !valid_sidecar(file))
    {
        return Err("Invalid UPK history path".into());
    }
    let meta = match fs::metadata(&live) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("{}: {error}", live.display())),
    };
    let blob = blob_path(store, id)?;
    if !fs::metadata(&blob).is_ok_and(|saved| saved.len() == meta.len()) {
        return Ok(false);
    }
    // packages are large and this is asked often, so the answer is kept until the file changes
    type Key = (PathBuf, PathBuf, u64, std::time::SystemTime);
    static SEEN: std::sync::LazyLock<Mutex<HashMap<Key, bool>>> =
        std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
    let key = meta.modified().ok().map(|modified| (live.clone(), blob.clone(), meta.len(), modified));
    if let Some(key) = &key
        && let Ok(seen) = SEEN.lock()
        && let Some(same) = seen.get(key)
    {
        return Ok(*same);
    }
    let same = read(&live)? == read(&blob)?;
    if let Some(key) = key && let Ok(mut seen) = SEEN.lock() {
        seen.insert(key, same);
    }
    Ok(same)
}

pub(super) fn unchanged_ui_packages(
    cooked: &Path,
    backups: &Path,
    build: &str,
) -> Result<std::collections::HashSet<String>, String> {
    let store = backups.join(DIR).join(build);
    let rows = entries(&store)?;
    let mut retained = std::collections::HashSet::new();
    for (file, expected, _) in package_expectations(&store)? {
        let hud = file.eq_ignore_ascii_case(super::title_patcher::BOOST_HUD);
        let title = rows.iter().find(|row| row.file.eq_ignore_ascii_case(&file))
            .is_some_and(|row| row.linked && matches!(row.label.as_str(),
                "Title overrides" | "Restore Title overrides" | "Rank display" | "Restore Rank display"));
        let workshop = matches!(file.to_ascii_lowercase().as_str(),
            "gfx_workshopmenu_sf.upk" | "gfx_serverbrowsermenu_sf.upk" | "gfx_winnermenu_sf.upk");
        if (hud || title || workshop)
            && !rows.iter().any(|row| row.file.eq_ignore_ascii_case(&file) && row.swap.is_some())
            && installed_as(&store, cooked, &file, &expected)?
        {
            retained.insert(file.to_ascii_lowercase());
        }
    }
    Ok(retained)
}

/// Keep restore points for UI packages that item recovery will leave in place.
pub(super) fn carry_ui_history(
    source: &Path,
    destination: &Path,
    build: &str,
    retained: &std::collections::HashSet<String>,
) -> Result<(), String> {
    let source = source.join(DIR).join(build);
    let destination = destination.join(DIR).join(build);
    let events = match fs::read_dir(source.join("events")) {
        Ok(events) => events,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    for event in events {
        let path = event.map_err(|error| error.to_string())?.path();
        if !path.extension().is_some_and(|extension| extension == "json") {
            continue;
        }
        let bytes = read(&path)?;
        let entry: Entry = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        if !retained.contains(&entry.file.to_ascii_lowercase()) {
            continue;
        }
        for id in [&entry.before, &entry.after].into_iter()
            .chain(entry.recipe.iter().map(|recipe| &recipe.baseline))
        {
            if !id.is_empty() && !blob_path(&destination, id)?.is_file() {
                // the events name this copy, so it keeps its name
                fs::create_dir_all(destination.join("blobs")).map_err(|error| error.to_string())?;
                fs::copy(blob_path(&source, id)?, blob_path(&destination, id)?).map_err(|error| error.to_string())?;
            }
        }
        let events = destination.join("events");
        fs::create_dir_all(&events).map_err(|error| error.to_string())?;
        replace(&events.join(path.file_name().ok_or("Missing UI history filename")?), &bytes)?;
    }
    Ok(())
}

/// Roll back known item changes before archiving their restore points. The
/// package's bytes identify its history even after the executable changes.
/// A package replaced by Rocket League is already the new input.
pub(super) fn restore_repatch_baselines(
    cooked: &Path,
    backups: &Path,
    build: &str,
    retained: &std::collections::HashSet<String>,
) -> Result<(), String> {
    let _guard = INSTALL.lock().map_err(|error| error.to_string())?;
    let store = backups.join(DIR).join(build);
    let rows = entries(&store)?;
    let mut changes = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for latest in &rows {
        if !seen.insert(latest.file.to_ascii_lowercase())
            || retained.contains(&latest.file.to_ascii_lowercase())
            || !valid_file(&latest.file)
            || latest.file.contains(['/', '\\'])
        {
            continue;
        }
        let history: Vec<_> = rows.iter().filter(|row| row.file.eq_ignore_ascii_case(&latest.file)).collect();
        let first = history.last().unwrap();
        if history.windows(2).any(|pair| pair[0].before != pair[1].after)
            || history.iter().any(|row| row.linked && !matches!(
                row.label.as_str(), "Ball textures" | "Custom decal" | "Decal variant"
            ))
            || first.swap.as_ref().is_some_and(|swap| swap.before.active.is_some())
        {
            continue;
        }
        let installed = fs::read(super::game_path::resolve(cooked, &latest.file)).ok();
        let installed_patch = history.iter()
            .find(|row| installed.as_ref().is_some_and(|bytes| holds(&store, &row.after, bytes)))
            .map_or_else(|| latest.after.clone(), |row| row.after.clone());
        let mut files = HashMap::from([(latest.file.clone(), (first.before.clone(), installed_patch))]);
        for transition in history.iter().rev().filter_map(|row| row.swap.as_ref()) {
            for (name, before) in &transition.before.sidecars {
                if valid_sidecar(name) {
                    files.entry(name.clone()).or_insert_with(|| (before.clone(), before.clone()));
                }
            }
            for (name, after) in &transition.after.sidecars {
                if let Some((_, current)) = files.get_mut(name) {
                    current.clone_from(after);
                }
            }
        }
        // The backup must agree with the history's starting point. This
        // excludes histories that started on top of a pre-existing patch.
        let backup_name = format!("{}.bak", latest.file);
        let car_backups = backups.join("CarPatcher");
        let backup_dirs = [car_backups.as_path(), backups];
        let baseline = backup_dirs.into_iter().find_map(|dir| {
            let bytes = fs::read(super::game_path::resolve(dir, &backup_name)).ok()?;
            holds(&store, &first.before, &bytes).then_some(bytes)
        }).or_else(|| {
            let recorded_backup = history.iter().filter_map(|row| row.swap.as_ref())
                .flat_map(|swap| &swap.after.backups)
                .any(|(name, id)| name.eq_ignore_ascii_case(&latest.file) && id == &first.before);
            // The first swap records its input before it installs anything.
            // It is also a restore point when the standalone backup is gone.
            if recorded_backup || first.swap.as_ref().is_some_and(|swap| swap.before.active.is_none()) {
                load_blob(&store, &first.before).ok()
            } else {
                None
            }
        });
        let Some(baseline) = baseline else {
            continue;
        };
        for (name, (before, after)) in files {
            let live = super::game_path::resolve(cooked, &name);
            if before == after || !fs::read(&live).is_ok_and(|bytes| holds(&store, &after, &bytes)) {
                continue;
            }
            let bytes = if name == latest.file {
                baseline.clone()
            } else {
                load_blob(&store, &before).or_else(|_| {
                let saved = read(&backups.join(format!("{name}.bak")))?;
                if holds(&store, &before, &saved) { Ok(saved) } else { Err(format!("No verified backup for {name}")) }
                })?
            };
            let key = name.to_ascii_lowercase();
            if let Some((_, expected, original)) = changes.get(&key) {
                if expected != &after || original != &bytes {
                    return Err(format!("Conflicting UPK history for {name}"));
                }
            } else {
                changes.insert(key, (name, after, bytes));
            }
        }
    }
    if !changes.is_empty() && hebnix_sdk::process::is_rocket_league_running() {
        return Err("Close Rocket League before restoring item package baselines.".into());
    }
    for (_, (name, expected, bytes)) in changes {
        let path = super::game_path::resolve(cooked, &name);
        if !holds(&store, &expected, &read(&path)?) {
            return Err(format!("{name} changed while preparing its recovery"));
        }
        replace(&path, &bytes)?;
    }
    Ok(())
}

pub(super) fn remaining_patch(cooked: &Path, backups: &Path, retained: &std::collections::HashSet<String>) -> Result<Option<String>, String> {
    let history = backups.join(DIR);
    let stores = match backup_guard::recorded_build(backups)? {
        Some(build) => vec![history.join(build)],
        None => {
            let entries = match fs::read_dir(&history) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error.to_string()),
            };
            entries.map(|entry| entry.map(|entry| entry.path()))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?
        }
    };
    for store in stores {
        for (file, expected, patched) in package_expectations(&store)? {
            if patched && installed_as(&store, cooked, &file, &expected)?
                && !retained.contains(&file.to_ascii_lowercase())
            {
                return Ok(Some(file));
            }
        }
    }
    Ok(None)
}
