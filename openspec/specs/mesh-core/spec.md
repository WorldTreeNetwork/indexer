# mesh-core Specification

## Purpose

The transport-independent mesh protocol by which browser and native peers trade verified index chunks: a sans-IO state machine over reliable ordered sessions, with bounded messages, segment-keyed availability that survives manifest changes, scheduling with urgent HTTP fallback, bounded resources, and per-session accounting. The same code runs natively and on wasm32.

## Requirements

### Requirement: Sans-IO core
The mesh core SHALL be a state machine with no threads, timers, sockets,
randomness or async of its own. Time SHALL be passed in as monotonic
milliseconds, entropy as a seed at construction, inbound messages as bytes;
outbound messages SHALL be pulled per session, and events and the next
deadline polled. Given the same seed, configuration, inputs and times, it SHALL
produce the same outputs, using ordered iteration and saturating arithmetic.

#### Scenario: deterministic replay
- GIVEN a scripted two-peer sync with a fixed seed
- WHEN its full message and event trace is hashed natively and on wasm32
- THEN both equal the same pinned digest

### Requirement: Reliable ordered sessions
The core SHALL require, and the embedder SHALL provide, reliable, ordered,
whole-message delivery per session: one mesh message per transport message,
every emitted message delivered once and in order, or the session closed by the
embedder. A WebRTC data channel SHALL be configured `ordered: true` with
neither `maxRetransmits` nor `maxPacketLifeTime`; QUIC SHALL carry a session on
one bidirectional stream with each message prefixed by its u32 big-endian
length, checked against the receiver's limit before buffering, and SHALL NOT
use datagrams. A message that breaks an ordering rule (a first message that is
not Hello, a second Hello, a request id that does not increase, a delta for a
digest with no snapshot and no outstanding request, a non-contiguous
fragment) SHALL be a protocol error that closes the session.

#### Scenario: ordering violations close the session
- GIVEN an open session
- WHEN the peer sends a Request whose id does not exceed an earlier one, or a HaveDelta for a known digest with no completed snapshot, or a second Hello
- THEN that session is closed with a protocol-error reason and other sessions continue

### Requirement: Bounded messages and directional limits
Each side SHALL fix at session open the largest message it accepts (at least
16 KiB, at most 1 MiB, no more than the transport's capacity), SHALL send
exactly one Hello as its first message, and SHALL send no message larger than
the peer's declared limit, or 16 KiB before the peer's Hello; it SHALL expose
the current send limit per session. A peer limit outside 16 KiB–1 MiB SHALL be
a protocol error. Session parameters SHALL NOT change after Hello. The codec
SHALL use shortest-form varints and SHALL treat malformed, oversized or unknown
non-extension messages as protocol errors that close the session; extension
types 0x40–0xff SHALL be ignored.

#### Scenario: send limit before and after Hello
- GIVEN peers that both accept 1 MiB
- WHEN B sends Data before A's Hello has arrived, and again after
- THEN B's messages are at most 16 KiB before A's Hello and at most 1 MiB after, and `send_limit` reports each

#### Scenario: malformed input closes only that session
- GIVEN a session
- WHEN it receives a truncated message, an overlong varint, trailing bytes, an oversized message, a Hello limit above 1 MiB, or an unknown type below 0x40
- THEN that session is closed with a protocol-error reason and other sessions continue

### Requirement: Request identity
Request ids SHALL strictly increase within a session. Replies for a request no
longer open, or of the other kind, SHALL be counted as waste and SHALL NOT
affect other requests or earn strikes. A Cancel for a finished upload SHALL be
ignored. Reassembly SHALL be bound to the request's kind, root or manifest id,
and total; every request SHALL end exactly once and free its buffers.

#### Scenario: delayed reply after a new request
- GIVEN a timed-out request for chunk X followed by a new request for chunk Y
- WHEN X's remaining Data and a Reject for X arrive
- THEN Y's download is unaffected, X's bytes count as waste, and no strike is recorded

#### Scenario: cancel crosses completion
- GIVEN a server that finished an upload
- WHEN the requester's Cancel for it arrives
- THEN the Cancel is ignored and the session continues

### Requirement: Verified chunks only
A downloaded chunk SHALL be verified whole against a known manifest (exact
length, BEP 52 root, SHA-1) before it is stored or announced. A failed chunk
or changed total SHALL end the request, raise a corruption event, add a
strike, exclude that session for that chunk, and reschedule; a session
reaching the corruption limit SHALL be banned for its lifetime.

#### Scenario: two in-memory peers sync a segment and reject a corrupted chunk
- GIVEN peer A holding every chunk of a segment, peer B holding none, and peer C holding the same chunks with one corrupted
- WHEN B wants every chunk and exchanges messages with A and C in memory
- THEN B ends with every chunk, each verifying against the manifest, the corrupted bytes are never stored, B reports the corruption from C, and lookups through an `index_format::Index` over B's store succeed

### Requirement: Availability by segment
The local holding SHALL be a set of chunk ids. Availability on the wire SHALL
be per segment digest: per session, one snapshot followed by in-order deltas,
with a withdrawal sent as a single empty snapshot when the last manifest using
the digest is removed. A snapshot SHALL always be one whole message (index
list or bitmap, bit i = bit i mod 8 of byte i/8, least significant first, zero
padding) that fits 16 KiB; `add_manifest` SHALL reject a manifest containing a
segment of more than 130,776 chunks with `SegmentTooLarge`. A peer SHALL answer a snapshot request with a fresh
snapshot (empty for unknown digests). After adding a manifest, a peer SHALL
request a snapshot of each newly known digest from every session, and SHALL
ignore deltas for that digest until the snapshot arrives. Snapshots and deltas
for unknown digests SHALL be ignored whole. Out-of-range indices, wrong chunk
counts and bad padding SHALL be protocol errors. Requests SHALL name chunk
roots. Once the holder's adapter has transmitted every generated availability
message and the transport delivered them, the receiver's view SHALL equal the
holder's holding.

#### Scenario: sparse availability is small
- GIVEN a peer holding 40 chunks of a 2,000-chunk segment
- WHEN it opens a session
- THEN its availability for that segment is sent as an index list smaller than the bitmap

#### Scenario: withdrawal without re-addition
- GIVEN B has A's non-empty availability for digest D
- WHEN A removes the last manifest using D and does not re-add it
- THEN B's view of A's holding in D becomes empty

#### Scenario: segment size limit
- GIVEN a manifest with a segment of 130,777 chunks, and one with 130,776
- WHEN each is added
- THEN the first is rejected with `SegmentTooLarge`, and the second is accepted and its full bitmap snapshot is exactly 16,384 bytes

#### Scenario: adoption after an ignored snapshot
- GIVEN A sent B a snapshot of digest D while B did not know D, and A's deltas for D are in flight
- WHEN B adds a manifest defining D and its HaveRequest reaches A after those deltas reach B
- THEN B ignores the deltas, A's answering snapshot makes B's view equal A's holding, and the session stays open; the same holds when B removes and re-adds D between A's snapshot and its deltas

#### Scenario: peers on different manifest versions
- GIVEN peer A on manifest M1 and peer B on its successor M2 that appends a delta segment, on an open session
- WHEN B wants a base-segment chunk, and later A adds M2 and wants a delta chunk
- THEN A serves B the base chunk, and after adding M2 A requests B's delta-segment snapshot and fetches the delta chunk without a new session

### Requirement: Scheduling and urgent fallback
The core SHALL schedule wanted chunks urgent first, then background rarest
first, to eligible sessions within per-session and byte-budget in-flight
limits, choosing higher measured throughput with seeded tie-breaks. A request
SHALL fail on no new bytes within the progress timeout or at its absolute
lifetime. An urgent want SHALL raise `Unavailable` once per episode when no
eligible session exists for the unavailable delay or the urgent budget
elapses, whichever first. Inserting a chunk SHALL end its open requests
without strikes. A busy rejection SHALL exclude that session for that chunk for
the retry backoff; a not-held or unknown-chunk rejection SHALL exclude it for
the rest of the want.

#### Scenario: trickling peer cannot stall fallback
- GIVEN the only holder of an urgent chunk sends one new fragment just before each progress timeout
- WHEN the urgent budget elapses
- THEN `Unavailable` is raised, and after the embedder inserts the verified chunk the request is cancelled, late fragments are waste, and the chunk is announced

#### Scenario: in-flight limits
- GIVEN many wanted chunks and one holder
- WHEN messages are polled
- THEN no more than the per-session limit of requests is open to that holder at once

#### Scenario: rejecting preferred peer
- GIVEN a fast peer that rejects every request as busy and a slower peer that serves
- WHEN the chunk is wanted
- THEN the slower peer serves it and the fast peer receives at most one request for that chunk per backoff

### Requirement: Bounded resources and per-session backpressure
Every peer-induced allocation SHALL be checked against a configured budget
before it is made: sessions, download and upload bytes, manifest transfers,
control output, request bookkeeping, availability state, wants and events.
Download and upload bytes SHALL be reserved per chunk against mesh-wide budgets
across all sessions and manifests, and a manifest whose chunk size exceeds
either budget SHALL be rejected when added. Output SHALL be pulled per session
so a blocked session does not hold back others; uploads SHALL be admitted and
built only when their session is polled, and an upload whose session stays
unpolled past the stall limit SHALL release its reservation and requeue, so a
polled contender acquires it first.

#### Scenario: one blocked session
- GIVEN one session the embedder does not poll and another it does
- WHEN both have pending output
- THEN the polled session completes its transfer

#### Scenario: blocked session holds the upload budget
- GIVEN a session whose uploads hold the whole upload reservation and which the embedder stops polling, and a blocked manifest upload
- WHEN a second session requests a chunk and a manifest and is polled
- THEN after the stall limit the second session acquires the released reservation and manifest slot before the stalled session can retake them

#### Scenario: chunk sizes at the budget boundary
- GIVEN default budgets
- WHEN a manifest with 16 MiB chunks is added, and then manifests with 256 KiB and 1 MiB chunks are wanted together
- THEN the 16 MiB manifest is rejected as too large (and accepted when both budgets are 16 MiB), and concurrent downloads never reserve more than the download budget

### Requirement: Bounded critical events
`Unavailable`, `StoreFailed`, `ManifestReceived`, `ManifestFailed` and
core-initiated `SessionClosed` SHALL never be dropped, and each SHALL occupy a
slot reserved before the work that produces it (the manifest slot, the session
slot, or the chunk's want entry, coalescing repeats per chunk) until it is
drained. An operation that needs a slot held only by undrained events SHALL
fail with an error naming that cause (`EventsPending`); the embedder rule is
"drain events before retrying". A chunk whose store write failed SHALL NOT be
downloaded again until that event is drained. Informational events MAY be
dropped when their queue is full and SHALL be counted.

#### Scenario: critical event under queue pressure
- GIVEN a full informational event queue
- WHEN an urgent want's deadline passes
- THEN `Unavailable` is still delivered

#### Scenario: repeated manifest failure without draining
- GIVEN one manifest slot and a peer that rejects manifest requests
- WHEN the embedder requests a manifest, it fails, and the embedder requests again without draining events
- THEN the second request fails with `EventsPending` and only one failure event is retained

#### Scenario: session churn without draining
- GIVEN sessions closed by protocol errors whose events are not drained
- WHEN the embedder opens sessions up to the session limit
- THEN `open_session` fails with `EventsPending` until events are drained

#### Scenario: repeated store failure
- GIVEN a wanted chunk whose store write fails
- WHEN time passes without draining events
- THEN one `StoreFailed` is pending and the chunk is not downloaded again until it is drained

### Requirement: Upload serving and accounting
The core SHALL serve requested chunks it holds that a known manifest lists,
within upload reservation, queue and optional rate limits, preferring sessions
that have uploaded more to it while serving any session waiting longer than
the aging limit. It SHALL count per session and in total: payload bytes up
(handed to the embedder), down, verified down (once per stored chunk) and
wasted (a subset of down, each received byte at most once), plus header bytes
separately and manifest bytes in parallel fields, for the life of the session
or mesh only. Once every polled message is delivered, a peer's bytes up to a
session SHALL equal that session's bytes down at the other peer.

#### Scenario: accounting matches transfer
- GIVEN a sync of a segment from A to B
- WHEN it completes and every polled message is delivered
- THEN A's bytes up to B equal B's bytes down from A, B's waste is zero, and B's verified bytes equal the chunk count times the chunk size

#### Scenario: accounting for a corrupt chunk
- GIVEN B fully receives a chunk from C that fails verification
- WHEN the request ends
- THEN B's down and waste from C each equal the chunk size, and verified bytes are zero

#### Scenario: accounting with a cancel or timeout
- GIVEN scripted traces where B's request ends by cancel, and by timeout, with fragments still in flight
- WHEN every polled message is delivered
- THEN A's bytes up equal B's bytes down, the fragments after the end are counted in B's waste exactly once, and every counter equals its value computed for the trace

### Requirement: Manifest exchange
A session SHALL advertise its newest manifest in Hello and later by Advertise.
The core SHALL fetch a manifest by id from a session, within a size limit and
the manifest slots, SHALL check the bytes hash to the requested id before
reporting them, and SHALL index a manifest only after verifying it with the
embedder's trusted key. It SHALL serve registered manifests from their signed
bytes.

#### Scenario: fetch a newer manifest
- GIVEN peer A on M2 and peer B on M1
- WHEN B sees A's advertisement and requests M2
- THEN B receives M2's bytes, verifies them with the trusted key, adds M2, and can then fetch M2's delta chunks from A

#### Scenario: wrong manifest for the requested id
- GIVEN a peer that answers a request for M2 with M1's valid signed bytes
- WHEN reassembly completes
- THEN the core reports `ManifestFailed` with a wrong-id reason and does not report the bytes as M2

### Requirement: Portable test suite
The crate SHALL build for `wasm32-unknown-unknown`, and the same test suite
SHALL pass natively and on `wasm32-unknown-unknown` under a wasm test runner.

#### Scenario: wasm test run
- GIVEN the crate's tests
- WHEN run natively and with `scripts/test-wasm.sh`
- THEN both pass with the same test count and the replay digest matches
