# Titles and local inventory persistence

Rocket Swap's recovered `RocketSwap.TitleProxyHost.decoded.cs` provides three
relevant mechanisms: replay registered products after the inventory session
connects; set `ProductsConfig.ProhibitedProducts` owning-client restoration
rules; and include `TitleId` in `AllowedAttributeNamesForOnlineDuplication`.
Its replay reuses stored instance IDs rather than creating new items each launch.

Hebnix already implements account/session-bound replay and native owning-client
restoration in `item_cleanup/delivery.rs` and `live_cosmetics/inventory.rs`.
The missing attribute allowlist step is now generated before native reward
delivery and `ProductsConfig.Apply`. It scans before appending, preserves existing
attributes, and is reapplied after synchronization when registered items replay.
Live Cosmetics revision 66 regenerates the hook on installation/upgrade.

The scoreboard's local row resolves `ProfileLoadoutSave_TA.PlayerTitle` in
`SetPlayerTitle`; `UpdatePRIData` refreshes that title alongside the name.
Remote rows keep the original handling. Title Editor's movie overrides cover
resolved match title text as well as title IDs. These are local display changes.

Explicit removal first cancels queued delivery and blocks replay. After the game
closes, Hebnix tombstones the selected stable instance IDs and removes their save
membership/loadout references. Tombstones prevent deleted items being replayed.
Startup does not automatically clear active inventory. Existing tests cover
restart replay, disabled delivery, selected removal and legacy clear recovery.

Validation uses the clean `TAGame.upk.bak` for scoreboard/runtime generation;
the installed package already contains patches and is not a stock test fixture.
Title Editor dispatch tests use the extracted GFxShell CodeLibrary movie.
These checks do not replace an in-game match and restart verification.
