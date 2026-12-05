//! Dormant Game Mods, prepared once and enabled by file flags in the game.
use super::runtime::*;
use crate::patcher::{actions, bots_freeplay, celebration, chat_export, dispatcher, forfeit_command, lan_commands,
    script_patch::{Script, function_payload}, upk_package::UpkPackage};
use std::path::Path;
type R<T> = Result<T, String>;
pub const TARGETS: &[&str] = &["PlayerController_TA.NetClientInputRate", "PlayerInput_TA.GetDefaultActions",
    "HUDBase_TA.AddChatMessage", "GFxData_TextModerationManager_TA.HandleMessageReceived", "TextChatActor_TA.ServerSendMessageToPlayers",
    "Car_TA.OnSuperSonicChanged", "Car_TA.OnGroundChanged", "CarComponent_Jump_TA.Active.BeginState", "Car_TA.OnJumpReleased",
    "CarComponent_DoubleJump_TA.Active.BeginState", "CarComponent_Dodge_TA.Active.BeginState", "Car_TA.SetVehicleInput"];
/// Conditions an event checks first, or its data as `"key":value` JSON pieces.
type Parts = fn(&UpkPackage) -> R<Vec<Script>>;
/// Car events for plugins, sent as Stats API events before each function returns: the event,
/// how `self` reaches the car (None when it is the car), what must hold first, and its data.
/// Each also reports "frame", the car's physics frame (120 a second of game time), to time
/// inputs by: the events reach plugins later than they happen. All of these functions end in
/// their only return, so the event follows every path through them.
/// No HitWorld: the game never calls ApplyHitWallAdjustmentForces for a car hitting
/// a wall, and nothing else in script sees it.
const CAR_EVENTS: [(&str, &str, Option<&str>, Parts, Parts); 7] = [
    ("Car_TA.OnSuperSonicChanged", "Supersonic", None, nothing,
        |p| Ok(vec![text("\"on\":"), choice(self_bool(p, "Vehicle_TA.bSupersonic")?, text("true"), text("false"))?])),
    ("Car_TA.OnGroundChanged", "Landed", None, |p| Ok(vec![self_bool(p, "Vehicle_TA.bOnGround")?]), nothing),
    ("CarComponent_Jump_TA.Active.BeginState", "Jump", Some("CarComponent_TA.Car"), nothing, nothing),
    ("Car_TA.OnJumpReleased", "JumpReleased", None, nothing, nothing),
    ("CarComponent_DoubleJump_TA.Active.BeginState", "DoubleJump", Some("CarComponent_TA.Car"), nothing, nothing),
    // DodgeDirection is the stick direction the dodge took, x forward and y right, length 1
    ("CarComponent_Dodge_TA.Active.BeginState", "Dodge", Some("CarComponent_TA.Car"), nothing, |p| {
        let axis = |name| Ok::<_, String>(cast(0x55, member(p, "Core.Object.Vector", name, var(p, 0x01, "CarComponent_Dodge_TA.DodgeDirection")?, false)?));
        Ok(vec![text("\"x\":"), axis("X")?, text(",\"y\":"), axis("Y")?])
    }),
    // Pitch pushed past 0.8 while dodging, as Speedflip Trainer times a flip cancel. SetVehicleInput runs
    // every tick for every car, so the dodge check goes first.
    ("Car_TA.SetVehicleInput", "FlipCancel", None, |p| {
        let dodge = var(p, 0x01, "Vehicle_TA.DodgeComponent")?;
        let mut active = raw(&[0x2d]); active.append(&var(p, 0x01, "CarComponent_TA.bActive")?);
        let pitched = |input: Script| Ok::<_, String>(native(0xb1, &[member(p, "_Types_TA.VehicleInputs", "Pitch", input, false)?, float(0.8)]));
        Ok(vec![native(0xce, &[dodge.clone(), raw(&[0x2a])]), context(p, dodge, active, Some("CarComponent_TA.bActive"))?,
            pitched(var(p, 0x01, "Vehicle_TA.Input")?)?, native(0x81, &[pitched(var(p, 0x2b, "Car_TA.SetVehicleInput.OldInput")?)?])])
    }, nothing),
];
fn nothing(_: &UpkPackage) -> R<Vec<Script>> { Ok(Vec::new()) }
fn self_bool(p: &UpkPackage, path: &str) -> R<Script> { let mut s = raw(&[0x2d]); s.append(&var(p, 0x01, path)?); Ok(s) }
/// `[if (<only>)] if (Controller != None) if (Controller.IsLocalPlayerController()) if (Chat Functions on)
/// if (exporter != None) exporter.SendDataToSockets(..)`: every car runs these, so only yours
/// reports, remote cars have no Controller, and with the Stats API off there is no exporter.
fn car_event(p: &UpkPackage, base: usize, name: &str, car: Option<&str>, only: Parts, data: Parts) -> R<Script> {
    use crate::patcher::chat_test::{exporter, send_event_from, stats_event};
    let on_car = |body: Script, property: &str| match car {
        None => Ok(body),
        Some(path) => context(p, var(p, 0x01, path)?, body, Some(property)),
    };
    let frame = on_car(call(p, "RBActor_TA.GetPhysicsFrame", &[])?, "RBActor_TA.GetPhysicsFrame.ReturnValue")?;
    let mut json = vec![text("\"frame\":"), cast(0x53, frame)];
    let data = data(p)?;
    if !data.is_empty() { json.push(text(",")); json.extend(data); }
    let mut body = send_event_from(p, stats_event(name, json))?;
    let controller = on_car(var(p, 0x01, "Engine.Pawn.Controller")?, "Engine.Pawn.Controller")?;
    let local = context(p, controller.clone(), virtual_call(p, "IsLocalPlayerController", &[])?, Some("Engine.Controller.IsLocalPlayerController.ReturnValue"))?;
    // cheapest first: physics runs these for every car, and the flag read is a long chain
    let mut conditions = only(p)?;
    conditions.extend([native(0xce, &[controller, raw(&[0x2a])]), local, flag(p, "mods.chat-test")?, native(0xce, &[exporter(p)?, raw(&[0x2a])])]);
    // innermost first; each guard starts where the conditions before it end
    let starts: Vec<usize> = conditions.iter().scan(base, |at, c| { let start = *at; *at += 3 + c.mem_size(); Some(start) }).collect();
    for (condition, start) in conditions.into_iter().zip(starts).rev() { body = guard(start, condition, body)?; }
    Ok(body)
}
fn bytes(p: &UpkPackage, path: &str) -> R<(usize, Vec<u8>)> {
    let index = p.find_object(path).filter(|i| *i > 0).ok_or_else(|| format!("Missing {path}"))? as usize - 1;
    let e = &p.exports[index]; Ok((index, p.image[e.serial_offset..e.serial_offset + e.serial_size].to_vec()))
}
fn choice(condition: Script, yes: Script, no: Script) -> R<Script> {
    let mut code = raw(&[0x45]);
    code.append(&condition).raw(&u16::try_from(yes.mem_size()).map_err(|_| "Conditional overflow")?.to_le_bytes()).append(&yes)
        .raw(&u16::try_from(no.mem_size()).map_err(|_| "Conditional overflow")?.to_le_bytes()).append(&no);
    Ok(code)
}
fn save(p: &UpkPackage, key: &str, value: Script) -> R<Script> {
    // Use the same provider as runtime::get. The private getter is a safe
    // receiver for Set once evaluated through its saved-object expression.
    super::runtime::set(p, key, value)
}
pub fn bindings(p: &UpkPackage, base: usize) -> R<Script> {
    let input = var(p, 0x01, "Engine.PlayerController.PlayerInput")?;
    let mut script = Script::new();
    let owner = cast(0x56, input.clone());
    let changed_owner = native(0xc0, &[get(p, "HbxBindOwner")?, owner.clone()]);
    let mut reset = Script::new();
    for id in ["forfeit", "celebration", "bots-freeplay"] { for kind in ["key", "pad"] {
        reset.append(&save(p, &format!("HbxBound.{id}.{kind}"), text(""))?);
    }}
    reset.append(&save(p, "HbxBindOwner", owner)?);
    script.append(&guard(base, changed_owner, reset)?);
    for (slot, id) in [(1, "forfeit"), (2, "celebration"), (3, "bots-freeplay")] { for kind in ["key", "pad"] {
        let bound_key = format!("HbxBound.{id}.{kind}");
        let command_key = format!("HbxPriorBind.{id}.{kind}");
        let previous = get(p, &bound_key)?;
        let wanted = choice(flag(p, &format!("mods.{id}"))?, get(p, &format!("HbxLive.bind.{id}.{kind}"))?, text(""))?;
        let changed = native(0xc0, &[previous.clone(), wanted.clone()]);
        let body_base = base + script.mem_size() + 3 + changed.mem_size();
        let mut body = Script::new();
        let restore = context(p, input.clone(), virtual_call(p, "SetBind", &[cast(0x60, previous.clone()), get(p, &command_key)?])?, None)?;
        body.append(&guard(body_base, native(0xc0, &[previous, text("")]), restore)?);
        let read = context(p, input.clone(), virtual_call(p, "GetBind", &[cast(0x60, wanted.clone())])?, Some("UISavedValues_TA.Get.ReturnValue"))?;
        let mut apply = save(p, &command_key, read)?;
        apply.append(&context(p, input.clone(), virtual_call(p, "SetBind", &[cast(0x60, wanted.clone()), text(&format!("NetClientInputRate {slot}"))])?, None)?);
        body.append(&guard(body_base + body.mem_size(), native(0xc0, &[wanted.clone(), text("")]), apply)?);
        body.append(&save(p, &bound_key, wanted)?);
        script.append(&guard(base + script.mem_size(), changed, body)?);
    }}
    Ok(script)
}
pub fn prepare(p: &mut UpkPackage, backups: &Path) -> R<Vec<(String, Vec<u8>, Vec<u8>)>> {
    crate::patcher::instant_suite::edit_bridge(p, false)?;
    dispatcher::normalize_for_live(p, backups)?;
    chat_export::normalize_for_live(p)?;
    lan_commands::normalize_for_live(p)?;
    for slot in 1..=3 { if actions::has(p, slot) { actions::remove(p, slot)?; } }
    let mut compiled = Vec::new();
    let (_, before) = bytes(p, TARGETS[1])?;
    for slot in 1..=3 { actions::add(p, slot, &format!("NetClientInputRate {slot}"))?; }
    let (index, after) = bytes(p, TARGETS[1])?;
    compiled.push((TARGETS[1].into(), before.clone(), after));
    p.replace_export_payload(index, &before)?;
    let (_, before) = bytes(p, TARGETS[0])?;
    let mut script = Script::new();
    for (id, key, mut body, jumps) in [
        (1, "forfeit", forfeit_command::live_body(p)?, vec![]),
        { let (b, j) = celebration::live_body(p)?; (2, "celebration", b, j) },
        { let (b, j) = bots_freeplay::live_body(p)?; (3, "bots-freeplay", b, j) },
    ] {
        let rate = native(0x9a, &[var(p, 0x2b, "PlayerController_TA.NetClientInputRate.Rate")?, int(id)]);
        let enabled = flag(p, &format!("mods.{key}"))?;
        let base = script.mem_size() + 3 + rate.mem_size();
        let body_base = base + 3 + enabled.mem_size();
        for at in jumps {
            let target = u16::from_le_bytes(body.bytes()[at..at + 2].try_into().unwrap()) as usize;
            body.set_word(at, u16::try_from(target + body_base).map_err(|_| "Game Mod branch overflow")?);
        }
        let mut execute = guard(base, enabled, body)?;
        execute.append(&ret(raw(&[0x0b])));
        script.append(&guard(script.mem_size(), rate, execute)?);
    }
    script.raw(&[0x04, 0x0b, 0x4c]);
    compiled.push((TARGETS[0].into(), before.clone(), function_payload(&before, &script)?));
    for path in chat_export::LIVE_TARGETS {
        let (_, before) = bytes(p, path)?;
        let mut script = Script::of_function(&before)?;
        if !script.bytes().ends_with(&[0x04, 0x0b, 0x4c]) { return Err("Unexpected chat function ending".into()); }
        let (base, enabled) = (script.mem_size() - 3, flag(p, "mods.chat-export")?);
        let body = guard(base, enabled.clone(), chat_export::live_body(p, path, base + 3 + enabled.mem_size())?)?;
        script.insert_before_tail(3, &body);
        compiled.push((path.into(), before.clone(), function_payload(&before, &script)?));
    }
    let path = TARGETS[4]; let (_, before) = bytes(p, path)?;
    let mut script = Script::of_function(&before)?;
    let enabled = flag(p, "mods.lan-commands")?;
    let base = script.mem_size() - 3;
    let body = lan_commands::live_body(p, base + 3 + enabled.mem_size())?;
    script.insert_before_tail(3, &guard(base, enabled, body)?);
    compiled.push((path.into(), before.clone(), function_payload(&before, &script)?));
    for (path, name, car, only, data) in CAR_EVENTS {
        let (_, before) = bytes(p, path)?;
        let mut script = Script::of_function(&before)?;
        if !script.bytes().ends_with(&[0x04, 0x0b, 0x4c]) { return Err(format!("Unexpected {path} ending")); }
        let body = car_event(p, script.mem_size() - 3, name, car, only, data)?;
        script.insert_before_tail(3, &body);
        compiled.push((path.into(), before.clone(), function_payload(&before, &script)?));
    }
    Ok(compiled)
}
#[cfg(test)]
mod tests {
    use super::*;

    /// The car hooks build on the real package and decompile; set HEBNIX_UPK_TEST_OUT to keep the copy.
    #[test]
    #[ignore = "requires HEBNIX_UPK_TEST_SOURCE pointing to TAGame.upk"]
    fn car_events_on_real_package() {
        let source = std::env::var_os("HEBNIX_UPK_TEST_SOURCE").unwrap();
        let mut p = UpkPackage::load(Path::new(&source)).unwrap();
        let backups = std::env::temp_dir().join("hebnix_game_mods_test");
        let compiled = prepare(&mut p, &backups).unwrap();
        for path in CAR_EVENTS.iter().map(|(path, ..)| *path).chain(chat_export::LIVE_TARGETS) {
            let (_, _, after) = compiled.iter().find(|(name, _, _)| name == path).unwrap();
            let (index, _) = bytes(&p, path).unwrap();
            p.replace_export_payload(index, after).unwrap();
            assert!(after.windows(9).any(|w| w == b"{\"Event\":"), "{path}");
        }
        let packed = p.repacked_fast().unwrap();
        UpkPackage::from_bytes(packed.clone()).unwrap();
        if let Some(out) = std::env::var_os("HEBNIX_UPK_TEST_OUT") {
            std::fs::write(out, packed).unwrap();
        }
    }
}
