# Tasks

- [x] Serve an empty accepted search (`t=search` or a typed function) from the ranked index ordered by `F_SEQ` descending, ties by identifier ascending, when a reader is published. A typed function uses its effective category list. Honour `cat`, `limit`, `offset` and the ranked depth limit.
- [x] With no published reader, every empty request returns zero items and reads nothing. An empty intersection (`t=audio&cat=2000` with no `q`) returns zero items and reads nothing, before the feed.
- [x] Every response on the edition-feed path, including zero-item `depth`, `busy` and `budget`, says the order is by catalogue edition, not upload date. Item XML stays unchanged.
- [x] Tests: the no-reader empty queries, general and typed, still read nothing; a published index returns a non-empty stable page for `t=search` and for an empty typed function inside its family; a newer catalogue segment sorts first; `cat`, offset, limit and depth hold; `t=audio&cat=2000` with no `q` reads nothing; a token the ranked analyzer drops stays `total="0"`; `/v1/search` with no `q` stays empty.

## Owed from advise (reviews/2026-12-08-advise.md)

- [x] Rule, design decision 3 and the delta's empty-typed-search SHALL and scenario: Sonarr sends `t=tvsearch&cat=...` and Radarr `t=movie&cat=...` with no `q` for RSS and for the indexer test when the caps declare those functions (they do), so "typed functions are not RSS" is false. Either serve an empty typed search as the edition feed inside `effective_cats(family, cats)`, with the empty-intersection gate before the feed and still nothing read, or keep it empty and record a human decision on `indexer-a16` that direct Sonarr and Radarr stay failing. Correct the proposal's Why, the gate order, the path table, the scenarios and the test task to match the choice. Choice: the edition feed inside the effective categories. Proposal Why, gate order, path table, scenarios and the test task match that choice.

## Out of scope

- An enumeration API on index-format.
- Empty `/v1/search` as a latest-items feed.
- `crates/index-server/src/ranked/indexer.rs`.
- New Torznab parameters.
