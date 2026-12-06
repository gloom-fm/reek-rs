#!/usr/bin/env bash
# Runs the tree oracle and `reek-rs --dump-ast` on the same files and compares
# the trees.
#
#   parity/ast_run.sh [FILE_OR_DIR...]     (default: parity/fixtures)
#
# Set OUT to keep the JSON records somewhere other than a temporary directory.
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
  (cd "$here" && xargs -d '\n' -a "$chunk" bundle exec ruby ast_oracle.rb > "$chunk.oracle.jsonl") &
done
wait
cat "$out"/chunk.*.oracle.jsonl > "$out/ast_oracle.jsonl"
rm -f "$out"/chunk.*

xargs -d '\n' -a "$files" "$root/target/release/reek-rs" --dump-ast > "$out/ast_ours.jsonl"

ruby "$here/ast_compare.rb" "$out/ast_oracle.jsonl" "$out/ast_ours.jsonl"
