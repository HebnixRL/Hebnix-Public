//! Live colours on your own car during a goal replay. A replay spawns copies of
//! the cars, so PlayerController.Car is not the one on screen.
//! Clear's per-frame key starts the work and GetPhysicsAsset does it, as both PlayerTicks
//! and Clear are close to UnrealScript's 16-bit branch limit.
use super::*;

/// Saved value: the path of your car's copy, or "" outside a replay.
/// shortcut: the first local player's car only, split screen needs one per player.
const CAR: &str = "HbxReplay.car";

fn present(value: Script) -> Script { native(0xce, &[value, raw(&[0x2a])]) }
fn and(a: Script, b: Script) -> R<Script> { items::choose(a, b, raw(&[0x28])) }

/// Forget the last copy, before the actor loop looks again.
pub(super) fn forget(p: &UpkPackage) -> R<Script> { set(p, CAR, text("")) }

/// Inside the actor loop, for a replay's `car` that has a mesh: keep it if it is yours.
pub(super) fn remember(p: &UpkPackage, base: usize, car: Script) -> R<Script> {
    let theirs = field(p, car.clone(), "Vehicle_TA.PRI")?;
    let yours = field(p, menu_view::controller(p)?, "Engine.Controller.PlayerReplicationInfo")?;
    let id = |pri: &Script| field(p, pri.clone(), "Engine.PlayerReplicationInfo.UniqueId");
    let online = |function: &str, pri: &Script| -> R<Script> {
        static_call(p, "ProjectX.Online_X", call(p, &format!("ProjectX.Online_X.{function}"), &[id(pri)?])?,
            Some(&format!("ProjectX.Online_X.{function}.ReturnValue")))
    };
    // As the scoreboard tells its own row: two players without an ID are not the same one.
    let same = and(online("UniqueNetIDIsValid", &yours)?,
        native(0xcc, &[online("UniqueNetIdToString", &theirs)?, online("UniqueNetIdToString", &yours)?]))?;
    let same = items::choose(object_eq(&[theirs.clone(), yours.clone()]), raw(&[0x27]), same)?;
    let mine = and(present(theirs), and(present(yours), same)?)?;
    let mut keep = set(p, CAR, call(p, "Core.Object.PathName", &[car.clone()])?)?;
    // Every paint hook asks the mesh whether it is the local player's. Does nothing the second time.
    keep.append(&context(p, field(p, car, "Vehicle_TA.CarMesh")?,
        call(p, "CarMeshComponentBase_TA.SetIsLocalPlayer", &[raw(&[0x27])])?, None)?);
    guard(base, mine, keep)
}

/// Whether `car` is a replay's copy.
pub(super) fn is_copy(p: &UpkPackage, car: Script) -> R<Script> {
    let mut copy = raw(&[0x2d]);
    copy.append(&var(p, 0x01, "RBActor_TA.bReplayActor")?);
    context(p, car, copy, Some("RBActor_TA.bReplayActor"))
}
/// `car` has just been given its items: don't show a frame of the recorded colours first.
pub(super) fn loaded(p: &UpkPackage, base: usize, car: Script) -> R<Script> {
    let copy = and(present(car.clone()), is_copy(p, car.clone())?)?;
    let start = base + 3 + copy.mem_size();
    let mut body = remember(p, start, car)?;
    for key in ["HbxReplay.next", "HbxReplay.frame"] { body.append(&set(p, key, text("0"))?); }
    guard(base, copy, body)
}

/// Your car's copy, or None. Safe inside another object's context.
pub(super) fn car(p: &UpkPackage) -> R<Script> {
    dynamic(p, "Vehicle_TA", call(p, "Core.Object.FindObject", &[get(p, CAR)?, var(p, 0x20, "Vehicle_TA")?])?)
}
/// Whether there is one, and it has not been removed since the last look.
pub(super) fn showing(p: &UpkPackage) -> R<Script> {
    let mut deleted = raw(&[0x2d]);
    deleted.append(&var(p, 0x01, "Engine.Actor.bDeleteMe")?);
    let alive = native(0x81, &[context(p, car(p)?, deleted, Some("Engine.Actor.bDeleteMe"))?]);
    and(native(0xc0, &[get(p, CAR)?, text("")]), and(present(car(p)?), and(alive, present(mesh(p)?))?)?)
}
pub(super) fn mesh(p: &UpkPackage) -> R<Script> { field(p, car(p)?, "Vehicle_TA.CarMesh") }

/// "1" while GetPhysicsAsset is called to run `update` on its mesh.
const PASS: &str = "HbxReplay.pass";

/// Appended to UISavedValues_TA.Clear, which has no room for the work itself.
pub(super) fn dispatch(p: &UpkPackage, base: usize) -> R<Script> {
    let requested = menu_view::requested(p)?;
    let showing = showing(p)?;
    let mut run = set(p, PASS, text("1"))?;
    run.raw(&[0x0e]).object(obj(p, "CarMeshComponentBase_TA.GetPhysicsAsset.ReturnValue")?).append(&context(p, mesh(p)?,
        call(p, "CarMeshComponentBase_TA.GetPhysicsAsset", &[])?, Some("CarMeshComponentBase_TA.GetPhysicsAsset.ReturnValue"))?);
    run.append(&set(p, PASS, text("0"))?);
    guard(base, requested.clone(), guard(base + 3 + requested.mem_size(), showing, run)?)
}

/// Prefix of CarMeshComponentBase_TA.GetPhysicsAsset: the same passes, at the same
/// rates, as PlayerTick runs for the car you drive.
pub(super) fn update(p: &UpkPackage, base: usize) -> R<Script> {
    let requested = native(0xcc, &[get(p, PASS)?, text("1")]);
    let start = base + 3 + requested.mem_size();
    let mesh = raw(&[0x17]);
    let owner = var(p, 0x01, "Engine.ActorComponent.Owner")?;
    let time = field(p, field(p, owner.clone(), "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
    let due = |key: &str| -> R<Script> {
        let next = cast(STRING_TO_FLOAT, get(p, key)?);
        // The second test covers a clock that restarted with a new level.
        items::choose(native(0xb1, &[time.clone(), next.clone()]), raw(&[0x27]),
            native(0xb0, &[time.clone(), native(0xaf, &[next, float(1.)])]))
    };
    let wait = |key: &str, seconds: f32| set(p, key, cast(FLOAT_TO_STRING, native(0xae, &[time.clone(), float(seconds)])));
    // The calls below come back here.
    let mut body = set(p, PASS, text("0"))?;

    let colours_due = due("HbxReplay.next")?;
    let at = start + body.mem_size();
    let inner = at + 3 + colours_due.mem_size();
    let mut colours = wait("HbxReplay.next", 0.1)?;
    colours.append(&set(p, "HbxRainbowTime", cast(FLOAT_TO_STRING, time.clone()))?);
    colours.append(&guard(inner + colours.mem_size(), flag(p, "rainbow.any")?, run_gradients(p)?)?);
    let component = field(p, dynamic(p, "Vehicle_TA", owner)?, "Vehicle_TA.BoostComponent")?;
    colours.append(&boost::refresh(p, inner + colours.mem_size(), mesh.clone(), Some(component))?);
    colours.append(&car_passes(p, inner + colours.mem_size(), mesh.clone(), text("replay"))?);
    body.append(&guard(at, colours_due, colours)?);

    let animated = items::choose(flag(p, "materials.animated")?, raw(&[0x27]), and(flag(p, "wheels.enabled")?, flag(p, "wheels.rainbow")?)?)?;
    let moving = and(due("HbxReplay.frame")?, animated)?;
    let mut frame = wait("HbxReplay.frame", 1. / 30.)?;
    frame.append(&animation_pass(p, mesh, time.clone())?);
    body.append(&guard(start + body.mem_size(), moving, frame)?);
    body.append(&ret(raw(&[0x2a])));
    guard(base, requested, body)
}
