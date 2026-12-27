#!/bin/sh
# take.sh FOLDER [light]: a picture of every screen in every language.
set -eu
out=${1:?"say where the pictures go"}
root=$(cd "$(dirname "$0")/../../.." && pwd)
cargo build --manifest-path "$root/Cargo.toml" -p residue-app --locked
app="$root/target/debug/residue-app"
mkdir -p "$out"
out=$(cd "$out" && pwd)
[ "${2:-}" != light ] || export RESIDUE_PREVIEW_LIGHT=1
export RESIDUE_PREVIEW_PACE=250 SLINT_SCALE_FACTOR=1

run() {
    if [ -z "${DISPLAY:-}" ] && [ "$(uname)" = Linux ]; then
        xvfb-run --auto-servernum --server-args="-screen 0 1400x1000x24" "$app"
    else
        "$app"
    fi
}

for language in en id; do
    mkdir -p "$out/$language"
    export RESIDUE_PREVIEW_LANGUAGE=$language RESIDUE_PREVIEW_PICTURES="$out/$language"
    RESIDUE_PREVIEW_ROLE=setup run 2>"$out/$language-setup.log" &
    RESIDUE_PREVIEW_REPORT="$root/docs/sample-report.json" run 2>"$out/$language-main.log" &
    # Two at a time, each on a screen of its own.
    sleep 1
done
wait
for language in en id; do
    count=$(find "$out/$language" -name '*.png' | wc -l)
    echo "$language: $((count)) pictures in $out/$language"
done
