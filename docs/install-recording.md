# Recording an installation

Residue can write down what an installer adds to a PC, so that nothing has to be
guessed when the app is removed later. It only runs when someone starts it: there is
no service, no driver and no startup entry.

## What happens

1. The user picks a setup file, or chooses "Install another way" (a game launcher,
   an app copied by hand).
2. Windows asks once for administrator permission. A second copy of Residue then
   listens to Windows' own change reports (Event Tracing for Windows). It changes
   nothing and ends with the recording, or when the app is gone.
3. Residue looks at the places installers use and keeps the names (`baseline`).
4. The setup starts the way a double-click does, with its own questions.
5. The user presses **Finish recording**. Residue looks again, compares, and saves one
   [app record](app-record.md) per app.

Without permission, steps 3 to 5 still work. Residue then can't tell who made what.

## Two sources

| | Before and after | Change reports |
|---|---|---|
| Tells | what is new | which program made it |
| Needs an administrator | no | yes |
| Survives a restart | yes | up to the restart |
| Module | `baseline.rs` | `residue-winsys::trace`, `ledger.rs` |

Three kernel providers are read: processes, files and the registry. Only names,
paths and process numbers are kept, never contents. Reports of the registry carry
names relative to an open key, so opens and closes of keys are read too; without them
almost no new key could be named.

## Whose work it is

The installation's own processes are (`Ledger::crew`):

- the setup, everything it starts, and the same program started again as administrator
- programs that the setup just put on the PC, such as the app opened for the first time
- Windows Installer's service, unless another program uses it at the same time

Not counted: programs of apps that were installed before (a browser that the setup
opens), and Windows' own programs that were not started for it. When no setup file was
picked, the process that wrote the new line in Installed apps leads to the rest.

## What goes where

| In the record | When |
|---|---|
| `items` | made by the installation, linked to something it made, in the folder that the app's own line in Installed apps names, or new and with the app's name |
| `unconfirmed` | new, and nobody saw who made it, or Windows Installer was shared |
| left out | made by another program, or in Temp, the Windows folder or a Microsoft folder |

Only the outermost thing is listed. A folder that holds many apps, such as
`%LOCALAPPDATA%\Programs`, is never one app's own, even when it is new.

An update of an installed app, or the same version installed again, adds to that
app's record. A setup that installs two apps makes two records; what lies outside both
of their folders names the other app in `used_by`.

## What a scan does with it

- **The app is installed, or Residue can't tell:** what is on its record belongs to it,
  so it isn't shown as a leftover, whatever it is called.
- **The app is gone:** what is still there is a **Likely leftover** with the reason. A
  recording can be wrong about a thing, so on its own it never makes anything
  **Safe to remove**, and nothing starts selected because of it.
- `unconfirmed` items change nothing in a scan.

The protected rules, the check that no other app uses it, the allow-list and
Quarantine are the same as for every other finding. Single files and settings outside
`HKCU\Software` can be recorded and viewed, but not removed.

An app without a line in Installed apps is known by the programs in its recorded
folders. It counts as gone only when all of them are.

## Restart, crash, two at once

`recording\active.json` is written before the setup starts and `recording\seen.json`
about every ten seconds. After a restart, Residue doesn't open by itself; the next
time it is opened it offers to finish or discard the recording. Finishing compares
before and after, and uses what was seen up to the interruption. The record then says
that it isn't complete.

Only one recording runs at a time for each person. When one was ended by force, Windows
may still be listening for it; Residue stops that the next time it starts. Another installation in the meantime is told apart
by its processes. When both use Windows Installer that can't be done, and what
Windows Installer made is confirmed only when it has the app's name.

## Files

All in `%LOCALAPPDATA%\Residue` (`Residue Staging` for staging builds):

| File | Version | |
|---|---|---|
| `recording\active.json` | `ACTIVE_VERSION` 1, with a baseline (`BASELINE_VERSION` 1) | deleted when the recording ends |
| `recording\seen.json` | goes with `active.json` | deleted when the recording ends |
| `apps\*.json` | `APP_RECORD_VERSION` 1 | until the user deletes the recording |

**Delete recording** removes the record only. Nothing leaves the PC.

## Limits

- Changes that Windows itself makes for an app later, such as its cache of icons,
  are not recorded.
- An app installed before Residue can't be recorded afterwards.
- Store apps are not recorded: Windows removes them with their data.
- What an app creates after the recording ended is found the usual way, by name.
- If very much happens at once Windows can drop reports. The record then says so.
