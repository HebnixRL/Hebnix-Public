//! Underglow: a soft disc of colour on the ground around the local car, in matches
//! and in the menus. The game's own underglow slot has no code behind it any more.
//! It lies flat on the floor below the car and never tilts or lifts with it.
//! Not a real light: the pitch grass is an unlit material, so a light would only
//! ever show on the car itself.
use super::*;

pub(super) const IMPORTS: &[(&str, &str, &str)] = &[
    ("Engine", "Class", "StaticMeshComponent"),
    ("Engine.StaticMeshComponent", "ObjectProperty", "StaticMesh"),
    ("Engine.PrimitiveComponent", "Function", "SetScale3D"),
    ("Engine.PrimitiveComponent", "Function", "SetHidden"),
    ("Engine.PrimitiveComponent", "Function", "SetTranslation"),
    ("Engine.PrimitiveComponent", "Function", "SetRotation"),
    ("Engine.PrimitiveComponent", "Function", "SetAbsolute"),
    ("Engine.Actor", "StructProperty", "RelativeLocation"),
];

const GLOW: &str = "Engine.StaticMeshComponent";
/// A component without collision or shadow, so the glow can't touch the car's physics.
/// Found by path while the game runs: a reference in the bytecode makes the game
/// build AerialTarget_TA's defaults while it is still loading, which crashes it.
const TEMPLATE: &str = "TAGame.Default__AerialTarget_TA.TargetMesh0";
const TEMPLATE_SCALE: f32 = 0.25;
/// Its texture coordinates run from 1 in the middle to 0 at the rim, which the
/// material turns into brightness. The material's shader works out as
/// (moving ring * Color + SelectionColor) * that brightness, so a colour in the
/// first parameter pulses and the same colour in the second one stays still.
const DISC: &str = "FX_FlipReset.Meshes.SM_FlipReset_Dome";
const DISC_RADIUS: f32 = 9.08;
const MATERIAL: &str = "Pickups_General.Mat.Generic_1DGlow_01_Mat";
const PULSING: &str = "Color";
const STEADY: &str = "SelectionColor";
const NAME: &str = "HbxUnderglow";
/// How far the glow reaches ahead and to the side. A car is about 59 by 42.
const REACH: [f32; 2] = [125., 105.];
/// Just above the ground. A menu car's origin is on the floor, and that of a car
/// in a match about 17 above it. In a match only used when no floor is found.
const HEIGHTS: [f32; 2] = [1., -16.];
/// Above the floor found under the car, which the trace already meets about 1 early.
/// Any higher and the glow shows in front of the bottom of the wheels.
const ABOVE_FLOOR: f32 = 0.;
/// How far a car in a match sits above its glow while it drives.
const RESTING: f32 = 17.;
/// How much higher than that the last of the glow is gone. A jump is about 230.
const FADE_OUT: f32 = 600.;
const TRACE_DEPTH: f32 = 10000.;

fn join(a: Script, b: Script) -> Script { native(0xf8, &[a, b]) }
fn present(value: Script) -> Script { native(0xce, &[value, raw(&[0x2a])]) }
fn own(p: &UpkPackage, key: &str) -> R<Script> { get_self(p, text(key)) }
fn is_on(p: &UpkPackage, key: &str) -> R<Script> { Ok(native(0xcc, &[own(p, key)?, text("1")])) }
fn find(p: &UpkPackage, class: &str, path: Script) -> R<Script> {
    dynamic(p, class, call(p, "Core.Object.FindObject", &[path, var(p, 0x20, class)?])?)
}
/// The car and its glow, from the paths stored last.
fn car(p: &UpkPackage) -> R<Script> { find(p, "Engine.Actor", own(p, "HbxGlow.car")?) }
fn glow(p: &UpkPackage) -> R<Script> { find(p, GLOW, own(p, "HbxGlow.disc")?) }
fn template(p: &UpkPackage) -> R<Script> { find(p, GLOW, text(TEMPLATE)) }
fn material(p: &UpkPackage) -> R<Script> {
    context(p, glow(p)?, call(p, "Engine.MeshComponent.GetMaterial", &[int(0)])?, Some("Engine.MeshComponent.GetMaterial.ReturnValue"))
}
/// The same three from inside another object's context, where `own` can't be used.
fn far_car(p: &UpkPackage) -> R<Script> { find(p, "Engine.Actor", get(p, "HbxGlow.car")?) }
fn far_glow(p: &UpkPackage) -> R<Script> { find(p, GLOW, get(p, "HbxGlow.disc")?) }
fn above(p: &UpkPackage, point: Script, height: Script) -> R<Script> {
    // 0xd7: Add_VectorVector.
    Ok(native(0xd7, &[point, call(p, "Core.Object.MakeVector", &[float(0.), float(0.), height])?]))
}
/// Appended to UISavedValues_TA.Clear.
pub(super) fn dispatch(p: &UpkPackage, base: usize) -> R<Script> {
    let requested = menu_view::requested(p)?;
    let start = base + 3 + requested.mem_size();
    let stamp = join(join(items::control_session(p)?, text("#")), own(p, "HbxLiveGeneration")?);
    let stale = native(0xc0, &[stamp.clone(), own(p, "HbxGlow.stamp")?]);
    let mut copy = set_self(p, "HbxGlow.stamp", stamp)?;
    for (to, from) in [("on", "underglow.enabled"), ("strength", "underglow.strength"), ("pulse", "underglow.pulse")] {
        copy.append(&set_self(p, &format!("HbxGlow.{to}"), own(p, &format!("HbxLive.{from}"))?)?);
    }
    let mut body = guard(start, stale, copy)?;

    let controller = menu_view::controller(p)?;
    let time = field(p, field(p, controller.clone(), "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
    let next = cast(STRING_TO_FLOAT, own(p, "HbxGlow.next")?);
    let due = items::choose(native(0xb1, &[time.clone(), next.clone()]), raw(&[0x27]),
        native(0xb0, &[time.clone(), native(0xaf, &[next, float(1.)])]))?;
    let at = start + body.mem_size();
    let inner = at + 3 + due.mem_size();
    let mut update = set_self(p, "HbxGlow.next", cast(FLOAT_TO_STRING, native(0xae, &[time, float(0.1)])))?;
    update.append(&set_self(p, "HbxGlow.car", text(""))?);
    for (class, menu) in [("PlayerController_Menu_TA", true), ("PlayerController_TA", false)] {
        let owner = dynamic(p, class, controller.clone())?;
        let ready = present(owner.clone());
        let car = if menu { preview_actor_for(p, owner)? } else { field(p, owner, "PlayerController_TA.Car")? };
        let at = inner + update.mem_size();
        let found = present(car.clone());
        let mut store = set_self(p, "HbxGlow.car", call(p, "Core.Object.PathName", &[car])?)?;
        store.append(&set_self(p, "HbxGlow.height", text(&HEIGHTS[usize::from(!menu)].to_string()))?);
        update.append(&guard(at, ready.clone(), guard(at + 3 + ready.mem_size(), found, store)?)?);
    }
    // A goal replay shows a copy of the car.
    let mut copy = set_self(p, "HbxGlow.car", call(p, "Core.Object.PathName", &[replay::car(p)?])?)?;
    copy.append(&set_self(p, "HbxGlow.height", text(&HEIGHTS[1].to_string()))?);
    update.append(&guard(inner + update.mem_size(), replay::showing(p)?, copy)?);
    let at = inner + update.mem_size();
    let found = present(car(p)?);
    let shown = follow(p, at + 3 + found.mem_size())?;
    update.append(&guard(at, found, shown)?);
    body.append(&guard(start + body.mem_size(), due, update)?);
    // Every frame, or the glow trails behind a moving car.
    let at = start + body.mem_size();
    let shown = items::choose(is_on(p, "HbxGlow.on")?, items::choose(present(car(p)?), present(glow(p)?), raw(&[0x28]))?, raw(&[0x28]))?;
    let moved = lay_down(p, at + 3 + shown.mem_size())?;
    body.append(&guard(at, shown, moved)?);
    guard(base, requested, body)
}

/// Put the glow on the floor below the car, turned the way the car points.
fn lay_down(p: &UpkPackage, base: usize) -> R<Script> {
    let place = |point: Script, height: Script| -> R<Script> {
        context(p, glow(p)?, call(p, "Engine.PrimitiveComponent.SetTranslation", &[above(p, point, height)?])?, None)
    };
    let origin = || field(p, far_car(p)?, "Engine.Actor.Location");
    let height = || -> R<Script> { Ok(cast(STRING_TO_FLOAT, get(p, "HbxGlow.height")?)) };
    let mut out = set_self(p, "HbxGlow.floor", text(""))?;
    // The trace only looks for the level itself, as the replay camera's does. The
    // glow's own place receives the point it finds. The normal has to go somewhere
    // too, and nothing ever reads where WorldInfo is relative to.
    let world = field(p, far_car(p)?, "Engine.Actor.WorldInfo")?;
    let mut trace = raw(&[0x71, 0x15]);
    trace.append(&field(p, far_glow(p)?, "Engine.PrimitiveComponent.Translation")?)
        .append(&field(p, world, "Engine.Actor.RelativeLocation")?)
        .append(&above(p, origin()?, float(-TRACE_DEPTH))?)
        .append(&origin()?)
        .raw(&[0x28])
        .append(&call(p, "Core.Object.MakeVector", &[float(1.), float(1.), float(1.)])?)
        .raw(&[0x48, 0x48, 0x16]);
    let hit = present(context(p, car(p)?, trace, Some("Engine.Actor.Trace.ReturnValue"))?);
    // The floor of a menu needn't stop a trace, which would then find something below it.
    let in_match = native(0xcc, &[own(p, "HbxGlow.height")?, text(&HEIGHTS[1].to_string())]);
    let at = base + out.mem_size();
    let inner = at + 3 + in_match.mem_size();
    let found = guard(inner, hit, set_self(p, "HbxGlow.floor", text("1"))?)?;
    out.append(&guard(at, in_match, found)?);
    let on_floor = is_on(p, "HbxGlow.floor")?;
    out.append(&guard(base + out.mem_size(), on_floor.clone(), place(field(p, far_glow(p)?, "Engine.PrimitiveComponent.Translation")?, float(ABOVE_FLOOR))?)?);
    out.append(&guard(base + out.mem_size(), native(0x81, &[on_floor]), place(origin()?, height()?)?)?);
    let yaw = member(p, "Core.Object.Rotator", "Yaw", field(p, far_car(p)?, "Engine.Actor.Rotation")?, false)?;
    let turned = call(p, "Core.Object.MakeRotator", &[int(0), yaw, int(0)])?;
    out.append(&context(p, glow(p)?, call(p, "Engine.PrimitiveComponent.SetRotation", &[turned])?, None)?);
    // Like a real light, weaker the further the ground is. A menu car never leaves it.
    let height_of = |place: Script| member(p, "Core.Object.Vector", "Z", place, false);
    let gap = native(0xaf, &[height_of(field(p, car(p)?, "Engine.Actor.Location")?)?,
        height_of(field(p, glow(p)?, "Engine.PrimitiveComponent.Translation")?)?]);
    let left = native(0xaf, &[float(1.), native(0xac, &[native(0xaf, &[gap, float(RESTING)]), float(FADE_OUT)])]);
    out.append(&set_self(p, "HbxGlow.fade", text("1"))?);
    let in_match = native(0xcc, &[own(p, "HbxGlow.height")?, text(&HEIGHTS[1].to_string())]);
    let clamped = virtual_call(p, "FClamp", &[left, float(0.), float(1.)])?;
    out.append(&guard(base + out.mem_size(), in_match, set_self(p, "HbxGlow.fade", cast(FLOAT_TO_STRING, clamped))?)?);
    let changed = native(0xc0, &[own(p, "HbxGlow.fade")?, own(p, "HbxGlow.painted")?]);
    let at = base + out.mem_size();
    let repaint = paint(p, at + 3 + changed.mem_size())?;
    out.append(&guard(at, changed, repaint)?);
    Ok(out)
}

/// Give the car its glow when underglow is on, and keep an existing one current.
fn follow(p: &UpkPackage, base: usize) -> R<Script> {
    let mut colour = text("");
    for channel in ["r", "g", "b"] { colour = join(join(colour, text(",")), own(p, &format!("HbxGrad.underglow.{channel}"))?); }
    let colour = items::choose(is_on(p, "HbxGradOn.underglow")?, colour, text(""))?;
    let stamp = join(join(own(p, "HbxGlow.car")?, own(p, "HbxGlow.stamp")?), colour);
    let mut out = set_self(p, "HbxGlow.wanted", stamp)?;
    let changed = native(0xc0, &[own(p, "HbxGlow.wanted")?, own(p, "HbxGlow.applied")?]);
    let start = base + out.mem_size();
    let inner = start + 3 + changed.mem_size();
    let mut work = set_self(p, "HbxGlow.disc", join(own(p, "HbxGlow.car")?, text(&format!(".{NAME}"))))?;
    // Without the template the disc would collide, so then there is no glow at all.
    let missing = items::choose(native(0x81, &[present(glow(p)?)]), present(template(p)?), raw(&[0x28]))?;
    let needed = items::choose(is_on(p, "HbxGlow.on")?, missing, raw(&[0x28]))?;
    let at = inner + work.mem_size();
    let made = create(p, at + 3 + needed.mem_size())?;
    work.append(&guard(at, needed, made)?);
    let at = inner + work.mem_size();
    let exists = present(glow(p)?);
    let shown = show(p, at + 3 + exists.mem_size())?;
    work.append(&guard(at, exists, shown)?);
    work.append(&set_self(p, "HbxGlow.applied", own(p, "HbxGlow.wanted")?)?);
    out.append(&guard(start, changed, work)?);
    Ok(out)
}

fn create(p: &UpkPackage, base: usize) -> R<Script> {
    // new(car, name, 0) class'StaticMeshComponent' (template)
    let mut object = raw(&[0x11]);
    object.append(&car(p)?).append(&text(NAME)).append(&int(0)).append(&var(p, 0x20, GLOW)?).append(&template(p)?);
    // FindObject sees the disc from here on; attaching it makes the car keep it.
    let mut out = set_self(p, "HbxGlow.made", call(p, "Core.Object.PathName", &[object])?)?;
    // One line per car in the game's Launch.log, as nothing else tells a glow that
    // was never made from one that can't be seen. 0xe8: WarnInternal.
    out.append(&native(0xe8, &[join(text("Hebnix underglow: "), own(p, "HbxGlow.made")?)]));
    let at = base + out.mem_size();
    let exists = present(glow(p)?);
    let [x, y] = REACH;
    let mut fill = assign(field(p, glow(p)?, "Engine.StaticMeshComponent.StaticMesh")?, var(p, 0x20, DISC)?);
    fill.append(&context(p, glow(p)?, call(p, "Engine.MeshComponent.SetMaterial", &[int(0), var(p, 0x20, MATERIAL)?])?, None)?);
    let size = [x / DISC_RADIUS / TEMPLATE_SCALE, y / DISC_RADIUS / TEMPLATE_SCALE, 0.1];
    fill.append(&context(p, glow(p)?, call(p, "Engine.PrimitiveComponent.SetScale3D", &[call(p, "Core.Object.MakeVector", &size.map(float))?])?, None)?);
    let own_material = context(p, glow(p)?, call(p, "Engine.MeshComponent.CreateAndSetMaterialInstanceConstant", &[int(0)])?,
        Some("Engine.MeshComponent.CreateAndSetMaterialInstanceConstant.ReturnValue"))?;
    fill.append(&set_self(p, "HbxGlow.material", call(p, "Core.Object.PathName", &[own_material])?)?);
    // The car only keeps the glow alive: where it is and how it lies are its own.
    fill.append(&context(p, glow(p)?, call(p, "Engine.PrimitiveComponent.SetAbsolute", &[raw(&[0x27]), raw(&[0x27]), raw(&[0x27])])?, None)?);
    // Arguments are read inside the car's context, so look the glow up the long way.
    fill.append(&context(p, car(p)?, call(p, "Engine.Actor.AttachComponent", &[far_glow(p)?])?, None)?);
    out.append(&guard(at, exists, fill)?);
    Ok(out)
}

/// Colour and brightness of the glow, at the current distance from the ground.
fn paint(p: &UpkPackage, base: usize) -> R<Script> {
    // Squared, so it drops off quickly at first.
    let fade = || -> R<Script> { Ok(cast(STRING_TO_FLOAT, get(p, "HbxGlow.fade")?)) };
    let level = || -> R<Script> { Ok(native(0xab, &[cast(STRING_TO_FLOAT, get(p, "HbxGlow.strength")?), native(0xab, &[fade()?, fade()?])])) };
    // Both are set every time, the one not in use to black.
    let amount = |name: &str| -> R<Script> {
        let pulse = native(0xcc, &[get(p, "HbxGlow.pulse")?, text("1")]);
        if name == PULSING { items::choose(pulse, level()?, float(0.)) } else { items::choose(pulse, float(0.), level()?) }
    };
    let material = || dynamic(p, "Engine.MaterialInstanceConstant", material(p)?);
    let mut paint = Script::new();
    for name in [PULSING, STEADY] {
        let channel = |i| -> R<Script> { Ok(native(0xab, &[paint_channel(p, "underglow", i)?, amount(name)?])) };
        let rgb = call(p, "Core.Object.MakeLinearColor", &[channel(0)?, channel(1)?, channel(2)?, float(1.)])?;
        paint.append(&context(p, material()?, call(p, "Engine.MaterialInstanceConstant.SetVectorParameterValue", &[cast(0x60, text(name)), rgb])?, None)?);
    }
    let mut out = guard(base, present(material()?), paint)?;
    out.append(&set_self(p, "HbxGlow.painted", own(p, "HbxGlow.fade")?)?);
    Ok(out)
}

/// The glow's colour, and whether it shows at all.
fn show(p: &UpkPackage, base: usize) -> R<Script> {
    // `lay_down` paints it, later in the same frame.
    let mut out = set_self(p, "HbxGlow.painted", text(""))?;
    let on = is_on(p, "HbxGlow.on")?;
    let off = native(0x81, &[on.clone()]);
    for (condition, hidden) in [(on, 0x28), (off, 0x27)] {
        let switch = context(p, glow(p)?, call(p, "Engine.PrimitiveComponent.SetHidden", &[raw(&[hidden])])?, None)?;
        out.append(&guard(base + out.mem_size(), condition, switch)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a stock install: set HEBNIX_TEST_COOKED to the CookedPCConsole folder.
    /// Works in memory. HEBNIX_TEST_DUMP_GLOW names a file to write the result to.
    #[test]
    fn both_looks_are_in_the_hook() {
        let Ok(cooked) = std::env::var("HEBNIX_TEST_COOKED") else { return };
        let mut package = UpkPackage::load(&std::path::Path::new(&cooked).join("TAGame.upk")).unwrap();
        let mut ledger = Ledger::default();
        prepare_names(&mut package, &mut ledger).unwrap();
        prepare_imports(&mut package, &ledger).unwrap();
        let ini = std::path::Path::new("live.ini");
        let hooks = generate_with_paths(&package, ini, ini).unwrap();
        let (path, bytes) = hooks.iter().find(|(path, _)| path == "UISavedValues_TA.Clear").expect("no underglow hook");
        for part in ["HbxGlow.pulse", PULSING, STEADY, NAME] {
            assert!(bytes.windows(part.len()).any(|window| window == part.as_bytes()), "no {part}");
        }
        if let Ok(target) = std::env::var("HEBNIX_TEST_DUMP_GLOW") {
            let index = package.find_object(path).unwrap() as usize - 1;
            package.replace_export_payload(index, bytes).unwrap();
            std::fs::write(target, package.repacked_fast().unwrap()).unwrap();
        }
    }
}