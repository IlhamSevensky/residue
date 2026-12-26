# Third-party notices

## Code included in Residue

No third-party source code is copied into Residue at this time. If code is
taken from another project later, its license text and copyright notice are
added here and the changed files are marked.

## Projects studied

Residue's rules were written from notes on how these projects work. No code was
translated from them.

- **Bulk Crap Uninstaller**, Copyright (c) 2017 Marcin Szeniak, Apache License 2.0.
  https://github.com/BCUninstaller/Bulk-Crap-Uninstaller
  Used for: the list of folder names that are never offered, junk detection
  ideas and confidence weighting.
- **RID Uninstaller**, MIT License.
  https://github.com/Buggo404/RID-Uninstaller
  Used for: whole-name matching only (no fuzzy matching), scoring ideas, and which
  of Windows' event providers follow an installation.

## Algorithms

- Date conversion in `crates/core/src/time.rs` follows Howard Hinnant's public
  domain `civil_from_days` algorithm.

## Dependencies

Residue's Rust dependencies are listed in `Cargo.lock`. They are under MIT,
Apache-2.0 or similar permissive licenses; each crate's license ships with the
crate. The Slint UI (phase 1b) is used under the Slint Royalty-free License 2.0,
with attribution through the About screen.
