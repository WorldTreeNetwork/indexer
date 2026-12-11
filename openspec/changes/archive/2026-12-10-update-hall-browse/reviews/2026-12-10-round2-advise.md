# Architecture review: update-hall-browse (round 2)

> **ADVISE:** send-back
> **READER:** grok-arch-review
> **SPAWN:** T3 delegate session

Author family: Codex. Tree: `5479843c`, change untracked. No `design.md`. No `LEARNINGS` line names this id. Blind take from the proposal Why, living `serve-http` Title search as JSON, living `serve-torznab` Search limits, `search.rs`, `ranked/exec.rs`, `ranked/query.rs` (`run`, `run_by_edition`), `ranked/schema.rs` `analyze`, and `torznab.rs` (`tokens == 0`, `edition_feed`). `tasks.md` and the delta were opened after the take. The 2026-12-10 send-back was read after that take.

## Blind take

1. Pin the hall on `index_format::tokenize` returning no tokens, the `search.rs` `tokens == 0` return and the `torznab.rs` `if tokens == 0` gate, after exact lookup misses. Missing, blank, and punctuation-only `q` are that set. `schema::analyze` returning empty is a different set.
2. A filtered tokenizer-empty `q` with a published reader calls `execute_by_edition` with `Filter::Mediatype` (`unclassified` is the empty mediatype). Absent, empty, and `all` return the zero prompt before `by_edition`. `Filter::All` is `AllQuery`.
3. A filtered tokenizer-empty `q` with no published reader returns no records, total 0, `ranked` false, `search_sequence` null, and reads nothing. `scan_titles` is a title scan. `search_title` on an empty token list returns nothing.
4. A `q` that `tokenize` keeps and `analyze` drops (40 bytes or more; `schema.rs` calls that “no terms after analysis”) stays a title query. `query::run` returns an empty `Ranked` when `terms` is empty. Torznab Search limits keeps that result off the edition feed. With no reader, the scan still sees the token `tokenize` kept.
5. Hall order is `F_SEQ` descending, then identifier ascending. Past ranked depth: no records, the exact filtered total, `truncated: "depth"`.
6. One edition loaded before admission. The permit is held through hydration. The chunk budget is the same. A missing served record, or a served mediatype that fails `Filter::keeps`, is dropped and the page is not refilled. `total` stays the index count. `total_is_lower_bound` is false.
7. Hall JSON: `ranked` false, `search_sequence` the index sequence, `counts` one entry for the requested API mediatype equal to `total`. `run_by_edition` leaves `counts` empty, so the JSON mapper fills that one entry from `total`.
8. Busy and budget stay the relevance JSON conditions: no records, `truncated` `busy` or `budget`, total left at 0. Depth keeps the exact total and the single count.
9. Exact lookup stays first. A 40-hex `q` is `exact: "infohash"` and never the hall.
10. Tradeoff: one browse path, no cross-mediatype facet counts, and an empty hall until a reader is published.

## Comparison

The two owed items from 2026-12-10 are in the delta for a tokenizer-empty hall.

Cold index and the unfiltered gate. A filtered empty query with no published reader returns no records, total 0, `ranked` false, `search_sequence` null, and names no scan and no pack read. The unfiltered sentence returns that empty result with no feed, scan, or pack read, and the edition call is only “with a filter and a published reader.” `run_by_edition` is not reached with an empty filter.

Hall JSON. The hall sentence sets `ranked` false, `search_sequence` to the index sequence, `total` to the exact filtered edition count, `total_is_lower_bound` false, and `counts` to the requested API mediatype with that count. It names `Filter::Mediatype`, unclassified as the empty mediatype, depth, `busy`, `budget`, and the stale drop with no refill while total stays the index count. Relevance order, the scan, and unfiltered per-mediatype counts are each prefixed so a query with analyzed terms is their subject. The empty scenario is “no `q` and no type filter.”

Those sentences attach to the wrong subject. The delta’s hall subject is “an empty `q`, or one with no terms after analysis.” In `ranked/schema.rs` that second phrase is `analyze` returning an empty `Vec<QueryTerm>`. The relevance, scan, and counts sentences are scoped to “a query with analyzed terms,” so an analyzer-dropped `q` is outside them and inside the hall subject.

## Send-back

### The hall gate is the Torznab tokenizer, and the analyzer-dropped query stays a title query

`search.rs` sets `tokens` from `index_format::tokenize` and returns the empty JSON object when `tokens == 0`, before `ranked` or `scan_titles`. `torznab.rs` uses that same `tokens == 0` test to call `edition_feed`. Living `serve-torznab` Search limits defines the edition feed as no Torznab query tokens, and a search that still has those tokens but no analyzed ranked terms as an empty ranked result that is not the feed. `query::run` returns a default `Ranked` when `terms` is empty. `exec.rs` keeps that empty term list off `Read::Edition`.

`analyze` drops a token of 40 bytes or more (`schema.rs`: simple tokenizer, drop tokens of 40+ bytes, lowercase, Snowball English). `ranked_query_without_analyzed_terms_is_empty` uses a 45-byte token: with a published reader the Torznab total is 0, and with no reader the scan total is 1, because `tokenize` keeps the token cut to 64 bytes and `search_title` searches those tokens.

Under the delta that 45-byte `q` has no analyzed terms. With `type=texts` and a published reader it is “one with no terms after analysis” plus a filter plus a reader, so the requirement calls `execute_by_edition` for every texts record. With no reader, the cold-index sentence of that same subject returns total 0 and forbids the scan, so the record the scan finds today is gone. With no `type`, the unfiltered sentence of that subject also forbids the scan and returns total 0. The proposal’s hall is an empty query with a mediatype filter. This query is a title search on both sides of reader publication.

Owed: name the hall as `tokenize` length 0 only (missing, blank, or punctuation-only `q`), after exact lookup misses. A filtered tokenizer-empty `q` keeps the gates and the hall JSON already written. A `q` that `tokenize` still returns, including a token `analyze` drops, stays a title query with or without `type`: published reader means the empty ranked result (`ranked` true, `search_sequence` set, total 0, `execute_by_edition` not called); no reader means the title scan. Exact lookup stays ahead of both.

## Notes, not owed

Busy and budget on the hall path leave `total` at 0, as `Outcome::Budget` drops `hits` and `ranked()` writes `truncated` onto the zeroed object. Depth keeps the exact filtered total and the single mediatype count. The colon on the hall depth sentence already says that. No second box.

The browse scenario can stay “edition feed order.” The SHALL states newest segment, then identifier ascending.

## Prior findings

Cold-index fallback and the hall JSON relevance contradiction are closed in this delta. This send-back is the gate those sentences now use. It is not a repeat of either owed item.
