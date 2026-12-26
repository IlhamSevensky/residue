# Uninstalling an app

Residue starts the app's own uninstaller, waits for it, and then shows what it left.
What is left goes to Quarantine like any other removal ([Removal and Quarantine](removal-and-quarantine.md)).
One app at a time; there is no bulk uninstall.

## The steps

1. **Record.** Before anything starts, Residue writes down what belongs to the app
   ([app record](app-record.md)), because most of the signs disappear with the app.
2. **Uninstall.** The app's own uninstaller runs with its own windows. Residue never
   adds a silent switch, never ends an uninstaller and never restarts Windows.
3. **Look.** Whether the app is gone is for the installed apps to say, not for the
   uninstaller's answer.
4. **Review.** Only things on the record that are still there are shown.

| Kind of app | How it is uninstalled | How Residue knows it is done |
|---|---|---|
| Classic installer | The command in its Installed apps entry | The program, everything it started, then the entry |
| Windows Installer | `msiexec /x {product} /norestart` | The same |
| Store app | Windows, for the current user | Windows' answer |
| Steam game | `steam://uninstall/<id>`; Steam asks | Steam's manifest of the game |
| Epic game | Its registered command, or the launcher itself | The launcher's manifest of the game |

Shared parts that other apps need, such as Visual C++ runtimes, are listed but can't be
uninstalled here. The packages Windows itself is made of are not listed.

## Starting and waiting

- The command is read again right before it starts. If it is another one than the one
  the user saw, nothing is started.
- The program is looked up first. A path with spaces and no quotes can't start
  something else, and a bare name such as `MsiExec.exe` is only looked for in Windows'
  own folders.
- Many uninstallers copy themselves to a temporary folder, start the copy and end. So
  Residue follows everything the first program starts, through a Windows job object and
  the family tree of processes. A program that is not part of the uninstaller, such as a
  browser opened for a survey, is waited for ten seconds at most.
- **Stop waiting** leaves the uninstaller alone. Residue looks again when **Apps** is
  opened or when it starts.

## How it ended

| Installed apps say | And | Result |
|---|---|---|
| Gone | | Uninstalled, even if the uninstaller gave an error code |
| Gone or listed | Code 3010 or 1641, or new file changes in the app's folders wait for a restart | Restart needed. The review opens the next time Residue starts after it |
| Listed | | Not uninstalled, with the reason. Nothing is offered for removal |
| Can't be read | | Not uninstalled. Unreadable is never taken for gone; a game on an unplugged drive isn't either |

## What is shown afterwards

| Item | Label | Selected |
|---|---|---|
| Shortcuts, startup entries, tasks, services, App Paths that start the app | Safe to remove | Yes |
| The install folder, when no personal files are in it | Safe to remove | Yes |
| Data folders, an install folder with personal files, settings keys | Likely leftovers | No |
| What only an [install recording](install-recording.md) names | Likely leftovers | No |
| Anything another installed app uses | Protected, with that app's name | Never |

A settings key under `HKCU\Software` can be moved to Quarantine here, and only here: in a
normal scan it stays view-only. Folders one level deeper than a scan would touch
(`AppData\<maker>\<app>`) are allowed too, and only when the record names them. The
administrator helper gets the record and checks all of it again for itself.

A game's folder inside a Steam or Epic library belongs to the launcher and is never
offered.

## Without an uninstaller

When the uninstaller is missing, or was tried and the app is still listed, Residue can go
on without it. Then the app's own entry is offered as well, everything goes to
Quarantine, and all of it can be restored. It can't undo what only the uninstaller knew.

## What is kept

One file per app in `%LOCALAPPDATA%\Residue\apps`. Its state says `installed`,
`uninstalling`, `awaiting_restart` or `gone`. The app's folders also go into
`history.json`, so a scan months later still knows whose they were.

## Tests

`crates/cli/tests/uninstall.rs` builds and installs made-up apps on a throwaway Windows
machine: one with Inno Setup, one with WiX, one Store package, and some that end early,
fail, claim success, need a restart or change their command. It never touches an app it
didn't make.
