---
name: run-cloud-test
description: Starts Residue's test with real apps on a throwaway GitHub Windows machine and reads its result. Use it when someone asks for the cloud test, or after a change to scanning, uninstalling or Quarantine that made-up tests can't show.
argument-hint: "[remove|uninstall|record|popular] [apps]"
disable-model-invocation: true
---

# Run the cloud test

`docs/cloud-tests.md` says what each part does. It tests the program of a green CI run, not
the working copy, and needs the right to start workflows in the repository.

1. Find the build: the newest green CI run of `staging`, or the run of the commit in
   question.

   ```sh
   gh api "repos/{owner}/{repo}/actions/workflows/ci.yml/runs?branch=staging&status=success&per_page=1" --jq '.workflow_runs[0] | [.id, .head_sha] | @tsv'
   ```

2. Start only what answers the question. `$ARGUMENTS` can name a part and, for `popular`,
   the apps.

   ```sh
   gh api -X POST repos/{owner}/{repo}/actions/workflows/cloud-test.yml/dispatches \
     -f ref=staging -f 'inputs[ci_run]=RUN_ID' -f 'inputs[part]=remove'
   ```

   For the popular apps: `-f 'inputs[part]=popular' -f 'inputs[apps]=firefox,obs'`.
3. Wait for the run to end, then read its summary. Videos, pictures and `results.json` are
   on the branch `cloud-test-results`, the table of the popular apps is `table.md` on
   `cloud-test-popular`. Each run replaces them.
4. Judge it in this order: **wrong claims** (something offered that isn't the removed
   app's), things that didn't come back the same, then what was missed. A wrong claim is
   fixed first, with a test in `crates/scan/tests/lookalikes.rs` that has a made-up name.

Rules that stay: no accounts, no app whose licence the maintainer hasn't accepted in
`tests/cloud/popular.json`, and nothing in the results that names a person or a real PC.
