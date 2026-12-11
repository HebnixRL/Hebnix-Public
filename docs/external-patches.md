# External patches (Dev patches)

An external patch is a Lua file that rewrites UnrealScript functions in `TAGame.upk`.
Hebnix runs it and writes the result into the live package, so you can change game
behaviour without rebuilding Hebnix. The loader is
`hebnix_rs/crates/hebnix-app/src/patcher/external_patch.rs`. A full working example is
`hebnix_rs/crates/hebnix-app/ext-patches/checkpoint.lua` (the Freeplay checkpoint mod).

## Workflow

1. Put the patch in `%APPDATA%\Hebnix\patches\<id>.lua`. The file name without `.lua` is
   the patch id: letters, digits, `-` and `_` only.
2. Open the Dev patches window in Hebnix: hold Ctrl and press up, up, down, down, left,
   right, left, right. The same code hides it again. It lists every `.lua` file in the
   folder with its status.
3. Close Rocket League. Patches can only be applied or removed while the game is closed.
4. Press **Apply**. The log line at the bottom says how many functions were patched, or
   the error. With **Apply when a file is saved** ticked, saving the file applies it.
5. Start the game and test. Script log lines from the patch show up in
   `Documents\My Games\Rocket League\TAGame\Logs\Launch.log`.
6. **Remove** puts the original functions back.

Statuses:

| Status | Meaning |
|---|---|
| not applied | No receipt for this id. |
| applied | Every function holds what the patch wrote, and the file has not changed. |
| file changed, apply again | Installed, but the `.lua` changed since. Press Apply. |
| damaged | A function no longer holds what the patch wrote (a game verify, an update, or another patch). Apply again. |

After a game update or a file verify, Hebnix reapplies every patch that has a receipt.

## Rules

- **Never copy, restore or hand-edit `TAGame.upk`.** Hebnix owns it: it keeps a receipt per
  patch (`HebnixState/external-patches/<id>.json` beside the cooked folder), a slot ledger
  of who changed which export, and an install history. A hand-copied file makes all
  three wrong. To undo a patch, press Remove. To get a stock file, verify the game files
  and let Hebnix reapply.
- **One owner per function.** A patch claims every function it writes in the slot ledger
  as `external:<id>`. If a function is already claimed by another patch or a Hebnix
  feature, Apply fails with "`<function>` is already hooked by `<owner>`". Remove or
  switch off that owner first.
- **Hebnix's own hooks are off limits.** A patch can't write these, because that would drop
  the hook: `MatchStatsExporter_TA.ProcessSocketCommand`,
  `TextChatActor_TA.ServerSendMessageToPlayers`, `GFxData_Training_TA.PlayFreeplayMap`,
  `TravelManager_TA.AddGameTags`, `TravelManager_TA.Open`,
  `ListenServer_TA.GetCustomMatchSettings`, `Team_TA.Forfeit` (`RESERVED` in
  `external_patch.rs`).
- **No new names.** `name(text)` only finds names already in the package. A patch can't add
  names or use spare name slots, which Hebnix's other features own.
- **The sandbox** loads only Lua's `string`, `table` and `math` libraries. A patch can't
  read files or reach the OS.
- **Validation:** Hebnix repacks into memory, reloads that copy and checks every patched
  function before it writes anything. A failed check leaves the live file untouched.

## Lua API

| Function | Returns / does |
|---|---|
| `ref(path)` | An object reference. `path` is `Class.Member`, `Class.State.Function` or `Package.Class.Member` (`"InputRecorder_TA.Inputs"`, `"Engine.Actor.Owner"`). Exactly one object must match; otherwise it errors with the match count. |
| `NULL` | Reference 0, "no object" (what the game writes for a missing return property). |
| `name(text)` | The 8 bytes of a name (index plus number 0), as a string. Errors if the name isn't in the package. |
| `E(...)` | Joins strings (raw bytes), refs and pieces into one piece. |
| `piece(bytes, refs)` | A piece from raw bytes that hold `refs` object references. |
| `bytes(p)`, `refs(p)`, `mem(p)` | A piece's bytes, reference count, and size in memory. |
| `assemble(items, base?)` | Builds code with jumps. Items: `{"stmt", p}`, `{"jn", label, cond}` (jump if not), `{"j", label}`, `{"lbl", name}`. Lists of items nest. Jump targets start at `base` (default 0). |
| `live(key)` | An expression that reads Hebnix's live setting `HbxLive.<key>` while the game runs. It gives `""` without Live Cosmetics and `"0"` for a key Hebnix never wrote. Hebnix only writes the keys its Rust code knows (`live_cosmetics.rs`, `Settings::encode` / `apply_game_options`), so a new setting needs a Rust change. |
| `old_script(path)` | The function's current script, as a piece. |
| `replace(path, p)` | The function's body becomes `p`. It may grow. |
| `insert_before_tail(path, p, tail)` | Inserts `p` before the last `tail` bytes of the function. |
| `data(path)` | Any export's bytes, as a string. Use `string.find` on it to locate what `write` should change. |
| `write(path, offset, bytes)` | Overwrites `bytes` inside any export (not only functions), starting `offset` bytes in (0 is the first byte). The export's size never changes; a write past its end errors. Remove puts the old bytes back. Example: `flipreset.lua` (the flip reset indicator's colour). |
| `movie(package, export, file, sha256)` | Swaps a Scaleform movie in a `GFX_*_SF.upk` package, e.g. `movie("GFX_SettingsMenu_SF.upk", "GFX_SettingsMenu.SettingsMenu", "hebnix-menu.swf", "<sha256>")`. `file` is a `.swf` directly in the patches folder. It is only written over the vanilla movie whose sha256 is given (with the signature read as `FWS`/`CWS`, as Hebnix's Workshop menu pins movies; apply once with any 64 hex digits and the error names the installed movie's sha256). One movie per package. The vanilla movie is kept beside the receipt, and Remove puts it back. Editing the `.swf` marks the patch Outdated. |

A patch must call `replace`, `insert_before_tail`, `write` or `movie` at least once.

**Memory size vs file size.** Jump targets and skip lengths count memory size, where each
object reference takes 8 bytes, not the 4 it takes on disk. Use `mem(p)` for them,
never `#bytes(p)`.

**Lua varargs.** A `...` in the middle of an argument list keeps only its first value.
Wrap it: `E(op, E(...), "\x16")`, not `E(op, ..., "\x16")`.

## Writing bytecode

There is no UnrealScript compiler here: you assemble bytecode by hand. Read how the game
writes the same construct in a decompiled function, then copy the shape.
`checkpoint.lua` defines the helpers most patches need (`ctx`, `var`, `call`, `native`,
`logical`, `let`, `field`, `element`, `log`, ...). Copy them instead of rewriting them.

Shapes that were checked against the game's own code:

| What | Bytes |
|---|---|
| `obj.member` | `19 00 obj u16(mem(member)) retprop 00 member` (`ctx`) |
| local / instance variable | `01 ref` |
| call | `1c fn args 16` |
| native operator | `op args 16` |
| `a && b` / `a \|\| b` | `82`/`84 a 18 u16(mem(b)+1) b 16` (`logical`) |
| assignment | `0f dst src` |
| bool assignment | `14 2d dst value` |
| `cond ? a : b` | `45 cond u16(mem(a)) a u16(mem(b)) b` |
| String to Name cast | `38 60 value` |
| log line to Launch.log | `e7 1f "text" 00 48 48 16` (`log`) |

Rocket League's native operator numbers are not stock UE3. Known ones: `0x81` !,
`0x82` &&, `0x84` ||, `0x92`/`0x93` int + / -, `0x96`/`0x97`/`0x9a` int < / > / ==,
`0x94` is `<<` (not `*`), `0xae`/`0xaf` float + / -, `0xb0`/`0xb1`/`0xb5` float < / > / !=,
`0xcc` string ==, `0xce`/`0xcf` object == / !=. Check anything else against a decompiled
function before relying on it.

Guard against game updates: when a patch rebuilds an existing function from
`old_script`, `assert` the bytes it expects (see `player_move` in `checkpoint.lua`), so
a changed function fails at Apply instead of crashing the game.

Native code can crash on state your script sets. For example, `InputRecorder_TA`'s native
tick reads `Controller(Owner).Pawn` without a none check while `bRecording` or
`bPlaying` is set, so the checkpoint patch never sets either. If the game crashes,
read `Launch.log` and the crash dump before changing the patch.

## Shipping a patch as a built-in mod

Once a patch works, it can ship inside Hebnix with a toggle in the UI. See
`patcher/freeplay_checkpoint.rs`:

- Put the file in `hebnix_rs/crates/hebnix-app/ext-patches/` and embed it with
  `include_str!`.
- Install it with `external_patch::install(cooked, ID, SOURCE)` under its own id, so a Dev
  patches file never replaces it. Remove it with `external_patch::remove`.
- Call `external_patch::reapply(cooked, ID, SOURCE)` from the live cosmetics lifecycle
  (`live_cosmetics/lifecycle.rs`) and `restore` from `uninstall.rs`, so it survives
  verifies and uninstalls cleanly.
- Add the toggle to the egui page and the web page (`ui/manage.rs`, `ui/manage.js`),
  and its strings to `locales/en/hebnix.ftl`.
- Run the ignored round-trip test against a clean copy of the package:
  `HEBNIX_UPK_TEST_SOURCE=<path to a clean TAGame.upk> cargo test --release -p hebnix-app install_and_remove_round_trip -- --ignored`.
  It works on a temporary copy, so the live game files are not touched.
