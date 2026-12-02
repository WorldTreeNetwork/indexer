# add-serve-index-torrent

> **ACTIVE BUILD**

## Why
The server already answers chunk HTTP and tracker announces (indexer-7kz.7,
indexer-7kz.4). A stock BitTorrent client still cannot fetch the index
itself. This change publishes the adopted snapshot as one BitTorrent v1
torrent and serves its files from the packs, with this process as the
webseed.

## What
- A v1 (not hybrid, not v2) metainfo built from
  `index_format::torrent_layout` plus the signed manifest as the last file
  `~manifest.ixsm`. Piece length is the snapshot's chunk size. Chunk piece
  hashes are the layout's SHA-1s. The publisher hashes the manifest file
  itself. No edit to `crates/index-format`.
- The metainfo is built once per adopted snapshot, off the request path.
  At 75,000 chunks the metainfo is about 6.3 MiB.
- Routes for the `.torrent`, its magnet, and BEP 19 webseed file URLs.
  Webseed chunk bytes go through the existing verify-once, zero-copy chunk
  path. Announce URLs are `tracker.announce_urls`.
- The torrent's infohash is registered with
  `AppState::register_tracked_infohash` and the previous one is
  unregistered. The extra-set cap stays 16.
- Capability `serve-index-torrent` (ADDED).

## Impact
- Capabilities: ADDED `serve-index-torrent`
- ADRs: none (design.md records the v1 choice, the piece rule, and the
  infohash lifecycle)

## User journey & surfaces
No new UI because the outcome is a `.torrent` and a webseed a BitTorrent
client already understands. An operator runs `index-server serve` and sets
`--index-webseed-url` to the public origin of `/webseed/` (or
`--index-webseed-from-bind` when the bind address is a specific IP). A
client fetches `/index.torrent` and downloads. Working: `aria2c` 1.37.0
completes the torrent with peers disabled and the files match the fixture.
Empty: before the first build finishes, `/index.torrent` and
`/index.magnet` are 503 with `Retry-After: 1`. Failed: a name from an older
torrent is 404, and that infohash's announce is `unregistered torrent`.
Off: the index-torrent task is disabled by the config field `enabled`
(default true); the routes then answer 404 and nothing is registered.

## Out of scope
- BitTorrent v2 and hybrid metainfo (aria2c 1.37.0 does not speak v2).
- Any change to `crates/index-format`, including `torrent_layout`.
- Rebuilding the metainfo on the request path, or caching a second copy of
  chunk bytes.
- Serving yesterday's torrent bytes after the new snapshot is published.
- Multi-range (`multipart/byteranges`) responses.
- Mesh signalling (indexer-7kz.9) and the load harness (indexer-7kz.5).
- TLS, auth, and folding this change.

## Preparation note (2026-12-01)
- Upstream: index-format fecf61f (`torrent_layout`, `MANIFEST_PATH`,
  integrity test `torrent_layout_order_and_hashes`). serve-http 21b5ef7
  (zero-copy `Pack::verified`, single `Range`, `chunk_at`). serve-tracker
  cb59afe, FACT 27 (`register_tracked_infohash` cap 16,
  `tracker.announce_urls`). HEAD 32c54af; those three commits are ancestors.
  `openspec/specs/` is empty (nothing folded).
- Anchors: `crates/index-format/src/torrent.rs` (layout omits the manifest
  file; each chunk file is one piece). `crates/index-server/src/http.rs`
  chunk handler and `store.rs` `Pack::verified`. `state.rs`
  `reload_blocking` stores a new `Arc<Snapshot>` and has no adopt hook.
- Outcome: new contract. `torrent_layout` already returns path, length,
  `pieces_root`, and `sha1`. Nothing is missing from index-format. v1 uses
  path, length, and `sha1`. `pieces_root` stays in the signed manifest,
  which is a file in the torrent, and is not copied into the info dict.
- Authority: GRANT on indexer-7kz (run this whole intention; delegated
  activation of a dependency-ready node). Parent dependency serve-http is
  closed. Banner set ACTIVE BUILD. Write paths: `crates/index-server`,
  `openspec/changes/add-serve-index-torrent`.
