//! Dormant Game Mods, prepared once and enabled by file flags in the game.
use super::runtime::*;
use crate::{actions, bots_freeplay, celebration, chat_export, dispatcher, forfeit_command, lan_commands,
    script_patch::{Script, function_payload}, upk_package::UpkPackage};
use std::path::Path;
type R<T> = Result<T, String>;
pub const TARGETS: &[&str] = &["PlayerController_TA.NetClientInputRate", "PlayerInput_TA.GetDefaultActions",
    "HUDBase_TA.AddChatMessage", "GFxData_TextModerationManager_TA.HandleMessageReceived", "TextChatActor_TA.ServerSendMessageToPlayers",
    "Car_TA.OnSuperSonicChanged", "Car_TA.OnGroundChanged", "CarComponent_Jump_TA.Active.BeginState", "Car_TA.OnJumpReleased",
    "CarComponent_DoubleJump_TA.Active.BeginState", "CarComponent_Dodge_TA.Active.BeginState", "Car_TA.SetVehicleInput",
    DEV_LOG, REPLAY_TICK, "CameraSettingsActor_TA.SetCameraRotation", "CameraSettingsActor_TA.SetUsingSecondaryCamera",
    "CameraSettingsActor_TA.SetUsingBehindView", "GFxData_PRI_TA.HandleClub", "GFxData_PRI_TA.HandleClubID",
    "ClubPersonas_TA.RefreshPersona", "ClubPersonas_TA.ClubTagWithNameSanitized"];
/// The scoreboard row's club tag comes from the ClubID these two set: with the setting on they
/// put the default (none) back before they return.
const CLUB_TAG_HANDLERS: [&str; 2] = ["GFxData_PRI_TA.HandleClub", "GFxData_PRI_TA.HandleClubID"];
/// The replay game's tick: the replay's playback frame goes out as a `ReplayFrame` event.
const REPLAY_TICK: &str = "GameInfo_Replay_TA.Tick";
/// The Workshop menus ask Hebnix for things (host a map, download one, sync a LAN
/// row) through `DevUtil.Log`, which lands here. Launch.log reached Hebnix minutes
/// late, as the game writes it in 4 KB blocks, so the hook also sends those
/// requests as Stats API events.
const DEV_LOG: &str = "GFxData_DevUtil_TA.Log";
/// The log categories Hebnix acts on (`ui/workshop/ingame_menu.rs::workshop_request`).
const WORKSHOP_REQUESTS: [&str; 4] = ["HBXHOSTREQ", "HBXDL", "HBXSYNC", "HBXSEARCH"];
/// Conditions an event checks first, or its data as `"key":value` JSON pieces.
type Parts = fn(&UpkPackage) -> R<Vec<Script>>;
/// Car events for plugins, sent as Stats API events before each function returns: the event,
/// how `self` reaches the car (None when it is the car), what must hold first, and its data.
/// Each also reports "frame", the car's physics frame (120 a second of game time), to time
/// inputs by: the events reach plugins later than they happen. All of these functions end in
/// their only return, so the event follows every path through them.
/// No HitWorld: the game never calls ApplyHitWallAdjustmentForces for a car hitting
/// a wall, and nothing else in script sees it.
/// `late` conditions come after the ones every event has, for events only some plugins read.
const CAR_EVENTS: [(&str, &str, Option<&str>, Parts, Parts, Parts); 8] = [
    ("Car_TA.OnSuperSonicChanged", "Supersonic", None, nothing, nothing,
        |p| Ok(vec![text("\"on\":"), choice(self_bool(p, "Vehicle_TA.bSupersonic")?, text("true"), text("false"))?])),
    ("Car_TA.OnGroundChanged", "Landed", None, |p| Ok(vec![self_bool(p, "Vehicle_TA.bOnGround")?]), nothing, nothing),
    ("CarComponent_Jump_TA.Active.BeginState", "Jump", Some("CarComponent_TA.Car"), nothing, nothing, nothing),
    ("Car_TA.OnJumpReleased", "JumpReleased", None, nothing, nothing, nothing),
    ("CarComponent_DoubleJump_TA.Active.BeginState", "DoubleJump", Some("CarComponent_TA.Car"), nothing, nothing, nothing),
    // DodgeDirection is the stick direction the dodge took, x forward and y right, length 1
    ("CarComponent_Dodge_TA.Active.BeginState", "Dodge", Some("CarComponent_TA.Car"), nothing, nothing, |p| {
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
    }, nothing, nothing),
    // The stick, throttle and boost, when one changes (the sticks in steps of 0.05). Only while a plugin
    // that reads them is on: Hebnix sets the flag, and the compare after it runs for no one else.
    ("Car_TA.SetVehicleInput", "InputChange", None, nothing, |p| {
        let now = || var(p, 0x01, "Vehicle_TA.Input");
        let old = || var(p, 0x2b, "Car_TA.SetVehicleInput.OldInput");
        let step = |input: Script, name: &str| Ok::<_, String>(cast(0x53, cast(0x44, native(0xab, &[member(p, "_Types_TA.VehicleInputs", name, input, false)?, float(20.)]))));
        let held = |input: Script, name: &str| member(p, "_Types_TA.VehicleInputs", name, input, false);
        // a button that is held now and was not, or the other way round
        let toggled = |name: &str| Ok::<_, String>(choice(held(now()?, name)?, native(0x81, &[held(old()?, name)?]), held(old()?, name)?)?);
        let boost = toggled("bHoldingBoost")?;
        let buttons = BUTTONS.iter().try_fold(boost, |rest, (name, _)| Ok::<_, String>(choice(toggled(name)?, raw(&[0x27]), rest)?))?;
        let moved = INPUT_AXES.iter().rev().try_fold(buttons, |rest, axis| Ok::<_, String>(choice(native(0xc0, &[step(now()?, axis)?, step(old()?, axis)?]), raw(&[0x27]), rest)?))?;
        Ok(vec![flag(p, "input-events")?, moved])
    }, |p| {
        let axes = INPUT_AXES.iter().map(|axis| Ok::<_, String>(vec![text(&format!("\"{}\":", axis.to_lowercase())),
            cast(0x55, member(p, "_Types_TA.VehicleInputs", axis, var(p, 0x01, "Vehicle_TA.Input")?, false)?), text(",")])).collect::<R<Vec<_>>>()?;
        let mut data: Vec<Script> = axes.into_iter().flatten().collect();
        data.extend([text("\"boost\":"), choice(member(p, "_Types_TA.VehicleInputs", "bHoldingBoost", var(p, 0x01, "Vehicle_TA.Input")?, false)?, text("true"), text("false"))?]);
        for (name, key) in BUTTONS {
            data.extend([text(&format!(",\"{key}\":")), choice(member(p, "_Types_TA.VehicleInputs", name, var(p, 0x01, "Vehicle_TA.Input")?, false)?, text("true"), text("false"))?]);
        }
        // the replay's NumFrames (30 a second while recording): the clock a replay plays on, 0 without one
        let game_event = field(p, var(p, 0x01, "Vehicle_TA.PRI")?, "PRI_TA.GameEvent")?;
        let director = field(p, dynamic(p, "GameEvent_Soccar_TA", game_event)?, "GameEvent_Soccar_TA.ReplayDirector")?;
        let replay = field(p, director, "ReplayDirector_TA.Replay")?;
        data.extend([text(",\"replay\":"), cast(0x53, field(p, replay, "Replay_TA.NumFrames")?)]);
        Ok(data)
    }),
];
/// The right stick and the camera buttons, as a `CameraChange` event whenever one changes. These are
/// the local player's own calls (the server ones are separate functions), and the event carries all of
/// it: "pitch" and "yaw" (0 to 255, 127 centred), "ball_cam", "rear_view" and the replay clock.
/// SetCameraRotation runs every tick, but only a change stamps LastRotationChangeTime with the
/// current time, so that is what the event waits for.
const CAMERA_EVENTS: [(&str, Parts); 3] = [
    ("CameraSettingsActor_TA.SetCameraRotation", |p| {
        let now = field(p, var(p, 0x01, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
        Ok(vec![native(0xb4, &[var(p, 0x01, "CameraSettingsActor_TA.LastRotationChangeTime")?, now])])
    }),
    ("CameraSettingsActor_TA.SetUsingSecondaryCamera", nothing),
    ("CameraSettingsActor_TA.SetUsingBehindView", nothing),
];
/// The stick and throttle axes of `_Types_TA.VehicleInputs` an `InputChange` event carries.
const INPUT_AXES: [&str; 5] = ["Pitch", "Yaw", "Roll", "Steer", "Throttle"];
/// The buttons besides boost an `InputChange` event carries: the `VehicleInputs` flag, and its JSON key.
const BUTTONS: [(&str, &str); 3] = [("bJump", "jump"), ("bHandbrake", "handbrake"), ("bAirRoll", "air_roll")];
fn nothing(_: &UpkPackage) -> R<Vec<Script>> { Ok(Vec::new()) }
fn self_bool(p: &UpkPackage, path: &str) -> R<Script> { let mut s = raw(&[0x2d]); s.append(&var(p, 0x01, path)?); Ok(s) }
/// `[if (<only>)] if (Controller != None) if (Controller.IsLocalPlayerController()) if (Chat Functions on)
/// if (exporter != None) exporter.SendDataToSockets(..)`: every car runs these, so only yours
/// reports, remote cars have no Controller, and with the Stats API off there is no exporter.
fn car_event(p: &UpkPackage, base: usize, name: &str, car: Option<&str>, only: Parts, late: Parts, data: Parts) -> R<Script> {
    use crate::chat_test::{exporter, send_event_from, stats_event};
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
    conditions.extend(late(p)?);
    // innermost first; each guard starts where the conditions before it end
    let starts: Vec<usize> = conditions.iter().scan(base, |at, c| { let start = *at; *at += 3 + c.mem_size(); Some(start) }).collect();
    for (condition, start) in conditions.into_iter().zip(starts).rev() { body = guard(start, condition, body)?; }
    Ok(body)
}
/// The persona's own ClubTag, which the scoreboard text and chat read, is set by these two (the second after the
/// word filter answers): with the setting on, `Persona.ClubTag = "";` follows. Yours is the persona whose
/// PlayerID prints the same as the local player's.
fn club_tag_persona(p: &UpkPackage, base: usize, path: &str) -> R<Script> {
    let persona = if path.ends_with("RefreshPersona") { var(p, 0x2b, "ClubPersonas_TA.RefreshPersona.Persona")? }
        else { field(p, var(p, 0x2b, "ClubPersonas_TA.ClubTagWithNameSanitized.PClub")?, "PersonaClubData.Persona")? };
    let engine = static_call(p, "Engine.Engine", call(p, "Engine.Engine.GetEngine", &[])?, Some("Engine.Engine.GetEngine.ReturnValue"))?;
    let local = dynamic(p, "LocalPlayer_TA", element(0, field(p, engine, "Engine.Engine.GamePlayers")?))?;
    let online = field(p, local, "ProjectX.LocalPlayer_X.OnlinePlayer")?;
    let id = |uid: Script| static_call(p, "ProjectX.Online_X", virtual_call(p, "UniqueNetIdToString", &[uid])?, Some("PlayerVanity_TA.PlayerName"));
    let mine = native(0xcc, &[id(field(p, persona.clone(), "Persona_TA.PlayerID")?)?, id(field(p, online, "ProjectX.OnlinePlayer_X.PlayerID")?)?]);
    let hidden = choice(flag(p, "scoreboard.club-self")?, mine, raw(&[0x28]))?;
    let hidden = choice(flag(p, "scoreboard.club-all")?, raw(&[0x27]), hidden)?;
    guard(base, hidden, assign(field(p, persona, "Persona_TA.ClubTag")?, text("")))
}
/// `if (club-all || (club-self && PRI == the local player's PRI)) ClubID = default.ClubID;`. The row's
/// bLocalPlayer is not set yet when the first HandleClubID runs, so it compares the PRI itself.
fn club_tag_hide(p: &UpkPackage, base: usize) -> R<Script> {
    let shell = var(p, 0x01, "ProjectX.GFxDataRow_X.Shell")?;
    let player = field(p, shell, "ProjectX.GFxShell_X.Player")?;
    let local = field(p, field(p, player, "Engine.Player.Actor")?, "Engine.Controller.PlayerReplicationInfo")?;
    let mine = native(0x81, &[native(0xce, &[var(p, 0x01, "GFxData_PRI_TA.PRI")?, local])]);
    let hidden = choice(flag(p, "scoreboard.club-self")?, mine, raw(&[0x28]))?;
    let hidden = choice(flag(p, "scoreboard.club-all")?, raw(&[0x27]), hidden)?;
    let clear = assign(var(p, 0x01, "GFxData_PRI_TA.ClubID")?, default_value(p, "GFxData_PRI_TA", "GFxData_PRI_TA.ClubID")?);
    guard(base, hidden, clear)
}
/// `if (only) if (Input events on) if (exporter != None) exporter.SendDataToSockets(CameraChange)`,
/// before a CameraSettingsActor_TA function returns.
fn camera_event(p: &UpkPackage, base: usize, only: Parts) -> R<Script> {
    use crate::chat_test::{exporter, send_event_from, stats_event};
    let byte = |name: &str| Ok::<_, String>(cast(0x52, var(p, 0x01, &format!("CameraSettingsActor_TA.{name}"))?));
    let flag_json = |name: &str| Ok::<_, String>(choice(self_bool(p, &format!("CameraSettingsActor_TA.{name}"))?, text("true"), text("false"))?);
    let game_event = field(p, var(p, 0x01, "CameraSettingsActor_TA.PRI")?, "PRI_TA.GameEvent")?;
    let director = field(p, dynamic(p, "GameEvent_Soccar_TA", game_event)?, "GameEvent_Soccar_TA.ReplayDirector")?;
    let replay = field(p, director, "ReplayDirector_TA.Replay")?;
    let json = vec![text("\"pitch\":"), byte("CameraPitch")?, text(",\"yaw\":"), byte("CameraYaw")?,
        text(",\"ball_cam\":"), flag_json("bUsingSecondaryCamera")?, text(",\"rear_view\":"), flag_json("bUsingBehindView")?,
        text(",\"replay\":"), cast(0x53, field(p, replay, "Replay_TA.NumFrames")?)];
    let mut body = send_event_from(p, stats_event("CameraChange", json))?;
    let mut conditions = only(p)?;
    conditions.extend([flag(p, "input-events")?, flag(p, "mods.chat-test")?, native(0xce, &[exporter(p)?, raw(&[0x2a])])]);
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
/// The Game Mods with a key: their `NetClientInputRate` number and settings id.
const KEYED: [(i32, &str); 3] = [(1, "forfeit"), (2, "celebration"), (3, "bots-freeplay")];
/// Copy each enabled mod's key and button out of the live settings when those change. A HbxLive
/// read searches the whole settings text, too slow for `key_presses` to do every frame.
pub fn store_keys(p: &UpkPackage, base: usize) -> R<Script> {
    let generation = live_generation(p)?;
    let changed = native(0xc0, &[get(p, "HbxKeysGeneration")?, generation.clone()]);
    let mut store = set(p, "HbxKeysGeneration", generation)?;
    for (slot, id) in KEYED { for kind in ["key", "pad"] {
        // None is never pressed
        let bound = choice(flag(p, &format!("mods.{id}"))?, get(p, &format!("HbxLive.bind.{id}.{kind}"))?, text("None"))?;
        store.append(&set(p, &format!("HbxKey{slot}.{kind}"), bound)?);
    }}
    guard(base, changed, store)
}
/// Every frame of a match: run a mod's command when its key or button goes down. The keys are read
/// here because binding them with PlayerInput.SetBind crashes the game (RocketLeague.exe+0x368445).
pub fn key_presses(p: &UpkPackage, base: usize) -> R<Script> {
    let input = dynamic(p, "PlayerInput_TA", var(p, 0x01, "Engine.PlayerController.PlayerInput")?)?;
    let pressed = |slot: i32, kind: &str| {
        let key = cast(0x60, get(p, &format!("HbxKey{slot}.{kind}"))?);
        context(p, input.clone(), call(p, "PlayerInput_TA.IsKeyPressed", &[key])?, Some("PlayerInput_TA.IsKeyPressed.ReturnValue"))
    };
    let ready = native(0xce, &[input.clone(), raw(&[0x2a])]);
    let body_base = base + 3 + ready.mem_size();
    let mut body = Script::new();
    for (slot, _) in KEYED {
        let state = format!("HbxKeyDown{slot}");
        let down = choice(choice(pressed(slot, "key")?, raw(&[0x27]), pressed(slot, "pad")?)?, text("1"), text("0"))?;
        let changed = native(0xc0, &[get(p, &state)?, down.clone()]);
        let change_base = body_base + body.mem_size() + 3 + changed.mem_size();
        let mut change = set(p, &state, down)?;
        let went_down = native(0xcc, &[get(p, &state)?, text("1")]);
        change.append(&guard(change_base + change.mem_size(), went_down, call(p, "PlayerController_TA.NetClientInputRate", &[int(slot)])?)?);
        body.append(&guard(body_base + body.mem_size(), changed, change)?);
    }
    guard(base, ready, body)
}
pub fn prepare(p: &mut UpkPackage, backups: &Path) -> R<Vec<(String, Vec<u8>, Vec<u8>)>> {
    crate::instant_suite::edit_bridge(p, false)?;
    dispatcher::normalize_for_live(p, backups)?;
    chat_export::normalize_for_live(p)?;
    lan_commands::normalize_for_live(p)?;
    for slot in 1..=3 { if actions::has(p, slot) { actions::remove(p, slot)?; } }
    // The hooks below are appended to these functions. One already there has no
    // record of the original, and another on top repeats it until jumps overflow.
    for &path in &TARGETS[2..] {
        if bytes(p, path)?.1.windows(8).any(|w| w == b"HbxLive.") {
            return Err(format!("{path} still has an older Hebnix hook. Verify Rocket League's files in Epic or Steam, then reinstall Live Cosmetics"));
        }
    }
    let mut compiled: Vec<(String, Vec<u8>, Vec<u8>)> = Vec::new();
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
    for (path, name, car, only, late, data) in CAR_EVENTS {
        let (_, before) = bytes(p, path)?;
        // a function with two events (SetVehicleInput) gets the second one after the first
        let earlier = compiled.iter().position(|(done, ..)| done.as_str() == path);
        let mut script = Script::of_function(earlier.map_or(&before, |i| &compiled[i].2))?;
        if !script.bytes().ends_with(&[0x04, 0x0b, 0x4c]) { return Err(format!("Unexpected {path} ending")); }
        let body = car_event(p, script.mem_size() - 3, name, car, only, late, data)?;
        script.insert_before_tail(3, &body);
        let payload = function_payload(&before, &script)?;
        match earlier {
            Some(i) => compiled[i].2 = payload,
            None => compiled.push((path.into(), before, payload)),
        }
    }
    for path in ["ClubPersonas_TA.RefreshPersona", "ClubPersonas_TA.ClubTagWithNameSanitized"] {
        let (_, before) = bytes(p, path)?;
        let mut script = Script::of_function(&before)?;
        if !script.bytes().ends_with(&[0x04, 0x0b, 0x4c]) { return Err(format!("Unexpected {path} ending")); }
        let body = club_tag_persona(p, script.mem_size() - 3, path)?;
        script.insert_before_tail(3, &body);
        compiled.push((path.into(), before.clone(), function_payload(&before, &script)?));
    }
    for path in CLUB_TAG_HANDLERS {
        let (_, before) = bytes(p, path)?;
        let mut script = Script::of_function(&before)?;
        if !script.bytes().ends_with(&[0x04, 0x0b, 0x4c]) { return Err(format!("Unexpected {path} ending")); }
        let body = club_tag_hide(p, script.mem_size() - 3)?;
        script.insert_before_tail(3, &body);
        compiled.push((path.into(), before.clone(), function_payload(&before, &script)?));
    }
    for (path, only) in CAMERA_EVENTS {
        let (_, before) = bytes(p, path)?;
        let mut script = Script::of_function(&before)?;
        if !script.bytes().ends_with(&[0x04, 0x0b, 0x4c]) { return Err(format!("Unexpected {path} ending")); }
        let body = camera_event(p, script.mem_size() - 3, only)?;
        script.insert_before_tail(3, &body);
        compiled.push((path.into(), before.clone(), function_payload(&before, &script)?));
    }
    compiled.extend(workshop_requests(p)?);
    compiled.push(replay_frame(p)?);
    Ok(compiled)
}
/// `GameInfo_Replay_TA.Tick`, which only a replay runs: `if (exporter != None)
/// exporter.SendDataToSockets({"Event":"ReplayFrame","Data":{"frame":CurrentFrame,"match":MatchGUID}})`.
/// Hebnix finds the input recorded at that frame of that match.
fn replay_frame(p: &UpkPackage) -> R<(String, Vec<u8>, Vec<u8>)> {
    use crate::chat_test::{exporter, json_string, send_event_from, stats_event};
    let (_, before) = bytes(p, REPLAY_TICK)?;
    let mut script = Script::of_function(&before)?;
    if !script.bytes().ends_with(&[0x04, 0x0b, 0x4c]) { return Err(format!("Unexpected {REPLAY_TICK} ending")); }
    let replay = var(p, 0x01, "GameInfo_Replay_TA.Replay")?;
    let frame = cast(0x53, field(p, replay.clone(), "Replay_TA.CurrentFrame")?);
    let send = send_event_from(p, stats_event("ReplayFrame", vec![
        text("\"frame\":"), frame, text(",\"match\":"), json_string(field(p, replay, "Replay_TA.MatchGUID")?)]))?;
    let exported = native(0xce, &[exporter(p)?, raw(&[0x2a])]);
    let base = script.mem_size() - 3;
    script.insert_before_tail(3, &guard(base, exported, send)?);
    Ok((REPLAY_TICK.into(), before.clone(), function_payload(&before, &script)?))
}
/// `if (Category == "HBXHOSTREQ" || ..) if (exporter != None)
/// exporter.SendDataToSockets({"Event":"HebnixWorkshop","Data":{"tag":Category,"text":Message}})`
/// before DevUtil.Log returns. None, leaving the rest of live cosmetics alone, when
/// this game build's function has another shape.
fn workshop_requests(p: &UpkPackage) -> R<Option<(String, Vec<u8>, Vec<u8>)>> {
    use crate::chat_test::{exporter, json_string, send_event_from, stats_event};
    let (_, before) = bytes(p, DEV_LOG)?;
    let mut script = Script::of_function(&before)?;
    // its own Log_Native(Category, ..) reads the parameter as a local, as the hook will
    let category = var(p, 0x2b, &format!("{DEV_LOG}.Category"))?;
    if !script.bytes().ends_with(&[0x04, 0x0b, 0x4c]) || !script.bytes().windows(5).any(|w| w == category.bytes()) {
        tracing::warn!("live cosmetics: {DEV_LOG} changed shape, Workshop menu requests stay in Launch.log");
        return Ok(None);
    }
    let param = |name: &str| var(p, 0x2b, &format!("{DEV_LOG}.{name}"));
    // Category == a or (Category == b or ..), as ?: with 0x27 true
    let is = |tag: &str| Ok::<_, String>(native(0xcc, &[param("Category")?, text(tag)]));
    let (last, rest) = WORKSHOP_REQUESTS.split_last().ok_or("No Workshop requests")?;
    let wanted = rest.iter().rev().try_fold(is(last)?, |or, tag| choice(is(tag)?, raw(&[0x27]), or))?;
    let base = script.mem_size() - 3;
    let send = send_event_from(p, stats_event("HebnixWorkshop", vec![
        text("\"tag\":"), json_string(param("Category")?), text(",\"text\":"), json_string(param("Message")?)]))?;
    let exported = native(0xce, &[exporter(p)?, raw(&[0x2a])]);
    let inner = guard(base + 3 + wanted.mem_size(), exported, send)?;
    script.insert_before_tail(3, &guard(base, wanted, inner)?);
    Ok(Some((DEV_LOG.into(), before.clone(), function_payload(&before, &script)?)))
}
