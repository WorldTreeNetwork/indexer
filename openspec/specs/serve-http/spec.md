# serve-http Specification

## Purpose

The index-server binary's data directory and HTTP surface: segment packs written under one publish lock, the signed manifest, content-addressed chunks served zero-copy after one verification, point lookups by identifier and infohash, manifest hot swap, title search and the catalog summary as JSON, and the ranked title index that search (and Torznab) answer from. Every other protocol attaches to this one process.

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
`{records, total, total_is_lower_bound, offset, limit, counts, exact, truncated, ranked, search_sequence}`.
`records` use the `/v1/items` shape. Each request SHALL use one served
manifest and at most one ranked index state from start to finish, and the
index state's sequence SHALL NOT exceed the manifest's. A `q` of 40 hex
digits SHALL resolve to every visible record with that infohash and
`exact: "infohash"`. A `q` that is one token equal to a visible identifier
SHALL resolve to that record and `exact: "identifier"`. Exact lookups SHALL
set `ranked` false and `search_sequence` null. Otherwise, for a query with one or more `index_format::tokenize` tokens, when a ranked
title index is ready, the server SHALL answer from it: every analyzed query
term SHALL match the title or the identifier's components, matches SHALL be
ordered by relevance (ties by ascending identifier), `total` and `counts`
SHALL be exact over every match in the index's edition,
`total_is_lower_bound` SHALL be false, `ranked` SHALL be true and
`search_sequence` SHALL be the manifest sequence the index reflects. Page
records SHALL be read from the served manifest: a match the served manifest
no longer holds, or, with `type` given, whose served mediatype no longer
equals `type`, SHALL be left out of the page without refilling it, and
other matches SHALL be returned with their served fields. When
`offset + limit` exceeds the configured ranked depth (default 10,000), the
server SHALL return no records with the exact `total` and `counts` and
`truncated: "depth"`. For a query with one or more `index_format::tokenize` tokens, when no ranked index is ready, the server SHALL run
the Torznab title scan (every query token in the title, ascending
identifier, at most `max_window` matches, the same chunk budget and
admission limits) with `ranked` false and `search_sequence` null. For exact lookups and queries with one or more `index_format::tokenize` tokens the server SHALL count the resolved or matched records per mediatype
into `counts`, keep those whose mediatype equals `type` when given
(`unclassified` means empty; absent, empty or `all` means no filter), set
`total` to the kept count, and return the `offset`/`limit` page of them.
`offset` SHALL default to 0; `limit` SHALL default to 25 and be capped at
100. A non-numeric `offset` or `limit` SHALL be 400 with a JSON error. A
query whose `index_format::tokenize` output is empty, after exact lookup misses, with no mediatype filter
(absent, empty or `all`) SHALL return no records and total 0 without a feed,
scan or pack read. With a mediatype filter and no published ranked reader,
it SHALL also return no records and total 0, `ranked` false,
`search_sequence` null, without a scan or pack read. With a filter and a
published reader it SHALL use `execute_by_edition` with `Filter::Mediatype`
(`unclassified` maps to the empty mediatype), newest catalogue segment first
then identifier ascending. This hall answer SHALL set `ranked` false,
`search_sequence` to the index sequence, `total` to the exact filtered edition
count, `total_is_lower_bound` false, and `counts` only to the requested API
mediatype with that count. It SHALL use offset/limit pagination and the same
admission, hydration budget, error and depth rules as relevance search:
past depth returns no records and the exact total with `truncated: "depth"`;
admission refusal or budget exhaustion returns no records and `truncated`
`busy` or `budget`. A missing served record or changed served mediatype SHALL
be dropped without refilling the page, while total stays the index count.
This ordering is catalogue edition order, not publication date or relevance. Ranked searches SHALL take the same admission permits and
queue as the scan and Torznab and SHALL hold the permit until all of their
index work and record reads end, even if the client disconnects; every
pack read for page records SHALL count against that request's chunk budget.
When a search is refused for admission or exceeds its chunk budget, the
server SHALL answer 200 with no records and `truncated` set to `busy` or
`budget`; when the scan reaches `max_window`, `truncated` SHALL be
`window`; otherwise, apart from `depth`, it SHALL be null. A failure to
read or decode a record SHALL be a 500 JSON error, not a dropped match.

#### Scenario: title search pages by relevance
- GIVEN a ready ranked index and records titled "Shadow", "The Shadow Strikes" and "A long story with one shadow in it among many other words"
- WHEN a client fetches `/v1/search?q=shadow&limit=2`
- THEN it gets "Shadow" and "The Shadow Strikes" first, `total` 3, `ranked` true and `counts` for their mediatypes

#### Scenario: exact totals past the window
- GIVEN a ready ranked index, a `max_window` of 10 and 25 matching records
- WHEN a client searches
- THEN `total` is 25, `total_is_lower_bound` is false and `truncated` is null

#### Scenario: mediatype filter keeps all counts
- GIVEN matches of mediatypes audio and texts
- WHEN a client fetches `/v1/search?q=shadow&type=texts`
- THEN only texts records are returned and `counts` still lists audio

#### Scenario: exact infohash
- GIVEN a record with infohash H
- WHEN a client fetches `/v1/search?q=H`
- THEN `exact` is `infohash`, `ranked` is false, `search_sequence` is null and the record is returned

#### Scenario: deep page
- GIVEN a ready ranked index and a query matching 50,000 records
- WHEN a client fetches it with `offset=20000` (or an offset near the integer maximum)
- THEN there are no records, `total` is 50,000, `counts` are exact and `truncated` is `depth`

#### Scenario: scan before the index is ready
- GIVEN more matches than `max_window` and no ready ranked index
- WHEN a client searches
- THEN `ranked` is false, `total_is_lower_bound` is true and `truncated` is `window`

#### Scenario: changes during catch-up
- GIVEN a ready index for sequence n with matching records A (texts) and B, and a newly adopted sequence n+1 that tombstones B and changes A to audio
- WHEN a client fetches the query with `type=texts` before the index catches up
- THEN neither A nor B is in the page, `total` and `counts` are those of sequence n, `search_sequence` is n and `x-manifest-sequence` is n+1

#### Scenario: one edition per request
- GIVEN a request that has loaded sequence n and its index and is waiting for admission
- WHEN sequence n+1 and its index are adopted before it runs
- THEN it answers entirely from sequence n and its index

#### Scenario: budget counts page reads
- GIVEN a ready ranked index, a chunk budget of 1 and page records spread over cold chunks
- WHEN a client searches
- THEN the answer is 200 with no records and `truncated` is `budget`

#### Scenario: browse a hall
- GIVEN records in multiple halls and catalogue segments
- WHEN GET /v1/search?type=texts is requested without q
- THEN only texts are returned in edition feed order with pagination

#### Scenario: empty unfiltered search
- WHEN GET /v1/search is requested with no q and no type filter
- THEN records is empty and total is zero

#### Scenario: analyzer-dropped token remains a title query
- GIVEN a q containing a non-identifier token of at least 40 bytes retained by index_format::tokenize but dropped by ranked analysis
- WHEN requested with or without a mediatype filter
- THEN a published reader returns an empty ranked title result and never browses a hall; without a reader the existing title scan runs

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

### Requirement: Ranked title index
Unless search indexing is turned off, the server SHALL keep a ranked title
index derived from the served manifest in a search directory (default
`search/` under the data directory) and SHALL never write it into a pack or
the manifest. Every committed index state SHALL record, in the same atomic
commit, the manifest id and sequence it reflects, the publisher key, the
chunk size, the index format version, and the seq and a hash of the
descriptor of every segment it holds. The server SHALL open or update an index state only if
its format, publisher and chunk size match and it reflects the served
manifest or an ancestor whose every segment the served manifest still
lists unchanged; any other state SHALL NOT be opened after a restart and
SHALL be deleted then. While running, an index state that has been
published SHALL keep answering until a successor is published, even when a
newer adoption makes it no longer updatable. The server SHALL delete an
index state's files only after a successor has been published and every
request and writer using the old one has finished, and SHALL keep the
answering index state across a graceful shutdown. After each commit the
server SHALL make the commit durable before publishing it. Manifest adoption SHALL
NOT wait on indexing, warm-up or any lock they hold, and chunk serving and
point lookups SHALL NOT depend on the index. After adopting a manifest that
only appends higher-seq segments to the one the index reflects, the server
SHALL update the index in place: for each new segment in seq order, an
entry's identifier SHALL replace any earlier document for it and a
tombstone SHALL remove it; uncommitted updates from a superseded update
SHALL be discarded before any other update is committed. After any other
adoption, or when no usable index exists, the server SHALL build a new
index from the newest visible entry of every identifier, committed once
when complete, while the previous ready index keeps answering. Adopting a
manifest that is an append of the one a rebuild is building (every segment
of it still listed unchanged, every other segment at a higher seq) SHALL
NOT abandon or restart that rebuild. Adopting any other newer manifest
SHALL abandon the rebuild and start one for the newest manifest, except
that after a rebuild has been abandoned this way no further rebuild SHALL
be abandoned for a newer manifest until one has completed. A completed
rebuild SHALL be published as reflecting the manifest it was built from,
even when newer manifests have been adopted, and the server SHALL then
bring the index to the newest manifest by the rules above. A newly
ready index SHALL be warmed before it answers, and the index answering
searches SHALL never move to an older sequence. A crash SHALL leave either
a complete committed index state or none usable, never a partial one. With
indexing turned off the server SHALL NOT create or read the search
directory.

#### Scenario: startup reuses a paired index
- GIVEN a search directory whose index reflects the installed manifest
- WHEN the server restarts
- THEN ranked search answers without a rebuild

#### Scenario: append catch-up hides replaced records
- GIVEN a ready index for sequence n
- WHEN a delta segment that changes one matching title and tombstones another is adopted as n+1 and the index catches up
- THEN search finds the record by its new title only, never finds the tombstoned record, and reports `search_sequence` n+1

#### Scenario: superseded catch-up
- GIVEN an in-place update for n+1 that has applied some entries but not committed
- WHEN a manifest that drops a segment is adopted
- THEN the uncommitted entries are discarded and a rebuild for the new manifest follows

#### Scenario: rebuild after a non-append manifest
- GIVEN a ready index for sequence n
- WHEN a manifest that drops a segment is adopted
- THEN searches keep answering from the old index until the rebuild completes, then from the new one, and the old index is removed after its last reader ends

#### Scenario: rebuild survives appends
- GIVEN a first rebuild in progress for sequence n, with `/v1/search` answering by scan
- WHEN appends are adopted as n+1 and n+2 before it completes
- THEN that rebuild is not restarted, ranked search answers with `search_sequence` n when it completes, and the same index is then caught up in place to n+2 with no second rebuild

#### Scenario: non-append abandons a rebuild
- GIVEN a rebuild in progress for sequence n and none abandoned since the last completed one
- WHEN a manifest that drops a segment of n is adopted
- THEN the rebuild is abandoned, its files are removed and a rebuild for the new manifest starts

#### Scenario: a second non-append does not abandon
- GIVEN a rebuild started after one was abandoned for a newer manifest
- WHEN another manifest that drops a segment of its manifest is adopted
- THEN it completes and is published for its own manifest, and a rebuild for the newest manifest follows

#### Scenario: restart during a non-append rebuild
- GIVEN an old index answering while a rebuild runs after a manifest that dropped a segment
- WHEN the server restarts before the rebuild completes
- THEN the old index is not opened, `/v1/search` answers by scan, and the rebuild starts over

#### Scenario: graceful shutdown keeps the index
- GIVEN a ready index answering searches
- WHEN the server shuts down cleanly and restarts on the same manifest
- THEN the same index answers without a rebuild

#### Scenario: old index outlives its last request
- GIVEN a request holding the old index when a rebuilt index is published
- WHEN that request completes
- THEN it completed with the old index's results, and only then are the old index's files deleted

#### Scenario: crash mid-rebuild
- GIVEN a rebuild in progress beside a complete index for sequence n
- WHEN the server is killed and restarts
- THEN the incomplete index is deleted and the index for n is used (caught up or rebuilt as its pairing allows)

#### Scenario: foreign or corrupt index
- GIVEN a search directory whose index was committed for another publisher, or whose files are truncated
- WHEN the server starts
- THEN search answers by scan until a fresh index is built, and then ranked

#### Scenario: adoption does not wait
- GIVEN a rebuild in progress
- WHEN a newer manifest is installed and the server reloads
- THEN `/manifest` serves the newer sequence before the rebuild finishes

#### Scenario: indexing off
- GIVEN search indexing turned off
- WHEN the server starts and serves searches
- THEN the search directory is not created or read and `/v1/search` answers by scan

### Requirement: Segment garbage collection
`index-server gc` SHALL be the only command that unlinks a pack file at
its published name, and `serve` SHALL NOT run it. The command SHALL refuse,
creating neither the data directory nor the publisher lock, when the data
directory or the installed manifest is missing. Otherwise it SHALL take the
publisher lock for the data directory and SHALL exit non-zero, deleting
nothing, when that lock is already held. It SHALL read the installed
manifest and SHALL exit non-zero, deleting nothing, when the manifest is
missing or does not verify with `--publisher-key`. While the lock is held
it SHALL treat as referenced only `segments/s{seq:020}.seg` for a sequence
the verified manifest lists. It SHALL consider only regular files and
symlinks that are direct children of `segments/`. A child is eligible when
it is not referenced and its own modification time is strictly older than
`--grace` (default 24 hours). The command SHALL NOT follow a symlink. With
no `--delete` it SHALL print each eligible path and its length in bytes,
print the count and the total bytes, delete nothing, and exit zero. With
`--delete` it SHALL unlink exactly the eligible paths and print the same
totals for what it unlinked. It SHALL NOT modify the manifest, a referenced
pack, the publisher lock, the search index, or any path outside `segments/`.

#### Scenario: dry run lists an old leftover and deletes nothing
- GIVEN a fixture data directory and an extra file in `segments/` whose modification time is older than the grace period
- WHEN `gc` runs without `--delete`
- THEN stdout lists that file and its byte length, the file is still there, and the manifest and its packs are unchanged

#### Scenario: delete removes only the old leftover
- GIVEN the same directory
- WHEN `gc` runs with `--delete`
- THEN the extra file is gone, a listed pack is byte-identical, and the manifest is byte-identical

#### Scenario: a young leftover stays
- GIVEN an unreferenced file in `segments/` newer than the grace period
- WHEN `gc` runs with `--delete`
- THEN that file remains

#### Scenario: a bad key deletes nothing
- GIVEN a fixture data directory and an old unreferenced file in `segments/`
- WHEN `gc` runs with `--delete` and a publisher key that does not verify the manifest
- THEN the process exits non-zero and the file, the packs, and the manifest are unchanged

#### Scenario: paths outside segments stay
- GIVEN a file under `<data>/search` and the manifest file
- WHEN `gc` runs with `--delete` against a directory that also has an old unreferenced segment file
- THEN the search file and the manifest remain

### Requirement: The HTTP listener reads PROXY protocol only from a trusted peer
When `--proxy-protocol` is off, the default, the HTTP listener SHALL
pass each accepted TCP stream to HTTP untouched.

When `--proxy-protocol` is on, the listener SHALL apply the one order
in the `serve-tracker` requirement "Forwarded-for is opt-in and
addresses stay in the swarm" before it parses HTTP on that connection.
The order SHALL be the same for every route, including `GET /mesh/v1`.
A connection the order refuses SHALL be closed with no HTTP response.
A connection the order accepts SHALL serve HTTP on the bytes after the
header. The header read SHALL run on that connection's task and SHALL
NOT stall acceptance of other connections. A trusted peer that sends
no bytes SHALL be closed at the 5 second timeout and SHALL NOT hold
the accept loop for that wait.

Accept errors SHALL keep today's behaviour on both paths. A
connection-level error SHALL continue, and any other accept error
SHALL be logged and retried after 1 second. The flag-off listener
SHALL take that behaviour from axum's `TcpListener` accept. The
flag-on accept loop SHALL be a supervised task with a bounded queue
of connections accepted but not yet served. A full queue SHALL pause
accepting and SHALL NOT drop a connection already accepted. If that
loop or its queue ends while the server is not shutting down, the
HTTP task SHALL return an error and the process SHALL exit. Shutdown
SHALL NOT be that error.

#### Scenario: the flag off leaves a PROXY prefix as HTTP
- GIVEN `--proxy-protocol` is off
- WHEN a client sends a valid PROXY v1 line and then an HTTP request on the same connection
- THEN the server parses those bytes as HTTP
- AND it does not take the PROXY source address as the client address

#### Scenario: an untrusted peer is not asked for a header
- GIVEN `--proxy-protocol` is on and the TCP peer is outside every trusted CIDR
- WHEN the client sends an ordinary HTTP request
- THEN the server answers that request
- AND a connection that begins with a PROXY line is parsed as HTTP, not as a trusted header

#### Scenario: a trusted peer that sends HTTP first is not served
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN the first bytes are an HTTP request
- THEN the connection is closed and the client receives no HTTP response

#### Scenario: the accept loop ending fails the HTTP task
- GIVEN `--proxy-protocol` is on and the server is not shutting down
- WHEN the accept loop or its queue ends
- THEN the HTTP task returns an error

#### Scenario: a stalled trusted peer does not stall another connection
- GIVEN `--proxy-protocol` is on and the TCP peer is inside a trusted CIDR
- WHEN one trusted connection sends no bytes, and another trusted connection sends a valid PROXY header and an HTTP request before the 5 second timeout
- THEN the second request is served while the first connection is still open

#### Scenario: a mesh upgrade follows an accepted header
- GIVEN `--proxy-protocol` is on, the TCP peer is inside a trusted CIDR, and mesh signalling is on
- WHEN the connection begins with a valid PROXY header naming a source address and then upgrades `GET /mesh/v1`
- THEN the upgrade succeeds
- AND the observed source is that PROXY address

### Requirement: Optional combined library index
The server SHALL provide an explicitly configured derived library index, independent of signed formats and title index files. Without configuration it SHALL create no library task, files or reader and preserve existing behavior. One combined document SHALL represent each visible signed record, joining metadata only on exact identifier and infohash equality. Orphan rows SHALL create no document.

#### Scenario: absent and mismatched metadata
- GIVEN visible records with missing metadata, changed btih and one orphan metadata row
- WHEN built
- THEN all visible records have one document, only exact bindings are enriched, and the orphan is absent

### Requirement: Library schema and bounded evidence
Library SHALL preserve creator boundaries, stemmed and unstemmed title signals, typed year/language filters, unknown source evidence and clipping flags. Description frequency postings SHALL be separately switchable and effectively absent for short sources; prose snippets SHALL NOT be stored. Versioned format caps SHALL bound evidence and values. Reader SHALL expose generation identity, fields/analyzers, filters, hit binding and field/term evidence without Archive calls. Ranking and HTTP policy remain separate.

#### Scenario: typed filters and description switch
- GIVEN bound rows with known and unknown years/languages
- WHEN built with description off then on over prose and short sources
- THEN typed filters exclude unknowns and description terms match only the effective-on generation

### Requirement: Library resource configuration
Enabled library SHALL require positive generation-byte refusal threshold and finite positive maximum lag, validated finite thread/heap settings and bounded rebuild frequency. One build SHALL stream bounded batches and yield to title full rebuilds. Byte thresholds SHALL be checked at batches and commit/merge boundaries, with no hard peak-disk guarantee.

#### Scenario: refused generation
- GIVEN a build exceeding its byte threshold
- WHEN refused
- THEN no candidate reader is published and the prior compatible reader remains subject to its lag bound

### Requirement: Library input compatibility and freshness
Library SHALL require matching publisher and exact manifest identity at equal sequence; trailing catalogue input SHALL require verified unchanged-segment append history or equivalent continuous proof. Rollback ahead, foreign or unprovable history SHALL refuse publication. Source lineage and normalization SHALL match; source generation SHALL NOT be ahead and equal generation SHALL require matching digest and sweep. Publication SHALL revalidate inputs. All source/catalogue changes SHALL trigger coalesced full replacements without endless rebuilds on a static target. Trailing or runtime-source-failure readers SHALL expire using a conservative persisted build-start lag origin that SHALL NOT reset across restart or repeated stale reads. Current readers SHALL NOT expire merely from age. Startup SHALL expose no reader without a validated source. Title service SHALL remain independently usable.

#### Scenario: conflict and rollup
- GIVEN a candidate built before catalogue append or rollup
- WHEN publication revalidates
- THEN proven append history permits publication and schedules follow-up, while missing held segments or equal-sequence conflicting manifest refuses it

#### Scenario: lag survives restart
- GIVEN a trailing or runtime-source-failure reader
- WHEN lag exceeds the configured bound, including after restart
- THEN library becomes unavailable without resetting lag, while an unchanged current reader remains usable

### Requirement: Library verified publication and rollback
Library SHALL commit immutable generation data as unverified, reopen and verify checksums, counts, schema and bounded probes before a tested payload-only verified commit and durable directory sync. Only verified compatible generations SHALL answer. Snapshot and reader SHALL publish under one edition gate. Active and rollback generations SHALL remain pinned while in use. Source rollback SHALL reuse a retained verified generation only when input compatibility holds; otherwise rebuild. Failed/interrupted/corrupt builds SHALL NOT replace a usable generation.

#### Scenario: metadata replacement and deletion
- GIVEN unchanged catalogue with newer metadata then a catalogue deletion
- WHEN full replacements complete
- THEN cleared fields vanish, generation changes and the deleted identifier has no document

#### Scenario: interrupted build and rollback
- GIVEN a usable generation and a candidate interrupted before verification or after verified disk commit
- WHEN restarted against validated inputs
- THEN only verified compatible generations answer and restoring prior source can select retained compatible generation

### Requirement: Library published-reader withdrawal
Every edition composition SHALL attach a library reader only with Paired or proven Ancestor catalogue compatibility. Library reader acquisition SHALL internally enforce finite lag even without reload events; expired or incompatible readers SHALL be unavailable before any searcher access. Title-reader carry-forward behavior SHALL remain unchanged. The persisted lag origin SHALL be captured before either build input is pinned and stored in the first commit, unchanged by stamping or restart.

#### Scenario: post-publication rollup and clock expiry
- GIVEN a published library reader
- WHEN adopted catalogue rollup removes its provable segment history
- THEN the composed edition has no library reader
- AND when a compatible trailing reader crosses its lag deadline without reload, library acquisition returns unavailable

### Requirement: Library verification stamp preserves verified data
After the data writer finishes all merges, library SHALL verify its immutable segment data. A separate payload-only stamp writer SHALL use NoMergePolicy and finish before final sync. Stamp SHALL NOT alter segment identities or data files; the implementation SHALL test that invariant before relying on the verified flag.

#### Scenario: verified stamp is metadata only
- GIVEN a verified unverified-flag commit with multiple segments
- WHEN the no-merge stamp writer commits verified:true
- THEN segment identities and all segment data filenames/checksums are identical and only commit bookkeeping differs

#### Scenario: unconfigured default
- GIVEN no library source configured
- WHEN server starts and reloads
- THEN no library task/directory/reader is created and existing title and Torznab behavior stays unchanged

### Requirement: Mixed library clue ranking
Library ranking SHALL operate on an acquired QueryReader without HTTP or Archive calls. Each strict term SHALL match at least one indexed title/identifier/creator/subject/description or typed year field. Field-specific analysis and bounded development-selected bonuses SHALL preserve creator boundaries and title signals. When strict matches number fewer than ten, blended mode SHALL append weaker matches satisfying at least half of analyzed terms (rounded up), excluding strict matches. Every strong result SHALL precede every weak result. All candidates SHALL obey every typed filter.

#### Scenario: sparse automatic blend
- GIVEN a query with fewer than ten strict matches and additional partial matches
- WHEN blended retrieval runs
- THEN strict hits precede distinct weak hits and all hits satisfy filters

### Requirement: Bounded deterministic library pages
The policy SHALL reject more than 16 analyzed terms and cap requested depth at 10000, with overflow-safe offset/limit handling. Empty analysis SHALL return no results. Counts SHALL reflect complete selected match sets; pagination SHALL slice one deterministic ordering by tier, descending score and ascending identifier. Sparse selection SHALL depend on global filtered strict count rather than page size/offset.

#### Scenario: page consistency
- GIVEN a pinned QueryReader and fixed query/filter
- WHEN full and offset pages are requested repeatedly
- THEN counts agree and concatenated pages match the full order without duplicate identifiers

### Requirement: Frozen ranking evaluation
Policy tuning SHALL use development only and freeze before inspecting holdout. Actual QueryReader strict/blended retrieval SHALL be compared on unchanged development and independently graded holdout, with short/prose tiers, original four preserved, original twelve short cases and description case reported separately. Report MRR/nDCG/recall at ten, empty rate, false positives and intent-cohort changes without claiming population relevance.

#### Scenario: independent comparison
- GIVEN a frozen policy and unchanged input/grade/baseline files
- WHEN evaluation runs
- THEN split/tier/policy metrics and original cutoffs are reproducible and failures/regressions remain visible

### Requirement: Explicit library HTTP mode and precedence
GET /v1/search SHALL accept mode=library for blended library ranking. Absent, empty or title mode SHALL preserve the existing ten-key title response and its cache behavior. Other mode values SHALL return JSON 400. Torznab SHALL NOT read mode or Edition.library. Library answers SHALL echo mode:library and add a separate library object, or null for exact/hall/empty/busy/budget bypasses. After mode-wide validation below, exact infohash/identifier precedence and type behavior SHALL remain independent of library availability. Valid year/language filters SHALL NOT apply to exact results, indicated by exact plus library:null. After exact misses, no-token queries with supplied year/language SHALL return 400. For valid requests, ordinary halls and empty queries SHALL inherit all existing behavior and field values.

#### Scenario: unchanged defaults and invalid mode
- GIVEN library configured, unconfigured, building or withdrawn
- WHEN title/default search or Torznab runs
- THEN existing response shapes and behavior remain unchanged
- AND unknown search mode returns JSON 400

#### Scenario: outage-safe exact lookup
- GIVEN mode=library with exact identifier and valid year/language filters but no reader
- WHEN searched
- THEN served signed identity resolves under existing type rules, with exact set and library:null indicating those filters were not applied

#### Scenario: no-token filters
- GIVEN an empty or punctuation-only query after exact misses
- WHEN year or language was supplied
- THEN JSON 400 states filters need a query, while unfiltered hall browse stays unchanged

### Requirement: Library validation and cache headers
Following orchestrator Decision 9 in steer.md, every mode=library request SHALL validate the decoded type value before trimming or alias conversion, before exact lookup, hall browse, empty query or ranking; above 128 UTF-8 bytes SHALL return JSON 400. Library SHALL also reject q above 4096 UTF-8 bytes, more than 16 tokenize tokens or 16 analyzed terms with JSON 400 before rank. Library SHALL accept year as Y, LO-HI, LO- or -HI with decimal bounds within 1..9999 and LO no greater than HI. Language SHALL accept 1..32 comma-separated ASCII code items counted before deduplication, each trimmed, case-normalized to lowercase, 1..16 characters drawn from letters, digits and hyphen, then deduplicated in input order. Empty/whitespace-only supplied year/language and empty language-list items SHALL return 400. No alias resolution SHALL occur. Library 200 responses SHALL use Cache-Control:no-cache; all validation 400 responses on mode=library (including offset, limit and token errors), unknown-mode 400 and unavailable 503 responses SHALL use no-store. JSON 400 SHALL have error and no fabricated totals.

#### Scenario: invalid bounds and filter edges
- GIVEN oversized type/query, excessive terms, malformed or reversed years, empty year/language or an empty language-list item
- WHEN library mode validates
- THEN JSON 400 is returned with no-store and ranking is not invoked
- AND oversized decoded type is rejected even on exact, hall or empty requests, including padded aliases and multibyte values; values of exactly 128 bytes pass that bound
- AND valid uppercase codes are echoed lowercase, never interpreted as aliases

### Requirement: Library unavailable discriminator and retry
Ranked library requests without a usable reader SHALL return no-store JSON 503 with error:library_unavailable, mode:library, advisory reason:not_configured/not_ready/stale, retry:title and x-manifest-sequence of the pinned Edition. The body SHALL NOT contain records, total or counts. No silent title fallback SHALL occur. Clients SHALL omit unused year/language parameters rather than send blank form values. Client title retry SHALL remove mode/year/language/identity and restart at offset 0, disclosing that title ranking lost those filters. Deployed gateway behavior remains release verification.

#### Scenario: outage differs from zero
- GIVEN no configured, ready or compatible unexpired reader
- WHEN a nonexact token query requests library mode
- THEN JSON 503 is returned while title remains available, distinct from a successful empty result and 200 busy/budget/depth

### Requirement: Library paging identity and answer values
Ranked library responses SHALL expose library.policy, generation, page_identity derived from both, source_generation, normalized filters, strong_total, weak_total and context. Success, depth and generation-mismatch responses SHALL set ranked:true, total_is_lower_bound:false and search_sequence to the library reader catalogue sequence. A supplied identity mismatch SHALL return 200 before admission with no records, total:0, empty counts, truncated:generation and current library identity with zero tier totals and empty context. Equal identity SHALL run normally. Identity covers ranked order, not hydration snapshot changes; a client SHALL restart when identity changes.

#### Scenario: mismatch and stable pages
- GIVEN a supplied paging identity
- WHEN it differs from current policy/generation
- THEN generation truncation occurs without admission
- AND equal-identity pages concatenate in deterministic order without duplicates, subject to served-record drops

### Requirement: Shared library admission depth and chunk limits
Library SHALL use the existing shared admission pool, retaining the permit inside one blocking closure through acquisition, ranking, hydration and explanation despite disconnect. Shared search chunk budget SHALL cover all served-record hydration. Busy/budget answers SHALL discard partial work and use no records, total:0, empty counts, ranked:false, total_is_lower_bound:false, search_sequence:null, library:null and truncated:busy or budget. Depth SHALL be min(configured search depth,10000), with overflow-safe empty page, exact generation totals/counts and truncated:depth. Limit SHALL default to 25 and cap at 100. Every rank validation bound SHALL become 400 rather than 500.

#### Scenario: depth and budget
- GIVEN requested depth beyond the bound or hydration exhausting its chunk budget
- WHEN library search executes
- THEN depth has exact totals with an empty page and truncated:depth, while budget discards partial rows/context and returns the prescribed budget response

#### Scenario: admission lifetime
- GIVEN a blocked admitted library request and disconnected client
- WHEN another query uses the same admission pool
- THEN it cannot reuse that permit until ranking/hydration/explanation finish

### Requirement: Verified library hydration and bounded unsigned context
One Edition SHALL supply snapshot and reader for the entire request. Reader acquisition SHALL enforce ADR-006 proof/lag. Ranked ids SHALL hydrate only from that snapshot and require served type equality and Hit::binds. Missing/deleted/retyped/rehashed hits SHALL drop without refill. Decode/index corruption SHALL return 500. records SHALL contain signed fields only. Separate library.context SHALL contain one identifier-keyed entry per returned record, same order, with tier (strong or weak), metadata (bound, absent or mismatch), up to three creators capped at 128 UTF-8 bytes each plus creators_truncated, nullable year, language codes and at most 16 matched entries. Tier SHALL use absolute rank offset+i before any dropped hit, compared to strong_total. Matched entries SHALL contain normalized request term and fields from the closed set title, identifier, creator, subject, description, year; title_plain SHALL collapse to title. Typed year SHALL be reported only when the four-digit term matches the bound year. Unmatched weak clues SHALL have empty fields. No prose snippet, raw description, subject values or raw date/language strings SHALL be returned. Missing/unbound metadata SHALL have no creators/languages and null year. Dropped hits SHALL NOT change generation totals/counts.

#### Scenario: stale identity cannot override downloads
- GIVEN a trailing hit whose served infohash changed
- WHEN hydrated
- THEN hit/context are absent without refill and unsigned fields cannot override signed identity, title, size, type, collections or download links

#### Scenario: term evidence without snippets
- GIVEN a bound description-only match and an unbound title match
- WHEN returned
- THEN bound context reports normalized term/description field without document text, unbound context has no metadata values, and creator display obeys caps

### Requirement: Library filtered count semantics
Year/language/type dimensions SHALL combine with AND and language values with OR, excluding unknowns when filtered. Both tiers SHALL obey every supplied filter. Following orchestrator Decision 10 in steer.md, every ranked library object SHALL echo library.filters with all three keys: type is null for absent, blank or all, empty string for unclassified, otherwise the trimmed type; year is null when absent or an object with inclusive integer min and max (single Y sets both to Y, LO- sets max to 9999, -HI sets min to 1); languages is the lowercase deduplicated input-order array, empty when absent. total, strong_total, weak_total and counts SHALL describe the fully filtered generation set, with tier totals and counts each summing to total. Title/hall count contracts SHALL remain unchanged. Missing hall counts SHALL NOT imply zero or an All total; all hall navigation remains available. Self-excluding facets and aliases remain .9.

#### Scenario: filtered sparse ranking
- GIVEN combined year/language/type filters and fewer than ten filtered strict hits
- WHEN library ranking runs
- THEN both tiers obey all filters and counts describe only that selected filtered set

#### Scenario: normalized filter echo
- GIVEN type=unclassified, year=1979- and language=EN,en,AR
- WHEN a ranked library object is returned
- THEN filters is {"type":"","year":{"min":1979,"max":9999},"languages":["en","ar"]}
- AND absent year/language yield null and an empty array; more than 32 input language items is rejected even when deduplication would shorten them

### Requirement: Opt-in library facet protocol
GET /v1/search in library mode SHALL accept facets as one to eight comma-separated input items counted before deduplication, trimmed and ASCII-lowercased, each language or year. Invalid, empty, empty-item or unknown values SHALL return JSON 400 with no-store before exact/hall/ranking precedence. Facets SHALL NOT count as a metadata filter for queryless rejection. Title/default mode and Torznab SHALL ignore facets and preserve existing behavior. Without facets the response SHALL omit library.facets and preserve the .7 shape. Exact/hall/empty/busy/budget responses SHALL retain library:null. A requested ranked generation-mismatch response SHALL carry library.facets:null without admission. Ranked success and depth SHALL carry a facet object with limit and requested dimension keys only; unrequested dimensions SHALL be omitted.

#### Scenario: opt-in and validation precedence
- GIVEN no facet request, a valid mixed-case duplicate list, or an invalid list
- WHEN library exact, hall and ranked paths validate
- THEN absence preserves the existing response, valid items normalize, and invalid lists receive no-store 400 before bypasses
- AND the same facets parameter does not change title/default or Torznab behavior

### Requirement: Self-excluding blended distributions
Each requested dimension D SHALL describe the frozen blended answer under the supplied filters with D alone cleared. The base SHALL include strict matches and, only when its filtered strict count is below SPARSE_BELOW and analyzed terms exceed one, the weak matches selected by the frozen policy. Every dimension SHALL expose its base scope as the existing normalized filter echo, with its own filter cleared, and exact strong_total and weak_total. Existing fully filtered response total, tier totals and mediatype counts SHALL remain unchanged. Facet values SHALL NOT promise post-click totals or unions under multi-selection. Missing/null counts SHALL NOT disable manual filtering, clearing or hall/All navigation and SHALL NOT imply zero.

#### Scenario: sparse answer with broad base
- GIVEN a language-filtered answer with three strict hits and additional weaker hits, but its language-cleared base has at least ten strict hits
- WHEN language facets are requested
- THEN the base has weak_total zero and its value count describes strict matches, even though selecting that value can activate a weaker destination tier

### Requirement: Exact language distribution
A language facet SHALL contain scope, strong_total, weak_total, unknown and values. Unknown SHALL count base documents with no normalized code. Values SHALL list every code with positive document count, as {code,count}, ordered by count descending then code bytes ascending. A document SHALL count once per distinct code, so language counts may overlap and SHALL NOT be added to infer a total. When an exact dimension object exists, an omitted code SHALL mean zero in that base, unlike a missing/null dimension.

#### Scenario: multi-language and unknown coverage
- GIVEN a base document with en/fr, another with en and one with no code
- WHEN counted
- THEN en counts two, fr one, unknown one and the base totals count three documents

### Requirement: Exact year distribution
A year facet SHALL contain scope, strong_total, weak_total, unknown, min, max and buckets. Min/max SHALL be the known year extent or null when no known year exists. Unknown SHALL count base documents without a known year. Nonempty buckets SHALL be inclusive {min,max,count}, sorted ascending, aligned as 1..9, 10..19 through 9990..9999, at most 1000 buckets. Bucket counts SHALL sum to base total minus unknown. Clients SHALL use returned bounds rather than assume bucket width.

#### Scenario: boundary decades
- GIVEN known years 1, 9, 10, 1979, 1980, 9999 and an unknown
- WHEN counted
- THEN correct bounded decades and extent are returned, with unknown excluded from bucket sums

### Requirement: Runtime facet work limit
Library Config SHALL expose --library-facet-max-docs N outside rebuild Settings, provisionally defaulting to 1000000; zero SHALL be allowed. Changing it SHALL NOT invalidate a generation. A requested dimension SHALL be exact if and only if every selected tier of its base has at most N documents; otherwise that dimension SHALL be null with no partial counts. The response SHALL echo N as facets.limit. Known current-answer sizes SHALL skip already over-limit passes. Wider bases SHALL stop after threshold excess with a reserved internal sentinel, mapped only to null; other index errors SHALL remain 500. Collection SHALL respect live-document bits and share per-pass counts across segments/threads. The limit SHALL bound collected matches, not postings traversal, OS memory, CPU time or host capacity.

#### Scenario: tier threshold boundaries
- GIVEN base strict and optional weak tiers at N-1, N or N+1 documents
- WHEN requested with single or multiple search threads
- THEN equality remains exact, any selected tier above N yields null and no partial distribution is served
- AND N=0 returns exact empty bases but null for a nonempty tier

### Requirement: Shared facet execution and parity
Facet work SHALL run after successful hydration under the same admission permit, acquired reader and Edition as ranking, without catalogue chunk reads or added concurrency. Budget failure SHALL skip facets and discard partial page/context. Facets SHALL be independent of offset/limit, including depth answers. Equivalent dimension base states MAY share passes; at most four non-scoring base-tier passes SHALL be used. The selection implementation SHALL leave frozen ranking.rs unchanged and use its constants. For unfiltered dimensions, completed facet tier counts SHALL equal rank's current tier totals; mismatch SHALL return 500 rather than misleading counts. An independent offline oracle SHALL compare all filtered totals, mediatype counts and dimensions, including strong/weak sparse boundaries, unknowns, multiple languages and click-through properties.

#### Scenario: parity and shared limits
- GIVEN an acquired request whose facet base equals the current answer
- WHEN counting completes or parity is deliberately violated
- THEN matching totals produce page-independent facets and mismatch returns 500
- AND a budget response contains no library object and does not run extra facet work

### Requirement: Normalization-compatible facet generations
Canonical query codes SHALL remain exact comparisons with no query-time aliases. Normalization version 2 generations SHALL derive language codes from the verified full two-letter source. Incompatible normalization generations SHALL NOT open, publish or serve. Rebuild SHALL use unchanged source rows and change paging identity without a new acquisition sweep. Temporary library unavailability SHALL retain the existing explicit title-retry protocol; rollback can also require rebuilding. Local broad-query measurements SHALL record corpus, matched/visited tier counts, settings and rank-only versus facet wall time, without claiming production fit; representative upgrade/rollback/load remains release verification.

#### Scenario: alias rebuild and rollback
- GIVEN a verified normalization-1 generation and unchanged source containing fre/fra/French/fr
- WHEN a normalization-2 binary starts
- THEN the old generation is refused and rebuilt, canonical fr filters/facets agree with the oracle, and identity changes
- AND rollback to a binary requiring normalization 1 cannot serve the incompatible generation as if current
