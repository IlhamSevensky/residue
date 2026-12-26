# Contributing to Residue

This file explains how work flows through the repository and what a change needs
before it can be released. Start with [`README.md`](README.md),
[`docs/phase-1.md`](docs/phase-1.md), [`docs/phase-2.md`](docs/phase-2.md) and
[`docs/phase-3.md`](docs/phase-3.md).

## Branches and builds

| Branch | Build | Purpose |
|---|---|---|
| `staging` | CI artifact `residue-staging-windows` (unsigned `residue-staging.exe`) | Everything lands here first and is tested |
| `main` | GitHub Release `vX.Y.Z` with `residue.exe` attached | Only receives releases merged from `staging` |

Staging and production builds never look alike or share data:

| | Staging | Production |
|---|---|---|
| Name | Residue Staging | Residue |
| App | `residue-staging.exe` | `residue.exe` |
| Command line | `residue-cli-staging.exe` | `residue-cli.exe` |
| Version shown | `0.1.0-staging+abc1234` | `0.1.0` |
| Icon | Scan ring with an amber "S" badge | Scan ring |
| Data folder | `%LOCALAPPDATA%\Residue Staging` | `%LOCALAPPDATA%\Residue` |

Only the `Release` workflow builds production, by setting `RESIDUE_CHANNEL=prod`.
Every other build, local ones included, is staging (see
`crates/core/src/channel.rs`).

Open pull requests against `staging`. Never push to `main` directly. The one
exception is the security patch rule below.

Branch protection is not available for this private repository on GitHub's free
plan, so these rules are kept by convention.

## Conventions

- **English only**: code, comments, commit messages, documentation and text in the app.
- **Only `residue-winops` changes the machine**, and only through
  `residue-quarantine`, which writes the undo record first. Scanning stays read-only.
- **Tests that change the machine** use made-up items only, are gated by
  `RESIDUE_PLANT_TESTS=1` and clean up after themselves.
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
  dark themes, with Mica on and off.
- **Dependencies**: pin exact versions in the workspace `Cargo.toml`, keep
  `Cargo.lock` committed, and prefer the Windows API over a new crate.

## Format versions

There is no database. In its place, every file format Residue writes has a
version number: the scan report (`schema_version` in `residue-core`), the owner
history (`HISTORY_VERSION`), the quarantine records (`MANIFEST_VERSION`), the
list of ignored items (`IGNORE_VERSION`) and the app records
(`APP_RECORD_VERSION`, see [`docs/app-record.md`](docs/app-record.md)), and a running
install recording (`ACTIVE_VERSION` and `BASELINE_VERSION`, see
[`docs/install-recording.md`](docs/install-recording.md)). Any change that alters what an existing field
means, or removes a field, bumps that number in the same commit and is listed in
`CHANGELOG.md`. Adding a new optional field does not.

## Testing a change

To look at the Results screen without scanning (for example on Linux, or for
screenshots), point the app at a saved report:
`RESIDUE_PREVIEW_REPORT=path/to/scan.json cargo run -p residue-app`. Outside
Windows the removal and Quarantine screens then work on made-up results and move
nothing, and the Apps screens show made-up apps.

Tests that uninstall something only use apps the test made itself, on a machine that is
thrown away afterwards. Never point one at a real app.

`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`
and `cargo test --workspace` must pass. CI runs them on Linux (the crates that
need no Windows) and on Windows (everything, including the tests that plant and
remove made-up leftovers). Describe in the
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
4. The `Release` workflow tags the merge commit `vX.Y.Z`, builds `residue.exe` and
   publishes a GitHub Release with the changelog section as its notes.

The version only changes in a release, never for staging-only work. `0.0.0` means
nothing has been released yet. Versions follow semantic versioning loosely: the
first release is `0.1.0`, fixes and small features that keep everything compatible
are patch releases (`0.1.x`), and each new phase is a minor release (`0.2.0` for
phase 2).

## Security patches

The `Security audit` workflow runs `cargo audit` against the RustSec advisory
database every day and on every push.

- A patch inside the same major version, with no change in behaviour and no code
  change, goes straight to production: bump the dependency and the patch version on
  `main`, add a **Security** entry to `CHANGELOG.md` and `Security update.` to
  `whats-new.json`, push, and let the `Release` workflow tag it. Then bring it back
  with `git checkout staging && git merge --no-ff main`.
- A new major version, a behaviour change, a code change or failing checks go
  through `staging` like any other change.

## Reporting security issues

Please don't open a public issue for a security problem. Contact the maintainer
privately through GitHub instead.
