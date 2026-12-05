//! Exact-instance removal through the native inbox; closed-game cleanup remains available.
use super::*;

pub(super) fn cancel(base: &Path) -> Result<(), String> {
    match fs::remove_file(folder(base).join("remove.ini")) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Cannot cancel item removal: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_removal_waits_for_matching_ack_and_releases_the_inventory_lock() {
        let base = std::env::temp_dir().join(format!("hebnix-live-remove-{:032x}", rand::random::<u128>()));
        fs::create_dir_all(folder(&base)).unwrap();
        let mut registry = store::ItemStore::default();
        for n in 1..=3 {
            let id = format!("{n:032x}");
            registry.active.insert(id.clone(), store::SyntheticItem {
                provenance: "Hebnix.local.synthetic".into(), created_at: 1,
                scope: if n == 3 { "Steam|999|0" } else { "Steam|123|0" }.into(),
                product: json!({"InstanceID":id,"ProductID":23,"SeriesID":0,"Attributes":[],"AddedTimestamp":1,"UpdatedTimestamp":1,"TradeHold":0}),
            });
        }
        store::atomic_save(&base.join("synthetic_items.json"), &registry).unwrap();
        let mut session = Session { base: base.clone(), pid: 1, observed: SystemTime::now() - Duration::from_secs(2), token: "token#epoch".into(), scope:"Steam|123|0".into(),
            delivered:BTreeSet::new(),failed:BTreeSet::new(),late:BTreeMap::new(),pending:None,error:Some("Delivery is not ready".into()),probed:false,
            checked:Instant::now(),connected:Instant::now() - Duration::from_secs(3),status:Status::unavailable("test") };
        fs::write(folder(&base).join("heartbeat.ini"), "HBXI2\ntoken#epoch\nSteam|123|0\nREADY\n").unwrap();
        let cleaner = Cleaner::new(&base);
        let first = format!("{:032x}", 1);
        fs::write(folder(&base).join("retained.ini"), "old snapshot").unwrap();
        cleaner.begin_remove_account(&session.scope, Some(&first)).unwrap();
        assert!(!folder(&base).join("retained.ini").exists());
        // Removal has priority even while the spawner has not passed its probe.
        assert!(cleaner.poll_inventory(&base, &mut session).unwrap_err().contains("Removing"));
        let retained = fs::read_to_string(folder(&base).join("retained.ini")).unwrap();
        assert!(!retained.lines().any(|line| line == first.to_ascii_uppercase()));
        assert!(retained.lines().any(|line| line == format!("{:032X}", 2)));
        let request = fs::read_to_string(folder(&base).join("remove.ini")).unwrap();
        assert!(matches(&request, &session, &first));
        assert!(store::load(&base).unwrap().active.contains_key(&first));
        assert!(cleaner.cancel_clear().is_err());
        fs::write(folder(&base).join("remove-ack.ini"), format!("{}OK\n", request.replace("token#epoch", "another-session"))).unwrap();
        cleaner.poll_live_removal(&base, &session).unwrap();
        assert!(store::load(&base).unwrap().active.contains_key(&first));
        fs::write(folder(&base).join("remove-ack.ini"), format!("{request}ERROR\n")).unwrap();
        assert!(cleaner.poll_live_removal(&base, &session).is_err());
        assert!(store::load(&base).unwrap().active.contains_key(&first));
        fs::write(folder(&base).join("remove-ack.ini"), format!("{request}OK\n")).unwrap();
        cleaner.poll_live_removal(&base, &session).unwrap();
        let removed = store::load(&base).unwrap();
        assert!(!removed.active.contains_key(&first));
        assert!(removed.tombstones.contains(&first));
        assert_eq!(removed.active.len(), 2);
        assert!(!removed.pending_clear);
        assert!(!folder(&base).join("remove.ini").exists());
        drop(cleaner.acquire().unwrap());
        let second = format!("{:032x}", 2);
        cleaner.begin_remove_account(&session.scope, Some(&second)).unwrap();
        cleaner.poll_live_removal(&base, &session).unwrap();
        let next = fs::read_to_string(folder(&base).join("remove.ini")).unwrap();
        assert_ne!(next, request);
        cleaner.poll_live_removal(&base, &session).unwrap(); // previous ACK cannot remove the next item
        assert!(store::load(&base).unwrap().active.contains_key(&second));
        fs::write(folder(&base).join("remove-ack.ini"), format!("{next}OK\n")).unwrap();
        cleaner.poll_live_removal(&base, &session).unwrap();
        assert_eq!(store::load(&base).unwrap().active.len(), 1); // other account stays intact
        let foreign = format!("{:032x}", 3);
        cleaner.begin_remove_account("Steam|999|0", Some(&foreign)).unwrap();
        assert!(cleaner.poll_live_removal(&base, &session).unwrap().unwrap().contains("another account"));
        assert!(!folder(&base).join("remove.ini").exists());
        cleaner.cancel_clear().unwrap();
        assert!(store::load(&base).unwrap().active.contains_key(&foreign));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn removal_acknowledgement_is_exact_and_does_not_accept_partial_frames() {
        let command = "HBXD1\nsession\nSteam|123|0\nrequest\ninstance\n";
        assert_eq!(ack(&format!("{command}OK\n"), command), Some(true));
        assert_eq!(ack(&format!("{command}ERROR\n"), command), Some(false));
        assert_eq!(ack(&format!("{command}OK\nextra"), command), None);
        assert_eq!(ack(&format!("{command}OK"), command), None);
        assert_eq!(ack(&format!("{}OK\n", command.replace("Steam|123|0", "Steam|999|0")), command), None);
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
