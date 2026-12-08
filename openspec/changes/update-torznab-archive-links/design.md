# Design: update-torznab-archive-links

## Parser shape
The archived serve-torznab design pins Prowlarr
`TorznabRssParser.cs` at `2d6c818aec2d35cd91d7ed6537396edeb907ce5e`.
That parser sets `UseEnclosureUrl = true`, so the download URL is the
enclosure (type `application/x-bittorrent` is the torrent mime its base
parser prefers). `GetMagnetUrl` returns the `magneturl` attribute.
`GetInfoHash` returns the `infohash` attribute. The enclosure is not
required to be a magnet.

Sonarr's and Radarr's `TorznabRssParser` on `develop`, read 2026-12-08
and not pinned to a commit, set `UseEnclosureUrl` and read `magneturl`
the same way. The contract rests on the Prowlarr pin. Putting the
`.torrent` URL in `<link>` and the enclosure, and the magnet in
`magneturl`, matches that pin. This change does not claim an executed
client, and it does not promise the file exists or matches `infohash`.

## Magnet
Order, each value percent-encoded with the existing `pct` (RFC 3986
unreserved left intact):

1. `xt=urn:btih:<40 lowercase hex>`
2. `dn=<display title>` (identifier when the title is blank)
3. `tr` for each Archive tracker, in configured order
4. `tr` for each `--torznab-tracker`, in order
5. `ws=<webseed>` when the webseed is non-empty after trim
6. `xs=<the .torrent URL>` always

`tracker.announce_urls` are not inserted. The catalogue torrent is a
different magnet and still uses those announce URLs.

## Download URL
`https://archive.org/download/<pct(identifier)>/<pct(identifier)>_archive.torrent`

Both path positions are the encoded identifier. `_archive.torrent` is a
literal suffix. Every byte outside the RFC 3986 unreserved set is
encoded. `.` and `..` are unreserved, so they are not rewritten and a
URL parser may normalise them. `xs` percent-encodes that whole URL, so
a `%` in the path is `%25` in the magnet. `<link>` and the enclosure
`url` are this URL, XML-escaped, not magnet-encoded. Enclosure `length`
stays the item size and `type` stays `application/x-bittorrent`. The
server does not fetch the file.

The URL host does not follow an overridden webseed. Mirror mode is out
of scope; a deployment that mirrors something else can empty trackers
and the webseed, and the file link stays the Archive object that
carries the metadata.

## Flags
- Absent `--torznab-archive-tracker`: `http://bt1.archive.org:6969/announce`,
  then `http://bt2.archive.org:6969/announce`.
- One or more `--torznab-archive-tracker` values replace that list.
  Empty and whitespace-only values are dropped, so a sole empty value
  clears it.
- `--torznab-webseed` defaults to `https://archive.org/download/`.
  Empty or whitespace-only omits `ws`. Any other value is used as given.
- `--torznab-tracker` is unchanged as a repeatable extra list, appended
  after the Archive list. Empty values are dropped.

## What stays
Caps, category mapping, paging, truncation headers, pubDate, omitted
seeders and peers, and the JSON record are unchanged.
