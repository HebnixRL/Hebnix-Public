//! Preserve registered owning-client objects across native inventory refreshes.
use super::*;

pub(super) fn count(array: Script) -> Script { let mut s = raw(&[0x57, 1]); s.append(&array); s }
pub(super) fn at(index: Script, array: Script) -> Script { let mut s = raw(&[0x57, 0, 0]); s.append(&index).append(&array); s }
fn cache(p: &UpkPackage) -> R<Script> { field(p, dynamic(p, "Engine.ObjectReferencer", slot(p, 5)?)?, "Engine.ObjectReferencer.ReferencedObjects") }
fn frame(p: &UpkPackage) -> R<Script> { field(p, dynamic(p, "ProductPaint_TA", slot(p, 6)?)?, "ProductPaint_TA.Label") }
fn products(p: &UpkPackage) -> R<Script> { field(p, save_data(p)?, "SaveData_TA.OnlineProducts") }
fn instance(p: &UpkPackage, product: Script) -> R<Script> { field(p, product, "OnlineProduct_TA.InstanceID") }
fn listed(p: &UpkPackage, product: Script) -> R<Script> { listed_id(p, instance(p, product)?) }
pub(super) fn listed_id(p: &UpkPackage, id: Script) -> R<Script> {
    let id = static_call(p, "InstanceIDUtils_TA", call(p, "InstanceIDUtils_TA.ToHexString", &[id])?, Some("InstanceIDUtils_TA.ToHexString.ReturnValue"))?;
    let id = virtual_call(p, "Caps", &[id])?;
    let line = native(0xf8, &[native(0xf8, &[text("\n"), id]), text("\n")]);
    Ok(native(0x97, &[virtual_call(p, "InStr", &[frame(p)?, line])?, int(-1)]))
}
fn push(array: Script, value: Script) -> Script {
    let size = count(array.clone());
    let mut s = assign(size.clone(), native(0x92, &[size.clone(), int(1)]));
    s.append(&assign(at(native(0x93, &[size, int(1)]), array), value)); s
}
pub(super) fn read(p: &UpkPackage, path: &std::path::Path) -> R<Script> {
    let mut s = assign(frame(p)?, text(""));
    s.append(&static_call(p, "Core.FileSystem", virtual_call(p, "LoadFileToString", &[path_text(path), frame(p)?])?, None)?);
    Ok(s)
}
pub(super) fn valid(p: &UpkPackage, prefix: Script) -> R<Script> {
    let matches = native(0xcc, &[virtual_call(p, "Left", &[frame(p)?, native(0xef, &[prefix.clone()])])?, prefix]);
    items::choose(native(0x96, &[native(0xef, &[frame(p)?]), int(1_048_576)]), matches, raw(&[0x28]))
}

pub(super) fn header(p: &UpkPackage) -> R<Script> {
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

/// Prefix for PRI_TA.ValidateReplicatedLoadout. An online server replaces spawned
/// items with stock ones, and the stock function only puts the owner's items back
/// while ProductsConfig prohibits them, which is a rule Hebnix adds per item and a
/// config refresh drops. Put back every equipped retained instance from the preset
/// itself. Uses the stock function's own locals, which it assigns again before use,
/// and its loop bound: a playlist that forces a loadout empties the online products.
pub(in super::super) fn replicated_prefix(p: &UpkPackage, directory: &std::path::Path) -> R<Script> {
    const FUNCTION: &str = "PRI_TA.ValidateReplicatedLoadout";
    let local = |name: &str| var(p, 0x2b, &format!("{FUNCTION}.{name}"));
    let (team, index, set, product) = (local("TeamIndex")?, local("ProductIndex")?, local("EquippedLoadoutSet")?, local("OnlineProduct")?);
    let of_team = |array: Script| { let mut s = raw(&[0x1a]); s.append(&team).append(&array); s };
    let shown = |write: bool| -> R<Script> {
        let loadouts = member(p, "PRI_TA.ClientLoadoutDatas", "Loadouts", var(p, 0x01, "PRI_TA.ClientLoadouts")?, false)?;
        member(p, "_Types_TA.ClientLoadoutData", "Products", of_team(loadouts), write)
    };
    let shown_online = |write: bool| -> R<Script> {
        let loadouts = member(p, "PRI_TA.ClientLoadoutOnlineDatas", "Loadouts", var(p, 0x01, "PRI_TA.ClientLoadoutsOnline")?, false)?;
        member(p, "_Types_TA.ClientLoadoutOnlineData", "Products", of_team(loadouts), write)
    };
    let loadout = of_team(field(p, set.clone(), "LoadoutSet_TA.Loadouts")?);
    let instances = field(p, loadout.clone(), "Loadout_TA.OnlineProducts128")?;
    let equipped = field(p, loadout.clone(), "Loadout_TA.Products")?;
    let ready = vec![settings_ready(p)?, nonnull(root(p)?), native(0x97, &[count(references(p)?), int(6)]), nonnull(slot(p, 6)?),
        native(0x96, &[team.clone(), int(2)]),
        // Only the primary player's items are retained, not a splitscreen guest's.
        nonnull(var(p, 0x01, "Engine.Actor.Owner")?),
        object_eq(&[var(p, 0x01, "Engine.Actor.Owner")?, field(p, primary(p)?, "Engine.Player.Actor")?]),
        nonnull(field(p, primary(p)?, "ProjectX.LocalPlayer_X.OnlinePlayer")?), nonnull(save_data(p)?),
        nonnull(loadouts::presets(p)?)];
    guarded(0, ready, |base| {
        let prefix = header(p)?;
        let mut s = read(p, &directory.join("retained.ini"))?;
        s.append(&assign(set.clone(), field(p, loadouts::presets(p)?, "ProfileLoadoutSave_TA.EquippedLoadoutSet")?));
        s.append(&guarded(base + s.mem_size(), vec![valid(p, prefix)?, nonnull(set), nonnull(loadout)], |base| {
            let mut code = assign(index.clone(), int(0));
            let start = base + code.mem_size();
            let more = native(0x96, &[index.clone(), count(shown_online(false)?)]);
            let id = at(index.clone(), instances.clone());
            let conditions = vec![native(0x96, &[index.clone(), count(instances)]), native(0x96, &[index.clone(), count(equipped.clone())]),
                native(0x96, &[index.clone(), count(shown(false)?)]), listed_id(p, id.clone())?,
                native(0x97, &[at(index.clone(), equipped.clone()), int(0)])];
            let mut body = guarded(start + 3 + more.mem_size(), conditions, |base| {
                let mut put = assign(at(index.clone(), shown(true)?), at(index.clone(), equipped));
                put.append(&assign(product.clone(), context(p, save_data(p)?, call(p, "SaveData_TA.GetOnlineProduct", &[id])?,
                    Some("SaveData_TA.GetOnlineProduct.ReturnValue"))?));
                // Also when the product already matches: the paint replicates on its own.
                let attributes = member(p, "_Types_TA.ClientLoadoutOnlineProduct", "Attributes", at(index.clone(), shown_online(true)?), false)?;
                let paint = assign(attributes, context(p, product.clone(), call(p, "OnlineProduct_TA.GetAttributes", &[])?,
                    Some("OnlineProduct_TA.GetAttributes.ReturnValue"))?);
                put.append(&guard(base + put.mem_size(), nonnull(product), paint)?);
                Ok(put)
            })?;
            body.append(&assign(index.clone(), native(0x92, &[index, int(1)])));
            body.raw(&[0x06]).raw(&u16::try_from(start).map_err(|_| "Replicated loadout loop overflow")?.to_le_bytes());
            code.append(&guard(start, more, body)?);
            Ok(code)
        })?);
        Ok(s)
    })
}

/// Prefix for Loadout_TA.Validate. After a restart, spawned items reach the
/// inventory only once Hebnix redelivers them, and a cloud-save or product
/// sync can drop them again before that. Stock validation then replaces every
/// equipped instance it cannot find with the slot default and saves it. While
/// this loadout equips a retained instance the inventory does not hold yet,
/// leave the loadout as it is; the next validation after delivery runs normally.
pub(in super::super) fn validate_prefix(p: &UpkPackage, directory: &std::path::Path) -> R<Script> {
    guarded(0, vec![settings_ready(p)?, nonnull(root(p)?), native(0x97, &[count(references(p)?), int(6)]), nonnull(slot(p, 6)?)], |base| {
        let online = field(p, primary(p)?, "ProjectX.LocalPlayer_X.OnlinePlayer")?;
        let profile = var(p, 0x01, "Loadout_TA.Profile")?;
        let saved = field(p, profile.clone(), "Profile_TA.SaveData")?;
        let set = field(p, saved.clone(), "SaveData_TA.OnlineProductSet")?;
        guarded(base, vec![nonnull(online), nonnull(profile), nonnull(saved), nonnull(set.clone())], |base| {
            let prefix = header(p)?;
            let mut s = read(p, &directory.join("retained.ini"))?;
            s.append(&guarded(base + s.mem_size(), vec![valid(p, prefix)?], |base| {
                let equipped = var(p, 0x01, "Loadout_TA.OnlineProducts128")?;
                let mut code = boost::repeat(p, base, "inventory.validate", count(equipped.clone()), |base, index| {
                    let id = at(index, equipped.clone());
                    let found = context(p, set.clone(), call(p, "IdenticalProductCache_TA.FindProduct", &[id.clone()])?, Some("IdenticalProductCache_TA.FindProduct.ReturnValue"))?;
                    guarded(base, vec![listed_id(p, id)?, native(0xcf, &[found, raw(&[0x2a])])], |_| Ok(ret(raw(&[0x0b]))))
                })?;
                // Paint finishes are equipped by product ID in TeamPaint, which
                // StaticValidate resets when the product is not owned yet.
                for name in ["TeamFinishID", "CustomFinishID"] {
                    let product = member(p, "_Types_TA.LoadoutTeamPaint", name, var(p, 0x01, "Loadout_TA.TeamPaint")?, false)?;
                    let owned = context(p, set.clone(), call(p, "IdenticalProductCache_TA.HasProductWithID", &[product.clone()])?,
                        Some("IdenticalProductCache_TA.HasProductWithID.ReturnValue"))?;
                    let line = native(0xf8, &[native(0xf8, &[text("\nP:"), cast(INT_TO_STRING, product.clone())]), text("\n")]);
                    let conditions = vec![native(0x97, &[product, int(0)]),
                        native(0x97, &[virtual_call(p, "InStr", &[frame(p)?, line])?, int(-1)]), native(0x81, &[owned])];
                    code.append(&guarded(base + code.mem_size(), conditions, |_| Ok(ret(raw(&[0x0b]))))?);
                }
                Ok(code)
            })?);
            Ok(s)
        })
    })
}
