# fix-crawler-stale-response

> **ACTIVE BUILD**

**Rigor:** change

Authority: the ORCHESTRATE grant on indexer-7kz (run this whole intention;
delegated activation after preparation), recorded on `add-ingest-crawler`.

## Why
The Internet Archive scrape service can serve one query's body again for a
different `q`, and again for the next cursor, whenever `fields` and `count`
are unchanged. That body is internally sorted, so the page-order rule accepts
it. A `refresh` can then follow another crawl's cursor through the catalog,
and a `full` can publish another query's page. The shrink guard does not run
on a first publish.

## What
- Capability `ingest-crawler` (ADDED requirements on this change).
- Each scrape request sends the canonical field list plus a token of the
  query, the page index, and the attempt. `count` stays the page size.
  Rebuilding the URL inside the rejection loop is what changes the token.
- A page is rejected, retried, and never spooled when an item fails a
  checkable clause of the query. Checkable clauses are `mediatype`,
  `collection`, `identifier`, and an inclusive day range on
  `oai_updatedate`, `publicdate`, or `addeddate`. A date list matches when
  any parsed value falls inside the range.
- `*:*` has no checkable clause. The fields token is its protection. This
  change does not add a minimum record count.

## Impact
- Capabilities: ADDED requirements on `ingest-crawler` (no living spec to modify)
- ADRs: none

## User journey & surfaces
No new UI because the outcome is still the data directory an `index-server`
already serves. An operator runs the same `full` and `refresh` commands.
Working: a page whose items satisfy the checkable terms is spooled, and a
fresh fields token is what asks the origin for the next page. Failed: a page
from another query is not installed; the previous manifest stays, and the
checkpoint stays on the last accepted page. Empty: an empty item list with
no cursor is still the end of results. Off: the crawler is not running.

## Out of scope
- Garbage collection of packs a rewrite no longer lists (`indexer-4m3`).
- A minimum record count on first publish. The spike showed a fresh fields
  string avoids the stale body for `*:*`. The residual is stated in design.md.
- Editing `crates/index-server`, `crates/index-format`, or a mesh-transport crate.
- A live or large crawl. Tests stay on the fake server.
- Folding `add-ingest-crawler` or this change.
