//! Local scoreboard hook. Each edit appends before the final return so all
//! original jump destinations are adjusted when extending anonymized paths.
use super::*;
use native::{call, conditional, text, virtual_call};
const SLOT: &str = "SpecialEventData";
const LOAD: &str = "loadFileToString"; // UE FNames are case insensitive; Workshop owns its own slot.
// FName lookup is case-insensitive in UE. These spellings keep the
// existing hook operands and record the individual choices in TAGame.upk.
const MMR_SLOT: &str = "loadFileToStrinG";
const NAMES_SLOT: &str = "loadFileToStriNg";
const BOTH_SLOT: &str = "loadFileToStriNG";
const PATCHED_SLOTS: [&str; 4] = [LOAD, MMR_SLOT, NAMES_SLOT, BOTH_SLOT];
thread_local! { static LIVE_BUILD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

#[derive(Clone, Copy, Default)]
pub struct Options {
    pub show_mmr: bool,
    pub unanonymize: bool,
}

const NAME: &str = "GFxData_PRI_TA.UpdatePlayerName";
const DATA: &str = "GFxData_PRI_TA.UpdatePRIData";
const TITLE: &str = "GFxData_PRI_TA.SetPlayerTitle";
/// Asked by the scoreboard, avatars, chat and nameplates before hiding a player.
const REVEAL: &str = "PRI_TA.ShouldAnonymize";
/// Path, ScriptMemorySize and ScriptSerialSize of each stock function.
const SPECS: [(&str, usize, usize); 3] = [(TITLE, 569, 357), (NAME, 436, 296), (DATA, 947, 611)];

/// Whether a function is free of our hooks and still has the layout they patch.
/// Read from the script itself: a game update rebuilds the references around it,
/// so the bytes of an unchanged function differ from build to build.
fn is_stock(path: &str, memory: usize, storage: usize, payload: &[u8]) -> bool {
    let size = |at: usize| payload.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    if size(40) != Some(memory) || size(44) != Some(storage) {
        return false;
    }
    let Some(script) = payload.get(48..48 + storage) else { return false };
    let at = |offset: usize, expected: &[u8]| script.get(offset..offset + expected.len()) == Some(expected);
    // Every one ends `return; end of script`. The other offsets are the jumps and
    // the statement boundary which `payload` rewrites.
    at(storage - 3, &[4, 11, 0x4c])
        && match path {
            TITLE => at(59, &[7, 171, 0]) && at(109, &[4, 11]) && at(149, &[7, 95, 1]) && at(223, &[7, 196, 1]),
            NAME => at(204, &348u16.to_le_bytes()) && at(238, &[4, 11]),
            _ => true,
        }
}

fn concat(left: Code, right: Code) -> Code {
    Code::raw(&[0xf8])
        .then(left)
        .then(right)
        .then(Code::raw(&[0x16]))
}

fn lookup(p: &UpkPackage, playlist: Code, scratch: Code) -> Result<Code, String> {
    let key = if playlist.bytes == text("name").bytes { "scoreboard.names" } else { "scoreboard.mmr" };
    let pri = variable(p, 1, "GFxData_PRI_TA.PRI")?;
    let event = field(p, pri.clone(), "PRI_TA.GameEvent")?;
    let world = field(p, pri, "Engine.Actor.WorldInfo")?;
    let gri = Code::raw(&[0x2e])
        .reference(object(p, "GRI_TA")?)
        .then(field(p, world, "Engine.WorldInfo.GRI")?);
    // Same online/LAN distinction as MatchStatsExporter_TA.GetMatchGUID.
    let lan = context(
        event,
        virtual_call(p, "IsPlayingLan", Code::default())?,
        object(p, "GameEvent_TA.IsPlayingLan.ReturnValue")?,
    )?;
    let guid = conditional(
        lan,
        field(p, gri.clone(), "GRI_TA.LanMatchGUID")?,
        field(p, gri, "ProjectX.GRI_X.MatchGUID")?,
    )?;
    let mut id = variable(p, 1, "GFxData_PRI_TA.PlayerIDString")?;
    for delimiter in ["|", "/", "\\", ":"] {
        // Native Repl(str, match, replacement, optional caseSensitive).
        id = Code::raw(&[0xc9])
            .then(id)
            .then(text(delimiter))
            .then(text("_"))
            .then(Code::raw(&[0x48, 0x16]));
    }
    let mut path = text(r"..\..\TAGame\HebnixScoreboard\m_");
    for part in [guid, text("_"), id, text("_"), playlist, text(".mmr")] {
        path = concat(path, part);
    }
    let read = static_context(
        p,
        "Core.FileSystem",
        virtual_call(p, LOAD, path.then(scratch))?,
        object(p, "Core.FileSystem.LoadFileToBytes.ReturnValue")?,
    )?;
    if !LIVE_BUILD.with(|live| live.get()) { return Ok(read); }
    let gate = crate::live_cosmetics::flag(&p.inner, key)?;
    conditional(Code { bytes: gate.bytes().to_vec(), refs: gate.refs() }, read, Code::raw(&[0x28]))
}

fn additions(p: &UpkPackage, path: &str, start: usize, version: u8) -> Result<Code, String> {
    if path == DATA {
        // Refresh after stats/ping changes so an asynchronous lookup can arrive
        // after the row was created. Bots use their own name handler.
        let bot = field(
            p,
            variable(p, 1, "GFxData_PRI_TA.PRI")?,
            "Engine.PlayerReplicationInfo.bBot",
        )?;
        return branch(
            Code::raw(&[0x81]).then(bot).then(Code::raw(&[0x16])),
            call(p, NAME, Code::default())?,
            start,
        );
    }
    let event = field(p, variable(p, 1, "GFxData_PRI_TA.PRI")?, "PRI_TA.GameEvent")?;
    let playlist = context(
        event,
        call(p, "GameEvent_TA.GetPlaylist", Code::default())?,
        object(p, "GameEvent_TA.GetPlaylist.ReturnValue")?,
    )?;
    let number = field(p, playlist, "ProjectX.GameSettingPlaylist_X.PlaylistId")?;
    let scratch = variable(
        p,
        0x2b,
        "GFxData_PRI_TA.UpdatePlayerName.NoneCoalescing_0x1",
    )?;
    let name = variable(p, 1, "GFxData_PRI_TA.PlayerName")?;
    let clear = Code::raw(&[0x0f]).then(scratch.clone()).then(text(""));
    let primary = lookup(p, Code::raw(&[0x38, 0x53]).then(number), scratch.clone())?;
    let fallback = lookup(p, text(if version >= 3 { "selected" } else { "11" }), scratch.clone())?;
    let missing = Code::raw(&[0x81]).then(primary).then(Code::raw(&[0x16]));
    let retry = branch(missing, fallback, start + clear.memory())?;
    Ok(clear
        .then(retry)
        .then(Code::raw(&[0x0f]))
        .then(name.clone())
        .then(concat(scratch, name)))
}

fn branch(condition: Code, body: Code, start: usize) -> Result<Code, String> {
    validate(&condition)?;
    validate(&body)?;
    let end =
        u16::try_from(start + 3 + condition.memory() + body.memory()).map_err(|e| e.to_string())?;
    Ok(Code::raw(&[7])
        .then(Code::raw(&end.to_le_bytes()))
        .then(condition)
        .then(body))
}

/// Whether an export payload holds an FName with this name index. A Function
/// starts with 48 bytes of object references and sizes, which can equal a name
/// index by chance.
fn payload_uses_name(payload: &[u8], index: usize, function: bool) -> bool {
    let skip = if function { 48 } else { 0 };
    payload.get(skip..).unwrap_or_default().windows(8).any(|w| {
        w[..4] == (index as u32).to_le_bytes()
            && matches!(
                u32::from_le_bytes(w[4..].try_into().unwrap()),
                0..=1000 | u32::MAX
            )
    })
}

fn checked_slot(p: &UpkPackage) -> Result<(usize, bool), String> {
    if let Some(i) = p
        .names
        .iter()
        .position(|s| PATCHED_SLOTS.contains(&s.as_str()))
    {
        return Ok((i, true));
    }
    let i = p
        .names
        .iter()
        .position(|s| s == SLOT)
        .ok_or("Scoreboard name slot unavailable")?;
    // Guard the researched slot against future builds or third-party patches.
    if p.import_debug()
        .iter()
        .any(|(a, b, c)| [a, b, c].iter().any(|s| s.contains(SLOT)))
        || p.exports.iter().any(|e| {
            e.object_name.name_index == i
                || payload_uses_name(
                    &p.image[e.serial_offset..e.serial_offset + e.serial_size],
                    i,
                    super::super::upk_package::strip(&p.class_of(e)) == "Function",
                )
        })
    {
        return Err("The scoreboard name slot is in use".into());
    }
    Ok((i, false))
}

fn name_override(p: &UpkPackage, start: usize) -> Result<Code, String> {
    let scratch = variable(
        p,
        0x2b,
        "GFxData_PRI_TA.UpdatePlayerName.NoneCoalescing_0x1",
    )?;
    let name = variable(p, 1, "GFxData_PRI_TA.PlayerName")?;
    branch(
        lookup(p, text("name"), scratch.clone())?,
        Code::raw(&[0x0f]).then(name).then(scratch),
        start,
    )
}

fn early_name(p: &UpkPackage, version: u8) -> Result<Code, String> {
    let rename = name_override(p, 346)?;
    if version < 2 {
        return Ok(rename);
    }
    let mmr = additions(p, NAME, 346 + rename.memory(), version)?;
    Ok(rename.then(mmr))
}
fn version_additions(
    p: &UpkPackage,
    path: &str,
    start: usize,
    version: u8,
) -> Result<Code, String> {
    let original = additions(p, path, start, version)?;
    if path != DATA || version < 2 {
        return Ok(original);
    }
    let title = field(p, variable(p, 1, "GFxData_PRI_TA.PRI")?, "PRI_TA.Title")?;
    Ok(original.then(call(p, TITLE, title)?))
}
fn title_guard(p: &UpkPackage) -> Result<Code, String> {
    let load = lookup(p, text("name"), variable(p, 1, "GFxData_PRI_TA.XPTitle")?)?;
    branch(
        Code::raw(&[0x81]).then(load).then(Code::raw(&[0x16])),
        Code::raw(&[4, 11]),
        169,
    )
}
fn title_payload(p: &UpkPackage, original: &[u8]) -> Result<Vec<u8>, String> {
    let guard = title_guard(p)?;
    let delta = guard.memory() - 2;
    let mut out = original.to_vec();
    for (offset, target) in [(59, 171), (149, 351), (223, 452)] {
        out[48 + offset + 1..48 + offset + 3]
            .copy_from_slice(&((target + delta) as u16).to_le_bytes());
    }
    out.splice(48 + 109..48 + 111, guard.bytes.iter().copied());
    out[40..44].copy_from_slice(&((569 + delta) as u32).to_le_bytes());
    out[44..48].copy_from_slice(&((357 + guard.bytes.len() - 2) as u32).to_le_bytes());
    Ok(out)
}
fn restore_title(p: &UpkPackage, actual: &[u8]) -> Result<Vec<u8>, String> {
    let guard = title_guard(p)?;
    let mut out = actual.to_vec();
    if out.get(48 + 109..48 + 109 + guard.bytes.len()) != Some(guard.bytes.as_slice()) {
        return Err("Unknown title hook".into());
    }
    out.splice(48 + 109..48 + 109 + guard.bytes.len(), [4, 11]);
    for (offset, target) in [(59, 171u16), (149, 351), (223, 452)] {
        out[48 + offset + 1..48 + offset + 3].copy_from_slice(&target.to_le_bytes());
    }
    out[40..44].copy_from_slice(&569u32.to_le_bytes());
    out[44..48].copy_from_slice(&357u32.to_le_bytes());
    if title_payload(p, &out)? != actual {
        return Err("Title hook mismatch".into());
    }
    Ok(out)
}
fn payload(
    p: &UpkPackage,
    path: &str,
    original: &[u8],
    memory: usize,
    storage: usize,
    version: u8,
) -> Result<Vec<u8>, String> {
    if path == TITLE {
        return title_payload(p, original);
    }
    let early = if version > 0 && path == NAME {
        early_name(p, version)?
    } else {
        Code::default()
    };
    let tail_start = memory - 3 + early.memory();
    let rename = if version > 0 && path == NAME {
        name_override(p, tail_start)?
    } else {
        Code::default()
    };
    let extra = rename.clone().then(version_additions(
        p,
        path,
        tail_start + rename.memory(),
        version,
    )?);
    let mut result = original.to_vec();
    result.splice(
        48 + storage - 3..48 + storage - 3,
        extra.bytes.iter().copied(),
    );
    if !early.bytes.is_empty() {
        let target = u16::try_from(348 + early.memory()).map_err(|e| e.to_string())?;
        result[48 + 204..48 + 206].copy_from_slice(&target.to_le_bytes());
        result.splice(48 + 238..48 + 238, early.bytes.iter().copied());
    }
    result[40..44]
        .copy_from_slice(&((memory + early.memory() + extra.memory()) as u32).to_le_bytes());
    result[44..48]
        .copy_from_slice(&((storage + early.bytes.len() + extra.bytes.len()) as u32).to_le_bytes());
    Ok(result)
}

/// The stock function under `actual`, when `actual` is stock or one of our hooks.
fn recognize(
    p: &UpkPackage,
    path: &str,
    memory: usize,
    storage: usize,
    actual: &[u8],
    enabled: bool,
) -> Result<Option<Vec<u8>>, String> {
    let stock = |bytes: &[u8]| is_stock(path, memory, storage, bytes);
    if path == TITLE {
        if stock(actual) || !enabled {
            return Ok(stock(actual).then(|| actual.to_vec()));
        }
        let live = LIVE_BUILD.with(|live| live.get());
        let unwrapped = if live { crate::live_cosmetics::strip_local_title(&p.inner, actual) } else { None };
        return Ok(unwrapped.iter().map(Vec::as_slice).chain([actual])
            .filter_map(|hooked| restore_title(p, hooked).ok())
            .find(|original| stock(original)));
    }
    for version in [3, 2, 1, 0] {
        let early = if version > 0 && path == NAME {
            early_name(p, version)?
        } else {
            Code::default()
        };
        let tail_start = memory - 3 + early.memory();
        let rename = if version > 0 && path == NAME {
            name_override(p, tail_start)?
        } else {
            Code::default()
        };
        let tail = rename.clone().then(version_additions(
            p,
            path,
            tail_start + rename.memory(),
            version,
        )?);
        let mut original = actual.to_vec();
        if enabled {
            let pos = 48 + storage - 3 + early.bytes.len();
            if original.get(pos..pos + tail.bytes.len()) != Some(tail.bytes.as_slice()) {
                continue;
            }
            original.drain(pos..pos + tail.bytes.len());
            if !early.bytes.is_empty() {
                if original.get(48 + 238..48 + 238 + early.bytes.len())
                    != Some(early.bytes.as_slice())
                {
                    continue;
                }
                original.drain(48 + 238..48 + 238 + early.bytes.len());
                original[48 + 204..48 + 206].copy_from_slice(&348u16.to_le_bytes());
            }
            original[40..44].copy_from_slice(&(memory as u32).to_le_bytes());
            original[44..48].copy_from_slice(&(storage as u32).to_le_bytes());
            if payload(p, path, &original, memory, storage, version)? != actual {
                continue;
            }
        }
        if stock(&original) {
            return Ok(Some(original));
        }
    }
    Ok(None)
}

fn prepare(p: &mut UpkPackage, on: bool) -> Result<bool, String> {
    let (index, enabled) = checked_slot(p)?;
    p.rename_names_same_size(&[(index, LOAD.into())])?;
    let mut changed = enabled != on;
    for (path, memory, storage) in SPECS {
        let (idx, actual) = bytes(p, path)?;
        let actual = actual.to_vec();
        let mut found = recognize(p, path, memory, storage, &actual, enabled)?;
        if found.is_none() && enabled {
            // Live cosmetics builds these hooks with its settings gate in every lookup
            // (and wraps the title hook). Its lookups fail on packages without it.
            LIVE_BUILD.with(|live| live.set(true));
            found = recognize(p, path, memory, storage, &actual, enabled).ok().flatten();
            LIVE_BUILD.with(|live| live.set(false));
        }
        let original = found.ok_or_else(|| format!("Unrecognized scoreboard hook in {path}"))?;
        let desired = if on {
            payload(p, path, &original, memory, storage, 3)?
        } else {
            original
        };
        if desired != actual {
            p.replace_export_payload(idx, &desired)?;
            changed = true;
        }
    }
    if !on {
        p.rename_names_same_size(&[(index, SLOT.into())])?;
    }
    Ok(changed)
}

/// Add or remove the standalone hook in REVEAL. Returns whether that changed it.
fn set_reveal(p: &mut UpkPackage, on: bool) -> Result<bool, String> {
    if !on && object(p, REVEAL).is_err() {
        return Ok(false);
    }
    let (index, actual) = bytes(p, REVEAL)?;
    let actual = actual.to_vec();
    let original = crate::live_cosmetics::strip_reveal(&p.inner, &actual).unwrap_or_else(|| actual.clone());
    let desired = if on { crate::live_cosmetics::reveal_payload(&p.inner, &original, false)? } else { original };
    if desired == actual {
        return Ok(false);
    }
    p.replace_export_payload(index, &desired)?;
    Ok(true)
}

pub fn set_options(game: &Path, options: Options) -> Result<(), String> {
    if crate::live_cosmetics::managed() {
        return crate::live_cosmetics::set_scoreboard(game, options.show_mmr, options.unanonymize);
    }
    let desired = match (options.show_mmr, options.unanonymize) {
        (false, false) => SLOT,
        (true, false) => MMR_SLOT,
        (false, true) => NAMES_SLOT,
        (true, true) => BOTH_SLOT,
    };
    let on = desired != SLOT;
    let _lock = PACKAGE_EDIT.lock().map_err(|e| e.to_string())?;
    let closed = || {
        if hebnix_sdk::process::is_rocket_league_running() {
            Err("Close Rocket League before changing Show MMR.".to_string())
        } else {
            Ok(())
        }
    };
    closed()?;
    let directory = cooked(game);
    let source = super::super::game_path::resolve(&directory, "TAGame.upk");
    let before = fs::read(&source).map_err(|e| e.to_string())?;
    let mut p = UpkPackage::load(&source)?;
    if !on && !p.names.iter().any(|s| PATCHED_SLOTS.contains(&s.as_str())) {
        return Ok(());
    }
    let (index, _) = checked_slot(&p)?;
    let previous = p.names[index].clone();
    let changed = prepare(&mut p, on)? | set_reveal(&mut p, options.unanonymize)?;
    if on {
        p.rename_names_same_size(&[(index, desired.into())])?;
    }
    if changed || previous != desired {
        let tmp = source.with_extension("scoreboard.tmp");
        p.save_fast(&tmp)?;
        let check = UpkPackage::load(&tmp)?;
        if p.names != check.names
            || p.exports.len() != check.exports.len()
            || p.exports.iter().zip(&check.exports).any(|(a, b)| {
                p.image[a.serial_offset..a.serial_offset + a.serial_size]
                    != check.image[b.serial_offset..b.serial_offset + b.serial_size]
            })
        {
            return Err("Scoreboard staging verification failed".into());
        }
        closed()?;
        if !still_holds(&source, &before)? {
            return Err("TAGame.upk changed during staging. Try again.".into());
        }
        fs::rename(tmp, source).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn installed(game: &Path) -> Result<Options, String> {
    installed_with_version(game).map(|(options, ..)| options)
}

/// The options in use, whether the scoreboard hook is an older version, and
/// whether applying the options again would update the package.
pub fn installed_with_version(game: &Path) -> Result<(Options, bool, bool), String> {
    if crate::live_cosmetics::managed() {
        let (show_mmr, unanonymize) = crate::live_cosmetics::scoreboard_options();
        return Ok((Options { show_mmr, unanonymize }, false, false));
    }
    let mut p = UpkPackage::load(&super::super::game_path::resolve(
        &cooked(game),
        "TAGame.upk",
    ))?;
    let Some(slot) = p.names.iter().find(|s| PATCHED_SLOTS.contains(&s.as_str())) else {
        return Ok((Options::default(), false, false));
    };
    let slot = slot.clone();
    let legacy = prepare(&mut p, true)?;
    let options = match slot.as_str() {
        MMR_SLOT => (true, false),
        NAMES_SLOT => (false, true),
        BOTH_SLOT => (true, true),
        // Older versions shared one hook and kept preferences outside the
        // package. Read them only after finding and validating that hook.
        _ => fs::read(game.join("TAGame/HebnixScoreboard/options.json"))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .filter(|&(mmr, names)| mmr || names)
            .unwrap_or((true, false)),
    };
    let outdated = legacy | set_reveal(&mut p, options.1)?;
    Ok((Options { show_mmr: options.0, unanonymize: options.1 }, legacy, outdated))
}

/// Build both dormant scoreboard features into the shared startup transaction.
/// The flags are read from the same local file as live cosmetics.
pub fn prepare_live(raw: RawPackage) -> Result<(RawPackage, Vec<(String, Vec<u8>, Vec<u8>)>, Vec<(usize, String, String)>), String> {
    let mut p = UpkPackage::from_inner(raw);
    let old_names = p.names.clone();
    let stock = SPECS.iter().all(|(path, memory, storage)| bytes(&p, path).is_ok_and(|(_, bytes)| is_stock(path, *memory, *storage, bytes)));
    if stock {
        let (slot, _) = checked_slot(&p)?;
        p.rename_names_same_size(&[(slot, SLOT.into())])?;
    } else { prepare(&mut p, false)?; }
    set_reveal(&mut p, false)?;
    let (slot, _) = checked_slot(&p)?;
    p.rename_names_same_size(&[(slot, LOAD.into())])?;
    let result = LIVE_BUILD.with(|live| {
        live.set(true);
        let mut result = SPECS.iter().map(|(path, memory, storage)| {
            let before = bytes(&p, path)?.1.to_vec();
            let after = payload(&p, path, &before, *memory, *storage, 3)?;
            let after = if *path == TITLE { crate::live_cosmetics::local_title_payload(&p.inner, &after)? } else { after };
            Ok((path.to_string(), before, after))
        }).collect::<Result<Vec<_>, String>>();
        live.set(false);
        if let Ok(hooks) = &mut result {
            let before = bytes(&p, REVEAL)?.1.to_vec();
            let after = crate::live_cosmetics::reveal_payload(&p.inner, &before, true)?;
            hooks.push((REVEAL.to_string(), before, after));
        }
        result
    })?;
    let edits = old_names.iter().zip(&p.names).enumerate().filter(|(_, (a, b))| a != b)
        .map(|(i, (a, b))| (i, a.clone(), b.clone())).collect();
    Ok((p.inner, result, edits))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn function_header_references_are_not_name_uses() {
        let index = 44767u32;
        let mut data = vec![0u8; 64];
        data[12..16].copy_from_slice(&index.to_le_bytes()); // Children object ref
        assert!(!payload_uses_name(&data, index as usize, true));
        assert!(payload_uses_name(&data, index as usize, false));
        data[52..56].copy_from_slice(&index.to_le_bytes()); // FName in bytecode
        assert!(payload_uses_name(&data, index as usize, true));
    }

    /// Needs a real install: set HEBNIX_TEST_COOKED to the CookedPCConsole folder.
    /// Works in memory only.
    #[test]
    fn hooks_an_installed_package_and_restores_it() {
        let Ok(cooked) = std::env::var("HEBNIX_TEST_COOKED") else { return };
        let path = super::super::super::game_path::resolve(Path::new(&cooked), "TAGame.upk");
        let mut p = UpkPackage::load(&path).unwrap();
        let names = p.names.clone();
        let hooks = |p: &UpkPackage| SPECS.map(|(path, ..)| bytes(p, path).unwrap().1.to_vec());
        let stock = hooks(&p);
        assert!(prepare(&mut p, true).unwrap());
        assert_ne!(hooks(&p), stock);
        assert!(prepare(&mut p, false).unwrap());
        assert_eq!(p.names, names);
        assert_eq!(hooks(&p), stock);
        prepare_live(UpkPackage::load(&path).unwrap().inner).unwrap();
    }

    /// Needs a real install, like the test above. Works in memory only.
    #[test]
    fn reveals_anonymous_players_only_while_asked_to() {
        let Ok(cooked) = std::env::var("HEBNIX_TEST_COOKED") else { return };
        let path = super::super::super::game_path::resolve(Path::new(&cooked), "TAGame.upk");
        let load = || UpkPackage::load(&path).unwrap();
        let read = |p: &UpkPackage| bytes(p, REVEAL).unwrap().1.to_vec();
        let mut p = load();
        set_reveal(&mut p, false).unwrap();
        let stock = read(&p);
        assert!(!set_reveal(&mut p, false).unwrap());

        assert!(set_reveal(&mut p, true).unwrap());
        let standalone = read(&p);
        assert_eq!(standalone[48..50], [0x04, 0x28]); // return false
        assert!(!set_reveal(&mut p, true).unwrap(), "applying twice stacked the hook");

        let live = crate::live_cosmetics::reveal_payload(&p.inner, &stock, true).unwrap();
        assert_ne!(live, stock);
        assert_ne!(live, standalone);

        let mut p = load();
        let (index, _) = bytes(&p, REVEAL).unwrap();
        for hooked in [live, standalone] {
            p.replace_export_payload(index, &hooked).unwrap();
            assert!(set_reveal(&mut p, false).unwrap());
            assert_eq!(read(&p), stock);
        }
    }
}
