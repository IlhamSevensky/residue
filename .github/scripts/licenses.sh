#!/bin/sh
# Writes the licenses of every crate that ends up in the Windows programs, with their
# texts: sh .github/scripts/licenses.sh > third-party-licenses.txt
set -e
cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc |
  jq -r '
    (.packages | map({(.id): .}) | add) as $all
    | (.resolve.nodes | map({(.id): [.deps[] | select(any(.dep_kinds[]; .kind == null)) | .pkg]}) | add) as $needs
    | def reach($seen; $new):
        if ($new | length) == 0 then $seen
        else ($seen + $new) as $s | reach($s; ([$new[] | $needs[.][]] | unique) - $s) end;
      reach([]; [$all[] | select(.name == "residue-app" or .name == "residue-cli") | .id])
    | map($all[.]) | map(select(.source)) | sort_by(.name)[]
    | [.name, .version, (.license // "see its license file"), (.repository // ""), .manifest_path]
    | join("\t")' |
  tr -d '\r' |
  while IFS="$(printf '\t')" read -r name version license from manifest; do
    printf '\n==== %s %s ====\nLicense: %s\n%s\n' "$name" "$version" "$license" "$from"
    dir=$(dirname "$(printf %s "$manifest" | tr '\\' /)")
    for f in "$dir"/LICEN[CS]E* "$dir"/COPYING* "$dir"/NOTICE*; do
      if [ -f "$f" ]; then printf '\n'; cat "$f"; fi
    done
  done
