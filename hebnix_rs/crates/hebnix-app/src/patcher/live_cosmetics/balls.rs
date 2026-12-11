//! Refresh ball texture bindings on the existing actors and mesh components.
use super::*;
pub(super) const HOOK: &str = "Ball_TA.IsRoundActive";

pub(super) const IMPORTS: &[(&str, &str, &str)] = &[
    ("Engine", "Class", "Texture2D"),
    ("Engine", "Class", "StaticMeshComponent"),
    ("Engine", "Class", "MeshComponent"),
    ("Engine", "Class", "SkeletalMeshComponent"),
    ("Engine.Actor", "Function", "AllActors"),
    ("Engine.Actor", "ArrayProperty", "AllComponents"),
    ("Engine.StaticMeshComponent", "ObjectProperty", "StaticMesh"),
    ("Engine.SkeletalMeshComponent", "ObjectProperty", "SkeletalMesh"),
    ("Engine.MaterialInterface", "Function", "GetTextureParameterValue"),
    ("Engine.MaterialInterface.GetTextureParameterValue", "BoolProperty", "ReturnValue"),
    ("Engine.MaterialInstanceConstant", "Function", "SetTextureParameterValue"),
    ("Engine.MeshComponent", "Function", "ForceMipLevelsToBeResident"),
];
fn join(a: Script, b: Script) -> Script { native(0xf8, &[a, b]) }
fn not_null(v: Script) -> Script { native(0xce, &[v, raw(&[0x2a])]) }
fn length(v: Script) -> Script { raw(&[0x57, 1]).append(&v).clone() }
fn at(index: Script, array: Script) -> Script { raw(&[0x57, 0, 0]).append(&index).append(&array).clone() }
fn path(p: &UpkPackage, v: Script) -> R<Script> { call(p, "Core.Object.PathName", &[v]) }
fn probe(p: &UpkPackage) -> R<Script> {
    let name = join(path(p, items::engine(p)?)?, text(".HbxLiveColourReferences.HbxBallTextureProbe"));
    dynamic(p, "Engine.ObjectReferencer", call(p, "Core.Object.FindObject", &[name, var(p, 0x20, "Engine.ObjectReferencer")?])?)
}
fn refs(p: &UpkPackage) -> R<Script> { field(p, probe(p)?, "Engine.ObjectReferencer.ReferencedObjects") }
fn slot(p: &UpkPackage, index: i32) -> R<Script> { Ok(at(int(index), refs(p)?)) }

/// Out texture values live in a GC-aware UObject array, never VM temporary
/// storage or a local property borrowed from an unrelated native function.
fn ensure_probe(p: &UpkPackage, base: usize) -> R<Script> {
    let mut out = items::ensure_holder(p, base)?;
    let roots = items::global_references(p)?;
    let missing = object_eq(&[probe(p)?, raw(&[0x2a])]);
    let mut create = assign(length(roots.clone()), native(0x92, &[length(roots.clone()), int(1)]));
    let holder = field(p, items::loop_state(p)?, "Core.Object.Outer")?;
    let mut object = raw(&[0x11]);
    object.append(&holder).append(&text("HbxBallTextureProbe")).append(&int(0))
        .append(&var(p, 0x20, "Engine.ObjectReferencer")?).raw(&[0x2a]);
    create.append(&assign(at(native(0x93, &[length(roots.clone()), int(1)]), roots), object));
    create.append(&assign(length(refs(p)?), int(4)));
    out.append(&guard(base + out.mem_size(), missing, create)?);
    Ok(out)
}

/// Apply after native reset/spawn initialization, before the next rendered
/// frame, instead of waiting for the controller's half-second settings poll.
pub(super) fn actor_ready(p: &UpkPackage, base: usize) -> R<Script> {
    mesh_ready(p, base, var(p, 0x01, "Ball_TA.StaticMesh")?)
}

pub(super) fn fade_ready(p: &UpkPackage, base: usize) -> R<Script> {
    let ball = var(p, 0x01, "FXActor_Ball_TA.Ball")?;
    mesh_ready(p, base, field(p, ball, "Ball_TA.StaticMesh")?)
}

pub(super) fn translucent_ready(p: &UpkPackage, base: usize) -> R<Script> {
    mesh_ready(p, base, var(p, 0x01, "Ball_TA.TranslucentStaticMesh")?)
}

fn mesh_ready(p: &UpkPackage, base: usize, mesh: Script) -> R<Script> {
    let enabled = items::choose(settings_ready(p)?,
        native(0xc0, &[get(p, "HbxLive.ball-texture")?, text("0")]), raw(&[0x28]))?;
    let valid = items::choose(enabled, not_null(mesh.clone()), raw(&[0x28]))?;
    let mut body = set(p, "HbxBallMesh", path(p, mesh.clone())?)?;
    body.append(&set(p, "HbxBallMaterialSlot", text("0"))?);
    let mut discard = raw(&[0x0e]);
    discard.object(obj(p, "UISavedValues_TA.Get.ReturnValue")?).append(&get(p, "HbxBall.refresh")?);
    body.append(&discard);
    let count = context(p, mesh, call(p, "Engine.MeshComponent.GetNumElements", &[])?, Some("Engine.MeshComponent.GetNumElements.ReturnValue"))?;
    body.append(&boost::repeat(p, base + 3 + valid.mem_size() + body.mem_size(), "HbxBallSpawnMaterialIndex", native(0x93, &[count, int(1)]), |_, index| {
        let mut apply = set(p, "HbxBallMaterialSlot", cast(INT_TO_STRING, native(0x92, &[index, int(1)])))?;
        apply.append(&discard);
        Ok(apply)
    })?);
    guard(base, valid, body)
}

/// Controller-driven polling also handles stationary balls and multiple balls.
pub(super) fn poll(p: &UpkPackage, base: usize) -> R<Script> {
    let controller_event = dynamic(p, "GameEvent_Soccar_TA", call(p, "PlayerController_TA.GetGameEvent", &[])?)?;
    // The controller's PRI can be absent during Freeplay setup and travel.
    // The match exporter already tracks the active event independently.
    let exporter = crate::patcher::chat_test::exporter(p)?;
    let exporter_event = items::choose(not_null(exporter.clone()),
        field(p, exporter, "MatchStatsExporter_TA.CurrentGameEvent")?, raw(&[0x2a]))?;
    let event = items::choose(not_null(controller_event.clone()), controller_event,
        dynamic(p, "GameEvent_Soccar_TA", exporter_event)?)?;
    let balls = field(p, event.clone(), "GameEvent_Soccar_TA.GameBalls")?;
    let enabled = native(0xc0, &[get(p, "HbxLive.ball-texture")?, text("0")]);
    let valid = items::choose(not_null(event.clone()), items::choose(enabled,
        native(0x97, &[length(balls.clone()), int(0)]), raw(&[0x28]))?, raw(&[0x28]))?;
    let mut out = Script::new();
    let start = base;
    let dispatch_ball = |base, index| {
        let ball = dynamic(p, "Ball_TA", at(index, balls.clone()))?;
        let mesh = field(p, ball.clone(), "Ball_TA.StaticMesh")?;
        let mut dispatch = set(p, "HbxBallMesh", path(p, mesh.clone())?)?;
        dispatch.append(&set(p, "HbxBallMaterialSlot", text("0"))?);
        let mut discard = raw(&[0x0e]);
        discard.object(obj(p, "UISavedValues_TA.Get.ReturnValue")?).append(&get(p, "HbxBall.refresh")?);
        dispatch.append(&discard);
        let count = context(p, mesh, call(p, "Engine.MeshComponent.GetNumElements", &[])?, Some("Engine.MeshComponent.GetNumElements.ReturnValue"))?;
        dispatch.append(&boost::repeat(p, base + 3 + not_null(ball.clone()).mem_size() + dispatch.mem_size(), "HbxBallExtraMaterialIndex",
            native(0x93, &[count, int(1)]), |_base, index| {
                let mut next = set(p, "HbxBallMaterialSlot", cast(INT_TO_STRING, native(0x92, &[index, int(1)])))?;
                next.append(&discard);
                Ok(next)
            })?);
        guard(base, not_null(ball), dispatch)
    };
    // The primary ball must not depend on the optional shared loop-counter
    // holder being available. Extra balls still use the bounded native array.
    let begin = start + 3 + valid.mem_size();
    let mut body = dispatch_ball(begin, int(0))?;
    body.append(&boost::repeat(p, begin + body.mem_size(), "HbxBallIndex",
        native(0x93, &[length(balls.clone()), int(1)]), |base, index| dispatch_ball(base, native(0x92, &[index, int(1)])))?);
    out.append(&guard(start, valid, body)?);
    Ok(out)
}

/// Menu balls can be level meshes instead of GameEvent-owned Ball_TA actors.
/// Scan attached components, including cooked mesh collectors, on a new
/// request/world and periodically for late-spawned previews. Never retain an
/// actor across ticks or modify a mesh whose diffuse is not the standard ball.
pub(super) fn menu_poll(p: &UpkPackage, base: usize) -> R<Script> {
    let clock = field(p, var(p, 0x01, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
    let mut out = Script::new();
    let request = get(p, "HbxLive.ball-texture")?;
    let stamp = join(join(request.clone(), text("|")), path(p, var(p, 0x01, "Engine.Actor.WorldInfo")?)?);
    let changed = native(0xc0, &[stamp.clone(), get(p, "HbxBallMenuStamp")?]);
    let next = cast(STRING_TO_FLOAT, get(p, "HbxBallMenuNext")?);
    let due = items::choose(changed.clone(), raw(&[0x27]), items::choose(
        native(0xb1, &[clock.clone(), next.clone()]), raw(&[0x27]),
        native(0xb0, &[clock.clone(), native(0xaf, &[next, float(6.)])]))?)?;
    let enabled = native(0xc0, &[request, text("0")]);
    let needed = items::choose(enabled, due, raw(&[0x28]))?;
    let at_base = base + out.mem_size();
    let start = at_base + 3 + needed.mem_size();
    let mut scan = ensure_probe(p, start)?;
    // Level streaming can attach menu meshes after the first world scan.
    // Scan during that settling period without keeping full-world scans fast forever.
    let warm_until = cast(STRING_TO_FLOAT, get(p, "HbxBallMenuWarmUntil")?);
    let reset = items::choose(changed, raw(&[0x27]),
        native(0xb0, &[clock.clone(), native(0xaf, &[warm_until.clone(), float(11.)])]))?;
    scan.append(&guard(start + scan.mem_size(), reset,
        set(p, "HbxBallMenuWarmUntil", cast(FLOAT_TO_STRING, native(0xae, &[clock.clone(), float(10.)])))?)?);
    scan.append(&set(p, "HbxBallMenuStamp", stamp)?);
    let interval = items::choose(native(0xb0, &[clock.clone(), cast(STRING_TO_FLOAT, get(p, "HbxBallMenuWarmUntil")?)]), float(0.5), float(5.))?;
    scan.append(&set(p, "HbxBallMenuNext", cast(FLOAT_TO_STRING, native(0xae, &[clock, interval])))?);
    let iterator_at = start + scan.mem_size();
    let iterator = call(p, "Engine.Actor.AllActors", &[var(p, 0x20, "Engine.Actor")?, slot(p, 3)?, raw(&[0x48])])?;
    let body_at = iterator_at + 1 + iterator.mem_size() + 2;
    let actor = dynamic(p, "Engine.Actor", slot(p, 3)?)?;
    let valid_actor = not_null(actor.clone());
    let components = field(p, actor, "Engine.Actor.AllComponents")?;
    let body = boost::repeat(p, body_at + 3 + valid_actor.mem_size(), "HbxBallMenuComponentIndex", length(components.clone()), |base, index| {
        let mesh = dynamic(p, "Engine.MeshComponent", at(index, components))?;
        let static_mesh = dynamic(p, "Engine.StaticMeshComponent", mesh.clone())?;
        let skeletal_mesh = dynamic(p, "Engine.SkeletalMeshComponent", mesh.clone())?;
        let static_asset = items::choose(not_null(static_mesh.clone()),
            path(p, field(p, static_mesh, "Engine.StaticMeshComponent.StaticMesh")?)?, text(""))?;
        let skeletal_asset = items::choose(not_null(skeletal_mesh.clone()),
            path(p, field(p, skeletal_mesh, "Engine.SkeletalMeshComponent.SkeletalMesh")?)?, text(""))?;
        let names = virtual_call(p, "Caps", &[join(join(static_asset, skeletal_asset), path(p, mesh.clone())?)])?;
        let candidate = items::choose(not_null(mesh.clone()), native(0x97, &[virtual_call(p, "InStr", &[names, text("BALL")])?, int(-1)]), raw(&[0x28]))?;
        let begin = base + 3 + candidate.mem_size();
        let mut dispatch = set(p, "HbxBallMesh", path(p, mesh.clone())?)?;
        let count = context(p, mesh, call(p, "Engine.MeshComponent.GetNumElements", &[])?, Some("Engine.MeshComponent.GetNumElements.ReturnValue"))?;
        dispatch.append(&boost::repeat(p, begin + dispatch.mem_size(), "HbxBallMenuMaterialIndex", count, |_, index| {
            let mut s = set(p, "HbxBallMaterialSlot", cast(INT_TO_STRING, index))?;
            let mut discard = raw(&[0x0e]);
            discard.object(obj(p, "UISavedValues_TA.Get.ReturnValue")?).append(&get(p, "HbxBall.refresh")?);
            s.append(&discard);
            Ok(s)
        })?);
        guard(base, candidate, dispatch)
    })?;
    let body = guard(body_at, valid_actor, body)?;
    let mut looped = raw(&[0x2f]);
    looped.append(&iterator).raw(&u16::try_from(body_at + body.mem_size() + 1).map_err(|_| "Menu ball iterator overflow")?.to_le_bytes());
    looped.append(&body).raw(&[0x31, 0x30]);
    scan.append(&looped);
    scan.append(&assign(slot(p, 3)?, raw(&[0x2a])));
    out.append(&guard(at_base, needed, scan)?);
    Ok(out)
}

pub(super) fn refresh(p: &UpkPackage, base: usize) -> R<Script> {
    let request = get(p, "HbxLive.ball-texture")?;
    let mesh = dynamic(p, "Engine.MeshComponent", call(p, "Core.Object.FindObject", &[
        get(p, "HbxBallMesh")?, var(p, 0x20, "Engine.MeshComponent")?])?)?;
    let mut out = Script::new();
    let enabled = items::choose(settings_ready(p)?, native(0xc0, &[request.clone(), text("0")]), raw(&[0x28]))?;
    let valid = items::choose(enabled, not_null(mesh.clone()), raw(&[0x28]))?;
    let start = base + 3 + valid.mem_size();
    let mut body = ensure_probe(p, start)?;
    // Load into a rooted slot once per request; every mesh can then use it.
    let current = path(p, slot(p, 1)?)?;
    let load_needed = native(0xc0, &[virtual_call(p, "Caps", &[current])?, virtual_call(p, "Caps", &[request.clone()])?]);
    let loaded = dynamic(p, "Engine.Texture2D", call(p, "Core.Object.DynamicLoadObject", &[
        request.clone(), var(p, 0x20, "Engine.Texture2D")?, raw(&[0x28])])?)?;
    let load = assign(slot(p, 1)?, loaded);
    body.append(&guard(start + body.mem_size(), load_needed, load)?);
    let at_base = start + body.mem_size();
    let ready = not_null(slot(p, 1)?);
    let count = context(p, mesh.clone(), call(p, "Engine.MeshComponent.GetNumElements", &[])?, Some("Engine.MeshComponent.GetNumElements.ReturnValue"))?;
    let material = |base: usize, index: Script| -> R<Script> {
        let original = context(p, mesh.clone(), call(p, "Engine.MeshComponent.GetMaterial", &[index.clone()])?, Some("Engine.MeshComponent.GetMaterial.ReturnValue"))?;
        let mut s = assign(slot(p, 0)?, raw(&[0x2a]));
        let get = context(p, original.clone(), call(p, "Engine.MaterialInterface.GetTextureParameterValue", &[
            cast(0x60, text("Diffuse")), slot(p, 0)?])?, Some("Engine.MaterialInterface.GetTextureParameterValue.ReturnValue"))?;
        let mut discard = raw(&[0x0e]);
        discard.object(obj(p, "Engine.MaterialInterface.GetTextureParameterValue.ReturnValue")?).append(&get);
        s.append(&discard);
        let old = virtual_call(p, "Caps", &[path(p, slot(p, 0)?)?])?;
        // The legacy patch only changes the standard ball diffuse. Keep the
        // basketball, puck and other specialised texture bindings untouched.
        // The menu's V2 material has fixed texture samples: adding a Diffuse
        // override to a child MIC cannot affect that shader. The same shipped
        // package contains V3 with the standard ball Diffuse/Normal/Mask
        // parameters. Use its cooked shader only for that exact legacy parent.
        let legacy = |value: Script| -> R<Script> {
            let instance = dynamic(p, "Engine.MaterialInstance", value.clone())?;
            let parent = items::choose(not_null(instance.clone()),
                path(p, field(p, instance, "Engine.MaterialInstance.Parent")?)?, text(""))?;
            Ok(items::choose(native(0xcc, &[path(p, value)?, text("Ball_Default.Materials.MAT_Ball_V2")]),
                raw(&[0x27]), native(0xcc, &[parent, text("Ball_Default.Materials.MAT_Ball_V2")]))?)
        };
        let parameterized = dynamic(p, "Engine.MaterialInterface", call(p, "Core.Object.FindObject", &[
            text("Ball_Default.Materials.MAT_Ball_V3"), var(p, 0x20, "Engine.MaterialInterface")?])?)?;
        let standard = items::choose(legacy(original.clone())?, not_null(parameterized.clone()),
            native(0x97, &[virtual_call(p, "InStr", &[old.clone(), text("BALL_DEFAULT00_D")])?, int(-1)]))?;
        let changed = native(0xc0, &[old, virtual_call(p, "Caps", &[request.clone()])?]);
        let needed = items::choose(standard, changed, raw(&[0x28]))?;
        let existing = dynamic(p, "Engine.MaterialInstanceConstant", original)?;
        let create = context(p, mesh.clone(), call(p, "Engine.MeshComponent.CreateAndSetMaterialInstanceConstant", &[index])?, Some("Engine.MeshComponent.CreateAndSetMaterialInstanceConstant.ReturnValue"))?;
        let mut update = assign(slot(p, 2)?, items::choose(not_null(existing.clone()), existing, create)?);
        let mic = dynamic(p, "Engine.MaterialInstanceConstant", slot(p, 2)?)?;
        let mut set_texture = guard(base + s.mem_size() + 3 + needed.mem_size() + update.mem_size() + 3 + not_null(mic.clone()).mem_size(),
            legacy(mic.clone())?, context(p, mic.clone(), call(p, "Engine.MaterialInstanceConstant.SetParent", &[parameterized])?, None)?)?;
        set_texture.append(&context(p, mic.clone(), call(p, "Engine.MaterialInstanceConstant.SetTextureParameterValue", &[
            cast(0x60, text("Diffuse")), dynamic(p, "Engine.Texture2D", slot(p, 1)?)?])?, None)?);
        set_texture.append(&context(p, mesh.clone(), call(p, "Engine.MeshComponent.ForceMipLevelsToBeResident", &[])?, None)?);
        update.append(&guard(base + s.mem_size() + 3 + needed.mem_size() + update.mem_size(), not_null(mic), set_texture)?);
        s.append(&guard(base + s.mem_size(), needed, update)?);
        Ok(s)
    };
    let begin = at_base + 3 + ready.mem_size();
    let index = cast(0x44, cast(STRING_TO_FLOAT, get(p, "HbxBallMaterialSlot")?));
    let nonempty = native(0x96, &[index.clone(), count]);
    let apply = guard(begin, nonempty.clone(), material(begin + 3 + nonempty.mem_size(), index)?)?;
    body.append(&guard(at_base, ready, apply)?);
    // Only the current immutable texture stays rooted between polls. MICs are
    // owned by their meshes; retaining them here would retain old map worlds.
    body.append(&assign(slot(p, 0)?, raw(&[0x2a])));
    body.append(&assign(slot(p, 2)?, raw(&[0x2a])));
    out.append(&guard(base, valid, body)?);
    Ok(out)
}

pub(super) fn dispatch(p: &UpkPackage) -> R<Script> {
    let key = cast(0x57, var(p, 0x2b, "UISavedValues_TA.Contains.Key")?);
    let needed = native(0xcc, &[key, text("HbxBall.run")]);
    let mut body = refresh(p, 3 + needed.mem_size())?;
    body.append(&ret(raw(&[0x28])));
    guard(0, needed, body)
}

/// Shared synchronous actor iteration. The out value is rooted only for the
/// duration of the loop, and is cleared before returning to the controller.
pub(super) fn each_actor(p: &UpkPackage, base: usize, class: &str,
    build: impl FnOnce(usize, Script) -> R<Script>) -> R<Script> {
    let mut out = ensure_probe(p, base)?;
    let iterator = call(p, "Engine.Actor.AllActors", &[var(p, 0x20, class)?, slot(p, 3)?, raw(&[0x48])])?;
    let body_at = base + out.mem_size() + 1 + iterator.mem_size() + 2;
    let actor = dynamic(p, class, slot(p, 3)?)?;
    let valid = not_null(actor.clone());
    let body = guard(body_at, valid.clone(), build(body_at + 3 + valid.mem_size(), actor)?)?;
    out.raw(&[0x2f]).append(&iterator)
        .raw(&u16::try_from(body_at + body.mem_size() + 1).map_err(|_| "Actor iterator overflow")?.to_le_bytes())
        .append(&body).raw(&[0x31, 0x30]);
    out.append(&assign(slot(p, 3)?, raw(&[0x2a])));
    Ok(out)
}

