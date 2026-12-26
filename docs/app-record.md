# App record: what belongs to one app

An app record is the list of files and settings that belong to one app. Two
features write it, in the same format:

- **[Uninstalling an app](uninstalling.md)** records the app right before its uninstaller
  runs, from the app's own entries. `origin` is `before_uninstall`.
- **Recording an installation** (still being built) records what an installer creates.
  `origin` is `install_recording`.

The review after an uninstall reads it: only things on the record can be shown as
what that app left behind. The types are in `crates/core/src/app.rs`.

## Where it is

`%LOCALAPPDATA%\Residue\apps\<name>-<number>.json` (`Residue Staging` for staging
builds), one file per app. `AppRecord::file_name(id)` gives the name. Records never
leave the PC.

A normal program running as the user can change these files. So a record says what
to *look at*, never what may be removed: every item goes through the protected
rules, the check that no installed app uses it, and the allow-list again.

## Format, version 1

```json
{
  "record_version": 1,
  "tool_version": "0.0.0-staging+abc1234",
  "app": {
    "id": "HKLM:64:Orbitcast_is1",
    "name": "Orbitcast Recorder",
    "publisher": "Orbitcast Labs",
    "version": "4.2.1",
    "source": "classic",
    "all_users": true
  },
  "origin": "before_uninstall",
  "recorded_at": "2026-12-26T14:00:00Z",
  "state": "installed",
  "items": [
    {
      "target": { "kind": "folder", "path": "C:\\Program Files\\Orbitcast" },
      "evidence": [
        { "kind": "install_folder", "detail": "Orbitcast Recorder is installed in it" }
      ],
      "used_by": ["Orbitcast Player"],
      "contents": { "bytes": 1300234240, "files": 812, "personal": 0, "cloud": 0, "complete": true }
    }
  ],
  "not_read": []
}
```

| Field | Meaning |
|---|---|
| `app.id` | Stable between scans: `HKLM:64:<key>`, `HKLM:32:<key>`, `HKCU:64:<key>`, `STORE:<package family>`, `STEAM:<app id>`, `EPIC:<app name>`, or `RECORDED:<name>` for an installation that registered nothing |
| `app.source` | `classic`, `windows_installer`, `store`, `steam` or `epic` |
| `state` | `installed`; `uninstalling` (started, its end not seen yet); `awaiting_restart` with `booted_at`; `gone` with `without_uninstaller` |
| `items[].target` | The same `Target` as in a scan report: `file`, `folder`, `shortcut`, `reg_key`, `reg_value`, `service` or `task` |
| `items[].evidence` | Why it is the app's. Kinds for records: `uninstall_entry`, `install_folder`, `starts_app_program`, `named_after_app`, `created_during_install` |
| `items[].used_by` | Other installed apps that use it as well |
| `items[].contents` | What a folder held when the record was made |
| `not_read` | Sources that could not be read, in plain words |

## Rules for writers

- List the outermost thing only: a folder the installer created, not each file in it.
- `file` and `reg_value` items may be recorded. Whether they can be removed is
  decided by the allow-list, not by the record.
- Join records with `AppRecord::add` and `take_over`: the same target gets both
  reasons, and is not listed twice.
- Write the file whole to a temporary name, then rename it over the old one.
- Adding an optional field keeps version 1. Changing what a field means, or
  removing one, needs a new `APP_RECORD_VERSION`.
