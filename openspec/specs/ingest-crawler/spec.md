# ingest-crawler Specification

## Purpose

The index-crawler command that fills a data directory from the Internet Archive scrape API: a polite client, record normalization, page-order and end-of-results checks, resumable identical segments under a bounded sort, publication only through the index-server Publisher with a shrink guard, incremental refresh, removals and rollup, and signing-key handling.

## Requirements

### Requirement: Crawl command
The system SHALL provide a crate `index-crawler` (library `index_crawler`,
binary `index-crawler`) with commands `full`, `refresh`, `rollup`, and
`pubkey`. `full` and `refresh` SHALL scrape the Internet Archive scrape
API, or a URL given by the operator, into a state directory and publish
segment packs into a separate data directory. `pubkey` SHALL NOT scrape
and SHALL NOT publish. The default scrape URL SHALL be
`https://archive.org/services/search/v1/scrape`. The default query SHALL be
`*:*`. The default page size SHALL be 10000. Tests SHALL be able to point
the client at another base URL and another page size. No test SHALL contact
archive.org.

#### Scenario: bounded collection from a local server
- GIVEN a local scrape server with a fixed collection of a few pages
- WHEN `full` runs against that server
- THEN the data directory contains a signed manifest and one pack per segment, and each item with a valid infohash is readable back by identifier

### Requirement: Polite client
The client SHALL wait a configured minimum interval between request starts.
The default interval SHALL be 2000 milliseconds. The client SHALL send
`Cache-Control: no-cache` and `Pragma: no-cache`. The default User-Agent
SHALL be `index-crawler/0.1` and SHALL contain no personal name, email
address, or URL. The operator SHALL be able to set another User-Agent. On
HTTP 429, HTTP 5xx, and connection failure the client SHALL retry up to
eight times, honoring a `Retry-After` delay in seconds and otherwise
backing off from one second, doubling, capped at 300 seconds. Any other
4xx SHALL fail without retry. A failed request SHALL NOT advance the
checkpoint.

#### Scenario: backoff then success
- GIVEN a local server that answers the first scrape request with 429 and `Retry-After: 0`, then with a page
- WHEN `full` runs with a zero minimum interval
- THEN the crawl publishes the page's items and the client waited for the retry

### Requirement: Record normalization
The crawler SHALL request identifier, btih, title, item size, mediatype,
collection, and the date fields it uses for ordering. An item without a
40-hex `btih` SHALL be skipped and counted, and SHALL NOT appear in a
segment. Collection names that start with `fav-` SHALL be dropped. The
remaining collections SHALL be sorted by bytes and deduplicated. Title and
mediatype MAY be empty. When the encoded record would exceed
`chunk_size - 5` bytes the crawler SHALL shorten the title on a character
boundary, then drop collections from the end, and SHALL skip and count the
item only if it still does not fit. The identifier SHALL NOT be truncated.
The date fields SHALL be used only to compute the refresh watermark. They
SHALL NOT be stored in the index record.

#### Scenario: skip, drop, truncate
- GIVEN a page containing an item with no btih, an item whose only extra collection is `fav-example`, and an item whose title alone exceeds the chunk
- WHEN `full` publishes that page
- THEN the no-btih item is absent, the favourite collection is absent, and the long title is shorter and the record is present

### Requirement: Page order
The crawler SHALL accept a page only when its non-empty identifiers are
strictly ascending in byte order, and, when a previous page was accepted,
its first identifier sorts strictly after that page's last identifier.
When the page carries a cursor, that cursor SHALL decode to this page's
last identifier. A missing identifier SHALL be a skipped bad item and
SHALL NOT by itself fail the order check. A page that fails SHALL NOT be
written. The crawler SHALL retry that request with the same backoff as a
429, up to eight attempts, and SHALL then stop with an error that names
the failed rule. The checkpoint SHALL stay on the last accepted page, and
no manifest SHALL be published by that failed attempt.

#### Scenario: replayed page is not spooled
- GIVEN a local server that returns page 1 again for a valid cursor
- WHEN `full` runs
- THEN the process exits non-zero, the first page remains checkpointed, the replay is not in the state directory as an accepted later page, and no manifest is installed

### Requirement: End of results
The crawler SHALL NOT use the scrape `total` field for progress, for a
completeness check, or to decide that a crawl is finished. The crawl
SHALL stop fetching when the response has no `cursor` value. A cursor
that is present SHALL mean another page exists even when fewer items than
the page size were returned.

#### Scenario: misleading total still fetches every page
- GIVEN a local server that returns several pages and sets `total` to 1 on every page
- WHEN `full` runs
- THEN every page's kept items are in the index

### Requirement: Resumable identical segments
The crawler SHALL write each accepted page to the state directory and fsync
it before it records that page's cursor as the resume point. A page that
does not advance past the previous cursor's last identifier, or whose cursor
does not name its own last identifier, SHALL NOT be written. After the
retries in the design are exhausted the crawl SHALL stop without publishing.
A later run with the same state directory SHALL continue from the last
checkpoint and SHALL NOT depend on pages that were only partially received.
The segment packs of a crawl that is killed and resumed SHALL be
byte-identical to the packs of an uninterrupted crawl of the same responses.
The publisher lock SHALL NOT be held while pages are being fetched or while
sorted runs are being built.

#### Scenario: kill mid-crawl and resume
- GIVEN a local server with a stable multi-page collection, and a clean crawl of it
- WHEN a second crawl is killed after at least one page has been checkpointed and before publish, then run again against the same server
- THEN the second data directory's pack files match the clean crawl byte for byte, and a lookup by identifier returns the same records

#### Scenario: fetch does not hold the publisher lock
- GIVEN a crawl blocked inside a scrape request
- WHEN another publisher tries the data directory lock
- THEN it acquires the lock

### Requirement: Bounded sort
The crawler SHALL sort records by identifier bytes before building segments,
using temporary runs whose size is bounded by a configured budget (default
256 MiB). The set of records SHALL NOT be held in memory at once. Entries
SHALL be pushed to `SegmentBuilder` in strictly ascending identifier order.
A segment SHALL be cut at `max_entries` (default 4,194,304).

#### Scenario: more records than one segment
- GIVEN more kept records than `max_entries`
- WHEN `full` publishes them
- THEN the manifest lists more than one segment, each segment's identifiers are a contiguous ascending range, and the ranges do not overlap

### Requirement: Publish through the publisher
The crawler SHALL write packs and the manifest only through
`index_server::store::Publisher`. It SHALL hold that publisher from the
start of pack emission through manifest install, and SHALL NOT hold it
during fetch or sort. It SHALL allocate segment sequences strictly above
every sequence already present in the installed manifest or in a pack file
on disk. It SHALL NOT delete a published pack or the publisher lock file.
On a crash mid-segment it MAY delete the uncommitted pack temporary for the
sequence it is about to write. The first manifest in a data directory SHALL
be sequence 1. A later manifest SHALL be a successor of the installed one.

#### Scenario: successor is newer and complete
- GIVEN a data directory that already has a signed manifest
- WHEN `full` completes against a local server
- THEN the installed manifest's sequence is greater, every listed pack exists at the exact length, and the previous manifest's packs are still on disk

### Requirement: Shrink guard
Before `full` writes a pack, it SHALL count the merged records it would
publish. When an installed manifest has a record count above zero and the
new count is below `--min-percent` (default 90) of that count, `full`
SHALL exit non-zero, SHALL install nothing, and SHALL leave the installed
manifest and its packs unchanged. The comparison SHALL be those record
counts and SHALL NOT use `total`. `--allow-shrink` SHALL publish the
smaller base anyway. The percent comparison SHALL NOT refuse a publish
when no installed manifest exists or the installed record count is zero.
When the operator passes `--min-records`, a `full` in that same case SHALL
exit non-zero and SHALL install nothing when the merged record count is
below that floor, and it SHALL install when the count is equal to the
floor. When `--min-records` is omitted, a publish with no installed count
SHALL NOT be refused for size. `--allow-shrink` SHALL NOT waive
`--min-records`. `--min-records` SHALL NOT change the result of `refresh`,
`rollup`, or a `full` over an installed manifest whose record count is
above zero. A new count of 9 against an installed count of 10 at
the default percent SHALL publish. A new count of 8 against 10 SHALL refuse
unless `--allow-shrink` is set.

#### Scenario: undersized base refuses
- GIVEN an installed manifest of 10 records
- WHEN `full` would publish 8 records without `--allow-shrink`
- THEN the process fails and the installed manifest is unchanged

#### Scenario: boundary and override
- GIVEN an installed manifest of 10 records
- WHEN `full` would publish 9 records, and a separate run publishes 8 records with `--allow-shrink`
- THEN both publishes install a successor and the 8-record publish does not install without the flag

#### Scenario: first publish below the record floor
- GIVEN a data directory with no installed manifest
- WHEN `full` would publish 2 records and `--min-records` is 3
- THEN the process fails and no manifest is installed

#### Scenario: first publish meets the record floor
- GIVEN a data directory with no installed manifest
- WHEN `full` would publish 3 records and `--min-records` is 3
- THEN a signed manifest of those 3 records is installed

#### Scenario: omitted floor still allows a short first publish
- GIVEN a data directory with no installed manifest
- WHEN `full` would publish 1 record and `--min-records` is omitted
- THEN a signed manifest is installed

#### Scenario: record floor does not apply over a non-empty base
- GIVEN an installed manifest of 10 records
- WHEN `full` would publish 9 records with `--min-records` 100
- THEN the publish installs a successor

#### Scenario: empty installed manifest below the record floor
- GIVEN an installed manifest whose record count is 0
- WHEN `full` would publish 2 records and `--min-records` is 3
- THEN the process fails and that installed manifest is unchanged

### Requirement: Incremental refresh
`refresh` SHALL require a catalog written by a successful `full` for the
same query. It SHALL scrape that query conjoined with an `oai_updatedate`
lower bound taken from the stored watermark minus the configured overlap
(default 48 hours). It SHALL publish one successor whose segment list is
the previously installed segments followed by one or more delta segments of
upserts. It SHALL NOT write tombstones. When the scrape returns no kept
records it SHALL install no manifest. An item that appears only in the
refresh SHALL be visible from the new manifest, and packs of segments the
new manifest still lists SHALL be unchanged. Deletions at the Internet
Archive SHALL be reflected only by the next `full`. `refresh` SHALL NOT
remove an identifier.

#### Scenario: refresh picks up a new item
- GIVEN a published full crawl of a collection
- WHEN the server grows by one item and `refresh` runs
- THEN a lookup of the new identifier returns it, a lookup of an old identifier returns the old record, and the previous packs are byte-identical

#### Scenario: empty refresh
- GIVEN a published crawl and a server that returns no items for the refresh query
- WHEN `refresh` runs
- THEN the installed manifest is unchanged

### Requirement: Removals and rollup
Removals SHALL be applied only by `full`, which SHALL publish a successor
whose segment list contains only the segments just built, so an identifier
absent from that crawl is absent from the index. `refresh` SHALL NOT claim
to detect removals. `rollup` SHALL compact only the newest suffix of
segments after the catalog's base prefix, appending replacement segments
with fresh sequences, and SHALL refuse to compact from the oldest segment.
After a successful refresh, when the number of delta segments is at least
`--rollup-after` (default 8), the crawler SHALL roll up before it exits.
`--rollup-after 0` SHALL disable that automatic rollup. A rollup with no
delta segments SHALL install nothing.

#### Scenario: full crawl drops a removed identifier
- GIVEN a published crawl containing identifier A
- WHEN A disappears from the server and `full` runs again
- THEN a lookup of A is absent and an identifier that remained is present

#### Scenario: rollup replaces the delta suffix
- GIVEN a base segment and enough delta segments to meet the rollup threshold
- WHEN rollup runs
- THEN the installed manifest still starts with that base segment, the delta sequences are gone from the manifest, the new sequences are greater, and a lookup returns the same records as before the rollup

### Requirement: Signing key handling
The signing key SHALL be read from a file given by `--signing-key` or, if
that flag is absent, from the path in `INDEX_SIGNING_KEY_FILE`. The file
SHALL contain exactly 32 bytes. The crawler SHALL NOT write the key into
the data directory or the state directory, and SHALL NOT print the 32 key
bytes. The public-key line required by Publisher public key SHALL NOT count
as printing those bytes. A catalog whose recorded public key differs from
this key SHALL refuse to publish.

#### Scenario: key file is not copied
- GIVEN a 32-byte key file outside the data and state directories
- WHEN `full` completes
- THEN neither directory contains those 32 bytes

### Requirement: Fresh scrape request
The crawler SHALL send `fields` as the canonical names `identifier`, `btih`,
`title`, `item_size`, `mediatype`, `collection`, `oai_updatedate`,
`publicdate`, and `addeddate`, followed by a token derived from the query,
the page index, and the rejection attempt. The same three inputs SHALL
produce the same token. A page the crawler rejects SHALL be requested again
with a different token. `count` SHALL be the configured page size on every
attempt. An HTTP retry for 429, 5xx, or a connection failure SHALL repeat
the same URL. The token SHALL NOT be a separate query parameter.

#### Scenario: a rejected page is retried with a new fields token
- GIVEN a local scrape server that returns one foreign page for every request
- WHEN `full` rejects that page
- THEN each attempt's `fields` value differs, each value starts with the canonical names, `count` is unchanged, and the foreign page is not spooled

### Requirement: Query membership
The crawler SHALL reject a non-empty page when any item fails a checkable
clause of the crawl query. Checkable clauses are `mediatype:<token>`,
`collection:<token>`, `identifier:<token>`, and an inclusive UTC-day range
on `oai_updatedate`, `publicdate`, or `addeddate` written
`[START TO END]` where a bound is a `YYYY-MM-DD` day or `*`. A token is
ASCII letters, digits, and `_` `.` `-` `:`. A string matches a token when
it is equal. An array matches when any element is equal. A date value
matches when any parsed timestamp's UTC day is inside the range, inclusive.
A missing field does not match. The crawler SHALL split the query on
top-level ` AND ` only. A rejected page SHALL follow the existing
retry-then-stop path (eight attempts, then a resumable error) and SHALL
NOT be spooled. An empty item list SHALL NOT be a membership failure.

#### Scenario: refresh discards a page from before the filter day
- GIVEN a published catalog and a refresh query whose `oai_updatedate` lower bound is after every date on the served page
- WHEN `refresh` runs
- THEN the crawl stops with an error that says the page does not match, and the installed manifest is unchanged

#### Scenario: full discards another collection
- GIVEN the query `collection:nasa AND mediatype:movies` and a page whose items are in `collection:prelinger`
- WHEN `full` runs
- THEN no manifest is installed and no page file is written

#### Scenario: a later page from another query is not spooled
- GIVEN page 1 matches the query and page 2 is another collection, with identifiers that sort after page 1
- WHEN `full` runs
- THEN page 1 stays checkpointed, page 2 is not written, and no manifest is installed

#### Scenario: one in-range day is enough
- GIVEN an item whose `oai_updatedate` list contains `2009-08-26` and `2023-02-23`
- WHEN the query is `oai_updatedate:[2020-01-01 TO *]`
- THEN the item matches
- AND an item whose only listed day is `2009-08-26` does not match

#### Scenario: a matching bounded crawl publishes
- GIVEN a local server whose items are `collection:nasa` and `mediatype:movies`
- WHEN `full` runs with that query
- THEN those identifiers are readable from the installed manifest

### Requirement: Unverifiable queries
The crawler SHALL NOT reject a page merely because the query is `*:*` or
`*`, because a clause contains ` OR ` or parentheses, because a clause
starts with `-` or `NOT `, or because a clause names a field the membership
check does not compare. A date bound joined with top-level ` AND ` beside
such a clause SHALL still be checked. The default whole-archive query has
no checkable clause; its protection against a stale body SHALL be the
fields token alone. This requirement does not add a minimum record count.

#### Scenario: an OR query is not item-checked
- GIVEN items that would fail `mediatype:movies` and the query `mediatype:movies OR mediatype:audio`
- WHEN the page is checked
- THEN the OR query does not reject the page

#### Scenario: the default query still publishes
- GIVEN the query `*:*` and a local server of ordinary items
- WHEN `full` runs
- THEN the crawl publishes those items

### Requirement: Publisher public key
The crawler SHALL print the Ed25519 public key of the signing key it loaded
as 64 lowercase hex digits, the value `index-server serve --publisher-key`
accepts. A `full`, `refresh`, or `rollup` that installs a manifest SHALL
print one line `publisher-key <hex>` and exit zero. A run that installs
nothing SHALL NOT print that line. The command `pubkey` SHALL print that
same line and exit zero. `pubkey` SHALL load the key with `--signing-key`
or `INDEX_SIGNING_KEY_FILE`, the same rule as the other commands. `pubkey`
SHALL NOT require a data directory or a state directory and SHALL NOT
create or modify either. When no key source is set, the file is missing, or
the file is not exactly 32 bytes, the command SHALL exit non-zero and SHALL
NOT print a `publisher-key` line. That line SHALL NOT contain the 32 secret
key bytes.

#### Scenario: pubkey prints the serve key
- GIVEN a file of exactly 32 key bytes
- WHEN `pubkey` runs with `--signing-key` pointing at that file
- THEN stdout is one line `publisher-key` and the 64 lowercase hex digits of that key's public key, the process exits zero, and the key file is unchanged

#### Scenario: a publish prints the same line
- GIVEN a local scrape server and a 32-byte key file
- WHEN `full` installs a manifest
- THEN stdout contains a `publisher-key` line for that key, and neither the data directory nor the state directory contains the 32 key bytes

#### Scenario: missing key prints nothing
- GIVEN no `--signing-key` and no `INDEX_SIGNING_KEY_FILE`
- WHEN `pubkey` runs
- THEN the process exits non-zero and stdout has no `publisher-key` line

### Requirement: Library command isolation
The system SHALL add `index-crawler library --library DIR` for full unsigned sweeps only. Existing Crawl command, Record normalization and Fresh scrape request requirements SHALL continue to govern canonical full/refresh/rollup/pubkey behavior; library SHALL instead follow the library requirements here. Library SHALL take no signing key, data directory or canonical state directory and SHALL NOT open canonical publication files. Default library query SHALL be `*:*`; missing identifiers and invalid 40-hex btih SHALL be skipped and counted.

#### Scenario: signed output independence
- GIVEN a failed or interrupted library directory
- WHEN canonical full runs against the same fake source with and without that directory
- THEN its fields requests and packs are byte-identical, and library creates nothing in canonical data/state directories and reads no signing key

### Requirement: Library projection and bounded rows
Library SHALL request identifier, btih, mediatype, collection, oai_updatedate, publicdate, addeddate, creator, subject, date and language; prose SHALL additionally request description. A sweep-unique query/page/rejection token SHALL follow the names. HTTP retries SHALL repeat the URL; rejected pages SHALL change tokens and stop after eight attempts. Canonical membership, order, cursor, polite retry and end-of-results rules SHALL apply. Response reads SHALL enforce a configurable 64 MiB default limit during reading; exceeding it SHALL immediately stop resumably naming a smaller page size without rejection retries. Page size SHALL be 1..10000 and accepted rows SHALL NOT exceed requested count.

#### Scenario: replay rejected
- GIVEN a page repeating the previous identifiers
- WHEN library fetches it
- THEN eight distinct rejection tokens are tried, no page is accepted, and checkpoint/head remain unchanged

#### Scenario: oversized body
- GIVEN a body exceeding the configured limit
- WHEN library reads it
- THEN reading stops at limit plus one byte, one attempt occurs and the error advises smaller page size with unchanged head/checkpoint

### Requirement: Library source evidence and normalization
Versioned library rows SHALL store identifier, btih, source update evidence, bounded source creator/subject/date/language lists and acquisition-reduced description text. Per-field requested/present/malformed/clipped states SHALL be stored. Source strings SHALL cap at 65536 UTF-8 bytes and lists at 256 entries before HTML parsing. Description SHALL discard script/style, decode HTML, collapse whitespace and cap plain text at 4096 UTF-8 bytes. Reader normalization SHALL preserve boundaries, derive only conservative unambiguous calendar years and map tested eng/English and ara/Arabic aliases. Unknown values SHALL remain unknown with source evidence. Derived year/language SHALL NOT replace stored source evidence.

#### Scenario: distinct description states
- GIVEN prose rows with absent and overlong descriptions and a short-projection row
- WHEN read
- THEN absence, clipped text and unrequested description remain distinct and clipped text is valid UTF-8 within 4096 bytes

### Requirement: Library resume and lineage
Library SHALL hold one nonblocking writer lock. It SHALL durably write accepted pages, zstd-compressed, before advancing its atomic checkpoint; the checkpoint chain SHALL cover decoded page bytes. Resume SHALL refuse a checkpoint written by another format version before fetching, naming a clean directory as the remedy, unless that sweep's snapshot is already installed, in which case it SHALL only remove the leftovers. Resume SHALL refuse changed URL/query/projection and MAY decrease page size. Head SHALL record query and projection. A new differing sweep SHALL require --replace, creating a new random lineage; --replace SHALL NOT change an in-flight sweep. Lineage SHALL identify one fixed query/projection history. Sweep identity SHALL persist before fetching.

#### Scenario: interrupted sweep
- GIVEN a stable multi-page source
- WHEN interrupted after a durable page and resumed
- THEN rows equal uninterrupted acquisition without duplicates

#### Scenario: incompatible inputs
- GIVEN a checkpoint or installed head
- WHEN query or projection changes without permitted replacement
- THEN library refuses before fetching or changing checkpoint/head

#### Scenario: older checkpoint
- GIVEN a checkpoint of format version 1 with uncompressed pages
- WHEN library resumes
- THEN it refuses before any request and leaves checkpoint, pages and head unchanged

### Requirement: Library atomic snapshots
Library SHALL stream sorted accepted rows into one immutable versioned snapshot stored zstd-compressed, verify its SHA-256, count and order, then atomically replace and fsync the unsigned head as the sole commit point. The SHA-256 and count SHALL cover the decoded stream and the head SHALL record the stored file length. Readers SHALL open both the uncompressed version 1 form and the compressed version 2 form, SHALL verify the stored length and the complete decoded snapshot before yielding rows and expose generation, digest and normalization version. Corruption SHALL fail closed; recovery SHALL require an operator restoring files or starting a clean directory, never guessing. Snapshots previously installed SHALL remain untouched.

#### Scenario: seal crash boundaries
- GIVEN a completed fetch
- WHEN killed after snapshot rename before head install, or after head install before cleanup
- THEN resume installs that sweep once with one snapshot name and one generation increment

#### Scenario: corrupt source
- GIVEN a corrupt head or referenced snapshot
- WHEN opened
- THEN an explicit error is returned and no rows are yielded; a clean-directory sweep can recover independently

#### Scenario: compressed round trip
- GIVEN a sealed version 2 snapshot
- WHEN opened
- THEN rows, count and digest equal those of the same rows written uncompressed, and the stored file is smaller

#### Scenario: damaged compressed stream
- GIVEN a version 2 snapshot truncated or altered while keeping or changing its length
- WHEN opened
- THEN an explicit error is returned and no rows are yielded

#### Scenario: version 1 still reads
- GIVEN an installed uncompressed version 1 snapshot
- WHEN opened by this reader
- THEN it verifies and yields the same rows

### Requirement: Library full replacement and identity
Every completed full sweep SHALL replace rows whole regardless of source timestamps and remove absent identifiers. It SHALL NOT retain previous fields for changed identity or missing fields. Default shrink guard SHALL refuse below 90 percent of installed row count unless --allow-shrink. Downstream binding SHALL require both identifier and btih equality and SHALL NOT create signed membership or download targets.

#### Scenario: stale timestamp and clearing
- GIVEN an old creator with a far-future update time
- WHEN a completed sweep omits creator or changes btih
- THEN no prior creator survives and the new whole row wins

#### Scenario: shrink guard
- GIVEN an installed ten-row snapshot
- WHEN an eight-row sweep seals without override
- THEN head is unchanged; --allow-shrink permits replacement

### Requirement: Versioned full two-letter language normalization
The network-free library-format reader SHALL use normalization version 2 and the pinned iso-codes JSON described in this change's provenance evidence. The source contains 183 alpha-2 entries and SHALL retain original attribution, LGPL-2.1-or-later license and source notices when vendored, distinct from Rust code licensing. Exact aliases SHALL include canonical alpha-2, terminologic alpha-3, bibliographic alpha-3 when present, semicolon-separated English name variants and variants with one trailing parenthetical removed, plus measured scc to sr. Input SHALL trim and ASCII-lowercase, without prefix matching, delimiter splitting or comma shortening. Conflicting aliases SHALL fail table validation and never choose an arbitrary code. Unknowns, non-two-letter languages, mul/und/zxx/mis and decorated/delimited names SHALL stay unknown with raw source evidence unchanged. Canonical outputs SHALL be deduplicated and source year normalization SHALL remain unchanged.

#### Scenario: measured aliases and conservative unknowns
- GIVEN all distinct raw language values from the bounded feed sample and negative decorated/multilingual values
- WHEN normalized
- THEN the pinned expectation matrix yields 24 mapped and two unknown distinct feed values, bibliographic/terminologic aliases agree, and unsupported values stay unknown

### Requirement: Bounded internal normalization diagnostics
The derived index payload SHALL count bound language-present rows, bound present rows without any code and known-language rows separately. Unmapped raw observations, including unknown values in mixed arrays, MAY be retained only in bounded internal diagnostics: at most 4096 keys clipped to 64 UTF-8 bytes before retention, no eviction, at most 32 reported tracked keys sorted count-descending/key-ascending, with untracked-observation and clipping counters. Clipped-key collisions SHALL aggregate and be disclosed. Diagnostic counts SHALL NOT be described as a global top set after saturation or as row counts. Logs SHALL contain aggregate counters only, never raw/clipped value labels. HTTP SHALL contain no unmapped labels or diagnostic payload. Source evidence SHALL NOT be modified by diagnostic clipping.

#### Scenario: diagnostic saturation and privacy
- GIVEN more than 4096 distinct unmapped values and mixed known/unknown language arrays
- WHEN indexed
- THEN retained keys/list/bytes stay bounded, clipping/untracked counters disclose losses, row counters retain their separate meaning, and no raw label appears in logs or HTTP

### Requirement: Library off-host archive
The system SHALL add `index-crawler library-archive --library DIR --blob-door URL`, which verifies the installed snapshot completely, stores the snapshot file under the base58 Blake3 of its stored bytes, stores a bundle naming the head and that hash, records both hashes beside the head and prints the bundle hash. It SHALL send no blob the door already holds. `library --blob-door URL` SHALL archive after a completed sweep; a failed upload SHALL leave the installed head in place, exit unsuccessfully and name `library-archive` as the retry. `index-crawler library-restore --library DIR --blob-door URL --bundle HASH` SHALL refuse a directory holding a head, checkpoint or page spool, SHALL refuse any fetched blob whose Blake3 differs from its name or whose length exceeds the head's stored length, SHALL refuse a bundle whose file name is not the one its version dictates, and SHALL install the head only after the fetched snapshot passes the complete verification every reader applies. A refused restore SHALL leave no head and no snapshot. The index server SHALL NOT contact the door.

#### Scenario: archive twice
- GIVEN an installed snapshot already archived
- WHEN archive runs again, with or without its local record
- THEN the same bundle hash is returned and no blob is sent

#### Scenario: restore into a clean directory
- GIVEN a bundle hash and an empty directory
- WHEN restore runs
- THEN the head and every row equal the archived library

#### Scenario: door returns wrong bytes
- GIVEN a door answering the snapshot hash with altered or overlong bytes
- WHEN restore runs
- THEN it fails and the directory holds no head and no snapshot

#### Scenario: unsafe bundle
- GIVEN a bundle valid for its own hash whose head names a file outside the snapshot naming rule
- WHEN restore runs
- THEN it is refused before any snapshot is fetched
