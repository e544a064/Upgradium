# Configuration format

Upgradium stores two JSON files in its data folder: `settings.json` and `apps.json`. Both are
written atomically and include a `schema` field for future migrations. You can edit them by hand
while Upgradium is closed.

## apps.json

```json
{
  "schema": 1,
  "apps": [
    {
      "id": "6f3a1b8c9d",
      "name": "Zen Browser",
      "owner": "zen-browser",
      "repo": "desktop",
      "install_dir": "C:\\Apps\\Zen",
      "asset_regex": "(?i)windows.*x64.*\\.zip$",
      "allow_prerelease": false,
      "tag_include": "^v?\\d",
      "tag_exclude": "nightly|beta|rc",
      "clean_install": false,
      "strip_root": true,
      "include": [],
      "exclude": ["(?i)\\.pdb$"],
      "allow_graceful_close": true,
      "relaunch": false,
      "predownload": null,
      "installed_version": "v1.0.21",
      "install_basename": null,
      "color": null
    }
  ]
}
```

| Field | Meaning |
| --- | --- |
| `owner`, `repo` | GitHub repository. The UI accepts a full URL and fills these in. |
| `install_dir` | Folder that receives the extracted archive. Created on first update. |
| `asset_regex` | Regex on release asset file names. Empty means any `.zip`, `.exe` or `.AppImage`. |
| `allow_prerelease` | Include GitHub pre-releases / release candidates. |
| `tag_include`, `tag_exclude` | Regexes applied to the release tag or title. Empty disables a filter. |
| `clean_install` | Remove files from the previous manifest that are absent in the new archive. |
| `strip_root` | Remove a shared top-level folder from the archive. |
| `include`, `exclude` | Regexes on relative archive paths. Empty include means everything. |
| `allow_graceful_close` | Send a polite close request when the app is running. |
| `relaunch` | Start the updated app again (best-effort detection). |
| `predownload` | `null` follows the global setting, `true`/`false` overrides it. |
| `installed_version` | Free-form version string used for update detection. |
| `install_basename` | Optional base name for single `.exe` / `.AppImage` assets; the asset extension is kept. `null` keeps the asset's own filename. |
| `color` | Reserved for future per-app accents. |

## settings.json

```json
{
  "schema": 1,
  "interval_minutes": 360,
  "check_on_start": true,
  "start_at_login": false,
  "start_hidden": true,
  "notifications": true,
  "notify_only_new": true,
  "predownload": false,
  "theme": "dark",
  "github_token": null,
  "onboarding_done": true,
  "backup_sets": 1,
  "fetch_icons": true,
  "log_level": "info"
}
```

`interval_minutes: 0` disables automatic checks (manual checks still work). `backup_sets` controls
how many `.upgradium/backups/` folders are kept per app.

## state.json

`state.json` is a cache and can be deleted safely. It contains per-app ETags, the last seen
release, the last check time, the last error and a record of any pre-downloaded archive.

## Schema versions and recovery

All three files and every install manifest contain a `schema` number. Upgradium migrates older
schemas automatically and backs up the previous files under `data/backups/` before doing so.
Missing fields are filled with defaults, so newer versions can read older files without changes.

If a file was written by a newer schema or is corrupted, the GUI asks whether to keep the
readable data (“Best effort”, which immediately rewrites the current format) or start from
scratch. In `--check` mode the best-effort path is used automatically after printing a warning.

Downgrades are not supported; unknown fields from a newer version are dropped when an older
binary saves the files.

## Installation metadata

Each managed folder contains a `.upgradium/` directory:

```text
.upgradium/
├── manifest.json     files installed by Upgradium, source, version, timestamp
└── backups/
    └── <timestamp>-<version>/
        └── ...        files replaced by the most recent update(s)
```

Upgradium refuses to extract entries into `.upgradium/`, onto absolute paths, through `..`, or via
symlinks.
