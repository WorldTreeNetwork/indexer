#!/usr/bin/env bash
set -euo pipefail

spike=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
mkdir -p "$spike/work/catalogue"
run=$(mktemp -d "$spike/work/run.XXXXXX")
catalogue="$spike/work/catalogue"
mkdir "$run/indexes"
trap 'rm -rf -- "$run/indexes"' EXIT
cd "$spike"
export CARGO_TARGET_DIR="$spike/bench/target"
cargo build --locked --release -j 5 --manifest-path bench/Cargo.toml
python3 fetch-catalogue.py "$CARGO_TARGET_DIR/release/catalogue" "$catalogue" > "$run/catalogue.log" 2>&1
python3 describe-corpus.py "$catalogue" > "$run/corpus-summary.json"
bench="$CARGO_TARGET_DIR/release/title-index-scale"
source_manifest="$catalogue/corpus.json"
for millions in 1 5 10; do
  index="$run/indexes/${millions}m"
  "$bench" build "$source_manifest" "$index" "$((millions * 1000000))" false > "$run/${millions}m.jsonl"
  "$bench" serve "$index" the 1 100 >> "$run/${millions}m.jsonl"
done
"$bench" serve "$run/indexes/10m" the 4 100 > "$run/10m-parallel.jsonl"
"$bench" build "$source_manifest" "$run/indexes/segmented" 10000000 true > "$run/segmented.jsonl"
"$bench" serve "$run/indexes/segmented" the 1 100 >> "$run/segmented.jsonl"
sequence=$(python3 -c 'import json,sys; print(max(r["seq"] for r in json.load(open(sys.argv[1]))) + 1)' "$source_manifest")
"$bench" refresh "$run/indexes/segmented" "$run/indexes/segmented.refresh.jsonl" "$run/indexes/unmasked" "$sequence" >> "$run/segmented.jsonl"
for control in segmented unmasked unmasked segmented; do
  "$bench" serve "$run/indexes/$control" the 1 100 >> "$run/segmented.jsonl"
done
"$bench" build "$source_manifest" "$run/indexes/stress" 10000000 false stress > "$run/stress.jsonl"
"$bench" serve "$run/indexes/stress" zzspikecommon 1 100 >> "$run/stress.jsonl"
if [[ "${REPEAT_FULL:-0}" == "1" ]]; then
  index="$run/indexes/repeat-129m"
  "$bench" build "$source_manifest" "$index" 129000000 false repeat > "$run/repeat-129m.jsonl"
  "$bench" serve "$index" the 1 100 >> "$run/repeat-129m.jsonl"
  "$bench" serve "$index" the 4 100 >> "$run/repeat-129m.jsonl"
  python3 - "$index" <<'PY'
import os
from pathlib import Path
import sys

for path in Path(sys.argv[1]).iterdir():
    if path.is_file():
        with path.open("rb") as component:
            os.posix_fadvise(component.fileno(), 0, 0, os.POSIX_FADV_DONTNEED)
PY
  "$bench" probe "$index" the 4 >> "$run/repeat-129m.jsonl"
  "$bench" refresh "$index" "$run/indexes/repeat-129m.refresh.jsonl" "$run/indexes/repeat-unmasked" "$sequence" >> "$run/repeat-129m.jsonl"
fi
printf 'Results in %s\n' "$run"
