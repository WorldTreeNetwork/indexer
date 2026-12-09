# serve-torznab Specification

## Purpose

A Torznab API on the index-server HTTP listener so torrent automation (Prowlarr, Jackett-style aggregators, Sonarr, Radarr, Lidarr) can search the mirrored index by title and receive, per hit, the Internet Archive's own `.torrent` as the download link and a magnet that carries the Archive's trackers and webseed, with category mapping and bounded search work.

## Requirements

### Requirement: Torznab capabilities
The server SHALL answer `GET /api?t=caps` with a Torznab caps document
declaring limits (max 100, default 50), `q`-only search for the search,
tv-search, movie-search, music-search, audio-search and book-search
functions, and the categories 2000, 3000, 4000, 5000, 7000 and 8000. It SHALL
accept and ignore `apikey`. The server SHALL accept exactly the search
functions that document advertises as available, under these `t` values:
`search` for search, `tvsearch` for tv-search, `movie` for movie-search,
`music` for music-search, `audio` for audio-search, and `book` for
book-search. A `t` value with no available function SHALL be an error 202.

#### Scenario: caps shape
- GIVEN a running server
- WHEN a client requests `/api?t=caps&apikey=anything`
- THEN the response is well-formed XML whose root is `caps` with `server`, `limits`, `searching` and `categories` children as declared

#### Scenario: advertised audio function is accepted
- GIVEN a running server and the caps document advertises `audio-search` available
- WHEN a client requests `/api?t=audio&q=live`
- THEN the response is a Torznab RSS feed, not an `error` element with code 202

#### Scenario: unknown or missing function
- WHEN a client requests `/api?t=nope`, or `/api` without `t`
- THEN the response is an `error` element with code 202, or 200 respectively

### Requirement: Title search with magnet results
The server SHALL answer `t=search`, `t=tvsearch`, `t=movie`, `t=music`,
`t=audio` and `t=book`, using only `q`, with an RSS 2.0 feed in the Torznab
namespace. `t=search` applies no category of its own. `t=tvsearch`,
`t=movie`, `t=music`, `t=audio` and `t=book` SHALL restrict matches to
category families 5000, 2000, 3000, 3000 and 7000 respectively, matched the
same way as `cat` (same thousand). When the request also gives `cat`, the
server SHALL keep only the requested ids in that family; when none remain,
it SHALL return a valid feed with zero items and `total="0"` and SHALL NOT
read the index. When `cat` is absent, that family id is the filter. When a ranked
title index is ready, the feed SHALL hold one item per match of that index,
by the matching and relevance order of `/v1/search`: every analyzed query term
matches the title or the identifier's components, ties by ascending
identifier. A request SHALL use one served manifest and at most one ranked
index state from start to finish; items SHALL be read from the served
manifest, and a match the served manifest no longer holds, or whose served
categories no longer match the effective category filter, SHALL be left out
without refilling the page. Otherwise (no ready index, or indexing turned
off) the feed SHALL hold one item per visible record whose title tokens
include every query token and whose categories match the effective filter,
in identifier order. Each item SHALL carry the title, a download
link and an enclosure whose `url` is
`https://archive.org/download/<percent-encoded identifier>/<same>_archive.torrent`
with `type` `application/x-bittorrent` and `length` the size, the size, a
pubDate equal to the served manifest's creation time, the mapped categories,
and `torznab:attr` entries for category, size, infohash and magneturl. The
magneturl SHALL be a magnet whose parameters are, in order, `xt` of the v1
infohash, `dn` of the display title, one `tr` per Archive tracker, one `tr`
per extra tracker, `ws` of the webseed when that value is non-empty, and
`xs` of that same `.torrent` URL. The Archive trackers SHALL default to
`http://bt1.archive.org:6969/announce` then
`http://bt2.archive.org:6969/announce`, and the webseed SHALL default to
`https://archive.org/download/`. A configured Archive-tracker list SHALL
replace that default, and a configured webseed SHALL replace that default;
an empty configured value SHALL omit that part. Extra trackers
(`--torznab-tracker`) SHALL be appended after the Archive trackers. The
identifier SHALL be percent-encoded with every byte outside the RFC 3986
unreserved set encoded, in both path positions of that URL, and `xs` SHALL
percent-encode the whole `.torrent` URL. The server SHALL NOT fetch that
file and SHALL NOT promise that it exists or that its infohash equals the
record. Item magnets SHALL NOT copy `tracker.announce_urls`. It SHALL NOT
emit seeders or peers.

#### Scenario: title query returns the torrent file and a magnet
- GIVEN records titled "Grateful Dead Live 1977" and "Live Jazz Night" and no tracker flags
- WHEN a client requests `/api?t=search&q=live+dead`
- THEN exactly the first record is returned with `link` and enclosure `url` equal to `https://archive.org/download/<its identifier>/<its identifier>_archive.torrent`, enclosure type `application/x-bittorrent`, and a `torznab:attr` `infohash` equal to its infohash
- AND `magneturl` is `magnet:?xt=urn:btih:<its infohash hex>&dn=...&tr=http%3A%2F%2Fbt1.archive.org%3A6969%2Fannounce&tr=http%3A%2F%2Fbt2.archive.org%3A6969%2Fannounce&ws=https%3A%2F%2Farchive.org%2Fdownload%2F&xs=<that .torrent URL, percent-encoded>`

#### Scenario: configured trackers
- GIVEN extra tracker URLs configured with `--torznab-tracker`, and the Archive defaults left in place
- WHEN a search returns an item
- THEN its magnet carries the two Archive `tr` parameters and then one percent-encoded `tr` per extra tracker, in order

#### Scenario: archive list and webseed cleared
- GIVEN the Archive tracker list is configured empty and the webseed is configured empty, with no extra trackers
- WHEN a search returns an item
- THEN the magnet has `xt`, `dn` and `xs`, and no `tr` or `ws`, and the link is still the Archive `.torrent` URL

#### Scenario: identifier is percent-encoded
- GIVEN a record whose identifier contains a space, `&`, and a character outside the unreserved set
- WHEN it is returned
- THEN both path segments of the `.torrent` URL are that identifier percent-encoded, the suffix `_archive.torrent` is literal, and `xs` percent-encodes that URL so each `%` in the path is `%25`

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
- WHEN a client requests `/api?t=search&q=...` for a `q` that `/v1/search` answers from the index (not an exact lookup)
- THEN the items come in the order `/v1/search` returns them

#### Scenario: typed function keeps ranked order inside its family
- GIVEN a ready ranked index and records of more than one category whose relevance order for `q` differs from identifier order
- WHEN a client requests the same `q` with `t=audio`
- THEN the items are the audio-family subset of what `/v1/search` would return, in that order

#### Scenario: scan when not ready
- GIVEN no ready ranked index, or indexing turned off
- WHEN a client searches
- THEN the items are the title-token matches that pass the effective category filter, in identifier order

#### Scenario: audio and music functions restrict to audio
- GIVEN an audio record and a movies record both matching `q`, and no `cat`
- WHEN a client requests `t=audio` with that `q`, and again `t=music` with that `q`
- THEN each response contains only the audio record

#### Scenario: movie, tv and book functions
- GIVEN a movies record, a movies record in a TV collection, an audio record and a texts record, all matching `q`, and no `cat`
- WHEN a client requests `t=movie`, then `t=tvsearch`, then `t=book`
- THEN movie returns both movies records, tvsearch returns only the TV-collection record, and book returns only the texts record

#### Scenario: search does not imply a family
- GIVEN an audio record and a movies record both matching `q`
- WHEN a client requests `t=search` with that `q` and no `cat`
- THEN both records are returned

#### Scenario: cat outside the function family
- GIVEN an audio record matching `q`
- WHEN a client requests `t=audio` with that `q` and `cat=2000`
- THEN the feed is valid with zero items and `total="0"`, and no index chunk was read

#### Scenario: cat inside the function family
- GIVEN an audio record and a movies record both matching `q`
- WHEN a client requests `t=audio` with that `q` and `cat=3010`
- THEN only the audio record is returned

### Requirement: Categories
The server SHALL map IA mediatypes to Newznab categories by the design table
and SHALL filter by `cat` matching category families (same thousand).

#### Scenario: category filter
- GIVEN an audio record and a movies record both matching `q`
- WHEN a client searches with `cat=3010`
- THEN only the audio record is returned

### Requirement: Search limits
A search SHALL respect these limits, and only these: an empty general
search (an accepted `t`, including a typed function, with no Torznab query
tokens, including a missing `q`, a blank `q`, or a `q` the Torznab tokenizer
reduces to nothing) SHALL, when a ranked index is published for the
request's edition, return a bounded page of that index ordered by each
document's catalogue segment sequence descending and, for equal sequences,
by identifier ascending, honouring `cat`, `limit`, `offset` and the ranked
depth limit. A typed function SHALL restrict that page to its category
family intersected with the client's `cat`. When that intersection is empty
the feed SHALL have zero items and SHALL read nothing, and this check SHALL
happen before the feed is read. The channel description of every response answered from that edition feed
SHALL say the order is by catalogue edition, not upload date, including a
zero-item response marked `depth`, `busy` or `budget`. A response that
read nothing SHALL keep the description unchanged. The same
empty search SHALL return a valid feed with zero items and SHALL read
nothing when no ranked index is published. A search that has Torznab tokens
but no analyzed ranked terms SHALL stay an empty ranked result and SHALL
NOT be served as this feed. Scan results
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

#### Scenario: empty query without a ranked index
- GIVEN no ranked index is published
- WHEN a client requests `/api?t=search`, `/api?t=search&q=`, `/api?t=search&q=%20--%20`, or an accepted typed function with no `q`
- THEN the feed is valid with zero items and `total="0"`, and no index chunk was read

#### Scenario: empty general search from the newest segment
- GIVEN a ready ranked index whose documents carry their catalogue segment sequence
- WHEN a client requests `/api?t=search` or `/api?t=search&q=` with no `cat`
- THEN the items are a page of that index, newest catalogue segment first and identifier ascending within a sequence, `total` is the number of documents, and the channel description says the order is by catalogue edition, not upload date

#### Scenario: empty search keeps cat, limit, offset and depth
- GIVEN a ready ranked index and a ranked depth of 20
- WHEN a client requests an empty `t=search` with `cat`, `limit` and `offset`, including a page whose `offset + limit` exceeds the depth
- THEN the page and `total` are the category-matching documents in edition order, and the page past the depth has zero items, that same total and `X-Torznab-Truncated: depth`

#### Scenario: empty typed search stays inside its family
- GIVEN a ready ranked index with television, movie and audio records in more than one catalogue segment
- WHEN a client requests `t=tvsearch` with no `q`, and `t=movie&cat=2000` with no `q`
- THEN each feed is the edition-ordered page restricted to that function's family, newest catalogue segment first, and the channel description says the order is by catalogue edition, not upload date

#### Scenario: empty typed search outside its family reads nothing
- GIVEN a ready ranked index
- WHEN a client requests `t=audio&cat=2000` with no `q`
- THEN the feed is valid with zero items and `total="0"`, and no index chunk was read

#### Scenario: tokens the ranked analyzer drops are not the empty feed
- GIVEN a ready ranked index and a query token the ranked analyzer drops
- WHEN a client requests `t=search` with that token
- THEN the feed has zero items and `total="0"` and is not a page of the catalogue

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
