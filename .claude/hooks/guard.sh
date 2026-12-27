#!/bin/sh
# Looks at a command before it runs. It asks the person before anything that releases
# Residue or changes this PC's own apps, and stops tests that are only for throwaway
# machines. It reads the command and the name of the branch, and changes nothing.
#
# A help against mistakes, not a lock: branch rules on GitHub are the lock.

here=$(dirname "$0")
. "$here/lib.sh"

command=$(field "$(cat)" command)
[ -n "$command" ] || exit 0

release='Releases are done by the maintainer (CONTRIBUTING.md, Releases). Go on only if they asked for exactly this.'
rewrite='This replaces commits that others may have. Go on only if the person asked for exactly this.'
plant='These tests plant and remove things in Windows, so they run only in CI on a throwaway machine. Push the branch and read the CI run instead.'
moves='This moves or uninstalls things on this PC for real. Go on only if the person asked for exactly this.'

on_main() {
  [ "$(git rev-parse --abbrev-ref HEAD 2>/dev/null)" = main ]
}

check_push() {
  target=''
  words=0
  for w in "$@"; do
    case $w in
      --tags | --follow-tags | --mirror | --all | --prune) answer ask "$release" ;;
      --force* | -f | -d | --delete) answer ask "$rewrite" ;;
      -*) ;;
      *)
        words=$((words + 1))
        case $w in +*) answer ask "$rewrite" ;; esac
        [ "$words" -gt 1 ] && target="$target ${w##*:}"
        ;;
    esac
  done
  for t in $target; do
    case $t in
      main | refs/heads/main | refs/tags/* | v[0-9]*) answer ask "$release" ;;
      HEAD) on_main && answer ask "$release" ;;
    esac
  done
  # Without a branch named, git pushes the one that is checked out.
  if [ -z "$target" ] && on_main; then answer ask "$release"; fi
}

check_git() {
  # Options of git itself come before the word that says what to do.
  while [ $# -gt 0 ]; do
    case $1 in
      -C | -c | --git-dir | --work-tree) shift; [ $# -gt 0 ] && shift ;;
      -*) shift ;;
      *) break ;;
    esac
  done
  [ $# -gt 0 ] || return 0
  what=$1
  shift
  case $what in
    push) check_push "$@" ;;
    tag)
      case ${1:-} in
        '' | -l | --list | -n* | --contains | --points-at | --sort*) ;;
        *) answer ask "$release" ;;
      esac
      ;;
    commit)
      top=$(git rev-parse --show-toplevel 2>/dev/null)
      if [ -f "$top/crates/core/Cargo.toml" ] && command -v cargo >/dev/null 2>&1 &&
        ! cargo fmt --all --check >/dev/null 2>&1; then
        answer deny 'The code is not formatted, and CI would fail. Run `cargo fmt --all`, add the changes and commit again.'
      fi
      ;;
  esac
}

check_gh() {
  case "$*" in
    'release create'* | 'release edit'* | 'release upload'* | 'release delete'* | 'workflow run release'*)
      answer ask "$release" ;;
    api*/releases* | api*/git/refs* | api*/merges* | api*/dispatches*)
      case " $* " in
        *' -X'* | *' --method'* | *' -f'* | *' -F'* | *' --field'* | *' --raw-field'* | *' --input'*)
          answer ask "$release" ;;
      esac
      ;;
  esac
}

# One part of a line: what stands between ; & | and new lines.
check() {
  # Settings in front: `NAME=value command`.
  while [ $# -gt 0 ]; do
    case $1 in
      [A-Za-z_]*=*) shift ;;
      sudo | env | exec | time | '(' | '{') shift ;;
      *) break ;;
    esac
  done
  [ $# -gt 0 ] || return 0
  tool=$1
  shift
  case $tool in
    git | git.exe) check_git "$@" ;;
    gh | gh.exe) check_gh "$@" ;;
    sh | bash | dash | pwsh | powershell | powershell.exe)
      while [ $# -gt 0 ]; do
        case $1 in
          -c | -lc | -Command | -command) shift; check "$@"; return 0 ;;
          -*) shift ;;
          *) return 0 ;;
        esac
      done
      ;;
    cargo | cargo.exe)
      case " $* " in
        *' residue-cli '*' remove '* | *' residue-cli '*' uninstall '* | *' residue-cli '*' delete '*)
          answer ask "$moves" ;;
      esac
      ;;
    *residue*)
      case ${1:-} in remove | uninstall | delete | restore) answer ask "$moves" ;; esac
      ;;
  esac
}

if [ "${CI:-}" != true ] && [ "${GITHUB_ACTIONS:-}" != true ]; then
  case $command in
    *RESIDUE_PLANT_TESTS*=*1*) answer deny "$plant" ;;
  esac
fi

# Words are split at spaces only. No file names are filled in for `*`.
set -f
printf '%s\n' "$command" | tr ';&|' '\n\n\n' | tr -d "\"'" | {
  while IFS= read -r line; do
    # shellcheck disable=SC2086
    set -- $line
    check "$@"
  done
}
