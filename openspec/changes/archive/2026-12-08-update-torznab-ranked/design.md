# Design: update-torznab-ranked

Author: Sonnet 5.5 (lane builder). Direction: `steer.md`. The ranked index,
its readers and its stale-hit rules are `add-ranked-title-search` (design
decisions 5 to 10); this change adds a second caller.

## Decisions

1. **One ranked execution path.** Admission, the blocking closure that owns
   the permit, the query, hydration inside one chunk budget and the
   `Hydrating` test hook move out of `search.rs` into one function that both
   `/v1/search` and Torznab call. Each caller passes its filter and maps the
   outcome (page, busy, budget, shutting down, error) to its own response.
2. **Filter.** The query takes no filter, one mediatype (`/v1/search`) or a
   set of category families (Torznab). A filter never changes a score, so
   Torznab order equals `/v1/search` order. The same filter is applied again
   to each hydrated record (the stale rule): for Torznab that re-check is
   `cat_matches(requested, categories(record))`.
3. **Category families** (thousands of each requested `cat`; any of them):

   | family | index filter |
   |---|---|
   | 2 | mediatype `movies` |
   | 3 | mediatype `audio` or `etree` |
   | 4 | mediatype `software` |
   | 5 | mediatype `movies` and a collection in `TV_COLLECTIONS` |
   | 7 | mediatype `texts` |
   | 8 | mediatype none of `movies`, `audio`, `etree`, `software`, `texts` |
   | other | nothing |

   No `cat` (or an empty list) is no filter. `categories()` stays the one
   source for item attributes. A test builds records over every mediatype
   in the table plus an empty and an unknown one, with and without each TV
   collection, and requires the index filter and `cat_matches` over
   `categories()` to select the same identifiers for every family.
4. **Torznab needs no counts.** It collects the page and the filtered total
   only, not the per-mediatype counts.
5. **Matching** is the ranked analyzer. The 16-term limit is still checked
   first, on `tokenize`, as today. A `q` with tokens but no analyzed term
   gives zero items and `total="0"`.

## One order, every path

Every `q` function: **parse parameters (code 201 errors unchanged) → load one
`Edition` → no tokens: empty feed, nothing read → published reader? ranked :
scan**.

Ranked: **admit → (query → hydrate and re-check → release permit) on one
blocking thread → feed**. `pubDate` and records come from the edition's
snapshot. The scan code is unchanged, on the same snapshot.

| Path | items | `total` | `X-Torznab-Truncated` |
|---|---|---|---|
| Empty query | none | 0 | none |
| Ranked, in depth (`limit=0` included) | page, stale hits dropped | exact in index edition, with `cat` | none |
| Ranked, `offset + limit` over depth | none | same exact | `depth` |
| Ranked, queue full | none | 0 | `busy` |
| Ranked, chunk budget spent | none (partial discarded) | 0 | `budget` |
| Ranked, query or record read failure | Torznab `error` 900 | — | — |
| Shutting down | `error` 900 | — | — |
| No reader, or `--search off` | as today | as today | as today |

True on every path: one snapshot and at most one reader per request; the
permit is held until the request's index work ends.

## Known costs and risks

- **Cold pages can spend the budget.** A ranked page is scattered over the
  identifier space. Each record not yet cached costs at least one chunk
  read, and one more for every newer delta segment covering its identifier.
  At `limit=100` (the advertised maximum) with delta segments installed, the
  default budget of 128 can be exceeded, giving `budget` and no items where
  the scan might have answered. This is the specified budget rule, shared
  with `/v1/search`; changing it is not part of this change. Not measured on
  the production catalogue.
- Category filters (5 and 8 especially) were not measured at 129M. The
  fields are already indexed, so no index format change or rebuild.
- `total` can exceed what can be paged: beyond the depth there are no items.

## Unverified hypotheses

None.
