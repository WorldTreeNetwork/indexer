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

# run-spike.sh records its cwd as /tmp/wrtc-spike-mesh. Point that at DEST.
sed "s|/tmp/wrtc-spike-mesh|$DEST|g" run-spike.sh > /tmp/wrtc-spike-repro-run.sh
chmod +x /tmp/wrtc-spike-repro-run.sh
CHROMIUM="$CHROMIUM" bash /tmp/wrtc-spike-repro-run.sh
