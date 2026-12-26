# Residue

Residue finds what old apps left behind on Windows: startup entries, uninstall
entries and services that point to programs that are no longer there.

> **Status: phase 1, read-only.** Residue only scans and reports. It does not
> change, move or delete anything. Removal (with quarantine and undo) comes in
> phase 2.

## How it decides

Every finding gets one of three evidence classes:

| In the app | In the JSON | Meaning |
|---|---|---|
| Safe to remove | `proof` | The thing it points to is checked and gone. Only these are preselected. |
| Check first | `strong` | Several signs agree, but nothing is proven. |
| Your call | `weak` | A hint only, such as a folder no installed app claims. |

Some places are never offered, whatever the evidence: the Windows folder, the
Program Files and profile roots, `SOFTWARE\Microsoft`, `SOFTWARE\Classes`,
policies, and a list of system folder names. A protected finding is still
listed with the reason, so you can see why it was left alone.

A path only counts as missing when it is on a fixed local drive, is a plain
drive path (no network or `..` parts) and Windows says it does not exist. An
unreadable path or a removable or network drive never counts as proof.

## What phase 1 reads

- `Run` and `RunOnce` values (HKLM 64-bit, HKLM 32-bit, HKCU)
- Uninstall entries, including Windows Installer products
- Services (drivers are skipped)
- Shortcuts in the Start menu, on the desktop and in Startup folders
- Scheduled tasks
- App Paths entries, SharedDLLs counters and "Open with" entries
- Leftover folders, Store app data and settings keys that nothing claims (weak)

More sources (file types, fonts) are planned; see [docs/phase-1.md](docs/phase-1.md).

## Usage

`residue.exe` is the app: press Scan, then look through the cards. Nothing is
changed. `residue-cli.exe` does the same scan from a terminal:

```
residue scan              # summary, report saved to %LOCALAPPDATA%\Residue\reports
                          # (Residue Staging for staging builds)
residue scan --json       # print the full report as JSON
residue scan --out x.json # choose where the report goes
```

Residue runs without administrator rights. Run it as administrator to read
places a normal user cannot; the report says whether it ran elevated and lists
each source as read, partial or skipped.

## Building

Requires stable Rust. On Windows:

```
cargo build --release
cargo test --workspace
```

`residue-core` and `residue-scan` build and test on any OS; the Windows readers
and the CLI need Windows. The end-to-end test plants registry entries, so it only
runs with `RESIDUE_PLANT_TESTS=1` (CI sets it on a throwaway runner).

## Layout

| Crate | What it does |
|---|---|
| `crates/core` | Report model, path and command-line parsing, protected rules |
| `crates/scan` | The detectors; work against a `SystemView` so they can be tested anywhere |
| `crates/winsys` | `SystemView` for real Windows: registry, services, Windows Installer, drives |
| `crates/cli` | The command line (`residue-cli.exe`) |
| `crates/app` | The app (`residue.exe`): Slint UI, Mica, icon |

## Branches and releases

| Branch | Build | Purpose |
|---|---|---|
| `staging` | CI artifact `residue-staging-windows` | Everything lands here first and is tested |
| `main` | GitHub Release `vX.Y.Z` | Only receives releases merged from `staging` |

The version only changes in a release (`0.0.0` means nothing is released yet).
See [CONTRIBUTING.md](CONTRIBUTING.md) for the release steps, format versions and
the security patch rule, and [CHANGELOG.md](CHANGELOG.md) for what changed.

## Credits

Residue is its own code. Its rules draw on studying
[Bulk Crap Uninstaller](https://github.com/BCUninstaller/Bulk-Crap-Uninstaller)
(Apache-2.0) and [RID Uninstaller](https://github.com/Buggo404/RID-Uninstaller) (MIT). See
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## License

MIT. See [LICENSE](LICENSE).
