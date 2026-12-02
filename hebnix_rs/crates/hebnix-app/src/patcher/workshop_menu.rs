//! Show Rocket League's own Workshop menu on the Epic build and
//! fill it from a local folder. Epic has no Steam community content interface,
//! so the menu's item list is made config-loaded and its maps are written to
//! TARLBot.ini, an ini the game already reads. LoadAllWorkshopMapData is
//! rewritten to hand those items to HandleWorkshopData, which downloads each
//! PreviewURL. All package edits are same-size, undone by writing the vanilla
//! bytes back.
use super::{
    game_path,
    script_patch::{Script, replace_script},
    upk_package::{UpkPackage, strip},
};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

const PACKAGE: &str = "TAGame.upk";
const ENGINE: &str = "Engine.upk";
const CLASS: &str = "GFxData_Workshop_TA";
const NODE: &str = "Archetypes.Menu.MenuTreeBuilder.Workshop";
const SECTION: &str = "[TAGame.GFxData_Workshop_TA]";
/// Config name of RLBot_Util_TA. Its TARLBot.ini already exists, so the game
/// is known to load it.
const CONFIG: &str = "RLBot";
const CLASS_CONFIG: u8 = 0x04;
/// CPF_Config (0x4000), as the second byte of the property flags.
const PROPERTY_CONFIG: u8 = 0x40;
/// The node is Steam-only by default: an include list of OnlinePlatform_Steam.
const STEAM: &str = "OnlinePlatform_Steam";
/// Patched to an exclude list of a platform nobody runs, so it shows everywhere.
const NOBODY: &str = "OnlinePlatform_Unknown";
/// Preview packages written by earlier versions, removed on apply and restore.
const OLD_PREVIEWS: &str = "HebnixWorkshop";
/// Present while the menu should stay enabled, so other TAGame.upk patchers
/// that rebuild from a pristine copy can put it back. Holds the map folder
/// the player picked, so the list can be rebuilt without the menu page open.
const ENABLED: &str = "WorkshopMenu.enabled";
/// The one folder every workshop map lives in, inside CookedPCConsole.
const MAPS_FOLDER: &str = "mods";
/// Earlier versions kept maps here, beside CookedPCConsole.
const LEGACY_MAPS_FOLDER: &str = "HebnixWorkshopMaps";

pub fn maps_folder(cooked: &Path) -> PathBuf {
    cooked.join(MAPS_FOLDER)
}

/// Where the map browser puts workshop maps: the folder the menu lists.
pub fn workshop_dir(cooked: &Path) -> PathBuf {
    maps_folder(cooked)
}

/// Move maps from the old folder into the mods folder; a map already there
/// stays as it is.
pub fn move_legacy_maps(cooked: &Path) {
    let legacy = cooked.parent().unwrap_or(cooked).join(LEGACY_MAPS_FOLDER);
    let Ok(entries) = fs::read_dir(&legacy) else { return };
    let target = maps_folder(cooked);
    let _ = fs::create_dir_all(&target);
    for entry in entries.flatten() {
        let to = target.join(entry.file_name());
        if !to.exists() {
            let _ = fs::rename(entry.path(), to);
        }
    }
    // only succeeds once empty
    let _ = fs::remove_dir(&legacy);
}

pub const MAP_DIR_PREFIX: &str = "hebnix_";

/// A Hebnix map's folder name, apart from Steam's numeric item folders.
pub fn map_dir_name(id: &str) -> String {
    format!("{MAP_DIR_PREFIX}{id}")
}

pub struct WorkshopMap {
    pub id: u64,
    pub title: String,
    pub author: String,
    pub description: String,
    pub path: PathBuf,
    pub preview_url: String,
}

/// A catalogue map the in-game downloader offers.
#[derive(Clone)]
pub struct Downloadable {
    pub id: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub preview_url: String,
    pub downloads: u64,
}

static DOWNLOADABLE: std::sync::Mutex<Vec<Downloadable>> = std::sync::Mutex::new(Vec::new());

/// Remember the catalogue the in-game downloader lists (see `downloader_on`).
pub fn set_downloadable(mut maps: Vec<Downloadable>) {
    maps.sort_by_key(|map| (std::cmp::Reverse(map.downloads), map.title.to_lowercase()));
    if let Ok(mut list) = DOWNLOADABLE.lock() {
        *list = maps;
    }
    crate::preview_server::warm();
}

pub fn downloadable_ids() -> Vec<String> {
    DOWNLOADABLE.lock().map(|list| list.iter().filter(|m| !m.preview_url.is_empty()).map(|m| m.id.clone()).collect()).unwrap_or_default()
}

/// the banner a catalogue map's thumbnail is made from
pub fn downloadable_preview(id: &str) -> Option<String> {
    let list = DOWNLOADABLE.lock().ok()?;
    list.iter().find(|map| map.id == id).map(|map| map.preview_url.clone()).filter(|url| !url.is_empty())
}

/// The map Instant Suite loads after a match, flagged "n" in the list (see instant_suite).
static NEXT: std::sync::Mutex<PathBuf> = std::sync::Mutex::new(PathBuf::new());

pub fn set_next(map: &Path) {
    if let Ok(mut next) = NEXT.lock() {
        *next = map.to_path_buf();
    }
}

/// Present while the downloader is on. It only works with the menu enabled.
const DOWNLOADER: &str = "WorkshopMenu.downloader";

pub fn downloader_on(cooked: &Path) -> bool {
    cooked.join("Backups").join(DOWNLOADER).is_file()
}

pub fn set_downloader(cooked: &Path, on: bool) -> Result<(), String> {
    let marker = cooked.join("Backups").join(DOWNLOADER);
    if on {
        fs::create_dir_all(cooked.join("Backups")).map_err(|e| e.to_string())?;
        fs::write(marker, b"on").map_err(|e| e.to_string())
    } else {
        match fs::remove_file(marker) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

struct Targets {
    class_flags: usize,
    config_name: usize,
    items_flags: usize,
    include_list: usize,
    platform: usize,
}

fn name_index(upk: &UpkPackage, name: &str) -> Result<i32, String> {
    upk.names
        .iter()
        .position(|n| n == name)
        .map(|i| i as i32)
        .ok_or_else(|| format!("{name} is missing from {PACKAGE}"))
}

fn export<'a>(
    upk: &'a UpkPackage,
    path: &str,
) -> Result<&'a super::upk_package::ExportEntry, String> {
    upk.find_object(path)
        .filter(|index| *index > 0)
        .map(|index| &upk.exports[index as usize - 1])
        .ok_or_else(|| format!("{path} was not found in {PACKAGE}"))
}

fn locate(upk: &UpkPackage) -> Result<Targets, String> {
    let changed = |what: &str| format!("{what} changed layout in this Rocket League version");
    let class = export(upk, CLASS)?;
    // A class export ends with its flags, 4 bytes, Within, ConfigName, 48
    // bytes of empty maps, DLLBindName, the default object and 4 bytes.
    let end = class.serial_offset + class.serial_size;
    let class_flags = end.checked_sub(84).ok_or_else(|| changed(CLASS))?;
    let config_name = end - 72;
    let default = upk.read_int(end - 8)?;
    let config = upk.read_int(config_name)?;
    if default <= 0
        || upk.asset_path(default) != format!("Default__{CLASS}")
        || ![name_index(upk, "None")?, name_index(upk, CONFIG)?].contains(&config)
        || upk.read_int(config_name + 4)? != 0
    {
        return Err(changed(CLASS));
    }
    let items = export(upk, &format!("{CLASS}.Items"))?;
    if strip(&upk.class_of(items)) != "ArrayProperty" || upk.read_int(items.serial_offset + 16)? != 1
    {
        return Err(changed("GFxData_Workshop_TA.Items"));
    }
    let node = export(upk, NODE)?;
    let (props, _) = upk.serialized_props(node)?;
    let availability = props
        .iter()
        .find(|p| p.name == "PlatformAvailability")
        .ok_or_else(|| changed("The Workshop menu node"))?;
    let start = node.serial_offset + availability.value_offset;
    let (inner, _) = upk.nested_props(start, start + availability.size)?;
    let include = inner
        .iter()
        .find(|p| p.name == "bPlatformIncludeList" && p.bool_value.is_some())
        .ok_or_else(|| changed("The Workshop menu node"))?;
    let platforms = inner
        .iter()
        .find(|p| p.name == "Platforms" && p.size == 12)
        .ok_or_else(|| changed("The Workshop menu node"))?;
    if upk.read_int(platforms.value_offset)? != 1 {
        return Err(changed("The Workshop menu node"));
    }
    Ok(Targets {
        class_flags,
        config_name,
        items_flags: items.serial_offset + 21,
        // nested offsets are absolute; the bool's value sits just before it
        include_list: include.value_offset - 1,
        platform: platforms.value_offset + 4,
    })
}

/// The bytes each target must hold, vanilla or patched.
fn values(upk: &UpkPackage, t: &Targets, on: bool) -> Result<Vec<(usize, Vec<u8>)>, String> {
    let flags = |at: usize, bit: u8| {
        let byte = upk.image[at];
        vec![if on { byte | bit } else { byte & !bit }]
    };
    let config = name_index(upk, if on { CONFIG } else { "None" })?;
    let platform = name_index(upk, if on { NOBODY } else { STEAM })?;
    Ok(vec![
        (t.class_flags, flags(t.class_flags, CLASS_CONFIG)),
        (t.config_name, config.to_le_bytes().to_vec()),
        (t.items_flags, flags(t.items_flags, PROPERTY_CONFIG)),
        (t.include_list, vec![u8::from(!on)]),
        (t.platform, platform.to_le_bytes().to_vec()),
    ])
}

type Values = fn(&UpkPackage, bool) -> Result<Vec<(usize, Vec<u8>)>, String>;

/// The map list Hebnix keeps for the running game, relative to
/// Binaries\Win64 like the game's own paths. Kept short: the whole call has to
/// fit in LoadAllWorkshopMapData's 103 bytes.
const LIST: &str = r"..\..\TAGame\HbxWS.json";
/// The first live builds' list paths and the property each passed to
/// ImportJSON. Still recognised so Enable can replace them.
const IMPORT_JSON_BUILDS: [(&str, &str); 2] = [(r"..\..\TAGame\HebnixWorkshop.json", ""), (LIST, "Items")];
/// Names the patch needs that TAGame.upk lacks, each put in place of an
/// unused name of the same length: nothing in the package refers to these.
/// ImportJSON is no longer called but stays renamed, so packages patched by
/// earlier builds restore to vanilla.
const NAMES: [(&str, &str); 2] = [("TransformedLeftX", "LoadFileToString"), ("TargetFind", "ImportJSON")];

pub(super) fn rename_names(upk: &mut UpkPackage, on: bool) -> Result<(), String> {
    let keep_loader = super::instant_suite::has_native_bridge(upk) || super::workshop_host::has_freeplay_restart(upk) || super::live_cosmetics::has_native_bridge(upk);
    for (vanilla, patched) in NAMES {
        let index = upk.names.iter().position(|n| n == vanilla || n == patched)
            .ok_or_else(|| format!("{vanilla} is missing from {PACKAGE}"))?;
        upk.rename_name(index, if on || (keep_loader && patched == NAMES[0].1) { patched } else { vanilla })?;
    }
    Ok(())
}

/// The unused names, renamed while the menu is enabled.
fn names(upk: &UpkPackage, on: bool) -> Result<Vec<(usize, Vec<u8>)>, String> {
    let keep_loader = super::instant_suite::has_native_bridge(upk) || super::workshop_host::has_freeplay_restart(upk) || super::live_cosmetics::has_native_bridge(upk);
    NAMES
        .iter()
        .map(|(vanilla, patched)| {
            let index = upk
                .names
                .iter()
                .position(|n| n == vanilla || n == patched)
                .ok_or_else(|| format!("{vanilla} is missing from {PACKAGE}"))?;
            let use_patched = on || (keep_loader && *patched == NAMES[0].1);
            Ok((upk.name_string_offset(index)?, (if use_patched { patched } else { vanilla }).as_bytes().to_vec()))
        })
        .collect()
}

/// LoadAllWorkshopMapData's whole body. Vanilla it asks the community content
/// interface, which Epic lacks, to download the items and call
/// HandleWorkshopData back. Patched it reloads Items from Hebnix's list file
/// each time the menu opens, so maps added while the game runs show up:
///
///     class'FileSystem'.static.LoadFileToString(LIST, ItemRemoved);
///     class'JSONSerializer_X'.static.DecodeObject(self, ItemRemoved);
///     HandleWorkshopData(Items, true);
///
/// DecodeObject runs the engine's JSON reader over the object's properties.
/// (ImportJSON, tried first, imports struct strings in a mode that takes the
/// whole rest of the text, so it cannot fill Items.)
///
/// ItemRemoved, a string the class already has, holds the text. It is only
/// shown for items with no title, and the list always has titles.
fn load_all(upk: &UpkPackage, on: bool) -> Result<Vec<(usize, Vec<u8>)>, String> {
    let path = format!("{CLASS}.LoadAllWorkshopMapData");
    let function = export(upk, &path)?;
    let object = |path: &str| {
        upk.find_object(path)
            .map(i32::to_le_bytes)
            .ok_or_else(|| format!("{path} was not found in {PACKAGE}"))
    };
    let name = |index: i32| [index.to_le_bytes(), [0; 4]].concat();
    let named = |n: &str| name_index(upk, n).map(name);
    let renamed = |pair: (&str, &str)| {
        name_index(upk, pair.0).or_else(|_| name_index(upk, pair.1)).map(name)
    };
    let local = object(&format!("{path}.ContentInterface"))?;
    let items = object(&format!("{CLASS}.Items"))?;
    let handle = named("HandleWorkshopData")?;
    let online_sub = object("ProjectX.Online_X.OnlineSub")?;
    let community = object("Engine.OnlineSubsystem.CommunityContentInterface")?;
    // ContentInterface = GetObjectProvider().Get(class'OnlineGame_X').OnlineSub.CommunityContentInterface
    let first = [
        &[0x0f, 0x2b][..],
        &local,
        &[0x5e, 0x19, 0x00, 0x19, 0x00, 0x19, 0x00, 0x1c],
        &object("Core.Object.GetObjectProvider")?,
        &[0x16, 0x13, 0x00],
        &object("Core.ObjectProvider.Get.ReturnValue")?,
        &[0x00, 0x1c],
        &object("Core.ObjectProvider.Get")?,
        &[0x20],
        &object("ProjectX.OnlineGame_X")?,
        &[0x16, 0x09, 0x00],
        &online_sub,
        &[0x00, 0x01],
        &online_sub,
        &[0x09, 0x00],
        &community,
        &[0x00, 0x01],
        &community,
    ]
    .concat();
    // ContentInterface.DownloadAllWorkshopData(HandleWorkshopData)
    let vanilla = [
        &first[..],
        &[0x5e, 0x19, 0x00, 0x4a, 0x2b],
        &local,
        &[0x1b, 0, 0, 0, 0, 0, 0, 0x1b],
        &named("DownloadAllWorkshopData")?,
        &[0x43],
        &handle,
        &[0; 4],
        &[0x16, 0x04, 0x0b, 0x4c],
    ]
    .concat();
    // the call HandleWorkshopData(Items, true); return;
    let handle_items = [&[0x1b][..], &handle, &[0x01], &items, &[0x27, 0x16]].concat();
    let pad = |mut body: Vec<u8>| {
        body.extend([0x04, 0x0b]);
        body.resize(vanilla.len() - 1, 0x0b);
        body.push(0x4c);
        body
    };
    // earlier builds kept the first statement and called HandleWorkshopData
    // after it; one passed the arguments swapped and crashed. Both are still
    // recognised so they can be replaced.
    let earlier = pad([&first[..], &handle_items].concat());
    let mut swapped = earlier.clone();
    swapped[first.len() + 9..first.len() + 15].rotate_right(1);
    let removed = object(&format!("{CLASS}.ItemRemoved"))?;
    let (load_file, import_json) = (renamed(NAMES[0])?, renamed(NAMES[1])?);
    let fits = |body: Vec<u8>| {
        let body = pad(body);
        if body.len() == vanilla.len() {
            Ok(body)
        } else {
            Err(format!("The {path} patch does not fit"))
        }
    };
    // ClassContext(class), skip (the call's size in memory, refs at 8
    // bytes), no return value, then the call
    let static_call = |class: &str, call: &[u8], refs: usize| -> Result<Vec<u8>, String> {
        let skip = u16::try_from(call.len() + 4 * refs).map_err(|e| e.to_string())?;
        Ok([
            &[0x5e, 0x12, 0x00, 0x20][..],
            &object(class)?,
            &skip.to_le_bytes(),
            &[0, 0, 0, 0, 0],
            call,
        ]
        .concat())
    };
    let load = |list: &str| -> Result<Vec<u8>, String> {
        let call = [&[0x1b][..], &load_file, &[0x1f], list.as_bytes(), &[0x00, 0x01], &removed, &[0x16]].concat();
        static_call("Core.FileSystem", &call, 1)
    };
    // DecodeObject(self, ItemRemoved): FinalFunction, Self, InstanceVariable
    let decode = [
        &[0x1c][..],
        &object("ProjectX.JSONSerializer_X.DecodeObject")?,
        &[0x17, 0x01],
        &removed,
        &[0x16],
    ]
    .concat();
    let patched = fits(
        [
            &load(LIST)?[..],
            &static_call("ProjectX.JSONSerializer_X", &decode, 2)?,
            &handle_items,
        ]
        .concat(),
    )?;
    let import_builds = IMPORT_JSON_BUILDS
        .iter()
        .map(|(list, property)| {
            let import = [&[0x1b][..], &import_json, &[0x1f], property.as_bytes(), &[0x00, 0x01], &removed, &[0x16]].concat();
            fits([&load(list)?[..], &import, &handle_items].concat())
        })
        .collect::<Result<Vec<_>, String>>()?;
    // memory size counts object refs as 8 bytes: vanilla has 12, the first
    // build 10, the ImportJSON builds 5 and this one 8 (two classes, two empty
    // returns, ItemRemoved twice, DecodeObject, Items)
    let (vanilla_memory, earlier_memory, import_memory, patched_memory) = (151, 143, 123, 135);
    let header = function.serial_offset + 40;
    let code = header + 8;
    let current = upk.image.get(code..code + vanilla.len());
    if upk.read_int(header + 4)? != 103
        || ![vanilla_memory, earlier_memory, import_memory, patched_memory].contains(&upk.read_int(header)?)
        || [&vanilla[..], &earlier, &swapped, &patched]
            .into_iter()
            .chain(import_builds.iter().map(Vec::as_slice))
            .all(|known| current != Some(known))
    {
        return Err(format!("{path} changed layout in this Rocket League version"));
    }
    let memory: i32 = if on { patched_memory } else { vanilla_memory };
    Ok(vec![
        (header, memory.to_le_bytes().to_vec()),
        (code, if on { patched } else { vanilla }),
    ])
}

/// OnAvatarPersonaHandler's last statement, Items[ItemsIdx].AuthorName =
/// OnlinePlayerName. HandleWorkshopData asks for every author's avatar, and
/// on Epic the reply names them all "Unknown", so the statement becomes
/// no-op tokens and the ini's names stay.
pub(super) fn avatar_name(upk: &UpkPackage, on: bool) -> Result<Vec<(usize, Vec<u8>)>, String> {
    let path = format!("{CLASS}.OnAvatarPersonaHandler");
    let function = export(upk, &path)?;
    let object = |path: &str| {
        upk.find_object(path)
            .map(i32::to_le_bytes)
            .ok_or_else(|| format!("{path} was not found in {PACKAGE}"))
    };
    // Let, StructMember, then Items[ItemsIdx] and the local name
    let vanilla = [
        &[0x0f, 0x35][..],
        &object("Engine.OnlineSubsystem.DownloadedWorkshopData.AuthorName")?,
        &object("Engine.OnlineSubsystem.DownloadedWorkshopData")?,
        &[0x00, 0x01, 0x57, 0x00, 0x00, 0x2b],
        &object(&format!("{path}.ItemsIdx"))?,
        &[0x01],
        &object(&format!("{CLASS}.Items"))?,
        &[0x2b],
        &object(&format!("{path}.OnlinePlayerName"))?,
    ]
    .concat();
    let patched = vec![0x0b; vanilla.len()];
    // memory size counts object refs as 8 bytes: the statement holds five
    let (vanilla_memory, patched_memory) = (182, 162);
    let header = function.serial_offset + 40;
    // another patch (the profile pictures dispatcher) owns the function: the author names stay as the game has them
    if upk.read_int(header + 4)? > 114 {
        return Ok(Vec::new());
    }
    // the statement ends just before the loop's end and the return
    let at = header + 8 + 114 - 5 - vanilla.len();
    let current = upk.image.get(at..at + vanilla.len());
    // jump targets are memory offsets, so the loop's end (the foreach skip
    // and the if's jump to the next item) moves back with the removed refs
    let code = header + 8;
    let (foreach, next) = (code + 17, code + 20);
    let jumps = |end: u16| [(foreach, end), (next, end - 1)];
    let ends = [vanilla_memory, patched_memory].map(|m| m as u16 - 4);
    let jump_at = |at: usize| upk.image.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    if !ends.iter().any(|end| jumps(*end).iter().all(|(at, to)| jump_at(*at) == Some(*to)))
        || upk.read_int(header + 4)? != 114
        || ![vanilla_memory, patched_memory].contains(&upk.read_int(header)?)
        || ![&vanilla[..], &patched].map(Some).contains(&current)
    {
        return Err(format!("{path} changed layout in this Rocket League version"));
    }
    let memory: i32 = if on { patched_memory } else { vanilla_memory };
    let mut changes = vec![
        (header, memory.to_le_bytes().to_vec()),
        (at, if on { patched } else { vanilla }),
    ];
    for (at, to) in jumps(memory as u16 - 4) {
        changes.push((at, to.to_le_bytes().to_vec()));
    }
    Ok(changes)
}

/// The map file an earlier build's CreateMatch patch read.
const LAN_MAP: &str = r"..\..\TAGame\HbxLan.txt";

/// An earlier build replaced GFxData_LanMatch_TA.CreateMatch's log statement
/// with a LoadFileToString of LAN_MAP into Settings.MapName. Creating a LAN
/// match then crashed the game, so it is only ever undone now.
fn create_match(upk: &UpkPackage, on: bool) -> Result<Vec<(usize, Vec<u8>)>, String> {
    let path = "GFxData_LanMatch_TA.CreateMatch";
    let function = export(upk, path)?;
    let object = |path: &str| {
        upk.find_object(path)
            .map(i32::to_le_bytes)
            .ok_or_else(|| format!("{path} was not found in {PACKAGE}"))
    };
    let settings = object(&format!("{path}.Settings"))?;
    let (structure, member) = ("ProjectX._Types_X.CustomMatchSettings", |m: &str| {
        object(&format!("ProjectX._Types_X.CustomMatchSettings.{m}"))
    });
    // StructMember(member, struct, no copy, lvalue flag) of the Settings local
    let field = |m: &str, lvalue: u8| -> Result<Vec<u8>, String> {
        Ok([&[0x35][..], &member(m)?, &object(structure)?, &[0x00, lvalue, 0x2b], &settings].concat())
    };
    let log_name = |m: &str| -> Result<Vec<u8>, String> { Ok([field(m, 0)?, vec![0x16]].concat()) };
    let vanilla = [
        &[0xe7, 0xa8, 0xa8, 0xa8, 0x1f][..],
        b"Start Lan match\0",
        &[0x38, 0x57],
        &log_name("MapName")?,
        &log_name("GameTags")?,
        &[0x38, 0x53],
        &log_name("MaxPlayerCount")?,
        &[0x48, 0x48, 0x16],
    ]
    .concat();
    let load_file = name_index(upk, NAMES[0].0)
        .or_else(|_| name_index(upk, NAMES[0].1))
        .map(|index| [index.to_le_bytes(), [0; 4]].concat())?;
    let call = [&[0x1b][..], &load_file, &[0x1f], LAN_MAP.as_bytes(), &[0x00], &field("MapName", 1)?, &[0x16]].concat();
    // ClassContext(class'FileSystem'), skip (the call's size in memory: three
    // refs at 8 bytes), no return value, then the call
    let skip = u16::try_from(call.len() + 4 * 3).map_err(|e| e.to_string())?;
    let mut patched = [
        &[0x5e, 0x12, 0x00, 0x20][..],
        &object("Core.FileSystem")?,
        &skip.to_le_bytes(),
        &[0, 0, 0, 0, 0],
        &call,
    ]
    .concat();
    if patched.len() > vanilla.len() {
        return Err(format!("The {path} patch does not fit"));
    }
    patched.resize(vanilla.len(), 0x0b);
    // memory size counts object refs as 8 bytes: the log holds nine, the call
    // five (FileSystem, the empty return, MapName, the struct, Settings)
    let (vanilla_memory, patched_memory) = (234, 218);
    let header = function.serial_offset + 40;
    // after Settings = GetCustomMatchSettings();
    let at = header + 8 + 12;
    let current = upk.image.get(at..at + vanilla.len());
    if upk.read_int(header + 4)? != 154
        || ![vanilla_memory, patched_memory].contains(&upk.read_int(header)?)
        || ![&vanilla[..], &patched].map(Some).contains(&current)
    {
        return Err(format!("{path} changed layout in this Rocket League version"));
    }
    let memory: i32 = if on { patched_memory } else { vanilla_memory };
    Ok(vec![
        (header, memory.to_le_bytes().to_vec()),
        (at, if on { patched } else { vanilla }),
    ])
}

/// Hebnix's LAN host settings, in the install folder.
const HOST: &str = "HbxHost.txt";
const SOLO: &str = "HbxSolo.txt";
const SOLO_GAME: &str = "HbxSoloGame.txt";
const SOLO_OPTIONS: &str = "HbxSoloOptions.txt";
const HEAT_HOST: &str = "HbxHeat.txt";
const HEAT_MARKER: &str = "HbxHeat!";
const HEAT_CLASS: &str = "TAGame.GameInfo_GodBall_TA";
const SOLO_MARKER: &[u8] = b"\x1fHbxSolo!\0";
const FREEPLAY_TAG: &[u8] = b"\x1fFreeplay\0";
/// The install folder, relative to Binaries\Win64.
const INSTALL: &str = r"..\..\";
/// Read by the first Workshop menu build, which hosted LAN on every pick.
const OLD_HOST: &str = r"..\..\HbxHost.txt";

/// The LAN host settings file.
pub fn host_path(cooked: &Path) -> PathBuf {
    cooked.parent().and_then(Path::parent).unwrap_or(cooked).join(HOST)
}

fn solo_path(cooked: &Path) -> PathBuf {
    host_path(cooked).with_file_name(SOLO)
}

pub fn read_solo(cooked: &Path) -> Option<String> {
    fs::read_to_string(solo_path(cooked)).ok()
}

pub fn read_solo_preferences(cooked: &Path) -> (bool, String) {
    if let Some(active) = read_solo(cooked) {
        return (true, active);
    }
    let parked = solo_path(cooked).with_extension("off");
    (false, fs::read_to_string(parked).unwrap_or_default())
}

pub fn store_solo_preferences(
    cooked: &Path,
    enabled: bool,
    tags: &str,
    heatseeker: bool,
) -> Result<(), String> {
    if enabled {
        return store_solo(cooked, Some(tags), heatseeker);
    }
    let parked = solo_path(cooked).with_extension("off");
    fs::write(&parked, tags).map_err(|error| format!("Could not write {}: {error}", parked.display()))?;
    store_solo(cooked, None, false)
}

pub fn store_solo(cooked: &Path, tags: Option<&str>, heatseeker: bool) -> Result<(), String> {
    let path = solo_path(cooked);
    let game = path.with_file_name(SOLO_GAME);
    let options = path.with_file_name(SOLO_OPTIONS);
    if heatseeker && tags.is_some() {
        let options_text = tags.and_then(|tags| tags.split_once('?')).map_or(String::new(), |(_, options)| options.replace('?', ","));
        super::upk_history::replace(&options, options_text.as_bytes())?;
        fs::write(&game, HEAT_CLASS).map_err(|e| format!("Could not write {}: {e}", game.display()))?;
    } else {
        if tags.is_some() {
            super::upk_history::replace(&game, b"TAGame.GameInfo_Soccar_TA")?;
        } else {
            remove_if_present(&game)?;
        }
        remove_if_present(&options)?;
    }
    match tags {
        Some(tags) => {
            let tags = tags.split('?').next().unwrap_or_default();
            super::upk_history::replace(&path, tags.as_bytes())
        }
        None => remove_if_present(&path),
    }
}

/// The built-in Free Play picker and Workshop loader pass a private marker
/// to AddGameTags to read the solo settings file. Other callers, including
/// online free play and private matches, keep the game's original behavior.
pub(super) fn edit_solo_freeplay(upk: &mut UpkPackage, freeplay: bool, workshop: bool) -> Result<bool, String> {
    const ADD_TAGS: &str = "TravelManager_TA.AddGameTags";
    const PICK_MAP: &str = "GFxData_Training_TA.PlayFreeplayMap";
    let object = |name: &str| upk.find_object(name).ok_or_else(|| format!("{name} was not found"));
    let tags = object("TravelManager_TA.AddGameTags.InCommaSeparatedTagsList")?;
    let parsed = object("TravelManager_TA.AddGameTags.ParsedArray")?;
    let game = object("TravelManager_TA.GameInfoClass")?;
    let mut vanilla = Script::new();
    vanilla.raw(&[0x1c]).object(object("Core.Object.ParseStringIntoArray")?)
        .raw(&[0x2b]).object(tags).raw(&[0x2b]).object(parsed)
        .raw(b"\x1f,\0\x27\x16\x1c").object(object("TravelManager_TA.AddGameTagsArray")?)
        .raw(&[0x2b]).object(parsed).raw(&[0x16, 0x04, 0x17, 0x04, 0x3a])
        .object(object("TravelManager_TA.AddGameTags.ReturnValue")?).raw(&[0x4c]);

    let loader = name_index(upk, NAMES[0].0).or_else(|_| name_index(upk, NAMES[0].1))?;
    let file_system = object("Core.FileSystem")?;
    let load_into = |name: &str, variable: u8, target: i32, result: i32| {
        let mut read = Script::new();
        read.raw(&[0x1b]).name(loader).raw(&[0x1f]).raw(INSTALL.as_bytes()).raw(name.as_bytes())
            .raw(&[0, variable]).object(target).raw(&[0x16]);
        let mut call = Script::new();
        call.raw(&[0x5e, 0x12, 0, 0x20]).object(file_system)
            .raw(&(read.mem_size() as u16).to_le_bytes()).object(result).raw(&[0]).append(&read);
        call
    };
    let add_options = object("TravelManager_TA.AddOptions")?;
    let bool_result = object("Core.FileSystem.LoadFileToBytes.ReturnValue")?;
    let build_patch = |with_options: bool, gated: bool| {
        let mut patched = Script::new();
        let jump = super::celebration::jump(&mut patched, 0x07, &mut Vec::new());
        patched.raw(&[0xcc, 0x2b]).object(tags).raw(SOLO_MARKER).raw(&[0x16]);
        // The hook can be installed while mutators are off. The active settings
        // file is the switch; never read custom options/game type without it.
        let disabled = if gated {
            let jump = super::celebration::jump(&mut patched, 0x07, &mut Vec::new());
            patched.append(&load_into(SOLO, 0x2b, tags, bool_result));
            Some(jump)
        } else { None };
        if with_options {
            patched.raw(&[0x0f, 0x2b]).object(tags).raw(&[0x1f, 0])
                .append(&load_into(SOLO_OPTIONS, 0x2b, tags, 0))
                .raw(&[0x1c]).object(add_options).raw(&[0x2b]).object(tags).raw(&[0x16]);
        }
        patched.raw(&[0x0f, 0x2b]).object(tags).raw(FREEPLAY_TAG)
            .append(&load_into(SOLO, 0x2b, tags, 0))
            .append(&load_into(SOLO_GAME, 0x01, game, 0));
        if let Some(disabled) = disabled {
            let done = super::celebration::jump(&mut patched, 0x06, &mut Vec::new());
            super::celebration::land(&mut patched, disabled);
            patched.raw(&[0x0f, 0x2b]).object(tags).raw(FREEPLAY_TAG);
            super::celebration::land(&mut patched, done);
        }
        super::celebration::land(&mut patched, jump);
        let jump = super::celebration::jump(&mut patched, 0x07, &mut Vec::new());
        patched.raw(&[0xcc, 0x2b]).object(tags).raw(&[0x1f]).raw(HEAT_MARKER.as_bytes()).raw(&[0, 0x16])
            .raw(b"\x0f\x2b").object(tags).raw(b"\x1fBall_God\0")
            .raw(b"\x0f\x01").object(game).raw(&[0x1f]).raw(HEAT_CLASS.as_bytes()).raw(&[0])
            .append(&load_into(HEAT_HOST, 0x2b, tags, 0));
        super::celebration::land(&mut patched, jump);
        patched.append(&vanilla);
        patched
    };
    let patched = build_patch(true, true);

    let add = export(upk, ADD_TAGS)?;
    let current = Script::of_function(&upk.image[add.serial_offset..add.serial_offset + add.serial_size])?;
    let picker = export(upk, PICK_MAP)?;
    let prefix = [&[0x1c][..], &object(ADD_TAGS)?.to_le_bytes()].concat();
    let body = &upk.image[picker.serial_offset..picker.serial_offset + picker.serial_size];
    let at = body.windows(prefix.len() + FREEPLAY_TAG.len() + 1).position(|window| {
        window.starts_with(&prefix)
            && matches!(&window[prefix.len()..window.len() - 1], FREEPLAY_TAG | SOLO_MARKER)
            && window.ends_with(&[0x16])
    }).ok_or("The Free Play picker changed layout in this Rocket League version")?;
    let at = picker.serial_offset + at + prefix.len();
    if current.bytes() != vanilla.bytes() && current.bytes() != patched.bytes()
        && current.bytes() != build_patch(false, false).bytes()
        && current.bytes() != build_patch(true, false).bytes()
    {
        return Err("AddGameTags changed layout in this Rocket League version".into());
    }
    let script = if freeplay || workshop { &patched } else { &vanilla };
    let marker = if freeplay { SOLO_MARKER } else { FREEPLAY_TAG };
    let update_picker = upk.image[at..at + marker.len()] != *marker;
    let update_tags = current.bytes() != script.bytes();
    if update_picker {
        upk.patch(at, marker)?;
    }
    if update_tags {
        replace_script(upk, ADD_TAGS, script)?;
    }
    Ok(update_picker || update_tags)
}

/// Turn LAN hosting from the Workshop menu on (with the URL text that goes
/// after the map's game tags) or off. Safe while the game runs: the file is
/// read each time a map is picked.
pub fn set_host(cooked: &Path, tags: Option<&str>) -> Result<(), String> {
    let path = host_path(cooked);
    match tags {
        Some(tags) => fs::write(&path, tags).map_err(|e| format!("Could not write {}: {e}", path.display())),
        None => remove_if_present(&path),
    }
}

fn remove_if_present(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// Where the host settings waited while hosting was off, before a right-click
/// could host without them.
fn parked_path(cooked: &Path) -> PathBuf {
    host_path(cooked).with_extension("off")
}

/// Present while a plain pick hosts a LAN match too; the map list carries it.
fn on_path(cooked: &Path) -> PathBuf {
    host_path(cooked).with_extension("on")
}

/// Whether a plain pick hosts a LAN match, as well as a right-click.
pub fn host_on(cooked: &Path) -> bool {
    on_path(cooked).exists()
}

/// The saved host settings.
pub fn read_host(cooked: &Path) -> Option<String> {
    let path = host_path(cooked);
    let text = fs::read_to_string(&path).or_else(|_| fs::read_to_string(parked_path(cooked))).ok()?;
    if text == HEAT_MARKER {
        return fs::read_to_string(path.with_file_name(HEAT_HOST)).ok();
    }
    Some(text)
}

/// Save the host settings, which a right-click always reads, and whether a
/// plain pick uses them too. Returns whether that changed.
pub fn store_host(cooked: &Path, text: &str, on: bool, heatseeker: bool) -> Result<bool, String> {
    let live = host_path(cooked);
    let heat = live.with_file_name(HEAT_HOST);
    if heatseeker {
        fs::write(&heat, text).map_err(|e| format!("Could not write {}: {e}", heat.display()))?;
    }
    fs::write(&live, if heatseeker { HEAT_MARKER } else { text })
        .map_err(|e| format!("Could not write {}: {e}", live.display()))?;
    if !heatseeker {
        remove_if_present(&heat)?;
    }
    remove_if_present(&parked_path(cooked))?;
    let changed = host_on(cooked) != on;
    if on {
        fs::write(on_path(cooked), b"").map_err(|e| e.to_string())?;
        Ok(changed)
    } else {
        remove_if_present(&on_path(cooked)).map(|()| changed)
    }
}

/// GFxData_Workshop_TA.LoadWorkshopMap, which travels to the picked map with
/// GameTags "Freeplay". A right-click passes the map's ItemPath instead of its
/// FullPath, which Hebnix sets to a path plus "?HbxHost.txt" (see list_json).
/// Patched, the game tags come from the file the path ends with:
///
///     GameTags = "HbxSolo!";
///     class'FileSystem'.static.LoadFileToString(INSTALL $ Right(TrimmedPath, 11), GameTags);
///
/// The file holds e.g. `BotsNone,PlayerCount6?Playtest?Lan?Listen`. The game
/// splits tags on commas only and joins them back into the URL, so the
/// options after the last tag land in the URL as they are, and "?HbxHost.txt"
/// is an option the game ignores. A plain pick names something like
/// "..\..\Trials1.udk", which does not exist, and a missing file leaves
/// GameTags untouched, so AddGameTags reads the solo settings or uses Freeplay.
///
/// Room for it comes from the .udk/.umap extension check, its error branch
/// and the old GameTags line. The menu only lists .udk files.
fn load_map(upk: &UpkPackage, on: bool) -> Result<Vec<(usize, Vec<u8>)>, String> {
    let path = format!("{CLASS}.LoadWorkshopMap");
    let function = export(upk, &path)?;
    let object = |path: &str| {
        upk.find_object(path)
            .map(i32::to_le_bytes)
            .ok_or_else(|| format!("{path} was not found in {PACKAGE}"))
    };
    let local = |name: &str| object(&format!("{path}.{name}"));
    let (extension, trimmed, tags) = (local("extension")?, local("TrimmedPath")?, local("GameTags")?);
    let file_system = object("Core.FileSystem")?;
    // extension = class'FileSystem'.static.GetFileExtension(TrimmedPath);
    // if (extension ~= ".udk" || extension ~= ".umap") {
    let check = [
        &[0x0f, 0x2b][..],
        &extension,
        &[0x5e, 0x12, 0x00, 0x20],
        &file_system,
        &[0x13, 0x00],
        &object("Core.FileSystem.GetFileExtension.ReturnValue")?,
        &[0x00, 0x1c],
        &object("Core.FileSystem.GetFileExtension")?,
        &[0x2b],
        &trimmed,
        &[0x16, 0x07, 0x76, 0x02, 0x84, 0xbf, 0x2b],
        &extension,
        b"\x1f.udk\0\x16\x18\x13\x00\xbf\x2b",
        &extension,
        b"\x1f.umap\0\x16\x16",
    ]
    .concat();
    let freeplay = [&[0x0f, 0x2b][..], &tags, b"\x1fFreeplay\0"].concat();
    // } else { WarnInternal("File not a udk or umap!"); }
    let error = b"\x06\x91\x02\xe8\x1fFile not a udk or umap!\0\x16".to_vec();
    let load_file = name_index(upk, NAMES[0].0)
        .or_else(|_| name_index(upk, NAMES[0].1))
        .map(|index| [index.to_le_bytes(), [0; 4]].concat())?;
    // INSTALL $ Right(TrimmedPath, 11): Concat_StrStr and Right are natives
    // 0xf8 and 0xea in this build, 0x2c an int byte
    let right = u8::try_from(HOST.len()).map_err(|e| e.to_string())?;
    let file = [&[0xf8, 0x1f], INSTALL.as_bytes(), &[0x00, 0xea, 0x2b], &trimmed, &[0x2c, right, 0x16, 0x16]].concat();
    let old_file = [&[0x1f], OLD_HOST.as_bytes(), &[0x00]].concat();
    // ClassContext(class'FileSystem'), skip (the call's size in memory, refs
    // at 8 bytes), no return value, then the call
    let statement = |file: &[u8], refs: usize, solo: bool| -> Result<Vec<u8>, String> {
        let call = [&[0x1b][..], &load_file, file, &[0x2b], &tags, &[0x16]].concat();
        let skip = u16::try_from(call.len() + 4 * refs).map_err(|e| e.to_string())?;
        let tag = if solo { SOLO_MARKER } else { FREEPLAY_TAG };
        let mut patched = [
            &[0x0f, 0x2b][..],
            &tags,
            tag,
            &[0x5e, 0x12, 0x00, 0x20],
            &file_system,
            &skip.to_le_bytes(),
            &[0, 0, 0, 0, 0],
            &call,
        ]
        .concat();
        if patched.len() > check.len() {
            return Err(format!("The {path} patch does not fit"));
        }
        patched.resize(check.len(), 0x0b);
        Ok(patched)
    };
    let patched = statement(&file, 2, false)?;
    let combined = statement(&file, 2, true)?;
    let previous = statement(&file, 2, false)?;
    let old = statement(&old_file, 1, false)?;
    // statement offsets in the code; the jumps removed with the check and its
    // else were the function's only ones
    let header = function.serial_offset + 40;
    let code = header + 8;
    let regions = [
        (code + 13, check, patched),
        (code + 186, freeplay.clone(), vec![0x0b; freeplay.len()]),
        (code + 427, error.clone(), vec![0x0b; error.len()]),
    ];
    // memory size counts object refs as 8 bytes: the check holds seven and
    // the old GameTags line one; the new lines hold five (the old build's four)
    let (vanilla_memory, patched_memory, old_memory) = (660, 648, 644);
    if upk.read_int(header + 4)? != 460
        || ![vanilla_memory, patched_memory, old_memory].contains(&upk.read_int(header)?)
        || !regions.iter().all(|(at, vanilla, patched)| {
            let current = upk.image.get(*at..*at + vanilla.len());
            current == Some(vanilla)
                || current == Some(patched)
                || (*at == code + 13 && (current == Some(&old) || current == Some(&previous) || current == Some(&combined)))
        })
    {
        return Err(format!("{path} changed layout in this Rocket League version"));
    }
    let memory: i32 = if on { patched_memory } else { vanilla_memory };
    let mut changes = vec![(header, memory.to_le_bytes().to_vec())];
    for (at, vanilla, patched) in regions {
        changes.push((at, if on { patched } else { vanilla }));
    }
    Ok(changes)
}

pub(super) fn tagame_values(upk: &UpkPackage, on: bool) -> Result<Vec<(usize, Vec<u8>)>, String> {
    let mut changes = values(upk, &locate(upk)?, on)?;
    changes.extend(names(upk, on)?);
    changes.extend(load_all(upk, on)?);
    changes.extend(avatar_name(upk, on)?);
    changes.extend(load_map(upk, on)?);
    changes.extend(create_match(upk, false)?);
    Ok(changes)
}

/// Earlier versions retyped DownloadedWorkshopData.Preview from
/// Texture2DDynamic to Texture so the ini could name a cooked texture. That
/// never loaded, so it is only ever undone now.
fn engine_values(upk: &UpkPackage, on: bool) -> Result<Vec<(usize, Vec<u8>)>, String> {
    let preview = export(upk, "OnlineSubsystem.DownloadedWorkshopData.Preview")?;
    // the property header is 40 bytes, then its GFx name string, then the class
    let name = upk.read_int(preview.serial_offset + 40)?;
    let at = preview.serial_offset + 44 + usize::try_from(name).map_err(|e| e.to_string())?;
    let class = |name: &str| {
        upk.find_object(name)
            .filter(|i| *i > 0 && upk.class_of(&upk.exports[*i as usize - 1]) == "Class")
            .ok_or_else(|| format!("{name} was not found in {ENGINE}"))
    };
    let (dynamic, texture) = (class("Texture2DDynamic")?, class("Texture")?);
    if strip(&upk.class_of(preview)) != "ObjectProperty"
        || ![dynamic, texture].contains(&upk.read_int(at)?)
    {
        return Err("DownloadedWorkshopData.Preview changed layout".into());
    }
    Ok(vec![(at, if on { texture } else { dynamic }.to_le_bytes().to_vec())])
}

fn is_patched(upk: &UpkPackage, values: Values) -> Result<bool, String> {
    Ok(values(upk, true)?
        .iter()
        .all(|(at, bytes)| upk.image[*at..*at + bytes.len()] == bytes[..]))
}

/// Check the loader and menu visibility directly. The avatar patch can
/// replace OnAvatarPersonaHandler without changing either of these hooks.
pub fn status(cooked: &Path) -> Result<bool, String> {
    let upk = UpkPackage::load(&game_path::resolve(cooked, PACKAGE))?;
    status_in(&upk)
}

pub(super) fn status_in(upk: &UpkPackage) -> Result<bool, String> {
    let menu = values(upk, &locate(upk)?, true)?;
    if !menu.iter().all(|(at, bytes)| upk.image.get(*at..*at + bytes.len()) == Some(bytes.as_slice())) {
        return Ok(false);
    }
    // The verifier accepts earlier loader implementations. If the live
    // function differs from the validated vanilla bytes, a loader is active.
    Ok(load_all(&upk, false)?.iter().any(|(at, bytes)| {
        upk.image.get(*at..*at + bytes.len()) != Some(bytes.as_slice())
    }))
}

fn set_live(cooked: &Path, file: &str, values: Values, on: bool) -> Result<(), String> {
    if file == PACKAGE {
        return super::profile_pictures::edit_workshop(cooked, values, on);
    }
    let live = game_path::resolve(cooked, file);
    let mut upk = UpkPackage::load(&live)?;
    let changes = values(&upk, on)?;
    if changes
        .iter()
        .all(|(at, bytes)| upk.image[*at..*at + bytes.len()] == bytes[..])
    {
        return Ok(());
    }
    for (at, bytes) in &changes {
        upk.patch(*at, bytes)?;
    }
    let temp = cooked.join(format!("{file}.workshop.tmp"));
    upk.save_fast(&temp)?;
    let check = UpkPackage::load(&temp).and_then(|saved| Ok(is_patched(&saved, values)? == on));
    if check != Ok(true) {
        let _ = fs::remove_file(&temp);
        return Err(format!("Patched {file} failed validation: {check:?}"));
    }
    let copied = fs::rename(&temp, &live);
    let _ = fs::remove_file(&temp);
    copied
        .map(|_| ())
        .map_err(|e| format!("Could not write {file}: {e}"))
}

fn set_all(cooked: &Path, on: bool) -> Result<(), String> {
    set_all_with_lan(cooked, on, None).map(|_| ())
}

/// `set_all`, also setting the Workshop LAN mode in the same TAGame.upk
/// write. Returns the LAN error, if that part could not be applied.
fn set_all_with_lan(cooked: &Path, on: bool, lan_mode: Option<&str>) -> Result<Option<String>, String> {
    let lan = super::profile_pictures::edit_workshop_with_lan(cooked, tagame_values, on, lan_mode)?;
    // loading Engine.upk is slow and the old patch only needs undoing once
    let marker = cooked.join("Backups").join("workshop-engine-clean");
    if marker.is_file() {
        return Ok(lan);
    }
    set_live(cooked, ENGINE, engine_values, false)?;
    if fs::create_dir_all(marker.parent().unwrap_or(cooked)).is_ok() {
        let _ = fs::write(marker, b"");
    }
    Ok(lan)
}

fn ini_path() -> Result<PathBuf, String> {
    hebnix_sdk::utils::paths::documents_dir()
        .map(|d| d.join("My Games/Rocket League/TAGame/Config/TARLBot.ini"))
        .ok_or_else(|| "Could not find the Documents folder".into())
}

fn quote(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

/// Replace this feature's section of an ini, keeping everything else.
fn with_section(ini: &str, maps: &[WorkshopMap], lan: &[LanFields]) -> String {
    let newline = if ini.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = Vec::new();
    let mut inside = false;
    for line in ini.lines() {
        if line.trim_start().starts_with('[') {
            inside = line.trim().eq_ignore_ascii_case(SECTION);
        }
        if !inside {
            out.push(line.to_string());
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    if !maps.is_empty() {
        out.push(String::new());
        out.push(SECTION.to_string());
        for (map, lan) in maps.iter().zip(lan) {
            let author = if map.author.is_empty() { "Local" } else { &map.author };
            out.push(format!(
                "Items=(ItemID={},Title=\"{}\",Description=\"{}\",AuthorName=\"{}\",ItemPath=\"{}\",Filename=\"{}\",FullPath=\"{}\",PreviewURL=\"{}\")",
                map.id,
                quote(&map.title),
                quote(&map.description),
                quote(author),
                quote(&lan.item_path),
                quote(&lan.flags),
                quote(&map.path.to_string_lossy()),
                quote(&map.preview_url),
            ));
        }
    }
    let mut text = out.join(newline);
    text.push_str(newline);
    text
}

/// The list file LoadAllWorkshopMapData reads, under the install's TAGame.
fn list_path(cooked: &Path) -> PathBuf {
    // LIST is a game-side Windows path; split on backslashes so this also
    // works where `\` is not a path separator.
    cooked.parent().unwrap_or(cooked).join(LIST.rsplit('\\').next().unwrap_or(LIST))
}

/// What the menu's code reads from the fields the list does not otherwise
/// use. ItemPath is what a right-click loads: the map's LAN slot copy, or the
/// map itself, with the host settings file named at the end. Filename holds
/// flags: "t" when the slot copy is ready, "h" when a plain pick hosts too.
struct LanFields {
    item_path: String,
    flags: String,
}

fn lan_fields(cooked: &Path, maps: &[WorkshopMap]) -> Vec<LanFields> {
    let on = host_on(cooked);
    let next = NEXT.lock().map(|n| n.clone()).unwrap_or_default();
    maps.iter()
        .map(|map| {
            let slot = super::workshop_slots::filled(cooked, &map.path);
            let in_slot = slot.is_some();
            let lan = slot.unwrap_or_else(|| map.path.clone());
            let mut flags = String::new();
            // the menu loads the slot copy of a map flagged "t"; for any other map
            // it asks Hebnix to make the copy (HBXHOSTREQ) and never loads the map itself
            if in_slot {
                flags.push('t');
            }
            if on {
                flags.push('h');
            }
            if map.path == next {
                flags.push('n');
            }
            LanFields { item_path: format!("{}?{HOST}", lan.display()), flags }
        })
        .collect()
}

/// {"Items":[...]} for DecodeObject, field names as in DownloadedWorkshopData.
fn list_json(maps: &[WorkshopMap], lan: &[LanFields], downloads: &[Downloadable]) -> String {
    let mut items: Vec<_> = maps
        .iter()
        .zip(lan)
        .map(|(map, lan)| {
            serde_json::json!({
                "ItemID": map.id,
                "Title": map.title,
                "Description": map.description,
                "AuthorName": if map.author.is_empty() { "Local" } else { &map.author },
                "ItemPath": lan.item_path,
                "Filename": lan.flags,
                "FullPath": map.path.to_string_lossy(),
                "PreviewURL": map.preview_url,
            })
        })
        .collect();
    // "D" in Filename marks a row only the menu's downloader shows; FullPath is the catalogue id it asks for
    for map in downloads {
        let dir = map_dir_name(&map.id);
        if maps.iter().any(|m| m.path.parent().and_then(|p| p.file_name()).is_some_and(|n| *n == *dir)) {
            continue;
        }
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&map.id, &mut hash);
        items.push(serde_json::json!({
            "ItemID": std::hash::Hasher::finish(&hash) >> 11,
            "Title": map.title,
            "Description": map.description,
            // the downloader grid shows "Submitted by" and this, so the count rides along
            "AuthorName": format!(
                "{}  -  {}",
                if map.author.is_empty() { "Hebnix" } else { &map.author },
                match map.downloads {
                    1 => "1 download".to_string(),
                    n => format!("{n} downloads"),
                }
            ),
            "ItemPath": "",
            "Filename": "D",
            "FullPath": map.id,
            "PreviewURL": if !map.preview_url.is_empty() { crate::preview_server::url(&map.id) } else { String::new() },
        }));
    }
    serde_json::json!({ "Items": items }).to_string()
}

/// Rewrite the menu's map list. Safe while the game runs: the game reads the
/// ini at start-up and the json each time the menu opens.
pub fn write_list(cooked: &Path, maps: &[WorkshopMap]) -> Result<(), String> {
    static LIST_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LIST_WRITE.lock().map_err(|error| error.to_string())?;
    let _ = fs::remove_file(cooked.parent().unwrap_or(cooked).join("HebnixWorkshop.json"));
    let lan = lan_fields(cooked, maps);
    let downloads = if downloader_on(cooked) { DOWNLOADABLE.lock().map(|l| l.clone()).unwrap_or_default() } else { Vec::new() };
    let json = list_json(maps, &lan, &downloads);
    super::upk_history::replace(&list_path(cooked), json.as_bytes())?;
    write_workshop_ini(&ini_path()?, maps, &lan)
}

fn write_workshop_ini(path: &Path, maps: &[WorkshopMap], lan: &[LanFields]) -> Result<(), String> {
    let config_error = |error| format!("Workshop config {}: {error}", path.display());
    for _ in 0..2 {
        match fs::read_to_string(path) {
            Ok(old) => {
                let updated = with_section(&old, maps, lan);
                return super::upk_history::replace(path, updated.as_bytes());
            }
            Err(error) if error.kind() == ErrorKind::NotFound && maps.is_empty() => return Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(config_error(error)),
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(config_error)?;
        }
        match fs::OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(mut file) => {
                return file.write_all(with_section("", maps, lan).as_bytes()).map_err(config_error);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(config_error(error)),
        }
    }
    Err(format!("Workshop config {} could not be opened after creation was attempted", path.display()))
}

pub fn apply(
    cooked: &Path,
    backups: &Path,
    folder: &Path,
    maps: &[WorkshopMap],
) -> Result<String, String> {
    if hebnix_sdk::process::is_rocket_league_running() {
        return Err("Close Rocket League before enabling the Workshop menu.".into());
    }
    super::backup_guard::check_install(cooked, backups)?;
    write_list(cooked, maps)?;
    // peers' map names and joining their custom maps come with the menu, in
    // the same TAGame.upk write
    let lan = match set_all_with_lan(cooked, true, Some("join"))? {
        Some(error) => Err(error),
        None => Ok(()),
    };
    // the menu works without the LAN controls, so a movie that can't be patched only costs those
    let ui = super::workshop_menu_ui::apply(cooked, backups);
    super::item_name::workshop_description(cooked, backups, true)?;
    let _ = fs::remove_dir_all(cooked.join(OLD_PREVIEWS));
    fs::create_dir_all(backups).map_err(|e| e.to_string())?;
    fs::write(backups.join(ENABLED), folder.to_string_lossy().as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(format!(
        "Workshop menu enabled with {} maps, {} with previews{}",
        maps.len(),
        maps.iter().filter(|m| !m.preview_url.is_empty()).count(),
        ui.err().map(|e| format!(" (LAN controls not added: {e})")).unwrap_or_default()
            + &lan.err().map(|e| format!(" (peer maps not enabled: {e})")).unwrap_or_default()    ))
}

/// Keep native heap faults during package work outside the running UI process.
pub fn restore_from_dashboard(cooked: &Path, backups: &Path) -> Result<String, String> {
    #[cfg(not(target_os = "windows"))]
    { restore(cooked, backups) }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let reply = std::env::temp_dir().join(format!("hebnix-workshop-result-{:032x}.json", rand::random::<u128>()));
        super::job_progress::working("Uninstalling Workshop Maps");
        let status = std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
            .arg("--workshop-uninstall-worker").arg(cooked).arg(backups).arg(&reply)
            .creation_flags(0x08000000)
            .status().map_err(|e| format!("Could not start Workshop uninstall worker: {e}"))?;
        let response = fs::read(&reply);
        let _ = fs::remove_file(&reply);
        if !status.success() {
            return Err(format!("Workshop uninstall worker stopped ({status}). Hebnix is still running; check the Console before retrying."));
        }
        serde_json::from_slice::<Result<String, String>>(&response.map_err(|e| format!("Workshop uninstall returned no result: {e}"))?)
            .map_err(|e| format!("Invalid Workshop uninstall result: {e}"))?
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn handle_uninstall_worker() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--workshop-uninstall-worker")) { return false; }
    let (Some(cooked), Some(backups), Some(reply)) = (args.next(), args.next(), args.next()) else { return true; };
    // Do not initialize windows, overlays, startup reconciliation or automatic cleanup.
    super::job_progress::mute_this_thread();
    let outcome = std::panic::catch_unwind(|| restore(Path::new(&cooked), Path::new(&backups)))
        .unwrap_or_else(|_| Err("Workshop uninstall worker panicked while removing the patch.".into()));
    if let Ok(bytes) = serde_json::to_vec(&outcome) { let _ = fs::write(reply, bytes); }
    true
}

pub fn restore(cooked: &Path, backups: &Path) -> Result<String, String> {
    restore_with_list(cooked, backups, || write_list(cooked, &[]))
}

fn restore_with_list(cooked: &Path, backups: &Path, clear_list: impl FnOnce() -> Result<(), String>) -> Result<String, String> {
    if hebnix_sdk::process::is_rocket_league_running() {
        return Err("Close Rocket League before restoring the Workshop menu.".into());
    }
    super::backup_guard::check_install(cooked, backups)?;
    super::workshop_lan_trial::set_mode(cooked, "off")?;
    super::item_name::workshop_description(cooked, backups, false)?;
    set_all(cooked, false)?;
    super::workshop_host::restore(cooked)?;
    super::workshop_menu_ui::restore(cooked, backups)?;
    clear_list()?;
    let _ = fs::remove_file(list_path(cooked));
    let _ = fs::remove_file(host_path(cooked));
    remove_if_present(&host_path(cooked).with_file_name(HEAT_HOST))?;
    let _ = fs::remove_file(parked_path(cooked));
    let _ = fs::remove_dir_all(cooked.join(OLD_PREVIEWS));
    let _ = fs::remove_file(backups.join(ENABLED));
    let _ = fs::remove_file(backups.join(DOWNLOADER));
    Ok("Workshop menu restored".into())
}

pub fn update_downloader(cooked: &Path) -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() {
        return Err("Close Rocket League before changing the downloader.".into());
    }
    super::workshop_menu_ui::update_downloader(cooked, &cooked.join("Backups"))
}

/// Put the current in-game menu movie in when the menu is on, so a newer Hebnix's
/// downloader shows up without clicking Enable again. Skipped while the game runs.
/// Err carries a message to show the player.
pub fn upgrade_movie(cooked: &Path) -> Result<(), String> {
    let backups = cooked.join("Backups");
    if !status(cooked).unwrap_or(false) {
        return Ok(());
    }
    // the game holds the package; the next start with it closed puts the new menu in
    if hebnix_sdk::process::is_rocket_league_running() {
        return Ok(());
    }
    if super::backup_guard::update_required(cooked)? {
        return Err("Rocket League files changed. Run repatch in the Hebnix Console before updating the Workshop patch.".into());
    }
    super::backup_guard::check_install(cooked, &backups)?;
    set_live(cooked, PACKAGE, tagame_values, true)?;
    super::workshop_menu_ui::apply(cooked, &backups)
}

pub(super) fn migrate_solo_preferences(cooked: &Path) -> Result<(), String> {
    if let Some(tags) = read_solo(cooked)
        && tags.contains('?')
        && solo_path(cooked).with_file_name(SOLO_GAME).is_file()
    {
        store_solo(cooked, Some(&tags), true)?;
    }
    Ok(())
}

/// Put the patch back after another feature rewrote TAGame.upk from a backup.
pub fn reapply(cooked: &Path, backups: &Path) -> Result<(), String> {
    if backups.join(ENABLED).is_file() {
        let lan = super::workshop_lan_trial::enabled_mode(cooked);
        let lan_error =
            super::profile_pictures::edit_workshop_with_lan(cooked, tagame_values, true, lan.as_deref())?;
        let _ = super::workshop_menu_ui::apply(cooked, backups);
        if let Some(error) = lan_error {
            return Err(error);
        }
    }
    Ok(())
}

/// Put an enabled menu back when TAGame.upk lost it, e.g. after verifying the game.
pub fn reapply_if_missing(cooked: &Path) -> Result<(), String> {
    let backups = cooked.join("Backups");
    if !backups.join(ENABLED).is_file() { return Ok(()); }
    let mut package = UpkPackage::load(&game_path::resolve(cooked, PACKAGE))?;
    if status_in(&package)? && super::workshop_host::freeplay_patch_intact_in(&mut package) { return Ok(()); }
    drop(package);
    reapply(cooked, &backups)
}

pub(super) fn recover_after_update(cooked: &Path, archive: &Path) -> Result<(), String> {
    let backups = cooked.join("Backups");
    let source = archive.join(ENABLED);
    if !source.is_file() {
        return Ok(());
    }
    let folder = fs::read_to_string(&source).map_err(|error| error.to_string())?;
    super::backup_guard::check_install(cooked, &backups)?;
    set_downloader(cooked, archive.join(DOWNLOADER).is_file() || downloader_on(cooked))?;
    set_all(cooked, true)?;
    super::workshop_menu_ui::apply(cooked, &backups)?;
    super::workshop_lan_trial::recover_after_update(cooked, archive)?;
    super::item_name::workshop_description(cooked, &backups, true)?;
    if !list_path(cooked).is_file() {
        crate::ui::workshop::ingame_menu::refresh(cooked)?;
    }
    super::upk_history::replace(&backups.join(ENABLED), folder.as_bytes())
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore]
    fn dashboard_workshop_uninstall_on_copy() {
        let source = std::path::PathBuf::from(std::env::var("HEBNIX_INSTALLED_COOKED").unwrap());
        let root = std::env::temp_dir().join(format!("hebnix-uninstall-{:032x}", rand::random::<u128>()));
        let cooked = root.join("TAGame/CookedPCConsole");
        let backups = cooked.join("Backups");
        fs::create_dir_all(&backups).unwrap();
        fs::create_dir_all(root.join("Binaries/Win64")).unwrap();
        let exe = source.parent().unwrap().parent().unwrap().join("Binaries/Win64/RocketLeague.exe");
        fs::copy(exe, root.join("Binaries/Win64/RocketLeague.exe")).unwrap();
        for name in ["TAGame.upk", "Engine.upk", "GFX_WorkshopMenu_SF.upk", "GFX_ServerBrowserMenu_SF.upk", "Coalesced_INT.bin"] {
            if source.join(name).is_file() { fs::copy(source.join(name), cooked.join(name)).unwrap(); }
        }
        for entry in fs::read_dir(source.join("Backups")).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() { fs::copy(entry.path(), backups.join(entry.file_name())).unwrap(); }
        }
        let result = restore_with_list(&cooked, &backups, || Ok(()));
        println!("Workshop uninstall result: {result:?}");
        assert!(result.is_ok());
        assert!(!status(&cooked).unwrap());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn workshop_freeplay_settings_are_off_until_explicitly_enabled() {
        let root = std::env::temp_dir().join(format!("hebnix-solo-gate-{:032x}", rand::random::<u128>()));
        let cooked = root.join("TAGame/CookedPCConsole");
        fs::create_dir_all(&cooked).unwrap();
        assert_eq!(read_solo_preferences(&cooked), (false, String::new()));
        store_solo_preferences(&cooked, false, "Freeplay,BallMaxSpeedSlow", false).unwrap();
        assert!(read_solo(&cooked).is_none());
        assert_eq!(read_solo_preferences(&cooked), (false, "Freeplay,BallMaxSpeedSlow".into()));
        store_solo_preferences(&cooked, true, "Freeplay,BallMaxSpeedSlow", false).unwrap();
        assert!(read_solo_preferences(&cooked).0);
        store_solo_preferences(&cooked, false, "Freeplay,BallMaxSpeedSlow", false).unwrap();
        assert!(read_solo(&cooked).is_none());
        assert!(!solo_path(&cooked).with_file_name(SOLO_GAME).exists());
        assert!(!solo_path(&cooked).with_file_name(SOLO_OPTIONS).exists());
        assert!(!cooked.join("TAGame.upk").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn list_path_is_hbxws_json_beside_cooked() {
        let cooked = std::path::Path::new("/game/TAGame/CookedPCConsole");
        assert_eq!(super::list_path(cooked), std::path::Path::new("/game/TAGame/HbxWS.json"));
    }

    #[test]
    fn legacy_maps_move_into_mods_without_replacing() {
        let game = std::env::temp_dir().join(format!("hebnix-legacy-{}", std::process::id()));
        let cooked = game.join("CookedPCConsole");
        let legacy = game.join(LEGACY_MAPS_FOLDER);
        fs::create_dir_all(legacy.join("hebnix_1")).unwrap();
        fs::create_dir_all(legacy.join("hebnix_2")).unwrap();
        fs::write(legacy.join("hebnix_1").join("a.udk"), b"old").unwrap();
        fs::create_dir_all(maps_folder(&cooked).join("hebnix_2")).unwrap();
        fs::write(maps_folder(&cooked).join("hebnix_2").join("b.udk"), b"kept").unwrap();
        move_legacy_maps(&cooked);
        assert_eq!(fs::read(maps_folder(&cooked).join("hebnix_1").join("a.udk")).unwrap(), b"old");
        assert_eq!(fs::read(maps_folder(&cooked).join("hebnix_2").join("b.udk")).unwrap(), b"kept");
        assert!(legacy.join("hebnix_2").exists());
        fs::remove_dir_all(game).unwrap();
    }

    use super::*;

    #[test]
    fn section_is_replaced_and_escaped() {
        let ini = "[TAGame.RLBot_Util_TA]\r\nPacketSendRate=60\r\n\r\n[TAGame.GFxData_Workshop_TA]\r\nItems=(old)\r\n\r\n[IniVersion]\r\n0=1\r\n";
        let maps = [WorkshopMap {
            id: 7,
            title: "A \"b\"".into(),
            author: String::new(),
            description: String::new(),
            path: PathBuf::from(r"E:\maps\7\n.udk"),
            preview_url: "https://x/p.png".into(),
        }];
        let lan = [LanFields { item_path: format!("{}?{HOST}", maps[0].path.display()), flags: "t".into() }];
        let out = with_section(ini, &maps, &lan);
        let json: serde_json::Value = serde_json::from_str(&list_json(&maps, &lan, &[])).unwrap();
        assert_eq!(json["Items"][0]["Filename"], "t");
        assert_eq!(json["Items"][0]["FullPath"], r"E:\maps\7\n.udk");
        assert_eq!(json["Items"][0]["AuthorName"], "Local");
        assert!(!out.contains("Items=(old)"));
        assert!(out.contains("[IniVersion]\r\n0=1\r\n\r\n[TAGame.GFxData_Workshop_TA]\r\n"));
        assert!(out.contains(r#"Title="A \"b\"""#));
        assert!(out.contains(r#"AuthorName="Local""#));
        assert!(out.contains(r#"FullPath="E:\\maps\\7\\n.udk",PreviewURL="https://x/p.png")"#));
        assert_eq!(
            with_section(&out, &[], &[]),
            "[TAGame.RLBot_Util_TA]\r\nPacketSendRate=60\r\n\r\n[IniVersion]\r\n0=1\r\n"
        );
    }

    /// Patch and unpatch a copy of the real package. Run explicitly with
    /// HEBNIX_WORKSHOP_TEST_SOURCE set to a TAGame.upk.
    #[test]
    #[ignore]
    fn real_package_roundtrip() {
        use sha2::{Digest, Sha256};
        let source = PathBuf::from(std::env::var("HEBNIX_WORKSHOP_TEST_SOURCE").unwrap());
        let cooked = std::env::temp_dir().join(format!("hebnix-workshop-test-{}", rand::random::<u64>()));
        fs::create_dir_all(&cooked).unwrap();
        fs::copy(&source, cooked.join(PACKAGE)).unwrap();
        let engine = source.with_file_name(ENGINE);
        let engine = if engine.is_file() { engine }
            else { source.parent().unwrap().parent().unwrap().join(ENGINE) };
        fs::copy(engine, cooked.join(ENGINE)).unwrap();
        set_all(&cooked, false).unwrap();
        let snapshot = |file| {
            let package = UpkPackage::load(&cooked.join(file)).unwrap();
            let exports: Vec<_> = package.exports.iter().map(|export| {
                Sha256::digest(&package.image[export.serial_offset..export.serial_offset + export.serial_size])
            }).collect();
            (package.names, exports)
        };
        let vanilla = [PACKAGE, ENGINE].map(snapshot);
        assert!(!status(&cooked).unwrap());
        set_all(&cooked, true).unwrap();
        assert!(status(&cooked).unwrap());
        let mut installed = UpkPackage::load(&cooked.join(PACKAGE)).unwrap();
        assert!(!edit_solo_freeplay(&mut installed, true, true).unwrap());
        drop(installed);
        set_all(&cooked, false).unwrap();
        assert!(!status(&cooked).unwrap());
        assert!([PACKAGE, ENGINE].map(snapshot) == vanilla);

        // One combined write must give the same package as the menu edit
        // followed by a separate LAN set_mode.
        set_all(&cooked, true).unwrap();
        super::super::workshop_lan_trial::set_mode(&cooked, "join").unwrap();
        let sequential = snapshot(PACKAGE);
        super::super::workshop_lan_trial::set_mode(&cooked, "off").unwrap();
        set_all(&cooked, false).unwrap();
        assert!(snapshot(PACKAGE) == vanilla[0]);
        assert_eq!(set_all_with_lan(&cooked, true, Some("join")).unwrap(), None);
        assert!(snapshot(PACKAGE) == sequential);
        assert!(super::super::workshop_lan_trial::enabled(&cooked));
        // Nothing left to do: a second combined call must not rewrite the package.
        let before = fs::metadata(cooked.join(PACKAGE)).unwrap().modified().unwrap();
        assert_eq!(set_all_with_lan(&cooked, true, Some("join")).unwrap(), None);
        assert_eq!(fs::metadata(cooked.join(PACKAGE)).unwrap().modified().unwrap(), before);
        super::super::workshop_lan_trial::set_mode(&cooked, "off").unwrap();
        set_all(&cooked, false).unwrap();
        assert!(snapshot(PACKAGE) == vanilla[0]);
        let _ = fs::remove_dir_all(&cooked);
    }
}

