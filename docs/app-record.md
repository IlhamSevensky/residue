# App record: what belongs to one app

An app record is the list of files and settings that belong to one app. Two
features write it, in the same format:

- **[Uninstalling an app](uninstalling.md)** records the app right before its uninstaller
  runs, from the app's own entries. `origin` is `before_uninstall`.
- **[Recording an installation](install-recording.md)** records what an installer creates.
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
  "not_read": [],
  "unconfirmed": [],
  "installs": [
    {
      "started_at": "2026-12-20T09:00:00Z",
      "finished_at": "2026-12-20T09:04:00Z",
      "setup": "orbitcast-setup.exe",
      "setup_path": "C:\\Users\\Ann\\Downloads\\orbitcast-setup.exe",
      "version": "4.2.0",
      "complete": true,
      "automatic": true
    }
  ],
  "programs": ["C:\\Program Files\\Orbitcast\\orbitcast.exe"],
  "names": ["orbitcast", "orbitcastrecorder"]
}
```

| Field | Meaning |
|---|---|
| `app.id` | Stable between scans: `HKLM:64:<key>`, `HKLM:32:<key>`, `HKCU:64:<key>`, `STORE:<package family>`, `STEAM:<app id>`, `EPIC:<app name>`, or `RECORDED:<name>` for an installation that registered nothing |
| `app.source` | `classic`, `windows_installer`, `store`, `steam` or `epic` |
| `state` | `installed`; `uninstalling` (started, its end not seen yet); `awaiting_restart` with `booted_at`; `gone` with `without_uninstaller` |
| `items[].target` | The same `Target` as in a scan report: `file`, `folder`, `shortcut`, `reg_key`, `reg_value`, `service` or `task` |
| `items[].evidence` | Why it is the app's. Kinds for records: `uninstall_entry`, `install_folder`, `starts_app_program`, `named_after_app`, `points_to_app` and `named_after_program` are only true as long as Windows says the same,
so they are read again before anything is offered. `created_during_install`, `linked_during_install` (uses something that the installer made), `appeared_during_install` (new, but nobody saw who made it), `points_to_app` (names files in its install folder), `named_after_program` |
| `items[].used_by` | Other installed apps that use it as well |
| `items[].contents` | What a folder held when the record was made |
| `not_read` | Sources that could not be read, in plain words |
| `unconfirmed` | Optional. Items that were new during a recorded installation, but not seen being made by it. Never the app's own |
| `installs` | Optional. The recorded installations and updates, oldest first. An app with at least one counts as recorded |
| `programs` | Optional. Programs in the recorded folders. For a `RECORDED:` app they tell whether it is still there |
| `installs[].automatic` | Optional. The recording service saw it; nobody pressed Record |
| `installs[].setup_path` | Optional. Where the setup file was, so that it isn't taken for an app that uses the folders |
| `unseen` | Optional. Recorded on its own, and not looked at yet |
| `names` | Optional. What the app's folders and settings can be called, for another look after the uninstall |

## What it proves

`install_folder`, `starts_app_program` and `uninstall_entry` come from the app's own
entries. `created_during_install`, `linked_during_install` and
`appeared_during_install` come from a recording, which can be wrong about a thing, so
on their own they are at most a "Likely leftover". See
[`install-recording.md`](install-recording.md).

## Rules for writers

- List the outermost thing only: a folder the installer created, not each file in it.
- `file` and `reg_value` items may be recorded. Whether they can be removed is
  decided by the allow-list, not by the record.
- Join records with `AppRecord::add` and `take_over`: the same target gets both
  reasons, and is not listed twice.
- Write the file whole to a temporary name, then rename it over the old one.
- Adding an optional field keeps version 1. Changing what a field means, or
  removing one, needs a new `APP_RECORD_VERSION`.
