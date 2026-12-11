## MODIFIED Requirements

### Requirement: Title search as JSON
<!-- base: 78056116e41b5b1dc2b99e3bb9bc792494b309dd openspec/specs/serve-http/spec.md -->
The server SHALL answer `GET /v1/search` with JSON
`{records, total, total_is_lower_bound, offset, limit, counts, exact, truncated, ranked, search_sequence}`.
`records` use the `/v1/items` shape. Each request SHALL use one served
manifest and at most one ranked index state from start to finish, and the
index state's sequence SHALL NOT exceed the manifest's. A `q` of 40 hex
digits SHALL resolve to every visible record with that infohash and
`exact: "infohash"`. A `q` that is one token equal to a visible identifier
SHALL resolve to that record and `exact: "identifier"`. Exact lookups SHALL
set `ranked` false and `search_sequence` null. Otherwise, for a query with one or more `index_format::tokenize` tokens, when a ranked
title index is ready, the server SHALL answer from it: every analyzed query
term SHALL match the title or the identifier's components, matches SHALL be
ordered by relevance (ties by ascending identifier), `total` and `counts`
SHALL be exact over every match in the index's edition,
`total_is_lower_bound` SHALL be false, `ranked` SHALL be true and
`search_sequence` SHALL be the manifest sequence the index reflects. Page
records SHALL be read from the served manifest: a match the served manifest
no longer holds, or, with `type` given, whose served mediatype no longer
equals `type`, SHALL be left out of the page without refilling it, and
other matches SHALL be returned with their served fields. When
`offset + limit` exceeds the configured ranked depth (default 10,000), the
server SHALL return no records with the exact `total` and `counts` and
`truncated: "depth"`. For a query with one or more `index_format::tokenize` tokens, when no ranked index is ready, the server SHALL run
the Torznab title scan (every query token in the title, ascending
identifier, at most `max_window` matches, the same chunk budget and
admission limits) with `ranked` false and `search_sequence` null. For exact lookups and queries with one or more `index_format::tokenize` tokens the server SHALL count the resolved or matched records per mediatype
into `counts`, keep those whose mediatype equals `type` when given
(`unclassified` means empty; absent, empty or `all` means no filter), set
`total` to the kept count, and return the `offset`/`limit` page of them.
`offset` SHALL default to 0; `limit` SHALL default to 25 and be capped at
100. A non-numeric `offset` or `limit` SHALL be 400 with a JSON error. A
query whose `index_format::tokenize` output is empty, after exact lookup misses, with no mediatype filter
(absent, empty or `all`) SHALL return no records and total 0 without a feed,
scan or pack read. With a mediatype filter and no published ranked reader,
it SHALL also return no records and total 0, `ranked` false,
`search_sequence` null, without a scan or pack read. With a filter and a
published reader it SHALL use `execute_by_edition` with `Filter::Mediatype`
(`unclassified` maps to the empty mediatype), newest catalogue segment first
then identifier ascending. This hall answer SHALL set `ranked` false,
`search_sequence` to the index sequence, `total` to the exact filtered edition
count, `total_is_lower_bound` false, and `counts` only to the requested API
mediatype with that count. It SHALL use offset/limit pagination and the same
admission, hydration budget, error and depth rules as relevance search:
past depth returns no records and the exact total with `truncated: "depth"`;
admission refusal or budget exhaustion returns no records and `truncated`
`busy` or `budget`. A missing served record or changed served mediatype SHALL
be dropped without refilling the page, while total stays the index count.
This ordering is catalogue edition order, not publication date or relevance. Ranked searches SHALL take the same admission permits and
queue as the scan and Torznab and SHALL hold the permit until all of their
index work and record reads end, even if the client disconnects; every
pack read for page records SHALL count against that request's chunk budget.
When a search is refused for admission or exceeds its chunk budget, the
server SHALL answer 200 with no records and `truncated` set to `busy` or
`budget`; when the scan reaches `max_window`, `truncated` SHALL be
`window`; otherwise, apart from `depth`, it SHALL be null. A failure to
read or decode a record SHALL be a 500 JSON error, not a dropped match.

#### Scenario: title search pages by relevance
- GIVEN a ready ranked index and records titled "Shadow", "The Shadow Strikes" and "A long story with one shadow in it among many other words"
- WHEN a client fetches `/v1/search?q=shadow&limit=2`
- THEN it gets "Shadow" and "The Shadow Strikes" first, `total` 3, `ranked` true and `counts` for their mediatypes

#### Scenario: exact totals past the window
- GIVEN a ready ranked index, a `max_window` of 10 and 25 matching records
- WHEN a client searches
- THEN `total` is 25, `total_is_lower_bound` is false and `truncated` is null

#### Scenario: mediatype filter keeps all counts
- GIVEN matches of mediatypes audio and texts
- WHEN a client fetches `/v1/search?q=shadow&type=texts`
- THEN only texts records are returned and `counts` still lists audio

#### Scenario: exact infohash
- GIVEN a record with infohash H
- WHEN a client fetches `/v1/search?q=H`
- THEN `exact` is `infohash`, `ranked` is false, `search_sequence` is null and the record is returned

#### Scenario: deep page
- GIVEN a ready ranked index and a query matching 50,000 records
- WHEN a client fetches it with `offset=20000` (or an offset near the integer maximum)
- THEN there are no records, `total` is 50,000, `counts` are exact and `truncated` is `depth`

#### Scenario: scan before the index is ready
- GIVEN more matches than `max_window` and no ready ranked index
- WHEN a client searches
- THEN `ranked` is false, `total_is_lower_bound` is true and `truncated` is `window`

#### Scenario: changes during catch-up
- GIVEN a ready index for sequence n with matching records A (texts) and B, and a newly adopted sequence n+1 that tombstones B and changes A to audio
- WHEN a client fetches the query with `type=texts` before the index catches up
- THEN neither A nor B is in the page, `total` and `counts` are those of sequence n, `search_sequence` is n and `x-manifest-sequence` is n+1

#### Scenario: one edition per request
- GIVEN a request that has loaded sequence n and its index and is waiting for admission
- WHEN sequence n+1 and its index are adopted before it runs
- THEN it answers entirely from sequence n and its index

#### Scenario: budget counts page reads
- GIVEN a ready ranked index, a chunk budget of 1 and page records spread over cold chunks
- WHEN a client searches
- THEN the answer is 200 with no records and `truncated` is `budget`

#### Scenario: browse a hall
- GIVEN records in multiple halls and catalogue segments
- WHEN GET /v1/search?type=texts is requested without q
- THEN only texts are returned in edition feed order with pagination

#### Scenario: empty unfiltered search
- WHEN GET /v1/search is requested with no q and no type filter
- THEN records is empty and total is zero

#### Scenario: analyzer-dropped token remains a title query
- GIVEN a q containing a non-identifier token of at least 40 bytes retained by index_format::tokenize but dropped by ranked analysis
- WHEN requested with or without a mediatype filter
- THEN a published reader returns an empty ranked title result and never browses a hall; without a reader the existing title scan runs
