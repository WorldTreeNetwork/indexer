# add-mesh-core

> **ACTIVE BUILD**

## Why
Clients share index bandwidth with each other (campaign `indexer-7kz`): a
browser (WebRTC) or native (QUIC) peer that holds some chunks serves them to
other peers, so the HTTP server carries less. The protocol logic — which
chunks a peer has, which peer to ask, verifying what arrives, counting bytes
each way — must be identical in the browser and natively, and must not care
which transport carries it. The index is ~19.5 GB in ~75,000 chunks (FACT 4),
so a browser is always a sparse peer, and successive manifests share most
chunks (DECISION 1), so peers on different manifest versions must still trade.

## What
- New crate `crates/mesh-core` (package `mesh-core`, lib `mesh_core`), a
  sans-IO state machine over `index-format`. No threads, timers, sockets or
  randomness: the embedder passes time (ms), entropy (a 32-byte seed),
  inbound messages, and drains outbound messages and events.
- Wire protocol v1: eleven message types, one mesh message per transport
  message; each side declares the largest message it accepts (16 KiB to
  1 MiB) and senders stay under the peer's limit (16 KiB before its Hello).
  Tolerates loss, duplication and reordering. Chunks travel as 1 KiB-aligned
  fragments and are verified whole against the manifest (length, BEP 52 root,
  SHA-1) before they are stored. Mesh-transport frames messages (one data
  channel message, or a u32 length prefix on QUIC).
- Availability keyed by segment digest (SHA-256 of a segment's chunk roots),
  versioned per digest, exchanged as snapshots (bitmap pages or index lists),
  deltas from a base version and periodic summaries that trigger resync, so
  views converge after loss and a full 75k-chunk map is ~9 KB while a sparse
  peer's is tiny; segments shared across manifest versions are
  traded by peers on different versions. The local store is keyed by chunk id.
- Request scheduling (urgent then rarest-first background, per-peer and total
  in-flight caps, timeouts, re-request, "unavailable" fallback signal for the
  HTTP seed of last resort) and up/down byte accounting per session.
- Manifest exchange (fetch a newer signed manifest from a peer; the embedder's
  trusted key verifies it).
- The same test suite runs natively and on `wasm32-unknown-unknown`
  (wasm-bindgen-test in Node).
- Capability `mesh-core` (ADDED).

## Impact
- Capabilities: ADDED `mesh-core`
- ADRs: will amend ARCHITECTURE.md (ADR in `design.md`: mesh core protocol)

## User journey & surfaces
No new UI because the outcome is a library crate. It reaches people through
`mesh-transport` (`indexer-7kz.9`), which carries these messages over WebRTC
data channels in the browser and QUIC natively and falls back to the HTTP
server when the core reports a chunk unavailable. The developer surface is
`cargo test -p mesh-core` and `crates/mesh-core/scripts/test-wasm.sh`.

## Out of scope
- Transports, signalling, NAT traversal, peer discovery (mesh-transport,
  `indexer-7kz.9`).
- HTTP fallback fetching (embedder; the core only signals `Unavailable`).
- Identities, accounts, reputation that outlives a session (campaign non-goal).
- Persisting accounting (embedder's storage choice).
- Changes to `index-format` (landed; none needed).
