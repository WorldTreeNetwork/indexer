# Tasks

- [x] Extract the Torznab title scan (admission, budget, lookahead) into a shared function; Torznab keeps its behaviour and tests.
- [x] `GET /v1/search`: params `q`, `type` (IA mediatype, `unclassified` for empty, absent or `all` for none), `offset` (default 0), `limit` (default 25, max 100). Bad numbers are 400 JSON.
- [x] Exact lookups first: a 40-hex `q` returns every record with that infohash; a single-token `q` equal to an identifier returns that record. `exact` names which.
- [x] Otherwise scan `max_window + 1` titles; `counts` per mediatype over the matches in the window; filter by `type`; page by `offset`/`limit`; `total_is_lower_bound` when the scan hit the window.
- [x] `truncated`: `window`, `budget` or `busy`, else null. Busy and budget answer 200 with no records, as Torznab does.
- [x] Tests: title match and paging; type filter and counts; infohash and identifier exact; empty q; bad params; lower bound at the window.
- [x] `GET /v1/catalog`: the served manifest as JSON (sequence, id, publisher, created, chunk size, segments with first/last/entries/chunks, sums). Test against the fixture's manifest.
