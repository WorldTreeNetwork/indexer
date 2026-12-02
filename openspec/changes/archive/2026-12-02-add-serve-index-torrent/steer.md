# steer

Settled by this lane while writing the contract. The orchestrator asked
these to be pinned. They are not new root-bead DECISION numbers.

## v1
aria2c 1.37.0 is the stock client. The torrent is v1. `pieces_root` from
`torrent_layout` is not written into the info dict. The signed manifest
is the last file, `~manifest.ixsm`, hashed by this process. The last
manifest piece is short and is not zero-padded. No pad files.

## Cost
One build per adopted snapshot, off the request path, no pack reads.
At 75,000 chunks of 256 KiB plus an 8,000,000-byte manifest the info
dict is 6,300,793 bytes and the full metainfo (one announce URL, one
webseed URL) is 6,300,940 bytes. Peak extra allocation under 32 MiB.
The output buffer is reserved to that size.

## Infohash
Unregister the previous index-torrent hash, register the new one, then
store. The previous hash stays registered until that swap begins. Inside
the swap an announce of the old hash may already be `unregistered
torrent`; the old webseed name works until the store. One extra slot in
steady state. `ExtraCapFull` still serves the new bytes and leaves the
new hash unregistered. After the store, a client holding the previous
torrent gets `unregistered torrent` and a 404 on the old webseed name.
During the build, before the swap, the previous torrent stays up.

## Webseed
`/webseed/{name}/{*path}` on the published snapshot. `http.rs` extracts
`not_modified` (304 before verify), `load_verified`, and `bytes_response`
(no `If-None-Match` check). `GET /chunks/{root}` responses do not change.
Document 304 uses `not_modified`. 404 JSON is built in the new module.
`none_match` and `error` stay private. Announce list is `tracker.announce_urls`. Public base is
`--index-webseed-url`, else `--index-webseed-from-bind` when the bound
address is a specific IP. No URL is invented from `0.0.0.0`.

## Before the first build
`/index.torrent` and `/index.magnet` are 503, `Retry-After: 1`, empty
body, no ETag. ETag after that is the quoted manifest id.
