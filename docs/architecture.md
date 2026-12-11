# Architecture

```text
crates/upgradium-core     headless update engine (library)
crates/upgradium          GUI, tray, scheduler wiring (binary)
assets/                   icon master + generated icons + fonts + licenses
packaging/                Linux desktop file and macOS Info.plist
tools/make_icons.py       deterministic icon generation
.github/workflows/        CI and release pipeline
```

## Threads

- **Main thread:** eframe/egui. `App::logic` runs even while the window is hidden and is
  responsible for polling the tray, worker events and single-instance activation. `App::ui`
  draws the library, settings, edit form and dialogs.
- **Worker thread:** owns configuration snapshots, the GitHub client, the ETag/state cache and
  the install pipeline. It accepts commands over an `mpsc` channel and emits events back.
- **Short-lived threads:** avatar downloads and the release-preview request in the add/edit form.

## Check flow

1. `GET /repos/{owner}/{repo}/releases?per_page=30` with `If-None-Match`.
2. Ignore drafts, optionally pre-releases, then apply tag include/exclude regexes.
3. Pick the newest release by lenient semver, falling back to `published_at`.
4. Match assets with the configured regex and score them by platform/architecture keywords.
5. Store the chosen release + asset in `state.json` and notify once per app+version.
6. Optionally pre-download the archive into `cache/<app-id>/<tag>/`.

## Install flow

1. Download (or reuse a pre-downloaded) zip, exe or AppImage, verifying the size.
2. For zips: validate every entry (no absolute paths, no `..`, no symlinks, size/count caps,
   reserved `.upgradium/` path rejected), then extract into `.upgradium/staging-*` with root
   stripping and include/exclude regexes.
   For single `.exe` / `.AppImage` assets: resolve the target name (optional basename, extension
   preserved), copy the file into the same staging area, and mark it executable on Unix.
3. Check running processes inside the install folder; optionally request a polite close and wait.
4. Move replaced files into `.upgradium/backups/<timestamp>-<tag>/`, then move staged files into
   place. Any error reverses the journal and restores the originals.
5. Write `manifest.json`, prune old backups, update `installed_version`, optionally relaunch and
   notify.

## Self-update

An app is treated as Upgradium itself when its install folder is the one Upgradium runs from and
its name, owner, repository or id mentions `upgradium`: the executable's parent on Windows/Linux
(or the `$APPIMAGE` parent), or the folder holding the running `.app` bundle on macOS. Requiring
both the folder and the identity keeps another app in a shared folder from being mistaken for
self.

1. Download and stage the same platform artifact used for a normal install.
2. Windows/Linux: replace the executable or AppImage in place (the previous file is backed up),
   then offer **Restart now**. `--relaunch-after <pid>` waits for the old process to exit before
   the new instance takes the single-instance lock. For AppImages, set a stable executable name
   so autostart and shortcuts keep pointing at the replaced file.
3. macOS: extract the staged `.app`, then a small `/bin/sh` helper waits for Upgradium to exit,
   moves the old bundle into `.upgradium/backups`, moves the new bundle into place and opens it.
   If the swap fails, the helper restores the old bundle.
4. On the next start the stored self app version is reconciled with the running binary version.
5. Self updates are excluded from **Update all** and from tray update counts; they always require
   an explicit restart.

## Single instance

A lock file in the data folder is held with an OS file lock. A second launch writes a
`show.request` marker and exits; the primary instance polls the marker from `App::logic` and
raises its window. This avoids platform-specific IPC dependencies.

## Platform integration

| | Windows | Linux | macOS |
| --- | --- | --- | --- |
| Tray | `tray-icon` / Shell_NotifyIcon | `tray-icon` with KSNI (D-Bus) | `tray-icon` / NSStatusItem |
| Notifications | WinRT toast with a registered AUMID | `org.freedesktop.Notifications` | NSUserNotification |
| Autostart | `HKCU\...\CurrentVersion\Run` | `~/.config/autostart/*.desktop` | LaunchAgent plist |
| Close request | `WM_CLOSE` to the app's windows | `SIGTERM` | `SIGTERM` |

All integration code is small and lives in `upgradium-core` (autostart, process, platform) or the
binary (tray, notify), gated by `cfg`.
