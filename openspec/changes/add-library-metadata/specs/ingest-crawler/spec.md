## ADDED Requirements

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
Library SHALL hold one nonblocking writer lock. It SHALL durably write accepted pages before advancing its atomic checkpoint. Resume SHALL refuse changed URL/query/projection and MAY decrease page size. Head SHALL record query and projection. A new differing sweep SHALL require --replace, creating a new random lineage; --replace SHALL NOT change an in-flight sweep. Lineage SHALL identify one fixed query/projection history. Sweep identity SHALL persist before fetching.

#### Scenario: interrupted sweep
- GIVEN a stable multi-page source
- WHEN interrupted after a durable page and resumed
- THEN rows equal uninterrupted acquisition without duplicates

#### Scenario: incompatible inputs
- GIVEN a checkpoint or installed head
- WHEN query or projection changes without permitted replacement
- THEN library refuses before fetching or changing checkpoint/head

### Requirement: Library atomic snapshots
Library SHALL stream sorted accepted rows into one immutable versioned snapshot, verify its SHA-256, count and order, then atomically replace and fsync the unsigned head as the sole commit point. Readers SHALL verify the complete snapshot before yielding rows and expose generation, digest and normalization version. Corruption SHALL fail closed; recovery SHALL require an operator restoring files or starting a clean directory, never guessing. Snapshots previously installed SHALL remain untouched.

#### Scenario: seal crash boundaries
- GIVEN a completed fetch
- WHEN killed after snapshot rename before head install, or after head install before cleanup
- THEN resume installs that sweep once with one snapshot name and one generation increment

#### Scenario: corrupt source
- GIVEN a corrupt head or referenced snapshot
- WHEN opened
- THEN an explicit error is returned and no rows are yielded; a clean-directory sweep can recover independently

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
