# Installing, updating and removing Residue

Residue comes as a setup file and as a portable program. Both hold the same program, byte
for byte. In the setup file, two things follow it: `residue-recorder.exe`, the program of the
service that records apps on its own, and an ending of 88 bytes. The ending says what the file
is, where the two programs meet, and their fingerprints (SHA-256).

| | Setup | Portable |
|---|---|---|
| Where it runs from | Its own folder in Program Files, or another folder you choose | Wherever you put it |
| Start menu, Installed apps | Yes | No |
| New versions | Installed after you press **Update** | It says that there is one and opens the download page |
| [Records new apps on its own](install-recording.md#automatic-recording) | If you want it to | No |
| Can other programs change it? | No, only administrators | Yes, like any file in your folders |

Both keep their data in the same places, so a portable Residue and an installed one see the
same Quarantine.

## The folder

Residue runs as administrator, so a program that could change its files would become
administrator too. That is why setup makes a folder that only administrators can change,
and refuses a place where that can't hold:

- a drive formatted as FAT32 or exFAT, which keeps no permissions;
- a network drive, or one that can be unplugged;
- a folder with other files in it. Setup never takes over or deletes such a folder.

A folder above it matters as well: someone who can rename `D:\Apps` can put another
`D:\Apps\Residue` in its place. On such a drive Residue goes in `D:\Residue` instead, and
setup says so before it starts.

Data and Quarantine stay in `%LOCALAPPDATA%\Residue` and `%ProgramData%\Residue`, whatever
folder the program is in, because an item can only be moved without copying on its own
drive.

## The recording service

Setup asks whether Residue should record new apps on its own. The box is empty until someone
ticks it, and a quiet installation leaves it off unless the line says `--record-apps`. An
update keeps the choice. When only the service can't be started, Residue is installed all the
same and says why; the switch is in **Settings**.

## Replacing the program

A new version is written next to the old one, flushed and compared. The old program then
gets a second name and the new one takes its place in a single step. The entry in Installed
apps and the shortcuts follow. When any step fails, all of them are taken back in reverse
order and the old version is there as before. A setup for an older version than the
installed one refuses to run.

Residue is asked to close first. It stays open while it moves something, and then setup
says so; it is never ended by force.

## Updates

A release version of Residue asks GitHub for the newest release at most once a day. The
switch for this is in **Settings**, with **Check now** beside it. The question is a plain
request for the project's newest release. It holds no name, no list of apps and nothing
from a scan; like every web request it shows GitHub your internet address.

Nothing is downloaded until you press **Update**. Then the administrator's part of Residue
looks up the newest release itself and downloads it to a folder that only administrators
can change. It installs the file only when its size and SHA-256 are the ones that GitHub
lists. This protects against a download that was changed or cut off on its way. It can't
protect against someone who can publish releases in Residue's name; for that the files
would have to be signed.

## Removing Residue

An installed Residue is removed from Windows' Installed apps, a portable one with
**Remove…** in **Settings**. Everything Residue keeps goes with it:

- `%LOCALAPPDATA%\Residue`: reports, recordings, remembered folders, settings;
- `%ProgramData%\Residue` and `HKLM\SOFTWARE\Residue`: the administrators' part;
- the recording service with its account's rights, firewall rules and notes;
- the programs, the shortcuts and the entry in Installed apps.

**When Quarantine isn't empty**, Residue asks first: restore all items, or delete them
permanently. Nothing goes without that answer. When one item can't go back to its place,
Residue stays installed and says which.

Only what Residue made is deleted. A file of yours that lies in one of these folders stays
where it is, and the last page says so.

**Keep my recordings and settings** leaves them for a Residue that is installed again.

The program goes last, so an uninstall that was cut off can be started again. A program
can't delete its own file, so Windows' command prompt does that a moment after it closes.
Data that another Windows account keeps in its own profile stays there.

## Administrator permission

Without administrator permission a scan can't see everything, so Residue asks for it once
when it opens. It does so only when your account is an administrator's; otherwise Windows
would ask for someone else's password every time.

When you say no, Residue opens in **limited mode** and says so. Scanning works with what
it can see, and Windows asks when an item needs more. **Run as administrator** tries again.
To stop the question at the start, turn off **Always start as administrator** in **Settings**.

Setups, uninstallers, folders and web pages that Residue opens get your normal rights, not
Residue's. When a setup needs more, Windows asks for it as always. The command line never
asks by itself.

Residue looks for the parts of Windows it needs only in Windows' own folder, never next to
itself, so a file planted in your Downloads folder doesn't run with it.

## Without a window

For managing several PCs. Each line ends with exit code 0 when it worked. `--result <file>`
writes the reason to a file when it didn't.

```
Residue-Setup-X.Y.Z.exe --quiet [--dir D:\Apps] [--desktop-shortcut] [--record-apps | --no-record-apps]
residue.exe --update --quiet
residue.exe --uninstall --quiet
residue.exe --uninstall --quiet --remove-data [--restore-quarantine | --delete-quarantine]
```

A quiet uninstall keeps all data unless `--remove-data` is there, and then refuses to go on
while something is in Quarantine unless you say what should happen to it.

## Tests

`crates/app/tests/own_setup.rs` installs, updates from a made-up GitHub, fails at every
step, uninstalls and looks for anything left, on GitHub's Windows machines, also on a
second drive. `window.rs` next to it tests the open window. They only run with `RESIDUE_PLANT_TESTS=1`.
