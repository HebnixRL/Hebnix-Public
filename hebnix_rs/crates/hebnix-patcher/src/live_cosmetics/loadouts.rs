//! Live loadout edits. Hebnix writes one command to `loadouts/command.ini`; the
//! inventory poll asks the Contains hook to run it with the stock preset and
//! loadout functions, save through the stock save manager, and answer in
//! `loadouts/ack.ini`. A command runs once: the same text is never run twice.
//!
//! Command (each field on its own line, all six always present):
//! `HBXL1`, inventory token, scope, request ID (32 hex), operation, a, b, c, d.
//! - `RENAME index name`, `DELETE index`, `CREATE name`, `SELECT index`
//!   (CREATE and SELECT equip the preset and open it in the garage, as the garage does)
//! - `EQUIP index team slot instance` (instance as 32 hex digits; a body is
//!   equipped on both teams; paint finishes are slots 7 and 12)
//! - `EQUIPSET index count list -`: `EQUIP` for many slots, in one save and one car
//!   rebuild. Each entry of the list is `ENTRY` characters: the team, two slot digits
//!   and the instance. The rest is still equipped when the game refuses one.
//! - `PAINT index team field value` (`TeamColorID` or `CustomColorID`)
//!
//! Commands run only in the main menu, where the stock garage makes these
//! changes; changing the car during a match crashes the game.
//!
//! Ack: the command's header and request ID, then `OK`, `REJECTED` (the game
//! would not equip it), `MATCH` (not in the main menu) or `ERROR` (invalid or
//! not applicable), then the index of the preset CREATE made, or `-`.
//! `EQUIP` with 32 zeros empties an optional slot, as the garage does.
//!
//! Each menu poll also writes `loadouts/equipped.ini` (the header, then the
//! equipped preset's name) when the equipped preset changes, and `loadouts/title.ini`
//! (the header, then the equipped title's ID) when the title changes.
use super::*;

pub(super) const RUN: &str = "HbxLoadout.run";
pub const MAGIC: &str = "HBXL1";
/// Saved value: the index of the preset CREATE made, or "-".
const CREATED: &str = "HbxLoadout.created";
/// Saved value: the header and name last written to equipped.ini.
const EQUIPPED: &str = "HbxLoadout.equipped";
/// Saved value: the header and title ID last written to title.ini.
const TITLE: &str = "HbxLoadout.title";
/// Saved value: "1" while the poll runs from the main menu's PlayerTick.
pub(super) const MENU: &str = "HbxLoadout.menu";
/// Saved values of EQUIPSET: the list, its length, the outcome of one slot, and "1" once a slot changed.
const LIST: &str = "HbxLoadout.list";
const COUNT: &str = "HbxLoadout.slots";
const ONE: &str = "HbxLoadout.one";
const CHANGED: &str = "HbxLoadout.changed";
const MAX_COMMAND: i32 = 2048;
/// Characters per slot in an EQUIPSET list: team (1), slot (2), instance (32).
pub const ENTRY: usize = 35;
/// Request ID, operation and up to four arguments.
const FIELDS: usize = 6;

fn and(a: Script, b: Script) -> R<Script> { items::choose(a, b, raw(&[0x28])) }
fn nonnull(value: Script) -> Script { native(0xce, &[value, raw(&[0x2a])]) }
fn length(array: Script) -> Script { let mut s = raw(&[0x57, 1]); s.append(&array); s }
fn at(index: Script, array: Script) -> Script { let mut s = raw(&[0x57, 0, 0]); s.append(&index).append(&array); s }
fn guarded(base: usize, conditions: Vec<Script>, body: impl FnOnce(usize) -> R<Script>) -> R<Script> {
    let mut at = base;
    let starts: Vec<_> = conditions.iter().map(|condition| { let start = at; at += 3 + condition.mem_size(); start }).collect();
    let mut script = body(at)?;
    for (condition, start) in conditions.into_iter().zip(starts).rev() { script = guard(start, condition, script)?; }
    Ok(script)
}
fn discard(p: &UpkPackage, property: &str, expression: Script) -> R<Script> {
    let mut script = raw(&[0x0e]); script.object(obj(p, property)?).append(&expression); Ok(script)
}

fn engine(p: &UpkPackage) -> R<Script> {
    static_call(p, "Engine.Engine", call(p, "Engine.Engine.GetEngine", &[])?, Some("Engine.Engine.GetEngine.ReturnValue"))
}
fn player(p: &UpkPackage) -> R<Script> {
    dynamic(p, "LocalPlayer_TA", element(0, field(p, engine(p)?, "Engine.Engine.GamePlayers")?))
}
fn profile(p: &UpkPackage) -> R<Script> { field(p, player(p)?, "LocalPlayer_TA.Profile") }
/// ProfileLoadoutSave is registered with the player's profile, as the title hook finds it.
pub(super) fn presets(p: &UpkPackage) -> R<Script> {
    let provider = field(p, profile(p)?, "Profile_TA.SaveObjectProvider")?;
    dynamic(p, "ProfileLoadoutSave_TA", context(p, provider,
        call(p, "Core.ObjectProvider.Get", &[var(p, 0x20, "ProfileLoadoutSave_TA")?])?, Some("Core.ObjectProvider.Get.ReturnValue"))?)
}
fn on_presets(p: &UpkPackage, function: &str, args: &[Script], returns: bool) -> R<Script> {
    let path = format!("ProfileLoadoutSave_TA.{function}");
    let result = returns.then(|| format!("{path}.ReturnValue"));
    context(p, presets(p)?, call(p, &path, args)?, result.as_deref())
}
fn save_data(p: &UpkPackage) -> R<Script> {
    context(p, player(p)?, call(p, "LocalPlayer_TA.GetSaveData", &[])?, Some("LocalPlayer_TA.GetSaveData.ReturnValue"))
}

/// The command text. Contains has no string local, so a holder object owned
/// by the engine keeps it; FindObject sees it until the next garbage collection.
fn holder_path(p: &UpkPackage) -> R<Script> {
    Ok(native(0xf8, &[call(p, "Core.Object.PathName", &[dynamic(p, "Engine.GameEngine", engine(p)?)?])?, text(".HbxLoadoutBuffer")]))
}
fn holder(p: &UpkPackage) -> R<Script> {
    dynamic(p, "ProductPaint_TA", call(p, "Core.Object.FindObject", &[holder_path(p)?, var(p, 0x20, "ProductPaint_TA")?])?)
}
fn buffer(p: &UpkPackage) -> R<Script> { field(p, holder(p)?, "ProductPaint_TA.Label") }
fn create_holder(p: &UpkPackage) -> R<Script> {
    let mut object = raw(&[0x11]);
    object.append(&dynamic(p, "Engine.GameEngine", engine(p)?)?).append(&text("HbxLoadoutBuffer"))
        .append(&int(0)).append(&var(p, 0x20, "ProductPaint_TA")?).raw(&[0x2a]);
    set_self(p, "HbxLoadout.holder", call(p, "Core.Object.PathName", &[object])?)
}

fn value(p: &UpkPackage, key: &str) -> R<Script> { get_self(p, text(key)) }
fn arg(p: &UpkPackage, index: usize) -> R<Script> { value(p, &format!("HbxLoadout.f{index}")) }
fn number(p: &UpkPackage, index: usize) -> R<Script> { Ok(cast(0x44, cast(STRING_TO_FLOAT, arg(p, index)?))) }
/// The field is a plain integer: it reads back as the same text.
fn integer(p: &UpkPackage, index: usize) -> R<Script> {
    Ok(native(0xcc, &[cast(INT_TO_STRING, number(p, index)?), arg(p, index)?]))
}
fn operation(p: &UpkPackage, name: &str) -> R<Script> { Ok(native(0xcc, &[arg(p, 1)?, text(name)])) }
fn result(p: &UpkPackage, value: &str) -> R<Script> { set_self(p, "HbxLoadout.result", text(value)) }
/// `a` names a preset that exists.
fn preset_index(p: &UpkPackage) -> R<Script> {
    let count = length(field(p, presets(p)?, "ProfileLoadoutSave_TA.LoadoutSets")?);
    and(integer(p, 2)?, and(native(0x97, &[number(p, 2)?, int(-1)]), native(0x96, &[number(p, 2)?, count]))?)
}
/// `b` is team 0 (blue) or 1 (orange).
fn team(p: &UpkPackage) -> R<Script> {
    and(integer(p, 3)?, and(native(0x97, &[number(p, 3)?, int(-1)]), native(0x96, &[number(p, 3)?, int(2)]))?)
}
fn name_argument(p: &UpkPackage, index: usize) -> R<Script> {
    let size = native(0xef, &[arg(p, index)?]);
    and(native(0x97, &[size.clone(), int(0)]), native(0x96, &[size, int(65)]))
}
fn loadout(p: &UpkPackage) -> R<Script> {
    on_presets(p, "GetLoadout", &[number(p, 3)?, number(p, 2)?], true)
}

fn rename(p: &UpkPackage, base: usize) -> R<Script> {
    guarded(base, vec![operation(p, "RENAME")?, preset_index(p)?, name_argument(p, 3)?], |_| {
        let mut code = on_presets(p, "RenamePreset", &[number(p, 2)?, arg(p, 3)?], false)?;
        code.append(&result(p, "OK")?);
        Ok(code)
    })
}
fn delete(p: &UpkPackage, base: usize) -> R<Script> {
    // Never remove the last preset; the game always equips one.
    let count = length(field(p, presets(p)?, "ProfileLoadoutSave_TA.LoadoutSets")?);
    guarded(base, vec![operation(p, "DELETE")?, preset_index(p)?, native(0x97, &[count, int(1)])], |_| {
        let mut code = on_presets(p, "DeletePreset", &[number(p, 2)?], false)?;
        code.append(&result(p, "OK")?);
        Ok(code)
    })
}
fn create(p: &UpkPackage, base: usize) -> R<Script> {
    let count = || -> R<Script> { Ok(length(field(p, presets(p)?, "ProfileLoadoutSave_TA.LoadoutSets")?)) };
    guarded(base, vec![operation(p, "CREATE")?, name_argument(p, 2)?], |at| {
        let mut code = set_self(p, "HbxLoadout.count", cast(INT_TO_STRING, count()?))?;
        code.append(&on_presets(p, "CreatePreset", &[profile(p)?], false)?);
        // The new preset is the last one; it is named only if the list grew.
        let before = cast(0x44, cast(STRING_TO_FLOAT, value(p, "HbxLoadout.count")?));
        let grew = native(0x97, &[count()?, before]);
        let mut named = on_presets(p, "RenamePreset", &[native(0x93, &[count()?, int(1)]), arg(p, 2)?], false)?;
        // The app equips the new preset's items by this index.
        named.append(&set_self(p, CREATED, cast(INT_TO_STRING, native(0x93, &[count()?, int(1)])))?);
        named.append(&edit_preset(p, native(0x93, &[count()?, int(1)]))?);
        named.append(&result(p, "OK")?);
        code.append(&guard(at + code.mem_size(), grew, named)?);
        Ok(code)
    })
}
/// Opens the preset at `index` in the garage, as the garage's EquipPreset does.
fn edit_preset(p: &UpkPackage, index: Script) -> R<Script> {
    context(p, profile(p)?, call(p, "Profile_TA.SetEditingLoadoutSet", &[index])?, None)
}
fn select(p: &UpkPackage, base: usize) -> R<Script> {
    guarded(base, vec![operation(p, "SELECT")?, preset_index(p)?], |_| {
        let set = on_presets(p, "GetLoadoutSet", &[number(p, 2)?], true)?;
        let mut code = on_presets(p, "EquipLoadoutSet", &[set], false)?;
        code.append(&edit_preset(p, number(p, 2)?)?);
        code.append(&result(p, "OK")?);
        Ok(code)
    })
}
/// The loadout of the other team in the same preset.
fn other_loadout(p: &UpkPackage) -> R<Script> {
    on_presets(p, "GetLoadout", &[native(0x93, &[int(1), number(p, 3)?]), number(p, 2)?], true)
}
fn instance(p: &UpkPackage) -> R<Script> {
    static_call(p, "InstanceIDUtils_TA", call(p, "InstanceIDUtils_TA.FromHexString", &[arg(p, 5)?])?,
        Some("InstanceIDUtils_TA.FromHexString.ReturnValue"))
}
fn hex(p: &UpkPackage, id: Script) -> R<Script> {
    let text = static_call(p, "InstanceIDUtils_TA", call(p, "InstanceIDUtils_TA.ToHexString", &[id])?,
        Some("InstanceIDUtils_TA.ToHexString.ReturnValue"))?;
    virtual_call(p, "Caps", &[text])
}
fn equip_product(p: &UpkPackage, target: Script) -> R<Script> {
    static_call(p, "Loadout_TA", call(p, "Loadout_TA.EquipProduct", &[instance(p)?, target, number(p, 4)?])?,
        Some("Loadout_TA.EquipProduct.ReturnValue"))
}
/// Equips the slot in `b`, `c` and `d`, unless it is right already, and leaves the outcome in `ONE`.
fn equip_one(p: &UpkPackage, base: usize) -> R<Script> {
    let outcome = |value: &str| set_self(p, ONE, text(value));
    let equipped = || -> R<Script> { field(p, loadout(p)?, "Loadout_TA.OnlineProducts128") };
    let slot = and(integer(p, 4)?, and(native(0x97, &[number(p, 4)?, int(-1)]), native(0x96, &[number(p, 4)?, length(equipped()?)]))?)?;
    let valid = static_call(p, "InstanceIDUtils_TA", call(p, "InstanceIDUtils_TA.IsValid", &[instance(p)?])?,
        Some("InstanceIDUtils_TA.IsValid.ReturnValue"))?;
    // The ID must read back as itself, and the game must know its product:
    // EquipProduct would otherwise store the ID with product 0.
    let exact = native(0xcc, &[hex(p, instance(p)?)?, virtual_call(p, "Caps", &[arg(p, 5)?])?]);
    let product = context(p, save_data(p)?, call(p, "SaveData_TA.GetProductIDFromOnlineID", &[instance(p)?])?,
        Some("SaveData_TA.GetProductIDFromOnlineID.ReturnValue"))?;
    let conditions = vec![team(p)?, nonnull(loadout(p)?), nonnull(other_loadout(p)?), slot,
        native(0x9a, &[native(0xef, &[arg(p, 5)?]), int(32)]), nonnull(save_data(p)?)];
    // As the garage checks: the product may go in this slot (an accent finish
    // is a paint finish in slot 12).
    let fitting = |product: Script| -> R<Script> {
        let database = default_value(p, "GameData_TA", "GameData_TA.Products")?;
        let item = context(p, database, call(p, "ProductDatabase_TA.GetProduct", &[product.clone()])?, Some("ProductDatabase_TA.GetProduct.ReturnValue"))?;
        let slot_object = at(number(p, 4)?, default_value(p, "GameData_TA", "GameData_TA.ProductSlots")?);
        let fits = static_call(p, "GameData_TA", call(p, "GameData_TA.CanProductBeInSlot", &[item.clone(), slot_object])?,
            Some("GameData_TA.CanProductBeInSlot.ReturnValue"))?;
        and(native(0x97, &[product, int(0)]), and(nonnull(item), fits)?)
    };
    let owned = and(valid, and(exact, fitting(product)?)?)?;
    // A default ID (`0:product`, as the garage equips stock items) is not an online
    // instance: check its product, which validation may move to an owned copy.
    // Legacy items also have no upper half, so only a product-sized ID is a default one.
    let stock = || -> R<Script> { Ok(native(0xcc, &[virtual_call(p, "Left", &[arg(p, 5)?, int(28)])?, text(&"0".repeat(28))])) };
    let stock_product = || static_call(p, "InstanceIDUtils_TA", call(p, "InstanceIDUtils_TA.ToInt", &[instance(p)?])?,
        Some("InstanceIDUtils_TA.ToInt.ReturnValue"));
    let owned = items::choose(stock()?, fitting(stock_product()?)?, owned)?;
    // The garage empties a slot by equipping the empty ID: only optional slots
    // (decal, antenna, topper, finishes, engine audio).
    let optional = [1, 4, 5, 7, 12, 13].into_iter().try_fold(raw(&[0x28]), |any, slot| {
        items::choose(native(0x9a, &[number(p, 4)?, int(slot)]), raw(&[0x27]), any)
    })?;
    let empty = and(native(0xcc, &[arg(p, 5)?, text(&"0".repeat(32))]), optional)?;
    guarded(base, conditions, |at| {
        let mut code = outcome("REJECTED")?;
        // Equipping an item again would only make the game work. Finishes are left out:
        // the team paint keeps them too, and can be reset on its own.
        let holds = |loadout: Script| -> R<Script> {
            let product = at_slot(p, field(p, loadout.clone(), "Loadout_TA.Products")?)?;
            let held = hex(p, at_slot(p, field(p, loadout, "Loadout_TA.OnlineProducts128")?)?)?;
            and(native(0x97, &[product, int(0)]), native(0xcc, &[held, virtual_call(p, "Caps", &[arg(p, 5)?])?]))
        };
        let slot_is = |slot: i32| -> R<Script> { Ok(native(0x9a, &[number(p, 4)?, int(slot)])) };
        let finish = items::choose(slot_is(7)?, raw(&[0x27]), slot_is(12)?)?;
        let both = items::choose(slot_is(0)?, holds(other_loadout(p)?)?, raw(&[0x27]))?;
        let held = items::choose(finish, raw(&[0x28]), and(holds(loadout(p)?)?, both)?)?;
        code.append(&guard(at + code.mem_size(), held, outcome("OK")?)?);
        let checks = vec![native(0xc0, &[value(p, ONE)?, text("OK")]), items::choose(empty.clone(), raw(&[0x27]), owned)?];
        code.append(&guarded(at + code.mem_size(), checks, |at| {
            // The stock garage route (GFxData_Garage_TA.EquipProduct). EquipProduct
            // sets the slot, runs the stock validation through SetData, fires the
            // equip events and returns the new data, which is already stored.
            let mut code = discard(p, "Loadout_TA.EquipProduct.ReturnValue", equip_product(p, loadout(p)?)?)?;
            // One body for both teams, as the garage equips it. The game resets a
            // preset whose teams have different bodies to the default car.
            let body = native(0x9a, &[number(p, 4)?, int(0)]);
            let other = discard(p, "Loadout_TA.EquipProduct.ReturnValue", equip_product(p, other_loadout(p)?)?)?;
            code.append(&guard(at + code.mem_size(), body, other)?);
            // Only report success when the slot now holds exactly this instance.
            let same = native(0xcc, &[hex(p, at_slot(p, equipped()?)?)?, virtual_call(p, "Caps", &[arg(p, 5)?])?]);
            let product = native(0x9a, &[at_slot(p, field(p, loadout(p)?, "Loadout_TA.Products")?)?, stock_product()?]);
            let same = items::choose(same, raw(&[0x27]), and(stock()?, product)?)?;
            // Emptying a paint finish slot leaves its default finish, as in the garage.
            let same = items::choose(same, raw(&[0x27]), empty)?;
            let mut done = outcome("OK")?;
            done.append(&set_self(p, CHANGED, text("1"))?);
            code.append(&guard(at + code.mem_size(), same, done)?);
            Ok(code)
        })?);
        Ok(code)
    })
}
/// Reads entry `index` of the list into `b`, `c` and `d`, as an EQUIP has them.
fn read_entry(p: &UpkPackage, index: &Script) -> R<Script> {
    let part = |offset: i32, length: i32| -> R<Script> {
        let start = native(0x92, &[native(0x90, &[index.clone(), int(ENTRY as i32)]), int(offset)]);
        virtual_call(p, "Mid", &[value(p, LIST)?, start, int(length)])
    };
    let mut code = set_self(p, "HbxLoadout.f3", part(0, 1)?)?;
    // Without the leading zero, as `integer` wants it.
    code.append(&set_self(p, "HbxLoadout.f4", cast(INT_TO_STRING, cast(0x44, cast(STRING_TO_FLOAT, part(1, 2)?))))?);
    code.append(&set_self(p, "HbxLoadout.f5", part(3, 32)?)?);
    Ok(code)
}
/// EQUIP, and EQUIPSET as many of them. All changes land in one tick, so the game
/// rebuilds the car once. The result is `OK` when every slot is, else the last refusal.
fn equip(p: &UpkPackage, base: usize) -> R<Script> {
    let many = || operation(p, "EQUIPSET");
    guarded(base, vec![items::choose(operation(p, "EQUIP")?, raw(&[0x27]), many()?)?, preset_index(p)?], |at| {
        let mut code = set_self(p, COUNT, text("1"))?;
        let mut list = set_self(p, COUNT, arg(p, 3)?)?;
        list.append(&set_self(p, LIST, arg(p, 4)?)?);
        code.append(&guard(at + code.mem_size(), many()?, list)?);
        let count = cast(0x44, cast(STRING_TO_FLOAT, value(p, COUNT)?));
        code.append(&boost::repeat(p, at + code.mem_size(), "loadout.equip", count, |base, index| {
            let mut one = guard(base, many()?, read_entry(p, &index)?)?;
            one.append(&set_self(p, ONE, text("ERROR"))?);
            one.append(&equip_one(p, base + one.mem_size())?);
            let ok = native(0xcc, &[value(p, ONE)?, text("OK")]);
            let kept = items::choose(native(0x9a, &[index, int(0)]), text("OK"), value(p, "HbxLoadout.result")?)?;
            one.append(&set_self(p, "HbxLoadout.result", items::choose(ok, kept, value(p, ONE)?)?)?);
            Ok(one)
        })?);
        code.append(&set_self(p, LIST, text(""))?);
        Ok(code)
    })
}
fn at_slot(p: &UpkPackage, array: Script) -> R<Script> { Ok(at(number(p, 4)?, array)) }

/// A working copy of a loadout's data, as the garage keeps one: the change is
/// made on the copy and committed with SetData, which validates it, uploads it
/// and fires the stock change events only when something changed.
fn data_path(p: &UpkPackage) -> R<Script> {
    Ok(native(0xf8, &[call(p, "Core.Object.PathName", &[dynamic(p, "Engine.GameEngine", engine(p)?)?])?, text(".HbxLoadoutData")]))
}
fn data_holder(p: &UpkPackage) -> R<Script> {
    dynamic(p, "PartyMemberLoadout_TA", call(p, "Core.Object.FindObject", &[data_path(p)?, var(p, 0x20, "PartyMemberLoadout_TA")?])?)
}
fn create_data_holder(p: &UpkPackage) -> R<Script> {
    let mut object = raw(&[0x11]);
    object.append(&dynamic(p, "Engine.GameEngine", engine(p)?)?).append(&text("HbxLoadoutData"))
        .append(&int(0)).append(&var(p, 0x20, "PartyMemberLoadout_TA")?).raw(&[0x2a]);
    set_self(p, "HbxLoadout.data", call(p, "Core.Object.PathName", &[object])?)
}
fn working(p: &UpkPackage) -> R<Script> { field(p, data_holder(p)?, "PartyMemberLoadout_TA.Loadout") }
fn paint(p: &UpkPackage, base: usize) -> R<Script> {
    let mut code = Script::new();
    // Finishes are products in their own slots (7 and 12), equipped with EQUIP.
    for name in ["TeamColorID", "CustomColorID"] {
        let conditions = vec![operation(p, "PAINT")?, native(0xcc, &[arg(p, 4)?, text(name)]), preset_index(p)?, team(p)?,
            nonnull(loadout(p)?), integer(p, 5)?, native(0x97, &[number(p, 5)?, int(-1)]), native(0x96, &[number(p, 5)?, int(256)])];
        code.append(&guarded(base + code.mem_size(), conditions, |at| {
            let mut set = guard(at, native(0x81, &[nonnull(data_holder(p)?)]), create_data_holder(p)?)?;
            let ready = nonnull(data_holder(p)?);
            let start = at + set.mem_size();
            set.append(&guard(start, ready, {
                let data = context(p, loadout(p)?, call(p, "Loadout_TA.GetData", &[])?, Some("Loadout_TA.GetData.ReturnValue"))?;
                let mut commit = assign(working(p)?, data);
                let paint = member(p, "_Types_TA.LoadoutData", "TeamPaint", working(p)?, true)?;
                let target = member(p, "_Types_TA.LoadoutTeamColor", name, paint, true)?;
                commit.append(&assign(target, cast(0x43, cast(STRING_TO_FLOAT, arg(p, 5)?))));
                commit.append(&context(p, loadout(p)?, call(p, "Loadout_TA.SetData", &[working(p)?])?, None)?);
                commit.append(&result(p, "OK")?);
                commit
            })?);
            Ok(set)
        })?);
    }
    Ok(code)
}

/// The header and the request ID line that follows it.
fn request(p: &UpkPackage, header: Script) -> R<Script> {
    virtual_call(p, "Left", &[buffer(p)?, native(0x92, &[native(0xef, &[header]), int(33)])])
}

pub(super) fn persist(p: &UpkPackage) -> R<Script> {
    let manager = field(p, save_data(p)?, "SaveData_TA.SaveManager")?;
    let mut code = set_bool(p, manager, "SaveGameManager_TA.bDirty", true)?;
    code.append(&context(p, save_data(p)?, call(p, "SaveData_TA.Save", &[])?, None)?);
    Ok(code)
}

/// Writes equipped.ini when the equipped preset, or the session, changed since the last write.
fn report_equipped(p: &UpkPackage, base: usize, header: Script, directory: &std::path::Path) -> R<Script> {
    let equipped = || field(p, presets(p)?, "ProfileLoadoutSave_TA.EquippedLoadoutSet");
    let report = || -> R<Script> { Ok(native(0xf8, &[native(0xf8, &[header.clone(), field(p, equipped()?, "LoadoutSet_TA.LoadoutSetName")?]), text("\n")])) };
    let conditions = vec![nonnull(player(p)?), nonnull(profile(p)?), nonnull(presets(p)?), nonnull(equipped()?),
        native(0xc0, &[report()?, value(p, EQUIPPED)?])];
    guarded(base, conditions, |_| {
        let mut code = set_self(p, EQUIPPED, report()?)?;
        code.append(&discard(p, "Core.FileSystem.SaveStringToFile.ReturnValue", static_call(p, "Core.FileSystem",
            call(p, "Core.FileSystem.SaveStringToFile", &[path_text(&directory.join("equipped.ini")), value(p, EQUIPPED)?])?, None)?)?);
        Ok(code)
    })
}

/// Writes title.ini when the equipped title, or the session, changed since the last write.
fn report_title(p: &UpkPackage, base: usize, header: Script, directory: &std::path::Path) -> R<Script> {
    let title = cast(0x57, field(p, presets(p)?, "ProfileLoadoutSave_TA.PlayerTitle")?);
    let report = native(0xf8, &[native(0xf8, &[header, title]), text("\n")]);
    let conditions = vec![nonnull(player(p)?), nonnull(profile(p)?), nonnull(presets(p)?), native(0xc0, &[report.clone(), value(p, TITLE)?])];
    guarded(base, conditions, |_| {
        let mut code = set_self(p, TITLE, report)?;
        code.append(&discard(p, "Core.FileSystem.SaveStringToFile.ReturnValue", static_call(p, "Core.FileSystem",
            call(p, "Core.FileSystem.SaveStringToFile", &[path_text(&directory.join("title.ini")), value(p, TITLE)?])?, None)?)?);
        Ok(code)
    })
}

/// Contains prefix for `HbxLoadout.run`. `directory` holds command.ini and ack.ini.
pub(super) fn dispatch(p: &UpkPackage, base: usize, directory: &std::path::Path) -> R<Script> {
    let key = cast(0x57, var(p, 0x2b, "UISavedValues_TA.Contains.Key")?);
    let requested = native(0xcc, &[key, text(RUN)]);
    let start = base + 3 + requested.mem_size();
    let mut body = Script::new();
    let missing = native(0x81, &[nonnull(holder(p)?)]);
    body.append(&guard(start, missing, create_holder(p)?)?);
    // The header binds a command to this game session and account. It is the
    // removal command's header, which the inventory poll has just set.
    let removal = value(p, "HbxInventoryRemovePrefix")?;
    body.append(&set_self(p, "HbxLoadout.header", native(0xf8, &[text(&format!("{MAGIC}\n")), virtual_call(p, "Mid", &[removal.clone(), int(6)])?]))?);
    let header = value(p, "HbxLoadout.header")?;
    let at = start + body.mem_size();
    body.append(&guarded(at, vec![nonnull(holder(p)?), native(0x97, &[native(0xef, &[removal]), int(6)])], |at| {
        let mut code = report_equipped(p, at, header.clone(), directory)?;
        code.append(&report_title(p, at + code.mem_size(), header.clone(), directory)?);
        code.append(&assign(buffer(p)?, text("")));
        code.append(&static_call(p, "Core.FileSystem", virtual_call(p, "LoadFileToString", &[path_text(&directory.join("command.ini")), buffer(p)?])?, None)?);
        let size = native(0xef, &[buffer(p)?]);
        let conditions = vec![
            native(0x96, &[size.clone(), int(MAX_COMMAND)]),
            native(0x97, &[size, native(0xef, &[header.clone()])]),
            native(0xcc, &[virtual_call(p, "Left", &[buffer(p)?, native(0xef, &[header.clone()])])?, header.clone()]),
            native(0xcc, &[virtual_call(p, "Right", &[buffer(p)?, int(1)])?, text("\n")]),
            native(0xc0, &[request(p, header.clone())?, value(p, "HbxLoadout.issued")?]),
        ];
        code.append(&guarded(at + code.mem_size(), conditions, |at| {
            // Remember only the header and request ID: saved values are not a place for whole commands.
            let mut run = set_self(p, "HbxLoadout.issued", request(p, header.clone())?)?;
            run.append(&result(p, "ERROR")?);
            run.append(&set_self(p, CREATED, text("-"))?);
            run.append(&set_self(p, CHANGED, text("0"))?);
            run.append(&set_self(p, "HbxLoadout.rest", virtual_call(p, "Mid", &[buffer(p)?, native(0xef, &[header.clone()])])?)?);
            for index in 0..FIELDS {
                let rest = value(p, "HbxLoadout.rest")?;
                let split = virtual_call(p, "InStr", &[rest.clone(), text("\n")])?;
                run.append(&set_self(p, &format!("HbxLoadout.f{index}"), virtual_call(p, "Left", &[rest.clone(), split.clone()])?)?);
                run.append(&set_self(p, "HbxLoadout.rest", virtual_call(p, "Mid", &[rest, native(0x92, &[split, int(1)])])?)?);
            }
            // Exactly six fields, and a request ID the app can match.
            let complete = and(native(0xcc, &[value(p, "HbxLoadout.rest")?, text("")]), native(0x9a, &[native(0xef, &[arg(p, 0)?]), int(32)]))?;
            let ready = and(nonnull(player(p)?), and(nonnull(profile(p)?), nonnull(presets(p)?))?)?;
            // The menu PlayerTick sets this just before it polls; a match tick clears it.
            let menu = native(0xcc, &[value(p, MENU)?, text("1")]);
            run.append(&guard(at + run.mem_size(), native(0x81, &[menu.clone()]), result(p, "MATCH")?)?);
            run.append(&guarded(at + run.mem_size(), vec![complete, ready, menu], |at| {
                let mut ops = rename(p, at)?;
                ops.append(&delete(p, at + ops.mem_size())?);
                ops.append(&create(p, at + ops.mem_size())?);
                ops.append(&select(p, at + ops.mem_size())?);
                ops.append(&equip(p, at + ops.mem_size())?);
                ops.append(&paint(p, at + ops.mem_size())?);
                // A refused slot leaves the others of its set changed.
                let done = items::choose(native(0xcc, &[value(p, "HbxLoadout.result")?, text("OK")]), raw(&[0x27]),
                    native(0xcc, &[value(p, CHANGED)?, text("1")]))?;
                let saved = and(done, nonnull(save_data(p)?))?;
                let start = at + ops.mem_size();
                ops.append(&guard(start, saved, persist(p)?)?);
                Ok(ops)
            })?);
            let ack = native(0xf8, &[native(0xf8, &[native(0xf8, &[header.clone(), arg(p, 0)?]), text("\n")]),
                native(0xf8, &[native(0xf8, &[value(p, "HbxLoadout.result")?, text("\n")]), native(0xf8, &[value(p, CREATED)?, text("\n")])])]);
            run.append(&discard(p, "Core.FileSystem.SaveStringToFile.ReturnValue", static_call(p, "Core.FileSystem",
                call(p, "Core.FileSystem.SaveStringToFile", &[path_text(&directory.join("ack.ini")), ack])?, None)?)?);
            Ok(run)
        })?);
        Ok(code)
    })?);
    body.append(&ret(raw(&[0x28])));
    guard(base, requested, body)
}

#[cfg(test)]
pub(super) mod test_scripts {
    use super::*;
    pub fn entry(p: &UpkPackage, index: i32) -> R<Script> { read_entry(p, &int(index)) }
}
