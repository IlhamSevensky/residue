@AGENTS.md

## Claude Code

- `.claude/hooks` formats a Rust file after an edit, and asks before a command that would
  push to `main`, tag, release, or move things on this PC. `sh .claude/hooks/test.sh`
  tests both.
- Skills: `/check-changes` before a commit, `/add-scanner-check` for a new kind of leftover,
  `/run-cloud-test` for the test with real apps.
- Settings of your own belong in `.claude/settings.local.json`, notes in `CLAUDE.local.md`.
  Git ignores both.
