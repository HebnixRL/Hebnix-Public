//! Server picks: the owned item other players see in place of a spawned one, one per slot.
//! The garage movie (assets/garage-menu) sets a pick and marks the picked item.
use super::{*, retained::{at, count, header, listed_id, read, valid}};

/// EquipAction the garage movie passes to pick an item instead of equipping it.
pub(in super::super) const PICK: i32 = 99;
/// Saved values, with the slot appended: the picked item's hash, which the movie compares,
/// and the instance ID, or the product ID of a stock item, which has no instance. The save cleanup removes every "Hbx" key, so these start differently.
pub(in super::super) const HASH: &str = "HebnixPick.";
const ITEM: &str = "HebnixPickItem.";
/// Saved value: "1" once the notice about server picks has been shown.
const EXPLAINED: &str = "HebnixPickExplained";
/// Decal, wheels, boost, antenna, topper, trail and goal explosion.
const SLOTS: [i32; 7] = [1, 2, 3, 4, 5, 14, 15];

fn key(name: &str, slot: Script) -> Script { native(0xf8, &[text(name), cast(INT_TO_STRING, slot)]) }
fn hash_utils(p: &UpkPackage, function: &str, args: &[Script]) -> R<Script> {
    let path = format!("InstanceIDUtils_TA.{function}");
    static_call(p, "InstanceIDUtils_TA", call(p, &path, args)?, Some(&format!("{path}.ReturnValue")))
}
/// The registry of spawned items can be read: what every spawned-item check needs first.
fn registry(p: &UpkPackage) -> R<Vec<Script>> {
    Ok(vec![settings_ready(p)?, nonnull(root(p)?), native(0x97, &[count(references(p)?), int(6)]), nonnull(slot(p, 6)?),
        nonnull(field(p, primary(p)?, "ProjectX.LocalPlayer_X.OnlinePlayer")?)])
}

/// The game's own corner popup, as chat_test.rs makes it.
fn popup(p: &UpkPackage, title: Script, body: &str) -> R<Script> {
    let player = dynamic(p, "OnlinePlayer_TA", field(p, primary(p)?, "ProjectX.LocalPlayer_X.OnlinePlayer")?)?;
    let mut target = player;
    for (function, arg) in [("OnlinePlayer_TA.GetNotificationManager", None), ("NotificationManager_TA.PopUpOnlyNotification", Some(raw(&[0x48]))),
        ("Notification_TA.SetTitle", Some(title)), ("Notification_TA.SetBody", Some(text(body)))] {
        target = context(p, target, call(p, function, arg.as_slice())?, Some(&format!("{function}.ReturnValue")))?;
    }
    Ok(target)
}

/// The centred notice with the game's own OK button, as chat_test.rs makes it.
fn notice(p: &UpkPackage, title: &str, body: &str) -> R<Script> {
    let mut target = dynamic(p, "GFxShell_TA", var(p, 0x01, "ProjectX.GFxDataRow_X.Shell")?)?;
    let omitted = || raw(&[0x48]);
    for (function, args) in [("GFxShell_TA.CreateModal", vec![omitted()]), ("ProjectX.GFxModal_X.SetTitle", vec![text(title)]),
        ("ProjectX.GFxModal_X.SetBody", vec![text(body)]), ("ProjectX.GFxModal_X.AddButton", vec![omitted(), omitted()])] {
        target = context(p, target, call(p, function, &args)?, Some(&format!("{function}.ReturnValue")))?;
    }
    Ok(target)
}

/// Prefix of GFxData_Garage_TA.EquipProduct: with the movie's own action, set the slot's
/// pick, or clear it when the same item is picked again, and equip nothing. The first
/// spawned item equipped without a pick explains what picks are.
pub(in super::super) fn equip_prefix(p: &UpkPackage, directory: &std::path::Path) -> R<Script> {
    const FUNCTION: &str = "GFxData_Garage_TA.EquipProduct";
    let local = |name: &str| var(p, 0x2b, &format!("{FUNCTION}.{name}"));
    let (slot, source, product) = (local("SlotIndex")?, local("ProductSource")?, local("Product")?);
    let hash = cast(INT_TO_STRING, member(p, "Core._Types_Core.ProductHashID", "Id", local("HashID")?, false)?);
    let part = |name: &str| member(p, "ProductHash_TA.ProductHashSource", name, source.clone(), false);
    // The stock function gives this one a value of its own before reading it.
    let mut spawned = raw(&[0x2d]); spawned.append(&local("bBodySlot")?);
    let set_spawned = |value: u8| { let mut s = raw(&[0x14]); s.append(&spawned).raw(&[value]); s };
    let done = || ret(raw(&[0x0b]));
    let find_source = assign(source.clone(), static_call(p, "ProductHash_TA", call(p, "ProductHash_TA.GetProductSourceFromHashID",
        &[local("HashID")?, call(p, "GFxData_Garage_TA.GetLocalOnlineProductSet", &[])?])?,
        Some("ProductHash_TA.GetProductSourceFromHashID.ReturnValue"))?);
    let find_spawned = |base: usize| -> R<Script> {
        let mut code = set_spawned(0x28);
        code.append(&guarded(base + code.mem_size(), registry(p)?, |base| {
            let mut check = read(p, &directory.join("retained.ini"))?;
            check.append(&guarded(base + check.mem_size(), vec![valid(p, header(p)?)?, listed_id(p, part("InstanceID")?)?], |_| Ok(set_spawned(0x27)))?);
            Ok(check)
        })?);
        Ok(code)
    };

    // The value of the optional EquipAction comes first in the stock function, and has to stay first.
    let mut script = raw(&[0x0b]);
    let requested = native(0x9a, &[cast(0x3a, local("EquipAction")?), int(PICK)]);
    let start = script.mem_size() + 3 + requested.mem_size();
    let mut body = find_source.clone();
    body.append(&assign(product.clone(), context(p, default_value(p, "GameData_TA", "GameData_TA.Products")?,
        call(p, "ProductDatabase_TA.GetProduct", &[part("ProductID")?])?, Some("ProductDatabase_TA.GetProduct.ReturnValue"))?));
    let in_slots = SLOTS.into_iter().try_fold(raw(&[0x28]), |any, index| {
        items::choose(native(0x9a, &[slot.clone(), int(index)]), raw(&[0x27]), any)
    })?;
    let fits = static_call(p, "GameData_TA", call(p, "GameData_TA.CanProductBeInSlot",
        &[product.clone(), at(slot.clone(), default_value(p, "GameData_TA", "GameData_TA.ProductSlots")?)])?,
        Some("GameData_TA.CanProductBeInSlot.ReturnValue"))?;
    body.append(&guarded(start + body.mem_size(), vec![settings_ready(p)?, in_slots.clone(), nonnull(product.clone()), fits], |base| {
        let mut code = find_spawned(base)?;
        let mut refuse = popup(p, text("You don't own this item"), "Spawned items are only visible to you. Pick an item you own for other players to see.")?;
        refuse.append(&done());
        code.append(&guard(base + code.mem_size(), spawned.clone(), refuse)?);

        let picked = native(0xcc, &[get_dynamic(p, key(HASH, slot.clone()))?, hash.clone()]);
        let mut clear = set_dynamic(p, key(HASH, slot.clone()), text(""))?;
        clear.append(&set_dynamic(p, key(ITEM, slot.clone()), text(""))?);
        clear.append(&loadouts::persist(p)?);
        clear.append(&popup(p, text("Server pick removed"), "Other players see the default item in place of a spawned one again.")?);
        clear.append(&done());
        code.append(&guard(base + code.mem_size(), picked, clear)?);

        code.append(&set_dynamic(p, key(HASH, slot.clone()), hash.clone())?);
        let online = part("OnlineProduct")?;
        let item = items::choose(nonnull(online.clone()), hash_utils(p, "ToHexString", &[part("InstanceID")?])?, cast(INT_TO_STRING, part("ProductID")?))?;
        code.append(&set_dynamic(p, key(ITEM, slot.clone()), item)?);
        code.append(&loadouts::persist(p)?);
        let label = items::choose(nonnull(online.clone()),
            context(p, online, call(p, "OnlineProduct_TA.GetLongLabel", &[])?, Some("OnlineProduct_TA.GetLongLabel.ReturnValue"))?,
            field(p, product.clone(), "Product_TA.Label")?)?;
        code.append(&popup(p, native(0xf8, &[text("Others see: "), label]), "Used from your next match, while you have a spawned item in this slot.")?);
        Ok(code)
    })?);
    body.append(&done());
    script.append(&guard(1, requested, body)?);

    // An ordinary equip, which goes on below.
    let first = vec![settings_ready(p)?, native(0xcc, &[get(p, EXPLAINED)?, text("")]), in_slots,
        native(0xcc, &[get_dynamic(p, key(HASH, slot))?, text("")])];
    script.append(&guarded(script.mem_size(), first, |base| {
        let mut code = find_source;
        code.append(&find_spawned(base + code.mem_size())?);
        let mut explain = set(p, EXPLAINED, text("1"))?;
        explain.append(&loadouts::persist(p)?);
        explain.append(&notice(p, "Only you can see this item", "You don't own this item, so other players see the default one instead. To choose what they see, \
            highlight an item you do own and press Share / Back / View on a controller, or middle-click it with a mouse.")?);
        code.append(&guard(base + code.mem_size(), spawned.clone(), explain)?);
        Ok(code)
    })?);
    Ok(script)
}

/// Prefix of PRI_TA.ReplicateLoadoutToServer: send the slot's pick in place of a spawned
/// item. ValidateReplicatedLoadout puts the spawned item back on your own screen.
///
/// shortcut: a picked decal made for another car body is refused by the server, which then
/// shows the default; keep one decal pick per body if that gets in the way.
pub(in super::super) fn send_prefix(p: &UpkPackage, directory: &std::path::Path) -> R<Script> {
    const FUNCTION: &str = "PRI_TA.ReplicateLoadoutToServer";
    // The stock function starts both of its counters from zero itself.
    let index = var(p, 0x2b, &format!("{FUNCTION}.ProductIdx"))?;
    let params = var(p, 0x2b, &format!("{FUNCTION}.Params"))?;
    let owner = var(p, 0x01, "Engine.Actor.Owner")?;
    let mut ready = registry(p)?;
    // A host sends the loadout to itself, where the spawned item has to stay.
    ready.extend([native(0x9b, &[cast(0x3a, var(p, 0x01, "Engine.Actor.Role")?), int(3)]),
        nonnull(owner.clone()), object_eq(&[owner, field(p, primary(p)?, "Engine.Player.Actor")?]), nonnull(save_data(p)?)]);
    guarded(0, ready, |base| {
        let mut code = read(p, &directory.join("retained.ini"))?;
        code.append(&guarded(base + code.mem_size(), vec![valid(p, header(p)?)?], |base| {
            let mut code = Script::new();
            for team in 0..2 {
                let products = |write: bool| -> R<Script> {
                    let mut loadout = raw(&[0x1a]);
                    loadout.append(&int(team)).append(&member(p, "_Types_TA.ServerSetLoadoutParams", "Loadouts", params.clone(), false)?);
                    member(p, "_Types_TA.ServerSetLoadoutTeam", "Products", loadout, write)
                };
                let part = |name: &str, write: bool| member(p, "_Types_TA.LoadoutProductData", name, at(index.clone(), products(write)?), write);
                let pick = get_dynamic(p, key(ITEM, part("SlotIndex", false)?))?;
                let owned = context(p, save_data(p)?, call(p, "SaveData_TA.GetOnlineProduct", &[hash_utils(p, "FromHexString", &[pick.clone()])?])?,
                    Some("SaveData_TA.GetOnlineProduct.ReturnValue"))?;
                let length = native(0xef, &[pick.clone()]);
                let (stock, online) = (native(0x96, &[length.clone(), int(32)]), native(0x9a, &[length.clone(), int(32)]));

                code.append(&assign(index.clone(), int(0)));
                let start = base + code.mem_size();
                let more = native(0x96, &[index.clone(), count(products(false)?)]);
                let conditions = vec![listed_id(p, part("InstanceID", false)?)?, native(0x97, &[length, int(0)])];
                let mut body = guarded(start + 3 + more.mem_size(), conditions, |base| {
                    // The game sends a stock item without an instance.
                    let mut plain = assign(part("ProductID", true)?, cast(0x44, cast(STRING_TO_FLOAT, pick)));
                    plain.append(&assign(part("InstanceID", true)?, hash_utils(p, "FromInt", &[int(0)])?));
                    plain.append(&assign(count(part("Attributes", true)?), int(0)));
                    let mut code = guard(base, stock, plain)?;
                    let mut swap = assign(part("ProductID", true)?, field(p, owned.clone(), "OnlineProduct_TA.ProductID")?);
                    swap.append(&assign(part("InstanceID", true)?, field(p, owned.clone(), "OnlineProduct_TA.InstanceID")?));
                    swap.append(&assign(part("Attributes", true)?, context(p, owned.clone(), call(p, "OnlineProduct_TA.GetAttributes", &[])?,
                        Some("OnlineProduct_TA.GetAttributes.ReturnValue"))?));
                    code.append(&guarded(base + code.mem_size(), vec![online, nonnull(owned)], |_| Ok(swap))?);
                    Ok(code)
                })?;
                body.append(&assign(index.clone(), native(0x92, &[index.clone(), int(1)])));
                body.raw(&[0x06]).raw(&u16::try_from(start).map_err(|_| "Sent loadout loop overflow")?.to_le_bytes());
                code.append(&guard(start, more, body)?);
            }
            Ok(code)
        })?);
        Ok(code)
    })
}
