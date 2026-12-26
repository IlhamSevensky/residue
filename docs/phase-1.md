# Phase 1: read-only scanner

Phase 1 finds leftovers and explains them. It never changes the system.

## Milestones

- **1a, core and CLI.** Report model, protected rules, detectors, Windows
  readers and the `residue scan` command.
- **1b, app.** Slint Scan and Results screens (Option B "Bold" design), with
  Mica on Windows 11, light and dark themes, and reduced motion when Windows
  turns animations off. Done on staging: Scan, Results and About screens, Export
  report, scan ring icon (amber "S" badge on staging builds).
- **1c, calibration.** Run on real PCs and tune the rules until no protected or
  still-used item is ever offered.

## Done in 1a so far

| Source | Proof when |
|---|---|
| `Run` / `RunOnce` values | The program the value starts is missing |
| Uninstall entries | The uninstaller is missing (or its Windows Installer product is no longer registered) and the install folder is empty or missing |
| Services | The service program (or `ServiceDll` for svchost services) is missing |
| Scheduled tasks | Every action starts a program that is missing (tasks with other kinds of actions are skipped) |
| App Paths entries | The program the entry points to is missing |
| SharedDLLs counters | The counted file is missing |
| "Open with" entries | Every command starts a program that is missing |
| Font entries | The font file (given as a full path) is missing |
| Shortcuts (Start menu, desktop, Startup folders) | The target is missing, or an advertised shortcut's Windows Installer product is no longer registered |

Weak findings ("Possible leftovers", never preselected):

| Source | Shown when |
|---|---|
| Folders in Program Files, ProgramData, AppData (Roaming, Local, LocalLow) | Nothing alive lives inside and the name matches no app or publisher |
| `%LOCALAPPDATA%\Packages` | The Store app is no longer installed for this user |
| Keys under `HKCU\Software` | The name matches no app or publisher |

Likely leftovers (`strong`, never preselected):

| Source | Shown when |
|---|---|
| Owner history | A folder an installed app used in an earlier scan stays after that app is uninstalled |
| File types in `HKCU\Software\Classes` | Every command starts a program that is missing |

The owner history is kept in `%LOCALAPPDATA%\Residue\history.json`
(`Residue Staging` for staging builds) and never leaves the PC.

## Still to do in 1a

- Sounds
- Known-folder roots read from Windows instead of environment variables

## Report format

`residue scan --json` prints a report with `schema_version: 1`, `tool_version` and `channel` (`staging` or `prod`). Each finding has
an `id`, a `target` (tagged by `kind`: `file`, `folder`, `shortcut`, `reg_key`,
`reg_value`, `service` or `task`), an `app_guess`, a `class`, a `score`,
`would_preselect`, the `evidence` list, a plain-language `verdict`, and
`protected` (the reason, or null). `coverage` says which sources were read, read
in part, or skipped and why.
