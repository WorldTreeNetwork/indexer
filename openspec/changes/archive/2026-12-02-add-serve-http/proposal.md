# add-serve-http

> **ACTIVE BUILD**

## Why
The index exists only as a library (`index-format`, landed fecf61f). Nothing
serves it yet. Five later lanes (serve-index-torrent, serve-torznab,
serve-tracker, load-harness, mesh-transport) attach to one server binary, and
browsers fetch chunks from it over HTTP as the seed of last resort. At full
scale the index is ~19.5 GB in ~75,000 chunks of 256 KiB (FACT 4), so the
server cannot hold it in RAM and must not copy chunk bodies per request.

## What
- New crate `crates/index-server` (package `index-server`, lib `index_server`,
  binary `index-server`), Tokio + axum.
- A data directory layout that ingest writes and the server reads:
  `manifest.ixsm` (the current signed manifest) and one pack file per segment,
  `segments/s{seq:020}.seg`, holding the segment's chunks back to back. Each
  pack is memory-mapped once.
- HTTP routes: the signed manifest; chunks by BEP 52 root with single-range
  `Range` support, immutable caching headers and CORS; point lookups by
  identifier and by infohash returning JSON; a health route.
- Chunk bodies are `Bytes` slices of the mmap: no per-request copy. Each chunk
  is verified against the manifest once per process and then served without
  hashing.
- Manifest hot swap: the server re-reads `manifest.ixsm` on an interval and
  on SIGHUP, adopts only a newer, validly signed manifest whose packs are all
  present, and reuses the mappings and verification state of unchanged
  segments.
- `import`: a library function and subcommand that writes packs for a signed
  manifest from any `ChunkSource` (for example an `FsStore` that ingest built
  into) and installs the manifest atomically.
- Plug-in points for later protocol lanes: shared `AppState`, one router
  assembly function, one listener spawn list, flattened CLI args.
- Capability `serve-http` (ADDED).

## Impact
- Capabilities: ADDED `serve-http`
- ADRs: none (design.md records the layout and hot-path choices)

## User journey & surfaces
No new UI because the outcome is an HTTP API and a server binary. An operator
runs `index-server serve --data <dir> --publisher-key <hex>`; a browser mesh
client or `curl` fetches `/manifest`, `/chunks/<root>` and `/v1/items/<id>`.
Working: 200 with bytes or JSON. Empty: an identifier or infohash with no
visible record is 404 with a JSON error. Failed: no valid manifest at startup
exits non-zero with the reason; a corrupt chunk is 500 and is never served.
Off: the server is not running; clients fall back to mesh peers.

## Out of scope
- Torznab, tracker, index-as-torrent and mesh signalling routes (indexer-7kz.3,
  .4, .2, .9); this change only provides their plug-in points.
- Title search over HTTP (Torznab's job, indexer-7kz.3).
- Crawling archive.org (indexer-7kz.6).
- Load thresholds (indexer-7kz.5 states them).
- TLS, auth, rate limiting (non-goals: accounts/auth; TLS terminates at a proxy).
- Garbage collection of pack files no longer referenced by the manifest.
- Multi-range (`multipart/byteranges`) responses.

## Preparation note (2026-12-01)
- Upstream: indexer-7kz.1 index-format landed fecf61f (closed; 31 tests;
  advise accept r3). API read from `crates/index-format/src/{lib,chunk,index,manifest,segment,torrent,fs}.rs`.
- Anchors: `Index<S: ChunkSource>` wraps its source in `VerifyingSource`
  (hash on every uncached read) with a clear-when-full cache
  (`with_cache_capacity`); `SegmentBuilder` emits every chunk, duplicates
  included, to its sink in stream order (`segment.rs` StreamWriter); chunk i
  of a segment is stream bytes `[i·cs, (i+1)·cs)`.
- Outcome: new node, contract written against the landed API; no
  index-format change needed.
- Authority: ORCHESTRATE grant on indexer-7kz (run this whole intention,
  delegated activation of dependency-ready nodes after preparation). This
  node is dependency-ready (indexer-7kz.1 closed), so ACTIVE BUILD.
