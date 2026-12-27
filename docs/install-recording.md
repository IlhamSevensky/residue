# Recording an installation

Residue can write down what an installer adds to a PC, so that nothing has to be
guessed when the app is removed later. There are two ways to it, and both make the same
[app records](app-record.md):

- **By hand.** Someone presses **Record an installation**. Nothing runs before or after.
- **On its own.** A small Windows service waits for setups, also when Residue is closed.
  It is only there when someone chose it in setup or in **Settings**, and only with an
  installed Residue. See [Automatic recording](#automatic-recording).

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

A folder or settings key that has neither the app's nor its maker's name is a **Possible
leftover**: the app can have been the first to make something that other tools use too, such as `.gradle`.

[Who else may use it](uninstalling.md#similar-names) is asked the same way as without a
recording. Settings for everyone still have to name the app's folder before they can be
moved, because a record can be changed by any program of the user.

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

The service writes in `%ProgramData%\Residue\recorder` only:

| File | Version | |
|---|---|---|
| `<16 digits>.json` | `NOTE_VERSION` 1 | one installation; deleted when Residue has made records of it, or after 90 days |
| `unopened.json` | | folders of new apps that nobody has opened yet |
| `health.json` | | since when the service listens, or why it can't |

**Delete recording** removes the record only. Nothing leaves the PC.

## Automatic recording

### What the service may do

`residue-recorder.exe` lies next to `residue.exe`, in the folder that only administrators
can change. It depends on `residue-core`, `residue-watch` and `residue-winsys` alone, so it
has no code that removes, changes or sends anything; CI checks that. It

- runs as an account of its own that Windows makes for it (`NT SERVICE\ResidueRecorder`),
  with no password, one right that every account has, and a restricted token: it can write
  only where its own account is named, and that is one folder. Windows gives every account a
  folder, this one in `C:\Windows\ServiceProfiles`; Residue removes it with the service;
- may start and read one session of Windows' own reports. Windows keeps that as a line for
  the session and for each of the three providers, and Residue takes back exactly its own;
- is refused by Windows' firewall, in both directions;
- opens no window, no port and no pipe. Residue talks to it through Windows' service list
  and reads its folder, and only administrators can do either.

The folder can be read by administrators only, because its notes hold names of files of
everyone who installs something. Residue hands each person their own. As an
administrator, Residue only reads and deletes in that folder. It never writes there, so a
link in a file's place leads nowhere.

### When it listens

Most of the time only the start and the end of programs are reported to it (`Trace::watch`).
Their names stay in memory while they run and are never written down. When a program looks like a setup, it switches the same session to
everything (`hear_all`), about 0.2 seconds after the setup has started, and back when nothing
is being installed.

What looks like a setup (`sign.rs`): Windows Installer, a name with "setup", "install",
"update" or the like, and a program that starts from Downloads, the desktop, the top of a
drive or a folder for temporary files. The net is wide on purpose. What comes of it is thrown
away unless a line in Installed apps was made, or written again.

An installation has ended when its programs are gone or idle and nothing new came for 30
seconds. Then the first opening of the app is waited for, up to 10 minutes, and followed for
one minute, because many apps make their folders only then. An app that is opened later than
that, within 90 days, gets that minute as well. An uninstall alone makes no recording.

### From a note to a record

A note is what the service saw, in the words of `ledger.rs`. Residue turns it into records
the next time it runs as administrator (`auto.rs`), with the same rules as a recording by
hand. The service made no picture of the PC beforehand, so "before" is worked out: a thing is
new when the installation was seen making it and it is there now. An update adds to the
app's record.

The note is read as something a stranger could have written: sizes, places and names are
checked first (`Note::parse`). What Residue then does with a record is the same as always. A
recording makes nothing "Safe to remove", and every item is checked again before it moves.
Windows lets any program send reports that look like its own, so a recording can be wrong
on purpose. That is one more reason why it proves nothing.

### Where it stops

Any program can start others, or make files, without end. So everything the service keeps
has a limit. What goes over it is left out, and a recording that lost something says so
("Some changes may be missing"):

| What | At most |
|---|---|
| Programs that run | 10,000 |
| Things that setups make, taken together | 150,000 |
| Reports that wait to be read | 64 MB |
| Apps that nobody has opened yet | 50 |
| Notes in the folder | 200, and 512 MB; the oldest go first |

### When it can't see everything

| What happened | What the record says |
|---|---|
| Residue updates itself or the service crashed in the middle | It was stopped for a while. Windows starts it again, twice within a day |
| Windows restarted in the middle | The same as for a recording by hand |
| The setup stays open for four hours | The end wasn't recorded |
| Windows dropped reports | Some changes may be missing |

Windows reports a registry key that was opened before the service listened by the end of its
name only. The rest is looked up among the keys that are there now. When two fit, the item
goes under **Not confirmed**.

### Switching it on and off

An administrator does both, in setup (`--record-apps`, `--no-record-apps`) or in
**Settings**. Off takes away the service, its account's folder, its rights, its firewall
rules and its unfinished notes. Recordings stay. Windows keeps a few
files in that folder open until it restarts, and deletes them then. An update replaces the program
and keeps the choice, and removing Residue removes all of it.

A portable Residue doesn't have it: a service that runs all day must not lie in a folder
where any program could replace it.

### What it costs

Measured on GitHub's Windows machines, Server 2025 and Windows 11 on ARM:

| | While nothing is installed | While a setup runs |
|---|---|---|
| Memory of the service | 2 MB | 2 to 5 MB, and 8 MB in Windows for the reports |
| Opening files | not measurable (0 to 2%) | 12 to 19% slower |
| Settings, writing, starting programs | not measurable | 4 to 17% slower |

With real setups it listened to everything for 70 to 150 seconds each. The test
`crates/cli/tests/auto_record.rs` prints the memory and processor time on each run.

## Limits

- Changes that Windows itself makes for an app later, such as its cache of icons,
  are not recorded.
- An app installed before Residue can't be recorded afterwards.
- Store apps are not recorded: Windows removes them with their data.
- What an app creates after the recording ended is found the usual way, by name.
- The automatic recording doesn't notice a program that is only copied or unpacked by hand,
  because no line in Installed apps is made. Record those by hand.
- If very much happens at once Windows can drop reports. The record then says so.
