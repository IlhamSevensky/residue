#!/usr/bin/env bash
# What the cloud test does with things that it didn't make itself.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
room=$(mktemp -d)
trap 'rm -rf "$room"' EXIT

# A folder of results with a repository of its own in it, whose settings start a program.
mkdir -p "$room/out/part/.git"
git init -q "$room/out"
git -C "$room/out" config core.fsmonitor "touch $room/ran; false"
printf '#!/bin/sh\ntouch %s/ran\n' "$room" > "$room/out/.git/hooks/pre-commit"
chmod +x "$room/out/.git/hooks/pre-commit"
ln -s /etc/hostname "$room/out/link"
echo fine > "$room/out/part/results.md"
# Files that make git run what this machine has set up for them, as git-lfs does, and send it
# somewhere else with the right to push.
echo '*.bin filter=made-up' > "$room/out/.gitattributes"
printf '[lfs]\n\turl = https://example.invalid/\n' > "$room/out/.lfsconfig"
echo x > "$room/out/part/a.bin"
export GIT_CONFIG_GLOBAL="$room/machine"
git config --global filter.made-up.clean "touch $room/ran; cat"
mkdir "$room/hooks"
printf '#!/bin/sh\ntouch %s/ran\n' "$room" | tee "$room/hooks/pre-push" > "$room/hooks/pre-commit"
chmod +x "$room/hooks/"*
git config --global core.hooksPath "$room/hooks"
git init -q --bare "$room/there"
GITHUB_RUN_ID=7 PUBLISH_TO="$room/there" "$here/publish.sh" "$room/out" results "Made up"
[ ! -e "$room/ran" ]
unset GIT_CONFIG_GLOBAL
files=$(git -C "$room/there" ls-tree -r --name-only results | tr '\n' ' ')
[ "$files" = "part/a.bin part/results.md run.txt " ]
# The token is only for GitHub.
grep -q 'credential.https://github.com.helper' "$here/publish.sh"

# Only builds of this repository's own commits.
command -v pwsh > /dev/null || { echo "No pwsh here, so get-build.ps1 wasn't tested"; exit 0; }
mkdir "$room/bin"
cat > "$room/bin/gh" <<'GH'
#!/bin/sh
case "$1 $2" in
  "run list") echo "$*" >> "$ASKED"; echo 5 ;;
  "run download") touch "$DOWNLOADED" ;;
  "api "*) echo "{\"head_repository\":{\"full_name\":\"$FROM\"},\"event\":\"$EVENT\",\"path\":\".github/workflows/ci.yml\"}" ;;
esac
GH
chmod +x "$room/bin/gh"
export PATH="$room/bin:$PATH" GITHUB_REPOSITORY=ann/orbit ASKED="$room/asked" DOWNLOADED="$room/downloaded"
get() { FROM=$1 EVENT=$2 pwsh -NoProfile "$here/get-build.ps1" -Run "$3" -To "$room/dist" > "$room/said" 2>&1; }
for other in "bo/orbit push 9" "ann/orbit pull_request 9" "bo/orbit pull_request_target "; do
  IFS=' ' read -r from event run <<< "$other"
  if get "$from" "$event" "${run:-}"; then echo "Took a build of $other"; exit 1; fi
  [ ! -e "$room/downloaded" ]
done
get ann/orbit push ""
[ -e "$room/downloaded" ] && grep -q '^5$' "$room/said" && grep -q -- '--event push' "$room/asked"
echo "The scripts of the cloud test are fine"
