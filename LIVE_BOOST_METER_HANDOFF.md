# Live boost meter investigation and fix handoff

## Findings

The boost meter worked briefly before. The diagnostic from that run is at `%APPDATA%/Hebnix/state/live-cosmetics/boost-meter-diagnostic.txt`. It records all four custom textures loading and rendering successfully, so the previous breakage was not a bad image, missing carrier, or `img://` failure.

The version associated with that diagnostic called `GetKeyForAction` four times every 500 ms to retrieve four texture paths. The same helper ran an `ENTER_FRAME` handler continuously, even though it only needed to redraw when a layer's bitmap, animation frame, or texture changed. Separately, the UnrealScript patch added texture work to `GFxHUD_TA.Tick`, which executes each game HUD tick. These repeated hooks are the likely stutter source.

The installed live-cosmetics receipt reports runtime revision 98. The generated settings point to `hbx_decal009`, and an older diagnostic confirms a different revision loaded correctly. The staged fix raises the bundled runtime revision to 99 so a normal Live Cosmetics reinstall on the next game-closed launch upgrades existing installations. The current Rocket League process was not running, so the in-game result and frame pacing have not been measured yet.

## Fix implemented in the workspace

- Removed boost texture polling and texture resolution from `GFxHUD_TA.Tick`.
- Added `HbxBoostLoad.*` cases to the existing `GetKeyForAction` bridge. When the Scaleform timer asks for one layer, UnrealScript resolves it with `DynamicLoadObject`, retains it in a GC-rooted `ObjectReferencer`, and returns its path. Requests happen only after a meter revision changes, one layer at a time.
- Changed the ActionScript helper to use a 500 ms timer for a single background revision check. It starts a frame listener only after a custom image loads, so rendering checks run only while the custom meter is visible.
- Added a five-second retry delay for failed layer loads and stopped the timer and pending loaders when the HUD leaves the stage.
- Fixed movie-template merging so unrelated Chat Paste or Instant Suite updates preserve the currently installed boost helper and its version.
- Rebuilt `live_boost.abc` with JPEXS and RABCDAsm. Output size is 12,078 bytes.

Primary files changed:

- `hebnix_rs/crates/hebnix-app/src/patcher/live_cosmetics/boost_textures.rs`
- `hebnix_rs/crates/hebnix-app/src/patcher/live_cosmetics/runtime.rs`
- `hebnix_rs/crates/hebnix-app/assets/live-boost/HbxBoostMeter.as`
- `hebnix_rs/crates/hebnix-app/assets/live-boost/live_boost.abc`
- `hebnix_rs/crates/hebnix-app/src/patcher/title_patcher/movie.rs`

The unrelated pre-existing edit in `hebnix_rs/crates/hebnix-app/src/app.rs` was already present when this investigation began.

## Verification

- `cargo check -p hebnix-app --bin hebnix --offline` completed successfully. It reported existing repository warnings.
- `cargo build --manifest-path hebnix_rs/Cargo.toml -p hebnix-app --bin hebnix --offline` completed successfully.
- Decompiled the generated ABC and confirmed the helper contains the timer and `HbxBoostLoad.*` bridge calls.
- `git diff --check` passed.
- Per the repository instruction, no Rust tests were added or run.
- No live-game check was possible in this session. Install the new build, launch Rocket League, verify the meter updates, and compare frame pacing with the meter enabled and disabled before treating stutter-free behavior as confirmed.

## Suggested Claude review focus

1. Check UnrealScript branch offsets and the `GetKeyForAction` return flow for `HbxBoostLoad.*`, including all four layer names and the object-retention holder.
2. Review ActionScript timer lifecycle, revision parsing from `...BoostMeter_Background`, load retry timing, and override removal restoration.
3. Confirm `movies.rs` rebase and repair paths retain the right helper block when other movie patches are applied.
4. Check the generated `live_boost.abc` matches the current ActionScript source and build inputs.
5. After review, install Live Cosmetics with Rocket League closed and perform the in-game functional and frame-pacing check.
