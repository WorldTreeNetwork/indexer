# Design: add-mesh-core

Amended 2026-12-01 after advise round 1 (`reviews/2026-12-01-advise.md`,
R1–R7 and notes) and round 2 (`reviews/2026-12-01-advise-r2.md`, A1–A5, per
orchestrator DECISION 3 in `steer.md`). Tags `[R#]` / `[A#]` mark the answers.

**Layering (DECISION 3 tripwire).** The sections titled *Loss tolerance — …*
(handshake retry, availability convergence, request replay) exist only because
the core tolerates loss, duplication and reordering. Everything else —
framing, resource budget, scheduling and rejection handling, uploads,
manifests, accounting, events — is written so it holds unchanged if a later
contract requires reliable ordered delivery per session and those sections are
deleted.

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
that session's transport can accept one message of up to the session's
current send limit, which it reads with `send_limit(sid)` (16 KiB until the
peer's Hello, then the peer's `max_recv`; never above 1 MiB, so reserving
1 MiB is always safe), and `sessions_with_output()` lists sessions with
something to send.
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
| 0x01 | Hello | `"IXMS"` · version u8 = 1 · `max_recv` v · nonce `[u8;8]` · flags u8 (bit 0 `have_yours`, bit 1 `know_you_have_mine`, bit 2 manifest present; other bits 0) [· manifest id h32 · sequence v] |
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

## Loss tolerance — session handshake `[R1, A1]`

- `open_session(now, transport_capacity)` fixes `max_recv` and the local nonce
  (from the PRNG). It queues a Hello with both flags 0.
- Until a Hello from the peer arrives, the send limit is 16 KiB and the peer's
  manifest is unknown; every other message is valid before Hello.
- On the peer's first Hello: record its `max_recv` (16 KiB ≤ `max_recv` ≤
  1 MiB, else protocol error), nonce and manifest; send limit becomes the peer's `max_recv`.
  Version ≠ 1 closes the session (`Unsupported`). A nonce equal to ours closes
  it (`SelfConnection`).
- Later Hellos: `max_recv`, version and nonce must equal the first, else
  protocol error; a manifest with higher sequence replaces the advertised one
  (and raises `PeerHello` again); others are ignored. Duplicates are harmless.
- **Retry and acknowledgement `[A1]`.** Hello carries two flags:
  `have_yours` (we hold the peer's Hello) and `know_you_have_mine` (we have
  received a Hello from the peer with `have_yours = 1`). We are *done* when
  `know_you_have_mine = 1`. While not done we resend Hello every
  `hello_retry_ms` (2000). On receiving any Hello whose `know_you_have_mine =
  0`, we answer with exactly one Hello (current flags), even when done. A
  Hello with `know_you_have_mine = 1` is never answered, so replies cannot
  echo. Termination: once a side is done it only answers Hellos from a side
  that is not done; that side's next delivered answer makes it done. Traces
  tested: A's first Hello lost (B sends Data at ≤ 16 KiB until A's resend
  arrives; no message exceeds the receiver's bound); the final
  acknowledgement lost, then full delivery — both sides stop sending Hello.

## Loss tolerance — availability `[R2, A2]`

Local: for every known segment digest, `version` and the held bitmap derived
from the held chunk-id set. **Versions come from one mesh-wide counter**
`[A2]`: every change to a digest's held bits (store, evict, the digest
becoming known through `add_manifest`, or being withdrawn) takes the next
counter value. A digest removed and later re-added therefore starts above
every version any peer has seen for it; no per-digest history is kept.
**Withdrawal:** when the last manifest using a digest is removed, the digest
takes a new version and every session gets a one-message empty snapshot
(index list, n = 0) at that version; then local state for it is dropped. A
receiver applying an empty snapshot clears that holder's bits.

Remote, per session and known digest: `version`, bitmap, and at most one
snapshot under assembly (version, partial bitmap, byte-coverage bitmap).

- **Summary.** Each session receives our HaveSummary for every digest with
  version > 0: right after Hello, whenever a digest's version changes from 0
  or a manifest is added, and every `have_refresh_ms` (15000). Paged to fit
  the send limit. A receiver that sees a known digest with announced version
  greater than its recorded version sends HaveSync, unless it sent one for
  that digest less than `have_sync_backoff_ms` (5000) ago. An assembly that
  receives no new page for `have_sync_backoff_ms` is discarded, and an
  unanswered HaveSync is resent after the same backoff while a summary shows
  the holder ahead `[A2]`. An unknown digest is
  remembered (≤ 256 per session, oldest dropped).
- **Snapshot.** Answer to HaveSync (also sent unprompted for small segments
  after Hello): our current version and bits, as one index-list message when
  that fits and is smaller, else bitmap pages streamed lazily from current
  state. If the digest's version changes before every page of a snapshot is
  sent, the stream restarts from the first page at the new version, so a page
  never carries bits from a different version than it names `[A2]`. Each page carries the snapshot version; pages of a version are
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
- **Convergence `[A2]`:** if the holder's state stops changing and every
  retried message is eventually delivered, every receiver eventually reaches
  the holder's latest version. If, after the last change, there is a window of
  `have_refresh_ms + have_sync_backoff_ms + 2 round trips` with no loss, it
  converges within that window. Tests: lost initial snapshot; lost middle
  page; mutation between page polls; old snapshot arriving after a delta;
  reversed deltas around an eviction; M1→M2 adoption on an open session;
  remove/re-add of a manifest with changed holdings and delayed
  pre-removal messages.

## Loss tolerance — request identity `[R3]`

- Request ids (`req`) are allocated by the requester from a per-session
  counter starting at 1, **never reused** in the session; chunk and manifest
  requests share it. At `u64::MAX` the session closes (`Exhausted`).
- Requester: a Data/ManifestData/Reject for an id that is not open, or of the
  other kind, counts as wasted bytes and is ignored — never a strike.
- Server: keeps per session the highest request id seen and a bitmap of
  which ids in the 1024 ids up to it have been seen (anti-replay). A Request or
  ManifestRequest is ignored when its id is marked seen or lies below the
  window (duplicates, delayed copies, a Request arriving after its Cancel);
  an unseen id inside the window is admitted, so out-of-order requests
  work. A Cancel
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
  fixed optimistic value); ties by PRNG. A download starts only if its
  `chunk_size` fits the remaining **download reservation** (below).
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
- **Rejections `[A4]`.** On `Reject busy`: the session is excluded for that
  chunk for `retry_backoff_ms` (5000) and the chunk is rescheduled. On
  `Reject not held`: our view of that session's bit for the chunk is cleared
  (until its next availability version sets it again) and the session is
  excluded for that chunk for the rest of the want. On `Reject unknown
  chunk`: excluded for the rest of the want. A chunk is never re-requested
  from an excluded session, so a fast peer that keeps rejecting cannot absorb
  retries; the next eligible holder gets the request. Test: preferred peer
  rejects busy repeatedly, slower peer serves; one request per backoff to
  the rejecting peer at most.
- **Uploads.** A Request for a held chunk that a known manifest lists is
  queued (per session ≤ `upload_queue` (16), else `Reject busy`); a held miss
  in the store answers `Reject not held` and the chunk is dropped from the
  held set (version bump, delta). An upload starts only if its `chunk_size`
  fits the remaining **upload reservation**. **Stall release `[A5]`:** an
  active upload whose session has not been polled for `upload_stall_ms`
  (5000) is suspended: its reservation and pinned bytes are released and the
  request goes back to the tail of that session's queue (resuming from its
  next unsent offset when re-admitted). The single manifest-upload slot is
  released the same way. So sessions the embedder stops polling cannot hold
  every slot; test: a blocked session holding the whole upload reservation,
  and a blocked manifest upload, while a second session is served. Next upload: any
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

## Resource budget `[R5, A3]`

**Byte reservations `[A3]`.** Active chunk downloads reserve their
`chunk_size` from `download_budget` (default 8 MiB) and active chunk uploads
from `upload_budget` (default 4 MiB), summed across all sessions and all
manifests (mixed chunk sizes included); a transfer starts only when its size
fits what remains, and releases it when it ends or is suspended.
`add_manifest` rejects a manifest whose `chunk_size` exceeds either budget
with `Err(ChunkTooLarge)` (DECISION 3, option a), so every admitted chunk
can always eventually start and nothing queues forever; with defaults,
chunk sizes up to 4 MiB are accepted, and an embedder using 16 MiB chunks
raises both budgets. Tests: 16 MiB manifest rejected under defaults and
accepted with 16 MiB budgets; mixed 256 KiB / 1 MiB manifests filling the
download budget exactly.

Core-owned memory, all limits checked before allocation, overflow behaviour
in brackets:

| Item | Bound |
|---|---|
| Sessions | `max_sessions` (64) [`open_session` errors] |
| Chunk downloads | reserved bytes ≤ `download_budget` (8 MiB) + coverage `ceil(chunk_size/1024)/8` B each |
| Chunk uploads | pinned bytes ≤ `upload_budget` (4 MiB), `Arc` shared with the store |
| Manifest download | `manifest_inflight × max_manifest_bytes` (64 MiB) + coverage `ceil(ceil(total/1024)/8)` B; held until the event is drained |
| Manifest upload | shared `Arc` of registered bytes; 1 at a time |
| Per-session control output | `control_budget` (64 KiB) of queued Cancel/Reject/Summary bytes [session closed `TooSlow`]; deltas and snapshots are generated from state at poll time, not queued |
| Per-session request bookkeeping | open requests ≤ per-session caps; anti-replay window 128 B; upload queue ≤ 16 entries |
| Per-session availability | per known digest: remote bitmap `ceil(nchunks/8)` B + announced bitmap `ceil(nchunks/8)` B + at most one assembly (`ceil(nchunks/8) + ceil(nchunks/64)` B) + ~64 B bookkeeping (versions, timers, digest); unknown digests ≤ 256 × 32 B |
| Mesh-wide per digest | local held bitmap `ceil(nchunks/8)` B + ~96 B (digest, version, counts) + chunk-location index entry per chunk (~48 B: root → (digest, index)) |
| Events | informational queue ≤ `max_events` (1024) [oldest dropped, counted in `totals().events_dropped`]; critical queue unbounded in count but bounded by structure (below) |

Total ≈ `download_budget + upload_budget + manifest_inflight·max_manifest_bytes
+ R + max_sessions·(control_budget + 3.2·H + 64·D + 9 KB)`, where H = bytes of
one full bitmap over known segments (~9.4 KB at 75k chunks), D = known
digests, and R = the mesh-wide registry index (~48 B per known chunk + H +
~96 B per digest; ~3.7 MB at 75k chunks). With every default at its maximum:
8 + 4 + 64 + 3.7 + 64 × (64 + 30 + 2 + 9) KB ≈ 86 MiB. Upload bytes are pins
on `Arc`s the store returned; they are core-retained while pinned.
The store, the manifest registry and the embedder's transport buffers are the
embedder's. Removing a manifest frees what only it used. Message-flood CPU
and session admission beyond `max_sessions` are the embedder's to limit.

**Events `[A5]`.** `Unavailable`, `SessionClosed`, `ManifestReceived`,
`ManifestFailed` and `StoreFailed` are *critical*: never dropped, kept in a
separate queue drained before informational events. Their count is bounded
by structure: one `Unavailable` per want episode (episodes need embedder
`want` calls), one `SessionClosed` per session, manifest events ≤
`manifest_inflight` outstanding, one `StoreFailed` per verified chunk.
`ChunkStored`, `ChunkCorrupt` and `PeerHello` are informational. Test: full
informational queue when the urgent deadline fires; `Unavailable` still
arrives.

## Accounting `[R6, A5]`

Per session, payload bytes only (headers are in `wire_up` / `wire_down`):

- `up`: Data payload bytes handed to the embedder by `poll_transmit`.
- `down`: Data payload bytes received for an open chunk request.
- `verified_down`: `chunk_size`, added once when a chunk from this session
  verifies and is stored.
- `wasted`: each received payload byte at most once: bytes that were
  duplicate, for no open request, of the wrong kind, or part of a chunk that
  then failed (a duplicate byte of a failed chunk is counted once, not
  twice).
- `chunks_up`, `chunks_down`, `corrupt`, `timeouts`.

Totals add these over all sessions ever opened. No ordering between
`A.up(B)` and `B.down(A)` holds in general (loss lowers `down`, duplication
raises it); tests assert exact counters for fixed scripted traces. With
lossless, duplicate-free delivery they are equal. Manifest bytes are counted
in the same fields with `manifest_` prefixes.

## Public API

```rust
Mesh::<S: ChunkSource + ChunkSink>::new(cfg: MeshConfig, store: S, seed: [u8; 32])
mesh.add_manifest(&SignedManifest, &VerifyingKey) -> Result<ManifestId>   // Err(ChunkTooLarge) over budget
mesh.remove_manifest(&ManifestId, now)
mesh.mark_have(roots, now)        // trusted: chunks the embedder already verified into the store
mesh.evict(root, now)             // embedder dropped a chunk
mesh.insert_chunk(bytes, now) -> Result<ChunkId>   // verified, stored, announced
mesh.want(root, Priority::{Urgent, Background}, now);  mesh.unwant(root, now)
mesh.open_session(now, transport_capacity) -> Result<SessionId>
mesh.close_session(sid, now)
mesh.handle_message(sid, &[u8], now)    // protocol error -> session closed + SessionClosed
mesh.sessions_with_output() -> Vec<SessionId>
mesh.send_limit(sid) -> Option<usize>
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
