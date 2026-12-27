# How scanning works

A scan finds leftovers and explains them. It never changes anything on the PC.

Residue first works out what is still in use: installed apps (including Steam, Epic
and Store apps), services, tasks, shortcuts, startup entries and running programs. What
is left over gets a label by how strong the evidence is. Apps installed with Scoop or
Chocolatey count as installed too.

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
| App sounds | A sound that an app added to Windows' sound settings plays a file that is missing |
| Firewall rules | The program a rule is for is missing. Rules that Windows, a policy or a Store app made are left out |
| Shortcuts (Start menu, desktop, Startup folders) | The target is missing, or an advertised shortcut's Windows Installer product is no longer registered |

A path only counts as missing when it is a plain local path on a fixed drive and
Windows says it does not exist. Anything unreadable, on a removable or network drive,
or started through a script is never **Safe to remove**.

## Likely leftovers

| Source | When |
|---|---|
| Residue's own history | A folder that an installed app used in an earlier scan is still there after that app was uninstalled |
| File types in `HKCU\Software\Classes` | Every command starts a program that is missing |
| [Known apps](#known-apps) | The list says whose folder it is, and what shows that this app is installed is gone |
| Components, file types and Explorer menu entries for everyone | Every program or DLL they start is gone, and it was in the folder of an app that is known to be removed: from an earlier scan or a removal with Residue |
| Compatibility settings and event log sources | Every file that one names is gone |
| The list for default apps (`RegisteredApplications`) | The settings key that a line leads to is gone, for 64-bit and 32-bit programs |
| Steam libraries | A folder in `steamapps\common` that none of Steam's own records names, in a library whose records could all be read. The name of an installed game doesn't hold it, because Steam knows that game's folder |
| Package Cache | Setup files whose app is no longer registered with Windows. When an installed app has the same version, they are protected, because it may need them to repair or update itself |

A component, file type or menu entry whose program is merely missing is left out when no
removed app is known to have been there: a name alone says nothing about whose it is. File
extensions such as `.txt` are always left alone, because several apps can use one.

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

## Similar names

Names are compared by whole words, without a version, so "Zephyrnote" isn't "Zephyr", and
"ZephyrNote", "zephyr_note" and "Zephyr Note" are the same app. An installed app keeps:

- everything with exactly its name, or its name and more words ("Zephyr Player" for
  "Zephyr"),
- everything that something of it uses: a running program, a service, a task, a shortcut or
  a path in the settings of Windows,
- the settings key with the same id as its entry in Installed apps,
- the shared folder of its maker.

When a leftover only looks like an installed app, because one name starts with the other,
the details say so under **Reasons to keep it** ("Zephyr is installed, which has a similar
name"). Such a leftover is never selected at first and never **Safe to remove**.

A name with more small letters after it, such as "Zephyrdata", can be a folder of the
installed "Zephyr" as well as of another app. The scan leaves it out, unless its app is
known to be removed: Residue saw that app installed, or the list of known apps names it.

The other way around, a folder with a longer name than the removed app's ("Orbit
Networks" after Orbit was uninstalled) is at most a **Possible leftover**. Only
"orbit-updater" and the like say no more than "Orbit".

The folder that the app's own entry says it was installed in doesn't stay because of a
name alone, when everything else with such a name is known to be somewhere else. It is
not selected at first.

## Folders that two apps share

Whose folder it was says nothing about who uses it now: Betterbird keeps its mail in
Thunderbird's folder. So before the folder of a removed app counts as its leftover:

- An installed app whose own settings name the folder keeps it. Residue reads
  `application.ini`, which says where apps that are built like Firefox keep their profile.
- A folder with a file that a program has open, or that was written to more than an hour
  after its app was last seen installed, is only a **Possible leftover**, and the details
  say why.

## Known apps

[`data/known-apps`](../data/known-apps/README.md) says which folder belongs to which app,
for more than 1,800 apps. It is adapted from [Winapp2](https://github.com/MoscaDotTo/Winapp2)
(CC BY-SA 4.0), a list for cleaning programs that Residue reads the other way around: not
what can be cleaned, but whose folder it is.

The list also says what is there while the app is installed, such as a settings key or a
program folder. Only when that sign is outside the folder and is gone for sure is the
folder a **Likely leftover**. Without such a sign the list only adds the app's name. A find
from this list never starts selected and is never **Safe to remove**.

## Developer caches

The caches of npm, Gradle, Cargo and similar tools are not leftovers, so they have a group
of their own at the end of the results, with their total size. Only the exact folder that a
tool uses by default counts, and only when it holds nothing but copies that the tool can
download again. Maven's repository and downloaded AI models are left out for that reason.
Nothing in this group is ever selected for you.

## What is inside a folder

The details of a folder divide its size into four kinds:

| Kind | What counts |
|---|---|
| Cache | Folders with a name that apps use for caches. A common name such as `Cache` needs a second sign, such as `Code Cache` next to it |
| Settings and sign-in | Settings files, cookies and saved sign-ins, by their usual names |
| Personal files | Documents, photos, videos and saved games |
| Other data | Everything Residue doesn't recognize |

When there is a cache, **Only the cache** moves just those folders to Quarantine and leaves
the rest. A cache with personal files, links or unreadable parts in it is not offered.

## Protected

Some places are never offered, whatever the evidence: the Windows folder, the Program
Files and profile roots, `SOFTWARE\Microsoft`, `SOFTWARE\Classes` and policies,
Windows' own scheduled tasks, a list of system folder names, and components that many
apps share, such as CEF, Unity or Unreal Engine. They are shown with the reason.

## Speed

A scan of a PC in daily use takes about a second. Most of that is waiting for Windows, so
the slow answers are fetched side by side: scheduled tasks, shortcuts and Store packages
start together with the scan, and the size of a folder with more than a thousand entries
is read by up to eight workers. The rules still run one after another, in the same order.

To see where the time goes on a PC:

```sh
cargo run --release -p residue-removal --example scan_times
```

Ask Windows once per scan for something that many rules need, and keep the answer. Don't
open every file of a folder for something that the folder's listing already says.

## Report format

`residue-cli scan --json` prints a report with `schema_version: 1`, `tool_version` and
`channel` (`staging` or `prod`). Each finding has an `id`, a `target` (tagged by `kind`:
`file`, `folder`, `shortcut`, `reg_key`, `reg_value`, `service` or `task`), an
`app_guess`, a `class`, a `score`, `would_preselect`, the `evidence` list, a
plain-language `verdict`, `protected` (the reason, or null) and, when Residue lists the
item but can't remove it, `view_only` (the reason). `group` is `developer_caches` for
those, and `contents.inside` has the four kinds above. `coverage` says which
sources were read, read in part, or skipped and why.

[`sample-report.json`](sample-report.json) is a made-up example. A real report lists
apps and folders on the PC it was made on, so look through it before you share it.
