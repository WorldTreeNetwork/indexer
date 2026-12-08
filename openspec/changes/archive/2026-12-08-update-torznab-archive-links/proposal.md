# update-torznab-archive-links

> **ACTIVE BUILD**

**Rigor:** architecture

Bead: `indexer-gtx`. Authority: lane of epic `indexer-r1a` (human
2026-12-08: use the Archive's infrastructure wherever it exists; our
tracker is not an adjunct for Archive items). Bounds: Torznab item
links in `index-server`, this change, and the tests that assert that
shape. No deploy, no site, no tracker module, no fold.

## Why
A Torznab magnet with no live peer cannot fetch metadata, and most
Archive items have zero peers. The Archive's own torrent is what a
client can open: trackers `http://bt1.archive.org:6969/announce` and
`http://bt2.archive.org:6969/announce`, webseed
`https://archive.org/download/`, and the file
`https://archive.org/download/<identifier>/<identifier>_archive.torrent`.
Today the item magnet is built only from `--torznab-tracker`, or, when
that list is empty, from this server's announce URLs.

## What
- Each item's `<link>` and `<enclosure url type="application/x-bittorrent">`
  are that Archive `.torrent` URL. The magnet stays as the `magneturl`
  attribute, with `xt`, `dn`, the Archive trackers, `ws` for the
  webseed, and `xs` for the same `.torrent` URL.
- Those trackers and that webseed are the defaults. Flags replace or
  empty each. `--torznab-tracker` still appends extra trackers after
  the Archive list. This server's announce URLs are not copied onto
  item magnets.
- The identifier is percent-encoded as one path segment in the
  `.torrent` URL, and that URL is percent-encoded again as `xs`.
- Capability touched: `serve-torznab`. Companion: `serve-tracker`,
  because its living rule copies announce URLs onto those magnets.

## Impact
- Capabilities: serve-torznab MODIFIED 1; serve-tracker MODIFIED 1.
- ADRs: none. The catalogue torrent still uses `tracker.announce_urls`.
- `/v1/items` and `/v1/search` stay as they are. `serve-http` does not
  promise a magnet, and `RecordJson` has none.

## User journey & surfaces
No new UI because Prowlarr, Sonarr and Radarr already read this feed.
The download link is the Archive `.torrent`, which is what a client
uses when it follows the enclosure. The magnet stays on `magneturl`
for a client that prefers it. The server does not fetch the file or
promise that it exists or matches the record's infohash. Emptying the
Archive trackers or the webseed is the same feed with those magnet
parameters omitted. Caps, categories, paging and errors are unchanged.

## Out of scope
- The site's own download buttons (`indexer-1u3`).
- The catalogue torrent and the tracker (`serve-index-torrent`,
  `src/tracker`). Production units keep `--tracker-announce`; they
  need no new flag, because the Archive defaults apply when
  `--torznab-tracker` is absent.
- Mirror mode, and any download host other than `archive.org`.
- Running a live Prowlarr, Sonarr or Radarr. The check is the pinned
  parser shape, not an executed client.

## Preparation
Upstream: living `serve-torznab` "Title search with magnet results";
living `serve-tracker` "Torznab magnets name this tracker when asked"
(announce URLs fill an empty Torznab list); `torznab.rs` `magnet` and
the announce fallback in the search handler; archived design pin of
Prowlarr `TorznabRssParser` at `2d6c818` (enclosure is the download
URL via `UseEnclosureUrl`, `GetMagnetUrl` reads `magneturl`,
`GetInfoHash` reads `infohash`). Sonarr's current `TorznabRssParser`
has the same split. `RecordJson` is identifier, infohash, title, size,
mediatype, collections. Outcome: revised. Authority and bounds: the
paragraph under the banner.
