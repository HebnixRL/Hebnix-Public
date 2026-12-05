//! Refresh local car skins from immutable, uniquely named cooked packages.
use super::*;

fn join(a: Script, b: Script) -> Script { native(0xf8, &[a, b]) }
fn not_null(value: Script) -> Script { native(0xce, &[value, raw(&[0x2a])]) }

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
    for condition in &conditions { starts.push(start); start += 3 + condition.mem_size(); }
    let mut body = refresh(p, start, mesh)?;
    for (condition, at) in conditions.into_iter().zip(starts).rev() { body = guard(at, condition, body)?; }
    Ok(body)
}

fn requested(p: &UpkPackage, skin: Script, origin: Script) -> R<Script> {
    let path = get_dynamic(p, join(text("HbxLive.decal-asset."), origin))?;
    let product = context(p, skin, call(p, "ProductAsset_TA.GetProduct", &[])?, Some("ProductAsset_TA.GetProduct.ReturnValue"))?;
    let id = context(p, product.clone(), call(p, "Product_TA.GetID", &[])?, Some("Product_TA.GetID.ReturnValue"))?;
    let by_id = items::choose(not_null(product), get_dynamic(p, join(text("HbxLive.decal-asset.PRODUCT_"), cast(INT_TO_STRING, id)))?, text("0"))?;
    let present = items::choose(native(0xc0, &[path.clone(), text("0")]), native(0xc0, &[path.clone(), text("")]), raw(&[0x28]))?;
    items::choose(present, path, by_id)
}

/// Garage previews are separate actors from the party preview returned by
/// GetPlayerCarPreviewActor. Refresh the actual locally controlled actor in
/// place, preserving its loadout and its stock tick/turntable animations.
pub(super) fn preview_tick(p: &UpkPackage, base: usize) -> R<Script> {
    let mesh = dynamic(p, "CarMeshComponentBase_TA", var(p, 0x01, "CarPreviewActor_TA.CarMesh")?)?;
    let controlled = native(0x81, &[native(0x96, &[var(p, 0x01, "CarPreviewActor_TA.ControllerId")?, int(0)])]);
    let linked = native(0x81, &[native(0x96, &[var(p, 0x01, "CarPreviewActor_TA.LinkedControllerId")?, int(0)])]);
    let local = items::choose(controlled, raw(&[0x27]), linked)?;
    let ready = items::choose(settings_ready(p)?, items::choose(flag(p, "decal-assets.enabled")?,
        items::choose(not_null(mesh.clone()), local, raw(&[0x28]))?, raw(&[0x28]))?, raw(&[0x28]))?;
    let start = base + 3 + ready.mem_size();
    let key = join(text("HbxDecalPreviewNext."), call(p, "Core.Object.PathName", &[raw(&[0x17])])?);
    let time = field(p, var(p, 0x01, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
    let next = cast(STRING_TO_FLOAT, get_dynamic(p, key.clone())?);
    let due = items::choose(native(0xb1, &[time.clone(), next.clone()]), raw(&[0x27]),
        native(0xb0, &[time.clone(), native(0xaf, &[next, float(1.)])]))?;
    let mut body = set_dynamic(p, key, cast(FLOAT_TO_STRING, native(0xae, &[time, float(0.1)])))?;
    body.append(&refresh(p, start + 3 + due.mem_size() + body.mem_size(), mesh)?);
    guard(base, ready, guard(start, due, body)?)
}

pub(super) fn refresh(p: &UpkPackage, base: usize, mesh: Script) -> R<Script> {
    let skin = field(p, mesh.clone(), "CarMeshComponentBase_TA.SkinAsset")?;
    let valid = items::choose(flag(p, "decal-assets.enabled")?, not_null(skin.clone()), raw(&[0x28]))?;
    let start = base + 3 + valid.mem_size();
    let identity = call(p, "Core.Object.PathName", &[mesh.clone()])?;
    let origin_key = join(text("HbxDecalOrigin."), identity.clone());
    let current_key = join(text("HbxDecalCurrent."), identity.clone());
    let request_key = join(text("HbxDecalRequested."), identity.clone());
    let attempt_key = join(text("HbxDecalAttempt."), identity);
    let actual = virtual_call(p, "Caps", &[call(p, "Core.Object.PathName", &[skin.clone()])?])?;
    let query = requested(p, skin.clone(), get_dynamic(p, origin_key.clone())?)?;
    let request = get_dynamic(p, request_key.clone())?;
    // When the native loadout changes on the same mesh, forget the old origin.
    // After our own replacement retain the catalog path for subsequent edits.
    let changed = native(0xc0, &[actual.clone(), get_dynamic(p, current_key.clone())?]);
    let mut capture = set_dynamic(p, origin_key.clone(), actual.clone())?;
    capture.append(&set_dynamic(p, current_key.clone(), actual.clone())?);
    capture.append(&native(0xe7, &[join(text("HEBNIX_DECAL_SEEN: "), actual.clone()), raw(&[0x48]), raw(&[0x48])]));
    let mut s = guard(start, changed, capture)?;
    s.append(&set_dynamic(p, request_key, query)?);
    let available = native(0xc0, &[request.clone(), text("0")]);
    let needed = items::choose(available,
        native(0xc0, &[virtual_call(p, "Caps", &[request.clone()])?, actual]), raw(&[0x28]))?;
    // Failed loads are retried at most once per second, including during travel.
    let now = field(p, var(p, 0x01, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
    let next = cast(STRING_TO_FLOAT, get_dynamic(p, attempt_key.clone())?);
    let due = items::choose(native(0xb1, &[now.clone(), next.clone()]), raw(&[0x27]),
        native(0xb0, &[now.clone(), native(0xaf, &[next, float(2.)])]))?;
    let condition = items::choose(needed, due, raw(&[0x28]))?;
    let at = start + s.mem_size();
    let mut load = set_dynamic(p, attempt_key, cast(FLOAT_TO_STRING, native(0xae, &[now, float(1.)])))?;
    let loaded = dynamic(p, "ProductAsset_Skin_TA", call(p, "Core.Object.DynamicLoadObject", &[
        request.clone(), var(p, 0x20, "ProductAsset_Skin_TA")?, raw(&[0x27]),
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
    // Native initialization reads the new SkinAsset's material, chassis and
    // parameter settings. Existing live paint hooks recapture the new MICs.
    apply.append(&context(p, mesh.clone(), call(p, "CarMeshComponentBase_TA.ResetMaterials", &[mesh.clone()])?, None)?);
    apply.append(&context(p, mesh.clone(), call(p, "CarMeshComponentBase_TA.InitMaterials", &[])?, None)?);
    apply.append(&context(p, mesh.clone(), call(p, "CarMeshComponentBase_TA.ApplyPaintSettings", &[])?, None)?);
    apply.append(&context(p, mesh.clone(), call(p, "CarMeshComponentBase_TA.WaitForMipLevelsToStream", &[float(5.)])?, None)?);
    apply.append(&context(p, mesh.clone(), call(p, "CarMeshComponentBase_TA.SetMeshMaterialColors", &[mesh])?, None)?);
    apply.append(&native(0xe7, &[join(text("HEBNIX_DECAL_REFRESH: "), request), raw(&[0x48]), raw(&[0x48])]));
    load.append(&guard(at + 3 + condition.mem_size() + load.mem_size(), loaded_valid, apply)?);
    s.append(&guard(at, condition, load)?);
    guard(base, valid, s)
}

#[cfg(test)]
#[test]
#[ignore = "requires HEBNIX_UPK_TEST_SOURCE; assembles hooks in memory only"]
fn live_decal_hooks_validate_for_menu_match_and_nonzero_offsets() {
    let mut p = UpkPackage::load(std::path::Path::new(&std::env::var("HEBNIX_UPK_TEST_SOURCE").unwrap())).unwrap();
    prepare_names(&mut p, &mut Ledger::default()).unwrap();
    prepare_imports(&mut p).unwrap();
    // generate initializes the same reference cache used during installation.
    let generated = generate(&p).unwrap();
    for path in [TARGETS[0], TARGETS[1], TARGETS[2], "CarPreviewActor_TA.Tick"] {
        let payload = &generated.iter().find(|(name, _)| name == path).unwrap().1;
        let script = Script::of_function(payload).unwrap();
        validate(&script, 0).unwrap();
        assert!(script.mem_size() < u16::MAX as usize);
        if path != TARGETS[0] {
            for called in ["Core.Object.DynamicLoadObject", "CarMeshComponentBase_TA.ResetMaterials", "CarMeshComponentBase_TA.InitMaterials", "CarMeshComponentBase_TA.ApplyPaintSettings", "CarMeshComponentBase_TA.WaitForMipLevelsToStream"] {
                let index = obj(&p, called).unwrap();
                assert!(script.bytes().windows(4).any(|bytes| bytes == index.to_le_bytes()), "{path} missing {called}");
            }
            assert!(script.bytes().windows(b"HEBNIX_DECAL_REFRESH: ".len()).any(|b| b == b"HEBNIX_DECAL_REFRESH: "));
        }
    }
    for base in [0, 512, 4096] {
        validate(&refresh(&p, base, raw(&[0x17])).unwrap(), base).unwrap();
        validate(&preview_tick(&p, base).unwrap(), base).unwrap();
        validate(&garage(&p, base).unwrap(), base).unwrap();
    }
    let menu = Script::of_function(&generated.iter().find(|(name, _)| name == TARGETS[2]).unwrap().1).unwrap();
    for called in ["GFxData_Garage_TA.PreviewActor", "ProjectX.GFxEngine_X.FindShell", "Product_TA.GetID"] {
        let id = obj(&p, called).unwrap();
        assert!(menu.bytes().windows(4).any(|b| b == id.to_le_bytes()), "menu tick missing {called}");
    }
}
