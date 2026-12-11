//! Keep current boost textures loaded while the nested HUD resolves img:// URLs.
use super::*;

pub(super) const IMPORTS: &[(&str, &str, &str)] = &[
    ("Engine.PlayerController", "ObjectProperty", "myHUD"),
];

fn join(a: Script, b: Script) -> Script { native(0xf8, &[a, b]) }
fn holder(p: &UpkPackage) -> R<Script> {
    let name = join(call(p, "Core.Object.PathName", &[items::engine(p)?])?, text(".HbxLiveColourReferences.HbxBoostMeterTextures"));
    dynamic(p, "Engine.ObjectReferencer", call(p, "Core.Object.FindObject", &[name, var(p, 0x20, "Engine.ObjectReferencer")?])?)
}
fn refs(p: &UpkPackage) -> R<Script> { field(p, holder(p)?, "Engine.ObjectReferencer.ReferencedObjects") }
fn length(value: Script) -> Script { raw(&[0x57, 1]).append(&value).clone() }
fn at(index: Script, array: Script) -> Script { raw(&[0x57, 0, 0]).append(&index).append(&array).clone() }
fn ensure_holder(p: &UpkPackage, base: usize) -> R<Script> {
    let mut out = items::ensure_holder(p, base)?;
    let roots = items::global_references(p)?;
    let missing = object_eq(&[holder(p)?, raw(&[0x2a])]);
    let mut create = assign(length(roots.clone()), native(0x92, &[length(roots.clone()), int(1)]));
    let outer = field(p, items::loop_state(p)?, "Core.Object.Outer")?;
    let mut object = raw(&[0x11]);
    object.append(&outer).append(&text("HbxBoostMeterTextures")).append(&int(0))
        .append(&var(p, 0x20, "Engine.ObjectReferencer")?).raw(&[0x2a]);
    create.append(&assign(at(native(0x93, &[length(roots.clone()), int(1)]), roots), object));
    create.append(&assign(length(refs(p)?), int(4)));
    out.append(&guard(base + out.mem_size(), missing, create)?);
    Ok(out)
}

pub(super) fn trigger(p: &UpkPackage, base: usize) -> R<Script> {
    let hud = dynamic(p, "GFxHUD_TA", var(p, 0x01, "Engine.PlayerController.myHUD")?)?;
    let present = native(0xce, &[hud.clone(), raw(&[0x2a])]);
    let mut body = set(p, "HbxBoostTexturePass", text("1"))?;
    body.append(&context(p, hud, call(p, "GFxHUD_TA.Tick", &[float(0.)])?, None)?);
    body.append(&set(p, "HbxBoostTexturePass", text("0"))?);
    guard(base, present, body)
}

pub(super) fn dispatch(p: &UpkPackage) -> R<Script> {
    let requested = native(0xcc, &[get(p, "HbxBoostTexturePass")?, text("1")]);
    let base = 3 + requested.mem_size();
    let ready = settings_ready(p)?;
    let mut body = poll(p, base + 3 + ready.mem_size())?;
    body = guard(base, ready, body)?;
    body.append(&ret(raw(&[0x0b])));
    guard(0, requested, body)
}

fn poll(p: &UpkPackage, base: usize) -> R<Script> {
    let mut out = ensure_holder(p, base)?;
    for (index, layer) in ["Background", "Fill", "FillTintablePortion", "Glow"].into_iter().enumerate() {
        let request = get(p, &format!("HbxLive.boost-meter.{layer}"))?;
        let slot = at(int(index as i32), refs(p)?);
        let enabled = native(0xc0, &[request.clone(), text("0")]);
        let current = call(p, "Core.Object.PathName", &[slot.clone()])?;
        let changed = items::choose(enabled, native(0xc0, &[current, request.clone()]), raw(&[0x28]))?;
        let load = dynamic(p, "Engine.Texture2D", call(p, "Core.Object.DynamicLoadObject", &[
            request, var(p, 0x20, "Engine.Texture2D")?, raw(&[0x28])])?)?;
        out.append(&guard(base + out.mem_size(), changed, assign(slot, load))?);
    }
    Ok(out)
}
