# Tasks

- [ ] Crate `crates/index-server` (lib `index_server`, bin `index-server`); deps axum 0.8, tokio, tower-http (cors), memmap2, bytes, arc-swap, clap, serde_json
- [ ] `store`: pack layout, `PackWriter` sink, `import`, `install_manifest`, `Pack` (mmap, per-chunk verify state), `PackSource: ChunkSource`
- [ ] `state`: `AppState`, `Snapshot`, `ChunkHandle::verified_bytes` (verify once, zero-copy `Bytes`), `reload` with pack reuse and freshness/completeness refusal
- [ ] `http`: `/manifest`, `/chunks/{root}` (single range, 304, 416, immutable, madvise), `/v1/items/{id}`, `/v1/infohash/{hex}`, `/healthz`; lookups on the blocking pool
- [ ] `app::router` (CORS, merge point), `start(Config) -> RunningServer` (listener JoinSet, shutdown), SIGHUP + interval reload
- [ ] CLI: `serve`, `import`
- [ ] `testing::Fixture`: small signed data dir (base + optional delta) built with `index_format`
- [ ] Integration test over real HTTP on an ephemeral port covering every spec scenario
- [ ] `cargo test -p index-server`, `cargo clippy -p index-server -- -D warnings` green
