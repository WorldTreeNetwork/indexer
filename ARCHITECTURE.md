# Architecture

Why the indexer is shaped the way it is. What is built is in
`openspec/specs/`; this file records the decisions behind it. ADRs are
amended at fold time and prior ADR text is kept.

Goal (campaign `indexer-7kz`): mirror the Internet Archive torrent index,
served from one Rust binary over HTTP, Torznab, a BitTorrent tracker, and
the index published as its own torrent, with clients sharing index
bandwidth over a mesh (browser WebRTC via WASM, native QUIC). Non-goals:
mirroring content, a search UI, accounts or auth, multi-node clustering.

## Components

Rust workspace, `members = ["crates/*"]`, toolchain pinned to 1.95.0 with
`wasm32-unknown-unknown` (`rust-toolchain.toml`).

| Crate | Role | Living spec |
|---|---|---|
| `crates/index-format` | Wasm-safe index format: segments, chunks, signed manifest, sparse lookups, torrent layout. No filesystem, network, threads or randomness in default features. | `openspec/specs/index-format/spec.md` |
| `crates/index-server` | The one server binary (axum 0.8 + tokio). Owns the data directory (`<data>/manifest.ixsm` installed last by atomic rename, `<data>/segments/s{seq:020}.seg` packs, `<data>/.publish.lock` held by every publisher through `store::Publisher`), serves `/manifest`, `/chunks/{root}`, `/v1/items`, `/v1/infohash`, `/healthz`, and hot-swaps manifests. Each protocol plugs in as a `routes()` module merged in `app::router` or a listener spawned in `app::start`. | `openspec/specs/serve-http/spec.md` |
| `crates/index-server` (`torznab`) | `GET /api` Torznab (caps, search and its typed variants), magnets from configured trackers, bounded pack reads per search. | `openspec/specs/serve-torznab/spec.md` |
| `crates/mesh-core` | Sans-IO mesh protocol state machine (wire v1, types 0x01 to 0x0B), wasm-safe, tested natively and on wasm32 under Node. | `openspec/specs/mesh-core/spec.md` |
| `crates/index-server` (`tracker`) | HTTP `/announce` and `/scrape` on the HTTP listener, UDP tracker on `--tracker-udp`; membership in the index checked off the hot path; up to 16 extra registered infohashes. | `openspec/specs/serve-tracker/spec.md` |
| `crates/index-server` (`index_torrent`) | `GET/HEAD /index.torrent`, `/index.magnet`, `/webseed/{name}/{*path}`: the adopted snapshot as one v1 multi-file torrent named `index-<manifest id>`, webseeded from the packs, its infohash registered as one of the tracker's 16 extra slots. | `openspec/specs/serve-index-torrent/spec.md` |
| `crates/mesh-transport` | Transports for mesh-core: browser WebRTC (wasm + web-sys), native WebRTC (str0m 0.26) and QUIC (quinn) behind the off-by-default `native-peer` feature, the sans-IO signalling hub the server mounts at `GET /mesh/v1`, the `mesh-peer` binary, and `demo/`. The server build does not link str0m or quinn. | `openspec/specs/mesh-transport/spec.md` |
| `crates/index-crawler` | Separate binary (`full`, `refresh`, `rollup`) that scrapes the Internet Archive and publishes through `index_server::store::Publisher`; state and the publisher key live in its state directory (`catalog.json` holds the public key). | `openspec/specs/ingest-crawler/spec.md` |

## ADR-001: index format

Folded 2026-12-02 from `openspec/changes/archive/2026-12-02-add-index-format/design.md`.
Orchestrator DECISION 1 (newest-suffix compaction) is recorded in that
change's `steer.md`.

**Context.** One index is served four ways (HTTP, Torznab, BitTorrent tracker,
index-as-torrent) and shared peer-to-peer by browser (WASM, WebRTC) and native
(QUIC) mesh clients. Spike `ia-btih-scrape`: ~129M IA items, ~121 B per record
raw. Updates arrive as crawls that touch a small fraction of items.

**Decision.**

1. The index is an ordered list of **immutable segments** under one **signed
   manifest**. A segment is entries (records and tombstones) sorted by
   identifier plus two secondary indexes (infohash prefix, title terms) and a
   directory, written as one byte stream.
2. **Segments are bounded**: at most `max_entries` entries (default
   4,194,304; hard ceiling `u32::MAX`). A full index is a *run* of base
   segments with disjoint, ascending identifier ranges, followed by delta
   segments. The manifest records each segment's min and max identifier, so
   identifier lookups skip segments whose range excludes the key. No core path
   needs the whole index in memory or an external sort.
3. The stream is cut into **chunks of exactly `chunk_size` bytes** (zero
   padded). `chunk_size` is a power of two in [16 KiB, 16 MiB], default
   256 KiB, and is the **piece length** of any torrent built from the index.
4. A chunk is addressed by its **BEP 52 pieces root**: SHA-256 merkle tree
   over its 16 KiB blocks. Every chunk is a power-of-two number of whole
   blocks, so no padding leaves arise; padded zero bytes inside a chunk are
   real bytes and are hashed. A piece-sized file in a v2 torrent has exactly
   this root and no piece-layer entry. The manifest also records the chunk's
   SHA-1, which is the v1 piece hash when chunk files are concatenated in the
   pinned torrent order (every chunk is a whole piece; no pad files).
5. **Deltas** are new segments appended to the manifest: upserts (full
   records) and tombstones (identifier only). Newest segment wins per
   identifier. **Compaction** merges a **newest-suffix run** of segments (a
   run that ends at the newest segment; the whole list is the full case) into
   new bounded segments appended with fresh seqs above the current maximum.
   Tombstones are dropped only when the run starts at the oldest segment
   (full compaction). Any other range is rejected with
   `Error::CompactionRange` (DECISION 1).
6. The manifest is **Ed25519-signed** (strict verification) over a canonical
   binary body with a domain-separation prefix. Verifiers pass the trusted
   publisher key; the key in the body must equal it. Every varint is
   shortest-form, so each manifest has exactly one valid byte encoding and
   one id.
7. The core crate has **no filesystem, network, threads or randomness**, so
   it compiles for `wasm32-unknown-unknown`. Reads go through a synchronous
   `ChunkSource` whose miss is a typed, recoverable `MissingChunk(id)`; an
   async fetcher (mesh, HTTP) fetches that one chunk and retries. A
   filesystem store sits behind the `fs` feature.

**Consequences.** Unchanged segments keep their chunk ids across manifests.
A small delta costs at least one chunk. Infohash and title queries visit every
segment (~31 base segments at 129M with the default cap, plus deltas); each
visit is a cached directory plus one or a few chunks. No block compression yet:
the codec byte is reserved (`0 = raw`); a reader rejects an unknown codec,
so adding a codec is an extension that old readers refuse loudly, not a silent
compatibility promise. Space held by superseded base entries is
reclaimed only by full compaction, and a full compaction re-cuts the base
segments, so most chunk ids change and replicas re-fetch most of the index.
Mid-list or leveled compaction is a later change.

**Rejected.** (a) SHA-1-addressed chunks: weak, and v2 clients would not share
hashes. (b) One merkle tree over the whole index: a delta would change every
interior node. (c) Content-defined chunking: does not match a fixed piece
length. (d) serde/postcard: format would hinge on a crate's encoding.
(e) Trusting the embedded key: lets anyone re-sign. (f) One unbounded base
segment with external-sort scratch in the core: needs filesystem or GBs of
RAM in the builder; bounded segments get the same lookups with a few more
directory reads.

## Data directory: one enforced publisher

Folded 2026-12-02 from `add-serve-http` (no ADR; detail in
`openspec/changes/archive/2026-12-02-add-serve-http/design.md`).
Orchestrator DECISION 2: concurrent manifest publication is prevented by an
exclusive lock on `<data>/.publish.lock`, not by a documented single-writer
rule. The only supported writer is `index_server::store::Publisher`; install
refuses a manifest that is not newer and packs that are missing or the wrong
length. Old packs are never garbage-collected yet (follow-up `indexer-4m3`).
Undo: drop the lock in a later change; no data-format impact.

## Torznab search bound

Folded 2026-12-02 from `add-serve-torznab` (no ADR). Orchestrator DECISION 5:
the spec states the narrower guarantee honestly (a per-search pack-read
budget, with residual cache-hit work disclosed) instead of changing
index-format now. A tight bound is follow-up `indexer-pb1`
(`search_title_bounded`); an empty-query latest feed is `indexer-jqr`.

## ADR-002: mesh core protocol

Folded 2026-12-02 from `openspec/changes/archive/2026-12-02-add-mesh-core/design.md`.
Orchestrator decisions on this change: DECISION 3 (over-budget manifests are
rejected at `add_manifest` with `ChunkTooLarge`; defaults admit chunks up to
4 MiB), DECISION 4 (reliable ordered whole-message sessions, the tripwire of
DECISION 3 after a third loss-tolerance send-back), DECISION 6 (availability
snapshots are single-message; segments over 130,776 chunks are rejected with
`SegmentTooLarge` instead of paging; undo is paging in a later protocol
version).

**Context.**

- Browser peers (WebRTC data channels) and native peers (QUIC) share index
  chunks.
- The index (`add-index-format`, landed fecf61f) is ~19.5 GB in ~75,000
  chunks of 256 KiB (FACT 4, 8). Chunks are addressed by BEP 52 root and
  listed by signed manifests.
- Successive manifests share most chunks and keep segment seqs (DECISION 1).
- A browser never holds the whole index.
- The HTTP server is the seed of last resort (mesh-transport).
- Accounts and auth are a non-goal.

**Decision.**

1. **Sans-IO core.** `mesh-core` is a state machine with no threads, timers,
   sockets, randomness or async.
   - The embedder passes in monotonic time (`now: u64` ms), a 32-byte
     entropy seed at construction, and inbound message bytes.
   - The embedder pulls outbound messages per session, pulls events, and
     calls `handle_timeout` at `poll_timeout`.
   - One code path runs natively and on `wasm32-unknown-unknown`.
2. **Reliable ordered sessions (DECISION 4).** One mesh message is one
   transport message.
   - Within a session, the transport delivers every message the core
     emitted, whole, unmodified, exactly once and in order. Otherwise the
     session dies: the embedder calls `close_session`.
   - A peer whose messages break an ordering rule below is a protocol error
     that closes the session.
3. **Bounded messages, directional limits** `[R1]`. Each side fixes
   `max_recv` at `open_session` and never changes it.
   - `max_recv` is the smaller of the side's config and the transport's
     capacity, between 16 KiB and 1 MiB.
   - A side sends at most the peer's `max_recv`, and at most 16 KiB until it
     has the peer's Hello.
4. **Store keyed by chunk id; availability keyed by segment.**
   - The embedder's store is any `index_format::{ChunkSource + ChunkSink}`.
   - The local holding is a set of chunk ids, so moving to a new manifest
     keeps every chunk.
   - On the wire, availability is per **segment digest**: SHA-256 of
     `"mesh-core/segment/v1\0"` ‖ the segment's chunk roots in order.
   - Per session and digest, a sender sends one snapshot, then in-order
     deltas. Withdrawal is a single empty snapshot.
5. **Version interop.**
   - Peers on different manifests trade every segment whose digest both
     know. Unchanged segments keep their digest.
   - Requests name a chunk root.
   - A side that adds a manifest asks each session for a snapshot of each
     digest it newly knows.
6. **Session-scoped accounting.** Counters live for a session and totals for
   the `Mesh` value. Nothing persists. The only identity is the session id
   the core assigns.

**Consequences.**

- Mesh-transport is a thin adapter; its obligations are listed in the archived design.md (section after this ADR).
- Whole-chunk verification identifies a corrupt sender exactly, because one
  chunk comes from one request to one session.
- A sparse browser's availability costs a few hundred bytes; a full peer's
  costs ~10 KB.
- The cost: transports must be reliable and ordered. That suits both
  transports this campaign builds. An unreliable WebRTC channel configuration
  is outside the contract.
- This decision is costly to undo once mesh-transport is built on it.

**Rejected.**

- (a) Per-block merkle proofs: finer blame and more state, with little gain
  at 256 KiB.
- (b) Chunk-id lists as have-maps: 2.4 MB for a full peer.
- (c) Manifest-position bitmaps: break across versions.
- (d) Tolerating loss, duplication and reordering in the core. Rounds 1–3
  found successive defects in handshake termination, availability
  convergence and replay. Both transports' reliable modes make that
  machinery dead weight (DECISION 4).
- (e) A `rand` or clock dependency: breaks determinism and wasm portability.
- (f) Async storage traits: forces an executor into the core.

## Tracker peer model

Folded 2026-12-02 from `add-serve-tracker` (no ADR; recorded in that
change's `steer.md`). Orchestrator DECISION 7: a peer entry is one endpoint
(announce source IP plus announced port); `ip=` and `ipv6=` are ignored;
entries expire individually; a response omits every entry carrying the
announcer's peer_id; scrape is read-only (no swarm creation, no membership
lookup, no mutation); the generation is the loaded snapshot's sequence, with
no side counter. Undo: a later change adding BEP 7 dual-address announces.

## ADR-003: mesh transport

Folded 2026-12-02 from `openspec/changes/archive/2026-12-02-add-mesh-transport/design.md`.
Spike: `docs/spikes/webrtc-native-interop/`. Builds on ADR-002 (DECISION 4).
Later direction, not decided here: an Iroh transport for native peers is
being spiked outside this campaign (`indexer-9lt`); WorldTree Edge now serves both `edge.worldtree.network` and the published
`iroh-relay.worldtree.network` (indexer-7kz FACT 33). The relay uses TCP
443 and QUIC address discovery uses UDP 7842. Native transport adoption
still awaits a direct-path measurement across independent NATs. [WorldTree Edge runbook](https://github.com/WorldTreeNetwork/mjolnir/blob/c4804d4bc7874956871c0c3ef225a9368a4cd709/docs/runbooks/iroh-relay.md)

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
