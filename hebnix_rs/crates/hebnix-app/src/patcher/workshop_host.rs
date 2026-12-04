//! Start a Workshop map from Hebnix. The stats socket already delivers every
//! command to MatchStatsExporter_TA.ProcessSocketCommand, so a block added to
//! its end answers {"Command":"HebnixHost"}:
//!
//!     if (CommandJson == "{\"Command\":\"HebnixHost\"}") {
//!         class'FileSystem'.static.LoadFileToString("..\..\TAGame\HbxRun.txt", CommandJson);
//!         GFxData_Workshop_TA(DataStore.GetObject(...)).LoadWorkshopMap(CommandJson);
//!     }
//!
//! HbxRun.txt holds the item path of the map's LAN slot, the same text a
//! right-click in the in-game list loads, so the host travels to the slot copy
//! and the game tags come from HbxHost.txt as they do there. CommandJson, an
//! out string the command is done with, is the scratch string. The data object is
//! made when it does not exist yet, as the match history bridge does. Needs the
//! Workshop menu's renamed LoadFileToString. The block goes after the function's
//! own call, so the history bridge (which inserts at the start) is untouched.
use super::script_patch::{Script, replace_script};
use super::upk_package::UpkPackage;
use super::game_path;
use std::path::Path;

const PACKAGE: &str = "TAGame.upk";
pub(super) const COMMAND: &str = "MatchStatsExporter_TA.ProcessSocketCommand";
const WORKSHOP: &str = "GFxData_Workshop_TA";
/// The stats socket message Hebnix sends, and the file with the path to load.
pub const MESSAGE: &str = "HebnixHost";
const REQUEST: &str = "{\"Command\":\"HebnixHost\"}";
pub const RUN_FILE: &str = "HbxRun.txt";
const RUN_PATH: &str = r"..\..\TAGame\HbxRun.txt";
/// Return, Nothing, EndOfScript: how the function ends.
const END: usize = 3;
const FREEPLAY_REQUEST: &str = "{\"Command\":\"HebnixRestartFreeplayV3\"}";
const V2_FREEPLAY_REQUEST: &str = "{\"Command\":\"HebnixRestartFreeplayV2\"}";
const OLD_FREEPLAY_REQUEST: &str = "{\"Command\":\"HebnixRestartFreeplay\"}";
const FREEPLAY_FILE: &str = "HbxFreeplayRun.txt";
const FREEPLAY_ENABLED: &str = "Freeplay.enabled";
const LAN_NAME: &str = "HbxLanName.txt";
const LAN_PASSWORD: &str = "HbxLanPassword.txt";

pub(super) fn object(upk: &UpkPackage, path: &str) -> Result<i32, String> {
    upk.find_object(path).ok_or_else(|| format!("{path} was not found in {PACKAGE}"))
}

pub(super) fn field(upk: &UpkPackage, op: u8, path: &str) -> Result<Script, String> {
    let mut s = Script::new();
    s.raw(&[op]).object(object(upk, path)?);
    Ok(s)
}

/// A final-function call: the function, its arguments, end.
pub(super) fn call(upk: &UpkPackage, path: &str, args: &[Script]) -> Result<Script, String> {
    let mut s = field(upk, 0x1c, path)?;
    for arg in args {
        s.append(arg);
    }
    s.raw(&[0x16]);
    Ok(s)
}

/// Context: `target.body`, the size of the body in memory, the return property.
pub(super) fn context(upk: &UpkPackage, target: Script, body: Script, property: Option<&str>) -> Result<Script, String> {
    let size = u16::try_from(body.mem_size()).map_err(|_| "The host block's context is too long".to_string())?;
    let mut s = Script::new();
    s.raw(&[0x19, 0]).append(&target).raw(&size.to_le_bytes());
    s.object(property.map(|p| object(upk, p)).transpose()?.unwrap_or(0));
    s.raw(&[0x00]).append(&body);
    Ok(s)
}

pub(super) fn native(opcode: u8, args: &[Script]) -> Script {
    let mut s = Script::new();
    s.raw(&[opcode]);
    for arg in args {
        s.append(arg);
    }
    s.raw(&[0x16]);
    s
}

pub(super) fn string(text: &str) -> Script {
    let mut s = Script::new();
    s.raw(&[0x1f]).raw(text.as_bytes()).raw(&[0x00]);
    s
}

/// The player's data store: PrimaryPC.GetLocalPlayer() then GFxShell_TA.GetShell(..).DataStore.
pub(super) fn store(upk: &UpkPackage) -> Result<Script, String> {
    let player = context(
        upk,
        field(upk, 0x01, "MatchStatsExporter_TA.PrimaryPC")?,
        call(upk, "PlayerControllerBase_TA.GetLocalPlayer", &[])?,
        Some("PlayerControllerBase_TA.GetLocalPlayer.ReturnValue"),
    )?;
    context(
        upk,
        call(upk, "GFxShell_TA.GetShell", &[player])?,
        field(upk, 0x01, "ProjectX.GFxShell_X.DataStore")?,
        Some("ProjectX.GFxShell_X.DataStore"),
    )
}

/// GFxData_Workshop_TA(store.GetObject(class'GFxData_Workshop_TA'))
fn workshop(upk: &UpkPackage) -> Result<Script, String> {
    let get = context(
        upk,
        store(upk)?,
        call(upk, "ProjectX.GFxDataStore_X.GetObject", &[field(upk, 0x20, WORKSHOP)?, native_nothing()])?,
        Some("ProjectX.GFxDataStore_X.GetObject.ReturnValue"),
    )?;
    let mut s = field(upk, 0x2e, WORKSHOP)?;
    s.append(&get);
    Ok(s)
}

/// An omitted optional argument.
pub(super) fn native_nothing() -> Script {
    let mut s = Script::new();
    s.raw(&[0x48]);
    s
}

pub(super) fn jump(target: usize, condition: &Script) -> Result<Script, String> {
    let target = u16::try_from(target).map_err(|_| "The host block's jump is past the script limit".to_string())?;
    let mut s = Script::new();
    s.raw(&[0x07]).raw(&target.to_le_bytes()).append(condition);
    Ok(s)
}

/// The block, its jump targets counted from the start of the function: `base`
/// is where it starts, in memory form.
fn block(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    block_with(upk, base, false)
}

/// `legacy` is the first block, which loaded the path into CommandJson. That
/// parameter is a const out string the native still owns, so writing it
/// corrupted the heap and crashed the game. Kept so remove() still finds it.
fn block_with(upk: &UpkPackage, base: usize, legacy: bool) -> Result<Script, String> {
    let command = field(upk, 0x2b, &format!("{COMMAND}.CommandJson"))?;
    // The Workshop menu already uses ItemRemoved as its file-read scratch string.
    let scratch = if legacy { command.clone() } else { scratch(upk)? };
    let load_file = upk
        .names
        .iter()
        .position(|n| matches!(n.as_str(), "LoadFileToString" | "TransformedLeftX"))
        .map(|i| [(i as i32).to_le_bytes(), [0; 4]].concat())
        .ok_or("The Workshop menu is not enabled: LoadFileToString is missing")?;
    let file_system = object(upk, "Core.FileSystem")?;

    let request = native(204, &[command.clone(), string(REQUEST)]);
    let is_none = native(207, &[workshop(upk)?, Script::from_parts(vec![0x2a], 0)]);
    let create = context(
        upk,
        store(upk)?,
        call(upk, "ProjectX.GFxDataStore_X.CreateObject", &[field(upk, 0x20, WORKSHOP)?, native_nothing(), native_nothing()])?,
        Some("ProjectX.GFxDataStore_X.CreateObject.ReturnValue"),
    )?;
    // ClassContext(class'FileSystem'), skip, no return property, then
    // LoadFileToString(path, scratch)
    let mut read = Script::new();
    read.raw(&[0x1b]).raw(&load_file).append(&string(RUN_PATH)).append(&scratch).raw(&[0x16]);
    let mut load = Script::new();
    load.raw(&[0x5e, 0x12, 0x00, 0x20]).object(file_system);
    load.raw(&u16::try_from(read.mem_size()).map_err(|e| e.to_string())?.to_le_bytes());
    // no return property (still an object reference in memory), then the call
    load.object(0).raw(&[0x00]).append(&read);
    let start = context(upk, workshop(upk)?, call(upk, &format!("{WORKSHOP}.LoadWorkshopMap"), &[scratch])?, None)?;

    // positions in memory form, from the block's start
    let outer = 3 + request.mem_size();
    let inner = 3 + is_none.mem_size();
    let created = base + outer + inner + create.mem_size();
    let finish = base + outer + inner + create.mem_size() + load.mem_size() + start.mem_size();

    let mut out = Script::new();
    out.append(&jump(finish, &request)?);
    out.append(&jump(created, &is_none)?);
    out.append(&create).append(&load).append(&start);
    Ok(out)
}

pub(super) fn payload(upk: &UpkPackage) -> Result<(usize, Script), String> {
    let index = object(upk, COMMAND).ok().filter(|i| *i > 0).ok_or("ProcessSocketCommand was not found")? as usize - 1;
    let export = &upk.exports[index];
    let bytes = &upk.image[export.serial_offset..export.serial_offset + export.serial_size];
    Ok((index, Script::of_function(bytes)?))
}

fn load_text(upk: &UpkPackage, filename: &str, destination: &Script) -> Result<Script, String> {
    let loader = upk.names.iter().position(|n| matches!(n.as_str(), "LoadFileToString" | "TransformedLeftX"))
        .ok_or("The Workshop file loader is missing")? as i32;
    let path = format!(r"..\..\TAGame\{filename}");
    let mut read = Script::new();
    read.raw(&[0x1b]).name(loader).append(&string(&path)).append(destination).raw(&[0x16]);
    let mut load = Script::new();
    load.raw(&[0x5e, 0x12, 0, 0x20]).object(object(upk, "Core.FileSystem")?)
        .raw(&(read.mem_size() as u16).to_le_bytes()).object(0).raw(&[0]).append(&read);
    Ok(load)
}

/// Make the Workshop data object when it does not exist yet, so its
/// ItemRemoved can hold file text. `base` is where this starts in memory.
fn ensure_workshop(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    let is_none = native(207, &[workshop(upk)?, Script::from_parts(vec![0x2a], 0)]);
    let create = context(
        upk,
        store(upk)?,
        call(upk, "ProjectX.GFxDataStore_X.CreateObject", &[field(upk, 0x20, WORKSHOP)?, native_nothing(), native_nothing()])?,
        Some("ProjectX.GFxDataStore_X.CreateObject.ReturnValue"),
    )?;
    let mut s = jump(base + 3 + is_none.mem_size() + create.mem_size(), &is_none)?;
    s.append(&create);
    Ok(s)
}

/// Workshop.ItemRemoved, the scratch string for file reads. Never CommandJson:
/// it is a const out string the native owns, and writing it corrupts the heap.
fn scratch(upk: &UpkPackage) -> Result<Script, String> {
    let removed = format!("{WORKSHOP}.ItemRemoved");
    context(upk, workshop(upk)?, field(upk, 0x01, &removed)?, Some(&removed))
}

/// Versions 1-3 read the file into CommandJson and crash the game. Version 4
/// answers the same V3 request through the Workshop scratch string.
fn freeplay_block(upk: &UpkPackage, base: usize, version: u8) -> Result<Script, String> {
    let legacy = version == 1;
    let command = field(upk, 0x2b, &format!("{COMMAND}.CommandJson"))?;
    let target = if version == 4 { scratch(upk)? } else { command.clone() };
    let mut open = native(
        if legacy { 0xf8 } else { 0xa8 },
        &[string(if legacy { "open " } else { "Open" }), command.clone()],
    );
    if version >= 3 {
        // The file holds Disconnect or a complete Open/Start travel command.
        open = target.clone();
    }
    let execute = if legacy {
        // Retained to recognize and remove the first restart hook.
        let console = upk.names.iter().position(|n| n == "ConsoleCommand")
            .ok_or("ConsoleCommand is missing")? as i32;
        let mut execute = Script::new();
        execute.raw(&[0x0e]).object(object(upk, "Engine.Actor.ConsoleCommand.ReturnValue")?)
            .raw(&[0x1b]).name(console).append(&open).raw(&[0x28, 0x16]);
        context(upk, field(upk, 0x01, "MatchStatsExporter_TA.PrimaryPC")?, execute, None)?
    } else {
        // Match TravelManager.Open: call Travel with the Open command and
        // let the game choose its own command user.
        let travel = call(upk, "TravelManager_TA.Travel", &[open, native_nothing()])?;
        let mut execute = Script::new();
        execute.raw(&[0x5e, 0x12, 0, 0x20]).object(object(upk, "TravelManager_TA")?)
            .raw(&(travel.mem_size() as u16).to_le_bytes()).object(0).raw(&[0]).append(&travel);
        execute
    };
    let request = native(204, &[command, string(match version {
        1 => OLD_FREEPLAY_REQUEST,
        2 => V2_FREEPLAY_REQUEST,
        _ => FREEPLAY_REQUEST,
    })]);
    let body = base + 3 + request.mem_size();
    let ensure = if version == 4 { ensure_workshop(upk, body)? } else { Script::new() };
    let load = load_text(upk, FREEPLAY_FILE, &target)?;
    let end = body + ensure.mem_size() + load.mem_size() + execute.mem_size();
    let mut block = jump(end, &request)?;
    block.append(&ensure).append(&load).append(&execute);
    Ok(block)
}

pub(super) fn edit_freeplay_restart(upk: &mut UpkPackage, on: bool) -> Result<bool, String> {
    let (_, mut script) = payload(upk)?;
    let installed = freeplay_variant(upk, &script);
    if installed == on.then_some(4) {
        return Ok(false);
    }
    if !script.bytes().ends_with(&[0x04, 0x0b, 0x4c]) {
        return Err(format!("{COMMAND} changed layout in this Rocket League version"));
    }
    if let Some(version) = installed {
        let probe = freeplay_block(upk, 0, version)?;
        let start = script.len().checked_sub(END + probe.len()).ok_or("Freeplay restart hook is missing")?;
        let block = freeplay_block(upk, script.mem_size() - END - probe.mem_size(), version)?;
        if script.bytes().get(start..start + block.len()) != Some(block.bytes()) {
            return Err("The Freeplay restart hook changed layout".into());
        }
        script.cut(start, block.len(), block.refs());
    }
    if on {
        let block = freeplay_block(upk, script.mem_size() - END, 4)?;
        script.insert_before_tail(END, &block);
    }
    replace_script(upk, COMMAND, &script)?;
    Ok(true)
}

/// The installed block's variant. The V3 request is shared by variants 3 and 4,
/// so look at which one sits before the tail.
fn freeplay_variant(upk: &UpkPackage, script: &Script) -> Option<u8> {
    let version = freeplay_version(script)?;
    let at_tail = |version| -> bool {
        let Ok(probe) = freeplay_block(upk, 0, version) else { return false };
        let Some(start) = script.len().checked_sub(END + probe.len()) else { return false };
        freeplay_block(upk, script.mem_size() - END - probe.mem_size(), version)
            .is_ok_and(|block| script.bytes().get(start..start + block.len()) == Some(block.bytes()))
    };
    Some(if version == 3 && at_tail(4) { 4 } else { version })
}

/// Temporarily remove the restart hook while another feature changes the
/// shared dispatcher. Return its variant so it can be put back unchanged.
fn freeplay_version(script: &Script) -> Option<u8> {
    [(3, FREEPLAY_REQUEST), (2, V2_FREEPLAY_REQUEST), (1, OLD_FREEPLAY_REQUEST)]
        .into_iter().find_map(|(version, request)| {
            script.bytes().windows(request.len()).any(|bytes| bytes == request.as_bytes()).then_some(version)
        })
}

pub(crate) fn detach_freeplay_restart(upk: &mut UpkPackage) -> Result<Option<u8>, String> {
    let (_, script) = payload(upk)?;
    let version = freeplay_variant(upk, &script);
    edit_freeplay_restart(upk, false)?;
    Ok(version)
}

/// Always the current variant: a detached 1-3 block crashes the game, so it isn't put back.
pub(crate) fn attach_freeplay_restart(upk: &mut UpkPackage) -> Result<(), String> {
    let (_, mut script) = payload(upk)?;
    if !script.bytes().ends_with(&[0x04, 0x0b, 0x4c]) {
        return Err(format!("{COMMAND} changed layout in this Rocket League version"));
    }
    let block = freeplay_block(upk, script.mem_size() - END, 4)?;
    script.insert_before_tail(END, &block);
    replace_script(upk, COMMAND, &script)
}

/// A block this module keeps at the end of ProcessSocketCommand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TailBlock {
    Freeplay(u8),
    Host,
    /// Chat Test's chat block from before the live group. It goes back as the live group.
    ChatTest,
    /// The ungated popup and notice blocks from 2.4.0. They don't go back:
    /// the live group that replaces the chat block has them.
    Popups,
    /// Chat Test's chat, popup and notice blocks behind the live Game Mod flag.
    LiveChatTest,
}

/// Take every block this module put at the end of ProcessSocketCommand off,
/// last one first, so another feature can edit the function. Their jumps
/// count from the start of the function, so they can't stay while the code
/// before them changes. Give the result to `attach_tail_blocks` to put them
/// back in the same order.
pub(crate) fn detach_tail_blocks(upk: &mut UpkPackage) -> Result<Vec<TailBlock>, String> {
    let mut detached = Vec::new();
    loop {
        let (_, script) = payload(upk)?;
        let freeplay = freeplay_variant(upk, &script);
        let host = has(upk);
        let chat = super::chat_test_cleanup::present(&script);
        let popups = super::chat_test::popups_present(&script);
        let live_chat = super::chat_test::live_present(&script);
        if freeplay.is_none() && !host && !chat && !popups && !live_chat {
            return Ok(detached);
        }
        // Each remover only takes a block that sits right before the tail,
        // and changes nothing when it doesn't. The Chat Test block goes back
        // as the current Chat Test writes it.
        if live_chat && super::chat_test::remove_live_at_tail(upk)? {
            detached.push(TailBlock::LiveChatTest);
        } else if popups && super::chat_test::remove_popups_at_tail(upk)? {
            detached.push(TailBlock::Popups);
        } else if chat && super::chat_test_cleanup::remove_at_tail(upk)? {
            detached.push(TailBlock::ChatTest);
        } else if host && remove(upk).is_ok() {
            detached.push(TailBlock::Host);
        } else if let Some(version) = freeplay {
            edit_freeplay_restart(upk, false)?;
            detached.push(TailBlock::Freeplay(version));
        } else {
            return Err(format!("{COMMAND} ends with a block Hebnix doesn't know"));
        }
    }
}

/// Take every tail block off, let `change` edit the list, and put them back.
/// Ok(true) when the function changed. Another feature's block after ours
/// then can't stop us finding ours.
fn relayout_tail(upk: &mut UpkPackage, change: impl FnOnce(&mut Vec<TailBlock>)) -> Result<bool, String> {
    let before = payload(upk)?.1.bytes().to_vec();
    let mut blocks = detach_tail_blocks(upk)?;
    change(&mut blocks);
    attach_tail_blocks(upk, &blocks)?;
    Ok(payload(upk)?.1.bytes() != before.as_slice())
}

/// `edit_freeplay_restart` wherever the block sits among the tail blocks.
/// An older variant comes back as the current one.
pub(super) fn edit_freeplay_anywhere(upk: &mut UpkPackage, on: bool) -> Result<bool, String> {
    relayout_tail(upk, |blocks| {
        let present = blocks.iter().any(|block| matches!(block, TailBlock::Freeplay(_)));
        if !on {
            blocks.retain(|block| !matches!(block, TailBlock::Freeplay(_)));
        } else if !present {
            blocks.push(TailBlock::Freeplay(4));
        }
    })
}

/// Workshop owns the dormant hooks; the active preferences file controls mutators.
/// Reusing the same installed hooks makes setting changes a configuration-only write.
pub(super) fn edit_freeplay_bundle(upk: &mut UpkPackage, workshop: bool, enabled: bool) -> Result<bool, String> {
    let installed = workshop || enabled;
    let restart = edit_freeplay_anywhere(upk, installed)?;
    let solo = super::workshop_menu::edit_solo_freeplay(upk, installed, workshop)?;
    Ok(restart || solo)
}

pub(crate) fn attach_tail_blocks(upk: &mut UpkPackage, blocks: &[TailBlock]) -> Result<(), String> {
    for block in blocks.iter().rev() {
        match block {
            TailBlock::Host => add(upk)?,
            TailBlock::Freeplay(_) => attach_freeplay_restart(upk)?,
            TailBlock::ChatTest | TailBlock::LiveChatTest => super::chat_test::attach_live(upk)?,
            TailBlock::Popups => {}
        }
    }
    Ok(())
}

pub fn freeplay_ready(cooked: &Path) -> bool {
    UpkPackage::load(&game_path::resolve(cooked, PACKAGE)).is_ok_and(|upk| {
        payload(&upk).is_ok_and(|(_, script)| script.bytes().windows(FREEPLAY_REQUEST.len())
            .any(|window| window == FREEPLAY_REQUEST.as_bytes()))
    })
}

pub(super) fn has_freeplay_restart(upk: &UpkPackage) -> bool {
    payload(upk).is_ok_and(|(_, script)| freeplay_version(&script).is_some())
}

pub(crate) fn freeplay_patch_intact(cooked: &Path) -> bool {
    let Ok(mut package) = UpkPackage::load(&game_path::resolve(cooked, PACKAGE)) else {
        return false;
    };
    freeplay_patch_intact_in(&mut package)
}

pub(super) fn freeplay_patch_intact_in(package: &mut UpkPackage) -> bool {
    package.names.iter().any(|name| name == "LoadFileToString")
        && edit_freeplay_anywhere(package, true) == Ok(false)
        && super::workshop_menu::edit_solo_freeplay(package, true, false) == Ok(false)
}

pub(crate) fn set_freeplay_patch(cooked: &Path, enabled: bool) -> Result<(), String> {
    let _guard = super::profile_pictures::PACKAGE_EDIT.lock().map_err(|error| error.to_string())?;
    ensure_closed()?;
    let backups = cooked.join("Backups");
    super::backup_guard::check_install(cooked, &backups)?;
    let live = game_path::resolve(cooked, PACKAGE);
    let before = std::fs::read(&live).map_err(|error| error.to_string())?;
    let mut upk = UpkPackage::from_bytes(before.clone())?;
    let workshop = super::workshop_menu::status_in(&upk)?;
    if edit_freeplay_bundle(&mut upk, workshop, enabled)? {
        super::workshop_menu::rename_names(&mut upk, workshop)?;
        let after = upk.repacked_fast()?;
        let mut staged = UpkPackage::from_bytes(after.clone())?;
        if edit_freeplay_bundle(&mut staged, workshop, enabled)?
        {
            return Err("Freeplay patch validation failed.".into());
        }
        ensure_closed()?;
        super::upk_history::install_linked_from(cooked, &live, &before, &after, "Freeplay mutators")?;
    }
    if enabled {
        super::workshop_menu::migrate_solo_preferences(cooked)?;
        super::upk_history::replace(&backups.join(FREEPLAY_ENABLED), b"on")?;
    } else if backups.join(FREEPLAY_ENABLED).is_file() {
        std::fs::remove_file(backups.join(FREEPLAY_ENABLED)).map_err(|error| error.to_string())?;
    }
    Ok(())
}

pub(super) fn recover_freeplay(cooked: &Path, archive: &Path) -> Result<(), String> {
    if archive.join(FREEPLAY_ENABLED).is_file() {
        set_freeplay_patch(cooked, true)?;
    }
    Ok(())
}

/// Override the LAN settings returned to both the server browser and the
/// login validator. The profile's private-match settings stay on disk as-is.
pub(super) fn edit_lan_credentials(upk: &mut UpkPackage, on: bool) -> Result<bool, String> {
    const FUNCTION: &str = "ListenServer_TA.GetCustomMatchSettings";
    const SETTINGS: &str = "ProjectX._Types_X.CustomMatchSettings";
    const EXPRESSION_LEN: usize = 76;
    const EXPRESSION_REFS: usize = 10;
    let index = object(upk, FUNCTION)? as usize - 1;
    let export = &upk.exports[index];
    let current = Script::of_function(&upk.image[export.serial_offset..export.serial_offset + export.serial_size])?;
    let result = field(upk, 0x2b, &format!("{FUNCTION}.ReturnValue"))?;
    let mut trailer = Script::new();
    trailer.raw(&[0x04, 0x3a]).object(object(upk, &format!("{FUNCTION}.ReturnValue"))?).raw(&[0x4c]);
    let mut assign = Script::new();
    assign.raw(&[0x0f]).append(&result);
    let mut suffix = Script::new();
    for (member, filename) in [("ServerName", LAN_NAME), ("Password", LAN_PASSWORD)] {
        let mut destination = Script::new();
        destination.raw(&[0x35]).object(object(upk, &format!("{SETTINGS}.{member}"))?)
            .object(object(upk, SETTINGS)?).raw(&[0, 1]).append(&result);
        suffix.append(&load_text(upk, filename, &destination)?);
    }
    suffix.raw(&[0x04]).append(&result).append(&trailer);

    let bytes = current.bytes();
    let vanilla = bytes.len() == 1 + EXPRESSION_LEN + trailer.len()
        && current.refs() == EXPRESSION_REFS + trailer.refs()
        && bytes.starts_with(&[0x04, 0x5e, 0x19, 0x00])
        && bytes.ends_with(trailer.bytes());
    let patched = bytes.len() == assign.len() + EXPRESSION_LEN + suffix.len()
        && bytes.starts_with(assign.bytes()) && bytes.ends_with(suffix.bytes());
    if !vanilla && !patched {
        return Err(format!("{FUNCTION} changed layout in this Rocket League version"));
    }
    if on == patched {
        return Ok(false);
    }
    let start = if vanilla { 1 } else { assign.len() };
    let expression = Script::from_parts(bytes[start..start + EXPRESSION_LEN].to_vec(), EXPRESSION_REFS);
    let mut replacement = Script::new();
    if on {
        replacement.append(&assign).append(&expression).append(&suffix);
    } else {
        replacement.raw(&[0x04]).append(&expression).append(&trailer);
    }
    replace_script(upk, FUNCTION, &replacement)?;
    Ok(true)
}

pub fn read_lan_credentials(cooked: &Path) -> Option<(String, String)> {
    let directory = cooked.parent().unwrap_or(cooked);
    let password = std::fs::read_to_string(directory.join(LAN_PASSWORD)).ok()?;
    let name = std::fs::read_to_string(directory.join(LAN_NAME)).unwrap_or_default();
    Some((name, password))
}

pub fn store_lan_credentials(cooked: &Path, credentials: Option<(&str, &str)>) -> Result<(), String> {
    let directory = cooked.parent().unwrap_or(cooked);
    let name = credentials.map(|(name, _)| name).filter(|name| !name.is_empty());
    let password = credentials.map(|(_, password)| password);
    if name.is_some_and(|name| name.chars().any(char::is_control))
        || password.is_some_and(|password| password.chars().any(|ch| {
            ch.is_whitespace() || ch.is_control() || matches!(ch, '?' | '#' | '"' | '|' | ';' | '&')
        }))
    {
        return Err("Use a password without spaces or URL separators.".into());
    }
    for (file, value) in [(LAN_NAME, name), (LAN_PASSWORD, password)] {
        let path = directory.join(file);
        let result = match value {
            Some(value) => std::fs::write(path, value),
            None => std::fs::remove_file(path).or_else(|error| {
                if error.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(error) }
            }),
        };
        result.map_err(|error| format!("Could not save LAN match settings: {error}"))?;
    }
    Ok(())
}

/// Whether the block is in the function.
pub fn has(upk: &UpkPackage) -> bool {
    payload(upk).is_ok_and(|(_, script)| script.bytes().windows(REQUEST.len()).any(|w| w == REQUEST.as_bytes()))
}

fn add(upk: &mut UpkPackage) -> Result<(), String> {
    if has(upk) {
        return Ok(());
    }
    let (_, mut script) = payload(upk)?;
    if script.bytes().ends_with(&[0x04, 0x0b, 0x4c]) {
        let base = script.mem_size() - END;
        let block = block(upk, base)?;
        script.insert_before_tail(END, &block);
        return replace_script(upk, COMMAND, &script);
    }
    Err(format!("{COMMAND} changed layout in this Rocket League version"))
}

/// Where the block sits before the tail, current or legacy form: start and bytes.
fn find_block(upk: &UpkPackage, script: &Script, legacy: bool) -> Result<Option<(usize, Script)>, String> {
    let probe = block_with(upk, 0, legacy)?;
    // the block was written for its place, so find its start by its length
    let Some(start) = script.len().checked_sub(END + probe.len()) else { return Ok(None) };
    let base = script.mem_size() - END - probe.mem_size();
    let here = block_with(upk, base, legacy)?;
    Ok((script.bytes().get(start..start + here.len()) == Some(here.bytes())).then_some((start, here)))
}

fn remove(upk: &mut UpkPackage) -> Result<(), String> {
    if !has(upk) {
        return Ok(());
    }
    let (_, mut script) = payload(upk)?;
    for legacy in [false, true] {
        if let Some((start, here)) = find_block(upk, &script, legacy)? {
            script.cut(start, here.len(), here.refs());
            return replace_script(upk, COMMAND, &script);
        }
    }
    Err("The host block is not where it was put".into())
}

fn ensure_closed() -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() {
        Err("Close Rocket League before changing the host command.".into())
    } else {
        Ok(())
    }
}

/// Write `upk` over the live package after proving the staged copy has (or lacks) the block.
fn install(cooked: &Path, live: &Path, upk: &UpkPackage, patched: bool) -> Result<(), String> {
    let temp = cooked.join("TAGame.upk.host.tmp");
    upk.save_fast(&temp)?;
    let check = UpkPackage::load(&temp).map(|saved| has(&saved));
    if check != Ok(patched) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("Staged {PACKAGE} failed validation: {check:?}"));
    }
    let copied = std::fs::copy(&temp, live);
    let _ = std::fs::remove_file(&temp);
    copied.map(|_| ()).map_err(|e| format!("Could not write {PACKAGE}: {e}"))
}

/// Add the command to the live package; a game that is running keeps its old copy.
pub fn enable(cooked: &Path) -> Result<(), String> {
    let live = game_path::resolve(cooked, PACKAGE);
    let mut upk = UpkPackage::load(&live)?;
    // a crashing legacy block comes off with the others and goes back as the current one
    let changed = relayout_tail(&mut upk, |blocks| {
        if !blocks.contains(&TailBlock::Host) {
            blocks.push(TailBlock::Host);
        }
    })?;
    if !changed {
        return Ok(());
    }
    ensure_closed()?;
    install(cooked, &live, &upk, true)
}

/// Take the command out of the live package.
pub fn restore(cooked: &Path) -> Result<(), String> {
    let live = game_path::resolve(cooked, PACKAGE);
    let mut upk = UpkPackage::load(&live)?;
    if !has(&upk) {
        return Ok(());
    }
    ensure_closed()?;
    relayout_tail(&mut upk, |blocks| blocks.retain(|block| *block != TailBlock::Host))?;
    install(cooked, &live, &upk, false)
}

/// Where Hebnix writes the path for the command to load.
pub fn run_file(cooked: &Path) -> std::path::PathBuf {
    cooked.parent().unwrap_or(cooked).join(RUN_FILE)
}

/// Whether the live package can take the command now.
pub fn ready(cooked: &Path) -> bool {
    // Loading the package takes seconds, so remember the answer per file version.
    static CACHE: std::sync::Mutex<Option<(std::path::PathBuf, u64, std::time::SystemTime, bool)>> =
        std::sync::Mutex::new(None);
    let live = game_path::resolve(cooked, PACKAGE);
    let Some((len, modified)) = std::fs::metadata(&live).ok().and_then(|m| Some((m.len(), m.modified().ok()?))) else {
        return false;
    };
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((path, l, m, answer)) = cache.as_ref() {
        if *path == live && *l == len && *m == modified {
            return *answer;
        }
    }
    let answer = UpkPackage::load(&live).is_ok_and(|upk| has(&upk));
    *cache = Some((live, len, modified, answer));
    answer
}

/// Join a peer's LAN match without the LAN browser. The Freeplay restart block
/// travels with the text of FREEPLAY_FILE, so it opens the peer's address the
/// way the browser does. Returns the socket command that runs it.
pub fn join_lan(cooked: &Path, host: std::net::Ipv4Addr, password: &str) -> Result<hebnix_sdk::stats::WsCommand, String> {
    if !freeplay_ready(cooked) {
        return Err("Install Workshop Maps or enable the Freeplay patch before joining a peer match".into());
    }
    // URL options are split on '?', and ListenServer_TA.AllowPlayerLogin compares Password exactly
    if password.chars().any(|c| c == '?' || c == '"' || c.is_whitespace() || c.is_control()) {
        return Err("the password can't contain spaces, quotes or '?'".into());
    }
    let mut url = format!("Open {host}:7777?Lan");
    if !password.is_empty() {
        url.push_str(&format!("?Password={password}"));
    }
    let file = cooked.parent().unwrap_or(cooked).join(FREEPLAY_FILE);
    std::fs::write(&file, url).map_err(|e| format!("could not write {}: {e}", file.display()))?;
    // the command inside FREEPLAY_REQUEST
    Ok(hebnix_sdk::stats::WsCommand::new("HebnixRestartFreeplayV3"))
}

/// Travel to a map for a plugin: stock names like `Stadium_P` or the file path of a
/// Workshop map. The Freeplay restart block runs the text of FREEPLAY_FILE, so the
/// text is built here and only a checked target goes in. Returns the socket command.
pub fn open_map(cooked: &Path, target: &str) -> Result<hebnix_sdk::stats::WsCommand, String> {
    // UE3's console chains commands with '|' and splits options on '?'
    if target.is_empty() || target.chars().any(|c| matches!(c, '?' | '|' | '"' | '\'' | ' ') || c.is_control()) {
        return Err("the map name can't contain spaces, quotes, '?' or '|'".into());
    }
    if !cooked.join("Backups").join(FREEPLAY_ENABLED).is_file() {
        return Err("Install Workshop Maps or enable the Freeplay patch to load maps from plugins".into());
    }
    let file = cooked.parent().unwrap_or(cooked).join(FREEPLAY_FILE);
    std::fs::write(&file, format!("Open {target}?Game=TAGame.GameInfo_Soccar_TA?GameTags=Freeplay"))
        .map_err(|e| format!("could not write {}: {e}", file.display()))?;
    Ok(hebnix_sdk::stats::WsCommand::new("HebnixRestartFreeplayV3"))
}

/// Put an enabled Freeplay restart back when TAGame.upk lost it, e.g. after a verify.
pub(crate) fn reapply_freeplay(cooked: &Path) -> Result<(), String> {
    if cooked.join("Backups").join(FREEPLAY_ENABLED).is_file() && !freeplay_patch_intact(cooked) {
        set_freeplay_patch(cooked, true)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires HEBNIX_UPK_TEST_SOURCE; edits native package only in memory"]
    fn workshop_freeplay_bundle_is_dormant_and_toggles_without_package_changes() {
        let source = std::env::var("HEBNIX_UPK_TEST_SOURCE").unwrap();
        let mut package = UpkPackage::load(Path::new(&source)).unwrap();
        super::super::workshop_menu::rename_names(&mut package, true).unwrap();
        edit_freeplay_bundle(&mut package, false, false).unwrap();
        let paths = [COMMAND, "TravelManager_TA.AddGameTags", "GFxData_Training_TA.PlayFreeplayMap"];
        let snapshot = |p: &UpkPackage| paths.map(|path| {
            let e = &p.exports[p.find_object(path).unwrap() as usize - 1];
            p.image[e.serial_offset..e.serial_offset + e.serial_size].to_vec()
        });
        let stock = snapshot(&package);
        assert!(edit_freeplay_bundle(&mut package, true, false).unwrap());
        assert!(has_freeplay_restart(&package));
        let dormant = snapshot(&package);
        assert!(!edit_freeplay_bundle(&mut package, true, false).unwrap());
        assert!(!edit_freeplay_bundle(&mut package, true, true).unwrap());
        assert!(!edit_freeplay_bundle(&mut package, true, false).unwrap());
        assert_eq!(snapshot(&package), dormant);
        let body = &dormant[1];
        let active_file = body.windows(b"HbxSolo.txt".len()).position(|w| w == b"HbxSolo.txt").unwrap();
        let options_file = body.windows(b"HbxSoloOptions.txt".len()).position(|w| w == b"HbxSoloOptions.txt").unwrap();
        assert!(active_file < options_file);
        let boolean = object(&package, "Core.FileSystem.LoadFileToBytes.ReturnValue").unwrap();
        assert!(body[..active_file].windows(4).any(|w| w == boolean.to_le_bytes()));
        assert!(edit_freeplay_bundle(&mut package, false, true).is_ok());
        assert!(has_freeplay_restart(&package));
        assert!(edit_freeplay_bundle(&mut package, false, false).unwrap());
        assert_eq!(snapshot(&package), stock);
    }

    /// Add and remove the block on a copy of a vanilla TAGame.upk with the
    /// Workshop menu's names (HEBNIX_UPK_TEST_SOURCE), and reload it between.
    #[test]
    #[ignore]
    fn add_then_remove_restores_the_function() {
        let source = std::env::var("HEBNIX_UPK_TEST_SOURCE").unwrap();
        let mut upk = UpkPackage::load(Path::new(&source)).unwrap();
        super::super::workshop_menu::rename_names(&mut upk, true).unwrap();
        super::super::workshop_menu::edit_solo_freeplay(&mut upk, true, false).unwrap();
        assert!(!super::super::workshop_menu::edit_solo_freeplay(&mut upk, true, false).unwrap());
        edit_freeplay_restart(&mut upk, false).unwrap();
        remove(&mut upk).unwrap();
        edit_lan_credentials(&mut upk, false).unwrap();
        let before = payload(&upk).unwrap().1.bytes().to_vec();
        let credentials = |upk: &UpkPackage| {
            let e = &upk.exports[upk.find_object("ListenServer_TA.GetCustomMatchSettings").unwrap() as usize - 1];
            upk.image[e.serial_offset..e.serial_offset + e.serial_size].to_vec()
        };
        let credentials_before = credentials(&upk);
        add(&mut upk).unwrap();
        let (_, mut old_restart) = payload(&upk).unwrap();
        let legacy = freeplay_block(&upk, old_restart.mem_size() - END, 1).unwrap();
        old_restart.insert_before_tail(END, &legacy);
        replace_script(&mut upk, COMMAND, &old_restart).unwrap();
        assert!(edit_freeplay_restart(&mut upk, true).unwrap());
        assert!(edit_lan_credentials(&mut upk, true).unwrap());
        let out = std::env::temp_dir().join("hebnix_host_test.upk");
        upk.save_fast(&out).unwrap();
        let mut reloaded = UpkPackage::load(&out).unwrap();
        let _ = std::fs::remove_file(out);
        assert!(has(&reloaded));
        assert!(!super::super::workshop_menu::edit_solo_freeplay(&mut reloaded, true, false).unwrap());
        assert!(!super::super::workshop_menu::edit_solo_freeplay(&mut reloaded, true, true).unwrap());
        super::super::workshop_menu::rename_names(&mut reloaded, false).unwrap();
        assert!(reloaded.names.iter().any(|name| name == "LoadFileToString"));
        assert!(has_freeplay_restart(&reloaded));
        assert!(!edit_freeplay_restart(&mut reloaded, true).unwrap());
        assert!(!edit_lan_credentials(&mut reloaded, true).unwrap());
        assert!(edit_freeplay_restart(&mut reloaded, false).unwrap());
        assert!(edit_lan_credentials(&mut reloaded, false).unwrap());
        assert_eq!(credentials(&reloaded), credentials_before);
        remove(&mut reloaded).unwrap();
        assert!(!has(&reloaded));
        assert_eq!(payload(&reloaded).unwrap().1.bytes(), &before[..]);
    }
}
