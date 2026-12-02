# Probe: ia-scrape-resume

Change: `add-ingest-crawler` (node `indexer-7kz.6`). Run 2026-12-01.
About twenty GETs, one at a time, User-Agent `index-crawler/0.1 (metadata-only; operator contact unset)`.
No full crawl.

## What came back

- `count=2` is `400` `count '2' is too small (min count=100)`. The about-search
  page also caps count at 10000. Default page size in the crawler is 10000;
  tests against a fake server may use less.
- `collection:prelinger`, `count=100`, no cursor: `total` 10580, first
  identifier `0001_Beef_Rings_the_Bell_00_00_41_00`, last `000486f`. Cursor
  decodes to `[{"identifierSorter":"000486f"}]`.
- Same query and fields with that cursor: `total` 10480, first
  `000487_202005`, last `000571-2`. The next cursor: `total` 10380, first
  `000571-3`. So `total` is the number of matches from the current cursor
  through the end, inclusive of this page. Only the first response's `total`
  is the size of the result. A later page's `total` is not added to it.
- Replaying that second-page cursor immediately, with the same query and
  fields, returned the same identifiers. That is one pair of requests a few
  seconds apart, not a 13,000-page proof.
- A request that passed a valid cursor, and another that passed
  `oai_updatedate:[2026-06-01 TO 2026-06-30]`, both came back as the
  unfiltered first page (`total` 10580, first id unchanged). The query string
  on the wire was correct (checked against a local listener with the same
  shell). A later request with a wider `fields` list honored the same cursor.
  A September 2026 write-up describes the same symptom as an edge cache in
  front of this endpoint. Treat a page that does not advance as a bad page.
- Stored fields that came back: `identifier`, `title`, `mediatype`,
  `collection` (array of strings, including `fav-*`), `item_size` (JSON
  number), `btih` (40 hex), `publicdate`, `addeddate`, `oai_updatedate`
  (array of ISO-8601 strings). Requesting `updatedate` added nothing.
- `collection:prelinger AND publicdate:[2024-01-01 TO 2024-01-31]` returned
  `total` 104 and a different first identifier (`200590_Mode-Art_Can_1257`).
  `updatedate:[2024-01-01 TO 2024-12-31]` returned `total` 104 and that same
  first identifier, so it is not independent evidence. The `oai_updatedate`
  range probe is the inconclusive one above.
- No `Retry-After` or rate-limit header on these responses.
  `Cache-Control: no-cache` was set.

## End of results (2026-12-02)

The scrape loop stops when the JSON has no `cursor` value. That is the
signal in archive.org's about-search page (the pseudo-code breaks when
`cursor` is `None`) and in the `internetarchive` client's `_scrape` (it
breaks when `'cursor'` is absent).

Observed, one request at a time, two seconds apart, the same User-Agent,
`Cache-Control: no-cache` and `Pragma: no-cache`:

- A non-final `collection:prelinger` page included `cursor`, and the next
  request advanced (`000486f`, then `000487_202005`, then `000571-3`).
- `collection:prelinger AND publicdate:[2024-06-01 TO 2024-06-07]` with
  fields `identifier,btih,publicdate` and `count=100` returned 41 items,
  keys `count`, `items`, `total` only, no `cursor` key. Identifiers were
  strictly ascending (`200763_Home_Movie_003899` through
  `201299_Combination_Showdown`).
- `mediatype:etree AND publicdate:[2024-11-01 TO 2024-11-02]` with
  `fields=identifier,title` returned `count` 0, `total` 0, and no `cursor`.
- A wider June window asked immediately afterwards returned that same
  41-item body. `fields=identifier` alone, for two different date queries,
  returned one item `theses-and-dissertations` and no `cursor`. A missing
  cursor is the end signal, and it is also what a wrong cached page looks
  like.

`total` on the prelinger pages shrank by the page size (10580, 10480,
10380). It is not a collection size and is not a reason to stop.

## What the crawler takes from this

`total` is ignored. Fetching stops only when `cursor` is missing or null.
A page is spooled only when its non-empty identifiers are strictly
ascending and its first identifier is strictly after the previous page's
last identifier. When a cursor is present it must name that page's last
identifier. A page that fails is discarded and retried, never spooled.
A `full` publish refuses a base below 90% of the installed record count
unless the operator passes `--allow-shrink`, so a truncated or cached
short crawl cannot replace the index. Deletions at the archive are only
visible after the next `full`.

confidence: high for the response shape, the count minimum, the shrinking
`total` (three consecutive pages), and the no-cursor end signal (docs, the
client, a 41-item page, and a 0-item page). Low for cursor stability across
a long crawl, and low for whether `oai_updatedate` is searchable (one probe,
confounded by the repeated page).
verification: empirically-tested
spike-artifact: docs/spikes/ia-scrape-resume/finding.md
