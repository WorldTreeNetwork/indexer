# Tasks

- [x] Spike `ia-btih-scrape` (go; `docs/spikes/ia-btih-scrape/finding.md`)
- [x] Cargo workspace at repo root; crate `crates/index-format`
- [x] Record model and binary encoding
- [x] Chunking: fixed-size chunks, BEP 52 merkle root, SHA-1 piece hash
- [x] Segment writer and reader: record blocks, infohash index, title index, directory
- [x] Manifest: canonical encoding, Ed25519 sign/verify, parent hash, `missing_chunks`
- [x] Deltas: tombstones, newest-first resolution, compaction
- [x] Chunk stores: in-memory (core), filesystem (`fs` feature)
- [x] Round-trip test: build from sample records, verify every chunk against the signed manifest, point (identifier, infohash) and title lookups, delta + compaction
- [x] BEP 52 merkle root checked against an independent vector
- [x] Golden multi-chunk fixture (16 KiB chunks: padding, oversized term, tombstone, directory across a boundary), offsets recovered independently, chunk ids pinned
- [x] Malformed-input tests: overlong/overflow varints, non-canonical envelope, trailing bytes, bad chunk size, bad chunk count, unknown codec, wrong-length chunk, wrong key, altered body
- [x] Lookup-semantics tests: changed hash/title, delete+reinsert, duplicate infohash, equal prefix across blocks, shadowed first result with limit, long/multibyte/empty queries, compaction equivalence
- [x] Builder streaming tests: chunk emitted before `finish`; sink failure leaves no descriptor
- [x] Compaction-range tests: mid-list run rejected, suffix run keeps tombstones and answers, full compaction drops tombstones (seqs [1,2,3] example)
- [x] `rust-toolchain.toml` pin; golden test asserts `char::UNICODE_VERSION`
- [x] Lineage tests: `check_successor` (append, rewrite, wrong parent, sequence, chunk size, publisher), `missing_chunks` dedup and reuse
- [x] Sparse-source test: fetch-on-miss retry, error propagation, fetched-chunk count
- [x] `torrent_layout` with order and v1 hash test
- [x] Scale fixture `examples/scale.rs` (counting allocator); record peak memory and bytes/record in `docs/spikes/scale-129m/finding.md`
- [x] `cargo build -p index-format --target wasm32-unknown-unknown` passes
- [x] Architecture review accept from an other-family reader

## Owed amendments — advise 2026-12-01

- [x] R1: Amend builder/compaction APIs for streaming output and bounded sorting; bound directory/posting query memory, correct lookup/capacity claims, and define scale validation (reviews/2026-12-01-advise.md).
- [x] R2: Pin canonical envelope/body varints, strict signature verification, parser/resource bounds, descriptor and chunk-length validation, codec rejection and malformed-input cases.
- [x] R3: Specify secondary-candidate shadow checks before limits, duplicate-infohash and equal-prefix range behavior, tombstone ordinals, query ordering/normalization and long/empty-token cases; add delta/compaction scenarios.
- [x] R4: Pin determinism scope and block formation, duplicate identifiers, record counts, physical stream offsets/padding and oversized-entry behavior; add a multi-chunk golden fixture task.
- [x] R5: Specify lineage/sequence/adoption responsibilities and unique missing-chunk set semantics for reuse, duplicates, compaction, non-parent inputs and chunk-size changes; reconcile the delta-fetch scenario.
- [x] R6: Pin torrent occurrence/file ordering and metadata alignment handoff, plus sparse browser missing-chunk/error/retry and wide-offset contracts; add hybrid and sparse-source validation tasks.

## Owed amendments — advise round 2, 2026-12-01

- [x] R2-A: Make the public SegmentBuilder sink available during incremental construction, reconcile build/compaction streaming and failure semantics, and add before-finish emission and sink-error tests (reviews/2026-12-01-advise-r2.md).
- [x] R2-B: Reconcile contiguous-run compaction with strictly ascending, non-reused segment sequences; pin placement, sequence allocation/renumbering or restricted ranges, historical-validation ownership and torrent-path implications; add consecutive-sequence partial-compaction coverage with newer overlapping updates/deletions (reviews/2026-12-01-advise-r2.md).
