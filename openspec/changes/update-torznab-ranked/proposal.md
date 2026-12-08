# update-torznab-ranked

> **ACTIVE BUILD**

**Rigor:** architecture

Bead: `indexer-7nd.3`. Authority: `orchestrate` on intention `indexer-7nd`
(2026-12-08); orchestrator DECISION 1 and DECISION 2 (`steer.md`) settle the
direction. Bounds: engine stays in `index-server`; no signed-format change;
no deploy.
Depends on `add-ranked-title-search` (landed, not folded): fold that first,
its "Ranked title index" requirement defines "ready".

## Why
Torznab search is still the title scan: identifier order, a 1,000-match
window and lower-bound totals, while `/v1/search` is ranked and exact.
Automation clients take the first results, so identifier order picks poorly.

## What
- Torznab `q` searches answer from the ranked title index when one is
  published: relevance order, exact total, paging up to
  `--search-max-depth`.
- `cat` becomes a filter inside the index query, mirroring the category
  table, so totals stay exact.
- No index, or `--search off`: today's scan, unchanged.
- Query and hydration code is shared with `/v1/search`, not copied.
- Capability touched: `serve-torznab`.

## Impact
- Capabilities: serve-torznab MODIFIED 2.
- ADRs: none beyond the one `add-ranked-title-search` adds.
- Index format unchanged (`mediatype` and `collections` are already
  indexed), so no rebuild on upgrade.
- Matching changes on the ranked path: English stemming, and identifier
  components match as well as titles.

## User journey & surfaces
No new UI because this changes the order, totals and paging of the existing
Torznab feed that Prowlarr and similar clients already read. Caps and item
elements are unchanged. Not ready or off: the feed is today's.

## Out of scope
- Exact infohash or identifier lookup in Torznab (today there is none).
- Season, episode or id parameters; caps changes.
- `/v1/search` behaviour.
