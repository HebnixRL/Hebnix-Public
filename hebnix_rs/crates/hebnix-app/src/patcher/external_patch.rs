//! External patches: a Lua file that builds function bodies for a package, so a
//! patch can change without rebuilding Hebnix. The file is a macro language over
//! `Script`, the same pieces the Rust patchers use, in the shape of
//! E:\rl-checkpoint\checkpoint.py (see `patches/checkpoint.lua`).
//!
//!   ref(path)                 object reference; exactly one object may match
//!   name(text)                the 8 bytes of a name (lowest index), as a string
//!   E(...)                    join strings (raw bytes), refs and pieces into a piece
//!   piece(bytes, refs)        a piece from raw bytes holding `refs` references
//!   bytes(p), refs(p), mem(p) a piece's bytes, reference count, size in memory
//!   assemble(items, base?)    items: {"stmt", p} {"jn", label, cond} {"j", label} {"lbl", name},
//!                             lists of items nest; jump targets start at `base` (default 0)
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

    /// The Lua port must produce the same function bodies as checkpoint.py in E:/rl-checkpoint.
    /// HEBNIX_UPK_TEST_SOURCE: clean TAGame.upk; HEBNIX_CHECKPOINT_PY: its output from
    /// `python -I checkpoint.py <clean> <out>`.
    #[test]
    #[ignore = "requires HEBNIX_UPK_TEST_SOURCE and HEBNIX_CHECKPOINT_PY"]
    fn checkpoint_matches_python() {
        let source = std::env::var("HEBNIX_UPK_TEST_SOURCE").unwrap();
        let python = std::env::var("HEBNIX_CHECKPOINT_PY").unwrap();
        let mut upk = UpkPackage::load(std::path::Path::new(&source)).unwrap();
        let ops = run(&upk, include_str!("../../ext-patches/checkpoint.lua")).unwrap();
        assert_eq!(ops.len(), 2);
        apply(&mut upk, &ops).unwrap();
        let expected = UpkPackage::load(std::path::Path::new(&python)).unwrap();
        for path in ["PlayerController_TA.Driving.PlayerMove", "InputRecorder_TA.StartRecord"] {
            let script = |p: &UpkPackage| {
                let e = &p.exports[p.find_object(path).unwrap() as usize - 1];
                Script::of_function(&p.image[e.serial_offset..e.serial_offset + e.serial_size]).unwrap()
            };
            let (ours, theirs) = (script(&upk), script(&expected));
            assert_eq!((ours.refs(), ours.bytes()), (theirs.refs(), theirs.bytes()), "{path} differs");
        }
    }
}
