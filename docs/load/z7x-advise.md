> **ADVISE:** accept
> **READER:** fable-arch-review
> **SPAWN:** t3-delegate z7x-advise-r1

# indexer-z7x: architecture read of `/tmp/z7x-design.md`

Author: Grok (grok-4.7). Reader: a different model family, read-only.
The design is accepted as written. One thing in it is not mine to grant: step 4 edits a file outside the builder's lane. The orchestrator has to widen the lane for that one method before act (see "The fence").

## Independent take (written before opening the design)

1. Pin: "already checked" belongs to one `Index` (one manifest, one snapshot). It is never stored on the source, never global, and never carried across `Index::open`.
2. Pin: every existing `Index::open(m, src)` caller (`MemStore`, `FsStore`, mesh, crawler) keeps hash-on-every-fresh-read. Skipping a hash is opt-in by the source and defaults to off.
3. Pin: a failed check is never remembered as good, never cached, and stays `ChunkMismatch`, not `MissingChunk` or `Io`.
4. Pin: the Torznab budget still counts one pack read per Index cache miss, including a miss of a chunk that was checked earlier. "Warm cache is not charged" still holds.
5. Refuse: a seen-id set inside index-format that trusts whatever a generic `ChunkSource` returns next. `MemStore::insert` replaces bytes under the same id and `FsStore` re-reads the file. Stability is a property the source has to assert.
6. Refuse: keeping every verified `Arc<[u8]>`. That is a heap copy of the catalogue.
7. Refuse: edits to `state.rs` or `store.rs` made quietly. The copy lives in `PackSource`, which is outside the lane, so the author has to say either "copy stays" or "lane must widen".
8. Threat to name: today a lookup hashes a private copy, so a pack altered in place after mapping is caught on the next miss. Verify-once on a shared file mapping gives that up for the rest of the snapshot.
9. Tradeoff: hashing 256 KiB twice (SHA-256 tree and SHA-1) costs far more than copying it. A verified-id set that keeps the copy gets most of the gain and stays in lane, but still needs the source's stability promise, so it does not avoid the out-of-lane edit.
10. Gate: the evidence has to go through the server path, and must not claim anything about 129M records.

## Comparison

| Take | Design | Result |
| --- | --- | --- |
| 1. Per-Index state | Verified-id set lives in the `Index`; eviction does not touch it; ids only | Met |
| 2. Opt-in, default off | `ChunkSource::stable_chunk` defaults to `None`; `VerifyingSource` keeps `None`; blanket impls forward it | Met |
| 3. Failure not latched | Failure does not cache, does not record, does not return bytes; a test pins it | Met |
| 4. Budget | `PackSource::stable_chunk` charges `take_budget` and `source_reads` as `chunk` does | Met |
| 5. No generic seen-id skip | Refused in the same words, with the `MemStore` and `FsStore` reasons | Met |
| 6. No unbounded body map | Refused | Met |
| 7. Lane honesty | Step 4 names the breach and says the in-lane remainder does not meet the bead | Met, needs a grant |
| 8. Post-check alteration | Covered only as "the same rule as HTTP" | Not named; see below |
| 9. Tradeoff | Goes further than my fallback: no copy either, by returning `pack.raw(i)` | Better than the take |
| 10. Evidence | In-crate two-pass `Index::get` on a fixture | Weaker than the take; see below |

### Spec reading

The bead's prep note asks this review whether "A verifying reader SHALL check length, root and SHA-1 of every chunk it reads" forbids trusting a later stable view of a chunk already checked. It does not, and no openspec change is required. Three reasons:

- The `Index` still checks every chunk before it trusts any byte of it, once per `Index`. The cache already returns checked bytes without hashing again. The design extends that from "the same `Arc`" to "the same immutable mapping".
- The mapping's immutability is already the data-directory contract (`crates/index-server/src/store.rs` 437-439: packs are immutable once renamed into place).
- The serve-http "corrupt chunk" scenario is scoped to a pack "corrupted on disk before the server mapped it", and requires 500 "when a lookup needs it". That still holds: the first Index read of that chunk in each snapshot hashes it, a failure is not recorded, and every later read hashes and fails again.

### Steelman of step 4's `raw()`, not `Pack::verified()`

This is the choice in the design most likely to be "optimised" away during act, and it should not be. Two tests corrupt a pack after the ranked build has already walked it through `Pack::verified` (which marks the chunk good in the pack's state): `record_decode_error_is_500` (`crates/index-server/tests/ranked_search.rs` 511) and `ranked_record_read_failure_is_error_900` (`crates/index-server/tests/torznab.rs` 1299). They pass today because the `Index` hashes on its own read. They keep passing under this design only because the `Index` does its own first check and does not inherit the pack's state. If `stable_chunk` returned `Pack::verified(i)`, or the Index's set were seeded from the pack's state, both tests would fail and a lookup would trust bytes the lookup path never checked. Keep the two verification states separate, as written.

### The threat the design leaves unnamed

After this change, a pack altered in place after the `Index` first checked a chunk is not detected by lookups until the next manifest adoption builds a new `Index`. Today it is detected on the next cache miss. The bead sets the bar at "at least once per chunk per process", HTTP chunk serving and the ranked build already work this way, and only someone who can write the data directory can do it. So this is an accepted change, not a blocker. It differs from HTTP in one way worth writing down: a chunk client re-verifies what it downloads, while a lookup answer is not verifiable by the client. The `stable_chunk` doc comment and the `docs/load` note should each say this in one sentence.

### The fence

The builder's lane is `crates/index-format/**`, `crates/index-server/src/ranked/entries.rs`, `crates/index-load/**` (measure only), `docs/load/**`, and `openspec/changes/<id>/**` if needed.

- Steps 1, 2, 3 and 5 are inside the lane.
- Step 4 writes `crates/index-server/src/state.rs`. That is outside the lane. I agree with the author that no change inside index-format can remove the copy or safely remove the hash on the production path: the stability promise has to come from the source, and the source is `PackSource`. There is no smaller in-lane design to send back for.
- I cannot widen the lane. The orchestrator needs to grant exactly one addition: `impl ChunkSource for PackSource { fn stable_chunk }` in `state.rs`, and nothing else in that file. Without the grant, the builder can land steps 1-3 and 5, and the bead stays open because production behaviour does not change.
- No new server test file is needed. The existing assertions on `source_reads` and the budget in `crates/index-server/tests/torznab.rs` (483-497, 563-568, 742-745) already cover the design's last test bullet. Running `cargo test -p index-server` is the check.
- `ranked/entries.rs` is not touched. No openspec change directory is needed.

### Evidence

The design's measurement is a two-pass `Index::get` loop inside index-format. Against a test double it would show the same improvement whether or not the `state.rs` method lands, so it does not show the production path changed. The lane includes `crates/index-load/**` for measuring: run `index-load` against a local `index-server` on a fixture larger than the 256-chunk cache, uniform item and infohash lookups, before and after. A reduced scale is fine.

The full bead text (`bd show indexer-z7x`) says "re-run the sweep, and report the change". The design says a full 8-core sweep is not required. If the sweep is not re-run, the `docs/load` note has to say so, and the bead should not be closed as if it had been: either re-run it or file a follow-up bead. That is the orchestrator's call on scope, not a design change.

## Notes for the builder (none of these change the verdict)

- One source call per miss. When `stable_chunk` returns `Some(Err(_))` (budget exhausted, missing chunk), return that error. Do not fall through to `chunk()`, which would charge the budget and `source_reads` twice.
- `PackSource::stable_chunk` should always return `Some`, including `Some(Err(MissingChunk))` for an id not in `by_root`. A source that returns `None` for some ids after it has already charged the budget double-counts.
- FIFO bookkeeping: two racing first fetches both insert the same id. Push the id onto the `VecDeque` only when the map insert was new, or the queue and the map drift apart.
- `Index::fetch` already holds the `ChunkRef` from `desc.chunks`, so the stable path can call `verify_chunk` with it directly.
- The set of 32-byte ids works. A bit per `(segment, chunk index)` would be smaller and needs no hashing. Either is fine.
- "The catalogue (~19.5 GB, ~75k chunks)" in the Problem section does not come from the sweep, which ran on 2,000,000 records (`docs/load/sweep/sweep.md` line 5). Use the sweep's own corpus size in the note, or say where the figure comes from.
- The design cites `docs/LEARNINGS.md` line 7. That path is right; the bead text says `LEARNINGS.md`, which does not exist at the repository root.
- `bytes::Bytes` becomes part of index-format's public trait. Keep the version requirement at `1` so it unifies with index-server's `1.9` in the lockfile, and run the wasm32 build the design already lists.
- In the "different bytes the second time still succeeds" test, add a comment that the double is breaking the promise on purpose, so nobody copies it as a usage example.
