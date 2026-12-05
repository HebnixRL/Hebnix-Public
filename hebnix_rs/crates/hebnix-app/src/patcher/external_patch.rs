//! External patches: a Lua file that builds function bodies for a package, so a
//! patch can change without rebuilding Hebnix. The file is a macro language over
//! `Script`, the same pieces the Rust patchers use. Guide: docs/external-patches.md;
//! example: ext-patches/checkpoint.lua.
//!
//!   ref(path)                 object reference; exactly one object may match
//!   name(text)                the 8 bytes of a name (lowest index), as a string
//!   E(...)                    join strings (raw bytes), refs and pieces into a piece
//!   piece(bytes, refs)        a piece from raw bytes holding `refs` references
//!   bytes(p), refs(p), mem(p) a piece's bytes, reference count, size in memory
//!   assemble(items, base?)    items: {"stmt", p} {"jn", label, cond} {"j", label} {"lbl", name},
//!                             lists of items nest; jump targets start at `base` (default 0)
//!   live(key)                 the string Hebnix's live settings hold for HbxLive.<key>, read
//!                             while the game runs ("" without live features)
//!   old_script(path)          the function's current script as a piece
//!   replace(path, p)          the function's body becomes p (it may grow)
//!   insert_before_tail(path, p, tail)   p goes before the last `tail` bytes
//!
//! Only `string`, `table` and `math` are loaded: a patch can't touch files or the OS.
use super::script_patch::{Script, replace_script};
use super::upk_package::UpkPackage;
use mlua::{Lua, MultiValue, StdLib, UserData, Value};
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone)]
struct Piece(Script);
#[derive(Clone, Copy)]
struct Ref(i32);
impl UserData for Piece {}
impl UserData for Ref {}

/// What a patch asks for, in the order it asked.
pub enum Op {
    Replace { path: String, script: Script },
    InsertBeforeTail { path: String, script: Script, tail: usize },
}

fn lua_err(text: impl Into<String>) -> mlua::Error {
    mlua::Error::RuntimeError(text.into())
}

fn piece_of(value: &Value) -> mlua::Result<Script> {
    match value {
        Value::String(s) => {
            let mut out = Script::new();
            out.raw(&s.as_bytes());
            Ok(out)
        }
        Value::UserData(u) => {
            if let Ok(p) = u.borrow::<Piece>() {
                return Ok(p.0.clone());
            }
            let r = u.borrow::<Ref>().map_err(|_| lua_err("expected a string, ref or piece"))?;
            let mut out = Script::new();
            out.object(r.0);
            Ok(out)
        }
        _ => Err(lua_err("expected a string, ref or piece")),
    }
}

fn only_piece(value: &Value) -> mlua::Result<Script> {
    match value {
        Value::UserData(u) if u.is::<Piece>() => piece_of(value),
        _ => Err(lua_err("expected a piece")),
    }
}

enum Item {
    Stmt(Script),
    JumpNot(String, Script),
    Jump(String),
    Label(String),
}

fn items(value: &Value, out: &mut Vec<Item>) -> mlua::Result<()> {
    let Value::Table(table) = value else { return Err(lua_err("assemble items must be tables")) };
    match table.get::<Value>(1)? {
        Value::String(kind) => match &*kind.to_str()? {
            "stmt" => out.push(Item::Stmt(only_piece(&table.get(2)?)?)),
            "jn" => out.push(Item::JumpNot(table.get(2)?, only_piece(&table.get(3)?)?)),
            "j" => out.push(Item::Jump(table.get(2)?)),
            "lbl" => out.push(Item::Label(table.get(2)?)),
            other => return Err(lua_err(format!("unknown assemble item '{other}'"))),
        },
        _ => {
            for entry in table.sequence_values::<Value>() {
                items(&entry?, out)?;
            }
        }
    }
    Ok(())
}

/// Jump (0x06) and jump-if-not (0x07) take a position in memory form.
fn assemble(list: &[Item], base: usize) -> Result<Script, String> {
    let mut labels = HashMap::new();
    let mut at = base;
    for item in list {
        match item {
            Item::Stmt(s) => at += s.mem_size(),
            Item::JumpNot(_, c) => at += 3 + c.mem_size(),
            Item::Jump(_) => at += 3,
            Item::Label(name) => {
                if labels.insert(name.clone(), at).is_some() {
                    return Err(format!("label '{name}' is defined twice"));
                }
            }
        }
    }
    let target = |label: &String| -> Result<u16, String> {
        let at = *labels.get(label).ok_or_else(|| format!("label '{label}' is not defined"))?;
        u16::try_from(at).map_err(|_| format!("label '{label}' is past 64 KiB"))
    };
    let mut out = Script::new();
    for item in list {
        match item {
            Item::Stmt(s) => drop(out.append(s)),
            Item::JumpNot(label, cond) => {
                out.raw(&[0x07]).raw(&target(label)?.to_le_bytes()).append(cond);
            }
            Item::Jump(label) => drop(out.raw(&[0x06]).raw(&target(label)?.to_le_bytes())),
            Item::Label(_) => {}
        }
    }
    Ok(out)
}

/// Run a patch against `upk` (read only) and return what it asks for.
pub fn run(upk: &UpkPackage, source: &str) -> Result<Vec<Op>, String> {
    let lua = Lua::new_with(StdLib::STRING | StdLib::TABLE | StdLib::MATH, mlua::LuaOptions::new())
        .map_err(|e| e.to_string())?;
    let ops = RefCell::new(Vec::new());
    lua.scope(|scope| {
        let globals = lua.globals();
        globals.set("ref", scope.create_function(|_, path: String| {
            match upk.find_objects(&path).as_slice() {
                [one] => Ok(Ref(*one)),
                found => Err(lua_err(format!("{path}: {} matches", found.len()))),
            }
        })?)?;
        // reference 0, "no object", as the game writes it for a missing return property
        globals.set("NULL", lua.create_userdata(Ref(0))?)?;
        globals.set("name", scope.create_function(|lua, text: String| {
            let index = upk.names.iter().position(|n| *n == text).ok_or_else(|| lua_err(format!("name '{text}' is not in the package")))?;
            let mut out = (index as i32).to_le_bytes().to_vec();
            out.extend([0; 4]);
            lua.create_string(out)
        })?)?;
        globals.set("E", lua.create_function(|_, args: MultiValue| {
            let mut out = Script::new();
            for arg in args.iter() {
                out.append(&piece_of(arg)?);
            }
            Ok(Piece(out))
        })?)?;
        globals.set("piece", lua.create_function(|_, (bytes, refs): (mlua::String, usize)| {
            Ok(Piece(Script::from_parts(bytes.as_bytes().to_vec(), refs)))
        })?)?;
        globals.set("bytes", lua.create_function(|lua, p: mlua::UserDataRef<Piece>| lua.create_string(p.0.bytes()))?)?;
        globals.set("refs", lua.create_function(|_, p: mlua::UserDataRef<Piece>| Ok(p.0.refs()))?)?;
        globals.set("mem", lua.create_function(|_, p: mlua::UserDataRef<Piece>| Ok(p.0.mem_size()))?)?;
        globals.set("assemble", lua.create_function(|_, (list, base): (Value, Option<usize>)| {
            let mut flat = Vec::new();
            items(&list, &mut flat)?;
            assemble(&flat, base.unwrap_or(0)).map(Piece).map_err(lua_err)
        })?)?;
        globals.set("live", scope.create_function(|_, key: String| {
            super::live_cosmetics::live_value(upk, &key).map(Piece).map_err(lua_err)
        })?)?;
        globals.set("old_script", scope.create_function(|_, path: String| {
            let index = upk.find_object(&path).filter(|i| *i > 0).ok_or_else(|| lua_err(format!("{path} was not found")))? as usize - 1;
            let entry = &upk.exports[index];
            Script::of_function(&upk.image[entry.serial_offset..entry.serial_offset + entry.serial_size])
                .map(Piece)
                .map_err(lua_err)
        })?)?;
        globals.set("replace", scope.create_function(|_, (path, p): (String, mlua::UserDataRef<Piece>)| {
            ops.borrow_mut().push(Op::Replace { path, script: p.0.clone() });
            Ok(())
        })?)?;
        globals.set("insert_before_tail", scope.create_function(|_, (path, p, tail): (String, mlua::UserDataRef<Piece>, usize)| {
            ops.borrow_mut().push(Op::InsertBeforeTail { path, script: p.0.clone(), tail });
            Ok(())
        })?)?;
        lua.load(source).exec()
    })
    .map_err(|e| e.to_string())?;
    Ok(ops.into_inner())
}

/// Write what a patch asked for into `upk`.
pub fn apply(upk: &mut UpkPackage, ops: &[Op]) -> Result<(), String> {
    for op in ops {
        match op {
            Op::Replace { path, script } => replace_script(upk, path, script)?,
            Op::InsertBeforeTail { path, script, tail } => {
                let index = upk.find_object(path).filter(|i| *i > 0).ok_or_else(|| format!("{path} was not found"))? as usize - 1;
                let entry = &upk.exports[index];
                let mut old = Script::of_function(&upk.image[entry.serial_offset..entry.serial_offset + entry.serial_size])?;
                if *tail > old.len() {
                    return Err(format!("{path} is shorter than {tail} bytes"));
                }
                old.insert_before_tail(*tail, script);
                replace_script(upk, path, &old)?;
            }
        }
    }
    Ok(())
}

// ---- installing -------------------------------------------------------------

use super::{backup_guard, game_path, slot_ledger, upk_history};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const PACKAGE: &str = "TAGame.upk";
/// Hebnix's own hooks live in these. Replacing one would drop the hook, so patches can't.
const RESERVED: [&str; 7] = [
    "MatchStatsExporter_TA.ProcessSocketCommand",
    "TextChatActor_TA.ServerSendMessageToPlayers",
    "GFxData_Training_TA.PlayFreeplayMap",
    "TravelManager_TA.AddGameTags",
    "TravelManager_TA.Open",
    "ListenServer_TA.GetCustomMatchSettings",
    "Team_TA.Forfeit",
];

/// One function a patch changed: the script before it and the one it wrote.
#[derive(Clone, Serialize, Deserialize)]
struct Changed {
    path: String,
    before: Vec<u8>,
    before_refs: usize,
    after: Vec<u8>,
    after_refs: usize,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    id: String,
    source_hash: u64,
    functions: Vec<Changed>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Not in the package.
    Absent,
    /// In the package and the file has not changed since.
    Installed,
    /// In the package, but the patch file changed since: apply it again.
    Outdated,
    /// A function the patch wrote is not what it wrote: a verify or another patch changed it.
    Damaged,
}

/// Where patch files are read from: `%APPDATA%\Hebnix\patches`.
pub fn patches_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_default().join("Hebnix").join("patches")
}

/// The ids of the `.lua` files in `patches_dir`, sorted.
pub fn available() -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(patches_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension()? != "lua" {
                return None;
            }
            path.file_stem()?.to_str().map(str::to_owned)
        })
        .collect();
    ids.sort();
    ids
}

fn receipts(cooked: &Path) -> PathBuf {
    super::shared_state::folder(cooked, "external-patches")
}

fn load_receipt(cooked: &Path, id: &str) -> Option<Receipt> {
    serde_json::from_slice(&std::fs::read(receipts(cooked).join(format!("{id}.json"))).ok()?).ok()
}

fn owner(id: &str) -> String {
    format!("external:{id}")
}

/// FNV-1a: enough to tell whether a patch file changed.
fn hash(source: &str) -> u64 {
    source.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

fn valid_id(id: &str) -> Result<(), String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("a patch id may only hold letters, digits, '-' and '_'".into());
    }
    Ok(())
}

fn script_at(upk: &UpkPackage, path: &str) -> Result<Script, String> {
    let index = upk.find_object(path).filter(|i| *i > 0).ok_or_else(|| format!("{path} was not found"))? as usize - 1;
    let e = &upk.exports[index];
    Script::of_function(&upk.image[e.serial_offset..e.serial_offset + e.serial_size])
}

fn is(script: &Script, bytes: &[u8], refs: usize) -> bool {
    script.bytes() == bytes && script.refs() == refs
}

/// Put back what `receipt` replaced. Returns whether the package changed.
fn revert(upk: &mut UpkPackage, receipt: &Receipt) -> Result<bool, String> {
    let mut changed = false;
    for f in receipt.functions.iter().rev() {
        let now = script_at(upk, &f.path)?;
        if is(&now, &f.after, f.after_refs) {
            replace_script(upk, &f.path, &Script::from_parts(f.before.clone(), f.before_refs))?;
            changed = true;
        } else if !is(&now, &f.before, f.before_refs) {
            return Err(format!("{} was changed by something else. Verify the game files, then apply the patch again.", f.path));
        }
    }
    Ok(changed)
}

fn status_in(upk: &UpkPackage, receipt: &Receipt, source: Option<&str>) -> Status {
    let all = receipt.functions.iter().all(|f| script_at(upk, &f.path).is_ok_and(|s| is(&s, &f.after, f.after_refs)));
    match (all, source) {
        (false, _) => Status::Damaged,
        (true, Some(text)) if hash(text) != receipt.source_hash => Status::Outdated,
        _ => Status::Installed,
    }
}

/// Where `id` stands in the live package. Loads the package, which takes seconds.
pub fn status(cooked: &Path, id: &str) -> Status {
    let Some(receipt) = load_receipt(cooked, id) else { return Status::Absent };
    let Ok(upk) = UpkPackage::load(&game_path::resolve(cooked, PACKAGE)) else { return Status::Damaged };
    let source = std::fs::read_to_string(patches_dir().join(format!("{id}.lua"))).ok();
    status_in(&upk, &receipt, source.as_deref())
}

/// Whether `id` has a receipt, without loading the package: cheap enough for every frame.
pub(crate) fn recorded(cooked: &Path, id: &str) -> bool {
    receipts(cooked).join(format!("{id}.json")).is_file()
}

/// Install `id` again from `source`, which Hebnix carries itself, when its receipt exists
/// but the package no longer matches it: a verify, a game update, or a newer `source`.
pub(crate) fn reapply(cooked: &Path, id: &str, source: &str) -> Result<(), String> {
    let Some(receipt) = load_receipt(cooked, id) else { return Ok(()) };
    let upk = UpkPackage::load(&game_path::resolve(cooked, PACKAGE))?;
    match status_in(&upk, &receipt, Some(source)) {
        Status::Installed => return Ok(()),
        // the old receipt describes a package that no longer exists
        Status::Damaged => { let _ = std::fs::remove_file(receipts(cooked).join(format!("{id}.json"))); }
        Status::Outdated | Status::Absent => {}
    }
    install(cooked, id, source).map(|_| ())
}

fn ensure_closed() -> Result<(), String> {
    if hebnix_sdk::process::is_rocket_league_running() {
        return Err("Close Rocket League before changing patches.".into());
    }
    Ok(())
}

/// Write `upk` over the live package once the staged copy proves `check` holds.
fn commit(cooked: &Path, live: &Path, before: &[u8], upk: &UpkPackage, label: &str, check: impl Fn(&UpkPackage) -> bool) -> Result<(), String> {
    let after = upk.repacked_fast()?;
    if !check(&UpkPackage::from_bytes(after.clone())?) {
        return Err("The patched package failed validation, nothing was written.".into());
    }
    ensure_closed()?;
    upk_history::install_linked_from(cooked, live, before, &after, label)
}

/// Run the patch `source` and write its functions into the live package, replacing
/// an earlier install of `id`. Returns a one-line summary.
pub fn install(cooked: &Path, id: &str, source: &str) -> Result<String, String> {
    valid_id(id)?;
    let _lock = super::profile_pictures::PACKAGE_EDIT.lock().map_err(|e| e.to_string())?;
    ensure_closed()?;
    backup_guard::check_install(cooked, &cooked.join("Backups"))?;
    let live = game_path::resolve(cooked, PACKAGE);
    let before = std::fs::read(&live).map_err(|e| e.to_string())?;
    let mut upk = UpkPackage::from_bytes(before.clone())?;
    let mut ledger = slot_ledger::open(cooked, &upk)?;
    if let Some(old) = load_receipt(cooked, id) {
        revert(&mut upk, &old)?;
    }
    ledger.release_owner(&owner(id));
    let ops = run(&upk, source)?;
    if ops.is_empty() {
        return Err("The patch did not call replace or insert_before_tail.".into());
    }
    let mut functions: Vec<Changed> = Vec::new();
    for op in &ops {
        let path = match op {
            Op::Replace { path, .. } | Op::InsertBeforeTail { path, .. } => path,
        };
        if RESERVED.contains(&path.as_str()) {
            return Err(format!("{path} holds one of Hebnix's own hooks, a patch can't replace it."));
        }
        ledger.claim_export(path, &owner(id))?;
        let was = script_at(&upk, path)?;
        apply(&mut upk, std::slice::from_ref(op))?;
        let now = script_at(&upk, path)?;
        match functions.iter_mut().find(|f| f.path == *path) {
            Some(f) => (f.after, f.after_refs) = (now.bytes().to_vec(), now.refs()),
            None => functions.push(Changed {
                path: path.clone(),
                before: was.bytes().to_vec(),
                before_refs: was.refs(),
                after: now.bytes().to_vec(),
                after_refs: now.refs(),
            }),
        }
    }
    let receipt = Receipt { id: id.into(), source_hash: hash(source), functions };
    commit(cooked, &live, &before, &upk, &format!("External patch {id}"), |staged| {
        status_in(staged, &receipt, None) == Status::Installed
    })?;
    ledger.save(cooked)?;
    let dir = receipts(cooked);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    upk_history::replace(&dir.join(format!("{id}.json")), &serde_json::to_vec(&receipt).map_err(|e| e.to_string())?)?;
    Ok(format!("{id}: {} function(s) patched", receipt.functions.len()))
}

/// Put the original functions back and forget the patch.
pub fn remove(cooked: &Path, id: &str) -> Result<String, String> {
    valid_id(id)?;
    let _lock = super::profile_pictures::PACKAGE_EDIT.lock().map_err(|e| e.to_string())?;
    ensure_closed()?;
    let Some(receipt) = load_receipt(cooked, id) else { return Ok(format!("{id} is not installed")) };
    let live = game_path::resolve(cooked, PACKAGE);
    let before = std::fs::read(&live).map_err(|e| e.to_string())?;
    let mut upk = UpkPackage::from_bytes(before.clone())?;
    if revert(&mut upk, &receipt)? {
        commit(cooked, &live, &before, &upk, &format!("Remove external patch {id}"), |staged| {
            receipt.functions.iter().all(|f| script_at(staged, &f.path).is_ok_and(|s| is(&s, &f.before, f.before_refs)))
        })?;
    }
    let mut ledger = slot_ledger::open(cooked, &upk)?;
    ledger.release_owner(&owner(id));
    ledger.save(cooked)?;
    let _ = std::fs::remove_file(receipts(cooked).join(format!("{id}.json")));
    Ok(format!("{id} removed"))
}

/// Install again every patch whose receipt exists but whose functions a verify or a
/// game update put back, so the patches survive them.
pub(crate) fn reapply_all(cooked: &Path) -> Result<(), String> {
    for id in available() {
        let Some(receipt) = load_receipt(cooked, &id) else { continue };
        let Ok(upk) = UpkPackage::load(&game_path::resolve(cooked, PACKAGE)) else { return Ok(()) };
        if status_in(&upk, &receipt, None) == Status::Installed {
            continue;
        }
        let source = std::fs::read_to_string(patches_dir().join(format!("{id}.lua"))).map_err(|e| e.to_string())?;
        // the old receipt describes a package that no longer exists
        let _ = std::fs::remove_file(receipts(cooked).join(format!("{id}.json")));
        install(cooked, &id, &source)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assembler_resolves_labels_and_sizes() {
        let mut flat = vec![
            Item::JumpNot("end".into(), Script::from_parts(vec![0x27], 0)),
            Item::Stmt(Script::from_parts(vec![0x0b], 0)),
            Item::Label("end".into()),
            Item::Stmt(Script::from_parts(vec![0x04, 0x0b, 0x4c], 0)),
        ];
        let out = assemble(&flat, 0).unwrap();
        assert_eq!(out.bytes(), &[0x07, 0x05, 0x00, 0x27, 0x0b, 0x04, 0x0b, 0x4c]);
        // a reference counts 8 bytes in memory, and `base` shifts every target
        flat[1] = Item::Stmt(Script::from_parts(vec![0x01, 0, 0, 0, 0], 1));
        assert_eq!(assemble(&flat, 10).unwrap().bytes()[1..3], [23, 0]);
        assert!(assemble(&[Item::Jump("nowhere".into())], 0).is_err());
    }

    /// Runs checkpoint.lua (or HEBNIX_PATCH_FILE) against a clean package in memory: every ref and
    /// name resolves and the functions it writes fit. Needs no game files and works while RL runs.
    #[test]
    #[ignore = "requires HEBNIX_UPK_TEST_SOURCE"]
    fn patch_applies_in_memory() {
        let mut upk = UpkPackage::load(Path::new(&std::env::var("HEBNIX_UPK_TEST_SOURCE").unwrap())).unwrap();
        let text = std::env::var("HEBNIX_PATCH_FILE").ok().filter(|p| !p.is_empty()).map(|p| std::fs::read_to_string(p).unwrap())
            .unwrap_or_else(|| include_str!("../../ext-patches/checkpoint.lua").to_owned());
        let ops = run(&upk, &text).unwrap();
        assert_eq!(ops.len(), 2);
        apply(&mut upk, &ops).unwrap();
        UpkPackage::from_bytes(upk.repacked_fast().unwrap()).unwrap();
    }

    /// Installs checkpoint.lua into a temporary copy of a clean package, then removes it again.
    #[test]
    #[ignore = "requires HEBNIX_UPK_TEST_SOURCE; works on a temporary copy"]
    fn install_and_remove_round_trip() {
        let source = std::env::var("HEBNIX_UPK_TEST_SOURCE").unwrap();
        let root = std::env::temp_dir().join("hebnix-ext-patch-test");
        let _ = std::fs::remove_dir_all(&root);
        let cooked = root.join("TAGame").join("CookedPCConsole");
        std::fs::create_dir_all(&cooked).unwrap();
        std::fs::copy(&source, cooked.join(PACKAGE)).unwrap();
        // the install guard identifies the game build by its executable
        let bin = root.join("Binaries").join("Win64");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("RocketLeague.exe"), b"test build").unwrap();
        // HEBNIX_PATCH_FILE tries another copy, such as the one in the Dev patches folder
        let text = &std::env::var("HEBNIX_PATCH_FILE").ok().filter(|p| !p.is_empty()).map(|p| std::fs::read_to_string(p).unwrap())
            .unwrap_or_else(|| include_str!("../../ext-patches/checkpoint.lua").to_owned());
        let stock = std::fs::read(cooked.join(PACKAGE)).unwrap();
        let line = install(&cooked, "checkpoint", text).unwrap();
        assert!(line.contains("2 function"), "{line}");
        let upk = UpkPackage::load(&cooked.join(PACKAGE)).unwrap();
        let receipt = load_receipt(&cooked, "checkpoint").unwrap();
        assert_eq!(status_in(&upk, &receipt, Some(text)), Status::Installed);
        assert_eq!(status_in(&upk, &receipt, Some("changed")), Status::Outdated);
        // installing again replaces, never stacks
        install(&cooked, "checkpoint", text).unwrap();
        remove(&cooked, "checkpoint").unwrap();
        let back = UpkPackage::load(&cooked.join(PACKAGE)).unwrap();
        let original = UpkPackage::from_bytes(stock).unwrap();
        for f in &receipt.functions {
            let (a, b) = (script_at(&back, &f.path).unwrap(), script_at(&original, &f.path).unwrap());
            assert_eq!((a.bytes(), a.refs()), (b.bytes(), b.refs()), "{} not restored", f.path);
        }
        assert!(load_receipt(&cooked, "checkpoint").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
