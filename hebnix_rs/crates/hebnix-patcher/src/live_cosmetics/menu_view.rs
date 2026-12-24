//! Live menu car and camera positions, and the status text shown to friends.
//! Both run once per frame from the first local player's tick. The work lives in
//! UISavedValues_TA.Clear, which has a 64 KB branch limit of its own: both
//! PlayerTicks, Get and Contains are close to theirs.
use super::*;

pub(super) const IMPORTS: &[(&str, &str, &str)] = &[
    ("Engine", "Class", "CameraActor"),
    ("Engine.CameraActor", "FloatProperty", "FOVAngle"),
    ("Core.Object", "Function", "MakeVector"),
    ("Core.Object", "Function", "MakeRotator"),
];

/// Width of each number in a published slot, and where the actor's name starts.
pub(in super::super) const FIELD: usize = 12;
pub(in super::super) const NAME_AT: usize = FIELD * 7;

/// Key for the Clear hook. The game never saves a value by this name, so its own
/// lookup finds nothing to clear.
const RUN: &str = "HbxMenu.run";

const MENU: &str = "PlayerController_Menu_TA";
const MATCH: &str = "PlayerController_TA";

fn join(a: Script, b: Script) -> Script { native(0xf8, &[a, b]) }
fn present(value: Script) -> Script { native(0xce, &[value, raw(&[0x2a])]) }
fn own(p: &UpkPackage, key: &str) -> R<Script> { get_self(p, text(key)) }
fn differs(a: Script, b: Script) -> Script { native(0xc0, &[a, b]) }
/// Actor.SetLocation (267) and Actor.SetRotation (299), encoded as the stock
/// SetTurntableActor calls them.
fn actor_native(low: u8, value: Script) -> Script {
    let mut s = raw(&[0x71, low]);
    s.append(&value).raw(&[0x16]);
    s
}

/// "" unless Hebnix published a text. A missing key reads as "0".
fn published(value: Script) -> R<Script> {
    items::choose(native(0xcc, &[value.clone(), text("0")]), text(""), value)
}

/// Runs `dispatch`, from another function of the same saved-values object.
pub(super) fn trigger(p: &UpkPackage) -> R<Script> { call(p, "UISavedValues_TA.Clear", &[cast(0x60, text(RUN))]) }

/// Whether Clear was called through `trigger`.
pub(super) fn requested(p: &UpkPackage) -> R<Script> {
    Ok(native(0xcc, &[cast(0x57, var(p, 0x2b, "UISavedValues_TA.Clear.Key")?), text(RUN)]))
}
/// The first local player's controller.
pub(super) fn controller(p: &UpkPackage) -> R<Script> {
    let engine = static_call(p, "Engine.Engine", call(p, "Engine.Engine.GetEngine", &[])?, Some("Engine.Engine.GetEngine.ReturnValue"))?;
    field(p, element(0, field(p, engine, "Engine.Engine.GamePlayers")?), "Engine.Player.Actor")
}

/// Appended to UISavedValues_TA.Clear.
pub(super) fn dispatch(p: &UpkPackage, base: usize) -> R<Script> {
    let requested = requested(p)?;
    let start = base + 3 + requested.mem_size();
    let controller = controller(p)?;

    // Reading a HbxLive. key parses the whole settings file, so copy what this
    // needs into plain values once per settings change or game session.
    let session = items::control_session(p)?;
    let stamp = join(join(session.clone(), text("#")), own(p, "HbxLiveGeneration")?);
    let stale = differs(stamp.clone(), own(p, "HbxMenu.stamp")?);
    let inner = start + 3 + stale.mem_size();
    // The game may have sent its own text before the settings were readable.
    let mut forget = Script::new();
    for mode in ["menu", "game"] { forget.append(&set_self(p, &format!("HbxStatus.{mode}.sent"), text(""))?); }
    forget.append(&set_self(p, "HbxMenu.session", session.clone())?);
    let mut copy = guard(inner, differs(session, own(p, "HbxMenu.session")?), forget)?;
    copy.append(&set_self(p, "HbxMenu.stamp", stamp)?);
    for (mode, name) in [("menu", "MENU"), ("game", "GAME")] {
        let value = published(own(p, &format!("HbxLive.decal-asset.STATUS-{name}"))?)?;
        copy.append(&set_self(p, &format!("HbxStatus.{mode}"), value)?);
    }
    copy.append(&set_self(p, "HbxMenu.count", own(p, "HbxLive.menu-actors")?)?);
    copy.append(&boost::repeat(p, inner + copy.mem_size(), "HbxMenuCopyIndex", count(p)?, |_, index| {
        let index = cast(INT_TO_STRING, index);
        call(p, "UISavedValues_TA.Set", &[cast(0x60, join(text("HbxMenu.slot."), index.clone())),
            get_self(p, join(text("HbxLive.decal-asset.MENU-"), index))?])
    })?);
    let mut body = guard(start, stale, copy)?;

    for (mode, class) in [("menu", MENU), ("game", MATCH)] {
        let at = start + body.mem_size();
        body.append(&resend(p, at, mode, dynamic(p, class, controller.clone())?)?);
    }

    let menu = dynamic(p, MENU, controller)?;
    let wanted = items::choose(native(0x97, &[count(p)?, int(0)]), present(menu.clone()), raw(&[0x28]))?;
    let at = start + body.mem_size();
    let placed = place(p, at + 3 + wanted.mem_size(), menu)?;
    body.append(&guard(at, wanted, placed)?);
    guard(base, requested, body)
}

fn count(p: &UpkPackage) -> R<Script> { Ok(cast(0x44, cast(STRING_TO_FLOAT, own(p, "HbxMenu.count")?))) }

/// Ask the game to send its status again when the text changed, and only then.
fn resend(p: &UpkPackage, base: usize, mode: &str, controller: Script) -> R<Script> {
    let (wanted, sent) = (format!("HbxStatus.{mode}"), format!("HbxStatus.{mode}.sent"));
    let changed = differs(own(p, &wanted)?, own(p, &sent)?);
    let needed = items::choose(present(controller.clone()), changed, raw(&[0x28]))?;
    let mut body = set_self(p, &sent, own(p, &wanted)?)?;
    body.append(&context(p, controller, virtual_call(p, "ClientSetOnlineStatus", &[])?, None)?);
    guard(base, needed, body)
}

/// Put each published actor where Hebnix wants it. Positions are absolute, so
/// repeating this never moves anything further.
fn place(p: &UpkPackage, base: usize, controller: Script) -> R<Script> {
    let world = field(p, controller, "Engine.Actor.WorldInfo")?;
    let time = field(p, world.clone(), "Engine.WorldInfo.RealTimeSeconds")?;
    let next = cast(STRING_TO_FLOAT, own(p, "HbxMenu.next")?);
    // The second test covers a clock that restarted with a new level.
    let due = items::choose(native(0xb1, &[time.clone(), next.clone()]), raw(&[0x27]),
        native(0xb0, &[time.clone(), native(0xaf, &[next, float(1.)])]))?;
    let start = base + 3 + due.mem_size();
    let mut body = set_self(p, "HbxMenu.next", cast(FLOAT_TO_STRING, native(0xae, &[time, float(0.05)])))?;
    let level = call(p, "Core.Object.PathName", &[field(p, world, "Core.Object.Outer")?])?;
    body.append(&set_self(p, "HbxMenu.level", join(level, text(".")))?);
    body.append(&boost::repeat(p, start + body.mem_size(), "HbxMenuActorIndex", count(p)?, |base, index| {
        let mut out = set_self(p, "HbxMenu.line", get_self(p, join(text("HbxMenu.slot."), cast(INT_TO_STRING, index)))?)?;
        let part = |at: usize, length: usize| virtual_call(p, "Mid", &[own(p, "HbxMenu.line")?, int(at as i32), int(length as i32)]);
        for i in 0..7 { out.append(&set_self(p, &format!("HbxMenu.v{i}"), part(i * FIELD, FIELD)?)?); }
        out.append(&set_self(p, "HbxMenu.path", join(own(p, "HbxMenu.level")?, part(NAME_AT, 64)?))?);
        let actor = dynamic(p, "Engine.Actor", call(p, "Core.Object.FindObject", &[
            own(p, "HbxMenu.path")?, var(p, 0x20, "Engine.Actor")?])?)?;
        let found = present(actor.clone());
        let at = base + out.mem_size();
        let moved = move_actor(p, at + 3 + found.mem_size(), actor)?;
        out.append(&guard(at, found, moved)?);
        Ok(out)
    })?);
    guard(base, due, body)
}

fn move_actor(p: &UpkPackage, base: usize, actor: Script) -> R<Script> {
    // Inside an actor's context `self` is the actor, so its arguments read the
    // saved values the long way.
    let number = |i: usize, inside: bool| -> R<Script> {
        let key = format!("HbxMenu.v{i}");
        Ok(cast(STRING_TO_FLOAT, if inside { get(p, &key)? } else { own(p, &key)? }))
    };
    let location = |inside| -> R<Script> {
        call(p, "Core.Object.MakeVector", &[number(0, inside)?, number(1, inside)?, number(2, inside)?])
    };
    let rotation = |inside| -> R<Script> {
        call(p, "Core.Object.MakeRotator", &[cast(0x44, number(3, inside)?), cast(0x44, number(4, inside)?), cast(0x44, number(5, inside)?)])
    };
    // A car on the garage turntable belongs to the turntable.
    let car = dynamic(p, "CarPreviewActor_TA", actor.clone())?;
    let free = items::choose(present(car.clone()),
        object_eq(&[field(p, car, "CarPreviewActor_TA.TurntableActor")?, raw(&[0x2a])]), raw(&[0x27]))?;
    let start = base + 3 + free.mem_size();
    // 0xe1: VSize, 0xd8: Subtract_VectorVector, 0xcb: NotEqual_RotatorRotator.
    let away = native(0xb1, &[native(0xe1, &[native(0xd8, &[field(p, actor.clone(), "Engine.Actor.Location")?, location(false)?])]), float(0.05)]);
    let mut body = guard(start, away, context(p, actor.clone(), actor_native(0x0b, location(true)?), None)?)?;
    let turned = native(0xcb, &[field(p, actor.clone(), "Engine.Actor.Rotation")?, rotation(false)?]);
    body.append(&guard(start + body.mem_size(), turned, context(p, actor.clone(), actor_native(0x2b, rotation(true)?), None)?)?);
    // Zero means the slot is a car, or a camera whose view isn't changed.
    let camera = dynamic(p, "Engine.CameraActor", actor)?;
    let zoomed = items::choose(present(camera.clone()), native(0xb1, &[number(6, false)?, float(0.)]), raw(&[0x28]))?;
    body.append(&guard(start + body.mem_size(), zoomed, assign(field(p, camera, "Engine.CameraActor.FOVAngle")?, number(6, false)?))?);
    guard(base, free, body)
}

/// The custom text with `{status}` replaced by what the game would have said.
fn status_text(p: &UpkPackage, key: &str, stock: Script) -> R<Script> {
    Ok(native(0xc9, &[get(p, &format!("HbxLive.decal-asset.STATUS-{key}"))?, text("{status}"), stock, raw(&[0x48])]))
}
fn has_status(p: &UpkPackage, key: &str) -> R<Script> {
    let value = get(p, &format!("HbxLive.decal-asset.STATUS-{key}"))?;
    let set = items::choose(differs(value.clone(), text("0")), differs(value, text("")), raw(&[0x28]))?;
    items::choose(settings_ready(p)?, set, raw(&[0x28]))
}

/// Appended to PlayerController_TA.GetOnlineStatus. Platforms that want a token
/// rather than text (bLocalize off) keep the game's own, and so does the
/// GameDataString that friends' games read to offer joining.
pub(super) fn match_status(p: &UpkPackage, base: usize) -> R<Script> {
    let output = var(p, 0x46, "PlayerController_TA.GetOnlineStatus.PresenceString")?;
    let mut localize = raw(&[0x2d]);
    localize.append(&var(p, 0x2b, "PlayerController_TA.GetOnlineStatus.bLocalize")?);
    let shown = items::choose(differs(output.clone(), text("")), has_status(p, "GAME")?, raw(&[0x28]))?;
    let needed = items::choose(localize, shown, raw(&[0x28]))?;
    guard(base, needed, assign(output.clone(), status_text(p, "GAME", output)?))
}

/// Appended to PlayerController_Menu_TA.ClientSetOnlineStatus, which builds and
/// sends "Menu" in one go: send the custom text straight after it.
pub(super) fn menu_status(p: &UpkPackage, base: usize) -> R<Script> {
    let local = |name: &str| var(p, 0x2b, &format!("PlayerController_Menu_TA.ClientSetOnlineStatus.{name}"));
    let player = local("OnlinePlayer")?;
    let friends = field(p, player.clone(), "ProjectX.OnlinePlayer_X.Friends")?;
    let user = || -> R<Script> {
        let owner = call(p, "PlayerControllerBase_TA.GetLocalPlayer", &[])?;
        Ok(cast(0x3d, field(p, owner, "Engine.LocalPlayer.ControllerId")?))
    };
    let send = |function: &str| -> R<Script> {
        context(p, friends.clone(), call(p, &format!("ProjectX.OnlinePlayerFriends_X.{function}"),
            &[user()?, status_text(p, "MENU", local("RichPresence")?)?, local("GameMode")?])?, None)
    };
    let localized = |service: Script| -> R<Script> {
        let ask = context(p, service.clone(), virtual_call(p, "IsRichPresenceLocalized", &[])?, Some("Engine.OnlineSubsystem.IsRichPresenceLocalized.ReturnValue"))?;
        items::choose(present(service), ask, raw(&[0x28]))
    };
    let needed = items::choose(present(player.clone()), items::choose(present(friends.clone()), has_status(p, "MENU")?, raw(&[0x28]))?, raw(&[0x28]))?;
    let start = base + 3 + needed.mem_size();
    let platform = localized(field(p, player.clone(), "ProjectX.Online_X.OnlineSub")?)?;
    let mut body = guard(start, platform, send("SetPlatformRichPresence")?)?;
    let epic = localized(field(p, player, "ProjectX.Online_X.EOS")?)?;
    body.append(&guard(start + body.mem_size(), epic, send("SetEpicRichPresence")?)?);
    guard(base, needed, body)
}
