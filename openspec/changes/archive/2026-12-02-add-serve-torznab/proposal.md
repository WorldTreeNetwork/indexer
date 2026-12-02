# add-serve-torznab

> **ACTIVE BUILD**

## Why
Torrent clients and their automation (Prowlarr, Jackett-style aggregators,
Sonarr, Radarr, Lidarr) find torrents through the Torznab API. Serving the
index as Torznab lets them search the Internet Archive's ~129M torrents by
title from the same `index-server` binary that already serves the chunks and
point lookups (indexer-7kz.7), and hand users magnet links they can open in
any BitTorrent client.

## What
- A `torznab` module in `crates/index-server` mounted at `GET /api` (the
  Torznab endpoint path clients default to), with `t=caps` and `t=search`
  (plus `tvsearch`, `movie`, `music`, `book` answered as `q`-only searches).
- Results come from `Index::search_title`, one RSS 2.0 item per visible
  record, with a magnet link built from the v1 infohash, the title as `dn`
  and a configurable tracker list (empty by default; serve-tracker fills it).
- IA mediatype → Newznab category table; `cat` filtering by category family.
- Explicit per-request limits: a result window cap, a per-search budget of
  chunk reads from the packs, limits on executing and queued searches, and
  an empty query that does no index work. Work on already-cached chunks is
  not limited (steer.md DECISION 5; tight bound is follow-up `indexer-pb1`).
- `apikey` accepted and ignored (accounts/auth are a non-goal).
- Capability `serve-torznab` (ADDED).

## Impact
- Capabilities: ADDED `serve-torznab`
- ADRs: none (design.md records field mapping and bounds)

## User journey & surfaces
No new UI because the outcome is an API. An operator adds a "Generic
Torznab" indexer in Prowlarr (or any Torznab client) with URL
`http://host:8080`, API path `/api` and any API key. Working: caps load and a
title search returns items with magnet links. Empty: a query with no match,
or an empty query, returns a valid feed with zero items, so a client "test"
action that requires results reports "no results" (not verified by running
a client; see design "Empty query").
Failed: a malformed parameter returns a Torznab `<error>` element; an index
fault returns error 900. Off: the server is down; the client marks the
indexer failing.

## Out of scope
- Seeders/peers counts (no swarm data in the index; serve-tracker may add
  its own swarm counts later, indexer-7kz.4).
- Season/episode, IMDb/TVDB id, artist/album filtering (the index has
  titles only).
- Relevance ranking, prefix or fuzzy search (index-format contract).
- A "latest items" feed for empty queries (needs an index-format
  enumeration API; follow-up `indexer-jqr`).
- A tight CPU bound on search (index-format API; follow-up `indexer-pb1`).
- `.torrent` download proxying (`t=get`).
- Search UI, API keys.

## Preparation note (2026-12-01)
- Upstream: indexer-7kz.7 serve-http landed 21b5ef7 (this builder; bead
  closed; advise accept r3); indexer-7kz.1 index-format landed fecf61f.
- Anchors: `crates/index-server/src/{app,config,cli,state}.rs` plug-in
  points (root bead FACT 13); `Index::search_title` streams a per-segment
  posting intersection in identifier order and has no work bound
  (`crates/index-format/src/index.rs`); each Index cache miss copies and
  re-hashes one chunk (FACT 15).
- Outcome: new node, contract written against the landed API; no
  index-format change needed (the pack-read budget is enforced at the chunk source).
- Authority: ORCHESTRATE grant on indexer-7kz; node is dependency-ready
  (indexer-7kz.7 closed), so ACTIVE BUILD.
