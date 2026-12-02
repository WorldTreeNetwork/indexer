#!/bin/bash
# Rebuild and re-run webrtc-native-interop outside the indexer workspace.
# The spike crate is not a workspace member. Do not cargo-build it in-tree.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
DEST="${DEST:-/tmp/wrtc-spike-repro}"
CHROMIUM="${CHROMIUM:-/usr/bin/chromium}"
WASM_BINDGEN="${WASM_BINDGEN:-wasm-bindgen}"

rm -rf "$DEST"
mkdir -p "$DEST"
cp -a "$ROOT/spike/." "$DEST/"
cd "$DEST"

cargo build --release --bin spike
cargo build --release --target wasm32-unknown-unknown --lib
"$WASM_BINDGEN" --target web --out-dir www/pkg \
  target/wasm32-unknown-unknown/release/wrtc_spike.wasm

# The run scripts record their cwd as /tmp/wrtc-spike-mesh. Point that at DEST.
# run-spike.sh is the original three runs. run-answerer.sh and run-b2b.sh are
# the addendum: Chromium answers a native offer, then two Chromium pages.
for s in run-spike.sh run-answerer.sh run-b2b.sh; do
  sed "s|/tmp/wrtc-spike-mesh|$DEST|g" "$s" > "/tmp/wrtc-spike-repro-$s"
  chmod +x "/tmp/wrtc-spike-repro-$s"
done
CHROMIUM="$CHROMIUM" bash /tmp/wrtc-spike-repro-run-spike.sh
CHROMIUM="$CHROMIUM" bash /tmp/wrtc-spike-repro-run-answerer.sh
CHROMIUM="$CHROMIUM" bash /tmp/wrtc-spike-repro-run-b2b.sh
