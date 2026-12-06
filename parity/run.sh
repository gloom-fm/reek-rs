#!/usr/bin/env bash
# Runs the smell oracle and `reek-rs --smells` on the same files and compares
# the smells.
#
#   parity/run.sh [FILE_OR_DIR...]     (default: parity/fixtures)
#
# Set OUT to keep the JSON records somewhere other than a temporary directory,
# JOBS to change how many oracle processes run at once, and REEK_CONFIG to use
# a configuration file instead of the one Reek would find.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(dirname "$here")"
out="${OUT:-$(mktemp -d)}"
mkdir -p "$out"

if [ "$#" -eq 0 ]; then set -- "$here/fixtures"; fi

files="$out/files.txt"
for path in "$@"; do
  path="$(realpath "$path")"
  if [ -d "$path" ]; then find "$path" -name '*.rb' -type f; else echo "$path"; fi
done | sort > "$files"

(cd "$root" && cargo build --release -q -p reek-cli)

jobs="${JOBS:-$(nproc)}"
split -n "l/$jobs" "$files" "$out/chunk."
for chunk in "$out"/chunk.*; do
  (cd "$here" && xargs -d '\n' -a "$chunk" bundle exec ruby oracle.rb > "$chunk.oracle.jsonl") &
done
wait
cat "$out"/chunk.*.oracle.jsonl > "$out/oracle.jsonl"
rm -f "$out"/chunk.*

config=()
if [ -n "${REEK_CONFIG:-}" ]; then config=(--config "$REEK_CONFIG"); fi
(cd "$here" && xargs -d '\n' -a "$files" "$root/target/release/reek-rs" --smells "${config[@]}" > "$out/ours.jsonl")

ruby "$here/compare.rb" "$out/oracle.jsonl" "$out/ours.jsonl"
