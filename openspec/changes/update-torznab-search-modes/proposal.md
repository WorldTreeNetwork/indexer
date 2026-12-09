# update-torznab-search-modes

> **ACTIVE BUILD**

**Rigor:** architecture

Bead: `indexer-8vq`. Authority: GRANT on `indexer-a16` (human, 2026-12-08:
orchestrate the open beads). This node is inside that goal. Bounds: no
production writes, no push from this lane, no item-link change.

## Preparation

Upstream: living `openspec/specs/serve-torznab/spec.md` at the tree this
change was opened against; handler `crates/index-server/src/torznab.rs`
(`caps_xml` advertises `audio-search`, `api` accepts `search`, `tvsearch`,
`movie`, `music`, `book`). Prowlarr develop reads `audio-search` (not
`music-search`) into music-search params and sends `t=music` only when
artist or album is advertised; with `supportedParams="q"` it falls back to
`t=search`. NZBHydra2 names the audio function `t=audio`. Outcome: revised.
The bead allowed "alias of music, or drop `audio-search`". The campaign
brief prefers accepting every advertised function, with that function's
category family. No new dependency and no format change, so the old
"alias with no family" reading is not what gets built.

## Why

The caps document says audio search is available, and `t=audio` is rejected
with error 202. The other advertised functions are accepted but search every
category, so a movie or audio query is not actually that kind of search.

## What

- Accept `t=audio`. Keep advertising `audio-search` and `music-search`.
- Each typed function restricts matches to one category family, the same
  thousand-match as `cat`: `tvsearch` 5000, `movie` 2000, `music` and
  `audio` 3000, `book` 7000. `t=search` stays unscoped.
- A client `cat` is kept only where it is in that family. None left: a
  valid empty feed, and the index is not read.
- Still `q` only. Season, episode, ids, artist and album stay ignored.
- Capability touched: `serve-torznab`.

## Impact

- Capabilities: serve-torznab MODIFIED 2 (Torznab capabilities; Title search
  with magnet results).
- ADRs: none. Category families stay the table already in the living spec.
- Item links, magnets and caps category ids are unchanged.

## User journey & surfaces

No new UI because Prowlarr, NZBHydra and other Torznab clients already call
`GET /api`. A client that sends `t=audio` gets a feed of audio instead of
error 202. A client that sends `t=movie` or `t=tvsearch` without `cat` gets
that family instead of every mediatype. `t=search` with a `q` is unchanged.
Empty `t=search` is unchanged here (bead `indexer-jqr`).

## Out of scope

- An empty `t=search` latest-items feed (`indexer-jqr`).
- Artist, album, author, season, episode or id query parameters.
- Dropping `audio-search` from caps.
- Item rendering, Archive links, magnets (`update-torznab-archive-links`).
- `/v1/search`.
