---
name: add-scanner-check
description: Adds a new kind of leftover to Residue's scan, such as another registry place, folder or file that removed apps leave behind. Use it when a scan should find something it doesn't find yet, or when a rule for what counts as a leftover has to change.
---

# Add a check to the scan

Read `docs/scanning.md` and the "What comes first" part of `docs/coding-guidelines.md`
first. A new check may find less than hoped. It may never offer something that is in use.

## Decide before writing

Answer these in a few lines, and put the answers in the module's first comment:

- **What is it**, who makes it, and what breaks if a live one is removed?
- **What proves that it is dead?** `Proof` is only for something that points to a file
  that was checked and is gone (`surely_missing`). Known to be a removed app's: `Strong`.
  Only nobody claims it: `Weak`.
- **What looks the same and isn't a leftover?** Portable apps, another version, another
  app of the same maker, a name that begins the same, a drive that isn't connected,
  something that can't be read, Windows' own.
- **Can it be put back exactly?** If not, it is shown and not offered (`view_only`), or it
  isn't shown.

If the answer to the third is "nothing", look again at a real machine or in the docs.

## Where things go

1. `crates/core/src/system.rs`: a type for one entry as Windows has it, and a method on
   `SystemView` that returns `Result<Read<…>, SourceError>`. No judgement here.
2. `crates/winsys`: reads it. Read only, with a limit on how much, an error per entry that
   can't be read, and a `// SAFETY:` line for every `unsafe` block.
3. `crates/scan`: the rule, in the module of its subject (`proofs.rs` for missing
   programs, `unclaimed/` for things nobody uses) or a new one. Call it from
   `scan_with_progress`. Report `Coverage` for the source, also when it is empty or can't be
   read, and add findings with `Scan::add_with`, which applies the protected rules.
4. `crates/core/src/model.rs`: a new `EvidenceKind` only when no existing one says it. Sentences
   follow the approved wording and have to work in the app, the command line and a report.
5. A new kind of `Target` is a bigger step: `quarantine` (allow-list, undo record,
   recheck), `winops` (take, put back, flush) and the format version all have to know it.
   Open an issue first.

If living things are named or placed by what you read, add them to the alive inventory
(`unclaimed/alive.rs`) as well: that is what keeps other checks from offering them.

## Tests

- `crates/scan/tests/common/mod.rs` is the made-up machine. Give it a list for the new
  source.
- One test that finds the leftover, and one for each look-alike from above, which must
  not be offered. `crates/scan/tests/lookalikes.rs` has two apps full of traps: add yours.
- A test that an unreadable source gives no findings and is named in the coverage.
- `crates/cli/tests/planted.rs` or `sources.rs`: the same on real Windows, with things the test
  makes and removes itself. It only runs in CI.

- `tests/accuracy/stories.ps1`: plant it with one of the made-up apps, and a trap for each
  look-alike with the others. `docs/accuracy.md` says how the expected answers change.

## Afterwards

Add the source to the tables in `docs/scanning.md`, a line to `CHANGELOG.md` and, when people
will notice it, `whats-new.json`. Then `/check-changes`.
