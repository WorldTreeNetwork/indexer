# Tasks

- [x] Crate `crates/index-server` (lib `index_server`, bin `index-server`); deps axum 0.8, tokio, tower-http (cors), memmap2, bytes, arc-swap, clap, serde_json
- [x] `store`: pack layout, `PackWriter` sink, `import`, `install_manifest`, `Pack` (mmap, per-chunk verify state), `PackSource: ChunkSource`
- [x] `state`: `AppState`, `Snapshot`, `ChunkHandle::verified_bytes` (verify once, zero-copy `Bytes`), `reload` with pack reuse and freshness/completeness refusal
- [x] `http`: `/manifest`, `/chunks/{root}` (single range, 304, 416, immutable, madvise), `/v1/items/{id}`, `/v1/infohash/{hex}`, `/healthz`; lookups on the blocking pool
- [x] `app::router` (CORS, merge point), `start(Config) -> RunningServer` (listener JoinSet, shutdown), SIGHUP + interval reload
- [x] CLI: `serve`, `import`
- [x] `testing::Fixture`: small signed data dir (base + optional delta) built with `index_format`
- [x] Integration test over real HTTP on an ephemeral port covering every spec scenario
- [x] Store tests: writer exclusivity and no-clobber commit, import refusing a mismatched leftover pack while the prior manifest stays installed, concurrent imports under the publisher lock, unchanged pack missing (rewritten) or truncated (refused)
- [x] Reload tests: overlapping reloads monotonic, skipped generation adopted, changed chunk size and conflicting descriptor refused, body held across a swap, repeated roots and `chunk_at`, lookup corruption is 500
- [x] `cargo test -p index-server`, `cargo clippy -p index-server -- -D warnings` green

## Advise round 1 amendments (amended in design.md and the spec delta)

- [x] R1: Pin serialized or compare-and-swap reload publication and add a deterministic concurrent-reload scenario proving sequence monotonicity and preservation of the current snapshot on refusal (reviews/2026-12-01-advise.md).
- [x] R2: Bind pack reuse/verification to chunk size and exact candidate length; define same-seq descriptor collision and skipped-generation policies; add changed-size, conflicting-descriptor and skipped-generation scenarios (reviews/2026-12-01-advise.md).
- [x] R3: Pin writer exclusivity/collision handling and published-pack no-clobber behavior; define invalid existing-pack refusal, align corruption testing with immutable mmap ownership, and test failed import preserves the prior manifest (reviews/2026-12-01-advise.md).

## Advise round 2 amendments (amended per steer.md DECISION 2; accepted round 3)

- [x] R2-A: Specify cross-process manifest publication ownership covering import freshness through publication, exclusive manifest temporary ownership/cleanup, and install_manifest participation or preconditions; test concurrent imports with disjoint or existing packs cannot expose partial manifests or overwrite a newer successful publication (reviews/2026-12-01-advise-r2.md).
- [x] R2-B: Validate existence and exact length before reusing matching-descriptor packs during import; create missing packs through verified writes and refuse existing wrong-length packs without changing the manifest; clarify the content-rehash trust exception in design/spec and test missing and wrong-length unchanged packs offline (reviews/2026-12-01-advise-r2.md).
