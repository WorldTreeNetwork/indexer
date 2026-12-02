# Design: add-serve-http

## Context
One binary serves the index four ways. This change lands the binary and its
HTTP surface; three protocol lanes and mesh signalling plug in later. Scale
(FACT 4): 129M records, ~19.5 GB, ~75,000 chunks of 256 KiB in ~31 base
segments plus deltas. Load-harness will set a requests/second and p99 bar.

## Data directory (written by ingest / `import`, read by the server)

```
<data>/
  manifest.ixsm                 current signed manifest (SignedManifest bytes)
  segments/
    s{seq:020}.seg              pack: the segment's chunks back to back
    .*.tmp                      in-progress writes (ignored)
```

- Pack `s{seq}.seg` has length `chunks.len() × chunk_size`; chunk `i` is bytes
  `[i·cs, (i+1)·cs)`. That is exactly the segment byte stream, padding
  included, because `SegmentBuilder` emits every chunk in stream order and
  pads the last one. The name mirrors the torrent path `s{seq:020}/c{index:010}`.
- Why packs and not one file per chunk (`FsStore`): 75,000 mappings exceed
  Linux's default `vm.max_map_count` (65,530), and one mapping per segment is
  ~40 mappings in total. `FsStore` stays a fine build-time store; `import`
  converts it.
- Writers create `segments/.s{seq}.seg.tmp`, fsync, rename. The manifest is
  installed last, by writing `.manifest.ixsm.tmp` and renaming over
  `manifest.ixsm`, so a reader never sees a manifest whose packs are absent.
- A pack is immutable once renamed. A seq names the same segment for the
  life of a lineage (publisher invariant, index-format design); the server
  still checks every chunk against the manifest before serving it.
- Old packs are not deleted (out of scope). Deleting a mapped file is safe on
  Unix; responses in flight keep their mapping alive.

## Library API (`index_server`)

- `store::PackWriter` — a `ChunkSink` for one segment: `PackWriter::create(data_dir, seq)`,
  pass `&mut writer` to `SegmentBuilder::new`, then `writer.commit(&desc)`
  (checks chunk count and seq, fsyncs, renames). Drop without commit removes
  the tmp file.
- `store::import(data_dir, &SignedManifest, &impl ChunkSource) -> Result<ImportReport>` —
  writes every pack the manifest lists that is not already present with the
  right length, verifying each chunk as it copies, then installs the manifest.
- `store::install_manifest(data_dir, &SignedManifest)` — the atomic rename alone.
- `AppState` — cheap `Clone`; `state.current() -> Arc<Snapshot>`;
  `state.reload() -> Result<ReloadOutcome>` (`Adopted{sequence}`, `Unchanged`, `Refused(reason)`).
- `Snapshot` — one adopted manifest: `signed()`, `manifest()`, `id()`,
  `index() -> &Index<PackSource>`, `chunk(&ChunkId) -> Option<ChunkHandle>`,
  `chunk_at(seq, index) -> Option<ChunkHandle>`, `pack(seq) -> Option<Arc<Pack>>`.
- `ChunkHandle::verified_bytes(&self) -> Result<Bytes>` — blocking; verifies on
  first use, then returns a zero-copy `Bytes` over the mmap.
- `Config`, `start(Config) -> RunningServer` (`http_addr()`, `state()`,
  `shutdown().await`).

## Hot path

- **Chunk bodies.** `Bytes::from_owner` over an `Arc<Mmap>` slice; hyper
  writes the slice straight from the mapping. No allocation of chunk bodies,
  no copy in user space. A `Range` response is a sub-slice of the same `Bytes`.
- **Verification: once per chunk position per process.** Each pack keeps one
  atomic state byte per chunk (unknown / ok / bad). The first request for a
  chunk verifies length, BEP 52 root and SHA-1 on the blocking pool and
  records the result; later requests hash nothing. Two racing first requests
  may both hash; both record the same result. A bad chunk is 500 and is never
  served. Verifying all 19.5 GB at startup would delay serving by tens of
  seconds per core; lazy verification spreads that cost and keeps startup in
  O(manifest).
- **Page faults.** The first request for a chunk touches every page of it
  during verification on the blocking pool, not on the runtime. After that,
  pages may be evicted under memory pressure; each chunk response first calls
  `madvise(MADV_WILLNEED)` on its range (asynchronous readahead, does not
  block) so the kernel copy in `write` mostly finds resident pages. A residual
  fault on a runtime thread is the price of zero copy; the alternative (read
  into a buffer on the blocking pool) allocates per request.
- **Point lookups.** `Index::get` / `find_by_infohash` run on the blocking
  pool (`spawn_blocking`): they decode, may fault, and on a cache miss the
  `index-format` `Index` copies the chunk out of the mmap into an `Arc<[u8]>`
  and re-hashes it (`VerifyingSource` is not optional in the landed API).
  The Index cache holds `--lookup-cache-chunks` verified chunks (default 256,
  64 MiB at 256 KiB). This is the one place a lookup allocates a chunk-sized
  buffer; it is bounded by the cache, not per request on a hit. Follow-up
  for index-format, not this change: a way to supply pre-verified chunks.
- **Manifest.** Served from a `Bytes` held by the snapshot (no copy).
- **Snapshot access.** `arc_swap::ArcSwap<Snapshot>`; a request loads it once
  (lock-free) and holds that `Arc` for its whole response, so a swap never
  mixes manifests within one response.

## Manifest swap (DECISION 1)

Reload runs on an interval (`--reload-secs`, default 30, 0 = off) and on
SIGHUP. It reads `manifest.ixsm`; if its id equals the current id, nothing
happens. Otherwise it verifies the signature with the trusted key, refuses a
manifest whose `sequence` is not greater (`is_newer_than`), and opens packs:
a segment whose `(seq, chunks)` equals one in the current snapshot reuses that
`Arc<Pack>` (mapping and verification bytes); others are mapped fresh and
their lengths checked. Any missing or short pack refuses the manifest and the
old one keeps serving. A new `Index` is opened over the new pack set (no I/O
at open; directories reload lazily). Startup requires a valid manifest and
all packs, else the process exits non-zero.

## HTTP routes

All routes allow CORS from any origin for GET, HEAD and OPTIONS (preflight),
allow request headers `Range`, `If-None-Match`, `If-Range`, and expose
`Content-Length`, `Content-Range`, `Accept-Ranges`, `ETag`. No route mutates.

| Route | 200 body | Headers / notes |
|---|---|---|
| `GET/HEAD /manifest` | signed manifest bytes, `application/octet-stream` | `ETag: "<manifest id hex>"`, `Cache-Control: no-cache`, `X-Manifest-Sequence: <n>`; `If-None-Match` match → 304 |
| `GET/HEAD /chunks/{root}` | chunk bytes, `application/octet-stream` | `{root}` = 64 lowercase/uppercase hex; `ETag: "<root hex>"`, `Cache-Control: public, max-age=31536000, immutable`, `Accept-Ranges: bytes`; `Range: bytes=a-b` / `a-` / `-n` → 206 + `Content-Range`; unsatisfiable → 416 + `Content-Range: bytes */<len>`; multiple ranges or malformed → full 200; `If-Range` not equal to the ETag → full 200; `If-None-Match` match → 304; unknown root → 404; bad hex → 400; corrupt → 500 |
| `GET/HEAD /v1/items/{identifier}` | `Record` JSON | identifier is the URL path segment, percent-decoded; absent or tombstoned → 404 |
| `GET/HEAD /v1/infohash/{hex40}` | `[Record, …]` JSON, ascending identifier | none visible → 404; bad hex → 400 |
| `GET /healthz` | `{"status":"ok","sequence":n,"manifest":"<id hex>","segments":k,"chunks":c}` | always 200 while serving |

`Record` JSON: `{"identifier":s,"infohash":"<40 lowercase hex>","title":s,"size":n,"mediatype":s,"collections":[s,…]}`.
Error JSON: `{"error":"<message>"}` with the status above. Lookup responses
carry `Cache-Control: no-cache` and `X-Manifest-Sequence`.

## Plug-in points for later lanes

- **Routes:** each protocol is a module with `pub fn routes() -> Router<AppState>`;
  `app::router(state)` merges them (`.merge(http::routes())`, one line per
  protocol), adds CORS and tracing, and applies `with_state`. A lane adds its
  module and one `.merge` line.
- **Other listeners** (UDP tracker, BT peer wire, QUIC): `start()` builds a
  `tokio::task::JoinSet` and a shutdown `watch` channel; a lane adds
  `fn spawn(cfg: &Config, state: AppState, shutdown: watch::Receiver<bool>, set: &mut JoinSet<anyhow::Result<()>>)`
  and one call in `start()`. A listener that binds port 0 reports its bound
  address through `RunningServer`.
- **Config/CLI:** `Config` is a plain struct; the CLI (`cli.rs`, clap derive)
  has subcommands `serve` and `import`. A lane adds a `#[derive(clap::Args)]`
  struct flattened into `ServeArgs` and a matching field in `Config` with a
  default, so tests that build `Config::new(data_dir, key)` keep compiling.
- **Tests:** `start(Config { http_addr: "127.0.0.1:0".parse()?, ..Config::new(dir, key) }).await?`
  then `server.http_addr()`; `index_server::testing::Fixture` builds a small
  signed data directory with `index_format`.

## Risks
- `vm.max_map_count` — avoided by packs.
- Residual page faults on runtime threads under memory pressure — stated above.
- Lookup cache thrash at scale: the landed `Index` cache clears when full;
  load-harness will measure; cache size is a flag.
