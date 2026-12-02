# Tasks

- [ ] `src/torznab.rs`: `/api` dispatch, params, caps, RSS writer with XML escaping, magnet builder, category table and family filter, errors 200/201/202/900
- [ ] `TorznabConfig` on `Config` (+ `Default`), `TorznabArgs` flattened into `ServeArgs`, one `.merge` in `app::router`
- [ ] `state.rs`: thread-local chunk budget in `PackSource`; directory pre-load at adoption; search semaphore on `AppState`
- [ ] pubDate from manifest `created_unix` (RFC 2822, no new dependency)
- [ ] Integration tests over HTTP: caps shape, every spec scenario, parsed with a real XML parser (dev-dependency) against the pinned oracle (RSS 2.0 channel/item fields, Torznab 1.3 caps/attrs/errors, Prowlarr TorznabRssParser @ 2d6c818 fields)
- [ ] Budget/concurrency tests: cold budget, warm cache, overlapping searches peak ≤ limit, cancellation keeps the permit until work ends, queue overflow → busy, thread reuse after exhaustion
- [ ] `cargo test -p index-server`, `cargo clippy -p index-server --all-targets -- -D warnings` green

## Advise round 1 amendments (amended in design.md and the spec delta)

- [x] R1: Reconcile source-miss budget with actual warm/shared-cache search work; pin the promised work envelope and its input limits, correct infohash-probe preload cost/failure claims, and add cold/warm/concurrent-budget validation scenarios (reviews/2026-12-01-advise.md).
- [x] R2: Specify blocking-worker ownership of concurrency permits, unwind-safe thread-local budget restoration, distinct exhaustion/fault handling, admission and zero-concurrency semantics; add cancellation, failure/reuse and overlap tests.
- [x] R3: Define checked paging arithmetic, zero/over-max limit behavior, boundary/lookahead rules, filtered-prefix totals and truncation disclosure; add selective-category and boundary/overflow scenarios.
- [x] R4: Add required RSS channel link and field assertions; pin parser/prose validation references and distinguish shape checks from executed compatibility tests; reconcile the client-test journey with empty-query behavior.

## Advise round 2 amendments (amended per steer.md DECISION 5; round 3 owed)

- [x] R2-A: Complete the chosen pack-read-only guarantee: remove the unsupported cache-visit/record-decode formula and CPU timing claim, document residual shadowed-candidate/stream/shared-cache work that can scale with the index, reconcile broad bounded-work wording, and keep validation scoped to actual pack-read/admission guarantees (reviews/2026-12-01-advise-r2.md).
