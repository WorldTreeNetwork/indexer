## ADDED Requirements

### Requirement: Torznab capabilities
The server SHALL answer `GET /api?t=caps` with a Torznab caps document
declaring limits (max 100, default 50), `q`-only search for the search,
tv-search, movie-search, music-search, audio-search and book-search
functions, and the categories 2000, 3000, 4000, 5000, 7000 and 8000. It SHALL
accept and ignore `apikey`.

#### Scenario: caps shape
- GIVEN a running server
- WHEN a client requests `/api?t=caps&apikey=anything`
- THEN the response is well-formed XML whose root is `caps` with `server`, `limits`, `searching` and `categories` children as declared

#### Scenario: unknown or missing function
- WHEN a client requests `/api?t=nope`, or `/api` without `t`
- THEN the response is an `error` element with code 202, or 200 respectively

### Requirement: Title search with magnet results
The server SHALL answer `t=search` (and `tvsearch`, `movie`, `music`, `book`
using only `q`) with an RSS 2.0 feed in the Torznab namespace holding one item
per visible record whose title tokens include every query token, in
identifier order. Each item SHALL carry the title, a magnet link built from
the record's v1 infohash with the title as `dn` and one `tr` per configured
tracker, the size, a pubDate equal to the served manifest's creation time,
the mapped categories, and `torznab:attr` entries for category, size,
infohash and magneturl. It SHALL NOT emit seeders or peers.

#### Scenario: title query returns magnets
- GIVEN records titled "Grateful Dead Live 1977" and "Live Jazz Night"
- WHEN a client requests `/api?t=search&q=live+dead`
- THEN exactly the first record is returned with `link` `magnet:?xt=urn:btih:<its infohash hex>&dn=...` and a `torznab:attr` `infohash` equal to it

#### Scenario: configured trackers
- GIVEN tracker URLs configured
- WHEN a search returns an item
- THEN its magnet carries one percent-encoded `tr` per tracker, in order

#### Scenario: hostile title text
- GIVEN a record whose title contains `& < > " '` and a control character
- WHEN it is returned
- THEN the feed is well-formed XML and the title reads back without the control character

#### Scenario: deleted record hidden
- GIVEN a delta that tombstones a record
- WHEN a search would match it
- THEN it is not returned

### Requirement: Categories
The server SHALL map IA mediatypes to Newznab categories by the design table
and SHALL filter by `cat` matching category families (same thousand).

#### Scenario: category filter
- GIVEN an audio record and a movies record both matching `q`
- WHEN a client searches with `cat=3010`
- THEN only the audio record is returned

### Requirement: Bounded search
A search SHALL do bounded work: an empty query SHALL return a valid feed
with zero items without reading the index; `offset + limit` SHALL be capped
by a configured window; each search SHALL be limited to a configured number
of index chunk reads and, over that budget, SHALL return zero items marked
by a `X-Torznab-Truncated: budget` header; concurrent searches SHALL be
limited. `torznab:response` SHALL report the offset and the number of matches
found within the scanned window.

#### Scenario: empty query
- WHEN a client requests `/api?t=search` or `/api?t=search&q=`
- THEN the feed is valid with zero items and `total="0"`, and no index chunk was read

#### Scenario: paging
- GIVEN 30 matching records
- WHEN a client requests `limit=10&offset=20`, then `offset=25`
- THEN it receives the 21st–30th records, then the 26th–30th, with total ≥ the number seen

#### Scenario: budget exceeded
- GIVEN a search budget of 1 chunk and a query that needs more
- WHEN the client searches
- THEN the feed has zero items and the header `X-Torznab-Truncated: budget`

#### Scenario: bad parameter
- WHEN a client sends `limit=abc`
- THEN the response is an `error` element with code 201
