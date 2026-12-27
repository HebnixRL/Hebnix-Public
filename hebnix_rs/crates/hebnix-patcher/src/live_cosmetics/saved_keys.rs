//! Keeps the saved values from filling up with keys of objects that are gone.
//!
//! Many keys carry the name of a car, wheel, boost or controller, and the game
//! gives each new one a new name. The values are written into the account save, so
//! those keys used to pile up for good. Two things remove them:
//!  - `START` drops every leftover the first time a game session uses the values.
//!  - `Set` lists each object that owns keys, and `Clear` drops an object's keys,
//!    a few entries per frame, once the object no longer exists.
use super::*;

/// Key for the Clear hook. Must run before the session writes a per-object key it relies on.
const START: &str = "HbxKeys.start";
/// Saving an object's path under one of these keys lists the object.
const TRACKED: &str = "|HbxKeys.track|HbxPaintMesh|HbxWheelMesh|";
const TRACK: &str = "HbxKeys.track";

/// First part of every key that carries an object's name, including those only
/// older versions wrote. Nothing here outlives the game session that wrote it.
const FAMILIES: &str = "|HbxNativePaint|HbxChangedPaintLastApplied|HbxNativeRefreshNext|HbxNativeReconcile|HbxItemsWereActive|HbxPaintsMask\
|HbxVanityOriginal|HbxDecalOrigin|HbxDecalCurrent|HbxDecalRequested|HbxDecalSettle|HbxDecalAttempt|HbxDecalPreviewNext\
|HbxBoostOriginal|HbxBoostActive|HbxBoostMode|HbxBoostAppliedState|HbxBagMesh|HbxWheelMaterials\
|HbxRenderNext|HbxAlignmentRefresh|HbxCarColoursApplied|HbxParticleColoursApplied|HbxAnimationNext\
|HbxGoalOwner|HbxGoalLastApplied|HbxPaintRefresh|HbxBoostRefresh|HbxBoostMeterNext|HbxBallTrace\
|HbxDecalTrace75|HbxDecalTrace77|HbxDecalTrace78|HbxDecalTrace79|HbxDecalTrace80|HbxDecalTrace81|HbxDecalTrace82|";

/// Entries looked at per frame while an object's keys are being removed.
const PER_FRAME: i32 = 48;
/// The list is saved too. Objects past this many characters wait for `START`.
const MAX_LIST: i32 = 60_000;
const ALL: i32 = 1 << 20;

fn join(a: Script, b: Script) -> Script { native(0xf8, &[a, b]) }
fn own(p: &UpkPackage, key: &str) -> R<Script> { get_self(p, text(&format!("HbxKeys.{key}"))) }
fn store(p: &UpkPackage, key: &str, value: Script) -> R<Script> { set_self(p, &format!("HbxKeys.{key}"), value) }
fn number(p: &UpkPackage, key: &str) -> R<Script> { Ok(cast(0x44, cast(STRING_TO_FLOAT, own(p, key)?))) }
fn differs(a: Script, b: Script) -> Script { native(0xc0, &[a, b]) }
fn find(p: &UpkPackage, value: Script, part: Script) -> R<Script> { virtual_call(p, "InStr", &[value, part]) }
fn found(p: &UpkPackage, value: Script, part: Script) -> R<Script> { Ok(native(0x9b, &[find(p, value, part)?, int(-1)])) }
fn missing(p: &UpkPackage, value: Script, part: Script) -> R<Script> { Ok(native(0x9a, &[find(p, value, part)?, int(-1)])) }
fn from(p: &UpkPackage, value: Script, at: Script) -> R<Script> { virtual_call(p, "Mid", &[value, at, int(ALL)]) }
fn object(p: &UpkPackage, path: Script) -> R<Script> { call(p, "Core.Object.FindObject", &[path, var(p, 0x20, "Core.Object")?]) }

fn values(p: &UpkPackage) -> R<Script> { var(p, 0x01, "UISavedValues_TA.Values") }
fn count(p: &UpkPackage) -> R<Script> { let mut s = raw(&[0x57, 1]); s.append(&values(p)?); Ok(s) }
/// Clear's own local. The game is done with it before the appended code starts.
fn index(p: &UpkPackage) -> R<Script> { var(p, 0x2b, "UISavedValues_TA.Clear.Idx") }
fn entry_key(p: &UpkPackage) -> R<Script> {
    let mut entry = raw(&[0x57, 0, 0]);
    entry.append(&index(p)?).append(&values(p)?);
    Ok(cast(0x57, member(p, SAVED_VALUE, "Key", entry, false)?))
}
const SAVED_VALUE: &str = "_Types_TA.UISavedKeyValue";
/// Values.Remove(Idx, 1), as the game's own Clear does it.
fn remove(p: &UpkPackage) -> R<Script> {
    let mut s = raw(&[0x0e]);
    s.object(obj(p, "UISavedValues_TA.Values.Values")?).raw(&[0x57, 3]).append(&values(p)?).append(&index(p)?).raw(&[0x26, 0x0b, 0x16]);
    Ok(s)
}
/// Walk Idx down to `stop`, removing the entries `unwanted` picks. Going down, a
/// removal only moves entries that were already looked at.
fn walk(p: &UpkPackage, base: usize, stop: Script, unwanted: Script) -> R<Script> {
    let more = native(0x97, &[index(p)?, stop]);
    let mut body = assign(index(p)?, native(0x93, &[index(p)?, int(1)]));
    body.append(&guard(base + 3 + more.mem_size() + body.mem_size(), unwanted, remove(p)?)?);
    body.raw(&[0x06]).raw(&u16::try_from(base).map_err(|_| "Saved key loop overflow")?.to_le_bytes());
    guard(base, more, body)
}

/// List `target` as an owner of saved keys.
pub(super) fn track(p: &UpkPackage, target: Script) -> R<Script> {
    set(p, TRACK, call(p, "Core.Object.PathName", &[target])?)
}
/// Drop the leftovers of earlier sessions, from another object's function.
pub(super) fn start(p: &UpkPackage) -> R<Script> { context(p, saved(p)?, start_self(p)?, None) }
/// The same from a function of the saved values.
pub(super) fn start_self(p: &UpkPackage) -> R<Script> { call(p, "UISavedValues_TA.Clear", &[cast(0x60, text(START))]) }

/// Appended to UISavedValues_TA.Set. The list reads "\n<path>|<name>\n<path>|<name>\n".
pub(super) fn listed(p: &UpkPackage, base: usize) -> R<Script> {
    let key = cast(0x57, var(p, 0x2b, "UISavedValues_TA.Set.Key")?);
    let path = var(p, 0x2b, "UISavedValues_TA.Set.Value")?;
    let wanted = found(p, text(TRACKED), join(join(text("|"), key), text("|")))?;
    let at = base + 3 + wanted.mem_size();
    // The same car is reported several times per second.
    let fresh = differs(path.clone(), own(p, "last")?);
    let inner = at + 3 + fresh.mem_size();
    let mut body = store(p, "last", path.clone())?;
    let list = own(p, "live")?;
    let unknown = missing(p, list.clone(), join(join(text("\n"), path.clone()), text("|")))?;
    let room = native(0x96, &[native(0xef, &[list.clone()]), int(MAX_LIST)]);
    // Only a path that can be looked up again can show that its object is gone.
    let target = object(p, path.clone())?;
    let exists = items::choose(room, native(0xce, &[target.clone(), raw(&[0x2a])]), raw(&[0x28]))?;
    let line = join(join(join(path, text("|")), cast(0x56, target)), text("\n"));
    let list = items::choose(native(0xcc, &[list.clone(), text("")]), text("\n"), list)?;
    let add = store(p, "live", join(list, line))?;
    let next = inner + body.mem_size();
    body.append(&guard(next, unknown.clone(), guard(next + 3 + unknown.mem_size(), exists, add)?)?);
    guard(base, wanted, guard(at, fresh, body)?)
}

/// Appended to UISavedValues_TA.Clear.
pub(super) fn dispatch(p: &UpkPackage, base: usize) -> R<Script> {
    let key = cast(0x57, var(p, 0x2b, "UISavedValues_TA.Clear.Key")?);
    let starting = native(0xcc, &[key, text(START)]);
    let at = base + 3 + starting.mem_size();
    let mut out = guard(base, starting, new_session(p, at)?)?;
    let frame = menu_view::requested(p)?;
    let at = base + out.mem_size();
    let work = sweep(p, at + 3 + frame.mem_size())?;
    out.append(&guard(at, frame, work)?);
    Ok(out)
}

fn new_session(p: &UpkPackage, base: usize) -> R<Script> {
    let session = items::control_session(p)?;
    let mut init = raw(&[0x0e]);
    init.object(obj(p, "UISavedValues_TA.Get.ReturnValue")?).append(&get_self(p, text("HbxControl.init"))?);
    let mut out = guard(base, native(0xcc, &[session.clone(), text("")]), init)?;
    // Kept with the values, so an account loaded later is cleared as well.
    let new = items::choose(differs(session.clone(), text("")), differs(session.clone(), own(p, "session")?), raw(&[0x28]))?;
    let at = base + out.mem_size();
    let mut clear = store(p, "session", session)?;
    for name in ["live", "last", "dead"] { clear.append(&store(p, name, text(""))?); }
    clear.append(&assign(index(p)?, count(p)?));
    let family = virtual_call(p, "Left", &[entry_key(p)?, find(p, entry_key(p)?, text("."))?])?;
    let leftover = found(p, text(FAMILIES), join(join(text("|"), family), text("|")))?;
    clear.append(&walk(p, at + 3 + new.mem_size() + clear.mem_size(), int(0), leftover)?);
    out.append(&guard(at, new, clear)?);
    Ok(out)
}

/// One step per frame: remove part of a gone object's keys, or else look at the next listed object.
fn sweep(p: &UpkPackage, base: usize) -> R<Script> {
    let busy = differs(own(p, "dead")?, text(""));
    let start = base + 3 + busy.mem_size();
    // The game may have removed entries since the last frame.
    let mut scan = assign(index(p)?, number(p, "at")?);
    scan.append(&guard(start + scan.mem_size(), native(0x97, &[index(p)?, count(p)?]), assign(index(p)?, count(p)?))?);
    scan.append(&store(p, "stop", cast(INT_TO_STRING, native(0x93, &[index(p)?, int(PER_FRAME)])))?);
    let stop = items::choose(native(0x97, &[number(p, "stop")?, int(0)]), number(p, "stop")?, int(0))?;
    // Keys are Hbx<what>.<name> or Hbx<what>.<path>.<name>, some with more after that.
    // `dead` holds ".<name>.", so X_7 never matches X_79.
    let key = join(entry_key(p)?, text("."));
    let ours = native(0xcc, &[virtual_call(p, "Left", &[entry_key(p)?, int(3)])?, text("Hbx")]);
    let belongs = items::choose(ours, found(p, key, own(p, "dead")?)?, raw(&[0x28]))?;
    scan.append(&walk(p, start + scan.mem_size(), stop, belongs)?);
    scan.append(&store(p, "at", cast(INT_TO_STRING, index(p)?))?);
    scan.append(&guard(start + scan.mem_size(), native(0x9a, &[index(p)?, int(0)]), store(p, "dead", text(""))?)?);
    scan.append(&ret(raw(&[0x0b])));
    let mut out = guard(base, busy, scan)?;

    let controller = menu_view::controller(p)?;
    let time = field(p, field(p, controller.clone(), "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
    let next = cast(STRING_TO_FLOAT, own(p, "next")?);
    // The second test covers a clock that restarted with a new level.
    let due = items::choose(native(0xb1, &[time.clone(), next.clone()]), raw(&[0x27]),
        native(0xb0, &[time.clone(), native(0xaf, &[next, float(1.)])]))?;
    let at = base + out.mem_size();
    let start = at + 3 + due.mem_size();
    let mut check = store(p, "next", cast(FLOAT_TO_STRING, native(0xae, &[time, float(0.1)])))?;
    // PlayerTick keeps keys per controller, but has no room to list it there.
    check.append(&store(p, "track", call(p, "Core.Object.PathName", &[controller])?)?);
    let list = own(p, "live")?;
    let line = own(p, "line")?;
    check.append(&store(p, "line", from(p, list.clone(), int(1))?)?);
    check.append(&store(p, "line", virtual_call(p, "Left", &[line.clone(), find(p, line.clone(), text("\n"))?])?)?);
    let any = differs(line.clone(), text(""));
    let inner = start + check.mem_size() + 3 + any.mem_size();
    // Take the first object off the list. It goes back on the end if it still exists.
    let mut look = store(p, "live", from(p, list.clone(), native(0x92, &[native(0xef, &[line.clone()]), int(1)]))?)?;
    let bar = find(p, line.clone(), text("|"))?;
    look.append(&store(p, "path", virtual_call(p, "Left", &[line.clone(), bar.clone()])?)?);
    look.append(&store(p, "name", from(p, line.clone(), native(0x92, &[bar, int(1)]))?)?);
    let gone = items::dead(p, object(p, own(p, "path")?)?)?;
    let shown = inner + look.mem_size();
    let mut drop = store(p, "last", text(""))?;
    // Another listed object can have the same name in a different place.
    let unique = missing(p, list.clone(), join(join(text("|"), own(p, "name")?), text("\n")))?;
    let mut begin = store(p, "dead", join(join(text("."), own(p, "name")?), text(".")))?;
    begin.append(&store(p, "at", cast(INT_TO_STRING, count(p)?))?);
    drop.append(&guard(shown + 3 + gone.mem_size() + drop.mem_size(), unique, begin)?);
    drop.append(&ret(raw(&[0x0b])));
    look.append(&guard(shown, gone, drop)?);
    look.append(&store(p, "live", join(join(list, line), text("\n")))?);
    check.append(&guard(start + check.mem_size(), any, look)?);
    out.append(&guard(at, due, check)?);
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    const MATCH: &str = "Level.PlayerController_TA_0";

    #[derive(Clone, Debug, PartialEq)]
    enum V { Int(i32), Float(f32), Str(String), Bool(bool), Obj(Option<String>), Nothing }
    impl V {
        fn int(&self) -> i32 { if let V::Int(v) = self { *v } else { panic!("not an int: {self:?}") } }
        fn float(&self) -> f32 { if let V::Float(v) = self { *v } else { panic!("not a float: {self:?}") } }
        fn str(&self) -> &str { if let V::Str(v) = self { v } else { panic!("not a string: {self:?}") } }
        fn bool(&self) -> bool { if let V::Bool(v) = self { *v } else { panic!("not a bool: {self:?}") } }
        fn obj(&self) -> Option<&str> { if let V::Obj(v) = self { v.as_deref() } else { panic!("not an object: {self:?}") } }
    }

    /// The game's side: its saved values, which objects exist, and the clock.
    struct Game<'a> { p: &'a UpkPackage, set: Script, clear: Script, values: Vec<(String, String)>, objects: BTreeSet<String>, session: String, booted: bool, time: f32, steps: usize,
        /// The file on disk, the last value returned, and text left in a return slot.
        file: String, returned: V, leaked: usize,
        /// The player's controller and match car, and reads through a missing object.
        controller: &'static str, car: Option<&'static str>, warnings: usize }
    /// One call of a generated script. Positions are in-memory ones, as in the game.
    struct Frame { code: Vec<u8>, at: usize, refs: Vec<usize>, key: String, value: String, idx: i32, slot: String }
    enum Flow { Next, Jump(usize), Return }

    impl Game<'_> {
        fn get(&mut self, key: &str) -> String {
            if key == "HbxControl.init" { self.booted = true; return String::new(); }
            self.values.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).unwrap_or_default()
        }
        fn set(&mut self, key: &str, value: &str) {
            match self.values.iter_mut().find(|(k, _)| k == key) {
                Some(entry) => entry.1 = value.into(),
                None => self.values.push((key.into(), value.into())),
            }
            self.run(self.set.clone(), key, value);
        }
        fn clear(&mut self, key: &str) { self.run(self.clear.clone(), key, ""); }
        fn has(&self, key: &str) -> bool { self.values.iter().any(|(k, _)| k == key) }
        fn frames(&mut self, count: usize) { for _ in 0..count { self.time += 0.02; self.clear("HbxMenu.run"); } }

        fn run(&mut self, script: Script, key: &str, value: &str) {
            let mut f = Frame { code: script.bytes().to_vec(), at: 0, refs: vec![], key: key.into(), value: value.into(), idx: -1, slot: String::new() };
            // Find the statement at each memory position, for jumps.
            let mut starts = BTreeMap::new();
            while f.at < f.code.len() { starts.insert(f.at + 4 * f.refs.len(), (f.at, f.refs.len())); self.skip(&mut f); }
            starts.insert(f.at + 4 * f.refs.len(), (f.at, f.refs.len()));
            let refs = f.refs.clone();
            f.at = 0; f.refs.clear();
            while f.at < f.code.len() {
                self.steps += 1;
                assert!(self.steps < 5_000_000, "the script never ends");
                match self.statement(&mut f) {
                    Flow::Next => {},
                    Flow::Return => return,
                    Flow::Jump(to) => { let (at, n) = starts[&to]; f.at = at; f.refs = refs[..n].to_vec(); },
                }
            }
        }
        fn byte(&self, f: &mut Frame) -> u8 { f.at += 1; f.code[f.at - 1] }
        fn word(&self, f: &mut Frame) -> usize { f.at += 2; u16::from_le_bytes([f.code[f.at - 2], f.code[f.at - 1]]) as usize }
        fn i32(&self, f: &mut Frame) -> i32 { f.at += 4; i32::from_le_bytes(f.code[f.at - 4..f.at].try_into().unwrap()) }
        fn path(&self, f: &mut Frame) -> String {
            f.refs.push(f.at);
            let index = self.i32(f);
            self.p.object_path(index).replace("_-2", "")
        }
        fn name(&self, f: &mut Frame) -> String { let index = self.i32(f); f.at += 4; self.p.names[index as usize].clone() }

        fn skip(&mut self, f: &mut Frame) {
            let op = self.byte(f);
            match op {
                0x06 => { self.word(f); },
                0x07 => { self.word(f); self.skip(f); },
                0x0f => { self.skip(f); self.skip(f); },
                0x0e => { self.path(f); self.skip(f); },
                0x04 | 0x5e => self.skip(f),
                0x01 | 0x20 | 0x2b => { self.path(f); },
                0x2e => { self.path(f); self.skip(f); },
                0x35 => { self.path(f); self.path(f); self.word(f); self.skip(f); },
                0x38 => { self.byte(f); self.skip(f); },
                0x12 | 0x19 => { self.byte(f); self.skip(f); self.word(f); self.path(f); self.byte(f); self.skip(f); },
                0x45 => { self.skip(f); self.word(f); self.skip(f); self.word(f); self.skip(f); },
                0x57 => match self.byte(f) {
                    0 => { self.byte(f); self.skip(f); self.skip(f); },
                    1 => self.skip(f),
                    3 => { self.skip(f); self.skip_args(f); },
                    other => panic!("array op {other}"),
                },
                0x1b => { self.name(f); self.skip_args(f); },
                0x1c => { self.path(f); self.skip_args(f); },
                0x1d | 0x1e => { self.i32(f); },
                0x1f => while self.byte(f) != 0 {},
                0x0b | 0x26 | 0x27 | 0x28 | 0x2a | 0x48 => {},
                0x80..=0xff => self.skip_args(f),
                other => panic!("op {other:02x}"),
            }
        }
        fn skip_args(&mut self, f: &mut Frame) { while f.code[f.at] != 0x16 { self.skip(f); } f.at += 1; }

        fn statement(&mut self, f: &mut Frame) -> Flow {
            match f.code[f.at] {
                0x06 => { f.at += 1; Flow::Jump(self.word(f)) },
                0x07 => { f.at += 1; let to = self.word(f); if self.eval(f).bool() { Flow::Next } else { Flow::Jump(to) } },
                0x04 => { f.at += 1; self.returned = self.eval(f); self.leaked += f.slot.len(); Flow::Return },
                0x0f => {
                    f.at += 1;
                    assert_eq!(self.byte(f), 0x2b);
                    match self.path(f).as_str() {
                        "UISavedValues_TA.Get.ReturnValue" => f.slot = self.eval(f).str().into(),
                        "UISavedValues_TA.Clear.Idx" | "UISavedValues_TA.Get.Idx" => f.idx = self.eval(f).int(),
                        other => panic!("assignment to {other}"),
                    }
                    Flow::Next
                },
                0x0e => { f.at += 1; self.path(f); self.eval(f); Flow::Next },
                0x12 | 0x19 | 0x1c | 0x5e => { self.eval(f); Flow::Next },
                other => panic!("statement {other:02x}"),
            }
        }
        fn args(&mut self, f: &mut Frame) -> Vec<V> {
            let mut out = vec![];
            while f.code[f.at] != 0x16 { out.push(self.eval(f)); }
            f.at += 1;
            out
        }
        /// Object fields the scripts read on the way to the session and the clock.
        fn field(&self, path: &str) -> V {
            match path.rsplit('.').next().unwrap() {
                "GamePlayers" | "ReferencedObjects" | "WorldInfo" => V::Obj(Some(path.into())),
                "Actor" => V::Obj(Some(self.controller.into())),
                "Car" => V::Obj(self.car.map(Into::into)),
                "Game" => V::Obj(Some(if self.controller == MATCH { "Level.GameInfo_Soccar_TA_0" } else { "Level.GameInfo_GFxMenu_TA_0" }.into())),
                "CarPreviewSet" | "Player" | "DataStore" =>V::Obj(Some(path.into())),
                "CarMesh" => V::Obj(Some("Level.Car.Mesh".into())),
                "RealTimeSeconds" => V::Float(self.time),
                "Label" => V::Str(self.session.clone()),
                other => panic!("field {other} of {path}"),
            }
        }
        fn eval(&mut self, f: &mut Frame) -> V {
            match self.byte(f) {
                0x1d => V::Int(self.i32(f)),
                0x1e => V::Float(f32::from_bits(self.i32(f) as u32)),
                0x1f => { let start = f.at; while self.byte(f) != 0 {} V::Str(String::from_utf8(f.code[start..f.at - 1].to_vec()).unwrap()) },
                0x20 => V::Obj(Some(self.path(f))),
                0x26 => V::Int(1), 0x27 => V::Bool(true), 0x28 => V::Bool(false), 0x2a => V::Obj(None), 0x0b | 0x48 => V::Nothing,
                0x01 => { let path = self.path(f); self.field(&path) },
                0x2b => match self.path(f).rsplit('.').next().unwrap() {
                    "Idx" => V::Int(f.idx), "Key" => V::Str(f.key.clone()), "Value" => V::Str(f.value.clone()), "ReturnValue" => V::Str(f.slot.clone()),
                    other => panic!("local {other}"),
                },
                0x2e => {
                    let class = self.path(f);
                    let value = self.eval(f);
                    let fails = class == "PlayerController_TA" && !value.obj().is_some_and(|o| o.contains(".PlayerController_TA_"));
                    let fails = fails || class == "GameInfo_GFxMenu_TA" && !value.obj().is_some_and(|o| o.contains(".GameInfo_GFxMenu_TA_"));
                    if fails { V::Obj(None) } else { value }
                },
                0x5e => self.eval(f),
                0x12 | 0x19 => {
                    self.byte(f);
                    let target = self.eval(f);
                    self.word(f); self.path(f); self.byte(f);
                    if target == V::Obj(None) { self.warnings += 1; self.skip(f); return V::Obj(None); }
                    self.eval(f)
                },
                0x35 => {
                    assert_eq!(self.path(f), "_Types_TA.UISavedKeyValue.Key");
                    self.path(f); self.word(f);
                    assert_eq!([self.byte(f), self.byte(f), self.byte(f)], [0x57, 0, 0]);
                    let index = self.eval(f).int();
                    assert_eq!(self.byte(f), 0x01);
                    assert_eq!(self.path(f), "UISavedValues_TA.Values");
                    V::Str(self.values[index as usize].0.clone())
                },
                0x38 => { let kind = self.byte(f); let value = self.eval(f); match kind {
                    0x57 | 0x60 => value,
                    0x4c => V::Float(value.str().parse().unwrap_or(0.)),
                    0x55 => V::Str(format!("{:.4}", value.float())),
                    0x53 => V::Str(value.int().to_string()),
                    0x44 => V::Int(value.float() as i32),
                    0x56 => V::Str(value.obj().map_or("None", |o| o.rsplit('.').next().unwrap()).into()),
                    other => panic!("cast {other:02x}"),
                } },
                0x45 => {
                    let yes = self.eval(f).bool();
                    self.word(f); let a = if yes { self.eval(f) } else { self.skip(f); V::Nothing };
                    self.word(f); if yes { self.skip(f); a } else { self.eval(f) }
                },
                0x57 => match self.byte(f) {
                    0 => { self.byte(f); self.eval(f); self.eval(f) },
                    1 if f.code[f.at] == 0x01 => { f.at += 1; self.path(f); V::Int(self.values.len() as i32) },
                    1 => { self.eval(f); V::Int(1) },
                    3 => {
                        assert_eq!(self.byte(f), 0x01);
                        assert_eq!(self.path(f), "UISavedValues_TA.Values");
                        let args = self.args(f);
                        assert_eq!(args[1..], [V::Int(1), V::Nothing]);
                        self.values.remove(args[0].int() as usize);
                        V::Nothing
                    },
                    other => panic!("array op {other}"),
                },
                0x1b => { let name = self.name(f); let a = self.args(f); match name.as_str() {
                    "InStr" => V::Int(a[0].str().find(a[1].str()).map_or(-1, |i| i as i32)),
                    "Left" => V::Str(a[0].str().chars().take(a[1].int().max(0) as usize).collect()),
                    "Mid" => V::Str(a[0].str().chars().skip(a[1].int().max(0) as usize).take(a[2].int() as usize).collect()),
                    "LoadFileToString" => { f.slot = if a[0].str() == "live.ini" { self.file.clone() } else { String::new() }; V::Bool(true) },
                    other => panic!("function {other}"),
                } },
                0x1c => { let path = self.path(f); let a = self.args(f); match path.as_str() {
                    "UISavedValues_TA.Get" => V::Str(self.get(&a[0].str().to_string())),
                    "UISavedValues_TA.Set" => { self.set(&a[0].str().to_string(), &a[1].str().to_string()); V::Nothing },
                    "Core.Object.PathName" => V::Str(a[0].obj().unwrap_or("None").into()),
                    "Core.Object.FindObject" => V::Obj(Some(a[0].str().to_string()).filter(|path| self.objects.contains(path)
                        || self.booted && path.contains("HbxLiveColourReferences"))),
                    "Core.Object.IsPendingKill" => V::Bool(false),
                    "CarPreviewSet_TA.GetPlayerCarPreviewActor" => V::Obj(Some("Level.Preview".into())),
                    "ProjectX.GFxEngine_X.GetInstance" => V::Obj(Some("GFx".into())),
                    "ProjectX.GFxEngine_X.FindShell" => V::Obj(self.objects.get("Shell").cloned()),
                    "ProjectX.GFxDataStore_X.GetObject" => V::Obj(match a[0].obj().unwrap() {
                        "GFxData_PlayerTitles_TA" => self.objects.get("TitleList").cloned(),
                        class => self.objects.get(class).cloned(),
                    }),
                    "GFxData_PlayerTitles_TA.UpdatePlayerTitles" => { self.values.push(("Rebuilt".into(), String::new())); V::Nothing },
                    "GFxData_Products_TA.OnProductsRefreshed" | "GFxData_ProductFilter_TA.HandleBatchPreviewQuantity" => {
                        self.values.push(("Redrawn".into(), path)); V::Nothing
                    },
                    "Engine.Engine.GetEngine" => V::Obj(Some("Engine".into())), SAVED_HELPER => V::Obj(Some("Saved".into())),
                    other => panic!("call {other}"),
                } },
                op @ 0x80..=0xff => { let a = self.args(f); match op {
                    0xcc => V::Bool(a[0].str() == a[1].str()), 0xc0 => V::Bool(a[0].str() != a[1].str()),
                    0xf8 => V::Str(format!("{}{}", a[0].str(), a[1].str())), 0xef => V::Int(a[0].str().len() as i32),
                    0x9a => V::Bool(a[0].int() == a[1].int()), 0x9b => V::Bool(a[0].int() != a[1].int()),
                    0x96 => V::Bool(a[0].int() < a[1].int()), 0x97 => V::Bool(a[0].int() > a[1].int()),
                    0x90 => V::Int(a[0].int() * a[1].int()), 0x92 => V::Int(a[0].int() + a[1].int()), 0x93 => V::Int(a[0].int() - a[1].int()),
                    0xce => V::Bool(a[0].obj() != a[1].obj()), 0x81 => V::Bool(!a[0].bool()),
                    0xc9 => V::Str(a[0].str().replace(a[1].str(), a[2].str())),
                    0xae => V::Float(a[0].float() + a[1].float()), 0xaf => V::Float(a[0].float() - a[1].float()),
                    0xb0 => V::Bool(a[0].float() < a[1].float()), 0xb1 => V::Bool(a[0].float() > a[1].float()),
                    other => panic!("native {other:02x}"),
                } },
                other => panic!("expression {other:02x}"),
            }
        }
    }

    /// Runs the generated scripts against a pretend game. Needs an install without
    /// the live hooks: set HEBNIX_TEST_COOKED to the CookedPCConsole folder.
    #[test]
    fn keys_go_with_their_object_and_leftovers_at_start() {
        let Ok(cooked) = std::env::var("HEBNIX_TEST_COOKED") else { return };
        let mut p = UpkPackage::load(&std::path::Path::new(&cooked).join("TAGame.upk")).unwrap();
        let mut ledger = Ledger::default();
        prepare_names(&mut p, &mut ledger).unwrap();
        prepare_imports(&mut p, &ledger).unwrap();
        let (set, clear) = (listed(&p, 0).unwrap(), dispatch(&p, 0).unwrap());
        validate(&set, 0).unwrap();
        validate(&clear, 0).unwrap();
        let mut game = Game { p: &p, set, clear, values: vec![], objects: BTreeSet::new(), session: "today".into(), booted: false, time: 0., steps: 0, file: String::new(), returned: V::Nothing, leaked: 0, controller: MATCH, car: None, warnings: 0 };

        // An old session's leftovers, mixed with settings and the game's own values.
        for i in 0..700 {
            game.values.push((format!("HbxNativePaint.Index.StaticMeshComponent_TA_{i}.Wheels"), "3".into()));
            game.values.push((format!("HbxDecalOrigin.Old_P.TheWorld:PersistentLevel.Car_TA_{i}.CarMeshComponent_TA_1"), "x".into()));
            if i % 7 == 0 { game.values.push((format!("GameValue{i}.Seen"), "1".into())); }
        }
        for key in ["HbxLiveCache", "HbxGrad.boost.r", "HbxBag.bag.enabled", "Tutorial"] { game.values.push((key.into(), "keep".into())); }
        game.values.push(("HbxKeys.live".into(), "\nOld.Car|Car\n".into()));
        game.values.push(("HbxKeys.session".into(), "yesterday".into()));
        game.clear(START);
        assert!(!game.values.iter().any(|(k, _)| k.starts_with("HbxNativePaint") || k.starts_with("HbxDecalOrigin")), "leftovers survived");
        assert_eq!(game.values.iter().filter(|(k, _)| k.starts_with("GameValue")).count(), 100);
        for key in ["HbxLiveCache", "HbxGrad.boost.r", "HbxBag.bag.enabled", "Tutorial"] { assert_eq!(game.get(key), "keep"); }
        assert_eq!(game.get("HbxKeys.live"), "");

        // Two cars whose names share a start, and one wheel name used in two places.
        let own_keys = |name: &str| [format!("HbxNativePaint.Index.{name}.Wheels"), format!("HbxBoostMode.{name}"),
            format!("HbxDecalOrigin.Level.{name}"), format!("HbxBoostOriginal.C.{name}.105.5338.Tint.R")];
        for path in ["Level.Mesh_7", "Level.Mesh_79", "Level.A.Wheel_1", "Level.B.Wheel_1", "Level.PlayerController_TA_0"] {
            game.objects.insert(path.into());
            game.set(TRACK, path);
            for key in own_keys(path.rsplit('.').next().unwrap()) { game.set(&key, "1"); }
        }
        game.set("HbxPaintMesh", "Level.Never_Existed");
        assert!(!game.get("HbxKeys.live").contains("Never_Existed"));
        // A second start in the same session must not touch what is in use.
        game.clear(START);
        game.frames(400);
        for name in ["Mesh_7", "Mesh_79", "Wheel_1"] { for key in own_keys(name) { assert!(game.has(&key), "{key} went while its object exists"); } }

        game.objects.remove("Level.Mesh_7");
        game.objects.remove("Level.A.Wheel_1");
        game.frames(400);
        for key in own_keys("Mesh_7") { assert!(!game.has(&key), "{key} is still there"); }
        for name in ["Mesh_79", "Wheel_1"] { for key in own_keys(name) { assert!(game.has(&key), "{key} went with another object"); } }
        game.objects.remove("Level.B.Wheel_1");
        game.frames(400);
        for key in own_keys("Wheel_1") { assert!(!game.has(&key), "{key} is still there"); }

        // A long session: a new car every second must not grow the table or the list.
        let settled = game.values.len();
        for i in 1000..1200 {
            let path = format!("Level.Mesh_{i}");
            game.objects.insert(path.clone());
            game.set(TRACK, &path);
            for key in own_keys(&format!("Mesh_{i}")) { game.set(&key, "1"); }
            game.frames(50);
            game.objects.remove(&path);
        }
        game.frames(1500);
        assert_eq!(game.values.len(), settled, "keys pile up");
        assert_eq!(game.get("HbxKeys.live").matches('|').count(), 2);
        assert_eq!(game.get("HbxLiveCache"), "keep");

        // The next launch clears again however few there are.
        game.session = "tomorrow".into();
        game.clear(START);
        assert!(!own_keys("Mesh_79").iter().any(|key| game.has(key)));
    }

    /// Text left in Get's return slot is never freed by the game.
    #[test]
    fn settings_reads_leave_nothing_behind() {
        let Ok(cooked) = std::env::var("HEBNIX_TEST_COOKED") else { return };
        let mut p = UpkPackage::load(&std::path::Path::new(&cooked).join("TAGame.upk")).unwrap();
        let mut ledger = Ledger::default();
        prepare_names(&mut p, &mut ledger).unwrap();
        prepare_imports(&mut p, &ledger).unwrap();
        let lookup = settings_lookup(&p, 0, std::path::Path::new("live.ini"), std::path::Path::new("runtime.ini")).unwrap();
        validate(&lookup, 0).unwrap();
        let mut game = Game { p: &p, set: Script::new(), clear: Script::new(), values: vec![], objects: BTreeSet::new(), session: "today".into(),
            booted: true, time: 0., steps: 0, file: String::new(), returned: V::Nothing, leaked: 0, controller: MATCH, car: None, warnings: 0 };
        let mut read = |file: Option<&str>, key: &str| {
            if let Some(file) = file { game.file = file.into(); }
            game.run(lookup.clone(), key, "");
            assert_eq!(game.leaked, 0, "{key} left text in the return slot");
            game.returned.str().to_string()
        };
        let long = "x".repeat(100);
        let file = format!("\r\nHbxLive.version=1\r\nHbxLive.camber=-2.5\r\nHbxLive.bad=1e9\r\nHbxLive.decal-asset.A=Pack.{long}\r\nHbxLive.ball-texture=Ball.Tex\r\n\
            HbxLive.player-name=Somebody\r\nHbxLive.bind.load.key=F5\r\nHbxLive.boost-meter.x=Boost.Tex\r\nHbxLive.end=1\r\n");
        assert_eq!(read(Some(&file), "HbxLive.refresh"), "");
        for (key, value) in [("camber", "-2.5"), ("bad", "0"), ("wheels.enabled", "0"), ("decal-asset.A", &format!("Pack.{long}")), ("ball-texture", "Ball.Tex"),
            ("player-name", "Somebody"), ("bind.load.key", "F5"), ("boost-meter.x", "Boost.Tex")] {
            assert_eq!(read(None, &format!("HbxLive.{key}")), value, "{key}");
        }
        assert_eq!(read(None, "HbxControl.quit"), "0");
        // A file cut short, one with the wrong header, and an empty one.
        for broken in ["\nHbxLive.version=1\nHbxLive.camber=3\n", "something else entirely", ""] {
            read(Some(broken), "HbxLive.refresh");
            assert_eq!(read(None, "HbxLive.camber"), "0");
        }
    }

    /// Batches: the hooks must cut the lists exactly where the app put them together.
    #[test]
    fn batch_lists_are_read_back() {
        let Ok(cooked) = std::env::var("HEBNIX_TEST_COOKED") else { return };
        let mut p = UpkPackage::load(&std::path::Path::new(&cooked).join("TAGame.upk")).unwrap();
        let mut ledger = Ledger::default();
        prepare_names(&mut p, &mut ledger).unwrap();
        prepare_imports(&mut p, &ledger).unwrap();
        let mut game = Game { p: &p, set: Script::new(), clear: Script::new(), values: vec![], objects: BTreeSet::new(), session: "today".into(),
            booted: true, time: 0., steps: 0, file: String::new(), returned: V::Nothing, leaked: 0, controller: MATCH, car: None, warnings: 0 };
        let header = "HBXI2\ntoken#1\nSteam|1|0\n0123456789abcdef0123456789abcdef\n";
        let rules: Vec<(i64, i64)> = (0..12).map(|i| (if i == 11 { 16_777_216 } else { 20 + i * 977 }, i * 24)).collect();
        let list: String = rules.iter().map(|(product, fallback)| format!("{product:08}{fallback:08}")).collect();
        game.file = format!("{header}12\n{list}\n{{}}\n");
        for (index, (product, fallback)) in rules.iter().enumerate() {
            USE_SAVED_HELPER.set(true); let script = inventory::test_scripts::rule(&p, header, "12", index as i32).unwrap(); USE_SAVED_HELPER.set(false);
            validate(&script, 0).unwrap();
            game.run(script, "", "");
            assert_eq!(game.get("HbxInventoryProduct").parse(), Ok(*product));
            assert_eq!(game.get("HbxInventoryFallback").parse(), Ok(*fallback));
        }
        let slots: Vec<(u8, usize, String)> = (0..28).map(|i| ((i % 2) as u8, i / 2, format!("{:032X}", (i as u128 + 1) << 64 | 7))).collect();
        let list: String = slots.iter().map(|(team, slot, id)| format!("{team}{slot:02}{id}")).collect();
        game.set("HbxLoadout.list", &list);
        for (index, (team, slot, id)) in slots.iter().enumerate() {
            let script = loadouts::test_scripts::entry(&p, index as i32).unwrap();
            validate(&script, 0).unwrap();
            game.run(script, "", "");
            assert_eq!([game.get("HbxLoadout.f3"), game.get("HbxLoadout.f4"), game.get("HbxLoadout.f5")], [team.to_string(), slot.to_string(), id.clone()]);
        }
    }

    /// A title added while its item was already in the inventory: the garage lists it once it can.
    #[test]
    fn a_new_title_rebuilds_the_title_list_once() {
        let Ok(cooked) = std::env::var("HEBNIX_TEST_COOKED") else { return };
        let mut p = UpkPackage::load(&std::path::Path::new(&cooked).join("TAGame.upk")).unwrap();
        let mut ledger = Ledger::default();
        prepare_names(&mut p, &mut ledger).unwrap();
        prepare_imports(&mut p, &ledger).unwrap();
        let script = titles::rebuild_list(&p, 0).unwrap();
        validate(&script, 0).unwrap();
        let mut game = Game { p: &p, set: Script::new(), clear: Script::new(), values: vec![], objects: BTreeSet::new(), session: "today".into(),
            booted: true, time: 0., steps: 0, file: String::new(), returned: V::Nothing, leaked: 0, controller: MATCH, car: None, warnings: 0 };
        let rebuilt = |game: &mut Game| { game.run(script.clone(), "", ""); game.values.iter().filter(|(key, _)| key == "Rebuilt").count() };
        for object in ["Shell", "TitleList"] { game.objects.insert(object.into()); }
        assert_eq!(rebuilt(&mut game), 0, "nothing was added");
        game.set(titles::REBUILD, "1");
        // Loading screens have no menus, or menus without the list yet.
        for object in ["Shell", "TitleList"] {
            game.objects.remove(object);
            assert_eq!(rebuilt(&mut game), 0, "no {object}");
            assert_eq!(game.get(titles::REBUILD), "1", "forgotten without {object}");
            game.objects.insert(object.into());
        }
        assert_eq!(rebuilt(&mut game), 1);
        assert_eq!(rebuilt(&mut game), 1, "rebuilt again");
        assert_eq!(game.warnings, 0);
    }

    /// Items added without a popup: an open garage redraws, and missing menus are left alone.
    #[test]
    fn quiet_items_redraw_the_garage() {
        let Ok(cooked) = std::env::var("HEBNIX_TEST_COOKED") else { return };
        let mut p = UpkPackage::load(&std::path::Path::new(&cooked).join("TAGame.upk")).unwrap();
        let mut ledger = Ledger::default();
        prepare_names(&mut p, &mut ledger).unwrap();
        prepare_imports(&mut p, &ledger).unwrap();
        let script = inventory::refresh_garage(&p, 0).unwrap();
        validate(&script, 0).unwrap();
        let (filter, products) = ("GFxData_ProductFilter_TA", "GFxData_Products_TA");
        let (counts, list) = ("GFxData_ProductFilter_TA.HandleBatchPreviewQuantity", "GFxData_Products_TA.OnProductsRefreshed");
        for (loaded, expected) in [(vec![], vec![]), (vec![products], vec![list]), (vec![filter], vec![counts]), (vec![filter, products], vec![counts, list])] {
            let mut game = Game { p: &p, set: Script::new(), clear: Script::new(), values: vec![], objects: loaded.iter().map(|class| class.to_string()).collect(), session: "today".into(),
                booted: true, time: 0., steps: 0, file: String::new(), returned: V::Nothing, leaked: 0, controller: MATCH, car: None, warnings: 0 };
            game.run(script.clone(), "", "");
            assert_eq!(game.values.iter().map(|(_, call)| call.as_str()).collect::<Vec<_>>(), expected, "{loaded:?}");
            assert_eq!(game.warnings, 0, "{loaded:?} logs a warning");
        }
    }

    /// The menu has no match car. Looking for one there logged a warning every frame.
    #[test]
    fn no_match_car_is_no_warning() {
        let Ok(cooked) = std::env::var("HEBNIX_TEST_COOKED") else { return };
        let mut p = UpkPackage::load(&std::path::Path::new(&cooked).join("TAGame.upk")).unwrap();
        let mut ledger = Ledger::default();
        prepare_names(&mut p, &mut ledger).unwrap();
        prepare_imports(&mut p, &ledger).unwrap();
        let other = "CarMeshComponent_TA";
        let mesh = bagged::match_car_mesh(&p, var(&p, 0x01, "Engine.Player.Actor").unwrap(), var(&p, 0x20, other).unwrap()).unwrap();
        let mut game = Game { p: &p, set: Script::new(), clear: Script::new(), values: vec![], objects: BTreeSet::new(), session: "today".into(),
            booted: true, time: 0., steps: 0, file: String::new(), returned: V::Nothing, leaked: 0, controller: MATCH, car: None, warnings: 0 };
        for (controller, car, expected) in [("Level.PlayerController_Menu_TA_0", None, other), (MATCH, None, other), (MATCH, Some("Level.Car"), "Level.Car.Mesh")] {
            (game.controller, game.car) = (controller, car);
            game.run(ret(mesh.clone()), "", "");
            assert_eq!(game.returned.obj(), Some(expected), "{controller} {car:?}");
            assert_eq!(game.warnings, 0, "{controller} {car:?} logs a warning");
        }
        // The other way round: a match without a car has no menu preview to fall back on.
        let shown = bagged::shown_mesh(&p, var(&p, 0x01, "Engine.Player.Actor").unwrap()).unwrap();
        for (controller, car, expected) in [("Level.PlayerController_Menu_TA_0", None, Some("Level.Car.Mesh")), (MATCH, None, None), (MATCH, Some("Level.Car"), Some("Level.Car.Mesh"))] {
            (game.controller, game.car) = (controller, car);
            game.run(ret(shown.clone()), "", "");
            assert_eq!(game.returned.obj(), expected, "{controller} {car:?}");
            assert_eq!(game.warnings, 0, "{controller} {car:?} logs a warning");
        }
    }
}
