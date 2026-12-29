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
`hebnix.map`, `hebnix.workshop`, `hebnix.training`, `hebnix.ball`,
`hebnix.tv`, and `hebnix.chat.msg`, `say` and `history`. Hebnix Lite won't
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

## Training packs

| Call | What it does |
| --- | --- |
| `hebnix.training.load(code)` | Open a custom training pack from its code, such as `"XXXX-XXXX-XXXX-XXXX"`. |

It works from any menu, the way Play in the Training Browser does: the game
downloads the pack, saves it and starts it. A code in the wrong format, a
disconnected Stats API or a missing patch raises an error.

The game answers with `"TrainingPackLaunch"`, `{Accepted}`, once it has taken
the code. No answer within a second means the patch isn't in the game. A wrong
code or an online error shows the game's own message after that answer.

The patch goes in with Live Cosmetics, and this call doesn't need Chat functions.
Loading a pack while in a match leaves that match, so check `hebnix.in_match()`
first. `hebnix.stats_send("LoadReplay", { TrainingCode = code })` sends the same
command without the checks, and isn't part of the Extended Plugin API.

## Stadium TV

Puts a picture on the three screens outside Champions Field, from an image or a
[captured window](window-widget-api.md).

| Call | What it does |
| --- | --- |
| `hebnix.tv.show(source, options?)` | Show `source`: an image in the plugin's `assets` folder, such as `"card.png"`, or a handle from `hebnix.capture.window_capture_start`. It stays up until you call this again or `off`. |
| `hebnix.tv.off()` | Turn the screens black. The game's own picture is back on the next map load. |
| `hebnix.tv.status()` | Returns `{showing, game, fps, page, page_found}`. `game` is true while the game is fetching pictures, `fps` is how many a second. |
| `hebnix.tv.script(asset)` | Serve a browser user script from the `assets` folder. Returns the address to open, for `hebnix.open_url`. |
| `hebnix.tv.send(text)` | Send a text to that script. Returns whether a page is listening. |

The options:

- `fit`: `"stretch"` (the default) fills the screen, `"half"` stretches to at most
  twice the shape and `"whole"` not at all, both over blurred sides, and `"crop"`
  fills the screen and cuts off the rest.
- `areas`: up to 8 parts, each `{from = {left, top, width, height}, to = {...}, fit = ...}`.
  Both boxes are shares from 0 to 1, of the source and of the screen.
- `page`: a web page's `devicePixelRatio`. `from` is then in the page's own pixels,
  as `getBoundingClientRect` gives them, and Hebnix finds the page inside the
  browser window by the edges of the first area. The screens stay black until it
  has, and `page_found` says whether it did.

```lua
hebnix.tv.show("card.png", { fit = "whole" })
hebnix.tv.show(capture, { areas = { { from = { 0.25, 0, 0.5, 1 } } } })
```

`show` raises an error when the Stadium TV patch isn't installed. Hebnix installs
it with Live Cosmetics. One plugin has the screens at a time: the last to call
`show` or `script`. They turn off when that plugin unloads.

The picture is 512x256 at up to 30 a second. The game slows down a lot in the
background, so the screens nearly stop while you are tabbed out. Only you see them.

### Talking to a web page

The user script asks `http://127.0.0.1:17896` with `GM_xmlhttpRequest`, and every
request needs the header `X-Hebnix-TV: 1`:

- `GET /page/messages?since=N` answers `{"count": n, "latest": [texts]}` once more
  than `N` texts have been sent, or after 20 seconds. Start with `since=-1`, which
  answers right away with the count so far, and pass the last `count` from then on.
- `POST /page/send` delivers its body, up to 4096 bytes, to the plugin's
  `on_ws_message("tv", text)`.

The `stadium_tv` example plugin shows Instagram reels this way.

## Ball

| Call | What it does |
| --- | --- |
| `hebnix.ball.predict(seconds)` | Answers with `"BallPrediction"`, `{time, x, y, z, vx, vy, vz}`: where the ball will be that many seconds ahead (0 to 10) and how fast it moves. |
| `hebnix.ball.path(seconds)` | Answers with `"BallPath"`, `{step, points}`: the whole path up to that many seconds ahead (0.05 to 6), one `{x, y, z, vx, vy, vz}` point every `step` seconds (0.05). |
| `hebnix.ball.show_path{seconds=3, color="#32a0ff", marks=true}` | Draws the path in the game itself, every frame. It turns red when the ball ends up in a goal, and `marks` puts a box where it bounces. `show_path(false)` hides it. |

The answers come from the game's own physics prediction, so they ignore cars.
They need a match with a ball (freeplay, a LAN or an online match) and work
whether or not Chat functions' other commands are on.

The drawn path is part of the HUD, so it hides with the HUD. Hebnix turns it
off when your plugin unloads and each time Rocket League connects, so call
`show_path` again after a reconnect, or every few seconds while it should show.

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
| `"InputChange"` | `{frame, pitch, yaw, roll, steer, throttle, boost, replay}`: one of the sticks or the throttle moved by 0.05 or more, or boost was pressed or released. `boost` is true while held. `replay` is the match's replay frame, 30 a second, the clock a saved replay plays on (0 when no replay is recording). Sent only while a plugin that reads it is on, or while your "record my inputs" setting is on. |

`InputChange` is off until an enabled plugin has `hebnix.car_input` or `InputChange` in its
Lua. The game sends nothing otherwise, so a plugin that doesn't read inputs adds no
Stats API traffic. `hebnix.car_input()` returns the latest event's data, or `nil` before the
first one. Values are what the game's own input holds: keyboard, any pad.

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
