# Tasks

- [x] Advise accepted by an other-family reader before act (astra-arch-review, round 3 accept: reviews/2026-12-06-advise-r3.md)
- [x] `ranked` module: schema, analyzer, `g-<n>` generations, commit payload (format, manifest id/sequence, publisher, chunk size, segment list); fsync the generation directory after every commit (Tantivy 0.27 does not), sync failure fails the job
- [x] Background indexer task: append catch-up, full rebuild from a newest-wins merge, supersede on newer adoption, crash recovery
- [x] `Edition { snapshot, ranked }` ArcSwap with the compose-and-store publish gate; manual-reload readers; warm-up before publish
- [x] `/v1/search` ranked path: conjunction query, BM25 top-k with id tie-break, mediatype aggregations, `type` filter, hydration through the served snapshot, `ranked` and `search_sequence` fields
- [x] Config flags: `--search on|off`, `--search-dir`, `--search-threads`, `--search-index-threads`, `--search-writer-heap`, `--search-max-depth`
- [x] Tests: relevance beats identifier order; exact total and counts past `max_window`; `type` filter keeps other counts; append reload catches up and newest-wins hides replaced and tombstoned ids; non-append reload rebuilds while the old generation serves; restart reuses a paired index; corrupt or unpaired index rebuilds; scan answers before the first index and with search off; busy still 200 `truncated: busy`
- [x] Existing `tests/search.rs` and Torznab tests still pass (update expectations only where the ranked path changes order)
- [x] Amend ARCHITECTURE.md with the decision (at fold: ADR-004)


## Round 1 advise amendments

- [x] R1-A: Define commit-bound manifest/lineage/schema validation and crash-safe CURRENT publication/cleanup ordering; specify conservative rebuild on mismatches and crash-boundary tests (review: reviews/2026-12-06-advise.md).
- [x] R1-B: Define immutable request reader/snapshot acquisition, target-pinned jobs, superseded-writer rollback and publication gates; preserve nonblocking adoption/startup and test capture races and staged-job supersession.
- [x] R1-C: Resolve stale-index title/type membership versus current hydration; scope exact counts/totals and paging to named editions, define changed/missing records, and test title/type changes, additions, deletions and non-append transitions.
- [x] R1-D: Define checked offset arithmetic and a bounded ranked-pagination resource policy with API behavior; test huge/deep offsets without unbounded top-k retention while preserving whole-match counts.
- [x] R1-E: Specify and test shared permit ownership through all ranked work and cancellation, bounded waiting, thread-correct hydration budgets, warm-cache behavior, and error-versus-missing handling.
- [x] Tests for round 1: paired/ancestor/foreign/corrupt payload validation; crash mid-rebuild and crash before catch-up commit; superseded catch-up rollback; one-edition-per-request race; stale membership with title/type change, addition, deletion, non-append; deep and near-max offsets; permit held through hydration on disconnect; cold-hydration budget then warm repeat; record decode error is 500

## Round 2 advise amendments

- [x] R2-A: Separate recovery/incremental-update eligibility from continued stale serving after non-append adoption; reconcile the ADDED use/discard rule with old-reader availability, define restart behavior, and test non-append serving plus restart during rebuild (reviews/2026-12-06-advise-r2.md).
- [x] R2-B: Define shared generation ownership and explicit retirement before directory deletion; preserve the active committed generation on shutdown, wait for all reader/writer users before deleting retired generations, and test shutdown/restart, in-place reader replacement, and retirement with an in-flight request (reviews/2026-12-06-advise-r2.md).
- [x] Tests for round 2: non-append adoption while the old reader serves, then restart during the rebuild (scan, old generation deleted); graceful shutdown and restart reuses the generation; two successive readers of one in-place generation keep the directory; a request holding the old reader across replacement completes before deletion

## Rebuild starvation amendment (indexer-7nd.5)

- [x] Fresh advise after preparation (grok-arch-review, reviews/2026-12-08-advise.md, decision 12)
- [x] Rebuild abandonment per design decision 12: appends never abandon, a non-append abandons at most once between completed rebuilds; relation evaluated once per newly seen manifest id
- [x] Tests: appends during a first rebuild (published for n, caught up in place, one rebuild, none abandoned), during the add loop and before commit; non-append abandons; a second non-append does not, then the newest is rebuilt; a rebuild after a completed one may be abandoned again
