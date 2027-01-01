<div align="center">
<img src="docs/readme/hero.svg" width="100%" alt="Your favourite Rocket League mods">
</div>

<p align="center">
<a href="https://hebnix.com/download"><img src="docs/readme/btn-windows.svg" height="40" alt="Download for Windows"></a>
<a href="https://hebnix.com/download"><img src="docs/readme/btn-linux.svg" height="40" alt="Download for Linux"></a>
<a href="https://github.com/HebnixRL/Hebnix-Public"><img src="docs/readme/btn-source.svg" height="40" alt="View source"></a>
<a href="docs/troubleshooting.md"><img src="docs/readme/btn-help.svg" height="40" alt="Installation help"></a>
</p>

<img src="docs/readme/about.svg" width="100%" alt="What is Hebnix?. Hebnix serves as an intelligent gateway to Rocket League's Stats API, Configuration Files, game files and plugins. The purpose is to consolidate several Rocket League Quality of Life tools into 1 platform that is simple to work with, user friendly and feature rich.">

<p align="center">
<a href="https://hebnix.com"><img src="docs/readme/btn-website.svg" height="40" alt="Website"></a>
<a href="https://hebnix.com/plugins"><img src="docs/readme/btn-plugins.svg" height="40" alt="Plugins"></a>
<a href="https://hebnix.com/download"><img src="docs/readme/btn-download.svg" height="40" alt="Download"></a>
<a href="https://docs.hebnix.com"><img src="docs/readme/btn-devdocs.svg" height="40" alt="Developer Documentation"></a>
<a href="https://discord.gg/yr6xXb5wQd"><img src="docs/readme/btn-discord.svg" height="40" alt="Discord"></a>
</p>

<p align="center">
<a href="https://moonpkg.github.io/cli/app/?type=github&repo=HebnixRL/Hebnix-Public"><img src="https://github.com/moonpkg/cli/blob/main/docs/assets/install-btn.png?raw=true" width="256" alt="Install with moon" /></a>
</p>

<img src="docs/readme/rank-api.svg" width="100%" alt="Access to our Rank API data. 2.2.0 will include an additional method of authentication in accessing our Rank API. Although Hebnix will compile without the key, you will require a key to access it. You can get a key by requesting one on our Discord Server and it will be DMed to you. Open a request in the requests channel.">

<p align="center">
<a href="https://discord.gg/yr6xXb5wQd"><img src="docs/readme/btn-key.svg" height="40" alt="Request a key on Discord"></a>
</p>

<img src="docs/readme/build.svg" width="100%" alt="Build. Install stable Rust with the MSVC toolchain, Visual Studio Build Tools with the Desktop development with C++ workload and Windows SDK, then run:">

```bash
cd hebnix_rs
cargo build --locked --release --bin hebnix
```

<img src="docs/readme/build-notes.svg" width="100%" alt="Good to know. The repository contains everything needed to build the application; local game files, private keys and Decal Studio testing payloads are not build prerequisites. Missing service keys disable only the corresponding authenticated services. The Modern UI requires the Microsoft Edge WebView2 Runtime on Windows. RLAPI uses the existing captured Rocket League WebSocket session; no Go build is required. Set $env:HEBNIX_BASE_DIR to use a different data directory while developing. There is also a more user friendly build.bat file.">

<img src="docs/readme/packaging.svg" width="100%" alt="Packaging.">

```bash
cd hebnix_rs
./package.ps1
```

<img src="docs/readme/extending.svg" width="100%" alt="Plugins and themes. See the plugin examples, theme examples, and documentation. Plugins can access WebSocket match history through hebnix.rlapi.enabled and hebnix.rlapi.matchhistory(). See the RLAPI plugin API.">

<p align="center">
<a href="hebnix_rs/examples/plugins"><img src="docs/readme/btn-plugin-examples.svg" height="40" alt="Plugin examples"></a>
<a href="hebnix_rs/examples/themes"><img src="docs/readme/btn-theme-examples.svg" height="40" alt="Theme examples"></a>
<a href="https://hebnix.com/docs"><img src="docs/readme/btn-docs.svg" height="40" alt="Documentation"></a>
<a href="docs/rlapi-plugin-api.md"><img src="docs/readme/btn-rlapi.svg" height="40" alt="RLAPI plugin API"></a>
</p>

<img src="docs/readme/logs.svg" width="100%" alt="Logs. hebnix.log and crash.txt are written beside the executable. Set RUST_LOG=debug for additional logging.">

<img src="docs/readme/platforms.svg" width="100%" alt="Platforms. Windows - Build from hebnix_rs/ directory Linux - Build from hebnix_rs/ directory (supports Hyprland, Wayland compositors, X11)">

<img src="docs/readme/quick-start.svg" width="100%" alt="Quick Start.">

**Windows**
```batch
build.bat
# or
cd hebnix_rs && cargo build --release
```

**Linux**
```bash
cd hebnix_rs
cargo build --release
```

<img src="docs/readme/linux.svg" width="100%" alt="Linux-Specific Features. Wayland support (wlr-layer-shell for overlays) X11 support (i3, Cinnamon, XFCE, MATE) evdev input handling Linux path handling (case-sensitive filesystems) Steam Proton and non-Steam shortcut (e.g. Slipstream) launcher integration AppImage packaging">

<img src="docs/readme/license.svg" width="100%" alt="License.">

<p align="center">
<a href="LICENSE.md"><img src="docs/readme/btn-license.svg" height="40" alt="LICENSE"></a>
</p>
