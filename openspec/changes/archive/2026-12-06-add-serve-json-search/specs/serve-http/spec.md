## ADDED Requirements

### Requirement: Title search as JSON
The server SHALL answer `GET /v1/search` with JSON
`{records, total, total_is_lower_bound, offset, limit, counts, exact, truncated}`.
`records` use the `/v1/items` shape. A `q` of 40 hex digits SHALL resolve
to every visible record with that infohash and `exact: "infohash"`. A `q`
that is one token equal to a visible identifier SHALL resolve to that record
and `exact: "identifier"`. Otherwise the server SHALL run the Torznab title
scan (every query token in the title, ascending identifier, at most
`max_window` matches, the same chunk budget and admission limits). In
either case the server SHALL count the resolved or matched records per
mediatype into `counts`, keep those whose mediatype equals `type` when given
(`unclassified` means empty; absent, empty or `all` means no filter), set
`total` to the kept count, and return the `offset`/`limit` page of them.
`offset` SHALL default to 0; `limit` SHALL default to 25 and be capped at
100. A non-numeric `offset` or `limit` SHALL be 400 with a JSON error. An
empty `q` SHALL return no records and a total of 0. When the scan is refused
for admission or exceeds its chunk budget, the server SHALL answer 200 with
no records and `truncated` set to `busy` or `budget`; when the scan reaches
`max_window`, `truncated` SHALL be `window`; otherwise it SHALL be null.

#### Scenario: title search pages in identifier order
- GIVEN three records whose titles contain "shadow"
- WHEN a client fetches `/v1/search?q=shadow&limit=2`
- THEN it gets the first two by identifier, `total` 3 and `counts` for their mediatypes

#### Scenario: mediatype filter keeps window counts
- GIVEN matches of mediatypes audio and texts
- WHEN a client fetches `/v1/search?q=shadow&type=texts`
- THEN only texts records are returned and `counts` still lists audio

#### Scenario: exact infohash
- GIVEN a record with infohash H
- WHEN a client fetches `/v1/search?q=H`
- THEN `exact` is `infohash` and the record is returned

#### Scenario: window lower bound
- GIVEN more matches than `max_window`
- WHEN a client searches
- THEN `total_is_lower_bound` is true and `truncated` is `window`

### Requirement: Catalog summary as JSON
The server SHALL answer `GET /v1/catalog` with the served manifest as JSON:
sequence, manifest id, publisher key, creation time, chunk size, and per
segment its sequence, first and last identifier, entry count and chunk
count; plus the sum of segment entries, the number of distinct chunk roots
served, and the sum of segment stream lengths in bytes. It SHALL carry the
`x-manifest-sequence` header.
`/manifest` remains the signed, verifiable form.

#### Scenario: summary follows the served manifest
- GIVEN a served manifest with segments
- WHEN a client fetches `/v1/catalog`
- THEN sequence, segment boundaries and entry counts equal the manifest's
