# Workshop menu movie

`workshop_menu_ui.swf` is Rocket League's `GFX_WorkshopMenu.WorkshopMenu` Flash
movie with the LAN controls added to `menus.WorkshopMenu`: a tickbox per map
(the game's own `OptionsCheckBoxMovie`), the garage's `ModalSearchTextInput`
as a search box, a "LAN READY" caption, right-click / Y to host, and a HOST LAN
entry in the button legend. Hebnix writes it into `GFX_WorkshopMenu_SF.upk` when
the in-game Workshop menu is enabled (`patcher/workshop_menu_ui.rs`), but only
over the vanilla movie (sha256 `c0fcdf7a...0ec4`); the original package is kept
in the backups folder.

Only the `menus.WorkshopMenu` class differs from vanilla. Its source is
`WorkshopMenu.as` (decompiled from the v27 build, whose hand-assembled bytecode
scripts are in git history). Rebuild with FFDec:

1. export the vanilla movie: `upks gfx-extract GFX_WorkshopMenu_SF.upk 3`, then
   change the `GFX` signature of `movie.gfx` to `FWS`
2. `sh build.sh <vanilla.swf>`; it writes `workshop_menu_ui.swf`
3. add the digest of the replaced build to
   `OLD_BUILDS` in `patcher/workshop_menu_ui.rs`, so installed copies get updated

The menu talks to Hebnix through `DevUtil.Log` lines. Launch.log reaches disk
minutes late, so live cosmetics hooks `GFxData_DevUtil_TA.Log` to send the
`HBXHOSTREQ`, `HBXDL`, `HBXSYNC` and `HBXSEARCH` lines at once as `HebnixWorkshop` Stats API
events (`live_cosmetics/game_mods.rs`), which Hebnix reads in
`ui/workshop/ingame_menu.rs::workshop_request`; the `HBXPAD` lines after them
are left over from the Launch.log days. Hosting a map whose LAN slot copy is not
ready (no `t` flag) logs `HBXHOSTREQ: [GFx] <FullPath>` instead of loading it;
Hebnix copies the map into its slot and rewrites the map list
(`ui/workshop.rs::poll_downloads`). The list is read when the menu opens, so
hosting the map again after reopening it loads the slot copy.

Rows whose `Filename` flag holds `D` are the downloader's catalogue, not installed
maps. L3 opens a 4x2 grid of them over the vanilla list (LB/RB page, A download,
Y search through the game's keyboard, B back); asking for a map logs `HBXDL: [GFx] <catalogue id>`, which Hebnix installs
(`ui/workshop.rs::poll_downloads`). Hebnix writes those rows whenever the
menu is enabled (`workshop_menu::downloader_on`). The search box filters them by
title and logs `HBXSEARCH <text>`; Hebnix runs that as a Steam search once the
typing stops and adds the results to the rows, which the grid reloads every
second for 20 s after a search.

The grid follows the game's own card style (`tagame.controls.CardRenderer`): cards
lean -8 degrees, the selected one grows over 0.3 s, pages slide in card by card,
and it plays the shared menu sounds (`SharedSounds`). It logs `HBXGRID` when it
lays itself out, which happens again whenever the map table changes.
