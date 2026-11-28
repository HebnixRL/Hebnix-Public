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
    let get_chat = context(
        upk,
        store(upk)?,
        call(
            upk,
            "ProjectX.GFxDataStore_X.GetObject",
            &[field(upk, 0x20, CHAT)?, token(&[0x48])],
        )?,
        Some("ProjectX.GFxDataStore_X.GetObject.ReturnValue"),
    )?;
    let mut chat = field(upk, 0x2e, CHAT)?;
    chat.append(&get_chat);
    // A named HUD sender always gets a colon. Use the notification format
    // with the prefix included in the text to display the exact label.
    let (team, name, message) = match format {
        Format::NamedSender => (token(&[0x25]), string("[HEBNIX]"), text),
        Format::PlainNotification => (
            token(&[0x1d, 0xff, 0xff, 0xff, 0xff]),
            string(""),
            native(0xf8, &[string("[HEBNIX] "), text]),
        ),
        Format::ColoredNotification => (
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
        call(upk, "Engine.JsonObject.GetStringValue", &[string(key)])?,
        Some("Engine.JsonObject.GetStringValue.ReturnValue"),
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

/// The chat, popup and notice blocks, each behind the live Game Mod flag, so
/// Chat Test turns on and off in a running game.
fn live_group(upk: &UpkPackage, base: usize) -> Result<Script, String> {
    let mut out = Script::new();
    for (prefix, body) in [
        (PREFIX, chat_body(upk, Format::PlainNotification)?),
        (POPUP_PREFIX, popup_body(upk)?),
        (NOTICE_PREFIX, notice_body(upk)?),
    ] {
        let gate = super::live_cosmetics::flag(upk, LIVE_FLAG)?;
        let block = message_block(upk, base + out.mem_size(), prefix, body, Some(gate))?;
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
    remove_at_tail(upk, live_group)
}

pub(crate) fn attach_live(upk: &mut UpkPackage) -> Result<(), String> {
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
    let (_, script) = payload(upk)?;
    // the live group only ever goes in after the older blocks came off
    let done = if on { live_present(&script) } else { !any_present(&script) };
    if done {
        return Ok(false);
    }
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
            Err("Close Rocket League before changing Chat Test.".to_owned())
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
        let script = payload(&UpkPackage::from_bytes(after.clone())?)?.1;
        if live_present(&script) != on || (!on && any_present(&script)) {
            return Err("Chat Test patch validation failed.".into());
        }
        closed()?;
        super::upk_history::install_linked_from(cooked, &live, &before, &after, "Chat Test")?;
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

/// Whether TAGame.upk has the live group, read straight from the file.
pub(crate) fn present_in(cooked: &Path) -> bool {
    UpkPackage::load(&super::game_path::resolve(cooked, "TAGame.upk"))
        .is_ok_and(|upk| payload(&upk).is_ok_and(|(_, script)| live_present(&script)))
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
    let name = match kind {
        Popup::Corner => POPUP_NAME,
        Popup::Notice => NOTICE_NAME,
    };
    let command = WsCommand::with_data(name, serde_json::json!({ "Title": title, "Body": body }))
        .map_err(|e| e.to_string())?;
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
                Some(Err("Chat Test patch operation stopped.".into()))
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
                "placeholder": t("game-mod-chat-test-placeholder"), "send": t("game-mod-chat-test-send"),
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
            for (label, kind) in [("game-mod-chat-test-send", "chat"), ("game-mod-chat-test-popup", "popup"), ("game-mod-chat-test-notice", "notice")] {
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
        assert_eq!(script.bytes().windows(PREFIX.len()).filter(|part| *part == PREFIX.as_bytes()).count(), 1);
        assert!(!edit(&mut reloaded, true).unwrap());
        assert!(edit(&mut reloaded, false).unwrap());
        let restored = payload(&reloaded).unwrap().1;
        assert_eq!(restored.bytes(), before.bytes());
        assert_eq!(restored.mem_size(), before.mem_size());
        let command = WsCommand::with_data(NAME, serde_json::json!({"Text": "Hello"})).unwrap();
        assert!(serde_json::to_string(&command).unwrap().starts_with(PREFIX));
    }
}
