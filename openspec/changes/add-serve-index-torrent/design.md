# Design: add-serve-index-torrent

## Context
`index_format::torrent_layout` (`crates/index-format/src/torrent.rs`)
returns one `TorrentFile` per chunk occurrence, in manifest order:

- `path` is `s{seq:020}/c{index:010}`
- `length` is always the manifest chunk size (one piece)
- `sha1` is the v1 piece hash of that file
- `pieces_root` is the BEP 52 pieces root

The module comment says the publisher hashes `MANIFEST_PATH`
(`~manifest.ixsm`) itself. The layout does not emit that file. `~` sorts
after `s`, so appending it keeps path order. The integrity test
(`crates/index-format/tests/integrity.rs`) shows the v1 piece hashes of
the concatenated chunks are exactly those SHA-1s, because every chunk is
exactly one piece.

Chunk HTTP (`http.rs` `chunk`, `Pack::verified`) verifies a chunk once per
process and then returns a `Bytes` slice of the mmap. `Snapshot::chunk_at`
addresses a chunk by `(seq, index)`, which is the torrent path. Reload
(`reload_blocking`) only stores a new `Arc<Snapshot>`. There is no adopt
hook and no generation counter (DECISION 7). The tracker extra set holds
at most `max_extra` infohashes (default 16) via
`register_tracked_infohash` / `unregister_tracked_infohash`.

Scale (FACT 4): about 19 GB, about 75,000 chunks of 256 KiB.

## Settled

### v1, not hybrid
aria2c 1.37.0 speaks BitTorrent v1 and BEP 19 `url-list`. It does not
speak v2. The torrent is v1 only: the info dict has `files`, `name`,
`piece length`, and `pieces`. No `meta version`, no `file tree`, no
`piece layers`.

A hybrid info dict would include those v2 keys, so the v1 infohash would
cover them, and aria2c would have to accept a dictionary it does not
implement. The chunk pieces roots are already inside the signed manifest.
That file is in the torrent, so a later reader can still see them. This
lane does not copy `pieces_root` into the metainfo and does not ask
index-format for a new API.

### What `~manifest.ixsm` is
It is the last file. Its bytes are the adopted snapshot's signed manifest
(`Snapshot::signed`), the same bytes `GET /manifest` returns. It is not a
chunk and it is not padded out to `chunk_size`.

Piece length is `manifest.chunk_size` (256 KiB at FACT 4; the server
already refuses a reload that changes it). Every layout file has
`length == piece length`, so the concatenation is piece-aligned and the
manifest starts on a piece boundary. No piece contains both chunk bytes
and manifest bytes. No pad file is inserted.

The `pieces` string is the layout SHA-1s in order, then the publisher's
own SHA-1s of the manifest:

- Walk the signed bytes in slices of `piece length`.
- Hash each slice with SHA-1. The final slice is whatever remains.
- If the length is an exact multiple, every manifest piece is full.
- The last piece is not zero-padded. BEP 3 hashes the short piece as it is.
- Zero chunk files still produce a multi-file torrent whose only file is
  the manifest. The info dict is never the single-file shape.

Worked tail: an 8,000,000-byte manifest at piece length 262,144 is 31
pieces. Thirty are full. The last is 135,680 bytes (`8,000,000 - 30 ×
262,144`). Its hash is SHA-1 of those 135,680 bytes.

The encoder requires every `TorrentFile.length` to equal the piece
length. The current API always does. If one does not, that build fails,
the published torrent is left as it was, and the error is logged.

### Metainfo size and cost
Computed by bencoding this shape (piece hashes are 20 bytes whatever
their value, so the size does not depend on the digest bytes):

- 75,000 chunk files, piece length 262,144
- each file dict is 64 bytes:
  `d6:lengthi262144e4:pathl21:s0000000000000000000011:c0000000000ee`
- manifest file of 8,000,000 bytes, one path element `~manifest.ixsm`,
  44-byte dict
- 75,031 pieces, `pieces` raw length 1,500,620
- name `index-` plus 64 hex characters (70 bytes)
- info dict: **6,300,793 bytes**
- full metainfo with `announce` =
  `http://index.example/announce` and `url-list` =
  `http://127.0.0.1:8080/webseed/`: **6,300,940 bytes**

A unit test builds that input through the production encoder and asserts
those two lengths.

The build runs once per adopted snapshot, on a blocking thread, never
inside a request. It does not read packs. It calls `torrent_layout`,
hashes the manifest slices, and writes one bencode buffer. The layout
vec is about 9 MiB (75,000 `TorrentFile`s plus their path strings) and is
dropped when the build returns. Peak extra allocation at this scale is
under 32 MiB. The process keeps the finished metainfo (about 6.3 MiB)
and the `Arc<Snapshot>` it already serves. A client downloading the 19 GB
does not add another copy of that work: each webseed request is one
chunk range, the same cost as `GET /chunks/{root}`.

Dictionary keys are raw-byte sorted. Info: `files`, `name`,
`piece length`, `pieces`. A file dict: `length`, then `path` (a list of
components split on `/`). Top level, omitting any key whose list is
empty: `announce`, `announce-list`, `info`, `url-list`. `announce` is the
first tracker URL. `announce-list` is one tier containing every
`tracker.announce_urls` entry, in order. `url-list` is a one-element
list. Creation date and comment are omitted, so the same snapshot and
the same URLs always encode the same bytes. Announce URLs and `url-list`
are outside `info`, so they do not change the infohash. The infohash
changes when the signed manifest changes, because those bytes are a file
and their piece hashes sit in `info`.

Bencode is written into one buffer reserved to the encoded size, so the
encode does not geometrically reallocate. The tracker's `Value` tree is
private and would allocate a node per file; this encoder does not use it.

### When it is built
One task, started from `app::start` after the HTTP listener is bound.
One build at a time. The task reads `AppState::current()`, builds if that
snapshot is not the published one, then waits on a `Notify`.
`poke()` is `Notify::notify_one`: a poke that lands during a build is
kept as one permit. `notify_waiters` would drop it.
`reload_blocking` calls `poke()` only after it stores an adopted
snapshot. Unchanged and refused reloads do not poke. One permit means
several adopts during one build produce one follow-up build of
whatever `current()` is then. Intermediate snapshots are never registered
and never served as a torrent.

The HTTP handlers clone an `Arc` of the finished metainfo. They do not
encode. There is no side generation counter.

`enabled` on the config struct defaults to true. There is no CLI switch.
When it is false the task is not started, nothing is registered, and the
three routes answer 404. The tracker test that sets `max_extra = 1`
turns it off so that test still owns the only extra slot. Leaving it on
would race that test.

### Infohash lifecycle
The index torrent is not an item in the content index, so the tracker
will not serve it unless it is in the extra set.

On a successful build, in this order, and only then is the new `Arc`
stored where HTTP can see it:

1. If a previous index-torrent infohash is registered and it differs,
   `unregister_tracked_infohash` it.
2. `register_tracked_infohash` the new one.
3. Store the new `Published`.

Steady state uses one of the 16 extra slots. The previous hash is not
kept, so a swap does not hold two slots.

If register returns `ExtraCapFull` (including `max_extra = 0`): still
store the new `Published`. The new hash is not tracked. The old hash
stays unregistered. Log a warning. The next adopt tries again. Webseed
and `/index.torrent` still match the adopted snapshot. Announces for the
new hash get `unregistered torrent`. Do not put the old hash back: its
name is no longer served, and serving the old metainfo would disagree
with `/manifest`.

A client that still has yesterday's `.torrent`, once the new build has
been stored:

- Announce of the old infohash is `unregistered torrent` (HTTP and UDP).
  Scrape of that hash is zeros and does not create a swarm (DECISION 7).
- `GET`/`HEAD` under the old name is 404. The server does not serve the
  new snapshot on the old name, and it does not keep the old bytes.

The previous hash stays registered until the swap begins. The swap is
steps 1–3 above, with no build work between them. Inside that window an
announce of the old hash can already be `unregistered torrent`, while
HTTP still serves the old `Published` until step 3 stores the new one.
Requests that already loaded the old `Arc` finish on it. After step 3
the old name is 404.

Before the first build finishes, and whenever no torrent is published:
`GET` and `HEAD` `/index.torrent` and `/index.magnet` return 503,
`Retry-After: 1`, empty body, no `ETag`. Webseed returns 404.

### Name, announce, webseed URL
Torrent `name` is `index-` plus the manifest id in lowercase hex (64
characters). The id is SHA-256 of the signed file, the same id `/manifest`
uses as its ETag. A client that adds the next day's torrent downloads
the index again: the top directory changed, so a recheck cannot reuse
yesterday's files. That is the cost of a clean 404 and an immutable URL.

Announce URLs come from `tracker.announce_urls` at build time, not from
`torznab.trackers`. An empty list omits `announce` and `announce-list`,
and the magnet omits `tr`.

`--index-webseed-url` is the public base, used as the single `url-list`
entry. It must be `http://` or `https://`. A missing trailing `/` is
appended. Anything else is omitted and a warning is logged; startup does
not fail. `--index-webseed-from-bind` (default false) is used only when
the explicit URL is absent: after bind, if the address is a specific IP,
`url-list` is `http://{addr}/webseed/` with brackets around an IPv6
address. An unspecified address (`0.0.0.0`, `::`) does not invent a URL;
`url-list` is omitted and a warning is logged. When neither flag yields
a URL, the process logs once that this torrent has no webseed. The
explicit URL wins when both are set. The operator's URL is not rewritten; it has to point
at this process's `/webseed/` prefix. The acceptance test sets
`webseed_from_bind` and binds `127.0.0.1:0`.

Magnet body, one trailing newline, nothing else:

```
magnet:?xt=urn:btih:<40 lowercase hex>&dn=<name>&tr=<each announce, percent-encoded>&ws=<webseed, percent-encoded>
```

`xt`, then `dn`, then each `tr` in list order, then `ws` when a webseed
exists. Omit `tr` or `ws` when that list is empty. Percent-encoding
leaves RFC 3986 unreserved characters raw. The name is unreserved.
`/index.magnet` does not carry the info dict. A client cannot bootstrap
the download from the magnet alone; it fetches `/index.torrent`.

### Routes
Plug-in shape (FACT 13). Shared-file edits are the list below and the
`http.rs` extraction in the webseed section, and nothing else:

- `app::router`: one `.merge(crate::index_torrent::routes())`
- `app::start`: one `index_torrent::spawn(...)` after the HTTP bind,
  passed the bound address
- `Config`: one `index_torrent` field, defaulted in `Config::new`
- `cli::ServeArgs`: `#[command(flatten)]` of the two webseed flags
- `reload_blocking`: one `poke()` after a successful store

| Method | Path | Success |
| --- | --- | --- |
| GET, HEAD | `/index.torrent` | 200, `application/x-bittorrent`, body is the metainfo |
| GET, HEAD | `/index.magnet` | 200, `text/plain; charset=utf-8`, the magnet line |
| GET, HEAD | `/webseed/{name}/{*path}` | 200 or 206, `application/octet-stream` |

ETag on the two document routes is the strong quoted manifest id, the
same spelling as `/manifest` (`"ab…"`). A matching `If-None-Match` calls
`http::not_modified` before the body is built and returns that 304, with
`x-manifest-sequence` of the published snapshot added on the response.
The 304 also carries `Accept-Ranges: bytes`, which `not_modified` sets so
the chunk route's 304 stays unchanged. The ETag is the manifest id, not
the infohash. `Cache-Control` on those two is `no-cache`. The 200
responses also send `x-manifest-sequence`. `none_match` stays private.
Webseed 404s (`not in the current index torrent`, and every 404 from a
disabled index torrent) are JSON `{"error": "<message>"}`, the same shape
`http::error` builds, constructed in this module. `error` stays private.
The 503 is not that JSON: it stays an empty body.

Webseed:

- `{*path}` is the axum 0.8 remainder without a leading slash.
- The name must equal the published torrent name. Any other name,
  including yesterday's, is 404 `not in the current index torrent`.
- Remainder `~manifest.ixsm` (axum percent-decodes, so `%7Emanifest.ixsm`
  is the same) serves `Published`'s signed bytes.
- Remainder `s` + 20 digits + `/` + `c` + 10 digits is `chunk_at` on the
  **published** snapshot, not on `current()`. A newer snapshot that is
  still building is not visible here. Anything else is 404 with the same
  message.
- `http.rs` gains three `pub(crate)` functions. `not_modified(headers, etag, cache_control) -> Option<Response>` runs the current `none_match` check and, on a hit, returns 304 with that ETag, that `Cache-Control`, and `Accept-Ranges: bytes`, and an empty body. `headers` is the request header map. Callers run it before any verify or body load, which is the order `GET /chunks/{root}` uses today, so a matching `If-None-Match` stays 304 and does not hash, including when the chunk is corrupt. `load_verified(h: ChunkHandle) -> Result<Bytes, Response>` is the current `is_verified` / `spawn_blocking` / `verified_bytes` split. `Err` is the same 500 `http::error` builds today: `chunk failed verification; not served`, or `verification task failed` when the blocking task panics. `bytes_response(body, etag, cache_control, headers)` does not check `If-None-Match`. It takes the already-loaded body and the quoted ETag (not a handle) and does `If-Range`, `parse_range`, and the 200 / 206 / 416 arms. `headers` is the request header map. `none_match` and `error` stay private. `GET /chunks/{root}` keeps its path parse, its `current()` lookup, and its 400/404 text, then calls `not_modified`, then `load_verified`, then `bytes_response` with the chunk-root ETag and `IMMUTABLE`. Its status codes, headers, and bodies do not change. A webseed chunk does the same three calls on the `chunk_at` handle. The manifest file calls `not_modified` and then `bytes_response` with the signed bytes, the quoted manifest id, and `IMMUTABLE`. It does not call `load_verified`. A comma-separated range is still the whole body. A chunk is at most `chunk_size` (≤ 16 MiB), never a segment.
- A corrupt chunk is 500 `chunk failed verification; not served`.
- No request allocates the metainfo, walks the file list, or maps a new
  pack. The published `Arc<Snapshot>` keeps the packs alive the same way
  an in-flight `/chunks` request does. After the swap drops the old
  `Arc`, unchanged packs stay mapped because the new snapshot reused them.

### Acceptance test
`crates/index-server/tests/index_torrent.rs` (name as the implementer
likes, one integration test plus the size unit test):

1. Start the server on a fixture with `webseed_from_bind: true` and at
   least one `--tracker-announce` URL so the metainfo has an announce the
   test can see was excluded.
2. Poll `GET /index.torrent` until 200 (the first response may be 503).
3. Run `aria2c --show-files=true -S` on those bytes. Parse the printed
   infohash, piece length, and file list. They must match the magnet's
   `xt`, the fixture chunk size, and `torrent_layout` plus
   `~manifest.ixsm` with the signed length.
4. A bencode decoder that lives in the test, not the production encoder,
   reads `pieces` and checks each chunk piece against the manifest SHA-1
   and the tail against SHA-1 of the manifest slices, short tail included.
5. Run aria2c with peers unable to supply data. The arguments are:

```
--dir <dest>
--seed-time=0
--bt-exclude-tracker=*
--enable-dht=false
--enable-dht6=false
--bt-enable-lpd=false
--enable-peer-exchange=false
--bt-stop-timeout=60
--summary-interval=0
--allow-overwrite=true
--file-allocation=none
--bt-hash-check-seed=false
--console-log-level=warn
-T <torrent>
```

`--bt-max-peers=0` is not used: in aria2c, 0 means unlimited.
`--bt-exclude-tracker=*` removes every announce URI.
`--enable-dht=false` also disables UDP tracker support (aria2c man page).
LPD and peer exchange are off. `--seed-time=0` exits after the download.
`--bt-stop-timeout=60` stops a hung run that received nothing.

6. Compare every downloaded file byte for byte with the fixture chunk
   bytes and the signed manifest.

If `aria2c` cannot be executed, the test panics with exactly
`SKIP serve-index-torrent: aria2c is not on PATH` and does not return
success. On this machine `/usr/bin/aria2c` is 1.37.0, so the test runs.

## Plug-in edits
`app.rs`, `config.rs`, and `cli.rs` stay at the one-line plug-in each.
`http.rs` is the extraction named above (`not_modified`, `load_verified`,
`bytes_response`) and no other change. The module is
`crates/index-server/src/index_torrent/`. `state.rs` gains the runtime
field, the `poke()` call (`notify_one`), and no other behavior. The
tracker cap test gains `enabled: false`. No new crate dependency.
`sha1` 0.10 is already a dependency. `Cargo.lock` should not move.
