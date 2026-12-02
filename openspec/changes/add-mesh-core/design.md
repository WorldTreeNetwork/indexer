# Design: add-mesh-core

## ADR: mesh core protocol (proposed ADR-002, folds into ARCHITECTURE.md)

**Context.** Browser peers (WebRTC data channels) and native peers (QUIC)
share index chunks. The index (`add-index-format`, landed fecf61f) is ~19.5 GB
in ~75,000 chunks of 256 KiB (FACT 4, 8), addressed by BEP 52 root, listed by
signed manifests; successive manifests share most chunks and keep segment
seqs (DECISION 1). A browser never holds the whole index. The HTTP server is
the seed of last resort (mesh-transport). Accounts/auth are a non-goal.

**Decision.**

1. **Sans-IO core.** `mesh-core` is a state machine with no threads, timers,
   sockets, randomness or async. The embedder passes monotonic time
   (`now: u64` ms) into every call that needs it, a 32-byte entropy seed at
   construction, and inbound message bytes; it drains outbound messages
   (`poll_transmit`) and events (`poll_event`) and sleeps until
   `poll_timeout`. One code path runs natively and on `wasm32-unknown-unknown`.
2. **Message transport contract.** One mesh message = one transport message.
   The transport must deliver each message whole and unmodified or not at all
   (WebRTC data channel messages and length-delimited QUIC stream frames both
   do). The core tolerates **loss, duplication and reordering** of messages:
   no message depends on an earlier one (Hello is optional-first; before a
   Hello the session uses the defaults), downloads are reassembled by offset,
   and lost requests or fragments end in a timeout and a re-request. A
   reliable channel (ordered or not) is recommended; it is not assumed.
3. **Bounded messages.** Every message is at most the session's
   `max_message`: 16 KiB by default and as the floor (safe on every browser's
   data channels), raised by Hello negotiation to `min(local, remote)`, never
   above 1 MiB. A 256 KiB chunk travels as `Data` fragments, each at most
   `max_message`; the chunk is verified **whole** against the manifest
   (exact length, BEP 52 root, SHA-1) before it is stored or announced.
4. **Store keyed by chunk id; have-maps keyed by segment.** The embedder's
   store is any `index_format::{ChunkSource + ChunkSink}`; what the local peer
   holds is a set of chunk ids, so moving to a new manifest keeps every chunk.
   On the wire, have-maps are per **segment digest** = SHA-256 of
   `"mesh-core/segment/v1\0"` ‖ the segment's chunk roots in order. A segment
   is carried as a bitmap (paged under `max_message`) or an index list,
   whichever is smaller. A full 75k-chunk have-map is ~9.4 KB of bitmap plus
   ~1 KB of digests; a browser holding 40 chunks sends a few hundred bytes.
   Requests name a **chunk root**, never a manifest position.
5. **Version interop.** Peers on different manifests trade every segment whose
   digest both know; unchanged segments keep their digest across manifests.
   A have-map for an unknown digest is ignored. Hello advertises the sender's
   newest manifest (id, sequence); the embedder decides whether to fetch it
   (`ManifestRequest`), verifies it with its trusted key, and adds it.
6. **Session-scoped accounting.** Per session: bytes up, bytes down, verified
   bytes down, wasted bytes (corrupt, duplicate, unrequested). Totals for the
   life of the `Mesh` value. Nothing persists and no identity exists beyond a
   session id the core assigns; an embedder may persist the numbers if it
   chooses.

**Consequences.** Mesh-transport is a thin adapter: one channel or stream per
session, message boundaries preserved. Verifying whole chunks means a corrupt
fragment wastes at most one chunk per strike, and the sender is identified
exactly (one chunk comes from one session). Larger negotiated messages help
QUIC throughput without hurting browsers. Peers holding only a segment shared
by two manifest versions serve both.

**Rejected.** (a) Per-16 KiB-block merkle proofs: finer blame but proof
messages and state for little gain at 256 KiB. (b) Have-maps as chunk-id
lists: 32 B per chunk, 2.4 MB for a full peer. (c) Manifest-position bitmaps:
break across manifest versions. (d) Requiring an ordered reliable stream:
not every WebRTC configuration gives one, and nothing needs it. (e) A
`rand`/`getrandom` dependency or internal clock: breaks determinism and
wasm portability. (f) Async traits for storage: forces an executor into the
core; an async store is the embedder's write-behind cache.

## Wire format v1

Varints are unsigned LEB128, shortest form only, at most 64 bits; `h32` is 32
raw bytes. Every message is `type u8 · body`. The decoder rejects trailing
bytes, overlong varints, and lengths beyond the message. A message longer than
the session's current `max_message` is a protocol error. Types `0x40..=0xff`
are reserved for extensions and **ignored**; any other unknown type is a
protocol error.

| Type | Name | Body |
|---|---|---|
| 0x01 | Hello | `"IXMS"` · version u8 = 1 · `max_message` v (16384..=1048576) · nonce `[u8;8]` · flag u8 [· manifest id h32 · sequence v] |
| 0x02 | HaveBitmap | digest h32 · nchunks v · start v (multiple of 8, < nchunks) · bitmap bytes (rest, ≥ 1 byte; bits beyond nchunks are 0); bit `i` of byte `k` (LSB first) = chunk `start + 8k + i` |
| 0x03 | Have | digest h32 · v n (≥ 1) · first index v · deltas v ×(n−1) (each ≥ 1) |
| 0x04 | DontHave | same body as Have |
| 0x05 | Request | req v · root h32 |
| 0x06 | Cancel | req v |
| 0x07 | Data | req v · offset v · total v · bytes (rest, ≥ 1) |
| 0x08 | Reject | req v · reason u8 (1 = not held, 2 = busy, 3 = unknown chunk, 4 = manifest not held) |
| 0x09 | ManifestRequest | req v · id h32 |
| 0x0A | ManifestData | req v · offset v · total v · bytes (rest, ≥ 1) |

- HaveBitmap replaces the remote bits `[start, start + 8·len)`; Have sets and
  DontHave clears the listed indices. `nchunks` must equal the segment's
  chunk count when the digest is known (else protocol error); indices must be
  `< nchunks`. Unknown digest: ignored.
- `req` ids are chosen by the requester, unique per session among its open
  requests; chunk and manifest requests share the id space.
- Data for a chunk: `total` = the manifest's `chunk_size`; fragments may
  arrive in any order and repeat; `offset + len ≤ total`. A fragment for an
  unknown or closed `req` is counted as wasted and ignored. Overlapping
  fragments must carry identical bytes, else the download fails as corrupt.
- Data and ManifestData payloads are at most `max_message − 32` bytes
  (header budget: 1 + 10 + 10 + 10 ≤ 31). Sender fragments are contiguous and
  ascending; receivers do not rely on that.
- Manifest data: `total` ≤ `max_manifest_bytes` (default 64 MiB) else the
  request fails; reassembled bytes go to the embedder unverified, as
  `ManifestReceived`.

## Public API

```rust
Mesh::<S: ChunkSource + ChunkSink>::new(cfg: MeshConfig, store: S, seed: [u8; 32])
mesh.add_manifest(&SignedManifest, &VerifyingKey) -> Result<ManifestId>  // verifies, indexes digests
mesh.remove_manifest(&ManifestId)
mesh.mark_have(roots)              // chunks already in the store at start-up
mesh.evict(root)                   // embedder dropped a chunk; announces DontHave
mesh.insert_chunk(bytes, now) -> Result<ChunkId>   // e.g. fetched over HTTP; verified, stored, announced
mesh.want(root, Priority::{Urgent, Background}, now); mesh.unwant(root)
mesh.open_session(now) -> SessionId;  mesh.close_session(sid, now)
mesh.handle_message(sid, &[u8], now)   // protocol error -> session closed, SessionClosed event
mesh.poll_transmit(now) -> Option<Transmit { session, bytes }>   // call until None
mesh.handle_timeout(now);  mesh.poll_timeout() -> Option<u64>
mesh.poll_event() -> Option<Event>
mesh.request_manifest(sid, id, now)
mesh.session_stats(sid) -> Option<SessionStats>;  mesh.totals() -> SessionStats
mesh.store() / store_mut()
```

Events: `ChunkStored { root, from }`, `ChunkCorrupt { session, root }`,
`Unavailable { root }`, `PeerHello { session, manifest: Option<(id, sequence)> }`,
`ManifestReceived { session, id, bytes }`, `ManifestFailed { session, id }`,
`SessionClosed { session, reason }`.

Embedder loop: on transport open → `open_session`; on message →
`handle_message`; on close → `close_session`; after any call →
drain `poll_transmit` into the transport while it accepts, drain
`poll_event`; arm a timer for `poll_timeout` and call `handle_timeout` when
it fires. `poll_transmit` builds Data fragments lazily, so not calling it is
backpressure: nothing piles up inside the core beyond the per-session
control-message queue (bounded, see below).

## Policies (defaults in `MeshConfig`)

- **Scheduling.** Wanted chunks not held and not in flight are assigned in
  this order: Urgent before Background; within Background, rarest first
  (fewest sessions advertising it); ties broken by the seeded PRNG. A chunk
  goes to a session that advertises it, is not banned, has fewer than
  `per_session_inflight` (4) chunk requests open, and has not rejected or
  timed out on that chunk in the last `retry_backoff_ms` (5000). Among those,
  highest smoothed throughput (EWMA of verified bytes/ms; new sessions start
  optimistic) wins; ties by PRNG. Total in-flight chunk downloads ≤
  `total_inflight` (16). One chunk is requested from one session at a time.
- **Timeouts.** A chunk request with no new fragment for `request_timeout_ms`
  (10000) is cancelled (Cancel sent), the session gets a timeout strike, and
  the chunk is rescheduled. Manifest requests use the same timeout.
- **Unavailable.** An Urgent want with no eligible holder for
  `unavailable_after_ms` (2000) since it was wanted or last failed raises
  `Unavailable { root }` once per episode. The embedder fetches it elsewhere
  (HTTP seed) and calls `insert_chunk`.
- **Corruption.** A reassembled chunk that fails `verify_chunk` is dropped,
  raises `ChunkCorrupt`, adds a corrupt strike, and is rescheduled elsewhere.
  At `max_corrupt` (2) strikes the session is banned: no more requests to it,
  `SessionClosed { reason: Misbehaving }`, and the embedder closes the
  transport.
- **Uploads.** A Request for a chunk the local store holds and a known
  manifest lists is queued; at most `max_uploads` (4) chunks are being
  fragmented at once; per-session queue ≤ `upload_queue` (16), beyond which
  the answer is `Reject busy`. Next upload: the queued session with the
  highest `(verified_down_from + C) / (up_to + C)` (C = one chunk), ties
  round-robin. Optional `upload_rate` (bytes/s, token bucket driven by `now`);
  when empty, `poll_transmit` holds Data and `poll_timeout` reports the
  refill time. A store miss answers `Reject not held` and sends DontHave.
- **Memory bounds.** Download buffers ≤ `total_inflight × chunk_size`
  (4 MiB default); upload buffers ≤ `max_uploads × chunk_size` (1 MiB);
  per-session control queue ≤ 64 messages (have updates coalesce; overflow
  closes the session as too slow); remote have-maps ≤ one bit per chunk of
  known segments per session (~9.4 KB for a full map); manifest reassembly ≤
  `max_manifest_bytes`.
- **Announcing.** On `open_session`: Hello, then the local have-map for every
  segment of known manifests where the peer could use it (all known segments
  with at least one held chunk), each as the smaller of bitmap pages or Have.
  New chunks: Have to every session, coalesced per `poll_transmit` round.

## Determinism

Given the same seed, configuration, manifests, store contents and sequence of
calls with the same `now` values and bytes, the core emits the same messages
and events. Tests rely on this.

## Testing on wasm32

Tests are written once with an attribute macro that becomes `#[test]`
natively and `#[wasm_bindgen_test]` on `wasm32`. `scripts/test-wasm.sh` runs
`cargo test -p mesh-core --target wasm32-unknown-unknown` with
`wasm-bindgen-test-runner` (wasm-bindgen-cli matching the locked
`wasm-bindgen` version) in Node.

## Unverified hypotheses

None. The wasm test runner is checked by running it, in this change.
