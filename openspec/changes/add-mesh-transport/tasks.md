# Tasks

- [ ] Crate `crates/mesh-transport`: lib `mesh_transport`, bin `mesh-peer`, feature `native-peer` default and off for wasm32 and for the server
- [ ] Sans-IO signalling hub and JSON messages, with the caps in the spec (connections, swarms, sessions, frame size, rate, idle)
- [ ] Native WebRTC via str0m 0.26: ordered reliable channel, 1 MiB `max-message-size`, SCTP buffer above one message, socket buffers, `open_session` only after the channel is open with the negotiated capacity
- [ ] wasm32 peer via `web-sys` `RTCPeerConnection`: offer munged to `a=max-message-size:1048576` before `setLocalDescription`, `WebSocket` signalling, no str0m linked
- [ ] Native QUIC via quinn: one bidi stream, u32 length prefix checked before buffering, self-signed cert, fingerprint pin from signalling, ALPN `mesh/1`
- [ ] Embed mesh-core: `poll_transmit` only when one message up to `send_limit` fits; transport failure calls `close_session`; `Unavailable` does one `GET /chunks/{root}` then `insert_chunk`
- [ ] Demo page: connect, fetch, show counters and one `GET /v1/items/{identifier}` result
- [ ] `index-server` WebSocket `GET /mesh/v1` calling the hub, config field and CLI flatten, route not covered by the read-only CORS layer, `--mesh-disable`, `--mesh-stun` default empty
- [ ] Tests: hub bounds and inject-rejection; WebRTC capacity and backpressure with a fake channel; QUIC length-prefix rejection; two native peers trade a chunk over the in-process hub
- [ ] Journey test: `index-server` fixture, native peer, headless Chromium wasm peer; each serves the other a chunk the chunk route did not serve; a chunk nobody holds comes from `GET /chunks/{root}`
- [ ] `cargo test -p mesh-transport` and `cargo clippy -p mesh-transport --all-targets -- -D warnings` green; wasm32 lib builds with wasm-bindgen 0.2.130
- [ ] Architecture review accept from an other-family reader (protocol blast)

## EYES

- [ ] EYES: a person loads the demo and sees `connected`, one peer, `chunks_down` and `chunks_up` both rising after pressing fetch, HTTP fallback only for chunks the native peer lacks, and one lookup with a title and an infohash. Builder does not check this box.
      ```
      cargo build --release -p index-server -p mesh-transport
      cargo build --release -p mesh-transport --lib --target wasm32-unknown-unknown --no-default-features
      wasm-bindgen --target web --out-dir crates/mesh-transport/demo/pkg target/wasm32-unknown-unknown/release/mesh_transport.wasm
      KEY=$(target/release/index-server fixture --out /tmp/mesh-demo --records 5000)
      target/release/index-server serve --data /tmp/mesh-demo --publisher-key "$KEY" --http 127.0.0.1:8080
      target/release/mesh-peer --server http://127.0.0.1:8080 --publisher-key "$KEY" --want all
      python3 -m http.server -d crates/mesh-transport/demo 8081
      ```
      Then open Chromium on `http://127.0.0.1:8081/?server=http://127.0.0.1:8080&key=$KEY` with `--allow-loopback-in-peer-connection --disable-features=WebRtcHideLocalIpsWithMdns`.
