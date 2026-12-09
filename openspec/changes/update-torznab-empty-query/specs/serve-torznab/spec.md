## MODIFIED Requirements

### Requirement: Search limits
<!-- base: e09e2fb35fd760ddaf19737b897e89b6af533d0f openspec/specs/serve-torznab/spec.md -->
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
