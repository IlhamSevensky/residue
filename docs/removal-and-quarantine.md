# Removal and Quarantine

Removing in Residue means moving to Quarantine. Nothing is deleted until the user
holds **Hold to delete permanently** in Quarantine. This page says how that works
and what the format on disk looks like.

## The one rule

**The undo record is on disk before the item is touched.** Every item goes through
these states, each written to disk and flushed:

| State | Meaning |
|---|---|
| `pending` | Not touched yet |
| `moving` | Its undo record is written; it may or may not be gone. Only seen after a crash |
| `moved` | In Quarantine. Written down with the next item, or at the end |
| `partial` | A crash left a registry key half removed or half restored; restoring fills in the rest |
| `skipped` | Stayed where it was; `note` says why |
| `restoring` | On its way back; it may or may not be there. Only seen after a crash |
| `restored` | Back in its original place |
| `deleted` | Deleted permanently |

Both directions follow it. A restore marks an item `restoring` first. The copy in
Quarantine goes only when the item is back **and on disk**: Windows keeps registry changes
in memory for a while, so Residue asks for them to be written (`RegFlushKey`) before it
lets go of the copy.

Writing a record all the way to the disk takes longer than anything else, and an app can
leave hundreds of registry entries. So up to 32 registry keys and values that follow each
other share one record: their copies are written first, then one record says `moving` for
all of them, and then they go one by one. After a crash the registry itself tells which of
them are gone, and an entry only goes while it is the same as its copy. Folders, files,
services and tasks each get a record of their own.

## When something gets in the way

- **A crash, a power cut or a restart.** The next start says what was interrupted and how
  many items are where. For an item that was `moving` or `restoring`, Residue looks at the
  machine to see what really happened. Nothing continues by itself: **Restore** puts back
  what was moved, **Continue** goes on with a restore and only with the items it was asked
  for (`wanted` in the record).
- **Closing the window, or Windows shutting down.** The item at hand is finished, then
  Residue closes. The others stay where they are. Windows shows "Finishing one item so it
  can be restored" while it waits. `ended` in the record keeps the reason.
- **A full drive.** The removal stops, and what was moved stays restorable. Each store
  keeps a spare file of 1 MB (`spare`). It is given up for the record when there is no
  other room, so an item is never left without one, and deleting from Quarantine works on
  a full drive too. The spare file is made again when there is room.
- **Another program holds the record**, as antivirus and backup programs do for a moment.
  Residue tries for two seconds. Then the removal stops, and the result says what was
  really moved.
- **Files that the record doesn't explain** are never deleted. The removal is shown with
  what is in it.
- **An error inside Residue** ends the job, not the window. What was moved is read from the
  record. A report without file names is saved in `reports` in the data folder and sent to
  nobody.

A deletion that was cut off is finished in the background at the next start.

A removal whose record is missing or was changed can't be restored: Residue would have to
trust it about where things belong. **Save a copy** copies its files to a folder of the
person's choice, and says how many couldn't be read. A record of a newer Residue is left
alone, without a way to delete it, and an older setup doesn't install while there is one.

## What is checked right before a removal

1. A new scan must still report the same item, unprotected, with evidence that is
   at least as strong as what the user saw.
2. The item must be on the allow-list (`crates/quarantine/src/allow.rs`): direct
   subfolders of Program Files, ProgramData, AppData and the Store app data folder;
   a known app's folder inside its maker's folder; the caches of developer tools; a cache
   inside an allowed folder; game folders in Steam's libraries;
   empty folders directly in the Start menu; shortcuts; the registry entries the scan
   knows; services; tasks. Everything else is refused, whatever the scan says, and is
   marked "View only": settings keys, single files and folders elsewhere. For an app that
   was just uninstalled its record adds to the list, but only things of a fixed shape: the
   app's folder in its maker's folder, in Common Files, in the folder for temporary files
   or as `.app` in the user's own folder, its folder in the data of another app in AppData, its settings keys, and what Windows keeps about its
   programs (`protect::Trace`, and crash reports).
3. A folder must hold exactly what the scan saw (bytes, files, last change at any
   depth), be readable in full and hold no files that are only in the cloud.
4. No program may run from inside it, and no file inside it may be open. Windows
   lets a folder move while a program in it runs, so Residue looks for that itself.

5. A scheduled task must have an owner that Residue can set again. Windows lets an
   administrator delete a task that belongs to Windows' own account, but not make it
   again with that owner, so such a task stays. Neither can a task or service come back
   that signs in with a saved password. The scan already marks these "View only", so
   they are never selected.

An item that fails a check is skipped with the reason. Files in use are never
scheduled for the next restart.

## How each kind is moved

| Kind | Removed by | Kept in Quarantine |
|---|---|---|
| Folder, file | A rename on the same drive through one opened handle: all of it moves or none. Links are refused | The item itself, with its permissions |
| Shortcut on another drive | Copy, compare, delete | The copy |
| Registry key or value | Registry API, after comparing it with what was saved | Types, raw bytes and permissions; also a `.reg` file for Registry Editor |
| Scheduled task | Task Scheduler. Tasks with a saved password are refused | Its XML and permissions |
| Service | Service Control Manager, only when it is stopped. Services with an account that needs a password are refused | Its settings and whole registry key |

Restoring never overwrites. When something is already in the original place, the
item stays in Quarantine. This happens when another app used the folder too and made a new
one. **Save a copy** then puts the old files, by their names, in a folder of the person's
choice, next to what is there now.

## Where it is kept

| Items | Folder | Who can change it |
|---|---|---|
| The user's own: AppData, desktop, `HKCU` | `%LOCALAPPDATA%\Residue\quarantine` | The user |
| Everything else | `%ProgramData%\Residue\quarantine` | Administrators only; users can read it |

Staging builds use `Residue Staging` in both places. Each removal is a folder
`YYYYMMDD-HHMMSS-xxxx`:

```
manifest.json          what was removed, and the state of each item
items\1\saved.json     everything needed to put item 1 back
items\1\key.reg        the same for Registry Editor (or task.xml, service.reg)
items\2\Old App\       a folder that was moved
```

`manifest_version` is 2. Version 1 had no `restoring`, `ended` and `wanted`; it is still
read and restored. The manifest holds the SHA-256 of every `saved.json`. For
the administrators' store, the SHA-256 of the manifest itself is kept in
`HKLM\SOFTWARE\Residue\Seals`, so a record that was changed or planted by another
program is shown but never restored. The seal takes the new manifest before it is written
and lets go of the old one afterwards, so the one on disk always has a seal.

After 30 days in Quarantine the app shows a reminder. It never deletes by itself.

## Administrator permission

Residue usually runs as administrator (see
[Installing Residue](installing.md#administrator-permission)) and then does everything
itself. In limited mode, Windows starts the same program once more as administrator for
items that need it, after asking the user. That helper takes one
job through a pipe that only it can answer; the job's SHA-256 is on the command
line the user agreed to. It scans for itself, checks everything above again, touches
only items outside the user's own, and ends.

### With whose rights

Any program that a person runs can change that person's folders, also while Residue works
there. So Residue never uses an administrator's rights in them: moving, restoring and
deleting the user's own items, and writing settings and records, run with the rights the
person's programs have (`account::with_usual_rights`). A link that another program puts in
the way then leads nowhere that this program couldn't go itself. Looking is still done
with all rights, because a scan and the check before a removal must see everything.
An item in the user's folders that only an administrator may move stays, with the reason.

Outside those folders:

- A folder that is changed is held open, is not a link, and is reached without one. New
  parents of a restored item are made one at a time, each checked in the same way.
- An item moves through its own handle into the handle of the folder, never by a path.
- The helper is started while Residue holds its own file, so nobody can swap it while
  Windows asks.

When the whole app runs as administrator in another account than the person at the
desktop, it leaves that person's own items alone and says so.

## Tests

- `crates/quarantine/tests` stops a removal at every step and checks that everything
  can be restored; the same for a restore, a full drive and a record that another
  program holds. It runs on any OS.
- `crates/winops/tests` checks what Windows really does (open files, running
  programs, links, permissions, odd registry values, tasks, services). `interruptions.rs`
  copies what is on a virtual drive at every step, as a power cut would leave it, and
  fills one up at every step.
- `crates/app/tests/window.rs` opens the app, closes it in the middle of a restore, ends
  the Windows session in another, and reads what the next start says.
- `crates/cli/tests/removal.rs` runs the real program and its helper: scan, remove,
  restore, delete, a conflict, a change after the scan, and crashes in the middle.

All but the first change the machine, so they only use made-up items and only run with
`RESIDUE_PLANT_TESTS=1`.
