# Tasks

- [x] Spike `ia-btih-scrape` (go; `docs/spikes/ia-btih-scrape/finding.md`)
- [ ] Cargo workspace at repo root; crate `crates/index-format`
- [ ] Record model and binary encoding
- [ ] Chunking: fixed-size chunks, BEP 52 merkle root, SHA-1 piece hash
- [ ] Segment writer and reader: record blocks, infohash index, title index, directory
- [ ] Manifest: canonical encoding, Ed25519 sign/verify, parent hash, `missing_chunks`
- [ ] Deltas: tombstones, newest-first resolution, compaction
- [ ] Chunk stores: in-memory (core), filesystem (`fs` feature)
- [ ] Round-trip test: build from sample records, verify every chunk against the signed manifest, point (identifier, infohash) and title lookups, delta + compaction
- [ ] BEP 52 merkle root checked against an independent vector
- [ ] `cargo build -p index-format --target wasm32-unknown-unknown` passes
- [ ] Architecture review accept from an other-family reader
