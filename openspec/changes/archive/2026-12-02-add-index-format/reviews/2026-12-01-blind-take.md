# Independent blind take — astra-arch-review

Written before opening design.md or tasks.md.

1. Pin exact segment bytes, offsets, padding and deterministic ordering so independent native and browser implementations agree.
2. Pin each chunk as an exact piece-length file for BEP 52 roots, and define the v1 file ordering and padding that make its SHA-1 a torrent piece hash.
3. Refuse an unsigned or self-trusting root: bind canonical manifest bytes, domain, publisher identity and parent identity to the trusted Ed25519 key.
4. Pin version, length, overflow and allocation limits for every untrusted parser and verify bytes before exposing records.
5. Pin identifier-based newest-wins resolution for identifier, infohash and title candidates, including stale postings and tombstones.
6. Define duplicate infohash behavior, empty title queries, normalization and stable result ordering before downstream APIs depend on them.
7. Demand bounded-memory build and query paths at 129M items, including directories, secondary indexes and common-term postings.
8. Pin delta lineage and compaction semantics so fetch reuse and deletion visibility survive changing segment lists.
9. Require the default reader and verifier to operate on wasm without filesystem assumptions or whole-index addressability.
10. Accept uncompressed immutable chunks as a simplicity tradeoff only with explicit storage/index overhead and future version boundaries.
