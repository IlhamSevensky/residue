#!/bin/sh
# Writes the answers of a CI run to tests/accuracy/expected. Look at every changed line in
# `git diff` before you commit it: each one is a decision. The rules that hold for any table
# (docs/accuracy.md) are checked by run.ps1 and can't be accepted away.
# Usage: sh tests/accuracy/accept.sh <CI run id>
set -eu
cd "$(dirname "$0")/expected"
# Anyone can open a pull request, whose run then says what they like.
from=$(gh api "repos/{owner}/{repo}/actions/runs/$1" --jq '.head_repository.full_name == .repository.full_name')
if [ "$from" != true ]; then
  echo "Run $1 is of another repository" >&2
  exit 1
fi
gh api "repos/{owner}/{repo}/actions/runs/$1/jobs?per_page=100" --jq '.jobs[] | select(.name | startswith("Accuracy")) | .id' |
  while read -r job; do
    gh api "repos/{owner}/{repo}/actions/jobs/$job/logs"
  done | tr -d '\r' | sed -E 's/^[0-9T:.-]+Z //' |
  awk -F'\t' '$1 == "TABLE" && $2 ~ /^[a-z0-9-]+$/ { f = $2 ".tsv"; sub(/^TABLE\t[^\t]*\t/, ""); if (f in seen) print >> f; else { seen[f] = 1; print > f } }'
git status --short .
