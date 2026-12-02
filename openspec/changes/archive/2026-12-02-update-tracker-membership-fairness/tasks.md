# Tasks

- [x] Fresh advise after preparation: DECISION 8 reclaim. A no-deficit source (`available(now) == capacity` after the refill window) may be dropped; a source still inside its window may not. The sweep runs at most once per 1000 ms and visits at most `membership_source_cap` entries. Judge whether that rule is correct and bounded. Reclaim itself is required by the orchestrator. See design.md Memory. Accepted by astra-arch-review in reviews/2026-12-02-advise-r3.md.

- [x] Reclaim: when the map is at the cap and the source is new, drop every no-deficit entry at most once per 1000 ms, visiting at most the cap, then insert or use overflow. The sweep takes no token and no permit. The map length never exceeds the cap.
- [x] Tests: after a refill a new source gets its own bucket and is not starved by another new source; a source inside its window cannot gain tokens by being evicted and re-inserted; the map never exceeds the cap; the sweep counter stays at one inside a window and the visit count stays at most the cap.
- [x] Comment-only edits in `crates/index-load` where a comment still says the membership bucket is 32/s. Do not change `plan.rs` scenario `why` strings: they are quoted by `docs/load/thresholds.md`, which is not edited.

- [x] Advise R1: qualify the fairness scenario and HTTP/UDP test with independent membership buckets, available global/announce budget, and a free permit after flood lookups finish. Add held-permit refusal/no-token-spend and release/admission coverage. See reviews/2026-12-02-advise.md.
- [x] Advise R2: make lifetime source retention and loss of isolation for overflow sources explicit in the spec and limitations, including shared HTTP-proxy budgets; test overflow starvation/sharing across refill windows while remembered sources remain independent, or specify and test a bounded reset-resistant replacement policy. See reviews/2026-12-02-advise.md.

- [x] Per-source membership bucket in front of the global one. Key is the socket address (IPv4-mapped folded to IPv4). IPv6 is the /64. `X-Forwarded-For` and the UDP IP field do not select it.
- [x] Take a per-source token, a global token, and an in-flight permit together, or take none. An empty source bucket does not spend a global token.
- [x] Defaults: `membership_per_sec` 256, `membership_per_source_per_sec` 32, `membership_source_cap` 4096. Fields on `TrackerConfig`. Per-source clamps down to the global rate. Map length never exceeds the cap; further sources share one overflow bucket. The per-source burst stays 32 because the load harness warms 32 cold infohashes from one socket inside one refill window.
- [x] HTTP test and UDP test: two sockets with distinct membership keys and separate buckets; the flood's lookups have finished; global and announce budgets still have tokens; the second socket's first mirrored announce is not `retry later`. Shared /64, overflow, and one proxy socket are outside that promise.
- [x] Unit test: while one source holds every in-flight permit, another source is `retry later` and neither its bucket nor the global bucket loses a token; after the permit returns, that announce is admitted.
- [x] Unit tests: two IPv6 addresses in one /64 share a bucket and a different /64 does not; the map stops at the cap inside one window; entry payload stays inside the stated byte ceiling. Inside that window, overflow is shared and a deficit source keeps its own bucket. Across a refill, the reclaim tests above apply.
- [x] `cargo test -p index-server` and `cargo clippy -p index-server --all-targets -- -D warnings`.
- [x] `cargo build -p index-server -p index-load --release`, then `index-load` default profile into a scratch directory. Every bar in `docs/load/thresholds.md` holds. That file is not edited.
- [x] Re-run after reclaim: `cargo test -p index-server`, `cargo clippy -p index-server --all-targets -- -D warnings`, and the index-load default profile into a scratch directory (`/tmp/index-load-7kz12-reclaim`, PASS, exit 0). Every bar in `docs/load/thresholds.md` holds. That file is not edited.

Out of scope:

- Negative-cache policy, scrape, extra-registered hashes, mesh files.
- `indexer-z7x` (re-hash on lookup cache miss).
- Per-source in-flight permits. The global semaphore stays 8.
- Folding, pushing, or editing `docs/load/thresholds.md`.
