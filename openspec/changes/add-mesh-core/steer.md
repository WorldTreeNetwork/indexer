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
