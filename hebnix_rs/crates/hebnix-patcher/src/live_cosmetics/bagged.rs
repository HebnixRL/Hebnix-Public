//! Bagged Suspension: a toggle that eases the local car from the normal wheel
//! alignment to the bagged one and back. The visible body mesh drops and pitches
//! while the wheel bones are raised by the same amount, so the wheels stay on the
//! ground. The car mesh is cosmetic: physics uses the car's collision cylinder.
use super::*;

/// `HbxBag.run` key for the Contains hook. The work lives there because both
/// PlayerTick functions are close to UnrealScript's 16-bit branch limit.
pub(super) const RUN: &str = "HbxBag.run";

/// Settings copied to plain saved values once per settings change: reading a
/// `HbxLive.` key parses the whole settings file, too slow for every frame.
const COPIED: [&str; 11] = ["bag.enabled", "bag.active", "bag.front", "bag.rear", "bag.deep", "bag.rate", "bag.camber", "bag.lateral", "camber", "vertical", "lateral"];

fn own(p: &UpkPackage, key: &str) -> R<Script> { get_self(p, text(&format!("HbxBag.{key}"))) }
fn number(p: &UpkPackage, key: &str) -> R<Script> { Ok(cast(STRING_TO_FLOAT, own(p, key)?)) }
fn store(p: &UpkPackage, key: &str, value: Script) -> R<Script> { set_self(p, &format!("HbxBag.{key}"), value) }
fn store_number(p: &UpkPackage, key: &str, value: Script) -> R<Script> { store(p, key, cast(FLOAT_TO_STRING, value)) }
fn is_one(p: &UpkPackage, key: &str) -> R<Script> { Ok(native(0xcc, &[own(p, key)?, text("1")])) }
fn present(value: Script) -> Script { native(0xce, &[value, raw(&[0x2a])]) }
/// `a + (b - a) * HbxBag.e`
fn blend(p: &UpkPackage, a: &str, b: &str) -> R<Script> {
    Ok(native(0xae, &[number(p, a)?, native(0xab, &[native(0xaf, &[number(p, b)?, number(p, a)?]), number(p, "e")?])]))
}

/// Rough distance between the front and rear axles, for the body tilt.
const WHEELBASE: f32 = 85.;

/// Saved key for one mesh. Path names repeat between launches, so each record
/// also says which session wrote it.
fn record_key(name: &str, path: Script) -> Script { native(0xf8, &[text(&format!("HbxBagMesh.{name}.")), path]) }
fn recorded(p: &UpkPackage) -> R<Script> {
    Ok(native(0xcc, &[get_self(p, record_key("session", own(p, "path")?))?, own(p, "session")?]))
}
fn base_value(p: &UpkPackage, name: &str) -> R<Script> { Ok(cast(STRING_TO_FLOAT, get_self(p, record_key(name, own(p, "path")?))?)) }
fn put(p: &UpkPackage, key: Script, value: Script) -> R<Script> { call(p, "UISavedValues_TA.Set", &[cast(0x60, key), value]) }

/// Contains prefix, run once per frame by the first local player's PlayerTick.
pub(super) fn dispatch(p: &UpkPackage, base: usize) -> R<Script> {
    let key = cast(0x57, var(p, 0x2b, "UISavedValues_TA.Contains.Key")?);
    let requested = native(0xcc, &[key, text(RUN)]);
    let start = base + 3 + requested.mem_size();
    // This key runs once per frame, so other per-frame work starts from it too.
    let mut body = menu_view::trigger(p)?;

    // A new game session starts at normal height.
    let session = items::control_session(p)?;
    let mut reset = store(p, "p", text("0"))?;
    for name in ["path", "gen"] { reset.append(&store(p, name, text(""))?); }
    reset.append(&store(p, "session", session.clone())?);
    body.append(&guard(start + body.mem_size(), native(0xc0, &[own(p, "session")?, session]), reset)?);

    let generation = get_self(p, text("HbxLiveGeneration"))?;
    let stale = native(0xc0, &[generation.clone(), own(p, "gen")?]);
    let mut copy = store(p, "gen", generation)?;
    for name in COPIED { copy.append(&store(p, name, get_self(p, text(&format!("HbxLive.{name}")))?)?); }
    body.append(&guard(start + body.mem_size(), stale, copy)?);

    // Nothing more to do, or to write, while the feature is off and the car is up.
    let working = items::choose(is_one(p, "bag.enabled")?, raw(&[0x27]), native(0xb1, &[number(p, "p")?, float(0.)]))?;
    let at = start + body.mem_size();
    let work = update(p, at + 3 + working.mem_size())?;
    body.append(&guard(at, working, work)?);

    body.append(&ret(raw(&[0x28])));
    guard(base, requested, body)
}

/// The match car's mesh, or `otherwise`. The menu's controller is not a match
/// one, and reading a car from it logged a warning every frame.
pub(super) fn match_car_mesh(p: &UpkPackage, actor: Script, otherwise: Script) -> R<Script> {
    let controller = dynamic(p, "PlayerController_TA", actor)?;
    let car = field(p, controller.clone(), "PlayerController_TA.Car")?;
    let has_car = items::choose(present(controller), present(car.clone()), raw(&[0x28]))?;
    items::choose(has_car, field(p, car, "Vehicle_TA.CarMesh")?, otherwise)
}

/// The mesh to pose: the match car's, or else the menu's preview of it. Only the menu has a
/// preview, and looking for one in a match without a car logged a warning every frame.
pub(super) fn shown_mesh(p: &UpkPackage, actor: Script) -> R<Script> {
    let world = field(p, actor.clone(), "Engine.Actor.WorldInfo")?;
    let menu = dynamic(p, "GameInfo_GFxMenu_TA", field(p, world, "Engine.WorldInfo.Game")?)?;
    let preview = preview_actor_for(p, actor.clone())?;
    let has_preview = items::choose(present(menu), present(preview.clone()), raw(&[0x28]))?;
    let mesh = items::choose(has_preview, field(p, preview, "CarPreviewActor_TA.CarMesh")?, raw(&[0x2a]))?;
    match_car_mesh(p, actor, mesh)
}

/// Move the progress towards the toggle and pose the car. `start` is where this code sits.
fn update(p: &UpkPackage, start: usize) -> R<Script> {
    let mut body = Script::new();
    let engine = static_call(p, "Engine.Engine", call(p, "Engine.Engine.GetEngine", &[])?, Some("Engine.Engine.GetEngine.ReturnValue"))?;
    let local = element(0, field(p, engine, "Engine.Engine.GamePlayers")?);
    // Not cast to PlayerController_TA here: the menu's controller has no car.
    let actor = field(p, local, "Engine.Player.Actor")?;
    // Move towards the target at a steady rate, then ease both ends.
    let delta = field(p, field(p, actor.clone(), "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.DeltaSeconds")?;
    body.append(&store(p, "was", own(p, "p")?)?);
    body.append(&store_number(p, "step", native(0xab, &[delta, number(p, "bag.rate")?]))?);
    body.append(&store_number(p, "p", virtual_call(p, "FClamp", &[
        items::choose(is_one(p, "bag.active")?, float(1.), float(0.))?,
        native(0xaf, &[number(p, "p")?, number(p, "step")?]),
        native(0xae, &[number(p, "p")?, number(p, "step")?]),
    ])?)?);
    body.append(&store_number(p, "e", native(0xab, &[native(0xab, &[number(p, "p")?, number(p, "p")?]),
        native(0xaf, &[float(3.), native(0xab, &[float(2.), number(p, "p")?])])]))?);

    // Both ends travel at one speed: the shallower one arrives first and the
    // deeper one carries on. Raising is the same in reverse.
    for (name, end) in [("df", "bag.front"), ("dr", "bag.rear")] {
        let travelled = native(0xab, &[number(p, "e")?, number(p, "bag.deep")?]);
        body.append(&store_number(p, name, virtual_call(p, "FClamp", &[travelled, float(0.), number(p, end)?])?)?);
    }

    // `was` keeps the last frame of the way back, which restores the car exactly.
    let active = items::choose(native(0xb1, &[number(p, "was")?, float(0.)]), raw(&[0x27]), native(0xb1, &[number(p, "p")?, float(0.)]))?;
    // A goal replay shows a copy of the car.
    let shown = items::choose(replay::showing(p)?, replay::mesh(p)?, shown_mesh(p, actor)?)?;
    // Its path is kept so the many reads below stay short.
    let find = store(p, "path", call(p, "Core.Object.PathName", &[shown])?)?;
    body.append(&find);
    let mesh = dynamic(p, "CarMeshComponent_TA", call(p, "Core.Object.FindObject", &[
        own(p, "path")?, var(p, 0x20, "CarMeshComponent_TA")?])?)?;
    let at = start + body.mem_size();
    let has_mesh = present(mesh.clone());
    // A preview that was lowered and then swapped out still needs putting back
    // when it returns after the toggle is off.
    let height = member(p, "Core.Object.Vector", "Z", field(p, mesh.clone(), "Engine.PrimitiveComponent.Translation")?, false)?;
    let moved = items::choose(recorded(p)?, native(0xb5, &[height, base_value(p, "z")?]), raw(&[0x28]))?;
    let needed = items::choose(active, raw(&[0x27]), moved)?;
    let needed_at = at + 3 + has_mesh.mem_size();
    let apply = apply(p, needed_at + 3 + needed.mem_size(), mesh)?;
    body.append(&guard(at, has_mesh, guard(needed_at, needed, apply)?)?);
    Ok(body)
}
/// Pose the body and wheels of `mesh` for the current progress.
fn apply(p: &UpkPackage, base: usize, mesh: Script) -> R<Script> {
    let offset = field(p, mesh.clone(), "Engine.PrimitiveComponent.Translation")?;
    let rotation = field(p, mesh.clone(), "Engine.PrimitiveComponent.Rotation")?;
    // Offsets are added to what the mesh had. That is recorded once per mesh and
    // never re-read, so swapping between cars can't stack the drop.
    let mut remember = put(p, record_key("z", own(p, "path")?), cast(FLOAT_TO_STRING, member(p, "Core.Object.Vector", "Z", offset.clone(), false)?))?;
    remember.append(&put(p, record_key("pitch", own(p, "path")?), cast(INT_TO_STRING, member(p, "Core.Object.Rotator", "Pitch", rotation.clone(), false)?))?);
    remember.append(&put(p, record_key("session", own(p, "path")?), own(p, "session")?)?);
    let mut out = guard(base, native(0x81, &[recorded(p)?]), remember)?;
    // The mesh origin sits a little ahead of mid-wheelbase. Rotation units, positive is nose up.
    let sink = native(0xae, &[native(0xab, &[number(p, "df")?, float(0.4)]), native(0xab, &[number(p, "dr")?, float(0.6)])]);
    let tilt = native(0xab, &[native(0xaf, &[number(p, "dr")?, number(p, "df")?]), float(65536. / (std::f32::consts::TAU * WHEELBASE))]);
    out.append(&assign(member(p, "Core.Object.Vector", "Z", offset, true)?, native(0xaf, &[base_value(p, "z")?, sink])));
    out.append(&assign(member(p, "Core.Object.Rotator", "Pitch", rotation, true)?, cast(0x44, native(0xae, &[base_value(p, "pitch")?, tilt]))));
    out.append(&context(p, mesh.clone(), call(p, "Engine.ActorComponent.ForceUpdate", &[raw(&[0x27])])?, None)?);
    out.append(&store_number(p, "roll", native(0xab, &[blend(p, "camber", "bag.camber")?, float(65536. / 360.)]))?);
    out.append(&store_number(p, "y", blend(p, "lateral", "bag.lateral")?)?);

    // InitWheelControls order: front left, front right, back left, back right.
    let controls = field(p, mesh.clone(), "CarMeshComponent_TA.WheelControls")?;
    for i in 0..4 {
        let array = element(i, controls.clone());
        // Above the spinning bone, so the brake caliper follows (see `wheel`).
        let carrier = if i < 2 { "SteerControl" } else { "TranslationControl" };
        let carrier = member(p, "CarMeshComponent_TA.WheelSkelControlSet", carrier, array.clone(), false)?;
        let translation = member(p, "CarMeshComponent_TA.WheelSkelControlSet", "TranslationControl", array, false)?;
        let sign = if i % 2 == 0 { 1. } else { -1. };
        let angle = field(p, translation.clone(), "Engine.SkelControlSingleBone.BoneRotation")?;
        let rotate = assign(member(p, "Core.Object.Rotator", "Roll", angle, true)?, cast(0x44, native(0xab, &[number(p, "roll")?, float(sign)])));
        let position = field(p, carrier.clone(), "Engine.SkelControlSingleBone.BoneTranslation")?;
        let drop = if i < 2 { "df" } else { "dr" };
        let mut shift = assign(member(p, "Core.Object.Vector", "Y", position.clone(), true)?, native(0xab, &[number(p, "y")?, float(sign)]));
        shift.append(&assign(member(p, "Core.Object.Vector", "Z", position, true)?, native(0xae, &[number(p, "vertical")?, number(p, drop)?])));
        let mut count = raw(&[0x57, 1]); count.append(&controls);
        let exists = native(0x97, &[count, int(i)]);
        let at = base + out.mem_size();
        let inner = at + 3 + exists.mem_size();
        // A preview car the alignment hook skipped has these bones switched off.
        let mut pose = Script::new();
        for flag in ["bApplyRotation", "bAddRotation"] {
            pose.append(&set_bool(p, translation.clone(), &format!("Engine.SkelControlSingleBone.{flag}"), true)?);
        }
        pose.append(&assign(field(p, translation.clone(), "Engine.SkelControlSingleBone.BoneRotationSpace")?, raw(&[0x24, 2])));
        pose.append(&rotate);
        let mut place = assign(field(p, carrier.clone(), "Engine.SkelControlSingleBone.BoneTranslationSpace")?, raw(&[0x24, 2]));
        for flag in ["bApplyTranslation", "bAddTranslation"] {
            place.append(&set_bool(p, carrier.clone(), &format!("Engine.SkelControlSingleBone.{flag}"), true)?);
        }
        place.append(&shift);
        let mut update = guard(inner, present(translation), pose)?;
        update.append(&guard(inner + update.mem_size(), present(carrier), place)?);
        out.append(&guard(at, exists, update)?);
    }
    Ok(out)
}
