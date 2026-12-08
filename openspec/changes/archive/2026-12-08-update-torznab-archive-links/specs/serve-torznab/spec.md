## MODIFIED Requirements

### Requirement: Title search with magnet results
<!-- base: bd79410bb48d740418cb415462aa8b23bdb76ed3 openspec/specs/serve-torznab/spec.md -->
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
query token, in identifier order. Each item SHALL carry the title, a download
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
- WHEN a client requests `/api?t=search&q=...`, or the same `q` with `tvsearch`, `movie`, `music` or `book`, for a `q` that `/v1/search` answers from the index (not an exact lookup)
- THEN the items come in the order `/v1/search` returns them

#### Scenario: scan when not ready
- GIVEN no ready ranked index, or indexing turned off
- WHEN a client searches
- THEN the items are the title-token matches in identifier order
