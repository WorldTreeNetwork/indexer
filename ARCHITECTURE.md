# Architecture

Why the indexer is shaped the way it is. What is built is in
`openspec/specs/`; this file records the decisions behind it. ADRs are
amended at fold time and prior ADR text is kept.

Goal (campaign `indexer-7kz`): mirror the Internet Archive torrent index,
served from one Rust binary over HTTP, Torznab, a BitTorrent tracker, and
the index published as its own torrent, with clients sharing index
bandwidth over a mesh (browser WebRTC via WASM, native QUIC). Non-goals:
mirroring content, a search UI, accounts or auth, multi-node clustering.

## Components

Rust workspace, `members = ["crates/*"]`, toolchain pinned to 1.95.0 with
`wasm32-unknown-unknown` (`rust-toolchain.toml`).

| Crate | Role | Living spec |
|---|---|---|
| `crates/index-format` | Wasm-safe index format: segments, chunks, signed manifest, sparse lookups, torrent layout. No filesystem, network, threads or randomness in default features. | `openspec/specs/index-format/spec.md` |
| `crates/index-server` | The one server binary (axum 0.8 + tokio). Owns the data directory (`<data>/manifest.ixsm` installed last by atomic rename, `<data>/segments/s{seq:020}.seg` packs, `<data>/.publish.lock` held by every publisher through `store::Publisher`), serves `/manifest`, `/chunks/{root}`, `/v1/items`, `/v1/infohash`, `/healthz`, and hot-swaps manifests. Each protocol plugs in as a `routes()` module merged in `app::router` or a listener spawned in `app::start`. | `openspec/specs/serve-http/spec.md` |
| `crates/index-server` (`torznab`) | `GET /api` Torznab (caps, search and its typed variants), magnets from configured trackers, bounded pack reads per search. | `openspec/specs/serve-torznab/spec.md` |

## ADR-001: index format

Folded 2026-12-02 from `openspec/changes/archive/2026-12-02-add-index-format/design.md`.
Orchestrator DECISION 1 (newest-suffix compaction) is recorded in that
change's `steer.md`.

**Context.** One index is served four ways (HTTP, Torznab, BitTorrent tracker,
index-as-torrent) and shared peer-to-peer by browser (WASM, WebRTC) and native
(QUIC) mesh clients. Spike `ia-btih-scrape`: ~129M IA items, ~121 B per record
raw. Updates arrive as crawls that touch a small fraction of items.

**Decision.**

1. The index is an ordered list of **immutable segments** under one **signed
   manifest**. A segment is entries (records and tombstones) sorted by
   identifier plus two secondary indexes (infohash prefix, title terms) and a
   directory, written as one byte stream.
2. **Segments are bounded**: at most `max_entries` entries (default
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
   `Error::CompactionRange` (DECISION 1).
6. The manifest is **Ed25519-signed** (strict verification) over a canonical
   binary body with a domain-separation prefix. Verifiers pass the trusted
   publisher key; the key in the body must equal it. Every varint is
   shortest-form, so each manifest has exactly one valid byte encoding and
   one id.
7. The core crate has **no filesystem, network, threads or randomness**, so
   it compiles for `wasm32-unknown-unknown`. Reads go through a synchronous
   `ChunkSource` whose miss is a typed, recoverable `MissingChunk(id)`; an
   async fetcher (mesh, HTTP) fetches that one chunk and retries. A
   filesystem store sits behind the `fs` feature.

**Consequences.** Unchanged segments keep their chunk ids across manifests.
A small delta costs at least one chunk. Infohash and title queries visit every
segment (~31 base segments at 129M with the default cap, plus deltas); each
visit is a cached directory plus one or a few chunks. No block compression yet:
the codec byte is reserved (`0 = raw`); a reader rejects an unknown codec,
so adding a codec is an extension that old readers refuse loudly, not a silent
compatibility promise. Space held by superseded base entries is
reclaimed only by full compaction, and a full compaction re-cuts the base
segments, so most chunk ids change and replicas re-fetch most of the index.
Mid-list or leveled compaction is a later change.

**Rejected.** (a) SHA-1-addressed chunks: weak, and v2 clients would not share
hashes. (b) One merkle tree over the whole index: a delta would change every
interior node. (c) Content-defined chunking: does not match a fixed piece
length. (d) serde/postcard: format would hinge on a crate's encoding.
(e) Trusting the embedded key: lets anyone re-sign. (f) One unbounded base
segment with external-sort scratch in the core: needs filesystem or GBs of
RAM in the builder; bounded segments get the same lookups with a few more
directory reads.

## Data directory: one enforced publisher

Folded 2026-12-02 from `add-serve-http` (no ADR; detail in
`openspec/changes/archive/2026-12-02-add-serve-http/design.md`).
Orchestrator DECISION 2: concurrent manifest publication is prevented by an
exclusive lock on `<data>/.publish.lock`, not by a documented single-writer
rule. The only supported writer is `index_server::store::Publisher`; install
refuses a manifest that is not newer and packs that are missing or the wrong
length. Old packs are never garbage-collected yet (follow-up `indexer-4m3`).
Undo: drop the lock in a later change; no data-format impact.

## Torznab search bound

Folded 2026-12-02 from `add-serve-torznab` (no ADR). Orchestrator DECISION 5:
the spec states the narrower guarantee honestly (a per-search pack-read
budget, with residual cache-hit work disclosed) instead of changing
index-format now. A tight bound is follow-up `indexer-pb1`
(`search_title_bounded`); an empty-query latest feed is `indexer-jqr`.
