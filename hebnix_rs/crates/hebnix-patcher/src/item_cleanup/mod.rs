//! Account-scoped local inventory records and recoverable save edits.
mod reequip;
pub use reequip::{forget_preset, rename_preset};
mod save_cleanup;
mod spawn;
pub use spawn::{QUALITIES, quality_value};
pub mod delivery;
pub mod retention;

pub use save_cleanup::{
    add_missing_items, clear_hebnix_saved_values, restore_before_added_items,
    apply_loadout_edit, loadout_export, loadout_export_bakkes, loadout_order, loadout_owned_instances, loadout_preset, loadout_summaries,
};
mod store;

use std::collections::BTreeSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use store::{ItemStore, atomic_save, load};

/// Items Hebnix spawned for the account a save belongs to, as `(product, instance
/// upper, instance lower, paint)` like `loadout_owned_instances`. Titles are left out.
pub fn spawned_loadout_instances(save: &Path) -> Vec<(i32, u64, u64, i64)> {
    let Some(stem) = save.file_stem().and_then(|stem| stem.to_str()) else { return Vec::new() };
    let account = stem.split('_').next().unwrap_or(stem);
    let Ok(store) = load(&crate::config::base_dir()) else { return Vec::new() };
    store.active.iter()
        .filter(|(_, item)| item.scope.split('|').nth(1).is_some_and(|id| id.eq_ignore_ascii_case(account)))
        .filter(|(_, item)| item.product["HebnixTitle"].is_null())
        .filter_map(|(id, item)| {
            let product = i32::try_from(item.product["ProductID"].as_i64()?).ok().filter(|product| *product > 0)?;
            let paint = item.product["Attributes"].as_array().into_iter().flatten()
                .find(|attribute| attribute["Key"] == "Painted").and_then(|attribute| attribute["Value"].as_i64()).unwrap_or(0);
            let upper = u64::from_str_radix(id.get(..16)?, 16).ok()?;
            let lower = u64::from_str_radix(id.get(16..)?, 16).ok()?;
            Some((product, upper, lower, paint))
        })
        .collect()
}

#[derive(Clone)]
pub struct ItemStatus {
    pub active: usize,
    pub legacy: usize,
    pub clearing: bool,
    pub can_cancel: bool,
    pub text: String,
}
struct Session {
    // Exclusive handles prevent another Hebnix instance publishing during cleanup.
    _locks: Vec<File>,
    stores: Vec<(PathBuf, ItemStore)>,
}
pub struct Cleaner {
    bases: Vec<PathBuf>,
    session: Mutex<Option<Session>>,
    message: Mutex<String>,
}
impl Cleaner {
    pub fn new(hebnix: &Path) -> Self {
        Self {
            bases: vec![hebnix.to_owned()],
            session: Mutex::new(None),
            message: Mutex::new(String::new()),
        }
    }
    pub fn status(&self) -> ItemStatus {
        let mut active = BTreeSet::new();
        let mut legacy = BTreeSet::new();
        let mut removed = BTreeSet::new();
        let mut clearing = self.session.lock().unwrap().is_some();
        let mut can_cancel = true;
        let mut text = self.message.lock().unwrap().clone();
        for base in &self.bases {
            match load(base) {
                Ok(store) => {
                    // Imported copies can remain in Hebnix. A tombstone in either
                    // authoritative store suppresses their stale counts, except
                    // legacy IDs which are still awaiting actual cleanup there.
                    removed.extend(store.tombstones.difference(&store.legacy_ids).cloned());
                    active.extend(store.active.keys().cloned());
                    legacy.extend(store.legacy_ids);
                    clearing |= store.pending_clear;
                    can_cancel &= !store.clear_committed && !store.active.values().any(|item| item.product["RemovalIssued"] == true);
                }
                Err(error) => text = format!("Cannot read tracked items: {error}"),
            }
        }
        active.retain(|id| !removed.contains(id));
        legacy.retain(|id| !removed.contains(id));
        ItemStatus {
            active: active.len(),
            legacy: legacy.len(),
            clearing,
            can_cancel,
            text,
        }
    }
    pub fn spawned_items(&self) -> Result<Vec<serde_json::Value>, String> {
        let mut items = std::collections::BTreeMap::new();
        let mut removed = BTreeSet::new();
        for base in &self.bases {
            let store = load(base)?;
            removed.extend(store.tombstones.difference(&store.legacy_ids).cloned());
            for (id, item) in store.active {
                let paint = item.product["Attributes"].as_array().into_iter().flatten()
                    .find(|attribute| attribute["Key"] == "Painted")
                    .and_then(|attribute| attribute["Value"].as_i64()).unwrap_or(0);
                items.insert(id.clone(), serde_json::json!({"id": id,
                    "product": item.product["ProductID"], "paint": paint, "quality": spawn::quality_of(&item.product), "account": item.scope,
                    "label": item.product["HebnixLabel"], "pending": item.product["DeliveryPending"],
                    "delivery_error": item.product["DeliveryError"], "title": item.product["HebnixTitle"],
                    "title_id": item.product["Attributes"].as_array().into_iter().flatten()
                        .find(|attribute| attribute["Key"] == "TitleId").and_then(|attribute| attribute["Value"].as_str())}));
            }
            for id in store.legacy_ids {
                items.entry(id.clone()).or_insert_with(|| serde_json::json!({"id": id, "product": null, "paint": 0, "account": "Legacy"}));
            }
        }
        items.retain(|id, _| !removed.contains(id));
        Ok(items.into_values().collect())
    }
    pub fn begin_remove(&self, id: &str) -> Result<(), String> {
        if !store::valid_id(id) { return Err("Invalid spawned item instance".into()); }
        self.begin_remove_ids(BTreeSet::from([id.to_ascii_lowercase()]))
    }
    pub fn begin_remove_account(&self, scope: &str, id: Option<&str>) -> Result<(), String> {
        if !store::valid_scope(scope) { return Err("Select an account first".into()); }
        let selected: BTreeSet<_> = self.spawned_items()?.into_iter()
            .filter(|item| item["account"].as_str().is_some_and(|account| account.eq_ignore_ascii_case(scope)))
            .filter_map(|item| item["id"].as_str().map(str::to_owned))
            .filter(|candidate| id.is_none_or(|id| candidate.eq_ignore_ascii_case(id))).collect();
        self.begin_remove_ids(selected)
    }
    fn begin_remove_ids(&self, selected: BTreeSet<String>) -> Result<(), String> {
        if selected.is_empty() { return Err("No spawned items selected for this account".into()); }
        let mut slot = self.session.lock().map_err(|_| "Cleanup lock poisoned")?;
        if slot.is_none() { *slot = Some(self.acquire()?); }
        let session = slot.as_mut().unwrap();
        if session.stores.iter().any(|(_, store)| store.pending_clear) {
            return Err("Finish or cancel the pending removal first".into());
        }
        if selected.iter().any(|id| !session.stores.iter().any(|(_, store)| store.active.contains_key(id) || store.legacy_ids.contains(id))) {
            *slot = None;
            return Err("The selected spawned item is no longer active".into());
        }
        for (path, store) in &mut session.stores {
            store.pending_instances = Some(selected.clone());
            store.pending_clear = true;
            atomic_save(path, store)?;
        }
        drop(slot);
        *self.message.lock().unwrap() = "Removal queued. Waiting for Rocket League to acknowledge it.".into();
        for base in &self.bases { delivery::cancel_queued(base)?; }
        Ok(())
    }
    fn acquire(&self) -> Result<Session, String> {
        let mut locks = Vec::new();
        let mut stores = Vec::new();
        // Lock all destinations before reading or modifying any store.
        for base in &self.bases {
            std::fs::create_dir_all(base).map_err(|e| e.to_string())?;
            let mut options = std::fs::OpenOptions::new();
            options.read(true).write(true).create(true).truncate(false);
            #[cfg(windows)]
            {
                #[cfg(target_os = "windows")]
use std::os::windows::fs::OpenOptionsExt;
                options.share_mode(0);
            }
            locks.push(options.open(base.join("items.lock")).map_err(|_| {
                "Another Hebnix inventory operation is active; finish it and try again.".to_string()
            })?);
        }
        for base in &self.bases {
            stores.push((base.join("synthetic_items.json"), load(base)?));
        }
        Ok(Session {
            _locks: locks,
            stores,
        })
    }
    /// Startup never starts a removal. Retire uncommitted all-item clears
    /// queued by older startups; explicit account/instance removals can resume.
    pub fn prepare_startup(&self) -> Result<bool, String> {
        let mut session = self.acquire()?;
        for (path, store) in &mut session.stores {
            if store.pending_clear && !store.clear_committed && store.pending_instances.is_none() {
                store.pending_clear = false;
                store.generation = store.generation.checked_add(1).ok_or("Generation exhausted")?;
                atomic_save(path, store)?;
            }
        }
        Ok(session.stores.iter().any(|(_, store)| store.pending_clear && store.pending_instances.is_some()))
    }
    pub fn begin_clear(&self) -> Result<(), String> {
        let mut slot = self.session.lock().map_err(|_| "Cleanup lock poisoned")?;
        if slot.is_none() {
            *slot = Some(self.acquire()?);
        }
        if slot.as_ref().unwrap().stores.iter().any(|(_, store)| store.pending_clear && store.pending_instances.is_some()) {
            return Err("Finish or cancel the selected item removal before removing all items".into());
        }
        for (path, store) in &mut slot.as_mut().unwrap().stores {
            store.pending_instances = None;
            store.pending_clear = true;
            atomic_save(path, store)?;
        }
        drop(slot);
        *self.message.lock().unwrap() = "Removal queued. Waiting for Rocket League to acknowledge it.".into();
        for base in &self.bases { delivery::cancel_queued(base)?; }
        Ok(())
    }
    pub fn cancel_clear(&self) -> Result<(), String> {
        let mut slot = self.session.lock().map_err(|_| "Cleanup lock poisoned")?;
        if slot.is_none() {
            *slot = Some(self.acquire()?);
        }
        if slot
            .as_ref()
            .unwrap()
            .stores
            .iter()
            .any(|(_, s)| s.clear_committed || s.active.values().any(|item| item.product["RemovalIssued"] == true))
        {
            return Err(
                "Removal has already been committed. Finish it before starting another inventory operation.".into(),
            );
        }
        for base in &self.bases { delivery::cancel_removal(base)?; }
        for (path, store) in &mut slot.as_mut().unwrap().stores {
            store.pending_clear = false;
            store.pending_instances = None;
            store.generation = store
                .generation
                .checked_add(1)
                .ok_or("Generation exhausted")?;
            atomic_save(path, store)?;
        }
        *slot = None;
        *self.message.lock().unwrap() = "Removal cancelled; tracked items retained.".into();
        Ok(())
    }
    pub fn finish_clear(&self) -> Result<bool, String> {
        self.finish_with(
            || Ok(!hebnix_sdk::process::detector::rocket_league_running_checked()?),
            save_cleanup::clear_saved_instances,
        )
    }
    fn finish_with(
        &self,
        mut closed: impl FnMut() -> Result<bool, String>,
        cleanup: impl FnOnce(&BTreeSet<String>, u64) -> Result<String, String>,
    ) -> Result<bool, String> {
        let mut slot = self.session.lock().map_err(|_| "Cleanup lock poisoned")?;
        if slot.is_none() {
            *slot = Some(self.acquire()?);
        }
        let session = slot.as_mut().unwrap();
        if !session.stores.iter().any(|(_, s)| s.pending_clear) {
            *slot = None;
            return Ok(false);
        }
        if !closed()? {
            return Ok(false);
        }
        for base in &self.bases { delivery::cancel_removal(base)?; }
        let mut targets = BTreeSet::new();
        let mut generation = 0;
        for (path, store) in &mut session.stores {
            store.pending_clear = true;
            store.clear_committed = true;
            store.generation = store
                .generation
                .checked_add(1)
                .ok_or("Generation exhausted")?;
            let selected = store.pending_instances.clone();
            let removing: BTreeSet<_> = store.active.keys().chain(store.legacy_ids.iter())
                .filter(|id| selected.as_ref().is_none_or(|ids| ids.contains(*id))).cloned().collect();
            store.tombstones.extend(removing.iter().cloned());
            store.active.retain(|id, _| !removing.contains(id));
            store.legacy_ids.retain(|id| !removing.contains(id));
            atomic_save(path, store)?;
            targets.extend(store.tombstones.iter().cloned());
            generation = generation.max(store.generation);
        }
        if !closed()? {
            return Ok(false);
        }
        let summary = cleanup(&targets, generation)?;
        if !closed()? {
            return Ok(false);
        }
        for (path, store) in &mut session.stores {
            store.pending_clear = false;
            store.clear_committed = false;
            atomic_save(path, store)?;
        }
        // If the game reopened during the final writes, retain the durable block.
        match closed() {
            Ok(true) => {}
            result => {
                for (path, store) in &mut session.stores {
                    store.pending_clear = true;
                    store.clear_committed = true;
                    atomic_save(path, store)?;
                }
                return result.map(|_| false);
            }
        }
        *slot = None;
        tracing::info!(%summary, "Spawned-item save cleanup completed");
        self.message.lock().unwrap().clear();
        Ok(true)
    }
}
