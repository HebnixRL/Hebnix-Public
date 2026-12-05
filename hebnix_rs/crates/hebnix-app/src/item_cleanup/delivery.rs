//! Account/session-bound native inbox. Delivery acknowledgement is independent of saving.
use super::{Cleaner, store};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet}, fs, path::{Path, PathBuf}, sync::{Mutex, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant, SystemTime}};

const MAGIC: &str = "HBXI2";
#[path = "live_removal.rs"]
mod removal;
pub(super) fn cancel_removal(base: &Path) -> Result<(), String> { removal::cancel(base) }
const MAX_FRAME: usize = 8192;
// The game-thread poll pauses during loading and synchronization. Keep the
// PID/session/account checks, but tolerate brief stalls in its half-second poll.
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(15);
static STATE: Mutex<Option<Session>> = Mutex::new(None);
static ENABLED: AtomicBool = AtomicBool::new(false);

/// The app supplies its current setting, including unsaved UI changes. Startup
/// restoration uses the native reward inbox only while Live Cosmetics is on.
pub(crate) fn set_enabled(enabled: bool) {
    if ENABLED.swap(enabled, Ordering::AcqRel) && !enabled {
        if let Ok(mut state) = STATE.lock() {
            if let Some(session) = state.as_ref() {
                if let Err(error) = cancel_retention(&session.base) { tracing::warn!("{error}"); }
                if let Err(error) = cancel_removal(&session.base) { tracing::warn!("{error}"); }
                match fs::remove_file(folder(&session.base).join("command.ini")) {
                    Ok(()) => {},
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
                    Err(error) => tracing::warn!("Cannot cancel disabled inventory delivery: {error}"),
                }
            }
            *state = None;
        }
    }
}

#[derive(Clone, serde::Serialize)]
pub struct Status {
    pub ready: bool,
    pub scope: String,
    pub message: String,
}
impl Status {
    fn unavailable(message: impl Into<String>) -> Self {
        Self { ready: false, scope: String::new(), message: message.into() }
    }
}
struct Pending { instance: String, request: String, sent: Instant, attempts: u8, probe: bool }
struct Session {
    base: PathBuf, pid: u32, observed: SystemTime, token: String, scope: String,
    delivered: BTreeSet<String>, failed: BTreeSet<String>, late: BTreeMap<String, String>, pending: Option<Pending>, error: Option<String>, probed: bool,
    checked: Instant, connected: Instant, status: Status,
}

pub fn folder(base: &Path) -> PathBuf { base.join("state/live-cosmetics/inventory") }

fn cancel_retention(base: &Path) -> Result<(), String> {
    match fs::remove_file(folder(base).join("retained.ini")) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Cannot release retained inventory: {e}")),
    }
}

/// Only acknowledged instances from the current account may survive a refresh.
fn publish_retained(base: &Path, session: &Session, registry: &store::ItemStore) -> Result<(), String> {
    // The suffix changes while inventory sync is running. Retention must
    // survive that refresh; delivery acknowledgements still use the full token.
    let game_session = session.token.split_once('#').map_or(session.token.as_str(), |(game, _)| game);
    let mut frame = format!("HBXR1\n{game_session}\n{}\n", session.scope);
    for (id, item) in &registry.active {
        if item.scope == session.scope && !registry.tombstones.contains(id)
            && !(registry.pending_clear && registry.pending_instances.as_ref().is_none_or(|selected| selected.contains(id)))
            && item.product["DeliveryPending"] != true && item.product.get("DeliveryError").is_none() {
            frame.push_str(&id.to_ascii_uppercase()); frame.push('\n');
        }
    }
    let path = folder(base).join("retained.ini");
    if fs::read(&path).ok().as_deref() == Some(frame.as_bytes()) { return Ok(()); }
    let staged = folder(base).join(format!("retained-{:032x}.pending", rand::random::<u128>()));
    let result = fs::write(&staged, frame).map_err(|e| e.to_string()).and_then(|_| store::replace(&staged, &path));
    let _ = fs::remove_file(staged);
    result
}

/// Stop replay before waiting for the game to close for save cleanup.
/// An already consumed command is handled by the subsequent closed-game scrub.
pub(super) fn cancel_queued(base: &Path) -> Result<(), String> {
    let mut state = STATE.lock().map_err(|_| "Inventory session lock is unavailable")?;
    let command = folder(base).join("command.ini");
    match fs::remove_file(&command) {
        Ok(()) => {},
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
        Err(error) => return Err(format!("Cannot cancel inventory command {}: {error}", command.display())),
    }
    if let Some(session) = state.as_mut().filter(|session| session.base == base) {
        let refreshed = store::load(base).and_then(|registry| publish_retained(base, session, &registry));
        if let Err(error) = refreshed { cancel_retention(base)?; return Err(error); }
        if let Some(pending) = session.pending.take() {
            // A consumed reward can finish while removal waits for the native
            // task. Keep its ACK correlation, especially for an unselected item.
            if !pending.probe { session.late.insert(pending.request, pending.instance); }
        }
        session.error = None;
        session.status = Status::unavailable("Finish or cancel the pending item removal first");
    } else {
        cancel_retention(base)?;
    }
    Ok(())
}

fn read_frame(path: &Path) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_FRAME as u64 { return Err("Native inventory frame exceeds its limit".into()); }
    let frame = fs::read_to_string(path).map_err(|e| e.to_string())?;
    if frame.len() > MAX_FRAME || frame.contains('\r') || !frame.ends_with('\n') {
        return Err("Incomplete native inventory frame".into());
    }
    Ok(frame)
}

fn heartbeat(frame: &str) -> Option<(&str, &str)> {
    let fields: Vec<_> = frame.lines().collect();
    let [MAGIC, token, scope, "READY"] = fields.as_slice() else { return None; };
    if token.is_empty() || token.len() > 128 || token.chars().any(char::is_control) || !store::valid_scope(scope) { return None; }
    Some((token, scope))
}

fn acknowledged(frame: &str, token: &str, scope: &str, request: &str) -> Option<bool> {
    let fields: Vec<_> = frame.lines().collect();
    if fields.len() != 5 || fields[0] != MAGIC || fields[1] != token || fields[2] != scope || fields[3] != request { return None; }
    match fields[4] { "OK" => Some(true), "ERROR" => Some(false), _ => None }
}

fn notification_body(product: &Value) -> Result<String, String> {
    let mut clean = serde_json::Map::new();
    for key in ["InstanceID", "ProductID", "SeriesID", "Attributes", "AddedTimestamp", "UpdatedTimestamp", "TradeHold"] {
        let value = product.get(key).ok_or_else(|| format!("Tracked product is missing {key}"))?;
        clean.insert(key.into(), value.clone());
    }
    let products = if product["ProductID"] == 0 { vec![] } else { vec![Value::Object(clean)] };
    serde_json::to_string(&json!({"ProductData": products, "RewardDrops": [], "ChallengeRewards": [],
        "CurrencyDrops": [], "Source": "Hebnix", "MatchGUID": ""})).map_err(|e| e.to_string())
}

fn write_command(base: &Path, session: &Session, pending: &Pending, product: &Value) -> Result<(), String> {
    let payload = notification_body(product)?;
    let product_id = product["ProductID"].as_i64().filter(|id| (0..=16_777_216).contains(id))
        .ok_or("Product ID is outside the native retention range")?;
    if (product_id == 0) != pending.probe { return Err("Invalid inventory probe or product".into()); }
    let fallback = retention_fallback(product_id, product["HebnixPaintFinish"] == true);
    let frame = format!("{MAGIC}\n{}\n{}\n{}\n{product_id}\n{fallback}\n{payload}\n", session.token, session.scope, pending.request);
    if frame.len() > MAX_FRAME { return Err("Inventory delivery exceeds the native frame limit".into()); }
    let directory = folder(base);
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let target = directory.join("command.ini");
    let staged = directory.join(format!("command-{:032x}.pending", rand::random::<u128>()));
    let result = (|| {
        use std::io::Write;
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&staged).map_err(|e| e.to_string())?;
        file.write_all(frame.as_bytes()).and_then(|_| file.sync_all()).map_err(|e| e.to_string())?;
        drop(file);
        store::replace(&staged, &target)
    })();
    let _ = fs::remove_file(&staged);
    result.map_err(|error: String| format!("Cannot publish native inventory command {}: {error}", target.display()))
}

pub(super) fn retention_fallback(product: i64, finish: bool) -> i64 {
    if finish { match product { 270 => 273, 273 => 0, _ => 270 } } else if product == 23 { 24 } else { 0 }
}

fn fail_delivery(path: &Path, registry: &mut store::ItemStore, session: &mut Session, message: &str) -> Result<(), String> {
    let pending = session.pending.as_ref().ok_or("Missing failed delivery")?;
    let item = registry.active.get_mut(&pending.instance).ok_or("Delivery was removed")?;
    item.product["DeliveryError"] = json!(message);
    registry.generation = registry.generation.checked_add(1).ok_or("Inventory generation exhausted")?;
    store::atomic_save(path, registry)?;
    session.failed.insert(pending.instance.clone());
    session.late.insert(pending.request.clone(), pending.instance.clone());
    session.pending = None;
    session.error = None;
    Ok(())
}

fn delivered(path: &Path, registry: &mut store::ItemStore, session: &mut Session, instance: &str) -> Result<(), String> {
    let item = registry.active.get_mut(instance).filter(|item| item.scope == session.scope).ok_or("Delivery was removed")?;
    item.product["DeliveryPending"] = Value::Bool(false);
    item.product.as_object_mut().unwrap().remove("DeliveryError");
    registry.generation = registry.generation.checked_add(1).ok_or("Inventory generation exhausted")?;
    store::atomic_save(path, registry)?;
    session.delivered.insert(instance.to_owned());
    session.failed.remove(instance);
    Ok(())
}

fn accept_late_ack(path: &Path, registry: &mut store::ItemStore, session: &mut Session, frame: &str) -> Result<(), String> {
    let Some((request, instance)) = session.late.iter().find(|(request, _)|
        acknowledged(frame, &session.token, &session.scope, request) == Some(true))
        .map(|(request, instance)| (request.clone(), instance.clone())) else { return Ok(()); };
    if registry.active.get(&instance).is_some_and(|item| item.scope == session.scope) && !registry.tombstones.contains(&instance) {
        delivered(path, registry, session, &instance)?;
        if session.pending.as_ref().is_some_and(|pending| !pending.probe && pending.instance == instance) {
            session.pending = None;
        }
    }
    session.late.remove(&request);
    Ok(())
}

impl Cleaner {
    pub fn retry_native_item(&self, scope: &str, id: &str) -> Result<(), String> {
        let status = self.native_inventory_status();
        if !status.ready || status.scope != scope { return Err("Connect the selected game account before retrying delivery".into()); }
        let mut state = STATE.lock().map_err(|_| "Inventory session lock is unavailable")?;
        let session = state.as_mut().ok_or("No native inventory session")?;
        let mut locked = self.acquire()?;
        let (path, registry) = locked.stores.first_mut().ok_or("No primary inventory store")?;
        let item = registry.active.get_mut(id).filter(|item| item.scope == scope).ok_or("Spawned item unavailable for this account")?;
        if session.pending.as_ref().is_some_and(|pending| pending.instance == id) { return Err("This delivery is still in progress".into()); }
        if item.product["ProductID"] == 303 && item.product["Attributes"].as_array().into_iter().flatten().any(|a| a["Key"] == "TitleId") {
            return Err("This was created with the old decal product ID. Remove it and spawn the title again.".into());
        }
        item.product["DeliveryPending"] = json!(true);
        item.product.as_object_mut().unwrap().remove("DeliveryError");
        registry.generation = registry.generation.checked_add(1).ok_or("Inventory generation exhausted")?;
        store::atomic_save(path, registry)?;
        session.failed.remove(id);
        session.delivered.remove(id);
        Ok(())
    }
    /// Called from the app heartbeat, including when the Items page is hidden.
    pub fn native_inventory_status(&self) -> Status {
        if !ENABLED.load(Ordering::Acquire) {
            return Status::unavailable("Enable Live Cosmetics to restore local inventory items");
        }
        let Some(base) = self.bases.first() else { return Status::unavailable("No inventory store configured"); };
        if let Ok(state) = STATE.lock() {
            if let Some(session) = state.as_ref().filter(|s| s.base == *base && s.checked.elapsed() < Duration::from_millis(250)) {
                return session.status.clone();
            }
        }
        if let Err(error) = fs::create_dir_all(folder(base)) { return Status::unavailable(error.to_string()); }
        let Some(game) = hebnix_sdk::process::find_rocket_league() else {
            let status = Status::unavailable("Launch Rocket League with the native inventory patch");
            if let Ok(mut state) = STATE.lock() {
                *state = Some(Session { base: base.clone(), pid: 0, observed: SystemTime::now(), token: String::new(),
                    scope: String::new(), delivered: BTreeSet::new(), failed: BTreeSet::new(), late: BTreeMap::new(), pending: None, error: None, probed: false,
                    checked: Instant::now(), connected: Instant::now(), status: status.clone() });
            }
            return status;
        };
        let Ok(mut state) = STATE.lock() else { return Status::unavailable("Inventory session lock is unavailable"); };
        if !state.as_ref().is_some_and(|s| s.pid == game.pid && s.base == *base) {
            *state = Some(Session { base: base.clone(), pid: game.pid, observed: SystemTime::now(),
                token: String::new(), scope: String::new(), delivered: BTreeSet::new(), failed: BTreeSet::new(), late: BTreeMap::new(), pending: None,
                error: None, probed: false, checked: Instant::now() - Duration::from_secs(1), connected: Instant::now(),
                status: Status::unavailable("Waiting for the game's inventory inbox") });
        }
        let session = state.as_mut().unwrap();
        if session.checked.elapsed() < Duration::from_millis(250) { return session.status.clone(); }
        session.checked = Instant::now();
        let result = self.poll_inventory(base, session);
        session.status = match result {
            Ok(()) => Status { ready: session.probed && session.error.is_none(), scope: session.scope.clone(),
                message: session.error.clone().unwrap_or_else(|| if session.probed { "Native inventory connected".into() }
                    else { "Checking native inventory acknowledgement".into() }) },
            Err(error) => Status::unavailable(error),
        };
        session.status.clone()
    }

    fn poll_inventory(&self, base: &Path, session: &mut Session) -> Result<(), String> {
        let directory = folder(base);
        let path = directory.join("heartbeat.ini");
        let modified = fs::metadata(&path).and_then(|m| m.modified()).map_err(|_| "Waiting for Rocket League's inventory connection. The live cosmetics patch must be installed before launching the game.")?;
        if modified <= session.observed {
            return Err("Waiting for this Rocket League session to connect to the item spawner".into());
        }
        if modified.elapsed().map_err(|_| "Invalid native heartbeat time")? > HEARTBEAT_TIMEOUT {
            return Err("Waiting for Rocket League to resume its inventory connection. If this persists in the main menu, close RL, apply the live cosmetics patch, and relaunch.".into());
        }
        let frame = read_frame(&path)?;
        let (token, scope) = heartbeat(&frame).ok_or("Invalid native inventory heartbeat")?;
        if token != session.token || scope != session.scope {
            session.token = token.into(); session.scope = scope.into();
            session.connected = Instant::now();
            session.delivered.clear(); session.failed.clear(); session.late.clear(); session.pending = None; session.error = None; session.probed = false;
        }
        if session.connected.elapsed() < Duration::from_secs(2) { return Err("Waiting for inventory synchronization to settle".into()); }
        if let Some(message) = self.poll_live_removal(base, session)? { return Err(message); }
        let mut locked = self.acquire()?;
        if locked.stores.iter().any(|(_, store)| store.pending_clear || store.clear_committed) {
            cancel_retention(base)?;
            return Err("Finish or cancel the pending item removal first".into());
        }
        let (registry_path, registry) = locked.stores.first_mut().ok_or("No primary inventory store")?;
        publish_retained(base, session, registry)?;
        let probe_product = json!({"InstanceID": "00000000000000000000000000000000", "ProductID": 0,
            "SeriesID": 0, "Attributes": [], "AddedTimestamp": 0, "UpdatedTimestamp": 0, "TradeHold": 0});
        if let Ok(frame) = read_frame(&directory.join("ack.ini")) {
            accept_late_ack(registry_path, registry, session, &frame)?;
        }
        if let Some(pending) = session.pending.as_ref() {
            let active = registry.active.get(&pending.instance).filter(|item| item.scope == session.scope);
            if !pending.probe && (active.is_none() || registry.tombstones.contains(&pending.instance)) {
                session.pending = None;
                session.error = None;
                return Err("Pending delivery was removed; waiting for the next poll".into());
            }
            let ack = read_frame(&directory.join("ack.ini")).ok()
                .and_then(|frame| acknowledged(&frame, &session.token, &session.scope, &pending.request));
            match ack {
                Some(true) => {
                    if pending.probe { session.probed = true; } else {
                        let instance = pending.instance.clone();
                        delivered(registry_path, registry, session, &instance)?;
                    }
                    session.pending = None; session.error = None;
                }
                Some(false) => {
                    if pending.probe { session.error = Some("The game rejected the inventory connection probe".into()); return Ok(()); }
                    fail_delivery(registry_path, registry, session, "The game could not deliver or save this item. Retry delivery.")?;
                }
                None => {
                    if pending.sent.elapsed() >= Duration::from_secs(20) {
                        if pending.attempts >= 3 {
                            if pending.probe { session.error = Some("Inventory connection acknowledgement timed out".into()); }
                            else { fail_delivery(registry_path, registry, session, "Delivery acknowledgement timed out. Retry delivery.")?; }
                        } else {
                            write_command(base, session, pending, if pending.probe { &probe_product } else { &active.unwrap().product })?;
                            let pending = session.pending.as_mut().unwrap();
                            pending.sent = Instant::now(); pending.attempts += 1;
                        }
                    }
                    return Ok(());
                }
            }
        }
        if !session.probed {
            let pending = Pending { instance: String::new(), request: format!("{:032x}", rand::random::<u128>()),
                sent: Instant::now(), attempts: 1, probe: true };
            write_command(base, session, &pending, &probe_product)?;
            session.pending = Some(pending);
            return Ok(());
        }
        if let Some((id, item)) = registry.active.iter().find(|(id, item)|
            item.scope == session.scope && !registry.tombstones.contains(*id) && !session.delivered.contains(*id) && !session.failed.contains(*id)) {
            if item.product["ProductID"] == 303 && item.product["Attributes"].as_array().into_iter().flatten().any(|a| a["Key"] == "TitleId") {
                let id = id.clone();
                registry.active.get_mut(&id).unwrap().product["DeliveryError"] = json!("Old title spawn used a decal product. Remove it and spawn the title again.");
                registry.generation = registry.generation.checked_add(1).ok_or("Inventory generation exhausted")?;
                store::atomic_save(registry_path, registry)?;
                session.failed.insert(id);
                return Ok(());
            }
            let pending = Pending { instance: id.clone(), request: format!("{:032x}", rand::random::<u128>()),
                sent: Instant::now(), attempts: 1, probe: false };
            write_command(base, session, &pending, &item.product)?;
            session.pending = Some(pending);
        }
        Ok(())
    }
}


#[cfg(test)]
mod delivery_tests {
    use super::*;
    #[test]
    fn retained_snapshot_excludes_pending_removed_failed_and_other_accounts() {
        let base = std::env::temp_dir().join(format!("hebnix-retention-{:032x}", rand::random::<u128>()));
        fs::create_dir_all(folder(&base)).unwrap();
        let mut session = Session { base: base.clone(), pid: 1, observed: SystemTime::now(), token: "session#epoch".into(),
            scope: "Steam|123|0".into(), delivered: BTreeSet::new(), failed: BTreeSet::new(), late: BTreeMap::new(),
            pending: None, error: None, probed: true, checked: Instant::now(), connected: Instant::now(), status: Status::unavailable("test") };
        let mut registry = store::ItemStore::default();
        for n in 1..=5 {
            registry.active.insert(format!("{n:032x}"), store::SyntheticItem {
                provenance: "Hebnix.local.synthetic".into(), created_at: 0,
                scope: if n == 5 { "Steam|999|0" } else { "Steam|123|0" }.into(),
                product: if n == 2 { json!({"DeliveryPending": true}) } else if n == 3 { json!({"DeliveryError": "failed"}) } else { json!({"DeliveryPending": false}) },
            });
        }
        registry.tombstones.insert(format!("{:032x}", 4));
        publish_retained(&base, &session, &registry).unwrap();
        let snapshot = folder(&base).join("retained.ini");
        assert_eq!(fs::read_to_string(&snapshot).unwrap(), format!("HBXR1\nsession\nSteam|123|0\n{:032X}\n", 1));
        let stamp = fs::metadata(&snapshot).unwrap().modified().unwrap();
        session.token = "session#another-sync".into();
        publish_retained(&base, &session, &registry).unwrap();
        assert_eq!(fs::metadata(&snapshot).unwrap().modified().unwrap(), stamp);
        cancel_retention(&base).unwrap();
        assert!(!snapshot.exists());
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn failed_reward_releases_queue_without_marking_item_delivered() {
        let directory = std::env::temp_dir().join(format!("hebnix-delivery-{:032x}", rand::random::<u128>()));
        let path = directory.join("synthetic_items.json");
        let id = "11111111111111111111111111111111".to_string();
        let mut registry = store::ItemStore::default();
        registry.active.insert(id.clone(), store::SyntheticItem {
            provenance: "Hebnix.local.synthetic".into(), created_at: 0, scope: "Steam|123|0".into(),
            product: json!({"DeliveryPending": true}),
        });
        let mut session = Session { base: directory.clone(), pid: 1, observed: SystemTime::now(),
            token: "test".into(), scope: "Steam|123|0".into(), delivered: BTreeSet::new(), failed: BTreeSet::new(), late: BTreeMap::new(),
            pending: Some(Pending { instance: id.clone(), request: "request".into(), sent: Instant::now(), attempts: 3, probe: false }),
            error: None, probed: true, checked: Instant::now(), connected: Instant::now(), status: Status::unavailable("test") };
        fail_delivery(&path, &mut registry, &mut session, "Timed out").unwrap();
        assert!(session.pending.is_none());
        assert!(session.error.is_none());
        assert!(session.probed);
        assert!(session.failed.contains(&id));
        assert!(!session.delivered.contains(&id));
        assert_eq!(registry.active[&id].product["DeliveryPending"], true);
        assert_eq!(registry.active[&id].product["DeliveryError"], "Timed out");
        assert!(path.is_file());
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn two_rewards_drain_without_waiting_for_a_save_checkpoint() {
        drain_rewards(true);
    }

    #[test]
    fn startup_replays_previously_delivered_items_and_disable_cancels_replay() {
        drain_rewards(false);
    }

    fn drain_rewards(delivery_pending: bool) {
        let directory = std::env::temp_dir().join(format!("hebnix-reward-queue-{:032x}", rand::random::<u128>()));
        let control = folder(&directory);
        std::fs::create_dir_all(&control).unwrap();
        let path = directory.join("synthetic_items.json");
        let first = "11111111111111111111111111111111";
        let second = "22222222222222222222222222222222";
        let mut registry = store::ItemStore::default();
        for id in [first, second] {
            registry.active.insert(id.into(), store::SyntheticItem {
                provenance: "Hebnix.local.synthetic".into(), created_at: 1, scope: "Steam|123|0".into(),
                product: json!({"InstanceID": id, "ProductID": 3036, "SeriesID": 0,
                    "Attributes": [{"Key": "TitleId", "Value": id}], "AddedTimestamp": 1,
                    "UpdatedTimestamp": 1, "TradeHold": 0, "DeliveryPending": delivery_pending}),
            });
        }
        store::atomic_save(&path, &registry).unwrap();
        let mut session = Session { base: directory.clone(), pid: 1, observed: SystemTime::now() - Duration::from_secs(2),
            token: "test-session".into(), scope: "Steam|123|0".into(), delivered: BTreeSet::new(), failed: BTreeSet::new(), late: BTreeMap::new(),
            pending: None, error: None, probed: true, checked: Instant::now(), connected: Instant::now() - Duration::from_secs(3),
            status: Status::unavailable("test") };
        std::fs::write(control.join("heartbeat.ini"), "HBXI2\ntest-session\nSteam|123|0\nREADY\n").unwrap();
        let cleaner = Cleaner::new(&directory);
        // Authentication/storage synchronization must settle before replay.
        session.connected = Instant::now();
        assert!(cleaner.poll_inventory(&directory, &mut session).unwrap_err().contains("synchronization"));
        assert!(!control.join("command.ini").exists());
        session.connected = Instant::now() - Duration::from_secs(3);
        cleaner.poll_inventory(&directory, &mut session).unwrap();
        assert_eq!(session.pending.as_ref().unwrap().instance, first);
        for (instance, next) in [(first, Some(second)), (second, None)] {
            let request = session.pending.as_ref().unwrap().request.clone();
            std::fs::write(control.join("ack.ini"), format!("HBXI2\ntest-session\nSteam|123|0\n{request}\nOK\n")).unwrap();
            cleaner.poll_inventory(&directory, &mut session).unwrap();
            assert_eq!(store::load(&directory).unwrap().active[instance].product["DeliveryPending"], false);
            assert_eq!(session.pending.as_ref().map(|pending| pending.instance.as_str()), next);
        }
        assert_eq!(session.delivered.len(), 2);
        if !delivery_pending {
            set_enabled(true);
            *STATE.lock().unwrap() = Some(session);
            assert!(control.join("command.ini").exists());
            set_enabled(false);
            assert!(!control.join("command.ini").exists());
            assert!(STATE.lock().unwrap().is_none());
            let status = cleaner.native_inventory_status();
            assert!(!status.ready);
            assert!(status.message.contains("Enable Live Cosmetics"));
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn delayed_success_clears_timed_out_item_without_disrupting_next_delivery() {
        let directory = std::env::temp_dir().join(format!("hebnix-late-ack-{:032x}", rand::random::<u128>()));
        let path = directory.join("synthetic_items.json");
        let first = "11111111111111111111111111111111";
        let second = "22222222222222222222222222222222";
        let mut registry = store::ItemStore::default();
        for id in [first, second] {
            registry.active.insert(id.into(), store::SyntheticItem {
                provenance: "Hebnix.local.synthetic".into(), created_at: 1, scope: "Steam|123|0".into(),
                product: json!({"InstanceID": id, "ProductID": 3036, "SeriesID": 0, "Attributes": [],
                    "AddedTimestamp": 1, "UpdatedTimestamp": 1, "TradeHold": 0, "DeliveryPending": true}),
            });
        }
        let mut session = Session { base: directory.clone(), pid: 1, observed: SystemTime::now(), token: "game-session".into(),
            scope: "Steam|123|0".into(), delivered: BTreeSet::new(), failed: BTreeSet::new(), late: BTreeMap::new(),
            pending: Some(Pending { instance: first.into(), request: "first-request".into(), sent: Instant::now(), attempts: 3, probe: false }),
            error: None, probed: true, checked: Instant::now(), connected: Instant::now(), status: Status::unavailable("test") };
        fail_delivery(&path, &mut registry, &mut session, "Timed out").unwrap();
        session.pending = Some(Pending { instance: second.into(), request: "second-request".into(), sent: Instant::now(), attempts: 1, probe: false });
        accept_late_ack(&path, &mut registry, &mut session, "HBXI2\nother-session\nSteam|123|0\nfirst-request\nOK\n").unwrap();
        assert_eq!(registry.active[first].product["DeliveryPending"], true);
        accept_late_ack(&path, &mut registry, &mut session, "HBXI2\ngame-session\nSteam|123|999\nfirst-request\nOK\n").unwrap();
        assert_eq!(registry.active[first].product["DeliveryPending"], true);
        accept_late_ack(&path, &mut registry, &mut session, "HBXI2\ngame-session\nSteam|123|0\nfirst-request\nOK\n").unwrap();
        assert_eq!(registry.active[first].product["DeliveryPending"], false);
        assert!(registry.active[first].product.get("DeliveryError").is_none());
        assert!(!session.failed.contains(first));
        assert!(session.delivered.contains(first));
        assert_eq!(session.pending.as_ref().unwrap().instance, second);
        assert_eq!(registry.active[second].product["DeliveryPending"], true);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn title_reward_payload_keeps_title_attribute_and_strips_local_metadata() {
        assert_eq!(super::super::spawn::TITLE_PRODUCT_ID, 3036);
        let product = json!({"InstanceID": "11111111111111111111111111111111", "ProductID": super::super::spawn::TITLE_PRODUCT_ID,
            "SeriesID": 0, "Attributes": [{"Key": "TitleId", "Value": "Pentathlon_19_Bronze_1"}],
            "AddedTimestamp": 1, "UpdatedTimestamp": 1, "TradeHold": 0, "DeliveryError": "old error"});
        let body: Value = serde_json::from_str(&notification_body(&product).unwrap()).unwrap();
        assert_eq!(body["ProductData"][0]["ProductID"], 3036);
        assert_eq!(body["ProductData"][0]["Attributes"][0]["Value"], "Pentathlon_19_Bronze_1");
        assert!(body["ProductData"][0].get("DeliveryError").is_none());
    }
}
