# Design: add-mesh-core

Amended 2026-12-01 after advise round 1 (`reviews/2026-12-01-advise.md`,
R1–R7 and notes). Tags `[R#]` mark the answers.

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
   construction, and inbound message bytes; it pulls outbound messages per
   session, pulls events, and calls `handle_timeout` at `poll_timeout`. One
   code path runs natively and on `wasm32-unknown-unknown`.
2. **Message transport contract.** One mesh message = one transport message.
   The transport delivers each message whole and unmodified, or not at all.
   The core tolerates **loss, duplication and reordering** of messages: every
   protocol rule below is stated for arbitrary delivery order, and progress
   needs only eventual delivery of some retried messages.
3. **Bounded messages, directional limits** `[R1]`. Each side fixes, at
   `open_session`, the largest message it will accept (`max_recv` = min of its
   config and the transport's capacity, at least 16 KiB, at most 1 MiB) and
   never changes it. A side sends at most the **peer's** declared `max_recv`,
   or 16 KiB until it has seen the peer's Hello. So no delivery order can make
   a conforming sender exceed what the receiver accepts.
4. **Store keyed by chunk id; have-maps keyed by segment, versioned** `[R2]`.
   The embedder's store is any `index_format::{ChunkSource + ChunkSink}`; the
   local holding is a set of chunk ids, so moving to a new manifest keeps every
   chunk. On the wire, availability is per **segment digest** = SHA-256 of
   `"mesh-core/segment/v1\0"` ‖ the segment's chunk roots in order, with a
   per-digest **version** that increases on every local change. Peers converge
   by versioned snapshots, versioned deltas that apply only in sequence, and
   periodic summaries that trigger a resync when a receiver is behind.
5. **Version interop.** Peers on different manifests trade every segment whose
   digest both know; unchanged segments keep their digest. Requests name a
   chunk root. A receiver remembers (bounded) digests it did not know and asks
   for them after it adds a manifest that defines them.
6. **Session-scoped accounting.** Counters live for a session, totals for the
   `Mesh` value; nothing persists; the only identity is the session id the
   core assigns.

**Consequences.** Mesh-transport is a thin adapter (framing rules below).
Verifying whole chunks means a corrupt sender is identified exactly (one chunk
comes from one request to one session). A sparse browser's availability costs
a few hundred bytes; a full peer's ~10 KB; periodic summaries cost ~40 B per
held segment.

**Rejected.** (a) Per-block merkle proofs: finer blame, more state, little gain
at 256 KiB. (b) Chunk-id lists as have-maps: 2.4 MB for a full peer.
(c) Manifest-position bitmaps: break across versions. (d) Requiring an ordered
reliable stream: not every WebRTC configuration gives one. (e) A `rand` or
clock dependency: breaks determinism and wasm portability. (f) Async storage
traits: forces an executor into the core. (g) Unversioned have deltas: a
delayed or lost message leaves availability permanently wrong (round-1 R2).

## Framing and transport obligations `[R6]`

The core produces and consumes whole messages; **mesh-transport owns
framing**:

- **WebRTC data channel:** one channel message = one mesh message. The
  embedder passes the channel's negotiated `maxMessageSize` (SDP) as the
  session's transport capacity.
- **QUIC:** messages on one stream (or datagrams) framed as `u32 big-endian
  length · message`. The receiver checks the length against its `max_recv`
  before buffering and closes the session if it is larger. Transport capacity
  = `max_recv` chosen by the embedder.
- A transport whose capacity is below 16 KiB cannot carry the protocol;
  `open_session` refuses it.

**Backpressure.** Output is pulled **per session**:
`poll_transmit(sid, now) -> Option<Vec<u8>>`. The embedder calls it only when
that session's transport can accept one message of up to the session's send
limit, and `sessions_with_output()` lists sessions with something to send.
A blocked session never holds back another. A message once returned is
considered sent; if the transport then fails to take it, the embedder closes
the session (`close_session`), because a transport that drops polled messages
is treated like loss and recovers through timeouts. Data fragments are built
lazily at poll time, so an unpolled session holds no extra upload bytes.

## Wire format v1

Varints are unsigned LEB128, shortest form only, at most 64 bits; `h32` is 32
raw bytes; index lists are `v n · first v · deltas v×(n−1)` with deltas ≥ 1.
Every message is `type u8 · body`. The decoder rejects trailing bytes,
overlong varints and lengths beyond the message. A message longer than the
receiver's `max_recv` is a protocol error. Types `0x40..=0xff` are reserved
for extensions and ignored; any other unknown type is a protocol error.

| Type | Name | Body |
|---|---|---|
| 0x01 | Hello | `"IXMS"` · version u8 = 1 · `max_recv` v · nonce `[u8;8]` · seen u8 (0/1) · flag u8 [· manifest id h32 · sequence v] |
| 0x02 | HaveSummary | v n (≥ 1) × (digest h32 · version v) |
| 0x03 | HaveSnapshot | digest h32 · version v · nchunks v · encoding u8 · body: encoding 0 = start v (multiple of 8) · bitmap bytes (rest, ≥ 1); encoding 1 = index list (whole snapshot in one message) |
| 0x04 | HaveDelta | digest h32 · base v · version v (> base) · set index list (n may be 0) · clear index list (n may be 0) |
| 0x05 | HaveSync | digest h32 |
| 0x06 | Request | req v · root h32 |
| 0x07 | Cancel | req v |
| 0x08 | Data | req v · offset v · total v · bytes (rest, ≥ 1) |
| 0x09 | Reject | req v · reason u8 (1 not held, 2 busy, 3 unknown chunk, 4 manifest not held) |
| 0x0A | ManifestRequest | req v · id h32 |
| 0x0B | ManifestData | req v · offset v · total v · bytes (rest, ≥ 1) |

Data and ManifestData payloads are at most `send_limit − 32` bytes. Fragment
`offset` is a multiple of 1024 and every fragment but the one ending at
`total` has a length that is a multiple of 1024 `[R5]`; a violation is a
protocol error. A chunk is therefore covered by `total / 1024` units, tracked
as a bitmap.

## Session handshake `[R1]`

- `open_session(now, transport_capacity)` fixes `max_recv` and the local nonce
  (from the PRNG). It queues a Hello with `seen = 0`.
- Until a Hello from the peer arrives, the send limit is 16 KiB and the peer's
  manifest is unknown; every other message is valid before Hello.
- On the peer's first Hello: record its `max_recv` (≥ 16 KiB, else protocol
  error), nonce and manifest; send limit becomes the peer's `max_recv`.
  Version ≠ 1 closes the session (`Unsupported`). A nonce equal to ours closes
  it (`SelfConnection`).
- Later Hellos: `max_recv`, version and nonce must equal the first, else
  protocol error; a manifest with higher sequence replaces the advertised one
  (and raises `PeerHello` again); others are ignored. Duplicates are harmless.
- **Retry:** while we have not seen a Hello from the peer with `seen = 1`, we
  resend Hello every `hello_retry_ms` (2000). Our Hellos carry `seen = 1` once
  we hold the peer's Hello. Both sides stop resending once each has seen the
  other's `seen = 1`. Trace test: A's Hello is lost, B's arrives, B sends
  Data at 16 KiB, A's resent Hello arrives later; no message ever exceeds the
  receiver's bound.

## Availability `[R2]`

Local: for every known segment digest, `version` (starts at 0; +1 on each
change to our held bits in that segment, i.e. store, evict, or the segment
newly becoming known through `add_manifest`), and the held bitmap derived
from the held chunk-id set.

Remote, per session and known digest: `version`, bitmap, and at most one
snapshot under assembly (version, partial bitmap, byte-coverage bitmap).

- **Summary.** Each session receives our HaveSummary for every digest with
  version > 0: right after Hello, whenever a digest's version changes from 0
  or a manifest is added, and every `have_refresh_ms` (15000). Paged to fit
  the send limit. A receiver that sees a known digest with announced version
  greater than its recorded version, and no snapshot assembly or sync for it
  within `have_sync_backoff_ms` (5000), sends HaveSync. An unknown digest is
  remembered (≤ 256 per session, oldest dropped).
- **Snapshot.** Answer to HaveSync (also sent unprompted for small segments
  after Hello): our current version and bits, as one index-list message when
  that fits and is smaller, else bitmap pages streamed lazily from current
  state. Each page carries the snapshot version; pages of a version are
  assembled by byte coverage; overlapping pages must agree (else protocol
  error); a page with a newer version discards an older assembly; a page with
  a version ≤ the recorded version is ignored. Complete coverage replaces the
  remote bitmap and version.
- **Delta.** Per session and digest we keep what we last announced
  (`announced_version`, announced bitmap). At poll time, when our version is
  newer, we send one HaveDelta from `base = announced_version` to our current
  version carrying the set/clear difference, and advance the announced state;
  several local changes coalesce into one delta. When the difference does not
  fit one message, we stream a snapshot instead. A receiver applies a delta
  only when its recorded version equals `base`; a delta with `version` ≤ the
  recorded version is stale and ignored; any other mismatch is a gap: ignore
  it and send HaveSync (subject to backoff). Because announced state advances
  on send, a lost delta is repaired by the next summary → HaveSync.
- **Manifest adoption.** After `add_manifest`, digests remembered as unknown
  from any session get a HaveSync to that session, and our summary goes to
  all sessions. A session that already sent a summary for the new digest is
  therefore resynced without waiting for the refresh.
- `nchunks` must equal the known segment's chunk count and indices must be
  below it, else protocol error.
- **Convergence:** if the holder's state stops changing and messages are
  eventually delivered, every receiver reaches the holder's latest version
  within `have_refresh_ms + have_sync_backoff_ms + a round trip` of the last
  change. Tests: lost initial snapshot; old snapshot arriving after a delta;
  reversed delta order around an eviction; M1→M2 adoption on an open session.

## Requests `[R3]`

- Request ids (`req`) are allocated by the requester from a per-session
  counter starting at 1, **never reused** in the session; chunk and manifest
  requests share it. At `u64::MAX` the session closes (`Exhausted`).
- Requester: a Data/ManifestData/Reject for an id that is not open, or of the
  other kind, counts as wasted bytes and is ignored — never a strike.
- Server: keeps per session the highest request id seen and a 1024-id
  sliding window of ids already seen (anti-replay). A Request or
  ManifestRequest whose id is in the window or below it is ignored
  (duplicates, delayed copies, a Request arriving after its Cancel). A Cancel
  for an id in the window ends that upload if active or queued; a Cancel for
  an id not yet seen marks the id seen, so a later Request is ignored. This
  bounds bookkeeping to 128 bytes per session.
- Reassembly is bound to the request: kind, expected root (or manifest id),
  and total (chunk: the manifest's `chunk_size`; manifest: fixed by the first
  fragment). A fragment with a different total fails the request as corrupt.
- A request ends exactly once, by: verified completion, failed verification,
  Reject, timeout, cancellation (unwant, insert, manifest removal), or
  session close. Ending frees its buffers; later fragments are wasted.

## Scheduling and liveness `[R4]`

- Wanted chunks not held and not in flight are assigned Urgent before
  Background; Background rarest first; ties by the seeded PRNG. Eligible
  session: advertises the chunk, not banned, fewer than `per_session_inflight`
  (4) open chunk requests, and not excluded for this chunk (below). Highest
  smoothed throughput wins (EWMA of verified bytes/ms; zero elapsed time
  counts as 1 ms; new sessions start at the median of known sessions, or a
  fixed optimistic value); ties by PRNG. In-flight chunk downloads are
  limited by `download_budget` bytes (8 MiB): at most
  `max(1, download_budget / chunk_size)` at once.
- **Request timeouts.** A request fails when no fragment adds **new** coverage
  for `progress_timeout_ms` (5000), or `request_lifetime_ms` (20000) after it
  was sent, whichever comes first. Duplicate bytes are not progress. On
  failure: Cancel sent, timeout strike, the session is excluded for that
  chunk for `retry_backoff_ms` (5000), chunk rescheduled.
- **Urgent fallback.** An Urgent want starts an episode at `want`. The core
  raises `Unavailable { root }` once per episode when either (a) no eligible
  session for `unavailable_after_ms` (2000) or (b) the chunk is still not
  stored `urgent_budget_ms` (8000) after the episode began, whichever first,
  regardless of advertisement churn or trickling progress. After that it keeps
  trying peers until the chunk is stored or unwanted. A new episode starts
  only with a new `want` call after `Unavailable` or `unwant`.
- **Insert races.** `insert_chunk` (e.g. after an HTTP fetch) verifies, stores
  and announces the chunk, then ends every open request for that root with
  Cancel; late fragments are wasted, never strikes.
- **Corruption.** A chunk failing `verify_chunk`, a fragment overlapping
  received bytes with different content, or a changed total: the request ends
  as corrupt, `ChunkCorrupt` is raised, the session gets a corrupt strike and
  is excluded for that chunk for the rest of the want. At `max_corrupt` (2)
  corrupt strikes the session is banned for its lifetime (no requests to it,
  `SessionClosed { reason: Misbehaving }`). No identity survives the session.
- **Uploads.** A Request for a held chunk that a known manifest lists is
  queued (per session ≤ `upload_queue` (16), else `Reject busy`); a held miss
  in the store answers `Reject not held` and the chunk is dropped from the
  held set (version bump, delta). Concurrent chunk uploads are limited by
  `upload_budget` bytes (4 MiB) at `chunk_size` each. Next upload: any
  session waiting longer than `upload_aging_ms` (3000) first (oldest first),
  else highest `(verified_down_from + C) / (up_to + C)` with C = that chunk's
  size, ties round-robin by session id. Optional `upload_rate` bytes/s token
  bucket; when empty, Data waits and `poll_timeout` reports the refill.

## Manifest exchange `[R7]`

- `add_manifest(&SignedManifest, &VerifyingKey)` verifies with the trusted
  key, keeps the signed bytes (shared) to serve, and indexes its segments.
  `remove_manifest(id)` stops serving it, drops digests no other manifest
  uses (their remote state and version), and cancels requests for chunks no
  remaining manifest lists.
- `request_manifest(sid, id, now)`: at most `manifest_inflight` (1) manifest
  downloads at a time overall, and none while an undrained
  `ManifestReceived` exists; otherwise `Err(Busy)`. `total` is fixed by the
  first fragment and must be ≤ `max_manifest_bytes` (64 MiB); overlaps must
  agree. On completion the core checks `SHA-256(bytes) == id` (the requested
  id); a mismatch is `ManifestFailed { reason: WrongId }` and a corrupt strike.
  Success raises `ManifestReceived { session, id, bytes }`; the embedder then
  calls `add_manifest` (signature, trusted key) and decides freshness
  (`is_newer_than`). Timeouts as for chunks; `ManifestFailed { reason }`
  ends it; retry is the embedder's call.
- Serving: a ManifestRequest for a registered id is served from the shared
  bytes, at most `manifest_uploads` (1) at a time overall (else
  `Reject busy`); unknown id → `Reject manifest not held`.

## Resource budget `[R5]`

Core-owned memory, all limits checked before allocation, overflow behaviour
in brackets:

| Item | Bound |
|---|---|
| Sessions | `max_sessions` (64) [`open_session` errors] |
| Chunk downloads | `download_budget` (8 MiB) + coverage `chunk_size/8192` B each |
| Chunk uploads | `upload_budget` (4 MiB), bytes shared with the store's `Arc` |
| Manifest download | `manifest_inflight × max_manifest_bytes` (64 MiB) + coverage `max/8192` B; held until the event is drained |
| Manifest upload | shared `Arc` of registered bytes; 1 at a time |
| Per-session control output | `control_budget` (64 KiB) of queued Cancel/Reject/Summary bytes [session closed `TooSlow`]; deltas and snapshots are generated from state at poll time, not queued |
| Per-session request bookkeeping | open requests ≤ per-session caps; anti-replay window 128 B; upload queue ≤ 16 entries |
| Per-session availability | per known digest: bitmap `nchunks/8` B + at most one assembly (`nchunks/8 + nchunks/64` B); unknown digests ≤ 256 × 32 B |
| Events | `max_events` (1024) [oldest informational events dropped and counted in `totals().events_dropped`; `ManifestReceived` is never dropped] |

Total ≈ `download_budget + manifest_inflight·max_manifest_bytes +
max_sessions·(control_budget + 2.2·H + 9 KB)` where H = bytes of one full
have-bitmap over known segments (~9.4 KB at 75k chunks): about 8 + 64 + 64 ×
0.09 ≈ 78 MiB with every default at its maximum, independent of chunk size.
The store, the manifest registry and the embedder's transport buffers are the
embedder's. Removing a manifest frees what only it used. Message-flood CPU
and session admission beyond `max_sessions` are the embedder's to limit.

## Accounting `[R6]`

Per session, payload bytes only (headers are in `wire_up` / `wire_down`):

- `up`: Data payload bytes handed to the embedder by `poll_transmit`.
- `down`: Data payload bytes received for an open chunk request.
- `verified_down`: `chunk_size`, added once when a chunk from this session
  verifies and is stored.
- `wasted`: payload bytes that were duplicate, for no open request, of the
  wrong kind, or part of a chunk that failed.
- `chunks_up`, `chunks_down`, `corrupt`, `timeouts`.

Totals add these over all sessions ever opened. Under loss, `A.up(B) ≥
B.down(A)`; with lossless, duplicate-free delivery they are equal. Manifest
bytes are counted in the same fields with `manifest_` prefixes.

## Public API

```rust
Mesh::<S: ChunkSource + ChunkSink>::new(cfg: MeshConfig, store: S, seed: [u8; 32])
mesh.add_manifest(&SignedManifest, &VerifyingKey) -> Result<ManifestId>
mesh.remove_manifest(&ManifestId, now)
mesh.mark_have(roots, now)        // trusted: chunks the embedder already verified into the store
mesh.evict(root, now)             // embedder dropped a chunk
mesh.insert_chunk(bytes, now) -> Result<ChunkId>   // verified, stored, announced
mesh.want(root, Priority::{Urgent, Background}, now);  mesh.unwant(root, now)
mesh.open_session(now, transport_capacity) -> Result<SessionId>
mesh.close_session(sid, now)
mesh.handle_message(sid, &[u8], now)    // protocol error -> session closed + SessionClosed
mesh.sessions_with_output() -> Vec<SessionId>
mesh.poll_transmit(sid, now) -> Option<Vec<u8>>
mesh.handle_timeout(now);  mesh.poll_timeout() -> Option<u64>
mesh.poll_event() -> Option<Event>
mesh.request_manifest(sid, id, now) -> Result<()>
mesh.session_stats(sid) -> Option<Stats>;  mesh.totals() -> Stats
mesh.store()  // read-only; writes go through mark_have/insert_chunk/evict
```

Events: `ChunkStored { root, from: Option<SessionId> }`,
`ChunkCorrupt { session, root }`, `StoreFailed { root }`,
`Unavailable { root }`, `PeerHello { session, manifest: Option<(id, sequence)> }`,
`ManifestReceived { session, id, bytes }`,
`ManifestFailed { session, id, reason }`, `SessionClosed { session, reason }`.

Preconditions: `mark_have` trusts the embedder (the upstream `MemStore` does
not verify inserts). A store write error raises `StoreFailed` and neither
`ChunkStored` nor an announcement. A browser write-behind cache must make
inserted chunks synchronously readable while they are advertised.

## Determinism

All iteration that affects output uses ordered maps (`BTreeMap`) or session
id order; the PRNG (SplitMix64 from the seed) is consumed only in the
documented tie-breaks and nonce. Arithmetic on time and counters saturates;
`u64 → usize` conversions are checked. Same seed, configuration, inputs and
times → same messages and events. A replay test hashes the full trace of a
scripted two-peer sync and compares it to a pinned digest, so native and wasm
runs must produce identical traces, not only the same test count.

## Testing on wasm32

Tests are written once with attributes that select `#[test]` natively and
`#[wasm_bindgen_test]` on `wasm32`. `scripts/test-wasm.sh` runs
`cargo test -p mesh-core --target wasm32-unknown-unknown` with
`wasm-bindgen-test-runner` (wasm-bindgen-cli 0.2.130, matching the locked
`wasm-bindgen`) in Node.

## Unverified hypotheses

None. The wasm test runner is checked by running it, in this change.
