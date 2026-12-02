---
spike_id: ia-scrape-stale-response
hypothesis_id: null
source_synthesis: null
run_at: 2026-12-02T03:22:11Z
time_spent_min: 25
verdict: go
version-pinned: null
---

# Spike: stale scrape responses are keyed by the fields string

## Claim Tested

The Internet Archive scrape endpoint can serve one query's body again for a
different `q` when the `fields` string is unchanged, and a fields string it
has not just served is answered from the origin, honoring `q` and `cursor`.

## Minimal Test

Thirty-five GETs, one at a time, at least 2.5 seconds apart, against
`https://archive.org/services/search/v1/scrape`. User-Agent
`index-crawler/0.1 (metadata-only; operator contact unset)`,
`Cache-Control: no-cache`, `Pragma: no-cache`. Queries stayed inside
`collection:nasa` (movies, audio, image, and an `oai_updatedate` range).
`count` was 100 except where noted. No crawl of the archive. Raw logs are
`evidence.log`. The scripts are `probe.py` and `follow.py`.

## Evidence

Every body below was JSON. Every response header set `Cache-Control: no-cache`.
None sent `Age` or `X-Cache`. A hit came back in about 60–100 ms. A miss took
about 200–2000 ms.

- Movies `fields=identifier,mediatype` returned `total` 13781, first
  `02-Expedition61_Landing_NTV_2020_0206_1300820`, mediatype `movies` (1543 ms).
  Audio with that same fields string returned that same page (84 ms). Image
  with that same string returned it again (80 ms). Audio with the fields
  reversed (`mediatype,identifier`) returned `total` 5591, first
  `01-01-17_Space-to-Grounds.zip`, mediatype `audio` (417 ms). Image with
  that reversed string then returned the audio page (64 ms).
- The same pattern repeated with `identifier,oai_updatedate` versus
  `oai_updatedate,identifier`: movies page, then the movies page served for
  audio, then a fresh audio page.
- `count=200` was its own slot. Movies at 200 was a miss (650 ms, 200 items,
  `total` 13781). Audio at 200 with the same fields was that movies page
  (95 ms), not the count=100 movies page.
- Swapping the parameter order to `q`, `count`, `fields` did not bust the
  slot. Audio with `fields=identifier,publicdate` still returned the movies
  page that had just been stored under that fields string (101 ms).
- Repeating movies with `fields=identifier,addeddate` returned the same first
  identifiers (199 ms, then 65 ms). The reversed fields string was a miss
  (227 ms) and returned those same identifiers. Field order changes the cache
  key, not the result of a fresh query.
- Cursor, cold fields string `title,identifier,mediatype`. Page 1 of movies
  was a miss (489 ms), last identifier
  `2020_0209_Cygnus_CRS-13_launch-scrub_1301694.mp4`, `total` 13781. The next
  request, same query, same fields, that cursor, returned the same items and
  the same `total` in 100 ms, and added `previous`. It did not advance.
  The same cursor with a new fields string `mediatype,title,identifier` was a
  miss (550 ms): `total` 13681, first identifier
  `2020_0209_Cygnus_CRS-13_launch-scrub_1301694.mxf` (strictly after the
  previous last), mediatype `movies`.
- A token the API does not know works as that new string.
  `fields=identifier,mediatype,c001` movies page 1 (193 ms).
  `fields=identifier,mediatype,c002` plus the page-1 cursor was page 2
  (933 ms, `total` 13681, same first identifier as above).
  Audio with `c001` returned the movies page 1 (101 ms).
- `fields=identifier,mediatype,nosuchfieldzzz` for `collection:nasa` was a
  miss (463 ms) and returned items (`total` 208899, mediatype `image`). The
  unknown name was not an error.
- `collection:nasa AND oai_updatedate:[2020-01-01 TO *]` with a fresh fields
  string returned `total` 120910 (2039 ms). The first item's
  `oai_updatedate` list contains `2009-08-26` and `2023-02-23`. The same
  fields string on the movies query then returned that page (82 ms).
- One TTL trial. The movies body stored at 03:16:12Z under
  `identifier,oai_updatedate` was still served for audio at 03:18:05Z
  (about 110 s, 78 ms). At 03:20:10Z that audio query was a miss (2212 ms)
  and returned the audio page (`total` 5591). One fields string, one client.
  This does not pin an exact lifetime, and it does not show whether a hit
  refreshes the timer.
- `_=x` was HTTP 400 JSON
  `{"error":"invalid request parameter _.","errorType":"InvalidArgumentException"}`,
  not an HTML body. `count=101` with an unused fields string was HTTP 200
  JSON, 101 items, `total` 208899 for `collection:nasa`. The documented
  minimum is 100, so 101 is legal. Each of these is one response.
- Client address was not varied. All requests came from one host.

## Verdict: go

A fields string this client has not used in the last few minutes is answered
from the origin, and that answer honors `q` and `cursor`. Reusing the string
serves the previous body for a different `q` and for the next cursor. The
default whole-archive crawl can avoid that by putting a token derived from
the query, the page index, and the attempt into `fields` on every request.
Item checks are still required: a cache hit is internally sorted, so the
page-order rule does not see it. `mediatype`, `collection`, `identifier`, and
the date fields the crawler already requests are checkable. `*:*` matches
every item, so only the token protects it. A date list can contain days
outside the range; a fresh `oai_updatedate` page did. Membership has to
accept an item when any listed value falls inside the range.

## Confidence

- High: the fields string, not `q` and not parameter order, selects the
  cached body. Shown across several fields strings, including a reused token.
- High: `count` is part of the key. `count=100` and `count=200` did not
  share a body.
- High: a cursor does not select the next page while the fields string is
  unchanged, including on the first cursor request after page 1 with no
  other query in between. A new fields string with that cursor does.
- High: when the response is fresh, the `oai_updatedate` range is honored,
  and an item's date list can also contain earlier days.
- Medium: the cached body lasted more than a minute and was gone by about
  four minutes, in one trial on one fields string.
- Low: anything about other clients, other source addresses, or a stable TTL.
- One response each: the `_` parameter is a JSON 400, `count=101` is a normal
  page, and an unknown field name is ignored rather than rejected.
