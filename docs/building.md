# Building and releasing

## Local development

```sh
cargo build
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Formatting is maintained manually; this project does not use rustfmt, so `cargo fmt` is not part of the build or CI.

The debug build writes its data to `<target>/debug/data` unless you pass
`--data-dir <path>`. A headless check is available for automation:

```sh
cargo run -- --check --data-dir ./testdata
```

## Platform prerequisites

### Windows

Rust with the MSVC toolchain and Visual Studio Build Tools (Desktop C++ workload) for the
resource compiler. `crates/upgradium/build.rs` embeds `assets/icons/upgradium.ico` plus version
metadata into the executable with `winresource`.

### Linux

The egui/winit stack needs X11/Wayland and GL development headers:

```sh
sudo apt-get install libxkbcommon-dev libwayland-dev libx11-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libgl1-mesa-dev libegl1-mesa-dev pkg-config
```

The tray uses StatusNotifierItem (KSNI) directly over D-Bus, so there is no GTK/AppIndicator
dependency. GNOME needs the AppIndicator extension to show the icon.

### macOS

Xcode command line tools. Universal builds use `aarch64-apple-darwin` and
`x86_64-apple-darwin` plus `lipo`.

## Release artifacts

The release workflow (`.github/workflows/release.yml`) runs on `v*` tags and produces:

| Job | Output |
| --- | --- |
| Windows | `Upgradium-<version>-windows-x64.zip` (single portable exe + licenses) |
| Linux | `Upgradium-<version>-x86_64.AppImage` |
| macOS | `Upgradium-<version>-macos-universal.zip` (`Upgradium.app`, ad-hoc signed) |

The AppImage is assembled from an `AppDir` containing the binary, a `.desktop` file and PNG icons.
The macOS bundle is assembled manually from `packaging/macos/Info.plist`; the version is injected
from the tag.

## Icons

All icon sizes are generated from one master image with:

```sh
python tools/make_icons.py
```

The script requires Pillow and writes PNGs, a multi-size `.ico`, an `.icns`, a colour tray icon
and a monochrome macOS template icon into `assets/icons/`. Replace
`assets/icons/upgradium-master.png` (or edit the drawing code) and rerun it to rebrand.

## Headless checking

`upgradium --check` loads the same configuration, performs one GitHub check per app, updates the
ETag cache and prints a summary. It is useful for smoke-testing the engine without a display:

```text
Upgradium 0.1.0 — checking 1 app(s)
  bat                          update available: v0.27.0 (bat-v0.27.0-x86_64-pc-windows-msvc.zip, 3.8 MB)
GitHub API: 56/60 requests left (resets in 40 min)
```
