# Garage menu movie

`garage_menu_ui.swf` is Rocket League's `GFx_GarageMenu.GarageMenu` Flash movie with server
picks added to `menus.GarageMenu`, the only class that differs from vanilla. Back / View / Share,
or a middle click on an item (or the mouse bar's "show to others" button, then a click), calls `Garage.EquipProduct` with action 99, which Live Cosmetics'
hook turns into a pick (`live_cosmetics/inventory_picks.rs`). The movie asks for a slot's pick with
`Shell.GetKeyForAction("HebnixPick.<slot>")` and draws an eye on that item.

`garage_menu.rs` writes it into `GFx_GarageMenu_SF.upk`, and only over the vanilla movie it was
built from. After a game update that changes the garage:

1. extract the vanilla movie and change its `GFX` signature to `FWS`
2. decompile `menus.GarageMenu` with FFDec and carry over the code named `hbx`
3. `sh build.sh <vanilla.swf>`

FFDec recompiles `Features.X` as undefined for features only in the shared code library, so those
are written `Features["X"]`.
