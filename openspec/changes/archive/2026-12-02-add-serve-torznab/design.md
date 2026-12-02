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
oracle is three pinned texts, used as **shape checks**, not as executed
client parsers:

1. RSS 2.0 (rssboard.org/rss-specification): `rss@version="2.0"`, one
   `channel` with required `title`, `link`, `description`; each `item` has a
   `title` or `description`; `enclosure` has `url`, `length`, `type`.
2. Torznab 1.3 draft (torznab.github.io/spec-1.3-draft): caps elements
   (`server`, `limits`, `searching/*@available,@supportedParams`,
   `categories/category@id,@name`); namespace
   `http://torznab.com/schemas/2015/feed`; `torznab:response@offset,@total`;
   `torznab:attr@name,@value` with `size` and `category` required, several
   `category` attrs allowed; `<error code description>` codes.
3. Prowlarr `src/NzbDrone.Core/Indexers/Definitions/Torznab/TorznabRssParser.cs`
   at commit `2d6c818aec2d35cd91d7ed6537396edeb907ce5e` (2024-06-26): reads
   `error@code/@description` (100–199 = auth), `torznab:attr` `size`,
   `category` (list, falling back to `<category>` elements), `infohash`,
   `magneturl`, `seeders`/`peers` (optional), `downloadvolumefactor` /
   `uploadvolumefactor` (default 1), and enclosure URLs through its base RSS
   parser.

Tests parse every response with a real XML parser (roxmltree) and assert
exactly these elements and attributes, the q-only capability declarations
and the pubDate policy. No client (Prowlarr, Jackett, Sonarr, Radarr) is
executed; the report says "shape-checked against the RSS 2.0 spec, the
Torznab 1.3 draft and Prowlarr's parser at 2d6c818", never "schema-valid" or
"compatible with client X".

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
item category `k` when `c / 1000 == k / 1000`, so `5030,5040` match a 5000
item and `2040` matches a 2000 item. Requested ids are ORed; an item is
emitted once however many of its categories match. Family matching ignores
whether `c` is a recognised subcategory: `2999` matches family 2000; an id
whose family has no items here (e.g. `6000`, `100001`) matches nothing. No
`cat` = no filter. A `cat` element that is not a u32 → error 201.

## Search response

```xml
<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom" xmlns:torznab="http://torznab.com/schemas/2015/feed">
<channel>
  <title>index-server</title>
  <link>https://archive.org/</link>
  <description>Internet Archive torrent index. pubDate is the index snapshot time, not the item upload date; seeders and peers are unknown and omitted.</description>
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
  in GMT, for every item, taken from the same snapshot as the records (one
  `Arc<Snapshot>` per request). It is a true date about the data served, not
  the item's upload date; it is disclosed in the channel description and
  here. Clients' "age" reads as the snapshot age and refreshes with every
  new manifest. A `created_unix` past 9999-12-31T23:59:59Z is clamped to that
  instant (formatting never panics). We emit a date rather than omit it
  because RSS consumers commonly require one; that is a judgement, not a
  verified client behaviour.
- **seeders / peers / grabs: omitted.** The index has no swarm data; inventing
  a number would mislead ranking. Prowlarr's parser treats them as optional.
  serve-tracker may add its own swarm counts in a later change.
- **downloadvolumefactor 0 / uploadvolumefactor 1**: there is no ratio
  economy (public torrents); emitted so clients do not assume private-tracker
  defaults.
- **size**: IA `item_size` in bytes as stored.
- **guid/comments**: the item's archive.org page (unique per identifier).
- Text is XML-escaped (`& < > " '`); characters not allowed in XML 1.0
  (controls other than tab, LF, CR; U+FFFE/U+FFFF) are dropped.

## Bounds on one request

### Parameters and paging
- `limit`: absent → 50; `0` → zero items; above 100 → 100. `offset`: absent →
  0. Each must parse as an unsigned 64-bit decimal, else error 201
  (negative, non-numeric and overflowing values included). Arithmetic is
  saturating; nothing panics.
- `q`: tokenized with the index tokenizer. No token (absent, blank,
  punctuation only) → the empty-query answer below. More than 16 distinct
  tokens → error 201 (bounds the number of posting streams).
- **Output window**: positions `[offset, min(offset + limit, max_window))` of
  the category-filtered candidate list (default `max_window` 1000). The last
  page is clamped, not rejected. `offset ≥ max_window` → no index work, zero
  items, `total="0"`, header `X-Torznab-Truncated: window`.
- **Candidate scan**: `search_title(q, n)` with `n = min(offset + limit,
  max_window) + 1` without `cat`, or `n = max_window + 1` with `cat`. The last
  of the `n` records is a lookahead: it is removed before category filtering
  and slicing, never emitted, and only proves the scan was cut short.
- **Safe arithmetic.** `max_window` is clamped to `[1, 100_000]` when the
  runtime is built, so `max_window + 1` cannot overflow and saturation can
  never turn the last eligible candidate into the lookahead. `offset` above
  `usize::MAX` is treated as `usize::MAX` (beyond the window). Sums use
  saturating addition; the queue default is `max_concurrent × 4` with
  saturating multiplication.
- **total**: `m` = number of category-matching records among the candidates.
  If fewer than `n` candidates came back, the scan was complete and `m` is
  exact. Otherwise `m` is a lower bound, the response carries
  `X-Torznab-Truncated: window`. Without `cat` the lookahead record is a
  further match and is counted, so `total = m + 1 > min(offset + limit,
  max_window)` and a client paging until it gets fewer than `limit` items
  asks again (and then receives the window header at `offset ≥ max_window`). With `cat`
  the candidate prefix may hold fewer matches than exist further on (a
  selective category beyond the first `max_window` title matches is not
  found); the header discloses that the answer is a bounded prefix, not the
  complete set.

### Empty query
No index work at all; a valid feed with zero items and `total="0"`. Clients
use it to test the indexer and to poll RSS. Consequence: client "test"
actions that require at least one result report "no results" for this
indexer (not verified by running a client); a latest-items feed needs an
enumeration API index-format lacks (out of scope, follow-up `indexer-jqr`).

### Work envelope (steer.md DECISION 5)
What is bounded, and by which knob:

1. **Pack reads per search (enforced).** A search may cause at most
   `search_budget_chunks` (default 128 = 32 MiB at 256 KiB) chunk reads from
   the packs, i.e. Index cache misses, each of which copies and re-hashes one
   chunk (FACT 15). `PackSource` counts them in a thread-local budget that
   the blocking closure installs and an RAII guard restores on exit or
   unwind. Over budget → a valid feed with zero items, `total="0"`, header
   `X-Torznab-Truncated: budget`, logged. This is an incomplete answer by
   policy, not a zero-match result: an error code would make Prowlarr mark
   the whole indexer failing (codes ≥ 200 throw in its parser).
2. **Output window** (above): at most `max_window` candidates plus one
   lookahead are requested from `search_title`.
3. **Executing and queued searches** (below).

**Not bounded by these knobs.** Work on chunks already in the shared Index
cache costs no budget (`Index::fetch` returns hits before calling the
source). That includes: decoding cached posting and record chunks; every
shadowed candidate `SegMatches::next` materializes and checks before it
finds a visible record (unbounded by `n` when newer segments shadow many
older matches); priming every segment's streams and advancing the winning
stream; and chunks that other requests — later searches and the unbudgeted
point lookups — put into the cache while this search runs. This work can
scale with the size of the served index. No CPU or time bound is claimed and
no timeout interrupts synchronous index work. A tight bound needs an
index-format API that counts every chunk visit and returns partial results:
follow-up `indexer-pb1` (`search_title_bounded(q, limit, max_chunk_visits)`).
Load-harness (indexer-7kz.5) measures actual search cost.

### Concurrency and admission
- At most `max_concurrent_searches` searches execute on the blocking pool.
  The permit is an owned semaphore permit moved **into** the blocking
  closure, so it is released only when the index work actually ends, even if
  the HTTP request was cancelled meanwhile.
- At most `max_queued_searches` (default 4 × concurrency) wait for a permit;
  a search beyond that gets zero items, `total="0"` and
  `X-Torznab-Truncated: busy` at once (same reasoning as the budget).
- `max_concurrent_searches` must be ≥ 1: the CLI rejects 0 and `Config`
  values of 0 are treated as 1.
- Budget exhaustion is recorded by the guard for the closure that ran it and
  reset on exit, so a pool thread reused after a failed or exhausted search
  starts clean; other index faults (decode, corrupt chunk) → error 900.

### Directory pre-load
At adoption (startup and each reload) the snapshot runs
`find_by_infohash(&[0; 20])` before publication, so later lookups and
searches usually find every segment directory already decoded. Honest cost:
per segment it loads the directory, scans the hash blocks whose fences cover
the 8-byte prefix `0…0`, and materializes every record whose infohash shares
that 8-byte prefix before comparing the full 20 bytes (normally none). The
first error stops the probe: later segments' directories then stay lazy, and
their first load is charged to whichever lookup or search needs it.
Failure is logged and adoption proceeds; HTTP point lookups that hit the
failure answer 500 (serve-http policy) and `/api` answers error 900. No
adoption-time cost guarantee is made. It is not budgeted.

## Plug-in (per add-serve-http design)

- `src/torznab.rs`: `pub fn routes() -> Router<AppState>`; one `.merge` line in
  `app::router`.
- `Config.torznab: torznab::TorznabConfig { trackers: Vec<String>,
  max_window: usize, search_budget_chunks: u32, max_concurrent_searches: usize,
  max_queued_searches: usize }`
  with `Default`, set in `Config::new`.
- `cli::ServeArgs` flattens `torznab::TorznabArgs`: `--torznab-tracker <url>`
  (repeatable), `--torznab-max-window`, `--torznab-search-budget-chunks`,
  `--torznab-max-concurrent-searches` (≥ 1), `--torznab-max-queued-searches`.
- Follow-ups (filed by the orchestrator): `indexer-pb1` bounded search API in
  index-format; `indexer-jqr` latest-items feed for an empty query.
- The semaphore and config live in `AppState` (one extra field set from
  `Config` at `start`), so handlers reach them through `State<AppState>`.
- `state.rs` gains the thread-local chunk budget used by `PackSource` and the
  directory pre-load at adoption.
