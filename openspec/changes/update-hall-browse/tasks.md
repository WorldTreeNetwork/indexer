# Tasks

- [x] Independent advise
- [x] Owed: cold-index and unfiltered gates. A filtered tokenizer-empty `q` with no published ranked reader returns no records, total 0, `ranked` false, `search_sequence` null, and reads nothing (no title scan, no pack walk, no invented edition-feed fallback). An empty `q` with no mediatype filter (absent, empty, or `all`) returns that empty result before any edition read and never calls `by_edition` with an empty filter.
- [x] Owed: hall JSON is not the relevance answer. For a filtered tokenizer-empty `q` with a published reader, specify `ranked` false, `search_sequence` as the index sequence, `total` as the exact filtered edition count, `total_is_lower_bound` false, `counts` only the requested API mediatype (equal to `total`), `truncated` `depth`/`busy`/`budget` under the JSON rules, `Filter::Mediatype` (unclassified is empty), and the stale drop with no refill. Exempt this query from the relevance paragraph and from unfiltered counts. Rewrite the unfiltered scenario so it is "no `q` and no type filter".
- [x] Owed: hall gate is `tokenize` length 0, not `analyze` returning empty. Missing, blank, and punctuation-only `q` are the hall (filtered: the JSON already specified; unfiltered: the zero prompt; no reader: zero records, no scan, no pack read). A `q` that `tokenize` still returns, including a token of 40 bytes or more that `analyze` drops, stays a title query with or without `type`: a published reader returns the empty ranked result (`ranked` true, `search_sequence` set, total 0, `execute_by_edition` not called) and no reader runs the title scan. Exact lookup stays first.
- [x] Reuse edition execution for hall-only JSON requests, preserving pagination, admission and errors
- [x] Render hall browsing on the search route and update search help
- [x] Cover filtered/unfiltered empty queries, ordering, pagination and fallback with focused tests and route stories where network mocking supports them
- [x] Run focused Rust tests and frontend checks

Verification: cargo test -p index-server --test hall_browse (1 pass); route Vitest browser tests (2 pass). Fetching route stories omitted under write-stories rule: Storybook has no MSW setup.

EYES (human, retained): with bun run dev:all, choose Texts from home, page through the hall, then choose All media with no words and confirm the prompt. Check narrow and wide layouts.
