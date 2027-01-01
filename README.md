<div align="center">

<img src="docs/readme/hero.svg" width="100%" alt="Your favourite Rocket League mods. Freeplay checkpoints, custom cars, decals, balls, boosts and plugins in one open-source launcher.">

<a href="https://hebnix.com/download"><img src="docs/readme/btn-windows.svg" height="40" alt="Download for Windows"></a>
<a href="https://hebnix.com/download"><img src="docs/readme/btn-linux.svg" height="40" alt="Download for Linux"></a>
<a href="https://github.com/HebnixRL/Hebnix-Public"><img src="docs/readme/btn-source.svg" height="40" alt="View source"></a>
<a href="docs/troubleshooting.md"><img src="docs/readme/btn-help.svg" height="40" alt="Installation help"></a>

<a href="https://moonpkg.github.io/cli/app/?type=github&repo=HebnixRL/Hebnix-Public"><img src="docs/readme/btn-moon.svg" height="40" alt="Install with moon"></a>

Hebnix serves as an intelligent gateway to Rocket League's Stats API, Configuration Files, game files and plugins.\
The purpose is to consolidate several Rocket League Quality of Life tools into 1 platform that is simple to work with, user friendly and feature rich.

[Website](https://hebnix.com) | [Plugins](https://hebnix.com/plugins) | [Download](https://hebnix.com/download) | [Developer Documentation](https://docs.hebnix.com) | [Discord](https://discord.gg/yr6xXb5wQd)

</div>

## Access to our Rank API data

2.2.0 will include an additional method of authentication in accessing our Rank API. Although Hebnix will compile without the key, you will require a key to access it.
You can get a key by requesting one on our [Discord Server](https://discord.gg/yr6xXb5wQd) and it will be DMed to you. Open a request in the requests channel.

## Build

Install stable Rust with the MSVC toolchain, Visual Studio Build Tools with the **Desktop development with C++** workload and Windows SDK, then run:

    cd hebnix_rs
    cargo build --locked --release --bin hebnix

The repository contains everything needed to build the application; local game files, private keys and Decal Studio testing payloads are not build prerequisites. Missing service keys disable only the corresponding authenticated services.

The Modern UI requires the Microsoft Edge WebView2 Runtime on Windows.

RLAPI uses the existing captured Rocket League WebSocket session; no Go build is required.

Set `$env:HEBNIX_BASE_DIR` to use a different data directory while developing.

There is also a more user friendly build.bat file.

## Packaging

    cd hebnix_rs
    ./package.ps1

## Plugins and themes

See the [plugin examples](hebnix_rs/examples/plugins), [theme examples](hebnix_rs/examples/themes), and [documentation](https://hebnix.com/docs).

Plugins can access WebSocket match history through `hebnix.rlapi.enabled` and `hebnix.rlapi.matchhistory()`. See [the RLAPI plugin API](docs/rlapi-plugin-api.md).

## Logs

`hebnix.log` and `crash.txt` are written beside the executable. Set `RUST_LOG=debug` for additional logging.

## Platforms

- **Windows** - Build from `hebnix_rs/` directory
- **Linux** - Build from `hebnix_rs/` directory (supports Hyprland, Wayland compositors, X11)

## Quick Start

### Windows
```batch
build.bat
# or
cd hebnix_rs && cargo build --release
```

### Linux
```bash
cd hebnix_rs
cargo build --release
```

## Linux-Specific Features

- Wayland support (wlr-layer-shell for overlays)
- X11 support (i3, Cinnamon, XFCE, MATE)
- evdev input handling
- Linux path handling (case-sensitive filesystems)
- Steam Proton and non-Steam shortcut (e.g. Slipstream) launcher integration
- AppImage packaging

## License

[LICENSE](LICENSE.md)
