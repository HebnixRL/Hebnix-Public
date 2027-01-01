//! Refresh local car skins from immutable, uniquely named cooked packages.
use super::*;

fn join(a: Script, b: Script) -> Script { native(0xf8, &[a, b]) }
fn not_null(value: Script) -> Script { native(0xce, &[value, raw(&[0x2a])]) }
fn has_path(value: Script) -> R<Script> {
    items::choose(native(0xc0, &[value.clone(), text("0")]),
        native(0xc0, &[value, text("")]), raw(&[0x28]))
}

// Share one mesh-context body instead of expanding each preview lookup into
// every material operation in PlayerTick (whose jump offsets are only u16).
pub(super) fn dispatch(p: &UpkPackage, mesh: Script) -> R<Script> {
    let time = field(p, var(p, 0x01, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
    let mut out = set(p, "HbxDecalTime", cast(FLOAT_TO_STRING, time))?;
    out.append(&set(p, "HbxDecalPass", text("1"))?);
    let mut discard = raw(&[0x0e]);
    discard.object(obj(p, "CarMeshComponentBase_TA.GetPhysicsAsset.ReturnValue")?).append(&context(p, mesh,
        call(p, "CarMeshComponentBase_TA.GetPhysicsAsset", &[])?, Some("CarMeshComponentBase_TA.GetPhysicsAsset.ReturnValue"))?);
    out.append(&discard);
    out.append(&set(p, "HbxDecalPass", text("0"))?);
    Ok(out)
}

/// The garage data row owns the displayed car. It can be different from the
/// party preview, and its actor can have ticking disabled while stationary.
pub(super) fn garage(p: &UpkPackage, base: usize) -> R<Script> {
    let gfx = static_call(p, "ProjectX.GFxEngine_X", call(p, "ProjectX.GFxEngine_X.GetInstance", &[raw(&[0x48])])?, Some("ProjectX.GFxEngine_X.GetInstance.ReturnValue"))?;
    let shell = context(p, gfx.clone(), call(p, "ProjectX.GFxEngine_X.FindShell", &[var(p, 0x01, "Engine.PlayerController.Player")?])?, Some("ProjectX.GFxEngine_X.FindShell.ReturnValue"))?;
    let store = field(p, shell.clone(), "ProjectX.GFxShell_X.DataStore")?;
    let garage = dynamic(p, "GFxData_Garage_TA", context(p, store.clone(), call(p, "ProjectX.GFxDataStore_X.GetObject", &[var(p, 0x20, "GFxData_Garage_TA")?, raw(&[0x48])])?, Some("ProjectX.GFxDataStore_X.GetObject.ReturnValue"))?)?;
    let actor = field(p, garage.clone(), "GFxData_Garage_TA.PreviewActor")?;
    let mesh = dynamic(p, "CarMeshComponentBase_TA", field(p, actor.clone(), "CarPreviewActor_TA.CarMesh")?)?;
    let conditions = [flag(p, "decal-assets.enabled")?, not_null(gfx), not_null(shell), not_null(store), not_null(garage), not_null(actor), not_null(mesh.clone())];
    let mut start = base;
    let mut starts = Vec::new();
    for condition in &conditions {
        starts.push(start);
        start += 3 + condition.mem_size();
    }
    let mut body = dispatch(p, mesh)?;
    for (condition, at) in conditions.into_iter().zip(starts).rev() {
        body = guard(at, condition, body)?;
    }
    Ok(body)
}

/// Replay cars are unpossessed copies, so PlayerController.Car does not reach
/// them. Refresh only replay actors, matching the configured skin/product in
/// the same callback used by the garage and live car. Your own copy also gets
/// the live colours, see replay.rs.
pub(super) fn replay_poll(p: &UpkPackage, base: usize) -> R<Script> {
    let mut out = replay::forget(p)?;
    out.append(&balls::each_actor(p, base + out.mem_size(), "Car_TA", |base, car| {
        let replay = replay::is_copy(p, car.clone())?;
        let mesh = field(p, car.clone(), "Vehicle_TA.CarMesh")?;
        let valid = items::choose(replay, not_null(mesh.clone()), raw(&[0x28]))?;
        let start = base + 3 + valid.mem_size();
        let mut body = replay::remember(p, start, car)?;
        body.append(&guard(start + body.mem_size(), flag(p, "decal-assets.enabled")?, dispatch(p, mesh)?)?);
        guard(base, valid, body)
    })?);
    Ok(out)
}

fn requested(p: &UpkPackage, skin: Script, origin: Script) -> R<Script> {
    let path = get_dynamic(p, join(text("HbxLive.decal-asset."), origin))?;
    let product = context(p, skin, call(p, "ProductAsset_TA.GetProduct", &[])?, Some("ProductAsset_TA.GetProduct.ReturnValue"))?;
    let id = context(p, product.clone(), call(p, "Product_TA.GetID", &[])?, Some("Product_TA.GetID.ReturnValue"))?;
    let by_id = items::choose(not_null(product), get_dynamic(p, join(text("HbxLive.decal-asset.PRODUCT_"), cast(INT_TO_STRING, id)))?, text("0"))?;
    items::choose(has_path(path.clone())?, path, by_id)
}

/// Replay copies receive the recorded loadout before their first rendered
/// frame. Replace its skin here instead of waiting for the controller poll.
/// SetLoadout has finished initializing assets, so refreshing materials cannot
/// recurse into this hook.
pub(super) fn loadout_ready(p: &UpkPackage, base: usize) -> R<Script> {
    let ready = settings_ready(p)?;
    let owner = var(p, 0x01, "Engine.ActorComponent.Owner")?;
    let world = field(p, owner.clone(), "Engine.Actor.WorldInfo")?;
    let time = field(p, world, "Engine.WorldInfo.RealTimeSeconds")?;
    let mut body = set(p, "HbxDecalTime", cast(FLOAT_TO_STRING, time))?;
    body.append(&refresh(p, base + 3 + ready.mem_size() + body.mem_size(), raw(&[0x17]))?);
    body.append(&replay::loaded(p, base + 3 + ready.mem_size() + body.mem_size(), dynamic(p, "Car_TA", owner)?)?);
    guard(base, ready, body)
}

/// Garage previews are separate actors from the party preview returned by
/// GetPlayerCarPreviewActor. Refresh the actual locally controlled actor in
/// place, preserving its loadout and its stock tick/turntable animations.
pub(super) fn preview_tick(p: &UpkPackage, base: usize) -> R<Script> {
    let mut script = party_owner(p, base)?;
    let base = base + script.mem_size();
    let mesh = dynamic(p, "CarMeshComponentBase_TA", var(p, 0x01, "CarPreviewActor_TA.CarMesh")?)?;
    let controlled = native(0x81, &[native(0x96, &[var(p, 0x01, "CarPreviewActor_TA.ControllerId")?, int(0)])]);
    let linked = native(0x81, &[native(0x96, &[var(p, 0x01, "CarPreviewActor_TA.LinkedControllerId")?, int(0)])]);
    let local = items::choose(controlled, raw(&[0x27]), linked)?;
    let available = settings_ready(p)?;
    let inner_base = base + 3 + available.mem_size();
    let time = field(p, var(p, 0x01, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
    // A preview can tick before the controller does, so it starts the session too.
    let mut prefix = saved_keys::start(p)?;
    prefix.append(&set(p, "HbxDecalTime", cast(FLOAT_TO_STRING, time.clone()))?);
    let body_base = inner_base + prefix.mem_size();
    let ready = items::choose(flag(p, "decal-assets.enabled")?,
        items::choose(not_null(mesh.clone()), local, raw(&[0x28]))?, raw(&[0x28]))?;
    let start = body_base + 3 + ready.mem_size();
    let key = join(text("HbxDecalPreviewNext."), call(p, "Core.Object.PathName", &[raw(&[0x17])])?);
    let next = cast(STRING_TO_FLOAT, get_dynamic(p, key.clone())?);
    let due = items::choose(native(0xb1, &[time.clone(), next.clone()]), raw(&[0x27]),
        native(0xb0, &[time.clone(), native(0xaf, &[next, float(1.)])]))?;
    let mut body = set_dynamic(p, key, cast(FLOAT_TO_STRING, native(0xae, &[time, float(0.1)])))?;
    body.append(&saved_keys::track(p, raw(&[0x17]))?);
    body.append(&dispatch(p, mesh)?);
    prefix.append(&guard(body_base, ready, guard(start, due, body)?)?);
    script.append(&guard(base, available, prefix)?);
    Ok(script)
}

/// The game counts every menu car as the local player's, so party members would
/// wear your live colours. Theirs are the preview set's cars with no local owner.
fn party_owner(p: &UpkPackage, base: usize) -> R<Script> {
    let present = |value: Script| native(0xce, &[value, raw(&[0x2a])]);
    let world = field(p, var(p, 0x01, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.Game")?;
    let game = dynamic(p, "GameInfo_GFxMenu_TA", world)?;
    let set = field(p, game.clone(), "GameInfo_GFxMenu_TA.CarPreviewSet")?;
    let cars = field(p, set.clone(), "CarPreviewSet_TA.CarPreviewActors")?;
    let mesh = var(p, 0x01, "CarPreviewActor_TA.CarMesh")?;
    let conditions = [present(game), present(set), present(mesh.clone())];
    // Where each guard starts; the body sits after all of them.
    let mut starts = Vec::new();
    let mut at = base;
    for condition in &conditions {
        starts.push(at);
        at += 3 + condition.mem_size();
    }
    let mut body = Script::new();
    for index in 0..8 {
        let mut count = raw(&[0x57, 1]); count.append(&cars);
        let within = native(0x97, &[count, int(index)]);
        let mine = present(var(p, 0x01, "Engine.Actor.Owner")?);
        let mark = context(p, mesh.clone(), call(p, "CarMeshComponentBase_TA.SetIsLocalPlayer", &[mine])?, None)?;
        let listed = object_eq(&[element(index, cars.clone()), raw(&[0x17])]);
        let inner = at + 3 + within.mem_size();
        let section = guard(at, within, guard(inner, listed, mark)?)?;
        at += section.mem_size();
        body.append(&section);
    }
    for (condition, start) in conditions.into_iter().zip(starts).rev() {
        body = guard(start, condition, body)?;
    }
    Ok(body)
}

pub(super) fn refresh(p: &UpkPackage, base: usize, mesh: Script) -> R<Script> {
    let skin = field(p, mesh.clone(), "CarMeshComponentBase_TA.SkinAsset")?;
    let valid = items::choose(flag(p, "decal-assets.enabled")?, not_null(skin.clone()), raw(&[0x28]))?;
    let start = base + 3 + valid.mem_size();
    let identity = call(p, "Core.Object.PathName", &[mesh.clone()])?;
    let origin_key = join(text("HbxDecalOrigin."), identity.clone());
    let current_key = join(text("HbxDecalCurrent."), identity.clone());
    let request_key = join(text("HbxDecalRequested."), identity.clone());
    let settle_key = join(text("HbxDecalSettle."), identity.clone());
    let attempt_key = join(text("HbxDecalAttempt."), identity);
    let actual = virtual_call(p, "Caps", &[call(p, "Core.Object.PathName", &[skin.clone()])?])?;
    let query = requested(p, skin.clone(), get_dynamic(p, origin_key.clone())?)?;
    let request = get_dynamic(p, request_key.clone())?;
    // When the native loadout changes on the same mesh, forget the old origin.
    // After our own replacement retain the catalog path for subsequent edits.
    let changed = native(0xc0, &[actual.clone(), get_dynamic(p, current_key.clone())?]);
    let mut capture = set_dynamic(p, origin_key.clone(), actual.clone())?;
    capture.append(&set_dynamic(p, current_key.clone(), actual.clone())?);
    capture.append(&saved_keys::track(p, mesh.clone())?);
    let mut s = guard(start, changed, capture)?;
    s.append(&set_dynamic(p, request_key, query)?);
    let available = has_path(request.clone())?;
    // Cooked textures may finish loading after InitMaterials has built its
    // first MICs. Rebuild once on a later tick, without publishing a second
    // carrier or requiring another Apply click. Each mesh settles separately.
    let settling = native(0xcc, &[get_dynamic(p, settle_key.clone())?, request.clone()]);
    let needed = items::choose(available,
        items::choose(native(0xc0, &[virtual_call(p, "Caps", &[request.clone()])?, actual]),
            raw(&[0x27]), settling.clone())?, raw(&[0x28]))?;
    // Failed loads are retried at most once per second, including during travel.
    let now = cast(STRING_TO_FLOAT, get(p, "HbxDecalTime")?);
    let next = cast(STRING_TO_FLOAT, get_dynamic(p, attempt_key.clone())?);
    let due = items::choose(native(0xb1, &[now.clone(), next.clone()]), raw(&[0x27]),
        native(0xb0, &[now.clone(), native(0xaf, &[next, float(2.)])]))?;
    let condition = items::choose(needed, due, raw(&[0x28]))?;
    let at = start + s.mem_size();
    let mut load = set_dynamic(p, attempt_key, cast(FLOAT_TO_STRING, native(0xae, &[now, float(1.)])))?;
    let loaded = dynamic(p, "ProductAsset_Skin_TA", call(p, "Core.Object.DynamicLoadObject", &[
        // Report native loader failures instead of silently returning None.
        request.clone(), var(p, 0x20, "ProductAsset_Skin_TA")?, raw(&[0x28]),
    ])?)?;
    let loaded_valid = not_null(loaded.clone());
    let apply_base = at + 3 + condition.mem_size() + load.mem_size() + 3 + loaded_valid.mem_size();
    // A carrier can belong to a donor product. Remember the equipped target's
    // product identity BEFORE replacing SkinAsset, so subsequent edits keep
    // matching even when its original runtime object path was non-catalog.
    let path_request = get_dynamic(p, join(text("HbxLive.decal-asset."), get_dynamic(p, origin_key.clone())?))?;
    let by_product = native(0xcc, &[path_request, text("0")]);
    let product = context(p, skin.clone(), call(p, "ProductAsset_TA.GetProduct", &[])?, Some("ProductAsset_TA.GetProduct.ReturnValue"))?;
    let id = context(p, product, call(p, "Product_TA.GetID", &[])?, Some("Product_TA.GetID.ReturnValue"))?;
    let remember = set_dynamic(p, origin_key, join(text("PRODUCT_"), cast(INT_TO_STRING, id)))?;
    let mut apply = guard(apply_base, by_product, remember)?;
    apply.append(&assign(skin, loaded.clone()));
    apply.append(&set_dynamic(p, current_key, virtual_call(p, "Caps", &[request.clone()])?)?);
    apply.append(&set_dynamic(p, settle_key, items::choose(settling, text("0"), request.clone())?)?);
    // Native initialization reads the new SkinAsset's material, chassis and
    // parameter settings. Existing live paint hooks recapture the new MICs.
    apply.append(&context(p, mesh.clone(), call(p, "CarMeshComponentBase_TA.ResetMaterials", &[mesh.clone()])?, None)?);
    apply.append(&context(p, mesh.clone(), call(p, "CarMeshComponentBase_TA.InitMaterials", &[])?, None)?);
    apply.append(&context(p, mesh.clone(), call(p, "CarMeshComponentBase_TA.ApplyPaintSettings", &[])?, None)?);
    apply.append(&context(p, mesh.clone(), call(p, "CarMeshComponentBase_TA.WaitForMipLevelsToStream", &[float(5.)])?, None)?);
    apply.append(&context(p, mesh.clone(), call(p, "CarMeshComponentBase_TA.SetMeshMaterialColors", &[mesh])?, None)?);
    load.append(&guard(at + 3 + condition.mem_size() + load.mem_size(), loaded_valid, apply)?);
    s.append(&guard(at, condition, load)?);
    guard(base, valid, s)
}

/// Scale the equipped decal's own motion on this car's material. Values come from
/// the parent material, which nothing live writes to, so repeats never compound.
/// The parameter rules match `speed_patch`, which bakes a speed into the package.
/// shortcut: a few decals set these per car body and get the parent's value, read
/// ProductAsset_Skin_TA.GetSkinBodySettings if one of them looks wrong.
pub(super) fn speed(p: &UpkPackage, base: usize, material: Script) -> R<Script> {
    const STRUCTS: &str = "Engine.MaterialInstance";
    let slot = field(p, var(p, 0x01, "CarMeshComponentBase_TA.BodyAsset")?, "ProductAsset_Body_TA.SkinMaterialIndex")?;
    let ours = object_eq(&[call(p, "Engine.MeshComponent.GetMaterial", &[slot])?, material.clone()]);
    let active = items::choose(flag(p, "decal-speed.enabled")?, ours, raw(&[0x28]))?;
    let stock = dynamic(p, "Engine.MaterialInstanceConstant", field(p, material.clone(), "Engine.MaterialInstance.Parent")?)?;
    let start = base + 3 + active.mem_size();
    let scale = value(p, "decal-speed", crate::speed_patch::MIN_MULTIPLIER, crate::speed_patch::MAX_MULTIPLIER)?;
    let length = |array: &Script| { let mut s = raw(&[0x57, 1]); s.append(array); s };
    let at = |index: Script, array: &Script| { let mut s = raw(&[0x57, 0, 0]); s.append(&index).append(array); s };
    let ends = |name: &Script, tail: &str| -> R<Script> {
        Ok(native(0xcc, &[virtual_call(p, "Right", &[cast(0x57, name.clone()), int(tail.len() as i32)])?, text(tail)]))
    };

    let vectors = field(p, stock.clone(), "Engine.MaterialInstanceConstant.VectorParameterValues")?;
    let mut body = boost::repeat(p, start, "HbxDecalSpeedVector", length(&vectors), |base, index| {
        let kind = format!("{STRUCTS}.VectorParameterValue");
        let entry = at(index, &vectors);
        let name = member(p, &kind, "ParameterName", entry.clone(), false)?;
        let stock = member(p, &kind, "ParameterValue", entry, false)?;
        let panner = ends(&name, "Panner")?;
        // Leave a still Transform alone: car bodies set their own tiling through these.
        let square = |channel: &str| -> R<Script> {
            let value = member(p, "Core.Object.LinearColor", channel, stock.clone(), false)?;
            Ok(native(0xab, &[value.clone(), value]))
        };
        let moving = native(0xb1, &[native(0xae, &[square("B")?, square("A")?]), float(1e-12)]);
        let matches = items::choose(panner.clone(), raw(&[0x27]), items::choose(ends(&name, "Transform")?, moving, raw(&[0x28]))?)?;
        let channel = |channel: &str, scale: Script| -> R<Script> {
            Ok(native(0xab, &[member(p, "Core.Object.LinearColor", channel, stock.clone(), false)?, scale]))
        };
        // A Transform is tiling in R and G and speed in B and A. A Panner is all speed.
        let tiling = items::choose(panner, scale.clone(), float(1.))?;
        let scaled = call(p, "Core.Object.MakeLinearColor", &[channel("R", tiling.clone())?, channel("G", tiling)?,
            channel("B", scale.clone())?, channel("A", scale.clone())?])?;
        guard(base, matches, context(p, material.clone(),
            call(p, "Engine.MaterialInstanceConstant.SetVectorParameterValue", &[name, scaled])?, None)?)
    })?;
    let scalars = field(p, stock, "Engine.MaterialInstanceConstant.ScalarParameterValues")?;
    body.append(&boost::repeat(p, start + body.mem_size(), "HbxDecalSpeedScalar", length(&scalars), |base, index| {
        let kind = format!("{STRUCTS}.ScalarParameterValue");
        let entry = at(index, &scalars);
        let name = member(p, &kind, "ParameterName", entry.clone(), false)?;
        let scaled = native(0xab, &[member(p, &kind, "ParameterValue", entry, false)?, scale.clone()]);
        let matches = items::choose(ends(&name, "Spinner")?, raw(&[0x27]), ends(&name, "Spin")?)?;
        guard(base, matches, context(p, material.clone(),
            call(p, "Engine.MaterialInstanceConstant.SetFloatParameter", &[name, scaled])?, None)?)
    })?);
    guard(base, active, body)
}
