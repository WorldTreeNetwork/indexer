## ADDED Requirements

### Requirement: Data directory and packs
The server SHALL read its index from a data directory holding `manifest.ixsm`
(a signed manifest) and, for each segment the manifest lists, a pack file
`segments/s{seq:020}.seg` of exactly `chunks × chunk_size` bytes whose chunk
`i` is bytes `[i·chunk_size, (i+1)·chunk_size)`. The `import` operation SHALL
write every missing pack from a chunk source, verifying each chunk, and SHALL
install the manifest last by atomic rename.

#### Scenario: import then serve
- GIVEN a signed manifest and its chunks in an `FsStore`
- WHEN `import` runs into an empty data directory and the server starts on it
- THEN every chunk the manifest lists is served with its exact bytes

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
- GIVEN a pack whose bytes for one chunk were altered after startup
- WHEN a client first fetches that chunk
- THEN the status is 500 and no chunk bytes are returned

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
without restarting, SHALL refuse a manifest that is not newer or whose packs
are incomplete while continuing to serve the current one, and SHALL reuse the
mapping and verification state of every segment unchanged between the two.

#### Scenario: append a delta
- GIVEN a running server on manifest sequence n
- WHEN a delta pack and a successor manifest are imported and the server reloads
- THEN `/manifest` serves sequence n+1, the delta's records are visible, and the unchanged segment's pack is the same mapping

#### Scenario: stale manifest refused
- WHEN an older manifest is installed and the server reloads
- THEN the server keeps serving the newer one
