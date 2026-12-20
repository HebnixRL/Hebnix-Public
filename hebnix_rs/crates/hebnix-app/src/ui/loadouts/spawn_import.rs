//! BakkesMod import that gives you the code's items instead of swapping them:
//! owned items are reused, the rest are spawned, and the new preset is equipped.
//! It all happens in the running game: a preset written to the save before the game
//! has the spawned items loses them at login, when the game checks presets.
use super::*;
use super::web::{SLOTS, category};
use crate::item_cleanup::delivery::live_loadout;
use crate::spoofer::SpooferManager;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How one team's slot gets the code's item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum Source {
    /// An instance this account owns.
    Owned(u64, u64),
    /// A stock engine sound, equipped by product ID.
    Stock,
    Spawn,
    Skip(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Slot {
    team: usize,
    slot: u8,
    product: i32,
    paint: u8,
    label: String,
    source: Source,
}

pub(super) type SpawnKey = String;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SpawnPlan {
    name: String,
    slots: Vec<Slot>,
    /// Shown per team only when the code has its own orange items.
    teams: bool,
    colours: Option<([u8; 3], [u8; 3])>,
}

/// What each slot of the code becomes. `owned` is `(product, upper, lower, paint)`.
pub(super) fn plan_slots(
    code: &bakkes_code::Code,
    owned: &[(i32, u64, u64, i64)],
    name_of: impl Fn(SwapCategory, i64) -> Option<String>,
    fits_body: impl Fn(i64, i64) -> bool,
    stock_engines: &HashSet<i64>,
) -> Vec<Slot> {
    let teams = [&code.blue, code.orange.as_ref().unwrap_or(&code.blue)];
    // One car for both teams: the game resets a preset whose bodies differ.
    let body = code.blue.items.iter().find(|item| item.slot == 0).map_or(0, |item| i32::from(item.product_id));
    let mut slots = Vec::new();
    for (team, code_team) in teams.into_iter().enumerate() {
        // The orange car is the blue one, written to both teams.
        for item in code_team.items.iter().filter(|item| team == 0 || item.slot != 0) {
            let product = if item.slot == 0 { body } else { i32::from(item.product_id) };
            // Item paints go up to 18; anything above is not a paint the game knows.
            let paint = if item.paint <= 18 { item.paint } else { 0 };
            let category = category(item.slot).filter(|_| SLOTS.contains(&item.slot));
            let label = category.and_then(|category| name_of(category, i64::from(product)));
            let source = match (category, &label) {
                (None, _) => Source::Skip(t("loadouts-bakkes-skip-unequippable")),
                (Some(_), None) => Source::Skip(t("loadouts-bakkes-skip-unknown")),
                (Some(SwapCategory::Skins), _) if !fits_body(i64::from(product), i64::from(body)) => Source::Skip(t("loadouts-bakkes-skip-body")),
                (Some(SwapCategory::Engines), _) if stock_engines.contains(&i64::from(product)) => Source::Stock,
                _ => owned.iter().find(|item| item.0 == product && item.3 == i64::from(paint))
                    .map_or(Source::Spawn, |item| Source::Owned(item.1, item.2)),
            };
            let mut label = label.unwrap_or_else(|| format!("#{product}"));
            if paint > 0 { label.push_str(&format!(" ({})", crate::patcher::painted_swap::factory_paint_label(i64::from(paint)))); }
            slots.push(Slot { team, slot: item.slot, product, paint, label, source });
        }
    }
    slots
}

pub(super) fn build_spawn_plan(
    save: &Path,
    code: &bakkes_code::Code,
    swapper: &SwapperState,
    names: &[String],
    name: SpawnKey,
) -> Result<SpawnPlan, String> {
    let mut owned = loadout_owned_instances(save)?;
    // Items spawned into a running game aren't in the save file yet; the game gets them all again at login.
    for spawned in crate::item_cleanup::spawned_loadout_instances(save) {
        if !owned.iter().any(|item| (item.1, item.2) == (spawned.1, spawned.2)) { owned.push(spawned); }
    }
    let slots = plan_slots(code, &owned, |category, id| swapper.product_name(category, id),
        |decal, body| swapper.loadout_item_compatible(SwapCategory::Skins, decal, body),
        swapper.owned_engine_audio_ids());
    if slots.iter().all(|slot| matches!(slot.source, Source::Skip(_))) {
        return Err(t("loadouts-bakkes-nothing-to-equip"));
    }
    if names.iter().any(|taken| taken.eq_ignore_ascii_case(&name)) {
        return Err(t("loadouts-bakkes-name-taken"));
    }
    Ok(SpawnPlan { name, slots, teams: code.orange.is_some(), colours: code.blue.colors })
}

impl SpawnPlan {
    /// Without orange items the orange team repeats the blue one, so it isn't listed.
    fn listed(&self) -> impl Iterator<Item = &Slot> {
        self.slots.iter().filter(|slot| self.teams || slot.team == 0)
    }

    pub(super) fn preview(&self) -> Value {
        let rows: Vec<_> = self.listed().map(|slot| {
            let mut name = slot_name(slot.slot);
            if self.teams {
                name = format!("{} · {name}", t(if slot.team == 0 { "loadouts-team-blue" } else { "loadouts-team-orange" }));
            }
            let status = match &slot.source {
                Source::Owned(..) => t("loadouts-bakkes-owned"),
                Source::Stock => t("loadouts-bakkes-stock"),
                Source::Spawn => t("loadouts-bakkes-spawn"),
                Source::Skip(reason) => reason.clone(),
            };
            json!([name, slot.label, status])
        }).collect();
        let mut note = t("loadouts-bakkes-spawn-note");
        if self.colours.is_some() {
            note.push(' ');
            note.push_str(&t("loadouts-bakkes-spawn-colours"));
        }
        json!({ "rows": rows, "name": self.name, "note": note, "columns": [
            t("loadouts-bakkes-col-slot"), t("loadouts-bakkes-col-item"), t("loadouts-bakkes-col-status")] })
    }
}

fn instance(id: &str) -> Result<(u64, u64), String> {
    let parse = |part: Option<&str>| part.and_then(|part| u64::from_str_radix(part, 16).ok()).ok_or("Invalid spawned item instance");
    Ok((parse(id.get(..16))?, parse(id.get(16..))?))
}

/// Waits for the game to receive spawned items; it takes them one at a time.
fn wait_for_delivery(spoofer: &SpooferManager, ids: &[String]) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(20 + 10 * ids.len() as u64);
    loop {
        let items = spoofer.spawned_items()?;
        let mut waiting = false;
        for id in ids {
            let item = items.iter().find(|item| item["id"] == id.as_str()).ok_or("A spawned item was removed before it arrived.")?;
            if let Some(error) = item["delivery_error"].as_str() {
                return Err(format!("{} couldn't be delivered: {error}", item["label"].as_str().unwrap_or("An item")));
            }
            waiting |= item["pending"].as_bool() == Some(true);
        }
        if !waiting { return Ok(()); }
        if Instant::now() > deadline {
            return Err("Rocket League hasn't received the spawned items yet. They stay in Active Spawned; import the code again once they arrive.".into());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Waits for Rocket League's live connection for this account, with its item inbox
/// ready and every earlier spawned item given back after login.
fn wait_for_game(save: &Path, spoofer: &SpooferManager, name: &str, cancel: &AtomicBool) -> Result<(), String> {
    let ready = || {
        let status = spoofer.native_inventory_status();
        live_loadout::available(save) && status.ready && crate::item_cleanup::delivery::session_has_items(&status.scope)
    };
    while !ready() {
        if cancel.load(Ordering::Acquire) { return Err(t_args("loadouts-bakkes-cancelled", &[("name", name.into())])); }
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(())
}

/// Spawns what the plan needs, waits for the game to have every item, then makes
/// the preset in game and equips it. Runs off the UI thread.
fn run(save: &Path, cooked: &Path, plan: &SpawnPlan, spoofer: &SpooferManager, cancel: &AtomicBool, waiting: &AtomicBool) -> Result<String, String> {
    tracing::info!(preset = %plan.name, slots = plan.slots.len(), "loadouts: BakkesMod import waiting for the game");
    wait_for_game(save, spoofer, &plan.name, cancel)?;
    // From here it can't be cancelled, and a Hebnix restart doesn't run it again.
    waiting.store(false, Ordering::Release);
    forget_queue();
    tracing::info!(preset = %plan.name, "loadouts: BakkesMod import running in game");
    let mut spawned: Vec<((i32, u8), String)> = Vec::new();
    for slot in plan.slots.iter().filter(|slot| slot.source == Source::Spawn) {
        if spawned.iter().any(|(key, _)| *key == (slot.product, slot.paint)) { continue; }
        let id = spoofer.spawn_quiet_item(save, slot.product, slot.paint, &slot.label, matches!(slot.slot, 7 | 12))
            .map_err(|error| t_args("loadouts-bakkes-spawn-failed", &[("item", slot.label.as_str().into()), ("error", error.into())]))?;
        spawned.push(((slot.product, slot.paint), id));
    }
    wait_for_delivery(spoofer, &spawned.iter().map(|(_, id)| id.clone()).collect::<Vec<_>>())?;
    // A blank preset: the game makes it as a copy of the equipped one, so the
    // slots the code leaves out keep that preset's required items and colours.
    let mut preset = loadout_code::Preset { name: plan.name.clone(), ..Default::default() };
    for slot in &plan.slots {
        let index = match &slot.source {
            Source::Skip(_) => continue,
            Source::Stock => None,
            Source::Owned(upper, lower) => Some((*upper, *lower)),
            Source::Spawn => Some(instance(&spawned.iter().find(|(key, _)| *key == (slot.product, slot.paint)).ok_or("Missing spawned item")?.1)?),
        }.map(|(upper, lower)| {
            let item = loadout_code::Item { product_id: slot.product, instance_upper: upper, instance_lower: lower, ..Default::default() };
            preset.items.iter().position(|saved| *saved == item).unwrap_or_else(|| { preset.items.push(item); preset.items.len() - 1 })
        });
        let teams = if slot.slot == 0 { vec![0, 1] } else { vec![slot.team] };
        for team in teams {
            preset.teams[team].products[slot.slot as usize] = slot.product;
            preset.teams[team].items[slot.slot as usize] = index;
        }
    }
    // Items remembered for a deleted preset of this name are not this preset's.
    if let Err(error) = crate::item_cleanup::forget_preset(save, &plan.name) {
        tracing::warn!("loadouts: could not forget an old preset's items: {error}");
    }
    let skipped = live_loadout::import_and_select(save, &preset)?;
    let owned = plan.listed().filter(|slot| matches!(slot.source, Source::Owned(..) | Source::Stock)).count();
    let mut message = t_args("loadouts-bakkes-spawned", &[("name", plan.name.as_str().into()),
        ("owned", owned.to_string().into()), ("spawned", spawned.len().to_string().into())]);
    if !skipped.is_empty() {
        let items: Vec<&str> = skipped.iter().filter_map(|(team, slot)| plan.slots.iter()
            .find(|planned| usize::from(planned.slot) == *slot && (planned.slot == 0 || usize::from(planned.team) == *team))
            .map(|planned| planned.label.as_str())).collect();
        message.push(' ');
        message.push_str(&t_args("loadouts-bakkes-rejected", &[("items", items.join(", ").into())]));
    }
    // The colours follow the preset: on while it is equipped, off for presets without any.
    if let Err(error) = crate::patcher::live_cosmetics::set_preset_colours(cooked, &plan.name, plan.colours) {
        message.push(' ');
        message.push_str(&t_args("loadouts-bakkes-colours-failed", &[("error", error.into())]));
    }
    tracing::info!(preset = %plan.name, skipped = skipped.len(), "loadouts: BakkesMod import finished");
    Ok(message)
}

/// A spawning import in progress. Until the game is ready it waits, and can be cancelled.
pub(super) struct ImportJob {
    pub(super) result: Receiver<Result<String, String>>,
    pub(super) name: String,
    cancel: Arc<AtomicBool>,
    waiting: Arc<AtomicBool>,
}
impl ImportJob {
    pub(super) fn waiting(&self) -> bool { self.waiting.load(Ordering::Acquire) }
    pub(super) fn cancel(&self) { self.cancel.store(true, Ordering::Release); }
}

/// An import waiting for the game, kept on disk so it survives Hebnix restarting.
#[derive(Serialize, Deserialize)]
struct Queued { save: PathBuf, cooked: PathBuf, plan: SpawnPlan }
fn queue_path() -> PathBuf { crate::config::base_dir().join("state/live-cosmetics/queued-import.json") }
fn forget_queue() { let _ = std::fs::remove_file(queue_path()); }

/// Starts the import on a worker thread; its result is the panel's message.
pub(super) fn start(save: PathBuf, cooked: PathBuf, plan: SpawnPlan, spoofer: Arc<SpooferManager>, ctx: egui::Context) -> ImportJob {
    let queued = Queued { save, cooked, plan };
    let path = queue_path();
    let written = path.parent().map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, serde_json::to_vec(&queued).unwrap_or_default()));
    if let Err(error) = written {
        crate::toast::console(format!("[Loadouts] The import won't survive Hebnix closing: {error}"));
    }
    launch(queued, spoofer, ctx)
}

/// Picks up an import that was still waiting for the game when Hebnix last closed.
pub(super) fn resume(spoofer: Arc<SpooferManager>, ctx: egui::Context) -> Option<ImportJob> {
    let bytes = std::fs::read(queue_path()).ok()?;
    match serde_json::from_slice::<Queued>(&bytes) {
        Ok(queued) => Some(launch(queued, spoofer, ctx)),
        Err(error) => {
            crate::toast::console(format!("[Loadouts] Dropped a queued import Hebnix couldn't read: {error}"));
            forget_queue();
            None
        }
    }
}

fn launch(queued: Queued, spoofer: Arc<SpooferManager>, ctx: egui::Context) -> ImportJob {
    let (send, receive) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let waiting = Arc::new(AtomicBool::new(true));
    let name = queued.plan.name.clone();
    let (stop, wait) = (cancel.clone(), waiting.clone());
    std::thread::spawn(move || {
        let result = run(&queued.save, &queued.cooked, &queued.plan, &spoofer, &stop, &wait);
        forget_queue();
        match &result {
            Ok(message) => crate::toast::console(format!("[Loadouts] {message}")),
            Err(error) if stop.load(Ordering::Acquire) => crate::toast::console(format!("[Loadouts] {error}")),
            Err(error) => crate::toast::console(format!("[Loadouts] BakkesMod import \"{}\": {error}", queued.plan.name)),
        }
        let _ = send.send(result);
        ctx.request_repaint();
    });
    ImportJob { result: receive, name, cancel, waiting }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bakkes_code::{Code, Item, Team};

    fn code(orange: Option<Team>) -> Code {
        let item = |slot, product_id, paint| Item { slot, product_id, paint };
        Code { version: 4, orange, blue: Team {
            items: vec![item(0, 23, 0), item(2, 100, 1), item(1, 200, 0), item(13, 300, 0), item(18, 400, 0), item(3, 500, 40)],
            ..Team::default() } }
    }

    fn plan(code: &Code, owned: &[(i32, u64, u64, i64)]) -> Vec<Slot> {
        plan_slots(code, owned, |_, id| (id != 999).then(|| format!("item {id}")), |decal, _| decal != 200, &HashSet::from([300]))
    }

    #[test]
    fn reuses_owned_items_and_spawns_the_rest() {
        let slots = plan(&code(None), &[(23, 1, 2, 0), (100, 3, 4, 0), (100, 5, 6, 1)]);
        let blue: Vec<_> = slots.iter().filter(|slot| slot.team == 0).map(|slot| (slot.slot, slot.source.clone(), slot.paint)).collect();
        assert_eq!(blue[0], (0, Source::Owned(1, 2), 0));
        // The owned unpainted copy isn't the code's painted one.
        assert_eq!(blue[1], (2, Source::Owned(5, 6), 1));
        assert!(matches!(blue[2].1, Source::Skip(_)), "decal that doesn't fit the car");
        assert_eq!(blue[3].1, Source::Stock);
        assert!(matches!(blue[4].1, Source::Skip(_)), "anthems aren't preset slots");
        assert_eq!((blue[5].1.clone(), blue[5].2), (Source::Spawn, 0), "unknown paint is dropped");
        // Without orange items, orange gets the blue ones, all but the shared body.
        assert_eq!(slots.len(), 11);
    }

    #[test]
    fn orange_items_share_the_blue_car() {
        let orange = Team { items: vec![Item { slot: 0, product_id: 999, paint: 0 }, Item { slot: 2, product_id: 101, paint: 0 }], ..Team::default() };
        let slots = plan(&code(Some(orange)), &[]);
        let orange: Vec<_> = slots.iter().filter(|slot| slot.team == 1).collect();
        assert_eq!(orange.len(), 1, "the orange body is the blue one");
        assert_eq!((orange[0].product, orange[0].source.clone()), (101, Source::Spawn));
    }
}
