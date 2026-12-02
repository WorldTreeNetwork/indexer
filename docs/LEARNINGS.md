# Learnings

Hard-won facts, one dated line each. Newest at the bottom.

- 2026-12-02 The Internet Archive holds 129,357,278 items, about 15.6 GB of records and about 19 GB of index (estimate), not "low GB": nothing may assume the index fits in RAM or that a browser holds all of it, so a browser is always a sparse peer (indexer-7kz FACT 4, `docs/spikes/ia-btih-scrape/finding.md`).
- 2026-12-02 Measured: a full 4,194,304-entry segment build peaks at about 221 MiB heap and stores 139 B per record, so the default segment cap bounds builder memory well below the full index (indexer-7kz FACT 8, `docs/spikes/scale-129m/finding.md`).
- 2026-12-02 Point lookups re-hash and copy a 256 KiB chunk on every `Index` cache miss, and the cache empties entirely when full; the load sweep measured infohash lookup CPU-bound at 960/s and item lookup at 3200/s on 8 cores, while whole-chunk serving (verified once, then zero-copy) held 10240/s (indexer-7kz FACT 15 and FACT 32, follow-up `indexer-z7x`).
- 2026-12-02 Every manifest adoption (startup and each reload) builds a new `Index` and probes every segment, which the serve-http spec does not mention; reload took 52 ms under light load and 1058 ms under heavy load (indexer-7kz FACT 18 and FACT 32, `crates/index-server/src/state.rs` `Snapshot::open`).
- 2026-12-02 Torznab output was validated only by shape (RSS 2.0, the Torznab 1.3 draft, and a pinned Prowlarr parser); no real Torznab client was executed against it, and Torznab errors are HTTP 200 with an XML error body (indexer-7kz FACT 17).
- 2026-12-02 Three advise rounds on mesh-core each found a new defect in loss, duplication and reorder tolerance (handshake termination, availability convergence, replay); requiring reliable ordered whole-message sessions, which both WebRTC's default channel and one QUIC stream already give, deleted that machinery (indexer-7kz DECISION 3 tripwire, DECISION 4).
- 2026-12-02 Single-message availability snapshots cap a segment at 130,776 chunks; publishers must keep segments under that, which the default 4M-entry cap does by a wide margin (indexer-7kz DECISION 6, FACT 21).
- 2026-12-02 wasm tests run with wasm-bindgen-test-runner 0.2.130 under Node, so the `wasm-bindgen` entry in Cargo.lock must stay at 0.2.130 to match the installed runner; do not bump it (indexer-7kz FACT 11).
