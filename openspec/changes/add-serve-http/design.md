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
  .publish.lock                 publisher lock (advisory; content unused)
```

- Pack `s{seq}.seg` has length `chunks.len() × chunk_size`; chunk `i` is bytes
  `[i·cs, (i+1)·cs)`. That is exactly the segment byte stream, padding
  included, because `SegmentBuilder` emits every chunk in stream order and
  pads the last one. The name mirrors the torrent path `s{seq:020}/c{index:010}`.
- Why packs and not one file per chunk (`FsStore`): 75,000 mappings exceed
  Linux's default `vm.max_map_count` (65,530), and one mapping per segment is
  ~40 mappings in total. `FsStore` stays a fine build-time store; `import`
  converts it.
- **One publisher at a time (DECISION 2, `steer.md`).** Every write to the
  data directory goes through `store::Publisher`, which holds an exclusive
  OS advisory lock (`File::lock`) on `<data>/.publish.lock` for its whole
  life: from the freshness check through the manifest rename. `import` and
  the public `install_manifest` take it; `PackWriter`s are only created from
  a `Publisher`. The OS releases the lock when the holder exits, so a lock
  file left by a crashed process never blocks the next publisher. The server
  never takes this lock; it only reads.
- **Writers are exclusive and never clobber.** A writer creates
  `segments/.s{seq:020}.seg.tmp` with create-new semantics, so a second writer
  for the same seq fails at once; a tmp left by a crashed writer must be
  removed by the operator (the error names it). Commit publishes by
  `hard_link(tmp, final)` then removes the tmp: a hard link fails if the final
  name exists, so a published pack is never replaced. The manifest is
  installed last, under the publisher lock: it checks freshness (newer than
  the installed manifest, or the same id) and that every listed pack exists
  with exact length, writes a unique create-new temporary
  `.manifest.ixsm.{pid}.{n}.tmp` (removed on any error), fsyncs and renames
  it over `manifest.ixsm`. A reader never sees a partial manifest or one
  whose packs are absent.
- **A published pack is immutable.** Nothing in this crate writes, truncates
  or replaces it. External in-place writes or truncation of a live pack are
  unsupported: a truncation can fault the process (SIGBUS) and a rewrite of a
  chunk already verified is not re-detected. Corruption that is on disk
  before a chunk is first verified is detected and refused (500).
- **Existing packs at import.** For each segment of the candidate manifest:
  a missing pack is written from the source, each chunk verified; an
  existing pack of the wrong length is refused (left untouched, manifest
  unchanged); an existing exact-length pack whose descriptor and chunk size
  are identical in the installed manifest is kept **without rehashing**
  (trust premise: published packs are immutable and were verified when
  written); any other existing exact-length pack (leftover of a failed
  import, another lineage) is hashed chunk by chunk against the candidate
  descriptor and refused on mismatch. Any import error leaves
  the previously installed manifest in place and servable.
- A seq names the same segment for the life of a lineage (publisher
  invariant, index-format design); the server still checks every chunk
  against the manifest before serving it.
- Old packs are not deleted (out of scope). Deleting a mapped file is safe on
  Unix; responses in flight keep their mapping alive.

## Library API (`index_server`)

- `store::Publisher` — the only supported write path:
  `Publisher::open(data) -> Result<Publisher>` (blocks for the lock),
  `Publisher::try_open(data) -> Result<Option<Publisher>>`,
  `publisher.pack_writer(seq) -> Result<PackWriter>`,
  `publisher.install(&SignedManifest, &VerifyingKey) -> Result<()>`,
  `publisher.import(&SignedManifest, &VerifyingKey, &impl ChunkSource) -> Result<ImportReport>`.
- `store::PackWriter` — a `ChunkSink` for one segment from `publisher.pack_writer(seq)`
  (exclusive, fails if a writer or tmp exists), pass `&mut writer` to
  `SegmentBuilder::new`, then `writer.commit(&desc)` (checks seq and the exact
  chunk refs written, fsyncs, publishes without clobbering). Drop without
  commit removes its own tmp file.
- `store::import(data_dir, &SignedManifest, &VerifyingKey, &impl ChunkSource) -> Result<ImportReport>`
  (= `Publisher::open(data)?.import(..)`) —
  verifies the manifest with the trusted key (the trust boundary: descriptors
  come only from a verified manifest), refuses one that is not newer than an
  installed manifest from the same key (re-installing the same id is a
  no-op apart from writing missing packs), handles existing packs as above,
  writes the rest verifying each chunk as it copies, then installs the
  manifest, all under the publisher lock.
- `store::install_manifest(data_dir, &SignedManifest, &VerifyingKey)` —
  `Publisher::open(data)?.install(..)`: freshness, pack presence and length,
  atomic rename, under the lock.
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
  The Index cache retains at most `--lookup-cache-chunks` verified chunks
  (default 256, 64 MiB at 256 KiB). That bounds retained entries, not total
  lookup memory: lookups in flight, and an old snapshot still held by a
  request during a swap, hold further chunk copies. Load-harness owns the
  capacity thresholds. A lookup that hits a corrupt chunk or any decode
  error is 500, never 404. Follow-up
  for index-format, not this change: a way to supply pre-verified chunks.
- **Manifest.** Served from a `Bytes` held by the snapshot (no copy).
- **Snapshot access.** `arc_swap::ArcSwap<Snapshot>`; a request loads it once
  (lock-free) and holds that `Arc` for its whole response, so a swap never
  mixes manifests within one response.

## Manifest swap (DECISION 1)

Reload runs on an interval (`--reload-secs`, default 30, 0 = off), on SIGHUP,
and through `AppState::reload`. **Reloads are serialized**: one mutex is held
from reading `manifest.ixsm` through publishing the new snapshot, and the
freshness check compares against the snapshot actually published at that
moment, so the served sequence never decreases however reloads overlap.

Adoption policy, all checked under that mutex:

1. `manifest.ixsm` parses and verifies with the configured publisher key
   (the key is fixed for the process).
2. Same id as the served manifest → `Unchanged`.
3. `sequence` must be greater than the served one (`is_newer_than`). Skipped
   generations are accepted: polling can miss intermediate manifests, so the
   parent link is not required to be the served manifest and
   `check_successor` is not applied. Signature + strictly greater sequence
   within a pinned chunk size is the trust rule; compaction semantics are the
   publisher's responsibility (index-format design).
4. `chunk_size` must equal the served one. A different chunk size is a new
   lineage and needs a restart.
5. A segment whose seq the served manifest also lists must have an identical
   descriptor (same chunk refs, stream and directory offsets); a conflicting
   descriptor for an existing seq is refused (publisher invariant violated).
6. Packs: a segment equal to a served one reuses that `Arc<Pack>` (mapping
   and verification bytes; reuse identity is seq + chunk size + chunk refs,
   and the mapping length equals `chunks × chunk_size`); any other segment is
   mapped fresh and its file length must equal `chunks × chunk_size`. A
   missing or wrong-length pack refuses the manifest.

On any refusal the current snapshot keeps serving untouched and the reason is
logged and returned (`ReloadOutcome::Refused`). On success a new `Index` is
opened over the new pack set (no I/O at open; directories reload lazily) and
the snapshot pointer is replaced. Responses already in flight keep the old
snapshot and its mappings alive until they finish. Startup requires a valid
manifest and all packs, else the process exits non-zero.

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
  has subcommands `serve`, `import` and `fixture` (a small synthetic signed data directory for demos; prints the publisher key). A lane adds a `#[derive(clap::Args)]`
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
