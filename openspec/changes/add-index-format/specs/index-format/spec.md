## ADDED Requirements

### Requirement: Record model
The index SHALL store, per Internet Archive item, a record of identifier, v1
infohash (20 bytes), title, size in bytes, mediatype and a list of
collections. Within one segment identifiers SHALL be unique.

#### Scenario: record round-trips through a segment
- GIVEN a record with identifier, infohash, title, size, mediatype and two collections
- WHEN it is written into a segment and read back by identifier
- THEN every field equals the original

### Requirement: Immutable sorted segments
A segment SHALL hold records sorted by identifier together with an infohash
index, a title term index and a directory, encoded as one byte stream. A
segment SHALL NOT change after it is built; updates SHALL produce new
segments.

#### Scenario: identical input builds identical segments
- GIVEN the same entries and chunk size
- WHEN a segment is built twice
- THEN both builds yield the same chunk ids in the same order

### Requirement: Piece-aligned hash-addressed chunks
The segment stream SHALL be cut into chunks of exactly the manifest's
`chunk_size` bytes, zero padded, where `chunk_size` is a power of two between
16 KiB and 16 MiB and equals the piece length of any torrent built from the
index. Each chunk SHALL be addressed by its BEP 52 pieces root (SHA-256 merkle
tree over 16 KiB blocks, leaf layer padded with zero hashes to a power of two),
and the manifest SHALL also record each chunk's SHA-1.

#### Scenario: chunk root matches BEP 52
- GIVEN a chunk of 256 KiB
- WHEN its address is computed
- THEN it equals the merkle root of the SHA-256 hashes of its sixteen 16 KiB blocks

#### Scenario: tampered chunk is rejected
- GIVEN a chunk store where one chunk's bytes were altered
- WHEN a reader with verification fetches that chunk
- THEN the read fails with a hash mismatch and returns no record

### Requirement: Signed manifest
The manifest SHALL list chunk size, sequence, optional parent manifest hash,
publisher key, and each segment's chunk references oldest first, in a
canonical binary encoding signed with Ed25519 over a domain-separated message.
Verification SHALL use a caller-supplied trusted key and SHALL fail when the
signature, the embedded publisher key, or the encoding is invalid.

#### Scenario: verify with the trusted key
- GIVEN a manifest signed by the publisher
- WHEN it is verified with the publisher's public key
- THEN verification succeeds and yields the same manifest

#### Scenario: wrong key or altered body
- GIVEN a signed manifest
- WHEN it is verified with another key, or one byte of the body is changed
- THEN verification fails

### Requirement: Delta updates
An update SHALL be a new segment of upserts and tombstones appended to a new
manifest that names its parent by hash. Readers SHALL resolve the newest
segment first, and a record SHALL be hidden when a newer segment holds its
identifier. The manifest SHALL report the chunks a holder of its parent lacks.
Compaction SHALL merge all segments into one segment with no tombstones.

#### Scenario: upsert and delete through a delta
- GIVEN a base segment with records A and B
- WHEN a delta upserts A with a new title and tombstones B
- THEN lookup of A returns the new title, lookup of B returns nothing, and title search no longer finds B or A's old title

#### Scenario: delta fetch is small
- GIVEN a parent manifest and a child manifest that adds one delta segment
- WHEN the child computes missing chunks against the parent
- THEN the result is exactly the delta segment's chunks

### Requirement: Point and title lookups
The index SHALL answer lookup by identifier, lookup by infohash, and title
search where a query matches records whose title contains every query term
(case-insensitive, split on non-alphanumeric characters).

#### Scenario: lookups over a built index
- GIVEN an index built from sample records
- WHEN it is queried by identifier, by infohash, and by two title words
- THEN it returns the matching record for each point lookup and only records whose titles contain both words

### Requirement: Portable core
The format crate SHALL build for `wasm32-unknown-unknown` with default
features. Filesystem access SHALL be behind a non-default feature.

#### Scenario: wasm build
- GIVEN the workspace
- WHEN `cargo build -p index-format --target wasm32-unknown-unknown` runs
- THEN it succeeds
