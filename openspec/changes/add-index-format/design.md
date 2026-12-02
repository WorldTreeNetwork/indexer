# Design: add-index-format

Amended 2026-12-01 after advise round 1 (`reviews/2026-12-01-advise.md`,
R1–R6) and round 2 (`reviews/2026-12-01-advise-r2.md`, R2-A, R2-B, notes).
Section tags `[R#]` mark the answers. R2-B follows orchestrator DECISION 1 in
`steer.md`.

## ADR: index format (proposed ADR-001, folds into ARCHITECTURE.md)

**Context.** One index is served four ways (HTTP, Torznab, BitTorrent tracker,
index-as-torrent) and shared peer-to-peer by browser (WASM, WebRTC) and native
(QUIC) mesh clients. Spike `ia-btih-scrape`: ~129M IA items, ~121 B per record
raw. Updates arrive as crawls that touch a small fraction of items.

**Decision.**

1. The index is an ordered list of **immutable segments** under one **signed
   manifest**. A segment is entries (records and tombstones) sorted by
   identifier plus two secondary indexes (infohash prefix, title terms) and a
   directory, written as one byte stream.
2. **Segments are bounded** `[R1]`: at most `max_entries` entries (default
   4,194,304; hard ceiling `u32::MAX`). A full index is a *run* of base
   segments with disjoint, ascending identifier ranges, followed by delta
   segments. The manifest records each segment's min and max identifier, so
   identifier lookups skip segments whose range excludes the key. No core path
   needs the whole index in memory or an external sort.
3. The stream is cut into **chunks of exactly `chunk_size` bytes** (zero
   padded). `chunk_size` is a power of two in [16 KiB, 16 MiB], default
   256 KiB, and is the **piece length** of any torrent built from the index.
4. A chunk is addressed by its **BEP 52 pieces root**: SHA-256 merkle tree
   over its 16 KiB blocks. Every chunk is a power-of-two number of whole
   blocks, so no padding leaves arise; padded zero bytes inside a chunk are
   real bytes and are hashed. A piece-sized file in a v2 torrent has exactly
   this root and no piece-layer entry. The manifest also records the chunk's
   SHA-1, which is the v1 piece hash when chunk files are concatenated in the
   pinned torrent order (every chunk is a whole piece; no pad files).
5. **Deltas** are new segments appended to the manifest: upserts (full
   records) and tombstones (identifier only). Newest segment wins per
   identifier. **Compaction** merges a **newest-suffix run** of segments (a
   run that ends at the newest segment; the whole list is the full case) into
   new bounded segments appended with fresh seqs above the current maximum.
   Tombstones are dropped only when the run starts at the oldest segment
   (full compaction). Any other range is rejected with
   `Error::CompactionRange` `[R2-B, steer.md DECISION 1]`.
6. The manifest is **Ed25519-signed** (strict verification) over a canonical
   binary body with a domain-separation prefix. Verifiers pass the trusted
   publisher key; the key in the body must equal it. Every varint is
   shortest-form, so each manifest has exactly one valid byte encoding and
   one id `[R2]`.
7. The core crate has **no filesystem, network, threads or randomness**, so
   it compiles for `wasm32-unknown-unknown`. Reads go through a synchronous
   `ChunkSource` whose miss is a typed, recoverable `MissingChunk(id)`; an
   async fetcher (mesh, HTTP) fetches that one chunk and retries `[R6]`. A
   filesystem store sits behind the `fs` feature.

**Consequences.** Unchanged segments keep their chunk ids across manifests.
A small delta costs at least one chunk. Infohash and title queries visit every
segment (~31 base segments at 129M with the default cap, plus deltas); each
visit is a cached directory plus one or a few chunks. No block compression yet:
the codec byte is reserved (`0 = raw`); a reader SHALL reject an unknown codec,
so adding a codec is an extension that old readers refuse loudly, not a silent
compatibility promise `[R2]`. Space held by superseded base entries is
reclaimed only by full compaction, and a full compaction re-cuts the base
segments, so most chunk ids change and replicas re-fetch most of the index.
Mid-list or leveled compaction is a later change, not this one.

**Rejected.** (a) SHA-1-addressed chunks: weak, and v2 clients would not share
hashes. (b) One merkle tree over the whole index: a delta would change every
interior node. (c) Content-defined chunking: does not match a fixed piece
length. (d) serde/postcard: format would hinge on a crate's encoding.
(e) Trusting the embedded key: lets anyone re-sign. (f) One unbounded base
segment with external-sort scratch in the core: needs filesystem or GBs of
RAM in the builder; bounded segments get the same lookups with a few more
directory reads.

## Capacity and memory `[R1]`

**Unmeasured estimates** (see Measurements owed). The spike's 8–16 GB covers
record payload only; the table is the whole index:

| Part | Per record | At 129M |
|---|---|---|
| Records (raw, binary hash) | ~121 B | ~15.6 GB |
| Infohash index (8 B prefix + u32) | 12 B | ~1.5 GB |
| Title postings (~6 terms × ~2 B) + term strings | ~14 B | ~1.8 GB |
| Padding (≤ one partial entry per chunk) + directories | <1% | <0.2 GB |
| **Total** | | **~19 GB** |

Peak memory:

- **Build** of one segment `[R2-A]`: the builder owns a `&mut ChunkSink`
  from construction (`SegmentBuilder::new(cfg, seq, &mut sink)`); each
  `push` appends to the current record block and hands every completed chunk
  to the sink before returning. Record bytes are never retained beyond the
  chunk being filled. Held in memory: infohash entries (12 B/entry) and the
  term map (term → ordinal list, ~4 B per posting plus term strings).
  Target budget at the default cap: ≤ 512 MiB, unmeasured; the scale fixture
  measures a full configured segment including term-map, string and allocator
  overhead. If it misses, the default cap drops; the format does not change.
- **Failure** `[R2-A]`: a sink error is returned unchanged from the `push` or
  `finish` that hit it; so is an input error (unsorted, duplicate, oversized
  record). The builder is then dead: later calls return an error and it yields
  no `SegmentDesc`. Chunks already handed to the sink stay there; they are
  content-addressed and unreferenced until a manifest names them, so no
  rollback is needed.
- **Compaction**: a k-way merge of per-segment sorted cursors (one chunk
  buffered per input) feeding the same streaming builder, which cuts a new
  segment every `max_entries`. Peak = build budget + one chunk per input
  segment.
- **Reader**: one parsed directory per segment (fences only: ~one fence per
  chunk, ~40 B each; ~2–4 MB per 4M-entry segment) plus whatever chunk cache
  the caller's source keeps.
- **Title query**: posting lists are decoded lazily through a cursor that
  reads one chunk at a time; intersection is a streaming merge; results are
  merged across segments in identifier order and stop at `limit`. Peak = one
  chunk per (query term × segment being merged) plus `limit` records. A
  common term with 4M postings in a segment is never materialized.

## Layout policy (determinism scope) `[R4]`

Deterministic for one format version: the same entries, `chunk_size` and
`max_entries` yield byte-identical chunks from any writer that follows this
policy. The policy:

- Input entries SHALL be strictly ascending by identifier bytes (UTF-8, byte
  order). Duplicate or unsorted identifiers are a build error. An empty input
  builds no segment.
- Offsets are **physical**: positions in the concatenation of the segment's
  chunks, padding included.
- Sections follow each other: record blocks, infohash blocks, term blocks,
  directory. Block header is `codec u8 · count u32 LE` (5 bytes).
- **Greedy packing** for record, infohash and term blocks: at the current
  position, if the 5-byte header plus the next entry does not fit in the
  remaining bytes of the current chunk, zero-pad to the next chunk boundary.
  Then append entries to the block while the header plus entries fits in that
  chunk. Close the block, continue with the next.
- An entry larger than `chunk_size − 5` is **oversized**. Record entries that
  are oversized are a build error (ingest truncates titles). Term entries may
  be oversized: such an entry gets its own single-entry block starting on a
  chunk boundary and spanning chunks; the next block starts right after it.
- Infohash entries are sorted by (prefix bytes, ordinal); terms by bytes.
- The directory starts right after the last term block (no alignment) and
  may span chunks. `stream_len` = end of directory. Bytes from `stream_len`
  to `nchunks × chunk_size` are zero (final padding); `nchunks =
  ceil(stream_len / chunk_size)`.
- `record_count` counts all entries, tombstones included. Tombstones occupy
  ordinals but appear in neither secondary index.

## Byte formats

`v` = unsigned LEB128, **shortest form only**; a decoder rejects overlong
encodings and values over 64 bits, then range-checks into the target width.
`str` = `v len` + UTF-8 (invalid UTF-8 is an error). `h32`, `h20` = raw bytes.
A decoder checks every length against the bytes remaining before allocating,
uses checked arithmetic for offsets, and rejects trailing bytes `[R2]`.

### Entry

```
kind u8              0 = live, 1 = tombstone, other = error
identifier str       non-empty
-- live only --
infohash h20
title str
size v
mediatype str
ncollections v, collection str ×n
```

### Blocks

- Record block: `count` entries, ascending identifier.
- Infohash block: `count` × (`prefix [u8;8]` · `ordinal u32 LE`).
- Term block: `count` × (`term str` · `v npostings` (≥1) · `v` deltas ×n);
  the first delta is the ordinal itself, later deltas ≥ 1. Ordinals <
  `record_count`.

### Directory

```
"IXSD" · version u8 = 1
v record_count
v n_record_fences × (first identifier str · v first_ordinal · v offset · v len)
v n_hash_fences   × (first prefix [u8;8] · v offset · v len)
v n_term_fences   × (first term str · v offset · v len)
```

Validation: fences strictly ascending by key (hash fences non-decreasing, as
equal prefixes may span blocks); ordinals ascending and < record_count;
every `offset + len` ≤ directory offset; blocks do not overlap.

### Manifest

```
body:
  "IXMF" · version u8 = 1
  publisher h32 (Ed25519 public key)
  sequence v
  parent u8 (0|1) [· h32 = id of the parent manifest]
  created_unix v
  chunk_size v                 power of two in [16384, 16777216]
  v nsegments (≥ 0), each:
    v seq                      strictly ascending in list order
    min_id str · max_id str    min ≤ max
    v record_count (≥ 1, ≤ u32::MAX)
    v stream_len · v dir_offset · v dir_len   dir_offset + dir_len = stream_len
    v nchunks (= ceil(stream_len / chunk_size)) × (root h32 · sha1 h20)
signed file:
  "IXSM" · v body_len · body · signature [u8;64]
signature = Ed25519(sk, "index-format/manifest/v1\0" || body), verified strictly
manifest id = SHA-256(signed file bytes)
```

A root appearing twice in a manifest must carry the same SHA-1.

## Verification boundaries `[R2]`

| Boundary | Checks |
|---|---|
| `SignedManifest::verify(trusted)` | envelope magic, shortest `body_len`, exact length; strict Ed25519 over domain ‖ body; embedded publisher = trusted key; body decodes fully with the manifest rules above |
| `VerifyingSource` (every chunk read) | length = `chunk_size`, BEP 52 root = id, SHA-1 = manifest's sha1 |
| `Index::open` / segment open | directory decodes and validates against the segment descriptor |
| Block/entry decode (lazy) | codec 0, counts fit the block, entry tags, UTF-8, posting bounds and order |

A valid signature authenticates bytes; decoding still validates them. A
missing chunk is `Error::MissingChunk(id)`, a bad chunk `Error::ChunkMismatch`;
neither is ever reported as "not found".

## Lookup semantics `[R3]`

- **Visibility.** A candidate entry for identifier `id` from segment `s` is
  visible iff it is live and no segment newer than `s` (whose id range covers
  `id`) holds an entry for `id`, whatever its hash or title. Every candidate,
  from any index, passes this check, and dedup/filtering happens before
  `limit`.
- **Identifier**: newest segment whose range covers `id` and holds it wins;
  a tombstone there means absent.
- **Infohash**: `find_by_infohash(h)` returns every visible live record whose
  full infohash is `h`, ascending identifier. Within a segment the scan
  starts at the last fence whose first prefix is *strictly less* than the
  target prefix (or the first fence) and continues across blocks while the
  prefix ≤ target, so equal prefixes spanning blocks are all seen.
  `get_by_infohash(h)` is the first of those.
- **Title**: tokenize = Unicode lowercase (`char::to_lowercase`), split into
  maximal runs of `char::is_alphanumeric` characters, truncate each token to
  at most 64 bytes on a char boundary, deduplicate. The character tables are
  those of the Rust `core` library of the pinned toolchain (`rust-toolchain.toml`
  pins it); the golden test asserts `char::UNICODE_VERSION` equals the version
  recorded with the fixture. A toolchain bump that changes the
  Unicode version is a tokenizer change: the golden fixture includes non-ASCII
  titles so the change is caught, and indexes built before it are rebuilt by a
  full compaction. No Unicode normalization
  (NFC/NFKC) is applied; ingest may normalize titles before building.
  Writer and reader use the same function. A query with no tokens returns no
  results. Results: visible live records whose token set contains every query
  token, ascending identifier, at most `limit`. Truncation can make two long
  tokens that share a 64-byte prefix match each other; this is accepted.
- Compaction preserves all three answers.

## Lineage `[R5]`

- Segment list order is authoritative (oldest first); `seq` is strictly
  ascending in that order. Readers enforce that within one manifest and
  check a child against its parent with `check_successor`. "Never reused
  within a lineage" is a **publisher-side writer invariant**: the publisher
  allocates every new seq above the maximum it has ever issued. A reader
  holding only the parent cannot prove historical non-reuse and does not try.
- **Compaction ranges** `[R2-B, steer.md DECISION 1]`: `compact` accepts only
  a run `k..n` ending at the newest segment. The child's segment list is the
  parent's `0..k` unchanged followed by the replacement segments, with seqs
  `first_seq, first_seq+1, …` where `first_seq` > every seq in the parent.
  Tombstones are kept unless `k = 0`. A run that does not end at the newest
  segment returns `Error::CompactionRange`. Retained segments keep their seqs,
  so their torrent paths `s{seq}/c{index}` do not change. Example: segments
  seq `[1, 2, 3]`, where 3 tombstones B and updates A's title. Compacting
  `1..2` (seq 2 only) is rejected: a replacement appended as seq 4 would sit
  above 3 and resurrect B. Compacting `1..3` (seqs 2, 3) yields `[1, 4]`, B's
  tombstone kept because seq 1 still holds B, and answers unchanged.
  Compacting `0..3` yields `[4]` (or `[4, 5, …]` when over the cap) with no
  tombstones.
- A child manifest has `parent = id(parent)`, `sequence > parent.sequence`,
  the same publisher and the same `chunk_size`. A different chunk size starts
  a new lineage (no parent).
- `Manifest::check_successor(parent, parent_id) -> Transition` validates
  those and classifies: `Append` (parent's segments are a prefix of the
  child's) or `Rewrite` (anything else, e.g. compaction). A complete replica
  (server, seeding peer) holds every chunk the child lists after adopting it;
  a sparse reader (browser) adopts the manifest alone and fetches chunks on
  demand, so the full chunk set is never a precondition for querying; correctness of a rewrite is the
  publisher's signature, not a structural proof.
- **Freshness is the caller's job.** The crate does not know the current head.
  A client retains its last adopted manifest and refuses any manifest whose
  `sequence` is not greater (`Manifest::is_newer_than`). A valid signature is
  not proof of freshness.
- `missing_chunks(older)`: the distinct chunk refs of `self` whose root does
  not appear in `older`, in first-occurrence order. Works against any older
  manifest, not only the parent. Reused chunks are not refetched.
- Empty updates produce no new manifest.

## Torrent and browser handoff `[R6]`

- **Torrent layout** (`torrent_layout(&Manifest)`): one file per chunk
  *occurrence*, in manifest order (segments oldest first, chunks in stream
  order), path `s{seq:020}/c{index:010}` (zero-padded so the v2 file tree's
  byte order equals manifest order). Each file is `chunk_size` bytes with
  pieces root = chunk root; the v1 piece list is the chunk SHA-1s in that
  order. Repeated chunks are repeated files. The signed manifest MAY be added
  as the last file, path `~manifest.ixsm` (`~` sorts after `s`). It may span
  several pieces (~3.8 MB of chunk refs at 19 GB / 256 KiB); being last, only
  its final piece may be short, so no pad file is needed. The torrent
  publisher hashes all of its v1 pieces, computes its own v2 pieces root and,
  when it is larger than one piece, supplies its piece layer. Building the `.torrent` and
  binding its infohash to the manifest is `serve-index-torrent`'s job.
- **Sparse reads**: `ChunkSource::chunk(&ChunkId) -> Result<Arc<[u8]>>`.
  A sparse store returns `MissingChunk(id)`; the caller fetches that chunk,
  inserts it and retries the same call. A lookup touches only the chunks it
  needs: the directory chunks, then the block chunks. Stream offsets are
  `u64`; chunk-local offsets are checked conversions.

## Public API (for downstream lanes)

```rust
Record { identifier, infohash: [u8;20], title, size: u64, mediatype, collections: Vec<String> }
Entry::{Live(Record), Tombstone(String)}
ChunkId([u8;32]); ChunkRef { root: ChunkId, sha1: [u8;20] }; chunk_root(&[u8]) -> ChunkId
trait ChunkSink { fn put(&mut self, r: ChunkRef, bytes: Vec<u8>) -> Result<()> }
trait ChunkSource { fn chunk(&self, id: &ChunkId) -> Result<Arc<[u8]>> }
MemStore (sink + source), FsStore (feature "fs"), VerifyingSource<S>
SegmentBuilder::new(BuildConfig { chunk_size, max_entries }, seq, &mut impl ChunkSink)
    .push(Entry) -> Result<()>       // emits completed chunks to the sink
    .finish() -> Result<Option<SegmentDesc>>   // None for zero entries; no desc after any error
build_segments(cfg, first_seq, sorted entries, sink) -> Result<Vec<SegmentDesc>>  // cuts every max_entries
Manifest { publisher, sequence, parent, created_unix, chunk_size, segments: Vec<SegmentDesc> }
Manifest::sign(&SigningKey) -> SignedManifest; SignedManifest::{to_bytes, from_bytes, verify(&VerifyingKey), id}
Manifest::{missing_chunks, check_successor, is_newer_than}; torrent_layout(&Manifest)
Index::open(Manifest, source) -> Index
Index::{get(id), find_by_infohash(&h), get_by_infohash(&h), search_title(q, limit)}
compact(&Index, range: Range<usize>, cfg, first_seq, sink) -> Result<Vec<SegmentDesc>>
    // Error::CompactionRange unless range is non-empty and range.end == segment count;
    // Error::CompactionRange if first_seq <= max seq in the index
tokenize(&str) -> Vec<String>
```

## Measurements

- `scale-129m` — measured (`docs/spikes/scale-129m/finding.md`): one full
  configured segment (4,194,304 synthetic entries, 256 KiB chunks) peaks at
  220.7 MiB heap in the streaming builder; 139 B/record stored on 109 B of
  synthetic payload, ~19.5 GB at 129M when scaled to the spike's real payload.
  Query-side peak and real title-token distribution are not measured yet.
- Sequence high-water mark: the publisher keeps the highest seq it has ever
  issued, even when a full compaction leaves few segments or none;
  `build_segments` and `compact` use checked seq increments and fail on
  exhaustion without returning a replacement list.

## Unverified hypotheses

`ia-btih-scrape` — go (`docs/spikes/ia-btih-scrape/finding.md`, high,
empirically-tested); scale clause corrected to 129M items. `scale-129m` — go
for builder memory and total size (medium: synthetic titles). Neither gates act.
