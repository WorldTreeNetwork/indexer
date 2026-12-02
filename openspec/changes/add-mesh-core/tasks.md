# Tasks

- [x] Crate `crates/mesh-core` depending on `index-format`; no threads/timers/sockets/randomness in the core
- [x] Wire codec: eleven v1 messages (renumbered, DECISION 4), shortest-form varints, size limits, malformed-input rejection
- [x] Manifest registry: verify with trusted key, segment digests, root → (digest, index) locations
- [x] Local have-set by chunk id; have-map messages (one whole bitmap or index list; `SegmentTooLarge` above 130,776 chunks)
- [x] Sessions: open/close, Hello negotiation, remote have-maps, protocol errors close the session
- [x] Download: contiguous fragment reassembly, verification, store insert, corruption strikes and ban
- [x] Upload: request queue, round-robin weighted by reciprocity, concurrency cap, optional rate limit, lazy fragmenting in `poll_transmit`
- [x] Scheduler: urgent/background, rarest-first, peer choice, in-flight caps, timeouts, cancel, re-request, `Unavailable`
- [x] Accounting: per-session and total up/down/verified/wasted bytes
- [x] Manifest exchange: request, fragmented data, size cap, `ManifestReceived`
- [x] Tests: codec round-trip and malformed input; two in-memory peers sync a segment; corrupted chunk rejected and re-fetched; ordering violations as protocol errors; peers on different manifest versions; scheduling and timeouts; accounting; manifest exchange
- [x] Handshake: one Hello each way, directional limits, `send_limit`, immutable parameters, self-connection, Advertise
- [x] Availability: single-message snapshot then in-order deltas, empty-snapshot withdrawal, HaveRequest on adoption; withdrawal-without-readd test
- [x] Requests: strictly increasing ids, kind/root/total binding, cancel crossing completion; late-reply test
- [x] Liveness: progress timeout, request lifetime, urgent budget, insert race; trickle and advertisement-churn tests
- [x] Budgets: sessions, download/upload bytes, manifest transfer, control output, events; hostile-input tests
- [x] Per-session `poll_transmit`, `sessions_with_output`; blocked-session test; accounting conservation traces
- [x] Manifest exchange: requested-id binding, serving from signed bytes, removal cleanup; wrong-id test
- [x] Replay trace digest pinned and equal native/wasm
- [x] Same suite on wasm32-unknown-unknown via wasm-bindgen-test (Node); `scripts/test-wasm.sh`
- [x] Architecture review accept from an other-family reader (protocol blast)

## Owed from architecture review 2026-12-01

- [x] R1: Amend Hello negotiation for asymmetric loss/reordering, safe directional size limits, retry/duplicate rules and handshake trace tests (reviews/2026-12-01-advise.md).
- [x] R2: Amend have-map reconciliation for lost/reordered snapshots and deltas, bounded paging, and re-advertisement after manifest adoption; add convergence scenarios.
- [x] R3: Amend session-lifetime request identity, duplicate/type binding, reordered cancellation and terminal cleanup; add late-packet and idempotence scenarios.
- [x] R4: Amend urgent fallback and request lifetime with finite progress budgets, exact episode resets, corruption exclusion and HTTP-insert race handling; add adversarial liveness scenarios.
- [x] R5: Amend aggregate memory/admission budgets for manifests, fragment metadata, events, uploads and request bookkeeping, including maximum chunk sizes and cleanup; add resource-bound scenarios.
- [x] R6: Amend transport framing/capacity ownership, per-session backpressure and output acceptance, plus precise accounting semantics; add blocked-session and loss/duplicate scenarios.
- [x] R7: Amend manifest exchange with requested-ID binding, fixed-total/overlap rules, terminal retry/failure ownership and signed-byte serving lifecycle; add wrong-ID and loss scenarios.

## Owed from architecture review round 2 2026-12-01

- [x] A1 (R1): Complete Hello retry/ack behavior after a lost final acknowledgement; test eventual handshake quiescence (reviews/2026-12-01-advise-r2.md).
- [x] A2 (R2): Preserve availability generations across digest removal/re-addition; define withdrawal, partial-snapshot retry and mutation during paging; correct convergence timing and add focused traces.
- [x] A3 (R5): Define aggregate byte admission and over-budget chunk behavior for downloads/uploads, including 16 MiB and mixed-size chunks; include announced bitmaps, upload pins and registry-dependent metadata in the resource formula.
- [x] A4 (R4): Restore reason-specific rejection backoff/rescheduling; test that a repeatedly rejecting preferred peer cannot starve a serving peer or create an immediate retry loop.
- [x] A5 (R6): Prevent blocked sessions retaining all upload reservations indefinitely; preserve observable critical events under event-queue pressure; correct loss/duplication accounting assertions and add adapter-facing traces.

Answered in design.md `[A1]`–`[A5]` per steer.md DECISION 3. Tests owed at act:

- [x] A1: superseded by DECISION 4 (one Hello each way; no acknowledgement)
- [x] A2: remove/re-add with changed holdings (loss and paging traces superseded by DECISIONS 4 and 6)
- [x] A3: 16 MiB manifest rejected under default budgets, accepted with 16 MiB budgets; mixed 256 KiB / 1 MiB manifests at the download budget boundary
- [x] A4: preferred peer rejecting busy repeatedly, slower peer serves; at most one request per backoff to the rejecter
- [x] A5: blocked session holding the whole upload reservation and a blocked manifest upload while a second session is served; full informational event queue when the urgent deadline fires; exact accounting counters for scripted corrupt, cancel and timeout traces (C2)
- [x] Hello `max_recv` above 1 MiB or below 16 KiB is a protocol error; `send_limit(sid)` before and after Hello

## Owed from architecture review round 3 2026-12-01

- [x] B1 (A2; rooted in loss, not requiring duplication/reordering): Resolve the lost-withdrawal convergence gap. Per DECISION 3, return to the orchestrator for the reliable-ordered-delivery contract switch; reconcile withdrawal semantics and tests, preserving non-loss invariants (reviews/2026-12-01-advise-r3.md).
- [x] B2 (A5; not rooted in loss, duplication or reordering): Bound retained critical events with explicit reservation/admission or coalescing rules, including undrained ManifestFailed, session churn and repeated store failures; account for retained state and add no-drain tests while preserving observable fallback and terminal outcomes (reviews/2026-12-01-advise-r3.md).

Answered per steer.md DECISION 4 (reliable ordered delivery; B2 event slots). Tests owed at act:

- [x] Ordering violations close the session: non-increasing request id, delta without snapshot, second Hello, non-contiguous fragment
- [x] B1: withdrawal without re-add empties the receiver's view
- [x] B2: repeated manifest failure without draining → `EventsPending`; session churn without draining; repeated store failure → one pending event, no re-download
- [x] Stalled upload as admission test: polled contender acquires the released reservation and manifest slot first

## Owed from architecture review round 4 2026-12-01

- [x] C1: Define availability acquisition while HaveRequest is outstanding so adoption after an ignored first snapshot page tolerates the in-flight tail without closing an honest session; pin acquisition completion and strict-contiguity boundaries, and test adoption plus removal/re-addition between pages under reliable ordered delivery (reviews/2026-12-01-advise-r4.md).
- [x] C2: Reconcile down/wasted counter definitions with the conservation equation for chunk and manifest payloads; align design and delta, and add exact-counter traces for corrupt completion and partial cancellation/timeout (reviews/2026-12-01-advise-r4.md).

Answered per steer.md DECISION 6 (C1: single-message snapshots, `SegmentTooLarge`) and C2 as proposed. Tests owed at act:

- [x] C1: adoption after an ignored snapshot with deltas in flight and a late HaveRequest; the removal/re-addition variant; session stays open and converges
- [x] Segment limit: 130,777 chunks → `SegmentTooLarge`; 130,776 accepted, bitmap snapshot exactly 16,384 bytes
- [x] C2: exact counters for a fully received corrupt chunk, a cancel and a timeout with fragments in flight, a wrong-kind reply, a wrong-id manifest; `up == down` after delivery
- [x] Codec: bit order and padding fixtures; out-of-range delta index is a protocol error

Landed in `crates/mesh-core`: 38 tests (`tests/mesh.rs`) pass natively and on wasm32-unknown-unknown under wasm-bindgen-test-runner 0.2.130 in Node (`scripts/test-wasm.sh`); replay digest pinned and equal on both.
