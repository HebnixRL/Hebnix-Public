//! Preserve registered owning-client objects across native inventory refreshes.
use super::*;

fn count(array: Script) -> Script { let mut s = raw(&[0x57, 1]); s.append(&array); s }
fn at(index: Script, array: Script) -> Script { let mut s = raw(&[0x57, 0, 0]); s.append(&index).append(&array); s }
fn cache(p: &UpkPackage) -> R<Script> { field(p, dynamic(p, "Engine.ObjectReferencer", slot(p, 5)?)?, "Engine.ObjectReferencer.ReferencedObjects") }
fn frame(p: &UpkPackage) -> R<Script> { field(p, dynamic(p, "ProductPaint_TA", slot(p, 6)?)?, "ProductPaint_TA.Label") }
fn products(p: &UpkPackage) -> R<Script> { field(p, save_data(p)?, "SaveData_TA.OnlineProducts") }
fn instance(p: &UpkPackage, product: Script) -> R<Script> { field(p, product, "OnlineProduct_TA.InstanceID") }
fn listed(p: &UpkPackage, product: Script) -> R<Script> {
    let id = static_call(p, "InstanceIDUtils_TA", call(p, "InstanceIDUtils_TA.ToHexString", &[instance(p, product)?])?, Some("InstanceIDUtils_TA.ToHexString.ReturnValue"))?;
    let id = virtual_call(p, "Caps", &[id])?;
    let line = native(0xf8, &[native(0xf8, &[text("\n"), id]), text("\n")]);
    Ok(native(0x97, &[virtual_call(p, "InStr", &[frame(p)?, line])?, int(-1)]))
}
fn push(array: Script, value: Script) -> Script {
    let size = count(array.clone());
    let mut s = assign(size.clone(), native(0x92, &[size.clone(), int(1)]));
    s.append(&assign(at(native(0x93, &[size, int(1)]), array), value)); s
}
fn read(p: &UpkPackage, path: &std::path::Path) -> R<Script> {
    let mut s = assign(frame(p)?, text(""));
    s.append(&static_call(p, "Core.FileSystem", virtual_call(p, "LoadFileToString", &[path_text(path), frame(p)?])?, None)?);
    Ok(s)
}
fn valid(p: &UpkPackage, prefix: Script) -> R<Script> {
    let matches = native(0xcc, &[virtual_call(p, "Left", &[frame(p)?, native(0xef, &[prefix.clone()])])?, prefix]);
    items::choose(native(0x96, &[native(0xef, &[frame(p)?]), int(1_048_576)]), matches, raw(&[0x28]))
}

fn header(p: &UpkPackage) -> R<Script> {
    let online = field(p, primary(p)?, "ProjectX.LocalPlayer_X.OnlinePlayer")?;
    let scope = static_call(p, "ProjectX.Online_X", virtual_call(p, "UniqueNetIdToString", &[field(p, online, "ProjectX.OnlinePlayer_X.PlayerID")?])?, Some("PlayerVanity_TA.PlayerName"))?;
    Ok(native(0xf8, &[native(0xf8, &[native(0xf8, &[text("HBXR1\n"), items::control_session(p)?]), text("\n")]), native(0xf8, &[scope, text("\n")])]))
}

pub(super) fn capture(p: &UpkPackage, base: usize, directory: &std::path::Path) -> R<Script> {
    let prefix = header(p)?;
    let mut s = read(p, &directory.join("retained.ini"))?;
    // A replay may deliver an already-acknowledged registry entry, leaving the
    // registry file unchanged. Refresh the object cache after that task too.
    let signature = native(0xf8, &[frame(p)?, get(p, "HbxInventorySaving")?]);
    let at_base = base + s.mem_size();
    let conditions = vec![valid(p, prefix)?, native(0xc0, &[get(p, "HbxRetainedCapture")?, signature.clone()])];
    s.append(&guarded(at_base, conditions, |base| {
        let mut body = assign(count(cache(p)?), int(0));
        body.append(&boost::repeat(p, base + body.mem_size(), "inventory.capture", count(products(p)?), |base, index| {
            let product = at(index, products(p)?);
            guarded(base, vec![nonnull(product.clone()), listed(p, product.clone())?], |_| Ok(push(cache(p)?, product)))
        })?);
        body.append(&set(p, "HbxRetainedCapture", signature)?);
        Ok(body)
    })?);
    Ok(s)
}

pub(in super::super) fn loadout_prefix(p: &UpkPackage, directory: &std::path::Path) -> R<Script> {
    guarded(0, vec![settings_ready(p)?, nonnull(root(p)?), native(0x97, &[count(references(p)?), int(6)]), nonnull(save_data(p)?),
        native(0xcf, &[raw(&[0x17]), save_data(p)?]), nonnull(slot(p, 5)?), nonnull(slot(p, 6)?)], |base| {
        let online = field(p, primary(p)?, "ProjectX.LocalPlayer_X.OnlinePlayer")?;
        guarded(base, vec![nonnull(online.clone())], |base| {
            let prefix = header(p)?;
            let mut s = read(p, &directory.join("retained.ini"))?;
            s.append(&guarded(base + s.mem_size(), vec![valid(p, prefix)?], |base| {
                let mut body = boost::repeat(p, base, "inventory.restore", count(cache(p)?), |base, index| {
                    let product = dynamic(p, "OnlineProduct_TA", at(index, cache(p)?))?;
                    guarded(base, vec![nonnull(product.clone()), listed(p, product.clone())?], |base| {
                        let set = field(p, save_data(p)?, "SaveData_TA.OnlineProductSet")?;
                        let found = context(p, set.clone(), call(p, "IdenticalProductCache_TA.FindProduct", &[instance(p, product.clone())?])?, Some("IdenticalProductCache_TA.FindProduct.ReturnValue"))?;
                        let mut restore = push(products(p)?, product.clone());
                        // Publish each restored instance immediately so even a
                        // duplicate cached reference cannot append it twice.
                        restore.append(&context(p, set, call(p, "IdenticalProductCache_TA.Add", &[product])?, None)?);
                        guard(base, native(0xcf, &[found, raw(&[0x2a])]), restore)
                    })
                })?;
                let set = field(p, save_data(p)?, "SaveData_TA.OnlineProductSet")?;
                body.append(&context(p, set, call(p, "IdenticalProductCache_TA.Set", &[products(p)?])?, None)?);
                let transactions = field(p, save_data(p)?, "SaveData_TA.ProductTransactions")?;
                body.append(&context(p, transactions, call(p, "ProductTransactions_TA.SetOnlineProducts", &[products(p)?])?, None)?);
                Ok(body)
            })?);
            Ok(s)
        })
    })
}

#[cfg(test)]
#[test]
#[ignore = "requires HEBNIX_UPK_TEST_SOURCE; builds hooks in memory without changing the game"]
fn native_retention_keeps_stock_validation_and_checks_exact_instances() {
    let mut p = UpkPackage::load(std::path::Path::new(&std::env::var("HEBNIX_UPK_TEST_SOURCE").unwrap())).unwrap();
    prepare_names(&mut p, &mut crate::patcher::slot_ledger::Ledger::default()).unwrap();
    prepare_imports(&mut p).unwrap();
    let path = "SaveData_TA.ValidateLoadouts";
    let export = &p.exports[obj(&p, path).unwrap() as usize - 1];
    let original = Script::of_function(&p.image[export.serial_offset..export.serial_offset + export.serial_size]).unwrap();
    assert!(checked_jumps(&original, 0).unwrap().is_empty());
    let prefix = loadout_prefix(&p, std::path::Path::new(r"C:\fixture\inventory")).unwrap();
    validate(&prefix, 0).unwrap();
    let patched = prefix_original(&p, path, prefix.clone()).unwrap();
    let code = Script::of_function(&patched).unwrap();
    validate(&code, 0).unwrap();
    assert!(code.bytes().ends_with(original.bytes()));
    for path in ["LocalPlayer_TA.GetSaveData", "ProjectX.OnlinePlayer_X.PlayerID", "InstanceIDUtils_TA.ToHexString", "IdenticalProductCache_TA.FindProduct", "IdenticalProductCache_TA.Set", "ProductTransactions_TA.SetOnlineProducts"] {
        let index = obj(&p, path).unwrap();
        assert!(prefix.bytes().windows(4).any(|b| b == index.to_le_bytes()), "Missing retention dependency {path}");
    }
    assert!(prefix.bytes().windows(6).any(|b| b == b"HBXR1\n"));
    let filename: Vec<u8> = "retained.ini".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert!(prefix.bytes().windows(filename.len()).any(|b| b == filename));
}
