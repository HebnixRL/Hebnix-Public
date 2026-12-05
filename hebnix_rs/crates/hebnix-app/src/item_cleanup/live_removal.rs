//! Exact-instance removal through the native inbox; closed-game cleanup remains available.
use super::*;

pub(super) fn cancel(base: &Path) -> Result<(), String> {
    match fs::remove_file(folder(base).join("remove.ini")) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Cannot cancel item removal: {e}")),
    }
}

fn command(session: &Session, id: &str) -> String {
    format!("HBXD1\n{}\n{}\n{:032x}\n{id}\n", session.token, session.scope, rand::random::<u128>())
}
fn matches(frame: &str, session: &Session, id: &str) -> bool {
    let fields: Vec<_> = frame.lines().collect();
    matches!(fields.as_slice(), ["HBXD1", token, scope, request, instance]
        if *token == session.token && *scope == session.scope && store::valid_id(request) && *instance == id)
}
fn ack(frame: &str, expected: &str) -> Option<bool> {
    match frame.strip_prefix(expected)? { "OK\n" => Some(true), "ERROR\n" => Some(false), _ => None }
}

impl Cleaner {
    pub(super) fn poll_live_removal(&self, base: &Path, session: &Session) -> Result<Option<String>, String> {
        let mut slot = self.session.lock().map_err(|_| "Cleanup lock poisoned")?;
        let Some(operation) = slot.as_mut().filter(|s| s.stores.iter().any(|(_, s)| s.pending_clear)) else { return Ok(None); };
        if let Some((_, registry)) = operation.stores.first() { publish_retained(base, session, registry)?; }
        if operation.stores.iter().any(|(_, store)| store.clear_committed) {
            return Ok(Some("Close Rocket League to finish the pending save cleanup.".into()));
        }
        let selected = |store: &store::ItemStore, id: &str| store.pending_clear && store.pending_instances.as_ref().is_none_or(|ids| ids.contains(id));
        let id = operation.stores.iter().find_map(|(_, store)| store.active.iter()
            .find(|(id, item)| selected(store, id) && item.scope == session.scope && !store.tombstones.contains(*id))
            .map(|(id, _)| id.clone()));
        let Some(id) = id else {
            let remaining = operation.stores.iter().any(|(_, store)| store.active.keys().chain(store.legacy_ids.iter()).any(|id| selected(store, id)));
            if !remaining {
                for (path, store) in &mut operation.stores {
                    store.pending_clear = false; store.pending_instances = None; store.clear_committed = false;
                    store::atomic_save(path, store)?;
                }
                cancel(base)?;
                *slot = None;
                *self.message.lock().unwrap() = "Selected items removed in game. Native saving was requested.".into();
                return Ok(Some("Selected items removed in game".into()));
            }
            return Ok(Some("Close Rocket League to finish removal for legacy items or another account.".into()));
        };
        let path = folder(base).join("remove.ini");
        let existing = read_frame(&path).ok().filter(|frame| matches(frame, session, &id));
        if let Some(request) = existing {
            match read_frame(&folder(base).join("remove-ack.ini")).ok().as_deref().and_then(|frame| ack(frame, &request)) {
                Some(true) => {
                    for (path, store) in &mut operation.stores {
                        if selected(store, &id) && store.active.get(&id).is_some_and(|item| item.scope == session.scope) {
                            store.tombstones.insert(id.clone()); store.active.remove(&id); store.legacy_ids.remove(&id);
                            store.generation = store.generation.checked_add(1).ok_or("Inventory generation exhausted")?;
                            store::atomic_save(path, store)?;
                        }
                    }
                    cancel(base)?;
                    let remaining = operation.stores.iter().any(|(_, store)| store.active.keys().chain(store.legacy_ids.iter()).any(|id| selected(store, id)));
                    if !remaining {
                        for (path, store) in &mut operation.stores {
                            store.pending_clear = false; store.pending_instances = None; store.clear_committed = false;
                            store::atomic_save(path, store)?;
                        }
                        *slot = None;
                        *self.message.lock().unwrap() = "Selected items removed in game. Native saving was requested.".into();
                        return Ok(Some("Selected items removed in game".into()));
                    }
                    return Ok(Some("Removing the next selected item…".into()));
                }
                Some(false) => return Err("The game could not remove this item. Close Rocket League and finish removal to clean its saves.".into()),
                None => {
                    if fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(20)) {
                        return Err("Live removal was not acknowledged. Close Rocket League, finish removal, and install the updated Live Cosmetics patch before relaunching.".into());
                    }
                    return Ok(Some("Waiting for the game to acknowledge item removal…".into()));
                }
            }
        }
        // Once a command is issued it cannot be cancelled: native processing
        // may already have completed even if the acknowledgement is delayed.
        for (path, store) in &mut operation.stores {
            if let Some(item) = store.active.get_mut(&id).filter(|item| item.scope == session.scope) {
                item.product["RemovalIssued"] = json!(true);
                store::atomic_save(path, store)?;
            }
        }
        let staged = folder(base).join(format!("remove-{:032x}.pending", rand::random::<u128>()));
        let result = fs::write(&staged, command(session, &id)).map_err(|e| e.to_string()).and_then(|_| store::replace(&staged, &path));
        let _ = fs::remove_file(staged);
        result?;
        *self.message.lock().unwrap() = "Removing selected items in game…".into();
        Ok(Some("Removing selected items in game…".into()))
    }
}
