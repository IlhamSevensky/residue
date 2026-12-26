#!/bin/sh
# Formats a Rust file after it was edited, so that `cargo fmt --all --check` in CI stays
# green. A file that doesn't parse yet is left as it is.

here=$(dirname "$0")
. "$here/lib.sh"

file=$(field "$(cat)" file_path)
case $file in
  *.rs) ;;
  *) exit 0 ;;
esac
[ -f "$file" ] || exit 0
command -v rustfmt >/dev/null 2>&1 || exit 0
# The edition is the one in Cargo.toml.
rustfmt --edition 2021 -- "$file" >/dev/null 2>&1
exit 0
