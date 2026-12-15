# HTTP handoff to .8 / .9 / .10

Implementation: `crates/index-server/src/library/http.rs` (public wire types),
`crates/index-server/src/search.rs` (dispatch, exact and hall precedence).
Tests: `crates/index-server/tests/library_http.rs`.
Actual example: `example-response.json`. Contract: `specs/serve-http/spec.md`.

For .8:
- Send `mode=library` explicitly; old servers may ignore it, so verify the echo.
- JSON 503 `library_unavailable` is an outage, never zero results. Title retry
  removes mode/year/language/identity, resets offset=0, and discloses lost filters.
- Exact plus library:null means year/language were not applied. Hall/empty
  responses also use library:null and keep existing behavior.
- `records` alone supplies title, identity, infohash, size, type, collections and
  download links. Join unsigned context by identifier; render creators/terms as text.
- Keep policy/generation/page_identity together. Send identity on subsequent
  pages; generation truncation restarts offset zero. Busy/budget discard the
  list; depth has real totals but no page. Drops do not alter index totals, so
  use offset/total rather than returned length to decide if more pages exist.
- Keep All and every hall navigable even when a count is missing. Missing is
  not zero; filtered totals cannot be displayed as an All count.

For .9/.10:
- Omit unused year/language parameters. Blank values and empty language-list
  items return 400. Count the 32-item bound before deduplication.
- Type echo: null for absent/blank/all, "" for unclassified, otherwise trimmed.
  Raw decoded type is limited to 128 UTF-8 bytes even for exact/browse requests.
- Year echo: null or {min,max}; single years equal, open bounds close to 1/9999.
  Language echo: lowercase ordered unique code array, [] when absent.
- Dimensions AND, languages OR; unknowns fail a supplied filter. Both tiers and
  counts obey every filter. Blending uses the filtered strict count.
- No `library.facets` yet. Define self-excluding counts separately, preserve
  frozen ranking bytes, and do not promise destination totals from other filters.
- Aliases remain .9, with normalization version/rebuild checks. No filtered
  queryless browse is introduced here.

Release .11 still owes deployed gateway behavior, generation churn, conservative
lag availability and representative serving/capacity checks. No production calls
were made for this implementation.
