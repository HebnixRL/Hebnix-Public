# Game bridge plugin API

These functions drive Rocket League's own matchmaking, party and settings
menus, and report events from your car. They need **Chat functions and Extended plugins** on in
Match Tools > Chat, and the Stats API connected. Each call returns `true` once
the command is queued, or raises an error saying what is missing.

Answers and car events arrive as Stats API events, so they come at once through
`on_game_event(event_type, event)`, with the values in `event.data`. Other
programs connected to the Stats API see them too.

## Extended Plugin API

These calls are part of the Extended Plugin API, which only the full Hebnix
has: `hebnix.queue`, `hebnix.party`, `hebnix.settings`, `hebnix.game`,
`hebnix.map`, `hebnix.workshop`,
and `hebnix.chat.msg`, `say` and `history`. Hebnix Lite won't
turn on a plugin that uses them. It shows "Extended Plugin API is not available
in Hebnix Lite" instead.

Lite finds these plugins by searching their `.lua` files for those names. To
mark a plugin yourself, for example when it reaches the calls some other way,
add this to `plugin.toml`:

```toml
extended = true
```

## Matchmaking

| Call | What it does |
| --- | --- |
| `hebnix.queue.start(playlist_id?)` | Queue that playlist, as the Play menu would. Without an id it queues the playlists picked in the Play menu. |
| `hebnix.queue.cancel()` | Stop searching. |
| `hebnix.queue.eta()` | Answers with `"QueueEta"`, `{seconds}`: the game's estimated queue time. |

The game's own checks still apply: a matchmaking ban, a missing playlist or an
online error shows the game's message and nothing is queued.

## Party

| Call | What it does |
| --- | --- |
| `hebnix.party.create()` | Make a party. The game then opens its invite players menu. |
| `hebnix.party.leave()` | Leave the party. The game asks you to confirm first. |
| `hebnix.party.list()` | Answers with `"Party"`, `{count, members}`. `members` lists names in party order. |
| `hebnix.party.kick(n)` | Kick member `n`, its place in `members` (1 to 4). Only the leader can. |
| `hebnix.party.join(n)` | Join member `n`'s match. |

Party order can change, so call `list()` again right before `kick` or `join`.
The game fills the member list for its party menu, so `list()` may answer with
no members until that menu has been opened.

## Settings

| Call | What it does |
| --- | --- |
| `hebnix.settings.set(id, value)` | Change a user setting by id, as its control in the Settings menu does. Switches take `true`/`false`, sliders a number, lists one of the list's own values. |
| `hebnix.settings.get(id)` | Answers with `"Setting"`, `{id, value}`. `value` is the setting's value as the game keeps it. |

Ids are the game's own, as `GFxData_Settings_TA`'s `Init*Settings` functions
create them, such as `CameraFOV`, `CameraDistance`, `BallcamMode` or
`CameraShake`. An unknown id logs a warning in Launch.log and does nothing.

**Open the Settings menu once first.** The game makes its settings when that
menu first opens, so until then in a game session `get` answers with an empty
value and `set` does nothing.

**Lists:** a value that isn't one of the list's values sets the list to its
first entry. Read the current value with `get` first and set only values you
have seen `get` return.

## Maps

| Call | What it does |
| --- | --- |
| `hebnix.map.load(name)` | Travel to a stock map by its package name, such as `"Stadium_P"`, in freeplay. |
| `hebnix.workshop.list()` | Returns the installed Workshop maps as `{ {id, title, author, path}, ... }`. |
| `hebnix.workshop.load(id)` | Travel to one of them. |

These need the Freeplay patch (Workshop Maps). Loading a map while connected to
an online match leaves that match.

## Car events

Only your own car reports these. Bots and other players don't.

Every event has `frame`, the car's physics frame. It counts 120 a second of game
time, so slower freeplay game speed slows it too. Events reach plugins a little
after they happen, so time inputs by `frame`, not by when the event arrives:
`(b.frame - a.frame) * 1000 / 120` is the milliseconds between two of them.

| Event | Data |
| --- | --- |
| `"Supersonic"` | `{frame, on}`: `on` is true when you reach supersonic, false when you drop out. |
| `"Landed"` | `{frame}`: your wheels touched down. |
| `"Jump"` | `{frame}`: your first jump started. |
| `"JumpReleased"` | `{frame}`: you let go of jump, after any jump. |
| `"DoubleJump"` | `{frame}`: your second jump started, without a dodge. |
| `"Dodge"` | `{frame, x, y}`: you dodged. `x, y` is the direction, length 1: `x` forward, `y` right. `math.deg(math.atan(y, x))` is its angle, negative to the left. |
| `"FlipCancel"` | `{frame}`: pitch went past 0.8 (stick pulled back) during a dodge. Speedflip Trainer times flip cancels this way. |

```lua
return {
    on_game_event = function(event_type, event)
        if event_type == "Supersonic" and event.data.on then
            hebnix.toast("Supersonic!")
        elseif event_type == "QueueEta" then
            hebnix.log("Queue estimate: " .. tostring(event.data.seconds) .. "s")
        end
    end,
}
```
