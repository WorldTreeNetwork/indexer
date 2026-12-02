# Steer residue: add-serve-torznab

## DECISION 5 (orchestrator) — 2026-12-01 — what a Torznab search's work bound covers

Raised by advise round 2, R2-A (`reviews/2026-12-01-advise-r2.md`): the round-1
amend claimed a bound on cache-hit decoding and record materialization (a
formula and "about a second of CPU") that the landed index-format code does
not support: shadowed candidates are materialized without limit
(`SegMatches::next`), segments are primed and advanced regardless of the
output limit, and other requests (including unbudgeted point lookups) refill
the shared cache during a search.

Options: (a) delete the formula and the CPU claim; state exactly what is
bounded (pack reads per search, the output window, executing searches,
queued searches) and that cache-hit decoding, shadowed candidates, segment
priming/advancement and cache population by other requests are not bounded
by those knobs and can scale with the index; track a tight bound as an
index-format follow-up · (b) add a visit-counting bounded search API to
index-format before Torznab lands (another lane's landed crate; blocks this
node).

Chose (a). Follow-ups filed by the orchestrator: `indexer-pb1` (index-format
`search_title_bounded(q, limit, max_chunk_visits)` with partial results) and
`indexer-jqr` (latest-items feed for an empty Torznab query).

To undo: adopt `indexer-pb1` and switch the search to it; the HTTP contract
(headers, empty-feed policy) does not change.
