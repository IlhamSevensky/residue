# Cloud tests with real apps

CI tests Residue with made-up items. The cloud test uses real apps instead, on one
of GitHub's hosted Windows machines, which is thrown away afterwards. It records
the real app's window, so the result can be watched as well as read.

## Running it

It is started by hand only: **Actions > Cloud test > Run workflow**, or

```
gh workflow run cloud-test.yml --ref staging
```

GitHub shows the button only for workflows on the default branch, `main`, which gets this
one with the first release. Until then, use the command. It tests the newest green `staging` build from CI, so nothing
is compiled. Add `-f ci_run=<id>` to test the build of another CI run, and
`-f part=remove`, `-f part=uninstall` or `-f part=record` to run one part, or
`-f part=popular` for the [popular apps](#popular-apps) or `-f part=features` for
[one feature at a time](#one-feature-at-a-time).

`-f part=automatic` does what popular does, with an installed Residue whose service records
new apps on its own. The recording by hand runs next to it, and the two records are compared.
`-f part=service` leaves that recording by hand out, so the service alone has seen the apps, and
`-f part=unrecorded` runs without any recording. The three side by side show what a recording is worth.

Each part takes about 5 minutes on a Windows machine. That is free for a public
repository, but run it when it answers a question, not on every change.

Anyone can see the logs, videos and reports. They show only the throwaway machine and the
apps named here. Keep it that way: no real names, paths or app lists, and never an app's
setup file.

## What it does

1. Makes a few personal files, installs the apps in `tests/cloud/apps.json` and starts
   each once. Every download has a fixed version and must match the SHA-256 its
   publisher shows.
2. Scans while everything is installed: nothing of these apps may be offered.
3. Uninstalls 7-Zip, VLC and KeePassXC with their own uninstallers and deletes
   WinMerge's program folder by hand. Notepad++ stays.
4. Scans again, once as a first scan ever and once as a PC that Residue scanned before.
   Every folder the removed apps left must be found; Notepad++, personal folders and
   folders of other installed apps must not be offered.
5. Tries what must be refused: settings keys, protected items, and the data of an app
   that was installed again after the scan.
6. On video, in the real app: scan, look at each folder, move to Quarantine, restore,
   compare every item with how it was, move again, delete permanently.
7. Checks that Notepad++ still starts and that the personal files are unchanged.

Then, on a second video, the four apps are installed again and uninstalled from
Residue's **Apps** screen. The script answers their own uninstallers (Yes, Next,
Uninstall, OK), as a person would. What they left goes to Quarantine, and Undo is
tried once. A document put in WinMerge's program folder has to stay.

On a third video, Residue records an installation of 7-Zip, and the record is compared
with the folders that are really new. VLC, KeePassXC and WinMerge are recorded with the
command line and silent installers, because the script never agrees to licence terms on a
screen. After they are uninstalled, a scan has to know their folders from the recording.

An item counts as restored when its contents, dates, settings and permissions are the
same. For scheduled tasks and services, which Windows writes down again itself, every
permission rule is compared, but not the order in which Windows lists them (unless a
rule denies something, because then the order matters).

## Popular apps

`-f part=popular` tests each app in `tests/cloud/popular.json` on a machine of its own, all
at the same time. `-f apps=firefox,obs` picks a few. There is no video, only pictures and a
table. For each app it:

1. Downloads the setup with winget, which checks it against the SHA-256 in its reviewed
   manifest. This is the newest version, so results can change without a change here.
2. Records the silent installation with Residue and starts the app once. It never signs in.
3. Scans as someone who never used Residue before: nothing new may be offered.
4. Uninstalls the app with Residue, answering its uninstaller's questions.
5. Compares Residue's review with what is new on the machine since before the
   installation: folders, registry keys, services, tasks and shortcuts.
6. Moves everything offered to Quarantine, restores it, and compares.

The table counts what is really left, what Residue offers, what it shows but protects, and
what it doesn't mention. **Wrong claims** matter most: something offered that belongs to
another app or person or was there before, or an app called gone that is still there.

The setup file is in Downloads, as on a real PC. Some apps have more than one row:
`"record": false` installs without a recording, as before Residue was there, and `"without"`
first removes another app of the same maker. `"holder"` names an installed app that has to be given
as the reason why folders stay. `"break"` names a folder that is deleted by
hand at the end: what started programs in it has to go and come back the same, or be
refused and stay.

Apps with `"licence": true` are not open source. The test accepts their licence, so only
the maintainer adds one.

## One feature at a time

`-f part=features` runs each case of `tests/cloud/features.ps1` on a machine of its own.
`-f apps=steam,setup` picks a few. Each takes 3 to 35 minutes.

| Case | What it does |
|---|---|
| `names-…` | Installs a group of apps from `names.json`, notes which app made what, uninstalls every second one and looks for wrong claims. The build of `-f old_run=<CI run>` scans the same machine, and every difference is listed |
| `finds` | Deletes the folders of six apps by hand and compares sounds, firewall rules, components, file types and Explorer entries with what the registry itself says. Nothing that was there before the apps may be offered |
| `steam` | Steam is real. Its games are made up, because real ones need an account |
| `packages` | The Package Cache that the machine comes with, and two versions of Python. What Windows Installer needs may not be offered; repairs have to work while the rest is in Quarantine |
| `caches` | Developer tools fill their caches, lose them to Quarantine and have to work again |
| `inside` | The kinds of data in VSCodium's folder; only its cache is moved, on video. Installed again, it has to have its settings |
| `setup` | On video: Residue's setup, uninstall with Quarantine in use and one item in the way, and removal of the portable program. Nothing of Residue may be left |
| `limited` | An ordinary Windows account, the window without administrator rights and the switch in Settings |
| `interrupted` | Ends Residue by force at 40 moments of a removal and 30 of a restore. Every item has to be in its place or in Quarantine, and come back the same |
| `shared` | Betterbird uses Thunderbird's folder, and Thunderbird goes. The folder has to stay. Then a restore that is refused and **Save a copy**, on video, and a folder that a program has open |
| `updated` | The builds of `old_run` and `older_run` move items to Quarantine, one is ended by force, and this build is installed over them, on video. All of it has to come back the same |
| `open` | Setup and Installed apps have to close a Residue that is open. Nothing reads its window meanwhile |
| `window` | Starts and closes the app many times next to the older build and compares the pictures |
| `review-…` | Many real apps side by side. Residue uninstalls every second one and moves everything it offers; for each item the test knows which app made it. The apps that stay have to start, and everything has to come back the same |
| `kinds` | A made-up app with every kind of item Residue can find, and GIMP. Ends Residue by force in the middle of moving and restoring them, and an ordinary account signs out in between |
| `recorder` | The service: an update from a build without it, its rights, a real setup with an update of Residue in the middle, switching it off, and removal. Nothing of it may be left |
| `speed` | Time and memory of a scan next to the older build, and what the service uses |
| `together` | Folders that an app makes when it is first opened and that other programs use too. None may be more than possible |
| `language` | Setup and the app in Indonesian, on video. No English text may show. Then dark, small and without the graphics card. Look at the pictures yourself for text that is cut off |

## Results

The run's summary lists every check. The branch `cloud-test-results` holds the video,
pictures, scan reports and `results.json` of the latest run only: each run replaces it. `cloud-test-popular` does the same for the popular apps, with
the table in `table.md`. `cloud-test-features` holds one folder for each case.

## What it can't show

- **Mica and see-through dialogs**: the machine has no OpenGL, so the app draws a plain
  background.
- **The administrator prompt**: everything on the machine runs as administrator
  already. `crates/cli/tests/removal.rs` tests the helper behind that prompt.
- **Games and vendor software** such as ASUS tools.
- **Years of real use**: the apps were used for a few seconds, so they leave little data.
