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
      cargo build --release -p index-server
      cargo build --release -p mesh-transport --features native-peer --bin mesh-peer
      cargo build --release -p mesh-transport --lib --target wasm32-unknown-unknown --no-default-features
      wasm-bindgen --target web --out-dir crates/mesh-transport/demo/pkg target/wasm32-unknown-unknown/release/mesh_transport.wasm
      KEY=$(target/release/index-server fixture --out /tmp/mesh-demo --records 5000)
      target/release/index-server serve --data /tmp/mesh-demo --publisher-key "$KEY" --http 127.0.0.1:8080
      target/release/mesh-peer --server http://127.0.0.1:8080 --publisher-key "$KEY" --want all
      python3 -m http.server -d crates/mesh-transport/demo 8081
      ```
      Then open Chromium on `http://127.0.0.1:8081/?server=http://127.0.0.1:8080&key=$KEY` with `--allow-loopback-in-peer-connection --disable-features=WebRtcHideLocalIpsWithMdns`.

## Owed from advise 2026-12-02 (send-back, fable-arch-review)

Detail in `reviews/2026-12-02-advise.md`. Contract edits only; no product code.

- [x] S1 HTTP fallback: spec states which want priority falls back to `GET /chunks/{root}` and what happens to the other; after a failed fetch the driver re-arms with `want` on a stated backoff (mesh-core raises `Unavailable` once per episode, Urgent only); fetched body capped at `chunk_size`. Proposal Empty and Failed journeys reworded to match
- [x] S2 Swarm size: membership no longer capped at 64 with `swarm` returning a sample of at most 64, or the design states 64 is the mesh ceiling and why. `join` checked against manifest ids the server serves, or the squatting cost named and accepted. Decide on a per-source-IP connection cap
- [x] S3 Relay queue: a full outbound queue on the target drops the relayed frame and its signalling session and reports to the sender; a connection is closed only for its own behaviour. Consider a smaller `ice` frame cap
- [x] S4 QUIC dial reflection: spec adds a native-peer limit on dials made in answer to offers (per remote id and per second, with numbers); Consequences states the real bound, since `bye` frees a session slot
- [x] S5 Feature gate: `native-peer` off by default (or `signal` in its own crate), or the "server does not link str0m or quinn" claim scoped to `-p index-server` builds; EYES and by-hand build commands corrected so they do not unify the feature into the server
- [x] S6 Move design-only rules into the spec delta as SHALLs: capacity `min(local, remote, 1 MiB)` with missing = 65536 and 0 = unlimited; glare and one session per remote id; browser backpressure gate; outbound queue cap; QUIC roles and the 5-second fingerprint match; the 25-second `join` refresh. Scenarios for glare and for a side that stays at 262144
- [ ] Architecture review round 2 accept after S1 to S6

## Owed from advise round 2, 2026-12-02 (send-back, fable-arch-review)

Detail in `reviews/2026-12-02-advise-r2.md`. S1 to S6 are answered. Contract edits only; no product code.

- [ ] S7 Self-connection: remove "a second mesh session to the same process is refused by mesh-core's self-connection check" from the spec and the "backstop" clause from the design (the nonce is per session, `lib.rs:766` and `lib.rs:1088`). State what happens to a duplicate session after both sides reconnect signalling: accepted and bounded by `max_sessions`, or guarded by remote certificate fingerprint
- [ ] S8 Answer rewrite: a browser that answers rewrites its own answer before `setLocalDescription` (not "an answer before `setRemoteDescription`"); same line in the design; capacity is read from the remote description as received; Limits says the answering-browser path was not spiked
- [ ] S9 Per-IP cap behind a proxy: make the 32 per source IP limit an operator setting, or state in Consequences that a reverse-proxied server meshes at most 32 peers
- [ ] S10 Task lines 3, 6 and 8 match the amended spec (`native-peer` off by default; answering browser; re-arm, `chunk_size` cap and `Urgent` re-want), and tasks name the QUIC dial limits and the glare rule
- [ ] Architecture review round 3 accept after S7 to S10
