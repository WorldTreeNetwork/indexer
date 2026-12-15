# Design: add-library-search

Initial protocol architecture draft by Fable 5.2 (protocol blast, medium) for
`indexer-2h4.7`. Reconciled by Codex driver under orchestrator Decisions 7/8. Final author vendor OpenAI; Fable draft attribution retained. Proposal banner controls activation.

## Inputs and scope

Read against: root `indexer-2h4` (STEER, Decisions 5 and 6, FACTs 1 to 11),
node `.7`, living `serve-http` ("Title search as JSON", "Ranked title index"),
ADR-004 and ADR-006, the in-flight `add-library-index` and
`add-library-ranking` deltas, and the code as it stands in
`crates/index-server/src/search.rs`, `ranked/exec.rs`, `library/mod.rs`,
`library/schema.rs` and `library/ranking.rs`.

In scope: the HTTP contract of `GET /v1/search?mode=library`, its execution
path, and the handoff to `.8` (website results) and `.9` (facets, aliases).

Out of scope: any frontend, alias expansion, per-facet counts, a library mode
on Torznab, ranking policy changes, signed-format changes, deployment and
production measurement (`.11`).

Three facts from the code that bound the design:

- `QueryReader::rank` returns identifiers, not document addresses, and
  `policy-freeze.json` pins the SHA-256 of `library/ranking.rs`. This change
  SHALL NOT edit that file. Anything `rank` does not return is derived beside
  it (see Decision 7).
- `rank` applies every supplied filter, including mediatype, to both tiers,
  and decides blending from the filtered strict count. Its `counts` therefore
  describe the filtered match set (see Decision 9 and Fork 1).
- `Reader::acquire` borrows the reader and checks compatibility, source state
  and lag with the clock at call time. It reports failure as an untyped
  error; this change may add a typed reason beside it without changing any
  check.

## Decision 1: opt-in by `mode`, defaults untouched

`mode` is a new query parameter of `GET /v1/search` only.

| `mode` | Behaviour |
| --- | --- |
| absent, empty, `title` | Exactly the living "Title search as JSON" behaviour. The response has the ten existing keys and no others. `year`, `language` and `identity` are ignored like any unknown parameter today. |
| `library` | This design. |
| anything else | 400 `{"error": "mode must be title or library"}`. |

Torznab does not read `mode` and never reads `Edition.library`. A server
without `--library` answers default-mode requests byte for byte as it does
now. The website asks for `mode=library` itself (`.8`); the server never
picks library ranking for a client that did not ask.

The reverse also holds: a `mode=library` request is never answered by title
ranking or the title scan. There is no silent server-side fallback.

Testable: for a fixed data directory, every default-mode `/v1/search` and
Torznab response is identical with the library configured, unconfigured,
building, published and withdrawn.

## Decision 2: precedence inside library mode

Steps run in this order. The first one that applies answers.

1. **Parameter validation**, all 400 with a JSON `error`: `offset`, `limit`
   and the 16-token bound as today; `mode`; `year` and `language` syntax
   (Decision 8). For every mode=library request validate decoded raw `type` before trimming/alias conversion, at most 128 UTF-8 bytes, before exact, hall, empty or rank (orchestrator Decision 9). All library validation 400s and unknown-mode 400 use no-store.
2. **One edition.** Load one `Edition` before admission. Its snapshot and its
   library reader are the only ones this request uses.
3. **Exact lookups**, unchanged: 40 hex digits resolve by infohash, one token
   equal to a visible identifier resolves to that record. `type` applies as
   today. `year` and `language` are not applied and no library reader is
   needed, so exact lookups keep working through a library outage. Response:
   existing fields, `mode: "library"`, `library: null`.
4. **No query tokens** (`index_format::tokenize(q)` is empty after an exact
   miss):
   - with `year` or `language` supplied: 400
     `{"error": "year and language filters need a query"}`. The library index
     has no browse order, and answering with an unfiltered hall or with zero
     records would both misreport the filter.
   - otherwise the living hall and empty rules apply unchanged (`type` alone
     browses the hall through `execute_by_edition`). Response: existing
     fields, `mode: "library"`, `library: null`.
5. **Library ranking** for a query with one or more tokens. Decisions 3 to 9.

A token that `tokenize` keeps and library analysis drops still takes step 5
and returns an empty library answer. It never browses a hall, matching the
living "analyzer-dropped token" scenario.

## Decision 3: the unavailable signal and title retry

Library ranking is unavailable when the request's edition has no library
reader, or when `acquire` refuses it. The answer is:

```
HTTP/1.1 503 Service Unavailable
x-manifest-sequence: 4812
cache-control: no-store
content-type: application/json

{
  "error": "library_unavailable",
  "mode": "library",
  "reason": "not_ready",
  "retry": "title"
}
```

- `error: "library_unavailable"` is the discriminator. The existing 503
  (`shutting down`, plain text) has no JSON body, so the two cannot be
  confused.
- `reason` is a closed advisory set: `not_configured` (no `--library`),
  `not_ready` (no reader in this edition: first build, withdrawn by a rollup
  or incompatible composition) and `stale` (acquisition refused: lag expired,
  source unvalidated, conflicting or incompatible). Clients SHALL treat all
  three alike. It exists for logs and for `.11`.
- `retry: "title"` means: the same request without `mode`, `year`,
  `language` and `identity`, resetting `offset` to 0, is a valid title search. The client decides
  whether to send it and must tell the reader that it is a title search and
  that year and language were not applied.
- No `Retry-After`: a rebuild has no promised duration (ADR-006).
- The body has no `records`, `total` or `counts`. An outage cannot be parsed
  as zero matches.

It is distinct from the three incomplete answers that stay 200 with
`truncated` (`busy`, `budget`, `depth`) and from a genuine empty result (200,
`total: 0`, `library` present, `truncated: null`).

Where it is decided: reader presence is checked before admission and costs no
permit. `acquire` runs once inside the admitted blocking closure, immediately
before ranking, against the edition's own snapshot. A request that acquired
within lag finishes on that reader; it is not re-checked per hit.

## Decision 4: paging identity is policy plus generation

A library answer carries `library.policy` (`library-ranking/1`),
`library.generation` (the immutable build id of the reader) and
`library.page_identity`, an opaque string the server derives from both.
Order is a function of query, filters, policy and generation only, so two
pages with the same identity concatenate without duplicates or gaps
(`add-library-ranking`, "Bounded deterministic library pages").

The hydrating snapshot is not part of the identity. It can advance between
pages and only causes drops, exactly as in title search.

The client may send `identity=<page_identity>` back. The server checks it
before admission against the edition's reader and the compiled policy:

- absent: no check. First pages and shared deep links work.
- equal: normal answer.
- different: 200, no records, `total: 0`, empty `counts`,
  `truncated: "generation"`, and `library` carrying the current `policy`,
  `generation` and `page_identity` with zero tier totals and empty `context`.
  No permit is taken and nothing is ranked. The client restarts at offset 0.

A source rollback that republishes a retained generation keeps its build id
(ADR-006), so the identity is the same and so is the order. A policy change
is a code change and changes the identity for every generation.

## Decision 5: shared admission, depth and chunk limits

Library ranking uses the limits that exist. It adds no second pool.

- **Admission.** The same `torznab().admit()` permits and queue as the scan,
  ranked title search and Torznab. The permit is held through acquisition,
  ranking, hydration and explanation, inside one blocking closure, and is
  kept if the client disconnects. A refusal is 200, no records,
  `truncated: "busy"`, `library: null`.
- **Chunk budget.** Every pack read for a page record counts against the one
  `search_budget_chunks` budget of the request. Exhaustion is 200, no
  records, `truncated: "budget"`, `library: null`; partial pages are
  discarded.
- **Depth.** The limit is the smaller of `--search-max-depth` and the
  policy's 10,000. Past it (or on overflow) the handler asks `rank` for
  offset 0, limit 0, and answers with no records, exact totals and counts,
  and `truncated: "depth"`.
- **Page size.** `offset` defaults to 0; `limit` defaults to 25 and is capped
  at 100, as today.
- **Query bounds.** The handler refuses, as 400, everything `rank` would
  reject, so a client cannot turn a policy bound into a 500: more than 16
  `tokenize` tokens (existing), more than 16 analyzed terms (checked with
  the edition's reader before admission), `q` over 4096 bytes, and the
  filter bounds of Decision 8.
- **Work per request.** At most six index searches in `rank`, then for each
  of at most 100 page records one pack lookup, one identifier lookup, one
  stored-document read and at most 16 × 6 postings probes. This is a bound,
  not a capacity claim. Load behaviour belongs to `.11`.

A failure to read or decode a served record, or a library index error, is a
500 JSON error, never a dropped match.

## Decision 6: stale readers, lag and history (Decisions 5 and 6, ADR-006)

Nothing in ADR-006 is relaxed.

- A reader reaches a request only through `Edition.library`, which every
  composition already filters by Paired or proven Ancestor catalogue proof.
- The request calls `acquire` on that reader with the same edition's
  snapshot. Lag is enforced there with the conservative persisted
  build-start origin. The handler keeps no reader, guard or freshness flag
  across requests and has no path to a searcher that bypasses `acquire`.
- A compatible trailing reader within lag answers. `search_sequence` is the
  generation's catalogue sequence and may be lower than
  `x-manifest-sequence`. Totals and counts are the generation's; the page is
  hydrated from the served snapshot.
- An expired, withdrawn, unvalidated or conflicting reader gives Decision 3.
  Title search and Torznab are unaffected in every one of those states.
- A request holding a reader when a successor is published finishes on its
  own reader; the old generation directory outlives it.
- No unverified generation can answer, because none is ever published.
- `library.source_generation` reports the metadata sweep the generation was
  built from, so `.11` can observe metadata lag over HTTP. It is diagnostic
  and not part of the paging identity.

## Decision 7: verified same-edition hydration

For each identifier of the ranked page, in order, inside the chunk budget:

1. Read the served record from the edition's snapshot. Not held: drop, no
   refill. Read error: 500.
2. With `type` given, a served mediatype that no longer equals it: drop.
3. Find the hit's document in the same `QueryReader` by exact identifier
   term. Exactly one document is an index invariant; zero or several is a
   500.
4. Load the `Hit` and require `Hit::binds(&served)`: identifier and infohash
   both equal. Not bound: drop, no refill. The index describes another
   edition of that item, and nothing it says is attached to the served one.
5. Emit the served record in `records` and one entry in `library.context`.

`total`, tier totals and `counts` stay the generation's counts when hits are
dropped, as in title search. A page can therefore be shorter than `limit`
without being the last.

Tier is derived without touching the frozen policy: the hit at absolute rank
`offset + i` is strong when that rank is below `strong_total`, otherwise
weak.

`year` and `language` cannot be re-checked against the served record, which
has neither. The bind in step 4 is what makes them trustworthy for that
record: metadata is joined at build time on identifier and infohash, and the
same pair is required again at answer time.

**Served identity cannot be overridden.** `records[i]` is built only from the
signed record, through the existing `RecordJson`. Nothing from the library
index is copied into it. Title, size, mediatype, collections, infohash and
therefore every download link come from the served snapshot.

## Decision 8: `year` and `language` filters

Launch filters are settled by STEER; this decision fixes their wire form so
`.9` can extend it instead of replacing it.

- `type`: same normalization and meaning after the mode-wide decoded/raw 128 UTF-8 byte validation at step 1, including exact and browse. Default/title mode is unchanged.
- `year`: `Y`, `LO-HI`, `LO-` or `-HI`, years 1 to 9999, inclusive. A bad
  value or `LO > HI` is 400.
- `language`: one to 32 comma-separated input items counted before deduplication; each is trimmed, lowercased
  ASCII, 1 to 16 bytes of `a-z`, `0-9`, `-`. Anything else is 400. A record
  with several languages matches when any one is listed.
- Dimensions combine with AND; values inside `language` with OR.
- A value is compared with the generation's normalized code exactly. `.7`
  resolves no aliases at query time: a well-formed code that no record
  carries yields zero matches, not an error.
- Unknown is unknown: a record with no normalized year is excluded whenever
  `year` is given, and likewise for `language`. There is no "unknown" filter
  value in this change.
- Strong and weak tiers obey the same filters. Blending is decided from the
  filtered strict count (frozen policy).
- The parsed filters are echoed in `library.filters` with all three keys (orchestrator Decision 10): `type` is null for absent/blank/all, empty string for unclassified or otherwise trimmed; `year` is null or inclusive integer `{min,max}`, with single years equal and open bounds closed to 1/9999; `languages` is the lowercase deduplicated input-order array, empty if absent. A client renders what was applied.

## Decision 9: filtered counts

In a library answer, `total`, `library.strong_total`, `library.weak_total`
and `counts` are exact over the generation's selected match set **after
every supplied filter**, with `total = strong_total + weak_total` and the
values of `counts` summing to `total`.

This differs on purpose from title mode, where `counts` lists every mediatype
even when `type` is given. With `type` supplied in library mode, `counts`
holds only that mediatype. The hall-browse rule in the living spec already
does the same.

Per-facet counts for language and year, and any count that ignores its own
dimension, are `.9`. The key `library.facets` is reserved for it and is not
emitted here. See Fork 1 for why this is not a free choice.

## Decision 10: separate unsigned context, no snippets

`library.context` is an array with exactly one entry per returned record, in
the same order, each naming its `identifier`. Clients join on the
identifier. Everything under `library` is unsigned and unverifiable.

| Field | Source | Notes |
| --- | --- | --- |
| `identifier` | the served record | join key only |
| `tier` | Decision 7 | `strong` or `weak` |
| `metadata` | `Evidence.state` | `bound`, `absent` or `mismatch` |
| `creators` | `Evidence.creators` | first 3, each cut at 128 UTF-8 bytes on a character boundary |
| `creators_truncated` | derived | true when any creator was left out or cut |
| `year` | `Evidence.year` | number or null |
| `languages` | `Evidence.languages` | normalized codes, possibly empty |
| `matched` | `QueryReader::matched_fields` | one entry per analyzed query term, at most 16 |

`matched[j]` is `{"term": <normalized query term>, "fields": [...]}`. Field
names are the closed set `title`, `identifier`, `creator`, `subject`,
`description`, `year`. `title_plain` is reported as `title`. `year` is added
when the term is four digits and equals the bound year, which is the typed
year clause of the policy. A term the record did not match has an empty
`fields`; that is how a weak hit shows which clues it missed.

When `metadata` is not `bound`, `creators` and `languages` are empty and
`year` is null. Missing metadata is stated, not guessed.

The short match explanation is these fields and terms. The server composes
no sentence and returns no document text beyond creators: no description, no
subject values, no raw date or language strings, no highlights. `term` is
derived from the request, never from a document, so a `description` match
reveals that the term occurred and nothing else. This is Decision 6 of the
root carried to the wire.

## Response shape

Library ranking answer. `GET /v1/search?mode=library&q=adams+hitchhiker+1979&language=en&limit=2`

```json
{
  "records": [
    {
      "identifier": "hitchhikersguide00adam",
      "infohash": "6f1c0e5b8a3d4c2e9f7a1b0c3d5e7f9a1b2c3d4e",
      "title": "The Hitchhiker's Guide to the Galaxy",
      "size": 18734112,
      "mediatype": "texts",
      "collections": ["americana"]
    },
    {
      "identifier": "hitchhikersguide_bbc_1990",
      "infohash": "0a9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d4e3f2a1b",
      "title": "The Hitchhiker's Guide to the Galaxy",
      "size": 401223680,
      "mediatype": "audio",
      "collections": ["radioprograms"]
    }
  ],
  "total": 4,
  "total_is_lower_bound": false,
  "offset": 0,
  "limit": 2,
  "counts": { "audio": 2, "texts": 2 },
  "exact": null,
  "truncated": null,
  "ranked": true,
  "search_sequence": 4811,
  "mode": "library",
  "library": {
    "policy": "library-ranking/1",
    "generation": "b3f9c2d4e5a6",
    "page_identity": "library-ranking/1:b3f9c2d4e5a6",
    "source_generation": 17,
    "strong_total": 1,
    "weak_total": 3,
    "filters": { "type": null, "year": null, "languages": ["en"] },
    "context": [
      {
        "identifier": "hitchhikersguide00adam",
        "tier": "strong",
        "metadata": "bound",
        "creators": ["Adams, Douglas, 1952-2001"],
        "creators_truncated": false,
        "year": 1979,
        "languages": ["en"],
        "matched": [
          { "term": "adams", "fields": ["creator"] },
          { "term": "hitchhiker", "fields": ["title", "identifier"] },
          { "term": "1979", "fields": ["year"] }
        ]
      },
      {
        "identifier": "hitchhikersguide_bbc_1990",
        "tier": "weak",
        "metadata": "bound",
        "creators": ["Adams, Douglas, 1952-2001"],
        "creators_truncated": false,
        "year": 1990,
        "languages": ["en"],
        "matched": [
          { "term": "adams", "fields": ["creator"] },
          { "term": "hitchhiker", "fields": ["title", "identifier"] },
          { "term": "1979", "fields": [] }
        ]
      }
    ]
  }
}
```

Generation changed between pages. `...&offset=25&identity=library-ranking%2F1%3Aa1a1a1a1a1a1`

```json
{
  "records": [],
  "total": 0,
  "total_is_lower_bound": false,
  "offset": 25,
  "limit": 25,
  "counts": {},
  "exact": null,
  "truncated": "generation",
  "ranked": true,
  "search_sequence": 4811,
  "mode": "library",
  "library": {
    "policy": "library-ranking/1",
    "generation": "b3f9c2d4e5a6",
    "page_identity": "library-ranking/1:b3f9c2d4e5a6",
    "source_generation": 17,
    "strong_total": 0,
    "weak_total": 0,
    "filters": { "type": null, "year": null, "languages": ["en"] },
    "context": []
  }
}
```

Exact lookup in library mode. `?mode=library&q=hitchhikersguide00adam&year=1990`

```json
{
  "records": [{ "identifier": "hitchhikersguide00adam", "...": "signed fields" }],
  "total": 1,
  "total_is_lower_bound": false,
  "offset": 0,
  "limit": 25,
  "counts": { "texts": 1 },
  "exact": "identifier",
  "truncated": null,
  "ranked": false,
  "search_sequence": null,
  "mode": "library",
  "library": null
}
```

How a client reads a 200 in library mode:

| Observation | Meaning |
| --- | --- |
| no `mode` key | an older server ignored the parameter; this is a title answer |
| `exact` not null | exact lookup; `year`/`language` not applied |
| `library` not null, `truncated` null or `depth` | library ranking; totals exact |
| `truncated` is `generation` | restart at offset 0 with the returned identity |
| `truncated` is `busy` or `budget` | incomplete; totals are not meaningful |
| `library` null, `exact` null, `truncated` null | hall browse or empty query |

## Handoff contract for `.8` (add-library-results)

- Send `mode=library` on every website search. Treat a 200 without
  `mode: "library"` as a title answer and render it as one.
- On 503 with `error: "library_unavailable"`: offer or perform the title
  retry by dropping `mode`, `year`, `language` and `identity`, restarting at offset 0, and say that
  the list is a title search. Never show it as "no results".
- Build every link, magnet and item route from `records[i]` only. Use
  `library.context` only for display, joined on `identifier`. Ignore a
  context entry whose identifier is not on the page.
- One blended list: strong entries come first; a `weak` tier may be marked
  as a looser match. `strong_total` is the absolute rank where weak begins.
- Compose the short explanation from `matched`. `term` echoes the reader's
  input: render it as text.
- `creators: []`, `year: null`, `languages: []` and `metadata` other than
  `bound` are normal. No per-result Archive fetch is needed or expected.
- Paging: omit `identity` on page 1 and on a shared link; send it on later
  pages of the same session. On `truncated: "generation"` restart at offset
  0. Use `total` with `offset` to decide whether more pages exist, not the
  length of `records`.
- With `type` given, `counts` holds only that mediatype. Do not sum it into
  an "all" figure (Fork 1).

## Handoff contract for `.9` (add-library-facets) and `.10`

- `year` and `language` wire syntax, AND/OR semantics, exclusion of unknowns
  and the `library.filters` echo are fixed here. `.9` extends by ADDED or
  MODIFIED deltas on this contract.
- Filter values are normalized codes. `.9` owns the alias table, any
  query-side alias resolution, the normalization-version bump and the
  rebuild check (FACT 9). A new generation changes the paging identity, so
  no page can mix alias versions.
- `total`, tier totals and `counts` are filtered-set counts (Decision 9).
  `.9` owns `library.facets`, the offline oracle for totals and per-facet
  counts, and the answer to Fork 1.
- `.7` gives no filtered browse without a query and no "unknown" filter
  value. Either is new behaviour for `.9` to propose with evidence.
- `.8`/`.9`/`.10` must omit unused `year` and `language` inputs (blank values are 400), and disable or drop them when the query is empty
  (400 in Decision 2) and on a title retry (Decision 3).

## Implementation boundaries (for the later act, not built here)

- A library execution path beside `ranked/exec.rs` with the same shape:
  admit, one blocking closure owning the permit, rank, budgeted hydration.
  `ranked/exec.rs` and the title branch of `search.rs` keep their behaviour.
- `SearchJson` is not changed. The library answer is its own type that adds
  `mode` and `library`.
- `library/ranking.rs` stays byte-identical to the frozen hash.
- A typed unavailability reason may be added to `library/mod.rs` around the
  existing checks.
- During act, record this as a successor to ADR-006 in `ARCHITECTURE.md`.

## Focused verification this contract implies

- Compatibility: default `/v1/search` and Torznab unchanged across every
  library state; exact, hall and empty answers identical apart from `mode`
  and `library: null` in library mode.
- Stale reader: trailing within lag answers with the older
  `search_sequence`; tombstoned, retyped and re-hashed records are dropped
  without refill; lag expiry without a reload gives 503; restart does not
  reset lag.
- Generation change: mismatched `identity` gives `truncated: "generation"`
  with no permit; equal identity pages concatenate to the full order; a
  request in flight finishes on its own generation.
- Admission and limits: queue full gives `busy`; a one-chunk budget gives
  `budget`; depth gives exact totals with no records; policy bounds give
  400, never 500.
- Outage: unconfigured, building, rollup-withdrawn, source-failed and
  conflicting states each give the 503 while title search answers.
- Identity: a library row for another infohash, an orphan row and adversarial
  metadata values cannot change any field of `records[i]`; an unbound hit
  is absent from the page.
- Context: creators, year and language appear only when bound; a
  description-only match reports field and term and no document text.
- Filters: year alone, language alone and both, on strong and weak tiers;
  counts sum to `total`.

## Resolved direction and local gateway evidence

Orchestrator Decisions 7/8 in steer.md settle all five draft forks: filtered ranked-library counts; no-store JSON 503; unbound hits dropped without refill; no-token filters rejected after exact precedence; exact lookup independent with no context and year/language unapplied. .8 must preserve navigation to All and every hall even without a count, never interpreting missing counts as zero or a selected hall total as All. Facet semantics remain .9.

H1 is verified for the bounded local contract by source inspection at Mjolnir commit 2b6aca3d: native/mjolnir_gateway/src/main.rs line 654 calls run_proxy_local after dialing the local backend; lines 1172–1196 forward request bytes and copy backend bytes directly with tokio::io::copy, without parsing HTTP response status; lines 1342–1356 likewise dial once and call the same path. deploy/catalog/gateway-catalog.toml selects the explicit TCP backend 10.201.138.138:8097 for catalog.worldtree.network, matching that local-backend path. There is no response-status retry/ejection on this path. No network or production calls were made. This is source evidence, not deployed gateway verification; deployed behavior remains .11. No unverified implementation hypothesis remains.

## Round-1 protocol amendments (F1–F6)
Every mode=library request rejects the decoded raw `type` above 128 UTF-8 bytes at validation step 1 before trimming/alias conversion and exact/browse/empty/rank, including padded aliases; no frozen rank bound becomes a 500. Library success and incomplete 200 responses use Cache-Control:no-cache; all library validation 400s (including offset/limit/token errors) and unknown-mode 400 use no-store; unavailable 503 uses no-store. Default/title mode headers remain unchanged. Empty supplied year or language, whitespace-only values, and empty comma-list items are 400. Language input is ASCII case-normalized to lowercase, trimmed, deduplicated with order retained; no aliases are resolved. Year input is trimmed, requires nonempty ASCII decimal bounds within 1..9999 and an ordered range. Title retry always restarts offset 0 and drops identity plus library filters.

Wire flags are explicit: ranked library success, depth and generation-mismatch answers have ranked:true, total_is_lower_bound:false, search_sequence equal to library reader sequence. Busy/budget discard partial work, use ranked:false, total:0, empty counts, total_is_lower_bound:false, search_sequence:null and library:null. Exact/browse/empty inherit all existing title/hall fields with only mode:library and library:null added. JSON 400 has error only, no fabricated counts; 503 includes x-manifest-sequence of the pinned Edition. Remaining exact/filter/type validations follow the precedence above; valid year/language values are ignored for exact resolution as disclosed by exact plus library:null.

## Round-2 resolution
Orchestrator Decisions 9/10 in steer.md settle R2-1/R2-2; the actual precedence, filter section and delta now carry them. Verification includes raw oversized type on exact/hall/empty, padded aliases, multibyte values at/over 128 bytes; normalized year open-range/type/language echoes; all library validation error cache headers; 33 repeated language items rejected before dedup. Context enum wire names are tier:strong/weak and metadata:bound/absent/mismatch. Unused year/language fields must be omitted, never submitted blank. No ranking policy or default/title validation changes.
