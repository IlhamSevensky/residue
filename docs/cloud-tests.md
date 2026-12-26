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
`-f part=remove`, `-f part=uninstall` or `-f part=record` to run one part.

Each part takes about 5 minutes on a Windows machine. In a private repository those count
against the account's monthly allowance for GitHub Actions, so run it when it answers a
question, not on every change.

Logs, videos and reports show only the throwaway machine and the apps named below. Keep
it that way: no real names, paths or app lists.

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

## Results

The run's summary lists every check. The branch `cloud-test-results` holds the video,
pictures, scan reports and `results.json` of the latest run only: each run replaces it.

## What it can't show

- **Mica and see-through dialogs**: the machine has no OpenGL, so the app draws a plain
  background.
- **The administrator prompt**: everything on the machine runs as administrator
  already. `crates/cli/tests/removal.rs` tests the helper behind that prompt.
- **Games, launchers and vendor software** such as ASUS tools.
- **Years of real use**: the apps were used for a few seconds, so they leave little data.
