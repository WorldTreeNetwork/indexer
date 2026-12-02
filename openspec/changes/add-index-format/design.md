# Design: add-index-format

## ADR: index format (proposed ADR-001, folds into ARCHITECTURE.md)

**Context.** One index is served four ways (HTTP, Torznab, BitTorrent tracker,
index-as-torrent) and shared peer-to-peer by browser (WASM, WebRTC) and native
(QUIC) mesh clients. Spike `ia-btih-scrape`: ~129M IA items, ~121 B per record
raw, so ~16 GB of records plus indexes. Updates arrive as daily-ish crawls that
touch a small fraction of items.

**Decision.**

1. The index is a list of **immutable segments** under one **signed
   manifest**. A segment is records sorted by identifier plus two secondary
   indexes (infohash, title terms) and a directory, written as one byte stream.
2. The stream is cut into **chunks of exactly `chunk_size` bytes** (zero
   padded). `chunk_size` is a power of two between 16 KiB and 16 MiB, default
   256 KiB, and is the **piece length** of any torrent built from the index.
3. A chunk is addressed by its **BEP 52 pieces root**: SHA-256 merkle tree
   over 16 KiB blocks, leaf layer padded with zero hashes to a power of two.
   Because each chunk is no longer than a piece, a BitTorrent v2 torrent that
   carries one chunk per file verifies every file against exactly this root.
   The manifest also records SHA-1 of the chunk, which is the v1 piece hash
   when chunks are concatenated in manifest order (every chunk is a whole
   piece, so no pad files are needed). Mesh peers, v2 clients and v1/hybrid
   clients verify the same bytes against hashes the manifest signs.
4. **Deltas** are new segments appended to the manifest. A delta carries
   upserts (full records) and tombstones (identifier only). Readers resolve
   newest segment first; a record in an older segment is shadowed when any
   newer segment holds its identifier. **Compaction** merges segments into one
   and drops tombstones. A new manifest names its parent by hash; a client
   holding the parent fetches `missing_chunks(parent)` only, which content
   addressing makes exact.
5. The manifest is **Ed25519-signed** over a canonical binary body with a
   domain-separation prefix. Verifiers pass the trusted publisher key; the key
   embedded in the body must equal it.
6. The core crate has **no filesystem, network, threads or randomness** so
   it compiles for `wasm32-unknown-unknown`. A filesystem chunk store sits
   behind the `fs` feature. Reads go through a synchronous `ChunkSource`
   trait; async fetchers (mesh, HTTP) fill a store, then read.

**Consequences.** Chunks are reusable across manifests (unchanged segments keep
their chunk ids). Small deltas cost at least one chunk per segment (256 KiB
default). Lookups cost one directory read (cached per segment) plus one or two
chunk reads. The 8-byte infohash prefix keeps the infohash index at 12 B per
record (~1.5 GB at 129M). No block compression yet: the codec byte is reserved
(`0 = raw`), so compression lands without a format break.

**Rejected.** (a) SHA-1-addressed chunks: weak, and v2 clients would not share
hashes. (b) One merkle tree over the whole index: a delta would change every
interior node. (c) Variable-size chunks (content-defined chunking): does not
match a fixed torrent piece length. (d) serde/postcard: format would hinge on
a crate's encoding; the hand-written encoding below is small and canonical.
(e) Ed25519 key in the manifest trusted as-is: lets anyone re-sign.

## Byte formats

All integers are unsigned LEB128 varints (`v`) unless a width is given;
strings are `v len` + UTF-8 bytes; `h32` is 32 raw bytes, `h20` 20 bytes.

### Record (inside a record block)

```
kind u8              0 = live, 1 = tombstone
identifier str
-- live only --
infohash h20
title str
size v
mediatype str
ncollections v, collection str ×n
```

### Segment stream

```
[record blocks][infohash blocks][term blocks][directory]
```

Every block starts with `codec u8` (0 = raw) and `v count`. A block that fits
in one chunk never straddles a chunk boundary: the writer starts a fresh chunk
(zero padding the rest of the current one) when it would. A block larger than
a chunk starts on a chunk boundary and spans chunks.

- Record block: `count` records, sorted by identifier. Ordinal = position in
  the segment (u32 range).
- Infohash block: `count` entries `prefix [u8;8] (infohash bytes 0..8) ·
  ordinal u32 LE`, sorted by (prefix, ordinal). A prefix hit is confirmed by
  reading the record.
- Term block: `count` entries `term str · v npostings · ordinal deltas v×n`
  (first delta from 0), sorted by term. Terms: title lowercased, split on
  non-alphanumeric chars, deduplicated per record, at most 64 bytes, empty
  skipped.
- Directory (`"IXSD"`, version u8 = 1): `v record_count`; record fences
  `v n` × (`first identifier str · v first_ordinal · v offset · v len`);
  infohash fences `v n` × (`first prefix [u8;8] · v offset · v len`); term
  fences `v n` × (`first term str · v offset · v len`). Offsets are into the
  logical stream.

### Manifest

```
body:
  "IXMF" · version u8 = 1
  publisher h32 (Ed25519 public key)
  sequence v
  parent u8 (0|1) [· h32 = SHA-256 of the parent signed-manifest bytes]
  created_unix v
  chunk_size v
  v nsegments, each:
    v seq · v record_count · v stream_len · v dir_offset · v dir_len
    v nchunks × (root h32 · sha1 h20)
signed file:
  "IXSM" · v body_len · body · signature [u8;64]
signature = Ed25519(sk, "index-format/manifest/v1\0" || body)
manifest id = SHA-256(signed file bytes)
```

Segments are listed oldest first. Decoding rejects trailing bytes, bad magic,
unknown version, non-power-of-two `chunk_size`, and chunk counts that do not
cover `stream_len`.

## Public API (for downstream lanes)

```rust
Record { identifier, infohash: [u8;20], title, size: u64, mediatype, collections: Vec<String> }
Entry::{Live(Record), Tombstone(String)}
ChunkId([u8;32]); chunk_root(&[u8]) -> ChunkId; ChunkRef { root, sha1 }
SegmentBuilder::new(chunk_size).build(entries) -> BuiltSegment { desc: SegmentDesc, chunks: Vec<(ChunkRef, Vec<u8>)> }
Manifest { publisher, sequence, parent, created_unix, chunk_size, segments }
Manifest::sign(&SigningKey) -> SignedManifest; SignedManifest::{to_bytes, from_bytes, verify(&VerifyingKey) -> Manifest, id}
Manifest::missing_chunks(&self, older: &Manifest) -> Vec<ChunkRef>
trait ChunkSource { fn chunk(&self, id: &ChunkId) -> Result<Cow<[u8]>> }
MemStore, FsStore (feature "fs"); VerifyingSource<S> wraps any source and checks roots
Index::open(&Manifest, source) -> Index; get(identifier), get_by_infohash(&[u8;20]), search_title(query, limit)
compact(&Index, chunk_size) -> BuiltSegment
```

## Unverified hypotheses

None open. `ia-btih-scrape` — go (`docs/spikes/ia-btih-scrape/finding.md`,
confidence high, empirically-tested). Its scale clause was corrected: 129M
items, ~16 GB raw records, not tens of millions / low GB.
