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
