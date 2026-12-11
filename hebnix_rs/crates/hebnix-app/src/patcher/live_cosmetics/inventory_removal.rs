//! A separate, idempotent command for removing one exact local inventory instance.
use super::*;

pub(super) fn body(p: &UpkPackage, base: usize, directory: &std::path::Path, delivery_prefix: Script) -> R<Script> {
    let prefix = native(0xf8, &[text("HBXD1\n"), virtual_call(p, "Mid", &[delivery_prefix, int(6)])?]);
    let output = var(p, 0x2b, "GFxShell_TA.GetKeyForAction.ReturnValue")?;
    // The Shell dispatcher has a 16-bit branch address space. Materialize
    // shared parsing expressions once instead of expanding the owner path at
    // every field access.
    let mut s = set(p, "HbxInventoryRemovePrefix", prefix)?;
    let prefix = get(p, "HbxInventoryRemovePrefix")?;
    s.append(&assign(output.clone(), text("")));
    s.append(&static_call(p, "Core.FileSystem", virtual_call(p, "LoadFileToString", &[path_text(&directory.join("remove.ini")), output.clone()])?, None)?);
    let remainder = virtual_call(p, "Mid", &[output.clone(), native(0xef, &[prefix.clone()]), int(512)])?;
    // Mid past the end logs a warning, and remove.ini is usually absent: that
    // wrote a log line on the game thread every poll.
    let has_tail = native(0x97, &[native(0xef, &[output.clone()]), native(0xef, &[prefix.clone()])]);
    s.append(&set(p, "HbxInventoryRemoveTail", text(""))?);
    s.append(&guard(base + s.mem_size(), has_tail, set(p, "HbxInventoryRemoveTail", remainder)?)?);
    let remainder = get(p, "HbxInventoryRemoveTail")?;
    let conditions = vec![native(0x96, &[native(0xef, &[output.clone()]), int(513)]),
        native(0xcc, &[virtual_call(p, "Left", &[output.clone(), native(0xef, &[prefix.clone()])])?, prefix]),
        native(0x9a, &[native(0xef, &[remainder.clone()]), int(66)]),
        native(0x9a, &[virtual_call(p, "InStr", &[remainder.clone(), text("\n")])?, int(32)]),
        native(0xcc, &[virtual_call(p, "Mid", &[remainder.clone(), int(65), int(1)])?, text("\n")])];
    s.append(&guarded(base + s.mem_size(), conditions, |base| {
        let id = virtual_call(p, "Mid", &[remainder, int(33), int(32)])?;
        let mut code = set(p, "HbxInventoryRemoveId", id)?;
        let instance = static_call(p, "InstanceIDUtils_TA", call(p, "InstanceIDUtils_TA.FromHexString", &[get(p, "HbxInventoryRemoveId")?])?, Some("InstanceIDUtils_TA.FromHexString.ReturnValue"))?;
        let valid = static_call(p, "InstanceIDUtils_TA", call(p, "InstanceIDUtils_TA.IsValid", &[instance.clone()])?, Some("InstanceIDUtils_TA.IsValid.ReturnValue"))?;
        let hex = static_call(p, "InstanceIDUtils_TA", call(p, "InstanceIDUtils_TA.ToHexString", &[instance.clone()])?, Some("InstanceIDUtils_TA.ToHexString.ReturnValue"))?;
        let exact = native(0xcc, &[virtual_call(p, "Caps", &[hex])?, virtual_call(p, "Caps", &[get(p, "HbxInventoryRemoveId")?])?]);
        let valid = items::choose(valid, exact, raw(&[0x28]))?;
        let fresh = native(0xc0, &[get(p, "HbxInventoryRemoveIssued")?, output.clone()]);
        let mut remove = set(p, "HbxInventoryRemoveResult", text("ERROR\n"))?;
        let mut operation = context(p, save_data(p)?, call(p, "SaveData_TA.RemoveOnlineProductId", &[instance.clone()])?, None)?;
        let cache = field(p, save_data(p)?, "SaveData_TA.OnlineProductSet")?;
        let found = context(p, cache, call(p, "IdenticalProductCache_TA.FindProduct", &[instance])?, Some("IdenticalProductCache_TA.FindProduct.ReturnValue"))?;
        let removed = native(0xcf, &[found, raw(&[0x2a])]);
        let mut persist = raw(&[0x14]);
        persist.append(&bool_field(p, field(p, save_data(p)?, "SaveData_TA.SaveManager")?, "SaveGameManager_TA.bDirty")?).raw(&[0x27]);
        persist.append(&context(p, save_data(p)?, call(p, "SaveData_TA.Save", &[])?, None)?);
        persist.append(&set(p, "HbxInventoryRemoveResult", text("OK\n"))?);
        operation.append(&guard(base + code.mem_size() + 3 + fresh.mem_size() + remove.mem_size() + 3 + valid.mem_size() + operation.mem_size(), removed, persist)?);
        remove.append(&guard(base + code.mem_size() + 3 + fresh.mem_size() + remove.mem_size(), valid, operation)?);
        remove.append(&set(p, "HbxInventoryRemoveIssued", output.clone())?);
        code.append(&guard(base + code.mem_size(), fresh, remove)?);
        code.append(&save(p, &directory.join("remove-ack.ini"), native(0xf8, &[output, get(p, "HbxInventoryRemoveResult")?]))?);
        Ok(code)
    })?);
    Ok(s)
}
