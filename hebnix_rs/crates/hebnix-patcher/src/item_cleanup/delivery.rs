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
/// Display rules sent in one command, well inside the frame limit.
const MAX_RULES: usize = 200;
/// How often the inbox is checked. The game's menu poll runs every 200 ms and each command takes two of them.
const POLL: Duration = Duration::from_millis(125);
static STATE: Mutex<Option<Session>> = Mutex::new(None);
static ENABLED: AtomicBool = AtomicBool::new(false);
static IN_MATCH: AtomicBool = AtomicBool::new(false);
static REASSERT_REQUESTED: AtomicBool = AtomicBool::new(false);

/// The app reports whether the player is in a match, celebration included (from the Stats API).
/// Loading a match is when the game may reload its product config, so one
/// retention re-assert pass is queued as the player leaves each match. Each command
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
enum Kind {
    Probe,
    /// Spawned items to add. Several go in one reward, so the game applies its config and saves once for all.
    Items(Vec<String>),
    /// Save-file products: only their owning-client display rules are sent, with an empty reward.
    Rules(Vec<i64>),
    /// The display rules of delivered items again, with an empty reward so nothing is added to inventory.
    Reassert,
}
/// `frame` is the whole command, so a retry sends exactly the same one.
struct Pending { kind: Kind, request: String, sent: Instant, attempts: u8, frame: String }
impl Pending {
    fn items(&self) -> &[String] { if let Kind::Items(items) = &self.kind { items } else { &[] } }
}struct Session {
    base: PathBuf, pid: u32, observed: SystemTime, token: String, scope: String,
    delivered: BTreeSet<String>, failed: BTreeSet<String>, late: BTreeMap<String, Vec<String>>, pending: Option<Pending>, error: Option<String>, probed: bool,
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
    /// Whether the running game's hook takes several items per command (Live Cosmetics 152).
    batch: bool,
    /// Items of a batch the game failed or never answered: sent one at a time, so a bad one can't block the rest.
    single: BTreeSet<String>,
}
impl Session {
    fn new(base: &Path, pid: u32, checked: Instant, status: Status) -> Self {
        Self { base: base.to_owned(), pid, observed: SystemTime::now(), token: String::new(), scope: String::new(),
            delivered: BTreeSet::new(), failed: BTreeSet::new(), late: BTreeMap::new(), pending: None, error: None, probed: false,
            ruled: BTreeSet::new(), rules_idle: None, checked, connected: Instant::now(), status, reassert_todo: Vec::new(),
            reequipped: false, resumed: false, delivered_all: false, needed: None, batch: false, single: BTreeSet::new() }
    }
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
static REEQUIP_FAILED: Mutex<Option<Instant>> = Mutex::new(None);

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
                *REEQUIP_FAILED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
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
            if let Kind::Items(items) = pending.kind { session.late.insert(pending.request, items); }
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

/// The session token, the account scope, and whether the hook takes several items per command.
fn heartbeat(frame: &str) -> Option<(&str, &str, bool)> {
    let fields: Vec<_> = frame.lines().collect();
    let [MAGIC, token, scope, state] = fields.as_slice() else { return None; };
    let batch = match *state { "READY BATCH" => true, "READY" => false, _ => return None };
    if token.is_empty() || token.len() > 128 || token.chars().any(char::is_control) || !store::valid_scope(scope) { return None; }
    Some((token, scope, batch))
}

fn acknowledged(frame: &str, token: &str, scope: &str, request: &str) -> Option<bool> {
    let fields: Vec<_> = frame.lines().collect();
    if fields.len() != 5 || fields[0] != MAGIC || fields[1] != token || fields[2] != scope || fields[3] != request { return None; }
    match fields[4] { "OK" => Some(true), "ERROR" => Some(false), _ => None }
}

/// NoNotify makes the game add the item without the new-item popup: kept for an item's
/// first delivery from a manual spawn, left out of import spawns and every later launch.
fn quiet(product: &Value) -> bool { product["DeliveryPending"] != true || product["HebnixQuiet"] == true }

/// A tracked item as the game's reward lists it.
fn reward_product(product: &Value) -> Result<Value, String> {
    let mut clean = serde_json::Map::new();
    for key in ["InstanceID", "ProductID", "SeriesID", "Attributes", "AddedTimestamp", "UpdatedTimestamp", "TradeHold"] {
        let value = product.get(key).ok_or_else(|| format!("Tracked product is missing {key}"))?;
        clean.insert(key.into(), value.clone());
    }
    if quiet(product) && let Some(attributes) = clean.get_mut("Attributes").and_then(Value::as_array_mut)
        && !attributes.iter().any(|attribute| attribute["Key"] == "NoNotify") {
        attributes.push(json!({"Key": "NoNotify", "Value": ""}));
    }
    Ok(Value::Object(clean))
}

/// The display rule of a tracked item: its product, and what others see instead.
fn product_rule(product: &Value) -> Result<(i64, i64), String> {
    let id = product["ProductID"].as_i64().filter(|id| (1..=16_777_216).contains(id)).ok_or("Product ID is outside the native retention range")?;
    Ok((id, retention_fallback(id, product["HebnixPaintFinish"] == true)))
}

/// One command: display rules, then a reward with `products`. A hook older than batches
/// takes one rule, in two fields of its own.
fn command_frame(token: &str, scope: &str, request: &str, batch: bool, rules: &[(i64, i64)], products: &[Value]) -> Result<String, String> {
    if rules.iter().any(|(product, fallback)| !(1..=16_777_216).contains(product) || !(0..=16_777_216).contains(fallback)) {
        return Err("Invalid item display rule".into());
    }
    let rules = if batch {
        let width = crate::live_cosmetics::RULE_DIGITS;
        let list: String = rules.iter().map(|(product, fallback)| format!("{product:0width$}{fallback:0width$}")).collect();
        format!("{}\n{list}", rules.len())
    } else {
        match rules {
            [] => "0\n0".into(),
            [(product, fallback)] if products.len() < 2 => format!("{product}\n{fallback}"),
            _ => return Err("This Live Cosmetics version takes one item at a time".into()),
        }
    };
    let payload = serde_json::to_string(&json!({"ProductData": products, "RewardDrops": [], "ChallengeRewards": [],
        "CurrencyDrops": [], "Source": "Hebnix", "MatchGUID": ""})).map_err(|e| e.to_string())?;
    let frame = format!("{MAGIC}\n{token}\n{scope}\n{request}\n{rules}\n{payload}\n");
    if frame.len() > MAX_FRAME { return Err("Inventory delivery exceeds the native frame limit".into()); }
    Ok(frame)
}

/// The next items to send together, from `waiting` in order, and their command. The first
/// one always goes. It goes alone when it shows a new-item popup, or when a batch with it failed.
fn next_items(session: &Session, items: &BTreeMap<String, store::SyntheticItem>, waiting: &[String], request: &str) -> Result<(Vec<String>, String), String> {
    let (mut ids, mut rules, mut products) = (Vec::new(), BTreeMap::new(), Vec::new());
    let mut frame = Err("No item to deliver".to_owned());
    let together = |id: &String| session.batch && !session.single.contains(id) && quiet(&items[id].product) && !old_title(&items[id].product);
    for (index, id) in waiting.iter().enumerate() {
        if index > 0 && !together(id) { continue; }
        let product = &items[id].product;
        // A broken item gets its own turn, where its error is reported.
        let (rule, reward) = match (product_rule(product), reward_product(product)) {
            (Ok(rule), Ok(reward)) => (rule, reward),
            (Err(error), _) | (_, Err(error)) if index == 0 => return Err(error),
            _ => continue,
        };
        // Items of one product share its rule.
        rules.entry(rule.0).or_insert(rule.1);
        products.push(reward);
        let list: Vec<_> = rules.iter().map(|(product, fallback)| (*product, *fallback)).collect();
        match command_frame(&session.token, &session.scope, request, session.batch, &list, &products) {
            Ok(built) => { ids.push(id.clone()); frame = Ok(built); }
            Err(error) if index == 0 => return Err(error),
            // Full. What was added before this one is still in `frame`.
            Err(_) => break,
        }
        if index == 0 && !together(id) { break; }
    }
    frame.map(|frame| (ids, frame))
}

/// A title spawned with the decal product ID older versions used.
fn old_title(product: &Value) -> bool {
    product["ProductID"] == 303 && product["Attributes"].as_array().into_iter().flatten().any(|a| a["Key"] == "TitleId")
}

fn new_request() -> String { format!("{:032x}", rand::random::<u128>()) }

/// Publishes a command and waits for its answer from the next poll on.
fn send(base: &Path, session: &mut Session, kind: Kind, request: String, frame: String) -> Result<(), String> {
    write_command(base, &frame)?;
    session.pending = Some(Pending { kind, request, sent: Instant::now(), attempts: 1, frame });
    Ok(())
}

fn write_command(base: &Path, frame: &str) -> Result<(), String> {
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

/// The save-file item rules (`product fallback` lines in `savefile-rules-*.txt`, written
/// by the Save file tab) that this game session does not have yet, up to `limit`.
fn next_rules(directory: &Path, ruled: &BTreeSet<i64>, limit: usize) -> Vec<(i64, i64)> {
    let mut found = BTreeMap::new();
    let Ok(entries) = fs::read_dir(directory) else { return Vec::new() };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("savefile-rules-") || !name.ends_with(".txt") { continue; }
        let Ok(text) = fs::read_to_string(entry.path()) else { continue; };
        for line in text.lines() {
            if found.len() >= limit { break; }
            let mut fields = line.split_whitespace().map(str::parse::<i64>);
            if let (Some(Ok(product)), Some(Ok(fallback))) = (fields.next(), fields.next())
                && (1..=16_777_216).contains(&product) && (0..=16_777_216).contains(&fallback) && !ruled.contains(&product) {
                found.entry(product).or_insert(fallback);
            }
        }
    }
    found.into_iter().collect()
}

pub(super) fn retention_fallback(product: i64, finish: bool) -> i64 {
    if finish { match product { 270 => 273, 273 => 0, _ => 270 } } else if product == 23 { 24 } else { 0 }
}

/// Marks one item as undeliverable, for the Items page to show.
fn fail_item(path: &Path, registry: &mut store::ItemStore, session: &mut Session, id: &str, message: &str) -> Result<(), String> {
    let item = registry.active.get_mut(id).ok_or("Delivery was removed")?;
    item.product["DeliveryError"] = json!(message);
    registry.generation = registry.generation.checked_add(1).ok_or("Inventory generation exhausted")?;
    store::atomic_save(path, registry)?;
    session.failed.insert(id.to_owned());
    Ok(())
}

/// The pending items did not arrive. A batch goes again one item at a time; a single item has failed.
fn fail_delivery(path: &Path, registry: &mut store::ItemStore, session: &mut Session, message: &str) -> Result<(), String> {
    let (request, items) = session.pending.as_ref().map(|pending| (pending.request.clone(), pending.items().to_vec())).ok_or("Missing failed delivery")?;
    match items.as_slice() {
        [id] => fail_item(path, registry, session, id, message)?,
        _ => {
            tracing::warn!(count = items.len(), "inventory: a batch failed; sending its items one at a time: {message}");
            session.single.extend(items.iter().cloned());
        }
    }
    session.late.insert(request, items);
    session.pending = None;
    session.error = None;
    Ok(())
}

fn delivered(path: &Path, registry: &mut store::ItemStore, session: &mut Session, instances: &[String]) -> Result<(), String> {
    for instance in instances {
        let item = registry.active.get_mut(instance).filter(|item| item.scope == session.scope).ok_or("Delivery was removed")?;
        item.product["DeliveryPending"] = Value::Bool(false);
        item.product.as_object_mut().unwrap().remove("DeliveryError");
    }
    registry.generation = registry.generation.checked_add(1).ok_or("Inventory generation exhausted")?;
    store::atomic_save(path, registry)?;
    for instance in instances {
        session.delivered.insert(instance.clone());
        session.failed.remove(instance);
    }
    Ok(())
}

fn accept_late_ack(path: &Path, registry: &mut store::ItemStore, session: &mut Session, frame: &str) -> Result<(), String> {
    let Some((request, mut instances)) = session.late.iter().find(|(request, _)|
        acknowledged(frame, &session.token, &session.scope, request) == Some(true))
        .map(|(request, instances)| (request.clone(), instances.clone())) else { return Ok(()); };
    instances.retain(|id| registry.active.get(id).is_some_and(|item| item.scope == session.scope) && !registry.tombstones.contains(id));
    if !instances.is_empty() {
        delivered(path, registry, session, &instances)?;
        if session.pending.as_ref().is_some_and(|pending| !pending.items().is_empty() && pending.items().iter().all(|id| instances.contains(id))) {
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
        if session.pending.as_ref().is_some_and(|pending| pending.items().iter().any(|item| item == id)) { return Err("This delivery is still in progress".into()); }
        if old_title(&item.product) {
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
                *state = Some(Session::new(base, 0, Instant::now(), status.clone()));
            }
            return status;
        };
        let Ok(mut state) = STATE.lock() else { return Status::unavailable("Inventory session lock is unavailable"); };
        if !state.as_ref().is_some_and(|s| s.pid == game.pid && s.base == *base) {
            *state = Some(Session::new(base, game.pid, Instant::now() - Duration::from_secs(1),
                Status::unavailable("Waiting for the game's inventory inbox")));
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
        let (token, scope, batch) = heartbeat(&frame).ok_or("Invalid native inventory heartbeat")?;
        session.batch = batch;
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
            if !resync { session.reequipped = false; session.single.clear(); }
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
        let ack = read_frame(&directory.join("ack.ini")).ok();
        if let Some(frame) = &ack { accept_late_ack(registry_path, registry, session, frame)?; }
        if let Some(pending) = session.pending.as_ref() {
            if pending.items().iter().any(|id| registry.tombstones.contains(id) || registry.active.get(id).is_none_or(|item| item.scope != session.scope)) {
                session.pending = None;
                session.error = None;
                return Err("Pending delivery was removed; waiting for the next poll".into());
            }
            match ack.and_then(|frame| acknowledged(&frame, &session.token, &session.scope, &pending.request)) {
                Some(ok) => {
                    match &pending.kind {
                        Kind::Probe if ok => session.probed = true,
                        Kind::Probe => { session.error = Some("The game rejected the inventory connection probe".into()); return Ok(()); }
                        Kind::Items(items) if ok => {
                            let items = items.clone();
                            delivered(registry_path, registry, session, &items)?;
                            tracing::debug!(count = items.len(), "inventory: items delivered");
                        }
                        Kind::Items(_) => fail_delivery(registry_path, registry, session, "The game could not deliver or save this item. Retry delivery.")?,
                        Kind::Rules(products) => {
                            if !ok { tracing::warn!(?products, "The game refused save-file item display rules"); }
                            session.ruled.extend(products);
                        }
                        Kind::Reassert if ok => {},
                        Kind::Reassert => {
                            tracing::warn!("inventory: game rejected a retention re-assert; will retry next pass");
                            session.pending = None;
                            return Ok(());
                        }
                    }
                    session.pending = None; session.error = None;
                }
                None => {
                    if pending.sent.elapsed() < Duration::from_secs(20) { return Ok(()); }
                    // One bad item can hang a batch, so it is split sooner than a single item is given up.
                    let limit = if pending.items().len() > 1 { 2 } else { 3 };
                    if pending.attempts < limit {
                        write_command(base, &pending.frame)?;
                        let pending = session.pending.as_mut().unwrap();
                        pending.sent = Instant::now(); pending.attempts += 1;
                        return Ok(());
                    }
                    match &pending.kind {
                        Kind::Probe => session.error = Some("Inventory connection acknowledgement timed out".into()),
                        Kind::Items(_) => fail_delivery(registry_path, registry, session, "Delivery acknowledgement timed out. Retry delivery.")?,
                        Kind::Rules(products) => {
                            tracing::warn!(?products, "Save-file item display rules timed out");
                            session.ruled.extend(products);
                            session.pending = None;
                        }
                        Kind::Reassert => {
                            tracing::warn!("inventory: retention re-assert timed out; dropping until next pass");
                            session.pending = None;
                        }
                    }
                    return Ok(());
                }
            }
        }
        if !session.probed {
            let request = new_request();
            let frame = command_frame(&session.token, &session.scope, &request, session.batch, &[], &[])?;
            return send(base, session, Kind::Probe, request, frame);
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
        let mut order: Vec<String> = registry.active.iter().filter(|(id, item)| waiting(id, item)).map(|(id, _)| id.clone()).collect();
        order.sort_by_key(|id| !needed.contains(&id.to_ascii_lowercase()));
        if let Some(id) = order.first() {
            if old_title(&registry.active[id].product) {
                return fail_item(registry_path, registry, session, id, "Old title spawn used a decal product. Remove it and spawn the title again.");
            }
            let request = new_request();
            return match next_items(session, &registry.active, &order, &request) {
                Ok((items, frame)) => send(base, session, Kind::Items(items), request, frame),
                Err(error) => fail_item(registry_path, registry, session, id, &error),
            };
        }
        // Nothing left to deliver. Both passes below wait until the player has left the match:
        // each command rebuilds the loadout and saves the profile on the game thread.
        session.delivered_all = true;
        if IN_MATCH.load(Ordering::Acquire) {
            return Ok(());
        }
        // A re-equip that failed (say, a match started) runs again.
        let retry = REEQUIP_FAILED.lock().unwrap_or_else(|e| e.into_inner())
            .take_if(|failed| failed.elapsed() >= Duration::from_secs(10)).is_some();
        if retry { session.reequipped = false; }
        if !session.reequipped {
            session.reequipped = true;
            reequip_live(base, &session.scope, &session.token, session.resumed);
        }
        // Display rules for save-file items the game session does not have yet.
        if session.rules_idle.is_none_or(|idle| idle.elapsed() >= Duration::from_secs(5)) {
            let rules = next_rules(&directory, &session.ruled, if session.batch { MAX_RULES } else { 1 });
            if rules.is_empty() {
                session.rules_idle = Some(Instant::now());
            } else {
                session.rules_idle = None;
                let request = new_request();
                let frame = command_frame(&session.token, &session.scope, &request, session.batch, &rules, &[])?;
                return send(base, session, Kind::Rules(rules.into_iter().map(|(product, _)| product).collect()), request, frame);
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
        let mut rules = Vec::new();
        while rules.len() < if session.batch { MAX_RULES } else { 1 } && let Some(id) = session.reassert_todo.pop() {
            let Some(item) = registry.active.get(&id).filter(|item| item.scope == session.scope && !registry.tombstones.contains(&id)) else { continue };
            rules.push(product_rule(&item.product)?);
        }
        if !rules.is_empty() {
            let request = new_request();
            let frame = command_frame(&session.token, &session.scope, &request, session.batch, &rules, &[])?;
            return send(base, session, Kind::Reassert, request, frame);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, product: i64, extra: Value) -> (String, store::SyntheticItem) {
        let mut value = json!({"InstanceID": id, "ProductID": product, "SeriesID": 1, "Attributes": [{"Key": "Painted", "Value": "3"}],
            "AddedTimestamp": 1, "UpdatedTimestamp": 1, "TradeHold": -2});
        for (key, extra) in extra.as_object().unwrap() { value[key] = extra.clone(); }
        (id.to_owned(), serde_json::from_value(json!({"provenance": "Hebnix.local.synthetic", "created_at": 1, "scope": "Steam|1|0", "product": value})).unwrap())
    }
    fn session(batch: bool) -> Session {
        let mut session = Session::new(Path::new("x"), 1, Instant::now(), Status::unavailable(""));
        (session.token, session.scope, session.batch) = ("token#1".into(), "Steam|1|0".into(), batch);
        session
    }
    fn sent(frame: &str) -> (Vec<&str>, Value) {
        let fields: Vec<_> = frame.lines().collect();
        assert_eq!(fields.len(), 7);
        (fields[4..6].to_vec(), serde_json::from_str(fields[6]).unwrap())
    }

    #[test]
    fn many_items_take_few_commands() {
        let items: BTreeMap<_, _> = (0..100).map(|i| item(&format!("{i:032X}"), 1000 + i / 2, json!({}))).collect();
        let session = session(true);
        let mut waiting: Vec<String> = items.keys().cloned().collect();
        let mut commands = 0;
        while !waiting.is_empty() {
            let (ids, frame) = next_items(&session, &items, &waiting, &"a".repeat(32)).unwrap();
            assert!(frame.len() <= MAX_FRAME);
            assert_eq!(ids, waiting[..ids.len()], "items keep their order");
            let ([count, rules], body) = (<[&str; 2]>::try_from(sent(&frame).0).unwrap(), sent(&frame).1);
            assert_eq!(body["ProductData"].as_array().unwrap().len(), ids.len());
            let products: BTreeSet<_> = ids.iter().map(|id| items[id].product["ProductID"].as_i64().unwrap()).collect();
            assert_eq!(count.parse::<usize>().unwrap(), products.len(), "one rule per product");
            assert_eq!(rules.len(), products.len() * 2 * crate::live_cosmetics::RULE_DIGITS);
            waiting.drain(..ids.len());
            commands += 1;
        }
        assert!(commands <= 5, "{commands} commands for 100 items");
    }

    #[test]
    fn some_items_go_alone() {
        let items: BTreeMap<_, _> = [item("A", 10, json!({})), item("B", 11, json!({"DeliveryPending": true})), item("C", 12, json!({})),
            item("D", 13, json!({})), item("E", 0, json!({})), item("F", 14, json!({}))].into();
        let order = |ids: &str| ids.chars().map(String::from).collect::<Vec<_>>();
        let next = |session: &Session, ids: &str| next_items(session, &items, &order(ids), "r").map(|(ids, _)| ids.concat());
        let mut session = session(true);
        // B shows a popup, and E is broken: neither holds the others back.
        assert_eq!(next(&session, "ABCDEF").unwrap(), "ACDF");
        assert_eq!(next(&session, "BCD").unwrap(), "B");
        assert!(next(&session, "EF").is_err());
        // After a failed batch its items go one at a time, and new ones still go together.
        session.single.extend(order("AC"));
        assert_eq!(next(&session, "ACDF").unwrap(), "A");
        assert_eq!(next(&session, "DACF").unwrap(), "DF");
        // The older hook takes one item, in the older format.
        session.batch = false;
        let (ids, frame) = next_items(&session, &items, &order("DF"), "r").unwrap();
        assert_eq!((ids.concat().as_str(), sent(&frame).0), ("D", vec!["13", "0"]));
    }

    #[test]
    fn a_failed_batch_is_split_and_a_late_answer_still_counts() {
        let base = std::env::temp_dir().join(format!("hbx-delivery-{:032x}", rand::random::<u128>()));
        fs::create_dir_all(&base).unwrap();
        let path = base.join("items.json");
        let mut registry = store::ItemStore::default();
        registry.active = [item("A", 10, json!({})), item("B", 11, json!({}))].into();
        let mut session = session(true);
        let both = vec!["A".to_owned(), "B".to_owned()];
        let pending = |items: &[String], request: &str| Some(Pending { kind: Kind::Items(items.to_vec()), request: request.into(), sent: Instant::now(), attempts: 1, frame: String::new() });

        session.pending = pending(&both, "one");
        fail_delivery(&path, &mut registry, &mut session, "no").unwrap();
        assert!(session.pending.is_none() && session.failed.is_empty() && session.single.len() == 2);
        assert!(registry.active.values().all(|item| item.product.get("DeliveryError").is_none()));

        session.pending = pending(&both[..1], "two");
        fail_delivery(&path, &mut registry, &mut session, "no").unwrap();
        assert_eq!(registry.active["A"].product["DeliveryError"], "no");
        assert!(session.failed.contains("A") && !session.failed.contains("B"));

        session.pending = pending(&both[1..], "three");
        accept_late_ack(&path, &mut registry, &mut session, "HBXI2\ntoken#1\nSteam|1|0\none\nOK\n").unwrap();
        assert!(session.pending.is_none() && session.failed.is_empty() && session.delivered.len() == 2);
        assert!(registry.active["A"].product.get("DeliveryError").is_none());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn both_hook_versions_are_recognised() {
        assert_eq!(heartbeat("HBXI2\nt\nSteam|76561198000000000|0\nREADY\n").map(|h| h.2), Some(false));
        assert_eq!(heartbeat("HBXI2\nt\nSteam|76561198000000000|0\nREADY BATCH\n").map(|h| h.2), Some(true));
        assert_eq!(heartbeat("HBXI2\nt\nSteam|76561198000000000|0\nBUSY\n"), None);
    }
}
