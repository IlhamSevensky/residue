# Residue

A Windows app that uninstalls one app at a time and finds what removed apps left behind.
Everything it moves goes to its own Quarantine first and can be restored. Rust, with the
window in [Slint](https://slint.dev).

A mistake here deletes someone's files. **When a rule isn't sure, it holds back.** Not
finding a leftover is a small fault; offering something that is still used is a big one.

Read [docs/coding-guidelines.md](docs/coding-guidelines.md) before you write code. It has
the architecture, names, errors, unsafe code and tests. [CONTRIBUTING.md](CONTRIBUTING.md)
has branches, format versions, changelog and releases.

## Always

- Work on a branch from `staging`. Never push to `main`, tag, publish a release or change
  the version: the maintainer does that.
- Only `crates/winops` changes the machine, and only through `crates/quarantine`, which
  writes the undo record first. `scan` and `winsys` read only.
- Every fault gets a test that fails without the fix. Never skip or loosen a test to get a
  green run.
- Everything in the repository is in English, except the app's texts in its other
  languages. Every text that people see is in English and Indonesian: see
  [docs/translating.md](docs/translating.md). App, people and company names in code,
  tests, pictures and docs are made up (Zephyr, Orbit, `C:\Users\Ann`).
- This repository is public. Don't describe a security hole in a commit, issue or log
  before its fix is on `staging`. Reports go through [SECURITY.md](SECURITY.md).
- A change people will notice gets a line in `CHANGELOG.md` under **Unreleased** and one in
  `whats-new.json`. A security fix says only "Security update." in `whats-new.json`.
- A change in the meaning of a stored field bumps that format's version.

## Checking a change

```sh
cargo fmt --all --check
cargo test -p residue-core -p residue-scan -p residue-quarantine -p residue-removal -p residue-record -p residue-watch -p residue-text --locked
```

Those crates run anywhere. For the rest:

- **On Windows:** `cargo clippy --workspace --all-targets --locked -- -D warnings`, then
  `cargo test --workspace --locked`. Tests that change Windows skip themselves; they run in
  CI, where `RESIDUE_PLANT_TESTS=1` is set. Never set it on a PC that someone uses.
- **Elsewhere:** `rustup target add x86_64-pc-windows-gnu`, then
  `cargo clippy --target x86_64-pc-windows-gnu --workspace --all-targets --locked -- -D warnings`.
  It checks the Windows code without linking it. `cargo check -p residue-app` checks the
  preview for other systems, which CI doesn't build.

CI on a push to `staging` or a pull request has the last word.

## Things that surprise

- Most of `crates/app` also builds on Linux and macOS, with made-up apps and results behind
  the same traits (`desk.rs`, `apps/fake.rs`). `RESIDUE_PREVIEW_…` variables open a screen
  directly, so it can be looked at without Windows.
- `crates/app`'s own tests run last in CI: Windows remembers programs whose window was
  open, and a scan takes those for apps in use.
- Residue usually runs as administrator. What it opens for someone goes through
  `residue_winops::rights`; what it changes in the person's own folders runs inside
  `account::with_usual_rights`.
- A debug or CI build is "Residue Staging" with its own data folder. Only the Release
  workflow builds "Residue".
- "Can't be read" is not "missing". See `PathState` and `surely_missing`.
