//! Loadout edits while Rocket League is running. The Live Cosmetics hook runs
//! one command at a time with the game's own preset functions and saves through
//! the game's save manager; see `live_cosmetics/loadouts.rs` for the format.
use super::*;
use hebnix_sdk::save_file::loadout_code::{Preset, SLOTS};
use hebnix_sdk::save_file::loadout_edit::Edit;

const MAGIC: &str = crate::live_cosmetics::LOADOUT_MAGIC;
/// The hook runs on the inventory poll, every half second in the menus.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_NAME: usize = 64;

/// One change the game can make itself.
#[derive(Clone, Debug, PartialEq)]
pub enum LiveEdit {
    Rename { position: usize, name: String },
    Delete { position: usize },
    Create { name: String },
    Select { position: usize },
    Equip { position: usize, team: usize, slot: usize, upper: u64, lower: u64 },
    /// Many EQUIPs at once: (team, slot, upper, lower) of each.
    EquipSet { position: usize, changes: Vec<(usize, usize, u64, u64)> },
    Paint { position: usize, team: usize, field: PaintField, value: i64 },
}
/// Slots per EQUIPSET, so the command stays inside its 2048 characters. A preset has fewer.
const MAX_SET: usize = 40;
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PaintField { TeamColor, CustomColor }
impl PaintField {
    fn name(self) -> &'static str {
        match self { Self::TeamColor => "TeamColorID", Self::CustomColor => "CustomColorID" }
    }
}
/// The body is one car for both teams; the game equips it on both.
pub const BODY_SLOT: usize = 0;
/// Slots the garage can leave empty: decal, antenna, topper, both finishes, engine audio.
const OPTIONAL_SLOTS: [usize; 6] = [1, 4, 5, 7, 12, 13];
/// The slots a new preset gets, body first so the decal fits it.
const PRESET_SLOTS: [usize; 11] = [0, 1, 2, 3, 4, 5, 7, 12, 13, 14, 15];

fn directory(base: &Path) -> PathBuf { base.join("state/live-cosmetics/loadouts") }

/// The game session's header, from the inventory heartbeat. None while the
/// game has no live connection, so edits fall back to the closed-game editor.
fn session(base: &Path) -> Option<(String, String)> {
    let path = folder(base).join("heartbeat.ini");
    let age = fs::metadata(&path).and_then(|m| m.modified()).ok()?.elapsed().ok()?;
    if age > HEARTBEAT_TIMEOUT { return None; }
    let frame = read_frame(&path).ok()?;
    heartbeat(&frame).map(|(token, scope, _)| (token.to_owned(), scope.to_owned()))
}

/// The account a save belongs to is its file name, without the rotation suffix.
fn same_account(save: &Path, scope: &str) -> bool {
    let Some(stem) = save.file_stem().and_then(|s| s.to_str()) else { return false };
    let stem = stem.split_once('_').map_or(stem, |(id, _)| id);
    scope.split('|').nth(1).is_some_and(|id| id.eq_ignore_ascii_case(stem))
}

/// Whether edits to `save` can be made in the running game now.
pub fn available(save: &Path) -> bool {
    session(&crate::config::base_dir()).is_some_and(|(_, scope)| same_account(save, &scope))
}

/// The live commands that make `edit`, in order.
pub fn plan(edit: &Edit) -> Result<Vec<LiveEdit>, String> {
    let mut out = Vec::new();
    let equips = |out: &mut Vec<LiveEdit>, position: usize, changes: &[(usize, usize, u64, u64)]| {
        for &(team, slot, upper, lower) in changes {
            // One command sets the body on both teams.
            if slot == BODY_SLOT && out.iter().any(|e| matches!(e, LiveEdit::Equip { slot: BODY_SLOT, .. })) { continue; }
            out.push(LiveEdit::Equip { position, team, slot, upper, lower });
        }
    };
    match edit {
        Edit::Rename { position, name } => out.push(LiveEdit::Rename { position: *position, name: name.clone() }),
        Edit::Delete { position } => out.push(LiveEdit::Delete { position: *position }),
        Edit::Equip { position, changes } => equips(&mut out, *position, changes),
        // Finishes are equipped by instance in slots 7 and 12; this edit only has product IDs.
        Edit::Finishes { .. } => return Err(crate::i18n::t("loadouts-close-game")),
        Edit::Update { position, name, changes, colours, stock_engines, expected } => {
            if stock_engines.iter().any(Option::is_some) {
                return Err("Stock engine sounds can only be changed with Rocket League closed.".into());
            }
            if *name != expected.name { out.push(LiveEdit::Rename { position: *position, name: name.clone() }); }
            equips(&mut out, *position, changes);
            for (team, [primary, accent]) in colours.iter().enumerate() {
                let before = &expected.teams[team];
                if *primary != before.team_color {
                    out.push(LiveEdit::Paint { position: *position, team, field: PaintField::TeamColor, value: i64::from(*primary) });
                }
                if *accent != before.custom_color {
                    out.push(LiveEdit::Paint { position: *position, team, field: PaintField::CustomColor, value: i64::from(*accent) });
                }
            }
        }
        Edit::Move { .. } | Edit::Import(_) | Edit::AddItems(_) | Edit::AddMissing(_) => {
            return Err(crate::i18n::t("loadouts-close-game"));
        }
    }
    Ok(out)
}

fn fields(edit: &LiveEdit) -> Result<[String; 5], String> {
    let name_ok = |name: &str| !name.trim().is_empty() && name.chars().count() <= MAX_NAME && !name.chars().any(char::is_control);
    let team_slot = |team: usize, slot: usize| team < 2 && slot < SLOTS;
    let s = |value: &dyn std::fmt::Display| value.to_string();
    let equips = |team: usize, slot: usize, upper: u64, lower: u64| team_slot(team, slot) && (upper != 0 || lower != 0 || OPTIONAL_SLOTS.contains(&slot));
    Ok(match edit {
        LiveEdit::Rename { position, name } if name_ok(name) => ["RENAME".into(), s(position), name.clone(), "-".into(), "-".into()],
        LiveEdit::Delete { position } => ["DELETE".into(), s(position), "-".into(), "-".into(), "-".into()],
        LiveEdit::Create { name } if name_ok(name) => ["CREATE".into(), name.clone(), "-".into(), "-".into(), "-".into()],
        LiveEdit::Select { position } => ["SELECT".into(), s(position), "-".into(), "-".into(), "-".into()],
        LiveEdit::Equip { position, team, slot, upper, lower } if equips(*team, *slot, *upper, *lower) =>
            ["EQUIP".into(), s(position), s(team), s(slot), format!("{upper:016X}{lower:016X}")],
        LiveEdit::EquipSet { position, changes } if (1..=MAX_SET).contains(&changes.len()) && changes.iter().all(|&(team, slot, upper, lower)| equips(team, slot, upper, lower)) => {
            let list: String = changes.iter().map(|(team, slot, upper, lower)| format!("{team}{slot:02}{upper:016X}{lower:016X}")).collect();
            debug_assert_eq!(list.len(), changes.len() * crate::live_cosmetics::LOADOUT_ENTRY);
            ["EQUIPSET".into(), s(position), s(&changes.len()), list, "-".into()]
        }
        LiveEdit::Paint { position, team, field, value } if *team < 2 && (0..256).contains(value) =>
            ["PAINT".into(), s(position), s(team), field.name().into(), s(value)],
        LiveEdit::Rename { .. } | LiveEdit::Create { .. } => return Err("Enter a preset name between 1 and 64 characters.".into()),
        _ => return Err("Invalid loadout change.".into()),
    })
}

fn publish(path: &Path, frame: &str) -> Result<(), String> {
    let staged = path.with_file_name(format!("command-{:032x}.pending", rand::random::<u128>()));
    let result = fs::write(&staged, frame).map_err(|e| e.to_string()).and_then(|_| store::replace(&staged, path));
    let _ = fs::remove_file(staged);
    result.map_err(|error| format!("Cannot send the loadout change to the game: {error}"))
}
fn remove(path: &Path) {
    if let Err(error) = fs::remove_file(path) && error.kind() != std::io::ErrorKind::NotFound {
        tracing::warn!("Cannot remove {}: {error}", path.display());
    }
}

/// The commands that make a new preset at `position` look like `preset`: it
/// starts as a copy of the equipped preset, so every slot is set.
fn fill(position: usize, preset: &Preset) -> Result<Vec<LiveEdit>, String> {
    let [blue, orange] = &preset.teams;
    if blue.products[BODY_SLOT] != orange.products[BODY_SLOT] {
        return Err("Both teams of a preset must use the same car.".into());
    }
    let mut out = Vec::new();
    for slot in PRESET_SLOTS {
        for (team, paint) in preset.teams.iter().enumerate() {
            if slot == BODY_SLOT && team == 1 { continue; }
            let product = paint.products[slot];
            let (upper, lower) = match paint.items[slot].and_then(|index| preset.items.get(index)) {
                Some(item) => (item.instance_upper, item.instance_lower),
                None if product == 0 && OPTIONAL_SLOTS.contains(&slot) => (0, 0),
                // A required slot left as it is keeps the copied item.
                None if product == 0 => continue,
                // A default item, which the game equips as `0:product`.
                None => (0, u64::try_from(product).map_err(|_| "Invalid item in the preset.")?),
            };
            out.push(LiveEdit::Equip { position, team, slot, upper, lower });
        }
    }
    for (team, paint) in preset.teams.iter().enumerate() {
        out.push(LiveEdit::Paint { position, team, field: PaintField::TeamColor, value: i64::from(paint.team_color) });
        out.push(LiveEdit::Paint { position, team, field: PaintField::CustomColor, value: i64::from(paint.custom_color) });
    }
    Ok(out)
}

/// The preset equipped in the running game, as the hook last reported it this session.
pub fn equipped_preset() -> Option<String> { reported("equipped.ini") }
/// The ID of the title equipped in the running game, reported the same way.
pub fn equipped_title() -> Option<String> { reported("title.ini").filter(|id| !id.is_empty() && id != "None") }
fn reported(file: &str) -> Option<String> {
    let base = crate::config::base_dir();
    let (token, scope) = session(&base)?;
    let frame = read_frame(&directory(&base).join(file)).ok()?;
    let name = frame.strip_prefix(&format!("{MAGIC}\n{token}\n{scope}\n"))?;
    Some(name.strip_suffix('\n').unwrap_or(name).to_owned())
}

pub const REJECTED: &str = "Rocket League wouldn't equip that item. It may not be usable in this slot or on this car.";

const FAILED: &str = "Rocket League couldn't make that change. Reopen the editor and try again.";

/// Neighbouring equips on one preset as one command each, so the game saves and rebuilds the car once.
fn grouped(steps: Vec<LiveEdit>) -> Vec<LiveEdit> {
    let mut out: Vec<LiveEdit> = Vec::new();
    for step in steps {
        let LiveEdit::Equip { position, team, slot, upper, lower } = step else { out.push(step); continue };
        match out.last_mut() {
            Some(LiveEdit::EquipSet { position: last, changes }) if *last == position && changes.len() < MAX_SET => changes.push((team, slot, upper, lower)),
            _ => out.push(LiveEdit::EquipSet { position, changes: vec![(team, slot, upper, lower)] }),
        }
    }
    out
}

/// Runs `steps` in order, equips together. When the game refuses a set, or has a hook
/// without sets, its slots go one at a time, so the good ones are still equipped.
/// Returns the (team, slot) of each item the game rejected.
fn run_all(steps: Vec<LiveEdit>, mut run: impl FnMut(&LiveEdit) -> Result<Option<usize>, String>) -> Result<Vec<(usize, usize)>, String> {
    let mut rejected = Vec::new();
    for step in grouped(steps) {
        let LiveEdit::EquipSet { position, changes } = &step else { run(&step)?; continue };
        let single = |&(team, slot, upper, lower): &(usize, usize, u64, u64)| LiveEdit::Equip { position: *position, team, slot, upper, lower };
        if changes.len() > 1 {
            match run(&step) {
                Ok(_) => continue,
                Err(error) if error == REJECTED || error == FAILED => tracing::info!(position, count = changes.len(), "loadouts: equipping one slot at a time: {error}"),
                Err(error) => return Err(error),
            }
        }
        for change in changes {
            match run(&single(change)) {
                Err(error) if error == REJECTED => {
                    tracing::warn!(position, team = change.0, slot = change.1, instance = %format!("{:016x}{:016x}", change.2, change.3), "loadouts: the game rejected an item");
                    rejected.push((change.0, change.1));
                }
                result => { result?; }
            }
        }
    }
    Ok(rejected)
}

/// Runs one command and waits for the game's answer: for CREATE, the new preset's index.
fn run(base: &Path, token: &str, scope: &str, edit: &LiveEdit) -> Result<Option<usize>, String> {
    // One command channel: an import and the login re-equip can run at once.
    static CHANNEL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _channel = CHANNEL.lock().unwrap_or_else(|e| e.into_inner());
    let [operation, a, b, c, d] = fields(edit)?;
    let request = format!("{:032x}", rand::random::<u128>());
    let header = format!("{MAGIC}\n{token}\n{scope}\n");
    let frame = format!("{header}{request}\n{operation}\n{a}\n{b}\n{c}\n{d}\n");
    if frame.len() >= 2048 { return Err("The loadout change is too long to send to the game.".into()); }
    let folder = directory(base);
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let (command, ack) = (folder.join("command.ini"), folder.join("ack.ini"));
    remove(&ack);
    publish(&command, &frame)?;
    let expected = format!("{header}{request}\n");
    let started = Instant::now();
    let answer = loop {
        if let Some(answer) = read_frame(&ack).ok().and_then(|frame| frame.strip_prefix(&expected).map(str::to_owned)) {
            break answer;
        }
        if started.elapsed() > ANSWER_TIMEOUT {
            remove(&command);
            return Err("Rocket League didn't answer the loadout change. Reinstall Live Cosmetics, or close the game to edit offline.".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    remove(&command);
    remove(&ack);
    // The result, then (from Live Cosmetics 112) the index CREATE made.
    let mut lines = answer.lines();
    let result = lines.next().unwrap_or_default();
    let created = lines.next().and_then(|line| line.parse().ok());
    match result {
        "OK" => Ok(created),
        "REJECTED" => Err(REJECTED.into()),
        "MATCH" => Err("Go back to Rocket League's main menu to change loadouts while the game is running.".into()),
        _ => Err(FAILED.into()),
    }
}

/// Items equipped in game while the editor is open, and what they replaced, so
/// cancelling, or Hebnix closing (the watchdog), can put the originals back.
fn journal_path(base: &Path) -> PathBuf { directory(base).join("preview.json") }

/// `owner` is the Hebnix process that made the preview.
struct Journal { owner: u32, save: PathBuf, position: usize, originals: Vec<(usize, usize, u64, u64)> }

fn read_journal(base: &Path) -> Option<Journal> {
    let value: serde_json::Value = serde_json::from_slice(&fs::read(journal_path(base)).ok()?).ok()?;
    let originals = value["originals"].as_array()?.iter().map(|entry| Some((
        usize::try_from(entry[0].as_u64()?).ok()?, usize::try_from(entry[1].as_u64()?).ok()?, entry[2].as_u64()?, entry[3].as_u64()?,
    ))).collect::<Option<Vec<_>>>()?;
    Some(Journal { owner: u32::try_from(value["owner"].as_u64()?).ok()?, save: PathBuf::from(value["save"].as_str()?), position: usize::try_from(value["position"].as_u64()?).ok()?, originals })
}

fn write_journal(base: &Path, journal: &Journal) -> Result<(), String> {
    let folder = directory(base);
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let value = serde_json::json!({ "owner": journal.owner, "save": journal.save, "position": journal.position,
        "originals": journal.originals.iter().map(|&(team, slot, upper, lower)| serde_json::json!([team, slot, upper, lower])).collect::<Vec<_>>() });
    let staged = folder.join(format!("preview-{:032x}.pending", rand::random::<u128>()));
    let result = fs::write(&staged, value.to_string()).map_err(|e| e.to_string()).and_then(|_| store::replace(&staged, &journal_path(base)));
    let _ = fs::remove_file(staged);
    result.map_err(|error| format!("Cannot record the loadout preview: {error}"))
}

/// What a team's slot holds in `preset`, as the instance that equips it again.
pub fn original(preset: &Preset, team: usize, slot: usize) -> Option<(usize, usize, u64, u64)> {
    let paint = preset.teams.get(team)?;
    let product = *paint.products.get(slot)?;
    let (upper, lower) = match paint.items[slot].and_then(|index| preset.items.get(index)) {
        Some(item) => (item.instance_upper, item.instance_lower),
        None if product == 0 && OPTIONAL_SLOTS.contains(&slot) => (0, 0),
        None if product == 0 => return None,
        None => (0, u64::try_from(product).ok()?),
    };
    Some((team, slot, upper, lower))
}

/// Equips `changes` on the preset at `position` in game, recording first what
/// each slot held (`originals`) so the preview can be undone.
pub fn preview(save: &Path, position: usize, changes: &[(usize, usize, u64, u64)], originals: &[(usize, usize, u64, u64)]) -> Result<(), String> {
    let base = crate::config::base_dir();
    let (token, scope) = session(&base).ok_or_else(|| crate::i18n::t("loadouts-close-game"))?;
    if !same_account(save, &scope) {
        return Err("Rocket League is signed in to a different account than this save.".into());
    }
    let me = std::process::id();
    let mut journal = match read_journal(&base) {
        Some(journal) if journal.owner != me => return Err("Hebnix is still putting back a loadout preview from before it restarted. Try again in a moment.".into()),
        Some(journal) if journal.save == save && journal.position == position => journal,
        // An earlier preview in this run that was never ended: undo it first.
        Some(_) => { revert_preview(|_| true)?; Journal { owner: me, save: save.to_owned(), position, originals: Vec::new() } }
        None => Journal { owner: me, save: save.to_owned(), position, originals: Vec::new() },
    };
    for &original in originals {
        // The first original of a slot is what the preset held before the editor opened.
        if !journal.originals.iter().any(|&(team, slot, ..)| (team, slot) == (original.0, original.1)) { journal.originals.push(original); }
    }
    write_journal(&base, &journal)?;
    let rejected = run_all(plan(&Edit::Equip { position, changes: changes.to_vec() })?, |step| run(&base, &token, &scope, step))?;
    if rejected.is_empty() { Ok(()) } else { Err(REJECTED.into()) }
}

/// Keeps what the preview equipped: the editor is saving it.
pub fn keep_preview() { remove(&journal_path(&crate::config::base_dir())); }

/// Puts back what the preview replaced: in game while it runs, else in the save
/// file, where the game stored the previewed items when it closed.
pub fn revert_preview(owner: impl Fn(u32) -> bool) -> Result<(), String> {
    let base = crate::config::base_dir();
    let Some(journal) = read_journal(&base).filter(|journal| owner(journal.owner)) else { return Ok(()) };
    let edit = Edit::Equip { position: journal.position, changes: journal.originals.clone() };
    if hebnix_sdk::process::is_rocket_league_running() {
        apply(&journal.save, &edit)?;
    } else {
        super::super::apply_loadout_edit(&journal.save, &edit)?;
    }
    remove(&journal_path(&base));
    Ok(())
}

/// After the Hebnix that made it exits: retries the revert while the game is in a match, and
/// once more from the save file if the game closes first. `stop` ends it when
/// a new Hebnix has started, which reverts it itself.
pub fn revert_preview_until_done(owner: impl Fn(u32) -> bool, stop: impl Fn() -> bool) {
    if !journal_path(&crate::config::base_dir()).is_file() { return; }
    for _ in 0..1800 {
        if stop() { return; }
        let running = hebnix_sdk::process::is_rocket_league_running();
        match revert_preview(&owner) {
            Ok(()) => return,
            // The game was closing as it was tried: give it a moment to write its save.
            Err(error) if !running => { tracing::warn!("Loadout preview revert: {error}"); std::thread::sleep(Duration::from_secs(2)); }
            Err(_) => std::thread::sleep(Duration::from_secs(2)),
        }
    }
}

/// Each new preset is made by the game, then filled in slot by slot. Returns its index.
/// Without `paint` it keeps the colours it copied from the equipped preset.
fn create(base: &Path, token: &str, scope: &str, preset: &Preset, paint: bool) -> Result<usize, String> {
    let created = run(base, token, scope, &LiveEdit::Create { name: preset.name.clone() })?
        .ok_or("Reinstall Live Cosmetics to create presets while Rocket League is running.")?;
    let steps = fill(created, preset)?.into_iter().filter(|step| paint || !matches!(step, LiveEdit::Paint { .. })).collect();
    if !run_all(steps, |step| run(base, token, scope, step))?.is_empty() { return Err(REJECTED.into()); }
    Ok(created)
}

/// Makes `preset` in the running game, keeping the copied colours, and equips it.
/// An item the game rejects is left out: returns the (team, slot) of each one.
pub fn import_and_select(save: &Path, preset: &Preset) -> Result<Vec<(usize, usize)>, String> {
    let base = crate::config::base_dir();
    let (token, scope) = session(&base).ok_or_else(|| crate::i18n::t("loadouts-close-game"))?;
    if !same_account(save, &scope) {
        return Err("Rocket League is signed in to a different account than this save.".into());
    }
    let position = run(&base, &token, &scope, &LiveEdit::Create { name: preset.name.clone() })?
        .ok_or("Reinstall Live Cosmetics to create presets while Rocket League is running.")?;
    let steps = fill(position, preset)?.into_iter().filter(|step| !matches!(step, LiveEdit::Paint { .. })).collect();
    let skipped = run_all(steps, |step| run(&base, &token, &scope, step))?;
    run(&base, &token, &scope, &LiveEdit::Select { position })?;
    Ok(skipped)
}

/// Makes `edit` in the running game. Commands already made stay made if a later
/// one fails, as they would in the garage.
pub fn apply(save: &Path, edit: &Edit) -> Result<(), String> {
    if apply_accepted(save, edit)?.is_empty() { Ok(()) } else { Err(REJECTED.into()) }
}

/// `apply`, but items the game rejects are left out: returns the (team, slot) of each one.
pub fn apply_accepted(save: &Path, edit: &Edit) -> Result<Vec<(usize, usize)>, String> {
    let base = crate::config::base_dir();
    let (token, scope) = session(&base).ok_or_else(|| crate::i18n::t("loadouts-close-game"))?;
    if !same_account(save, &scope) {
        return Err("Rocket League is signed in to a different account than this save.".into());
    }
    if let Edit::Import(presets) = edit {
        for preset in presets {
            create(&base, &token, &scope, preset, true)?;
        }
        return Ok(Vec::new());
    }
    run_all(plan(edit)?, |step| run(&base, &token, &scope, step))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preset(position: usize) -> Vec<LiveEdit> {
        plan(&Edit::Equip { position, changes: vec![(0, 0, 1, 1), (0, 2, 1, 2), (1, 0, 1, 1), (1, 12, 1, 3)] }).unwrap()
    }

    #[test]
    fn a_preset_is_one_command() {
        let mut sent = Vec::new();
        run_all(preset(4), |step| { sent.push(fields(step).unwrap()); Ok(None) }).unwrap();
        let entry = |team: u8, slot: &str, lower: u8| format!("{team}{slot}{:016X}{lower:016X}", 1);
        assert_eq!(sent, [["EQUIPSET".to_owned(), "4".into(), "3".into(), [entry(0, "00", 1), entry(0, "02", 2), entry(1, "12", 3)].concat(), "-".into()]]);
        // The largest set still fits the hook's command limit, with the longest header.
        let full = LiveEdit::EquipSet { position: 999, changes: vec![(1, 12, u64::MAX, u64::MAX); MAX_SET] };
        assert!(fields(&full).unwrap().iter().map(|field| field.len() + 1).sum::<usize>() + 6 + 129 + 80 + 33 < 2048);
    }

    #[test]
    fn a_refused_set_goes_slot_by_slot() {
        for answer in [REJECTED, FAILED] {
            let mut equipped = Vec::new();
            let rejected = run_all(preset(0), |step| match step {
                LiveEdit::EquipSet { .. } => Err(answer.into()),
                LiveEdit::Equip { slot: 2, .. } => Err(REJECTED.into()),
                LiveEdit::Equip { team, slot, .. } => { equipped.push((*team, *slot)); Ok(None) }
                _ => unreachable!(),
            }).unwrap();
            assert_eq!((equipped, rejected), (vec![(0, 0), (1, 12)], vec![(0, 2)]));
        }
        // A match, or no answer, is not about one item.
        let mut tries = 0;
        assert!(run_all(preset(0), |_| { tries += 1; Err("match".into()) }).is_err());
        assert_eq!(tries, 1);
    }
}
