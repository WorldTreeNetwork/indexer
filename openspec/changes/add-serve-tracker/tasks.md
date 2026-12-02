# Tasks

- [ ] `tracker` module: config, swarm table, membership cache, bencode, HTTP announce/scrape, UDP BEP 15
- [ ] Plug-in: `Config.tracker` + `TrackerArgs`, one `.merge` in `app::router`, one `spawn` in `app::start`, `ConnectInfo` on the HTTP server, `note_adopted` on manifest swap
- [ ] `AppState::register_tracked_infohash` / `unregister_tracked_infohash` and Torznab magnet fallback
- [ ] Integration tests on real sockets: two peers, scrape, expiry, refusal, connection-id rules, caps, reload, magnets
- [ ] `cargo test -p index-server` and `cargo clippy -p index-server --all-targets -- -D warnings` green, including the existing 43 tests

## Advise round 1 amendments (amended in design.md and the spec delta)

- [x] R1: In-flight cap 8 with no queue; permit held until the lookup returns, including after the handler is dropped; scrape reserves every cold token and one permit, then runs sequentially and applies nothing on reservation or index failure; memory split into resident tables, in-flight, and rate (reviews/2026-12-01-advise.md).
- [x] R2: `downloaded` is a saturating u32 of accepted `completed` events on the swarm, not a historical peer-id set; it increments again after stop, expiry, or eviction, and dies with the swarm.
- [x] R3: Store the snapshot, then `Release`-increment generation; sample with `Acquire` then `current()`; apply a lookup only if the generation is unchanged; register clears a negative entry; unregister marks the swarm stale.
- [x] R4: One peer id keeps one IPv4 endpoint and one IPv6 endpoint; an announce replaces only its family; `stopped` removes both; one peer slot, one per-IP charge per endpoint.
- [x] R5: One table mutex, not shards. Per-IP refusal does not evict and does not migrate. Zero caps refuse stores. Caps clamp to 0..=1_000_000.
- [x] R6: Query cap 4096; bad `%` and repeated singletons are `invalid request`; HTTP scrape keys are sorted unique hashes; UDP scrape rejects a partial trailing hash and repeats slots in order; a scrape that cannot reserve writes nothing.

## Advise round 2 send-back

- [ ] R1 follow-up: Correct the membership cost envelope for eight-byte-prefix candidate allocations and old snapshots retained by cancelled/running lookups; pin verification with prefix collisions and reload/cancellation (reviews/2026-12-01-advise-2.md).
- [ ] R3 follow-up: Reconcile snapshot publication, generation checks, and hot/apply-path linearization, including the swap-before-increment window and overlapping reload requests; pin controlled interleaving tests (reviews/2026-12-01-advise-2.md).
- [ ] R4 follow-up: Reconcile endpoint versus whole-peer HTTP self-exclusion and expiry across design and delta; define the HTTP combined endpoint/numwant limit and test both families on the same peer (reviews/2026-12-01-advise-2.md).
- [ ] R6 follow-up: Pin successful scrape allocation/eviction, expiry side effects on failed batches, and batch apply behavior when registration or generation changes; cover HTTP and UDP (reviews/2026-12-01-advise-2.md).
- [ ] R7 new: Reconcile two endpoints per logical peer with the per-IP map cardinality and resident-memory bound; verify one peer with two distinct family addresses (reviews/2026-12-01-advise-2.md).
