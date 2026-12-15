# Tasks

- [x] Fresh advise after preparation (accepted by fable-arch-review in reviews/2026-12-14-round2-advise.md; contract sha256 prefixes: design.md 726929d133c1, specs/serve-http/spec.md cc42ca6d3862; full hashes in that review)
- [x] Owed (advise 2026-12-14 F1): pin in design and delta that every edition composition includes the library reader only when compatible with that snapshot, lag is enforced at reader acquisition inside the library module, and add the post-publication rollup scenario
- [x] Owed (advise 2026-12-14 F2): pin that the lag-origin timestamp is taken before inputs are pinned and persisted in the first commit
- [x] Owed (advise 2026-12-14 F3): pin a no-merge stamp writer and a test asserting an identical segment and file set across the verified commit
- [x] Implement combined schema, bounded streaming join and usable reader/filter/evidence API
- [x] Implement configurable coalesced rebuilds, history/lag checks and atomic generation recovery
- [x] Add ADR-006 and focused crash, rollback, binding and default regression tests
- [x] Run focused index-server verification and persist exact paths

## Verification and handoff

- `cargo test -p index-server`: 236 passed across 17 groups, including existing title, HTTP and Torznab regressions.
- Final `cargo test -p index-server --test library_index`: 15 passed after worker retention/shutdown refinements.
- `cargo test -p index-server --lib library::store::tests`: three-segment payload-only stamp invariant passed. Segment metadata order may change; identities and file checksums do not.
- `cargo clippy -p index-server --all-targets -- -D warnings`: passed.
- Query acquisition obtains the clock internally; successors acquire anew per query and hydrate against that same Edition snapshot with Hit::binds.
- Explicit fault hooks cover durable commit boundaries; no hardware power-loss drill or production capacity claim.
- Conservative build-start lag can cause an availability cliff; repeated rollups can starve a full build. Representative verification remains .11; alias expansion remains .9.
- Source rollback reuses a retained generation when compatible and rebuilds when catalogue history no longer proves compatibility.
