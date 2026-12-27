# Coding guidelines

How code in this repository is written, for people and for coding assistants. It
describes what the code does today. When you change a habit, change this page in the same
commit.

The base is Rust's own: the [API guidelines](https://rust-lang.github.io/api-guidelines/),
`rustfmt` with its defaults, and Clippy without warnings. This page adds what is
particular to Residue. Branches, versions and releases are in
[CONTRIBUTING.md](../CONTRIBUTING.md).

## What comes first

1. **Nobody loses something they need.** Not finding a leftover is a small fault.
   Offering a file that an app still uses is a big one. When a rule isn't sure, it holds
   back.
2. **Whatever is done can be undone.** The record of a removal is on disk before the first
   thing moves.
3. **The program says what it knows**, and also what it couldn't check.

Speed, short code and more finds come after these. A check that guards one of them isn't
removed to make something faster.

## Architecture

Each crate has one job. Dependencies go down this list, never up:

| Crate | Job | May |
|---|---|---|
| `residue-app`, `residue-cli` | Show things and take orders | Call the crates below |
| `residue-removal` | Runs a scan, an uninstall or a removal from start to end | Start the administrator helper |
| `residue-record` | Records what an installer does, and works out what is the app's | Start its own helper |
| `residue-recorder` | The service: hands Windows' reports to the rules and writes down what they say | Read Windows, and write to one folder |
| `residue-winops` | The only crate that changes the machine | Change Windows, when asked by the crates above |
| `residue-winsys` | Reads Windows | Read only |
| `residue-quarantine` | Decides what may move, and writes the undo record | Work through the `Ops` trait |
| `residue-scan` | Finds leftovers | Work through the `SystemView` trait |
| `residue-watch` | The rules for recording apps on their own | Nothing outside of itself but its own small files |
| `residue-core` | Data types, paths, names, protected rules | Nothing outside of itself but its own small files |
| `residue-text` | What the app says, in each language | Nothing outside of itself. Only the app uses it |

- **Rules don't know Windows.** What to offer and what to protect is decided in `core`,
  `scan` and `quarantine`, which build and run their tests on any system. They see the
  machine through a trait: `SystemView` for reading, `Ops` for changing. Tests put a made-up
  machine behind it.
- **Changing goes one way**: `residue-quarantine` checks the item, writes the record and
  only then calls `Ops`, which `residue-winops` implements. Nothing else deletes, moves
  or edits what isn't Residue's own.
- **Check twice.** Between a scan and a removal everything can change. Whatever a decision
  rests on is read again right before the act, on the same open handle where Windows
  allows that.
- **Input from outside is not trusted.** The registry, shortcuts, manifests, record files
  and lines from the pipe can hold anything. They are parsed into types at the edge, with
  limits, and a value that doesn't fit is left out, not repaired.
- **The window is thin.** `residue-app` turns results into rows and clicks into calls.
  Anything worth a test sits lower. Slow work runs on a thread of its own, through
  `life::guard`, or `life::guard_work` when it changes the PC.
- Small files of our own (settings, history, lists) are read and written with
  `residue_core::keep`, which never leaves half a file.

### Files and modules

- A module has one subject, and its first lines (`//!`) say which.
- When a file grows past about 600 lines, look whether it holds two subjects. Split it by
  subject, into a folder with the same name (`apps.rs` and `apps/record.rs`), not by kind
  ("types", "helpers", "utils").
- Things are as private as they can be: private, then `pub(super)`, `pub(crate)`, `pub`.
- Imports are in three groups with an empty line between them: `std`, other crates, this
  crate. `use super::*` is for test modules.

## Names

- Rust's usual cases. Words are written out: `folder`, `key`, `uninstall`. Known short
  forms are fine (`msi`, `pid`, `hwnd`), as are one-letter names inside a few lines.
- A name says what a thing is to the person using Residue, in the words of the app:
  *leftover*, *Quarantine*, *recording*. Not `item2`, `data`, `manager` or `handler`.
- A function that answers something is a noun or a question: `owner_of`, `is_judgeable`,
  `surely_missing`. One that does something is a verb: `restore`, `forget`. One that
  only looks doesn't have a verb that sounds like acting.
- No `get_` in front. Conversions follow Rust: `as_`, `to_`, `into_`, `from_`.
- A yes or no in an argument is hard to read where it is called. Prefer an `enum`, or two
  functions, unless the name of the function already explains it.
- Values that must not be mixed up get types: `Scope`, `Phase`, `Screen`, not numbers.
- Numbers with a meaning are constants with a comment that says where they come from.

## Errors

- A function that can fail returns `Result`. `OpError` says what happened in terms the
  callers need (`Missing`, `InUse`, `AccessDenied`, `Refused` with a reason); a reason
  shown to people is a whole sentence.
- "Not there", "can't be read" and "there" are three answers. Never turn an unreadable
  thing into a missing one: see `PathState` and `surely_missing`.
- `unwrap`, `expect` and indexing are for tests, and for what the lines above have just
  made certain. Data from outside never gets that far.
- A failure that changes nothing for the person may be dropped with `let _ =`, and a
  comment says why that is fine when it isn't plain.
- One bad entry doesn't stop a scan. It is noted in the report's coverage, so that the
  person can see what wasn't read.
- Errors for people say what happened to their things first ("Nothing was moved."), then
  what they can do.

## Unsafe code and Windows calls

- `unsafe` lives in `residue-winsys`, `residue-winops` and a few window calls of the app. The other crates have `#![forbid(unsafe_code)]`.
- Every `unsafe` block has a `// SAFETY:` comment that says why this call is right:
  who owns the memory, how long it lives, what size the buffer has. `clippy` checks that
  there is one. An `unsafe fn` has a `# Safety` section for its callers.
- Keep the block as small as the call, and wrap it in a safe function with plain types.
  No raw pointers, handles or `PCWSTR` leave the crate.
- What Windows hands out is closed by a type with `Drop` (`Handle`, `Com`, `Sc`), never by
  hand on each way out.
- Prefer the documented owner of a thing over its storage: the service control manager
  rather than the registry keys of services, Task Scheduler rather than its files.
- Paths are never followed through links or junctions by accident. Folders that will be
  changed are opened with the "don't follow" flag and checked on that handle.
- Programs are started by their full path. Libraries are loaded from the Windows folder
  only.
- Residue often runs as administrator. Whatever it opens *for* someone goes through
  `residue_winops::rights`, which gives those rights back.
- Whatever changes something in the person's own folders runs inside
  `account::with_usual_rights`, and small files of our own go through `residue_core::keep`,
  which does that. Any program can put a link there between two steps.
- Folders come from `account::folder`, which asks Windows, and not from the environment,
  which the person's programs can change.
- Prefer a Windows call over a new dependency.

## Text for people

- Everything a person reads follows the approved wording: whole sentences, plain words,
  no jargon from the registry unless it is about the registry, no blame, no exclamation
  marks. The labels **Safe to remove**, **Likely leftovers**, **Possible leftovers**,
  **View only** and **Protected** always mean the same.
- Never build a sentence out of pieces, and never decide something by looking at a text.

## Tests

- Every fault gets a test that fails without the fix, next to the others of its subject.
- Test names are sentences about behaviour:
  `an_install_folder_that_may_be_shared`, not `test_claim_2`.
- Rules are tested against a made-up machine (`crates/scan/tests/common`), including what
  must *not* be found: see the traps in `crates/scan/tests/lookalikes.rs`.
- Every new rule for what is a leftover gets a trap in `tests/accuracy`, which asks the same
  on real Windows. See [accuracy.md](accuracy.md).
- What only real Windows can show is tested there, with things the test made itself. Such
  tests run only where `RESIDUE_PLANT_TESTS=1` is set, which is CI, and clean up after
  themselves.
- A test that needs a failure in the middle asks for it by name (`RESIDUE_FAIL_AT`), which
  only debug builds listen to.
- Apps, people and companies in tests are made up: Zephyr, Orbit, `C:\Users\Ann`.
- Don't switch off, skip or loosen a test to get a green run. If it is wrong, say why in
  the commit that changes it.

## Comments

- They say why: the reason, the case that made it necessary, the promise to the caller.
  What the code does, the code says.
- Everything `pub` that isn't plain from its name has a `///` line.
- Short sentences, present tense. No names of tools or tickets, no history ("now",
  "changed to"): that is what commits are for.

## Before you push

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

On Linux or macOS, test the crates that need no Windows (`-p residue-core -p residue-scan
-p residue-quarantine -p residue-removal -p residue-record -p residue-watch -p residue-text`), and let the
compiler check the rest with `cargo clippy --target x86_64-pc-windows-gnu --workspace --all-targets`.
`cargo check -p residue-app` keeps the window's preview for other systems working.

A commit does one thing. Its title says what changes for the reader, in the present tense;
the body says why. Everything in the repository is in English, except the
app's texts in its other languages.
