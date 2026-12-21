#!/usr/bin/env bash
# Run from the project root. Each invocation owns a fresh directory.
set -euo pipefail
if [[ $# -gt 1 || ( $# -eq 1 && $1 != --images ) ]]; then
  echo "usage: bash scripts/check-object-pair.sh [--images]" >&2
  exit 2
fi

pin=af652a9fff2b49e8906ed4ea397be4a02f7f5867c2ebd47d4bf836ecbf8dc8b9
mkdir -p target
root=$(mktemp -d target/object-pair.XXXXXXXX)
echo "Results in $root"

compare_pair() {
  local route=$1
  shift
  local out="$root/$route" file
  mkdir "$out"
  "$@" --permissions-sha256 "$pin" --file-root "$out" \
    --trace "$root/$route.jsonl" > "$root/$route.txt"
  for file in first.o second.o first.obj second.obj; do
    cmp "$root/hir/$file" "$out/$file"
  done
  cmp "$root/hir.txt" "$root/$route.txt"
  cmp "$root/hir.jsonl" "$root/$route.jsonl"
}

for route in hir mir ssa vm; do
  compare_pair "$route" cerune project run object-pair --manifest Cerune.toml \
    --allow-read . --route "$route"
done

if (( $# == 1 )); then
  for route in ir vm; do
    image="$root/$route.json"
    cerune project build "$route" object-pair --manifest Cerune.toml \
      --allow-read . --include-sources -o "$image"
    compare_pair "saved-$route" cerune run-image "$route" "$image" \
      --manifest Cerune.toml --target object-pair
  done
fi

SASHIMI_CERUNE_OBJECTS="$root/hir" cargo test --offline --test cerune_objects -- --ignored
