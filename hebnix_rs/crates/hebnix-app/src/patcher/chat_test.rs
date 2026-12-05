//! Local match chat through the StatsAPI command socket and the HUD's Flash event.
use super::script_patch::{Script, replace_script};
use super::upk_package::UpkPackage;
use super::workshop_host::{
    COMMAND, call, context, field, jump, native, native_nothing, object, payload, store, string,
};
use eframe::egui;
use hebnix_sdk::stats::{WsCommand, websocket::WsStatsClient};
use std::{path::Path, sync::mpsc};

const NAME: &str = "HebnixChatTest";
const PREFIX: &str = "{\"Command\":\"HebnixChatTest\",\"Data\":";
const CHAT: &str = "GFxData_Chat_TA";
/// Markers the patch-time Chat Test left; the live Game Mod flag replaced them.
const ENABLED: &str = "ChatTest.enabled";
const POPUPS_ENABLED: &str = "ChatTest.popups";
const POPUP_NAME: &str = "HebnixPopup";
const NOTICE_NAME: &str = "HebnixNotice";
const POPUP_PREFIX: &str = "{\"Command\":\"HebnixPopup\",\"Data\":";
const NOTICE_PREFIX: &str = "{\"Command\":\"HebnixNotice\",\"Data\":";
const END: &[u8] = &[0x04, 0x0b, 0x4c];
const LIVE_FLAG: &str = "mods.chat-test";
/// Notices with 1–4 plugin buttons are HebnixNotice1..4. They open as the
/// Info modal, whose click handler writes "id|index" to CLICK_FILE.
const BUTTONS_PREFIX: &str = "{\"Command\":\"HebnixNotice1\",\"Data\":";
const MAX_BUTTONS: usize = 4;
/// `HebnixBallPredict` {Time} answers with a "BallPrediction" event. PredictPosition
/// writes a BallPredictionInfo through an out argument, and the game only has function
/// locals of that type. PredictFirstPlayerToBall has one and does nothing when nobody
/// is aerial, so the command calls it on the camera's default object and a hook at
/// its end does the prediction.
const PREDICT: &str = "HebnixBallPredict";
const PREDICT_PREFIX: &str = "{\"Command\":\"HebnixBallPredict\",\"Data\":";
const PREDICT_FUNCTION: &str = "CameraState_ReplayAutoCam_TA.PredictFirstPlayerToBall";
const PREDICT_CAMERA: &str = "CameraState_ReplayAutoCam_TA";
const PREDICT_DEFAULT: &str = "TAGame.Default__CameraState_ReplayAutoCam_TA";
const PREDICT_INFO: &str = "_Types_TA.BallPredictionInfo";
/// The requested seconds, handed to the hook through the saved values.
const PREDICT_TIME: &str = "HbxBallPredict.time";
/// `HebnixBallPath` {Time} answers with one "BallPath" event holding every point the
/// game predicts up to then. PredictPosition keeps them in Ball_TA.PredictedPositions,
/// one per PredictionTimestep, so the hook calls it once and reads them out.
const PATH: &str = "HebnixBallPath";
const PATH_PREFIX: &str = "{\"Command\":\"HebnixBallPath\",\"Data\":";
const PATH_TIME: &str = "HbxBallPath.time";
/// `HebnixBallShow` {Time, R, G, B, Marks} draws the path every frame from the HUD,
/// in the game's own frame. An empty Time turns it off.
const SHOW: &str = "HebnixBallShow";
const SHOW_PREFIX: &str = "{\"Command\":\"HebnixBallShow\",\"Data\":";
const SHOW_KEYS: [(&str, &str); 5] = [("Time", "HbxBallShow.time"), ("R", "HbxBallShow.r"), ("G", "HbxBallShow.g"), ("B", "HbxBallShow.b"), ("Marks", "HbxBallShow.marks")];
const DRAW_FUNCTION: &str = "HUDBase_TA.DrawHUD";
/// The bridge commands that only read or draw, so they answer whenever installed.
const OPEN_PREFIXES: [&str; 3] = [PREDICT_PREFIX, PATH_PREFIX, SHOW_PREFIX];
/// Player chat commands, by channel, and the chat box function each calls.
const SAY: [(&str, &str); 3] = [
    ("HebnixSayAll", "SendGlobalChatMessage"),
    ("HebnixSayTeam", "SendTeamChatMessage"),
    ("HebnixSayParty", "SendPartyChatMessage"),
];
/// The first bridge command; the live group has the bridge when it has this.
const QUEUE: &str = "HebnixQueue";
/// The marker of the Launch.log lines the first bridge logged its answers with.
const EVENT_MARKER: &str = "HBXEVT\t";
const CLICK_HANDLER: &str = "GFxModal_Info_TA.HandleButtonClicked";
const NOTICE_ID: &str = "HbxNotice.id";
/// The game resolves CLICK_PATH from its Documents folder, not the install.
const CLICK_FILE: &str = "HbxNoticeClick.txt";
const CLICK_PATH: &str = r"..\..\TAGame\HbxNoticeClick.txt";
/// Only the first live group's chat line had this label.
const OLD_LABEL: &[u8] = b"[HEBNIX] ";
/// The flag's saved-value key, a string only the live group has.
const LIVE_MARKER: &[u8] = b"HbxLive.mods.chat-test";

fn token(bytes: &[u8]) -> Script {
    Script::from_parts(bytes.to_vec(), 0)
}

fn class_call(upk: &UpkPackage, class: &str, body: Script, result: &str) -> Result<Script, String> {
    let mut out = Script::new();
    out.raw(&[0x5e, 0x12, 0, 0x20])
        .object(object(upk, class)?)
        .raw(&(body.mem_size() as u16).to_le_bytes())
        .object(object(upk, result)?)
        .raw(&[0])
        .append(&body);
    Ok(out)
}

#[derive(Clone, Copy)]
enum Format {
    NamedSender,
    PlainNotification,
    ColoredNotification,
    /// The notification line with just the message, no "[HEBNIX] " label.
    Bare,
}

/// The chat line: `GFxData_Chat_TA(store.GetObject(..)).OnChatMessage(..)` with the message's text.
fn chat_body(upk: &UpkPackage, format: Format) -> Result<Script, String> {
    let text = data_string(upk, match format {
        Format::ColoredNotification => "FormattedText",
        _ => "Text",
    })?;
    let controller = field(upk, 0x01, "MatchStatsExporter_TA.PrimaryPC")?;
    let pri = context(
        upk,
        controller,
        field(upk, 0x01, "Engine.Controller.PlayerReplicationInfo")?,
        Some("Engine.Controller.PlayerReplicationInfo"),
    )?;
    let sender = context(
        upk,
        pri,
        field(upk, 0x01, "Engine.PlayerReplicationInfo.UniqueId")?,
        Some("Engine.PlayerReplicationInfo.UniqueId"),
    )?;
    let chat = chat_object(upk)?;
    // A named HUD sender always gets a colon. Use the notification format
    // with the prefix included in the text to display the exact label.
    let (team, name, message) = match format {
        Format::NamedSender => (token(&[0x25]), string("[HEBNIX]"), text),
        Format::PlainNotification => (
            token(&[0x1d, 0xff, 0xff, 0xff, 0xff]),
            string(""),
            native(0xf8, &[string("[HEBNIX] "), text]),
        ),
        Format::ColoredNotification | Format::Bare => (
            token(&[0x1d, 0xff, 0xff, 0xff, 0xff]),
            string(""),
            text,
        ),
    };
    let flash = call(
        upk,
        "GFxData_Chat_TA.OnChatMessage",
        &[
            team,
            name,
            message,
            token(&[0x24, 0]),
            token(&[0x28]),
            sender,
            token(&[0x24, 0]),
            string(""),
        ],
    )?;
    context(upk, chat, flash, None)
}

/// The chat block on its own, as Chat Test wrote it before the popups.
#[cfg(test)]
fn block(upk: &UpkPackage, base: usize, format: Format) -> Result<Script, String> {
    message_block(upk, base, PREFIX, chat_body(upk, format)?, None)
}

/// `Left(CommandJson, Len(prefix)) == prefix`
fn starts_with(upk: &UpkPackage, prefix: &str) -> Result<Script, String> {
    let command = field(upk, 0x46, &format!("{COMMAND}.CommandJson"))?;
    let left = native(0x80, &[command, token(&[0x24, prefix.len() as u8])]);
    let mut condition = Script::new();
    condition.raw(&[0xbf]).append(&left).append(&string(prefix)).raw(&[0x16]);
    Ok(condition)
}

/// `JsonObject.DecodeJson(CommandJson).GetObject("Data").GetStringValue(key)`
fn data_string(upk: &UpkPackage, key: &str) -> Result<Script, String> {
    data_value(upk, "GetStringValue", key)
}

/// `JsonObject.DecodeJson(CommandJson).GetObject("Data").<getter>(key)`
fn data_value(upk: &UpkPackage, getter: &str, key: &str) -> Result<Script, String> {
    let command = field(upk, 0x46, &format!("{COMMAND}.CommandJson"))?;
    let json = class_call(
        upk,
        "Engine.JsonObject",
        call(upk, "Engine.JsonObject.DecodeJson", &[command])?,
        "Engine.JsonObject.DecodeJson.ReturnValue",
    )?;
    let data = context(
        upk,
        json,
        call(upk, "Engine.JsonObject.GetObject", &[string("Data")])?,
        Some("Engine.JsonObject.GetObject.ReturnValue"),
    )?;
    context(
        upk,
        data,
        call(upk, &format!("Engine.JsonObject.{getter}"), &[string(key)])?,
        Some(&format!("Engine.JsonObject.{getter}.ReturnValue")),
    )
}

fn local_player(upk: &UpkPackage) -> Result<Script, String> {
    context(
        upk,
        field(upk, 0x01, "MatchStatsExporter_TA.PrimaryPC")?,
        call(upk, "PlayerControllerBase_TA.GetLocalPlayer", &[])?,
        Some("PlayerControllerBase_TA.GetLocalPlayer.ReturnValue"),
    )
}

/// The social/challenge popup in the corner, as ChallengeManager_TA.TriggerPopupNotification makes it:
/// `OnlinePlayer_TA(LocalPlayer.OnlinePlayer).GetNotificationManager().PopUpOnlyNotification().SetTitle(..).SetBody(..)`
fn popup_body(upk: &UpkPackage) -> Result<Script, String> {
    let online = context(
        upk,
        local_player(upk)?,
        field(upk, 0x01, "ProjectX.LocalPlayer_X.OnlinePlayer")?,
        Some("ProjectX.LocalPlayer_X.OnlinePlayer"),
    )?;
    let mut player = field(upk, 0x2e, "OnlinePlayer_TA")?;
    player.append(&online);
    let manager = context(
        upk,
        player,
        call(upk, "OnlinePlayer_TA.GetNotificationManager", &[])?,
        Some("OnlinePlayer_TA.GetNotificationManager.ReturnValue"),
    )?;
    let notification = context(
        upk,
        manager,
        call(upk, "NotificationManager_TA.PopUpOnlyNotification", &[native_nothing()])?,
        Some("NotificationManager_TA.PopUpOnlyNotification.ReturnValue"),
    )?;
    let titled = context(
        upk,
        notification,
        call(upk, "Notification_TA.SetTitle", &[data_string(upk, "Title")?])?,
        Some("Notification_TA.SetTitle.ReturnValue"),
    )?;
    context(
        upk,
        titled,
        call(upk, "Notification_TA.SetBody", &[data_string(upk, "Body")?])?,
        Some("Notification_TA.SetBody.ReturnValue"),
    )
}

/// The centred notice, as the workshop maps' SeqAct_DisplayMessage_TA makes it:
/// `GFxShell_TA.GetShell(LocalPlayer).CreateModal().SetTitle(..).SetBody(..).AddButton()`.
/// The one button is the game's own OK, so the notice always closes.
fn notice_body(upk: &UpkPackage) -> Result<Script, String> {
    let modal = context(
        upk,
        call(upk, "GFxShell_TA.GetShell", &[local_player(upk)?])?,
        call(upk, "GFxShell_TA.CreateModal", &[native_nothing()])?,
        Some("GFxShell_TA.CreateModal.ReturnValue"),
    )?;
    let titled = context(
        upk,
        modal,
        call(upk, "ProjectX.GFxModal_X.SetTitle", &[data_string(upk, "Title")?])?,
        Some("ProjectX.GFxModal_X.SetTitle.ReturnValue"),
    )?;
    let bodied = context(
        upk,
        titled,
        call(upk, "ProjectX.GFxModal_X.SetBody", &[data_string(upk, "Body")?])?,
        Some("ProjectX.GFxModal_X.SetBody.ReturnValue"),
    )?;
    context(
        upk,
        bodied,
        call(upk, "ProjectX.GFxModal_X.AddButton", &[native_nothing(), native_nothing()])?,
        Some("ProjectX.GFxModal_X.AddButton.ReturnValue"),
    )
}

/// A notice with `count` plugin buttons, opened as the Info modal so its click
/// handler (see `click_hook`) can report the button:
/// `HbxNotice.id = Id; GetShell(..).CreateModal(class'GFxModal_Info_TA').SetTitle(..).SetBody(..).AddButton(B0)..`
fn buttons_body(upk: &UpkPackage, count: usize) -> Result<Script, String> {
    let mut modal = context(
        upk,
        call(upk, "GFxShell_TA.GetShell", &[local_player(upk)?])?,
        call(upk, "GFxShell_TA.CreateModal", &[field(upk, 0x20, "GFxModal_Info_TA")?])?,
        Some("GFxShell_TA.CreateModal.ReturnValue"),
    )?;
    for (function, key) in [("SetTitle", "Title"), ("SetBody", "Body")] {
        modal = context(
            upk,
            modal,
            call(upk, &format!("ProjectX.GFxModal_X.{function}"), &[data_string(upk, key)?])?,
            Some(&format!("ProjectX.GFxModal_X.{function}.ReturnValue")),
        )?;
    }
    for button in 0..count {
        modal = context(
            upk,
            modal,
            call(upk, "ProjectX.GFxModal_X.AddButton", &[data_string(upk, &format!("B{button}"))?, native_nothing()])?,
            Some("ProjectX.GFxModal_X.AddButton.ReturnValue"),
        )?;
    }
    let mut body = super::live_cosmetics::save_value(upk, NOTICE_ID, data_string(upk, "Id")?)?;
    body.append(&modal);
    Ok(body)
}

/// `if (CommandJson starts with prefix && gate) { body; return; }`, its jumps counted from the function start.
/// Without a gate it's the layout the blocks had before Chat Test joined the live patch.
fn message_block(upk: &UpkPackage, base: usize, prefix: &str, mut body: Script, gate: Option<Script>) -> Result<Script, String> {
    let condition = starts_with(upk, prefix)?;
    body.raw(&[0x04, 0x0b]);
    let gate_size = gate.as_ref().map_or(0, |gate| 3 + gate.mem_size());
    let end = base + 3 + condition.mem_size() + gate_size + body.mem_size();
    let mut out = jump(end, &condition)?;
    if let Some(gate) = gate {
        out.append(&jump(end, &gate)?);
    }
    out.append(&body);
    Ok(out)
}

/// The popup block then the notice block, ungated, as 2.4.0 wrote them. Kept so they come off.
fn popups_block(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    let mut out = message_block(upk, base, POPUP_PREFIX, popup_body(upk)?, None)?;
    let notice = message_block(upk, base + out.mem_size(), NOTICE_PREFIX, notice_body(upk)?, None)?;
    out.append(&notice);
    Ok(out)
}

/// `GFxData_Chat_TA(store.GetObject(class'GFxData_Chat_TA'))`
fn chat_object(upk: &UpkPackage) -> Result<Script, String> {
    data_object(upk, CHAT)
}

/// `<class>(store.GetObject(class'<class>'))`
fn data_object(upk: &UpkPackage, class: &str) -> Result<Script, String> {
    let get = context(
        upk,
        store(upk)?,
        call(
            upk,
            "ProjectX.GFxDataStore_X.GetObject",
            &[field(upk, 0x20, class)?, token(&[0x48])],
        )?,
        Some("ProjectX.GFxDataStore_X.GetObject.ReturnValue"),
    )?;
    let mut object = field(upk, 0x2e, class)?;
    object.append(&get);
    Ok(object)
}

/// `<class>(store.CreateObject(class'<class>'))`, as the game's own menus get
/// Matchmaking and Party: GetObject is None until a menu has made the row.
fn created_object(upk: &UpkPackage, class: &str) -> Result<Script, String> {
    let get = context(
        upk,
        store(upk)?,
        call(upk, CREATE_OBJECT, &[field(upk, 0x20, class)?, native_nothing(), native_nothing()])?,
        Some("ProjectX.GFxDataStore_X.CreateObject.ReturnValue"),
    )?;
    let mut object = field(upk, 0x2e, class)?;
    object.append(&get);
    Ok(object)
}

/// `LogInternal("HBXEVT" $ Tab $ name $ Tab $ field ..)`, how the first bridge
/// answered. Launch.log is written in bursts, so answers came minutes late.
fn event_log(name: &str, fields: Vec<Script>) -> Script {
    let mut line = string(&format!("{EVENT_MARKER}{name}"));
    for value in fields {
        line = native(0xf8, &[native(0xf8, &[line, string("\t")]), value]);
    }
    native(0xe7, &[line, token(&[0x48]), token(&[0x48])])
}

/// `a $ b $ ..`
fn concat(parts: Vec<Script>) -> Script {
    let mut parts = parts.into_iter();
    let first = parts.next().unwrap_or_else(|| string(""));
    parts.fold(first, |line, part| native(0xf8, &[line, part]))
}

/// `"` $ value with `\` and `"` escaped $ `"`, a JSON string. 0xc9: Repl, its
/// optional case flag left out, as GFxData_UserSetting_TA.SetListValue calls it.
pub(crate) fn json_string(value: Script) -> Script {
    let repl = |text: Script, from: &str, to: &str| native(0xc9, &[text, string(from), string(to), token(&[0x48])]);
    concat(vec![string("\""), repl(repl(value, "\\", "\\\\"), "\"", "\\\""), string("\"")])
}

/// `{"Event":"<name>","Data":{<data>}}`, a Stats API event. `data` is the
/// object's inside, already JSON.
pub(crate) fn stats_event(name: &str, data: Vec<Script>) -> Script {
    let mut parts = vec![string(&format!("{{\"Event\":\"{name}\",\"Data\":{{"))];
    parts.extend(data);
    parts.push(string("}}"));
    concat(parts)
}

/// `CommandJson = json; SendDataToSockets(CommandJson)` from inside the exporter:
/// the game's own way to send a Stats API event, so plugins get it at once.
/// SendDataToSockets takes a `const out string`, which the VM reads through the
/// address of the last variable it read, so it must be given a variable, as the
/// game's BroadcastEvent does. A concatenation crashed the game. Nothing reads
/// CommandJson after the block that answers it.
fn send_event(upk: &UpkPackage, json: Script, bridge: Bridge) -> Result<Script, String> {
    if bridge == Bridge::BareSend {
        return call(upk, SEND, &[json]);
    }
    let command = field(upk, 0x46, &format!("{COMMAND}.CommandJson"))?;
    let mut s = Script::new();
    s.raw(&[0x0f]).append(&command).append(&json);
    s.append(&call(upk, SEND, &[command])?);
    Ok(s)
}

/// The Stats API exporter, from any class:
/// `MatchStatsExporter_TA(FindObject("Transient.MatchStatsExporter_TA_0", class'MatchStatsExporter_TA'))`.
/// shortcut: assumes the game's only exporter is _0, as every Launch.log shows; find it another way if a build makes more
pub(crate) fn exporter(upk: &UpkPackage) -> Result<Script, String> {
    let find = call(upk, "Core.Object.FindObject", &[string("Transient.MatchStatsExporter_TA_0"), field(upk, 0x20, EXPORTER)?])?;
    let mut out = field(upk, 0x2e, EXPORTER)?;
    out.append(&find);
    Ok(out)
}

/// `exporter.CrossbarHitEventName = json; exporter.SendDataToSockets(exporter.CrossbarHitEventName);
/// exporter.CrossbarHitEventName = "CrossbarHit"`, for hooks outside the exporter. The send needs
/// a variable (see `send_event`) and these hooks have no string of their own, so the JSON
/// borrows an event name the exporter only reads when the crossbar is hit, and its default
/// goes back straight after. Script runs on one thread, so nothing sees it in between.
pub(crate) fn send_event_from(upk: &UpkPackage, json: Script) -> Result<Script, String> {
    let scratch = || context(upk, exporter(upk)?, field(upk, 0x01, SCRATCH)?, Some(SCRATCH));
    let mut s = Script::new();
    s.raw(&[0x0f]).append(&scratch()?).append(&json);
    s.append(&context(upk, exporter(upk)?, call(upk, SEND, &[scratch()?])?, None)?);
    s.raw(&[0x0f]).append(&scratch()?).append(&string("CrossbarHit"));
    Ok(s)
}

/// `cond ? yes : no`, its sizes relative, so it needs no jump target.
fn choice(condition: Script, yes: Script, no: Script) -> Result<Script, String> {
    let size = |s: &Script| u16::try_from(s.mem_size()).map_err(|_| "Conditional overflow".to_string());
    let mut out = token(&[0x45]);
    out.append(&condition).raw(&size(&yes)?.to_le_bytes()).append(&yes).raw(&size(&no)?.to_le_bytes()).append(&no);
    Ok(out)
}

/// A property read on `target`, as `target.property`. Not for bools: the game
/// reads those through a context form we haven't matched.
fn read(upk: &UpkPackage, target: Script, property: &str) -> Result<Script, String> {
    context(upk, target, field(upk, 0x01, property)?, Some(property))
}

/// `<object>.<function>(args)` on a data object, its return value discarded.
/// With `create` the object comes from CreateObject (see `created_object`).
fn data_call(upk: &UpkPackage, class: &str, function: &str, args: &[Script], returns: bool, create: bool) -> Result<Script, String> {
    let path = format!("{class}.{function}");
    let property = returns.then(|| format!("{path}.ReturnValue"));
    let target = if create { created_object(upk, class)? } else { data_object(upk, class)? };
    context(upk, target, call(upk, &path, args)?, property.as_deref())
}

/// Which plugin bridge a live group has, oldest first. Old ones are kept so they come off.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bridge {
    /// Matchmaking and Party read with GetObject, answers in Launch.log.
    Log,
    /// CreateObject, answers sent with SendDataToSockets(<concatenation>), which crashed the game.
    BareSend,
    /// CreateObject, answers sent from CommandJson, no ball prediction.
    Answers,
    /// Answers, and HebnixBallPredict.
    Current,
}

/// The bytes only the current bridge has: `CreateObject(class'GFxData_Matchmaking_TA'`
/// and the `CommandJson = ` its answers start with.
fn bridge_markers(upk: &UpkPackage) -> Result<[Vec<u8>; 2], String> {
    let mut create = field(upk, 0x1c, CREATE_OBJECT)?;
    create.append(&field(upk, 0x20, MATCHMAKING)?);
    let mut answer = token(&[0x0f]);
    answer.append(&field(upk, 0x46, &format!("{COMMAND}.CommandJson"))?);
    Ok([create.bytes().to_vec(), answer.bytes().to_vec()])
}

const EXPORTER: &str = "MatchStatsExporter_TA";
const SEND: &str = "MatchStatsExporter_TA.SendDataToSockets";
/// Holds the JSON for `send_event_from`; its default is "CrossbarHit".
const SCRATCH: &str = "MatchStatsExporter_TA.CrossbarHitEventName";
const MATCHMAKING: &str = "GFxData_Matchmaking_TA";
const CREATE_OBJECT: &str = "ProjectX.GFxDataStore_X.CreateObject";
const PARTY: &str = "GFxData_Party_TA";
const SETTINGS: &str = "GFxData_Settings_TA";
const MEMBER: &str = "GFxData_Party_TA.GFxPartyMember";
/// The most members the party list reports.
const PARTY_SIZE: i32 = 4;

/// `Settings.GetUserSetting(name(Data.Id))`
fn user_setting(upk: &UpkPackage) -> Result<Script, String> {
    let id = runtime_cast(0x60, data_string(upk, "Id")?);
    // never created from script: the Settings menu makes the row and loads it
    data_call(upk, SETTINGS, "GetUserSetting", &[id], true, false)
}

fn runtime_cast(op: u8, value: Script) -> Script {
    let mut out = token(&[0x38, op]);
    out.append(&value);
    out
}

/// The party's size and the first members' names: as a Stats API event
/// `{"count":N,"members":["..",..]}`, or the first bridge's log line.
fn party_list(upk: &UpkPackage, bridge: Bridge) -> Result<Script, String> {
    let current = bridge != Bridge::Log;
    let party = if current { created_object(upk, PARTY)? } else { data_object(upk, PARTY)? };
    let members = read(upk, party, "GFxData_Party_TA.Members")?;
    let mut length = token(&[0x57, 1]);
    length.append(&members);
    let mut fields = vec![runtime_cast(0x53, length.clone())];
    for index in 0..PARTY_SIZE {
        let int = || { let mut s = token(&[0x1d]); s.raw(&index.to_le_bytes()); s };
        // Members[index]
        let mut element = token(&[0x57, 0, 0]);
        element.append(&int()).append(&members);
        // Members[index].<name>, struct member reads as chat_export makes them
        let member = |name: &str| {
            let mut s = token(&[0x35]);
            s.object(object(upk, &format!("{MEMBER}.{name}"))?).object(object(upk, MEMBER)?).raw(&[0, 0]).append(&element);
            Ok::<_, String>(s)
        };
        // 0x97: int >
        let present = native(0x97, &[length.clone(), int()]);
        if current {
            let name = json_string(member("PlayerName")?);
            // members are a prefix of the list, so only the first one goes without a comma
            let entry = if index == 0 { name } else { concat(vec![string(","), name]) };
            fields.push(choice(present, entry, string(""))?);
        } else {
            fields.push(choice(present, member("PlayerName")?, string(""))?);
        }
    }
    if !current {
        return Ok(event_log("Party", fields));
    }
    let mut data = vec![string("\"count\":"), fields.remove(0), string(",\"members\":[")];
    data.extend(fields);
    data.push(string("]"));
    send_event(upk, stats_event("Party", data), bridge)
}

/// Plugin commands for matchmaking, the party and settings, by name. Ones that
/// answer send a Stats API event, or log a line in the first bridge.
fn bridge_blocks(upk: &UpkPackage, bridge: Bridge) -> Result<Vec<(&'static str, Script)>, String> {
    let create = bridge != Bridge::Log;
    let eta = runtime_cast(0x55, data_call(upk, MATCHMAKING, "GetEstimatedQueueTimeSeconds", &[], true, create)?);
    let id = data_string(upk, "Id")?;
    let value = read(upk, user_setting(upk)?, "GFxData_UserSetting_TA.Value")?;
    let (eta, setting) = if create {
        (send_event(upk, stats_event("QueueEta", vec![string("\"seconds\":"), eta]), bridge)?,
         send_event(upk, stats_event("Setting", vec![string("\"id\":"), json_string(id), string(",\"value\":"), json_string(value)]), bridge)?)
    } else {
        (event_log("QueueEta", vec![eta]), event_log("Setting", vec![id, value]))
    };
    let mut blocks = vec![
        (QUEUE, data_call(upk, MATCHMAKING, "StartMatchmaking", &[data_value(upk, "GetIntValue", "Id")?], true, create)?),
        ("HebnixQueueCancel", data_call(upk, MATCHMAKING, "CancelSearch", &[], false, create)?),
        ("HebnixQueueEta", eta),
        ("HebnixPartyCreate", data_call(upk, PARTY, "CreateParty", &[], false, create)?),
        ("HebnixPartyLeave", data_call(upk, PARTY, "LeaveParty", &[], false, create)?),
        ("HebnixPartyKick", data_call(upk, PARTY, "KickPlayer", &[data_value(upk, "GetIntValue", "Index")?], false, create)?),
        ("HebnixPartyJoin", data_call(upk, PARTY, "JoinFriend", &[data_value(upk, "GetIntValue", "Index")?], false, create)?),
        ("HebnixPartyList", party_list(upk, bridge)?),
        ("HebnixSettingSet", context(upk, user_setting(upk)?,
            call(upk, "GFxData_UserSetting_TA.SetValue", &[data_string(upk, "Value")?, native_nothing()])?, None)?),
        ("HebnixSettingGet", setting),
    ];
    if bridge == Bridge::Current {
        blocks.push((PREDICT, predict_command(upk)?));
        if with_path() {
            let mut path = super::live_cosmetics::save_value(upk, PATH_TIME, data_string(upk, "Time")?)?;
            path.append(&camera_call(upk, token(&[0x0b]))?);
            let mut show = Script::new();
            for (key, saved) in SHOW_KEYS {
                show.append(&super::live_cosmetics::save_value(upk, saved, data_string(upk, key)?)?);
            }
            blocks.push((PATH, path));
            blocks.push((SHOW, show));
        }
    }
    Ok(blocks)
}

/// `FindObject(path, class'<class>')` cast to the class.
fn found(upk: &UpkPackage, class: &str, path: &str) -> Result<Script, String> {
    let find = call(upk, "Core.Object.FindObject", &[string(path), field(upk, 0x20, class)?])?;
    let mut out = field(upk, 0x2e, class)?;
    out.append(&find);
    Ok(out)
}

/// Which shape the bridge builds: 0 is the seventh group, ball prediction only,
/// 1 the current one with the ball path.
static VARIANT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);
fn with_path() -> bool { VARIANT.load(std::sync::atomic::Ordering::SeqCst) > 0 }
fn as_variant<T>(variant: u8, build: impl FnOnce() -> T) -> T {
    let before = VARIANT.swap(variant, std::sync::atomic::Ordering::SeqCst);
    let out = build();
    VARIANT.store(before, std::sync::atomic::Ordering::SeqCst);
    out
}

/// `GameEvent_Soccar_TA(exporter.CurrentGameEvent).GameBalls`: its length and first ball.
fn game_ball(upk: &UpkPackage) -> Result<(Script, Script), String> {
    let exporter_event = read(upk, exporter(upk)?, "MatchStatsExporter_TA.CurrentGameEvent")?;
    let mut event = field(upk, 0x2e, "GameEvent_Soccar_TA")?;
    event.append(&exporter_event);
    let balls = read(upk, event, "GameEvent_Soccar_TA.GameBalls")?;
    let mut count = token(&[0x57, 1]);
    count.append(&balls);
    let mut first = token(&[0x57, 0, 0]);
    first.append(&token(&[0x1d, 0, 0, 0, 0])).append(&balls);
    let mut ball = field(upk, 0x2e, "Ball_TA")?;
    ball.append(&first);
    Ok((count, ball))
}

/// `HbxBallPredict.time = Data.Time; new CameraState_ReplayAutoCam_TA.PredictFirstPlayerToBall()`.
/// The default object doesn't run its script, so a fresh camera state makes the call.
fn predict_command(upk: &UpkPackage) -> Result<Script, String> {
    let mut body = super::live_cosmetics::save_value(upk, PREDICT_TIME, data_string(upk, "Time")?)?;
    body.append(&camera_call(upk, token(&[0x0b]))?);
    Ok(body)
}

/// `new(outer) CameraState_ReplayAutoCam_TA.PredictFirstPlayerToBall()`, which runs the hook.
fn camera_call(upk: &UpkPackage, outer: Script) -> Result<Script, String> {
    let result = format!("{PREDICT_FUNCTION}.ReturnValue");
    let property = upk.find_object(&result).filter(|i| *i > 0).map(|_| result.as_str());
    let mut camera = field(upk, 0x2e, PREDICT_CAMERA)?;
    camera.append(&token(&[0x11])).append(&outer).append(&token(&[0x0b, 0x0b])).append(&field(upk, 0x20, PREDICT_CAMERA)?).append(&token(&[0x0b]));
    context(upk, camera, call(upk, PREDICT_FUNCTION, &[])?, property)
}

/// Bytecode with jumps to labels, their targets counted from the function start.
struct Asm {
    out: Script,
    base: usize,
    labels: Vec<Option<usize>>,
    fixups: Vec<(usize, usize)>,
}

impl Asm {
    fn new(base: usize) -> Self {
        Self { out: Script::new(), base, labels: Vec::new(), fixups: Vec::new() }
    }
    fn label(&mut self) -> usize {
        self.labels.push(None);
        self.labels.len() - 1
    }
    fn here(&mut self, label: usize) {
        self.labels[label] = Some(self.base + self.out.mem_size());
    }
    fn add(&mut self, code: &Script) {
        self.out.append(code);
    }
    fn target(&mut self, label: usize) {
        self.fixups.push((self.out.len(), label));
        self.out.raw(&[0, 0]);
    }
    fn jump(&mut self, label: usize) {
        self.out.raw(&[0x06]);
        self.target(label);
    }
    fn jump_unless(&mut self, label: usize, condition: &Script) {
        self.out.raw(&[0x07]);
        self.target(label);
        self.out.append(condition);
    }
    fn finish(mut self) -> Result<Script, String> {
        for (at, label) in self.fixups {
            let target = self.labels[label].ok_or("Unplaced label")?;
            self.out.set_word(at, u16::try_from(target).map_err(|_| "Jump past the script limit".to_string())?);
        }
        Ok(self.out)
    }
}

fn float(value: f32) -> Script {
    let mut s = token(&[0x1e]);
    s.raw(&value.to_le_bytes());
    s
}

fn assign(target: Script, value: Script) -> Script {
    let mut s = token(&[0x0f]);
    s.append(&target).append(&value);
    s
}

/// `owner.<name>` of a struct value, as `Struct.Member` paths name them.
fn member(upk: &UpkPackage, owner: Script, structure: &str, name: &str) -> Result<Script, String> {
    let mut s = token(&[0x35]);
    s.object(object(upk, &format!("{structure}.{name}"))?).object(object(upk, structure)?).raw(&[0, 0]).append(&owner);
    Ok(s)
}

/// What the path and draw sections share, all on the hooked camera state.
struct PathParts {
    seconds: Script,
    info: Script,
    /// float locals the loops count with
    index: Script,
    step: Script,
    ball: Script,
    positions: Script,
}

impl PathParts {
    fn new(upk: &UpkPackage) -> Result<Self, String> {
        let local = |name: &str| field(upk, 0x2b, &format!("{PREDICT_FUNCTION}.{name}"));
        let ball = field(upk, 0x01, &format!("{PREDICT_CAMERA}.Ball"))?;
        Ok(Self {
            seconds: local("TimeToBall")?,
            info: local("BallPrediction")?,
            index: local("ClosestTimeToBall")?,
            step: local("PredictedDot")?,
            positions: read(upk, ball.clone(), "Ball_TA.PredictedPositions")?,
            ball,
        })
    }
    /// `int(i) < Ball.PredictedPositions.Length`
    fn more(&self) -> Script {
        let mut length = token(&[0x57, 1]);
        length.append(&self.positions);
        native(0x96, &[runtime_cast(0x44, self.index.clone()), length])
    }
    /// `Ball.PredictedPositions[int(i + offset)].<name>`
    fn point(&self, upk: &UpkPackage, offset: f32, name: &str) -> Result<Script, String> {
        let at = if offset == 0.0 { self.index.clone() } else { native(0xae, &[self.index.clone(), float(offset)]) };
        let mut element = token(&[0x57, 0, 0]);
        element.append(&runtime_cast(0x44, at)).append(&self.positions);
        member(upk, element, "Ball_TA.PredictedPosition", name)
    }
    /// The guards, `Ball = GameBalls[0]`, then `Ball.PredictPosition(seconds, info)`.
    fn predict(&self, upk: &UpkPackage, asm: &mut Asm, skip: usize) -> Result<(), String> {
        let (count, first) = game_ball(upk)?;
        asm.jump_unless(skip, &native(0x97, &[count, token(&[0x1d, 0, 0, 0, 0])]));
        asm.add(&assign(self.ball.clone(), first));
        asm.jump_unless(skip, &native(0xce, &[self.ball.clone(), token(&[0x2a])]));
        asm.add(&context(upk, self.ball.clone(), call(upk, "Ball_TA.PredictPosition", &[self.seconds.clone(), self.info.clone()])?, None)?);
        Ok(())
    }
}

/// When HbxBallPath.time is set, send
/// `{"Event":"BallPath","Data":{"step":0.05,"points":[[x,y,z,vx,vy,vz],..]}}`.
/// The JSON grows in the exporter's scratch string (see `send_event_from`).
fn path_section(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    let parts = PathParts::new(upk)?;
    let requested = super::live_cosmetics::saved_value(upk, PATH_TIME)?;
    let scratch = || context(upk, exporter(upk)?, field(upk, 0x01, SCRATCH)?, Some(SCRATCH));
    let mut asm = Asm::new(base);
    let (skip, top, done) = (asm.label(), asm.label(), asm.label());
    asm.jump_unless(skip, &native(0xc0, &[requested.clone(), string("")]));
    asm.add(&assign(parts.seconds.clone(), runtime_cast(0x4c, requested)));
    asm.add(&super::live_cosmetics::save_value(upk, PATH_TIME, string(""))?);
    parts.predict(upk, &mut asm, skip)?;
    let timestep = runtime_cast(0x55, read(upk, parts.ball.clone(), "Ball_TA.PredictionTimestep")?);
    asm.add(&assign(scratch()?, concat(vec![string("{\"Event\":\"BallPath\",\"Data\":{\"step\":"), timestep, string(",\"points\":[")])));
    asm.add(&assign(parts.index.clone(), float(0.0)));
    asm.here(top);
    asm.jump_unless(done, &parts.more());
    // the HUD's path can have predicted further into the same array: stop at the seconds asked for
    let timestep = read(upk, parts.ball.clone(), "Ball_TA.PredictionTimestep")?;
    let wanted = native(0xaf, &[native(0xac, &[parts.seconds.clone(), timestep]), float(0.5)]);
    asm.jump_unless(done, &native(0xb0, &[parts.index.clone(), wanted]));
    let mut row = vec![scratch()?, choice(native(0xb1, &[parts.index.clone(), float(0.5)]), string(","), string(""))?, string("[")];
    for (n, (name, axis)) in [("Location", "X"), ("Location", "Y"), ("Location", "Z"), ("Velocity", "X"), ("Velocity", "Y"), ("Velocity", "Z")].into_iter().enumerate() {
        if n > 0 {
            row.push(string(","));
        }
        row.push(runtime_cast(0x55, member(upk, parts.point(upk, 0.0, name)?, "Core.Object.Vector", axis)?));
    }
    row.push(string("]"));
    asm.add(&assign(scratch()?, concat(row)));
    asm.add(&native(0xb8, &[parts.index.clone(), float(1.0)]));
    asm.jump(top);
    asm.here(done);
    asm.add(&assign(scratch()?, concat(vec![scratch()?, string("]}}")])));
    asm.add(&context(upk, exporter(upk)?, call(upk, SEND, &[scratch()?])?, None)?);
    asm.add(&assign(scratch()?, string("CrossbarHit")));
    asm.here(skip);
    asm.finish()
}

/// When the HUD made this camera state (`new(HUD)` from DrawHUD), draw the path on the
/// HUD's canvas: 3px dots, 8 from each predicted point to the next, as TAGame imports
/// no Canvas line function. The path turns red when it ends in a goal, and with Marks
/// a box shows each bounce.
fn draw_section(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    const DOTS: f32 = 8.0;
    let parts = PathParts::new(upk)?;
    let saved = |key: &str| super::live_cosmetics::saved_value(upk, SHOW_KEYS.iter().find(|(k, _)| *k == key).map_or("", |(_, saved)| *saved));
    let mut hud = field(upk, 0x2e, "Engine.HUD")?;
    hud.append(&field(upk, 0x01, "Core.Object.Outer")?);
    let canvas = read(upk, hud.clone(), "Engine.HUD.Canvas")?;
    let on_canvas = |function: &str, args: &[Script]| context(upk, canvas.clone(), call(upk, &format!("Engine.Canvas.{function}"), args)?, None);
    let project = |at: Script| context(upk, canvas.clone(), call(upk, "Engine.Canvas.Project", &[at])?, Some("Engine.Canvas.Project.ReturnValue"));
    let byte = |value: u8| token(&[0x24, value]);
    let vector = |name: &str| field(upk, 0x01, &format!("{PREDICT_CAMERA}.{name}"));
    // the projected point, the one before it, and a dot between them
    let (here, last, dot) = (vector("LastFocusLocation")?, vector("LastDesiredLocation")?, vector("BallFloorLocation")?);
    let axis = |v: &Script, a: &str| member(upk, v.clone(), "Core.Object.Vector", a);
    let location = || parts.point(upk, 0.0, "Location");
    let mut asm = Asm::new(base);
    let skip = asm.label();
    asm.jump_unless(skip, &native(0xce, &[hud, token(&[0x2a])]));
    asm.add(&assign(parts.seconds.clone(), runtime_cast(0x4c, saved("Time")?)));
    parts.predict(upk, &mut asm, skip)?;
    asm.add(&on_canvas("SetDrawColor", &[runtime_cast(0x49, saved("R")?), runtime_cast(0x49, saved("G")?), runtime_cast(0x49, saved("B")?), byte(255)])?);
    let red = on_canvas("SetDrawColor", &[byte(255), byte(40), byte(40), byte(255)])?;
    // in a goal: |Y| past the goal line by the ball's radius, |X| inside the posts
    let (top, done, next) = (asm.label(), asm.label(), asm.label());
    asm.add(&assign(parts.index.clone(), float(0.0)));
    asm.here(top);
    asm.jump_unless(done, &parts.more());
    asm.jump_unless(next, &native(0xb1, &[native(0xba, &[axis(&location()?, "Y")?]), float(5213.0)]));
    asm.jump_unless(next, &native(0xb0, &[native(0xba, &[axis(&location()?, "X")?]), float(893.0)]));
    asm.add(&red);
    asm.here(next);
    asm.add(&native(0xb8, &[parts.index.clone(), float(1.0)]));
    asm.jump(top);
    asm.here(done);
    // the line: each point projected, dots from the last one while both are in front
    let (top, done, next, dots) = (asm.label(), asm.label(), asm.label(), asm.label());
    asm.add(&assign(parts.index.clone(), float(0.0)));
    asm.here(top);
    asm.jump_unless(done, &parts.more());
    asm.add(&assign(here.clone(), project(location()?)?));
    asm.jump_unless(next, &native(0xb1, &[parts.index.clone(), float(0.5)]));
    asm.jump_unless(next, &native(0xb1, &[axis(&here, "Z")?, float(0.0)]));
    asm.jump_unless(next, &native(0xb1, &[axis(&last, "Z")?, float(0.0)]));
    asm.add(&assign(parts.step.clone(), float(0.0)));
    asm.here(dots);
    asm.jump_unless(next, &native(0xb0, &[parts.step.clone(), float(DOTS)]));
    // last + (here - last) * (step / DOTS)
    let between = native(0xd7, &[last.clone(), native(0xd4, &[native(0xd8, &[here.clone(), last.clone()]), native(0xac, &[parts.step.clone(), float(DOTS)])])]);
    asm.add(&assign(dot.clone(), between));
    asm.add(&on_canvas("SetPos", &[native(0xaf, &[axis(&dot, "X")?, float(1.5)]), native(0xaf, &[axis(&dot, "Y")?, float(1.5)]), native_nothing()])?);
    asm.add(&on_canvas("DrawRect", &[float(3.0), float(3.0), native_nothing()])?);
    asm.add(&native(0xb8, &[parts.step.clone(), float(1.0)]));
    asm.jump(dots);
    asm.here(next);
    asm.add(&assign(last.clone(), here.clone()));
    asm.add(&native(0xb8, &[parts.index.clone(), float(1.0)]));
    asm.jump(top);
    asm.here(done);
    // bounces: the velocity turns by more than gravity turns it in one step
    asm.jump_unless(skip, &native(0xcc, &[saved("Marks")?, string("1")]));
    asm.add(&red);
    let (top, next) = (asm.label(), asm.label());
    asm.add(&assign(parts.index.clone(), float(1.0)));
    asm.here(top);
    asm.jump_unless(skip, &parts.more());
    let turn = native(0xd8, &[parts.point(upk, 0.0, "Velocity")?, parts.point(upk, -1.0, "Velocity")?]);
    asm.jump_unless(next, &native(0xb1, &[native(0xe1, &[turn]), float(150.0)]));
    asm.add(&assign(here.clone(), project(location()?)?));
    asm.jump_unless(next, &native(0xb1, &[axis(&here, "Z")?, float(0.0)]));
    asm.add(&on_canvas("SetPos", &[native(0xaf, &[axis(&here, "X")?, float(5.0)]), native(0xaf, &[axis(&here, "Y")?, float(5.0)]), native_nothing()])?);
    asm.add(&on_canvas("DrawRect", &[float(10.0), float(10.0), native_nothing()])?);
    asm.here(next);
    asm.add(&native(0xb8, &[parts.index.clone(), float(1.0)]));
    asm.jump(top);
    asm.here(skip);
    asm.finish()
}

/// Appended to HUDBase_TA.DrawHUD: `if (HbxBallShow.time != "") new(self) CameraState.PredictFirstPlayerToBall();`
fn draw_hook(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    let mut asm = Asm::new(base);
    let skip = asm.label();
    asm.jump_unless(skip, &native(0xc0, &[super::live_cosmetics::saved_value(upk, SHOW_KEYS[0].1)?, string("")]));
    asm.add(&camera_call(upk, token(&[0x17]))?);
    asm.here(skip);
    asm.finish()
}

/// The end of PredictFirstPlayerToBall: when the command left a time, predict the
/// ball that far ahead into the function's own BallPredictionInfo and send it:
/// `{"Event":"BallPrediction","Data":{"time":..,"x":..,"y":..,"z":..,"vx":..,"vy":..,"vz":..}}`
fn predict_hook(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    let local = |name: &str| field(upk, 0x2b, &format!("{PREDICT_FUNCTION}.{name}"));
    let (seconds, info) = (local("TimeToBall")?, local("BallPrediction")?);
    let requested = super::live_cosmetics::saved_value(upk, PREDICT_TIME)?;
    let (count, ball) = game_ball(upk)?;
    // Location.X, Velocity.Z ... of the BallPredictionInfo
    let axis = |vector: &str, axis: &str| {
        let mut inner = token(&[0x35]);
        inner.object(object(upk, &format!("{PREDICT_INFO}.{vector}"))?).object(object(upk, PREDICT_INFO)?).raw(&[0, 0]).append(&info);
        let mut s = token(&[0x35]);
        s.object(object(upk, &format!("Core.Object.Vector.{axis}"))?).object(object(upk, "Core.Object.Vector")?).raw(&[0, 0]).append(&inner);
        Ok::<_, String>(runtime_cast(0x55, s))
    };
    let mut data = vec![string("\"time\":"), runtime_cast(0x55, seconds.clone())];
    for (key, vector, name) in [("x", "Location", "X"), ("y", "Location", "Y"), ("z", "Location", "Z"), ("vx", "Velocity", "X"), ("vy", "Velocity", "Y"), ("vz", "Velocity", "Z")] {
        data.push(string(&format!(",\"{key}\":")));
        data.push(axis(vector, name)?);
    }
    let predict = {
        let mut s = context(upk, ball.clone(), call(upk, "Ball_TA.PredictPosition", &[seconds.clone(), info.clone()])?, None)?;
        s.append(&send_event_from(upk, stats_event("BallPrediction", data))?);
        s
    };
    let have_ball = native(0xce, &[ball, token(&[0x2a])]);
    let have_balls = native(0x97, &[count, token(&[0x1d, 0, 0, 0, 0])]);
    let wanted = native(0xc0, &[requested.clone(), string("")]);
    let mut take = token(&[0x0f]);
    take.append(&seconds).append(&runtime_cast(0x4c, requested));
    take.append(&super::live_cosmetics::save_value(upk, PREDICT_TIME, string(""))?);
    // the three guards all end where the last body does
    let end = base + 3 + wanted.mem_size() + take.mem_size() + 3 + have_balls.mem_size() + 3 + have_ball.mem_size() + predict.mem_size();
    let mut out = jump(end, &wanted)?;
    out.append(&take).append(&jump(end, &have_balls)?).append(&jump(end, &have_ball)?).append(&predict);
    if with_path() {
        out.append(&path_section(upk, base + out.mem_size())?);
        out.append(&draw_section(upk, base + out.mem_size())?);
    }
    Ok(out)
}

/// Send a bridge command (see `bridge_blocks`) on the local StatsAPI connection.
pub(crate) fn send_bridge(socket: &WsStatsClient, name: &str, data: serde_json::Value) -> Result<(), String> {
    if !socket.connected() {
        return Err("Rocket League StatsAPI is disconnected.".into());
    }
    let command = WsCommand::with_data(name, data).map_err(|e| e.to_string())?;
    socket.send_command(command).map_err(|e| e.to_string())
}

/// Real chat from the player, as the chat box sends it:
/// `GFxData_Chat_TA(..).Send{Global,Team,Party}ChatMessage(Text, false)`.
fn say_body(upk: &UpkPackage, function: &str) -> Result<Script, String> {
    let send = call(upk, &format!("GFxData_Chat_TA.{function}"), &[data_string(upk, "Text")?, token(&[0x28])])?;
    context(upk, chat_object(upk)?, send, None)
}

/// The chat, popup, notice, button notice and player chat blocks, each behind
/// the live Game Mod flag, so Chat Functions turn on and off in a running game.
fn live_group(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    gated(upk, base, live_blocks(upk, true, Some(Bridge::Current))?)
}

/// The seventh live group and its hook: ball prediction, no ball path. Kept so they come off.
fn live_group_v7(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    as_variant(0, || live_blocks(upk, true, Some(Bridge::Current)).and_then(|blocks| gated(upk, base, blocks)))
}

fn predict_hook_v7(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    as_variant(0, || predict_hook(upk, base))
}

/// The sixth live group: the bridge without ball prediction. Kept so it comes off.
fn live_group_v6(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    gated(upk, base, live_blocks(upk, true, Some(Bridge::Answers))?)
}

/// The fifth live group: the bridge whose answers crashed the game. Kept so it comes off.
fn live_group_v5(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    gated(upk, base, live_blocks(upk, true, Some(Bridge::BareSend))?)
}

/// The fourth live group: the first bridge, which read Matchmaking and Party with
/// GetObject and answered in Launch.log. Kept so it comes off.
fn live_group_v4(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    gated(upk, base, live_blocks(upk, true, Some(Bridge::Log))?)
}

/// The third live group: no plugin bridge. Kept so it comes off.
fn live_group_v3(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    gated(upk, base, live_blocks(upk, true, None)?)
}

/// The second live group: no player chat. Kept so it comes off.
fn live_group_v2(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    gated(upk, base, live_blocks(upk, false, None)?)
}

/// `bridge`: none, or which bridge `bridge_blocks` builds.
fn live_blocks(upk: &UpkPackage, say: bool, bridge: Option<Bridge>) -> Result<Vec<(String, Script)>, String> {
    let mut blocks = vec![
        (PREFIX.to_owned(), chat_body(upk, Format::Bare)?),
        (POPUP_PREFIX.to_owned(), popup_body(upk)?),
        (NOTICE_PREFIX.to_owned(), notice_body(upk)?),
    ];
    for count in 1..=MAX_BUTTONS {
        blocks.push((format!("{{\"Command\":\"{NOTICE_NAME}{count}\",\"Data\":"), buttons_body(upk, count)?));
    }
    if say {
        for (name, function) in SAY {
            blocks.push((format!("{{\"Command\":\"{name}\",\"Data\":"), say_body(upk, function)?));
        }
    }
    if let Some(bridge) = bridge {
        for (name, body) in bridge_blocks(upk, bridge)? {
            blocks.push((format!("{{\"Command\":\"{name}\",\"Data\":"), body));
        }
    }
    Ok(blocks)
}

/// The first live group: "[HEBNIX] " chat label, no button notices. Kept so it comes off.
fn live_group_v1(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    gated(upk, base, vec![
        (PREFIX.to_owned(), chat_body(upk, Format::PlainNotification)?),
        (POPUP_PREFIX.to_owned(), popup_body(upk)?),
        (NOTICE_PREFIX.to_owned(), notice_body(upk)?),
    ])
}

fn gated(upk: &UpkPackage, base: usize, blocks: Vec<(String, Script)>) -> Result<Script, String> {
    let mut out = Script::new();
    for (prefix, body) in blocks {
        let prefix = prefix.as_str();
        // read-only, so it answers whenever installed instead of waiting on the flag
        let gate = if OPEN_PREFIXES.contains(&prefix) { None } else { Some(super::live_cosmetics::flag(upk, LIVE_FLAG)?) };
        let block = message_block(upk, base + out.mem_size(), prefix, body, gate)?;
        out.append(&block);
    }
    Ok(out)
}

pub(crate) fn popups_present(script: &Script) -> bool {
    script.bytes().windows(POPUP_PREFIX.len()).any(|part| part == POPUP_PREFIX.as_bytes())
}

pub(crate) fn live_present(script: &Script) -> bool {
    script.bytes().windows(LIVE_MARKER.len()).any(|part| part == LIVE_MARKER)
}

/// Take the block `build` makes out if it sits right before the function's end.
/// Ok(false) when it isn't there, nothing changed.
fn remove_at_tail(upk: &mut UpkPackage, build: fn(&UpkPackage, usize) -> Result<Script, String>) -> Result<bool, String> {
    let (_, mut script) = payload(upk)?;
    if !script.bytes().ends_with(END) {
        return Ok(false);
    }
    let probe = build(upk, 0)?;
    let (Some(start), Some(base)) = (
        script.len().checked_sub(END.len() + probe.len()),
        script.mem_size().checked_sub(END.len() + probe.mem_size()),
    ) else {
        return Ok(false);
    };
    let hook = build(upk, base)?;
    if script.bytes().get(start..start + hook.len()) != Some(hook.bytes()) {
        return Ok(false);
    }
    script.cut(start, hook.len(), hook.refs());
    replace_script(upk, COMMAND, &script)?;
    Ok(true)
}

pub(crate) fn remove_popups_at_tail(upk: &mut UpkPackage) -> Result<bool, String> {
    remove_at_tail(upk, popups_block)
}

pub(crate) fn remove_live_at_tail(upk: &mut UpkPackage) -> Result<bool, String> {
    Ok(remove_at_tail(upk, live_group)? || remove_at_tail(upk, live_group_v7)? || remove_at_tail(upk, live_group_v6)? || remove_at_tail(upk, live_group_v5)? || remove_at_tail(upk, live_group_v4)? || remove_at_tail(upk, live_group_v3)? || remove_at_tail(upk, live_group_v2)?
        || remove_at_tail(upk, live_group_v1)?)
}

fn function_script(upk: &UpkPackage, path: &str) -> Result<Script, String> {
    let index = upk.find_object(path).filter(|i| *i > 0).ok_or_else(|| format!("Missing {path}"))? as usize - 1;
    let export = &upk.exports[index];
    Script::of_function(&upk.image[export.serial_offset..export.serial_offset + export.serial_size])
}

fn click_script(upk: &UpkPackage) -> Result<Script, String> {
    function_script(upk, CLICK_HANDLER)
}

fn click_hook(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    super::live_cosmetics::notice_click(upk, base, NOTICE_ID, CLICK_PATH)
}

type Hook = fn(&UpkPackage, usize) -> Result<Script, String>;

/// The functions Chat Test hooks besides the exporter's, and what each hook is.
const HOOKS: [(&str, Hook); 3] = [(CLICK_HANDLER, click_hook), (PREDICT_FUNCTION, predict_hook), (DRAW_FUNCTION, draw_hook)];

/// The end of a function: `return;` or `return <ReturnValue>;` with its end marker.
/// Returns its size in the file and in memory.
fn tail_of(script: &Script) -> Option<(usize, usize)> {
    let bytes = script.bytes();
    if bytes.ends_with(END) {
        return Some((END.len(), END.len()));
    }
    // `return <local>; return ReturnValue;`: the stock `if` jumps to the first return, so the hook goes before it
    let start = bytes.len().checked_sub(13)?;
    (bytes[start] == 0x04 && bytes[start + 1] == 0x2b && bytes[start + 6] == 0x04 && bytes[start + 7] == 0x3a && bytes[bytes.len() - 1] == 0x4c).then_some((13, 21))
}

/// Where `build`'s hook sits in `script`, right before its end, if it's there.
fn hook_at(upk: &UpkPackage, script: &Script, build: Hook) -> Result<Option<(usize, Script)>, String> {
    let Some((tail, tail_mem)) = tail_of(script) else { return Ok(None) };
    let probe = build(upk, 0)?;
    let (Some(start), Some(base)) = (
        script.len().checked_sub(tail + probe.len()),
        script.mem_size().checked_sub(tail_mem + probe.mem_size()),
    ) else {
        return Ok(None);
    };
    let hook = build(upk, base)?;
    Ok((script.bytes().get(start..start + hook.len()) == Some(hook.bytes())).then_some((start, hook)))
}

fn edit_hooks(upk: &mut UpkPackage, on: bool) -> Result<bool, String> {
    let mut changed = false;
    for (path, build) in HOOKS {
        let mut script = function_script(upk, path)?;
        // older prediction hooks come off first
        if path == PREDICT_FUNCTION && hook_at(upk, &script, build)?.is_none() {
            for old in [predict_hook_v7 as Hook] {
                if let Some((start, hook)) = hook_at(upk, &script, old)? {
                    script.cut(start, hook.len(), hook.refs());
                    replace_script(upk, path, &script)?;
                    changed = true;
                }
            }
        }
        let Some((tail, tail_mem)) = tail_of(&script) else {
            return Err(format!("{path} changed layout in this Rocket League version."));
        };
        match (hook_at(upk, &script, build)?, on) {
            (Some(_), true) | (None, false) => continue,
            (Some((start, hook)), false) => {
                script.cut(start, hook.len(), hook.refs());
            }
            (None, true) => {
                let hook = build(upk, script.mem_size() - tail_mem)?;
                script.insert_before_tail(tail, &hook);
            }
        }
        replace_script(upk, path, &script)?;
        changed = true;
    }
    Ok(changed)
}

/// Whether the package has the current live group and click hook.
fn current(upk: &UpkPackage) -> Result<bool, String> {
    let (_, script) = payload(upk)?;
    let has = |needle: &[u8]| script.bytes().windows(needle.len()).any(|part| part == needle);
    Ok(live_present(&script) && !has(OLD_LABEL) && has(BUTTONS_PREFIX.as_bytes()) && has(SAY[0].0.as_bytes()) && bridge_markers(upk)?.iter().all(|marker| has(marker))
        && has(PREDICT_PREFIX.as_bytes()) && all_hooks(upk, true)?)
}

/// Whether every hook is in its function (`present`) or none is.
fn all_hooks(upk: &UpkPackage, present: bool) -> Result<bool, String> {
    for (path, build) in HOOKS {
        if hook_at(upk, &function_script(upk, path)?, build)?.is_some() != present {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether nothing of Chat Test is left in the package.
fn absent(upk: &UpkPackage) -> Result<bool, String> {
    Ok(!any_present(&payload(upk)?.1) && all_hooks(upk, false)?)
}

pub(crate) fn attach_live(upk: &mut UpkPackage) -> Result<(), String> {
    // the live patch can be the only thing that rewrites the package, and the group needs its hooks
    // shortcut: a layout change in a new Rocket League version skips the hooks here, `edit` reports it
    let _ = edit_hooks(upk, true);
    let (_, mut script) = payload(upk)?;
    if !script.bytes().ends_with(END) {
        return Err(format!("{COMMAND} changed layout in this Rocket League version."));
    }
    let hook = live_group(upk, script.mem_size() - END.len())?;
    script.insert_before_tail(END.len(), &hook);
    replace_script(upk, COMMAND, &script)
}

/// Whether any Chat Test block, current or from an older release, is in the function.
fn any_present(script: &Script) -> bool {
    live_present(script) || popups_present(script) || super::chat_test_cleanup::present(script)
}

fn edit(upk: &mut UpkPackage, on: bool) -> Result<bool, String> {
    let done = if on { current(upk)? } else { absent(upk)? };
    if done {
        return Ok(false);
    }
    edit_hooks(upk, on)?;
    // every block at the end of the function comes off, then the others go
    // back and the live group goes last
    use super::workshop_host::{attach_tail_blocks, detach_tail_blocks, TailBlock};
    let others: Vec<TailBlock> = detach_tail_blocks(upk)?
        .into_iter()
        .filter(|block| !matches!(block, TailBlock::ChatTest | TailBlock::Popups | TailBlock::LiveChatTest))
        .collect();
    attach_tail_blocks(upk, &others)?;
    if on {
        attach_live(upk)?;
    }
    Ok(true)
}

fn install(cooked: &Path, on: bool) -> Result<(), String> {
    let _lock = super::profile_pictures::PACKAGE_EDIT
        .lock()
        .map_err(|e| e.to_string())?;
    let closed = || {
        if hebnix_sdk::process::is_rocket_league_running() {
            Err("Close Rocket League before changing Chat functions and Extended plugins.".to_owned())
        } else {
            Ok(())
        }
    };
    closed()?;
    let live = super::game_path::resolve(cooked, "TAGame.upk");
    let before = std::fs::read(&live).map_err(|e| e.to_string())?;
    let mut upk = UpkPackage::from_bytes(before.clone())?;
    if edit(&mut upk, on)? {
        super::backup_guard::check_install(cooked, &cooked.join("Backups"))?;
        let after = upk.repacked_fast()?;
        let check = UpkPackage::from_bytes(after.clone())?;
        if !if on { current(&check)? } else { absent(&check)? } {
            return Err("Chat functions and Extended plugins patch validation failed.".into());
        }
        closed()?;
        super::upk_history::install_linked_from(cooked, &live, &before, &after, "Chat functions and Extended plugins")?;
    }
    Ok(())
}

/// Put the live group in TAGame.upk if it isn't there, replacing older Chat Test blocks.
/// The live patch calls this once its own hooks are in.
pub(crate) fn ensure(cooked: &Path) -> Result<(), String> {
    install(cooked, true)
}

pub(super) fn restore(cooked: &Path, backups: &Path) -> Result<(), String> {
    install(cooked, false)?;
    for marker in [ENABLED, POPUPS_ENABLED] {
        match std::fs::remove_file(backups.join(marker)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
    }
    Ok(())
}

const MAX_CHARS: usize = 256;

pub(crate) fn enabled() -> bool {
    super::live_cosmetics::mod_enabled("chat-test")
}

/// Whether TAGame.upk has the current live group and click hook, read straight from the file.
pub(crate) fn present_in(cooked: &Path) -> bool {
    UpkPackage::load(&super::game_path::resolve(cooked, "TAGame.upk"))
        .is_ok_and(|upk| current(&upk).unwrap_or(false))
}

/// `present_in`, remembered per file version. Loading the package takes seconds,
/// so a new version is read on another thread and counts as missing until then.
pub(crate) fn installed(cooked: &Path) -> bool {
    type Key = (std::path::PathBuf, u64, std::time::SystemTime);
    static CACHE: std::sync::Mutex<Option<(Key, Option<bool>)>> = std::sync::Mutex::new(None);
    let live = super::game_path::resolve(cooked, "TAGame.upk");
    let Some(key) = std::fs::metadata(&live).ok().and_then(|m| Some((live, m.len(), m.modified().ok()?))) else {
        return false;
    };
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    match cache.as_ref() {
        Some((cached, answer)) if *cached == key => return answer.unwrap_or(false),
        _ => *cache = Some((key.clone(), None)),
    }
    let cooked = cooked.to_owned();
    std::thread::spawn(move || {
        let answer = present_in(&cooked);
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached, slot)) = cache.as_mut()
            && *cached == key
        {
            *slot = Some(answer);
        }
    });
    false
}

/// Which in-game popup `send_popup` shows.
#[derive(Clone, Copy)]
pub(crate) enum Popup {
    /// The social/challenge notification in the corner.
    Corner,
    /// The centred notice with an OK button. It takes input until closed.
    Notice,
}

/// Queue an in-game popup on the current local StatsAPI connection.
pub(crate) fn send_popup(socket: &WsStatsClient, kind: Popup, title: &str, body: &str) -> Result<(), String> {
    let name = match kind {
        Popup::Corner => POPUP_NAME,
        Popup::Notice => NOTICE_NAME,
    };
    send_titled(socket, name, title, body, serde_json::Map::new())
}

/// The last notice with buttons: its id and labels, to name the clicked button.
static BUTTON_NOTICE: std::sync::Mutex<Option<(String, Vec<String>)>> = std::sync::Mutex::new(None);

/// Show a notice with 1–4 buttons of `labels` instead of OK. Returns its id;
/// a click comes back from `poll_click` with that id.
pub(crate) fn send_button_notice(socket: &WsStatsClient, title: &str, body: &str, labels: &[String]) -> Result<String, String> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    if labels.is_empty() || labels.len() > MAX_BUTTONS {
        return Err(format!("A notice takes 1–{MAX_BUTTONS} buttons."));
    }
    let mut data = serde_json::Map::new();
    for (index, label) in labels.iter().enumerate() {
        let label = label.trim();
        if label.is_empty() || label.chars().count() > 40 || label.chars().any(char::is_control) {
            return Err("Each button label must be a single line of 1–40 characters.".into());
        }
        data.insert(format!("B{index}"), label.into());
    }
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed).to_string();
    data.insert("Id".into(), id.clone().into());
    send_titled(socket, &format!("{NOTICE_NAME}{}", labels.len()), title, body, data)?;
    *BUTTON_NOTICE.lock().unwrap_or_else(|e| e.into_inner()) = Some((id.clone(), labels.to_vec()));
    Ok(id)
}

/// The button the game reported for the last notice with buttons, as
/// `{id, button (1-based), label}`, once. The file is the game's only way back.
pub(crate) fn poll_click() -> Option<serde_json::Value> {
    // the game resolves CLICK_PATH from Documents\My Games\Rocket League\Binaries\Win64
    // shortcut: Windows Documents only, use the configured Wine My Games folder on Linux
    let file = hebnix_sdk::utils::paths::documents_dir()?.join("My Games/Rocket League/TAGame").join(CLICK_FILE);
    let text = std::fs::read_to_string(&file).ok()?;
    let _ = std::fs::remove_file(&file);
    let (id, index) = text.trim().split_once('|')?;
    let index: usize = index.trim().parse().ok()?;
    let notice = BUTTON_NOTICE.lock().unwrap_or_else(|e| e.into_inner()).take();
    let label = notice.filter(|(last, _)| last == id).and_then(|(_, labels)| labels.get(index).cloned());
    Some(serde_json::json!({ "id": id, "button": index + 1, "label": label }))
}

fn send_titled(socket: &WsStatsClient, name: &str, title: &str, body: &str, mut data: serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    let (title, body) = (title.trim(), body.trim());
    if title.is_empty() || title.chars().count() > 80 || title.chars().any(char::is_control) {
        return Err("The title must be a single line of 1–80 characters.".into());
    }
    if body.chars().count() > 500 || body.chars().any(|c| c.is_control() && c != '\n') {
        return Err("The body must be up to 500 characters.".into());
    }
    if !socket.connected() {
        return Err("Rocket League StatsAPI is disconnected.".into());
    }
    data.insert("Title".into(), title.into());
    data.insert("Body".into(), body.into());
    let command = WsCommand::with_data(name, serde_json::Value::Object(data)).map_err(|e| e.to_string())?;
    socket.send_command(command).map_err(|e| e.to_string())
}

/// Send `text` as a real chat message from the player, which other players see.
/// `channel` is "all", "team" or "party". The game's own chat throttle applies.
pub(crate) fn say(socket: &WsStatsClient, text: &str, channel: &str) -> Result<(), String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 120 || text.chars().any(char::is_control) {
        return Err("Enter a single line of 1–120 characters.".into());
    }
    let name = match channel {
        "all" => SAY[0].0,
        "team" => SAY[1].0,
        "party" => SAY[2].0,
        _ => return Err("The channel must be \"all\", \"team\" or \"party\".".into()),
    };
    if !socket.connected() {
        return Err("Rocket League StatsAPI is disconnected.".into());
    }
    let command = WsCommand::with_data(name, serde_json::json!({ "Text": text })).map_err(|e| e.to_string())?;
    socket.send_command(command).map_err(|e| e.to_string())
}

/// Queue a message on the current local StatsAPI connection.
pub(crate) fn send(socket: &WsStatsClient, text: &str) -> Result<(), String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_CHARS || text.chars().any(char::is_control) {
        return Err("Enter a single line of 1–256 characters.".into());
    }
    if !socket.connected() {
        return Err("Rocket League StatsAPI is disconnected.".into());
    }
    // the HUD chat shows HTML as text, so the block adds a plain "[HEBNIX] " prefix
    let command = WsCommand::with_data(NAME, serde_json::json!({ "Text": text }))
        .map_err(|e| e.to_string())?;
    socket.send_command(command).map_err(|e| e.to_string())
}

#[derive(Default)]
pub struct State {
    title: String,
    text: String,
    pending: Option<mpsc::Receiver<Result<(), String>>>,
    status: String,
}

impl State {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn tick(&mut self) {
        if let Some(result) = self.pending.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("Chat functions and Extended plugins patch operation stopped.".into()))
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }) {
            self.pending = None;
            self.status = result.err().unwrap_or_default();
        }
    }

    /// Flip the live Game Mod flag. A running game picks it up at once. The
    /// blocks normally come with the live patch; if they're missing and the
    /// game is closed, put them in now.
    pub fn toggle(&mut self, cooked: &Path, wanted: bool, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        self.status = super::live_cosmetics::set_mod(cooked, "chat-test", wanted, None).err().unwrap_or_default();
        if !wanted || !self.status.is_empty() || installed(cooked) || hebnix_sdk::process::is_rocket_league_running() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let (cooked, ctx) = (cooked.to_owned(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(ensure(&cooked));
            ctx.request_repaint();
        });
    }

    /// Sends what the Match Tools page asked for: "chat", "popup" or "notice".
    /// An empty title becomes "Hebnix".
    pub fn web_send(&mut self, socket: &WsStatsClient, kind: &str, title: &str, text: &str) {
        let title = if title.trim().is_empty() { "Hebnix" } else { title };
        let result = match kind {
            "chat" => send(socket, text),
            "say-all" => say(socket, text, "all"),
            "say-team" => say(socket, text, "team"),
            "say-party" => say(socket, text, "party"),
            "popup" => send_popup(socket, Popup::Corner, title, text),
            "notice" => send_popup(socket, Popup::Notice, title, text),
            _ => return,
        };
        self.status = result.err().unwrap_or_default();
    }

    pub(crate) fn web_snapshot(&mut self, cooked: &Path, socket: &WsStatsClient) -> serde_json::Value {
        use crate::i18n::t;
        self.tick();
        let on = enabled();
        let installed = installed(cooked);
        let ready = on && installed && hebnix_sdk::process::is_rocket_league_running() && socket.connected();
        serde_json::json!({
            "id": "chat-test", "enabled": on, "busy": self.busy(), "status": self.status,
            "label": t("game-mod-chat-test"), "description": t("game-mod-chat-test-description"),
            "chat": ready, "popups": ready,
            "labels": {
                "title": t("game-mod-chat-test-title"),
                "placeholder": t("game-mod-chat-test-placeholder"), "send": t("game-mod-chat-test-send"), "say-all": t("game-mod-chat-test-say-all"), "say-team": t("game-mod-chat-test-say-team"), "say-party": t("game-mod-chat-test-say-party"),
                "popup": t("game-mod-chat-test-popup"), "notice": t("game-mod-chat-test-notice"),
                "connect": t("game-mod-chat-test-connect"), "noticeHint": t("game-mod-chat-test-notice-hint"),
                "installing": t("game-mod-chat-test-installing"),
            },
            "installing": on && !installed && !self.busy(),
        })
    }

    pub fn render(
        &mut self,
        ui: &mut egui::Ui,
        cooked: &Path,
        socket: &WsStatsClient,
    ) {
        use crate::i18n::t;
        let enabled = enabled();
        let mut wanted = enabled;
        if ui
            .add_enabled(!self.busy(), egui::Checkbox::new(&mut wanted, t("game-mod-chat-test")))
            .changed()
        {
            self.toggle(cooked, wanted, ui.ctx());
        }
        ui.separator();
        ui.label(t("game-mod-chat-test-description"));
        if enabled && !installed(cooked) && !self.busy() {
            ui.colored_label(ui.visuals().warn_fg_color, t("game-mod-chat-test-installing"));
        }
        let ready = enabled && installed(cooked) && hebnix_sdk::process::is_rocket_league_running()
            && socket.connected() && !self.busy() && !self.text.trim().is_empty();
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.title).hint_text(t("game-mod-chat-test-title")).char_limit(80).desired_width(120.0));
            ui.add(
                egui::TextEdit::singleline(&mut self.text)
                    .hint_text(t("game-mod-chat-test-placeholder"))
                    .char_limit(MAX_CHARS),
            );
            for (label, kind) in [("game-mod-chat-test-send", "chat"), ("game-mod-chat-test-say-all", "say-all"), ("game-mod-chat-test-say-team", "say-team"), ("game-mod-chat-test-say-party", "say-party"), ("game-mod-chat-test-popup", "popup"), ("game-mod-chat-test-notice", "notice")] {
                if ui
                    .add_enabled(ready, egui::Button::new(t(label)))
                    .on_disabled_hover_text(t("game-mod-chat-test-connect"))
                    .clicked()
                {
                    let (title, text) = (self.title.clone(), self.text.clone());
                    self.web_send(socket, kind, &title, &text);
                }
            }
        });
        ui.weak(t("game-mod-chat-test-notice-hint"));
        if self.busy() {
            ui.spinner();
        }
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2.4.0 install (legacy chat block plus the ungated popups) becomes the
    /// live group, and turning it off gives back the original function.
    #[test]
    #[ignore = "requires HEBNIX_UPK_TEST_SOURCE pointing to TAGame.upk"]
    fn real_package_round_trip() {
        let source = std::env::var_os("HEBNIX_UPK_TEST_SOURCE").unwrap();
        let mut package = UpkPackage::load(Path::new(&source)).unwrap();
        edit(&mut package, false).unwrap();
        let before = payload(&package).unwrap().1;
        let click_before = click_script(&package).unwrap().bytes().to_vec();
        let restart = super::super::workshop_host::detach_freeplay_restart(&mut package).unwrap();
        let (_, mut script) = payload(&package).unwrap();
        let legacy = block(&package, script.mem_size() - END.len(), Format::ColoredNotification).unwrap();
        script.insert_before_tail(END.len(), &legacy);
        let popups = popups_block(&package, script.mem_size() - END.len()).unwrap();
        script.insert_before_tail(END.len(), &popups);
        replace_script(&mut package, COMMAND, &script).unwrap();
        if restart.is_some() {
            super::super::workshop_host::attach_freeplay_restart(&mut package).unwrap();
        }
        assert!(edit(&mut package, true).unwrap());
        let packed = package.repacked_fast().unwrap();
        // a copy to decompile and check the new blocks with
        if let Some(out) = std::env::var_os("HEBNIX_UPK_TEST_OUT") {
            std::fs::write(out, &packed).unwrap();
        }
        let mut reloaded = UpkPackage::from_bytes(packed).unwrap();
        let script = payload(&reloaded).unwrap().1;
        assert!(live_present(&script));
        assert!(current(&reloaded).unwrap());
        assert_eq!(script.bytes().windows(PREFIX.len()).filter(|part| *part == PREFIX.as_bytes()).count(), 1);
        assert!(!edit(&mut reloaded, true).unwrap());
        assert!(edit(&mut reloaded, false).unwrap());
        let restored = payload(&reloaded).unwrap().1;
        assert_eq!(restored.bytes(), before.bytes());
        assert_eq!(restored.mem_size(), before.mem_size());
        assert_eq!(click_script(&reloaded).unwrap().bytes(), click_before);
        let command = WsCommand::with_data(NAME, serde_json::json!({"Text": "Hello"})).unwrap();
        assert!(serde_json::to_string(&command).unwrap().starts_with(PREFIX));
    }

    /// A package with the group from before the plugin bridge gets the bridge,
    /// and turning it off gives back the original function.
    #[test]
    #[ignore = "requires HEBNIX_UPK_TEST_SOURCE pointing to TAGame.upk"]
    fn bridge_migrates_from_v3() {
        migrates_from(live_group_v3);
    }

    /// The same from the first bridge, whose Matchmaking and Party reads used GetObject.
    #[test]
    #[ignore = "requires HEBNIX_UPK_TEST_SOURCE pointing to TAGame.upk"]
    fn bridge_migrates_from_v4() {
        migrates_from(live_group_v4);
    }

    /// The same from the bridge that sent its answers as a bare concatenation.
    #[test]
    #[ignore = "requires HEBNIX_UPK_TEST_SOURCE pointing to TAGame.upk"]
    fn bridge_migrates_from_v5() {
        migrates_from(live_group_v5);
    }

    /// The same from the bridge that answered but couldn't predict the ball.
    #[test]
    #[ignore = "requires HEBNIX_UPK_TEST_SOURCE pointing to TAGame.upk"]
    fn bridge_migrates_from_v6() {
        migrates_from(live_group_v6);
    }

    /// The same from ball prediction without the ball path, its hook included.
    #[test]
    #[ignore = "requires HEBNIX_UPK_TEST_SOURCE pointing to TAGame.upk"]
    fn bridge_migrates_from_v7() {
        migrates_with(live_group_v7, Some(predict_hook_v7));
    }

    fn migrates_from(old: fn(&UpkPackage, usize) -> Result<Script, String>) {
        migrates_with(old, None);
    }

    fn migrates_with(old: fn(&UpkPackage, usize) -> Result<Script, String>, hook: Option<Hook>) {
        let source = std::env::var_os("HEBNIX_UPK_TEST_SOURCE").unwrap();
        let mut package = UpkPackage::load(Path::new(&source)).unwrap();
        edit(&mut package, false).unwrap();
        let before = payload(&package).unwrap().1;
        let predict_before = function_script(&package, PREDICT_FUNCTION).unwrap();
        let (_, mut script) = payload(&package).unwrap();
        let group = old(&package, script.mem_size() - END.len()).unwrap();
        script.insert_before_tail(END.len(), &group);
        replace_script(&mut package, COMMAND, &script).unwrap();
        if let Some(hook) = hook {
            let mut function = predict_before.clone();
            let (tail, tail_mem) = tail_of(&function).unwrap();
            let old_hook = hook(&package, function.mem_size() - tail_mem).unwrap();
            function.insert_before_tail(tail, &old_hook);
            replace_script(&mut package, PREDICT_FUNCTION, &function).unwrap();
        }
        assert!(!current(&package).unwrap());
        assert!(edit(&mut package, true).unwrap());
        let packed = package.repacked_fast().unwrap();
        if let Some(out) = std::env::var_os("HEBNIX_UPK_TEST_OUT") {
            std::fs::write(out, &packed).unwrap();
        }
        let mut reloaded = UpkPackage::from_bytes(packed).unwrap();
        assert!(current(&reloaded).unwrap());
        let queue = format!("{{\"Command\":\"{QUEUE}\",\"Data\":");
        let script = payload(&reloaded).unwrap().1;
        assert_eq!(script.bytes().windows(queue.len()).filter(|part| *part == queue.as_bytes()).count(), 1);
        assert_eq!(script.bytes().windows(PREFIX.len()).filter(|part| *part == PREFIX.as_bytes()).count(), 1);
        let hooked = function_script(&reloaded, PREDICT_FUNCTION).unwrap();
        assert_eq!(hooked.len(), predict_before.len() + hook_len(&reloaded));
        assert!(hooked.mem_size() < 65536 && payload(&reloaded).unwrap().1.mem_size() < 65536);
        assert!(edit(&mut reloaded, false).unwrap());
        assert_eq!(payload(&reloaded).unwrap().1.bytes(), before.bytes());
        assert_eq!(function_script(&reloaded, PREDICT_FUNCTION).unwrap().bytes(), predict_before.bytes());
    }

    fn hook_len(upk: &UpkPackage) -> usize {
        predict_hook(upk, 0).unwrap().len()
    }
}
