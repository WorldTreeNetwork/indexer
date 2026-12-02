#!/usr/bin/env sh
# Run the mesh-core suite on wasm32-unknown-unknown under wasm-bindgen-test-runner
# (Node). The runner must match the locked wasm-bindgen: 0.2.130.
#   cargo install wasm-bindgen-cli --version 0.2.130 --locked
set -eu
want=0.2.130
have=$(wasm-bindgen-test-runner --version 2>/dev/null | awk '{print $2}')
if [ "$have" != "$want" ]; then
  echo "wasm-bindgen-test-runner $want required (found: ${have:-none})" >&2
  exit 1
fi
command -v node >/dev/null || { echo "node required" >&2; exit 1; }
cd "$(dirname "$0")/../../.."
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
  exec cargo test -p mesh-core --target wasm32-unknown-unknown "$@"
