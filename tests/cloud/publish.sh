#!/usr/bin/env bash
# Puts a folder of results on a branch of its own: publish.sh <folder> <branch> <message>
# One commit, replaced each time, so that videos never pile up in the repository.
#
# The folder comes from a machine that ran real setups, and this has the right to push. So
# nothing in it may be taken for a repository, with settings and programs of its own.
set -euo pipefail
folder=$1 branch=$2 message=$3
[ -d "$folder" ]
find "$folder" \( -name .git -o -name .gitattributes -o -name .gitmodules -o -name .lfsconfig -o -type l \) \
  -prune -exec rm -rf {} +
# Nor may settings of the machine, such as those of git-lfs, start something for a file in it.
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_ATTR_NOSYSTEM=1
GIT_DIR=$(mktemp -d)
GIT_WORK_TREE=$(cd "$folder" && pwd)
export GIT_DIR GIT_WORK_TREE
echo "Run ${GITHUB_RUN_ID:-}" > "$GIT_WORK_TREE/run.txt"
git init -q -b "$branch"
git config user.name 'github-actions[bot]'
git config user.email '41898282+github-actions[bot]@users.noreply.github.com'
git add -A
git commit -q -m "$message, run ${GITHUB_RUN_ID:-}"
# shellcheck disable=SC2016 # git runs it, with the token still in the environment
git -c core.hooksPath=/dev/null -c credential.https://github.com.helper='!f() { echo username=x; echo "password=$GH_TOKEN"; }; f' \
  push -q -f "${PUBLISH_TO:-https://github.com/$GITHUB_REPOSITORY}" "$branch"
