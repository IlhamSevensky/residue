# How scanning works

A scan finds leftovers and explains them. It never changes anything on the PC.

Residue first works out what is still in use: installed apps (including Steam, Epic
and Store apps), services, tasks, shortcuts, startup entries and running programs. What
is left over gets a label by how strong the evidence is.

| Label in the app | `class` in a report | Selected at first |
|---|---|---|
| Safe to remove | `proof` | Yes |
| Likely leftovers | `strong` | No |
| Possible leftovers | `weak` | No |
| View only | `proof`, with `view_only` filled in | Never |
| Protected | any, with `protected` filled in | Never |

## Safe to remove

The thing it points to was checked and is gone.

| Source | When |
|---|---|
| `Run` / `RunOnce` values | The program the value starts is missing |
| Installed apps entries | The uninstaller is missing (or its Windows Installer product is no longer registered) and the install folder is empty or missing |
| Services | The service program (or `ServiceDll` for svchost services) is missing |
| Scheduled tasks | Every action starts a program that is missing (tasks with other kinds of actions are skipped) |
| App Paths entries | The program the entry points to is missing |
| SharedDLLs counters | The counted file is missing |
| "Open with" entries | Every command starts a program that is missing |
| Font entries | The font file (given as a full path) is missing |
| Shortcuts (Start menu, desktop, Startup folders) | The target is missing, or an advertised shortcut's Windows Installer product is no longer registered |

A path only counts as missing when it is a plain local path on a fixed drive and
Windows says it does not exist. Anything unreadable, on a removable or network drive,
or started through a script is never **Safe to remove**.

## Likely leftovers

| Source | When |
|---|---|
| Residue's own history | A folder that an installed app used in an earlier scan is still there after that app was uninstalled |
| File types in `HKCU\Software\Classes` | Every command starts a program that is missing |

The history is kept in `%LOCALAPPDATA%\Residue\history.json` (`Residue Staging` for
test builds) and never leaves the PC.

## Possible leftovers

| Source | When |
|---|---|
| Folders in Program Files, ProgramData and AppData (Roaming, Local, LocalLow) | Nothing in use lives inside and the name matches no app or publisher |
| `%LOCALAPPDATA%\Packages` | The Store app is no longer installed for this user |
| Keys under `HKCU\Software` | The name matches no app or publisher |

These can be wrong. The folder may belong to a portable app, or hold saved games. That
is why they start folded, and why a folder can be selected only after its details were
viewed. Those under 1 MB (or settings only) have a section of their own. A folder that
changed in the last 30 days is marked **Recently changed**.

## Protected

Some places are never offered, whatever the evidence: the Windows folder, the Program
Files and profile roots, `SOFTWARE\Microsoft`, `SOFTWARE\Classes` and policies,
Windows' own scheduled tasks, a list of system folder names, and components that many
apps share, such as CEF, Unity or Unreal Engine. They are shown with the reason.

## Report format

`residue-cli scan --json` prints a report with `schema_version: 1`, `tool_version` and
`channel` (`staging` or `prod`). Each finding has an `id`, a `target` (tagged by `kind`:
`file`, `folder`, `shortcut`, `reg_key`, `reg_value`, `service` or `task`), an
`app_guess`, a `class`, a `score`, `would_preselect`, the `evidence` list, a
plain-language `verdict`, `protected` (the reason, or null) and, when Residue lists the
item but can't remove it, `view_only` (the reason). `coverage` says which
sources were read, read in part, or skipped and why.

[`sample-report.json`](sample-report.json) is a made-up example. A real report lists
apps and folders on the PC it was made on, so look through it before you share it.
