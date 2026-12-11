# Live boost textures

`live_boost.abc` is a separate ActionScript block installed into `GFX_Hud.HUD`.
The Rust movie patch adds a reversible constructor call to `HudScreen` using
its existing `ClassUtils.getClassDefinition` method. The helper runs inside
the nested HUD, where the boost images actually live, rather than using
`GFxMoviePlayer.SetExternalTexture` on the outer UIShell movie.

`HbxBoostMeter.as` reads the background revision every 500 ms while the HUD
is on stage. Each revision identifies all four textures. When the selection
changes, the HUD requests at most one new layer per timer tick through
`HbxBoostLoad.<texture path>`. `GetKeyForAction` is near UE3's 16-bit branch
limit, so it only forwards the request to the `UISavedValues_TA.Contains`
hook, which accepts only `.BoostMeter_<layer>` names and resolves and retains
that texture before the HUD requests its `img://` URL. A failed layer is retried after five seconds, at
most three attempts per selection, then stays stock until the selection changes.

The stock HUD tick runs its original code. The helper attaches its frame
listener when a custom image finishes loading. Background and glow retain
their stock Bitmap transforms. The two fill layers use the stock 101-frame
geometry and redraw on changes to the frame, shape or texture. Disabling
the override restores the current frame and detaches the listener. Removing
the HUD from the stage stops the timer and cancels pending loads.

Rebuild with Python, JPEXS FFDec (including playerglobal), a Java runtime, and
RABCDAsm 1.18:

```
python build/build.py JAVA_EXE FFDEC_CLI_JAR RABCDASM_DIRECTORY OUTPUT_DIRECTORY
```

The build uses the bundled Chat Paste HUD as its geometry source, compiles
only the independent helper, and writes `live_boost.abc` beside this file.
It does not recompile any Rocket League classes or change the HUD asset layout.
