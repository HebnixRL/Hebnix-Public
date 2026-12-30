# Command line

The `hebnix` program also takes commands. They go to the running Hebnix; if it is
not running, it is started in the tray first.

```
hebnix status
hebnix find bodies octane
hebnix swap bodies Octane --replaces Fennec
hebnix plugin unload "Stadium TV"
hebnix settings set settings.start_in_tray true
```

`hebnix --help` lists every command. No arguments, or a `hebnix://` link, opens
the app as usual. On Windows, use `start /wait hebnix ...` so the prompt waits for
the output.

## Output and exit codes

A command prints the Console page lines that appear while it runs. It finishes
after 1.5 seconds without a new line, and not while a patch is still being
applied. `--wait <seconds>` changes that pause.

| Exit code | Meaning |
|---|---|
| 0 | done |
| 1 | the command failed, or Hebnix did not answer |
| 2 | the command line was not understood |

Failure is read from the console text, so an unrelated error written at the same
moment also gives 1.

## Commands

| Command | What it does |
|---|---|
| `status` | version, window, game and StatsAPI state, account |
| `show`, `hide`, `exit` | the Hebnix window, or quit Hebnix |
| `logs` | writes copies of `Launch.log` and `hebnix.log` with login secrets removed and prints their paths |
| `logs --copy` | puts those two files on the clipboard |
| `state [page] [category]` | prints what a page shows, as JSON; alone, lists the pages |
| `settings get [path]` | prints the settings, or one of them, such as `settings.theme`; API keys are hidden unless asked for by name |
| `settings set <path> <value>` | changes a setting, as editing `config.toml` would |
| `info`, `server`, `webview`, `clear`, `cvar`, `plugins list`, `plugin ...` | as on the Console page |
| `quit`, `restart` | Rocket League |
| `find`, `spawn`, `swap`, `swaps`, `unswap`, `repatch`, `account`, `open` | as on the Console page |
| `action <type> [json]` | anything a Hebnix page can do |

Item categories are `antennas`, `anthems`, `banners`, `bodies`, `boosts`,
`borders`, `engines`, `finishes`, `goals`, `skins`, `toppers`, `trails` and
`wheels`. In `find` any other word is taken as part of the name.

The Console page writes `swap <category> <item> > <replaced item>`. A shell reads
`>` as a redirect, so type `--replaces` (or quote it, `">"`).

`settings set` only changes the value. Switches that also patch the game, such as
Live Cosmetics, need `action` (below).

## Reading pages

`state` prints the data a page is drawn from, so a script can find an ID, act on
it, then read again to see whether it worked. Reading a page does not patch
anything, unlike opening it in the window, which may update an old patch:

```
hebnix state
hebnix state plugins
hebnix state swapper bodies | jq .status
hebnix action manage '{"type":"plugin_toggle","id":"<id from plugins>","enabled":false}'
hebnix state plugins
```

Only `swapper` takes a category. Pictures are replaced by `(picture)`. Some pages
load in the background, so read them again if they say they are loading.

## Actions

Hebnix pages send JSON messages to the app, and `action` sends the same ones:

```
hebnix action manage '{"type":"plugin_toggle","id":"stadium_tv","enabled":false}'
hebnix action manage '{"type":"appearance","key":"live_cosmetics","value":true}'
hebnix action manage '{"type":"freeplay_toggle","enabled":true}'
hebnix action browse_maps '{"type":"load","id":"<map id>"}'
hebnix action swapper '{"type":"reload"}'
hebnix action dev_patches
```

The types are the variants of `NavigationMessage` in
`hebnix_rs/crates/hebnix-ui/src/ui/modern.rs`, and the fields are those of the
matching enum there, in `snake_case`.

Hebnix acts as if the page the message belongs to were open, then puts the window
back. A few messages are shared between pages and need `--page`:

| Message | `--page` |
|---|---|
| `studio_asset`, `studio_asset_previews` | `ball`, `boost` or `car` |
| `item_artwork` | `item-names` or `thumbnail` |
| `arena` | `map-swapper` for full maps |
| `loadouts` | `preset-creator` |

An action prints `[CLI] Sent.` and whatever it writes to the console. Many pages
report through their own status text instead: check with `state`.
Plugin settings inputs only work from the page; use `cvar` instead.

Overlays can be turned on and off with `plugin load` and `plugin unload`. They
cannot be moved or edited from the command line.

## How it connects

Hebnix listens on `127.0.0.1` and writes the port and a random token to
`cli.json` in its settings folder, readable only by you. Anyone who can read that
file can drive Hebnix.
