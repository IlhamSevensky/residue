<p align="center">
  <img src="crates/app/assets/residue-256.png" width="96" alt="Residue icon">
</p>

<h1 align="center">Residue</h1>

<p align="center">
  Uninstalls Windows apps one at a time, and finds what removed apps left behind.<br>
  Removed items wait in Quarantine, so you can restore them.
</p>

![Results screen, dark](docs/images/results-dark.png)

| Scan | Results (light) |
|---|---|
| ![Scan screen](docs/images/home-dark.png) | ![Results screen, light](docs/images/results-light.png) |

The pictures show a made-up sample report
([`docs/sample-report.json`](docs/sample-report.json)), not anyone's PC. They
were taken on a Windows build machine that runs as administrator; on your PC the window has Mica behind it
on Windows 11 22H2 or later, and the text uses your Windows fonts.

| Apps | After an uninstall |
|---|---|
| ![Apps screen](docs/images/apps.png) | ![What an app left behind](docs/images/app-left.png) |

The apps in these two are made up as well.

## What it finds

Residue gives every item one of three labels, by how sure it is that the item
is a leftover, and shows the results in a section per label, with one card per
app. An app with items under two labels gets a
card in each section, so a card's size and label only speak for its own items.

| Label | Meaning | Selected by default |
|---|---|---|
| **Safe to remove** | The app or file these point to no longer exists | Yes |
| **Likely leftovers** | Strong signs these belong to a removed app, such as a folder an app you uninstalled used | No |
| **Possible leftovers** | No matching installed app was found. Folders may contain saved games or settings | No |

**Possible leftovers** start folded, and those under 1 MB (or settings only)
have a folded section of their own. Items used by Windows or by components that
many apps share (such as CEF, Unity or Unreal Engine) are shown under
**Protected**, also folded, with the reason, and are never offered. A folder
that changed in the last 30 days is still listed, marked **Recently changed**.

To tell which folders an installed app uses, Residue reads the installed apps
list, Steam's and the Epic Games Launcher's lists of installed games, and the
names of the programs in each installed app's folder.

Residue looks at:

- Startup entries (`Run`, `RunOnce`, Startup folder shortcuts)
- Entries in Installed apps whose uninstaller and folder are gone
- Services and scheduled tasks whose program is gone
- Start menu and desktop shortcuts to programs that are gone
- App Paths, "Open with", file types, fonts and SharedDLLs entries
- Leftover folders in Program Files, ProgramData and AppData, data of Store apps
  that are no longer installed, and old settings keys

Residue also remembers, on your PC only, which app used which folder. When you
later uninstall that app and the folder stays, it shows up as **Likely leftovers**
with the app's name.

## Uninstalling an app

The **Apps** screen lists what is installed, whichever way it came: a classic
installer, Windows Installer, the Microsoft Store, Steam or the Epic Games Launcher.
Residue starts the app's own uninstaller, waits until it is really done, and then shows
what it left. It knows what belonged to the app because it wrote that down before the
uninstall, so nothing here is guessed.

- An app that is still in the installed apps list afterwards counts as not uninstalled,
  whatever its uninstaller said, and nothing is offered for removal.
- Data folders and settings are never selected for you.
- What another installed app also uses is **Protected** and names that app.
- An app whose uninstaller is missing can be moved to Quarantine and restored.

## Install

Residue is a single program with no installer. Put it anywhere and run it.

**Requirements:** Windows 11, 64-bit. Windows 10 should work without Mica, but
has not been tested yet.

**Download**

- **Release** (from version 0.1.0): open
  [Releases](https://github.com/IlhamSevensky/residue/releases), download
  `residue.exe`. There is no release yet.
- **Staging build** (for testing, now): open
  [Actions → CI](https://github.com/IlhamSevensky/residue/actions/workflows/ci.yml),
  pick the newest run on `staging`, download the artifact
  `residue-staging-windows` and extract it. You need access to this repository.

**First start:** the program is not code-signed yet, so Windows SmartScreen may
say it protected your PC. Click **More info**, then **Run anyway**.

**Remove Residue:** first restore or delete what is in Quarantine. Then delete the
program and the folders `%LOCALAPPDATA%\Residue` and `%ProgramData%\Residue` (or
`Residue Staging` in both places).

## How to use

1. Open Residue and press **Scan**. A scan takes a few seconds to a minute.
2. To see places a normal user can't read, press **Run as administrator** under
   the Scan button first. Windows asks before it starts. The button is hidden
   when Residue already runs as administrator, as in the pictures above.
3. On the Results screen, press **Show details** or **View details** on a card to see
   each item, where it is and why it was flagged. Only **Safe to remove** starts
   selected. A folder can be selected once you have viewed its details. **Ignore this
   item** hides it from later scans.
4. Press **Review** to see everything you selected, then **Move to Quarantine**.
   Each item is checked again first; one that changed or is in use is skipped with
   the reason. For items outside your own account Windows asks for administrator
   permission once.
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

Reports and Residue's own history are kept in `%LOCALAPPDATA%\Residue`. Nothing
is sent anywhere.

### Command line

`residue-cli.exe` does the same in a terminal:

```
residue-cli scan              # summary; report saved to %LOCALAPPDATA%\Residue\reports
residue-cli scan --json       # print the full report as JSON
residue-cli scan --out x.json # choose where the report goes
residue-cli remove x.json f-0001 f-0002  # move items from that report to Quarantine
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

## Staging and release builds

| | Staging | Release |
|---|---|---|
| Name | Residue Staging | Residue |
| Files | `residue-staging.exe`, `residue-cli-staging.exe` | `residue.exe`, `residue-cli.exe` |
| Icon | Scan ring with an amber "S" | Scan ring |
| Data folder | `%LOCALAPPDATA%\Residue Staging` | `%LOCALAPPDATA%\Residue` |

The two never share data, so both can be on the same PC.

## How it decides

A path only counts as missing when it is a plain local path on a fixed drive and
Windows says it does not exist. Anything unreadable, on a removable or network
drive, or started through a script is never **Safe to remove**.

Some places are never offered, whatever the evidence: the Windows folder, the
Program Files and profile roots, `SOFTWARE\Microsoft`, `SOFTWARE\Classes` and
policies, Windows' own scheduled tasks, and a list of system folder names.

The report format and every source are described in
[docs/phase-1.md](docs/phase-1.md). How removal, Quarantine and restore work is in
[docs/phase-2.md](docs/phase-2.md), and uninstalling in
[docs/phase-3.md](docs/phase-3.md).

## Building

Requires stable Rust. On Windows:

```
cargo build --release
cargo test --workspace
```

`residue-core`, `residue-scan` and `residue-quarantine` build and test on any OS; the Windows readers,
the app and the command line need Windows. The end-to-end test plants registry
entries, so it only runs with `RESIDUE_PLANT_TESTS=1` (CI sets it on a throwaway
runner). To look at the Results screen without scanning, run the app with
`RESIDUE_PREVIEW_REPORT=docs/sample-report.json`.

| Crate | What it does |
|---|---|
| `crates/core` | Report model, path and command-line parsing, protected rules |
| `crates/scan` | The detectors, tested anywhere through a `SystemView` |
| `crates/winsys` | `SystemView` for real Windows: registry, services, tasks, shortcuts, folders |
| `crates/quarantine` | Records, order of steps and crash recovery of a removal |
| `crates/winops` | The only crate that changes the machine |
| `crates/removal` | Checks again, picks the quarantine, runs the administrator helper, uninstalls an app |
| `crates/record` | Install recording: before and after, who made what, the listener |
| `crates/cli` | The command line (`residue-cli.exe`) |
| `crates/app` | The app (`residue.exe`): Slint UI, Mica, icon |

Branches, releases and the security patch rule are in
[CONTRIBUTING.md](CONTRIBUTING.md); what changed is in [CHANGELOG.md](CHANGELOG.md).

## Credits

Residue is its own code. Its rules draw on studying
[Bulk Crap Uninstaller](https://github.com/BCUninstaller/Bulk-Crap-Uninstaller)
(Apache-2.0) and [RID Uninstaller](https://github.com/Buggo404/RID-Uninstaller)
(MIT). The interface is built with [Slint](https://slint.dev). See
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## License

MIT. See [LICENSE](LICENSE).
