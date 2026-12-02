# Design: add-mesh-core

Amended 2026-12-01 after advise rounds 1–3 (`reviews/2026-12-01-advise*.md`).
Tags `[R#]` / `[A#]` / `[B#]` mark the answers.

## Delivery model (DECISION 4, `steer.md`)

Rounds 1–3 designed the core to tolerate loss, duplication and reordering.
Round 3 found a third defect rooted in loss (B1), which triggered the
DECISION 3 tripwire. The contract now **requires reliable, ordered,
whole-message delivery per session**.

**Removed.** The machinery that existed only for loss is gone:

- Hello retry and the acknowledgement flags.
- Availability versions, summaries, resync with backoff, and base checks.
- The anti-replay window.

**Kept.** The rules in those sections that were not about loss stay:

- Immutable Hello parameters and the self-connection check.
- Availability identity and validation.
- Request-kind and root binding.
- Terminal cleanup.

**Faults that remain.** A peer can still be slow or silent, a peer can lie,
and a transport can die. Timeouts, whole-chunk verification, strikes and the
urgent HTTP fallback cover them.

## ADR: mesh core protocol (proposed ADR-002, folds into ARCHITECTURE.md)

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

- Mesh-transport is a thin adapter; its obligations are listed below.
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

## Transport obligations (embedder) `[R6, DECISION 4]`

The core produces and consumes whole messages. **Mesh-transport owns framing
and delivery**, and must provide reliable ordered sessions.

**WebRTC data channel**

- Configure `ordered: true`, with neither `maxRetransmits` nor
  `maxPacketLifeTime` set. This is the default, reliable mode.
- One channel message is one mesh message.
- Pass the channel's negotiated `maxMessageSize` (from SDP) as the session's
  transport capacity.

**QUIC**

- Use one bidirectional stream per session. Frame each message as
  `u32 big-endian length · message`.
- The receiver checks the length against its `max_recv` before buffering and
  closes the session if the length is larger.
- No datagrams. The transport capacity is the `max_recv` the embedder
  chooses.

**Both**

- A transport whose capacity is below 16 KiB cannot carry the protocol;
  `open_session` refuses it.
- If the channel or stream fails, resets or closes, the embedder calls
  `close_session`. A session whose transport may have dropped a message must
  not continue.

**Backpressure.** Output is pulled **per session** with
`poll_transmit(sid, now) -> Option<Vec<u8>>`.

- The embedder calls it only when that session's transport can accept one
  message up to the current send limit.
- `send_limit(sid)` returns that limit: 16 KiB until the peer's Hello, then
  the peer's `max_recv`. It is never above 1 MiB, so reserving 1 MiB is
  always safe.
- `sessions_with_output()` lists the sessions that have something to send. A
  blocked session never holds back another.
- A returned message counts as sent. If the transport cannot take it, the
  embedder closes the session.
- Data fragments and availability pages are built at poll time from current
  state, so an unpolled session holds no extra upload bytes.

## Wire format v1

**Encoding.**

- Varints are unsigned LEB128, shortest form only, at most 64 bits.
- `h32` is 32 raw bytes.
- An index list is `v n · first v · deltas v×(n−1)`, with each delta ≥ 1.
- Every message is `type u8 · body`.

**Rejection.**

- The decoder rejects trailing bytes, overlong varints and lengths that run
  past the message.
- A message longer than the receiver's `max_recv` is a protocol error.
- Types `0x40..=0xff` are reserved for extensions and ignored. Any other
  unknown type is a protocol error.

**Messages.**

| Type | Name | Body |
|---|---|---|
| 0x01 | Hello | `"IXMS"` · version u8 = 1 · `max_recv` v · nonce `[u8;8]` · flags u8 (bit 0 = manifest present; other bits 0) [· manifest id h32 · sequence v] |
| 0x02 | Advertise | manifest id h32 · sequence v |
| 0x03 | HaveSnapshot | digest h32 · nchunks v · encoding u8 · body. Encoding 0 is a bitmap page: start v (byte offset) · bitmap bytes (rest, ≥ 1). Encoding 1 is an index list holding the whole snapshot in one message |
| 0x04 | HaveDelta | digest h32 · set index list · clear index list (not both empty) |
| 0x05 | HaveRequest | digest h32 |
| 0x06 | Request | req v · root h32 |
| 0x07 | Cancel | req v |
| 0x08 | Data | req v · offset v · total v · bytes (rest, ≥ 1) |
| 0x09 | Reject | req v · reason u8 (1 not held, 2 busy, 3 unknown chunk, 4 manifest not held) |
| 0x0A | ManifestRequest | req v · id h32 |
| 0x0B | ManifestData | req v · offset v · total v · bytes (rest, ≥ 1) |

- Data and ManifestData payloads are at most `send_limit − 32` bytes.
- The fragments of one request are sent in order and are contiguous: the
  first has `offset` 0, and each later one starts where the previous one
  ended.

## Session handshake `[R1]`

`open_session(now, transport_capacity)` fixes `max_recv` and the local nonce
(from the PRNG), and queues our Hello as the session's first message. Until
the peer's Hello arrives, the send limit is 16 KiB; Requests and availability
messages may still be sent.

**Exactly one Hello each way.** The peer's first message must be its Hello. A
later Hello is a protocol error. When the Hello arrives:

- `max_recv` outside 16 KiB–1 MiB is a protocol error.
- A version other than 1 closes the session with `Unsupported`.
- A nonce equal to ours closes the session with `SelfConnection`.
- Otherwise the core records the nonce and the advertised manifest, raises
  `PeerManifest` if a manifest is present, and sets the send limit to the
  peer's `max_recv`.

The session parameters (`max_recv`, version, nonce) never change for the life
of the session.

**Advertise.** After `add_manifest` of a manifest whose sequence is higher
than any we have advertised, every session gets one Advertise. On receipt, an
Advertise with a higher sequence than the session's recorded one replaces it
and raises `PeerManifest`. Any other Advertise is ignored.

## Availability `[R2, B1]`

Locally, each known segment digest has a held bitmap derived from the held
chunk-id set.

### Sender

Per session and digest, the sender keeps `announced`: either *none* or the
bitmap as sent. While a bitmap snapshot is streaming, it also keeps a
snapshot cursor.

- **Snapshot.** Sent when `announced` is none and we hold at least one chunk
  of the digest, and when the peer sends HaveRequest.
  - If an index list fits and is smaller, it is one index-list message.
  - Otherwise it is bitmap pages with ascending, contiguous `start` from 0 to
    `ceil(nchunks/8)` bytes. Each page is built at poll time from current
    state.
  - `announced` records the bits page by page as they are sent. It is
    complete after the last page.
  - A HaveRequest that arrives mid-stream restarts the stream at page 0.
- **Delta.** When `announced` is complete and differs from current holding,
  one HaveDelta carries the set/clear difference at poll time, and
  `announced` becomes current.
  - Several local changes coalesce into one delta.
  - If the difference does not fit in one message, a fresh snapshot is
    streamed instead.
- **Withdrawal `[B1]`.** When the last manifest that uses a digest is
  removed, each session gets a single empty snapshot (index list, n = 0).
  Then the sender drops its state for the digest; no tombstone remains.
  Reliable delivery makes one message enough.
- **HaveRequest for an unknown digest.** The answer is an empty snapshot.

### Receiver

Per session and digest, the receiver keeps the remote bitmap (or *none*),
plus at most one assembly: the next expected `start` and a partial bitmap.

- A snapshot or delta for a digest we do not know is ignored.
- A page with `start = 0`, or an index-list snapshot, begins a new snapshot
  and discards any assembly in progress.
- A bitmap page whose `start` is not the assembly's next expected offset is a
  protocol error.
- A completed snapshot replaces the remote bitmap.
- An empty index-list snapshot sets the remote bitmap to empty, whatever its
  `nchunks`.
- In a non-empty snapshot, `nchunks` must equal the known segment's chunk
  count, else protocol error. Indices must be below it.
- A delta's set and clear lists must not overlap.
- **Ordering rule `[DECISION 4]`.**
  - A HaveDelta for a known digest is a protocol error when no snapshot for
    it has completed in this session and we have no HaveRequest outstanding
    for it.
  - While a HaveRequest is outstanding, deltas are ignored until the
    answering snapshot begins.

### Manifest adoption

- `add_manifest` sends one HaveRequest per newly known digest to every
  session and marks each one outstanding. The answer replaces whatever the
  peer sent while the digest was unknown to us; we ignored that at the time.
- Removing a manifest drops the receiver state of every digest that no
  remaining manifest uses.

### Convergence

Ordered delivery gives this: after the holder's last change, once the
holder's adapter has polled and transmitted every availability message the
core generated for that session, and the transport has delivered them, the
receiver's view equals the holder's holding. The core claims no time bound
beyond the adapter's own polling and transmission.

### Tests

- A sparse peer's availability is sent as an index list.
- A paged snapshot with a mutation between page polls.
- A HaveRequest that arrives mid-stream.
- M1→M2 adoption on an open session.
- Remove without re-add: the receiver's view of that holder becomes empty.
- Remove and re-add with changed holdings.
- A delta with no snapshot and a non-contiguous page: both are protocol
  errors.

## Request identity `[R3]`

Request ids (`req`) come from a per-session counter that starts at 1 and
**strictly increases**. Chunk and manifest requests share it. At `u64::MAX`
the session closes with `Exhausted`.

**Server side** (DECISION 4). The core keeps one u64 per session: the
highest id seen.

- A Request or ManifestRequest whose id is not greater than the highest id
  seen is a protocol error.
- A Cancel for an id above the highest seen is a protocol error.
- A Cancel for an id already seen ends that upload if it is active or
  queued. Otherwise it is ignored: the upload may have finished while the
  Cancel was in flight.

**Requester side.**

- A Data, ManifestData or Reject for an id above the highest we allocated is
  a protocol error.
- One for an id that is no longer open, or of the other kind, counts as
  wasted bytes and is ignored. It is never a strike, because replies to a
  cancelled or timed-out request are legitimately in flight.

**Binding.** Reassembly is bound to the request's kind, its expected root (or
manifest id), and its total.

- For a chunk, the total is the manifest's `chunk_size`. For a manifest, the
  first fragment fixes it.
- A fragment with a different total ends the request as corrupt.
- A fragment that is not contiguous, or that runs past the total, is a
  protocol error.

**Termination.** A request ends exactly once, by one of: verified
completion, failed verification, Reject, timeout, cancellation (unwant,
insert or manifest removal), or session close. Ending frees its buffers;
later fragments are wasted.

## Scheduling and liveness `[R4, A4]`

### Downloads

- **Assignment.** Wanted chunks that are neither held nor in flight are
  assigned Urgent before Background. Background chunks go rarest first. Ties
  are broken by the seeded PRNG.
- **Eligible session.** It advertises the chunk, is not banned, has fewer
  than `per_session_inflight` (4) open chunk requests, and is not excluded
  for this chunk (see below).
- **Choice among sessions.** The highest smoothed throughput wins: an EWMA of
  verified bytes per ms, where zero elapsed time counts as 1 ms. A new
  session starts at the median of known sessions, or a fixed optimistic
  value if there are none. Ties are broken by the PRNG.
- **Reservation.** A download starts only if its `chunk_size` fits in the
  remaining **download reservation** (see Resource budget).
- **Request timeouts.** A request fails when no new bytes arrive for
  `progress_timeout_ms` (5000), or `request_lifetime_ms` (20000) after it
  was sent, whichever comes first. On failure:
  - a Cancel is sent;
  - the session gets a timeout strike;
  - the session is excluded for that chunk for `retry_backoff_ms` (5000);
  - the chunk is rescheduled.
- **Urgent fallback.** An Urgent want starts an episode at `want`.
  - The core raises `Unavailable { root }` once per episode, at whichever
    comes first: (a) no eligible session for `unavailable_after_ms` (2000),
    or (b) the chunk is still not stored `urgent_budget_ms` (8000) after the
    episode began. This holds regardless of advertisement churn or trickling
    progress.
  - After that, the core keeps trying peers until the chunk is stored or
    unwanted.
  - A new episode starts only with a new `want` call after `Unavailable` or
    `unwant`.
- **Insert races.** `insert_chunk` (for example after an HTTP fetch)
  verifies, stores and announces the chunk, then ends every open request for
  that root with Cancel. Late fragments are wasted, never strikes.
- **Corruption.** A chunk that fails `verify_chunk`, or a fragment with a
  changed total, ends the request as corrupt.
  - `ChunkCorrupt` is raised.
  - The session gets a corrupt strike and is excluded for that chunk for the
    rest of the want.
  - At `max_corrupt` (2) corrupt strikes, the session is banned for its
    lifetime: no more requests to it, and
    `SessionClosed { reason: Misbehaving }`.
  - No identity survives the session.
- **Rejections `[A4]`.**
  - `Reject busy`: the session is excluded for that chunk for
    `retry_backoff_ms`, and the chunk is rescheduled.
  - `Reject not held`: our view of that session's bit is cleared until a
    later snapshot or delta sets it again, and the session is excluded for
    the rest of the want.
  - `Reject unknown chunk`: the session is excluded for the rest of the
    want.
  - A chunk is never requested from an excluded session, so a fast peer that
    keeps rejecting cannot absorb the retries.

### Uploads

- **Queueing.** A Request for a held chunk that a known manifest lists is
  queued, up to `upload_queue` (16) per session; beyond that the answer is
  `Reject busy`. If the store turns out not to hold the chunk, the answer is
  `Reject not held` and the chunk leaves the held set, which triggers a
  delta.
- **Admission `[A5]`.** Uploads are admitted only inside `poll_transmit(sid)`,
  which is when the embedder has said the transport is writable. A queued
  upload of `sid` starts there if:
  - its `chunk_size` fits in the remaining **upload reservation**, and
  - no *contender* ranks above it. A contender is another session with a
    queued upload that has been polled within `upload_stall_ms` (5000).
- **Ranking.** Sessions waiting longer than `upload_aging_ms` (3000) come
  first, oldest first. After them, the highest
  `(verified_down_from + C) / (up_to + C)` wins, where C is that chunk's
  size. Ties go round-robin by session id.
- **Stall release `[A5]`.** An active upload whose session has not been
  polled for `upload_stall_ms` is suspended.
  - Its reservation and pinned bytes are released.
  - The request goes back to the tail of its session's queue and resumes
    from its next unsent offset.
  - The single manifest-upload slot is released the same way.
  - A stalled session cannot take a slot again until it is polled again, so
    a writable contender gets the released reservation first.
- **Rate limit.** An optional `upload_rate` token bucket, in bytes per
  second. When the bucket is empty, Data waits, and `poll_timeout` reports
  the refill time.

## Manifest exchange `[R7]`

**Registering.**

- `add_manifest(&SignedManifest, &VerifyingKey)` verifies the manifest with
  the trusted key, keeps the signed bytes (shared) for serving, and indexes
  its segments.
- `remove_manifest(id)` stops serving the manifest, withdraws and drops the
  digests no other manifest uses, and cancels requests for chunks no
  remaining manifest lists.

**Fetching.** `request_manifest(sid, id, now)` takes one of the
`manifest_inflight` (1) **manifest slots**.

- The slot is held from the request until its terminal event
  (`ManifestReceived` or `ManifestFailed`) has been drained (see Events).
- `total` is fixed by the first fragment and must be at most
  `max_manifest_bytes` (64 MiB).
- On completion the core checks `SHA-256(bytes) == id`, where `id` is the
  requested id. A mismatch raises `ManifestFailed { reason: WrongId }` and
  adds a corrupt strike.
- Success raises `ManifestReceived { session, id, bytes }`. The embedder then
  calls `add_manifest` (signature and trusted key) and decides freshness
  (`is_newer_than`).
- Timeouts work as for chunks. `ManifestFailed { reason }` ends the request;
  retrying is the embedder's decision.

**Serving.**

- A ManifestRequest for a registered id is served from the shared bytes.
- At most `manifest_uploads` (1) is served at a time overall; otherwise the
  answer is `Reject busy`. The same stall release applies as for chunk
  uploads.
- An unknown id gets `Reject manifest not held`.

## Events `[A5, B2]`

**Critical events** are never dropped: `Unavailable`, `StoreFailed`,
`ManifestReceived`, `ManifestFailed`, and a `SessionClosed` that the core
initiates. Each one is stored in a slot reserved before the work that can
produce it is admitted, so their number is bounded by configuration.

| Event | Slot | Bound |
|---|---|---|
| `ManifestReceived` / `ManifestFailed` | The manifest slot, held until the event is drained | `manifest_inflight` |
| `SessionClosed` (protocol error, ban, `TooSlow`, `Exhausted`) | The session slot, held until the event is drained | `max_sessions` |
| `Unavailable`, `StoreFailed` | The chunk's want entry, with one pending flag for each, so repeats coalesce | `max_wants` (4096) |

- A want entry exists while its chunk is wanted **or** has an undrained
  critical event.
- After `StoreFailed`, the chunk stays wanted but is not downloaded again
  until the event is drained. Repeated store failures therefore leave one
  pending event, not a stream of them.
- When the embedder calls `close_session` itself, no event is raised and the
  slot is freed at once.

**Drain events before retrying.** This is the one rule for the embedder.

- An operation that needs a slot held only by undrained events fails with
  `Err(EventsPending)`. This applies to `request_manifest`, to
  `open_session` at `max_sessions`, and to `want` at `max_wants`.
- When the slots are held by live work, the same calls fail with
  `Err(Busy)`, `Err(TooManySessions)` or `Err(TooManyWants)` respectively.
- Calling `poll_event` until it returns `None` frees every slot that events
  hold.

**Informational events** (`ChunkStored`, `ChunkCorrupt`, `PeerManifest`) go
into a queue of at most `max_events` (1024). When it is full, the oldest is
dropped and counted in `totals().events_dropped`.

**Order.** `poll_event` returns critical events first, in the order they
arose (FIFO by sequence number), then informational events.

**Tests.**

- A full informational queue when an urgent deadline fires: `Unavailable`
  still arrives.
- Repeated manifest failure without draining: the second `request_manifest`
  returns `EventsPending`, and storage stays at one slot.
- Session churn without draining: `open_session` returns `EventsPending` at
  `max_sessions`.
- Repeated store failure for a wanted chunk: one pending `StoreFailed`, and
  no re-download until it is drained.

## Resource budget `[R5, A3, B2]`

### Byte reservations `[A3]`

- Active chunk downloads reserve their `chunk_size` from `download_budget`
  (default 8 MiB). Active chunk uploads reserve theirs from `upload_budget`
  (default 4 MiB).
- Reservations are summed across all sessions and all manifests, including
  manifests with different chunk sizes.
- A transfer starts only when its size fits in what remains. It releases its
  reservation when it ends or is suspended.
- `add_manifest` rejects a manifest whose `chunk_size` exceeds either budget,
  with `Err(ChunkTooLarge)` (DECISION 3, option a). Every admitted chunk can
  therefore start eventually, and nothing queues forever.
- With the defaults, chunk sizes up to 4 MiB are accepted. An embedder using
  16 MiB chunks raises both budgets.
- Tests: a 16 MiB manifest is rejected under the defaults and accepted with
  16 MiB budgets; manifests with 256 KiB and 1 MiB chunks together fill the
  download budget exactly.

### Memory

All core-owned memory has a limit that is checked before allocation. The
behaviour on overflow is in brackets.

| Item | Bound |
|---|---|
| Sessions | `max_sessions` (64), counting sessions that closed with undrained events [`TooManySessions` / `EventsPending`] |
| Chunk downloads | Reserved bytes ≤ `download_budget` (8 MiB) |
| Chunk uploads | Pinned bytes ≤ `upload_budget` (4 MiB), held as an `Arc` shared with the store |
| Manifest download | `manifest_inflight × max_manifest_bytes` (64 MiB), held until the event is drained |
| Manifest upload | A shared `Arc` of the registered bytes; 1 at a time |
| Per-session control output | `control_budget` (64 KiB) of queued Cancel, Reject, HaveRequest and Advertise bytes [session closed with `TooSlow`]. Snapshots, deltas and Data are generated at poll time, not queued |
| Per-session request bookkeeping | Open requests within the per-session caps; the highest ids seen and allocated (16 B); upload queue of at most 16 entries |
| Per-session availability | Per known digest: remote bitmap `ceil(nchunks/8)` B + announced bitmap `ceil(nchunks/8)` B + at most one assembly (`ceil(nchunks/8)` B) + ~64 B of bookkeeping |
| Mesh-wide, per digest | Local held bitmap `ceil(nchunks/8)` B + ~96 B, plus a chunk-location entry of ~48 B per chunk (root → (digest, index)) |
| Wants and critical events | `max_wants` (4096) entries × ~96 B, plus slot flags; manifest and session slots as above |
| Informational events | At most `max_events` (1024) × ~64 B [oldest dropped and counted] |

**Total.**

```
download_budget + upload_budget + manifest_inflight·max_manifest_bytes
  + R + W + max_sessions·(control_budget + 3·H + 64·D + 1 KB)
```

where:

- **H** is the sum over known digests of `ceil(nchunks_d/8)`: ~9.4 KB at 75k
  chunks.
- **D** is the number of known digests.
- **R** is the registry index: ~48 B per known chunk + H + ~96 B per digest,
  about 3.7 MB at 75k chunks.
- **W** is `max_wants`·96 B + `max_events`·64 B, about 0.45 MB.

With every default at its maximum, 75k chunks and ~33 digests:
8 + 4 + 64 + 3.7 + 0.45 + 64 × (64 + 28 + 2 + 1) KB ≈ 86 MiB.

This figure depends on the registry's shape and is not an allocator-exact
ceiling.

- Upload bytes are pins on `Arc`s the store returned; the core retains them
  only while pinned.
- The store, the manifest registry's signed bytes and the embedder's
  transport buffers belong to the embedder.
- Removing a manifest frees whatever only that manifest used.
- Limiting message-flood CPU, and admitting sessions beyond `max_sessions`,
  are the embedder's job.

## Accounting `[R6, A5]`

Per session, counting payload bytes only (header bytes are counted
separately in `wire_up` / `wire_down`):

- `up`: Data payload bytes handed to the embedder by `poll_transmit`.
- `down`: Data payload bytes received for an open chunk request.
- `verified_down`: `chunk_size`, added once when a chunk from this session
  verifies and is stored.
- `wasted`: each received payload byte counted at most once. It covers bytes
  for a request that is no longer open, bytes of the wrong kind, and bytes of
  a chunk that then failed.
- `chunks_up`, `chunks_down`, `corrupt`, `timeouts`.

Totals add these over every session ever opened. Manifest bytes are counted
in the same fields with a `manifest_` prefix.

With reliable delivery, `A.up(B) == B.down(A) + B.wasted_from(A)` once every
polled message has been delivered; before that, bytes still in flight account
for the difference. Tests assert exact counters for scripted traces,
including a cancel while fragments are in flight.

## Public API

```rust
Mesh::<S: ChunkSource + ChunkSink>::new(cfg: MeshConfig, store: S, seed: [u8; 32])
mesh.add_manifest(&SignedManifest, &VerifyingKey, now) -> Result<ManifestId>  // Err(ChunkTooLarge)
mesh.remove_manifest(&ManifestId, now)
mesh.mark_have(roots, now)        // trusted: chunks the embedder already verified into the store
mesh.evict(root, now)             // embedder dropped a chunk
mesh.insert_chunk(bytes, now) -> Result<ChunkId>   // verified, stored, announced
mesh.want(root, Priority::{Urgent, Background}, now) -> Result<()>  // TooManyWants / EventsPending
mesh.unwant(root, now)
mesh.open_session(now, transport_capacity) -> Result<SessionId>     // TooManySessions / EventsPending
mesh.close_session(sid, now)
mesh.handle_message(sid, &[u8], now)    // protocol error -> session closed + SessionClosed
mesh.sessions_with_output() -> Vec<SessionId>
mesh.send_limit(sid) -> Option<usize>
mesh.poll_transmit(sid, now) -> Option<Vec<u8>>
mesh.handle_timeout(now);  mesh.poll_timeout() -> Option<u64>
mesh.poll_event() -> Option<Event>
mesh.request_manifest(sid, id, now) -> Result<()>   // Busy / EventsPending
mesh.session_stats(sid) -> Option<Stats>;  mesh.totals() -> Stats
mesh.store()  // read-only; writes go through mark_have/insert_chunk/evict
```

**Events.**

- `ChunkStored { root, from: Option<SessionId> }`
- `ChunkCorrupt { session, root }`
- `StoreFailed { root }`
- `Unavailable { root }`
- `PeerManifest { session, id, sequence }`
- `ManifestReceived { session, id, bytes }`
- `ManifestFailed { session, id, reason }`
- `SessionClosed { session, reason }`

**Preconditions.**

- `mark_have` trusts the embedder. The upstream `MemStore` does not verify
  inserts.
- A store write error raises `StoreFailed`, with neither `ChunkStored` nor an
  announcement.
- A browser write-behind cache must make inserted chunks synchronously
  readable for as long as they are advertised.

## Determinism

- All iteration that affects output uses ordered maps (`BTreeMap`) or session
  id order.
- The PRNG (SplitMix64, seeded) is consumed only by the documented tie-breaks
  and the nonce.
- Arithmetic on time and counters saturates, and `u64 → usize` conversions
  are checked.
- The same seed, configuration, inputs and times produce the same messages
  and events.
- A replay test hashes the full trace of a scripted two-peer sync and
  compares it with a pinned digest. Native and wasm runs must therefore
  produce identical traces, not just the same test count.

## Testing on wasm32

- Tests are written once, with attributes that select `#[test]` natively and
  `#[wasm_bindgen_test]` on `wasm32`.
- `scripts/test-wasm.sh` runs
  `cargo test -p mesh-core --target wasm32-unknown-unknown` with
  `wasm-bindgen-test-runner` in Node. The runner comes from wasm-bindgen-cli
  0.2.130, matching the locked `wasm-bindgen`.
- In-memory peers in the tests are connected by reliable ordered queues.
  Tests for ordering violations inject hand-built messages.

## Unverified hypotheses

None. The wasm test runner is checked by running it in this change.
