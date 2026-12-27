#!/bin/sh
# Tests the hooks with calls as Claude Code sends them. Runs nothing of what they name.
#   sh .claude/hooks/test.sh

here=$(cd "$(dirname "$0")" && pwd)
failed=0

# Works in an empty repository on the branch given, so that the real one doesn't matter.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git -C "$work" init -q -b staging
git -C "$work" -c user.name=Ann -c user.email=ann@example.com commit -q --allow-empty -m start

expect() { # allow|ask|deny, branch, command as in JSON
  git -C "$work" checkout -q -B "$2"
  said=$(cd "$work" && printf '{"tool_name":"Bash","tool_input":{"command":"%s","description":"x"}}' "$3" |
    CI='' GITHUB_ACTIONS='' sh "$here/guard.sh")
  case $said in
    *'"permissionDecision":"ask"'*) got=ask ;;
    *'"permissionDecision":"deny"'*) got=deny ;;
    '') got=allow ;;
    *) got="?? $said" ;;
  esac
  if [ "$got" != "$1" ]; then
    echo "FAILED: $3 (on $2): $got instead of $1"
    failed=1
  fi
}

expect allow staging 'git push origin staging'
expect allow staging 'git push -u origin HEAD'
expect allow staging 'git push'
expect allow staging 'git status && git log --oneline main..staging'
expect allow staging 'git tag -l'
expect allow staging 'git fetch origin main'
expect allow staging 'cargo test -p residue-core'
expect allow staging 'gh api repos/ann/residue/releases'
expect allow staging 'grep -rn \"git push\" docs'
expect allow staging 'residue scan --out report.json'
expect allow staging 'git commit -m \"Say how to git push origin main\"'
expect ask staging 'git push origin main'
expect ask staging 'bash -c \"git push origin main\"'
expect ask staging 'git push origin HEAD:main'
expect ask staging 'git push origin staging:refs/heads/main'
expect ask staging 'cd /tmp && git -C /src/residue push origin \"main\"'
expect ask staging 'echo ok\ngit push origin main'
expect ask staging 'git push --tags'
expect ask staging 'git push origin v0.1.0'
expect ask staging 'git push --force-with-lease origin staging'
expect ask staging 'git push origin +staging'
expect ask main 'git push'
expect ask main 'git push origin HEAD'
expect ask staging 'git tag v0.1.0'
expect ask staging 'GIT_EDITOR=true git tag -a v0.1.0 -m x'
expect ask staging 'gh release create v0.1.0'
expect ask staging 'gh workflow run release.yml'
expect ask staging 'gh api -X POST repos/ann/residue/git/refs -f ref=refs/tags/v1'
expect ask staging 'cargo run -p residue-cli -- remove report.json f-0001'
expect ask staging './target/debug/residue uninstall Zephyr'
expect deny staging 'RESIDUE_PLANT_TESTS=1 cargo test --workspace'
expect deny staging '$env:RESIDUE_PLANT_TESTS = \"1\"; cargo test'

if command -v rustfmt >/dev/null 2>&1; then
  printf 'fn  main( ){}\n' >"$work/a b.rs"
  printf '{"tool_name":"Edit","tool_input":{"file_path":"%s","old_string":"x"}}' "$work/a b.rs" |
    sh "$here/format.sh"
  if [ "$(cat "$work/a b.rs")" != 'fn main() {}' ]; then
    echo 'FAILED: a Rust file was not formatted'
    failed=1
  fi
fi

[ "$failed" = 0 ] && echo 'The hooks work.'
exit "$failed"
