# Tasks

- [ ] `tracker` module: config, swarm table, membership cache, bencode, HTTP announce/scrape, UDP BEP 15
- [ ] Plug-in: `Config.tracker` + `TrackerArgs`, one `.merge` in `app::router`, one `spawn` in `app::start`, `ConnectInfo` on the HTTP server. No adopt hook; generation is `Snapshot::sequence()`
- [ ] `AppState::register_tracked_infohash` / `unregister_tracked_infohash` and Torznab magnet fallback
- [ ] Integration tests on real sockets: two peers, scrape, expiry, refusal, connection-id rules, caps, reload, magnets
- [ ] `cargo test -p index-server` and `cargo clippy -p index-server --all-targets -- -D warnings` green, including the existing 43 tests

## Advise round 1 amendments (amended in design.md and the spec delta)

- [x] R1: In-flight cap 8 with no queue on announce lookups; permit held until the lookup returns, including after the handler is dropped. Scrape does not use these gates (DECISION 7 supersedes the round-1 reservation sentence). Memory stays split into resident tables, in-flight, and rate (reviews/2026-12-01-advise.md).
- [x] R2: `downloaded` is a saturating u32 of accepted `completed` events on the swarm, not a historical peer-id set; it increments again after stop, expiry, or eviction, and dies with the swarm.
- [x] R3: Superseded by DECISION 7. Generation is `Snapshot::sequence()` on the one snapshot the request loaded, not a side counter. Register clears a negative entry; unregister marks the swarm stale.
- [x] R4: One peer id keeps one IPv4 endpoint and one IPv6 endpoint; an announce replaces only its family; `stopped` removes both; one peer slot, one per-IP charge per endpoint.
- [x] R5: One table mutex, not shards. Per-IP refusal does not evict and does not migrate. Zero caps refuse stores. Caps clamp to 0..=1_000_000.
- [x] R6: Query cap 4096; bad `%` and repeated singletons are `invalid request`; HTTP scrape keys are sorted unique hashes; UDP scrape rejects a partial trailing hash and repeats slots in order; a scrape that cannot reserve writes nothing.

## Advise round 2 send-back (answered by steer.md DECISION 7)

- [x] R1 follow-up: Cost follows the 8-byte prefix cohort in `find_by_infohash`; the client cannot create collisions; expected cohort at 129M is about `7×10⁻¹²`; at most 8 in flight and 32/s. A lookup holding a permit keeps that snapshot's packs and chunk cache until it returns. No index-format change (steer.md DECISION 7).
- [x] R3 follow-up: No side generation counter. A request loads one `Arc<Snapshot>` and uses `Snapshot::sequence()`. Stale swarms and stale negatives are dropped by comparing that sequence (steer.md DECISION 7).
- [x] R4 follow-up: One entry is one endpoint. The response omits every entry with the announcer's `peer_id`, in both families. `numwant` caps entries across both lists at 50. Each entry expires on its own (steer.md DECISION 7).
- [x] R6 follow-up: Scrape is read-only. No membership lookup, no swarm create, no mutation, no reservation, no rollback. No swarm reports zeros. Expired entries are excluded from counts and removed only by announces and the sweeper (steer.md DECISION 7).
- [x] R7 new: Each entry charges one address, so the per-IP map stays within the peer cap and the 4 MiB line. Two-address accounting is deleted. A dual-stack client is two entries (steer.md DECISION 7).
