# Contributing to Residue

Thanks for helping. Residue is an early alpha, so what helps most right now is trying
the test build and [telling us](https://github.com/IlhamSevensky/residue/issues/new/choose)
where a label was wrong or something didn't work.

- **Reporting a bug or a wrong label:** open an issue with what happened, the item and its
  label, your Windows version and the Residue version from **About**. Look through an exported
  report before you attach it; it lists apps and folders on your PC.
- **Suggesting something bigger:** open an issue first, so nobody builds something that
  doesn't fit. Residue uninstalls one app at a time, doesn't tune Windows, and never
  selects a cache by itself; that is on purpose.
- **Security problems:** see [SECURITY.md](SECURITY.md), not an issue.
- **Sending code:** fork the repository with **Copy the `main` branch only** turned off,
  branch from `staging`, and pick `staging` as the base of your pull request. GitHub
  suggests `main`, which only gets releases. Checks on a pull request from outside start only after the
  maintainer has looked at it and approved the run.

The rest of this file is for people who work on the code. Read the
[README](README.md) and the [docs](docs/README.md) first.

## Branches and builds

| Branch | Build | Purpose |
|---|---|---|
| `staging` | CI artifact `residue-staging-windows`: a setup file, a portable program and the command line, all unsigned | Everything lands here first and is tested |
| `main` | GitHub Release `vX.Y.Z` with `Residue-Setup-X.Y.Z.exe`, `Residue-Portable-X.Y.Z.exe`, `residue-cli.exe` and `whats-new.json` | Only receives releases merged from `staging` |

Staging and production builds never look alike or share data:

| | Staging | Production |
|---|---|---|
| Name | Residue Staging | Residue |
| Setup file | `Residue-Staging-Setup.exe` | `Residue-Setup-0.1.0.exe` |
| Portable program | `Residue-Staging-Portable.exe` | `Residue-Portable-0.1.0.exe` |
| Installed program | `residue-staging.exe` | `residue.exe` |
| Command line | `residue-cli-staging.exe` | `residue-cli.exe` |
| Version shown | `0.1.0-staging+abc1234` | `0.1.0` |
| Icon | Scan ring with an amber "S" badge | Scan ring |
| Data folder | `%LOCALAPPDATA%\Residue Staging` | `%LOCALAPPDATA%\Residue` |
| Looks for updates | No | Once a day, unless switched off |

Only the `Release` workflow builds production, by setting `RESIDUE_CHANNEL=prod`.
Every other build, local ones included, is staging (see
`crates/core/src/channel.rs`).

Never push to `main` directly. The one exception is the security patch rule below.

## Conventions

- **English only**: code, comments, commit messages, documentation and text in the app.
- **Only `residue-winops` changes the machine**, and only through
  `residue-quarantine`, which writes the undo record first. Scanning stays read-only.
- **No real people's data** in code, tests, pictures or docs: made-up app and user
  names only (`C:\Users\Ann`).
- **Rights are given back.** Residue runs as administrator, so everything it opens for
  someone (a setup, an uninstaller, a folder, a web page) goes through
  `residue_winops::rights`, which starts it with the desktop's own rights.
- **Text in the app is whole sentences**, never pieces put together, so that it can be
  translated.
- **Tests that change the machine** use made-up items only, are gated by
  `RESIDUE_PLANT_TESTS=1` and clean up after themselves.
- **Threads of the app go through `life::guard`**, or `guard_work` when they change the PC,
  so an error in one doesn't take the window along and nothing ends in the middle of an
  item.
- **Small files of our own** (settings, history, lists) are read and written with
  `residue_core::keep`, which never leaves half a file.
- **Comments say why**, not what. Each module starts with a short comment on its job.
- **Rules live in one place.** Detectors work against the `SystemView` trait in
  `residue-core`, so they can be tested on any OS with a fake machine. Only
  `residue-winsys` talks to Windows.
- **Proof means checked.** A finding is `proof` only when the thing it points to was
  checked and is gone. Anything unreadable, on a removable or network drive, or run
  through a shell or script is never proof.
- **A recording is not proof.** What only an install recording says is at most a
  "Likely leftover".
- **Protected rules first.** A new detector runs every finding through
  `protect::check` before it is added.
- **UI changes** come with a screenshot or mockup in the pull request, for light and
  dark themes, with Mica on and off. Use made-up apps, not your own.
- **Dependencies**: pin exact versions in the workspace `Cargo.toml`, keep
  `Cargo.lock` committed, and prefer the Windows API over a new crate.

## Format versions

There is no database. In its place, every file format Residue writes has a
version number: the scan report (`schema_version` in `residue-core`), the owner
history (`HISTORY_VERSION`), the quarantine records (`MANIFEST_VERSION`), the
list of ignored items (`IGNORE_VERSION`) and the app records
(`APP_RECORD_VERSION`, see [`docs/app-record.md`](docs/app-record.md)), and a running
install recording (`ACTIVE_VERSION` and `BASELINE_VERSION`, see
[`docs/install-recording.md`](docs/install-recording.md)), and the settings
(`settings.json`, `residue-core`'s `settings.rs`). Any change that alters what an existing field
means, or removes a field, bumps that number in the same commit and is listed in
`CHANGELOG.md`. Adding a new optional field does not.

## Testing a change

To look at the Results screen without scanning (for example on Linux, or for
screenshots), point the app at a saved report:
`RESIDUE_PREVIEW_REPORT=path/to/scan.json cargo run -p residue-app`. Outside
Windows the removal and Quarantine screens then work on made-up results and move
nothing, and the Apps screens show made-up apps. `crates/app/src/desk.rs` and
`crates/app/src/own.rs` list more `RESIDUE_PREVIEW_…` variables for rare situations, such
as a full drive or an interrupted restore.

Tests that uninstall something only use apps the test made itself, on a machine that is
thrown away afterwards. Never point one at a real app.

`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`
and `cargo test --workspace` must pass. CI runs them on Linux (the crates that
need no Windows) and on Windows (everything, including the tests that plant and
remove made-up leftovers). A test with real apps, on video, is started by hand:
see [`docs/cloud-tests.md`](docs/cloud-tests.md). Describe in the
pull request what you checked by hand.

## Changelog

Add your change to `CHANGELOG.md` under **Unreleased**, grouped as Added, Changed,
Fixed, Removed or Security. If people will notice it, also add a plain-language
line to the upcoming entry in [`whats-new.json`](whats-new.json) (the in-app
"What's new"). A security release says only `Security update.` there; the details
go in `CHANGELOG.md`.

## Releases

Done by the maintainer:

1. Everything for the release is on `staging` and has been tested there with the
   staging build.
2. Bump `version` in the workspace `Cargo.toml` (and `Cargo.lock`), move the
   **Unreleased** entries in `CHANGELOG.md` under the new version with the date, and
   mark the entry in `whats-new.json` as released.
3. Merge `staging` into `main` with a merge commit named `Release X.Y.Z`.
4. The `Release` workflow tags the merge commit `vX.Y.Z`, builds the program once, makes
   the setup file out of it, and publishes one GitHub Release with both and the changelog
   section as its notes. Installed copies find it through the exact file names, so don't
   rename or replace files of a release afterwards.

The version only changes in a release, never for staging-only work. `0.0.0` means
nothing has been released yet. Versions follow semantic versioning loosely: the
first release is `0.1.0`, fixes and small features that keep everything compatible
are patch releases (`0.1.x`), and larger features are minor releases (`0.2.0`).

## Security patches

The `Security audit` workflow runs `cargo audit` against the RustSec advisory
database whenever dependencies change. From the first release on it also runs every day:
GitHub only runs timed checks that are on `main`.

- A patch inside the same major version, with no change in behaviour and no code
  change, goes straight to production: bump the dependency and the patch version on
  `main`, add a **Security** entry to `CHANGELOG.md` and `Security update.` to
  `whats-new.json`, push, and let the `Release` workflow tag it. Then bring it back
  with `git checkout staging && git merge --no-ff main`.
- A new major version, a behaviour change, a code change or failing checks go
  through `staging` like any other change.
