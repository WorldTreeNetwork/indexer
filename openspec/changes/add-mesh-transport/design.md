# Design: add-mesh-transport

Drafted 2026-12-02 by Fable (`fable-design`); the driver settled the
open points the same day. Amended the same day for advise round 1
(S1–S6, `reviews/2026-12-02-advise.md`) and for round 2
(S7–S10, `reviews/2026-12-02-advise-r2.md`). Builds on `add-mesh-core`
(ADR-002, DECISION 4)
and the spike `docs/spikes/webrtc-native-interop/finding.md` (verdict go,
942b802).

One change, not two. QUIC's shape is already DECISION 4, and the spike
removed the WebRTC unknown.

## Scope

**In.**

- Crate `crates/mesh-transport`: WebRTC and QUIC adapters for `mesh-core`,
  a sans-IO signalling hub, the native binary `mesh-peer`, a wasm peer and a
  demo page.
- `index-server`: one WebSocket route, `GET /mesh/v1`, that feeds the hub.
- HTTP seed fallback: `GET /chunks/{root}` on `Event::Unavailable`.

**Out.** Campaign non-goals stay out: mirroring content, a search UI,
accounts or auth, multi-node clustering. Also out: TURN, any change to
`mesh-core`, any change to the default chunk size.

## ADR: mesh transport (proposed ADR-003, folds into ARCHITECTURE.md)

**Context.**

- `mesh-core` is sans-IO and requires reliable, ordered, whole-message
  delivery per session (DECISION 4). It slices Data to
  `send_limit - DATA_OVERHEAD` (32) itself, refuses a capacity below 16 KiB
  and caps `max_recv` at 1 MiB (FACT 21).
- Browser peers can only speak WebRTC. Native peers can speak WebRTC and
  QUIC.
- The spike showed str0m 0.26.0 holds an ordered reliable data channel with
  Chromium 158, that both sides honor a negotiated `max-message-size` of
  1048576, and that 256 KiB messages move at about 58 MiB/s each way on
  loopback against a 4 MiB/s pass line.
- The server is a public, read-only HTTP seed. Peers are anonymous.

**Decision.**

1. **Native WebRTC is str0m 0.26.0**, `default-features = false`,
   `features = ["rust-crypto"]`. The browser half is `wasm32` plus `web-sys`
   `RTCPeerConnection`. No Rust WebRTC stack is compiled to wasm.
2. **The native-to-native transport in this change is QUIC** (quinn), behind
   `native::quic`, the same adapter boundary as `native::webrtc`: one
   connection per remote peer, one bidirectional stream, one mesh session,
   `u32` big-endian length prefix. Signalling does not treat `quic` and
   `webrtc` as the only transport names. An unknown name is ignored.
3. **One transport message is one mesh message.** The transport does not
   fragment. WebRTC negotiates `max-message-size` 1048576. The session
   capacity is at most one channel message and at most 1 MiB.
4. **Signalling is JSON text over one WebSocket** on the existing HTTP
   listener, `GET /mesh/v1`. The hub is sans-IO and lives in
   `mesh-transport`. The server relays offers, answers and candidates
   between two connections that share a manifest. It never carries chunk
   bytes and never stores SDP.
5. **The server assigns identity.** A connection id is 16 random bytes
   chosen by the server. The server sets `from` on every relay.
6. **No public infrastructure by default.** The STUN list is empty unless
   the operator sets `--mesh-stun`. There is no TURN. A peer that cannot
   connect uses the HTTP seed.
7. **QUIC peers pin certificates.** Each process has a self-signed
   certificate. Each side checks the SHA-256 of the peer's certificate DER
   against the fingerprint carried in signalling.
8. **Integrity is not the transport's job.** `mesh-core` verifies every
   chunk against the signed manifest. DTLS and the QUIC pin only stop a
   third party from splicing into a session.

**Consequences.**

- **Peer IP addresses are exposed to other peers.** ICE candidates and the
  QUIC address carry them. Any client that joins a swarm can learn the
  addresses of peers that answer its offers. The demo page and the
  `mesh-peer --help` text say so. A user who does not accept that uses HTTP
  only.
- With the default empty STUN list, WebRTC has host candidates only. Peers
  connect when they are on the same network or when one side is directly
  reachable. Everything else falls back to HTTP.
- No TURN means peers behind symmetric NAT never mesh. That is accepted.
- The server learns which connection ids share a manifest and who offered
  to whom. It retains that only while the connections live.
- A client can put any public address in a QUIC offer. Each native peer
  starts at most 4 QUIC dials per second toward signalling-supplied
  addresses, at most one per remote connection id, and abandons a dial
  after 3 seconds of silence. That is the bound, not the signalling
  session cap: `bye` frees a session slot immediately.
- **No forwarded-header trust.** The server does not read
  `X-Forwarded-For` or any proxy header. The per-source-IP connection cap
  is an operator setting, `--mesh-per-ip`, default 32. `index-server` has
  no TLS of its own, so a page served over https can open only `wss`, and
  a public deployment sits behind a reverse proxy. Every mesh connection
  then shares the proxy's address, and the cap is the size of the whole
  mesh unless the operator raises it. Peers past the cap use HTTP. The
  same observed address is what the QUIC rewrite uses, so behind a proxy
  the rewrite points at the proxy and native peers fall back to HTTP
  unless the operator set STUN so the clients learn a server-reflexive
  address themselves.
- str0m and quinn are the heaviest dependency trees in the workspace. They
  are behind one feature and never reach the server or the wasm build.

**Rejected.**

- (a) **Transport-level fragmentation.** `Mesh::next_upload` already slices
  to the reported capacity. A second slicer duplicates it and adds a
  reassembly buffer to bound.
- (b) **Changing the default chunk size.** 256 KiB fits one message at the
  negotiated 1 MiB, and fits two at Chromium's default 262144. Nothing
  requires it.
- (c) **A Rust WebRTC stack compiled to wasm.** The browser has one. A
  second would need raw UDP, which a page does not have.
- (d) **A hard-coded public STUN server.** It sends every user's address to
  a third party the operator did not choose.
- (e) **Bundling TURN.** A relay carries chunk bytes at the operator's
  cost. The HTTP seed already does that job, with caching.
- (f) **Signalling over HTTP long-poll.** It needs POST, so the read-only
  CORS layer would have to widen. It also needs per-client server queues
  that outlive a request.
- (g) **The server relaying chunk bytes over the socket.** That is a second
  seed path with no cache and no Range. `GET /chunks/{root}` exists.
- (h) **QUIC without a fingerprint.** There is no CA and peers are
  anonymous. Without the pin, anyone on the path can terminate the session.
- (i) **Logging ICE addresses at info by default "for debugging".** It
  turns the server log into a record of user addresses.
- (j) **webrtc-rs, libdatachannel.** Not tested. str0m met the claim and is
  sans-IO like `mesh-core`.

## Crate layout

Package `mesh-transport`, lib `mesh_transport`, `crate-type = ["cdylib",
"rlib"]`.

| Module | Built on | Content |
|---|---|---|
| `signal` | all targets | Message types, JSON codec, `Hub` (sans-IO) |
| `driver` | all targets | The loop shared by both peers: mesh, sessions, HTTP fallback, dialing rules. Generic over a transport trait and a clock |
| `native::webrtc` | `native-peer`, not wasm | str0m adapter and UDP drive loop |
| `native::quic` | `native-peer`, not wasm | quinn endpoint, pinning, framing. Same adapter boundary as `native::webrtc`. A later native transport would be another module here; this change does not add one |
| `native::ws`, `native::http` | `native-peer`, not wasm | Signalling client, seed fetch |
| `web` | wasm32 only | `web-sys` `RtcPeerConnection`, `WebSocket`, `fetch`; `wasm-bindgen` exports for the demo |
| `bin/mesh-peer` | `native-peer`, not wasm | `required-features = ["native-peer"]` |
| `demo/` | static files | `index.html`, loads `demo/pkg` |

**Features.**

- `native-peer` is off by default. It pulls str0m, quinn, rustls, rcgen,
  tokio, tokio-tungstenite, and an HTTP client, all declared under
  `[target.'cfg(not(target_arch = "wasm32"))'.dependencies]` and optional.
  `mesh-peer` sets `required-features = ["native-peer"]`.
  `cargo build -p index-server` does not enable it. Building that package
  in the same Cargo invocation as `--features native-peer` can unify the
  feature into the server's copy; the demo and the tree check do not.
- The wasm build uses `--no-default-features`. Its `web-sys` and
  `wasm-bindgen` dependencies are under `cfg(target_arch = "wasm32")`.
- `index-server` depends on `mesh-transport` with
  `default-features = false`. It links `signal`, `mesh-core` and
  `serde_json`. It does not link str0m or quinn.
- `wasm-bindgen` stays 0.2.130.

## Dependencies

| Crate | Where | Why |
|---|---|---|
| str0m 0.26.0, `rust-crypto` | native peer | The spike's stack. Sans-IO, no OpenSSL |
| quinn, rustls | native peer | DECISION 4 names QUIC for native peers |
| rcgen | native peer | One self-signed certificate per process |
| tokio-tungstenite | native peer | WebSocket client for signalling |
| web-sys, js-sys, wasm-bindgen-futures | wasm peer | `RtcPeerConnection`, `WebSocket`, `fetch` |
| axum `ws` | index-server | The upgrade. axum is already there |
| serde, serde_json | all | Signalling JSON. Already in the workspace |

Not taken: webrtc-rs, libdatachannel, any TURN crate.

## Signalling protocol

**Frames.**

- JSON text frames only. One frame is one message.
- A binary frame closes the connection. A frame over 65536 bytes closes the
  connection. The WebSocket layer is configured with that limit so a larger
  frame is never buffered.
- Every message is an object with a string `t`. An unknown `t`, invalid
  JSON, or a missing or malformed field is answered with `error` and grows
  no state. An unknown transport name is the exception: it is ignored, not
  an error. That covers a mesh Data message sent by mistake: it is not
  text, so it closes the connection.
- Ids are lowercase hex: connection id 32 digits, session id 32 digits,
  manifest id 64 digits.

**Client to server.**

| `t` | Fields |
|---|---|
| `join` | `manifests`: 1 to 8 manifest ids; `transports`: a list of names. `webrtc` and `quic` are kept. Any other name is ignored |
| `offer` | `to`, `session`, `transport`, and `sdp` (webrtc) or `fingerprint` + `addr` (quic). An unknown `transport` is ignored |
| `answer` | `session`, `transport`, and `sdp` (webrtc) or `fingerprint` (quic) |
| `ice` | `session`, `candidate` |
| `bye` | `session` |

**Server to client.**

| `t` | Fields |
|---|---|
| `welcome` | `id`, `stun`: list of URLs (may be empty) |
| `swarm` | `manifest`, `peers`: up to 64 objects `{id, transports}`, never the receiver |
| `offer`, `answer`, `ice`, `bye` | As sent, with `to` removed and `from` set by the server |
| `error` | `code`, and `session` or `manifest` when it applies |

- `transport` is a string. `webrtc` and `quic` are acted on. Any other
  name in `transports` or in an offer is ignored: no error, no session,
  and the name is not stored. The codec does not reject it.
- `session` is 16 random bytes chosen by the offerer.
- `fingerprint` is the SHA-256 of the sender's certificate DER, 64 hex.
- `addr` is the offerer's QUIC socket address, `ip:port`. It is required
  on a `quic` offer and absent on `webrtc`. The server rewrites a private
  IP as described under QUIC.
- Error codes: `bad-message`, `unknown-manifest`, `too-many-swarms`,
  `too-many-manifests`, `too-many-sessions`, `no-such-peer`,
  `no-such-session`, `peer-busy`.

**Join.**

- `join` replaces nothing. It adds the listed manifests to the
  connection's memberships, up to 8 in total, and sets that connection's
  `transports` (a browser sends `["webrtc"]`, a native peer
  `["webrtc","quic"]`; an unrecognized name in that list is dropped). A
  manifest already joined is kept. A later `join` may widen `transports`
  with recognized names and may not drop one.
- The reply is one `swarm` per listed manifest that the connection is a
  member of. `swarm` is sent only in reply to `join`. Members are not told
  about newcomers; they learn of them from an offer.
- A client re-sends `join` every 25 seconds. That refreshes its peer list
  and keeps the connection inside the idle limit. No separate keepalive
  message exists.
- A manifest id outside the server's last 8 adopted manifests answers
  `unknown-manifest`. The client stays connected and uses HTTP for it.
  There is no per-swarm membership cap. `swarm` lists at most 64 of the
  members, as a window.

**Sessions.**

- The server creates a session on `offer` only when `to` is a different
  live connection that shares at least one joined manifest with the sender.
  An offer to self is dropped. Any other failure is `no-such-peer`, with
  the same answer whether the id is unknown or merely shares no manifest.
- The session record is `(session id, conn A, conn B, ice count,
  created)`. A is the offerer. The server stores no SDP, no fingerprint and
  no address.
- A session id already in use is `bad-message`.
- `answer` is relayed only from B to A, once. `ice` and `bye` are relayed
  only when the sender is A or B, to the other one. A third connection gets
  `no-such-session` and changes nothing.
- `bye` deletes the session after the relay.
- A session is signalling state, not the mesh session. Each side sends
  `bye` when its transport connects or fails. The hub also deletes a
  session 30 seconds after creation. A relayed `bye` for a transport that
  is already connected is ignored by the client.
- On disconnect the hub drops the connection, its memberships and its
  sessions, relays `bye` to each session's other side if it is still
  connected, and deletes any swarm left empty.

**Caps.** Every one rejects. None grows without bound.

| Limit | Value | When exceeded |
|---|---|---|
| Connections | 4096 | The upgrade is accepted and closed at once |
| Swarms | 1024 | `too-many-swarms` |
| Peers announced per swarm | 64 (a window, not a membership cap) | extra members stay joined and are omitted from this viewer's sample |
| Connections per source IP | operator setting, default 32 (`--mesh-per-ip`) | upgrade closed |
| Manifests joined per connection | 8 | `too-many-manifests` |
| Sessions per connection (as A or B) | 8 | `too-many-sessions` to the offerer |
| ICE relays per session | 32 | Further `ice` ignored |
| Messages per connection | 32 per second | Connection closed |
| Idle (no client message) | 60 s | Connection closed |
| Frame size | 65536 bytes | Connection closed |
| Outbound queue per connection | 128 KiB | a relay that does not fit drops that frame and that signalling session and returns `peer-busy` to the sender; the target stays up |

Nothing an anonymous client sends is retained beyond these.

## Signalling hub

`signal::Hub` is a state machine with no sockets, clock or randomness. The
embedder passes time, the random connection id and the observed source IP.

```rust
Hub::new(HubConfig)                       // caps above, stun list
hub.connect(id: ConnId, source: IpAddr, now) -> Result<(), Full>   // queues welcome
hub.handle_text(conn, &str, now)
hub.handle_invalid(conn, now)             // binary or oversize frame
hub.disconnect(conn, now)
hub.handle_timeout(now);  hub.poll_timeout() -> Option<u64>
hub.poll_output() -> Option<Output>       // Send { conn, text } | Close { conn }
hub.stats() -> HubStats                   // connections, swarms, sessions
```

- One input produces a bounded number of outputs: at most 8 `swarm`
  messages for a `join`, at most one relay otherwise. The embedder drains
  `poll_output` after each input.
- The rate limit is a token bucket per connection inside the hub.
- The hub keeps the source IP per connection only for the QUIC address
  rewrite. It is never an output and never logged.
- Maps are ordered and the hub is deterministic, so its tests are scripted
  traces like the core's.

**Logging.**

- Socket addresses, ICE candidate strings and SDP are never logged at info
  or warn.
- Debug logs the connection id and the message type only.
- Info logs counts: connections, swarms, sessions.

## index-server plug-in

`app.rs`, `config.rs` and `cli.rs` are leased by another lane. This change
describes the merge and applies it when the lease is free.

- **Module** `crates/index-server/src/mesh.rs`: `MeshSignalConfig`,
  `MeshSignalArgs`, `routes(&AppState)`, and the upgrade handler.
- **Config.** `pub mesh: MeshSignalConfig` on `Config`, defaulted in
  `Config::new` to `{ enabled: true, stun: vec![], per_ip: 32 }`.
- **CLI.** `#[command(flatten)] pub mesh: MeshSignalArgs` on `ServeArgs`,
  with `--mesh-disable`, repeatable `--mesh-stun <url>`, and
  `--mesh-per-ip <n>` (default 32). `to_config` gains one line.
- **Route.** `GET /mesh/v1`. No new listen port. With `--mesh-disable`,
  `routes` returns an empty router and the path is 404.
- **CORS.** The merge goes after the layer, so the read-only CORS layer
  does not cover the route and is not widened:

  ```rust
  Router::new()
      .merge(crate::http::routes())
      .merge(crate::torznab::routes())
      .layer(cors())
      .merge(crate::mesh::routes(&state))   // not covered by cors()
      .with_state(state)
  ```

  CORS does not govern WebSocket upgrades. Any origin may connect, like the
  rest of the public API. The caps above are the protection.
- **State.** The hub is `Arc<Mutex<Hub>>` held by `AppState`, built in
  `from_config`, as the Torznab runtime is.
- **Handler.** It draws 16 random bytes, calls `connect`, and runs one
  task per socket. Each inbound frame takes the lock, feeds the hub and
  drains outputs into per-connection bounded queues. The lock is never held
  across an await. A relay that does not fit the target's queue drops
  that frame and that signalling session and returns `peer-busy`; the
  target stays up. A connection is closed when its own queue fills from
  the replies to its own `join`.
- **Shutdown.** Socket tasks watch the existing shutdown signal and close.

The handler needs the peer's source IP for the QUIC rewrite. `app::start`
serves with `into_make_service_with_connect_info::<SocketAddr>`, and
`AppState` holds the hub the way it holds the Torznab runtime. Those two
edits sit next to the FACT 13 merge. They are part of this change. The
files are shared with the tracker lane, so they are re-read at apply time
and not edited while that lease is held.

## WebRTC transport

**Channel.** One data channel labelled `mesh` per peer and one mesh-core
session per channel. `ordered: true`, with neither `maxRetransmits` nor
`maxPacketLifeTime`. Anything else arriving in `ondatachannel` or from
str0m is closed.

**Offer.**

- A dialing browser calls `createDataChannel`, then `createOffer`, rewrites
  `a=max-message-size` to 1048576, then `setLocalDescription`.
- A dialing native peer creates the channel in str0m with the same
  reliability. The browser takes it in `ondatachannel`.
- An answering browser applies the offer with `setRemoteDescription` as
  received, calls `createAnswer`, rewrites `a=max-message-size` in that
  answer to 1048576, then `setLocalDescription`. It does not rewrite the
  offer. Chromium 158 keeps that rewrite and enforces 1048576 both ways
  (the answerer addendum in the spike finding). A browser that drops the
  rewrite leaves 262144, and mesh-core slices.
- The native side calls `set_sctp_max_message_size(1048576)`, so its
  description advertises 1048576 without munging.
- The offerer gathers ICE until complete or 2 seconds, whichever is first,
  then sends the offer. The SDP usually holds the candidates. Late
  candidates still go as `ice` in both directions.
- ICE servers are the `welcome` `stun` list. An empty list means host
  candidates only.

**Capacity.**

- The mesh-core session opens only after the channel is open and both
  descriptions are set.
- `transport_capacity = min(local advertised, remote advertised,
  1048576)`, read from the remote description as received. A missing
  `a=max-message-size` counts as 65536 (RFC 8841). A value of 0 counts as
  unlimited and drops out of the minimum.
- A capacity never exceeds one channel message. A peer that stays at
  262144 works: the core sends a 256 KiB chunk as two Data messages.
- If `open_session` refuses (capacity below 16 KiB, or the session table is
  full), the channel is closed.

**Native drive loop.**

- One task owns the `Mesh` and every `Rtc`. One UDP socket per peer
  connection, non-blocking, with `SO_SNDBUF` and `SO_RCVBUF` set to at
  least 4 MiB. The Linux default is 212992, smaller than one message.
- `set_sctp_max_buffered_amount(8 MiB)`. The default 128 KiB cannot queue
  one 256 KiB message, because `Channel::write` is all-or-nothing.
- One mutation, then drain `poll_output` until it yields a timeout. A UDP
  send that returns `WouldBlock` stays pending, and no further mutation
  happens until that datagram is sent.

**Backpressure.**

- Native: call `poll_transmit(sid)` only when the channel's `available()`
  is at least `send_limit(sid)`.
- Browser: call it only when `bufferedAmount + send_limit(sid)` is at most
  4 MiB. `bufferedAmountLowThreshold` wakes the loop.
- A message already pulled that the channel refuses (`Ok(false)`, an error,
  or a thrown `send`) closes the session.

**Failure.** Channel close, ICE failure, DTLS failure or a 10-second
connect timeout calls `close_session` and drops the peer connection.

## QUIC transport

- One quinn endpoint per process, used to dial and to accept. ALPN
  `mesh/1`. No WebPKI roots.
- One self-signed certificate per process, made with rcgen at start. It is
  not written to disk.
- **Roles.** The offerer listens. The answerer sends `answer`, then dials
  the offer's `addr`, then opens the one bidirectional stream.
- **Pinning.** Both sides present a certificate. The rustls verifiers
  accept any certificate, check the handshake signature, and then compare
  the SHA-256 of the peer's end-entity DER with the fingerprint from
  signalling. A mismatch closes the connection. The offerer matches an
  incoming connection to a session by that fingerprint.
- An incoming connection with no matching session waits up to 5 seconds for
  the `answer` to arrive, then is closed. At most 8 wait at once.
- **Framing.** `u32` big-endian length, then the message. No datagrams.
- **Receive.** The length is checked against the session's `max_recv`
  before any buffer is allocated or grown. A larger length, or zero, closes
  the session.
- **Capacity.** 1 MiB, the embedder's choice.
- **Backpressure.** Each session has one outbound buffer of at most
  `send_limit + 4` bytes. `poll_transmit` is called only when it is empty.
- **Failure.** Stream reset, stream finish, connection loss or a 10-second
  connect timeout calls `close_session`.

**Address.**

- `addr` is the endpoint's local UDP socket address.
- If the IP is a private host address (loopback, RFC 1918, link-local,
  CGNAT, ULA or unspecified), the server replaces the IP with the
  signalling connection's observed source IP and keeps the port. It does
  not log either.
- A client that learned a server-reflexive address from the configured
  STUN list sends that. It is not private, so the server leaves it alone.
- This fails for symmetric NAT, and, when STUN is unset, for any NAT that
  rewrites the UDP port. Two peers behind the same NAT need hairpinning.
  Those peers use the HTTP seed.

## Dialing

These are client rules. They need no protocol field.

- A peer dials ids from `swarm` until it holds `max_sessions` mesh
  sessions or 8 signalling sessions.
- A browser always offers `webrtc`.
- A native peer offers `quic` when the target's `transports` include
  `quic`, and `webrtc` otherwise. It does not probe with a transport the
  target did not list.
- **Glare.** If an offer arrives from a peer we have a pending offer to,
  the side with the lower connection id keeps its offer. The other sends
  `bye` for its own and answers.
- One mesh session per remote connection id. The table is keyed by the
  remote id. A second offer from an id that already keys a mesh session
  is answered with `bye`.
- When only A reconnects signalling, A gets a new id and B keeps its id.
  A still holds its session under B's unchanged id. B has no entry for
  A's new id, so B is the side that offers to that new id. A, the side
  that reconnected, answers that offer with `bye`. The outcome is one
  `bye` and no second session.
- After both sides reconnect, both connection ids are new, so a second
  mesh session to the same process is possible. mesh-core accepts it.
  `max_sessions` bounds how many stay open.

## Driving mesh-core

One loop, the same on both targets.

1. Feed inbound messages with `handle_message(sid, bytes, now)`.
2. Drain `poll_event` until `None`. Always before retrying anything.
3. For each session in `sessions_with_output()` whose transport can take
   `send_limit(sid)`, call `poll_transmit` and hand the message over.
4. Call `handle_timeout` at `poll_timeout`.

- `now` is monotonic milliseconds: `Instant` natively, `performance.now()`
  in the browser.
- The 32-byte seed comes from the OS or from `crypto.getRandomValues`.
- `SessionClosed` from the core closes the transport. A transport failure
  calls `close_session`.
- `ManifestReceived` goes to `add_manifest` with the configured publisher
  key. A peer joins the new manifest's swarm after adopting it.

**HTTP seed.**

- `Unavailable` is raised by mesh-core only for an `Urgent` want, once per
  episode. `Background` wants are not fetched from HTTP. The journey wants
  the traded chunks at `Background` and the seed chunk at `Urgent`.
- On `Unavailable { root }`: one `GET {server}/chunks/{64 hex}` of at most
  the manifest `chunk_size` bytes, then `insert_chunk`. A longer body is a
  failed fetch. The core still verifies the bytes.
- A failed fetch calls `want(root, Urgent)` again after 5 seconds, at most
  8 times. mesh-core will not raise `Unavailable` again until that call
  clears `raised`.
- At most 4 fetches run at once.
- When a mesh session closes, chunks that were in flight on it and are
  still missing are re-wanted at `Urgent`.
- The signalling socket never carries chunk bytes.

## Resource bounds

| Item | Bound |
|---|---|
| Hub | 4096 connections; per-source-IP cap default 32; 1024 swarms, each `swarm` reply a window of at most 64 ids; 8 sessions per connection; outbound 128 KiB per connection |
| WebRTC send buffer, native | 8 MiB per session |
| WebRTC send buffer, browser | 4 MiB per session, plus one message |
| QUIC send buffer | `send_limit + 4` per session, plus quinn's stream window |
| QUIC reassembly | `max_recv` per session, allocated after the length check |
| UDP socket buffers | 4 MiB each way per WebRTC peer connection |
| Sessions | `MeshConfig::max_sessions` (64) |

The native worst case is 64 sessions × 8 MiB of SCTP buffer, 512 MiB, if
every peer stalls with a full buffer. An embedder short of memory lowers
`max_sessions`. The core's `upload_stall_ms` stops feeding a session that
is not polled.

## Tests

- **Hub**, scripted traces, native and wasm32:
  - a third connection cannot relay into a session;
  - an offer to self, to an unknown id and to a peer with no shared
    manifest creates nothing;
  - `from` is always the sender's id;
  - each cap rejects at its limit and state size does not grow past it;
  - disconnect relays `bye`, frees sessions and deletes empty swarms;
  - binary, oversize, unknown `t` and malformed JSON;
  - an unknown transport name in `transports` or in an offer is ignored
    and creates no session;
  - the QUIC rewrite for private and public addresses.
- **QUIC**, native loopback, two peers and an in-test hub: a chunk moves
  each way; a wrong fingerprint is refused on each side; a length prefix of
  `max_recv + 1` closes the session before allocation.
- **WebRTC native to native**, loopback: a 1 MiB capacity session moves a
  256 KiB chunk as one Data message.
- **Backpressure**: a stalled receiver stops `poll_transmit` calls; the
  session is closed only when a pulled message is refused.
- **wasm**: `cargo build -p mesh-transport --lib --target
  wasm32-unknown-unknown --no-default-features`, and
  `cargo tree -p index-server` shows neither str0m nor quinn.

## Journey

Automated: `crates/mesh-transport/scripts/journey.sh`. It builds the wasm
package and runs `cargo test -p mesh-transport --test journey -- --ignored`.

1. The test writes a fixture (`chunk_size` 16384), builds
   `index_server::router(state)`, wraps it in a layer that counts
   `GET /chunks/{root}` per root, and serves it on `127.0.0.1:0` with
   `into_make_service_with_connect_info` so the upgrade can see the peer
   address. It also serves `demo/` and a test-only `POST /report` on a
   second port.
2. It picks three chunk roots: A, B and C.
3. A native peer starts holding A (`mark_have` after loading it from the
   fixture directory). It wants B, Background, and C, Urgent.
4. Headless Chromium loads the demo page with the spike's flags. The wasm
   peer starts holding B, which the page fetches from the test port (not
   from the server) and passes to `mark_have`. It wants A, Background, and
   C, Urgent.
5. Both join the manifest's swarm and connect over WebRTC.
6. The page posts its `session_stats` and `totals` to `/report`.

Assertions:

- Native `chunks_up >= 1` and `chunks_down >= 1` for the session. The same
  for the browser.
- The server's count for A and for B is zero.
- The server's count for C is at least 1, and both peers hold C.

Native-to-native QUIC is covered by the loopback test above, not by the
journey. The journey has one native peer. A second acceptance run, or a
test hook that stops one side from offering, covers a browser as the
WebRTC answerer. Random connection ids otherwise exercise only one of the
two WebRTC paths.

**By hand.**

```bash
cargo build --release -p index-server
cargo build --release -p mesh-transport --features native-peer --bin mesh-peer
cargo build --release -p mesh-transport --lib \
  --target wasm32-unknown-unknown --no-default-features
wasm-bindgen --target web --out-dir crates/mesh-transport/demo/pkg \
  target/wasm32-unknown-unknown/release/mesh_transport.wasm

KEY=$(target/release/index-server fixture --out /tmp/mesh-demo --records 5000)
target/release/index-server serve --data /tmp/mesh-demo \
  --publisher-key "$KEY" --http 127.0.0.1:8080 &
target/release/mesh-peer --server http://127.0.0.1:8080 \
  --publisher-key "$KEY" --want all &
python3 -m http.server -d crates/mesh-transport/demo 8081 &
chromium --allow-loopback-in-peer-connection \
  --disable-features=WebRtcHideLocalIpsWithMdns \
  "http://127.0.0.1:8081/?server=http://127.0.0.1:8080&key=$KEY"
```

The EYES checkbox for that page is in `tasks.md`. The builder does not
check it. A person should see `connected`, one peer, `chunks_down` and
`chunks_up` both rising after pressing fetch, a non-zero HTTP fallback
counter only for chunks the native peer lacks, and one lookup result
with a title and an infohash.

The demo page has four things: connect, fetch, counters, one lookup
result. It is not a search UI.

## Unverified hypotheses

- webrtc-native-interop: a native Rust peer can hold WebRTC data channels with browser WASM peers at useful throughput — go

## Limits

- **mDNS host candidates.** A stock Chromium hides host addresses behind
  `.local` names. str0m does not resolve them. With an empty STUN list a
  browser-to-native session then depends on the browser reaching the
  native peer's host candidate first, and str0m accepting the resulting
  peer-reflexive candidate. The spike and the journey disable mDNS hiding
  (`--disable-features=WebRtcHideLocalIpsWithMdns`). The by-hand demo uses
  the same flag. Stock Chromium flags are not the acceptance path.
- **Other browsers.** Chromium 158 honors a munged `max-message-size` on
  both paths that were measured: the browser offer, and the browser
  answer (native str0m offers; the answerer addendum in the spike
  finding). A browser that ignores the munge leaves 262144, and mesh-core
  already slices a 256 KiB chunk into two Data messages at that capacity.
- **Background tabs.** Browsers throttle timers in a hidden tab, so
  `handle_timeout` runs late and peers of that tab see progress timeouts.
  A visible tab is the demo and the journey.
- **Dev-dependency cycle.** The journey test dev-depends on
  `index-server`, which depends on `mesh-transport`. Cargo allows this.
  Feature unification may turn `native-peer` on for the server copy inside
  that test build. `cargo tree -p index-server` on a normal build is the
  check that the server does not link str0m or quinn.
