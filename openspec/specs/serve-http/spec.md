# serve-http Specification

## Purpose

The index-server binary's data directory and HTTP surface: segment packs written under one publish lock, the signed manifest, content-addressed chunks served zero-copy after one verification, point lookups by identifier and infohash, and manifest hot swap. Every other protocol attaches to this one process.

## Requirements

### Requirement: Data directory and packs
The server SHALL read its index from a data directory holding `manifest.ixsm`
(a signed manifest) and, for each segment the manifest lists, a pack file
`segments/s{seq:020}.seg` of exactly `chunks × chunk_size` bytes whose chunk
`i` is bytes `[i·chunk_size, (i+1)·chunk_size)`. A published pack SHALL NOT
be replaced or rewritten by the server or its writers: a pack writer SHALL be
exclusive per seq and SHALL refuse to publish over an existing pack. The
`import` operation SHALL accept only a manifest that verifies with the trusted
key and is newer than the installed one (re-importing the installed id is a
no-op apart from writing missing packs), SHALL write every missing pack from a
chunk source verifying each chunk, SHALL refuse an existing pack of the wrong
length or, unless the installed manifest lists the same descriptor, whose
chunks do not hash to the manifest's, and SHALL install the manifest last by
atomic rename. An exact-length pack whose descriptor the installed manifest
already lists identically SHALL be kept without rehashing. A failed import
SHALL leave the previously installed manifest in place. All publication
(pack writers, import, manifest install) SHALL hold one exclusive per-directory
publisher lock from the freshness check through the manifest rename, and the
manifest SHALL be written through a unique temporary file.

#### Scenario: import then serve
- GIVEN a signed manifest and its chunks in an `FsStore`
- WHEN `import` runs into an empty data directory and the server starts on it
- THEN every chunk the manifest lists is served with its exact bytes

#### Scenario: concurrent writers for one seq
- GIVEN a pack writer open for seq s
- WHEN a second writer is created for seq s, or a writer commits where a pack for s already exists
- THEN it fails and the existing pack is unchanged

#### Scenario: failed import keeps the prior manifest
- GIVEN an installed manifest and a leftover pack whose bytes do not match the next manifest
- WHEN that next manifest is imported
- THEN import fails, the pack is unchanged, and the installed manifest is still the prior one

#### Scenario: concurrent imports
- GIVEN an installed manifest n and a publisher holding the lock
- WHEN another import of n+1 starts, and the holder installs n+2 and releases
- THEN the n+1 import waits, then is refused as not newer; the installed manifest is n+2 and always parses

#### Scenario: unchanged pack missing or truncated
- GIVEN an installed manifest whose segment s pack was deleted, or truncated, offline
- WHEN a successor that keeps s unchanged is imported
- THEN a missing pack is rewritten from the source with verification, and a truncated pack makes import fail without touching the pack or the manifest

#### Scenario: missing pack refuses startup
- GIVEN a data directory whose manifest lists a segment with no pack
- WHEN the server starts
- THEN it exits with an error naming the segment

### Requirement: Signed manifest over HTTP
The server SHALL only adopt a manifest that verifies with the configured
publisher key, and SHALL serve its exact signed bytes at `GET /manifest` with
an ETag equal to the manifest id and `Cache-Control: no-cache`.

#### Scenario: manifest round-trip
- GIVEN a running server
- WHEN a client fetches `/manifest` and verifies it with the publisher key
- THEN verification succeeds and the manifest id equals the ETag

#### Scenario: wrong key refuses startup
- GIVEN a manifest signed by another key
- WHEN the server starts with the configured key
- THEN it exits with a signature or publisher error

### Requirement: Content-addressed chunks
The server SHALL serve each chunk the current manifest lists at
`GET /chunks/{root-hex}` with immutable caching headers, the root as ETag,
CORS for GET and HEAD, and byte-range support for a single range. It SHALL
verify each chunk against the manifest before first serving it and SHALL NOT
serve a chunk that fails verification. Chunk bodies SHALL be served from the
memory mapping without copying them into a per-request buffer.

#### Scenario: whole chunk
- GIVEN a chunk root in the manifest
- WHEN a client fetches `/chunks/{root}`
- THEN the status is 200, the body hashes to that root and SHA-1, and the headers carry `immutable` and `Access-Control-Allow-Origin`

#### Scenario: range within a chunk
- GIVEN a chunk of length L
- WHEN a client sends `Range: bytes=a-b` with `b < L`
- THEN the status is 206, `Content-Range` is `bytes a-b/L`, and the body equals the chunk's bytes `a..=b`

#### Scenario: unsatisfiable range
- WHEN a client sends `Range: bytes=L-`
- THEN the status is 416 with `Content-Range: bytes */L`

#### Scenario: unknown chunk
- WHEN a client fetches a root the manifest does not list
- THEN the status is 404

#### Scenario: corrupt chunk
- GIVEN a pack whose bytes for one chunk were corrupted on disk before the server mapped it
- WHEN a client first fetches that chunk, and when a lookup needs it
- THEN both responses are 500 and no chunk bytes are returned; a lookup that hits a decode error is also 500, never 404

#### Scenario: repeated chunk occurrences
- GIVEN two segments containing a chunk with the same root
- WHEN a client fetches that root, and the server resolves each occurrence by torrent position
- THEN the root is served once by address and each position resolves to its own segment's bytes

#### Scenario: browser preflight
- WHEN a client sends `OPTIONS /chunks/{root}` with `Access-Control-Request-Headers: range`
- THEN the response allows GET and the `range` header

### Requirement: Point lookups
The server SHALL answer `GET /v1/items/{identifier}` with the visible record
as JSON and `GET /v1/infohash/{hex40}` with every visible record carrying that
infohash, ascending identifier, using newest-wins resolution. A missing or
deleted record SHALL be 404.

#### Scenario: identifier lookup
- GIVEN a record in the index
- WHEN a client fetches `/v1/items/{identifier}`
- THEN the JSON fields equal the record's

#### Scenario: delta wins and tombstone hides
- GIVEN a base segment and a delta that updates record A and deletes record B
- WHEN a client looks up A and B
- THEN A has the delta's fields and B is 404

#### Scenario: infohash lookup
- GIVEN two records sharing one infohash
- WHEN a client fetches `/v1/infohash/{hex}`
- THEN both are returned in ascending identifier order

### Requirement: Manifest hot swap
The server SHALL adopt a newer validly signed manifest from the data directory
without restarting, and SHALL serialize reloads so the served sequence never
decreases. It SHALL accept skipped generations (any greater sequence from the
trusted key) and SHALL refuse, while continuing to serve the current manifest,
a manifest that is not newer, has a different chunk size, gives an existing
seq a different descriptor, or whose packs are missing or of the wrong length.
It SHALL reuse the mapping and verification state of every segment whose seq,
chunk size and chunk refs are unchanged. A response in flight SHALL keep the
bytes it started with across a swap.

#### Scenario: append a delta
- GIVEN a running server on manifest sequence n
- WHEN a delta pack and a successor manifest are imported and the server reloads
- THEN `/manifest` serves sequence n+1, the delta's records are visible, and the unchanged segment's pack is the same mapping

#### Scenario: stale manifest refused
- WHEN an older manifest is installed and the server reloads
- THEN the server keeps serving the newer one

#### Scenario: overlapping reloads
- GIVEN reloads running concurrently while manifests n+1 then n+2 are installed
- WHEN they all finish and one more reload runs after n+2 is installed
- THEN every observed served sequence is non-decreasing and the final one is n+2

#### Scenario: skipped generation
- GIVEN a server on sequence n
- WHEN sequence n+2 is installed without the server ever seeing n+1, and it reloads
- THEN it adopts n+2

#### Scenario: changed chunk size refused
- WHEN a validly signed newer manifest with a different chunk size is installed and the server reloads
- THEN the reload is refused and the current manifest keeps serving

#### Scenario: conflicting descriptor refused
- WHEN a validly signed newer manifest lists an existing seq with different chunk refs and the server reloads
- THEN the reload is refused and the current manifest keeps serving

#### Scenario: body survives a swap
- GIVEN a chunk body obtained before a swap that drops its segment
- WHEN the swap completes
- THEN the body still holds the original bytes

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
