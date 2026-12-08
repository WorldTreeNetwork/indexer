# serve-torznab Specification

## Purpose

A Torznab API on the index-server HTTP listener so torrent automation (Prowlarr, Jackett-style aggregators, Sonarr, Radarr, Lidarr) can search the mirrored index by title and receive magnet links, with category mapping and bounded search work.

## Requirements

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
using only `q`) with an RSS 2.0 feed in the Torznab namespace. When a ranked
title index is ready, the feed SHALL hold one item per match of that index,
by the matching and relevance order of `/v1/search`: every analyzed query term
matches the title or the identifier's components, ties by ascending
identifier. A request SHALL use one served manifest and at most one ranked
index state from start to finish; items SHALL be read from the served
manifest, and a match the served manifest no longer holds, or, with `cat`
given, whose served categories no longer match it, SHALL be left out without
refilling the page. Otherwise (no ready index, or indexing turned off) the
feed SHALL hold one item per visible record whose title tokens include every
query token, in identifier order. Each item SHALL carry the title, a magnet link built from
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

#### Scenario: ranked order
- GIVEN a ready ranked index and records whose relevance order for `q` differs from identifier order
- WHEN a client requests `/api?t=search&q=...`, or the same `q` with `tvsearch`, `movie`, `music` or `book`, for a `q` that `/v1/search` answers from the index (not an exact lookup)
- THEN the items come in the order `/v1/search` returns them

#### Scenario: scan when not ready
- GIVEN no ready ranked index, or indexing turned off
- WHEN a client searches
- THEN the items are the title-token matches in identifier order

### Requirement: Categories
The server SHALL map IA mediatypes to Newznab categories by the design table
and SHALL filter by `cat` matching category families (same thousand).

#### Scenario: category filter
- GIVEN an audio record and a movies record both matching `q`
- WHEN a client searches with `cat=3010`
- THEN only the audio record is returned

### Requirement: Search limits
A search SHALL respect these limits, and only these: an empty query SHALL
return a valid feed with zero items without reading the index; scan results
SHALL come from a candidate
prefix of at most the configured window plus one lookahead record; each search
SHALL cause at most a configured number of chunk reads from the packs (index
cache misses) and, over that budget, SHALL return zero items marked by
`X-Torznab-Truncated: budget`; at most a configured number of searches SHALL
execute at once, each holding its permit until its index work ends, and at
most a configured number SHALL wait, further ones answered with zero items and
`X-Torznab-Truncated: busy`. For a search answered from the ranked index the
window SHALL NOT apply: `torznab:response` SHALL report the offset and the
exact number of matches in the index's edition that satisfy `cat`, `offset`
and `limit` SHALL page over those matches, and when `offset + limit` exceeds
the configured ranked depth the feed SHALL have zero items, the same exact
total and `X-Torznab-Truncated: depth`. For a scan, `torznab:response` SHALL
report the offset and the
number of category-matching candidates; when the candidate scan was cut short
that number is a lower bound and the response SHALL carry
`X-Torznab-Truncated: window`. The feed channel SHALL carry `title`, `link`
and `description`. Work on chunks already cached by the index (shadowed
candidates, stream priming, cache population by other requests) is not
limited by these settings.

#### Scenario: empty query
- WHEN a client requests `/api?t=search` or `/api?t=search&q=`
- THEN the feed is valid with zero items and `total="0"`, and no index chunk was read

#### Scenario: paging
- GIVEN no ranked index, 30 matching records and a window of 28
- WHEN a client requests `limit=10&offset=10`, then `offset=20`, then `offset=28`
- THEN it receives the 11th–20th records with a lower-bound total above 20 and the window header, then the 21st–28th (clamped), then zero items with the window header

#### Scenario: exact total
- GIVEN no ranked index, 30 matching records and the default window
- WHEN a client requests `limit=100&offset=25`
- THEN it receives the 26th–30th records, `total="30"` and no truncation header

#### Scenario: selective category beyond the prefix
- GIVEN no ranked index, a window of 10, ten matching movies records and then one matching audio record
- WHEN a client searches with `cat=3000`
- THEN zero items are returned with the window header

#### Scenario: warm cache is not charged
- GIVEN a query that succeeds with the default budget
- WHEN it is repeated with a budget of 1 while its chunks are cached
- THEN it makes no pack reads, so the budget (which counts pack reads, not cache hits) cannot be exceeded

#### Scenario: limited execution and cancellation
- GIVEN at most one executing search
- WHEN many searches overlap, and a client abandons a search while it executes
- THEN no more than one ever executes at once, the abandoned search's permit is released only when its index work ends, and a following search succeeds on the reused pool

#### Scenario: budget exceeded
- GIVEN a search budget of 1 chunk and a query that needs more
- WHEN the client searches
- THEN the feed has zero items and the header `X-Torznab-Truncated: budget`

#### Scenario: bad parameter
- WHEN a client sends `limit=abc`, `offset=-1`, `offset=99999999999999999999`, `cat=tv`, or more than 16 query tokens
- THEN the response is an `error` element with code 201

#### Scenario: ranked total past the window
- GIVEN a ready ranked index, a window of 10 and 30 matching records
- WHEN a client requests `limit=10&offset=20`
- THEN it receives the 21st–30th by relevance, `total="30"` and no truncation header

#### Scenario: ranked category filter is exact
- GIVEN a ready ranked index, a window of 10, matching movies (some in a TV collection), audio, etree, software, texts and other records
- WHEN a client searches with each of `cat` 2000, 3000, 4000, 5000, 7000, 8000, a list of two, and 6000
- THEN each `total` and item set is exactly the records whose mapped categories match, and 6000 gives none

#### Scenario: ranked search of nothing to return
- GIVEN a ready ranked index and 30 matches
- WHEN a client requests `limit=0`
- THEN there are zero items and `total="30"`

#### Scenario: stale matches during catch-up
- GIVEN a ready index for sequence n with matching records A (audio) and B, and an adopted sequence n+1 that tombstones B and makes A texts
- WHEN a client searches with `cat=3000` before the index catches up
- THEN neither is an item, and `total` is that of sequence n

#### Scenario: ranked limits
- GIVEN a ready ranked index
- WHEN the admission queue is full, or reading the page records exceeds the chunk budget
- THEN the feed has zero items and `X-Torznab-Truncated` is `busy` or `budget`

#### Scenario: ranked page past the depth
- GIVEN a ready ranked index and a ranked depth of 20 with 30 matches
- WHEN a client requests `offset=20&limit=10`
- THEN there are zero items, `total="30"` and `X-Torznab-Truncated: depth`
