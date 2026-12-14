# Upgradium

**Upgradium is a portable desktop app updater for Windows, Linux and macOS**, inspired by
[Obtainium](https://github.com/ImranR98/Obtainium). It tracks the GitHub releases of the apps you
use — or a vendor's “latest download” URL — tells you when something new is available, and installs
the portable release for you - only after you approve it.

![Upgradium library](docs/screenshot-library.png)

## What it does

- Lives in the system tray. Starts with your session (optional) without opening a window.
- Checks every tracked app on a configurable interval and notifies you once per update,
  e.g. **“3 new updates”**.
- Optionally pre-downloads updates in the background so installing is instant.
- Installs only when you click **Update** (or **Update all** in the updates-only view).
- Can update itself: add the Upgradium repository like any other app (the entry is recognized by
  its install folder and a name/owner/repo mentioning `upgradium`; AppImage users should set a
  stable executable name such as `Upgradium`). After a self-update it offers **Restart now**, and
  the tray keeps a **Restart to update** action until you restart.
- Extracts release zips or copies single `.exe` / `.AppImage` assets into the folder you chose,
  keeps a backup, and rolls back if anything goes wrong.
- Optionally renames a single-file executable to a stable name (for example `yt-dlp.exe` or
  `MyApp.AppImage`), keeping its extension.
- Detects a running app before updating. It can ask the app to close politely; otherwise it skips
  the app during “update all” and reports the failure afterwards.
- Never runs installers, never deletes unrelated files (unless you enable **clean install**), and
  stores everything locally — no account, no telemetry.

## Features

- GitHub release tracking with ETag caching and optional personal access token support.
- Direct “latest download” URLs (for example VS Code's `sha/download` link): the version is read from
  the response file name or final URL, or from an optional separate version URL (plain text or JSON),
  with a custom pattern.
- Project icons from the README or repository (icons/logos/Tauri icons), falling back to the owner's
  GitHub avatar.
- Stable-only by default; opt into pre-releases, release-tag regex filters and asset-name regexes.
- Platform-aware asset selection when several files match, preferring the platform-appropriate
  artifact (zips on Windows/macOS, AppImages on Linux) and zips over single executables elsewhere.
- Dark/light Material-inspired UI with search, an “Updates only” filter and per-app cards.
- Merge or clean install, include/exclude path filters, top-level folder stripping.
- Backups of replaced files with rollback on failure.
- Single-instance behaviour: launching Upgradium again brings the existing window to the front.
- Portable by default: settings, cache, logs and backups live in `data/` next to the executable
  (or next to the `.AppImage` / in the OS data folder when that location is read-only).

## Install

Download the artifact for your platform from the [releases page](../../releases):

| Platform | Artifact |
| --- | --- |
| Windows x64 | `Upgradium-<version>-windows-x64.zip` — extract anywhere and run `upgradium.exe` |
| Linux x64 | `Upgradium-<version>-x86_64.AppImage` — `chmod +x` and run |
| macOS universal | `Upgradium-<version>-macos-universal.zip` — unzip and open `Upgradium.app` |

The builds are not code-signed. On Windows, SmartScreen may warn; on macOS, approve the app in
**System Settings → Privacy & Security → Open Anyway**. On GNOME, install the AppIndicator
extension so the tray icon is visible.

## First run

The window opens automatically the first time (and whenever no app is configured). Click
**+ Add app**, paste a GitHub repository URL, choose the installation folder, optionally narrow
the release/asset filters, and press **Add app**. Press **Detect release** first to see which
release and asset Upgradium would pick.

Upgradium is not a package manager: it works best with portable applications distributed as zip
archives, single executables or AppImages. `.tar.gz`, installers and package-manager apps are out
of scope for this version.

## Where data lives

| Situation | Location |
| --- | --- |
| Windows / portable | `data/` next to `upgradium.exe` |
| Linux AppImage | `Upgradium.data/` next to the `.AppImage`, else `~/.local/share/upgradium` |
| macOS app bundle | `~/Library/Application Support/Upgradium` |
| Read-only install location | OS data folder |

Use `--data-dir <path>` to override or `--check` to run a headless update check.

```text
data/
├── settings.json     global preferences
├── apps.json         tracked apps
├── state.json        last seen releases, ETags, cached downloads
├── cache/            downloaded archives and avatars
├── icons/            cached repository avatars
└── logs/             upgradium.log
```

Each installation folder gets a `.upgradium/` metadata directory containing the installed file
manifest and backups of replaced files.

## Data compatibility

`settings.json`, `apps.json`, `state.json` and install manifests carry a `schema` version.
Upgradium reads older schemas by migrating them (with a copy in `data/backups/`), and additive
fields are filled with defaults automatically.

If a file was written by a newer Upgradium or cannot be parsed, the app offers:

- **Best effort** — keep whatever could be read and immediately rewrite all data in the current
  format (the previous files are copied to `data/backups/` first).
- **Start from scratch** — reset settings and the tracked-app list; installed apps and their
  folders are left untouched.

Downgrades are not supported: newer fields are dropped when an older binary rewrites the files.

## Build from source

Requirements: Rust 1.95+ and the platform toolchain (MSVC on Windows, Xcode command line tools on
macOS, X11/Wayland development headers on Linux).

```sh
cargo build --release
cargo test --workspace
```

Linux build packages on Ubuntu 22.04:

```sh
sudo apt-get install libxkbcommon-dev libwayland-dev libx11-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libgl1-mesa-dev libegl1-mesa-dev pkg-config
```

See [docs/building.md](docs/building.md) for the release pipeline and
[docs/app-format.md](docs/app-format.md) for the configuration file format.

## Security model

- Downloads are HTTPS-only, validated zip entries (no absolute paths, `..`, symlinks or zip
  bombs) and size-capped.
- Upgradium never executes downloaded content. Relaunching starts a file already installed in the
  target folder, and a self-update only replaces Upgradium's own files after you confirm a restart.
- GitHub API requests are made to `api.github.com`; avatars are fetched from GitHub and cached
  locally. Nothing else is contacted.
- The optional GitHub token is stored in `settings.json` with a warning; use a fine-grained token
  with read-only access.

## Limitations

- Windows notifications from a portable executable depend on the system notification settings.
  If a toast is suppressed, the tray menu/tooltip and the in-app status still report updates.
- Release digests are stored but checksum verification is not enforced yet.
- Only portable zip archives and single `.exe` / `.AppImage` assets are installed; installers,
  `.dmg`, `.deb`, `.rpm` and package-manager apps are out of scope for this version. Single-file
  assets are copied into the installation folder, not executed, so installer-style executables will
  not work.
- Self-update needs write access to Upgradium's own installation folder; from a read-only location,
  install the new release manually. The running version is replaced on disk immediately, but you
  always choose when to restart, and a backup of the previous build is kept.
- macOS builds are ad-hoc signed and not notarized.
- Linux AppImage needs a working GL/X11/Wayland stack and, on GNOME, the AppIndicator extension
  for the tray icon.

## License

Upgradium is free software licensed under the **GNU General Public License v3.0 or later**.
See [LICENSE](LICENSE). The bundled Inter font is licensed under the SIL Open Font License; see
[assets/licenses](assets/licenses).
