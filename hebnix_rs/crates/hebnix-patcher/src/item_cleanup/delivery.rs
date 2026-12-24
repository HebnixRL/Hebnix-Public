//! Account/session-bound native inbox. Delivery acknowledgement is independent of saving.
use super::{Cleaner, store};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet}, fs, path::{Path, PathBuf}, sync::{Mutex, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant, SystemTime}};

const MAGIC: &str = "HBXI2";
#[path = "live_removal.rs"]
mod removal;
#[path = "live_loadout.rs"]
pub mod live_loadout;
pub(super) fn cancel_removal(base: &Path) -> Result<(), String> { removal::cancel(base) }
const MAX_FRAME: usize = 8192;
// The game-thread poll pauses during loading and synchronization. Keep the
// PID/session/account checks, but tolerate brief stalls in its half-second poll.
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(15);
/// How often the inbox is checked. The game's menu poll runs every 250 ms and each item takes two of them.
const POLL: Duration = Duration::from_millis(125);
static STATE: Mutex<Option<Session>> = Mutex::new(None);
static ENABLED: AtomicBool = AtomicBool::new(false);
static IN_MATCH: AtomicBool = AtomicBool::new(false);
static REASSERT_REQUESTED: AtomicBool = AtomicBool::new(false);

/// The app reports whether a match is being played (from the Stats API).
/// Loading a match is when the game may reload its product config, so one
/// retention re-assert pass is queued as each match ends. Each command
/// rebuilds the loadout and saves the profile on the game thread, which
/// hitched matches and reset the menu car when it ran every 30 seconds.
pub fn set_in_match(in_match: bool) {
    if IN_MATCH.swap(in_match, Ordering::AcqRel) && !in_match {
        REASSERT_REQUESTED.store(true, Ordering::Release);
    }
}

/// The app supplies its current setting, including unsaved UI changes. Startup
/// restoration uses the native reward inbox only while Live Cosmetics is on.
pub fn set_enabled(enabled: bool) {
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
/// `rule` is a save-file item's `(product, fallback)`: only its owning-client display rule
/// is sent, with an empty reward, as the probe sends one.
// A `reassert` command carries a real product ID so the game re-applies its
// retention rule, but an empty product list so nothing is added to inventory.
struct Pending { instance: String, request: String, sent: Instant, attempts: u8, probe: bool, rule: Option<(i64, i64)>, reassert: bool }
struct Session {
    base: PathBuf, pid: u32, observed: SystemTime, token: String, scope: String,
    delivered: BTreeSet<String>, failed: BTreeSet<String>, late: BTreeMap<String, String>, pending: Option<Pending>, error: Option<String>, probed: bool,
    /// Save-file products whose display rule this game session already has, and when the rule files last had nothing new.
    ruled: BTreeSet<i64>, rules_idle: Option<Instant>,
    checked: Instant, connected: Instant, status: Status,
    reassert_todo: Vec<String>,
    /// Whether this session's presets got their spawned items back after delivery.
    reequipped: bool,
    /// Whether this Hebnix connected to a login that may already have its items back.
    resumed: bool,
    /// Whether every spawned item has been delivered this session.
    delivered_all: bool,
    /// Spawned instances the presets need back, delivered first (lowercase IDs).
    needed: Option<BTreeSet<String>>,
}

pub fn folder(base: &Path) -> PathBuf { base.join("state/live-cosmetics/inventory") }

/// Save edits are slow, so they run off the heartbeat thread, one pass at a time.
fn reequip(base: &Path) {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING.swap(true, Ordering::AcqRel) { return; }
    let base = base.to_owned();
    std::thread::spawn(move || {
        match super::reequip::run(&base) {
            Ok(0) => {},
            Ok(count) => tracing::info!(count, "items: spawned items re-equipped after the game stripped them"),
            Err(error) => tracing::warn!("items: re-equip check failed: {error}"),
        }
        RUNNING.store(false, Ordering::Release);
    });
}

/// Checks the presets the game left when it closed, before its session files are removed:
/// Hebnix itself has exited, and those files say which launch wrote the saves.
pub fn check_closed_presets(base: &Path) {
    match super::reequip::run(base) {
        Ok(count) => tracing::info!(count, "items: presets checked after the game closed"),
        Err(error) => tracing::warn!("items: re-equip check failed: {error}"),
    }
}

/// Set when the live re-equip failed (say, a match started), so the next idle poll tries again.
static REEQUIP_FAILED: AtomicBool = AtomicBool::new(false);

/// Whether the running game for `scope` has every spawned item this session, so a
/// preset can equip them. Set once delivery has nothing left after login.
pub fn session_has_items(scope: &str) -> bool {
    STATE.lock().ok().and_then(|state| state.as_ref().map(|session| session.scope == scope && session.delivered_all && session.reequipped
        && !RUNNING_REEQUIP.load(Ordering::Acquire))).unwrap_or(false)
}

static RUNNING_REEQUIP: AtomicBool = AtomicBool::new(false);

/// Equips remembered spawned items again in the running game, off the heartbeat thread.
fn reequip_live(base: &Path, scope: &str, token: &str, resumed: bool) {
    if RUNNING_REEQUIP.swap(true, Ordering::AcqRel) { return; }
    let (base, scope) = (base.to_owned(), scope.to_owned());
    let launch = super::reequip::launch(token).to_owned();
    std::thread::spawn(move || {
        match super::reequip::run_live(&base, &scope, &launch, resumed) {
            Ok(0) => {},
            Ok(count) => tracing::info!(count, "items: spawned items equipped again in game after login"),
            Err(error) => {
                tracing::warn!("items: live re-equip failed: {error}");
                crate::toast::console(format!("[Items] Couldn't put spawned items back on your presets: {error}"));
                REEQUIP_FAILED.store(true, Ordering::Release);
            }
        }
        RUNNING_REEQUIP.store(false, Ordering::Release);
    });
}

fn cancel_retention(base: &Path) -> Result<(), String> {
    match fs::remove_file(folder(base).join("retained.ini")) {
        Ok(()) => { tracing::info!("inventory: retained.ini deleted"); Ok(()) },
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
    // Register expected IDs before delivery so the native product can be
    // rooted in the same tick it completes. Capture only sees real products.
    // Paint finishes are equipped by product ID in the loadout's team paint,
    // so their product IDs are listed too, as `P:<id>` lines, which can never
    // match a 32-digit instance line.
    let mut finishes = BTreeSet::new();
    for (id, item) in &registry.active {
        if item.scope == session.scope && !registry.tombstones.contains(id)
            && !(registry.pending_clear && registry.pending_instances.as_ref().is_none_or(|selected| selected.contains(id)))
            && item.product.get("DeliveryError").is_none() {
            frame.push_str(&id.to_ascii_uppercase()); frame.push('\n');
            if item.product["HebnixPaintFinish"] == true
                && let Some(product) = item.product["ProductID"].as_i64().filter(|product| *product > 0) {
                finishes.insert(product);
            }
        }
    }
    for product in finishes { frame.push_str(&format!("P:{product}\n")); }
    let path = folder(base).join("retained.ini");
    if fs::read(&path).ok().as_deref() == Some(frame.as_bytes()) { return Ok(()); }
    let staged = folder(base).join(format!("retained-{:032x}.pending", rand::random::<u128>()));
    let result = fs::write(&staged, frame).map_err(|e| e.to_string()).and_then(|_| store::replace(&staged, &path));
    let _ = fs::remove_file(staged);
    tracing::info!(session = game_session, scope = %session.scope, ok = result.is_ok(), "inventory: retained.ini published");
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
            if !pending.probe && !pending.reassert && pending.rule.is_none() { session.late.insert(pending.request, pending.instance); }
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

fn notification_body(product: &Value, empty: bool) -> Result<String, String> {
    let mut clean = serde_json::Map::new();
    for key in ["InstanceID", "ProductID", "SeriesID", "Attributes", "AddedTimestamp", "UpdatedTimestamp", "TradeHold"] {
        let value = product.get(key).ok_or_else(|| format!("Tracked product is missing {key}"))?;
        clean.insert(key.into(), value.clone());
    }
    // NoNotify makes the game add the item without the new-item popup: kept for an item's
    // first delivery from a manual spawn, left out of import spawns and every later launch.
    let quiet = product["DeliveryPending"] != true || product["HebnixQuiet"] == true;
    if quiet && let Some(attributes) = clean.get_mut("Attributes").and_then(Value::as_array_mut)
        && !attributes.iter().any(|attribute| attribute["Key"] == "NoNotify") {
        attributes.push(json!({"Key": "NoNotify", "Value": ""}));
    }
    let products = if empty || product["ProductID"] == 0 { vec![] } else { vec![Value::Object(clean)] };
    serde_json::to_string(&json!({"ProductData": products, "RewardDrops": [], "ChallengeRewards": [],
        "CurrencyDrops": [], "Source": "Hebnix", "MatchGUID": ""})).map_err(|e| e.to_string())
}

fn write_command(base: &Path, session: &Session, pending: &Pending, product: &Value) -> Result<(), String> {
    let payload = notification_body(product, pending.reassert || pending.rule.is_some())?;
    let (product_id, fallback) = if let Some((product_id, fallback)) = pending.rule {
        if product["ProductID"] != 0 || !(1..=16_777_216).contains(&product_id) { return Err("Invalid save-file item rule".into()); }
        (product_id, fallback)
    } else {
        let product_id = product["ProductID"].as_i64().filter(|id| (0..=16_777_216).contains(id))
            .ok_or("Product ID is outside the native retention range")?;
        if (product_id == 0) != pending.probe { return Err("Invalid inventory probe or product".into()); }
        (product_id, retention_fallback(product_id, product["HebnixPaintFinish"] == true))
    };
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

/// The first save-file item rule (`product fallback` lines in `savefile-rules-*.txt`,
/// written by the Save file tab) that this game session does not have yet.
fn next_rule(directory: &Path, ruled: &BTreeSet<i64>) -> Option<(i64, i64)> {
    let entries = fs::read_dir(directory).ok()?;
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("savefile-rules-") || !name.ends_with(".txt") { continue; }
        let Ok(text) = fs::read_to_string(entry.path()) else { continue; };
        for line in text.lines() {
            let mut fields = line.split_whitespace().map(str::parse::<i64>);
            if let (Some(Ok(product)), Some(Ok(fallback))) = (fields.next(), fields.next())
                && (1..=16_777_216).contains(&product) && (0..=16_777_216).contains(&fallback) && !ruled.contains(&product) {
                return Some((product, fallback));
            }
        }
    }
    None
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
            if let Some(session) = state.as_ref().filter(|s| s.base == *base && s.checked.elapsed() < POLL) {
                return session.status.clone();
            }
        }
        if let Err(error) = fs::create_dir_all(folder(base)) { return Status::unavailable(error.to_string()); }
        let Some(game) = hebnix_sdk::process::find_rocket_league() else {
            let status = Status::unavailable("Launch Rocket League with the native inventory patch");
            if let Ok(mut state) = STATE.lock() {
                // First check, or the game just closed: re-equip spawned items the
                // game stripped from presets, and remember what is equipped now.
                if state.as_ref().is_none_or(|session| session.pid != 0 || session.base != *base) { reequip(base); }
                *state = Some(Session { base: base.clone(), pid: 0, observed: SystemTime::now(), token: String::new(),
                    scope: String::new(), delivered: BTreeSet::new(), failed: BTreeSet::new(), late: BTreeMap::new(), pending: None, error: None, probed: false, ruled: BTreeSet::new(), rules_idle: None,
                    checked: Instant::now(), connected: Instant::now(), status: status.clone(),
                    reassert_todo: Vec::new(), reequipped: false, resumed: false, delivered_all: false, needed: None });
            }
            return status;
        };
        let Ok(mut state) = STATE.lock() else { return Status::unavailable("Inventory session lock is unavailable"); };
        if !state.as_ref().is_some_and(|s| s.pid == game.pid && s.base == *base) {
            *state = Some(Session { base: base.clone(), pid: game.pid, observed: SystemTime::now(),
                token: String::new(), scope: String::new(), delivered: BTreeSet::new(), failed: BTreeSet::new(), late: BTreeMap::new(), pending: None,
                error: None, probed: false, ruled: BTreeSet::new(), rules_idle: None, checked: Instant::now() - Duration::from_secs(1), connected: Instant::now(),
                status: Status::unavailable("Waiting for the game's inventory inbox"),
                reassert_todo: Vec::new(), reequipped: false, resumed: false, delivered_all: false, needed: None });
        }
        let session = state.as_mut().unwrap();
        if session.checked.elapsed() < POLL { return session.status.clone(); }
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
        let age = modified.elapsed().map_err(|_| "Invalid native heartbeat time")?;
        if age > Duration::from_secs(5) {
            tracing::debug!(age_ms = age.as_millis() as u64, timed_out = age > HEARTBEAT_TIMEOUT, "inventory: stale heartbeat");
        }
        if age > HEARTBEAT_TIMEOUT {
            return Err("Waiting for Rocket League to resume its inventory connection. If this persists in the main menu, close RL, apply the live cosmetics patch, and relaunch.".into());
        }
        let frame = read_frame(&path)?;
        let (token, scope) = heartbeat(&frame).ok_or("Invalid native inventory heartbeat")?;
        if token != session.token || scope != session.scope {
            tracing::info!(old = %session.token, new = %token, old_scope = %session.scope, new_scope = %scope,
                delivered = session.delivered.len(), had_pending = session.pending.is_some(),
                "inventory: session token changed; delivery state reset");
            // Only the sync epoch suffix changed: same game launch, same account,
            // same working inbox. Redelivery must restart (the sync may have
            // dropped our products) but the channel is already proven, so skip
            // the probe round-trip that would otherwise delay it.
            let game = |t: &str| t.split_once('#').map_or(t.to_owned(), |(g, _)| g.to_owned());
            let resync = !session.token.is_empty() && session.scope == scope && game(&session.token) == game(token);
            if !resync { session.resumed = session.token.is_empty(); }
            session.token = token.into(); session.scope = scope.into();
            session.connected = Instant::now();
            session.delivered.clear(); session.failed.clear(); session.late.clear(); session.pending = None; session.error = None;
            session.probed = resync && session.probed;
            session.ruled.clear(); session.rules_idle = None;
            session.reassert_todo.clear();
            // Once per login: a sync in the same launch keeps what the player changed since.
            if !resync { session.reequipped = false; }
            session.delivered_all = false;
            session.needed = None;
        }
        if session.connected.elapsed() < Duration::from_secs(2) {
            // The game guards equipped spawned items with retained.ini. A cloud-save
            // or product sync can land within this settle window, so publish the
            // session's list now instead of after it.
            let locked = self.acquire()?;
            if !locked.stores.iter().any(|(_, store)| store.pending_clear || store.clear_committed) {
                if let Some((_, registry)) = locked.stores.first() { publish_retained(base, session, registry)?; }
            }
            return Err("Waiting for inventory synchronization to settle".into());
        }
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
        if let Some((product_id, request, sent, attempts)) = session.pending.as_ref()
            .and_then(|pending| pending.rule.map(|(id, _)| (id, pending.request.clone(), pending.sent, pending.attempts))) {
            let ack = read_frame(&directory.join("ack.ini")).ok()
                .and_then(|frame| acknowledged(&frame, &session.token, &session.scope, &request));
            match ack {
                Some(ok) => {
                    if !ok { tracing::warn!(product_id, "The game refused a save-file item display rule"); }
                    session.ruled.insert(product_id);
                    session.pending = None;
                }
                None if sent.elapsed() >= Duration::from_secs(20) => {
                    if attempts >= 3 {
                        tracing::warn!(product_id, "Save-file item display rule timed out");
                        session.ruled.insert(product_id);
                        session.pending = None;
                    } else {
                        write_command(base, session, session.pending.as_ref().unwrap(), &probe_product)?;
                        let pending = session.pending.as_mut().unwrap();
                        pending.sent = Instant::now(); pending.attempts += 1;
                    }
                    return Ok(());
                }
                None => return Ok(()),
            }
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
                    if pending.probe { session.probed = true; } else if pending.reassert || pending.rule.is_some() {} else {
                        let instance = pending.instance.clone();
                        delivered(registry_path, registry, session, &instance)?;
                    }
                    session.pending = None; session.error = None;
                }
                Some(false) => {
                    if pending.probe { session.error = Some("The game rejected the inventory connection probe".into()); return Ok(()); }
                    if pending.reassert {
                        tracing::warn!("inventory: game rejected a retention re-assert; will retry next pass");
                        session.pending = None;
                        return Ok(());
                    }
                    fail_delivery(registry_path, registry, session, "The game could not deliver or save this item. Retry delivery.")?;
                }
                None => {
                    if pending.sent.elapsed() >= Duration::from_secs(20) {
                        if pending.attempts >= 3 && pending.reassert {
                            tracing::warn!("inventory: retention re-assert timed out; dropping until next pass");
                            session.pending = None;
                        } else if pending.attempts >= 3 {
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
                sent: Instant::now(), attempts: 1, probe: true, rule: None, reassert: false };
            write_command(base, session, &pending, &probe_product)?;
            session.pending = Some(pending);
            return Ok(());
        }
        // Presets lose spawned items at login: deliver the ones they need first, then
        // put them back while the rest arrive.
        let needed = session.needed.get_or_insert_with(|| super::reequip::needed(base, &session.scope));
        let waiting = |id: &String, item: &store::SyntheticItem| item.scope == session.scope && !registry.tombstones.contains(id)
            && !session.delivered.contains(id) && !session.failed.contains(id);
        if !session.reequipped && !IN_MATCH.load(Ordering::Acquire)
            && !registry.active.iter().any(|(id, item)| waiting(id, item) && needed.contains(&id.to_ascii_lowercase())) {
            session.reequipped = true;
            reequip_live(base, &session.scope, &session.token, session.resumed);
        }
        if let Some((id, item)) = registry.active.iter().filter(|(id, item)| waiting(id, item))
            .min_by_key(|(id, _)| !needed.contains(&id.to_ascii_lowercase())) {
            if item.product["ProductID"] == 303 && item.product["Attributes"].as_array().into_iter().flatten().any(|a| a["Key"] == "TitleId") {
                let id = id.clone();
                registry.active.get_mut(&id).unwrap().product["DeliveryError"] = json!("Old title spawn used a decal product. Remove it and spawn the title again.");
                registry.generation = registry.generation.checked_add(1).ok_or("Inventory generation exhausted")?;
                store::atomic_save(registry_path, registry)?;
                session.failed.insert(id);
                return Ok(());
            }
            let pending = Pending { instance: id.clone(), request: format!("{:032x}", rand::random::<u128>()),
                sent: Instant::now(), attempts: 1, probe: false, rule: None, reassert: false };
            write_command(base, session, &pending, &item.product)?;
            session.pending = Some(pending);
            return Ok(());
        }
        // Nothing left to deliver. Both passes below wait for the match to end:
        // each command rebuilds the loadout and saves the profile on the game thread.
        session.delivered_all = true;
        if IN_MATCH.load(Ordering::Acquire) {
            return Ok(());
        }
        // A re-equip that failed (say, a match started) runs again.
        if REEQUIP_FAILED.swap(false, Ordering::AcqRel) { session.reequipped = false; }
        if !session.reequipped {
            session.reequipped = true;
            reequip_live(base, &session.scope, &session.token, session.resumed);
        }
        // Display rules for save-file items the game session does not have yet.
        if session.rules_idle.is_none_or(|idle| idle.elapsed() >= Duration::from_secs(5)) {
            match next_rule(&directory, &session.ruled) {
                Some(rule) => {
                    session.rules_idle = None;
                    let pending = Pending { instance: String::new(), request: format!("{:032x}", rand::random::<u128>()),
                        sent: Instant::now(), attempts: 1, probe: false, rule: Some(rule), reassert: false };
                    write_command(base, session, &pending, &probe_product)?;
                    session.pending = Some(pending);
                    return Ok(());
                }
                None => session.rules_idle = Some(Instant::now()),
            }
        }
        // Retention re-assert after each match, once per delivered product ID.
        if session.reassert_todo.is_empty() && REASSERT_REQUESTED.swap(false, Ordering::AcqRel) {
            let mut seen = BTreeSet::new();
            session.reassert_todo = registry.active.iter()
                .filter(|(id, item)| item.scope == session.scope && !registry.tombstones.contains(*id)
                    && session.delivered.contains(*id) && item.product.get("DeliveryError").is_none()
                    && item.product["ProductID"].as_i64().is_some_and(|product| product > 0 && seen.insert(product)))
                .map(|(id, _)| id.clone()).collect();
            tracing::debug!(count = session.reassert_todo.len(), "inventory: retention re-assert pass queued");
        }
        while let Some(id) = session.reassert_todo.pop() {
            let Some(item) = registry.active.get(&id).filter(|item| item.scope == session.scope && !registry.tombstones.contains(&id)) else { continue };
            let pending = Pending { instance: id, request: format!("{:032x}", rand::random::<u128>()),
                sent: Instant::now(), attempts: 1, probe: false, rule: None, reassert: true };
            write_command(base, session, &pending, &item.product)?;
            session.pending = Some(pending);
            break;
        }
        Ok(())
    }
}
