//! Custom titles, and the spawned titles of other Hebnix players.
//! The game looks a title up by ID in TitleConfig_X.Titles, so a custom title is
//! an extra entry there. It is added again whenever the game reloads that list.
use super::*;

pub(super) const IMPORTS: &[(&str, &str, &str)] = &[("ProjectX.TitleConfig_X", "ArrayProperty", "Titles")];

/// Saved value: "1" while another player's title is known.
const SHARED: &str = "HbxTitle.shared";
/// Saved value: the old and new `SHARED`, until the scoreboard rows caught up.
const REFRESH: &str = "HbxTitle.refresh";
/// Saved value: "1" once a title was added, until the garage's title list was built again.
pub(super) const REBUILD:&str = "HbxTitle.rebuild";
const DATA: &str ="ProjectX._Types_X.PlayerTitleData";
/// Layout of a published title: six three-digit colour channels, the ID, the text.
pub(in super::super) const ID_AT: usize = 18;
pub(in super::super) const ID_LENGTH: usize = 20;

fn join(a: Script, b: Script) -> Script { native(0xf8, &[a, b]) }
fn present(value: Script) -> Script { native(0xce, &[value, raw(&[0x2a])]) }
fn own(p: &UpkPackage, key: &str) -> R<Script> { get_self(p, text(key)) }
fn whole(value: Script) -> Script { cast(0x44, cast(STRING_TO_FLOAT, value)) }
fn length(array: Script) -> Script { let mut s = raw(&[0x57, 1]); s.append(&array); s }
fn at(index: Script, array: Script) -> Script { let mut s = raw(&[0x57, 0, 0]); s.append(&index).append(&array); s }

/// Appended to UISavedValues_TA.Clear: keeps the published titles in the game's list.
pub(super) fn dispatch(p: &UpkPackage, base: usize) -> R<Script> {
    let requested = menu_view::requested(p)?;
    let start = base + 3 + requested.mem_size();
    let config = dynamic(p, "ProjectX.TitleConfig_X", call(p, "Core.Object.GetSingleton", &[var(p, 0x20, "ProjectX.TitleConfig_X")?])?)?;
    let count = || -> R<Script> { Ok(whole(own(p, "HbxTitle.count")?)) };

    // Reading a HbxLive. key parses the settings file: copy once per change.
    let stamp = join(join(items::control_session(p)?, text("#")), own(p, "HbxLiveGeneration")?);
    let stale = native(0xc0, &[stamp.clone(), own(p, "HbxTitle.stamp")?]);
    let inner = start + 3 + stale.mem_size();
    let mut copy = set_self(p, "HbxTitle.stamp", stamp)?;
    copy.append(&set_self(p, "HbxTitle.count", own(p, "HbxLive.titles")?)?);
    copy.append(&set_self(p, REFRESH, join(own(p, SHARED)?, own(p, "HbxLive.titles-shared")?))?);
    copy.append(&set_self(p, SHARED, own(p, "HbxLive.titles-shared")?)?);
    copy.append(&set_self(p, "HbxTitle.next", text("0"))?);
    copy.append(&boost::repeat(p, inner + copy.mem_size(), "HbxTitleCopyIndex", count()?, |_, index| {
        let index = cast(INT_TO_STRING, index);
        call(p, "UISavedValues_TA.Set", &[cast(0x60, join(text("HbxTitle.slot."), index.clone())),
            get_self(p, join(text("HbxLive.decal-asset.TITLE-"), index))?])
    })?);
    let mut body = guard(start, stale, copy)?;

    let time = field(p, field(p, menu_view::controller(p)?, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.RealTimeSeconds")?;
    let next = cast(STRING_TO_FLOAT, own(p, "HbxTitle.next")?);
    // The second test covers a clock that restarted with a new level.
    let due = items::choose(native(0xb1, &[time.clone(), next.clone()]), raw(&[0x27]),
        native(0xb0, &[time.clone(), native(0xaf, &[next, float(2.)])]))?;
    let any = items::choose(native(0x97, &[count()?, int(0)]), present(config.clone()), raw(&[0x28]))?;
    let wanted = items::choose(any, due, raw(&[0x28]))?;
    let at_guard = start + body.mem_size();
    let inner = at_guard + 3 + wanted.mem_size();
    let mut update = set_self(p, "HbxTitle.next", cast(FLOAT_TO_STRING, native(0xae, &[time, float(1.)])))?;
    update.append(&boost::repeat(p, inner + update.mem_size(), "HbxTitleIndex", count()?, |base, index| entry(p, base, index, config))?);
    body.append(&guard(at_guard, wanted, update)?);
    body.append(&rebuild_list(p, start + body.mem_size())?);

    // A row looks its title up only when the game says that title changed, and a
    // shared one arrives later. Say so for everyone, as a replicated title does.
    let pending = native(0x9b, &[virtual_call(p, "InStr", &[own(p, REFRESH)?, text("1")])?, int(-1)]);
    let at_guard = start + body.mem_size();
    let inner = at_guard + 3 + pending.mem_size();
    let mut refresh = set_self(p, REFRESH, text(""))?;
    let state = field(p, field(p, menu_view::controller(p)?, "Engine.Actor.WorldInfo")?, "Engine.WorldInfo.GRI")?;
    let players = field(p, state, "Engine.GameReplicationInfo.PRIArray")?;
    refresh.append(&boost::repeat(p, inner + refresh.mem_size(), "HbxTitlePlayer", length(players.clone()), |base, index| {
        let player = dynamic(p, "PRI_TA", at(index, players))?;
        guard(base, present(player.clone()), context(p, player, call(p, "PRI_TA.OnTitleChanged", &[])?, None)?)
    })?);
    body.append(&guard(at_guard, pending, refresh)?);
    guard(base, requested, body)
}

/// The garage lists owned titles when their item arrives, leaving out IDs the game
/// does not know, and shows an equipped title it left out as none. A new title's item
/// can arrive before the title does, so list them again once a title was added.
pub(super) fn rebuild_list(p: &UpkPackage, base: usize) -> R<Script> {
    let controller = menu_view::controller(p)?;
    let gfx = static_call(p, "ProjectX.GFxEngine_X", call(p, "ProjectX.GFxEngine_X.GetInstance", &[raw(&[0x48])])?,
        Some("ProjectX.GFxEngine_X.GetInstance.ReturnValue"))?;
    let shell = context(p, gfx.clone(), call(p, "ProjectX.GFxEngine_X.FindShell", &[field(p, controller.clone(), "Engine.PlayerController.Player")?])?,
        Some("ProjectX.GFxEngine_X.FindShell.ReturnValue"))?;
    let store = field(p, shell.clone(), "ProjectX.GFxShell_X.DataStore")?;
    let list = dynamic(p, "GFxData_PlayerTitles_TA", context(p, store.clone(), call(p, "ProjectX.GFxDataStore_X.GetObject",
        &[var(p, 0x20, "GFxData_PlayerTitles_TA")?, raw(&[0x48])])?, Some("ProjectX.GFxDataStore_X.GetObject.ReturnValue"))?)?;
    // Until the menus exist this stays pending.
    let conditions = [native(0xcc, &[own(p, REBUILD)?, text("1")]), present(controller), present(gfx), present(shell), present(store), present(list.clone())];
    let mut body = set_self(p, REBUILD, text("0"))?;
    body.append(&context(p, list, call(p, "GFxData_PlayerTitles_TA.UpdatePlayerTitles", &[])?, None)?);
    let mut start = base + conditions.iter().map(|condition| 3 + condition.mem_size()).sum::<usize>();
    for condition in conditions.into_iter().rev() {
        start -= 3 + condition.mem_size();
        body = guard(start, condition, body)?;
    }
    Ok(body)
}

/// Add one published title to the game's list, or write its look again. The game
/// recolours every entry when it reloads its categories.
fn entry(p: &UpkPackage, base: usize, index: Script, config: Script) -> R<Script> {
    let titles = field(p, config, "ProjectX.TitleConfig_X.Titles")?;
    let mut out = set_self(p, "HbxTitle.line", get_self(p, join(text("HbxTitle.slot."), cast(INT_TO_STRING, index)))?)?;
    let part = |from: usize, size: usize| virtual_call(p, "Mid", &[own(p, "HbxTitle.line")?, int(from as i32), int(size as i32)]);
    out.append(&set_self(p, "HbxTitle.id", part(ID_AT, ID_LENGTH)?)?);
    let id = || -> R<Script> { Ok(cast(0x60, own(p, "HbxTitle.id")?)) };
    // Titles.Find('Id', id), as TitleConfig_X.Apply looks its categories up.
    let name = p.names.iter().position(|name| name == "Id").ok_or("Missing title ID member name")?;
    let mut args = raw(&[0x21]);
    args.name(name as i32).append(&id()?).raw(&[0x16]);
    let mut find = raw(&[0x57, 5]);
    find.append(&titles).raw(&[0]).raw(&u16::try_from(args.mem_size()).map_err(|_| "Title lookup overflow")?.to_le_bytes()).append(&args);
    out.append(&set_self(p, "HbxTitle.at", cast(INT_TO_STRING, find))?);
    let position = whole(own(p, "HbxTitle.at")?);

    // A complete line only: a missing slot reads as "0".
    let valid = native(0x97, &[native(0xef, &[own(p, "HbxTitle.line")?]), int((ID_AT + ID_LENGTH) as i32)]);
    let start = base + out.mem_size() + 3 + valid.mem_size();
    let mut append = set_self(p, "HbxTitle.at", cast(INT_TO_STRING, length(titles.clone())))?;
    append.append(&assign(length(titles.clone()), native(0x92, &[length(titles.clone()), int(1)])));
    append.append(&set_self(p, REBUILD, text("1"))?);
    let mut write = guard(start, native(0x96, &[position.clone(), int(0)]), append)?;
    let target = |name: &str| member(p, DATA, name, at(position.clone(), titles.clone()), true);
    write.append(&assign(target("Id")?, id()?));
    write.append(&assign(target("Text")?, part(ID_AT + ID_LENGTH, 64)?));
    for (group, name) in ["Color", "GlowColor"].into_iter().enumerate() {
        for (channel, letter) in ["R", "G", "B"].into_iter().enumerate() {
            let value = part((group * 3 + channel) * 3, 3)?;
            write.append(&assign(member(p, "Core.Object.Color", letter, target(name)?, true)?, cast(0x43, cast(STRING_TO_FLOAT, value))));
        }
        // Black stands for no glow, which stays see-through.
        let off = native(0xcc, &[part(group * 9, 9)?, text("000000000")]);
        let alpha = if name == "GlowColor" { items::choose(off, float(0.), float(255.))? } else { float(255.) };
        write.append(&assign(member(p, "Core.Object.Color", "A", target(name)?, true)?, cast(0x43, alpha)));
    }
    out.append(&guard(base + out.mem_size(), valid, write)?);
    Ok(out)
}

/// Prefix part of GFxData_PRI_TA.SetPlayerTitle for everyone but the local
/// player: the title that player shared through Hebnix, when there is one.
/// Rows the game anonymises return before the title is used.
pub(super) fn shared(p: &UpkPackage, base: usize) -> R<Script> {
    let mut local = raw(&[0x2d]);
    local.append(&var(p, 0x01, "GFxData_PRI_TA.bLocalPlayer")?);
    let known = native(0xcc, &[get(p, SHARED)?, text("1")]);
    let other = items::choose(local, raw(&[0x28]), known)?;
    let id = virtual_call(p, "Caps", &[var(p, 0x01, "GFxData_PRI_TA.PlayerIDString")?])?;
    let title = get_dynamic(p, join(text("HbxLive.decal-asset.PTITLE-"), id))?;
    // A missing key reads as "0", and as "" without live settings.
    let found = native(0x97, &[native(0xef, &[title.clone()]), int(1)]);
    let start = base + 3 + other.mem_size();
    guard(base, other, guard(start, found, assign(var(p, 0x2b, "GFxData_PRI_TA.SetPlayerTitle.TitleId")?, cast(0x60, title)))?)
}
