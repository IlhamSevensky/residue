---
name: add-ui-text
description: Adds or changes a text that people see in Residue, in English and Indonesian, and checks it on the screen. Use it for any new label, button, message, error or reason, for a wording fix, and when the test of residue-text says that a text is missing.
---

# Add or change a text

Read `docs/translating.md` first. It says how each crate writes a text, how to write
Indonesian, and which words Residue uses.

1. Write the English text where it is used: `@tr(…)` in `.slint`, `tr!` or `trn!` in
   `crates/app`, a plain sentence in the other crates. Whole sentences, no pieces.
   - Say what happened and what the person can do. No blame, no codes, no jargon.
   - Keep the approved labels: Safe to remove, Likely leftover, Possible leftover, View
     only, Protected.
   - Never promise more than the code checks. "No installed app seems to use this" is
     true; "This is safe" isn't, unless it is proof.
2. `cargo run -p residue-text --example sync` lists what has no translation yet. Fill in
   its `msgstr` in `crates/text/lang/id/LC_MESSAGES/residue-app.po`, written for the screen
   and not word for word. When a place in the text is a sentence or a label itself, put
   `#. translate {0}` above the entry.
   A string that nobody sees goes in `crates/text/lang/not-shown.txt` instead.
3. `cargo test -p residue-text`. For a sentence of another crate with something filled in,
   add a case to `crates/text/tests/shown.rs`.
4. Look at it in both languages with the `take-screenshots` skill: nothing is cut off, and
   it reads well next to what stands around it.
5. A change that people will notice gets its lines in `CHANGELOG.md` and `whats-new.json`.
