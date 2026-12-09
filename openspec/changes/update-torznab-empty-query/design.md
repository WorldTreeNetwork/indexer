# Design: update-torznab-empty-query

Author: Grok (lane builder). Direction is DECISION 3 on `indexer-a16`:
'latest' means newest catalogue segment, from the ranked index, and an
empty feed when that index is not published.

## Decisions

1. **Read the ranked index, do not scan the packs.** Each ranked document
   already stores its source segment sequence as the fast u64 field
   `F_SEQ` (`ranked/schema.rs`, written by `document()`). An empty general
   search asks that index for documents ordered by `F_SEQ` descending,
   ties by identifier ascending. There is no new index-format API.
2. **No Torznab tokens, any accepted function.** Missing `q`, blank `q`,
   and a `q` the Torznab tokenizer reduces to nothing (the existing
   `t=search&q=%20--%20` case) are this feed, for `t=search` and for a
   typed function. A query that still has Torznab tokens is a title search
   even when the ranked analyzer drops every token: that stays zero items
   and does not fall through to this feed
   (`ranked_query_without_analyzed_terms_is_empty`).
3. **A typed empty search is the feed inside its family.** Sonarr's RSS
   and indexer test send `t=tvsearch&cat=...` with no `q` when tv-search is
   advertised; Radarr sends `t=movie&cat=...` with no `q` when movie-search
   is advertised (both `GetRecentRequests` on develop, confirmed 2026-12-08).
   Prowlarr's own test sends `t=search`, and it rewrites a typed request
   with no id, season or episode to `t=search`. The caps advertise the
   typed functions, so a direct Sonarr or Radarr must get items.
   `effective_cats` is the filter: `t=tvsearch` with no `cat` is family
   5000, `t=movie&cat=2000,2010` is those ids, and `t=audio&cat=2000` is an
   empty intersection. An empty intersection is zero items and nothing is
   read, and that gate is before the feed, because an empty category list
   matches everything.
4. **Unavailable index stays empty.** `--search off`, or search on but no
   reader published yet, keeps today's empty feed and does not read packs.
   A shared sequence on nearly every document is still success: the feed
   is non-empty and stable (identifier order). Client tests fail on an
   empty feed, not on a flat sequence.
5. **Same ranked limits.** `cat` is the existing category filter. `limit`,
   `offset` and `max_depth` behave as they do for a ranked title search,
   including `X-Torznab-Truncated: depth`, `busy` and `budget`. The window
   does not apply. `total` is the exact filtered document count.
6. **Say so in the description.** The channel description of every
   response on the edition-feed path gains one sentence: the order is by
   catalogue edition, not upload date. That includes a zero-item response
   marked `depth`, `busy` or `budget`. The nothing-read responses do not.
   Item XML, magnets and the Archive `.torrent` link stay as they are.
   `/v1/search` never calls this read, so an empty JSON search stays zero
   items.

## One order, every path

Every accepted search: **parse parameters (code 201 unchanged, including
too many tokens) → load one edition → effective category list empty: empty
feed, nothing read → no Torznab tokens and no ranked reader: empty feed,
nothing read → no Torznab tokens and a published reader: edition-ordered
ranked read, filtered by that list → tokens present: ranked title search
if a reader is published, otherwise scan**.

| Path | items | `total` | read | `X-Torznab-Truncated` |
|---|---|---|---|---|
| Effective category list empty (typed ∩ `cat` empty), tokens or not | none | 0 | nothing | none |
| No tokens, no reader | none | 0 | nothing | none |
| No tokens, reader published (`t=search` or typed) | page by `F_SEQ` desc, identifier asc, inside the effective list | exact filtered count | ranked index, then the page's records | `depth` / `busy` / `budget` as a ranked title search; the description sentence is on these too; window does not apply |
| Tokens, reader published, analyzer drops them all | none | 0 | ranked title query | none; not the edition feed |
| Tokens, otherwise | unchanged title search | unchanged | unchanged | unchanged |

True on every path: one snapshot and at most one reader; item rendering
unchanged; `/v1/search` does not use the edition order.

## Where the read lives

`RankedReader`'s searcher is private to `ranked/mod.rs`, and
`RankedReader::query` always analyzes `q` before `query::run`. An empty
analyzed-term list must stay "no title hits" (decision 2), so this cannot
be an overload of `query::run`. The read is `query::run_by_edition`, called
from a new `RankedReader::by_edition` and from `exec::execute_by_edition`.
`exec::execute` and `/v1/search` keep their signatures. The collector does
not require scoring. Inside one Tantivy segment it may compare identifier
ordinals; the merge compares identifier strings, as `TopById` does, so a
tie is stable across segments. `RankedReader::warm` runs one edition read
(`limit` 25, no filter) so the first poll does not open the sequence
column cold. `ranked/indexer.rs` is not edited.

## Known costs

- The feed is not ordered by upload time. The description says so.
- Building the ranked index is unchanged. Until it is published, indexer
  tests still see zero items.
- Hydrating the page reads those records from the catalogue, under the
  existing chunk budget. The no-reader empty path still reads nothing.
- A cold page can spend that budget and return zero items with `budget`,
  the same failure a cold ranked title page already has
  (`docs/LEARNINGS.md`, 2026-12-08, indexer-axd). This change does not
  size a new budget. The no-reader path is the one that reads nothing.
- The read visits every document that passes the filter and keeps a heap
  of at most `offset + limit` (the depth cap). It does not score. Sonarr
  pages `limit=100` across offsets, and each page repeats the pass. That
  is the cost of a common-word title search, under the same admission
  permit, not a new limit.
