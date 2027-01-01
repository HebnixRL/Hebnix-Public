//! Independently assembled UnrealScript hooks. No new native-backed fields.
use super::super::{script_patch::{Script, function_payload}, upk_package::UpkPackage};
use super::super::slot_ledger::{LIVE_COSMETICS, Ledger, NameUse, is_hebnix_name, referenced_names, spare_locals};
// Bump whenever generated hooks or their Game Mods/scoreboard dependencies change.
pub const REVISION: u32 = 156;
#[path = "inventory.rs"]
mod inventory;
#[path = "loadouts.rs"]
mod loadouts;
pub use loadouts::MAGIC as LOADOUT_MAGIC;
pub use loadouts::ENTRY as LOADOUT_ENTRY;
pub use inventory::RULE_DIGITS;
#[path = "animation.rs"]
mod animation;
#[path = "boost.rs"]
mod boost;
#[path = "items.rs"]
mod items;
#[path = "decals.rs"]
mod decals;
#[path = "balls.rs"]
mod balls;
#[path = "boost_textures.rs"]
mod boost_textures;
#[path = "bagged.rs"]
mod bagged;
#[path = "menu_view.rs"]
pub(super) mod menu_view;
#[path = "titles.rs"]
pub(super) mod titles;
#[path = "saved_keys.rs"]
mod saved_keys;
#[path = "underglow.rs"]
mod underglow;
#[path = "replay.rs"]
mod replay;
// ECastToken values, distinct from the game's remapped expression tokens.
const STRING_TO_FLOAT: u8 = 0x4c;
const FLOAT_TO_STRING: u8 = 0x55;
// Verified against stock assignments from IntProperty to StrProperty.
// 0x54 is BoolToString and turns registry indices into "True"/"False".
const INT_TO_STRING: u8 = 0x53;
pub const TARGETS: &[&str] = &[
    "UISavedValues_TA.Get", "PlayerController_TA.PlayerTick", "PlayerController_Menu_TA.PlayerTick",
    "CarMeshComponent_TA.InitWheelControls", "CarMeshComponentBase_TA.SetMaterialColors",
    "Team_TA.UpdateColors",
    "GFxShell_TA.GetKeyForAction",
    "Ball_God_TA.GetMaxSpeedColor", "Ball_God_TA.GetActiveTeamColor",
    "Team_TA.GetColors", // Retire the earlier lookup hook during upgrades.
    "Team_TA.SetDefaultColors",
    "Ball_TA.SetExplosionFXActor",
    "FXActor_Boost_TA.HandleUpdatedPaintSettings",
    "CarMeshComponentBase_TA.ApplyPaintSettingsToObject",
    "PlayerVanity_TA.ApplyColor",
    "ProductAttribute_Painted_TA.ApplyPaintToObject",
    "Ball_TA.InitExplosionFX",
    "CarMeshComponentBase_TA.ApplyAttributes",
    "ExplosionPreviewer_TA.ApplyExplosionParameters",
    "ProductOverride_ParticleSystemColorParameter_TA.GetPaintToApply",
    "CarMeshComponent_TA.SetLoadout",
    "ProductAttribute_Painted_TA.OverrideMeshMaterial",
    "CarMeshComponentBase_TA.InitMaterials",
    "CarMeshComponentBase_TA.ApplyColorsToCar",
    "CarMeshComponentBase_TA.GetPhysicsAsset",
    "CarMeshComponentBase_TA.AddCarInheritedObject",
    "SaveData_TA.ValidateLoadouts",
    "CarPreviewActor_TA.Tick",
    "FXActor_FlipReset_TA.HandleFlipReset",
    "Ball_TA.IsRoundActive",
    "UISavedValues_TA.Contains",
    "Ball_TA.Reset",
    "Ball_TA.PostBeginPlay",
    "Ball_TA.SetBallMesh",
    "Ball_TA.EnableOwnerTranslucency",
    "FXActor_Ball_TA.StartBallFadeIn",
    "GFxHUD_TA.Tick",
    "Loadout_TA.Validate",
    SAVED_HELPER,
    "PRI_TA.ValidateReplicatedLoadout",
    "PRI_TA.ReplicateLoadoutToServer",
    "GFxData_Garage_TA.EquipProduct",
    "PlayerController_TA.GetOnlineStatus",
    "PlayerController_Menu_TA.ClientSetOnlineStatus",
    "UISavedValues_TA.Clear",
    "UISavedValues_TA.Set",
];
/// A stock function nothing in the game calls, rewritten to return the settings object.
/// The lookup takes 157 bytes inline, a call to this takes 33.
const SAVED_HELPER: &str = "GameData_TA.GetCurrentMapData";
type R<T> = Result<T, String>;
/// Import records are just names: assembling a valid reference does not prove
/// that the game can resolve it. Check the owning packages before installation.
pub(super) fn verify_dependencies(cooked: &std::path::Path) -> R<()> {
    for (file, dependencies) in [
        ("Core.upk", &[("Object.GetSingleton", "Function"), ("Object.GetObjectProvider", "Function"),
            ("Object.GetObjectProvider.ReturnValue", "ComponentProperty"), ("ObjectProvider.Get", "Function"),
            ("ObjectProvider.Get.ReturnValue", "ObjectProperty"), ("Object.FindObject", "Function"),
            ("Object.PathName", "Function"), ("Object.IsPendingKill", "Function"),
            ("Object.TimeStamp", "Function"), ("Object.TimeStamp.ReturnValue", "StrProperty"),
            ("Object.DynamicLoadObject", "Function"),
            ("FileSystem.SaveStringToFile", "Function"), ("Object.Color.R", "ByteProperty"),
            ("Object.Color.G", "ByteProperty"), ("Object.Color.B", "ByteProperty"), ("Object.Color.A", "ByteProperty"),
            ("Object.RawDistribution", "ScriptStruct"), ("Object.RawDistribution.LookupTable", "ArrayProperty")][..]),
        ("Engine.upk", &[("ObjectReferencer", "Class"), ("ObjectReferencer.ReferencedObjects", "ArrayProperty"),
            ("GameEngine", "Class"), ("GameEngine.ObjectReferencers", "ArrayProperty"),
            ("ActorComponent.Owner", "ObjectProperty"), ("Actor.bDeleteMe", "BoolProperty"),
            ("MeshComponent.GetNumElements", "Function"), ("MeshComponent.GetNumElements.ReturnValue", "IntProperty"),
            ("MeshComponent.CreateAndSetMaterialInstanceConstant", "Function"), ("MeshComponent.SetMaterial", "Function"),
            ("MeshComponent.ForceMipLevelsToBeResident", "Function"),
            ("MaterialInterface.GetTextureParameterValue", "Function"),
            ("MaterialInterface.GetTextureParameterValue.ReturnValue", "BoolProperty"),
            ("MaterialInstanceConstant.SetTextureParameterValue", "Function"), ("Texture2D", "Class"),
            ("StaticMeshComponent", "Class"),
            ("MeshComponent", "Class"), ("SkeletalMeshComponent", "Class"),
            ("Actor.AllActors", "Function"), ("Actor.AllComponents", "ArrayProperty"),
            ("StaticMeshComponent.StaticMesh", "ObjectProperty"),
            ("SkeletalMeshComponent.SkeletalMesh", "ObjectProperty"),
            ("MaterialInstanceConstant", "Class"), ("MaterialInstanceConstant.SetParent", "Function"),
            ("MaterialInstanceConstant.GetVectorParameterValue", "Function"),
            ("MaterialInstanceConstant.GetVectorParameterValue.ReturnValue", "BoolProperty"),
            ("MaterialInstanceConstant.SetVectorParameterValue", "Function"),
            ("MaterialInstanceConstant.SetFloatParameter", "Function"),
            ("MaterialInstance", "Class"), ("MaterialInstance.Parent", "ObjectProperty"),
            ("MaterialInstance.VectorParameterValue", "ScriptStruct"), ("MaterialInstance.VectorParameterValue.ParameterName", "NameProperty"),
            ("MaterialInstance.VectorParameterValue.ParameterValue", "StructProperty"),
            ("MaterialInstance.ScalarParameterValue", "ScriptStruct"), ("MaterialInstance.ScalarParameterValue.ParameterName", "NameProperty"),
            ("MaterialInstance.ScalarParameterValue.ParameterValue", "FloatProperty"),
            ("MaterialInstanceConstant.VectorParameterValues", "ArrayProperty"),
            ("MaterialInstanceConstant.ScalarParameterValues", "ArrayProperty"),
            ("MaterialInstanceConstant.TextureParameterValues", "ArrayProperty"),
            ("MaterialInstanceConstant.FontParameterValues", "ArrayProperty"),
            ("MeshComponent.CreateAndSetMaterialInstanceConstant.ReturnValue", "ObjectProperty"),
            ("MeshComponent.SetLinearColorParameter", "Function"),
            ("ParticleModuleColor.StartColor", "StructProperty")][..]),
        ("GFxUI.upk", &[("GFxMoviePlayer", "Class"), ("GFxMoviePlayer.MovieInfo", "ObjectProperty"),
            ("GFxMoviePlayer.SetExternalTexture", "Function"),
            ("GFxMoviePlayer.SetExternalTexture.ReturnValue", "BoolProperty")][..]),
        ("ProjectX.upk", &[("GFxShell_X.Movies", "ArrayProperty"), ("FXActor_X.AttachmentActor", "ObjectProperty"),
            ("FXActor_X.IsStateActive", "Function"), ("FXActor_X.IsStateActive.ReturnValue", "BoolProperty"),
            ("FXActor_X.RemoveStateForceUpdate", "Function"), ("ParameterDispenser_X.FloatParams", "ArrayProperty"),
            ("OnlineGame_X", "Class"), ("OnlineGame_X.GetPrimaryPlayer", "Function"),
            ("OnlineGame_X.GetPrimaryPlayer.ReturnValue", "ObjectProperty"),
            // Virtual dispatch still depends on the owning class exposing this
            // method with the string argument used by the generated hook.
            ("OnlinePlayer_X.SetPlayerName", "Function"),
            ("OnlinePlayer_X.SetPlayerName.InName", "StrProperty")][..]),
    ] {
        let path = super::super::game_path::resolve(cooked, file);
        let package = UpkPackage::load(&path).map_err(|error| format!("Cannot verify live colour dependencies in {file}: {error}"))?;
        for (path, kind) in dependencies {
            let index = package.find_object(path).filter(|index| *index > 0)
                .ok_or_else(|| format!("Live colours require {file}:{path}; installation left the game untouched"))? as usize - 1;
            if super::super::upk_package::strip(&package.class_of(&package.exports[index])) != *kind {
                return Err(format!("Live colour dependency {file}:{path} expected {kind}, found {}; installation left the game untouched", super::super::upk_package::strip(&package.class_of(&package.exports[index]))));
            }
        }
        for &(outer, expected, name) in inventory::IMPORTS.iter().chain(menu_view::IMPORTS).chain(titles::IMPORTS).chain(underglow::IMPORTS) {
            let (owner, path) = outer.split_once('.').unwrap_or((outer, ""));
            if file != format!("{owner}.upk") { continue; }
            let path = if path.is_empty() { name.to_string() } else { format!("{path}.{name}") };
            let index = package.find_object(&path).filter(|index| *index > 0)
                .ok_or_else(|| format!("Native inventory requires {file}:{path}; installation left the game untouched"))? as usize - 1;
            let actual = package.class_of(&package.exports[index]);
            if super::super::upk_package::strip(&actual) != expected {
                return Err(format!("Native inventory dependency {file}:{path} expected {expected}, found {actual}; installation left the game untouched"));
            }
        }
        if file == "Core.upk" {
            for (path, expected) in [("Object.EqualEqual_ObjectObject", 0xcf_u16), ("Object.NotEqual_ObjectObject", 0xce),
                ("Object.EqualEqual_StrStr", 0xcc), ("Object.NotEqual_StrStr", 0xc0), ("Object.Less_IntInt", 0x96)] {
                let index = package.find_object(path).filter(|index| *index > 0).ok_or_else(|| format!("Missing native operator {path}"))? as usize - 1;
                let export = &package.exports[index];
                let bytes = &package.image[export.serial_offset..export.serial_offset + export.serial_size];
                let code = Script::of_function(bytes)?;
                let at = 48 + code.len();
                let actual = bytes.get(at..at + 2).ok_or("Truncated native operator metadata")?;
                if u16::from_le_bytes(actual.try_into().unwrap()) != expected {
                    return Err(format!("Native operator {path} changed; live cosmetic installation left the game untouched"));
                }
            }
        }
    }
    Ok(())
}
thread_local! {
    static LOOP_SLOTS: std::cell::RefCell<std::collections::HashMap<String, usize>> = std::cell::RefCell::new(std::collections::HashMap::new());
    static OBJECTS: std::cell::RefCell<std::collections::HashMap<String, i32>> = std::cell::RefCell::new(std::collections::HashMap::new());
    static OWNER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Whether `saved` may call SAVED_HELPER. Only for hooks installed and removed together
    /// with it: chat, scoreboard and Lua patches outlive it, and are recognised by building
    /// their exact bytes again.
    static USE_SAVED_HELPER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
pub(super) fn raw(bytes: &[u8]) -> Script { Script::from_parts(bytes.to_vec(), 0) }
fn obj(p: &UpkPackage, path: &str) -> R<i32> {
    OWNER.with(|owner| { let identity = p as *const UpkPackage as usize; if owner.replace(identity) != identity { OBJECTS.with(|c| c.borrow_mut().clear()); } });
    if let Some(index) = OBJECTS.with(|c| c.borrow().get(&path.to_ascii_lowercase()).copied()) { return Ok(index); }
    let index = p.find_object(path).ok_or_else(|| format!("Live cosmetics requires {path}"))?;
    OBJECTS.with(|c| c.borrow_mut().insert(path.to_ascii_lowercase(), index));
    Ok(index)
}
pub(super) fn var(p: &UpkPackage, opcode: u8, path: &str) -> R<Script> {
    // The game resolves these while its classes are half loaded and crashes at startup.
    if path.starts_with("Default__") { return Err(format!("{path} must be found by path at run time, not referenced from a hook")); }
    let mut s = raw(&[opcode]); s.object(obj(p, path)?); Ok(s) }
pub(super) fn text(value: &str) -> Script { let mut s = raw(&[0x1f]); s.raw(value.as_bytes()).raw(&[0]); s }
fn path_text(value: &std::path::Path) -> Script {
    // Paths are repeated through hooks with a 64 KiB limit, so an ASCII one takes
    // the one-byte constant.
    let value = value.to_string_lossy();
    if value.is_ascii() { return text(&value); }
    let mut script = raw(&[0x34]);
    for character in value.encode_utf16().chain(std::iter::once(0)) { script.raw(&character.to_le_bytes()); }
    script
}
pub(super) fn int(value: i32) -> Script { let mut s = raw(&[0x1d]); s.raw(&value.to_le_bytes()); s }
pub(super) fn float(value: f32) -> Script { let mut s = raw(&[0x1e]); s.raw(&value.to_le_bytes()); s }
pub(super) fn native(op: u8, args: &[Script]) -> Script { let mut s = raw(&[op]); for a in args { s.append(a); } s.raw(&[0x16]); s }
// Core metadata: EqualEqual_ObjectObject = 0xcf; 0xcd is GotoState.
pub(super) fn object_eq(args: &[Script]) -> Script { native(0xcf, args) }
pub(super) fn cast(op: u8, value: Script) -> Script { let mut s = raw(&[0x38, op]); s.append(&value); s }
pub(super) fn call(p: &UpkPackage, function: &str, args: &[Script]) -> R<Script> {
    let mut s = var(p, 0x1c, function)?; for a in args { s.append(a); } s.raw(&[0x16]); Ok(s)
}
pub(super) fn virtual_call(p: &UpkPackage, function: &str, args: &[Script]) -> R<Script> {
    let name = p.names.iter().position(|n| n == function).ok_or_else(|| format!("Missing runtime function name {function}"))?;
    let mut s = raw(&[0x1b]); s.name(name as i32); for a in args { s.append(a); } s.raw(&[0x16]); Ok(s)
}
pub(super) fn context(p: &UpkPackage, target: Script, body: Script, property: Option<&str>) -> R<Script> {
    let mut s = raw(&[0x19, 0]); s.append(&target).raw(&u16::try_from(body.mem_size()).map_err(|_| "Context overflow")?.to_le_bytes());
    s.object(property.map(|path| obj(p, path)).transpose()?.unwrap_or(0)).raw(&[0]).append(&body); Ok(s)
}
pub(super) fn field(p: &UpkPackage, target: Script, path: &str) -> R<Script> { context(p, target, var(p, 0x01, path)?, Some(path)) }
pub(super) fn static_call(p: &UpkPackage, class: &str, body: Script, property: Option<&str>) -> R<Script> {
    let mut s = raw(&[0x5e, 0x12, 0, 0x20]); s.object(obj(p, class)?).raw(&u16::try_from(body.mem_size()).map_err(|_| "Static context overflow")?.to_le_bytes());
    s.object(property.map(|path| obj(p, path)).transpose()?.unwrap_or(0)).raw(&[0]).append(&body); Ok(s)
}
// 0x02: default variable, as DrawHUD reads GameData_TA's
pub(super) fn default_value(p: &UpkPackage, class: &str, property: &str) -> R<Script> {
    let mut body = raw(&[0x02]); body.object(obj(p, property)?); static_call(p, class, body, Some(property))
}
pub(super) fn dynamic(p: &UpkPackage, class: &str, target: Script) -> R<Script> { let mut s = var(p, 0x2e, class)?; s.append(&target); Ok(s) }
pub(super) fn assign(left: Script, right: Script) -> Script { let mut s = raw(&[0x0f]); s.append(&left).append(&right); s }
fn set_bool(p: &UpkPackage, target: Script, property: &str, enabled: bool) -> R<Script> {
    let mut bool_var = raw(&[0x2d]); bool_var.append(&var(p, 0x01, property)?);
    let mut s = raw(&[0x14]); s.append(&context(p, target, bool_var, Some(property))?).raw(&[if enabled { 0x27 } else { 0x28 }]); Ok(s)
}
pub(super) fn ret(value: Script) -> Script { let mut s = raw(&[0x04]); s.append(&value); s }
pub(super) fn guard(base: usize, condition: Script, body: Script) -> R<Script> {
    let end = u16::try_from(base + 3 + condition.mem_size() + body.mem_size()).map_err(|_| format!("Runtime branch overflow at {base} (condition {}, body {})", condition.mem_size(), body.mem_size()))?;
    let mut s = raw(&[0x07]); s.raw(&end.to_le_bytes()).append(&condition).append(&body); Ok(s)
}
pub(super) fn member(p: &UpkPackage, structure: &str, name: &str, target: Script, write: bool) -> R<Script> {
    let mut s = raw(&[0x35]); s.object(obj(p, &format!("{structure}.{name}"))?).object(obj(p, structure)?).raw(&[0, u8::from(write)]).append(&target); Ok(s)
}
pub(super) fn element(index: i32, array: Script) -> Script { let mut s = raw(&[0x57, 0, 0]); s.append(&int(index)).append(&array); s }
fn saved(p: &UpkPackage) -> R<Script> {
    if !USE_SAVED_HELPER.get() { return saved_inline(p); }
    static_call(p, "GameData_TA", call(p, SAVED_HELPER, &[])?, Some("GameData_TA.GetCurrentMapData.ReturnValue"))
}
/// SAVED_HELPER with only `return <the settings object>;` and the stock ending in it.
fn saved_helper(p: &UpkPackage) -> R<Vec<u8>> {
    let mut script = ret(saved_inline(p)?);
    script.append(&ret(var(p, 0x3a, "GameData_TA.GetCurrentMapData.ReturnValue")?)).raw(&[0x4c]);
    validate(&script, 0)?;
    let e = &p.exports[obj(p, SAVED_HELPER)? as usize - 1];
    function_payload(&p.image[e.serial_offset..e.serial_offset + e.serial_size], &script)
}
fn saved_inline(p: &UpkPackage) -> R<Script> {
    let engine = static_call(p, "Engine.Engine", call(p, "Engine.Engine.GetEngine", &[])?, Some("Engine.Engine.GetEngine.ReturnValue"))?;
    let player = dynamic(p, "LocalPlayer_TA", element(0, field(p, engine, "Engine.Engine.GamePlayers")?))?;
    let manager = field(p, player, "LocalPlayer_TA.SaveGameManager")?;
    let provider = field(p, manager, "SaveGameManager_TA.SaveObjectProvider")?;
    dynamic(p, "UISavedValues_TA", context(p, provider, call(p, "Core.ObjectProvider.Get", &[var(p, 0x20, "UISavedValues_TA")?])?, Some("Core.ObjectProvider.Get.ReturnValue"))?)
}
fn settings_ready(p: &UpkPackage) -> R<Script> {
    let engine = static_call(p, "Engine.Engine", call(p, "Engine.Engine.GetEngine", &[])?, Some("Engine.Engine.GetEngine.ReturnValue"))?;
    let players = field(p, engine, "Engine.Engine.GamePlayers")?;
    let mut count = raw(&[0x57, 1]); count.append(&players);
    let player = dynamic(p, "LocalPlayer_TA", element(0, players))?;
    let manager = field(p, player.clone(), "LocalPlayer_TA.SaveGameManager")?;
    let provider = field(p, manager.clone(), "SaveGameManager_TA.SaveObjectProvider")?;
    let valid = items::choose(native(0xce, &[provider, raw(&[0x2a])]), native(0xce, &[saved(p)?, raw(&[0x2a])]), raw(&[0x28]))?;
    let valid = items::choose(native(0xce, &[manager, raw(&[0x2a])]), valid, raw(&[0x28]))?;
    let valid = items::choose(native(0xce, &[player, raw(&[0x2a])]), valid, raw(&[0x28]))?;
    items::choose(native(0x97, &[count, int(0)]), valid, raw(&[0x28]))
}
pub(super) fn get_self(p: &UpkPackage, key: Script) -> R<Script> { call(p, "UISavedValues_TA.Get", &[cast(0x60, key)]) }
pub(super) fn set_self(p: &UpkPackage, key: &str, value: Script) -> R<Script> { call(p, "UISavedValues_TA.Set", &[cast(0x60, text(key)), value]) }
pub(super) fn get(p: &UpkPackage, key: &str) -> R<Script> { context(p, saved(p)?, get_self(p, text(key))?, Some("UISavedValues_TA.Get.ReturnValue")) }
fn get_dynamic(p: &UpkPackage, key: Script) -> R<Script> { context(p, saved(p)?, get_self(p, key)?, Some("UISavedValues_TA.Get.ReturnValue")) }
fn set_dynamic(p: &UpkPackage, key: Script, value: Script) -> R<Script> {
    context(p, saved(p)?, call(p, "UISavedValues_TA.Set", &[cast(0x60, key), value])?, None)
}
pub(super) fn set(p: &UpkPackage, key: &str, value: Script) -> R<Script> { context(p, saved(p)?, set_self(p, key, value)?, None) }
pub fn flag(p: &UpkPackage, key: &str) -> R<Script> {
    if matches!(key, "boost.rainbow" | "trail.rainbow") { return Ok(raw(&[0x28])); }
    Ok(native(0xcc, &[get(p, &format!("HbxLive.{key}"))?, text("1")]))
}
fn value(p: &UpkPackage, key: &str, min: f32, max: f32) -> R<Script> {
    virtual_call(p, "FClamp", &[cast(STRING_TO_FLOAT, get(p, &format!("HbxLive.{key}"))?), float(min), float(max)])
}
fn append_original(p: &UpkPackage, path: &str, build: impl FnOnce(usize) -> R<Script>) -> R<Vec<u8>> {
    let i = obj(p, path)? as usize - 1; let e = &p.exports[i]; let old = &p.image[e.serial_offset..e.serial_offset + e.serial_size];
    let mut s = Script::of_function(old)?;
    if !s.bytes().ends_with(&[0x04, 0x0b, 0x4c]) { return Err(format!("Unsupported function ending: {path}")); }
    let body = build(s.mem_size() - 3).map_err(|error| format!("{path}: {error}"))?;
    validate(&body, s.mem_size() - 3)?;
    s.insert_before_tail(3, &body); function_payload(old, &s)
}
/// Resolve the owning row from its current profile on every update. The
/// replicated PRI remains untouched, and remote/anonymized rows keep stock handling.
pub(super) fn local_title_payload(p: &UpkPackage, original: &[u8]) -> R<Vec<u8>> {
    title_wrapper(original, title_prefix(p)?)
}
fn title_wrapper(original: &[u8], prefix: Script) -> R<Vec<u8>> {
    function_payload(original, &prepend_checked(Script::of_function(original)?, prefix)?)
}
/// The local player's own title, then the ones other Hebnix players share.
fn title_prefix(p: &UpkPackage) -> R<Script> {
    let mut prefix = local_title_prefix(p)?;
    prefix.append(&titles::shared(p, prefix.mem_size())?);
    Ok(prefix)
}
/// Undo `local_title_payload`, or the wrapper from before titles were shared.
/// None unless `installed` is exactly one of them, which is checked by building
/// the wrapper again.
pub(super) fn strip_local_title(p: &UpkPackage, installed: &[u8]) -> Option<Vec<u8>> {
    [title_prefix(p), local_title_prefix(p)].into_iter().flatten().find_map(|prefix| strip_title_prefix(installed, prefix))
}
fn strip_title_prefix(installed: &[u8], prefix: Script) -> Option<Vec<u8>> {
    let script = Script::of_function(installed).ok()?;
    let rest = script.bytes().strip_prefix(prefix.bytes())?;
    let mut original = Script::from_parts(rest.to_vec(), script.refs().checked_sub(prefix.refs())?);
    for (offset, target) in checked_jumps(&original, prefix.mem_size()).ok()? {
        original.set_word(offset, u16::try_from(target.checked_sub(prefix.mem_size())?).ok()?);
    }
    let candidate = function_payload(installed, &original).ok()?;
    (title_wrapper(&candidate, prefix).ok()? == installed).then_some(candidate)
}
/// PRI_TA.ShouldAnonymize answering false: always, or while Unanonymize is on
/// when `live`. Chat, nameplates, avatars and the scoreboard all ask it.
fn reveal_prefix(p: &UpkPackage, live: bool) -> R<Script> {
    let shown = ret(raw(&[0x28]));
    if live { guard(0, flag(p, "scoreboard.names")?, shown) } else { Ok(shown) }
}
pub(super) fn reveal_payload(p: &UpkPackage, original: &[u8], live: bool) -> R<Vec<u8>> {
    title_wrapper(original, reveal_prefix(p, live)?)
}
/// Undo `reveal_payload`. None when `installed` holds neither form of it.
pub(super) fn strip_reveal(p: &UpkPackage, installed: &[u8]) -> Option<Vec<u8>> {
    [true, false].into_iter().filter_map(|live| reveal_prefix(p, live).ok())
        .find_map(|prefix| strip_title_prefix(installed, prefix))
}
fn local_title_prefix(p: &UpkPackage) -> R<Script> {
    let shell = var(p, 0x01, "ProjectX.GFxDataRow_X.Shell")?;
    let player = dynamic(p, "LocalPlayer_TA", field(p, shell, "ProjectX.GFxShell_X.Player")?)?;
    // ProfileLoadoutSave is registered with the player's profile, not the
    // global SaveGameManager provider (which only holds account-wide saves).
    let account = field(p, player.clone(), "LocalPlayer_TA.Profile")?;
    let provider = field(p, account.clone(), "Profile_TA.SaveObjectProvider")?;
    let profile = dynamic(p, "ProfileLoadoutSave_TA", context(p, provider.clone(),
        call(p, "Core.ObjectProvider.Get", &[var(p, 0x20, "ProfileLoadoutSave_TA")?])?,
        Some("Core.ObjectProvider.Get.ReturnValue"))?)?;
    let present = |value: Script| native(0xce, &[value, raw(&[0x2a])]);
    let mut valid = present(profile.clone());
    for owner in [provider, account, player] {
        valid = items::choose(present(owner), valid, raw(&[0x28]))?;
    }
    let local = raw(&[0x2d]).append(&var(p, 0x01, "GFxData_PRI_TA.bLocalPlayer")?).clone();
    let condition = items::choose(local, valid, raw(&[0x28]))?;
    let update = assign(var(p, 0x2b, "GFxData_PRI_TA.SetPlayerTitle.TitleId")?,
        field(p, profile, "ProfileLoadoutSave_TA.PlayerTitle")?);
    guard(0, condition, update)
}

fn store_cache(p: &UpkPackage, output: &Script) -> R<Script> {
    let condition = native(0xc0, &[output.clone(), get_self(p, text("HbxLiveCache"))?]);
    let yes = text("1"); let no = text("0");
    let mut changed = raw(&[0x45]);
    changed.append(&condition).raw(&(yes.mem_size() as u16).to_le_bytes()).append(&yes)
        .raw(&(no.mem_size() as u16).to_le_bytes()).append(&no);
    let mut code = set_self(p, "HbxLiveChanged", changed)?;
    // Change markers compare this short counter, never a copy of the settings:
    // every saved value is written into the account save.
    let count = get_self(p, text("HbxLiveGeneration"))?;
    let next = cast(FLOAT_TO_STRING, native(0xae, &[cast(STRING_TO_FLOAT, count.clone()), float(1.)]));
    code.append(&set_self(p, "HbxLiveGeneration", items::choose(native(0xcc, &[get_self(p, text("HbxLiveChanged"))?, text("1")]), next, count)?)?);
    code.append(&set_self(p, "HbxLiveCache", output.clone())?);
    Ok(code)
}
/// Short stamp of the current settings for change markers. The session token
/// keeps a marker saved by an earlier game session from matching.
pub(super) fn live_generation(p: &UpkPackage) -> R<Script> {
    Ok(native(0xf8, &[native(0xf8, &[items::control_session(p)?, text("#")]), get(p, "HbxLiveGeneration")?]))
}

/// Where a settings read keeps its answer while the return slot is emptied.
const VALUE: &str = "HbxLiveValue";
/// Empty a function's own string return slot after using it as scratch. The game
/// never frees that slot (it is an out parameter), so text left in it when the
/// function returns is lost for good: with the settings file, megabytes per second.
pub(super) fn release(slot: &Script) -> Script { assign(slot.clone(), text("")) }

/// The settings part of the Get hook: reload the file, check for a quit request
/// and answer `HbxLive.` keys.
fn settings_lookup(p: &UpkPackage, base: usize, settings_path: &std::path::Path, control_path: &std::path::Path) -> R<Script> {
    let mut s = Script::new();
    let key = cast(0x57, var(p, 0x2b, "UISavedValues_TA.Get.Key")?);
    let output = var(p, 0x2b, "UISavedValues_TA.Get.ReturnValue")?;
    let index = var(p, 0x2b, "UISavedValues_TA.Get.Idx")?;
    let finish = |value: Script| { let mut s = release(&output); s.append(&ret(value)); s };
    let mut refresh = assign(output.clone(), text(""));
    let loader = virtual_call(p, "LoadFileToString", &[path_text(settings_path), output.clone()])?;
    refresh.append(&static_call(p, "Core.FileSystem", loader, None)?);
    refresh.append(&assign(output.clone(), native(0xc9, &[output.clone(), text("\r"), text(""), raw(&[0x48])])));
    let valid_header = native(0xcc, &[virtual_call(p, "Left", &[output.clone(), int(19)])?, text("\nHbxLive.version=1\n")]);
    // Invalid/missing/truncated files replace the cache with empty defaults.
    let mut invalid = assign(output.clone(), text(""));
    invalid.append(&store_cache(p, &output)?).append(&finish(text("")));
    refresh.append(&guard(base + s.mem_size() + 3 + native(0xcc, &[key.clone(), text("HbxLive.refresh")]).mem_size() + refresh.mem_size(), native(0x81, &[valid_header]), invalid)?);
    let mut invalidate = assign(output.clone(), text(""));
    invalidate.append(&store_cache(p, &output)?).append(&finish(text("")));
    let refresh_base = base + s.mem_size() + 3 + native(0xcc, &[key.clone(), text("HbxLive.refresh")]).mem_size();
    let footer = virtual_call(p, "InStr", &[output.clone(), text("\nHbxLive.end=1\n")])?;
    refresh.append(&guard(refresh_base + refresh.mem_size(), native(0x9a, &[footer, int(-1)]), invalidate.clone())?);
    refresh.append(&guard(refresh_base + refresh.mem_size(), native(0x81, &[native(0x96, &[native(0xef, &[output.clone()]), int(super::MAX_FILE as i32 + 1)])]), invalidate)?);
    refresh.append(&store_cache(p, &output)?).append(&finish(text("")));
    s.append(&guard(base + s.mem_size(), native(0xcc, &[key.clone(), text("HbxLive.refresh")]), refresh)?);
    // A fixed, one-shot quit request lets the game exit itself when Windows
    // denies TerminateProcess. The file cannot supply an arbitrary command.
    let request_key = native(0xcc, &[key.clone(), text("HbxControl.quit")]);
    let at = base + s.mem_size();
    let start_control = at + 3 + request_key.mem_size();
    let mut control = assign(output.clone(), text(""));
    control.append(&static_call(p, "Core.FileSystem", virtual_call(p, "LoadFileToString", &[path_text(control_path), output.clone()])?, None)?);
    let session = items::control_session(p)?;
    let request_prefix = native(0xf8, &[native(0xf8, &[text("quit:"), session.clone()]), text(":")]);
    let prefix_ok = items::choose(native(0xc0, &[session, text("")]),
        native(0xcc, &[virtual_call(p, "Left", &[output.clone(), native(0xef, &[request_prefix.clone()])])?, request_prefix]), raw(&[0x28]))?;
    let short = native(0x96, &[native(0xef, &[output.clone()]), int(81)]);
    let fresh = native(0xc0, &[output.clone(), get_self(p, text("HbxQuitLast"))?]);
    let valid = items::choose(prefix_ok, items::choose(short, fresh, raw(&[0x28]))?, raw(&[0x28]))?;
    let mut accept = set_self(p, "HbxQuitLast", output.clone())?;
    accept.append(&finish(text("1")));
    control.append(&guard(start_control + control.mem_size(), valid, accept)?).append(&finish(text("0")));
    s.append(&guard(at, request_key, control)?);
    let prefix = native(0xcc, &[virtual_call(p, "Left", &[key.clone(), int(8)])?, text("HbxLive.")]);
    let mut parse = assign(output.clone(), get_self(p, text("HbxLiveCache"))?);
    let needle = native(0xf8, &[native(0xf8, &[text("\n"), key]), text("=")]);
    parse.append(&assign(index.clone(), virtual_call(p, "InStr", &[output.clone(), needle.clone()])?));
    let body_base = base + s.mem_size() + 3 + prefix.mem_size();
    parse.append(&guard(body_base + parse.mem_size(), native(0x9a, &[index.clone(), int(-1)]), finish(text("0")))?);
    // Include the newline after a maximum-length player name. Reading only 32
    // characters lost that delimiter and Left(..., -1) discarded the value.
    parse.append(&assign(output.clone(), virtual_call(p, "Mid", &[output.clone(), native(0x92, &[index, native(0xef, &[needle])]), int(256)])?));
    parse.append(&assign(output.clone(), virtual_call(p, "Left", &[output.clone(), virtual_call(p, "InStr", &[output.clone(), text("\n")])?])?));
    // The value has to outlive the slot, so it is returned from a plain saved value.
    parse.append(&set_self(p, VALUE, output.clone())?);
    let value = get_self(p, text(VALUE))?;
    let key_name = cast(0x57, var(p, 0x2b, "UISavedValues_TA.Get.Key")?);
    let decal = native(0xcc, &[virtual_call(p, "Left", &[key_name.clone(), int(20)])?, text("HbxLive.decal-asset.")]);
    parse.append(&guard(body_base + parse.mem_size(), decal, finish(value.clone()))?);
    // Asset paths are text, not numeric cosmetic parameters. Without this
    // branch the carrier's first letter is rejected and the hook receives 0.
    let ball_texture = native(0xcc, &[key_name.clone(), text("HbxLive.ball-texture")]);
    parse.append(&guard(body_base + parse.mem_size(), ball_texture, finish(value.clone()))?);
    let boost_texture = native(0xcc, &[virtual_call(p, "Left", &[key_name.clone(), int(20)])?, text("HbxLive.boost-meter.")]);
    parse.append(&guard(body_base + parse.mem_size(), boost_texture, finish(value.clone()))?);
    let player_name = native(0xcc, &[key_name.clone(), text("HbxLive.player-name")]);
    let bounded_name = virtual_call(p, "Left", &[value.clone(), int(crate::config::MAX_NAME_LENGTH as i32)])?;
    parse.append(&guard(body_base + parse.mem_size(), player_name, finish(bounded_name))?);
    let binding = native(0xcc, &[virtual_call(p, "Left", &[key_name, int(13)])?, text("HbxLive.bind.")]);
    parse.append(&guard(body_base + parse.mem_size(), binding, finish(value.clone()))?);
    // Accept only a bounded decimal representation, so NaN/Inf and arbitrary
    // strings can never reach rotation, translation or material parameters.
    let index = var(p, 0x2b, "UISavedValues_TA.Get.Idx")?;
    parse.append(&assign(index.clone(), int(0)));
    let loop_start = body_base + parse.mem_size();
    let ch = virtual_call(p, "Mid", &[output.clone(), index.clone(), int(1)])?;
    let invalid = native(0x9a, &[virtual_call(p, "InStr", &[text("0123456789.-"), ch])?, int(-1)]);
    let condition = native(0x96, &[index.clone(), native(0xef, &[output.clone()])]);
    let mut loop_body = guard(loop_start + 3 + condition.mem_size(), invalid, finish(text("0")))?;
    loop_body.append(&assign(index.clone(), native(0x92, &[index, int(1)]))).raw(&[0x06]).raw(&u16::try_from(loop_start).map_err(|_| "Parse loop overflow")?.to_le_bytes());
    parse.append(&guard(loop_start, condition, loop_body)?).append(&finish(value));
    s.append(&guard(base + s.mem_size(), prefix, parse)?);
    Ok(s)
}

fn getter(p: &UpkPackage, settings_path: &std::path::Path, control_path: &std::path::Path) -> R<Vec<u8>> {
    let path = TARGETS[0]; let i = obj(p, path)? as usize - 1; let e = &p.exports[i]; let old = &p.image[e.serial_offset..e.serial_offset + e.serial_size];
    let mut s = Script::of_function(old)?;
    // Preserve the stock array lookup, its return and all original jump offsets.
    let n = s.len();
    if n < 10 || s.bytes()[n - 10..n - 7] != [0x04, 0x1f, 0] { return Err("Saved-value getter is already modified or unsupported".into()); }
    s.cut(n - 10, 10, 1);
    let (start, start_refs, start_memory) = (s.len(), s.refs(), s.mem_size());
    let key = cast(0x57, var(p, 0x2b, "UISavedValues_TA.Get.Key")?);
    // Bootstrap transient state without persisting a saved-value key. Otherwise
    // the original lookup would bypass this branch on the next game session.
    let init = native(0xcc, &[key.clone(), text("HbxControl.init")]);
    let at = s.mem_size();
    let mut initialize = items::ensure_holder(p, at + 3 + init.mem_size())?;
    initialize.append(&ret(text("")));
    s.append(&guard(at, init, initialize)?);
    let ball_refresh = native(0xcc, &[key.clone(), text("HbxBall.refresh")]);
    let at = s.mem_size();
    // Get is near UE3's 16-bit branch limit. Keep only this forwarding call in
    // it and run the material body in the separate Contains script function.
    let mut ball = raw(&[0x0e]);
    ball.object(obj(p, "UISavedValues_TA.Contains.ReturnValue")?).append(&call(p, "UISavedValues_TA.Contains", &[cast(0x60, text("HbxBall.run"))])?);
    ball.append(&ret(text("")));
    s.append(&guard(at, ball_refresh, ball)?);
    let binding = native(0xcc, &[key.clone(), text("HbxAnimation.bind")]);
    let at = s.mem_size();
    let mut bind = animation::register(p, at + 3 + binding.mem_size())?;
    bind.append(&ret(text("")));
    s.append(&guard(at, binding, bind)?);
    let maintain = native(0xcc, &[key.clone(), text("HbxRegistry.maintain")]);
    let at = s.mem_size();
    let mut maintenance = items::maintenance(p, at + 3 + maintain.mem_size(), cast(STRING_TO_FLOAT, get_self(p, text("HbxRegistryTime"))?))?;
    maintenance.append(&ret(text("")));
    s.append(&guard(at, maintain, maintenance)?);
    let wheels = native(0xcc, &[key.clone(), text("HbxWheel.refresh")]);
    let at = s.mem_size();
    let mut update = refresh_wheel_colours(p, at + 3 + wheels.mem_size())?;
    update.append(&ret(text("")));
    s.append(&guard(at, wheels, update)?);
    // Keep the shared name update out of both PlayerTick functions. Absolute
    // UnrealScript branch targets must fit in 16 bits, even on 64-bit builds.
    let player_name = native(0xcc, &[key.clone(), text("HbxPlayerName.refresh")]);
    let at = s.mem_size();
    // The poll asks for the name right after a session starts, ahead of all cosmetic work.
    let mut update = saved_keys::start_self(p)?;
    update.append(&apply_player_name(p, at + 3 + player_name.mem_size() + update.mem_size())?);
    update.append(&ret(text("")));
    s.append(&guard(at, player_name, update)?);
    let settings = settings_lookup(p, s.mem_size(), settings_path, control_path)?;
    s.append(&settings);
    s.append(&ret(text(""))).raw(&[0x04, 0x3a]).object(obj(p, "UISavedValues_TA.Get.ReturnValue")?).raw(&[0x4c]);
    validate(&Script::from_parts(s.bytes()[start..].to_vec(), s.refs() - start_refs), start_memory)?;
    function_payload(old, &s)
}

fn validate(script: &Script, base: usize) -> R<()> { checked_jumps(script, base).map(|_| ()) }
fn checked_jumps(script: &Script, base: usize) -> R<Vec<(usize, usize)>> {
    struct Check<'a> { b: &'a [u8], at: usize, refs: usize, base: usize, branches: Vec<(usize, usize)>, starts: Vec<usize>,
        /// Reading the array of a native foreach, and where that array's own context skips to.
        looping: bool, loop_end: Option<usize> }
    impl Check<'_> {
        fn take(&mut self, n: usize) -> R<&[u8]> {
            let end = self.at.checked_add(n).ok_or("Bytecode overflow")?;
            let bytes = self.b.get(self.at..end).ok_or("Truncated live bytecode")?;
            self.at = end; Ok(bytes)
        }
        fn reference(&mut self) -> R<()> { self.take(4)?; self.refs += 1; Ok(()) }
        fn position(&self) -> usize { self.base + self.at + 4 * self.refs }
        fn expr(&mut self, depth: usize) -> R<()> {
            if depth > 96 { return Err("Live bytecode nesting limit exceeded".into()); }
            let at = self.at;
            match self.take(1)?[0] {
                // EX_DefaultVariable (02), used by the stock preview tick for
                // PhysicsConfig defaults, has the same property operand.
                0x01 | 0x02 | 0x20 | 0x2b | 0x3a | 0x46 => self.reference()?,
                0x04 | 0x5e => self.expr(depth + 1)?,
                0x2d => {
                    // BoolVariable's operand is a variable selector, not a
                    // general expression. A Context here makes the VM treat
                    // bytecode bytes as a UBoolProperty pointer and crash.
                    if !matches!(self.b.get(self.at), Some(0x01 | 0x02 | 0x2b | 0x35 | 0x46)) {
                        return Err(format!("Invalid boolean variable operand at {at}"));
                    }
                    self.expr(depth + 1)?;
                },
                0x11 => { for _ in 0..5 { self.expr(depth + 1)?; } },
                0x1a => { self.expr(depth + 1)?; self.expr(depth + 1)?; },
                0x0f | 0x14 => { self.expr(depth + 1)?; self.expr(depth + 1)?; },
                // Runs an expression, then yields a variable: the start of a stock
                // for loop, or a call's omitted out parameter.
                0x5b => { self.expr(depth + 1)?; self.expr(depth + 1)?; },
                0x0e => { self.reference()?; self.expr(depth + 1)?; },
                0x06 => { let offset = self.at; let target = u16::from_le_bytes(self.take(2)?.try_into().unwrap()); self.branches.push((offset, target as usize)); },
                0x07 => { let offset = self.at; let target = u16::from_le_bytes(self.take(2)?.try_into().unwrap()); self.branches.push((offset, target as usize)); self.expr(depth + 1)?; },
                0x2f => {
                    self.expr(depth + 1)?;
                    let offset = self.at;
                    let target = u16::from_le_bytes(self.take(2)?.try_into().unwrap());
                    self.branches.push((offset, target as usize));
                },
                0x30 | 0x31 => {}, // IteratorPop / IteratorNext
                0x12 | 0x19 => {
                    let looping = std::mem::take(&mut self.looping);
                    self.take(1)?; self.expr(depth + 1)?;
                    let skip = u16::from_le_bytes(self.take(2)?.try_into().unwrap()) as usize;
                    self.reference()?; self.take(1)?;
                    let start = self.position(); self.expr(depth + 1)?;
                    if self.position() - start != skip {
                        // A missing object skips the whole loop, including the pop that ends it.
                        if !looping { return Err(format!("Live context skip mismatch at {at}")); }
                        self.loop_end = Some(start + skip);
                    }
                },
                // EX_Skip carries a relative span around one expression (stock
                // short-circuit arguments). Prepending code leaves that span unchanged.
                0x18 => { self.take(2)?; self.expr(depth + 1)?; },
                0x1b => { self.take(8)?; self.params(depth + 1)?; },
                0x1c => { self.reference()?; self.params(depth + 1)?; },
                0x1d | 0x1e => { self.take(4)?; },
                0x21 => { self.take(8)?; },
                0x43 => { self.take(8)?; self.reference()?; }, // delegate name and property
                0x1f => while self.take(1)?[0] != 0 {},
                0x34 => while self.take(2)? != [0, 0] {},
                0x24 | 0x2c => { self.take(1)?; },
                0x2e => { self.reference()?; self.expr(depth + 1)?; },
                0x35 => {
                    self.reference()?; self.reference()?;
                    let flags = self.take(2)?;
                    if flags[0] == 0 && matches!(self.b.get(self.at), Some(0x1b | 0x1c | 0x45)) {
                        return Err(format!("Struct temporary requires a result buffer at {at}"));
                    }
                    self.expr(depth + 1)?;
                },
                0x38 => { self.take(1)?; self.expr(depth + 1)?; },
                // Struct initialiser, as in GFxData_Garage_TA.EquipProduct: assignments, then the local they fill.
                0x42 => { self.take(1)?; self.reference()?; self.take(8)?; self.params(depth + 1)?; }, // delegate call
                0x44 => { self.expr(depth + 1)?; self.expr(depth + 1)?; }, // delegate assignment
                0x54 => { self.params(depth + 1)?; self.expr(depth + 1)?; },
                0x45 => {
                    self.expr(depth + 1)?;
                    for _ in 0..2 {
                        let skip = u16::from_le_bytes(self.take(2)?.try_into().unwrap()) as usize;
                        let start = self.position(); self.expr(depth + 1)?;
                        if self.position() - start != skip { return Err("Conditional memory size mismatch".into()); }
                    }
                },
                0x57 => {
                    match self.take(1)?[0] {
                        4 => { // native array Find(value), as used on PressedKeys
                            self.expr(depth + 1)?; self.take(1)?;
                            let skip = u16::from_le_bytes(self.take(2)?.try_into().unwrap()) as usize;
                            let start = self.position(); self.expr(depth + 1)?;
                            if self.take(1)? != [0x16] || self.position() - start != skip {
                                return Err("Native array find memory size mismatch".into());
                            }
                        },
                        0 => { self.take(1)?; self.expr(depth + 1)?; self.expr(depth + 1)?; },
                        1 => self.expr(depth + 1)?,
                        0x0a => { // native array foreach: array, element, index, where it ends
                            self.looping = true; self.expr(depth + 1)?; self.looping = false;
                            let end = self.loop_end.take();
                            for _ in 0..2 { self.expr(depth + 1)?; }
                            let offset = self.at;
                            let target = u16::from_le_bytes(self.take(2)?.try_into().unwrap());
                            if end.is_some_and(|end| end != target as usize + 1) { return Err(format!("Native foreach skips to {end:?}, not its end {target}")); }
                            self.branches.push((offset, target as usize));
                        },
                        3 => { self.expr(depth + 1)?; self.params(depth + 1)?; }, // native array Remove(index, count)
                        5 => {
                            self.expr(depth + 1)?; self.take(1)?;
                            let skip = u16::from_le_bytes(self.take(2)?.try_into().unwrap()) as usize;
                            let start = self.position(); self.expr(depth + 1)?; self.expr(depth + 1)?;
                            if self.take(1)? != [0x16] || self.position() - start != skip {
                                return Err("Native struct lookup memory size mismatch".into());
                            }
                        },
                        0x29 => { // native array Filter(delegate), as used by ValidateLoadouts
                            self.expr(depth + 1)?;
                            let skip = u16::from_le_bytes(self.take(2)?.try_into().unwrap()) as usize;
                            let start = self.position(); self.expr(depth + 1)?;
                            if self.take(1)? != [0x16] || self.position() - start != skip {
                                return Err("Native array filter memory size mismatch".into());
                            }
                        },
                        _ => return Err("Unexpected array expression".into()),
                    }
                },
                0x0b | 0x17 | 0x25..=0x28 | 0x2a | 0x48 | 0x4c => {},
                0xcd => return Err("GotoState is not an object comparison; refusing unsafe cosmetic bytecode".into()),
                // Extended natives: SetLocation is 71 0b, SetRotation 71 2b.
                0x71 => { self.take(1)?; self.params(depth + 1)?; },
                0x80..=0xff => self.params(depth + 1)?,
                op => return Err(format!("Unsupported live bytecode {op:02x} at {at}")),
            }
            Ok(())
        }
        fn params(&mut self, depth: usize) -> R<()> {
            while self.b.get(self.at) != Some(&0x16) { self.expr(depth + 1)?; }
            self.take(1)?; Ok(())
        }
    }
    let mut check = Check { b: script.bytes(), at: 0, refs: 0, base, branches: vec![], starts: vec![], looping: false, loop_end: None };
    while check.at < check.b.len() { check.starts.push(check.position()); check.expr(0)?; }
    check.starts.push(check.position());
    if check.refs != script.refs() { return Err("Live bytecode reference count mismatch".into()); }
    if let Some((_, target)) = check.branches.iter().find(|(_, target)| !check.starts.contains(target)) { return Err(format!("Live branch target {target} is not an instruction boundary")); }
    Ok(check.branches)
}
/// Insert a private fast path without invalidating the original absolute jumps.
fn prefix_original(p: &UpkPackage, path: &str, prefix: Script) -> R<Vec<u8>> {
    let export = &p.exports[obj(p, path)? as usize - 1];
    let old = &p.image[export.serial_offset..export.serial_offset + export.serial_size];
    let script = prepend_checked(Script::of_function(old)?, prefix)?;
    function_payload(old, &script)
}
fn prepend_checked(mut original: Script, prefix: Script) -> R<Script> {
    for (offset, target) in checked_jumps(&original, 0)? {
        original.set_word(offset, u16::try_from(target + prefix.mem_size()).map_err(|_| "Prefixed native branch overflow")?);
    }
    let mut script = prefix;
    script.append(&original);
    validate(&script, 0)?;
    Ok(script)
}
fn wheel(p: &UpkPackage, base: usize) -> R<Script> {
    let local = raw(&[0x2d]).append(&var(p, 0x01, "CarMeshComponentBase_TA.bLocalPlayer")?).clone();
    let condition = items::choose(settings_ready(p)?, local, raw(&[0x28]))?;
    let mut body = Script::new();
    for i in 0..4 {
        let array = element(i, var(p, 0x01, "CarMeshComponent_TA.WheelControls")?);
        // The offset goes on a bone above the spinning one, so the brake caliper
        // follows the wheel: the steering bone in front, the suspension bone behind.
        let carrier = if i < 2 { "SteerControl" } else { "TranslationControl" };
        let carrier = member(p, "CarMeshComponent_TA.WheelSkelControlSet", carrier, array.clone(), false)?;
        let translation = member(p, "CarMeshComponent_TA.WheelSkelControlSet", "TranslationControl", array, false)?;
        let sign = if i % 2 == 0 { 1. } else { -1. };
        let mut rotate = set_bool(p, translation.clone(), "Engine.SkelControlSingleBone.bApplyRotation", true)?;
        rotate.append(&set_bool(p, translation.clone(), "Engine.SkelControlSingleBone.bAddRotation", true)?);
        rotate.append(&assign(field(p, translation.clone(), "Engine.SkelControlSingleBone.BoneRotationSpace")?, raw(&[0x24, 2])));
        let rotation = field(p, translation.clone(), "Engine.SkelControlSingleBone.BoneRotation")?;
        rotate.append(&assign(member(p, "Core.Object.Rotator", "Roll", rotation, true)?, cast(0x44, native(0xab, &[value(p, "camber", -30., 30.)?, float(sign * 65536. / 360.)]))));
        let mut move_wheel = assign(field(p, carrier.clone(), "Engine.SkelControlSingleBone.BoneTranslationSpace")?, raw(&[0x24, 2]));
        move_wheel.append(&set_bool(p, carrier.clone(), "Engine.SkelControlSingleBone.bApplyTranslation", true)?);
        move_wheel.append(&set_bool(p, carrier.clone(), "Engine.SkelControlSingleBone.bAddTranslation", true)?);
        let pos = field(p, carrier.clone(), "Engine.SkelControlSingleBone.BoneTranslation")?;
        move_wheel.append(&assign(member(p, "Core.Object.Vector", "Y", pos.clone(), true)?, native(0xab, &[value(p, "lateral", -15., 15.)?, float(sign)])));
        move_wheel.append(&assign(member(p, "Core.Object.Vector", "Z", pos, true)?, value(p, "vertical", -15., 15.)?));
        let mut count = raw(&[0x57, 1]); count.append(&var(p, 0x01, "CarMeshComponent_TA.WheelControls")?);
        let present = native(0x97, &[count, int(i)]);
        let at = base + 3 + condition.mem_size() + body.mem_size();
        let inner = at + 3 + present.mem_size();
        let mut update = guard(inner, native(0xce, &[translation, raw(&[0x2a])]), rotate)?;
        update.append(&guard(inner + update.mem_size(), native(0xce, &[carrier, raw(&[0x2a])]), move_wheel)?);
        body.append(&guard(at, present, update)?);
    }
    guard(base, condition, body)
}
/// Live paints for a body's lamps, and the material parameters that colour them.
const LIGHTS: [(&str, &str); 2] = [("headlights", "HeadlightColor"), ("taillights", "TailLightColor")];
fn materials(p: &UpkPackage, base: usize) -> R<Script> {
    let local = items::choose(settings_ready(p)?, raw(&[0x2d]).append(&var(p, 0x01, "CarMeshComponentBase_TA.bLocalPlayer")?).clone(), raw(&[0x28]))?;
    let mut body = Script::new();
    for (key, color, full) in [("primary", "TeamColor", "TeamColorFull"), ("secondary", "CustomColor", "CustomColorFull"), ("trim", "TrimColor", "TrimColorFull"), ("wheels", "CustomColor", "CustomColorFull")] {
        let enabled = flag(p, &format!("{key}.enabled"))?;
        let wheel_pass = native(0xcc, &[get(p, "HbxWheelColourPass")?, text("1")]);
        let pass = if key == "wheels" { wheel_pass } else { native(0x81, &[wheel_pass]) };
        let condition = enabled;
        // SetMaterialColors is also the first update after a loadout/settings
        // change. Use the live expression here so primary and trim do not sit
        // on their fixed fallback until a later animation binding is reached.
        let rgb = paint_rgb(p, key)?;
        let apply = call(p, "CarMeshComponentBase_TA.SetMaterialColorParams", &[
            var(p, 0x2b, "CarMeshComponentBase_TA.SetMaterialColors.MatInst")?, rgb,
            cast(0x60, text(color)), cast(0x60, text(full)),
        ])?;
        let start = base + 3 + local.mem_size() + body.mem_size();
        let apply = guard(start + 3 + condition.mem_size(), pass.clone(), apply)?;
        body.append(&guard(start, condition, apply)?);
        let start = base + 3 + local.mem_size() + body.mem_size();
        let mut bind = Script::new();
        bind.append(&animation::bind(p, raw(&[0x17]), var(p, 0x2b, "CarMeshComponentBase_TA.SetMaterialColors.MatInst")?, text(key), cast(0x60, text(color)), Some(full))?);
        body.append(&guard(start, items::choose(flag(p, &format!("{key}.enabled"))?, pass, raw(&[0x28]))?, bind)?);
    }
    // Lamp colours are plain parameters of the body's own materials. A body
    // without them ignores the write. Brightness scales the colour, on top of
    // the brightness the body has.
    for (key, parameter) in LIGHTS {
        let start = base + 3 + local.mem_size() + body.mem_size();
        let enabled = flag(p, &format!("{key}.enabled"))?;
        let car = native(0x81, &[native(0xcc, &[get(p, "HbxWheelColourPass")?, text("1")])]);
        let instance = var(p, 0x2b, "CarMeshComponentBase_TA.SetMaterialColors.MatInst")?;
        let mut apply = context(p, dynamic(p, "Engine.MaterialInstanceConstant", instance.clone())?,
            call(p, "Engine.MaterialInstanceConstant.SetVectorParameterValue", &[cast(0x60, text(parameter)), light_rgb(p, key)?])?, None)?;
        apply.append(&animation::bind(p, raw(&[0x17]), instance, text(key), cast(0x60, text(parameter)), None)?);
        body.append(&guard(start, items::choose(enabled, car, raw(&[0x28]))?, apply)?);
    }
    // The material callback binds colours; the scheduled change pass owns
    // item reconciliation and native paint replay.
    // Paint replay lives in ApplyColorsToCar, once per change rather than once
    // per material callback. This callback only binds existing MICs.
    let start = base + 3 + local.mem_size() + body.mem_size();
    body.append(&decals::speed(p, start, var(p, 0x2b, "CarMeshComponentBase_TA.SetMaterialColors.MatInst")?)?);
    guard(base, local, body)
}
fn rgb(p: &UpkPackage, key: &str) -> R<Script> {
    call(p, "Core.Object.MakeLinearColor", &[value(p, &format!("{key}.r"), 0., 1.)?, value(p, &format!("{key}.g"), 0., 1.)?, value(p, &format!("{key}.b"), 0., 1.)?, float(1.)])
}
// Keep channel expressions scalar: projecting a member from a temporary struct
// without a VM temporary buffer makes native MakeLinearColor write to null.
fn paint_channel(p: &UpkPackage, key: &str, index: usize) -> R<Script> {
    let rainbow = rainbow_channel(p, key, index)?;
    let fixed = value(p, &format!("{key}.{}", ["r", "g", "b"][index]), 0., 1.)?;
    let mut result = raw(&[0x45]);
    result.append(&flag(p, &format!("{key}.rainbow"))?)
        .raw(&u16::try_from(rainbow.mem_size()).map_err(|_| "Rainbow expression overflow")?.to_le_bytes()).append(&rainbow)
        .raw(&u16::try_from(fixed.mem_size()).map_err(|_| "Colour expression overflow")?.to_le_bytes()).append(&fixed);
    Ok(result)
}
/// The animated colour of a rainbow-capable paint, as `gradients` last wrote it.
pub(super) fn rainbow_channel(p: &UpkPackage, key: &str, index: usize) -> R<Script> {
    Ok(cast(STRING_TO_FLOAT, get(p, &format!("HbxGrad.{key}.{}", ["r", "g", "b"][index]))?))
}
/// The stock rainbow: three phase-shifted sines with a six second period.
fn sine_channel(time: Script, index: usize) -> Script {
    let phase = [0., -std::f32::consts::TAU / 3., std::f32::consts::TAU / 3.][index];
    native(0xae, &[float(0.5), native(0xab, &[float(0.5), native(0xbb, &[native(0xae, &[native(0xab, &[time, float(std::f32::consts::TAU / 6.)]), float(phase)])])])])
}
/// `HbxGradient.run` key for the Clear hook.
const GRADIENT_RUN: &str = "HbxGradient.run";
/// Ask the Clear hook to write this frame's rainbow colours. Called after each
/// HbxRainbowTime update, so every reader of `rainbow_channel` sees one time.
fn run_gradients(p: &UpkPackage) -> R<Script> {
    context(p, saved(p)?, call(p, "UISavedValues_TA.Clear", &[cast(0x60, text(GRADIENT_RUN))])?, None)
}
/// Run a Contains-hook dispatch by key, discarding its result.
fn run_contains(p: &UpkPackage, key: &str) -> R<Script> {
    let mut run = raw(&[0x0e]);
    run.object(obj(p, "UISavedValues_TA.Contains.ReturnValue")?).append(&context(p, saved(p)?,
        call(p, "UISavedValues_TA.Contains", &[cast(0x60, text(key))])?, Some("UISavedValues_TA.Contains.ReturnValue"))?);
    Ok(run)
}
/// Appended to UISavedValues_TA.Clear: write `HbxGrad.<key>.<r|g|b>` for each rainbow paint. A custom
/// rainbow walks the sampled gradient over the same six second period as the
/// stock sine rainbow, blending from its last sample back to its first.
fn gradients(p: &UpkPackage, base: usize) -> R<Script> {
    let key = cast(0x57, var(p, 0x2b, "UISavedValues_TA.Clear.Key")?);
    let requested = native(0xcc, &[key, text(GRADIENT_RUN)]);
    let start = base + 3 + requested.mem_size();
    let saved_float = |name: &str| -> R<Script> { Ok(cast(STRING_TO_FLOAT, get_self(p, text(name))?)) };
    let samples = super::GRADIENT_SAMPLES as f32;
    // 0xaf: Subtract_FloatFloat; casts 0x44/0x3f: FloatToInt/IntToFloat truncate.
    let truncate = |value: Script| cast(0x3f, cast(0x44, value));
    let wrap = |value: Script| native(0xaf, &[value.clone(), native(0xab, &[truncate(native(0xab, &[value, float(1. / samples)])), float(samples)])]);
    // Settings reads parse the whole settings file. Copy what this runs on into
    // plain keys once per settings change, never per frame.
    let generation = get_self(p, text("HbxLiveGeneration"))?;
    let stale = native(0xc0, &[generation.clone(), get_self(p, text("HbxGradGeneration"))?]);
    let mut copy = set_self(p, "HbxGradGeneration", generation)?;
    // The rainbow clock runs at speed / default speed. Clamped, so a file
    // without the key ("0") runs slowly rather than freezing.
    copy.append(&set_self(p, "HbxGradSpeed", cast(FLOAT_TO_STRING,
        virtual_call(p, "FClamp", &[saved_float("HbxLive.rainbow-speed")?, float(1.), float(20.)])?))?);
    for paint in super::RAINBOW_KEYS {
        // A missing gsamples reads "0", which is how a stock rainbow is told apart.
        for (from, to) in [("rainbow", "On"), ("gsamples", "Samples")] {
            copy.append(&set_self(p, &format!("HbxGrad{to}.{paint}"), get_self(p, text(&format!("HbxLive.{paint}.{from}")))?)?);
        }
    }
    for (key, _) in LIGHTS { copy.append(&set_self(p, &format!("HbxGradStrength.{key}"), get_self(p, text(&format!("HbxLive.{key}.strength")))?)?); }
    let mut body = guard(start, stale, copy)?;
    body.append(&set_self(p, "HbxRainbowPhase", cast(FLOAT_TO_STRING, native(0xab, &[saved_float("HbxRainbowTime")?,
        native(0xab, &[saved_float("HbxGradSpeed")?, float(1. / super::DEFAULT_RAINBOW_SPEED as f32)])])))?);
    // Position and offsets are stored once per run instead of per channel.
    body.append(&set_self(p, "HbxGradientPos", cast(FLOAT_TO_STRING,
        wrap(native(0xab, &[saved_float("HbxRainbowPhase")?, float(samples / 6.)]))))?);
    // Wrap again: the string round trip can round 15.9999 up to 16.
    let position = wrap(saved_float("HbxGradientPos")?);
    let whole = truncate(position.clone());
    body.append(&set_self(p, "HbxGradientFrac", cast(FLOAT_TO_STRING, native(0xaf, &[position, whole.clone()])))?);
    body.append(&set_self(p, "HbxGradientA", cast(FLOAT_TO_STRING, native(0xab, &[whole.clone(), float(9.)])))?);
    body.append(&set_self(p, "HbxGradientB", cast(FLOAT_TO_STRING,
        native(0xab, &[wrap(native(0xae, &[whole, float(1.)])), float(9.)])))?);
    for paint in super::RAINBOW_KEYS {
        let rainbow = native(0xcc, &[get_self(p, text(&format!("HbxGradOn.{paint}")))?, text("1")]);
        let custom = native(0xc0, &[get_self(p, text(&format!("HbxGradSamples.{paint}")))?, text("0")]);
        let mut channels = Script::new();
        for (index, channel) in ["r", "g", "b"].into_iter().enumerate() {
            let sample = |offset: &str| -> R<Script> {
                let at = cast(0x44, native(0xae, &[saved_float(offset)?, float(index as f32 * 3. + 0.5)]));
                Ok(cast(STRING_TO_FLOAT, virtual_call(p, "Mid", &[get_self(p, text(&format!("HbxGradSamples.{paint}")))?, at, int(3)])?))
            };
            let (a, b) = (sample("HbxGradientA")?, sample("HbxGradientB")?);
            let blended = native(0xae, &[a.clone(), native(0xab, &[native(0xaf, &[b, a]), saved_float("HbxGradientFrac")?])]);
            let value = items::choose(custom.clone(), native(0xab, &[blended, float(1. / 999.)]), sine_channel(saved_float("HbxRainbowPhase")?, index))?;
            let value = if LIGHTS.iter().any(|(key, _)| *key == paint) { native(0xab, &[value, saved_float(&format!("HbxGradStrength.{paint}"))?]) } else { value };
            channels.append(&set_self(p, &format!("HbxGrad.{paint}.{channel}"), cast(FLOAT_TO_STRING, value))?);
        }
        body.append(&guard(start + body.mem_size(), rainbow, channels)?);
    }
    body.append(&ret(raw(&[0x0b])));
    guard(base, requested, body)
}
/// A lamp's colour times its brightness. An animated one is already scaled.
fn light_rgb(p: &UpkPackage, key: &str) -> R<Script> {
    let channel = |i| -> R<Script> {
        let fixed = native(0xab, &[value(p, &format!("{key}.{}", ["r", "g", "b"][i]), 0., 1.)?, value(p, &format!("{key}.strength"), 0., 40.)?]);
        items::choose(flag(p, &format!("{key}.rainbow"))?, rainbow_channel(p, key, i)?, fixed)
    };
    call(p, "Core.Object.MakeLinearColor", &[channel(0)?, channel(1)?, channel(2)?, float(1.)])
}
fn paint_rgb(p: &UpkPackage, key: &str) -> R<Script> {
    call(p, "Core.Object.MakeLinearColor", &[paint_channel(p, key, 0)?, paint_channel(p, key, 1)?, paint_channel(p, key, 2)?, float(1.)])
}
pub(super) fn preview_actor(p: &UpkPackage) -> R<Script> {
    preview_actor_for(p, raw(&[0x17]))
}
pub(super) fn preview_actor_for(p: &UpkPackage, controller: Script) -> R<Script> {
    // Same owner path used by Shift: it works on the main menu as well as in
    // the garage, without relying on a garage data page having been opened.
    let game = dynamic(p, "GameInfo_GFxMenu_TA", field(p, field(p, controller.clone(), "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.Game")?)?;
    let previews = field(p, game, "GameInfo_GFxMenu_TA.CarPreviewSet")?;
    let player = dynamic(p, "Engine.LocalPlayer", field(p, controller, "Engine.PlayerController.Player")?)?;
    context(p, previews, call(p, "CarPreviewSet_TA.GetPlayerCarPreviewActor", &[player])?, Some("CarPreviewSet_TA.GetPlayerCarPreviewActor.ReturnValue"))
}
fn heatseeker_getter(p: &UpkPackage, path: &str, rainbow_only: bool) -> R<Vec<u8>> {
    let e = &p.exports[obj(p, path)? as usize - 1];
    let before = &p.image[e.serial_offset..e.serial_offset + e.serial_size];
    let original = Script::of_function(before)?;
    // These vanilla getters each have exactly one absolute jump. Relocate it
    // explicitly; retain every stock return path when the option is disabled.
    let (size, memory, jump) = if rainbow_only { (133, 205, 57u16) } else { (112, 180, 159u16) };
    let marker = [0x07, jump as u8, (jump >> 8) as u8];
    let positions: Vec<_> = original.bytes().windows(3).enumerate().filter_map(|(i, b)| (b == marker).then_some(i)).collect();
    if original.len() != size || original.mem_size() != memory || positions.len() != 1 {
        return Err(format!("Heatseeker getter changed: {path}. Refusing to overwrite it"));
    }
    let mut script = guard(0, flag(p, "heatseeker.enabled")?, ret(paint_rgb(p, "heatseeker")?))?;
    if rainbow_only {
        let inner = guard(3 + flag(p, "heatseeker.enabled")?.mem_size(), flag(p, "heatseeker.rainbow")?, ret(paint_rgb(p, "heatseeker")?))?;
        script = guard(0, flag(p, "heatseeker.enabled")?, inner)?;
    }
    validate(&script, 0)?;
    let mut bytes = original.bytes().to_vec();
    let destination = u16::try_from(jump as usize + script.mem_size()).map_err(|_| "Heatseeker jump overflow")?;
    bytes[positions[0] + 1..positions[0] + 3].copy_from_slice(&destination.to_le_bytes());
    script.append(&Script::from_parts(bytes, original.refs()));
    function_payload(before, &script)
}
fn team_colours(p: &UpkPackage, base: usize, owner: &str) -> R<Script> {
    let outer_base = base;
    let ready = settings_ready(p)?;
    let base = base + 3 + ready.mem_size();
    let mut body = Script::new();
    for (group, local) in [("stadium", "NewColors"), ("hud", "NewFontColor")] {
        let out = format!("{owner}.{local}");
        let enabled = flag(p, &format!("{group}.enabled"))?;
        let outer_base = base + body.mem_size();
        let mut teams = Script::new();
        for (index, team) in [(0, "blue"), (1, "orange")] {
            let matches = native(0x9a, &[var(p, 0x01, "Engine.TeamInfo.TeamIndex")?, int(index)]);
            let color = rgb(p, &format!("{group}.{team}"))?;
            let output = var(p, 0x2b, &out)?;
            let mut apply = Script::new();
            if group == "stadium" {
                let mut length = raw(&[0x57, 0x01]); length.append(&output);
                apply.append(&assign(length, int(3)));
                for row in 0..3 { apply.append(&assign(element(row, output.clone()), color.clone())); }
            } else { apply.append(&assign(output, color)); }
            teams.append(&guard(outer_base + 3 + enabled.mem_size() + teams.mem_size(), matches, apply)?);
        }
        body.append(&guard(outer_base, enabled, teams)?);
    }
    guard(outer_base, ready, body)
}
fn update_team_colours(p: &UpkPackage) -> R<Vec<u8>> {
    let path = "Team_TA.UpdateColors";
    let e = &p.exports[obj(p, path)? as usize - 1];
    let before = &p.image[e.serial_offset..e.serial_offset + e.serial_size];
    let original = Script::of_function(before)?;
    // Vanilla begins GetColorSourceTeam().GetColors(NewFontColor, NewColors). Override those local
    // results before the existing setters, delegates and Kismet notification.
    let bytes = original.bytes();
    // Exact vanilla bytecode captured from the supported game package. Checking
    // the complete body avoids ambiguity in name-table and object lookup aliases.
    const STOCK: &[u8] = &[0x1b, 0x29, 0x53, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x2b, 0xb3, 0x62, 0x00, 0x00, 0x2b, 0xb2, 0x62, 0x00, 0x00, 0x16, 0x0f, 0x01, 0x24, 0x62, 0x00, 0x00, 0x2b, 0xb3, 0x62, 0x00, 0x00, 0x1c, 0x9e, 0x62, 0x00, 0x00, 0x2b, 0xb2, 0x62, 0x00, 0x00, 0x48, 0x16, 0xe7, 0xf8, 0xf8, 0xa8, 0xf8, 0xf8, 0xa8, 0xa8, 0x38, 0x56, 0x17, 0x38, 0x57, 0x1c, 0xe3, 0xf8, 0xff, 0xff, 0x16, 0x16, 0x1f, 0x53, 0x74, 0x72, 0x69, 0x6e, 0x67, 0x28, 0x4e, 0x65, 0x77, 0x43, 0x6f, 0x6c, 0x6f, 0x72, 0x73, 0x29, 0x3d, 0x28, 0x00, 0x16, 0x38, 0x65, 0x2b, 0xb2, 0x62, 0x00, 0x00, 0x16, 0x1f, 0x29, 0x00, 0x16, 0x1f, 0x46, 0x6f, 0x6e, 0x74, 0x43, 0x6f, 0x6c, 0x6f, 0x72, 0x3d, 0x28, 0x00, 0x16, 0x38, 0x65, 0x01, 0x24, 0x62, 0x00, 0x00, 0x16, 0x1f, 0x29, 0x00, 0x16, 0x21, 0x9f, 0x2b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x48, 0x16, 0x42, 0x00, 0x0a, 0x62, 0x00, 0x00, 0xae, 0x46, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x17, 0x16, 0x1c, 0xb6, 0x62, 0x00, 0x00, 0x16, 0x1c, 0xd8, 0x62, 0x00, 0x00, 0x01, 0x70, 0xf2, 0xff, 0xff, 0x2b, 0xb2, 0x62, 0x00, 0x00, 0x16, 0x1c, 0x96, 0x7e, 0x01, 0x00, 0x16, 0x04, 0x0b, 0x4c];
    // Build 61 calls it on GetColorSourceTeam(); this is that object expression.
    const SOURCE_TEAM: &[u8] = &[0x5e, 0x19, 0x00, 0x1c, 0xf4, 0x1c, 0x02, 0x00, 0x16, 0x1c, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    if original.mem_size() != 265 || bytes.strip_prefix(SOURCE_TEAM) != Some(STOCK) {
        return Err(format!("Team colour update differs from the supported stock function ({} bytes, {} memory). Recovery retained the journal", original.len(), original.mem_size()));
    }
    // The source team expression (two references), then the virtual call:
    // opcode + FName (8), two local object references (5 each) and
    // end-parameters. Keep the original call and its original name index.
    let offset = SOURCE_TEAM.len() + 20;
    let refs = 4;
    let mut lookup = Script::from_parts(bytes[..offset].to_vec(), refs);
    let overrides = team_colours(p, lookup.mem_size(), path)?;
    validate(&overrides, lookup.mem_size())?;
    lookup.append(&overrides);
    // The stock remainder has no absolute branches; all original notifications
    // and material updates remain in their original order.
    lookup.append(&Script::from_parts(original.bytes()[offset..].to_vec(), original.refs() - refs));
    function_payload(before, &lookup)
}
fn default_team_colours(p: &UpkPackage) -> R<Vec<u8>> {
    let path = "Team_TA.SetDefaultColors";
    let e = &p.exports[obj(p, path)? as usize - 1];
    let before = &p.image[e.serial_offset..e.serial_offset + e.serial_size];
    let original = Script::of_function(before)?;
    // The menu updates team archetypes through SetDefaultColors rather than
    // UpdateColors. Preserve its stock lookup, texture and shader updates.
    const STOCK: &[u8] = &[0x1b,0x29,0x53,0,0,0,0,0,0,0x5b,0x0b,0x2b,0xa1,0x62,0,0,0x5b,0x0b,0x2b,0xa0,0x62,0,0,0x16,0x1c,0x9e,0x62,0,0,0x2b,0xa0,0x62,0,0,0x48,0x16,0x1c,0xd8,0x62,0,0,0x01,0x70,0xf2,0xff,0xff,0x2b,0xa0,0x62,0,0,0x16,0x04,0x0b,0x4c];
    // Build 61 calls it on GetColorSourceTeam(). The skip size is this call's.
    const SOURCE_TEAM: &[u8] = &[0x5e,0x19,0,0x1c,0xf4,0x1c,0x02,0,0x16,0x20,0,0,0,0,0,0];
    if original.bytes().strip_prefix(SOURCE_TEAM) != Some(STOCK) || original.mem_size() != 107 {
        return Err("Menu team colour function changed. Refusing to overwrite it".into());
    }
    let offset = SOURCE_TEAM.len() + 24;
    let mut script = Script::from_parts(original.bytes()[..offset].to_vec(), 4);
    let overrides = team_colours(p, script.mem_size(), path)?;
    validate(&overrides, script.mem_size())?;
    script.append(&overrides);
    script.append(&Script::from_parts(original.bytes()[offset..].to_vec(), original.refs() - 4));
    function_payload(before, &script)
}
fn shell_bridge(p: &UpkPackage, inventory_path: &std::path::Path) -> R<Vec<u8>> {
    let path = TARGETS[6];
    let e = &p.exports[obj(p, path)? as usize - 1];
    let before = &p.image[e.serial_offset..e.serial_offset + e.serial_size];
    let original = Script::of_function(before)?;
    if original.len() != 75 || original.refs() != 11 { return Err("Shell key lookup changed. Live bridge left it untouched".into()); }
    let action = cast(0x57, var(p, 0x2b, "GFxShell_TA.GetKeyForAction.Action")?);
    let mut script = Script::new();
    let inventory_action = native(0xcc, &[action.clone(), text("HbxInventoryPoll")]);
    let mut inventory_body = inventory::body(p, 3 + inventory_action.mem_size(), inventory_path)?;
    inventory_body.append(&ret(text("")));
    script.append(&guard(0, inventory_action, inventory_body)?);
    script.append(&guard(script.mem_size(), native(0xcc, &[virtual_call(p, "Left", &[action.clone(), int(8)])?, text("HbxLive.")]), ret(get_dynamic(p, action.clone())?))?);
    // The garage movie asks which item is picked for a slot.
    let pick = native(0xcc, &[virtual_call(p, "Left", &[action.clone(), int(inventory::picks::HASH.len() as i32)])?, text(inventory::picks::HASH)]);
    script.append(&guard(script.mem_size(), pick, ret(get_dynamic(p, action.clone())?))?);
    script.append(&boost_textures::load_bridge(p, script.mem_size(), action.clone())?);
    let instant = native(0xcc, &[action, text("GetSCT")]);
    let base = script.mem_size() + 3 + instant.mem_size();
    let mut body = guard(base, native(0x81, &[flag(p, "mods.instant-suite")?]), ret(text("0")))?;
    let actor = field(p, var(p, 0x01, "ProjectX.GFxShell_X.Player")?, "Engine.Player.Actor")?;
    let event = context(p, dynamic(p, "PlayerController_TA", actor)?, call(p, "PlayerController_TA.GetGameEvent", &[])?, Some("PlayerController_TA.GetGameEvent.ReturnValue"))?;
    let playlist = context(p, event, call(p, "GameEvent_TA.GetPlaylist", &[])?, Some("GameEvent_TA.GetPlaylist.ReturnValue"))?;
    let playlist_id = field(p, playlist, "ProjectX.GameSettingPlaylist_X.PlaylistId")?;
    for (id, setting) in [(0, "private"), (6, "private"), (22, "tournaments"), (34, "tournaments")] {
        let matches = native(0x9a, &[playlist_id.clone(), int(id)]);
        let reject = guard(base + body.mem_size() + 3 + matches.mem_size(), native(0x81, &[flag(p, &format!("instant.{setting}"))?]), ret(text("0")))?;
        body.append(&guard(base + body.mem_size(), matches, reject)?);
    }
    for mode in 1..=4 {
        let matches = native(0xcc, &[get(p, "HbxLive.instant.mode")?, text(&mode.to_string())]);
        body.append(&guard(base + body.mem_size(), matches, ret(text(&format!("9999999999999{mode}"))))?);
    }
    body.append(&ret(text("0")));
    script.append(&guard(script.mem_size(), instant, body)?);
    validate(&script, 0)?;
    script.append(&original);
    function_payload(before, &script)
}
fn tick(p: &UpkPackage, base: usize, menu: bool, report: &std::path::Path) -> R<Script> {
    let ready = settings_ready(p)?;
    let body = tick_ready(p, base + 3 + ready.mem_size(), menu, report)?;
    guard(base, ready, body)
}
fn apply_player_name(p: &UpkPackage, base: usize) -> R<Script> {
    let name = get(p, "HbxLive.player-name")?;
    let nonempty = native(0xc0, &[name.clone(), text("")]);
    // OnlineGame_X belongs to Rocket League's object provider; unlike Hebnix's
    // private runtime holders, it is not registered as a UObject singleton.
    // Build both contexts through the script helpers so their skip lengths are
    // derived from this exact expression (the workshop chain continues through
    // extra properties and its baked offsets cannot be truncated safely).
    let provider = static_call(
        p,
        "Core.Object",
        call(p, "Core.Object.GetObjectProvider", &[])?,
        Some("Core.Object.GetObjectProvider.ReturnValue"),
    )?;
    let provided = context(
        p,
        provider,
        call(p, "Core.ObjectProvider.Get", &[var(p, 0x20, "ProjectX.OnlineGame_X")?])?,
        Some("Core.ObjectProvider.Get.ReturnValue"),
    )?;
    let online_game = dynamic(p, "ProjectX.OnlineGame_X", provided)?;
    let player = context(
        p,
        online_game.clone(),
        call(p, "ProjectX.OnlineGame_X.GetPrimaryPlayer", &[])?,
        Some("ProjectX.OnlineGame_X.GetPrimaryPlayer.ReturnValue"),
    )?;
    // Include the online-player object in the signature. Rocket League can
    // recreate it while Hebnix remains open, in which case the same configured
    // name still needs to be applied to the replacement object.
    // UObject string identities can repeat after restarting the game. Include
    // the transient session token so persisted saved values cannot suppress
    // applying the same configured name in a later game session.
    let signature = native(0xf8, &[
        native(0xf8, &[items::control_session(p)?, cast(0x56, player.clone())]),
        name.clone(),
    ]);
    let changed = native(0xc0, &[signature.clone(), get(p, "HbxPlayerNameApplied")?]);
    let ready = items::choose(
        native(0xce, &[online_game, raw(&[0x2a])]),
        native(0xce, &[player.clone(), raw(&[0x2a])]),
        raw(&[0x28]),
    )?;
    let mut apply = context(
        p,
        player,
        // SetPlayerName is a virtual OnlinePlayer_X method; dispatching by its
        // reflected name avoids depending on an incidental TAGame import.
        virtual_call(p, "SetPlayerName", &[name.clone()])?,
        None,
    )?;
    apply.append(&set(p, "HbxPlayerNameApplied", signature)?);
    let ready_body = guard(base + 3 + nonempty.mem_size() + 3 + changed.mem_size(), ready, apply)?;
    let changed_body = guard(base + 3 + nonempty.mem_size(), changed, ready_body)?;
    guard(base, nonempty, changed_body)
}
/// UnrealScript branch targets are 16-bit, so a PlayerTick that is already large
/// (another game build, or code left by an older patch) can't take every section.
/// A section whose branches would pass 64K is left out instead of failing the install.
fn fits(body: &mut Script, section: R<Script>, name: &str) -> R<()> {
    match section {
        Ok(section) => { body.append(&section); Ok(()) }
        Err(error) if error.contains("overflow") => {
            tracing::warn!("Live cosmetics: PlayerTick {name} left out, it doesn't fit: {error}");
            Ok(())
        }
        Err(error) => Err(error),
    }
}
fn tick_ready(p: &UpkPackage, base: usize, menu: bool, _report: &std::path::Path) -> R<Script> {
    let time = field(p, var(p, 0x01, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
    // File IO runs synchronously on the game thread. Keep it independent of
    // animation and shared across local players: two polls per second in a
    // match, four in the menus, where login delivery and loadout edits wait on it.
    let next = cast(STRING_TO_FLOAT, get(p, "HbxLiveNextRead")?);
    let reset = context(p, saved(p)?, set_self(p, "HbxLiveNextRead", text("0"))?, None)?;
    let mut body = guard(base, native(0xb0, &[time.clone(), native(0xaf, &[next.clone(), float(1.)])]), reset)?;
    let section = (|| -> R<Script> {
    let condition = native(0xb1, &[time.clone(), next]);
    let mut poll = context(p, saved(p)?, set_self(p, "HbxLiveNextRead", cast(FLOAT_TO_STRING, native(0xae, &[time, float(0.2)])))?, None)?;
    let mut refresh = raw(&[0x0e]); refresh.object(obj(p, "UISavedValues_TA.Get.ReturnValue")?).append(&get(p, "HbxLive.refresh")?);
    poll.append(&refresh);
    let quit = native(0xcc, &[get(p, "HbxControl.quit")?, text("1")]);
    let mut exit = raw(&[0x0e]);
    exit.object(obj(p, "Engine.Actor.ConsoleCommand.ReturnValue")?).append(&virtual_call(p, "ConsoleCommand", &[text("quit"), raw(&[0x28])])?);
    poll.append(&guard(base + body.mem_size() + 3 + condition.mem_size() + poll.mem_size(), quit, exit)?);
    let poll_base = base + body.mem_size() + 3 + condition.mem_size();
    let uninitialized = native(0xcc, &[items::control_session(p)?, text("")]);
    let mut initialize = raw(&[0x0e]);
    initialize.object(obj(p, "UISavedValues_TA.Get.ReturnValue")?).append(&get(p, "HbxControl.init")?);
    poll.append(&guard(poll_base + poll.mem_size(), uninitialized, initialize)?);
    let mut update_name = raw(&[0x0e]);
    update_name.object(obj(p, "UISavedValues_TA.Get.ReturnValue")?).append(&get(p, "HbxPlayerName.refresh")?);
    poll.append(&update_name);
    // Live loadout edits run only from the main menu's poll.
    poll.append(&set(p, loadouts::MENU, text(if menu { "1" } else { "0" }))?);
    poll.append(&inventory::trigger(p)?);
    if menu {
        let clock = field(p, var(p, 0x01, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
        poll.append(&set(p, "HbxDecalTime", cast(FLOAT_TO_STRING, clock))?);
        poll.append(&decals::garage(p, poll_base + poll.mem_size())?);
    }
    if menu {
        // Refresh once per file change or menu-world change, including disable
        // and malformed-file fallback. Do not disturb match team instances.
        let world = var(p, 0x01, "Engine.Actor.WorldInfo")?;
        let signature = native(0xf8, &[cast(0x56, world), live_generation(p)?]);
        let changed = native(0xc0, &[get(p, "HbxMenuTeamColoursApplied")?, signature.clone()]);
        let mut update = static_call(p, "GameData_TA", call(p, "GameData_TA.SetDefaultTeamColors", &[])?, None)?;
        update.append(&set_dynamic(p, text("HbxMenuTeamColoursApplied"), signature)?);
        poll.append(&guard(poll_base + poll.mem_size(), changed, update)?);
    } else {
        let event = dynamic(p, "GameEvent_Team_TA", call(p, "PlayerController_TA.GetGameEvent", &[])?)?;
        let teams = field(p, event.clone(), "GameEvent_Team_TA.Teams")?;
        let available = native(0xce, &[event.clone(), raw(&[0x2a])]);
        let signature = native(0xf8, &[cast(0x56, event), live_generation(p)?]);
        let changed = native(0xc0, &[get(p, "HbxTeamColoursApplied")?, signature.clone()]);
        let mut count = raw(&[0x57, 0x01]); count.append(&teams);
        let ready = items::choose(available, native(0x96, &[int(1), count]), raw(&[0x28]))?;
        let outer_base = poll_base + poll.mem_size();
        let mut update = Script::new();
        for i in 0..2 {
            let team = dynamic(p, "Team_TA", element(i, teams.clone()))?;
            update.append(&context(p, team, call(p, "Team_TA.UpdateColors", &[])?, None)?);
        }
        update.append(&set_dynamic(p, text("HbxTeamColoursApplied"), signature)?);
        let changed_body = guard(outer_base + 3 + ready.mem_size(), changed, update)?;
        poll.append(&guard(outer_base, ready, changed_body)?);
    }
    if menu {
        poll.append(&balls::menu_poll(p, poll_base + poll.mem_size())?);
    } else {
        poll.append(&balls::poll(p, poll_base + poll.mem_size())?);
        poll.append(&decals::replay_poll(p, poll_base + poll.mem_size())?);
        let event = dynamic(p, "GameEvent_Soccar_TA", call(p, "PlayerController_TA.GetGameEvent", &[])?)?;
        let available = native(0xce, &[event.clone(), raw(&[0x2a])]);
        let balls = field(p, event, "GameEvent_Soccar_TA.GameBalls")?;
        let mut count = raw(&[0x57, 0x01]); count.append(&balls);
        let ball = dynamic(p, "Ball_God_TA", element(0, balls))?;
        // Refresh even after disabling, so the original colour is restored.
        let ready = items::choose(available, native(0x96, &[int(0), count]), raw(&[0x28]))?;
        let ready = items::choose(ready, native(0xce, &[ball.clone(), raw(&[0x2a])]), raw(&[0x28]))?;
        poll.append(&guard(poll_base + poll.mem_size(), ready,
            context(p, ball, call(p, "Ball_God_TA.UpdateColor", &[])?, None)?)?);
    }
    if !menu { poll.append(&super::game_mods::store_keys(p, poll_base + poll.mem_size())?); }
    let maintenance_time = field(p, var(p, 0x01, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
    poll.append(&set(p, "HbxRegistryTime", cast(FLOAT_TO_STRING, maintenance_time))?);
    let mut maintain = raw(&[0x0e]);
    maintain.object(obj(p, "UISavedValues_TA.Get.ReturnValue")?).append(&get(p, "HbxRegistry.maintain")?);
    poll.append(&maintain);
    // No periodic runtime report writes: all gameplay file IO is read-only.
    guard(base + body.mem_size(), condition, poll)
    })();
    fits(&mut body, section, "settings poll")?;
    if !menu {
        let section = super::game_mods::key_presses(p, base + body.mem_size());
        fits(&mut body, section, "Game Mod keys")?;
    }
    // A shared file poll must not prevent other local controllers from updating
    // their own car. Each controller gets an independent cosmetic refresh clock.
    let render_key = native(0xf8, &[text("HbxRenderNext."), cast(0x56, raw(&[0x17]))]);
    let render_time = field(p, var(p, 0x01, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
    let render_next = cast(STRING_TO_FLOAT, get_dynamic(p, render_key.clone())?);
    let section = guard(base + body.mem_size(), native(0xb0, &[render_time.clone(), native(0xaf, &[render_next.clone(), float(1.)])]), set_dynamic(p, render_key.clone(), text("0"))?);
    fits(&mut body, section, "render clock")?;
    let section = (|| -> R<Script> {
    let render_condition = native(0xb1, &[render_time.clone(), render_next]);
    let mut render = set_dynamic(p, render_key, cast(FLOAT_TO_STRING, native(0xae, &[render_time.clone(), float(0.1)])))?;
    render.append(&set(p, "HbxRainbowTime", cast(FLOAT_TO_STRING, render_time))?);
    let mesh = local_mesh(p, menu)?;
    // Garage preview meshes derive from the base mesh class. Casting them to
    // the in-match subclass suppressed the entire live render pass in menus.
    let mesh = dynamic(p, "CarMeshComponentBase_TA", mesh)?;
    let render_condition = items::choose(native(0xce, &[mesh.clone(), raw(&[0x2a])]), render_condition, raw(&[0x28]))?;
    // No rainbow paint, no rainbow work.
    render.append(&guard(base + body.mem_size() + 3 + render_condition.mem_size() + render.mem_size(), flag(p, "rainbow.any")?, run_gradients(p)?)?);
    // The menu's local car can be the party preview while the garage row owns
    // a different actor. Refresh both; neither actor is guaranteed to tick.
    render.append(&decals::dispatch(p, mesh.clone())?);
    let boost_base = base + body.mem_size() + 3 + render_condition.mem_size() + render.mem_size();
    render.append(&boost::refresh(p, boost_base, mesh.clone(), if menu { None } else {
        Some(field(p, var(p, 0x01, "PlayerController_TA.Car")?, "Vehicle_TA.BoostComponent")?)
    })?);
    let passes_base = base + body.mem_size() + 3 + render_condition.mem_size() + render.mem_size();
    render.append(&car_passes(p, passes_base, mesh.clone(), cast(0x56, raw(&[0x17])))?);
    // Factory paint is applied after the parameter fallback. When disabled,
    // this final pass restores the real equipped variant rather than a cached
    // fallback value that may have been captured after another paint pass.
    let item_base = base + body.mem_size() + 3 + render_condition.mem_size() + render.mem_size();
    render.append(&items::refresh_vanity(p, item_base)?);
    guard(base + body.mem_size(), render_condition, render)
    })();
    fits(&mut body, section, "render pass")?;
    // Fast, bounded colour-only path. No stock paint, material creation, or
    // file IO is reachable from this branch.
    let clock = native(0xf8, &[text("HbxAnimationNext."), cast(0x56, raw(&[0x17]))]);
    let time = field(p, var(p, 0x01, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
    let next = cast(STRING_TO_FLOAT, get_dynamic(p, clock.clone())?);
    let section = guard(base + body.mem_size(), native(0xb0, &[time.clone(), native(0xaf, &[next.clone(), float(1.)])]), set_dynamic(p, clock.clone(), text("0"))?);
    fits(&mut body, section, "animation clock")?;
    let section = (|| -> R<Script> {
    let due = native(0xb1, &[time.clone(), next]);
    let ready = items::choose(flag(p, "materials.animated")?, due.clone(), items::choose(flag(p, "wheels.enabled")?, items::choose(flag(p, "wheels.rainbow")?, due, raw(&[0x28]))?, raw(&[0x28]))?)?;
    let mesh = dynamic(p, "CarMeshComponentBase_TA", local_mesh(p, menu)?)?;
    let ready = items::choose(native(0xce, &[mesh.clone(), raw(&[0x2a])]), ready, raw(&[0x28]))?;
    let mut fast = set_dynamic(p, clock, cast(FLOAT_TO_STRING, native(0xae, &[time.clone(), float(1. / 30.)])))?;
    fast.append(&animation_pass(p, mesh, time)?);
    guard(base + body.mem_size(), ready, fast)
    })();
    fits(&mut body, section, "animation pass")?;
    // After the alignment refresh above, which puts the wheels back to normal.
    // Splitscreen ticks once per player: only the first one moves the clock.
    {
        let section = (|| -> R<Script> {
            let engine = static_call(p, "Engine.Engine", call(p, "Engine.Engine.GetEngine", &[])?, Some("Engine.Engine.GetEngine.ReturnValue"))?;
            let first = field(p, element(0, field(p, engine, "Engine.Engine.GamePlayers")?), "Engine.Player.Actor")?;
            guard(base + body.mem_size(), object_eq(&[raw(&[0x17]), first]), run_contains(p, bagged::RUN)?)
        })();
        fits(&mut body, section, "bagged suspension")?;
    }
    Ok(body)
}
/// Wheel alignment, body, item and wheel colours of one car, each only when something
/// changed. `owner` names whose car it is in the saved keys.
fn car_passes(p: &UpkPackage, base: usize, mesh: Script, owner: Script) -> R<Script> {
    let mut out = Script::new();
    let alignment_key = native(0xf8, &[text("HbxAlignmentRefresh."), owner.clone()]);
    // One key per controller; the mesh is part of the value, so a new car still updates.
    let mut alignment_signature = native(0xf8, &[native(0xf8, &[items::control_session(p)?, cast(0x56, mesh.clone())]), get(p, "HbxLoadoutGeneration")?]);
    for key in ["camber", "vertical", "lateral"] {
        alignment_signature = native(0xf8, &[native(0xf8, &[alignment_signature, text("|")]), get(p, &format!("HbxLive.{key}"))?]);
    }
    let changed = native(0xc0, &[alignment_signature.clone(), get_dynamic(p, alignment_key.clone())?]);
    let mut alignment = context(p, dynamic(p, "CarMeshComponent_TA", mesh.clone())?, call(p, "CarMeshComponent_TA.InitWheelControls", &[])?, None)?;
    alignment.append(&set_dynamic(p, alignment_key, alignment_signature)?);
    out.append(&guard(base + out.mem_size(), changed, alignment)?);
    // Static settings must stop the native material walk entirely. Include
    // real native recaptures so delayed/recreated equipment still updates.
    let material_key = native(0xf8, &[text("HbxCarColoursApplied."), owner.clone()]);
    let mut signature = native(0xf8, &[native(0xf8, &[cast(0x56, mesh.clone()), live_generation(p)?]), get(p, "HbxLoadoutGeneration")?]);
    signature = native(0xf8, &[native(0xf8, &[signature, text("|")]), get(p, "HbxPaintCaptureGeneration")?]);
    let changed = native(0xc0, &[signature.clone(), get_dynamic(p, material_key.clone())?]);
    let mut apply = context(p, mesh.clone(), call(p, "CarMeshComponentBase_TA.SetMeshMaterialColors", &[mesh.clone()])?, None)?;
    apply.append(&set_dynamic(p, material_key, signature.clone())?);
    out.append(&guard(base + out.mem_size(), changed, apply)?);
    // Particle-only paints keep their bounded native update clock, independent
    // of the material walk. Static paints still stop after the change pass.
    let fx_key = native(0xf8, &[text("HbxParticleColoursApplied."), owner.clone()]);
    let signature = native(0xf8, &[native(0xf8, &[signature, text("|")]), get(p, "HbxInheritedGeneration")?]);
    // Discover attachments which complete asynchronously, without replaying
    // unchanged paints or walking the car's materials on this clock.
    let discovery = cast(INT_TO_STRING, cast(0x44, native(0xab, &[cast(STRING_TO_FLOAT, get(p, "HbxRainbowTime")?), float(0.5)])));
    let signature = native(0xf8, &[native(0xf8, &[signature, text("|")]), items::choose(flag(p, "items.enabled")?, discovery, text(""))?]);
    let trail = items::choose(flag(p, "trail.enabled")?, flag(p, "trail.rainbow")?, raw(&[0x28]))?;
    let boost = items::choose(flag(p, "boost.enabled")?, flag(p, "boost.rainbow")?, raw(&[0x28]))?;
    let animated = items::choose(trail, raw(&[0x27]), boost)?;
    let phase = cast(INT_TO_STRING, cast(0x44, native(0xab, &[cast(STRING_TO_FLOAT, get(p, "HbxRainbowTime")?), float(4.)])));
    let signature = native(0xf8, &[native(0xf8, &[signature, text("|")]), items::choose(animated, phase, text(""))?]);
    let changed = native(0xc0, &[signature.clone(), get_dynamic(p, fx_key.clone())?]);
    let mut apply = set(p, "HbxPaintDispatch", text("1"))?;
    // Supply the normal arguments even though our dispatch prefix returns
    // before the original body. Native calls retain their stock behaviour.
    // These arguments are unused by the dispatch prefix. Avoid querying PRI /
    // team state while preview attachments are still being initialized.
    let team = call(p, "Core.Object.MakeLinearColor", &[float(0.), float(0.), float(0.), float(1.)])?;
    let accent = team.clone();
    apply.append(&context(p, mesh.clone(), call(p, "CarMeshComponentBase_TA.ApplyColorsToCar", &[team, accent])?, None)?);
    apply.append(&set(p, "HbxPaintDispatch", text("0"))?);
    apply.append(&set_dynamic(p, fx_key, signature)?);
    out.append(&guard(base + out.mem_size(), changed, apply)?);
    // Wheel meshes are separate components. Refresh each one's materials using
    // the stock material iterator, then apply its independent paint override.
    // The marker is scoped to synchronous calls and always cleared afterwards.
    out.append(&set(p, "HbxWheelMesh", call(p, "Core.Object.PathName", &[mesh])?)?);
    let mut refresh_wheels = raw(&[0x0e]);
    refresh_wheels.object(obj(p, "UISavedValues_TA.Get.ReturnValue")?).append(&get(p, "HbxWheel.refresh")?);
    out.append(&refresh_wheels);
    Ok(out)
}
/// Move the rainbow colours of `mesh` on to `time`.
fn animation_pass(p: &UpkPackage, mesh: Script, time: Script) -> R<Script> {
    let mut fast = set(p, "HbxRainbowTime", cast(FLOAT_TO_STRING, time))?;
    fast.append(&run_gradients(p)?);
    fast.append(&set(p, "HbxAnimationMesh", call(p, "Core.Object.PathName", &[mesh.clone()])?)?);
    fast.append(&set(p, "HbxAnimationPass", text("1"))?);
    let mut discard = raw(&[0x0e]);
    discard.object(obj(p, "CarMeshComponentBase_TA.GetPhysicsAsset.ReturnValue")?).append(&context(p, mesh,
        call(p, "CarMeshComponentBase_TA.GetPhysicsAsset", &[])?, Some("CarMeshComponentBase_TA.GetPhysicsAsset.ReturnValue"))?);
    fast.append(&discard);
    fast.append(&set(p, "HbxAnimationPass", text("0"))?);
    Ok(fast)
}
// Keep wheel iteration in its own dispatch branch. Both controller tick
// functions have native 16-bit branch addresses and must remain below 64K.
fn refresh_wheel_colours(p: &UpkPackage, base: usize) -> R<Script> {
    let car_mesh = dynamic(p, "CarMeshComponentBase_TA", call(p, "Core.Object.FindObject", &[
        get(p, "HbxWheelMesh")?, var(p, 0x20, "CarMeshComponentBase_TA")?])?)?;
    let ready = native(0xce, &[car_mesh.clone(), raw(&[0x2a])]);
    let body = refresh_wheel_colours_ready(p, base + 3 + ready.mem_size(), car_mesh)?;
    guard(base, ready, body)
}
fn refresh_wheel_colours_ready(p: &UpkPackage, base: usize, car_mesh: Script) -> R<Script> {
    let mut out = Script::new();
    let wheels = field(p, car_mesh.clone(), "CarMeshComponentBase_TA.WheelMeshes")?;
    let wheel_key = native(0xf8, &[text("HbxWheelMaterials."), cast(0x56, car_mesh.clone())]);
    let active_key = native(0xf8, &[wheel_key.clone(), text(".active")]);
    let was_active = native(0xcc, &[get_dynamic(p, active_key.clone())?, text("1")]);
    let mut stamp = native(0xf8, &[live_generation(p)?, get(p, "HbxLoadoutGeneration")?]);
    // Native loadout changes replace the wheel set together. Track the first
    // component plus count as well as generation, including delayed startup.
    let mut count = raw(&[0x57, 1]); count.append(&wheels);
    let first = items::choose(native(0x97, &[count.clone(), int(0)]), cast(0x56, element(0, wheels.clone())), text(""))?;
    stamp = native(0xf8, &[native(0xf8, &[stamp, cast(INT_TO_STRING, count)]), first]);
    // Evaluate the preview/component expression once instead of duplicating
    // it in both the comparison and commit (UnrealScript has a 64K limit).
    out.append(&set(p, "HbxWheelPendingStamp", stamp)?);
    let stamp = get(p, "HbxWheelPendingStamp")?;
    let changed = native(0xc0, &[stamp.clone(), get_dynamic(p, wheel_key.clone())?]);
    // Wheel MICs can be replaced by the renderer after attachment. Revisit
    // every rainbow pass rather than retaining a binding to a stale MIC.
    let animated = items::choose(flag(p, "wheels.enabled")?, flag(p, "wheels.rainbow")?, raw(&[0x28]))?;
    let refresh = items::choose(animated, raw(&[0x27]), changed)?;
    let needed = items::choose(flag(p, "wheels.enabled")?, refresh, was_active)?;
    let wheel_base = base + out.mem_size();
    let mut update = set_dynamic(p, text("HbxWheelColourPass"), text("1"))?;
    // Animate existing wheel MICs directly. The stock iterator re-enters the
    // general material/paint hooks for every wheel material and can rebuild
    // renderer state. It is needed only once when restoring factory colours.
    for (index, channel) in ["R", "G", "B"].into_iter().enumerate() {
        update.append(&set(p, &format!("HbxWheelLive.{channel}"), cast(FLOAT_TO_STRING, paint_channel(p, "wheels", index)?))?);
    }
    for i in 0..4 {
        let mut count = raw(&[0x57, 1]); count.append(&wheels);
        let condition = native(0x96, &[int(i), count]);
        let wheel = element(i, wheels.clone());
        let at = wheel_base + 3 + needed.mem_size() + update.mem_size();
        let start = at + 3 + condition.mem_size();
        let enabled = flag(p, "wheels.enabled")?;
        let count = context(p, wheel.clone(), call(p, "Engine.MeshComponent.GetNumElements", &[])?, Some("Engine.MeshComponent.GetNumElements.ReturnValue"))?;
        let animate = boost::repeat(p, start + 3 + enabled.mem_size(), "HbxWheelMaterialIndex", count, |base, index| {
            let material = dynamic(p, "Engine.MaterialInstanceConstant", context(p, wheel.clone(),
                call(p, "Engine.MeshComponent.GetMaterial", &[index])?, Some("Engine.MeshComponent.GetMaterial.ReturnValue"))?)?;
            let colour = call(p, "Core.Object.MakeLinearColor", &[
                cast(STRING_TO_FLOAT, get(p, "HbxWheelLive.R")?), cast(STRING_TO_FLOAT, get(p, "HbxWheelLive.G")?),
                cast(STRING_TO_FLOAT, get(p, "HbxWheelLive.B")?), float(1.)])?;
            let mut apply = context(p, material.clone(),
                call(p, "Engine.MaterialInstanceConstant.SetVectorParameterValue", &[cast(0x60, text("CustomColor")), colour.clone()])?, None)?;
            apply.append(&context(p, material.clone(),
                call(p, "Engine.MaterialInstanceConstant.SetVectorParameterValue", &[cast(0x60, text("CustomColorFull")), colour])?, None)?);
            guard(base, native(0xce, &[material, raw(&[0x2a])]), apply)
        })?;
        let mut apply = guard(start, enabled.clone(), animate)?;
        apply.append(&guard(start + apply.mem_size(), native(0x81, &[enabled]), context(p, car_mesh.clone(),
            call(p, "CarMeshComponentBase_TA.SetMeshMaterialColors", &[wheel])?, None)?)?);
        update.append(&guard(at, condition, apply)?);
    }
    update.append(&set_dynamic(p, text("HbxWheelColourPass"), text("0"))?);
    update.append(&set_dynamic(p, wheel_key, stamp)?);
    update.append(&set_dynamic(p, active_key, items::choose(flag(p, "wheels.enabled")?, text("1"), text("0"))?)?);
    out.append(&guard(wheel_base, needed, update)?);
    Ok(out)
}
fn local_mesh(p: &UpkPackage, menu: bool) -> R<Script> {
    let owner = if menu { preview_actor(p)? } else { var(p, 0x01, "PlayerController_TA.Car")? };
    let field_name = if menu { "CarPreviewActor_TA.CarMesh" } else { "Vehicle_TA.CarMesh" };
    items::choose(native(0xce, &[owner.clone(), raw(&[0x2a])]), field(p, owner, field_name)?, raw(&[0x2a]))
}

pub fn generate_with_paths(p: &UpkPackage, settings: &std::path::Path, report: &std::path::Path) -> R<Vec<(String, Vec<u8>)>> {
    USE_SAVED_HELPER.set(true);
    let hooks = generate_hooks(p, settings, report);
    USE_SAVED_HELPER.set(false);
    hooks
}
fn generate_hooks(p: &UpkPackage, settings: &std::path::Path, report: &std::path::Path) -> R<Vec<(String, Vec<u8>)>> {
    LOOP_SLOTS.with(|slots| slots.borrow_mut().clear());
    OWNER.with(|owner| owner.set(p as *const UpkPackage as usize));
    OBJECTS.with(|c| {
        let mut objects = c.borrow_mut(); objects.clear();
        let import_count = p.import_debug().len();
        for index in (1..=p.exports.len() as i32).chain((1..=import_count as i32).map(|i| -i)) {
            objects.entry(p.asset_path(index).to_ascii_lowercase()).or_insert(index);
        }
    });
    let control = report.parent().ok_or("Missing live-control directory")?.join("quit.request");
    let mut out = vec![(TARGETS[0].to_string(), getter(p, settings, &control)?)];
    out.push((SAVED_HELPER.into(), saved_helper(p)?));
    // A PlayerTick too large for even the smallest hook keeps its stock code, so the
    // rest of Live Cosmetics still installs instead of failing on 16-bit branches.
    for (path, menu) in [(TARGETS[1], false), (TARGETS[2], true)] {
        let hooked = match append_original(p, path, |base| tick(p, base, menu, report)) {
            Err(error) if error.contains("overflow") => {
                tracing::warn!("Live cosmetics: {path} left stock, the hook doesn't fit: {error}");
                let stock = &p.exports[obj(p, path)? as usize - 1];
                p.image[stock.serial_offset..stock.serial_offset + stock.serial_size].to_vec()
            }
            result => result?,
        };
        out.push((path.into(), hooked));
    }
    out.push(("CarPreviewActor_TA.Tick".into(), append_original(p, "CarPreviewActor_TA.Tick", |base| decals::preview_tick(p, base))?));
    out.push((TARGETS[3].into(), append_original(p, TARGETS[3], |base| wheel(p, base))?));
    out.push((TARGETS[4].into(), append_original(p, TARGETS[4], |base| materials(p, base))?));
    out.push((TARGETS[5].into(), update_team_colours(p)?));
    out.push((TARGETS[6].into(), shell_bridge(p, &report.parent().ok_or("Missing inventory runtime directory")?.join("inventory"))?));
    let inventory_directory = report.parent().ok_or("Missing inventory runtime directory")?.join("inventory");
    out.push(("SaveData_TA.ValidateLoadouts".into(), prefix_original(p, "SaveData_TA.ValidateLoadouts", inventory::loadout_prefix(p, &inventory_directory)?)?));
    out.push(("Loadout_TA.Validate".into(), prefix_original(p, "Loadout_TA.Validate", inventory::validate_prefix(p, &inventory_directory)?)?));
    out.push(("PRI_TA.ValidateReplicatedLoadout".into(), prefix_original(p, "PRI_TA.ValidateReplicatedLoadout", inventory::replicated_prefix(p, &inventory_directory)?)?));
    out.push(("PRI_TA.ReplicateLoadoutToServer".into(), prefix_original(p, "PRI_TA.ReplicateLoadoutToServer", inventory::picks::send_prefix(p, &inventory_directory)?)?));
    out.push(("GFxData_Garage_TA.EquipProduct".into(), prefix_original(p, "GFxData_Garage_TA.EquipProduct", inventory::picks::equip_prefix(p, &inventory_directory)?)?));
    out.push((TARGETS[7].into(), heatseeker_getter(p, TARGETS[7], false)?));
    out.push((TARGETS[8].into(), heatseeker_getter(p, TARGETS[8], true)?));
    let retired = &p.exports[obj(p, TARGETS[9])? as usize - 1];
    out.push((TARGETS[9].into(), p.image[retired.serial_offset..retired.serial_offset + retired.serial_size].to_vec()));
    out.push((TARGETS[10].into(), default_team_colours(p)?));
    out.push((TARGETS[15].into(), append_original(p, TARGETS[15], |base| items::capture(p, base))?));
    out.push((TARGETS[16].into(), append_original(p, TARGETS[16], |base| items::goal(p, base))?));
    out.push((TARGETS[17].into(), append_original(p, TARGETS[17], |base| items::attributes(p, base))?));
    out.push((TARGETS[18].into(), append_original(p, TARGETS[18], |base| items::goal_preview(p, base))?));
    out.push((TARGETS[19].into(), items::particle_override_getter(p)?));
    let loadout = append_original(p, TARGETS[20], |base| decals::loadout_ready(p, base))?;
    let loadout_script = prepend_checked(Script::of_function(&loadout)?, items::reset_loadout(p, 0)?)?;
    out.push((TARGETS[20].into(), function_payload(&loadout, &loadout_script)?));
    out.push((TARGETS[21].into(), append_original(p, TARGETS[21], |base| animation::capture_native(p, base))?));
    out.push((TARGETS[22].into(), append_original(p, TARGETS[22], |base| {
        let mut reset = items::materials_changed(p, base)?;
        reset.append(&animation::clear(p, base + reset.mem_size())?);
        Ok(reset)
    })?));
    let condition = native(0xcc, &[get(p, "HbxPaintDispatch")?, text("1")]);
    let mut replay = items::defaults_rebuild(p, 3 + condition.mem_size())?;
    replay.append(&items::refresh_mesh(p, 3 + condition.mem_size() + replay.mem_size())?);
    replay.append(&ret(raw(&[0x0b])));
    out.push((TARGETS[23].into(), prefix_original(p, TARGETS[23], guard(0, condition, replay)?)?));
    let condition = native(0xcc, &[get(p, "HbxDecalPass")?, text("1")]);
    let mut refresh = set(p, "HbxDecalPass", text("0"))?;
    refresh.append(&decals::refresh(p, 3 + condition.mem_size() + refresh.mem_size(), raw(&[0x17]))?);
    refresh.append(&ret(raw(&[0x2a])));
    let mut dispatch = guard(0, condition, refresh)?;
    let condition = native(0xcc, &[get(p, "HbxAnimationPass")?, text("1")]);
    let mut fast = animation::update(p, dispatch.mem_size() + 3 + condition.mem_size())?;
    fast.append(&ret(raw(&[0x2a])));
    dispatch.append(&guard(dispatch.mem_size(), condition, fast)?);
    dispatch.append(&replay::update(p, dispatch.mem_size())?);
    out.push((TARGETS[24].into(), prefix_original(p, TARGETS[24], dispatch)?));
    out.push((TARGETS[25].into(), append_original(p, TARGETS[25], |base| items::inherited_added(p, base))?));
    out.push((TARGETS[13].into(), items::paint_route(p)?));
    out.push((TARGETS[14].into(), append_original(p, TARGETS[14], |base| items::vanity(p, base))?));
    out.push((TARGETS[12].into(), append_original(p, TARGETS[12], |base| boost::actor(p, base))?));
    out.push((TARGETS[11].into(), append_original(p, TARGETS[11], |base| {
        let actor = field(p, var(p, 0x2b, "Ball_TA.SetExplosionFXActor.InExplosion")?, "ProjectX.Explosion_X.FXActor")?;
        let scale = value(p, "goal-explosion.scale", 0.1, 10.)?;
        // With no override (including unreadable settings), retain the original actor scale.
        let apply = context(p, actor, call(p, "Engine.Actor.SetDrawScale", &[scale])?, None)?;
        guard(base, flag(p, "goal-explosion.enabled")?, apply)
    })?));
    out.push(("FXActor_FlipReset_TA.HandleFlipReset".into(), prefix_original(p, "FXActor_FlipReset_TA.HandleFlipReset", flip_reset(p)?)?));
    // Retire the earlier ball-context dispatch without changing stock gameplay.
    let retired = &p.exports[obj(p, balls::HOOK)? as usize - 1];
    out.push((balls::HOOK.into(), p.image[retired.serial_offset..retired.serial_offset + retired.serial_size].to_vec()));
    let mut contains = balls::dispatch(p)?;
    contains.append(&boost_textures::dispatch(p, contains.mem_size())?);
    let loadout_directory = report.parent().ok_or("Missing loadout runtime directory")?.join("loadouts");
    contains.append(&loadouts::dispatch(p, contains.mem_size(), &loadout_directory)?);
    contains.append(&bagged::dispatch(p, contains.mem_size())?);
    out.push(("UISavedValues_TA.Contains".into(), prefix_original(p, "UISavedValues_TA.Contains", contains)?));
    for path in ["Ball_TA.Reset", "Ball_TA.PostBeginPlay", "Ball_TA.SetBallMesh"] {
        out.push((path.into(), append_original(p, path, |base| balls::actor_ready(p, base))?));
    }
    out.push(("FXActor_Ball_TA.StartBallFadeIn".into(), append_original(p, "FXActor_Ball_TA.StartBallFadeIn", |base| balls::fade_ready(p, base))?));
    out.push(("Ball_TA.EnableOwnerTranslucency".into(), append_original(p, "Ball_TA.EnableOwnerTranslucency", |base| balls::translucent_ready(p, base))?));
    // Include the stock export so upgrading an older installation retires its HUD tick hook.
    let hud = &p.exports[obj(p, "GFxHUD_TA.Tick")? as usize - 1];
    out.push(("GFxHUD_TA.Tick".into(), p.image[hud.serial_offset..hud.serial_offset + hud.serial_size].to_vec()));
    for (path, build) in [("PlayerController_TA.GetOnlineStatus", menu_view::match_status as fn(&UpkPackage, usize) -> R<Script>),
        ("PlayerController_Menu_TA.ClientSetOnlineStatus", menu_view::menu_status), ("UISavedValues_TA.Clear", frame_work), ("UISavedValues_TA.Set", saved_keys::listed)] {
        out.push((path.into(), append_original(p, path, |base| build(p, base))?));
    }
    report_hook_budget(&out);
    Ok(out)
}

/// Appended to UISavedValues_TA.Clear: the rainbow colours, and everything that runs from its per-frame key.
fn frame_work(p: &UpkPackage, base: usize) -> R<Script> {
    let mut work = gradients(p, base)?;
    work.append(&menu_view::dispatch(p, base + work.mem_size())?);
    work.append(&replay::dispatch(p, base + work.mem_size())?);
    work.append(&titles::dispatch(p, base + work.mem_size())?);
    work.append(&underglow::dispatch(p, base + work.mem_size())?);
    // Last: it can return early.
    work.append(&saved_keys::dispatch(p, base + work.mem_size())?);
    Ok(work)
}

/// Bytecode branch addresses are 16 bits, so one function can hold 64 KiB. Say how
/// full the fullest hooks are, so a new feature can be placed before one overflows.
fn report_hook_budget(hooks: &[(String, Vec<u8>)]) {
    const LIMIT: usize = 65535;
    let mut sizes: Vec<(usize, &str)> = hooks.iter()
        .filter_map(|(path, bytes)| Script::of_function(bytes).ok().map(|script| (script.mem_size(), path.as_str())))
        .collect();
    sizes.sort_by(|a, b| b.0.cmp(&a.0));
    let line = sizes.iter().take(5)
        .map(|(size, path)| format!("{} {}%", path.rsplit('.').next().unwrap_or(path), size * 100 / LIMIT))
        .collect::<Vec<_>>().join(", ");
    tracing::info!("Live hook fullness: {line}");
    if sizes.first().is_some_and(|(size, _)| *size * 100 / LIMIT >= 85) {
        crate::toast::console(format!("[Live Cosmetics] Fullest hooks (of the 64 KB each can hold): {line}"));
    }
}

/// All flip reset emitters take their colour from one ParticleModuleColor. Its cooked
/// StartColor lookup table is [min, max, r, g, b, r, g, b]; rewrite the colours before
/// each reset plays, or put the stock light blue back while the paint is off.
fn flip_reset(p: &UpkPackage) -> R<Script> {
    let module = var(p, 0x20, "FX_FlipReset.FlipReset_P.ParticleModuleColor")?;
    let enabled = flag(p, "flip_reset.enabled")?;
    let mut s = Script::new();
    // shortcut: min/max (entries 0 and 1) stay stock; particle colour never reads them.
    for (index, (channel, stock)) in (2..).zip(["r", "g", "b"].into_iter().zip([0x3f13_0eb5_u32, 0x3f18_0f35, 0x3f7f_1983]).cycle().take(6)) {
        let table = member(p, "Core.Object.RawDistribution", "LookupTable", field(p, module.clone(), "Engine.ParticleModuleColor.StartColor")?, true)?;
        s.append(&assign(element(index, table), items::choose(enabled.clone(), value(p, &format!("flip_reset.{channel}"), 0., 1.)?, float(f32::from_bits(stock)))?));
    }
    Ok(s)
}

fn size_donor(p: &UpkPackage, ledger: &Ledger, uses: &[NameUse], skip: &[usize], delta: isize) -> Option<usize> {
    let find = |kind: NameUse, min: &dyn Fn(usize) -> usize| p.names.iter().enumerate().find(|(i, s)| !skip.contains(i) && *i > 256 && uses[*i] == kind && !ledger.claimed(*i)
        && s.bytes().all(|b| b.is_ascii_alphanumeric()) && s.len() as isize - delta >= min(*i) as isize).map(|(i, _)| i);
    // Long names can run out; a shorter one works if its replacement fits.
    let fits = |i: usize| format!("HbxLiveUnused{i}").len();
    find(NameUse::Free, &|_| 24).or_else(|| find(NameUse::Free, &fits)).or_else(|| find(NameUse::Local, &fits))
}

/// Re-apply journaled renames when only some of them still need it. Their partners
/// may already be in place (or gone), so the subset need not keep the table size;
/// the difference moves onto a fresh donor, returned for the journal.
pub(super) fn rename_balanced(p: &mut UpkPackage, ledger: &Ledger, renames: &[(usize, String)]) -> R<Option<(usize, String, String)>> {
    let delta: isize = renames.iter()
        .map(|(i, name)| name.len() as isize - p.names.get(*i).map_or(0, |n| n.len() as isize)).sum();
    if delta == 0 {
        p.rename_names_same_size(renames)?;
        return Ok(None);
    }
    let used = referenced_names(p);
    let skip: Vec<usize> = renames.iter().map(|(i, _)| *i).collect();
    let donor = size_donor(p, ledger, &used, &skip, delta).ok_or("No name-size donor to restore live cosmetic names")?;
    let original = p.names[donor].clone();
    let replacement = donor_name(donor, (original.len() as isize - delta) as usize);
    let mut all = renames.to_vec();
    all.push((donor, replacement.clone()));
    p.rename_names_same_size(&all)?;
    Ok(Some((donor, original, replacement)))
}

fn donor_name(donor: usize, size: usize) -> String { format!("HbxLiveUnused{donor:0width$}", width = size - 13) }

/// Gives back reserved names older receipts took as size donors, moving the size
/// difference onto a fresh donor. Returns whether the package changed.
pub(super) fn release_reserved_names(p: &mut UpkPackage, ledger: &Ledger, names: &mut [(usize, String, String)]) -> R<bool> {
    let mut changed = false;
    for entry in names.iter_mut() {
        let (index, before, after) = entry.clone();
        if !is_hebnix_name(&before) || !after.starts_with("HbxLiveUnused") || p.names.get(index) != Some(&after) { continue; }
        let used = referenced_names(p);
        let delta = before.len() as isize - after.len() as isize;
        let donor = size_donor(p, ledger, &used, &[index], delta).ok_or_else(|| format!("No name-size donor to release {before}"))?;
        let original = p.names[donor].clone();
        let replacement = donor_name(donor, (original.len() as isize - delta) as usize);
        p.rename_names_same_size(&[(index, before), (donor, replacement.clone())])?;
        *entry = (donor, original, replacement);
        changed = true;
    }
    Ok(changed)
}

/// Rename unused slots to the names the hooks call, through the slot ledger so no
/// other patch's slot is taken. Returns (index, before, after) for the journal.
/// Every name the live hooks call.
pub fn wanted_names() -> Vec<&'static str> {
    let wanted = ["GetVectorParameterValue", "SetVectorParameterValue", "VectorParameterValues", "ScalarParameterValues", "TextureParameterValues", "FontParameterValues", "GameEngine", "ObjectReferencers", "SaveStringToFile", "AttachmentActor", "ObjectReferencer", "ReferencedObjects", "IsPendingKill", "FindObject", "PathName", "ParticleSysParam", "ParamType", "InstanceParameters", "Template", "FXAttachment", "CreationTime", "ColorParams", "VectorParams", "ColorParamPair", "VectorParamPair", "Value", "Key", "Parameters", "SetLinearColorParameter", "SetVectorParameter", "Caps", "LoadFileToString", "InStr", "Left", "Mid", "FClamp", "SetBind", "GetBind", "GetPrimaryPlayer", "SetPlayerName", "bApplyRotation", "bAddRotation", "bApplyTranslation", "bAddTranslation", "BoneRotationSpace", "BoneTranslationSpace", "BoneRotation", "BoneTranslation"];
    wanted.into_iter().chain(["DynamicLoadObject", "RawDistribution", "Right", crate::chat_test::PLAYER_FROM_TEXT]).chain(inventory::IMPORTS.iter().chain(balls::IMPORTS).chain(menu_view::IMPORTS).chain(titles::IMPORTS).chain(underglow::IMPORTS).map(|(_, _, name)| *name)).collect()
}

pub fn prepare_names(p: &mut UpkPackage, ledger: &mut Ledger) -> R<Vec<(usize, String, String)>> {
    let wanted = wanted_names();
    let mut edits = Vec::new();
    // The Workshop's loader slot, when still unrenamed, is the same length.
    if !p.names.iter().any(|s| s == "LoadFileToString") {
        if let Some(index) = p.names.iter().position(|s| s == "TransformedLeftX").filter(|i| !ledger.claimed(*i)) {
            edits.push((index, p.names[index].clone(), "LoadFileToString".to_string()));
            p.rename_name(index, "LoadFileToString")?;
            ledger.record_names(&p.names, LIVE_COSMETICS, &edits);
        }
    }
    let renames = ledger.plan_names(&p.names, &referenced_names(p), LIVE_COSMETICS, &wanted, 24)?;
    edits.extend(renames.iter().map(|(i, name)| (*i, p.names[*i].clone(), name.clone())));
    // Inert reflection names are shared infrastructure: they stay, and stay claimed,
    // after our hooks are removed, because other Hebnix patches may reuse them.
    p.rename_names_same_size(&renames)?;
    Ok(edits)
}
/// Blank import slots added to a package that runs out. The hooks bind about 50.
const MORE_IMPORTS: usize = 64;

/// Bind every native object the hooks need. Some game builds have too few blank import
/// slots for that, so those get more. Returns (slot, before, after) for the journal.
/// Call it after `prepare_names`, whose slots in `ledger` are left alone.
pub fn prepare_imports(p: &mut UpkPackage, ledger: &Ledger) -> R<Vec<(usize, Vec<u8>, Vec<u8>)>> {
    let blank = p.empty_import_slots().into_iter().map(|slot| Ok((slot, p.import_bytes(slot)?))).collect::<R<Vec<_>>>()?;
    match bind_imports(p) {
        Err(error) if p.empty_import_slots().is_empty() => {
            for (slot, bytes) in &blank { p.restore_import_bytes(*slot, bytes)?; }
            p.add_blank_imports(MORE_IMPORTS, &spare_locals(p, ledger)).map_err(|why| format!("{error} ({} blank). {why}", blank.len()))?;
            tracing::info!("Live cosmetics: added {MORE_IMPORTS} import slots, the game had {} blank", blank.len());
            bind_imports(p)
        }
        result => result,
    }
}
fn bind_imports(p: &mut UpkPackage) -> R<Vec<(usize, Vec<u8>, Vec<u8>)>> {
    let outer = p.find_object("Engine.SkelControlSingleBone").ok_or("Missing native wheel controller class")?;
    let mut edits = Vec::new();
    for (name, kind) in [("bApplyRotation", "BoolProperty"), ("bAddRotation", "BoolProperty"), ("bApplyTranslation", "BoolProperty"), ("bAddTranslation", "BoolProperty"), ("BoneRotationSpace", "ByteProperty"), ("BoneTranslationSpace", "ByteProperty"), ("BoneRotation", "StructProperty"), ("BoneTranslation", "StructProperty")] {
        if p.find_object(&format!("Engine.SkelControlSingleBone.{name}")).is_some() { continue; }
        let slot = p.empty_import_slots().into_iter().next().ok_or("No blank native wheel import slot")?;
        let (before, after) = p.bind_native_field(slot, outer, kind, name)?;
        edits.push((slot, before, after));
    }
    // These ProjectX members are not consistently imported by TAGame. Bind
    // the exact reflected fields used by the live lobby-name bytecode.
    for (outer, kind, name, label) in [
        ("ProjectX.OnlineGame_X", "Function", "GetPrimaryPlayer", "online-game function"),
        ("ProjectX.OnlineGame_X.GetPrimaryPlayer", "ObjectProperty", "ReturnValue", "online-player return"),
    ] {
        if p.find_object(&format!("{outer}.{name}")).is_some() { continue; }
        let parent = p.find_object(outer).ok_or_else(|| format!("Missing native {label} owner {outer}"))?;
        let slot = p.empty_import_slots().into_iter().next().ok_or("No native player-name import slot")?;
        let (before, after) = p.bind_native_field(slot, parent, kind, name)?;
        edits.push((slot, before, after));
    }
    for &(outer, kind, name) in inventory::IMPORTS.iter().chain(balls::IMPORTS).chain(menu_view::IMPORTS).chain(titles::IMPORTS).chain(underglow::IMPORTS) {
        if p.find_object(&format!("{outer}.{name}")).is_some() { continue; }
        let parent = p.find_object(outer).ok_or_else(|| format!("Missing inventory import owner {outer}"))?;
        let slot = p.empty_import_slots().into_iter().next().ok_or("No native inventory import slot")?;
        let (before, after) = p.bind_native_field(slot, parent, kind, name)?;
        edits.push((slot, before, after));
    }
    edits.extend(boost::prepare_imports(p)?);
    edits.extend(items::prepare_imports(p)?);
    for (parent, kind, name) in [("Core.Object", "Function", "DynamicLoadObject")] {
        if p.find_object(&format!("{parent}.{name}")).is_some() { continue; }
        let outer = p.find_object(parent).ok_or("Missing live decal loader owner")?;
        let slot = p.empty_import_slots().into_iter().next().ok_or("No live decal loader import slot")?;
        let (before, after) = p.bind_native_field(slot, outer, kind, name)?;
        edits.push((slot, before, after));
    }
    // In order: LookupTable's owner is the struct bound just before it.
    for (parent, kind, name) in [("Core.Object", "ScriptStruct", "RawDistribution"), ("Core.Object.RawDistribution", "ArrayProperty", "LookupTable"),
        ("Engine.ParticleModuleColor", "StructProperty", "StartColor")] {
        if p.find_object(&format!("{parent}.{name}")).is_some() { continue; }
        let outer = p.find_object(parent).ok_or_else(|| format!("Missing flip reset colour owner {parent}"))?;
        let slot = p.empty_import_slots().into_iter().next().ok_or("No flip reset colour import slot")?;
        let (before, after) = p.bind_native_field(slot, outer, kind, name)?;
        edits.push((slot, before, after));
    }
    Ok(edits)
}
