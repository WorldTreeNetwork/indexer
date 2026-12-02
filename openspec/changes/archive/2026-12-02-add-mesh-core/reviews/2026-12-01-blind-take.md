1. Pin chunk acceptance to the landed manifest's length, BEP 52 root and SHA-1; never announce unverified bytes.
2. Pin request/session identity and duplicate handling so delayed replies cannot contaminate a new attempt or receive credit twice.
3. Refuse implicit reliable ordering: handshake, availability, cancellation and manifest exchange need loss/reorder semantics too.
4. Pin full encoded-message bounds and transport framing before allocation, including a bootstrap limit before negotiation.
5. Pin segment digest identity and paged have-map merge rules so sparse peers and shared segments survive version changes.
6. Pin retry eligibility and an urgent fallback deadline that a silent or lying advertiser cannot postpone forever.
7. Pin corruption attribution to one session and distinguish corrupt data, stale replies and ordinary loss before banning.
8. Refuse unbounded peer-induced state: requests, fragment metadata, manifest buffers, queues and outbound events need explicit budgets.
9. Pin deterministic time/entropy, overflow behavior and synchronous sparse-store integration that WASM transport can implement.
10. Tradeoff: bounded whole-chunk verification is simpler than proofs per fragment, but memory and upload fairness must cover the maximum supported chunk size.
