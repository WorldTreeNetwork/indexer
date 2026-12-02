# Design: add-serve-torznab

## Context
The index holds, per item: identifier, v1 infohash, title, size, mediatype,
collections. Nothing else: no upload date, no seeders, no file list. Title
search is `Index::search_title(q, limit)`: all query tokens must match
(lowercase alphanumeric tokens), results in identifier order, no relevance.
At full scale a common token has up to 129M postings (FACT 4), and every
Index cache miss copies and re-hashes a 256 KiB chunk (FACT 15).

## What we validate against
There is no authoritative machine-readable Torznab schema (no XSD). The
reference is the Torznab 1.3 specification prose
(torznab.github.io/spec-1.3-draft, `torznab:attr` namespace
`http://torznab.com/schemas/2015/feed`) and the elements Prowlarr's and
Jackett's Torznab parsers read. Tests parse every response with a real XML
parser and assert that shape (below). The report says "shape-checked against
the spec prose and client parsers", not "schema-valid".

## Endpoint
`GET /api` with query parameters. Every response is XML, HTTP 200 (the
Newznab convention: errors are an `<error>` document, which is what clients
parse), except a request the HTTP layer itself rejects.

| `t` | Meaning |
|---|---|
| `caps` | capabilities document |
| `search` | free-text search on `q` |
| `tvsearch`, `movie`, `music`, `book` | same as `search`; only `q` is honoured, other params (season, ep, imdbid, artist, …) are ignored because the index has titles only |
| missing | `<error code="200" description="Missing parameter (t)"/>` |
| anything else | `<error code="202" description="No such function"/>` |

Parameters: `q`, `cat` (comma list of ids), `offset` (default 0), `limit`
(default 50, max 100), `apikey` (accepted, ignored), `extended` (ignored: all
attributes are always emitted). A non-numeric `offset`/`limit`/`cat` → error
201 "Incorrect parameter". Error codes per the spec: 200 missing, 201
incorrect, 202 no such function, 900 unknown error (index fault).

## Caps

```xml
<?xml version="1.0" encoding="UTF-8"?>
<caps>
  <server version="1.0" title="index-server" strapline="Internet Archive torrent index"/>
  <limits max="100" default="50"/>
  <searching>
    <search available="yes" supportedParams="q"/>
    <tv-search available="yes" supportedParams="q"/>
    <movie-search available="yes" supportedParams="q"/>
    <music-search available="yes" supportedParams="q"/>
    <audio-search available="yes" supportedParams="q"/>
    <book-search available="yes" supportedParams="q"/>
  </searching>
  <categories>
    <category id="2000" name="Movies"/> <category id="3000" name="Audio"/>
    <category id="4000" name="PC"/> <category id="5000" name="TV"/>
    <category id="7000" name="Books"/> <category id="8000" name="Other"/>
  </categories>
</caps>
```

## Categories (IA mediatype → Newznab)

| IA mediatype | Category |
|---|---|
| `movies` | 2000 Movies; also 5000 TV when a collection is one of `tvarchive`, `television`, `tvnews`, `classic_tv` |
| `audio`, `etree` | 3000 Audio |
| `software` | 4000 PC |
| `texts` | 7000 Books |
| `image`, `data`, `web`, `collection`, `account`, anything else | 8000 Other |

Items carry top-level categories only (the index does not know quality or
format). `cat` filtering matches by family: a requested id `c` matches an
item category `k` when `c / 1000 == k / 1000`, so Sonarr's `5030,5040` match a
5000 item and Radarr's `2040` matches a 2000 item. No `cat` = no filter.
Ids that are not numbers → error 201; unknown numeric ids simply match nothing.

## Search response

```xml
<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom" xmlns:torznab="http://torznab.com/schemas/2015/feed">
<channel>
  <title>index-server</title><description>Internet Archive torrent index</description>
  <torznab:response offset="0" total="N"/>
  <item>
    <title>…</title>
    <guid isPermaLink="true">https://archive.org/details/{identifier}</guid>
    <comments>https://archive.org/details/{identifier}</comments>
    <link>magnet:?…</link>
    <pubDate>RFC 2822 date</pubDate>
    <size>…</size>
    <description>Internet Archive item {identifier}; mediatype {m}; collections {c,…}</description>
    <category>2000</category>
    <enclosure url="magnet:?…" length="{size}" type="application/x-bittorrent"/>
    <torznab:attr name="category" value="2000"/>   (one per category)
    <torznab:attr name="size" value="…"/>
    <torznab:attr name="infohash" value="{40 lowercase hex}"/>
    <torznab:attr name="magneturl" value="magnet:?…"/>
    <torznab:attr name="downloadvolumefactor" value="0"/>
    <torznab:attr name="uploadvolumefactor" value="1"/>
  </item>
</channel>
</rss>
```

Field decisions:
- **title**: the record title; the identifier when the title is empty.
- **magnet**: `magnet:?xt=urn:btih:{40 lowercase hex}&dn={title, percent-encoded}`
  then `&tr={url}` for each configured tracker (`Config.torznab.trackers`,
  default empty). serve-tracker (indexer-7kz.4) sets it to this server's
  announce URL.
- **pubDate — no upload date exists in the index.** We emit the manifest's
  `created_unix` (the time this index snapshot was signed), formatted RFC 2822
  in GMT, for every item. It is a true date about the data the server is
  serving, not the item's upload date; clients such as Sonarr/Radarr reject
  items without a pubDate, so omitting it would make the indexer unusable
  for them. It is stated in the description of the channel ("pubDate is the
  index snapshot time") and here. Clients' "age" will read as the snapshot
  age.
- **seeders / peers / grabs: omitted.** The index has no swarm data; inventing
  a number would mislead ranking. Clients treat absent seeders as unknown.
  serve-tracker may add its own swarm counts in a later change.
- **downloadvolumefactor 0 / uploadvolumefactor 1**: there is no ratio
  economy (public torrents); emitted so clients do not assume private-tracker
  defaults.
- **size**: IA `item_size` in bytes as stored.
- **guid/comments**: the item's archive.org page (unique per identifier).
- Text is XML-escaped (`& < > " '`); characters not allowed in XML 1.0
  (controls other than tab, LF, CR; U+FFFE/U+FFFF) are dropped.

## Bounds on one request

- **Empty query** (`q` absent, blank, or with no alphanumeric token): no
  index work at all; a valid feed with zero items and `total="0"`. Clients
  use this to test the indexer and to poll RSS. Known consequence: indexer
  tests that require at least one result (Sonarr's "no results" warning)
  warn; a "latest items" feed needs an enumeration API index-format does not
  have (out of scope, follow-up).
- **Window**: `offset + limit ≤ max_window` (default 1000). The search asks
  `search_title(q, n)` for `n = offset + limit + 1` (no `cat`) or
  `n = max_window` (with `cat`, so filtering has records to choose from),
  filters by category, then returns `[offset, offset + limit)`. `offset ≥
  max_window` returns zero items.
- **total** = the number of matching (category-filtered) records found within
  the scanned window. It is exact when the scan ended before `n`, otherwise a
  lower bound (one more than the last returned position when more exist), so
  clients that page until fewer than `limit` items come back stop correctly.
- **Chunk budget**: each search may cause at most `search_budget_chunks`
  (default 128, i.e. 32 MiB hashed at 256 KiB) Index cache misses. The
  `PackSource` counts misses in a thread-local budget set by the search for
  the blocking thread running it, and fails the read once it is spent. A
  search over budget returns a valid feed with zero items, `total="0"`, and
  the HTTP header `X-Torznab-Truncated: budget`, and is logged. Rationale: an
  error code makes Prowlarr mark the whole indexer failing and back off all
  queries; zero results only affect this one over-broad query.
- **Directories are pre-loaded at adoption** (startup and every reload): the
  snapshot runs one infohash probe that loads every segment directory into
  the Index before it is published, so directory loads never count against a
  search's budget and the first search after a swap is not penalised. This
  adds ~one directory plus one hash block read per segment to adoption.
- **Concurrency**: at most `max_concurrent_searches` (default = available
  parallelism) searches run on the blocking pool at once; further searches
  wait their turn on an async semaphore (no blocking-pool exhaustion).
- An index fault other than the budget (decode, corrupt chunk) → `<error
  code="900">`.

## Plug-in (per add-serve-http design)

- `src/torznab.rs`: `pub fn routes() -> Router<AppState>`; one `.merge` line in
  `app::router`.
- `Config.torznab: torznab::TorznabConfig { trackers: Vec<String>,
  max_window: usize, search_budget_chunks: u32, max_concurrent_searches: usize }`
  with `Default`, set in `Config::new`.
- `cli::ServeArgs` flattens `torznab::TorznabArgs`: `--torznab-tracker <url>`
  (repeatable), `--torznab-max-window`, `--torznab-search-budget-chunks`,
  `--torznab-max-concurrent-searches`.
- The semaphore and config live in `AppState` (one extra field set from
  `Config` at `start`), so handlers reach them through `State<AppState>`.
- `state.rs` gains the thread-local chunk budget used by `PackSource` and the
  directory pre-load at adoption.
