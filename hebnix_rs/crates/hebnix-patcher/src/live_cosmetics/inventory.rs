//! Native local reward inbox, polled by the existing controller cadence.
//! Delivery ACK follows the native reward task; asynchronous saves never gate the inbox.
use super::*;

pub(super) const IMPORTS: &[(&str, &str, &str)] = &[
    ("ProjectX", "Class", "PsyNetMessage_X"),
    ("ProjectX", "Class", "PsyNetConnection_X"),
    ("ProjectX", "Class", "PsyNetServiceProvider_X"),
    ("ProjectX.PsyNetMessage_X", "ComponentProperty", "Headers"),
    ("ProjectX.PsyNetMessage_X", "Function", "SetBodyText"),
    ("ProjectX.OnlinePlayer_X", "ObjectProperty", "PsyNetConnection"),
    ("ProjectX.PsyNetConnection_X", "ObjectProperty", "ServiceProvider"),
    ("ProjectX.PsyNetConnection_X", "BoolProperty", "bAuthorized"),
    ("ProjectX.PsyNetServiceProvider_X", "Function", "ExecuteNotification"),
    ("ProjectX.PsyNetServiceProvider_X.ExecuteNotification", "ObjectProperty", "ReturnValue"),
    ("Core", "Class", "AsyncTask"),
    ("Core.AsyncTask", "BoolProperty", "bComplete"),
    ("Core.AsyncTask", "ObjectProperty", "Error"),
    ("Core.StringMap", "Function", "Set"),
];

fn engine(p: &UpkPackage) -> R<Script> {
    dynamic(p, "Engine.GameEngine", static_call(p, "Engine.Engine",
        call(p, "Engine.Engine.GetEngine", &[])?, Some("Engine.Engine.GetEngine.ReturnValue"))?)
}
fn primary(p: &UpkPackage) -> R<Script> {
    let engine = static_call(p, "Engine.Engine", call(p, "Engine.Engine.GetEngine", &[])?, Some("Engine.Engine.GetEngine.ReturnValue"))?;
    Ok(element(0, field(p, engine, "Engine.Engine.GamePlayers")?))
}
fn root(p: &UpkPackage) -> R<Script> {
    let path = native(0xf8, &[call(p, "Core.Object.PathName", &[engine(p)?])?, text(".HbxInventoryReferences")]);
    dynamic(p, "Engine.ObjectReferencer", call(p, "Core.Object.FindObject", &[path, var(p, 0x20, "Engine.ObjectReferencer")?])?)
}
fn references(p: &UpkPackage) -> R<Script> { field(p, root(p)?, "Engine.ObjectReferencer.ReferencedObjects") }
fn slot(p: &UpkPackage, index: i32) -> R<Script> { Ok(element(index, references(p)?)) }
#[path = "inventory_retention.rs"]
mod retained;
#[path = "inventory_picks.rs"]
pub(super) mod picks;
#[path = "inventory_removal.rs"]
mod removal;
pub(super) use retained::{loadout_prefix, replicated_prefix, validate_prefix};
fn save_data(p: &UpkPackage) -> R<Script> {
    // Match the stock LocalPlayer getter (SaveGameManager.SaveData). SaveData
    // itself is not one of the objects registered in SaveObjectProvider.
    context(p, dynamic(p, "LocalPlayer_TA", primary(p)?)?, call(p, "LocalPlayer_TA.GetSaveData", &[])?,
        Some("LocalPlayer_TA.GetSaveData.ReturnValue"))
}
fn products_config(p: &UpkPackage) -> R<Script> { field(p, save_data(p)?, "SaveData_TA.ProductsConfig") }
pub(super) fn title_attributes(p: &UpkPackage, base: usize) -> R<Script> {
    // Rocket Swap also permits TitleId during online product duplication.
    // Without it, native reconciliation can discard the spawned title identity.
    let attributes = field(p, products_config(p)?, "ProductsConfig_TA.AllowedAttributeNamesForOnlineDuplication")?;
    let cursor = field(p, dynamic(p, "ProductPaint_TA", slot(p, 2)?)?, "ProductPaint_TA.Label")?;
    let index = cast(0x44, cast(STRING_TO_FLOAT, cursor.clone()));
    let mut length = raw(&[0x57, 1]); length.append(&attributes);
    let mut code = assign(cursor.clone(), text("0"));
    let start = base + code.mem_size();
    let in_bounds = native(0x96, &[index.clone(), length.clone()]);
    let different = native(0xc0, &[cast(0x57, element_script(index.clone(), attributes.clone())), text("TitleId")]);
    let condition = items::choose(in_bounds.clone(), different, raw(&[0x28]))?;
    let mut advance = assign(cursor, cast(INT_TO_STRING, native(0x92, &[index.clone(), int(1)])));
    advance.raw(&[0x06]).raw(&u16::try_from(start).map_err(|_| "Title attribute loop overflow")?.to_le_bytes());
    code.append(&guard(start, condition, advance)?);
    let mut append = assign(length.clone(), native(0x92, &[length, int(1)]));
    append.append(&assign(element_script(index, attributes), cast(0x60, text("TitleId"))));
    code.append(&guard(base + code.mem_size(), native(0x81, &[in_bounds]), append)?);
    Ok(code)
}
fn element_script(index: Script, array: Script) -> Script {
    let mut value = raw(&[0x57, 0, 0]); value.append(&index).append(&array); value
}
/// Digits of a product ID in a command's rule list, which is `PPPPPPPPFFFFFFFF` per rule.
pub const RULE_DIGITS: usize = 8;
/// Keeps where the rules start, right after `count`'s line. The command itself is too long for a saved value.
fn rules_start(p: &UpkPackage, header: Script, count: Script) -> R<Script> {
    set(p, "HbxInventoryRulesAt", cast(INT_TO_STRING, native(0x92, &[native(0xef, &[header]), native(0x92, &[native(0xef, &[count]), int(1)])])))
}
fn number(p: &UpkPackage, key: &str) -> R<Script> { Ok(cast(0x44, cast(STRING_TO_FLOAT, get(p, key)?))) }
/// Reads rule `index` of the command in `output` into HbxInventoryProduct and HbxInventoryFallback.
fn read_rule(p: &UpkPackage, output: &Script, index: &Script) -> R<Script> {
    let digits = |offset: usize| -> R<Script> {
        let start = native(0x92, &[number(p, "HbxInventoryRulesAt")?, native(0x90, &[index.clone(), int(2 * RULE_DIGITS as i32)])]);
        virtual_call(p, "Mid", &[output.clone(), native(0x92, &[start, int(offset as i32)]), int(RULE_DIGITS as i32)])
    };
    let mut rule = set(p, "HbxInventoryProduct", digits(0)?)?;
    rule.append(&set(p, "HbxInventoryFallback", digits(RULE_DIGITS)?)?);
    Ok(rule)
}
/// Adds or updates the display rule for HbxInventoryProduct. The caller applies the config once after the last one.
fn retention(p: &UpkPackage, base: usize) -> R<Script> {
    let config = products_config(p)?;
    let rules = field(p, config, "ProductsConfig_TA.ProhibitedProducts")?;
    let scratch = dynamic(p, "ProductPaint_TA", slot(p, 2)?)?;
    let index_text = field(p, scratch, "ProductPaint_TA.Label")?;
    let index = cast(0x44, cast(STRING_TO_FLOAT, index_text.clone()));
    let product = cast(0x44, cast(STRING_TO_FLOAT, get(p, "HbxInventoryProduct")?));
    let fallback = cast(0x44, cast(STRING_TO_FLOAT, get(p, "HbxInventoryFallback")?));
    // Stock ProductsConfig.CanShowForOwningClient uses this FindStruct form.
    let name = p.names.iter().position(|name| name == "ProhibitedID").ok_or("Missing native retention member name")?;
    let mut args = raw(&[0x21]); args.name(name as i32).append(&product).raw(&[0x16]);
    let mut find = raw(&[0x57, 5]); find.append(&rules).raw(&[0]);
    find.raw(&u16::try_from(args.mem_size()).map_err(|_| "Native retention lookup overflow")?.to_le_bytes()).append(&args);
    let mut code = assign(index_text.clone(), cast(INT_TO_STRING, find));
    let mut length = raw(&[0x57, 1]); length.append(&rules);
    let mut append = assign(index_text, cast(INT_TO_STRING, length.clone()));
    append.append(&assign(length.clone(), native(0x92, &[length, int(1)])));
    code.append(&guard(base + code.mem_size(), native(0x96, &[index.clone(), int(0)]), append)?);
    let mut entry = raw(&[0x57, 0, 0]); entry.append(&index).append(&rules);
    code.append(&assign(member(p, "ProductsConfig_TA.ReplacementProduct", "ProhibitedID", entry.clone(), true)?, product));
    let mut show = raw(&[0x14, 0x2d]);
    show.append(&member(p, "ProductsConfig_TA.ReplacementProduct", "bShowForOwningClient", entry.clone(), true)?).raw(&[0x27]);
    code.append(&show);
    let replacement = member(p, "ProductsConfig_TA.ReplacementProduct", "Replacement", entry, true)?;
    code.append(&assign(member(p, "_Types_TA.OnlineProductData", "ProductID", replacement, true)?, fallback));
    Ok(code)
}
fn object(p: &UpkPackage, class: &str, name: &str) -> R<Script> {
    let mut script = raw(&[0x11]);
    script.append(&engine(p)?).append(&if name.is_empty() { raw(&[0x0b]) } else { text(name) })
        .append(&int(0)).append(&var(p, 0x20, class)?).raw(&[0x2a]);
    Ok(script)
}
fn nonnull(value: Script) -> Script { native(0xce, &[value, raw(&[0x2a])]) }
fn bool_field(p: &UpkPackage, target: Script, property: &str) -> R<Script> {
    let mut selector = raw(&[0x2d]); selector.append(&var(p, 0x01, property)?);
    context(p, target, selector, Some(property))
}
fn discard(p: &UpkPackage, property: &str, expression: Script) -> R<Script> {
    let mut script = raw(&[0x0e]); script.object(obj(p, property)?).append(&expression); Ok(script)
}
fn save(p: &UpkPackage, path: &std::path::Path, value: Script) -> R<Script> {
    discard(p, "Core.FileSystem.SaveStringToFile.ReturnValue", static_call(p, "Core.FileSystem",
        call(p, "Core.FileSystem.SaveStringToFile", &[path_text(path), value])?, None)?)
}
fn guarded(base: usize, conditions: Vec<Script>, body: impl FnOnce(usize) -> R<Script>) -> R<Script> {
    let mut at = base;
    let starts: Vec<_> = conditions.iter().map(|condition| { let start = at; at += 3 + condition.mem_size(); start }).collect();
    let mut script = body(at)?;
    for (condition, start) in conditions.into_iter().zip(starts).rev() { script = guard(start, condition, script)?; }
    Ok(script)
}

pub(super) fn trigger(p: &UpkPackage) -> R<Script> {
    // Match the stock GFxEngine.GetInstance(optional Type).FindShell(player)
    // route; do not assume GFxShell is a registered UObject singleton.
    let gfx = static_call(p, "ProjectX.GFxEngine_X", call(p, "ProjectX.GFxEngine_X.GetInstance", &[raw(&[0x48])])?,
        Some("ProjectX.GFxEngine_X.GetInstance.ReturnValue"))?;
    let shell = context(p, gfx, call(p, "ProjectX.GFxEngine_X.FindShell", &[primary(p)?])?,
        Some("ProjectX.GFxEngine_X.FindShell.ReturnValue"))?;
    discard(p, "GFxShell_TA.GetKeyForAction.ReturnValue", context(p, shell,
        call(p, "GFxShell_TA.GetKeyForAction", &[cast(0x60, text("HbxInventoryPoll")), raw(&[0x48])])?,
        Some("GFxShell_TA.GetKeyForAction.ReturnValue"))?)
}

/// Part of a GFxShell function. An item added without its popup (NoNotify) also skips
/// the event an open garage redraws its list and filter counts on, so do both here.
/// Without the menus there is nothing to redraw: the garage reads the inventory as it opens.
pub(super) fn refresh_garage(p: &UpkPackage, base: usize) -> R<Script> {
    let store = var(p, 0x01, "ProjectX.GFxShell_X.DataStore")?;
    guarded(base, vec![nonnull(store.clone())], |at| {
        let mut code = Script::new();
        for (class, function) in [("GFxData_ProductFilter_TA", "HandleBatchPreviewQuantity"), ("GFxData_Products_TA", "OnProductsRefreshed")] {
            let data = dynamic(p, class, context(p, store.clone(), call(p, "ProjectX.GFxDataStore_X.GetObject",
                &[var(p, 0x20, class)?, raw(&[0x48])])?, Some("ProjectX.GFxDataStore_X.GetObject.ReturnValue"))?)?;
            let refresh = context(p, data.clone(), call(p, &format!("{class}.{function}"), &[])?, None)?;
            code.append(&guard(at + code.mem_size(), nonnull(data), refresh)?);
        }
        Ok(code)
    })
}

pub(super) fn body(p: &UpkPackage, base: usize, directory: &std::path::Path) -> R<Script> {
    for (path, expected) in [
        ("LocalPlayer_TA.GetSaveData", "Function"), ("LocalPlayer_TA.GetSaveData.ReturnValue", "ObjectProperty"),
        ("SaveData_TA.ProductsConfig", "ObjectProperty"), ("SaveData_TA.StorageSyncManager", "ObjectProperty"),
        ("SaveData_TA.SyncOnlineStorageTask", "ObjectProperty"), ("OnlineStorageSyncManager_TA.bSyncInProgress", "BoolProperty"),
        ("ProductsConfig_TA.ProhibitedProducts", "ArrayProperty"),
        ("ProductsConfig_TA.AllowedAttributeNamesForOnlineDuplication", "ArrayProperty"),
        ("ProductsConfig_TA.ReplacementProduct.bShowForOwningClient", "BoolProperty"),
        ("ProductsConfig_TA.ReplacementProduct.ProhibitedID", "IntProperty"),
        ("ProductsConfig_TA.ReplacementProduct.Replacement", "StructProperty"),
        ("_Types_TA.OnlineProductData.ProductID", "IntProperty"), ("ProductsConfig_TA.Apply", "Function"),
        ("SaveData_TA.SaveManager", "ObjectProperty"), ("SaveData_TA.Save", "Function"),
        ("SaveGameManager_TA.bDirty", "BoolProperty"), ("SaveGameManager_TA.bEnableSaving", "BoolProperty"),
        ("SaveGameManager_TA.SaveObjectManager", "ObjectProperty"), ("SaveGameManager_TA.DataSaveError", "ObjectProperty"),
        ("SaveObjectManager_TA.IsSaving", "Function"), ("SaveObjectManager_TA.IsSaving.ReturnValue", "BoolProperty"),
    ] {
        let index = p.find_object(path).filter(|index| *index > 0).ok_or_else(|| format!("Missing native inventory dependency {path}"))? as usize - 1;
        let actual = p.class_of(&p.exports[index]);
        if super::super::super::upk_package::strip(&actual) != expected {
            return Err(format!("Native inventory dependency {path} expected {expected}, found {actual}"));
        }
    }
    let local = var(p, 0x01, "ProjectX.GFxShell_X.Player")?;
    let online = field(p, local.clone(), "ProjectX.LocalPlayer_X.OnlinePlayer")?;
    let connection = field(p, online.clone(), "ProjectX.OnlinePlayer_X.PsyNetConnection")?;
    let provider = field(p, connection.clone(), "ProjectX.PsyNetConnection_X.ServiceProvider")?;
    let scope = static_call(p, "ProjectX.Online_X", virtual_call(p, "UniqueNetIdToString", &[
        field(p, online.clone(), "ProjectX.OnlinePlayer_X.PlayerID")?])?, Some("PlayerVanity_TA.PlayerName"))?;
    let session = items::control_session(p)?;
    let sync_manager = field(p, save_data(p)?, "SaveData_TA.StorageSyncManager")?;
    let sync_task = field(p, save_data(p)?, "SaveData_TA.SyncOnlineStorageTask")?;
    let syncing = bool_field(p, sync_manager.clone(), "OnlineStorageSyncManager_TA.bSyncInProgress")?;
    let save_manager = field(p, save_data(p)?, "SaveData_TA.SaveManager")?;
    let save_writer = field(p, save_manager.clone(), "SaveGameManager_TA.SaveObjectManager")?;
    guarded(base, vec![nonnull(local), nonnull(online), nonnull(connection.clone()),
        bool_field(p, connection.clone(), "ProjectX.PsyNetConnection_X.bAuthorized")?, nonnull(provider.clone()),
        nonnull(products_config(p)?),
        nonnull(sync_manager),
        nonnull(save_manager.clone()), nonnull(save_writer.clone()),
        bool_field(p, save_manager.clone(), "SaveGameManager_TA.bEnableSaving")?,
        native(0xc0, &[session.clone(), text("")]), native(0xc0, &[scope.clone(), text("")])], |at| {
        let mut code = Script::new();
        let missing = native(0x81, &[nonnull(root(p)?)]);
        let engine_roots = field(p, engine(p)?, "Engine.GameEngine.ObjectReferencers")?;
        let mut count = raw(&[0x57, 1]); count.append(&engine_roots);
        let mut create = assign(count.clone(), native(0x92, &[count.clone(), int(1)]));
        let mut last = raw(&[0x57, 0, 0]); last.append(&native(0x93, &[count, int(1)])).append(&engine_roots);
        create.append(&assign(last, object(p, "Engine.ObjectReferencer", "HbxInventoryReferences")?));
        let mut length = raw(&[0x57, 1]); length.append(&references(p)?);
        create.append(&assign(length, int(7)));
        create.append(&assign(slot(p, 0)?, object(p, "ProjectX.PsyNetMessage_X", "HbxInventoryMessage")?));
        create.append(&assign(slot(p, 1)?, raw(&[0x2a])));
        create.append(&assign(slot(p, 2)?, object(p, "ProductPaint_TA", "HbxInventoryRetention")?));
        create.append(&assign(slot(p, 3)?, object(p, "ProductPaint_TA", "HbxInventoryEpoch")?));
        create.append(&assign(slot(p, 4)?, sync_task.clone()));
        create.append(&assign(slot(p, 5)?, object(p, "Engine.ObjectReferencer", "HbxInventoryRetainedProducts")?));
        create.append(&assign(slot(p, 6)?, object(p, "ProductPaint_TA", "HbxInventoryRetainedFrame")?));
        let epoch = field(p, dynamic(p, "ProductPaint_TA", slot(p, 3)?)?, "ProductPaint_TA.Label")?;
        let timestamp = static_call(p, "Core.Object", call(p, "Core.Object.TimeStamp", &[])?, Some("Core.Object.TimeStamp.ReturnValue"))?;
        create.append(&assign(epoch.clone(), timestamp.clone()));
        code.append(&guard(at, missing, create)?);
        let changed = items::choose(syncing.clone(), raw(&[0x27]), native(0xce, &[slot(p, 4)?, sync_task.clone()]))?;
        let mut reset_epoch = assign(slot(p, 4)?, sync_task.clone());
        reset_epoch.append(&assign(epoch.clone(), timestamp));
        code.append(&guard(at + code.mem_size(), changed, reset_epoch)?);
        let message = dynamic(p, "ProjectX.PsyNetMessage_X", slot(p, 0)?)?;
        let task = dynamic(p, "Core.AsyncTask", slot(p, 1)?)?;
        let ready = guarded(at + code.mem_size(), vec![nonnull(root(p)?), nonnull(message.clone()),
            native(0x81, &[syncing]),
            items::choose(nonnull(sync_task.clone()), bool_field(p, dynamic(p, "Core.AsyncTask", sync_task)?, "Core.AsyncTask.bComplete")?, raw(&[0x27]))?,
            nonnull(field(p, message.clone(), "ProjectX.PsyNetMessage_X.Headers")?)], |at| {
            let session = native(0xf8, &[native(0xf8, &[session, text("#")]), epoch]);
            let prefix = native(0xf8, &[native(0xf8, &[native(0xf8, &[text("HBXI2\n"), session]), text("\n")]),
                native(0xf8, &[scope, text("\n")])]);
            let mut code = save(p, &directory.join("heartbeat.ini"), native(0xf8, &[prefix.clone(), text("READY BATCH\n")]))?;
            let complete = items::choose(nonnull(task.clone()), bool_field(p, task.clone(), "Core.AsyncTask.bComplete")?, raw(&[0x28]))?;
            let delivery_ok = native(0x81, &[nonnull(field(p, task.clone(), "Core.AsyncTask.Error")?)]);
            let real_product = native(0x97, &[cast(0x44, cast(STRING_TO_FLOAT, get(p, "HbxInventoryProduct")?)), int(0)]);
            // Save the live SaveData through the stock manager, which honours
            // save locks, throttling and asynchronous writes. Never rewrite an
            // externally opened save while RL owns it.
            code.append(&guarded(at + code.mem_size(), vec![complete.clone(), delivery_ok.clone(), real_product.clone(),
                native(0xc0, &[get(p, "HbxInventorySaving")?, get(p, "HbxInventoryIssued")?])], |at| {
                let mut persist = set(p, "HbxInventorySaving", get(p, "HbxInventoryIssued")?)?;
                let mut dirty = raw(&[0x14]);
                dirty.append(&bool_field(p, save_manager.clone(), "SaveGameManager_TA.bDirty")?).raw(&[0x27]);
                persist.append(&dirty);
                persist.append(&context(p, save_data(p)?, call(p, "SaveData_TA.Save", &[])?, None)?);
                persist.append(&refresh_garage(p, at + persist.mem_size())?);
                Ok(persist)
            })?);
            // Root the completed product before ACK; replay setup can happen
            // before the next file poll or before the save finishes.
            code.append(&retained::capture(p, at + code.mem_size(), directory)?);
            // Delivery and persistence are different operations. A reward may
            // already be equipped while the save manager stays dirty throughout
            // a match. The durable local registry can replay it after a restart.
            let acknowledged = complete.clone();
            let status = items::choose(delivery_ok, text("OK\n"), text("ERROR\n"))?;
            let ack = save(p, &directory.join("ack.ini"), native(0xf8, &[get(p, "HbxInventoryIssued")?, status]))?;
            code.append(&guard(at + code.mem_size(), acknowledged.clone(), ack)?);
            // Accept the next reward as soon as this native task completes.
            let available = items::choose(nonnull(task), complete, raw(&[0x27]))?;
            let remove_at = at + code.mem_size();
            let mut remove = removal::body(p, remove_at + 3 + available.mem_size(), directory, prefix.clone())?;
            // Live loadout edits run in the Contains hook, where there is room;
            // the removal step above has just set the header they share.
            remove.append(&run_contains(p, loadouts::RUN)?);
            code.append(&guard(remove_at, available.clone(), remove)?);
            let at = at + code.mem_size();
            let mut receive = Script::new();
            let output = var(p, 0x2b, "GFxShell_TA.GetKeyForAction.ReturnValue")?;
            receive.append(&assign(output.clone(), text("")));
            receive.append(&static_call(p, "Core.FileSystem", virtual_call(p, "LoadFileToString", &[
                path_text(&directory.join("command.ini")), output.clone()])?, None)?);
            let start = at + 3 + available.mem_size() + receive.mem_size();
            let conditions = vec![native(0x96, &[native(0xef, &[output.clone()]), int(8193)]),
                native(0xcc, &[virtual_call(p, "Left", &[output.clone(), native(0xef, &[prefix.clone()])])?, prefix.clone()])];
            receive.append(&guarded(start, conditions, |at| {
                let remainder = virtual_call(p, "Mid", &[output.clone(), native(0xef, &[prefix.clone()]), int(8192)])?;
                let split = virtual_call(p, "InStr", &[remainder.clone(), text("\n")])?;
                let request = virtual_call(p, "Left", &[remainder.clone(), int(32)])?;
                let header = native(0xf8, &[prefix, native(0xf8, &[request, text("\n")])]);
                guarded(at, vec![native(0x9a, &[split.clone(), int(32)]),
                    native(0xc0, &[header.clone(), get(p, "HbxInventoryIssued")?])], |at| {
                    let fields = virtual_call(p, "Mid", &[remainder, native(0x92, &[split, int(1)]), int(8192)])?;
                    // The number of display rules, the rules, then the reward itself, which can hold many products.
                    let count = virtual_call(p, "Left", &[fields.clone(), virtual_call(p, "InStr", &[fields.clone(), text("\n")])?])?;
                    let fields = virtual_call(p, "Mid", &[fields, native(0x92, &[native(0xef, &[count.clone()]), int(1)]), int(8192)])?;
                    let body = virtual_call(p, "Mid", &[fields.clone(), native(0x92, &[virtual_call(p, "InStr", &[fields, text("\n")])?, int(1)]), int(8192)])?;
                    let mut send = set(p, "HbxInventoryRules", count.clone())?;
                    send.append(&rules_start(p, header.clone(), count)?);
                    send.append(&set(p, "HbxInventoryProduct", text("0"))?);
                    send.append(&title_attributes(p, at + send.mem_size())?);
                    let real = || -> R<Script> { Ok(native(0x97, &[number(p, "HbxInventoryProduct")?, int(0)])) };
                    send.append(&boost::repeat(p, at + send.mem_size(), "inventory.rules", number(p, "HbxInventoryRules")?, |base, index| {
                        let mut rule = read_rule(p, &output, &index)?;
                        rule.append(&guarded(base + rule.mem_size(), vec![real()?], |base| retention(p, base))?);
                        Ok(rule)
                    })?);
                    // Once for all rules: it rebuilds every one of them.
                    send.append(&guard(at + send.mem_size(), real()?, context(p, products_config(p)?, call(p, "ProductsConfig_TA.Apply", &[])?, None)?)?);
                    // Fresh messages avoid retaining any native parsed-body
                    // cache from the probe or the previous delivery.
                    send.append(&assign(slot(p, 0)?, object(p, "ProjectX.PsyNetMessage_X", "")?));
                    send.append(&context(p, field(p, message.clone(), "ProjectX.PsyNetMessage_X.Headers")?,
                        call(p, "Core.StringMap.Set", &[text("PsyService"), text("Reward/RewardResult")])?, None)?);
                    send.append(&context(p, field(p, message.clone(), "ProjectX.PsyNetMessage_X.Headers")?,
                        call(p, "Core.StringMap.Set", &[text("PsyServiceVersion"), text("2")])?, None)?);
                    send.append(&context(p, message.clone(), call(p, "ProjectX.PsyNetMessage_X.SetBodyText", &[body])?, None)?);
                    send.append(&set(p, "HbxInventoryIssued", header)?);
                    let delivery = context(p, provider, call(p, "ProjectX.PsyNetServiceProvider_X.ExecuteNotification", &[connection, message])?,
                        Some("ProjectX.PsyNetServiceProvider_X.ExecuteNotification.ReturnValue"))?;
                    send.append(&assign(slot(p, 1)?, delivery));
                    Ok(send)
                })
            })?);
            code.append(&guard(at, available, receive)?);
            Ok(code)
        })?;
        code.append(&ready);
        // The command files were read into this function's return slot.
        code.append(&release(&var(p, 0x2b, "GFxShell_TA.GetKeyForAction.ReturnValue")?));
        code.append(&ret(text("")));
        Ok(code)
    })
}

#[cfg(test)]
pub(super) mod test_scripts {
    use super::*;
    /// Loads `live.ini` as a command and reads rule `index` from it, as the inbox does.
    pub fn rule(p: &UpkPackage, header: &str, count: &str, index: i32) -> R<Script> {
        let output = var(p, 0x2b, "GFxShell_TA.GetKeyForAction.ReturnValue")?;
        let mut code = static_call(p, "Core.FileSystem", virtual_call(p, "LoadFileToString", &[text("live.ini"), output.clone()])?, None)?;
        code.append(&rules_start(p, text(header), text(count))?);
        code.append(&read_rule(p, &output, &int(index))?);
        Ok(code)
    }
}
