---
name: check-changes
description: Runs the checks that fit what changed in Residue before a commit or a push, and reads the CI run afterwards. Use it when code is ready to commit, when someone asks whether a change passes, or when CI is red.
---

# Check a change

1. See what changed: `git status --short` and `git diff --stat`.
2. Run what fits. Start independent commands at the same time.

   | Changed | Run |
   |---|---|
   | Any Rust file | `cargo fmt --all --check` |
   | `core`, `scan`, `quarantine`, `removal`, `record`, `watch`, `text`, or any text that people see | `cargo test -p residue-core -p residue-scan -p residue-quarantine -p residue-removal -p residue-record -p residue-watch -p residue-text --locked` |
   | The same, elsewhere than on Windows | `cargo clippy` with the same `-p` list and `--all-targets --locked -- -D warnings` |
   | Anything that is only for Windows | On Windows `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked`; elsewhere the same clippy with `--target x86_64-pc-windows-gnu` |
   | `crates/app` | `cargo check -p residue-app --all-targets` on Linux or macOS too: CI doesn't build the preview |
   | `.claude/hooks` | `sh .claude/hooks/test.sh` |

   Never set `RESIDUE_PLANT_TESTS=1` outside CI. Those tests change Windows.
3. Look at the diff once more as a reviewer:
   - Could this offer or move something that is still used? Which test shows that it doesn't?
   - Is there a test that fails without the change?
   - Do the pages in `docs/`, `CHANGELOG.md` and `whats-new.json` still tell the truth?
   - Is every text that people see in both languages, and the rest in English, with made-up names, and without anything from this PC?
4. After a push, read the run of that commit:

   ```sh
   gh api "repos/{owner}/{repo}/actions/runs?head_sha=$(git rev-parse HEAD)" --jq '.workflow_runs[] | [.id, .name, .status, .conclusion] | @tsv'
   gh api repos/{owner}/{repo}/actions/runs/RUN_ID/jobs --jq '.jobs[] | [.id, .name, .conclusion] | @tsv'
   gh api repos/{owner}/{repo}/actions/jobs/JOB_ID/logs | grep -nE "FAILED|panicked|error(\[|:)"
   ```

   A red run is fixed at its cause. Don't rerun it until it passes by luck: a test that
   fails sometimes is a fault too.

Say what ran, what it showed, and what only CI or a person can still check.
