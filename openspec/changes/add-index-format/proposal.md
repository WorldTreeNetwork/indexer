# add-index-format

> **ACTIVE BUILD**

## Why
Every other lane of `indexer-7kz` (ingest, HTTP/Torznab/tracker serving,
index-as-torrent, client mesh) reads or writes the same index. It must be
immutable and content-addressed so a browser or native mesh peer and a stock
BitTorrent client can fetch any piece from anyone and verify it against one
signed root. The Internet Archive holds ~129M items (spike `ia-btih-scrape`),
so the index is ~8–16 GB and must update by small deltas rather than full
rebuilds. Torznab needs text search, so the format must carry a title index.

## What
- New Rust workspace at the repo root; new crate `crates/index-format`
  (package `index-format`, lib `index_format`) that builds for native and
  `wasm32-unknown-unknown`. Filesystem access is behind the `fs` feature.
- Record: identifier, infohash (v1 btih, 20 bytes), title, size, mediatype,
  collections (steer 2026-12-01).
- Segment: an immutable set of records sorted by identifier, plus an infohash
  index and a title token index, laid out as one byte stream and cut into
  fixed-size chunks. Deltas are newer segments that carry upserts and
  tombstones; readers resolve newest-first. Compaction merges segments.
- Chunk: exactly `chunk_size` bytes (a power of two, 16 KiB–16 MiB, default
  256 KiB), equal to the torrent piece length. Address = BEP 52 SHA-256 merkle
  root of the chunk; the manifest also records its SHA-1 (the v1 piece hash).
- Manifest: chunk size, sequence, parent manifest hash, ordered segment list
  with each segment's chunk refs, Ed25519-signed over a canonical encoding.
  `Manifest::missing_chunks(old)` lists what a holder of the old manifest
  must fetch.
- Capability `index-format` (ADDED).

## Impact
- Capabilities: ADDED `index-format`
- ADRs: will amend ARCHITECTURE.md (ADR in `design.md`: index format)

## User journey & surfaces
No new UI because the outcome is a library crate. It reaches people through
the later lanes' surfaces: `serve-http` and `serve-torznab` answer point and
title lookups from it, `serve-index-torrent` publishes its chunks as a
torrent, `mesh-core` verifies chunks in the browser. The round-trip test
(`cargo test -p index-format`) is the developer surface.

## Out of scope
- Fetching from archive.org (ingest-crawler, `indexer-7kz.6`).
- Building `.torrent` files or a tracker (serve-index-torrent `indexer-7kz.2`,
  serve-tracker `indexer-7kz.4`).
- Network chunk exchange (mesh-core `indexer-7kz.8`).
- Block compression (codec byte reserved; follow-up bead).
- mmap reader (serve-http may add one behind its own feature).
- Ranking, fuzzy or prefix title search.
