# Steer residue: add-index-format

## DECISION 1 (orchestrator) — 2026-12-01 — compaction ranges and segment sequences

Raised by advise round 2, R2-B (`reviews/2026-12-01-advise-r2.md`): compaction
of any contiguous run conflicts with "segment seq strictly ascending, never
reused".

Options: (a) compaction only of a newest-suffix run · (b) any contiguous run
with renumbering of retained newer segments · (c) full compaction only.

Chose (a). Compaction is supported only for a run that ends at the newest
segment (a suffix of the manifest's segment list; the whole list is the full
case). Replacement segments are appended with fresh seqs above the current
maximum. Tombstones are dropped only when the run starts at the oldest
segment (full compaction). Any other range is rejected by `compact` with a
typed error. "Never reused" is a publisher-side writer invariant; readers
enforce strictly ascending seqs within a manifest plus `check_successor`
against the parent, and the contract says so.

Why: nothing is newer than a suffix, so replacement can never resurrect a
superseded record; sequence rules and `s{seq}/c{index}` torrent paths stay
stable; no byte-format change. It covers the expected use (daily deltas,
periodic delta roll-up, rare full rebuild).

Known consequence, to state in design.md: space held by superseded base
entries is reclaimed only by full compaction, and a full compaction re-cuts
the base segments, so most chunk ids change and replicas re-fetch most of the
index. Mid-list or leveled compaction is a later change, not this one.

To undo: widen the accepted range in a later change; the on-disk format does
not change, but downstream lanes that assume suffix-only would need a re-read.

## R2-A (orchestrator) — no fork

`SegmentBuilder::new(cfg, seq, &mut sink)`; `push` emits record chunks as they
fill; sink errors propagate unchanged; already-emitted chunks stay (content
addressed); a failed build returns no descriptor; compaction uses the same
builder. Tests: a chunk observed before `finish`; sink failure.

## Non-blocking notes from round 2 — apply all four

Scale figures labelled unmeasured; Unicode table version documented; optional
manifest torrent file may span several pieces with only its last piece short;
"full chunk set" means a complete replica, not a precondition for querying.
