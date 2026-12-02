# serve-index-torrent Specification

## Purpose

The adopted index snapshot published as one BitTorrent v1 torrent: metainfo built once per snapshot off the request path from the pinned layout, torrent and magnet routes, a webseed served from the packs, and the torrent's infohash registered with this process's tracker for the life of that snapshot, so a stock client can fetch the index.

## Requirements

### Requirement: v1 metainfo from the pinned layout
The server SHALL publish the adopted snapshot as one BitTorrent v1
multi-file metainfo. The info dict SHALL contain only `files`, `name`,
`piece length`, and `pieces`, with keys in raw-byte order. `piece length`
SHALL be the snapshot's chunk size. `name` SHALL be `index-` plus the
manifest id in lowercase hex. Each `torrent_layout` file SHALL be one
`files` entry, in layout order, with `length` equal to the piece length
and `path` the layout path split on `/`. The server SHALL NOT emit
`meta version`, `file tree`, or `piece layers`, and SHALL NOT modify
`crates/index-format`.

#### Scenario: chunk files are one piece each
- GIVEN a snapshot whose layout has two chunk files
- WHEN the metainfo is built
- THEN `files` lists those two paths first, each with `length` equal to
  the chunk size, and the first 40 bytes of `pieces` are those two SHA-1s
  from the layout

#### Scenario: a layout length that is not the piece length fails the build
- GIVEN a layout file whose `length` is not the piece length
- WHEN the build runs
- THEN no new torrent is published and the previous published torrent, if
  any, stays registered

### Requirement: manifest file and its short piece
The server SHALL append one file, path `~manifest.ixsm`, whose bytes are
the published snapshot's signed manifest. The `pieces` string SHALL
continue with one SHA-1 per slice of those bytes, slices of `piece length`,
the final slice being the remainder. That remainder SHALL be hashed as
itself, with no zero padding. The torrent SHALL stay multi-file when the
snapshot has no chunk files. The manifest SHALL start on a piece boundary
because every preceding file is exactly one piece.

#### Scenario: short tail
- GIVEN a signed manifest of 8,000,000 bytes and a piece length of 262,144
- WHEN the metainfo is built
- THEN the manifest contributes 31 piece hashes and the last hash is
  SHA-1 of the final 135,680 bytes

#### Scenario: manifest bytes match /manifest
- GIVEN a published torrent
- WHEN a client reads the `~manifest.ixsm` member
- THEN the bytes equal the current response body of `GET /manifest` for
  that same published snapshot

### Requirement: build once, off the request path, bounded
The server SHALL build the metainfo at most once per adopted snapshot,
on a blocking thread, and SHALL NOT build it while serving a request.
The build SHALL NOT read segment packs. For 75,000 chunk files of piece
length 262,144, a manifest of 8,000,000 bytes, the name form above, one
announce URL `http://index.example/announce`, and one webseed URL
`http://127.0.0.1:8080/webseed/`, the info dict SHALL be 6,300,793 bytes
and the full metainfo SHALL be 6,300,940 bytes. Extra allocation during
that build SHALL stay under 32 MiB and SHALL be released except for the
retained metainfo and the snapshot `Arc` already in service. Several
adopts during one build SHALL result in one follow-up build of the
snapshot that is current when the build finishes. Snapshots skipped that
way SHALL NOT be registered.

#### Scenario: two requests do not build twice
- GIVEN a published torrent
- WHEN two clients fetch `/index.torrent`
- THEN both receive the retained bytes and no second build runs

#### Scenario: measured size
- GIVEN 75,000 layout files of piece length 262,144 and an 8,000,000-byte
  manifest, with the announce and webseed strings named in this
  requirement
- WHEN the production encoder runs
- THEN the info dict is 6,300,793 bytes and the metainfo is 6,300,940
  bytes

### Requirement: torrent and magnet routes
The server SHALL serve `GET` and `HEAD /index.torrent` as
`application/x-bittorrent` and `GET` and `HEAD /index.magnet` as
`text/plain; charset=utf-8`. The magnet SHALL be one line ending in a
single newline: `xt` (urn:btih and 40 lowercase hex of the infohash),
`dn` (the torrent name), one `tr` per `tracker.announce_urls` entry in
order, then `ws` when a webseed URL exists. Before a torrent is
published, both routes SHALL return 503, `Retry-After: 1`, an empty
body, and no ETag. After publication the ETag SHALL be the strong quoted
manifest id, `Cache-Control` SHALL be `no-cache`, and a matching
`If-None-Match` SHALL return 304 by calling `http::not_modified` before
the body is built. That 304 SHALL also include `x-manifest-sequence` of
the published snapshot. The 200 responses SHALL include it too. Webseed
404s and disabled-route 404s SHALL be JSON `{"error": "<message>"}`.
`http::error` and `none_match` SHALL stay private. Announce URLs SHALL be
`tracker.announce_urls` and SHALL NOT be `torznab.trackers`. An empty
announce list SHALL omit `announce`, `announce-list`, and `tr`.

#### Scenario: first fetch before the build
- GIVEN a server that has not finished its first build
- WHEN a client fetches `/index.torrent` or `/index.magnet`
- THEN the status is 503, `Retry-After` is 1, the body is empty, and
  there is no ETag

#### Scenario: etag follows the manifest id
- GIVEN a published torrent for manifest id H
- WHEN a client fetches `/index.torrent` with `If-None-Match: "H"`
- THEN the status is 304 and the ETag is `"H"`

### Requirement: webseed
The server SHALL serve `GET` and `HEAD /webseed/{name}/{*path}`. `{*path}`
is the axum remainder without a leading slash. The name SHALL match the
published torrent name. The path `~manifest.ixsm` SHALL return the signed
manifest. A path `s` + 20 digits + `/` + `c` + 10 digits SHALL return that
chunk from the published snapshot. `http.rs` SHALL extract
`not_modified(headers, etag, cache_control) -> Option<Response>`,
`load_verified(h) -> Result<Bytes, Response>`, and
`bytes_response(body, etag, cache_control, headers)`. `not_modified`
SHALL run before `load_verified`. `bytes_response` SHALL NOT check
`If-None-Match`. `GET /chunks/{root}` SHALL call the three in that order
and its responses SHALL NOT change, including 304 before any hashing.
A webseed chunk SHALL call the three. The manifest file SHALL call
`not_modified` and `bytes_response` and SHALL NOT call `load_verified`.
Any other name or path SHALL be 404 `not in the current index torrent`,
as JSON `{"error": "<message>"}`. The response SHALL
be a slice of one chunk or of the signed manifest, never a copy of a
segment. A corrupt chunk SHALL be 500 `chunk failed verification; not
served`. While a newer snapshot is still building, webseed SHALL keep
reading the published snapshot.

`url-list` SHALL be a one-element list. `--index-webseed-url` supplies
it when the value is `http://` or `https://`, with a trailing `/`
appended if missing; any other value is omitted and startup still
succeeds. `--index-webseed-from-bind` supplies `http://{bound}/webseed/`
only when no explicit URL is set and the bound address is a specific IP.
An unspecified bind address SHALL NOT be turned into a URL.

#### Scenario: multi-file webseed path
- GIVEN a published torrent whose `url-list` is `http://127.0.0.1:9/webseed/`
  and whose name is `index-H`
- WHEN a client requests `GET /webseed/index-H/s{seq}/c{index}` with a
  single `Range`
- THEN the status is 206 and the body is that byte range of the chunk
  `chunk_at` returns for the published snapshot

#### Scenario: yesterday's name
- GIVEN the published name is `index-NEW`
- WHEN a client requests `/webseed/index-OLD/s00000000000000000000/c0000000000`
- THEN the status is 404 and the body is not chunk bytes

#### Scenario: unspecified bind does not invent a URL
- GIVEN no `--index-webseed-url` and `--index-webseed-from-bind` with a
  bind address of `0.0.0.0`
- WHEN the torrent is built
- THEN the metainfo has no `url-list`

### Requirement: registered infohash lifecycle
On each build that the server publishes, it SHALL unregister the previous
index-torrent infohash when that hash differs, then
`register_tracked_infohash` the new one, then store the new torrent for
HTTP. Steady state SHALL occupy one extra slot. If registration returns
`ExtraCapFull`, the server SHALL still store the new torrent, SHALL leave
the new hash unregistered, SHALL NOT re-register the old hash, and SHALL
try again on the next adopt. A client whose torrent is no longer the
published one SHALL get `unregistered torrent` from announce and a 404
from webseed. The previous hash SHALL stay registered until the swap
begins. The swap is unregister, then register, then store, with no build
between those steps. An announce of the old hash inside that window MAY
be `unregistered torrent`. The old webseed name SHALL keep working until
the store.
Registration state SHALL be process memory only, the same as the tracker
extra set. The config field `enabled` SHALL default to true. When it is
false the server SHALL NOT register an index-torrent hash and the three
routes SHALL return 404.

#### Scenario: reload swaps the extra
- GIVEN a published torrent with infohash A
- WHEN a newer snapshot is adopted and its build finishes with infohash B
- THEN A is not an extra, B is an extra, and `/index.torrent` is the
  metainfo whose infohash is B

#### Scenario: cap full still serves the bytes
- GIVEN `max_extra` is 0
- WHEN the first build finishes
- THEN `/index.torrent` is 200 and an announce of its infohash is
  `unregistered torrent`

#### Scenario: disabled leaves the extra set alone
- GIVEN `enabled` is false and `max_extra` is 1
- WHEN the server has started
- THEN `register_tracked_infohash` of a new hash succeeds

### Requirement: stock client completes from the webseed
An integration test SHALL start the server on a fixture, fetch
`/index.torrent`, and run aria2c 1.37.0 so that only the webseed can
supply data. The aria2c arguments SHALL include `--bt-exclude-tracker=*`,
`--enable-dht=false`, `--enable-dht6=false`, `--bt-enable-lpd=false`,
`--enable-peer-exchange=false`, `--seed-time=0`, and
`--bt-stop-timeout=60`. They SHALL NOT include `--bt-max-peers=0`. The
downloaded files SHALL equal the fixture's chunk bytes and the signed
manifest. `aria2c --show-files=true -S` SHALL agree with the magnet on
the infohash and with the layout on paths, lengths, and piece length. A
bencode decoder in the test, separate from the production encoder, SHALL
check the `pieces` string against the manifest SHA-1s and the unpadded
manifest tail. If aria2c cannot be executed, the test SHALL abort with
the message `SKIP serve-index-torrent: aria2c is not on PATH` and SHALL
NOT pass.

#### Scenario: webseed only
- GIVEN aria2c 1.37.0 is on PATH and the server is publishing a fixture
  with `webseed_from_bind`
- WHEN the test runs aria2c with the flags in this requirement
- THEN aria2c exits 0 and every file matches the fixture

#### Scenario: aria2c absent
- GIVEN aria2c cannot be executed
- WHEN the integration test runs
- THEN it aborts with `SKIP serve-index-torrent: aria2c is not on PATH`
  and is not a pass
