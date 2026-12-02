# Tasks

- [x] Crate `crates/mesh-transport`: lib `mesh_transport`, bin `mesh-peer`, feature `native-peer` off by default. `mesh-peer` requires it. The wasm32 build and `cargo build -p index-server` do not enable it
- [x] Sans-IO signalling hub and JSON messages, with the caps in the spec (connections, swarms, sessions, frame size, rate, idle)
- [x] Native WebRTC via str0m 0.26: ordered reliable channel, 1 MiB `max-message-size`, SCTP buffer above one message, socket buffers, `open_session` only after the channel is open with the negotiated capacity
- [x] wasm32 peer via `web-sys` `RTCPeerConnection`: an offering browser munges `a=max-message-size` to 1048576 before `setLocalDescription`; an answering browser applies the offer as received and munges its own answer before `setLocalDescription`; capacity is read from the remote description as received. `WebSocket` signalling, no str0m linked
- [x] Native QUIC via quinn, behind `native::quic`: one bidi stream, u32 length prefix checked before buffering, self-signed cert, fingerprint pin from signalling, ALPN `mesh/1`. At most one outbound dial per remote connection id, at most 4 new dials per second, abandon a silent dial after 3 seconds
- [x] Embed mesh-core: `poll_transmit` only when one message up to `send_limit` fits; transport failure calls `close_session`. `Unavailable` is Urgent only: one `GET /chunks/{root}` of at most `chunk_size` bytes, then `insert_chunk`. A failed fetch calls `want(root, Urgent)` again after 5 seconds, at most 8 times. On session close, re-want in-flight chunks that are still missing at Urgent. Glare: the lower connection id keeps its offer; the other sends `bye` for its own and answers. One mesh session per remote connection id. After both sides reconnect signalling, a duplicate session to one process is possible, bounded by `max_sessions`, and accepted
- [x] Demo page: connect, fetch, show counters and one `GET /v1/items/{identifier}` result
- [x] `index-server` WebSocket `GET /mesh/v1` calling the hub, config field and CLI flatten, route not covered by the read-only CORS layer, `--mesh-disable`, `--mesh-stun` default empty, `--mesh-per-ip` default 32. No forwarded-header trust
- [x] Tests: hub bounds and inject-rejection; an unknown transport name in `transports` or in an offer is ignored; WebRTC capacity and backpressure with a fake channel; QUIC length-prefix rejection; two native peers trade a chunk over the in-process hub
- [x] Journey test: `index-server` fixture, native peer, headless Chromium wasm peer; each serves the other a chunk the chunk route did not serve; a chunk nobody holds comes from `GET /chunks/{root}`
- [x] Acceptance covers a browser as the WebRTC answerer (native creates the offer). Random connection ids alone cover only one of the two WebRTC paths
- [x] Test: one-sided signalling reconnect. The session map is keyed by the remote connection id. When only A reconnects, B offers to A's new id, and A answers with `bye`. No second mesh session opens
- [x] `cargo test -p mesh-transport` and `cargo clippy -p mesh-transport --all-targets -- -D warnings` green; wasm32 lib builds with wasm-bindgen 0.2.130
- [x] Architecture review accept from an other-family reader (protocol blast)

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
      Fold note 2026-12-02: open at fold, owed to the human, not to a builder. The automated journey (`scripts/journey.sh`) passed (orchestrator, cb08ef9); this by-eye check has not been run. The spec's Journey requirement keeps it an unchecked EYES step with these commands; the change was folded with it open.

## Owed from advise 2026-12-02 (send-back, fable-arch-review)

Detail in `reviews/2026-12-02-advise.md`. Contract edits only; no product code.

- [x] S1 HTTP fallback: spec states which want priority falls back to `GET /chunks/{root}` and what happens to the other; after a failed fetch the driver re-arms with `want` on a stated backoff (mesh-core raises `Unavailable` once per episode, Urgent only); fetched body capped at `chunk_size`. Proposal Empty and Failed journeys reworded to match
- [x] S2 Swarm size: membership no longer capped at 64 with `swarm` returning a sample of at most 64, or the design states 64 is the mesh ceiling and why. `join` checked against manifest ids the server serves, or the squatting cost named and accepted. Decide on a per-source-IP connection cap
- [x] S3 Relay queue: a full outbound queue on the target drops the relayed frame and its signalling session and reports to the sender; a connection is closed only for its own behaviour. Consider a smaller `ice` frame cap
- [x] S4 QUIC dial reflection: spec adds a native-peer limit on dials made in answer to offers (per remote id and per second, with numbers); Consequences states the real bound, since `bye` frees a session slot
- [x] S5 Feature gate: `native-peer` off by default (or `signal` in its own crate), or the "server does not link str0m or quinn" claim scoped to `-p index-server` builds; EYES and by-hand build commands corrected so they do not unify the feature into the server
- [x] S6 Move design-only rules into the spec delta as SHALLs: capacity `min(local, remote, 1 MiB)` with missing = 65536 and 0 = unlimited; glare and one session per remote id; browser backpressure gate; outbound queue cap; QUIC roles and the 5-second fingerprint match; the 25-second `join` refresh. Scenarios for glare and for a side that stays at 262144
- [ ] Architecture review round 2 accept after S1 to S6
  - Fold note 2026-12-02: superseded, not owed. Round 2 sent back (`reviews/2026-12-02-advise-r2.md`, S7 to S10); round 4 accepted (`reviews/2026-12-02-advise-r4.md`). Left unticked because no accept exists for this round.

## Owed from advise round 2, 2026-12-02 (send-back, fable-arch-review)

Detail in `reviews/2026-12-02-advise-r2.md`. S1 to S6 are answered. Contract edits only; no product code.

- [x] S7 Self-connection: the false self-connection sentence is gone from the spec and the design. After both sides reconnect signalling, a duplicate mesh session to one process is possible, bounded by `max_sessions`, and accepted. No mesh-core change
- [x] S8 Answer rewrite: an answering browser rewrites `a=max-message-size` in its own answer before `setLocalDescription`. Capacity is read from the remote description as received. Chromium 158 honors that rewrite (spike addendum): both sides negotiate and enforce 1048576. A browser that does not keep the rewrite leaves 262144, and mesh-core slices. Acceptance tests cover a browser as answerer
- [x] S9 Per-IP cap: operator setting `--mesh-per-ip`, default 32. The spec states the reverse-proxy consequence. No forwarded-header trust
- [x] S10 Task lines match the spec: `native-peer` off by default, answering browser, Urgent re-arm with the `chunk_size` cap, QUIC dial limits, and the glare rule. tasks.md, design.md and the spec agree on S1–S10
- [ ] Architecture review round 3 accept after S7 to S10
  - Fold note 2026-12-02: superseded, not owed. Round 3 sent back (`reviews/2026-12-02-advise-r3.md`, S11); round 4 accepted (`reviews/2026-12-02-advise-r4.md`). Left unticked because no accept exists for this round.

## Owed from advise round 3, 2026-12-02 (send-back, fable-arch-review)

Detail in `reviews/2026-12-02-advise-r3.md`. S7 (main claim), S8, S9, S10 and the unknown-transport sentence are answered. One sentence is owed. Contract edit only; no product code. The round 3 accept box above stays open until S11 is read.

- [x] S11 One-sided reconnect: the session map is keyed by the remote connection id. When only A reconnects, B has no entry for A's new id and offers; A still holds the session under B's unchanged id and answers with `bye`. One `bye`, no second session. Spec, design Dialing, and the test task say this
- [x] Architecture review round 4 accept after S11
