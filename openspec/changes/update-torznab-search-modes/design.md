# Design: update-torznab-search-modes

Author: Grok (lane builder). Direction is the campaign brief for
`indexer-8vq`: accept advertised search functions, each with its category
family. Category families are the living table in
`openspec/specs/serve-torznab/spec.md` and `torznab::categories`.

## Decisions

1. **Accept, do not un-advertise.** Caps stay as they are, including both
   `music-search` and `audio-search` with `supportedParams="q"`. The handler
   accepts `t=audio` beside the five functions it already accepts. Prowlarr
   learns music search from `audio-search`; NZBHydra calls `t=audio`.
   Dropping the element would make Prowlarr report music search unsupported.
2. **One family per typed function.** Applied with the existing
   `cat_matches` / `Filter::Categories` path, so ranked totals stay exact
   and the stale re-check uses the same predicate.

   | `t` | caps element | family when `cat` is absent |
   |---|---|---|
   | `search` | `search` | none |
   | `tvsearch` | `tv-search` | 5000 |
   | `movie` | `movie-search` | 2000 |
   | `music` | `music-search` | 3000 |
   | `audio` | `audio-search` | 3000 |
   | `book` | `book-search` | 7000 |

   Family 5000 is movies in a `TV_COLLECTIONS` collection, not every movie.
   Family 3000 is `audio` and `etree`. A movies record in a TV collection
   is in both the movie and the tv results.
3. **`cat` intersects the family.** Requested ids whose thousand is not the
   function's family are dropped. Ids that remain are the filter (so
   `t=audio&cat=3010` is family 3000, same as `cat=3010` on `t=search`).
   None remain: empty feed, `total="0"`, no truncation header, and no index
   read. `t=search` does not intersect; `cat` behaves as it does today.
4. **No new parameters.** `supportedParams` stays `q`. Extra parameters are
   still ignored. This index has titles, mediatypes and collections, not
   artist or season fields.

## One order, every path

Every accepted search function: **parse parameters (code 201 unchanged) →
load one edition → no query tokens: empty feed, nothing read → effective
category list empty: empty feed, nothing read → published reader? ranked :
scan**.

The effective list is the function family alone, the client's `cat` alone
(`t=search`), or the intersection. Ranked and scan both receive that list
as today's `cat` filter. `pubDate`, item XML, magnets and the Archive
`.torrent` link are untouched.

| Path | items | `total` | `X-Torznab-Truncated` |
|---|---|---|---|
| No tokens (`t=audio` included) | none | 0 | none |
| Family ∩ `cat` empty | none | 0 | none; index not read |
| `t=search`, no `cat` | as today | as today | as today |
| Typed function, or `t=search` with `cat` | page inside the effective families | exact on the ranked path; scan rules unchanged | unchanged |
| Ranked stale hit outside the effective families | left out, page not refilled | the index edition's filtered total | none |

True on every path: one snapshot and at most one reader; a typed function
never returns a record outside its family; `t=search` without `cat` still
returns every mediatype.

## Known costs

- `t=movie`, `t=tvsearch`, `t=music` and `t=book` without `cat` used to
  return every mediatype. Clients that send `cat` (Sonarr, Radarr, Lidarr
  via Prowlarr) already restrict. Clients that omitted `cat` and expected
  the old mix will see the family only. That is the point of the function.
- An empty `t=search` is still zero items. The latest-items feed is
  `indexer-jqr` and must not be done here.
