# update-tracker-membership-fairness

> **ACTIVE BUILD**

**Rigor:** change

Authority: the ORCHESTRATE grant on bead `indexer-7kz` (run this whole
intention; delegated activation of a dependency-ready node after
preparation). This node has no inbound dependencies. `indexer-7kz.9`
has landed and released `crates/index-server`.

## Why
The tracker checks index membership the first time an infohash is
announced, behind one global token bucket (`membership_per_sec` 32, 8 in
flight). One client sending about 32 announces per second of random
unknown infohashes empties that bucket. Random hashes miss the negative
cache, so the next first announce of a mirrored but not-yet-seen
infohash is `retry later` until the bucket refills. Almost every
infohash is cold. Already-admitted swarms are unaffected.

## What
- Capability `serve-tracker`. There is no living
  `openspec/specs/serve-tracker/spec.md` (`add-serve-tracker` is not
  folded). This delta is a MODIFIED paste of that change's requirement
  "Membership stays off the hot path", edited only for admission
  fairness. Fold `add-serve-tracker` first, then replace that one
  requirement with this paste. Do not leave the old "default 32 per
  second" sentence in force beside it.
- A cold lookup spends a per-source token and a global token together,
  or neither. The source is the socket address the per-IP peer cap was
  defined from (DECISION 7): not `X-Forwarded-For`, not `ip` / `ipv4` /
  `ipv6`, not the UDP IP field, even when `trust_forwarded_for` stores
  a different peer address.
- IPv4, including IPv4-mapped IPv6, is one bucket per address. IPv6 is
  one bucket per /64.
- Defaults: global `membership_per_sec` 256 (was 32), per-source 32 per
  second, at most 4096 remembered sources plus one overflow bucket.
  All three stay `TrackerConfig` fields. In-flight stays 8, one global
  semaphore, no queue.
- DECISION 8 (orchestrator, bead `indexer-7kz`): a remembered source
  that holds no deficit is reclaimed. Overflow is only for a window in
  which every remembered source holds a deficit. Reclaim is required.
  The rule and its bound are in the delta spec and `design.md`.
- The negative cache, admitted swarms, scrape, and extra-registered
  hashes are unchanged.

## Impact
- Capabilities: MODIFIED `serve-tracker` requirement "Membership stays off the hot path" (no living file yet; paste is from `openspec/changes/add-serve-tracker/specs/serve-tracker/spec.md`)
- ADRs: none. `design.md` records the rate, the /64 key, and the memory bound. `ARCHITECTURE.md` is not amended.

## User journey & surfaces
No new UI because the outcome is still `GET`/`POST /announce` and the
UDP BEP 15 announce. Working: a client whose infohash is already in a
swarm is admitted as today. A second socket, with its own membership
bucket, still completes its first announce of a mirrored infohash after
another socket has flooded unknown hashes, once that flood's lookups
have finished and the global and announce budgets have tokens left. Empty: an unknown infohash is still `unregistered torrent`
when a token was spent, and `retry later` when the source or the global
budget is empty, with nothing stored. Failed: the flooding address
receives `retry later` once its own bucket is empty, and that refusal
does not take a global token. Off: scrape never looks up membership.

## Out of scope
- The negative cache: size, TTL, and which hashes it stores. Random
  unknown hashes still miss it. Tracked on this change only as a
  statement that it is unchanged.
- Re-hashing a 256 KiB chunk on every lookup cache miss
  (`indexer-z7x`). The rate review uses that cost; it does not fix it.
- Splitting the 8 in-flight permits per source. One source can still
  hold all of them for the length of its lookups. Stated in the
  requirement.
- A distributed flood of many IPv4 addresses or many IPv6 /64s. It can
  still empty the global bucket. Stated in the requirement.
- `crates/index-format`, mesh files (`src/mesh.rs` and the mesh edits
  in `app.rs`, `cli.rs`, `config.rs`, `lib.rs`, `state.rs`), and
  `docs/load/thresholds.md`.
- Folding this change or `add-serve-tracker`.
