# Tasks

- [x] `index_torrent` module: streaming v1 bencode, manifest piece hashes, infohash, magnet line
- [x] One builder task: off the request path, one build at a time, `Notify` from `reload_blocking` on adopt only
- [x] Swap on publish: unregister the previous index-torrent infohash, register the new one, then store, with no build between those steps; the previous hash stays registered until the swap begins; `ExtraCapFull` still publishes and does not restore the old hash
- [x] Routes `/index.torrent`, `/index.magnet`, `/webseed/{name}/{*path}` with the ETag, 503, and 404 rules
- [x] `http.rs`: extract `not_modified` (304 before any verify), `load_verified(ChunkHandle) -> Result<Bytes, Response>`, and `bytes_response` (no `If-None-Match` check); `GET /chunks/{root}` responses unchanged; webseed chunks call all three; the manifest file calls `not_modified` and `bytes_response` only; document 304 uses `not_modified`; 404 JSON is built in the module
- [x] Plug-in only: one `routes` merge, one `spawn` after bind, one `Config` field, flattened `--index-webseed-url` and `--index-webseed-from-bind`
- [x] Tracker cap test sets `index_torrent.enabled = false` so `max_extra = 1` stays that test's slot
- [x] Unit test: 75,000 files, piece length 262,144, 8,000,000-byte manifest, pinned announce and webseed, info dict 6,300,793 bytes, metainfo 6,300,940 bytes
- [x] Integration test: aria2c with the pinned flags, `--show-files` plus a test-local bencode check, byte compare against the fixture; abort with `SKIP serve-index-torrent: aria2c is not on PATH` when aria2c cannot be executed
- [x] `cargo test -p index-server` and `cargo clippy -p index-server --all-targets -- -D warnings`

Out of scope:

- v2 or hybrid metainfo
- edits to `crates/index-format`
- mesh signalling and the load harness
- fold, push, or a new crate dependency

## Owed from advise round 1, 2026-12-01 (send-back, fable-arch-review)

Detail in `reviews/2026-12-01-advise.md`. Contract edits only; no product code.

- [x] S1 Metainfo size: the pinned top-level shape (`announce`, `announce-list`, `info`, one-element `url-list`) encodes the pinned case to 6,300,940 bytes, not 6,300,941. Correct the number in design.md, steer.md, the spec requirement and scenario, and the unit-test task line, or state the shape that gives 941
- [x] S2 Lifecycle sentence: "the previous infohash stays registered until the new torrent is stored" contradicts the order unregister, register, store. Keep the order. Say the previous hash stays registered until the swap begins, and reword the "Register then publish" task heading to match
- [x] S3 Chunk-path seam: name the `http.rs` edit that lets webseed reuse the chunk response (the extracted function, its visibility, body and ETag as inputs so the manifest file uses it too, `GET /chunks/{root}` unchanged), and add `http.rs` to the list of permitted shared-file edits
- [ ] Architecture review round 2 accept after S1 to S3
  - Fold note 2026-12-02: superseded, not owed. Round 2 sent back (`reviews/2026-12-01-advise-2.md`, S4 and S5); round 3 accepted (`reviews/2026-12-01-advise-3.md`). Left unticked because no round 2 accept exists.

## Owed from advise round 2, 2026-12-01 (send-back, fable-arch-review)

Detail in `reviews/2026-12-01-advise-2.md`. S1 and S2 are fixed. Contract edits only; no product code.

- [x] S4 304 order: `bytes_response` is pinned to contain `none_match` and takes the body, so `GET /chunks/{root}` verifies before it can answer 304 (a corrupt chunk with a matching `If-None-Match` turns from 304 into 500), while the contract says that route's responses do not change. Either move the `If-None-Match` check out of `bytes_response` into a helper each caller runs before `load_verified`, or keep the split and name the changed case in design.md and the spec
- [x] S5 Document-route helpers: `/index.torrent` and `/index.magnet` are told to use "the existing helper" for `If-None-Match`, and the design also says `none_match` and `error` stay private with no other `http.rs` change. Say whether `none_match` is widened, the S4 helper is used, or the module carries its own copy, and say what shape the module's own 404 bodies have
- [x] Architecture review round 3 accept after S4 and S5
