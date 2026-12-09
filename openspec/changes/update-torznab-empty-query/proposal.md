# update-torznab-empty-query

> **ACTIVE BUILD**

**Rigor:** architecture

Bead: `indexer-jqr`. Authority: GRANT on `indexer-a16` (human, 2026-12-08:
orchestrate the open beads). This node is inside that goal. Bounds: no
production writes, no push from this lane, no item-link change.

## Preparation

Upstream: living `openspec/specs/serve-torznab/spec.md` (Search limits: an
empty query returns zero items and reads nothing) and DECISION 3 on
`indexer-a16`. The bead text says to add an enumeration API to
index-format. That reading is superseded: the catalogue record has no date,
and DECISION 3 says 'latest' is the newest catalogue segment, read from the
ranked index, with zero items when that index is not published. No new
dependency. `update-torznab-search-modes` (indexer-8vq, landed in
`8583c79`, not folded) leaves every empty search at zero items on purpose
and does not edit this requirement. Round 1 advise
(`reviews/2026-12-08-advise.md`) sent back the claim that an empty typed
search is not RSS. Checked against current develop: Sonarr
`GetRecentRequests` sends `t=tvsearch` with an empty parameter string when
tv-search is advertised, and Radarr's sends `t=movie` the same way. The
choice here is to serve those from the edition feed inside the function's
family, not to leave direct Sonarr and Radarr failing.

## Why

An indexer test and an RSS poll send no query text. Prowlarr's own test
sends `t=search` with no `q`, and Prowlarr rewrites a typed request that
has no id, season or episode into `t=search`. Sonarr, when the caps
advertise tv-search, sends `t=tvsearch&cat=...` with no `q` for RSS and
uses that same request as its indexer test. Radarr sends `t=movie&cat=...`
with no `q` when movie-search is advertised. This server advertises both.
All of those requests are a valid feed with zero items today, so the test
reports no results and polling yields nothing.

## What

- When a ranked index is published, an empty search (`t=search` or a typed
  function, no Torznab tokens) returns a bounded page of that index, newest
  catalogue segment first. A typed function stays inside its category
  family, intersected with `cat`.
- An empty intersection, and any empty search with no published reader,
  stays an empty feed and reads nothing.
- `cat`, `limit`, `offset` and the ranked depth limit apply as they do for
  a ranked title search.
- The channel description of a response answered from the edition feed
  says the order is by
  catalogue edition, not upload date.
- Capability touched: `serve-torznab`.

## Impact

- Capabilities: MODIFIED `serve-torznab` (Search limits).
- ADRs: none. No schema change. `F_SEQ` is already a fast field on each
  ranked document.

## User journey & surfaces

No new UI because the outcome is the existing Torznab feed at `GET /api`.
An indexer test or RSS poll with no query text gets items when ranked
search is on: `t=search` for Prowlarr, `t=tvsearch` for Sonarr, `t=movie`
for Radarr, each inside the categories that request already sends. It
still gets an empty feed when search is off or the index is not built yet.
`t=tvsearch` has items only when the catalogue has movies in a television
collection.
A title search and `/v1/search` are unchanged.

## Out of scope

- An enumeration API on index-format (DECISION 3 forbids it).
- Empty `/v1/search` (it stays zero items).
- Upload dates, or treating one shared segment sequence as a failure.
- Item XML, magnets and the Archive `.torrent` link.
- `crates/index-server/src/ranked/indexer.rs` (another lane).
- New Torznab parameters.
