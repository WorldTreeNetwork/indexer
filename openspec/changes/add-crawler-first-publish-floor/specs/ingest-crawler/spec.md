## MODIFIED Requirements

### Requirement: Crawl command
<!-- base: 9394321e898fa7428c3ad4cd32216eca05566429 openspec/specs/ingest-crawler/spec.md -->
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

### Requirement: Shrink guard
<!-- base: 9394321e898fa7428c3ad4cd32216eca05566429 openspec/specs/ingest-crawler/spec.md -->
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

#### Scenario: empty installed manifest still meets the record floor
- GIVEN an installed manifest whose record count is 0
- WHEN `full` would publish 2 records and `--min-records` is 3
- THEN the process fails and that installed manifest is unchanged

### Requirement: Signing key handling
<!-- base: 9394321e898fa7428c3ad4cd32216eca05566429 openspec/specs/ingest-crawler/spec.md -->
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

## ADDED Requirements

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
