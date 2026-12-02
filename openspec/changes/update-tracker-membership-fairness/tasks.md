# Tasks

- [x] Advise R1: qualify the fairness scenario and HTTP/UDP test with independent membership buckets, available global/announce budget, and a free permit after flood lookups finish. Add held-permit refusal/no-token-spend and release/admission coverage. See reviews/2026-12-02-advise.md.
- [x] Advise R2: make lifetime source retention and loss of isolation for overflow sources explicit in the spec and limitations, including shared HTTP-proxy budgets; test overflow starvation/sharing across refill windows while remembered sources remain independent, or specify and test a bounded reset-resistant replacement policy. See reviews/2026-12-02-advise.md.

- [x] Per-source membership bucket in front of the global one. Key is the socket address (IPv4-mapped folded to IPv4). IPv6 is the /64. `X-Forwarded-For` and the UDP IP field do not select it.
- [x] Take a per-source token, a global token, and an in-flight permit together, or take none. An empty source bucket does not spend a global token.
- [x] Defaults: `membership_per_sec` 256, `membership_per_source_per_sec` 32, `membership_source_cap` 4096. Fields on `TrackerConfig`. Per-source clamps down to the global rate. Map length never exceeds the cap; further sources share one overflow bucket. The per-source burst stays 32 because the load harness warms 32 cold infohashes from one socket inside one refill window.
- [x] HTTP test and UDP test: two sockets with distinct membership keys and separate buckets; the flood's lookups have finished; global and announce budgets still have tokens; the second socket's first mirrored announce is not `retry later`. Shared /64, overflow, and one proxy socket are outside that promise.
- [x] Unit test: while one source holds every in-flight permit, another source is `retry later` and neither its bucket nor the global bucket loses a token; after the permit returns, that announce is admitted.
- [x] Unit tests: two IPv6 addresses in one /64 share a bucket and a different /64 does not; the map stops at the cap; entry payload stays inside the stated byte ceiling. Overflow: one overflow source empties the shared bucket, a refill window passes, it empties it again, the other overflow source is refused both times, and a remembered source is admitted in both windows.
- [x] `cargo test -p index-server` and `cargo clippy -p index-server --all-targets -- -D warnings`.
- [x] `cargo build -p index-server -p index-load --release`, then `index-load` default profile into a scratch directory. Every bar in `docs/load/thresholds.md` holds. That file is not edited.

Out of scope:

- Negative-cache policy, scrape, extra-registered hashes, mesh files.
- `indexer-z7x` (re-hash on lookup cache miss).
- Per-source in-flight permits. The global semaphore stays 8.
- Folding, pushing, or editing `docs/load/thresholds.md`.
