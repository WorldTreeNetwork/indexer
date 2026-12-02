## ADDED Requirements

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

### Requirement: Bounded messages and directional limits
Each side SHALL fix at session open the largest message it accepts (at least
16 KiB, at most 1 MiB, no more than the transport's capacity) and SHALL send
no message larger than the peer's declared limit, or 16 KiB before the peer's
Hello, and SHALL reject a peer limit outside 16 KiB–1 MiB. Hello SHALL be
resent until the peer acknowledges that it holds ours; a Hello SHALL be
answered only when it says the sender does not yet know we hold its Hello, so
handshake traffic stops after the last acknowledgement is delivered. Later
Hellos SHALL NOT change session parameters. The codec SHALL use shortest-form
varints and SHALL treat malformed, oversized or unknown non-extension messages
as protocol errors that close the session; extension types 0x40–0xff SHALL be
ignored. Framing on stream transports SHALL be a u32 big-endian length
checked against the receiver's limit before buffering.

#### Scenario: asymmetric Hello
- GIVEN peers that both accept 1 MiB, where A's first Hello is lost and B's arrives
- WHEN B sends Data before A's resent Hello arrives
- THEN every message B sends is at most 16 KiB until it has A's Hello, and no message exceeds the receiver's limit in any delivery order

#### Scenario: lost final acknowledgement
- GIVEN a handshake whose last acknowledging Hello is lost
- WHEN later messages are delivered without loss
- THEN both sides become done and stop sending Hello

#### Scenario: malformed input closes only that session
- GIVEN a session
- WHEN it receives a truncated message, an overlong varint, trailing bytes, an oversized message, a misaligned fragment, or an unknown type below 0x40
- THEN that session is closed with a protocol-error reason and other sessions continue

### Requirement: Tolerant delivery and request identity
The core SHALL NOT require ordered or reliable delivery. Request ids SHALL be
unique for the life of a session. Late, duplicate or wrong-kind replies SHALL
be counted as waste and SHALL NOT affect other requests or earn strikes.
Servers SHALL ignore requests whose id was already seen or lies below a
bounded per-session window, and requests whose cancel arrived first; unseen
ids inside the window SHALL be admitted.

#### Scenario: reordered and duplicated fragments
- GIVEN a chunk download whose Data fragments arrive reversed and with duplicates
- WHEN the last missing fragment arrives
- THEN the chunk verifies and is stored once

#### Scenario: lost fragment
- GIVEN a chunk download where one Data fragment is dropped
- WHEN the progress timeout passes
- THEN the request is cancelled and the chunk is fetched again and stored

#### Scenario: delayed reply after a new request
- GIVEN a timed-out request for chunk X followed by a new request for chunk Y
- WHEN X's delayed Data and Reject arrive
- THEN Y's download is unaffected and no strike is recorded

#### Scenario: duplicate and cancel-first requests
- GIVEN a server session
- WHEN it receives the same Request twice, and a Cancel before its Request
- THEN it uploads the first chunk once and the cancelled one not at all

### Requirement: Verified chunks only
A downloaded chunk SHALL be verified whole against a known manifest (exact
length, BEP 52 root, SHA-1) before it is stored or announced. A failed chunk,
conflicting overlap or changed total SHALL end the request, raise a corruption
event, add a strike, exclude that session for that chunk, and reschedule; a
session reaching the corruption limit SHALL be banned for its lifetime.

#### Scenario: two in-memory peers sync a segment and reject a corrupted chunk
- GIVEN peer A holding every chunk of a segment, peer B holding none, and peer C holding the same chunks with one corrupted
- WHEN B wants every chunk and exchanges messages with A and C in memory
- THEN B ends with every chunk, each verifying against the manifest, the corrupted bytes are never stored, B reports the corruption from C, and lookups through an `index_format::Index` over B's store succeed

### Requirement: Versioned availability by segment
The local holding SHALL be a set of chunk ids. Availability on the wire SHALL
be per segment digest with a version drawn from one mesh-wide increasing
counter on every local change (so a removed and re-added digest is newer than
any earlier state), withdrawn by an empty snapshot at a new version, as
snapshots (index list or paged bitmap), deltas from a stated base version, and
periodic summaries; receivers SHALL apply deltas only on their base, ignore
stale state, and resync on gaps or summaries ahead of them; a snapshot whose
version changes mid-stream SHALL restart at the new version, and incomplete
snapshots and unanswered resyncs SHALL expire and be retried. Unknown digests
SHALL be remembered (bounded) and resynced after a manifest defining them is
added. Requests SHALL name chunk roots.

#### Scenario: sparse availability is small
- GIVEN a peer holding 40 chunks of a 2,000-chunk segment
- WHEN it opens a session
- THEN its availability for that segment is sent as an index list smaller than the bitmap

#### Scenario: convergence after loss and reordering
- GIVEN a holder whose initial snapshot is lost, whose later deltas arrive reversed around an eviction, and whose old snapshot arrives after a delta
- WHEN summaries and resyncs run with a loss-free window after the last change
- THEN the receiver's view equals the holder's latest version

#### Scenario: removal and re-addition
- GIVEN a holder that removes a manifest, changes holdings, and adds it again, with pre-removal messages delayed
- WHEN all messages are delivered
- THEN the receiver's view equals the holder's current holdings and the delayed messages are ignored as stale

#### Scenario: peers on different manifest versions
- GIVEN peer A on manifest M1 and peer B on its successor M2 that appends a delta segment, on an open session
- WHEN B wants a base-segment chunk, and later A adds M2 and wants a delta chunk
- THEN A serves B the base chunk, and after adding M2 A resyncs B's delta segment and fetches the delta chunk without a new session

### Requirement: Scheduling and urgent fallback
The core SHALL schedule wanted chunks urgent first, then background rarest
first, to eligible sessions within per-session and byte-budget in-flight
limits, choosing higher measured throughput with seeded tie-breaks. A request
SHALL fail on no new coverage within the progress timeout or at its absolute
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
before it is made: sessions, download and upload bytes, fragment coverage,
manifest transfers, control output, request bookkeeping, availability state,
and events. Download and upload bytes SHALL be reserved per chunk against
mesh-wide budgets across all sessions and manifests, and a manifest whose chunk
size exceeds either budget SHALL be rejected when added. Output SHALL be pulled
per session so a blocked session does not hold back others; upload data SHALL
be built at poll time, and an upload whose session stays unpolled past the
stall limit SHALL release its reservation and requeue. Critical events
(unavailable, session closed, manifest received or failed, store failed) SHALL
never be dropped; informational events MAY be dropped and counted.

#### Scenario: hostile fragments and floods stay bounded
- GIVEN a peer sending tiny misaligned fragments, changing totals, many requests and many availability pages
- WHEN the core processes them
- THEN memory stays within the configured budget and the session is closed or its requests failed as specified

#### Scenario: one blocked session
- GIVEN one session the embedder does not poll and another it does
- WHEN both have pending output
- THEN the polled session completes its transfer

#### Scenario: blocked session holds the upload budget
- GIVEN a session whose uploads hold the whole upload reservation and which the embedder stops polling
- WHEN a second session requests a chunk
- THEN after the stall limit the reservation is released and the second session is served

#### Scenario: chunk sizes at the budget boundary
- GIVEN default budgets
- WHEN a manifest with 16 MiB chunks is added, and then manifests with 256 KiB and 1 MiB chunks are wanted together
- THEN the 16 MiB manifest is rejected as too large (and accepted when both budgets are 16 MiB), and concurrent downloads never reserve more than the download budget

#### Scenario: critical event under queue pressure
- GIVEN a full informational event queue
- WHEN an urgent want's deadline passes
- THEN `Unavailable` is still delivered

### Requirement: Upload serving and accounting
The core SHALL serve requested chunks it holds that a known manifest lists,
within upload concurrency, queue and optional rate limits, preferring sessions
that have uploaded more to it while serving any session waiting longer than
the aging limit. It SHALL count per session and in total: payload bytes up
(handed to the embedder), down, verified down (once per stored chunk) and
wasted, plus header bytes separately, for the life of the session or mesh only.

#### Scenario: accounting matches transfer
- GIVEN a lossless sync of a segment from A to B
- WHEN it completes
- THEN A's bytes up to B equal B's bytes down from A, and B's verified bytes equal the chunk count times the chunk size

#### Scenario: accounting under loss and duplication
- GIVEN a scripted trace with dropped and duplicated fragments
- WHEN the sync completes
- THEN every counter equals its value computed for that trace, each received byte counts as waste at most once, and verified bytes are counted once per chunk

### Requirement: Manifest exchange
A session SHALL advertise its newest manifest in Hello. The core SHALL fetch a
manifest by id from a session, within a size limit and one at a time, SHALL
check the bytes hash to the requested id before reporting them, and SHALL index
a manifest only after verifying it with the embedder's trusted key. It SHALL
serve registered manifests from their signed bytes.

#### Scenario: fetch a newer manifest
- GIVEN peer A on M2 and peer B on M1
- WHEN B sees A's Hello and requests M2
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
