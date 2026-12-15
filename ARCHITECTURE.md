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
| `crates/index-server` (`torznab`) | `GET /api` Torznab (caps, search and its typed variants); item links are the Archive's `_archive.torrent` and magnets carry the Archive's trackers and webseed; bounded pack reads per search. | `openspec/specs/serve-torznab/spec.md` |
| `crates/index-server` (`ranked`) | Embedded Tantivy 0.27 title index under `<data>/search/` (`g-<n>` generations), built and caught up by one background task; `/v1/search` and Torznab rank through the shared `ranked/exec.rs`, and fall back to the title scan when no index is ready or `--search off`. ADR-004. | `openspec/specs/serve-http/spec.md` (Ranked title index) |
| `crates/mesh-core` | Sans-IO mesh protocol state machine (wire v1, types 0x01 to 0x0B), wasm-safe, tested natively and on wasm32 under Node. | `openspec/specs/mesh-core/spec.md` |
| `crates/index-server` (`tracker`) | HTTP `/announce` and `/scrape` on the HTTP listener, UDP tracker on `--tracker-udp`; membership in the index checked off the hot path; up to 16 extra registered infohashes. | `openspec/specs/serve-tracker/spec.md` |
| `crates/index-server` (`index_torrent`) | `GET/HEAD /index.torrent`, `/index.magnet`, `/webseed/{name}/{*path}`: the adopted snapshot as one v1 multi-file torrent named `index-<manifest id>`, webseeded from the packs, its infohash registered as one of the tracker's 16 extra slots. | `openspec/specs/serve-index-torrent/spec.md` |
| `crates/mesh-transport` | Transports for mesh-core: browser WebRTC (wasm + web-sys), native WebRTC (str0m 0.26) and QUIC (quinn) behind the off-by-default `native-peer` feature, the sans-IO signalling hub the server mounts at `GET /mesh/v1`, the `mesh-peer` binary, and `demo/`. The server build does not link str0m or quinn. | `openspec/specs/mesh-transport/spec.md` |
| `crates/index-crawler` | Separate binary (`full`, `refresh`, `rollup`, and `pubkey`, which prints the `--publisher-key` value) that scrapes the Internet Archive and publishes through `index_server::store::Publisher`; state and the publisher key live in its state directory (`catalog.json` holds the public key). | `openspec/specs/ingest-crawler/spec.md` |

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

Amended 2026-12-08 (fold of `add-segment-garbage-collection`, `indexer-a16`
DECISION 4): old packs are now collected only by the explicit operator
command `index-server gc`, never automatically and never by `serve`. It is
a dry run unless `--delete` is given, takes the publisher lock (refusing if
held), refuses if the manifest does not verify, and unlinks only direct
children of `<data>/segments` that the verified manifest does not list and
whose own modification time is older than `--grace` (default 24 h). Grace is
the file's age, not time since supersession; a running server stays safe
because `Packs::open` maps every pack at load. The lock does not cross
virtio-fs, so gc runs inside the catalog VM, and a crashed crawl must be
resumed or reset before `--delete`. Undo: stop running the command; nothing
else depends on it.

## Torznab search bound

Folded 2026-12-02 from `add-serve-torznab` (no ADR). Orchestrator DECISION 5:
the spec states the narrower guarantee honestly (a per-search pack-read
budget, with residual cache-hit work disclosed) instead of changing
index-format now. A tight bound is follow-up `indexer-pb1`
(`search_title_bounded`); an empty-query latest feed is `indexer-jqr`.

Amended 2026-12-08 (fold of `update-torznab-empty-query`, `indexer-a16`
DECISION 3): an empty Torznab search, general or typed, is served from the
ranked index ordered by catalogue segment sequence descending (newest
edition first, not upload date), inside the typed function's category
family; with no ranked index it stays zero items and reads nothing. There
is no enumeration API in index-format. `indexer-pb1` was closed as not
doing (DECISION 6): the title scan it bounds is only a fallback now.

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

## Torznab downloads use the Archive's torrent

Folded 2026-12-08 from `update-torznab-archive-links` (no ADR; human
2026-12-08 under `indexer-r1a`: use the Archive's infrastructure wherever it
exists). Torznab item downloads rely on the Archive's own `.torrent`, its
trackers (`bt1`/`bt2.archive.org:6969`) and its webseed
(`https://archive.org/download/`); this server's tracker no longer appears on
item magnets unless an operator lists it with `--torznab-tracker`, and serves
the catalogue's own torrent. Undo: a change that restores the announce-URL
fallback in `serve-tracker` and the magnet link in `serve-torznab`.

## ADR-003: mesh transport

Folded 2026-12-02 from `openspec/changes/archive/2026-12-02-add-mesh-transport/design.md`.
Spike: `docs/spikes/webrtc-native-interop/`. Builds on ADR-002 (DECISION 4).
Later direction, not decided here: an Iroh transport for native peers is
being spiked outside this campaign (`indexer-9lt`); WorldTree Edge serves it at
`edge.worldtree.network` (indexer-7kz FACT 33). The relay uses TCP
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
- **No forwarded-header trust.** *(Superseded 2026-12-08 by the next
  bullet; original text kept.)* The server does not read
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
- **Forwarded-for only from a trusted proxy** (amended 2026-12-08, fold
  of `update-tracker-trusted-proxy`, `indexer-a16` DECISION 2). The
  client address comes from `X-Forwarded-For` only when the TCP peer is
  inside a `--trusted-proxy` CIDR (repeatable, default none). The server
  walks the header from the right and takes the first address not
  itself trusted; a token that does not parse ends the walk and the
  socket address is used. With no trusted proxy, or a peer outside
  every trusted CIDR, the header is ignored and the socket address is
  the client. That one address is the HTTP tracker peer, the
  membership source, and the mesh observed source, so the
  per-source-IP cap (`--mesh-per-ip`, default 32) and the QUIC rewrite
  count and point at the client rather than the proxy. UDP announces
  keep the socket address. PROXY protocol is not read.
  `--tracker-trust-forwarded-for` (leftmost address from any socket)
  was removed. `index-server` has no TLS of its own, so a public
  deployment sits behind a reverse proxy; until that proxy sends
  `X-Forwarded-For` and the operator names it with `--trusted-proxy`,
  every connection shares the proxy's address as before, and native
  peers behind it fall back to HTTP unless STUN is set. Undo: a change
  that removes `--trusted-proxy` and returns to the socket address.
- **PROXY protocol behind the Mjolnir gateway** (amended 2026-12-08,
  fold of `add-proxy-protocol`, `indexer-8wj`; amends the previous
  bullet's "PROXY protocol is not read"). Behind the Mjolnir gateway
  the operator uses `--proxy-protocol` with `--trusted-proxy`. That
  gateway rewrites only the first header block of a connection and
  then copies bytes raw, so `X-Forwarded-For` from it can be forged on
  a later keep-alive request. With `--proxy-protocol` on (default
  off), a connection from a peer inside a trusted CIDR must begin with
  one PROXY v1 or v2 header; its TCP source is the client address for
  every request on that connection and `X-Forwarded-For` is ignored
  there. A peer outside every trusted CIDR is served as plain HTTP.
  `X-Forwarded-For` remains for proxies that set it on every request
  (nginx, Caddy). The gateway half is Mjolnir bead `mjolnir-rx7v` and
  is not built yet; nothing is switched on in production, and the
  server flag and the gateway flip together. Undo: leave
  `--proxy-protocol` off.
- **Per-connection forwarded-for behind the Mjolnir gateway** (amended
  2026-12-09, fold of `update-forwarded-for-scope`, `indexer-xw2`;
  amends the previous bullet's "the operator uses `--proxy-protocol`").
  As of 2026-12-09 the Mjolnir gateway (its commit `7748f64d`) replaces
  `X-Forwarded-For` on the first request of each connection only, so
  production uses `--trusted-proxy 45.76.77.97/32
  --forwarded-for-scope connection`. That scope latches the client
  address from the first request the server parses on the connection
  and ignores the header on later requests of that connection. A
  trusted peer's first head must be all CRLF, or the connection is
  closed, because the gateway and `httparse` disagree on where a
  bare-LF head ends. `--proxy-protocol` stays off because the gateway
  does not send it; Mjolnir bead `mjolnir-rx7v` remains the cleaner
  design. `--forwarded-for-scope request`, the default, remains the
  scope for proxies that rewrite every request and may reuse an
  upstream connection for different clients. Undo: drop
  `--forwarded-for-scope connection` and `--trusted-proxy` from the VM
  unit.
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

## ADR-004: ranked title search

Folded 2026-12-08 from
`openspec/changes/archive/2026-12-08-add-ranked-title-search/design.md`
(decisions 1 to 12; decision 12 amended by `indexer-7nd.5`). Evidence:
`docs/spikes/title-index-at-scale/finding.md`. Campaign `indexer-7nd`.
Builds on ADR-001 (manifest and segments) and the Torznab search bound
above, which still governs the scan fallback.

**Decision.**

- **Engine and place.** Ranked title search is a Tantivy 0.27 index
  embedded in `index-server` (`crates/index-server/src/ranked/`). No other
  crate depends on it. It is derived state in `<data>/search/` (or
  `--search-dir`), never in a pack, the manifest or the publisher lock;
  deleting it is always safe and causes a rebuild.
- **Pairing with catalogue editions lives in the commit.** Every Tantivy
  commit carries a JSON payload written atomically with its `meta.json`:
  `{format, manifest_id, sequence, publisher, chunk_size, segments:
  [[seq, descriptor_hash], ...]}`. There is no side pointer or lineage
  file. A commit for the served manifest is paired; one whose every
  segment the served manifest still lists unchanged (all others at a
  higher seq) is an append ancestor and is caught up in place; anything
  else is not updatable and is rebuilt. After a restart only paired or
  append-ancestor generations are opened; the rest are deleted.
- **Generations and durability.** Each index lives in its own
  `<search-dir>/g-<n>/` with monotonically increasing `n`. Tantivy 0.27's
  `atomic_write` syncs the temporary file but not the directory after the
  rename, so the indexer fsyncs the generation directory after every
  commit and a sync failure fails the job before anything is published.
  A rebuild commits once, at the end; a generation with no payload-bearing
  commit is incomplete and deleted at startup. One shared `Generation` per
  directory is retired only when a reader from another generation is
  published, and its directory is deleted when the last user drops it.
- **Editions.** One `ArcSwap<Edition { snapshot, ranked }>` replaces the
  snapshot swap for search. Adoption stores `{new snapshot, current
  reader}`; the indexer stores `{current snapshot, new reader}` only if the
  reader's sequence rises and does not pass the snapshot's. A request loads
  one edition before admission and uses only it. When the reader trails,
  membership, totals and counts are the reader's edition; page records are
  hydrated from the snapshot, dropping hits it no longer holds or the
  filter no longer keeps (no refill), and `search_sequence` says which
  edition ranked them.
- **Background build, catch-up, scan fallback.** One indexer task runs
  one job at a time against a pinned snapshot, signalled by a `watch`
  channel; adoption, chunk serving and point lookups never wait on it.
  Appends are applied in place (delete by id, add the newest record,
  rollback if superseded by a non-append); anything else is a full
  rebuild from a newest-wins merge into a new generation while the old
  reader keeps answering. Each reader is warmed before it is published.
  Until a reader is published, or with `--search off` (no directory
  created or read), `/v1/search` and Torznab answer by the bounded title
  scan.
- **Decision 12: appends never abandon a rebuild.** A rebuild (12 to 15
  minutes at 129M) keeps building through adopted appends of its target,
  publishes its own target, then catches up in place. Any other newer
  manifest abandons it, but at most once between two completed rebuilds
  (one in-memory flag, cleared on publish), because `index-crawler
  refresh` rolls deltas up every 8 segments and those rollups alone would
  otherwise starve the build. A needed rebuild publishes within about two
  build times.
- **One execution path.** `/v1/search` and Torznab share
  `crates/index-server/src/ranked/exec.rs` (admission permit held through
  scoring and hydration, one chunk budget per request, stale-hit rule).
  The ranked category filter in `ranked/query.rs` depends on the Torznab
  category table in `torznab.rs` (`categories`, `MEDIATYPE_FAMILIES`,
  `TV_COLLECTIONS`), and a test keeps the two in step; changing Torznab
  categories changes ranked Torznab filtering.

**Consequences.** Deep pages past `--search-max-depth` (10,000) return no
records with exact totals (`truncated: "depth"`). BM25 statistics include
deleted documents until merges; English stemming widens matching. A
rebuild needs about 15 minutes and about 12 GB extra disk at 129M. Ranked
hits are scattered across packs, so a cold page may exhaust the 128-chunk
search budget where the scan would not; measuring that before deploy is
`indexer-axd`.

**Rejected.** (a) A separate search service, Postgres or a Bun backend:
out of the campaign's bounds and a second deployable. (b) Writing the
index into packs or the signed manifest: a signed-format change for
derived state. (c) A pointer or lineage file beside the index: a second
durable state that can disagree with Tantivy's commit. (d) Restarting a
rebuild on every newer manifest: publishing every 60 s starves it.
(e) Post-filtering Torznab `cat` after ranking: breaks exact totals.

Undo: `--search off` restores scan-only search with no data-format impact;
removing the module deletes only `<data>/search/`.

**Amended 2026-12-08** (fold of
`openspec/changes/archive/2026-12-08-update-torznab-ranked/`, `indexer-7nd.3`,
orchestrator DECISIONS 1 and 2): Torznab `t=search` and its typed variants
rank through the same `ranked/exec.rs` path whenever a reader is published
(stale-membership rules apply), with `cat` filtered inside the index query
by category family so `total` stays exact; Torznab collects no counts;
`offset + limit` past the ranked depth answers zero items with the exact
total and `X-Torznab-Truncated: depth`. The scan path, its window and the
Torznab search bound above are unchanged when no reader is published.

## ADR-005: independent unsigned library metadata

Campaign indexer-2h4, Decisions 3 and 4; implementation change
`add-library-metadata`. Initial design by Fable 5.2, revised by Codex,
accepted by independent fable-arch-review round 2.

Optional metadata is acquired by `index-crawler library --library DIR`, a
separate full sweep with no signing-key, data or canonical state arguments.
It never changes canonical scrape fields or publication. The operator must
choose a separate library directory; there is no production scheduling or
placement decision here. Per-process pacing is not aggregate rate isolation.

`library-format` is a network-free codec and reader shared by future crawler
and server consumers: the crawler already depends on index-server, so putting
the reader there would create a dependency cycle. It does not alter the signed
format, peer protocol or WASM. Version 1 is magic-tagged, sorted JSON lines;
the atomic head records byte length, count, SHA-256 and source configuration.
Version 2 (change `update-library-snapshot-compression`) stores the same stream
zstd-compressed, with the digest and count over the decoded stream and the head
length over the stored file. Readers verify the entire immutable file before yielding rows and expose the
normalization version. Verification cost and host fit remain release questions
in indexer-2h4.11, not claims established by the bounded trials.

Accepted pages and their checksum chain are durable before checkpoint advance.
Sealing writes and verifies one immutable snapshot before the head is replaced
and its parent synced. One nonblocking writer lock serializes acquisition.
Old snapshots are retained; there are no delta or GC commands. Unreferenced
snapshots may be removed manually after readers stop using them. Corrupt state
fails closed; restore a verified copy or move the directory aside and acquire
into a clean directory. There is no command to abandon an in-flight sweep.
`index-crawler library-archive` and `library-restore` (change
`add-library-blob-archive`) keep that verified copy off-host in a
content-addressed blob door; the index server never contacts the door.

Rows store bounded source creator/subject/date/language and oai_updatedate
values. Year and language codes are derived at read so alias corrections need
only a local rebuild. Description is reduced at acquisition: bound source
bytes before HTML parsing, omit scripts/styles, decode entities, collapse
whitespace, then cap at 4096 UTF-8 bytes. Arrays of descriptions are malformed,
not present. Requested/present/malformed/clipped remain separate states.
Identifiers over the codec's 4096-byte constant are skipped and counted.

Each completed full sweep wins whole, regardless of source timestamps, clearing
missing fields and removed identifiers. No prior row survives a wrong future
timestamp. Identifier and btih must both match a signed record before enrichment
is applied; an orphan cannot create membership or a download target. Tokens and
page validation reject detectable stale/reused pages; an undetectably stale
Archive response cannot be certified fresh. No metadata-only watermark is
relied on. A shrink refusal preserves fetch state for --allow-shrink without
refetching. Query/projection changes require --replace after a finished sweep,
create a new lineage, and keep generation increasing. Short and prose are both
supported; neither proves language/year population coverage or production fit.

## ADR-006: optional recoverable combined library index

Campaign indexer-2h4, Decisions 2, 5 and 6. Initial architecture by Fable 5.2,
reconciled by Codex; independent fable-arch-review accepted round 2 of
`add-library-index`. This is bounded local implementation, not production
capacity approval. The 26c2c30 repeated-corpus trial does not establish host fit.

The optional `index-server serve --library DIR` source is the ADR-005 corpus.
It requires `--library-index-max-bytes N` and `--library-max-lag-secs N`, both
positive. Without the source flag there is no library task, directory or reader.
Existing title and Torznab paths stay unchanged. Derived files live under
`<data>/library-index` or `--library-index-dir`, disjoint from source/title files.

One full streaming join creates one document per visible signed identifier.
Enrichment binds both identifier and infohash; orphans cannot create records.
`library/1` includes stemmed/plain titles, identifier components, unstemmed
creator values with 64-position boundaries, subjects, typed year/language,
and bounded stored evidence. Unknowns remain unknown. `--library-description
on` adds frequency-only prose postings only with a prose source. No prose
snippets are stored: successor ranking/HTTP code gets field-and-term evidence.
Alias expansion is .9 and must bump library normalization and rebuild.

Writer/search threads default to one, heap to 50 MB, minimum rebuild interval
to 30 seconds. `--library-index-threads`, `--library-search-threads`,
`--library-writer-heap` (decimal MB), and `--library-rebuild-secs` configure
validated bounds. Byte checks refuse an oversized generation at batch and
commit/merge boundaries; they are not a hard disk quota or an OS memory cap.
Active, rollback and staging generations may coexist, plus externally pinned
readers. Indexing yields at batches while the title full rebuild flag is set;
title never waits for library. These are scheduling mechanisms, not host-fit
claims. Representative load, rollup starvation and availability belong to .11.

Catalogue proof reuses ranked/store's publisher, exact manifest identity,
chunk-size and unchanged-segment append checks. Matching publisher and lower
sequence alone are insufficient. Rollups can invalidate proof and force a
rebuild. Every edition composition checks proof, including title-reader swaps
and catalogue adoption; query acquisition checks it again. Source lineage,
normalization, generation, digest and sweep must agree; an equal-generation
conflict fails closed until a different source version/lineage is supplied.
Title analyzer-version changes also invalidate the embedded history payload,
intentionally causing a safe library rebuild.

A source/catalogue change triggers a full replacement; changes during a build
coalesce rather than restart every append. Publication revalidates inputs,
then attaches the reader under the edition gate. A static current target does
not rebuild or expire merely from age. Trailing or transient-source-failure
readers expire inside per-query acquisition. The conservative persisted lag
origin is captured before either input is pinned and written in the first
commit. Restart or repeated reads never reset it. A late change to an old
current generation can therefore withdraw it immediately for a rebuild. A
backward clock step before the origin withdraws; a smaller backward step that
still follows the origin cannot be detected and is accepted. .11 must measure
the resulting availability cliff and whether rebuilding keeps up.

Generations are immutable random-ID directories. The first commit is
unverified; the data writer finishes merges, files/directories are synced,
and disk checksums, schema, count and bounded id/hash probes are checked.
A separate NoMergePolicy writer stamps verified:true, finishes, and syncs.
The stamp invariant compares segment identities as a set (metadata order may
change) and every segment data-file checksum. A focused three-segment test
validates this. No unverified generation can answer, including on restart.
Startup also requires a fully validated source. Failures leave a prior reader
usable only while proof and lag permit. Retained generations support source
rollback when proof still holds; otherwise rebuild. No signed data is changed.

Successors consume `Edition.library`, acquire a new `QueryReader` for each
query, then use its searcher/fields/analyzers, typed filter helper, hit evidence
and matched-fields mechanism. They must bind hits against that same edition's
served record before returning enrichment; .7 owns hydration and unavailability
responses. This node defines no ranking order, HTTP mode or UI behavior.

## ADR-007: explicit library HTTP protocol and unsigned result context

Campaign indexer-2h4, Decisions 7–10. Fable 5.2 initial protocol draft,
reconciled by Codex, independently accepted by fable-arch-review round 3 of
`add-library-search`. Follows ADR-006 without changing its schema/history/lag
checks or the frozen `library-ranking/1` policy.

Only `GET /v1/search?mode=library` opts in. Absent, empty or `title` mode keeps
the existing ten-key response and Torznab behavior. The website explicitly requests library mode by default. Unknown mode is JSON 400. Every library
request validates the decoded raw `type` at 128 UTF-8 bytes before trimming,
normalization or exact/hall/ranking precedence. All library validation errors
and unknown-mode errors are no-store. Library 200 responses are no-cache.

Valid exact infohash/identifier lookups and ordinary empty/hall browsing remain
independent of library availability. They add `mode:library`, `library:null`;
exact results ignore valid year/language filters. Clients must disclose that
fact. Empty supplied filters are invalid; after exact misses, a query with no
tokens and year/language gets 400. Unused form fields must be omitted.

A missing or expired/unvalidated/conflicting reader gives no-store JSON 503:
`error:library_unavailable`, `mode:library`, advisory
`reason:not_configured|not_ready|stale`, `retry:title`, plus the pinned
`x-manifest-sequence`. No records/total/counts are fabricated. Title retry
removes mode/year/language/identity, restarts offset zero and discloses that
those filters were lost. Busy, budget and depth remain distinct 200 outcomes.

The local Mjolnir source at 2b6aca3d, gateway `main.rs` lines 654,
1172–1196 and 1342–1356, forwards bytes through `run_proxy_local` without
parsing response status. `deploy/catalog/gateway-catalog.toml` selects that
TCP-backend path. This supports the local 503 contract only; no production
calls were made and deployed gateway behavior remains .11 evidence.

One Edition supplies reader and snapshot. Presence and supplied page identity
are checked before admission; acquisition checks lag/history inside the one
blocking closure owning the shared search permit. The permit survives client
disconnect through ranking, hydration and explanation. Depth is the smaller
of configured search depth and 10000; page limit defaults to 25, caps at 100.
Hydration uses the shared chunk budget. Busy/budget discard partial records
and context. A stale outage can consume a permit before acquisition refuses it.

Page identity combines policy and immutable generation, echoed separately.
Mismatch returns empty generation truncation without a permit and instructs a
restart. A rebuild changes identity; source rollback may reuse an old one.
Totals describe the index generation. Hydration gets signed records from the
same served snapshot, rechecks type and exact identifier/infohash binding,
and drops stale hits without refill. Index/record corruption is a hard 500.
Nothing unsigned can change RecordJson or any download target.

`library.context` is separate unsigned JSON, one identifier-keyed row per
returned record. It carries strong/weak tier (absolute rank before drops),
metadata state, first three creators capped at 128 UTF-8 bytes each, nullable
year, language codes and normalized matched term/field context. No description
snippet or raw subject/date/language text is returned. Creators and terms must
be rendered as text. The explanation helper guards forward-only postings
seeks, including terms whose first document follows the current hit.

Year syntax is Y/LO-HI/LO-/-HI, inclusive 1..9999. Whitespace around the full
value is trimmed; decimal leading zeros are accepted; signs and malformed or
reversed ranges are rejected. Language accepts up to 32 input items before
deduplication, trims/case-normalizes ASCII codes and retains deduplicated order.
No alias resolution here. Filter echoes always have type (null/string, empty
for unclassified), year (null or inclusive {min,max}) and languages (array).

Library counts and tier totals are fully filtered, unlike title-mode counts.
Filtering can change whether sparse blending activates, so counts from one
filter state cannot promise another destination total. .8 must keep every
hall/All navigable without inventing missing counts or treating the selected
hall total as All. .9 owns self-excluding facet semantics and alias expansion;
.11 verifies generation churn, conservative lag availability and serving load.

## ADR-008: opt-in self-excluding library facets and normalization v2

Accepted in `add-library-facets` under campaign Decisions 11–13. The frozen
blended ranking policy is unchanged. A requested language/year dimension clears
only its own filter and describes that base's blended membership, with its own
strong/weak totals and scope. These are counts in that base, not promises of a
post-click total: adding a filter can turn on the weaker tier. Multi-code language
counts overlap; unknown means no normalized value. Unrequested facets are absent.

Collection uses live Tantivy fast fields without scores, separately for strict
and disjoint weak membership. Each pass has a shared atomic document allowance
across search threads; over-limit makes that dimension null, never approximate
or zero. At most two bases and four passes share the existing admission permit.
The runtime `--library-facet-max-docs` default is exactly 1,000,000 per tier;
zero permits only empty tiers. It is provisional, not a host-fit determination.
Unfiltered-base parity is checked against ranking at runtime; filtered bases
also have independent offline oracle and ranking-parity tests. Unexpected errors
and parity failures remain errors rather than disappearing as unavailable counts.

Normalization v2 derives the complete two-letter language set using the pinned
iso-codes source and its exact/semicolon/parenthetical aliases. Unknowns remain
unknown; query language codes remain exact canonical codes. Data and upstream
notices retain LGPL-2.1-or-later attribution inside the MIT-code crate, whose
package uses a mixed-content LICENSE file. Source rows remain unchanged. A
normalization mismatch withdraws a generation and requires a full local rebuild;
rollback to a binary with an older normalization likewise requires rebuilding.
There is no live migration or production placement decision here. Internal
unmapped diagnostics cap retained keys and displayed entries, and neither raw
labels nor their summaries enter HTTP or logs. See the change's verification,
package verification, local measurement and `.10` handoff for evidence and limits.

## Campaign indexer-2h4 release status

Local functional and bounded paced HTTP evidence does not establish production
capacity or feed coverage. Production remains NO-GO pending indexer-26s and
indexer-mzg; campaign closure grants no deployment or enablement approval. See
[release evidence and limitations](docs/spikes/library-release/finding.md) and
[current operation](docs/library-search.md#operation-and-verification).
