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
//!   file(name)                bytes Hebnix hands a patch it carries
//!   data(path)                an export's bytes, as a string (offsets count from 0)
//!   write(path, offset, bytes)          overwrite bytes inside an export; its size never changes
//!   movie(package, export, file)        swap a GFx movie: `file` (a .swf beside the patch)
//!                             replaces `export` in `package`, over the movie it holds; Remove
//!                             puts back the movie that was there before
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
    Write { path: String, offset: usize, bytes: Vec<u8> },
    /// Not TAGame: a movie in a GFX package, see `install`.
    Movie { package: String, export: String, file: String },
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
    run_with(upk, source, &[])
}

/// `run` where `file(name)` hands the patch one of `files`, for bytes too big to
/// write into its source.
fn run_with(upk: &UpkPackage, source: &str, files: &[(&str, &[u8])]) -> Result<Vec<Op>, String> {
    let lua = Lua::new_with(StdLib::STRING | StdLib::TABLE | StdLib::MATH, mlua::LuaOptions::new())
        .map_err(|e| e.to_string())?;
    lua.set_memory_limit(512 << 20).map_err(|e| e.to_string())?;
    let ops = RefCell::new(Vec::new());
    lua.scope(|scope| {
        let globals = lua.globals();
        // the base library brings these along whatever libraries were asked for
        for file_access in ["dofile", "loadfile", "load"] {
            globals.set(file_access, Value::Nil)?;
        }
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
        globals.set("file", scope.create_function(|lua, name: String| {
            let (_, bytes) = files.iter().find(|(n, _)| *n == name).ok_or_else(|| lua_err(format!("no file '{name}'")))?;
            lua.create_string(bytes)
        })?)?;
        globals.set("data", scope.create_function(|lua, path: String| {
            lua.create_string(export_bytes(upk, &path).map_err(lua_err)?)
        })?)?;
        globals.set("write", scope.create_function(|_, (path, offset, bytes): (String, usize, mlua::String)| {
            ops.borrow_mut().push(Op::Write { path, offset, bytes: bytes.as_bytes().to_vec() });
            Ok(())
        })?)?;
        globals.set("replace", scope.create_function(|_, (path, p): (String, mlua::UserDataRef<Piece>)| {
            ops.borrow_mut().push(Op::Replace { path, script: p.0.clone() });
            Ok(())
        })?)?;
        globals.set("insert_before_tail", scope.create_function(|_, (path, p, tail): (String, mlua::UserDataRef<Piece>, usize)| {
            ops.borrow_mut().push(Op::InsertBeforeTail { path, script: p.0.clone(), tail });
            Ok(())
        })?)?;
        globals.set("movie", scope.create_function(|_, (package, export, file, vanilla): (String, String, String, Option<String>)| {
            // older patch files pass a fourth argument, which is not used
            let _ = vanilla;
            valid_movie(&package, &file).map_err(lua_err)?;
            ops.borrow_mut().push(Op::Movie { package, export, file });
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
            Op::Write { path, offset, bytes } => {
                let at = export_range(upk, path, *offset, bytes.len())?;
                upk.patch(at.start, bytes)?;
            }
            Op::Movie { .. } => {}
        }
    }
    Ok(())
}

/// The bytes `len` long at `offset` inside `path`'s export, as a range of the package image.
fn export_range(upk: &UpkPackage, path: &str, offset: usize, len: usize) -> Result<std::ops::Range<usize>, String> {
    let index = upk.find_object(path).filter(|i| *i > 0).ok_or_else(|| format!("{path} was not found"))? as usize - 1;
    let entry = &upk.exports[index];
    if offset.checked_add(len).is_none_or(|end| end > entry.serial_size) {
        return Err(format!("{path} is {} bytes, a write at {offset} of {len} doesn't fit", entry.serial_size));
    }
    Ok(entry.serial_offset + offset..entry.serial_offset + offset + len)
}

fn export_bytes<'a>(upk: &'a UpkPackage, path: &str) -> Result<&'a [u8], String> {
    let index = upk.find_object(path).filter(|i| *i > 0).ok_or_else(|| format!("{path} was not found"))? as usize - 1;
    let entry = &upk.exports[index];
    Ok(&upk.image[entry.serial_offset..entry.serial_offset + entry.serial_size])
}

// ---- installing -------------------------------------------------------------

use super::{backup_guard, game_path, slot_ledger, upk_history, workshop_menu_ui};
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

/// Bytes a patch overwrote inside an export: what was there and what it wrote.
#[derive(Clone, Serialize, Deserialize)]
struct Written {
    path: String,
    offset: usize,
    before: Vec<u8>,
    after: Vec<u8>,
}

/// A movie a patch swapped in a GFX package. The game's movie and the installed
/// one are kept beside the receipt (`movie_backup`, `movie_installed`).
#[derive(Clone, Serialize, Deserialize)]
struct Swapped {
    package: String,
    export: String,
    file: String,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    id: String,
    /// The patch file as it was installed.
    #[serde(default)]
    source: String,
    functions: Vec<Changed>,
    #[serde(default)]
    data: Vec<Written>,
    #[serde(default)]
    movies: Vec<Swapped>,
}

fn bytes_at(upk: &UpkPackage, w: &Written) -> Option<Vec<u8>> {
    let at = export_range(upk, &w.path, w.offset, w.after.len()).ok()?;
    Some(upk.image[at].to_vec())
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

fn valid_id(id: &str) -> Result<(), String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("a patch id may only hold letters, digits, '-' and '_'".into());
    }
    Ok(())
}

/// A movie patch names a GFX_*_SF.upk package and a .swf file directly in the patches
/// folder.
fn valid_movie(package: &str, file: &str) -> Result<(), String> {
    let stem = package.strip_suffix(".upk").unwrap_or_default();
    if !(stem.starts_with("GFX_") && stem.ends_with("_SF") && stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
        return Err(format!("{package}: movie() only takes a GFX_*_SF.upk package"));
    }
    if file.starts_with('.') || !file.ends_with(".swf") || !file.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return Err(format!("{file}: the movie must be a .swf file name in the patches folder"));
    }
    Ok(())
}

fn movie_backup(cooked: &Path, id: &str, export: &str) -> PathBuf {
    receipts(cooked).join(format!("{id}.{export}.vanilla.swf"))
}

fn movie_installed(cooked: &Path, id: &str, export: &str) -> PathBuf {
    receipts(cooked).join(format!("{id}.{export}.installed.swf"))
}

/// The movie `m` wrote. A receipt from an older release kept no copy of it, so the
/// patch's own .swf file stands in.
fn installed_movie(cooked: &Path, id: &str, m: &Swapped) -> Option<Vec<u8>> {
    std::fs::read(movie_installed(cooked, id, &m.export))
        .or_else(|_| std::fs::read(patches_dir().join(&m.file)))
        .ok()
}

/// The package and the movie it holds now.
fn movie_now(cooked: &Path, package: &str, export: &str) -> Result<(UpkPackage, Vec<u8>), String> {
    let upk = UpkPackage::load(&game_path::resolve(cooked, package))?;
    let swf = workshop_menu_ui::read_movie(&upk, package, export)?;
    Ok((upk, swf))
}

/// A package rewritten beside the live one, waiting to be renamed over it. `new` is the
/// movie it holds once renamed; `old` the receipt entry that stays true if it never is.
struct Staged {
    live: PathBuf,
    temp: PathBuf,
    new: Option<Swapped>,
    old: Option<Swapped>,
}

/// `upk` with `export`'s movie swapped for `swf`, saved beside the live package (not as
/// a .upk, which the game would load) and read back to check it.
fn stage_movie(cooked: &Path, mut upk: UpkPackage, package: &str, export: &str, swf: &[u8]) -> Result<PathBuf, String> {
    let temp = cooked.join(format!("{package}.extpatch.tmp"));
    let result = workshop_menu_ui::swap_movie(&mut upk, package, export, swf)
        .and_then(|()| upk.save_fast(&temp))
        .and_then(|()| {
            let saved = UpkPackage::load(&temp)?;
            if workshop_menu_ui::same(&workshop_menu_ui::read_movie(&saved, package, export)?, swf) {
                Ok(())
            } else {
                Err(format!("The patched {package} failed validation, nothing was written."))
            }
        });
    match result {
        Ok(()) => Ok(temp),
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            Err(error)
        }
    }
}

/// Put `m`'s vanilla movie back, staged. None when the package already holds it.
fn stage_restore(cooked: &Path, id: &str, m: &Swapped) -> Result<Option<Staged>, String> {
    let (upk, current) = movie_now(cooked, &m.package, &m.export)?;
    let vanilla = std::fs::read(movie_backup(cooked, id, &m.export))
        .map_err(|_| format!("The original movie of {} is missing. Verify the game files.", m.package))?;
    if workshop_menu_ui::same(&current, &vanilla) {
        return Ok(None);
    }
    if !installed_movie(cooked, id, m).is_some_and(|ours| workshop_menu_ui::same(&current, &ours)) {
        return Err(format!("{} was changed by something else. Verify the game files, then apply the patch again.", m.package));
    }
    let temp = stage_movie(cooked, upk, &m.package, &m.export, &vanilla)?;
    Ok(Some(Staged { live: game_path::resolve(cooked, &m.package), temp, new: None, old: Some(m.clone()) }))
}

/// Rename every staged package over its live one. Returns the movies the packages hold
/// afterwards, as receipt entries, and the first error.
fn finish(cooked: &Path, label: &str, staged: Vec<Staged>, mut movies: Vec<Swapped>) -> (Vec<Swapped>, Result<(), String>) {
    let mut result = Ok(());
    for s in staged {
        if result.is_ok() {
            match ensure_closed().and_then(|()| swap_in(cooked, &s, label)) {
                Ok(()) => {
                    movies.extend(s.new);
                    continue;
                }
                Err(error) => result = Err(error),
            }
        }
        let _ = std::fs::remove_file(&s.temp);
        movies.extend(s.old);
    }
    (movies, result)
}

/// Rename `s` over its live package and record it in the UPK history, so the backup
/// guard doesn't report the package as changed by something else.
fn swap_in(cooked: &Path, s: &Staged, label: &str) -> Result<(), String> {
    let before = std::fs::read(&s.live).map_err(|e| e.to_string())?;
    std::fs::rename(&s.temp, &s.live).map_err(|e| format!("Could not write {}: {e}", s.live.display()))?;
    upk_history::record_linked(cooked, &s.live, &before, label).or_else(|error| {
        upk_history::replace(&s.live, &before).map_err(|rollback| format!("{error}. Rollback failed: {rollback}"))?;
        Err(error)
    })
}

/// Whether the packages still hold the movies `receipt` swapped in; with `files`, also
/// whether the .swf files beside the patch are still the ones installed.
fn movies_status(cooked: &Path, receipt: &Receipt, files: bool) -> Status {
    for m in &receipt.movies {
        match movie_now(cooked, &m.package, &m.export) {
            Ok((_, swf)) if installed_movie(cooked, &receipt.id, m).is_some_and(|ours| workshop_menu_ui::same(&swf, &ours)) => {}
            _ => return Status::Damaged,
        }
    }
    let changed = |m: &Swapped| std::fs::read(patches_dir().join(&m.file))
        .map_or(true, |swf| installed_movie(cooked, &receipt.id, m).is_none_or(|ours| !workshop_menu_ui::same(&swf, &ours)));
    if files && receipt.movies.iter().any(changed) { Status::Outdated } else { Status::Installed }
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
    for w in receipt.data.iter().rev() {
        let now = bytes_at(upk, w).ok_or_else(|| format!("{} was not found", w.path))?;
        if now == w.after {
            let at = export_range(upk, &w.path, w.offset, w.before.len())?;
            upk.patch(at.start, &w.before)?;
            changed = true;
        } else if now != w.before {
            return Err(format!("{} was changed by something else. Verify the game files, then apply the patch again.", w.path));
        }
    }
    Ok(changed)
}

fn status_in(upk: &UpkPackage, receipt: &Receipt, source: Option<&str>) -> Status {
    let all = receipt.functions.iter().all(|f| script_at(upk, &f.path).is_ok_and(|s| is(&s, &f.after, f.after_refs)))
        && receipt.data.iter().all(|w| bytes_at(upk, w).as_deref() == Some(w.after.as_slice()));
    match (all, source) {
        (false, _) => Status::Damaged,
        (true, Some(text)) if text != receipt.source => Status::Outdated,
        _ => Status::Installed,
    }
}

/// Where `id` stands in the live package. Loads the package, which takes seconds.
pub fn status(cooked: &Path, id: &str) -> Status {
    let Some(receipt) = load_receipt(cooked, id) else { return Status::Absent };
    let Ok(upk) = UpkPackage::load(&game_path::resolve(cooked, PACKAGE)) else { return Status::Damaged };
    let source = std::fs::read_to_string(patches_dir().join(format!("{id}.lua"))).ok();
    match (status_in(&upk, &receipt, source.as_deref()), movies_status(cooked, &receipt, true)) {
        (Status::Damaged, _) | (_, Status::Damaged) => Status::Damaged,
        (Status::Outdated, _) | (_, Status::Outdated) => Status::Outdated,
        (status, _) => status,
    }
}

/// The live package as it would be with `id` removed. Nothing is written.
pub fn package_without(cooked: &Path, id: &str) -> Result<UpkPackage, String> {
    let mut upk = UpkPackage::load(&game_path::resolve(cooked, PACKAGE))?;
    if let Some(receipt) = load_receipt(cooked, id) {
        revert(&mut upk, &receipt)?;
    }
    Ok(upk)
}

/// Drop `id`'s receipt: a verify or game update replaced the package it describes.
pub fn forget(cooked: &Path, id: &str) {
    let _ = std::fs::remove_file(receipts(cooked).join(format!("{id}.json")));
}

/// Whether `id` has a receipt, without loading the package: cheap enough for every frame.
pub fn recorded(cooked: &Path, id: &str) -> bool {
    receipts(cooked).join(format!("{id}.json")).is_file()
}

/// Install `id` again from `source`, which Hebnix carries itself, when its receipt exists
/// but the package no longer matches it: a verify, a game update, or a newer `source`.
pub fn reapply(cooked: &Path, id: &str, source: &str) -> Result<(), String> {
    reapply_with(cooked, id, source, &[], false)
}

/// `reapply` for a patch whose movies Hebnix carries too: (file name, bytes), as
/// `install_with` takes them. A newer movie installs again as well. `any_build` skips the
/// game-build check, as `install_any_build` does.
pub fn reapply_with(cooked: &Path, id: &str, source: &str, files: &[(&str, &[u8])], any_build: bool) -> Result<(), String> {
    let Some(receipt) = load_receipt(cooked, id) else { return Ok(()) };
    let upk = UpkPackage::load(&game_path::resolve(cooked, PACKAGE))?;
    let movies_current = movies_status(cooked, &receipt, false) == Status::Installed
        && receipt.movies.iter().all(|m| files.iter().find(|(name, _)| *name == m.file).is_none_or(|(_, swf)| installed_movie(cooked, id, m).is_some_and(|ours| workshop_menu_ui::same(swf, &ours))));
    match status_in(&upk, &receipt, Some(source)) {
        Status::Installed if movies_current => return Ok(()),
        // the old receipt describes a package that no longer exists
        Status::Damaged => { let _ = std::fs::remove_file(receipts(cooked).join(format!("{id}.json"))); }
        Status::Installed | Status::Outdated | Status::Absent => {}
    }
    install_checked(cooked, id, source, files, !any_build).map(|_| ())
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
    install_with(cooked, id, source, &[])
}

/// `install` where `files` holds the movies `movie()` names, (file name, bytes), for a
/// patch Hebnix carries; a name not in it comes from the patches folder.
pub fn install_with(cooked: &Path, id: &str, source: &str, files: &[(&str, &[u8])]) -> Result<String, String> {
    install_checked(cooked, id, source, files, true)
}

/// `install_with` without the game-build check: applies over whatever build is installed,
/// even when other features' backups still wait for a repatch.
pub fn install_any_build(cooked: &Path, id: &str, source: &str, files: &[(&str, &[u8])]) -> Result<String, String> {
    install_checked(cooked, id, source, files, false)
}

fn install_checked(cooked: &Path, id: &str, source: &str, files: &[(&str, &[u8])], check_build: bool) -> Result<String, String> {
    valid_id(id)?;
    let _lock = super::profile_pictures::PACKAGE_EDIT.lock().map_err(|e| e.to_string())?;
    ensure_closed()?;
    if check_build {
        backup_guard::claim_if_empty(cooked, &cooked.join("Backups"))?;
    }
    let live = game_path::resolve(cooked, PACKAGE);
    let before = std::fs::read(&live).map_err(|e| e.to_string())?;
    let mut upk = UpkPackage::from_bytes(before.clone())?;
    let mut ledger = slot_ledger::open(cooked, &upk)?;
    let old = load_receipt(cooked, id);
    let reverted = match &old {
        Some(old) => revert(&mut upk, old)?,
        None => false,
    };
    ledger.release_owner(&owner(id));
    let ops = run_with(&upk, source, files)?;
    if ops.is_empty() {
        return Err("The patch did not call replace, insert_before_tail, write or movie.".into());
    }
    let mut functions: Vec<Changed> = Vec::new();
    let mut data: Vec<Written> = Vec::new();
    for op in &ops {
        let path = match op {
            Op::Replace { path, .. } | Op::InsertBeforeTail { path, .. } | Op::Write { path, .. } => path,
            Op::Movie { .. } => continue,
        };
        if RESERVED.contains(&path.as_str()) {
            return Err(format!("{path} holds one of Hebnix's own hooks, a patch can't replace it."));
        }
        ledger.claim_export(path, &owner(id))?;
        if let Op::Write { offset, bytes, .. } = op {
            let at = export_range(&upk, path, *offset, bytes.len())?;
            let before = upk.image[at].to_vec();
            apply(&mut upk, std::slice::from_ref(op))?;
            data.push(Written { path: path.clone(), offset: *offset, before, after: bytes.clone() });
            continue;
        }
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
    let mut staged = Vec::new();
    let mut movies = Vec::new();
    if let Err(error) = stage_movies(cooked, id, &ops, old.as_ref(), files, &mut staged, &mut movies) {
        staged.iter().for_each(|s| drop(std::fs::remove_file(&s.temp)));
        return Err(error);
    }
    let mut receipt = Receipt { id: id.into(), source: source.to_owned(), functions, data, movies: Vec::new() };
    if reverted || !receipt.functions.is_empty() || !receipt.data.is_empty() {
        let committed = commit(cooked, &live, &before, &upk, &format!("External patch {id}"), |staged| {
            status_in(staged, &receipt, None) == Status::Installed
        });
        if let Err(error) = committed {
            staged.iter().for_each(|s| drop(std::fs::remove_file(&s.temp)));
            return Err(error);
        }
    }
    // The game has the patch from here on, so whatever goes wrong next, Remove has to know.
    let dir = receipts(cooked);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let save = |receipt: &Receipt| {
        upk_history::replace(&dir.join(format!("{id}.json")), &serde_json::to_vec(receipt).map_err(|e| e.to_string())?)
    };
    receipt.movies = old.as_ref().map(|r| r.movies.clone()).unwrap_or_default();
    save(&receipt)?;
    ledger.save(cooked)?;
    let renamed;
    (receipt.movies, renamed) = finish(cooked, &format!("External patch {id}"), staged, movies);
    save(&receipt)?;
    for m in &receipt.movies {
        if let Ok((_, swf)) = movie_now(cooked, &m.package, &m.export) {
            upk_history::replace(&movie_installed(cooked, id, &m.export), &swf)?;
        }
    }
    renamed?;
    Ok(format!("{id}: {} function(s), {} data write(s), {} movie(s) patched", receipt.functions.len(), receipt.data.len(), receipt.movies.len()))
}

/// Stage the movies `ops` swap in, and put back those an earlier install of `id` swapped
/// that this one no longer does. `movies` gets the entries already true without a rename.
fn stage_movies(cooked: &Path, id: &str, ops: &[Op], old: Option<&Receipt>, files: &[(&str, &[u8])], staged: &mut Vec<Staged>, movies: &mut Vec<Swapped>) -> Result<(), String> {
    let old_movies = old.map(|r| r.movies.as_slice()).unwrap_or_default();
    let mut packages = Vec::new();
    for op in ops {
        let Op::Movie { package, export, file } = op else { continue };
        if packages.contains(package) {
            return Err(format!("{package}: a patch can swap one movie per package"));
        }
        packages.push(package.clone());
        let swf = match files.iter().find(|(name, _)| name == file) {
            Some((_, bytes)) => bytes.to_vec(),
            None => std::fs::read(patches_dir().join(file)).map_err(|e| format!("{file}: {e}"))?,
        };
        if !matches!(swf.get(..3), Some(b"FWS" | b"CWS" | b"GFX" | b"CFX")) {
            return Err(format!("{file} is not a SWF movie"));
        }
        let (upk, current) = movie_now(cooked, package, export)?;
        let earlier = old_movies.iter().find(|m| m.package == *package && m.export == *export);
        // The patch is applied over whatever is there; the backup is the movie Remove
        // puts back, so one of ours is never saved as it.
        let is = |path: PathBuf| std::fs::read(path).is_ok_and(|saved| workshop_menu_ui::same(&saved, &current));
        let already = workshop_menu_ui::same(&current, &swf);
        let ours = already
            || is(movie_installed(cooked, id, export))
            || earlier.and_then(|m| installed_movie(cooked, id, m)).is_some_and(|saved| workshop_menu_ui::same(&saved, &current))
            // one without a receipt: Hebnix's movies carry its name, the game's never do
            || (movie_backup(cooked, id, export).is_file() && current.windows(6).any(|part| part == b"Hebnix"));
        if !ours {
            std::fs::create_dir_all(receipts(cooked)).map_err(|e| e.to_string())?;
            upk_history::replace(&movie_backup(cooked, id, export), &current)?;
        }
        let new = Swapped { package: package.clone(), export: export.clone(), file: file.clone() };
        if already {
            movies.push(new);
            continue;
        }
        let temp = stage_movie(cooked, upk, package, export, &swf)?;
        staged.push(Staged { live: game_path::resolve(cooked, package), temp, new: Some(new), old: earlier.filter(|_| ours).cloned() });
    }
    for m in old_movies.iter().filter(|m| !packages.contains(&m.package)) {
        staged.extend(stage_restore(cooked, id, m)?);
    }
    Ok(())
}

/// Put the original functions back and forget the patch.
pub fn remove(cooked: &Path, id: &str) -> Result<String, String> {
    valid_id(id)?;
    let _lock = super::profile_pictures::PACKAGE_EDIT.lock().map_err(|e| e.to_string())?;
    ensure_closed()?;
    let Some(mut receipt) = load_receipt(cooked, id) else { return Ok(format!("{id} is not installed")) };
    let live = game_path::resolve(cooked, PACKAGE);
    let before = std::fs::read(&live).map_err(|e| e.to_string())?;
    let mut upk = UpkPackage::from_bytes(before.clone())?;
    let mut staged = Vec::new();
    for m in &receipt.movies {
        match stage_restore(cooked, id, m) {
            Ok(restore) => staged.extend(restore),
            Err(error) => {
                staged.iter().for_each(|s: &Staged| drop(std::fs::remove_file(&s.temp)));
                return Err(error);
            }
        }
    }
    let reverted = revert(&mut upk, &receipt).and_then(|changed| {
        if !changed {
            return Ok(());
        }
        commit(cooked, &live, &before, &upk, &format!("Remove external patch {id}"), |staged| {
            receipt.functions.iter().all(|f| script_at(staged, &f.path).is_ok_and(|s| is(&s, &f.before, f.before_refs)))
                && receipt.data.iter().all(|w| bytes_at(staged, w).as_deref() == Some(w.before.as_slice()))
        })
    });
    if let Err(error) = reverted {
        staged.iter().for_each(|s| drop(std::fs::remove_file(&s.temp)));
        return Err(error);
    }
    let mut ledger = slot_ledger::open(cooked, &upk)?;
    ledger.release_owner(&owner(id));
    ledger.save(cooked)?;
    let (left, renamed) = finish(cooked, &format!("Remove external patch {id}"), staged, Vec::new());
    if let Err(error) = renamed {
        // the functions are back; only the movies that stayed are left to remove
        (receipt.functions, receipt.data, receipt.movies) = (Vec::new(), Vec::new(), left);
        upk_history::replace(&receipts(cooked).join(format!("{id}.json")), &serde_json::to_vec(&receipt).map_err(|e| e.to_string())?)?;
        return Err(error);
    }
    for m in &receipt.movies {
        let _ = std::fs::remove_file(movie_backup(cooked, id, &m.export));
        let _ = std::fs::remove_file(movie_installed(cooked, id, &m.export));
    }
    let _ = std::fs::remove_file(receipts(cooked).join(format!("{id}.json")));
    Ok(format!("{id} removed"))
}

/// Install again every patch whose receipt exists but whose functions a verify or a
/// game update put back, so the patches survive them.
pub fn reapply_all(cooked: &Path) -> Result<(), String> {
    for id in available() {
        let Some(receipt) = load_receipt(cooked, &id) else { continue };
        let Ok(upk) = UpkPackage::load(&game_path::resolve(cooked, PACKAGE)) else { return Ok(()) };
        if status_in(&upk, &receipt, None) == Status::Installed && movies_status(cooked, &receipt, false) == Status::Installed {
            continue;
        }
        drop(upk);
        let source = std::fs::read_to_string(patches_dir().join(format!("{id}.lua"))).map_err(|e| e.to_string())?;
        // the old receipt describes a package that no longer exists
        let _ = std::fs::remove_file(receipts(cooked).join(format!("{id}.json")));
        install(cooked, &id, &source)?;
    }
    Ok(())
}
