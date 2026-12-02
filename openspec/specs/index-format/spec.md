# index-format Specification

## Purpose

The on-disk and on-wire format of the mirrored Internet Archive torrent index: bounded immutable segments of records, cut into piece-aligned chunks addressed by their BEP 52 root, listed by one Ed25519-signed manifest, updated by delta segments, readable sparsely from any chunk source, and laid out as a torrent. Every server protocol and mesh peer reads this format.

## Requirements

### Requirement: Record model
The index SHALL store, per Internet Archive item, a record of identifier, v1
infohash (20 bytes), title, size in bytes, mediatype and a list of
collections. A tombstone SHALL carry only an identifier.

#### Scenario: record round-trips through a segment
- GIVEN a record with identifier, infohash, title, size, mediatype and two collections
- WHEN it is written into a segment and read back by identifier
- THEN every field equals the original

### Requirement: Bounded immutable sorted segments
A segment SHALL hold at most `max_entries` entries strictly ascending by
identifier bytes, an infohash prefix index, a title term index and a
directory, encoded as one byte stream with physical offsets. A segment SHALL
NOT change after it is built. The builder SHALL hold its sink from
construction and hand each completed chunk to it during `push`, SHALL reject
unsorted or duplicate identifiers and oversized records, and SHALL cut a new
segment every `max_entries` entries. After any input or sink error the builder
SHALL yield no segment descriptor; chunks already emitted MAY remain in the
sink.

#### Scenario: identical input builds identical segments
- GIVEN the same entries, chunk size and entry cap
- WHEN segments are built twice
- THEN both builds yield the same chunk ids in the same order

#### Scenario: unsorted input is refused
- GIVEN entries whose identifiers are not strictly ascending
- WHEN they are pushed to the builder
- THEN the builder returns an error and emits no segment descriptor

#### Scenario: chunks are emitted before finish
- GIVEN a builder whose pushed records exceed one chunk
- WHEN the pushes return and `finish` has not been called
- THEN the sink has already received at least one chunk

#### Scenario: sink failure
- GIVEN a sink that fails on its second chunk
- WHEN records are pushed past that point
- THEN the sink's error is returned, later calls fail, and `finish` yields no descriptor

#### Scenario: golden multi-chunk layout
- GIVEN entries at 16 KiB chunks that need internal padding, a term whose postings exceed one chunk, a tombstone, and a directory crossing a chunk boundary
- WHEN the segment is built and its stream is walked independently
- THEN every directory offset lands on the block it names, padding bytes are zero, and the chunk ids equal pinned golden values

### Requirement: Piece-aligned hash-addressed chunks
The segment stream SHALL be cut into chunks of exactly the manifest's
`chunk_size` bytes, zero padded, where `chunk_size` is a power of two between
16 KiB and 16 MiB and equals the piece length of any torrent built from the
index. Each chunk SHALL be addressed by its BEP 52 pieces root (SHA-256 merkle
tree over its 16 KiB blocks) and the manifest SHALL also record its SHA-1. A
verifying reader SHALL check length, root and SHA-1 of every chunk it reads.

#### Scenario: chunk root matches BEP 52
- GIVEN a 256 KiB chunk
- WHEN its address is computed
- THEN it equals an independently computed merkle root of the SHA-256 hashes of its sixteen 16 KiB blocks

#### Scenario: tampered or wrong-length chunk is rejected
- GIVEN a chunk store where one chunk's bytes were altered or truncated
- WHEN a verifying reader fetches that chunk
- THEN the read fails with a chunk mismatch error, not a "not found" result

### Requirement: Signed canonical manifest
The manifest SHALL list publisher key, sequence, optional parent manifest id,
chunk size, and each segment's seq, identifier range, counts, offsets and
chunk references oldest first, in a canonical binary encoding with
shortest-form varints, signed with Ed25519 over a domain-separated message.
Verification SHALL use a caller-supplied trusted key, strict Ed25519
verification, and SHALL fail when the signature, the embedded publisher key,
or any encoding or range rule is invalid.

#### Scenario: verify with the trusted key
- GIVEN a manifest signed by the publisher
- WHEN it is verified with the publisher's public key
- THEN verification succeeds and yields the same manifest

#### Scenario: wrong key, altered body, or non-canonical envelope
- GIVEN a signed manifest
- WHEN it is verified with another key, or one body byte is changed, or its length prefix is re-encoded in a longer varint form, or bytes are appended
- THEN verification fails

#### Scenario: malformed bodies are rejected
- GIVEN a body with an overlong or overflowing varint, a chunk size outside the allowed range, a chunk count that does not cover the stream length, or descending segment seq values
- WHEN it is decoded
- THEN decoding fails without allocating beyond the input size

### Requirement: Delta updates and lineage
An update SHALL be a new segment of upserts and tombstones appended to a new
manifest that names its parent by id, with a greater sequence, the same
publisher and the same chunk size. Readers SHALL resolve the newest segment
first, and an entry SHALL be hidden when a newer segment holds its identifier.
The manifest SHALL report the distinct chunks absent from any older manifest.
Compaction SHALL accept only a run of segments ending at the newest segment,
SHALL append bounded replacement segments with seqs above every existing seq,
SHALL drop tombstones only when the run starts at the oldest segment, and
SHALL reject any other range with a typed error. Segment seqs SHALL be
strictly ascending within a manifest; never reusing a seq is the publisher's
invariant.
Freshness (refusing a manifest not newer than the retained one) is the
caller's responsibility, supported by a sequence comparison.

#### Scenario: upsert changes hash and title, delta deletes
- GIVEN a base with record A (hash H, title "red fox") and record B
- WHEN a delta upserts A with hash J and title "blue fox" and tombstones B
- THEN identifier lookup of A returns the new record, B is absent, lookup by H and search "red" find nothing, lookup by J and search "blue" find A, and search "fox" returns A once

#### Scenario: delete then reinsert
- GIVEN B tombstoned in one delta and reinserted in a later delta
- WHEN B is looked up by identifier, infohash and title
- THEN the reinserted record is returned

#### Scenario: compaction preserves answers
- GIVEN a base and two deltas
- WHEN all segments are compacted
- THEN identifier, infohash and title answers are unchanged and the result holds no tombstones

#### Scenario: suffix-only compaction
- GIVEN segments with seqs 1, 2, 3 where seq 3 updates A's title and tombstones B, which seq 1 holds
- WHEN compaction of seq 2 alone is requested
- THEN it fails with a compaction-range error
- AND compaction of seqs 2–3 yields segments [1, 4] that keep B's tombstone and give unchanged answers

#### Scenario: delta fetch is small
- GIVEN a parent manifest and a child that appends one delta segment
- WHEN the child computes missing chunks against the parent
- THEN the result is the delta segment's chunks not already in the parent, each once

#### Scenario: successor validation
- GIVEN a parent manifest
- WHEN a candidate child has the wrong parent id, a sequence not greater, a different chunk size, or a different publisher
- THEN `check_successor` fails; an append-only child is classified Append and a compacted child Rewrite

### Requirement: Point and title lookups
The index SHALL answer lookup by identifier, lookup of all records with a
given infohash (ascending identifier), and title search returning visible
records whose title tokens contain every query token, in ascending identifier
order, at most `limit`. Tokens SHALL be lowercase maximal runs of alphanumeric
characters truncated to 64 bytes on a char boundary, with the same function at
build and query time. A query with no tokens SHALL return no results.
Visibility filtering and deduplication SHALL happen before `limit` applies.

#### Scenario: lookups over a built index
- GIVEN an index built from sample records
- WHEN it is queried by identifier, by infohash, and by two title words
- THEN it returns the matching record for each point lookup and only records whose titles contain both words

#### Scenario: duplicate and prefix-colliding infohashes
- GIVEN two records sharing a full infohash and others sharing its 8-byte prefix across an infohash block boundary
- WHEN the infohash is looked up
- THEN both records with the full hash are returned in identifier order and the prefix-only matches are not

#### Scenario: shadowed first result under a limit
- GIVEN a title query whose lowest-identifier base match is shadowed by a delta
- WHEN it is searched with limit 1
- THEN the result is the next visible match, not an empty list

#### Scenario: long, multibyte and empty queries
- GIVEN titles with tokens longer than 64 bytes and non-ASCII letters
- WHEN searched with the same tokens in another case, and with a query of only punctuation
- THEN the long and non-ASCII tokens match, and the punctuation query returns nothing

### Requirement: Portable sparse core
The format crate SHALL build for `wasm32-unknown-unknown` with default
features; filesystem access SHALL be behind a non-default feature. A chunk
read miss SHALL be a typed error naming the chunk, so a caller can fetch that
chunk and retry, and a lookup SHALL read only the chunks it needs.

#### Scenario: wasm build
- GIVEN the workspace
- WHEN `cargo build -p index-format --target wasm32-unknown-unknown` runs
- THEN it succeeds

#### Scenario: sparse fetch and retry
- GIVEN a sparse source that starts empty and a full store
- WHEN a lookup is retried, fetching each chunk named by a missing-chunk error
- THEN the lookup succeeds and fetched far fewer chunks than the manifest lists

### Requirement: Torrent layout
The crate SHALL map a manifest to a torrent file list: one `chunk_size` file
per chunk occurrence in manifest order, at zero-padded paths whose byte order
equals manifest order, each with pieces root equal to its chunk root, and v1
piece hashes equal to the chunk SHA-1s in that order; the signed manifest MAY
be the last file.

#### Scenario: layout order
- GIVEN a manifest with several segments
- WHEN the torrent layout is computed
- THEN paths sort in manifest order, every file is `chunk_size` bytes, and the v1 piece list equals the chunk SHA-1s in that order
