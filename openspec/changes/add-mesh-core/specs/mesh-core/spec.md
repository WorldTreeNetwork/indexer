## ADDED Requirements

### Requirement: Sans-IO core
The mesh core SHALL be a state machine with no threads, timers, sockets,
randomness or async of its own. Time SHALL be passed in as monotonic
milliseconds, entropy as a seed at construction, inbound messages as bytes;
outbound messages, events and the next deadline SHALL be polled. Given the
same seed, configuration, inputs and times, it SHALL produce the same outputs.

#### Scenario: deterministic replay
- GIVEN two meshes built with the same seed, manifests and store contents
- WHEN they receive the same calls with the same times and bytes
- THEN they emit identical messages and events

### Requirement: Bounded message protocol
Every mesh message SHALL fit in one transport message of at most the
session's `max_message`: 16 KiB by default and minimum, negotiated by Hello
to the smaller of both sides, never above 1 MiB. The codec SHALL use
shortest-form varints and SHALL treat malformed, oversized or unknown
non-extension messages as protocol errors that close the session; extension
types 0x40–0xff SHALL be ignored.

#### Scenario: codec round-trip and limits
- GIVEN every message type
- WHEN encoded and decoded
- THEN it round-trips, and no encoded message exceeds the session limit

#### Scenario: malformed input closes the session
- GIVEN a session
- WHEN it receives a truncated message, an overlong varint, trailing bytes, an oversized message, or an unknown type below 0x40
- THEN the session is closed with a protocol-error reason and the mesh keeps serving other sessions

### Requirement: Tolerant delivery
The core SHALL NOT require ordered or reliable delivery: it SHALL accept
messages in any order, ignore duplicates, and recover from lost messages by
timeout and re-request. It SHALL require only that a delivered message is
whole and unmodified.

#### Scenario: reordered and duplicated fragments
- GIVEN a chunk download whose Data fragments arrive reversed and with duplicates
- WHEN the last missing fragment arrives
- THEN the chunk verifies and is stored once

#### Scenario: lost fragment
- GIVEN a chunk download where one Data fragment is dropped
- WHEN the request timeout passes
- THEN the request is cancelled and the chunk is fetched again and stored

### Requirement: Verified chunks only
A downloaded chunk SHALL be verified whole against a known manifest (exact
length, BEP 52 root, SHA-1) before it is stored or announced. A chunk that
fails SHALL be dropped, reported, counted against the sending session, and
fetched elsewhere; a session reaching the corruption limit SHALL be banned.

#### Scenario: two in-memory peers sync a segment and reject a corrupted chunk
- GIVEN peer A holding every chunk of a segment, peer B holding none, and peer C holding the same chunks with one corrupted
- WHEN B wants every chunk and exchanges messages with A and C in memory
- THEN B ends with every chunk, each verifying against the manifest, the corrupted bytes are never stored, B reports the corruption from C, and lookups through an `index_format::Index` over B's store succeed

### Requirement: Have-maps by segment, store by chunk id
The local holding SHALL be a set of chunk ids. Have-maps on the wire SHALL be
per segment digest (SHA-256 over a domain prefix and the segment's chunk
roots), as paged bitmaps or index lists, whichever is smaller, each under the
message limit. Have-maps for unknown digests SHALL be ignored. Requests SHALL
name chunk roots.

#### Scenario: sparse have-map is small
- GIVEN a peer holding 40 chunks of a 2,000-chunk segment
- WHEN it opens a session
- THEN its have-map for that segment is sent as an index list smaller than the bitmap

#### Scenario: peers on different manifest versions
- GIVEN peer A on manifest M1 and peer B on its successor M2 that appends a delta segment
- WHEN B wants a chunk of a base segment both manifests share
- THEN A serves it and B stores it, and A ignores B's have-map for the delta segment it does not know

### Requirement: Request scheduling
The core SHALL schedule wanted chunks urgent first, then background rarest
first, to eligible sessions advertising them, within per-session and total
in-flight limits, choosing higher measured throughput with seeded tie-breaks.
It SHALL cancel and reschedule timed-out requests and SHALL raise
`Unavailable` for an urgent chunk no session can supply within the configured
delay, so the embedder can fall back to the HTTP seed and insert the chunk.

#### Scenario: unavailable falls back
- GIVEN no session advertises a wanted urgent chunk
- WHEN the unavailable delay passes
- THEN `Unavailable` is raised once, and after the embedder inserts the verified chunk it is announced to sessions

#### Scenario: in-flight limits
- GIVEN many wanted chunks and one holder
- WHEN messages are polled
- THEN no more than the per-session limit of requests is open to that holder at once

### Requirement: Upload serving and accounting
The core SHALL serve requested chunks it holds and a known manifest lists,
within upload concurrency, queue and optional rate limits, preferring
sessions that have uploaded more to it. It SHALL count, per session and in
total, bytes up, bytes down, verified bytes down and wasted bytes, for the
life of the session or mesh only.

#### Scenario: accounting matches transfer
- GIVEN a sync of a segment from A to B
- WHEN it completes
- THEN A's bytes up to B equal B's bytes down from A, and B's verified bytes equal the chunk count times the chunk size

### Requirement: Manifest exchange
A session SHALL advertise its newest manifest in Hello. The core SHALL fetch a
manifest by id from a session on request, within a size limit, and hand the
bytes to the embedder; it SHALL index a manifest only after verifying it with
the embedder's trusted key.

#### Scenario: fetch a newer manifest
- GIVEN peer A on M2 and peer B on M1
- WHEN B sees A's Hello and requests M2
- THEN B receives M2's bytes, verifies them with the trusted key, adds M2, and can then fetch M2's delta chunks from A

### Requirement: Portable test suite
The crate SHALL build for `wasm32-unknown-unknown`, and the same test suite
SHALL pass natively and on `wasm32-unknown-unknown` under a wasm test runner.

#### Scenario: wasm test run
- GIVEN the crate's tests
- WHEN run natively and with `scripts/test-wasm.sh`
- THEN both pass with the same test count
