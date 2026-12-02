# add-ingest-crawler

> **ACTIVE BUILD**

**Rigor:** change

## Why
The index format and the HTTP server can store and serve a signed segment
directory, and nothing fills one. A crawl of the Internet Archive is about
13,000 scrape pages and ~19.5 GB of index (FACT 4). It has to survive being
killed, stay inside a memory budget, and publish only through
`index_server::store::Publisher` (FACT 12, DECISION 2).

## What
- New crate `crates/index-crawler` (package `index-crawler`, lib
  `index_crawler`, binary `index-crawler`). It depends on `index-server` as a
  library and does not edit that crate. Commands: `full`, `refresh`, `rollup`.
- `full` scrapes a query (default `*:*`) into durable pages, externally sorts
  with a bounded heap, and publishes a complete base. `refresh` scrapes the
  same query restricted by `oai_updatedate` and publishes a delta of upserts.
  `rollup` merges a newest suffix of delta segments when they pile up.
- Crawl state lives in a directory that is not the data directory. The
  publisher lock is held only while packs and the manifest are written.
- Capability `ingest-crawler` (ADDED).

## Impact
- Capabilities: ADDED `ingest-crawler`
- Architecture notes: none (design.md records crawl state, publish, and removal policy)

## User journey & surfaces
No new UI because the outcome is a data directory an `index-server` already
serves. An operator runs `index-crawler full --data <dir> --state <dir>
--signing-key <file>`, and later `index-crawler refresh` with the same flags.
Working: a resumed crawl writes the same segment packs as an uninterrupted
one, and a refresh makes new items visible to the server's next reload.
Empty: a refresh that finds nothing installs no manifest. Failed: a short
page set, a bad page, or a missing key exits non-zero and leaves the previous
manifest installed. Off: the crawler is not running; the server keeps serving
the last manifest.

## Out of scope
- Mirroring item bytes, search UI, accounts, and multi-node clustering
  (campaign non-goals).
- Editing `crates/index-server` or `crates/index-format`. A missing API comes
  back to the orchestrator instead of a local fork of those crates.
- Garbage collection of packs a rewrite no longer lists (serve-http non-goal).
- Launching a full or large crawl of archive.org. Tests use a local server.
  A real crawl is the operator's to start.
- Tombstones on incremental refresh. Removals show up on the next `full`
  (design.md).

## Preparation note (2026-12-01)
- Upstream: indexer-7kz.1 index-format landed fecf61f (31 tests, advise accept
  r3). indexer-7kz.7 serve-http landed 21b5ef7 (`store::Publisher`, 25 tests,
  advise accept r3). Read from `crates/index-format/src/lib.rs`,
  `crates/index-server/src/store.rs`, `openspec/changes/add-index-format/`,
  `openspec/changes/add-serve-http/{design,steer}.md`,
  `docs/spikes/ia-btih-scrape/finding.md`, `docs/spikes/scale-129m/finding.md`.
- Probes: `docs/spikes/ia-scrape-resume/finding.md` (tens of polite GETs, one
  at a time). `count` minimum is 100. `total` on a cursor page is the
  remaining result, not a stable collection size, and the crawler does not
  read it. Fetching stops when `cursor` is missing or null (about-search,
  the `internetarchive` client, a 41-item page, and a 0-item page).
  `updatedate` is not a returned field; refresh queries `oai_updatedate`.
  One response ignored the cursor and the query and replayed page 1.
  A page that rewinds is retried and never spooled. `full` refuses a base
  below `--min-percent` of the installed record count unless
  `--allow-shrink`. Deletions at the archive show up only on the next `full`.
- Outcome: new node. Contract written against the landed publisher API. No
  index-format or index-server change.
- Authority: ORCHESTRATE grant on indexer-7kz (run this whole intention;
  delegated activation after preparation). indexer-7kz.1 is closed and the
  publisher API is in tree, so this dependency-ready node is ACTIVE BUILD.
