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
   uninstaller's answer. Then Residue looks once more for folders and settings with the
   app's name, because some are only made on first use or by the uninstaller itself.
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

Some classic installers also add a small Store package, for example for a menu in
Explorer. Its programs are in the app's own folder, so it is a part of that app and is
not listed. It is listed only when the app itself is gone and the package stayed.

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
| Gone, but another entry of the same app is there | | The app is still installed. Its name is shown, and nothing is offered until that one is gone too |
| Gone or listed | Code 3010 or 1641, or new file changes in the app's folders wait for a restart | Restart needed. The review opens the next time Residue starts after it |
| Listed | | Not uninstalled, with the reason. Nothing is offered for removal |
| Can't be read | | Not uninstalled. Unreadable is never taken for gone; a game on an unplugged drive isn't either |

Another entry is the same app when it is a Store package whose programs are in the app's
folder, or when it has the same name and comes from another place (Windows, the Store,
Steam or Epic), has exactly the same name, or is in the same folder. Another version in a
folder of its own, such as 1.0 next to 2.0, doesn't hold the review back; what the two
share is protected.

## What is shown afterwards

| Item | Label | Selected |
|---|---|---|
| Shortcuts, startup entries, tasks, services, App Paths that start the app | Safe to remove | Yes |
| The install folder, when no personal files are in it | Safe to remove | Yes |
| The empty folder that the app's folder was in | Safe to remove | Yes |
| Data folders, an install folder with personal files, settings keys | Likely leftovers | No |
| What only an [install recording](install-recording.md) names | Likely leftovers | No |
| The same, a folder or settings key with neither the app's nor its maker's name | Possible leftovers | No |
| The empty Start menu folder that its shortcuts were in | Safe to remove | Yes |
| What [names the app's folder or its program](#what-names-the-app), settings for everyone among it | Likely leftovers | No |
| Other single files, other settings for everyone (`HKLM`), folders outside the usual places | View only | Never |
| Anything another installed app uses | Protected, with that app's name | Never |
| Folders and settings that an app or program with a similar name may use too | Possible leftovers, with that name | Never |
| The folder or settings key with the maker's own name, while another app of that maker is installed | Protected, with that app's name | Never |
| Tasks and services Residue could not restore | View only | Never |
| Another app that the same setup installed, with its services, tasks and folders | Protected while that app is installed | Never |
| What starts a program in a folder that stays | Protected | Never |
| Names that many apps share: link types such as `mailto` or `tel`, `SquirrelTemp` | Protected | Never |

A folder also stays while a service, scheduled task, shortcut, startup entry or running
program has its files in it, and the reason says which one.

### Similar names

The app is known to have had these folders and settings, so another name that is alike
isn't enough to keep them. Residue asks whether the other one can be what uses them:

| What has a similar name | The app's folder |
|---|---|
| Something with exactly that name, such as a portable copy | Protected |
| An app of the same maker that has no folder or settings of its own | Protected |
| An app of the same maker that has | Possible leftover |
| An app of another maker whose own folder or settings aren't found | Possible leftover |
| An app of another maker that has them | Likely leftover |
| A portable program or a service with that name, whose file names another maker | Possible leftover |
| The same, whose file names the same maker or none | Protected |
| A service, task or shortcut that only starts an installed app with another name | Likely leftover |

The folder that the app's own entry says it was installed in is only held by a name while
nobody knows where the other app is. "zephyrnote-updater" is treated like "Zephyrnote".

A [recording](install-recording.md) shows who made something, not who uses it now. So it
only changes these answers from protected to **Possible leftover**: an app of the same maker
that has no folder of its own, a program with that name that names no maker when the maker's
folder came with the setup, and a folder in the data of another app, such as a plugin.

A maker's folder with the app's folder in it is one line. It is as sure as the least sure
thing in it, and stays when something in it stays.

The review also lists components, file types and Explorer menu entries that start a program
or DLL in the app's own folder, once that is gone. They are **Likely leftovers**, never
selected at first, and go to Quarantine as a whole. The name alone is never a reason.

### What names the app

Windows keeps things about each app in keys of its own. Two things show that one of them is
only the removed app's, and both are asked again when the review opens and right before
anything is moved:

| Proof | What it is asked of |
|---|---|
| Every file it names is in the folder that the app's own entry said it was installed in, and nothing else here uses that folder | Compatibility settings, names that Explorer remembers (`MuiCache`), event log sources, shared file counters (`SharedDLLs`), firewall rules |
| Its texts name that folder and no folder of an installed app | Settings for everyone: `SOFTWARE\<app>` and `SOFTWARE\<maker>\<app>`, 64-bit and 32-bit |
| It is named after a program in that folder, and no other program here has that file name | "Open with" (`Classes\Applications`), `LocalDumps`, network tracing, crash reports (`CrashDumps\<program>.<number>.dmp`) |
| Every file type it names is the app's, starts nothing outside that folder, and nothing else is in the key | File extensions (`Classes\.zeph`), for everyone and for the user together |
| It leads to the settings with the app's and its maker's name | The app's line in the list for default apps (`RegisteredApplications`) |

An extension that Windows or another app knew before has more in it, such as `Content Type`
or a preview, and stays. So do extensions that many apps open, such as `.jpg` and `.docx`,
whoever registered them. All extensions of an app are one line in every list, and are moved,
restored and counted as one. The files with these extensions are never touched.

The programs are those with the app's name or whose file names the app's maker, so what
comes with an app, such as a `python.exe`, proves nothing. Settings for everyone are looked
up by name after the uninstall, also without a recording. When only the name fits, they are
view only.

A record can be changed by any program of the user. So the administrator helper reads all
of this from Windows again, and takes no folder from a record that many apps are in.

### Places that many apps share

A folder with exactly one of the app's names is also listed in `Common Files` (or in the
maker's folder there), in the user's folder for temporary files, and as `.zephyrnote` in
the user's own folder. Only a review lists them, never a normal scan. Folders such as `.ssh`
and `.config` are nobody's leftovers.

What is in `Common Files` stays when a component or a shared file counter of something else
names a file in it. While another app of the same maker is installed, it is a **Possible
leftover**.

A settings key under `HKCU\Software` can be moved to Quarantine here, and only here: in a
normal scan it stays view-only. Folders one level deeper than a scan would touch
(`AppData\<maker>\<app>`) are allowed too, and only when the record names them. The
administrator helper gets the record and checks all of it again for itself.

The empty folder is the one above the install or data folder, such as
`Program Files\<maker>`. It is offered only when nothing at all is in it, it is directly in
Program Files, ProgramData or AppData, its name is the app's or its maker's, and no
installed app uses that name. It can become empty when the app's folder is moved to
Quarantine, so Residue looks again after each removal.

A game's folder inside a Steam or Epic library belongs to the launcher and is never
offered.

### Setup files in Downloads

Residue counts programs that were started before as apps that may still use a folder,
because that is the only trace of a portable app. A setup file has the app's name too.
When the installation was recorded, Residue knows that very file as the setup and looks
past it. Without a recording it can't tell a setup from a portable app, so the folder
stays protected and the reason names the file. After you delete the file, the folder can
be removed.

## Without an uninstaller

When the uninstaller is missing, or was tried and the app is still listed, Residue can go
on without it. Then the app's own entry is offered as well, everything goes to
Quarantine, and all of it can be restored. It can't undo what only the uninstaller knew.

## Reviewing later

As long as something can still be moved, **Apps** shows a line and a number for the
uninstalled app. Items in Quarantine don't count. When they are restored, they are on
the list again.

## What is kept

One file per app in `%LOCALAPPDATA%\Residue\apps`. Its state says `installed`,
`uninstalling`, `awaiting_restart` or `gone`. The app's folders also go into
`history.json`, so a scan months later still knows whose they were.

## Tests

`crates/cli/tests/uninstall.rs` builds and installs made-up apps on a throwaway Windows
machine: one with Inno Setup, one with WiX, one Store package, one classic app with a menu
package, and some that end early,
fail, claim success, need a restart or change their command. It never touches an app it
didn't make.
