#!/bin/sh
set -eu
cd "$(dirname "$0")/../../.."
base=docs/spikes/library-capacity
cargo build --locked --release --manifest-path "$base/bench/Cargo.toml" -j 2
python3 "$base/run.py"
