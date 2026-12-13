//! Keep current boost textures loaded while the nested HUD resolves img:// URLs.
use super::*;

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

const PREFIX: &str = "HbxBoostLoad.";

/// GetKeyForAction is near UE3's 16-bit branch limit, so it only forwards
/// `HbxBoostLoad.<texture path>` to the Contains hook and echoes the path back
/// when that texture is loaded and retained.
pub(super) fn load_bridge(p: &UpkPackage, base: usize, action: Script) -> R<Script> {
    let requested = native(0xcc, &[virtual_call(p, "Left", &[action.clone(), int(PREFIX.len() as i32)])?, text(PREFIX)]);
    let loaded = context(p, saved(p)?, call(p, "UISavedValues_TA.Contains", &[cast(0x60, action.clone())])?,
        Some("UISavedValues_TA.Contains.ReturnValue"))?;
    let path = virtual_call(p, "Mid", &[action, int(PREFIX.len() as i32)])?;
    guard(base, requested, ret(items::choose(loaded, path, text(""))?))
}

/// Contains prefix: invoked by the HUD only when it needs an image for a new
/// selection. Only stock boost-meter texture names are loaded, each into its
/// own GC-rooted slot so a new selection releases the previous texture.
pub(super) fn dispatch(p: &UpkPackage, base: usize) -> R<Script> {
    let key = cast(0x57, var(p, 0x2b, "UISavedValues_TA.Contains.Key")?);
    let requested = native(0xcc, &[virtual_call(p, "Left", &[key.clone(), int(PREFIX.len() as i32)])?, text(PREFIX)]);
    let start = base + 3 + requested.mem_size();
    let path = virtual_call(p, "Mid", &[key.clone(), int(PREFIX.len() as i32)])?;
    let mut body = ensure_holder(p, start)?;
    for (index, layer) in ["Background", "Fill", "FillTintablePortion", "Glow"].into_iter().enumerate() {
        let suffix = format!(".BoostMeter_{layer}");
        let matches = native(0xcc, &[virtual_call(p, "Right", &[key.clone(), int(suffix.len() as i32)])?, text(&suffix)]);
        let slot = at(int(index as i32), refs(p)?);
        let load = call(p, "Core.Object.DynamicLoadObject", &[path.clone(), var(p, 0x20, "Engine.Texture2D")?, raw(&[0x28])])?;
        let mut store = assign(slot.clone(), dynamic(p, "Engine.Texture2D", load)?);
        store.append(&ret(native(0xce, &[slot, raw(&[0x2a])])));
        body.append(&guard(start + body.mem_size(), matches, store)?);
    }
    body.append(&ret(raw(&[0x28])));
    guard(base, requested, body)
}
