# steer update-torznab-ranked

**When.** 2026-12-08
**Depth.** lean
**By.** orchestrator, under the `orchestrate` grant on `indexer-7nd`

## Decided
- DECISION 1 (orchestrator): Torznab uses the ranked index when ready:
  relevance order, exact `total`, `offset`/`limit` paging within
  `--search-max-depth`; scan fallback, caps and item attributes unchanged.
- DECISION 2 (orchestrator): `cat` filters inside the index query, mirroring
  `torznab::categories`; a test keeps the two in step. Not scan-on-`cat`
  (clients nearly always send `cat`), not a post-filter (breaks exact
  totals).
- (orchestrator) "Ready" is any published index, under the stale rules of
  `add-ranked-title-search` decision 7.
- (orchestrator) Stemming and identifier-part matching as in `/v1/search`.
- (orchestrator) Past the depth: no items, exact total,
  `X-Torznab-Truncated: depth`.
- (orchestrator) `limit=0` reports the exact total on the ranked path.
- (orchestrator) A stale hit whose categories no longer match `cat` is
  dropped; the page is not refilled.
