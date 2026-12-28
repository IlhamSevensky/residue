<p align="center">
  <img src="crates/app/assets/residue-256.png" width="96" alt="Residue icon">
</p>

<h1 align="center">Residue</h1>

<p align="center">
  Uninstalls Windows apps one at a time, and finds what removed apps left behind.<br>
  Removed items wait in Quarantine, so you can restore them.
</p>

> [!WARNING]
> **Residue is an early alpha.** There is no release yet, only test builds. Removing
> has been tested on throwaway cloud PCs, not on everyday ones. Scanning
> changes nothing; before you remove anything that matters, have a backup.
> See [What has been tested](#what-has-been-tested).

![Results screen, dark](docs/images/results-dark.png)

| Scan | Results (light) |
|---|---|
| ![Scan screen](docs/images/home-dark.png) | ![Results screen, light](docs/images/results-light.png) |

| Apps | After an uninstall |
|---|---|
| ![Apps screen](docs/images/apps.png) | ![What an app left behind](docs/images/app-left.png) |

<sub>Every app in these pictures is made up.</sub>

## What it does

Uninstalling an app often leaves things behind: folders, startup entries, services,
shortcuts and registry entries that point to nothing. Residue

- **finds them**, also for apps you removed long ago, and says why it thinks each one
  is a leftover;
- **moves them to Quarantine** instead of deleting them, so you can put them back;
- **uninstalls one app at a time** with the app's own uninstaller, then shows what that
  app left;
- **records installations**, one when you ask it to, or every new app on its own if you switch
  that on, so it knows later what belongs to an app instead of guessing.

The app speaks English and Indonesian.

It is not a "PC booster": it doesn't tune Windows or promise a faster PC. It shows how much
space the caches of developer tools take, and what part of a folder is cache, but never
selects them for you.

## Built to be careful

- **Nothing is deleted right away.** Removed items go to Quarantine. They stay there
  until you restore them or delete them yourself.
- **It says how sure it is.** After a scan, only items whose app or file is really gone start
  selected. Folders and settings never do.
- **It checks twice.** Every item is checked again right before it moves. One that
  changed or is in use is skipped, with the reason.
- **It stays away from Windows.** The Windows folder, system registry keys and parts that
  many apps share are never offered.
- **What runs in the background only listens.** If you let Residue record new apps on its own,
  a small Windows service writes down what setups add. It has hardly any rights, no code that
  removes something, and no way to the internet. It is off until you switch it on.
- **Your data stays on your PC.** Residue has no account, no ads and no telemetry. Its only
  connection is to GitHub, to ask for the newest version at most once a day. That says
  nothing about you or your apps, and you can turn it off in **Settings**.

## What the labels mean

| Label | Meaning | Selected at first |
|---|---|---|
| **Safe to remove** | The app or file these point to no longer exists | Yes |
| **Likely leftovers** | Strong signs these belong to a removed app, such as a folder an app you uninstalled used | No |
| **Possible leftovers** | No matching installed app was found. Folders may contain saved games or settings | No |
| **View only** | Surely a leftover, but Residue could not restore it, such as a scheduled task that belongs to Windows' own account | Never |
| **Protected** | Used by Windows or by parts that many apps share. Shown with the reason, never offered | Never |

Residue looks at startup entries, Installed apps entries, services, scheduled tasks,
shortcuts, sounds, firewall rules, a few kinds of registry entries, setup files that
Windows keeps, folders in Steam's libraries, and folders in Program Files, ProgramData and
AppData. It knows the folders of more than 1,800 apps by name. [How scanning works](docs/scanning.md) has the full list and the rules.

## Install

Two downloads, the same Residue:

- **Setup** installs it in Program Files, or another folder or drive you choose, adds it to
  the Start menu, and can update it.
- **Portable** is a single program. Put it anywhere and run it.

**You need** Windows 11, 64-bit. Windows 10 should work without the see-through
window background, but nobody has tested it yet.

**Get a test build.** There is no release yet. When there is one, it will be on the
[Releases](https://github.com/IlhamSevensky/residue/releases) page. Until then:

1. Sign in to GitHub. It only lets signed-in people download test builds.
2. Open [Actions → CI](https://github.com/IlhamSevensky/residue/actions/workflows/ci.yml?query=branch%3Astaging+event%3Apush+is%3Asuccess)
   and pick the newest run with a green check mark.
3. Under **Artifacts**, download `residue-staging-windows` and extract it.
4. Run `Residue-Staging-Setup.exe` or `Residue-Staging-Portable.exe`. The app calls itself
   **Residue Staging**, because it is a test build.

**Windows will warn you.** Residue is not code-signed yet, so SmartScreen may say that
it protected your PC. If you trust the build, click **More info**, then **Run anyway**.
If you would rather not, you can [build it yourself](#building).

**Residue asks for administrator permission** when it opens, if your account is an
administrator's, because a scan can't see everything without it. Say no, and it opens in
limited mode. You can turn the question off in **Settings**.

**Remove Residue** from Windows' Installed apps, or a portable one with **Remove…** in
**Settings**. Everything it keeps goes with it. If something is still in Quarantine, it asks
first whether to restore or delete it. More in
[Installing, updating and removing Residue](docs/installing.md).

## How to use

1. Open Residue and press **Scan**. A scan takes a few seconds to a minute.
2. If it says **Limited mode**, some places can't be scanned. Press **Run as
   administrator** to see them too. Windows asks before it starts.
3. On the Results screen, press **Show details** or **View details** on a card to see
   each item, where it is and why it was flagged. Only **Safe to remove** starts
   selected. A folder can be selected once you have viewed its details, which show how much
   of it is cache, settings, personal files and other data. **Only the cache** moves just
   that part. **Ignore this item** hides it from later scans.
4. Press **Review** to see everything you selected, then **Move to Quarantine**.
   Each item is checked again first; one that changed or is in use is skipped with
   the reason. In limited mode Windows asks for administrator permission once, for items
   outside your own account.
5. Changed your mind? Press **Undo**, or open **Quarantine** and restore one item or
   a whole removal. Disk space is freed when you hold **Hold to delete permanently**.
   Residue never deletes by itself.
6. To uninstall an app, open **Apps** and press **Uninstall**. Residue says first what
   can't be undone and which files may be yours. Then the app's own uninstaller opens.
   If Windows has to restart, the review opens the next time you start Residue after it.
7. Press **Export report** to save everything as a JSON file. Windows asks where
   to save it (the reports folder at first), then File Explorer opens with the
   file selected.

**Record an installation.** Open **Record** before you install an app, choose its
setup file, install as usual and press **Finish recording**. Residue then knows which
files and settings belong to that app: it won't show them as leftovers while the app is
installed, and names them when the app is gone. Windows asks for administrator
permission once; without it Residue records less. See
[docs/install-recording.md](docs/install-recording.md).

Reports and Residue's own history are kept in `%LOCALAPPDATA%\Residue`. They are never
sent anywhere.

Test builds use `Residue Staging` in place of `Residue`. An exported report lists apps
and folders on your PC, so look through it before you share it.

### Command line

`residue-cli.exe` (`residue-cli-staging.exe` in a test build) does the same in a
terminal:

```
residue-cli scan              # summary; report saved to %LOCALAPPDATA%\Residue\reports
residue-cli scan --json       # print the full report as JSON
residue-cli scan --out x.json # choose where the report goes
residue-cli remove x.json f-0001 f-0002  # move items from that report to Quarantine
residue-cli remove x.json f-0003 --only-cache  # move only the caches in a folder
residue-cli apps              # list the installed apps and their ids
residue-cli uninstall <app> --show        # what belongs to an app; changes nothing
residue-cli uninstall <app> --out left.json  # uninstall it, then list what it left
residue-cli remove left.json u-0001 --app <id>  # move some of that to Quarantine
residue-cli record setup.exe  # record what an installation adds
residue-cli recordings        # list the recorded apps
residue-cli quarantine        # list what is in Quarantine
residue-cli restore <removal> # put a removal back
residue-cli delete <removal>  # delete it permanently
```

## What has been tested

| | Tested | Not yet |
|---|---|---|
| **Scan** | Automatic tests, GitHub's Windows machines, one everyday Windows 11 PC | More everyday PCs, Windows 10 |
| **Quarantine and restore** | Automatic tests, and 7-Zip, VLC, KeePassXC and WinMerge on a cloud PC: found, moved, restored, deleted | Everyday PCs, the real Windows administrator prompt |
| **Uninstall one app** | Made-up apps with Inno Setup, Windows Installer and Store packages | Steam and Epic games, an uninstall that needs a restart |
| **Residue's own setup** | Install, update from a made-up release, going back after an error, uninstall and a second drive, on GitHub's Windows machines | Everyday PCs, a real release, the real Windows administrator prompt |
| **Interruptions** | Power cuts, full drives and a restore cut off at every step on virtual drives, closing and a second start, on GitHub's Windows machines | A real power cut, a graphics driver that fails, sleep during a removal |
| **Record an installation** | Made-up Inno Setup, Windows Installer and copied apps on GitHub's Windows machines | Real apps, the real Windows administrator prompt, a restart in the middle |

Found something that doesn't work, or an item with the wrong label? Please
[open an issue](https://github.com/IlhamSevensky/residue/issues/new/choose) with the app and
item, its label, your Windows version and the Residue version from **Settings**. Wrong labels
are the most useful reports of all.

## Learn more

- [How scanning works](docs/scanning.md): what is looked at, and what makes an item safe
- [Removal and Quarantine](docs/removal-and-quarantine.md): how items move and come back
- [Uninstalling an app](docs/uninstalling.md): how Residue knows that an app is really gone
- [Recording an installation](docs/install-recording.md): what a recording sees and what it can't tell
- [Installing, updating and removing Residue](docs/installing.md): where it goes, and what it asks GitHub
- [All docs](docs/README.md)
- [Changelog](CHANGELOG.md)

## Building

Requires stable Rust. The code is on the `staging` branch; `main` stays nearly empty until
the first release. On Windows:

```
git clone -b staging https://github.com/IlhamSevensky/residue
cd residue
cargo build --release
cargo test --workspace
cargo run -p residue-core --example make_setup -- target/release/residue-app.exe Setup.exe
```

The last line makes a setup file out of the program.

`residue-core`, `residue-scan`, `residue-quarantine` and `residue-removal` build and test on
any OS; a real scan or removal needs Windows. Tests that change the machine only run with
`RESIDUE_PLANT_TESTS=1`, meant for a throwaway machine. To look at the Results screen
without scanning, run the app with `RESIDUE_PREVIEW_REPORT=docs/sample-report.json`.

| Crate | What it does |
|---|---|
| `crates/core` | Report model, path and command-line parsing, protected rules |
| `crates/scan` | The detectors, tested anywhere through a `SystemView` |
| `crates/winsys` | `SystemView` for real Windows: registry, services, tasks, shortcuts, folders |
| `crates/quarantine` | Records, order of steps and crash recovery of a removal |
| `crates/winops` | The only crate that changes the machine |
| `crates/removal` | Checks again, picks the quarantine, runs the administrator helper, uninstalls an app |
| `crates/record` | Install recording: before and after, who made what, the listener |
| `crates/text` | What the app says, in English and Indonesian |
| `crates/cli` | The command line (`residue-cli.exe`) |
| `crates/app` | The app (`residue.exe`): Slint UI, Mica, icon |

Want to help? Start with [CONTRIBUTING.md](CONTRIBUTING.md). For a security problem,
please follow [SECURITY.md](SECURITY.md) and don't open an issue.

## Credits

Residue is its own code. Its rules draw on studying
[Bulk Crap Uninstaller](https://github.com/BCUninstaller/Bulk-Crap-Uninstaller)
(Apache-2.0) and [RID Uninstaller](https://github.com/Buggo404/RID-Uninstaller)
(MIT). The list of known apps is adapted from
[Winapp2](https://github.com/MoscaDotTo/Winapp2) by its contributors
([CC BY-SA 4.0](data/known-apps/README.md)). The interface is built with
[Slint](https://slint.dev). See
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## License

MIT. See [LICENSE](LICENSE). The list of known apps in `data/known-apps` is under
CC BY-SA 4.0.
