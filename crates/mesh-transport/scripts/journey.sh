#!/bin/sh
# Build the wasm peer, then run the ignored browser journey.
# Separate cargo invocations so native-peer is not unified into the wasm build.
set -eu
cd "$(dirname "$0")/../../.."
cargo build -p mesh-transport --lib --target wasm32-unknown-unknown --no-default-features --release
wasm-bindgen --target web --out-dir crates/mesh-transport/demo/pkg \
  target/wasm32-unknown-unknown/release/mesh_transport.wasm
cargo test -p mesh-transport --features native-peer --test journey -- --ignored --nocapture
