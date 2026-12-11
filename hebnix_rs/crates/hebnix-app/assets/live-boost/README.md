# Live boost textures

`live_boost.abc` is a separate ActionScript block installed into `GFX_Hud.HUD`.
The Rust movie patch adds a reversible constructor call to `HudScreen` using
its existing `ClassUtils.getClassDefinition` method. The helper runs inside
the nested HUD, where the boost images actually live, rather than using
`GFxMoviePlayer.SetExternalTexture` on the outer UIShell movie.

`HbxBoostMeter.as` polls the existing read-only `HbxLive.boost-meter.*` bridge
every 500 ms and loads immutable Texture2D revisions through `img://`.
Background and glow retain their stock Bitmap transforms. The two fill
layers retain all 101 stock frames; their shape paths and bitmap matrices
are extracted from the bundled HUD and redrawn only when a frame or texture
changes. The helper also handles the full frame's direct Bitmap.

Original textures remain available for disabling the override. Pending loads
are cancelled when superseded or when the HUD leaves the stage. Loader errors
leave the previous working texture visible and permit a later retry.

The temporary `HbxBoostReport.*` bridge writes local request/load/render/error
events to `state/live-cosmetics/boost-meter-diagnostic.txt`. It does not log on
every frame. Remove this diagnostic after in-game verification.

Rebuild with Python, JPEXS FFDec (including playerglobal), a Java runtime, and
RABCDAsm 1.18:

```
python build/build.py JAVA_EXE FFDEC_CLI_JAR RABCDASM_DIRECTORY OUTPUT_DIRECTORY
```

The build uses the bundled Chat Paste HUD as its geometry source, compiles
only the independent helper, and writes `live_boost.abc` beside this file.
It does not recompile any Rocket League classes or change the HUD asset layout.
