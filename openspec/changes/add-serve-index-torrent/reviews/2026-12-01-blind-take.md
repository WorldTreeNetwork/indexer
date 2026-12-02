# add-serve-index-torrent: blind take (advise round 1)

> **READER:** fable-arch-review
> **SPAWN:** /home/dorje/work/WorldTree/indexer/.spawns/add-serve-index-torrent-advise-1796184517-1340919-0d2ae030

Written from proposal.md and the cited code only, before opening design.md,
steer.md, tasks.md, or the spec delta.

1. Pin the info dict byte for byte: keys present (`files`, `name`, `piece length`, `pieces`, and whether `private` exists), bencode order, and that the infohash is a pure function of the signed manifest bytes. `announce`, `url-list`, and anything else from config stay outside `info`, with a test that two webseed URLs give one infohash.
2. Pin the manifest pieces: every chunk file is exactly one piece, so `~manifest.ixsm` starts on a piece boundary; its hashes are SHA-1 over `chunk_size` slices of `Snapshot::signed()`, last one short, no pad file. State the zero-chunk snapshot and the manifest longer than one piece.
3. Pin `name`. BEP 19 appends `name/path` to a `url-list` ending in `/`, so `name` decides whether yesterday's URLs are distinguishable. The proposal says an older name is 404, which implies `name` is per snapshot; the spec must say what it is derived from.
4. Pin the unit that is swapped. One published object must hold the metainfo bytes, infohash, name, and its own `Arc<Snapshot>`, and webseed must resolve through that object, not through `AppState::current()`. Otherwise the window between `current.store` and the end of the build serves a torrent whose files are gone, or new manifest bytes under old piece hashes.
5. Pin how the builder learns of an adoption (`reload_blocking` has no hook), that back-to-back adoptions coalesce, and what the routes answer during a rebuild as opposed to before the first build (503 only for the latter, or both).
6. Pin the lifecycle order against the cap of 16: register new, publish, then unregister old, so the tracker never refuses the published infohash. Say what happens when `register` returns `ExtraCapFull` (publish without tracker, or keep the old torrent, or fail) and prove the index torrent holds at most one extra slot at rest.
7. Pin the webseed path grammar: exactly `{name}/s{20 digits}/c{10 digits}` and `{name}/~manifest.ixsm`, non-canonical digits and u64 overflow are 404, `%7E` is accepted. Chunk files go through `chunk_at` plus the `is_verified`/`spawn_blocking` split, single Range with the same `parse_range`, and the manifest file gets Range and an ETag too. Say whether `immutable` caching is safe on these paths (a restart may start a new lineage with the same seq).
8. Pin the aria2c command line. Disabling DHT, LPD, and PEX is not enough while the torrent carries announce URLs; the test also needs `--bt-exclude-tracker=*` (or a tracker that provably returns no peers), `--seed-time=0`, and an integrity check of the result against the fixture.
9. Refuse: hybrid or v2 keys in `info`; a build on the request path; unregister before register; a silent drop when the cap is full; a claim that `/index.magnet` alone lets a stock client fetch (BEP 9 metadata needs a peer, and this server is a webseed, not a peer); a torrent published with no `url-list`.
10. Tradeoff: a per-snapshot `name` gives stale clients a clean 404 and safe caching, but a stock client that adds today's torrent cannot reuse yesterday's files by recheck in the same directory. A stable `name` allows that reuse and makes stale-client behaviour a piece-hash failure on `~manifest.ixsm`. The author has to choose one and say so.
