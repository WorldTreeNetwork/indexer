# Steer residue: add-mesh-core

## DECISION 3 (orchestrator) — 2026-12-01 — advise round 2 (A1–A5)

Raised by `reviews/2026-12-01-advise-r2.md`.

**A3 options** (byte admission vs chunk sizes up to 16 MiB):
(a) aggregate byte reservations across all active chunk downloads and uploads;
`add_manifest` rejects a manifest whose chunk size exceeds either the download
or the upload budget with `Err(ChunkTooLarge)` · (b) effective budget of at
least one chunk (silent overspend) · (c) fail requests at transfer time.

**Chose (a).** Nothing overspends, nothing queues forever. The memory formula
lists every retained category (per-session announced bitmap, upload pins,
per-digest bookkeeping and rounding). Tests: 16 MiB chunks and mixed-size
manifests at the budget boundary.

**A1, A2, A4, A5:** amend as the builder proposed (two-flag Hello; mesh-wide
version counter, empty-snapshot withdrawal, snapshot restart on mutation,
assembly/sync expiry, eventual convergence; reason-specific reject handling;
upload stall release, critical events never dropped, exact accounting for fixed
traces). Apply the reader's non-blocking notes: validate the peer's Hello upper
bound; say how the adapter learns the current send bound; replay-window wording.

**Tripwire.** A1, A2 (and R1–R3 before them) exist only because the core
tolerates loss, duplication and reordering. Both transports this campaign
builds (WebRTC data channels in default mode, QUIC streams) give reliable,
ordered, whole-message delivery per session. If round 3 sends the change back
on anything rooted in loss, duplication or reordering (handshake termination,
availability convergence, replay), the builder does not patch it again: it
returns to the orchestrator, and the contract switches to requiring reliable
ordered delivery per session, deleting those state machines. So the
loss-tolerance machinery stays in its own design sections, and the A3–A5
answers must not depend on it.

To undo: the loss-tolerant sections can be removed in a later change if the
reliable-delivery contract is adopted; wire types 0x02–0x05 would then shrink to
one snapshot + delta pair.

## DECISION 4 (orchestrator) — 2026-12-01 — advise round 3 (B1, B2)

Raised by `reviews/2026-12-01-advise-r3.md`. B1 (lost withdrawal never
converges) is rooted in loss, so the DECISION 3 tripwire fired.

**Options:** (a) keep patching loss tolerance · (b) require reliable, ordered,
whole-message delivery per session.

**Chose (b).** Both transports in this campaign provide it (WebRTC data channel
default mode, QUIC stream), and three review rounds of defects came from the
alternative. Reconciled as: one Hello each way, immutable parameters; one
snapshot per digest then in-order deltas, withdrawal as a single empty
snapshot; HaveSummary, HaveSync, versions and base checks removed; request ids
strictly increasing per session in place of the replay window. Kept:
request-kind and root binding, terminal cleanup, whole-chunk verification,
timeouts, urgent HTTP fallback, budgets, A3–A5. Non-loss rules from the removed
sections are carried over; the convergence claim is qualified by adapter
polling. The transport obligation is a spec requirement on the embedder
(WebRTC `ordered: true`, no `maxRetransmits`/`maxPacketLifeTime`; QUIC one
bidirectional stream per session, u32 length prefix, no datagrams). Ordering
violations are protocol errors and tested. Wire types renumbered without
holes, still v1.

**B2:** as the builder proposed — critical events occupy reserved slots
(manifest slot, session slot, per-chunk want entry with coalescing, `max_wants`);
refusals name the cause (`EventsPending`) under one documented rule, "drain
events before retrying"; fixed term in the memory formula; three never-drained
tests plus the stalled-upload admission test.

**Cost to undo:** high once mesh-transport is built on it.

## DECISION 6 (orchestrator) — 2026-12-01 — advise round 4 (C1, C2)

Raised by `reviews/2026-12-01-advise-r4.md`.

**C1 options:** (a) an acquisition phase that tolerates the tail of a paged
snapshot begun while the digest was unknown · (b) single-message snapshots,
with a segment size limit enforced at `add_manifest`.

**Chose (b).** It deletes the state the defect lives in (assembly, contiguity,
mutation between pages), and the limit is far above any segment this format
builds by default: a 4M-entry segment is ~2,000 chunks at 256 KiB (265-byte
bitmap) and ~34,000 at the 16 KiB minimum (~4.2 KiB). A snapshot is one whole
message that fits the 16 KiB floor; `add_manifest` returns
`Err(SegmentTooLarge)` above 130,776 chunks per segment (computed from the
37-byte bitmap snapshot header). Deltas for a digest with an outstanding
HaveRequest stay ignored; a delta with neither snapshot nor outstanding request
stays a protocol error.

**To undo:** add paging in a later protocol version.

**C2:** as the builder proposed — `down` counts every received payload byte,
`wasted` is a subset, `A.up(B) == B.down(A)` once delivered (manifests in
parallel fields), exact-counter traces for a fully received corrupt chunk and a
transfer cut off by cancel or timeout. All round-4 non-blocking notes applied
(bit order and padding, delta index bounds, `insert_chunk` store failure as an
error not an event, pending core close survives `close_session`, two flags per
want entry, obsolete task wording).
