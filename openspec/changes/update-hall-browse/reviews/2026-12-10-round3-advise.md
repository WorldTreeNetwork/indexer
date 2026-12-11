# Architecture review: update-hall-browse (round 3)

> **ADVISE:** accept
> **READER:** grok-arch-review
> **SPAWN:** T3 delegate session

Contract: `openspec/changes/update-hall-browse/specs/serve-http/spec.md`, Requirement: Title search as JSON, read with Decision 2 in `steer.md`. Author family: Codex. Tree: `0ac88a85`, change untracked. No `design.md`. No `LEARNINGS` line names this id. Blind take from the proposal Why, living `serve-http` Title search as JSON, living `serve-torznab` Search limits, `search.rs`, `torznab.rs` (`tokens == 0`, `edition_feed`), `ranked/exec.rs`, `ranked/query.rs` (`run`, `run_by_edition`), and `ranked/schema.rs`. `tasks.md`, `steer.md`, and the delta were opened after the take. The 2026-12-10 and round-2 reviews were read after that take.

## Blind take

1. Pin the hall on `index_format::tokenize` returning no tokens, after exact lookup misses. That is `search.rs` at `tokens == 0` and `torznab.rs` at `if tokens == 0`. Missing, blank, and punctuation-only `q` are that set. `schema::analyze` returning empty is a different set.
2. A filtered tokenizer-empty `q` with a published reader calls `execute_by_edition` with `Filter::Mediatype`. Absent, empty, and `all` return the zero prompt and never reach `by_edition`. `Filter::All` is `AllQuery`.
3. A filtered tokenizer-empty `q` with no published reader returns no records, total 0, `ranked` false, `search_sequence` null, and reads nothing. `scan_titles` is a title scan.
4. A `q` that `tokenize` keeps and `analyze` drops stays a title query, with or without `type`. `schema.rs` drops tokens of 40 bytes or more. `query::run` returns a default `Ranked` when `terms` is empty, so a published reader yields `ranked` true, `search_sequence` set, and total 0, and `execute_by_edition` is not called. With no reader, `scan_titles` still sees the token `tokenize` kept (cut at 64 bytes). `ranked_query_without_analyzed_terms_is_empty` is that split: a 45-byte `q` is Torznab total 0 with a reader and scan total 1 without one.
5. Hall order is catalogue segment sequence descending, then identifier ascending. Past ranked depth: no records, the exact filtered total, `truncated: "depth"`.
6. One edition loaded before admission. The permit is held through hydration. The chunk budget is the same. A missing served record, or a served mediatype that fails `Filter::keeps`, is dropped and the page is not refilled. `total` stays the index count. `total_is_lower_bound` is false.
7. Hall JSON: `ranked` false, `search_sequence` the index sequence, `counts` one entry for the requested API mediatype equal to `total`. `run_by_edition` leaves `counts` empty, so the JSON mapper fills that one entry from `total`.
8. Busy and budget on the hall path leave no records and `truncated` `busy` or `budget`. Depth keeps the exact filtered total and the single count.
9. Exact lookup stays first. A 40-hex `q` is `exact: "infohash"` and is never the hall. A single non-whitespace `q` equal to a visible identifier is `exact: "identifier"`.
10. Tradeoff: one browse path, no cross-mediatype facet counts, and an empty hall until a reader is published. That matches the Torznab empty-search gate and Decision 2.

## Comparison

Decision 2 is the hall predicate this take asked for. The delta uses it as the subject of the hall sentences and as the bound on the title-search sentences.

Round 2 asked for four pins. Each is in the current requirement.

The hall subject is a query whose `index_format::tokenize` output is empty, after exact lookup misses. Missing, blank, and punctuation-only queries are that predicate (`tokenize` of `  --!! ` is empty). The phrase "no terms after analysis" is gone. `schema::analyze` is no longer the hall gate.

A filtered tokenizer-empty `q` keeps the gates already accepted in round 2. No mediatype filter (absent, empty, or `all`) returns no records and total 0 with no feed, scan, or pack read. A filter and no published reader returns no records, total 0, `ranked` false, `search_sequence` null, and no scan or pack read. A filter and a published reader calls `execute_by_edition` with `Filter::Mediatype`, unclassified as the empty mediatype, newest catalogue segment first, then identifier ascending. The hall answer sets `ranked` false, `search_sequence` to the index sequence, `total` to the exact filtered edition count, `total_is_lower_bound` false, and `counts` to only the requested API mediatype with that count. Depth, `busy`, `budget`, and the stale drop with no refill stay on that answer.

A query `tokenize` still returns is outside those sentences. The relevance paragraph, the scan paragraph, and the per-mediatype counts sentence each say "one or more `index_format::tokenize` tokens". An analyzer-dropped token, including one of 40 bytes or more, is in that set, with or without `type`. A published reader therefore takes the ranked title path: `ranked` true, `search_sequence` set, and `query::run`'s empty `Ranked` (total 0). `execute_by_edition` is specified only for the tokenizer-empty hall. With no reader the scan paragraph runs the Torznab title scan. The new scenario states the same split: empty ranked title result, no hall browse, and the existing title scan when no reader is published.

Exact lookup remains the first sentences. The hall clause is qualified with "after exact lookup misses". A 40-hex `q` still resolves as `exact: "infohash"`. The exact-infohash scenario is unchanged.

## Prior findings

Cold-index fallback and the hall JSON relevance contradiction stay closed. Their sentences now sit on the tokenizer-empty subject, so an analyzer-dropped `q` is not pulled into the zero-read hall or into `execute_by_edition`. This accept is that gate, which round 2 sent back.

## Notes, not owed

"An query" wants the article "A". The rule is already the tokenize predicate.

The analyzer-dropped scenario's GIVEN ("at least 40 bytes", "non-identifier") is also true of a 40-hex infohash: `tokenize` keeps it, and the title analyzer drops tokens of 40 bytes or more. The exact-infohash SHALL and scenario still win for that `q`. The act test for this scenario is the existing 45-byte fixture (`"x".repeat(45)`), which is not 40 hex digits and not a visible identifier. A mixed `q` that still has a surviving analyzed term stays a normal title match under the relevance SHALL; the scenario's empty result is the whole-query case where analysis returns nothing.

Busy and budget on the hall path leave `total` at 0, as `Outcome::Budget` drops `hits`. Depth keeps the exact filtered total and the single mediatype count. Round 2 already left that as a note. The depth colon still says it.
